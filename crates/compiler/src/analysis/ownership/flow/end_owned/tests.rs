use super::*;
use crate::analysis::installed_probe::{installed_probe, probe_root};
use crate::analysis::scalars::{BodyOwner, Flow};
use crate::analysis::typed::{TypedReport, analyze_typed};
use crate::loader::{self, InstalledRequest, Origin};

const RETURN: &str = "function f(): void { let s = \"x\"; }\n";

const STARTUP: &str = "let s = \"x\";\n";

const EXPECT: &str = "function pick(): string { return \"x\"; }\nfunction two(a: string, b: bool): bool { return b; }\nexpect two(pick(), true);\n";

const PANIC_BESIDE: &str = "import std::option::Option;\nimport std::panic;\nfunction first(flag: bool): Option<bool> { return Option.Some(true); }\nfunction f(): void { let s = \"x\"; guard let v = first(true) else { panic(\"no\"); } }\n";

const PANIC_PATH: &str = "import std::option::Option;\nimport std::panic;\nfunction first(flag: bool): Option<string> { return Option.Some(\"a\"); }\nfunction f(): void { guard let value = first(true) else { panic(\"no\"); } }\n";

const NEVER_PATH: &str = "import std::option::Option;\nimport std::panic;\nfunction fail(message: string): never { panic(message); }\nfunction first(flag: bool): Option<string> { return Option.Some(\"a\"); }\nfunction f(): string { guard let value = first(true) else { fail(\"no\"); } return value; }\n";

const DEAD_ARM: &str = "import std::log;\nfunction f(b: bool, x: i32): void { let mut i: i32 = 0; while (i < 3) { let s = \"s\"; match (b) { true => { match (b) { false => { log(\"no\"); }, true => { log(s); }, _ if (x == 0) => { log(\"d1\"); } }; }, false => { log(\"f\"); }, _ if (x == 0) => { let u = s; log(\"d2\"); } }; i = i + 1; } }\nf(true, 0); f(false, 0);\n";

const MERGE: &str = "import std::log;\nimport std::panic;\nfunction f(flag: bool): void { let s = \"x\"; if (flag) { log(\"y\"); } else { panic(\"no\"); } }\n";

const UNREACHED: &str =
    "function used(): void { }\nfunction unused(): void { let s = \"x\"; }\nused();\n";

const MIXED_CALL: &str = "function k(b: i32): i32 { return b; }\nfunction f(d: bool): void { let u = k(1i32); }\nf(true);\n";

fn with_program(
    name: &str,
    source: &str,
    f: impl FnOnce(&loader::Graph, &TypedReport<'_>, &loader::Module),
) {
    if let Some(root) = probe_root() {
        let graph = loader::load_installed(InstalledRequest {
            entry: root.join("main.rill"),
            target: env!("RILL_ANALYSIS_TARGET").into(),
            options: Default::default(),
            test_mode: false,
            limits: Default::default(),
        })
        .unwrap();
        let typed = analyze_typed(&graph, AnalysisLimits::default())
            .finished()
            .expect("the default limits finish");
        assert!(typed.receipt().is_some(), "{:?}", typed.completion());
        let module = graph
            .modules()
            .iter()
            .find(|m| m.key.origin == Origin::Application)
            .unwrap();
        f(&graph, &typed, module);
        return;
    }
    installed_probe(module_path!(), name, source);
}

fn declaration<'a>(module: &'a loader::Module, name: &str) -> &'a loader::Declaration {
    module
        .declarations
        .iter()
        .find(|d| d.name.as_deref() == Some(name))
        .unwrap()
}

fn graph<'g>(typed: &TypedReport<'g>) -> crate::analysis::ownership::graph::GraphReport<'g> {
    use crate::analysis::ownership::analyze_ownership;
    let receipt = typed.receipt().expect("a checked report grants a receipt");
    analyze_ownership(&receipt, AnalysisLimits::default())
        .expect_finished("the graph analysis finishes")
}

