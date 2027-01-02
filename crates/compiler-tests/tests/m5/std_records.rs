use super::guards::{programs, root, trace};
use super::*;
use compiler::analysis::ownership::{analyze_ownership, lower_root};
use compiler::analysis::scalars::BodyOwner;
use compiler::analysis::typed::TypedCompletion;

const INPUTS: &str = "import std::env::{Inputs};\n";
const ENV_ERROR: &str = "import std::env::{EnvError};\n";
const BYTES: &str = "import std::bytes::{Bytes};\n";
const LIST_BYTES: &str = "import std::bytes::{Bytes};\nimport std::collection::{List};\n";
const LISTED: &str = "import std::bytes::{Bytes};\nimport std::collection::{List};\ntype Listed = { arguments: List<Bytes>; };\n";

struct Row {
    name: &'static str,
    imports: &'static str,
    body: &'static str,
    root: &'static str,
    trace: &'static [&'static str],
}

fn source(row: &Row) -> String {
    format!("{}{}", row.imports, row.body)
}

fn check(rows: &'static [Row], test: &str) {
    let sources: Vec<String> = rows.iter().map(source).collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(test, &sources, |index, graph, receipt| {
        let row = &rows[index];
        let report = analyze_ownership(receipt, AnalysisLimits::default())
            .expect_finished("the ownership run finishes");
        let root = root(graph, &report, row.root);
        assert_eq!(root.completion(), Completion::Checked, "{}", row.name);
        assert_eq!(
            trace(&report, root.mir().unwrap()),
            row.trace,
            "{}",
            row.name
        );
    });
}

