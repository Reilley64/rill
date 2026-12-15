use super::option::{Row, check};
use super::*;
use compiler::analysis::ownership::{GraphCompletion, lower_root};
use compiler::analysis::scalars::BodyOwner;

const ROWS: [Row; 10] = [
    Row {
        name: "i32_fn",
        source: r#"
import std::panic;
function make(flag: bool): Result<i32, i32> { return Result.Ok(1i32); }
function run(): i32 {
    guard let value = make(true) else { panic("no"); }
    return value;
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function make(flag: bool): Result<i32, i32>",
            "2: test make(true)",
            "yes:",
            "3: take success make(true) into value",
            "4: copy value into value",
            "5: export value",
            "6: cleanup [end value]",
            "7: none",
            "return",
            "no:",
            "8: init \"no\"",
            "9: call implement panic(message: string): never",
            "10: none",
            "return",
        ],
        targeted: (9001, 798, 6),
        graph: (202419, 6071, 6),
    },
    Row {
        name: "bool_fn",
        source: r#"
import std::panic;
function make(flag: bool): Result<bool, i32> { return Result.Ok(true); }
function run(): bool {
    guard let value = make(true) else { panic("no"); }
    return value;
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function make(flag: bool): Result<bool, i32>",
            "2: test make(true)",
            "yes:",
            "3: take success make(true) into value",
            "4: copy value into value",
            "5: export value",
            "6: cleanup [end value]",
            "7: none",
            "return",
            "no:",
            "8: init \"no\"",
            "9: call implement panic(message: string): never",
            "10: none",
            "return",
        ],
        targeted: (9001, 798, 6),
        graph: (202423, 6073, 6),
    },
    Row {
        name: "bool_mod",
        source: r#"
import std::panic;
function make(flag: bool): Result<bool, i32> { return Result.Ok(true); }
guard let value = make(true) else { panic("no"); }
"#,
        root: "startup",
        trace: &[
            "0: init true",
            "1: call function make(flag: bool): Result<bool, i32>",
            "2: test make(true)",
            "yes:",
            "3: take success make(true) into value",
            "4: cleanup [end value]",
            "5: none",
            "finish startup",
            "no:",
            "6: init \"no\"",
            "7: call implement panic(message: string): never",
            "8: none",
            "finish startup",
        ],
        targeted: (8822, 724, 6),
        graph: (201905, 5991, 6),
    },
    Row {
        name: "text_err_fn",
        source: r#"
import std::panic;
function make(flag: bool): Result<bool, string> { return Result.Ok(true); }
function run(): bool {
    guard let value = make(true) else { panic("no"); }
    return value;
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function make(flag: bool): Result<bool, string>",
            "2: test make(true)",
            "yes:",
            "3: take success make(true) into value",
            "4: copy value into value",
            "5: export value",
            "6: cleanup [end value]",
            "7: none",
            "return",
            "no:",
            "8: init \"no\"",
            "9: call implement panic(message: string): never",
            "10: none",
            "return",
        ],
        targeted: (9001, 798, 6),
        graph: (202419, 6071, 6),
    },
    Row {
        name: "text_err_mod",
        source: r#"
import std::panic;
function make(flag: bool): Result<bool, string> { return Result.Ok(true); }
guard let value = make(true) else { panic("no"); }
"#,
        root: "startup",
        trace: &[
            "0: init true",
            "1: call function make(flag: bool): Result<bool, string>",
            "2: test make(true)",
            "yes:",
            "3: take success make(true) into value",
            "4: cleanup [end value]",
            "5: none",
            "finish startup",
            "no:",
            "6: init \"no\"",
            "7: call implement panic(message: string): never",
            "8: none",
            "finish startup",
        ],
        targeted: (8822, 724, 6),
        graph: (201905, 5991, 6),
    },
    Row {
        name: "group_fn",
        source: r#"
import std::panic;
function make(flag: bool): Result<bool, i32> { return Result.Ok(true); }
function run(): bool {
    guard let value = ((make(true))) else { panic("no"); }
    return value;
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function make(flag: bool): Result<bool, i32>",
            "2: test make(true)",
            "yes:",
            "3: take success make(true) into value",
            "4: copy value into value",
            "5: export value",
            "6: cleanup [end value]",
            "7: none",
            "return",
            "no:",
            "8: init \"no\"",
            "9: call implement panic(message: string): never",
            "10: none",
            "return",
        ],
        targeted: (9013, 802, 8),
        graph: (202549, 6075, 8),
    },
    Row {
        name: "group_mod",
        source: r#"
import std::panic;
function make(flag: bool): Result<bool, i32> { return Result.Ok(true); }
guard let value = ((make(true))) else { panic("no"); }
"#,
        root: "startup",
        trace: &[
            "0: init true",
            "1: call function make(flag: bool): Result<bool, i32>",
            "2: test make(true)",
            "yes:",
            "3: take success make(true) into value",
            "4: cleanup [end value]",
            "5: none",
            "finish startup",
            "no:",
            "6: init \"no\"",
            "7: call implement panic(message: string): never",
            "8: none",
            "finish startup",
        ],
        targeted: (8834, 728, 8),
        graph: (202031, 5993, 8),
    },
    Row {
        name: "nested_scope",
        source: r#"
import std::panic;
function make(flag: bool): Result<bool, i32> { return Result.Ok(true); }
function run(): void {
    {
        guard let value = make(true) else { panic("no"); }
    }
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function make(flag: bool): Result<bool, i32>",
            "2: test make(true)",
            "yes:",
            "3: take success make(true) into value",
            "4: cleanup [end value]",
            "5: none",
            "return",
            "no:",
            "6: init \"no\"",
            "7: call implement panic(message: string): never",
            "8: none",
            "return",
        ],
        targeted: (8889, 737, 7),
        graph: (202254, 6013, 7),
    },
    Row {
        name: "in_loop",
        source: r#"
import std::panic;
function make(flag: bool): Result<bool, i32> { return Result.Ok(true); }
function run(): void {
    while (true) {
        guard let value = make(true) else { panic("no"); }
    }
}
"#,
        root: "run",
        trace: &[
            "0: none",
            "1: none",
            "2: init true",
            "3: call function make(flag: bool): Result<bool, i32>",
            "4: test make(true)",
            "yes:",
            "5: take success make(true) into value",
            "6: cleanup [end value]",
            "7: none",
            "goto 0",
            "no:",
            "8: init \"no\"",
            "9: call implement panic(message: string): never",
            "10: none",
            "return",
        ],
        targeted: (8982, 791, 8),
        graph: (202461, 6065, 8),
    },
    Row {
        name: "dead_after_panic",
        source: r#"
import std::panic;
function make(flag: bool): Result<bool, i32> { return Result.Ok(true); }
function run(): void {
    panic("stop");
    guard let value = make(true) else { return; }
}
"#,
        root: "run",
        trace: &[
            "0: init \"stop\"",
            "1: call implement panic(message: string): never",
            "2: none",
            "return",
        ],
        targeted: (4296, 103, 4),
        graph: (200839, 5675, 6),
    },
];

