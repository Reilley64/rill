#![cfg(feature = "llvm")]

use std::fs;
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
        let installation = Installation::stage(&format!("bool-{test}"));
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

fn assert_runs(workspace: &Workspace, name: &str, source: &str, stdout: &[u8]) {
    let entry = workspace.entry(&format!("{name}.rill"), source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "{source}{}", stderr(&output));
    assert_eq!(output.stdout, stdout, "{source}{output:?}");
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

fn assert_failed_expectation(workspace: &Workspace, name: &str, source: &str) {
    let entry = workspace.entry(&format!("{name}.rill"), source);
    let identity = workspace.identity(&entry);
    let output = workspace.rill(&["test", &entry]);
    assert_eq!(output.status.code(), Some(1), "{source}{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{source}{output:?}");
    let line = source
        .lines()
        .position(|line| line.starts_with("expect "))
        .unwrap()
        + 1;
    let expression = source
        .lines()
        .nth(line - 1)
        .unwrap()
        .trim_start_matches("expect ")
        .trim_end_matches(';');
    let report = format!(
        "{identity}:{line}:8: fail: {expression}\nrill: 1 discovered, 1 evaluated, 0 passed, 1 failed\n"
    );
    assert_eq!(stderr(&output), report, "{source}");
}

const IMPORT: &str = "import std::log;\n";

#[test]
fn bl01_not_admits_a_local_a_call_and_a_comparison() {
    let workspace = Workspace::new("bl01");
    assert_runs(
        &workspace,
        "startup",
        &format!(
            "{IMPORT}function truth(): bool {{ return true; }}\nlet p: bool = false;\nlet n1: bool = !p;\nlet n2: bool = !truth();\nlet n3: bool = !(1i32 == 2i32);\nif (n1) {{ log(\"n1\"); }}\nif (n2) {{ log(\"n2\"); }}\nif (n3) {{ log(\"n3\"); }}\nlog(\"done\");\n"
        ),
        b"n1\nn3\ndone\n",
    );
    assert_runs(
        &workspace,
        "function",
        &format!(
            "{IMPORT}function truth(): bool {{ return true; }}\nfunction negate(b: bool): bool {{ return !b; }}\nlet r1: bool = negate(true);\nlet r2: bool = !truth();\nlet r3: bool = !(1i32 == 1i32);\nif (r1) {{ log(\"r1\"); }}\nif (!r2) {{ log(\"r2\"); }}\nif (r3) {{ log(\"r3\"); }} else {{ log(\"r3f\"); }}\nlog(\"done\");\n"
        ),
        b"r2\nr3f\ndone\n",
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!(
            "{IMPORT}function flag(): bool {{ return false; }}\nexpect !flag();\nexpect !(1i32 == 2i32);\n"
        ),
    );
}

#[test]
fn bl02_and_of_bool_operands_is_a_value() {
    let workspace = Workspace::new("bl02");
    assert_runs(
        &workspace,
        "startup",
        &format!(
            "{IMPORT}let p: bool = true;\nlet q: bool = false;\nlet c: bool = p && q;\nif (c) {{ log(\"and\"); }} else {{ log(\"not-and\"); }}\nlet d: bool = p && p;\nif (d) {{ log(\"d\"); }}\nlog(\"done\");\n"
        ),
        b"not-and\nd\ndone\n",
    );
    assert_runs(
        &workspace,
        "function",
        &format!(
            "{IMPORT}function conj(a: bool, b: bool): bool {{ return a && b; }}\nif (conj(true, true)) {{ log(\"tt\"); }}\nif (conj(true, false)) {{ log(\"tf\"); }} else {{ log(\"tff\"); }}\nlog(\"done\");\n"
        ),
        b"tt\ntff\ndone\n",
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!(
            "{IMPORT}function conj(a: bool, b: bool): bool {{ return a && b; }}\nexpect conj(true, true);\nexpect !(conj(true, false));\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation-direct",
        &format!(
            "{IMPORT}expect true && true;\nexpect (true && false) == false;\nexpect (false && true) == false;\nexpect (false && false) == false;\n"
        ),
    );
    assert_failed_expectation(
        &workspace,
        "expectation-false",
        &format!("{IMPORT}expect true && false;\n"),
    );
}

#[test]
fn bl03_and_skips_the_right_operand_when_the_left_decides() {
    let workspace = Workspace::new("bl03");
    assert_runs(
        &workspace,
        "startup-skip",
        &format!(
            "{IMPORT}function mark(): bool {{ log(\"right\"); return true; }}\nlet p: bool = false;\nif (p && mark()) {{ log(\"taken\"); }}\nlog(\"done\");\n"
        ),
        b"done\n",
    );
    assert_runs(
        &workspace,
        "startup-evaluates",
        &format!(
            "{IMPORT}function mark(): bool {{ log(\"right\"); return true; }}\nlet p: bool = true;\nif (p && mark()) {{ log(\"taken\"); }}\nlog(\"done\");\n"
        ),
        b"right\ntaken\ndone\n",
    );
    assert_runs(
        &workspace,
        "function",
        &format!(
            "{IMPORT}function mark(): bool {{ log(\"right\"); return true; }}\nfunction choose(p: bool): bool {{ return p && mark(); }}\nif (choose(false)) {{ log(\"f\"); }} else {{ log(\"ff\"); }}\nif (choose(true)) {{ log(\"t\"); }}\nlog(\"done\");\n"
        ),
        b"ff\nright\nt\ndone\n",
    );
    assert_failed_expectation(
        &workspace,
        "expectation",
        &format!(
            "{IMPORT}function skipped(): bool {{ return 1i32 / 0i32 == 0i32; }}\nexpect false && skipped();\n"
        ),
    );
}

#[test]
fn bl04_or_of_bool_operands_is_a_value() {
    let workspace = Workspace::new("bl04");
    assert_runs(
        &workspace,
        "startup",
        &format!(
            "{IMPORT}let p: bool = false;\nlet q: bool = true;\nlet c: bool = p || q;\nif (c) {{ log(\"or\"); }} else {{ log(\"not-or\"); }}\nlet d: bool = p || p;\nif (d) {{ log(\"d\"); }} else {{ log(\"nd\"); }}\nlog(\"done\");\n"
        ),
        b"or\nnd\ndone\n",
    );
    assert_runs(
        &workspace,
        "function",
        &format!(
            "{IMPORT}function disj(a: bool, b: bool): bool {{ return a || b; }}\nif (disj(false, true)) {{ log(\"ft\"); }}\nif (disj(false, false)) {{ log(\"ff\"); }} else {{ log(\"fff\"); }}\nlog(\"done\");\n"
        ),
        b"ft\nfff\ndone\n",
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!(
            "{IMPORT}function disj(a: bool, b: bool): bool {{ return a || b; }}\nexpect disj(false, true);\nexpect !(disj(false, false));\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation-direct",
        &format!(
            "{IMPORT}expect true || true;\nexpect (true || false) == true;\nexpect (false || true) == true;\nexpect (false || false) == false;\n"
        ),
    );
    assert_failed_expectation(
        &workspace,
        "expectation-false",
        &format!("{IMPORT}expect false || false;\n"),
    );
}

#[test]
fn bl05_or_skips_the_right_operand_when_the_left_decides() {
    let workspace = Workspace::new("bl05");
    assert_runs(
        &workspace,
        "startup-skip",
        &format!(
            "{IMPORT}function mark(): bool {{ log(\"right\"); return false; }}\nlet p: bool = true;\nif (p || mark()) {{ log(\"taken\"); }}\nlog(\"done\");\n"
        ),
        b"taken\ndone\n",
    );
    assert_runs(
        &workspace,
        "startup-evaluates",
        &format!(
            "{IMPORT}function mark(): bool {{ log(\"right\"); return true; }}\nlet p: bool = false;\nif (p || mark()) {{ log(\"taken\"); }}\nlog(\"done\");\n"
        ),
        b"right\ntaken\ndone\n",
    );
    assert_runs(
        &workspace,
        "function",
        &format!(
            "{IMPORT}function mark(): bool {{ log(\"right\"); return false; }}\nfunction choose(p: bool): bool {{ return p || mark(); }}\nif (choose(true)) {{ log(\"t\"); }}\nif (choose(false)) {{ log(\"f\"); }} else {{ log(\"ff\"); }}\nlog(\"done\");\n"
        ),
        b"t\nright\nff\ndone\n",
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!(
            "{IMPORT}function trapped(): bool {{ return 1i32 / 0i32 == 0i32; }}\nexpect true || trapped();\n"
        ),
    );
}

#[test]
fn tp10_a_trap_in_a_skipped_operand_or_an_untaken_branch_does_not_fire() {
    let workspace = Workspace::new("tp10");
    assert_runs(
        &workspace,
        "startup",
        &format!(
            "{IMPORT}function trapped(): bool {{ return 1i32 / 0i32 == 0i32; }}\nfunction boom(): void {{ let v = 1i32 / 0i32; }}\nlet p: bool = false;\nif (p && trapped()) {{ log(\"taken\"); }}\nif (false) {{ boom(); }}\nlog(\"done\");\n"
        ),
        b"done\n",
    );
    assert_runs(
        &workspace,
        "function",
        &format!(
            "{IMPORT}function trapped(): bool {{ return 1i32 / 0i32 == 0i32; }}\nfunction boom(): void {{ let v = 1i32 / 0i32; }}\nfunction guarded(p: bool): void {{ if (p && trapped()) {{ boom(); }} }}\nguarded(false);\nlog(\"done\");\n"
        ),
        b"done\n",
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!(
            "{IMPORT}function trapped(): bool {{ return 1i32 / 0i32 == 0i32; }}\nexpect (false && trapped()) == false;\n"
        ),
    );
}
