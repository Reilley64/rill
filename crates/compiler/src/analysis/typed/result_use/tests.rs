use super::*;
use crate::analysis::{
    AnalysisLimits,
    ordinary::analyze_typed_inventory,
    scalars::generics::{IntegratedInputs, analyze_integrated_bodies},
};
use crate::loader::{self, Limits, Prelude, Request, Selector};
use std::fs;

fn load_test_graph(tag: &str, source: &str) -> loader::Graph {
    let root = std::env::temp_dir().join(format!("rill-result-use-{tag}-{}", std::process::id()));
    let app = root.join("app");
    let standard = root.join("std");
    fs::create_dir_all(&app).unwrap();
    fs::create_dir_all(&standard).unwrap();
    let entry = app.join("main.rill");
    fs::write(&entry, source).unwrap();
    fs::write(
        standard.join("core.rill"),
        "export function copy<T>(value: &T): T; export function dispose<T>(value: T): void;",
    )
    .unwrap();
    let select = |name: &str| Selector {
        module: "core.rill".into(),
        name: name.into(),
    };
    let loaded = loader::load(Request {
        entry,
        standard_root: standard,
        prelude: Prelude {
            copy: select("copy"),
            dispose: select("dispose"),
        },
        target: env!("RILL_ANALYSIS_TARGET").into(),
        options: Default::default(),
        test_mode: false,
        limits: Limits::default(),
    });
    fs::remove_dir_all(root).unwrap();
    loaded.unwrap()
}

