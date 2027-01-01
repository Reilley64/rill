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

const TEXT: &str = "a string that is long enough to be on the heap for sure";
const EAT: &str = "function eat(s: string): i32 { return 1i32; }\n";

fn run_owned_record_form(test: &str, source: &str) -> Output {
    let installation = Installation::stage(&format!("{test}-run"));
    support::install_runtime_archive(&installation.root);
    let entry = installation.root.join("app/main.rill");
    fs::write(&entry, source).unwrap();
    let output = installation.rill(&["run", "--check-allocations", entry.to_str().unwrap()]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        stderr(&output),
        "live allocations: 0\n",
        "{test}: the allocation report"
    );
    output
}

fn check_shape(installation: &Installation, source: &str) -> String {
    let entry = installation.root.join("app/main.rill");
    fs::write(&entry, source).unwrap();
    let output = installation.rill(&["check", entry.to_str().unwrap()]);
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
fn or01_a_record_with_a_string_built_and_dropped_runs_with_zero_live_allocations() {
    let test = "or01_a_record_with_a_string_built_and_dropped_runs_with_zero_live_allocations";
    let source = format!(
        "import std::log;\ntype R = {{ s: string; n: i32; }};\n{EAT}let r = R {{ s: \"{TEXT}\", n: 2i32 }};\nif (r.n == 2i32 && eat(r.s) == 1i32) {{ log(\"ok\"); }}\n"
    );
    let output = run_owned_record_form(test, &source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn or02_a_record_with_a_string_moved_into_a_function_runs_with_zero_live_allocations() {
    let test = "or02_a_record_with_a_string_moved_into_a_function_runs_with_zero_live_allocations";
    let source = format!(
        "import std::log;\ntype R = {{ s: string; n: i32; }};\n{EAT}function f(r: R): i32 {{ let n = r.n; eat(r.s); return n; }}\nlet r = R {{ s: \"{TEXT}\", n: 2i32 }};\nif (f(r) == 2i32) {{ log(\"ok\"); }}\n"
    );
    let output = run_owned_record_form(test, &source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn or03_a_record_with_a_string_returned_from_a_function_runs_with_zero_live_allocations() {
    let test =
        "or03_a_record_with_a_string_returned_from_a_function_runs_with_zero_live_allocations";
    let source = format!(
        "import std::log;\ntype R = {{ s: string; n: i32; }};\n{EAT}function f(n: i32): R {{ return R {{ s: \"{TEXT}\", n: n }}; }}\nlet r = f(3i32);\nif (r.n == 3i32 && eat(r.s) == 1i32) {{ log(\"ok\"); }}\n"
    );
    let output = run_owned_record_form(test, &source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn or04_a_record_with_a_string_passed_through_a_reference_runs_with_zero_live_allocations() {
    let test =
        "or04_a_record_with_a_string_passed_through_a_reference_runs_with_zero_live_allocations";
    let source = format!(
        "import std::log;\ntype R = {{ s: string; n: i32; }};\n{EAT}function f(r: &R): i32 {{ return r.n; }}\nlet r = R {{ s: \"{TEXT}\", n: 2i32 }};\nif (f(&r) == 2i32 && f(&r) == 2i32 && eat(r.s) == 1i32) {{ log(\"ok\"); }}\n"
    );
    let output = run_owned_record_form(test, &source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn or05_a_record_rebuild_replacing_its_string_field_runs_with_zero_live_allocations() {
    let test = "or05_a_record_rebuild_replacing_its_string_field_runs_with_zero_live_allocations";
    let source = format!(
        "import std::log;\ntype R = {{ s: string; n: i32; }};\n{EAT}function f(r: R): R {{ return R {{ ...r, s: \"{TEXT}\" }}; }}\nlet r = f(R {{ s: \"{TEXT}\", n: 2i32 }});\nif (r.n == 2i32 && eat(r.s) == 1i32) {{ log(\"ok\"); }}\n"
    );
    let output = run_owned_record_form(test, &source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn or06_a_record_rebuild_keeping_its_string_field_runs_with_zero_live_allocations() {
    let test = "or06_a_record_rebuild_keeping_its_string_field_runs_with_zero_live_allocations";
    let source = format!(
        "import std::log;\ntype R = {{ s: string; n: i32; }};\n{EAT}function f(r: R): R {{ return R {{ ...r, n: 9i32 }}; }}\nlet r = f(R {{ s: \"{TEXT}\", n: 2i32 }});\nif (r.n == 9i32 && eat(r.s) == 1i32) {{ log(\"ok\"); }}\n"
    );
    let output = run_owned_record_form(test, &source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn or07_a_record_with_a_string_used_after_it_was_moved_stays_r0200() {
    let test = "or07_a_record_with_a_string_used_after_it_was_moved_stays_r0200";
    let installation = Installation::stage(test);
    let source = format!(
        "import std::log;\ntype R = {{ s: string; n: i32; }};\nfunction f(r: R): i32 {{ return r.n; }}\nlet r = R {{ s: \"{TEXT}\", n: 2i32 }};\nlet a = f(r); let b = f(r);\nlog(\"ran\");\n"
    );
    assert_eq!(
        check_shape(&installation, &source),
        "R0200:5:25",
        "a record with a string moved into a function stays moved"
    );
}
