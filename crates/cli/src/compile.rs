use crate::check::{self, HOST_TARGET, INVOCATION_ERROR, escape, report_failure};
use crate::driver::{self, Expectation};
use crate::interrupt::{self, SIGNAL_STATUS};
use crate::native_libs::NATIVE_LIBS;
use crate::report;
use crate::scratch::Scratch;
use crate::standard_streams;
use compiler::analysis::compilable::{CompilableProgram, TestProgram};
use compiler::analysis::typed::TypedReport;
use compiler::loader::Graph;
use std::ffi::OsString;
use std::fmt::Display;
use std::fs;
use std::io::{self, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

const CHECKING_ARCHIVE: &str = "librill_runtime_checking.a";
const PRODUCT_ARCHIVE: &str = "librill_runtime.a";
const TEST_ARCHIVE: &str = "librill_runtime_test.a";

const BACKEND_FAILURE: u8 = 3;
const CC_FAILURE: u8 = 1;
const INSTALLATION_FAILURE: u8 = 1;
const OUTPUT_FAILURE: u8 = 1;
const RUN_FAILURE: u8 = 1;
const SCRATCH_FAILURE: u8 = 1;

struct Failure {
    status: u8,
    message: String,
    tool_output: Vec<u8>,
}

impl Failure {
    fn new(status: u8, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            tool_output: Vec::new(),
        }
    }

    fn report(self) -> ExitCode {
        let status = self.status;
        let code = report_failure(&self.message, status);
        if !self.tool_output.is_empty() {
            eprint!("{}", String::from_utf8_lossy(&self.tool_output));
        }
        code
    }
}

pub fn build(entry: &str, output: Option<&str>, check_allocations: bool) -> ExitCode {
    let output = output.map_or_else(|| default_output(entry), PathBuf::from);
    check::with_program(entry, |graph, typed, program| {
        match build_to(entry, graph, typed, program, &output, check_allocations) {
            Ok(()) => ExitCode::SUCCESS,
            Err(failure) => failure.report(),
        }
    })
}

pub fn run(entry: &str, arguments: &[OsString], check_allocations: bool) -> ExitCode {
    if let Err(error) = interrupt::exit_on_signals() {
        return report_failure(
            &format!("cannot take over SIGINT and SIGTERM: {error}"),
            RUN_FAILURE,
        );
    }
    check::with_program(entry, |graph, typed, program| {
        match run_built(entry, graph, typed, program, arguments, check_allocations) {
            Ok(code) => code,
            Err(failure) => failure.report(),
        }
    })
}

pub fn test(entry: &str) -> ExitCode {
    if let Err(error) = interrupt::exit_on_signals() {
        return report_failure(
            &format!("cannot take over SIGINT and SIGTERM: {error}"),
            RUN_FAILURE,
        );
    }
    check::with_test_program(entry, |graph, typed, program| {
        match test_built(graph, typed, program) {
            Ok(code) => code,
            Err(failure) => failure.report(),
        }
    })
}

fn default_output(entry: &str) -> PathBuf {
    let stem = Path::new(entry).file_stem().unwrap_or(entry.as_ref());
    Path::new(".").join(stem)
}

fn build_to(
    entry: &str,
    graph: &Graph,
    typed: &TypedReport<'_>,
    program: &CompilableProgram<'_, '_>,
    output: &Path,
    check_allocations: bool,
) -> Result<(), Failure> {
    if same_file(Path::new(entry), output) {
        return Err(Failure::new(
            INVOCATION_ERROR,
            format!("the output '{}' is the entry file", output.display()),
        ));
    }
    let scratch = Scratch::create().map_err(scratch_failure)?;
    let object = emit(graph, typed, program, &scratch.0)?;
    let directory = match output.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let name = output.file_name().map_or_else(
        || "program".into(),
        |name| name.to_string_lossy().into_owned(),
    );
    let temporary = directory.join(format!(".{name}.rill-{}", std::process::id()));
    let linked = link(&object, &temporary, product_archive(check_allocations)).and_then(|()| {
        fs::rename(&temporary, output).map_err(|error| {
            Failure::new(
                OUTPUT_FAILURE,
                format!("cannot write '{}': {error}", output.display()),
            )
        })
    });
    if linked.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    linked
}

