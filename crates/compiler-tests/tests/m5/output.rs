use super::*;
use compiler::analysis::ownership::{
    GraphReport, Place, RootReport, analyze_ownership, lower_root,
};
use compiler::analysis::scalars::BodyOwner;

const HELLO_WORLD: &str = "import std::log;\n\nlog(\"hello world\");\n";

pub(super) fn program(
    test: &str,
    source: &str,
    verify: impl Fn(&loader::Graph, &TypedReceipt<'_, '_>),
) {
    programs(test, &[source], |_, graph, receipt| verify(graph, receipt));
}

pub(super) fn programs(
    test: &str,
    sources: &[&str],
    verify: impl Fn(usize, &loader::Graph, &TypedReceipt<'_, '_>),
) {
    installed(test, |request| {
        for (index, source) in sources.iter().enumerate() {
            fs::write(&request.entry, source).unwrap();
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
    String::from_utf8_lossy(place.root.span.bytes()).into_owned()
}

fn declaration(report: &GraphReport<'_>, id: &loader::DeclarationId) -> String {
    let root = report
        .roots()
        .iter()
        .find(|root| root.owner() == BodyOwner::Declaration(id))
        .unwrap();
    let source = String::from_utf8_lossy(root.site().span.bytes()).into_owned();
    source[..source.find(" {").unwrap()].to_owned()
}

pub(super) fn sequence(report: &GraphReport<'_>, mir: &Mir<'_>) -> Vec<String> {
    let blocks = straight_blocks(mir, mir.entry);
    let mut events = Vec::new();
    for block in blocks {
        match &block.operation {
            Operation::None => {}
            Operation::Initialize(place) => events.push(format!("init {}", text(place))),
            Operation::Borrow { source, holder, .. } => {
                events.push(format!("borrow {} in {}", text(source), text(holder)))
            }
            Operation::Move { from, into } => events.push(format!(
                "move {} into {}",
                text(from),
                text(into.as_ref().unwrap())
            )),
            Operation::Copy { from, into } => events.push(format!(
                "copy {} into {}",
                text(from),
                text(into.as_ref().unwrap())
            )),
            Operation::Call { callee: id, .. } => {
                events.push(format!("call {}", declaration(report, id)))
            }
            Operation::WriteLine { text: place } => {
                events.push(format!("write-line {}", text(place)))
            }
            Operation::Panic { message } => events.push(format!("panic {}", text(message))),
            Operation::BorrowStatic { holder, .. } => {
                events.push(format!("borrow-static in {}", text(holder)))
            }
            Operation::Reborrow { parent, holder, .. } => {
                events.push(format!("reborrow {} in {}", text(parent), text(holder)))
            }
            Operation::AppendText {
                target,
                text: source,
            } => events.push(format!("append {} to {}", text(source), text(target))),
            Operation::Cleanup(actions) => {
                for action in actions {
                    events.push(match action {
                        Obligation::EndStorage(place) => format!("end {}", text(place)),
                        Obligation::Drop(place) => format!("drop {}", text(place)),
                        other => panic!("unexpected cleanup {other:?}"),
                    });
                }
            }
            other => panic!("unexpected operation {:.80}", format!("{other:?}")),
        }
    }
    events
}

pub(super) fn startup<'a, 'g>(report: &'a GraphReport<'g>) -> &'a RootReport<'g> {
    report
        .roots()
        .iter()
        .find(|root| root.owner() == BodyOwner::Startup && root.site().module.path == "main.rill")
        .unwrap()
}

fn output_root<'a, 'g>(report: &'a GraphReport<'g>, prefix: &str) -> &'a RootReport<'g> {
    report
        .roots()
        .iter()
        .find(|root| {
            root.site().module.origin == Origin::Standard
                && root.site().module.path == "output.rill"
                && root.site().span.bytes().starts_with(prefix.as_bytes())
        })
        .unwrap()
}

#[test]
fn r01_r03_hello_world_moves_the_literal_into_log_and_startup_disposes_nothing() {
    program(
        "output::r01_r03_hello_world_moves_the_literal_into_log_and_startup_disposes_nothing",
        HELLO_WORLD,
        |_, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = startup(&report);
            assert_eq!(root.completion(), Completion::Checked);
            let mir = root.mir().unwrap();
            assert_eq!(
                sequence(&report, mir),
                [
                    "init \"hello world\"",
                    "call implement log(text: string): void",
                ]
            );
            assert_eq!(
                straight_blocks(mir, mir.entry).last().unwrap().terminator,
                Terminator::FinishStartup
            );
        },
    );
}

#[test]
fn the_hello_prototype_is_typed_checked_in_both_load_modes() {
    const HELLO: &str = include_str!("../../../../prototypes/00-hello.rill");
    installed(
        "output::the_hello_prototype_is_typed_checked_in_both_load_modes",
        |request| {
            fs::write(&request.entry, HELLO).unwrap();
            for test_mode in [false, true] {
                let graph = loader::load_installed(InstalledRequest {
                    test_mode,
                    ..request.clone()
                })
                .unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                assert_eq!(
                    typed.completion(),
                    compiler::analysis::typed::TypedCompletion::Checked,
                    "test_mode {test_mode}"
                );
            }
        },
    );
}

#[test]
fn r01_r03_a_borrowed_text_stays_owned_by_startup_and_is_dropped_by_it() {
    program(
        "output::r01_r03_a_borrowed_text_stays_owned_by_startup_and_is_dropped_by_it",
        "import std::log;\nlet s = \"x\";\nlog(&s);\n",
        |_, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = startup(&report);
            assert_eq!(root.completion(), Completion::Checked);
            assert_eq!(
                sequence(&report, root.mir().unwrap()),
                [
                    "init s",
                    "borrow s in &s",
                    "call implement log(text: &string): void",
                    "drop s",
                ]
            );
        },
    );
}

#[test]
fn r01_r03_a_moved_text_leaves_nothing_for_startup_to_drop() {
    program(
        "output::r01_r03_a_moved_text_leaves_nothing_for_startup_to_drop",
        "import std::log;\nlet s = \"x\";\nlog(s);\n",
        |_, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = startup(&report);
            assert_eq!(root.completion(), Completion::Checked);
            assert_eq!(
                sequence(&report, root.mir().unwrap()),
                [
                    "init s",
                    "move s into s",
                    "call implement log(text: string): void",
                ]
            );
        },
    );
}

