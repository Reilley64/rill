#![cfg(feature = "llvm")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

#[path = "support/mod.rs"]
mod support;

use support::{Installation, TARGET};

struct Workspace {
    rill: PathBuf,
    work: PathBuf,
    temporary: PathBuf,
    _installation: Installation,
}

impl Workspace {
    fn new(test: &str) -> Self {
        let installation = Installation::stage(&format!("rows-{test}"));
        install_runtime_archive(&installation.root);
        let rill = installation.root.join("bin/rill");
        let work = installation.root.join("work");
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

    fn rill(&self, args: &[&str]) -> Output {
        let mut command = Command::new(&self.rill);
        command.args(args).current_dir(&self.work);
        command.env("TMPDIR", &self.temporary);
        rill_test_support::run_staged(&mut command).expect("run a staged executable")
    }
}

fn runtime_archive(feature: Option<&'static str>) -> &'static Path {
    static PRODUCT: OnceLock<PathBuf> = OnceLock::new();
    static CHECKING: OnceLock<PathBuf> = OnceLock::new();
    static TEST: OnceLock<PathBuf> = OnceLock::new();
    let archive = match feature {
        None => &PRODUCT,
        Some("checking") => &CHECKING,
        Some(_) => &TEST,
    };
    archive.get_or_init(|| {
        let executable = std::env::current_exe().expect("test executable path");
        let profile_directory = executable
            .parent()
            .and_then(Path::parent)
            .expect("profile directory above deps");
        let mut target_directory = profile_directory
            .parent()
            .expect("target directory")
            .to_path_buf();
        let mut built = profile_directory.to_path_buf();
        let mut build = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        build.args(["build", "--locked", "-p", "rill-runtime"]);
        if let Some(feature) = feature {
            build.args(["--features", feature]);
            target_directory.push(format!("{feature}-runtime"));
            built = target_directory.join(profile_directory.file_name().unwrap());
        }
        build
            .arg("--target-dir")
            .arg(&target_directory)
            .current_dir(env!("CARGO_MANIFEST_DIR"));
        match profile_directory.file_name().and_then(|name| name.to_str()) {
            Some("debug") => {}
            Some(name) => {
                build.args(["--profile", name]);
            }
            None => panic!("profile directory has no name"),
        }
        assert!(
            build
                .status()
                .expect("cargo build of the runtime")
                .success(),
            "cargo build of the runtime failed"
        );
        built.join("librill_runtime.a")
    })
}

fn install_runtime_archive(root: &Path) {
    let directory = root.join("lib/rill/runtime").join(TARGET);
    fs::copy(runtime_archive(None), directory.join("librill_runtime.a")).unwrap();
    fs::copy(
        runtime_archive(Some("checking")),
        directory.join("librill_runtime_checking.a"),
    )
    .unwrap();
    fs::copy(
        runtime_archive(Some("test-entry")),
        directory.join("librill_runtime_test.a"),
    )
    .unwrap();
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_runs_clean(workspace: &Workspace, name: &str, source: &str) {
    let entry = workspace.entry(&format!("{name}.rill"), source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "{source}{}", stderr(&output));
    assert_eq!(output.stdout, b"computed\n", "{source}{output:?}");
    assert!(output.stderr.is_empty(), "{source}{}", stderr(&output));
}

fn assert_traps(workspace: &Workspace, name: &str, source: &str, text: &str) {
    let entry = workspace.entry(&format!("{name}.rill"), source);
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(
        output.status.code(),
        Some(101),
        "{source}{}",
        stderr(&output)
    );
    assert!(output.stdout.is_empty(), "{source}{output:?}");
    assert_eq!(
        stderr(&output),
        format!("panic: {text}\n"),
        "{source}{}",
        stderr(&output)
    );
}

fn assert_traps_under_rill_test(workspace: &Workspace, name: &str, source: &str, text: &str) {
    let entry = workspace.entry(&format!("{name}.rill"), source);
    let output = workspace.rill(&["test", &entry]);
    assert_eq!(output.status.code(), Some(1), "{source}{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{source}{output:?}");
    let report = stderr(&output);
    assert!(report.starts_with(&format!("panic: {text}\n")), "{report}");
    assert!(report.contains("ended early"), "{report}");
}

fn assert_expectations_pass(workspace: &Workspace, name: &str, source: &str) {
    let entry = workspace.entry(&format!("{name}.rill"), source);
    let identity = workspace.identity(&entry);
    let output = workspace.rill(&["test", &entry]);
    assert_eq!(output.status.code(), Some(0), "{source}{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{source}{output:?}");
    let expectations = source
        .lines()
        .filter(|line| line.starts_with("expect "))
        .count();
    let mut report = String::new();
    for line in 1..=source.lines().count() {
        if source
            .lines()
            .nth(line - 1)
            .is_some_and(|line| line.starts_with("expect "))
        {
            report.push_str(&format!("{identity}:{line}:8: pass\n"));
        }
    }
    report.push_str(&format!(
        "rill: {expectations} discovered, {expectations} evaluated, {expectations} passed, 0 failed\n"
    ));
    assert_eq!(stderr(&output), report, "{source}");
}

const ID: &str = "function id(x: i32): i32 { return x; }\n";

#[test]
fn ar01_addition_admits_local_literal_call_and_nested_operands() {
    let workspace = Workspace::new("ar01");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{ID}import std::log;\nlet a = 1i32;\nlet b = 2i32;\nlet c = a + b;\nlet d = c + 10i32;\nlet e = id(7) + id(2);\nlet f = (a + b) + c;\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction sum(a: i32, b: i32): i32 {{ return a + id(1) + (a + b); }}\nlet r = sum(3, 4);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("{ID}expect id(7) + id(2) == 9;\nexpect (1i32 + 2i32) + id(4) == 7;\n"),
    );
}

#[test]
fn ar02_subtraction_admits_local_literal_call_and_nested_operands() {
    let workspace = Workspace::new("ar02");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{ID}import std::log;\nlet a = 7i32;\nlet b = 2i32;\nlet c = a - b;\nlet d = c - 3i32;\nlet e = id(7) - id(2);\nlet f = (a - b) - c;\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction take(a: i32, b: i32): i32 {{ return a - id(1) - (a - b); }}\nlet r = take(9, 4);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("{ID}expect id(7) - id(2) == 5;\nexpect (9i32 - 4i32) - id(1) == 4;\n"),
    );
}

#[test]
fn ar03_multiplication_admits_any_operands() {
    let workspace = Workspace::new("ar03");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{ID}import std::log;\nlet a = 3i32;\nlet b = 4i32;\nlet c = a * b;\nlet d = c * 2i32;\nlet e = id(3) * id(4);\nlet f = (a * b) * c;\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction product(a: i32, b: i32): i32 {{ return a * id(2) * (a * b); }}\nlet r = product(3, 4);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("{ID}expect id(3) * id(4) == 12;\nexpect (2i32 * 3i32) * id(2) == 12;\n"),
    );
}

