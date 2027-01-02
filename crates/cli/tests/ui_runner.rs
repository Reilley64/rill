mod ui_support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn scratch(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rill-ui-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn stub_rill(root: &Path, body: &str) -> PathBuf {
    let path = root.join("rill-stub");
    fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn a_check_pass_file_passes() {
    let root = scratch("check-pass");
    let tree = root.join("tree");
    fs::create_dir_all(tree.join("demo")).unwrap();
    fs::write(
        tree.join("demo/pass.rill"),
        "//@ check-pass\nlet x = 1i32;\n",
    )
    .unwrap();
    let rill = stub_rill(&root, "exit 0\n");
    let work = root.join("work");
    fs::create_dir_all(&work).unwrap();
    let mut out: Vec<u8> = Vec::new();
    let code = ui_support::run(ui_support::Config {
        tree: &tree,
        rill: &rill,
        work: &work,
        llvm: false,
        filter: None,
        bless: false,
        ci: false,
        threads: 8,
        out: &mut out,
    });
    let text = String::from_utf8(out).unwrap();
    let _ = fs::remove_dir_all(&root);
    assert_eq!(code, ExitCode::SUCCESS, "{text}");
    assert!(text.contains("test demo/pass ... ok\n"), "{text}");
    assert!(text.contains("test result: ok. 1 passed"), "{text}");
}

const REPORT: &str = "error[R0100]: the type of this value is not the type expected here\n --> $DIR/x.rill:2:8\n  |\n2 | expect 1i32 == true;\n  |        ^^^^\n";

fn stub_check(report: &str, status: i32) -> String {
    format!("cat <<'RILL_EOF' >&2\n{report}RILL_EOF\nexit {status}\n")
}

fn run_case(name: &str, body: &str, saved: Option<&str>, stub: &str) -> (ExitCode, String) {
    let root = scratch(name);
    let tree = root.join("tree");
    fs::create_dir_all(tree.join("demo")).unwrap();
    fs::write(tree.join("demo/x.rill"), body).unwrap();
    if let Some(saved) = saved {
        fs::write(tree.join("demo/x.stderr"), saved).unwrap();
    }
    let rill = stub_rill(&root, stub);
    let work = root.join("work");
    fs::create_dir_all(&work).unwrap();
    let mut out: Vec<u8> = Vec::new();
    let code = ui_support::run(ui_support::Config {
        tree: &tree,
        rill: &rill,
        work: &work,
        llvm: false,
        filter: None,
        bless: false,
        ci: false,
        threads: 8,
        out: &mut out,
    });
    let text = String::from_utf8(out).unwrap();
    let _ = fs::remove_dir_all(&root);
    (code, text)
}

#[test]
fn a_comment_matching_its_finding_passes() {
    let (code, text) = run_case(
        "match",
        "//@ check-fail\nexpect 1i32 == true;\n//~^ ERROR R0100 the type of this value\n",
        Some(REPORT),
        &stub_check(REPORT, 1),
    );
    assert_eq!(code, ExitCode::SUCCESS, "{text}");
    assert!(text.contains("test demo/x ... ok\n"), "{text}");
}

#[test]
fn a_wrong_code_fails() {
    let (code, text) = run_case(
        "wrong-code",
        "//@ check-fail\nexpect 1i32 == true;\n//~^ ERROR R0105 the type of this value\n",
        Some(REPORT),
        &stub_check(REPORT, 1),
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("FAILED"), "{text}");
    assert!(text.contains("R0105"), "{text}");
}

#[test]
fn a_missing_comment_fails() {
    let (code, text) = run_case(
        "missing-comment",
        "//@ check-fail\nexpect 1i32 == true;\n",
        Some(REPORT),
        &stub_check(REPORT, 1),
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("FAILED"), "{text}");
    assert!(text.contains("R0100"), "{text}");
}

#[test]
fn a_check_fail_file_with_no_comment_fails() {
    let (code, text) = run_case(
        "no-comment-no-finding",
        "//@ check-fail\nlet x = 1i32;\n",
        None,
        &stub_check("", 1),
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("FAILED"), "{text}");
    assert!(text.contains("no comment"), "{text}");
}

#[test]
fn an_extra_comment_fails() {
    let (code, text) = run_case(
        "extra-comment",
        "//@ check-fail\nexpect 1i32 == true;\n//~^ ERROR R0100 the type of this value\n//~ ERROR R0001 expected expression\n",
        Some(REPORT),
        &stub_check(REPORT, 1),
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("FAILED"), "{text}");
    assert!(text.contains("R0001"), "{text}");
}

#[test]
fn a_comment_on_the_wrong_line_fails() {
    let (code, text) = run_case(
        "wrong-line",
        "//@ check-fail\nexpect 1i32 == true;\n//~^^ ERROR R0100 the type of this value\n",
        Some(REPORT),
        &stub_check(REPORT, 1),
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("FAILED"), "{text}");
    assert!(
        text.contains("comment at x.rill:1 matches no finding"),
        "{text}"
    );
    assert!(
        text.contains("the finding at x.rill:2 has no comment"),
        "{text}"
    );
}

#[test]
fn a_changed_report_fails_with_a_diff() {
    let saved = "error[R0100]: a different report\n --> $DIR/x.rill:2:8\n  |\n2 | expect 1i32 == true;\n  |        ^^^^\n";
    let (code, text) = run_case(
        "changed-report",
        "//@ check-fail\nexpect 1i32 == true;\n//~^ ERROR R0100 the type of this value\n",
        Some(saved),
        &stub_check(REPORT, 1),
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("-error[R0100]: a different report"), "{text}");
    assert!(
        text.contains("+error[R0100]: the type of this value is not the type expected here"),
        "{text}"
    );
}

#[test]
fn a_changed_status_fails() {
    let (code, text) = run_case(
        "changed-status",
        "//@ check-fail\nexpect 1i32 == true;\n//~^ ERROR R0100 the type of this value\n",
        Some(REPORT),
        &stub_check(REPORT, 0),
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("check exited 0"), "{text}");
}

fn run_tree(name: &str, files: &[(&str, &str)], filter: Option<&str>) -> (ExitCode, String) {
    let root = scratch(name);
    let tree = root.join("tree");
    fs::create_dir_all(&tree).unwrap();
    for (rel, body) in files {
        let path = tree.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, body).unwrap();
    }
    let rill = stub_rill(&root, "exit 0\n");
    let work = root.join("work");
    fs::create_dir_all(&work).unwrap();
    let mut out: Vec<u8> = Vec::new();
    let code = ui_support::run(ui_support::Config {
        tree: &tree,
        rill: &rill,
        work: &work,
        llvm: false,
        filter,
        bless: false,
        ci: false,
        threads: 8,
        out: &mut out,
    });
    let text = String::from_utf8(out).unwrap();
    let _ = fs::remove_dir_all(&root);
    (code, text)
}

#[test]
fn an_orphan_saved_file_fails() {
    let (code, text) = run_tree(
        "orphan",
        &[
            ("demo/x.rill", "//@ check-pass\nlet x = 1i32;\n"),
            ("demo/gone.stderr", "an old report\n"),
        ],
        None,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("demo/gone.stderr"), "{text}");
}

#[test]
fn a_saved_file_of_a_kind_the_directive_never_produces_fails() {
    let (code, text) = run_tree(
        "wrong-kind",
        &[
            ("demo/x.rill", "//@ check-fail\nexpect 1i32 == true;\n"),
            ("demo/x.run.stdout", "noise\n"),
        ],
        None,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("demo/x.run.stdout"), "{text}");
}

#[test]
fn an_empty_saved_file_fails() {
    let (code, text) = run_tree(
        "empty-saved",
        &[
            ("demo/x.rill", "//@ check-pass\nlet x = 1i32;\n"),
            ("demo/x.stderr", ""),
        ],
        None,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("demo/x.stderr"), "{text}");
}

#[test]
fn a_stray_file_fails() {
    let (code, text) = run_tree(
        "stray",
        &[
            ("demo/x.rill", "//@ check-pass\nlet x = 1i32;\n"),
            ("demo/notes.txt", "hello\n"),
        ],
        None,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("demo/notes.txt"), "{text}");
}

#[test]
fn a_duplicate_name_fails() {
    let (code, text) = run_tree(
        "duplicate",
        &[
            ("demo/x.rill", "//@ check-pass\nlet x = 1i32;\n"),
            ("demo/x/main.rill", "//@ check-pass\nlet x = 1i32;\n"),
        ],
        None,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("demo/x"), "{text}");
}

#[test]
fn an_unknown_directive_fails() {
    let (code, text) = run_tree(
        "unknown-directive",
        &[("demo/x.rill", "//@ check-maybe\nlet x = 1i32;\n")],
        None,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("demo/x"), "{text}");
}

#[test]
fn a_directory_without_main_fails() {
    let (code, text) = run_tree(
        "no-main",
        &[("demo/x/helper.rill", "export function h(): void { }\n")],
        None,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("demo/x"), "{text}");
}

#[test]
fn no_files_found_fails() {
    let (code, text) = run_tree("empty-tree", &[], None);
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("no test files found"), "{text}");
}

