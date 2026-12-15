use super::*;
use compiler::analysis::QueryError;
use compiler::analysis::ordinary::HypotheticalOutcome;
use compiler::analysis::scalars::{NodeFactKind, generics::GoalState};
use compiler::analysis::typed::{ResultUseBlocker, TypedCompletion};
use compiler::loader::{FailureKind, Lookup, Module, Namespace, Target};
use compiler::parser::NodeKind;

#[path = "scoped_join/fresh_result.rs"]
mod fresh_result;

const BASE: &str = include_str!("../../../../tests/installed/typed/main.rill");
const CHECKS: &str = include_str!("../../../../tests/installed/typed/checks.rill");
const KEYS: &str = include_str!("../../../../tests/installed/typed/stdlib-sources.txt");
const SHARED: &str = r#"
import std::routine::join;
function joined(input: List<i32>): [i32, i32] {
    let numbers = input;
    let [first, second] = join([() => (&numbers)[0u64], () => (&numbers)[1u64]]);
    dispose(numbers);
    return [first, second];
}
function joinedOrder(): bool {
    let input: List<i32> = [13i32, 29i32];
    let pair = joined(input);
    return pair[0] == 13i32 && pair[1] == 29i32;
}
expect joinedOrder();
"#;

fn captured_keys(graph: &loader::Graph, extended: bool) {
    let mut expected: Vec<_> = KEYS
        .lines()
        .chain(extended.then_some("routine.rill"))
        .collect();
    expected.sort_unstable();
    assert_eq!(
        graph
            .modules()
            .iter()
            .filter(|m| m.key.origin == Origin::Standard)
            .map(|m| m.key.path.as_str())
            .collect::<Vec<_>>(),
        expected,
    );
}

fn app(graph: &loader::Graph) -> &Module {
    graph
        .modules()
        .iter()
        .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
        .unwrap()
}

fn routine(graph: &loader::Graph) -> &Module {
    graph
        .modules()
        .iter()
        .find(|m| m.key.origin == Origin::Standard && m.key.path == "routine.rill")
        .unwrap()
}

fn budget_caps(stats: compiler::analysis::Statistics) -> (AnalysisLimits, [AnalysisLimits; 3]) {
    let exact = AnalysisLimits {
        max_work: stats.work,
        max_entries: stats.entries,
        max_depth: stats.max_depth,
    };
    let short = [
        AnalysisLimits {
            max_work: exact.max_work - 1,
            ..exact
        },
        AnalysisLimits {
            max_entries: exact.max_entries - 1,
            ..exact
        },
        AnalysisLimits {
            max_depth: exact.max_depth - 1,
            ..exact
        },
    ];
    (exact, short)
}

fn check_typed_budget(graph: &loader::Graph, typed: &TypedReport<'_>) {
    let stats = typed.statistics();
    let exact = AnalysisLimits {
        max_work: stats.work,
        max_entries: stats.entries,
        max_depth: stats.max_depth,
    };
    assert_eq!(
        analyze_typed(graph, exact)
            .expect_finished("the typed run finishes")
            .completion(),
        typed.completion()
    );
    let short = analyze_typed(
        graph,
        AnalysisLimits {
            max_work: exact.max_work - 1,
            ..exact
        },
    );
    crate::limit::assert_typed_limit(&short);
}

fn ended(cleanup: Obligation<'_>) -> compiler::analysis::ownership::Place<'_> {
    let Obligation::EndStorage(place) = cleanup else {
        panic!("expected end-storage for this stage")
    };
    place
}

fn named(module: &Module, name: &str) -> usize {
    module
        .declarations
        .iter()
        .position(|d| d.name.as_deref() == Some(name))
        .unwrap()
}

fn call_node(module: &Module, prefix: &str) -> usize {
    module
        .syntax
        .nodes
        .iter()
        .position(|n| n.kind == NodeKind::Call && n.span.bytes().starts_with(prefix.as_bytes()))
        .unwrap()
}

#[test]
fn cancellation_only_disposer_is_not_a_checked_join_exit() {
    use compiler::analysis::ownership::analyze_ownership;
    probe(
        "scoped_join::cancellation_only_disposer_is_not_a_checked_join_exit",
        r#"
            import std::routine::join as scoped;
            type Bag = {}
            implement dispose(bag: Bag): void { let values: List<i32> = [1i32]; dispose(values); }
            function delivered(input: List<i32>, bag: Bag): Bag {
                let [a, b] = scoped([() => (&input)[0u64], () => (&input)[1u64]]);
                dispose(input); return bag;
            }
            function plain(input: List<i32>): [i32, i32] {
                return scoped([() => (&input)[0u64], () => (&input)[1u64]]);
            }
        "#,
        |_, module, receipt| {
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            for (name, expected) in [
                ("delivered", Completion::Incomplete),
                ("plain", Completion::Checked),
            ] {
                let d = &module.declarations[named(module, name)];
                let local = lower_body(receipt, module, &d.id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                let root = graph
                    .roots()
                    .iter()
                    .find(|r| r.site().module == &module.key && r.site().node == d.node)
                    .unwrap();
                assert_eq!(local.completion(), expected, "{name}");
                assert_eq!(root.completion(), expected);
                assert_eq!(local.mir().is_some(), expected == Completion::Checked);
                assert_eq!(root.mir().is_some(), expected == Completion::Checked);
                assert!(local.findings().is_empty());
                if expected == Completion::Incomplete {
                    assert!(
                        local
                            .blocked_at()
                            .unwrap()
                            .span
                            .bytes()
                            .starts_with(b"scoped([")
                    );
                }
            }
        },
    );
}

#[test]
fn grouped_ordinary_call_keeps_its_cap_with_the_join_group_loaded() {
    probe_report_with_modules(
        "scoped_join::grouped_ordinary_call_keeps_its_cap_with_the_join_group_loaded",
        r#"
            import selectionBudgetAcrossAnUnrelatedModule::identity as plain;
            import std::routine::join as scoped;
            function untouched(n: i32): i32 { return (plain)(((n))); }
            function selected(xs: List<i32>): [i32, i32] { return scoped([() => (&xs)[0u64], () => (&xs)[1u64]]); }
        "#,
        &[(
            "selectionBudgetAcrossAnUnrelatedModule.rill",
            "export function identity(n: i32): i32 { return n; }",
        )],
        |_, module, typed| {
            assert!(typed.routine_role().is_some());
            let receipt = typed.receipt().unwrap();
            let d = &module.declarations[named(module, "untouched")];
            let cap = AnalysisLimits {
                max_work: 4346,
                max_entries: 179,
                max_depth: 7,
            };
            let local = lower_body(&receipt, module, &d.id, cap)
                .unwrap()
                .expect_finished("the body lowering finishes");
            assert!(local.mir().is_some());
            crate::limit::assert_triple(&local, (cap.max_work, cap.max_entries, cap.max_depth), "");
        },
    );
}

#[test]
fn installed_routine_selects_but_does_not_admit_an_ineligible_operation() {
    installed(
        "scoped_join::installed_routine_selects_but_does_not_admit_an_ineligible_operation",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                fs::write(&request.entry, BASE).unwrap();
                let graph = loader::load_installed(request.clone()).unwrap();
                captured_keys(&graph, false);
                assert_eq!(graph.modules().len(), 19);
                let baseline = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                assert!(baseline.receipt().is_some());
                assert!(baseline.routine_role().is_none());
                check_typed_budget(&graph, &baseline);

                for (binding, source) in [
                    ("join", SHARED.to_owned()),
                    (
                        "gatherScoped",
                        SHARED
                            .replace("routine::join;", "routine::join as gatherScoped;")
                            .replace("join([", "gatherScoped(["),
                    ),
                ] {
                    let source = source.replace("() => (&numbers)[1u64]", "() => 29i32");
                    fs::write(&request.entry, format!("{BASE}\n{source}")).unwrap();
                    let graph = loader::load_installed(request.clone()).unwrap();
                    loader::validate_inputs(&graph, request.limits).unwrap();
                    captured_keys(&graph, true);
                    let routine = routine(&graph);
                    assert_eq!(
                        routine.path,
                        graph.request().standard_root.join("routine.rill")
                    );
                    let Lookup::Found(Target::Declaration(family)) =
                        graph.lookup_export(&routine.key, Namespace::ValueFunction, &["join"])
                    else {
                        panic!("missing canonical family")
                    };
                    let mut registrations = graph
                        .implementations()
                        .iter()
                        .filter(|i| i.family == family);
                    let provider = &registrations.next().unwrap().declaration;
                    assert!(registrations.next().is_none());
                    assert_eq!(provider.module, routine.key);
                    let module = app(&graph);
                    let node = call_node(module, &format!("{binding}(["));
                    let typed = analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes");
                    let ordinary = typed
                        .bodies()
                        .ordinary_call(module, node)
                        .unwrap()
                        .expect("no ordinary comparison");
                    assert!(
                        ordinary.checked,
                        "selection not checked: {:?}",
                        ordinary.blocker
                    );
                    assert!(ordinary.premise.is_none());
                    let role = typed.routine_role().expect("no pinned routine role");
                    assert_eq!(&role.family.id, &family);
                    assert_eq!(&role.implementation.id, provider);
                    assert_eq!(role.bridge.id.module, routine.key);
                    let selected = typed
                        .bodies()
                        .goal(ordinary.goal.as_ref().unwrap())
                        .unwrap();
                    assert_eq!(selected.state, GoalState::Proved);
                    assert!(selected.premise.is_none());
                    assert_eq!(
                        selected.selection.as_ref().unwrap().implementation,
                        provider
                    );
                    let fact = typed.bodies().node(module, node).unwrap().unwrap();
                    let NodeFactKind::Expression(expression) = &fact.kind else {
                        panic!("not an expression")
                    };
                    let call = expression.call.as_ref().unwrap();
                    assert_eq!(call.callee, &family);
                    assert_eq!(call.selection.as_ref().unwrap().implementation, provider);
                    assert_eq!(typed.completion(), TypedCompletion::Incomplete);
                    assert!(
                        typed
                            .result_use()
                            .unwrap()
                            .pending()
                            .iter()
                            .any(|p| p.site.module == &module.key
                                && p.site.node == node
                                && p.blocker == ResultUseBlocker::CallBoundary)
                    );
                    assert!(typed.receipt().is_none());

                    let foreign = loader::load_installed(request.clone()).unwrap();
                    assert!(matches!(
                        typed.bodies().ordinary_call(app(&foreign), node),
                        Err(QueryError::InvalidRequest)
                    ));
                    let foreign = analyze_typed(&foreign, AnalysisLimits::default())
                        .expect_finished("the typed run finishes");
                    assert!(matches!(
                        foreign.bodies().goal(ordinary.goal.as_ref().unwrap()),
                        Err(QueryError::InvalidRequest)
                    ));

                    check_typed_budget(&graph, &typed);

                    let mut exact = request.clone();
                    exact.limits.max_modules = graph.modules().len();
                    assert!(loader::load_installed(exact.clone()).is_ok());
                    exact.limits.max_modules -= 1;
                    assert!(matches!(
                        loader::load_installed(exact),
                        Err(compiler::analysis::Run::ResourceLimit(_))
                    ));
                }
            }
        },
    );
}

#[test]
fn installed_routine_pin_and_origin_are_independent_of_spelling() {
    installed(
        "scoped_join::installed_routine_pin_and_origin_are_independent_of_spelling",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                fs::write(&request.entry, format!("{BASE}\n{SHARED}")).unwrap();
                let graph = loader::load_installed(request.clone()).unwrap();
                let source = loader::load(graph.request().clone()).unwrap();
                assert_eq!(
                    routine(&source).snapshot.bytes(),
                    routine(&graph).snapshot.bytes()
                );
                let report = analyze_typed(&source, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                assert!(report.routine_role().is_none() && report.receipt().is_none());
                for unsupported in [
                    InstalledRequest {
                        target: "x86_64-pc-windows-msvc".into(),
                        ..request.clone()
                    },
                    InstalledRequest {
                        options: [("unknown".into(), "true".into())].into(),
                        ..request.clone()
                    },
                ] {
                    let graph = loader::load_installed(unsupported).unwrap();
                    let report = analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes");
                    assert!(report.routine_role().is_none() && report.receipt().is_none());
                }
                let pin = graph.request().standard_root.join("routine.rill");
                let authentic = fs::read(&pin).unwrap();
                fs::write(&pin, b"// stable mismatched pin\n").unwrap();
                assert_eq!(
                    loader::load_installed(request.clone())
                        .unwrap_err()
                        .expect_finished("the load finishes within its budget")
                        .kind,
                    FailureKind::InstallationUnavailable
                );
                fs::write(&request.entry, BASE).unwrap();
                assert_eq!(
                    loader::load_installed(request.clone())
                        .unwrap_err()
                        .expect_finished("the load finishes within its budget")
                        .kind,
                    FailureKind::InstallationUnavailable
                );
                fs::remove_file(&pin).unwrap();
                let graph = loader::load_installed(request.clone()).unwrap();
                captured_keys(&graph, false);
                assert!(
                    analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes")
                        .receipt()
                        .is_some()
                );
                fs::write(&request.entry, format!("{BASE}\n{SHARED}")).unwrap();
                let error = loader::load_installed(request.clone())
                    .unwrap_err()
                    .expect_finished("the load finishes within its budget");
                assert_eq!(error.kind, FailureKind::SourceRejected);
                assert!(error.findings.iter().any(|f| f.code == "R0400"));
                fs::write(&pin, authentic).unwrap();

                fs::write(
                    request.entry.with_file_name("routine.rill"),
                    r#"
                export function join<W, R>(items: W): R;
                implement<F, G> join(items: [F, G]): [F, G] { return items; }
            "#,
                )
                .unwrap();
                fs::write(&request.entry, format!("{BASE}\nimport routine::join;\nfunction ordinaryJobs(): void {{ let _ = join([() => 13i32, () => 29i32]); }}")).unwrap();
                let graph = loader::load_installed(request).unwrap();
                captured_keys(&graph, false);
                let report = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                assert!(report.routine_role().is_none() && report.receipt().is_some());
                let module = app(&graph);
                let node = call_node(module, "join([");
                assert!(
                    report
                        .receipt()
                        .unwrap()
                        .scoped_join(module, node)
                        .unwrap()
                        .is_none()
                );
                let fact = report.bodies().node(module, node).unwrap().unwrap();
                let NodeFactKind::Expression(expression) = &fact.kind else {
                    panic!("not an expression")
                };
                let call = expression.call.as_ref().unwrap();
                assert_eq!(call.callee.module.origin, Origin::Application);
                assert_eq!(
                    call.selection
                        .as_ref()
                        .unwrap()
                        .implementation
                        .module
                        .origin,
                    Origin::Application
                );
            }
        },
    );
}

#[test]
fn application_winner_in_the_join_family_is_an_ordinary_contract() {
    probe_report(
        "scoped_join::application_winner_in_the_join_family_is_an_ordinary_contract",
        r#"
        import std::routine::join;
        type Marker = { flag: bool; }
        implement join<[Marker,i32], [i32,i32]>(work:[Marker,i32]): [i32,i32] { return [4i32,7i32]; }
        function ordinary(m: Marker): [i32,i32] { return join([m,2i32]); }
        function store(): void { let held: ([Marker,i32]) => [i32,i32] = join; let _ = held; }
    "#,
        |_, module, typed| {
            let receipt = typed
                .receipt()
                .expect("the application winner has no child-frame obligations");
            let node = call_node(module, "join([m,");
            let ordinary = typed.bodies().ordinary_call(module, node).unwrap().unwrap();
            let goal = typed
                .bodies()
                .goal(ordinary.goal.as_ref().unwrap())
                .unwrap();
            let winner = goal.selection.as_ref().unwrap().implementation;
            assert!(ordinary.checked && goal.premise.is_none());
            assert_eq!(winner.module.origin, Origin::Application);
            assert_ne!(winner, &typed.routine_role().unwrap().implementation.id);
            assert!(receipt.scoped_join(module, node).unwrap().is_none());
            let selected = module
                .syntax
                .nodes
                .iter()
                .enumerate()
                .find_map(|(node, n)| {
                    (n.span.bytes() == b"join")
                        .then(|| typed.bodies().ordinary_value(module, node).unwrap())
                        .flatten()
                })
                .unwrap();
            assert_eq!(
                typed
                    .bodies()
                    .goal(&selected.goal)
                    .unwrap()
                    .selection
                    .as_ref()
                    .unwrap()
                    .implementation,
                winner
            );
        },
    );
}

#[test]
fn installed_routine_does_not_retry_after_the_contenders_requirement() {
    installed(
        "scoped_join::installed_routine_does_not_retry_after_the_contenders_requirement",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            fs::write(
                &request.entry,
                format!(
                    "{BASE}\n{}",
                    r#"
            import std::routine::join;
            type JobMarker = { marker: bool; }
            implement<F> join<[JobMarker, F], [i32, i32]>(work: [JobMarker, F]): [i32, i32]
            where callableOnce(JobMarker, [], i32) { return [0i32, 0i32]; }
            function contested(marker: JobMarker): [i32, i32] {
                return join([marker, () => 1i32]);
            }
        "#
                ),
            )
            .unwrap();
            for test_mode in [false, true] {
                let graph = loader::load_installed(InstalledRequest {
                    test_mode,
                    ..request.clone()
                })
                .unwrap();
                let report = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let role = report.routine_role().unwrap();
                let module = app(&graph);
                let node = call_node(module, "join([");
                let ordinary = report
                    .bodies()
                    .ordinary_call(module, node)
                    .unwrap()
                    .unwrap();
                assert_eq!(ordinary.candidates.len(), 2, "{:?}", ordinary.blocker);
                assert!(
                    ordinary
                        .candidates
                        .iter()
                        .any(|c| c.implementation == &role.implementation.id)
                );
                let Some(HypotheticalOutcome::Winner(winner)) = ordinary.outcome else {
                    panic!("no ordinary winner")
                };
                assert_eq!(winner.module.origin, Origin::Application);
                let goal = report
                    .bodies()
                    .goal(ordinary.goal.as_ref().unwrap())
                    .unwrap();
                assert!(goal.premise.is_none());
                assert_eq!(goal.selection.as_ref().unwrap().implementation, winner);
                assert_eq!(goal.state, GoalState::Disproved);
                assert!(!ordinary.checked);
                assert!(report.receipt().is_none());
            }
        },
    );
}

