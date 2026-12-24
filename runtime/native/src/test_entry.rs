use crate::{descriptor, entry_stack, panic_exit};
use std::ffi::{c_char, c_int};
use std::fmt::{self, Write as _};
use std::io::Write;
use std::sync::atomic::{AtomicI64, AtomicU8, Ordering};

const CHANNEL: c_int = 3;
const U64_DIGITS: usize = u64::MAX.ilog10() as usize + 1;
const I32_WIDTH: usize = 1 + i32::MIN.unsigned_abs().ilog10() as usize + 1;
const HEADER: &str = "rill-test 1\n";
const RESULT: &str = "result ";
const PASS: &str = " pass\n";
const FAIL: &str = " fail";
const FAIL_LEFT_I32: &str = " left i32 ";
const FAIL_RIGHT_I32: &str = " right i32 ";
const FAIL_LEFT_BOOL: &str = " left bool ";
const FAIL_RIGHT_BOOL: &str = " right bool ";
const SUMMARY: &str = "summary ";
const END: &str = "\n";
const BOOL_WIDTH: usize = "false".len();
const LONGEST_RESULT: usize = RESULT.len()
    + U64_DIGITS
    + FAIL.len()
    + FAIL_LEFT_I32.len()
    + I32_WIDTH
    + FAIL_RIGHT_I32.len()
    + I32_WIDTH
    + END.len();
const LONGEST_SUMMARY: usize = SUMMARY.len() + U64_DIGITS + END.len();
const LONGEST_RECORD: usize = LONGEST_RESULT;
const POSIX_PIPE_BUF: usize = 512;
const _: () = assert!(
    RESULT.len() + U64_DIGITS + PASS.len() <= LONGEST_RESULT
        && RESULT.len()
            + U64_DIGITS
            + FAIL.len()
            + FAIL_LEFT_BOOL.len()
            + BOOL_WIDTH
            + FAIL_RIGHT_BOOL.len()
            + BOOL_WIDTH
            + END.len()
            <= LONGEST_RESULT
        && HEADER.len() <= LONGEST_RECORD
        && LONGEST_SUMMARY <= LONGEST_RECORD
        && LONGEST_RECORD <= POSIX_PIPE_BUF
);

const LEFT: u32 = 0;
const RIGHT: u32 = 1;
const UNREPORTED: i64 = i64::MIN;
const I32_OPERAND: u8 = 0;
const BOOL_OPERAND: u8 = 1;
const UNREPORTED_OPERAND: u8 = u8::MAX;

static OPERANDS: [AtomicI64; 2] = [AtomicI64::new(UNREPORTED), AtomicI64::new(UNREPORTED)];
static OPERAND_TAGS: [AtomicU8; 2] = [
    AtomicU8::new(UNREPORTED_OPERAND),
    AtomicU8::new(UNREPORTED_OPERAND),
];

type Expectation = extern "C" fn() -> bool;

unsafe extern "C" {
    static rill_test_count: u64;
    static rill_tests: [Expectation; 0];
}

/// Ignores `SIGPIPE`, captures no arguments and no environment, and on the entry stack calls each
/// generated expectation once in order. It writes `rill-test 1` to file descriptor 3 first, one
/// `result <index> pass|fail` record after each expectation returns, then `summary <count>`, and
/// returns 0 whatever the results were. A `fail` record ends with ` left i32 <value> right i32
/// <value>` when the expectation reported two `i32` operands through [`rill_rt_test_operand_i32`]
/// and with ` left bool <true|false> right bool <true|false>` when it reported two `bool` operands
/// through [`rill_rt_test_operand_bool`]; a `pass` record and a `fail` record without both
/// operands have no suffix. It never calls `rill_startup` or `rill_startup_cleanup`.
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

