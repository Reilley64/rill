use compiler::analysis::AnalysisLimits;
use compiler::analysis::typed::{TypedCompletion, analyze_typed};
use compiler::loader::{self, Prelude, Request, Selector};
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
    prefix: &Path,
    identity: &str,
    (line, column): (usize, usize),
    (source_line, marked): (&str, &str),
) {
    assert_typed_publishes_no_finding(prefix, Path::new(identity));
    let report = String::from_utf8(output.stderr.clone()).expect("UTF-8 report");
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

pub(crate) fn assert_typed_publishes_no_finding(prefix: &Path, entry: &Path) {
    for test_mode in [false, true] {
        let selector = |name: &str| Selector {
            module: "core.rill".into(),
            name: name.into(),
        };
        let graph = loader::load(Request {
            entry: entry.into(),
            standard_root: prefix.join("lib/rill/std"),
            prelude: Prelude {
                copy: selector("copy"),
                dispose: selector("dispose"),
            },
            target: TARGET.into(),
            options: Default::default(),
            test_mode,
            limits: Default::default(),
        })
        .unwrap_or_else(|error| panic!("a source finding is reported: the load failed: {error:?}"));
        let typed = analyze_typed(&graph, AnalysisLimits::default());
        let completion = typed.completion();
        let published = [
            (typed.bodies().findings().len(), "body"),
            (
                typed.bodies().annotations().findings().count(),
                "annotation",
            ),
            (typed.public_interface_findings().len(), "public interface"),
            (
                typed.result_use().map_or(0, |uses| uses.discards().len()),
                "result discard",
            ),
            (typed.inventory().declaration_issues().len(), "declaration"),
            (typed.ownership_overlaps().len(), "ownership overlap"),
            (typed.collection_overlaps().len(), "collection overlap"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(_, name)| name)
        .collect::<Vec<_>>();
        assert!(
            matches!(
                completion,
                TypedCompletion::Checked | TypedCompletion::Incomplete
            ) && published.is_empty(),
            "a source finding is present (test_mode {test_mode}): typed completion {completion:?}, findings {published:?}"
        );
    }
}