#[test]
fn a_run_fail_status_zero_is_not_a_directive() {
    for status in ["0", "+0", "-0", "00"] {
        let (code, text) = run_tree(
            &format!("run-fail-zero-{status}"),
            &[(
                "demo/x.rill",
                &format!("//@ run-fail status={status}\nlet x = 1i32;\n"),
            )],
            None,
        );
        assert_eq!(code, ExitCode::from(101), "status={status}: {text}");
        assert!(
            text.contains("the first line is not a directive"),
            "status={status}: {text}"
        );
    }
}

#[test]
fn a_filter_that_matches_nothing_fails() {
    let (code, text) = run_tree(
        "no-match",
        &[("demo/x.rill", "//@ check-pass\nlet x = 1i32;\n")],
        Some("nope"),
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("nope"), "{text}");
}

#[test]
fn output_where_none_is_expected_fails() {
    let (code, text) = run_case(
        "unexpected-output",
        "//@ check-pass\nlet x = 1i32;\n",
        None,
        "echo noise\nexit 0\n",
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("check printed standard output"), "{text}");
}

fn run_tree_kept(
    name: &str,
    files: &[(&str, &str)],
    stub: &str,
    bless: bool,
    ci: bool,
) -> (ExitCode, String, std::path::PathBuf) {
    run_tree_kept_with(name, files, stub, bless, ci, false)
}

