use compiler::analysis::ownership::analyze_ownership;
use compiler::analysis::typed::analyze_typed;
use compiler::analysis::{AnalysisLimits, Run};
use compiler::loader::{self, InstalledRequest};
use compiler::parser::ParseLimits;
use std::fs;
use std::process::{Command, Output};

#[expect(
    dead_code,
    reason = "shared by every cli test target, each of which uses a subset"
)]
mod support;

use support::{
    Installation, assert_typed_publishes_no_finding, assert_unsupported_shape, installed_analysis,
};

impl Installation {
    fn check(&self, source: &str) -> Output {
        let entry = self.root.join("app/main.rill");
        fs::write(&entry, source).unwrap();
        self.rill(&["check", entry.to_str().unwrap()])
    }

    fn command(&self, command: &str, source: &str) -> Output {
        let entry = self.root.join("app/main.rill");
        fs::write(&entry, source).unwrap();
        let entry = entry.to_str().unwrap();
        match command {
            "build" => self.rill(&["build", entry, "-o", "app/out"]),
            _ => self.rill(&[command, entry]),
        }
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.root.join("app"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn rill(&self, args: &[&str]) -> Output {
        rill_test_support::run_staged(
            Command::new(self.root.join("bin/rill"))
                .args(args)
                .current_dir(self.root.join("app")),
        )
        .expect("run the staged rill executable")
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("UTF-8 report")
}

#[cfg(feature = "llvm")]
const COMMANDS: [&str; 3] = ["check", "build", "run"];
#[cfg(not(feature = "llvm"))]
const COMMANDS: [&str; 1] = ["check"];

#[cfg(feature = "llvm")]
const GUARD_EXPECT_COMMANDS: [&str; 2] = ["check", "test"];
#[cfg(not(feature = "llvm"))]
const GUARD_EXPECT_COMMANDS: [&str; 1] = ["check"];

#[cfg(feature = "llvm")]
const R8_STRESS: &str = include_str!("fixtures/R8-cb_ee_k60_D12_n7.rill");
const L5_STRESS: &str = include_str!("fixtures/L5-tmpopt_ee_k52_D14_n7.rill");

const FINDING_LINE: &str = "function f(): bool { return 1i32; }";
const SECOND_FINDING_LINE: &str = "function g(): bool { return 2i32; }";
const POINT_LINE: &str = "type Point = { x: i32; y: i32 };";
const UNSUPPORTED_LINE: &str = "function shift(point: &mut Point): void { point.x += 1; }";
const TYPE_MISMATCH: &str = "the type of this value is not the type expected here";
const DUPLICATE_FIELD: &str = "type A = { x: i32; x: i32; };";
const MISSING_TYPE: &str = "type B = { x: Missing; };";
const SELF_RECURSIVE: &str = "type C = { x: C; };";

fn diagnostic(
    installation: &Installation,
    (code, message): (&str, &str),
    place: (usize, &str),
    mark: (usize, usize),
) -> String {
    located(installation, (code, message), place, mark)
}

fn located(
    installation: &Installation,
    (code, message): (&str, &str),
    (line, source): (usize, &str),
    (column, width): (usize, usize),
) -> String {
    let entry = fs::canonicalize(installation.root.join("app/main.rill")).unwrap();
    format!(
        "error[{code}]: {message}\n --> {}:{line}:{column}\n  |\n{line} | {source}\n  | {}{}\n",
        entry.display(),
        " ".repeat(column - 1),
        "^".repeat(width)
    )
}

fn assert_reports(test: &str, source: &str, expected: impl Fn(&Installation) -> String) {
    let mut failures = Vec::new();
    for command in COMMANDS {
        let installation = Installation::stage(&format!("{test}-{command}"));
        let output = installation.command(command, source);
        let observed = (
            output.status.code(),
            output.stdout.is_empty(),
            stderr(&output),
            installation.files(),
        );
        let wanted = (
            Some(1),
            true,
            expected(&installation),
            vec!["main.rill".to_owned()],
        );
        if observed != wanted {
            failures.push(format!(
                "{command}:\n observed {observed:?}\n expected {wanted:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

const READY: &str = "function ready(text: &string): void {}\n";
const REUSE: &str =
    "function reuse(value: string): bool { let taken = value; let again = value; return true; }\n";
const REUSE_AGAIN: &str = "function reuseAgain(item: string): bool { let taken = item; let again = item; return true; }\n";
const MASK: &str = "function mask(a: i32, b: i32): i32 { return a & b; }\n";

#[test]
fn a_clean_program_exits_zero_with_no_report() {
    let installation = Installation::stage("clean");
    let output = installation.check(&format!("{READY}ready(&\"x\");\n"));
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
}

#[test]
fn a_program_that_is_compilable_while_other_code_is_unsupported_exits_zero() {
    let installation = Installation::stage("unreachable-unsupported");
    let output = installation.check(&format!("{READY}{MASK}ready(&\"x\");\n"));
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    assert_eq!(
        report,
        r0702(
            &installation,
            &format!("the function `mask` {NOT_FULLY_CHECKED}"),
            2,
            "function mask(a: i32, b: i32): i32 { return a & b; }",
            (10, 4),
            Some((CONSTRUCT_NOTE, Some((45, 5))))
        ),
    );
}

#[test]
fn a_type_error_exits_one_with_its_code_and_span() {
    let installation = Installation::stage("type-error");
    let output = installation.check("function f(): bool { return 1i32; }\n");
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    let report = stderr(&output);
    assert!(report.contains("R0100"), "{report}");
    assert!(report.contains("main.rill:1:29"), "{report}");
    assert!(report.contains("^^^^"), "{report}");
}

#[test]
fn a_finding_before_a_typed_unsupported_line_is_reported_not_r0605() {
    let source = format!("{FINDING_LINE}\n{POINT_LINE}\n{UNSUPPORTED_LINE}\n");
    assert_reports("finding-before", &source, |installation| {
        diagnostic(
            installation,
            ("R0100", TYPE_MISMATCH),
            (1, FINDING_LINE),
            (29, 4),
        )
    });
}

#[test]
fn a_finding_after_a_typed_unsupported_line_is_reported_not_r0605() {
    let source = format!("{POINT_LINE}\n{UNSUPPORTED_LINE}\n{FINDING_LINE}\n");
    assert_reports("finding-after", &source, |installation| {
        diagnostic(
            installation,
            ("R0100", TYPE_MISMATCH),
            (3, FINDING_LINE),
            (29, 4),
        )
    });
}

#[test]
fn two_findings_beside_a_typed_unsupported_line_are_reported_in_source_order() {
    let source =
        format!("{FINDING_LINE}\n{POINT_LINE}\n{UNSUPPORTED_LINE}\n{SECOND_FINDING_LINE}\n");
    assert_reports("two-findings", &source, |installation| {
        format!(
            "{}{}",
            diagnostic(
                installation,
                ("R0100", TYPE_MISMATCH),
                (1, FINDING_LINE),
                (29, 4)
            ),
            diagnostic(
                installation,
                ("R0100", TYPE_MISMATCH),
                (4, SECOND_FINDING_LINE),
                (29, 4)
            )
        )
    });
}

fn identity(installation: &Installation) -> String {
    let entry = fs::canonicalize(installation.root.join("app/main.rill")).unwrap();
    entry.display().to_string()
}

#[test]
fn a_typed_unsupported_line_with_no_finding_is_reported_as_r0605_at_its_site() {
    let source = format!("{POINT_LINE}\n{UNSUPPORTED_LINE}\n");
    for command in COMMANDS {
        let installation = Installation::stage(&format!("unsupported-only-{command}"));
        let output = installation.command(command, &source);
        assert_unsupported_shape(
            &output,
            &installation.root,
            &identity(&installation),
            (2, 43),
            (UNSUPPORTED_LINE, "point.x += 1;"),
        );
        assert_eq!(installation.files(), ["main.rill"]);
    }
}

#[test]
fn a_string_local_reassignment_is_r0605_at_its_site() {
    let source = "let mut s = \"a\";\ns = \"b\";\n";
    for command in COMMANDS {
        let installation = Installation::stage(&format!("string-reassign-{command}"));
        let output = installation.command(command, source);
        assert_unsupported_shape(
            &output,
            &installation.root,
            &identity(&installation),
            (2, 1),
            ("s = \"b\";", "s = \"b\";"),
        );
        assert_eq!(installation.files(), ["main.rill"]);
    }
}

#[test]
fn a_u64_local_reassignment_is_r0605_at_its_site() {
    let source = "let mut p = 1u64;\np = 2u64;\n";
    for command in COMMANDS {
        let installation = Installation::stage(&format!("u64-reassign-{command}"));
        let output = installation.command(command, source);
        assert_unsupported_shape(
            &output,
            &installation.root,
            &identity(&installation),
            (2, 1),
            ("p = 2u64;", "p = 2u64;"),
        );
        assert_eq!(installation.files(), ["main.rill"]);
    }
}

const STD_IMPORT: &str = "import std::{log, panic};\n";
const USE_AFTER_MOVE: &str = "let s = \"a\";\nlog(s);\nlog(s);\n";
const USED_AGAIN: &str = "log(s);";

#[test]
fn a_use_after_move_that_no_edge_reaches_is_accepted() {
    let installation = Installation::stage("dead-use-after-move");
    let output = installation.check(&format!("{STD_IMPORT}panic(\"boom\");\n{USE_AFTER_MOVE}"));
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
}

#[test]
fn the_same_use_after_move_on_a_path_that_runs_is_reported_at_its_site() {
    let source = format!("{STD_IMPORT}{USE_AFTER_MOVE}panic(\"boom\");\n");
    assert_reports("feasible-use-after-move", &source, |installation| {
        diagnostic(
            installation,
            ("R0200", "value used after it was moved"),
            (4, USED_AGAIN),
            (5, 1),
        )
    });
}

const R0103_MESSAGE: &str = "a Result is discarded when its scope ends";
const R0103_IMPORT: &str = "import std::result::Result;\n";
const MAKE_RESULT: &str = "function make(): Result<i32, i32> { return Result.Ok(1); }\n";

#[test]
fn a_result_unhandled_on_one_path_of_an_if_is_reported_at_scope_exit() {
    let source = format!(
        "{R0103_IMPORT}{MAKE_RESULT}function f(b: bool): void {{\n    let r = make();\n    if (b) {{\n        let _q = 0i32;\n    }} else {{\n        match (r) {{ Result.Ok(v) => {{ let _ = v; }}, Result.Err(_) => {{}} }};\n    }}\n}}\nf(true);\n"
    );
    assert_reports("if-unhandled-result", &source, |installation| {
        diagnostic(
            installation,
            ("R0103", R0103_MESSAGE),
            (3, "function f(b: bool): void {"),
            (27, 1),
        )
    });
}

#[test]
fn a_result_unhandled_in_one_arm_of_a_match_is_reported_at_scope_exit() {
    let source = format!(
        "{R0103_IMPORT}{MAKE_RESULT}function f(n: i32): void {{\n    let r = make();\n    match (n) {{ 0 => {{ match (r) {{ Result.Ok(v) => {{ let _ = v; }}, Result.Err(_) => {{}} }}; }}, _ => {{}} }};\n}}\nf(1);\n"
    );
    assert_reports("match-unhandled-result", &source, |installation| {
        diagnostic(
            installation,
            ("R0103", R0103_MESSAGE),
            (3, "function f(n: i32): void {"),
            (26, 1),
        )
    });
}

const CONSTANT_DEAD_SHAPES: [(&str, &str); 5] = [
    (
        "if-false",
        "let s = \"a\";\nif (false) {\nlog(s);\nlog(s);\n}\n",
    ),
    (
        "if-grouped-false",
        "let s = \"a\";\nif ((false)) {\nlog(s);\nlog(s);\n}\n",
    ),
    (
        "dead-else",
        "let s = \"a\";\nif (true) {\nlog(\"a\");\n} else {\nlog(s);\nlog(s);\n}\n",
    ),
    (
        "after-if-true-return",
        "function f(): void {\nlet s = \"a\";\nif (true) {\nreturn;\n}\nlog(s);\nlog(s);\n}\nf();\n",
    ),
    (
        "move-in-dead-then-live-use",
        "let s = \"a\";\nif (false) {\nlog(s);\n}\nlog(s);\n",
    ),
];

#[test]
fn a_use_after_move_in_a_branch_only_a_constant_condition_makes_dead_is_reported_at_its_site() {
    for (name, body) in CONSTANT_DEAD_SHAPES {
        let source = format!("{STD_IMPORT}{body}");
        let lines: Vec<&str> = source.lines().collect();
        let line = lines.iter().rposition(|line| *line == USED_AGAIN).unwrap() + 1;
        assert_reports(&format!("constant-dead-{name}"), &source, |installation| {
            diagnostic(
                installation,
                ("R0200", "value used after it was moved"),
                (line, USED_AGAIN),
                (5, 1),
            )
        });
    }
}

#[test]
fn a_typed_error_that_no_edge_reaches_is_still_reported() {
    let line = "function f(): i32 { panic(\"boom\"); return true; }";
    let source = format!("{STD_IMPORT}{line}\n");
    assert_reports("dead-typed-error", &source, |installation| {
        diagnostic(installation, ("R0100", TYPE_MISMATCH), (2, line), (43, 4))
    });
}

#[test]
fn bool_ordering_is_a_typed_finding_alone() {
    let source = "let ok = true < false;\n";
    assert_reports("bool-ordering", source, |installation| {
        diagnostic(
            installation,
            ("R0100", TYPE_MISMATCH),
            (1, "let ok = true < false;"),
            (10, 12),
        )
    });
}

fn a_declaration_finding_is_reported_in_every_command(
    test: &str,
    line: &str,
    expected: (&str, &str),
    mark: (usize, usize),
) {
    let beside = format!("{line}\n{POINT_LINE}\n{UNSUPPORTED_LINE}\n");
    assert_reports(&format!("{test}-beside"), &beside, |installation| {
        located(installation, expected, (1, line), mark)
    });
    assert_reports(
        &format!("{test}-alone"),
        &format!("{line}\n"),
        |installation| located(installation, expected, (1, line), mark),
    );
}

#[test]
fn a_duplicate_field_is_reported_with_its_span_not_r0605() {
    a_declaration_finding_is_reported_in_every_command(
        "duplicate-field",
        DUPLICATE_FIELD,
        (
            "R0403",
            "another member of this declaration has the same name",
        ),
        (20, 6),
    );
}

#[test]
fn a_missing_type_is_reported_with_its_span_not_r0605() {
    a_declaration_finding_is_reported_in_every_command(
        "missing-type",
        MISSING_TYPE,
        ("R0400", "the type is not defined"),
        (15, 7),
    );
}

#[test]
fn a_self_recursive_type_is_reported_with_its_code_and_span_not_r0605() {
    a_declaration_finding_is_reported_in_every_command(
        "self-recursive",
        SELF_RECURSIVE,
        (
            "R0406",
            "this type contains itself, so no value of it has a finite layout",
        ),
        (12, 4),
    );
}

#[test]
fn a_missing_import_exits_one_with_its_code() {
    let installation = Installation::stage("missing-import");
    let output = installation.check("import nowhere::thing;\n");
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(stderr(&output).contains("R0400"), "{}", stderr(&output));
}

#[test]
fn a_lexical_error_exits_one_with_its_code() {
    let installation = Installation::stage("lexical-error");
    let output = installation.check("let s = \"abc;\n");
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(stderr(&output).contains("R0001"), "{}", stderr(&output));
}

#[test]
fn a_syntax_error_exits_one() {
    let installation = Installation::stage("syntax-error");
    let output = installation.check("let = ;\n");
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("main.rill:1:5"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn a_typed_error_that_typed_analysis_cannot_finish_around_is_reported_not_r0605() {
    assert_reports(
        "typed-error-unfinished",
        "let flag: bool = true;\nlet n: i32 = flag;\n",
        |installation| {
            diagnostic(
                installation,
                ("R0100", TYPE_MISMATCH),
                (2, "let n: i32 = flag;"),
                (14, 4),
            )
        },
    );
}

#[test]
fn an_unsupported_shape_exits_one_with_r0605_and_its_span() {
    let installation = Installation::stage("unsupported-shape");
    let output = installation.check(&format!(
        "{READY}{MASK}ready(&\"x\");\nlet n = mask(3i32, 1i32);\n"
    ));
    assert_unsupported_shape(
        &output,
        &installation.root,
        &identity(&installation),
        (2, MASK.find("a & b").unwrap() + 1),
        (MASK.trim_end(), "a & b"),
    );
}

#[test]
fn a_shape_the_backend_does_not_lower_exits_one_with_r0605_and_its_exact_report() {
    let installation = Installation::stage("backend-shape");
    let output = installation.check("let n = 3i32 & 1i32;\n");
    assert_unsupported_shape(
        &output,
        &installation.root,
        &identity(&installation),
        (1, 9),
        ("let n = 3i32 & 1i32;", "3i32 & 1i32"),
    );
}

#[test]
fn an_unsupported_expectation_exits_one_with_r0605_and_its_span() {
    let installation = Installation::stage("unsupported-expectation");
    let output = installation.check("expect (5i32 & 3i32) == 1i32;\n");
    assert_unsupported_shape(
        &output,
        &installation.root,
        &identity(&installation),
        (1, 8),
        ("expect (5i32 & 3i32) == 1i32;", "(5i32 & 3i32) == 1i32"),
    );
}

#[test]
fn a_shift_exits_one_with_r0605_and_its_span() {
    let installation = Installation::stage("shift-refusal");
    let output = installation.check("let n = 3i32 << 1;\n");
    assert_unsupported_shape(
        &output,
        &installation.root,
        &identity(&installation),
        (1, 9),
        ("let n = 3i32 << 1;", "3i32 << 1"),
    );
}

#[test]
fn a_u64_equality_exits_one_with_r0605_and_its_span() {
    let installation = Installation::stage("u64-equality-refusal");
    let output = installation.check("expect 1u64 == 1u64;\n");
    assert_unsupported_shape(
        &output,
        &installation.root,
        &identity(&installation),
        (1, 8),
        ("expect 1u64 == 1u64;", "1u64 == 1u64"),
    );
}

#[test]
fn a_string_equality_exits_one_with_r0605_and_its_span() {
    let installation = Installation::stage("string-equality-refusal");
    let output = installation.check("expect \"a\" == \"a\";\n");
    assert_unsupported_shape(
        &output,
        &installation.root,
        &identity(&installation),
        (1, 8),
        ("expect \"a\" == \"a\";", "\"a\" == \"a\""),
    );
}

#[test]
fn a_generic_function_call_exits_one_with_r0605_and_its_span() {
    let installation = Installation::stage("generic-refusal");
    let output = installation.check("function f<T>(x: T): T { return x; }\nlet v = f(1i32);\n");
    assert_unsupported_shape(
        &output,
        &installation.root,
        &identity(&installation),
        (2, 9),
        ("let v = f(1i32);", "f(1i32)"),
    );
}

#[test]
fn a_propagate_operand_of_boolean_and_exits_one_with_r0605_and_its_span() {
    let installation = Installation::stage("propagate-and-refusal");
    let output = installation.check(
        "import std::option::Option;\nfunction b(): Option<bool> { return Option.Some(true); }\nfunction f(): Option<bool> { let x = true; let v = b()? && x; return Option.Some(v); }\nfunction drive(): i32 { f(); return 0i32; }\nlet v = drive();\n",
    );
    assert_unsupported_shape(
        &output,
        &installation.root,
        &identity(&installation),
        (3, 52),
        (
            "function f(): Option<bool> { let x = true; let v = b()? && x; return Option.Some(v); }",
            "b()? && x",
        ),
    );
}

#[test]
fn a_propagate_operand_of_boolean_not_exits_one_with_r0605_and_its_span() {
    let installation = Installation::stage("propagate-not-refusal");
    let output = installation.check(
        "import std::option::Option;\nfunction b(): Option<bool> { return Option.Some(true); }\nfunction f(): Option<bool> { let v = !(b()?); return Option.Some(v); }\nfunction drive(): i32 { f(); return 0i32; }\nlet v = drive();\n",
    );
    assert_unsupported_shape(
        &output,
        &installation.root,
        &identity(&installation),
        (3, 38),
        (
            "function f(): Option<bool> { let v = !(b()?); return Option.Some(v); }",
            "!(b()?)",
        ),
    );
}

#[test]
fn a_supported_expectation_exits_zero_with_no_report() {
    let installation = Installation::stage("supported-expectation");
    let output =
        installation.check("function one(): i32 { return 1i32; }\nexpect one() == 1i32;\n");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
}

#[test]
fn a_site_both_modes_refuse_is_reported_once() {
    let installation = Installation::stage("site-of-both-modes");
    let output = installation.check(&format!(
        "{MASK}let n = mask(3i32, 1i32);\nexpect mask(3i32, 1i32) == 2i32;\n"
    ));
    assert_unsupported_shape(
        &output,
        &installation.root,
        &identity(&installation),
        (1, MASK.find("a & b").unwrap() + 1),
        (MASK.trim_end(), "a & b"),
    );
}

#[test]
fn the_sites_of_either_mode_are_reported_once_each_in_source_order() {
    let installation = Installation::stage("sites-of-either-mode");
    let output = installation.check("let bad = 3i32 & 1i32;\nexpect (5i32 & 3i32) == 1i32;\n");
    let unsupported = (
        "R0605",
        "valid source whose shape the compiler cannot compile yet",
    );
    let wanted = format!(
        "{}{}",
        located(
            &installation,
            unsupported,
            (1, "let bad = 3i32 & 1i32;"),
            (11, 11)
        ),
        located(
            &installation,
            unsupported,
            (2, "expect (5i32 & 3i32) == 1i32;"),
            (8, 21)
        ),
    );
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(stderr(&output), wanted);
}

#[test]
fn mutual_recursion_from_startup_and_an_expectation_reports_nothing() {
    const EVEN: &str = "function even(n: i32): i32 { return odd(n); }";
    const ODD: &str = "function odd(n: i32): i32 { return even(n); }";
    let installation = Installation::stage("mutual-recursion-entered-from-two-bodies");
    let output = installation.check(&format!(
        "{EVEN}\n{ODD}\nlet v = even(1);\nexpect odd(1) == 1;\n"
    ));
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[test]
fn a_source_finding_beside_an_unsupported_expectation_is_reported_as_itself() {
    let installation = Installation::stage("finding-beside-expectation");
    let output = installation.check(&format!("{FINDING_LINE}\nexpect true == true;\n"));
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        stderr(&output),
        diagnostic(
            &installation,
            ("R0100", TYPE_MISMATCH),
            (1, FINDING_LINE),
            (FINDING_LINE.find("1i32").unwrap() + 1, 4)
        )
    );
}

const PROTOTYPES_WITH_UNSUPPORTED_EXPECTATIONS: [(&str, &str); 2] = [
    ("21-diagnostics/expect-failures.rill", "15:8"),
    ("21-diagnostics/locations.rill", "3:9"),
];

#[test]
fn the_prototypes_whose_expectations_are_unsupported_exit_one_with_r0605() {
    let prototypes = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../prototypes");
    for (name, place) in PROTOTYPES_WITH_UNSUPPORTED_EXPECTATIONS {
        let source = fs::read(prototypes.join(name)).unwrap();
        let installation = Installation::stage("prototype-expectations");
        let entry = installation.root.join("app/main.rill");
        fs::write(&entry, source).unwrap();
        let output = installation.rill(&["check", entry.to_str().unwrap()]);
        let report = stderr(&output);
        assert_eq!(output.status.code(), Some(1), "{name}: {report}");
        assert!(output.stdout.is_empty(), "{name}: {output:?}");
        assert!(
            report.starts_with(&format!(
                "error[R0605]: valid source whose shape the compiler cannot compile yet\n --> {}:{place}\n",
                identity(&installation)
            )),
            "{name}: {report}"
        );
    }
}

#[test]
fn every_ownership_finding_is_reported_in_source_order() {
    let installation = Installation::stage("every-finding");
    let output = installation.check(&format!("{READY}{REUSE}{REUSE_AGAIN}ready(&\"x\");\n"));
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    let entry = fs::canonicalize(installation.root.join("app/main.rill")).unwrap();
    let entry = entry.display();
    let report = |line: usize, source: &str, column: usize, name: &str| {
        format!(
            "error[R0200]: value used after it was moved\n --> {entry}:{line}:{column}\n  |\n{line} | {source}\n  | {}{}\n",
            " ".repeat(column - 1),
            "^".repeat(name.len())
        )
    };
    assert_eq!(
        stderr(&output),
        format!(
            "{}{}",
            report(2, REUSE.trim_end(), 70, "value"),
            report(3, REUSE_AGAIN.trim_end(), 73, "item")
        )
    );
}

#[test]
fn a_report_of_exactly_the_limit_omits_nothing_and_one_more_discloses_the_omission() {
    let findings = |count: usize| -> String {
        (0..count)
            .map(|index| format!("function f{index}(): bool {{ return 1i32; }}\n"))
            .collect()
    };
    for (count, omitted) in [
        (20, None),
        (21, Some("rill: 1 more reports omitted; the limit is 20\n")),
    ] {
        let installation = Installation::stage(&format!("limit-{count}"));
        let output = installation.check(&findings(count));
        assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
        let report = stderr(&output);
        assert_eq!(report.matches("error[R0100]").count(), 20, "{report}");
        assert_eq!(
            report.contains("more reports omitted"),
            omitted.is_some(),
            "{report}"
        );
        assert!(
            omitted.is_none_or(|line| report.ends_with(line)),
            "{report}"
        );
    }
}

#[test]
fn a_missing_entry_file_exits_two() {
    let installation = Installation::stage("missing-file");
    let missing = installation.root.join("app/absent.rill");
    let output = installation.rill(&["check", missing.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        stderr(&output),
        format!(
            "error[R0603]: entry '{}' is not a readable file\n",
            missing.display()
        )
    );
}

#[test]
fn a_bad_option_exits_two_before_anything_is_read() {
    let installation = Installation::stage("bad-option");
    let output = installation.rill(&["check", "--bogus"]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert_eq!(
        stderr(&output),
        "error[R0603]: command options are not supported; use 'rill --help'\n"
    );
}

#[test]
fn a_binary_outside_an_installation_fails_without_a_pass() {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let output = rill_test_support::run_staged(
        Command::new(env!("CARGO_BIN_EXE_rill")).args(["check", manifest]),
    )
    .unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(
        stderr(&output).starts_with("error[R0602]: ")
            && stderr(&output).contains("installed bin directory"),
        "{}",
        stderr(&output)
    );
}

fn assert_pin_mismatch_is_unavailable(name: &str, file: &str, message: &str) {
    let installation = Installation::stage(name);
    let path = installation.root.join(file);
    let mut bytes = fs::read(&path).unwrap();
    bytes.extend_from_slice(b"\n// not the pinned bytes\n");
    fs::write(&path, bytes).unwrap();
    let printed = fs::canonicalize(&path).unwrap();
    let output = installation.check("");
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        stderr(&output),
        format!("error[R0602]: {message}: {}\n", printed.display())
    );
}

#[test]
fn an_installed_source_that_differs_from_the_toolchain_pin_exits_one_as_unavailable() {
    assert_pin_mismatch_is_unavailable(
        "pin-source",
        "lib/rill/std/core.rill",
        "installed source differs from toolchain pin",
    );
}

#[test]
fn an_installed_error_storage_that_differs_from_the_toolchain_pin_exits_one_as_unavailable() {
    assert_pin_mismatch_is_unavailable(
        "pin-storage",
        &format!("lib/rill/runtime/{}/error.rs", support::TARGET),
        "installed error storage differs from toolchain pin",
    );
}

#[test]
fn an_installed_ownership_archive_that_differs_from_the_toolchain_pin_exits_one_as_unavailable() {
    assert_pin_mismatch_is_unavailable(
        "pin-archive",
        &format!(
            "lib/rill/runtime/{}/librill_ownership.rlib",
            support::TARGET
        ),
        "installed ownership archive differs from toolchain pin",
    );
}

#[test]
fn an_expression_nested_past_the_parser_limit_exits_three_as_a_loader_limit_with_no_code() {
    let installation = Installation::stage("loader-limit");
    let depth = ParseLimits::default().max_nesting + 1;
    let source = format!("let x = {}1i32{};\n", "(".repeat(depth), ")".repeat(depth));
    let output = installation.check(&source);
    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        stderr(&output),
        "rill: analysis is incomplete: reached the loader limit (loader work or storage budget exhausted); this is not a passed check\n"
    );
}

#[test]
fn a_program_past_the_analysis_work_limit_exits_three_naming_the_limit_with_no_code() {
    let installation = Installation::stage("analysis-limit");
    let work = AnalysisLimits::default().max_work;
    let source: String = (0..3_000)
        .map(|i| format!("function u{i}(): void {{ }}\n"))
        .collect();
    let output = installation.check(&source);
    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        stderr(&output),
        format!(
            "rill: analysis is incomplete: reached work {work} of {work}; this is not a passed check\n"
        )
    );
    assert_analysis_stopped(&installation, "typed");
}

#[cfg(feature = "llvm")]
#[test]
fn a_nested_borrow_match_stress_program_runs_at_the_default_work_limit() {
    let installation = Installation::stage("stress-r8-default-limit");
    support::install_runtime_archive(&installation.root);
    let output = installation.command("run", R8_STRESS);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stderr(&output), "");
    assert_eq!(
        std::str::from_utf8(&output.stdout).expect("UTF-8 output"),
        "ran\n"
    );
}

#[test]
fn a_nested_option_match_stress_program_checks_at_the_default_work_limit() {
    let installation = Installation::stage("stress-l5-default-limit");
    let output = installation.check(L5_STRESS);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    let report = stderr(&output);
    assert_eq!(
        report.matches("warning[R0702]:").count(),
        2,
        "exactly the two unreached blocked functions warn: {report}"
    );
    assert!(report.contains("the function `opt` "), "{report}");
    assert!(report.contains("the function `probe` "), "{report}");
    assert!(
        !report.contains("omitted"),
        "the limit is not reached: {report}"
    );
    assert!(!report.contains("error["), "{report}");
}

#[test]
fn a_program_past_the_ownership_limit_exits_three_with_no_code() {
    let installation = Installation::stage("ownership-limit");
    let locals: String = (0..500).map(|n| format!("let a{n} = 1i32;\n")).collect();
    let output = installation.check(&format!(
        "function f(): i32 {{\n{locals}return a0;\n}}\nlet s = f();\n"
    ));
    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        stderr(&output),
        "rill: analysis is incomplete: reached an analysis limit; this is not a passed check\n"
    );
    assert_analysis_stopped(&installation, "ownership");
}

fn assert_analysis_stopped(installation: &Installation, analysis: &str) {
    let entry = fs::canonicalize(installation.root.join("app/main.rill")).unwrap();
    let stopped = stopped_analysis(&installation.root, &entry);
    assert!(
        stopped.starts_with(&format!("stop {analysis} ")),
        "the {analysis} analysis did not stop first: {stopped}"
    );
}

#[test]
fn a_result_dropped_through_a_swapping_back_call_exits_one_with_r0103_and_its_exact_report() {
    let installation = Installation::stage("swap-back-call");
    let output = installation.check(
        "import std::result::Result;
function make(): Result<bool, bool> { return Result.Ok(true); }
function f<T, U>(x: T, y: U, again: bool): void { k(x, y, again); }
function k<A, B>(a: A, b: B, again: bool): void { if (again) { f(b, a, false); } else { let _ = a; } }
function start(): void { f(make(), 1i32, true); }
",
    );
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    let entry = fs::canonicalize(installation.root.join("app/main.rill")).unwrap();
    let body = "{ if (again) { f(b, a, false); } else { let _ = a; } }";
    assert_eq!(
        stderr(&output),
        format!(
            "error[R0103]: a Result is discarded when its scope ends\n --> {}:4:49\n  |\n4 | function k<A, B>(a: A, b: B, again: bool): void {body}\n  |                                                 {}\n",
            entry.display(),
            "^".repeat(body.len())
        )
    );
}

fn assert_the_assertion_refuses(test: &str, program: &str) {
    let installation = Installation::stage(test);
    let entry = installation.root.join("app/main.rill");
    fs::write(&entry, program).unwrap();
    assert_typed_publishes_no_finding(&installation.root, &fs::canonicalize(&entry).unwrap());
}

fn assert_the_assertion_refuses_beside_an_unsupported_line(test: &str, program: &str) {
    assert_the_assertion_refuses(
        test,
        &format!("{program}{POINT_LINE}\n{UNSUPPORTED_LINE}\n"),
    );
}

#[test]
#[should_panic(expected = "a source finding is present")]
fn the_unsupported_shape_assertion_refuses_a_program_with_a_body_finding() {
    assert_the_assertion_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_assertion_refuses_a_program_with_a_body_finding",
        "function f(): bool { return 1i32; }\n",
    );
}

#[test]
#[should_panic(expected = "a source finding is present")]
fn the_unsupported_shape_assertion_refuses_a_program_with_an_annotation_finding() {
    assert_the_assertion_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_assertion_refuses_a_program_with_an_annotation_finding",
        "type B = { x: Missing; };\n",
    );
}

#[test]
#[should_panic(expected = "a source finding is present")]
fn the_unsupported_shape_assertion_refuses_a_program_with_a_public_interface_finding() {
    assert_the_assertion_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_assertion_refuses_a_program_with_a_public_interface_finding",
        "type Hidden = { value: bool };\nexport enum Bad { Tag([Hidden,bool]) }\n",
    );
}

#[test]
#[should_panic(expected = "a source finding is present")]
fn the_unsupported_shape_assertion_refuses_a_program_with_a_discarded_result() {
    assert_the_assertion_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_assertion_refuses_a_program_with_a_discarded_result",
        "import std::{Result, Err};\nfunction f(): bool { let owed = Err<bool,i32>(1i32); return true; }\n",
    );
}

#[test]
#[should_panic(expected = "a source finding is present")]
fn the_unsupported_shape_assertion_refuses_a_program_with_a_declaration_issue() {
    assert_the_assertion_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_assertion_refuses_a_program_with_a_declaration_issue",
        "type A = { x: i32; x: i32; };\n",
    );
}

#[test]
#[should_panic(expected = "a source finding is present")]
fn the_unsupported_shape_assertion_refuses_a_program_with_a_duplicate_conversion_pair() {
    assert_the_assertion_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_assertion_refuses_a_program_with_a_duplicate_conversion_pair",
        "import std::convert::into;\nimport std::convert::into as from;\ntype Local = {};\nimplement into<Local>(value: bool): Local { return Local {}; }\nimplement from<Local>(value: bool): Local { return Local {}; }\n",
    );
}

#[test]
#[should_panic(expected = "a source finding is present")]
fn the_unsupported_shape_assertion_refuses_a_program_with_a_protected_conversion_pair() {
    assert_the_assertion_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_assertion_refuses_a_program_with_a_protected_conversion_pair",
        "import std::convert::into;\nimplement into<u8>(value: i32): u8 { return 0u8; }\n",
    );
}

