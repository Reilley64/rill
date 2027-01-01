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
    let source = "import std::log;\ntype R = { s: string; n: i32; };\nlet r = R { s: \"or01 built text alpha\", n: 2i32 };\nif (r.n == 2i32) { log(r.s); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"or01 built text alpha\n",
        "{test}: program output"
    );
}

#[test]
fn or02_a_record_with_a_string_moved_into_a_function_runs_with_zero_live_allocations() {
    let test = "or02_a_record_with_a_string_moved_into_a_function_runs_with_zero_live_allocations";
    let source = "import std::log;\ntype R = { s: string; n: i32; };\nfunction f(r: R): void { log(r.s); }\nlet r = R { s: \"or02 moved text beta\", n: 2i32 };\nf(r);\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"or02 moved text beta\n",
        "{test}: program output"
    );
}

#[test]
fn or03_a_record_with_a_string_returned_from_a_function_runs_with_zero_live_allocations() {
    let test =
        "or03_a_record_with_a_string_returned_from_a_function_runs_with_zero_live_allocations";
    let source = "import std::log;\ntype R = { s: string; n: i32; };\nfunction f(): R { return R { s: \"or03 returned text gamma\", n: 3i32 }; }\nlet r = f();\nif (r.n == 3i32) { log(r.s); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"or03 returned text gamma\n",
        "{test}: program output"
    );
}

#[test]
fn or04_a_record_with_a_string_passed_through_a_reference_runs_with_zero_live_allocations() {
    let test =
        "or04_a_record_with_a_string_passed_through_a_reference_runs_with_zero_live_allocations";
    let source = "import std::log;\ntype R = { s: string; n: i32; };\nfunction f(r: &R): i32 { return r.n; }\nlet r = R { s: \"or04 borrowed text delta\", n: 2i32 };\nif (f(&r) == 2i32 && f(&r) == 2i32) { log(r.s); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"or04 borrowed text delta\n",
        "{test}: program output"
    );
}

#[test]
fn or05_a_record_rebuild_replacing_its_string_field_runs_with_zero_live_allocations() {
    let test = "or05_a_record_rebuild_replacing_its_string_field_runs_with_zero_live_allocations";
    let source = "import std::log;\ntype R = { s: string; n: i32; };\nfunction f(r: R): R { return R { ...r, s: \"or05 replaced text beta\" }; }\nlet r = f(R { s: \"or05 original text alpha\", n: 2i32 });\nif (r.n == 2i32) { log(r.s); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"or05 replaced text beta\n",
        "{test}: the rebuild's new text"
    );
}

#[test]
fn or06_a_record_rebuild_keeping_its_string_field_runs_with_zero_live_allocations() {
    let test = "or06_a_record_rebuild_keeping_its_string_field_runs_with_zero_live_allocations";
    let source = "import std::log;\ntype R = { s: string; n: i32; };\nfunction f(r: R): R { return R { ...r, n: 9i32 }; }\nlet r = f(R { s: \"or06 kept text gamma\", n: 2i32 });\nif (r.n == 9i32) { log(r.s); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"or06 kept text gamma\n",
        "{test}: the rebuild's kept text"
    );
}

#[test]
fn or07_a_record_with_a_string_used_after_it_was_moved_stays_r0200() {
    let test = "or07_a_record_with_a_string_used_after_it_was_moved_stays_r0200";
    let installation = Installation::stage(test);
    let source = "import std::log;\ntype R = { s: string; n: i32; };\nfunction f(r: R): i32 { return r.n; }\nlet r = R { s: \"or07 moved text delta\", n: 2i32 };\nlet a = f(r); let b = f(r);\nlog(\"ran\");\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0200:5:25",
        "a record with a string moved into a function stays moved"
    );
}

#[test]
fn or08_a_record_whole_write_replacing_its_string_runs_with_zero_live_allocations() {
    let test = "or08_a_record_whole_write_replacing_its_string_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nfunction f(): i32 { let mut x = \"or08 first string alpha\"; append(&mut x, &\" and grows at run time\"); let mut y = \"or08 second string beta\"; append(&mut y, &\" and grown as well\"); let mut r = R { s: x, n: 2i32 }; r = R { s: y, n: 5i32 }; log(r.s); return r.n; }\nlet n = f();\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"or08 second string beta and grown as well\n",
        "{test}: the whole-write's new text"
    );
}

