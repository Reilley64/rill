#![cfg(feature = "llvm")]

use std::fs;
use std::process::{Command, Output};

#[expect(
    dead_code,
    reason = "shared by every cli test target, each of which uses a subset"
)]
mod support;

use support::{Installation, assert_accepted};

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

const IMPORT: &str = "import std::log;\n";

#[test]
fn if01_if_without_else() {
    let test = "if01_if_without_else";
    assert_startup(
        test,
        &format!("{IMPORT}let flag: bool = true;\nif (flag) {{ log(\"yes\"); }}\nlog(\"done\");\n"),
        b"yes\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}let flag: bool = false;\nif (flag) {{ log(\"yes\"); }}\nlog(\"done\");\n"
        ),
        b"done\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function mark(flag: bool): void {{ if (flag) {{ log(\"yes\"); }} }}\nmark(true);\nlog(\"done\");\n"
        ),
        b"yes\ndone\n",
    );
    assert_expectation(
        test,
        "function pick(flag: bool): i32 { if (flag) { return 1; } return 2; }\nexpect pick(true) == 1;\nexpect pick(false) == 2;\n",
    );
}

#[test]
fn if02_if_with_else() {
    let test = "if02_if_with_else";
    assert_startup(
        test,
        &format!(
            "{IMPORT}let flag: bool = true;\nif (flag) {{ log(\"yes\"); }} else {{ log(\"no\"); }}\nlog(\"done\");\n"
        ),
        b"yes\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}let flag: bool = false;\nif (flag) {{ log(\"yes\"); }} else {{ log(\"no\"); }}\nlog(\"done\");\n"
        ),
        b"no\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function mark(flag: bool): void {{ if (flag) {{ log(\"yes\"); }} else {{ log(\"no\"); }} }}\nmark(false);\nlog(\"done\");\n"
        ),
        b"no\ndone\n",
    );
    assert_expectation(
        test,
        "function pick(flag: bool): i32 { if (flag) { return 1; } else { return 2; } }\nexpect pick(true) == 1;\nexpect pick(false) == 2;\n",
    );
}

#[test]
fn if03_else_if_chain() {
    let test = "if03_else_if_chain";
    assert_startup(
        test,
        &format!(
            "{IMPORT}let first: bool = true;\nlet second: bool = false;\nif (first) {{ log(\"one\"); }} else if (second) {{ log(\"two\"); }} else {{ log(\"both\"); }}\nlog(\"done\");\n"
        ),
        b"one\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}let first: bool = false;\nlet second: bool = true;\nif (first) {{ log(\"one\"); }} else if (second) {{ log(\"two\"); }} else {{ log(\"both\"); }}\nlog(\"done\");\n"
        ),
        b"two\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}let first: bool = false;\nlet second: bool = false;\nif (first) {{ log(\"one\"); }} else if (second) {{ log(\"two\"); }} else {{ log(\"both\"); }}\nlog(\"done\");\n"
        ),
        b"both\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function mark(first: bool, second: bool): void {{ if (first) {{ log(\"one\"); }} else if (second) {{ log(\"two\"); }} else {{ log(\"both\"); }} }}\nmark(false, true);\nlog(\"done\");\n"
        ),
        b"two\ndone\n",
    );
    assert_expectation(
        test,
        "function pick(first: bool, second: bool): i32 { if (first) { return 1; } else if (second) { return 2; } else { return 3; } }\nexpect pick(true, false) == 1;\nexpect pick(false, true) == 2;\nexpect pick(false, false) == 3;\n",
    );
}

#[test]
fn if04_literal_true_condition() {
    let test = "if04_literal_true_condition";
    assert_startup(
        test,
        &format!("{IMPORT}if (true) {{ log(\"yes\"); }}\nlog(\"done\");\n"),
        b"yes\ndone\n",
    );
    assert_startup(
        test,
        &format!("{IMPORT}if (true) {{ log(\"yes\"); }} else {{ log(\"no\"); }}\nlog(\"done\");\n"),
        b"yes\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function mark(): void {{ if (true) {{ log(\"yes\"); }} }}\nmark();\nlog(\"done\");\n"
        ),
        b"yes\ndone\n",
    );
    assert_expectation(
        test,
        "function pick(): i32 { if (true) { return 1; } return 2; }\nexpect pick() == 1;\n",
    );
}

