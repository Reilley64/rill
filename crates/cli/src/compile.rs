use crate::check::{
    self, Diagnostic, DriverError, HOST_TARGET, INVOCATION_ERROR, Observer, escape,
};
use crate::driver::{self, Expectation};
use crate::interrupt::{self, SIGNAL_STATUS};
use crate::native_libs::NATIVE_LIBS;
use crate::report::{self, Located};
use crate::scratch::Scratch;
use crate::sink::Sink;
use crate::standard_streams;
use compiler::analysis::compilable::{CompilableProgram, TestProgram};
use compiler::analysis::typed::TypedReport;
use compiler::loader::{DeclarationKind, Graph};
use compiler::parser::NodeKind;
use compiler::source::Span;
use std::cell::RefCell;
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
    error: DriverError,
    tool_output: Vec<u8>,
}

impl Failure {
    fn new(status: u8, error: DriverError) -> Self {
        Self {
            status,
            error,
            tool_output: Vec::new(),
        }
    }

    fn text(&self) -> String {
        format!(
            "{}{}",
            self.error.text(),
            String::from_utf8_lossy(&self.tool_output)
        )
    }

    fn report(self) -> ExitCode {
        eprint!("{}", self.text());
        ExitCode::from(self.status)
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
        return take_over_failure(&error).report();
    }
    check::with_program(entry, |graph, typed, program| {
        match run_built(entry, graph, typed, program, arguments, check_allocations) {
            Ok(code) => code,
            Err(failure) => failure.report(),
        }
    })
}

pub fn test(entry: &str, report_file: Option<&str>, limit: usize) -> ExitCode {
    let sink = match report_file {
        Some(path) if Path::new(entry).is_file() => {
            match Sink::open(path, entry, installation_prefix().as_deref()) {
                Ok(sink) => Some(sink),
                Err(error) => return error.report(INVOCATION_ERROR),
            }
        }
        _ => None,
    };
    if let Err(error) = interrupt::exit_on_signals() {
        return take_over_failure(&error).report();
    }
    let reporting = RefCell::new(Reporting {
        sink,
        run_id: report::run_id(),
        limit,
    });
    let code =
        check::with_test_program(
            entry,
            &mut &reporting,
            |graph, typed, program| match test_built(graph, typed, program, &reporting) {
                Ok(code) => code,
                Err(failure) => failure.report(),
            },
        );
    if let Some(sink) = reporting.borrow_mut().sink.take() {
        let _ = sink.write("");
    }
    code
}

struct Reporting {
    sink: Option<Sink>,
    run_id: String,
    limit: usize,
}

impl Observer for &RefCell<Reporting> {
    fn loaded(&mut self, graph: &Graph) -> Result<(), DriverError> {
        let mut reporting = self.borrow_mut();
        let Some(sink) = &reporting.sink else {
            return Ok(());
        };
        let modules: Vec<String> = graph
            .modules()
            .iter()
            .map(|module| module.snapshot.identity().to_owned())
            .collect();
        let guarded = sink.guard(&modules);
        if guarded.is_err() {
            reporting.sink = None;
        }
        guarded
    }

    fn refused(&mut self, diagnostics: &[Diagnostic]) {
        let mut reporting = self.borrow_mut();
        let text = report::jsonl_refusal(reporting.run_id.clone(), diagnostics);
        write_refusal(&mut reporting, diagnostics.iter(), &text);
    }

    fn failed(&mut self, diagnostics: &[&Diagnostic]) {
        let mut reporting = self.borrow_mut();
        let message = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        let text = report::jsonl_tool_failure(reporting.run_id.clone(), &message);
        write_refusal(&mut reporting, diagnostics.iter().copied(), &text);
    }

    fn limit(&self) -> usize {
        self.borrow().limit
    }
}

fn write_refusal<'d>(
    reporting: &mut Reporting,
    diagnostics: impl Iterator<Item = &'d Diagnostic>,
    text: &str,
) {
    let Some(sink) = reporting.sink.take() else {
        return;
    };
    let sources: Vec<String> = diagnostics
        .filter_map(|diagnostic| diagnostic.span.as_ref())
        .map(|span| span.snapshot().identity().to_owned())
        .collect();
    if let Err(error) = sink.guard(&sources).and_then(|()| sink.write(text)) {
        error.print();
    }
}

fn located(graph: &Graph, expression: &Span) -> Located {
    Located {
        span: expression.clone(),
        operands: operand_spans(graph, expression),
    }
}