fn prove_join<'a, 'g>(
    mir: &'a Mir<'g>,
    node: usize,
    ids: [&loader::DeclarationId; 3],
    reads: [(u64, &str); 2],
) -> &'a compiler::analysis::ownership::ScopedJoinProof<'g> {
    use compiler::analysis::ownership::{JoinChildState::*, JoinEvent::*, JoinNext};
    let path = straight_blocks(mir, mir.entry);
    let at = path
        .iter()
        .position(|b| b.site.node == node && matches!(b.operation, Operation::ScopedJoin(_)))
        .unwrap();
    let block = path[at];
    let Operation::ScopedJoin(join) = &block.operation else {
        unreachable!()
    };
    assert_eq!([join.family, join.implementation, join.bridge], ids);
    let roots = join
        .frames
        .each_ref()
        .map(|frame| frame.backing.unwrap().root.node);
    assert_eq!(
        join.frames
            .each_ref()
            .map(|f| f.backing.unwrap().root.span.bytes()),
        reads.map(|(_, backing)| backing.as_bytes()),
    );
    assert_eq!(roots[0] == roots[1], reads[0].1 == reads[1].1);
    assert_ne!(
        join.frames[0].environment.root.node,
        join.frames[1].environment.root.node
    );
    let formed: Vec<_> = path[..at]
        .iter()
        .filter_map(|b| match b.operation {
            Operation::FormClosure { closure, .. } => Some(closure.node),
            _ => None,
        })
        .collect();
    assert_eq!(
        formed,
        join.frames.each_ref().map(|frame| frame.origin.node)
    );
    for (i, frame) in join.frames.iter().enumerate() {
        let Operation::ReadListI32 {
            index,
            view,
            backing,
            exclusive,
            ..
        } = frame.body.blocks[frame.body.entry].operation
        else {
            panic!("expected a checked List read, not a copied descriptor")
        };
        assert_eq!((index, exclusive), (reads[i].0, frame.exclusive));
        assert_eq!(view.root.node, frame.capture.unwrap().root.node);
        assert_eq!(
            backing.root.node,
            frame.incoming_list_backing.unwrap().root.node
        );
        assert_eq!(frame.result.tuple_element(), Some(i));
        if exclusive {
            let [acquire, form] = path[..at].windows(2).find(|pair| {
                matches!(pair[1].operation, Operation::FormClosure { closure, .. } if closure.node == frame.origin.node)
            }).unwrap() else { unreachable!() };
            assert!(
                matches!(acquire.operation, Operation::Borrow { source, holder, exclusive: true }
                if source.root.node == frame.backing.unwrap().root.node && holder.root.node == frame.capture.unwrap().root.node)
            );
            assert!(
                matches!(form.operation, Operation::FormClosure { capture, mode: compiler::analysis::InvocationMode::Mutable, .. }
                if capture.node == frame.capture.unwrap().root.node)
            );
            let child_path = straight_blocks(&frame.body, frame.body.entry);
            let [_, exported, cleaned, returned] = child_path.as_slice() else {
                panic!("exact read, export, cleanup, and return")
            };
            assert!(matches!(exported.operation, Operation::Export(_)));
            assert!(
                matches!(&cleaned.operation, Operation::Cleanup(actions) if matches!(actions.as_slice(),
                [Obligation::EndStorage(place)] if place.root.node == frame.capture.unwrap().root.node))
            );
            assert!(matches!(returned.terminator, Terminator::Return));
        }
    }
    for wait in &join.waiting {
        for (i, frame) in join.frames.iter().enumerate() {
            let held = matches!(wait.children[i], Entry | Running | Cleaning);
            assert_eq!(
                wait.environment_backings[i].map(|p| p.root.node),
                held.then_some(roots[i])
            );
            assert_eq!(
                wait.exclusive_backings[i].map(|p| p.root.node),
                (held && frame.exclusive).then_some(roots[i])
            );
        }
    }

    let step = |state: usize, event| {
        join.waiting[state]
            .successors
            .iter()
            .find(|e| e.0 == event)
            .unwrap()
            .1
    };
    let waiting = |next| match next {
        JoinNext::Waiting(id) => id,
        _ => panic!("released before both child exits"),
    };
    let entry = |enabled, pending, yielded| {
        join.entries
            .iter()
            .find(|e| {
                (e.delivery.enabled, e.delivery.pending, e.yielded) == (enabled, pending, yielded)
            })
            .unwrap()
            .next
    };
    assert!(matches!(
        entry(true, true, true),
        JoinNext::CancelBeforeCommit
    ));
    let staged = &join.before_commit;
    assert_eq!(staged.len(), 2);
    for frame in &join.frames {
        assert_eq!(staged.iter().filter(|a| matches!(a, Obligation::EndStorage(p) if p.root.node == frame.environment.root.node)).count(), 1);
    }
    let initial = waiting(entry(true, false, false));
    assert_eq!(join.waiting[initial].children, [Entry, Entry]);
    let progress = |state, slot| {
        let state = waiting(step(
            state,
            EnterChild {
                slot,
                yielded: true,
            },
        ));
        let state = waiting(step(state, StageResult(slot)));
        assert_eq!(join.waiting[state].children[slot], Cleaning);
        let state = waiting(step(state, EndChildView(slot)));
        assert_eq!(join.waiting[state].children[slot], AtNormalReturn);
        state
    };
    for [first, second] in [[0, 1], [1, 0]] {
        let first_at_exit = progress(initial, first);
        let one = waiting(step(first_at_exit, FinishChild(first)));
        assert_eq!(join.waiting[one].children[first], Complete);
        assert!(join.waiting[one].initialized_results[first]);
        assert!(!join.waiting[one].initialized_results[second]);
        let ready = progress(one, second);
        let JoinNext::Publish {
            transfers,
            delivery,
            retained_results: [None, None],
        } = step(ready, FinishChild(second))
        else {
            panic!("no ordered publication")
        };
        assert_eq!(
            transfers.map(|(_, dest)| dest.tuple_element()),
            [Some(0), Some(1)]
        );
        for (i, (export, _)) in transfers.iter().enumerate() {
            assert!(join.frames[i].body.blocks.iter().any(|b| matches!(b.operation, Operation::Export(place) if place.root.node == export.root.node)));
        }
        assert!(delivery.enabled && !delivery.pending);

        let requested = waiting(step(one, RequestStop));
        let stopped = waiting(step(requested, YieldWhileWaiting));
        let info = &join.waiting[stopped];
        assert!(info.deferred && !info.delivery.pending);
        assert_eq!(info.stop_requested, [0 == second, 1 == second]);
        assert_eq!(info.retained_backings.map(|p| p.unwrap().root.node), roots);
        let cleaning = waiting(step(
            stopped,
            EnterChild {
                slot: second,
                yielded: true,
            },
        ));
        assert_eq!(join.waiting[cleaning].children[second], Cleaning);
        let pending = waiting(step(cleaning, RequestStop));
        let resumed = waiting(step(pending, YieldWhileWaiting));
        assert_eq!(resumed, pending);
        assert!(join.waiting[resumed].delivery.pending && join.waiting[resumed].deferred);
        assert_eq!(
            join.waiting[resumed]
                .retained_backings
                .map(|p| p.unwrap().root.node),
            roots
        );
        let at_exit = waiting(step(resumed, EndChildView(second)));
        assert_eq!(join.waiting[at_exit].children[second], AtDeliveredExit);
        let JoinNext::Cancel { retired } = step(at_exit, FinishChild(second)) else {
            panic!("no terminal exit")
        };
        assert_eq!(retired.map(|p| p.is_some()), [0 == first, 1 == first]);
        assert!(
            join.frames[first]
                .body
                .blocks
                .iter()
                .any(|block| matches!(block.operation, Operation::Export(place)
                if place.root.node == ended(retired[first].unwrap()).root.node))
        );
    }
    let inherited = waiting(entry(false, true, true));
    assert_eq!(waiting(step(inherited, YieldWhileWaiting)), inherited);
    let first = waiting(step(progress(inherited, 1), FinishChild(1)));
    let JoinNext::Publish { delivery, .. } = step(progress(first, 0), FinishChild(0)) else {
        panic!("masked join abandoned work")
    };
    assert!(!delivery.enabled && delivery.pending);

    for root in roots {
        assert_eq!(join.parent_exit.cleanup.iter().filter(|a|
            matches!(a, Obligation::DisposeListI32 { operand, .. } if operand.root.node == root)
        ).count(), 1);
    }
    assert!(join.parent_exit.cleanup.iter().all(|a|
        !matches!(a, Obligation::EndStorage(p) if join.frames.iter().any(|f| f.environment.root.node == p.root.node))
    ));
    let Terminator::Goto(normal) = block.terminator else {
        panic!("missing ownership-checked continuation")
    };
    let cleanups = path_drops(mir, normal);
    for root in roots {
        assert_eq!(cleanups.iter().filter(|a|
            matches!(a, Obligation::DisposeListI32 { operand, .. } if operand.root.node == root)
        ).count(), 1);
    }
    join
}

#[test]
fn installed_scoped_join_checks_actual_child_frames_and_caller_successors() {
    use compiler::analysis::Stage;
    use compiler::analysis::TypeTerm;
    use compiler::analysis::generics::{GoalJudgment, callables::CaptureForm};
    use compiler::analysis::ordinary::RequirementTarget;
    use compiler::analysis::ownership::{DependencyContract, GraphObligation, analyze_ownership};
    installed(
        "scoped_join::installed_scoped_join_checks_actual_child_frames_and_caller_successors",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            for test_mode in [false, true] {
                for name in ["join", "gatherScoped"] {
                    let request = InstalledRequest {
                        test_mode,
                        ..request.clone()
                    };
                    let source = if name == "join" {
                        SHARED.to_owned()
                    } else {
                        SHARED
                            .replace("routine::join;", "routine::join as gatherScoped;")
                            .replace("join([", "gatherScoped([")
                    };
                    fs::write(&request.entry, format!("{BASE}\n{source}")).unwrap();
                    let graph = loader::load_installed(request.clone()).unwrap();
                    let module = app(&graph);
                    let caller = &module.declarations[named(module, "joined")];
                    let node = call_node(module, &format!("{name}(["));
                    let limits = AnalysisLimits::default();
                    let typed =
                        analyze_typed(&graph, limits).expect_finished("the typed run finishes");
                    assert_eq!(
                        typed.completion(),
                        TypedCompletion::Checked,
                        "{:?}",
                        typed.core_blockers()
                    );
                    let receipt = typed.receipt().unwrap();
                    assert_eq!(
                        receipt.not_performed(),
                        &[Stage::Ownership, Stage::Execution]
                    );
                    use compiler::analysis::scalars::BodyOwner;
                    use compiler::loader::DeclarationKind;
                    for loaded in graph.modules() {
                        assert!(
                            typed
                                .bodies()
                                .body(loaded, BodyOwner::Startup)
                                .unwrap()
                                .is_some()
                        );
                        for expectation in loaded
                            .declarations
                            .iter()
                            .filter(|d| d.id.kind == DeclarationKind::Expectation)
                        {
                            assert!(
                                typed
                                    .bodies()
                                    .body(loaded, BodyOwner::Declaration(&expectation.id))
                                    .unwrap()
                                    .is_some()
                            );
                        }
                    }
                    let proof = receipt.scoped_join(module, node).unwrap().unwrap();
                    assert!(
                        typed
                            .bodies()
                            .body(
                                routine(&graph),
                                BodyOwner::Declaration(&proof.role.implementation.id)
                            )
                            .unwrap()
                            .is_some()
                    );
                    let ids = [
                        &proof.role.family.id,
                        &proof.role.implementation.id,
                        &proof.role.bridge.id,
                    ];
                    assert_eq!(ids, {
                        let role = typed.routine_role().unwrap();
                        [&role.family.id, &role.implementation.id, &role.bridge.id]
                    });
                    let family = typed.bodies().ordinary_call(module, node).unwrap().unwrap();
                    let selected = typed
                        .bodies()
                        .goal(family.goal.as_ref().unwrap())
                        .unwrap()
                        .selection
                        .as_ref()
                        .unwrap();
                    assert_eq!(
                        (selected.implementation, selected.alternative),
                        (ids[1], proof.alternative)
                    );
                    let check = |id, name| {
                        let goal = typed.bodies().goal(id).unwrap();
                        let intrinsic = graph
                            .prelude()
                            .intrinsics
                            .iter()
                            .find(|id| id.name() == name)
                            .unwrap();
                        assert_eq!(goal.state, GoalState::Proved);
                        assert!(goal.premise.is_none());
                        assert!(
                            matches!(&goal.judgment, GoalJudgment::Requirement {
                        target: RequirementTarget::Predicate(id), ..
                    } if *id == intrinsic),
                            "expected {name}: {:?}",
                            goal.judgment
                        );
                        goal
                    };
                    for (i, slot) in proof.slots.iter().enumerate() {
                        assert_eq!(slot.path, [i]);
                        let arrow = slot.arrow();
                        assert!(arrow.premise.is_none() && arrow.parameters.is_empty());
                        assert!(
                            matches!(arrow.result.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32")
                        );
                        assert_eq!(selected.substitution[2 + i].argument, arrow.result);
                        let [capture] = arrow.captures.as_slice() else {
                            panic!("one checked capture")
                        };
                        assert_eq!(capture.form, CaptureForm::ExplicitBorrow { mutable: false });
                        let storage = capture.storage.as_ref().unwrap();
                        let TypeTerm::Reference {
                            mutable: false,
                            referent,
                        } = storage.as_ref()
                        else {
                            panic!("shared storage")
                        };
                        let TypeTerm::Nominal {
                            declaration,
                            arguments,
                        } = referent.as_ref()
                        else {
                            panic!("List referent")
                        };
                        assert_eq!(*declaration, &typed.list_role().unwrap().declaration.id);
                        let invoke = check(&slot.callable_once, "callableOnce");
                        assert!(
                            matches!(&invoke.judgment, GoalJudgment::Requirement { arguments, .. }
                        if matches!(arguments.as_slice(), [job, input, result] if job == &selected.substitution[i].argument
                            && matches!(input.as_ref(), TypeTerm::Tuple(elements) if elements.is_empty())
                            && result == &arrow.result))
                        );
                        let output = check(&slot.send_result, "sendable");
                        assert!(output.arrow_origin.is_none());
                        let mut job = check(&slot.send_job, "sendable");
                        assert!(std::ptr::eq(job.arrow_origin.as_deref().unwrap(), arrow));
                        let mut previous = None;
                        for (name, term) in [
                            ("sendable", storage),
                            ("shareable", referent),
                            ("shareable", &arguments[0]),
                        ] {
                            if let Some((predicate, subject)) = previous {
                                let [child] = job.dependencies.as_slice() else {
                                    panic!("missing property")
                                };
                                let next = typed.bodies().goal(child).unwrap();
                                if matches!(&next.judgment, GoalJudgment::Requirement {
                                    target: RequirementTarget::Predicate(id), arguments,
                                } if id.name() == predicate && arguments == std::slice::from_ref(subject))
                                {
                                    job = check(child, predicate);
                                }
                            }
                            let [child] = job.dependencies.as_slice() else {
                                panic!("missing capture sendability proof")
                            };
                            job = check(child, name);
                            assert!(
                                matches!(&job.judgment, GoalJudgment::Requirement { arguments, .. }
                            if arguments == std::slice::from_ref(term))
                            );
                            if name == "sendable" {
                                assert_eq!(job.source.node, capture.site.node);
                            }
                            previous = Some((name, term));
                        }
                    }
                    assert_eq!(
                        proof.slots[0].arrow().captures[0].path.root,
                        proof.slots[1].arrow().captures[0].path.root
                    );
                    assert_ne!(
                        proof.slots[0].arrow().site.node,
                        proof.slots[1].arrow().site.node
                    );

                    let local = lower_body(&receipt, module, &caller.id, limits)
                        .unwrap()
                        .expect_finished("the body lowering finishes");
                    assert_eq!(
                        local.completion(),
                        Completion::Checked,
                        "{:?}",
                        local
                            .findings()
                            .iter()
                            .map(|f| f.code())
                            .collect::<Vec<_>>()
                    );
                    prove_join(
                        local.mir().unwrap(),
                        node,
                        ids,
                        [(0, "numbers"), (1, "numbers")],
                    );
                    let owned = analyze_ownership(&receipt, limits)
                        .expect_finished("the ownership run finishes");
                    assert_eq!(owned.context(), graph.id());
                    assert_eq!(owned.test_mode(), test_mode);
                    assert!(
                        owned
                            .open_obligations()
                            .contains(&GraphObligation::MaskingAndJoin)
                    );
                    let root = owned
                        .roots()
                        .iter()
                        .find(|r| r.site().module == &module.key && r.site().node == caller.node)
                        .unwrap();
                    assert_eq!(root.completion(), Completion::Checked);
                    prove_join(
                        root.mir().unwrap(),
                        node,
                        ids,
                        [(0, "numbers"), (1, "numbers")],
                    );
                    assert!(root.dependencies().iter().any(|e| e.declaration == ids[1]
                    && matches!(e.contract, DependencyContract::ScopedJoin { bridge, .. } if bridge == ids[2])));
                    let stats = local.statistics();
                    let exact = AnalysisLimits {
                        max_work: stats.work,
                        max_entries: stats.entries,
                        max_depth: stats.max_depth,
                    };
                    assert!(
                        lower_body(&receipt, module, &caller.id, exact)
                            .unwrap()
                            .expect_finished("the body lowering finishes")
                            .mir()
                            .is_some()
                    );
                    let short = lower_body(
                        &receipt,
                        module,
                        &caller.id,
                        AnalysisLimits {
                            max_work: exact.max_work - 1,
                            ..exact
                        },
                    )
                    .unwrap();
                    crate::limit::assert_body_limit(&short);
                    check_typed_budget(&graph, &typed);

                    let foreign = loader::load_installed(request).unwrap();
                    let other = app(&foreign);
                    assert!(matches!(
                        receipt.scoped_join(other, node),
                        Err(QueryError::InvalidRequest)
                    ));
                    assert!(matches!(
                        lower_body(
                            &receipt,
                            module,
                            &other.declarations[named(other, "joined")].id,
                            limits
                        ),
                        Err(QueryError::InvalidRequest)
                    ));
                }
            }
        },
    );
}

