#![cfg(feature = "llvm")]

use std::fs;
use std::process::{Command, Output};

#[expect(
    dead_code,
    reason = "shared by every cli test target, each of which uses a subset"
)]
mod support;

use support::{Installation, assert_accepted};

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
    let output = run_rill(test, "run", source);
    assert_eq!(output.stdout, stdout, "{test}: startup output");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.is_empty(), "{test}: startup stderr: {stderr}");
}

fn assert_expectation(test: &str, source: &str) {
    let output = run_rill(test, "test", source);
    assert!(output.stdout.is_empty(), "{test}: expectation stdout");
}

fn check_shape(installation: &Installation, source: &str) -> String {
    let output = installation.check(source);
    let report = stderr(&output);
    if output.status.code() == Some(0) {
        return "accepted".to_owned();
    }
    let code = report
        .strip_prefix("error[")
        .and_then(|rest| rest.split_once(']'))
        .map(|(code, _)| code.to_owned())
        .unwrap_or_else(|| panic!("refused without a finding code: {report}"));
    let site = report
        .lines()
        .find_map(|line| line.strip_prefix(" --> "))
        .unwrap_or_else(|| panic!("{code} reports no site: {report}"));
    let (rest, column) = site
        .rsplit_once(':')
        .unwrap_or_else(|| panic!("the {code} site has no column: {site}"));
    let (_, line) = rest
        .rsplit_once(':')
        .unwrap_or_else(|| panic!("the {code} site has no line: {site}"));
    format!("{code}:{line}:{column}")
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

fn bool_shape(matches: usize) -> String {
    let params: Vec<String> = (0..=matches).map(|i| format!("b{i}: bool")).collect();
    let arms: Vec<String> = (0..matches)
        .map(|i| {
            format!(
                "match (b{i}) {{ true => {{ invalidate(&mut current); output = match (current) {{ _ => current }}; }}, false => {{ invalidate(&mut current); output = match (current) {{ _ => current }}; }} }};"
            )
        })
        .collect();
    format!(
        "{IMPORT}function invalidate(flag: &mut bool): void {{}}\nfunction probe({}): bool {{\n    let mut current = b0; let mut output = false;\n{}\n    return output;\n}}\nlog(\"x\");\n",
        params.join(", "),
        arms.join("\n")
    )
}

fn flat_shape(matches: usize) -> String {
    let params: Vec<String> = (0..matches).map(|i| format!("c{i}: i32")).collect();
    let args: Vec<String> = (0..matches).map(|_| "0i32".to_owned()).collect();
    let arms: Vec<String> = (0..matches)
        .map(|i| {
            format!(
                "match (c{i}) {{ 0 => {{ total = 0i32; }}, 1 => {{ total = 1i32; }}, _ => {{ total = 9; }} }};"
            )
        })
        .collect();
    format!(
        "{IMPORT}function probe({}): i32 {{\n    let mut total: i32 = 0;\n{}\n    return total;\n}}\nlet t = probe({});\nif (t == 0) {{ log(\"Z\"); }} else {{ log(\"N\"); }}\n",
        params.join(", "),
        arms.join("\n"),
        args.join(", ")
    )
}

#[test]
fn mt09_twelve_sequential_two_armed_bool_matches_pass_check_build_and_run() {
    let test = "mt09_twelve_sequential_two_armed_bool_matches_pass_check_build_and_run";
    assert_accepted(test, &bool_shape(12), b"x\n");
}

#[test]
fn mt10_eight_flat_i32_matches_with_two_literal_arms_pass_check_build_and_run() {
    let test = "mt10_eight_flat_i32_matches_with_two_literal_arms_pass_check_build_and_run";
    assert_accepted(test, &flat_shape(8), b"Z\n");
}

#[test]
fn mt11_ten_flat_i32_matches_with_two_literal_arms_pass_check_build_and_run() {
    let test = "mt11_ten_flat_i32_matches_with_two_literal_arms_pass_check_build_and_run";
    assert_accepted(test, &flat_shape(10), b"Z\n");
}

#[test]
fn mt12_six_guarded_i32_matches_pass_check_build_and_run() {
    let test = "mt12_six_guarded_i32_matches_pass_check_build_and_run";
    let matches: Vec<String> = (0..6)
        .map(|i| {
            format!(
                "match (x{i}) {{ 0 if (g) => {{ total = 1; }}, 1 if (g) => {{ total = 2; }}, _ => {{ total = 3; }} }};"
            )
        })
        .collect();
    let source = format!(
        "{IMPORT}function probe(x0: i32, x1: i32, x2: i32, x3: i32, x4: i32, x5: i32, g: bool): i32 {{\n    let mut total: i32 = 0;\n{}\n    return total;\n}}\nlet a = probe(0, 0, 0, 0, 0, 0, false);\nlet b = probe(1, 1, 1, 1, 1, 1, true);\nif (a == 3) {{ log(\"A\"); }} else {{ log(\"B\"); }}\nif (b == 2) {{ log(\"C\"); }} else {{ log(\"D\"); }}\n",
        matches.join("\n")
    );
    assert_accepted(test, &source, b"A\nC\n");
}

#[test]
fn mt13_matches_falling_through_three_literal_arms_pass_check_build_and_run() {
    let test = "mt13_matches_falling_through_three_literal_arms_pass_check_build_and_run";
    let matches: Vec<String> = (0..4)
        .map(|i| {
            format!(
                "match (x{i}) {{ 0 => {{ total = 10; }}, 1 => {{ total = 11; }}, 2 => {{ total = 12; }}, _ => {{ total = 13; }} }};"
            )
        })
        .collect();
    let source = format!(
        "{IMPORT}function probe(x0: i32, x1: i32, x2: i32, x3: i32): i32 {{\n    let mut total: i32 = 0;\n{}\n    return total;\n}}\nlet t = probe(3, 3, 3, 3);\nif (t == 13) {{ log(\"M\"); }} else {{ log(\"O\"); }}\n",
        matches.join("\n")
    );
    assert_accepted(test, &source, b"M\n");
}

#[test]
fn mt14_eight_matches_inside_a_loop_pass_check_build_and_run() {
    let test = "mt14_eight_matches_inside_a_loop_pass_check_build_and_run";
    let params: Vec<String> = (0..8).map(|i| format!("x{i}: i32")).collect();
    let args: Vec<String> = (0..8).map(|_| "0i32".to_owned()).collect();
    let matches: Vec<String> = (0..8)
        .map(|i| {
            format!(
                "match (x{i}) {{ 0 => {{ total = 0i32; }}, 1 => {{ total = 1i32; }}, _ => {{ total = 9; }} }};"
            )
        })
        .collect();
    let source = format!(
        "{IMPORT}function probe({}): i32 {{\n    let mut total: i32 = 0;\n    let mut i: i32 = 0;\n    while (i < 2) {{\n{}\n        i = i + 1;\n    }}\n    return total;\n}}\nlet t = probe({});\nif (t == 0) {{ log(\"L\"); }} else {{ log(\"S\"); }}\n",
        params.join(", "),
        matches.join("\n"),
        args.join(", ")
    );
    assert_accepted(test, &source, b"L\n");
}

#[test]
fn mt15_six_matches_with_a_panic_arm_are_called_and_the_result_follows_the_arms() {
    let test = "mt15_six_matches_with_a_panic_arm_are_called_and_the_result_follows_the_arms";
    let params: Vec<String> = (0..6).map(|i| format!("x{i}: i32")).collect();
    let matches: Vec<String> = (0..6)
        .map(|i| {
            format!(
                "match (x{i}) {{ 0 => {{ panic(\"p\"); }}, 1 => {{ total = total + 1i32; }}, _ => {{ total = total + 10i32; }} }};"
            )
        })
        .collect();
    let source = format!(
        "import std::{{log, panic}};\nfunction probe({}): i32 {{\n    let mut total: i32 = 0;\n{}\n    return total;\n}}\nif (probe(1i32, 2i32, 1i32, 2i32, 1i32, 5i32) == 33i32) {{ log(\"ok\"); }} else {{ log(\"bad\"); }}\n",
        params.join(", "),
        matches.join("\n")
    );
    assert_accepted(test, &source, b"ok\n");
}

#[test]
fn mt16_a_called_match_with_a_return_in_an_arm_is_still_r0605() {
    let test = "mt16_a_called_match_with_a_return_in_an_arm_is_still_r0605";
    let installation = Installation::stage(test);
    let source = "import std::log;\nfunction f(x: i32): i32 {\n    match (x) { 0 => { return 99; }, _ => { return 1; } };\n    return 2;\n}\nlet t = f(0);\nif (t == 99) { log(\"E\"); }\n";
    assert_eq!(check_shape(&installation, source), "R0605:3:5");
}

#[test]
fn mt17_eight_nested_bool_matches_are_called_and_the_result_follows_the_arms() {
    let test = "mt17_eight_nested_bool_matches_are_called_and_the_result_follows_the_arms";
    let params: Vec<String> = (0..8).map(|i| format!("b{i}: bool")).collect();
    let params = format!("{}, q: bool", params.join(", "));
    let matches: Vec<String> = (0..8)
        .map(|i| {
            format!(
                "match (b{i}) {{ true => {{ match (q) {{ true => {{ total = total + 1i32; }}, false => {{ total = total + 10i32; }} }}; }}, false => {{ total = total + 100i32; }} }};"
            )
        })
        .collect();
    let source = format!(
        "{IMPORT}function probe({}): i32 {{\n    let mut total: i32 = 0i32;\n{}\n    return total;\n}}\nif (probe(false, true, false, true, false, true, false, true, true) == 404i32) {{ log(\"ok1\"); }} else {{ log(\"bad1\"); }}\nif (probe(false, true, false, true, false, true, false, true, false) == 440i32) {{ log(\"ok2\"); }} else {{ log(\"bad2\"); }}\n",
        params,
        matches.join("\n")
    );
    assert_accepted(test, &source, b"ok1\nok2\n");
}

#[test]
fn mt18_a_called_twelve_two_armed_bool_match_function_reports_the_arm_sum() {
    let test = "mt18_a_called_twelve_two_armed_bool_match_function_reports_the_arm_sum";
    let params: Vec<String> = (0..12).map(|i| format!("b{i}: bool")).collect();
    let matches: Vec<String> = (0..12)
        .map(|i| {
            format!(
                "match (b{i}) {{ true => {{ output = match (current) {{ _ => current }}; total = total + 1i32; }}, false => {{ output = match (current) {{ _ => current }}; }} }};"
            )
        })
        .collect();
    let source = format!(
        "{IMPORT}function probe({}): i32 {{\n    let current = true; let mut output = false; let mut total = 0i32;\n{}\n    if (output) {{ return total; }} return 99i32;\n}}\nif (probe(false, true, true, false, true, true, false, true, true, false, true, true) == 8i32) {{ log(\"ok\"); }} else {{ log(\"bad\"); }}\n",
        params.join(", "),
        matches.join("\n")
    );
    assert_accepted(test, &source, b"ok\n");
}

#[test]
fn mt19_a_guarded_wildcard_of_an_i32_match_selects_in_source_order() {
    let test = "mt19_a_guarded_wildcard_of_an_i32_match_selects_in_source_order";
    assert_startup(
        test,
        "import std::log;\nfunction pick(a: i32): void { match (a) { _ if (a == 0) => { log(\"g\"); }, _ => { log(\"o\"); } }; }\npick(5);\n",
        b"o\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction pick(a: i32): void { match (a) { _ if (a == 0) => { log(\"g\"); }, _ => { log(\"o\"); } }; }\npick(0);\n",
        b"g\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction pick(a: i32): void { match (a) { 1 => { log(\"one\"); }, _ if (a == 0) => { log(\"g\"); }, _ => { log(\"o\"); } }; }\npick(5);\n",
        b"o\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction pick(a: i32): void { match (a) { 1 => { log(\"one\"); }, _ if (a == 0) => { log(\"g\"); }, _ => { log(\"o\"); } }; }\npick(1);\n",
        b"one\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction pick(a: i32): void { match (a) { _ if (a == 0) => { log(\"g\"); }, 5 => { log(\"five\"); }, _ => { log(\"o\"); } }; }\npick(5);\n",
        b"five\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction pick(a: i32): void { match (a) { _ if (a == 0) => { log(\"g\"); }, 5 => { log(\"five\"); }, _ => { log(\"o\"); } }; }\npick(0);\n",
        b"g\n",
    );
    assert_expectation(
        test,
        "function pick(a: i32): i32 { return match (a) { _ if (a == 0) => 1i32, _ => 2i32 }; }\nexpect pick(5) == 2;\nexpect pick(0) == 1;\n",
    );
}

#[test]
fn mt20_a_guarded_wildcard_of_a_bool_match_selects_in_source_order() {
    let test = "mt20_a_guarded_wildcard_of_a_bool_match_selects_in_source_order";
    assert_startup(
        test,
        "import std::log;\nfunction pick(b: bool, a: i32): void { match (b) { _ if (a == 0) => { log(\"g\"); }, _ => { log(\"o\"); } }; }\npick(true, 5);\n",
        b"o\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction pick(b: bool, a: i32): void { match (b) { _ if (a == 0) => { log(\"g\"); }, _ => { log(\"o\"); } }; }\npick(true, 0);\n",
        b"g\n",
    );
    assert_expectation(
        test,
        "function pick(b: bool, a: i32): i32 { return match (b) { _ if (a == 0) => 1i32, _ => 2i32 }; }\nexpect pick(true, 5) == 2;\nexpect pick(true, 0) == 1;\n",
    );
}

#[test]
fn mt21_an_exhaustive_bool_match_whose_only_wildcard_is_guarded_runs_the_right_arm() {
    let test = "mt21_an_exhaustive_bool_match_whose_only_wildcard_is_guarded_runs_the_right_arm";
    assert_startup(
        test,
        "import std::log;\nfunction pick(b: bool, x: i32): void { match (b) { _ if (x == 0) => { log(\"g\"); }, true => { log(\"t\"); }, false => { log(\"f\"); } }; }\npick(true, 5);\n",
        b"t\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction pick(b: bool, x: i32): void { match (b) { _ if (x == 0) => { log(\"g\"); }, true => { log(\"t\"); }, false => { log(\"f\"); } }; }\npick(false, 5);\n",
        b"f\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction pick(b: bool, x: i32): void { match (b) { _ if (x == 0) => { log(\"g\"); }, true => { log(\"t\"); }, false => { log(\"f\"); } }; }\npick(true, 0);\n",
        b"g\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction pick(b: bool, x: i32): void { match (b) { true => { log(\"t\"); }, _ if (x == 0) => { log(\"g\"); }, false => { log(\"f\"); } }; }\npick(false, 5);\n",
        b"f\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction pick(b: bool, x: i32): void { match (b) { true => { log(\"t\"); }, _ if (x == 0) => { log(\"g\"); }, false => { log(\"f\"); } }; }\npick(true, 5);\n",
        b"t\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction pick(b: bool, x: i32): void { match (b) { true => { log(\"t\"); }, _ if (x == 0) => { log(\"g\"); }, false => { log(\"f\"); } }; }\npick(true, 0);\n",
        b"t\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction pick(b: bool, x: i32): void { match (b) { true => { log(\"t\"); }, _ if (x == 0) => { log(\"g\"); }, false => { log(\"f\"); } }; }\npick(false, 0);\n",
        b"g\n",
    );
    assert_expectation(
        test,
        "function pick(b: bool, x: i32): i32 { return match (b) { _ if (x == 0) => 1i32, true => 2i32, false => 3i32 }; }\nexpect pick(true, 5) == 2;\nexpect pick(false, 5) == 3;\nexpect pick(true, 0) == 1;\nexpect pick(false, 0) == 1;\n",
    );
}

#[test]
fn mt22_a_use_after_move_in_an_arm_after_a_guarded_wildcard_is_r0200() {
    let test = "mt22_a_use_after_move_in_an_arm_after_a_guarded_wildcard_is_r0200";
    let installation = Installation::stage(test);
    let moved = "import std::log;\nfunction f(x: i32): void { let s = \"a\"; let t = s; match (x) { _ if (x == 0) => { log(\"g\"); }, _ => { log(s); } }; log(t); }\nf(5);\n";
    let control = "import std::log;\nfunction f(x: i32): void { let s = \"a\"; let t = s; match (x) { 0 => { log(\"g\"); }, _ => { log(s); } }; log(t); }\nf(5);\n";
    let bool_true_arm = "import std::log;\nfunction f(b: bool, x: i32): void { let s = \"a\"; let t = s; match (b) { _ if (x == 0) => { log(\"g\"); }, true => { log(s); }, false => { log(\"f\"); } }; log(t); }\nf(true, 5);\n";
    let bool_false_arm = "import std::log;\nfunction f(b: bool, x: i32): void { let s = \"a\"; let t = s; match (b) { _ if (x == 0) => { log(\"g\"); }, true => { log(\"t\"); }, false => { log(s); } }; log(t); }\nf(true, 5);\n";
    let shapes = [moved, control, bool_true_arm, bool_false_arm]
        .iter()
        .map(|source| check_shape(&installation, source))
        .collect::<Vec<String>>();
    assert_eq!(
        shapes,
        ["R0200:2:107", "R0200:2:95", "R0200:2:119", "R0200:2:143"]
    );
}

#[test]
fn mt23_a_wildcard_guard_is_evaluated_at_most_once_and_only_when_needed() {
    let test = "mt23_a_wildcard_guard_is_evaluated_at_most_once_and_only_when_needed";
    assert_startup(
        test,
        "import std::log;\nfunction g(): bool { log(\"guard\"); return false; }\nfunction pick(a: i32): void { match (a) { _ if g() => { log(\"gg\"); }, _ => { log(\"o\"); } }; }\npick(5);\n",
        b"guard\no\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction g(): bool { log(\"guard\"); return true; }\nfunction pick(a: i32): void { match (a) { _ if g() => { log(\"gg\"); }, _ => { log(\"o\"); } }; }\npick(5);\n",
        b"guard\ngg\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction g(): bool { log(\"guard\"); return false; }\nfunction pick(a: i32): void { match (a) { 5 => { log(\"five\"); }, _ if g() => { log(\"gg\"); }, _ => { log(\"o\"); } }; }\npick(5);\n",
        b"five\n",
    );
}

#[test]
fn mt24_two_guarded_wildcards_then_a_plain_one_select_in_source_order() {
    let test = "mt24_two_guarded_wildcards_then_a_plain_one_select_in_source_order";
    assert_startup(
        test,
        "import std::log;\nfunction pick(a: i32): void { match (a) { _ if (a == 1) => { log(\"one\"); }, _ if (a == 2) => { log(\"two\"); }, _ => { log(\"other\"); } }; }\npick(1);\n",
        b"one\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction pick(a: i32): void { match (a) { _ if (a == 1) => { log(\"one\"); }, _ if (a == 2) => { log(\"two\"); }, _ => { log(\"other\"); } }; }\npick(2);\n",
        b"two\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction pick(a: i32): void { match (a) { _ if (a == 1) => { log(\"one\"); }, _ if (a == 2) => { log(\"two\"); }, _ => { log(\"other\"); } }; }\npick(3);\n",
        b"other\n",
    );
    assert_expectation(
        test,
        "function pick(a: i32): i32 { return match (a) { _ if (a == 1) => 1i32, _ if (a == 2) => 2i32, _ => 3i32 }; }\nexpect pick(1) == 1;\nexpect pick(2) == 2;\nexpect pick(3) == 3;\n",
    );
}

#[test]
fn mt25_eight_sequential_matches_with_a_guarded_wildcard_pass_check_build_and_run() {
    let test = "mt25_eight_sequential_matches_with_a_guarded_wildcard_pass_check_build_and_run";
    let matches: Vec<String> = (0..8)
        .map(|i| {
            format!(
                "match (x{i}) {{ _ if (g) => {{ total = total + 1; }}, _ => {{ total = total + 2; }} }};"
            )
        })
        .collect();
    let source = format!(
        "import std::log;\nfunction probe(x0: i32, x1: i32, x2: i32, x3: i32, x4: i32, x5: i32, x6: i32, x7: i32, g: bool): i32 {{\n    let mut total: i32 = 0;\n{}\n    return total;\n}}\nlet a = probe(0, 0, 0, 0, 0, 0, 0, 0, false);\nlet b = probe(1, 1, 1, 1, 1, 1, 1, 1, true);\nif (a == 16) {{ log(\"A\"); }} else {{ log(\"B\"); }}\nif (b == 8) {{ log(\"C\"); }} else {{ log(\"D\"); }}\n",
        matches.join("\n")
    );
    assert_accepted(test, &source, b"A\nC\n");
}

#[test]
fn mt26_a_guard_only_coverage_stays_refused() {
    let test = "mt26_a_guard_only_coverage_stays_refused";
    let installation = Installation::stage(test);
    let i32_only_guarded = "import std::log;\nfunction f(x: i32): void { match (x) { _ if (x == 0) => { log(\"g\"); } }; }\nf(5);\n";
    let output = installation.check(i32_only_guarded);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(
        stderr(&output).starts_with("error[R0106]"),
        "{}",
        stderr(&output)
    );
    let bool_missing_a_literal = "import std::log;\nfunction f(b: bool, x: i32): void { match (b) { _ if (x == 0) => { log(\"g\"); }, true => { log(\"t\"); } }; }\nf(true, 5);\n";
    let output = installation.check(bool_missing_a_literal);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(
        stderr(&output).starts_with("error[R0106]"),
        "{}",
        stderr(&output)
    );
    let bool_literal_guard = "import std::log;\nfunction f(b: bool, x: i32): void { match (b) { true if (x == 0) => { log(\"g\"); }, true => { log(\"t\"); }, false => { log(\"f\"); } }; }\nf(true, 5);\n";
    assert_eq!(check_shape(&installation, bool_literal_guard), "R0605:2:37");
    let bool_missing_true = "import std::log;\nfunction f(b: bool, x: i32): void { match (b) { _ if (x == 0) => { log(\"g\"); }, false => { log(\"f\"); } }; }\nf(true, 5);\n";
    assert_eq!(check_shape(&installation, bool_missing_true), "R0106:2:37");
}

#[test]
fn mt27_duplicate_literal_arms_after_a_guarded_wildcard_run_the_first_matching_arm() {
    let test = "mt27_duplicate_literal_arms_after_a_guarded_wildcard_run_the_first_matching_arm";
    assert_startup(
        test,
        "import std::log;\nfunction f(b: bool, x: i32): void { match (b) { _ if (x == 0) => { log(\"g\"); }, false => { log(\"f1\"); }, false => { log(\"f2\"); }, true => { log(\"t\"); } }; }\nf(false, 5);\nf(true, 5);\nf(true, 0);\n",
        b"f1\nt\ng\n",
    );
}

#[test]
fn mt28_a_guarded_literal_arm_before_a_guarded_wildcard_selects_in_source_order() {
    let test = "mt28_a_guarded_literal_arm_before_a_guarded_wildcard_selects_in_source_order";
    assert_startup(
        test,
        "import std::log;\nfunction f(b: bool, x: i32): void { match (b) { true if (x == 1) => { log(\"t1\"); }, _ if (x == 0) => { log(\"g\"); }, true => { log(\"t\"); }, false => { log(\"f\"); } }; }\nf(true, 1);\nf(true, 0);\nf(true, 5);\nf(false, 1);\nf(false, 0);\n",
        b"t1\ng\nt\nf\ng\n",
    );
}

#[test]
fn mt29_a_guarded_literal_arm_after_a_guarded_wildcard_selects_in_source_order() {
    let test = "mt29_a_guarded_literal_arm_after_a_guarded_wildcard_selects_in_source_order";
    assert_startup(
        test,
        "import std::log;\nfunction f(b: bool, x: i32): void { match (b) { _ if (x == 0) => { log(\"g\"); }, true if (x == 1) => { log(\"t1\"); }, true => { log(\"t\"); }, false => { log(\"f\"); } }; }\nf(true, 1);\nf(true, 0);\nf(true, 5);\nf(false, 1);\n",
        b"t1\ng\nt\nf\n",
    );
}

#[test]
fn mt30_an_uncompilable_shape_in_a_guarded_wildcard_or_a_later_arm_is_r0605_at_its_site() {
    let test =
        "mt30_an_uncompilable_shape_in_a_guarded_wildcard_or_a_later_arm_is_r0605_at_its_site";
    let installation = Installation::stage(test);
    let later_list = "import std::log;\nfunction f(x: i32): void { match (x) { _ if (x == 0) => { log(\"g\"); }, _ => { let l = [1i32]; log(\"l\"); } }; log(\"end\"); }\nf(5);\n";
    let control_list = "import std::log;\nfunction f(x: i32): void { match (x) { 0 => { log(\"g\"); }, _ => { let l = [1i32]; log(\"l\"); } }; log(\"end\"); }\nf(5);\n";
    let guard_i64 = "import std::log;\nfunction f(x: i32): void { match (x) { _ if (1i64 == 2i64) => { log(\"g\"); }, _ => { log(\"o\"); } }; log(\"end\"); }\nf(5);\n";
    let control_guard_i64 = "import std::log;\nfunction f(x: i32): void { match (x) { 5 if (1i64 == 2i64) => { log(\"g\"); }, _ => { log(\"o\"); } }; log(\"end\"); }\nf(5);\n";
    let shapes = [later_list, control_list, guard_i64, control_guard_i64]
        .iter()
        .map(|source| check_shape(&installation, source))
        .collect::<Vec<String>>();
    assert_eq!(
        shapes,
        ["R0605:2:87", "R0605:2:75", "R0605:2:46", "R0605:2:46"]
    );
}

#[test]
fn mt31_a_guarded_wildcard_after_the_covering_arms_is_checked_at_its_site() {
    let test = "mt31_a_guarded_wildcard_after_the_covering_arms_is_checked_at_its_site";
    let installation = Installation::stage(test);
    let moved_in_tail = |cover: &str| {
        format!(
            "import std::log;\nfunction f(b: bool, x: i32): void {{ let s = \"a\"; let t = s; match (b) {{ {cover}, _ if (x == 0) => {{ log(s); }} }}; log(t); }}\nf(true, 5);\n"
        )
    };
    let shapes = [
        check_shape(
            &installation,
            &moved_in_tail("true => { log(\"t\"); }, false => { log(\"f\"); }"),
        ),
        check_shape(
            &installation,
            &moved_in_tail("false => { log(\"f\"); }, true => { log(\"t\"); }"),
        ),
    ];
    assert_eq!(shapes, ["R0200:2:143", "R0200:2:143"]);
    let uncalled = moved_in_tail("true => { log(\"t\"); }, false => { log(\"f\"); }")
        .replace("f(true, 5);\n", "log(\"m\");\n");
    assert_eq!(
        check_shape(&installation, &uncalled),
        "R0200:2:143",
        "an uncalled function's tail arm is checked too"
    );
}

#[test]
fn mt32_a_move_of_a_borrowed_value_in_a_dead_arm_does_not_refuse_a_use_after_the_match() {
    let test =
        "mt32_a_move_of_a_borrowed_value_in_a_dead_arm_does_not_refuse_a_use_after_the_match";
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let a = \"a\"; let r = &a; match (b) { false => { log(\"f\"); }, true => { log(\"t\"); }, _ if (x == 0) => { take(a); } }; log(r); }\nf(true, 0);\n";
    assert_startup(test, source, b"t\na\n");
}

#[test]
fn mt33_a_list_literal_in_a_guarded_wildcard_after_the_covering_arms_is_r0605_at_its_site() {
    let test =
        "mt33_a_list_literal_in_a_guarded_wildcard_after_the_covering_arms_is_r0605_at_its_site";
    let installation = Installation::stage(test);
    let source = "import std::log;\nfunction f(b: bool, x: i32): void { match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (x == 0) => { let l = [1i32]; log(\"g\"); } }; }\nf(true, 0);\n";
    assert_eq!(check_shape(&installation, source), "R0605:2:123");
}

#[test]
fn mt34_a_guarded_wildcard_after_both_covering_arms_never_runs() {
    let test = "mt34_a_guarded_wildcard_after_both_covering_arms_never_runs";
    assert_startup(
        test,
        "import std::log;\nfunction f(b: bool, x: i32): void { match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (x == 0) => { log(\"g\"); } }; }\nf(true, 5);\nf(false, 5);\nf(true, 0);\nf(false, 0);\n",
        b"t\nf\nt\nf\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction g(b: bool, x: i32): i32 { return match (b) { true => 1i32, false => 2i32, _ if (x == 0) => 3i32 }; }\nfunction s(n: i32): void { if (n == 1i32) { log(\"1\"); } if (n == 2i32) { log(\"2\"); } if (n == 3i32) { log(\"3\"); } }\ns(g(true, 5)); s(g(false, 5)); s(g(true, 0)); s(g(false, 0));\n",
        b"1\n2\n1\n2\n",
    );
}

#[test]
fn mt35_a_moved_value_used_in_the_guard_of_an_arm_after_the_covering_arms_is_r0200_at_its_site() {
    let test = "mt35_a_moved_value_used_in_the_guard_of_an_arm_after_the_covering_arms_is_r0200_at_its_site";
    let installation = Installation::stage(test);
    let source = "import std::log;\nfunction eat(s: string): bool { return false; }\nfunction f(b: bool, x: i32): void { let s = \"a\"; let t = s; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (eat(s)) => { log(\"g\"); } }; log(t); }\nf(true, 5);\n";
    assert_eq!(check_shape(&installation, source), "R0200:3:130");
}

#[test]
fn mt36_an_uncompilable_guard_in_an_arm_after_the_covering_arms_is_r0605_at_its_site() {
    let test = "mt36_an_uncompilable_guard_in_an_arm_after_the_covering_arms_is_r0605_at_its_site";
    let installation = Installation::stage(test);
    let source = "import std::log;\nfunction f(b: bool, x: i32): void { match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (1i64 == 2i64) => { log(\"g\"); } }; }\nf(true, 5);\n";
    assert_eq!(check_shape(&installation, source), "R0605:2:102");
}

#[test]
fn mt37_a_guard_move_in_an_arm_after_the_covering_arms_does_not_refuse_a_live_use() {
    let test = "mt37_a_guard_move_in_an_arm_after_the_covering_arms_does_not_refuse_a_live_use";
    assert_startup(
        test,
        "import std::log;\nfunction eat(s: string): bool { return false; }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, false => { log(s); }, _ if (eat(s)) => { log(\"g\"); } }; }\nf(true, 5); f(false, 0);\n",
        b"t\na\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction eat(s: string): bool { return false; }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { false => { log(s); }, true => { log(\"t\"); }, _ if (eat(s)) => { log(\"g\"); } }; }\nf(true, 5); f(false, 0);\n",
        b"t\na\n",
    );
    assert_startup(
        test,
        "import std::log;\nfunction eat(s: string): bool { return false; }\nfunction f(b: bool, x: i32): i32 { let s = \"a\"; return match (b) { true => 1i32, false => 2i32, _ if (eat(s)) => 3i32 }; }\nfunction s(n: i32): void { if (n == 1i32) { log(\"1\"); } if (n == 2i32) { log(\"2\"); } if (n == 3i32) { log(\"3\"); } }\ns(f(true, 5)); s(f(false, 0));\n",
        b"1\n2\n",
    );
}

#[test]
fn mt38_a_bool_match_with_a_guarded_wildcard_in_the_middle_selects_in_source_order_as_a_value() {
    let test = "mt38_a_bool_match_with_a_guarded_wildcard_in_the_middle_selects_in_source_order_as_a_value";
    assert_startup(
        test,
        "import std::log;\nfunction f(b: bool, x: i32): i32 { return match (b) { true => 2i32, _ if (x == 0) => 1i32, false => 3i32 }; }\nfunction s(n: i32): void { if (n == 1i32) { log(\"1\"); } if (n == 2i32) { log(\"2\"); } if (n == 3i32) { log(\"3\"); } }\ns(f(true, 5)); s(f(true, 0)); s(f(false, 5)); s(f(false, 0));\n",
        b"2\n2\n3\n1\n",
    );
}

#[test]
fn mt39_a_literal_arm_of_an_i32_match_selects_in_source_order_as_a_value() {
    let test = "mt39_a_literal_arm_of_an_i32_match_selects_in_source_order_as_a_value";
    assert_startup(
        test,
        "import std::log;\nfunction f(x: i32, y: i32): i32 { return match (x) { 1 => 1i32, _ if (y == 0) => 2i32, 5 => 3i32, _ => 4i32 }; }\nfunction s(n: i32): void { if (n == 1i32) { log(\"1\"); } if (n == 2i32) { log(\"2\"); } if (n == 3i32) { log(\"3\"); } if (n == 4i32) { log(\"4\"); } }\ns(f(1, 0)); s(f(7, 0)); s(f(5, 1)); s(f(7, 1));\n",
        b"1\n2\n3\n4\n",
    );
}

#[test]
fn mt40_a_grouped_guard_of_a_wildcard_runs_like_the_bare_form() {
    let test = "mt40_a_grouped_guard_of_a_wildcard_runs_like_the_bare_form";
    assert_startup(
        test,
        "import std::log;\nfunction f(x: i32): void { match (x) { _ if ((x == 0)) => { log(\"g\"); }, _ => { log(\"o\"); } }; }\nf(0); f(5);\n",
        b"g\no\n",
    );
}

#[test]
fn mt41_a_dead_arm_at_the_top_level_and_in_a_value_position_is_accepted() {
    let test = "mt41_a_dead_arm_at_the_top_level_and_in_a_value_position_is_accepted";
    assert_startup(
        test,
        "import std::log;\nlet b = true; let x: i32 = 0;\nmatch (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (x == 0) => { log(\"g\"); } };\nlet n: i32 = match (b) { false => 1i32, true => 2i32, _ if (x == 0) => 3i32 };\nif (n == 2i32) { log(\"two\"); }\n",
        b"t\ntwo\n",
    );
}

#[test]
fn mt42_a_dead_arm_of_a_match_nested_in_a_loop_is_accepted() {
    let test = "mt42_a_dead_arm_of_a_match_nested_in_a_loop_is_accepted";
    assert_startup(
        test,
        "import std::log;\nfunction f(b: bool, x: i32): void { let mut i: i32 = 0; while (i < 3) { let s = \"s\"; match (b) { true => { match (b) { false => { log(\"no\"); }, true => { log(s); }, _ if (x == 0) => { log(\"d1\"); } }; }, false => { log(\"f\"); }, _ if (x == 0) => { let u = s; log(\"d2\"); } }; i = i + 1; } }\nf(true, 0); f(false, 0);\n",
        b"s\ns\ns\nf\nf\nf\n",
    );
}

#[test]
fn mt43_a_guard_move_in_a_dead_arm_does_not_refuse_a_use_after_the_match() {
    let test = "mt43_a_guard_move_in_a_dead_arm_does_not_refuse_a_use_after_the_match";
    assert_startup(
        test,
        "import std::log;\nfunction eat(s: string): bool { return false; }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (eat(s)) => { log(\"g\"); } }; log(s); }\nf(true, 5);\n",
        b"t\na\n",
    );
}

#[test]
fn mt44_a_generated_match_with_dead_arms_in_a_loop_is_accepted_and_runs() {
    let test = "mt44_a_generated_match_with_dead_arms_in_a_loop_is_accepted_and_runs";
    assert_startup(
        test,
        "import std::log;\nfunction g(m: string, r: bool): bool { log(m); return r; }\nfunction v(m: string, r: i32): i32 { log(m); return r; }\nfunction take(s: string): void { log(s); }\nfunction look(s: &string, r: bool): bool { return r; }\nfunction f0(x: i32, y: i32, b: bool): void { let mut n: i32 = x; let mut i: i32 = 0; while (i < 2) { let s = \"s\"; n = match (g(\"t1\", b)) { _ if (!(look(&s, b))) => y, true => 3i32, false => match (b) { _ if (g(\"t3\", y == 0)) => 3i32, false if (!(look(&s, b))) => n, true if (look(&s, b)) => 1i32, _ => n }, _ if ((y == 0) && ((x == 1) || (g(\"t2\", y == 0)))) => match (x) { 1 if ((b) && (look(&s, b))) => n, _ if (((look(&s, b)) && (g(\"t4\", y == 2))) && (g(\"t5\", y == 0))) => 2i32, 0 if (b) => n, _ => x } };  i = i + 1; }  if (n == 1) { log(\"n1\"); } else { if (n == 2) { log(\"n2\"); } else { log(\"n?\"); } } }\nf0(2, 3, true);\nf0(3, 3, true);\nf0(2, 0, true);\nf0(1, 2, false);\nf0(1, 3, false);\n",
        b"t1\nt1\nn?\nt1\nt1\nn?\nt1\nt1\nn?\nt1\nt1\nn2\nt1\nt1\nn?\n",
    );
}

#[test]
fn mt45_a_move_in_a_dead_arm_body_does_not_refuse_a_use_after_the_match() {
    let test = "mt45_a_move_in_a_dead_arm_body_does_not_refuse_a_use_after_the_match";
    assert_startup(
        test,
        "import std::log;\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (x == 0) => { let u = s; } }; log(s); }\nf(true, 5);\n",
        b"t\na\n",
    );
}

#[test]
fn mt46_a_dead_arm_inside_an_expect_is_accepted_and_the_expectation_passes() {
    let test = "mt46_a_dead_arm_inside_an_expect_is_accepted_and_the_expectation_passes";
    assert_expectation(
        test,
        "import std::log;\nexpect match (true) { true => true, false => false, _ if ((1i32 == 0)) => false };\n",
    );
}

#[test]
fn mt47_a_large_match_with_a_guarded_wildcard_may_stop_at_the_analysis_limit() {
    let test = "mt47_a_large_match_with_a_guarded_wildcard_may_stop_at_the_analysis_limit";
    let installation = Installation::stage(test);
    let arms: Vec<String> = (0..101)
        .map(|i| format!("_ if (x == {i}) => {{ log(\"g{i}\"); }}"))
        .collect();
    let source = format!(
        "import std::log;\nfunction f(b: bool, x: i32): void {{ match (b) {{ true => {{ log(\"t\"); }}, false => {{ log(\"f\"); }}, {} }}; }}\nf(true, 5); f(false, 0);\n",
        arms.join(", ")
    );
    let output = installation.check(&source);
    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    let report = stderr(&output);
    assert!(
        report.contains("analysis is incomplete") && report.contains("analysis limit"),
        "{}",
        report
    );
}

#[test]
fn mt48_a_move_in_a_dead_arm_that_is_not_the_last_does_not_refuse_a_use_after_the_match() {
    let test =
        "mt48_a_move_in_a_dead_arm_that_is_not_the_last_does_not_refuse_a_use_after_the_match";
    assert_startup(
        test,
        "import std::log;\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (x == 0) => { let u = s; }, _ if (x == 1) => { log(\"d\"); } }; log(s); }\nf(true, 5);\n",
        b"t\na\n",
    );
}

fn run_without_live_allocations(test: &str, source: &str) -> Output {
    let installation = Installation::stage(&format!("{test}-run"));
    support::install_runtime_archive(&installation.root);
    let entry = installation.root.join("app/main.rill");
    fs::write(&entry, source).unwrap();
    let output = rill_test_support::run_staged(
        Command::new(installation.root.join("bin/rill"))
            .args(["run", "--check-allocations", entry.to_str().unwrap()])
            .current_dir(installation.root.join("app")),
    )
    .expect("run the staged rill executable");
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        stderr(&output),
        "live allocations: 0\n",
        "{test}: the allocation report"
    );
    output
}

