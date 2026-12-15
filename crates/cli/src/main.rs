mod check;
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
use std::env;
use std::ffi::OsString;
use std::process::ExitCode;

macro_rules! driver_messages {
    () => {
        "\
A driver message prints as error[R0603] (an invalid invocation), error[R0604]
(an input, artifact or report that cannot be read or written), error[R0602]
(an unavailable command or toolchain) or error[R9000] (an internal tool
failure, status 3), followed by the message and no location. A limit that
stops analysis prints a rill: analysis is incomplete line with status 3 and no
code.
"
    };
}

#[cfg(feature = "llvm")]
const HELP: &str = concat!(
    "\
Rill compiler scaffold

Usage: rill <command> [<entry>]
       rill --help
       rill --version

Commands:
  check <entry>    Check without code generation or execution
  build <entry> [-o <path>]
                   Build an executable, ./<entry stem> by default
  run <entry> [<argument>...]
                   Build and run a program, then delete the executable
  test [--report-format human|jsonl] [--report-file <path>]
       [--max-diagnostics <count>] <entry>
                   Build and run the expectations, then delete the executable

Commands (not implemented):
  lsp             Start the language server

Global commands:
  help, -h, --help        Show this help
  version, -V, --version  Show version

check, build and run read the entry and its imports from the installed layout
beside the rill binary (<prefix>/bin/rill, <prefix>/lib/rill/std and
<prefix>/lib/rill/runtime/<target>), run the front end and print its report on
standard error. check generates no code and executes no startup, user code or
expectation. build and run then lower the program to an object and link it
with the runtime archive of that layout through the host cc. run passes every
argument after the entry to the program untouched, with the entry as argument
zero, and exits with the program's status, or 128 plus the signal number when
a signal ends it. SIGINT or SIGTERM sent to run stops the program, deletes the
executable and exits 130 or 143. build and run leave no executable on a failure.
test checks the program in test mode, builds one executable that evaluates every
expectation of the loaded modules in order and links it with the test runtime
archive of that layout, runs it with no arguments and the standard streams
inherited, deletes it and prints a report on standard error: one line for each
expectation (its location, pass or fail, and for a failure its expression text),
then the counts discovered, evaluated, passed and failed. A panic or a signal
that ends the test program is reported as an early end naming the first
expectation without a result. The human report prints at most 20 failed
expectations or findings, or --max-diagnostics <count> (a positive count, not
with --report-format jsonl), and says how many it omitted. test takes only
--report-format, --report-file and --max-diagnostics, all before the entry, and
nothing after the entry. --report-format jsonl needs
--report-file <path>, a file that is not the entry, not a file of the
installation and not standard output or standard error: it receives one JSON
record per line (version 1 of docs/diagnostic-report.schema.json): an
expectationResult for each result in test order, a diagnostic for each finding
that refuses the run, a toolFailure for a result that cannot be correct, and a
last summary. The human report still goes to standard error. test exits 0 when
every expectation passed, 1 when one failed or the program ended early, and 3
when the test program writes a result that cannot be correct. SIGINT or SIGTERM
sent to test stops the program, writes the report of the results read and exits
130 or 143. The other
commands do not read source files, generate code, execute user code, run
expectations, or start an LSP server, and do not open
entry paths.

Help and version exit 0. check exits 0 for a compilable program, 1 for a
source finding or a valid program the compiler cannot compile yet (R0605), 2
for an invalid invocation such as an unreadable entry, and 3 when analysis
stops at a limit and is incomplete. build, run and test use the same statuses, exit
1 when cc is missing or fails, and exit 3 when the backend fails. Invalid
invocations and unavailable
commands exit 2 with an explanation on stderr. Unavailability is a scaffold
limitation, not a compiler check/build/test outcome or an internal compiler
failure. The driver contract also defines interruption (130).

",
    driver_messages!()
);

#[cfg(not(feature = "llvm"))]
const HELP: &str = concat!(
    "\
Rill compiler scaffold

Usage: rill <command> [<entry>]
       rill --help
       rill --version

Commands:
  check <entry>    Check without code generation or execution

Commands (not implemented):
  build [<entry>]  Build an executable
  run [<entry>]    Build and run a program
  test [<entry>]   Check and run expectations
  lsp             Start the language server

Global commands:
  help, -h, --help        Show this help
  version, -V, --version  Show version

check reads the entry and its imports from the installed layout beside the
rill binary (<prefix>/bin/rill, <prefix>/lib/rill/std and
<prefix>/lib/rill/runtime/<target>), runs the front end and prints its report
on standard error. It generates no code and executes no startup, user code or
expectation. The other commands do not read source files, generate code,
execute user code, run expectations, or start an LSP server, and do not open
entry paths. Command options and additional arguments are not supported.

Help and version exit 0. check exits 0 for a compilable program, 1 for a
source finding or a valid program the compiler cannot compile yet (R0605), 2
for an invalid invocation such as an unreadable entry, and 3 when analysis
stops at a limit and is incomplete. Invalid invocations and unavailable
commands exit 2 with an explanation on stderr. Unavailability is a scaffold
limitation, not a compiler check/build/test outcome or an internal compiler
failure. The driver contract also defines interruption (130).

",
    driver_messages!()
);

