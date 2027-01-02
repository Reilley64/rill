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
        self.rill_env(&[], args)
    }

    fn rill_env(&self, env: &[(&str, &str)], args: &[&str]) -> Output {
        let mut command = Command::new(self.root.join("bin/rill"));
        command.args(args).current_dir(self.root.join("app"));
        for &(key, value) in env {
            command.env(key, value);
        }
        rill_test_support::run_staged(&mut command).expect("run the staged rill executable")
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

#[test]
fn oe01_an_enum_with_a_string_built_and_dropped_runs_with_zero_live_allocations() {
    let test = "oe01_an_enum_with_a_string_built_and_dropped_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32), None }\nfunction f(): i32 { let mut x = \"oe01 build text alpha\"; append(&mut x, &\" and grows at run time\"); let v = V.Text(x); return 0i32; }\nlet n = f();\nif (n == 0i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe02_an_enum_with_a_string_passed_to_a_function_runs_with_zero_live_allocations() {
    let test = "oe02_an_enum_with_a_string_passed_to_a_function_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32), None }\nfunction f(v: V): i32 { return match (v) { V.Text(_) => 1i32, V.Num(n) => n, V.None => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe02 pass text alpha\"; append(&mut x, &\" and grows\"); return f(V.Text(x)); }\nif (g() == 1i32 && f(V.Num(4i32)) == 4i32 && f(V.None) == 0i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe03_an_owned_enum_matched_through_a_reference_runs_with_zero_live_allocations() {
    let test = "oe03_an_owned_enum_matched_through_a_reference_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32), None }\nfunction f(v: &V): i32 { return match (v) { V.Text(_) => 1i32, V.Num(n) => n, V.None => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe03 ref text alpha\"; append(&mut x, &\" and grows\"); let v = V.Text(x); if (f(&v) == 1i32 && f(&v) == 1i32) { return 1i32; } return 0i32; }\nif (g() == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe04_an_owned_enum_returned_from_a_function_runs_with_zero_live_allocations() {
    let test = "oe04_an_owned_enum_returned_from_a_function_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32), None }\nfunction mk(): V { let mut x = \"oe04 return text alpha\"; append(&mut x, &\" and grows\"); return V.Text(x); }\nfunction f(): i32 { let a = mk(); let n = match (a) { V.Text(_) => 1i32, _ => 0i32 }; let b = V.Num(9i32); let m = match (b) { V.Num(k) => k, _ => 0i32 }; return n + m; }\nif (f() == 10i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe05_an_owned_enum_stored_in_a_record_field_runs_with_zero_live_allocations() {
    let test = "oe05_an_owned_enum_stored_in_a_record_field_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32), None }\ntype Holder = { v: V; n: i32 };\nfunction g(): i32 { let mut x = \"oe05 holder text alpha\"; append(&mut x, &\" and grows\"); let h = Holder { v: V.Text(x), n: 3i32 }; return h.n; }\nif (g() == 3i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe06_an_owned_enum_dropped_at_the_end_of_a_loop_body_runs_with_zero_live_allocations() {
    let test =
        "oe06_an_owned_enum_dropped_at_the_end_of_a_loop_body_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), None }\nfunction g(): i32 { let mut n = 0i32; let mut t = 0i32; while (n < 4i32) { n = n + 1i32; let mut x = \"oe06 loop text alpha\"; append(&mut x, &\" iter\"); let v = V.Text(x); t = t + 1i32; } return t; }\nif (g() == 4i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe07_a_record_in_a_record_in_a_variant_releases_every_string_once() {
    let test = "oe07_a_record_in_a_record_in_a_variant_releases_every_string_once";
    let source = "import std::log;\nimport std::string::append;\ntype R1 = { t: string; };\ntype R2 = { s: string; inner: R1; };\nenum V { Deep(R2), Flat(i32) }\nfunction f(v: V): i32 { return match (v) { V.Deep(_) => 1i32, V.Flat(n) => n }; }\nfunction g(): i32 { let mut x = \"oe07 deep text alpha\"; append(&mut x, &\" one\"); let mut y = \"oe07 deep text beta\"; append(&mut y, &\" two\"); return f(V.Deep(R2 { s: x, inner: R1 { t: y } })); }\nif (g() == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe08_two_enums_holding_one_record_run_with_zero_live_allocations() {
    let test = "oe08_two_enums_holding_one_record_run_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; };\nenum A { Hold(R), Plain }\nenum B { Wrap(R), Empty }\nfunction fa(a: A): i32 { return match (a) { A.Hold(_) => 1i32, A.Plain => 0i32 }; }\nfunction fb(b: B): i32 { return match (b) { B.Wrap(_) => 1i32, B.Empty => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe08 shared text alpha\"; append(&mut x, &\" one\"); let a = A.Hold(R { s: x }); let mut y = \"oe08 shared text beta\"; append(&mut y, &\" two\"); let b = B.Wrap(R { s: y }); return fa(a) + fb(b); }\nif (g() == 2i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe09_a_wild_and_a_scalar_binder_on_an_owned_variant_run_with_zero_live_allocations() {
    let test = "oe09_a_wild_and_a_scalar_binder_on_an_owned_variant_run_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Pair(string, i32), None }\nfunction f(v: V): i32 { return match (v) { V.Pair(_, n) => n, V.None => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe09 pair text alpha\"; append(&mut x, &\" and grows\"); return f(V.Pair(x, 7i32)); }\nif (g() == 7i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe10_a_failing_guard_falls_through_and_the_scrutinee_is_dropped() {
    let test = "oe10_a_failing_guard_falls_through_and_the_scrutinee_is_dropped";
    let source = "import std::log;\nimport std::string::append;\nenum V { Pair(string, i32), None }\nfunction f(v: V): i32 { return match (v) { V.Pair(_, n) if n > 100i32 => 9i32, V.Pair(_, n) => n, V.None => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe10 fall text alpha\"; append(&mut x, &\" and grows\"); return f(V.Pair(x, 7i32)); }\nif (g() == 7i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe11_an_owned_binder_in_a_pattern_runs_with_zero_live_allocations() {
    let test = "oe11_an_owned_binder_in_a_pattern_runs_with_zero_live_allocations";
    let source = "import std::log;\nenum V { Text(string), None }\nfunction f(v: V): i32 { return match (v) { V.Text(s) => 1i32, _ => 0i32 }; }\nlet v = V.Text(\"oe11 pinned text alpha\");\nif (f(v) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe12_an_owned_binder_behind_a_scalar_guard_runs_with_zero_live_allocations() {
    let test = "oe12_an_owned_binder_behind_a_scalar_guard_runs_with_zero_live_allocations";
    let source = "import std::log;\nenum V { Pair(string, i32), None }\nfunction f(v: V): i32 { return match (v) { V.Pair(s, n) if n > 0i32 => 1i32, _ => 0i32 }; }\nlet v = V.Pair(\"oe12 pinned text alpha\", 2i32);\nif (f(v) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe13_an_option_of_a_record_runs_with_zero_live_allocations() {
    let test = "oe13_an_option_of_a_record_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::option::Option;\ntype R = { s: string; n: i32; };\nfunction f(o: Option<R>): i32 { return match (o) { Option.Some(r) => r.n, Option.None => 0i32 }; }\nif (f(Option.Some(R { s: \"oe13 pinned text alpha\", n: 2i32 })) == 2i32 && f(Option.None) == 0i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe14_an_owned_enum_built_by_an_if_expression_runs_with_zero_live_allocations() {
    let test = "oe14_an_owned_enum_built_by_an_if_expression_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\nfunction f(b: bool): i32 { let mut x = \"oe14 if text alpha\"; append(&mut x, &\" and grows\"); let v = if (b) V.Text(x) else V.Num(1i32); return match (v) { V.Text(_) => 1i32, V.Num(n) => n }; }\nif (f(true) == 1i32 && f(false) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe15_a_whole_value_binder_arm_runs_with_zero_live_allocations() {
    let test = "oe15_a_whole_value_binder_arm_runs_with_zero_live_allocations";
    let source = "import std::log;\nenum V { Text(string), Num(i32) }\nfunction f(v: V): i32 { return match (v) { V.Num(n) => n, other => 0i32 }; }\nlet v = V.Text(\"oe15 whole text alpha\");\nif (f(v) == 0i32 && f(V.Num(3i32)) == 3i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe16_a_spread_rebuild_of_a_record_holding_an_owned_enum_runs_with_zero_live_allocations() {
    let test =
        "oe16_a_spread_rebuild_of_a_record_holding_an_owned_enum_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\ntype Holder = { v: V; n: i32 };\nfunction f(): i32 { let mut x = \"oe16 rebuild text alpha\"; append(&mut x, &\" one\"); let h = Holder { v: V.Text(x), n: 1i32 }; let g = Holder { ...h, n: 4i32 }; return g.n; }\nif (f() == 4i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe17_a_record_member_variant_built_in_a_loop_runs_with_zero_live_allocations() {
    let test = "oe17_a_record_member_variant_built_in_a_loop_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\ntype R3 = { s: string; n: i32 };\nenum V { Hold(R3), Plain }\nfunction f(): i32 { let mut t = 0i32; let mut i = 0i32; while (i < 4i32) { i = i + 1i32; let mut x = \"oe17 loop text alpha\"; append(&mut x, &\" iter\"); let v = V.Hold(R3 { s: x, n: i }); t = t + 1i32; } return t; }\nif (f() == 4i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe18_an_owned_record_member_binder_runs_with_zero_live_allocations() {
    let test = "oe18_an_owned_record_member_binder_runs_with_zero_live_allocations";
    let source = "import std::log;\ntype R = { s: string; };\nenum V { Hold(R), Plain }\nfunction f(v: V): i32 { return match (v) { V.Hold(r) => 1i32, V.Plain => 0i32 }; }\nlet v = V.Hold(R { s: \"oe18 pinned text alpha\" });\nif (f(v) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

fn run_owned_assign_form(test: &str, source: &str, expected_stdout: &[u8]) {
    let installation = Installation::stage(&format!("{test}-run"));
    support::install_runtime_archive(&installation.root);
    let entry = installation.root.join("app/main.rill");
    fs::write(&entry, source).unwrap();
    let output = installation.rill_env(
        &[("MallocScribble", "1"), ("MallocGuardEdges", "1")],
        &["run", "--check-allocations", entry.to_str().unwrap()],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(output.stdout, expected_stdout, "{test}: program output");
    assert_eq!(
        stderr(&output),
        "live allocations: 0\n",
        "{test}: the allocation report"
    );
}

#[test]
fn oe19_a_whole_assignment_over_an_owned_enum_releases_the_old_one_and_installs_the_new() {
    let test =
        "oe19_a_whole_assignment_over_an_owned_enum_releases_the_old_one_and_installs_the_new";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\nfunction st(n: i32): V { let mut x = \"assign first string alpha\"; append(&mut x, &\" and grows\"); match (n) { 1i32 => { return V.Text(x); }, _ => { let mut y = \"assign second string beta\"; append(&mut y, &\" and grown\"); return V.Text(y); } }; }\nfunction f(): void { let mut v = st(1i32); v = st(2i32); match (v) { V.Text(s) => { log(s); }, V.Num(_) => { log(\"num\"); } }; }\nf();\n";
    run_owned_assign_form(test, source, b"assign second string beta and grown\n");
}

#[test]
fn oe20_an_assignment_in_a_loop_over_an_owned_enum_releases_the_previous_one_each_iteration() {
    let test =
        "oe20_an_assignment_in_a_loop_over_an_owned_enum_releases_the_previous_one_each_iteration";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\nfunction f(): void { let mut x0 = \"loop initial text alpha\"; append(&mut x0, &\" zero\"); let mut v = V.Text(x0); let mut i = 0i32; while (i < 3i32) { i = i + 1i32; let mut x = \"loop text beta\"; append(&mut x, &\" iter\"); v = V.Text(x); match (v) { V.Text(s) => { log(s); }, V.Num(_) => {} }; } }\nf();\n";
    run_owned_assign_form(
        test,
        source,
        b"loop text beta iter\nloop text beta iter\nloop text beta iter\n",
    );
}

#[test]
fn oe21_a_field_write_with_an_owned_enum_releases_the_old_member() {
    let test = "oe21_a_field_write_with_an_owned_enum_releases_the_old_member";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\ntype Holder = { v: V; n: i32 };\nfunction f(): void { let mut x = \"holder text alpha\"; append(&mut x, &\" one\"); let mut h = Holder { v: V.Text(x), n: 1i32 }; let mut y = \"holder text beta\"; append(&mut y, &\" two\"); h.v = V.Text(y); match (h.v) { V.Text(s) => { log(s); }, V.Num(_) => {} }; }\nf();\n";
    run_owned_assign_form(test, source, b"holder text beta two\n");
}

#[test]
fn an_owned_enum_assigned_after_a_move_releases_nothing_and_installs_the_new_one() {
    let test = "an_owned_enum_assigned_after_a_move_releases_nothing_and_installs_the_new_one";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\nfunction st(n: i32): V { let mut x = \"after move first alpha\"; append(&mut x, &\" and grows\"); match (n) { 1i32 => { return V.Text(x); }, _ => { let mut y = \"after move second beta\"; append(&mut y, &\" and grown\"); return V.Text(y); } }; }\nfunction eat(v: V): void { match (v) { V.Text(s) => { log(s); }, V.Num(_) => {} }; }\nfunction f(): void { let mut v = st(1i32); eat(v); v = st(2i32); eat(v); }\nf();\n";
    run_owned_assign_form(
        test,
        source,
        b"after move first alpha and grows\nafter move second beta and grown\n",
    );
}

#[test]
fn a_record_rebuild_replacing_its_owned_enum_field_releases_the_old_member() {
    let test = "a_record_rebuild_replacing_its_owned_enum_field_releases_the_old_member";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\ntype F = { v: V; t: string; n: i32 };\nfunction st(n: i32): V { let mut x = \"rebuild first alpha\"; append(&mut x, &\" and grows\"); match (n) { 1i32 => { return V.Text(x); }, _ => { let mut y = \"rebuild second beta\"; append(&mut y, &\" and grown\"); return V.Text(y); } }; }\nfunction f(): void { let mut t = \"rebuild keep gamma\"; append(&mut t, &\" kept\"); let r = F { v: st(1i32), t: t, n: 3i32 }; let q = F { ...r, v: st(2i32) }; match (q.v) { V.Text(s) => { log(s); }, V.Num(_) => {} }; log(q.t); }\nf();\n";
    run_owned_assign_form(
        test,
        source,
        b"rebuild second beta and grown\nrebuild keep gamma kept\n",
    );
}

#[test]
fn an_option_of_an_owning_record_reassigned_in_a_loop_releases_the_previous_one() {
    let test = "an_option_of_an_owning_record_reassigned_in_a_loop_releases_the_previous_one";
    let source = "import std::log;\nimport std::option::Option;\nimport std::string::append;\ntype R = { s: string; n: i32 };\nfunction eat(s: string): i32 { log(s); return 1i32; }\nfunction sr(): Option<R> { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); return Option.Some(R { s: a, n: 2i32 }); }\nfunction nr(): Option<R> { return Option.None; }\nfunction f(n: i32): i32 { let mut o: Option<R> = nr(); let mut i = 0i32; while (i < n) { i = i + 1i32; o = sr(); } return match (o) { Option.Some(r) => eat(r.s), Option.None => 0i32 }; }\nif (f(3i32) == 1i32 && f(0i32) == 0i32) { log(\"ok\"); } else { log(\"WRONG\"); }\n";
    run_owned_assign_form(test, source, b"text a, long enough for the heap +a\nok\n");
}

#[test]
fn an_owned_enum_moved_on_one_path_and_assigned_on_the_other_releases_each_paths_own() {
    let test = "an_owned_enum_moved_on_one_path_and_assigned_on_the_other_releases_each_paths_own";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\nfunction st(n: i32): V { let mut x = \"onepath first alpha\"; append(&mut x, &\" and grows\"); match (n) { 1i32 => { return V.Text(x); }, _ => { let mut y = \"onepath second beta\"; append(&mut y, &\" and grown\"); return V.Text(y); } }; }\nfunction eat(v: V): void { match (v) { V.Text(s) => { log(s); }, V.Num(_) => {} }; }\nfunction f(b: bool): void { let mut v = st(1i32); if (b) { eat(v); } else { v = st(2i32); match (v) { V.Text(s) => { log(s); }, V.Num(_) => {} }; } }\nf(true); f(false);\n";
    run_owned_assign_form(
        test,
        source,
        b"onepath first alpha and grows\nonepath second beta and grown\n",
    );
}

#[test]
fn an_owned_enum_built_as_a_temporary_behind_a_reference_is_released_after_the_call() {
    let test = "an_owned_enum_built_as_a_temporary_behind_a_reference_is_released_after_the_call";
    let source = "import std::log;
import std::string::append;
import std::panic;
type R = { s: string; n: i32; };
type T2 = { a: string; b: string; n: i32; };
enum V { Text(string), Num(i32), Both(string, string), Mix(i32, string, bool), None }
enum W { Rec(R), Two(T2), Inner(V), Named { s: string; k: i32; }, Zero }
type F = { v: V; t: string; n: i32; };
enum C { Red, Green }
function st(n: i32): V { let mut x = \"built at run time, long\"; append(&mut x, &\" and grown\"); match (n) { 1i32 => { return V.Text(x); }, 2i32 => { let mut y = \"second of both, long\"; append(&mut y, &\" and grown\"); return V.Both(x, y); }, 3i32 => { return V.Mix(7i32, x, true); }, 4i32 => { return V.Num(9i32); }, _ => { return V.None; } }; }
function k(v: V): i32 { return match (v) { V.Text(_) => 1i32, V.Num(n) => n, V.Both(_, _) => 2i32, V.Mix(a, _, b) => a, V.None => 0i32 }; }
function kr(v: &V): i32 { return match (v) { V.Text(_) => 1i32, V.Num(n) => n, V.Both(_, _) => 2i32, V.Mix(a, _, b) => a, V.None => 0i32 }; }
function f(n: i32): i32 { return kr(&st(n)); }
if (f(1i32) == 1i32 && f(2i32) == 2i32 && f(3i32) == 7i32 && f(4i32) == 9i32 && f(5i32) == 0i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    run_owned_assign_form(test, source, b"ok\n");
}

#[test]
fn an_owned_enum_temporary_is_released_on_every_exit_from_a_later_argument() {
    let test = "an_owned_enum_temporary_is_released_on_every_exit_from_a_later_argument";
    let source = "import std::log;
import std::string::append;
import std::panic;
type R = { s: string; n: i32; };
type T2 = { a: string; b: string; n: i32; };
enum V { Text(string), Num(i32), Both(string, string), Mix(i32, string, bool), None }
enum W { Rec(R), Two(T2), Inner(V), Named { s: string; k: i32; }, Zero }
type F = { v: V; t: string; n: i32; };
enum C { Red, Green }
function st(n: i32): V { let mut x = \"built at run time, long\"; append(&mut x, &\" and grown\"); match (n) { 1i32 => { return V.Text(x); }, 2i32 => { let mut y = \"second of both, long\"; append(&mut y, &\" and grown\"); return V.Both(x, y); }, 3i32 => { return V.Mix(7i32, x, true); }, 4i32 => { return V.Num(9i32); }, _ => { return V.None; } }; }
function k(v: V): i32 { return match (v) { V.Text(_) => 1i32, V.Num(n) => n, V.Both(_, _) => 2i32, V.Mix(a, _, b) => a, V.None => 0i32 }; }
function kr(v: &V): i32 { return match (v) { V.Text(_) => 1i32, V.Num(n) => n, V.Both(_, _) => 2i32, V.Mix(a, _, b) => a, V.None => 0i32 }; }
function h(v: &V, n: i32): i32 { return kr(v) + n; }
function f(c: C): i32 { return h(&st(2i32), match (c) { C.Red => { return 9i32; }, C.Green => 3i32 }); }
if (f(C.Red) == 9i32 && f(C.Green) == 5i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    run_owned_assign_form(test, source, b"ok\n");
}

#[test]
fn an_option_of_an_owning_record_built_as_a_temporary_behind_a_reference_is_released() {
    let test = "an_option_of_an_owning_record_built_as_a_temporary_behind_a_reference_is_released";
    let source = "import std::log;
import std::option::Option;
import std::string::append;
type R = { s: string; n: i32; };
enum V { Text(string), Num(i32), Both(string, string), None }
enum W { Opt(Option<R>), Pair(string, Option<V>), Zero }
type F = { o: Option<R>; n: i32; };
enum C { Red, Num(i32) }
function eat(s: string): i32 { log(s); return 1i32; }
function sr(): Option<R> { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); return Option.Some(R { s: a, n: 2i32 }); }
function nr(): Option<R> { return Option.None; }
function f(o: &Option<R>): i32 { return match (o) { Option.Some(_) => 1i32, Option.None => 0i32 }; }
if (f(&sr()) == 1i32 && f(&nr()) == 0i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    run_owned_assign_form(test, source, b"ok\n");
}

#[test]
fn oe22_a_match_through_a_reference_to_an_enum_field_stays_r0605() {
    let test = "oe22_a_match_through_a_reference_to_an_enum_field_stays_r0605";
    let installation = Installation::stage(test);
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\ntype Holder = { v: V; n: i32 };\nfunction tag(h: &Holder): i32 { return match (&h.v) { V.Text(_) => 1i32, V.Num(_) => 2i32 }; }\nfunction f(): i32 { let mut x = \"oe22 ref text alpha\"; append(&mut x, &\" one\"); let h = Holder { v: V.Text(x), n: 1i32 }; return tag(&h) + h.n; }\nif (f() == 2i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0605:5:48",
        "matching through a reference to an owned enum field stays refused, so no owner is duplicated"
    );
}

#[test]
fn oe23_an_owned_enum_used_after_a_move_stays_r0200() {
    let test = "oe23_an_owned_enum_used_after_a_move_stays_r0200";
    let installation = Installation::stage(test);
    let source = "import std::log;\nenum V { Text(string), Num(i32) }\nfunction eat(v: V): i32 { return 1i32; }\nfunction f(): i32 { let v = V.Text(\"oe23 moved text alpha here\"); let a = eat(v); let b = eat(v); return a + b; }\nif (f() == 2i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0200:4:95",
        "an owned enum moved into a function stays moved"
    );
}

#[test]
fn oe24_an_enum_with_a_custom_disposer_stays_r0605() {
    let test = "oe24_an_enum_with_a_custom_disposer_stays_r0605";
    let installation = Installation::stage(test);
    let source = "import std::log;\nenum V { Text(string), Num(i32) }\nimplement dispose(value: V): void {}\nfunction f(v: V): i32 { return 1i32; }\nlet v = V.Text(\"oe24 disposer text alpha\");\nif (f(v) == 1i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0605:3:35",
        "a custom disposer stays out of the generated glue, per decision 6"
    );
}

#[test]
fn oe25_a_variant_holding_a_record_with_a_disposer_stays_r0605() {
    let test = "oe25_a_variant_holding_a_record_with_a_disposer_stays_r0605";
    let installation = Installation::stage(test);
    let source = "import std::log;\ntype D = { s: string };\nimplement dispose(value: D): void {}\nenum V { Hold(D), Plain }\nfunction f(v: V): i32 { return 1i32; }\nlet v = V.Hold(D { s: \"oe25 disposer text alpha\" });\nif (f(v) == 1i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0605:6:5",
        "a record with a disposer inside a variant stays refused too"
    );
}

#[test]
fn oe26_an_enum_chain_seventeen_deep_releases_its_string_with_zero_live_allocations() {
    let test = "oe26_an_enum_chain_seventeen_deep_releases_its_string_with_zero_live_allocations";
    let mut source = String::from("import std::log;\nimport std::string::append;\n");
    for i in 0..=16 {
        if i == 0 {
            source.push_str("enum E0 { S(string), N }\n");
        } else {
            source.push_str(&format!("enum E{i} {{ H(E{}) }}\n", i - 1));
        }
    }
    source.push_str(
        "function t(e: E16): i32 { return match (e) { E16.H(_) => 1i32, _ => 0i32 }; }\n",
    );
    source.push_str("let mut a = \"oe26 deep text alpha\"; append(&mut a, &\" and grown\");\n");
    let mut wrapped = String::from("a");
    for i in 0..=16 {
        wrapped = if i == 0 {
            format!("E0.S({wrapped})")
        } else {
            format!("E{i}.H({wrapped})")
        };
    }
    source.push_str(&format!("if (t({wrapped}) == 1i32) {{ log(\"ok\"); }}\n"));
    let output = run_owned_record_form(test, &source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe27_a_guarded_whole_value_binder_of_an_owned_enum_runs_with_zero_live_allocations() {
    let test = "oe27_a_guarded_whole_value_binder_of_an_owned_enum_runs_with_zero_live_allocations";
    let source = "import std::log;\nenum V { Text(string), Num(i32) }\nfunction g(v: V): i32 { return 1i32; }\nfunction f(v: V, x: i32): i32 { return match (v) { w if (x == 1i32) => g(w), V.Text(_) => 50i32, _ => 0i32 }; }\nif (f(V.Text(\"oe27 pinned text alpha\"), 1i32) == 1i32 && f(V.Text(\"second\"), 0i32) == 50i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe37_a_guard_that_reads_an_owned_binder_stays_r0605() {
    let test = "oe37_a_guard_that_reads_an_owned_binder_stays_r0605";
    let installation = Installation::stage(test);
    let source = "import std::log;\nenum V { Pair(string, i32), None }\nfunction show(s: string): i32 { return 1i32; }\nfunction f(v: V): i32 { return match (v) { V.Pair(s, n) if show(s) == 1i32 => 1i32, _ => 0i32 }; }\nif (f(V.Pair(\"oe37 pinned text alpha\", 2i32)) == 1i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0605:4:65",
        "the guard runs before the payload is taken, so reading an owned binder stays refused"
    );
}

#[test]
fn oe38_a_guard_that_reads_the_whole_value_binder_stays_r0605() {
    let test = "oe38_a_guard_that_reads_the_whole_value_binder_stays_r0605";
    let installation = Installation::stage(test);
    let source = "import std::log;\nenum V { Text(string), Num(i32) }\nfunction g(v: V): i32 { return 1i32; }\nfunction f(v: V, x: i32): i32 { return match (v) { w if (g(w) == 1i32) => 2i32, _ => 0i32 }; }\nif (f(V.Text(\"oe38 pinned text alpha\"), 1i32) == 2i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0605:4:60",
        "the whole value is read only once the guard has answered, so a guard that reads it stays refused"
    );
}

#[test]
fn oe39_a_guard_call_over_a_scalar_binder_with_an_owned_take_runs_with_zero_live_allocations() {
    let test =
        "oe39_a_guard_call_over_a_scalar_binder_with_an_owned_take_runs_with_zero_live_allocations";
    let source = "import std::log;\nenum V { Pair(string, i32), None }\nfunction show(n: i32): i32 { return 1i32; }\nfunction f(v: V): i32 { return match (v) { V.Pair(s, n) if show(n) == 1i32 => 1i32, _ => 0i32 }; }\nif (f(V.Pair(\"oe39 control text alpha\", 2i32)) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe28_an_owned_binder_in_a_pattern_takes_the_string_out_of_the_match() {
    let test = "oe28_an_owned_binder_in_a_pattern_takes_the_string_out_of_the_match";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), None }\nfunction show(s: string): i32 { log(s); return 1i32; }\nfunction f(v: V): i32 { return match (v) { V.Text(s) => show(s), V.None => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe28 take text alpha\"; append(&mut x, &\" and grown\"); return f(V.Text(x)); }\nif (g() == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"oe28 take text alpha and grown\nok\n",
        "{test}: program output"
    );
}

#[test]
fn oe29_two_owned_binders_take_both_strings_out_of_the_match() {
    let test = "oe29_two_owned_binders_take_both_strings_out_of_the_match";
    let source = "import std::log;\nimport std::string::append;\nenum V { Both(string, string), None }\nfunction show2(a: string, b: string): i32 { log(a); log(b); return 2i32; }\nfunction f(v: V): i32 { return match (v) { V.Both(a, b) => show2(a, b), V.None => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe29 first text alpha\"; append(&mut x, &\" one\"); let mut y = \"oe29 second text beta\"; append(&mut y, &\" two\"); return f(V.Both(x, y)); }\nif (g() == 2i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"oe29 first text alpha one\noe29 second text beta two\nok\n",
        "{test}: program output"
    );
}

#[test]
fn oe30_an_owned_binder_beside_a_scalar_binder_takes_the_string_out() {
    let test = "oe30_an_owned_binder_beside_a_scalar_binder_takes_the_string_out";
    let source = "import std::log;\nimport std::string::append;\nenum V { Mix(i32, string, bool), None }\nfunction show_mix(n: i32, s: string): i32 { if (n == 7i32) { log(s); return 1i32; } return 0i32; }\nfunction f(v: V): i32 { return match (v) { V.Mix(n, s, _) => show_mix(n, s), V.None => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe30 mix text alpha\"; append(&mut x, &\" grown\"); return f(V.Mix(7i32, x, true)); }\nif (g() == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"oe30 mix text alpha grown\nok\n",
        "{test}: program output"
    );
}

#[test]
fn oe31_a_wildcard_over_an_owned_member_takes_it_into_a_temporary_that_is_dropped() {
    let test = "oe31_a_wildcard_over_an_owned_member_takes_it_into_a_temporary_that_is_dropped";
    let source = "import std::log;\nimport std::string::append;\nenum V { Both(string, string), None }\nfunction show(a: string): i32 { log(a); return 1i32; }\nfunction f(v: V): i32 { return match (v) { V.Both(a, _) => show(a), V.None => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe31 kept text alpha\"; append(&mut x, &\" one\"); let mut y = \"oe31 dropped text beta\"; append(&mut y, &\" two\"); return f(V.Both(x, y)); }\nif (g() == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"oe31 kept text alpha one\nok\n",
        "{test}: program output"
    );
}

#[test]
fn oe32_an_owned_record_binder_takes_the_record_out_of_the_match() {
    let test = "oe32_an_owned_record_binder_takes_the_record_out_of_the_match";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nenum W { Rec(R), Plain }\nfunction show_r(r: R): i32 { log(r.s); return r.n; }\nfunction f(w: W): i32 { return match (w) { W.Rec(r) => show_r(r), W.Plain => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe32 rec text alpha\"; append(&mut x, &\" grown\"); return f(W.Rec(R { s: x, n: 4i32 })); }\nif (g() == 4i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"oe32 rec text alpha grown\nok\n",
        "{test}: program output"
    );
}

#[test]
fn oe33_named_field_owned_binders_take_their_members_out_of_the_match() {
    let test = "oe33_named_field_owned_binders_take_their_members_out_of_the_match";
    let source = "import std::log;\nimport std::string::append;\nenum W { Named { s: string; k: i32 }, Zero }\nfunction show_n(s: string, k: i32): i32 { log(s); return k; }\nfunction f(w: W): i32 { return match (w) { W.Named { s, k } => show_n(s, k), W.Zero => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe33 named text alpha\"; append(&mut x, &\" grown\"); return f(W.Named { s: x, k: 5i32 }); }\nif (g() == 5i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"oe33 named text alpha grown\nok\n",
        "{test}: program output"
    );
}

#[test]
fn oe34_an_owned_binder_deeper_than_a_direct_member_stays_r0605() {
    let test = "oe34_an_owned_binder_deeper_than_a_direct_member_stays_r0605";
    let installation = Installation::stage(test);
    let source = "import std::log;\ntype R = { s: string; n: i32; };\nenum W { Rec(R), Plain }\nfunction f(w: W): i32 { return match (w) { W.Rec({ s: s, n: q }) => 1i32, W.Plain => 0i32 }; }\nlet w = W.Rec(R { s: \"oe34 pinned text alpha\", n: 2i32 });\nif (f(w) == 1i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0605:4:32",
        "an owned binder deeper than a direct member stays refused in this pass"
    );
}

#[test]
fn oe35_an_owned_binder_in_a_nested_variant_stays_r0605() {
    let test = "oe35_an_owned_binder_in_a_nested_variant_stays_r0605";
    let installation = Installation::stage(test);
    let source = "import std::log;\nenum V { Text(string), Num(i32) }\nenum W { Inner(V), Zero }\nfunction f(w: W): i32 { return match (w) { W.Inner(V.Text(s)) => 1i32, W.Inner(_) => 0i32, W.Zero => 2i32 }; }\nlet w = W.Inner(V.Text(\"oe35 pinned text alpha\"));\nif (f(w) == 1i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0605:4:32",
        "an owned binder in a nested variant stays refused in this pass"
    );
}

#[test]
fn oe36_an_owned_binder_through_a_reference_stays_r0605() {
    let test = "oe36_an_owned_binder_through_a_reference_stays_r0605";
    let installation = Installation::stage(test);
    let source = "import std::log;\nenum V { Text(string), None }\nfunction kr(v: &V): i32 { return match (v) { V.Text(s) => 1i32, _ => 0i32 }; }\nlet v = V.Text(\"oe36 pinned text alpha\");\nif (kr(&v) == 1i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0605:3:34",
        "an owned binder behind a reference stays out, per decision 9"
    );
}

#[test]
fn oe40_a_taken_binder_moved_on_one_path_and_held_on_the_other_releases_once() {
    let test = "oe40_a_taken_binder_moved_on_one_path_and_held_on_the_other_releases_once";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\nfunction eat(s: string): i32 { return 1i32; }\nfunction f(b: bool): i32 { let mut x = \"one path text, long enough to be on the heap for sure\"; append(&mut x, &\" and grown\"); let v = V.Text(x); return match (v) { V.Text(s) => { if (b) { return eat(s); } return 2i32; }, _ => 0i32 }; }\nif (f(true) == 1i32 && f(false) == 2i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe41_a_self_tail_call_from_an_arm_that_took_its_payload_runs_with_zero_live_allocations() {
    let test =
        "oe41_a_self_tail_call_from_an_arm_that_took_its_payload_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\nfunction count(n: i32, v: V): i32 { return match (v) { V.Text(s) => { if (n > 0i32) { return count(n - 1i32, V.Text(s)); } return 1i32; }, _ => 0i32 }; }\nfunction g(): i32 { let mut x = \"tail text, long enough to be on the heap for sure\"; append(&mut x, &\" and grown\"); return count(3i32, V.Text(x)); }\nif (g() == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe42_an_omitted_owned_named_field_of_a_record_pattern_is_taken_and_dropped() {
    let test = "oe42_an_omitted_owned_named_field_of_a_record_pattern_is_taken_and_dropped";
    let source = "import std::log;\nimport std::string::append;\nenum W { Two { a: string; b: string }, Z }\nfunction show(a: string): i32 { log(a); return 1i32; }\nfunction f(w: W): i32 { return match (w) { W.Two { a } => show(a), W.Z => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe42 kept text alpha\"; append(&mut x, &\" one\"); let mut y = \"oe42 omitted text beta\"; append(&mut y, &\" two\"); return f(W.Two { a: x, b: y }); }\nif (g() == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"oe42 kept text alpha one\nok\n",
        "{test}: program output"
    );
}

#[test]
fn oe43_an_owned_member_under_a_nested_pattern_is_taken_and_dropped() {
    let test = "oe43_an_owned_member_under_a_nested_pattern_is_taken_and_dropped";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nenum X { Pair(string, R), Z }\nfunction show(s: string): i32 { log(s); return 1i32; }\nfunction f(x: X): i32 { return match (x) { X.Pair(s, { s: _, n: q }) => show(s), X.Z => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe43 pair text alpha\"; append(&mut x, &\" one\"); return f(X.Pair(x, R { s: \"oe43 inner text beta\", n: 4i32 })); }\nif (g() == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"oe43 pair text alpha one\nok\n",
        "{test}: program output"
    );
}

#[test]
fn oe44_two_owned_members_omitted_in_one_arm_are_released_in_place() {
    let test = "oe44_two_owned_members_omitted_in_one_arm_are_released_in_place";
    let source = "import std::log;\nimport std::string::append;\nenum W { Three { a: string; b: string; c: string }, Z }\nfunction eat(s: string): i32 { log(s); return 1i32; }\nfunction f(w: W): i32 { return match (w) { W.Three { a } => eat(a), W.Z => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe44 kept text alpha\"; append(&mut x, &\" one\"); let mut y = \"oe44 omitted text beta\"; append(&mut y, &\" two\"); let mut z = \"oe44 omitted text gamma\"; append(&mut z, &\" three\"); return f(W.Three { a: x, b: y, c: z }); }\nif (g() == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"oe44 kept text alpha one\nok\n",
        "{test}: program output"
    );
}

#[test]
fn oe45_a_guard_that_borrows_an_owned_binder_stays_r0605() {
    let test = "oe45_a_guard_that_borrows_an_owned_binder_stays_r0605";
    let installation = Installation::stage(test);
    let source = "import std::log;\nenum V { Text(string), None }\nfunction len(s: &string): i32 { return 1i32; }\nfunction f(v: V): i32 { return match (v) { V.Text(s) if len(&s) == 1i32 => 1i32, _ => 0i32 }; }\nif (f(V.Text(\"oe45 pinned text alpha\")) == 1i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0605:4:61",
        "the guard runs before the payload is taken, so borrowing an owned binder stays refused"
    );
}

#[test]
fn oe46_a_guarded_whole_binder_through_a_reference_runs_with_zero_live_allocations() {
    let test = "oe46_a_guarded_whole_binder_through_a_reference_runs_with_zero_live_allocations";
    let source = "import std::log;\nenum V { Text(string), Num(i32) }\nfunction g(v: &V): i32 { return 1i32; }\nfunction f(v: &V, x: i32): i32 { return match (v) { w if (x == 1i32 && g(w) == 1i32) => 2i32, _ => 0i32 }; }\nlet v = V.Text(\"oe46 ref whole text alpha\");\nif (f(&v, 1i32) == 2i32 && f(&v, 0i32) == 0i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe47_a_loop_taking_a_record_and_moving_it_on_one_path_runs_with_zero_live_allocations() {
    let test =
        "oe47_a_loop_taking_a_record_and_moving_it_on_one_path_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nenum W { Rec(R), Plain }\nfunction eat_r(r: R): i32 { return r.n; }\nfunction f(): i32 { let mut i = 0i32; while (i < 4i32) { i = i + 1i32; let mut x = \"oe47 loop text alpha\"; append(&mut x, &\" iter\"); match (W.Rec(R { s: x, n: i })) { W.Rec(r) => { if (i == 2i32) { let q = eat_r(r); } else { let _q = r.n; } }, W.Plain => { i = i + 0i32; } }; } return i; }\nif (f() == 4i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe48_moving_a_field_out_of_a_taken_record_binder_runs_with_zero_live_allocations() {
    let test = "oe48_moving_a_field_out_of_a_taken_record_binder_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nenum W { Rec(R), Plain }\nfunction show(s: string): i32 { log(s); return 1i32; }\nfunction f(w: W): i32 { return match (w) { W.Rec(r) => { let s = r.s; if (r.n == 4i32) { return show(s); } return 0i32; }, W.Plain => 9i32 }; }\nfunction g(): i32 { let mut x = \"oe48 rs move text alpha\"; append(&mut x, &\" grown\"); return f(W.Rec(R { s: x, n: 4i32 })); }\nif (g() == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"oe48 rs move text alpha grown\nok\n",
        "{test}: program output"
    );
}

#[test]
fn oe49_a_guard_reading_the_whole_value_of_a_scalar_enum_runs_with_both_answers() {
    let test = "oe49_a_guard_reading_the_whole_value_of_a_scalar_enum_runs_with_both_answers";
    let source = "import std::log;\nenum C { Red, Num(i32) }\nfunction g(c: C): bool { return match (c) { C.Red => true, C.Num(_) => false }; }\nfunction f(c: C): i32 { return match (c) { w if g(w) => 1i32, _ => 0i32 }; }\nif (f(C.Red) == 1i32 && f(C.Num(5)) == 0i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe50_an_option_of_an_owned_enum_runs_some_and_none_at_zero_live_allocations() {
    let test = "oe50_an_option_of_an_owned_enum_runs_some_and_none_at_zero_live_allocations";
    let source = "import std::log;\nimport std::option::Option;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\nfunction show(s: string): i32 { log(s); return 1i32; }\nfunction showv(v: V): i32 { return match (v) { V.Text(s) => show(s), V.Num(n) => n }; }\nfunction f(o: Option<V>): i32 { return match (o) { Option.Some(v) => showv(v), Option.None => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe50 opt text alpha\"; append(&mut x, &\" grown\"); return f(Option.Some(V.Text(x))); }\nif (g() == 1i32 && f(Option.None) == 0i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"oe50 opt text alpha grown\nok\n",
        "{test}: program output"
    );
}