#[test]
#[should_panic(expected = "a source finding is present")]
fn the_unsupported_shape_assertion_refuses_a_program_with_a_conversion_outside_its_endpoints_modules()
 {
    assert_the_assertion_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_assertion_refuses_a_program_with_a_conversion_outside_its_endpoints_modules",
        "import std::convert::into;\nimplement into<i32>(value: &string): i32 { return 0i32; }\n",
    );
}

#[test]
#[should_panic(expected = "a source finding is present")]
fn the_unsupported_shape_assertion_refuses_a_program_with_an_ownership_overlap() {
    assert_the_assertion_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_assertion_refuses_a_program_with_an_ownership_overlap",
        "import std::mutex::LockGuard;\nimport std::core::dispose as release;\ntype Payload = { id: i32; }\nimplement release(value: LockGuard<Payload>): void { }\n",
    );
}

#[test]
#[should_panic(expected = "a source finding is present")]
fn the_unsupported_shape_assertion_refuses_a_program_with_a_collection_overlap() {
    assert_the_assertion_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_assertion_refuses_a_program_with_a_collection_overlap",
        "import std::collection::List;\nimport std::iter::{OwnedListIter, iterate};\ntype Key = { value: i32 };\nimplement iterate<List<Key>, OwnedListIter<Key>>(source: List<Key>): OwnedListIter<Key> { while (true) {} }\n",
    );
}

