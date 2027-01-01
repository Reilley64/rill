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
fn a_failing_member_test_of_a_payload_match_leaves_no_live_allocation() {
    let test = "a_failing_member_test_of_a_payload_match_leaves_no_live_allocation";
    let source = "import std::log;\nenum B { One(bool, i32), Nil }\nfunction f(b: B): i32 { return match (b) { B.One(true, k) => k, B.One(false, k) => k * 2i32, B.Nil => 9i32 }; }\nif (f(B.One(false, 1i32)) == 2i32 && f(B.One(true, 2i32)) == 2i32 && f(B.One(false, 3i32)) == 6i32 && f(B.One(true, 4i32)) == 4i32 && f(B.Nil) == 9i32) { log(\"ok\"); }\n";
    let output = run_without_live_allocations(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn a_guarded_literal_match_that_returns_a_value_is_accepted_runs_and_leaves_no_live_allocation() {
    let test = "a_guarded_literal_match_that_returns_a_value_is_accepted_runs_and_leaves_no_live_allocation";
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): i32 { return match (b) { true if (x == 0i32) => 1i32, true => 2i32, false => 3i32 }; }\nif (f(true, 0i32) == 1i32 && f(true, 1i32) == 2i32 && f(false, 0i32) == 3i32) { log(\"ok\"); } else { log(\"WRONG\"); }\n";
    let output = run_without_live_allocations(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn a_guarded_literal_match_with_a_return_inside_an_arm_is_accepted_runs_and_leaves_no_live_allocation()
 {
    let test = "a_guarded_literal_match_with_a_return_inside_an_arm_is_accepted_runs_and_leaves_no_live_allocation";
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): i32 { let s = \"a\"; match (b) { true if (x == 0i32) => { return 1i32; }, true => { log(\"t\"); }, false => { return 3i32; } }; take(s); return 2i32; }\nif (f(true, 0i32) == 1i32 && f(true, 1i32) == 2i32 && f(false, 0i32) == 3i32) { log(\"ok\"); } else { log(\"WRONG\"); }\n";
    let output = run_without_live_allocations(test, source);
    assert_eq!(output.stdout, b"t\na\nok\n", "{test}: program output");
}

#[test]
fn a_guarded_literal_match_that_moves_in_an_arm_is_accepted_runs_and_leaves_no_live_allocation() {
    let test = "a_guarded_literal_match_that_moves_in_an_arm_is_accepted_runs_and_leaves_no_live_allocation";
    let source = "import std::log;\nfunction take(s: string): void { log(s); }\nfunction f(b: bool, x: i32): void { let s = \"a\"; match (b) { true if (x == 0i32) => { take(s); }, true => { log(\"t\"); }, false => { log(\"f\"); } }; }\nf(true, 0i32); f(true, 1i32); f(false, 0i32); f(false, 1i32);\n";
    let output = run_without_live_allocations(test, source);
    assert_eq!(output.stdout, b"a\nt\nf\nf\n", "{test}: program output");
}
