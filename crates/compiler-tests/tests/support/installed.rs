use crate::support::run_copied_probe;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const ROOT_VARIABLE: &str = "RILL_INSTALLED_PROBE_ROOT";

pub(crate) struct Install<'a> {
    pub std: Vec<&'a str>,
    pub error_source: bool,
    pub archive: bool,
    pub app: &'a [(&'a str, &'a str)],
}

struct Cleanup<'a>(&'a Path);

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0);
    }
}

pub(crate) fn child_root() -> Option<PathBuf> {
    std::env::var_os(ROOT_VARIABLE).map(PathBuf::from)
}

pub(crate) fn run_in_child(test: &str, install: Install<'_>) {
    let root = std::env::temp_dir().join(format!("rill-installed-{test}-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let _cleanup = Cleanup(&root);
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let runtime = root.join(concat!("lib/rill/runtime/", env!("RILL_ANALYSIS_TARGET")));
    for directory in [
        root.join("bin"),
        root.join("lib/rill/std"),
        root.join("app"),
    ] {
        fs::create_dir_all(directory).unwrap();
    }
    for module in install.std {
        fs::copy(
            repo.join("stdlib").join(module),
            root.join("lib/rill/std").join(module),
        )
        .unwrap();
    }
    if install.error_source || install.archive {
        fs::create_dir_all(&runtime).unwrap();
    }
    if install.error_source {
        fs::copy(
            repo.join("runtime/error/src/lib.rs"),
            runtime.join("error.rs"),
        )
        .unwrap();
    }
    if install.archive {
        fs::copy(
            env!("RILL_OWNERSHIP_ARCHIVE"),
            runtime.join("librill_ownership.rlib"),
        )
        .unwrap();
    }
    for (name, source) in install.app {
        fs::write(root.join("app").join(name), source).unwrap();
    }
    run_copied_probe(
        Command::new(root.join("bin/probe"))
            .args(["--exact", test, "--nocapture"])
            .env(ROOT_VARIABLE, &root)
            .current_dir(root.join("app")),
    )
    .unwrap();
}
