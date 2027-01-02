use super::{ACCEPTANCE, HELLO, Workspace, stderr};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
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

fn assert_overflow(output: &Output, shape: Shape, expected_size: usize) {
    let status = output.status;
    let expected_line =
        format!("fatal: stack overflow: the program's stack is {expected_size} bytes\n");
    match shape {
        Shape::Executable => {
            assert!(output.stdout.is_empty(), "no finished output: {output:?}");
            let signal = status.signal().unwrap_or_else(|| {
                panic!("a built executable dies by a signal, not a code: {output:?}")
            });
            assert_eq!(
                signal,
                libc::SIGABRT,
                "SIGABRT only, got {signal}: {output:?}"
            );
            assert!(status.code().is_none(), "{output:?}");
            let stderr_text = String::from_utf8_lossy(&output.stderr);
            assert_eq!(stderr_text, expected_line, "expected exact overflow line");
        }
        Shape::Run => {
            assert!(output.stdout.is_empty(), "no finished output: {output:?}");
            let code = status
                .code()
                .unwrap_or_else(|| panic!("rill run exits with a code: {output:?}"));
            assert_eq!(
                code,
                128 + libc::SIGABRT,
                "an overflow exit only (134), got {code}: {output:?}"
            );
            let stderr_text = String::from_utf8_lossy(&output.stderr);
            assert_eq!(stderr_text, expected_line, "expected exact overflow line");
        }
        Shape::Test => {
            assert!(output.stdout.is_empty(), "no finished output: {output:?}");
            let report = stderr(output);
            assert_eq!(
                report.matches(expected_line.as_str()).count(),
                1,
                "the overflow line exactly once, got: {report}"
            );
            let at = report
                .find(expected_line.as_str())
                .expect("the overflow line is present");
            let ended = report.find("ended early").expect("the ended-early line");
            assert!(
                at < ended,
                "the overflow line above the ended-early line: {report}"
            );
            assert!(
                report.contains(&format!("({})", libc::SIGABRT)),
                "expected signal (6) in report: {report}"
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

fn run_built(workspace: &Workspace, executable: &Path) -> Output {
    let mut command = Command::new(executable);
    command.current_dir(&workspace.work);
    let label = executable
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("program")
        .to_owned();
    rill_test_support::run_staged_in_own_group(
        &mut command,
        &label,
        rill_test_support::PROGRAM_TIME_LIMIT,
    )
    .expect("run the built executable")
}

#[test]
fn depth_5000_overflows_a_small_stack_and_fits_the_default() {
    let workspace = Workspace::new("stack-5k");
    let entry = workspace.entry("deep5k.rill", &run_source(5000));
    let test_entry = workspace.entry("deep5k_test.rill", &test_source(5000));

    assert_overflow(
        &workspace.rill(&["run", "--stack-size", "64KiB", &entry]),
        Shape::Run,
        64 * 1024,
    );
    assert_finished(&workspace.rill(&["run", &entry]));

    assert_overflow(
        &workspace.rill(&["test", "--stack-size", "64KiB", &test_entry]),
        Shape::Test,
        64 * 1024,
    );
    let passed = workspace.rill(&["test", &test_entry]);
    assert_eq!(passed.status.code(), Some(0), "{}", stderr(&passed));
    assert!(stderr(&passed).contains("1 passed"), "{}", stderr(&passed));

    let overflowed = build(&workspace, &entry, Some("64KiB"), "deep5k-64k");
    let output = run_built(&workspace, &overflowed);
    assert_overflow(&output, Shape::Executable, 64 * 1024);

    let finished = build(&workspace, &entry, None, "deep5k-default");
    let output = run_built(&workspace, &finished);
    assert_finished(&output);
}

#[test]
fn depth_1000000_overflows_the_default_and_fits_a_large_stack() {
    let workspace = Workspace::new("stack-1m");
    let entry = workspace.entry("deep1m.rill", &run_source(1_000_000));
    let test_entry = workspace.entry("deep1m_test.rill", &test_source(1_000_000));

    assert_overflow(
        &workspace.rill(&["run", &entry]),
        Shape::Run,
        8 * 1024 * 1024,
    );
    assert_finished(&workspace.rill(&["run", "--stack-size", "256MiB", &entry]));

    assert_overflow(
        &workspace.rill(&["test", &test_entry]),
        Shape::Test,
        8 * 1024 * 1024,
    );
    let big = workspace.rill(&["test", "--stack-size", "256MiB", &test_entry]);
    assert_eq!(big.status.code(), Some(0), "{}", stderr(&big));
    assert!(stderr(&big).contains("1 passed"), "{}", stderr(&big));

    let overflowed = build(&workspace, &entry, None, "deep1m-default");
    let output = run_built(&workspace, &overflowed);
    assert_overflow(&output, Shape::Executable, 8 * 1024 * 1024);

    let finished = build(&workspace, &entry, Some("256MiB"), "deep1m-256m");
    let output = run_built(&workspace, &finished);
    assert_finished(&output);
}

const VOID_TAIL_FN: &str =
    "function tail(n: i32): void { if (n == 0i32) { return; } return tail(n - 1i32); }\n";

#[test]
fn a_void_self_call_runs_ten_million_deep_on_a_small_stack() {
    let workspace = Workspace::new("void-tail");
    let entry = workspace.entry(
        "void_tail.rill",
        &format!("{VOID_TAIL_FN}tail(10_000_000);"),
    );
    let output = workspace.rill(&["run", "--stack-size", "64KiB", &entry]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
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
    let mut command = Command::new(&moved);
    command.env_clear().current_dir(&elsewhere);
    let output = rill_test_support::run_staged_in_own_group(
        &mut command,
        "deep5k",
        rill_test_support::PROGRAM_TIME_LIMIT,
    )
    .expect("run the moved executable");
    assert_overflow(&output, Shape::Executable, 64 * 1024);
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

const SPIN_FN: &str = "function spin(n: i32): i32 { return spin(n) + 1i32; }\n";

fn spin_source(depth: u32) -> String {
    format!(
        "{SPIN_FN}let v = spin({depth});\nimport std::log;\nif (v == {depth}) {{ log(\"spun\"); }}\n"
    )
}

fn spin_test_source(depth: u32) -> String {
    format!("{SPIN_FN}expect spin({depth}) == {depth};\n")
}

#[test]
fn spin_overflow_at_default_and_64kib() {
    let workspace = Workspace::new("spin-sizes");

    let entry = workspace.entry("spin_default.rill", &spin_source(1_000_000));
    assert_overflow(
        &workspace.rill(&["run", &entry]),
        Shape::Run,
        8 * 1024 * 1024,
    );

    let entry_64k = workspace.entry("spin_64k.rill", &spin_source(10_000));
    assert_overflow(
        &workspace.rill(&["run", "--stack-size", "64KiB", &entry_64k]),
        Shape::Run,
        64 * 1024,
    );
}

#[test]
fn spin_through_test_mode() {
    let workspace = Workspace::new("spin-test");
    let entry = workspace.entry("spin_test.rill", &spin_test_source(1_000_000));
    assert_overflow(
        &workspace.rill(&["test", &entry]),
        Shape::Test,
        8 * 1024 * 1024,
    );
}

#[test]
fn spin_through_executable() {
    let workspace = Workspace::new("spin-exec");
    let entry = workspace.entry("spin_exec.rill", &spin_source(1_000_000));
    let exe = build(&workspace, &entry, None, "spin_overflow");
    let output = run_built(&workspace, &exe);
    assert_overflow(&output, Shape::Executable, 8 * 1024 * 1024);
}

#[test]
fn spin_64kib_through_test_and_executable() {
    let workspace = Workspace::new("spin-64k-full");

    let entry = workspace.entry("spin_64k.rill", &spin_source(10_000));
    let entry_test = workspace.entry("spin_64k_test.rill", &spin_test_source(10_000));

    assert_overflow(
        &workspace.rill(&["test", "--stack-size", "64KiB", &entry_test]),
        Shape::Test,
        64 * 1024,
    );

    let exe = build(&workspace, &entry, Some("64KiB"), "spin_64k_exec");
    let output = run_built(&workspace, &exe);
    assert_overflow(&output, Shape::Executable, 64 * 1024);
}

#[test]
fn spin_1gib_overflow_in_every_mode_one_after_the_other() {
    let workspace = Workspace::new("spin-1gib-all");

    let entry = workspace.entry("spin_1gib.rill", &spin_source(200_000_000));
    assert_overflow(
        &workspace.rill(&["run", "--stack-size", "1GiB", &entry]),
        Shape::Run,
        1024 * 1024 * 1024,
    );

    let entry_test = workspace.entry("spin_1gib_test.rill", &spin_test_source(200_000_000));
    assert_overflow(
        &workspace.rill(&["test", "--stack-size", "1GiB", &entry_test]),
        Shape::Test,
        1024 * 1024 * 1024,
    );

    let exe = build(&workspace, &entry, Some("1GiB"), "spin_1gib_exec");
    let output = run_built(&workspace, &exe);
    assert_overflow(&output, Shape::Executable, 1024 * 1024 * 1024);
}

const BURN: &str = "import std::log;\nfunction burn(n: i32): i32 { return match (n) { 0 => 0, _ => burn(n - 1) + burn(n - 1) }; }\nlog(\"ready\");\nlet v = burn(62);\n";

struct Reaped(Option<std::process::Child>);

impl Drop for Reaped {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn kill_a_built_program(signal: i32) {
    use std::io::{BufRead, BufReader, Read};
    use std::time::{Duration, Instant};

    let workspace = Workspace::new(&format!("kill-{signal}"));
    let entry = workspace.entry("burn.rill", BURN);
    let executable = build(&workspace, &entry, None, "burn");
    let mut command = Command::new(&executable);
    let mut child = rill_test_support::spawn_staged(&mut command).expect("spawn the built program");
    let stdout = child.stdout.take().expect("piped standard output");
    let mut stderr = child.stderr.take().expect("piped standard error");
    let mut holder = Reaped(Some(child));
    let mut line = String::new();
    BufReader::new(stdout)
        .read_line(&mut line)
        .expect("read the ready line");
    assert_eq!(line, "ready\n", "{line:?}");
    let child = holder.0.as_mut().expect("the program is still alive");
    // SAFETY: the pid names this test's own child process.
    let sent = unsafe { libc::kill(child.id() as i32, signal) };
    assert_eq!(sent, 0, "killing with signal {signal} failed");
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait().expect("try_wait on the program") {
            break status;
        }
        if Instant::now() >= deadline {
            panic!("signal {signal} did not end the program");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.signal(), Some(signal), "{status:?}");
    let mut report = String::new();
    stderr
        .read_to_string(&mut report)
        .expect("read the program's standard error");
    assert!(report.is_empty(), "{report}");
}

#[test]
fn a_built_program_killed_with_sigsegv_keeps_its_signal_and_prints_nothing() {
    kill_a_built_program(libc::SIGSEGV);
}

#[test]
fn a_built_program_killed_with_sigbus_keeps_its_signal_and_prints_nothing() {
    kill_a_built_program(libc::SIGBUS);
}
