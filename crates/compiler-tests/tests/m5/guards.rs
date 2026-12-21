use super::roots::assert_limits;
use super::*;
use compiler::analysis::ownership::{
    GraphReport, Place, RootReport, analyze_ownership, lower_root,
};
use compiler::analysis::scalars::BodyOwner;
use std::collections::BTreeMap;

#[path = "guards/env_carriers.rs"]
mod env_carriers;
#[path = "guards/option.rs"]
mod option;
#[path = "guards/result.rs"]
mod result;

pub(super) type Triple = (usize, usize, usize);

pub(super) fn programs(
    test: &str,
    sources: &[&str],
    verify: impl Fn(usize, &loader::Graph, &TypedReceipt<'_, '_>),
) {
    installed(test, |request| {
        for (index, source) in sources.iter().enumerate() {
            fs::write(&request.entry, format!("{}\n{source}", super::IMPORTS)).unwrap();
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                let graph = loader::load_installed(request).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().expect("typed receipt");
                verify(index, &graph, &receipt);
            }
        }
    });
}

fn text(place: &Place<'_>) -> String {
    let root = String::from_utf8_lossy(place.root.span.bytes()).into_owned();
    match (place.projection, place.field()) {
        (None, _) => root,
        (Some(_), Some(field)) => format!("{root}.{}", field.name.as_deref().unwrap()),
        (Some(projection), None) => panic!("unexpected projection {projection:?}"),
    }
}

fn declaration(report: &GraphReport<'_>, id: &loader::DeclarationId) -> String {
    let root = report
        .roots()
        .iter()
        .find(|root| root.owner() == BodyOwner::Declaration(id))
        .unwrap();
    let source = String::from_utf8_lossy(root.site().span.bytes()).into_owned();
    source[..source.find(" {").unwrap_or(source.len())].to_owned()
}

fn operation(report: &GraphReport<'_>, operation: &Operation<'_>) -> String {
    match operation {
        Operation::None => "none".to_owned(),
        Operation::Initialize(place) => format!("init {}", text(place)),
        Operation::Copy {
            from,
            into: Some(into),
        } => format!("copy {} into {}", text(from), text(into)),
        Operation::Move {
            from,
            into: Some(into),
        } => format!("move {} into {}", text(from), text(into)),
        Operation::Copy { from, into: None } => format!("copy {}", text(from)),
        Operation::Move { from, into: None } => format!("move {}", text(from)),
        Operation::Call { callee: id, .. } => format!("call {}", declaration(report, id)),
        Operation::TestVariant { operand, .. } => format!("test {}", text(operand)),
        Operation::TakeOptionPayload { operand, into } => {
            format!("take {} into {}", text(operand), text(into))
        }
        Operation::TakeResultSuccess { operand, into } => format!(
            "take success {} into {}",
            text(operand),
            into.as_ref().map_or("nothing".to_owned(), text)
        ),
        Operation::CopyOptionPayload { operand, into } => {
            format!("copy payload {} into {}", text(operand), text(into))
        }
        Operation::Drop(place) => format!("drop {}", text(place)),
        Operation::EndEmptyOption(place) => format!("end empty {}", text(place)),
        Operation::Export(place) => format!("export {}", text(place)),
        Operation::ConstructVariant { payload, into, .. } => format!(
            "construct {} into {}",
            payload.as_ref().map_or("none".to_owned(), text),
            text(into)
        ),
        Operation::Cleanup(actions) => {
            let actions: Vec<_> = actions
                .iter()
                .map(|action| match action {
                    Obligation::EndStorage(place) => format!("end {}", text(place)),
                    Obligation::Drop(place) => format!("drop {}", text(place)),
                    Obligation::DropOptionPayload { operand, .. } => {
                        format!("drop payload {}", text(operand))
                    }
                    Obligation::DisposeList { operand, .. } => {
                        format!("dispose list {}", text(operand))
                    }
                    other => panic!("unexpected cleanup {:.80}", format!("{other:?}")),
                })
                .collect();
            format!("cleanup [{}]", actions.join("; "))
        }
        other => panic!("unexpected operation {:.80}", format!("{other:?}")),
    }
}
pub(super) fn trace(report: &GraphReport<'_>, mir: &Mir<'_>) -> Vec<String> {
    struct Walk<'a, 'g> {
        report: &'a GraphReport<'g>,
        mir: &'a Mir<'g>,
        seen: BTreeMap<usize, usize>,
        lines: Vec<String>,
    }
    impl Walk<'_, '_> {
        fn walk(&mut self, mut pc: usize) {
            loop {
                if let Some(label) = self.seen.get(&pc) {
                    self.lines.push(format!("goto {label}"));
                    return;
                }
                let label = self.seen.len();
                self.seen.insert(pc, label);
                let block = &self.mir.blocks[pc];
                self.lines.push(format!(
                    "{label}: {}",
                    operation(self.report, &block.operation)
                ));
                match block.terminator {
                    Terminator::Goto(next) => pc = next,
                    Terminator::Branch { yes, no } | Terminator::BranchOn { yes, no, .. } => {
                        self.lines.push("yes:".to_owned());
                        self.walk(yes);
                        self.lines.push("no:".to_owned());
                        self.walk(no);
                        return;
                    }
                    Terminator::Return => {
                        self.lines.push("return".to_owned());
                        return;
                    }
                    Terminator::FinishStartup => {
                        self.lines.push("finish startup".to_owned());
                        return;
                    }
                    Terminator::FinishExpectation => {
                        self.lines.push("finish expectation".to_owned());
                        return;
                    }
                }
            }
        }
    }
    let mut walk = Walk {
        report,
        mir,
        seen: BTreeMap::new(),
        lines: Vec::new(),
    };
    walk.walk(mir.entry);
    walk.lines
}

