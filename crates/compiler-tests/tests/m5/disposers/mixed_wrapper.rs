use super::*;
use compiler::analysis::ownership::{
    DependencyContract, GraphCompletion, GraphReport, Place, RootReport, analyze_ownership,
};

const SOURCE: &str = r#"
            import std::core::dispose as release;
            type Plain = { plainHead: string; plainLock: LockGuard<i32>; plainTail: string; }
            function mixedWrapper(owned: Plain, view: &Plain): &Plain { return view; }
            function mixedGrouped(owned: Plain, view: &Plain): &Plain { return ((view)); }
            function mixedExplicit(owned: Plain, view: &Plain): &Plain {
                let held = owned.plainLock;
                dispose(held);
                return view;
            }
            function guardBesideView(owned: LockGuard<i32>, view: &Plain): &Plain { return view; }
            function wrapperReferenceOnly(view: &Plain): &Plain { return view; }
            function exclusiveWrapper(owned: Plain, view: &mut Plain): &mut Plain { return view; }
            function guardForward(owned: Plain, view: &LockGuard<i32>): &LockGuard<i32> { return view; }
            type Kept = { keptHead: string; keptLock: LockGuard<i32>; }
            implement release(value: Kept): void { }
            function disposedGuardForward(owned: Kept, view: &LockGuard<i32>): &LockGuard<i32> {
                release(owned);
                return view;
            }
            function disposedWrapperForward(owned: Kept, view: &Kept): &Kept {
                release(owned);
                return view;
            }
"#;

fn named<'g>(module: &'g loader::Module, name: &str) -> &'g loader::Declaration {
    module
        .declarations
        .iter()
        .find(|d| d.name.as_deref() == Some(name))
        .unwrap()
}

fn graph_root<'a, 'g>(
    graph: &'a GraphReport<'g>,
    module: &'g loader::Module,
    name: &str,
) -> &'a RootReport<'g> {
    let node = named(module, name).node;
    graph
        .roots()
        .iter()
        .find(|r| r.site().module == &module.key && r.site().node == node)
        .unwrap()
}

fn text(place: &Place<'_>) -> String {
    let root = String::from_utf8_lossy(place.root.span.bytes()).into_owned();
    match place.projection {
        None => root,
        Some(_) => format!("{root}.{}", place.field().unwrap().name.as_deref().unwrap()),
    }
}

fn kind(value: &impl std::fmt::Debug) -> String {
    let debug = format!("{value:?}");
    debug[..debug.find([' ', '(', '{']).unwrap_or(debug.len())].to_string()
}

fn sequence(mir: &Mir<'_>) -> Vec<(&'static str, String)> {
    let blocks = straight_blocks(mir, mir.entry);
    assert!(matches!(
        blocks.last().unwrap().terminator,
        Terminator::Return
    ));
    let mut events = Vec::new();
    for block in blocks {
        match &block.operation {
            Operation::None => {}
            Operation::Initialize(place) => events.push(("init", text(place))),
            Operation::Copy { from, into } | Operation::Move { from, into } => events.push((
                if matches!(block.operation, Operation::Copy { .. }) {
                    "copy"
                } else {
                    "move"
                },
                match into {
                    Some(to) => format!("{} -> {}", text(from), text(to)),
                    None => text(from),
                },
            )),
            Operation::Export(place) => events.push(("export", text(place))),
            Operation::Cleanup(actions) => {
                for action in actions {
                    events.push(match action {
                        Obligation::EndStorage(place) => ("end", text(place)),
                        Obligation::Drop(place) => ("drop", text(place)),
                        Obligation::ReleaseGuard { operand, .. } => ("release", text(operand)),
                        Obligation::InvokeDisposer { operand, .. } => ("disposer", text(operand)),
                        other => panic!("unexpected cleanup {}", kind(other)),
                    });
                }
            }
            other => panic!("unexpected operation {}", kind(other)),
        }
    }
    events
}

fn owned_events(events: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
    events.iter().map(|(k, p)| (*k, p.to_string())).collect()
}

