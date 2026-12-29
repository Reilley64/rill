#![allow(dead_code)]

use compiler::analysis::AnalysisLimits;
use compiler::analysis::compilable::{Blocker, Compilability, ProgramAnalysis, TestCompilability};
use compiler::analysis::typed::analyze_typed;
use compiler::loader::{self, InstalledRequest};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

#[allow(dead_code)]
pub const HELLO: &str = include_str!("../../../../prototypes/00-hello.rill");

pub const TARGET: &str = env!("RILL_HOST_TARGET");
const PROBE_ROOT: &str = "RILL_PROBE_ROOT";
const STACK_SIZE: u64 = 8 * 1024 * 1024;

#[cfg(target_os = "macos")]
const NATIVE_LIBS: &[&str] = &["-liconv", "-lSystem", "-lc", "-lm"];
#[cfg(target_os = "linux")]
const NATIVE_LIBS: &[&str] = &[
    "-lgcc_s",
    "-lutil",
    "-lrt",
    "-lpthread",
    "-lm",
    "-ldl",
    "-lc",
];

pub struct Installation {
    root: PathBuf,
}

impl Installation {
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn object(&self) -> PathBuf {
        self.root.join("app/program.o")
    }

    fn error_file(&self) -> PathBuf {
        self.root.join("app/error.txt")
    }

    fn shapes_file(&self) -> PathBuf {
        self.root.join("app/shapes.txt")
    }
}

impl Drop for Installation {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn child_request() -> Option<InstalledRequest> {
    let root = PathBuf::from(std::env::var_os(PROBE_ROOT)?);
    Some(InstalledRequest {
        entry: root.join("app/main.rill"),
        target: TARGET.into(),
        options: Default::default(),
        test_mode: false,
        limits: Default::default(),
    })
}

#[allow(dead_code)]
pub struct Built {
    installation: Installation,
    pub error: Option<String>,
    pub shapes: Vec<String>,
}

#[allow(dead_code)]
impl Built {
    pub fn object(&self) -> PathBuf {
        self.installation.object()
    }

    pub fn run(&self) -> Output {
        self.run_with(&[], false)
    }

    pub fn run_checking(&self, arguments: &[OsString]) -> Output {
        self.run_with(arguments, true)
    }