#[test]
fn installed_join_publication_interns_the_actual_caller_state() {
    use compiler::analysis::ownership::{JoinNext, ScopedJoinProof, analyze_ownership};
    installed(
        "scoped_join::installed_join_publication_interns_the_actual_caller_state",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            fs::write(
                &request.entry,
                format!(
                    "{BASE}\n{}",
                    r#"
            import std::routine::join;
            function split(numbers: List<i32>, other: List<i32>, dropIt: bool): [i32, i32] {
                if (dropIt) { dispose(other); }
                let [first, middle] = join([() => (&numbers)[0u64], () => (&numbers)[1u64]]);
                let [next, last] = join([() => (&numbers)[1u64], () => (&numbers)[0u64]]);
                dispose(numbers);
                return [first, last];
            }
        "#
                ),
            )
            .unwrap();
            for test_mode in [false, true] {
                let graph = loader::load_installed(InstalledRequest {
                    test_mode,
                    ..request.clone()
                })
                .unwrap();
                let module = app(&graph);
                let caller = &module.declarations[named(module, "split")];
                let limits = AnalysisLimits {
                    max_entries: 300_000,
                    ..AnalysisLimits::default()
                };
                let typed = analyze_typed(&graph, limits).expect_finished("the typed run finishes");
                assert_eq!(typed.completion(), TypedCompletion::Checked);
                let receipt = typed.receipt().unwrap();
                let first = call_node(module, "join([() => (&numbers)[0u64]");
                let second = call_node(module, "join([() => (&numbers)[1u64]");
                let local = lower_body(&receipt, module, &caller.id, limits)
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                assert_eq!(local.completion(), Completion::Checked);
                let owned = analyze_ownership(&receipt, limits)
                    .expect_finished("the ownership run finishes");
                let root = owned
                    .roots()
                    .iter()
                    .find(|r| r.site().module == &module.key && r.site().node == caller.node)
                    .unwrap();
                assert_eq!(root.completion(), Completion::Checked);
                for mir in [local.mir().unwrap(), root.mir().unwrap()] {
                    let mut next_blocks = std::collections::BTreeSet::new();
                    let mut other_live = std::collections::BTreeSet::new();
                    for block in mir.blocks.iter().filter(|block| block.site.node == first) {
                        let Operation::ScopedJoin(join) = &block.operation else {
                            continue;
                        };
                        let Terminator::Goto(normal) = block.terminator else {
                            panic!("no normal edge")
                        };
                        assert!(next_blocks.insert(normal));
                        let drops_other = |join: &ScopedJoinProof<'_>| {
                            join.parent_exit.cleanup.iter().any(|a|
                        matches!(a, Obligation::DisposeListI32 { operand, .. } if operand.root.span.bytes().starts_with(b"other"))
                    )
                        };
                        assert!(other_live.insert(drops_other(join)));
                        let later = straight_blocks(mir, normal)
                            .into_iter()
                            .find(|b| {
                                b.site.node == second
                                    && matches!(b.operation, Operation::ScopedJoin(_))
                            })
                            .unwrap();
                        let Operation::ScopedJoin(later) = &later.operation else {
                            unreachable!()
                        };
                        let pending = join
                            .waiting
                            .iter()
                            .flat_map(|w| &w.successors)
                            .find_map(|(_, next)| match next {
                                JoinNext::Publish { delivery, .. }
                                    if delivery.enabled && delivery.pending =>
                                {
                                    Some(*delivery)
                                }
                                _ => None,
                            })
                            .expect("ordinary publication can carry a request without yielding");
                        assert!(later.entries.iter().any(|entry| entry.delivery == pending
                            && entry.yielded
                            && matches!(entry.next, JoinNext::CancelBeforeCommit)));
                        assert_eq!(
                            drops_other(later),
                            drops_other(join),
                            "lost caller state at publication"
                        );
                    }
                    assert_eq!(next_blocks.len(), 2);
                    assert_eq!(other_live.len(), 2);
                }
            }
        },
    );
}

#[test]
fn installed_join_rejects_the_second_overlapping_capture() {
    use compiler::analysis::generics::callables::CaptureForm;
    use compiler::analysis::ownership::{GraphCompletion, analyze_ownership};
    use compiler::analysis::scalars::{
        Place,
        data::{Access, DataExpression},
    };
    use compiler::analysis::{InvocationMode, TypeTerm};

    installed(
        "scoped_join::installed_join_rejects_the_second_overlapping_capture",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            let source = SHARED
                .replace("let numbers = input;", "let mut numbers = input;")
                .replace("(&numbers)[1u64]", "(&mut numbers)[1u64]");
            fs::write(&request.entry, format!("{BASE}\n{source}")).unwrap();
            for test_mode in [false, true] {
                let graph = loader::load_installed(InstalledRequest {
                    test_mode,
                    ..request.clone()
                })
                .unwrap();
                let module = app(&graph);
                let caller = &module.declarations[named(module, "joined")];
                let node = call_node(module, "join([");
                let limits = AnalysisLimits::default();
                let typed = analyze_typed(&graph, limits).expect_finished("the typed run finishes");
                assert_eq!(typed.completion(), TypedCompletion::Checked);
                assert!(typed.result_use().unwrap().pending().is_empty());
                let receipt = typed.receipt().unwrap();
                let transfer = receipt.scoped_join(module, node).unwrap().unwrap();
                let [first, second] = &transfer.slots;
                for (i, slot) in transfer.slots.iter().enumerate() {
                    let mutable = i == 1;
                    assert_eq!(slot.path, [i]);
                    let arrow = slot.arrow();
                    assert_eq!(
                        arrow.mode,
                        Some(if mutable {
                            InvocationMode::Mutable
                        } else {
                            InvocationMode::ReadOnly
                        })
                    );
                    let [capture] = arrow.captures.as_slice() else {
                        panic!("one capture")
                    };
                    assert_eq!(capture.form, CaptureForm::ExplicitBorrow { mutable });
                    assert!(
                        matches!(capture.storage.as_deref(), Some(TypeTerm::Reference { mutable: m, referent }) if *m == mutable
                        && matches!(referent.as_ref(), TypeTerm::Nominal { declaration, .. }
                            if *declaration == &typed.list_role().unwrap().declaration.id))
                    );
                    let job = typed.bodies().goal(&slot.send_job).unwrap();
                    assert_eq!(job.state, GoalState::Proved);
                    assert!(job.premise.is_none());
                    assert!(std::ptr::eq(job.arrow_origin.as_deref().unwrap(), arrow));
                    let body = module.syntax.nodes[arrow.site.node].children[1];
                    let read = typed.bodies().node(module, body).unwrap().unwrap();
                    let NodeFactKind::Expression(value) = &read.kind else {
                        panic!("no read")
                    };
                    assert!(
                        matches!(value.ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32")
                    );
                    let Some(DataExpression::ListIndex {
                        declaration,
                        base,
                        selector,
                    }) = value.data
                    else {
                        panic!("missing canonical List index")
                    };
                    assert_eq!(declaration, &typed.list_role().unwrap().declaration.id);
                    assert_eq!(
                        module.syntax.nodes[base].children.as_slice(),
                        [capture.site.node]
                    );
                    assert_eq!(
                        module.syntax.nodes[selector].span.bytes(),
                        if mutable { b"1u64" } else { b"0u64" }
                    );
                    assert_eq!(
                        (value.access, value.place),
                        if mutable {
                            (Access::Writable, Place::Writable)
                        } else {
                            (Access::ReadOnly, Place::ReadOnly)
                        }
                    );
                }
                let [previous, attempted] = [first, second].map(|slot| &slot.arrow().captures[0]);
                assert_eq!(attempted.path.root, previous.path.root);
                assert_eq!(attempted.site.span.bytes(), b"&mut numbers");
                assert_eq!(previous.site.span.bytes(), b"&numbers");

                let local = lower_body(&receipt, module, &caller.id, limits)
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                assert_eq!(local.completion(), Completion::SourceRejected);
                assert!(local.mir().is_none());
                let [finding] = local.findings() else {
                    panic!("one acquisition conflict")
                };
                assert_eq!(finding.code(), "R0201");
                assert_eq!(finding.site.span, attempted.site.span);
                assert_eq!(finding.related.span, previous.site.span);

                let owned = analyze_ownership(&receipt, limits)
                    .expect_finished("the ownership run finishes");
                assert_eq!(owned.completion(), GraphCompletion::SourceRejected);
                let root = owned
                    .roots()
                    .iter()
                    .find(|r| r.site().module == &module.key && r.site().node == caller.node)
                    .unwrap();
                assert_eq!(root.completion(), Completion::SourceRejected);
                assert_eq!(root.ordinary_completion(), Completion::SourceRejected);
                assert!(root.mir().is_none() && root.ordinary_mir().is_none());
                let [recorded] = owned.findings() else {
                    panic!("one graph acquisition conflict")
                };
                assert_eq!(recorded.code(), "R0201");
                assert_eq!(recorded.site.span, finding.site.span);
                assert_eq!(recorded.related.span, finding.related.span);
                check_typed_budget(&graph, &typed);
                let stats = local.statistics();
                let exact = AnalysisLimits {
                    max_work: stats.work,
                    max_entries: stats.entries,
                    max_depth: stats.max_depth,
                };
                let replay = lower_body(&receipt, module, &caller.id, exact)
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                assert_eq!(replay.completion(), Completion::SourceRejected);
                assert_eq!(replay.findings()[0].site.span, attempted.site.span);
                assert!(replay.mir().is_none());
                let short = lower_body(
                    &receipt,
                    module,
                    &caller.id,
                    AnalysisLimits {
                        max_work: exact.max_work - 1,
                        ..exact
                    },
                )
                .unwrap();
                crate::limit::assert_body_limit(&short);
            }
        },
    );
}

#[test]
fn installed_join_transfers_disjoint_exclusive_list_after_last_use() {
    use compiler::analysis::generics::{GoalJudgment, callables::CaptureForm};
    use compiler::analysis::ordinary::RequirementTarget;
    use compiler::analysis::ownership::{GraphCompletion, GraphObligation, analyze_ownership};
    use compiler::analysis::{InvocationMode, TypeTerm};

    installed(
        "scoped_join::installed_join_transfers_disjoint_exclusive_list_after_last_use",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            for live in [false, true] {
                let (before, after) = if live {
                    ("", "let last = held[0u64];")
                } else {
                    ("let last = held[0u64];", "")
                };
                let source = format!(
                    r#"{BASE}
import std::routine::join;
function joined(numbers: List<i32>, otherInput: List<i32>): [i32, i32] {{
    let mut other = otherInput;
    let held = &other;
    {before}
    let [first, second] = join([() => (&numbers)[0u64], () => (&mut other)[1u64]]);
    {after}
    dispose(numbers);
    dispose(other);
    return [first, second];
}}
"#
                );
                fs::write(&request.entry, source).unwrap();
                for test_mode in [false, true] {
                    let request = InstalledRequest {
                        test_mode,
                        ..request.clone()
                    };
                    let graph = loader::load_installed(request.clone()).unwrap();
                    captured_keys(&graph, true);
                    let module = app(&graph);
                    let caller = &module.declarations[named(module, "joined")];
                    let limits = AnalysisLimits::default();
                    let typed =
                        analyze_typed(&graph, limits).expect_finished("the typed run finishes");
                    let receipt = typed.receipt().expect("typed disjoint environments");
                    let result_use = typed.result_use().unwrap();
                    assert!(result_use.pending().is_empty() && result_use.discards().is_empty());
                    let node = call_node(module, "join([");
                    let transfer = receipt.scoped_join(module, node).unwrap().unwrap();
                    let role = typed.routine_role().unwrap();
                    let ids = [&role.family.id, &role.implementation.id, &role.bridge.id];
                    let call = typed.bodies().ordinary_call(module, node).unwrap().unwrap();
                    let winner = typed.bodies().goal(call.goal.as_ref().unwrap()).unwrap();
                    let selected = winner.selection.as_ref().unwrap();
                    assert_eq!(winner.state, GoalState::Proved);
                    assert_eq!(
                        (selected.implementation, selected.alternative),
                        (ids[1], transfer.alternative)
                    );
                    assert_eq!(winner.dependencies.len(), 6);
                    for (i, slot) in transfer.slots.iter().enumerate() {
                        let mutable = i == 1;
                        let arrow = slot.arrow();
                        assert_eq!(slot.path, [i]);
                        assert!(slot.reference_result.is_none());
                        assert_eq!(
                            arrow.mode,
                            Some(if mutable {
                                InvocationMode::Mutable
                            } else {
                                InvocationMode::ReadOnly
                            })
                        );
                        let [capture] = arrow.captures.as_slice() else {
                            panic!("one List capture")
                        };
                        assert_eq!(capture.form, CaptureForm::ExplicitBorrow { mutable });
                        assert_eq!(
                            capture.path.root,
                            &module.declarations[named(module, ["numbers", "other"][i])].id
                        );
                        let storage = capture.storage.as_ref().unwrap();
                        let TypeTerm::Reference {
                            mutable: mode,
                            referent,
                        } = storage.as_ref()
                        else {
                            panic!("borrowed List storage")
                        };
                        assert_eq!(*mode, mutable);
                        assert_eq!(selected.substitution[2 + i].argument, arrow.result);
                        for (id, predicate) in [
                            (&slot.callable_once, "callableOnce"),
                            (&slot.send_job, "sendable"),
                            (&slot.send_result, "sendable"),
                        ] {
                            assert!(winner.dependencies.contains(id));
                            let goal = typed.bodies().goal(id).unwrap();
                            assert_eq!(goal.state, GoalState::Proved);
                            assert!(goal.premise.is_none());
                            assert!(
                                matches!(&goal.judgment, GoalJudgment::Requirement { target: RequirementTarget::Predicate(p), .. } if p.name() == predicate)
                            );
                        }
                        let invoke = typed.bodies().goal(&slot.callable_once).unwrap();
                        assert!(
                            matches!(&invoke.judgment, GoalJudgment::Requirement { arguments, .. }
                            if matches!(arguments.as_slice(), [job, input, result]
                                if job == &selected.substitution[i].argument && result == &arrow.result
                                && matches!(input.as_ref(), TypeTerm::Tuple(t) if t.is_empty())))
                        );
                        let result = typed.bodies().goal(&slot.send_result).unwrap();
                        assert!(
                            matches!(&result.judgment, GoalJudgment::Requirement { arguments, .. } if arguments == std::slice::from_ref(&arrow.result))
                        );
                        assert!(result.arrow_origin.is_none());
                        let job = typed.bodies().goal(&slot.send_job).unwrap();
                        assert!(std::ptr::eq(job.arrow_origin.as_deref().unwrap(), arrow));
                        let [property] = job.dependencies.as_slice() else {
                            panic!("capture property")
                        };
                        let property = typed.bodies().goal(property).unwrap();
                        assert_eq!(property.source.node, capture.site.node);
                        assert_eq!(property.state, GoalState::Proved);
                        assert!(matches!(&property.judgment, GoalJudgment::Requirement {
                            target: RequirementTarget::Predicate(p), arguments
                        } if p.name() == "sendable" && arguments == std::slice::from_ref(storage)));
                        let [referent_property] = property.dependencies.as_slice() else {
                            panic!("referent property")
                        };
                        let referent_property = typed.bodies().goal(referent_property).unwrap();
                        assert_eq!(referent_property.state, GoalState::Proved);
                        let predicate = if mutable { "sendable" } else { "shareable" };
                        assert!(matches!(&referent_property.judgment,
                            GoalJudgment::Requirement { target: RequirementTarget::Predicate(p), arguments }
                            if p.name() == predicate && arguments == std::slice::from_ref(referent)));
                    }
                    let second = &transfer.slots[1].arrow().captures[0];
                    let local = lower_body(&receipt, module, &caller.id, limits)
                        .unwrap()
                        .expect_finished("the body lowering finishes");
                    let owned = analyze_ownership(&receipt, limits)
                        .expect_finished("the ownership run finishes");
                    let root = owned
                        .roots()
                        .iter()
                        .find(|r| r.site().module == &module.key && r.site().node == caller.node)
                        .unwrap();
                    let expected = if live {
                        Completion::SourceRejected
                    } else {
                        Completion::Checked
                    };
                    assert_eq!(local.completion(), expected);
                    assert_eq!(root.completion(), expected);
                    assert_eq!(root.ordinary_completion(), expected);
                    let graph_expected = if live {
                        GraphCompletion::SourceRejected
                    } else {
                        GraphCompletion::Incomplete
                    };
                    assert_eq!(owned.completion(), graph_expected);
                    if live {
                        assert!(
                            local.mir().is_none()
                                && root.mir().is_none()
                                && root.ordinary_mir().is_none()
                        );
                        for findings in [local.findings(), owned.findings()] {
                            let [finding] = findings else {
                                panic!("one acquisition conflict: {findings:?}")
                            };
                            assert_eq!(finding.code(), "R0201");
                            assert_eq!(finding.site.span, second.site.span);
                            assert_eq!(finding.related.span.bytes(), b"&other");
                        }
                    } else {
                        assert!(local.findings().is_empty() && owned.findings().is_empty());
                        for mir in [local.mir(), root.mir(), root.ordinary_mir()] {
                            let proof = prove_join(
                                mir.unwrap(),
                                node,
                                ids,
                                [(0, "numbers: List<i32>"), (1, "other")],
                            );
                            assert_eq!(proof.frames.each_ref().map(|f| f.exclusive), [false, true]);
                        }
                        let foreign = loader::load_installed(request).unwrap();
                        let other = app(&foreign);
                        assert!(matches!(
                            receipt.scoped_join(other, node),
                            Err(QueryError::InvalidRequest)
                        ));
                        assert!(matches!(
                            lower_body(&receipt, other, &caller.id, limits),
                            Err(QueryError::InvalidRequest)
                        ));
                        assert!(
                            owned
                                .open_obligations()
                                .contains(&GraphObligation::MaskingAndJoin)
                        );
                    }
                    let typed_stats = typed.statistics();
                    crate::limit::assert_triple(
                        &typed,
                        if live {
                            (513278, 65914, 12)
                        } else {
                            (513279, 65916, 12)
                        },
                        "",
                    );
                    let (exact, short) = budget_caps(typed_stats);
                    let replay =
                        analyze_typed(&graph, exact).expect_finished("the typed run finishes");
                    assert_eq!(
                        (replay.completion(), replay.statistics()),
                        (TypedCompletion::Checked, typed_stats)
                    );
                    for cap in short {
                        let report = analyze_typed(&graph, cap);
                        crate::limit::assert_typed_limit(&report);
                    }
                    let stats = local.statistics();
                    if live {
                        let old = AnalysisLimits {
                            max_work: 4192,
                            max_entries: 838,
                            max_depth: 10,
                        };
                        let stopped = lower_body(&receipt, module, &caller.id, old)
                            .unwrap()
                            .expect_finished("the body lowering finishes");
                        assert_eq!(stopped.completion(), Completion::SourceRejected);
                        assert!(stopped.mir().is_none());
                        assert_eq!(stopped.findings()[0].code(), "R0201");
                    }
                    let (exact, short) = budget_caps(stats);
                    let replay = lower_body(&receipt, module, &caller.id, exact)
                        .unwrap()
                        .expect_finished("the body lowering finishes");
                    assert_eq!(
                        (replay.completion(), replay.statistics()),
                        (expected, stats)
                    );
                    for cap in short {
                        let report = lower_body(&receipt, module, &caller.id, cap).unwrap();
                        crate::limit::assert_body_limit(&report);
                    }
                    let graph_stats = owned.statistics();
                    if live {
                        let old = AnalysisLimits {
                            max_work: 213183,
                            max_entries: 5602,
                            max_depth: 10,
                        };
                        let stopped = analyze_ownership(&receipt, old);
                        crate::limit::assert_graph_limit(&stopped);
                    }
                    let (exact, short) = budget_caps(graph_stats);
                    let replay = analyze_ownership(&receipt, exact)
                        .expect_finished("the ownership run finishes");
                    assert_eq!(
                        (replay.completion(), replay.statistics()),
                        (graph_expected, graph_stats)
                    );
                    if live {
                        let [finding] = replay.findings() else {
                            panic!("{:?}", replay.findings())
                        };
                        assert_eq!(finding.code(), "R0201");
                    }
                    for cap in short {
                        let report = analyze_ownership(&receipt, cap);
                        crate::limit::assert_graph_limit(&report);
                    }
                }
            }
        },
    );
}

