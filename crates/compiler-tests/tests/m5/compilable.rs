use super::roots::fixture_with_main;
use super::*;
use compiler::analysis::Statistics;
use compiler::analysis::compilable::capability::Shape;
use compiler::analysis::compilable::{
    Blocker, CheckedBody, Compilability, CompilableProgram, ProgramAnalysis, TestCompilability,
    UNSUPPORTED_SHAPE, compilable_program, compilable_tests,
};
use compiler::analysis::ownership::{
    DependencyContract, ElementDisposal, GraphCompletion, GraphReport, analyze_ownership,
};
use compiler::analysis::scalars::BodyOwner;
use compiler::analysis::typed::{TypedCompletion, TypedReport};

const READY: &str = "function ready(text: &string): void {}\n";
const MASK: &str = "function mask(a: i32, b: i32): i32 { return a & b; }\n";
const FORWARD: &str =
    "function forward(job: once () => [&bool, bool]): once () => [&bool, bool] { return job; }
function after(seed: bool): void {
    let other = true;
    let held = forward(() => [&seed, other]);
    let _ = held;
}
";
const REUSE: &str =
    "function reuse(value: string): bool { let taken = value; let again = value; return true; }\n";
const REUSE_AGAIN: &str = "function reuseAgain(item: string): bool { let taken = item; let again = item; return true; }\n";
const CUSTOM: &str = "import std::core::dispose as release;
type Custom = { keep: string; }
implement release(value: Custom): void {}
";

fn check(
    test: &str,
    program: &str,
    helper: &str,
    verify: impl for<'g> Fn(&'g loader::Graph, &TypedReport<'g>, &GraphReport<'g>),
) {
    let main = format!("{}\n{program}", super::IMPORTS);
    fixture_with_main(
        test,
        &main,
        &[helper],
        |_, request, graph, receipt, typed| {
            if request.test_mode {
                return;
            }
            verify(
                graph,
                typed,
                &analyze_ownership(receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes"),
            );
        },
    );
}

fn rule<'r, 'g>(
    graph: &loader::Graph,
    typed: &TypedReport<'g>,
    report: &'r GraphReport<'g>,
) -> Compilability<'r, 'g> {
    compilable_program(graph, typed, report, AnalysisLimits::default())
}

fn blocked<'r, 'g>(result: Compilability<'r, 'g>) -> Blocker<'r, 'g> {
    match result {
        Compilability::Blocked(blocker) => blocker,
        Compilability::Compilable(program) => panic!("compilable: {program:?}"),
    }
}

pub(super) fn assert_no_source_finding<'g>(graph: &'g loader::Graph, typed: &TypedReport<'g>) {
    assert!(
        matches!(
            typed.completion(),
            TypedCompletion::Checked | TypedCompletion::Incomplete
        ),
        "a source finding is present: typed completion {:?}",
        typed.completion()
    );
    let analysis = ProgramAnalysis::new(graph, typed, AnalysisLimits::default());
    match analysis.compilability() {
        Compilability::Blocked(Blocker::TypedRejected { findings }) => {
            let found: Vec<_> = findings
                .iter()
                .map(|finding| (finding.code, finding.description))
                .collect();
            panic!("a source finding is present: typed analysis rejected the source: {found:?}");
        }
        Compilability::Blocked(Blocker::SourceRejected { findings }) => {
            let found: Vec<_> = findings.iter().map(|finding| finding.code()).collect();
            panic!("a source finding is present: ownership rejected the source: {found:?}");
        }
        _ => {}
    }
}

pub(super) fn unsupported_site<'r, 'g>(
    graph: &'g loader::Graph,
    typed: &TypedReport<'g>,
    result: Compilability<'r, 'g>,
) -> compiler::analysis::scalars::Site<'g> {
    assert_no_source_finding(graph, typed);
    match blocked(result) {
        Blocker::Incomplete { site } => site,
        other => panic!("expected the unsupported-shape blocker, found {other:?}"),
    }
}

fn compilable<'r, 'g>(result: Compilability<'r, 'g>) -> CompilableProgram<'r, 'g> {
    match result {
        Compilability::Compilable(program) => program,
        Compilability::Blocked(blocker) => panic!("blocked: {blocker:?}"),
    }
}

fn assert_shapes(program: &CompilableProgram<'_, '_>, wanted: &[Shape]) {
    let wanted: std::collections::BTreeSet<_> = wanted.iter().copied().collect();
    assert_eq!(program.shapes(), &wanted);
}

