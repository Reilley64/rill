#![cfg(feature = "llvm")]

use std::fs;
use std::process::{Command, Output};

#[expect(
    dead_code,
    reason = "shared by every cli test target, each of which uses a subset"
)]
mod support;

use support::Installation;

impl Installation {
    fn check(&self, source: &str) -> Output {
        let entry = self.root.join("app/main.rill");
        fs::write(&entry, source).unwrap();
        self.rill(&["check", entry.to_str().unwrap()])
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
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn run_rill(test: &str, command: &str, source: &str) -> Output {
    let installation = Installation::stage(&format!("{test}-{command}"));
    support::install_runtime_archive(&installation.root);
    let entry = installation.root.join("app/main.rill");
    fs::write(&entry, source).unwrap();
    let output = rill_test_support::run_staged(
        Command::new(installation.root.join("bin/rill"))
            .args([command, entry.to_str().unwrap()])
            .current_dir(installation.root.join("app")),
    )
    .expect("run the staged rill executable");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{command} refused: {stderr}");
    output
}

fn assert_startup(test: &str, source: &str, stdout: &[u8]) {
    let output = run_rill(test, "run", &source);
    assert_eq!(output.stdout, stdout, "{test}: startup output");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.is_empty(), "{test}: startup stderr: {stderr}");
}

fn assert_expectation(test: &str, source: &str) {
    let output = run_rill(test, "test", source);
    assert!(output.stdout.is_empty(), "{test}: expectation stdout");
}

const IMPORT: &str = "import std::log;\n";

#[test]
fn mt01_match_on_i32_in_value_position_evaluates_the_scrutinee_once() {
    let test = "mt01_match_on_i32_in_value_position_evaluates_the_scrutinee_once";
    assert_startup(
        test,
        &format!(
            "{IMPORT}function seven(): i32 {{ log(\"call\"); return 7; }}\nlet n = match (seven()) {{ 7 => 1i32, _ => 2i32 }};\nif (n == 1) {{ log(\"matched\"); }} else {{ log(\"other\"); }}\nlog(\"done\");\n"
        ),
        b"call\nmatched\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function seven(): i32 {{ log(\"call\"); return 7; }}\nfunction pick(): i32 {{ return match (seven()) {{ 7 => 1, _ => 2 }}; }}\nlet n = pick();\nif (n == 1) {{ log(\"matched\"); }} else {{ log(\"other\"); }}\nlog(\"done\");\n"
        ),
        b"call\nmatched\ndone\n",
    );
    assert_expectation(
        test,
        "function pick(a: i32): i32 { return match (a) { 7 => 1, _ => 2 }; }\nexpect pick(7) == 1;\nexpect pick(8) == 2;\n",
    );
}

#[test]
fn mt02_match_on_i32_in_statement_position_evaluates_the_scrutinee_once() {
    let test = "mt02_match_on_i32_in_statement_position_evaluates_the_scrutinee_once";
    assert_startup(
        test,
        &format!(
            "{IMPORT}function seven(): i32 {{ log(\"call\"); return 7; }}\nmatch (seven()) {{ 7 => {{ log(\"seven\"); }}, _ => {{ log(\"other\"); }} }};\n"
        ),
        b"call\nseven\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function seven(): i32 {{ log(\"call\"); return 7; }}\nfunction run(a: i32): void {{ match (a) {{ 7 => {{ log(\"seven\"); }}, _ => {{ log(\"other\"); }} }}; }}\nrun(seven());\n"
        ),
        b"call\nseven\n",
    );
    assert_expectation(
        test,
        "function pick(a: i32): i32 { let mut r: i32 = 0i32; match (a) { 7 => { r = 1i32; }, _ => { r = 2i32; } }; return r; }\nexpect pick(7) == 1;\nexpect pick(8) == 2;\n",
    );
}

#[test]
fn mt03_match_on_bool_in_value_position_evaluates_the_scrutinee_once() {
    let test = "mt03_match_on_bool_in_value_position_evaluates_the_scrutinee_once";
    assert_startup(
        test,
        &format!(
            "{IMPORT}function yes(): bool {{ log(\"call\"); return true; }}\nlet n = match (yes()) {{ true => 1i32, false => 2i32 }};\nif (n == 1) {{ log(\"matched\"); }} else {{ log(\"other\"); }}\nlog(\"done\");\n"
        ),
        b"call\nmatched\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function yes(): bool {{ log(\"call\"); return true; }}\nfunction pick(c: bool): i32 {{ return match (c) {{ true => 1, false => 2 }}; }}\nlet n = pick(yes());\nif (n == 1) {{ log(\"matched\"); }} else {{ log(\"other\"); }}\nlog(\"done\");\n"
        ),
        b"call\nmatched\ndone\n",
    );
    assert_expectation(
        test,
        "function pick(c: bool): i32 { return match (c) { true => 1, false => 2 }; }\nexpect pick(true) == 1;\nexpect pick(false) == 2;\n",
    );
}