#[test]
fn mt49_a_dead_arm_that_moves_in_a_loop_is_accepted_runs_and_leaves_no_live_allocation() {
    let test =
        "mt49_a_dead_arm_that_moves_in_a_loop_is_accepted_runs_and_leaves_no_live_allocation";
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; let mut i: i32 = 0; while (i < 2) { match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (x == 0) => { take(s); } }; i = i + 1; } }\nf(true, 5); f(false, 0);\n";
    let output = run_without_live_allocations(test, source);
    assert_eq!(output.stdout, b"t\nt\nf\nf\n", "{test}: program output");
}

#[test]
fn mt50_a_dead_arm_that_gives_away_a_borrowed_value_is_accepted_runs_and_leaves_no_live_allocation()
{
    let test = "mt50_a_dead_arm_that_gives_away_a_borrowed_value_is_accepted_runs_and_leaves_no_live_allocation";
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let a = \"a\"; let r = &a; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (x == 0) => { take(a); } }; log(r); }\nf(true, 5); f(false, 0);\n";
    let output = run_without_live_allocations(test, source);
    assert_eq!(output.stdout, b"t\na\nf\na\n", "{test}: program output");
}

#[test]
fn mt51_the_dead_arm_reference_forms_are_accepted_uncalled_and_r0605_when_called() {
    let test = "mt51_the_dead_arm_reference_forms_are_accepted_uncalled_and_r0605_when_called";
    let return_form = "import std::log;\nfunction pick(a: &string, c: &string, b: bool, x: i32): &string { let l = \"L\"; return match (b) { true => a, false => c, _ if (x == 0) => &l }; }\nlog(\"m\");\n";
    let store_form = "import std::log;\nfunction keep(first: &mut &bool, input: &bool, b: bool, x: i32): void { let flag = true; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (x == 0) => { *first = &flag; } }; }\nlog(\"m\");\n";
    for (name, source) in [("return", return_form), ("store", store_form)] {
        let output = run_without_live_allocations(&format!("{test}-{name}"), source);
        assert_eq!(
            output.stdout, b"m\n",
            "{test}: the uncalled {name} form runs"
        );
    }
    let installation = Installation::stage(test);
    let return_called = "import std::log;\nfunction pick(a: &string, c: &string, b: bool, x: i32): &string { let l = \"L\"; return match (b) { true => a, false => c, _ if (x == 0) => &l }; }\nlet p = \"p\"; let q = \"q\"; log(pick(&p, &q, true, 5)); log(pick(&p, &q, false, 5));\n";
    let store_called = "import std::log;\nfunction keep(first: &mut &bool, input: &bool, b: bool, x: i32): void { let flag = true; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (x == 0) => { *first = &flag; } }; }\nlet u = false; let v = true; let mut s = &u; keep(&mut s, &v, true, 5);\n";
    assert_eq!(
        check_shape(&installation, return_called),
        "R0605:2:1",
        "both dead-arm reference forms are accepted only while the function is not called; a call is R0605 and stays so"
    );
    assert_eq!(
        check_shape(&installation, store_called),
        "R0605:3:46",
        "both dead-arm reference forms are accepted only while the function is not called; a call is R0605 and stays so"
    );
}

