use super::*;
use compiler::analysis::Statistics;
use compiler::analysis::ownership::{GraphCompletion, analyze_ownership};

const SIBLINGS: &str = r#"
type Pair = { left: i32; right: i32 };
type Wide = { left: i64; right: i64 };
type Outer = { inner: Pair; extra: i32 };
function nested(outer: Outer): i32 { return outer.inner.left + outer.extra; }
function nestedGrouped(outer: Outer): i32 { return ((outer.inner.left)) + ((outer.extra)); }
function wide(pair: Wide): i64 { return pair.left + pair.right; }
function wideGrouped(pair: Wide): i64 { return ((pair.left)) + ((pair.right)); }
function product(pair: Pair): i32 { return pair.left * 10i32 + pair.right; }
function literal(pair: Pair): i32 { return pair.left + 1i32; }
function lent(pair: &Pair): i32 { return pair.left + pair.right; }
function lentGrouped(pair: &Pair): i32 { return ((pair.left)) + ((pair.right)); }
"#;

const WRITE_SIBLINGS: &str = r#"
type Pair = { left: i32; right: i32 };
type Outer = { inner: Pair; extra: i32 };
function touch(pair: &mut Pair): void {}
function localScalar(): i32 {
  let mut value = 1i32;
  let view = &mut value;
  *view += 1i32;
  return value;
}
function nestedField(): i32 {
  let mut outer = Outer { inner: Pair { left: 1, right: 2 }, extra: 3 };
  let view = &mut outer.inner.left;
  *view += 1i32;
  return outer.extra;
}
function groupedTarget(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let left = &mut pair.left;
  (*left) += 1i32;
  return pair.right;
}
function groupedDescriptor(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let left = &mut pair.left;
  *(left) += 1i32;
  return pair.right;
}
function groupedOperand(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let left = &mut pair.left;
  *left += (1i32);
  return pair.right;
}
function computedOperand(step: i32): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let left = &mut pair.left;
  *left += step;
  return pair.right;
}
function throughWholeLoan(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let whole = &mut pair;
  let left = &mut whole.left;
  *left += 1i32;
  return 1i32;
}
function wholeLoanCalled(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let whole = &mut pair;
  let left = &mut pair.left;
  *left += 1i32;
  touch(whole);
  return 1i32;
}
function wholeLoanRead(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let whole = &mut pair;
  let left = &mut pair.left;
  *left += 1i32;
  let right = whole.right;
  return right;
}
"#;

const SUPPORTED: &str = r#"
type Pair = { left: i32; right: i32 };
function bare(): i32 {
  let pair = Pair { left: 1, right: 2 };
  return pair.left + pair.right;
}
"#;

fn statistics(work: usize, entries: usize, max_depth: usize) -> Statistics {
    Statistics {
        work,
        entries,
        max_depth,
    }
}

fn caps(stats: Statistics) -> (AnalysisLimits, [AnalysisLimits; 3]) {
    let exact = AnalysisLimits {
        max_work: stats.work,
        max_entries: stats.entries,
        max_depth: stats.max_depth,
    };
    (
        exact,
        [
            AnalysisLimits {
                max_work: stats.work - 1,
                ..exact
            },
            AnalysisLimits {
                max_entries: stats.entries - 1,
                ..exact
            },
            AnalysisLimits {
                max_depth: stats.max_depth - 1,
                ..exact
            },
        ],
    )
}

fn named<'g>(module: &'g loader::Module, name: &str) -> &'g loader::Declaration {
    module
        .declarations
        .iter()
        .find(|d| d.name.as_deref() == Some(name))
        .unwrap()
}

type Row = (&'static str, usize, usize, usize, &'static str);

fn keeps_parent_caps(
    test: &str,
    source: &'static str,
    parent: Option<Statistics>,
    graph_stats: Statistics,
    rows: &[Row],
) {
    probe(test, source, |_, module, receipt| {
        check_incomplete_rows(module, receipt, parent, graph_stats, rows);
    });
}

