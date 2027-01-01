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

const LONG: &str = "a string that is long enough to be on the heap for sure";

fn grow_source(record: bool, count: usize) -> String {
    let mut source = String::from("import std::log;\n");
    if record {
        source.push_str("type R = { s: string; n: i32; };\n");
    }
    source.push_str("function eat(s: string): i32 { return 1i32; }\n");
    if record {
        source.push_str("function take(r: R): i32 { return r.n; }\n");
    }
    let params: Vec<String> = (0..count).map(|i| format!("b{i}: bool")).collect();
    source.push_str(&format!("function f({}): i32 {{\n", params.join(", ")));
    for i in 0..count {
        if record {
            source.push_str(&format!("let r{i} = R {{ s: \"{LONG}\", n: 1i32 }};\n"));
        } else {
            source.push_str(&format!("let r{i} = \"{LONG}\";\n"));
        }
    }
    for i in 0..count {
        if record {
            source.push_str(&format!("if (b{i}) {{ let q{i} = take(r{i}); }}\n"));
        } else {
            source.push_str(&format!("if (b{i}) {{ let q{i} = eat(r{i}); }}\n"));
        }
    }
    source.push_str("return 1i32;\n}\n");
    let args: Vec<String> = (0..count)
        .map(|i| if i % 2 == 1 { "true" } else { "false" })
        .map(String::from)
        .collect();
    source.push_str(&format!(
        "if (f({}) == 1i32) {{ log(\"ran\"); }}\n",
        args.join(", ")
    ));
    source
}

fn run_grow(record: bool, count: usize) -> Output {
    let test = format!(
        "move_limit_{}_{}",
        if record { "record" } else { "string" },
        count
    );
    let installation = Installation::stage(&test);
    support::install_runtime_archive(&installation.root);
    let entry = installation.root.join("app/main.rill");
    fs::write(&entry, grow_source(record, count)).unwrap();
    installation.rill(&["run", entry.to_str().unwrap()])
}

#[test]
fn the_conditional_move_limit_is_seven_pass_and_eight_stop_for_strings() {
    let seven = run_grow(false, 7);
    assert_eq!(seven.status.code(), Some(0), "seven string moves run");
    let eight = run_grow(false, 8);
    assert_eq!(
        eight.status.code(),
        Some(3),
        "eight string moves stop with exit 3"
    );
}

#[test]
fn the_conditional_move_limit_is_seven_pass_and_eight_stop_for_records() {
    let seven = run_grow(true, 7);
    assert_eq!(seven.status.code(), Some(0), "seven record moves run");
    let eight = run_grow(true, 8);
    assert_eq!(
        eight.status.code(),
        Some(3),
        "eight record moves stop with exit 3"
    );
}

fn grow_source_enum(count: usize) -> String {
    let mut source = String::from("import std::log;\nenum V { Text(string), None }\n");
    source.push_str("function take(v: V): i32 { return 1i32; }\n");
    let params: Vec<String> = (0..count).map(|i| format!("b{i}: bool")).collect();
    source.push_str(&format!("function f({}): i32 {{\n", params.join(", ")));
    for i in 0..count {
        source.push_str(&format!("let r{i} = V.Text(\"{LONG}\");\n"));
    }
    for i in 0..count {
        source.push_str(&format!("if (b{i}) {{ let q{i} = take(r{i}); }}\n"));
    }
    source.push_str("return 1i32;\n}\n");
    let args: Vec<String> = (0..count)
        .map(|i| if i % 2 == 1 { "true" } else { "false" })
        .map(String::from)
        .collect();
    source.push_str(&format!(
        "if (f({}) == 1i32) {{ log(\"ran\"); }}\n",
        args.join(", ")
    ));
    source
}

fn run_grow_enum(count: usize) -> Output {
    let test = format!("move_limit_enum_{count}");
    let installation = Installation::stage(&test);
    support::install_runtime_archive(&installation.root);
    let entry = installation.root.join("app/main.rill");
    fs::write(&entry, grow_source_enum(count)).unwrap();
    installation.rill(&["run", entry.to_str().unwrap()])
}

#[test]
fn the_conditional_move_limit_is_seven_pass_and_eight_stop_for_enums() {
    let seven = run_grow_enum(7);
    assert_eq!(seven.status.code(), Some(0), "seven enum moves run");
    let eight = run_grow_enum(8);
    assert_eq!(
        eight.status.code(),
        Some(3),
        "eight enum moves stop with exit 3"
    );
}