    fn run_with(&self, arguments: &[OsString], checking: bool) -> Output {
        let name = if checking {
            "app/checking"
        } else {
            "app/program"
        };
        let executable = self.installation.root().join(name);
        let runtime = if checking {
            Runtime::Checking
        } else {
            Runtime::Product
        };
        let link = link(&self.object(), &executable, runtime).expect("host cc");
        assert!(
            link.status.success(),
            "cc failed: {}",
            String::from_utf8_lossy(&link.stderr)
        );
        Command::new(&executable)
            .args(arguments)
            .env_clear()
            .stdin(Stdio::null())
            .output()
            .expect("run the executable")
    }
}

pub fn emit(test: &str, source: &str) -> Option<Built> {
    let Some(request) = child_request() else {
        let (installation, output) = run_in_installation(test, &[("app/main.rill", source)]);
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let error = fs::read_to_string(installation.error_file()).ok();
        let shapes = fs::read_to_string(installation.shapes_file())
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect();
        return Some(Built {
            installation,
            error,
            shapes,
        });
    };
    let root = PathBuf::from(std::env::var_os(PROBE_ROOT).expect("a probe child"));
    let graph = loader::load_installed(request).expect("the staged program loads");
    let limits = AnalysisLimits::default();
    let typed = analyze_typed(&graph, limits)
        .finished()
        .expect("the staged program is analyzed within the default limits");
    let analysis = ProgramAnalysis::new(&graph, &typed, limits);
    let program = match analysis.compilability() {
        Compilability::Compilable(program) => program,
        Compilability::Blocked(blocker) => {
            panic!("the staged program is not compilable: {blocker:?}")
        }
    };
    let shapes: Vec<String> = program
        .shapes()
        .iter()
        .map(|shape| format!("{shape:?}"))
        .collect();
    fs::write(root.join("app/shapes.txt"), shapes.join("\n")).unwrap();
    if let Err(error) = codegen_llvm::emit_object(
        &graph,
        &typed,
        &program,
        STACK_SIZE,
        &root.join("app/program.o"),
    ) {
        fs::write(root.join("app/error.txt"), error.to_string()).unwrap();
    }
    None
}

pub struct Emitted {
    installation: Installation,
    pub runs: Vec<Output>,
}

pub fn emit_every(
    test: &str,
    source: &str,
    limits: AnalysisLimits,
    sizes: &[u64],
) -> Option<Emitted> {
    let Some(request) = child_request() else {
        let (installation, output) = run_in_installation(test, &[("app/main.rill", source)]);
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let error = fs::read_to_string(installation.error_file()).ok();
        assert_eq!(error, None, "the program did not emit: {error:?}");
        let runs = sizes
            .iter()
            .enumerate()
            .map(|(index, _)| {
                let object = installation.root.join(format!("app/program-{index}.o"));
                let executable = installation.root.join(format!("app/run-{index}"));
                let link = link(&object, &executable, Runtime::Product).expect("host cc");
                assert!(
                    link.status.success(),
                    "cc failed: {}",
                    String::from_utf8_lossy(&link.stderr)
                );
                Command::new(&executable)
                    .env_clear()
                    .stdin(Stdio::null())
                    .output()
                    .expect("run the executable")
            })
            .collect();
        return Some(Emitted { installation, runs });
    };
    let root = PathBuf::from(std::env::var_os(PROBE_ROOT).expect("a probe child"));
    let graph = loader::load_installed(request).expect("the staged program loads");
    let typed = analyze_typed(&graph, limits)
        .finished()
        .expect("the staged program is analyzed within the raised limits");
    let analysis = ProgramAnalysis::new(&graph, &typed, limits);
    let program = match analysis.compilability() {
        Compilability::Compilable(program) => program,
        Compilability::Blocked(blocker) => {
            panic!("the staged program is not compilable: {blocker:?}")
        }
    };
    for (index, size) in sizes.iter().enumerate() {
        if let Err(error) = codegen_llvm::emit_object(
            &graph,
            &typed,
            &program,
            *size,
            &root.join(format!("app/program-{index}.o")),
        ) {
            fs::write(root.join("app/error.txt"), error.to_string()).unwrap();
            break;
        }
    }
    None
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Ready,
    Incomplete(String),
    Other(String),
}

#[derive(Debug)]
pub struct Mode {
    pub decision: Decision,
    pub error: Option<String>,
    pub shapes: Vec<String>,
    object: PathBuf,
}

impl Mode {
    pub fn object(&self) -> &Path {
        &self.object
    }

    pub fn symbols(&self) -> BTreeSet<String> {
        let output = Command::new("nm")
            .arg("-g")
            .arg(&self.object)
            .output()
            .expect("host nm");
        assert!(output.status.success(), "nm failed: {output:?}");
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let fields: Vec<&str> = line.split_whitespace().collect();
                let [_, kind, name] = fields[..] else {
                    return None;
                };
                (kind != "U").then(|| name.strip_prefix('_').unwrap_or(name).to_owned())
            })
            .collect()
    }
}

impl Mode {
    pub fn calls_to(&self, symbol: &str) -> usize {
        let output = Command::new("objdump")
            .arg("-r")
            .arg(&self.object)
            .output()
            .expect("host objdump");
        assert!(output.status.success(), "objdump failed: {output:?}");
        let mut in_code = false;
        let mut calls = 0;
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            if line.starts_with("RELOCATION RECORDS FOR") {
                in_code = line.contains("text");
            } else if in_code {
                let value = line.split_whitespace().nth(2).unwrap_or_default();
                let name = value
                    .split_once("-0x")
                    .or_else(|| value.split_once("+0x"))
                    .map_or(value, |(name, _)| name);
                calls += usize::from(name.strip_prefix('_').unwrap_or(name) == symbol);
            }
        }
        calls
    }
}

#[derive(Debug)]
pub struct Records {
    pub status: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub records: Vec<u8>,
}

pub struct Case {
    pub name: String,
    pub program: Mode,
    pub tests: Mode,
    directory: PathBuf,
}

