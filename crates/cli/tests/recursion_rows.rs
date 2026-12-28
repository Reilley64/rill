#![cfg(feature = "llvm")]

use std::fs;
use std::io::BufRead;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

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

fn assert_overflow_runaway(workspace: &Workspace, name: &str, source: &str) {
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
    assert_overflow_runaway(
        &workspace,
        "runaway",
        "function spin(n: i32): i32 { return spin(n) + 1i32; }\nlet v = spin(1);\n",
    );
}

#[test]
fn runaway_mutual_recursion_ends_by_a_signal_under_rill_run() {
    let workspace = Workspace::new("runaway-mutual");
    assert_overflow_runaway(
        &workspace,
        "runaway",
        "function ping(n: i32): i32 { return pong(n) + 1i32; }\nfunction pong(n: i32): i32 { return ping(n) + 1i32; }\nlet v = ping(1);\n",
    );
}

struct ChildGuard(std::process::Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn grouped_self_recursion_without_a_base_case_keeps_running() {
    let workspace = Workspace::new("keeps-grouped");
    let entry = workspace.entry(
        "keeps.rill",
        "import std::log;\nfunction forever(n: i32): i32 { if (n >= 999999i32) { log(&\"tick\"); return (((forever(0i32)))); } return (((forever(n + 1i32)))); }\nforever(0i32);\n",
    );
    let executable = workspace.work.join("keeps");
    let built = workspace.rill(&[
        "build",
        "--stack-size",
        "64KiB",
        &entry,
        "-o",
        executable.to_str().unwrap(),
    ]);
    assert_eq!(
        built.status.code(),
        Some(0),
        "build failed: {}",
        stderr(&built)
    );

    let mut child = Command::new(&executable)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the program");
    let stdout = child.stdout.take().expect("stdout");
    let guard = ChildGuard(child);

    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = std::io::BufReader::new(stdout);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => {
                    let _ = sender.send(false);
                    break;
                }
                Ok(_) => {
                    if sender.send(true).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let deadline = Instant::now() + Duration::from_secs(120);
    let mut lines = 0;
    while lines < 5 {
        let timeout = deadline.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(timeout) {
            Ok(true) => lines += 1,
            Ok(false) | Err(_) => break,
        }
    }
    drop(guard);

    assert!(
        lines >= 5,
        "a self tail call without a base case must keep logging; read {lines} lines"
    );
}