#[test]
fn mt52_the_twin_with_the_arm_made_reachable_is_refused_with_the_code_and_site_main_gives() {
    let test =
        "mt52_the_twin_with_the_arm_made_reachable_is_refused_with_the_code_and_site_main_gives";
    let installation = Installation::stage(test);
    let loop_twin = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; let mut i: i32 = 0; while (i < 2) { match (b) { true => { log(\"t\"); }, _ if (x == 0) => { take(s); }, false => { log(\"f\"); } }; i = i + 1; } }\nf(true, 5); f(false, 0);\n";
    let borrow_twin = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let a = \"a\"; let r = &a; match (b) { true => { log(\"t\"); }, _ if (x == 0) => { take(a); }, false => { log(\"f\"); } }; log(r); }\nf(true, 5); f(false, 0);\n";
    let return_twin = "import std::log;\nfunction pick(a: &string, c: &string, b: bool, x: i32): &string { let l = \"L\"; return match (b) { true => a, _ if (x == 0) => &l, false => c }; }\nlog(\"m\");\n";
    let store_twin = "import std::log;\nfunction keep(first: &mut &bool, input: &bool, b: bool, x: i32): void { let flag = true; match (b) { true => { log(\"t\"); }, _ if (x == 0) => { *first = &flag; }, false => { log(\"f\"); } }; }\nlog(\"m\");\n";
    let shapes = [
        check_shape(&installation, loop_twin),
        check_shape(&installation, borrow_twin),
        check_shape(&installation, return_twin),
        check_shape(&installation, store_twin),
    ];
    assert_eq!(
        shapes,
        ["R0200:3:145", "R0203:3:121", "R0202:2:80", "R0202:2:144"],
        "{test}: a dead arm made reachable is refused with the code and site main gives"
    );
}

#[test]
fn mt53_a_plain_wildcard_after_both_literals_that_moves_a_value_is_accepted_runs_and_leaves_no_live_allocation()
 {
    let test = "mt53_a_plain_wildcard_after_both_literals_that_moves_a_value_is_accepted_runs_and_leaves_no_live_allocation";
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ => { take(s); } }; take(s); }\nf(true, 5); f(false, 0);\n";
    let output = run_without_live_allocations(test, source);
    assert_eq!(output.stdout, b"t\na\nf\na\n", "{test}: program output");
}

#[test]
fn mt54_a_plain_wildcard_in_a_match_inside_a_loop_that_moves_a_value_is_accepted_runs_and_leaves_no_live_allocation()
 {
    let test = "mt54_a_plain_wildcard_in_a_match_inside_a_loop_that_moves_a_value_is_accepted_runs_and_leaves_no_live_allocation";
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; let mut i: i32 = 0; while (i < 2) { match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ => { take(s); } }; i = i + 1; } }\nf(true, 5); f(false, 0);\n";
    let output = run_without_live_allocations(test, source);
    assert_eq!(output.stdout, b"t\nt\nf\nf\n", "{test}: program output");
}