#[test]
fn if05_literal_false_condition() {
    let test = "if05_literal_false_condition";
    assert_startup(
        test,
        &format!(
            "{IMPORT}if (false) {{ log(\"yes\"); }} else {{ log(\"no\"); }}\nlog(\"done\");\n"
        ),
        b"no\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function mark(): void {{ if (false) {{ log(\"yes\"); }} else {{ log(\"no\"); }} }}\nmark();\nlog(\"done\");\n"
        ),
        b"no\ndone\n",
    );
    assert_expectation(
        test,
        "function pick(): i32 { if (false) { return 1; } else { return 2; } }\nexpect pick() == 2;\n",
    );
}

#[test]
fn if06_if_expression_as_a_value() {
    let test = "if06_if_expression_as_a_value";
    assert_startup(
        test,
        &format!(
            "{IMPORT}let flag: bool = true;\nlet v = if (flag) 1i32 else 2i32;\nif (v == 1) {{ log(\"one\"); }} else {{ log(\"two\"); }}\nlog(\"done\");\n"
        ),
        b"one\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}let flag: bool = false;\nlet v = if (flag) 1i32 else 2i32;\nif (v == 1) {{ log(\"one\"); }} else {{ log(\"two\"); }}\nlog(\"done\");\n"
        ),
        b"two\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function pick(flag: bool): i32 {{ return if (flag) 1 else 2; }}\nlet v = pick(false);\nif (v == 1) {{ log(\"one\"); }} else {{ log(\"two\"); }}\nlog(\"done\");\n"
        ),
        b"two\ndone\n",
    );
    assert_expectation(
        test,
        "function pick(flag: bool): i32 { return if (flag) 1 else 2; }\nexpect pick(true) == 1;\nexpect pick(false) == 2;\n",
    );
}

#[test]
fn if07_if_expression_on_a_literal_condition() {
    let test = "if07_if_expression_on_a_literal_condition";
    assert_startup(
        test,
        &format!(
            "{IMPORT}let v = if (true) 7i32 else 8i32;\nif (v == 7) {{ log(\"seven\"); }} else {{ log(\"eight\"); }}\nlog(\"done\");\n"
        ),
        b"seven\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}let v = if (false) 7i32 else 8i32;\nif (v == 7) {{ log(\"seven\"); }} else {{ log(\"eight\"); }}\nlog(\"done\");\n"
        ),
        b"eight\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function pick(): i32 {{ return if (true) 7 else 8; }}\nlet v = pick();\nif (v == 7) {{ log(\"seven\"); }} else {{ log(\"eight\"); }}\nlog(\"done\");\n"
        ),
        b"seven\ndone\n",
    );
    assert_expectation(
        test,
        "function seven(): i32 { return if (true) 7 else 8; }\nfunction eight(): i32 { return if (false) 7 else 8; }\nexpect seven() == 7;\nexpect eight() == 8;\n",
    );
}

#[test]
fn if08_bool_local_and_call_conditions() {
    let test = "if08_bool_local_and_call_conditions";
    assert_startup(
        test,
        &format!("{IMPORT}let flag: bool = true;\nif (flag) {{ log(\"yes\"); }}\nlog(\"done\");\n"),
        b"yes\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function enabled(): bool {{ return true; }}\nif (enabled()) {{ log(\"yes\"); }}\nlog(\"done\");\n"
        ),
        b"yes\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function enabled(): bool {{ return false; }}\nif (enabled()) {{ log(\"yes\"); }} else {{ log(\"no\"); }}\nlog(\"done\");\n"
        ),
        b"no\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function enabled(): bool {{ return true; }}\nfunction mark(flag: bool): void {{ if (enabled()) {{ log(\"yes\"); }} else if (flag) {{ log(\"flag\"); }} }}\nmark(true);\nlog(\"done\");\n"
        ),
        b"yes\ndone\n",
    );
    assert_expectation(
        test,
        "function enabled(): bool { return true; }\nfunction pick(flag: bool): i32 { if (enabled()) { return 1; } else if (flag) { return 2; } else { return 3; } }\nexpect pick(false) == 1;\n",
    );
}

#[test]
fn if08_comparison_conditions() {
    let test = "if08_comparison_conditions";
    assert_startup(
        test,
        &format!("{IMPORT}let a = 7i32;\nif (a == 7) {{ log(\"yes\"); }}\nlog(\"done\");\n"),
        b"yes\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}let a = 8i32;\nif (a == 7) {{ log(\"yes\"); }} else {{ log(\"no\"); }}\nlog(\"done\");\n"
        ),
        b"no\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}let mut i: i32 = 0;\nlet n: i32 = 3;\nwhile (i < n) {{ log(\"tick\"); i += 1; }}\nlog(\"done\");\n"
        ),
        b"tick\ntick\ntick\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function mark(a: i32): void {{ if (a == 7) {{ log(\"yes\"); }} }}\nmark(7);\nlog(\"done\");\n"
        ),
        b"yes\ndone\n",
    );
    assert_expectation(
        test,
        "function pick(a: i32): i32 { if (a == 7) { return 1; } else if (a < 0) { return 2; } return 3; }\nexpect pick(7) == 1;\nexpect pick(-1) == 2;\n",
    );
}