fn assert_parent_measurement(parent: Statistics, graph: Statistics) {
    let one_short = |work, entries, max_depth| Statistics {
        work: graph.work - work,
        entries: graph.entries - entries,
        max_depth: graph.max_depth - max_depth,
    };
    let own = [
        graph,
        one_short(1, 0, 0),
        one_short(0, 1, 0),
        one_short(0, 0, 1),
    ];
    assert!(
        !own.contains(&parent),
        "parent {parent:?} is a cap of the candidate's own cost, not the parent's measurement: pass None when the parent did not move"
    );
    assert!(
        parent.work < graph.work
            || parent.entries < graph.entries
            || parent.max_depth < graph.max_depth,
        "parent {parent:?} does not fall short of the candidate's cost {graph:?} on any axis, so its cap cannot give ResourceLimit"
    );
}

fn check_incomplete_rows<'g>(
    module: &'g loader::Module,
    receipt: &TypedReceipt<'_, 'g>,
    parent: Option<Statistics>,
    graph_stats: Statistics,
    rows: &[Row],
) {
    if let Some(parent) = parent {
        assert_parent_measurement(parent, graph_stats);
        crate::limit::assert_graph_limit(&analyze_ownership(receipt, caps(parent).0));
    }
    let (exact, short) = caps(graph_stats);
    let graph = analyze_ownership(receipt, exact).expect_finished("the ownership run finishes");
    assert_eq!(graph.completion(), GraphCompletion::Incomplete);
    crate::limit::assert_stats(&graph, graph_stats, "");
    for cap in short {
        crate::limit::assert_graph_limit(&analyze_ownership(receipt, cap));
    }
    for &(name, work, entries, depth, expected) in rows {
        let decl = named(module, name);
        let query_raw = |cap| lower_body(receipt, module, &decl.id, cap).unwrap();
        let query = |cap| query_raw(cap).expect_finished("the body lowering finishes");
        let stats = statistics(work, entries, depth);
        let (exact, short) = caps(stats);
        let target = query(exact);
        assert_eq!(target.completion(), Completion::Incomplete, "{name}");
        crate::limit::assert_stats(&target, stats, name);
        assert!(target.mir().is_none() && target.findings().is_empty());
        assert_eq!(
            target.blocked_at().unwrap().span.bytes(),
            expected.as_bytes(),
            "{name}"
        );
        let root = graph
            .roots()
            .iter()
            .find(|r| r.site().module == &module.key && r.site().node == decl.node)
            .unwrap();
        assert_eq!(root.ordinary_completion(), Completion::Incomplete, "{name}");
        assert!(root.ordinary_mir().is_none());
        assert_eq!(root.blocked_at().unwrap().span.bytes(), expected.as_bytes());
        for cap in short {
            let limited = query_raw(cap);
            crate::limit::assert_body_limit(&limited);
        }
    }
}

fn checked_rows(
    module: &loader::Module,
    receipt: &TypedReceipt<'_, '_>,
    rows: &[(&str, Statistics, Statistics)],
) {
    let graph = analyze_ownership(receipt, AnalysisLimits::default())
        .expect_finished("the ownership run finishes");
    for &(name, old, stats) in rows {
        let decl = named(module, name);
        let query_raw = |cap| lower_body(receipt, module, &decl.id, cap).unwrap();
        crate::limit::assert_body_limit(&query_raw(caps(old).0));
        let (exact, short) = caps(stats);
        let target = query_raw(exact).expect_finished("the body lowering finishes");
        assert_eq!(target.completion(), Completion::Checked, "{name}");
        crate::limit::assert_stats(&target, stats, name);
        assert!(target.findings().is_empty() && target.blocked_at().is_none());
        assert!(target.mir().is_some());
        let root = graph
            .roots()
            .iter()
            .find(|r| r.site().module == &module.key && r.site().node == decl.node)
            .unwrap();
        assert_eq!(root.ordinary_completion(), Completion::Checked, "{name}");
        for cap in short {
            crate::limit::assert_body_limit(&query_raw(cap));
        }
    }
}