const B3_ROWS: [Row; 4] = [
    Row {
        name: "wild_fn",
        source: r#"
import std::panic;
function make(flag: bool): Result<bool, i32> { return Result.Ok(true); }
function run(): void {
    guard let _ = make(true) else { panic("no"); }
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function make(flag: bool): Result<bool, i32>",
            "2: test make(true)",
            "yes:",
            "3: take success make(true) into nothing",
            "4: none",
            "return",
            "no:",
            "5: init \"no\"",
            "6: call implement panic(message: string): never",
            "7: none",
            "return",
        ],
        targeted: (8797, 685, 6),
        graph: (202047, 5963, 6),
    },
    Row {
        name: "param_fn",
        source: r#"
import std::panic;
function run(input: Result<bool, i32>): bool {
    guard let value = input else { panic("no"); }
    return value;
}
"#,
        root: "run",
        trace: &[
            "0: move input: Result<bool, i32> into input",
            "1: test input",
            "yes:",
            "2: take success input into value",
            "3: copy value into value",
            "4: export value",
            "5: cleanup [end value]",
            "6: cleanup []",
            "7: none",
            "return",
            "no:",
            "8: init \"no\"",
            "9: call implement panic(message: string): never",
            "10: none",
            "return",
        ],
        targeted: (5747, 495, 6),
        graph: (200537, 5785, 6),
    },
    Row {
        name: "never_user",
        source: r#"
import std::panic;
function fail(message: string): never { panic(message); }
function make(flag: bool): Result<bool, i32> { return Result.Ok(true); }
function run(): bool {
    guard let value = make(true) else { fail("no"); }
    return value;
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function make(flag: bool): Result<bool, i32>",
            "2: test make(true)",
            "yes:",
            "3: take success make(true) into value",
            "4: copy value into value",
            "5: export value",
            "6: cleanup [end value]",
            "7: none",
            "return",
            "no:",
            "8: init \"no\"",
            "9: call function fail(message: string): never",
            "10: none",
            "return",
        ],
        targeted: (11153, 902, 6),
        graph: (203183, 6147, 6),
    },
    Row {
        name: "else_prefix",
        source: r#"
import std::{log, panic};
function make(flag: bool): Result<bool, i32> { return Result.Ok(true); }
function run(): void {
    guard let value = make(true) else { log("missing"); panic("no"); }
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function make(flag: bool): Result<bool, i32>",
            "2: test make(true)",
            "yes:",
            "3: take success make(true) into value",
            "4: cleanup [end value]",
            "5: none",
            "return",
            "no:",
            "6: init \"missing\"",
            "7: call implement log(text: string): void",
            "8: none",
            "9: init \"no\"",
            "10: call implement panic(message: string): never",
            "11: none",
            "return",
        ],
        targeted: (9222, 846, 7),
        graph: (202705, 6121, 7),
    },
];

