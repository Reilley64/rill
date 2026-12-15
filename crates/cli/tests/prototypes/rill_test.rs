use super::{Workspace, stderr};
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const LOG: &str = "import std::log;\n";
const ADD: &str = "function add(a: i32, b: i32): i32 { return a + b; }\n";
const SUB: &str = "function sub(a: i32, b: i32): i32 { return a - b; }\n";
const TWICE: &str = "export function twice(a: i32): i32 { return a + a; }\n";

fn rill_test(workspace: &Workspace, source: &str) -> (String, Output) {
    let entry = workspace.entry("main.rill", source);
    let output = workspace.rill(&["test", &entry]);
    (entry, output)
}

#[test]
fn expect_true_and_expect_add_2_3_eq_5_exit_0() {
    for (name, source) in [
        ("true", "expect true;\n".to_owned()),
        ("add", format!("{ADD}expect add(2, 3) == 5;\n")),
    ] {
        let workspace = Workspace::new(&format!("test-pass-{name}"));
        let (entry, output) = rill_test(&workspace, &source);
        let identity = workspace.identity(&entry);
        assert_eq!(output.status.code(), Some(0), "{name}: {}", stderr(&output));
        assert!(output.stdout.is_empty(), "{name}: {output:?}");
        let line = source.lines().count();
        assert_eq!(
            stderr(&output),
            format!(
                "{identity}:{line}:8: pass\nrill: 1 discovered, 1 evaluated, 1 passed, 0 failed\n"
            ),
            "{name}"
        );
        workspace.assert_no_scratch();
    }
}

#[test]
fn a_false_expectation_and_a_true_one_give_one_failure_one_pass_and_status_1() {
    let workspace = Workspace::new("test-e2");
    let before = workspace.files();
    let (entry, output) = rill_test(&workspace, "expect false;\nexpect true;\n");
    let identity = workspace.identity(&entry);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        stderr(&output),
        format!(
            "{identity}:1:8: fail: false\n{identity}:2:8: pass\nrill: 2 discovered, 2 evaluated, 1 passed, 1 failed\n"
        )
    );
    workspace.assert_no_scratch();
    assert_eq!(workspace.files(), before);
}

