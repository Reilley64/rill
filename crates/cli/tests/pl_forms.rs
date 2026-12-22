#![cfg(feature = "llvm")]

use std::fs;
use std::process::{Command, Output};

#[expect(
    dead_code,
    reason = "shared by every cli test target, each of which uses a subset"
)]
#[path = "support/mod.rs"]
mod support;

use support::{Installation, install_runtime_archive};

struct Workspace {
    rill: std::path::PathBuf,
    work: std::path::PathBuf,
    temporary: std::path::PathBuf,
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

const MATRIX: &str = include_str!("../../../docs/prototypes/01-basics.md");

const EXCLUDED: &[(&str, &str)] = &[
    ("PL1", "the startup place is this table's own row"),
    ("PL2", "the function place is this table's own row"),
    ("PL3", "the expectation place is this table's own row"),
    ("PR1", "the acceptance program's run row, tested by pr01_"),
    ("PR2", "the acceptance program's test row, tested by pr02_"),
    (
        "FD1",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD2",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD3",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD4",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD5",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD6",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD7",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD8",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD9",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD10",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD11",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
];

enum Place {
    Run(&'static str, &'static [u8]),
    Trap(&'static str, &'static str, &'static [u8]),
    Pass(&'static str),
    TrapTest(&'static str, &'static str),
}

struct Form {
    row: &'static str,
    startup: Place,
    function: Place,
    expectation: Place,
}

fn matrix_rows() -> Vec<&'static str> {
    MATRIX
        .lines()
        .filter_map(|line| {
            let cell = line.split('|').nth(1)?.trim();
            let id = cell.trim_matches('`');
            let letters = id.chars().take_while(|c| c.is_ascii_uppercase()).count();
            let digits = id[letters..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .count();
            let shaped = (1..=2).contains(&letters)
                && (1..=3).contains(&digits)
                && letters + digits == id.chars().count();
            shaped.then_some(id)
        })
        .collect()
}

fn assert_form_table_matches_the_matrix(forms: &[Form]) {
    let rows = matrix_rows();
    assert!(!rows.is_empty(), "no matrix row found in {MATRIX:?}");
    for row in &rows {
        if EXCLUDED.iter().any(|(id, _)| id == row) {
            continue;
        }
        assert!(
            forms.iter().any(|form| form.row == *row),
            "matrix row {row} has no entry in the form table"
        );
    }
    for form in forms {
        assert!(
            rows.contains(&form.row),
            "table row {} is not a matrix row",
            form.row
        );
        assert!(
            !EXCLUDED.iter().any(|(id, _)| *id == form.row),
            "table row {} is excluded from the table",
            form.row
        );
    }
}

fn run_place(workspace: &Workspace, label: &str, place: &Place) {
    match place {
        Place::Run(source, stdout) => {
            let entry = workspace.entry(&format!("{label}.rill"), source);
            let output = workspace.rill(&["run", &entry]);
            assert_eq!(
                output.status.code(),
                Some(0),
                "{source}{}",
                stderr_of(&output)
            );
            assert_eq!(output.stdout, *stdout, "{source}{output:?}");
            assert!(output.stderr.is_empty(), "{source}{}", stderr_of(&output));
        }
        Place::Trap(source, text, before) => {
            let entry = workspace.entry(&format!("{label}.rill"), source);
            let output = workspace.rill(&["run", &entry]);
            assert_eq!(
                output.status.code(),
                Some(101),
                "{source}{}",
                stderr_of(&output)
            );
            assert_eq!(output.stdout, *before, "{source}{output:?}");
            assert_eq!(
                stderr_of(&output),
                format!("panic: {text}\n"),
                "{source}{}",
                stderr_of(&output)
            );
        }
        Place::Pass(source) => {
            let entry = workspace.entry(&format!("{label}.rill"), source);
            let identity = workspace.identity(&entry);
            let output = workspace.rill(&["test", &entry]);
            assert_eq!(
                output.status.code(),
                Some(0),
                "{source}{}",
                stderr_of(&output)
            );
            assert!(output.stdout.is_empty(), "{source}{output:?}");
            assert_eq!(
                stderr_of(&output),
                passing_report(&identity, source),
                "{source}"
            );
        }
        Place::TrapTest(source, text) => {
            let entry = workspace.entry(&format!("{label}.rill"), source);
            let output = workspace.rill(&["test", &entry]);
            assert_eq!(
                output.status.code(),
                Some(1),
                "{source}{}",
                stderr_of(&output)
            );
            assert!(output.stdout.is_empty(), "{source}{output:?}");
            let report = stderr_of(&output);
            assert!(report.starts_with(&format!("panic: {text}\n")), "{report}");
            assert!(report.contains("ended early"), "{report}");
        }
    }
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn passing_report(identity: &str, source: &str) -> String {
    let mut report = String::new();
    let mut passes = 0;
    for (number, line) in source.lines().enumerate() {
        if line.starts_with("expect ") {
            passes += 1;
            report.push_str(&format!("{identity}:{}:8: pass\n", number + 1));
        }
    }
    assert!(passes > 0, "the program holds no expectation");
    report.push_str(&format!(
        "rill: {passes} discovered, {passes} evaluated, {passes} passed, 0 failed\n"
    ));
    report
}

const LOCALS_STARTUP: &str = r#"import std::log;
function id(x: i32): i32 { return x; }
let imm_i32: i32 = 42i32;
let imm_bool: bool = true;
if (imm_i32 == 42i32) { log("imm-i32"); }
if (imm_bool) { log("imm-bool"); }
let mut var_i32: i32 = 10i32;
var_i32 = 20i32;
if (var_i32 == 20i32) { log("mut-i32"); }
let mut var_bool: bool = false;
var_bool = true;
if (var_bool) { log("mut-bool"); }
let mut acc: i32 = 0i32;
acc += 7i32;
if (acc == 7i32) { log("plus-assign"); }
acc -= id(1);
if (acc == 6i32) { log("minus-assign"); }
acc *= 3i32;
if (acc == 18i32) { log("times-assign"); }
acc /= 2i32;
if (acc == 9i32) { log("over-assign"); }
acc %= 7i32;
if (acc == 2i32) { log("remainder-assign"); }
log("done");
"#;
const LOCALS_FUNCTION: &str = r#"import std::log;
function id(x: i32): i32 { return x; }
function checks(): void {
    let imm_i32: i32 = 42i32;
    let imm_bool: bool = true;
    if (imm_i32 == 42i32) { log("imm-i32"); }
    if (imm_bool) { log("imm-bool"); }
    let mut var_i32: i32 = 10i32;
    var_i32 = 20i32;
    if (var_i32 == 20i32) { log("mut-i32"); }
    let mut var_bool: bool = false;
    var_bool = true;
    if (var_bool) { log("mut-bool"); }
    let mut acc: i32 = 0i32;
    acc += 7i32;
    if (acc == 7i32) { log("plus-assign"); }
    acc -= id(1);
    if (acc == 6i32) { log("minus-assign"); }
    acc *= 3i32;
    if (acc == 18i32) { log("times-assign"); }
    acc /= 2i32;
    if (acc == 9i32) { log("over-assign"); }
    acc %= 7i32;
    if (acc == 2i32) { log("remainder-assign"); }
}
checks();
log("done");
"#;
const LOCALS_EXPECTATION: &str = r#"function fixed(): i32 { let v = 42i32; return v; }
expect fixed() == 42i32;
function flipped(): bool { let mut b: bool = false; b = true; return b; }
expect flipped();
function bump(): i32 { let mut x: i32 = 0i32; x += 7i32; x -= 1i32; x *= 3i32; x /= 2i32; x %= 7i32; return x; }
expect bump() == 2i32;
"#;
const LOCALS_OUTPUT: &[u8] =
    b"imm-i32\nimm-bool\nmut-i32\nmut-bool\nplus-assign\nminus-assign\ntimes-assign\nover-assign\nremainder-assign\ndone\n";

const FORMS: &[Form] = &[
    Form {
        row: "AR1",
        startup: Place::Run(
            r#"import std::log;
function id(x: i32): i32 { return x; }
let a = 7i32;
if (a + id(2) == 9i32) { log("local-call"); }
if (7i32 + 2i32 == 9i32) { log("literal"); }
if ((a + 1i32) + id(1) == 9i32) { log("nested"); }
log("done");
"#,
            b"local-call\nliteral\nnested\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function id(x: i32): i32 { return x; }
function checks(): void {
    let a = 7i32;
    if (a + id(2) == 9i32) { log("local-call"); }
    if (7i32 + 2i32 == 9i32) { log("literal"); }
    if ((a + 1i32) + id(1) == 9i32) { log("nested"); }
}
checks();
log("done");
"#,
            b"local-call\nliteral\nnested\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function id(x: i32): i32 { return x; }
expect id(7) + id(2) == 9i32;
expect 7i32 + 2i32 == 9i32;
"#,
        ),
    },
    Form {
        row: "AR2",
        startup: Place::Run(
            r#"import std::log;
function id(x: i32): i32 { return x; }
let a = 7i32;
if (a - id(2) == 5i32) { log("local-call"); }
if (7i32 - 2i32 == 5i32) { log("literal"); }
if ((a + 1i32) - id(3) == 5i32) { log("nested"); }
log("done");
"#,
            b"local-call\nliteral\nnested\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function id(x: i32): i32 { return x; }
function checks(): void {
    let a = 7i32;
    if (a - id(2) == 5i32) { log("local-call"); }
    if (7i32 - 2i32 == 5i32) { log("literal"); }
    if ((a + 1i32) - id(3) == 5i32) { log("nested"); }
}
checks();
log("done");
"#,
            b"local-call\nliteral\nnested\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function id(x: i32): i32 { return x; }
expect id(7) - id(2) == 5i32;
expect 7i32 - 2i32 == 5i32;
"#,
        ),
    },
    Form {
        row: "AR3",
        startup: Place::Run(
            r#"import std::log;
function id(x: i32): i32 { return x; }
let a = 7i32;
let b = 2i32;
if (a * id(b) == 14i32) { log("local-call"); }
if (7i32 * 2i32 == 14i32) { log("literal"); }
if ((a + b) * id(2) == 18i32) { log("nested"); }
log("done");
"#,
            b"local-call\nliteral\nnested\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function id(x: i32): i32 { return x; }
function checks(): void {
    let a = 7i32;
    let b = 2i32;
    if (a * id(b) == 14i32) { log("local-call"); }
    if (7i32 * 2i32 == 14i32) { log("literal"); }
    if ((a + b) * id(2) == 18i32) { log("nested"); }
}
checks();
log("done");
"#,
            b"local-call\nliteral\nnested\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function id(x: i32): i32 { return x; }
expect id(7) * id(2) == 14i32;
"#,
        ),
    },
    Form {
        row: "AR4",
        startup: Place::Run(
            r#"import std::log;
function id(x: i32): i32 { return x; }
let a = 7i32;
if (a / id(2) == 3i32) { log("local-call"); }
if (7i32 / 2i32 == 3i32) { log("literal"); }
if (-7i32 / 2i32 == -3i32) { log("truncates-toward-zero"); }
log("done");
"#,
            b"local-call\nliteral\ntruncates-toward-zero\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function id(x: i32): i32 { return x; }
function checks(): void {
    let a = 7i32;
    if (a / id(2) == 3i32) { log("local-call"); }
    if (7i32 / 2i32 == 3i32) { log("literal"); }
    if (-7i32 / 2i32 == -3i32) { log("truncates-toward-zero"); }
}
checks();
log("done");
"#,
            b"local-call\nliteral\ntruncates-toward-zero\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function id(x: i32): i32 { return x; }
expect id(7) / id(2) == 3i32;
expect -7i32 / 2i32 == -3i32;
"#,
        ),
    },
    Form {
        row: "AR5",
        startup: Place::Run(
            r#"import std::log;
function id(x: i32): i32 { return x; }
let a = 7i32;
if (a % id(2) == 1i32) { log("local-call"); }
if (7i32 % 2i32 == 1i32) { log("literal"); }
if (-7i32 % 2i32 == -1i32) { log("takes-dividend-sign"); }
log("done");
"#,
            b"local-call\nliteral\ntakes-dividend-sign\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function id(x: i32): i32 { return x; }
function checks(): void {
    let a = 7i32;
    if (a % id(2) == 1i32) { log("local-call"); }
    if (7i32 % 2i32 == 1i32) { log("literal"); }
    if (-7i32 % 2i32 == -1i32) { log("takes-dividend-sign"); }
}
checks();
log("done");
"#,
            b"local-call\nliteral\ntakes-dividend-sign\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function id(x: i32): i32 { return x; }
expect id(7) % id(2) == 1i32;
expect id(-7) % 2i32 == -1i32;
"#,
        ),
    },
    Form {
        row: "AR6",
        startup: Place::Run(
            r#"import std::log;
function id(x: i32): i32 { return x; }
let a = 7i32;
if (-a == -7i32) { log("local"); }
if (-7i32 == -7i32) { log("literal"); }
if (-id(7) == -7i32) { log("call"); }
log("done");
"#,
            b"local\nliteral\ncall\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function id(x: i32): i32 { return x; }
function checks(): void {
    let a = 7i32;
    if (-a == -7i32) { log("local"); }
    if (-7i32 == -7i32) { log("literal"); }
    if (-id(7) == -7i32) { log("call"); }
}
checks();
log("done");
"#,
            b"local\nliteral\ncall\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function id(x: i32): i32 { return x; }
expect -id(7) == -7i32;
"#,
        ),
    },
    Form {
        row: "CM1",
        startup: Place::Run(
            r#"import std::log;
if (5i32 == 5i32) { log("eq-t"); } else { log("eq-f"); }
if (5i32 == 10i32) { log("eq-t"); } else { log("eq-f"); }
log("done");
"#,
            b"eq-t\neq-f\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function checks(): void {
    if (5i32 == 5i32) { log("eq-t"); } else { log("eq-f"); }
    if (5i32 == 10i32) { log("eq-t"); } else { log("eq-f"); }
}
checks();
log("done");
"#,
            b"eq-t\neq-f\ndone\n",
        ),
        expectation: Place::Pass(
            r#"expect 5i32 == 5i32;
"#,
        ),
    },
    Form {
        row: "CM2",
        startup: Place::Run(
            r#"import std::log;
if (5i32 != 10i32) { log("ne-t"); } else { log("ne-f"); }
if (5i32 != 5i32) { log("ne-t"); } else { log("ne-f"); }
log("done");
"#,
            b"ne-t\nne-f\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function checks(): void {
    if (5i32 != 10i32) { log("ne-t"); } else { log("ne-f"); }
    if (5i32 != 5i32) { log("ne-t"); } else { log("ne-f"); }
}
checks();
log("done");
"#,
            b"ne-t\nne-f\ndone\n",
        ),
        expectation: Place::Pass(
            r#"expect 5i32 != 10i32;
"#,
        ),
    },
    Form {
        row: "CM3",
        startup: Place::Run(
            r#"import std::log;
if (5i32 < 10i32) { log("lt-t"); } else { log("lt-f"); }
if (10i32 < 5i32) { log("lt-t"); } else { log("lt-f"); }
log("done");
"#,
            b"lt-t\nlt-f\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function checks(): void {
    if (5i32 < 10i32) { log("lt-t"); } else { log("lt-f"); }
    if (10i32 < 5i32) { log("lt-t"); } else { log("lt-f"); }
}
checks();
log("done");
"#,
            b"lt-t\nlt-f\ndone\n",
        ),
        expectation: Place::Pass(
            r#"expect 5i32 < 10i32;
"#,
        ),
    },
    Form {
        row: "CM4",
        startup: Place::Run(
            r#"import std::log;
if (5i32 <= 5i32) { log("le-t"); } else { log("le-f"); }
if (10i32 <= 4i32) { log("le-t"); } else { log("le-f"); }
log("done");
"#,
            b"le-t\nle-f\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function checks(): void {
    if (5i32 <= 5i32) { log("le-t"); } else { log("le-f"); }
    if (10i32 <= 4i32) { log("le-t"); } else { log("le-f"); }
}
checks();
log("done");
"#,
            b"le-t\nle-f\ndone\n",
        ),
        expectation: Place::Pass(
            r#"expect 5i32 <= 5i32;
"#,
        ),
    },
    Form {
        row: "CM5",
        startup: Place::Run(
            r#"import std::log;
if (10i32 > 5i32) { log("gt-t"); } else { log("gt-f"); }
if (5i32 > 10i32) { log("gt-t"); } else { log("gt-f"); }
log("done");
"#,
            b"gt-t\ngt-f\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function checks(): void {
    if (10i32 > 5i32) { log("gt-t"); } else { log("gt-f"); }
    if (5i32 > 10i32) { log("gt-t"); } else { log("gt-f"); }
}
checks();
log("done");
"#,
            b"gt-t\ngt-f\ndone\n",
        ),
        expectation: Place::Pass(
            r#"expect 10i32 > 5i32;
"#,
        ),
    },
    Form {
        row: "CM6",
        startup: Place::Run(
            r#"import std::log;
if (10i32 >= 10i32) { log("ge-t"); } else { log("ge-f"); }
if (4i32 >= 10i32) { log("ge-t"); } else { log("ge-f"); }
log("done");
"#,
            b"ge-t\nge-f\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function checks(): void {
    if (10i32 >= 10i32) { log("ge-t"); } else { log("ge-f"); }
    if (4i32 >= 10i32) { log("ge-t"); } else { log("ge-f"); }
}
checks();
log("done");
"#,
            b"ge-t\nge-f\ndone\n",
        ),
        expectation: Place::Pass(
            r#"expect 10i32 >= 10i32;
"#,
        ),
    },
    Form {
        row: "CM7",
        startup: Place::Run(
            r#"import std::log;
if (true == true) { log("beq-t"); } else { log("beq-f"); }
if (true == false) { log("beq-t"); } else { log("beq-f"); }
log("done");
"#,
            b"beq-t\nbeq-f\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function checks(): void {
    if (true == true) { log("beq-t"); } else { log("beq-f"); }
    if (true == false) { log("beq-t"); } else { log("beq-f"); }
}
checks();
log("done");
"#,
            b"beq-t\nbeq-f\ndone\n",
        ),
        expectation: Place::Pass(
            r#"expect (true == true);
"#,
        ),
    },
    Form {
        row: "CM8",
        startup: Place::Run(
            r#"import std::log;
if (true != false) { log("bne-t"); } else { log("bne-f"); }
if (true != true) { log("bne-t"); } else { log("bne-f"); }
log("done");
"#,
            b"bne-t\nbne-f\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function checks(): void {
    if (true != false) { log("bne-t"); } else { log("bne-f"); }
    if (true != true) { log("bne-t"); } else { log("bne-f"); }
}
checks();
log("done");
"#,
            b"bne-t\nbne-f\ndone\n",
        ),
        expectation: Place::Pass(
            r#"expect (true != false);
"#,
        ),
    },
    Form {
        row: "BL1",
        startup: Place::Run(
            r#"import std::log;
function truth(): bool { return true; }
let p: bool = false;
let n1: bool = !p;
let n2: bool = !truth();
let n3: bool = !(1i32 == 2i32);
if (n1) { log("n1"); }
if (n2) { log("n2"); }
if (n3) { log("n3"); }
log("done");
"#,
            b"n1\nn3\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function truth(): bool { return true; }
function checks(): void {
    let p: bool = false;
    let n1: bool = !p;
    let n2: bool = !truth();
    let n3: bool = !(1i32 == 2i32);
    if (n1) { log("n1"); }
    if (n2) { log("n2"); }
    if (n3) { log("n3"); }
}
checks();
log("done");
"#,
            b"n1\nn3\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function flag(): bool { let b: bool = false; return !b; }
expect flag();
function falsey(): bool { return false; }
expect !falsey();
expect !(1i32 == 2i32);
"#,
        ),
    },
    Form {
        row: "BL2",
        startup: Place::Run(
            r#"import std::log;
let t: bool = true && true;
let f: bool = true && false;
if (t) { log("and-t"); }
if (f) { log("and-f"); } else { log("not-and-f"); }
log("done");
"#,
            b"and-t\nnot-and-f\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function conj(a: bool, b: bool): bool { return a && b; }
function checks(): void {
    if (conj(true, true)) { log("tt"); }
    if (conj(true, false)) { log("tf"); } else { log("tff"); }
}
checks();
log("done");
"#,
            b"tt\ntff\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function conj(a: bool, b: bool): bool { return a && b; }
expect conj(true, true);
expect !conj(true, false);
expect true && true;
expect (true && false) == false;
expect (false && true) == false;
expect (false && false) == false;
"#,
        ),
    },
    Form {
        row: "BL3",
        startup: Place::Run(
            r#"import std::log;
function mark(): bool { log("right"); return true; }
let p: bool = false;
if (p && mark()) { log("taken"); }
let q: bool = true;
if (q && mark()) { log("taken2"); }
log("done");
"#,
            b"right\ntaken2\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function mark(): bool { log("right"); return true; }
function choose(p: bool): bool { return p && mark(); }
function checks(): void {
    if (choose(false)) { log("f"); } else { log("ff"); }
    if (choose(true)) { log("t"); }
}
checks();
log("done");
"#,
            b"ff\nright\nt\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function trapped(): bool { return 1i32 / 0i32 == 0i32; }
function mark(): bool { return true; }
expect (false && trapped()) == false;
expect (true && mark());
"#,
        ),
    },
    Form {
        row: "BL4",
        startup: Place::Run(
            r#"import std::log;
let t: bool = false || true;
let f: bool = false || false;
if (t) { log("or-t"); }
if (f) { log("or-f"); } else { log("not-or-f"); }
log("done");
"#,
            b"or-t\nnot-or-f\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function disj(a: bool, b: bool): bool { return a || b; }
function checks(): void {
    if (disj(false, true)) { log("ft"); }
    if (disj(false, false)) { log("ff"); } else { log("fff"); }
}
checks();
log("done");
"#,
            b"ft\nfff\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function disj(a: bool, b: bool): bool { return a || b; }
expect disj(false, true);
expect !disj(false, false);
expect true || true;
expect (true || false) == true;
expect (false || true) == true;
expect (false || false) == false;
"#,
        ),
    },
    Form {
        row: "BL5",
        startup: Place::Run(
            r#"import std::log;
function mark_false(): bool { log("right-f"); return false; }
function mark_true(): bool { log("right-t"); return true; }
let p: bool = true;
if (p || mark_false()) { log("taken"); }
let q: bool = false;
if (q || mark_true()) { log("taken2"); }
log("done");
"#,
            b"taken\nright-t\ntaken2\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function mark(): bool { log("right"); return false; }
function choose(p: bool): bool { return p || mark(); }
function checks(): void {
    if (choose(true)) { log("t"); }
    if (choose(false)) { log("f"); } else { log("ff"); }
}
checks();
log("done");
"#,
            b"t\nright\nff\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function trapped(): bool { return 1i32 / 0i32 == 0i32; }
function mark(): bool { return true; }
expect true || trapped();
expect (false || mark());
"#,
        ),
    },
    Form {
        row: "LC1",
        startup: Place::Run(LOCALS_STARTUP, LOCALS_OUTPUT),
        function: Place::Run(LOCALS_FUNCTION, LOCALS_OUTPUT),
        expectation: Place::Pass(LOCALS_EXPECTATION),
    },
    Form {
        row: "LC2",
        startup: Place::Run(LOCALS_STARTUP, LOCALS_OUTPUT),
        function: Place::Run(LOCALS_FUNCTION, LOCALS_OUTPUT),
        expectation: Place::Pass(LOCALS_EXPECTATION),
    },
    Form {
        row: "LC3",
        startup: Place::Run(LOCALS_STARTUP, LOCALS_OUTPUT),
        function: Place::Run(LOCALS_FUNCTION, LOCALS_OUTPUT),
        expectation: Place::Pass(LOCALS_EXPECTATION),
    },
    Form {
        row: "LC4",
        startup: Place::Run(LOCALS_STARTUP, LOCALS_OUTPUT),
        function: Place::Run(LOCALS_FUNCTION, LOCALS_OUTPUT),
        expectation: Place::Pass(LOCALS_EXPECTATION),
    },
    Form {
        row: "LC5",
        startup: Place::Run(LOCALS_STARTUP, LOCALS_OUTPUT),
        function: Place::Run(LOCALS_FUNCTION, LOCALS_OUTPUT),
        expectation: Place::Pass(LOCALS_EXPECTATION),
    },
    Form {
        row: "LC6",
        startup: Place::Run(LOCALS_STARTUP, LOCALS_OUTPUT),
        function: Place::Run(LOCALS_FUNCTION, LOCALS_OUTPUT),
        expectation: Place::Pass(LOCALS_EXPECTATION),
    },
    Form {
        row: "LC7",
        startup: Place::Run(LOCALS_STARTUP, LOCALS_OUTPUT),
        function: Place::Run(LOCALS_FUNCTION, LOCALS_OUTPUT),
        expectation: Place::Pass(LOCALS_EXPECTATION),
    },
    Form {
        row: "LC8",
        startup: Place::Run(LOCALS_STARTUP, LOCALS_OUTPUT),
        function: Place::Run(LOCALS_FUNCTION, LOCALS_OUTPUT),
        expectation: Place::Pass(LOCALS_EXPECTATION),
    },
    Form {
        row: "LT1",
        startup: Place::Run(
            r#"import std::log;
function id(x: i32): i32 { return x; }
let a = -1i32;
let b = id(-5);
if (a + b == -6i32) { log("computed"); }
log("done");
"#,
            b"computed\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function id(x: i32): i32 { return x; }
function checks(): void {
    let a = -1i32;
    let b = id(-5);
    if (a + b == -6i32) { log("computed"); }
}
checks();
log("done");
"#,
            b"computed\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function id(x: i32): i32 { return x; }
expect id(-1) + 1i32 == 0;
expect -5i32 + id(4) == -1i32;
"#,
        ),
    },
    Form {
        row: "LT2",
        startup: Place::Run(
            r#"import std::log;
let a = -2147483648i32;
let b = -2_147_483_648i32;
if (a + 1i32 == -2147483647i32) { log("plain"); }
if (b + 1i32 == -2147483647i32) { log("grouped"); }
log("done");
"#,
            b"plain\ngrouped\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function checks(): void {
    let a = -2147483648i32;
    let b = -2_147_483_648i32;
    if (a + 1i32 == -2147483647i32) { log("plain"); }
    if (b + 1i32 == -2147483647i32) { log("grouped"); }
}
checks();
log("done");
"#,
            b"plain\ngrouped\ndone\n",
        ),
        expectation: Place::Pass(
            r#"expect -2147483648i32 + 1i32 == -2147483647i32;
expect -2_147_483_648i32 + 1i32 == -2147483647i32;
"#,
        ),
    },
    Form {
        row: "LT3",
        startup: Place::Trap(
            r#"let v = -(-2147483648i32);
"#,
            "attempt to negate with overflow",
            b"",
        ),
        function: Place::Trap(
            r#"function flip(): i32 { return -(-2147483648i32); }
let r = flip();
"#,
            "attempt to negate with overflow",
            b"",
        ),
        expectation: Place::TrapTest(
            r#"expect -(-2147483648i32) == 0;
"#,
            "attempt to negate with overflow",
        ),
    },
    Form {
        row: "IF1",
        startup: Place::Run(
            r#"import std::log;
let on: bool = true;
let off: bool = false;
if (on) { log("on"); }
if (off) { log("off"); }
log("done");
"#,
            b"on\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function mark(on: bool): void { if (on) { log("on"); } }
mark(true);
mark(false);
log("done");
"#,
            b"on\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function mark(on: bool): i32 { if (on) { return 1; } return 2; }
expect mark(true) == 1;
expect mark(false) == 2;
"#,
        ),
    },
    Form {
        row: "IF2",
        startup: Place::Run(
            r#"import std::log;
let on: bool = true;
let off: bool = false;
if (on) { log("yes"); } else { log("no"); }
if (off) { log("yes"); } else { log("no"); }
log("done");
"#,
            b"yes\nno\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function mark(on: bool): void { if (on) { log("yes"); } else { log("no"); } }
mark(true);
mark(false);
log("done");
"#,
            b"yes\nno\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function pick(flag: bool): i32 { if (flag) { return 1; } else { return 2; } }
expect pick(true) == 1;
expect pick(false) == 2;
"#,
        ),
    },
    Form {
        row: "IF3",
        startup: Place::Run(
            r#"import std::log;
let on: bool = true;
let off: bool = false;
if (on) { log("first"); } else if (off) { log("second"); } else { log("third"); }
if (off) { log("first"); } else if (on) { log("second"); } else { log("third"); }
if (off) { log("first"); } else if (off) { log("second"); } else { log("third"); }
log("done");
"#,
            b"first\nsecond\nthird\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function mark(first: bool, second: bool): void { if (first) { log("first"); } else if (second) { log("second"); } else { log("third"); } }
mark(true, false);
mark(false, true);
mark(false, false);
log("done");
"#,
            b"first\nsecond\nthird\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function pick(first: bool, second: bool): i32 { if (first) { return 1; } else if (second) { return 2; } else { return 3; } }
expect pick(true, false) == 1;
expect pick(false, true) == 2;
expect pick(false, false) == 3;
"#,
        ),
    },
    Form {
        row: "IF4",
        startup: Place::Run(
            r#"import std::log;
if (true) { log("yes"); }
log("done");
"#,
            b"yes\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function mark(): void { if (true) { log("yes"); } }
mark();
log("done");
"#,
            b"yes\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function pick(): i32 { if (true) { return 1; } return 2; }
expect pick() == 1;
"#,
        ),
    },
    Form {
        row: "IF5",
        startup: Place::Run(
            r#"import std::log;
if (false) { log("yes"); } else { log("no"); }
log("done");
"#,
            b"no\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function mark(): void { if (false) { log("yes"); } else { log("no"); } }
mark();
log("done");
"#,
            b"no\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function pick(): i32 { if (false) { return 1; } else { return 2; } }
expect pick() == 2;
"#,
        ),
    },
    Form {
        row: "IF6",
        startup: Place::Run(
            r#"import std::log;
let on: bool = true;
let v = if (on) 1i32 else 2i32;
if (v == 1i32) { log("one"); } else { log("two"); }
log("done");
"#,
            b"one\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function pick(flag: bool): i32 { return if (flag) 1 else 2; }
let v = pick(true);
if (v == 1i32) { log("one"); } else { log("two"); }
log("done");
"#,
            b"one\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function pick(flag: bool): i32 { return if (flag) 1 else 2; }
expect pick(true) == 1;
expect pick(false) == 2;
"#,
        ),
    },
    Form {
        row: "IF7",
        startup: Place::Run(
            r#"import std::log;
let v = if (true) 7i32 else 8i32;
if (v == 7i32) { log("seven"); } else { log("eight"); }
log("done");
"#,
            b"seven\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function pick(): i32 { return if (true) 7 else 8; }
let v = pick();
if (v == 7i32) { log("seven"); } else { log("eight"); }
log("done");
"#,
            b"seven\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function seven(): i32 { return if (true) 7 else 8; }
function eight(): i32 { return if (false) 7 else 8; }
expect seven() == 7;
expect eight() == 8;
"#,
        ),
    },
    Form {
        row: "IF8",
        startup: Place::Run(
            r#"import std::log;
function enabled(): bool { return true; }
let flag: bool = true;
if (5i32 < 10i32) { log("comparison"); }
if (flag) { log("bool-local"); }
if (enabled()) { log("call"); }
log("done");
"#,
            b"comparison\nbool-local\ncall\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function enabled(): bool { return true; }
function mark(flag: bool): void { if (5i32 < 10i32) { log("comparison"); }
 if (flag) { log("bool-local"); } if (enabled()) { log("call"); } }
mark(true);
log("done");
"#,
            b"comparison\nbool-local\ncall\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function enabled(): bool { return true; }
function pick(flag: bool): i32 { if (flag) { return 1; } if (5i32 < 10i32) { return 3; } return 4; }
expect pick(true) == 1;
expect pick(false) == 3;
function go(): i32 { if (enabled()) { return 1; } return 2; }
expect go() == 1;
"#,
        ),
    },
    Form {
        row: "MT1",
        startup: Place::Run(
            r#"import std::log;
function seven(): i32 { log("call"); return 7i32; }
let n = match (seven()) { 7 => 1i32, _ => 2i32 };
if (n == 1i32) { log("matched"); } else { log("other"); }
log("done");
"#,
            b"call\nmatched\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function seven(): i32 { log("call"); return 7i32; }
function pick(): i32 { return match (seven()) { 7 => 1, _ => 2 }; }
let n = pick();
if (n == 1i32) { log("matched"); } else { log("other"); }
log("done");
"#,
            b"call\nmatched\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function pick(a: i32): i32 { return match (a) { 7 => 1i32, _ => 2i32 }; }
expect pick(7) == 1;
expect pick(8) == 2;
"#,
        ),
    },
    Form {
        row: "MT2",
        startup: Place::Run(
            r#"import std::log;
function seven(): i32 { log("call"); return 7i32; }
match (seven()) { 7 => { log("seven"); }, _ => { log("other"); } };
log("done");
"#,
            b"call\nseven\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function seven(): i32 { log("call"); return 7i32; }
function run(a: i32): void { match (a) { 7 => { log("seven"); }, _ => { log("other"); } }; }
run(seven());
log("done");
"#,
            b"call\nseven\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function pick(a: i32): i32 { let mut r: i32 = 0i32; match (a) { 7 => { r = 1i32; }, _ => { r = 2i32; } }; return r; }
expect pick(7) == 1;
expect pick(8) == 2;
"#,
        ),
    },
    Form {
        row: "MT3",
        startup: Place::Run(
            r#"import std::log;
function yes(): bool { log("call"); return true; }
let n = match (yes()) { true => 1i32, false => 2i32 };
if (n == 1i32) { log("matched"); } else { log("other"); }
log("done");
"#,
            b"call\nmatched\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function yes(): bool { log("call"); return true; }
function pick(): i32 { return match (yes()) { true => 1, false => 2 }; }
let n = pick();
if (n == 1i32) { log("matched"); } else { log("other"); }
log("done");
"#,
            b"call\nmatched\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function pick(c: bool): i32 { return match (c) { true => 1i32, false => 2i32 }; }
expect pick(true) == 1;
expect pick(false) == 2;
"#,
        ),
    },
    Form {
        row: "MT4",
        startup: Place::Run(
            r#"import std::log;
let flag: bool = true;
match (flag) { true => { log("yes"); }, false => { log("no"); } };
log("done");
"#,
            b"yes\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function mark(flag: bool): void { match (flag) { true => { log("yes"); }, false => { log("no"); } }; }
mark(true);
log("done");
"#,
            b"yes\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function pick(c: bool): i32 { let mut r: i32 = 0i32; match (c) { true => { r = 1i32; }, false => { r = 2i32; } }; return r; }
expect pick(true) == 1;
"#,
        ),
    },
    Form {
        row: "MT5",
        startup: Place::Run(
            r#"import std::log;
let q = 9i32;
let r = match (q) { 1 => 10i32, _ => 20i32 };
if (r == 20i32) { log("wildcard"); }
log("done");
"#,
            b"wildcard\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function pick(a: i32): i32 { return match (a) { 1 => 10i32, _ => 20i32 }; }
let r = pick(9);
if (r == 20i32) { log("wildcard"); }
log("done");
"#,
            b"wildcard\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function pick(a: i32): i32 { return match (a) { 1 => 10i32, _ => 20i32 }; }
expect pick(9) == 20;
"#,
        ),
    },
    Form {
        row: "MT6",
        startup: Place::Run(
            r#"import std::log;
let a = -1i32;
let n = match (a) { -1 => 30i32, _ => 40i32 };
if (n == 30i32) { log("negative"); }
log("done");
"#,
            b"negative\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function pick(a: i32): i32 { return match (a) { -1 => 30i32, _ => 40i32 }; }
let n = pick(-1);
if (n == 30i32) { log("negative"); }
log("done");
"#,
            b"negative\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function pick(a: i32): i32 { return match (a) { -1 => 1i32, _ => 2i32 }; }
expect pick(-1) == 1;
expect pick(5) == 2;
"#,
        ),
    },
    Form {
        row: "MT7",
        startup: Place::Run(
            r#"import std::log;
let x = 7i32;
let n = match (x) { 7 if x == 7 => 50i32, _ => 60i32 };
if (n == 50i32) { log("guard"); }
log("done");
"#,
            b"guard\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function pick(a: i32): i32 { return match (a) { 7 if a == 7 => 50i32, _ => 60i32 }; }
let n = pick(7);
if (n == 50i32) { log("guard"); }
log("done");
"#,
            b"guard\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function pick(a: i32): i32 { return match (a) { 7 if a == 7 => 10i32, _ => 20i32 }; }
expect pick(7) == 10;
expect pick(8) == 20;
"#,
        ),
    },
    Form {
        row: "MT8",
        startup: Place::Run(
            r#"import std::log;
let x = 7i32;
let n = match (x) { 7 if x == 8 => 70i32, 7 => 80i32, _ => 90i32 };
if (n == 80i32) { log("falls"); }
log("done");
"#,
            b"falls\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function pick(a: i32): i32 { return match (a) { 7 if a == 8 => 70i32, 7 => 80i32, _ => 90i32 }; }
let n = pick(7);
if (n == 80i32) { log("falls"); }
log("done");
"#,
            b"falls\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function pick(a: i32): i32 { return match (a) { 7 if a == 8 => 100i32, 7 => 1i32, _ => 2i32 }; }
expect pick(7) == 1;
expect pick(8) == 2;
"#,
        ),
    },
    Form {
        row: "LP1",
        startup: Place::Run(
            r#"import std::log;
let mut i: i32 = 0i32;
while (i < 3i32) { log("tick"); i += 1; }
log("done");
"#,
            b"tick\ntick\ntick\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function count_up(limit: i32): void { let mut i: i32 = 0i32; while (i < limit) { log("tick"); i += 1; } }
count_up(3);
log("done");
"#,
            b"tick\ntick\ntick\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function count_up(limit: i32): i32 { let mut i: i32 = 0i32; while (i < limit) { i += 1; } return i; }
expect count_up(3) == 3;
expect count_up(0) == 0;
"#,
        ),
    },
    Form {
        row: "LP2",
        startup: Place::Run(
            r#"import std::log;
while (true) { log("once"); break; }
log("done");
"#,
            b"once\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function mark(): void { while (true) { log("once"); break; } }
mark();
log("done");
"#,
            b"once\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function count(): i32 { while (true) { break; } return 7; }
expect count() == 7;
"#,
        ),
    },
    Form {
        row: "LP3",
        startup: Place::Run(
            r#"import std::log;
let mut k: i32 = 0i32;
while (k < 10i32) { k += 1; if (k == 4i32) { break; } }
if (k == 4i32) { log("broke"); }
log("done");
"#,
            b"broke\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function stop_at(limit: i32): i32 { let mut k: i32 = 0i32; while (k < 10i32) { k += 1; if (k == limit) { break; } } return k; }
let r = stop_at(4);
if (r == 4i32) { log("broke"); }
log("done");
"#,
            b"broke\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function stop_at(limit: i32): i32 { let mut k: i32 = 0i32; while (k < 10i32) { k += 1; if (k == limit) { break; } } return k; }
expect stop_at(4) == 4;
"#,
        ),
    },
    Form {
        row: "LP4",
        startup: Place::Run(
            r#"import std::log;
let mut i: i32 = 0i32;
while (i < 5i32) { i += 1; if (i == 3i32) { continue; } log("tick"); }
log("done");
"#,
            b"tick\ntick\ntick\ntick\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function skip_three(limit: i32): void { let mut i: i32 = 0i32; while (i < limit) { i += 1; if (i == 3i32) { continue; } log("tick"); } }
skip_three(5);
log("done");
"#,
            b"tick\ntick\ntick\ntick\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function skip_three(limit: i32): i32 { let mut i: i32 = 0i32; while (i < limit) { i += 1; if (i == 3i32) { continue; } } return i; }
expect skip_three(5) == 5;
"#,
        ),
    },
    Form {
        row: "LP5",
        startup: Place::Run(
            r#"import std::log;
let mut outer: i32 = 0i32;
while (outer < 2i32) { outer += 1; log("outer"); let mut inner: i32 = 0i32; while (inner < 5i32) { inner += 1; if (inner == 2i32) { continue; } if (inner == 4i32) { break; } log("inner"); } }
log("outer-done");
"#,
            b"outer\ninner\ninner\nouter\ninner\ninner\nouter-done\n",
        ),
        function: Place::Run(
            r#"import std::log;
function nest(): void { let mut outer: i32 = 0i32; while (outer < 2i32) { outer += 1; log("outer"); let mut inner: i32 = 0i32; while (inner < 5i32) { inner += 1; if (inner == 2i32) { continue; } if (inner == 4i32) { break; } log("inner"); } } }
nest();
log("outer-done");
"#,
            b"outer\ninner\ninner\nouter\ninner\ninner\nouter-done\n",
        ),
        expectation: Place::Pass(
            r#"function nest(): i32 { let mut outer: i32 = 0i32; while (outer < 2i32) { outer += 1; let mut inner: i32 = 0i32; while (inner < 5i32) { inner += 1; if (inner == 4i32) { break; } } } return outer; }
expect nest() == 2;
"#,
        ),
    },
    Form {
        row: "RC1",
        startup: Place::Run(
            r#"import std::log;
function sum(n: i32): i32 { return match (n) { 0 => 0, _ => n + sum(n - 1) }; }
let s = sum(4);
if (s == 10i32) { log("recursion"); }
log("done");
"#,
            b"recursion\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function sum(n: i32): i32 { return match (n) { 0 => 0, _ => n + sum(n - 1) }; }
function outer(): i32 { return sum(4) * 2i32; }
let r = outer();
if (r == 20i32) { log("recursion"); }
log("done");
"#,
            b"recursion\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function sum(n: i32): i32 { return match (n) { 0 => 0, _ => n + sum(n - 1) }; }
expect sum(4) == 10;
"#,
        ),
    },
    Form {
        row: "RC2",
        startup: Place::Run(
            r#"import std::log;
function is_even(n: i32): bool { return match (n) { 0 => true, _ => is_odd(n - 1) }; }
function is_odd(n: i32): bool { return match (n) { 0 => false, _ => is_even(n - 1) }; }
if (is_even(4)) { log("mutual"); }
if (is_odd(3)) { log("odd"); }
log("done");
"#,
            b"mutual\nodd\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function is_even(n: i32): bool { return match (n) { 0 => true, _ => is_odd(n - 1) }; }
function is_odd(n: i32): bool { return match (n) { 0 => false, _ => is_even(n - 1) }; }
function outer(): bool { return is_even(4); }
let r = outer();
if (r) { log("mutual"); }
log("done");
"#,
            b"mutual\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function is_even(n: i32): bool { return match (n) { 0 => true, _ => is_odd(n - 1) }; }
function is_odd(n: i32): bool { return match (n) { 0 => false, _ => is_even(n - 1) }; }
expect is_even(4) == true;
expect is_odd(4) == false;
"#,
        ),
    },
    Form {
        row: "RC3",
        startup: Place::Run(
            r#"import std::log;
function fib(n: i32): i32 { return match (n) { 0 => 0, 1 => 1, _ => fib(n - 1) + fib(n - 2) }; }
let f = fib(10);
if (f == 55i32) { log("fib"); }
log("done");
"#,
            b"fib\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function fib(n: i32): i32 { return match (n) { 0 => 0, 1 => 1, _ => fib(n - 1) + fib(n - 2) }; }
function outer(): i32 { return fib(10) - 54i32; }
let r = outer();
if (r == 1i32) { log("fib"); }
log("done");
"#,
            b"fib\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function fib(n: i32): i32 { return match (n) { 0 => 0, 1 => 1, _ => fib(n - 1) + fib(n - 2) }; }
expect fib(10) == 55;
"#,
        ),
    },
    Form {
        row: "TP1",
        startup: Place::Trap(
            r#"let v = 2147483647i32 + 1i32;
"#,
            "attempt to add with overflow",
            b"",
        ),
        function: Place::Trap(
            r#"function over(): i32 { return 2147483647i32 + 1i32; }
let r = over();
"#,
            "attempt to add with overflow",
            b"",
        ),
        expectation: Place::TrapTest(
            r#"expect 2147483647i32 + 1i32 == 0;
"#,
            "attempt to add with overflow",
        ),
    },
    Form {
        row: "TP2",
        startup: Place::Trap(
            r#"let v = -2147483648i32 - 1i32;
"#,
            "attempt to subtract with overflow",
            b"",
        ),
        function: Place::Trap(
            r#"function over(): i32 { return -2147483648i32 - 1i32; }
let r = over();
"#,
            "attempt to subtract with overflow",
            b"",
        ),
        expectation: Place::TrapTest(
            r#"expect -2147483648i32 - 1i32 == 0;
"#,
            "attempt to subtract with overflow",
        ),
    },
    Form {
        row: "TP3",
        startup: Place::Trap(
            r#"let v = 2147483647i32 * 2i32;
"#,
            "attempt to multiply with overflow",
            b"",
        ),
        function: Place::Trap(
            r#"function over(): i32 { return 2147483647i32 * 2i32; }
let r = over();
"#,
            "attempt to multiply with overflow",
            b"",
        ),
        expectation: Place::TrapTest(
            r#"expect 2147483647i32 * 2i32 == 0;
"#,
            "attempt to multiply with overflow",
        ),
    },
    Form {
        row: "TP4",
        startup: Place::Trap(
            r#"let v = 1i32 / 0i32;
"#,
            "attempt to divide by zero",
            b"",
        ),
        function: Place::Trap(
            r#"function over(): i32 { return 1i32 / 0i32; }
let r = over();
"#,
            "attempt to divide by zero",
            b"",
        ),
        expectation: Place::TrapTest(
            r#"expect 1i32 / 0i32 == 0;
"#,
            "attempt to divide by zero",
        ),
    },
    Form {
        row: "TP5",
        startup: Place::Trap(
            r#"let v = 1i32 % 0i32;
"#,
            "attempt to calculate the remainder with a divisor of zero",
            b"",
        ),
        function: Place::Trap(
            r#"function over(): i32 { return 1i32 % 0i32; }
let r = over();
"#,
            "attempt to calculate the remainder with a divisor of zero",
            b"",
        ),
        expectation: Place::TrapTest(
            r#"expect 1i32 % 0i32 == 0;
"#,
            "attempt to calculate the remainder with a divisor of zero",
        ),
    },
    Form {
        row: "TP6",
        startup: Place::Trap(
            r#"let v = -2147483648i32 / -1i32;
"#,
            "attempt to divide with overflow",
            b"",
        ),
        function: Place::Trap(
            r#"function over(): i32 { return -2147483648i32 / -1i32; }
let r = over();
"#,
            "attempt to divide with overflow",
            b"",
        ),
        expectation: Place::TrapTest(
            r#"expect -2147483648i32 / -1i32 == 0;
"#,
            "attempt to divide with overflow",
        ),
    },
    Form {
        row: "TP7",
        startup: Place::Trap(
            r#"let v = -2147483648i32 % -1i32;
"#,
            "attempt to calculate the remainder with overflow",
            b"",
        ),
        function: Place::Trap(
            r#"function over(): i32 { return -2147483648i32 % -1i32; }
let r = over();
"#,
            "attempt to calculate the remainder with overflow",
            b"",
        ),
        expectation: Place::TrapTest(
            r#"expect -2147483648i32 % -1i32 == 0;
"#,
            "attempt to calculate the remainder with overflow",
        ),
    },
    Form {
        row: "TP8",
        startup: Place::Trap(
            r#"let m = -2147483648i32;
let n = -m;
"#,
            "attempt to negate with overflow",
            b"",
        ),
        function: Place::Trap(
            r#"function flip(a: i32): i32 { return -a; }
let r = flip(-2147483648i32);
"#,
            "attempt to negate with overflow",
            b"",
        ),
        expectation: Place::TrapTest(
            r#"function flip(a: i32): i32 { return -a; }
expect flip(-2147483648i32) == 0;
"#,
            "attempt to negate with overflow",
        ),
    },
    Form {
        row: "TP9",
        startup: Place::Trap(
            r#"let mut a = 2147483647i32;
a += 1i32;
"#,
            "attempt to add with overflow",
            b"",
        ),
        function: Place::Trap(
            r#"function over(): i32 { let mut a = 2147483647i32; a += 1i32; return a; }
let r = over();
"#,
            "attempt to add with overflow",
            b"",
        ),
        expectation: Place::TrapTest(
            r#"function over(): i32 { let mut a = 2147483647i32; a += 1i32; return a; }
expect over() == 0;
"#,
            "attempt to add with overflow",
        ),
    },
    Form {
        row: "TP10",
        startup: Place::Run(
            r#"import std::log;
function trapped(): bool { return 1i32 / 0i32 == 0i32; }
function boom(): void { let v = 1i32 / 0i32; }
let p: bool = false;
if (p && trapped()) { log("and-skipped"); }
if (true || trapped()) { log("or-skipped"); }
if (false) { boom(); }
log("done");
"#,
            b"or-skipped\ndone\n",
        ),
        function: Place::Run(
            r#"import std::log;
function trapped(): bool { return 1i32 / 0i32 == 0i32; }
function boom(): void { let v = 1i32 / 0i32; }
function guarded(p: bool): void { if (p && trapped()) { boom(); } }
function checks(): void {
    guarded(false);
    if (true || trapped()) { log("or-skipped"); }
    if (false) { boom(); }
}
checks();
log("done");
"#,
            b"or-skipped\ndone\n",
        ),
        expectation: Place::Pass(
            r#"function trapped(): bool { return 1i32 / 0i32 == 0i32; }
function boom(): void { let v = 1i32 / 0i32; }
function guarded(p: bool): bool {
    if (p) { boom(); }
    return !p;
}
expect guarded(false);
expect (false && trapped()) == false;
expect true || trapped();
"#,
        ),
    },
    Form {
        row: "TP11",
        startup: Place::Trap(
            r#"import std::log;
log("before");
let unused = -2147483648i32 - 1i32;
log("unreached");
"#,
            "attempt to subtract with overflow",
            b"before\n",
        ),
        function: Place::Trap(
            r#"import std::log;
function fire(): void { log("before"); let unused = -2147483648i32 - 1i32; }
fire();
"#,
            "attempt to subtract with overflow",
            b"before\n",
        ),
        expectation: Place::TrapTest(
            r#"expect true;
expect -2147483648i32 - 1i32 == 0;
"#,
            "attempt to subtract with overflow",
        ),
    },
    Form {
        row: "TP12",
        startup: Place::Trap(
            r#"let v = -2147483648i32 - 1i32;
"#,
            "attempt to subtract with overflow",
            b"",
        ),
        function: Place::Trap(
            r#"function over(): i32 { return -2147483648i32 - 1i32; }
let r = over();
"#,
            "attempt to subtract with overflow",
            b"",
        ),
        expectation: Place::TrapTest(
            r#"expect -2147483648i32 - 1i32 == 0;
"#,
            "attempt to subtract with overflow",
        ),
    },
];

#[test]
fn pl01_every_admitted_form_in_startup_under_rill_run() {
    let workspace = Workspace::new("pl01");
    assert_form_table_matches_the_matrix(FORMS);
    for form in FORMS {
        run_place(&workspace, &format!("pl01-{}", form.row), &form.startup);
    }
}

#[test]
fn pl02_every_admitted_form_in_a_function() {
    let workspace = Workspace::new("pl02");
    assert_form_table_matches_the_matrix(FORMS);
    for form in FORMS {
        run_place(&workspace, &format!("pl02-{}", form.row), &form.function);
    }
}

#[test]
fn pl03_every_admitted_form_in_an_expectation_under_rill_test() {
    let workspace = Workspace::new("pl03");
    assert_form_table_matches_the_matrix(FORMS);
    for form in FORMS {
        run_place(&workspace, &format!("pl03-{}", form.row), &form.expectation);
    }
}
