use super::*;
use compiler::analysis::Statistics;
use compiler::analysis::ownership::{GraphCompletion, analyze_ownership};

const PATHS: &str = r#"
    function bound(input: Result<string, i32>, tail: string): Result<bool, i32> {
        let value = input?;
        return Result.Ok(true);
    }
    function grouped(input: Result<string, i32>, tail: string): Result<bool, i32> {
        let value = ((input))?;
        return Result.Ok(true);
    }
    function discarded(input: Result<string, i32>, tail: string): Result<bool, i32> {
        let _ = input?;
        return Result.Ok(true);
    }
    function knownErr(input: Result<string, i32>.Err, tail: string): Result<bool, i32> {
        let value = input?;
        return Result.Ok(true);
    }
    function knownOk(input: Result<string, i32>.Ok, tail: string): Result<bool, i32> {
        let value = input?;
        return Result.Ok(true);
    }
"#;

type Effect = (&'static str, String);

fn text(place: &compiler::analysis::ownership::Place<'_>) -> String {
    String::from_utf8_lossy(place.root.span.bytes()).into_owned()
}

fn effects(ops: &[&Operation<'_>]) -> Vec<Effect> {
    let mut out = Vec::new();
    for op in ops {
        match op {
            Operation::Move {
                from,
                into: Some(into),
            } => {
                out.push(("move", text(from)));
                out.push(("into", text(into)));
            }
            Operation::TestVariant { operand, .. } => out.push(("test", text(operand))),
            Operation::TakeResultSuccess { operand, into } => {
                out.push(("take", text(operand)));
                out.push(("into", into.as_ref().map(text).unwrap_or_default()));
            }
            Operation::ForwardResultFailure { operand, .. } => out.push(("forward", text(operand))),
            Operation::ConstructVariant { .. } => out.push(("construct", String::new())),
            Operation::Export(_) => out.push(("export", String::new())),
            Operation::Drop(place) => out.push(("drop", text(place))),
            Operation::Cleanup(actions) => {
                for action in actions {
                    match action {
                        Obligation::Drop(place) => out.push(("drop", text(place))),
                        Obligation::EndStorage(_) => {}
                        other => panic!("unexpected cleanup {other:?}"),
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn expect(pairs: &[(&'static str, &str)]) -> Vec<Effect> {
    pairs.iter().map(|(k, p)| (*k, p.to_string())).collect()
}

#[test]
fn owning_text_result_postfix_moves_ok_and_forwards_err_before_cleanup() {
    probe_with_typed(
        "propagation::result_text::owning_text_result_postfix_moves_ok_and_forwards_err_before_cleanup",
        PATHS,
        |_, module, receipt, typed| {
            let role = typed.result_role().unwrap();
            let lower = |name: &str| {
                let decl = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap();
                let report = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                assert_eq!(
                    report.completion(),
                    Completion::Checked,
                    "{name} at {:?}",
                    report
                        .blocked_at()
                        .map(|s| s.span.bytes().escape_ascii().to_string())
                );
                assert!(report.findings().is_empty());
                report
            };
            let tail = "tail: string";
            for (name, operand, param) in [
                ("bound", "input", "input: Result<string, i32>"),
                ("grouped", "((input))", "input: Result<string, i32>"),
            ] {
                let report = lower(name);
                let mir = report.mir().unwrap();
                let prefix: Vec<_> = straight_blocks(mir, mir.entry)
                    .into_iter()
                    .map(|b| &b.operation)
                    .collect();
                assert_eq!(
                    effects(&prefix),
                    expect(&[("move", param), ("into", operand), ("test", operand)]),
                    "{name}"
                );
                let (ok, err) = variant_edges(mir, mir.entry, &role.ok.id, operand.as_bytes());
                let success = linear(mir, ok);
                assert_eq!(
                    effects(&success),
                    expect(&[
                        ("take", operand),
                        ("into", "value"),
                        ("construct", ""),
                        ("export", ""),
                        ("drop", "value"),
                        ("drop", tail),
                    ]),
                    "{name}"
                );
                assert_return(&success, &role.ok.id, true, &[b"value", tail.as_bytes()]);
                let failure = linear(mir, err);
                assert_eq!(
                    effects(&failure),
                    expect(&[("forward", operand), ("export", ""), ("drop", tail)]),
                    "{name}"
                );
                assert_forward(&failure, role, operand.as_bytes(), &[tail.as_bytes()]);
            }

            let report = lower("discarded");
            let mir = report.mir().unwrap();
            let (ok, err) = variant_edges(mir, mir.entry, &role.ok.id, b"input");
            assert_eq!(
                effects(&linear(mir, ok)),
                expect(&[
                    ("take", "input"),
                    ("into", "input?"),
                    ("drop", "input?"),
                    ("construct", ""),
                    ("export", ""),
                    ("drop", tail),
                ])
            );
            assert_eq!(
                effects(&linear(mir, err)),
                expect(&[("forward", "input"), ("export", ""), ("drop", tail)])
            );

            let report = lower("knownErr");
            let mir = report.mir().unwrap();
            assert_eq!(
                effects(&linear(mir, mir.entry)),
                expect(&[
                    ("move", "input: Result<string, i32>.Err"),
                    ("into", "input"),
                    ("forward", "input"),
                    ("export", ""),
                    ("drop", tail),
                ])
            );
            let report = lower("knownOk");
            let mir = report.mir().unwrap();
            assert_eq!(
                effects(&linear(mir, mir.entry)),
                expect(&[
                    ("move", "input: Result<string, i32>.Ok"),
                    ("into", "input"),
                    ("take", "input"),
                    ("into", "value"),
                    ("construct", ""),
                    ("export", ""),
                    ("drop", "value"),
                    ("drop", tail),
                ])
            );
        },
    );
}

#[derive(Clone, Copy, Debug)]
enum Outcome {
    Checked,
    Rejected(
        &'static str,
        (&'static str, &'static str),
        (&'static str, &'static str),
    ),
    Blocked(&'static str),
}

const fn stats(work: usize, entries: usize, max_depth: usize) -> Statistics {
    Statistics {
        work,
        entries,
        max_depth,
    }
}

#[allow(clippy::type_complexity)]
const CASES: [(
    &str,
    Outcome,
    Statistics,
    Statistics,
    (usize, usize, usize),
    (usize, usize, usize),
); 19] = [
    (
        "function probe(input: Result<string, i32>, tail: string): Result<bool, i32> { let value = input?; return Result.Ok(true); }",
        Outcome::Checked,
        stats(4_634, 715, 4),
        stats(193_802, 5_691, 5),
        (188_540, 4_676, 4),
        (193_441, 5_630, 5),
    ),
    (
        "function probe(input: Result<string, i32>, tail: string): Result<bool, i32> { let value = ((input))?; return Result.Ok(true); }",
        Outcome::Checked,
        stats(4_642, 717, 5),
        stats(193_930, 5_693, 5),
        (188_668, 4_678, 5),
        (193_569, 5_632, 5),
    ),
    (
        "function probe(input: Result<string, i32>, tail: string): Result<bool, i32> { let value = (input?); return Result.Ok(true); }",
        Outcome::Checked,
        stats(4_637, 716, 4),
        stats(193_865, 5_692, 5),
        (188_603, 4_677, 4),
        (193_504, 5_631, 5),
    ),
    (
        "function probe(input: Result<string, i32>, tail: string): Result<bool, i32> { let held = input; let value = held?; return Result.Ok(true); }",
        Outcome::Checked,
        stats(4_764, 779, 4),
        stats(194_053, 5_755, 5),
        (188_790, 4_740, 4),
        (193_692, 5_694, 5),
    ),
    (
        "function probe(input: Result<string, i32>, tail: string): Result<bool, i32> { let _ = input?; return Result.Ok(true); }",
        Outcome::Checked,
        stats(4_582, 687, 4),
        stats(193_689, 5_663, 5),
        (188_428, 4_648, 4),
        (193_328, 5_602, 5),
    ),
    (
        "function probe(input: Result<string, i32>, tail: string): Result<bool, i32> { input?; return Result.Ok(true); }",
        Outcome::Checked,
        stats(4_584, 688, 4),
        stats(193_751, 5_664, 5),
        (188_490, 4_649, 4),
        (193_390, 5_603, 5),
    ),
    (
        "function probe(input: Result<string, i32>.Err, tail: string): Result<bool, i32> { let value = input?; return Result.Ok(true); }",
        Outcome::Checked,
        stats(4_328, 548, 3),
        stats(193_496, 5_524, 5),
        (188_234, 4_509, 3),
        (193_135, 5_463, 5),
    ),
    (
        "function probe(input: Result<string, i32>.Ok, tail: string): Result<bool, i32> { let value = input?; return Result.Ok(true); }",
        Outcome::Checked,
        stats(4_428, 602, 4),
        stats(193_596, 5_578, 5),
        (188_334, 4_563, 4),
        (193_235, 5_517, 5),
    ),
    (
        "function probe(input: Result<string, i32>, flag: bool): Result<bool, i32> { if (flag) { let value = input?; } else { let other = input?; } return Result.Ok(true); }",
        Outcome::Checked,
        stats(5_501, 1_186, 5),
        stats(195_090, 6_162, 5),
        (189_827, 5_147, 5),
        (194_729, 6_101, 5),
    ),
    (
        "function probe(input: Result<string, i32>, flag: bool): Result<bool, i32> { while (true) { let value = input?; break; } return Result.Ok(true); }",
        Outcome::Checked,
        stats(4_761, 791, 5),
        stats(194_169, 5_767, 5),
        (188_907, 4_752, 5),
        (193_808, 5_706, 5),
    ),
    (
        "function probe(input: Result<string, i32>): Result<bool, i32> { let _ = &input; let value = input?; return Result.Ok(true); }",
        Outcome::Checked,
        stats(4_718, 758, 4),
        stats(193_945, 5_734, 5),
        (188_684, 4_719, 4),
        (193_584, 5_673, 5),
    ),
    (
        "function probe(input: Result<string, i32>): Result<bool, i32> { let value = input?; let moved = value; let again = value; return Result.Ok(true); }",
        Outcome::Rejected(
            "R0200",
            ("again = value", "value"),
            ("moved = value", "value"),
        ),
        stats(4_561, 682, 4),
        stats(193_912, 5_659, 5),
        (188_649, 4_644, 4),
        (193_551, 5_598, 5),
    ),
    (
        "function probe(input: Result<string, i32>): Result<bool, i32> { let value = input?; let other = input?; return Result.Ok(true); }",
        Outcome::Rejected(
            "R0200",
            ("other = input", "input"),
            ("value = input", "input"),
        ),
        stats(4_550, 680, 4),
        stats(193_840, 5_657, 5),
        (188_578, 4_642, 4),
        (193_479, 5_596, 5),
    ),
    (
        "function probe(input: Result<string, i32>): Result<bool, i32> { let view = &input; let value = input?; let _ = view; return Result.Ok(true); }",
        Outcome::Rejected(
            "R0203",
            ("value = input", "input"),
            ("view = &input", "&input"),
        ),
        stats(4_387, 572, 4),
        stats(193_737, 5_549, 5),
        (188_475, 4_534, 4),
        (193_376, 5_488, 5),
    ),
    (
        "function probe(input: Result<string, i32>): Result<bool, i32> { let value = input ? 7i32; return Result.Ok(true); }",
        Outcome::Blocked("input ? 7i32"),
        stats(4_103, 426, 4),
        stats(193_270, 5_402, 5),
        (188_009, 4_387, 4),
        (192_909, 5_341, 5),
    ),
    (
        "function take(value: string): bool { dispose(value); return true; }\nfunction probe(input: Result<string, i32>): Result<bool, i32> { let bit = take(input?); return Result.Ok(bit); }",
        Outcome::Blocked("input?"),
        stats(4_145, 442, 4),
        stats(195_113, 5_530, 5),
        (189_842, 4_515, 4),
        (194_752, 5_469, 5),
    ),
    (
        "function probe(input: Result<string, i32>): Result<string, i32> { let value = input?; return Result.Ok(value); }",
        Outcome::Blocked("Result.Ok(value)"),
        stats(2_997, 227, 3),
        stats(192_104, 5_203, 5),
        (186_843, 4_188, 3),
        (191_743, 5_142, 5),
    ),
    (
        "function probe(text: string): Result<bool, i32> { let value = Result<string, i32>.Ok(text)?; return Result.Ok(true); }",
        Outcome::Blocked("Result<string, i32>.Ok(text)?"),
        stats(3_007, 231, 4),
        stats(192_174, 5_207, 5),
        (186_913, 4_192, 4),
        (191_813, 5_146, 5),
    ),
    (
        "function make(text: string): Result<string, i32> { return Result.Ok(text); }\nfunction probe(text: string): Result<bool, i32> { let value = make(text)?; return Result.Ok(true); }",
        Outcome::Blocked("make(text)?"),
        stats(3_021, 238, 4),
        stats(193_862, 5_423, 5),
        (188_600, 4_408, 4),
        (193_501, 5_362, 5),
    ),
];

fn locate(module: &loader::Module, (context, needle): (&str, &str)) -> (usize, usize) {
    let bytes = module.snapshot.bytes();
    let at = bytes
        .windows(context.len())
        .position(|w| w == context.as_bytes())
        .unwrap_or_else(|| panic!("missing {context}"));
    let offset = context.find(needle).unwrap();
    (at + offset, at + offset + needle.len())
}

fn limits(s: Statistics) -> (AnalysisLimits, Vec<AnalysisLimits>) {
    let exact = AnalysisLimits {
        max_work: s.work,
        max_entries: s.entries,
        max_depth: s.max_depth,
    };
    let mut short = vec![
        AnalysisLimits {
            max_work: s.work - 1,
            ..exact
        },
        AnalysisLimits {
            max_entries: s.entries - 1,
            ..exact
        },
    ];
    if let Some(max_depth) = s.max_depth.checked_sub(1) {
        short.push(AnalysisLimits { max_depth, ..exact });
    }
    (exact, short)
}

#[test]
fn owning_text_result_cases_keep_their_outcomes_at_exact_caps() {
    for (source, outcome, targeted, whole, pre_equality, old) in CASES {
        probe(
            "propagation::result_text::owning_text_result_cases_keep_their_outcomes_at_exact_caps",
            source,
            |_, module, receipt| {
                let f = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some("probe"))
                    .unwrap();
                let expected = match outcome {
                    Outcome::Checked => Completion::Checked,
                    Outcome::Rejected(..) => Completion::SourceRejected,
                    Outcome::Blocked(_) => Completion::Incomplete,
                };
                let run_raw = |cap| lower_body(receipt, module, &f.id, cap).unwrap();
                let run = |cap| run_raw(cap).expect_finished("the body lowering finishes");
                let (exact, short) = limits(targeted);
                let target = run(exact);
                assert_eq!(target.completion(), expected, "{source}");
                crate::limit::assert_stats(&target, targeted, source);
                assert_eq!(target.mir().is_some(), expected == Completion::Checked);
                for cap in short {
                    let limited = run_raw(cap);
                    crate::limit::assert_body_limit(&limited);
                }
                assert_pre_equality_graph_cap(receipt, pre_equality);
                assert_old_graph_cap(receipt, old);
                let (exact, short) = limits(whole);
                let graph =
                    analyze_ownership(receipt, exact).expect_finished("the ownership run finishes");
                crate::limit::assert_stats(&graph, whole, source);
                let root = graph
                    .roots()
                    .iter()
                    .find(|r| r.site().module == &module.key && r.site().node == f.node)
                    .unwrap();
                assert_eq!(root.ordinary_completion(), expected, "{source}");
                assert_eq!(
                    root.ordinary_mir().is_some(),
                    expected == Completion::Checked
                );
                for cap in short {
                    let limited = analyze_ownership(receipt, cap);
                    crate::limit::assert_graph_limit(&limited);
                }
                match outcome {
                    Outcome::Checked => {
                        assert!(target.findings().is_empty() && graph.findings().is_empty());
                    }
                    Outcome::Blocked(site) => {
                        assert!(target.findings().is_empty() && graph.findings().is_empty());
                        let blocker = target.blocked_at().unwrap();
                        assert_eq!(blocker.span.bytes(), site.as_bytes(), "{source}");
                        assert_eq!(root.blocked_at().unwrap().node, blocker.node);
                    }
                    Outcome::Rejected(code, site, related) => {
                        assert_eq!(graph.completion(), GraphCompletion::SourceRejected);
                        for findings in [target.findings(), graph.findings()] {
                            let [finding] = findings else {
                                panic!("expected one finding: {source}")
                            };
                            assert_eq!(finding.code(), code, "{source}");
                            for (place, expected) in
                                [(finding.site, site), (finding.related, related)]
                            {
                                assert_eq!(
                                    (place.span.start(), place.span.end()),
                                    locate(module, expected),
                                    "{source}"
                                );
                            }
                        }
                    }
                }
            },
        );
    }
}
