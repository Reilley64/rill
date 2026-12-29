#[path = "support/installed.rs"]
mod installed;
mod support;

use compiler::analysis::{AnalysisLimits, Run, typed::analyze_typed};
use compiler::loader::{self, InstalledRequest, Limits};
use std::{fs, path::PathBuf};

const IMPORTS: &str = r#"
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
    "#;

fn probe_root(test: &str) -> Option<PathBuf> {
    if let Some(root) = installed::child_root() {
        return Some(root);
    }
    installed::run_in_child(
        test,
        installed::Install {
            std: include_str!("../../../tests/installed/typed/stdlib-sources.txt")
                .lines()
                .collect(),
            error_source: true,
            archive: true,
            app: &[],
        },
    );
    None
}

fn statistics(root: &PathBuf, tag: &str, source: &str) -> (usize, usize) {
    let entry = root.join("app/main.rill");
    fs::write(&entry, format!("{IMPORTS}\n{source}")).unwrap();
    let graph = loader::load_installed(InstalledRequest {
        entry: entry.into(),
        target: env!("RILL_ANALYSIS_TARGET").into(),
        options: Default::default(),
        test_mode: false,
        limits: Limits::default(),
    })
    .unwrap();
    match analyze_typed(&graph, AnalysisLimits::default()) {
        Run::Finished(report) => {
            let statistics = report.statistics();
            (statistics.work, statistics.entries)
        }
        Run::ResourceLimit(limited) => {
            let statistics = limited.statistics();
            panic!(
                "{tag} reached the analysis limit at work {} entries {}",
                statistics.work, statistics.entries
            )
        }
    }
}

fn nested_payload(k: usize) -> String {
    let params = (0..k)
        .map(|i| format!("e{i}: S"))
        .collect::<Vec<_>>()
        .join(", ");
    let args = (0..k).map(|_| "S.Empty").collect::<Vec<_>>().join(", ");
    let mut inner = "0".to_string();
    for i in (0..k).rev() {
        inner = format!("match (e{i}) {{ S.Circle(r{i}) => {inner}, S.Empty => {i} }}");
    }
    format!(
        "enum S {{ Circle(i32), Empty }}\nfunction f({params}): i32 {{ return {inner}; }}\nlet a = f({args});\n"
    )
}

fn nested_unit(k: usize) -> String {
    let params = (0..k)
        .map(|i| format!("e{i}: C"))
        .collect::<Vec<_>>()
        .join(", ");
    let args = (0..k).map(|_| "C.Red").collect::<Vec<_>>().join(", ");
    let mut inner = "0".to_string();
    for i in (0..k).rev() {
        inner = format!("match (e{i}) {{ C.Red => {inner}, C.Green => {i} }}");
    }
    format!(
        "enum C {{ Red, Green }}\nfunction f({params}): i32 {{ return {inner}; }}\nlet a = f({args});\n"
    )
}

fn sequence(k: usize) -> String {
    let params = (0..k)
        .map(|i| format!("e{i}: S"))
        .collect::<Vec<_>>()
        .join(", ");
    let args = (0..k).map(|_| "S.Empty").collect::<Vec<_>>().join(", ");
    let body = (0..k)
        .map(|i| format!("t = match (e{i}) {{ S.Circle(r{i}) => r{i}, S.Empty => 0 }};"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "enum S {{ Circle(i32), Empty }}\nfunction f({params}): i32 {{\nlet mut t: i32 = 0;\n{body}\nreturn t;\n}}\nlet a = f({args});\n"
    )
}

fn sequence_wide(k: usize, variants: usize) -> String {
    let enum_body = (0..variants)
        .map(|v| format!("V{v}(i32)"))
        .collect::<Vec<_>>()
        .join(", ");
    let params = (0..k)
        .map(|i| format!("e{i}: W"))
        .collect::<Vec<_>>()
        .join(", ");
    let args = (0..k)
        .map(|_| "W.V0(1i32)")
        .collect::<Vec<_>>()
        .join(", ");
    let body = (0..k)
        .map(|i| {
            let arms = (0..variants)
                .map(|v| format!("W.V{v}(q{i}x{v}) => {v}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("t = match (e{i}) {{ {arms} }};")
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "enum W {{ {enum_body} }}\nfunction f({params}): i32 {{\nlet mut t: i32 = 0;\n{body}\nreturn t;\n}}\nlet a = f({args});\n"
    )
}

fn single_match(variants: usize) -> String {
    let enum_body = (0..variants)
        .map(|v| format!("V{v}(i32)"))
        .collect::<Vec<_>>()
        .join(", ");
    let arms = (0..variants)
        .map(|v| format!("W.V{v}(x) => x"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "enum W {{ {enum_body} }}\nfunction f(e: W): i32 {{ return match (e) {{ {arms} }}; }}\nlet y = f(W.V0(1i32));\n"
    )
}

#[test]
fn nested_owned_enum_matches_grow_with_their_match_count() {
    let Some(root) = probe_root("nested_owned_enum_matches_grow_with_their_match_count") else {
        return;
    };
    let small = statistics(&root, "nested-5", &nested_payload(5));
    let middle = statistics(&root, "nested-8", &nested_payload(8));
    let large = statistics(&root, "nested-10", &nested_payload(10));
    assert!(
        middle.1 * 2 <= small.1 * 3,
        "8 nested matches hold {} entries against {} at 5: the product of variants, not the match count",
        middle.1,
        small.1
    );
    assert!(
        large.1 * 2 <= small.1 * 3,
        "10 nested matches hold {} entries against {} at 5",
        large.1,
        small.1
    );
}

#[test]
fn sequential_owned_enum_matches_grow_with_their_match_count() {
    let Some(root) = probe_root("sequential_owned_enum_matches_grow_with_their_match_count") else {
        return;
    };
    let small = statistics(&root, "sequence-4", &sequence(4));
    let middle = statistics(&root, "sequence-8", &sequence(8));
    let large = statistics(&root, "sequence-16", &sequence(16));
    assert!(
        middle.1 * 2 <= small.1 * 3,
        "8 matches in sequence hold {} entries against {} at 4",
        middle.1,
        small.1
    );
    assert!(
        large.1 * 2 <= small.1,
        "16 matches in sequence hold {} entries against {} at 4",
        large.1,
        small.1
    );
}

#[test]
fn the_table_rows_that_reach_the_limit_finish() {
    let Some(root) = probe_root("the_table_rows_that_reach_the_limit_finish") else {
        return;
    };
    statistics(&root, "unit-nested-16", &nested_unit(16));
    statistics(&root, "sequence-wide-4x10", &sequence_wide(4, 10));
}

#[test]
fn owned_enum_match_work_rises_with_the_variant_count_not_its_square() {
    let Some(root) = probe_root("owned_enum_match_work_rises_with_the_variant_count_not_its_square")
    else {
        return;
    };
    let small = statistics(&root, "match-25", &single_match(25));
    let middle = statistics(&root, "match-50", &single_match(50));
    let large = statistics(&root, "match-100", &single_match(100));
    let widest = statistics(&root, "match-130", &single_match(130));
    let first = middle.0 - small.0;
    let second = large.0 - middle.0;
    let third = widest.0 - large.0;
    assert!(
        second <= first * 5,
        "work rises by {second} over the next 50 variants against {first} over the first 25: it rises with the square of the count"
    );
    assert!(
        third <= first * 6,
        "work rises by {third} over the last 30 variants against {first} over the first 25"
    );
}