use super::get_match::trace;
use super::guards::{Triple, assert_graph_caps, assert_targeted_caps, programs, root};
use super::roots::assert_limits;
use super::*;
use compiler::analysis::ownership::{
    GraphCompletion, GraphReport, RootReport, analyze_ownership, lower_root,
};

const ENV: &str =
    "import std::env::{inputs, args, Inputs, EnvError};\nimport std::collection::{List};\n";

fn env_root<'a, 'g>(report: &'a GraphReport<'g>, prefix: &str) -> &'a RootReport<'g> {
    report
        .roots()
        .iter()
        .find(|root| {
            root.site().module.path == "env.rill"
                && root.site().span.bytes().starts_with(prefix.as_bytes())
        })
        .unwrap()
}

fn lines(trace: &[&str]) -> Vec<String> {
    trace.iter().map(|line| (*line).to_owned()).collect()
}

struct StdRow {
    prefix: &'static str,
    trace: &'static [&'static str],
    targeted: Triple,
}

const STD_ROWS: [StdRow; 2] = [
    StdRow {
        prefix: "function inputs",
        trace: &[
            "0: call function captureInputs(): Result<Inputs, EnvError>",
            "1: export captureInputs()",
            "2: none",
            "return",
        ],
        targeted: (3071, 257, 3),
    },
    StdRow {
        prefix: "function args",
        trace: &[
            "0: copy inputs: &Inputs into inputs",
            "1: call function decodeArguments(inputs: &Inputs): Result<List<string>, EnvError>",
            "2: export decodeArguments(inputs)",
            "3: cleanup [end inputs: &Inputs]",
            "4: none",
            "return",
        ],
        targeted: (3192, 319, 5),
    },
];

#[test]
fn std_env_inputs_and_args_forward_their_bridge_results_as_ordered_sequences() {
    programs(
        "forwarded_results::std_env_inputs_and_args_forward_their_bridge_results_as_ordered_sequences",
        &[ENV],
        |_, graph, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let module = graph
                .modules()
                .iter()
                .find(|module| {
                    module.key.origin == Origin::Standard && module.key.path == "env.rill"
                })
                .unwrap();
            for row in &STD_ROWS {
                let found = env_root(&report, row.prefix);
                assert_eq!(found.completion(), Completion::Checked, "{}", row.prefix);
                assert_eq!(
                    trace(graph, &report, found.mir().unwrap()),
                    lines(row.trace),
                    "{}",
                    row.prefix
                );
                let targeted =
                    lower_root(receipt, module, found.owner(), AnalysisLimits::default())
                        .unwrap()
                        .expect_finished("the root lowering finishes");
                assert_eq!(targeted.completion(), Completion::Checked, "{}", row.prefix);
                assert_eq!(
                    trace(graph, &report, targeted.mir().unwrap()),
                    trace(graph, &report, found.mir().unwrap()),
                    "{}",
                    row.prefix
                );
                assert_limits(receipt, module, found.owner(), &targeted, row.targeted);
            }
            assert_graph_caps(receipt, &report, (194835, 5539, 5), "std env");
        },
    );
}

struct Row {
    name: &'static str,
    source: &'static str,
    root: &'static str,
    trace: &'static [&'static str],
    targeted: Triple,
    graph: Triple,
}

fn user(body: &str) -> String {
    format!("{ENV}{body}")
}

const USER_ROWS: [Row; 4] = [
    Row {
        name: "forward_std",
        source: "function a(): Result<Inputs, EnvError> { return inputs(); }",
        root: "a",
        trace: &[
            "0: call function inputs(): Result<Inputs, EnvError>",
            "1: export inputs()",
            "2: none",
            "return",
        ],
        targeted: (6161, 492, 3),
        graph: (196623, 5779, 5),
    },
    Row {
        name: "forward_user",
        source: "function a(): Result<Inputs, EnvError> { return inputs(); }\nfunction b(): Result<Inputs, EnvError> { return a(); }",
        root: "b",
        trace: &[
            "0: call function a(): Result<Inputs, EnvError>",
            "1: export a()",
            "2: none",
            "return",
        ],
        targeted: (9292, 741, 3),
        graph: (198417, 6019, 5),
    },
    Row {
        name: "forward_group",
        source: "function a(): Result<Inputs, EnvError> { return inputs(); }\nfunction b(): Result<Inputs, EnvError> { return (a()); }",
        root: "b",
        trace: &[
            "0: call function a(): Result<Inputs, EnvError>",
            "1: export (a())",
            "2: none",
            "return",
        ],
        targeted: (9301, 743, 4),
        graph: (198483, 6020, 5),
    },
    Row {
        name: "forward_args",
        source: "function a(source: &Inputs): Result<List<string>, EnvError> { return args(source); }",
        root: "a",
        trace: &[
            "0: copy source: &Inputs into source",
            "1: call function args(inputs: &Inputs): Result<List<string>, EnvError>",
            "2: export args(source)",
            "3: cleanup [end source: &Inputs]",
            "4: none",
            "return",
        ],
        targeted: (6415, 620, 5),
        graph: (196993, 5845, 5),
    },
];