/// Reports the i32 value of one operand of the top-level comparison of the expectation being
/// evaluated. `side` is 0 for the left operand and 1 for the right. Generated code calls it once
/// per side during the expectation's one evaluation, before the comparison. The runtime keeps the
/// values only until that expectation returns: it sends them with a `fail` record and drops them
/// otherwise. A `side` other than 0 or 1 is a panic.
#[unsafe(no_mangle)]
pub extern "C" fn rill_rt_test_operand_i32(side: u32, value: i32) {
    match side {
        LEFT | RIGHT => {
            OPERANDS[side as usize].store(i64::from(value), Ordering::Relaxed);
            OPERAND_TAGS[side as usize].store(I32_OPERAND, Ordering::Relaxed);
        }
        _ => panic_exit(b"test operand side out of range"),
    }
}

/// Reports the bool value of one operand of the top-level comparison of the expectation being
/// evaluated, with the same contract as [`rill_rt_test_operand_i32`].
#[unsafe(no_mangle)]
pub extern "C" fn rill_rt_test_operand_bool(side: u32, value: bool) {
    match side {
        LEFT | RIGHT => {
            OPERANDS[side as usize].store(i64::from(value), Ordering::Relaxed);
            OPERAND_TAGS[side as usize].store(BOOL_OPERAND, Ordering::Relaxed);
        }
        _ => panic_exit(b"test operand side out of range"),
    }
}

fn take_operands() -> Option<[(u8, i32); 2]> {
    let left = OPERANDS[LEFT as usize].swap(UNREPORTED, Ordering::Relaxed);
    let right = OPERANDS[RIGHT as usize].swap(UNREPORTED, Ordering::Relaxed);
    let left_tag = OPERAND_TAGS[LEFT as usize].swap(UNREPORTED_OPERAND, Ordering::Relaxed);
    let right_tag = OPERAND_TAGS[RIGHT as usize].swap(UNREPORTED_OPERAND, Ordering::Relaxed);
    Some([
        (left_tag, i32::try_from(left).ok()?),
        (right_tag, i32::try_from(right).ok()?),
    ])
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
        take_operands();
        let passed = expectation();
        let operands = take_operands();
        let verdict = if passed {
            Verdict::Pass
        } else {
            Verdict::Fail(operands)
        };
        send(Record::Result { index, verdict });
    }
    send(Record::Summary { count });
}

enum Verdict {
    Pass,
    Fail(Option<[(u8, i32); 2]>),
}

enum Record {
    Header,
    Result { index: u64, verdict: Verdict },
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

fn bool_word(value: i32) -> &'static str {
    if value == 0 { "false" } else { "true" }
}

fn send(record: Record) {
    let mut line = Line {
        bytes: [0; LONGEST_RECORD],
        length: 0,
    };
    let _ = match record {
        Record::Header => line.write_str(HEADER),
        Record::Result { index, verdict } => match verdict {
            Verdict::Pass => write!(line, "{RESULT}{index}{PASS}"),
            Verdict::Fail(None) => write!(line, "{RESULT}{index}{FAIL}{END}"),
            Verdict::Fail(Some(operands)) => {
                let mut result = write!(line, "{RESULT}{index}{FAIL}");
                for (side, (tag, value)) in [(LEFT, operands[0]), (RIGHT, operands[1])] {
                    result = result.and_then(|()| match (side, tag) {
                        (LEFT, BOOL_OPERAND) => {
                            write!(line, "{FAIL_LEFT_BOOL}{}", bool_word(value))
                        }
                        (RIGHT, BOOL_OPERAND) => {
                            write!(line, "{FAIL_RIGHT_BOOL}{}", bool_word(value))
                        }
                        (LEFT, _) => write!(line, "{FAIL_LEFT_I32}{value}"),
                        (RIGHT, _) => write!(line, "{FAIL_RIGHT_I32}{value}"),
                        _ => unreachable!("the sides are 0 and 1"),
                    });
                }
                result.and_then(|()| line.write_str(END))
            }
        },
        Record::Summary { count } => write!(line, "{SUMMARY}{count}{END}"),
    };
    if descriptor(CHANNEL)
        .write_all(&line.bytes[..line.length])
        .is_err()
    {
        panic_exit(b"test result channel is not writable");
    }
}
