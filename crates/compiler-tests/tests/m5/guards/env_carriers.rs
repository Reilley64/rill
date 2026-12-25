use super::super::get_match::trace;
use super::*;
use compiler::analysis::ownership::GraphCompletion;

const HEAD: &str = "import std::{log, panic};
import std::env::{inputs, args, Inputs, EnvError};
import std::collection::{List, get as at};
import std::string::append;
import std::option::Option;
";

struct Row {
    name: &'static str,
    body: &'static str,
    root: &'static str,
    trace: &'static [&'static str],
}

fn source(row: &Row) -> String {
    format!("{HEAD}{}", row.body)
}

fn lines(trace: &[&str]) -> Vec<String> {
    trace.iter().map(|line| (*line).to_owned()).collect()
}

fn check(rows: &'static [Row], test: &str) {
    let sources: Vec<String> = rows.iter().map(source).collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(test, &sources, |index, graph, receipt| {
        let row = &rows[index];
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
    });
}

const ROWS: [Row; 6] = [
    Row {
        name: "hello",
        body: "guard let snapshot = inputs() else {
  panic(\"startup inputs are unavailable\");
}
guard let arguments = args(&snapshot) else {
  panic(\"an argument is not valid UTF-8\");
}

let name = match (at(&arguments, 1u64)) {
  Option.Some(given) => given,
  Option.None => &\"world\",
};

let mut greeting = \"Hello \";
append(&mut greeting, name);
log(&greeting);
",
        root: "startup",
        trace: &[
            "0: call function inputs(): Result<Inputs, EnvError>",
            "1: test inputs()",
            "yes:",
            "2: take success inputs() into snapshot",
            "3: borrow snapshot in &snapshot",
            "4: call function args(inputs: &Inputs): Result<List<string>, EnvError>",
            "5: test args(&snapshot)",
            "yes:",
            "6: take success args(&snapshot) into arguments",
            "7: borrow arguments in &arguments",
            "8: init 1u64",
            "9: call implement<T> get<&List<T>, u64, &T>(source: &List<T>, index: u64): Option<&T>",
            "10: test at(&arguments, 1u64)",
            "yes:",
            "11: take at(&arguments, 1u64) into given",
            "12: copy given into name",
            "13: none",
            "14: init greeting",
            "15: borrow exclusive greeting in &mut greeting",
            "16: copy name into name",
            "17: call function append(target: &mut string, text: &string): void",
            "18: none",
            "19: borrow greeting in &greeting",
            "20: call implement log(text: &string): void",
            "21: none",
            "22: cleanup [drop greeting; end name; dispose-list arguments; dispose list snapshot.arguments; end snapshot]",
            "23: none",
            "finish startup",
            "no:",
            "24: none",
            "25: borrow-static \"world\" in name",
            "26: init greeting",
            "27: borrow exclusive greeting in &mut greeting",
            "28: copy name into name",
            "29: call function append(target: &mut string, text: &string): void",
            "30: none",
            "31: borrow greeting in &greeting",
            "32: call implement log(text: &string): void",
            "33: none",
            "34: cleanup [drop greeting; end name; dispose-list arguments; dispose list snapshot.arguments; end snapshot]",
            "goto 23",
            "no:",
            "35: init \"an argument is not valid UTF-8\"",
            "36: call implement panic(message: string): never",
            "37: none",
            "finish startup",
            "no:",
            "38: init \"startup inputs are unavailable\"",
            "39: call implement panic(message: string): never",
            "40: none",
            "finish startup",
        ],
    },
    Row {
        name: "two_guards",
        body: "guard let snapshot = inputs() else { panic(\"startup inputs are unavailable\"); }
guard let arguments = args(&snapshot) else { panic(\"an argument is not valid UTF-8\"); }
",
        root: "startup",
        trace: &[
            "0: call function inputs(): Result<Inputs, EnvError>",
            "1: test inputs()",
            "yes:",
            "2: take success inputs() into snapshot",
            "3: borrow snapshot in &snapshot",
            "4: call function args(inputs: &Inputs): Result<List<string>, EnvError>",
            "5: test args(&snapshot)",
            "yes:",
            "6: take success args(&snapshot) into arguments",
            "7: cleanup [dispose-list arguments; dispose list snapshot.arguments; end snapshot]",
            "8: none",
            "finish startup",
            "no:",
            "9: init \"an argument is not valid UTF-8\"",
            "10: call implement panic(message: string): never",
            "11: none",
            "finish startup",
            "no:",
            "12: init \"startup inputs are unavailable\"",
            "13: call implement panic(message: string): never",
            "14: none",
            "finish startup",
        ],
    },
    Row {
        name: "grouped_operands",
        body: "guard let snapshot = (inputs()) else { panic(\"startup inputs are unavailable\"); }
guard let arguments = (args(&(snapshot))) else { panic(\"an argument is not valid UTF-8\"); }
",
        root: "startup",
        trace: &[
            "0: call function inputs(): Result<Inputs, EnvError>",
            "1: test inputs()",
            "yes:",
            "2: take success inputs() into snapshot",
            "3: borrow snapshot in &(snapshot)",
            "4: call function args(inputs: &Inputs): Result<List<string>, EnvError>",
            "5: test args(&(snapshot))",
            "yes:",
            "6: take success args(&(snapshot)) into arguments",
            "7: cleanup [dispose-list arguments; dispose list snapshot.arguments; end snapshot]",
            "8: none",
            "finish startup",
            "no:",
            "9: init \"an argument is not valid UTF-8\"",
            "10: call implement panic(message: string): never",
            "11: none",
            "finish startup",
            "no:",
            "12: init \"startup inputs are unavailable\"",
            "13: call implement panic(message: string): never",
            "14: none",
            "finish startup",
        ],
    },
    Row {
        name: "fn_inputs",
        body: "function run(): void {
  guard let snapshot = inputs() else { panic(\"x\"); }
}
",
        root: "run",
        trace: &[
            "0: call function inputs(): Result<Inputs, EnvError>",
            "1: test inputs()",
            "yes:",
            "2: take success inputs() into snapshot",
            "3: cleanup [dispose list snapshot.arguments; end snapshot]",
            "4: none",
            "return",
            "no:",
            "5: init \"x\"",
            "6: call implement panic(message: string): never",
            "7: none",
            "return",
        ],
    },
    Row {
        name: "fn_inputs_group",
        body: "function run(): void {
  guard let snapshot = (inputs()) else { panic(\"x\"); }
}
",
        root: "run",
        trace: &[
            "0: call function inputs(): Result<Inputs, EnvError>",
            "1: test inputs()",
            "yes:",
            "2: take success inputs() into snapshot",
            "3: cleanup [dispose list snapshot.arguments; end snapshot]",
            "4: none",
            "return",
            "no:",
            "5: init \"x\"",
            "6: call implement panic(message: string): never",
            "7: none",
            "return",
        ],
    },
    Row {
        name: "startup_move_snapshot",
        body: "function take(value: Inputs): void {}
guard let snapshot = inputs() else { panic(\"startup inputs are unavailable\"); }
take(snapshot);
",
        root: "startup",
        trace: &[
            "0: call function inputs(): Result<Inputs, EnvError>",
            "1: test inputs()",
            "yes:",
            "2: take success inputs() into snapshot",
            "3: move snapshot into snapshot",
            "4: call function take(value: Inputs): void",
            "5: none",
            "6: cleanup []",
            "7: none",
            "finish startup",
            "no:",
            "8: init \"startup inputs are unavailable\"",
            "9: call implement panic(message: string): never",
            "10: none",
            "finish startup",
        ],
    },
];

#[test]
fn the_two_guards_of_00_hello_lower_success_and_panic_paths_as_one_ordered_mir() {
    check(
        &ROWS,
        "guards::env_carriers::the_two_guards_of_00_hello_lower_success_and_panic_paths_as_one_ordered_mir",
    );
}

#[test]
fn grouped_operands_add_depth_and_nothing_else() {
    let row = |name| ROWS.iter().find(|row| row.name == name).unwrap();
    installed(
        "guards::env_carriers::grouped_operands_add_depth_and_nothing_else",
        |request| {
            let depth = |source_row: &Row| -> (usize, usize) {
                fs::write(
                    &request.entry,
                    format!("{}\n{}", super::IMPORTS, source(source_row)),
                )
                .unwrap();
                let graph = loader::load_installed(request.clone()).unwrap();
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
                (
                    targeted.statistics().max_depth,
                    report.statistics().max_depth,
                )
            };
            let (bt, bg) = depth(row("two_guards"));
            let (gt, gg) = depth(row("grouped_operands"));
            assert_eq!(gt, bt + 2);
            assert_eq!(gg, bg + 2);
            let bare = row("fn_inputs");
            let grouped = row("fn_inputs_group");
            assert_eq!(bare.trace, grouped.trace);
            let (_, bg2) = depth(bare);
            let (_, gg2) = depth(grouped);
            assert_eq!(gg2, bg2);
        },
    );
}

const WILDCARD_ROWS: [Row; 4] = [
    Row {
        name: "startup_inputs",
        body: "guard let _ = inputs() else { panic(\"x\"); }\n",
        root: "startup",
        trace: &[
            "0: call function inputs(): Result<Inputs, EnvError>",
            "1: test inputs()",
            "yes:",
            "2: take success inputs() into _",
            "3: cleanup [dispose list _.arguments; end _]",
            "4: none",
            "finish startup",
            "no:",
            "5: init \"x\"",
            "6: call implement panic(message: string): never",
            "7: none",
            "finish startup",
        ],
    },
    Row {
        name: "startup_args",
        body: "guard let snapshot = inputs() else { panic(\"x\"); }
guard let _ = args(&snapshot) else { panic(\"y\"); }
",
        root: "startup",
        trace: &[
            "0: call function inputs(): Result<Inputs, EnvError>",
            "1: test inputs()",
            "yes:",
            "2: take success inputs() into snapshot",
            "3: borrow snapshot in &snapshot",
            "4: call function args(inputs: &Inputs): Result<List<string>, EnvError>",
            "5: test args(&snapshot)",
            "yes:",
            "6: take success args(&snapshot) into _",
            "7: cleanup [dispose-list _]",
            "8: cleanup [dispose list snapshot.arguments; end snapshot]",
            "9: none",
            "finish startup",
            "no:",
            "10: init \"y\"",
            "11: call implement panic(message: string): never",
            "12: none",
            "finish startup",
            "no:",
            "13: init \"x\"",
            "14: call implement panic(message: string): never",
            "15: none",
            "finish startup",
        ],
    },
    Row {
        name: "fn_inputs",
        body: "function run(): void {
  guard let _ = inputs() else { panic(\"x\"); }
}
",
        root: "run",
        trace: &[
            "0: call function inputs(): Result<Inputs, EnvError>",
            "1: test inputs()",
            "yes:",
            "2: take success inputs() into _",
            "3: cleanup [dispose list _.arguments; end _]",
            "4: none",
            "return",
            "no:",
            "5: init \"x\"",
            "6: call implement panic(message: string): never",
            "7: none",
            "return",
        ],
    },
    Row {
        name: "fn_text_parameter",
        body: "function run(input: Result<string, i32>): void {
  guard let _ = input else { panic(\"x\"); }
}
",
        root: "run",
        trace: &[
            "0: move input: Result<string, i32> into input",
            "1: test input",
            "yes:",
            "2: take success input into _",
            "3: cleanup [drop _]",
            "4: cleanup []",
            "5: none",
            "return",
            "no:",
            "6: init \"x\"",
            "7: call implement panic(message: string): never",
            "8: none",
            "return",
        ],
    },
];

#[test]
fn a_wildcard_guard_disposes_its_discarded_payload_once_where_the_guard_ends() {
    check(
        &WILDCARD_ROWS,
        "guards::env_carriers::a_wildcard_guard_disposes_its_discarded_payload_once_where_the_guard_ends",
    );
}

struct Sibling {
    name: &'static str,
    body: &'static str,
    root: &'static str,
    blocked: &'static str,
}

const SIBLINGS: [Sibling; 10] = [
    Sibling {
        name: "a List<string> guard binder outside startup",
        body: "function run(source: &Inputs): void {\n  guard let arguments = args(source) else { panic(\"x\"); }\n}",
        root: "run",
        blocked: "guard let arguments = args(source) else { panic(\"x\"); }",
    },
    Sibling {
        name: "a grouped List<string> guard binder outside startup",
        body: "function run(source: &Inputs): void {\n  guard let arguments = (args(source)) else { panic(\"x\"); }\n}",
        root: "run",
        blocked: "guard let arguments = (args(source)) else { panic(\"x\"); }",
    },
    Sibling {
        name: "a return failure block over Result<Inputs, EnvError>",
        body: "function run(): void {\n  guard let snapshot = inputs() else { return; }\n}",
        root: "run",
        blocked: "guard let snapshot = inputs() else { return; }",
    },
    Sibling {
        name: "a break failure block over Result<Inputs, EnvError>",
        body: "function run(): void {\n  while (true) { guard let snapshot = inputs() else { break; } }\n}",
        root: "run",
        blocked: "guard let snapshot = inputs() else { break; }",
    },
    Sibling {
        name: "a continue failure block over Result<Inputs, EnvError>",
        body: "function run(): void {\n  while (true) { guard let snapshot = inputs() else { continue; } }\n}",
        root: "run",
        blocked: "guard let snapshot = inputs() else { continue; }",
    },
    Sibling {
        name: "an error binding over Result<Inputs, EnvError>",
        body: "function run(): void {\n  guard let snapshot = inputs() else (failure) { panic(\"x\"); }\n}",
        root: "run",
        blocked: "guard let snapshot = inputs() else (failure) { panic(\"x\"); }",
    },
    Sibling {
        name: "a shared record reference to a non-guard call",
        body: "function use(value: &Inputs): void {}\nfunction run(source: &Inputs): void { use(source); }",
        root: "run",
        blocked: "source",
    },
    Sibling {
        name: "a Standard call outside a guard",
        body: "function run(source: &Inputs): void { let _ = args(source); }",
        root: "run",
        blocked: "args(source)",
    },
    Sibling {
        name: "a bridge call result bound to a wildcard",
        body: "let _ = inputs();",
        root: "startup",
        blocked: "inputs()",
    },
    Sibling {
        name: "a grouped dereferenced shared record argument",
        body: "function run(source: &Inputs): void {\n  guard let arguments = (args(&(*source))) else { panic(\"x\"); }\n}",
        root: "run",
        blocked: "guard let arguments = (args(&(*source))) else { panic(\"x\"); }",
    },
];

fn check_siblings(siblings: &'static [Sibling], test: &str) {
    let sources: Vec<String> = siblings
        .iter()
        .map(|sibling| format!("{HEAD}{}", sibling.body))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(test, &sources, |index, graph, receipt| {
        let sibling = &siblings[index];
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
    });
}

#[test]
fn env_guard_siblings_stay_incomplete_at_their_blockers() {
    check_siblings(
        &SIBLINGS,
        "guards::env_carriers::env_guard_siblings_stay_incomplete_at_their_blockers",
    );
}

const LENT: [Sibling; 1] = [Sibling {
    name: "a guarded record lent to a non-guard call",
    body: "function use(value: &Inputs): void {}\nguard let snapshot = inputs() else { panic(\"startup inputs are unavailable\"); }\nuse(&snapshot);",
    root: "startup",
    blocked: "&snapshot",
}];

#[test]
fn a_guarded_record_lent_to_a_non_guard_call_stays_incomplete_at_the_lend() {
    check_siblings(
        &LENT,
        "guards::env_carriers::a_guarded_record_lent_to_a_non_guard_call_stays_incomplete_at_the_lend",
    );
}