#[test]
fn unsupported_field_arithmetic_keeps_its_parent_caps_and_sites() {
    probe(
        "o05_field_arithmetic::unsupported_field_arithmetic_keeps_its_parent_caps_and_sites",
        SIBLINGS,
        |_, module, receipt| {
            crate::limit::assert_graph_limit(&analyze_ownership(
                receipt,
                caps(statistics(200_052, 5_651, 5)).0,
            ));
            check_incomplete_rows(
                module,
                receipt,
                Some(statistics(199_691, 5_590, 5)),
                statistics(200_876, 6_065, 5),
                &[
                    ("nested", 2770, 223, 3, "outer.inner.left + outer.extra"),
                    (
                        "nestedGrouped",
                        2770,
                        223,
                        3,
                        "((outer.inner.left)) + ((outer.extra))",
                    ),
                    ("wide", 2408, 164, 3, "pair.left + pair.right"),
                    (
                        "wideGrouped",
                        2408,
                        164,
                        3,
                        "((pair.left)) + ((pair.right))",
                    ),
                    ("lent", 2052, 105, 3, "pair.left + pair.right"),
                    (
                        "lentGrouped",
                        2052,
                        105,
                        3,
                        "((pair.left)) + ((pair.right))",
                    ),
                ],
            );
            checked_rows(
                module,
                receipt,
                &[
                    (
                        "product",
                        statistics(2408, 164, 3),
                        statistics(2891, 405, 5),
                    ),
                    (
                        "literal",
                        statistics(2408, 164, 3),
                        statistics(2749, 337, 4),
                    ),
                ],
            );
        },
    );
}

#[test]
fn field_addition_checks_with_exact_and_one_short_caps() {
    probe(
        "o05_field_arithmetic::field_addition_checks_with_exact_and_one_short_caps",
        SUPPORTED,
        |_, module, receipt| {
            let decl = named(module, "bare");
            let query_raw = |cap| lower_body(receipt, module, &decl.id, cap).unwrap();
            let query = |cap| query_raw(cap).expect_finished("the body lowering finishes");
            let stats = statistics(2736, 328, 4);
            let (exact, short) = caps(stats);
            let target = query(exact);
            assert_eq!(target.completion(), Completion::Checked);
            crate::limit::assert_stats(&target, stats, "");
            assert!(target.findings().is_empty() && target.blocked_at().is_none());
            let ops: Vec<_> = linear(target.mir().unwrap(), target.mir().unwrap().entry)
                .into_iter()
                .filter_map(|op| match op {
                    Operation::Copy { from, .. } => from
                        .field()
                        .map(|f| format!("copy {}", f.name.as_deref().unwrap_or("?"))),
                    Operation::CheckedI32Add { .. } => Some("add".to_string()),
                    _ => None,
                })
                .collect();
            assert_eq!(ops, ["copy left", "copy right", "add"]);
            for cap in short {
                let limited = query_raw(cap);
                crate::limit::assert_body_limit(&limited);
            }
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = graph
                .roots()
                .iter()
                .find(|r| r.site().module == &module.key && r.site().node == decl.node)
                .unwrap();
            assert_eq!(root.ordinary_completion(), Completion::Checked);
        },
    );
}

#[test]
fn unsupported_field_reborrow_writes_keep_their_parent_caps_and_sites() {
    keeps_parent_caps(
        "o05_field_arithmetic::unsupported_field_reborrow_writes_keep_their_parent_caps_and_sites",
        WRITE_SIBLINGS,
        Some(statistics(205722, 5894, 5)),
        statistics(206083, 5955, 5),
        &[
            ("localScalar", 2231, 196, 3, "*view += 1i32;"),
            ("nestedField", 2956, 314, 3, "*view += 1i32;"),
            ("groupedTarget", 2591, 255, 3, "(*left) += 1i32;"),
            ("groupedDescriptor", 2591, 255, 3, "*(left) += 1i32;"),
            ("groupedOperand", 2591, 255, 3, "*left += (1i32);"),
            ("computedOperand", 2598, 261, 3, "*left += step;"),
            ("throughWholeLoan", 2595, 260, 3, "*left += 1i32;"),
            ("wholeLoanCalled", 2612, 264, 3, "whole"),
            ("wholeLoanRead", 2612, 265, 3, "whole.right"),
        ],
    );
}