fn run_built(
    entry: &str,
    graph: &Graph,
    typed: &TypedReport<'_>,
    program: &CompilableProgram<'_, '_>,
    arguments: &[OsString],
    check_allocations: bool,
) -> Result<ExitCode, Failure> {
    let scratch = Scratch::create().map_err(scratch_failure)?;
    let object = emit(graph, typed, program, &scratch.0)?;
    let executable = scratch.0.join("program");
    link(&object, &executable, product_archive(check_allocations))?;
    let mut command = Command::new(&executable);
    command.arg0(entry);
    interrupt::unblock_signals(&mut command);
    standard_streams::leave_closed_as_the_caller_left_them(&mut command);
    let mut child = command.args(arguments).spawn().map_err(|error| {
        Failure::new(
            RUN_FAILURE,
            format!("cannot run the built program: {error}"),
        )
    })?;
    interrupt::set_child(Some(child.id()));
    let status = child.wait().map_err(|error| {
        Failure::new(
            RUN_FAILURE,
            format!("cannot wait for the built program: {error}"),
        )
    });
    interrupt::set_child(None);
    let status = status?;
    drop(scratch);
    let code = match (status.code(), status.signal()) {
        (Some(code), _) => code,
        (None, Some(signal)) => i32::from(SIGNAL_STATUS) + signal,
        (None, None) => i32::from(RUN_FAILURE),
    };
    Ok(ExitCode::from(u8::try_from(code).unwrap_or(u8::MAX)))
}

fn test_built(
    graph: &Graph,
    typed: &TypedReport<'_>,
    program: &TestProgram<'_, '_>,
) -> Result<ExitCode, Failure> {
    let expectations: Vec<Expectation> = program
        .expectations()
        .iter()
        .map(|expectation| Expectation {
            location: check::location(expectation.span()),
            expression: escape(&expectation.text()),
        })
        .collect();
    let scratch = Scratch::create().map_err(scratch_failure)?;
    let object = scratch.0.join("tests.o");
    codegen_llvm::emit_test_object(graph, typed, program, &object).map_err(backend_failure)?;
    let executable = scratch.0.join("tests");
    link(&object, &executable, TEST_ARCHIVE)?;
    let mut command = Command::new(&executable);
    standard_streams::leave_closed_as_the_caller_left_them(&mut command);
    interrupt::report_signals();
    let run = driver::run_tests(command, &expectations);
    drop(scratch);
    let code = match run {
        Ok(run) => {
            let _ = io::stderr().write_all(report::render(&expectations, &run.report).as_bytes());
            ExitCode::from(run.status)
        }
        Err(error) => {
            Failure::new(RUN_FAILURE, format!("cannot run the test program: {error}")).report()
        }
    };
    Ok(match interrupt::finish_reporting() {
        Some(signal) => {
            ExitCode::from(u8::try_from(i32::from(SIGNAL_STATUS) + signal).unwrap_or(u8::MAX))
        }
        None => code,
    })
}

fn emit(
    graph: &Graph,
    typed: &TypedReport<'_>,
    program: &CompilableProgram<'_, '_>,
    scratch: &Path,
) -> Result<PathBuf, Failure> {
    let object = scratch.join("program.o");
    codegen_llvm::emit_object(graph, typed, program, &object).map_err(backend_failure)?;
    Ok(object)
}

fn backend_failure(error: impl Display) -> Failure {
    Failure::new(
        BACKEND_FAILURE,
        format!("the backend failed: {error}; this is a compiler failure, not a source error"),
    )
}

fn product_archive(check_allocations: bool) -> &'static str {
    if check_allocations {
        CHECKING_ARCHIVE
    } else {
        PRODUCT_ARCHIVE
    }
}

fn link(object: &Path, executable: &Path, archive: &str) -> Result<(), Failure> {
    let archive = runtime_archive(archive)?;
    let child = interrupt::unblock_signals(&mut Command::new("cc"))
        .arg("-o")
        .arg(executable)
        .arg(object)
        .arg(&archive)
        .args(NATIVE_LIBS)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| Failure::new(CC_FAILURE, format!("cannot run cc: {error}")))?;
    interrupt::set_child(Some(child.id()));
    let output = child.wait_with_output();
    interrupt::set_child(None);
    let output =
        output.map_err(|error| Failure::new(CC_FAILURE, format!("cannot wait for cc: {error}")))?;
    if output.status.success() {
        return Ok(());
    }
    let mut failure = Failure::new(
        CC_FAILURE,
        format!("cc failed to link the program ({})", output.status),
    );
    failure.tool_output = output.stderr;
    Err(failure)
}

fn runtime_archive(name: &str) -> Result<PathBuf, Failure> {
    let archive = std::env::current_exe()
        .and_then(fs::canonicalize)
        .ok()
        .and_then(|executable| Some(executable.parent()?.parent()?.to_path_buf()))
        .map(|prefix| prefix.join("lib/rill/runtime").join(HOST_TARGET).join(name))
        .filter(|archive| archive.is_file());
    archive.ok_or_else(|| {
        Failure::new(
            INSTALLATION_FAILURE,
            format!(
                "the installation has no runtime archive at lib/rill/runtime/{}/{name}",
                escape(HOST_TARGET)
            ),
        )
    })
}

fn scratch_failure(error: io::Error) -> Failure {
    Failure::new(
        SCRATCH_FAILURE,
        format!("cannot create a temporary directory: {error}"),
    )
}

fn same_file(entry: &Path, output: &Path) -> bool {
    match (fs::canonicalize(entry), fs::canonicalize(output)) {
        (Ok(entry), Ok(output)) => entry == output,
        _ => false,
    }
}