#[test]
#[should_panic(expected = "a source finding is present")]
fn the_unsupported_shape_assertion_refuses_a_program_with_a_primitive_overlap() {
    assert_the_assertion_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_assertion_refuses_a_program_with_a_primitive_overlap",
        "import std::core::copy as clone;\nimplement clone(value: &i32): i32 { return *value; }\n",
    );
}

#[test]
#[should_panic(expected = "a source finding is present")]
fn the_unsupported_shape_assertion_refuses_a_program_with_a_closed_err_registration() {
    assert_the_assertion_refuses_beside_an_unsupported_line(
        "the_unsupported_shape_assertion_refuses_a_program_with_a_closed_err_registration",
        "import std::result::{Result, Err as Build};\nimport std::error::display;\ntype Local = {};\nimplement display(e: &Local): string { return \"local\"; }\nimplement<T> Build<T, Local>(e: Local): Result<T, Local> { return Build(e); }\n",
    );
}

#[test]
#[should_panic(expected = "a source finding is present")]
fn the_unsupported_shape_assertion_refuses_a_program_that_uses_a_value_after_it_moved() {
    assert_the_assertion_refuses(
        "the_unsupported_shape_assertion_refuses_a_program_that_uses_a_value_after_it_moved",
        "import std::log;\nlet s = \"a\";\nlog(s);\nlog(s);\n",
    );
}

