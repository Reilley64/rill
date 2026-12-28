use std::ffi::c_int;
use std::io;
use std::mem;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::ptr;
use std::sync::Mutex;
use std::thread;

pub const SIGNAL_STATUS: u8 = 128;

struct State {
    scratch: Option<PathBuf>,
    child: Option<u32>,
    reporting: u32,
    received: Option<c_int>,
}

static STATE: Mutex<State> = Mutex::new(State {
    scratch: None,
    child: None,
    reporting: 0,
    received: None,
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn exit_on_signals() -> io::Result<()> {
    // SAFETY: `sigemptyset` and `sigaddset` initialise `set`, an all-zero `sigset_t` being a
    // valid place to build one, and `pthread_sigmask` reads it.
    let set = unsafe {
        let mut set: libc::sigset_t = mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        let status = libc::pthread_sigmask(libc::SIG_BLOCK, &set, ptr::null_mut());
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status));
        }
        set
    };
    thread::Builder::new().spawn(move || {
        loop {
            let mut signal: c_int = 0;
            // SAFETY: `set` is an initialised signal set and `signal` is writable.
            if unsafe { libc::sigwait(&set, &mut signal) } != 0 {
                continue;
            }
            if !matches!(signal, libc::SIGINT | libc::SIGTERM) {
                continue;
            }
            let mut state = state();
            if let Some(child) = state.child.and_then(|child| i32::try_from(child).ok()) {
                // SAFETY: `kill` takes a process id and a signal number and touches no memory.
                unsafe { libc::kill(child, signal) };
            }
            if state.reporting > 0 {
                state.received.get_or_insert(signal);
                continue;
            }
            if let Some(scratch) = &state.scratch {
                let _ = std::fs::remove_dir_all(scratch);
            }
            std::process::exit(i32::from(SIGNAL_STATUS) + signal);
        }
    })?;
    Ok(())
}

pub fn spawn(command: &mut Command) -> io::Result<Child> {
    unblock_signals(command);
    let mut state = state();
    let child = command.spawn()?;
    let pid = child.id();
    state.child = Some(pid);
    if let (Some(recorded), Some(signal)) = (i32::try_from(pid).ok(), state.received) {
        // SAFETY: `kill` takes a process id and a signal number and touches no memory.
        unsafe { libc::kill(recorded, signal) };
    }
    Ok(child)
}

pub fn clear_child() {
    state().child = None;
}

fn unblock_signals(command: &mut Command) -> &mut Command {
    // SAFETY: the closure runs between `fork` and `exec` and calls only `sigemptyset` and
    // `pthread_sigmask`, which are async-signal-safe and touch no memory but their own.
    unsafe {
        command.pre_exec(|| {
            let mut none: libc::sigset_t = mem::zeroed();
            libc::sigemptyset(&mut none);
            match libc::pthread_sigmask(libc::SIG_SETMASK, &none, ptr::null_mut()) {
                0 => Ok(()),
                status => Err(io::Error::from_raw_os_error(status)),
            }
        })
    }
}

pub fn create_scratch(mut create: impl FnMut() -> io::Result<PathBuf>) -> io::Result<PathBuf> {
    let mut state = state();
    let path = create()?;
    state.scratch = Some(path.clone());
    Ok(path)
}

pub fn remove_scratch(remove: impl FnOnce()) {
    let mut state = state();
    remove();
    state.scratch = None;
}

pub fn report_signals() {
    state().reporting += 1;
}

pub fn finish_reporting() -> Option<c_int> {
    let mut state = state();
    state.reporting = state.reporting.saturating_sub(1);
    if state.reporting == 0 {
        state.received.take()
    } else {
        state.received
    }
}