fn root_of<'a, 'g>(
    graph_report: &'a crate::analysis::ownership::graph::GraphReport<'g>,
    node: usize,
) -> &'a crate::analysis::ownership::graph::RootReport<'g> {
    graph_report
        .roots()
        .iter()
        .find(|root| root.site().node == node)
        .expect("the declaration has a root")
}

fn internal<'r, 'g>(report: &'r Report<'g>) -> &'r Finding<'g> {
    assert_eq!(report.completion(), Completion::SourceRejected);
    let [finding] = report.findings() else {
        panic!("one finding, got {:?}", report.findings().len())
    };
    assert_eq!(finding.code(), "R9000");
    finding
}

fn body_report<'g>(typed: &TypedReport<'g>, module: &'g loader::Module, name: &str) -> Report<'g> {
    let receipt = typed.receipt().expect("a checked report grants a receipt");
    let f = declaration(module, name);
    lower_body(&receipt, module, &f.id, AnalysisLimits::default())
        .unwrap()
        .expect_finished("the body lowering finishes")
}

#[test]
fn a_forgotten_cleanup_at_a_return_is_an_internal_failure() {
    with_program(
        "a_forgotten_cleanup_at_a_return_is_an_internal_failure",
        RETURN,
        |_graph, typed, module| {
            drop_an_owned_cleanup();
            let report = body_report(typed, module, "f");
            let finding = internal(&report);
            assert_eq!(finding.internal_function(), Some("f"));
            assert_eq!(finding.site.span.bytes(), b"s");
        },
    );
}

#[test]
fn a_forgotten_cleanup_at_the_end_of_startup_is_an_internal_failure() {
    with_program(
        "a_forgotten_cleanup_at_the_end_of_startup_is_an_internal_failure",
        STARTUP,
        |_graph, typed, module| {
            drop_an_owned_cleanup();
            let receipt = typed.receipt().expect("a checked report grants a receipt");
            let report = lower_root(
                &receipt,
                module,
                BodyOwner::Startup,
                AnalysisLimits::default(),
            )
            .unwrap()
            .expect_finished("the startup lowering finishes");
            let finding = internal(&report);
            assert_eq!(finding.site.span.bytes(), b"s");
        },
    );
}

#[test]
fn an_internal_failure_reached_through_an_expectation_is_reported_at_that_root() {
    with_program(
        "an_internal_failure_reached_through_an_expectation_is_reported_at_that_root",
        EXPECT,
        |_graph, typed, module| {
            drop_an_owned_cleanup();
            let receipt = typed.receipt().expect("a checked report grants a receipt");
            let expect = module
                .declarations
                .iter()
                .find(|d| d.id.kind == DeclarationKind::Expectation)
                .expect("the source declares an expectation");
            let report = lower_root(
                &receipt,
                module,
                BodyOwner::Declaration(&expect.id),
                AnalysisLimits::default(),
            )
            .unwrap()
            .expect_finished("the expectation lowering finishes");
            let finding = internal(&report);
            assert_eq!(finding.internal_function(), Some("two"));
        },
    );
}

#[test]
fn a_forgotten_cleanup_beside_a_panic_path_is_an_internal_failure() {
    with_program(
        "a_forgotten_cleanup_beside_a_panic_path_is_an_internal_failure",
        PANIC_BESIDE,
        |_graph, typed, module| {
            drop_an_owned_cleanup();
            let f = declaration(module, "f");
            let report = graph(typed);
            assert_eq!(
                root_of(&report, f.node).ordinary_completion(),
                Completion::SourceRejected
            );
            let finding = report
                .findings()
                .iter()
                .find(|finding| finding.code() == "R9000")
                .expect("the internal failure is reported");
            assert_eq!(finding.internal_function(), Some("f"));
        },
    );
}