#[test]
fn ar04_division_truncates_toward_zero() {
    let workspace = Workspace::new("ar04");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{ID}import std::log;\nlet a = 7i32;\nlet b = 2i32;\nlet c = a / b;\nlet d = -a / b;\nlet e = id(7) / id(2);\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction half(a: i32): i32 {{ return a / id(2); }}\nlet r = half(-7);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!(
            "{ID}expect 7i32 / 2i32 == 3i32;\nexpect -7i32 / 2i32 == -3i32;\nexpect id(7) / id(2) == 3i32;\n"
        ),
    );
}

#[test]
fn ar05_remainder_takes_the_dividend_sign() {
    let workspace = Workspace::new("ar05");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{ID}import std::log;\nlet a = 7i32;\nlet b = 2i32;\nlet c = a % b;\nlet d = -a % b;\nlet e = a % -b;\nlet f = id(7) % id(2);\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction rest(a: i32, b: i32): i32 {{ return a % id(2) % (a % b); }}\nlet r = rest(-7, 2);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!(
            "{ID}expect 7i32 % 2i32 == 1i32;\nexpect -7i32 % 2i32 == -1i32;\nexpect id(7) % id(2) == 1i32;\n"
        ),
    );
}

#[test]
fn ar06_unary_negation_admits_local_literal_call_and_nested_operands() {
    let workspace = Workspace::new("ar06");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{ID}import std::log;\nlet a = 5i32;\nlet b = -a;\nlet c = -id(3);\nlet d = -(-a);\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction flip(a: i32): i32 {{ return -a - id(1); }}\nlet r = flip(4);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("{ID}expect -id(7) == 0i32 - 7i32;\nexpect -(-id(7)) == 7i32;\n"),
    );
}