#[test]
fn the_four_output_roots_lower_to_their_operations_in_order() {
    program(
        "output::the_four_output_roots_lower_to_their_operations_in_order",
        HELLO_WORLD,
        |_, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            for (prefix, expected) in [
                (
                    "implement log(text: string)",
                    vec![
                        "borrow text: string in &text",
                        "write-line &text",
                        "drop text: string",
                    ],
                ),
                (
                    "implement log(text: &string)",
                    vec![
                        "copy text: &string into text",
                        "write-line text",
                        "end text: &string",
                    ],
                ),
                (
                    "implement panic(message: string)",
                    vec![
                        "borrow message: string in &message",
                        "panic &message",
                        "drop message: string",
                    ],
                ),
                (
                    "implement panic(message: &string)",
                    vec![
                        "copy message: &string into message",
                        "panic message",
                        "end message: &string",
                    ],
                ),
            ] {
                let root = output_root(&report, prefix);
                assert_eq!(root.completion(), Completion::Checked, "{prefix}");
                assert!(root.dependencies().is_empty(), "{prefix}");
                assert_eq!(sequence(&report, root.mir().unwrap()), expected, "{prefix}");
            }
        },
    );
}

fn module_of<'g>(graph: &'g loader::Graph, key: &loader::ModuleKey) -> &'g loader::Module {
    graph.modules().iter().find(|m| m.key == *key).unwrap()
}

#[test]
fn the_log_string_root_sets_the_graph_depth() {
    program(
        "output::the_log_string_root_sets_the_graph_depth",
        HELLO_WORLD,
        |graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let mut depths = Vec::new();
            for prefix in [
                "implement log(text: string)",
                "implement log(text: &string)",
                "implement panic(message: string)",
                "implement panic(message: &string)",
            ] {
                let root = output_root(&report, prefix);
                let module = module_of(graph, root.site().module);
                let targeted = lower_root(receipt, module, root.owner(), AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the root lowering finishes");
                assert_eq!(targeted.completion(), Completion::Checked, "{prefix}");
                depths.push((prefix, targeted.statistics().max_depth));
            }
            let deepest = depths.iter().map(|(_, depth)| *depth).max().unwrap();
            assert_eq!(report.statistics().max_depth, deepest);
            assert_eq!(
                depths
                    .iter()
                    .find(|(prefix, _)| *prefix == "implement log(text: string)")
                    .unwrap()
                    .1,
                deepest
            );
        },
    );
}

