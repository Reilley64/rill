use bpaf::{Args, Parser, construct, long, positional, short};
use std::ffi::OsString;
use std::str::FromStr;

#[cfg_attr(
    not(feature = "llvm"),
    expect(
        dead_code,
        reason = "build, run and test data is read only with the llvm feature"
    )
)]
#[derive(Debug, Clone)]
pub(crate) enum Invocation {
    Help,
    Version,
    Check {
        entry: String,
    },
    Build {
        entry: String,
        output: Option<String>,
        check_allocations: bool,
    },
    Run {
        entry: String,
        arguments: Vec<OsString>,
        check_allocations: bool,
    },
    Test {
        entry: String,
        report_format: Option<ReportFormat>,
        report_file: Option<String>,
    },
    Lsp,
}

#[derive(Debug, Clone)]
pub(crate) enum ReportFormat {
    Human,
    Jsonl,
}

impl FromStr for ReportFormat {
    type Err = String;

    fn from_str(word: &str) -> Result<Self, Self::Err> {
        match word {
            "human" => Ok(Self::Human),
            "jsonl" => Ok(Self::Jsonl),
            _ => Err(format!("expected human or jsonl, got {word:?}")),
        }
    }
}

const FOOTER: &str = "\
A command line that bpaf rejects prints bpaf's error on standard error and exits 2
with no code. A driver message prints as error[R0603] (an invalid invocation found
after parsing), error[R0604] (an input, artifact or report that cannot be read or
written), error[R0602] (an unavailable command or toolchain) or error[R9000] (an
internal tool failure, status 3), followed by the message and no location. A limit
that stops analysis prints a rill: analysis is incomplete line with status 3 and no
code.
";

fn check_allocations() -> impl Parser<bool> {
    long("check-allocations")
        .req_flag(())
        .many()
        .map(|words: Vec<()>| !words.is_empty())
        .hide()
}

pub(crate) fn root() -> bpaf::OptionParser<Invocation> {
    let check = construct!(Invocation::Check { entry(positional::<String>("entry")) })
        .to_options()
        .descr("Check without code generation or execution")
        .command("check");
    let build = construct!(Invocation::Build {
        output(short('o').argument::<String>("path").optional()),
        entry(positional::<String>("entry")),
        check_allocations(check_allocations()),
    })
    .to_options()
    .descr("Build an executable, ./<entry stem> by default")
    .command("build");
    let run = construct!(Invocation::Run {
        entry(positional::<String>("entry").non_strict()),
        arguments(positional::<OsString>("argument").strict().many()),
        check_allocations(check_allocations()),
    })
    .to_options()
    .descr("Build and run a program, then delete the executable")
    .command("run");
    let test = construct!(Invocation::Test {
        report_format(long("report-format").argument::<ReportFormat>("format").optional()),
        report_file(long("report-file").argument::<String>("path").optional()),
        entry(positional::<String>("entry")),
    })
    .to_options()
    .descr("Build and run the expectations, then delete the executable")
    .command("test");
    let lsp = bpaf::pure(Invocation::Lsp)
        .to_options()
        .descr("Start the language server")
        .command("lsp");
    let help = bpaf::pure(Invocation::Help).to_options().command("help");
    let version = bpaf::pure(Invocation::Version)
        .to_options()
        .command("version");
    let v_short = short('V').req_flag(()).map(|()| Invocation::Version);
    let v_long = long("version").req_flag(()).map(|()| Invocation::Version);
    construct!([check, build, run, test, lsp, help, version, v_short, v_long])
        .to_options()
        .descr("Rill compiler scaffold")
        .footer(FOOTER)
}

pub(crate) fn parse() -> Result<Invocation, bpaf::ParseFailure> {
    root().run_inner(Args::current_args())
}

pub(crate) fn root_help() -> bpaf::ParseFailure {
    let mut args = Args::from(&["--help"]);
    if let Some(name) = std::env::args_os().next().and_then(|arg0| {
        let path = std::path::PathBuf::from(arg0);
        path.file_name()?.to_str().map(str::to_owned)
    }) {
        args = args.set_name(&name);
    }
    match root().run_inner(args) {
        Err(failure) => failure,
        Ok(_) => unreachable!("the root parser always renders help for --help"),
    }
}

#[cfg(test)]
mod tests {
    use super::root;

    #[test]
    fn the_parser_satisfies_bpafs_invariants() {
        root().check_invariants(false);
    }

    #[test]
    fn the_root_help_names_the_usage_and_the_codes() {
        let help = super::root_help().unwrap_stdout();
        assert!(help.contains("Usage: rill"), "{help}");
        assert!(help.contains("error[R0603]"), "{help}");
        assert!(!help.contains("check-allocations"), "{help}");
    }
}
