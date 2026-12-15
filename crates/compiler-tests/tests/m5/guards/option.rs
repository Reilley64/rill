use super::*;
use compiler::analysis::ownership::GraphCompletion;

pub(super) struct Row {
    pub(super) name: &'static str,
    pub(super) source: &'static str,
    pub(super) root: &'static str,
    pub(super) trace: &'static [&'static str],
    pub(super) targeted: Triple,
    pub(super) graph: Triple,
}

pub(super) fn check(rows: &'static [Row], moved: Moved<'_>, test: &str) {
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
        assert_targeted_caps(receipt, graph, row.root, row.targeted);
        assert_graph_caps(receipt, &report, row.graph, row.name);
        assert_old_caps(receipt, graph, row.root, row.name, moved);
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
        targeted: (8987, 790, 6),
        graph: (202348, 6064, 6),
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
        targeted: (8799, 710, 6),
        graph: (201825, 5978, 6),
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
        targeted: (9016, 808, 6),
        graph: (202381, 6084, 6),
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
        targeted: (8820, 725, 6),
        graph: (201846, 5993, 6),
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
        targeted: (8850, 716, 6),
        graph: (202039, 5993, 6),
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
        targeted: (5741, 494, 6),
        graph: (200472, 5784, 6),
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
        targeted: (8999, 794, 8),
        graph: (202474, 6066, 8),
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
        targeted: (8811, 714, 8),
        graph: (201951, 5980, 8),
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
        targeted: (9028, 812, 8),
        graph: (202507, 6086, 8),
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
        targeted: (9208, 838, 7),
        graph: (202628, 6111, 7),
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
        targeted: (8878, 731, 6),
        graph: (202240, 6005, 6),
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
        targeted: (1898, 26, 2),
        graph: (191454, 5014, 5),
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
        targeted: (8875, 729, 7),
        graph: (202179, 6004, 7),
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
        targeted: (9042, 821, 8),
        graph: (202518, 6093, 8),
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
        targeted: (6854, 881, 6),
        graph: (194841, 5839, 6),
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
        targeted: (6596, 762, 8),
        graph: (194524, 5721, 8),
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
        targeted: (6589, 753, 8),
        graph: (194517, 5712, 8),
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
        targeted: (8961, 776, 6),
        graph: (202323, 6050, 6),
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
        targeted: (11137, 893, 6),
        graph: (203108, 6138, 6),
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
        targeted: (10816, 739, 6),
        graph: (202343, 5986, 6),
    },
];

#[test]
fn guard_let_over_an_option_lowers_both_paths_as_one_ordered_mir() {
    check(
        &ROWS,
        &[],
        "guards::option::guard_let_over_an_option_lowers_both_paths_as_one_ordered_mir",
    );
}

#[test]
fn b3_an_unbound_failed_value_lives_to_the_end_of_the_failure_block() {
    check(
        &B3_ROWS,
        &[("exit_continue", (6_585, 752, 8), (194_513, 5_711, 8))],
        "guards::option::b3_an_unbound_failed_value_lives_to_the_end_of_the_failure_block",
    );
}

#[test]
fn a_grouped_guard_operand_adds_depth_and_nothing_else() {
    let row = |name| ROWS.iter().find(|row| row.name == name).unwrap();
    for (bare, grouped) in [
        ("text_fn", "group_text_fn"),
        ("text_mod", "group_text_mod"),
        ("bool_fn", "group_bool_fn"),
    ] {
        let (bare, grouped) = (row(bare), row(grouped));
        assert_eq!(bare.trace, grouped.trace, "{}", grouped.name);
        assert_eq!(grouped.targeted.2, bare.targeted.2 + 2, "{}", grouped.name);
        assert_eq!(grouped.graph.2, bare.graph.2 + 2, "{}", grouped.name);
    }
}

struct Sibling {
    name: &'static str,
    source: &'static str,
    blocked: &'static str,
    targeted: Triple,
    parent: Triple,
    old: Triple,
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
        targeted: (1919, 17, 2),
        parent: (198492, 5354, 6),
        old: (198127, 5293, 6),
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
        targeted: (1932, 21, 2),
        parent: (199257, 5370, 6),
        old: (198892, 5309, 6),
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
        targeted: (3040, 219, 4),
        parent: (199854, 5556, 6),
        old: (199489, 5495, 6),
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
        targeted: (1934, 22, 2),
        parent: (200553, 5634, 6),
        old: (200188, 5573, 6),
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
        targeted: (1936, 23, 2),
        parent: (200616, 5635, 6),
        old: (200251, 5574, 6),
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
        targeted: (1956, 33, 2),
        parent: (201847, 5749, 6),
        old: (201482, 5688, 6),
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
        targeted: (1955, 35, 2),
        parent: (200995, 5647, 6),
        old: (200630, 5586, 6),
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
        targeted: (1922, 14, 3),
        parent: (198910, 5391, 6),
        old: (198545, 5330, 6),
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
        targeted: (1928, 16, 3),
        parent: (199088, 5420, 6),
        old: (198723, 5359, 6),
    },
];

#[test]
fn guard_siblings_that_stay_unsupported_keep_their_parent_caps_and_blockers() {
    let sources: Vec<&str> = SIBLINGS.iter().map(|sibling| sibling.source).collect();
    programs(
        "guards::option::guard_siblings_that_stay_unsupported_keep_their_parent_caps_and_blockers",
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
            assert_targeted_caps(receipt, graph, "run", sibling.targeted);
            assert_graph_caps(receipt, &report, sibling.parent, sibling.name);
            assert_old_graph_cap(receipt, sibling.old);
        },
    );
}
