#![cfg(feature = "llvm")]

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

#[path = "prototypes/rill_test.rs"]
mod rill_test;
#[path = "prototypes/stack_size.rs"]
mod stack_size;
mod support;

use support::{Installation, TARGET};

const PREFIX_VARIABLE: &str = "RILL_PROTOTYPES_PREFIX";
const HELLO: &str = include_str!("../../../tests/prototypes/hello-world.rill");
const HELLO_OUTPUT: &[u8] = b"hello world\n";
const APPEND: &str = include_str!("../../../tests/prototypes/string-append.rill");
const APPEND_OUTPUT: &[u8] = b"Hello Ada\n";
const APPEND_GROWTH: &str = include_str!("../../../tests/prototypes/string-append-growth.rill");
const APPEND_GROWTH_OUTPUT: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789!\n";
const ACCEPTANCE: &str = include_str!("../../../prototypes/00-hello.rill");
const ACCEPTANCE_01_BASICS: &str = include_str!("../../../prototypes/01-basics.rill");
const ACCEPTANCE_EMPTY: &str = include_str!("../../../prototypes/21-diagnostics/empty.rill");
const ACCEPTANCE_WARNING: &str = include_str!("../../../prototypes/21-diagnostics/warning.rill");
const STATUS: &str = include_str!("../../compiler-tests/tests/m5/prototype-status.tsv");
const TEMPLATE_VIEW: &str = "function ready(text: &string): void {}\nready(&`x`);\n";
const GROUPED_TEMPLATE_VIEWS: [&str; 3] = [
    "function ready(text: &string): void {}\nready(&(`x`));\n",
    "function ready(text: &string): void {}\nready((&`x`));\n",
    "function ready(text: &string): void {}\nlet view = &((`x`));\nready(view);\n",
];
const LITERAL_VIEW: &str = "function ready(text: &string): void {}\nready(&\"x\");\n";
const GROUPED_VIEW: &str = "function ready(text: &string): void {}\nready(&(\"x\"));\n";
const PANIC: &str = "import std::panic;\npanic(\"x\");\n";

struct Workspace {
    rill: PathBuf,
    work: PathBuf,
    temporary: PathBuf,
    _installation: Option<Installation>,
}

impl Workspace {
    fn new(test: &str) -> Self {
        let (rill, work, installation) = match std::env::var_os(PREFIX_VARIABLE) {
            Some(prefix) => {
                let rill = Path::new(&prefix).join("bin/rill");
                assert!(
                    rill.is_file(),
                    "{PREFIX_VARIABLE} names no staged installation: run mise run build:prototypes"
                );
                let work = std::env::temp_dir()
                    .join(format!("rill-prototypes-{test}-{}", std::process::id()));
                let _ = fs::remove_dir_all(&work);
                (rill, work, None)
            }
            None => {
                let installation = Installation::stage(&format!("prototypes-{test}"));
                support::install_runtime_archive(&installation.root);
                let rill = installation.root.join("bin/rill");
                let work = installation.root.join("work");
                (rill, work, Some(installation))
            }
        };
        let temporary = work.join("tmp");
        fs::create_dir_all(work.join("app")).unwrap();
        fs::create_dir_all(&temporary).unwrap();
        Self {
            rill,
            work,
            temporary,
            _installation: installation,
        }
    }

    fn entry(&self, name: &str, source: &str) -> String {
        let relative = format!("app/{name}");
        fs::write(self.work.join(&relative), source).unwrap();
        relative
    }

    fn identity(&self, entry: &str) -> String {
        fs::canonicalize(self.work.join(entry))
            .unwrap()
            .display()
            .to_string()
    }

    fn assert_unsupported_shape(
        &self,
        output: &Output,
        identity: &str,
        place: (usize, usize),
        text: (&str, &str),
    ) {
        let prefix = self.rill.parent().and_then(Path::parent).unwrap();
        support::assert_unsupported_shape(output, prefix, identity, place, text);
    }

    fn rill(&self, args: &[&str]) -> Output {
        self.command(&self.rill, args, None)
    }

    fn command(&self, program: &Path, args: &[&str], path: Option<&str>) -> Output {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(&self.work)
            .env("TMPDIR", &self.temporary);
        if let Some(path) = path {
            command.env("PATH", path);
        }
        let label = format!(
            "{} {}",
            program
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("program"),
            args.join(" ")
        );
        rill_test_support::run_staged_in_own_group(
            &mut command,
            &label,
            rill_test_support::PROGRAM_TIME_LIMIT,
        )
        .expect("run a staged executable")
    }

    fn command_with_standard_output(&self, program: &Path, args: &[&str], pipe: bool) -> Output {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(&self.work)
            .env("TMPDIR", &self.temporary);
        // SAFETY: the closure calls only `pipe`, `close` and `dup2`, which are async-signal-safe
        // and touch no memory of the parent.
        unsafe {
            command.pre_exec(move || {
                if pipe {
                    let mut ends = [0; 2];
                    if libc::pipe(ends.as_mut_ptr()) != 0 || libc::dup2(ends[1], 1) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    libc::close(ends[0]);
                    libc::close(ends[1]);
                } else {
                    libc::close(1);
                }
                Ok(())
            });
        }
        rill_test_support::run_staged(&mut command).expect("run a staged executable")
    }

    fn rill_with_standard_output_null(&self, args: &[&str]) -> Output {
        self.rill_with_stream_null(1, args)
    }

    fn rill_with_stream_null(&self, descriptor: i32, args: &[&str]) -> Output {
        let mut command = Command::new(&self.rill);
        command
            .args(args)
            .current_dir(&self.work)
            .env("TMPDIR", &self.temporary);
        // SAFETY: the closure calls only `open`, `dup2` and `close`, which are
        // async-signal-safe and touch no memory of the parent.
        unsafe {
            command.pre_exec(move || {
                let null = libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY);
                if null < 0 || libc::dup2(null, descriptor) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if null != descriptor {
                    libc::close(null);
                }
                Ok(())
            });
        }
        rill_test_support::run_staged(&mut command).expect("run a staged executable")
    }

    fn rill_with_standard_output_file(&self, file: &Path, args: &[&str]) -> Output {
        let mut command = Command::new(&self.rill);
        command
            .args(args)
            .current_dir(&self.work)
            .env("TMPDIR", &self.temporary)
            .stdout(fs::File::create(file).expect("create the standard output file"));
        rill_test_support::run_staged(&mut command).expect("run a staged executable")
    }

    fn command_with_closed(&self, program: &Path, args: &[&str], closed: &[i32]) -> Output {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(&self.work)
            .env("TMPDIR", &self.temporary);
        let closed = closed.to_vec();
        // SAFETY: the closure calls only `close`, which is async-signal-safe and touches no
        // memory of the parent.
        unsafe {
            command.pre_exec(move || {
                for descriptor in &closed {
                    libc::close(*descriptor);
                }
                Ok(())
            });
        }
        rill_test_support::run_staged(&mut command).expect("run a staged executable")
    }

    fn names(&self, directory: &str) -> BTreeSet<String> {
        fs::read_dir(self.work.join(directory))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    fn files(&self) -> BTreeSet<String> {
        self.names(".")
    }

    fn assert_no_scratch(&self) {
        assert!(self.names("tmp").is_empty(), "{:?}", self.names("tmp"));
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        if self._installation.is_none() {
            let _ = fs::remove_dir_all(&self.work);
        }
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_hello(output: &Output) {
    assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
    assert_eq!(output.stdout, HELLO_OUTPUT);
    assert!(output.stderr.is_empty(), "{}", stderr(output));
}

fn assert_checked_hello(output: &Output) {
    assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
    assert_eq!(output.stdout, HELLO_OUTPUT);
    assert_eq!(stderr(output), "live allocations: 0\n");
}

fn assert_appended(output: &Output, expected: &[u8], checked: bool) {
    assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
    assert_eq!(output.stdout, expected);
    let report = if checked { "live allocations: 0\n" } else { "" };
    assert_eq!(stderr(output), report);
}

const PASSING: [(&str, &str, &str, &[u8]); 7] = [
    (
        "prototypes/00-hello.rill",
        "00-hello.rill",
        ACCEPTANCE,
        b"Hello world\n",
    ),
    (
        "prototypes/01-basics.rill",
        "01-basics.rill",
        ACCEPTANCE_01_BASICS,
        b"hello world\n",
    ),
    (
        "prototypes/21-diagnostics/empty.rill",
        "empty.rill",
        ACCEPTANCE_EMPTY,
        b"",
    ),
    (
        "prototypes/21-diagnostics/warning.rill",
        "warning.rill",
        ACCEPTANCE_WARNING,
        b"",
    ),
    ("hello-world", "hello-world.rill", HELLO, HELLO_OUTPUT),
    ("string-append", "string-append.rill", APPEND, APPEND_OUTPUT),
    (
        "string-append-growth",
        "string-append-growth.rill",
        APPEND_GROWTH,
        APPEND_GROWTH_OUTPUT,
    ),
];

fn runs_ok(table: &str) -> BTreeSet<(String, String)> {
    let mut rows = table.lines().filter(|line| !line.starts_with('#'));
    let header: Vec<&str> = rows.next().expect("a header row").split('\t').collect();
    let column = |name: &str| {
        header
            .iter()
            .position(|candidate| *candidate == name)
            .unwrap_or_else(|| panic!("a {name} column"))
    };
    let (mode, runs) = (column("mode"), column("runs"));
    rows.map(|row| row.split('\t').collect::<Vec<_>>())
        .filter(|fields| fields[runs] == "ok")
        .map(|fields| (fields[0].to_owned(), fields[mode].to_owned()))
        .collect()
}

fn programs(table: &str) -> BTreeSet<String> {
    table
        .lines()
        .filter(|line| !line.starts_with('#') && !line.starts_with("program\t"))
        .map(|row| row.split('\t').next().unwrap().to_owned())
        .collect()
}

fn runs_mismatch(passed: &BTreeSet<(String, String)>, table: &str) -> Vec<String> {
    let marked = runs_ok(table);
    passed
        .difference(&marked)
        .map(|(program, mode)| format!("{program} {mode} passes but its row does not read ok"))
        .chain(marked.difference(passed).map(|(program, mode)| {
            format!("{program} {mode} reads ok but the acceptance test does not pass it")
        }))
        .collect()
}

#[test]
fn the_programs_it_passes_are_the_programs_the_status_table_marks_ok() {
    let workspace = Workspace::new("status");
    let mut passed = BTreeSet::new();
    for (name, file, source, stdout) in PASSING {
        let entry = workspace.entry(file, source);
        let output = workspace.rill(&["run", &entry]);
        if output.status.code() == Some(0) && output.stdout == stdout && output.stderr.is_empty() {
            passed.insert((name.to_owned(), "run".to_owned()));
        }
    }
    for program in programs(STATUS) {
        let source = match program.strip_prefix("prototypes/") {
            Some(_) => Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(&program),
            None => Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/prototypes")
                .join(format!("{program}.rill")),
        };
        let output = workspace.rill(&["test", source.to_str().unwrap()]);
        if output.status.code() == Some(0) && output.stdout.is_empty() {
            passed.insert((program, "test".to_owned()));
        }
    }
    assert_eq!(runs_mismatch(&passed, STATUS), Vec::<String>::new());
    workspace.assert_no_scratch();
}

const FIXTURE: &str = "# header\nprogram\tmode\truns\tslice\nalpha\trun\tok\t1\nalpha\ttest\t-\t1\nbeta\trun\t-\t2\nbeta\ttest\t-\t2\n";

fn pairs<const N: usize>(rows: [(&str, &str); N]) -> BTreeSet<(String, String)> {
    rows.map(|(program, mode)| (program.to_owned(), mode.to_owned()))
        .into()
}

#[test]
fn a_status_row_reading_ok_that_the_acceptance_test_does_not_pass_fails_it() {
    assert_eq!(
        runs_mismatch(&BTreeSet::new(), FIXTURE),
        ["alpha run reads ok but the acceptance test does not pass it"]
    );
}

#[test]
fn a_program_the_acceptance_test_passes_that_reads_dash_fails_it() {
    let passed = pairs([("alpha", "run"), ("beta", "run")]);
    assert_eq!(
        runs_mismatch(&passed, FIXTURE),
        ["beta run passes but its row does not read ok"]
    );
}

#[test]
fn a_mode_the_acceptance_test_does_not_pass_reads_dash_even_when_the_other_mode_passes() {
    let passed = pairs([("alpha", "run"), ("alpha", "test")]);
    assert_eq!(
        runs_mismatch(&passed, FIXTURE),
        ["alpha test passes but its row does not read ok"]
    );
}

#[test]
fn the_passing_set_equal_to_the_ok_rows_is_no_mismatch() {
    assert!(runs_mismatch(&pairs([("alpha", "run")]), FIXTURE).is_empty());
}

#[test]
fn run_appends_to_an_owned_string() {
    let workspace = Workspace::new("append-run");
    let entry = workspace.entry("string-append.rill", APPEND);
    assert_appended(&workspace.rill(&["run", &entry]), APPEND_OUTPUT, false);
    assert_appended(
        &workspace.rill(&["run", "--check-allocations", &entry]),
        APPEND_OUTPUT,
        true,
    );
    workspace.assert_no_scratch();
}

#[test]
fn run_appends_past_the_first_capacity_with_no_live_allocation_left() {
    let workspace = Workspace::new("append-growth");
    let entry = workspace.entry("string-append-growth.rill", APPEND_GROWTH);
    assert_appended(
        &workspace.rill(&["run", &entry]),
        APPEND_GROWTH_OUTPUT,
        false,
    );
    assert_appended(
        &workspace.rill(&["run", "--check-allocations", &entry]),
        APPEND_GROWTH_OUTPUT,
        true,
    );
    workspace.assert_no_scratch();
}

#[test]
fn run_with_check_allocations_reports_zero_live_allocations() {
    let workspace = Workspace::new("check-run");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let before = workspace.files();
    assert_checked_hello(&workspace.rill(&[
        "run",
        "--check-allocations",
        &entry,
        "--",
        "an",
        "argument",
    ]));
    assert_eq!(workspace.files(), before);
    workspace.assert_no_scratch();
}

#[test]
fn build_with_check_allocations_makes_a_program_that_reports_zero() {
    let workspace = Workspace::new("check-build");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let output = workspace.rill(&["build", "--check-allocations", &entry, "-o", "app/checked"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        output.stdout.is_empty() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert_checked_hello(&workspace.command(&workspace.work.join("app/checked"), &[], None));
    let plain = workspace.rill(&["build", &entry, "-o", "app/plain"]);
    assert_eq!(plain.status.code(), Some(0), "{}", stderr(&plain));
    assert_hello(&workspace.command(&workspace.work.join("app/plain"), &[], None));
}

#[test]
fn build_takes_check_allocations_before_or_after_the_entry_and_around_o() {
    let workspace = Workspace::new("check-build-positions");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let invocations: [Vec<&str>; 4] = [
        vec!["build", "--check-allocations", &entry, "-o", "app/checked"],
        vec!["build", &entry, "--check-allocations", "-o", "app/checked"],
        vec!["build", &entry, "-o", "app/checked", "--check-allocations"],
        vec!["build", &entry, "-o", "app/checked"],
    ];
    for (index, args) in invocations.iter().enumerate() {
        let output = workspace.rill(args);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{args:?}: {}",
            stderr(&output)
        );
        let program = workspace.command(&workspace.work.join("app/checked"), &[], None);
        if index < 3 {
            assert_checked_hello(&program);
        } else {
            assert_hello(&program);
        }
    }
}

#[test]
fn the_installation_holds_the_test_runtime_archive_beside_the_product_archive() {
    let workspace = Workspace::new("test-archive");
    let directory = workspace
        .rill
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("lib/rill/runtime")
        .join(TARGET);
    for name in [
        "librill_runtime.a",
        "librill_runtime_test.a",
        "librill_runtime_test_checking.a",
    ] {
        assert!(directory.join(name).is_file(), "no {name} in {directory:?}");
    }
}

#[test]
fn a_missing_runtime_archive_names_the_archive_the_build_needs() {
    let installation = Installation::stage("prototypes-no-archive");
    let source = installation.root.join("app/hello-world.rill");
    fs::write(&source, HELLO).unwrap();
    for (flags, archive) in [
        (&[][..], "librill_runtime.a"),
        (&["--check-allocations"][..], "librill_runtime_checking.a"),
    ] {
        let mut command = Command::new(installation.root.join("bin/rill"));
        command
            .arg("build")
            .args(flags)
            .arg(&source)
            .current_dir(&installation.root);
        let output = rill_test_support::run_staged(&mut command).unwrap();
        assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
        assert!(
            stderr(&output).contains(&format!("lib/rill/runtime/{TARGET}/{archive}")),
            "{}",
            stderr(&output)
        );
    }
    let mut command = Command::new(installation.root.join("bin/rill"));
    command
        .arg("test")
        .arg("--check-allocations")
        .arg(&source)
        .current_dir(&installation.root);
    let output = rill_test_support::run_staged(&mut command).unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(
        stderr(&output).contains(&format!(
            "lib/rill/runtime/{TARGET}/librill_runtime_test_checking.a"
        )),
        "{}",
        stderr(&output)
    );
}

#[test]
fn check_allocations_is_in_no_help_text() {
    let workspace = Workspace::new("check-help");
    for args in [
        &["--help"][..],
        &["build", "--help"],
        &["run", "--help"],
        &["test", "--help"],
    ] {
        let output = workspace.rill(args);
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            stderr(&output)
        );
        assert!(!text.contains("check-allocations"), "{args:?}: {text}");
    }
}

const UNSUPPORTED: &str = "function ready(flag: bool): bool { return flag; }\nfunction mask(a: i32, b: i32): i32 { return a & b; }\nlet ok = ready(true);\nlet n = mask(3i32, 1i32);\n";

#[test]
fn run_prints_hello_world_and_leaves_nothing_behind() {
    let workspace = Workspace::new("run");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let before = workspace.files();
    let output = workspace.rill(&["run", &entry, "--", "an", "--argument"]);
    assert_hello(&output);
    assert_eq!(workspace.files(), before);
    workspace.assert_no_scratch();
}

const ECHO_PROGRAM: &str = r#"#include <stdio.h>
int main(int argc, char **argv) {
    for (int i = 0; i < argc; i++) {
        for (const char *p = argv[i]; *p; p++) printf("%02x", (unsigned char)*p);
        printf("\n");
    }
    return 0;
}
"#;

const ECHO_CC: &str = "#!/bin/sh\nexec /usr/bin/cc -o \"$2\" \"$(dirname \"$0\")/echo.c\"\n";

#[test]
fn run_passes_the_entry_as_argument_zero_and_the_rest_untouched_and_in_order() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    let workspace = Workspace::new("arguments");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let bin = workspace.work.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let cc = bin.join("cc");
    fs::write(bin.join("echo.c"), ECHO_PROGRAM).unwrap();
    fs::write(&cc, ECHO_CC).unwrap();
    fs::set_permissions(&cc, fs::Permissions::from_mode(0o755)).unwrap();
    let before = workspace.files();
    let arguments: [&[u8]; 5] = [
        b"first",
        b"\xff\xfe-not-utf-8",
        b"",
        b"--check-allocations",
        b"last",
    ];
    let mut command = Command::new(&workspace.rill);
    command
        .arg("run")
        .arg(&entry)
        .arg("--")
        .args(
            arguments
                .iter()
                .map(|bytes| std::ffi::OsStr::from_bytes(bytes)),
        )
        .current_dir(&workspace.work)
        .env("TMPDIR", &workspace.temporary)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
    let output = rill_test_support::run_staged(&mut command).expect("run a staged executable");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let hex = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let mut expected = format!("{}\n", hex(entry.as_bytes()));
    for bytes in arguments {
        expected += &format!("{}\n", hex(bytes));
    }
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
    workspace.assert_no_scratch();
    fs::remove_dir_all(&bin).unwrap();
    assert_eq!(
        workspace.files(),
        before
            .difference(&BTreeSet::from(["bin".to_owned()]))
            .cloned()
            .collect()
    );
}

#[test]
fn run_passes_every_argument_after_the_first_separator_unchanged() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    let workspace = Workspace::new("arguments-separator");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let bin = workspace.work.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let cc = bin.join("cc");
    fs::write(bin.join("echo.c"), ECHO_PROGRAM).unwrap();
    fs::write(&cc, ECHO_CC).unwrap();
    fs::set_permissions(&cc, fs::Permissions::from_mode(0o755)).unwrap();
    let arguments: [&[u8]; 4] = [b"a", b"--", b"-x", b"\xff-last"];
    let mut command = Command::new(&workspace.rill);
    command
        .arg("run")
        .arg(&entry)
        .arg("--")
        .args(
            arguments
                .iter()
                .map(|bytes| std::ffi::OsStr::from_bytes(bytes)),
        )
        .current_dir(&workspace.work)
        .env("TMPDIR", &workspace.temporary)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
    let output = rill_test_support::run_staged(&mut command).expect("run a staged executable");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let hex = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let mut expected = format!("{}\n", hex(entry.as_bytes()));
    for bytes in arguments {
        expected += &format!("{}\n", hex(bytes));
    }
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
    workspace.assert_no_scratch();
    fs::remove_dir_all(&bin).unwrap();
}