#[test]
fn a_panic_path_that_owns_nothing_gives_up_is_accepted() {
    with_program(
        "a_panic_path_that_owns_nothing_gives_up_is_accepted",
        PANIC_PATH,
        |_graph, typed, module| {
            let f = declaration(module, "f");
            let report = graph(typed);
            assert_eq!(
                root_of(&report, f.node).ordinary_completion(),
                Completion::Checked
            );
            assert!(
                report
                    .findings()
                    .iter()
                    .all(|finding| finding.code() != "R9000"),
                "no internal failure: {:?}",
                report.findings()
            );
        },
    );
}

#[test]
fn a_never_call_path_that_gives_up_is_accepted() {
    with_program(
        "a_never_call_path_that_gives_up_is_accepted",
        NEVER_PATH,
        |_graph, typed, module| {
            let f = declaration(module, "f");
            let report = graph(typed);
            assert_eq!(
                root_of(&report, f.node).ordinary_completion(),
                Completion::Checked
            );
            assert!(
                report
                    .findings()
                    .iter()
                    .all(|finding| finding.code() != "R9000"),
                "no internal failure: {:?}",
                report.findings()
            );
        },
    );
}

#[test]
fn a_dead_arm_lowered_to_a_sink_is_accepted() {
    with_program(
        "a_dead_arm_lowered_to_a_sink_is_accepted",
        DEAD_ARM,
        |_graph, typed, module| {
            let f = declaration(module, "f");
            let report = graph(typed);
            assert_eq!(
                root_of(&report, f.node).ordinary_completion(),
                Completion::Checked
            );
            assert!(
                report
                    .findings()
                    .iter()
                    .all(|finding| finding.code() != "R9000"),
                "no internal failure: {:?}",
                report.findings()
            );
        },
    );
}

#[test]
fn a_forgotten_cleanup_on_a_path_returning_beside_a_panic_path_is_caught() {
    with_program(
        "a_forgotten_cleanup_on_a_path_returning_beside_a_panic_path_is_caught",
        MERGE,
        |_graph, typed, module| {
            drop_an_owned_cleanup();
            let report = body_report(typed, module, "f");
            let finding = internal(&report);
            assert_eq!(finding.internal_function(), Some("f"));
        },
    );
}

#[test]
fn the_reachability_pass_is_charged_per_block_and_edge() {
    fn sized(count: usize) -> String {
        let parameters: Vec<String> = (0..count).map(|i| format!("b{i}: bool")).collect();
        let mut body = String::new();
        for i in 0..count {
            body.push_str(&format!("if (b{i}) {{}} "));
        }
        format!(
            "function f{count}({}): void {{ let s = \"x\"; {body}}}\n",
            parameters.join(", "),
            count = count
        )
    }
    with_program(
        "the_reachability_pass_is_charged_per_block_and_edge",
        &format!("{}{}{}", sized(8), sized(9), sized(10)),
        |_graph, typed, module| {
            drop_an_owned_cleanup();
            let mut work = [0usize; 3];
            for (index, count) in [8usize, 9, 10].into_iter().enumerate() {
                let report = body_report(typed, module, &format!("f{count}"));
                assert_eq!(report.completion(), Completion::SourceRejected, "f{count}");
                work[index] = report.statistics().work;
            }
            assert!(
                work[1] > work[0] && work[2] > work[1],
                "the pass is charged per block and edge the program adds (work {} {} {})",
                work[0],
                work[1],
                work[2]
            );
        },
    );
}

