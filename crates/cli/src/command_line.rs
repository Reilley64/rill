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
        stack_size: StackSize,
    },
    Run {
        entry: String,
        arguments: Vec<OsString>,
        check_allocations: bool,
        stack_size: StackSize,
    },
    Test {
        entry: String,
        check_allocations: bool,
        report_format: Option<ReportFormat>,
        report_file: Option<String>,
        stack_size: StackSize,
    },
    Lsp,
}

impl Invocation {
    pub(crate) fn stack_size(&self) -> Option<StackSize> {
        match self {
            Self::Build { stack_size, .. }
            | Self::Run { stack_size, .. }
            | Self::Test { stack_size, .. } => Some(*stack_size),
            Self::Check { .. } | Self::Lsp | Self::Help | Self::Version => None,
        }
    }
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

pub(crate) const DEFAULT_STACK_SIZE: u64 = 8 * 1024 * 1024;
pub(crate) const MIN_STACK_SIZE: u64 = 64 * 1024;
pub(crate) const MAX_STACK_SIZE: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub(crate) struct StackSize(pub(crate) u64);

impl StackSize {
    pub(crate) fn bytes(self) -> u64 {
        self.0
    }
}

impl FromStr for StackSize {
    type Err = String;

    fn from_str(word: &str) -> Result<Self, Self::Err> {
        let (digits, multiplier) = if let Some(digits) = word.strip_suffix("KiB") {
            (digits, 1024u64)
        } else if let Some(digits) = word.strip_suffix("MiB") {
            (digits, 1024u64 * 1024)
        } else if let Some(digits) = word.strip_suffix("GiB") {
            (digits, 1024u64 * 1024 * 1024)
        } else {
            (word, 1u64)
        };
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(format!("{word:?} is not a stack size"));
        }
        let bytes: u64 = digits
            .parse()
            .map_err(|_| format!("{word:?} is past the largest stack size"))?;
        let total = bytes
            .checked_mul(multiplier)
            .ok_or_else(|| format!("{word:?} is past the largest stack size"))?;
        Ok(Self(total))
    }
}

#[cfg(feature = "llvm")]
const BUILD_DESCR: &str = "Build an executable, ./<entry stem> by default";
#[cfg(not(feature = "llvm"))]
const BUILD_DESCR: &str =
    "Build an executable, ./<entry stem> by default (not implemented in this build)";
#[cfg(feature = "llvm")]
const RUN_DESCR: &str = "Build and run a program, then delete the executable";
#[cfg(not(feature = "llvm"))]
const RUN_DESCR: &str =
    "Build and run a program, then delete the executable (not implemented in this build)";
#[cfg(feature = "llvm")]
const TEST_DESCR: &str = "Build and run the expectations, then delete the executable";
#[cfg(not(feature = "llvm"))]
const TEST_DESCR: &str =
    "Build and run the expectations, then delete the executable (not implemented in this build)";

const FOOTER: &str = "\
A command line that bpaf rejects prints bpaf's error on standard error and exits 2
with no code. A driver message prints as error[R0603] (an invalid invocation found
after parsing), error[R0604] (an input, artifact or report that cannot be read or
written), error[R0602] (an unavailable command or toolchain), error[R0601] (a build
setting outside its limits) or error[R9000] (an internal tool failure, status 3),
followed by the message and no location. A limit that stops analysis prints a rill:
analysis is incomplete line with status 3 and no code.
";

fn check_allocations() -> impl Parser<bool> {
    long("check-allocations")
        .req_flag(())
        .many()
        .map(|words: Vec<()>| !words.is_empty())
        .hide()
}

fn stack_size() -> impl Parser<StackSize> {
    long("stack-size")
        .argument::<StackSize>("size")
        .help("program stack size, from 64KiB to 1GiB (default 8MiB)")
        .optional()
        .map(|size| size.unwrap_or(StackSize(DEFAULT_STACK_SIZE)))
}

fn run_options() -> impl Parser<(bool, StackSize)> {
    construct!(flags(check_allocations()), size(stack_size()))
}