impl Case {
    pub fn run_tests(&self) -> Records {
        let executable = self.directory.join("tests");
        let link = link(self.tests.object(), &executable, Runtime::Test).expect("host cc");
        assert!(
            link.status.success(),
            "cc failed: {}",
            String::from_utf8_lossy(&link.stderr)
        );
        let records = self.directory.join("records.txt");
        let output = Command::new("/bin/sh")
            .args(["-c", "exec \"$0\" 3>\"$1\""])
            .arg(&executable)
            .arg(&records)
            .env_clear()
            .stdin(Stdio::null())
            .output()
            .expect("run the test executable");
        Records {
            status: output.status.code(),
            stdout: output.stdout,
            stderr: output.stderr,
            records: fs::read(records).unwrap_or_default(),
        }
    }
}

pub struct Cases {
    _installation: Installation,
    pub cases: Vec<Case>,
}

fn decision_text(decision: &Decision) -> String {
    match decision {
        Decision::Ready => "ready".to_owned(),
        Decision::Incomplete(text) => format!("incomplete {text}"),
        Decision::Other(text) => format!("other {text}"),
    }
}

fn read_decision(text: &str) -> Decision {
    if text == "ready" {
        Decision::Ready
    } else if let Some(site) = text.strip_prefix("incomplete ") {
        Decision::Incomplete(site.to_owned())
    } else {
        Decision::Other(text.to_owned())
    }
}

fn read_mode(directory: &Path, mode: &str) -> Mode {
    let file = |extension: &str| directory.join(format!("{mode}.{extension}"));
    Mode {
        decision: read_decision(&fs::read_to_string(file("decision")).unwrap()),
        error: fs::read_to_string(file("error")).ok(),
        shapes: fs::read_to_string(file("shapes"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect(),
        object: file("o"),
    }
}

fn blocked(blocker: &Blocker<'_, '_>) -> Decision {
    match blocker {
        Blocker::Incomplete { site } => {
            Decision::Incomplete(String::from_utf8_lossy(site.span.bytes()).into_owned())
        }
        other => Decision::Other(format!("{other:?}")),
    }
}

fn load(entry: PathBuf, test_mode: bool) -> compiler::loader::Graph {
    loader::load_installed(InstalledRequest {
        entry,
        target: TARGET.into(),
        options: Default::default(),
        test_mode,
        limits: Default::default(),
    })
    .expect("the staged program loads")
}

fn record(directory: &Path, mode: &str, decision: &Decision, shapes: &[String]) {
    let file = |extension: &str| directory.join(format!("{mode}.{extension}"));
    fs::write(file("decision"), decision_text(decision)).unwrap();
    fs::write(file("shapes"), shapes.join("\n")).unwrap();
}

fn record_error(directory: &Path, mode: &str, error: Result<(), codegen_llvm::BackendError>) {
    if let Err(error) = error {
        fs::write(directory.join(format!("{mode}.error")), error.to_string()).unwrap();
    }
}

fn shape_names<'a>(
    shapes: impl Iterator<Item = &'a compiler::analysis::compilable::capability::Shape>,
) -> Vec<String> {
    shapes.map(|shape| format!("{shape:?}")).collect()
}

fn decide_cases(root: &Path, cases: &[(&str, &str)]) {
    let limits = AnalysisLimits::default();
    for (name, _) in cases {
        let directory = root.join("app").join(name);
        let entry = directory.join("main.rill");

        let graph = load(entry.clone(), false);
        let typed = analyze_typed(&graph, limits)
            .finished()
            .expect("the case is analyzed within the default limits");
        let analysis = ProgramAnalysis::new(&graph, &typed, limits);
        match analysis.compilability() {
            Compilability::Compilable(program) => {
                let shapes = shape_names(program.shapes().iter());
                record(&directory, "program", &Decision::Ready, &shapes);
                record_error(
                    &directory,
                    "program",
                    codegen_llvm::emit_object(
                        &graph,
                        &typed,
                        &program,
                        STACK_SIZE,
                        &directory.join("program.o"),
                    ),
                );
            }
            Compilability::Blocked(blocker) => {
                record(&directory, "program", &blocked(&blocker), &[]);
            }
        }

        let graph = load(entry, true);
        let typed = analyze_typed(&graph, limits)
            .finished()
            .expect("the case is analyzed within the default limits");
        let analysis = ProgramAnalysis::new(&graph, &typed, limits);
        match analysis.test_compilability() {
            TestCompilability::Testable(program) => {
                let shapes = shape_names(program.shapes().iter());
                record(&directory, "tests", &Decision::Ready, &shapes);
                record_error(
                    &directory,
                    "tests",
                    codegen_llvm::emit_test_object(
                        &graph,
                        &typed,
                        &program,
                        STACK_SIZE,
                        &directory.join("tests.o"),
                    ),
                );
            }
            TestCompilability::Blocked(blocker) => {
                record(&directory, "tests", &blocked(&blocker), &[]);
            }
        }
    }
}

pub fn emit_cases(test: &str, cases: &[(&str, &str)]) -> Option<Cases> {
    if let Some(root) = std::env::var_os(PROBE_ROOT) {
        decide_cases(Path::new(&root), cases);
        return None;
    }
    let files: Vec<(String, &str)> = cases
        .iter()
        .map(|(name, source)| (format!("app/{name}/main.rill"), *source))
        .collect();
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, source)| (name.as_str(), *source))
        .collect();
    let (installation, output) = run_in_installation(test, &files);
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let cases = cases
        .iter()
        .map(|(name, _)| {
            let directory = installation.root().join("app").join(name);
            Case {
                name: (*name).to_owned(),
                program: read_mode(&directory, "program"),
                tests: read_mode(&directory, "tests"),
                directory,
            }
        })
        .collect();
    Some(Cases {
        _installation: installation,
        cases,
    })
}

