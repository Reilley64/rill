#[path = "support/installed.rs"]
mod installed;
mod support;

use compiler::analysis::AnalysisLimits;
use compiler::analysis::scalars::ScalarFindingKind;
use compiler::analysis::typed::{ResultUseBlocker, TypedCompletion, TypedReport, analyze_typed};
use compiler::loader::{InstalledRequest, Origin, load_installed};
use std::fs;

const IMPORTS: &str = "\
import std::{List, Result, Err};
import std::channel::{Receiver, Sender};
import std::convert::{into, tryInto};
import std::error::formatError;
import std::iter::iterate;
import std::mutex::LockGuard;
import std::number::ParseError;
import std::option::{Option, map as mapOption};
import std::result::{isOk, map as mapResult};
import std::shared::Shared;
";

#[test]
fn installed_boolean_matches() {
    let Some(root) = installed::child_root() else {
        installed::run_in_child(
            "installed_boolean_matches",
            installed::Install {
                std: include_str!("../../../tests/installed/typed/stdlib-sources.txt")
                    .lines()
                    .chain(
                        include_str!("../../../tests/installed/typed/routine-sources.txt").lines(),
                    )
                    .collect(),
                error_source: true,
                archive: true,
                app: &[],
            },
        );
        return;
    };

    let cases = [
        ("wildcard", "_ => {}"),
        ("unused binder", "v => {}"),
        ("acknowledged binder", "v => { let _ = v; }"),
        ("literal arms", "true => {}, false => {}"),
        ("local copy", "v => { let copy = v; let _ = copy; }"),
    ];
    for (name, arms) in cases {
        let parameters = (0..10)
            .map(|i| format!("b{i}: bool"))
            .collect::<Vec<_>>()
            .join(", ");
        let matches = (0..10)
            .map(|i| format!("match (b{i}) {{ {arms} }}; "))
            .collect::<String>();
        let source = format!("\nfunction probe({parameters}): bool {{ {matches}return true; }}\n");
        installed(&root, name, &source, checked);
    }

    for (name, statement) in [
        (
            "discarded literal result",
            "let _ = match (b@) { true => true, false => false };",
        ),
        ("discarded binder result", "let _ = match (b@) { v => v };"),
        ("unused expression result", "match (b@) { v => v };"),
    ] {
        let parameters = (0..10)
            .map(|i| format!("b{i}: bool"))
            .collect::<Vec<_>>()
            .join(", ");
        let statements = (0..10)
            .map(|i| statement.replace('@', &i.to_string()))
            .collect::<Vec<_>>()
            .join(" ");
        let source = format!("\nfunction probe({parameters}): void {{ {statements} }}\n");
        installed(&root, name, &source, checked);
    }
    for (n, pattern, helper, innermost) in [
        (11, "_", "", ""),
        (10, "_", "function noop(): void {}\n", "noop();"),
        (10, "(snapshot)", "function noop(): void {}\n", "noop();"),
    ] {
        let parameters = (0..n)
            .map(|i| format!("b{i}: bool"))
            .collect::<Vec<_>>()
            .join(", ");
        let body = (0..n).rev().fold(innermost.to_owned(), |body, i| {
            format!("match (b{i}) {{ {pattern} => {{ {body} }} }};")
        });
        let source =
            format!("\n{helper}function probe({parameters}): bool {{ {body} return true; }}\n");
        installed(&root, "nested unobserved snapshots", &source, checked);
    }
    for (name, before, scrutinee, body) in [
        ("call14", "", "b@", "noop();"),
        ("split14", "", "b@", "if (common) {}"),
        ("known14", "let known = true;", "known", "if (common) {}"),
    ] {
        let parameters = (0..14).map(|i| format!(", b{i}: bool")).collect::<String>();
        let matches = (0..14)
            .map(|i| {
                format!(
                    "match ({}) {{ v => {{ {body} }} }}; ",
                    scrutinee.replace('@', &i.to_string())
                )
            })
            .collect::<String>();
        let source = format!(
            "\nfunction noop(): void {{}}
            function probe(common: bool{parameters}): bool {{ {before} {matches}return true; }}\n"
        );
        installed(&root, name, &source, checked);
    }

    let parameters = (0..12).map(|i| format!(", b{i}: bool")).collect::<String>();
    let matches = (0..12)
        .map(|i| {
            format!(
                "match (b{i}) {{ true => {{ {arm} }}, false => {{ {arm} }} }};\n",
                arm = "invalidate(&mut current); output = match (current) { _ => current };"
            )
        })
        .collect::<String>();
    let source = format!(
        "\nfunction invalidate(flag: &mut bool): void {{}}
        function probe(flag: bool{parameters}): bool {{
            let mut current = flag; let mut output = false;
            {matches}
            return output;
        }}\n"
    );
    installed(&root, "equivalent arm-local copy classes", &source, checked);

    let bare_depths = std::cell::RefCell::new(Vec::<usize>::new());
    let grouped_depths = std::cell::RefCell::new(Vec::<usize>::new());
    for (groups, sink) in [(0usize, &bare_depths), (15usize, &grouped_depths)] {
        let source = format!(
            "\nfunction probe(flag: bool): bool {{ match (flag) {{ v => {{ {}let _ = {}v{};{} }} }}; return true; }}\n",
            "{".repeat(15),
            "(".repeat(groups),
            ")".repeat(groups),
            "}".repeat(15)
        );
        installed(&root, "written discarded read depth", &source, |report| {
            checked(report);
            sink.borrow_mut().push(report.statistics().max_depth);
        });
    }
    assert_eq!(bare_depths.borrow().len(), grouped_depths.borrow().len());
    for (bare, grouped) in bare_depths
        .borrow()
        .iter()
        .zip(grouped_depths.borrow().iter())
    {
        assert!(
            grouped > bare,
            "the grouped form is not deeper than the bare one"
        );
    }

    installed(
        &root,
        "dependent debt",
        "
        function probe(flag: bool): void {
            let debt = Err<bool,i32>(61i32);
            match (flag) { true => { let _ = debt; }, false => {} };
            if (!flag) { let _ = debt; }
        }
    ",
        checked,
    );
    installed(
        &root,
        "used match result remains correlated",
        r#"
        function probe(flag: bool): void {
            let debt = Err<bool,i32>(61i32);
            let copy = match (flag) { true => true, false => false };
            if (flag) { if (copy) { let _ = debt; } }
            else { if (!copy) { let _ = debt; } }
        }
        "#,
        checked,
    );
    installed(
        &root,
        "wildcard arm result remains correlated",
        r#"
        function probe(flag: bool): void {
            let debt = Err<bool,i32>(61i32);
            let copy = match (flag) { _ => flag };
            if (flag) { if (copy) { let _ = debt; } }
            else { if (!copy) { let _ = debt; } }
        }
        "#,
        checked,
    );
    for (name, source) in [
        (
            "nested wildcard and guard observe the same copy",
            "
            function probe(flag: bool, outer: bool): void {
                let debt = Err<bool,i32>(61i32);
                match (outer) { _ => {
                    match (flag) { _ => {
                        let copy = flag;
                        match (copy) {
                            true if flag => { let _ = debt; },
                            false if !flag => { let _ = debt; },
                            _ => {}
                        };
                    } };
                } };
            }
            ",
        ),
        (
            "wildcard arm copies through a projected alias",
            "
            type Flags = { on: bool; };
            function probe(value: Flags): void {
                let view = &value;
                let debt = Err<bool,i32>(61i32);
                let copy = match ((*view).on) { (_) => value.on };
                if ((*view).on) { if (copy) { let _ = debt; } }
                else { if (!copy) { let _ = debt; } }
            }
            ",
        ),
        (
            "wildcard copy is detached on known writeback",
            "
            function probe(flag: bool): void {
                let mut current = flag;
                let mut copy = false;
                let debt = Err<bool,i32>(61i32);
                match (current) { _ => { copy = current; current = !current; } };
                if (current) { if (!copy) { let _ = debt; } }
                else { if (copy) { let _ = debt; } }
            }
            ",
        ),
        (
            "mutable call detaches the origin but preserves equal copies",
            "
            function invalidate(flag: &mut bool): void {}
            function probe(flag: bool): void {
                let mut current = flag;
                let mut first = false;
                let mut second = false;
                let debt = Err<bool,i32>(61i32);
                match (current) { _ => { first = current; second = current; invalidate(&mut current); } };
                if (first) { if (second) { let _ = debt; } }
                else { if (!second) { let _ = debt; } }
            }
            ",
        ),
        (
            "nested loop break and continue retain the feasible copy",
            "
            function probe(flag: bool): void {
                let mut current = flag;
                let mut copy = false;
                let debt = Err<bool,i32>(61i32);
                while (true) {
                    match (current) { _ => {
                        copy = current;
                        if (copy) { break; }
                        current = true;
                        continue;
                    } };
                }
                if (copy) { let _ = debt; }
            }
            ",
        ),
        (
            "loop equality ignores fresh labels but keeps distinct copied fields",
            "
            function unknown(flag: bool): bool { return flag; }
            function probe(flag: bool, other: bool, stop: bool): void {
                let mut saved: [bool,bool,bool,bool] = [false, false, false, false];
                let debt = Err<bool,i32>(61i32);
                while (true) {
                    let left = unknown(flag);
                    let right = unknown(other);
                    match (left) { a => {
                        match (right) { b => {
                            saved = [left, right, a, b];
                            if (stop) { break; }
                            continue;
                        } };
                    } };
                }
                if (saved[0]) { if (saved[2]) { let _ = debt; } }
                else { if (!saved[2]) { let _ = debt; } }
            }
            ",
        ),
        (
            "grouped binder snapshot survives a failed guard that changes the source",
            "
            function invalidate(flag: &mut bool): bool { return false; }
            function probe(flag: bool): void {
                let mut current = flag;
                let debt = Err<bool,i32>(61i32);
                match (current) { _ => {
                    let prior = current;
                    match (current) {
                        (snapshot) if invalidate(&mut current) => { let _ = debt; return; },
                        true => { let _ = debt; },
                        false => {}
                    };
                    if (!prior) { let _ = debt; }
                } };
            }
            ",
        ),
    ] {
        installed(&root, name, source, checked);
    }
    installed(
        &root,
        "unpaid debt",
        "
        function probe(flag: bool): void {
            let debt = Err<bool,i32>(61i32);
            match (flag) { true => { let _ = debt; }, false => {} };
        }
    ",
        unpaid,
    );
    installed(
        &root,
        "replacement does not acknowledge the old false path",
        "
        function probe(flag: bool): void {
            let mut current = flag;
            let mut copy = false;
            let debt = Err<bool,i32>(61i32);
            match (current) { _ => { copy = current; current = true; } };
            if (current) { if (copy) { let _ = debt; } }
        }
        ",
        unpaid,
    );
    for (name, source) in [
        (
            "overlapping labels do not make distinct copy classes equal",
            "
            function probe(left: bool, right: bool, gate: bool): void {
                let debt = Err<bool,i32>(61i32);
                match (left) { _ => {
                    let first = left;
                    match (right) { _ => {
                        let second = right;
                        let selected = match (gate) { true => first, false => second };
                        if (first) { if (selected) { let _ = debt; } }
                        else { if (!selected) { let _ = debt; } }
                    } };
                } };
            }
            ",
        ),
        (
            "different alias targets keep separate alternatives",
            "
            function probe(left: bool, right: bool, gate: bool): void {
                let debt = Err<bool,i32>(61i32);
                let selected = match (gate) { true => &left, false => &right };
                if (left) { if (*selected) { let _ = debt; } }
                else { if (!*selected) { let _ = debt; } }
            }
            ",
        ),
        (
            "distinct debts at the same residence keep separate alternatives",
            "
            function probe(gate: bool): void {
                let debt: Result<bool,i32> = match (gate) {
                    true => Err<bool,i32>(60i32), false => Err<bool,i32>(61i32)
                };
                if (gate) { let _ = debt; }
            }
            ",
        ),
    ] {
        installed(&root, name, source, unpaid);
    }
    installed(
        &root,
        "snapshot copy and updated source",
        "
        function probe(flag: bool): void {
            let mut current = flag;
            let debt = Err<bool,i32>(61i32);
            match (current) { snapshot => {
                current = !current;
                if (snapshot) { let _ = debt; }
            } };
            if (current) { let _ = debt; }
        }
    ",
        checked,
    );

    installed(
        &root,
        "guard failure falls through with the same snapshot",
        "
        function probe(flag: bool): void {
            let debt = Err<bool,i32>(61i32);
            match (flag) { snapshot if snapshot => { let _ = debt; }, false => {}, _ => {} };
            if (!flag) { let _ = debt; }
        }
    ",
        checked,
    );

    for (name, field, target, ack, incomplete) in [
        ("Boolean projection", "", "x", "", false),
        (
            "whole record with Result",
            "owed: Result<bool,i32>;",
            "x",
            "let _ = x;",
            true,
        ),
        (
            "only Boolean field",
            "owed: Result<bool,i32>;",
            "x.on",
            "let _ = x;",
            false,
        ),
    ] {
        let target_type = if target == "x" { "Flags" } else { "bool" };
        let source = format!(
            "
            import std::routine::join;
            type Flags = {{ on: bool; {field} }};
            function mutate(value: &mut {target_type}): void {{}}
            function probe(value: Flags): void {{
                let mut x = value;
                match (x.on) {{ _ => {{ mutate(&mut {target}); }} }};
                {ack}
            }}
        "
        );
        installed(&root, name, &source, |report| {
            if incomplete {
                assert_eq!(report.completion(), TypedCompletion::Incomplete);
                assert!(report.receipt().is_none());
                let uses = report.result_use().unwrap();
                let [pending] = uses.pending() else {
                    panic!("{:?}", uses.pending())
                };
                assert_eq!(pending.blocker, ResultUseBlocker::Storage);
                assert_eq!(pending.site.span.bytes(), b"&mut x");
                assert!(uses.discards().is_empty());
            } else {
                checked(report);
            }
        });
    }

    for (name, source, check) in [
        (
            "review 35776287: wildcard arm copies the source",
            "
import std::routine::join;
function probe(flag: bool): void {
  let debt = Err<bool,i32>(61i32);
  let copy = match (flag) { _ => flag };
  if (flag) { if (copy) { let _ = debt; } }
  else { if (!copy) { let _ = debt; } }
}
",
            checked as fn(&TypedReport<'_>),
        ),
        (
            "review 35776287: nested wildcard copy observed by guards",
            "
import std::routine::join;
function probe(flag: bool, outer: bool): void {
  let debt = Err<bool,i32>(61i32);
  match (outer) { _ => {
    match (flag) { _ => {
      let copy = flag;
      match (copy) { true if flag => { let _ = debt; }, false if !flag => { let _ = debt; }, _ => {} };
    } };
  } };
}
",
            checked,
        ),
        (
            "review f67c0458: nested guarded wildcard copies the source",
            "
import std::routine::join;
function probe(flag: bool, gate: bool): void {
    let debt = Err<bool,i32>(61i32);
    let mut copy = false; match (flag) { _ => { match (gate) { _ if gate => { copy = flag; }, _ => { copy = flag; } }; } };
    if (flag) { if (copy) { let _ = debt; } }
    else { if (!copy) { let _ = debt; } }
}
",
            checked,
        ),
        (
            "review e519e598 pre: copy taken before the match",
            "
import std::routine::join;
function probe(flag: bool): void { let debt = Err<bool,i32>(61i32); let before = flag; let copy = match (flag) { _ => before }; if (flag) { if (copy) { let _ = debt; } } else { if (!copy) { let _ = debt; } } }
",
            checked,
        ),
        (
            "review e519e598 computed: alias selected by an if expression",
            "
import std::routine::join;
function probe(flag: bool, gate: bool): void { let debt = Err<bool,i32>(61i32); match (*(if (gate) &flag else &flag)) { true if flag => { let _ = debt; }, false if !flag => { let _ = debt; }, _ => {} }; }
",
            checked,
        ),
    ] {
        installed(&root, name, source, check);
    }

    for (name, source) in [("pre", PRE), ("computed", COMPUTED)] {
        installed(&root, name, source, checked);
    }

    for (name, source) in [
        ("pre: bare control", pre("let before = flag;", "before")),
        (
            "pre: grouped initializer",
            pre("let before = (flag);", "before"),
        ),
        ("pre: grouped binder", pre("let (before) = flag;", "before")),
        (
            "pre: grouped arm body",
            pre("let before = flag;", "(before)"),
        ),
        (
            "computed: grouped scrutinee",
            COMPUTED.replace(
                "match (*(if (gate) &flag else &flag))",
                "match (((*(if (gate) &flag else &flag))))",
            ),
        ),
    ] {
        installed(&root, name, &source, checked);
    }

    const AXES: [(&str, &[&str]); 4] = [
        (
            "source",
            &[
                "parameter",
                "other parameter",
                "mutable local",
                "immutable local",
                "computed alias to other place",
            ],
        ),
        ("binder", &["immutable", "mutable"]),
        (
            "before the match",
            &[
                "none",
                "write source",
                "lend source",
                "lend source by call",
                "write copy",
                "lend copy",
                "lend copy by call",
            ],
        ),
        ("another local", &["none", "write", "lend", "lend by call"]),
    ];
    let cells = boolean_copy_cells();
    for (index, (name, at, _, _)) in cells.iter().enumerate() {
        assert_eq!(at.len(), AXES.len(), "{name}");
        for ((axis, forms), form) in AXES.iter().zip(at.iter()) {
            assert!(
                forms.contains(form),
                "{name}: `{form}` is not a form of axis {axis}"
            );
        }
        for (other, other_at, _, _) in &cells[..index] {
            assert_ne!(other_at, at, "{other} and {name} share a cell");
            assert_ne!(other, name, "two cells are named {name}");
        }
    }
    for (name, _, source, outcome) in cells {
        installed(&root, name, &source, |report| match outcome {
            Outcome::Checked => checked(report),
            Outcome::Unpaid => unpaid(report),
            Outcome::Storage => pending_storage(report, name),
        });
    }

    for (name, edit, write) in [
        (
            "pre: immutable local source reassigned after the copy",
            "let before = current; current = !flag;",
            b"current = !flag;".as_slice(),
        ),
        (
            "pre: immutable local source, its parameter written after the copy",
            "let before = current; flag = !flag;",
            b"flag = !flag;".as_slice(),
        ),
    ] {
        let source = MUTABLE_SOURCE
            .replace("let mut current", "let current")
            .replace("let before = current;", edit);
        installed_read_only(&root, name, &source, write);
    }
}

enum Outcome {
    Checked,
    Unpaid,
    Storage,
}

fn boolean_copy_cells() -> Vec<(&'static str, &'static [&'static str; 4], String, Outcome)> {
    vec![
        (
            "pre: mutable binder",
            &["parameter", "mutable", "none", "none"],
            pre("let mut before = flag;", "before"),
            Outcome::Checked,
        ),
        (
            "pre: mutable source",
            &["mutable local", "immutable", "none", "none"],
            MUTABLE_SOURCE.to_owned(),
            Outcome::Checked,
        ),
        (
            "pre: immutable local source",
            &["immutable local", "immutable", "none", "none"],
            MUTABLE_SOURCE.replace("let mut current", "let current"),
            Outcome::Checked,
        ),
        (
            "pre: copy of another parameter",
            &["other parameter", "immutable", "none", "none"],
            pre("let before = other;", "before"),
            Outcome::Unpaid,
        ),
        (
            "pre: mutable binder reassigned before the match",
            &["parameter", "mutable", "write copy", "none"],
            pre("let mut before = flag; before = !flag;", "before"),
            Outcome::Unpaid,
        ),
        (
            "pre: mutable source reassigned after the copy",
            &["mutable local", "immutable", "write source", "none"],
            MUTABLE_SOURCE.replace(
                "let before = current;",
                "let before = current; current = !flag;",
            ),
            Outcome::Unpaid,
        ),
        (
            "pre: mutable copy of the source, then lent mutably (ri-px1.11.13, 2A-F1)",
            &["mutable local", "mutable", "lend copy", "none"],
            MUTABLE_SOURCE.replace(
                "let before = current;",
                "let mut before = current; let r = &mut before;",
            ),
            Outcome::Unpaid,
        ),
        (
            "pre: mutable source written, then another local written (ri-j6fm, X2)",
            &["mutable local", "immutable", "write source", "write"],
            MUTABLE_SOURCE.replace(
                "let before = current;",
                "let before = current; current = !flag; let mut z = flag; z = !flag;",
            ),
            Outcome::Unpaid,
        ),
        (
            "pre: mutable source written, then another local lent mutably (ri-j6fm, X3)",
            &["mutable local", "immutable", "write source", "lend"],
            MUTABLE_SOURCE.replace(
                "let before = current;",
                "let before = current; current = !flag; let mut z = flag; let w = &mut z;",
            ),
            Outcome::Unpaid,
        ),
        (
            "pre: mutable source lent, then another local written (ri-j6fm, 2A-F2 a)",
            &["mutable local", "immutable", "lend source", "write"],
            MUTABLE_SOURCE.replace(
                "let before = current;",
                "let before = current; let r = &mut current; let mut z = flag; z = !flag;",
            ),
            Outcome::Unpaid,
        ),
        (
            "pre: mutable copy lent, then another local written (ri-j6fm, 2A-F2 b)",
            &["mutable local", "mutable", "lend copy", "write"],
            MUTABLE_SOURCE.replace(
                "let before = current;",
                "let mut before = current; let r = &mut before; let mut z = flag; z = !flag;",
            ),
            Outcome::Unpaid,
        ),
        (
            "computed: alias selects another place",
            &["computed alias to other place", "immutable", "none", "none"],
            COMPUTED.replace("&flag else &flag", "&flag else &other"),
            Outcome::Unpaid,
        ),
        (
            "pre: mutable binder lent mutably before the match",
            &["parameter", "mutable", "lend copy by call", "none"],
            format!(
                "{FLIP}{}",
                pre("let mut before = flag; flip(&mut before);", "before")
            ),
            Outcome::Storage,
        ),
        (
            "pre: mutable source lent mutably after the copy",
            &["mutable local", "immutable", "lend source by call", "none"],
            format!(
                "{FLIP}{}",
                MUTABLE_SOURCE.replace(
                    "let before = current;",
                    "let before = current; flip(&mut current);"
                )
            ),
            Outcome::Storage,
        ),
        (
            "pre: mutable source written, then another local lent by a call (ri-j6fm, X4)",
            &["mutable local", "immutable", "write source", "lend by call"],
            format!(
                "{FLIP}{}",
                MUTABLE_SOURCE.replace(
                    "let before = current;",
                    "let before = current; current = !flag; let mut z = flag; flip(&mut z);"
                )
            ),
            Outcome::Storage,
        ),
    ]
}

fn pending_storage(report: &TypedReport<'_>, name: &str) {
    assert_eq!(report.completion(), TypedCompletion::Incomplete, "{name}");
    assert!(report.receipt().is_none());
    let uses = report.result_use().unwrap();
    let [pending] = uses.pending() else {
        panic!("{:?}", uses.pending())
    };
    assert_eq!(pending.blocker, ResultUseBlocker::Storage);
    assert_eq!(pending.site.span.bytes(), b"*value = !*value;", "{name}");
    let discards = report.result_use().unwrap().discards();
    assert_eq!(discards.len(), 1, "{name}");
    assert_eq!(discards[0].code(), "R0103", "{name}");
}

const MUTABLE_SOURCE: &str = "
function probe(flag: bool): void {
  let debt = Err<bool,i32>(61i32);
  let mut current = flag;
  let before = current;
  let copy = match (current) { _ => before };
  if (current) { if (copy) { let _ = debt; } } else { if (!copy) { let _ = debt; } }
}
";

const FLIP: &str = "
function flip(value: &mut bool): void { *value = !*value; }
";

const PRE: &str = "
function probe(flag: bool): void { let debt = Err<bool,i32>(61i32); let before = flag; let copy = match (flag) { _ => before }; if (flag) { if (copy) { let _ = debt; } } else { if (!copy) { let _ = debt; } } }
";

const COMPUTED: &str = "
function probe(flag: bool, other: bool, gate: bool): void { let debt = Err<bool,i32>(61i32); match (*(if (gate) &flag else &flag)) { true if flag => { let _ = debt; }, false if !flag => { let _ = debt; }, _ => {} }; }
";

fn pre(binding: &str, arm: &str) -> String {
    format!(
        "
function probe(flag: bool, other: bool): void {{ let debt = Err<bool,i32>(61i32); {binding} let copy = match (flag) {{ _ => {arm} }}; if (flag) {{ if (copy) {{ let _ = debt; }} }} else {{ if (!copy) {{ let _ = debt; }} }} }}
"
    )
}

fn checked(report: &TypedReport<'_>) {
    assert_eq!(
        report.completion(),
        TypedCompletion::Checked,
        "{:?}",
        report.result_use()
    );
    assert!(report.receipt().is_some());
}

fn unpaid(report: &TypedReport<'_>) {
    assert_eq!(report.completion(), TypedCompletion::SourceRejected);
    assert!(report.receipt().is_none());
    let uses = report.result_use().unwrap();
    let [discard] = uses.discards() else {
        panic!("{:?}", uses.discards())
    };
    assert_eq!(
        (discard.code(), discard.origin.span.bytes()),
        ("R0103", b"Err<bool,i32>(61i32)".as_slice())
    );
    assert!(uses.pending().is_empty());
}

fn installed(root: &std::path::Path, name: &str, source: &str, check: impl Fn(&TypedReport<'_>)) {
    let entry = root.join("app/main.rill");
    fs::write(&entry, format!("{IMPORTS}{source}")).unwrap();
    for test_mode in [false, true] {
        let graph = load_installed(InstalledRequest {
            entry: entry.clone(),
            target: env!("RILL_ANALYSIS_TARGET").into(),
            test_mode,
            limits: Default::default(),
            options: Default::default(),
        })
        .unwrap();
        let report = analyze_typed(&graph, AnalysisLimits::default())
            .expect_finished("the typed run finishes");
        assert!(
            !report
                .bodies()
                .findings()
                .iter()
                .any(|f| f.site.module.origin == Origin::Application),
            "{name}, test={test_mode}: {:?}",
            report.bodies().findings()
        );
        eprintln!("{name}, test={test_mode}: {:?}", report.statistics());
        check(&report);
    }
}

fn installed_read_only(root: &std::path::Path, name: &str, source: &str, write: &[u8]) {
    let entry = root.join("app/main.rill");
    fs::write(&entry, format!("{IMPORTS}{source}")).unwrap();
    for test_mode in [false, true] {
        let graph = load_installed(InstalledRequest {
            entry: entry.clone(),
            target: env!("RILL_ANALYSIS_TARGET").into(),
            test_mode,
            limits: Default::default(),
            options: Default::default(),
        })
        .unwrap();
        let report = analyze_typed(&graph, AnalysisLimits::default())
            .expect_finished("the typed run finishes");
        eprintln!("{name}, test={test_mode}: {:?}", report.statistics());
        let check = |report: &TypedReport<'_>| {
            let found: Vec<_> = report
                .bodies()
                .findings()
                .iter()
                .filter(|f| f.site.module.origin == Origin::Application)
                .map(|f| (f.kind, f.site.span.bytes()))
                .collect();
            assert_eq!(found, [(ScalarFindingKind::ReadOnly, write)], "{name}");
            assert_eq!(report.completion(), TypedCompletion::Incomplete, "{name}");
            assert!(report.receipt().is_none(), "{name}");
        };
        check(&report);
    }
}