#[test]
fn a_call_that_diverges_on_one_path_and_returns_normally_is_crossed() {
    with_program(
        "a_call_that_diverges_on_one_path_and_returns_normally_is_crossed",
        MIXED_CALL,
        |_graph, typed, module| {
            let f = declaration(module, "f");
            let report = graph(typed);
            let mir = root_of(&report, f.node)
                .ordinary_mir()
                .expect("the function lowers to MIR");
            let call = mir
                .blocks
                .iter()
                .position(|block| matches!(block.operation, Operation::Call { .. }))
                .expect("the body holds a call");
            let end = mir
                .blocks
                .iter()
                .rposition(|block| matches!(block.terminator, Terminator::Return))
                .expect("the body ends");
            let site = mir.blocks[call].site;
            for (normal, crossed) in [(true, true), (false, false)] {
                let fact = NodeFacts {
                    site,
                    kind: NodeFactKind::Statement,
                    flow: Flow {
                        normal,
                        diverges: true,
                        ..Flow::default()
                    },
                    callable: None,
                };
                let nodes = BTreeMap::from([(site.node, &fact)]);
                let mut budget = Budget {
                    limits: AnalysisLimits::default(),
                    statistics: Statistics::default(),
                };
                let Ok(reached) = ends_reached(
                    &mir.blocks,
                    mir.entry,
                    &BuildFacts::Local(nodes),
                    &mut budget,
                ) else {
                    panic!("the reachability pass finishes");
                };
                assert_eq!(
                    reached[end],
                    crossed,
                    "the block after the call is {} crossed when its facts carry diverges and normal={normal}",
                    if crossed { "" } else { "not" }
                );
            }
        },
    );
}

#[test]
fn an_unreached_function_with_a_forgotten_cleanup_is_an_internal_failure() {
    with_program(
        "an_unreached_function_with_a_forgotten_cleanup_is_an_internal_failure",
        UNREACHED,
        |_graph, typed, module| {
            drop_an_owned_cleanup();
            let report = body_report(typed, module, "unused");
            let finding = internal(&report);
            assert_eq!(finding.internal_function(), Some("unused"));
            let graph = graph(typed);
            let unused = declaration(module, "unused");
            assert_eq!(
                root_of(&graph, unused.node).ordinary_completion(),
                Completion::SourceRejected
            );
            assert!(
                graph
                    .findings()
                    .iter()
                    .any(|finding| finding.code() == "R9000"),
                "an unreached function gives R9000, never only the R0702 warning: {:?}",
                graph.findings()
            );
        },
    );
}

macro_rules! owned_kind_test {
    ($name:ident, $source:expr, $expected:expr) => {
        #[test]
        fn $name() {
            with_program(stringify!($name), $source, |_graph, typed, module| {
                drop_an_owned_cleanup();
                let report = body_report(typed, module, "f");
                let finding = internal(&report);
                assert_eq!(
                    finding.site.span.bytes(),
                    $expected,
                    "{}",
                    stringify!($name)
                );
            });
        }
    };
}

owned_kind_test!(
    an_owned_option_payload_with_a_forgotten_cleanup_is_an_internal_failure,
    "import std::option::Option;\nfunction f(): void { let o = Option.Some(\"x\"); }\n",
    b"o"
);

owned_kind_test!(
    an_owned_i32_list_with_a_forgotten_cleanup_is_an_internal_failure,
    "import std::collection::List;\nfunction f(source: List<i32>): void { }\n",
    b"source: List<i32>"
);

owned_kind_test!(
    an_owned_i32_list_iteration_with_a_forgotten_cleanup_is_an_internal_failure,
    "import std::collection::List;\nfunction f(source: List<i32>): void { for (let item of source) { return; } }\n",
    b"for (let item of source) { return; }"
);

owned_kind_test!(
    an_owned_text_list_iteration_with_a_forgotten_cleanup_is_an_internal_failure,
    "import std::collection::List;\nfunction f(source: List<string>): void { for (let item of source) { return; } }\n",
    b"for (let item of source) { return; }"
);

owned_kind_test!(
    a_record_with_a_disposer_and_a_forgotten_cleanup_is_an_internal_failure,
    "import std::core::dispose as release;\ntype Note = { a: i32; }\nimplement release(value: Note): void { let _ = value.a; }\nfunction f(n: Note): void { }\n",
    b"n: Note"
);

