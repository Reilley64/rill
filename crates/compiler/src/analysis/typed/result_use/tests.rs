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
            .value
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
            .value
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
    fn run(states: Vec<Residence>) -> (usize, usize) {
        let mut budget = unmetered();
        let kept = control::distinct_with_key(states, &mut budget, &mut |_, _| Ok(0u64))
            .unwrap()
            .len();
        (kept, budget.statistics.work)
    }
    fn normalized(states: &[Residence]) -> usize {
        let mut budget = unmetered();
        for mut state in states.iter().cloned() {
            state.normalize(&mut budget).unwrap();
        }
        budget.statistics.work
    }
    fn compared(states: &Vec<Residence>) -> usize {
        let (kept, work) = run(states.clone());
        work - normalized(states) - states.len() - 2 * kept
    }

    let small = vec![state(1, 2, None), state(1, 2, None)];
    let wide = vec![state(8, 2, None), state(8, 2, None)];
    assert_eq!(run(small.clone()).0, 1, "equal states collapse to one");
    assert_eq!(run(wide.clone()).0, 1);
    assert!(
        compared(&wide) > compared(&small),
        "comparing equal states charges more the longer each location is"
    );

    let one_location = vec![state(2, 1, None), state(2, 1, None)];
    let four_locations = vec![state(2, 4, None), state(2, 4, None)];
    assert!(
        compared(&four_locations) > compared(&one_location),
        "comparing equal states charges more the more locations each has"
    );

    let differing_first = vec![state(2, 4, None), state(2, 4, Some(0))];
    let differing_last = vec![state(2, 4, None), state(2, 4, Some(3))];
    assert_eq!(
        run(differing_first.clone()).0,
        2,
        "unequal states are both kept"
    );
    assert_eq!(run(differing_last.clone()).0, 2);
    assert!(
        compared(&differing_first) < compared(&differing_last),
        "a comparison stops at the first differing location"
    );

    let mut budget = unmetered();
    let mut left = Residence::default();
    left.new_boolean_copy(Root::Temporary(0), &[], &mut budget)
        .unwrap();
    let mut right = Residence::default();
    right
        .new_boolean_copy(Root::Temporary(0), &[], &mut budget)
        .unwrap();
    assert_eq!(
        run(vec![left, right]).0,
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
        run(vec![fresh, inspected]).0,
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
    let mut budget = unmetered();
    let mut forward = Residence::default();
    for index in 0..3 {
        forward
            .store(
                Root::Temporary(index),
                &[ResultComponent::TupleElement(0)],
                Content::NoValue,
                &mut budget,
            )
            .unwrap();
    }
    let mut reversed = Residence::default();
    for index in (0..3).rev() {
        reversed
            .store(
                Root::Temporary(index),
                &[ResultComponent::TupleElement(0)],
                Content::NoValue,
                &mut budget,
            )
            .unwrap();
    }
    assert_ne!(forward, reversed, "the two states differ in storage order");
    assert_eq!(
        control::distinct(vec![forward.clone(), reversed.clone()], &mut unmetered())
            .unwrap()
            .len(),
        1,
        "equal states in different storage order are kept once"
    );
    assert_eq!(
        control::distinct(vec![reversed, forward], &mut unmetered())
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn normalize_charges_a_sort_by_the_sum_of_sizes_not_by_the_longest_value() {
    let build = |shorts: usize| {
        let mut budget = unmetered();
        let mut state = Residence::default();
        for index in (1..=shorts).rev() {
            state
                .store(
                    Root::Temporary(index),
                    &[ResultComponent::TupleElement(0)],
                    Content::NoValue,
                    &mut budget,
                )
                .unwrap();
        }
        state
            .store(
                Root::Temporary(0),
                &[ResultComponent::TupleElement(0); 50],
                Content::NoValue,
                &mut budget,
            )
            .unwrap();
        state
    };
    for shorts in [10usize, 30] {
        let n = shorts + 1;
        let mut budget = unmetered();
        let mut state = build(shorts);
        state.normalize(&mut budget).unwrap();
        let longest = 51;
        let old_shape = n * (1 + n.checked_ilog2().unwrap_or(0) as usize) * longest;
        assert!(
            budget.statistics.work < old_shape,
            "one long value does not make the charge grow with {n} values times its length: {}",
            budget.statistics.work
        );
    }
}

#[test]
fn distinct_does_not_compare_states_whose_keys_differ() {
    let run = |count: usize| {
        let mut budget = unmetered();
        let states: Vec<Residence<'static>> = (0..count)
            .map(|marker| {
                let mut state = Residence::default();
                for index in 0..4 {
                    state
                        .store(
                            Root::Temporary(index),
                            &[ResultComponent::TupleElement(0); 2],
                            Content::Unclassified(marker as _),
                            &mut budget,
                        )
                        .unwrap();
                }
                state
            })
            .collect();
        let kept = control::distinct(states, &mut budget).unwrap().len();
        (kept, budget.statistics.work)
    };
    let (kept_small, work_small) = run(64);
    let (kept_large, work_large) = run(256);
    assert_eq!(kept_small, 64, "distinct states are all kept");
    assert_eq!(kept_large, 256, "distinct states are all kept");
    assert!(
        work_large < 8 * work_small,
        "growing the states fourfold grows the work about linearly, not by comparing pairs: {work_small} then {work_large}"
    );
}

#[test]
fn normalize_charges_a_sorted_state_by_its_check_and_does_not_sort_it_again() {
    let build = |order: std::ops::Range<usize>| {
        let mut budget = unmetered();
        let mut state = Residence::default();
        for index in order {
            state
                .store(
                    Root::Temporary(index),
                    &[ResultComponent::TupleElement(0); 2],
                    Content::NoValue,
                    &mut budget,
                )
                .unwrap();
        }
        state
    };
    let charge = |state: &mut Residence| {
        let mut budget = unmetered();
        state.normalize(&mut budget).unwrap();
        budget.statistics.work
    };

    let mut sorted = build(0..3);
    assert_eq!(
        charge(&mut sorted),
        8,
        "a sorted state pays one comparison per adjacent pair, charged by the shorter value plus one"
    );
    let mut wider = build(0..5);
    let narrow = charge(&mut sorted);
    let broad = charge(&mut wider);
    assert_eq!(
        broad,
        2 * narrow,
        "the check grows linearly with the pairs, without a sort term"
    );
}

#[test]
fn normalize_charges_its_check_by_the_shorter_value_of_a_pair_not_the_longer() {
    let build = |short: usize, long: usize| {
        let mut budget = unmetered();
        let mut state = Residence::default();
        for (index, components) in [(0usize, short), (1, long)] {
            state
                .store(
                    Root::Temporary(index),
                    &[ResultComponent::TupleElement(0); 8][..components],
                    Content::NoValue,
                    &mut budget,
                )
                .unwrap();
        }
        state
    };
    let charge = |state: &mut Residence| {
        let mut budget = unmetered();
        state.normalize(&mut budget).unwrap();
        budget.statistics.work
    };

    let short_then_long = charge(&mut build(2, 6));
    assert_eq!(
        short_then_long, 4,
        "one pair is charged by the shorter value plus one"
    );
    let long_then_short = charge(&mut build(6, 2));
    assert_eq!(
        long_then_short, short_then_long,
        "the order of the two values does not change the charge"
    );
    let longer = charge(&mut build(2, 7));
    assert_eq!(
        longer, short_then_long,
        "lengthening the longer value does not grow the check"
    );
}

#[test]
fn normalize_sorts_an_unsorted_state_and_charges_the_sort() {
    let build = |forward: bool| {
        let mut budget = unmetered();
        let mut state = Residence::default();
        let order: Vec<usize> = if forward { vec![0, 1] } else { vec![1, 0] };
        for index in order {
            state
                .store(
                    Root::Temporary(index),
                    &[ResultComponent::TupleElement(0); 2],
                    Content::NoValue,
                    &mut budget,
                )
                .unwrap();
        }
        state
    };
    let normalize = |state: &mut Residence| {
        let mut budget = unmetered();
        state.normalize(&mut budget).unwrap();
        budget.statistics.work
    };

    let mut unsorted = build(false);
    let mut sorted = build(true);
    let sorted_work = normalize(&mut sorted);
    let unsorted_work = normalize(&mut unsorted);
    assert!(
        unsorted_work > sorted_work,
        "sorting an unsorted state costs more than checking a sorted one"
    );
    assert_eq!(
        unsorted_work,
        sorted_work + (3 + 3) * 2,
        "the unsorted state also pays the sum of sizes times one plus the log of the count"
    );
    assert!(
        unsorted.equals(&sorted, &mut unmetered()).unwrap(),
        "the unsorted state comes out sorted"
    );
}

#[test]
fn distinct_keeps_states_differing_in_one_fact() {
    let mut budget = unmetered();
    fn both_kept<'g>(a: Residence<'g>, b: Residence<'g>, message: &str) {
        assert_eq!(
            control::distinct(vec![a.clone(), b.clone()], &mut unmetered())
                .unwrap()
                .len(),
            2,
            "{message}"
        );
        assert_eq!(
            control::distinct_with_key(vec![a, b], &mut unmetered(), &mut |_, _| Ok(0u64))
                .unwrap()
                .len(),
            2,
            "{message}, even when every key collides"
        );
    }

    let mut place_a = Residence::default();
    place_a
        .store(Root::Temporary(0), &[], Content::NoValue, &mut budget)
        .unwrap();
    let mut place_b = Residence::default();
    place_b
        .store(Root::Temporary(1), &[], Content::NoValue, &mut budget)
        .unwrap();
    both_kept(
        place_a,
        place_b,
        "states differing in the place of a fact are both kept",
    );

    let mut content_a = Residence::default();
    content_a
        .store(Root::Temporary(0), &[], Content::NoValue, &mut budget)
        .unwrap();
    let mut content_b = Residence::default();
    content_b
        .store(
            Root::Temporary(0),
            &[],
            Content::Unclassified(42),
            &mut budget,
        )
        .unwrap();
    both_kept(
        content_a,
        content_b,
        "states differing in the content of a fact are both kept",
    );

    let mut holder = Residence::default();
    let first_copy = tuple_element(&mut holder, 0, &mut budget);
    let second_copy = tuple_element(&mut holder, 1, &mut budget);
    let mut copy_a = Residence::default();
    copy_a
        .store(
            Root::Temporary(0),
            &[],
            Content::BooleanCopy(first_copy),
            &mut budget,
        )
        .unwrap();
    let mut copy_b = Residence::default();
    copy_b
        .store(
            Root::Temporary(0),
            &[],
            Content::BooleanCopy(second_copy),
            &mut budget,
        )
        .unwrap();
    both_kept(
        copy_a,
        copy_b,
        "states differing in copy identity are both kept",
    );

    let graph = load_test_graph(
        "option-list-facts",
        "function f(value: bool): void { let _ = value; }",
    );
    let parameter = graph
        .modules()
        .iter()
        .flat_map(|m| &m.declarations)
        .find(|d| d.id.kind == DeclarationKind::Parameter)
        .unwrap();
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
    both_kept(
        fresh,
        inspected,
        "states differing in the option list source are both kept",
    );
}

#[test]
fn distinct_with_colliding_keys_keeps_the_same_states() {
    let mut budget = unmetered();
    let state_a = {
        let mut state = Residence::default();
        state
            .store(Root::Temporary(0), &[], Content::NoValue, &mut budget)
            .unwrap();
        state
    };
    let state_b = {
        let mut state = Residence::default();
        state
            .store(
                Root::Temporary(0),
                &[],
                Content::Unclassified(1),
                &mut budget,
            )
            .unwrap();
        state
    };
    let state_c = {
        let mut state = Residence::default();
        state
            .store(Root::Temporary(1), &[], Content::NoValue, &mut budget)
            .unwrap();
        state
    };
    let states = vec![
        state_a.clone(),
        state_b.clone(),
        state_a.clone(),
        state_c.clone(),
    ];
    let normal = control::distinct(states.clone(), &mut unmetered()).unwrap();
    let colliding =
        control::distinct_with_key(states, &mut unmetered(), &mut |_, _| Ok(0u64)).unwrap();
    assert_eq!(
        normal,
        vec![state_a, state_b, state_c],
        "the kept states are the first of each kind, in order"
    );
    assert_eq!(
        colliding, normal,
        "a fault that collides every key keeps the same states"
    );
}

#[test]
fn the_key_charges_by_the_size_of_the_state() {
    fn state(locations: usize, depth: usize) -> Residence<'static> {
        let mut budget = unmetered();
        let mut state = Residence::default();
        for index in 0..locations {
            state
                .store(
                    Root::Temporary(index),
                    &vec![ResultComponent::TupleElement(0); depth],
                    Content::NoValue,
                    &mut budget,
                )
                .unwrap();
        }
        state
    }
    fn key_work(state: &Residence<'static>) -> usize {
        let mut budget = unmetered();
        let mut copies = CopyNumbers::default();
        state.key(&mut copies, &mut budget).unwrap();
        budget.statistics.work
    }
    let small = state(1, 1);
    let wide = state(8, 1);
    let deep = state(1, 8);
    assert!(
        key_work(&wide) > key_work(&small),
        "the key charges more the more locations a state has"
    );
    assert!(
        key_work(&deep) > key_work(&small),
        "the key charges more the longer each location is"
    );
}