pub(crate) fn root() -> bpaf::OptionParser<Invocation> {
    let check = construct!(Invocation::Check { entry(positional::<String>("entry")) })
        .to_options()
        .descr("Check without code generation or execution")
        .command("check");
    let build = construct!(Invocation::Build {
        check_allocations(check_allocations()),
        stack_size(stack_size()),
        output(
            short('o')
                .argument::<String>("path")
                .help("Write the built executable to this path")
                .optional()
        ),
        entry(positional::<String>("entry")),
    })
    .to_options()
    .descr(BUILD_DESCR)
    .command("build");
    let run = construct!(
        options(run_options()),
        entry(positional::<String>("entry").non_strict()),
        arguments(positional::<OsString>("argument").strict().many())
    )
    .map(
        |((check_allocations, stack_size), entry, arguments)| Invocation::Run {
            check_allocations,
            stack_size,
            entry,
            arguments,
        },
    )
    .to_options()
    .descr(RUN_DESCR)
    .command("run");
    let test = construct!(Invocation::Test {
        check_allocations(check_allocations()),
        report_format(
            long("report-format")
                .argument::<ReportFormat>("format")
                .help("human (the default) or jsonl; jsonl needs --report-file <path>")
                .optional()
        ),
        report_file(
            long("report-file")
                .argument::<String>("path")
                .help("Write the JSONL report to this file; jsonl requires it")
                .optional()
        ),
        stack_size(stack_size()),
        entry(positional::<String>("entry")),
    })
    .to_options()
    .descr(TEST_DESCR)
    .command("test");
    let lsp = bpaf::pure(Invocation::Lsp)
        .to_options()
        .descr("Start the language server (not implemented)")
        .command("lsp");
    let help = bpaf::pure(Invocation::Help)
        .to_options()
        .descr("Show this help")
        .command("help");
    let version = bpaf::pure(Invocation::Version)
        .to_options()
        .descr("Show version")
        .command("version");
    let flags = short('V')
        .long("version")
        .help("Show version")
        .req_flag(())
        .map(|()| Invocation::Version);
    construct!([check, build, run, test, lsp, help, version, flags])
        .to_options()
        .descr("Rill compiler scaffold")
        .footer(FOOTER)
}

pub(crate) fn parse() -> Result<Invocation, bpaf::ParseFailure> {
    root().run_inner(Args::current_args().set_name("rill"))
}

pub(crate) fn root_help() -> bpaf::ParseFailure {
    match root().run_inner(Args::from(&["--help"]).set_name("rill")) {
        Err(failure) => failure,
        Ok(_) => unreachable!("the root parser always renders help for --help"),
    }
}

fn lax_run() -> bpaf::OptionParser<((bool, StackSize), Vec<OsString>)> {
    construct!(
        options(run_options()),
        words(positional::<OsString>("word").non_strict().many())
    )
    .to_options()
    .descr(RUN_DESCR)
}

fn parse_lax_run(
    words: &[OsString],
) -> Result<((bool, StackSize), Vec<OsString>), bpaf::ParseFailure> {
    lax_run().run_inner(Args::from(words).set_name("rill"))
}

fn judge_run_option_failure(
    words: &[OsString],
    mut parse: impl FnMut(&[OsString]) -> Result<((bool, StackSize), Vec<OsString>), bpaf::ParseFailure>,
) -> Option<bpaf::ParseFailure> {
    if words.first().and_then(|word| word.to_str()) != Some("run") {
        return None;
    }
    let judged = match words[1..]
        .iter()
        .position(|word| word.to_str() == Some("--"))
    {
        Some(at) => &words[1..1 + at],
        None => &words[1..],
    };
    let mut mistakes = 0;
    for end in 1..=judged.len() {
        match parse(&judged[..end]) {
            Ok((_, found)) => {
                if found.len() > 1 {
                    return None;
                }
                mistakes = 0;
            }
            Err(_) => {
                mistakes += 1;
                if mistakes == 2 {
                    break;
                }
            }
        }
    }
    parse(judged).err()
}

pub(crate) fn run_option_failure(words: &[OsString]) -> Option<bpaf::ParseFailure> {
    judge_run_option_failure(words, parse_lax_run)
}

#[cfg(test)]
mod tests {
    use super::{judge_run_option_failure, parse_lax_run, root};
    use std::ffi::OsString;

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

    #[test]
    fn test_accepts_the_hidden_allocation_option_in_any_position_and_when_repeated() {
        for words in [
            &["test", "--check-allocations", "entry.rill"][..],
            &["test", "entry.rill", "--check-allocations"][..],
            &[
                "test",
                "--check-allocations",
                "entry.rill",
                "--check-allocations",
            ][..],
        ] {
            let parsed = root().run_inner(bpaf::Args::from(words).set_name("rill"));
            assert!(parsed.is_ok(), "{words:?}: {parsed:?}");
        }
    }

    fn failure_of(words: &[&str]) -> Option<String> {
        let words: Vec<OsString> = words.iter().map(OsString::from).collect();
        super::run_option_failure(&words).map(|failure| failure.unwrap_stderr())
    }