#[test]
fn lp02_while_true_with_break() {
    let test = "lp02_while_true_with_break";
    assert_startup(
        test,
        &format!("{IMPORT}while (true) {{ log(\"once\"); break; }}\nlog(\"done\");\n"),
        b"once\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function mark(): void {{ while (true) {{ log(\"once\"); break; }} }}\nmark();\nlog(\"done\");\n"
        ),
        b"once\ndone\n",
    );
    assert_expectation(
        test,
        "function count(): i32 { while (true) { break; } return 7; }\nexpect count() == 7;\n",
    );
}

#[test]
fn a_call_condition_whose_argument_is_a_borrow_runs() {
    let test = "a_call_condition_whose_argument_is_a_borrow_runs";
    assert_startup(
        test,
        &format!(
            "{IMPORT}function gs(s: &string): bool {{ return true; }}\nlet s = \"abc\";\nif (gs(&s)) {{ log(\"yes\"); }}\nlog(\"done\");\n"
        ),
        b"yes\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function gs(s: &string): bool {{ return true; }}\nif (gs(&\"abc\")) {{ log(\"yes\"); }}\nlog(\"done\");\n"
        ),
        b"yes\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function gs(s: &string): bool {{ return false; }}\nlet s = \"abc\";\nif (gs(&s)) {{ log(\"wrong\"); }} else {{ log(\"no\"); }}\nlog(\"done\");\n"
        ),
        b"no\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function gs(s: &string): bool {{ return false; }}\nlet s = \"abc\";\nwhile (gs(&s)) {{ log(\"wrong\"); }}\nlog(\"done\");\n"
        ),
        b"done\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function gm(s: &mut string): bool {{ return true; }}\nlet mut s = \"abc\";\nif (gm(&mut s)) {{ log(\"yes\"); }}\nlog(\"done\");\n"
        ),
        b"yes\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function gs(s: &string): bool {{ return true; }}\nfunction check(): void {{\n    let s = \"abc\";\n    if (gs(&s)) {{ log(\"yes\"); }}\n}}\ncheck();\nlog(\"done\");\n"
        ),
        b"yes\ndone\n",
    );
    assert_expectation(
        test,
        "function gs(s: &string): bool { return true; }\nfunction pick(): i32 {\n    let s = \"abc\";\n    if (gs(&s)) { return 1; }\n    return 2;\n}\nexpect pick() == 1;\n",
    );
}

#[test]
fn lp01_while_on_a_comparison_with_a_mutable_counter() {
    let test = "lp01_while_on_a_comparison_with_a_mutable_counter";
    assert_startup(
        test,
        &format!(
            "{IMPORT}let mut i: i32 = 0;\nwhile (i < 3) {{ log(\"tick\"); i += 1; }}\nlog(\"done\");\n"
        ),
        b"tick\ntick\ntick\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function count_up(limit: i32): void {{ let mut i: i32 = 0; while (i < limit) {{ log(\"tick\"); i += 1; }} }}\ncount_up(3);\nlog(\"done\");\n"
        ),
        b"tick\ntick\ntick\ndone\n",
    );
    assert_expectation(
        test,
        "function count_up(limit: i32): i32 { let mut i: i32 = 0; while (i < limit) { i += 1; } return i; }\nexpect count_up(3) == 3;\nexpect count_up(0) == 0;\n",
    );
}

#[test]
fn lp03_break_from_a_conditional_loop() {
    let test = "lp03_break_from_a_conditional_loop";
    assert_startup(
        test,
        &format!(
            "{IMPORT}let mut i: i32 = 0;\nwhile (i < 10) {{ i += 1; if (i == 3) {{ break; }} log(\"tick\"); }}\nlog(\"done\");\n"
        ),
        b"tick\ntick\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function up_to(limit: i32): void {{ let mut i: i32 = 0; while (i < limit) {{ i += 1; if (i == 3) {{ break; }} log(\"tick\"); }} }}\nup_to(10);\nlog(\"done\");\n"
        ),
        b"tick\ntick\ndone\n",
    );
    assert_expectation(
        test,
        "function up_to(limit: i32): i32 { let mut i: i32 = 0; while (i < limit) { i += 1; if (i == 3) { break; } } return i; }\nexpect up_to(10) == 3;\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}let mut go: bool = true;\nlet mut i: i32 = 0;\nwhile (go) {{ i += 1; if (i == 4) {{ break; }} log(\"tick\"); }}\nlog(\"done\");\n"
        ),
        b"tick\ntick\ntick\ndone\n",
    );
}