#[test]
fn copy_numbers_number_copies_in_the_order_they_are_first_met() {
    let mut budget = unmetered();
    let mut pool = Vec::new();
    for index in 0..3 {
        let mut state = Residence::default();
        pool.push(tuple_element(&mut state, index, &mut budget));
    }
    let mut copies = CopyNumbers::default();
    assert_eq!(copies.number(&pool[0], &mut budget).unwrap(), 0);
    assert_eq!(copies.number(&pool[1], &mut budget).unwrap(), 1);
    assert_eq!(copies.number(&pool[0], &mut budget).unwrap(), 0);
    assert_eq!(copies.number(&pool[2], &mut budget).unwrap(), 2);
}

fn copy_pool(budget: &mut Budget, count: usize) -> Vec<storage::BooleanCopy> {
    (0..count)
        .map(|index| {
            let mut state = Residence::default();
            tuple_element(&mut state, index, budget)
        })
        .collect()
}

#[test]
fn the_same_key_comes_from_copies_allocated_in_either_order() {
    let mut budget = unmetered();
    let mut ascending = copy_pool(&mut budget, 3);
    ascending.sort();
    let mut fresh = copy_pool(&mut budget, 3);
    fresh.sort();
    let mut descending = fresh.clone();
    descending.reverse();

    let sequence = |pool: &[storage::BooleanCopy]| -> Vec<Residence<'static>> {
        let mut budget = unmetered();
        let mut state = |slots: &[usize]| {
            let mut state = Residence::default();
            for (index, slot) in slots.iter().enumerate() {
                state
                    .store(
                        Root::Temporary(index),
                        &[],
                        Content::BooleanCopy(pool[*slot].clone()),
                        &mut budget,
                    )
                    .unwrap();
            }
            state.normalize(&mut budget).unwrap();
            state
        };
        vec![
            state(&[1, 0]),
            state(&[0, 1]),
            state(&[1, 0]),
            state(&[0, 2]),
        ]
    };
    let first = sequence(&ascending);
    let second = sequence(&descending);

    let keys = |states: &[Residence<'static>]| -> Vec<u64> {
        let mut budget = unmetered();
        let mut copies = CopyNumbers::default();
        states
            .iter()
            .map(|state| state.key(&mut copies, &mut budget).unwrap())
            .collect()
    };
    assert_eq!(
        keys(&first),
        keys(&second),
        "the same sequence of states gives the same keys when its copies are allocated in reverse order"
    );
    assert_ne!(
        keys(&first)[0],
        keys(&first)[1],
        "states holding the same two copies in opposite places get different keys"
    );
}

