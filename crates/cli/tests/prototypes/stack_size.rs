use super::{ACCEPTANCE, HELLO, Workspace, stderr};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Command, Output};

const DEPTH_FN: &str =
    "function depth(n: i32): i32 { return match (n) { 0 => 0, _ => 1 + depth(n - 1) }; }\n";
const LOGGING: &str = "import std::log;\nlog(\"logged\");\n";
const PANICKING: &str = "import std::panic;\npanic(\"x\");\n";

fn run_source(depth: u32) -> String {
    format!(
        "import std::log;\n{DEPTH_FN}let v = depth({depth});\nif (v == {depth}) {{ log(\"deep\"); }}\n"
    )
}

fn test_source(depth: u32) -> String {
    format!("{DEPTH_FN}expect depth({depth}) == {depth};\n")
}

#[derive(Clone, Copy)]
enum Shape {
    Executable,
    Run,
    Test,
}

fn assert_overflow(output: &Output, shape: Shape) {
    let status = output.status;
    match shape {
        Shape::Executable => {
            assert!(output.stdout.is_empty(), "no finished output: {output:?}");
            let signal = status.signal().unwrap_or_else(|| {
                panic!("a built executable dies by a signal, not a code: {output:?}")
            });
            // With the overflow handler, a stack overflow dies by SIGABRT after printing the line.
            assert_eq!(
                signal,
                libc::SIGABRT,
                "SIGABRT only, got {signal}: {output:?}"
            );
            assert!(status.code().is_none(), "{output:?}");
            // The overflow line appears on stderr.
            let stderr_text = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr_text.contains("fatal: stack overflow:"),
                "expected overflow line, got: {stderr_text}"
            );
        }
        Shape::Run => {
            assert!(output.stdout.is_empty(), "no finished output: {output:?}");
            let code = status
                .code()
                .unwrap_or_else(|| panic!("rill run exits with a code: {output:?}"));
            // SIGABRT is signal 6, so the exit code is 128 + 6 = 134.
            assert_eq!(
                code,
                128 + libc::SIGABRT,
                "an overflow exit only (134), got {code}: {output:?}"
            );
            // The overflow line appears on stderr.
            let stderr_text = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr_text.contains("fatal: stack overflow:"),
                "expected overflow line, got: {stderr_text}"
            );
        }
        Shape::Test => {
            assert!(output.stdout.is_empty(), "no finished output: {output:?}");
            let report = stderr(output);
            // The overflow line appears above the "ended early" line.
            assert!(
                report.contains("fatal: stack overflow:"),
                "expected overflow line, got: {report}"
            );
            assert!(report.contains("ended early"), "{report}");
            assert!(
                report.contains("a signal ended the test program"),
                "{report}"
            );
            assert_eq!(status.code(), Some(1), "{output:?}");
        }
    }
}

fn assert_finished(output: &Output) {
    assert_eq!(output.stdout, b"deep\n", "{}", stderr(output));
    assert_eq!(output.status.code(), Some(0), "{output:?}");
}

fn build(workspace: &Workspace, entry: &str, size: Option<&str>, name: &str) -> PathBuf {
    let executable = workspace.work.join(name);
    let path = executable
        .to_str()
        .expect("a usable output path")
        .to_owned();
    let mut args: Vec<&str> = vec!["build"];
    if let Some(size) = size {
        args.extend(["--stack-size", size]);
    }
    args.extend([entry, "-o", path.as_str()]);
    let built = workspace.rill(&args);
    assert_eq!(built.status.code(), Some(0), "{}", stderr(&built));
    executable
}

#[test]
fn depth_5000_overflows_a_small_stack_and_fits_the_default() {
    let workspace = Workspace::new("stack-5k");
    let entry = workspace.entry("deep5k.rill", &run_source(5000));
    let test_entry = workspace.entry("deep5k_test.rill", &test_source(5000));

    assert_overflow(
        &workspace.rill(&["run", "--stack-size", "64KiB", &entry]),
        Shape::Run,
    );
    assert_finished(&workspace.rill(&["run", &entry]));

    assert_overflow(
        &workspace.rill(&["test", "--stack-size", "64KiB", &test_entry]),
        Shape::Test,
    );
    let passed = workspace.rill(&["test", &test_entry]);
    assert_eq!(passed.status.code(), Some(0), "{}", stderr(&passed));
    assert!(stderr(&passed).contains("1 passed"), "{}", stderr(&passed));

    let overflowed = build(&workspace, &entry, Some("64KiB"), "deep5k-64k");
    let output = Command::new(&overflowed)
        .current_dir(&workspace.work)
        .output()
        .unwrap();
    assert_overflow(&output, Shape::Executable);

    let finished = build(&workspace, &entry, None, "deep5k-default");
    let output = Command::new(&finished)
        .current_dir(&workspace.work)
        .output()
        .unwrap();
    assert_finished(&output);
}

#[test]
fn depth_1000000_overflows_the_default_and_fits_a_large_stack() {
    let workspace = Workspace::new("stack-1m");
    let entry = workspace.entry("deep1m.rill", &run_source(1_000_000));
    let test_entry = workspace.entry("deep1m_test.rill", &test_source(1_000_000));

    assert_overflow(&workspace.rill(&["run", &entry]), Shape::Run);
    assert_finished(&workspace.rill(&["run", "--stack-size", "256MiB", &entry]));

    assert_overflow(&workspace.rill(&["test", &test_entry]), Shape::Test);
    let big = workspace.rill(&["test", "--stack-size", "256MiB", &test_entry]);
    assert_eq!(big.status.code(), Some(0), "{}", stderr(&big));
    assert!(stderr(&big).contains("1 passed"), "{}", stderr(&big));

    let overflowed = build(&workspace, &entry, None, "deep1m-default");
    let output = Command::new(&overflowed)
        .current_dir(&workspace.work)
        .output()
        .unwrap();
    assert_overflow(&output, Shape::Executable);

    let finished = build(&workspace, &entry, Some("256MiB"), "deep1m-256m");
    let output = Command::new(&finished)
        .current_dir(&workspace.work)
        .output()
        .unwrap();
    assert_finished(&output);
}

