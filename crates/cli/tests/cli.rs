use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Output};

const OPERATIONS: [&str; 4] = ["build", "check", "run", "test"];
#[cfg(feature = "llvm")]
const UNAVAILABLE: [&str; 0] = [];
#[cfg(not(feature = "llvm"))]
const UNAVAILABLE: [&str; 3] = ["build", "run", "test"];
fn rill(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rill"))
        .args(args)
        .output()
        .expect("run the rill executable")
}

fn assert_failure_coded(output: &Output, code: &str, message: &str) {
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = std::str::from_utf8(&output.stderr).expect("UTF-8 error message");
    assert!(stderr.starts_with(&format!("error[{code}]: ")), "{stderr}");
    assert!(!stderr.contains(" --> "), "{stderr}");
    assert!(stderr.contains(message), "{stderr}");
}

fn assert_failure(output: &Output, message: &str) {
    assert_failure_coded(output, "R0603", message);
}

fn assert_parse_error(output: &Output, word: &str) {
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = std::str::from_utf8(&output.stderr).expect("UTF-8 error message");
    assert!(!stderr.contains("error["), "{stderr}");
    assert!(stderr.contains(word), "{stderr}");
}

fn assert_unavailable(output: &Output, command: &str) {
    assert_failure_coded(
        output,
        "R0602",
        &format!("'{command}' is not implemented in this scaffold"),
    );
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("no compiler operation or LSP server was started")
    );
}

#[test]
fn help_is_real_and_describes_scaffold_status() {
    for spelling in ["help", "--help", "-h"] {
        let output = rill(&[spelling]);
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        let help = std::str::from_utf8(&output.stdout).expect("UTF-8 help");
        assert!(help.contains("Usage: rill"));
        for command in ["build", "check", "run", "test", "lsp"] {
            assert!(help.contains(command), "{help}");
        }
        assert!(!help.contains("check-allocations"), "{help}");
        let markers = help.matches("not implemented").count();
        if cfg!(feature = "llvm") {
            assert_eq!(markers, 1, "{help}");
        } else {
            assert_eq!(markers, 4, "{help}");
        }
    }
}

#[test]
fn help_names_every_code_a_driver_message_prints_in_one_paragraph() {
    let output = rill(&["--help"]);
    let help = std::str::from_utf8(&output.stdout).expect("UTF-8 help");
    let paragraph = "\
A command line that bpaf rejects prints bpaf's error on standard error and exits 2
with no code. A driver message prints as error[R0603] (an invalid invocation found
after parsing), error[R0604] (an input, artifact or report that cannot be read or
written), error[R0602] (an unavailable command or toolchain), error[R0601] (a build
setting outside its limits) or error[R9000] (an internal tool failure, status 3),
followed by the message and no location. A limit that stops analysis prints a rill:
analysis is incomplete line with status 3 and no code.
";
    let normalize = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let help = normalize(help);
    assert_eq!(help.matches(&normalize(paragraph)).count(), 1, "{help}");
}

#[test]
fn the_help_word_prints_the_same_text_as_the_help_flag() {
    let flag = rill(&["--help"]);
    let word = rill(&["help"]);
    assert!(flag.status.success(), "{flag:?}");
    assert!(word.status.success(), "{word:?}");
    assert_eq!(word.stdout, flag.stdout);
}

#[test]
fn help_of_every_command_exits_zero_on_standard_output() {
    for command in ["build", "check", "run", "test", "lsp"] {
        for spelling in ["--help", "-h"] {
            let output = rill(&[command, spelling]);
            assert_eq!(output.status.code(), Some(0), "{output:?}");
            assert!(!output.stdout.is_empty(), "{output:?}");
            assert!(
                !String::from_utf8_lossy(&output.stdout).contains("check-allocations"),
                "{output:?}"
            );
            assert!(output.stderr.is_empty(), "{output:?}");
        }
    }
}