#[test]
fn typed_sources_preserve_origins_across_rename_projection_replacement_and_paths() {
    let graph = load_test_graph("flow", "
        enum Watched { Good(bool), Bad(bool) }
        function renamed(input: Watched): void { let renamed = input; }
        function projected(left: Watched, right: Watched): Watched {
            let pair: [Watched, Watched] = [left, right];
            return pair[0];
        }
        function replaced(old: Watched, new: Watched): void {
            let mut local = old;
            local = new;
            let _ = local;
        }
        function branching(used: bool, later: Watched): void {
            if (used) { let _ = later; }
        }
        function borrowed(owned: Watched): void { let temporary = &owned; }
        function observed(outcome: Watched): void { match (outcome) { Watched.Good(_) => {}, Watched.Bad(_) => {} }; }
        function checkedBoundary(argument: Watched): void { let _ = argument; }
        function forwarding(outcome: Watched): void { checkedBoundary(outcome); }
        function generated(): Watched { return Watched.Good(true); }
        function discardCall(): void { generated(); }
        function loopBreak(run: bool): void { while (run) { let held = generated(); break; } }
        function loopContinue(run: bool): void { while (run) { let held = generated(); continue; } }
        function diverges(infinite: Watched): never { while (true) {} }
    ");
    let limits = AnalysisLimits::default();
    let inventory = analyze_typed_inventory(&graph, limits);
    let budget = Budget {
        limits,
        statistics: inventory.statistics(),
    };
    let bodies = analyze_integrated_bodies(&inventory, budget, IntegratedInputs::default());
    assert!(bodies.findings().is_empty(), "{:?}", bodies.findings());
    let mut budget = Budget {
        limits,
        statistics: bodies.statistics(),
    };
    let watched = graph
        .modules()
        .iter()
        .flat_map(|m| &m.declarations)
        .find(|d| d.name.as_deref() == Some("Watched"))
        .unwrap();
    let variant = |name| {
        &graph
            .modules()
            .iter()
            .flat_map(|m| &m.declarations)
            .find(|d| d.id.kind == DeclarationKind::Variant && d.name.as_deref() == Some(name))
            .unwrap()
            .id
    };
    let mut report = ResultUseReport::default();
    check(
        &inventory,
        &bodies,
        Inputs {
            result: Some(Container {
                declaration: &watched.id,
                success: variant("Good"),
                failure: variant("Bad"),
            }),
            option: None,
            owned_bytes: None,
            collections: Default::default(),
            native: &Default::default(),
            outcome_observer: None,
            routine: None,
        },
        &mut budget,
        &mut report,
    )
    .unwrap();
    assert!(report.pending().is_empty(), "{:?}", report.pending());
    let mut origins: Vec<_> = report
        .discards()
        .iter()
        .map(|finding| {
            assert_eq!(finding.code(), "R0103");
            let module = graph
                .modules()
                .iter()
                .find(|module| &module.key == finding.origin.module)
                .unwrap();
            module
                .declarations
                .iter()
                .find(|d| d.node == finding.origin.node)
                .and_then(|d| d.name.as_deref())
                .unwrap_or_else(|| std::str::from_utf8(finding.origin.span.bytes()).unwrap())
        })
        .collect();
    origins.sort_unstable();
    assert_eq!(
        origins,
        [
            "generated()",
            "generated()",
            "generated()",
            "input",
            "later",
            "old",
            "owned",
            "right"
        ]
    );
    for site in [b"break;".as_slice(), b"continue;".as_slice()] {
        let witness = report
            .discards()
            .iter()
            .find(|w| w.discard.span.bytes() == site)
            .unwrap();
        assert_eq!(witness.kind, ResultDiscardKind::ScopeExit);
        assert!(witness.storage.is_some());
    }
    let replacement = report
        .discards()
        .iter()
        .find(|witness| witness.kind == ResultDiscardKind::Replacement)
        .unwrap();
    assert_eq!(replacement.discard.span.bytes(), b"local = new;");
}

#[test]
fn result_use_depth_reaches_the_root_of_both_explicit_dereferences() {
    let run = |statement: &str, max_depth| {
        let graph = load_test_graph(
            "nested-depth",
            &format!(
                "enum Watched {{ Good(bool), Bad(bool) }}\nfunction keep(slot: &mut &mut &bool, input: &bool): void {{ {statement} }}"
            ),
        );
        let limits = AnalysisLimits::default();
        let inventory = analyze_typed_inventory(&graph, limits);
        let bodies = analyze_integrated_bodies(
            &inventory,
            Budget {
                limits,
                statistics: inventory.statistics(),
            },
            IntegratedInputs::default(),
        );
        assert!(bodies.findings().is_empty());
        let id = |name| {
            &graph
                .modules()
                .iter()
                .flat_map(|module| &module.declarations)
                .find(|d| d.name.as_deref() == Some(name))
                .unwrap()
                .id
        };
        let mut budget = Budget {
            limits: AnalysisLimits {
                max_depth,
                ..limits
            },
            statistics: Default::default(),
        };
        let mut report = ResultUseReport::default();
        let checked = check(
            &inventory,
            &bodies,
            Inputs {
                result: Some(Container {
                    declaration: id("Watched"),
                    success: id("Good"),
                    failure: id("Bad"),
                }),
                option: None,
                owned_bytes: None,
                collections: Default::default(),
                native: &Default::default(),
                outcome_observer: None,
                routine: None,
            },
            &mut budget,
            &mut report,
        );
        if checked.is_ok() {
            assert!(report.pending().is_empty() && report.discards().is_empty());
        }
        (checked, budget.statistics.max_depth)
    };
    let store = "**slot = input;";
    let (checked, depth) = run(store, AnalysisLimits::default().max_depth);
    assert!(checked.is_ok());
    assert!(run(store, depth).0.is_ok());
    assert!(run(store, depth - 1).0.is_err());
    assert!(
        run("", depth - 1).0.is_ok(),
        "same parameter types without the destination walk fit"
    );
}

#[test]
fn the_node_table_memo_follows_the_module_address_between_uses() {
    let graph = load_test_graph("nodes-memo", "function main(): void {}");
    let modules = graph.modules();
    assert!(modules.len() >= 2);
    let facts: Vec<NodeFacts> = modules
        .iter()
        .map(|module| NodeFacts {
            site: Site {
                module: &module.key,
                node: module.syntax.root,
                span: &module.syntax.nodes[module.syntax.root].span,
            },
            kind: NodeFactKind::Statement,
            flow: Default::default(),
            callable: None,
        })
        .collect();
    let search = |module: &Module| {
        let mut budget = Budget {
            limits: AnalysisLimits::default(),
            statistics: Default::default(),
        };
        keyed::module_position(modules, &module.key, &mut budget).unwrap();
        budget.statistics.work
    };
    let run = |order: &[usize], clone: Option<&ModuleKey>| {
        let mut budget = Budget {
            limits: AnalysisLimits::default(),
            statistics: Default::default(),
        };
        let mut nodes = Nodes::new(modules, &mut budget).unwrap();
        let before = budget.statistics.work;
        for &index in order {
            let module = clone.unwrap_or(&modules[index].key);
            let fact = &facts[index];
            nodes
                .insert(module, fact.site.node, (index, fact), &mut budget)
                .unwrap();
        }
        let mut probe = Budget {
            limits: AnalysisLimits::default(),
            statistics: Default::default(),
        };
        for (index, module) in modules.iter().enumerate() {
            let table = nodes.table(&module.key, &mut probe).unwrap().unwrap();
            let expected = if clone.is_some() {
                index == order[0]
            } else {
                order.contains(&index)
            };
            assert_eq!(table.len(), usize::from(expected));
        }
        budget.statistics.work - before
    };
    assert_eq!(
        run(&[0, 0, 0], None),
        search(&modules[0]),
        "one module run pays one search"
    );
    assert_eq!(
        run(&[0, 1, 0, 1], None),
        2 * search(&modules[0]) + 2 * search(&modules[1]),
        "a change of module address pays a search again"
    );
    let equal_key = modules[0].key.clone();
    assert!(!std::ptr::eq(&equal_key, &modules[0].key));
    let spent = run(&[0], Some(&equal_key));
    assert_eq!(spent, search(&modules[0]));
    assert_eq!(
        run(&[0, 0], Some(&equal_key)),
        search(&modules[0]),
        "an equal key at one address is one run"
    );
}

#[test]
fn a_different_settled_winner_gets_no_scoped_behavior_and_no_winner_still_needs_evidence() {
    use crate::analysis::typed::RoutineRole;
    let graph = load_test_graph(
        "scoped-evidence",
        "function family(): void {} function implementation(): void {} function other(): void {}",
    );
    let declaration = |name| {
        graph
            .modules()
            .iter()
            .flat_map(|module| &module.declarations)
            .find(|d| d.name.as_deref() == Some(name))
            .unwrap()
    };
    let (family, implementation, other) = (
        declaration("family"),
        declaration("implementation"),
        declaration("other"),
    );
    let role = RoutineRole {
        family,
        implementation,
        bridge: other,
    };
    assert!(role.needs_scoped_evidence(&family.id, None));
    assert!(role.needs_scoped_evidence(&family.id, Some(&implementation.id)));
    assert!(!role.needs_scoped_evidence(&family.id, Some(&other.id)));
    assert!(!role.needs_scoped_evidence(&other.id, None));
}

fn invocation<'g>(
    bodies: &GenericReport<'g>,
    index: usize,
) -> Arc<crate::analysis::scalars::generics::callables::InvocationFacts<'g>> {
    bodies.typed_nodes()[index]
        .callable
        .as_ref()
        .and_then(|callable| callable.invocation.clone())
        .unwrap()
}

