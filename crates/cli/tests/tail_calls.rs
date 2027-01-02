#![cfg(feature = "llvm")]

use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[expect(
    dead_code,
    reason = "shared by every cli test target, each of which uses a subset"
)]
#[path = "support/mod.rs"]
mod support;

use support::{Installation, install_runtime_archive};

struct Workspace {
    rill: PathBuf,
    work: PathBuf,
    temporary: PathBuf,
    _installation: Installation,
}

impl Workspace {
    fn new(test: &str) -> Self {
        let installation = Installation::stage(&format!("tail-{test}"));
        install_runtime_archive(&installation.root);
        let rill = installation.root.join("bin/rill");
        let work = installation.root.join("work");
        let temporary = work.join("tmp");
        fs::create_dir_all(work.join("app")).unwrap();
        std::fs::create_dir_all(&temporary).unwrap();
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

    fn rill(&self, args: &[&str]) -> Output {
        self.rill_env(&[], args)
    }

    fn rill_env(&self, env: &[(&str, &str)], args: &[&str]) -> Output {
        let mut command = Command::new(&self.rill);
        command.args(args).current_dir(&self.work);
        command.env("TMPDIR", &self.temporary);
        for &(key, value) in env {
            command.env(key, value);
        }
        let label = format!("rill {}", args.join(" "));
        rill_test_support::run_staged_in_own_group(
            &mut command,
            &label,
            rill_test_support::PROGRAM_TIME_LIMIT,
        )
        .expect("run a staged executable")
    }

    fn build(&self, name: &str, source: &Path) -> PathBuf {
        let executable = self.work.join(name);
        let built = self.rill(&[
            "build",
            "--stack-size",
            "64KiB",
            source.to_str().unwrap(),
            "-o",
            executable.to_str().unwrap(),
        ]);
        assert_eq!(
            built.status.code(),
            Some(0),
            "{name}: build failed: {}",
            stderr(&built)
        );
        executable
    }

    fn run(&self, executable: &Path) -> Output {
        let mut command = Command::new(executable);
        command.current_dir(&self.work);
        let label = executable
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("program")
            .to_owned();
        rill_test_support::run_staged_in_own_group(
            &mut command,
            &label,
            rill_test_support::PROGRAM_TIME_LIMIT,
        )
        .expect("run the built executable")
    }
}

fn ui_tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/ui/tail_calls")
}

fn deep_tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/deep")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

const ELIGIBLE: &[&str] = &[
    "eligible_aggregate",
    "eligible_binder_passed_on",
    "eligible_binder_record",
    "eligible_bool_and",
    "eligible_call_opt_opt",
    "eligible_call_two_same_fields",
    "eligible_field_from_ref",
    "eligible_forward_let",
    "eligible_generic",
    "eligible_if_else",
    "eligible_if_expr",
    "eligible_literal_arg",
    "eligible_many_params",
    "eligible_match",
    "eligible_mut_string",
    "eligible_nested",
    "eligible_option_binder",
    "eligible_option_forward",
    "eligible_option_none",
    "eligible_option_some",
    "eligible_option_tail_call",
    "eligible_record_call_result",
    "eligible_record_field_write",
    "eligible_record_fields",
    "eligible_record_forward",
    "eligible_record_literal",
    "eligible_record_rebuild",
    "eligible_record_sum",
    "eligible_record_swap",
    "eligible_scalars",
    "eligible_string_move",
    "eligible_string_rebuild_let",
    "eligible_string_take",
    "eligible_strings",
    "eligible_swap_args",
    "eligible_variant_forward",
    "eligible_variant_match",
    "eligible_variant_unit",
    "eligible_views",
    "eligible_void",
    "eligible_void_return",
    "eligible_while",
];

const INELIGIBLE: &[&str] = &[
    "ineligible_after_call",
    "ineligible_borrow_local",
    "ineligible_borrow_local_record",
    "ineligible_call_then_return",
    "ineligible_generic_two",
    "ineligible_loop_work",
    "ineligible_owned_local",
    "ineligible_owned_alive_record",
    "ineligible_string_alive_after",
    "ineligible_string_new_built",
    "ineligible_string_new_call",
    "ineligible_string_owned_new",
    "ineligible_unmoved_param",
];

#[test]
fn deep_self_calls_finish_on_64kib_stack() {
    let workspace = Workspace::new("deep");
    for name in ELIGIBLE {
        let source = ui_tree().join(format!("{name}.rill"));
        let expected = fs::read_to_string(ui_tree().join(format!("{name}.run.stdout")))
            .unwrap_or_else(|error| panic!("{name}: no recorded output: {error}"));
        let executable = workspace.build(name, &source);
        let output = workspace.run(&executable);
        assert_eq!(output.status.code(), Some(0), "{name}: {}", stderr(&output));
        assert_eq!(stdout(&output), expected, "{name}");
        assert!(stderr(&output).is_empty(), "{name}: {}", stderr(&output));
    }
}