#[test]
fn separate_borrows_both_fields_then_writes_through_each_descriptor() {
    probe(
        "o05_field_arithmetic::separate_borrows_both_fields_then_writes_through_each_descriptor",
        SEPARATE,
        |_, module, receipt| {
            let decl = named(module, "separate");
            let target = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                .unwrap()
                .expect_finished("the body lowering finishes");
            assert_eq!(target.completion(), Completion::Checked);
            assert!(target.findings().is_empty() && target.blocked_at().is_none());
            let mir = target.mir().unwrap();
            let mut installs = Vec::new();
            let ops: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter_map(|op| match op {
                    Operation::Borrow {
                        source,
                        exclusive: true,
                        ..
                    } => source
                        .field()
                        .map(|f| format!("borrow {}", f.name.as_deref().unwrap_or("?"))),
                    Operation::Dereference(_) => Some("read".to_string()),
                    Operation::CheckedI32Add { .. } => Some("add".to_string()),
                    Operation::InstallThrough { descriptor, .. } => {
                        installs.push(descriptor.root.node);
                        Some("install".to_string())
                    }
                    Operation::Copy { from, .. } => from
                        .field()
                        .map(|f| format!("copy {}", f.name.as_deref().unwrap_or("?"))),
                    _ => None,
                })
                .collect();
            assert_eq!(
                ops,
                [
                    "borrow left",
                    "borrow right",
                    "read",
                    "add",
                    "install",
                    "read",
                    "add",
                    "install",
                    "copy left",
                    "copy right",
                    "add"
                ]
            );
            assert_ne!(installs[0], installs[1], "one descriptor per field");
        },
    );
}

const SEPARATE: &str = r#"
type Pair = { left: i32; right: i32 };
function separate(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let left = &mut pair.left;
  let right = &mut pair.right;
  *left += 1i32;
  *right += 2i32;
  return pair.left + pair.right;
}
"#;

fn stays_incomplete(
    test: &str,
    source: &'static str,
    parent: Option<Statistics>,
    graph: Statistics,
    row: Row,
) {
    probe(test, source, |_, module, receipt| {
        check_incomplete_rows(module, receipt, parent, graph, &[row]);
    });
}

#[test]
fn local_descriptor_write_through_another_binding_stays_incomplete_at_the_parent_caps() {
    stays_incomplete(
        "o05_field_arithmetic::local_descriptor_write_through_another_binding_stays_incomplete_at_the_parent_caps",
        r#"
type Holder = { x: i32 };
function viaOther(p: &mut i32): void {
  let mut h = Holder { x: 1i32 };
  let e = &mut h.x;
  let d = p;
  *d += 1i32;
}
"#,
        Some(statistics(191325, 5018, 5)),
        statistics(191686, 5079, 5),
        ("viaOther", 2273, 103, 2, "*d += 1i32;"),
    );
}

#[test]
fn local_descriptor_write_through_a_reborrow_stays_incomplete_at_the_parent_caps() {
    stays_incomplete(
        "o05_field_arithmetic::local_descriptor_write_through_a_reborrow_stays_incomplete_at_the_parent_caps",
        r#"
type Holder = { x: i32 };
function viaReborrow(p: &mut i32): void {
  let mut h = Holder { x: 1i32 };
  let e = &mut h.x;
  let d = &mut *p;
  *d += 1i32;
}
"#,
        Some(statistics(191449, 5020, 5)),
        statistics(191810, 5081, 5),
        ("viaReborrow", 2277, 105, 2, "*d += 1i32;"),
    );
}