#[test]
fn guard_let_over_a_result_lowers_both_paths_as_one_ordered_mir() {
    check(
        &ROWS,
        &[("in_loop", (8_978, 790, 8), (202_457, 6_064, 8))],
        "guards::result::guard_let_over_a_result_lowers_both_paths_as_one_ordered_mir",
    );
}

#[test]
fn b3_an_unbound_failed_result_is_cleaned_by_nothing_before_a_panic() {
    check(
        &B3_ROWS,
        &[],
        "guards::result::b3_an_unbound_failed_result_is_cleaned_by_nothing_before_a_panic",
    );
}

#[test]
fn a_grouped_result_operand_adds_depth_and_nothing_else() {
    let row = |name| ROWS.iter().find(|row| row.name == name).unwrap();
    for (bare, grouped) in [("bool_fn", "group_fn"), ("bool_mod", "group_mod")] {
        let (bare, grouped) = (row(bare), row(grouped));
        assert_eq!(bare.trace, grouped.trace, "{}", grouped.name);
        assert_eq!(grouped.targeted.2, bare.targeted.2 + 2, "{}", grouped.name);
        assert_eq!(grouped.graph.2, bare.graph.2 + 2, "{}", grouped.name);
    }
}

struct Sibling {
    name: &'static str,
    source: &'static str,
    root: &'static str,
    blocked: &'static str,
    targeted: Triple,
    graph: Triple,
    old: Triple,
    old_targeted: Option<Triple>,
}