fn scratch_graph_probe(name: &str, source: &str, hook: bool) {
    with_program(name, source, |_graph, typed, _module| {
        if hook {
            drop_an_owned_cleanup();
        }
        let report = graph(typed);
        use std::io::Write;
        let mut line = format!("SCRATCH {name}:\n");
        for root in report.roots() {
            line.push_str(&format!(
                "  root {:?} completion={:?}\n",
                root.site().span.bytes(),
                root.ordinary_completion()
            ));
        }
        for finding in report.findings() {
            line.push_str(&format!(
                "  finding code={} site={:?} internal_function={:?}\n",
                finding.code(),
                finding.site.span.bytes(),
                finding.internal_function()
            ));
        }
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("/Users/reilley/.t3/evidence/rill/ci-21t5p/outputs/scratch2.txt")
            .unwrap()
            .write_all(line.as_bytes())
            .unwrap();
    });
}

macro_rules! scratch2 {
    ($name:ident, $source:expr) => {
        #[test]
        fn $name() {
            scratch_graph_probe(stringify!($name), $source, true);
        }
    };
    ($name:ident, $source:expr, nohook) => {
        #[test]
        fn $name() {
            scratch_graph_probe(stringify!($name), $source, false);
        }
    };
}

scratch2!(
    scratch_guard_alone,
    "import std::option::Option;\nimport std::panic;\nfunction first(flag: bool): Option<bool> { return Option.Some(true); }\nfunction f(): void { guard let v = first(true) else { panic(\"no\"); } }\n"
);

fn scratch_diag3(name: &str, source: &str) {
    with_program(name, source, |_graph, typed, _module| {
        let report = graph(typed);
        use std::io::Write;
        let mut line = format!("SCRATCH {name}:\n");
        for finding in report.findings() {
            line.push_str(&format!(
                "  finding code={} site={:?} internal_function={:?}\n",
                finding.code(),
                String::from_utf8_lossy(finding.site.span.bytes())
                    .as_bytes()
                    .to_vec(),
                finding.internal_function()
            ));
        }
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("/Users/reilley/.t3/evidence/rill/ci-21t5p/outputs/scratch3.txt")
            .unwrap()
            .write_all(line.as_bytes())
            .unwrap();
    });
}

fn scratch_tolerant(name: &str, source: &str) {
    if let Some(root) = probe_root() {
        let graph = loader::load_installed(InstalledRequest {
            entry: root.join("main.rill"),
            target: env!("RILL_ANALYSIS_TARGET").into(),
            options: Default::default(),
            test_mode: false,
            limits: Default::default(),
        })
        .unwrap();
        let typed = analyze_typed(&graph, AnalysisLimits::default());
        use std::io::Write;
        let mut line = format!("SCRATCH {name}: ");
        drop_an_owned_cleanup();
        let Some(typed) = typed.finished() else {
            line.push_str("typed=ResourceLimit\n");
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open("/Users/reilley/.t3/evidence/rill/ci-21t5p/outputs/scratch3.txt")
                .unwrap()
                .write_all(line.as_bytes())
                .unwrap();
            return;
        };
        let completion = typed.completion();
        let has_receipt = typed.receipt().is_some();
        line.push_str(&format!("typed={completion:?} receipt={has_receipt}\n"));
        if has_receipt {
            let report = crate::analysis::ownership::analyze_ownership(
                &typed.receipt().expect("a receipt"),
                AnalysisLimits::default(),
            )
            .expect_finished("the graph analysis finishes");
            for finding in report.findings() {
                line.push_str(&format!(
                    "  finding code={} internal_function={:?}\n",
                    finding.code(),
                    finding.internal_function()
                ));
            }
        }
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("/Users/reilley/.t3/evidence/rill/ci-21t5p/outputs/scratch3.txt")
            .unwrap()
            .write_all(line.as_bytes())
            .unwrap();
        return;
    }
    installed_probe(module_path!(), name, source);
}