fn run_in_installation(test: &str, sources: &[(&str, &str)]) -> (Installation, Output) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test.replace("::", "-"));
    let _ = fs::remove_dir_all(&root);
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let std = root.join("lib/rill/std");
    let runtime = root.join("lib/rill/runtime").join(TARGET);
    for directory in [&root.join("bin"), &root.join("app"), &std, &runtime] {
        fs::create_dir_all(directory).unwrap();
    }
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
    for (name, source) in sources {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    let installation = Installation { root };

    let probe = installation.root.join("bin/probe");
    rill_test_support::stage_current_exe(&probe).unwrap();
    let output = rill_test_support::run_staged(
        Command::new(&probe)
            .args(["--exact", test, "--include-ignored", "--nocapture"])
            .env(PROBE_ROOT, &installation.root)
            .current_dir(installation.root.join("app")),
    )
    .unwrap();
    (installation, output)
}

#[derive(Clone, Copy, PartialEq)]
enum Runtime {
    Product,
    Checking,
    Test,
}

fn runtime_archive(runtime: Runtime) -> &'static Path {
    static PRODUCT: OnceLock<PathBuf> = OnceLock::new();
    static CHECKING: OnceLock<PathBuf> = OnceLock::new();
    static TEST: OnceLock<PathBuf> = OnceLock::new();
    let cell = match runtime {
        Runtime::Product => &PRODUCT,
        Runtime::Checking => &CHECKING,
        Runtime::Test => &TEST,
    };
    cell.get_or_init(|| {
        let executable = std::env::current_exe().expect("test executable path");
        let profile_directory = executable
            .parent()
            .and_then(Path::parent)
            .expect("profile directory above deps");
        let target_directory = profile_directory.parent().expect("target directory");
        let directory = match runtime {
            Runtime::Product => target_directory.to_path_buf(),
            Runtime::Checking => target_directory.join("checking-runtime"),
            Runtime::Test => target_directory.join("test-runtime"),
        };
        let mut build = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        build
            .args(["build", "--locked", "-p", "rill-runtime", "--target-dir"])
            .arg(&directory)
            .current_dir(env!("CARGO_MANIFEST_DIR"));
        match runtime {
            Runtime::Product => {}
            Runtime::Checking => {
                build.args(["--features", "checking"]);
            }
            Runtime::Test => {
                build.args(["--features", "test-entry"]);
            }
        }
        let profile = profile_directory.file_name().and_then(|name| name.to_str());
        match profile {
            Some("debug") => {}
            Some(name) => {
                build.args(["--profile", name]);
            }
            None => panic!("profile directory has no name"),
        }
        let status = build.status().expect("cargo build of the runtime");
        assert!(status.success(), "cargo build of the runtime failed");
        let archive = directory
            .join(profile.expect("profile directory has a name"))
            .join("librill_runtime.a");
        assert!(archive.exists(), "{} was not built", archive.display());
        archive
    })
}

fn link(object: &Path, executable: &Path, runtime: Runtime) -> io::Result<Output> {
    Command::new("cc")
        .arg("-o")
        .arg(executable)
        .arg(object)
        .arg(runtime_archive(runtime))
        .args(NATIVE_LIBS)
        .output()
}