fn starts(body: &CheckedBody<'_, '_>) -> String {
    let bytes = body.site().span.bytes();
    let end = bytes.iter().position(|&b| b == b'(').unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn root_of<'r, 'g>(
    report: &'r GraphReport<'g>,
    prefix: &[u8],
) -> &'r compiler::analysis::ownership::RootReport<'g> {
    report
        .roots()
        .iter()
        .find(|root| {
            root.site().module.path == "main.rill" && root.site().span.bytes().starts_with(prefix)
        })
        .unwrap()
}

#[test]
fn a_checked_startup_reaching_only_checked_functions_is_compilable_although_the_graph_is_incomplete()
 {
    let program = format!("{READY}ready(&\"x\");\n");
    check(
        "compilable::a_checked_startup_reaching_only_checked_functions_is_compilable_although_the_graph_is_incomplete",
        &program,
        "",
        |graph, typed, report| {
            assert_eq!(report.completion(), GraphCompletion::Incomplete);
            assert!(
                report
                    .roots()
                    .iter()
                    .any(|root| root.completion() == Completion::Incomplete)
            );
            let program = compilable(rule(graph, typed, report));
            assert_eq!(program.startup().owner(), BodyOwner::Startup);
            assert_eq!(program.startup().site().module.path, "main.rill");
            let functions: Vec<_> = program.functions().iter().map(starts).collect();
            assert_eq!(functions, ["function ready"]);
            let ready = root_of(report, b"function ready(");
            assert_eq!(
                program.functions()[0].mir().entry,
                ready.mir().unwrap().entry
            );
        },
    );
}

#[test]
fn an_unreachable_incomplete_function_does_not_block() {
    let program = format!("{READY}{MASK}ready(&\"x\");\n");
    check(
        "compilable::an_unreachable_incomplete_function_does_not_block",
        &program,
        "",
        |graph, typed, report| {
            let mask = root_of(report, b"function mask(");
            assert_eq!(mask.completion(), Completion::Incomplete);
            assert_eq!(mask.blocked_at().unwrap().span.bytes(), b"a & b");
            let program = compilable(rule(graph, typed, report));
            let functions: Vec<_> = program.functions().iter().map(starts).collect();
            assert_eq!(functions, ["function ready"]);
        },
    );
}

fn assert_template_view_refused(test: &str, body: &str) {
    let program = format!("{READY}{body}");
    check(
        &format!("compilable::{test}"),
        &program,
        "",
        |graph, typed, report| {
            assert_eq!(
                root_of(report, b"function ready").completion(),
                Completion::Checked
            );
            let site = unsupported_site(graph, typed, rule(graph, typed, report));
            assert_eq!(site.module.path, "main.rill");
            assert_eq!(site.span.bytes(), b"`x`");
        },
    );
}

const DIRECT_VIEW_SHAPES: [Shape; 10] = [
    Shape::Goto,
    Shape::Return,
    Shape::FinishStartup,
    Shape::Nothing,
    Shape::BorrowStaticText,
    Shape::Call,
    Shape::Cleanup,
    Shape::EndStorage,
    Shape::TextViewParameter,
    Shape::VoidResult,
];
const BOUND_VIEW_SHAPES: [Shape; 11] = [
    Shape::Goto,
    Shape::Return,
    Shape::FinishStartup,
    Shape::Nothing,
    Shape::BorrowStaticText,
    Shape::CopyInto,
    Shape::Call,
    Shape::Cleanup,
    Shape::EndStorage,
    Shape::TextViewParameter,
    Shape::VoidResult,
];

fn assert_literal_view_admitted(test: &str, body: &str, shapes: &[Shape]) {
    let program = format!("{READY}{body}");
    check(
        &format!("compilable::{test}"),
        &program,
        "",
        |graph, typed, report| {
            let program = compilable(rule(graph, typed, report));
            assert_shapes(&program, shapes);
        },
    );
}

#[test]
fn a_static_view_of_a_template_is_refused_at_the_template() {
    assert_template_view_refused(
        "a_static_view_of_a_template_is_refused_at_the_template",
        "ready(&`x`);\n",
    );
}

#[test]
fn a_grouped_static_view_of_a_template_is_refused_at_the_template() {
    assert_template_view_refused(
        "a_grouped_static_view_of_a_template_is_refused_at_the_template",
        "ready(&(`x`));\n",
    );
}

#[test]
fn a_static_view_grouped_after_the_borrow_of_a_template_is_refused_at_the_template() {
    assert_template_view_refused(
        "a_static_view_grouped_after_the_borrow_of_a_template_is_refused_at_the_template",
        "ready((&`x`));\n",
    );
}

#[test]
fn a_doubly_grouped_static_view_of_a_template_is_refused_at_the_template() {
    assert_template_view_refused(
        "a_doubly_grouped_static_view_of_a_template_is_refused_at_the_template",
        "ready(&((`x`)));\n",
    );
}

#[test]
fn a_bound_grouped_static_view_of_a_template_is_refused_at_the_template() {
    assert_template_view_refused(
        "a_bound_grouped_static_view_of_a_template_is_refused_at_the_template",
        "let view = &(`x`);\nready(view);\n",
    );
}

#[test]
fn a_bound_static_view_of_a_template_is_refused_at_the_template() {
    assert_template_view_refused(
        "a_bound_static_view_of_a_template_is_refused_at_the_template",
        "let view = &`x`;\nready(view);\n",
    );
}

#[test]
fn a_static_view_of_a_string_literal_is_admitted() {
    assert_literal_view_admitted(
        "a_static_view_of_a_string_literal_is_admitted",
        "ready(&\"x\");\n",
        &DIRECT_VIEW_SHAPES,
    );
}

#[test]
fn a_bound_static_view_of_a_string_literal_is_admitted() {
    assert_literal_view_admitted(
        "a_bound_static_view_of_a_string_literal_is_admitted",
        "let view = &\"x\";\nready(view);\n",
        &BOUND_VIEW_SHAPES,
    );
}

#[test]
fn a_reachable_incomplete_function_blocks_with_its_span() {
    let program = format!("{READY}{MASK}ready(&\"x\");\nlet n = mask(3i32, 1i32);\n");
    check(
        "compilable::a_reachable_incomplete_function_blocks_with_its_span",
        &program,
        "",
        |graph, typed, report| {
            let site = unsupported_site(graph, typed, rule(graph, typed, report));
            assert_eq!(site.module.path, "main.rill");
            assert_eq!(site.span.bytes(), b"a & b");
        },
    );
}

#[test]
fn a_body_reached_only_through_a_callable_transfer_blocks_although_the_startup_is_checked() {
    let program = format!("{FORWARD}after(true);\n");
    check(
        "compilable::a_body_reached_only_through_a_callable_transfer_blocks_although_the_startup_is_checked",
        &program,
        "",
        |graph, typed, report| {
            let startup = report
                .roots()
                .iter()
                .find(|root| {
                    root.owner() == BodyOwner::Startup && root.site().module.path == "main.rill"
                })
                .unwrap();
            assert_eq!(startup.completion(), Completion::Checked);
            let after = root_of(report, b"function after(");
            assert_eq!(after.completion(), Completion::Checked);
            assert!(matches!(
                after.dependencies(),
                [edge] if matches!(edge.contract, DependencyContract::CallableTransfer(_))
            ));
            let forward = root_of(report, b"function forward(");
            assert_eq!(forward.completion(), Completion::Incomplete);
            let site = unsupported_site(graph, typed, rule(graph, typed, report));
            assert_eq!(
                site.span.bytes(),
                forward.blocked_at().unwrap().span.bytes()
            );
            assert_eq!(
                site.span.start(),
                forward.blocked_at().unwrap().span.start()
            );
        },
    );
}

#[test]
fn the_same_transfer_is_compilable_when_nothing_reaches_it() {
    let program = format!("{FORWARD}let ok = \"x\";\n");
    check(
        "compilable::the_same_transfer_is_compilable_when_nothing_reaches_it",
        &program,
        "",
        |graph, typed, report| {
            let program = compilable(rule(graph, typed, report));
            assert!(program.functions().is_empty());
        },
    );
}

#[test]
fn a_program_that_reaches_a_custom_disposer_is_not_compilable_at_its_construct() {
    let program = format!("{CUSTOM}let held = Custom {{ keep: \"kept\" }};\n");
    check(
        "compilable::a_program_that_reaches_a_custom_disposer_is_not_compilable_at_its_construct",
        &program,
        "",
        |graph, typed, report| {
            assert_eq!(
                root_of(report, b"implement release(").completion(),
                Completion::Incomplete
            );
            assert_eq!(report.active_disposers().len(), 1);
            let site = unsupported_site(graph, typed, rule(graph, typed, report));
            assert_eq!(site.module.path, "main.rill");
            assert_eq!(site.span.bytes(), b"\"kept\"");
        },
    );
}

#[test]
fn an_imported_modules_startup_is_not_part_of_the_program() {
    let helper = "export function ready(): void {}\nlet bad = 3i32 & 1i32;\n";
    let program = "import helper::ready;\nready();\n";
    check(
        "compilable::an_imported_modules_startup_is_not_part_of_the_program",
        program,
        helper,
        |graph, typed, report| {
            let imported = report
                .roots()
                .iter()
                .find(|root| {
                    root.owner() == BodyOwner::Startup && root.site().module.path == "helper.rill"
                })
                .unwrap();
            assert_eq!(imported.completion(), Completion::Incomplete);
            let program = compilable(rule(graph, typed, report));
            let functions: Vec<_> = program
                .functions()
                .iter()
                .map(|body| body.site().module.path.clone())
                .collect();
            assert_eq!(functions, ["helper.rill"]);
        },
    );
}

#[test]
fn a_finding_blocks_as_itself_even_in_an_unreachable_body() {
    let program = format!("{READY}{REUSE}ready(&\"x\");\n");
    check(
        "compilable::a_finding_blocks_as_itself_even_in_an_unreachable_body",
        &program,
        "",
        |graph, typed, report| {
            assert_eq!(report.completion(), GraphCompletion::SourceRejected);
            let Blocker::SourceRejected { findings } = blocked(rule(graph, typed, report)) else {
                panic!("expected SourceRejected")
            };
            let [finding] = findings[..] else {
                panic!("one finding: {findings:?}")
            };
            assert_eq!(finding.code(), "R0200");
            assert_eq!(finding.site.span.bytes(), b"value");
            assert!(std::ptr::eq(finding, &report.findings()[0]));
        },
    );
}

#[test]
fn every_finding_blocks_in_source_order() {
    let program = format!("{READY}{REUSE}{REUSE_AGAIN}ready(&\"x\");\n");
    check(
        "compilable::every_finding_blocks_in_source_order",
        &program,
        "",
        |graph, typed, report| {
            let Blocker::SourceRejected { findings } = blocked(rule(graph, typed, report)) else {
                panic!("expected SourceRejected")
            };
            let found: Vec<_> = findings
                .iter()
                .map(|finding| (finding.code(), finding.site.span.bytes()))
                .collect();
            assert_eq!(found, [("R0200", &b"value"[..]), ("R0200", &b"item"[..])]);
            assert_eq!(report.findings().len(), 2);
        },
    );
}

fn limits(work: usize, entries: usize) -> AnalysisLimits {
    AnalysisLimits {
        max_work: work,
        max_entries: entries,
        max_depth: AnalysisLimits::default().max_depth,
    }
}

#[test]
fn a_graph_resource_limit_blocks_as_itself_on_every_axis() {
    let program = format!("{READY}ready(&\"x\");\n");
    let main = format!("{}\n{program}", super::IMPORTS);
    fixture_with_main(
        "compilable::a_graph_resource_limit_blocks_as_itself_on_every_axis",
        &main,
        &[""],
        |_, request, graph, receipt, typed| {
            if request.test_mode {
                return;
            }
            let full = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let stats = full.statistics();
            compilable(rule(graph, typed, &full));
            let exact = AnalysisLimits {
                max_work: stats.work,
                max_entries: stats.entries,
                max_depth: stats.max_depth,
            };
            compilable(rule(
                graph,
                typed,
                &analyze_ownership(receipt, exact).expect_finished("the ownership run finishes"),
            ));
            for short in [
                AnalysisLimits {
                    max_work: stats.work - 1,
                    ..exact
                },
                AnalysisLimits {
                    max_entries: stats.entries - 1,
                    ..exact
                },
                AnalysisLimits {
                    max_depth: stats.max_depth - 1,
                    ..exact
                },
            ] {
                let limited = analyze_ownership(receipt, short);
                crate::limit::assert_graph_limit(&limited);
                let Blocker::ResourceLimit { statistics } =
                    blocked(ProgramAnalysis::new(graph, typed, short).compilability())
                else {
                    panic!("expected ResourceLimit")
                };
                assert_eq!(statistics, limited.as_limited().unwrap().statistics());
            }
        },
    );
}

#[derive(Clone, Copy)]
enum Verdict<'a> {
    Compilable,
    Incomplete(&'a [u8]),
    SourceRejected(&'a [(&'a str, &'a [u8])]),
    TypedRejected(&'a [(&'a str, &'a [u8])]),
}

#[derive(Debug)]
enum Outcome {
    Compilable(Statistics),
    Incomplete(Vec<u8>),
    SourceRejected(Vec<(&'static str, Vec<u8>)>),
    TypedRejected(Vec<(&'static str, Vec<u8>)>),
    ResourceLimit(Statistics),
    Other(String),
}

fn outcome(result: Compilability<'_, '_>) -> Outcome {
    match result {
        Compilability::Compilable(program) => Outcome::Compilable(program.statistics()),
        Compilability::Blocked(Blocker::Incomplete { site }) => {
            Outcome::Incomplete(site.span.bytes().to_vec())
        }
        Compilability::Blocked(Blocker::SourceRejected { findings }) => Outcome::SourceRejected(
            findings
                .iter()
                .map(|finding| (finding.code(), finding.site.span.bytes().to_vec()))
                .collect(),
        ),
        Compilability::Blocked(Blocker::TypedRejected { findings }) => Outcome::TypedRejected(
            findings
                .iter()
                .map(|finding| (finding.code, finding.site.span.bytes().to_vec()))
                .collect(),
        ),
        Compilability::Blocked(Blocker::ResourceLimit { statistics }) => {
            Outcome::ResourceLimit(statistics)
        }
        other => Outcome::Other(format!("{other:?}")),
    }
}

fn test_outcome(result: TestCompilability<'_, '_>) -> Outcome {
    match result {
        TestCompilability::Testable(program) => Outcome::Compilable(program.statistics()),
        TestCompilability::Blocked(blocker) => outcome(Compilability::Blocked(blocker)),
    }
}

fn assert_cost(
    decide: impl Fn(AnalysisLimits) -> Outcome,
    verdict: Verdict<'_>,
    cost: (usize, usize),
    old: Option<(usize, usize)>,
) {
    let (work, entries) = cost;
    let default = AnalysisLimits::default();
    let reaches = |limits| !matches!(decide(limits), Outcome::ResourceLimit(_));
    let least = |ceiling: usize, at: &dyn Fn(usize) -> AnalysisLimits| {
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
    };
    let measured = (
        least(default.max_work, &|work| AnalysisLimits {
            max_work: work,
            ..default
        }),
        least(default.max_entries, &|entries| AnalysisLimits {
            max_entries: entries,
            ..default
        }),
    );
    assert_eq!(measured, cost, "the rule's measured (work, entries)");
    match (decide(limits(work, entries)), verdict) {
        (Outcome::Compilable(statistics), Verdict::Compilable) => {
            assert_eq!(
                statistics,
                Statistics {
                    work,
                    entries,
                    max_depth: 0
                }
            );
        }
        (Outcome::Incomplete(site), Verdict::Incomplete(blocked_at)) => {
            assert_eq!(site, blocked_at)
        }
        (Outcome::SourceRejected(found), Verdict::SourceRejected(wanted)) => {
            let wanted: Vec<_> = wanted
                .iter()
                .map(|(code, span)| (*code, span.to_vec()))
                .collect();
            assert_eq!(found, wanted);
        }
        (Outcome::TypedRejected(found), Verdict::TypedRejected(wanted)) => {
            let wanted: Vec<_> = wanted
                .iter()
                .map(|(code, span)| (*code, span.to_vec()))
                .collect();
            assert_eq!(found, wanted);
        }
        (Outcome::Other(text), _) => panic!("unexpected outcome at the exact cap: {text}"),
        (other, _) => panic!("unexpected outcome at the exact cap: {other:?}"),
    }
    for short in [limits(work - 1, entries), limits(work, entries - 1)] {
        let Outcome::ResourceLimit(statistics) = decide(short) else {
            panic!("expected ResourceLimit at {short:?}")
        };
        assert!(statistics.work <= short.max_work && statistics.entries <= short.max_entries);
    }
    if let Some(old) = old {
        let old = limits(old.0, old.1);
        let Outcome::ResourceLimit(statistics) = decide(old) else {
            panic!("the old cap must give ResourceLimit: {old:?}")
        };
        assert!(statistics.work <= old.max_work && statistics.entries <= old.max_entries);
    }
}

fn assert_rule_cost(
    test: &str,
    program: &str,
    verdict: Verdict<'_>,
    cost: (usize, usize),
    old: Option<(usize, usize)>,
) {
    let main = format!("{}\n{program}", super::IMPORTS);
    fixture_with_main(test, &main, &[""], |_, request, graph, receipt, typed| {
        if request.test_mode {
            return;
        }
        if matches!(verdict, Verdict::Incomplete(_)) {
            assert_no_source_finding(graph, typed);
        }
        let report = analyze_ownership(receipt, AnalysisLimits::default())
            .expect_finished("the ownership run finishes");
        assert_cost(
            |limits| outcome(compilable_program(graph, typed, &report, limits)),
            verdict,
            cost,
            old,
        );
    });
}

fn assert_test_rule_cost(
    test: &str,
    program: &str,
    verdict: Verdict<'_>,
    cost: (usize, usize),
    old: Option<(usize, usize)>,
) {
    let main = format!("{}\n{program}", super::IMPORTS);
    fixture_with_main(test, &main, &[""], |_, request, graph, receipt, typed| {
        if request.test_mode {
            return;
        }
        if matches!(verdict, Verdict::Incomplete(_)) {
            assert_no_source_finding(graph, typed);
        }
        let report = analyze_ownership(receipt, AnalysisLimits::default())
            .expect_finished("the ownership run finishes");
        assert_cost(
            |limits| test_outcome(compilable_tests(graph, typed, &report, limits)),
            verdict,
            cost,
            old,
        );
    });
}

fn assert_typed_rule_cost(
    test: &str,
    program: &str,
    verdict: Verdict<'_>,
    cost: (usize, usize),
    old: Option<(usize, usize)>,
) {
    installed(test, |request| {
        fs::write(&request.entry, program).unwrap();
        let graph = loader::load_installed(request).unwrap();
        let typed = analyze_typed(&graph, AnalysisLimits::default())
            .expect_finished("the typed run finishes");
        assert!(typed.receipt().is_none());
        if matches!(verdict, Verdict::Incomplete(_)) {
            assert_no_source_finding(&graph, &typed);
        }
        assert_cost(
            |limits| outcome(ProgramAnalysis::new(&graph, &typed, limits).compilability()),
            verdict,
            cost,
            old,
        );
    });
}

#[test]
fn the_rule_meters_a_compilable_program_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_compilable_program_exactly",
        &format!("{READY}ready(&\"x\");\n"),
        Verdict::Compilable,
        (15383, 360),
        Some((15375, 352)),
    );
}

#[test]
fn the_rule_meters_the_acceptance_program_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_the_acceptance_program_exactly",
        include_str!("../../../../prototypes/00-hello.rill"),
        Verdict::Compilable,
        (29106, 857),
        Some((29090, 857)),
    );
}

#[test]
fn the_test_mode_meters_a_testable_program_exactly() {
    assert_test_rule_cost(
        "compilable::the_test_mode_meters_a_testable_program_exactly",
        "function one(): i32 { return 1i32; }\nexpect one() == 1i32;\n",
        Verdict::Compilable,
        (15671, 363),
        None,
    );
}

#[test]
fn the_test_mode_meters_a_program_blocked_at_an_unsupported_function_exactly() {
    assert_test_rule_cost(
        "compilable::the_test_mode_meters_a_program_blocked_at_an_unsupported_function_exactly",
        "function mask(a: i32, b: i32): i32 { return a & b; }\nexpect mask(3i32, 1i32) == 1i32;\n",
        Verdict::Incomplete(b"a & b"),
        (13389, 322),
        None,
    );
}

#[test]
fn the_rule_meters_a_program_blocked_at_an_unadmitted_generic_instance_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_program_blocked_at_an_unadmitted_generic_instance_exactly",
        &format!("{GENERIC_KEEP}let mut s = \"a\";\nkeep(\"a\");\nkeep(&mut s);\n"),
        Verdict::Incomplete(b"keep(&mut s)"),
        (15646, 390),
        Some((15592, 367)),
    );
}

const ADD: &str = "function add(a: i32, b: i32): i32 { return a + b; }\n";
const AGAIN: &str = "function again(n: i32): i32 { return again(n); }\nlet v = again(1);\n";
const AGAIN_GROUPED: &str =
    "function again(n: i32): i32 { return (((again(n)))); }\nlet v = again(1);\n";
const EVEN_ODD: &str = "function even(n: i32): i32 { return odd(n); }
function odd(n: i32): i32 { return even(n); }
let v = even(1);
";
const SHARED: &str =
    "function leaf(): void {}\nfunction middle(): void { leaf(); }\nleaf();\nmiddle();\n";

#[test]
fn the_rule_meters_a_checked_i32_program_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_checked_i32_program_exactly",
        &format!("{ADD}let ok = add(2, 3) == 5;\n"),
        Verdict::Compilable,
        (15429, 379),
        None,
    );
}

