use crate::{descriptor, entry_stack, panic_exit};
use std::ffi::{c_char, c_int};
use std::io::Write;

const CHANNEL: c_int = 3;

type Expectation = extern "C" fn() -> bool;

unsafe extern "C" {
    static rill_test_count: u64;
    static rill_tests: [Expectation; 0];
}

/// Ignores `SIGPIPE`, captures no arguments and no environment, and on the entry stack calls each
/// generated expectation once in order. It writes `rill-test 1` to file descriptor 3 first, one
/// `result <index> pass|fail` record after each expectation returns, then `summary <count>`, and
/// returns 0 whatever the results were. It never calls `rill_startup` or `rill_startup_cleanup`.
/// A record that cannot be written is a panic.
///
/// # Safety
///
/// Called once by the C runtime.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn main(_argc: c_int, _argv: *const *const c_char) -> c_int {
    // SAFETY: `signal` with `SIG_IGN` installs no Rust code as a handler.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    if let Err(message) = entry_stack::run_on_entry_stack(run_expectations) {
        panic_exit(message);
    }
    0
}

extern "C" fn run_expectations() {
    send(format_args!("rill-test 1\n"));
    // SAFETY: generated code defines the count and the array of that many functions.
    let count = unsafe { rill_test_count };
    for index in 0..count {
        let position = usize::try_from(index).unwrap_or_else(|_| panic_exit(b"index out of range"));
        // SAFETY: generated code defines `count` functions, and `position` is below it.
        let expectation = unsafe {
            *std::ptr::addr_of!(rill_tests)
                .cast::<Expectation>()
                .add(position)
        };
        let verdict = if expectation() { "pass" } else { "fail" };
        send(format_args!("result {index} {verdict}\n"));
    }
    send(format_args!("summary {count}\n"));
}

fn send(record: std::fmt::Arguments<'_>) {
    let mut line = [0u8; 64];
    let mut free = &mut line[..];
    if free.write_fmt(record).is_err() {
        panic_exit(b"test result channel is not writable");
    }
    let length = 64 - free.len();
    if descriptor(CHANNEL).write_all(&line[..length]).is_err() {
        panic_exit(b"test result channel is not writable");
    }
}