#[test]
fn oe51_a_wildcard_over_an_option_of_a_record_runs_with_zero_live_allocations() {
    let test = "oe51_a_wildcard_over_an_option_of_a_record_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::option::Option;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nfunction f(o: Option<R>): i32 { return match (o) { Option.Some(_) => 1i32, Option.None => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe51 wild text alpha\"; append(&mut x, &\" grown\"); return f(Option.Some(R { s: x, n: 2i32 })); }\nif (g() == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe52_a_guard_reading_an_owned_option_binder_stays_r0605() {
    let test = "oe52_a_guard_reading_an_owned_option_binder_stays_r0605";
    let installation = Installation::stage(test);
    let source = "import std::log;\nimport std::option::Option;\ntype R = { s: string; n: i32; };\nfunction f(o: Option<R>): i32 { return match (o) { Option.Some(r) if r.n > 0i32 => 1i32, Option.Some(_) => 2i32, Option.None => 0i32 }; }\nif (f(Option.Some(R { s: \"oe52 pinned text alpha\", n: 2i32 })) == 1i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0605:4:70",
        "the guard runs before the payload is taken, so reading the owned binder stays refused"
    );
}

#[test]
fn oe53_a_guard_over_an_option_arm_that_does_not_read_the_binder_runs() {
    let test = "oe53_a_guard_over_an_option_arm_that_does_not_read_the_binder_runs";
    let source = "import std::log;\nimport std::option::Option;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nfunction f(o: Option<R>, k: i32): i32 { return match (o) { Option.Some(r) if k > 0i32 => 1i32, _ => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe53 guard text alpha\"; append(&mut x, &\" grown\"); return f(Option.Some(R { s: x, n: 2i32 }), 1i32); }\nif (g() == 1i32 && f(Option.Some(R { s: \"second\", n: 3i32 }), 0i32) == 0i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe54_an_exit_from_an_option_arm_that_holds_its_binder_runs_with_zero_live_allocations() {
    let test =
        "oe54_an_exit_from_an_option_arm_that_holds_its_binder_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::option::Option;\nimport std::string::append;\ntype R = { s: string; n: i32; };\nfunction f(o: Option<R>): i32 { return match (o) { Option.Some(r) => { log(\"held\"); return 1i32; }, Option.None => 0i32 }; }\nfunction g(): i32 { let mut x = \"oe54 exit text alpha\"; append(&mut x, &\" grown\"); return f(Option.Some(R { s: x, n: 4i32 })); }\nif (g() == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"held\nok\n", "{test}: program output");
}

