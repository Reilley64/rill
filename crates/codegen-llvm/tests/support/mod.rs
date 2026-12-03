use compiler::analysis::AnalysisLimits;
use compiler::analysis::compilable::{Compilability, ProgramAnalysis};
use compiler::analysis::typed::analyze_typed;
use compiler::loader::{self, InstalledRequest};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

#[allow(dead_code)]
pub const HELLO: &str = "import std::{log, panic};
import std::env::{inputs, args};
import std::collection::{get as at};
import std::string::append;
import std::option::Option;

guard let snapshot = inputs() else {
  panic(\"startup inputs are unavailable\");
}
guard let arguments = args(&snapshot) else {
  panic(\"an argument is not valid UTF-8\");
}

let name = match (at(&arguments, 1u64)) {
  Option.Some(given) => given,
  Option.None => &\"world\",
};

let mut greeting = \"Hello \";
append(&mut greeting, name);
log(&greeting);
";

pub const TARGET: &str = env!("RILL_HOST_TARGET");
const PROBE_ROOT: &str = "RILL_PROBE_ROOT";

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
        let link = link(&self.object(), &executable, checking).expect("host cc");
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
        let (installation, output) = run_in_installation(test, source);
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
    let typed = analyze_typed(&graph, limits);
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
    if let Err(error) =
        codegen_llvm::emit_object(&graph, &typed, &program, &root.join("app/program.o"))
    {
        fs::write(root.join("app/error.txt"), error.to_string()).unwrap();
    }
    None
}

fn run_in_installation(test: &str, source: &str) -> (Installation, Output) {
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
    fs::write(root.join("app/main.rill"), source).unwrap();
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

fn runtime_archive(checking: bool) -> &'static Path {
    static PRODUCT: OnceLock<PathBuf> = OnceLock::new();
    static CHECKING: OnceLock<PathBuf> = OnceLock::new();
    let cell = if checking { &CHECKING } else { &PRODUCT };
    cell.get_or_init(|| {
        let executable = std::env::current_exe().expect("test executable path");
        let profile_directory = executable
            .parent()
            .and_then(Path::parent)
            .expect("profile directory above deps");
        let target_directory = profile_directory.parent().expect("target directory");
        let directory = if checking {
            target_directory.join("checking-runtime")
        } else {
            target_directory.to_path_buf()
        };
        let mut build = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        build
            .args(["build", "--locked", "-p", "rill-runtime", "--target-dir"])
            .arg(&directory)
            .current_dir(env!("CARGO_MANIFEST_DIR"));
        if checking {
            build.args(["--features", "checking"]);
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

fn link(object: &Path, executable: &Path, checking: bool) -> io::Result<Output> {
    Command::new("cc")
        .arg("-o")
        .arg(executable)
        .arg(object)
        .arg(runtime_archive(checking))
        .args(NATIVE_LIBS)
        .output()
}