#[test]
fn the_unsupported_shape_assertion_reads_a_clean_program_as_checked() {
    let installation = Installation::stage("assertion-reads-a-clean-program");
    let entry = installation.root.join("app/main.rill");
    fs::write(
        &entry,
        "function ready(text: &string): void {}\nready(&\"x\");\n",
    )
    .unwrap();
    let analysis = installed_analysis(&installation.root, &fs::canonicalize(&entry).unwrap());
    assert_eq!(
        analysis,
        [
            "analysis test_mode=false completion=Checked findings=[]",
            "analysis test_mode=true completion=Checked findings=[]"
        ]
    );
}

const RESULT_IMPORT: &str = "import std::result::{Result, Ok};\n";
const OK_FUNCTION: &str = "function ok(): Result<bool, string> { return Ok(true); }\n";

fn assert_one_finding(
    test: &str,
    source: &str,
    (code, message): (&str, &str),
    (line, column, width): (usize, usize, usize),
) {
    let text = source.lines().nth(line - 1).unwrap().to_owned();
    assert_reports(test, source, |installation| {
        diagnostic(
            installation,
            (code, message),
            (line, &text),
            (column, width),
        )
    });
}

#[test]
fn a_break_or_continue_outside_a_loop_is_a_transfer_without_a_target() {
    let message = "a break or continue must be inside a loop of the same function";
    assert_one_finding(
        "break-outside-loop",
        "function f(): void { break; }\n",
        ("R0110", message),
        (1, 22, 6),
    );
    assert_one_finding(
        "continue-outside-loop",
        "function f(): void { continue; }\n",
        ("R0110", message),
        (1, 22, 9),
    );
}