#[test]
fn oe55_an_option_of_a_record_stored_in_a_record_field_runs_with_zero_live_allocations() {
    let test =
        "oe55_an_option_of_a_record_stored_in_a_record_field_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nimport std::option::Option;\ntype R = { s: string; n: i32; };\ntype Holder = { o: Option<R>; n: i32 };\nfunction f(h: Holder): i32 { return h.n; }\nfunction g(): i32 { let mut x = \"oe55 field text alpha\"; append(&mut x, &\" grown\"); let h = Holder { o: Option.Some(R { s: x, n: 2i32 }), n: 5i32 }; return f(h); }\nif (g() == 5i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe56_an_option_of_an_option_of_a_record_runs_with_zero_live_allocations() {
    let test = "oe56_an_option_of_an_option_of_a_record_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::option::Option;\ntype R = { s: string; n: i32; };\nfunction f(o: Option<Option<R>>): i32 { return match (o) { Option.Some(inner) => match (inner) { Option.Some(r) => r.n, Option.None => 1i32 }, Option.None => 0i32 }; }\nif (f(Option.Some(Option.Some(R { s: \"oe56 nested text alpha\", n: 2i32 }))) == 2i32 && f(Option.None) == 0i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(output.stdout, b"ok\n", "{test}: program output");
}