fn startup_report<'g>(
    graph: &'g loader::Graph,
    receipt: &TypedReceipt<'_, 'g>,
) -> (
    &'g loader::Module,
    compiler::analysis::ownership::Report<'g>,
) {
    let module = graph
        .modules()
        .iter()
        .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
        .unwrap();
    let report = lower_root(
        receipt,
        module,
        BodyOwner::Startup,
        AnalysisLimits::default(),
    )
    .unwrap()
    .expect_finished("the root lowering finishes");
    (module, report)
}

const SIBLINGS: [(&str, &str, &str); 7] = [
    (
        "piped",
        "import std::log;\n\"x\" |> log();\n",
        "\"x\" |> log()",
    ),
    (
        "piped group",
        "import std::log;\n(\"x\") |> log();\n",
        "(\"x\") |> log()",
    ),
    (
        "piped scope",
        "import std::log;\n{ \"x\" |> log(); }\n",
        "\"x\" |> log()",
    ),
    (
        "piped panic",
        "import std::panic;\n\"x\" |> panic();\n",
        "\"x\" |> panic()",
    ),
    (
        "piped panic group",
        "import std::panic;\n(\"x\") |> panic();\n",
        "(\"x\") |> panic()",
    ),
    (
        "piped panic scope",
        "import std::panic;\n{ \"x\" |> panic(); }\n",
        "\"x\" |> panic()",
    ),
    (
        "panic bound",
        "import std::panic;\nlet s = \"x\";\nlet t = panic(&s);\n",
        "panic(&s)",
    ),
];

#[test]
fn unsupported_output_siblings_stay_incomplete_at_their_call() {
    let sources: Vec<String> = SIBLINGS
        .iter()
        .map(|(_, body, ..)| format!("{}\n{body}", super::IMPORTS))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "output::unsupported_output_siblings_stay_incomplete_at_their_call",
        &sources,
        |index, graph, receipt| {
            let (name, _, blocker) = SIBLINGS[index];
            let (_, report) = startup_report(graph, receipt);
            assert_eq!(report.completion(), Completion::Incomplete, "{name}");
            assert_eq!(
                report.blocked_at().unwrap().span.bytes(),
                blocker.as_bytes(),
                "{name}"
            );
            assert!(report.mir().is_none(), "{name}");
        },
    );
}

#[test]
fn the_diverging_scope_pays_more_of_the_divergence_walk_than_the_log_scope() {
    const NAMES: [&str; 4] = ["piped", "piped scope", "piped panic", "piped panic scope"];
    let rows: Vec<&(&str, &str, &str)> = SIBLINGS
        .iter()
        .filter(|row| NAMES.contains(&row.0))
        .collect();
    let sources: Vec<String> = rows
        .iter()
        .map(|(_, body, ..)| format!("{}\n{body}", super::IMPORTS))
        .collect();
    installed(
        "output::the_diverging_scope_pays_more_of_the_divergence_walk_than_the_log_scope",
        |request| {
            let mut costs: Vec<(String, usize, usize)> = Vec::new();
            for (index, source) in sources.iter().enumerate() {
                fs::write(&request.entry, source).unwrap();
                for test_mode in [false, true] {
                    let request = InstalledRequest {
                        test_mode,
                        ..request.clone()
                    };
                    let graph = loader::load_installed(request).unwrap();
                    let typed = analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes");
                    let receipt = typed.receipt().expect("typed receipt");
                    let (name, ..) = *rows[index];
                    let (_, report) = startup_report(&graph, &receipt);
                    costs.push((
                        format!("{name} test_mode={test_mode}"),
                        report.statistics().work,
                        report.statistics().entries,
                    ));
                }
            }
            let cost = |name: &str, test_mode: bool| -> (usize, usize) {
                let found = costs
                    .iter()
                    .find(|(row, ..)| row == &format!("{name} test_mode={test_mode}"))
                    .unwrap_or_else(|| {
                        panic!("no measured cost for {name} at test_mode {test_mode}")
                    });
                (found.1, found.2)
            };
            for test_mode in [false, true] {
                let context = format!("test_mode {test_mode}");
                let (bare_log_work, bare_log_entries) = cost("piped", test_mode);
                let (scoped_log_work, scoped_log_entries) = cost("piped scope", test_mode);
                let (bare_panic_work, bare_panic_entries) = cost("piped panic", test_mode);
                let (scoped_panic_work, scoped_panic_entries) =
                    cost("piped panic scope", test_mode);
                assert!(
                    scoped_log_work > bare_log_work && scoped_panic_work > bare_panic_work,
                    "{context}"
                );
                assert!(
                    scoped_log_entries > bare_log_entries
                        && scoped_panic_entries > bare_panic_entries,
                    "{context}"
                );
                assert!(
                    scoped_panic_work - bare_panic_work > scoped_log_work - bare_log_work,
                    "{context}"
                );
                assert!(
                    scoped_panic_entries - bare_panic_entries
                        > scoped_log_entries - bare_log_entries,
                    "{context}"
                );
            }
        },
    );
}

