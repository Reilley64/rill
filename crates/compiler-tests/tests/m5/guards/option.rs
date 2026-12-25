use super::*;
use compiler::analysis::ownership::GraphCompletion;

pub(super) struct Row {
    pub(super) name: &'static str,
    pub(super) source: &'static str,
    pub(super) root: &'static str,
    pub(super) trace: &'static [&'static str],
}

pub(super) fn check(rows: &'static [Row], test: &str) {
    let sources: Vec<&str> = rows.iter().map(|row| row.source).collect();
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

const ROWS: [Row; 14] = [
    Row {
        name: "text_fn",
        source: r#"
import std::panic;
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(): string {
    guard let value = first(true) else { panic("no"); }
    return value;
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function first(flag: bool): Option<string>",
            "2: test first(true)",
            "yes:",
            "3: take first(true) into value",
            "4: move value into value",
            "5: export value",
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
        name: "text_mod",
        source: r#"
import std::panic;
function first(flag: bool): Option<string> { return Option.Some("a"); }
guard let value = first(true) else { panic("no"); }
"#,
        root: "startup",
        trace: &[
            "0: init true",
            "1: call function first(flag: bool): Option<string>",
            "2: test first(true)",
            "yes:",
            "3: take first(true) into value",
            "4: cleanup [drop value]",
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
        name: "bool_fn",
        source: r#"
import std::panic;
function first(flag: bool): Option<bool> { return Option.Some(true); }
function run(): bool {
    guard let value = first(true) else { panic("no"); }
    return value;
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function first(flag: bool): Option<bool>",
            "2: test first(true)",
            "yes:",
            "3: copy payload first(true) into value",
            "4: none",
            "5: copy value into value",
            "6: export value",
            "7: cleanup [end value]",
            "8: none",
            "return",
            "no:",
            "9: init \"no\"",
            "10: call implement panic(message: string): never",
            "11: none",
            "return",
        ],
    },
    Row {
        name: "bool_mod",
        source: r#"
import std::panic;
function first(flag: bool): Option<bool> { return Option.Some(true); }
guard let value = first(true) else { panic("no"); }
"#,
        root: "startup",
        trace: &[
            "0: init true",
            "1: call function first(flag: bool): Option<bool>",
            "2: test first(true)",
            "yes:",
            "3: copy payload first(true) into value",
            "4: none",
            "5: cleanup [end value]",
            "6: none",
            "finish startup",
            "no:",
            "7: init \"no\"",
            "8: call implement panic(message: string): never",
            "9: none",
            "finish startup",
        ],
    },
    Row {
        name: "wild_text_fn",
        source: r#"
import std::panic;
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(): void {
    guard let _ = first(true) else { panic("no"); }
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function first(flag: bool): Option<string>",
            "2: test first(true)",
            "yes:",
            "3: take first(true) into _",
            "4: cleanup [drop _]",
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
        name: "param_text_fn",
        source: r#"
import std::panic;
function run(input: Option<string>): string {
    guard let value = input else { panic("no"); }
    return value;
}
"#,
        root: "run",
        trace: &[
            "0: move input: Option<string> into input",
            "1: test input",
            "yes:",
            "2: take input into value",
            "3: move value into value",
            "4: export value",
            "5: cleanup []",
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
        name: "group_text_fn",
        source: r#"
import std::panic;
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(): string {
    guard let value = ((first(true))) else { panic("no"); }
    return value;
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function first(flag: bool): Option<string>",
            "2: test first(true)",
            "yes:",
            "3: take first(true) into value",
            "4: move value into value",
            "5: export value",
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
        name: "group_text_mod",
        source: r#"
import std::panic;
function first(flag: bool): Option<string> { return Option.Some("a"); }
guard let value = ((first(true))) else { panic("no"); }
"#,
        root: "startup",
        trace: &[
            "0: init true",
            "1: call function first(flag: bool): Option<string>",
            "2: test first(true)",
            "yes:",
            "3: take first(true) into value",
            "4: cleanup [drop value]",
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
        name: "group_bool_fn",
        source: r#"
import std::panic;
function first(flag: bool): Option<bool> { return Option.Some(true); }
function run(): bool {
    guard let value = ((first(true))) else { panic("no"); }
    return value;
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function first(flag: bool): Option<bool>",
            "2: test first(true)",
            "yes:",
            "3: copy payload first(true) into value",
            "4: none",
            "5: copy value into value",
            "6: export value",
            "7: cleanup [end value]",
            "8: none",
            "return",
            "no:",
            "9: init \"no\"",
            "10: call implement panic(message: string): never",
            "11: none",
            "return",
        ],
    },
    Row {
        name: "else_prefix",
        source: r#"
import std::{log, panic};
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(): void {
    guard let value = first(true) else { log("missing"); panic("no"); }
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function first(flag: bool): Option<string>",
            "2: test first(true)",
            "yes:",
            "3: take first(true) into value",
            "4: cleanup [drop value]",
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
    Row {
        name: "else_dead_suffix",
        source: r#"
import std::panic;
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(): void {
    guard let value = first(true) else { panic("no"); let dead = "x"; }
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function first(flag: bool): Option<string>",
            "2: test first(true)",
            "yes:",
            "3: take first(true) into value",
            "4: cleanup [drop value]",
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
        name: "guard_after_return_is_dead",
        source: r#"
function first(flag: bool): Option<i32> { return Option.Some(1i32); }
function run(): void {
    return;
    guard let value = first(true) else { return; }
}
"#,
        root: "run",
        trace: &["0: none", "return"],
    },
    Row {
        name: "nested_scope",
        source: r#"
import std::panic;
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(): void {
    {
        guard let value = first(true) else { panic("no"); }
    }
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function first(flag: bool): Option<string>",
            "2: test first(true)",
            "yes:",
            "3: take first(true) into value",
            "4: cleanup [drop value]",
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
        name: "in_if",
        source: r#"
import std::panic;
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(flag: bool): void {
    if (flag) {
        guard let value = first(true) else { panic("no"); }
    }
}
"#,
        root: "run",
        trace: &[
            "0: copy flag: bool",
            "1: none",
            "yes:",
            "2: init true",
            "3: call function first(flag: bool): Option<string>",
            "4: test first(true)",
            "yes:",
            "5: take first(true) into value",
            "6: cleanup [drop value]",
            "7: cleanup [end flag: bool]",
            "8: none",
            "return",
            "no:",
            "9: init \"no\"",
            "10: call implement panic(message: string): never",
            "11: none",
            "return",
            "no:",
            "goto 7",
        ],
    },
];

const B3_ROWS: [Row; 6] = [
    Row {
        name: "exit_return",
        source: r#"
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(flag: bool): string {
    let before = "x";
    guard let value = first(flag) else { return before; }
    return value;
}
"#,
        root: "run",
        trace: &[
            "0: init before",
            "1: copy flag: bool into flag",
            "2: call function first(flag: bool): Option<string>",
            "3: test first(flag)",
            "yes:",
            "4: take first(flag) into value",
            "5: move value into value",
            "6: export value",
            "7: cleanup [drop before]",
            "8: cleanup [end flag: bool]",
            "9: none",
            "return",
            "no:",
            "10: move before into before",
            "11: export before",
            "12: end empty first(flag)",
            "13: cleanup []",
            "goto 8",
        ],
    },
    Row {
        name: "exit_break",
        source: r#"
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(): void {
    while (true) {
        let held = "x";
        guard let value = first(true) else { break; }
    }
}
"#,
        root: "run",
        trace: &[
            "0: none",
            "1: none",
            "2: init held",
            "3: init true",
            "4: call function first(flag: bool): Option<string>",
            "5: test first(true)",
            "yes:",
            "6: take first(true) into value",
            "7: cleanup [drop value; drop held]",
            "8: none",
            "goto 0",
            "no:",
            "9: end empty first(true)",
            "10: cleanup [drop held]",
            "11: none",
            "return",
        ],
    },
    Row {
        name: "exit_continue",
        source: r#"
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(): void {
    while (true) {
        let held = "x";
        guard let value = first(true) else { continue; }
    }
}
"#,
        root: "run",
        trace: &[
            "0: none",
            "1: none",
            "2: init held",
            "3: init true",
            "4: call function first(flag: bool): Option<string>",
            "5: test first(true)",
            "yes:",
            "6: take first(true) into value",
            "7: cleanup [drop value; drop held]",
            "8: none",
            "goto 0",
            "no:",
            "9: end empty first(true)",
            "10: cleanup [drop held]",
            "goto 8",
        ],
    },
    Row {
        name: "exit_panic",
        source: r#"
import std::panic;
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(): void {
    let before = "x";
    guard let value = first(true) else { panic("no"); }
}
"#,
        root: "run",
        trace: &[
            "0: init before",
            "1: init true",
            "2: call function first(flag: bool): Option<string>",
            "3: test first(true)",
            "yes:",
            "4: take first(true) into value",
            "5: cleanup [drop value; drop before]",
            "6: none",
            "return",
            "no:",
            "7: init \"no\"",
            "8: call implement panic(message: string): never",
            "9: none",
            "return",
        ],
    },
    Row {
        name: "never_user_arg",
        source: r#"
import std::panic;
function fail(message: string): never { panic(message); }
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(): string {
    guard let value = first(true) else { fail("no"); }
    return value;
}
"#,
        root: "run",
        trace: &[
            "0: init true",
            "1: call function first(flag: bool): Option<string>",
            "2: test first(true)",
            "yes:",
            "3: take first(true) into value",
            "4: move value into value",
            "5: export value",
            "6: cleanup []",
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
        name: "never_user_mod",
        source: r#"
import std::panic;
function fail(): never { panic("x"); }
function first(flag: bool): Option<string> { return Option.Some("a"); }
guard let value = first(true) else { fail(); }
"#,
        root: "startup",
        trace: &[
            "0: init true",
            "1: call function first(flag: bool): Option<string>",
            "2: test first(true)",
            "yes:",
            "3: take first(true) into value",
            "4: cleanup [drop value]",
            "5: none",
            "finish startup",
            "no:",
            "6: call function fail(): never",
            "7: none",
            "finish startup",
        ],
    },
];

#[test]
fn guard_let_over_an_option_lowers_both_paths_as_one_ordered_mir() {
    check(
        &ROWS,
        "guards::option::guard_let_over_an_option_lowers_both_paths_as_one_ordered_mir",
    );
}

#[test]
fn b3_an_unbound_failed_value_lives_to_the_end_of_the_failure_block() {
    check(
        &B3_ROWS,
        "guards::option::b3_an_unbound_failed_value_lives_to_the_end_of_the_failure_block",
    );
}

#[test]
fn a_grouped_guard_operand_adds_depth_and_nothing_else() {
    let row = |name| ROWS.iter().find(|row| row.name == name).unwrap();
    installed(
        "guards::option::a_grouped_guard_operand_adds_depth_and_nothing_else",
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
            for (bare_name, grouped_name) in [
                ("text_fn", "group_text_fn"),
                ("text_mod", "group_text_mod"),
                ("bool_fn", "group_bool_fn"),
            ] {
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
    blocked: &'static str,
}

const SIBLINGS: [Sibling; 9] = [
    Sibling {
        name: "a Boolean guard",
        source: r#"
import std::panic;
function run(flag: bool): void {
    guard flag else { panic("no"); }
}
"#,
        blocked: r#"guard flag else { panic("no"); }"#,
    },
    Sibling {
        name: "an Option<i32> payload",
        source: r#"
import std::panic;
function first(flag: bool): Option<i32> { return Option.Some(1i32); }
function run(): void {
    guard let value = first(true) else { panic("no"); }
}
"#,
        blocked: r#"guard let value = first(true) else { panic("no"); }"#,
    },
    Sibling {
        name: "an Option<&string> payload",
        source: r#"
import std::panic;
function run(input: Option<&string>): void {
    guard let value = input else { panic("no"); }
}
"#,
        blocked: r#"guard let value = input else { panic("no"); }"#,
    },
    Sibling {
        name: "an annotated binder",
        source: r#"
import std::panic;
function first(flag: bool): Option<bool> { return Option.Some(true); }
function run(): void {
    guard let value: bool = first(true) else { panic("no"); }
}
"#,
        blocked: r#"guard let value: bool = first(true) else { panic("no"); }"#,
    },
    Sibling {
        name: "a binding before the panic in the else block",
        source: r#"
import std::panic;
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(): void {
    guard let value = first(true) else { let note = "x"; panic("no"); }
}
"#,
        blocked: r#"guard let value = first(true) else { let note = "x"; panic("no"); }"#,
    },
    Sibling {
        name: "a never call with a computed argument",
        source: r#"
import std::panic;
function describe(): string { return "x"; }
function fail(message: string): never { panic(message); }
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(): void {
    guard let value = first(true) else { fail(describe()); }
}
"#,
        blocked: r#"guard let value = first(true) else { fail(describe()); }"#,
    },
    Sibling {
        name: "an if statement in the else block",
        source: r#"
import std::panic;
function first(flag: bool): Option<string> { return Option.Some("a"); }
function run(flag: bool): void {
    guard let value = first(true) else { if (flag) { panic("a"); } else { panic("b"); } }
}
"#,
        blocked: r#"guard let value = first(true) else { if (flag) { panic("a"); } else { panic("b"); } }"#,
    },
    Sibling {
        name: "a never call outside a guard",
        source: r#"
import std::panic;
function fail(): never { panic("x"); }
function run(): void {
    fail();
}
"#,
        blocked: "fail()",
    },
    Sibling {
        name: "a never call with an argument outside a guard",
        source: r#"
import std::panic;
function fail(message: string): never { panic(message); }
function run(): void {
    fail("x");
}
"#,
        blocked: r#"fail("x")"#,
    },
];

#[test]
fn guard_siblings_that_stay_unsupported_keep_their_blockers() {
    let sources: Vec<&str> = SIBLINGS.iter().map(|sibling| sibling.source).collect();
    programs(
        "guards::option::guard_siblings_that_stay_unsupported_keep_their_blockers",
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
            let run = root(graph, &report, "run");
            assert_eq!(run.completion(), Completion::Incomplete, "{}", sibling.name);
            assert_eq!(
                run.blocked_at().unwrap().span.bytes(),
                sibling.blocked.as_bytes(),
                "{}",
                sibling.name
            );
            assert!(run.mir().is_none(), "{}", sibling.name);
        },
    );
}