#[test]
fn oe57_an_option_of_a_reference_keeps_its_refusal() {
    let test = "oe57_an_option_of_a_reference_keeps_its_refusal";
    let installation = Installation::stage(test);
    let source = "import std::log;\nimport std::option::Option;\nfunction f(x: i32): i32 { let o = Option.Some(&x); return 1i32; }\nif (f(2i32) == 1i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0605:3:31",
        "an Option of a reference keeps its old path and answer"
    );
}

#[test]
fn oe58_an_option_of_a_record_with_a_custom_disposer_keeps_its_refusal() {
    let test = "oe58_an_option_of_a_record_with_a_custom_disposer_keeps_its_refusal";
    let installation = Installation::stage(test);
    let source = "import std::log;\nimport std::option::Option;\ntype R = { s: string; n: i32; };\nimplement dispose(value: R): void {}\nfunction f(o: Option<R>): i32 { return 1i32; }\nif (f(Option.Some(R { s: \"oe58 disposer text alpha\", n: 2i32 })) == 1i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0605:6:7",
        "a custom disposer stays out of the generated glue, per decision 6"
    );
}

#[test]
fn oe59_an_omitted_owned_member_beside_a_tested_one_is_released_in_place() {
    let test = "oe59_an_omitted_owned_member_beside_a_tested_one_is_released_in_place";
    let source = "import std::log;\nimport std::string::append;\nenum W { Named { s: string; t: string; k: i32 }, Zero }\nfunction eat(s: string): i32 { log(s); return 1i32; }\nfunction f(w: W): i32 { return match (w) { W.Named { s, k: 3i32 } => eat(s), _ => 0i32 }; }\nfunction g(): i32 { let mut a = \"oe59 text alpha\"; append(&mut a, &\" one\"); let mut b = \"oe59 omitted text beta\"; append(&mut b, &\" two\"); return f(W.Named { s: a, t: b, k: 3i32 }); }\nif (g() == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"oe59 text alpha one\nok\n",
        "{test}: program output"
    );
}

#[test]
fn oe60_an_omitted_owned_member_beside_a_tested_one_passes_a_guard() {
    let test = "oe60_an_omitted_owned_member_beside_a_tested_one_passes_a_guard";
    let source = "import std::log;\nimport std::string::append;\nenum W { Named { s: string; t: string; k: i32 }, Zero }\nfunction eat(s: string): i32 { log(s); return 1i32; }\nfunction f(w: W, x: bool): i32 { return match (w) { W.Named { s, k: 3i32 } if x => eat(s), _ => 0i32 }; }\nfunction g(): i32 { let mut a = \"oe60 text alpha\"; append(&mut a, &\" one\"); let mut b = \"oe60 omitted text beta\"; append(&mut b, &\" two\"); return f(W.Named { s: a, t: b, k: 3i32 }, true); }\nif (g() == 1i32 && f(W.Named { s: \"other\", t: \"other two\", k: 3i32 }, false) == 0i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"oe60 text alpha one\nok\n",
        "{test}: program output"
    );
}

#[test]
fn oe61_an_owned_enum_moved_on_one_path_by_a_let_binding_runs_with_zero_live_allocations() {
    let test =
        "oe61_an_owned_enum_moved_on_one_path_by_a_let_binding_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), None }\nfunction consume(v: V): i32 { return 1i32; }\nfunction f(b: bool): i32 { let mut x = \"oe61 let string alpha\"; append(&mut x, &\" and grows\"); let v = V.Text(x); if (b) { let q = v; } return 1i32; }\nif (f(true) == 1i32 && f(false) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"ok\n",
        "{test}: the conditional move's result"
    );
}

#[test]
fn oe62_an_owned_enum_moved_on_one_path_by_a_call_runs_with_zero_live_allocations() {
    let test = "oe62_an_owned_enum_moved_on_one_path_by_a_call_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), None }\nfunction consume(v: V): i32 { return 1i32; }\nfunction f(b: bool): i32 { let mut x = \"oe62 call string beta\"; append(&mut x, &\" and grows\"); let v = V.Text(x); if (b) { let n = consume(v); } return 1i32; }\nif (f(true) == 1i32 && f(false) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"ok\n",
        "{test}: the conditional move's result"
    );
}

#[test]
fn oe63_an_owned_enum_parameter_moved_on_one_path_inside_runs_with_zero_live_allocations() {
    let test =
        "oe63_an_owned_enum_parameter_moved_on_one_path_inside_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), None }\nfunction consume(v: V): i32 { return 1i32; }\nfunction g(v: V, b: bool): i32 { if (b) { let n = consume(v); } return 1i32; }\nfunction f(b: bool): i32 { let mut x = \"oe63 param string gamma\"; append(&mut x, &\" and grows\"); let v = V.Text(x); return g(v, b); }\nif (f(true) == 1i32 && f(false) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"ok\n",
        "{test}: the conditional move's result"
    );
}

#[test]
fn oe64_an_owned_enum_moved_on_one_match_arm_runs_with_zero_live_allocations() {
    let test = "oe64_an_owned_enum_moved_on_one_match_arm_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), None }\nfunction consume(v: V): i32 { return 1i32; }\nfunction f(b: bool): i32 { let mut x = \"oe64 match string delta\"; append(&mut x, &\" and grows\"); let v = V.Text(x); match (b) { true => { let n = consume(v); }, false => { log(\"o\"); } }; return 1i32; }\nif (f(true) == 1i32 && f(false) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"o\nok\n",
        "{test}: the conditional move's result"
    );
}

#[test]
fn oe65_an_owned_enum_moved_before_a_break_runs_with_zero_live_allocations() {
    let test = "oe65_an_owned_enum_moved_before_a_break_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), None }\nfunction consume(v: V): i32 { return 1i32; }\nfunction f(b: bool): i32 { let mut x = \"oe65 break string epsilon\"; append(&mut x, &\" and grows\"); let v = V.Text(x); while (true) { if (b) { let n = consume(v); break; } break; } return 1i32; }\nif (f(true) == 1i32 && f(false) == 1i32) { log(\"ok\"); }\n";
    let output = run_owned_record_form(test, source);
    assert_eq!(
        output.stdout, b"ok\n",
        "{test}: the conditional move's result"
    );
}

fn run_dead_owned_arm_form(test: &str, source: &str, expected_stdout: &[u8]) {
    let installation = Installation::stage(&format!("{test}-run"));
    support::install_runtime_archive(&installation.root);
    let entry = installation.root.join("app/main.rill");
    fs::write(&entry, source).unwrap();
    let checked = installation.rill(&["check", entry.to_str().unwrap()]);
    assert!(checked.status.success(), "{}", stderr(&checked));
    let report = stderr(&checked);
    let warnings = report.matches("warning[R0703]").count();
    assert_eq!(warnings, 1, "{test}: the dead-arm warning in {report}");
    let output = installation.rill_env(
        &[("MallocScribble", "1"), ("MallocGuardEdges", "1")],
        &["run", "--check-allocations", entry.to_str().unwrap()],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(output.stdout, expected_stdout, "{test}: program output");
    assert_eq!(
        stderr(&output),
        "live allocations: 0\n",
        "{test}: the allocation report"
    );
}

#[test]
fn an_owned_arm_after_a_wildcard_is_dead_warns_r0703_and_runs_with_zero_live_allocations() {
    let test =
        "an_owned_arm_after_a_wildcard_is_dead_warns_r0703_and_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\nfunction st(n: i32): V { let mut x = \"dead after wild alpha\"; append(&mut x, &\" and grown\"); match (n) { 1i32 => { return V.Text(x); }, _ => { return V.Num(4i32); } }; }\nfunction f(n: i32): void { match (st(n)) { V.Text(s) => { log(s); }, _ => { log(\"wild ran\"); }, V.Text(t) => { log(t); } }; }\nf(1i32); f(4i32);\n";
    run_dead_owned_arm_form(test, source, b"dead after wild alpha and grown\nwild ran\n");
}

#[test]
fn an_owned_arm_after_the_same_variant_is_dead_warns_r0703_and_runs_with_zero_live_allocations() {
    let test = "an_owned_arm_after_the_same_variant_is_dead_warns_r0703_and_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\nfunction st(n: i32): V { let mut x = \"dead after same beta\"; append(&mut x, &\" and grown\"); match (n) { 1i32 => { return V.Text(x); }, _ => { return V.Num(4i32); } }; }\nfunction f(n: i32): void { match (st(n)) { V.Num(_) => { log(\"num ran\"); }, V.Text(s) => { log(s); }, V.Text(t) => { log(t); } }; }\nf(1i32); f(4i32);\n";
    run_dead_owned_arm_form(test, source, b"dead after same beta and grown\nnum ran\n");
}

#[test]
fn a_guarded_owned_arm_after_an_unguarded_one_is_dead_warns_r0703_and_runs_with_zero_live_allocations()
 {
    let test = "a_guarded_owned_arm_after_an_unguarded_one_is_dead_warns_r0703_and_runs_with_zero_live_allocations";
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), Num(i32) }\nfunction st(n: i32): V { let mut x = \"dead guarded gamma\"; append(&mut x, &\" and grown\"); match (n) { 1i32 => { return V.Text(x); }, _ => { return V.Num(4i32); } }; }\nfunction f(n: i32): void { match (st(n)) { V.Text(s) => { log(s); }, V.Num(_) => { log(\"num ran\"); }, V.Text(t) if (n == 1i32) => { log(t); } }; }\nf(1i32); f(4i32);\n";
    run_dead_owned_arm_form(test, source, b"dead guarded gamma and grown\nnum ran\n");
}

#[test]
fn oe66_an_owned_enum_used_after_a_conditional_move_stays_r0200() {
    let test = "oe66_an_owned_enum_used_after_a_conditional_move_stays_r0200";
    let installation = Installation::stage(test);
    let source = "import std::log;\nimport std::string::append;\nenum V { Text(string), None }\nfunction consume(v: V): i32 { return 1i32; }\nfunction f(b: bool): i32 { let mut x = \"oe66 ua string zeta\"; append(&mut x, &\" and grows\"); let v = V.Text(x); if (b) { let n = consume(v); } let m = consume(v); return m; }\nif (f(true) == 1i32 && f(false) == 1i32) { log(\"ok\"); }\n";
    assert_eq!(
        check_shape(&installation, &source),
        "R0200:5:160",
        "an owned enum moved on one conditional path and used after the join stays moved"
    );
}