type Panic = (&'static str, &'static str, &'static [&'static str]);

const PANICS: [Panic; 4] = [
    (
        "panic",
        "import std::panic;\npanic(\"boom\");\n",
        &[
            "init \"boom\"",
            "call implement panic(message: string): never",
        ],
    ),
    (
        "panic group",
        "import std::panic;\npanic((\"boom\"));\n",
        &[
            "init (\"boom\")",
            "call implement panic(message: string): never",
        ],
    ),
    (
        "panic scope",
        "import std::panic;\n{ panic(\"boom\"); }\n",
        &[
            "init \"boom\"",
            "call implement panic(message: string): never",
        ],
    ),
    (
        "panic borrow",
        "import std::panic;\nlet s = \"x\";\npanic(&s);\n",
        &[
            "init s",
            "borrow s in &s",
            "call implement panic(message: &string): never",
        ],
    ),
];

#[test]
fn a_top_level_panic_call_ends_startup_at_the_call_with_no_cleanup() {
    let sources: Vec<String> = PANICS
        .iter()
        .map(|(_, body, ..)| format!("{}\n{body}", super::IMPORTS))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "output::a_top_level_panic_call_ends_startup_at_the_call_with_no_cleanup",
        &sources,
        |index, graph, receipt| {
            let (name, _, expected) = PANICS[index];
            let (_, targeted) = startup_report(graph, receipt);
            assert_eq!(targeted.completion(), Completion::Incomplete, "{name}");
            let blocked = targeted.blocked_at().unwrap();
            assert_eq!(blocked.module.path, "output.rill", "{name}");
            assert_eq!(
                blocked.span.bytes(),
                include_bytes!("../../../../stdlib/output.rill"),
                "{name}"
            );
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = startup(&report);
            assert_eq!(root.completion(), Completion::Checked, "{name}");
            let mir = root.mir().unwrap();
            assert_eq!(sequence(&report, mir), expected, "{name}");
            assert_eq!(
                straight_blocks(mir, mir.entry).last().unwrap().terminator,
                Terminator::FinishStartup,
                "{name}"
            );
        },
    );
}

const GROUPED: [(&str, &str); 6] = [
    ("literal", "import std::log;\nlog(\"x\");\n"),
    ("literal group", "import std::log;\nlog((\"x\"));\n"),
    ("literal scope", "import std::log;\n{ log(\"x\"); }\n"),
    ("borrow", "import std::log;\nlet s = \"x\";\nlog(&s);\n"),
    (
        "borrow groups",
        "import std::log;\nlet s = \"x\";\nlog(((&s)));\n",
    ),
    ("move", "import std::log;\nlet s = \"x\";\nlog(s);\n"),
];

#[test]
fn grouped_and_scoped_log_calls_add_depth_once_per_layer_and_keep_their_receipt() {
    let test =
        "output::grouped_and_scoped_log_calls_add_depth_once_per_layer_and_keep_their_receipt";
    installed(test, |request| {
        let mut depths: Vec<(&str, usize)> = Vec::new();
        for (name, body) in GROUPED {
            let source = format!("{}\n{body}", super::IMPORTS);
            fs::write(&request.entry, &source).unwrap();
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                let graph = loader::load_installed(request).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().expect("typed receipt");
                let (_, targeted) = startup_report(&graph, &receipt);
                assert_eq!(targeted.completion(), Completion::Incomplete, "{name}");
                assert_eq!(
                    targeted.blocked_at().unwrap().module.path,
                    "output.rill",
                    "{name}"
                );
                depths.push((name, targeted.statistics().max_depth));
                let report = analyze_ownership(&receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes");
                assert_eq!(startup(&report).completion(), Completion::Checked, "{name}");
            }
        }
        let depth = |label: &str| depths.iter().find(|(row, _)| *row == label).unwrap().1;
        assert_eq!(depth("literal group"), depth("literal") + 1);
        assert_eq!(depth("literal scope"), depth("literal") + 1);
        assert_eq!(depth("borrow groups"), depth("borrow") + 2);
    });
}

