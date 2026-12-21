#![cfg(feature = "llvm")]

use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Command, Output};

#[expect(
    dead_code,
    reason = "shared by every cli test target, each of which uses a subset"
)]
#[path = "support/mod.rs"]
mod support;

use support::{Installation, install_runtime_archive};

struct Workspace {
    rill: PathBuf,
    work: PathBuf,
    temporary: PathBuf,
    _installation: Installation,
}

impl Workspace {
    fn new(test: &str) -> Self {
        let installation = Installation::stage(&format!("rows-{test}"));
        install_runtime_archive(&installation.root);
        let rill = installation.root.join("bin/rill");
        let work = installation.root.join("work");
        let temporary = work.join("tmp");
        fs::create_dir_all(work.join("app")).unwrap();
        fs::create_dir_all(&temporary).unwrap();
        Self {
            rill,
            work,
            temporary,
            _installation: installation,
        }
    }

    fn entry(&self, name: &str, source: &str) -> String {
        let relative = format!("app/{name}");
        fs::write(self.work.join(&relative), source).unwrap();
        relative
    }

    fn identity(&self, entry: &str) -> String {
        fs::canonicalize(self.work.join(entry))
            .unwrap()
            .display()
            .to_string()
    }

    fn rill(&self, args: &[&str]) -> Output {
        let mut command = Command::new(&self.rill);
        command.args(args).current_dir(&self.work);
        command.env("TMPDIR", &self.temporary);
        rill_test_support::run_staged(&mut command).expect("run a staged executable")
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_runs_clean(workspace: &Workspace, name: &str, source: &str) {
    let entry = workspace.entry(&format!("{name}.rill"), source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "{source}{}", stderr(&output));
    assert_eq!(output.stdout, b"computed\n", "{source}{output:?}");
    assert!(output.stderr.is_empty(), "{source}{}", stderr(&output));
}

fn assert_expectations_pass(workspace: &Workspace, name: &str, source: &str) {
    let entry = workspace.entry(&format!("{name}.rill"), source);
    let identity = workspace.identity(&entry);
    let output = workspace.rill(&["test", &entry]);
    assert_eq!(output.status.code(), Some(0), "{source}{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{source}{output:?}");
    let expectations = source
        .lines()
        .filter(|line| line.starts_with("expect "))
        .count();
    let mut report = String::new();
    for line in 1..=source.lines().count() {
        if source
            .lines()
            .nth(line - 1)
            .is_some_and(|line| line.starts_with("expect "))
        {
            report.push_str(&format!("{identity}:{line}:8: pass\n"));
        }
    }
    report.push_str(&format!(
        "rill: {expectations} discovered, {expectations} evaluated, {expectations} passed, 0 failed\n"
    ));
    assert_eq!(stderr(&output), report, "{source}");
}

fn assert_runaway(workspace: &Workspace, name: &str, source: &str) {
    let entry = workspace.entry(&format!("{name}.rill"), source);
    let checked = workspace.rill(&["check", &entry]);
    assert_eq!(
        checked.status.code(),
        Some(0),
        "{source}{}",
        stderr(&checked)
    );
    assert!(checked.stdout.is_empty(), "{source}{checked:?}");
    let ran = workspace.rill(&["run", &entry]);
    assert!(!ran.status.success(), "{source}{ran:?}");
    assert!(ran.stdout.is_empty(), "{source}{ran:?}");
    let executable = workspace.work.join(name);
    let built = workspace.rill(&["build", &entry, "-o", executable.to_str().unwrap()]);
    assert_eq!(built.status.code(), Some(0), "{source}{}", stderr(&built));
    let exited = Command::new(&executable)
        .current_dir(&workspace.work)
        .output()
        .expect("run the built executable");
    assert!(exited.status.signal().is_some(), "{source}{exited:?}");
}

const IMPORT: &str = "import std::log;\n";
const SUM: &str =
    "function sum(n: i32): i32 { return match (n) { 0 => 0, _ => n + sum(n - 1) }; }\n";
const IS_EVEN: &str =
    "function is_even(n: i32): bool { return match (n) { 0 => true, _ => is_odd(n - 1) }; }\n";
const IS_ODD: &str =
    "function is_odd(n: i32): bool { return match (n) { 0 => false, _ => is_even(n - 1) }; }\n";
const FIB: &str = "function fib(n: i32): i32 { return match (n) { 0 => 0, 1 => 1, _ => fib(n - 1) + fib(n - 2) }; }\n";

#[test]
fn rc01_self_recursion_runs_in_startup_a_function_and_an_expectation() {
    let workspace = Workspace::new("rc01");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{IMPORT}{SUM}let r = sum(4);\nlet ok = r == 10i32;\nif (ok) {{ log(\"computed\"); }}\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{IMPORT}{SUM}function outer(): i32 {{ return sum(4) * 2i32; }}\nlet r = outer();\nlet ok = r == 20i32;\nif (ok) {{ log(\"computed\"); }}\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("{SUM}expect sum(4) == 10i32;\n"),
    );
}

#[test]
fn rc02_mutual_recursion_runs_in_startup_a_function_and_an_expectation() {
    let workspace = Workspace::new("rc02");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{IMPORT}{IS_EVEN}{IS_ODD}let r = is_even(4);\nif (r) {{ log(\"computed\"); }} else {{ log(\"odd\"); }}\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{IMPORT}{IS_EVEN}{IS_ODD}function outer(): bool {{ return is_even(4); }}\nlet r = outer();\nif (r) {{ log(\"computed\"); }} else {{ log(\"odd\"); }}\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("{IS_EVEN}{IS_ODD}expect is_even(4) == true;\nexpect is_odd(4) == false;\n"),
    );
}

#[test]
fn rc03_a_recursive_function_reached_from_an_expectation_runs() {
    let workspace = Workspace::new("rc03");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{IMPORT}{FIB}let r = fib(10);\nlet ok = r == 55i32;\nif (ok) {{ log(\"computed\"); }}\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{IMPORT}{FIB}function outer(): i32 {{ return fib(10) - 54i32; }}\nlet r = outer();\nlet ok = r == 1i32;\nif (ok) {{ log(\"computed\"); }}\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("{FIB}expect fib(10) == 55;\n"),
    );
}

#[test]
fn runaway_self_recursion_ends_by_a_signal_under_rill_run() {
    let workspace = Workspace::new("runaway-self");
    assert_runaway(
        &workspace,
        "runaway",
        "function spin(n: i32): i32 { return spin(n) + 1i32; }\nlet v = spin(1);\n",
    );
}

#[test]
fn runaway_grouped_self_recursion_ends_by_a_signal_under_rill_run() {
    let workspace = Workspace::new("runaway-grouped");
    assert_runaway(
        &workspace,
        "runaway",
        "function again(n: i32): i32 { return (((again(n)))); }\nlet v = again(1);\n",
    );
}

#[test]
fn runaway_mutual_recursion_ends_by_a_signal_under_rill_run() {
    let workspace = Workspace::new("runaway-mutual");
    assert_runaway(
        &workspace,
        "runaway",
        "function ping(n: i32): i32 { return pong(n) + 1i32; }\nfunction pong(n: i32): i32 { return ping(n) + 1i32; }\nlet v = ping(1);\n",
    );
}