#[test]
fn a_consumed_receiver_with_a_shared_invocation_is_pending_not_a_panic() {
    let graph = load_test_graph(
        "shared-invocation",
        "function call(job: () => bool): bool { return job(); }",
    );
    let limits = AnalysisLimits::default();
    let inventory = analyze_typed_inventory(&graph, limits);
    let budget = Budget {
        limits,
        statistics: inventory.statistics(),
    };
    let mut bodies = analyze_integrated_bodies(&inventory, budget, IntegratedInputs::default());
    let index = bodies
        .typed_nodes()
        .iter()
        .position(|node| {
            node.callable
                .as_ref()
                .is_some_and(|callable| callable.invocation.is_some())
        })
        .unwrap();
    let mut report = ResultUseReport::default();
    report.consumed_receivers.insert(index);
    let held = invocation(&bodies, index);
    report.attach_consumed_receivers(&mut bodies);
    assert!(!held.consumed_receiver);
    assert!(matches!(
        report.pending(),
        [PendingResultUse {
            blocker: ResultUseBlocker::TypedInput,
            ..
        }]
    ));
    drop(held);
    report.pending.clear();
    report.consumed_receivers.insert(index);
    report.attach_consumed_receivers(&mut bodies);
    assert!(report.pending().is_empty());
    assert!(invocation(&bodies, index).consumed_receiver);
}

fn unmetered() -> Budget {
    Budget {
        limits: AnalysisLimits::default(),
        statistics: Default::default(),
    }
}

fn tuple_element<'g>(
    state: &mut Residence<'g>,
    index: usize,
    budget: &mut Budget,
) -> storage::BooleanCopy {
    state
        .new_boolean_copy(
            Root::Temporary(1),
            &[ResultComponent::TupleElement(index)],
            budget,
        )
        .unwrap()
}