#[test]
fn a_program_whose_startup_calls_log_leaves_standard_output_empty_under_rill_test() {
    let workspace = Workspace::new("test-startup-log");
    let source = format!("{LOG}log(\"startup\");\nexpect true;\n");
    let entry = workspace.entry("main.rill", &source);
    let run = workspace.rill(&["run", &entry]);
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(run.stdout, b"startup\n", "the program logs when it runs");
    let output = workspace.rill(&["test", &entry]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    workspace.assert_no_scratch();
}

#[test]
fn an_expectation_calling_a_function_with_subtraction_is_r0605_at_its_site_and_nothing_runs() {
    let workspace = Workspace::new("test-unsupported");
    let source = format!("{LOG}log(\"startup\");\n{SUB}expect sub(3, 1) == 2;\n");
    let entry = workspace.entry("main.rill", &source);
    let before = workspace.files();
    let identity = workspace.identity(&entry);
    let minus = source.lines().nth(2).unwrap();
    let column = minus.find("a - b").unwrap() + 1;
    workspace.assert_unsupported_shape(
        &workspace.rill(&["test", &entry]),
        &identity,
        (3, column),
        (minus, "a - b"),
    );
    assert_eq!(workspace.files(), before);
    workspace.assert_no_scratch();
}

#[test]
fn an_extra_argument_and_an_unknown_option_exit_2_with_nothing_checked_or_run() {
    let workspace = Workspace::new("test-invocation");
    let entry = workspace.entry("main.rill", "expect false;\nlet x: bool = 1i32;\n");
    let before = workspace.files();
    for args in [
        vec!["test", &entry, "extra"],
        vec!["test", "--unknown", &entry],
        vec!["test", &entry, "--unknown"],
        vec!["test", "--report-format", "human", &entry],
    ] {
        let output = workspace.rill(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
        assert!(stderr(&output).starts_with("rill: "), "{args:?}");
        assert_eq!(stderr(&output).lines().count(), 1, "{args:?}");
        workspace.assert_no_scratch();
        assert_eq!(workspace.files(), before);
    }
}

#[test]
fn the_report_names_each_expectation_by_its_source_location_and_text_across_two_modules() {
    let workspace = Workspace::new("test-two-modules");
    workspace.entry(
        "lib.rill",
        &format!("{TWICE}expect true;\nexpect  ( twice(1) == 3 ) ;\n"),
    );
    let main = "import lib::twice;\nexpect twice(2) == 4;\nexpect false;\n";
    let (entry, output) = rill_test(&workspace, main);
    let main = workspace.identity(&entry);
    let lib = workspace.identity("app/lib.rill");
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        stderr(&output),
        format!(
            "{lib}:2:8: pass\n{lib}:3:9: fail: ( twice(1) == 3 )\n  left 2, right 3\n{main}:2:8: pass\n{main}:3:8: fail: false\nrill: 4 discovered, 4 evaluated, 2 passed, 2 failed\n"
        )
    );
    workspace.assert_no_scratch();
}

#[test]
fn a_failed_top_level_equality_of_i32_reports_left_and_right_from_its_one_evaluation() {
    let workspace = Workspace::new("test-operands");
    let source = format!(
        "{LOG}{ADD}function seen(n: i32): i32 {{ log(\"seen\"); return n; }}\nexpect add(2, 2) == 5;\nexpect seen(7) == seen(8);\nexpect add(2, 3) == 5;\n"
    );
    let (entry, output) = rill_test(&workspace, &source);
    let identity = workspace.identity(&entry);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(
        output.stdout, b"seen\nseen\n",
        "each operand is computed once"
    );
    assert_eq!(
        stderr(&output),
        format!(
            "{identity}:4:8: fail: add(2, 2) == 5\n  left 4, right 5\n{identity}:5:8: fail: seen(7) == seen(8)\n  left 7, right 8\n{identity}:6:8: pass\nrill: 3 discovered, 3 evaluated, 1 passed, 2 failed\n"
        )
    );
    workspace.assert_no_scratch();
}

#[test]
fn a_failure_that_is_not_a_top_level_equality_reports_location_and_text_only() {
    let workspace = Workspace::new("test-no-operands");
    let source = "function isFive(n: i32): bool { return n == 5; }\nexpect false;\nexpect isFive(4);\nexpect (((false)));\n";
    let (entry, output) = rill_test(&workspace, source);
    let identity = workspace.identity(&entry);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(
        stderr(&output),
        format!(
            "{identity}:2:8: fail: false\n{identity}:3:8: fail: isFive(4)\n{identity}:4:8: fail: (((false)))\nrill: 3 discovered, 3 evaluated, 0 passed, 3 failed\n"
        )
    );
    workspace.assert_no_scratch();
}

#[test]
fn a_panicking_expectation_ends_the_run_early_and_names_the_first_expectation_without_a_record() {
    let workspace = Workspace::new("test-panic");
    let source =
        format!("{ADD}expect add(1, 2) == 3;\nexpect add(2147483647i32, 1) == 0;\nexpect true;\n");
    let (entry, output) = rill_test(&workspace, &source);
    let identity = workspace.identity(&entry);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        stderr(&output),
        format!(
            "panic: attempt to add with overflow\n{identity}:2:8: pass\nrill: 3 discovered, 1 evaluated, 1 passed, 0 failed\nrill: ended early: the test program panicked\nrill: first expectation without a record: {identity}:3:8: add(2147483647i32, 1) == 0\n"
        )
    );
    workspace.assert_no_scratch();
}

const MANY: usize = 2000;