#[test]
fn installed_join_reacquires_exclusive_list_only_after_completion() {
    use compiler::analysis::ownership::{GraphCompletion, analyze_ownership};

    installed(
        "scoped_join::installed_join_reacquires_exclusive_list_only_after_completion",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            for prefix in ["", "dispose(other);"] {
                let source = format!(
                    r#"{BASE}
import std::routine::join;
function joined(input: List<i32>, extra: List<i32>): [i32, i32] {{
    let mut numbers = input;
    let mut other = extra;
    {prefix}
    let [first, second] = join([() => (&numbers)[0u64], () => (&mut other)[1u64]]);
    let [third, fourth] = join([() => (&mut other)[0u64], () => (&mut numbers)[1u64]]);
    dispose(numbers);
    dispose(other);
    return [first, fourth];
}}
"#
                );
                fs::write(&request.entry, source).unwrap();
                for test_mode in [false, true] {
                    let graph = loader::load_installed(InstalledRequest {
                        test_mode,
                        ..request.clone()
                    })
                    .unwrap();
                    let module = app(&graph);
                    let caller = &module.declarations[named(module, "joined")];
                    let limits = AnalysisLimits::default();
                    let typed =
                        analyze_typed(&graph, limits).expect_finished("the typed run finishes");
                    let receipt = typed
                        .receipt()
                        .expect("both calls type-check independently of ownership");
                    let target = lower_body(&receipt, module, &caller.id, limits)
                        .unwrap()
                        .expect_finished("the body lowering finishes");
                    let owned = analyze_ownership(&receipt, limits)
                        .expect_finished("the ownership run finishes");
                    let root = owned
                        .roots()
                        .iter()
                        .find(|r| r.site().module == &module.key && r.site().node == caller.node)
                        .unwrap();
                    if !prefix.is_empty() {
                        assert_eq!(target.completion(), Completion::SourceRejected);
                        assert_eq!(root.completion(), Completion::SourceRejected);
                        assert_eq!(owned.completion(), GraphCompletion::SourceRejected);
                        assert!(
                            target.mir().is_none()
                                && root.mir().is_none()
                                && root.ordinary_mir().is_none()
                        );
                        for findings in [target.findings(), owned.findings()] {
                            let [finding] = findings else {
                                panic!("one moved backing finding")
                            };
                            assert_eq!(finding.code(), "R0200");
                            assert_eq!(finding.site.span.bytes(), b"&mut other");
                            assert_eq!(finding.related.span.bytes(), b"dispose(other)");
                        }
                        continue;
                    }
                    assert_eq!(target.completion(), Completion::Checked);
                    assert_eq!(root.completion(), Completion::Checked);
                    for mir in [target.mir().unwrap(), root.mir().unwrap()] {
                        let path = straight_blocks(mir, mir.entry);
                        let joins = path
                            .iter()
                            .enumerate()
                            .filter_map(|(i, block)| match &block.operation {
                                Operation::ScopedJoin(proof) => Some((i, proof)),
                                _ => None,
                            })
                            .collect::<Vec<_>>();
                        let [(first_at, first), (second_at, second)] = joins.as_slice() else {
                            panic!("two checked joins")
                        };
                        assert_eq!(first.frames.each_ref().map(|f| f.exclusive), [false, true]);
                        assert_eq!(second.frames.each_ref().map(|f| f.exclusive), [true, true]);
                        let other = first.frames[1].backing.unwrap().root.node;
                        assert_eq!(second.frames[0].backing.unwrap().root.node, other);
                        assert!(path[first_at + 1..*second_at].iter().any(|b| matches!(b.operation,
                            Operation::Borrow { source, holder, exclusive: true }
                            if source.root.node == other && holder.root.node == second.frames[0].capture.unwrap().root.node)));
                    }
                }
            }
        },
    );
}

#[test]
fn installed_join_polls_only_at_its_entry_checkpoint() {
    use compiler::analysis::ownership::JoinNext;

    probe_with_typed(
        "scoped_join::installed_join_polls_only_at_its_entry_checkpoint",
        r#"
            import std::routine::join;
            function joined(input: List<i32>): [i32, i32] {
                let numbers = input;
                let [first, second] = join([() => (&numbers)[0u64], () => (&numbers)[1u64]]);
                dispose(numbers);
                return [first, second];
            }
        "#,
        |_, module, receipt, _| {
            let decl = &module.declarations[named(module, "joined")];
            let report = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                .unwrap()
                .expect_finished("the body lowering finishes");
            assert_eq!(report.completion(), Completion::Checked);
            let mir = report.mir().unwrap();
            let forms: Vec<_> = (0..mir.blocks.len())
                .filter(|&i| matches!(mir.blocks[i].operation, Operation::FormClosure { .. }))
                .collect();
            let joins: Vec<_> = (0..mir.blocks.len())
                .filter(|&i| matches!(mir.blocks[i].operation, Operation::ScopedJoin(_)))
                .collect();
            let [first, second] = forms[..] else {
                panic!("two capture formations")
            };
            let [at] = joins[..] else { panic!("one join") };
            assert!(first < second && second < at);
            if let Some(proof) = mir.cancellation() {
                for block in first..at {
                    assert!(proof.successor(block).is_none(), "block {block}");
                }
            }
            let Operation::ScopedJoin(join) = &mir.blocks[at].operation else {
                unreachable!()
            };
            assert!(!join.entries.is_empty());
            for entry in &join.entries {
                assert_eq!(
                    matches!(entry.next, JoinNext::CancelBeforeCommit),
                    entry.delivery.enabled && entry.delivery.pending && entry.yielded,
                    "{entry:?}"
                );
            }
            assert!(matches!(
                join.before_commit.as_slice(),
                [Obligation::EndStorage(_), Obligation::EndStorage(_)]
            ));
        },
    );
}

fn check_reference_lifecycle(module: &Module, mir: &Mir<'_>, sources: [&str; 2]) {
    use compiler::analysis::ownership::{JoinChildState::*, JoinEvent, JoinNext, Place};

    let path = straight_blocks(mir, mir.entry);
    let [copy_a, form_a, copy_b, form_b, call, export, ..] = path.as_slice() else {
        panic!("staged descriptors followed by canonical join and tuple export")
    };
    let Operation::ScopedJoin(join) = &call.operation else {
        panic!("selected call must use the checked join transitions")
    };
    let Operation::Export(result) = export.operation else {
        panic!("ordinary successor exports the published tuple")
    };
    let places = |places: [Option<Place<'_>>; 2]| places.map(|place| place.map(|p| p.root.node));
    let export_roots = std::array::from_fn(|i| {
        let frame = &join.frames[i];
        let Operation::Copy {
            from,
            into: Some(staged),
        } = [copy_a, copy_b][i].operation
        else {
            panic!("capture formation copies the incoming descriptor, not its address")
        };
        assert_eq!(
            from.root.span.bytes(),
            format!("{}: &i32", sources[i]).as_bytes()
        );
        assert!(std::ptr::eq(from.root.module, &module.key));
        assert_eq!(from.root.node, frame.backing.unwrap().root.node);
        assert_eq!(staged.root.node, frame.capture.unwrap().root.node);
        assert!(
            matches!([form_a, form_b][i].operation, Operation::FormClosure { closure, capture, .. }
            if closure.node == frame.environment.root.node && capture.node == staged.root.node)
        );
        assert!(frame.incoming_list_backing.is_none());
        assert_eq!(frame.result.tuple_element(), Some(i));
        assert_eq!(frame.result.root.node, result.root.node);
        let body = straight_blocks(&frame.body, frame.body.entry);
        let [copy, export, cleanup, returned] = body.as_slice() else {
            panic!("child copies its capture, exports the stage, cleans up and returns")
        };
        let Operation::Copy {
            from,
            into: Some(output),
        } = copy.operation
        else {
            panic!("no child descriptor copy")
        };
        assert_eq!(from.root.node, frame.capture.unwrap().root.node);
        assert_ne!(from.root.node, output.root.node);
        assert!(
            matches!(export.operation, Operation::Export(p) if p.root.node == output.root.node)
        );
        assert!(matches!(&cleanup.operation, Operation::Cleanup(actions)
            if matches!(actions.as_slice(), [Obligation::EndStorage(p)] if p.root.node == from.root.node)));
        assert!(matches!(returned.terminator, Terminator::Return));
        output.root.node
    });
    let keys = join
        .frames
        .each_ref()
        .map(|frame| Some(frame.backing.unwrap().root.node));
    assert!(
        matches!(join.before_commit.as_slice(), [Obligation::EndStorage(b), Obligation::EndStorage(a)]
        if [a.root.node, b.root.node] == join.frames.each_ref().map(|frame| frame.environment.root.node))
    );
    assert!(
        matches!(join.parent_exit.cleanup.as_slice(), [Obligation::EndStorage(b), Obligation::EndStorage(a)]
        if a.root.span.bytes() == b"input: &i32" && b.root.span.bytes() == b"other: &i32")
    );
    let mut cancel_prefixes = [false; 4];
    let mut publish_last = [false; 2];
    for wait in &join.waiting {
        let stages = std::array::from_fn(|i| keys[i].filter(|_| wait.initialized_results[i]));
        let environments = std::array::from_fn(|i| {
            keys[i].filter(|_| matches!(wait.children[i], Entry | Running | Cleaning))
        });
        assert_eq!(places(wait.retained_results), stages);
        assert_eq!(places(wait.environment_backings), environments);
        for (event, next) in &wait.successors {
            match next {
                JoinNext::Publish {
                    transfers,
                    retained_results,
                    ..
                } => {
                    let JoinEvent::FinishChild(i) = *event else {
                        panic!("publication before child finish")
                    };
                    assert!(!wait.deferred);
                    assert_eq!(wait.children[1 - i], Complete);
                    assert_eq!(wait.children[i], AtNormalReturn);
                    assert_eq!(places(*retained_results), keys);
                    assert_eq!(transfers.map(|(from, _)| from.root.node), export_roots);
                    assert_eq!(
                        transfers.map(|(_, into)| into.tuple_element()),
                        [Some(0), Some(1)]
                    );
                    publish_last[i] = true;
                }
                JoinNext::Cancel { retired } => {
                    let JoinEvent::FinishChild(i) = *event else {
                        panic!("stop before child finish")
                    };
                    assert!(wait.deferred);
                    assert_eq!(wait.children[1 - i], Complete);
                    assert!(matches!(wait.children[i], AtNormalReturn | AtDeliveredExit));
                    assert_eq!(
                        places(retired.map(|action| action.map(ended))),
                        std::array::from_fn(
                            |i| wait.initialized_results[i].then_some(export_roots[i])
                        )
                    );
                    let prefix = usize::from(wait.initialized_results[0])
                        + 2 * usize::from(wait.initialized_results[1]);
                    cancel_prefixes[prefix] = true;
                }
                JoinNext::Waiting(_) => {}
                JoinNext::CancelBeforeCommit => panic!("entry-only edge after commit"),
            }
        }
    }
    assert_eq!(publish_last, [true; 2]);
    assert_eq!(cancel_prefixes, [true; 4]);
}

#[test]
fn grouped_reference_publication_keeps_each_result_dependency() {
    probe(
        "scoped_join::grouped_reference_publication_keeps_each_result_dependency",
        r#"
        import std::routine::join;
        function joined(input: &i32, other: &i32): [&i32,&i32] {
            return join((((([((() => ((other)))), () => (((input)))])))));
        }
    "#,
        |_, module, receipt| {
            let d = &module.declarations[named(module, "joined")];
            let lower_raw = |limits| lower_body(receipt, module, &d.id, limits).unwrap();
            let lower = |limits| lower_raw(limits).expect_finished("the body lowering finishes");
            let full = lower(AnalysisLimits::default());
            let s = full.statistics();
            let exact = AnalysisLimits {
                max_work: s.work,
                max_entries: s.entries,
                max_depth: s.max_depth,
            };
            check_reference_lifecycle(
                module,
                lower(exact).mir().expect("grouped published pair"),
                ["other", "input"],
            );
            for short in [
                AnalysisLimits {
                    max_work: s.work - 1,
                    ..exact
                },
                AnalysisLimits {
                    max_entries: s.entries - 1,
                    ..exact
                },
                AnalysisLimits {
                    max_depth: s.max_depth - 1,
                    ..exact
                },
            ] {
                let limited = lower_raw(short);
                crate::limit::assert_body_limit(&limited);
            }
        },
    );
}

#[test]
fn grouped_reference_children_charge_depth_and_keep_the_written_escape() {
    probe(
        "scoped_join::grouped_reference_children_charge_depth_and_keep_the_written_escape",
        r#"
        import std::routine::join;
        function bare(input: &i32): [&i32,&i32] {return join([() => input, () => { let local=2i32; return &local; }]);}
        function grouped(input: &i32): [&i32,&i32] {
            return join((((([((() => (((input))))), ((() => { let local=((2i32)); return ((&((local)))); }))])))));
        }
        function inConstantDeadBranch(input: &i32): [&i32,&i32] {if(false) { return join([() => { let local=2i32; return &local; }, () => input]); } return [input,input];}
        function afterReturn(input: &i32): [&i32,&i32] {return [input,input]; return join([() => { let local=2i32; return &local; }, () => input]);}
    "#,
        |_, module, receipt| {
            let run_raw = |name: &str, limit| {
                let d = &module.declarations[named(module, name)];
                lower_body(receipt, module, &d.id, limit).unwrap()
            };
            let run = |name: &str, limit| {
                run_raw(name, limit).expect_finished("the body lowering finishes")
            };
            let default = AnalysisLimits::default();
            let bare = run("bare", default);
            let grouped = run("grouped", default);
            assert_eq!(bare.completion(), Completion::SourceRejected);
            assert_eq!(grouped.completion(), Completion::SourceRejected);
            let [finding] = grouped.findings() else {
                panic!("one failed child export")
            };
            assert_eq!(finding.code(), "R0202");
            assert_eq!(finding.site.span.bytes(), b"return ((&((local))));");
            assert_eq!(finding.related.span.bytes(), b"local");
            assert!(grouped.mir().is_none());
            assert!(grouped.statistics().max_depth > bare.statistics().max_depth);
            let capped = run_raw(
                "grouped",
                AnalysisLimits {
                    max_depth: bare.statistics().max_depth,
                    ..default
                },
            );
            crate::limit::assert_body_limit(&capped);
            let dead = run("inConstantDeadBranch", default);
            assert_eq!(dead.completion(), Completion::SourceRejected);
            assert!(dead.mir().is_none());
            let [dead_finding] = dead.findings() else {
                panic!("one failed child export in the constant dead branch")
            };
            assert_eq!(dead_finding.code(), "R0202");
            assert_eq!(dead_finding.site.span.bytes(), b"return &local;");
            assert_eq!(dead_finding.related.span.bytes(), b"local");
            assert!(run("afterReturn", default).mir().is_some());
        },
    );
}

#[test]
fn typed_reference_operand_groups_count_toward_depth() {
    installed(
        "scoped_join::typed_reference_operand_groups_count_toward_depth",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            for test_mode in [false, true] {
                let mut bare_depth = 0;
                for groups in [0, 20] {
                    let open = "(".repeat(groups);
                    let close = ")".repeat(groups);
                    fs::write(&request.entry,format!("{BASE}\nimport std::routine::join;\nfunction joined(input:&i32): [&i32,&i32] {{ return join([() => input, () => {{ let local=2i32; return &{open}local{close}; }}]); }}")).unwrap();
                    let graph = loader::load_installed(InstalledRequest {
                        test_mode,
                        ..request.clone()
                    })
                    .unwrap();
                    let typed = analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes");
                    assert!(typed.receipt().is_some());
                    if groups == 0 {
                        bare_depth = typed.statistics().max_depth;
                    } else {
                        assert!(typed.statistics().max_depth >= groups);
                        let short = analyze_typed(
                            &graph,
                            AnalysisLimits {
                                max_depth: bare_depth,
                                ..Default::default()
                            },
                        );
                        crate::limit::assert_typed_limit(&short);
                    }
                }
            }
        },
    );
}