#[test]
fn lp04_continue() {
    let test = "lp04_continue";
    assert_startup(
        test,
        &format!(
            "{IMPORT}let mut i: i32 = 0;\nwhile (i < 5) {{ i += 1; if (i == 3) {{ continue; }} log(\"tick\"); }}\nlog(\"done\");\n"
        ),
        b"tick\ntick\ntick\ntick\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function skip_three(limit: i32): void {{ let mut i: i32 = 0; while (i < limit) {{ i += 1; if (i == 3) {{ continue; }} log(\"tick\"); }} }}\nskip_three(5);\nlog(\"done\");\n"
        ),
        b"tick\ntick\ntick\ntick\ndone\n",
    );
    assert_expectation(
        test,
        "function skip_three(limit: i32): i32 { let mut i: i32 = 0; while (i < limit) { i += 1; if (i == 3) { continue; } } return i; }\nexpect skip_three(5) == 5;\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}let mut go: bool = true;\nlet mut i: i32 = 0;\nwhile (go) {{ i += 1; if (i == 3) {{ continue; }} if (i == 5) {{ go = false; }} log(\"tick\"); }}\nlog(\"done\");\n"
        ),
        b"tick\ntick\ntick\ntick\ndone\n",
    );
}

#[test]
fn lp05_nested_loops_break_and_continue_reach_the_inner_loop_only() {
    let test = "lp05_nested_loops_break_and_continue_reach_the_inner_loop_only";
    assert_startup(
        test,
        &format!(
            "{IMPORT}let mut outer: i32 = 0;\nwhile (outer < 3) {{ outer += 1; log(\"outer\"); let mut inner: i32 = 0; while (inner < 5) {{ inner += 1; if (inner == 2) {{ continue; }} if (inner == 4) {{ break; }} log(\"inner\"); }} }}\nlog(\"outer-done\");\n"
        ),
        b"outer\ninner\ninner\nouter\ninner\ninner\nouter\ninner\ninner\nouter-done\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function nested(): i32 {{ let mut outer: i32 = 0; while (outer < 3) {{ outer += 1; log(\"outer\"); let mut inner: i32 = 0; while (inner < 5) {{ inner += 1; if (inner == 2) {{ continue; }} if (inner == 4) {{ break; }} log(\"inner\"); }} }} return outer; }}\nnested();\nlog(\"done\");\n"
        ),
        b"outer\ninner\ninner\nouter\ninner\ninner\nouter\ninner\ninner\ndone\n",
    );
    assert_expectation(
        test,
        "function nested(): i32 { let mut outer: i32 = 0; while (outer < 3) { outer += 1; let mut inner: i32 = 0; while (inner < 5) { inner += 1; if (inner == 2) { continue; } if (inner == 4) { break; } } } return outer; }\nexpect nested() == 3;\n",
    );
}

#[test]
fn a_loop_that_sums_one_to_ten_with_compound_assignment_returns_fifty_five() {
    let test = "a_loop_that_sums_one_to_ten_with_compound_assignment_returns_fifty_five";
    assert_startup(
        test,
        &format!(
            "{IMPORT}let mut total: i32 = 0;\nlet mut i: i32 = 1;\nwhile (i <= 10) {{ total += i; i += 1; }}\nif (total == 55) {{ log(\"fifty-five\"); }}\n"
        ),
        b"fifty-five\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function sum_to(n: i32): i32 {{ let mut total: i32 = 0; let mut i: i32 = 1; while (i <= n) {{ total += i; i += 1; }} return total; }}\nlet s: i32 = sum_to(10);\nif (s == 55) {{ log(\"fifty-five\"); }}\n"
        ),
        b"fifty-five\n",
    );
    assert_expectation(
        test,
        "function sum_to(n: i32): i32 { let mut total: i32 = 0; let mut i: i32 = 1; while (i <= n) { total += i; i += 1; } return total; }\nexpect sum_to(10) == 55;\n",
    );
}