#[test]
fn cm01_equality_with_arithmetic_operands_checks_true_and_false_cases() {
    let workspace = Workspace::new("cm01");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{ID}import std::log;\nlet a = 1i32;\nlet b = 2i32;\nlet c = a + b;\nlet ok = a + b == c;\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction eq(left: i32, right: i32): bool {{ return left + right == 3i32; }}\nlet ok = eq(id(1), 2i32);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("{ID}expect id(1) + 1i32 == 2i32;\nexpect id(7) + id(2) == 9i32;\n"),
    );
    let false_source = format!("{ID}expect id(1) + 1i32 == 3i32;\n");
    let entry = workspace.entry("false.rill", &false_source);
    let identity = workspace.identity(&entry);
    let output = workspace.rill(&["test", &entry]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "{false_source}{}",
        stderr(&output)
    );
    assert!(output.stdout.is_empty(), "{false_source}{output:?}");
    assert_eq!(
        stderr(&output),
        format!(
            "{identity}:2:8: fail: id(1) + 1i32 == 3i32\n  left 2, right 3\nrill: 1 discovered, 1 evaluated, 0 passed, 1 failed\n"
        ),
        "{false_source}"
    );
}

fn assert_failed_expectation(workspace: &Workspace, name: &str, source: &str) {
    let entry = workspace.entry(&format!("{name}.rill"), source);
    let identity = workspace.identity(&entry);
    let output = workspace.rill(&["test", &entry]);
    assert_eq!(output.status.code(), Some(1), "{source}{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{source}{output:?}");
    let line = source.lines().position(|line| line.starts_with("expect ")).unwrap() + 1;
    let expression = source
        .lines()
        .nth(line - 1)
        .unwrap()
        .trim_start_matches("expect ")
        .trim_end_matches(';');
    let report = format!(
        "{identity}:{line}:8: fail: {expression}\nrill: 1 discovered, 1 evaluated, 0 passed, 1 failed\n"
    );
    assert_eq!(stderr(&output), report, "{source}");
}

#[test]
fn cm02_i32_inequality_checks_true_and_false_cases() {
    let workspace = Workspace::new("cm02");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{ID}import std::log;\nlet a = 1i32;\nlet b = 2i32;\nlet ne = a != b;\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction neq(left: i32, right: i32): bool {{ return left != right; }}\nlet ok = neq(id(1), 2i32);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("{ID}expect id(1) != 2i32;\n"),
    );
    assert_failed_expectation(
        &workspace,
        "false",
        &format!("{ID}expect id(1) != 1i32;\n"),
    );
}

#[test]
fn cm03_i32_less_checks_true_and_false_cases() {
    let workspace = Workspace::new("cm03");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{ID}import std::log;\nlet a = 1i32;\nlet b = 2i32;\nlet lt = a < b;\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction less(left: i32, right: i32): bool {{ return left < right; }}\nlet ok = less(id(1), 2i32);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("{ID}expect id(1) < 2i32;\n"),
    );
    assert_failed_expectation(
        &workspace,
        "false",
        &format!("{ID}expect id(2) < 1i32;\n"),
    );
}

#[test]
fn cm04_i32_less_equal_checks_true_and_false_cases() {
    let workspace = Workspace::new("cm04");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{ID}import std::log;\nlet a = 2i32;\nlet b = 2i32;\nlet le = a <= b;\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction not_less(left: i32, right: i32): bool {{ return left <= right; }}\nlet ok = not_less(id(1), 2i32);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("{ID}expect id(2) <= 2i32;\n"),
    );
    assert_failed_expectation(
        &workspace,
        "false",
        &format!("{ID}expect id(3) <= 2i32;\n"),
    );
}