#[test]
fn unsupported_reference_children_preserve_prior_typed_caps() {
    installed(
        "scoped_join::unsupported_reference_children_preserve_prior_typed_caps",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            for (params, jobs, max_work, max_entries, max_depth) in [
                (
                    "input: &i32, work: () => &i32",
                    "() => input, work",
                    504645,
                    63681,
                    12,
                ),
                (
                    "input: &i32",
                    "() => input, () => { let local = 2i32; return &(local + 1i32); }",
                    505361,
                    63983,
                    14,
                ),
            ] {
                fs::write(&request.entry,format!("{BASE}\nimport std::routine::join;\nfunction joined({params}): [&i32, &i32] {{\n    return join([{jobs}]);\n}}\n")).unwrap();
                for test_mode in [false, true] {
                    let graph = loader::load_installed(InstalledRequest {
                        test_mode,
                        ..request.clone()
                    })
                    .unwrap();
                    let old = analyze_typed(
                        &graph,
                        AnalysisLimits {
                            max_work,
                            max_entries,
                            max_depth,
                        },
                    )
                    .expect_finished("the typed run finishes");
                    assert_eq!(old.completion(), TypedCompletion::Incomplete);
                    assert!(old.receipt().is_none());
                }
            }
        },
    );
}

#[test]
fn installed_join_checks_reference_result_escape_per_slot() {
    use compiler::analysis::ownership::{GraphCompletion, GraphObligation, analyze_ownership};
    use compiler::analysis::scalars::generics::{GoalId, GoalJudgment, callables::CaptureForm};
    use compiler::analysis::typed::ScopedJoinReference;
    use compiler::analysis::{
        DeclarationShape, InvocationMode, Statistics, TypeTerm, ordinary::RequirementTarget,
    };

    let caps = |stats: Statistics| {
        let exact = AnalysisLimits {
            max_work: stats.work,
            max_entries: stats.entries,
            max_depth: stats.max_depth,
        };
        let short = [
            AnalysisLimits {
                max_work: exact.max_work - 1,
                ..exact
            },
            AnalysisLimits {
                max_entries: exact.max_entries - 1,
                ..exact
            },
            AnalysisLimits {
                max_depth: exact.max_depth - 1,
                ..exact
            },
        ];
        (exact, short)
    };

    installed(
        "scoped_join::installed_join_checks_reference_result_escape_per_slot",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            for (parameters, first, second, expected) in [
                (
                    "input: &i32",
                    "input",
                    "{ let local = 2i32; return &local; }",
                    Completion::SourceRejected,
                ),
                (
                    "input: &i32, other: &i32",
                    "input",
                    "other",
                    Completion::Checked,
                ),
                (
                    "input: &i32, other: &i32",
                    "other",
                    "input",
                    Completion::Checked,
                ),
                (
                    "input: &i32, other: &i32",
                    "input",
                    "input",
                    Completion::Checked,
                ),
            ] {
                fs::write(
                    &request.entry,
                    format!("{BASE}\nimport std::routine::join;\nfunction joined({parameters}): [&i32, &i32] {{\n    return join([() => {first}, () => {second}]);\n}}\n"),
                )
                .unwrap();
                for test_mode in [false, true] {
                    let graph = loader::load_installed(InstalledRequest {
                        test_mode,
                        ..request.clone()
                    })
                    .unwrap();
                    captured_keys(&graph, true);
                    let limits = AnalysisLimits::default();
                    let typed =
                        analyze_typed(&graph, limits).expect_finished("the typed run finishes");
                    assert_eq!(typed.completion(), TypedCompletion::Checked, "{second}");
                    let residence = typed.result_use().unwrap();
                    assert!(residence.pending().is_empty() && residence.discards().is_empty());
                    let receipt = typed.receipt().unwrap();
                    let module = app(&graph);
                    let caller = &module.declarations[named(module, "joined")];
                    let call = call_node(module, "join([");
                    let proof = receipt.scoped_join(module, call).unwrap().unwrap();
                    let ordinary = typed.bodies().ordinary_call(module, call).unwrap().unwrap();
                    let selection = typed
                        .bodies()
                        .goal(ordinary.goal.as_ref().unwrap())
                        .unwrap();
                    let selected = selection.selection.as_ref().unwrap();
                    assert_eq!(selected.implementation, &proof.role.implementation.id);
                    assert_eq!(selected.alternative, proof.alternative);
                    assert!(ordinary.checked && ordinary.premise.is_none());
                    assert_eq!(selection.dependencies.len(), 6);
                    let proved = |id: &GoalId, name: &str| {
                        let goal = typed.bodies().goal(id).unwrap();
                        let intrinsic = graph
                            .prelude()
                            .intrinsics
                            .iter()
                            .find(|id| id.name() == name)
                            .unwrap();
                        assert_eq!(goal.state, GoalState::Proved);
                        assert!(goal.premise.is_none());
                        assert!(matches!(&goal.judgment, GoalJudgment::Requirement {
                            target: RequirementTarget::Predicate(id), ..
                        } if *id == intrinsic));
                        goal
                    };
                    let signature = typed
                        .inventory()
                        .type_facts()
                        .declarations()
                        .find(|facts| facts.declaration.id == caller.id)
                        .unwrap();
                    let DeclarationShape::Function { parameters, .. } = &signature.shape else {
                        panic!("checked caller signature")
                    };
                    let mut requirements = Vec::new();
                    for (i, slot) in proof.slots.iter().enumerate() {
                        let arrow = slot.arrow();
                        assert_eq!(slot.path, [i]);
                        assert_eq!(arrow.mode, Some(InvocationMode::ReadOnly));
                        assert!(arrow.premise.is_none() && arrow.parameters.is_empty());
                        assert_eq!(selected.substitution[2 + i].argument, arrow.result);
                        let TypeTerm::Reference {
                            mutable: false,
                            referent,
                        } = arrow.result.as_ref()
                        else {
                            panic!("shared descriptor")
                        };
                        assert!(
                            matches!(referent.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32")
                        );
                        for id in [&slot.callable_once, &slot.send_job, &slot.send_result] {
                            assert!(
                                selection.dependencies.contains(id) && !requirements.contains(&id)
                            );
                            requirements.push(id);
                        }
                        let invoke = proved(&slot.callable_once, "callableOnce");
                        assert!(
                            matches!(&invoke.judgment, GoalJudgment::Requirement { arguments, .. }
                            if matches!(arguments.as_slice(), [job, input, result]
                                if job == &selected.substitution[i].argument && result == &arrow.result
                                    && matches!(input.as_ref(), TypeTerm::Tuple(xs) if xs.is_empty())))
                        );
                        let job = proved(&slot.send_job, "sendable");
                        assert!(std::ptr::eq(job.arrow_origin.as_deref().unwrap(), arrow));
                        let result = proved(&slot.send_result, "sendable");
                        assert!(result.arrow_origin.is_none());
                        assert!(
                            matches!(&result.judgment, GoalJudgment::Requirement { arguments, .. }
                            if arguments == std::slice::from_ref(&arrow.result))
                        );
                        let body = module.syntax.nodes[arrow.site.node].children[1];
                        match slot.reference_result.unwrap() {
                            ScopedJoinReference::Incoming { parameter, value } => {
                                assert!(i == 0 || expected == Completion::Checked);
                                let wanted = [first, second][i];
                                let formal = usize::from(wanted == "other");
                                assert_eq!(parameter, &parameters[formal].declaration.id);
                                assert_eq!(value.node, body);
                                assert_eq!(value.span.bytes(), wanted.as_bytes());
                                let [capture] = arrow.captures.as_slice() else {
                                    panic!("one carried descriptor")
                                };
                                assert_eq!(capture.path.root, parameter);
                                assert_eq!(capture.site.span, value.span);
                                assert_eq!(
                                    capture.form,
                                    CaptureForm::CarriedReference { mutable: false }
                                );
                                assert_eq!(capture.storage.as_ref(), Some(&arrow.result));
                                let [property] = job.dependencies.as_slice() else {
                                    panic!("one capture proof")
                                };
                                let property = proved(property, "sendable");
                                assert_eq!(property.source.span, value.span);
                                assert!(
                                    matches!(&property.judgment, GoalJudgment::Requirement { arguments, .. }
                                    if arguments == std::slice::from_ref(&arrow.result))
                                );
                            }
                            ScopedJoinReference::ChildLocal { binding, returning } => {
                                assert_eq!((i, expected), (1, Completion::SourceRejected));
                                assert!(arrow.captures.is_empty() && job.dependencies.is_empty());
                                assert_eq!(
                                    module.syntax.nodes[body].children,
                                    [binding.node, returning.node]
                                );
                                assert_eq!(binding.span.bytes(), b"let local = 2i32;");
                                assert_eq!(returning.span.bytes(), b"return &local;");
                            }
                        }
                    }
                    assert_ne!(
                        proof.slots[0].arrow().site.node,
                        proof.slots[1].arrow().site.node
                    );
                    let local = lower_body(&receipt, module, &caller.id, limits)
                        .unwrap()
                        .expect_finished("the body lowering finishes");
                    assert_eq!(local.completion(), expected);
                    assert_eq!(local.mir().is_some(), expected == Completion::Checked);
                    let owned = analyze_ownership(&receipt, limits)
                        .expect_finished("the ownership run finishes");
                    let root = owned
                        .roots()
                        .iter()
                        .find(|r| r.site().module == &module.key && r.site().node == caller.node)
                        .unwrap();
                    assert_eq!(root.completion(), expected);
                    assert_eq!(root.ordinary_completion(), expected);
                    assert_eq!(root.mir().is_some(), expected == Completion::Checked);
                    assert_eq!(
                        root.ordinary_mir().is_some(),
                        expected == Completion::Checked
                    );
                    assert!(
                        owned
                            .open_obligations()
                            .contains(&GraphObligation::MaskingAndJoin)
                    );
                    if expected == Completion::SourceRejected {
                        assert_eq!(owned.completion(), GraphCompletion::SourceRejected);
                        assert!(root.dependencies().is_empty());
                        for findings in [local.findings(), owned.findings()] {
                            let [finding] = findings else {
                                panic!("one child-local escape")
                            };
                            assert_eq!(finding.code(), "R0202");
                            assert_eq!(finding.site.span.bytes(), b"return &local;");
                            assert_eq!(finding.related.span.bytes(), b"local");
                        }
                    } else {
                        assert_eq!(owned.completion(), GraphCompletion::Incomplete);
                        assert!(local.findings().is_empty() && owned.findings().is_empty());
                        assert!(local.blocked_at().is_none() && root.blocked_at().is_none());
                        for mir in [local.mir().unwrap(), root.mir().unwrap()] {
                            check_reference_lifecycle(module, mir, [first, second]);
                        }
                        assert!(matches!(root.dependencies(), [dependency] if matches!(
                            dependency.contract,
                            compiler::analysis::ownership::DependencyContract::ScopedJoin { bridge, .. }
                                if bridge == &proof.role.bridge.id
                        )));
                        let foreign = loader::load_installed(InstalledRequest {
                            test_mode,
                            ..request.clone()
                        })
                        .unwrap();
                        let other = app(&foreign);
                        assert_eq!(
                            receipt.scoped_join(other, call).unwrap_err(),
                            QueryError::InvalidRequest
                        );
                        assert_eq!(
                            lower_body(&receipt, other, &caller.id, limits).unwrap_err(),
                            QueryError::InvalidRequest,
                        );
                    }
                    check_typed_budget(&graph, &typed);
                    let (exact, short) = caps(local.statistics());
                    let replay = lower_body(&receipt, module, &caller.id, exact)
                        .unwrap()
                        .expect_finished("the body lowering finishes");
                    assert_eq!(replay.statistics(), local.statistics());
                    assert_eq!(replay.completion(), expected);
                    assert_eq!(replay.findings().len(), local.findings().len());
                    for short in short {
                        let exhausted = lower_body(&receipt, module, &caller.id, short).unwrap();
                        crate::limit::assert_body_limit(&exhausted);
                    }
                    let (exact, short) = caps(owned.statistics());
                    let replay = analyze_ownership(&receipt, exact)
                        .expect_finished("the ownership run finishes");
                    assert_eq!(replay.statistics(), owned.statistics());
                    assert_eq!(replay.completion(), owned.completion());
                    for short in short {
                        let exhausted = analyze_ownership(&receipt, short);
                        crate::limit::assert_graph_limit(&exhausted);
                    }
                }
            }
        },
    );
}

#[test]
fn installed_join_does_not_weaken_the_callers_retained_alias() {
    use compiler::analysis::ownership::{GraphCompletion, analyze_ownership};

    installed(
        "scoped_join::installed_join_does_not_weaken_the_callers_retained_alias",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            for (statements, expected) in [
                (
                    "dispose(first); return *retained;",
                    Completion::SourceRejected,
                ),
                (
                    "let value = *retained; dispose(first); return value;",
                    Completion::Checked,
                ),
            ] {
                fs::write(
                    &request.entry,
                    format!("{BASE}\nimport std::routine::join;\nfunction joined(input: &i32, other: &i32): [&i32,&i32] {{ return join([() => input, () => other]); }}\nfunction caller(first: i32, second: i32): i32 {{ let [a,b] = joined(&first, &second); let retained = b; {statements} }}"),
                ).unwrap();
                for test_mode in [false, true] {
                    let graph = loader::load_installed(InstalledRequest {
                        test_mode,
                        ..request.clone()
                    })
                    .unwrap();
                    let limits = AnalysisLimits::default();
                    let typed =
                        analyze_typed(&graph, limits).expect_finished("the typed run finishes");
                    let receipt = typed
                        .receipt()
                        .expect("the ordinary caller has a typed receipt");
                    let module = app(&graph);
                    let caller = &module.declarations[named(module, "caller")];
                    let joined = &module.declarations[named(module, "joined")].id;
                    let target = lower_body(&receipt, module, &caller.id, limits)
                        .unwrap()
                        .expect_finished("the body lowering finishes");
                    let owned = analyze_ownership(&receipt, limits)
                        .expect_finished("the ownership run finishes");
                    let root = owned
                        .roots()
                        .iter()
                        .find(|r| r.site().module == &module.key && r.site().node == caller.node)
                        .unwrap();
                    assert_eq!(target.completion(), expected, "{:?}", target.blocked_at());
                    assert_eq!(root.completion(), expected, "{:?}", root.blocked_at());
                    if expected == Completion::SourceRejected {
                        assert_eq!(owned.completion(), GraphCompletion::SourceRejected);
                        assert!(target.mir().is_none() && root.mir().is_none());
                        for findings in [target.findings(), owned.findings()] {
                            let [finding] = findings else {
                                panic!("one caller-restriction finding")
                            };
                            assert_eq!(finding.code(), "R0203");
                            assert_eq!(finding.site.span.bytes(), b"dispose(first)");
                            assert_eq!(finding.related.span.bytes(), b"&first");
                        }
                    } else {
                        assert_eq!(owned.completion(), GraphCompletion::Incomplete);
                        for mir in [target.mir().unwrap(), root.mir().unwrap()] {
                            assert!(mir.blocks.iter().any(|block| matches!(block.operation, Operation::Call { callee, .. } if callee == joined)));
                            assert!(
                                !mir.blocks.iter().any(|block| matches!(
                                    block.operation,
                                    Operation::ScopedJoin(_)
                                ))
                            );
                        }
                    }
                }
            }
        },
    );
}

const ORDERED: &str = r#"
import std::routine::join;
function ordered(input: List<i32>): [i32, bool] {
    let numbers = input;
    let [first, second] = join([() => (&numbers)[0u64], () => (&numbers)[1u64] == 29i32]);
    dispose(numbers);
    return [first, second];
}
"#;

#[test]
fn unsupported_comparison_operands_keep_their_old_typed_budgets() {
    installed(
        "scoped_join::unsupported_comparison_operands_keep_their_old_typed_budgets",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            for (expr, max_work, max_entries, max_depth) in [
                ("29i32 == (&numbers)[1u64]", 507210, 64454, 12),
                ("((29i32)) == (((&numbers)[1u64]))", 507921, 64546, 14),
                ("(&numbers)[1u64] == (2i32+27i32)", 507614, 64520, 12),
                ("((&numbers)[1u64]+0i32) == 29i32", 507618, 64520, 14),
            ] {
                fs::write(
                    &request.entry,
                    format!(
                        "{BASE}{}",
                        ORDERED.replace("(&numbers)[1u64] == 29i32", expr)
                    ),
                )
                .unwrap();
                for test_mode in [false, true] {
                    let graph = loader::load_installed(InstalledRequest {
                        test_mode,
                        ..request.clone()
                    })
                    .unwrap();
                    let report = analyze_typed(
                        &graph,
                        AnalysisLimits {
                            max_work,
                            max_entries,
                            max_depth,
                        },
                    )
                    .expect_finished("the typed run finishes");
                    assert_eq!(report.completion(), TypedCompletion::Incomplete, "{expr}");
                    assert!(report.receipt().is_none());
                    assert!(
                        report
                            .result_use()
                            .unwrap()
                            .pending()
                            .iter()
                            .any(|p| p.blocker == ResultUseBlocker::CallBoundary)
                    );
                }
            }
        },
    );
}

