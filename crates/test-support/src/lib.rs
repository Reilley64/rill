use std::{
    fs,
    io::{self, ErrorKind, Write},
    path::Path,
    process::{Child, Command, Output, Stdio},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;

const BUSY_ATTEMPTS: u32 = 5;
const SIGKILL: i32 = 9;
const KILLED_AT_LAUNCH: Duration = Duration::from_secs(1);

static LAUNCH: Mutex<()> = Mutex::new(());
static RETRIES: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Retry {
    Allow,
    Fail,
}

impl Retry {
    fn from_environment() -> Self {
        if std::env::var("CI").as_deref() == Ok("true") {
            Self::Fail
        } else {
            Self::Allow
        }
    }
}

/// The number of retries [`run_staged`] has made in this process.
pub fn staged_retries() -> usize {
    RETRIES.load(Ordering::SeqCst)
}

fn launch() -> MutexGuard<'static, ()> {
    LAUNCH
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Place the executable `from` at `to` so that `to` can be spawned at once.
///
/// The destination is a hard link, so no descriptor open for writing exists
/// and Linux cannot refuse the spawn with `ETXTBSY`. When the link fails (for
/// example across file systems) the executable is copied under the lock that
/// [`spawn_staged`] takes, which keeps every spawn made through this crate
/// out of the copy.
pub fn stage_executable(from: &Path, to: &Path) -> io::Result<()> {
    if fs::hard_link(from, to).is_ok() {
        return Ok(());
    }
    let _launch = launch();
    fs::copy(from, to).map(drop)
}

/// Stage this test binary at `to`. See [`stage_executable`].
pub fn stage_current_exe(to: &Path) -> io::Result<()> {
    stage_executable(&std::env::current_exe()?, to)
}

/// Spawn `command` with a null standard input and piped standard output and
/// standard error.
///
/// The spawn holds the lock that a fallback copy in [`stage_executable`]
/// holds, and is tried again a bounded number of times when the executable is
/// still busy.
pub fn spawn_staged(command: &mut Command) -> io::Result<Child> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut attempt = 1;
    loop {
        let result = {
            let _launch = launch();
            command.spawn()
        };
        match result {
            Err(error)
                if error.kind() == ErrorKind::ExecutableFileBusy && attempt < BUSY_ATTEMPTS =>
            {
                thread::sleep(Duration::from_millis(20 * u64::from(attempt)));
                attempt += 1;
            }
            result => return result,
        }
    }
}

/// Run `command` to completion and collect its output. See [`spawn_staged`].
///
/// A child that dies by `SIGKILL` in under one second with no standard output
/// and no standard error was killed by the host at launch, not by its own
/// work: it is run once more, after one line on standard error that names the
/// calling test, the program, the signal and the elapsed time of the first
/// attempt, and [`staged_retries`] counts the retry. Any other result is
/// returned at once, and there is never a second retry.
///
/// When the environment variable `CI` is `true`, a retry makes the calling
/// test panic once the second attempt has finished.
pub fn run_staged(command: &mut Command) -> io::Result<Output> {
    run(command, Retry::from_environment())
}

fn retry_line(thread: &str, program: &str, elapsed: Duration) -> String {
    format!(
        "rill-test-support: {thread}: child {program} killed by signal {SIGKILL} after {elapsed:?} with no output; running it once more"
    )
}

fn run(command: &mut Command, retry: Retry) -> io::Result<Output> {
    let started = Instant::now();
    let output = spawn_staged(command)?.wait_with_output()?;
    let elapsed = started.elapsed();
    if !killed_at_launch(&output, elapsed) {
        return Ok(output);
    }
    RETRIES.fetch_add(1, Ordering::SeqCst);
    let thread = thread::current();
    let program = Path::new(command.get_program()).display().to_string();
    let _ = writeln!(
        io::stderr(),
        "{}",
        retry_line(thread.name().unwrap_or("unnamed thread"), &program, elapsed)
    );
    let second = spawn_staged(command)?.wait_with_output()?;
    assert!(
        retry == Retry::Allow,
        "child {program} was killed by signal {SIGKILL} at launch and run again in CI; the second attempt ended with {:?}",
        second.status
    );
    Ok(second)
}

#[cfg(unix)]
fn killed_by_sigkill(output: &Output) -> bool {
    output.status.signal() == Some(SIGKILL)
}

#[cfg(not(unix))]
fn killed_by_sigkill(_: &Output) -> bool {
    false
}

