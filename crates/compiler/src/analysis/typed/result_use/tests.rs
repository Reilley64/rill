//! Exercise source-to-residence transitions with an abstract watched declaration.
//! This does not attach any first-party role or test authority admission.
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
            opaque_cause: None,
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
    // Precompute typing with ordinary limits. Only the Result-use walk is
    // constrained here, independently of the installed standard library.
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
                opaque_cause: None,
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