fn run_tree_kept_with(
    name: &str,
    files: &[(&str, &str)],
    stub: &str,
    bless: bool,
    ci: bool,
    llvm: bool,
) -> (ExitCode, String, std::path::PathBuf) {
    let root = scratch(name);
    let tree = root.join("tree");
    fs::create_dir_all(&tree).unwrap();
    for (rel, body) in files {
        let path = tree.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, body).unwrap();
    }
    let rill = stub_rill(&root, stub);
    let work = root.join("work");
    fs::create_dir_all(&work).unwrap();
    let mut out: Vec<u8> = Vec::new();
    let code = ui_support::run(ui_support::Config {
        tree: &tree,
        rill: &rill,
        work: &work,
        llvm,
        filter: None,
        bless,
        ci,
        threads: 8,
        out: &mut out,
    });
    let text = String::from_utf8(out).unwrap();
    (code, text, root)
}

fn stub_router(bodies: &[(&str, &str)]) -> String {
    let mut script = String::from("#!/bin/sh\ncase \"$1\" in\n");
    for (command, body) in bodies {
        script.push_str(&format!("{command})\n{body}\n;;\n"));
    }
    script.push_str("esac\n");
    script
}

const RUN_BODY: &str = "//@ run-pass\nimport std::log;\nlog(\"computed\");\n";

#[test]
fn run_pass_runs_check_build_and_run() {
    let stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("run", "printf 'computed\\n'"),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "run-pass",
        &[
            ("demo/x.rill", RUN_BODY),
            ("demo/x.run.stdout", "computed\n"),
        ],
        &stub,
        false,
        false,
        true,
    );
    assert_eq!(code, ExitCode::SUCCESS, "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_check_problem_and_a_run_difference_are_both_printed() {
    let stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("run", "printf 'other\\n'"),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "check-and-run-problems",
        &[
            ("demo/x.rill", RUN_BODY),
            ("demo/x.stderr", "stale\n"),
            ("demo/x.run.stdout", "computed\n"),
        ],
        &stub,
        false,
        false,
        true,
    );
    let _ = fs::remove_dir_all(&root);
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("the check report differs"), "{text}");
    assert!(text.contains("the run standard output differs"), "{text}");
}