#[test]
fn a_negated_call_condition_runs() {
    let test = "a_negated_call_condition_runs";
    assert_startup(
        test,
        &format!(
            "{IMPORT}function g(a: i32): bool {{ return true; }}\nlet x = 1i32;\nif (g(-x)) {{ log(\"yes\"); }}\nlog(\"done\");\n"
        ),
        b"yes\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function g(a: i32): bool {{ return true; }}\nfunction mark(x: i32): void {{ if (g(-x)) {{ log(\"yes\"); }} }}\nmark(1);\nlog(\"done\");\n"
        ),
        b"yes\ndone\n",
    );
    assert_expectation(
        test,
        "function g(a: i32): bool { return true; }\nfunction pick(x: i32): i32 { if (g(-x)) { return 1; } return 2; }\nexpect pick(3) == 1;\n",
    );
}

#[test]
fn a_negated_compound_operand_runs() {
    let test = "a_negated_compound_operand_runs";
    assert_startup(
        test,
        &format!(
            "{IMPORT}let y = 2i32;\nlet mut x = 1i32;\nx += -y;\nif (x == -1) {{ log(\"neg\"); }}\nlog(\"done\");\n"
        ),
        b"neg\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function add_neg(y: i32): i32 {{ let mut x = 1i32; x += -y; return x; }}\nif (add_neg(2) == -1) {{ log(\"neg\"); }}\nlog(\"done\");\n"
        ),
        b"neg\ndone\n",
    );
    assert_expectation(
        test,
        "function add_neg(y: i32): i32 { let mut x = 1i32; x += -y; return x; }\nexpect add_neg(2) == -1;\n",
    );
}

#[test]
fn a_bool_equality_condition_runs() {
    let test = "a_bool_equality_condition_runs";
    assert_startup(
        test,
        &format!(
            "{IMPORT}let p: bool = true;\nlet q: bool = true;\nif (p == q) {{ log(\"yes\"); }} else {{ log(\"no\"); }}\nlog(\"done\");\n"
        ),
        b"yes\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function mark(): void {{ let p: bool = true; let q: bool = true; if (p == q) {{ log(\"yes\"); }} }}\nmark();\nlog(\"done\");\n"
        ),
        b"yes\ndone\n",
    );
    assert_expectation(
        test,
        "function pick(): i32 { let p: bool = true; let q: bool = false; if (p == q) { return 1; } return 2; }\nexpect pick() == 2;\n",
    );
}

#[test]
fn a_bool_inequality_loop_runs() {
    let test = "a_bool_inequality_loop_runs";
    assert_startup(
        test,
        &format!(
            "{IMPORT}let p: bool = true;\nlet q: bool = false;\nlet mut n = 0i32;\nwhile (p != q) {{ n += 1i32; if (n == 3i32) {{ break; }} }}\nif (n == 3i32) {{ log(\"three\"); }}\nlog(\"done\");\n"
        ),
        b"three\ndone\n",
    );
    assert_startup(
        test,
        &format!(
            "{IMPORT}function count(): i32 {{ let p: bool = true; let q: bool = false; let mut n = 0i32; while (p != q) {{ n += 1i32; if (n == 3i32) {{ break; }} }} return n; }}\nif (count() == 3) {{ log(\"three\"); }}\nlog(\"done\");\n"
        ),
        b"three\ndone\n",
    );
    assert_expectation(
        test,
        "function count(): i32 { let p: bool = true; let q: bool = false; let mut n = 0i32; while (p != q) { n += 1i32; if (n == 3i32) { break; } } return n; }\nexpect count() == 3;\n",
    );
}

#[test]
fn twenty_independent_ifs_on_comparisons_pass_check_build_and_run() {
    let test = "twenty_independent_ifs_on_comparisons_pass_check_build_and_run";
    let mut conditions = String::new();
    for i in 0..20 {
        conditions.push_str(&format!("if (value > {i}) {{ total = total + 1; }}\n"));
    }
    let source = format!(
        "{IMPORT}function probe(value: i32): i32 {{\n    let mut total: i32 = 0;\n{conditions}    return total;\n}}\nlet t = probe(5);\nif (t == 5) {{ log(\"A\"); }} else {{ log(\"B\"); }}\n"
    );
    assert_accepted(test, &source, b"A\n");
}

#[test]
fn nine_ifs_on_named_bools_in_sequence_pass_check_build_and_run() {
    let test = "nine_ifs_on_named_bools_in_sequence_pass_check_build_and_run";
    let mut params = Vec::new();
    let mut ifs = String::new();
    for i in 0..9 {
        params.push(format!("a{i}: bool"));
        ifs.push_str(&format!("if (a{i}) {{ total = total + 1i32; }}\n"));
    }
    let source = format!(
        "{IMPORT}function probe({}): i32 {{\n    let mut total: i32 = 0i32;\n{ifs}    return total;\n}}\nlet r = probe(true, false, true, false, true, false, true, false, true);\nif (r == 5i32) {{ log(\"pass\"); }} else {{ log(\"wrong\"); }}\n",
        params.join(", ")
    );
    assert_accepted(test, &source, b"pass\n");
}

