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