#[test]
fn the_size_limits_run_a_logging_and_a_panicking_program() {
    let workspace = Workspace::new("stack-limits");
    let log_entry = workspace.entry("log.rill", LOGGING);
    let panic_entry = workspace.entry("panic.rill", PANICKING);
    for size in ["64KiB", "1GiB"] {
        let logged = workspace.rill(&["run", "--stack-size", size, &log_entry]);
        assert_eq!(logged.stdout, b"logged\n", "{}", stderr(&logged));
        assert_eq!(logged.status.code(), Some(0), "{logged:?}");

        let panicked = workspace.rill(&["run", "--stack-size", size, &panic_entry]);
        assert!(panicked.stdout.is_empty(), "{panicked:?}");
        assert_eq!(panicked.stderr, b"panic: x\n", "{panicked:?}");
        assert_eq!(panicked.status.code(), Some(101), "{panicked:?}");
    }
}

#[test]
fn an_executable_built_with_a_size_keeps_it_wherever_it_runs() {
    let workspace = Workspace::new("stack-moved");
    let entry = workspace.entry("deep5k.rill", &run_source(5000));
    let executable = build(&workspace, &entry, Some("64KiB"), "deep5k-moved");
    let elsewhere = workspace.work.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let moved = elsewhere.join("deep5k");
    fs::rename(&executable, &moved).unwrap();
    let output = Command::new(&moved)
        .env_clear()
        .current_dir(&elsewhere)
        .output()
        .unwrap();
    assert_overflow(&output, Shape::Executable);
}

#[test]
fn a_refused_stack_size_builds_no_file() {
    let workspace = Workspace::new("stack-refused");
    let entry = workspace.entry("hello.rill", HELLO);
    let before = workspace.files();
    for size in ["65535", "1073741825"] {
        let output = workspace.rill(&["build", "--stack-size", size, &entry, "-o", "refused"]);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        let report = stderr(&output);
        assert!(report.starts_with("error[R0601]: "), "{report}");
    }
    assert_eq!(workspace.files(), before, "a refused size left a file");
    workspace.assert_no_scratch();
}

#[test]
fn words_after_the_separator_reach_the_program_including_stack_size() {
    let workspace = Workspace::new("stack-separator");
    let entry = workspace.entry("hello.rill", ACCEPTANCE);
    let output = workspace.rill(&["run", "--stack-size", "8MiB", &entry, "--", "--stack-size"]);
    assert_eq!(
        output.stdout,
        b"Hello --stack-size\n",
        "{}",
        stderr(&output)
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    workspace.assert_no_scratch();
}

const INTERPOSE_SIZE: &str = r#"#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

void rill_rt_entry_stack_region(uintptr_t *low, uintptr_t *high);

ssize_t write(int fd, const void *buffer, size_t length) {
    static ssize_t (*real)(int, const void *, size_t);
    if (!real) real = (ssize_t (*)(int, const void *, size_t))dlsym(RTLD_NEXT, "write");
    if (fd == 1) {
        uintptr_t low, high;
        rill_rt_entry_stack_region(&low, &high);
        char text[32];
        int n = snprintf(text, sizeof text, "%zu\n", (size_t)(high - low));
        real(2, text, n);
    }
    return real(fd, buffer, length);
}
"#;

fn assert_region_size(workspace: &Workspace, size_args: &[&str], expected: u64) {
    let entry = workspace.entry("log.rill", LOGGING);
    let bin = workspace.work.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let cc = bin.join("cc");
    fs::write(bin.join("interpose.c"), INTERPOSE_SIZE).unwrap();
    fs::write(
        &cc,
        "#!/bin/sh\nexec /usr/bin/cc \"$(dirname \"$0\")/interpose.c\" \"$@\"\n",
    )
    .unwrap();
    fs::set_permissions(&cc, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let mut args: Vec<&str> = vec!["build", "--check-allocations"];
    args.extend_from_slice(size_args);
    args.push(entry.as_str());
    args.extend(["-o", "app/prog"]);
    let built = workspace.command(&workspace.rill, &args, Some(&path));
    assert_eq!(built.status.code(), Some(0), "{}", stderr(&built));
    let output = workspace.command(&workspace.work.join("app/prog"), &[], None);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let report = stderr(&output);
    assert!(
        report.contains(&expected.to_string()),
        "the region {expected} was not reported: {report:?}"
    );
}

#[test]
fn the_default_stack_is_eight_mebibytes_and_a_chosen_size_is_honoured() {
    let workspace = Workspace::new("stack-default");
    // SAFETY: `sysconf` only reads a system constant.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    let rounded = 2_097_153u64.div_ceil(page) * page;
    assert_region_size(&workspace, &[], 8 * 1024 * 1024);
    assert_region_size(&workspace, &["--stack-size", "64KiB"], 64 * 1024);
    assert_region_size(&workspace, &["--stack-size", "2097153"], rounded);
}