#[test]
fn cm05_i32_greater_checks_true_and_false_cases() {
    let workspace = Workspace::new("cm05");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{ID}import std::log;\nlet a = 3i32;\nlet b = 2i32;\nlet gt = a > b;\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction more(left: i32, right: i32): bool {{ return left > right; }}\nlet ok = more(id(3), 2i32);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("{ID}expect id(3) > 2i32;\n"),
    );
    assert_failed_expectation(
        &workspace,
        "false",
        &format!("{ID}expect id(1) > 2i32;\n"),
    );
}

#[test]
fn cm06_i32_greater_equal_checks_true_and_false_cases() {
    let workspace = Workspace::new("cm06");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{ID}import std::log;\nlet a = 3i32;\nlet b = 3i32;\nlet ge = a >= b;\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction at_least(left: i32, right: i32): bool {{ return left >= right; }}\nlet ok = at_least(id(3), 2i32);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("{ID}expect id(3) >= 2i32;\n"),
    );
    assert_failed_expectation(
        &workspace,
        "false",
        &format!("{ID}expect id(2) >= 3i32;\n"),
    );
}

#[test]
fn cm07_bool_equality_checks_true_and_false_cases() {
    let workspace = Workspace::new("cm07");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "import std::log;\nlet x: bool = true;\nlet y: bool = false;\nlet eq = x == y;\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "import std::log;\nfunction same(a: bool, b: bool): bool {{ return a == b; }}\nlet ok = same(true, false);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("expect true == true;\n"),
    );
    assert_failed_expectation(
        &workspace,
        "false",
        &format!("expect true == false;\n"),
    );
}

#[test]
fn cm08_bool_inequality_checks_true_and_false_cases() {
    let workspace = Workspace::new("cm08");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "import std::log;\nlet x: bool = true;\nlet y: bool = false;\nlet ne = x != y;\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "import std::log;\nfunction differs(a: bool, b: bool): bool {{ return a != b; }}\nlet ok = differs(true, false);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!("expect true != false;\n"),
    );
    assert_failed_expectation(
        &workspace,
        "false",
        &format!("expect true != true;\n"),
    );
}

#[test]
fn lt01_negated_literal_as_value_and_argument() {
    let workspace = Workspace::new("lt01");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{ID}import std::log;\nlet a = -1i32;\nlet b = id(-5);\nlet c = a + b;\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction negative(a: i32): i32 {{ return -a; }}\nlet r = negative(6);\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!(
            "{ID}function add(a: i32, b: i32): i32 {{ return a + b; }}\nexpect id(-1) + 1i32 == 0;\nexpect add(-1, 1) == 0;\n"
        ),
    );
}

#[test]
fn lt02_minimum_literal_and_grouped_form() {
    let workspace = Workspace::new("lt02");
    assert_runs_clean(
        &workspace,
        "startup",
        &format!(
            "{ID}import std::log;\nlet a = -2147483648i32;\nlet b = -2_147_483_648i32;\nlet c = -(2147483648i32);\nlet d = a + 1i32;\nlog(\"computed\");\n"
        ),
    );
    assert_runs_clean(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction lowest(): i32 {{ return -2147483648i32; }}\nlet r = lowest();\nlog(\"computed\");\n"
        ),
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        &format!(
            "{ID}expect -2147483648i32 + 1i32 == -2147483647i32;\nexpect -2_147_483_648i32 + 1i32 == -2147483647i32;\n"
        ),
    );
}

#[test]
fn lt03_double_negation_of_the_minimum_panics_when_evaluated() {
    let workspace = Workspace::new("lt03");
    assert_traps(
        &workspace,
        "startup",
        "import std::log;\nlet a = -(-2147483648i32);\nlog(\"unreached\");\n",
        "attempt to negate with overflow",
    );
    assert_traps(
        &workspace,
        "function",
        &format!(
            "{ID}import std::log;\nfunction flip(): i32 {{ return -(-2147483648i32); }}\nlet r = flip();\nlog(\"unreached\");\n"
        ),
        "attempt to negate with overflow",
    );
}

