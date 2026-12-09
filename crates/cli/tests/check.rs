use std::fs;
use std::process::{Command, Output};

mod support;

use support::Installation;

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
const UNSUPPORTED: &str = "valid source whose shape the compiler cannot compile yet";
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

#[test]
fn a_typed_unsupported_line_with_no_finding_is_reported_as_r0605_at_its_site() {
    let source = format!("{POINT_LINE}\n{UNSUPPORTED_LINE}\n");
    assert_reports("unsupported-only", &source, |installation| {
        diagnostic(
            installation,
            ("R0605", UNSUPPORTED),
            (2, UNSUPPORTED_LINE),
            (43, 13),
        )
    });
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
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    let report = stderr(&output);
    assert!(report.contains("R0605"), "{report}");
    assert!(report.contains("main.rill:2:"), "{report}");
    assert!(report.contains("a - b"), "{report}");
}

#[test]
fn a_shape_the_backend_does_not_lower_exits_one_with_r0605_and_its_exact_report() {
    let installation = Installation::stage("backend-shape");
    let output = installation.check("let flag = true;\n");
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    let entry = fs::canonicalize(installation.root.join("app/main.rill")).unwrap();
    assert_eq!(
        stderr(&output),
        format!(
            "error[R0605]: valid source whose shape the compiler cannot compile yet\n --> {}:1:12\n  |\n1 | let flag = true;\n  |            ^^^^\n",
            entry.display()
        )
    );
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