fn loads_output(graph: &loader::Graph) -> bool {
    graph
        .modules()
        .iter()
        .any(|m| m.key.origin == Origin::Standard && m.key.path == "output.rill")
}

#[test]
fn output_rill_loads_only_when_a_program_imports_log_or_panic() {
    const CASES: [(&str, bool); 9] = [
        ("", false),
        ("import std::{Result};\n", false),
        ("import std::{Option, Result};\n", false),
        ("import std::option;\n", false),
        ("import std::log;\n", true),
        ("import std::panic;\n", true),
        ("import std::{log, panic};\n", true),
        ("import std::{Result, log};\n", true),
        ("import std;\n", true),
    ];
    installed(
        "output::output_rill_loads_only_when_a_program_imports_log_or_panic",
        |request| {
            for (source, loads) in CASES {
                fs::write(&request.entry, source).unwrap();
                for test_mode in [false, true] {
                    let request = InstalledRequest {
                        test_mode,
                        ..request.clone()
                    };
                    let graph = loader::load_installed(request).unwrap();
                    assert_eq!(
                        loads_output(&graph),
                        loads,
                        "{source:?} test_mode {test_mode}"
                    );
                }
            }
        },
    );
}

#[test]
fn importing_log_adds_exactly_the_declarations_of_the_modules_it_loads() {
    installed(
        "output::importing_log_adds_exactly_the_declarations_of_the_modules_it_loads",
        |request| {
            fs::write(&request.entry, "").unwrap();
            let without = loader::load_installed(request.clone()).unwrap();
            fs::write(&request.entry, "import std::log;\n").unwrap();
            let graph = loader::load_installed(request).unwrap();
            let added: Vec<_> = graph
                .modules()
                .iter()
                .filter(|m| !without.modules().iter().any(|before| before.key == m.key))
                .collect();
            let paths: Vec<_> = added.iter().map(|m| m.key.path.as_str()).collect();
            assert_eq!(paths, ["output.rill", "std.rill"]);
            let declarations: usize = added.iter().map(|m| m.declarations.len()).sum();
            assert_eq!(
                graph.declaration_count() - without.declaration_count(),
                declarations
            );
        },
    );
}

const APPEND_IMPORTS: &str = "import std::log;\nimport std::string::append;\n";
const APPEND_HELLO: &str = "let mut s = \"Hello \";\nappend(&mut s, &\"Ada\");\nlog(&s);\n";

fn loads_string(graph: &loader::Graph) -> bool {
    graph
        .modules()
        .iter()
        .any(|m| m.key.origin == Origin::Standard && m.key.path == "string.rill")
}

#[test]
fn string_rill_holds_append_and_loads_only_when_a_program_imports_it() {
    const CASES: [(&str, bool, bool); 7] = [
        ("", false, false),
        ("import std::{Result};\n", false, false),
        ("import std::string::Utf8Error;\n", true, false),
        ("import std::log;\n", false, true),
        ("import std::{log, panic};\n", false, true),
        ("import std::string::append;\n", true, false),
        (
            "import std::log;\nimport std::string::append;\n",
            true,
            true,
        ),
    ];
    installed(
        "output::string_rill_holds_append_and_loads_only_when_a_program_imports_it",
        |request| {
            for (source, strings, outputs) in CASES {
                fs::write(&request.entry, source).unwrap();
                for test_mode in [false, true] {
                    let request = InstalledRequest {
                        test_mode,
                        ..request.clone()
                    };
                    let graph = loader::load_installed(request).unwrap();
                    assert_eq!(
                        loads_string(&graph),
                        strings,
                        "{source:?} test_mode {test_mode}"
                    );
                    assert_eq!(
                        loads_output(&graph),
                        outputs,
                        "{source:?} test_mode {test_mode}"
                    );
                }
            }
        },
    );
}

fn append_root<'a, 'g>(report: &'a GraphReport<'g>, prefix: &str) -> &'a RootReport<'g> {
    report
        .roots()
        .iter()
        .find(|root| {
            root.site().module.origin == Origin::Standard
                && root.site().module.path == "string.rill"
                && root.site().span.bytes().starts_with(prefix.as_bytes())
        })
        .unwrap()
}