const SIBLINGS: [Sibling; 9] = [
    Sibling {
        name: "a return failure block",
        source: r#"
function make(flag: bool): Result<bool, i32> { return Result.Ok(true); }
function run(): void {
    guard let value = make(true) else { return; }
}
"#,
        root: "run",
        blocked: r#"guard let value = make(true) else { return; }"#,
        targeted: (1888, 20, 2),
        graph: (192678, 5277, 5),
        old: (192317, 5216, 5),
        old_targeted: None,
    },
    Sibling {
        name: "a break failure block",
        source: r#"
function make(flag: bool): Result<bool, i32> { return Result.Ok(true); }
function run(): void {
    while (true) {
        guard let value = make(true) else { break; }
    }
}
"#,
        root: "run",
        blocked: r#"guard let value = make(true) else { break; }"#,
        targeted: (1898, 24, 4),
        graph: (192868, 5281, 5),
        old: (192507, 5220, 5),
        old_targeted: None,
    },
    Sibling {
        name: "a continue failure block",
        source: r#"
function make(flag: bool): Result<bool, i32> { return Result.Ok(true); }
function run(): void {
    while (true) {
        guard let value = make(true) else { continue; }
    }
}
"#,
        root: "run",
        blocked: r#"guard let value = make(true) else { continue; }"#,
        targeted: (1902, 25, 4),
        graph: (192872, 5282, 5),
        old: (192868, 5281, 5),
        old_targeted: Some((1898, 24, 4)),
    },
    Sibling {
        name: "an error binding",
        source: r#"
import std::panic;
function make(flag: bool): Result<bool, i32> { return Result.Ok(true); }
function run(): void {
    guard let value = make(true) else (failure) { panic("no"); }
}
"#,
        root: "run",
        blocked: r#"guard let value = make(true) else (failure) { panic("no"); }"#,
        targeted: (1934, 22, 2),
        graph: (200566, 5640, 6),
        old: (200201, 5579, 6),
        old_targeted: None,
    },
    Sibling {
        name: "a Result<string, i32>",
        source: r#"
import std::panic;
function make(flag: bool): Result<string, i32> { return Result.Ok("a"); }
function run(): void {
    guard let value = make(true) else { panic("no"); }
}
"#,
        root: "run",
        blocked: r#"Result.Ok("a")"#,
        targeted: (6588, 616, 6),
        graph: (202054, 5938, 6),
        old: (200433, 5568, 6),
        old_targeted: Some((1934, 22, 2)),
    },
    Sibling {
        name: "a Result<string, string>",
        source: r#"
import std::panic;
function make(flag: bool): Result<string, string> { return Result.Ok("a"); }
function run(): void {
    guard let value = make(true) else { panic("no"); }
}
"#,
        root: "run",
        blocked: r#"Result.Ok("a")"#,
        targeted: (6586, 616, 6),
        graph: (202052, 5938, 6),
        old: (200431, 5568, 6),
        old_targeted: Some((1934, 22, 2)),
    },
    Sibling {
        name: "a Result<i32, string>",
        source: r#"
import std::panic;
function make(flag: bool): Result<i32, string> { return Result.Ok(1i32); }
function run(): void {
    guard let value = make(true) else { panic("no"); }
}
"#,
        root: "run",
        blocked: r#"Result.Ok(1i32)"#,
        targeted: (5474, 419, 6),
        graph: (200940, 5741, 6),
        old: (199319, 5371, 6),
        old_targeted: Some((1934, 22, 2)),
    },
    Sibling {
        name: "a Result<List<string>, i32>",
        source: r#"
import std::panic;
function make(flag: bool): Result<List<string>, i32> { return Result.Ok(["a"]); }
function run(): void {
    guard let value = make(true) else { panic("no"); }
}
"#,
        root: "run",
        blocked: r#"guard let value = make(true) else { panic("no"); }"#,
        targeted: (1938, 24, 2),
        graph: (199443, 5373, 6),
        old: (199078, 5312, 6),
        old_targeted: None,
    },
    Sibling {
        name: "a user error type",
        source: r#"
import std::panic;
type Sealed = { private storage: never };
function make(flag: bool): Result<bool, Sealed> { return Result.Ok(true); }
function run(): void {
    guard let value = make(true) else { panic("no"); }
}
"#,
        root: "run",
        blocked: r#"Result.Ok(true)"#,
        targeted: (5478, 421, 6),
        graph: (201006, 5742, 6),
        old: (199385, 5372, 6),
        old_targeted: Some((1936, 23, 2)),
    },
];

#[test]
fn result_guard_siblings_that_stay_unsupported_pin_their_blockers_and_graph_caps() {
    let sources: Vec<&str> = SIBLINGS.iter().map(|sibling| sibling.source).collect();
    programs(
        "guards::result::result_guard_siblings_that_stay_unsupported_pin_their_blockers_and_graph_caps",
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
            assert_old_graph_cap(receipt, sibling.old);
            if let Some((work, entries, max_depth)) = sibling.old_targeted {
                let module = graph
                    .modules()
                    .iter()
                    .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                    .unwrap();
                let declaration = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(sibling.root))
                    .unwrap();
                let owner = BodyOwner::Declaration(&declaration.id);
                let old = AnalysisLimits {
                    max_work: work,
                    max_entries: entries,
                    max_depth,
                };
                let old = lower_root(receipt, module, owner, old).unwrap();
                crate::limit::assert_body_limit(&old);
                let targeted = lower_root(receipt, module, owner, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the root lowering finishes");
                assert!(targeted.mir().is_none(), "{}", sibling.name);
            }
        },
    );
}