#[test]
fn ineligible_form_overflows_at_depth() {
    let workspace = Workspace::new("overflow");
    for name in INELIGIBLE {
        let source = deep_tree().join(format!("{name}.rill"));
        let executable = workspace.build(name, &source);
        let output = workspace.run(&executable);
        assert_eq!(
            output.status.signal(),
            Some(libc::SIGABRT),
            "{name}: expected SIGABRT, got {:?} status {:?}",
            output.status.signal(),
            output.status
        );
        assert_eq!(
            stderr(&output),
            "fatal: stack overflow: the program's stack is 65536 bytes\n",
            "{name}: {output:?}"
        );
        assert!(
            output.stdout.is_empty(),
            "{name}: the program finished its output: {:?}",
            stdout(&output)
        );
    }
}

fn rill_stems(directory: &Path, prefix: Option<&str>) -> Vec<String> {
    let mut stems: Vec<String> = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("reading {}: {error}", directory.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "rill")
        })
        .filter_map(|path| {
            let stem = path.file_stem()?.to_str()?.to_owned();
            match prefix {
                Some(prefix) if stem.starts_with(prefix) => Some(stem),
                None => Some(stem),
                _ => None,
            }
        })
        .collect();
    stems.sort_unstable();
    stems
}

#[test]
fn the_lists_match_their_directories() {
    let mut eligible: Vec<&str> = ELIGIBLE.to_vec();
    eligible.sort_unstable();
    assert_eq!(eligible, rill_stems(&ui_tree(), Some("eligible_")));

    let mut ineligible: Vec<&str> = INELIGIBLE.to_vec();
    ineligible.sort_unstable();
    assert_eq!(ineligible, rill_stems(&deep_tree(), None));
}

const TEN_MILLION: &str = "function count(n: i32, acc: i32): i32 { if (n == 0i32) { return acc; } else { return count(n - 1i32, acc + 1i32); } }\nexpect count(10000000, 0) == 10000000;\n";

#[test]
fn an_expectation_of_ten_million_self_calls_passes_under_rill_test() {
    let workspace = Workspace::new("ten-million");
    let entry = workspace.entry("count.rill", TEN_MILLION);
    for size in [None, Some("64KiB")] {
        let mut args: Vec<&str> = vec!["test"];
        if let Some(size) = size {
            args.extend(["--stack-size", size]);
        }
        args.push(&entry);
        let output = workspace.rill(&args);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{size:?}: {}",
            stderr(&output)
        );
        assert!(stderr(&output).contains("1 passed"), "{size:?}");
    }
}

#[test]
fn an_eligible_program_finishes_through_rill_run_on_64kib() {
    let workspace = Workspace::new("run-64kib");
    let name = "eligible_if_else";
    let source = ui_tree().join(format!("{name}.rill"));
    let expected = fs::read_to_string(ui_tree().join(format!("{name}.run.stdout")))
        .unwrap_or_else(|error| panic!("{name}: no recorded output: {error}"));
    let output = workspace.rill(&["run", "--stack-size", "64KiB", source.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{name}: {}", stderr(&output));
    assert_eq!(stdout(&output), expected, "{name}");
    assert!(stderr(&output).is_empty(), "{name}: {}", stderr(&output));
}

#[test]
fn string_owning_eligible_programs_leave_no_live_allocation() {
    let workspace = Workspace::new("allocations");
    for name in [
        "eligible_strings",
        "eligible_mut_string",
        "eligible_generic",
        "eligible_many_params",
        "eligible_aggregate",
        "eligible_string_move",
        "eligible_string_rebuild_let",
        "eligible_string_take",
    ] {
        let source = ui_tree().join(format!("{name}.rill"));
        let expected = fs::read_to_string(ui_tree().join(format!("{name}.run.stdout")))
            .unwrap_or_else(|error| panic!("{name}: no recorded output: {error}"));
        let output = workspace.rill_env(
            &[("MallocScribble", "1"), ("MallocGuardEdges", "1")],
            &[
                "run",
                "--stack-size",
                "64KiB",
                "--check-allocations",
                source.to_str().unwrap(),
            ],
        );
        assert_eq!(output.status.code(), Some(0), "{name}: {}", stderr(&output));
        assert_eq!(stdout(&output), expected, "{name}");
        assert_eq!(
            stderr(&output),
            "live allocations: 0\n",
            "{name}: {}",
            stderr(&output)
        );
    }
}

#[test]
fn string_owning_ordinary_programs_leave_no_live_allocation() {
    let workspace = Workspace::new("ordinary-allocations");
    for name in [
        "ordinary_string_new_call",
        "ordinary_string_new_built",
        "ordinary_string_owned_new",
        "ordinary_string_alive_after",
    ] {
        let source = ui_tree().join(format!("{name}.rill"));
        let expected = fs::read_to_string(ui_tree().join(format!("{name}.run.stdout")))
            .unwrap_or_else(|error| panic!("{name}: no recorded output: {error}"));
        let output = workspace.rill_env(
            &[("MallocScribble", "1"), ("MallocGuardEdges", "1")],
            &["run", "--check-allocations", source.to_str().unwrap()],
        );
        assert_eq!(output.status.code(), Some(0), "{name}: {}", stderr(&output));
        assert_eq!(stdout(&output), expected, "{name}");
        assert_eq!(
            stderr(&output),
            "live allocations: 0\n",
            "{name}: {}",
            stderr(&output)
        );
    }
}