const HELD: [Row; 22] = [
    Row {
        name: "inputs_param",
        imports: INPUTS,
        body: "function g(value: Inputs): void {}",
        root: "g",
        trace: &[
            "0: cleanup [dispose list value: Inputs.arguments; end value: Inputs]",
            "1: none",
            "return",
        ],
    },
    Row {
        name: "inputs_local",
        imports: INPUTS,
        body: "function g(value: Inputs): void { let held = value; }",
        root: "g",
        trace: &[
            "0: move value: Inputs into held",
            "1: cleanup [dispose list held.arguments; end held]",
            "2: cleanup []",
            "3: none",
            "return",
        ],
    },
    Row {
        name: "inputs_moved",
        imports: INPUTS,
        body: "function take(value: Inputs): void {} function g(value: Inputs): void { take(value); }",
        root: "g",
        trace: &[
            "0: move value: Inputs into value",
            "1: call function take(value: Inputs): void",
            "2: none",
            "3: cleanup []",
            "4: none",
            "return",
        ],
    },
    Row {
        name: "inputs_grouped",
        imports: INPUTS,
        body: "function take(value: Inputs): void {} function g(value: Inputs): void { take((value)); }",
        root: "g",
        trace: &[
            "0: move value: Inputs into (value)",
            "1: call function take(value: Inputs): void",
            "2: none",
            "3: cleanup []",
            "4: none",
            "return",
        ],
    },
    Row {
        name: "env_error_param",
        imports: ENV_ERROR,
        body: "function g(value: EnvError): void {}",
        root: "g",
        trace: &[
            "0: cleanup [end value: EnvError.kind; end value: EnvError]",
            "1: none",
            "return",
        ],
    },
    Row {
        name: "env_error_local",
        imports: ENV_ERROR,
        body: "function g(value: EnvError): void { let held = value; }",
        root: "g",
        trace: &[
            "0: copy value: EnvError into held",
            "1: cleanup [end held.kind; end held]",
            "2: cleanup [end value: EnvError.kind; end value: EnvError]",
            "3: none",
            "return",
        ],
    },
    Row {
        name: "env_error_moved",
        imports: ENV_ERROR,
        body: "function take(value: EnvError): void {} function g(value: EnvError): void { take(value); }",
        root: "g",
        trace: &[
            "0: copy value: EnvError into value",
            "1: call function take(value: EnvError): void",
            "2: none",
            "3: cleanup [end value: EnvError.kind; end value: EnvError]",
            "4: none",
            "return",
        ],
    },
    Row {
        name: "env_error_grouped",
        imports: ENV_ERROR,
        body: "function take(value: EnvError): void {} function g(value: EnvError): void { take((value)); }",
        root: "g",
        trace: &[
            "0: copy value: EnvError into (value)",
            "1: call function take(value: EnvError): void",
            "2: none",
            "3: cleanup [end value: EnvError.kind; end value: EnvError]",
            "4: none",
            "return",
        ],
    },
    Row {
        name: "listed_param",
        imports: LISTED,
        body: "function g(value: Listed): void {}",
        root: "g",
        trace: &[
            "0: cleanup [dispose list value: Listed.arguments; end value: Listed]",
            "1: none",
            "return",
        ],
    },
    Row {
        name: "listed_local",
        imports: LISTED,
        body: "function g(value: Listed): void { let held = value; }",
        root: "g",
        trace: &[
            "0: move value: Listed into held",
            "1: cleanup [dispose list held.arguments; end held]",
            "2: cleanup []",
            "3: none",
            "return",
        ],
    },
    Row {
        name: "listed_moved",
        imports: LISTED,
        body: "function take(value: Listed): void {} function g(value: Listed): void { take(value); }",
        root: "g",
        trace: &[
            "0: move value: Listed into value",
            "1: call function take(value: Listed): void",
            "2: none",
            "3: cleanup []",
            "4: none",
            "return",
        ],
    },
    Row {
        name: "listed_grouped",
        imports: LISTED,
        body: "function take(value: Listed): void {} function g(value: Listed): void { take((value)); }",
        root: "g",
        trace: &[
            "0: move value: Listed into (value)",
            "1: call function take(value: Listed): void",
            "2: none",
            "3: cleanup []",
            "4: none",
            "return",
        ],
    },
    Row {
        name: "bytes_param",
        imports: BYTES,
        body: "function g(value: Bytes): void {}",
        root: "g",
        trace: &["0: cleanup [drop value: Bytes]", "1: none", "return"],
    },
    Row {
        name: "bytes_local",
        imports: BYTES,
        body: "function g(value: Bytes): void { let held = value; }",
        root: "g",
        trace: &[
            "0: move value: Bytes into held",
            "1: cleanup [drop held]",
            "2: cleanup []",
            "3: none",
            "return",
        ],
    },
    Row {
        name: "bytes_moved",
        imports: BYTES,
        body: "function take(value: Bytes): void {} function g(value: Bytes): void { take(value); }",
        root: "g",
        trace: &[
            "0: move value: Bytes into value",
            "1: call function take(value: Bytes): void",
            "2: none",
            "3: cleanup []",
            "4: none",
            "return",
        ],
    },
    Row {
        name: "bytes_grouped",
        imports: BYTES,
        body: "function take(value: Bytes): void {} function g(value: Bytes): void { take((value)); }",
        root: "g",
        trace: &[
            "0: move value: Bytes into (value)",
            "1: call function take(value: Bytes): void",
            "2: none",
            "3: cleanup []",
            "4: none",
            "return",
        ],
    },
    Row {
        name: "list_bytes_param",
        imports: LIST_BYTES,
        body: "function g(value: List<Bytes>): void {}",
        root: "g",
        trace: &[
            "0: cleanup [dispose list value: List<Bytes>]",
            "1: none",
            "return",
        ],
    },
    Row {
        name: "list_bytes_local",
        imports: LIST_BYTES,
        body: "function g(value: List<Bytes>): void { let held = value; }",
        root: "g",
        trace: &[
            "0: move value: List<Bytes> into held",
            "1: cleanup [dispose list held]",
            "2: cleanup []",
            "3: none",
            "return",
        ],
    },
    Row {
        name: "list_bytes_moved",
        imports: LIST_BYTES,
        body: "function take(value: List<Bytes>): void {} function g(value: List<Bytes>): void { take(value); }",
        root: "g",
        trace: &[
            "0: move value: List<Bytes> into value",
            "1: call function take(value: List<Bytes>): void",
            "2: none",
            "3: cleanup []",
            "4: none",
            "return",
        ],
    },
    Row {
        name: "list_bytes_grouped",
        imports: LIST_BYTES,
        body: "function take(value: List<Bytes>): void {} function g(value: List<Bytes>): void { take((value)); }",
        root: "g",
        trace: &[
            "0: move value: List<Bytes> into (value)",
            "1: call function take(value: List<Bytes>): void",
            "2: none",
            "3: cleanup []",
            "4: none",
            "return",
        ],
    },
    Row {
        name: "env_error_copied",
        imports: ENV_ERROR,
        body: "function take(value: EnvError): void {} function g(value: EnvError): void { take(value); take(value); }",
        root: "g",
        trace: &[
            "0: copy value: EnvError into value",
            "1: call function take(value: EnvError): void",
            "2: none",
            "3: copy value: EnvError into value",
            "4: call function take(value: EnvError): void",
            "5: none",
            "6: cleanup [end value: EnvError.kind; end value: EnvError]",
            "7: none",
            "return",
        ],
    },
    Row {
        name: "never_field",
        imports: "",
        body: "type Void = { value: never; } function g(value: Void): void {}",
        root: "g",
        trace: &[
            "0: cleanup [end value: Void.value; end value: Void]",
            "1: none",
            "return",
        ],
    },
];

