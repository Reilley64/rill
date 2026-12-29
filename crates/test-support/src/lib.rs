use std::{
    fs,
    io::{self, ErrorKind},
    os::unix::process::{CommandExt, ExitStatusExt},
    path::Path,
    process::{Child, Command, ExitStatus, Output, Stdio},
    sync::{Mutex, MutexGuard},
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

const PARTIAL_OUTPUT_LIMIT: usize = 2_000;

fn kill_group(pid: u32) {
    // SAFETY: `pid` leads the process group this crate created for its own child; a missing
    // group is not an error and the signal needs no address.
    unsafe {
        libc::killpg(pid as libc::pid_t, libc::SIGKILL);
    };
}

struct ProcessGroup(Option<u32>);

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if let Some(pid) = self.0.take() {
            kill_group(pid);
            // SAFETY: the group kill has ended this crate's child; the blocking `waitpid`
            // reaps it, and a child already reaped is not an error worth failing on.
            unsafe { libc::waitpid(pid as libc::pid_t, std::ptr::null_mut(), 0) };
        }
    }
}

fn spawn_reader<R>(mut pipe: R) -> thread::JoinHandle<io::Result<Vec<u8>>>
where
    R: std::io::Read + Send + 'static,
{
    thread::spawn(move || {
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut pipe, &mut bytes)?;
        Ok(bytes)
    })
}

fn ended(pid: u32) -> io::Result<bool> {
    // SAFETY: `info` is a zeroed place, valid for the kernel to write its report into.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: `waitid` writes the report into `info` and reads only `pid`, this crate's own
    // child; `WNOWAIT` leaves the report for the reap below.
    let result = unsafe {
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if result == 0 {
        Ok(info.si_code != 0)
    } else {
        let error = io::Error::last_os_error();
        if error.kind() == ErrorKind::NotFound {
            Ok(true)
        } else {
            Err(error)
        }
    }
}

/// Run `command` in a process group of its own, reading both of its streams while it runs.
/// A program that outlives `limit`, or anything it starts in the same group, has the whole
/// group killed and is waited for, and the error names `program` and what it had written to
/// each stream, cut to the last 2,000 bytes of each. No process of the command
/// outlives the call on any way out. See [`PROGRAM_TIME_LIMIT`] for the committed limit.
pub fn run_staged_in_own_group(
    command: &mut Command,
    program: &str,
    limit: Duration,
) -> io::Result<Output> {
    command.process_group(0);
    let mut child = spawn_staged(command)?;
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
    let readers = vec![spawn_reader(stdout), spawn_reader(stderr)];
    let deadline = Instant::now() + limit;
    let mut timed_out = false;
    loop {
        if ended(pid)? {
            break;
        }
        if Instant::now() >= deadline {
            kill_group(pid);
            timed_out = true;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    kill_group(pid);
    let status = {
        let mut raw: libc::c_int = 0;
        // SAFETY: `waitpid` reaps this call's own child, a zombie or one the kill just
        // ended, and writes its exit status into `raw`.
        let seen = unsafe { libc::waitpid(pid as libc::pid_t, &mut raw, 0) };
        if seen == -1 {
            return Err(io::Error::last_os_error());
        }
        ExitStatus::from_raw(raw)
    };
    guard.0 = None;
    let mut streams: Vec<Vec<u8>> = Vec::new();
    for reader in readers {
        let bytes = match reader.join() {
            Ok(result) => result?,
            Err(_) => return Err(io::Error::other(format!("{program} lost a reader thread"))),
        };
        streams.push(bytes);
    }
    if timed_out {
        let kept = |bytes: &[u8]| {
            String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(PARTIAL_OUTPUT_LIMIT)..])
                .into_owned()
        };
        return Err(io::Error::other(format!(
            "{program} did not finish within {limit:?}; its process group was killed; \
             standard output: {:?}, standard error: {:?}",
            kept(&streams[0]),
            kept(&streams[1])
        )));
    }
    Ok(Output {
        status,
        stdout: streams.remove(0),
        stderr: streams.remove(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CALL_RETURNS_WITHIN: Duration = Duration::from_secs(120);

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
            format!("#!/bin/sh\necho \"$$\" > '{}'/self.pid\nsleep 240 &\necho $! > '{}'/child.pid\nwait\n", root.display(), root.display()),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let start = Instant::now();
        let error = run_staged_in_own_group(
            Command::new(&script).arg(root.as_os_str()),
            "never-finishes",
            Duration::from_secs(20),
        )
        .expect_err("the program runs until the limit");
        let elapsed = start.elapsed();
        assert!(
            elapsed < CALL_RETURNS_WITHIN,
            "the call took {elapsed:?} to return"
        );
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

    #[test]
    fn a_timeout_error_keeps_what_the_program_had_said() {
        use std::os::unix::fs::PermissionsExt;
        let root = scratch("timeout-output");
        let script = root.join("chatty.sh");
        fs::write(
            &script,
            "#!/bin/sh\necho out-head\nhead -c 3000 /dev/zero | tr '\\0' x\necho out-tail\n\
             echo err-head >&2\nhead -c 3000 /dev/zero | tr '\\0' x >&2\necho err-tail >&2\n\
             sleep 240\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let error = run_staged_in_own_group(
            &mut Command::new(&script),
            "chatty-hang",
            Duration::from_secs(20),
        )
        .expect_err("the program runs until the limit");
        let message = error.to_string();
        assert!(message.contains("out-tail"), "{message}");
        assert!(message.contains("err-tail"), "{message}");
        assert!(!message.contains("out-head"), "{message}");
        assert!(!message.contains("err-head"), "{message}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_background_child_holding_a_pipe_does_not_delay_the_call() {
        use std::os::unix::fs::PermissionsExt;
        let root = scratch("leftover");
        let script = root.join("leave.sh");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nsleep 240 &\necho \"$!\" > '{}'/child.pid\nexit 0\n",
                root.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let start = Instant::now();
        let output = run_staged_in_own_group(
            Command::new(&script).arg(root.as_os_str()),
            "leaves-a-child",
            Duration::from_secs(30),
        )
        .expect("the leader finishes at once");
        assert!(output.status.success(), "{output:?}");
        let elapsed = start.elapsed();
        assert!(
            elapsed < CALL_RETURNS_WITHIN,
            "the call waited for the background child after {elapsed:?}"
        );
        let child_pid = fs::read_to_string(root.join("child.pid"))
            .unwrap()
            .trim()
            .parse::<i32>()
            .unwrap();
        let gone = |pid: i32| {
            // SAFETY: the pid names this test's own background child; signal 0 only asks
            // whether the process exists.
            let result = unsafe { libc::kill(pid, 0) };
            result == -1
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && !gone(child_pid) {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(
            gone(child_pid),
            "the background child {child_pid} outlived the call"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