#[test]
fn a_return_at_startup_is_a_transfer_without_a_target() {
    assert_one_finding(
        "return-at-startup",
        "return;\n",
        ("R0110", "a return must be inside a function"),
        (1, 1, 7),
    );
}

#[test]
fn a_propagation_no_enclosing_function_can_receive_is_a_transfer_without_a_target() {
    let message = "no enclosing function can receive the failure this ? passes on";
    let option =
        "import std::option::Option;\nfunction o(): Option<i32> { return Option.Some(1i32); }\n";
    let cases = [
        (
            "propagate-at-startup",
            format!("{RESULT_IMPORT}{OK_FUNCTION}let x = ok()?;\n"),
            (3, 9, 5),
        ),
        (
            "propagate-in-expectation",
            format!("{RESULT_IMPORT}{OK_FUNCTION}expect ok()?;\n"),
            (3, 8, 5),
        ),
        (
            "propagate-in-non-result-function",
            format!(
                "{RESULT_IMPORT}{OK_FUNCTION}function f(): i32 {{ let x = ok()?; return 1i32; }}\n"
            ),
            (3, 29, 5),
        ),
        (
            "propagate-option-in-result-function",
            format!(
                "{RESULT_IMPORT}{option}function f(): Result<i32, string> {{ let x = o()?; return Ok(x); }}\n"
            ),
            (4, 45, 4),
        ),
        (
            "infix-in-non-result-function",
            format!(
                "{RESULT_IMPORT}{OK_FUNCTION}function f(): i32 {{ let x = ok() ? \"e\"; return 1i32; }}\n"
            ),
            (3, 29, 10),
        ),
    ];
    for (name, source, place) in cases {
        assert_one_finding(name, &source, ("R0110", message), place);
    }
}

#[test]
fn a_propagation_on_something_that_is_not_an_owned_result_or_option_is_a_type_mismatch() {
    let message = "a ? needs an owned Result or Option, which this is not";
    let cases = [
        (
            "propagate-i32",
            format!(
                "{RESULT_IMPORT}function f(): Result<i32, string> {{ let x = 1i32?; return Ok(x); }}\n"
            ),
            (2, 45, 5),
        ),
        (
            "propagate-user-type",
            format!(
                "{RESULT_IMPORT}type Local = {{}};\nfunction f(l: Local): Result<i32, string> {{ let x = l?; return Ok(1i32); }}\n"
            ),
            (3, 53, 2),
        ),
        (
            "propagate-borrowed-result",
            format!(
                "{RESULT_IMPORT}function f(r: &Result<i32, string>): Result<i32, string> {{ let x = r?; return Ok(1i32); }}\n"
            ),
            (2, 68, 2),
        ),
        (
            "infix-left-not-result",
            format!(
                "{RESULT_IMPORT}function f(): Result<i32, string> {{ let x = 1i32 ? \"e\"; return Ok(x); }}\n"
            ),
            (2, 45, 10),
        ),
    ];
    for (name, source, place) in cases {
        assert_one_finding(name, &source, ("R0100", message), place);
    }
}

#[test]
fn a_guard_that_binds_an_error_on_an_option_is_a_type_mismatch() {
    assert_one_finding(
        "guard-error-on-option",
        "import std::option::Option;\nfunction o(): Option<i32> { return Option.Some(1i32); }\nfunction f(): void { guard let x = o() else (e) { return; } }\n",
        (
            "R0100",
            "an error binding needs a Result; an Option has no error",
        ),
        (3, 46, 1),
    );
}

#[test]
fn an_err_whose_cause_is_not_an_err_is_a_type_mismatch() {
    assert_one_finding(
        "err-cause-not-err",
        "import std::result::{Result, Err};\nfunction f(): Result<i32, string> { return Err(\"a\", 1i32); }\n",
        ("R0100", "the cause of an Err must itself be an Err"),
        (2, 53, 4),
    );
}

type Place = (usize, usize, usize);

fn assert_findings(test: &str, source: &str, findings: &[(&str, &str, Place)]) {
    assert_reports(test, source, |installation| {
        findings
            .iter()
            .map(|&(code, message, (line, column, width))| {
                let text = source.lines().nth(line - 1).unwrap();
                diagnostic(installation, (code, message), (line, text), (column, width))
            })
            .collect()
    });
}

fn assert_findings_beside(
    test: &str,
    (name, beside): (&str, &str),
    source: &str,
    findings: &[(&str, &str, Place)],
) {
    let installation = Installation::stage(test);
    fs::write(installation.root.join("app").join(name), beside).unwrap();
    let output = installation.check(source);
    let expected: String = findings
        .iter()
        .map(|&(code, message, (line, column, width))| {
            let text = source.lines().nth(line - 1).unwrap();
            diagnostic(
                &installation,
                (code, message),
                (line, text),
                (column, width),
            )
        })
        .collect();
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(stderr(&output), expected);
}

#[test]
fn a_syntax_error_is_r0001_with_a_readable_message() {
    assert_findings(
        "syntax-error-message",
        "let = ;\n",
        &[("R0001", "expected pattern", (1, 5, 1))],
    );
}

#[test]
fn a_lexical_error_names_its_problem_in_words() {
    assert_findings(
        "lexical-unclosed-literal",
        "let s = \"abc;\n",
        &[("R0001", "this literal is not closed", (1, 9, 5))],
    );
    assert_findings(
        "lexical-invalid-number",
        "let n = 1__2;\n",
        &[("R0002", "this number is not valid", (1, 9, 4))],
    );
}

#[test]
fn an_expectation_below_module_level_is_a_misplaced_expectation() {
    let message = "an expect declaration must be at the top level of a module";
    let cases = [
        (
            "expect-in-function",
            "function f(): void {\n  expect true;\n}\n",
            (2, 3, 6),
        ),
        ("expect-in-block", "{\n  expect true;\n}\n", (2, 3, 6)),
        (
            "expect-in-closure",
            "let f = () => { expect true; };\n",
            (1, 17, 6),
        ),
        (
            "expect-in-loop",
            "while (true) { expect true; }\n",
            (1, 16, 6),
        ),
    ];
    for (name, source, place) in cases {
        assert_findings(name, source, &[("R0102", message, place)]);
    }
}

#[test]
fn a_name_that_resolves_to_something_unusable_there_is_r0408() {
    let cases = [
        (
            "implement-a-function",
            "function g(a: i32): i32 { return a; }\nimplement g(a: i32): i32 { return a; }\n",
            "implementation target is not a body-less family",
            (2, 1, 38),
        ),
        (
            "module-as-type",
            "import std::result;\ntype B = { x: result };\n",
            "this name is not a type",
            (2, 15, 6),
        ),
        (
            "record-as-variant-parent",
            "type R = { v: i32 };\nfunction f(x: R.A): void {}\n",
            "a variant must belong to an enum",
            (2, 15, 3),
        ),
    ];
    for (name, source, message, place) in cases {
        assert_findings(name, source, &[("R0408", message, place)]);
    }
}

#[test]
fn err_named_as_a_value_is_r0408_with_the_arrow_form_in_its_help_and_not_its_message() {
    let source = "import std::result::Err;\nlet f = Err;\n";
    assert_reports("err-as-a-value", source, |installation| {
        format!(
            "{}  = help: write (value) => Err(value) to adapt it\n",
            diagnostic(
                installation,
                ("R0408", "Err is not a function value"),
                (2, "let f = Err;"),
                (9, 3)
            )
        )
    });
}

#[test]
fn a_name_that_resolves_to_nothing_in_its_position_is_r0400() {
    let cases = [
        (
            "function-as-type",
            "function g(): void {}\ntype B = { x: g };\n",
            "the type is not defined",
            (2, 15, 1),
        ),
        (
            "missing-variant",
            "enum E { A }\nfunction f(x: E.B): void {}\n",
            "the enum has no variant with this name",
            (2, 15, 3),
        ),
    ];
    for (name, source, message, place) in cases {
        assert_findings(name, source, &[("R0400", message, place)]);
    }
}

#[test]
fn a_private_type_in_an_annotation_is_r0401() {
    assert_findings_beside(
        "private-type",
        ("helper.rill", "type Hidden = {};\n"),
        "import helper;\ntype B = { x: helper::Hidden };\n",
        &[("R0401", "the type is private", (2, 15, 14))],
    );
}

#[test]
fn a_malformed_type_parameter_list_or_application_is_r0104() {
    let cases = [
        (
            "excess-type-arguments",
            "type Box<T> = { v: T };\ntype B = { x: Box<i32, i32> };\n",
            "more type arguments are given than the type takes",
            (2, 15, 13),
        ),
        (
            "non-trailing-default",
            "type B<T = i32, U> = { v: U };\n",
            "a type parameter with a default cannot come before one without",
            (1, 17, 1),
        ),
        (
            "default-names-a-later-parameter",
            "type B<T = U, U = i32> = { v: T };\n",
            "this default names a type parameter that is not visible here",
            (1, 12, 1),
        ),
    ];
    for (name, source, message, place) in cases {
        assert_findings(name, source, &[("R0104", message, place)]);
    }
}

#[test]
fn two_names_in_one_scope_are_r0403() {
    let cases = [
        (
            "duplicate-type-parameter",
            "type B<T, T> = { v: T };\n",
            "this type parameter name is already used",
            (1, 11, 1),
        ),
        (
            "duplicate-local-type",
            "function f(): void { type A = {}; type A = {}; }\n",
            "this name is already declared in this scope",
            (1, 35, 12),
        ),
        (
            "duplicate-value-binding",
            "function f(): void { let x = 1i32; let x = 2i32; }\n",
            "this name is already bound in this scope",
            (1, 36, 13),
        ),
    ];
    for (name, source, message, place) in cases {
        assert_findings(name, source, &[("R0403", message, place)]);
    }
    assert_findings(
        "duplicate-variant-and-its-use",
        "enum E { A, A }\nfunction f(x: E.A): void {}\n",
        &[
            (
                "R0403",
                "another member of this declaration has the same name",
                (1, 13, 1),
            ),
            ("R0403", "more than one variant has this name", (2, 15, 3)),
        ],
    );
}

