use super::*;
use compiler::analysis::declarations::{Contract, PreludeContracts, Schema, check_declarations};
use compiler::analysis::typed::TypedCompletion;
use compiler::analysis::{Statistics, analyze_declaration_types};

type Placed = (loader::ModuleKey, usize, loader::DeclarationKind, usize);

fn placed(graph: &loader::Graph) -> Vec<Placed> {
    let mut placed: Vec<_> = graph
        .modules()
        .iter()
        .flat_map(|module| &module.declarations)
        .map(|declaration| {
            let id = &declaration.id;
            (id.module.clone(), id.start, id.kind, id.ordinal.index())
        })
        .collect();
    placed.sort_by(|a, b| {
        (a.0.origin, &a.0.path, a.1, a.2, a.3).cmp(&(b.0.origin, &b.0.path, b.1, b.2, b.3))
    });
    placed
}

#[test]
fn declaration_ordinals_are_dense_and_equal_in_both_load_modes() {
    installed(
        "declaration_ordinal::declaration_ordinals_are_dense_and_equal_in_both_load_modes",
        |request| {
            fs::write(
                &request.entry,
                r#"
                import helper::{Pair, total};
                import std::core::dispose as release;
                type Named = { text: string; count: i32; }
                enum Shape { Dot, Line(i32), Box { width: i32 } }
                implement release(value: Named): void {}
                function pick(shape: Shape, pair: Pair): i32 {
                    let start = total(pair);
                    for (let item of [1, 2]) { let seen = item; }
                    let Shape.Line(left) = shape;
                    return start;
                }
                "#,
            )
            .unwrap();
            fs::write(
                request.entry.with_file_name("helper.rill"),
                r#"
                export type Pair = { low: i32; high: i32; }
                export function total(pair: Pair): i32 { let sum = pair.low; return sum; }
                "#,
            )
            .unwrap();
            let loaded: Vec<_> = [false, true]
                .into_iter()
                .map(|test_mode| {
                    let graph = loader::load_installed(InstalledRequest {
                        test_mode,
                        ..request.clone()
                    })
                    .unwrap();
                    (placed(&graph), graph.declaration_count())
                })
                .collect();
            assert_eq!(loaded[0], loaded[1]);
            let (placed, count) = &loaded[0];
            let mut ordinals: Vec<_> = placed.iter().map(|&(.., ordinal)| ordinal).collect();
            ordinals.sort_unstable();
            assert_eq!(ordinals, (0..*count).collect::<Vec<_>>());
            assert!(*count > 100);
        },
    );
}

#[test]
fn the_declaration_table_charges_one_work_and_one_entry_per_declaration() {
    const TEXT: &str = r####"
type Named = { x: i32; label: string };
function named(): Named { return Named { x: 1, label: "a" }; }
function textRead(): i32 { return (&named()).x; }
function textBind(): void { let view = &named(); }
"####;
    installed(
        "declaration_ordinal::the_declaration_table_charges_one_work_and_one_entry_per_declaration",
        |request| {
            fs::write(&request.entry, format!("{IMPORTS}\n{TEXT}")).unwrap();
            for test_mode in [false, true] {
                let graph = loader::load_installed(InstalledRequest {
                    test_mode,
                    ..request.clone()
                })
                .unwrap();
                let (work, entries, max_depth) = (439269, 56095, 12);
                let at = |max_work, max_entries| {
                    analyze_typed(
                        &graph,
                        AnalysisLimits {
                            max_work,
                            max_entries,
                            max_depth,
                        },
                    )
                };
                let exact = crate::limit::measured(
                    "analyze_typed",
                    "exact",
                    AnalysisLimits {
                        max_work: work,
                        max_entries: entries,
                        max_depth,
                    },
                    |limits| analyze_typed(&graph, limits),
                )
                .expect_finished("the run finishes");
                assert_eq!(exact.completion(), TypedCompletion::Checked);
                crate::limit::assert_stats(
                    &exact,
                    Statistics {
                        work,
                        entries,
                        max_depth,
                    },
                    "",
                );
                let count = graph.declaration_count();
                for limited in [
                    at(work - count, entries),
                    at(work, entries - count),
                    at(work - count, entries - count),
                ] {
                    crate::limit::assert_typed_limit(&limited);
                }
            }
        },
    );
}

#[test]
fn the_summary_table_reserves_exactly_one_entry_per_declaration() {
    let root = std::env::temp_dir().join(format!(
        "rill-m5-declaration_ordinal-summary-{}",
        std::process::id()
    ));
    fs::create_dir_all(root.join("app")).unwrap();
    fs::create_dir_all(root.join("std")).unwrap();
    fs::write(
        root.join("app/main.rill"),
        "type Named = { x: i32; y: i32 }\nfunction pick(named: Named): i32 { return named.x; }",
    )
    .unwrap();
    fs::write(
        root.join("std/core.rill"),
        "export function copy<T>(value: &T): T; export function dispose<T>(value: T): void;",
    )
    .unwrap();
    let selector = |name: &str| loader::Selector {
        module: "core.rill".into(),
        name: name.into(),
    };
    let graph = loader::load(loader::Request {
        entry: root.join("app/main.rill"),
        standard_root: root.join("std"),
        prelude: loader::Prelude {
            copy: selector("copy"),
            dispose: selector("dispose"),
        },
        target: "declaration-test".into(),
        options: Default::default(),
        test_mode: false,
        limits: loader::Limits::default(),
    })
    .unwrap();
    let types = analyze_declaration_types(&graph, AnalysisLimits::default()).unwrap();
    let contracts = || PreludeContracts {
        copy: Contract {
            declaration: &graph.prelude().copy,
            schema: Schema::BorrowedCopy,
        },
        dispose: Contract {
            declaration: &graph.prelude().dispose,
            schema: Schema::ConsumingDispose,
        },
    };
    let unlimited = AnalysisLimits {
        max_work: usize::MAX,
        max_entries: usize::MAX,
        max_depth: usize::MAX,
    };
    let total = check_declarations(&types, contracts(), unlimited)
        .unwrap()
        .statistics()
        .entries;
    let mut stops = std::collections::BTreeSet::from([total]);
    for max_entries in 0..total {
        let Err(compiler::analysis::Run::ResourceLimit(limited)) = check_declarations(
            &types,
            contracts(),
            AnalysisLimits {
                max_entries,
                ..unlimited
            },
        ) else {
            panic!("the declaration check stops at {max_entries} entries");
        };
        stops.insert(limited.statistics().entries);
    }
    let stops: Vec<_> = stops.into_iter().collect();
    let reserves: Vec<_> = stops.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let count = graph.declaration_count();
    assert_eq!(reserves.iter().filter(|&&size| size == count).count(), 1);
    assert_eq!(
        reserves.iter().filter(|&&size| size == 2 * count).count(),
        1
    );
    fs::remove_dir_all(root).unwrap();
}