#[test]
fn boolean_copies_normalize_by_location_not_by_allocation_order() {
    let mut budget = unmetered();
    let mut forward = Residence::default();
    tuple_element(&mut forward, 0, &mut budget);
    tuple_element(&mut forward, 1, &mut budget);
    let mut reverse = Residence::default();
    tuple_element(&mut reverse, 1, &mut budget);
    tuple_element(&mut reverse, 0, &mut budget);
    forward.normalize(&mut budget).unwrap();
    reverse.normalize(&mut budget).unwrap();
    assert!(forward.same_as(&reverse, &mut budget).unwrap());
    assert!(reverse.same_as(&forward, &mut budget).unwrap());
}

#[test]
fn residences_compare_the_whole_boolean_partition() {
    let mut budget = unmetered();
    let shared = |budget: &mut Budget| {
        let mut state = Residence::default();
        let copy = tuple_element(&mut state, 0, budget);
        state
            .store(
                Root::Temporary(1),
                &[ResultComponent::TupleElement(1)],
                Content::BooleanCopy(copy),
                budget,
            )
            .unwrap();
        state.normalize(budget).unwrap();
        state
    };
    let distinct = |budget: &mut Budget| {
        let mut state = Residence::default();
        tuple_element(&mut state, 0, budget);
        tuple_element(&mut state, 1, budget);
        state.normalize(budget).unwrap();
        state
    };
    let (left, right) = (shared(&mut budget), shared(&mut budget));
    assert!(left.same_as(&right, &mut budget).unwrap());
    let (one, two) = (distinct(&mut budget), distinct(&mut budget));
    assert!(one.same_as(&two, &mut budget).unwrap());
    assert!(!left.same_as(&one, &mut budget).unwrap());
    assert!(!one.same_as(&left, &mut budget).unwrap());
}

#[test]
fn join_boolean_joins_only_complementary_truth_at_the_matched_source() {
    let source: Address<'_> = (Root::Temporary(1), vec![]);
    let truth = |positive: bool| Content::Test(Arc::new(Constructor::Boolean(true)), positive);
    let result = |origin| {
        Content::Result(Occurrence {
            origin,
            component: Arc::from([]),
        })
    };
    let residence = |facts: Vec<(usize, Content<'static>)>| {
        let mut budget = unmetered();
        let mut state = Residence::default();
        for (root, content) in facts {
            state
                .store(Root::Temporary(root), &[], content, &mut budget)
                .unwrap();
        }
        state
    };
    let join = |left: Vec<(usize, Content<'static>)>, right: Vec<(usize, Content<'static>)>| {
        let mut left = residence(left);
        let right = residence(right);
        let mut budget = unmetered();
        let joined = left.join_boolean(&right, &source, &mut budget).unwrap();
        (joined, left)
    };
    let (joined, state) = join(
        vec![(1, truth(true)), (2, result(5))],
        vec![(1, truth(false)), (2, result(5))],
    );
    assert!(joined);
    assert!(
        state
            .same_as(&residence(vec![(2, result(5))]), &mut unmetered())
            .unwrap(),
        "the complementary tests are dropped and the rest stays"
    );
    assert!(join(vec![(2, result(5))], vec![(2, result(5))]).0);
    assert!(
        !join(
            vec![(1, truth(true)), (2, result(5))],
            vec![(1, truth(false)), (2, result(6))]
        )
        .0,
        "another differing fact"
    );
    assert!(
        !join(
            vec![(1, truth(true)), (2, result(5))],
            vec![(2, result(5)), (1, truth(false))]
        )
        .0,
        "a different order"
    );
    assert!(
        !join(
            vec![(2, truth(true)), (3, result(5))],
            vec![(2, truth(false)), (3, result(5))]
        )
        .0,
        "complementary truth away from the source"
    );
    assert!(
        !join(
            vec![(1, truth(true)), (2, truth(true))],
            vec![(1, truth(false)), (2, truth(false))]
        )
        .0,
        "a second differing location"
    );
}