#[test]
fn help_ignores_words_after_it() {
    for args in [&["--help", "extra"][..], &["-h", "extra"]] {
        let output = rill(args);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert!(!output.stdout.is_empty(), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
    }
}

#[test]
fn version_uses_the_package_version() {
    for spelling in ["version", "--version", "-V"] {
        let output = rill(&[spelling]);
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        assert_eq!(
            output.stdout,
            format!("rill {}\n", env!("CARGO_PKG_VERSION")).as_bytes()
        );
    }
}

#[test]
fn every_unavailable_command_fails_without_fake_output() {
    for command in ["build", "run", "test"] {
        assert_parse_error(&rill(&[command]), "expected `<entry>`");
    }
    assert_unavailable(&rill(&["lsp"]), "lsp");
}

#[test]
fn entry_paths_are_not_resolved_or_required_to_be_readable_sources() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let missing = crate_dir.join("tests/source-that-does-not-exist.rill");
    assert!(!missing.exists());

    let test_source = crate_dir.join("tests/cli.rs");
    for command in UNAVAILABLE {
        for entry in [missing.as_path(), crate_dir, test_source.as_path()] {
            let output = Command::new(env!("CARGO_BIN_EXE_rill"))
                .arg(command)
                .arg(entry)
                .output()
                .expect("run with an unopened entry path");
            assert_unavailable(&output, command);
        }
    }
}