#[test]
fn the_rule_meters_a_bool_result_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_bool_result_exactly",
        "function yes(): bool { return true; }\nlet v = yes();\n",
        Verdict::Compilable,
        (15377, 358),
        Some((15355, 346)),
    );
}

#[test]
fn the_rule_meters_a_self_recursive_program_blocked_at_its_call_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_self_recursive_program_blocked_at_its_call_exactly",
        AGAIN,
        Verdict::Incomplete(b"again(n)"),
        (15847, 538),
        None,
    );
}

#[test]
fn the_rule_meters_a_grouped_self_recursive_program_blocked_at_its_call_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_grouped_self_recursive_program_blocked_at_its_call_exactly",
        AGAIN_GROUPED,
        Verdict::Incomplete(b"again(n)"),
        (15853, 541),
        None,
    );
}

#[test]
fn the_rule_meters_a_mutually_recursive_program_blocked_at_the_closing_call_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_mutually_recursive_program_blocked_at_the_closing_call_exactly",
        EVEN_ODD,
        Verdict::Incomplete(b"even(n)"),
        (16261, 563),
        None,
    );
}

#[test]
fn the_rule_meters_a_body_called_from_two_bodies_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_body_called_from_two_bodies_exactly",
        SHARED,
        Verdict::Compilable,
        (16216, 545),
        Some((15768, 373)),
    );
}