#[test]
fn nine_nested_ifs_on_named_bools_inside_an_if_pass_check_build_and_run() {
    let test = "nine_nested_ifs_on_named_bools_inside_an_if_pass_check_build_and_run";
    let mut params = Vec::new();
    let mut ifs = String::new();
    for i in 0..9 {
        params.push(format!("a{i}: bool"));
        ifs.push_str(&format!("if (a{i}) {{ total = total + 1i32; }}\n"));
    }
    let source = format!(
        "{IMPORT}function probe(q: bool, {}): i32 {{\n    let mut total: i32 = 0i32;\n    if (q) {{\n{ifs}    }}\n    return total;\n}}\nlet r = probe(true, true, false, true, false, true, false, true, false, true);\nif (r == 5i32) {{ log(\"pass\"); }} else {{ log(\"wrong\"); }}\n",
        params.join(", ")
    );
    assert_accepted(test, &source, b"pass\n");
}

#[test]
fn nine_nested_ifs_on_named_bools_inside_a_match_arm_pass_check_build_and_run() {
    let test = "nine_nested_ifs_on_named_bools_inside_a_match_arm_pass_check_build_and_run";
    let mut params = Vec::new();
    let mut ifs = String::new();
    for i in 0..9 {
        params.push(format!("a{i}: bool"));
        ifs.push_str(&format!("if (a{i}) {{ total = total + 1i32; }}\n"));
    }
    let source = format!(
        "{IMPORT}function probe(x: i32, {}): i32 {{\n    let mut total: i32 = 0i32;\n    match (x) {{\n        0 => {{\n{ifs}        }},\n        _ => {{ total = 9i32; }}\n    }};\n    return total;\n}}\nlet r = probe(0, true, false, true, false, true, false, true, false, true);\nif (r == 5i32) {{ log(\"pass\"); }} else {{ log(\"wrong\"); }}\n",
        params.join(", ")
    );
    assert_accepted(test, &source, b"pass\n");
}

fn copy_shape_source(depth: usize, arms: usize) -> String {
    let conv = (0..arms)
        .map(|i| format!("{i} => {{ k = match (z) {{ v => v }}; }}, "))
        .collect::<String>();
    let conv = format!("match (x) {{ {conv}_ => {{ k = match (z) {{ v => v }}; }} }};\n");
    let body = format!(
        "{}{conv}{}\n",
        "if (q) { ".repeat(depth),
        " }".repeat(depth)
    );
    format!(
        "function probe(q: bool, z: bool, x: i32): i32 {{\n    let mut total: i32 = 0i32;\n    let mut k = false;\n{body}    if (k) {{ total = total + 1i32; }}\n    return total;\n}}\n"
    )
}

#[test]
fn copy_shape_at_twelve_ifs_deep_with_n_120_passes_check_build_and_run() {
    let test = "copy_shape_at_twelve_ifs_deep_with_n_120_passes_check_build_and_run";
    assert_accepted(test, &copy_shape_source(12, 120), b"");
}

#[test]
fn copy_shape_at_sixteen_ifs_deep_with_n_120_passes_check_build_and_run() {
    let test = "copy_shape_at_sixteen_ifs_deep_with_n_120_passes_check_build_and_run";
    assert_accepted(test, &copy_shape_source(16, 120), b"");
}

#[test]
fn copy_shape_at_eight_ifs_deep_with_n_130_passes_check_build_and_run() {
    let test = "copy_shape_at_eight_ifs_deep_with_n_130_passes_check_build_and_run";
    assert_accepted(test, &copy_shape_source(8, 130), b"");
}

#[test]
fn copy_shape_at_fourteen_ifs_deep_with_n_125_passes_check_build_and_run() {
    let test = "copy_shape_at_fourteen_ifs_deep_with_n_125_passes_check_build_and_run";
    assert_accepted(test, &copy_shape_source(14, 125), b"");
}

#[test]
fn copy_shape_at_fifteen_ifs_deep_with_n_125_passes_check_build_and_run() {
    let test = "copy_shape_at_fifteen_ifs_deep_with_n_125_passes_check_build_and_run";
    assert_accepted(test, &copy_shape_source(15, 125), b"");
}