#[test]
fn append_hello_lowers_to_an_exclusive_borrow_a_call_and_an_append() {
    program(
        "output::append_hello_lowers_to_an_exclusive_borrow_a_call_and_an_append",
        &format!("{APPEND_IMPORTS}{APPEND_HELLO}"),
        |_, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = startup(&report);
            assert_eq!(root.completion(), Completion::Checked);
            assert_eq!(
                sequence(&report, root.mir().unwrap()),
                [
                    "init s",
                    "borrow s in &mut s",
                    "borrow-static in &\"Ada\"",
                    "call function append(target: &mut string, text: &string): void",
                    "borrow s in &s",
                    "call implement log(text: &string): void",
                    "drop s",
                ]
            );
            let root = append_root(&report, "function append(");
            assert_eq!(root.completion(), Completion::Checked);
            assert!(root.dependencies().is_empty());
            assert_eq!(
                sequence(&report, root.mir().unwrap()),
                [
                    "reborrow target: &mut string in target",
                    "copy text: &string into text",
                    "append text to target",
                    "end text: &string",
                    "end target: &mut string",
                ]
            );
        },
    );
}

const AFTER_PANIC: [(&str, &str, &str, &[&str]); 8] = [
    (
        "feasible",
        "import std::{log, panic};\nlog(\"a\");\npanic(\"boom\");\n",
        "",
        &[
            "init \"a\"",
            "call implement log(text: string): void",
            "init \"boom\"",
            "call implement panic(message: string): never",
        ],
    ),
    (
        "feasible unsupported",
        "import std::{log, panic};\n\"x\" |> log();\npanic(\"boom\");\n",
        "\"x\" |> log()",
        &[],
    ),
    (
        "dead",
        "import std::{log, panic};\npanic(\"boom\");\nlog(\"after\");\n",
        "",
        &[
            "init \"boom\"",
            "call implement panic(message: string): never",
        ],
    ),
    (
        "dead unsupported pipe is not ownership-checked",
        "import std::{log, panic};\npanic(\"boom\");\n\"x\" |> log();\n",
        "",
        &[
            "init \"boom\"",
            "call implement panic(message: string): never",
        ],
    ),
    (
        "scoped dead",
        "import std::{log, panic};\n{ panic(\"boom\"); log(\"after\"); }\n",
        "",
        &[
            "init \"boom\"",
            "call implement panic(message: string): never",
        ],
    ),
    (
        "scoped dead unsupported pipe is not ownership-checked",
        "import std::{log, panic};\n{ panic(\"boom\"); \"x\" |> log(); }\n",
        "",
        &[
            "init \"boom\"",
            "call implement panic(message: string): never",
        ],
    ),
    (
        "pruned local",
        "import std::{log, panic};\npanic(\"boom\");\nlet s = \"after\";\nlog(&s);\n",
        "",
        &[
            "init \"boom\"",
            "call implement panic(message: string): never",
        ],
    ),
    (
        "pruned cleanup",
        "import std::{log, panic};\nlet s = \"x\";\nlet t = \"y\";\n{ log(&t); panic(&s); }\n",
        "",
        &[
            "init s",
            "init t",
            "borrow t in &t",
            "call implement log(text: &string): void",
            "borrow s in &s",
            "call implement panic(message: &string): never",
        ],
    ),
];

#[test]
fn code_after_a_panic_is_not_ownership_checked_and_grants_nothing() {
    let sources: Vec<&str> = AFTER_PANIC.iter().map(|row| row.1).collect();
    programs(
        "output::code_after_a_panic_is_not_ownership_checked_and_grants_nothing",
        &sources,
        |index, _, receipt| {
            let (name, source, blocker, expected) = AFTER_PANIC[index];
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = startup(&report);
            if blocker.is_empty() {
                assert_eq!(root.completion(), Completion::Checked, "{name}");
                assert!(report.findings().is_empty(), "{name}");
                assert_eq!(sequence(&report, root.mir().unwrap()), expected, "{name}");
                const PANIC: &str = "panic(\"boom\");";
                if let Some(at) = source.find(PANIC) {
                    let dead = at + PANIC.len();
                    for block in &root.mir().unwrap().blocks {
                        assert!(block.site.span.start() < dead, "{name}: MIR in dead code");
                    }
                }
                return;
            }
            assert_eq!(root.completion(), Completion::Incomplete, "{name}");
            assert_eq!(
                root.blocked_at().unwrap().span.bytes(),
                blocker.as_bytes(),
                "{name}"
            );
            assert!(root.mir().is_none(), "{name}");
        },
    );
}