#[test]
fn tp01_add_overflow_exits_101_with_its_exact_text() {
    let workspace = Workspace::new("tp01");
    assert_traps(
        &workspace,
        "startup",
        "let v = 2147483647i32 + 1i32;\n",
        "attempt to add with overflow",
    );
    assert_traps(
        &workspace,
        "function",
        "function over(): i32 { return 2147483647i32 + 1i32; }\nlet r = over();\n",
        "attempt to add with overflow",
    );
    assert_traps_under_rill_test(
        &workspace,
        "expectation",
        "expect 2147483647i32 + 1i32 == 0;\n",
        "attempt to add with overflow",
    );
}
#[test]
fn tp02_subtract_overflow_exits_101_with_its_exact_text() {
    let workspace = Workspace::new("tp02");
    assert_traps(
        &workspace,
        "startup",
        "let v = -2147483648i32 - 1i32;\n",
        "attempt to subtract with overflow",
    );
    assert_traps(
        &workspace,
        "function",
        "function over(a: i32): i32 { return a - 1i32; }\nlet r = over(-2147483648i32);\n",
        "attempt to subtract with overflow",
    );
    assert_traps_under_rill_test(
        &workspace,
        "expectation",
        "expect -2147483648i32 - 1i32 == 0;\n",
        "attempt to subtract with overflow",
    );
}
#[test]
fn tp03_multiply_overflow_exits_101_with_its_exact_text() {
    let workspace = Workspace::new("tp03");
    assert_traps(
        &workspace,
        "startup",
        "let v = 2147483647i32 * 2i32;\n",
        "attempt to multiply with overflow",
    );
    assert_traps(
        &workspace,
        "function",
        "function over(a: i32): i32 { return a * 2i32; }\nlet r = over(2147483647i32);\n",
        "attempt to multiply with overflow",
    );
    assert_traps_under_rill_test(
        &workspace,
        "expectation",
        "expect 2147483647i32 * 2i32 == 0;\n",
        "attempt to multiply with overflow",
    );
}
#[test]
fn tp04_divide_by_zero_exits_101_with_its_exact_text() {
    let workspace = Workspace::new("tp04");
    assert_traps(
        &workspace,
        "startup",
        "let v = 1i32 / 0i32;\n",
        "attempt to divide by zero",
    );
    assert_traps(
        &workspace,
        "function",
        "function over(a: i32, b: i32): i32 { return a / b; }\nlet r = over(1, 0);\n",
        "attempt to divide by zero",
    );
    assert_traps_under_rill_test(
        &workspace,
        "expectation",
        "expect 1i32 / 0i32 == 0;\n",
        "attempt to divide by zero",
    );
}
#[test]
fn tp05_remainder_by_zero_exits_101_with_its_exact_text() {
    let workspace = Workspace::new("tp05");
    assert_traps(
        &workspace,
        "startup",
        "let v = 1i32 % 0i32;\n",
        "attempt to calculate the remainder with a divisor of zero",
    );
    assert_traps(
        &workspace,
        "function",
        "function over(a: i32, b: i32): i32 { return a % b; }\nlet r = over(1, 0);\n",
        "attempt to calculate the remainder with a divisor of zero",
    );
    assert_traps_under_rill_test(
        &workspace,
        "expectation",
        "expect 1i32 % 0i32 == 0;\n",
        "attempt to calculate the remainder with a divisor of zero",
    );
}
#[test]
fn tp06_minimum_over_negative_one_exits_101_with_its_exact_text() {
    let workspace = Workspace::new("tp06");
    assert_traps(
        &workspace,
        "startup",
        "let v = -2147483648i32 / -1i32;\n",
        "attempt to divide with overflow",
    );
    assert_traps(
        &workspace,
        "locals",
        "let m = -2147483648i32;\nlet n = -1i32;\nlet v = m / n;\n",
        "attempt to divide with overflow",
    );
    assert_traps(
        &workspace,
        "function",
        "function over(a: i32, b: i32): i32 { return a / b; }\nlet r = over(-2147483648i32, -1);\n",
        "attempt to divide with overflow",
    );
    assert_traps_under_rill_test(
        &workspace,
        "expectation",
        "expect -2147483648i32 / -1i32 == 0;\n",
        "attempt to divide with overflow",
    );
}
#[test]
fn tp07_minimum_modulo_negative_one_exits_101_with_its_exact_text() {
    let workspace = Workspace::new("tp07");
    assert_traps(
        &workspace,
        "startup",
        "let v = -2147483648i32 % -1i32;\n",
        "attempt to calculate the remainder with overflow",
    );
    assert_traps(
        &workspace,
        "locals",
        "let m = -2147483648i32;\nlet n = -1i32;\nlet v = m % n;\n",
        "attempt to calculate the remainder with overflow",
    );
    assert_traps(
        &workspace,
        "function",
        "function over(a: i32, b: i32): i32 { return a % b; }\nlet r = over(-2147483648i32, -1);\n",
        "attempt to calculate the remainder with overflow",
    );
    assert_traps_under_rill_test(
        &workspace,
        "expectation",
        "expect -2147483648i32 % -1i32 == 0;\n",
        "attempt to calculate the remainder with overflow",
    );
}
#[test]
fn tp08_negation_of_the_minimum_exits_101_with_its_exact_text() {
    let workspace = Workspace::new("tp08");
    assert_traps(
        &workspace,
        "startup",
        "let m = -2147483648i32;\nlet n = -m;\n",
        "attempt to negate with overflow",
    );
    assert_traps(
        &workspace,
        "function",
        "function flip(a: i32): i32 { return -a; }\nlet r = flip(-2147483648i32);\n",
        "attempt to negate with overflow",
    );
    assert_traps_under_rill_test(
        &workspace,
        "expectation",
        "function flip(a: i32): i32 { return -a; }\nexpect flip(-2147483648i32) == 0;\n",
        "attempt to negate with overflow",
    );
}

