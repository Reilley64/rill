use super::get_match::trace;
use super::guards::{programs, root};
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
            }
        },
    );
}

struct Row {
    name: &'static str,
    source: &'static str,
    root: &'static str,
    trace: &'static [&'static str],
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
        },
    );
}

#[test]
fn a_grouped_forwarded_call_adds_depth_and_nothing_else() {
    let row = |name| USER_ROWS.iter().find(|row| row.name == name).unwrap();
    let (bare, grouped) = (row("forward_user"), row("forward_group"));
    assert_eq!(bare.trace.len(), grouped.trace.len());
    let test = "forwarded_results::a_grouped_forwarded_call_adds_depth_and_nothing_else";
    installed(test, |request| {
        let mut depths: Vec<(&str, bool, usize, usize)> = Vec::new();
        for (name, source_row) in [("bare", bare), ("grouped", grouped)] {
            let source = user(source_row.source);
            fs::write(&request.entry, format!("{}\n{source}", super::IMPORTS)).unwrap();
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                let graph = loader::load_installed(request).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().expect("typed receipt");
                let report = analyze_ownership(&receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes");
                let found = root(&graph, &report, source_row.root);
                let module = graph
                    .modules()
                    .iter()
                    .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                    .unwrap();
                let targeted =
                    lower_root(&receipt, module, found.owner(), AnalysisLimits::default())
                        .unwrap()
                        .expect_finished("the root lowering finishes");
                depths.push((
                    name,
                    test_mode,
                    targeted.statistics().max_depth,
                    report.statistics().max_depth,
                ));
            }
        }
        for test_mode in [false, true] {
            let bare_row = depths
                .iter()
                .find(|(n, m, ..)| *n == "bare" && *m == test_mode)
                .unwrap();
            let grouped_row = depths
                .iter()
                .find(|(n, m, ..)| *n == "grouped" && *m == test_mode)
                .unwrap();
            assert_eq!(grouped_row.2, bare_row.2 + 1, "{test_mode}");
            assert_eq!(grouped_row.3, bare_row.3, "{test_mode}");
        }
    });
}

struct Sibling {
    name: &'static str,
    source: &'static str,
    root: &'static str,
    blocked: &'static str,
}

const SIBLINGS: [Sibling; 5] = [
    Sibling {
        name: "a held bridge result",
        source: "function run(): void { let held = inputs(); let _ = held; }",
        root: "run",
        blocked: "held",
    },
    Sibling {
        name: "a held bridge result returned",
        source: "function run(): Result<Inputs, EnvError> { let held = inputs(); return held; }",
        root: "run",
        blocked: "held",
    },
    Sibling {
        name: "a Result parameter returned",
        source: "function run(value: Result<Inputs, EnvError>): Result<Inputs, EnvError> { return value; }",
        root: "run",
        blocked: "value: Result<Inputs, EnvError>",
    },
    Sibling {
        name: "a selected family call forwarded",
        source: "function run(text: &string): Result<i32, ParseError> { return tryInto<i32>(text); }",
        root: "run",
        blocked: "tryInto<i32>(text)",
    },
    Sibling {
        name: "a bridge result held at startup",
        source: "let held = inputs(); let _ = held;",
        root: "startup",
        blocked: "held",
    },
];

#[test]
fn forwarding_siblings_keep_their_blockers() {
    let sources: Vec<String> = SIBLINGS.iter().map(|row| user(row.source)).collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "forwarded_results::forwarding_siblings_keep_their_blockers",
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
        },
    );
}
