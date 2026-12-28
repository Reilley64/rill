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

fn assert_runaway(workspace: &Workspace, name: &str, source: &str) {
    assert_runaway_strict(workspace, name, source);
}

fn assert_runaway_loose(workspace: &Workspace, name: &str, source: &str) {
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

fn assert_runaway_strict(workspace: &Workspace, name: &str, source: &str) {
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
    let expected_line = "fatal: stack overflow: the program's stack is 8388608 bytes\n";
    assert_eq!(stderr(&ran), expected_line, "{source}{ran:?}");
    assert_eq!(ran.status.code(), Some(134), "{source}{ran:?}");
    let executable = workspace.work.join(name);
    let built = workspace.rill(&["build", &entry, "-o", executable.to_str().unwrap()]);
    assert_eq!(built.status.code(), Some(0), "{source}{}", stderr(&built));
    let exited = Command::new(&executable)
        .current_dir(&workspace.work)
        .output()
        .expect("run the built executable");
    assert!(exited.status.signal().is_some(), "{source}{exited:?}");
    assert_eq!(
        exited.status.signal(),
        Some(libc::SIGABRT),
        "{source}{exited:?}"
    );
    assert_eq!(stderr(&exited), expected_line, "{source}{exited:?}");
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
    assert_runaway_loose(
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
