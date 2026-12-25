use super::*;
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

fn named<'g>(module: &'g loader::Module, name: &str) -> &'g loader::Declaration {
    module
        .declarations
        .iter()
        .find(|d| d.name.as_deref() == Some(name))
        .unwrap()
}

type Row = (&'static str, &'static str);

fn probe_incomplete_rows(test: &str, source: &'static str, rows: &[Row]) {
    probe(test, source, |_, module, receipt| {
        check_incomplete_rows(module, receipt, rows);
    });
}

fn check_incomplete_rows<'g>(
    module: &'g loader::Module,
    receipt: &TypedReceipt<'_, 'g>,
    rows: &[Row],
) {
    let graph = analyze_ownership(receipt, AnalysisLimits::default())
        .expect_finished("the ownership run finishes");
    assert_eq!(graph.completion(), GraphCompletion::Incomplete);
    for &(name, expected) in rows {
        let decl = named(module, name);
        let target = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
            .unwrap()
            .expect_finished("the body lowering finishes");
        assert_eq!(target.completion(), Completion::Incomplete, "{name}");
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
    }
}

fn checked_rows(module: &loader::Module, receipt: &TypedReceipt<'_, '_>, rows: &[&str]) {
    let graph = analyze_ownership(receipt, AnalysisLimits::default())
        .expect_finished("the ownership run finishes");
    for &name in rows {
        let decl = named(module, name);
        let target = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
            .unwrap()
            .expect_finished("the body lowering finishes");
        assert_eq!(target.completion(), Completion::Checked, "{name}");
        assert!(target.findings().is_empty() && target.blocked_at().is_none());
        assert!(target.mir().is_some());
        let root = graph
            .roots()
            .iter()
            .find(|r| r.site().module == &module.key && r.site().node == decl.node)
            .unwrap();
        assert_eq!(root.ordinary_completion(), Completion::Checked, "{name}");
    }
}

#[test]
fn unsupported_field_arithmetic_stays_incomplete_at_the_addition_sites() {
    probe(
        "o05_field_arithmetic::unsupported_field_arithmetic_stays_incomplete_at_the_addition_sites",
        SIBLINGS,
        |_, module, receipt| {
            check_incomplete_rows(
                module,
                receipt,
                &[
                    ("nested", "outer.inner.left + outer.extra"),
                    ("nestedGrouped", "((outer.inner.left)) + ((outer.extra))"),
                    ("wide", "pair.left + pair.right"),
                    ("wideGrouped", "((pair.left)) + ((pair.right))"),
                    ("lent", "pair.left + pair.right"),
                    ("lentGrouped", "((pair.left)) + ((pair.right))"),
                ],
            );
            checked_rows(module, receipt, &["product", "literal"]);
        },
    );
}

