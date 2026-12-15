use std::fs;
use std::process::{Command, Output};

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
    located(installation, (Some(code), message), place, mark)
}

fn located(
    installation: &Installation,
    (code, message): (Option<&str>, &str),
    (line, source): (usize, &str),
    (column, width): (usize, usize),
) -> String {
    let entry = fs::canonicalize(installation.root.join("app/main.rill")).unwrap();
    let heading = code.map_or_else(|| "error".to_owned(), |code| format!("error[{code}]"));
    format!(
        "{heading}: {message}\n --> {}:{line}:{column}\n  |\n{line} | {source}\n  | {}{}\n",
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
const MINUS: &str = "function minus(a: i32, b: i32): i32 { return a - b; }\n";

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
    let output = installation.check(&format!("{READY}{MINUS}ready(&\"x\");\n"));
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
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

fn a_declaration_finding_is_reported_in_every_command(
    test: &str,
    line: &str,
    expected: (Option<&str>, &str),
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
        (None, "another member of this declaration has the same name"),
        (20, 6),
    );
}

#[test]
fn a_missing_type_is_reported_with_its_span_not_r0605() {
    a_declaration_finding_is_reported_in_every_command(
        "missing-type",
        MISSING_TYPE,
        (None, "the type is not defined"),
        (15, 7),
    );
}

#[test]
fn a_self_recursive_type_is_reported_with_its_code_and_span_not_r0605() {
    a_declaration_finding_is_reported_in_every_command(
        "self-recursive",
        SELF_RECURSIVE,
        (
            Some("R0406"),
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
        "{READY}{MINUS}ready(&\"x\");\nlet n = minus(3i32, 1i32);\n"
    ));
    assert_unsupported_shape(
        &output,
        &installation.root,
        &identity(&installation),
        (2, MINUS.find("a - b").unwrap() + 1),
        (MINUS.trim_end(), "a - b"),
    );
}

#[test]
fn a_shape_the_backend_does_not_lower_exits_one_with_r0605_and_its_exact_report() {
    let installation = Installation::stage("backend-shape");
    let output = installation.check("let flag = true == true;\n");
    assert_unsupported_shape(
        &output,
        &installation.root,
        &identity(&installation),
        (1, 12),
        ("let flag = true == true;", "true == true"),
    );
}

#[test]
fn an_unsupported_expectation_exits_one_with_r0605_and_its_span() {
    let installation = Installation::stage("unsupported-expectation");
    let output = installation.check("expect true == true;\n");
    assert_unsupported_shape(
        &output,
        &installation.root,
        &identity(&installation),
        (1, 8),
        ("expect true == true;", "true == true"),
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
        "{MINUS}let n = minus(3i32, 1i32);\nexpect minus(3i32, 1i32) == 2i32;\n"
    ));
    assert_unsupported_shape(
        &output,
        &installation.root,
        &identity(&installation),
        (1, MINUS.find("a - b").unwrap() + 1),
        (MINUS.trim_end(), "a - b"),
    );
}

#[test]
fn the_sites_of_either_mode_are_reported_once_each_in_source_order() {
    let installation = Installation::stage("sites-of-either-mode");
    let output = installation.check("let bad = 3i32 - 1i32;\nexpect true == true;\n");
    let unsupported = (
        Some("R0605"),
        "valid source whose shape the compiler cannot compile yet",
    );
    let wanted = format!(
        "{}{}",
        located(
            &installation,
            unsupported,
            (1, "let bad = 3i32 - 1i32;"),
            (11, 11)
        ),
        located(
            &installation,
            unsupported,
            (2, "expect true == true;"),
            (8, 12)
        ),
    );
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(stderr(&output), wanted);
}

#[test]
fn one_call_cycle_the_two_modes_enter_from_different_bodies_is_reported_at_both_sites() {
    const EVEN: &str = "function even(n: i32): i32 { return odd(n); }";
    const ODD: &str = "function odd(n: i32): i32 { return even(n); }";
    let installation = Installation::stage("cycle-entered-by-both-modes");
    let output = installation.check(&format!(
        "{EVEN}\n{ODD}\nlet v = even(1);\nexpect odd(1) == 1;\n"
    ));
    let unsupported = (
        Some("R0605"),
        "valid source whose shape the compiler cannot compile yet",
    );
    let wanted = format!(
        "{}{}",
        located(
            &installation,
            unsupported,
            (1, EVEN),
            (EVEN.find("odd(n)").unwrap() + 1, 6)
        ),
        located(
            &installation,
            unsupported,
            (2, ODD),
            (ODD.find("even(n)").unwrap() + 1, 7)
        ),
    );
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(stderr(&output), wanted);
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

const PROTOTYPES_WITH_UNSUPPORTED_EXPECTATIONS: [(&str, &str); 3] = [
    ("01-basics.rill", "22:12"),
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
fn a_missing_entry_file_exits_two() {
    let installation = Installation::stage("missing-file");
    let missing = installation.root.join("app/absent.rill");
    let output = installation.rill(&["check", missing.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(stderr(&output).starts_with("rill: "), "{}", stderr(&output));
}

#[test]
fn a_bad_option_exits_two_before_anything_is_read() {
    let installation = Installation::stage("bad-option");
    let output = installation.rill(&["check", "--bogus"]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(stderr(&output).contains("options are not supported"));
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
        stderr(&output).contains("installed bin directory"),
        "{}",
        stderr(&output)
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
            "an error name needs a Result, and an Option has no error",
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