#[test]
fn a_signal_that_arrives_while_the_report_is_written_waits_for_the_whole_report_and_exits_130() {
    let workspace = Workspace::new("test-signal-after-run");
    let source = "expect true;\n".repeat(MANY);
    let entry = workspace.entry("main.rill", &source);
    let mut command = Command::new(&workspace.rill);
    command
        .args(["test", &entry])
        .current_dir(&workspace.work)
        .env("TMPDIR", &workspace.temporary)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = rill_test_support::spawn_staged(&mut command).expect("start rill test");
    let mut report = child.stderr.take().unwrap();
    let mut first = [0u8; 1];
    report.read_exact(&mut first).expect("the report starts");
    // SAFETY: `kill` takes a process id and a signal number and touches no memory.
    let sent = unsafe { libc::kill(i32::try_from(child.id()).unwrap(), libc::SIGINT) };
    assert_eq!(sent, 0);
    let waited = Instant::now();
    while waited.elapsed() < Duration::from_secs(1) {
        let exited = child.try_wait().unwrap();
        assert_eq!(exited, None, "rill exited before its report was read");
        std::thread::park_timeout(Duration::from_millis(10));
    }
    let mut rest = Vec::new();
    report.read_to_end(&mut rest).unwrap();
    let status = child.wait().unwrap();
    let text = String::from_utf8(rest).unwrap();
    assert!(
        text.len() > 128 * 1024,
        "the report fits the pipe: {} bytes",
        text.len()
    );
    assert_eq!(status.code(), Some(130), "{status:?}");
    assert_eq!(
        text.matches(": pass\n").count(),
        MANY,
        "{} bytes",
        text.len()
    );
    assert!(
        text.ends_with(&format!(
            "rill: {MANY} discovered, {MANY} evaluated, {MANY} passed, 0 failed\n"
        )),
        "{}",
        &text[text.len().saturating_sub(200)..]
    );
    workspace.assert_no_scratch();
}

const OVERFLOW: &str = "expect add(2147483647i32, 1) == 0;\n";
const DOUBLINGS: usize = 50;

fn counted(report: &str, word: &str) -> usize {
    let (before, _) = report
        .split_once(&format!(" {word}"))
        .unwrap_or_else(|| panic!("no {word} count: {report}"));
    let digits: String = before
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits
        .parse()
        .unwrap_or_else(|_| panic!("no {word} count: {report}"))
}

fn assert_counts(report: &str, counts: [(&str, usize); 4]) {
    for (word, expected) in counts {
        assert_eq!(counted(report, word), expected, "{word}: {report}");
    }
}

fn assert_has_no_record_at(report: &str, place: &str) {
    for outcome in ["pass", "fail"] {
        assert!(
            !report.contains(&format!("{place}: {outcome}")),
            "{place} has a record: {report}"
        );
    }
}

#[test]
fn a_pass_then_an_i32_overflow_panic_then_a_third_expectation_ends_early_with_one_pass() {
    let workspace = Workspace::new("test-overflow-panic");
    let source = format!("{ADD}expect add(1, 2) == 3;\n{OVERFLOW}expect true;\n");
    let (entry, output) = rill_test(&workspace, &source);
    let identity = workspace.identity(&entry);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{report}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(
        report.contains("panic: attempt to add with overflow"),
        "{report}"
    );
    assert_eq!(report.matches(": pass").count(), 1, "{report}");
    assert!(report.contains("ended early"), "{report}");
    assert!(report.contains(&format!("{identity}:3:8")), "{report}");
    assert_has_no_record_at(&report, &format!("{identity}:3:8"));
    assert!(!report.contains(&format!("{identity}:4:8")), "{report}");
    assert_counts(
        &report,
        [
            ("discovered", 3),
            ("evaluated", 1),
            ("passed", 1),
            ("failed", 0),
        ],
    );
    workspace.assert_no_scratch();
}

#[test]
fn a_failure_followed_by_a_panic_keeps_the_failure_in_the_report() {
    let workspace = Workspace::new("test-failure-then-panic");
    let source = format!("{ADD}expect false;\n{OVERFLOW}");
    let (entry, output) = rill_test(&workspace, &source);
    let identity = workspace.identity(&entry);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{report}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(
        report.contains("panic: attempt to add with overflow"),
        "{report}"
    );
    assert!(
        report.contains(&format!("{identity}:2:8: fail")),
        "{report}"
    );
    assert!(report.contains("ended early"), "{report}");
    assert!(report.contains(&format!("{identity}:3:8")), "{report}");
    assert_has_no_record_at(&report, &format!("{identity}:3:8"));
    assert_counts(
        &report,
        [
            ("discovered", 2),
            ("evaluated", 1),
            ("passed", 0),
            ("failed", 1),
        ],
    );
    workspace.assert_no_scratch();
}