fn prove_ordered_join(
    mir: &Mir<'_>,
    node: usize,
    ids: [&loader::DeclarationId; 3],
    reads: [(u64, &str); 2],
    literal: i32,
) {
    let join = prove_join(mir, node, ids, reads);
    for (i, frame) in join.frames.iter().enumerate() {
        let body = straight_blocks(&frame.body, frame.body.entry);
        let [read, tail @ ..] = body.as_slice() else {
            panic!("child expression and cleanup")
        };
        let Operation::ReadListI32 {
            view,
            backing,
            into: Some(result),
            ..
        } = read.operation
        else {
            panic!("the actual List index runs first")
        };
        assert_eq!(view.root.node, frame.capture.unwrap().root.node);
        assert_eq!(
            backing.root.node,
            frame.incoming_list_backing.unwrap().root.node
        );
        let (result, tail) = if reads[i].0 == 1 {
            let [compare, tail @ ..] = tail else {
                panic!("the read feeds a comparison")
            };
            let Operation::EqualI32Literal {
                from,
                literal: rhs,
                into,
            } = compare.operation
            else {
                panic!("the Boolean result is computed, not initialized from its type")
            };
            assert_eq!(rhs, literal);
            assert_eq!(from.root.node, result.root.node);
            assert_ne!(from.root.node, into.root.node);
            assert_eq!(compare.site.node, into.root.node);
            (into, tail)
        } else {
            (result, tail)
        };
        let [export, cleanup, terminal] = tail else {
            panic!("stage, clean, terminate")
        };
        assert!(
            matches!(export.operation, Operation::Export(from) if from.root.node == result.root.node)
        );
        assert!(matches!(&cleanup.operation, Operation::Cleanup(actions)
            if matches!(actions.as_slice(), [Obligation::EndStorage(view)] if view.root.node == frame.capture.unwrap().root.node)));
        assert!(matches!(terminal.terminator, Terminator::Return));
    }
    let path = straight_blocks(mir, mir.entry);
    let suffix = path
        .iter()
        .skip_while(|b| b.site.node != node || !matches!(b.operation, Operation::ScopedJoin(_)))
        .skip(1);
    let copies: Vec<_> = suffix
        .clone()
        .filter_map(|b| match b.operation {
            Operation::Copy {
                from,
                into: Some(into),
            } => Some((from, into)),
            _ => None,
        })
        .collect();
    let [bind_first, bind_second, return_first, return_second] = copies.as_slice() else {
        panic!("destructure published members, then copy the binders into the return tuple")
    };
    for (i, ((from, into), (bound, returned))) in [bind_first, bind_second]
        .into_iter()
        .zip([return_first, return_second])
        .enumerate()
    {
        assert_eq!(from.root.node, join.frames[i].result.root.node);
        assert_eq!(from.tuple_element(), Some(i));
        assert_eq!(into.root.node, bound.root.node);
        assert_eq!(
            into.root.span.bytes(),
            [b"first".as_slice(), b"second".as_slice()][i]
        );
        assert_eq!(returned.tuple_element(), Some(i));
        assert!(suffix.clone().any(
            |b| matches!(b.operation, Operation::Export(p) if p.root.node == returned.root.node)
        ));
    }
    for state in &join.waiting {
        use compiler::analysis::ownership::JoinChildState::{Cleaning, Entry, Running};
        for i in 0..2 {
            let root = join.frames[i].backing.unwrap().root.node;
            assert_eq!(state.retained_backings[i].unwrap().root.node, root);
            assert_eq!(state.retained_results[i].map(|p| p.root.node), None);
            assert_eq!(
                state.environment_backings[i].map(|p| p.root.node),
                matches!(state.children[i], Entry | Running | Cleaning).then_some(root)
            );
        }
    }
}

#[test]
fn grouped_list_comparison_preserves_the_checked_operands() {
    use compiler::analysis::ownership::analyze_ownership;
    let source = ORDERED.replace(
        "() => (&numbers)[1u64] == 29i32",
        "(() => { return (( ((&numbers)[((1u64))]) == (((29i32))) )); })",
    );
    probe_with_typed(
        "scoped_join::grouped_list_comparison_preserves_the_checked_operands",
        &source,
        |_, module, receipt, typed| {
            let d = &module.declarations[named(module, "ordered")];
            let call = call_node(module, "join([");
            let role = typed.routine_role().unwrap();
            let local = lower_body(receipt, module, &d.id, AnalysisLimits::default())
                .unwrap()
                .expect_finished("the body lowering finishes");
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = graph
                .roots()
                .iter()
                .find(|r| r.site().module == &module.key && r.site().node == d.node)
                .unwrap();
            for mir in [local.mir().unwrap(), root.mir().unwrap()] {
                prove_ordered_join(
                    mir,
                    call,
                    [&role.family.id, &role.implementation.id, &role.bridge.id],
                    [(0, "numbers"), (1, "numbers")],
                    29,
                );
            }
            let s = local.statistics();
            let short = lower_body(
                receipt,
                module,
                &d.id,
                AnalysisLimits {
                    max_depth: s.max_depth - 1,
                    ..Default::default()
                },
            )
            .unwrap();
            crate::limit::assert_body_limit(&short);
        },
    );
}

#[test]
fn installed_join_publishes_heterogeneous_list_results_in_input_order() {
    use compiler::analysis::TypeTerm;
    use compiler::analysis::generics::{GoalJudgment, callables::CaptureForm};
    use compiler::analysis::ordinary::RequirementTarget;
    use compiler::analysis::ownership::{GraphObligation, analyze_ownership};
    use compiler::analysis::scalars::data::{DataExpression, PatternProjection};

    installed(
        "scoped_join::installed_join_publishes_heterogeneous_list_results_in_input_order",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            for split in [false, true] {
                for reverse in [false, true] {
                    let other = if split { "other" } else { "numbers" };
                    let mut source =
                        ORDERED.replace("(&numbers)[1u64]", &format!("(&{other})[1u64]"));
                    if split {
                        source = source
                            .replace("input: List<i32>", "input: List<i32>, extra: List<i32>")
                            .replace(
                                "let numbers = input;",
                                "let numbers = input;\n    let other = extra;",
                            )
                            .replace(
                                "dispose(numbers);",
                                "dispose(numbers);\n    dispose(other);",
                            );
                    }
                    let literal = if split { 31 } else { 29 };
                    source = source.replace("29i32", &format!("{literal}i32"));
                    let jobs = [
                        "() => (&numbers)[0u64]".to_owned(),
                        format!("() => (&{other})[1u64] == {literal}i32"),
                    ];
                    let mut order = [0, 1];
                    if reverse {
                        order.swap(0, 1);
                        source = source.replace("[i32, bool]", "[bool, i32]").replace(
                            &format!("{}, {}", jobs[0], jobs[1]),
                            &format!("{}, {}", jobs[1], jobs[0]),
                        );
                    }
                    fs::write(&request.entry, format!("{BASE}{source}")).unwrap();
                    for test_mode in [false, true] {
                        let graph = loader::load_installed(InstalledRequest {
                            test_mode,
                            ..request.clone()
                        })
                        .unwrap();
                        captured_keys(&graph, true);
                        let module = app(&graph);
                        let caller = &module.declarations[named(module, "ordered")];
                        let node = call_node(module, "join([");
                        let limits = AnalysisLimits::default();
                        let typed =
                            analyze_typed(&graph, limits).expect_finished("the typed run finishes");
                        assert_eq!(
                            typed.completion(),
                            TypedCompletion::Checked,
                            "{source}: {:?}",
                            typed
                                .result_use()
                                .unwrap()
                                .pending()
                                .iter()
                                .map(|p| (p.blocker, p.site.span.start()))
                                .collect::<Vec<_>>()
                        );
                        let residence = typed.result_use().unwrap();
                        assert!(residence.pending().is_empty() && residence.discards().is_empty());
                        let receipt = typed.receipt().unwrap();
                        let proof = receipt.scoped_join(module, node).unwrap().unwrap();
                        let call = typed.bodies().node(module, node).unwrap().unwrap();
                        let NodeFactKind::Expression(call) = &call.kind else {
                            panic!("call expression")
                        };
                        let TypeTerm::Tuple(outputs) = call.ty.as_ref() else {
                            panic!("ordered result tuple")
                        };
                        let pattern = module
                            .syntax
                            .nodes
                            .iter()
                            .enumerate()
                            .filter_map(|(i, _)| typed.bodies().node(module, i).unwrap())
                            .find_map(|f| match &f.kind {
                                NodeFactKind::Pattern(p) if p.source.node == node => Some(p),
                                _ => None,
                            })
                            .unwrap();
                        assert_eq!(pattern.ty, call.ty);
                        for (i, name) in ["first", "second"].into_iter().enumerate() {
                            let declaration = &module.declarations[named(module, name)].id;
                            let binder = pattern
                                .binders
                                .iter()
                                .find(|b| b.declaration == declaration)
                                .unwrap();
                            assert_eq!(binder.ty, outputs[i]);
                            assert_eq!(binder.projections, [PatternProjection::TupleElement(i)]);
                        }
                        let ordinary = typed.bodies().ordinary_call(module, node).unwrap().unwrap();
                        let winner = typed
                            .bodies()
                            .goal(ordinary.goal.as_ref().unwrap())
                            .unwrap();
                        let selected = winner.selection.as_ref().unwrap();
                        assert_eq!(selected.implementation, &proof.role.implementation.id);
                        assert_eq!(selected.alternative, proof.alternative);
                        assert_eq!(winner.dependencies.len(), 6);
                        let reads = order.map(|i| [(0, "numbers"), (1, other)][i]);
                        for (i, slot) in proof.slots.iter().enumerate() {
                            let arrow = slot.arrow();
                            let job = order[i];
                            assert_eq!(slot.path, [i]);
                            assert!(slot.reference_result.is_none());
                            assert_eq!(arrow.site.span.bytes(), jobs[job].as_bytes());
                            assert!(
                                matches!(arrow.result.as_ref(), TypeTerm::Primitive(p) if p.name() == ["i32", "bool"][job])
                            );
                            assert_eq!(arrow.result, outputs[i]);
                            assert_eq!(selected.substitution[2 + i].argument, arrow.result);
                            let [capture] = arrow.captures.as_slice() else {
                                panic!("one borrowed List")
                            };
                            assert_eq!(
                                capture.form,
                                CaptureForm::ExplicitBorrow { mutable: false }
                            );
                            assert_eq!(
                                capture.path.root,
                                &module.declarations[named(module, reads[i].1)].id
                            );
                            for (id, name) in [
                                (&slot.callable_once, "callableOnce"),
                                (&slot.send_job, "sendable"),
                                (&slot.send_result, "sendable"),
                            ] {
                                assert!(winner.dependencies.contains(id));
                                let goal = typed.bodies().goal(id).unwrap();
                                assert_eq!(goal.state, GoalState::Proved);
                                assert!(goal.premise.is_none());
                                let GoalJudgment::Requirement {
                                    target: RequirementTarget::Predicate(predicate),
                                    arguments,
                                } = &goal.judgment
                                else {
                                    panic!("{name} requirement")
                                };
                                assert_eq!(predicate.name(), name);
                                if id == &slot.callable_once {
                                    assert!(matches!(arguments.as_slice(), [job, input, output]
                                        if *job == selected.substitution[i].argument && *output == arrow.result
                                            && matches!(input.as_ref(), TypeTerm::Tuple(t) if t.is_empty())));
                                } else if id == &slot.send_job {
                                    assert_eq!(
                                        arguments,
                                        &[selected.substitution[i].argument.clone()]
                                    );
                                    assert!(std::ptr::eq(
                                        goal.arrow_origin.as_deref().unwrap(),
                                        arrow
                                    ));
                                    let [dependency] = goal.dependencies.as_slice() else {
                                        panic!("capture evidence")
                                    };
                                    let property = typed.bodies().goal(dependency).unwrap();
                                    assert_eq!(property.state, GoalState::Proved);
                                    assert_eq!(property.source.node, capture.site.node);
                                } else {
                                    assert_eq!(arguments, std::slice::from_ref(&arrow.result));
                                    assert!(goal.arrow_origin.is_none());
                                }
                            }
                            let body = module.syntax.nodes[arrow.site.node].children[1];
                            let body_fact = typed.bodies().node(module, body).unwrap().unwrap();
                            assert!(
                                matches!(&body_fact.kind, NodeFactKind::Expression(value) if value.ty == arrow.result)
                            );
                            let read = if job == 0 {
                                body
                            } else {
                                let syntax = &module.syntax.nodes[body];
                                assert_eq!(syntax.kind, NodeKind::Binary("=="));
                                assert_eq!(
                                    module.syntax.nodes[syntax.children[1]].span.bytes(),
                                    format!("{literal}i32").as_bytes()
                                );
                                syntax.children[0]
                            };
                            let fact = typed.bodies().node(module, read).unwrap().unwrap();
                            let NodeFactKind::Expression(value) = &fact.kind else {
                                panic!("actual read")
                            };
                            assert!(
                                matches!(value.ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32")
                            );
                            let Some(DataExpression::ListIndex {
                                declaration,
                                base,
                                selector,
                            }) = value.data
                            else {
                                panic!("checked index")
                            };
                            assert_eq!(declaration, &typed.list_role().unwrap().declaration.id);
                            assert_eq!(module.syntax.nodes[base].children, [capture.site.node]);
                            assert_eq!(
                                module.syntax.nodes[selector].span.bytes(),
                                [b"0u64", b"1u64"][job]
                            );
                        }
                        let ids = [
                            &proof.role.family.id,
                            &proof.role.implementation.id,
                            &proof.role.bridge.id,
                        ];
                        let report = lower_body(&receipt, module, &caller.id, limits)
                            .unwrap()
                            .expect_finished("the body lowering finishes");
                        assert_eq!(report.completion(), Completion::Checked, "{source}");
                        prove_ordered_join(report.mir().unwrap(), node, ids, reads, literal);
                        let owned = analyze_ownership(&receipt, limits)
                            .expect_finished("the ownership run finishes");
                        let root = owned
                            .roots()
                            .iter()
                            .find(|r| {
                                r.site().module == &module.key && r.site().node == caller.node
                            })
                            .unwrap();
                        assert_eq!(root.completion(), Completion::Checked);
                        assert!(
                            owned
                                .open_obligations()
                                .contains(&GraphObligation::MaskingAndJoin)
                        );
                        prove_ordered_join(root.mir().unwrap(), node, ids, reads, literal);

                        let (exact, short) = budget_caps(typed.statistics());
                        let replay =
                            analyze_typed(&graph, exact).expect_finished("the typed run finishes");
                        assert_eq!(replay.statistics(), typed.statistics());
                        assert!(replay.receipt().is_some());
                        for cap in short {
                            let exhausted = analyze_typed(&graph, cap);
                            crate::limit::assert_typed_limit(&exhausted);
                        }
                        let (exact, short) = budget_caps(report.statistics());
                        let replay = lower_body(&receipt, module, &caller.id, exact)
                            .unwrap()
                            .expect_finished("the body lowering finishes");
                        assert_eq!(replay.statistics(), report.statistics());
                        assert!(replay.mir().is_some());
                        for cap in short {
                            let exhausted = lower_body(&receipt, module, &caller.id, cap).unwrap();
                            crate::limit::assert_body_limit(&exhausted);
                        }
                        let (exact, short) = budget_caps(owned.statistics());
                        let replay = analyze_ownership(&receipt, exact)
                            .expect_finished("the ownership run finishes");
                        assert_eq!(replay.statistics(), owned.statistics());
                        assert_eq!(replay.completion(), owned.completion());
                        for cap in short {
                            let exhausted = analyze_ownership(&receipt, cap);
                            crate::limit::assert_graph_limit(&exhausted);
                        }
                    }
                }
            }
        },
    );
}

#[test]
fn installed_join_does_not_reorder_results_to_fit_an_expected_type() {
    installed(
        "scoped_join::installed_join_does_not_reorder_results_to_fit_an_expected_type",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            let direct = ORDERED
                .replace("let [first, second] = join", "return join")
                .replace("    dispose(numbers);\n    return [first, second];\n", "");
            for reverse in [false, true] {
                let source = if reverse {
                    direct.replace(
                        "() => (&numbers)[0u64], () => (&numbers)[1u64] == 29i32",
                        "() => (&numbers)[1u64] == 29i32, () => (&numbers)[0u64]",
                    )
                } else {
                    direct.replace("[i32, bool]", "[bool, i32]")
                };
                fs::write(&request.entry, format!("{BASE}{source}")).unwrap();
                for test_mode in [false, true] {
                    let graph = loader::load_installed(InstalledRequest {
                        test_mode,
                        ..request.clone()
                    })
                    .unwrap();
                    let typed = analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes");
                    assert_eq!(typed.completion(), TypedCompletion::SourceRejected);
                    assert!(typed.receipt().is_none());
                    let [finding] = typed.bodies().findings() else {
                        panic!("one wrong-order type mismatch")
                    };
                    assert_eq!(finding.kind.code(), "R0100");
                    assert_eq!(finding.site.module, &app(&graph).key);
                    assert_eq!(finding.site.node, call_node(app(&graph), "join(["));
                }
            }
        },
    );
}