#[test]
fn held_by_value() {
    check(&HELD, "std_records::held_by_value");
}

struct Rejection {
    name: &'static str,
    imports: &'static str,
    type_name: &'static str,
}

const REJECTIONS: [Rejection; 3] = [
    Rejection {
        name: "inputs",
        imports: INPUTS,
        type_name: "Inputs",
    },
    Rejection {
        name: "bytes",
        imports: BYTES,
        type_name: "Bytes",
    },
    Rejection {
        name: "list_bytes",
        imports: LIST_BYTES,
        type_name: "List<Bytes>",
    },
];

#[test]
fn a_moved_owner_is_unavailable_to_a_second_use() {
    let sources: Vec<String> = REJECTIONS
        .iter()
        .map(|row| {
            format!(
                "{}function take(value: {ty}): void {{}} function g(value: {ty}): void {{ take(value); take(value); }}",
                row.imports,
                ty = row.type_name
            )
        })
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "std_records::a_moved_owner_is_unavailable_to_a_second_use",
        &sources,
        |index, graph, receipt| {
            let row = &REJECTIONS[index];
            let text = &sources[index];
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            let id = &module
                .declarations
                .iter()
                .find(|d| d.name.as_deref() == Some("g"))
                .unwrap()
                .id;
            let report = lower_body(receipt, module, id, AnalysisLimits::default())
                .unwrap()
                .expect_finished("the body lowering finishes");
            assert_eq!(
                report.completion(),
                Completion::SourceRejected,
                "{}",
                row.name
            );
            assert!(report.mir().is_none() && report.blocked_at().is_none());
            let [finding] = report.findings() else {
                panic!("{}: {:?}", row.name, report.findings())
            };
            let full = format!("{}\n{text}", super::IMPORTS);
            let first = full.find("take(value); take(value)").unwrap() + "take(".len();
            let second = first + "value); take(".len();
            assert_eq!(finding.code(), "R0200", "{}", row.name);
            assert_eq!(finding.site.span.bytes(), b"value", "{}", row.name);
            assert_eq!(finding.site.span.start(), second, "{}", row.name);
            assert_eq!(finding.related.span.start(), first, "{}", row.name);
        },
    );
}

struct Sibling {
    name: &'static str,
    source: &'static str,
    blocker: &'static str,
}

const SIBLINGS: [Sibling; 9] = [
    Sibling {
        name: "option_string_field",
        source: "type Slotless = { value: Option<string>; } function g(value: Slotless): void {}",
        blocker: "value: Slotless",
    },
    Sibling {
        name: "uninhabited_enum_field",
        source: "enum Never {} type Slotless = { value: Never; } function g(value: Slotless): void {}",
        blocker: "value: Slotless",
    },
    Sibling {
        name: "bytes_shaped_record",
        source: "enum Storage {} type Lookalike = { storage: Storage; } function g(value: Lookalike): void {}",
        blocker: "value: Lookalike",
    },
    Sibling {
        name: "i32_list_field",
        source: "type Slotless = { values: List<i32>; } function g(value: Slotless): void {}",
        blocker: "value: Slotless",
    },
    Sibling {
        name: "text_list_field",
        source: "type Slotless = { values: List<string>; } function g(value: Slotless): void {}",
        blocker: "value: Slotless",
    },
    Sibling {
        name: "record_list_field",
        source: "type Point = { x: i32; } type Slotless = { values: List<Point>; } function g(value: Slotless): void {}",
        blocker: "value: Slotless",
    },
    Sibling {
        name: "record_list",
        source: "type Point = { x: i32; } function g(values: List<Point>): void {}",
        blocker: "values: List<Point>",
    },
    Sibling {
        name: "list_of_bytes_lists",
        source: "import std::bytes::{Bytes}; function g(values: List<List<Bytes>>): void {}",
        blocker: "values: List<List<Bytes>>",
    },
    Sibling {
        name: "option_list",
        source: "import std::bytes::{Bytes}; function g(values: List<Option<Bytes>>): void {}",
        blocker: "values: List<Option<Bytes>>",
    },
];