fn children(parent: u32) -> Vec<i32> {
    let listed = Command::new("pgrep")
        .args(["-P", &parent.to_string()])
        .output()
        .expect("run pgrep");
    String::from_utf8(listed.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| line.trim().parse().ok())
        .collect()
}

fn command_line(pid: i32) -> String {
    let shown = Command::new("ps")
        .args(["-o", "command=", "-p", &pid.to_string()])
        .output()
        .expect("run ps");
    String::from_utf8(shown.stdout).unwrap().trim().to_owned()
}

struct RunningRillTest(Child);

impl Drop for RunningRillTest {
    fn drop(&mut self) {
        for pid in children(self.0.id()) {
            // SAFETY: `kill` takes a process id and a signal number and touches no memory.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl RunningRillTest {
    fn test_program(&self, temporary: &Path) -> i32 {
        let deadline = Instant::now() + Duration::from_secs(120);
        while Instant::now() < deadline {
            let found: Vec<i32> = children(self.0.id())
                .into_iter()
                .filter(|pid| Path::new(&command_line(*pid)).starts_with(temporary))
                .collect();
            if let [program] = found[..] {
                return program;
            }
            assert!(found.is_empty(), "more than one test program: {found:?}");
            std::thread::park_timeout(Duration::from_millis(10));
        }
        panic!("rill test started no test program");
    }
}

fn never_finishing_suite() -> String {
    let mut source = String::from("expect true;\nfunction f0(a: i32): i32 { return a; }\n");
    for step in 1..=DOUBLINGS {
        let below = step - 1;
        source.push_str(&format!(
            "function f{step}(a: i32): i32 {{ let x = f{below}(a); let y = f{below}(a); return x + y; }}\n"
        ));
    }
    source.push_str(&format!("expect f{DOUBLINGS}(0) == 0;\nexpect true;\n"));
    source
}

#[test]
fn a_test_program_killed_by_a_signal_ends_the_run_early_with_status_1() {
    for (name, signal) in [("kill", libc::SIGKILL), ("term", libc::SIGTERM)] {
        let workspace = Workspace::new(&format!("test-signal-{name}"));
        let source = never_finishing_suite();
        let entry = workspace.entry("main.rill", &source);
        let identity = workspace.identity(&entry);
        let second = source.lines().count() - 1;
        let mut command = Command::new(&workspace.rill);
        command
            .args(["test", &entry])
            .current_dir(&workspace.work)
            .env("TMPDIR", &workspace.temporary)
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut running = RunningRillTest(
            rill_test_support::spawn_staged(&mut command).expect("start rill test"),
        );
        let program = running.test_program(&workspace.temporary);
        // SAFETY: `kill` takes a process id and a signal number and touches no memory.
        let sent = unsafe { libc::kill(program, signal) };
        assert_eq!(sent, 0, "{name}");
        let mut report = String::new();
        running
            .0
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut report)
            .unwrap();
        let status = running.0.wait().unwrap();
        assert_eq!(status.code(), Some(1), "{name}: {status:?}: {report}");
        assert!(report.contains("ended early"), "{name}: {report}");
        assert_eq!(counted(&report, "discovered"), 3, "{name}: {report}");
        assert!(counted(&report, "evaluated") <= 1, "{name}: {report}");
        assert_eq!(
            counted(&report, "passed"),
            counted(&report, "evaluated"),
            "{name}: {report}"
        );
        assert_eq!(counted(&report, "failed"), 0, "{name}: {report}");
        for place in [second, second + 1] {
            assert_has_no_record_at(&report, &format!("{identity}:{place}:8"));
        }
        workspace.assert_no_scratch();
    }
}

#[test]
fn a_suite_with_no_expectations_reports_zero_tests_and_exits_0() {
    let workspace = Workspace::new("test-empty-suite");
    let source = format!("{LOG}log(\"startup\");\n");
    let (_, output) = rill_test(&workspace, &source);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{report}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(!report.contains("ended early"), "{report}");
    assert_counts(
        &report,
        [
            ("discovered", 0),
            ("evaluated", 0),
            ("passed", 0),
            ("failed", 0),
        ],
    );
    workspace.assert_no_scratch();
}