#[test]
fn the_rule_meters_a_source_rejected_program_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_source_rejected_program_exactly",
        &format!("{READY}{REUSE}{REUSE_AGAIN}ready(&\"x\");\n"),
        Verdict::SourceRejected(&[("R0200", b"value"), ("R0200", b"item")]),
        (62, 2),
        Some((6, 2)),
    );
}

#[test]
fn the_rule_meters_a_typed_rejected_program_exactly() {
    assert_typed_rule_cost(
        "compilable::the_rule_meters_a_typed_rejected_program_exactly",
        "function f(): bool { return 1i32; }\nfunction g(): bool { return 2i32; }\n",
        Verdict::TypedRejected(&[("R0100", b"1i32"), ("R0100", b"2i32")]),
        (92, 2),
        Some((36, 2)),
    );
}

#[test]
fn the_rule_meters_a_program_with_a_closed_err_registration_exactly() {
    assert_typed_rule_cost(
        "compilable::the_rule_meters_a_program_with_a_closed_err_registration_exactly",
        CLOSED_ERR,
        Verdict::TypedRejected(&[(
            "R0503",
            b"implement<T> Build<T, Local>(e: Local): Result<T, Local>",
        )]),
        (933, 1),
        None,
    );
}

#[test]
fn the_unsupported_shape_code_is_in_the_registry_and_the_contract() {
    assert_eq!(UNSUPPORTED_SHAPE, "R0605");
    let registry = include_str!("../../../../docs/diagnostic-codes.md");
    assert!(registry.contains("### R0605. "));
    let contract = include_str!("../../../../docs/diagnostic-contracts.md");
    assert!(contract.contains("R0605"));
}

fn analysis(
    test: &str,
    program: &str,
    limits: AnalysisLimits,
    verify: impl for<'g, 't> Fn(&'t TypedReport<'g>, Compilability<'t, 'g>),
) {
    analysis_of_graph(test, program, limits, |_, typed, result| {
        verify(typed, result)
    });
}