#[test]
fn or09_a_record_built_as_a_temporary_behind_a_reference_runs_with_zero_live_allocations() {
    let test =
        "or09_a_record_built_as_a_temporary_behind_a_reference_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nfunction g(r: &R): i32 { return r.n; }\nfunction f(): i32 { let mut x = \"or09 temporary string alpha\"; append(&mut x, &\" and grows at run time\"); return g(&R { s: x, n: 4i32 }); }\nif (f() == 4i32) { log(\"or09 ok\"); } else { log(\"WRONG\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"or09 ok\n",
        "{test}: the borrowed temporary's result"
    );
}

#[test]
fn or10_a_field_write_replacing_a_records_string_releases_the_old_one() {
    let test = "or10_a_field_write_replacing_a_records_string_releases_the_old_one";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nfunction f(): i32 { let mut x = \"or10 first string alpha\"; append(&mut x, &\" and grows\"); let mut y = \"or10 second string beta\"; append(&mut y, &\" and grown\"); let mut r = R { s: x, n: 2i32 }; r.s = y; log(r.s); return r.n; }\nlet n = f();\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"or10 second string beta and grown\n",
        "{test}: the field write's new text"
    );
}

#[test]
fn or11_a_field_write_in_a_loop_releases_the_previous_string_each_iteration() {
    let test = "or11_a_field_write_in_a_loop_releases_the_previous_string_each_iteration";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nfunction f(): i32 { let mut x = \"or11 loop string gamma\"; append(&mut x, &\" once\"); let mut r = R { s: x, n: 0i32 }; while (r.n < 3i32) { let mut z = \"or11 loop text delta\"; append(&mut z, &\" again\"); r.s = z; r.n = r.n + 1i32; } log(r.s); return r.n; }\nlet n = f();\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"or11 loop text delta again\n",
        "{test}: the loop's last field-written text"
    );
}

#[test]
fn or12_a_record_moved_on_one_path_by_a_let_binding_runs_with_zero_live_allocations() {
    let test = "or12_a_record_moved_on_one_path_by_a_let_binding_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nfunction consume(r: R): i32 { return r.n; }\nfunction f(b: bool): i32 { let mut x = \"a2let string alpha\"; append(&mut x, &\" and grows\"); let r = R { s: x, n: 2i32 }; if (b) { let q = r; } return 1i32; }\nif (f(true) == 1i32 && f(false) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"ok\n",
        "{test}: the conditional move's result"
    );
}

#[test]
fn or13_a_record_moved_on_one_path_by_a_call_runs_with_zero_live_allocations() {
    let test = "or13_a_record_moved_on_one_path_by_a_call_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nfunction consume(r: R): i32 { return r.n; }\nfunction f(b: bool): i32 { let mut x = \"a2call string beta\"; append(&mut x, &\" and grows\"); let r = R { s: x, n: 2i32 }; if (b) { let n = consume(r); } return 1i32; }\nif (f(true) == 1i32 && f(false) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"ok\n",
        "{test}: the conditional move's result"
    );
}

#[test]
fn or14_a_record_parameter_moved_on_one_path_inside_runs_with_zero_live_allocations() {
    let test = "or14_a_record_parameter_moved_on_one_path_inside_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nfunction consume(r: R): i32 { return r.n; }\nfunction g(r: R, b: bool): i32 { if (b) { let n = consume(r); } return 1i32; }\nfunction f(b: bool): i32 { let mut x = \"a2param string gamma\"; append(&mut x, &\" and grows\"); let r = R { s: x, n: 2i32 }; return g(r, b); }\nif (f(true) == 1i32 && f(false) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"ok\n",
        "{test}: the conditional move's result"
    );
}

