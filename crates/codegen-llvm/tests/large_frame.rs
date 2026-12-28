mod support;

use compiler::analysis::AnalysisLimits;
use std::os::unix::process::ExitStatusExt;

const STRINGS: usize = 3500;
const SIZES: u64 = 32;

fn frame_source(strings: usize) -> String {
    let mut source = String::from("function f(n: i32): i32 {\n  if (n == 0i32) {\n");
    for index in 0..strings {
        source.push_str(&format!("  let s{index} = \"x\";\n"));
    }
    source.push_str("  }\n  return f(n) + 1i32;\n}\nlet r = f(1);\n");
    source
}

#[test]
fn a_frame_wider_than_the_guard_reports_an_overflow_at_every_stack_size() {
    // SAFETY: `sysconf` only reads a system constant.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    let base: u64 = 1024 * 1024;
    let sizes: Vec<u64> = (0..SIZES).map(|step| base + step * page).collect();
    let limits = AnalysisLimits {
        max_work: 256_000_000,
        max_entries: 64_000_000,
        max_depth: 64,
    };
    let Some(emitted) = support::emit_every(
        "a_frame_wider_than_the_guard_reports_an_overflow_at_every_stack_size",
        &frame_source(STRINGS),
        limits,
        &sizes,
    ) else {
        return;
    };
    let mut failures = Vec::new();
    for (index, size) in sizes.iter().enumerate() {
        let output = &emitted.runs[index];
        let expected = format!("fatal: stack overflow: the program's stack is {size} bytes\n");
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.stdout.is_empty()
            || output.status.signal() != Some(libc::SIGABRT)
            || stderr != expected
        {
            failures.push(format!(
                "stack {size}: status {:?}, stdout {} bytes, stderr {stderr:?}",
                output.status,
                output.stdout.len()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