#[cfg(unix)]
#[test]
fn source_and_lsp_input_are_not_read() {
    use std::process::Stdio;
    use std::thread;
    use std::time::{Duration, Instant};

    for command in UNAVAILABLE.into_iter().chain(["lsp"]) {
        let mut process = Command::new(env!("CARGO_BIN_EXE_rill"));
        process.arg(command);
        if command != "lsp" {
            process.arg("/dev/stdin");
        }
        let mut child = process
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run with an open, empty input pipe");
        let deadline = Instant::now() + Duration::from_secs(5);
        while child.try_wait().expect("check child status").is_none() {
            if Instant::now() >= deadline {
                child.kill().expect("stop blocked child");
                child.wait().expect("reap blocked child");
                panic!("{command} waited for input instead of failing");
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_unavailable(&child.wait_with_output().expect("collect output"), command);
    }
}

#[test]
fn check_needs_an_entry_path() {
    assert_parse_error(&rill(&["check"]), "expected `<entry>`");
}

#[test]
fn unknown_and_missing_commands_are_invocation_errors() {
    assert_parse_error(&rill(&[]), "expected `COMMAND");
    for command in ["unknown", "--unknown", "explain", ""] {
        let output = rill(&[command]);
        assert_parse_error(&output, "expected `COMMAND");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(command),
            "{output:?}"
        );
    }
    assert_parse_error(&rill(&["unknown\ncommand"]), "expected `COMMAND");
}

#[test]
fn extra_arguments_and_unsupported_options_are_rejected() {
    for command in ["help", "version", "--version", "-V"] {
        let output = rill(&[command, "extra"]);
        assert_parse_error(&output, "`extra` is not expected");
    }
    for command in ["build", "check", "test"] {
        assert_parse_error(
            &rill(&[command, "entry.rill", "extra"]),
            "`extra` is not expected",
        );
    }
    assert_parse_error(&rill(&["run", "entry.rill", "extra"]), "right side of `--`");
    for command in OPERATIONS {
        assert_parse_error(&rill(&[command, "--unknown"]), "--unknown");
    }
    assert_parse_error(&rill(&["test", "--report-format"]), "requires an argument");
    assert_parse_error(&rill(&["lsp", "extra"]), "`extra` is not expected");
}

#[test]
fn a_mistyped_option_of_run_names_the_option() {
    for args in [
        vec!["run", "--stacksize", "64KiB", "h.rill"],
        vec!["run", "h.rill", "--stacksize", "64KiB"],
    ] {
        let output = rill(&args);
        assert_parse_error(&output, "--stacksize");
        let stderr = std::str::from_utf8(&output.stderr).expect("UTF-8 error message");
        assert!(stderr.contains("did you mean"), "{stderr}");
    }
}

#[test]
fn an_option_run_does_not_have_is_reported_by_name() {
    let output = rill(&["run", "-o", "x", "h.rill"]);
    assert_parse_error(&output, "-o");
}

#[test]
fn a_repeated_option_of_run_is_reported_as_bpaf_reports_it() {
    let output = rill(&[
        "run",
        "--stack-size",
        "64KiB",
        "--stack-size",
        "1MiB",
        "h.rill",
    ]);
    assert_parse_error(&output, "cannot be used multiple times");
}

#[test]
fn run_keeps_its_separator_text_for_words_that_are_not_option_mistakes() {
    let output = rill(&["run", "h.rill", "Ada"]);
    assert_parse_error(
        &output,
        "expected `<argument>` to be on the right side of `--`",
    );
    let output = rill(&["run", "--", "h.rill"]);
    assert_parse_error(&output, "expected `<entry>` to be on the left side of `--`");
}

#[test]
fn run_prints_the_error_of_the_first_mistake_on_the_line() {
    const SEPARATOR: &str = "expected `<argument>` to be on the right side of `--`";
    const SUGGESTION: &str = "no such flag: `--stacksize`, did you mean `--stack-size`?";
    let rows: &[(&[&str], &str)] = &[
        (&["run", "h.rill", "serve", "--port", "8080"], SEPARATOR),
        (&["run", "h.rill", "Ada", "--verbose"], SEPARATOR),
        (&["run", "h.rill", "Ada", "-v"], SEPARATOR),
        (&["run", "h.rill", "Ada", "--stacksize", "64KiB"], SEPARATOR),
        (
            &["run", "h.rill", "Ada", "--stack-size", "64KiB"],
            SEPARATOR,
        ),
        (&["run", "h.rill", "Ada"], SEPARATOR),
        (&["run", "--stacksize", "64KiB", "h.rill"], SUGGESTION),
        (&["run", "h.rill", "--stacksize", "64KiB"], SUGGESTION),
        (
            &["run", "-o", "x", "h.rill"],
            "`-o` is not expected in this context",
        ),
        (
            &["run", "h.rill", "--nope"],
            "`--nope` is not expected in this context",
        ),
        (
            &["run", "h.rill", "--port", "8080"],
            "`--port` is not expected in this context",
        ),
        (
            &[
                "run",
                "--stack-size",
                "64KiB",
                "--stack-size",
                "1MiB",
                "h.rill",
            ],
            "argument `--stack-size` cannot be used multiple times in this context",
        ),
        (
            &["run", "--stack-size", "x", "h.rill"],
            "couldn't parse `x`: \"x\" is not a stack size",
        ),
        (
            &["run", "--", "h.rill"],
            "expected `<entry>` to be on the left side of `--`",
        ),
        (
            &["run"],
            "expected `<entry>`, pass `--help` for usage information",
        ),
        (
            &["run", "--stack-size"],
            "`--stack-size` requires an argument `<size>`",
        ),
        (
            &["run", "--stack-size", "64KiB", "h.rill", "--nope"],
            "`--nope` is not expected in this context",
        ),
        (
            &["run", "--stack-size", "64KiB", "h.rill", "Ada", "--nope"],
            SEPARATOR,
        ),
    ];
    let mut mismatches: Vec<String> = Vec::new();
    for (args, text) in rows {
        let output = rill(args);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if output.status.code() != Some(2)
            || !output.stdout.is_empty()
            || stderr.contains("error[")
            || stderr.trim_end() != format!("Error: {text}")
        {
            mismatches.push(format!(
                "{args:?}: got {:?}, want {text:?}",
                stderr.trim_end()
            ));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn run_help_shows_the_arguments_after_the_separator() {
    let output = rill(&["run", "--help"]);
    assert!(output.status.success(), "{output:?}");
    let help = std::str::from_utf8(&output.stdout).expect("UTF-8 help");
    assert!(help.contains("-- [<argument>]"), "{help}");
}

#[test]
fn a_typo_of_the_hidden_option_does_not_suggest_it() {
    let output = rill(&["run", "--check-allocation", "h.rill"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = std::str::from_utf8(&output.stderr).expect("UTF-8 error message");
    assert!(!stderr.contains("error["), "{stderr}");
    assert!(!stderr.contains("check-allocations"), "{stderr}");
}

#[test]
fn a_typo_of_the_hidden_option_does_not_suggest_it_for_test() {
    let output = rill(&["test", "--check-allocation", "entry.rill"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("error["), "{stderr}");
    assert!(!stderr.contains("check-allocations"), "{stderr}");
}

#[test]
fn a_report_format_value_outside_human_and_jsonl_is_a_parse_error() {
    assert_parse_error(
        &rill(&["test", "--report-format", "xml", "entry.rill"]),
        "xml",
    );
}

#[test]
fn the_equals_and_attached_forms_reach_the_post_parse_stage() {
    let output = rill(&["build", "entry.rill", "-o=out"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(stderr.contains("error["), "{stderr}");
    if cfg!(feature = "llvm") {
        assert!(stderr.contains("not a readable file"), "{stderr}");
    } else {
        assert!(
            stderr.contains("is not implemented in this scaffold"),
            "{stderr}"
        );
    }
    let output = rill(&["build", "entry.rill", "-oout"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(stderr.contains("error["), "{stderr}");
    if cfg!(feature = "llvm") {
        assert!(stderr.contains("not a readable file"), "{stderr}");
    } else {
        assert!(
            stderr.contains("is not implemented in this scaffold"),
            "{stderr}"
        );
    }
    if cfg!(feature = "llvm") {
        assert_failure(
            &rill(&["test", "--report-format=jsonl", "entry.rill"]),
            "not standard output",
        );
    } else {
        assert_unavailable(
            &rill(&["test", "--report-format=jsonl", "entry.rill"]),
            "test",
        );
    }
}

#[test]
fn a_repeated_option_and_a_missing_value_are_parse_errors() {
    assert_parse_error(
        &rill(&[
            "test",
            "--report-format",
            "human",
            "--report-format",
            "jsonl",
            "entry.rill",
        ]),
        "multiple times",
    );
    assert_parse_error(
        &rill(&["build", "entry.rill", "-o", "a", "-o", "b"]),
        "multiple times",
    );
    assert_parse_error(
        &rill(&["build", "entry.rill", "-o"]),
        "requires an argument",
    );
}

#[test]
fn report_file_combinations_found_after_parsing_keep_their_code() {
    if cfg!(feature = "llvm") {
        assert_failure(
            &rill(&["test", "--report-file", "out.rill", "entry.rill"]),
            "applies only to --report-format jsonl",
        );
        assert_failure(
            &rill(&[
                "test",
                "--report-format",
                "jsonl",
                "--report-file",
                "-",
                "entry.rill",
            ]),
            "not standard output",
        );
    } else {
        assert_unavailable(
            &rill(&["test", "--report-file", "out.rill", "entry.rill"]),
            "test",
        );
        assert_unavailable(
            &rill(&[
                "test",
                "--report-format",
                "jsonl",
                "--report-file",
                "-",
                "entry.rill",
            ]),
            "test",
        );
    }
}

#[test]
fn a_typo_of_the_hidden_option_does_not_reveal_it() {
    let output = rill(&["build", "--check-allocation", "entry.rill"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(!stderr.contains("error["), "{stderr}");
    assert!(stderr.contains("--check-allocation"), "{stderr}");
    assert!(!stderr.contains("check-allocations"), "{stderr}");
}

#[test]
fn jsonl_without_a_named_report_file_keeps_its_code() {
    let output = rill(&["test", "--report-format", "jsonl", "entry.rill"]);
    if cfg!(feature = "llvm") {
        assert_failure(&output, "not standard output");
    } else {
        assert_unavailable(&output, "test");
    }
}

fn assert_invalid_encoding(arg: &OsStr) {
    for prefix in [None, Some("check")] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rill"));
        if let Some(prefix) = prefix {
            command.arg(prefix);
        }
        let output = command.arg(arg).output().expect("run with non-UTF-8 input");
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.contains("error["), "{stderr}");
        assert!(stderr.contains("invalid-"), "{stderr}");
    }
}

#[cfg(unix)]
#[test]
fn non_utf8_arguments_are_rejected_without_panicking() {
    use std::os::unix::ffi::OsStrExt;

    assert_invalid_encoding(OsStr::from_bytes(b"invalid-\xff"));
}

#[cfg(windows)]
#[test]
fn non_unicode_arguments_are_rejected_without_panicking() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    assert_invalid_encoding(&OsString::from_wide(&[0xd800]));
}

#[test]
fn a_stack_size_that_is_no_size_is_a_parse_error() {
    for word in ["64 MiB", "64mib", "64MB", "1.5MiB", "+5", "KiB"] {
        let output = rill(&["build", "--stack-size", word, "entry.rill"]);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.contains("error["), "{stderr}");
        assert!(stderr.contains(word), "{stderr}");
    }
}

#[test]
fn an_empty_stack_size_is_a_parse_error() {
    let output = rill(&["build", "--stack-size", "", "entry.rill"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("error["), "{stderr}");
    assert!(stderr.contains("stack size"), "{stderr}");
}

#[test]
fn a_negative_stack_size_is_a_parse_error() {
    for args in [
        vec!["build", "--stack-size", "-5", "entry.rill"],
        vec!["build", "--stack-size=-5", "entry.rill"],
    ] {
        let output = rill(&args);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.contains("error["), "{stderr}");
        assert!(stderr.contains("-5"), "{stderr}");
    }
}

#[test]
fn a_stack_size_past_u64_is_a_parse_error() {
    for word in ["99999999999999999999999", "99999999999GiB"] {
        let output = rill(&["build", "--stack-size", word, "entry.rill"]);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.contains("error["), "{stderr}");
        assert!(stderr.contains(word), "{stderr}");
    }
}

#[test]
fn a_second_stack_size_is_a_parse_error() {
    let output = rill(&[
        "build",
        "--stack-size",
        "64KiB",
        "--stack-size",
        "1MiB",
        "entry.rill",
    ]);
    assert_parse_error(&output, "multiple times");
}

#[test]
fn check_takes_no_stack_size() {
    let output = rill(&["check", "--stack-size", "64KiB", "entry.rill"]);
    assert_parse_error(&output, "--stack-size");
}

#[test]
fn an_out_of_limits_stack_size_is_a_coded_error() {
    for command in ["build", "run", "test"] {
        for word in ["0", "65535", "1073741825"] {
            let output = rill(&[command, "--stack-size", word, "entry.rill"]);
            assert_eq!(output.status.code(), Some(2), "{output:?}");
            assert!(output.stdout.is_empty(), "{output:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.starts_with("error[R0601]: "), "{stderr}");
            assert!(
                stderr.contains(word),
                "the size asked for is named: {stderr}"
            );
            assert!(
                stderr.contains("65536") && stderr.contains("1073741824"),
                "both limits are named: {stderr}"
            );
        }
    }
}

#[test]
fn a_stack_size_outside_the_limits_is_reported_before_a_missing_entry() {
    for command in ["build", "run", "test"] {
        let output = rill(&[command, "--stack-size", "65535", "missing.rill"]);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.starts_with("error[R0601]: "), "{stderr}");
        assert!(stderr.contains("65535"), "{stderr}");
    }
}

#[test]
fn the_stack_size_help_names_the_default_and_the_limits() {
    for command in ["build", "run", "test"] {
        let output = rill(&[command, "--help"]);
        assert!(output.status.success(), "{output:?}");
        let help = String::from_utf8_lossy(&output.stdout);
        assert!(help.contains("--stack-size"), "{help}");
        assert!(help.contains("64KiB"), "{help}");
        assert!(help.contains("1GiB"), "{help}");
        assert!(help.contains("8MiB"), "{help}");
    }
}