fn outline_of(test: &str, source: &str, name: &'static str, expected: &'static [&'static str]) {
    probe(test, source, |_, module, receipt| {
        let decl = named(module, name);
        let target = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
            .unwrap()
            .expect_finished("the body lowering finishes");
        assert_eq!(target.completion(), Completion::Checked, "{name}");
        let path = outline(target.mir().unwrap());
        assert_eq!(path[..expected.len()], *expected, "{name}");
    });
}

#[test]
fn field_addition_ends_the_left_scratch_before_the_right() {
    outline_of(
        "o05_field_arithmetic::field_addition_ends_the_left_scratch_before_the_right",
        r#"
type Pair = { left: i32; right: i32 };
function sum(pair: Pair): i32 { return pair.left + pair.right; }
"#,
        "sum",
        &[
            "Copy @ pair.left",
            "Copy @ pair.right",
            "CheckedI32Add @ pair.left + pair.right",
            "None @ pair.left",
            "None @ pair.right",
            "Export @ return pair.left + pair.right;",
        ],
    );
}

#[test]
fn a_product_multiplies_before_the_right_field_is_read() {
    outline_of(
        "o05_field_arithmetic::a_product_multiplies_before_the_right_field_is_read",
        r#"
type Pair = { left: i32; right: i32 };
function mixed(left: i32, pair: Pair): i32 { return left * 2i32 + pair.right; }
"#,
        "mixed",
        &[
            "CheckedI32Multiply @ left * 2i32",
            "Copy @ pair.right",
            "CheckedI32Add @ left * 2i32 + pair.right",
            "None @ left * 2i32",
            "None @ pair.right",
            "Export @ return left * 2i32 + pair.right;",
        ],
    );
}

#[test]
fn add_through_an_exclusive_i32_reads_adds_installs_then_ends_the_scratch() {
    outline_of(
        "o05_field_arithmetic::add_through_an_exclusive_i32_reads_adds_installs_then_ends_the_scratch",
        "function bump(p: &mut i32): void { *p += 1i32; }",
        "bump",
        &[
            "Dereference @ *p",
            "Initialize @ 1i32",
            "CheckedI32Add @ *p += 1i32;",
            "None @ *p",
            "None @ 1i32",
            "InstallThrough @ *p += 1i32;",
        ],
    );
}

#[test]
fn add_through_an_exclusive_record_member_reads_adds_installs_then_ends_the_scratch() {
    outline_of(
        "o05_field_arithmetic::add_through_an_exclusive_record_member_reads_adds_installs_then_ends_the_scratch",
        r#"
type Holder = { first: &mut i32; second: &i32 };
function viaField(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  *holder.first += 1i32;
  return 0i32;
}
"#,
        "viaField",
        &[
            "Initialize @ 1i32",
            "Initialize @ 2i32",
            "Borrow @ &mut a",
            "Borrow @ &b",
            "Initialize @ Holder { first: &mut a, second: &b }",
            "Dereference @ *holder.first",
            "Initialize @ 1i32",
            "CheckedI32Add @ *holder.first += 1i32;",
            "None @ *holder.first",
            "None @ 1i32",
            "InstallThrough @ *holder.first += 1i32;",
            "Initialize @ 0i32",
            "Export @ return 0i32;",
        ],
    );
}

const LITERAL_SUMS: &str = r#"
function bare(): i32 { return 1i32 + 2i32; }
function grouped(): i32 { return (((1i32 + 2i32))); }
function localLeft(a: i32): i32 { return a + 2i32; }
function localRight(a: i32): i32 { return 1i32 + a; }
"#;

const LITERAL_SUM_SIBLINGS: &str = r#"
type Pair = { left: i32; right: i32 };
function literalThenField(pair: Pair): i32 { return 1i32 + pair.left; }
function groupedFieldLiteral(pair: Pair): i32 { return ((pair.left)) + (1i32); }
function productThenLiteral(a: i32): i32 { return a * 2i32 + 1i32; }
function literalThenProduct(a: i32): i32 { return 1i32 + a * 2i32; }
function wideLiterals(): i64 { return 1i64 + 2i64; }
function negatedLiteral(a: i32): i32 { return a + -1i32; }
"#;

#[test]
fn i32_sums_with_a_literal_operand_check_with_exact_and_one_short_caps() {
    probe(
        "o05_field_arithmetic::i32_sums_with_a_literal_operand_check_with_exact_and_one_short_caps",
        LITERAL_SUMS,
        |_, module, receipt| {
            let mut depths = Vec::new();
            for (name, work, entries, depth) in [
                ("bare", 2_114, 137, 4),
                ("grouped", 2_123, 137, 7),
                ("localLeft", 2_100, 128, 4),
                ("localRight", 2_100, 128, 4),
            ] {
                let decl = named(module, name);
                let query_raw = |cap| lower_body(receipt, module, &decl.id, cap).unwrap();
                let query = |cap| query_raw(cap).expect_finished("the body lowering finishes");
                let stats = statistics(work, entries, depth);
                let (exact, short) = caps(stats);
                let target = query(exact);
                assert_eq!(target.completion(), Completion::Checked, "{name}");
                crate::limit::assert_stats(&target, stats, name);
                assert!(target.findings().is_empty() && target.blocked_at().is_none());
                for cap in short {
                    crate::limit::assert_body_limit(&query_raw(cap));
                }
                depths.push(depth);
            }
            assert!(
                depths[1] > depths[0],
                "a grouped sum is deeper than the bare one"
            );
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            for name in ["bare", "grouped", "localLeft", "localRight"] {
                let decl = named(module, name);
                let root = graph
                    .roots()
                    .iter()
                    .find(|r| r.site().module == &module.key && r.site().node == decl.node)
                    .unwrap();
                assert_eq!(root.ordinary_completion(), Completion::Checked, "{name}");
            }
        },
    );
}

const LITERAL_SUM_SCOPES: &str = r#"
function scopedBare(gate: bool): i32 {
  if (gate) { return 1i32 + 2i32; }
  return 0i32;
}
function scopedLocalLeft(a: i32, gate: bool): i32 {
  if (gate) { return a + 2i32; }
  return a;
}
function scopedLocalRight(a: i32, gate: bool): i32 {
  if (gate) { return 1i32 + a; }
  return a;
}
function loopBare(again: bool): i32 {
  while (again) { return 1i32 + 2i32; }
  return 0i32;
}
function loopLocalLeft(a: i32, again: bool): i32 {
  while (again) { return a + 2i32; }
  return a;
}
function loopLocalRight(a: i32, again: bool): i32 {
  while (again) { return 1i32 + a; }
  return a;
}
"#;

const LITERAL_SUM_SCOPED_SIBLINGS: &str = r#"
type Pair = { left: i32; right: i32 };
function scopedLiteralThenField(pair: Pair, gate: bool): i32 {
  if (gate) { return 1i32 + pair.left; }
  return 0i32;
}
function loopLiteralThenField(pair: Pair, again: bool): i32 {
  while (again) { return 1i32 + pair.left; }
  return 0i32;
}
function scopedProductThenLiteral(a: i32, gate: bool): i32 {
  if (gate) { return a * 2i32 + 1i32; }
  return 0i32;
}
function loopProductThenLiteral(a: i32, again: bool): i32 {
  while (again) { return a * 2i32 + 1i32; }
  return 0i32;
}
function scopedLiteralThenProduct(a: i32, gate: bool): i32 {
  if (gate) { return 1i32 + a * 2i32; }
  return 0i32;
}
function loopLiteralThenProduct(a: i32, again: bool): i32 {
  while (again) { return 1i32 + a * 2i32; }
  return 0i32;
}
function scopedWideLiterals(gate: bool): i64 {
  if (gate) { return 1i64 + 2i64; }
  return 0i64;
}
function loopWideLiterals(again: bool): i64 {
  while (again) { return 1i64 + 2i64; }
  return 0i64;
}
function scopedNegatedLiteral(a: i32, gate: bool): i32 {
  if (gate) { return a + -1i32; }
  return 0i32;
}
function loopNegatedLiteral(a: i32, again: bool): i32 {
  while (again) { return a + -1i32; }
  return 0i32;
}
"#;

#[test]
fn i32_sums_with_a_literal_operand_in_a_scope_or_a_loop_check_with_exact_and_one_short_caps() {
    probe(
        "o05_field_arithmetic::i32_sums_with_a_literal_operand_in_a_scope_or_a_loop_check_with_exact_and_one_short_caps",
        LITERAL_SUM_SCOPES,
        |_, module, receipt| {
            for (name, work, entries, depth) in [
                ("scopedBare", 2_447, 317, 6),
                ("scopedLocalLeft", 2_422, 292, 6),
                ("scopedLocalRight", 2_422, 292, 6),
                ("loopBare", 2_458, 324, 6),
                ("loopLocalLeft", 2_435, 300, 6),
                ("loopLocalRight", 2_435, 300, 6),
            ] {
                let decl = named(module, name);
                let query_raw = |cap| lower_body(receipt, module, &decl.id, cap).unwrap();
                let query = |cap| query_raw(cap).expect_finished("the body lowering finishes");
                let stats = statistics(work, entries, depth);
                let (exact, short) = caps(stats);
                let target = query(exact);
                assert_eq!(target.completion(), Completion::Checked, "{name}");
                crate::limit::assert_stats(&target, stats, name);
                assert!(target.findings().is_empty() && target.blocked_at().is_none());
                for cap in short {
                    crate::limit::assert_body_limit(&query_raw(cap));
                }
            }
        },
    );
}

#[test]
fn unsupported_literal_sums_in_a_scope_or_a_loop_keep_their_parent_caps_and_sites() {
    probe(
        "o05_field_arithmetic::unsupported_literal_sums_in_a_scope_or_a_loop_keep_their_parent_caps_and_sites",
        LITERAL_SUM_SCOPED_SIBLINGS,
        |_, module, receipt| {
            crate::limit::assert_graph_limit(&analyze_ownership(
                receipt,
                caps(statistics(201_301, 5_439, 5)).0,
            ));
            check_incomplete_rows(
                module,
                receipt,
                None,
                statistics(205_301, 7_545, 7),
                &[
                    ("scopedWideLiterals", 2_157, 155, 5, "1i64 + 2i64"),
                    ("loopWideLiterals", 2_158, 156, 5, "1i64 + 2i64"),
                ],
            );
            checked_rows(
                module,
                receipt,
                &[
                    (
                        "scopedLiteralThenField",
                        statistics(2_520, 218, 5),
                        statistics(3_118, 535, 6),
                    ),
                    (
                        "loopLiteralThenField",
                        statistics(2_521, 219, 5),
                        statistics(3_131, 543, 6),
                    ),
                    (
                        "scopedProductThenLiteral",
                        statistics(2_164, 159, 5),
                        statistics(2_661, 421, 7),
                    ),
                    (
                        "loopProductThenLiteral",
                        statistics(2_165, 160, 5),
                        statistics(2_674, 429, 7),
                    ),
                    (
                        "scopedLiteralThenProduct",
                        statistics(2_164, 159, 5),
                        statistics(2_667, 422, 7),
                    ),
                    (
                        "loopLiteralThenProduct",
                        statistics(2_165, 160, 5),
                        statistics(2_680, 430, 7),
                    ),
                    (
                        "scopedNegatedLiteral",
                        statistics(2_164, 159, 5),
                        statistics(2_542, 356, 7),
                    ),
                    (
                        "loopNegatedLiteral",
                        statistics(2_165, 160, 5),
                        statistics(2_555, 364, 7),
                    ),
                ],
            );
        },
    );
}

const GROUPED_FIELD_LITERAL_SCOPED_SIBLINGS: &str = r#"
type Pair = { left: i32; right: i32 };
function scopedGroupedFieldLiteral(pair: Pair, gate: bool): i32 {
  if (gate) { return ((pair.left)) + (1i32); }
  return 0i32;
}
function loopGroupedFieldLiteral(pair: Pair, again: bool): i32 {
  while (again) { return ((pair.left)) + (1i32); }
  return 0i32;
}
"#;

#[test]
fn the_grouped_field_literal_sum_in_a_scope_or_a_loop_checks_with_exact_and_one_short_caps() {
    probe(
        "o05_field_arithmetic::the_grouped_field_literal_sum_in_a_scope_or_a_loop_checks_with_exact_and_one_short_caps",
        GROUPED_FIELD_LITERAL_SCOPED_SIBLINGS,
        |_, module, receipt| {
            crate::limit::assert_graph_limit(&analyze_ownership(
                receipt,
                caps(statistics(193_333, 5_169, 5)).0,
            ));
            check_incomplete_rows(module, receipt, None, statistics(194_539, 5_808, 8), &[]);
            checked_rows(
                module,
                receipt,
                &[
                    (
                        "scopedGroupedFieldLiteral",
                        statistics(2_308, 112, 5),
                        statistics(2_905, 428, 8),
                    ),
                    (
                        "loopGroupedFieldLiteral",
                        statistics(2_309, 113, 5),
                        statistics(2_918, 436, 8),
                    ),
                ],
            );
        },
    );
}

#[test]
fn a_literal_operand_is_initialized_into_its_own_scratch_and_ended_after_the_add() {
    outline_of(
        "o05_field_arithmetic::a_literal_operand_is_initialized_into_its_own_scratch_and_ended_after_the_add",
        LITERAL_SUMS,
        "bare",
        &[
            "Initialize @ 1i32",
            "Initialize @ 2i32",
            "CheckedI32Add @ 1i32 + 2i32",
            "None @ 1i32",
            "None @ 2i32",
            "Export @ return 1i32 + 2i32;",
        ],
    );
}

#[test]
fn unsupported_literal_sums_keep_their_parent_caps_and_sites() {
    probe(
        "o05_field_arithmetic::unsupported_literal_sums_keep_their_parent_caps_and_sites",
        LITERAL_SUM_SIBLINGS,
        |_, module, receipt| {
            crate::limit::assert_graph_limit(&analyze_ownership(
                receipt,
                caps(statistics(194_968, 5_221, 5)).0,
            ));
            check_incomplete_rows(
                module,
                receipt,
                None,
                statistics(196_388, 5_932, 6),
                &[("wideLiterals", 1_961, 57, 3, "1i64 + 2i64")],
            );
            checked_rows(
                module,
                receipt,
                &[
                    (
                        "literalThenField",
                        statistics(2_324, 122, 3),
                        statistics(2_669, 296, 4),
                    ),
                    (
                        "groupedFieldLiteral",
                        statistics(2_324, 122, 3),
                        statistics(2_668, 295, 6),
                    ),
                    (
                        "productThenLiteral",
                        statistics(1_968, 63, 3),
                        statistics(2_240, 200, 5),
                    ),
                    (
                        "literalThenProduct",
                        statistics(1_968, 63, 3),
                        statistics(2_246, 201, 5),
                    ),
                    (
                        "negatedLiteral",
                        statistics(1_968, 63, 3),
                        statistics(2_149, 152, 5),
                    ),
                ],
            );
        },
    );
}

fn refuses_parent(test: &str, parent: Statistics, expected: &str) {
    probe(test, LITERAL_SUM_SIBLINGS, |_, module, receipt| {
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            check_incomplete_rows(
                module,
                receipt,
                Some(parent),
                statistics(194_968, 5_221, 5),
                &[("wideLiterals", 1_961, 57, 3, "1i64 + 2i64")],
            );
        }))
        .expect_err("the parent cap was accepted");
        let message = refused
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default();
        assert!(message.contains(expected), "{message}");
    });
}

#[test]
fn a_parent_cap_one_short_of_the_graph_is_not_a_parent_measurement() {
    refuses_parent(
        "o05_field_arithmetic::a_parent_cap_one_short_of_the_graph_is_not_a_parent_measurement",
        statistics(194_967, 5_221, 5),
        "is a cap of the candidate's own cost, not the parent's measurement",
    );
}

#[test]
fn a_parent_cap_the_graph_does_not_exceed_cannot_give_resource_limit() {
    refuses_parent(
        "o05_field_arithmetic::a_parent_cap_the_graph_does_not_exceed_cannot_give_resource_limit",
        statistics(194_969, 5_221, 5),
        "does not fall short of the candidate's cost",
    );
}
