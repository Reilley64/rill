#![cfg(feature = "llvm")]

use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[path = "support/mod.rs"]
mod support;

use support::{Installation, install_runtime_archive};

struct Workspace {
    rill: std::path::PathBuf,
    work: std::path::PathBuf,
    temporary: std::path::PathBuf,
    _installation: Installation,
}

impl Workspace {
    fn new(test: &str) -> Self {
        let installation = Installation::stage(&format!("tail-{test}"));
        install_runtime_archive(&installation.root);
        let rill = installation.root.join("bin/rill");
        let work = installation.root.join("work");
        let temporary = work.join("tmp");
        std::fs::create_dir_all(work.join("app")).unwrap();
        std::fs::create_dir_all(&temporary).unwrap();
        Self {
            rill,
            work,
            temporary,
            _installation: installation,
        }
    }

    fn entry(&self, name: &str, source: &str) -> String {
        let relative = format!("app/{name}");
        std::fs::write(self.work.join(&relative), source).unwrap();
        relative
    }

    fn rill(&self, args: &[&str]) -> std::process::Output {
        let mut command = Command::new(&self.rill);
        command.args(args).current_dir(&self.work);
        command.env("TMPDIR", &self.temporary);
        rill_test_support::run_staged(&mut command).expect("run a staged executable")
    }

    fn rill_with_stack(&self, stack_size: &str, entry: &str) -> std::process::Output {
        self.rill(&["run", "--stack-size", stack_size, entry])
    }
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn deep_self_calls_finish_on_64kib_stack() {
    let workspace = Workspace::new("deep");
    let programs = [
        (
            "scalars",
            "import std::log;\nfunction count(n: i32, acc: i32): i32 { if (n == 0i32) { return acc; } return count(n - 1i32, acc + 1i32); }\nlet r = count(10000000, 0);\nif (r == 10000000i32) { log(&\"ok\"); } else { log(&\"wrong\"); }\n",
        ),
        (
            "swap_args",
            "import std::log;\nfunction f(a: i32, b: i32, n: i32): i32 { if (n == 0i32) { return a * 10i32 + b; } return f(b, a, n - 1i32); }\nlet r = f(1, 2, 10000001);\nif (r == 21i32) { log(&\"ok\"); } else { log(&\"wrong\"); }\n",
        ),
        (
            "bool_and",
            "import std::log;\nfunction f(n: i32): bool { if (n == 0i32) { return true; } return n > 0i32 && f(n - 1i32); }\nlet r = f(10000000);\nif (r) { log(&\"ok\"); } else { log(&\"wrong\"); }\n",
        ),
        (
            "void",
            "import std::log;\nfunction f(n: i32): void { if (n == 0i32) { return; } f(n - 1i32); }\nf(10000000);\nlog(&\"done\");\n",
        ),
    ];

    for (name, source) in &programs {
        let entry = workspace.entry(&format!("{name}.rill"), source);
        let output = workspace.rill_with_stack("64KiB", &entry);
        let out = stdout(&output);
        let err = stderr(&output);
        assert!(
            out.contains("ok") || out.contains("done"),
            "{name}: expected success output, got stdout={out:?} stderr={err:?}"
        );
    }
}

#[test]
fn keeps_running_without_base_case() {
    let workspace = Workspace::new("keeps");
    let source = "import std::log;\nfunction forever(n: i32): i32 { if (n % 1000000 == 0i32) { log(&\"tick\"); } return forever(n + 1i32); }\nforever(0i32);\n";
    let entry = workspace.entry("keeps.rill", source);

    // Build the program first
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

    // Run it and read from stdout
    let mut child = Command::new(&executable)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the program");

    let stdout = child.stdout.take().expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut lines = 0;
    let start = Instant::now();
    let timeout = Duration::from_secs(120);

    // Read five lines
    loop {
        if start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            panic!("timed out after reading {lines} lines");
        }
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break, // EOF
            Ok(_) => {
                lines += 1;
                if lines >= 5 {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    // Kill the program and wait for it
    let _ = child.kill();
    let _ = child.wait();

    assert!(lines >= 5, "expected at least 5 lines, got {lines}");
}

#[test]
fn ineligible_form_overflows_at_depth() {
    let workspace = Workspace::new("overflow");
    // A function with a live owned local is not a self tail call
    let source = "import std::log;\nfunction f(n: i32): i32 { let t = \"alive\"; if (n == 0i32) { return 0; } return f(n - 1i32); }\nlet r = f(1000000);\nif (r == 0i32) { log(&\"ok\"); } else { log(&\"wrong\"); }\n";
    let entry = workspace.entry("overflow.rill", source);

    // Run with a small stack - should overflow
    let executable = workspace.work.join("overflow");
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

    let output = Command::new(&executable)
        .output()
        .expect("run the built executable");

    // Should die by signal (SIGSEGV or SIGBUS)
    use std::os::unix::process::ExitStatusExt;
    let signal = output.status.signal();
    assert!(
        signal.is_some(),
        "expected a signal death, got status: {:?}",
        output.status
    );
}