fn analysis_of_graph(
    test: &str,
    program: &str,
    limits: AnalysisLimits,
    verify: impl for<'g, 't> Fn(&'g loader::Graph, &'t TypedReport<'g>, Compilability<'t, 'g>),
) {
    installed(test, |request| {
        fs::write(&request.entry, program).unwrap();
        let graph = loader::load_installed(request).unwrap();
        let typed = analyze_typed(&graph, limits).expect_finished("the typed run finishes");
        let analysis = ProgramAnalysis::new(&graph, &typed, limits);
        verify(&graph, &typed, analysis.compilability());
    });
}

#[test]
fn the_program_analysis_of_a_typed_receipt_is_the_compilable_program_rule() {
    let program = format!("{}\n{READY}ready(&\"x\");\n", super::IMPORTS);
    analysis(
        "compilable::the_program_analysis_of_a_typed_receipt_is_the_compilable_program_rule",
        &program,
        AnalysisLimits::default(),
        |typed, result| {
            assert!(typed.receipt().is_some());
            let program = compilable(result);
            let functions: Vec<_> = program.functions().iter().map(starts).collect();
            assert_eq!(functions, ["function ready"]);
        },
    );
}

#[test]
fn the_program_analysis_blocks_on_an_ownership_blocker() {
    let program = format!(
        "{}\n{READY}{MASK}ready(&\"x\");\nlet n = mask(3i32, 1i32);\n",
        super::IMPORTS
    );
    analysis_of_graph(
        "compilable::the_program_analysis_blocks_on_an_ownership_blocker",
        &program,
        AnalysisLimits::default(),
        |graph, typed, result| {
            let site = unsupported_site(graph, typed, result);
            assert_eq!(site.span.bytes(), b"a & b");
        },
    );
}

#[test]
fn the_unsupported_shape_helper_refuses_a_program_with_a_masked_finding() {
    let program = "import std::{log, panic};
import std::env::{inputs, args, Inputs, EnvError};
import std::collection::{get as at};
import std::string::append;
import std::option::Option;
function decode(source: &Inputs): Result<List<string>, EnvError> { return args(source); }
guard let snapshot = inputs() else { panic(\"a\"); }
guard let arguments = decode(&snapshot) else { panic(\"b\"); }
let name = match (at(&arguments, 1u64)) {
  Option.Some(given) => given,
  Option.None => &\"world\",
};
";
    analysis_of_graph(
        "compilable::the_unsupported_shape_helper_refuses_a_program_with_a_masked_finding",
        program,
        AnalysisLimits::default(),
        |graph, typed, result| {
            let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                unsupported_site(graph, typed, result);
            }))
            .expect_err("the helper accepted a program with a source finding");
            let message = refused
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| refused.downcast_ref::<&str>().copied())
                .unwrap_or_default();
            assert!(message.contains("a source finding is present"), "{message}");
        },
    );
}

#[test]
fn a_typed_finding_blocks_as_a_located_typed_rejection() {
    analysis(
        "compilable::a_typed_finding_blocks_as_a_located_typed_rejection",
        "function f(): bool { return 1i32; }\nfunction g(): bool { return 2i32; }\n",
        AnalysisLimits::default(),
        |typed, result| {
            assert!(typed.receipt().is_none());
            let Blocker::TypedRejected { findings } = blocked(result) else {
                panic!("expected TypedRejected")
            };
            let found: Vec<_> = findings
                .iter()
                .map(|finding| (finding.code, finding.site.span.bytes()))
                .collect();
            assert_eq!(found, [("R0100", &b"1i32"[..]), ("R0100", &b"2i32"[..])]);
        },
    );
}

#[test]
fn a_shape_typed_analysis_cannot_check_blocks_at_its_site() {
    analysis_of_graph(
        "compilable::a_shape_typed_analysis_cannot_check_blocks_at_its_site",
        "type Point = { x: i32; y: i32 };\nfunction shift(point: &mut Point): void { point.x += 1; }\n",
        AnalysisLimits::default(),
        |graph, typed, result| {
            assert!(typed.receipt().is_none());
            assert_eq!(typed.completion(), TypedCompletion::Incomplete);
            let site = unsupported_site(graph, typed, result);
            assert_eq!(site.module.path, "main.rill");
            assert_eq!(site.span.bytes(), b"point.x += 1;");
        },
    );
}

const SHIFT: &str =
    "type Point = { x: i32; y: i32 };\nfunction shift(point: &mut Point): void { point.x += 1; }\n";

fn typed_rejection_with_unfinished_typed_analysis(test: &str, program: &str, spans: &[&[u8]]) {
    analysis(test, program, AnalysisLimits::default(), |typed, result| {
        assert!(typed.receipt().is_none());
        assert_eq!(typed.completion(), TypedCompletion::Incomplete);
        let Blocker::TypedRejected { findings } = blocked(result) else {
            panic!("expected TypedRejected")
        };
        let found: Vec<_> = findings
            .iter()
            .map(|finding| (finding.code, finding.site.span.bytes()))
            .collect();
        let wanted: Vec<_> = spans.iter().map(|span| ("R0100", *span)).collect();
        assert_eq!(found, wanted);
    });
}

#[test]
fn a_typed_finding_before_a_shape_typed_analysis_cannot_check_blocks_as_a_typed_rejection() {
    typed_rejection_with_unfinished_typed_analysis(
        "compilable::a_typed_finding_before_a_shape_typed_analysis_cannot_check_blocks_as_a_typed_rejection",
        &format!("function f(): bool {{ return 1i32; }}\n{SHIFT}"),
        &[b"1i32"],
    );
}

#[test]
fn a_typed_finding_after_a_shape_typed_analysis_cannot_check_blocks_as_a_typed_rejection() {
    typed_rejection_with_unfinished_typed_analysis(
        "compilable::a_typed_finding_after_a_shape_typed_analysis_cannot_check_blocks_as_a_typed_rejection",
        &format!("{SHIFT}function f(): bool {{ return 1i32; }}\n"),
        &[b"1i32"],
    );
}

#[test]
fn two_typed_findings_around_a_shape_typed_analysis_cannot_check_block_in_source_order() {
    typed_rejection_with_unfinished_typed_analysis(
        "compilable::two_typed_findings_around_a_shape_typed_analysis_cannot_check_block_in_source_order",
        &format!(
            "function f(): bool {{ return 1i32; }}\n{SHIFT}function g(): bool {{ return 2i32; }}\n"
        ),
        &[b"1i32", b"2i32"],
    );
}

#[test]
fn a_mismatched_let_blocks_as_a_typed_rejection_although_typed_analysis_cannot_finish() {
    typed_rejection_with_unfinished_typed_analysis(
        "compilable::a_mismatched_let_blocks_as_a_typed_rejection_although_typed_analysis_cannot_finish",
        "let flag: bool = true;\nlet n: i32 = flag;\n",
        &[b"flag"],
    );
}

#[test]
fn hello_world_is_compilable_with_the_log_body_among_its_functions_in_both_modes() {
    installed(
        "compilable::hello_world_is_compilable_with_the_log_body_among_its_functions_in_both_modes",
        |request| {
            for source in [
                "import std::log;\n\nlog(\"hello world\");\n",
                "import std::log;\nlet s = \"x\";\nlog(&s);\n",
            ] {
                fs::write(&request.entry, source).unwrap();
                for test_mode in [false, true] {
                    let request = InstalledRequest {
                        test_mode,
                        ..request.clone()
                    };
                    let graph = loader::load_installed(request).unwrap();
                    let limits = AnalysisLimits::default();
                    let typed =
                        analyze_typed(&graph, limits).expect_finished("the typed run finishes");
                    assert!(typed.receipt().is_some());
                    let analysis = ProgramAnalysis::new(&graph, &typed, limits);
                    let program = compilable(analysis.compilability());
                    assert_eq!(program.startup().site().module.path, "main.rill");
                    let functions: Vec<_> = program
                        .functions()
                        .iter()
                        .map(|body| (body.site().module.path.clone(), starts(body)))
                        .collect();
                    assert_eq!(
                        functions,
                        [("output.rill".to_owned(), "implement log".to_owned())]
                    );
                }
            }
        },
    );
}

#[test]
fn an_edge_the_walk_does_not_follow_blocks_at_its_site() {
    use compiler::analysis::compilable::unfollowed_edge;
    use compiler::analysis::ownership::Dependency;
    use compiler::analysis::typed::CollectionOperation;
    let program = format!("{READY}ready(&\"x\");\n");
    check(
        "compilable::an_edge_the_walk_does_not_follow_blocks_at_its_site",
        &program,
        "",
        |_, _, report| {
            let real = report
                .roots()
                .iter()
                .find(|root| root.owner() == BodyOwner::Startup && !root.dependencies().is_empty())
                .and_then(|root| root.dependencies().first().copied())
                .unwrap();
            assert!(matches!(real.contract, DependencyContract::OrdinaryCall));
            let bridge = real.declaration;
            let operation = CollectionOperation::Get;
            let unfollowed = [
                DependencyContract::SynchronousListArrows {
                    body: 1,
                    arrow_bodies: [2, 3],
                },
                DependencyContract::ScopedJoin {
                    bridge,
                    arrow_bodies: [2, 3],
                },
                DependencyContract::BuiltinDispose,
                DependencyContract::ProtectedRelease { entry: bridge },
                DependencyContract::ListI32Disposal { bridge },
                DependencyContract::ListI32Iteration { operation, bridge },
                DependencyContract::ListTextCollection { operation, bridge },
                DependencyContract::ListOptionTextCollection { operation, bridge },
                DependencyContract::OptionTextElementDisposal {
                    some: bridge,
                    none: bridge,
                    bridge,
                },
                DependencyContract::ListRecordTextCollection { operation, bridge },
                DependencyContract::RecordTextElementDisposal {
                    record: bridge,
                    bridge,
                },
                DependencyContract::ResultConstructor,
                DependencyContract::FreshResultConstructor {
                    variant: bridge,
                    wrapper: bridge,
                    storage_source: std::path::Path::new("error.rs"),
                },
                DependencyContract::FreshResultErrorDisposal {
                    origin: 1,
                    variant: bridge,
                    storage_source: std::path::Path::new("error.rs"),
                },
                DependencyContract::RetainedErrorDisplay,
            ];
            for contract in unfollowed {
                let edge = Dependency { contract, ..real };
                let site = unfollowed_edge(&edge).unwrap_or_else(|| panic!("{contract:?}"));
                assert_eq!(site.node, real.site.node, "{contract:?}");
                assert_eq!(site.span.bytes(), real.site.span.bytes(), "{contract:?}");
            }
            for contract in [
                DependencyContract::ListTextCollection {
                    operation: CollectionOperation::DisposeList,
                    bridge,
                },
                DependencyContract::ListTextElementDisposal { bridge },
                DependencyContract::ListElementDisposal {
                    bridge,
                    element: ElementDisposal::Owner(bridge),
                },
                DependencyContract::ListLookup { bridge },
                DependencyContract::OrdinaryCall,
                DependencyContract::DeclaredSignature,
                DependencyContract::DeclaredOnceInvocation {
                    invocation: 1,
                    origin: 2,
                },
                DependencyContract::DeclaredSharedInvocation {
                    invocation: 1,
                    origin: 2,
                },
                DependencyContract::ActiveDisposer,
            ] {
                let edge = Dependency { contract, ..real };
                assert!(unfollowed_edge(&edge).is_none(), "{contract:?}");
            }
        },
    );
}

const GENERIC_KEEP: &str = "function keep<T>(value: T): void {}\n";

#[test]
fn a_generic_function_reached_only_with_strings_is_compilable_and_names_its_shape() {
    let program = format!(
        "{GENERIC_KEEP}function relay<U>(value: U): void {{ keep(value); }}\nlet s = \"b\";\nkeep(\"a\");\nkeep(&s);\nrelay(\"c\");\n"
    );
    check(
        "compilable::a_generic_function_reached_only_with_strings_is_compilable_and_names_its_shape",
        &program,
        "",
        |graph, typed, report| {
            let program = compilable(rule(graph, typed, report));
            let functions: Vec<_> = program.functions().iter().map(starts).collect();
            assert_eq!(functions, ["function keep<T>", "function relay<U>"]);
            assert_shapes(
                &program,
                &[
                    Shape::Goto,
                    Shape::Return,
                    Shape::FinishStartup,
                    Shape::Nothing,
                    Shape::InitializeText,
                    Shape::BorrowShared,
                    Shape::MoveInto,
                    Shape::Call,
                    Shape::GenericCall,
                    Shape::Cleanup,
                    Shape::DropText,
                    Shape::TextParameter,
                    Shape::TextViewParameter,
                    Shape::VoidResult,
                ],
            );
        },
    );
}

#[test]
fn a_generic_function_reached_with_a_type_the_backend_does_not_lower_blocks_at_that_call() {
    let program = format!("{GENERIC_KEEP}let mut s = \"a\";\nkeep(\"a\");\nkeep(&mut s);\n");
    check(
        "compilable::a_generic_function_reached_with_a_type_the_backend_does_not_lower_blocks_at_that_call",
        &program,
        "",
        |graph, typed, report| {
            assert_eq!(
                root_of(report, b"function keep").completion(),
                Completion::Checked
            );
            let site = unsupported_site(graph, typed, rule(graph, typed, report));
            assert_eq!(site.span.bytes(), b"keep(&mut s)");
        },
    );
}

#[test]
fn a_generic_function_instantiated_with_a_parameter_type_the_backend_does_not_lower_blocks_at_that_call()
 {
    let program = format!(
        "{GENERIC_KEEP}function wrap<U>(value: &U): void {{ keep(value); }}\nlet s = \"a\";\nlet view = &s;\nwrap(&s);\nwrap(&view);\n"
    );
    check(
        "compilable::a_generic_function_instantiated_with_a_parameter_type_the_backend_does_not_lower_blocks_at_that_call",
        &program,
        "",
        |graph, typed, report| {
            let site = unsupported_site(graph, typed, rule(graph, typed, report));
            assert_eq!(site.span.bytes(), b"wrap(&view)");
        },
    );
}

const HELLO: &str = "import std::{log, panic};
import std::env::{inputs, args};
import std::collection::{get as at};
import std::string::append;
import std::option::Option;

guard let snapshot = inputs() else {
  panic(\"startup inputs are unavailable\");
}
guard let arguments = args(&snapshot) else {
  panic(\"an argument is not valid UTF-8\");
}

let name = match (at(&arguments, 1u64)) {
  Option.Some(given) => given,
  Option.None => &\"world\",
};

let mut greeting = \"Hello \";
append(&mut greeting, name);
log(&greeting);
";

#[test]
fn the_acceptance_program_is_compilable_in_both_load_modes_and_names_what_it_uses() {
    let main = format!("{}\n{HELLO}", super::IMPORTS);
    fixture_with_main(
        "compilable::the_acceptance_program_is_compilable_in_both_load_modes_and_names_what_it_uses",
        &main,
        &[""],
        |_, _, graph, receipt, typed| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let program = compilable(rule(graph, typed, &report));
            assert_eq!(program.startup().site().module.path, "main.rill");
            let functions: Vec<_> = program
                .functions()
                .iter()
                .map(|body| (body.site().module.path.clone(), starts(body)))
                .collect();
            assert_eq!(
                functions,
                [
                    ("env.rill".to_owned(), "function inputs".to_owned()),
                    ("output.rill".to_owned(), "implement panic".to_owned()),
                    ("env.rill".to_owned(), "function args".to_owned()),
                    (
                        "collection.rill".to_owned(),
                        "implement<T> get<&List<T>, u64, &T>".to_owned()
                    ),
                    ("string.rill".to_owned(), "function append".to_owned()),
                    ("output.rill".to_owned(), "implement log".to_owned()),
                ]
            );
            assert_shapes(
                &program,
                &[
                    Shape::Goto,
                    Shape::Return,
                    Shape::FinishStartup,
                    Shape::Nothing,
                    Shape::InitializeText,
                    Shape::BorrowStaticText,
                    Shape::BorrowShared,
                    Shape::BorrowExclusive,
                    Shape::ReborrowExclusive,
                    Shape::CopyInto,
                    Shape::Call,
                    Shape::GenericCall,
                    Shape::WriteLine,
                    Shape::AppendText,
                    Shape::Panic,
                    Shape::Cleanup,
                    Shape::EndStorage,
                    Shape::DropText,
                    Shape::Branch,
                    Shape::InitializeInteger,
                    Shape::TestVariant,
                    Shape::TakePayload,
                    Shape::Export,
                    Shape::DisposeListText,
                    Shape::DisposeListBytes,
                    Shape::TextParameter,
                    Shape::TextViewParameter,
                    Shape::ExclusiveTextParameter,
                    Shape::ReferenceParameter,
                    Shape::ScalarParameter,
                    Shape::AggregateResult,
                    Shape::VoidResult,
                    Shape::NeverResult,
                ],
            );
        },
    );
}

#[test]
fn the_startup_inputs_alone_are_cleaned_by_the_bytes_list_disposal_and_never_by_a_text_drop() {
    let program = "import std::panic;\nimport std::env::inputs;\nguard let snapshot = inputs() else { panic(\"a\"); }\n";
    check(
        "compilable::the_startup_inputs_alone_are_cleaned_by_the_bytes_list_disposal_and_never_by_a_text_drop",
        program,
        "",
        |graph, typed, report| {
            let program = compilable(rule(graph, typed, report));
            assert_shapes(
                &program,
                &[
                    Shape::Goto,
                    Shape::Return,
                    Shape::FinishStartup,
                    Shape::Nothing,
                    Shape::InitializeText,
                    Shape::BorrowShared,
                    Shape::Call,
                    Shape::Panic,
                    Shape::Cleanup,
                    Shape::EndStorage,
                    Shape::Branch,
                    Shape::TestVariant,
                    Shape::TakePayload,
                    Shape::Export,
                    Shape::DisposeListBytes,
                    Shape::TextParameter,
                    Shape::AggregateResult,
                    Shape::NeverResult,
                ],
            );
        },
    );
}

const CLOSED_ERR: &str = "import std::result::{Result, Err as Build};\nimport std::error::display;\ntype Local = {};\nimplement display(e: &Local): string { return \"local\"; }\nimplement<T> Build<T, Local>(e: Local): Result<T, Local> { return Build(e); }\n";

const UNSUPPORTED_LINE: &str =
    "type Point = { x: i32; y: i32 };\nfunction shift(point: &mut Point): void { point.x += 1; }\n";

fn assert_helper_refusal_names(test: &str, program: &str, names: &str) {
    installed(&format!("compilable::{test}"), |request| {
        fs::write(&request.entry, program).unwrap();
        let graph = loader::load_installed(request).unwrap();
        let typed = analyze_typed(&graph, AnalysisLimits::default())
            .expect_finished("the typed run finishes");
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_no_source_finding(&graph, &typed);
        }))
        .expect_err("the helper accepted a program with a source finding");
        let message = refused
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| refused.downcast_ref::<&str>().copied())
            .unwrap_or_default();
        assert!(message.contains("a source finding is present"), "{message}");
        assert!(message.contains(names), "{message}");
    });
}

