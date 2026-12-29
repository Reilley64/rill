use std::{
    fs,
    io::{self, ErrorKind},
    os::unix::process::{CommandExt, ExitStatusExt},
    path::Path,
    process::{Child, Command, ExitStatus, Output, Stdio},
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

const BUSY_ATTEMPTS: u32 = 5;

static LAUNCH: Mutex<()> = Mutex::new(());

fn launch() -> MutexGuard<'static, ()> {
    LAUNCH
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Place the executable `from` at `to` so that `to` can be spawned at once.
pub fn stage_executable(from: &Path, to: &Path) -> io::Result<()> {
    if !cfg!(target_os = "macos") && fs::hard_link(from, to).is_ok() {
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
/// A child that the host kills is not run again: its status is returned as it is.
pub fn run_staged(command: &mut Command) -> io::Result<Output> {
    spawn_staged(command)?.wait_with_output()
}

/// The time limit for a test that runs a program which would never end if the rule under test
/// were wrong.
pub const PROGRAM_TIME_LIMIT: Duration = Duration::from_secs(120);

fn spawn_in_own_group(command: &mut Command) -> io::Result<Child> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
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

fn spawn_reader<R>(
    mut pipe: R,
    buffer: Arc<(Mutex<Vec<u8>>, Mutex<Vec<u8>>)>,
    index: usize,
) -> thread::JoinHandle<()>
where
    R: std::io::Read + Send + 'static,
{
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if std::io::Read::read_to_end(&mut pipe, &mut bytes).is_ok() {
            let slot = if index == 0 { &buffer.0 } else { &buffer.1 };
            *slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = bytes;
        }
    })
}

fn kill_group(pid: u32) {
    // SAFETY: `pid` leads the process group this crate created for its own child; a missing
    // group is not an error and the signal needs no address.
    unsafe {
        libc::killpg(pid as libc::pid_t, libc::SIGKILL);
    };
}

/// Kills the group when dropped, so a panic between spawn and reap leaves no process behind.
struct ProcessGroup(Option<u32>);

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if let Some(pid) = self.0.take() {
            kill_group(pid);
        }
    }
}

/// Run `command` in a process group of its own, reading both of its streams while it runs.
/// A program that outlives `limit`, or anything it starts in the same group, has the whole
/// group killed and is waited for, and the error names `program`. No process of the command
/// outlives the call on any way out. See [`PROGRAM_TIME_LIMIT`] for the committed limit.
pub fn run_staged_in_own_group(
    command: &mut Command,
    program: &str,
    limit: Duration,
) -> io::Result<Output> {
    let mut child = spawn_in_own_group(command)?;
    let pid = child.id();
    let mut guard = ProcessGroup(Some(pid));
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no standard output to read"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| io::Error::other("no standard error to read"))?;
    let collected = Arc::new((Mutex::new(Vec::new()), Mutex::new(Vec::new())));
    let readers = vec![
        spawn_reader(stdout, Arc::clone(&collected), 0),
        spawn_reader(stderr, Arc::clone(&collected), 1),
    ];
    let deadline = Instant::now() + limit;
    let mut timed_out = false;
    let status = loop {
        let mut raw: libc::c_int = 0;
        // SAFETY: `waitpid` reports only on `pid`, this call's own child, and writes the exit
        // status into `raw`; `WNOHANG` keeps the call from waiting.
        let seen = unsafe { libc::waitpid(pid as libc::pid_t, &mut raw, libc::WNOHANG) };
        if seen == pid as libc::pid_t {
            break ExitStatus::from_raw(raw);
        }
        if seen == -1 {
            return Err(io::Error::last_os_error());
        }
        if Instant::now() >= deadline {
            kill_group(pid);
            timed_out = true;
            // SAFETY: the group kill has ended the child; this blocking `waitpid` reaps it.
            let raw = unsafe { libc::waitpid(pid as libc::pid_t, &mut raw, 0) };
            if raw == -1 {
                return Err(io::Error::last_os_error());
            }
            break ExitStatus::from_raw(raw);
        }
        thread::sleep(Duration::from_millis(10));
    };
    guard.0 = None;
    for reader in readers {
        if reader.join().is_err() {
            return Err(io::Error::other(format!("{program} lost a reader thread")));
        }
    }
    let (out, err) = &*collected;
    let out = out
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let err = err
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    if timed_out {
        return Err(io::Error::other(format!(
            "{program} did not finish within {limit:?}; its process group was killed"
        )));
    }
    Ok(Output {
        status,
        stdout: out,
        stderr: err,
    })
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

    #[test]
    fn a_finished_program_is_read_whole() {
        let output = run_staged_in_own_group(
            Command::new("/bin/sh").args(["-c", "echo out; echo err >&2"]),
            "echo-both",
            PROGRAM_TIME_LIMIT,
        )
        .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, b"out\n", "{output:?}");
        assert_eq!(output.stderr, b"err\n", "{output:?}");
    }

    #[test]
    fn a_program_that_never_finishes_is_killed_with_its_group() {
        use std::os::unix::fs::PermissionsExt;
        let root = scratch("group-kill");
        let script = root.join("never.sh");
        fs::write(
            &script,
            format!("#!/bin/sh\necho \"$$\" > '{}'/self.pid\nsleep 30 &\necho $! > '{}'/child.pid\nwait\n", root.display(), root.display()),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let error = run_staged_in_own_group(
            Command::new(&script).arg(root.as_os_str()),
            "never-finishes",
            Duration::from_secs(2),
        )
        .expect_err("the program runs until the limit");
        let message = error.to_string();
        assert!(message.contains("never-finishes"), "{message}");
        let read_pid = |name: &str| {
            fs::read_to_string(root.join(name))
                .unwrap()
                .trim()
                .parse::<i32>()
                .unwrap()
        };
        let self_pid = read_pid("self.pid");
        let child_pid = read_pid("child.pid");
        let gone = |pid: i32| {
            // SAFETY: the pids name this test's own shell and its own sleep; signal 0 only
            // asks whether the process exists.
            let result = unsafe { libc::kill(pid, 0) };
            result == -1
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && !(gone(self_pid) && gone(child_pid)) {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(
            gone(self_pid) && gone(child_pid),
            "the group kill left {self_pid} or {child_pid} behind"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