#[test]
fn unsupported_siblings_stay_incomplete_at_their_blocker() {
    let sources: Vec<&str> = SIBLINGS.iter().map(|row| row.source).collect();
    programs(
        "std_records::unsupported_siblings_stay_incomplete_at_their_blocker",
        &sources,
        |index, graph, receipt| {
            let row = &SIBLINGS[index];
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = root(graph, &report, "g");
            assert_eq!(root.completion(), Completion::Incomplete, "{}", row.name);
            assert!(root.mir().is_none(), "{}", row.name);
            assert_eq!(
                root.blocked_at().unwrap().span.bytes(),
                row.blocker.as_bytes(),
                "{}",
                row.name
            );
        },
    );
}

#[test]
fn an_admitted_enum_parameter_is_checked_with_mir() {
    programs(
        "std_records::an_admitted_enum_parameter_is_checked_with_mir",
        &["enum Shape { Round, Flat } function g(value: Shape): void {}"],
        |_index, graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = root(graph, &report, "g");
            assert_eq!(root.completion(), Completion::Checked);
            assert!(root.mir().is_some());
            assert!(root.blocked_at().is_none());
        },
    );
}

#[test]
fn an_admitted_option_record_parameter_is_checked_with_mir() {
    programs(
        "std_records::an_admitted_option_record_parameter_is_checked_with_mir",
        &["type Slotless = { value: Option<i32>; } function g(value: Slotless): void {}"],
        |_index, graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = root(graph, &report, "g");
            assert_eq!(root.completion(), Completion::Checked);
            assert!(root.mir().is_some());
            assert!(root.blocked_at().is_none());
        },
    );
}

#[test]
fn an_enum_whose_payload_record_holds_a_disposer_never_reaches_ownership() {
    programs(
        "std_records::an_enum_whose_payload_record_holds_a_disposer_never_reaches_ownership",
        &[
            "import std::core::dispose as release;\ntype Inner = { n: i32 };\nimplement release(value: Inner): void {}\ntype Outer = { inner: Inner };\nenum E { Hold(Outer), None }\nfunction g(value: E): void {}",
        ],
        |_index, graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = root(graph, &report, "g");
            assert_eq!(root.completion(), Completion::Incomplete);
            assert!(root.mir().is_none());
            assert_eq!(root.blocked_at().unwrap().span.bytes(), b"value: E",);
        },
    );
}

#[test]
fn a_fieldless_enum_with_a_custom_disposer_never_reaches_ownership() {
    installed(
        "std_records::a_fieldless_enum_with_a_custom_disposer_never_reaches_ownership",
        |request| {
            let source = "import std::core::dispose as release;\nenum Shape { Round, Flat }\nimplement release(value: Shape): void {}\ntype Holder = { shape: Shape; }\nfunction g(value: Holder): void {}";
            fs::write(&request.entry, format!("{}\n{source}", super::IMPORTS)).unwrap();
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
        },
    );
}

#[test]
fn the_standard_error_root_is_incomplete_at_the_message_blocker() {
    installed(
        "std_records::the_standard_error_root_is_incomplete_at_the_message_blocker",
        |request| {
            fs::write(&request.entry, format!("{}\n", super::IMPORTS)).unwrap();
            for test_mode in [false, true] {
                let graph = loader::load_installed(InstalledRequest {
                    test_mode,
                    ..request.clone()
                })
                .unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().unwrap();
                let module = graph
                    .modules()
                    .iter()
                    .find(|m| m.key.origin == Origin::Standard && m.key.path == "error.rill")
                    .unwrap();
                let declaration = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some("error"))
                    .unwrap();
                let owner = BodyOwner::Declaration(&declaration.id);
                let report = lower_root(&receipt, module, owner, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the root lowering finishes");
                assert_eq!(report.completion(), Completion::Incomplete);
                assert_eq!(report.blocked_at().unwrap().span.bytes(), b"message");
            }
        },
    );
}