fn assert_helper_refuses(test: &str, program: &str) {
    assert_helper_refusal_names(test, program, "");
}

fn assert_helper_refuses_beside_an_unsupported_line(test: &str, program: &str) {
    assert_helper_refuses(test, &format!("{program}{UNSUPPORTED_LINE}"));
}

#[test]
fn the_unsupported_shape_helper_refuses_a_program_with_a_body_finding() {
    assert_helper_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_helper_refuses_a_program_with_a_body_finding",
        "function f(): bool { return 1i32; }\n",
    );
}

#[test]
fn the_unsupported_shape_helper_refuses_a_program_with_an_annotation_finding() {
    assert_helper_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_helper_refuses_a_program_with_an_annotation_finding",
        "type B = { x: Missing; };\n",
    );
}

#[test]
fn the_unsupported_shape_helper_refuses_a_program_with_a_public_interface_finding() {
    assert_helper_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_helper_refuses_a_program_with_a_public_interface_finding",
        "type Hidden = { value: bool };\nexport enum Bad { Tag([Hidden,bool]) }\n",
    );
}

#[test]
fn the_unsupported_shape_helper_refuses_a_program_with_a_discarded_result() {
    assert_helper_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_helper_refuses_a_program_with_a_discarded_result",
        "import std::{Result, Err};\nfunction f(): bool { let owed = Err<bool,i32>(1i32); return true; }\n",
    );
}

