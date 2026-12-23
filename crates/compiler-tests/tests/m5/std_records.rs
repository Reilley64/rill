use super::guards::{Triple, assert_graph_caps, assert_targeted_caps, programs, root, trace};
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
    targeted: Triple,
    graph: Triple,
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
        assert_targeted_caps(receipt, graph, row.root, row.targeted);
        assert_graph_caps(receipt, &report, row.graph, row.name);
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
        targeted: (2310, 94, 1),
        graph: (195588, 5638, 5),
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
        targeted: (2792, 211, 3),
        graph: (196191, 5755, 5),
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
        targeted: (5190, 335, 5),
        graph: (197165, 5874, 5),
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
        targeted: (5198, 337, 6),
        graph: (197231, 5875, 6),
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
        targeted: (2299, 94, 1),
        graph: (195576, 5637, 5),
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
        targeted: (2776, 212, 3),
        graph: (196174, 5755, 5),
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
        targeted: (5162, 336, 5),
        graph: (197136, 5874, 5),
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
        targeted: (5170, 338, 6),
        graph: (197202, 5875, 6),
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
        targeted: (2285, 96, 1),
        graph: (190916, 5073, 5),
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
        targeted: (2767, 213, 3),
        graph: (191519, 5190, 5),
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
        targeted: (5140, 339, 5),
        graph: (192494, 5309, 5),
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
        targeted: (5148, 341, 6),
        graph: (192560, 5310, 6),
    },
    Row {
        name: "bytes_param",
        imports: BYTES,
        body: "function g(value: Bytes): void {}",
        root: "g",
        trace: &["0: cleanup [drop value: Bytes]", "1: none", "return"],
        targeted: (1920, 37, 1),
        graph: (190426, 5013, 5),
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
        targeted: (2019, 86, 3),
        graph: (190647, 5062, 5),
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
        targeted: (3974, 131, 5),
        graph: (191228, 5110, 5),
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
        targeted: (3982, 133, 6),
        graph: (191294, 5111, 6),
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
        targeted: (1915, 31, 1),
        graph: (190482, 5008, 5),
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
        targeted: (2013, 76, 3),
        graph: (190701, 5053, 5),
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
        targeted: (4015, 135, 5),
        graph: (191365, 5105, 5),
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
        targeted: (4023, 137, 6),
        graph: (191431, 5106, 6),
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
        targeted: (5797, 519, 5),
        graph: (198038, 6055, 5),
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
        targeted: (2272, 95, 1),
        graph: (190840, 5071, 5),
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
    targeted: Triple,
}

const REJECTIONS: [Rejection; 3] = [
    Rejection {
        name: "inputs",
        imports: INPUTS,
        type_name: "Inputs",
        targeted: (3298, 338, 5),
    },
    Rejection {
        name: "bytes",
        imports: BYTES,
        type_name: "Bytes",
        targeted: (2104, 131, 5),
    },
    Rejection {
        name: "list_bytes",
        imports: LIST_BYTES,
        type_name: "List<Bytes>",
        targeted: (2141, 133, 5),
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
            assert_targeted_caps(receipt, graph, "g", row.targeted);
        },
    );
}

struct Sibling {
    name: &'static str,
    source: &'static str,
    blocker: &'static str,
    targeted: Triple,
    graph: Triple,
}

const SIBLINGS: [Sibling; 11] = [
    Sibling {
        name: "option_field",
        source: "type Slotless = { value: Option<i32>; } function g(value: Slotless): void {}",
        blocker: "value: Slotless",
        targeted: (2221, 66, 1),
        graph: (190488, 4981, 5),
    },
    Sibling {
        name: "payload_enum_field",
        source: "enum Shape { Round(i32), Flat } type Slotless = { value: Shape; } function g(value: Slotless): void {}",
        blocker: "value: Slotless",
        targeted: (2213, 66, 1),
        graph: (190485, 4981, 5),
    },
    Sibling {
        name: "uninhabited_enum_field",
        source: "enum Never {} type Slotless = { value: Never; } function g(value: Slotless): void {}",
        blocker: "value: Slotless",
        targeted: (2211, 65, 1),
        graph: (190421, 4980, 5),
    },
    Sibling {
        name: "bytes_shaped_record",
        source: "enum Storage {} type Lookalike = { storage: Storage; } function g(value: Lookalike): void {}",
        blocker: "value: Lookalike",
        targeted: (2211, 65, 1),
        graph: (190421, 4980, 5),
    },
    Sibling {
        name: "bare_enum",
        source: "enum Shape { Round, Flat } function g(value: Shape): void {}",
        blocker: "value: Shape",
        targeted: (1855, 5, 0),
        graph: (190003, 4920, 5),
    },
    Sibling {
        name: "i32_list_field",
        source: "type Slotless = { values: List<i32>; } function g(value: Slotless): void {}",
        blocker: "value: Slotless",
        targeted: (2221, 66, 1),
        graph: (190488, 4981, 5),
    },
    Sibling {
        name: "text_list_field",
        source: "type Slotless = { values: List<string>; } function g(value: Slotless): void {}",
        blocker: "value: Slotless",
        targeted: (2213, 66, 1),
        graph: (190480, 4981, 5),
    },
    Sibling {
        name: "record_list_field",
        source: "type Point = { x: i32; } type Slotless = { values: List<Point>; } function g(value: Slotless): void {}",
        blocker: "value: Slotless",
        targeted: (2215, 67, 1),
        graph: (190546, 4982, 5),
    },
    Sibling {
        name: "record_list",
        source: "type Point = { x: i32; } function g(values: List<Point>): void {}",
        blocker: "values: List<Point>",
        targeted: (1859, 7, 0),
        graph: (190126, 4922, 5),
    },
    Sibling {
        name: "list_of_bytes_lists",
        source: "import std::bytes::{Bytes}; function g(values: List<List<Bytes>>): void {}",
        blocker: "values: List<List<Bytes>>",
        targeted: (1859, 7, 0),
        graph: (190123, 4922, 5),
    },
    Sibling {
        name: "option_list",
        source: "import std::bytes::{Bytes}; function g(values: List<Option<Bytes>>): void {}",
        blocker: "values: List<Option<Bytes>>",
        targeted: (1859, 7, 0),
        graph: (190123, 4922, 5),
    },
];

#[test]
fn unsupported_siblings_keep_their_parent_caps() {
    let sources: Vec<&str> = SIBLINGS.iter().map(|row| row.source).collect();
    programs(
        "std_records::unsupported_siblings_keep_their_parent_caps",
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
            assert_targeted_caps(receipt, graph, "g", row.targeted);
            let (work, entries, depth) = row.graph;
            let parent = analyze_ownership(
                receipt,
                AnalysisLimits {
                    max_work: work,
                    max_entries: entries,
                    max_depth: depth,
                },
            );
            crate::limit::assert_graph_limit(&parent);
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
fn the_standard_error_root_pins_its_blocker_and_its_targeted_triple() {
    installed(
        "std_records::the_standard_error_root_pins_its_blocker_and_its_targeted_triple",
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
                super::roots::assert_limits(&receipt, module, owner, &report, (2431, 279, 4));
                let old = lower_root(
                    &receipt,
                    module,
                    owner,
                    AnalysisLimits {
                        max_work: 2070,
                        max_entries: 218,
                        max_depth: 2,
                    },
                )
                .unwrap();
                crate::limit::assert_body_limit(&old);
            }
        },
    );
}
