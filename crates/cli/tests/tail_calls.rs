#![cfg(feature = "llvm")]

use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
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
        let installation = Installation::stage(&format!("tail-{test}"));
        install_runtime_archive(&installation.root);
        let rill = installation.root.join("bin/rill");
        let work = installation.root.join("work");
        let temporary = work.join("tmp");
        fs::create_dir_all(work.join("app")).unwrap();
        std::fs::create_dir_all(&temporary).unwrap();
        Self {
            rill,
            work,
            temporary,
            _installation: installation,
        }
    }

    fn rill(&self, args: &[&str]) -> Output {
        let mut command = Command::new(&self.rill);
        command.args(args).current_dir(&self.work);
        command.env("TMPDIR", &self.temporary);
        rill_test_support::run_staged(&mut command).expect("run a staged executable")
    }

    fn build(&self, name: &str, source: &Path) -> PathBuf {
        let executable = self.work.join(name);
        let built = self.rill(&[
            "build",
            "--stack-size",
            "64KiB",
            source.to_str().unwrap(),
            "-o",
            executable.to_str().unwrap(),
        ]);
        assert_eq!(
            built.status.code(),
            Some(0),
            "{name}: build failed: {}",
            stderr(&built)
        );
        executable
    }

    fn run(&self, executable: &Path) -> Output {
        Command::new(executable)
            .current_dir(&self.work)
            .output()
            .expect("run the built executable")
    }
}

fn ui_tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/ui/tail_calls")
}

fn deep_tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/deep")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

const ELIGIBLE: &[&str] = &[
    "eligible_aggregate",
    "eligible_bool_and",
    "eligible_forward_let",
    "eligible_generic",
    "eligible_if_else",
    "eligible_if_expr",
    "eligible_literal_arg",
    "eligible_many_params",
    "eligible_match",
    "eligible_mut_string",
    "eligible_nested",
    "eligible_scalars",
    "eligible_strings",
    "eligible_swap_args",
    "eligible_views",
    "eligible_void",
    "eligible_void_return",
    "eligible_while",
];

const INELIGIBLE: &[&str] = &[
    "ineligible_after_call",
    "ineligible_borrow_local",
    "ineligible_call_then_return",
    "ineligible_generic_two",
    "ineligible_loop_work",
    "ineligible_owned_local",
    "ineligible_unmoved_param",
];

#[test]
fn deep_self_calls_finish_on_64kib_stack() {
    let workspace = Workspace::new("deep");
    for name in ELIGIBLE {
        let source = ui_tree().join(format!("{name}.rill"));
        let expected = fs::read_to_string(ui_tree().join(format!("{name}.run.stdout")))
            .unwrap_or_else(|error| panic!("{name}: no recorded output: {error}"));
        let executable = workspace.build(name, &source);
        let output = workspace.run(&executable);
        assert_eq!(output.status.code(), Some(0), "{name}: {}", stderr(&output));
        assert_eq!(stdout(&output), expected, "{name}");
        assert!(stderr(&output).is_empty(), "{name}: {}", stderr(&output));
    }
}

#[test]
fn ineligible_form_overflows_at_depth() {
    let workspace = Workspace::new("overflow");
    for name in INELIGIBLE {
        let source = deep_tree().join(format!("{name}.rill"));
        let executable = workspace.build(name, &source);
        let output = workspace.run(&executable);
        let signal = output.status.signal();
        assert!(
            signal == Some(libc::SIGSEGV as i32)
                || signal == Some(libc::SIGBUS as i32)
                || signal == Some(libc::SIGABRT as i32),
            "{name}: expected a stack-overflow signal, got {signal:?} status {:?}",
            output.status
        );
        assert!(
            output.stdout.is_empty(),
            "{name}: the program finished its output: {:?}",
            stdout(&output)
        );
    }
}