#[test]
fn the_unsupported_shape_helper_refuses_a_program_with_a_declaration_issue() {
    assert_helper_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_helper_refuses_a_program_with_a_declaration_issue",
        "type A = { x: i32; x: i32; };\n",
    );
}

#[test]
fn the_unsupported_shape_helper_refuses_a_program_with_a_duplicate_conversion_pair() {
    assert_helper_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_helper_refuses_a_program_with_a_duplicate_conversion_pair",
        "import std::convert::into;\nimport std::convert::into as from;\ntype Local = {};\nimplement into<Local>(value: bool): Local { return Local {}; }\nimplement from<Local>(value: bool): Local { return Local {}; }\n",
    );
}

#[test]
fn the_unsupported_shape_helper_refuses_a_program_with_a_protected_conversion_pair() {
    assert_helper_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_helper_refuses_a_program_with_a_protected_conversion_pair",
        "import std::convert::into;\nimplement into<u8>(value: i32): u8 { return 0u8; }\n",
    );
}

#[test]
fn the_unsupported_shape_helper_refuses_a_program_with_a_conversion_outside_its_endpoints_modules()
{
    assert_helper_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_helper_refuses_a_program_with_a_conversion_outside_its_endpoints_modules",
        "import std::convert::into;\nimplement into<i32>(value: &string): i32 { return 0i32; }\n",
    );
}

