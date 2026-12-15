use crate::{descriptor, entry_stack, panic_exit};
use std::ffi::{c_char, c_int};
use std::fmt::{self, Write as _};
use std::io::Write;

const CHANNEL: c_int = 3;
const U64_DIGITS: usize = u64::MAX.ilog10() as usize + 1;
const I32_WIDTH: usize = 1 + i32::MIN.unsigned_abs().ilog10() as usize + 1;
const HEADER: &str = "rill-test 1\n";
const LONGEST_RESULT: usize = "result ".len()
    + U64_DIGITS
    + " fail left i32 ".len()
    + I32_WIDTH
    + " right i32 ".len()
    + I32_WIDTH
    + "\n".len();
const LONGEST_SUMMARY: usize = "summary ".len() + U64_DIGITS + "\n".len();
const LONGEST_RECORD: usize = LONGEST_RESULT;
const POSIX_PIPE_BUF: usize = 512;
const _: () = assert!(
    HEADER.len() <= LONGEST_RECORD
        && LONGEST_SUMMARY <= LONGEST_RECORD
        && LONGEST_RECORD <= POSIX_PIPE_BUF
);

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
    send(Record::Header);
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
        let passed = expectation();
        send(Record::Result { index, passed });
    }
    send(Record::Summary { count });
}

enum Record {
    Header,
    Result { index: u64, passed: bool },
    Summary { count: u64 },
}

struct Line {
    bytes: [u8; LONGEST_RECORD],
    length: usize,
}

impl fmt::Write for Line {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self.length + text.len();
        self.bytes[self.length..end].copy_from_slice(text.as_bytes());
        self.length = end;
        Ok(())
    }
}

fn send(record: Record) {
    let mut line = Line {
        bytes: [0; LONGEST_RECORD],
        length: 0,
    };
    let _ = match record {
        Record::Header => line.write_str(HEADER),
        Record::Result { index, passed } => {
            let verdict = if passed { "pass" } else { "fail" };
            writeln!(line, "result {index} {verdict}")
        }
        Record::Summary { count } => writeln!(line, "summary {count}"),
    };
    if descriptor(CHANNEL)
        .write_all(&line.bytes[..line.length])
        .is_err()
    {
        panic_exit(b"test result channel is not writable");
    }
}
