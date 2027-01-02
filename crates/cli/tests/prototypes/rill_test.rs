use super::{NOT_WRITABLE, Workspace, stderr};
use compiler::parser::ParseLimits;
use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

const LOG: &str = "import std::log;\n";
const ADD: &str = "function add(a: i32, b: i32): i32 { return a + b; }\n";
const MASK: &str = "function mask(a: i32, b: i32): i32 { return a & b; }\n";
const JSONL_ENTRY: &str = "main #1é.rill";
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
fn t07_every_expectation_of_one_program_passing_gives_one_pass_each_a_summary_and_status_0() {
    let workspace = Workspace::new("test-pass-three");
    let source = format!("{ADD}expect true;\nexpect add(2, 3) == 5;\nexpect add(1, 1) == 2;\n");
    let (entry, output) = rill_test(&workspace, &source);
    let identity = workspace.identity(&entry);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        stderr(&output),
        format!(
            "{identity}:2:8: pass\n{identity}:3:8: pass\n{identity}:4:8: pass\nrill: 3 discovered, 3 evaluated, 3 passed, 0 failed\n"
        )
    );
    workspace.assert_no_scratch();
}

#[test]
fn t09_a_false_expectation_and_a_true_one_give_one_failure_one_pass_and_status_1() {
    let workspace = Workspace::new("test-e2");
    let before = workspace.files();
    let (entry, output) = rill_test(&workspace, "expect false;\nexpect true;\n");
    let identity = workspace.identity(&entry);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    let report = stderr(&output);
    assert!(
        report.contains(&format!("{identity}:1:8: fail")),
        "{report}"
    );
    assert!(
        report.contains(&format!("{identity}:2:8: pass")),
        "{report}"
    );
    assert_eq!(report.matches(": pass").count(), 1, "{report}");
    assert_eq!(report.matches(": fail").count(), 1, "{report}");
    assert_counts(
        &report,
        [
            ("discovered", 2),
            ("evaluated", 2),
            ("passed", 1),
            ("failed", 1),
        ],
    );
    workspace.assert_no_scratch();
    assert_eq!(workspace.files(), before);
}

