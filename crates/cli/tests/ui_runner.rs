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
        "//@ check-fail\nexpect 1i32 == true;\n//~^ ERROR R0105 a field is missing\n",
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

#[test]
fn check_fail_build_exiting_otherwise_fails() {
    let stub = stub_router(&[
        ("check", &stub_report_body(REPORT, 1)),
        ("build", "exit 0"),
        ("run", &stub_report_body(REPORT, 1)),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "check-fail-build-exit",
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
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("build"), "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn check_fail_build_reporting_something_else_fails() {
    let other = "error[R9999]: a different report\n";
    let stub = stub_router(&[
        ("check", &stub_report_body(REPORT, 1)),
        ("build", &stub_report_body(other, 1)),
        ("run", &stub_report_body(REPORT, 1)),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "check-fail-build-report",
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
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("the build report differs"), "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn check_fail_build_printing_on_standard_output_fails() {
    let stub = stub_router(&[
        ("check", &stub_report_body(REPORT, 1)),
        (
            "build",
            &format!("echo noise; cat <<'RILL_EOF' >&2\n{REPORT}RILL_EOF\nexit 1"),
        ),
        ("run", &stub_report_body(REPORT, 1)),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "check-fail-build-stdout",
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
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("build printed standard output"), "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn check_fail_build_leaving_a_file_in_the_program_directory_fails() {
    let stub = stub_router(&[
        ("check", &stub_report_body(REPORT, 1)),
        (
            "build",
            &format!("cat <<'RILL_EOF' >&2\n{REPORT}RILL_EOF\ntouch stray\nexit 1"),
        ),
        ("run", &stub_report_body(REPORT, 1)),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "check-fail-build-file",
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
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("left a file behind"), "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn check_fail_build_writing_its_output_file_fails() {
    let stub = stub_router(&[
        ("check", &stub_report_body(REPORT, 1)),
        (
            "build",
            &format!("cat <<'RILL_EOF' >&2\n{REPORT}RILL_EOF\nprintf 'bin\\n' > \"$4\"\nexit 1"),
        ),
        ("run", &stub_report_body(REPORT, 1)),
    ]);
    let (code, text, root) = run_tree_kept_with(
        "check-fail-build-output",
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
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("left a file behind"), "{text}");
    let _ = fs::remove_dir_all(&root);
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
            ("demo/x.stderr", REPORT),
        ],
        &stub_check(REPORT, 1),
        true,
        false,
    );
    assert_eq!(code, ExitCode::from(101), "{text}");
    assert!(text.contains("matches no finding"), "{text}");
    let _ = fs::remove_dir_all(&root);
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