#[test]
fn field_addition_checks_at_the_default_limits() {
    probe(
        "o05_field_arithmetic::field_addition_checks_at_the_default_limits",
        SUPPORTED,
        |_, module, receipt| {
            let decl = named(module, "bare");
            let target = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                .unwrap()
                .expect_finished("the body lowering finishes");
            assert_eq!(target.completion(), Completion::Checked);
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
fn unsupported_field_reborrow_writes_stay_incomplete_at_the_write_sites() {
    probe_incomplete_rows(
        "o05_field_arithmetic::unsupported_field_reborrow_writes_stay_incomplete_at_the_write_sites",
        WRITE_SIBLINGS,
        &[
            ("localScalar", "*view += 1i32;"),
            ("nestedField", "*view += 1i32;"),
            ("groupedTarget", "(*left) += 1i32;"),
            ("groupedDescriptor", "*(left) += 1i32;"),
            ("groupedOperand", "*left += (1i32);"),
            ("computedOperand", "*left += step;"),
            ("throughWholeLoan", "*left += 1i32;"),
            ("wholeLoanCalled", "whole"),
            ("wholeLoanRead", "whole.right"),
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

fn stays_incomplete(test: &str, source: &'static str, row: Row) {
    probe(test, source, |_, module, receipt| {
        check_incomplete_rows(module, receipt, &[row]);
    });
}

#[test]
fn local_descriptor_write_through_another_binding_stays_incomplete_at_the_write() {
    stays_incomplete(
        "o05_field_arithmetic::local_descriptor_write_through_another_binding_stays_incomplete_at_the_write",
        r#"
type Holder = { x: i32 };
function viaOther(p: &mut i32): void {
  let mut h = Holder { x: 1i32 };
  let e = &mut h.x;
  let d = p;
  *d += 1i32;
}
"#,
        ("viaOther", "*d += 1i32;"),
    );
}

#[test]
fn local_descriptor_write_through_a_reborrow_stays_incomplete_at_the_write() {
    stays_incomplete(
        "o05_field_arithmetic::local_descriptor_write_through_a_reborrow_stays_incomplete_at_the_write",
        r#"
type Holder = { x: i32 };
function viaReborrow(p: &mut i32): void {
  let mut h = Holder { x: 1i32 };
  let e = &mut h.x;
  let d = &mut *p;
  *d += 1i32;
}
"#,
        ("viaReborrow", "*d += 1i32;"),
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
fn i32_sums_with_a_literal_operand_check_at_the_default_limits() {
    probe(
        "o05_field_arithmetic::i32_sums_with_a_literal_operand_check_at_the_default_limits",
        LITERAL_SUMS,
        |_, module, receipt| {
            let mut depths = Vec::new();
            for name in ["bare", "grouped", "localLeft", "localRight"] {
                let decl = named(module, name);
                let target = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                assert_eq!(target.completion(), Completion::Checked, "{name}");
                assert!(target.findings().is_empty() && target.blocked_at().is_none());
                depths.push(target.statistics().max_depth);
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
fn i32_sums_with_a_literal_operand_in_a_scope_or_a_loop_check_at_the_default_limits() {
    probe(
        "o05_field_arithmetic::i32_sums_with_a_literal_operand_in_a_scope_or_a_loop_check_at_the_default_limits",
        LITERAL_SUM_SCOPES,
        |_, module, receipt| {
            for name in [
                "scopedBare",
                "scopedLocalLeft",
                "scopedLocalRight",
                "loopBare",
                "loopLocalLeft",
                "loopLocalRight",
            ] {
                let decl = named(module, name);
                let target = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                assert_eq!(target.completion(), Completion::Checked, "{name}");
                assert!(target.findings().is_empty() && target.blocked_at().is_none());
            }
        },
    );
}

#[test]
fn unsupported_literal_sums_in_a_scope_or_a_loop_stay_incomplete_at_the_addition_sites() {
    probe(
        "o05_field_arithmetic::unsupported_literal_sums_in_a_scope_or_a_loop_stay_incomplete_at_the_addition_sites",
        LITERAL_SUM_SCOPED_SIBLINGS,
        |_, module, receipt| {
            check_incomplete_rows(
                module,
                receipt,
                &[
                    ("scopedWideLiterals", "1i64 + 2i64"),
                    ("loopWideLiterals", "1i64 + 2i64"),
                ],
            );
            checked_rows(
                module,
                receipt,
                &[
                    "scopedLiteralThenField",
                    "loopLiteralThenField",
                    "scopedProductThenLiteral",
                    "loopProductThenLiteral",
                    "scopedLiteralThenProduct",
                    "loopLiteralThenProduct",
                    "scopedNegatedLiteral",
                    "loopNegatedLiteral",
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
fn the_grouped_field_literal_sum_in_a_scope_or_a_loop_checks_at_the_default_limits() {
    probe(
        "o05_field_arithmetic::the_grouped_field_literal_sum_in_a_scope_or_a_loop_checks_at_the_default_limits",
        GROUPED_FIELD_LITERAL_SCOPED_SIBLINGS,
        |_, module, receipt| {
            check_incomplete_rows(module, receipt, &[]);
            checked_rows(
                module,
                receipt,
                &["scopedGroupedFieldLiteral", "loopGroupedFieldLiteral"],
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
fn unsupported_literal_sums_stay_incomplete_at_the_addition_sites() {
    probe(
        "o05_field_arithmetic::unsupported_literal_sums_stay_incomplete_at_the_addition_sites",
        LITERAL_SUM_SIBLINGS,
        |_, module, receipt| {
            check_incomplete_rows(module, receipt, &[("wideLiterals", "1i64 + 2i64")]);
            checked_rows(
                module,
                receipt,
                &[
                    "literalThenField",
                    "groupedFieldLiteral",
                    "productThenLiteral",
                    "literalThenProduct",
                    "negatedLiteral",
                ],
            );
        },
    );
}