#[test]
fn a_user_function_forwarding_a_result_reaches_checked_as_one_ordered_sequence() {
    let sources: Vec<String> = USER_ROWS.iter().map(|row| user(row.source)).collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "forwarded_results::a_user_function_forwarding_a_result_reaches_checked_as_one_ordered_sequence",
        &sources,
        |index, graph, receipt| {
            let row = &USER_ROWS[index];
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let found = root(graph, &report, row.root);
            assert_eq!(found.completion(), Completion::Checked, "{}", row.name);
            assert_eq!(
                trace(graph, &report, found.mir().unwrap()),
                lines(row.trace),
                "{}",
                row.name
            );
            assert_targeted_caps(receipt, graph, row.root, row.targeted);
            assert_graph_caps(receipt, &report, row.graph, row.name);
        },
    );
}

#[test]
fn a_grouped_forwarded_call_adds_depth_and_nothing_else() {
    let row = |name| USER_ROWS.iter().find(|row| row.name == name).unwrap();
    let (bare, grouped) = (row("forward_user"), row("forward_group"));
    assert_eq!(bare.trace.len(), grouped.trace.len());
    assert_eq!(grouped.targeted.2, bare.targeted.2 + 1);
    assert_eq!(grouped.graph.2, bare.graph.2);
}

struct Sibling {
    name: &'static str,
    source: &'static str,
    root: &'static str,
    blocked: &'static str,
    targeted: Triple,
    graph: Triple,
}

const SIBLINGS: [Sibling; 5] = [
    Sibling {
        name: "a held bridge result",
        source: "function run(): void { let held = inputs(); let _ = held; }",
        root: "run",
        blocked: "held",
        targeted: (1893, 8, 1),
        graph: (195351, 5551, 5),
    },
    Sibling {
        name: "a held bridge result returned",
        source: "function run(): Result<Inputs, EnvError> { let held = inputs(); return held; }",
        root: "run",
        blocked: "held",
        targeted: (1899, 11, 1),
        graph: (195537, 5554, 5),
    },
    Sibling {
        name: "a Result parameter returned",
        source: "function run(value: Result<Inputs, EnvError>): Result<Inputs, EnvError> { return value; }",
        root: "run",
        blocked: "value: Result<Inputs, EnvError>",
        targeted: (1897, 11, 0),
        graph: (195535, 5554, 5),
    },
    Sibling {
        name: "a selected family call forwarded",
        source: "function run(text: &string): Result<i32, ParseError> { return tryInto<i32>(text); }",
        root: "run",
        blocked: "tryInto<i32>(text)",
        targeted: (1911, 19, 2),
        graph: (195669, 5562, 5),
    },
    Sibling {
        name: "a bridge result held at startup",
        source: "let held = inputs(); let _ = held;",
        root: "startup",
        blocked: "held",
        targeted: (1894, 7, 1),
        graph: (195082, 5540, 5),
    },
];

#[test]
fn forwarding_siblings_keep_their_parent_caps_and_blockers() {
    let sources: Vec<String> = SIBLINGS.iter().map(|row| user(row.source)).collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "forwarded_results::forwarding_siblings_keep_their_parent_caps_and_blockers",
        &sources,
        |index, graph, receipt| {
            let sibling = &SIBLINGS[index];
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert_eq!(
                report.completion(),
                GraphCompletion::Incomplete,
                "{}",
                sibling.name
            );
            let blocked = root(graph, &report, sibling.root);
            assert_eq!(
                blocked.completion(),
                Completion::Incomplete,
                "{}",
                sibling.name
            );
            assert_eq!(
                blocked.blocked_at().unwrap().span.bytes(),
                sibling.blocked.as_bytes(),
                "{}",
                sibling.name
            );
            assert!(blocked.mir().is_none(), "{}", sibling.name);
            assert_targeted_caps(receipt, graph, sibling.root, sibling.targeted);
            assert_graph_caps(receipt, &report, sibling.graph, sibling.name);
        },
    );
}
