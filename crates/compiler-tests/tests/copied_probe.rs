mod support;

use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::Duration;
use support::{describe_failure, run_copied_probe};

struct Staged(PathBuf);

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[test]
fn a_child_killed_by_a_signal_is_reported_with_the_signal_and_the_elapsed_time() {
    let message = describe_failure(
        Path::new("bin/probe"),
        ExitStatus::from_raw(9),
        Duration::from_millis(1500),
        "some stdout",
        "",
    );
    assert_eq!(
        message,
        "probe child bin/probe failed with signal 9, core dumped: false after 1.5s\nstdout:\nsome stdout\nstderr:\n"
    );
}

#[test]
fn a_child_that_exits_nonzero_is_reported_with_its_code_and_output() {
    let message = describe_failure(
        Path::new("bin/probe"),
        ExitStatus::from_raw(3 << 8),
        Duration::from_secs(2),
        "",
        "boom",
    );
    assert!(
        message.contains("failed with exit code 3 after 2s"),
        "{message}"
    );
    assert!(message.ends_with("stderr:\nboom"), "{message}");
}

#[test]
#[should_panic(expected = "failed with exit code 101")]
fn a_failing_copied_child_stops_the_test_with_its_exit_code() {
    let staged = Staged(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("copied-probe-{}", std::process::id())),
    );
    let _ = run_copied_probe(Command::new(&staged.0).arg("--no-such-flag"));
}
