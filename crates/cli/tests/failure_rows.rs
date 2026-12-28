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
