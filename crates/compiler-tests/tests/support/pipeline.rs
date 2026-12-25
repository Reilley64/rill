use compiler::analysis::compilable::{
    Blocker, Compilability, ProgramAnalysis, TestCompilability, compilable_program,
    compilable_tests,
};
use compiler::analysis::ownership::{Completion, GraphReport, Operation, analyze_ownership};
use compiler::analysis::scalars::{BodyOwner, Site};
use compiler::analysis::typed::{TypedReport, analyze_typed};
use compiler::analysis::{AnalysisLimits, Run, Statistics};
use compiler::loader::{self, Graph, InstalledRequest, Origin};
use std::{
    fs,
    panic::{self, AssertUnwindSafe},
    path::Path,
};

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct ModeSummary {
    pub(crate) test_mode: bool,
    pub(crate) outcome: Outcome,
    pub(crate) rules: Vec<RuleSummary>,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct RuleSummary {
    pub(crate) analysis: &'static str,
    pub(crate) outcome: String,
    pub(crate) work: usize,
    pub(crate) entries: usize,
    pub(crate) depth: usize,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Outcome {
    LoadFailed {
        kind: String,
        code: Option<String>,
        message: String,
        text: String,
    },
    Analysed {
        typed: String,
        typed_statistics: Statistics,
        graph: Option<GraphSummary>,
    },
    Panicked(String),
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct GraphSummary {
    pub(crate) completion: String,
    pub(crate) roots: Vec<RootSummary>,
    pub(crate) findings: Vec<String>,
    pub(crate) statistics: Statistics,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct RootSummary {
    pub(crate) module: String,
    pub(crate) owner: String,
    pub(crate) completion: RootCompletion,
    pub(crate) has_mir: bool,
    pub(crate) blocked_at: Option<String>,
    pub(crate) whole_value_uses: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RootCompletion {
    Reached(Completion),
    ResourceLimit,
}

impl std::fmt::Display for RootCompletion {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Reached(completion) => write!(out, "{completion:?}"),
            Self::ResourceLimit => out.write_str("ResourceLimit"),
        }
    }
}

pub(crate) fn summarize(request: &InstalledRequest, app: &Path, entry: &str) -> [ModeSummary; 2] {
    summarize_with(request, app, entry, false)
}

pub(crate) fn summarize_with_rules(
    request: &InstalledRequest,
    app: &Path,
    entry: &str,
) -> [ModeSummary; 2] {
    summarize_with(request, app, entry, true)
}

fn summarize_with(
    request: &InstalledRequest,
    app: &Path,
    entry: &str,
    rules: bool,
) -> [ModeSummary; 2] {
    [false, true].map(|test_mode| {
        let request = InstalledRequest {
            entry: app.join(entry),
            test_mode,
            ..request.clone()
        };
        let (outcome, rule_rows) =
            panic::catch_unwind(AssertUnwindSafe(|| outcome(request, app, rules))).unwrap_or_else(
                |payload| {
                    (
                        Outcome::Panicked(
                            payload
                                .downcast_ref::<&str>()
                                .map(|text| text.to_string())
                                .or_else(|| payload.downcast_ref::<String>().cloned())
                                .unwrap_or_default(),
                        ),
                        Vec::new(),
                    )
                },
            );
        ModeSummary {
            test_mode,
            outcome,
            rules: rule_rows,
        }
    })
}

pub(crate) fn replace_directory(app: &Path, from: &Path) {
    let _ = fs::remove_dir_all(app);
    fs::create_dir_all(app).unwrap();
    copy_tree(from, app);
}

pub(crate) fn replace_with_source(app: &Path, entry: &str, source: &str) {
    let _ = fs::remove_dir_all(app);
    fs::create_dir_all(app).unwrap();
    fs::write(app.join(entry), source).unwrap();
}

fn copy_tree(from: &Path, to: &Path) {
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            fs::create_dir_all(&target).unwrap();
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn outcome(request: InstalledRequest, app: &Path, rules: bool) -> (Outcome, Vec<RuleSummary>) {
    let test_mode = request.test_mode;
    let graph = match loader::load_installed(request) {
        Ok(graph) => graph,
        Err(Run::ResourceLimit(limited)) => {
            return (
                Outcome::LoadFailed {
                    kind: "ResourceLimit".to_owned(),
                    code: None,
                    message: limited.message.replace(&app.display().to_string(), "<app>"),
                    text: limited
                        .span
                        .as_ref()
                        .map(|span| span.bytes().escape_ascii().to_string())
                        .unwrap_or_default(),
                },
                Vec::new(),
            );
        }
        Err(Run::Finished(failure)) => {
            let first = failure.findings.first();
            return (
                Outcome::LoadFailed {
                    kind: format!("{:?}", failure.kind),
                    code: first.map(|finding| finding.code.to_owned()),
                    message: first
                        .map_or(failure.message.as_str(), |finding| finding.message.as_str())
                        .replace(&app.display().to_string(), "<app>"),
                    text: first
                        .and_then(|finding| finding.span.as_ref())
                        .or(failure.span.as_ref())
                        .map(|span| span.bytes().escape_ascii().to_string())
                        .unwrap_or_default(),
                },
                Vec::new(),
            );
        }
    };
    let typed = match analyze_typed(&graph, AnalysisLimits::default()) {
        Run::Finished(typed) => typed,
        Run::ResourceLimit(limited) => {
            return (
                Outcome::Analysed {
                    typed: "ResourceLimit".to_owned(),
                    typed_statistics: limited.statistics(),
                    graph: None,
                },
                Vec::new(),
            );
        }
    };
    let ownership = typed
        .receipt()
        .map(|receipt| analyze_ownership(&receipt, AnalysisLimits::default()));
    let rule_rows = if rules {
        match &ownership {
            Some(Run::Finished(report)) => measure_rules(&graph, &typed, report, test_mode),
            Some(Run::ResourceLimit(_)) => Vec::new(),
            None => measure_rules_without_receipt(&graph, &typed, test_mode),
        }
    } else {
        Vec::new()
    };
    let graph = ownership.map(|run| match run {
        Run::Finished(report) => finished_graph(&graph, &report),
        Run::ResourceLimit(limited) => GraphSummary {
            completion: "ResourceLimit".to_owned(),
            roots: limited
                .known_roots()
                .into_iter()
                .flatten()
                .filter(|root| root.site().module.origin == Origin::Application)
                .map(|root| RootSummary {
                    module: root.site().module.path.clone(),
                    owner: owner_name(&graph, root.owner()),
                    completion: RootCompletion::ResourceLimit,
                    has_mir: false,
                    blocked_at: None,
                    whole_value_uses: Vec::new(),
                })
                .collect(),
            findings: Vec::new(),
            statistics: limited.statistics(),
        },
    });
    (
        Outcome::Analysed {
            typed: format!("{:?}", typed.completion()),
            typed_statistics: typed.statistics(),
            graph,
        },
        rule_rows,
    )
}

fn measure_rules(
    graph: &Graph,
    typed: &TypedReport<'_>,
    report: &GraphReport<'_>,
    test_mode: bool,
) -> Vec<RuleSummary> {
    let analysis = ProgramAnalysis::new(graph, typed, AnalysisLimits::default());
    let mut rows = Vec::new();
    if !test_mode {
        rows.push(measure_rule(
            "compilable",
            "Compilable",
            verdict_of_compilability(analysis.compilability()),
            |limits| verdict_of_compilability(compilable_program(graph, typed, report, limits)),
        ));
    }
    rows.push(measure_rule(
        "testable",
        "Testable",
        verdict_of_test_compilability(analysis.test_compilability()),
        |limits| verdict_of_test_compilability(compilable_tests(graph, typed, report, limits)),
    ));
    rows
}

fn measure_rules_without_receipt(
    graph: &Graph,
    typed: &TypedReport<'_>,
    test_mode: bool,
) -> Vec<RuleSummary> {
    let analysis = ProgramAnalysis::new(graph, typed, AnalysisLimits::default());
    let mut rows = Vec::new();
    if !test_mode {
        rows.push(measure_rule(
            "compilable",
            "Compilable",
            verdict_of_compilability(analysis.compilability()),
            |limits| {
                verdict_of_compilability(ProgramAnalysis::new(graph, typed, limits).compilability())
            },
        ));
    }
    rows.push(measure_rule(
        "testable",
        "Testable",
        verdict_of_test_compilability(analysis.test_compilability()),
        |limits| {
            verdict_of_test_compilability(
                ProgramAnalysis::new(graph, typed, limits).test_compilability(),
            )
        },
    ));
    rows
}

#[derive(Debug)]
enum RuleVerdict {
    Accepted(Statistics),
    Blocked(&'static str),
    Spent(Statistics),
}

fn verdict_of_compilability(result: Compilability<'_, '_>) -> RuleVerdict {
    match result {
        Compilability::Compilable(program) => RuleVerdict::Accepted(program.statistics()),
        Compilability::Blocked(blocker) => verdict_of_blocker(&blocker),
    }
}

fn verdict_of_test_compilability(result: TestCompilability<'_, '_>) -> RuleVerdict {
    match result {
        TestCompilability::Testable(program) => RuleVerdict::Accepted(program.statistics()),
        TestCompilability::Blocked(blocker) => verdict_of_blocker(&blocker),
    }
}

fn verdict_of_blocker(blocker: &Blocker<'_, '_>) -> RuleVerdict {
    match blocker {
        Blocker::ResourceLimit { statistics } => RuleVerdict::Spent(*statistics),
        Blocker::Incomplete { .. } => RuleVerdict::Blocked("Incomplete"),
        Blocker::SourceRejected { .. } => RuleVerdict::Blocked("SourceRejected"),
        Blocker::TypedRejected { .. } => RuleVerdict::Blocked("TypedRejected"),
        Blocker::TypedUnlocated { .. } => RuleVerdict::Blocked("TypedUnlocated"),
    }
}

fn measure_rule(
    analysis: &'static str,
    accepted: &'static str,
    verdict: RuleVerdict,
    decide: impl Fn(AnalysisLimits) -> RuleVerdict,
) -> RuleSummary {
    let default = AnalysisLimits::default();
    if let RuleVerdict::Spent(statistics) = verdict {
        return RuleSummary {
            analysis,
            outcome: "ResourceLimit".to_owned(),
            work: statistics.work,
            entries: statistics.entries,
            depth: statistics.max_depth,
        };
    }
    let reaches = |limits| !matches!(decide(limits), RuleVerdict::Spent(_));
    let work = least_cap(
        default.max_work,
        &|work| AnalysisLimits {
            max_work: work,
            ..default
        },
        &reaches,
    );
    let entries = least_cap(
        default.max_entries,
        &|entries| AnalysisLimits {
            max_entries: entries,
            ..default
        },
        &reaches,
    );
    let joint = decide(AnalysisLimits {
        max_work: work,
        max_entries: entries,
        ..default
    });
    match (&verdict, &joint) {
        (RuleVerdict::Accepted(statistics), RuleVerdict::Accepted(_)) => {
            assert_eq!(
                (statistics.work, statistics.entries),
                (work, entries),
                "the rule's published statistics must equal the search"
            );
            RuleSummary {
                analysis,
                outcome: accepted.to_owned(),
                work: statistics.work,
                entries: statistics.entries,
                depth: statistics.max_depth,
            }
        }
        (RuleVerdict::Blocked(name), RuleVerdict::Blocked(other)) => {
            assert_eq!(*name, *other, "the verdict must not move at the exact cap");
            RuleSummary {
                analysis,
                outcome: (*name).to_owned(),
                work,
                entries,
                depth: 0,
            }
        }
        (other, joint) => panic!("the verdict moved at the exact cap: {other:?} vs {joint:?}"),
    }
}

fn least_cap(
    ceiling: usize,
    at: &dyn Fn(usize) -> AnalysisLimits,
    reaches: &dyn Fn(AnalysisLimits) -> bool,
) -> usize {
    assert!(reaches(at(ceiling)), "the rule is spent at the default cap");
    let (mut low, mut high) = (0, ceiling);
    while low < high {
        let middle = low + (high - low) / 2;
        if reaches(at(middle)) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}

fn owner_name(graph: &Graph, owner: BodyOwner<'_>) -> String {
    match owner {
        BodyOwner::Startup => "startup".to_owned(),
        BodyOwner::Declaration(id) => {
            let name = graph
                .modules()
                .iter()
                .find(|module| module.key == id.module)
                .and_then(|module| module.declarations.iter().find(|d| &d.id == id))
                .and_then(|declaration| declaration.name.clone());
            format!(
                "{:?}:{}",
                id.kind,
                name.unwrap_or_else(|| id.start.to_string())
            )
        }
    }
}

fn finished_graph(graph: &Graph, report: &GraphReport<'_>) -> GraphSummary {
    let roots = report
        .roots()
        .iter()
        .filter(|root| root.site().module.origin == Origin::Application)
        .map(|root| RootSummary {
            module: root.site().module.path.clone(),
            owner: owner_name(graph, root.owner()),
            completion: RootCompletion::Reached(root.completion()),
            has_mir: root.mir().is_some(),
            blocked_at: root.blocked_at().map(|site| text(&site)),
            whole_value_uses: root
                .ordinary_mir()
                .into_iter()
                .flat_map(|mir| &mir.blocks)
                .filter_map(|block| match &block.operation {
                    Operation::Copy { from, .. } if from.projection.is_none() => Some(format!(
                        "Copy {}@{}",
                        text(&block.site),
                        block.site.span.start()
                    )),
                    Operation::Move { from, .. } if from.projection.is_none() => Some(format!(
                        "Move {}@{}",
                        text(&block.site),
                        block.site.span.start()
                    )),
                    _ => None,
                })
                .collect(),
        })
        .collect();
    GraphSummary {
        completion: format!("{:?}", report.completion()),
        roots,
        findings: report
            .findings()
            .iter()
            .map(|finding| {
                format!(
                    "{} {}@{} {:?} related {:?}",
                    finding.code(),
                    finding.site.module.path,
                    finding.site.span.start(),
                    text(&finding.site),
                    text(&finding.related)
                )
            })
            .collect(),
        statistics: report.statistics(),
    }
}

fn text(site: &Site<'_>) -> String {
    site.span.bytes().escape_ascii().to_string()
}

#[cfg(test)]
mod tests {
    use super::{RuleSummary, RuleVerdict, measure_rule};
    use compiler::analysis::{AnalysisLimits, Statistics};

    fn accepted(work: usize, entries: usize) -> RuleVerdict {
        RuleVerdict::Accepted(Statistics {
            work,
            entries,
            max_depth: 0,
        })
    }

    fn spent() -> RuleVerdict {
        RuleVerdict::Spent(Statistics::default())
    }

    #[test]
    fn a_search_finds_the_least_caps_and_publishes_a_verdicts_statistics() {
        let decide = |limits: AnalysisLimits| {
            if limits.max_work >= 100 && limits.max_entries >= 7 {
                accepted(100, 7)
            } else {
                spent()
            }
        };
        let row = measure_rule("compilable", "Compilable", accepted(100, 7), decide);
        assert_eq!(
            row,
            RuleSummary {
                analysis: "compilable",
                outcome: "Compilable".to_owned(),
                work: 100,
                entries: 7,
                depth: 0,
            }
        );
    }

    #[test]
    fn a_blocked_rule_publishes_the_searched_caps_with_depth_zero() {
        let decide = |limits: AnalysisLimits| {
            if limits.max_work >= 50 && limits.max_entries >= 3 {
                RuleVerdict::Blocked("Incomplete")
            } else {
                spent()
            }
        };
        let row = measure_rule(
            "testable",
            "Testable",
            RuleVerdict::Blocked("Incomplete"),
            decide,
        );
        assert_eq!(
            row,
            RuleSummary {
                analysis: "testable",
                outcome: "Incomplete".to_owned(),
                work: 50,
                entries: 3,
                depth: 0,
            }
        );
    }

    #[test]
    fn a_rule_spent_at_the_default_limits_publishes_its_statistics_without_a_search() {
        let row = measure_rule(
            "compilable",
            "Compilable",
            RuleVerdict::Spent(Statistics {
                work: 4,
                entries: 5,
                max_depth: 6,
            }),
            |_| panic!("a rule spent at the default limits is not searched"),
        );
        assert_eq!(
            row,
            RuleSummary {
                analysis: "compilable",
                outcome: "ResourceLimit".to_owned(),
                work: 4,
                entries: 5,
                depth: 6,
            }
        );
    }

    #[test]
    fn the_search_allows_a_cost_of_zero() {
        let row = measure_rule("compilable", "Compilable", accepted(0, 0), |_| {
            accepted(0, 0)
        });
        assert_eq!(
            row,
            RuleSummary {
                analysis: "compilable",
                outcome: "Compilable".to_owned(),
                work: 0,
                entries: 0,
                depth: 0,
            }
        );
    }

    #[test]
    #[should_panic(expected = "the verdict moved at the exact cap")]
    fn a_verdict_that_moves_at_the_joint_cap_fails_the_measurement() {
        let decide = |limits: AnalysisLimits| {
            if limits.max_work < 10 || limits.max_entries < 2 {
                spent()
            } else if limits.max_work == 10 && limits.max_entries == 2 {
                RuleVerdict::Blocked("Incomplete")
            } else {
                accepted(10, 2)
            }
        };
        measure_rule("compilable", "Compilable", accepted(10, 2), decide);
    }

    #[test]
    #[should_panic(expected = "the rule's published statistics must equal the search")]
    fn statistics_that_disagree_with_the_search_fail_the_measurement() {
        let decide = |limits: AnalysisLimits| {
            if limits.max_work >= 10 && limits.max_entries >= 7 {
                accepted(10, 7)
            } else {
                spent()
            }
        };
        measure_rule("compilable", "Compilable", accepted(12, 7), decide);
    }
}
