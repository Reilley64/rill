#![allow(
    dead_code,
    unused_imports,
    reason = "the module files are shared with the binary"
)]

#[path = "../src/interrupt.rs"]
mod interrupt;
#[path = "../src/scratch.rs"]
mod scratch;

use scratch::Scratch;
use std::fs;
use std::io;
use std::mem;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

static CALLS: AtomicUsize = AtomicUsize::new(0);

const HELPER: &str = "RILL_INTERRUPT_GAP_HELPER";
const PID_FILE: &str = "RILL_INTERRUPT_GAP_PID_FILE";

fn main() {
    if std::env::var_os(HELPER).is_some() {
        helper();
    }
    let tests: [(&str, fn()); 4] = [
        (
            "an_interrupt_during_the_spawn_gap_stops_the_program_and_exits_130_with_inherited_streams",
            || gap(libc::SIGINT, 130, false),
        ),
        (
            "an_interrupt_during_the_spawn_gap_stops_the_program_and_exits_130_with_piped_streams",
            || gap(libc::SIGINT, 130, true),
        ),
        (
            "a_termination_during_the_spawn_gap_stops_the_program_and_exits_143_with_inherited_streams",
            || gap(libc::SIGTERM, 143, false),
        ),
        (
            "a_termination_during_the_spawn_gap_stops_the_program_and_exits_143_with_piped_streams",
            || gap(libc::SIGTERM, 143, true),
        ),
    ];
    let mut failed = 0;
    for (name, test) in tests {
        if std::panic::catch_unwind(test).is_ok() {
            println!("test {name} ... ok");
        } else {
            failed += 1;
            println!("test {name} ... FAILED");
        }
    }
    if failed > 0 {
        std::process::exit(1);
    }
}

fn helper() -> ! {
    let spec = std::env::var(HELPER).unwrap();
    let mut parts = spec.split(':');
    let signal: i32 = parts.next().unwrap().parse().unwrap();
    let piped: bool = parts.next().unwrap() == "1";
    interrupt::exit_on_signals().unwrap();
    let scratch = Scratch::create().unwrap();
    let pid_file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(std::env::var_os(PID_FILE).unwrap())
        .unwrap();
    let descriptor = pid_file.as_raw_fd();
    let mut command = Command::new("/bin/sleep");
    command.arg("30");
    if piped {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
    }
    // SAFETY: the closure runs between `fork` and `exec` and calls only async-signal-safe functions.
    unsafe { command.pre_exec(move || gap_pre_exec(descriptor, signal)) };
    let mut child = interrupt::spawn(&mut command).unwrap();
    let status = if piped {
        child
            .wait_with_output()
            .map(|output| output.status)
            .unwrap()
    } else {
        child.wait().unwrap()
    };
    interrupt::clear_child();
    drop(pid_file);
    drop(scratch);
    let code = match (status.code(), status.signal()) {
        (Some(code), _) => code,
        (None, Some(signal)) => 128 + signal,
        (None, None) => 1,
    };
    std::process::exit(code);
}

fn gap_pre_exec(descriptor: RawFd, signal: i32) -> io::Result<()> {
    let pid = unsafe { libc::getpid() };
    let mut digits = [0u8; 16];
    let mut value = pid as u32;
    let mut index = digits.len();
    loop {
        index -= 1;
        digits[index] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    // SAFETY: `write` to a descriptor number is async-signal-safe.
    unsafe {
        libc::write(
            descriptor,
            digits[index..].as_ptr().cast(),
            digits.len() - index,
        )
    };
    // SAFETY: `write` to a descriptor number is async-signal-safe.
    unsafe { libc::write(descriptor, b"\n".as_ptr().cast(), 1) };
    let parent = unsafe { libc::getppid() };
    // SAFETY: `kill` takes a process id and a signal number and touches no memory.
    unsafe { libc::kill(parent, signal) };
    for _ in 0..300 {
        if unsafe { libc::getppid() } != parent {
            break;
        }
        let request = libc::timespec {
            tv_sec: 0,
            tv_nsec: 1_000_000,
        };
        // SAFETY: `nanosleep` takes two pointers and touches no shared memory.
        unsafe { libc::nanosleep(&request, std::ptr::null_mut()) };
    }
    let mut none: libc::sigset_t = unsafe { mem::zeroed() };
    // SAFETY: `sigemptyset` and `pthread_sigmask` initialise and read `none`, an all-zero
    // sigset_t being a valid place to build one.
    unsafe {
        libc::sigemptyset(&mut none);
        libc::pthread_sigmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
    }
    Ok(())
}

fn wait_until_gone(pid: i32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        // SAFETY: signal 0 only checks that the process id exists.
        let alive = unsafe { libc::kill(pid, 0) } == 0;
        if !alive {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::park_timeout(Duration::from_millis(10));
    }
}

fn gap(signal: i32, status: i32, piped: bool) {
    let root = std::env::temp_dir().join(format!(
        "rill-interrupt-gap-{}-{}",
        std::process::id(),
        CALLS.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    let temporary = root.join("tmp");
    fs::create_dir_all(&temporary).unwrap();
    let helper = root.join("helper");
    rill_test_support::stage_current_exe(&helper).unwrap();
    let pid_file = root.join("pid");
    let mut command = Command::new(&helper);
    command
        .env(HELPER, format!("{signal}:{}", usize::from(piped)))
        .env(PID_FILE, &pid_file)
        .env("TMPDIR", &temporary);
    let child = rill_test_support::spawn_staged(&mut command).expect("start the helper");
    let interrupted = Instant::now();
    let output = child.wait_with_output().unwrap();
    assert!(
        interrupted.elapsed() < Duration::from_secs(20),
        "the waiting program was not stopped"
    );
    assert_eq!(output.status.code(), Some(status), "{output:?}");
    let program: i32 = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(
        wait_until_gone(program),
        "the program survived the interrupted run as pid {program}"
    );
    assert_eq!(
        fs::read_dir(&temporary).unwrap().count(),
        0,
        "a scratch directory is left"
    );
    fs::remove_dir_all(&root).unwrap();
}