#[test]
fn an_invalid_conversion_registration_is_r0315() {
    let message_destination = "this conversion names no destination type";
    let cases = [
        (
            "conversion-without-destination",
            "import std::convert::into;\ntype Local = {};\nimplement into(value: bool): Local { return Local {}; }\n",
            message_destination,
            (3, 1, 34),
        ),
        (
            "conversion-signature-does-not-fit",
            "import std::convert::into;\ntype Local = {};\nimplement into<Local>(value: bool): bool { return true; }\n",
            "this conversion's signature does not fit its family",
            (3, 1, 40),
        ),
        (
            "conversion-error-underdetermined",
            "import std::convert::tryInto;\nimport std::result::Result;\ntype NoRoute = {};\nimplement<E> tryInto<NoRoute>(text: string): Result<NoRoute, E> where noBorrow(E) { while (true) {} }\n",
            "this fallible conversion does not determine its error type",
            (4, 1, 81),
        ),
    ];
    for (name, source, message, place) in cases {
        assert_findings(name, source, &[("R0315", message, place)]);
    }
}

const CLOSED_ERR_IMPLEMENTATION: &str = "import std::result::{Result, Err as Build};\nimport std::error::display;\ntype Local = {};\nimplement display(e: &Local): string { return \"local\"; }\nimplement<T> Build<T, Local>(e: Local): Result<T, Local> { return Build(e); }\n";

#[test]
fn an_implementation_of_the_closed_err_constructor_prints_one_report_r0503() {
    assert_findings(
        "closed-err-implementation",
        CLOSED_ERR_IMPLEMENTATION,
        &[(
            "R0503",
            "a standard constructor that no implementation may replace has an implementation here",
            (5, 1, 56),
        )],
    );
}

#[test]
fn the_closed_err_implementation_grants_no_typed_receipt() {
    let installation = Installation::stage("closed-err-no-receipt");
    let entry = installation.root.join("app/main.rill");
    fs::write(&entry, CLOSED_ERR_IMPLEMENTATION).unwrap();
    let analysis = installed_analysis(&installation.root, &fs::canonicalize(&entry).unwrap());
    for line in analysis {
        assert!(!line.contains("completion=Checked"), "{line}");
        assert!(line.contains("R0503"), "{line}");
    }
}

#[test]
fn a_path_that_falls_through_without_a_result_is_r0109() {
    assert_findings(
        "return-coverage",
        "function choose(b: bool): i32 { if (b) { return 1i32; } if (!b) { return 2i32; } }\n",
        &[("R0109", "not every path returns a value", (1, 31, 52))],
    );
    assert_findings(
        "guard-fallthrough",
        "function f(b: bool): void { guard b else { while (true) { break; } } }\n",
        &[(
            "R0109",
            "a guard here can fall through without a result",
            (1, 29, 40),
        )],
    );
}

#[test]
fn a_missing_context_is_r0301() {
    assert_findings(
        "insufficient-context",
        "function stop(): never { while (true) {} }\ntype Box<T> = { value: T };\nlet stalled = Box { value: stop() };\n",
        &[("R0301", "the type cannot be inferred here", (3, 15, 21))],
    );
}

#[test]
fn an_implementation_outside_its_permitted_module_is_r0305() {
    assert_findings_beside(
        "unauthorized-implementation",
        (
            "helper.rill",
            "export function describe<T>(value: &T): string;\n",
        ),
        "import helper::describe;\nimplement describe(value: &i32): string { return \"i32\"; }\n",
        &[(
            "R0305",
            "this implementation is not allowed in this module",
            (2, 1, 39),
        )],
    );
}

#[test]
fn the_wrong_number_of_components_is_r0107() {
    assert_findings(
        "call-arity",
        "function g(a: i32): i32 { return a; }\nlet x = g(1i32, 2i32);\n",
        &[(
            "R0107",
            "the call has the wrong number of arguments",
            (2, 9, 13),
        )],
    );
    assert_findings(
        "tuple-index",
        "function f(t: [i32, bool]): i32 { return t[2]; }\n",
        &[("R0107", "the tuple has no such position", (1, 44, 1))],
    );
}

#[test]
fn a_write_to_a_read_only_place_is_r0108() {
    assert_findings(
        "read-only",
        "function f(x: i32): void { x = 2i32; }\n",
        &[("R0108", "this place is read-only", (1, 28, 9))],
    );
}

#[test]
fn a_write_to_an_immutable_local_is_r0108() {
    assert_findings(
        "immutable-local",
        "let x = 1i32;\nx = 2i32;\n",
        &[("R0108", "this place is read-only", (2, 1, 9))],
    );
    assert_findings(
        "immutable-local-compound",
        "let x = 1i32;\nx += 2i32;\n",
        &[("R0108", "this place is read-only", (2, 1, 10))],
    );
}

#[test]
fn a_record_written_with_missing_or_repeated_fields_is_r0105() {
    assert_findings(
        "missing-field",
        "type P = { x: i32; y: i32; };\nlet p = P { x: 1i32 };\n",
        &[("R0105", "a field is missing", (2, 9, 13))],
    );
    assert_findings(
        "duplicate-field-literal",
        "type P = { x: i32; y: i32; };\nlet p = P { x: 1i32, x: 2i32, y: 3i32 };\n",
        &[("R0105", "a field is written twice", (2, 22, 7))],
    );
}

#[test]
fn an_incomplete_or_refutable_pattern_is_r0106() {
    assert_findings(
        "non-exhaustive",
        "function f(): i32 { return match (true) { true => 1i32 }; }\n",
        &[("R0106", "the match does not cover every case", (1, 28, 29))],
    );
    assert_findings(
        "refutable-binding",
        "enum E { V(bool, bool) }\nfunction f(v: E): void { let E.V(true, _) = v; }\n",
        &[("R0106", "this pattern can fail to match", (2, 30, 12))],
    );
}

#[test]
fn a_variant_written_through_a_variant_typed_place_is_r0100() {
    assert_findings(
        "tag-change",
        "enum E { A { x: i32 }, B }\ntype R = { e: E };\nfunction f(r: &mut R): void { match (r.e) { E.A {} => { r.e = E.B; }, E.B => {} }; }\n",
        &[
            ("R0100", "a variant cannot be changed here", (3, 57, 10)),
            (
                "R0100",
                "the type of this value is not the type expected here",
                (3, 63, 3),
            ),
        ],
    );
}

const STOP_TEST: &str = "the_analysis_that_stops_on_the_entry_is_printed";

#[test]
#[ignore = "runs only as the staged child of stopped_analysis"]
fn the_analysis_that_stops_on_the_entry_is_printed() {
    let Some(entry) = std::env::var_os(support::PROBE_ENTRY) else {
        return;
    };
    let limits = AnalysisLimits::default();
    let request = InstalledRequest {
        entry: entry.into(),
        target: support::TARGET.into(),
        options: Default::default(),
        test_mode: false,
        limits: Default::default(),
    };
    let graph = loader::load_installed(request).expect("the entry loads");
    let line = match analyze_typed(&graph, limits) {
        Run::ResourceLimit(limited) => {
            format!("typed {:?}", limited.statistics())
        }
        Run::Finished(typed) => {
            let spent = typed.statistics();
            match typed
                .receipt()
                .map(|receipt| analyze_ownership(&receipt, limits))
            {
                None => format!("none: typed finished without a receipt {spent:?}"),
                Some(Run::ResourceLimit(limited)) => {
                    format!("ownership {:?} after typed {spent:?}", limited.statistics())
                }
                Some(Run::Finished(report)) => {
                    format!("none: both finished {spent:?} {:?}", report.statistics())
                }
            }
        }
    };
    println!("stop {line}");
}

fn stopped_analysis(prefix: &std::path::Path, entry: &std::path::Path) -> String {
    let lines = support::staged_probe(prefix, entry, STOP_TEST, "stop ");
    let [line] = lines.as_slice() else {
        panic!("the staged analysis ran no test: {lines:?}");
    };
    line.clone()
}

const GUARD_RELAY: &str = "function t(): bool { return true; }";
const GUARD_KEEP: &str = "function keep(slot: &mut &bool, input: &bool): void { *slot = input; }";
const GUARD_SIGNATURE: &str = "function u(slot: &mut &bool, input: &bool, enter: bool): void";
const GUARD_CONDITIONS: [&str; 5] = [
    "if (true) {}",
    "if (t()) {}",
    "let c = true; if (c) {}",
    "if (1i32 < 2i32) {}",
    "match (1i32) { 1 => {}, _ => {} };",
];

fn marked_guard(condition: &str) -> String {
    format!(
        "{GUARD_SIGNATURE} {{ let flag = true; {condition} *slot = &flag; while (enter) {{ continue; }} *slot = input; }}"
    )
}

fn guard_startup_source(condition: &str) -> String {
    format!(
        "import std::log;\n{GUARD_RELAY}\n{}\nlet a = true; let b = false; let mut slot = &a; u(&mut slot, &b, false); log(\"x\");\n",
        marked_guard(condition)
    )
}

fn guard_viacaller_source(condition: &str) -> String {
    format!(
        "import std::log;\n{GUARD_RELAY}\n{}\nfunction w(): void {{ let a = true; let b = false; let mut slot = &a; u(&mut slot, &b, false); }}\nw(); log(\"x\");\n",
        marked_guard(condition)
    )
}

fn guard_expect_source(condition: &str) -> String {
    format!(
        "import std::log;\n{GUARD_RELAY}\n{}\nfunction w(): bool {{ let a = true; let b = false; let mut slot = &a; u(&mut slot, &b, false); return true; }}\nexpect w() == true;\nlog(\"x\");\n",
        marked_guard(condition)
    )
}