pub(super) fn root<'a, 'g>(
    graph: &loader::Graph,
    report: &'a GraphReport<'g>,
    name: &str,
) -> &'a RootReport<'g> {
    report
        .roots()
        .iter()
        .find(|root| match (root.owner(), name) {
            (BodyOwner::Startup, "startup") => root.site().module.path == "main.rill",
            (BodyOwner::Declaration(id), name) => {
                id.module.path == "main.rill"
                    && graph
                        .modules()
                        .iter()
                        .flat_map(|module| module.declarations.iter())
                        .any(|d| d.id == *id && d.name.as_deref() == Some(name))
            }
            _ => false,
        })
        .unwrap_or_else(|| panic!("no root {name}"))
}
pub(super) fn assert_graph_caps(
    receipt: &TypedReceipt<'_, '_>,
    report: &GraphReport<'_>,
    (work, entries, depth): Triple,
    context: &str,
) {
    crate::limit::assert_triple(report, (work, entries, depth), context);
    if crate::limit::reporting() {
        return;
    }
    let limits = AnalysisLimits {
        max_work: work,
        max_entries: entries,
        max_depth: depth,
    };
    let exact = analyze_ownership(receipt, limits).expect_finished("the ownership run finishes");
    assert_eq!(exact.completion(), report.completion(), "{context}");
    let stats = exact.statistics();
    assert_eq!(
        (stats.work, stats.entries, stats.max_depth),
        (work, entries, depth),
        "{context}"
    );
    for short in [
        AnalysisLimits {
            max_work: work - 1,
            ..limits
        },
        AnalysisLimits {
            max_entries: entries - 1,
            ..limits
        },
        AnalysisLimits {
            max_depth: depth - 1,
            ..limits
        },
    ] {
        crate::limit::assert_graph_limit(&analyze_ownership(receipt, short));
    }
}

pub(super) type Moved<'a> = &'a [(&'a str, Triple, Triple)];

pub(super) fn assert_old_caps(
    receipt: &TypedReceipt<'_, '_>,
    graph: &loader::Graph,
    name: &str,
    row: &str,
    moved: Moved<'_>,
) {
    let Some((_, targeted, whole)) = moved.iter().find(|(moved, ..)| *moved == row) else {
        return;
    };
    let module = graph
        .modules()
        .iter()
        .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
        .unwrap();
    let declaration = module
        .declarations
        .iter()
        .find(|d| d.name.as_deref() == Some(name));
    let owner = declaration.map_or(BodyOwner::Startup, |d| BodyOwner::Declaration(&d.id));
    assert_old_targeted_cap(receipt, module, owner, *targeted);
    assert_old_graph_cap(receipt, *whole);
}

pub(super) fn assert_targeted_caps(
    receipt: &TypedReceipt<'_, '_>,
    graph: &loader::Graph,
    name: &str,
    caps: Triple,
) {
    let module = graph
        .modules()
        .iter()
        .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
        .unwrap();
    let declaration = module
        .declarations
        .iter()
        .find(|d| d.name.as_deref() == Some(name));
    let owner = declaration.map_or(BodyOwner::Startup, |d| BodyOwner::Declaration(&d.id));
    let report = lower_root(receipt, module, owner, AnalysisLimits::default())
        .unwrap()
        .expect_finished("the root lowering finishes");
    assert_limits(receipt, module, owner, &report, caps);
}