#[test]
fn a_boolean_copy_transfer_replaces_only_a_displaced_boolean_hint() {
    let (from, to) = (Root::Temporary(1), Root::Temporary(2));
    let hint = || Content::Test(Arc::new(Constructor::Boolean(true)), true);
    let debt = || {
        Content::Result(Occurrence {
            origin: 9,
            component: Arc::from([]),
        })
    };
    let residence = |destination: Option<Content<'static>>,
                     source_extra: Option<Content<'static>>| {
        let mut budget = unmetered();
        let mut state = Residence::default();
        state.new_boolean_copy(from, &[], &mut budget).unwrap();
        if let Some(content) = destination {
            state.store(to, &[], content, &mut budget).unwrap();
        }
        if let Some(content) = source_extra {
            state
                .store(
                    from,
                    &[ResultComponent::TupleElement(0)],
                    content,
                    &mut budget,
                )
                .unwrap();
        }
        state
    };
    let mut budget = unmetered();
    let mut replaced = residence(Some(hint()), None);
    assert!(
        replaced
            .transfer_boolean_copy(from, to, true, &mut budget)
            .unwrap()
    );
    assert!(
        replaced
            .boolean_copy_at(to, &[], &mut budget)
            .unwrap()
            .is_some()
    );
    assert!(
        replaced
            .boolean_copy_at(from, &[], &mut budget)
            .unwrap()
            .is_none()
    );
    assert!(
        replaced
            .test(to, &[], &Constructor::Boolean(true), &mut budget)
            .unwrap()
            .is_none(),
        "the displaced hint is dropped"
    );
    let mut kept = residence(Some(hint()), None);
    assert!(
        kept.transfer_boolean_copy(from, to, false, &mut budget)
            .unwrap()
    );
    assert!(
        kept.test(to, &[], &Constructor::Boolean(true), &mut budget)
            .unwrap()
            .is_some(),
        "without a replacement the destination keeps its hint"
    );
    for (name, destination, source_extra) in [
        ("debt at the destination", Some(debt()), None),
        (
            "alias at the destination",
            Some(Content::Alias((from, vec![]))),
            None,
        ),
        ("other evidence at the source", None, Some(debt())),
    ] {
        let mut mixed = residence(destination, source_extra);
        let before = mixed.clone();
        let moved = mixed
            .transfer_boolean_copy(from, to, true, &mut budget)
            .unwrap();
        assert!(!moved, "{name}");
        assert_eq!(mixed, before, "{name}: the state is untouched");
    }
}

#[test]
fn distinct_charges_a_comparison_by_the_size_it_compares_and_stops_at_the_first_difference() {
    fn state(depth: usize, locations: usize, differ_at: Option<usize>) -> Residence<'static> {
        let mut budget = unmetered();
        let mut state = Residence::default();
        for index in 0..locations {
            let content = if differ_at == Some(index) {
                Content::Unclassified(7)
            } else {
                Content::NoValue
            };
            state
                .store(
                    Root::Temporary(index),
                    &vec![ResultComponent::TupleElement(0); depth],
                    content,
                    &mut budget,
                )
                .unwrap();
        }
        state
    }
    fn run(states: Vec<Residence>) -> usize {
        let mut budget = unmetered();
        control::distinct(states, &mut budget).unwrap().len()
    }

    let small = vec![state(1, 2, None), state(1, 2, None)];
    let wide = vec![state(8, 2, None), state(8, 2, None)];
    assert_eq!(run(small), 1, "equal states collapse to one");
    assert_eq!(run(wide), 1);

    let differing_first = vec![state(2, 4, None), state(2, 4, Some(0))];
    let differing_last = vec![state(2, 4, None), state(2, 4, Some(3))];
    assert_eq!(run(differing_first), 2, "unequal states are both kept");
    assert_eq!(run(differing_last), 2);

    let mut budget = unmetered();
    let mut left = Residence::default();
    left.new_boolean_copy(Root::Temporary(0), &[], &mut budget)
        .unwrap();
    let mut right = Residence::default();
    right
        .new_boolean_copy(Root::Temporary(0), &[], &mut budget)
        .unwrap();
    assert_eq!(
        run(vec![left, right]),
        2,
        "boolean copies compare by identity"
    );

    let graph = load_test_graph(
        "option-lists",
        "function f(value: bool): void { let _ = value; }",
    );
    let parameter = graph
        .modules()
        .iter()
        .flat_map(|m| &m.declarations)
        .find(|d| d.id.kind == DeclarationKind::Parameter)
        .unwrap();
    let mut budget = unmetered();
    let mut fresh = Residence::default();
    fresh.add_option_list(&parameter.id, &mut budget).unwrap();
    let mut inspected = Residence::default();
    inspected
        .add_option_list(&parameter.id, &mut budget)
        .unwrap();
    inspected
        .access_option_list(
            &parameter.id,
            Some(OptionListSource::GuardInspection {
                guard: 0,
                borrow: 0,
            }),
            &mut budget,
        )
        .unwrap();
    assert_eq!(
        run(vec![fresh, inspected]),
        2,
        "an option list whose source changed is not the state it was"
    );
}

