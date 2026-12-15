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
    targeted: Triple,
    graph: Triple,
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
        assert_targeted_caps(receipt, graph, row.root, row.targeted);
        assert_graph_caps(receipt, &report, row.graph, row.name);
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
        targeted: (9813, 2718, 8),
        graph: (213666, 8630, 8),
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
        targeted: (11077, 1204, 7),
        graph: (207758, 6800, 7),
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
        targeted: (11092, 1207, 9),
        graph: (207947, 6803, 9),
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
        targeted: (9226, 727, 6),
        graph: (205457, 6329, 6),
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
        targeted: (9231, 728, 6),
        graph: (205520, 6330, 6),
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
        targeted: (9869, 912, 6),
        graph: (206850, 6599, 6),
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
    let (bare, grouped) = (row("two_guards"), row("grouped_operands"));
    assert_eq!(bare.trace.len(), grouped.trace.len());
    assert_eq!(grouped.targeted.2, bare.targeted.2 + 2);
    assert_eq!(grouped.graph.2, bare.graph.2 + 2);
    let (bare, grouped) = (row("fn_inputs"), row("fn_inputs_group"));
    assert_eq!(bare.trace, grouped.trace);
    assert_eq!(grouped.graph.2, bare.graph.2);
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
        targeted: (9164, 715, 6),
        graph: (205109, 6307, 6),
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
        targeted: (11113, 1225, 7),
        graph: (207735, 6821, 7),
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
        targeted: (9209, 717, 6),
        graph: (205381, 6319, 6),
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
        targeted: (5678, 424, 6),
        graph: (205104, 6281, 6),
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
    targeted: Triple,
    graph: Triple,
}

const SIBLINGS: [Sibling; 10] = [
    Sibling {
        name: "a List<string> guard binder outside startup",
        body: "function run(source: &Inputs): void {\n  guard let arguments = args(source) else { panic(\"x\"); }\n}",
        root: "run",
        blocked: "guard let arguments = args(source) else { panic(\"x\"); }",
        targeted: (1959, 22, 2),
        graph: (203681, 5926, 6),
    },
    Sibling {
        name: "a grouped List<string> guard binder outside startup",
        body: "function run(source: &Inputs): void {\n  guard let arguments = (args(source)) else { panic(\"x\"); }\n}",
        root: "run",
        blocked: "guard let arguments = (args(source)) else { panic(\"x\"); }",
        targeted: (1961, 23, 2),
        graph: (203743, 5927, 6),
    },
    Sibling {
        name: "a return failure block over Result<Inputs, EnvError>",
        body: "function run(): void {\n  guard let snapshot = inputs() else { return; }\n}",
        root: "run",
        blocked: "guard let snapshot = inputs() else { return; }",
        targeted: (1942, 11, 2),
        graph: (203363, 5915, 6),
    },
    Sibling {
        name: "a break failure block over Result<Inputs, EnvError>",
        body: "function run(): void {\n  while (true) { guard let snapshot = inputs() else { break; } }\n}",
        root: "run",
        blocked: "guard let snapshot = inputs() else { break; }",
        targeted: (1952, 15, 4),
        graph: (203553, 5919, 6),
    },
    Sibling {
        name: "a continue failure block over Result<Inputs, EnvError>",
        body: "function run(): void {\n  while (true) { guard let snapshot = inputs() else { continue; } }\n}",
        root: "run",
        blocked: "guard let snapshot = inputs() else { continue; }",
        targeted: (1956, 16, 4),
        graph: (203557, 5920, 6),
    },
    Sibling {
        name: "an error binding over Result<Inputs, EnvError>",
        body: "function run(): void {\n  guard let snapshot = inputs() else (failure) { panic(\"x\"); }\n}",
        root: "run",
        blocked: "guard let snapshot = inputs() else (failure) { panic(\"x\"); }",
        targeted: (1946, 13, 2),
        graph: (203488, 5917, 6),
    },
    Sibling {
        name: "a shared record reference to a non-guard call",
        body: "function use(value: &Inputs): void {}\nfunction run(source: &Inputs): void { use(source); }",
        root: "run",
        blocked: "source",
        targeted: (1971, 24, 3),
        graph: (203780, 5966, 6),
    },
    Sibling {
        name: "a Standard call outside a guard",
        body: "function run(source: &Inputs): void { let _ = args(source); }",
        root: "run",
        blocked: "args(source)",
        targeted: (1951, 15, 3),
        graph: (203252, 5919, 6),
    },
    Sibling {
        name: "a bridge call result bound to a wildcard",
        body: "let _ = inputs();",
        root: "startup",
        blocked: "inputs()",
        targeted: (1938, 4, 3),
        graph: (202784, 5898, 6),
    },
    Sibling {
        name: "a grouped dereferenced shared record argument",
        body: "function run(source: &Inputs): void {\n  guard let arguments = (args(&(*source))) else { panic(\"x\"); }\n}",
        root: "run",
        blocked: "guard let arguments = (args(&(*source))) else { panic(\"x\"); }",
        targeted: (1967, 26, 2),
        graph: (203929, 5930, 6),
    },
];

fn check_siblings(siblings: &'static [Sibling], moved: Moved<'_>, test: &str) {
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
        assert_targeted_caps(receipt, graph, sibling.root, sibling.targeted);
        assert_graph_caps(receipt, &report, sibling.graph, sibling.name);
        assert_old_caps(receipt, graph, sibling.root, sibling.name, moved);
    });
}

#[test]
fn env_guard_siblings_stay_incomplete_at_their_blockers_at_their_pinned_caps() {
    check_siblings(
        &SIBLINGS,
        &[(
            "a continue failure block over Result<Inputs, EnvError>",
            (1_952, 15, 4),
            (203_553, 5_919, 6),
        )],
        "guards::env_carriers::env_guard_siblings_stay_incomplete_at_their_blockers_at_their_pinned_caps",
    );
}

const LENT: [Sibling; 1] = [Sibling {
    name: "a guarded record lent to a non-guard call",
    body: "function use(value: &Inputs): void {}\nguard let snapshot = inputs() else { panic(\"startup inputs are unavailable\"); }\nuse(&snapshot);",
    root: "startup",
    blocked: "&snapshot",
    targeted: (2379, 90, 3),
    graph: (204393, 6022, 6),
}];

#[test]
fn a_guarded_record_lent_to_a_non_guard_call_stays_incomplete_at_the_lend() {
    check_siblings(
        &LENT,
        &[],
        "guards::env_carriers::a_guarded_record_lent_to_a_non_guard_call_stays_incomplete_at_the_lend",
    );
}
