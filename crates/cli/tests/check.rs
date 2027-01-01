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

const POINT_LINE: &str = "type Point = { x: i32; y: i32 };";
const UNSUPPORTED_LINE: &str = "function shift(point: &mut Point): void { point.x += 1; }";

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

const READY: &str = "function ready(text: &string): void {}\n";
const MASK: &str = "function mask(a: i32, b: i32): i32 { return a & b; }\n";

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
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = std::str::from_utf8(&output.stderr).expect("UTF-8 error message");
    assert!(!stderr.contains("error["), "{stderr}");
    assert!(stderr.contains("--bogus"), "{stderr}");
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
    assert_eq!(stderr(&output), "");
}

fn nested_match_stress_program(kind: &str) -> String {
    let mut program = String::new();
    let (some, none) = match kind {
        "i32" => {
            program.push_str("function opt(x: i32): i32 { return x; }\n");
            (String::new(), String::from("_"))
        }
        "enum" => {
            program.push_str(
                "enum O { Some(i32), None }\nfunction opt(x: i32): O { return O.Some(x); }\n",
            );
            (String::from("O."), String::from("O.None"))
        }
        _ => {
            program.push_str(
                "import std::option::Option;\nfunction opt(x: i32): Option<i32> { return Option.Some(x); }\n",
            );
            (String::from("Option."), String::from("Option.None"))
        }
    };
    program.push_str("function probe(z: bool");
    for index in 0..7 {
        program.push_str(&format!(", b{index}: bool"));
    }
    program.push_str("): i32 {\nlet mut total: i32 = 0i32;\n");
    for index in 0..52 {
        program.push_str(&format!("let a{index} = &z;\n"));
    }
    for depth in 0..14 {
        if kind == "i32" {
            program.push_str("match (opt(total)) { 1i32 => { total = total + 1i32;\n");
        } else {
            program.push_str(&format!(
                "match (opt(total)) {{ {some}Some(v{depth}) => {{ total = total + v{depth};\n"
            ));
        }
    }
    for index in 0..7 {
        program.push_str(&format!("if (b{index}) {{ }} else {{ }}\n"));
    }
    for _ in 0..14 {
        program.push_str(&format!("}}, {none} => {{ total = 2i32; }} }};\n"));
    }
    program.push_str("return total;\n}\n");
    program
}

#[test]
fn fourteen_nested_i32_matches_check_at_the_default_work_limit() {
    let installation = Installation::stage("stress-nested-i32-default-limit");
    let output = installation.check(&nested_match_stress_program("i32"));
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(stderr(&output), "");
}

#[test]
fn fourteen_nested_enum_matches_check_at_the_default_work_limit() {
    let installation = Installation::stage("stress-nested-enum-default-limit");
    let output = installation.check(&nested_match_stress_program("enum"));
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(stderr(&output), "");
}

#[test]
fn fourteen_nested_option_matches_check_at_the_default_work_limit() {
    let installation = Installation::stage("stress-nested-option-default-limit");
    let output = installation.check(&nested_match_stress_program("option"));
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(stderr(&output), "");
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

const CLOSED_ERR_IMPLEMENTATION: &str = "import std::result::{Result, Err as Build};\nimport std::error::display;\ntype Local = {};\nimplement display(e: &Local): string { return \"local\"; }\nimplement<T> Build<T, Local>(e: Local): Result<T, Local> { return Build(e); }\n";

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
fn a_call_to_a_marked_delivery_point_reports_r0605_at_the_call() {
    let source = "import std::log;\nfunction u(slot: &mut &bool, input: &bool): void { let flag = true; *slot = &flag; log(\"owned\"); *slot = input; }\nlet a = true; let b = false; let mut slot = &a; u(&mut slot, &b); log(\"x\");\n"
        .to_string();
    assert_guarded_call_reported("guard-delivery-point", &source, (3, 49), "u(&mut slot, &b)");
}

const NOT_FULLY_CHECKED: &str =
    "was not fully checked, so ownership errors in it may not be reported";
const CONSTRUCT_NOTE: &str = "the ownership check does not support this yet";
const DECLARATION_NOTE: &str =
    "the ownership check does not support a declaration of this form yet";
const CANCELLATION_NOTE: &str =
    "the ownership check could not decide whether this is safe if the function is cancelled";
const NOT_REACHED_NOTE: &str = "neither the entry file's startup nor an expectation reaches it";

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