#[test]
fn mt55_a_plain_wildcard_after_both_literals_that_gives_away_a_borrowed_value_is_accepted_runs_and_leaves_no_live_allocation()
 {
    let test = "mt55_a_plain_wildcard_after_both_literals_that_gives_away_a_borrowed_value_is_accepted_runs_and_leaves_no_live_allocation";
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; let r = &s; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ => { take(s); } }; log(r); }\nf(true, 5); f(false, 0);\n";
    let output = run_without_live_allocations(test, source);
    assert_eq!(output.stdout, b"t\na\nf\na\n", "{test}: program output");
}

#[test]
fn mt56_a_plain_wildcard_after_a_guarded_wildcard_that_moves_a_value_is_accepted_runs_and_leaves_no_live_allocation()
 {
    let test = "mt56_a_plain_wildcard_after_a_guarded_wildcard_that_moves_a_value_is_accepted_runs_and_leaves_no_live_allocation";
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (x == 0) => { log(\"d\"); }, _ => { take(s); } }; take(s); }\nf(true, 5); f(false, 0);\n";
    let output = run_without_live_allocations(test, source);
    assert_eq!(output.stdout, b"t\na\nf\na\n", "{test}: program output");
}

#[test]
fn mt57_an_error_inside_a_plain_wildcard_after_both_literals_is_still_refused_at_its_site() {
    let test =
        "mt57_an_error_inside_a_plain_wildcard_after_both_literals_is_still_refused_at_its_site";
    let installation = Installation::stage(test);
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ => { take(s); take(s); } }; log(\"e\"); }\nf(true, 5); f(false, 0);\n";
    assert_eq!(
        check_shape(&installation, source),
        "R0200:3:130",
        "{test}: an error inside a plain wildcard arm after both literals is still reported at its site"
    );
}

#[test]
fn mt58_a_plain_wildcard_that_can_run_is_not_treated_as_dead_and_is_refused_with_main_s_code_and_site()
 {
    let test = "mt58_a_plain_wildcard_that_can_run_is_not_treated_as_dead_and_is_refused_with_main_s_code_and_site";
    let installation = Installation::stage(test);
    let live_twin = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, _ => { take(s); } }; take(s); }\nf(true, 5); f(false, 0);\n";
    let between_twin = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, _ => { take(s); }, false => { log(\"f\"); } }; take(s); }\nf(true, 5); f(false, 0);\n";
    let shapes = [
        check_shape(&installation, live_twin),
        check_shape(&installation, between_twin),
    ];
    assert_eq!(
        shapes,
        ["R0200:3:111", "R0200:3:135"],
        "{test}: a plain wildcard that can run is not treated as dead"
    );
}

#[test]
fn mt59_a_repeated_literal_arm_after_a_guarded_wildcard_whose_move_is_used_after_the_match_is_refused_provisional()
 {
    let test = "mt59_a_repeated_literal_arm_after_a_guarded_wildcard_whose_move_is_used_after_the_match_is_refused_provisional";
    let installation = Installation::stage(test);
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, _ if (x == 0) => { log(\"d\"); }, true => { take(s); }, false => { log(\"f\"); } }; take(s); }\nf(true, 5); f(false, 0);\n";
    assert_eq!(
        check_shape(&installation, source),
        "R0200:3:170",
        "{test}: a repeated literal arm after a guarded wildcard is refused provisionally, for ri-8t5fu to decide"
    );
}

#[test]
fn mt60_a_repeated_literal_arm_after_both_literals_with_a_plain_wildcard_is_accepted_runs_and_leaves_no_live_allocation()
 {
    let test = "mt60_a_repeated_literal_arm_after_both_literals_with_a_plain_wildcard_is_accepted_runs_and_leaves_no_live_allocation";
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, true => { take(s); }, _ => { log(\"w\"); } }; take(s); }\nf(true, 5); f(false, 0);\n";
    let output = run_without_live_allocations(test, source);
    assert_eq!(output.stdout, b"t\na\nf\na\n", "{test}: program output");
}

#[test]
fn mt61_a_repeated_literal_arm_after_both_literals_with_a_guarded_wildcard_is_accepted_runs_and_leaves_no_live_allocation()
 {
    let test = "mt61_a_repeated_literal_arm_after_both_literals_with_a_guarded_wildcard_is_accepted_runs_and_leaves_no_live_allocation";
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, true => { take(s); }, _ if (x == 0) => { log(\"d\"); } }; take(s); }\nf(true, 5); f(false, 0);\n";
    let output = run_without_live_allocations(test, source);
    assert_eq!(output.stdout, b"t\na\nf\na\n", "{test}: program output");
}

#[test]
fn mt62_a_repeated_literal_arm_after_both_literals_and_a_guarded_wildcard_is_accepted_runs_and_leaves_no_live_allocation()
 {
    let test = "mt62_a_repeated_literal_arm_after_both_literals_and_a_guarded_wildcard_is_accepted_runs_and_leaves_no_live_allocation";
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (x == 0) => { log(\"d\"); }, true => { take(s); } }; take(s); }\nf(true, 5); f(false, 0);\n";
    let output = run_without_live_allocations(test, source);
    assert_eq!(output.stdout, b"t\na\nf\na\n", "{test}: program output");
}

#[test]
fn mt63_an_error_inside_a_repeated_literal_arm_with_a_plain_wildcard_is_reported_at_its_site() {
    let test =
        "mt63_an_error_inside_a_repeated_literal_arm_with_a_plain_wildcard_is_reported_at_its_site";
    let installation = Installation::stage(test);
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, true => { take(s); take(s); }, _ => { log(\"w\"); } }; log(\"e\"); }\nf(true, 5); f(false, 0);\n";
    assert_eq!(
        check_shape(&installation, source),
        "R0200:3:133",
        "{test}: the error inside the repeated arm is reported at its site (q1_repeat_then_plain_inner, ri-qlh.172.6)"
    );
}

#[test]
fn mt64_an_error_inside_a_repeated_literal_arm_with_a_guarded_wildcard_is_reported_at_its_site() {
    let test = "mt64_an_error_inside_a_repeated_literal_arm_with_a_guarded_wildcard_is_reported_at_its_site";
    let installation = Installation::stage(test);
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, true => { take(s); take(s); }, _ if (x == 0) => { log(\"d\"); } }; log(\"e\"); }\nf(true, 5); f(false, 0);\n";
    assert_eq!(
        check_shape(&installation, source),
        "R0200:3:133",
        "{test}: the error inside the repeated arm is reported at its site (q2_repeat_then_guarded_inner, ri-qlh.172.6)"
    );
}

#[test]
fn mt65_an_error_inside_a_repeated_literal_arm_after_a_guarded_wildcard_is_reported_at_its_site() {
    let test = "mt65_an_error_inside_a_repeated_literal_arm_after_a_guarded_wildcard_is_reported_at_its_site";
    let installation = Installation::stage(test);
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true => { log(\"t\"); }, false => { log(\"f\"); }, _ if (x == 0) => { log(\"d\"); }, true => { take(s); take(s); } }; log(\"e\"); }\nf(true, 5); f(false, 0);\n";
    assert_eq!(
        check_shape(&installation, source),
        "R0200:3:165",
        "{test}: the error inside the repeated arm is reported at its site (q3_guarded_then_repeat_inner, ri-qlh.172.6)"
    );
}

#[test]
fn mt66_the_reachable_twins_made_by_dropping_the_first_true_arm_are_refused_with_main_s_code_and_site()
 {
    let test = "mt66_the_reachable_twins_made_by_dropping_the_first_true_arm_are_refused_with_main_s_code_and_site";
    let installation = Installation::stage(test);
    let q1_twin = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { false => { log(\"f\"); }, true => { take(s); }, _ => { log(\"w\"); } }; take(s); }\nf(true, 5); f(false, 0);\n";
    let q2_twin = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { false => { log(\"f\"); }, true => { take(s); }, _ if (x == 0) => { log(\"d\"); } }; take(s); }\nf(true, 5); f(false, 0);\n";
    let q3_twin = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { false => { log(\"f\"); }, _ if (x == 0) => { log(\"d\"); }, true => { take(s); } }; take(s); }\nf(true, 5); f(false, 0);\n";
    let shapes = [
        check_shape(&installation, q1_twin),
        check_shape(&installation, q2_twin),
        check_shape(&installation, q3_twin),
    ];
    assert_eq!(
        shapes,
        ["R0200:3:135", "R0200:3:147", "R0200:3:147"],
        "{test}: the reachable twins are refused with main's code and site; q3_twin_dropped is an exception, where main accepts and runs the wrong arm (ri-am3bq) and this test holds the head's refusal"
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