const PRELUDE: &str = "import std::{List, Result, Err};\nimport std::channel::{Receiver, Sender};\nimport std::convert::{into, tryInto};\nimport std::error::formatError;\nimport std::iter::iterate;\nimport std::mutex::LockGuard;\nimport std::number::ParseError;\nimport std::option::{Option, map as mapOption};\nimport std::result::{isOk, map as mapResult};\nimport std::shared::Shared;\n";

#[test]
fn scratch_fresh_full() {
    scratch_tolerant(
        "scratch_fresh_full",
        &format!(
            "{}import std::result::Err as fail;\nfunction exportErr(): Result<bool, i32> {{ let value: Result<bool, i32> = fail<bool, i32>(7i32); return value; }}\nexportErr();\n",
            PRELUDE
        ),
    );
}

#[test]
fn scratch_closure_own() {
    scratch_tolerant(
        "scratch_closure_own",
        "function f(): void { let text = \"x\"; let job: once () => string = () => text; let _ = job; }\n",
    );
}

#[test]
fn scratch_closure_called() {
    scratch_tolerant(
        "scratch_closure_called",
        "function f(): void { let text = \"x\"; let job: once () => string = () => text; let _ = job(); }\n",
    );
}

#[test]
fn scratch_expect_pick() {
    scratch_tolerant(
        "scratch_expect_pick",
        "function pick(): string { return \"x\"; }\nexpect pick();\n",
    );
}

#[test]
fn a_panic_block_is_not_crossed_by_the_reachability_pass() {
    with_program(
        "a_panic_block_is_not_crossed_by_the_reachability_pass",
        "function f(): void { }\n",
        |_graph, typed, module| {
            let f = declaration(module, "f");
            let report = graph(typed);
            let mir = root_of(&report, f.node)
                .ordinary_mir()
                .expect("the function lowers to MIR");
            let site = mir.blocks[0].site;
            let place = Place {
                root: site,
                path: PlaceSteps::of(Vec::new()),
            };
            let blocks = vec![
                Block {
                    site,
                    operation: Operation::Panic { message: place },
                    terminator: Terminator::Goto(1),
                    fresh_result_storage: None,
                },
                Block {
                    site,
                    operation: Operation::None,
                    terminator: Terminator::Return,
                    fresh_result_storage: None,
                },
            ];
            let facts = BuildFacts::Local(BTreeMap::new());
            let mut budget = Budget {
                limits: AnalysisLimits::default(),
                statistics: Statistics::default(),
            };
            let Ok(reached) = ends_reached(&blocks, 0, &facts, &mut budget) else {
                panic!("the reachability pass finishes");
            };
            assert!(
                !reached[1],
                "a panic block is marked reached but not crossed"
            );
        },
    );
}

owned_kind_test!(
    a_owned_lock_guard_with_a_forgotten_cleanup_is_an_internal_failure,
    "import std::mutex::LockGuard;\nfunction f(owned: LockGuard<i32>): void { }\n",
    b"owned: LockGuard<i32>"
);

owned_kind_test!(
    a_owned_text_list_with_a_forgotten_cleanup_is_an_internal_failure,
    "import std::collection::List;\nfunction f(source: List<string>, b: bool): void { if (b) { return; } for (let item of source) { return; } }\n",
    b"source: List<string>"
);

owned_kind_test!(
    an_owned_option_text_list_with_a_forgotten_cleanup_is_an_internal_failure,
    "import std::collection::List;\nimport std::option::Option;\nfunction f(source: List<Option<string>>, b: bool): void { if (b) { return; } for (let item of source) { return; } }\n",
    b"source: List<Option<string>>"
);

owned_kind_test!(
    scratch_bytes_body_report,
    "import std::bytes::Bytes;\nimport std::collection::List;\nfunction f(source: List<Bytes>): void { }\n",
    b"source: List<Bytes>"
);
