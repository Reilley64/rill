use super::{Workspace, stderr};
use std::io::Read;
use std::process::{Command, Output, Stdio};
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
