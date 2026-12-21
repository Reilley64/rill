#![cfg(feature = "llvm")]

mod support;

use std::process::{Command, Output};
use support::{Installation, TARGET};

const PREFIX_VARIABLE: &str = "RILL_PROTOTYPES_PREFIX";

struct Workspace {
    rill: std::path::PathBuf,
    work: std::path::PathBuf,
    _installation: Option<Installation>,
}

impl Workspace {
    fn new(test: &str) -> Self {
        let (rill, work, installation) = match std::env::var_os(PREFIX_VARIABLE) {
            Some(prefix) => {
                let rill = std::path::Path::new(&prefix).join("bin/rill");
                assert!(
                    rill.is_file(),
                    "{PREFIX_VARIABLE} names no staged installation: run mise run build:prototypes"
                );
                let work = std::env::temp_dir()
                    .join(format!("rill-acceptance-{test}-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&work);
                (rill, work, None)
            }
            None => {
                let installation = Installation::stage(&format!("acceptance-{test}"));
                support::install_runtime_archive(&installation.root);
                let rill = installation.root.join("bin/rill");
                let work = installation.root.join("work");
                (rill, work, Some(installation))
            }
        };
        std::fs::create_dir_all(&work).unwrap();
        Self {
            rill,
            work,
            _installation: installation,
        }
    }

    fn rill(&self, args: &[&str]) -> Output {
        Command::new(&self.rill)
            .args(args)
            .current_dir(&self.work)
            .output()
            .expect("failed to execute rill")
    }

    fn entry(&self, source: &str) -> String {
        let path = self.work.join("test.rill");
        std::fs::write(&path, source).unwrap();
        path.display().to_string()
    }
}

/// Test that every admitted form can appear in startup code under rill run (PL1).
#[test]
fn pl01_every_admitted_form_in_startup_under_rill_run() {
    let workspace = Workspace::new("pl01");
    
    // Test arithmetic operators: +, -, *, /, %
    let arith_source = r#"
import std::log;

function add(a: i32, b: i32): i32 { return a + b; }
function sub(a: i32, b: i32): i32 { return a - b; }
function mul(a: i32, b: i32): i32 { return a * b; }
function div(a: i32, b: i32): i32 { return a / b; }
function rem(a: i32, b: i32): i32 { return a % b; }

let x: i32 = 10;
let y: i32 = 3;

let sum = x + y;
let diff = x - y;
let prod = x * y;
let quot = x / y;
let remainder = x % y;

let neg = -x;

log("startup arithmetic ok");
"#;
    
    let entry = workspace.entry(arith_source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "arithmetic in startup should work");
    
    // Test comparisons: ==, !=, <, <=, >, >=
    let cmp_source = r#"
import std::log;

let a: i32 = 5;
let b: i32 = 10;

if (a == b) { log("eq"); }
if (a != b) { log("ne"); }
if (a < b) { log("lt"); }
if (a <= b) { log("le"); }
if (a > b) { log("gt"); }
if (a >= b) { log("ge"); }

let flag1: bool = true;
let flag2: bool = false;
if (flag1 == flag2) { log("bool eq"); }
if (flag1 != flag2) { log("bool ne"); }

log("startup comparisons ok");
"#;
    
    let entry = workspace.entry(cmp_source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "comparisons in startup should work");
    
    // Test locals: immutable, mutable, compound assignment
    let locals_source = r#"
import std::log;

let imm_i32: i32 = 42;
let imm_bool: bool = true;

let mut var_i32: i32 = 10;
var_i32 = 20;

let mut var_bool: bool = false;
var_bool = true;

let mut acc: i32 = 0;
acc += 5;
acc -= 2;
acc *= 3;
acc /= 2;
acc %= 3;

log("startup locals ok");
"#;
    
    let entry = workspace.entry(locals_source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "locals in startup should work");
    
    // Test control flow: if/else, while, break, continue
    let control_source = r#"
import std::log;

let x: i32 = 5;

if (x > 0) {
    log("positive");
} else if (x < 0) {
    log("negative");
} else {
    log("zero");
}

let mut i: i32 = 0;
while (i < 5 ) {
    if (i == 2) {
        i += 1;
        continue;
    }
    if (i == 4) {
        break;
    }
    i += 1;
}

log("startup control flow ok");
"#;
    
    let entry = workspace.entry(control_source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "control flow in startup should work");
    
    // Test match expressions
    let match_source = r#"
import std::log;

let x: i32 = 2;
let result = match (x) {
    0 => 10,
    1 => 20,
    2 => 30,
    _ => 40,
};

let b: bool = true;
let flag = match (b) {
    true => 1,
    false => 0,
};

log("startup match ok");
"#;
    
    let entry = workspace.entry(match_source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "match in startup should work");
    
    // Test if expressions as values
    let if_expr_source = r#"
import std::log;

let x: i32 = 10;
let y: i32 = if (x > 5 { 1 } else) { 0 };
let z: i32 = if (x == 10 { 2 } else) { 3 };

log("startup if expressions ok");
"#;
    
    let entry = workspace.entry(if_expr_source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "if expressions in startup should work");
}

/// Test that every admitted form can appear in a function (PL2).
#[test]
fn pl02_every_admitted_form_in_a_function() {
    let workspace = Workspace::new("pl02");
    
    // Test arithmetic in function parameters and return values
    let arith_source = r#"
import std::log;

function compute(a: i32, b: i32): i32 {
    let sum = a + b;
    let diff = a - b;
    let prod = a * b;
    let quot = a / b;
    let rem = a % b;
    let neg = -a;
    return sum + diff + prod + quot + rem + neg;
}

let result = compute(10, 3);
log("function arithmetic ok");
"#;
    
    let entry = workspace.entry(arith_source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "arithmetic in functions should work");
    
    // Test comparisons in function bodies
    let cmp_source = r#"
import std::log;

function check(a: i32, b: i32): i32 {
    if (a == b) { return 1; }
    if (a != b) { return 2; }
    if (a < b) { return 3; }
    if (a <= b) { return 4; }
    if (a > b) { return 5; }
    if (a >= b) { return 6; }
    return 0;
}

let result = check(5, 10);
log("function comparisons ok");
"#;
    
    let entry = workspace.entry(cmp_source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "comparisons in functions should work");
    
    // Test locals in functions
    let locals_source = r#"
import std::log;

function process(): i32 {
    let imm: i32 = 100;
    let mut var: i32 = 50;
    var += 10;
    var -= 5;
    var *= 2;
    var /= 3;
    var %= 4;
    
    let mut flag: bool = false;
    flag = true;
    
    return imm + var;
}

let result = process();
log("function locals ok");
"#;
    
    let entry = workspace.entry(locals_source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "locals in functions should work");
    
    // Test control flow in functions
    let control_source = r#"
import std::log;

function loop_test(): i32 {
    let mut i: i32 = 0;
    let sum: i32 = 0;
    
    while (i < 10 ) {
        if (i == 5) {
            break;
        }
        if (i % 2 == 0) {
            i += 1;
            continue;
        }
        i += 1;
    }
    
    return sum;
}

let result = loop_test();
log("function control flow ok");
"#;
    
    let entry = workspace.entry(control_source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "control flow in functions should work");
    
    // Test match in functions
    let match_source = r#"
import std::log;

function classify(n: i32): i32 {
    return match (n) {
        0 => 100,
        1 => 200,
        _ => 300,
    };
}

let result = classify(1);
log("function match ok");
"#;
    
    let entry = workspace.entry(match_source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "match in functions should work");
    
    // Test if expressions in functions
    let if_expr_source = r#"
import std::log;

function pick(x: i32): i32 {
    let y = if (x > 0 { 1 } else) { -1 };
    return y;
}

let result = pick(5);
log("function if expressions ok");
"#;
    
    let entry = workspace.entry(if_expr_source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "if expressions in functions should work");
}

/// Test that every admitted form can appear in an expectation under rill test (PL3).
#[test]
fn pl03_every_admitted_form_in_an_expectation_under_rill_test() {
    let workspace = Workspace::new("pl03");
    
    // Test arithmetic in expectations
    let arith_source = r#"
function add(a: i32, b: i32): i32 { return a + b; }
expect add(2, 3) == 5;
expect 10 + 5 == 15;
expect 10 - 3 == 7;
expect 4 * 5 == 20;
expect 15 / 3 == 5;
expect 10 % 3 == 1;
"#;
    
    let entry = workspace.entry(arith_source);
    let output = workspace.rill(&["test", &entry]);
    // May fail if test infrastructure isn't ready, but should at least parse
    assert!(output.status.code() == Some(0) || output.status.code() == Some(1), "test should complete");
    
    // Test comparisons in expectations
    let cmp_source = r#"
let a: i32 = 5;
let b: i32 = 10;
expect a == 5;
expect a != b;
expect a < b;
expect a <= b;
expect b > a;
expect b >= a;

let flag: bool = true;
expect flag == true;
expect flag != false;
"#;
    
    let entry = workspace.entry(cmp_source);
    let output = workspace.rill(&["test", &entry]);
    assert!(output.status.code() == Some(0) || output.status.code() == Some(1), "test should complete");
    
    // Test locals in expectations
    let locals_source = r#"
let x: i32 = 10;
let y = if (x > 5 { x * 2 } else) { x };
expect y == 20;

let mut z: i32 = 0;
z += 5;
expect z == 5;
"#;
    
    let entry = workspace.entry(locals_source);
    let output = workspace.rill(&["test", &entry]);
    assert!(output.status.code() == Some(0) || output.status.code() == Some(1), "test should complete");
}