#[test]
fn installed_result_transfer_proves_the_actual_error_wrapper() {
    use compiler::analysis::generics::GoalJudgment;
    use compiler::analysis::ordinary::RequirementTarget;
    use compiler::analysis::{Type, TypeTerm};

    probe_with_typed(
        "scoped_join::installed_result_transfer_proves_the_actual_error_wrapper",
        r#"
            function require<T>(value: T): bool where sendable(T) { let _ = value; return true; }
            function whole(value: Result<bool, i32>): bool { return require(value); }
            function ok(): bool { return require(Result<bool, i32>.Ok(true)); }
            function err(): bool { return require(Err<bool, i32>(7i32)); }
            function narrow(failure: Result<bool, i32>.Err): bool { return require(failure); }
        "#,
        |request, module, _, typed| {
            let installed = loader::load_installed(request.clone()).unwrap();
            let source = loader::load(installed.request().clone()).unwrap();
            let unpinned = analyze_typed(&source, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            assert!(unpinned.error_representation().is_none() && unpinned.receipt().is_none());
            let role = typed.result_role().unwrap();
            let representation = role.representation.unwrap();
            let send = |id| {
                let goal = typed.bodies().goal(id).unwrap();
                let GoalJudgment::Requirement {
                    target: RequirementTarget::Predicate(predicate),
                    arguments,
                } = &goal.judgment
                else {
                    panic!("not a transfer-property goal: {goal:?}");
                };
                assert_eq!(predicate.name(), "sendable");
                assert_eq!(goal.state, GoalState::Proved);
                assert!(goal.premise.is_none() && goal.assumptions.is_empty());
                (goal, &arguments[0])
            };
            let primitive = |ty: &Type<'_>, name| {
                assert!(matches!(ty.as_ref(), TypeTerm::Primitive(p) if p.name() == name));
            };
            for call in [
                "require(value)",
                "require(Result",
                "require(Err",
                "require(failure)",
            ] {
                let node = call_node(module, call);
                let result = typed
                    .bodies()
                    .goals()
                    .iter()
                    .find(|goal| goal.site.module == &module.key && goal.site.node == node)
                    .unwrap();
                let (result, ty) = send(&result.id);
                if call == "require(Result" {
                    assert!(
                        matches!(ty.as_ref(), TypeTerm::Variant { declaration, parent }
                        if *declaration == &role.ok.id && matches!(parent.as_ref(), TypeTerm::Nominal { declaration, .. }
                            if *declaration == &role.declaration.id))
                    );
                    let [success] = result.dependencies.as_slice() else {
                        panic!("the exact Ok variant stores only the success payload");
                    };
                    assert_eq!(send(success).0.source.node, role.ok.node);
                    primitive(send(success).1, "bool");
                    continue;
                }
                let error = if call == "require(failure)" {
                    assert!(
                        matches!(ty.as_ref(), TypeTerm::Variant { declaration, .. } if *declaration == &role.err.id)
                    );
                    let [error] = result.dependencies.as_slice() else {
                        panic!("narrowed failure stores only the wrapper")
                    };
                    error
                } else {
                    assert!(matches!(ty.as_ref(), TypeTerm::Nominal { declaration, .. }
                        if *declaration == &role.declaration.id));
                    let [success, error] = result.dependencies.as_slice() else {
                        panic!("expected both payload alternatives of the whole Result");
                    };
                    assert_eq!(send(success).0.source.node, role.ok.node);
                    primitive(send(success).1, "bool");
                    error
                };
                let (wrapper, ty) = send(error);
                assert_eq!(wrapper.source.module, &role.declaration.id.module);
                assert_eq!(wrapper.source.node, role.err.node);
                assert!(
                    matches!(ty.as_ref(), TypeTerm::Nominal { declaration, arguments }
                    if *declaration == &representation.wrapper.id
                        && matches!(arguments.as_slice(), [e] if matches!(e.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32")))
                );
                let [payload] = wrapper.dependencies.as_slice() else {
                    panic!("expected the actual typed primary error payload");
                };
                primitive(send(payload).1, "i32");
            }
        },
    );
}

#[test]
fn installed_result_transfer_does_not_supply_other_properties_or_error_types() {
    use compiler::analysis::generics::{GoalBlocker, GoalJudgment};
    use compiler::analysis::ordinary::RequirementTarget;

    probe_report(
        "scoped_join::installed_result_transfer_does_not_supply_other_properties_or_error_types",
        r#"
            function transmit<T>(value: T): bool where sendable(T) { let _ = value; return true; }
            function share<T>(value: T): bool where shareable(T) { let _ = value; return true; }
            function noLoan<T>(value: T): bool where noBorrow(T) { let _ = value; return true; }
            function other(value: Result<bool, LockGuard<i32>>): bool { return transmit(value); }
            function probe(value: Result<bool, i32>): bool { return share(value) || noLoan(value); }
        "#,
        |_, module, typed| {
            assert_eq!(typed.completion(), TypedCompletion::Incomplete);
            assert!(typed.receipt().is_none());
            for (call, predicate) in [
                ("transmit(", "sendable"),
                ("share(", "shareable"),
                ("noLoan(", "noBorrow"),
            ] {
                let node = call_node(module, call);
                let goal = typed
                    .bodies()
                    .goals()
                    .iter()
                    .find(|goal| {
                        goal.site.module == &module.key
                            && goal.site.node == node
                            && matches!(&goal.judgment, GoalJudgment::Requirement {
                        target: RequirementTarget::Predicate(id), ..
                    } if id.name() == predicate)
                    })
                    .unwrap();
                assert_eq!(
                    goal.state,
                    GoalState::Unresolved(GoalBlocker::Representation)
                );
            }
        },
    );
}

#[test]
fn installed_join_fresh_results_keep_the_written_occurrence() {
    use compiler::analysis::Statistics;
    use compiler::analysis::ownership::{GraphCompletion, GraphObligation, analyze_ownership};
    use compiler::analysis::scalars::data::DataExpression;

    probe_with_typed(
        "scoped_join::installed_join_fresh_results_keep_the_written_occurrence",
        r#"
            import std::routine::join;
            function success(): [Result<bool, i32>, bool] {
                return join([(): Result<bool, i32> => Result.Ok(true), () => false]);
            }
            function failure(flag: bool): [bool, Result<bool, i32>] {
                return join([() => flag, () => Err<bool, i32>(7i32)]);
            }
            function successSecond(): [bool, Result<bool, i32>] {
                return join([() => false, (): Result<bool, i32> => Result.Ok(true)]);
            }
            function failureFirst(): [Result<bool, i32>, bool] {
                let pair = join([() => Err<bool, i32>(7i32), () => false]);
                return pair;
            }
        "#,
        |request, module, receipt, typed| {
            assert_pre_equality_graph_cap(receipt, (282_035, 49_331, 8));
            assert_old_graph_cap(receipt, (286_946, 50_285, 8));
            let graph_cost = Statistics {
                work: 287_308,
                entries: 50_346,
                max_depth: 8,
            };
            let (exact, graph_short) = budget_caps(graph_cost);
            let graph =
                analyze_ownership(receipt, exact).expect_finished("the ownership run finishes");
            crate::limit::assert_stats(&graph, graph_cost, "");
            assert_eq!(graph.completion(), GraphCompletion::Incomplete);
            assert!(
                graph
                    .open_obligations()
                    .contains(&GraphObligation::MaskingAndJoin)
            );
            for (name, prefix, slot, origin, (work, entries)) in [
                (
                    "success",
                    "join([():",
                    0,
                    "Result.Ok(true)",
                    (22_252, 10_127),
                ),
                (
                    "failure",
                    "join([() => flag",
                    1,
                    "Err<bool, i32>(7i32)",
                    (24_616, 12_120),
                ),
                (
                    "successSecond",
                    "join([() => false",
                    1,
                    "Result.Ok(true)",
                    (22_252, 10_127),
                ),
                (
                    "failureFirst",
                    "join([() => Err",
                    0,
                    "Err<bool, i32>(7i32)",
                    (25_701, 13_123),
                ),
            ] {
                let call = call_node(module, prefix);
                let join = receipt.scoped_join(module, call).unwrap().unwrap();
                let site = join.slots[slot].result_origin.unwrap();
                assert_eq!(site.span.bytes(), origin.as_bytes());
                assert_eq!(join.slots[slot].path, [slot]);
                assert_eq!(join.slots[1 - slot].path, [1 - slot]);
                assert!(join.slots[1 - slot].result_origin.is_none());
                assert!(
                    join.slots
                        .iter()
                        .all(|slot| slot.reference_result.is_none())
                );
                let ordinary = typed.bodies().ordinary_call(module, call).unwrap().unwrap();
                let winner = typed
                    .bodies()
                    .goal(ordinary.goal.as_ref().unwrap())
                    .unwrap();
                assert_eq!(
                    winner.selection.as_ref().unwrap().implementation,
                    &join.role.implementation.id
                );
                for (i, slot) in join.slots.iter().enumerate() {
                    assert_eq!(slot.path, [i]);
                    let arrow = slot.arrow();
                    assert_eq!(arrow.site.module, &module.key);
                    let source = &module.syntax.nodes[call];
                    let tuple = source.children[1];
                    assert_eq!(arrow.site.node, module.syntax.nodes[tuple].children[i]);
                    for id in [&slot.callable_once, &slot.send_job, &slot.send_result] {
                        assert!(winner.dependencies.contains(id));
                        let goal = typed.bodies().goal(id).unwrap();
                        assert_eq!(goal.site.module, &module.key);
                        assert_eq!(goal.site.node, call);
                        assert_eq!(goal.source.module, &join.role.implementation.id.module);
                        assert_eq!(goal.state, GoalState::Proved);
                        assert!(goal.premise.is_none() && goal.assumptions.is_empty());
                        if id == &slot.send_job {
                            assert!(std::ptr::eq(goal.arrow_origin.as_deref().unwrap(), arrow));
                        }
                    }
                }
                if name.starts_with("failure") {
                    let facts = typed.bodies().node(module, site.node).unwrap().unwrap();
                    let NodeFactKind::Expression(value) = &facts.kind else {
                        panic!("missing original error expression");
                    };
                    let Some(DataExpression::ErrorConstruction(error)) = &value.data else {
                        panic!("missing closed Err construction");
                    };
                    let role = typed.result_role().unwrap();
                    let start = site.span.start();
                    assert_eq!(
                        error.origin,
                        site.span.snapshot().span(start, start).unwrap()
                    );
                    assert_eq!(error.failure, &role.err.id);
                    assert_eq!(error.wrapper, &role.wrapper.id);
                    assert!(error.retained.is_none());
                }
                let d = &module.declarations[named(module, name)];
                let body_cost = Statistics {
                    work,
                    entries,
                    max_depth: 8,
                };
                let (exact, short) = budget_caps(body_cost);
                let local = lower_body(receipt, module, &d.id, exact)
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                crate::limit::assert_stats(&local, body_cost, "");
                let root = graph
                    .roots()
                    .iter()
                    .find(|r| r.site().module == &module.key && r.site().node == d.node)
                    .unwrap();
                assert_eq!(
                    local.completion(),
                    Completion::Checked,
                    "{name}: {:?}",
                    local
                        .blocked_at()
                        .map(|site| site.span.bytes().escape_ascii().to_string())
                );
                assert_eq!(root.completion(), Completion::Checked);
                assert!(local.findings().is_empty());
                fresh_result::assert_fresh_result_lifecycle(
                    local.mir().unwrap(),
                    typed,
                    join,
                    slot,
                );
                fresh_result::assert_fresh_result_lifecycle(root.mir().unwrap(), typed, join, slot);
                fresh_result::assert_dependencies(root, typed, join, site);
                for cap in short {
                    let limited = lower_body(receipt, module, &d.id, cap).unwrap();
                    crate::limit::assert_body_limit(&limited);
                }
            }
            for cap in graph_short {
                let limited = analyze_ownership(receipt, cap);
                crate::limit::assert_graph_limit(&limited);
            }
            let loaded = loader::load_installed(request.clone()).unwrap();
            captured_keys(&loaded, true);
            let typed_cost = Statistics {
                work: 462_667,
                entries: 59_917,
                max_depth: 12,
            };
            let (exact, short) = budget_caps(typed_cost);
            let checked = crate::limit::measured("analyze_typed", "checked", exact, |limits| {
                analyze_typed(&loaded, limits).expect_finished("the typed run finishes")
            });
            assert!(checked.receipt().is_some());
            crate::limit::assert_stats(&checked, typed_cost, "");
            for cap in short {
                let limited = analyze_typed(&loaded, cap);
                crate::limit::assert_typed_limit(&limited);
            }
        },
    );
}

#[test]
fn installed_join_checks_observation_in_the_result_slot() {
    use compiler::analysis::typed::ResultComponent;

    let source = r#"
        import std::routine::join;
        function probe(flag: bool): bool {
            let pair = join([() => flag, () => Err<bool, i32>(7i32)]);
            return REPLACE;
        }
    "#;
    for (returning, expected) in [
        ("pair[0]", TypedCompletion::SourceRejected),
        ("isOk(&pair[1])", TypedCompletion::Checked),
    ] {
        probe_report(
            "scoped_join::installed_join_checks_observation_in_the_result_slot",
            &source.replace("REPLACE", returning),
            |_, _, typed| {
                assert_eq!(typed.completion(), expected);
                let uses = typed.result_use().unwrap();
                assert!(uses.pending().is_empty());
                if expected == TypedCompletion::SourceRejected {
                    assert!(typed.receipt().is_none());
                    let [discard] = uses.discards() else {
                        panic!("expected the unobserved slot's original Result");
                    };
                    assert_eq!(discard.code(), "R0103");
                    assert_eq!(discard.origin.span.bytes(), b"Err<bool, i32>(7i32)");
                    assert!(discard.component.is_empty());
                    assert_eq!(
                        discard.storage_component,
                        [ResultComponent::TupleElement(1)]
                    );
                } else {
                    assert!(uses.discards().is_empty());
                    assert!(typed.receipt().is_some());
                }
            },
        );
    }
}

#[test]
fn fresh_join_reads_the_actual_captured_flag() {
    for (decl, expected) in [
        ("true", TypedCompletion::Checked),
        ("false", TypedCompletion::SourceRejected),
    ] {
        let source = format!(
            r#"import std::routine::join;
            function probe(): void {{ let flag = {decl};
                let [b,r] = join((([((() => ((flag)))), ((() => ((Err<bool, i32>((7i32))))))])));
                if (b) {{ let _ = r; }} }}"#
        );
        probe_report(
            "scoped_join::fresh_join_reads_the_actual_captured_flag",
            &source,
            |request, _, typed| {
                assert_eq!(typed.completion(), expected, "{decl}");
                assert_eq!(
                    typed.statistics().max_depth,
                    17,
                    "tuple, arrow, body and payload groups"
                );
                let graph = loader::load_installed(request.clone()).unwrap();
                let (exact, shorts) = budget_caps(typed.statistics());
                let replay = analyze_typed(&graph, exact).expect_finished("the typed run finishes");
                assert_eq!(replay.completion(), expected);
                assert_eq!(replay.statistics(), typed.statistics());
                crate::limit::assert_typed_limit(&analyze_typed(&graph, shorts[2]));
                let uses = typed.result_use().unwrap();
                assert!(uses.pending().is_empty());
                if expected == TypedCompletion::Checked {
                    assert!(uses.discards().is_empty());
                } else {
                    let [discard] = uses.discards() else {
                        panic!("missing real discard")
                    };
                    assert_eq!(discard.origin.span.bytes(), b"Err<bool, i32>((7i32))");
                }
            },
        );
    }
}

#[test]
fn fresh_join_preserves_the_relation_to_an_unknown_captured_flag() {
    probe_report(
        "scoped_join::fresh_join_preserves_the_relation_to_an_unknown_captured_flag",
        r#"
        import std::routine::join;
        function probe(flag: bool): void {
            let [b,r] = join([() => flag, () => Err<bool, i32>(7i32)]);
            if (flag) { if (b) { let _ = r; } } else { if (!b) { let _ = r; } }
        }
    "#,
        |_, _, typed| {
            assert_eq!(typed.completion(), TypedCompletion::Checked);
            assert!(typed.result_use().unwrap().discards().is_empty());
        },
    );
}

#[test]
fn fresh_join_captures_the_current_match_source() {
    for (declaration, write, expected) in [
        (
            "function probe(flag: bool): void {",
            "",
            TypedCompletion::Checked,
        ),
        (
            "function probe(): void { let mut flag = true;",
            "flag = false;",
            TypedCompletion::SourceRejected,
        ),
    ] {
        let source = format!(
            r#"import std::routine::join;
            {declaration} match (flag) {{ true => {{ {write}
                let [b,r] = join([() => flag, () => Err<bool,i32>(7i32)]);
                if (b) {{ let _ = r; }}
            }}, false => {{}} }}; }}"#
        );
        probe_report(
            "scoped_join::fresh_join_captures_the_current_match_source",
            &source,
            |_, _, typed| {
                assert_eq!(typed.completion(), expected);
                let uses = typed.result_use().unwrap();
                assert!(uses.pending().is_empty());
                if expected == TypedCompletion::Checked {
                    assert!(uses.discards().is_empty());
                } else {
                    let [discard] = uses.discards() else {
                        panic!("the written flag leaves the fresh Result unobserved")
                    };
                    assert_eq!(discard.origin.span.bytes(), b"Err<bool,i32>(7i32)");
                }
            },
        );
    }
}

#[test]
fn fresh_join_reads_copyable_match_sources() {
    installed(
        "scoped_join::fresh_join_reads_copyable_match_sources",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            let observe =
                "let [b,r] = join([() => flag, () => Err<bool,i32>(7i32)]); if (b) { let _ = r; }";
            let observed_after_write = observe.replace("if (b)", "if (!b)");
            let written = "match (flag) { true => { flag = false; }, false => {} };";
            let correlated = observe.replace(
                "if (b) { let _ = r; }",
                "if (flag) { if (b) { let _ = r; } } else { if (!b) { let _ = r; } }",
            );
            let binder_copy = observe.replace(
                "if (b) { let _ = r; }",
                "if (snapshot && !b && !flag) { let _ = r; }",
            );
            for (name, declaration, statements, exit) in [
        (
            "wildcard",
            "()",
            format!("let flag = true; match (flag) {{ _ => {{ {observe} }} }};"),
            None,
        ),
        (
            "binder",
            "()",
            format!("let flag = true; match (flag) {{ snapshot => {{ {observe} }} }};"),
            None,
        ),
        (
            "after write",
            "()",
            format!("let mut flag = true; {written} {observe}"),
            Some("function body"),
        ),
        (
            "observe after write",
            "()",
            format!("let mut flag = true; {written} {observed_after_write}"),
            None,
        ),
        (
            "refined grouped read",
            "(flag: bool)",
            format!("match (((flag))) {{ true => {{ {observe} }}, false => {{}} }};"),
            None,
        ),
        (
            "unknown binder and source agree before writes",
            "(flag: bool)",
            format!(
                "match (flag) {{ snapshot => {{ {} }} }};",
                correlated.replace("if (flag)", "if (snapshot)")
            ),
            None,
        ),
        (
            "unknown wildcard and captured source agree",
            "(flag: bool)",
            format!("match (flag) {{ _ => {{ {correlated} }} }};"),
            None,
        ),
        (
            "literal refines direct reads",
            "(flag: bool)",
            "match (flag) { true => { let r = Err<bool,i32>(7i32); if (flag) { let _ = r; } }, false => {} };".to_owned(),
            None,
        ),
        (
            "write changes direct reads after the match",
            "()",
            format!("let mut flag = true; {written} let r = Err<bool,i32>(7i32); if (flag) {{ let _ = r; }}"),
            Some("function body"),
        ),
        (
            "binder is a copy, including for direct reads",
            "()",
            format!(
                "let mut flag = true; match (flag) {{ snapshot => {{ flag = false; {binder_copy} }} }};"
            ),
            None,
        ),
        (
            "after nearest break",
            "()",
            format!(
                "let mut flag = true; while (true) {{ while (flag) {{ match (flag) {{ true => {{ flag = false; break; }}, false => {{}} }}; }} {observe} break; }}"
            ),
            Some("break;"),
        ),
        (
            "after nearest continue",
            "()",
            format!(
                "let mut flag = true; while (true) {{ while (flag) {{ match (flag) {{ true => {{ flag = false; continue; }}, false => {{}} }}; }} {observed_after_write} break; }}"
            ),
            None,
        ),
        (
            "failed guard retains the snapshot, not the source refinement",
            "()",
            format!(
                "let mut flag = true; match (flag) {{ snapshot if reset(&mut flag) && false => {{}}, true => {{ {observe} }}, false => {{}} }};"
            ),
            Some("matching arm"),
        ),
    ] {
        let body = format!("{{ {statements} }}");
        let guard_write = exit == Some("matching arm");
        let helper = if guard_write {
            "function reset(target: &mut bool): bool { *target = false; return false; }"
        } else {
            ""
        };
        let source = format!(
            "{BASE}\nimport std::routine::join; {helper} function probe{declaration}: void {body}"
        );
        fs::write(&request.entry, source).unwrap();
        for test_mode in [false, true] {
                let graph = loader::load_installed(InstalledRequest {
                    test_mode,
                    ..request.clone()
                }).unwrap();
                let module = app(&graph);
                let typed = analyze_typed(&graph, AnalysisLimits::default()).expect_finished("the typed run finishes");
                let arm_body = format!("{{ {observe} }}");
                let check = |report: &TypedReport<'_>| {
                    let uses = report.result_use().unwrap();
                    if guard_write {
                        let [store] = uses.pending() else {
                            panic!("{name}: expected only the unknown callee storage");
                        };
                        assert_eq!(store.blocker, ResultUseBlocker::Storage);
                        assert_eq!(store.site.span.bytes(), b"*target = false;");
                    } else {
                        assert!(uses.pending().is_empty(), "{name}");
                    }
                    if let Some(exit) = exit {
                        assert_eq!(
                            report.completion(),
                            if guard_write {
                                TypedCompletion::Incomplete
                            } else {
                                TypedCompletion::SourceRejected
                            },
                            "{name}"
                        );
                        assert!(report.receipt().is_none());
                        let [discard] = uses.discards() else {
                            panic!("{name}: expected the original unobserved Result");
                        };
                        assert_eq!(discard.code(), "R0103");
                        assert_eq!(discard.origin.span.bytes(), b"Err<bool,i32>(7i32)");
                        let exit = match exit {
                            "function body" => &body,
                            "matching arm" => &arm_body,
                            jump => jump,
                        };
                        assert_eq!(discard.discard.span.bytes(), exit.as_bytes());
                        let text = std::str::from_utf8(module.snapshot.bytes()).unwrap();
                        assert_eq!(discard.discard.span.start(), text.rfind(exit).unwrap());
                    } else {
                        assert_eq!(report.completion(), TypedCompletion::Checked, "{name}");
                        assert!(uses.discards().is_empty(), "{name}");
                        assert!(report.receipt().is_some(), "{name}");
                    }
                };
                check(&typed);
                if let Some(receipt) = typed.receipt()
                    && statements.contains("join([")
                {
                    assert!(
                        receipt
                            .scoped_join(module, call_node(module, "join(["))
                            .unwrap()
                            .is_some()
                    );
                }
                let (exact, short) = budget_caps(typed.statistics());
                let replay = analyze_typed(&graph, exact).expect_finished("the typed run finishes");
                assert_eq!(replay.statistics(), typed.statistics(), "{name}");
                check(&replay);
                for cap in short {
                    let limited = analyze_typed(&graph, cap);
                    crate::limit::assert_typed_limit(&limited);
                }
        }
    }
        },
    );
}