#[test]
fn copy_shape_at_sixteen_ifs_deep_with_n_125_passes_check_build_and_run() {
    let test = "copy_shape_at_sixteen_ifs_deep_with_n_125_passes_check_build_and_run";
    assert_accepted(test, &copy_shape_source(16, 125), b"");
}

#[test]
fn thirty_flat_bool_matches_called_where_the_arms_set_the_result_pass_check_build_and_run() {
    let test =
        "thirty_flat_bool_matches_called_where_the_arms_set_the_result_pass_check_build_and_run";
    let mut params = Vec::new();
    let mut matches = String::new();
    for i in 0..30 {
        params.push(format!("b{i}: bool"));
        matches.push_str(&format!(
            "    match (b{i}) {{ true => {{ total = 1i32; }}, false => {{ total = 2i32; }} }};\n"
        ));
    }
    let source = format!(
        "{IMPORT}function probe({}): i32 {{\n    let mut total: i32 = 0i32;\n{matches}    return total;\n}}\nlet r = probe(true, false, true, false, true, false, true, false, true, false, true, false, true, false, true, false, true, false, true, false, true, false, true, false, true, false, true, false, true, false);\nif (r == 2i32) {{ log(\"pass\"); }} else {{ log(\"wrong\"); }}\n",
        params.join(", ")
    );
    assert_accepted(test, &source, b"pass\n");
}

#[test]
fn the_99_711_entry_program_passes_check_build_and_run() {
    let test = "the_99_711_entry_program_passes_check_build_and_run";
    assert_accepted(test, INLOOP_SOURCE, b"");
}

const INLOOP_SOURCE: &str = "function probe(a0: bool, a1: bool, a2: bool, a3: bool, a4: bool, a5: bool, a6: bool): i32 {
    let mut total: i32 = 0i32;
    let mut k = 0i32;
    while (k < 2i32) {
    if (a0) { total = total + 1i32; }
    if (a1) { total = total + 1i32; }
    if (a2) { total = total + 1i32; }
    if (a3) { total = total + 1i32; }
    if (a4) { total = total + 1i32; }
    if (a5) { total = total + 1i32; }
    if (a6) { total = total + 1i32; }
    k = k + 1i32;
    }
    return total;
}
function pad0(a: bool, b: bool, c: bool): i32 { let mut t = 0i32; if (a) { t = t + 1i32; } if (b) { t = t + 1i32; } if (c) { t = t + 1i32; } return t; }
function pad1(a: bool, b: bool, c: bool): i32 { let mut t = 0i32; if (a) { t = t + 1i32; } if (b) { t = t + 1i32; } if (c) { t = t + 1i32; } return t; }
function pad2(a: bool, b: bool, c: bool): i32 { let mut t = 0i32; if (a) { t = t + 1i32; } if (b) { t = t + 1i32; } if (c) { t = t + 1i32; } return t; }
function pad3(a: bool, b: bool, c: bool): i32 { let mut t = 0i32; if (a) { t = t + 1i32; } if (b) { t = t + 1i32; } if (c) { t = t + 1i32; } return t; }";

#[test]
fn f1_sixteen_nested_bool_ifs_with_a_call_pass_at_the_default_budget() {
    let test = "f1_sixteen_nested_bool_ifs_with_a_call_pass_at_the_default_budget";
    assert_accepted(
        test,
        r#"import std::log;
function probe(q0: bool, q1: bool, q2: bool, q3: bool, q4: bool, q5: bool, q6: bool, q7: bool, q8: bool, q9: bool, q10: bool, q11: bool, q12: bool, q13: bool, q14: bool, q15: bool, b0: bool, b1: bool, b2: bool, b3: bool, b4: bool, b5: bool, b6: bool, b7: bool): i32 {
    let mut total: i32 = 0i32;
    if (q0) {
    if (q1) {
    if (q2) {
    if (q3) {
    if (q4) {
    if (q5) {
    if (q6) {
    if (q7) {
    if (q8) {
    if (q9) {
    if (q10) {
    if (q11) {
    if (q12) {
    if (q13) {
    if (q14) {
    if (q15) {
    if (b0) { total = total + 1i32; }
    if (b1) { total = total + 1i32; }
    if (b2) { total = total + 1i32; }
    if (b3) { total = total + 1i32; }
    if (b4) { total = total + 1i32; }
    if (b5) { total = total + 1i32; }
    if (b6) { total = total + 1i32; }
    if (b7) { total = total + 1i32; }
    }
    }
    }
    }
    }
    }
    }
    }
    }
    }
    }
    }
    }
    }
    }
    }
    return total;
}
let r = probe(true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true);
if (r == 8i32) { log("eight"); }
"#,
        b"eight\n",
    );
}

