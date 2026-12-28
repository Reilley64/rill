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
    fs::write(tree.join("demo/pass.rill"), "//@ check-pass\nlet x = 1i32;\n").unwrap();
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
    assert!(text.contains("comment at x.rill:1 matches no finding"), "{text}");
    assert!(text.contains("the finding at x.rill:2 has no comment"), "{text}");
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
    assert!(text.contains("+error[R0100]: the type of this value is not the type expected here"), "{text}");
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