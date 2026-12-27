use compiler::analysis::compilable::{Blocker, Compilability, ProgramAnalysis};
use compiler::analysis::typed::analyze_typed;
use compiler::analysis::{AnalysisLimits, Run};
use compiler::loader::{self, InstalledRequest};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::OnceLock,
    sync::atomic::{AtomicUsize, Ordering},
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

pub(crate) const PROBE_ENTRY: &str = "RILL_CLI_PROBE_ENTRY";
const PROBE_TEST: &str = "support::the_installed_analysis_of_the_entry_is_printed";

#[test]
#[ignore = "runs only as the staged child of installed_analysis"]
fn the_installed_analysis_of_the_entry_is_printed() {
    let Some(entry) = std::env::var_os(PROBE_ENTRY) else {
        return;
    };
    for test_mode in [false, true] {
        let limits = AnalysisLimits::default();
        let request = InstalledRequest {
            entry: entry.clone().into(),
            target: TARGET.into(),
            options: Default::default(),
            test_mode,
            limits: Default::default(),
        };
        let graph = match loader::load_installed(request) {
            Ok(graph) => graph,
            Err(Run::Finished(error)) => {
                println!(
                    "analysis test_mode={test_mode} load failed: {:?} {}",
                    error.kind, error.message
                );
                continue;
            }
            Err(Run::ResourceLimit(limited)) => {
                println!(
                    "analysis test_mode={test_mode} load failed: ResourceLimit {}",
                    limited.message
                );
                continue;
            }
        };
        let typed = match analyze_typed(&graph, limits) {
            Run::Finished(typed) => typed,
            Run::ResourceLimit(_) => {
                println!("analysis test_mode={test_mode} completion=ResourceLimit findings=[]");
                continue;
            }
        };
        let analysis = ProgramAnalysis::new(&graph, &typed, limits);
        let findings = match analysis.compilability() {
            Compilability::Blocked(Blocker::TypedRejected { findings }) => findings
                .iter()
                .map(|finding| format!("{:?} {}", finding.code, finding.description))
                .collect::<Vec<_>>(),
            Compilability::Blocked(Blocker::SourceRejected { findings }) => findings
                .iter()
                .map(|finding| format!("{:?}", finding.code()))
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        println!(
            "analysis test_mode={test_mode} completion={:?} findings={findings:?}",
            typed.completion()
        );
    }
}

pub(crate) fn staged_probe(
    prefix: &Path,
    entry: &Path,
    test: &str,
    line_prefix: &str,
) -> Vec<String> {
    static STAGED: AtomicUsize = AtomicUsize::new(0);
    let staged = prefix.join("bin").join(format!(
        "analysis-{}-{}",
        std::process::id(),
        STAGED.fetch_add(1, Ordering::Relaxed)
    ));
    rill_test_support::stage_current_exe(&staged).unwrap();
    let output = rill_test_support::run_staged(
        Command::new(&staged)
            .args(["--exact", test, "--include-ignored", "--nocapture"])
            .env(PROBE_ENTRY, entry),
    )
    .expect("run the staged analysis");
    let _ = fs::remove_file(&staged);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    stdout
        .lines()
        .filter(|line| line.starts_with(line_prefix))
        .map(str::to_owned)
        .collect()
}

pub(crate) fn installed_analysis(prefix: &Path, entry: &Path) -> Vec<String> {
    let lines = staged_probe(prefix, entry, PROBE_TEST, "analysis test_mode=");
    assert_eq!(lines.len(), 2, "the staged analysis ran no test: {lines:?}");
    lines
}

pub(crate) fn assert_typed_publishes_no_finding(prefix: &Path, entry: &Path) {
    for line in installed_analysis(prefix, entry) {
        assert!(
            !line.contains("load failed"),
            "a source finding is reported: {line}"
        );
        assert!(
            (line.contains("completion=Checked") || line.contains("completion=Incomplete"))
                && line.ends_with("findings=[]"),
            "a source finding is present: {line}"
        );
    }
}

pub(crate) fn runtime_archive(feature: Option<&'static str>) -> &'static Path {
    static PRODUCT: OnceLock<PathBuf> = OnceLock::new();
    static CHECKING: OnceLock<PathBuf> = OnceLock::new();
    static TEST: OnceLock<PathBuf> = OnceLock::new();
    let archive = match feature {
        None => &PRODUCT,
        Some("checking") => &CHECKING,
        Some(_) => &TEST,
    };
    archive.get_or_init(|| {
        let executable = std::env::current_exe().expect("test executable path");
        let profile_directory = executable
            .parent()
            .and_then(Path::parent)
            .expect("profile directory above deps");
        let mut target_directory = profile_directory
            .parent()
            .expect("target directory")
            .to_path_buf();
        let mut built = profile_directory.to_path_buf();
        let mut build = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        build.args(["build", "--locked", "-p", "rill-runtime"]);
        if let Some(feature) = feature {
            build.args(["--features", feature]);
            target_directory.push(format!("{feature}-runtime"));
            built = target_directory.join(profile_directory.file_name().unwrap());
        }
        build
            .arg("--target-dir")
            .arg(&target_directory)
            .current_dir(env!("CARGO_MANIFEST_DIR"));
        match profile_directory.file_name().and_then(|name| name.to_str()) {
            Some("debug") => {}
            Some(name) => {
                build.args(["--profile", name]);
            }
            None => panic!("profile directory has no name"),
        }
        assert!(
            build
                .status()
                .expect("cargo build of the runtime")
                .success(),
            "cargo build of the runtime failed"
        );
        built.join("librill_runtime.a")
    })
}

pub(crate) fn install_runtime_archive(root: &Path) {
    let directory = root.join("lib/rill/runtime").join(TARGET);
    fs::copy(runtime_archive(None), directory.join("librill_runtime.a")).unwrap();
    fs::copy(
        runtime_archive(Some("checking")),
        directory.join("librill_runtime_checking.a"),
    )
    .unwrap();
    fs::copy(
        runtime_archive(Some("test-entry")),
        directory.join("librill_runtime_test.a"),
    )
    .unwrap();
}

pub(crate) fn command_rill(test: &str, command: &str, source: &str) -> Output {
    let installation = Installation::stage(&format!("{test}-{command}"));
    install_runtime_archive(&installation.root);
    let entry = installation.root.join("app/main.rill");
    fs::write(&entry, source).unwrap();
    let entry = entry.to_str().unwrap();
    let args: Vec<&str> = if command == "build" {
        vec!["build", entry, "-o", "out"]
    } else {
        vec![command, entry]
    };
    rill_test_support::run_staged(
        Command::new(installation.root.join("bin/rill"))
            .args(args)
            .current_dir(installation.root.join("app")),
    )
    .expect("run the staged rill executable")
}

pub(crate) fn assert_accepted(test: &str, source: &str, stdout: &[u8]) {
    for command in ["check", "build"] {
        let output = command_rill(test, command, source);
        assert!(
            output.status.success(),
            "{test}: {command} refused: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let output = command_rill(test, "run", source);
    assert!(
        output.status.success(),
        "{test}: run exited nonzero: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, stdout, "{test}: startup output");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.is_empty(), "{test}: startup stderr: {stderr}");
}
