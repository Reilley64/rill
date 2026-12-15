use compiler::analysis::ownership::{Completion, GraphReport, Operation, analyze_ownership};
use compiler::analysis::scalars::{BodyOwner, Site};
use compiler::analysis::typed::analyze_typed;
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
    [false, true].map(|test_mode| {
        let request = InstalledRequest {
            entry: app.join(entry),
            test_mode,
            ..request.clone()
        };
        let outcome = panic::catch_unwind(AssertUnwindSafe(|| outcome(request, app)))
            .unwrap_or_else(|payload| {
                Outcome::Panicked(
                    payload
                        .downcast_ref::<&str>()
                        .map(|text| text.to_string())
                        .or_else(|| payload.downcast_ref::<String>().cloned())
                        .unwrap_or_default(),
                )
            });
        ModeSummary { test_mode, outcome }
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

fn outcome(request: InstalledRequest, app: &Path) -> Outcome {
    let graph = match loader::load_installed(request) {
        Ok(graph) => graph,
        Err(Run::ResourceLimit(limited)) => {
            return Outcome::LoadFailed {
                kind: "ResourceLimit".to_owned(),
                code: None,
                message: limited.message.replace(&app.display().to_string(), "<app>"),
                text: limited
                    .span
                    .as_ref()
                    .map(|span| span.bytes().escape_ascii().to_string())
                    .unwrap_or_default(),
            };
        }
        Err(Run::Finished(failure)) => {
            let first = failure.findings.first();
            return Outcome::LoadFailed {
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
            };
        }
    };
    let typed = match analyze_typed(&graph, AnalysisLimits::default()) {
        Run::Finished(typed) => typed,
        Run::ResourceLimit(limited) => {
            return Outcome::Analysed {
                typed: "ResourceLimit".to_owned(),
                typed_statistics: limited.statistics(),
                graph: None,
            };
        }
    };
    let graph = typed.receipt().map(|receipt| {
        match analyze_ownership(&receipt, AnalysisLimits::default()) {
            Run::Finished(report) => finished_graph(&graph, &report),
            Run::ResourceLimit(limited) => GraphSummary {
                completion: "ResourceLimit".to_owned(),
                roots: limited
                    .known_roots()
                    .unwrap_or_default()
                    .iter()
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
        }
    });
    Outcome::Analysed {
        typed: format!("{:?}", typed.completion()),
        typed_statistics: typed.statistics(),
        graph,
    }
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
