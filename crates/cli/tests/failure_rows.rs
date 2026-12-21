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

impl Workspace {
    fn assert_failed(&self, name: &str, source: &str, operands: Option<&str>) {
        let entry = self.entry(&format!("{name}.rill"), source);
        let identity = self.identity(&entry);
        let expression = source
            .strip_prefix("expect ")
            .and_then(|rest| rest.strip_suffix(";\n"))
            .unwrap();
        let suffix = operands
            .map(|operands| format!("  {operands}\n"))
            .unwrap_or_default();
        let output = self.rill(&["test", &entry]);
        assert_eq!(output.status.code(), Some(1), "{source}{}", stderr(&output));
        assert!(output.stdout.is_empty(), "{source}{output:?}");
        assert_eq!(
            stderr(&output),
            format!(
                "{identity}:1:8: fail: {expression}\n{suffix}rill: 1 discovered, 1 evaluated, 0 passed, 1 failed\n"
            ),
            "{source}"
        );
    }
}

#[test]
fn fd01_i32_equal_reports_its_operands() {
    let workspace = Workspace::new("fd01");
    workspace.assert_failed(
        "equal",
        "expect 1i32 + 1i32 == 3i32;\n",
        Some("left 2, right 3"),
    );
}

#[test]
fn fd02_i32_not_equal_reports_its_operands() {
    let workspace = Workspace::new("fd02");
    workspace.assert_failed(
        "not_equal",
        "expect 2i32 != 2i32;\n",
        Some("left 2, right 2"),
    );
}

#[test]
fn fd03_i32_less_reports_its_operands() {
    let workspace = Workspace::new("fd03");
    workspace.assert_failed("less", "expect 2i32 < 1i32;\n", Some("left 2, right 1"));
}

#[test]
fn fd04_i32_less_equal_reports_its_operands() {
    let workspace = Workspace::new("fd04");
    workspace.assert_failed(
        "less_equal",
        "expect 2i32 <= 1i32;\n",
        Some("left 2, right 1"),
    );
}

#[test]
fn fd05_i32_greater_reports_its_operands() {
    let workspace = Workspace::new("fd05");
    workspace.assert_failed("greater", "expect 1i32 > 2i32;\n", Some("left 1, right 2"));
}

#[test]
fn fd06_i32_greater_equal_reports_its_operands() {
    let workspace = Workspace::new("fd06");
    workspace.assert_failed(
        "greater_equal",
        "expect 1i32 >= 2i32;\n",
        Some("left 1, right 2"),
    );
}

#[test]
fn fd07_bool_equal_reports_its_operands() {
    let workspace = Workspace::new("fd07");
    workspace.assert_failed(
        "bool_equal",
        "expect true == false;\n",
        Some("left true, right false"),
    );
}

#[test]
fn fd08_bool_not_equal_reports_its_operands() {
    let workspace = Workspace::new("fd08");
    workspace.assert_failed(
        "bool_not_equal",
        "expect true != true;\n",
        Some("left true, right true"),
    );
}

#[test]
fn fd09_a_grouped_comparison_reports_its_operands() {
    let workspace = Workspace::new("fd09");
    workspace.assert_failed(
        "grouped",
        "expect (1i32 + 1i32 == 3i32);\n",
        Some("left 2, right 3"),
    );
}

#[test]
fn fd10_a_non_comparison_reports_no_operands() {
    let workspace = Workspace::new("fd10");
    workspace.assert_failed("literal", "expect false;\n", None);
}

#[test]
fn fd11_jsonl_operand_observations_match_the_human_report() {
    let workspace = Workspace::new("fd11");
    let source = "expect 1i32 + 1i32 == 3i32;\nexpect true == false;\n";
    let entry = workspace.entry("both.rill", source);

    let human = workspace.rill(&["test", &entry]);
    assert_eq!(human.status.code(), Some(1), "{}", stderr(&human));
    let human = stderr(&human);
    assert!(human.contains("  left 2, right 3\n"), "{human}");
    assert!(human.contains("  left true, right false\n"), "{human}");

    let report =
        std::env::temp_dir().join(format!("rill-fd11-report-{}.jsonl", std::process::id()));
    let output = workspace.rill(&[
        "test",
        "--report-format",
        "jsonl",
        "--report-file",
        report.to_str().unwrap(),
        &entry,
    ]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let text = fs::read_to_string(&report).unwrap();
    let _ = fs::remove_file(&report);
    assert!(
        text.contains(r#""expression":"1i32 + 1i32","role":"left","status":"captured""#),
        "{text}"
    );
    assert!(text.contains(r#""type":"i32","rendered":"2""#), "{text}");
    assert!(
        text.contains(r#""expression":"3i32","role":"right""#),
        "{text}"
    );
    assert!(text.contains(r#""type":"i32","rendered":"3""#), "{text}");
    assert!(
        text.contains(r#""expression":"true","role":"left","status":"captured""#),
        "{text}"
    );
    assert!(
        text.contains(r#""type":"bool","rendered":"true""#),
        "{text}"
    );
    assert!(
        text.contains(r#""expression":"false","role":"right""#),
        "{text}"
    );
    assert!(
        text.contains(r#""type":"bool","rendered":"false""#),
        "{text}"
    );
}