#[test]
fn mt04_match_on_bool_in_statement_position_evaluates_the_scrutinee_once() {
    let test = "mt04_match_on_bool_in_statement_position_evaluates_the_scrutinee_once";
    assert_startup(
        test,
        &format!(
            "{IMPORT}function yes(): bool {{ log(\"call\"); return true; }}\nmatch (yes()) {{ true => {{ log(\"yes\"); }}, false => {{ log(\"no\"); }} }};\n"
        ),
        b"call\nyes\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function yes(): bool {{ log(\"call\"); return true; }}\nfunction run(c: bool): void {{ match (c) {{ true => {{ log(\"yes\"); }}, false => {{ log(\"no\"); }} }}; }}\nrun(yes());\n"
        ),
        b"call\nyes\n",
    );
    assert_expectation(
        test,
        "function pick(c: bool): i32 { let mut r: i32 = 0i32; match (c) { true => { r = 1i32; }, false => { r = 2i32; } }; return r; }\nexpect pick(true) == 1;\nexpect pick(false) == 2;\n",
    );
}

#[test]
fn mt05_a_wildcard_arm_catches_what_the_literal_arms_miss() {
    let test = "mt05_a_wildcard_arm_catches_what_the_literal_arms_miss";
    assert_startup(
        test,
        &format!(
            "{IMPORT}function pick(a: i32): void {{ match (a) {{ 1 => {{ log(\"one\"); }}, _ => {{ log(\"other\"); }} }}; }}\npick(9);\nlog(\"done\");\n"
        ),
        b"other\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function pick(a: i32): void {{ match (a) {{ 1 => {{ log(\"one\"); }}, _ => {{ log(\"other\"); }} }}; }}\npick(1);\nlog(\"done\");\n"
        ),
        b"one\ndone\n",
    );
    assert_expectation(
        test,
        "function pick(a: i32): i32 { return match (a) { 1 => 1i32, _ => 2i32 }; }\nexpect pick(9) == 2;\n",
    );
}

#[test]
fn mt06_a_negative_literal_arm_selects_its_value() {
    let test = "mt06_a_negative_literal_arm_selects_its_value";
    assert_startup(
        test,
        &format!(
            "{IMPORT}function pick(a: i32): void {{ match (a) {{ -1 => {{ log(\"neg\"); }}, _ => {{ log(\"other\"); }} }}; }}\npick(-1);\nlog(\"done\");\n"
        ),
        b"neg\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function pick(a: i32): void {{ match (a) {{ -1 => {{ log(\"neg\"); }}, _ => {{ log(\"other\"); }} }}; }}\npick(5);\nlog(\"done\");\n"
        ),
        b"other\ndone\n",
    );
    assert_expectation(
        test,
        "function pick(a: i32): i32 { return match (a) { -1 => 1i32, _ => 2i32 }; }\nexpect pick(-1) == 1;\nexpect pick(5) == 2;\n",
    );
}

#[test]
fn mt07_a_guard_selects_its_arm_when_it_holds() {
    let test = "mt07_a_guard_selects_its_arm_when_it_holds";
    assert_startup(
        test,
        &format!(
            "{IMPORT}function pick(a: i32): void {{ match (a) {{ 7 if a == 7 => {{ log(\"guarded\"); }}, _ => {{ log(\"other\"); }} }}; }}\npick(7);\nlog(\"done\");\n"
        ),
        b"guarded\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function pick(a: i32): void {{ match (a) {{ 7 if a == 8 => {{ log(\"guarded\"); }}, _ => {{ log(\"other\"); }} }}; }}\npick(7);\nlog(\"done\");\n"
        ),
        b"other\ndone\n",
    );
    assert_expectation(
        test,
        "function pick(a: i32): i32 { return match (a) { 7 if a == 7 => 10i32, _ => 20i32 }; }\nexpect pick(7) == 10;\nexpect pick(8) == 20;\n",
    );
}

#[test]
fn mt08_a_failed_guard_falls_to_the_next_arm() {
    let test = "mt08_a_failed_guard_falls_to_the_next_arm";
    assert_startup(
        test,
        &format!(
            "{IMPORT}function pick(a: i32): void {{ match (a) {{ 7 if a == 8 => {{ log(\"sg\"); }}, 7 => {{ log(\"seven\"); }}, _ => {{ log(\"other\"); }} }}; }}\npick(7);\nlog(\"done\");\n"
        ),
        b"seven\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function pick(a: i32): void {{ match (a) {{ 7 if a == 8 => {{ log(\"sg\"); }}, 7 => {{ log(\"seven\"); }}, _ => {{ log(\"other\"); }} }}; }}\npick(8);\nlog(\"done\");\n"
        ),
        b"other\ndone\n",
    );
    assert_expectation(
        test,
        "function pick(a: i32): i32 { return match (a) { 7 if a == 8 => 100i32, 7 => 1i32, _ => 2i32 }; }\nexpect pick(7) == 1;\nexpect pick(8) == 2;\n",
    );
}

#[test]
fn a_repeated_literal_arm_gets_no_diagnostic() {
    let test = "a_repeated_literal_arm_gets_no_diagnostic";
    let installation = Installation::stage(test);
    let source = format!(
        "{IMPORT}function pick(a: i32): void {{ match (a) {{ 1 => {{ log(\"first\"); }}, 1 => {{ log(\"second\"); }}, _ => {{ log(\"other\"); }} }}; }}\npick(1);\n"
    );
    let output = installation.check(&source);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(stderr(&output).is_empty(), "{}", stderr(&output));
    let output = run_rill(test, "run", &source);
    assert_eq!(output.stdout, b"first\n", "{test}: startup output");
}