fn main() -> ExitCode {
    #[cfg_attr(not(feature = "llvm"), allow(unused_mut))]
    let mut raw: Vec<OsString> = env::args_os().skip(1).collect();
    #[cfg(feature = "llvm")]
    let check_allocations = take_check_allocations(&mut raw);
    let program_arguments = cfg!(feature = "llvm") && raw.first().is_some_and(|arg| arg == "run");
    let checked = if program_arguments {
        raw.len().min(2)
    } else {
        raw.len()
    };
    let args: Option<Vec<_>> = raw[..checked].iter().map(|arg| arg.to_str()).collect();
    let Some(args) = args else {
        return fail("arguments must be valid UTF-8");
    };

    let Some(command) = args.first().copied() else {
        return fail("expected a command; use 'rill --help'");
    };
    let rest = &args[1..];

    #[cfg(feature = "llvm")]
    if command == "test" {
        return test(rest);
    }

    match command {
        "help" | "-h" | "--help" if rest.is_empty() => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        "version" | "-V" | "--version" if rest.is_empty() => {
            println!("rill {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "help" | "-h" | "--help" | "version" | "-V" | "--version" => {
            fail("help and version do not accept additional arguments")
        }
        "build" | "check" | "run" | "test" => {
            let takes_more = cfg!(feature = "llvm") && matches!(command, "build" | "run");
            if rest.len() > 1 && !takes_more {
                return fail("expected at most one entry path; use 'rill --help'");
            }
            if rest.first().is_some_and(|entry| entry.starts_with('-')) {
                return fail("command options are not supported; use 'rill --help'");
            }
            match (command, rest.first()) {
                ("check", Some(entry)) => check::run(entry),
                ("check", None) => fail("check expects an entry path; use 'rill --help'"),
                #[cfg(feature = "llvm")]
                ("build", Some(entry)) => build(entry, &rest[1..], check_allocations),
                #[cfg(feature = "llvm")]
                ("run", Some(entry)) => compile::run(entry, &raw[2..], check_allocations),
                #[cfg(feature = "llvm")]
                ("build" | "run", None) => fail(&format!(
                    "{command} expects an entry path; use 'rill --help'"
                )),
                _ => unavailable(command),
            }
        }
        "lsp" => {
            if !rest.is_empty() {
                return fail("lsp does not accept arguments");
            }
            unavailable(command)
        }
        _ => fail("unknown command; use 'rill --help'"),
    }
}

#[cfg(feature = "llvm")]
fn take_check_allocations(raw: &mut Vec<OsString>) -> bool {
    let Some(command) = raw.first().and_then(|command| command.to_str()) else {
        return false;
    };
    let (builds, runs) = (command == "build", command == "run");
    if !builds && !runs {
        return false;
    }
    let mut found = false;
    let mut index = 1;
    while index < raw.len() {
        let arg = &raw[index];
        if arg == "--check-allocations" {
            raw.remove(index);
            found = true;
            continue;
        }
        if runs && !arg.to_str().is_some_and(|arg| arg.starts_with('-')) {
            break;
        }
        index += if builds && arg == "-o" { 2 } else { 1 };
    }
    found
}

#[cfg(feature = "llvm")]
fn build(entry: &str, options: &[&str], check_allocations: bool) -> ExitCode {
    match options {
        [] => compile::build(entry, None, check_allocations),
        ["-o", path] => compile::build(entry, Some(path), check_allocations),
        ["-o"] => fail("-o expects an output path; use 'rill --help'"),
        _ => fail("build accepts only -o <path> after the entry; use 'rill --help'"),
    }
}

#[cfg(feature = "llvm")]
fn positive_count(text: &str) -> Option<usize> {
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|&count| count > 0)
}

#[cfg(feature = "llvm")]
fn test(rest: &[&str]) -> ExitCode {
    let (mut format, mut file, mut limit, mut index) = (None, None, None, 0);
    while let Some(&option) = rest.get(index) {
        let slot = match option {
            "--report-format" => &mut format,
            "--report-file" => &mut file,
            "--max-diagnostics" => &mut limit,
            _ if option.starts_with('-') => {
                return fail(
                    "command options are not supported besides --report-format, --report-file and --max-diagnostics; use 'rill --help'",
                );
            }
            _ => break,
        };
        let Some(&value) = rest.get(index + 1) else {
            return fail(&format!("{option} expects a value; use 'rill --help'"));
        };
        if slot.replace(value).is_some() {
            return fail(&format!("{option} is given twice; use 'rill --help'"));
        }
        index += 2;
    }
    let limit = match limit.map(positive_count) {
        None => None,
        Some(Some(count)) => Some(count),
        Some(None) => return fail("--max-diagnostics expects a positive count; use 'rill --help'"),
    };
    let jsonl = match format {
        None | Some("human") => false,
        Some("jsonl") => true,
        Some(_) => return fail("--report-format expects human or jsonl; use 'rill --help'"),
    };
    let report_file = match (jsonl, file) {
        (true, Some("-")) | (true, None) => {
            return fail(
                "test JSONL needs --report-file <path> naming a file, not standard output",
            );
        }
        (false, Some(_)) => return fail("--report-file applies only to --report-format jsonl"),
        (_, file) => file,
    };
    if jsonl && limit.is_some() {
        return fail(
            "--max-diagnostics applies only to the human report, not --report-format jsonl",
        );
    }
    match &rest[index..] {
        [entry] => compile::test(
            entry,
            report_file,
            limit.unwrap_or(check::PRIMARY_REPORT_LIMIT),
        ),
        [] => fail("test expects an entry path; use 'rill --help'"),
        _ => fail("expected at most one entry path, after the options; use 'rill --help'"),
    }
}

fn unavailable(command: &str) -> ExitCode {
    DriverError::unavailable(format!(
        "'{command}' is not implemented in this scaffold; no compiler operation or LSP server was started"
    ))
    .report(check::INVOCATION_ERROR)
}

fn fail(message: &str) -> ExitCode {
    DriverError::invocation(message).report(check::INVOCATION_ERROR)
}