#[test]
fn distinct_charges_the_same_work_for_copies_allocated_in_either_order() {
    let mut budget = unmetered();
    let mut ascending = copy_pool(&mut budget, 3);
    ascending.sort();
    let mut fresh = copy_pool(&mut budget, 3);
    fresh.sort();
    let mut descending = fresh.clone();
    descending.reverse();

    let sequence = |pool: &[storage::BooleanCopy]| -> Vec<Residence<'static>> {
        let mut budget = unmetered();
        let mut state = |slot: usize| {
            let mut state = Residence::default();
            state
                .store(
                    Root::Temporary(0),
                    &[],
                    Content::BooleanCopy(pool[slot].clone()),
                    &mut budget,
                )
                .unwrap();
            state.normalize(&mut budget).unwrap();
            state
        };
        vec![state(0), state(1), state(2), state(0)]
    };
    let work = |states: Vec<Residence<'static>>| {
        let mut budget = unmetered();
        control::distinct(states, &mut budget).unwrap();
        budget.statistics.work
    };
    assert_eq!(
        work(sequence(&ascending)),
        work(sequence(&descending)),
        "the charged work of distinct() does not depend on the order copies were allocated in"
    );
}

#[test]
fn states_holding_the_same_two_copies_in_opposite_places_are_both_kept() {
    let mut budget = unmetered();
    let mut holder = Residence::default();
    let first_copy = tuple_element(&mut holder, 0, &mut budget);
    let second_copy = tuple_element(&mut holder, 1, &mut budget);

    let state = |left: storage::BooleanCopy, right: storage::BooleanCopy| {
        let mut budget = unmetered();
        let mut state = Residence::default();
        state
            .store(
                Root::Temporary(0),
                &[],
                Content::BooleanCopy(left.clone()),
                &mut budget,
            )
            .unwrap();
        state
            .store(
                Root::Temporary(1),
                &[],
                Content::BooleanCopy(right.clone()),
                &mut budget,
            )
            .unwrap();
        state.normalize(&mut budget).unwrap();
        state
    };
    let forward = state(first_copy.clone(), second_copy.clone());
    let swapped = state(second_copy, first_copy);

    assert_eq!(
        control::distinct(vec![forward.clone(), swapped.clone()], &mut unmetered())
            .unwrap()
            .len(),
        2,
        "states holding the same two copies in opposite places are both kept"
    );
    assert_eq!(
        control::distinct_with_key(vec![forward, swapped], &mut unmetered(), &mut |_, _| Ok(
            0u64
        ))
        .unwrap()
        .len(),
        2,
        "a colliding key compares them in full and keeps both"
    );
}

