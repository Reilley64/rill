#[path = "support/installed.rs"]
mod installed;
mod support;

use compiler::analysis::{AnalysisLimits, Run, typed::analyze_typed};
use compiler::loader::{self, InstalledRequest, Limits};
use std::{
    fs,
    path::{Path, PathBuf},
};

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

fn statistics(root: &Path, tag: &str, source: &str) -> (usize, usize) {
    let entry = root.join("app/main.rill");
    fs::write(&entry, format!("{IMPORTS}\n{source}")).unwrap();
    let graph = loader::load_installed(InstalledRequest {
        entry,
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
    let args = (0..k).map(|_| "W.V0(1i32)").collect::<Vec<_>>().join(", ");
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
    let first = statistics(&root, "nested-5", &nested_payload(5));
    let second = statistics(&root, "nested-6", &nested_payload(6));
    let third = statistics(&root, "nested-8", &nested_payload(8));
    assert!(
        (third.1 - second.1) <= (second.1 - first.1) * 4,
        "the last 2 of the nested matches add {} entries against {} for the 5th to 6th: the entries grow with the product of variants, not with the match count",
        third.1 - second.1,
        second.1 - first.1
    );
}

#[test]
fn sequential_owned_enum_matches_grow_with_their_match_count() {
    let Some(root) = probe_root("sequential_owned_enum_matches_grow_with_their_match_count") else {
        return;
    };
    let first = statistics(&root, "sequence-4", &sequence(4));
    let second = statistics(&root, "sequence-6", &sequence(6));
    let third = statistics(&root, "sequence-8", &sequence(8));
    assert!(
        (third.1 - second.1) <= (second.1 - first.1) * 2,
        "the last 2 matches in sequence add {} entries against {} for the 4th to 6th: the entries grow with the product of variants, not with the match count",
        third.1 - second.1,
        second.1 - first.1
    );
}

#[test]
fn a_ten_variant_sequence_grows_with_their_match_count() {
    let Some(root) = probe_root("a_ten_variant_sequence_grows_with_their_match_count") else {
        return;
    };
    let first = statistics(&root, "sequence-wide-2x10", &sequence_wide(2, 10));
    let second = statistics(&root, "sequence-wide-3x10", &sequence_wide(3, 10));
    let third = statistics(&root, "sequence-wide-4x10", &sequence_wide(4, 10));
    assert!(
        (third.1 - second.1) <= (second.1 - first.1) * 2,
        "the last match of the ten-variant sequence adds {} entries against {} for the second to third",
        third.1 - second.1,
        second.1 - first.1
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
fn owned_enum_match_work_stays_below_a_scan_repeated_for_each_variant() {
    let Some(root) =
        probe_root("owned_enum_match_work_stays_below_a_scan_repeated_for_each_variant")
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
        "work rises by {second} over the next 50 variants against {first} over the first 25: that is the growth of a scan repeated for each variant of the enum"
    );
    assert!(
        third <= first * 6,
        "work rises by {third} over the last 30 variants against {first} over the first 25: that is the growth of a scan repeated for each variant of the enum"
    );
}

fn parameter_declarations(k: usize, ty: &str) -> String {
    let params = (0..k)
        .map(|i| format!("e{i}: {ty}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("function f({params}): i32 {{ return 1i32; }}\n")
}

fn entries_per_parameter(root: &Path, tag: &str, source: impl Fn(usize) -> String) -> Vec<usize> {
    (3..=5)
        .map(|k| statistics(root, &format!("{tag}-{k}"), &source(k)).1)
        .collect()
}

fn last_increment(growth: &[usize]) -> usize {
    growth[growth.len() - 1] - growth[growth.len() - 2]
}

#[test]
fn parameters_of_owned_enums_holding_a_borrowed_list_keep_the_fork() {
    let Some(root) = probe_root("parameters_of_owned_enums_holding_a_borrowed_list_keep_the_fork")
    else {
        return;
    };
    let plain = entries_per_parameter(&root, "plain-enum", |k| {
        format!(
            "enum C {{ Red, Green }}\n{}",
            parameter_declarations(k, "C")
        )
    });
    let referenced = entries_per_parameter(&root, "option-ref", |k| {
        parameter_declarations(k, "Option<&i32>")
    });
    let list = entries_per_parameter(&root, "option-list-iter", |k| {
        format!(
            "import std::iter::ListIter;\n{}",
            parameter_declarations(k, "Option<ListIter<i32>>")
        )
    });
    let plain_inc = last_increment(&plain);
    let referenced_inc = last_increment(&referenced);
    let list_inc = last_increment(&list);
    assert!(
        list_inc > plain_inc * 4 && list_inc < referenced_inc * 4,
        "the last Option<ListIter<i32>> parameter adds {list_inc} entries against {plain_inc} for a plain enum and {referenced_inc} for Option<&i32>: a borrowed list inside an owned enum keeps the per-variant fork, as a reference does"
    );
}

#[test]
fn a_reference_earlier_in_a_parameter_does_not_fork_a_later_enum() {
    let Some(root) = probe_root("a_reference_earlier_in_a_parameter_does_not_fork_a_later_enum")
    else {
        return;
    };
    let plain = entries_per_parameter(&root, "plain-enum", |k| {
        format!(
            "enum C {{ Red, Green }}\n{}",
            parameter_declarations(k, "C")
        )
    });
    let referenced = entries_per_parameter(&root, "option-ref", |k| {
        parameter_declarations(k, "Option<&i32>")
    });
    let tuple = entries_per_parameter(&root, "ref-then-enum", |k| {
        format!(
            "enum C {{ Red, Green }}\n{}",
            parameter_declarations(k, "[&i32, C]")
        )
    });
    let plain_inc = last_increment(&plain);
    let referenced_inc = last_increment(&referenced);
    let tuple_inc = last_increment(&tuple);
    assert!(
        tuple_inc <= plain_inc * 4 && tuple_inc < referenced_inc / 4,
        "the last [&i32, C] parameter adds {tuple_inc} entries against {plain_inc} for a plain enum and {referenced_inc} for Option<&i32>: the reference stays in its own tuple, so the enum after it does not fork per variant"
    );
}

fn marked_calls(k: usize) -> String {
    let body = (0..k)
        .map(|i| {
            format!("let c{i} = g(&flag); t = match (c{i}) {{ C.Red => {i}i32, C.Green => t }};")
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "enum C {{ Red, Green }}\nfunction g(s: &bool): C {{ return C.Red; }}\nfunction f(): i32 {{\nlet flag = true;\nlet mut t: i32 = 0;\n{body}\nreturn t;\n}}\nlet y = f();\n"
    )
}

#[test]
fn marked_call_results_matched_in_sequence_grow_with_their_match_count() {
    let Some(root) =
        probe_root("marked_call_results_matched_in_sequence_grow_with_their_match_count")
    else {
        return;
    };
    let first = statistics(&root, "calls-ref-4", &marked_calls(4));
    let second = statistics(&root, "calls-ref-8", &marked_calls(8));
    let third = statistics(&root, "calls-ref-12", &marked_calls(12));
    let fourth = statistics(&root, "calls-ref-16", &marked_calls(16));
    let inc1 = second.1 - first.1;
    let inc2 = third.1 - second.1;
    let inc3 = fourth.1 - third.1;
    assert!(
        inc2 <= inc1 * 2 && inc3 <= inc2 * 2,
        "each further four marked call results matched in sequence add {} then {} then {} entries: the entries grow with the number of matches, not with the mark each call result carries",
        inc1,
        inc2,
        inc3
    )
}

#[test]
fn an_outer_enum_over_a_referencing_tuple_keeps_its_fork() {
    let Some(root) = probe_root("an_outer_enum_over_a_referencing_tuple_keeps_its_fork") else {
        return;
    };
    let plain = entries_per_parameter(&root, "plain-enum", |k| {
        format!(
            "enum C {{ Red, Green }}\n{}",
            parameter_declarations(k, "C")
        )
    });
    let referenced = entries_per_parameter(&root, "option-ref", |k| {
        parameter_declarations(k, "Option<&i32>")
    });
    let nested = entries_per_parameter(&root, "option-ref-then-enum", |k| {
        format!(
            "enum C {{ Red, Green }}\n{}",
            parameter_declarations(k, "Option<[&i32, C]>")
        )
    });
    let plain_inc = last_increment(&plain);
    let referenced_inc = last_increment(&referenced);
    let nested_inc = last_increment(&nested);
    assert!(
        nested_inc > plain_inc * 4 && nested_inc < referenced_inc * 4,
        "the last Option<[&i32, C]> parameter adds {nested_inc} entries against {plain_inc} for a plain enum and {referenced_inc} for Option<&i32>: the inner enum restores the outer borrows, so the outer enum keeps its fork"
    );
}