fn operand_spans(graph: &Graph, expression: &Span) -> Option<[Span; 2]> {
    let module = graph
        .modules()
        .iter()
        .find(|module| module.snapshot == *expression.snapshot())?;
    let nodes = &module.syntax.nodes;
    let mut node = module
        .declarations
        .iter()
        .filter(|declaration| declaration.id.kind == DeclarationKind::Expectation)
        .filter_map(|declaration| nodes[declaration.node].children.first())
        .map(|&expression| &nodes[expression])
        .find(|node| node.span == *expression)?;
    while node.kind == NodeKind::Group {
        node = &nodes[*node.children.first()?];
    }
    match (node.kind, &node.children[..]) {
        (NodeKind::Binary("=="), &[left, right]) => {
            Some([nodes[left].span.clone(), nodes[right].span.clone()])
        }
        _ => None,
    }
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
            DriverError::invocation(format!(
                "the output '{}' is the entry file",
                output.display()
            )),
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
                DriverError::io(format!("cannot write '{}': {error}", output.display())),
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
            DriverError::io(format!("cannot run the built program: {error}")),
        )
    })?;
    interrupt::set_child(Some(child.id()));
    let status = child.wait().map_err(|error| {
        Failure::new(
            RUN_FAILURE,
            DriverError::io(format!("cannot wait for the built program: {error}")),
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
    reporting: &RefCell<Reporting>,
) -> Result<ExitCode, Failure> {
    let expectations: Vec<Expectation> = program
        .expectations()
        .iter()
        .map(|expectation| Expectation {
            location: check::location(expectation.span()),
            expression: escape(&expectation.text()),
        })
        .collect();
    let places: Vec<Located> = program
        .expectations()
        .iter()
        .map(|expectation| located(graph, expectation.span()))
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
            let _ = io::stderr().write_all(
                report::render(&expectations, &run.report, reporting.borrow().limit).as_bytes(),
            );
            let mut status = run.status;
            let mut reporting = reporting.borrow_mut();
            if let Some(sink) = reporting.sink.take() {
                let text = report::jsonl_run(
                    reporting.run_id.clone(),
                    &expectations,
                    &places,
                    &run.report,
                );
                if let Err(error) = sink.write(&text) {
                    error.print();
                    if status == 0 {
                        status = OUTPUT_FAILURE;
                    }
                }
            }
            ExitCode::from(status)
        }
        Err(error) => Failure::new(
            RUN_FAILURE,
            DriverError::io(format!("cannot run the test program: {error}")),
        )
        .report(),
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

fn take_over_failure(error: &io::Error) -> Failure {
    Failure::new(
        RUN_FAILURE,
        DriverError::io(format!("cannot take over SIGINT and SIGTERM: {error}")),
    )
}

fn backend_failure(error: impl Display) -> Failure {
    Failure::new(
        BACKEND_FAILURE,
        DriverError::internal(format!(
            "the backend failed: {error}; this is a compiler failure, not a source error"
        )),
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
        .map_err(|error| {
            Failure::new(
                CC_FAILURE,
                DriverError::unavailable(format!("cannot run cc: {error}")),
            )
        })?;
    interrupt::set_child(Some(child.id()));
    let output = child.wait_with_output();
    interrupt::set_child(None);
    let output = output.map_err(|error| {
        Failure::new(
            CC_FAILURE,
            DriverError::io(format!("cannot wait for cc: {error}")),
        )
    })?;
    if output.status.success() {
        return Ok(());
    }
    let mut failure = Failure::new(
        CC_FAILURE,
        DriverError::io(format!("cc failed to link the program ({})", output.status)),
    );
    failure.tool_output = output.stderr;
    Err(failure)
}

fn installation_prefix() -> Option<PathBuf> {
    std::env::current_exe()
        .and_then(fs::canonicalize)
        .ok()
        .and_then(|executable| Some(executable.parent()?.parent()?.to_path_buf()))
}

fn runtime_archive(name: &str) -> Result<PathBuf, Failure> {
    let archive = installation_prefix()
        .map(|prefix| prefix.join("lib/rill/runtime").join(HOST_TARGET).join(name))
        .filter(|archive| archive.is_file());
    archive.ok_or_else(|| {
        Failure::new(
            INSTALLATION_FAILURE,
            DriverError::unavailable(format!(
                "the installation has no runtime archive at lib/rill/runtime/{}/{name}",
                escape(HOST_TARGET)
            )),
        )
    })
}

fn scratch_failure(error: io::Error) -> Failure {
    Failure::new(
        SCRATCH_FAILURE,
        DriverError::io(format!("cannot create a temporary directory: {error}")),
    )
}

fn same_file(entry: &Path, output: &Path) -> bool {
    match (fs::canonicalize(entry), fs::canonicalize(output)) {
        (Ok(entry), Ok(output)) => entry == output,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backend_failure_is_an_internal_failure_with_status_three() {
        let failure = backend_failure("no such target");
        assert_eq!(failure.status, 3);
        assert_eq!(
            failure.text(),
            "error[R9000]: the backend failed: no such target; this is a compiler failure, not a source error\n"
        );
    }

    #[test]
    fn a_failure_to_take_over_the_signals_is_an_io_failure_with_status_one() {
        let failure = take_over_failure(&io::Error::from_raw_os_error(22));
        assert_eq!(failure.status, 1);
        assert_eq!(
            failure.text(),
            "error[R0604]: cannot take over SIGINT and SIGTERM: Invalid argument (os error 22)\n"
        );
    }

    #[test]
    fn a_failure_prints_the_tool_output_after_its_header() {
        let mut failure = Failure::new(CC_FAILURE, DriverError::io("cc failed"));
        failure.tool_output = b"link error\n".to_vec();
        assert_eq!(failure.text(), "error[R0604]: cc failed\nlink error\n");
    }
}