#[test]
fn or15_a_record_moved_on_one_match_arm_runs_with_zero_live_allocations() {
    let test = "or15_a_record_moved_on_one_match_arm_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nfunction consume(r: R): i32 { return r.n; }\nfunction f(b: bool): i32 { let mut x = \"a2match string delta\"; append(&mut x, &\" and grows\"); let r = R { s: x, n: 2i32 }; match (b) { true => { let n = consume(r); }, false => { log(\"o\"); } }; return 1i32; }\nif (f(true) == 1i32 && f(false) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"o\nok\n",
        "{test}: the conditional move's result"
    );
}

#[test]
fn or16_a_record_moved_before_a_break_runs_with_zero_live_allocations() {
    let test = "or16_a_record_moved_before_a_break_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nfunction consume(r: R): i32 { return r.n; }\nfunction f(b: bool): i32 { let mut x = \"a2break string epsilon\"; append(&mut x, &\" and grows\"); let r = R { s: x, n: 2i32 }; while (true) { if (b) { let n = consume(r); break; } break; } return 1i32; }\nif (f(true) == 1i32 && f(false) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"ok\n",
        "{test}: the conditional move's result"
    );
}

#[test]
fn or17_a_record_used_after_a_conditional_move_stays_r0200() {
    let test = "or17_a_record_used_after_a_conditional_move_stays_r0200";
    let installation = Installation::stage(test);
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nfunction consume(r: R): i32 { return r.n; }\nfunction f(b: bool): i32 { let mut x = \"a2ua string zeta\"; append(&mut x, &\" and grows\"); let r = R { s: x, n: 2i32 }; if (b) { let n = consume(r); } return r.n; }\nif (f(true) == 1i32 && f(false) == 1i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0200:5:158",
        "a record moved on one conditional path and used after the join stays moved"
    );
}

#[test]
fn or18_a_loop_rebuild_assigned_back_to_a_record_owns_and_moves_its_string() {
    let test = "or18_a_loop_rebuild_assigned_back_to_a_record_owns_and_moves_its_string";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nfunction eat(s: string): i32 { log(&s); return 1i32; }\nfunction f(): i32 { let mut x = \"loop rebuild string alpha\"; append(&mut x, &\" and grows at run time\"); let mut r = R { s: x, n: 0i32 }; while (r.n < 5i32) { r = R { ...r, n: r.n + 1i32 }; } return r.n + eat(r.s); }\nif (f() == 6i32) { log(\"ok\"); } else { log(\"WRONG\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"loop rebuild string alpha and grows at run time\nok\n",
        "{test}: the printed strings"
    );
}

#[test]
fn or19_a_nested_record_passed_to_a_function_prints_both_of_its_strings() {
    let test = "or19_a_nested_record_passed_to_a_function_prints_both_of_its_strings";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\ntype N = { r: R; t: string; };\nfunction g(n: N): i32 { let a = n.t; let b = n.r.s; log(&a); log(&b); return n.r.n; }\nfunction f(): i32 { let mut x = \"nested pass string beta\"; append(&mut x, &\" and grows\"); let mut y = \"nested pass second string gamma\"; append(&mut y, &\" and grown\"); return g(N { r: R { s: x, n: 4i32 }, t: y }); }\nif (f() == 4i32) { log(\"ok\"); } else { log(\"WRONG\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout,
        b"nested pass second string gamma and grown\nnested pass string beta and grows\nok\n",
        "{test}: the printed strings"
    );
}

#[test]
fn or20_a_nested_record_returned_from_a_function_prints_both_of_its_strings() {
    let test = "or20_a_nested_record_returned_from_a_function_prints_both_of_its_strings";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\ntype N = { r: R; t: string; };\nfunction make(): N { let mut x = \"nested return string delta\"; append(&mut x, &\" and grows\"); let mut y = \"nested return second string epsilon\"; append(&mut y, &\" and grown\"); return N { r: R { s: x, n: 4i32 }, t: y }; }\nfunction f(): i32 { let n = make(); let a = n.t; let b = n.r.s; log(&a); log(&b); return n.r.n; }\nif (f() == 4i32) { log(\"ok\"); } else { log(\"WRONG\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"nested return second string epsilon and grown\nnested return string delta and grows\nok\n",
        "{test}: the printed strings"
    );
}