#[test]
fn an_owned_enum_taken_apart_by_a_match_and_installed_by_an_assignment_releases_the_old_one() {
    let test =
        "an_owned_enum_taken_apart_by_a_match_and_installed_by_an_assignment_releases_the_old_one";
    let source = "import std::log;
import std::option::Option;
import std::string::append;
type R = { s: string; n: i32; };
enum V { Text(string), Num(i32), Both(string, string) }
type F = { v: V; t: string; n: i32; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); let mut b = \"text b, long enough for the heap\"; append(&mut b, &\" +b\"); match (n) { 1i32 => { return V.Text(a); }, 2i32 => { return V.Both(a, b); }, _ => { return V.Num(n); } }; }
function k(v: &V): i32 { return match (v) { V.Text(_) => 1i32, V.Both(_, _) => 2i32, V.Num(n) => n }; }
function e(v: V): i32 { return match (v) { V.Text(s) => eat(s), V.Both(a, b) => eat(a) + eat(b), V.Num(n) => n }; }
function f(): i32 { let mut t0 = \"text t0, long enough for the heap\"; append(&mut t0, &\" +t\"); let mut v: V = st(1i32); v = match (v) { V.Text(s) => V.Both(s, t0), w => w }; return e(v); }
if (f() == 2i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    run_owned_assign_form(
        test,
        source,
        b"text a, long enough for the heap +a\ntext t0, long enough for the heap +t\nok\n",
    );
}

#[test]
fn an_owned_enum_taken_apart_and_installed_inside_a_loop_releases_the_previous_one() {
    let test = "an_owned_enum_taken_apart_and_installed_inside_a_loop_releases_the_previous_one";
    let source = "import std::log;
import std::option::Option;
import std::string::append;
type R = { s: string; n: i32; };
enum V { Text(string), Num(i32), Both(string, string) }
type F = { v: V; t: string; n: i32; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); let mut b = \"text b, long enough for the heap\"; append(&mut b, &\" +b\"); match (n) { 1i32 => { return V.Text(a); }, 2i32 => { return V.Both(a, b); }, _ => { return V.Num(n); } }; }
function k(v: &V): i32 { return match (v) { V.Text(_) => 1i32, V.Both(_, _) => 2i32, V.Num(n) => n }; }
function e(v: V): i32 { return match (v) { V.Text(s) => eat(s), V.Both(a, b) => eat(a) + eat(b), V.Num(n) => n }; }
function f(): i32 { let mut t0 = \"text t0, long enough for the heap\"; append(&mut t0, &\" +t\"); let mut v: V = V.Text(t0); let mut i = 0i32; while (i < 5i32) { i = i + 1i32; v = match (v) { V.Text(s) => V.Both(s, \"text in the loop, long enough for the heap\"), V.Both(a, b) => V.Text(b), V.Num(n) => V.Num(n) }; } return e(v); }
if (f() == 2i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    run_owned_assign_form(
        test,
        source,
        b"text in the loop, long enough for the heap\ntext in the loop, long enough for the heap\nok\n",
    );
}

#[test]
fn an_owned_enum_from_a_call_taken_apart_by_a_match_and_installed_releases_the_old_one() {
    let test =
        "an_owned_enum_from_a_call_taken_apart_by_a_match_and_installed_releases_the_old_one";
    let source = "import std::log;
import std::option::Option;
import std::string::append;
type R = { s: string; n: i32; };
enum V { Text(string), Num(i32), Both(string, string) }
type F = { v: V; t: string; n: i32; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); let mut b = \"text b, long enough for the heap\"; append(&mut b, &\" +b\"); match (n) { 1i32 => { return V.Text(a); }, 2i32 => { return V.Both(a, b); }, _ => { return V.Num(n); } }; }
function k(v: &V): i32 { return match (v) { V.Text(_) => 1i32, V.Both(_, _) => 2i32, V.Num(n) => n }; }
function e(v: V): i32 { return match (v) { V.Text(s) => eat(s), V.Both(a, b) => eat(a) + eat(b), V.Num(n) => n }; }
function f(): i32 { let mut t0 = \"text t0, long enough for the heap\"; append(&mut t0, &\" +t\"); let mut v = st(1i32); v = match (v) { V.Text(s) => V.Both(s, t0), V.Both(a, b) => V.Text(b), V.Num(n) => V.Num(n) }; return e(v); }
if (f() == 2i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    run_owned_assign_form(
        test,
        source,
        b"text a, long enough for the heap +a\ntext t0, long enough for the heap +t\nok\n",
    );
}

#[test]
fn an_exit_inside_a_new_value_releases_the_old_one_at_the_function_end() {
    let test = "an_exit_inside_a_new_value_releases_the_old_one_at_the_function_end";
    let source = "import std::log;
import std::option::Option;
import std::string::append;
type R = { s: string; n: i32; };
enum V { Text(string), Num(i32), Both(string, string) }
type F = { v: V; t: string; n: i32; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); let mut b = \"text b, long enough for the heap\"; append(&mut b, &\" +b\"); match (n) { 1i32 => { return V.Text(a); }, 2i32 => { return V.Both(a, b); }, _ => { return V.Num(n); } }; }
function k(v: &V): i32 { return match (v) { V.Text(_) => 1i32, V.Both(_, _) => 2i32, V.Num(n) => n }; }
function e(v: V): i32 { return match (v) { V.Text(s) => eat(s), V.Both(a, b) => eat(a) + eat(b), V.Num(n) => n }; }
function f(x: bool): i32 { let mut v = st(1i32); v = match (x) { true => { return e(v) + 10i32; }, false => st(2i32) }; return e(v); }
if (f(true) == 11i32 && f(false) == 2i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    run_owned_assign_form(
        test,
        source,
        b"text a, long enough for the heap +a\ntext a, long enough for the heap +a\ntext b, long enough for the heap +b\nok\n",
    );
}

#[test]
fn an_exit_keeps_the_old_value_whole_until_the_new_one_is_installed() {
    let test = "an_exit_keeps_the_old_value_whole_until_the_new_one_is_installed";
    let source = "import std::log;
import std::option::Option;
import std::string::append;
type R = { s: string; n: i32; };
enum V { Text(string), Num(i32), Both(string, string) }
type F = { v: V; t: string; n: i32; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); let mut b = \"text b, long enough for the heap\"; append(&mut b, &\" +b\"); match (n) { 1i32 => { return V.Text(a); }, 2i32 => { return V.Both(a, b); }, _ => { return V.Num(n); } }; }
function k(v: &V): i32 { return match (v) { V.Text(_) => 1i32, V.Both(_, _) => 2i32, V.Num(n) => n }; }
function e(v: V): i32 { return match (v) { V.Text(s) => eat(s), V.Both(a, b) => eat(a) + eat(b), V.Num(n) => n }; }
function f(x: bool): i32 { let mut v = st(1i32); v = match (x) { true => { return 9i32; }, false => st(2i32) }; return e(v); }
if (f(true) == 9i32 && f(false) == 2i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    run_owned_assign_form(
        test,
        source,
        b"text a, long enough for the heap +a\ntext b, long enough for the heap +b\nok\n",
    );
}

#[test]
fn a_match_on_an_owned_enum_field_through_a_reference_takes_nothing_and_releases_nothing() {
    let test =
        "a_match_on_an_owned_enum_field_through_a_reference_takes_nothing_and_releases_nothing";
    let source = "import std::log;
import std::string::append;
import std::panic;
type R = { s: string; n: i32; };
type T2 = { a: string; b: string; n: i32; };
enum V { Text(string), Num(i32), Both(string, string), Mix(i32, string, bool), None }
enum W { Rec(R), Two(T2), Inner(V), Named { s: string; k: i32; }, Zero }
type F = { v: V; t: string; n: i32; };
enum C { Red, Green }
function st(n: i32): V { let mut x = \"built at run time, long\"; append(&mut x, &\" and grown\"); match (n) { 1i32 => { return V.Text(x); }, 2i32 => { let mut y = \"second of both, long\"; append(&mut y, &\" and grown\"); return V.Both(x, y); }, 3i32 => { return V.Mix(7i32, x, true); }, 4i32 => { return V.Num(9i32); }, _ => { return V.None; } }; }
function k(v: V): i32 { return match (v) { V.Text(_) => 1i32, V.Num(n) => n, V.Both(_, _) => 2i32, V.Mix(a, _, b) => a, V.None => 0i32 }; }
function kr(v: &V): i32 { return match (v) { V.Text(_) => 1i32, V.Num(n) => n, V.Both(_, _) => 2i32, V.Mix(a, _, b) => a, V.None => 0i32 }; }
function g(r: &F): i32 { return match (r.v) { V.Num(q) => q, V.Text(_) => 1i32, _ => 2i32 }; }
function f(n: i32): i32 { let mut a = \"str a, long enough to be on the heap\"; append(&mut a, &\" and grown\"); let r = F { v: st(n), t: a, n: 1i32 }; return g(&r) + g(&r); }
if (f(1i32) == 2i32 && f(4i32) == 18i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    run_owned_assign_form(test, source, b"ok\n");
}

#[test]
fn a_nested_variant_pattern_tests_an_owned_member_of_the_carrier_before_any_take() {
    let test = "a_nested_variant_pattern_tests_an_owned_member_of_the_carrier_before_any_take";
    let source = "import std::log;
import std::string::append;
import std::panic;
type R = { s: string; n: i32; };
type T2 = { a: string; b: string; n: i32; };
enum V { Text(string), Num(i32), Both(string, string), Mix(i32, string, bool), None }
enum W { Rec(R), Two(T2), Inner(V), Named { s: string; k: i32; }, Zero }
type F = { v: V; t: string; n: i32; };
enum C { Red, Green }
function st(n: i32): V { let mut x = \"built at run time, long\"; append(&mut x, &\" and grown\"); match (n) { 1i32 => { return V.Text(x); }, 2i32 => { let mut y = \"second of both, long\"; append(&mut y, &\" and grown\"); return V.Both(x, y); }, 3i32 => { return V.Mix(7i32, x, true); }, 4i32 => { return V.Num(9i32); }, _ => { return V.None; } }; }
function k(v: V): i32 { return match (v) { V.Text(_) => 1i32, V.Num(n) => n, V.Both(_, _) => 2i32, V.Mix(a, _, b) => a, V.None => 0i32 }; }
function kr(v: &V): i32 { return match (v) { V.Text(_) => 1i32, V.Num(n) => n, V.Both(_, _) => 2i32, V.Mix(a, _, b) => a, V.None => 0i32 }; }
function f(n: i32): i32 { return match (W.Inner(st(n))) { W.Inner(V.Num(q)) => q, W.Inner(V.Mix(a, _, true)) => a, W.Inner(V.Text(_)) => 1i32, W.Inner(_) => 2i32, _ => 99i32 }; }
if (f(1i32) == 1i32 && f(2i32) == 2i32 && f(3i32) == 7i32 && f(4i32) == 9i32 && f(5i32) == 2i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    run_owned_assign_form(test, source, b"ok\n");
}

#[test]
fn an_inner_variant_test_reads_the_owned_member_through_the_carrier_before_the_take() {
    let test = "an_inner_variant_test_reads_the_owned_member_through_the_carrier_before_the_take";
    let source = "import std::log;
import std::string::append;
type R = { s: string; n: i32; };
enum I { A(string), B(i32) }
enum V { Text(string), Num(i32), Both(string, string), Mix(i32, string, bool), None }
enum W { PR(string, R), PI(string, I), Two(R, R), Named { s: string; t: string; k: i32; }, Zero }
type F = { v: V; n: i32; };
function eat(s: string): i32 { log(s); return 1i32; }
function pia(): W { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); let mut b = \"text b, long enough for the heap\"; append(&mut b, &\" +b\"); return W.PI(a, I.A(b)); }
function pib(): W { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); return W.PI(a, I.B(4i32)); }
function f(w: W): i32 { return match (w) { W.PI(s, I.A(_)) => eat(s), W.PI(s, I.B(n)) => n, _ => 0i32 }; }
if (f(pia()) == 1i32 && f(pib()) == 4i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    run_owned_assign_form(test, source, b"text a, long enough for the heap +a\nok\n");
}

#[test]
fn an_assignment_over_a_live_borrow_of_an_owned_enum_is_r0203_at_the_assignment() {
    let test = "an_assignment_over_a_live_borrow_of_an_owned_enum_is_r0203_at_the_assignment";
    let installation = Installation::stage(test);
    let source = "import std::log;
import std::option::Option;
import std::string::append;
type R = { s: string; n: i32; };
enum V { Text(string), Num(i32), Both(string, string) }
type F = { v: V; t: string; n: i32; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); let mut b = \"text b, long enough for the heap\"; append(&mut b, &\" +b\"); match (n) { 1i32 => { return V.Text(a); }, 2i32 => { return V.Both(a, b); }, _ => { return V.Num(n); } }; }
function k(v: &V): i32 { return match (v) { V.Text(_) => 1i32, V.Both(_, _) => 2i32, V.Num(n) => n }; }
function e(v: V): i32 { return match (v) { V.Text(s) => eat(s), V.Both(a, b) => eat(a) + eat(b), V.Num(n) => n }; }
function f(): i32 { let mut v = st(1i32); let r = &v; v = st(2i32); return k(r); }
if (f() == 2i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    assert_eq!(
        check_shape(&installation, &source),
        "R0203:11:55",
        "the refusal site of this form"
    );
}

#[test]
fn an_assignment_over_a_live_borrow_of_an_owned_enum_field_is_r0203_at_the_assignment() {
    let test = "an_assignment_over_a_live_borrow_of_an_owned_enum_field_is_r0203_at_the_assignment";
    let installation = Installation::stage(test);
    let source = "import std::log;
import std::option::Option;
import std::string::append;
type R = { s: string; n: i32; };
enum V { Text(string), Num(i32), Both(string, string) }
type F = { v: V; t: string; n: i32; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); let mut b = \"text b, long enough for the heap\"; append(&mut b, &\" +b\"); match (n) { 1i32 => { return V.Text(a); }, 2i32 => { return V.Both(a, b); }, _ => { return V.Num(n); } }; }
function k(v: &V): i32 { return match (v) { V.Text(_) => 1i32, V.Both(_, _) => 2i32, V.Num(n) => n }; }
function e(v: V): i32 { return match (v) { V.Text(s) => eat(s), V.Both(a, b) => eat(a) + eat(b), V.Num(n) => n }; }
function f(): i32 { let mut t0 = \"text t0, long enough for the heap\"; append(&mut t0, &\" +t\"); let mut r = F { v: st(1i32), t: t0, n: 1i32 }; let b = &r.v; r.v = st(2i32); return k(b); }
if (f() == 2i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    assert_eq!(
        check_shape(&installation, &source),
        "R0203:11:157",
        "the refusal site of this form"
    );
}

#[test]
fn an_assignment_over_a_live_borrow_of_a_whole_record_is_r0203_at_the_assignment() {
    let test = "an_assignment_over_a_live_borrow_of_a_whole_record_is_r0203_at_the_assignment";
    let installation = Installation::stage(test);
    let source = "import std::log;
import std::option::Option;
import std::string::append;
type R = { s: string; n: i32; };
enum V { Text(string), Num(i32), Both(string, string) }
type F = { v: V; t: string; n: i32; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); let mut b = \"text b, long enough for the heap\"; append(&mut b, &\" +b\"); match (n) { 1i32 => { return V.Text(a); }, 2i32 => { return V.Both(a, b); }, _ => { return V.Num(n); } }; }
function k(v: &V): i32 { return match (v) { V.Text(_) => 1i32, V.Both(_, _) => 2i32, V.Num(n) => n }; }
function e(v: V): i32 { return match (v) { V.Text(s) => eat(s), V.Both(a, b) => eat(a) + eat(b), V.Num(n) => n }; }
function f(): i32 { let mut t0 = \"text t0, long enough for the heap\"; append(&mut t0, &\" +t\"); let mut r = F { v: st(1i32), t: t0, n: 1i32 }; let b = &r; r.v = st(2i32); return b.n; }
if (f() == 1i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    assert_eq!(
        check_shape(&installation, &source),
        "R0203:11:155",
        "the refusal site of this form"
    );
}

#[test]
fn an_assignment_over_a_live_borrow_of_an_option_is_r0203_at_the_assignment() {
    let test = "an_assignment_over_a_live_borrow_of_an_option_is_r0203_at_the_assignment";
    let installation = Installation::stage(test);
    let source = "import std::log;
import std::option::Option;
import std::string::append;
type R = { s: string; n: i32; };
enum V { Text(string), Num(i32), Both(string, string) }
type F = { v: V; t: string; n: i32; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); let mut b = \"text b, long enough for the heap\"; append(&mut b, &\" +b\"); match (n) { 1i32 => { return V.Text(a); }, 2i32 => { return V.Both(a, b); }, _ => { return V.Num(n); } }; }
function k(v: &V): i32 { return match (v) { V.Text(_) => 1i32, V.Both(_, _) => 2i32, V.Num(n) => n }; }
function e(v: V): i32 { return match (v) { V.Text(s) => eat(s), V.Both(a, b) => eat(a) + eat(b), V.Num(n) => n }; }
function f(): i32 { let mut t0 = \"text t0, long enough for the heap\"; append(&mut t0, &\" +t\"); let mut o: Option<R> = Option.Some(R { s: t0, n: 2i32 }); let b = &o; o = Option.None; return match (b) { Option.Some(_) => 1i32, Option.None => 0i32 }; }
if (f() == 1i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    assert_eq!(
        check_shape(&installation, &source),
        "R0203:11:166",
        "the refusal site of this form"
    );
}

#[test]
fn an_owned_binder_of_a_field_match_through_a_reference_stays_r0605() {
    let test = "an_owned_binder_of_a_field_match_through_a_reference_stays_r0605";
    let installation = Installation::stage(test);
    let source = "import std::log;
import std::option::Option;
import std::string::append;
type R = { s: string; n: i32; };
enum I { A(string), B(i32), Z }
enum V { Text(string), Num(i32), Mix(i32, string, bool) }
enum W { Inner(V), PI(string, I), Named { s: string; i: I; k: i32; }, Zero }
type F = { v: V; t: string; n: i32; };
type G = { f: F; n: i32; };
type O = { o: Option<R>; n: i32; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); match (n) { 1i32 => { return V.Text(a); }, 2i32 => { return V.Mix(7i32, a, true); }, 3i32 => { return V.Mix(8i32, a, false); }, _ => { return V.Num(n); } }; }
function wi(n: i32): W { return W.Inner(st(n)); }
function wp(n: i32): W { let mut a = \"text p, long enough for the heap\"; append(&mut a, &\" +p\"); let mut b = \"text q, long enough for the heap\"; append(&mut b, &\" +q\"); match (n) { 1i32 => { return W.PI(a, I.A(b)); }, 2i32 => { return W.PI(a, I.B(4i32)); }, 3i32 => { return W.PI(a, I.Z); }, 4i32 => { return W.Named { s: a, i: I.A(b), k: 2i32 }; }, _ => { return W.Zero; } }; }
function mf(n: i32): F { let mut t = \"text t, long enough for the heap\"; append(&mut t, &\" +t\"); return F { v: st(n), t: t, n: n }; }
function f(r: &F): i32 { return match (r.v) { V.Text(s) => 1i32, _ => 2i32 }; }
function g(n: i32): i32 { let r = mf(n); return f(&r) * 100i32 + f(&r); }
if (g(1i32) == 101i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    assert_eq!(
        check_shape(&installation, &source),
        "R0605:16:33",
        "the refusal site of this form"
    );
}

#[test]
fn a_whole_value_binder_of_a_field_match_through_a_reference_stays_r0605() {
    let test = "a_whole_value_binder_of_a_field_match_through_a_reference_stays_r0605";
    let installation = Installation::stage(test);
    let source = "import std::log;
import std::option::Option;
import std::string::append;
type R = { s: string; n: i32; };
enum I { A(string), B(i32), Z }
enum V { Text(string), Num(i32), Mix(i32, string, bool) }
enum W { Inner(V), PI(string, I), Named { s: string; i: I; k: i32; }, Zero }
type F = { v: V; t: string; n: i32; };
type G = { f: F; n: i32; };
type O = { o: Option<R>; n: i32; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); match (n) { 1i32 => { return V.Text(a); }, 2i32 => { return V.Mix(7i32, a, true); }, 3i32 => { return V.Mix(8i32, a, false); }, _ => { return V.Num(n); } }; }
function wi(n: i32): W { return W.Inner(st(n)); }
function wp(n: i32): W { let mut a = \"text p, long enough for the heap\"; append(&mut a, &\" +p\"); let mut b = \"text q, long enough for the heap\"; append(&mut b, &\" +q\"); match (n) { 1i32 => { return W.PI(a, I.A(b)); }, 2i32 => { return W.PI(a, I.B(4i32)); }, 3i32 => { return W.PI(a, I.Z); }, 4i32 => { return W.Named { s: a, i: I.A(b), k: 2i32 }; }, _ => { return W.Zero; } }; }
function mf(n: i32): F { let mut t = \"text t, long enough for the heap\"; append(&mut t, &\" +t\"); return F { v: st(n), t: t, n: n }; }
function f(r: &F): i32 { return match (r.v) { w => 1i32 }; }
function g(n: i32): i32 { let r = mf(n); return f(&r) * 100i32 + f(&r); }
if (g(1i32) == 101i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    assert_eq!(
        check_shape(&installation, &source),
        "R0605:16:33",
        "the refusal site of this form"
    );
}

#[test]
fn a_write_to_a_borrowed_field_inside_a_match_arm_is_r0203() {
    let test = "a_write_to_a_borrowed_field_inside_a_match_arm_is_r0203";
    let installation = Installation::stage(test);
    let source = "import std::log;
import std::option::Option;
import std::string::append;
type R = { s: string; n: i32; };
enum I { A(string), B(i32), Z }
enum V { Text(string), Num(i32), Mix(i32, string, bool) }
enum W { Inner(V), PI(string, I), Named { s: string; i: I; k: i32; }, Zero }
type F = { v: V; t: string; n: i32; };
type G = { f: F; n: i32; };
type O = { o: Option<R>; n: i32; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut a = \"text a, long enough for the heap\"; append(&mut a, &\" +a\"); match (n) { 1i32 => { return V.Text(a); }, 2i32 => { return V.Mix(7i32, a, true); }, 3i32 => { return V.Mix(8i32, a, false); }, _ => { return V.Num(n); } }; }
function wi(n: i32): W { return W.Inner(st(n)); }
function wp(n: i32): W { let mut a = \"text p, long enough for the heap\"; append(&mut a, &\" +p\"); let mut b = \"text q, long enough for the heap\"; append(&mut b, &\" +q\"); match (n) { 1i32 => { return W.PI(a, I.A(b)); }, 2i32 => { return W.PI(a, I.B(4i32)); }, 3i32 => { return W.PI(a, I.Z); }, 4i32 => { return W.Named { s: a, i: I.A(b), k: 2i32 }; }, _ => { return W.Zero; } }; }
function mf(n: i32): F { let mut t = \"text t, long enough for the heap\"; append(&mut t, &\" +t\"); return F { v: st(n), t: t, n: n }; }
function f(): i32 { let mut r = mf(1i32); let b = &r; let a = match (b.v) { V.Text(_) => k(r), _ => 2i32 }; return a + b.n; }
function k(r: F): i32 { return r.n; }
if (f() == 2i32) { log(\"ok\"); } else { log(\"WRONG\"); }
";
    assert_eq!(
        check_shape(&installation, &source),
        "R0203:16:92",
        "the refusal site of this form"
    );
}

#[test]
fn repeat_row_of_eight_owned_values_in_sequence_built_matched_and_released() {
    let test = "repeat_row_of_eight_owned_values_in_sequence_built_matched_and_released";
    let source = "import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
function st(n: i32): V { let mut x = \"eight row string number \"; append(&mut x, &\"grown at run time\"); match (n) { 1i32 => { return V.Text(x); }, _ => { let mut y = \"eight row second part\"; append(&mut y, &\" also grown\"); return V.Text(y); } }; }
function f(): void { let v1 = st(1i32); match (v1) { V.Text(s) => { log(s); }, V.Num(_) => {} }; let v2 = st(2i32); match (v2) { V.Text(s) => { log(s); }, V.Num(_) => {} }; let v3 = st(3i32); match (v3) { V.Text(s) => { log(s); }, V.Num(_) => {} }; let v4 = st(4i32); match (v4) { V.Text(s) => { log(s); }, V.Num(_) => {} }; let v5 = st(5i32); match (v5) { V.Text(s) => { log(s); }, V.Num(_) => {} }; let v6 = st(6i32); match (v6) { V.Text(s) => { log(s); }, V.Num(_) => {} }; let v7 = st(7i32); match (v7) { V.Text(s) => { log(s); }, V.Num(_) => {} }; let v8 = st(8i32); match (v8) { V.Text(s) => { log(s); }, V.Num(_) => {} }; }
f();
";
    run_owned_assign_form(
        test,
        source,
        b"eight row string number grown at run time\neight row second part also grown\neight row second part also grown\neight row second part also grown\neight row second part also grown\neight row second part also grown\neight row second part also grown\neight row second part also grown\n",
    );
}

#[test]
fn repeat_row_of_eight_owned_values_in_a_loop_built_matched_and_released() {
    let test = "repeat_row_of_eight_owned_values_in_a_loop_built_matched_and_released";
    let source = "import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
function st(n: i32): V { let mut x = \"eight row string number \"; append(&mut x, &\"grown at run time\"); match (n) { 1i32 => { return V.Text(x); }, _ => { let mut y = \"eight row second part\"; append(&mut y, &\" also grown\"); return V.Text(y); } }; }
function f(): void { let mut i = 0i32; while (i < 8i32) { i = i + 1i32; let v = st(i); match (v) { V.Text(s) => { log(s); }, V.Num(_) => {} }; } }
f();
";
    run_owned_assign_form(
        test,
        source,
        b"eight row string number grown at run time\neight row second part also grown\neight row second part also grown\neight row second part also grown\neight row second part also grown\neight row second part also grown\neight row second part also grown\neight row second part also grown\n",
    );
}

#[test]
fn an_owned_enum_in_a_record_in_an_enum_variant_is_matched_and_released() {
    let test = "an_owned_enum_in_a_record_in_an_enum_variant_is_matched_and_released";
    let source = "import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
type R = { v: V; n: i32 };
enum W { Rec(R), Zero }
function f(): void { let mut x = \"pair enum in rec alpha\"; append(&mut x, &\" and grown\"); let w = W.Rec(R { v: V.Text(x), n: 1i32 }); match (w) { W.Rec(r) => { match (r.v) { V.Text(s) => { log(s); }, V.Num(_) => {} }; }, W.Zero => {} }; }
f();
";
    run_owned_assign_form(test, source, b"pair enum in rec alpha and grown\n");
}

#[test]
fn a_match_taking_an_owned_payload_in_an_argument_position_runs_with_zero_live_allocations() {
    let test =
        "a_match_taking_an_owned_payload_in_an_argument_position_runs_with_zero_live_allocations";
    let source = "import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
function eat(s: string): i32 { log(s); return 1i32; }
function id(n: i32): i32 { return n; }
function f(): void { let mut x = \"pair match in argument beta\"; append(&mut x, &\" and grown\"); let v = V.Text(x); let r = id(match (v) { V.Text(s) => eat(s), V.Num(n) => n }); if (r == 1i32) { log(\"ok\"); } }
f();
";
    run_owned_assign_form(test, source, b"pair match in argument beta and grown\nok\n");
}

#[test]
fn an_owned_enum_built_and_matched_in_a_loop_body_runs_with_zero_live_allocations() {
    let test = "an_owned_enum_built_and_matched_in_a_loop_body_runs_with_zero_live_allocations";
    let source = "import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
function f(): void { let mut i = 0i32; while (i < 2i32) { i = i + 1i32; let mut x = \"pair match in loop delta\"; append(&mut x, &\" and grown\"); let v = V.Text(x); match (v) { V.Text(s) => { log(s); }, V.Num(_) => {} }; } }
f();
";
    run_owned_assign_form(
        test,
        source,
        b"pair match in loop delta and grown\npair match in loop delta and grown\n",
    );
}

#[test]
fn a_guarded_arm_of_an_owned_enum_match_runs_with_zero_live_allocations() {
    let test = "a_guarded_arm_of_an_owned_enum_match_runs_with_zero_live_allocations";
    let source = "import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
function f(k: i32): void { let mut x = \"pair match in guard epsilon\"; append(&mut x, &\" and grown\"); let v = V.Text(x); match (v) { V.Text(s) if (k == 1i32) => { log(s); }, V.Text(_) => { log(\"plain arm\"); }, V.Num(_) => {} }; }
f(2i32);
";
    run_owned_assign_form(test, source, b"plain arm\n");
}

#[test]
fn a_self_call_recursion_over_an_owned_enum_keeps_the_tail_call_guarantee() {
    let test = "a_self_call_recursion_over_an_owned_enum_keeps_the_tail_call_guarantee";
    let source = "import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
function k(v: V): i32 { return match (v) { V.Text(_) => 1i32, V.Num(n) => n }; }
function f(v: V, n: i32): i32 { if (n == 0i32) { return k(v); } return f(v, n - 1i32); }
function g(n: i32): void { let mut x = \"pair tail call zeta\"; append(&mut x, &\" and grown\"); let v = V.Text(x); if (f(v, 100000i32) == 1i32) { log(\"tail ok\"); } }
g(1i32);
";
    run_owned_assign_form(test, source, b"tail ok\n");
}

#[test]
fn a_record_pattern_beside_an_owned_binder_match_runs_with_zero_live_allocations() {
    let test = "a_record_pattern_beside_an_owned_binder_match_runs_with_zero_live_allocations";
    let source = "import std::log;
import std::string::append;
type R = { s: string; n: i32 };
enum W { Rec(R), Own(string) }
function f(): void { let mut a = \"pair rec pattern alpha\"; append(&mut a, &\" and grown\"); let mut b = \"pair owned binder beta\"; append(&mut b, &\" and grown\"); match (W.Rec(R { s: a, n: 1i32 })) { W.Rec(R { s: _, n: _ }) => { log(\"rec tested\"); }, W.Own(x) => { log(x); } }; match (W.Own(b)) { W.Rec(R { s: _, n: _ }) => { log(\"rec tested\"); }, W.Own(x) => { log(x); } }; }
f();
";
    run_owned_assign_form(
        test,
        source,
        b"rec tested\npair owned binder beta and grown\n",
    );
}

#[test]
fn an_option_of_an_owning_record_in_a_field_is_matched_and_released() {
    let test = "an_option_of_an_owning_record_in_a_field_is_matched_and_released";
    let source = "import std::log;
import std::option::Option;
import std::string::append;
type R = { s: string; n: i32 };
type F = { o: Option<R>; n: i32 };
function f(): void { let mut a = \"pair option in field gamma\"; append(&mut a, &\" and grown\"); let f1 = F { o: Option.Some(R { s: a, n: 2i32 }), n: 3i32 }; match (f1.o) { Option.Some(r) => { log(r.s); }, Option.None => {} }; }
f();
";
    run_owned_assign_form(test, source, b"pair option in field gamma and grown\n");
}

#[test]
fn a_nested_record_rebuild_reading_its_own_inner_record_stays_r0605() {
    let test = "a_nested_record_rebuild_reading_its_own_inner_record_stays_r0605";
    let installation = Installation::stage(test);
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function f(n: N): N { return N { ...n, r: n.r }; }
let n = N { r: R { s: "self string, long enough", n: 1i32 }, t: "kept string, long enough" };
let q = f(n);
log(q.r.s);
"#;
    assert_eq!(check_shape(&installation, source), "R0605:5:43");
}

#[test]
fn an_owned_enum_field_base_rebuild_reading_its_own_enum_stays_r0605() {
    let test = "an_owned_enum_field_base_rebuild_reading_its_own_enum_stays_r0605";
    let installation = Installation::stage(test);
    let source = r#"import std::log;
enum V { Text(string), None }
type R = { v: V; n: i32; };
function f(): i32 { let v = V.Text("self enum text long enough"); let r = R { v: v, n: 4i32 }; let q = R { ...r, v: r.v }; return q.n; }
if (f() == 4i32) { log("ok"); } else { log("WRONG"); }
"#;
    assert_eq!(check_shape(&installation, source), "R0605:4:104");
}

#[test]
fn an_option_field_base_rebuild_reading_its_own_option_stays_r0605() {
    let test = "an_option_field_base_rebuild_reading_its_own_option_stays_r0605";
    let installation = Installation::stage(test);
    let source = r#"import std::log;
import std::option::Option;
type R = { s: string; n: i32; };
type H = { o: Option<R>; n: i32; };
function f(): i32 { let o = Option.Some(R { s: "self option text long enough", n: 4i32 }); let h = H { o: o, n: 2i32 }; let q = H { ...h, o: h.o }; return q.n; }
if (f() == 2i32) { log("ok"); } else { log("WRONG"); }
"#;
    assert_eq!(check_shape(&installation, source), "R0605:5:129");
}

#[test]
fn a_custom_disposer_field_base_rebuild_stays_refused() {
    let test = "a_custom_disposer_field_base_rebuild_stays_refused";
    let installation = Installation::stage(test);
    let source = r#"import std::log;
type R = { s: string; n: i32; };
type N = { r: R; t: i32; };
implement dispose(value: R): void {}
function f(): i32 { let n = N { r: R { s: "disposer text long enough", n: 4i32 }, t: 2i32 }; let q = R { ...n.r, n: 7i32 }; return q.n; }
if (f() == 7i32) { log("ok"); } else { log("WRONG"); }
"#;
    assert_eq!(check_shape(&installation, source), "R0605:5:25");
}

#[test]
fn a_nested_record_rebuild_moves_an_owned_field_base_and_keeps_its_sibling() {
    let test = "a_nested_record_rebuild_moves_an_owned_field_base_and_keeps_its_sibling";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function show(s: string): i32 { log(&s); return 1i32; }
function mn(k: i32): N { let mut x = "x string, long enough"; append(&mut x, &" and grown"); let mut y = "y string, long enough"; append(&mut y, &" and grown"); return N { r: R { s: x, n: k }, t: y }; }
function f(): i32 { let n = mn(4i32); let q = R { ...n.r, n: 7i32 }; return show(q.s) + show(n.t) + q.n; }
if (f() == 9i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(
        test,
        source,
        b"x string, long enough and grown\ny string, long enough and grown\nok\n",
    );
}

#[test]
fn a_nested_record_rebuild_moving_its_field_base_makes_a_whole_use_r0200() {
    let test = "a_nested_record_rebuild_moving_its_field_base_makes_a_whole_use_r0200";
    let installation = Installation::stage(test);
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function mn(k: i32): N { let mut x = "x string, long enough"; append(&mut x, &" and grown"); let mut y = "y string, long enough"; append(&mut y, &" and grown"); return N { r: R { s: x, n: k }, t: y }; }
function f(): i32 { let n = mn(4i32); let q = R { ...n.r, n: 7i32 }; return q.n + n.r.n; }
if (f() == 14i32) { log("ok"); } else { log("WRONG"); }
"#;
    assert_eq!(check_shape(&installation, source), "R0200:6:83");
}

#[test]
fn a_nested_record_rebuild_can_read_another_records_inner_record() {
    let test = "a_nested_record_rebuild_can_read_another_records_inner_record";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function show(s: string): i32 { log(&s); return 1i32; }
function f(): i32 {
    let mut x = "other replacement, long enough"; append(&mut x, &" and grown");
    let mut y = "other kept, long enough"; append(&mut y, &" and grown");
    let mut z = "other sibling, long enough"; append(&mut z, &" and grown");
    let n = N { r: R { s: "old replacement, long enough", n: 1i32 }, t: y };
    let other = N { r: R { s: x, n: 2i32 }, t: z };
    let q = N { ...n, r: other.r };
    return show(q.r.s) + show(q.t) + show(other.t) + q.r.n;
}
if (f() == 5i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(
        test,
        source,
        b"other replacement, long enough and grown\nother kept, long enough and grown\nother sibling, long enough and grown\nok\n",
    );
}

#[test]
fn a_shared_borrow_of_a_nested_owned_record_runs_and_allows_later_use() {
    let test = "a_shared_borrow_of_a_nested_owned_record_runs_and_allows_later_use";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function g(n: &N): i32 { return n.r.n; }
function show(s: string): i32 { log(&s); return 1i32; }
function f(): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); let mut y = "second string, long enough"; append(&mut y, &" and grown"); let n = N { r: R { s: x, n: 4i32 }, t: y }; let k = g(&n); return show(n.r.s) + show(n.t) + k; }
if (f() == 6i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(
        test,
        source,
        b"first string, long enough and grown\nsecond string, long enough and grown\nok\n",
    );
}

#[test]
fn a_sibling_field_assignment_in_a_nested_record_releases_the_old_string() {
    let test = "a_sibling_field_assignment_in_a_nested_record_releases_the_old_string";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function show(s: string): i32 { log(&s); return 1i32; }
function f(): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); let mut y = "second string, long enough"; append(&mut y, &" and grown"); let mut z = "third string, long enough"; append(&mut z, &" and grown"); let mut n = N { r: R { s: x, n: 4i32 }, t: y }; n.t = z; return show(n.r.s) + show(n.t); }
if (f() == 2i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(
        test,
        source,
        b"first string, long enough and grown\nthird string, long enough and grown\nok\n",
    );
}

#[test]
fn a_sibling_field_assignment_in_a_nested_record_loop_releases_each_old_string() {
    let test = "a_sibling_field_assignment_in_a_nested_record_loop_releases_each_old_string";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function gn(n: N): i32 { return n.r.n; }
function mn(k: i32): N { let mut x = "x string, long enough"; append(&mut x, &" and grown"); let mut y = "y string, long enough"; append(&mut y, &" and grown"); return N { r: R { s: x, n: k }, t: y }; }
function f(): i32 { let mut n = mn(0i32); let mut i = 0i32; while (i < 4i32) { i = i + 1i32; let mut z = "z string, long enough"; append(&mut z, &" and grown"); n.t = z; } return gn(n); }
if (f() == 0i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(test, source, b"ok\n");
}

#[test]
fn a_sibling_field_assignment_after_a_partial_move_keeps_the_other_member() {
    let test = "a_sibling_field_assignment_after_a_partial_move_keeps_the_other_member";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function show(s: string): i32 { log(&s); return 1i32; }
function f(): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); let mut y = "second string, long enough"; append(&mut y, &" and grown"); let mut z = "third string, long enough"; append(&mut z, &" and grown"); let mut n = N { r: R { s: x, n: 4i32 }, t: y }; let s = n.r.s; n.t = z; return show(s) + show(n.t); }
if (f() == 2i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(
        test,
        source,
        b"first string, long enough and grown\nthird string, long enough and grown\nok\n",
    );
}

#[test]
fn a_sibling_field_assignment_after_an_exit_runs_on_both_paths() {
    let test = "a_sibling_field_assignment_after_an_exit_runs_on_both_paths";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function mn(k: i32): N { let mut x = "x string, long enough"; append(&mut x, &" and grown"); let mut y = "y string, long enough"; append(&mut y, &" and grown"); return N { r: R { s: x, n: k }, t: y }; }
function f(flag: bool): i32 { let mut n = mn(0i32); let mut z = "z string, long enough"; append(&mut z, &" and grown"); if (flag) { n.t = z; return 1i32; } return 0i32; }
if (f(true) == 1i32 && f(false) == 0i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(test, source, b"ok\n");
}

#[test]
fn a_nested_record_borrow_can_end_before_a_sibling_field_assignment() {
    let test = "a_nested_record_borrow_can_end_before_a_sibling_field_assignment";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function g(n: &N): i32 { return n.r.n; }
function show(s: string): i32 { log(&s); return 1i32; }
function f(): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); let mut y = "second string, long enough"; append(&mut y, &" and grown"); let mut z = "third string, long enough"; append(&mut z, &" and grown"); let mut n = N { r: R { s: x, n: 4i32 }, t: y }; let b = &n; let k = g(b); n.t = z; return show(n.r.s) + show(n.t) + k; }
if (f() == 6i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(
        test,
        source,
        b"first string, long enough and grown\nthird string, long enough and grown\nok\n",
    );
}

#[test]
fn a_live_nested_record_borrow_conflicts_with_whole_assignment() {
    let test = "a_live_nested_record_borrow_conflicts_with_whole_assignment";
    let installation = Installation::stage(test);
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function g(n: &N): i32 { return n.r.n; }
function f(): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); let mut y = "second string, long enough"; append(&mut y, &" and grown"); let mut n = N { r: R { s: x, n: 4i32 }, t: y }; let b = &n; n = N { r: R { s: "replacement", n: 5i32 }, t: "other" }; return g(b) + n.r.n; }
if (f() == 9i32) { log("ok"); } else { log("WRONG"); }
"#;
    assert_eq!(check_shape(&installation, source), "R0203:6:226");
}

#[test]
fn a_live_nested_record_borrow_conflicts_with_inner_record_assignment() {
    let test = "a_live_nested_record_borrow_conflicts_with_inner_record_assignment";
    let installation = Installation::stage(test);
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function g(n: &N): i32 { return n.r.n; }
function f(): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); let mut y = "second string, long enough"; append(&mut y, &" and grown"); let mut n = N { r: R { s: x, n: 4i32 }, t: y }; let b = &n; n.r = R { s: "replacement", n: 5i32 }; return g(b) + n.r.n; }
if (f() == 9i32) { log("ok"); } else { log("WRONG"); }
"#;
    assert_eq!(check_shape(&installation, source), "R0203:6:226");
}

#[test]
fn a_live_nested_record_borrow_conflicts_with_sibling_field_assignment() {
    let test = "a_live_nested_record_borrow_conflicts_with_sibling_field_assignment";
    let installation = Installation::stage(test);
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function g(n: &N): i32 { return n.r.n; }
function f(): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); let mut y = "second string, long enough"; append(&mut y, &" and grown"); let mut n = N { r: R { s: x, n: 4i32 }, t: y }; let b = &n; n.t = "replacement"; return g(b) + n.r.n; }
if (f() == 4i32) { log("ok"); } else { log("WRONG"); }
"#;
    assert_eq!(check_shape(&installation, source), "R0203:6:226");
}

#[test]
fn a_live_nested_record_borrow_conflicts_with_moving_its_leaf() {
    let test = "a_live_nested_record_borrow_conflicts_with_moving_its_leaf";
    let installation = Installation::stage(test);
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function g(n: &N): i32 { return n.r.n; }
function consume(s: string): i32 { log(&s); return 1i32; }
function f(): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); let mut y = "second string, long enough"; append(&mut y, &" and grown"); let n = N { r: R { s: x, n: 4i32 }, t: y }; let b = &n; let s = n.r.s; return g(b) + consume(s); }
if (f() == 4i32) { log("ok"); } else { log("WRONG"); }
"#;
    assert_eq!(check_shape(&installation, source), "R0203:7:230");
}

#[test]
fn borrowing_a_nested_record_after_moving_its_leaf_stays_r0200() {
    let test = "borrowing_a_nested_record_after_moving_its_leaf_stays_r0200";
    let installation = Installation::stage(test);
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function g(n: &N): i32 { return n.r.n; }
function consume(s: string): i32 { log(&s); return 1i32; }
function f(): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); let mut y = "second string, long enough"; append(&mut y, &" and grown"); let n = N { r: R { s: x, n: 4i32 }, t: y }; let k = consume(n.r.s); let b = &n; return g(b) + k; }
if (f() == 5i32) { log("ok"); } else { log("WRONG"); }
"#;
    assert_eq!(check_shape(&installation, source), "R0200:7:242");
}

#[test]
fn exclusive_and_projected_borrows_of_a_nested_record_stay_refused() {
    let test = "exclusive_and_projected_borrows_of_a_nested_record_stay_refused";
    let installation = Installation::stage(test);
    let exclusive = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function h(n: &mut N): i32 { return n.r.n; }
function f(): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); let mut y = "second string, long enough"; append(&mut y, &" and grown"); let mut n = N { r: R { s: x, n: 4i32 }, t: y }; let b = &mut n; return h(b); }
if (f() == 4i32) { log("ok"); } else { log("WRONG"); }
"#;
    assert_eq!(check_shape(&installation, exclusive), "R0605:6:239");
    let projected = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function h(r: &R): i32 { return r.n; }
function f(): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); let mut y = "second string, long enough"; append(&mut y, &" and grown"); let n = N { r: R { s: x, n: 4i32 }, t: y }; let b = &n.r; return h(b); }
if (f() == 4i32) { log("ok"); } else { log("WRONG"); }
"#;
    assert_eq!(check_shape(&installation, projected), "R0605:6:219");
}

#[test]
fn assignment_to_a_sibling_after_moving_the_whole_nested_record_stays_r0605() {
    let test = "assignment_to_a_sibling_after_moving_the_whole_nested_record_stays_r0605";
    let installation = Installation::stage(test);
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function take(n: N): i32 { return n.r.n; }
function f(): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); let mut y = "second string, long enough"; append(&mut y, &" and grown"); let mut z = "third string, long enough"; append(&mut z, &" and grown"); let mut n = N { r: R { s: x, n: 4i32 }, t: y }; let k = take(n); n.t = z; return k; }
if (f() == 4i32) { log("ok"); } else { log("WRONG"); }
"#;
    assert_eq!(check_shape(&installation, source), "R0605:6:303");
}

#[test]
fn assigning_an_inner_record_after_moving_its_leaf_releases_nothing_twice() {
    let test = "assigning_an_inner_record_after_moving_its_leaf_releases_nothing_twice";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function show(s: string): i32 { log(&s); return 1i32; }
function f(): i32 {
    let mut x = "first string, long enough"; append(&mut x, &" and grown");
    let mut y = "second string, long enough"; append(&mut y, &" and grown");
    let mut z = "third string, long enough"; append(&mut z, &" and grown");
    let mut n = N { r: R { s: x, n: 4i32 }, t: y };
    let s = n.r.s;
    n.r = R { s: z, n: 5i32 };
    return show(s) + show(n.r.s) + show(n.t) + n.r.n;
}
if (f() == 8i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(
        test,
        source,
        b"first string, long enough and grown\nthird string, long enough and grown\nsecond string, long enough and grown\nok\n",
    );
}

#[test]
fn assigning_a_nested_record_on_one_path_and_partly_moving_it_on_the_other_joins() {
    let test = "assigning_a_nested_record_on_one_path_and_partly_moving_it_on_the_other_joins";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function show(s: string): i32 { log(&s); return 1i32; }
function mn(k: i32): N {
    let mut x = "x string, long enough"; append(&mut x, &" and grown");
    let mut y = "y string, long enough"; append(&mut y, &" and grown");
    return N { r: R { s: x, n: k }, t: y };
}
function f(b: bool): i32 {
    let mut n = mn(4i32);
    if (b) { n = mn(7i32); } else { let k = show(n.r.s); }
    return 1i32;
}
if (f(true) == 1i32 && f(false) == 1i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(test, source, b"x string, long enough and grown\nok\n");
}

#[test]
fn an_exit_inside_a_new_inner_record_keeps_old_members_readable() {
    let test = "an_exit_inside_a_new_inner_record_keeps_old_members_readable";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
enum C { Red, Green }
function show(s: string): i32 { log(&s); return 1i32; }
function f(c: C): i32 {
    let mut x = "old inner, long enough"; append(&mut x, &" and grown");
    let mut y = "old sibling, long enough"; append(&mut y, &" and grown");
    let mut z = "new inner, long enough"; append(&mut z, &" and grown");
    let mut n = N { r: R { s: x, n: 4i32 }, t: y };
    n.r = R { s: z, n: match (c) { C.Red => { return show(n.r.s) + show(n.t) + 9i32; }, C.Green => 3i32 } };
    return show(n.r.s) + show(n.t) + n.r.n;
}
if (f(C.Red) == 11i32 && f(C.Green) == 5i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(
        test,
        source,
        b"old inner, long enough and grown\nold sibling, long enough and grown\nnew inner, long enough and grown\nold sibling, long enough and grown\nok\n",
    );
}

#[test]
fn an_exit_inside_a_new_inner_record_releases_the_old_members_once() {
    let test = "an_exit_inside_a_new_inner_record_releases_the_old_members_once";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
enum C { Red, Green }
function show(s: string): i32 { log(&s); return 1i32; }
function f(c: C): i32 {
    let mut x = "old inner, long enough"; append(&mut x, &" and grown");
    let mut y = "old sibling, long enough"; append(&mut y, &" and grown");
    let mut z = "new inner, long enough"; append(&mut z, &" and grown");
    let mut n = N { r: R { s: x, n: 4i32 }, t: y };
    n.r = R { s: z, n: match (c) { C.Red => { return 9i32; }, C.Green => 3i32 } };
    return show(n.r.s) + show(n.t) + n.r.n;
}
if (f(C.Red) == 9i32 && f(C.Green) == 5i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(
        test,
        source,
        b"new inner, long enough and grown\nold sibling, long enough and grown\nok\n",
    );
}

#[test]
fn an_owned_enum_inside_an_inner_record_is_built_and_released() {
    let test = "an_owned_enum_inside_an_inner_record_is_built_and_released";
    let source = r#"import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
type F = { v: V; t: string; n: i32; };
type G = { f: F; u: string; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut d = "text v, long enough for the heap"; append(&mut d, &" +v"); match (n) { 1i32 => { return V.Text(d); }, _ => { return V.Num(n); } }; }
function mf(n: i32): F { let mut t = "text f, long enough for the heap"; append(&mut t, &" +f"); return F { v: st(n), t: t, n: n }; }
function mg(n: i32): G { let mut u = "text g, long enough for the heap"; append(&mut u, &" +g"); return G { f: mf(n), u: u }; }
function f(): i32 { let d = mg(1i32); return eat(d.u) + d.f.n; }
if (f() == 2i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(test, source, b"text g, long enough for the heap +g\nok\n");
}

#[test]
fn an_owned_enum_inside_an_inner_record_is_matched_and_released() {
    let test = "an_owned_enum_inside_an_inner_record_is_matched_and_released";
    let source = r#"import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
type F = { v: V; t: string; n: i32; };
type G = { f: F; u: string; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut d = "text v, long enough for the heap"; append(&mut d, &" +v"); match (n) { 1i32 => { return V.Text(d); }, _ => { return V.Num(n); } }; }
function mf(n: i32): F { let mut t = "text f, long enough for the heap"; append(&mut t, &" +f"); return F { v: st(n), t: t, n: n }; }
function mg(n: i32): G { let mut u = "text g, long enough for the heap"; append(&mut u, &" +g"); return G { f: mf(n), u: u }; }
function f(): i32 { let d = mg(1i32); return match (d.f.v) { V.Text(s) => eat(s), V.Num(n) => n }; }
if (f() == 1i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(test, source, b"text v, long enough for the heap +v\nok\n");
}

#[test]
fn an_owned_enum_inside_an_inner_record_can_be_assigned_and_released() {
    let test = "an_owned_enum_inside_an_inner_record_can_be_assigned_and_released";
    let source = r#"import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
type F = { v: V; t: string; n: i32; };
type G = { f: F; u: string; };
function eat(s: string): i32 { log(s); return 1i32; }
function st(n: i32): V { let mut d = "text v, long enough for the heap"; append(&mut d, &" +v"); match (n) { 1i32 => { return V.Text(d); }, _ => { return V.Num(n); } }; }
function mf(n: i32): F { let mut t = "text f, long enough for the heap"; append(&mut t, &" +f"); return F { v: st(n), t: t, n: n }; }
function mg(n: i32): G { let mut u = "text g, long enough for the heap"; append(&mut u, &" +g"); return G { f: mf(n), u: u }; }
function f(): i32 { let mut d = mg(1i32); d.f.v = st(5i32); return match (d.f.v) { V.Text(s) => eat(s), V.Num(n) => n }; }
if (f() == 5i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(test, source, b"ok\n");
}

#[test]
fn an_owned_enum_inside_an_inner_record_is_matched_through_a_reference() {
    let test = "an_owned_enum_inside_an_inner_record_is_matched_through_a_reference";
    let source = r#"import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
type F = { v: V; t: string; n: i32; };
type G = { f: F; n: i32; };
function st(n: i32): V { let mut d = "text v, long enough for the heap"; append(&mut d, &" +v"); match (n) { 1i32 => { return V.Text(d); }, _ => { return V.Num(n); } }; }
function mf(n: i32): F { let mut t = "text f, long enough for the heap"; append(&mut t, &" +f"); return F { v: st(n), t: t, n: n }; }
function h(g: &G): i32 { return match (g.f.v) { V.Text(_) => 1i32, V.Num(n) => n }; }
function f(): i32 { let d = G { f: mf(1i32), n: 2i32 }; return h(&d) + d.n; }
if (f() == 3i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(test, source, b"ok\n");
}

#[test]
fn a_match_inside_a_call_in_a_condition_runs_for_both_answers() {
    let test = "a_match_inside_a_call_in_a_condition_runs_for_both_answers";
    let source = r#"import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
function eat(s: string): i32 { log(s); return 1i32; }
function id(n: i32): i32 { return n; }
function f(k: i32): void {
    let mut x = "condition owned text, long enough for the heap";
    append(&mut x, &" and grown");
    let v = V.Text(x);
    if (id(match (v) { V.Text(s) => eat(s), V.Num(n) => n }) == k) {
        log("condition answer");
    } else {
        log("other answer");
    }
}
f(1i32);
f(0i32);
"#;
    run_owned_assign_form(
        test,
        source,
        b"condition owned text, long enough for the heap and grown\ncondition answer\ncondition owned text, long enough for the heap and grown\nother answer\n",
    );
}

#[test]
fn a_call_returning_a_reference_beside_an_owned_temporary_argument_stays_r0605() {
    let test = "a_call_returning_a_reference_beside_an_owned_temporary_argument_stays_r0605";
    let installation = Installation::stage(test);
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; n: i32; };
type S = { a: i32; n: i32; };
type M = { s: S; n: i32; };
enum V { Text(string), Num(i32) }
function mk(): R { let mut x = "text r, long enough for the heap"; append(&mut x, &" +r"); return R { s: x, n: 4i32 }; }
function mn(): N { return N { r: mk(), n: 1i32 }; }
function gr(r: &R): i32 { return r.n; }
function pk(r: &R, b: &bool): &bool { return b; }
function f(): i32 { let b = true; let p = pk(&mk(), &b); if (*p) { return 4i32; } return 0i32; }
if (f() == 4i32) { log("ok"); } else { log("WRONG"); }
"#;
    assert_eq!(check_shape(&installation, source), "R0605:12:47");
}

#[test]
fn a_literal_write_to_a_string_two_levels_down_stays_r0605() {
    let test = "a_literal_write_to_a_string_two_levels_down_stays_r0605";
    let installation = Installation::stage(test);
    let literal = r#"import std::log;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function f(): i32 {
    let mut n = N { r: R { s: "inner literal, long enough for the heap", n: 4i32 }, t: "outer text" };
    n.r.s = "replacement literal";
    return n.r.n;
}
if (f() == 4i32) { log("ok"); } else { log("WRONG"); }
"#;
    assert_eq!(check_shape(&installation, literal), "R0605:6:13");
    let named = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function f(): i32 {
    let mut old = "inner named, long enough for the heap";
    append(&mut old, &" and grown");
    let mut new = "replacement named, long enough for the heap";
    append(&mut new, &" and grown");
    let mut n = N { r: R { s: old, n: 4i32 }, t: "outer text" };
    n.r.s = new;
    return n.r.n;
}
if (f() == 4i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_owned_assign_form(test, named, b"ok\n");
}

#[test]
fn checked_test_reports_zero_for_owned_temporaries_and_records() {
    let test = "checked_test_reports_zero_for_owned_temporaries_and_records";
    let installation = Installation::stage(test);
    support::install_runtime_archive(&installation.root);
    let entry = installation.root.join("app/main.rill");
    let source = r#"import std::log;
import std::panic;
import std::string::append;
type R = { s: string; n: i32; };
enum V { Text(string), Num(i32) }
function mk(n: i32): R { let mut x = "text r, long enough for the heap"; append(&mut x, &" +r"); return R { s: x, n: n }; }
function st(n: i32): V { let mut x = "text v, long enough for the heap"; append(&mut x, &" +v"); return V.Text(x); }
function size(r: R): i32 { return r.n; }
function peek(r: &R): i32 { return r.n; }
function one(v: V): i32 { return match (v) { V.Text(_) => 1i32, V.Num(k) => k }; }
function boom(r: R): i32 { panic("inside"); return r.n; }
expect size(mk(4i32)) == 4i32;
expect size(mk(4i32)) == 5i32;
expect peek(&mk(4i32)) == 4i32;
expect one(st(1i32)) == 1i32;
expect 1i32 == 1i32;
"#;
    fs::write(&entry, source).unwrap();
    let output = installation.rill(&["test", "--check-allocations", entry.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{}", stderr(&output));
    let location = entry.display();
    let expected = format!(
        "{location}:12:8: pass\n  live allocations: 0\n{location}:13:8: fail: size(mk(4i32)) == 5i32\n  left 4, right 5\n  live allocations: 0\n{location}:14:8: pass\n  live allocations: 0\n{location}:15:8: pass\n  live allocations: 0\n{location}:16:8: pass\n  live allocations: 0\nrill: 5 discovered, 5 evaluated, 4 passed, 1 failed\n"
    );
    assert_eq!(stderr(&output), expected);
}

#[test]
fn checked_test_reports_live_allocations_after_an_owned_record_panics() {
    let test = "checked_test_reports_live_allocations_after_an_owned_record_panics";
    let installation = Installation::stage(test);
    support::install_runtime_archive(&installation.root);
    let entry = installation.root.join("app/main.rill");
    let source = r#"import std::log;
import std::panic;
import std::string::append;
type R = { s: string; n: i32; };
enum V { Text(string), Num(i32) }
function mk(n: i32): R { let mut x = "text r, long enough for the heap"; append(&mut x, &" +r"); return R { s: x, n: n }; }
function st(n: i32): V { let mut x = "text v, long enough for the heap"; append(&mut x, &" +v"); return V.Text(x); }
function size(r: R): i32 { return r.n; }
function peek(r: &R): i32 { return r.n; }
function one(v: V): i32 { return match (v) { V.Text(_) => 1i32, V.Num(k) => k }; }
function boom(r: R): i32 { panic("inside"); return r.n; }
expect size(mk(4i32)) == 4i32;
expect size(mk(4i32)) == 5i32;
expect peek(&mk(4i32)) == 4i32;
expect one(st(1i32)) == 1i32;
expect boom(mk(4i32)) == 4i32;
expect 2i32 == 2i32;
"#;
    fs::write(&entry, source).unwrap();
    let output = installation.rill(&["test", "--check-allocations", entry.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{}", stderr(&output));
    let location = entry.display();
    let expected = format!(
        "panic: inside\n{location}:12:8: pass\n  live allocations: 0\n{location}:13:8: fail: size(mk(4i32)) == 5i32\n  left 4, right 5\n  live allocations: 0\n{location}:14:8: pass\n  live allocations: 0\n{location}:15:8: pass\n  live allocations: 0\nrill: 6 discovered, 4 evaluated, 3 passed, 1 failed\nrill: ended early: the test program panicked\nrill: first expectation without a record: {location}:16:8: boom(mk(4i32)) == 4i32\n  live allocations: 2\n"
    );
    assert_eq!(stderr(&output), expected);
}

#[test]
fn checked_test_reports_zero_for_plain_string_temporaries() {
    let test = "checked_test_reports_zero_for_plain_string_temporaries";
    let installation = Installation::stage(test);
    support::install_runtime_archive(&installation.root);
    let entry = installation.root.join("app/main.rill");
    let source = r#"function take(s: string): i32 { return 4i32; }
expect take("plain temporary string, long enough for the heap") == 4i32;
expect take("plain temporary string, long enough for the heap") == 5i32;
"#;
    fs::write(&entry, source).unwrap();
    let output = installation.rill(&["test", "--check-allocations", entry.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let location = entry.display();
    let expected = format!(
        "{location}:2:8: pass\n  live allocations: 0\n{location}:3:8: fail: take(\"plain temporary string, long enough for the heap\") == 5i32\n  left 4, right 5\n  live allocations: 0\nrill: 2 discovered, 2 evaluated, 1 passed, 1 failed\n"
    );
    assert_eq!(stderr(&output), expected);
}

#[test]
fn checked_test_jsonl_and_status_match_without_the_option() {
    let test = "checked_test_jsonl_and_status_match_without_the_option";
    let installation = Installation::stage(test);
    support::install_runtime_archive(&installation.root);
    let entry = installation.root.join("app/main.rill");
    fs::write(&entry, "expect true;\nexpect false;\n").unwrap();
    let plain_report =
        std::env::temp_dir().join(format!("{test}-plain-{}.jsonl", std::process::id()));
    let checked_report =
        std::env::temp_dir().join(format!("{test}-checked-{}.jsonl", std::process::id()));
    let plain = installation.rill(&[
        "test",
        "--report-format",
        "jsonl",
        "--report-file",
        plain_report.to_str().unwrap(),
        entry.to_str().unwrap(),
    ]);
    let checked = installation.rill(&[
        "test",
        "--check-allocations",
        "--report-format",
        "jsonl",
        "--report-file",
        checked_report.to_str().unwrap(),
        entry.to_str().unwrap(),
    ]);
    assert_eq!(plain.status.code(), Some(1), "{}", stderr(&plain));
    assert_eq!(
        checked.status.code(),
        plain.status.code(),
        "{}",
        stderr(&checked)
    );
    assert!(
        !stderr(&plain).contains("live allocations"),
        "{}",
        stderr(&plain)
    );
    assert_eq!(stderr(&checked).matches("live allocations: 0").count(), 2);
    let normalize = |text: String| {
        let mut lines = Vec::new();
        for line in text.lines() {
            let (prefix, rest) = line.split_once("\"runId\":\"").unwrap();
            let (_, suffix) = rest.split_once('"').unwrap();
            lines.push(format!("{prefix}\"runId\":\"<runId>\"{suffix}"));
        }
        lines.join("\n") + "\n"
    };
    let plain_json = fs::read_to_string(&plain_report).unwrap();
    let checked_json = fs::read_to_string(&checked_report).unwrap();
    assert_eq!(normalize(plain_json), normalize(checked_json));
    fs::remove_file(plain_report).unwrap();
    fs::remove_file(checked_report).unwrap();
}