#[test]
fn f1_match_on_a_hundred_character_literal_under_two_nested_ifs_passes_at_the_default_budget() {
    let test =
        "f1_match_on_a_hundred_character_literal_under_two_nested_ifs_passes_at_the_default_budget";
    assert_accepted(
        test,
        r#"function probe(s: &string, q0: bool, q1: bool, b0: bool, b1: bool, b2: bool, b3: bool, b4: bool, b5: bool, b6: bool): i32 {
    let mut total: i32 = 0i32;
    match (s) { "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" => {
    if (q0) {
    if (q1) {
    if (b0) { total = total + 1i32; }
    if (b1) { total = total + 1i32; }
    if (b2) { total = total + 1i32; }
    if (b3) { total = total + 1i32; }
    if (b4) { total = total + 1i32; }
    if (b5) { total = total + 1i32; }
    if (b6) { total = total + 1i32; }
    }
    }
    }, _ => { total = 1i32; } };
    return total;
}
"#,
        b"",
    );
}

#[test]
fn f1_an_eight_field_path_under_eight_nested_ifs_passes_at_the_default_budget() {
    let test = "f1_an_eight_field_path_under_eight_nested_ifs_passes_at_the_default_budget";
    assert_accepted(
        test,
        r#"type R0 = { v: i32; on: bool };
type R1 = { v: R0; on: bool };
type R2 = { v: R1; on: bool };
type R3 = { v: R2; on: bool };
type R4 = { v: R3; on: bool };
type R5 = { v: R4; on: bool };
type R6 = { v: R5; on: bool };
type R7 = { v: R6; on: bool };
function probe(r: R7, q0: bool, q1: bool, q2: bool, q3: bool, q4: bool, q5: bool, q6: bool, q7: bool, b0: bool, b1: bool, b2: bool, b3: bool, b4: bool, b5: bool, b6: bool, b7: bool): i32 {
    let mut total: i32 = 0i32;
    let v = &r.v.v.v.v.v.v.v.v;
    if (q0) {
    if (q1) {
    if (q2) {
    if (q3) {
    if (q4) {
    if (q5) {
    if (q6) {
    if (q7) {
    if (b0) { total = total + 1i32; }
    if (b1) { total = total + 1i32; }
    if (b2) { total = total + 1i32; }
    if (b3) { total = total + 1i32; }
    if (b4) { total = total + 1i32; }
    if (b5) { total = total + 1i32; }
    if (b6) { total = total + 1i32; }
    if (b7) { total = total + 1i32; }
    }
    }
    }
    }
    }
    }
    }
    }
    total = total + *v;
    return total;
}
"#,
        b"",
    );
}

#[test]
fn f1_a_thousand_character_literal_match_beside_forty_references_passes_at_the_default_budget() {
    let test = "f1_a_thousand_character_literal_match_beside_forty_references_passes_at_the_default_budget";
    assert_accepted(
        test,
        r#"function probe(s: &string, z: bool, q0: bool, q1: bool, q2: bool, q3: bool, q4: bool, q5: bool, q6: bool, q7: bool, b0: bool, b1: bool, b2: bool): i32 {
let mut total: i32 = 0i32;
let c0 = &z;
let c1 = &z;
let c2 = &z;
let c3 = &z;
let c4 = &z;
let c5 = &z;
let c6 = &z;
let c7 = &z;
let c8 = &z;
let c9 = &z;
let c10 = &z;
let c11 = &z;
let c12 = &z;
let c13 = &z;
let c14 = &z;
let c15 = &z;
let c16 = &z;
let c17 = &z;
let c18 = &z;
let c19 = &z;
let c20 = &z;
let c21 = &z;
let c22 = &z;
let c23 = &z;
let c24 = &z;
let c25 = &z;
let c26 = &z;
let c27 = &z;
let c28 = &z;
let c29 = &z;
let c30 = &z;
let c31 = &z;
let c32 = &z;
let c33 = &z;
let c34 = &z;
let c35 = &z;
let c36 = &z;
let c37 = &z;
let c38 = &z;
let c39 = &z;
match (s) { "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" => {
if (q0) {
if (q1) {
if (q2) {
if (q3) {
if (q4) {
if (q5) {
if (q6) {
if (q7) {
if (b0) { total = total + 1i32; }
if (b1) { total = total + 1i32; }
if (b2) { total = total + 1i32; }
}
}
}
}
}
}
}
}
}, _ => { total = 1i32; } };
return total;
}
"#,
        b"",
    );
}