#[test]
fn mixed_wrapper_exports_the_view_then_cleans_the_owned_wrapper() {
    probe(
        "disposers::mixed_wrapper::mixed_wrapper_exports_the_view_then_cleans_the_owned_wrapper",
        SOURCE,
        |_, module, receipt| {
            let query = |name: &str| {
                let id = &named(module, name).id;
                move |limits| lower_body(receipt, module, id, limits).unwrap()
            };
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let release = |root: &RootReport<'_>| {
                matches!(root.dependencies(), [edge]
                    if matches!(edge.contract, DependencyContract::ProtectedRelease { .. }))
            };

            let implicit = owned_events(&[
                ("copy", "view: &Plain -> view"),
                ("export", "view"),
                ("end", "view: &Plain"),
                ("drop", "owned: Plain.plainTail"),
                ("release", "owned: Plain.plainLock"),
                ("drop", "owned: Plain.plainHead"),
                ("end", "owned: Plain"),
            ]);
            for (name, value) in [("mixedWrapper", "view"), ("mixedGrouped", "((view))")] {
                let target = query(name)(AnalysisLimits::default())
                    .expect_finished("the body lowering finishes");
                assert_eq!(target.completion(), Completion::Checked, "{name}");
                assert!(target.findings().is_empty());
                let mut expected = implicit.clone();
                expected[0].1 = format!("view: &Plain -> {value}");
                expected[1].1 = value.into();
                assert_eq!(sequence(target.mir().unwrap()), expected, "{name}");

                let root = graph_root(&graph, module, name);
                assert_eq!(root.ordinary_completion(), Completion::Checked, "{name}");
                assert!(root.blocked_at().is_none(), "{name}");
                assert_eq!(sequence(root.ordinary_mir().unwrap()), expected, "{name}");
                assert!(release(root), "{name}");
            }

            let target = query("mixedExplicit")(AnalysisLimits::default())
                .expect_finished("the body lowering finishes");
            assert_eq!(target.completion(), Completion::Checked);
            assert!(target.findings().is_empty());
            let explicit = owned_events(&[
                ("move", "owned: Plain.plainLock -> held"),
                ("release", "held"),
                ("init", "dispose(held)"),
                ("copy", "view: &Plain -> view"),
                ("export", "view"),
                ("end", "view: &Plain"),
                ("drop", "owned: Plain.plainTail"),
                ("drop", "owned: Plain.plainHead"),
                ("end", "owned: Plain"),
            ]);
            assert_eq!(sequence(target.mir().unwrap()), explicit);
            let root = graph_root(&graph, module, "mixedExplicit");
            assert_eq!(root.ordinary_completion(), Completion::Checked);
            assert_eq!(sequence(root.ordinary_mir().unwrap()), explicit);
            assert!(release(root));

            let target = query("guardBesideView")(AnalysisLimits::default())
                .expect_finished("the body lowering finishes");
            assert_eq!(target.completion(), Completion::Checked);
            let beside = owned_events(&[
                ("copy", "view: &Plain -> view"),
                ("export", "view"),
                ("end", "view: &Plain"),
                ("release", "owned: LockGuard<i32>"),
            ]);
            assert_eq!(sequence(target.mir().unwrap()), beside);
            let root = graph_root(&graph, module, "guardBesideView");
            assert_eq!(root.ordinary_completion(), Completion::Checked);
            assert!(root.blocked_at().is_none());
            assert_eq!(sequence(root.ordinary_mir().unwrap()), beside);
            assert!(release(root));

            let target = query("disposedWrapperForward")(AnalysisLimits::default())
                .expect_finished("the body lowering finishes");
            assert_eq!(target.completion(), Completion::Checked);
            assert_eq!(
                sequence(target.mir().unwrap()),
                owned_events(&[
                    ("disposer", "owned: Kept"),
                    ("init", "release(owned)"),
                    ("copy", "view: &Kept -> view"),
                    ("export", "view"),
                    ("end", "view: &Kept"),
                ])
            );
            let root = graph_root(&graph, module, "disposedWrapperForward");
            assert_eq!(root.ordinary_completion(), Completion::Incomplete);
            assert!(matches!(root.dependencies(), [edge]
                if matches!(edge.contract, DependencyContract::ActiveDisposer)));

            assert_eq!(graph.completion(), GraphCompletion::Incomplete);
        },
    );
}

#[test]
fn borrowed_guards_and_exclusive_views_keep_their_outcomes_and_blockers() {
    probe(
        "disposers::mixed_wrapper::borrowed_guards_and_exclusive_views_keep_their_outcomes_and_blockers",
        SOURCE,
        |_, module, receipt| {
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            for (name, blocked) in [
                ("wrapperReferenceOnly", None),
                ("exclusiveWrapper", Some("view: &mut Plain")),
                ("guardForward", Some("view: &LockGuard<i32>")),
                ("disposedGuardForward", Some("view: &LockGuard<i32>")),
            ] {
                let id = &named(module, name).id;
                let query = |limits| lower_body(receipt, module, id, limits).unwrap();
                let target =
                    query(AnalysisLimits::default()).expect_finished("the body lowering finishes");
                assert!(target.findings().is_empty());
                let root = graph_root(&graph, module, name);
                match blocked {
                    None => {
                        assert_eq!(target.completion(), Completion::Checked);
                        assert_eq!(
                            sequence(target.mir().unwrap()),
                            owned_events(&[
                                ("copy", "view: &Plain -> view"),
                                ("export", "view"),
                                ("end", "view: &Plain"),
                            ])
                        );
                        assert_eq!(root.ordinary_completion(), Completion::Checked);
                        assert!(root.ordinary_mir().is_some() && root.dependencies().is_empty());
                    }
                    Some(site) => {
                        assert_eq!(target.completion(), Completion::Incomplete, "{name}");
                        assert!(target.mir().is_none());
                        assert_eq!(target.blocked_at().unwrap().span.bytes(), site.as_bytes());
                        assert_eq!(root.ordinary_completion(), Completion::Incomplete);
                        assert!(root.ordinary_mir().is_none());
                        assert_eq!(root.blocked_at().unwrap().span.bytes(), site.as_bytes());
                    }
                }
            }
        },
    );
}
