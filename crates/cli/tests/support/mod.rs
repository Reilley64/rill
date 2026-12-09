use std::{
    fs,
    path::{Path, PathBuf},
    process::Output,
};

pub(crate) const TARGET: &str = env!("RILL_HOST_TARGET");

pub(crate) struct Installation {
    pub(crate) root: PathBuf,
}

impl Installation {
    pub(crate) fn stage(test: &str) -> Self {
        let root = std::env::temp_dir().join(format!("rill-cli-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let std = root.join("lib/rill/std");
        let runtime = root.join("lib/rill/runtime").join(TARGET);
        for directory in [&root.join("bin"), &root.join("app"), &std, &runtime] {
            fs::create_dir_all(directory).unwrap();
        }
        rill_test_support::stage_executable(
            Path::new(env!("CARGO_BIN_EXE_rill")),
            &root.join("bin/rill"),
        )
        .unwrap();
        for name in include_str!("../../../../tests/installed/typed/stdlib-sources.txt")
            .lines()
            .chain(include_str!("../../../../tests/installed/typed/routine-sources.txt").lines())
        {
            fs::create_dir_all(std.join(name).parent().unwrap()).unwrap();
            fs::copy(repo.join("stdlib").join(name), std.join(name)).unwrap();
        }
        fs::copy(
            repo.join("runtime/error/src/lib.rs"),
            runtime.join("error.rs"),
        )
        .unwrap();
        fs::write(
            runtime.join("librill_ownership.rlib"),
            compiler::loader::pinned_ownership_archive(),
        )
        .unwrap();
        Self { root }
    }
}

impl Drop for Installation {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub(crate) fn assert_unsupported_shape(
    output: &Output,
    identity: &str,
    line: usize,
    column: usize,
    source_line: &str,
    marked: &str,
) {
    let report = String::from_utf8(output.stderr.clone()).expect("UTF-8 report");
    let other: Vec<&str> = report
        .lines()
        .filter(|line| line.starts_with("error") && !line.starts_with("error[R0605]:"))
        .collect();
    assert!(
        other.is_empty(),
        "a source finding is reported beside or in place of R0605: {other:?}\n{report}"
    );
    assert_eq!(output.status.code(), Some(1), "{report}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let gutter = " ".repeat(line.to_string().len());
    assert_eq!(
        report,
        format!(
            "error[R0605]: valid source whose shape the compiler cannot compile yet\n --> {identity}:{line}:{column}\n{gutter} |\n{line} | {source_line}\n{gutter} | {}{}\n",
            " ".repeat(column - 1),
            "^".repeat(marked.len())
        )
    );
}