#[test]
fn an_unproved_join_does_not_invent_a_discard() {
    use compiler::analysis::Statistics;

    probe_report(
        "scoped_join::an_unproved_join_does_not_invent_a_discard",
        r#"
        import std::routine::join;
        function probe(): void { Err<bool, i32>(1i32); join([() => Err<bool, i32>(7i32), () => !false]); }
    "#,
        |request, module, _| {
            let loaded = loader::load_installed(request.clone()).unwrap();
            captured_keys(&loaded, true);
            let cost = Statistics {
                work: 443_701,
                entries: 56_774,
                max_depth: 12,
            };
            let (exact, short) = budget_caps(cost);
            let typed = crate::limit::measured("analyze_typed", "typed", exact, |l| {
                analyze_typed(&loaded, l).expect_finished("the typed run finishes")
            });
            crate::limit::assert_stats(&typed, cost, "");
            assert_eq!(typed.completion(), TypedCompletion::Incomplete);
            assert!(typed.receipt().is_none());
            let uses = typed.result_use().unwrap();
            let [pending] = uses.pending() else {
                panic!("unsupported Bool sibling")
            };
            assert_eq!(pending.blocker, ResultUseBlocker::CallBoundary);
            assert_eq!(pending.site.node, call_node(module, "join(["));
            for cap in short {
                let limited = analyze_typed(&loaded, cap);
                crate::limit::assert_typed_limit(&limited);
            }
            let origins = uses
                .discards()
                .iter()
                .map(|d| d.origin.span.bytes())
                .collect::<Vec<_>>();
            assert_eq!(origins, [b"Err<bool, i32>(1i32)".as_slice()]);
        },
    );
}

#[test]
fn installed_join_requires_a_real_fresh_canonical_result() {
    const JOIN: &str = "import std::routine::join;";
    for (source, blocked) in [
        (
            "function probe(): void { join([(): Result<bool, i32> => Result.Ok(true), () => !false]); }",
            true,
        ),
        (
            "function probe(input: Result<bool, i32>): [Result<bool, i32>, bool] { return join([() => input, () => false]); }",
            true,
        ),
        (
            "function control(inner: Err<i32>): Result<bool, i32> { return Err<bool, i32, i32>(7i32, inner); }
             function probe(inner: Err<i32>): [Result<bool, i32>, bool] { return join([() => Err<bool, i32, i32>(7i32, inner), () => false]); }",
            true,
        ),
        (
            "function probe(job: () => Result<bool, i32>): [Result<bool, i32>, bool] { return join([job, () => false]); }",
            false,
        ),
        (
            "enum Fake<T,E> { Ok(T), Err(E) } function probe(): [Fake<bool,i32>, bool] { return join([(): Fake<bool,i32> => Fake.Ok(true), () => false]); }",
            true,
        ),
    ] {
        probe_report(
            "scoped_join::installed_join_requires_a_real_fresh_canonical_result",
            &format!("{JOIN}\n{source}"),
            |_, _, typed| {
                assert_eq!(typed.completion(), TypedCompletion::Incomplete);
                assert!(typed.receipt().is_none());
                let uses = typed.result_use().unwrap();
                assert_eq!(
                    uses.pending().iter().any(|pending| {
                        pending.blocker == ResultUseBlocker::CallBoundary
                            && pending.site.span.bytes().starts_with(b"join([")
                    }),
                    blocked
                );
                assert!(
                    !uses
                        .discards()
                        .iter()
                        .any(|d| d.origin.span.bytes() == b"Result.Ok(true)")
                );
            },
        );
    }
}

#[test]
fn installed_join_keeps_unproved_capture_and_result_shapes_incomplete() {
    installed(
        "scoped_join::installed_join_keeps_unproved_capture_and_result_shapes_incomplete",
        |request| {
            fs::write(request.entry.with_file_name("checks.rill"), CHECKS).unwrap();
            for source in [
                "import std::routine::join; function erased(numbers: List<i32>, work: () => i32): [i32, i32] { return join([() => (&numbers)[0u64], work]); }",
                "import std::routine::join; function erased(input: &i32, work: () => &i32): [&i32, &i32] { return join([() => input, work]); }",
                "import std::routine::join; function alias(numbers: List<i32>, other: &mut List<i32>): [i32, i32] { return join([() => (&numbers)[0u64], () => other[1u64]]); }",
                "import std::routine::join; function write(numbers: List<i32>, input: List<i32>): [i32, i32] { let mut other = input; return join([() => (&numbers)[0u64], () => { (&mut other)[1u64] = 1i32; return 1i32; }]); }",
                "import std::routine::join; function resultJobs(): void { let _ = join([() => Result.Ok(true), () => false]); }",
                "import std::routine::join; function mixed(numbers: List<i32>): [i32, bool] { return join([() => (&numbers)[0u64], () => true]); }",
                "import std::routine::join; function mixed(numbers: List<i32>): [i32, bool] { return join([() => (&numbers)[0u64], () => (&numbers)[1u64] != 29i32]); }",
                "import std::routine::join; function booleans(numbers: List<i32>): [bool, bool] { return join([() => (&numbers)[0u64] == 13i32, () => (&numbers)[1u64] == 29i32]); }",
            ] {
                fs::write(&request.entry, format!("{BASE}\n{source}")).unwrap();
                for test_mode in [false, true] {
                    let graph = loader::load_installed(InstalledRequest {
                        test_mode,
                        ..request.clone()
                    })
                    .unwrap();
                    let typed = analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes");
                    assert_eq!(typed.completion(), TypedCompletion::Incomplete);
                    assert!(typed.receipt().is_none());
                }
            }
        },
    );
}

#[test]
fn reference_pair_reserves_before_it_builds_each_slot() {
    probe_report(
        "scoped_join::reference_pair_reserves_before_it_builds_each_slot",
        r#"
        import std::routine::join;
        function joined(input: &i32, other: &i32): [&i32,&i32] { return join([() => input, () => other]); }
    "#,
        |request, _, _| {
            let graph = loader::load_installed(request.clone()).unwrap();
            let pinned = compiler::analysis::Statistics {
                work: 446_866,
                entries: 57_606,
                max_depth: 12,
            };
            let (exact, short) = budget_caps(pinned);
            let typed = crate::limit::measured("analyze_typed", "typed", exact, |l| {
                analyze_typed(&graph, l).expect_finished("the typed run finishes")
            });
            assert_eq!(typed.completion(), TypedCompletion::Checked);
            crate::limit::assert_stats(&typed, pinned, "");
            let module = app(&graph);
            let call = call_node(module, "join([");
            assert!(
                typed
                    .receipt()
                    .unwrap()
                    .scoped_join(module, call)
                    .unwrap()
                    .is_some()
            );
            for cap in short {
                let limited = analyze_typed(&graph, cap);
                crate::limit::assert_typed_limit(&limited);
            }
            for (max_entries, stopped) in [
                (52407, (360143, 52407, 12)),
                (52405, (360139, 52404, 12)),
                (52402, (360134, 52402, 12)),
            ] {
                let limited = analyze_typed(
                    &graph,
                    AnalysisLimits {
                        max_entries,
                        ..exact
                    },
                );
                crate::limit::assert_typed_limit(&limited);
                crate::limit::assert_stats(
                    &limited,
                    compiler::analysis::Statistics {
                        work: stopped.0,
                        entries: stopped.1,
                        max_depth: stopped.2,
                    },
                    format!("entries cap {max_entries}"),
                );
            }
        },
    );
}

#[test]
fn an_unacknowledged_result_pair_from_a_non_join_source_is_rejected_at_its_discard_site() {
    typed_each(
        "scoped_join::an_unacknowledged_result_pair_from_a_non_join_source_is_rejected_at_its_discard_site",
        &[
            (
                "pair: [Result<bool, i32>, bool]",
                "function f(pair: [Result<bool, i32>, bool]): void { let kept = pair; }",
            ),
            (
                "make()",
                "function make(): [Result<bool, i32>, bool] { return [Result.Ok(true), false]; }\nfunction f(): void { let pair = make(); }",
            ),
        ],
        |site, typed| {
            assert_eq!(typed.completion(), TypedCompletion::SourceRejected);
            assert!(typed.receipt().is_none() && typed.bodies().findings().is_empty());
            let uses = typed.result_use().unwrap();
            let [discard] = uses.discards() else {
                panic!("{site}: expected one unacknowledged Result")
            };
            assert_eq!(discard.code(), "R0103");
            let outcome = result_use_outcome(typed);
            assert_eq!(
                outcome.discards,
                [(
                    site.to_string(),
                    compiler::analysis::typed::ResultDiscardKind::ScopeExit
                )]
            );
            assert!(outcome.pending.is_empty(), "{site}: {:?}", outcome.pending);
        },
    );
}

#[test]
fn an_unchecked_result_pair_gets_no_pair_layout_in_ownership() {
    let make = "function make(): [Result<bool, i32>, bool] { return [Result.Ok(true), false]; }\n";
    let cases = [
        (
            "pair: [Result<bool, i32>, bool]",
            "function f(pair: [Result<bool, i32>, bool]): void { let [r, b] = pair; let _ = r; }".to_string(),
        ),
        (
            "pair: [Result<bool, i32>, bool]",
            "function f(pair: [Result<bool, i32>, bool]): void { let kept = pair; let [r, b] = kept; let _ = r; }".to_string(),
        ),
        (
            "pair",
            format!("{make}function f(): void {{ let pair = make(); let [r, b] = pair; let _ = r; }}"),
        ),
        (
            "pair: [Result<bool, i32>, bool]",
            "function f(pair: [Result<bool, i32>, bool]): void { let kept = pair; let _ = kept[0]; }".to_string(),
        ),
    ];
    for (blocked, source) in &cases {
        probe_report(
            "scoped_join::an_unchecked_result_pair_gets_no_pair_layout_in_ownership",
            source,
            |_, module, typed| {
                assert_eq!(typed.completion(), TypedCompletion::Checked, "{source}");
                let outcome = result_use_outcome(typed);
                assert!(
                    outcome.discards.is_empty(),
                    "{source}: {:?}",
                    outcome.discards
                );
                assert!(
                    outcome.pending.is_empty(),
                    "{source}: {:?}",
                    outcome.pending
                );
                let receipt = typed.receipt().expect("an acknowledged pair checks");
                let id = &module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some("f"))
                    .unwrap()
                    .id;
                let target = lower_body(&receipt, module, id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                assert_eq!(target.completion(), Completion::Incomplete, "{source}");
                assert!(target.mir().is_none(), "{source}");
                assert_eq!(
                    target.blocked_at().unwrap().span.bytes(),
                    blocked.as_bytes(),
                    "{source}"
                );
            },
        );
    }
}

#[test]
fn a_write_after_the_join_ends_the_relation_between_the_captured_flag_and_its_slot() {
    let source = |write: &str| {
        format!(
            "import std::routine::join;
            function probe(param: bool): void {{
                let mut flag = param;
                let [b, r] = join([() => flag, () => Err<bool, i32>(7i32)]);
                {write}
                if (flag) {{ if (b) {{ let _ = r; }} }} else {{ if (!b) {{ let _ = r; }} }}
            }}"
        )
    };
    let cases = [("kept", source("")), ("written", source("flag = !flag;"))];
    let cases: Vec<_> = cases.iter().map(|(n, s)| (*n, s.as_str())).collect();
    typed_each(
        "scoped_join::a_write_after_the_join_ends_the_relation_between_the_captured_flag_and_its_slot",
        &cases,
        |name, typed| {
            let outcome = result_use_outcome(typed);
            assert!(outcome.pending.is_empty(), "{name}: {:?}", outcome.pending);
            if name == "kept" {
                assert_eq!(outcome.completion, TypedCompletion::Checked);
                assert!(outcome.discards.is_empty(), "{:?}", outcome.discards);
            } else {
                assert_eq!(outcome.completion, TypedCompletion::SourceRejected);
                assert_eq!(
                    outcome.discards,
                    [(
                        "Err<bool, i32>(7i32)".into(),
                        compiler::analysis::typed::ResultDiscardKind::ScopeExit
                    )]
                );
            }
        },
    );
}