fn killed_at_launch(output: &Output, elapsed: Duration) -> bool {
    killed_by_sigkill(output)
        && elapsed < KILLED_AT_LAUNCH
        && output.stdout.is_empty()
        && output.stderr.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    static COUNTING: Mutex<()> = Mutex::new(());

    fn counting() -> MutexGuard<'static, ()> {
        COUNTING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("rill-test-support-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn a_staged_current_exe_runs_at_once() {
        let root = scratch("run");
        let staged = root.join("probe");
        stage_current_exe(&staged).unwrap();
        let output = run_staged(Command::new(&staged).args(["--list"])).unwrap();
        assert!(output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("a_staged_current_exe_runs_at_once")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn on_macos_staging_is_not_a_hard_link() {
        use std::os::unix::fs::MetadataExt;
        let root = scratch("clone");
        let staged = root.join("probe");
        stage_current_exe(&staged).unwrap();
        let source = fs::metadata(std::env::current_exe().unwrap()).unwrap();
        let staged = fs::metadata(&staged).unwrap();
        assert_ne!(staged.ino(), source.ino());
        assert_eq!(staged.nlink(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn off_macos_staging_shares_the_inode_with_the_source() {
        use std::os::unix::fs::MetadataExt;
        let root = scratch("inode");
        let staged = root.join("probe");
        stage_current_exe(&staged).unwrap();
        let source = fs::metadata(std::env::current_exe().unwrap()).unwrap();
        assert_eq!(fs::metadata(&staged).unwrap().ino(), source.ino());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn concurrent_staging_and_spawning_never_sees_a_busy_executable() {
        let root = scratch("race");
        let threads: Vec<_> = (0..16)
            .map(|index| {
                let staged = root.join(format!("probe-{index}"));
                thread::spawn(move || {
                    for _ in 0..4 {
                        let _ = fs::remove_file(&staged);
                        stage_current_exe(&staged).unwrap();
                        let output = run_staged(Command::new(&staged).args(["--list"])).unwrap();
                        assert!(output.status.success());
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let _ = fs::remove_dir_all(&root);
    }

    fn attempts_under(root: &Path, script: &str, retry: Retry) -> io::Result<(Output, usize)> {
        let counter = root.join("attempts");
        let output = run(
            Command::new("sh")
                .arg("-c")
                .arg(format!("echo >> \"$0\"; {script}"))
                .arg(&counter),
            retry,
        )?;
        let count = fs::read_to_string(counter).unwrap().lines().count();
        Ok((output, count))
    }

    fn attempts(root: &Path, script: &str) -> (Output, usize) {
        attempts_under(root, script, Retry::Allow).unwrap()
    }

    #[test]
    fn a_fast_silent_sigkill_is_run_once_more_and_never_twice() {
        let _counting = counting();
        let before = staged_retries();
        let root = scratch("kill-fast");
        let (output, count) = attempts(&root, "kill -9 $$");
        assert_eq!(output.status.signal(), Some(SIGKILL));
        assert_eq!(count, 2);
        assert_eq!(staged_retries(), before + 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_fast_silent_sigkill_that_the_retry_survives_returns_the_second_run() {
        let _counting = counting();
        let before = staged_retries();
        let root = scratch("kill-once");
        let (output, count) = attempts(
            &root,
            "if [ \"$(wc -l < \"$0\")\" -lt 2 ]; then kill -9 $$; fi; echo done",
        );
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout), "done\n");
        assert_eq!(count, 2);
        assert_eq!(staged_retries(), before + 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_slow_sigkill_is_not_run_again() {
        let _counting = counting();
        let before = staged_retries();
        let root = scratch("kill-slow");
        let (output, count) = attempts(
            &root,
            "perl -e 'select(undef, undef, undef, 1.2)'; kill -9 $$",
        );
        assert_eq!(output.status.signal(), Some(SIGKILL));
        assert_eq!(count, 1);
        assert_eq!(staged_retries(), before);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_sigkill_with_output_is_not_run_again() {
        for script in ["echo out; kill -9 $$", "echo err >&2; kill -9 $$"] {
            let root = scratch("kill-output");
            let (output, count) = attempts(&root, script);
            assert_eq!(output.status.signal(), Some(SIGKILL));
            assert_eq!(count, 1, "{script}");
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn another_signal_and_a_nonzero_exit_are_not_run_again() {
        for (script, signal, code) in [("kill -11 $$", Some(11), None), ("exit 3", None, Some(3))] {
            let root = scratch("other");
            let (output, count) = attempts(&root, script);
            assert_eq!(output.status.signal(), signal, "{script}");
            assert_eq!(output.status.code(), code, "{script}");
            assert_eq!(count, 1, "{script}");
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn the_printed_line_names_the_thread_the_program_the_signal_and_the_elapsed_time() {
        let line = retry_line("a_test", "/tmp/staged/rill", Duration::from_millis(7));
        assert_eq!(
            line,
            "rill-test-support: a_test: child /tmp/staged/rill killed by signal 9 after 7ms with no output; running it once more"
        );
    }

    #[test]
    fn a_retry_in_ci_fails_the_calling_test_after_the_second_run() {
        let _counting = counting();
        let before = staged_retries();
        let root = scratch("kill-ci");
        let failure = catch_unwind(AssertUnwindSafe(|| {
            attempts_under(&root, "kill -9 $$", Retry::Fail)
        }))
        .expect_err("a retry in CI must fail the test");
        let message = failure
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default();
        assert!(
            message.contains("sh was killed by signal 9 at launch"),
            "{message}"
        );
        assert_eq!(
            fs::read_to_string(root.join("attempts"))
                .unwrap()
                .lines()
                .count(),
            2
        );
        assert_eq!(staged_retries(), before + 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_retry_that_survives_still_fails_the_calling_test_in_ci() {
        let _counting = counting();
        let root = scratch("kill-ci-once");
        let script = "if [ \"$(wc -l < \"$0\")\" -lt 2 ]; then kill -9 $$; fi; echo done";
        assert!(
            catch_unwind(AssertUnwindSafe(|| attempts_under(
                &root,
                script,
                Retry::Fail
            )))
            .is_err()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_result_that_is_not_retried_passes_in_ci() {
        let _counting = counting();
        let before = staged_retries();
        let root = scratch("ci-plain");
        let (output, count) = attempts_under(&root, "exit 3", Retry::Fail).unwrap();
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(count, 1);
        assert_eq!(staged_retries(), before);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_environment_selects_the_policy() {
        let ci = std::env::var("CI").as_deref() == Ok("true");
        assert_eq!(Retry::from_environment() == Retry::Fail, ci);
    }
}
