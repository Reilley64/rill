use std::{
    fs,
    io::{self, ErrorKind, Write},
    path::Path,
    process::{Child, Command, Output, Stdio},
    sync::{Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;

const BUSY_ATTEMPTS: u32 = 5;
const SIGKILL: i32 = 9;
const KILLED_AT_LAUNCH: Duration = Duration::from_secs(1);

static LAUNCH: Mutex<()> = Mutex::new(());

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
/// calling test, the signal and the elapsed time of the first attempt. Any
/// other result is returned at once, and there is never a second retry.
pub fn run_staged(command: &mut Command) -> io::Result<Output> {
    let started = Instant::now();
    let output = spawn_staged(command)?.wait_with_output()?;
    let elapsed = started.elapsed();
    if !killed_at_launch(&output, elapsed) {
        return Ok(output);
    }
    let thread = thread::current();
    let _ = writeln!(
        io::stderr(),
        "rill-test-support: {}: child {} killed by signal {SIGKILL} after {elapsed:?} with no output; running it once more",
        thread.name().unwrap_or("unnamed thread"),
        Path::new(command.get_program()).display()
    );
    spawn_staged(command)?.wait_with_output()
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

    #[test]
    fn staging_shares_the_inode_with_the_source() {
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

    fn attempts(root: &Path, script: &str) -> (Output, usize) {
        let counter = root.join("attempts");
        let output = run_staged(
            Command::new("sh")
                .arg("-c")
                .arg(format!("echo >> \"$0\"; {script}"))
                .arg(&counter),
        )
        .unwrap();
        let count = fs::read_to_string(counter).unwrap().lines().count();
        (output, count)
    }

    #[test]
    fn a_fast_silent_sigkill_is_run_once_more_and_never_twice() {
        let root = scratch("kill-fast");
        let (output, count) = attempts(&root, "kill -9 $$");
        assert_eq!(output.status.signal(), Some(SIGKILL));
        assert_eq!(count, 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_fast_silent_sigkill_that_the_retry_survives_returns_the_second_run() {
        let root = scratch("kill-once");
        let (output, count) = attempts(
            &root,
            "if [ \"$(wc -l < \"$0\")\" -lt 2 ]; then kill -9 $$; fi; echo done",
        );
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout), "done\n");
        assert_eq!(count, 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_slow_sigkill_is_not_run_again() {
        let root = scratch("kill-slow");
        let (output, count) = attempts(
            &root,
            "perl -e 'select(undef, undef, undef, 1.2)'; kill -9 $$",
        );
        assert_eq!(output.status.signal(), Some(SIGKILL));
        assert_eq!(count, 1);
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
}