fn guard_uncalled_source(condition: &str) -> String {
    format!(
        "import std::log;\n{GUARD_RELAY}\n{}\nlog(\"x\");\n",
        marked_guard(condition)
    )
}

fn assert_guarded_call_reported(test: &str, source: &str, place: (usize, usize), marked: &str) {
    for command in COMMANDS {
        let installation = Installation::stage(&format!("{test}-{command}"));
        let output = installation.command(command, source);
        assert_unsupported_shape(
            &output,
            &installation.root,
            &identity(&installation),
            place,
            (source.lines().nth(place.0 - 1).unwrap(), marked),
        );
        assert_eq!(installation.files(), ["main.rill"]);
    }
}

#[test]
fn a_call_to_a_marked_function_reports_r0605_at_the_call_from_startup() {
    for condition in GUARD_CONDITIONS {
        assert_guarded_call_reported(
            "guard-startup",
            &guard_startup_source(condition),
            (4, 49),
            "u(&mut slot, &b, false)",
        );
    }
}

#[test]
fn a_call_to_a_marked_function_through_another_function_reports_r0605_at_the_call() {
    for condition in GUARD_CONDITIONS {
        assert_guarded_call_reported(
            "guard-viacaller",
            &guard_viacaller_source(condition),
            (4, 70),
            "u(&mut slot, &b, false)",
        );
    }
}

#[test]
fn a_call_to_a_marked_function_from_an_expectation_reports_r0605_at_the_call() {
    for condition in GUARD_CONDITIONS {
        let source = guard_expect_source(condition);
        for command in GUARD_EXPECT_COMMANDS {
            let installation = Installation::stage(&format!("guard-expect-{command}"));
            let output = installation.command(command, &source);
            assert_unsupported_shape(
                &output,
                &installation.root,
                &identity(&installation),
                (4, 70),
                (source.lines().nth(3).unwrap(), "u(&mut slot, &b, false)"),
            );
            assert_eq!(installation.files(), ["main.rill"]);
        }
    }
}

#[test]
fn an_unsupported_call_before_the_marked_call_keeps_r0605_at_the_unsupported_call() {
    let marked = marked_guard("if (true) {}");
    assert_guarded_call_reported(
        "guard-a",
        &format!(
            "import std::log;\n{GUARD_KEEP}\n{marked}\nlet a = true; let b = false; let mut slot = &a; keep(&mut slot, &b); u(&mut slot, &b, false); log(\"x\");\n"
        ),
        (4, 49),
        "keep(&mut slot, &b)",
    );
    assert_guarded_call_reported(
        "guard-b",
        &format!(
            "import std::log;\n{GUARD_KEEP}\n{marked}\nfunction w(): void {{ let a = true; let b = false; let mut slot = &a; u(&mut slot, &b, false); }}\nlet a = true; let b = false; let mut slot = &a; keep(&mut slot, &b); w(); log(\"x\");\n"
        ),
        (5, 49),
        "keep(&mut slot, &b)",
    );
}

#[test]
fn two_callers_of_marked_functions_report_r0605_at_the_first_called_marked_call() {
    let source = format!(
        "import std::log;\nfunction v(slot: &mut &bool, input: &bool, enter: bool): void {{ let flag = true; if (1i32 < 2i32) {{}} *slot = &flag; while (enter) {{ continue; }} *slot = input; }}\n{}\nfunction w2(): void {{ let a = true; let b = false; let mut slot = &a; v(&mut slot, &b, false); }}\nfunction w1(): void {{ let a = true; let b = false; let mut slot = &a; u(&mut slot, &b, false); }}\nw1(); w2(); log(\"x\");\n",
        marked_guard("if (true) {}")
    );
    assert_guarded_call_reported("guard-d2", &source, (5, 71), "u(&mut slot, &b, false)");
}

#[test]
fn both_branch_orders_keep_r0605_at_the_first_unsupported_call() {
    let marked = marked_guard("if (true) {}");
    assert_guarded_call_reported(
        "guard-f",
        &format!(
            "import std::log;\n{GUARD_KEEP}\n{marked}\nfunction w(q: bool): void {{ let a = true; let b = false; let mut slot = &a; if (q) {{ u(&mut slot, &b, false); }} else {{ keep(&mut slot, &b); }} }}\nw(true);\nlog(\"x\");\n"
        ),
        (4, 86),
        "u(&mut slot, &b, false)",
    );
    assert_guarded_call_reported(
        "guard-g",
        &format!(
            "import std::log;\n{GUARD_KEEP}\n{marked}\nfunction w(q: bool): void {{ let a = true; let b = false; let mut slot = &a; if (q) {{ keep(&mut slot, &b); }} else {{ u(&mut slot, &b, false); }} }}\nw(true);\nlog(\"x\");\n"
        ),
        (4, 86),
        "keep(&mut slot, &b)",
    );
}

#[test]
fn an_uncalled_function_without_a_delivery_judgment_still_passes_check() {
    let mut sources: Vec<String> = GUARD_CONDITIONS
        .iter()
        .map(|condition| guard_uncalled_source(condition))
        .collect();
    sources.push(
        "import std::log;\nfunction u(first: &mut &bool, second: &mut &bool, input: &bool): void { let flag = true; *first = &flag; *second = &flag; *first = input; *second = input; }\nlog(\"x\");\n"
            .to_string(),
    );
    for source in &sources {
        let installation = Installation::stage("guard-uncalled-check");
        let output = installation.check(source);
        let report = stderr(&output);
        assert_eq!(output.status.code(), Some(0), "{report}");
        assert_eq!(
            report.matches("warning[R0702]:").count(),
            1,
            "the uncalled function warns once: {report}"
        );
        assert!(report.contains("the function `u` "), "{report}");
    }
}

#[test]
fn a_call_to_a_marked_delivery_point_reports_r0605_at_the_call() {
    let source = "import std::log;\nfunction u(slot: &mut &bool, input: &bool): void { let flag = true; *slot = &flag; log(\"owned\"); *slot = input; }\nlet a = true; let b = false; let mut slot = &a; u(&mut slot, &b); log(\"x\");\n"
        .to_string();
    assert_guarded_call_reported("guard-delivery-point", &source, (3, 49), "u(&mut slot, &b)");
}

fn r0702(
    installation: &Installation,
    message: &str,
    line: usize,
    source: &str,
    primary: (usize, usize),
    note: Option<(&str, Option<(usize, usize)>)>,
) -> String {
    let entry = fs::canonicalize(installation.root.join("app/main.rill")).unwrap();
    let (column, width) = primary;
    let mut report = format!(
        "warning[R0702]: {message}\n --> {}:{line}:{column}\n",
        entry.display()
    );
    report.push_str(&format!(
        "  |\n{} | {}\n  | {}{}\n",
        line,
        source,
        " ".repeat(column - 1),
        "^".repeat(width)
    ));
    if let Some((text, Some((column, width)))) = note {
        report.push_str(&format!(
            "  = note: {text}\n --> {}:{line}:{column}\n",
            entry.display()
        ));
        report.push_str(&format!(
            "  |\n{} | {}\n  | {}{}\n",
            line,
            source,
            " ".repeat(column - 1),
            "^".repeat(width)
        ));
    } else if let Some((text, None)) = note {
        report.push_str(&format!("  = note: {text}\n"));
    }
    report.push_str(&format!("  = note: {NOT_REACHED_NOTE}\n"));
    report
}

const NOT_FULLY_CHECKED: &str =
    "was not fully checked, so ownership errors in it may not be reported";
const CONSTRUCT_NOTE: &str = "the ownership check does not support this yet";
const DECLARATION_NOTE: &str =
    "the ownership check does not support a declaration of this form yet";
const CANCELLATION_NOTE: &str =
    "the ownership check could not decide whether this is safe if the function is cancelled";
const NOT_REACHED_NOTE: &str = "neither the entry file's startup nor an expectation reaches it";
const DISPOSE_NO_DROP_NOTE: &str = "the ownership check reads a dispose body only where code it could follow drops a value known to be of this type, and it found none";

