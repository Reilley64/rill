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
    },
];

#[test]
fn guard_let_over_a_result_lowers_both_paths_as_one_ordered_mir() {
    check(
        &ROWS,
        "guards::result::guard_let_over_a_result_lowers_both_paths_as_one_ordered_mir",
    );
}

#[test]
fn b3_an_unbound_failed_result_is_cleaned_by_nothing_before_a_panic() {
    check(
        &B3_ROWS,
        "guards::result::b3_an_unbound_failed_result_is_cleaned_by_nothing_before_a_panic",
    );
}

#[test]
fn a_grouped_result_operand_adds_depth_and_nothing_else() {
    let row = |name| ROWS.iter().find(|row| row.name == name).unwrap();
    installed(
        "guards::result::a_grouped_result_operand_adds_depth_and_nothing_else",
        |request| {
            let depth = |source_row: &Row| -> (usize, usize) {
                fs::write(
                    &request.entry,
                    format!("{}\n{}", super::IMPORTS, source_row.source),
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
            for (bare_name, grouped_name) in [("bool_fn", "group_fn"), ("bool_mod", "group_mod")] {
                let (bare, grouped) = (row(bare_name), row(grouped_name));
                assert_eq!(bare.trace, grouped.trace, "{}", grouped.name);
                let (bt, bg) = depth(bare);
                let (gt, gg) = depth(grouped);
                assert_eq!(gt, bt + 2, "{}", grouped.name);
                assert_eq!(gg, bg + 2, "{}", grouped.name);
            }
        },
    );
}

struct Sibling {
    name: &'static str,
    source: &'static str,
    root: &'static str,
    blocked: &'static str,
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
        old_targeted: Some((1936, 23, 2)),
    },
];

#[test]
fn result_guard_siblings_that_stay_unsupported_keep_their_blockers() {
    let sources: Vec<&str> = SIBLINGS.iter().map(|sibling| sibling.source).collect();
    programs(
        "guards::result::result_guard_siblings_that_stay_unsupported_keep_their_blockers",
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