#[test]
fn equals_charges_by_size_and_stops_at_the_first_difference() {
    fn state(depth: usize, locations: usize, differ_at: Option<usize>) -> Residence<'static> {
        let mut budget = unmetered();
        let mut state = Residence::default();
        for index in 0..locations {
            let content = if differ_at == Some(index) {
                Content::Unclassified(7)
            } else {
                Content::NoValue
            };
            state
                .store(
                    Root::Temporary(index),
                    &vec![ResultComponent::TupleElement(0); depth],
                    content,
                    &mut budget,
                )
                .unwrap();
        }
        state
    }
    fn compare(a: &Residence, b: &Residence) -> usize {
        let mut budget = unmetered();
        a.equals(b, &mut budget).unwrap();
        budget.statistics.work
    }

    let small = state(1, 2, None);
    let wide = state(8, 2, None);
    assert!(
        compare(&wide, &wide) > compare(&small, &small),
        "comparing equal states charges more the longer each location is"
    );

    let one_location = state(2, 1, None);
    let four_locations = state(2, 4, None);
    assert!(
        compare(&four_locations, &four_locations) > compare(&one_location, &one_location),
        "comparing equal states charges more the more locations each has"
    );

    let base = state(2, 4, None);
    let differing_first = state(2, 4, Some(0));
    let differing_last = state(2, 4, Some(3));
    assert!(
        compare(&base, &differing_first) < compare(&base, &differing_last),
        "a comparison stops at the first differing location"
    );
}

#[test]
fn distinct_keeps_equal_states_in_different_insertion_order_once() {
    fn build(locations: usize) -> Residence<'static> {
        let mut budget = unmetered();
        let mut state = Residence::default();
        for i in 0..locations {
            state
                .store(
                    Root::Temporary(i),
                    &[ResultComponent::TupleElement(0)],
                    Content::NoValue,
                    &mut budget,
                )
                .unwrap();
        }
        state
    }
    let a = build(3);
    let b = build(3);
    assert_eq!(
        control::distinct(vec![a.clone(), b.clone()], &mut unmetered())
            .unwrap()
            .len(),
        1,
        "equal states in order are kept once"
    );
    assert_eq!(
        control::distinct(vec![b, a], &mut unmetered())
            .unwrap()
            .len(),
        1,
        "equal states in reverse order are kept once"
    );
}

#[test]
fn distinct_keeps_states_differing_in_one_fact() {
    let mut budget = unmetered();
    let mut a = Residence::default();
    a.store(Root::Temporary(0), &[], Content::NoValue, &mut budget)
        .unwrap();
    let mut b = Residence::default();
    b.store(
        Root::Temporary(0),
        &[],
        Content::Unclassified(42),
        &mut budget,
    )
    .unwrap();
    assert_eq!(
        control::distinct(vec![a, b], &mut unmetered())
            .unwrap()
            .len(),
        2,
        "states differing in one fact are both kept"
    );
}

#[test]
fn distinct_with_colliding_keys_keeps_the_same_states() {
    fn build(n: usize) -> Vec<Residence<'static>> {
        let mut budget = unmetered();
        (0..n)
            .map(|i| {
                let mut state = Residence::default();
                state
                    .store(Root::Temporary(i), &[], Content::NoValue, &mut budget)
                    .unwrap();
                state
            })
            .collect()
    }
    let states = build(4);
    let normal = control::distinct(states.clone(), &mut unmetered()).unwrap();
    let colliding = control::distinct_with_key(states, &mut unmetered(), &|_, _| Ok(0u64)).unwrap();
    assert_eq!(normal.len(), colliding.len());
    for (a, b) in normal.iter().zip(&colliding) {
        assert_eq!(a, b);
    }
}