#[test]
fn a_list_literal_in_an_unreached_body_warns_r0702_without_changing_acceptance() {
    let installation = Installation::stage("r0702-list");
    let source = "function g(): void { let l = [1i32]; }\n";
    let output = installation.check(source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    assert_eq!(
        report,
        r0702(
            &installation,
            &format!("the function `g` {NOT_FULLY_CHECKED}"),
            1,
            "function g(): void { let l = [1i32]; }",
            (10, 1),
            Some((CONSTRUCT_NOTE, Some((30, 6))))
        ),
    );
}

#[test]
fn an_i64_sum_in_an_unreached_body_warns_r0702_without_changing_acceptance() {
    let installation = Installation::stage("r0702-i64");
    let source = "function k(): i64 { return 1i64 + 2i64; }\n";
    let output = installation.check(source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    assert_eq!(
        report,
        r0702(
            &installation,
            &format!("the function `k` {NOT_FULLY_CHECKED}"),
            1,
            "function k(): i64 { return 1i64 + 2i64; }",
            (10, 1),
            Some((CONSTRUCT_NOTE, Some((28, 11))))
        ),
    );
}

#[test]
fn an_arrow_in_an_unreached_body_warns_r0702_without_changing_acceptance() {
    let installation = Installation::stage("r0702-arrow");
    let source = "function f(): void { let a = (x: i32): i32 => x; }\n";
    let output = installation.check(source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    assert_eq!(
        report,
        r0702(
            &installation,
            &format!("the function `f` {NOT_FULLY_CHECKED}"),
            1,
            "function f(): void { let a = (x: i32): i32 => x; }",
            (10, 1),
            Some((CONSTRUCT_NOTE, Some((30, 18))))
        ),
    );
}

#[test]
fn an_unnamed_implement_body_and_a_cancelled_function_warn_r0702_without_an_inner_site() {
    let installation = Installation::stage("r0702-implement-mark");
    let source = include_str!("../../../tests/cost/list-contents/looped.rill");
    let output = installation.check(source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    assert_eq!(
        report.matches("warning[R0702]:").count(),
        2,
        "the implement body and the cancelled function: {report}"
    );
    assert!(
        report.contains(&format!(
            "this implementation of `retain` {NOT_FULLY_CHECKED}"
        )),
        "the implement body names its family: {report}"
    );
    assert!(
        report.contains(&format!("the function `looped` {NOT_FULLY_CHECKED}")),
        "the cancellation mark names the function: {report}"
    );
    assert!(
        report
            .matches(&format!("  = note: {DECLARATION_NOTE}\n"))
            .count()
            == 1
            && report
                .matches(&format!("  = note: {CANCELLATION_NOTE}\n"))
                .count()
                == 1,
        "each warning carries its own reason note: {report}"
    );
    assert!(
        report
            .matches(&format!("  = note: {NOT_REACHED_NOTE}\n"))
            .count()
            == 2,
        "every warning ends with the unreached note: {report}"
    );
    assert!(
        !report.contains(CONSTRUCT_NOTE),
        "neither warning has an inner construct: {report}"
    );
}

#[test]
fn a_function_unchecked_only_through_its_callee_is_not_named_and_the_callee_is() {
    let installation = Installation::stage("r0702-inherited");
    let source = "function g(): void { let l = [1i32]; }\nfunction h(): void { g(); }\n";
    let output = installation.check(source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    assert_eq!(
        report.matches("warning[R0702]:").count(),
        1,
        "only the callee warns: {report}"
    );
    assert!(report.contains("the function `g` "), "{report}");
    assert!(!report.contains("`h`"), "{report}");
}

#[test]
fn a_refused_program_with_an_unchecked_function_prints_no_r0702() {
    let installation = Installation::stage("r0702-refused");
    let source = "function g(): void { let l = [1i32]; }\nfunction m(): i64 { return 1i64 + 2i64; }\nlet y = m();\n";
    let output = installation.check(source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{report}");
    assert!(
        report.contains("error[R0605]:"),
        "the reached blocked function refuses the program: {report}"
    );
    assert!(
        !report.contains("R0702"),
        "a refusal carries no warning: {report}"
    );
}

#[test]
fn more_than_twenty_unchecked_functions_print_twenty_and_the_omission_line() {
    let installation = Installation::stage("r0702-limit");
    let mut source = String::new();
    for index in 1..=21 {
        source.push_str(&format!(
            "function f{index:02}(): void {{ let l = [1i32]; }}\n"
        ));
    }
    let output = installation.check(&source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    assert_eq!(
        report.matches("warning[R0702]:").count(),
        20,
        "the limit prints twenty warnings: {report}"
    );
    assert!(
        report.contains("the function `f01` "),
        "the first twenty print, f01 among them: {report}"
    );
    assert!(
        !report.contains("`f21`"),
        "the last function is the one omitted: {report}"
    );
    assert!(
        report.ends_with("rill: 1 more reports omitted; the limit is 20\n"),
        "the omission line follows the warnings: {report}"
    );
}

#[test]
fn r0702_warnings_keep_module_path_order_across_modules() {
    let installation = Installation::stage("r0702-order");
    fs::write(
        installation.root.join("app").join("alpha.rill"),
        "export function fa(): void { let l = [1i32]; }\n",
    )
    .unwrap();
    fs::write(
        installation.root.join("app").join("zeta.rill"),
        "export function fz(): void { let l = [1i32]; }\n",
    )
    .unwrap();
    let source = "import zeta::fz;\nimport alpha::fa;\nfunction fm(): void { let l = [1i32]; }\n";
    let output = installation.check(source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    let position = |name: &str| {
        report
            .find(&format!("the function `{name}` "))
            .unwrap_or_else(|| panic!("{name} is not named: {report}"))
    };
    let (fa, fm, fz) = (position("fa"), position("fm"), position("fz"));
    assert!(
        fa < fm && fm < fz,
        "module path order alpha, main, zeta regardless of import order: {report}"
    );
}

#[test]
fn a_caller_that_only_inherits_a_cancellation_mark_is_not_named() {
    let installation = Installation::stage("r0702-mark-caller");
    let source = "function u(slot: &mut &bool, input: &bool, enter: bool): void { let flag = true; if (true) {} *slot = &flag; while (enter) { continue; } *slot = input; }\nfunction w(): void { let a = true; let b = false; let mut slot = &a; u(&mut slot, &b, false); }\n";
    let output = installation.check(source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    assert_eq!(
        report.matches("warning[R0702]:").count(),
        1,
        "only the marked function warns: {report}"
    );
    assert!(report.contains("the function `u` "), "{report}");
    assert!(
        !report.contains("`w`"),
        "the inheriting caller is not named: {report}"
    );
}

#[test]
fn a_dispose_body_an_active_disposer_frame_checked_prints_no_r0702() {
    let installation = Installation::stage("r0702-dispose-clean");
    let source = "type R = { a: string };\nimplement dispose(value: R): void { let x = value.a; }\nfunction use(r: R): void { }\n";
    let output = installation.check(source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    assert!(
        !report.contains("R0702"),
        "the active disposer frame checked the body: {report}"
    );
}

#[test]
fn a_dispose_body_blocked_in_its_active_disposer_frame_warns_at_that_construct() {
    let installation = Installation::stage("r0702-dispose-blocked");
    let source = "type R = { a: string };\nimplement dispose(value: R): void { let l = [1i32]; let x = value.a; }\nfunction use(r: R): void { }\n";
    let output = installation.check(source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    let line = "implement dispose(value: R): void { let l = [1i32]; let x = value.a; }";
    assert_eq!(
        report,
        r0702(
            &installation,
            &format!("this implementation of `dispose` {NOT_FULLY_CHECKED}"),
            2,
            line,
            (1, line.chars().count()),
            Some((CONSTRUCT_NOTE, Some((45, 6))))
        ),
    );
}

#[test]
fn a_double_move_in_a_dispose_body_is_refused_and_prints_no_r0702() {
    let installation = Installation::stage("r0702-dispose-move");
    let source = "type R = { a: string };\nimplement dispose(value: R): void { let x = value.a; let y = value.a; }\nfunction use(r: R): void { }\n";
    let output = installation.check(source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{report}");
    assert!(
        report.contains("error[R0200]"),
        "the analysis reads the dispose body: {report}"
    );
    assert!(
        !report.contains("R0702"),
        "a refusal carries no warning: {report}"
    );
}

#[test]
fn a_dispose_body_nothing_drops_prints_the_dispose_note() {
    let installation = Installation::stage("r0702-dispose-nodrop");
    let source = "import std::core::dispose;\ntype R = { a: string };\nimplement dispose(value: R): void { let x = value.a; }\n";
    let output = installation.check(source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    let line = "implement dispose(value: R): void { let x = value.a; }";
    assert_eq!(
        report,
        r0702(
            &installation,
            &format!("this implementation of `dispose` {NOT_FULLY_CHECKED}"),
            3,
            line,
            (1, line.chars().count()),
            Some((DISPOSE_NO_DROP_NOTE, None))
        ),
    );
}

#[test]
fn a_dispose_body_dropped_only_by_a_blocked_function_prints_the_dispose_note() {
    let installation = Installation::stage("r0702-dispose-blocked-dropper");
    let source = "type R = { a: string };\nimplement dispose(value: R): void { let x = value.a; }\nfunction use(r: R): void { let l = [1i32]; }\n";
    let output = installation.check(source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    let dispose_line = "implement dispose(value: R): void { let x = value.a; }";
    let use_line = "function use(r: R): void { let l = [1i32]; }";
    assert_eq!(
        report,
        format!(
            "{}{}",
            r0702(
                &installation,
                &format!("this implementation of `dispose` {NOT_FULLY_CHECKED}"),
                2,
                dispose_line,
                (1, dispose_line.chars().count()),
                Some((DISPOSE_NO_DROP_NOTE, None))
            ),
            r0702(
                &installation,
                &format!("the function `use` {NOT_FULLY_CHECKED}"),
                3,
                use_line,
                (10, 3),
                Some((CONSTRUCT_NOTE, Some((36, 6))))
            )
        ),
    );
}

#[test]
fn a_dispose_body_dropped_through_a_generic_function_prints_the_dispose_note() {
    let installation = Installation::stage("r0702-dispose-generic-dropper");
    let source = "type R = { a: string; };\nimplement dispose(value: R): void { let x = value.a; }\nfunction sink<T>(v: T): void { }\nfunction h(): void { let r = R { a: \"x\" }; sink(r); }\n";
    let output = installation.check(source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    let dispose_line = "implement dispose(value: R): void { let x = value.a; }";
    assert_eq!(
        report,
        r0702(
            &installation,
            &format!("this implementation of `dispose` {NOT_FULLY_CHECKED}"),
            2,
            dispose_line,
            (1, dispose_line.chars().count()),
            Some((DISPOSE_NO_DROP_NOTE, None))
        ),
    );
}

#[cfg(feature = "llvm")]
#[test]
fn build_run_and_test_print_no_r0702_for_an_unchecked_function() {
    let source = "function g(): void { let l = [1i32]; }\nexpect 1i32 == 1i32;\n";
    for command in ["build", "run", "test"] {
        let installation = Installation::stage(&format!("r0702-{command}-silent"));
        support::install_runtime_archive(&installation.root);
        let entry = installation.root.join("app/main.rill");
        fs::write(&entry, source).unwrap();
        let entry = entry.to_str().unwrap();
        let args: Vec<&str> = match command {
            "build" => vec!["build", entry, "-o", "out"],
            _ => vec![command, entry],
        };
        let output = installation.rill(&args);
        let report = stderr(&output);
        assert_eq!(output.status.code(), Some(0), "{command}: {report}");
        assert!(
            !report.contains("R0702"),
            "{command} must be silent about the warning: {report}"
        );
    }
}
