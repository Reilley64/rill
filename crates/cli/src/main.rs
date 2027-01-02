mod check;
mod command_line;
#[cfg(feature = "llvm")]
mod compile;
#[cfg_attr(
    all(not(feature = "llvm"), not(test)),
    expect(dead_code, reason = "called by rill test")
)]
mod driver;
#[cfg_attr(
    not(feature = "llvm"),
    expect(dead_code, reason = "used by build and run")
)]
mod interrupt;
#[cfg(feature = "llvm")]
mod native_libs;
#[cfg_attr(
    all(not(feature = "llvm"), not(test)),
    expect(dead_code, reason = "called by rill test")
)]
mod report;
#[cfg_attr(
    all(not(feature = "llvm"), not(test)),
    expect(dead_code, reason = "used by build and run")
)]
mod scratch;
#[cfg(feature = "llvm")]
mod sink;
#[cfg(feature = "llvm")]
mod standard_streams;

use check::DriverError;
#[cfg(feature = "llvm")]
use command_line::ReportFormat;
use command_line::{Invocation, MAX_STACK_SIZE, MIN_STACK_SIZE, StackSize};
use std::env;
use std::ffi::OsString;
use std::process::ExitCode;

fn main() -> ExitCode {
    match command_line::parse() {
        Ok(invocation) => act(invocation),
        Err(failure) => {
            let rejected = matches!(&failure, bpaf::ParseFailure::Stderr(_));
            let failure = if rejected {
                let words: Vec<OsString> = env::args_os().skip(1).collect();
                match command_line::run_option_failure(&words) {
                    Some(lax @ bpaf::ParseFailure::Stderr(_)) => lax,
                    _ => failure,
                }
            } else {
                failure
            };
            failure.print_message(100);
            if rejected {
                ExitCode::from(check::INVOCATION_ERROR)
            } else {
                ExitCode::SUCCESS
            }
        }
    }
}

fn act(invocation: Invocation) -> ExitCode {
    if let Some(stack_size) = invocation.stack_size()
        && let Some(error) = stack_size_setting(stack_size)
    {
        return error.report(check::INVOCATION_ERROR);
    }
    match invocation {
        Invocation::Help => {
            command_line::root_help().print_message(100);
            ExitCode::SUCCESS
        }
        Invocation::Version => {
            println!("rill {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Invocation::Check { entry } => check::run(&entry),
        Invocation::Lsp => unavailable("lsp"),
        #[cfg(feature = "llvm")]
        Invocation::Build {
            entry,
            output,
            check_allocations,
            stack_size,
        } => compile::build(
            &entry,
            output.as_deref(),
            check_allocations,
            stack_size.bytes(),
        ),
        #[cfg(feature = "llvm")]
        Invocation::Run {
            entry,
            arguments,
            check_allocations,
            stack_size,
        } => compile::run(&entry, &arguments, check_allocations, stack_size.bytes()),
        #[cfg(feature = "llvm")]
        Invocation::Test {
            entry,
            check_allocations,
            report_format,
            report_file,
            stack_size,
        } => test(
            entry,
            check_allocations,
            report_format,
            report_file,
            stack_size.bytes(),
        ),
        #[cfg(not(feature = "llvm"))]
        Invocation::Build { .. } => unavailable("build"),
        #[cfg(not(feature = "llvm"))]
        Invocation::Run { .. } => unavailable("run"),
        #[cfg(not(feature = "llvm"))]
        Invocation::Test { .. } => unavailable("test"),
    }
}

fn stack_size_setting(stack_size: StackSize) -> Option<DriverError> {
    let bytes = stack_size.bytes();
    if !(MIN_STACK_SIZE..=MAX_STACK_SIZE).contains(&bytes) {
        return Some(DriverError::new(
            check::INVALID_BUILD_SETTING,
            format!(
                "the stack size {bytes} is outside the limits {MIN_STACK_SIZE}..={MAX_STACK_SIZE}"
            ),
        ));
    }
    None
}

#[cfg(feature = "llvm")]
fn test(
    entry: String,
    check_allocations: bool,
    report_format: Option<ReportFormat>,
    report_file: Option<String>,
    stack_size: u64,
) -> ExitCode {
    let jsonl = matches!(report_format, Some(ReportFormat::Jsonl));
    let report_file = match (jsonl, &report_file) {
        (true, Some(path)) if path == "-" => {
            return fail(
                "test JSONL needs --report-file <path> naming a file, not standard output",
            );
        }
        (true, None) => {
            return fail(
                "test JSONL needs --report-file <path> naming a file, not standard output",
            );
        }
        (false, Some(_)) => return fail("--report-file applies only to --report-format jsonl"),
        (_, file) => file.clone(),
    };
    compile::test(
        &entry,
        check_allocations,
        report_file.as_deref(),
        stack_size,
    )
}

fn unavailable(command: &str) -> ExitCode {
    DriverError::unavailable(format!(
        "'{command}' is not implemented in this scaffold; no compiler operation or LSP server was started"
    ))
    .report(check::INVOCATION_ERROR)
}

#[cfg(feature = "llvm")]
fn fail(message: &str) -> ExitCode {
    DriverError::invocation(message).report(check::INVOCATION_ERROR)
}
