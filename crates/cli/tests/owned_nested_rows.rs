#![cfg(feature = "llvm")]

use std::fs;
use std::process::Command;

#[expect(
    dead_code,
    reason = "shared by every cli test target, each of which uses a subset"
)]
mod support;

use support::Installation;

fn run_nested_form(test: &str, source: &str, expected_stdout: &[u8]) {
    let installation = Installation::stage(&format!("{test}-run"));
    support::install_runtime_archive(&installation.root);
    let entry = installation.root.join("app/main.rill");
    fs::write(&entry, source).unwrap();
    let mut command = Command::new(installation.root.join("bin/rill"));
    command.args(["run", "--check-allocations", entry.to_str().unwrap()]);
    command.current_dir(installation.root.join("app"));
    command.env("MallocScribble", "1");
    command.env("MallocGuardEdges", "1");
    let output =
        rill_test_support::run_staged(&mut command).expect("run the staged rill executable");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, expected_stdout, "{test}: program output");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "live allocations: 0\n",
        "{test}: the allocation report"
    );
}

fn check_nested_form(test: &str, source: &str) -> (String, String) {
    let installation = Installation::stage(test);
    let entry = installation.root.join("app/main.rill");
    fs::write(&entry, source).unwrap();
    let mut command = Command::new(installation.root.join("bin/rill"));
    command.args(["check", entry.to_str().unwrap()]);
    command.current_dir(installation.root.join("app"));
    let output =
        rill_test_support::run_staged(&mut command).expect("run the staged rill executable");
    let report = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(1), "{report}");
    (entry.to_string_lossy().into_owned(), report)
}

#[test]
fn nested_owned_record_whole_assignment_builds_then_replaces() {
    let test = "nested_owned_record_whole_assignment_builds_then_replaces";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function f(): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); let mut y = "second string, long enough"; append(&mut y, &" and grown"); let mut z = "third string, long enough"; append(&mut z, &" and grown"); let mut w = "fourth string, long enough"; append(&mut w, &" and grown"); let mut n = N { r: R { s: x, n: 1i32 }, t: y }; n = N { r: R { s: z, n: 5i32 }, t: w }; return n.r.n; }
if (f() == 5i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_nested_form(test, source, b"ok\n");
}

#[test]
fn nested_record_rebuild_replaces_an_owning_inner_record() {
    let test = "nested_record_rebuild_replaces_an_owning_inner_record";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function show(s: string): i32 { log(&s); return 1i32; }
function mn(k: i32): N { let mut x = "x string, long enough"; append(&mut x, &" and grown"); let mut y = "y string, long enough"; append(&mut y, &" and grown"); return N { r: R { s: x, n: k }, t: y }; }
function f(): i32 { let n = mn(4i32); let mut z = "z string, long enough"; append(&mut z, &" and grown"); let q = N { ...n, r: R { s: z, n: 7i32 } }; return show(q.r.s) + show(q.t) + q.r.n; }
if (f() == 9i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_nested_form(
        test,
        source,
        b"z string, long enough and grown\ny string, long enough and grown\nok\n",
    );
}

#[test]
fn three_levels_of_owned_records_move_and_print_both_strings() {
    let test = "three_levels_of_owned_records_move_and_print_both_strings";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
type D = { n: N; u: string; };
function show(s: string): i32 { log(&s); return 1i32; }
function gn(n: N): i32 { return n.r.n; }
function mn(k: i32): N { let mut x = "x string, long enough"; append(&mut x, &" and grown"); let mut y = "y string, long enough"; append(&mut y, &" and grown"); return N { r: R { s: x, n: k }, t: y }; }
function f(): i32 { let mut x = "x string, long enough"; append(&mut x, &" and grown"); let mut y = "y string, long enough"; append(&mut y, &" and grown"); let mut z = "z string, long enough"; append(&mut z, &" and grown"); let d = D { n: N { r: R { s: x, n: 4i32 }, t: y }, u: z }; return show(d.n.r.s) + gn(mn(2i32)) + show(d.u); }
if (f() == 4i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_nested_form(
        test,
        source,
        b"x string, long enough and grown\nz string, long enough and grown\nok\n",
    );
}

#[test]
fn a_nested_record_rebuild_through_a_shared_reference_stays_r0605() {
    let test = "a_nested_record_rebuild_through_a_shared_reference_stays_r0605";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type K = { r: R; n: i32; };
type DK = { k: K; u: string; };
function mkR(n: i32): R { let mut s = "r string, long enough for the heap"; append(&mut s, &" +r"); return R { s: s, n: n }; }
function mkK(n: i32): K { return K { r: mkR(n), n: n }; }
function mkDK(n: i32): DK { let mut u = "u string, long enough for the heap"; append(&mut u, &" +u"); return DK { k: mkK(n), u: u }; }
function h(d: &DK): K { return K { ...d.k, n: 7i32 }; }
function f(): i32 { let d = mkDK(4i32); let q = h(&d); return q.n; }
if (f() == 7i32) { log("ok"); } else { log("WRONG"); }
"#;
    let (entry, report) = check_nested_form(test, source);
    let source_line = "function h(d: &DK): K { return K { ...d.k, n: 7i32 }; }";
    let expression = "K { ...d.k, n: 7i32 }";
    let column = source_line.find(expression).unwrap() + 1;
    let expected = format!(
        "error[R0605]: valid source whose shape the compiler cannot compile yet\n --> {entry}:9:{column}\n  |\n9 | {source_line}\n  | {}{}\n",
        " ".repeat(column - 1),
        "^".repeat(expression.len()),
    );
    assert_eq!(
        report, expected,
        "{test}: the refusal must stay at the rebuild expression"
    );
}

#[test]
fn nested_owned_record_inner_field_assignment_builds_then_replaces() {
    let test = "nested_owned_record_inner_field_assignment_builds_then_replaces";
    let source = r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
type N = { r: R; t: string; };
function mk(n: i32): R { let mut x = "made by a call, long enough"; append(&mut x, &" and grown"); return R { s: x, n: n }; }
function f(): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); let mut y = "second string, long enough"; append(&mut y, &" and grown"); let mut n = N { r: R { s: x, n: 1i32 }, t: y }; n.r = mk(5i32); return n.r.n; }
if (f() == 5i32) { log("ok"); } else { log("WRONG"); }
"#;
    run_nested_form(test, source, b"ok\n");
}