#[test]
fn a_changed_run_stdout_survives_a_bless() {
    let stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("run", "printf 'other\\n'"),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "bless-run-stdout",
        &[
            ("demo/x.rill", RUN_BODY),
            ("demo/x.run.stdout", "computed\n"),
        ],
        &stub,
        true,
        false,
        true,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("test demo/x ... FAILED"), "{text}");
    assert!(
        text.contains("delete demo/x.run.stdout and bless again"),
        "{text}"
    );
    assert_eq!(
        fs::read_to_string(root.join("tree/demo/x.run.stdout")).unwrap(),
        "computed\n"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_changed_run_stderr_survives_a_bless() {
    let stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("run", "printf 'computed\\n'; printf 'new warning\\n' >&2"),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "bless-run-stderr",
        &[
            ("demo/x.rill", RUN_BODY),
            ("demo/x.run.stderr", "old warning\n"),
        ],
        &stub,
        true,
        false,
        true,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("test demo/x ... FAILED"), "{text}");
    assert!(
        text.contains("delete demo/x.run.stderr and bless again"),
        "{text}"
    );
    assert_eq!(
        fs::read_to_string(root.join("tree/demo/x.run.stderr")).unwrap(),
        "old warning\n"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_changed_test_stderr_survives_a_bless() {
    let report = "$DIR/x.rill:3:8: pass\nrill: 1 discovered, 1 evaluated, 1 passed, 0 failed\n";
    let stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("test", &stub_report_body("a different report\n", 0)),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "bless-test-stderr",
        &[
            ("demo/x.rill", "//@ test-pass\nexpect 1i32 == 1i32;\n"),
            ("demo/x.test.stderr", report),
        ],
        &stub,
        true,
        false,
        true,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("test demo/x ... FAILED"), "{text}");
    assert!(
        text.contains("delete demo/x.test.stderr and bless again"),
        "{text}"
    );
    assert_eq!(
        fs::read_to_string(root.join("tree/demo/x.test.stderr")).unwrap(),
        report
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_run_stdout_whose_program_prints_nothing_survives_a_bless() {
    let stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("run", "exit 0"),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "bless-run-empty",
        &[
            ("demo/x.rill", RUN_BODY),
            ("demo/x.run.stdout", "computed\n"),
        ],
        &stub,
        true,
        false,
        true,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("test demo/x ... FAILED"), "{text}");
    assert!(
        text.contains("delete demo/x.run.stdout and bless again"),
        "{text}"
    );
    assert_eq!(
        fs::read_to_string(root.join("tree/demo/x.run.stdout")).unwrap(),
        "computed\n"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_missing_run_stdout_is_written_and_named_by_a_bless() {
    let stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("run", "printf 'computed\\n'"),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "bless-run-missing",
        &[("demo/x.rill", RUN_BODY)],
        &stub,
        true,
        false,
        true,
    );
    assert_eq!(code, ExitCode::SUCCESS, "{text}");
    assert!(text.contains("wrote demo/x.run.stdout"), "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_changed_stderr_is_rewritten_in_the_same_run_as_a_refused_run_file() {
    let stub = stub_router(&[
        (
            "check",
            &stub_report_body(
                "warning[R0702]: a warning\n --> $DIR/x.rill:2:1\n  |\n2 | import std::log; //~ WARN R0702 a warning\n  | ^^^^^^^^^^^^^^\n",
                0,
            ),
        ),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("run", "printf 'other\\n'"),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "bless-stderr-and-run",
        &[
            (
                "demo/x.rill",
                "//@ run-pass\nimport std::log; //~ WARN R0702 a warning\nlog(\"computed\");\n",
            ),
            ("demo/x.stderr", "stale report\n"),
            ("demo/x.run.stdout", "computed\n"),
        ],
        &stub,
        true,
        false,
        true,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("test demo/x ... FAILED"), "{text}");
    assert!(text.contains("wrote demo/x.stderr"), "{text}");
    assert_eq!(
        fs::read_to_string(root.join("tree/demo/x.run.stdout")).unwrap(),
        "computed\n"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_run_whose_stdout_differs_fails_with_a_diff() {
    let stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("run", "printf 'other\\n'"),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "run-stdout",
        &[
            ("demo/x.rill", RUN_BODY),
            ("demo/x.run.stdout", "computed\n"),
        ],
        &stub,
        false,
        false,
        true,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("-computed"), "{text}");
    assert!(text.contains("+other"), "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_build_that_reports_something_else_fails() {
    let stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "printf 'noise\\n' >&2; printf 'bin\\n' > \"$4\""),
        ("run", "printf 'computed\\n'"),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "build-reports",
        &[
            ("demo/x.rill", RUN_BODY),
            ("demo/x.run.stdout", "computed\n"),
        ],
        &stub,
        false,
        false,
        true,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("build"), "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_build_that_exits_otherwise_fails() {
    let stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "exit 2"),
        ("run", "printf 'computed\\n'"),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "build-exit",
        &[
            ("demo/x.rill", RUN_BODY),
            ("demo/x.run.stdout", "computed\n"),
        ],
        &stub,
        false,
        false,
        true,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("build exited 2"), "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_run_that_leaves_a_file_fails() {
    let stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("run", "touch stray; printf 'computed\\n'"),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "run-leaves-file",
        &[
            ("demo/x.rill", RUN_BODY),
            ("demo/x.run.stdout", "computed\n"),
        ],
        &stub,
        false,
        false,
        true,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("stray"), "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn check_fail_runs_build_and_run_with_the_same_report() {
    let stub = stub_router(&[
        ("check", &stub_report_body(REPORT, 1)),
        ("build", &stub_report_body(REPORT, 1)),
        ("run", &stub_report_body(REPORT, 1)),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "check-fail-chain",
        &[
            (
                "demo/x.rill",
                "//@ check-fail\nexpect 1i32 == true;\n//~^ ERROR R0100 the type of this value\n",
            ),
            ("demo/x.stderr", REPORT),
        ],
        &stub,
        false,
        false,
        true,
    );
    assert_eq!(code, ExitCode::SUCCESS, "{text}");
    let _ = fs::remove_dir_all(&root);
}

const CHECK_FAIL_BODY: &str =
    "//@ check-fail\nexpect 1i32 == true;\n//~^ ERROR R0100 the type of this value\n";

fn check_fail_stub(faulty: Option<(&str, &str)>) -> String {
    let bodies: Vec<(&str, String)> = ["check", "build", "run"]
        .iter()
        .map(|command| {
            let body = match faulty {
                Some((fault_command, fault)) if *command == fault_command => match fault {
                    "report" => stub_report_body("error[R9999]: a different report\n", 1),
                    "status" => "exit 0".to_owned(),
                    "stdout" => format!("echo noise; {}", stub_report_body(REPORT, 1)),
                    "file" => format!("touch stray; {}", stub_report_body(REPORT, 1)),
                    other => panic!("unknown fault {other}"),
                },
                _ => stub_report_body(REPORT, 1),
            };
            (*command, body)
        })
        .collect();
    stub_router(
        &bodies
            .iter()
            .map(|(c, b)| (*c, b.as_str()))
            .collect::<Vec<_>>(),
    )
}

#[test]
fn check_fail_fails_whenever_any_command_misbehaves() {
    let mut failures = Vec::new();
    for command in ["check", "build", "run"] {
        for fault in ["report", "status", "stdout", "file"] {
            let stub = check_fail_stub(Some((command, fault)));
            let (code, text, root) = run_tree_kept_with(
                &format!("check-fail-{command}-{fault}"),
                &[("demo/x.rill", CHECK_FAIL_BODY), ("demo/x.stderr", REPORT)],
                &stub,
                false,
                false,
                true,
            );
            let _ = fs::remove_dir_all(&root);
            if code != ExitCode::from(101) || !text.contains("test demo/x ... FAILED") {
                failures.push(format!("{command}/{fault}: exit {code:?}\n{text}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn test_pass_runs_check_build_and_test() {
    let report = "$DIR/x.rill:3:8: pass\nrill: 1 discovered, 1 evaluated, 1 passed, 0 failed\n";
    let stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("test", &stub_report_body(report, 0)),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "test-pass",
        &[
            ("demo/x.rill", "//@ test-pass\nexpect 1i32 == 1i32;\n"),
            ("demo/x.test.stderr", report),
        ],
        &stub,
        false,
        false,
        true,
    );
    assert_eq!(code, ExitCode::SUCCESS, "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn run_files_are_left_out_without_llvm() {
    let stub = stub_router(&[("check", "exit 9")]);
    let (code, text, root) = run_tree_kept_with(
        "left-out",
        &[("demo/x.rill", RUN_BODY)],
        &stub,
        false,
        false,
        false,
    );
    assert_eq!(code, ExitCode::SUCCESS, "{text}");
    assert!(text.contains("left out 1 file"), "{text}");
    assert!(text.contains("llvm"), "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_runner_runs_files_in_parallel() {
    let (code, text, root) = run_tree_kept(
        "parallel",
        &[
            ("demo/a.rill", "//@ check-pass\nlet a = 1i32;\n"),
            ("demo/b.rill", "//@ check-pass\nlet b = 1i32;\n"),
        ],
        "name=$(basename \"$2\" .rill)\nif [ \"$name\" = a ]; then other=b; else other=a; fi\ndir=${0%/*}\ntouch \"$dir/started-$name\"\ni=0\nwhile [ $i -lt 300 ] && [ ! -f \"$dir/started-$other\" ]; do\n  sleep 0.1\n  i=$((i+1))\ndone\n[ -f \"$dir/started-$other\" ] || { echo \"$name: $other never started\" >&2; exit 1; }\nexit 0\n",
        false,
        false,
    );
    assert_eq!(code, ExitCode::SUCCESS, "{text}");
    assert_eq!(
        text, "test demo/a ... ok\ntest demo/b ... ok\ntest result: ok. 2 passed; 0 failed\n",
        "{text}"
    );
    let _ = fs::remove_dir_all(&root);
}

fn stub_report_body(report: &str, status: i32) -> String {
    format!("cat <<'RILL_EOF' >&2\n{report}RILL_EOF\nexit {status}")
}

#[test]
fn bless_rewrites_a_stale_report_and_names_the_file() {
    let (code, text, root) = run_tree_kept(
        "bless-stale",
        &[
            (
                "demo/x.rill",
                "//@ check-fail\nexpect 1i32 == true;\n//~^ ERROR R0100 the type of this value\n",
            ),
            ("demo/x.stderr", "an old report\n"),
        ],
        &stub_check(REPORT, 1),
        true,
        false,
    );
    assert_eq!(code, ExitCode::SUCCESS, "{text}");
    assert!(text.contains("wrote demo/x.stderr"), "{text}");
    let saved = fs::read_to_string(root.join("tree/demo/x.stderr")).unwrap();
    assert_eq!(saved, REPORT);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bless_deletes_a_saved_file_whose_output_is_now_empty() {
    let (code, text, root) = run_tree_kept(
        "bless-empty",
        &[
            ("demo/x.rill", "//@ check-pass\nlet x = 1i32;\n"),
            ("demo/x.stderr", "an old report\n"),
        ],
        "exit 0\n",
        true,
        false,
    );
    assert_eq!(code, ExitCode::SUCCESS, "{text}");
    assert!(text.contains("deleted demo/x.stderr"), "{text}");
    assert!(!root.join("tree/demo/x.stderr").exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bless_writes_nothing_when_the_saved_file_is_correct() {
    let (code, text, root) = run_tree_kept(
        "bless-correct",
        &[
            (
                "demo/x.rill",
                "//@ check-fail\nexpect 1i32 == true;\n//~^ ERROR R0100 the type of this value\n",
            ),
            ("demo/x.stderr", REPORT),
        ],
        &stub_check(REPORT, 1),
        true,
        false,
    );
    assert_eq!(code, ExitCode::SUCCESS, "{text}");
    assert!(!text.contains("wrote "), "{text}");
    assert!(!text.contains("deleted "), "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bless_leaves_a_wrong_comment_failing() {
    let (code, text, root) = run_tree_kept(
        "bless-wrong-comment",
        &[
            (
                "demo/x.rill",
                "//@ check-fail\nexpect 1i32 == true;\n//~^ ERROR R0105 a field is missing\n",
            ),
            ("demo/x.stderr", "an old report\n"),
        ],
        &stub_check(REPORT, 1),
        true,
        false,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("matches no finding"), "{text}");
    assert!(text.contains("wrote demo/x.stderr"), "{text}");
    assert_eq!(
        fs::read_to_string(root.join("tree/demo/x.stderr")).unwrap(),
        REPORT
    );
    assert_eq!(
        fs::read_to_string(root.join("tree/demo/x.rill")).unwrap(),
        "//@ check-fail\nexpect 1i32 == true;\n//~^ ERROR R0105 a field is missing\n"
    );
    let _ = fs::remove_dir_all(&root);
}

enum SavedFault {
    Mode000,
    NonUtf8,
    Dangling,
}

fn run_case_faulted(
    name: &str,
    files: &[(&str, &str)],
    faulted: (&str, SavedFault),
    stub: &str,
    llvm: bool,
    bless: bool,
) -> (ExitCode, String, PathBuf) {
    let root = scratch(name);
    let tree = root.join("tree");
    fs::create_dir_all(tree.join("demo")).unwrap();
    for (rel, body) in files {
        let path = tree.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, body).unwrap();
    }
    let fault_path = tree.join(faulted.0);
    match faulted.1 {
        SavedFault::Mode000 => {
            fs::set_permissions(&fault_path, fs::Permissions::from_mode(0o000)).unwrap()
        }
        SavedFault::NonUtf8 => fs::write(&fault_path, [0xFFu8, 0xFE]).unwrap(),
        SavedFault::Dangling => {
            fs::remove_file(&fault_path).unwrap();
            std::os::unix::fs::symlink("no-such-target", &fault_path).unwrap();
        }
    }
    let rill = stub_rill(&root, stub);
    let work = root.join("work");
    fs::create_dir_all(&work).unwrap();
    let mut out: Vec<u8> = Vec::new();
    let code = ui_support::run(ui_support::Config {
        tree: &tree,
        rill: &rill,
        work: &work,
        llvm,
        filter: None,
        bless,
        ci: false,
        threads: 8,
        out: &mut out,
    });
    let text = String::from_utf8(out).unwrap();
    (code, text, root)
}

#[test]
fn a_bless_does_not_write_over_a_saved_file_it_cannot_read() {
    let run_stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("run", "exit 0"),
    ]);
    let cases: Vec<FaultCase<'_>> = vec![
        (
            "bless-check-mode-000",
            false,
            vec![
                ("demo/x.rill", "//@ check-pass\nlet x = 1i32;\n"),
                ("demo/x.stderr", "stale\n"),
            ],
            ("demo/x.stderr", SavedFault::Mode000),
            "exit 0\n".to_owned(),
        ),
        (
            "bless-run-stderr-dangling",
            true,
            vec![("demo/x.rill", RUN_BODY), ("demo/x.run.stderr", "stale\n")],
            ("demo/x.run.stderr", SavedFault::Dangling),
            run_stub,
        ),
    ];
    for (name, llvm, files, fault, stub) in cases {
        let saved_rel = fault.0;
        let (code, text, root) = run_case_faulted(name, &files, fault, &stub, llvm, true);
        assert_eq!(code, ExitCode::from(101), "{name}: {text}");
        assert!(text.contains("FAILED"), "{name}: {text}");
        assert!(text.contains(saved_rel), "{name}: {text}");
        assert!(
            !text.contains("wrote ") && !text.contains("deleted "),
            "{name}: {text}"
        );
        let path = root.join("tree").join(saved_rel);
        assert!(path.symlink_metadata().is_ok(), "{name}: gone");
        let _ = fs::remove_dir_all(&root);
    }
}

#[test]
fn a_report_line_the_runner_does_not_know_fails() {
    let report = format!("{REPORT}rill: a summary line the runner does not know\n");
    let (code, text) = run_case(
        "unknown-report-line",
        "//@ check-fail\nexpect 1i32 == true;\n//~^ ERROR R0100 the type of this value\n",
        Some(&report),
        &stub_check(&report, 1),
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("FAILED"), "{text}");
    assert!(
        text.contains("a summary line the runner does not know"),
        "{text}"
    );
}

#[test]
fn a_finding_the_runner_cannot_read_fails() {
    for (name, report, expected) in [
        (
            "no-location",
            "error[R0100]: the type of this value is not the type expected here\n",
            "location line the runner cannot read",
        ),
        (
            "bad-location",
            "error[R0100]: the type of this value is not the type expected here\n --> junk\n",
            "location line the runner cannot read",
        ),
        (
            "no-bracket",
            "error[ unclosed\n",
            "a finding the runner cannot read",
        ),
    ] {
        let (code, text) = run_case(
            name,
            "//@ check-pass\nlet x = 1i32;\n",
            Some(report),
            &stub_check(report, 0),
        );
        assert_eq!(code, ExitCode::from(101), "{name}: {text}");
        assert!(text.contains("FAILED"), "{name}: {text}");
        assert!(text.contains(expected), "{name}: {text}");
    }
}

#[test]
fn a_report_that_is_not_utf8_fails() {
    let (code, text) = run_case(
        "not-utf8-report",
        "//@ check-pass\nlet x = 1i32;\n",
        Some("\u{fffd}"),
        "printf '\\376' >&2\nexit 0\n",
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("FAILED"), "{text}");
    assert!(text.contains("UTF-8"), "{text}");
}

type FaultCase<'a> = (
    &'a str,
    bool,
    Vec<(&'a str, &'a str)>,
    (&'a str, SavedFault),
    String,
);

#[test]
fn a_saved_file_that_cannot_be_read_fails_and_names_it() {
    let run_stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("run", "exit 0"),
    ]);
    let cases: Vec<FaultCase<'_>> = vec![
        (
            "check-mode-000",
            false,
            vec![
                ("demo/x.rill", "//@ check-pass\nlet x = 1i32;\n"),
                ("demo/x.stderr", "stale\n"),
            ],
            ("demo/x.stderr", SavedFault::Mode000),
            "exit 0\n".to_owned(),
        ),
        (
            "check-non-utf8",
            false,
            vec![
                ("demo/x.rill", "//@ check-pass\nlet x = 1i32;\n"),
                ("demo/x.stderr", "stale\n"),
            ],
            ("demo/x.stderr", SavedFault::NonUtf8),
            "exit 0\n".to_owned(),
        ),
        (
            "check-dangling",
            false,
            vec![
                ("demo/x.rill", "//@ check-pass\nlet x = 1i32;\n"),
                ("demo/x.stderr", "stale\n"),
            ],
            ("demo/x.stderr", SavedFault::Dangling),
            "exit 0\n".to_owned(),
        ),
        (
            "run-stderr-mode-000",
            true,
            vec![("demo/x.rill", RUN_BODY), ("demo/x.run.stderr", "stale\n")],
            ("demo/x.run.stderr", SavedFault::Mode000),
            run_stub.clone(),
        ),
        (
            "run-stderr-non-utf8",
            true,
            vec![("demo/x.rill", RUN_BODY), ("demo/x.run.stderr", "stale\n")],
            ("demo/x.run.stderr", SavedFault::NonUtf8),
            run_stub.clone(),
        ),
        (
            "run-stdout-dangling",
            true,
            vec![("demo/x.rill", RUN_BODY), ("demo/x.run.stdout", "stale\n")],
            ("demo/x.run.stdout", SavedFault::Dangling),
            run_stub,
        ),
    ];
    for (name, llvm, files, fault, stub) in cases {
        let saved_rel = fault.0;
        let (code, text, root) = run_case_faulted(name, &files, fault, &stub, llvm, false);
        let _ = fs::remove_dir_all(&root);
        assert_eq!(code, ExitCode::from(101), "{name}: {text}");
        assert!(text.contains("FAILED"), "{name}: {text}");
        assert!(text.contains(saved_rel), "{name}: {text}");
    }
}

#[test]
fn ci_refuses_to_bless() {
    let (code, text, root) = run_tree_kept(
        "bless-ci",
        &[("demo/x.rill", "//@ check-pass\nlet x = 1i32;\n")],
        "exit 0\n",
        true,
        true,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("refusing to bless"), "{text}");
    assert!(!text.contains("test demo/x ..."), "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_argument_parser_reads_bless_filter_and_threads() {
    let parse = |args: Vec<&str>| ui_support::parse_args(args.into_iter().map(String::from));
    let args = parse(vec!["--bless", "demo"]).unwrap();
    assert!(args.bless);
    assert_eq!(args.filter.as_deref(), Some("demo"));
    assert_eq!(args.threads, 8);
    let args = parse(vec!["--test-threads=4"]).unwrap();
    assert_eq!(args.threads, 4);
    assert!(!args.bless);
    assert_eq!(args.filter, None);
    let args = parse(vec!["--test-threads", "16"]).unwrap();
    assert_eq!(args.threads, 16);
    for bad in [
        vec!["--nocapture"],
        vec!["--test-threads"],
        vec!["--test-threads=x"],
        vec!["--test-threads=0"],
        vec!["a", "b"],
    ] {
        let label = bad.join(" ");
        let err = match parse(bad) {
            Err(err) => err,
            Ok(_) => panic!("{label} should be a usage error"),
        };
        assert!(err.starts_with("error: "), "{err}");
    }
}

#[test]
fn a_file_named_a_rill_rill_is_an_invalid_name() {
    let (code, text) = run_tree(
        "double-suffix",
        &[("demo/a.rill.rill", "//@ check-pass\nlet x = 1i32;\n")],
        None,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("demo/a.rill.rill"), "{text}");
    assert!(text.contains("an invalid name"), "{text}");
}

#[test]
fn a_bless_writes_a_missing_sibling_when_the_other_is_refused() {
    let stub = stub_router(&[
        ("check", "exit 0"),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("run", "printf 'other\\n'; printf 'warned\\n' >&2"),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "bless-sibling-missing",
        &[
            ("demo/x.rill", RUN_BODY),
            ("demo/x.run.stdout", "computed\n"),
        ],
        &stub,
        true,
        false,
        true,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("test demo/x ... FAILED"), "{text}");
    assert_eq!(
        fs::read_to_string(root.join("tree/demo/x.run.stdout")).unwrap(),
        "computed\n"
    );
    assert!(text.contains("wrote demo/x.run.stderr"), "{text}");
    assert_eq!(
        fs::read_to_string(root.join("tree/demo/x.run.stderr")).unwrap(),
        "warned\n"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_bless_still_writes_a_missing_run_file_when_the_comment_is_wrong() {
    let stub = stub_router(&[
        (
            "check",
            &stub_report_body(
                "warning[R0702]: a warning\n --> $DIR/x.rill:2:1\n  |\n2 | import std::log;\n  | ^^^\n",
                0,
            ),
        ),
        ("build", "printf 'bin\\n' > \"$4\""),
        ("run", "printf 'computed\\n'"),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "bless-wrong-comment-missing-run",
        &[(
            "demo/x.rill",
            "//@ run-pass\nimport std::log; //~ WARN R9999 a warning\n",
        )],
        &stub,
        true,
        false,
        true,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("test demo/x ... FAILED"), "{text}");
    assert!(text.contains("matches no finding"), "{text}");
    assert!(text.contains("wrote demo/x.run.stdout"), "{text}");
    assert_eq!(
        fs::read_to_string(root.join("tree/demo/x.run.stdout")).unwrap(),
        "computed\n"
    );
    let _ = fs::remove_dir_all(&root);
}