#[test]
fn build_writes_the_entry_stem_and_the_program_prints_hello_world() {
    let workspace = Workspace::new("build");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let output = workspace.rill(&["build", &entry]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        output.stdout.is_empty() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert_eq!(
        workspace.files(),
        BTreeSet::from(["app".into(), "hello-world".into(), "tmp".into()])
    );
    workspace.assert_no_scratch();
    assert_hello(&workspace.command(&workspace.work.join("hello-world"), &[], None));
}

#[test]
fn build_o_writes_the_chosen_path_and_nowhere_else() {
    let workspace = Workspace::new("output");
    let entry = workspace.entry("hello-world.rill", HELLO);
    fs::create_dir(workspace.work.join("out")).unwrap();
    let before = workspace.files();
    let output = workspace.rill(&["build", &entry, "-o", "out/greeting"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        output.stdout.is_empty() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert_eq!(workspace.files(), before);
    assert_eq!(workspace.names("out"), BTreeSet::from(["greeting".into()]));
    workspace.assert_no_scratch();
    assert_hello(&workspace.command(&workspace.work.join("out/greeting"), &[], None));
}

#[test]
fn an_unsupported_shape_exits_one_with_r0605_and_no_executable() {
    let workspace = Workspace::new("unsupported");
    let entry = workspace.entry("main.rill", UNSUPPORTED);
    let before = workspace.files();
    let identity = workspace.identity(&entry);
    let mask = UNSUPPORTED.lines().nth(1).unwrap();
    let column = mask.find("a & b").unwrap() + 1;
    for command in ["check", "build", "run"] {
        workspace.assert_unsupported_shape(
            &workspace.rill(&[command, &entry]),
            &identity,
            (2, column),
            (mask, "a & b"),
        );
        assert_eq!(workspace.files(), before);
        workspace.assert_no_scratch();
    }
    workspace.assert_unsupported_shape(
        &workspace.rill(&["build", &entry, "-o", "app/built"]),
        &identity,
        (2, column),
        (mask, "a & b"),
    );
    assert!(!workspace.work.join("app/built").exists());
}

#[test]
fn a_shape_the_backend_does_not_lower_is_r0605_from_check_build_and_run_alike() {
    let workspace = Workspace::new("backend-shape");
    let entry = workspace.entry("main.rill", "let n = 3i32 & 1i32;\n");
    let identity = workspace.identity(&entry);
    let before = workspace.files();
    for command in ["check", "build", "run"] {
        workspace.assert_unsupported_shape(
            &workspace.rill(&[command, &entry]),
            &identity,
            (1, 9),
            ("let n = 3i32 & 1i32;", "3i32 & 1i32"),
        );
        assert_eq!(workspace.files(), before);
        workspace.assert_no_scratch();
    }
    workspace.assert_unsupported_shape(
        &workspace.rill(&["build", &entry, "-o", "app/built"]),
        &identity,
        (1, 9),
        ("let n = 3i32 & 1i32;", "3i32 & 1i32"),
    );
    assert!(!workspace.work.join("app/built").exists());
}

#[test]
fn a_constant_if_condition_runs_from_check_build_and_run_alike() {
    let programs = [
        (
            "import std::log;\nif (true) { log(&\"a\"); }\nlog(&\"z\");\n",
            b"a\nz\n",
        ),
        (
            "import std::log;\nif (false) { log(&\"a\"); } else { log(&\"b\"); }\nlog(&\"z\");\n",
            b"b\nz\n",
        ),
        (
            "import std::log;\nif ((true)) { log(&\"a\"); }\nlog(&\"z\");\n",
            b"a\nz\n",
        ),
        (
            "import std::log;\nif (((false))) { log(&\"a\"); } else { log(&\"b\"); }\nlog(&\"z\");\n",
            b"b\nz\n",
        ),
    ];
    for (index, (source, output)) in programs.into_iter().enumerate() {
        let workspace = Workspace::new(&format!("constant-if-{index}"));
        let entry = workspace.entry("main.rill", source);
        let checked = workspace.rill(&["check", &entry]);
        assert!(checked.status.success(), "{}", stderr(&checked));
        let built = workspace.rill(&["build", &entry, "-o", "app/built"]);
        assert!(built.status.success(), "{}", stderr(&built));
        assert!(workspace.work.join("app/built").exists());
        let ran = workspace.rill(&["run", &entry]);
        assert_eq!(ran.status.code(), Some(0), "{}", stderr(&ran));
        assert_eq!(ran.stdout, output);
        assert!(ran.stderr.is_empty(), "{}", stderr(&ran));
        workspace.assert_no_scratch();
    }
}

#[test]
fn a_static_view_of_a_template_is_r0605_from_check_build_and_run_alike() {
    let workspace = Workspace::new("template-view");
    let entry = workspace.entry("main.rill", TEMPLATE_VIEW);
    let identity = workspace.identity(&entry);
    let before = workspace.files();
    let call = TEMPLATE_VIEW.lines().nth(1).unwrap();
    let column = call.find("`x`").unwrap() + 1;
    for command in ["check", "build", "run"] {
        workspace.assert_unsupported_shape(
            &workspace.rill(&[command, &entry]),
            &identity,
            (2, column),
            (call, "`x`"),
        );
        assert_eq!(workspace.files(), before);
        workspace.assert_no_scratch();
    }
    workspace.assert_unsupported_shape(
        &workspace.rill(&["build", &entry, "-o", "app/built"]),
        &identity,
        (2, column),
        (call, "`x`"),
    );
    assert!(!workspace.work.join("app/built").exists());
}

#[test]
fn a_grouped_static_view_of_a_template_is_r0605_from_check_build_and_run_alike() {
    for (index, source) in GROUPED_TEMPLATE_VIEWS.into_iter().enumerate() {
        let workspace = Workspace::new(&format!("grouped-template-view-{index}"));
        let entry = workspace.entry("main.rill", source);
        let identity = workspace.identity(&entry);
        let before = workspace.files();
        let (line, text) = source
            .lines()
            .enumerate()
            .find(|(_, text)| text.contains("`x`"))
            .unwrap();
        let column = text.find("`x`").unwrap() + 1;
        for command in ["check", "build", "run"] {
            workspace.assert_unsupported_shape(
                &workspace.rill(&[command, &entry]),
                &identity,
                (line + 1, column),
                (text, "`x`"),
            );
            assert_eq!(workspace.files(), before, "{source}");
            workspace.assert_no_scratch();
        }
    }
}

#[test]
fn a_static_view_of_a_string_literal_still_builds_and_runs() {
    let workspace = Workspace::new("literal-view");
    let entry = workspace.entry("main.rill", LITERAL_VIEW);
    for command in ["check", "run"] {
        let output = workspace.rill(&[command, &entry]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert!(
            output.stdout.is_empty() && output.stderr.is_empty(),
            "{output:?}"
        );
    }
    let output = workspace.rill(&["build", &entry]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let built = workspace.command(&workspace.work.join("main"), &[], None);
    assert_eq!(built.status.code(), Some(0), "{}", stderr(&built));
    assert!(built.stdout.is_empty(), "{built:?}");
}

#[test]
fn a_grouped_static_view_of_a_string_literal_builds_and_runs_like_check() {
    let workspace = Workspace::new("grouped-view");
    let entry = workspace.entry("main.rill", GROUPED_VIEW);
    for command in ["check", "run"] {
        let output = workspace.rill(&[command, &entry]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert!(
            output.stdout.is_empty() && output.stderr.is_empty(),
            "{output:?}"
        );
    }
    let output = workspace.rill(&["build", &entry]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let built = workspace.command(&workspace.work.join("main"), &[], None);
    assert_eq!(built.status.code(), Some(0), "{}", stderr(&built));
    assert!(built.stdout.is_empty(), "{built:?}");
}

#[test]
fn a_missing_cc_exits_one_naming_cc_and_leaves_no_executable() {
    let workspace = Workspace::new("no-cc");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let before = workspace.files();
    for command in ["build", "run"] {
        let output = workspace.command(&workspace.rill, &[command, &entry], Some(""));
        assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
        assert!(output.stdout.is_empty(), "{output:?}");
        assert_eq!(
            stderr(&output),
            "error[R0602]: cannot run cc: No such file or directory (os error 2)\n"
        );
        assert_eq!(workspace.files(), before);
        workspace.assert_no_scratch();
    }
}

#[test]
fn a_bad_invocation_exits_two_and_builds_nothing() {
    let workspace = Workspace::new("invocation");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let before = workspace.files();
    let absent = workspace.work.join("absent.rill");
    let invocations: [&[&str]; 10] = [
        &["build"],
        &["run"],
        &["build", "--check-allocations"],
        &["run", "--check-allocations", "--bogus"],
        &["build", "--bogus"],
        &["run", "--bogus"],
        &["build", &entry, "--bogus"],
        &["build", &entry, "-o"],
        &["build", &entry, "extra"],
        &["build", absent.to_str().unwrap()],
    ];
    for args in invocations {
        let output = workspace.rill(args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty(), "{output:?}");
        assert_eq!(workspace.files(), before, "{args:?}");
    }
    let absent = workspace.rill(&["run", absent.to_str().unwrap()]);
    assert_eq!(absent.status.code(), Some(2), "{}", stderr(&absent));
}

#[test]
fn build_refuses_to_overwrite_the_entry() {
    let workspace = Workspace::new("overwrite");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let output = workspace.rill(&["build", &entry, "-o", &entry]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert_eq!(
        fs::read_to_string(workspace.work.join(&entry)).unwrap(),
        HELLO
    );
}

fn assert_panicked(output: &Output, stderr_text: &str) {
    assert_eq!(output.status.code(), Some(101), "{}", stderr(output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(stderr(output), stderr_text);
}

#[test]
fn run_a_panic_writes_the_message_to_stderr_and_exits_101() {
    let workspace = Workspace::new("panic-run");
    let entry = workspace.entry("panic.rill", PANIC);
    let before = workspace.files();
    assert_panicked(&workspace.rill(&["run", &entry]), "panic: x\n");
    assert_eq!(workspace.files(), before);
    workspace.assert_no_scratch();
}

#[test]
fn run_a_panic_with_check_allocations_reports_live_allocations_after_the_message() {
    let workspace = Workspace::new("panic-check");
    let entry = workspace.entry("panic.rill", PANIC);
    let output = workspace.rill(&["run", "--check-allocations", &entry]);
    assert_eq!(output.status.code(), Some(101), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    let report = stderr(&output);
    let count = report
        .strip_prefix("panic: x\nlive allocations: ")
        .and_then(|rest| rest.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("{report:?}"));
    count.parse::<u64>().unwrap();
    workspace.assert_no_scratch();
}

#[test]
fn a_built_panic_exits_101_when_run_directly() {
    let workspace = Workspace::new("panic-build");
    let entry = workspace.entry("panic.rill", PANIC);
    let built = workspace.rill(&["build", &entry, "-o", "app/panics"]);
    assert_eq!(built.status.code(), Some(0), "{}", stderr(&built));
    assert_panicked(
        &workspace.command(&workspace.work.join("app/panics"), &[], None),
        "panic: x\n",
    );
}

fn scripted_cc(workspace: &Workspace, script: &str) -> String {
    let directory = workspace.work.join("fake-bin");
    fs::create_dir_all(&directory).unwrap();
    let cc = directory.join("cc");
    fs::write(&cc, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&cc, fs::Permissions::from_mode(0o755)).unwrap();
    directory.into_os_string().into_string().unwrap()
}

#[test]
fn a_cc_that_fails_to_link_exits_one_as_an_io_failure_with_its_output_and_leaves_no_executable() {
    let workspace = Workspace::new("cc-fails");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let before = workspace.files();
    let path = scripted_cc(&workspace, "echo 'link error' >&2\nexit 1");
    for command in ["build", "run"] {
        let output = workspace.command(&workspace.rill, &[command, &entry], Some(&path));
        assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
        assert!(output.stdout.is_empty(), "{output:?}");
        assert_eq!(
            stderr(&output),
            "error[R0604]: cc failed to link the program (exit status: 1)\nlink error\n"
        );
        workspace.assert_no_scratch();
    }
    fs::remove_dir_all(workspace.work.join("fake-bin")).unwrap();
    assert_eq!(workspace.files(), before);
}

#[test]
fn a_built_program_that_cannot_be_started_exits_one_as_an_io_failure() {
    let workspace = Workspace::new("not-executable");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let path = scripted_cc(&workspace, ": > \"$2\"");
    let output = workspace.command(&workspace.rill, &["run", &entry], Some(&path));
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        stderr(&output),
        "error[R0604]: cannot run the built program: Permission denied (os error 13)\n"
    );
    workspace.assert_no_scratch();
}

fn signal_cc(workspace: &Workspace, signal: &str) -> String {
    let directory = workspace.work.join("fake-bin");
    fs::create_dir_all(&directory).unwrap();
    let cc = directory.join("cc");
    fs::write(
        &cc,
        format!(
            "#!/bin/sh\nprintf '#!/bin/sh\\nkill -{signal} $$\\n' > \"$2\"\n/bin/chmod +x \"$2\"\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&cc, fs::Permissions::from_mode(0o755)).unwrap();
    directory.into_os_string().into_string().unwrap()
}

#[test]
fn run_returns_128_plus_the_signal_and_prints_nothing_when_the_program_dies_by_one() {
    let workspace = Workspace::new("signal");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let before = workspace.files();
    for (signal, number) in [("KILL", 9), ("TERM", 15), ("ABRT", 6)] {
        let path = signal_cc(&workspace, signal);
        let output = workspace.command(&workspace.rill, &["run", &entry], Some(&path));
        assert_eq!(
            output.status.code(),
            Some(128 + number),
            "{signal}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty(), "{signal}: {output:?}");
        assert!(output.stderr.is_empty(), "{signal}: {output:?}");
        workspace.assert_no_scratch();
    }
    fs::remove_dir_all(workspace.work.join("fake-bin")).unwrap();
    assert_eq!(workspace.files(), before);
}

fn sleeping_cc(workspace: &Workspace) -> String {
    let directory = workspace.work.join("fake-bin");
    fs::create_dir_all(&directory).unwrap();
    let started = workspace.work.join("started");
    let cc = directory.join("cc");
    fs::write(
        &cc,
        format!(
            "#!/bin/sh\nprintf '#!/bin/sh\\n: > {}\\nexec /bin/sleep 30\\n' > \"$2\"\n/bin/chmod +x \"$2\"\n",
            started.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&cc, fs::Permissions::from_mode(0o755)).unwrap();
    directory.into_os_string().into_string().unwrap()
}

#[test]
fn an_interrupted_run_stops_the_program_removes_its_directory_and_exits_130() {
    let workspace = Workspace::new("interrupt");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let before = workspace.files();
    let path = sleeping_cc(&workspace);
    let started = workspace.work.join("started");
    let mut command = Command::new(&workspace.rill);
    command
        .args(["run", &entry])
        .current_dir(&workspace.work)
        .env("TMPDIR", &workspace.temporary)
        .env("PATH", &path);
    let child = rill_test_support::spawn_staged(&mut command).expect("start rill run");
    let deadline = Instant::now() + Duration::from_secs(120);
    while !started.exists() {
        assert!(Instant::now() < deadline, "the program never started");
        std::thread::park_timeout(Duration::from_millis(10));
    }
    assert!(
        !workspace.names("tmp").is_empty(),
        "the program runs from a scratch directory"
    );
    let interrupted = Instant::now();
    // SAFETY: `kill` takes a process id and a signal number and touches no memory.
    let sent = unsafe { libc::kill(i32::try_from(child.id()).unwrap(), libc::SIGINT) };
    assert_eq!(sent, 0);
    let output = child.wait_with_output().unwrap();
    assert!(
        interrupted.elapsed() < Duration::from_secs(20),
        "the waiting program was not stopped"
    );
    assert_eq!(output.status.code(), Some(130), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    workspace.assert_no_scratch();
    fs::remove_file(&started).unwrap();
    fs::remove_dir_all(workspace.work.join("fake-bin")).unwrap();
    assert_eq!(workspace.files(), before);
}

fn wait_for_recorded_pid(path: &Path, deadline: Instant, what: &str) -> i32 {
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && let Some(pid) = text.strip_suffix('\n').and_then(|text| text.parse().ok())
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "the {what} never started");
        std::thread::park_timeout(Duration::from_millis(10));
    }
}

fn wait_until_gone(pid: i32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        // SAFETY: signal 0 only checks that the process id exists.
        let alive = unsafe { libc::kill(pid, 0) } == 0;
        if !alive {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::park_timeout(Duration::from_millis(10));
    }
}

fn signalling_program_cc(workspace: &Workspace, signal: &str) -> String {
    let directory = workspace.work.join("fake-bin");
    fs::create_dir_all(&directory).unwrap();
    let started = workspace.work.join("started");
    let cc = directory.join("cc");
    fs::write(
        &cc,
        format!(
            "#!/bin/sh\nprintf '#!/bin/sh\\necho $$ > {}\\nkill -{signal} $PPID\\nexec /bin/sleep 30\\n' > \"$2\"\n/bin/chmod +x \"$2\"\n",
            started.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&cc, fs::Permissions::from_mode(0o755)).unwrap();
    directory.into_os_string().into_string().unwrap()
}

#[test]
fn a_run_whose_program_interrupts_it_stops_the_program_and_exits_130() {
    let workspace = Workspace::new("interrupt-self-signalling");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let before = workspace.files();
    let path = signalling_program_cc(&workspace, "INT");
    let started = workspace.work.join("started");
    let mut command = Command::new(&workspace.rill);
    command
        .args(["run", &entry])
        .current_dir(&workspace.work)
        .env("TMPDIR", &workspace.temporary)
        .env("PATH", &path);
    let child = rill_test_support::spawn_staged(&mut command).expect("start rill run");
    let deadline = Instant::now() + Duration::from_secs(120);
    let program = wait_for_recorded_pid(&started, deadline, "program");
    let interrupted = Instant::now();
    let output = child.wait_with_output().unwrap();
    assert!(
        interrupted.elapsed() < Duration::from_secs(20),
        "the waiting program was not stopped"
    );
    assert_eq!(output.status.code(), Some(130), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(
        wait_until_gone(program),
        "the program survived the interrupted run as pid {program}"
    );
    workspace.assert_no_scratch();
    fs::remove_file(&started).unwrap();
    fs::remove_dir_all(workspace.work.join("fake-bin")).unwrap();
    assert_eq!(workspace.files(), before);
}

#[test]
fn a_run_whose_link_is_interrupted_stops_cc_and_exits_130() {
    let workspace = Workspace::new("interrupt-self-signalling-link");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let before = workspace.files();
    let directory = workspace.work.join("fake-bin");
    fs::create_dir_all(&directory).unwrap();
    let started = workspace.work.join("cc-started");
    let cc = directory.join("cc");
    fs::write(
        &cc,
        format!(
            "#!/bin/sh\necho $$ > {}\nkill -INT $PPID\nexec /bin/sleep 30\n",
            started.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&cc, fs::Permissions::from_mode(0o755)).unwrap();
    let path = directory.into_os_string().into_string().unwrap();
    let mut command = Command::new(&workspace.rill);
    command
        .args(["run", &entry])
        .current_dir(&workspace.work)
        .env("TMPDIR", &workspace.temporary)
        .env("PATH", &path);
    let child = rill_test_support::spawn_staged(&mut command).expect("start rill run");
    let deadline = Instant::now() + Duration::from_secs(120);
    let linker = wait_for_recorded_pid(&started, deadline, "linker");
    let interrupted = Instant::now();
    let output = child.wait_with_output().unwrap();
    assert!(
        interrupted.elapsed() < Duration::from_secs(20),
        "the waiting linker was not stopped"
    );
    assert_eq!(output.status.code(), Some(130), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(
        wait_until_gone(linker),
        "cc survived the interrupted run as pid {linker}"
    );
    workspace.assert_no_scratch();
    fs::remove_file(&started).unwrap();
    fs::remove_dir_all(workspace.work.join("fake-bin")).unwrap();
    assert_eq!(workspace.files(), before);
}

fn recording_sleeping_cc(workspace: &Workspace) -> String {
    let directory = workspace.work.join("fake-bin");
    fs::create_dir_all(&directory).unwrap();
    let started = workspace.work.join("started");
    let cc = directory.join("cc");
    fs::write(
        &cc,
        format!(
            "#!/bin/sh\nprintf '#!/bin/sh\\necho $$ > {}\\nexec /bin/sleep 30 >/dev/null 2>&1\\n' > \"$2\"\n/bin/chmod +x \"$2\"\n",
            started.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&cc, fs::Permissions::from_mode(0o755)).unwrap();
    directory.into_os_string().into_string().unwrap()
}

fn run_signalled_with_both_together(name: &str, order: &str, first: i32, second: i32) {
    let workspace = Workspace::new(name);
    let entry = workspace.entry("hello-world.rill", HELLO);
    let before = workspace.files();
    let path = recording_sleeping_cc(&workspace);
    let started = workspace.work.join("started");
    let mut command = Command::new(&workspace.rill);
    command
        .args(["run", &entry])
        .current_dir(&workspace.work)
        .env("TMPDIR", &workspace.temporary)
        .env("PATH", &path);
    let child = rill_test_support::spawn_staged(&mut command).expect("start rill run");
    let deadline = Instant::now() + Duration::from_secs(120);
    let program = wait_for_recorded_pid(&started, deadline, "program");
    // SAFETY: `kill` takes a process id and a signal number and touches no memory.
    let sent = unsafe { libc::kill(i32::try_from(child.id()).unwrap(), first) };
    assert_eq!(sent, 0);
    // SAFETY: `kill` takes a process id and a signal number and touches no memory.
    let sent = unsafe { libc::kill(i32::try_from(child.id()).unwrap(), second) };
    assert_eq!(sent, 0);
    let interrupted = Instant::now();
    let output = child.wait_with_output().unwrap();
    assert!(
        interrupted.elapsed() < Duration::from_secs(20),
        "{order}: the waiting program was not stopped"
    );
    let code = output.status.code();
    assert!(
        code == Some(130) || code == Some(143),
        "{order}: expected exit 130 or 143, got {output:?}"
    );
    assert!(output.stdout.is_empty(), "{order}: {output:?}");
    assert!(
        wait_until_gone(program),
        "{order}: the program survived the interrupted run as pid {program}"
    );
    workspace.assert_no_scratch();
    fs::remove_file(&started).unwrap();
    fs::remove_dir_all(workspace.work.join("fake-bin")).unwrap();
    assert_eq!(workspace.files(), before);
}

#[test]
fn an_interrupt_and_a_termination_together_stop_the_program_and_exit_130_or_143() {
    run_signalled_with_both_together(
        "interrupt-together-int-term",
        "interrupt then termination",
        libc::SIGINT,
        libc::SIGTERM,
    );
}

#[test]
fn a_termination_and_an_interrupt_together_stop_the_program_and_exit_130_or_143() {
    run_signalled_with_both_together(
        "interrupt-together-term-int",
        "termination then interrupt",
        libc::SIGTERM,
        libc::SIGINT,
    );
}

fn dynamic_libraries(program: &Path) -> BTreeSet<String> {
    if cfg!(target_os = "macos") {
        let output = Command::new("otool")
            .arg("-L")
            .arg(program)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .skip(1)
            .map(|line| line.split_whitespace().next().unwrap().to_owned())
            .collect()
    } else {
        let output = Command::new("readelf")
            .arg("-d")
            .arg(program)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .filter(|line| line.contains("(NEEDED)"))
            .map(|line| {
                let start = line.find('[').unwrap() + 1;
                line[start..line.rfind(']').unwrap()].to_owned()
            })
            .collect()
    }
}

#[test]
fn a_built_program_links_exactly_these_dynamic_libraries() {
    let workspace = Workspace::new("dynamic");
    let entry = workspace.entry("hello-world.rill", HELLO);
    let output = workspace.rill(&["build", &entry, "-o", "app/linked"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let expected: &[&str] = if cfg!(target_os = "macos") {
        &["/usr/lib/libSystem.B.dylib", "/usr/lib/libiconv.2.dylib"]
    } else if cfg!(target_arch = "x86_64") {
        &["ld-linux-x86-64.so.2", "libc.so.6", "libgcc_s.so.1"]
    } else {
        &["libc.so.6", "libgcc_s.so.1"]
    };
    assert_eq!(
        dynamic_libraries(&workspace.work.join("app/linked")),
        expected.iter().map(|name| (*name).to_owned()).collect()
    );
}

const NOT_WRITABLE: &str = "panic: standard output is not writable\n";
const NOT_UTF8: &str = "panic: an argument is not valid UTF-8\n";

fn non_utf8_argument() -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(vec![b'f', 0xff])
}

fn run_with(workspace: &Workspace, flags: &[&str], entry: &str, arguments: &[&str]) -> Output {
    let mut args = vec!["run"];
    args.extend(flags);
    args.push(entry);
    if !arguments.is_empty() {
        args.push("--");
    }
    args.extend(arguments);
    workspace.rill(&args)
}

fn live_allocations(output: &Output) -> i64 {
    let report = stderr(output);
    let count = report
        .lines()
        .last()
        .and_then(|line| line.strip_prefix("live allocations: "))
        .unwrap_or_else(|| panic!("{report:?}"));
    count.parse().unwrap()
}

#[test]
fn run_greets_the_name_it_is_given() {
    let workspace = Workspace::new("hello-name");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let before = workspace.files();
    let output = run_with(&workspace, &[], &entry, &["Ada"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, b"Hello Ada\n");
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
    assert_eq!(workspace.files(), before);
    workspace.assert_no_scratch();
}

#[test]
fn a_built_acceptance_program_greets_the_name_it_is_given() {
    let workspace = Workspace::new("hello-built-name");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let built = workspace.rill(&["build", &entry]);
    assert_eq!(built.status.code(), Some(0), "{}", stderr(&built));
    let program = workspace.work.join("00-hello");
    let output = workspace.command(&program, &["Ada"], None);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, b"Hello Ada\n");
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
}

#[test]
fn run_greets_the_world_when_no_name_is_given() {
    let workspace = Workspace::new("hello-world-default");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let output = run_with(&workspace, &[], &entry, &[]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, b"Hello world\n");
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
}

#[test]
fn run_with_the_separator_and_no_arguments_runs_the_program() {
    let workspace = Workspace::new("hello-separator-only");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let output = workspace.rill(&["run", &entry, "--"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, b"Hello world\n");
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
    workspace.assert_no_scratch();
}

#[test]
fn arguments_without_the_separator_are_a_parse_error_and_no_program_starts() {
    let workspace = Workspace::new("hello-argument-without-separator");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let before = workspace.files();
    let output = workspace.rill(&["run", &entry, "Ada"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let report = stderr(&output);
    assert!(!report.contains("error["), "{report}");
    assert!(report.contains("<argument>"), "{report}");
    assert_eq!(workspace.files(), before);
    workspace.assert_no_scratch();
}

#[test]
fn a_mistyped_option_after_the_entry_never_reaches_the_program() {
    let workspace = Workspace::new("hello-mistyped-option");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let output = workspace.rill(&["run", &entry, "--nope"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let report = stderr(&output);
    assert!(!report.contains("error["), "{report}");
    assert!(report.contains("--nope"), "{report}");
    workspace.assert_no_scratch();
}

#[test]
fn the_entry_must_come_before_the_separator() {
    let workspace = Workspace::new("hello-entry-after-separator");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let output = workspace.rill(&["run", "--", &entry]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let report = stderr(&output);
    assert!(!report.contains("error["), "{report}");
    assert!(report.contains("<entry>"), "{report}");
    workspace.assert_no_scratch();
}

#[test]
fn a_non_utf8_argument_panics_from_the_guard_with_status_101() {
    let workspace = Workspace::new("hello-non-utf8");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let mut command = Command::new(&workspace.rill);
    command
        .arg("run")
        .arg(&entry)
        .arg("--")
        .arg(non_utf8_argument())
        .current_dir(&workspace.work)
        .env("TMPDIR", &workspace.temporary);
    let output = rill_test_support::run_staged(&mut command).expect("run a staged executable");
    assert_panicked(&output, NOT_UTF8);
    workspace.assert_no_scratch();
}

#[test]
fn build_then_run_the_executable_greets_the_name_it_is_given() {
    let workspace = Workspace::new("hello-build");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let built = workspace.rill(&["build", &entry]);
    assert_eq!(built.status.code(), Some(0), "{}", stderr(&built));
    assert!(
        built.stdout.is_empty() && built.stderr.is_empty(),
        "{built:?}"
    );
    let output = workspace.command(&workspace.work.join("00-hello"), &["Ada"], None);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, b"Hello Ada\n");
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
}

#[test]
fn a_built_acceptance_program_with_standard_output_closed_panics_with_status_101() {
    let workspace = Workspace::new("hello-closed");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let built = workspace.rill(&["build", &entry]);
    assert_eq!(built.status.code(), Some(0), "{}", stderr(&built));
    let program = workspace.work.join("00-hello");
    let output = workspace.command_with_standard_output(&program, &["Ada"], false);
    assert_panicked(&output, NOT_WRITABLE);
}

#[test]
fn a_built_acceptance_program_whose_standard_output_reader_has_exited_panics_with_status_101() {
    let workspace = Workspace::new("hello-built-pipe");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let built = workspace.rill(&["build", &entry]);
    assert_eq!(built.status.code(), Some(0), "{}", stderr(&built));
    let program = workspace.work.join("00-hello");
    let output = workspace.command_with_standard_output(&program, &["Ada"], true);
    assert_panicked(&output, NOT_WRITABLE);
}

#[test]
fn run_with_a_standard_output_whose_reader_has_exited_panics_with_status_101() {
    let workspace = Workspace::new("hello-run-pipe");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let output = workspace.command_with_standard_output(
        &workspace.rill,
        &["run", &entry, "--", "Ada"],
        true,
    );
    assert_panicked(&output, NOT_WRITABLE);
    workspace.assert_no_scratch();
}

#[test]
fn run_with_standard_output_closed_panics_with_status_101() {
    let workspace = Workspace::new("hello-run-closed");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let output =
        workspace.command_with_closed(&workspace.rill, &["run", &entry, "--", "Ada"], &[1]);
    assert_panicked(&output, NOT_WRITABLE);
    workspace.assert_no_scratch();
}

#[test]
fn rills_own_errors_reach_standard_error_when_standard_output_is_closed() {
    let workspace = Workspace::new("errors-stdout-closed");
    let unsupported = workspace.entry("main.rill", UNSUPPORTED);
    let absent = workspace.work.join("absent.rill");
    let cases: [(&[&str], i32, &str); 3] = [
        (&["run", &unsupported], 1, "R0605"),
        (&["run", absent.to_str().unwrap()], 2, "absent.rill"),
        (&["run"], 2, "expected `<entry>`"),
    ];
    for (args, status, text) in cases {
        let output = workspace.command_with_closed(&workspace.rill, args, &[1]);
        assert_eq!(
            output.status.code(),
            Some(status),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).contains(text),
            "{args:?}: {}",
            stderr(&output)
        );
    }
}

#[test]
fn rills_own_errors_keep_their_status_when_standard_error_is_closed() {
    let workspace = Workspace::new("errors-stderr-closed");
    let unsupported = workspace.entry("main.rill", UNSUPPORTED);
    let absent = workspace.work.join("absent.rill");
    let cases: [(&[&str], i32); 3] = [
        (&["run", &unsupported], 1),
        (&["run", absent.to_str().unwrap()], 2),
        (&["run"], 2),
    ];
    for (args, status) in cases {
        let output = workspace.command_with_closed(&workspace.rill, args, &[2]);
        assert_eq!(output.status.code(), Some(status), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
        workspace.assert_no_scratch();
    }
}

const LOOP_SOURCE_LINE: &str = "for (let argument of &arguments) {";

#[test]
fn a_loop_over_the_arguments_is_an_unsupported_shape_with_no_executable() {
    let source = format!(
        "import std::{{log, panic}};\nimport std::env::{{inputs, args}};\n\nguard let snapshot = inputs() else {{\n  panic(\"startup inputs are unavailable\");\n}}\nguard let arguments = args(&snapshot) else {{\n  panic(\"an argument is not valid UTF-8\");\n}}\n\n{LOOP_SOURCE_LINE}\n  log(argument);\n}}\n"
    );
    let workspace = Workspace::new("hello-loop");
    let entry = workspace.entry("each.rill", &source);
    let before = workspace.files();
    let identity = workspace.identity(&entry);
    for command in ["check", "build", "run"] {
        workspace.assert_unsupported_shape(
            &workspace.rill(&[command, &entry]),
            &identity,
            (11, 1),
            (LOOP_SOURCE_LINE, LOOP_SOURCE_LINE),
        );
        assert_eq!(workspace.files(), before);
        workspace.assert_no_scratch();
    }
}

#[test]
fn r01_a_startup_value_is_disposed_at_most_once() {
    let workspace = Workspace::new("r01");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let output = run_with(
        &workspace,
        &["--check-allocations"],
        &entry,
        &["Ada", "again"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, b"Hello Ada\n");
    assert_eq!(stderr(&output), "live allocations: 0\n");
    assert_eq!(live_allocations(&output), 0);
}

const MOVES_THE_GREETING: &str = "import std::{log, panic};
import std::env::{inputs, args};
import std::string::append;

guard let snapshot = inputs() else {
  panic(\"startup inputs are unavailable\");
}
guard let arguments = args(&snapshot) else {
  panic(\"an argument is not valid UTF-8\");
}

let mut greeting = \"Hello \";
append(&mut greeting, &\"moved\");
log(greeting);
";

#[test]
fn r03_a_moved_value_is_never_disposed_by_startup() {
    let workspace = Workspace::new("r03");
    let entry = workspace.entry("moves.rill", MOVES_THE_GREETING);
    let output = run_with(&workspace, &["--check-allocations"], &entry, &[]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, b"Hello moved\n");
    assert_eq!(stderr(&output), "live allocations: 0\n");
}

const WILDCARD_INPUTS: &str = "import std::panic;
import std::env::{inputs, args};

guard let _ = inputs() else {
  panic(\"startup inputs are unavailable\");
}
";

const WILDCARD_ARGUMENTS: &str = "import std::panic;
import std::env::{inputs, args};

guard let snapshot = inputs() else {
  panic(\"startup inputs are unavailable\");
}
guard let _ = args(&snapshot) else {
  panic(\"an argument is not valid UTF-8\");
}
";

fn assert_runs_with_no_live_allocations(test: &str, name: &str, source: &str) {
    let workspace = Workspace::new(test);
    let entry = workspace.entry(name, source);
    let output = run_with(&workspace, &["--check-allocations"], &entry, &["Ada"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(stderr(&output), "live allocations: 0\n");
}

#[test]
fn a_wildcard_guard_over_inputs_disposes_the_startup_snapshot() {
    assert_runs_with_no_live_allocations(
        "wildcard-inputs",
        "wildcard-inputs.rill",
        WILDCARD_INPUTS,
    );
}

#[test]
fn a_wildcard_guard_over_args_disposes_the_argument_list() {
    assert_runs_with_no_live_allocations(
        "wildcard-arguments",
        "wildcard-arguments.rill",
        WILDCARD_ARGUMENTS,
    );
}

#[test]
fn r02c_startup_values_are_cleaned_up_before_a_normal_exit() {
    let workspace = Workspace::new("r02c");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    for (arguments, stdout) in [
        (&["Ada"][..], &b"Hello Ada\n"[..]),
        (&[][..], b"Hello world\n"),
    ] {
        let output = run_with(&workspace, &["--check-allocations"], &entry, arguments);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(output.stdout, stdout);
        assert_eq!(stderr(&output), "live allocations: 0\n");
    }
    let built = workspace.rill(&["build", "--check-allocations", &entry, "-o", "app/checked"]);
    assert_eq!(built.status.code(), Some(0), "{}", stderr(&built));
    let output = workspace.command(&workspace.work.join("app/checked"), &["Ada"], None);
    assert_eq!(stderr(&output), "live allocations: 0\n");
}

#[test]
fn r08_a_panic_disposes_nothing_so_values_stay_live() {
    let workspace = Workspace::new("r08");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let mut command = Command::new(&workspace.rill);
    command
        .args(["run", "--check-allocations"])
        .arg(&entry)
        .arg("--")
        .arg(non_utf8_argument())
        .current_dir(&workspace.work)
        .env("TMPDIR", &workspace.temporary);
    let output = rill_test_support::run_staged(&mut command).expect("run a staged executable");
    assert_eq!(output.status.code(), Some(101), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    let report = stderr(&output);
    assert!(report.starts_with(NOT_UTF8), "{report}");
    assert!(live_allocations(&output) > 0, "{report}");
}

const INTERPOSE: &str = r#"#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdint.h>
#include <string.h>
#include <unistd.h>

void rill_rt_entry_stack_region(uintptr_t *low, uintptr_t *high);

ssize_t write(int fd, const void *buffer, size_t length) {
    static ssize_t (*real)(int, const void *, size_t);
    if (!real) real = (ssize_t (*)(int, const void *, size_t))dlsym(RTLD_NEXT, "write");
    if (fd == 1) {
        uintptr_t low, high;
        rill_rt_entry_stack_region(&low, &high);
        char local;
        uintptr_t address = (uintptr_t)&local;
        const char *verdict = low != 0 && address >= low && address < high ? "inside\n" : "outside\n";
        real(2, verdict, strlen(verdict));
    }
    return real(fd, buffer, length);
}
"#;

const INTERPOSE_CC: &str = "#!/bin/sh\nexec /usr/bin/cc \"$(dirname \"$0\")/interpose.c\" \"$@\"\n";

#[test]
fn startups_log_write_runs_inside_the_managed_entry_stack() {
    let workspace = Workspace::new("entry-stack");
    let entry = workspace.entry("00-hello.rill", ACCEPTANCE);
    let bin = workspace.work.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let cc = bin.join("cc");
    fs::write(bin.join("interpose.c"), INTERPOSE).unwrap();
    fs::write(&cc, INTERPOSE_CC).unwrap();
    fs::set_permissions(&cc, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let built = workspace.command(
        &workspace.rill,
        &["build", "--check-allocations", &entry, "-o", "app/stack"],
        Some(&path),
    );
    assert_eq!(built.status.code(), Some(0), "{}", stderr(&built));
    let output = workspace.command(&workspace.work.join("app/stack"), &["Ada"], None);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, b"Hello Ada\n");
    let report = stderr(&output);
    let verdicts = report
        .strip_suffix("live allocations: 0\n")
        .unwrap_or_else(|| panic!("{report:?}"));
    assert!(
        !verdicts.is_empty(),
        "the write was not interposed: {report:?}"
    );
    assert!(verdicts.lines().all(|line| line == "inside"), "{report:?}");
}

const ARGUMENTS_PROGRAM: &str = "import std::{log, panic};
import std::env::{inputs, args};
import std::collection::{get as at};
import std::option::Option;

guard let snapshot = inputs() else {
  panic(\"startup inputs are unavailable\");
}
guard let arguments = args(&snapshot) else {
  panic(\"an argument is not valid UTF-8\");
}

let zero = match (at(&arguments, 0u64)) {
  Option.Some(given) => given,
  Option.None => &\"no argument zero\",
};
log(zero);
let first = match (at(&arguments, 1u64)) {
  Option.Some(given) => given,
  Option.None => &\"no argument one\",
};
log(first);
let second = match (at(&arguments, 2u64)) {
  Option.Some(given) => given,
  Option.None => &\"no argument two\",
};
log(second);
";

#[test]
fn run_logs_argument_zero_as_the_entry_file_then_the_supplied_arguments_in_order() {
    let workspace = Workspace::new("env-arguments");
    let entry = workspace.entry("arguments.rill", ARGUMENTS_PROGRAM);
    let output = run_with(
        &workspace,
        &["--check-allocations"],
        &entry,
        &["Ada", "last"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, format!("{entry}\nAda\nlast\n").as_bytes());
    assert_eq!(stderr(&output), "live allocations: 0\n");
    let output = run_with(&workspace, &[], &entry, &[]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        output.stdout,
        format!("{entry}\nno argument one\nno argument two\n").as_bytes()
    );
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
}

#[test]
fn a_non_utf8_argument_makes_args_return_its_error_and_the_program_panics_from_its_guard() {
    let workspace = Workspace::new("env-non-utf8");
    let entry = workspace.entry("arguments.rill", ARGUMENTS_PROGRAM);
    let mut command = Command::new(&workspace.rill);
    command
        .arg("run")
        .arg(&entry)
        .arg("--")
        .arg("Ada")
        .arg(non_utf8_argument())
        .current_dir(&workspace.work)
        .env("TMPDIR", &workspace.temporary);
    let output = rill_test_support::run_staged(&mut command).expect("run a staged executable");
    assert_panicked(&output, NOT_UTF8);
}

const CALL_PLACES_IMPORTS: &str = "import std::{log, panic};
import std::env::{inputs, args, Inputs, EnvError};
import std::collection::{get as at};
import std::string::append;
import std::option::Option;
";

fn startup(snapshot: &str, arguments: &str) -> String {
    format!(
        "{CALL_PLACES_IMPORTS}
guard let snapshot = {snapshot} else {{ panic(\"a\"); }}
guard let arguments = {arguments} else {{ panic(\"b\"); }}
"
    )
}

fn pick(lookup: &str) -> String {
    format!(
        "let name = match {lookup} {{
  Option.Some(given) => given,
  Option.None => &\"world\",
}};
"
    )
}

fn assert_runs_as_its_control(name: &str, control: &str, variant: &str, greeted: bool) {
    let workspace = Workspace::new(name);
    let control = workspace.entry("control.rill", control);
    let variant = workspace.entry("variant.rill", variant);
    let (with, without) = if greeted {
        (&b"Hello Ada\n"[..], &b"Hello world\n"[..])
    } else {
        (&b"Ada\n"[..], &b"world\n"[..])
    };
    for (arguments, expected) in [(&["Ada"][..], with), (&[][..], without)] {
        let flags = ["--check-allocations"];
        let wanted = run_with(&workspace, &flags, &control, arguments);
        assert_eq!(wanted.status.code(), Some(0), "{}", stderr(&wanted));
        assert_eq!(wanted.stdout, expected);
        assert_eq!(stderr(&wanted), "live allocations: 0\n");
        let output = run_with(&workspace, &flags, &variant, arguments);
        assert_eq!(
            output.status.code(),
            wanted.status.code(),
            "{}",
            stderr(&output)
        );
        assert_eq!(output.stdout, wanted.stdout, "{}", stderr(&output));
        assert_eq!(stderr(&output), "live allocations: 0\n");
    }
    workspace.assert_no_scratch();
}

fn printed(lookup: &str) -> String {
    format!(
        "{}{}log(name);\n",
        startup("inputs()", "args(&snapshot)"),
        pick(lookup)
    )
}

#[test]
fn a_grouped_match_scrutinee_runs_as_its_ungrouped_control() {
    assert_runs_as_its_control(
        "call-places-scrutinee",
        &printed("(at(&arguments, 1u64))"),
        &printed("((at(&arguments, 1u64)))"),
        false,
    );
}

#[test]
fn a_let_bound_call_result_that_is_matched_runs_as_its_ungrouped_control() {
    let bound = format!(
        "{}let found = at(&arguments, 1u64);\n{}log(name);\n",
        startup("inputs()", "args(&snapshot)"),
        pick("(found)")
    );
    assert_runs_as_its_control(
        "call-places-let",
        &printed("(at(&arguments, 1u64))"),
        &bound,
        false,
    );
}

#[test]
#[should_panic(expected = "a source finding is present")]
fn the_unsupported_shape_assertion_refuses_a_program_whose_finding_is_reported() {
    let source = format!(
        "{CALL_PLACES_IMPORTS}
function decode(source: &Inputs): Result<List<string>, EnvError> {{ return args(source); }}
guard let snapshot = inputs() else {{ panic(\"a\"); }}
guard let arguments = decode(&snapshot) else {{ panic(\"b\"); }}
{}",
        pick("(at(&arguments, 1u64))")
    );
    let workspace = Workspace::new("masked-finding");
    let entry = workspace.entry("main.rill", &source);
    let output = workspace.rill(&["check", &entry]);
    workspace.assert_unsupported_shape(
        &output,
        &workspace.identity(&entry),
        (2, 1),
        ("function decode", "function"),
    );
}

#[test]
fn a_function_returning_a_grouped_call_runs_as_its_ungrouped_control() {
    let program = |returned: &str| {
        format!(
            "{CALL_PLACES_IMPORTS}import std::{{List, Result}};
function decode(source: &Inputs): Result<List<string>, EnvError> {{ return {returned}; }}
guard let snapshot = inputs() else {{ panic(\"a\"); }}
guard let arguments = decode(&snapshot) else {{ panic(\"b\"); }}
{}log(name);
",
            pick("(at(&arguments, 1u64))")
        )
    };
    assert_runs_as_its_control(
        "call-places-return",
        &program("args(source)"),
        &program("(args(source))"),
        false,
    );
}

#[test]
fn a_grouped_guard_operand_runs_as_its_ungrouped_control() {
    let grouped = format!(
        "{}{}log(name);\n",
        startup("(inputs())", "args(&snapshot)"),
        pick("(at(&arguments, 1u64))")
    );
    assert_runs_as_its_control(
        "call-places-guard",
        &printed("(at(&arguments, 1u64))"),
        &grouped,
        false,
    );
}

#[test]
fn a_grouped_call_argument_runs_as_its_ungrouped_control() {
    let greeting = |lookup: &str, target: &str, text: &str| {
        format!(
            "{}{}let mut greeting = \"Hello \";\nappend({target}, {text});\nlog(&greeting);\n",
            startup("inputs()", "args(&snapshot)"),
            pick(lookup)
        )
    };
    let control = greeting("(at(&arguments, 1u64))", "&mut greeting", "name");
    for (lookup, target, text) in [
        ("(at(&arguments, (1u64)))", "&mut greeting", "name"),
        ("(at(&arguments, 1u64))", "&mut greeting", "(name)"),
    ] {
        assert_runs_as_its_control(
            "call-places-argument",
            &control,
            &greeting(lookup, target, text),
            true,
        );
    }
}

fn grouped(text: &str, layers: usize) -> String {
    format!("{}{text}{}", "(".repeat(layers), ")".repeat(layers))
}

fn grouped_lookup(
    borrow: usize,
    key: usize,
    callee: usize,
    initializer: usize,
    scrutinee: usize,
) -> String {
    let call = format!(
        "{}({}, {})",
        grouped("at", callee),
        grouped("&arguments", borrow),
        grouped("1u64", key)
    );
    let found = if initializer > 0 {
        format!(
            "let found = {};\n{}",
            grouped(&call, initializer),
            pick(&grouped("found", scrutinee))
        )
    } else {
        pick(&grouped(&call, scrutinee))
    };
    format!(
        "{}{found}log(name);\n",
        startup("inputs()", "args(&snapshot)")
    )
}

fn assert_check_and_build_as_its_control(name: &str, control: &str, variant: &str) {
    let workspace = Workspace::new(name);
    let control = workspace.entry("control.rill", control);
    let variant = workspace.entry("variant.rill", variant);
    let wanted = workspace.rill(&["check", &control]);
    let output = workspace.rill(&["check", &variant]);
    assert_eq!(wanted.status.code(), Some(0), "{}", stderr(&wanted));
    assert!(
        wanted.stdout.is_empty() && wanted.stderr.is_empty(),
        "{wanted:?}"
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, wanted.stdout);
    assert_eq!(output.stderr, wanted.stderr);
    for (built, entry) in [
        ("app/control-built", &control),
        ("app/variant-built", &variant),
    ] {
        let output = workspace.rill(&["build", "--check-allocations", entry, "-o", built]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert!(
            output.stdout.is_empty() && output.stderr.is_empty(),
            "{output:?}"
        );
        for (arguments, expected) in [(&["Ada"][..], &b"Ada\n"[..]), (&[][..], &b"world\n"[..])] {
            let ran = workspace.command(&workspace.work.join(built), arguments, None);
            assert_eq!(ran.status.code(), Some(0), "{}", stderr(&ran));
            assert_eq!(ran.stdout, expected);
            assert_eq!(stderr(&ran), "live allocations: 0\n");
        }
    }
    workspace.assert_no_scratch();
}

fn assert_grouped_lookup_runs_as_its_control(
    name: &str,
    [borrow, key, callee, initializer, scrutinee]: [usize; 5],
) {
    let control = grouped_lookup(0, 0, 0, 0, 1);
    assert_eq!(control, printed("(at(&arguments, 1u64))"));
    let variant = grouped_lookup(borrow, key, callee, initializer, scrutinee);
    assert_runs_as_its_control(name, &control, &variant, false);
    assert_check_and_build_as_its_control(name, &control, &variant);
}

#[test]
fn a_grouped_borrow_of_the_list_runs_as_its_ungrouped_control() {
    for layers in [1, 2] {
        assert_grouped_lookup_runs_as_its_control(
            &format!("grouped-borrow-{layers}"),
            [layers, 0, 0, 0, 1],
        );
    }
}

#[test]
fn a_grouped_key_runs_as_its_ungrouped_control() {
    for layers in [1, 2] {
        assert_grouped_lookup_runs_as_its_control(
            &format!("grouped-key-{layers}"),
            [0, layers, 0, 0, 1],
        );
    }
}

#[test]
fn a_grouped_callee_runs_as_its_ungrouped_control() {
    for layers in [1, 2] {
        assert_grouped_lookup_runs_as_its_control(
            &format!("grouped-callee-{layers}"),
            [0, 0, layers, 0, 1],
        );
    }
}

#[test]
fn a_grouped_initializer_runs_as_its_ungrouped_control() {
    for layers in [1, 2] {
        assert_grouped_lookup_runs_as_its_control(
            &format!("grouped-initializer-{layers}"),
            [0, 0, 0, layers, 1],
        );
    }
}

#[test]
fn a_grouped_scrutinee_of_the_lookup_runs_as_its_ungrouped_control() {
    for layers in [2, 3] {
        assert_grouped_lookup_runs_as_its_control(
            &format!("grouped-lookup-scrutinee-{layers}"),
            [0, 0, 0, 0, layers],
        );
    }
}

#[test]
fn a_grouped_borrow_under_every_other_grouped_layer_runs_as_its_ungrouped_control() {
    for layers in [1, 2] {
        assert_grouped_lookup_runs_as_its_control(
            &format!("grouped-every-layer-{layers}"),
            [layers, layers, layers, layers, layers + 1],
        );
    }
}

#[test]
fn a_grouped_borrow_in_a_grouped_call_bound_by_a_let_runs_as_its_ungrouped_control() {
    let variant = format!(
        "{}let found = (at((&arguments), 1u64));\n{}log(name);\n",
        startup("inputs()", "args(&snapshot)"),
        pick("(found)")
    );
    assert_runs_as_its_control(
        "grouped-borrow-let",
        &printed("(at(&arguments, 1u64))"),
        &variant,
        false,
    );
    assert_check_and_build_as_its_control(
        "grouped-borrow-let-check",
        &printed("(at(&arguments, 1u64))"),
        &variant,
    );
}

#[test]
fn a_grouped_borrow_in_a_doubly_grouped_scrutinee_runs_as_its_ungrouped_control() {
    let variant = format!(
        "{}{}log(name);\n",
        startup("inputs()", "args(&snapshot)"),
        pick("((at((&arguments), 1u64)))")
    );
    assert_runs_as_its_control(
        "grouped-borrow-scrutinee",
        &printed("(at(&arguments, 1u64))"),
        &variant,
        false,
    );
    assert_check_and_build_as_its_control(
        "grouped-borrow-scrutinee-check",
        &printed("(at(&arguments, 1u64))"),
        &variant,
    );
}

const LIST_LITERAL_LINE: &str = "let list = [\"a\", \"b\"];";

fn over_a_list_literal(statements: &str) -> String {
    format!("{CALL_PLACES_IMPORTS}{LIST_LITERAL_LINE}\n{statements}log(name);\n")
}

#[test]
fn a_grouped_borrow_of_a_list_literal_is_refused_as_its_ungrouped_control_is() {
    let control = over_a_list_literal(&pick("(at(&list, 1u64))"));
    let variants = [
        over_a_list_literal(&pick("(at((&list), 1u64))")),
        over_a_list_literal(&pick("((at((&list), 1u64)))")),
        over_a_list_literal(&format!(
            "let found = (at((&list), 1u64));\n{}",
            pick("(found)")
        )),
        over_a_list_literal(&format!(
            "let found = ((at(((&list)), ((1u64)))));\n{}",
            pick("(found)")
        )),
    ];
    let workspace = Workspace::new("grouped-list-literal");
    let line = CALL_PLACES_IMPORTS.lines().count() + 1;
    for (index, source) in std::iter::once(control).chain(variants).enumerate() {
        let entry = workspace.entry(&format!("literal-{index}.rill"), &source);
        let identity = workspace.identity(&entry);
        for command in ["check", "build", "run"] {
            workspace.assert_unsupported_shape(
                &workspace.rill(&[command, &entry]),
                &identity,
                (line, 12),
                (LIST_LITERAL_LINE, "[\"a\", \"b\"]"),
            );
        }
    }
    workspace.assert_no_scratch();
}

const OPERAND_IMPORTS: &str = "import std::{log, List, Result, Err};
import std::channel::{Receiver, Sender};
import std::convert::{into, tryInto};
import std::error::formatError;
import std::iter::iterate;
import std::mutex::LockGuard;
import std::number::ParseError;
import std::option::{Option, map as mapOption};
import std::result::{isOk, map as mapResult};
import std::shared::Shared;
import std::routine::join;
import std::collection::{get as at};
";

struct Operand {
    name: &'static str,
    body: &'static str,
    operand: &'static str,
    refused: Option<&'static str>,
}

const fn runs(name: &'static str, body: &'static str, operand: &'static str) -> Operand {
    Operand {
        name,
        body,
        operand,
        refused: None,
    }
}

const fn refused(
    name: &'static str,
    body: &'static str,
    operand: &'static str,
    construct: &'static str,
) -> Operand {
    Operand {
        name,
        body,
        operand,
        refused: Some(construct),
    }
}

fn operand_program(row: &Operand, layers: usize) -> String {
    let body = row.body.replace("{op}", &grouped(row.operand, layers));
    format!("{OPERAND_IMPORTS}{body}\n")
}

fn assert_grouped_program_as_its_control(
    workspace: &Workspace,
    row: &str,
    control: &str,
    variant: &str,
) {
    let control = workspace.entry("control.rill", control);
    let variant = workspace.entry("variant.rill", variant);
    let observe = |entry: &str, built: &str| {
        let check = workspace.rill(&["check", entry]);
        let run = workspace.rill(&["run", "--check-allocations", entry]);
        let build = workspace.rill(&["build", "--check-allocations", entry, "-o", built]);
        let ran = workspace.command(&workspace.work.join(built), &[], None);
        [check, run, build, ran].map(|output| {
            let report = stderr(&output);
            (output.status.code(), output.stdout, report)
        })
    };
    let wanted = observe(&control, "app/control-built");
    for (code, stdout, report) in &wanted {
        assert_eq!(*code, Some(0), "{row}: {report}");
        assert!(stdout.is_empty(), "{row}");
    }
    assert_eq!(wanted[1].2, "live allocations: 0\n", "{row}");
    assert_eq!(wanted[3].2, "live allocations: 0\n", "{row}");
    let observed = observe(&variant, "app/variant-built");
    assert_eq!(observed[0].0, wanted[0].0, "{row}: {}", observed[0].2);
    assert!(observed[0].1.is_empty(), "{row}: {:?}", observed[0]);
    assert_eq!(
        warning_headlines(&observed[0].2),
        warning_headlines(&wanted[0].2),
        "{row}: check warning headlines differ\n{}",
        observed[0].2
    );
    assert_eq!(observed[1], wanted[1], "{row}");
    assert_eq!(observed[2], wanted[2], "{row}");
    assert_eq!(observed[3], wanted[3], "{row}");
}

fn warning_headlines(report: &str) -> Vec<&str> {
    report
        .lines()
        .filter(|line| line.starts_with("warning["))
        .collect()
}

fn assert_grouped_program_refused_as_its_control_is(
    workspace: &Workspace,
    row: &Operand,
    layers: usize,
) {
    let construct = row.refused.unwrap();
    for (index, layers) in [0, layers].into_iter().enumerate() {
        let source = operand_program(row, layers);
        let marked = construct.replace("{op}", &grouped(row.operand, layers));
        let (line, column, text) = source
            .lines()
            .enumerate()
            .find_map(|(line, text)| Some((line + 1, text.find(&marked)? + 1, text)))
            .unwrap_or_else(|| panic!("{}: no line holds {marked}", row.name));
        let entry = workspace.entry(&format!("refused-{index}.rill"), &source);
        let identity = workspace.identity(&entry);
        for command in ["check", "build", "run"] {
            workspace.assert_unsupported_shape(
                &workspace.rill(&[command, &entry]),
                &identity,
                (line, column),
                (text, &marked),
            );
        }
    }
}

fn assert_grouped_operands_as_their_controls(name: &str, rows: &[Operand]) {
    let workspace = Workspace::new(name);
    for row in rows {
        for layers in [1, 2] {
            if row.refused.is_some() {
                assert_grouped_program_refused_as_its_control_is(&workspace, row, layers);
            } else {
                assert_grouped_program_as_its_control(
                    &workspace,
                    &format!("{} at {layers} layer(s)", row.name),
                    &operand_program(row, 0),
                    &operand_program(row, layers),
                );
            }
        }
    }
    workspace.assert_no_scratch();
}

#[test]
fn a_grouped_formatting_operand_behaves_as_its_ungrouped_control() {
    assert_grouped_operands_as_their_controls(
        "grouped-formatting",
        &[
            runs(
                "copy of a string borrow",
                "function f(text: string): string { return copy({op}); }",
                "&text",
            ),
            runs(
                "copy of a list borrow",
                "function f(values: List<i32>): void { let c = copy({op}); dispose(c); }",
                "&values",
            ),
            runs(
                "dispose of a list",
                "function f(values: List<i32>): void { dispose({op}); }",
                "values",
            ),
            runs(
                "copy of a shared value",
                "function retain(source: &Shared<i32>): Shared<i32> { return copy({op}); }",
                "source",
            ),
            runs(
                "dispose of a shared value",
                "function release(counted: Shared<i32>): void { dispose({op}); }",
                "counted",
            ),
            refused(
                "copy of a string borrow called from the startup",
                "let s = \"hi\";\nlet c = copy({op});\nlog(&c);",
                "&s",
                "copy({op})",
            ),
            refused(
                "dispose of a string called from the startup",
                "let s = \"hi\";\ndispose({op});",
                "s",
                "dispose({op})",
            ),
            refused(
                "copy of a callable",
                "function f(): i32 { let a = () => 1i32; let b = copy({op}); return 0i32; }",
                "&a",
                "let b = copy({op});",
            ),
        ],
    );
}

#[test]
fn a_grouped_conversion_operand_behaves_as_its_ungrouped_control() {
    assert_grouped_operands_as_their_controls(
        "grouped-conversion",
        &[
            runs(
                "into with a numeric operand",
                "function f(v: u8): i32 { return into<i32>({op}); }",
                "v",
            ),
            runs(
                "into with a literal",
                "function f(): i64 { return into<i64>({op}); }",
                "5u8",
            ),
            runs(
                "into with both types written",
                "function f(v: u8): i64 { return into<i64, u8>({op}); }",
                "v",
            ),
            runs(
                "tryInto of a borrowed string",
                "function f(input: &string): Result<i32, ParseError> { return tryInto<i32>({op}); }",
                "input",
            ),
            refused(
                "into called from the startup",
                "let v = 5u8;\nlet w: i32 = into<i32>({op});\nlog(&\"ok\");",
                "v",
                "into<i32>({op})",
            ),
        ],
    );
}

#[test]
fn a_grouped_generic_call_operand_behaves_as_its_ungrouped_control() {
    assert_grouped_operands_as_their_controls(
        "grouped-generic",
        &[
            runs(
                "a generic that returns its operand",
                "function id<T>(x: T): T { return x; }\nfunction f(v: i32): i32 { return id({op}); }",
                "v",
            ),
            runs(
                "a generic that borrows its operand",
                "function first<A>(x: &A): bool { return true; }\nfunction f(v: i32): bool { return first({op}); }",
                "&v",
            ),
            runs(
                "formatError",
                "function render(input: &Err<i32>): string { return formatError<i32>({op}); }",
                "input",
            ),
            runs(
                "map of an option, grouped value",
                "function f(value: Option<Result<bool>.Ok>): Option<bool> { return mapOption({op}, (item: Result<bool>.Ok) => isOk(&item)); }",
                "value",
            ),
            runs(
                "map of an option, grouped callback",
                "function f(value: Option<Result<bool>.Ok>): Option<bool> { return mapOption(value, {op}); }",
                "(item: Result<bool>.Ok) => isOk(&item)",
            ),
            runs(
                "map of a result",
                "function f(value: Result<bool, i32>): Result<bool, i32> { return mapResult({op}, (item: bool) => !item); }",
                "value",
            ),
            runs(
                "isOk of a borrow",
                "function f(value: Result<bool, i32>): bool { return isOk({op}); }",
                "&value",
            ),
            refused(
                "isOk called from the startup",
                "let r: Result<bool, i32> = Result.Ok(true);\nlet b = isOk({op});",
                "&r",
                "isOk({op})",
            ),
            runs(
                "join of two arrows",
                "function f(input: &i32, other: &i32): [&i32, &i32] { return join({op}); }",
                "[ (() => input), (() => other) ]",
            ),
            runs(
                "two arrow jobs",
                "function runTwo<W, R>(jobs: W): R;\nimplement<F, G, A, B> runTwo<[F, G], [A, B]>(jobs: [F, G]): [A, B] where callableOnce(F, [], A), callableOnce(G, [], B), sendable(F), sendable(G), sendable(A), sendable(B) { return [jobs[0](), jobs[1]()]; }\nfunction f(): [i32, i32] { return runTwo({op}); }",
                "[() => 5i32, () => 6i32]",
            ),
        ],
    );
}

#[test]
fn a_grouped_ordinary_call_or_iteration_operand_behaves_as_its_ungrouped_control() {
    assert_grouped_operands_as_their_controls(
        "grouped-ordinary",
        &[
            runs(
                "a lookup in a borrowed list",
                "function f(users: List<i32>): Option<&i32> { return at({op}, 0u64); }",
                "&users",
            ),
            runs(
                "iterate",
                "function f(values: List<i32>): void { let it = iterate({op}); dispose(it); }",
                "values",
            ),
            runs(
                "for over a list",
                "function f(values: List<i32>): void { for (let _ of {op}) { continue; } }",
                "values",
            ),
            runs(
                "an arrow called through its name",
                "function f(): i32 { let a = () => 1i32; return {op}(); }",
                "a",
            ),
            runs(
                "an arrow called with an argument",
                "function f(): i32 { let g = (x: i32) => x; return g({op}); }",
                "1i32",
            ),
        ],
    );
}

#[test]
fn a_grouped_propagated_operand_behaves_as_its_ungrouped_control() {
    assert_grouped_operands_as_their_controls(
        "grouped-propagation",
        &[
            runs(
                "an option propagated with a question mark",
                "function f(gate: Option<bool>): Option<bool> { let bit = {op}?; return Option.Some(bit); }",
                "gate",
            ),
            runs(
                "a result propagated with a question mark",
                "function f(gate: Result<bool, i32>): Result<bool, i32> { let bit = {op}?; return Result.Ok(bit); }",
                "gate",
            ),
        ],
    );
}

#[test]
fn a_grouped_operand_at_other_inference_sites_behaves_as_its_ungrouped_control() {
    assert_grouped_operands_as_their_controls(
        "grouped-other-sites",
        &[
            runs(
                "a let with no annotation",
                "function f(v: i32): i32 { let w = {op}; return w; }",
                "v",
            ),
            runs(
                "a let with an annotation",
                "function f(v: i32): i32 { let w: i32 = {op}; return w; }",
                "v",
            ),
            runs(
                "a returned value",
                "function f(v: i32): i32 { return {op}; }",
                "v",
            ),
            runs(
                "a list element",
                "function f(v: i32): List<i32> { return [{op}]; }",
                "v",
            ),
            runs(
                "a record field",
                "type P = { x: i32 };\nfunction f(v: i32): P { return P { x: {op} }; }",
                "v",
            ),
            runs(
                "a template placeholder",
                "function f(v: i32): string { return `${{op}}`; }",
                "v",
            ),
        ],
    );
}

fn call_with_arguments(count: usize) -> (String, String) {
    let letters = ["a", "b", "c", "d", "e", "f"];
    let parameters = (0..count)
        .map(|index| format!("{}: &string", letters[index]))
        .collect::<Vec<_>>()
        .join(", ");
    let arguments = (0..count)
        .map(|index| format!("&\"{}\"", letters[index]))
        .collect::<Vec<_>>()
        .join(", ");
    let reads = (0..count)
        .map(|index| format!("log({});\n", letters[index]))
        .collect::<String>();
    let direct = (0..count)
        .map(|index| format!("log(&\"{}\");\n", letters[index]))
        .collect::<String>();
    (
        format!(
            "import std::log;\nfunction show({parameters}): void {{\n{reads}}}\nshow({arguments});\n"
        ),
        format!("import std::log;\n{direct}"),
    )
}

fn assert_call_runs_as_its_control(name: &str, count: usize) {
    let (variant, control) = call_with_arguments(count);
    let workspace = Workspace::new(name);
    let control = workspace.entry("control.rill", &control);
    let variant = workspace.entry("variant.rill", &variant);
    let expected: Vec<u8> = ["a", "b", "c", "d", "e", "f"][..count]
        .iter()
        .flat_map(|letter| format!("{letter}\n").into_bytes())
        .collect();
    let flags = ["--check-allocations"];
    let wanted = run_with(&workspace, &flags, &control, &[]);
    assert_eq!(wanted.status.code(), Some(0), "{}", stderr(&wanted));
    assert_eq!(wanted.stdout, expected);
    assert_eq!(stderr(&wanted), "live allocations: 0\n");
    let output = run_with(&workspace, &flags, &variant, &[]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, wanted.stdout, "{}", stderr(&output));
    assert_eq!(stderr(&output), "live allocations: 0\n");
    workspace.assert_no_scratch();
}

#[test]
fn a_call_of_four_arguments_runs_as_its_control() {
    assert_call_runs_as_its_control("call-places-four", 4);
}

#[test]
fn a_call_of_five_arguments_runs_as_its_control() {
    assert_call_runs_as_its_control("call-places-five", 5);
}

const KEPT_IMPORTS: &str = "import std::log;\n";

fn kept_program(binding: &str) -> String {
    format!("{KEPT_IMPORTS}{binding}\nlog(&s);\n")
}

fn assert_place_type_program_runs(name: &str, control: &str, variants: &[&str]) {
    let workspace = Workspace::new(name);
    let control = workspace.entry("control.rill", control);
    let flags = ["--check-allocations"];
    let wanted = run_with(&workspace, &flags, &control, &[]);
    assert_eq!(wanted.status.code(), Some(0), "{}", stderr(&wanted));
    assert_eq!(wanted.stdout, b"kept\n");
    assert_eq!(stderr(&wanted), "live allocations: 0\n");
    for (index, source) in variants.iter().enumerate() {
        let entry = workspace.entry(&format!("variant{index}.rill"), source);
        for command in ["check", "build"] {
            let output = workspace.rill(&[command, &entry]);
            assert_eq!(
                output.status.code(),
                Some(0),
                "{command} of {source}: {}",
                stderr(&output)
            );
        }
        let output = run_with(&workspace, &flags, &entry, &[]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{source}: {}",
            stderr(&output)
        );
        assert_eq!(
            output.stdout,
            wanted.stdout,
            "{source}: {}",
            stderr(&output)
        );
        assert_eq!(stderr(&output), "live allocations: 0\n", "{source}");
    }
    workspace.assert_no_scratch();
}

#[test]
fn a_grouped_let_binder_of_an_owned_string_runs_as_its_ungrouped_control() {
    assert_place_type_program_runs(
        "place-types-let",
        &kept_program("let s = \"kept\";"),
        &[
            &kept_program("let (s) = \"kept\";"),
            &kept_program("let ((s)) = \"kept\";"),
        ],
    );
}

const ADD_AND_COMPARE: &str = "import std::log;\nfunction add(a: i32, b: i32): i32 { return a + b; }\nlet ok = add(2, 3) == 5;\nlog(\"computed\");\n";

const SCALAR_PROGRAMS: [(&str, &str); 18] = [
    ("add-and-compare", ADD_AND_COMPARE),
    (
        "add-and-compare-grouped",
        "import std::log;\nfunction add(a: i32, b: i32): i32 { return (((a + b))); }\nlet ok = (((add(2, 3) == 5)));\nlog(\"computed\");\n",
    ),
    (
        "bool-literals",
        "import std::log;\nlet yes = true;\nlet no = false;\nlog(\"computed\");\n",
    ),
    (
        "bool-literals-grouped",
        "import std::log;\nlet yes = (((true)));\nlet no = (((false)));\nlog(\"computed\");\n",
    ),
    (
        "i32-literal",
        "import std::log;\nlet n = 1i32;\nlog(\"computed\");\n",
    ),
    (
        "i32-literal-grouped",
        "import std::log;\nlet n = (((1i32)));\nlog(\"computed\");\n",
    ),
    (
        "i32-parameter-and-result",
        "import std::log;\nfunction same(n: i32): i32 { return n; }\nlet v = same(7);\nlog(\"computed\");\n",
    ),
    (
        "i32-parameter-and-result-grouped",
        "import std::log;\nfunction same(n: i32): i32 { return (((n))); }\nlet v = same(7);\nlog(\"computed\");\n",
    ),
    (
        "sum-of-literals",
        "import std::log;\nlet v = 1i32 + 2i32;\nlog(\"computed\");\n",
    ),
    (
        "sum-of-literals-grouped",
        "import std::log;\nlet v = (((1i32 + 2i32)));\nlog(\"computed\");\n",
    ),
    (
        "sum-of-a-local-and-a-literal",
        "import std::log;\nlet a = 1i32;\nlet v = a + 2i32;\nlet w = 2i32 + a;\nlog(\"computed\");\n",
    ),
    (
        "equality-of-literals",
        "import std::log;\nlet v = 1i32 == 1i32;\nlog(\"computed\");\n",
    ),
    (
        "equality-of-literals-grouped",
        "import std::log;\nlet v = (((1i32 == 1i32)));\nlog(\"computed\");\n",
    ),
    (
        "equality-of-calls",
        "import std::log;\nfunction one(): i32 { return 1i32; }\nlet v = one() == one();\nlog(\"computed\");\n",
    ),
    (
        "bool-result-of-a-comparison",
        "import std::log;\nfunction same(a: i32, b: i32): bool { return a == b; }\nlet ok = same(2, 2);\nlog(\"computed\");\n",
    ),
    (
        "bool-result-of-a-comparison-grouped",
        "import std::log;\nfunction same(a: i32, b: i32): bool { return (((a == b))); }\nlet ok = (((same(2, 3))));\nlog(\"computed\");\n",
    ),
    (
        "bool-result-of-a-literal",
        "import std::log;\nfunction yes(): bool { return true; }\nlet v = yes();\nlog(\"computed\");\n",
    ),
    (
        "bool-parameter-and-result",
        "import std::log;\nfunction same(flag: bool): bool { return flag; }\nlet v = same(false);\nlog(\"computed\");\n",
    ),
];

#[test]
fn an_i32_sum_compared_with_a_literal_runs_logs_a_line_and_exits_zero() {
    let workspace = Workspace::new("add-and-compare");
    let entry = workspace.entry("main.rill", ADD_AND_COMPARE);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, b"computed\n");
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
    workspace.assert_no_scratch();
    let output = workspace.rill(&["build", &entry]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let built = workspace.command(&workspace.work.join("main"), &[], None);
    assert_eq!(built.status.code(), Some(0), "{}", stderr(&built));
    assert_eq!(built.stdout, b"computed\n");
    assert!(built.stderr.is_empty(), "{}", stderr(&built));
}

#[test]
fn every_admitted_scalar_form_checks_builds_and_runs_alike() {
    for (name, source) in SCALAR_PROGRAMS {
        let workspace = Workspace::new(&format!("scalar-{name}"));
        let entry = workspace.entry("main.rill", source);
        let check = workspace.rill(&["check", &entry]);
        assert_eq!(check.status.code(), Some(0), "{name}: {}", stderr(&check));
        assert!(check.stdout.is_empty() && check.stderr.is_empty(), "{name}");
        let build = workspace.rill(&["build", &entry]);
        assert_eq!(build.status.code(), Some(0), "{name}: {}", stderr(&build));
        let built = workspace.command(&workspace.work.join("main"), &[], None);
        assert_eq!(built.status.code(), Some(0), "{name}: {}", stderr(&built));
        assert_eq!(built.stdout, b"computed\n", "{name}");
        let run = workspace.rill(&["run", &entry]);
        assert_eq!(run.status.code(), Some(0), "{name}: {}", stderr(&run));
        assert_eq!(run.stdout, b"computed\n", "{name}");
        assert!(run.stderr.is_empty(), "{name}: {}", stderr(&run));
        workspace.assert_no_scratch();
    }
}

#[test]
fn an_i32_sum_below_the_overflow_still_runs() {
    let workspace = Workspace::new("no-overflow");
    let source = "import std::log;\nfunction add(a: i32, b: i32): i32 { return a + b; }\nlet ok = add(2147483646i32, 1) == 0;\nlog(\"computed\");\n";
    let entry = workspace.entry("main.rill", source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, b"computed\n");
}

const OVERFLOW_REPORT: &[u8] = b"panic: attempt to add with overflow\n";

#[test]
fn an_i32_sum_that_overflows_panics_with_status_101() {
    let programs = [
        "function add(a: i32, b: i32): i32 { return a + b; }\nlet ok = add(2147483647i32, 1) == 0;\n",
        "function add(a: i32, b: i32): i32 { return (((a + b))); }\nlet ok = (((add(2147483647i32, 1) == 0)));\n",
        "let v = 2147483647i32 + 1i32;\n",
        "let big = 2147483647i32;\nlet v = big + 1i32;\n",
    ];
    for (index, source) in programs.into_iter().enumerate() {
        let source = format!("import std::log;\n{source}log(\"unreached\");\n");
        let workspace = Workspace::new(&format!("overflow-{index}"));
        let entry = workspace.entry("main.rill", &source);
        let run = workspace.rill(&["run", &entry]);
        assert_eq!(run.status.code(), Some(101), "{source}{}", stderr(&run));
        assert!(run.stdout.is_empty(), "{source}{run:?}");
        assert_eq!(run.stderr, OVERFLOW_REPORT, "{source}{}", stderr(&run));
        let build = workspace.rill(&["build", &entry]);
        assert_eq!(build.status.code(), Some(0), "{source}{}", stderr(&build));
        let built = workspace.command(&workspace.work.join("main"), &[], None);
        assert_eq!(built.status.code(), Some(101), "{source}{}", stderr(&built));
        assert!(built.stdout.is_empty(), "{source}{built:?}");
        assert_eq!(built.stderr, OVERFLOW_REPORT, "{source}{}", stderr(&built));
    }
}

const STILL_UNSUPPORTED: [(&str, &str, usize, &str); 6] = [
    (
        "shift",
        "import std::log;\nlog(\"ran\");\nlet n = 3i32 << 1;\n",
        3,
        "3i32 << 1",
    ),
    (
        "u64-equality",
        "import std::log;\nlog(\"ran\");\nlet e = 1u64 == 1u64;\n",
        3,
        "1u64 == 1u64",
    ),
    (
        "string-equality",
        "import std::log;\nlog(\"ran\");\nlet e = \"a\" == \"a\";\n",
        3,
        "\"a\" == \"a\"",
    ),
    (
        "generic-call",
        "import std::log;\nfunction f<T>(x: T): T { return x; }\nlog(\"ran\");\nlet v = f(1i32);\n",
        4,
        "f(1i32)",
    ),
    (
        "propagate-and",
        "import std::log;\nimport std::option::Option;\nfunction b(): Option<bool> { return Option.Some(true); }\nfunction f(): Option<bool> { let x = true; let v = b()? && x; return Option.Some(v); }\nfunction drive(): i32 { f(); return 0i32; }\nlog(\"ran\");\nlet v = drive();\n",
        4,
        "b()? && x",
    ),
    (
        "propagate-not",
        "import std::log;\nimport std::option::Option;\nfunction b(): Option<bool> { return Option.Some(true); }\nfunction f(): Option<bool> { let v = !(b()?); return Option.Some(v); }\nfunction drive(): i32 { f(); return 0i32; }\nlog(\"ran\");\nlet v = drive();\n",
        4,
        "!(b()?)",
    ),
];

fn assert_refused_everywhere(cases: &[(&str, &str, usize, &str)]) {
    for &(name, source, line, marked) in cases {
        let workspace = Workspace::new(&format!("unsupported-{name}"));
        let entry = workspace.entry("main.rill", source);
        let identity = workspace.identity(&entry);
        let before = workspace.files();
        let text = source.lines().nth(line - 1).unwrap();
        let column = text
            .find(marked)
            .unwrap_or_else(|| panic!("{name}: no {marked}"))
            + 1;
        for command in ["check", "build", "run"] {
            workspace.assert_unsupported_shape(
                &workspace.rill(&[command, &entry]),
                &identity,
                (line, column),
                (text, marked),
            );
            assert_eq!(workspace.files(), before, "{name}");
            workspace.assert_no_scratch();
        }
    }
}

#[test]
fn what_the_scalar_forms_do_not_admit_is_r0605_at_its_site_from_check_build_and_run_alike() {
    assert_refused_everywhere(&STILL_UNSUPPORTED);
}

#[test]
fn an_option_i32_propagation_is_refused_at_its_question_site_even_when_the_call_is_not() {
    assert_refused_everywhere(&[(
        "option-call-edge",
        "import std::log;\nimport std::option::Option;\nfunction g(): Option<i32> { return Option.Some(7i32); }\nfunction f(): Option<i32> { let x = 1i32; let v = x + g()?; return Option.Some(v); }\nfunction drive(): i32 { f(); return 0i32; }\nlog(\"ran\");\nlet v = drive();\n",
        4,
        "x + g()?",
    )]);
}

const EXIT_STAGED_ROWS: [(&str, &str, &[u8]); 71] = [
    (
        "enum-staged-arg-return",
        r#"import std::log;
enum C { Red, Blue }
function h(a: string, b: i32): i32 { return b; }
function f(c: C): i32 { return h("a string that is long enough to be on the heap for sure", match (c) { C.Red => { return 5i32; }, _ => 1i32 }); }
if (f(C.Red) == 5i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "enum-staged-two-strings",
        r#"import std::log;
enum C { Red, Blue }
function h3(a: string, b: string, c: i32): i32 { return c; }
function f(c: C): i32 { return h3("a string that is long enough to be on the heap for sure", "a string that is long enough to be on the heap for sure", match (c) { C.Red => { return 5i32; }, _ => 1i32 }); }
if (f(C.Red) == 5i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "enum-staged-local-move",
        r#"import std::log;
enum C { Red, Blue }
function h(a: string, b: i32): i32 { return b; }
function f(c: C): i32 { let s = "a string that is long enough to be on the heap for sure"; return h(s, match (c) { C.Red => { return 5i32; }, _ => 1i32 }); }
if (f(C.Red) == 5i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "enum-staged-second-match",
        r#"import std::log;
enum C { Red, Blue }
function h3(a: string, b: string, c: i32): i32 { return c; }
function f(c: C): i32 { return h3("a string that is long enough to be on the heap for sure", match (c) { C.Red => "a string that is long enough to be on the heap for sure", _ => "a string that is long enough to be on the heap for sure" }, match (c) { C.Red => { return 5i32; }, _ => 1i32 }); }
if (f(C.Red) == 5i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "enum-staged-loop-break",
        r#"import std::log;
enum C { Red, Blue }
function h(a: string, b: i32): i32 { return b; }
function f(b: C): i32 { let mut n = 0i32; while (n < 4i32) { n = n + 1i32; let v = h("a string that is long enough to be on the heap for sure", match (b) { C.Red => { break; }, _ => 2i32 }); return v * 10i32 + n; } return n; }
if (f(C.Red) == 1i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "enum-staged-loop-continue",
        r#"import std::log;
enum C { Red, Blue }
function h(a: string, b: i32): i32 { return b; }
function f(b: C): i32 { let mut n = 0i32; let mut t = 0i32; while (n < 4i32) { n = n + 1i32; let v = h("a string that is long enough to be on the heap for sure", match (b) { C.Red => { continue; }, _ => 2i32 }); t = t + v; } return t + n; }
if (f(C.Red) == 4i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "enum-staged-payload-pattern-return",
        r#"import std::log;
enum S { Circle(i32), Rect(i32, i32), Empty }
enum M { Pair(bool, i32), Two(S, S), None }
function h(a: string, b: i32): i32 { return b; }
function f(m: M): i32 { return h("a string that is long enough to be on the heap for sure", match (m) { M.Two(S.Rect(a, 1i32), _) => { return a; }, _ => 9i32 }); }
if (f(M.Two(S.Rect(4i32, 1i32), S.Empty)) == 4i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "enum-staged-payload-pattern-break",
        r#"import std::log;
enum S { Circle(i32), Rect(i32, i32), Empty }
enum M { Pair(bool, i32), Two(S, S), None }
function h(a: string, b: i32): i32 { return b; }
function f(m: M): i32 { let mut n = 0i32; while (n < 4i32) { n = n + 1i32; let v = h("a string that is long enough to be on the heap for sure", match (m) { M.Pair(true, k) => { break; }, _ => 2i32 }); return v * 10i32 + n; } return n; }
if (f(M.Pair(true, 3i32)) == 1i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "enum-staged-payload-pattern-continue",
        r#"import std::log;
enum S { Circle(i32), Rect(i32, i32), Empty }
enum M { Pair(bool, i32), Two(S, S), None }
function h(a: string, b: i32): i32 { return b; }
function f(m: M): i32 { let mut n = 0i32; let mut t = 0i32; while (n < 4i32) { n = n + 1i32; let v = h("a string that is long enough to be on the heap for sure", match (m) { M.Pair(true, k) => { continue; }, _ => 2i32 }); t = t + v; } return t + n; }
if (f(M.Pair(true, 3i32)) == 4i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "enum-ctor-field-staged",
        r#"import std::log;
enum C { Red, Blue }
type P = { n: i32; k: i32; };
function first(): i32 { return 1i32; }
function f(c: C): i32 { let q = P { n: first(), k: match (c) { C.Red => { return 5i32; }, _ => 2i32 } }; return q.n * 10i32 + q.k; }
if (f(C.Red) == 5i32) { log("ok"); } if (f(C.Blue) == 12i32) { log("ok2"); }
"#,
        b"ok\nok2\n",
    ),
    (
        "enum-rebuild-staged-ret",
        r#"import std::log;
enum C { Red, Blue }
type P = { n: i32; k: i32; };
function first(): i32 { return 1i32; }
function f(c: C, p: P): P { return P { ...p, k: first(), n: match (c) { C.Red => { return P { n: 5i32, k: 5i32 }; }, _ => 2i32 } }; }
let y = f(C.Red, P { n: 1i32, k: 1i32 }); let x = f(C.Blue, P { n: 1i32, k: 1i32 });
if (y.n == 5i32 && x.n == 2i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "scalar-bool-exit-arg",
        r#"import std::log;
function h(a: string, b: i32): i32 { return b; }
function f(b: bool): i32 { return h("a string that is long enough to be on the heap for sure", match (b) { true => { return 5i32; }, false => 2i32 }); }
if (f(true) == 5i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "scalar-i32-exit-arg",
        r#"import std::log;
function h(a: string, b: i32): i32 { return b; }
function f(b: i32): i32 { return h("a string that is long enough to be on the heap for sure", match (b) { 1i32 => { return 5i32; }, _ => 2i32 }); }
if (f(1i32) == 5i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "scalar-bool-exit-let",
        r#"import std::log;
function h(a: string, b: i32): i32 { return b; }
function f(b: bool): i32 { let s = "a string that is long enough to be on the heap for sure"; let v = match (b) { true => { return 5i32; }, false => 2i32 }; return h(s, v); }
if (f(true) == 5i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "scalar-i32-loop-continue",
        r#"import std::log;
function h(a: string, b: i32): i32 { return b; }
function f(c: i32): i32 { let mut i = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; match (c) { 1i32 => { continue; }, _ => { } }; let u = h(s, 1i32); } return i; }
if (f(1i32) == 3i32) { log("ok"); } if (f(0i32) == 3i32) { log("ok2"); }
"#,
        b"ok\nok2\n",
    ),
    (
        "enum-return-assign",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: C): i32 { let s = "a string that is long enough to be on the heap for sure"; let mut v = 0i32; v = match (c) { C.Red => { return 5i32; }, _ => 2i32 }; let u = h(s, 1i32); return v; }
if (f(C.Red) == 5i32) { log("exit"); } if (f(C.Blue) == 2i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "enum-break-assign",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: C): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let mut v = 0i32; v = match (c) { C.Red => { break; }, _ => 2i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(C.Red) == 1i32) { log("exit"); } if (f(C.Blue) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "enum-continue-assign",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: C): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let mut v = 0i32; v = match (c) { C.Red => { continue; }, _ => 2i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(C.Red) == 3i32) { log("exit"); } if (f(C.Blue) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "enum-return-let",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: C): i32 { let s = "a string that is long enough to be on the heap for sure"; let v = match (c) { C.Red => { return 5i32; }, _ => 2i32 }; let u = h(s, 1i32); return v; }
if (f(C.Red) == 5i32) { log("exit"); } if (f(C.Blue) == 2i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "enum-break-let",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: C): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let v = match (c) { C.Red => { break; }, _ => 2i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(C.Red) == 1i32) { log("exit"); } if (f(C.Blue) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "enum-continue-let",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: C): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let v = match (c) { C.Red => { continue; }, _ => 2i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(C.Red) == 3i32) { log("exit"); } if (f(C.Blue) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "enum-return-scrutinee",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: C): i32 { let s = "a string that is long enough to be on the heap for sure"; let v = match (match (c) { C.Red => { return 5i32; }, _ => 2i32 }) { 2i32 => 2i32, _ => 3i32 }; let u = h(s, 1i32); return v; }
if (f(C.Red) == 5i32) { log("exit"); } if (f(C.Blue) == 2i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "enum-break-scrutinee",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: C): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let v = match (match (c) { C.Red => { break; }, _ => 2i32 }) { 2i32 => 2i32, _ => 3i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(C.Red) == 1i32) { log("exit"); } if (f(C.Blue) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "enum-continue-scrutinee",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: C): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let v = match (match (c) { C.Red => { continue; }, _ => 2i32 }) { 2i32 => 2i32, _ => 3i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(C.Red) == 3i32) { log("exit"); } if (f(C.Blue) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "bool-return-assign",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: bool): i32 { let s = "a string that is long enough to be on the heap for sure"; let mut v = 0i32; v = match (c) { true => { return 5i32; }, false => 2i32 }; let u = h(s, 1i32); return v; }
if (f(true) == 5i32) { log("exit"); } if (f(false) == 2i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "bool-break-assign",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: bool): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let mut v = 0i32; v = match (c) { true => { break; }, false => 2i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(true) == 1i32) { log("exit"); } if (f(false) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "bool-continue-assign",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: bool): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let mut v = 0i32; v = match (c) { true => { continue; }, false => 2i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(true) == 3i32) { log("exit"); } if (f(false) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "bool-return-let",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: bool): i32 { let s = "a string that is long enough to be on the heap for sure"; let v = match (c) { true => { return 5i32; }, false => 2i32 }; let u = h(s, 1i32); return v; }
if (f(true) == 5i32) { log("exit"); } if (f(false) == 2i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "bool-break-let",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: bool): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let v = match (c) { true => { break; }, false => 2i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(true) == 1i32) { log("exit"); } if (f(false) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "bool-continue-let",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: bool): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let v = match (c) { true => { continue; }, false => 2i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(true) == 3i32) { log("exit"); } if (f(false) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "bool-return-scrutinee",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: bool): i32 { let s = "a string that is long enough to be on the heap for sure"; let v = match (match (c) { true => { return 5i32; }, false => 2i32 }) { 2i32 => 2i32, _ => 3i32 }; let u = h(s, 1i32); return v; }
if (f(true) == 5i32) { log("exit"); } if (f(false) == 2i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "bool-break-scrutinee",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: bool): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let v = match (match (c) { true => { break; }, false => 2i32 }) { 2i32 => 2i32, _ => 3i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(true) == 1i32) { log("exit"); } if (f(false) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "bool-continue-scrutinee",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: bool): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let v = match (match (c) { true => { continue; }, false => 2i32 }) { 2i32 => 2i32, _ => 3i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(true) == 3i32) { log("exit"); } if (f(false) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "i32-return-assign",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: i32): i32 { let s = "a string that is long enough to be on the heap for sure"; let mut v = 0i32; v = match (c) { 1i32 => { return 5i32; }, _ => 2i32 }; let u = h(s, 1i32); return v; }
if (f(1i32) == 5i32) { log("exit"); } if (f(0i32) == 2i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "i32-break-assign",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: i32): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let mut v = 0i32; v = match (c) { 1i32 => { break; }, _ => 2i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(1i32) == 1i32) { log("exit"); } if (f(0i32) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "i32-continue-assign",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: i32): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let mut v = 0i32; v = match (c) { 1i32 => { continue; }, _ => 2i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(1i32) == 3i32) { log("exit"); } if (f(0i32) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "i32-return-let",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: i32): i32 { let s = "a string that is long enough to be on the heap for sure"; let v = match (c) { 1i32 => { return 5i32; }, _ => 2i32 }; let u = h(s, 1i32); return v; }
if (f(1i32) == 5i32) { log("exit"); } if (f(0i32) == 2i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "i32-break-let",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: i32): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let v = match (c) { 1i32 => { break; }, _ => 2i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(1i32) == 1i32) { log("exit"); } if (f(0i32) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "i32-continue-let",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: i32): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let v = match (c) { 1i32 => { continue; }, _ => 2i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(1i32) == 3i32) { log("exit"); } if (f(0i32) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "i32-return-scrutinee",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: i32): i32 { let s = "a string that is long enough to be on the heap for sure"; let v = match (match (c) { 1i32 => { return 5i32; }, _ => 2i32 }) { 2i32 => 2i32, _ => 3i32 }; let u = h(s, 1i32); return v; }
if (f(1i32) == 5i32) { log("exit"); } if (f(0i32) == 2i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "i32-break-scrutinee",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: i32): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let v = match (match (c) { 1i32 => { break; }, _ => 2i32 }) { 2i32 => 2i32, _ => 3i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(1i32) == 1i32) { log("exit"); } if (f(0i32) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "i32-continue-scrutinee",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: i32): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let s = "a string that is long enough to be on the heap for sure"; let v = match (match (c) { 1i32 => { continue; }, _ => 2i32 }) { 2i32 => 2i32, _ => 3i32 }; let u = h(s, 1i32); t = t + v; } return t * 10i32 + i; }
if (f(1i32) == 3i32) { log("exit"); } if (f(0i32) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "enum-return-position",
        r#"import std::log;
enum C { Red, Blue }
function f(c: C): i32 { return match (c) { C.Red => { return 5i32; }, _ => 2i32 }; }
if (f(C.Red) == 5i32) { log("exit"); } if (f(C.Blue) == 2i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "bool-return-position",
        r#"import std::log;
function f(b: bool): i32 { return match (b) { true => { return 5i32; }, false => 2i32 }; }
if (f(true) == 5i32) { log("exit"); } if (f(false) == 2i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "i32-return-position",
        r#"import std::log;
function f(x: i32): i32 { return match (x) { 1i32 => { return 5i32; }, _ => 2i32 }; }
if (f(1i32) == 5i32) { log("exit"); } if (f(0i32) == 2i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "enum-arm-of-another-match",
        r#"import std::log;
enum C { Red, Blue }
function f(c: C): i32 { return match (c) { C.Red => match (c) { C.Red => { return 7i32; }, _ => 8i32 }, _ => 9i32 }; }
if (f(C.Red) == 7i32) { log("exit"); } if (f(C.Blue) == 9i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "bool-arm-of-another-match",
        r#"import std::log;
function f(b: bool): i32 { return match (b) { true => match (b) { true => { return 7i32; }, false => 8i32 }, false => 9i32 }; }
if (f(true) == 7i32) { log("exit"); } if (f(false) == 9i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "i32-arm-of-another-match",
        r#"import std::log;
function f(x: i32): i32 { return match (x) { 1i32 => match (x) { 1i32 => { return 7i32; }, _ => 8i32 }, _ => 9i32 }; }
if (f(1i32) == 7i32) { log("exit"); } if (f(0i32) == 9i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "bool-break-arg",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: bool): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let v = h("a string that is long enough to be on the heap for sure", match (c) { true => { break; }, false => 2i32 }); t = t + v; } return t * 10i32 + i; }
if (f(true) == 1i32) { log("exit"); } if (f(false) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "bool-continue-arg",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: bool): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let v = h("a string that is long enough to be on the heap for sure", match (c) { true => { continue; }, false => 2i32 }); t = t + v; } return t * 10i32 + i; }
if (f(true) == 3i32) { log("exit"); } if (f(false) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "i32-break-arg",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: i32): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let v = h("a string that is long enough to be on the heap for sure", match (c) { 1i32 => { break; }, _ => 2i32 }); t = t + v; } return t * 10i32 + i; }
if (f(1i32) == 1i32) { log("exit"); } if (f(0i32) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "i32-continue-arg",
        r#"import std::log;
enum C { Red, Blue }
type S = { s: string; n: i32; };
type P = { n: i32; k: i32; };
function h(a: string, b: i32): i32 { return b; }
function h3(a: string, b: string, c: i32): i32 { return c; }
function mid(a: string, b: i32, c: string): i32 { return b; }
function mk(): P { return P { n: 1i32, k: 7i32 }; }
function f(c: i32): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 3i32) { i = i + 1i32; let v = h("a string that is long enough to be on the heap for sure", match (c) { 1i32 => { continue; }, _ => 2i32 }); t = t + v; } return t * 10i32 + i; }
if (f(1i32) == 3i32) { log("exit"); } if (f(0i32) == 63i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "record-ctor-field-staged",
        r#"import std::log;
enum C { Red, Blue }
type R = { n: i32; c: C };
function first(): i32 { return 1i32; }
function next(c: C): C { return match (c) { C.Red => C.Blue, C.Blue => C.Red }; }
function f(c: C): i32 { let r = R { n: first(), c: match (c) { C.Red => { return 5i32; }, o => next(o) } }; return r.n * 10i32; }
if (f(C.Red) == 5i32) { log("exit"); } if (f(C.Blue) == 10i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "record-rebuild-staged",
        r#"import std::log;
enum C { Red, Blue }
type R = { n: i32; c: C };
function mk(): R { return R { n: 1i32, c: C.Blue }; }
function next(c: C): C { return match (c) { C.Red => C.Blue, C.Blue => C.Red }; }
function f(c: C): i32 { let r = mk(); let q = R { ...r, c: match (c) { C.Red => { return 5i32; }, o => next(o) } }; return q.n * 10i32; }
if (f(C.Red) == 5i32) { log("exit"); } if (f(C.Blue) == 10i32) { log("flow"); }
"#,
        b"exit\nflow\n",
    ),
    (
        "payload-enum-staged-return",
        r#"import std::log;
enum S { Circle(i32), Rect(i32, i32), Empty }
function h(a: string, b: i32): i32 { return b; }
function f(s: S): i32 { return h("a string that is long enough to be on the heap for sure", match (s) { S.Circle(r) => { return r; }, _ => 0i32 }); }
if (f(S.Circle(8i32)) == 8i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "payload-enum-staged-loop-break",
        r#"import std::log;
enum S { Circle(i32), Empty }
function h(a: string, b: i32): i32 { return b; }
function f(b: S): i32 { let mut n = 0i32; while (n < 4i32) { n = n + 1i32; let v = h("a string that is long enough to be on the heap for sure", match (b) { S.Empty => { break; }, S.Circle(r) => r }); return v * 10i32 + n; } return n; }
if (f(S.Empty) == 1i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "payload-enum-staged-loop-continue",
        r#"import std::log;
enum S { Circle(i32), Empty }
function h(a: string, b: i32): i32 { return b; }
function f(b: S): i32 { let mut n = 0i32; let mut t = 0i32; while (n < 4i32) { n = n + 1i32; let v = h("a string that is long enough to be on the heap for sure", match (b) { S.Empty => { continue; }, S.Circle(r) => r }); t = t + v; } return t + n; }
if (f(S.Empty) == 4i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "payload-argument-staged-exit",
        r#"import std::log;
enum C { Red, Blue }
enum S { Circle(i32), Empty }
function h(a: S, b: i32): i32 { return b; }
function f(c: C): i32 { return h(S.Circle(1i32), match (c) { C.Red => { return 5i32; }, _ => 1i32 }); }
if (f(C.Red) == 5i32 && f(C.Blue) == 1i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "bool-argument-staged-exit",
        r#"import std::log;
enum C { Red, Blue }
function h(a: bool, b: i32): i32 { return b; }
function f(c: C): i32 { return h(true, match (c) { C.Red => { return 5i32; }, _ => 1i32 }); }
if (f(C.Red) == 5i32 && f(C.Blue) == 1i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "i32-argument-staged-exit",
        r#"import std::log;
enum C { Red, Blue }
function h(a: i32, b: i32): i32 { return b; }
function f(c: C): i32 { return h(7i32, match (c) { C.Red => { return 5i32; }, _ => 1i32 }); }
if (f(C.Red) == 5i32 && f(C.Blue) == 1i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "record-temp-arg-return",
        r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
enum C { Red, Green }
function g(a: &R, k: i32): i32 { return a.n + k; }
function f(c: C): i32 { let mut x = "first string, long enough"; append(&mut x, &" and grown"); return g(&R { s: x, n: 4i32 }, match (c) { C.Red => { return 9i32; }, C.Green => 3i32 }); }
if (f(C.Red) == 9i32 && f(C.Green) == 7i32) { log("ok"); } else { log("WRONG"); }
"#,
        b"ok\n",
    ),
    (
        "record-temp-arg-break",
        r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
enum C { Red, Green }
function g(a: &R, k: i32): i32 { return a.n + k; }
function f(c: C): i32 { let mut i = 0i32; while (i < 4i32) { i = i + 1i32; let mut x = "x string, long enough"; append(&mut x, &" and grown"); let k = g(&R { s: x, n: 4i32 }, match (c) { C.Red => { break; }, C.Green => 3i32 }); } return i; }
if (f(C.Red) == 1i32 && f(C.Green) == 4i32) { log("ok"); } else { log("WRONG"); }
"#,
        b"ok\n",
    ),
    (
        "record-temp-arg-continue",
        r#"import std::log;
import std::string::append;
type R = { s: string; n: i32; };
enum C { Red, Green }
function g(a: &R, k: i32): i32 { return a.n + k; }
function f(c: C): i32 { let mut i = 0i32; while (i < 4i32) { i = i + 1i32; let mut x = "x string, long enough"; append(&mut x, &" and grown"); let k = g(&R { s: x, n: 4i32 }, match (c) { C.Red => { continue; }, C.Green => 3i32 }); } return i; }
if (f(C.Red) == 4i32 && f(C.Green) == 4i32) { log("ok"); } else { log("WRONG"); }
"#,
        b"ok\n",
    ),
    (
        "owning-variant-staged-return",
        r#"import std::log;
import std::string::append;
enum C { Red, Blue }
enum V { Pair(string, i32), None }
function f(c: C): i32 { let mut x = "staged return text alpha"; append(&mut x, &" grown"); let v = V.Pair(x, match (c) { C.Red => { return 5i32; }, _ => 1i32 }); return 0i32; }
if (f(C.Red) == 5i32 && f(C.Blue) == 0i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "owning-variant-staged-loop-break",
        r#"import std::log;
import std::string::append;
enum C { Red, Blue }
enum V { Pair(string, i32), None }
function f(c: C): i32 { let mut n = 0i32; while (n < 4i32) { n = n + 1i32; let mut x = "staged break text alpha"; append(&mut x, &" grown"); let v = V.Pair(x, match (c) { C.Red => { break; }, _ => 2i32 }); } return n; }
if (f(C.Red) == 1i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "owning-variant-staged-loop-continue",
        r#"import std::log;
import std::string::append;
enum C { Red, Blue }
enum V { Pair(string, i32), None }
function f(c: C): i32 { let mut n = 0i32; let mut t = 0i32; while (n < 4i32) { n = n + 1i32; let mut x = "staged cont text alpha"; append(&mut x, &" grown"); let v = V.Pair(x, match (c) { C.Red => { continue; }, _ => 2i32 }); t = t + 1i32; } return t + n; }
if (f(C.Red) == 4i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "owning-variant-staged-record-field",
        r#"import std::log;
import std::string::append;
enum C { Red, Blue }
enum V { Recs { s: string; n: i32 }, None }
function f(c: C): i32 { let mut x = "staged record text alpha"; append(&mut x, &" grown"); let v = V.Recs { s: x, n: match (c) { C.Red => { return 5i32; }, _ => 1i32 } }; return 0i32; }
if (f(C.Blue) == 0i32 && f(C.Red) == 5i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "enum-take-break-holds-its-binder",
        r#"import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
function st(): V { let mut x = "break text, long enough to be on the heap for sure"; append(&mut x, &" and grown"); return V.Text(x); }
function f(): i32 { let mut i = 0i32; let mut t = 0i32; while (i < 6i32) { i = i + 1i32; match (st()) { V.Text(s) => { break; }, V.Num(q) => { t = t + 1i32; } }; } return i + t; }
if (f() == 1i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "enum-take-continue-holds-its-binder",
        r#"import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
function st(): V { let mut x = "continue text, long enough to be on the heap for sure"; append(&mut x, &" and grown"); return V.Text(x); }
function f(): i32 { let mut i = 0i32; while (i < 6i32) { i = i + 1i32; let v = if (i < 3i32) st() else V.Num(i); match (v) { V.Text(s) => { continue; }, V.Num(q) => { break; } }; } return i; }
if (f() == 3i32) { log("ok"); }
"#,
        b"ok\n",
    ),
    (
        "enum-take-return-holds-its-binder",
        r#"import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
function f(v: V): i32 { return match (v) { V.Text(s) => { log("held"); return 1i32; }, V.Num(n) => n }; }
function g(): i32 { let mut x = "take return held text, long enough to be on the heap"; append(&mut x, &" and grown"); return f(V.Text(x)); }
if (g() == 1i32) { log("ok"); }
"#,
        b"held\nok\n",
    ),
    (
        "enum-take-return-moves-its-binder",
        r#"import std::log;
import std::string::append;
enum V { Text(string), Num(i32) }
function eat(s: string): i32 { return 2i32; }
function f(v: V): i32 { return match (v) { V.Text(s) => { return eat(s); }, V.Num(n) => n }; }
function g(): i32 { let mut x = "take return moved text, long enough to be on the heap"; append(&mut x, &" and grown"); return f(V.Text(x)); }
if (g() == 2i32) { log("ok"); }
"#,
        b"ok\n",
    ),
];

#[test]
fn every_exiting_match_position_reports_zero_live_allocations() {
    for (name, source, expected) in EXIT_STAGED_ROWS {
        let workspace = Workspace::new(name);
        let entry = workspace.entry(&format!("{name}.rill"), source);
        let output = workspace.rill(&["run", "--check-allocations", &entry]);
        assert_eq!(output.status.code(), Some(0), "{name}: {}", stderr(&output));
        assert_eq!(output.stdout, expected, "{name}");
        assert_eq!(stderr(&output), "live allocations: 0\n", "{name}");
    }
}