#[test]
fn t01_a_program_whose_startup_calls_log_leaves_standard_output_empty_under_rill_test() {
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
fn t10_an_expectation_calling_a_function_with_a_bitwise_and_is_r0605_at_its_site_and_nothing_runs()
{
    let workspace = Workspace::new("test-unsupported");
    let source = format!("{LOG}log(\"startup\");\n{MASK}expect mask(3, 1) == 1;\n");
    let entry = workspace.entry("main.rill", &source);
    let before = workspace.files();
    let identity = workspace.identity(&entry);
    let site = source.lines().nth(2).unwrap();
    let column = site.find("a & b").unwrap() + 1;
    workspace.assert_unsupported_shape(
        &workspace.rill(&["test", &entry]),
        &identity,
        (3, column),
        (site, "a & b"),
    );
    assert_eq!(workspace.files(), before);
    workspace.assert_no_scratch();
}

#[test]
fn t10_an_expectation_calling_a_function_with_a_match_passes_under_rill_test() {
    let workspace = Workspace::new("test-match-expectation");
    let source = format!(
        "{LOG}log(\"startup\");\nfunction pick(n: i32): i32 {{\n  return match (n) {{\n    0 => 1,\n    _ => 2,\n  }};\n}}\nexpect pick(0) == 1;\n"
    );
    let entry = workspace.entry("main.rill", &source);
    let before = workspace.files();
    let identity = workspace.identity(&entry);
    let output = workspace.rill(&["test", &entry]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    let report = stderr(&output);
    assert!(
        report.contains(&format!("{identity}:9:8: pass")),
        "{report}"
    );
    workspace.assert_no_scratch();
    assert_eq!(workspace.files(), before);
}

#[test]
fn s2_stale_mut_holder_3_called_from_an_expectation_is_r0605_at_the_result_value() {
    let workspace = Workspace::new("test-stale-holder-expect");
    let source = r#"import std::log;
import std::result::Result;
type E = { code: i32 };
enum C { Red, Green }
enum D { A, B, K }
type Hm = { p: &mut C; n: i32; };
type Hd = { p: &mut D; n: i32; };
type Hr = { p: &C; n: i32; };
function eat(r: Result<i32, E>): i32 { return match (r) { Result.Ok(v) => v, Result.Err(e) => 0 - 1, }; }
function hold(x: &mut C): Hm { return hold(x); }
function holdd(x: &mut D): Hd { return holdd(x); }
function poke(h: &mut Hm): void {}
function poked(h: &mut Hd): void {}
function peek(h: &Hm): void {}
function f(c: D, r: Result<i32, E>): i32 {
  let mut v = c;
  let mut h = holdd(&mut v);
  match (&v) { D.A => { return eat(r); }, _ => { }, };
  match (&v) { D.B => { return eat(r); }, _ => { }, };
  poked(&mut h);
  match (&v) { D.K => { return eat(r); }, _ => { return 0; }, };
}
function show(n: i32): void { if (n == 7) { log("seven"); } else { log("other"); } }
expect f(D.K, Result.Ok(7)) == 0;
"#;
    let entry = workspace.entry("main.rill", source);
    let before = workspace.files();
    let identity = workspace.identity(&entry);
    let (site_line, site) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.starts_with("expect "))
        .unwrap();
    workspace.assert_unsupported_shape(
        &workspace.rill(&["test", &entry]),
        &identity,
        (site_line + 1, site.find("Result.Ok(7)").unwrap() + 1),
        (site, "Result.Ok(7)"),
    );
    assert_eq!(workspace.files(), before);
    workspace.assert_no_scratch();
}

#[test]
fn t10_an_extra_argument_and_an_unknown_option_exit_2_with_nothing_checked_or_run() {
    let workspace = Workspace::new("test-invocation");
    let entry = workspace.entry("main.rill", "expect false;\nlet x: bool = 1i32;\n");
    let before = workspace.files();
    for (args, expected) in [
        (
            vec!["test", &entry, "extra"],
            "Error: `extra` is not expected in this context\n",
        ),
        (
            vec!["test", "--unknown", &entry],
            "Error: `--unknown` is not expected in this context\n",
        ),
        (
            vec!["test", &entry, "--unknown"],
            "Error: `--unknown` is not expected in this context\n",
        ),
        (
            vec!["test", "--color", "auto", &entry],
            "Error: `--color` is not expected in this context\n",
        ),
        (
            vec!["test", "--check-allocations", &entry],
            "Error: `--check-allocations` is not expected in this context\n",
        ),
    ] {
        let output = workspace.rill(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
        let report = stderr(&output);
        assert_eq!(report, expected, "{args:?}");
        assert!(!report.contains("error["), "{args:?}: {report}");
        assert_eq!(report.lines().count(), 1, "{args:?}");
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
fn t02_a_failed_top_level_equality_of_i32_reports_left_and_right_from_its_one_evaluation() {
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
    let report = stderr(&output);
    assert!(
        report.starts_with("panic: attempt to add with overflow\n"),
        "{report}"
    );
    assert!(
        report.contains(&format!("{identity}:2:8: pass")),
        "{report}"
    );
    assert!(report.contains("ended early"), "{report}");
    assert!(report.contains(&format!("{identity}:3:8")), "{report}");
    assert!(
        report.contains("add(2147483647i32, 1) == 0"),
        "the first expectation without a record is named: {report}"
    );
    assert_has_no_record_at(&report, &format!("{identity}:3:8"));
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

const BUDGET: &str = r#""previewBudget":{"maxDepth":"4","maxChildren":"8","maxRenderedBytes":"4096"},"previewIncomplete":false"#;

fn run_python_tool(arguments: &[&str]) -> Output {
    Command::new("mise")
        .args(["exec", "--", "uv"])
        .args(arguments)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()
        .expect("run mise exec -- uv")
}

fn validate_report(report: &Path) {
    static ENVIRONMENT: OnceLock<()> = OnceLock::new();
    ENVIRONMENT.get_or_init(|| {
        let synced = run_python_tool(&["sync", "--project", "tools/python", "--locked"]);
        assert!(synced.status.success(), "uv sync: {}", stderr(&synced));
    });
    let report = report.to_str().expect("a report path is UTF-8");
    let checked = run_python_tool(&[
        "run",
        "--project",
        "tools/python",
        "--locked",
        "--no-sync",
        "python",
        "tools/validate_report_jsonl.py",
        report,
    ]);
    assert!(
        checked.status.success(),
        "{report} does not match docs/diagnostic-report.schema.json:\n{}",
        stderr(&checked)
    );
}

struct Jsonl {
    entry: String,
    output: Output,
    lines: Vec<String>,
}

fn rill_test_jsonl(workspace: &Workspace, source: &str) -> Jsonl {
    let entry = workspace.entry(JSONL_ENTRY, source);
    let output = workspace.rill(&[
        "test",
        "--report-format",
        "jsonl",
        "--report-file",
        "report.jsonl",
        &entry,
    ]);
    let report = workspace.work.join("report.jsonl");
    if report.exists() {
        validate_report(&report);
    }
    let written = fs::read_to_string(&report).unwrap_or_default();
    let lines = written.lines().map(str::to_owned).collect();
    Jsonl {
        entry,
        output,
        lines,
    }
}

fn file_uri(path: &str) -> String {
    let mut uri = String::from("file://");
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                uri.push(char::from(byte));
            }
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}

fn without_the_run_id(lines: &[String]) -> Vec<String> {
    const KEY: &str = "\"runId\":\"";
    let mut ids = BTreeSet::new();
    let normalised = lines
        .iter()
        .map(|line| {
            let from = line.find(KEY).expect("a record names its run") + KEY.len();
            let length = line[from..].find('"').unwrap();
            ids.insert(line[from..from + length].to_owned());
            format!("{}<run>{}", &line[..from], &line[from + length..])
        })
        .collect();
    assert_eq!(ids.len(), 1, "one run id for the whole report: {ids:?}");
    assert!(!ids.iter().next().unwrap().is_empty());
    normalised
}

fn record(sequence: usize, kind: &str, body: &str) -> String {
    format!(
        "{{\"schemaVersion\":1,\"runId\":\"<run>\",\"sequence\":\"{sequence}\",\"kind\":\"{kind}\",\"context\":null,{body}}}"
    )
}

fn location(
    identity: &str,
    digest: &str,
    bytes: (usize, usize),
    start: (usize, usize),
    end: (usize, usize),
) -> String {
    format!(
        "{{\"uri\":\"{}\",\"sourceSnapshotId\":\"fnv1a64-{digest}\",\"startByte\":\"{}\",\"endByte\":\"{}\",\"start\":{{\"line\":\"{}\",\"column\":\"{}\"}},\"end\":{{\"line\":\"{}\",\"column\":\"{}\"}}}}",
        file_uri(identity),
        bytes.0,
        bytes.1,
        start.0,
        start.1,
        end.0,
        end.1
    )
}

fn expectation(
    identity: &str,
    bytes: (usize, usize),
    place: &str,
    text: &str,
    status: &str,
    observations: &str,
) -> String {
    format!(
        "\"expectation\":{{\"id\":\"{}#{}-{}\",\"location\":{place},\"expression\":\"{text}\",\"status\":\"{status}\",\"observations\":[{observations}],{BUDGET}}}",
        file_uri(identity),
        bytes.0,
        bytes.1
    )
}

fn counts(errors: usize, found: usize, evaluated: usize, passed: usize, failed: usize) -> String {
    format!(
        "\"counts\":{{\"errors\":\"{errors}\",\"warnings\":\"0\",\"expectationsDiscovered\":\"{found}\",\"expectationsEvaluated\":\"{evaluated}\",\"expectationsPassed\":\"{passed}\",\"expectationsFailed\":\"{failed}\",\"omittedPrimaryReports\":\"0\"}}"
    )
}

fn summary(phase: &str, outcome: &str, counts: &str, extra: &str) -> String {
    format!(
        "\"summary\":{{\"operation\":\"test\",\"phase\":\"{phase}\",\"outcome\":\"{outcome}\",\"analysisComplete\":true,\"reportComplete\":true,\"countsExact\":true,{counts}{extra}}}"
    )
}

#[test]
fn a_run_stopped_by_a_loader_limit_leaves_an_empty_report_that_validates() {
    let workspace = Workspace::new("test-jsonl-loader-limit");
    let depth = ParseLimits::default().max_nesting + 1;
    let source = format!("let x = {}1i32{};\n", "(".repeat(depth), ")".repeat(depth));
    let run = rill_test_jsonl(&workspace, &source);
    assert_eq!(run.output.status.code(), Some(3), "{}", stderr(&run.output));
    assert!(run.output.stdout.is_empty(), "{:?}", run.output);
    assert!(
        stderr(&run.output).contains("the loader limit"),
        "{}",
        stderr(&run.output)
    );
    let report = workspace.work.join("report.jsonl");
    assert!(report.exists());
    assert_eq!(fs::metadata(&report).unwrap().len(), 0);
    validate_report(&report);
}

#[test]
fn a_passing_run_writes_one_expectation_result_then_a_passed_summary() {
    let workspace = Workspace::new("test-jsonl-pass");
    let run = rill_test_jsonl(&workspace, "expect true;\n");
    let identity = workspace.identity(&run.entry);
    assert_eq!(run.output.status.code(), Some(0), "{}", stderr(&run.output));
    assert!(run.output.stdout.is_empty(), "{:?}", run.output);
    let place = location(&identity, "21a7bfd284761311", (7, 11), (1, 8), (1, 12));
    assert_eq!(
        without_the_run_id(&run.lines),
        [
            record(
                1,
                "expectationResult",
                &expectation(&identity, (7, 11), &place, "true", "passed", "")
            ),
            record(
                2,
                "summary",
                &summary("expectations", "passed", &counts(0, 1, 1, 1, 0), "")
            ),
        ]
    );
    assert_eq!(
        stderr(&run.output),
        format!("{identity}:1:8: pass\nrill: 1 discovered, 1 evaluated, 1 passed, 0 failed\n"),
        "the human report still goes to standard error"
    );
    workspace.assert_no_scratch();
}

#[test]
fn a_failure_with_operands_writes_the_left_and_right_observations() {
    let workspace = Workspace::new("test-jsonl-operands");
    let source = format!("{ADD}expect add(2, 2) == 5;\n");
    let run = rill_test_jsonl(&workspace, &source);
    let identity = workspace.identity(&run.entry);
    assert_eq!(run.output.status.code(), Some(1), "{}", stderr(&run.output));
    let digest = "37990f01ed9a3050";
    let place = location(&identity, digest, (59, 73), (2, 8), (2, 22));
    let left = location(&identity, digest, (59, 68), (2, 8), (2, 17));
    let right = location(&identity, digest, (72, 73), (2, 21), (2, 22));
    let observations = format!(
        "{{\"expression\":\"add(2, 2)\",\"role\":\"left\",\"status\":\"captured\",\"location\":{left},\"type\":\"i32\",\"rendered\":\"4\"}},{{\"expression\":\"5\",\"role\":\"right\",\"status\":\"captured\",\"location\":{right},\"type\":\"i32\",\"rendered\":\"5\"}}"
    );
    assert_eq!(
        without_the_run_id(&run.lines),
        [
            record(
                1,
                "expectationResult",
                &expectation(
                    &identity,
                    (59, 73),
                    &place,
                    "add(2, 2) == 5",
                    "failed",
                    &observations
                )
            ),
            record(
                2,
                "summary",
                &summary("expectations", "failed", &counts(0, 1, 1, 0, 1), "")
            ),
        ]
    );
    workspace.assert_no_scratch();
}

fn field<'a>(text: &'a str, key: &str) -> &'a str {
    let from = text.find(key).unwrap_or_else(|| panic!("{key} in {text}")) + key.len();
    &text[from..from + text[from..].find('"').unwrap()]
}

#[test]
fn a_failed_top_level_equality_of_each_admitted_shape_reports_operand_text_and_places_that_match_the_source()
 {
    const HELPERS: &str = "function eq(a: i32, b: i32): bool { return a == b; }\nfunction id(b: bool): bool { return b; }\n";
    let equalities = [
        ("add(2, 2) == 5", ("add(2, 2)", "4"), ("5", "5")),
        (
            "add(add(1, 2), 3) == add(1, 1)",
            ("add(add(1, 2), 3)", "6"),
            ("add(1, 1)", "2"),
        ),
        ("(add(2, 2)) == (5)", ("(add(2, 2))", "4"), ("(5)", "5")),
        ("(add(2, 2) == 5)", ("add(2, 2)", "4"), ("5", "5")),
        ("5 == add(2, 2)", ("5", "5"), ("add(2, 2)", "4")),
        ("3i32 == 4i32", ("3i32", "3"), ("4i32", "4")),
        ("1i32 + 2i32 == 4i32", ("1i32 + 2i32", "3"), ("4i32", "4")),
        (
            "2147483647i32 == add(1, 1)",
            ("2147483647i32", "2147483647"),
            ("add(1, 1)", "2"),
        ),
    ];
    let others = ["eq(add(1, 1), 3)", "id(add(1, 1) == 3)", "id(false)"];
    let expectations: Vec<(&str, Option<_>)> = equalities
        .iter()
        .map(|(text, left, right)| (*text, Some((*left, *right))))
        .chain(others.iter().map(|text| (*text, None)))
        .collect();
    let mut source = format!("{ADD}{HELPERS}");
    for (text, _) in &expectations {
        source.push_str(&format!("expect {text};\n"));
    }
    let workspace = Workspace::new("test-jsonl-operand-shapes");
    let run = rill_test_jsonl(&workspace, &source);
    assert_eq!(run.output.status.code(), Some(1), "{}", stderr(&run.output));
    let results: Vec<&String> = run
        .lines
        .iter()
        .filter(|line| line.contains("\"kind\":\"expectationResult\""))
        .collect();
    assert_eq!(results.len(), expectations.len());
    for (line, (text, operands)) in results.into_iter().zip(&expectations) {
        assert_eq!(field(line, "\"expression\":\""), *text, "{line}");
        assert_eq!(field(line, "\"status\":\""), "failed", "{text}");
        let from = line.find("\"observations\":[").unwrap() + "\"observations\":[".len();
        let observations = &line[from..from + line[from..].find("],\"previewBudget\"").unwrap()];
        let Some((left, right)) = operands else {
            assert_eq!(observations, "", "{text}: not a top-level equality");
            continue;
        };
        let found: Vec<&str> = observations.split("{\"expression\":").skip(1).collect();
        assert_eq!(found.len(), 2, "{text}: {observations}");
        for (chunk, role, (expression, rendered)) in
            [(found[0], "left", *left), (found[1], "right", *right)]
        {
            let chunk = format!("{{\"expression\":{chunk}");
            assert_eq!(field(&chunk, "\"expression\":\""), expression, "{text}");
            assert_eq!(field(&chunk, "\"role\":\""), role, "{text}");
            assert_eq!(field(&chunk, "\"rendered\":\""), rendered, "{text}");
            let start: usize = field(&chunk, "\"startByte\":\"").parse().unwrap();
            let end: usize = field(&chunk, "\"endByte\":\"").parse().unwrap();
            assert!(!expression.is_empty() && start < end, "{text}: {chunk}");
            assert_eq!(&source[start..end], expression, "{text}: {role} place");
        }
    }
    workspace.assert_no_scratch();
}

#[test]
fn a_refused_run_writes_a_diagnostic_for_its_finding_then_a_rejected_summary() {
    let workspace = Workspace::new("test-jsonl-refused");
    let source = format!("{MASK}expect mask(3, 1) == 1;\n");
    let run = rill_test_jsonl(&workspace, &source);
    let identity = workspace.identity(&run.entry);
    workspace.assert_unsupported_shape(&run.output, &identity, (1, 45), (MASK.trim_end(), "a & b"));
    let place = location(&identity, "8b01d89c80e6ffaf", (44, 49), (1, 45), (1, 50));
    let diagnostic = format!(
        "\"diagnostic\":{{\"code\":\"R0605\",\"severity\":\"error\",\"message\":\"valid source whose shape the compiler cannot compile yet\",\"primary\":{{\"location\":{place},\"label\":\"\"}},\"related\":[],\"notes\":[],\"help\":[],\"suggestions\":[]}}"
    );
    assert_eq!(
        without_the_run_id(&run.lines),
        [
            record(1, "diagnostic", &diagnostic),
            record(
                2,
                "summary",
                &summary("frontEnd", "rejected", &counts(1, 0, 0, 0, 0), "")
            ),
        ]
    );
    workspace.assert_no_scratch();
}

#[test]
fn a_finding_with_help_writes_the_help_in_its_diagnostic_record() {
    let workspace = Workspace::new("test-jsonl-help");
    let run = rill_test_jsonl(&workspace, "import std::result::Err;\nlet f = Err;\n");
    let identity = workspace.identity(&run.entry);
    assert_eq!(run.output.status.code(), Some(1), "{}", stderr(&run.output));
    let place = location(&identity, "a6bc8ece6bcd6818", (33, 36), (2, 9), (2, 12));
    let diagnostic = format!(
        "\"diagnostic\":{{\"code\":\"R0408\",\"severity\":\"error\",\"message\":\"Err is not a function value\",\"primary\":{{\"location\":{place},\"label\":\"\"}},\"related\":[],\"notes\":[],\"help\":[\"write (value) => Err(value) to adapt it\"],\"suggestions\":[]}}"
    );
    assert_eq!(
        without_the_run_id(&run.lines),
        [
            record(1, "diagnostic", &diagnostic),
            record(
                2,
                "summary",
                &summary("frontEnd", "rejected", &counts(1, 0, 0, 0, 0), "")
            ),
        ]
    );
    workspace.assert_no_scratch();
}

#[test]
fn an_ended_early_run_writes_the_results_read_and_a_failed_summary_naming_the_first_without_a_record()
 {
    let workspace = Workspace::new("test-jsonl-ended-early");
    let source = format!("{ADD}expect add(1, 2) == 3;\n{OVERFLOW}expect true;\n");
    let run = rill_test_jsonl(&workspace, &source);
    let identity = workspace.identity(&run.entry);
    assert_eq!(run.output.status.code(), Some(1), "{}", stderr(&run.output));
    let digest = "0f92f676a9e115a0";
    let first = location(&identity, digest, (59, 73), (2, 8), (2, 22));
    let next = location(&identity, digest, (82, 108), (3, 8), (3, 34));
    let unrecorded = format!(
        ",\"reason\":\"panicked\",\"firstUnrecorded\":{{\"id\":\"{}#82-108\",\"location\":{next},\"expression\":\"add(2147483647i32, 1) == 0\"}}",
        file_uri(&identity)
    );
    assert_eq!(
        without_the_run_id(&run.lines),
        [
            record(
                1,
                "expectationResult",
                &expectation(&identity, (59, 73), &first, "add(1, 2) == 3", "passed", "")
            ),
            record(
                2,
                "summary",
                &summary(
                    "expectations",
                    "failed",
                    &counts(0, 3, 1, 1, 0),
                    &unrecorded
                )
            ),
        ]
    );
    assert!(stderr(&run.output).starts_with("panic: attempt to add with overflow\n"));
    workspace.assert_no_scratch();
}

#[test]
fn jsonl_without_a_report_file_or_with_standard_output_as_the_file_exits_2_and_checks_nothing() {
    let workspace = Workspace::new("test-jsonl-no-file");
    let entry = workspace.entry("main.rill", "expect false;\nlet x: bool = 1i32;\n");
    let before = workspace.files();
    for (args, expected) in [
        (
            vec!["test", "--report-format", "jsonl", &entry],
            "error[R0603]: test JSONL needs --report-file <path> naming a file, not standard output\n",
        ),
        (
            vec![
                "test",
                "--report-format",
                "jsonl",
                "--report-file",
                "-",
                &entry,
            ],
            "error[R0603]: test JSONL needs --report-file <path> naming a file, not standard output\n",
        ),
        (
            vec!["test", "--report-file", "report.jsonl", &entry],
            "error[R0603]: --report-file applies only to --report-format jsonl\n",
        ),
        (
            vec![
                "test",
                "--report-format",
                "csv",
                "--report-file",
                "report.jsonl",
                &entry,
            ],
            "Error: couldn't parse `csv`: expected human or jsonl, got \"csv\"\n",
        ),
        (
            vec!["test", "--report-format", "jsonl", "--report-file"],
            "Error: `--report-file` requires an argument `<path>`\n",
        ),
        (
            vec!["test", "--color", "never", &entry],
            "Error: `--color` is not expected in this context\n",
        ),
        (
            vec![
                "test",
                "--report-format",
                "jsonl",
                "--report-file",
                "report.jsonl",
                &entry,
                "extra",
            ],
            "Error: `extra` is not expected in this context\n",
        ),
    ] {
        let output = workspace.rill(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
        let report = stderr(&output);
        assert_eq!(report, expected, "{args:?}");
        assert_eq!(report.lines().count(), 1, "{args:?}");
        workspace.assert_no_scratch();
        assert_eq!(workspace.files(), before, "{args:?}");
    }
    let passing = workspace.entry("passing.rill", "expect true;\n");
    let control = workspace.rill(&[
        "test",
        "--report-format",
        "jsonl",
        "--report-file",
        "report.jsonl",
        &passing,
    ]);
    assert_eq!(control.status.code(), Some(0), "{}", stderr(&control));
    validate_report(&workspace.work.join("report.jsonl"));
}

#[test]
fn a_report_file_that_is_the_entry_a_toolchain_file_or_a_directory_exits_2_and_changes_nothing() {
    let workspace = Workspace::new("test-jsonl-bad-sink");
    let entry = workspace.entry("main.rill", "expect true;\n");
    let before = fs::read(workspace.work.join(&entry)).unwrap();
    let prefix = workspace.rill.parent().and_then(Path::parent).unwrap();
    let toolchain = prefix.join("lib/rill/report.jsonl");
    let control = workspace.rill(&[
        "test",
        "--report-format",
        "jsonl",
        "--report-file",
        "report.jsonl",
        &entry,
    ]);
    assert_eq!(control.status.code(), Some(0), "{}", stderr(&control));
    validate_report(&workspace.work.join("report.jsonl"));
    for sink in [
        entry.clone(),
        workspace.identity(&entry),
        "app".to_owned(),
        toolchain.display().to_string(),
    ] {
        let output = workspace.rill(&[
            "test",
            "--report-format",
            "jsonl",
            "--report-file",
            &sink,
            &entry,
        ]);
        assert_eq!(output.status.code(), Some(2), "{sink}: {}", stderr(&output));
        assert!(output.stdout.is_empty(), "{sink}: {output:?}");
        assert_eq!(stderr(&output).lines().count(), 1, "{sink}");
        assert_eq!(
            fs::read(workspace.work.join(&entry)).unwrap(),
            before,
            "{sink}"
        );
        assert!(!toolchain.exists(), "{sink}");
        workspace.assert_no_scratch();
    }
}

#[test]
fn a_report_file_that_is_standard_output_standard_error_or_an_imported_module_exits_2() {
    let workspace = Workspace::new("test-jsonl-stream-sink");
    let lib = "export function one(): i32 { return 1; }\n";
    workspace.entry("lib.rill", lib);
    let entry = workspace.entry("main.rill", "import lib::one;\nexpect one() == 1;\n");
    for sink in ["/dev/stdout", "/dev/stderr", "app/lib.rill"] {
        let output = workspace.rill(&[
            "test",
            "--report-format",
            "jsonl",
            "--report-file",
            sink,
            &entry,
        ]);
        assert_eq!(output.status.code(), Some(2), "{sink}: {}", stderr(&output));
        assert!(output.stdout.is_empty(), "{sink}: {output:?}");
        assert_eq!(stderr(&output).lines().count(), 1, "{sink}");
        assert_eq!(
            fs::read_to_string(workspace.work.join("app/lib.rill")).unwrap(),
            lib,
            "{sink}"
        );
        workspace.assert_no_scratch();
    }
}

#[test]
fn the_null_device_is_a_report_file_even_when_standard_output_is_the_null_device() {
    let workspace = Workspace::new("test-jsonl-null-sink");
    let entry = workspace.entry("main.rill", "expect true;\n");
    for sink in ["/dev/null", "/dev//null", "/dev/../dev/null"] {
        let output = workspace.rill_with_standard_output_null(&[
            "test",
            "--report-format",
            "jsonl",
            "--report-file",
            sink,
            &entry,
        ]);
        assert_eq!(output.status.code(), Some(0), "{sink}: {}", stderr(&output));
        assert_eq!(
            stderr(&output).lines().last(),
            Some("rill: 1 discovered, 1 evaluated, 1 passed, 0 failed"),
            "{sink}"
        );
        workspace.assert_no_scratch();
    }
}

#[test]
fn a_report_file_naming_a_standard_stream_is_accepted_only_when_that_stream_is_the_null_device() {
    let workspace = Workspace::new("test-jsonl-stream-null");
    let entry = workspace.entry("main.rill", "expect true;\n");
    let files = workspace.files();
    for (descriptor, sinks) in [
        (1, ["/dev/stdout", "/dev/fd/1"]),
        (2, ["/dev/stderr", "/dev/fd/2"]),
    ] {
        for sink in sinks {
            let output = workspace.rill_with_stream_null(
                descriptor,
                &[
                    "test",
                    "--report-format",
                    "jsonl",
                    "--report-file",
                    sink,
                    &entry,
                ],
            );
            assert_eq!(output.status.code(), Some(0), "{sink}: {}", stderr(&output));
            assert_eq!(workspace.files(), files, "{sink}");
            workspace.assert_no_scratch();
        }
    }
    let captured = workspace.work.join("standard-output");
    for sink in ["/dev/stdout", "/dev/fd/1"] {
        let args = [
            "test",
            "--report-format",
            "jsonl",
            "--report-file",
            sink,
            &entry,
        ];
        let piped = workspace.rill(&args);
        assert_eq!(piped.status.code(), Some(2), "{sink}: {}", stderr(&piped));
        assert!(piped.stdout.is_empty(), "{sink}: {piped:?}");
        assert_eq!(stderr(&piped).lines().count(), 1, "{sink}");
        let filed = workspace.rill_with_standard_output_file(&captured, &args);
        assert_eq!(filed.status.code(), Some(2), "{sink}: {}", stderr(&filed));
        assert_eq!(stderr(&filed).lines().count(), 1, "{sink}");
        assert!(fs::read(&captured).unwrap().is_empty(), "{sink}");
        fs::remove_file(&captured).unwrap();
        workspace.assert_no_scratch();
    }
}

fn expectation_places(lines: &[String]) -> Vec<(String, String)> {
    lines
        .iter()
        .filter(|line| line.contains("\"kind\":\"expectationResult\""))
        .map(|line| {
            let id = line
                .split("\"id\":\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            let status = line
                .split("\"status\":\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            (id.to_owned(), status.to_owned())
        })
        .collect()
}

#[test]
fn t08_results_follow_test_order_across_two_modules_and_the_summary_counts_are_the_records() {
    let workspace = Workspace::new("test-jsonl-two-modules");
    workspace.entry(
        "lib.rill",
        &format!("{TWICE}expect true;\nexpect  ( twice(1) == 3 ) ;\n"),
    );
    let main = "import lib::twice;\nexpect twice(2) == 4;\nexpect false;\n";
    let run = rill_test_jsonl(&workspace, main);
    let main_identity = workspace.identity(&run.entry);
    let lib_identity = workspace.identity("app/lib.rill");
    assert_eq!(run.output.status.code(), Some(1), "{}", stderr(&run.output));
    let lib_line_two = TWICE.len() + "expect ".len();
    let lib_line_three = TWICE.len() + "expect true;\n".len() + "expect  ".len();
    let found = expectation_places(&run.lines);
    assert_eq!(
        found,
        [
            (
                format!(
                    "{}#{}-{}",
                    file_uri(&lib_identity),
                    lib_line_two,
                    lib_line_two + 4
                ),
                "passed".to_owned()
            ),
            (
                format!(
                    "{}#{}-{}",
                    file_uri(&lib_identity),
                    lib_line_three,
                    lib_line_three + 17
                ),
                "failed".to_owned()
            ),
            (
                format!(
                    "{}#{}-{}",
                    file_uri(&main_identity),
                    "import lib::twice;\nexpect ".len(),
                    "import lib::twice;\nexpect ".len() + 13
                ),
                "passed".to_owned()
            ),
            (
                format!(
                    "{}#{}-{}",
                    file_uri(&main_identity),
                    "import lib::twice;\nexpect twice(2) == 4;\nexpect ".len(),
                    "import lib::twice;\nexpect twice(2) == 4;\nexpect ".len() + 5
                ),
                "failed".to_owned()
            ),
        ]
    );
    let passed = found
        .iter()
        .filter(|(_, status)| status == "passed")
        .count();
    let failed = found.len() - passed;
    let last = without_the_run_id(&run.lines).pop().unwrap();
    assert!(
        last.contains(&counts(0, 4, found.len(), passed, failed)),
        "{last}"
    );
    let sequences: Vec<String> = (1..=run.lines.len())
        .map(|n| format!("\"sequence\":\"{n}\""))
        .collect();
    for (line, sequence) in run.lines.iter().zip(&sequences) {
        assert!(line.contains(sequence), "{line}");
    }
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
fn t04_a_pass_then_an_i32_overflow_panic_then_a_third_expectation_ends_early_with_one_pass() {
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

const ALPHA: &str = "export function one(): i32 { return 1; }\nexpect one() == 1;\nexpect false;\n";
const BETA: &str = "export function two(): i32 { return 2; }\nexpect two() == 3;\nexpect true;\n";

#[test]
fn t03_the_report_order_is_the_same_whichever_order_the_entry_imports_two_modules() {
    let workspace = Workspace::new("test-import-orders");
    workspace.entry("alpha.rill", ALPHA);
    workspace.entry("beta.rill", BETA);
    let alpha = workspace.identity("app/alpha.rill");
    let beta = workspace.identity("app/beta.rill");
    let mut reports = Vec::new();
    for (name, imports) in [
        (
            "alpha-first.rill",
            "import alpha::one;\nimport beta::two;\n",
        ),
        ("beta-first.rill", "import beta::two;\nimport alpha::one;\n"),
    ] {
        let entry = workspace.entry(name, imports);
        let output = workspace.rill(&["test", &entry]);
        assert_eq!(output.status.code(), Some(1), "{name}: {}", stderr(&output));
        assert!(output.stdout.is_empty(), "{name}: {output:?}");
        reports.push(stderr(&output));
        workspace.assert_no_scratch();
    }
    assert_eq!(reports[0], reports[1]);
    assert_eq!(
        reports[0],
        format!(
            "{alpha}:2:8: pass\n{alpha}:3:8: fail: false\n{beta}:2:8: fail: two() == 3\n  left 2, right 3\n{beta}:3:8: pass\nrill: 4 discovered, 4 evaluated, 2 passed, 2 failed\n"
        )
    );
}

#[test]
fn t10_an_expectation_that_is_not_a_bool_is_a_source_finding_with_status_1_and_nothing_run() {
    let workspace = Workspace::new("test-finding");
    let before = workspace.files();
    let (entry, output) = rill_test(&workspace, "expect true;\nexpect 1u8;\n");
    let identity = workspace.identity(&entry);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        stderr(&output),
        format!(
            "error[R0101]: an expectation must be a bool\n --> {identity}:2:8\n  |\n2 | expect 1u8;\n  |        ^^^\n"
        )
    );
    assert_eq!(workspace.files(), before);
    workspace.assert_no_scratch();
}

const FAILURES: usize = 25;
const LIMIT: usize = 20;

fn omitted(count: usize, limit: usize) -> String {
    format!("rill: {count} more reports omitted; the limit is {limit}\n")
}

fn failures_between_passes() -> String {
    let mut source = String::from("expect true;\n");
    for _ in 0..FAILURES {
        source.push_str("expect false;\n");
    }
    source.push_str("expect true;\n");
    source
}

fn full_report(identity: &str) -> String {
    let mut text = format!("{identity}:1:8: pass\n");
    for line in 2..2 + FAILURES {
        text.push_str(&format!("{identity}:{line}:8: fail: false\n"));
    }
    let last = FAILURES + 2;
    text.push_str(&format!("{identity}:{last}:8: pass\n"));
    text.push_str(&format!(
        "rill: {} discovered, {} evaluated, 2 passed, {FAILURES} failed\n",
        FAILURES + 2,
        FAILURES + 2
    ));
    text
}

#[test]
fn the_human_report_prints_every_failed_expectation_and_no_omission_line() {
    let workspace = Workspace::new("test-limit-default");
    let (entry, output) = rill_test(&workspace, &failures_between_passes());
    let identity = workspace.identity(&entry);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(stderr(&output), full_report(&identity));
    assert!(!stderr(&output).contains("more reports omitted"));
    workspace.assert_no_scratch();
}

#[test]
fn max_diagnostics_is_an_unknown_option_that_checks_nothing() {
    let workspace = Workspace::new("test-max-diagnostics-unknown");
    let entry = workspace.entry("main.rill", "expect false;\nlet x: bool = 1i32;\n");
    let before = workspace.files();
    let jsonl = ["--report-format", "jsonl", "--report-file", "report.jsonl"];
    let mut with_report = vec!["test"];
    with_report.extend(jsonl);
    with_report.extend(["--max-diagnostics", "5", &entry]);
    for args in [
        vec!["test", "--max-diagnostics", "5", &entry],
        vec!["test", "--max-diagnostics", &entry],
        with_report,
    ] {
        let output = workspace.rill(&args);
        let control = workspace.rill(&["test", "--frobnicate", "x", &entry]);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
        assert_eq!(
            stderr(&output),
            stderr(&control).replace("--frobnicate", "--max-diagnostics"),
            "{args:?}"
        );
        assert!(
            !stderr(&output).contains("error["),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).contains("--max-diagnostics"),
            "{args:?}: {}",
            stderr(&output)
        );
        assert_eq!(stderr(&output).lines().count(), 1, "{args:?}");
    }
    assert_eq!(workspace.files(), before);
    workspace.assert_no_scratch();
}

#[test]
fn a_jsonl_report_and_the_human_report_each_keep_every_failed_expectation() {
    let workspace = Workspace::new("test-limit-jsonl-keeps");
    let entry = workspace.entry("main.rill", &failures_between_passes());
    let output = workspace.rill(&[
        "test",
        "--report-format",
        "jsonl",
        "--report-file",
        "report.jsonl",
        &entry,
    ]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(
        stderr(&output),
        full_report(&workspace.identity(&entry)),
        "{}",
        stderr(&output)
    );
    let report = workspace.work.join("report.jsonl");
    validate_report(&report);
    let records = fs::read_to_string(&report).unwrap();
    assert_eq!(
        records.matches("\"status\":\"failed\"").count(),
        FAILURES,
        "{records}"
    );
}

#[test]
fn refusing_findings_stop_at_twenty_and_say_how_many_they_omitted() {
    let workspace = Workspace::new("test-limit-findings");
    let source = "expect 1u8;\n".repeat(FAILURES);
    let entry = workspace.entry("main.rill", &source);
    let before = workspace.files();
    let output = workspace.rill(&["test", &entry]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let report = stderr(&output);
    assert_eq!(report.matches("error[R0101]").count(), LIMIT, "{report}");
    assert!(
        report.ends_with(&omitted(FAILURES - LIMIT, LIMIT)),
        "{report}"
    );
    assert_eq!(workspace.files(), before);
    workspace.assert_no_scratch();
}

fn failing_cc(workspace: &Workspace) -> String {
    let directory = workspace.work.join("fake-bin");
    fs::create_dir_all(&directory).unwrap();
    let cc = directory.join("cc");
    fs::write(&cc, "#!/bin/sh\necho 'link error' >&2\nexit 1\n").unwrap();
    fs::set_permissions(&cc, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    directory.into_os_string().into_string().unwrap()
}

#[test]
fn a_test_program_that_cannot_be_started_exits_1_as_an_io_failure_and_leaves_no_scratch() {
    let workspace = Workspace::new("test-program-not-executable");
    let entry = workspace.entry("main.rill", "expect false;\n");
    let before = workspace.files();
    let directory = workspace.work.join("fake-bin");
    fs::create_dir_all(&directory).unwrap();
    let cc = directory.join("cc");
    fs::write(&cc, "#!/bin/sh\n: > \"$2\"\n").unwrap();
    fs::set_permissions(&cc, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let path = directory.into_os_string().into_string().unwrap();
    let output = workspace.command(&workspace.rill, &["test", &entry], Some(&path));
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        stderr(&output),
        "error[R0604]: cannot run the test program: Permission denied (os error 13)\n"
    );
    workspace.assert_no_scratch();
    fs::remove_dir_all(workspace.work.join("fake-bin")).unwrap();
    assert_eq!(workspace.files(), before);
}

#[test]
fn t10_a_build_that_fails_exits_1_and_runs_no_test() {
    let workspace = Workspace::new("test-build-fails");
    let entry = workspace.entry("main.rill", "expect false;\n");
    let path = failing_cc(&workspace);
    let before = workspace.files();
    for (name, path, text) in [
        (
            "a cc that fails",
            path.as_str(),
            "error[R0604]: cc failed to link the program (exit status: 1)\nlink error\n",
        ),
        (
            "no cc",
            "",
            "error[R0602]: cannot run cc: No such file or directory (os error 2)\n",
        ),
    ] {
        let output = workspace.command(&workspace.rill, &["test", &entry], Some(path));
        assert_eq!(output.status.code(), Some(1), "{name}: {}", stderr(&output));
        assert!(output.stdout.is_empty(), "{name}: {output:?}");
        assert_eq!(stderr(&output), text, "{name}");
        workspace.assert_no_scratch();
        assert_eq!(workspace.files(), before, "{name}");
    }
}

#[test]
fn a_test_program_that_writes_with_standard_output_closed_panics_and_the_run_ends_early_with_status_1()
 {
    let workspace = Workspace::new("test-stdout-closed");
    let source = format!(
        "{LOG}function seen(n: i32): i32 {{ log(\"seen\"); return n; }}\nexpect true;\nexpect seen(1) == 1;\nexpect true;\n"
    );
    let entry = workspace.entry("main.rill", &source);
    let identity = workspace.identity(&entry);
    let before = workspace.files();
    let open = workspace.rill(&["test", &entry]);
    assert_eq!(open.status.code(), Some(0), "{}", stderr(&open));
    assert_eq!(open.stdout, b"seen\n");
    let output = workspace.command_with_closed(&workspace.rill, &["test", &entry], &[1]);
    let report = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{report}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(report.starts_with(NOT_WRITABLE), "{report}");
    assert!(report.contains("ended early"), "{report}");
    assert!(
        report.contains(&format!("{identity}:3:8: pass")),
        "{report}"
    );
    assert!(
        report.contains(&format!("{identity}:4:8: seen(1) == 1")),
        "{report}"
    );
    assert_has_no_record_at(&report, &format!("{identity}:4:8"));
    assert_has_no_record_at(&report, &format!("{identity}:5:8"));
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
    assert_eq!(workspace.files(), before);
}

#[test]
fn rill_tests_own_errors_reach_standard_error_when_standard_output_is_closed() {
    let workspace = Workspace::new("test-errors-stdout-closed");
    let unsupported = workspace.entry("main.rill", &format!("{MASK}expect mask(3, 1) == 1;\n"));
    let finding = workspace.entry("finding.rill", "expect 1u8;\n");
    let absent = workspace.work.join("absent.rill");
    let cases: [(&[&str], i32, &str, bool); 5] = [
        (&["test", &unsupported], 1, "R0605", false),
        (&["test", &finding], 1, "R0101", false),
        (&["test", absent.to_str().unwrap()], 2, "absent.rill", false),
        (
            &["test"],
            2,
            "Error: expected `<entry>`, pass `--help` for usage information",
            true,
        ),
        (
            &["test", &finding, "extra"],
            2,
            "Error: `extra` is not expected in this context",
            true,
        ),
    ];
    for (args, status, text, parse_error) in cases {
        let output = workspace.command_with_closed(&workspace.rill, args, &[1]);
        assert_eq!(
            output.status.code(),
            Some(status),
            "{args:?}: {}",
            stderr(&output)
        );
        let report = stderr(&output);
        assert!(report.contains(text), "{args:?}: {report}");
        if parse_error {
            assert!(!report.contains("error["), "{args:?}: {report}");
        }
        workspace.assert_no_scratch();
    }
}

#[test]
fn rill_tests_own_errors_keep_their_status_when_standard_error_is_closed() {
    let workspace = Workspace::new("test-errors-stderr-closed");
    let unsupported = workspace.entry("main.rill", &format!("{MASK}expect mask(3, 1) == 1;\n"));
    let finding = workspace.entry("finding.rill", "expect 1u8;\n");
    let absent = workspace.work.join("absent.rill");
    let cases: [(&[&str], i32); 5] = [
        (&["test", &unsupported], 1),
        (&["test", &finding], 1),
        (&["test", absent.to_str().unwrap()], 2),
        (&["test"], 2),
        (&["test", &finding, "extra"], 2),
    ];
    for (args, status) in cases {
        let output = workspace.command_with_closed(&workspace.rill, args, &[2]);
        assert_eq!(output.status.code(), Some(status), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
        workspace.assert_no_scratch();
    }
}

#[test]
fn an_interrupt_or_a_termination_of_rill_test_ends_the_program_reports_what_was_read_and_exits_130_or_143()
 {
    for (name, signal, status) in [("int", libc::SIGINT, 130), ("term", libc::SIGTERM, 143)] {
        let workspace = Workspace::new(&format!("test-interrupt-{name}"));
        let source = never_finishing_suite();
        let entry = workspace.entry("main.rill", &source);
        let before = workspace.files();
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
        let interrupted = Instant::now();
        // SAFETY: `kill` takes a process id and a signal number and touches no memory.
        let sent = unsafe { libc::kill(i32::try_from(running.0.id()).unwrap(), signal) };
        assert_eq!(sent, 0, "{name}");
        let mut stderr = running.0.stderr.take().unwrap();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut report = String::new();
            let _ = stderr.read_to_string(&mut report);
            let _ = sender.send(report);
        });
        let report = receiver
            .recv_timeout(Duration::from_secs(20))
            .unwrap_or_else(|_| {
                panic!(
                    "{name}: rill test did not end within 20 s of the signal; \
                     is the signal ignored by the process that started this test?"
                )
            });
        let exited = running.0.wait().unwrap();
        assert!(
            interrupted.elapsed() < Duration::from_secs(20),
            "{name}: the waiting program was not stopped"
        );
        assert_eq!(exited.code(), Some(status), "{name}: {exited:?}: {report}");
        assert!(report.contains("ended early"), "{name}: {report}");
        assert_eq!(counted(&report, "discovered"), 3, "{name}: {report}");
        assert!(counted(&report, "evaluated") <= 1, "{name}: {report}");
        assert_eq!(counted(&report, "failed"), 0, "{name}: {report}");
        // SAFETY: signal 0 only checks that the process id exists.
        let alive = unsafe { libc::kill(program, 0) } == 0;
        assert!(!alive, "{name}: the test program is still running");
        workspace.assert_no_scratch();
        assert_eq!(workspace.files(), before, "{name}");
    }
}

fn rill_test_signalled_with_both_together(name: &str, order: &str, first: i32, second: i32) {
    let workspace = Workspace::new(name);
    let source = never_finishing_suite();
    let entry = workspace.entry("main.rill", &source);
    let before = workspace.files();
    let mut command = Command::new(&workspace.rill);
    command
        .args(["test", &entry])
        .current_dir(&workspace.work)
        .env("TMPDIR", &workspace.temporary)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut running =
        RunningRillTest(rill_test_support::spawn_staged(&mut command).expect("start rill test"));
    let program = running.test_program(&workspace.temporary);
    let interrupted = Instant::now();
    // SAFETY: `kill` takes a process id and a signal number and touches no memory.
    let sent = unsafe { libc::kill(i32::try_from(running.0.id()).unwrap(), first) };
    assert_eq!(sent, 0, "{order}");
    // SAFETY: `kill` takes a process id and a signal number and touches no memory.
    let sent = unsafe { libc::kill(i32::try_from(running.0.id()).unwrap(), second) };
    assert_eq!(sent, 0, "{order}");
    let mut stderr = running.0.stderr.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut report = String::new();
        let _ = stderr.read_to_string(&mut report);
        let _ = sender.send(report);
    });
    let report = receiver
        .recv_timeout(Duration::from_secs(20))
        .unwrap_or_else(|_| {
            panic!(
                "{order}: rill test did not end within 20 s of the signal; \
                 is the signal ignored by the process that started this test?"
            )
        });
    let exited = running.0.wait().unwrap();
    assert!(
        interrupted.elapsed() < Duration::from_secs(20),
        "{order}: the waiting program was not stopped"
    );
    let code = exited.code();
    assert!(
        code == Some(130) || code == Some(143),
        "{order}: expected exit 130 or 143, got {exited:?}: {report}"
    );
    assert!(report.contains("ended early"), "{order}: {report}");
    // SAFETY: signal 0 only checks that the process id exists.
    let alive = unsafe { libc::kill(program, 0) } == 0;
    assert!(!alive, "{order}: the test program is still running");
    workspace.assert_no_scratch();
    assert_eq!(workspace.files(), before, "{order}");
}

#[test]
fn an_interrupt_and_a_termination_together_of_rill_test_end_the_program_and_exit_130_or_143() {
    rill_test_signalled_with_both_together(
        "test-interrupt-together-int-term",
        "interrupt then termination",
        libc::SIGINT,
        libc::SIGTERM,
    );
}

#[test]
fn a_termination_and_an_interrupt_together_of_rill_test_end_the_program_and_exit_130_or_143() {
    rill_test_signalled_with_both_together(
        "test-interrupt-together-term-int",
        "termination then interrupt",
        libc::SIGTERM,
        libc::SIGINT,
    );
}