#[test]
fn the_unsupported_shape_helper_refuses_a_program_with_an_ownership_overlap() {
    assert_helper_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_helper_refuses_a_program_with_an_ownership_overlap",
        "import std::mutex::LockGuard;\nimport std::core::dispose as release;\ntype Payload = { id: i32; }\nimplement release(value: LockGuard<Payload>): void { }\n",
    );
}

#[test]
fn the_unsupported_shape_helper_refuses_a_program_with_a_collection_overlap() {
    assert_helper_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_helper_refuses_a_program_with_a_collection_overlap",
        "import std::collection::List;\nimport std::iter::{OwnedListIter, iterate};\ntype Key = { value: i32 };\nimplement iterate<List<Key>, OwnedListIter<Key>>(source: List<Key>): OwnedListIter<Key> { while (true) {} }\n",
    );
}

#[test]
fn the_unsupported_shape_helper_refuses_a_program_with_a_primitive_overlap() {
    assert_helper_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_helper_refuses_a_program_with_a_primitive_overlap",
        "import std::core::copy as clone;\nimplement clone(value: &i32): i32 { return *value; }\n",
    );
}

#[test]
fn the_unsupported_shape_helper_refuses_a_program_with_a_closed_err_registration() {
    assert_helper_refusal_names(
        "the_unsupported_shape_helper_refuses_a_program_with_a_closed_err_registration",
        &format!("{CLOSED_ERR}{UNSUPPORTED_LINE}"),
        "a standard constructor that no implementation may replace",
    );
}

#[test]
fn the_unsupported_shape_helper_refuses_a_program_that_uses_a_value_after_it_moved() {
    assert_helper_refuses(
        "the_unsupported_shape_helper_refuses_a_program_that_uses_a_value_after_it_moved",
        "import std::log;\nlet s = \"a\";\nlog(s);\nlog(s);\n",
    );
}

macro_rules! refused_scalar {
    ($test:ident, $program:expr, $site:expr, $cost:expr, $old:expr) => {
        #[test]
        fn $test() {
            assert_rule_cost(
                concat!("compilable::", stringify!($test)),
                $program,
                Verdict::Incomplete($site),
                $cost,
                $old,
            );
        }
    };
}

#[test]
fn the_rule_meters_a_checked_subtraction_program_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_checked_subtraction_program_exactly",
        "function minus(a: i32, b: i32): i32 { return a - b; }\nlet n = minus(3, 1);\n",
        Verdict::Compilable,
        (15414, 372),
        None,
    );
}

#[test]
fn the_rule_meters_a_grouped_subtraction_program_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_grouped_subtraction_program_exactly",
        "function minus(a: i32, b: i32): i32 { return (((a - b))); }\nlet n = minus(3, 1);\n",
        Verdict::Compilable,
        (15420, 375),
        None,
    );
}

#[test]
fn the_rule_meters_a_negation_program_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_negation_program_exactly",
        "function neg(a: i32): i32 { return -a; }\nlet n = neg(3);\n",
        Verdict::Compilable,
        (15399, 367),
        None,
    );
}

#[test]
fn the_rule_meters_a_match_on_a_number_program_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_match_on_a_number_program_exactly",
        "function pick(a: i32): i32 { return match (a) { 1 => 2, _ => 3 }; }\nlet n = pick(1);\n",
        Verdict::Compilable,
        (15439, 385),
        Some((13103, 319)),
    );
}

#[test]
fn the_rule_meters_if_on_a_named_bool_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_if_on_a_named_bool_exactly",
        "function ready(text: &string): void {}\nlet ok = 1i32 == 1i32;\nif (ok) { ready(&\"x\"); }\n",
        Verdict::Compilable,
        (15435, 384),
        Some((15355, 360)),
    );
}

#[test]
fn the_rule_meters_grouped_if_on_a_named_bool_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_grouped_if_on_a_named_bool_exactly",
        "function ready(text: &string): void {}\nlet ok = 1i32 == 1i32;\nif (((ok))) { ready(&\"x\"); }\n",
        Verdict::Compilable,
        (15439, 386),
        Some((15359, 362)),
    );
}

#[test]
fn the_rule_meters_a_bool_equality_program_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_bool_equality_program_exactly",
        "let v = true == true;\n",
        Verdict::Compilable,
        (15111, 343),
        Some((12993, 317)),
    );
}

#[test]
fn the_rule_meters_a_grouped_bool_equality_program_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_grouped_bool_equality_program_exactly",
        "let v = (((true == true)));\n",
        Verdict::Compilable,
        (15117, 346),
        Some((12993, 317)),
    );
}

#[test]
fn the_rule_meters_a_bool_result_equality_program_exactly() {
    assert_rule_cost(
        "compilable::the_rule_meters_a_bool_result_equality_program_exactly",
        "function yes(): bool { return true; }\nlet v = yes() == yes();\n",
        Verdict::Compilable,
        (15485, 366),
        Some((13103, 319)),
    );
}

refused_scalar!(
    the_rule_blocks_a_bitwise_and_at_its_site_exactly,
    "function mask(a: i32, b: i32): i32 { return a & b; }\nlet n = mask(3i32, 1i32);\n",
    b"a & b",
    (13103, 319),
    None
);

#[test]
fn shape_all_covers_every_variant_exactly_once() {
    fn ordinal(shape: Shape) -> usize {
        match shape {
            Shape::Goto => 0,
            Shape::Return => 1,
            Shape::FinishStartup => 2,
            Shape::FinishExpectation => 3,
            Shape::Nothing => 4,
            Shape::InitializeText => 5,
            Shape::BorrowStaticText => 6,
            Shape::BorrowShared => 7,
            Shape::BorrowExclusive => 8,
            Shape::ReborrowExclusive => 9,
            Shape::CopyInto => 10,
            Shape::InstallScalar => 11,
            Shape::MoveInto => 12,
            Shape::Observe => 13,
            Shape::Call => 14,
            Shape::GenericCall => 15,
            Shape::WriteLine => 16,
            Shape::AppendText => 17,
            Shape::Panic => 18,
            Shape::Cleanup => 19,
            Shape::EndStorage => 20,
            Shape::DropText => 21,
            Shape::Branch => 22,
            Shape::InitializeInteger => 23,
            Shape::InitializeBoolean => 24,
            Shape::CheckedAddI32 => 25,
            Shape::CheckedMulI32 => 26,
            Shape::CheckedSubI32 => 27,
            Shape::CheckedDivI32 => 28,
            Shape::CheckedRemI32 => 29,
            Shape::NegateI32 => 30,
            Shape::EqualI32 => 31,
            Shape::TestVariant => 32,
            Shape::TakePayload => 33,
            Shape::Export => 34,
            Shape::DisposeListText => 35,
            Shape::DisposeListBytes => 36,
            Shape::TextParameter => 37,
            Shape::TextViewParameter => 38,
            Shape::ExclusiveTextParameter => 39,
            Shape::ReferenceParameter => 40,
            Shape::ScalarParameter => 41,
            Shape::AggregateResult => 42,
            Shape::ScalarResult => 43,
            Shape::VoidResult => 44,
            Shape::NeverResult => 45,
        }
    }
    const VARIANTS: usize = 46;
    let listed: std::collections::BTreeSet<usize> =
        Shape::ALL.iter().map(|shape| ordinal(*shape)).collect();
    assert_eq!(listed.len(), Shape::ALL.len(), "a shape is listed twice");
    assert_eq!(
        listed,
        (0..VARIANTS).collect::<std::collections::BTreeSet<_>>(),
        "Shape::ALL omits a variant"
    );
}
