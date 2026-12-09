use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const ROOT: &str = "RILL_INSTALLED_PROBE_ROOT";

pub(crate) fn probe_root() -> Option<PathBuf> {
    std::env::var_os(ROOT).map(PathBuf::from)
}

pub(crate) fn installed_probe(module: &str, name: &str, source: &str) {
    let root = std::env::temp_dir().join(format!("j{}-{name}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let _cleanup = Temp(&root);
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lib = root.join("lib/rill");
    let stdlib = lib.join("std");
    let runtime = lib.join(concat!("runtime/", env!("RILL_ANALYSIS_TARGET")));
    for path in [&stdlib, &runtime, &root.join("bin")] {
        fs::create_dir_all(path).unwrap();
    }
    for name in include_str!("../../../../tests/installed/typed/stdlib-sources.txt")
        .lines()
        .chain(include_str!("../../../../tests/installed/typed/routine-sources.txt").lines())
    {
        fs::copy(repo.join("stdlib").join(name), stdlib.join(name)).unwrap();
    }
    fs::copy(
        env!("RILL_OWNERSHIP_ARCHIVE"),
        runtime.join("librill_ownership.rlib"),
    )
    .unwrap();
    fs::copy(
        repo.join("runtime/error/src/lib.rs"),
        runtime.join("error.rs"),
    )
    .unwrap();
    fs::write(root.join("main.rill"), source).unwrap();
    let executable = root.join("bin/probe");
    let test = format!("{module}::{name}");
    rill_test_support::stage_current_exe(&executable).unwrap();
    let output = rill_test_support::run_staged(
        Command::new(executable)
            .env(ROOT, &root)
            .current_dir(&root)
            .args([
                "--exact",
                test.strip_prefix("compiler::").unwrap(),
                "--nocapture",
            ]),
    )
    .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
}

struct Temp<'a>(&'a Path);
impl Drop for Temp<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0);
    }
}