    #[test]
    fn a_mistyped_option_of_run_is_reported_with_bpafs_own_text() {
        for words in [
            vec!["run", "--stacksize", "64KiB", "h.rill"],
            vec!["run", "h.rill", "--stacksize", "64KiB"],
        ] {
            let text = failure_of(&words).unwrap_or_else(|| panic!("{words:?} kept its error"));
            assert!(text.contains("--stacksize"), "{words:?}: {text}");
            assert!(text.contains("did you mean"), "{words:?}: {text}");
        }
    }

    #[test]
    fn an_option_run_does_not_have_is_reported_by_name() {
        let text = failure_of(&["run", "-o", "x", "h.rill"]).expect("the error is named");
        assert!(text.contains("-o"), "{text}");
    }

    #[test]
    fn a_repeated_option_of_run_is_reported_as_bpaf_reports_it() {
        let text = failure_of(&[
            "run",
            "--stack-size",
            "64KiB",
            "--stack-size",
            "1MiB",
            "h.rill",
        ])
        .expect("the error is named");
        assert!(text.contains("cannot be used multiple times"), "{text}");
    }

    #[test]
    fn words_that_are_not_option_mistakes_keep_the_original_error() {
        for words in [
            vec!["run", "h.rill", "Ada"],
            vec!["run"],
            vec!["run", "--", "h.rill"],
            vec!["check", "--stacksize", "x"],
        ] {
            assert!(failure_of(&words).is_none(), "{words:?} changed its error");
        }
    }

    #[test]
    fn a_missing_option_value_is_reported_with_bpafs_own_text() {
        let text = failure_of(&["run", "--stack-size"]).expect("the error is named");
        assert!(text.contains("--stack-size"), "{text}");
    }

    fn counted_parses(prefix: &[&str], extra: usize) -> (Option<String>, usize) {
        let words: Vec<OsString> = prefix
            .iter()
            .map(|word| OsString::from(*word))
            .chain((0..extra).map(|index| OsString::from(format!("w{index}"))))
            .collect();
        let mut count = 0;
        let failure = judge_run_option_failure(&words, |prefix| {
            count += 1;
            parse_lax_run(prefix)
        })
        .map(|failure| failure.unwrap_stderr());
        (failure, count)
    }

    #[test]
    fn the_number_of_parses_does_not_grow_with_the_words_after_a_mistake() {
        for prefix in [
            vec!["run", "--stacksize", "64KiB", "h.rill"],
            vec!["run", "h.rill", "--nope"],
        ] {
            let (short_failure, short_count) = counted_parses(&prefix, 10);
            let (long_failure, long_count) = counted_parses(&prefix, 100);
            assert!(short_failure.is_some(), "{prefix:?} kept its error");
            assert_eq!(short_failure, long_failure, "{prefix:?} changed its text");
            assert_eq!(
                short_count, long_count,
                "{prefix:?}: {short_count} parses at 10 words then {long_count} at 100"
            );
            assert!(long_count <= 4, "{prefix:?} was parsed {long_count} times");
        }
    }

    #[test]
    fn a_mistake_inside_a_prefix_is_not_repaired_by_later_words() {
        const WORDS: [&str; 10] = [
            "--stack-size",
            "64KiB",
            "--stack-size=64KiB",
            "x",
            "h.rill",
            "--check-allocations",
            "--nope",
            "-o",
            "--help",
            "--",
        ];
        let mut tails: Vec<Vec<OsString>> = vec![vec![]];
        for _ in 0..4 {
            let previous = tails.clone();
            for word in WORDS {
                for mut tail in previous.clone() {
                    tail.push(OsString::from(word));
                    tails.push(tail);
                }
            }
        }
        for tail in &tails {
            let words: Vec<OsString> = std::iter::once(OsString::from("run"))
                .chain(tail.iter().cloned())
                .collect();
            let judged = match words[1..]
                .iter()
                .position(|word| word.to_str() == Some("--"))
            {
                Some(at) => &words[1..1 + at],
                None => &words[1..],
            };
            let mut refusing = 0;
            let mut sealed = false;
            for end in 1..=judged.len() {
                let ok = parse_lax_run(&judged[..end]).is_ok();
                assert!(
                    !sealed || !ok,
                    "{words:?}: a prefix parses after two refusals"
                );
                if ok {
                    refusing = 0;
                } else {
                    refusing += 1;
                    if refusing == 2 {
                        sealed = true;
                    }
                }
            }
        }
    }
}