#[test]
fn tp11_an_unused_trap_still_fires_after_an_earlier_effect() {
    let workspace = Workspace::new("tp11");
    let entry = workspace.entry(
        "unused.rill",
        "import std::log;\nlog(\"before\");\nlet unused = -2147483648i32 - 1i32;\nlog(\"unreached\");\n",
    );
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(101), "{}", stderr(&output));
    assert_eq!(output.stdout, b"before\n", "{output:?}");
    assert_eq!(
        stderr(&output),
        "panic: attempt to subtract with overflow\n",
        "{}",
        stderr(&output)
    );
}

#[test]
fn tp12_a_trap_inside_an_expectation_ends_the_run_early() {
    let workspace = Workspace::new("tp12");
    let source = "function id(x: i32): i32 { return x; }\nexpect id(1) + 0i32 == 1;\nexpect -2147483648i32 - 1i32 == 0;\nexpect true;\n";
    let entry = workspace.entry("main.rill", source);
    let identity = workspace.identity(&entry);
    let output = workspace.rill(&["test", &entry]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{output:?}");
    let report = stderr(&output);
    assert!(
        report.starts_with("panic: attempt to subtract with overflow\n"),
        "{report}"
    );
    assert!(
        report.contains(&format!("{identity}:2:8: pass")),
        "{report}"
    );
    assert!(report.contains("ended early"), "{report}");
    assert!(report.contains(&format!("{identity}:3:8")), "{report}");
    assert!(
        report.contains("-2147483648i32 - 1i32 == 0"),
        "the first expectation without a record is named: {report}"
    );
    for outcome in ["pass", "fail"] {
        assert!(
            !report.contains(&format!("{identity}:3:8: {outcome}")),
            "{identity}:3:8 has a record: {report}"
        );
    }
    assert!(
        !report.contains(&format!("{identity}:4:8")),
        "the expectation after the trap is not reached: {report}"
    );
    assert!(
        report.contains("rill: 3 discovered, 1 evaluated, 1 passed, 0 failed\n"),
        "{report}"
    );
}

#[test]
fn lc01_immutable_i32_and_bool_locals_run() {
    let workspace = Workspace::new("lc01");
    assert_traps(
        &workspace,
        "startup",
        "function idb(t: bool): bool { return t; }\nimport std::log;\nlet x = 1i32;\nlet t = true;\nlet r = idb(t);\nlet z = 1i32 / (x - 1i32);\nlog(\"computed\");\n",
        "attempt to divide by zero",
    );
    assert_traps(
        &workspace,
        "function",
        "function f(): i32 { let x = 1i32; return x; }\nlet z = 1i32 / (f() - 1i32);\n",
        "attempt to divide by zero",
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        "function f(): i32 { let x = 1i32; return x; }\nfunction g(): bool { let t = true; return t; }\nexpect f() == 1;\nexpect g();\n",
    );
}

#[test]
fn lc02_let_mut_and_assignment_on_an_i32_local() {
    let workspace = Workspace::new("lc02");
    assert_traps(
        &workspace,
        "startup",
        "import std::log;\nlet mut a = 1i32;\na = 2i32;\nlet z = 1i32 / (a - 2i32);\nlog(\"computed\");\n",
        "attempt to divide by zero",
    );
    assert_traps(
        &workspace,
        "function",
        "import std::log;\nfunction f(): i32 { let mut a = 1i32; a = 2i32; return a; }\nlet z = 1i32 / (f() - 2i32);\nlog(\"computed\");\n",
        "attempt to divide by zero",
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        "function f(): i32 { let mut a = 1i32; a = 2i32; return a; }\nexpect f() == 2;\n",
    );
}

#[test]
fn lc03_assignment_on_a_bool_local() {
    let workspace = Workspace::new("lc03");
    assert_runs_clean(
        &workspace,
        "startup",
        "import std::log;\nlet mut b = false;\nb = true;\nlog(\"computed\");\n",
    );
    assert_runs_clean(
        &workspace,
        "function",
        "import std::log;\nfunction f(): bool { let mut b = false; b = true; return b; }\nlet r = f();\nlog(\"computed\");\n",
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        "function f(): bool { let mut b = false; b = true; return b; }\nexpect f();\n",
    );
}

#[test]
fn lc04_addition_assignment_admits_any_right_side() {
    let workspace = Workspace::new("lc04");
    assert_traps(
        &workspace,
        "startup",
        "function id(x: i32): i32 { return x; }\nimport std::log;\nlet mut a = 1i32;\na += id(2);\nlet z = 1i32 / (a - 3i32);\nlog(\"computed\");\n",
        "attempt to divide by zero",
    );
    let entry = workspace.entry(
        "once.rill",
        "import std::log;\nfunction note(): i32 { log(\"n\"); return 2i32; }\nlet mut a = 1i32;\na += note();\nlog(\"done\");\n",
    );
    let output = workspace.rill(&["run", &entry]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, b"n\ndone\n", "{output:?}");
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
    assert_traps(
        &workspace,
        "function",
        "function id(x: i32): i32 { return x; }\nimport std::log;\nfunction f(): i32 { let mut a = 1i32; a += id(2); return a; }\nlet z = 1i32 / (f() - 3i32);\nlog(\"computed\");\n",
        "attempt to divide by zero",
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        "function id(x: i32): i32 { return x; }\nfunction f(): i32 { let mut a = 1i32; a += id(2); return a; }\nexpect f() == 3;\n",
    );
}

#[test]
fn lc05_subtraction_assignment_admits_any_right_side() {
    let workspace = Workspace::new("lc05");
    assert_traps(
        &workspace,
        "startup",
        "function id(x: i32): i32 { return x; }\nimport std::log;\nlet mut a = 5i32;\na -= (id(2) + 1i32);\nlet z = 1i32 / (a - 2i32);\nlog(\"computed\");\n",
        "attempt to divide by zero",
    );
    assert_traps(
        &workspace,
        "function",
        "function id(x: i32): i32 { return x; }\nimport std::log;\nfunction f(): i32 { let mut a = 5i32; a -= (id(2) + 1i32); return a; }\nlet z = 1i32 / (f() - 2i32);\nlog(\"computed\");\n",
        "attempt to divide by zero",
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        "function id(x: i32): i32 { return x; }\nfunction f(): i32 { let mut a = 5i32; a -= (id(2) + 1i32); return a; }\nexpect f() == 2;\n",
    );
}

#[test]
fn lc06_multiplication_assignment_admits_any_right_side() {
    let workspace = Workspace::new("lc06");
    assert_traps(
        &workspace,
        "startup",
        "import std::log;\nlet mut a = 3i32;\na *= a;\nlet z = 1i32 / (a - 9i32);\nlog(\"computed\");\n",
        "attempt to divide by zero",
    );
    assert_traps(
        &workspace,
        "function",
        "import std::log;\nfunction f(): i32 { let mut a = 3i32; a *= a; return a; }\nlet z = 1i32 / (f() - 9i32);\nlog(\"computed\");\n",
        "attempt to divide by zero",
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        "function f(): i32 { let mut a = 3i32; a *= a; return a; }\nexpect f() == 9;\n",
    );
}

#[test]
fn lc07_division_assignment_admits_any_right_side() {
    let workspace = Workspace::new("lc07");
    assert_traps(
        &workspace,
        "startup",
        "import std::log;\nlet mut a = 12i32;\na /= 4i32;\nlet z = 1i32 / (a - 3i32);\nlog(\"computed\");\n",
        "attempt to divide by zero",
    );
    assert_traps(
        &workspace,
        "function",
        "import std::log;\nfunction f(): i32 { let mut a = 12i32; a /= 4i32; return a; }\nlet z = 1i32 / (f() - 3i32);\nlog(\"computed\");\n",
        "attempt to divide by zero",
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        "function f(): i32 { let mut a = 12i32; a /= 4i32; return a; }\nexpect f() == 3;\n",
    );
}

#[test]
fn lc08_remainder_assignment_admits_any_right_side() {
    let workspace = Workspace::new("lc08");
    assert_traps(
        &workspace,
        "startup",
        "function id(x: i32): i32 { return x; }\nimport std::log;\nlet mut a = 7i32;\na %= id(4);\nlet z = 1i32 / (a - 3i32);\nlog(\"computed\");\n",
        "attempt to divide by zero",
    );
    assert_traps(
        &workspace,
        "function",
        "function id(x: i32): i32 { return x; }\nimport std::log;\nfunction f(): i32 { let mut a = 7i32; a %= id(4); return a; }\nlet z = 1i32 / (f() - 3i32);\nlog(\"computed\");\n",
        "attempt to divide by zero",
    );
    assert_expectations_pass(
        &workspace,
        "expectation",
        "function id(x: i32): i32 { return x; }\nfunction f(): i32 { let mut a = 7i32; a %= id(4); return a; }\nexpect f() == 3;\n",
    );
}

#[test]
fn tp09_compound_assignment_traps_with_its_operators_text() {
    let workspace = Workspace::new("tp09");
    for (name, startup, declared, text) in [
        (
            "add",
            "let mut a = 2147483647i32;\na += 1i32;\n",
            "function over(): i32 { let mut a = 2147483647i32; a += 1i32; return a; }\n",
            "attempt to add with overflow",
        ),
        (
            "subtract",
            "let mut a = -2147483648i32;\na -= 1i32;\n",
            "function over(): i32 { let mut a = -2147483648i32; a -= 1i32; return a; }\n",
            "attempt to subtract with overflow",
        ),
        (
            "multiply",
            "let mut a = 2147483647i32;\na *= 2i32;\n",
            "function over(): i32 { let mut a = 2147483647i32; a *= 2i32; return a; }\n",
            "attempt to multiply with overflow",
        ),
        (
            "divide",
            "let mut a = 1i32;\na /= 0i32;\n",
            "function over(): i32 { let mut a = 1i32; a /= 0i32; return a; }\n",
            "attempt to divide by zero",
        ),
        (
            "remainder",
            "let mut a = 1i32;\na %= 0i32;\n",
            "function over(): i32 { let mut a = 1i32; a %= 0i32; return a; }\n",
            "attempt to calculate the remainder with a divisor of zero",
        ),
    ] {
        assert_traps(&workspace, &format!("startup-{name}"), startup, text);
        assert_traps(
            &workspace,
            &format!("function-{name}"),
            &format!("{declared}let r = over();\n"),
            text,
        );
        assert_traps_under_rill_test(
            &workspace,
            &format!("expectation-{name}"),
            &format!("{declared}expect over() == 0;\n"),
            text,
        );
    }
}