fn result_parameter_fork_entries(n: usize, registered: bool) -> (usize, bool) {
    let params = (0..n)
        .map(|i| format!("e{i}: R"))
        .collect::<Vec<_>>()
        .join(", ");
    let graph = load_test_graph(
        "a3-fork",
        &format!("enum R {{ Ok(i32), Err(i32) }}\nfunction f({params}): void {{ let _ = e0; }}"),
    );
    let limits = AnalysisLimits::default();
    let inventory = analyze_typed_inventory(&graph, limits);
    let budget = Budget {
        limits,
        statistics: inventory.statistics(),
    };
    let bodies = analyze_integrated_bodies(&inventory, budget, IntegratedInputs::default());
    let mut budget = Budget {
        limits,
        statistics: bodies.statistics(),
    };
    let r = graph
        .modules()
        .iter()
        .flat_map(|m| &m.declarations)
        .find(|d| d.name.as_deref() == Some("R"))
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
    let ok = variant("Ok");
    let err = variant("Err");
    let mut report = ResultUseReport::default();
    let before = budget.statistics.entries;
    let outcome = check(
        &inventory,
        &bodies,
        Inputs {
            result: registered.then_some(Container {
                declaration: &r.id,
                success: ok,
                failure: err,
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
    (budget.statistics.entries - before, outcome.is_ok())
}

#[test]
fn a_result_parameter_whose_payload_leaves_no_fact_still_forks_per_variant() {
    let (small, small_ok) = result_parameter_fork_entries(6, true);
    let (large, large_ok) = result_parameter_fork_entries(8, true);
    let (flat_small, flat_small_ok) = result_parameter_fork_entries(6, false);
    let (flat_large, flat_large_ok) = result_parameter_fork_entries(8, false);
    assert!(
        small_ok && large_ok && flat_small_ok && flat_large_ok,
        "all four runs stay below the entries limit and finish: the 6- and 8-parameter programs do not reach it"
    );
    let reg_growth = large.saturating_sub(small);
    let flat_growth = flat_large.saturating_sub(flat_small);
    assert!(
        reg_growth > small && flat_growth * 4 <= reg_growth,
        "the 8-parameter run spends {} entries in result use against the {} of the 6-parameter one, while the same parameters with the enum not registered as the Result container grow by only {}: each added Result parameter whose payload leaves no fact keeps one state per variant, as the Result seed guard decides; without that guard they collapse into one state each and this growth stays flat",
        reg_growth,
        small,
        flat_growth
    );
}
