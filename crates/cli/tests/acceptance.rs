#![cfg(feature = "llvm")]

mod support;

use std::process::{Command, Output};
use support::{Installation, TARGET};

const PREFIX_VARIABLE: &str = "RILL_PROTOTYPES_PREFIX";
const ACCEPTANCE_SOURCE: &str = include_str!("../../../prototypes/01-basics.rill");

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
        let path = self.work.join("01-basics.rill");
        std::fs::write(&path, source).unwrap();
        path.display().to_string()
    }
}

#[test]
fn pr01_01_basics_runs_and_prints_hello_world() {
    let workspace = Workspace::new("pr01");
    let entry = workspace.entry(ACCEPTANCE_SOURCE);
    let output = workspace.rill(&["run", &entry]);
    
    assert_eq!(output.status.code(), Some(0), "rill run should exit 0");
    assert_eq!(output.stdout, b"hello world\n", "stdout should be 'hello world\\n'");
    assert!(output.stderr.is_empty(), "stderr should be empty");
}

#[test]
fn pr02_01_basics_tests_pass_under_rill_test() {
    let workspace = Workspace::new("pr02");
    let entry = workspace.entry(ACCEPTANCE_SOURCE);
    let output = workspace.rill(&["test", &entry]);
    
    // This test may fail if recursion (.156.9) has not landed yet
    assert_eq!(output.status.code(), Some(0), "rill test should exit 0");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("6 passed"), "should report 6 passes, got: {}", stdout);
    assert!(output.stderr.is_empty(), "stderr should be empty");
}

#[test]
fn pr02_01_basics_check_exits_zero() {
    let workspace = Workspace::new("pr02_check");
    let entry = workspace.entry(ACCEPTANCE_SOURCE);
    let output = workspace.rill(&["check", &entry]);
    
    // This test may fail if recursion (.156.9) has not landed yet
    assert_eq!(output.status.code(), Some(0), "rill check should exit 0");
}