use super::*;
use compiler::analysis::Statistics;
use compiler::analysis::ownership::{GraphCompletion, analyze_ownership};

const PATHS: &str = r#"
    function forwards(input: Result<bool, string>, tail: string): Result<bool, string> {
        let flag = input?;
        return Result.Ok(flag);
    }
    function knownErr(input: Result<bool, string>.Err, tail: string): Result<bool, string> {
        let flag = input?;
        return Result.Ok(flag);
    }
    function whole(input: Result<bool, string>, tail: string): Result<bool, string> {
        return input;
    }
    function retires(input: Result<bool, string>.Err, source: Result<string, string>.Err, tail: string): Result<bool, string> {
        let _ = input ? (source?);
        return Result.Ok(true);
    }
    function retiresBound(input: Result<bool, string>.Err, source: Result<string, string>.Err, tail: string): Result<bool, string> {
        let flag = input ? (source?);
        return Result.Ok(flag);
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
            Operation::Move { from, into } => {
                out.push(("move", text(from)));
                out.push(("into", into.as_ref().map(text).unwrap_or_default()));
            }
            Operation::Copy { from, into } => {
                out.push(("copy", text(from)));
                out.push(("into", into.as_ref().map(text).unwrap_or_default()));
            }
            Operation::TestVariant { operand, .. } => out.push(("test", text(operand))),
            Operation::TakeResultSuccess { operand, into } => {
                out.push(("take", text(operand)));
                out.push(("into", into.as_ref().map(text).unwrap_or_default()));
            }
            Operation::ForwardResultFailure { operand, into, .. } => {
                out.push(("forward", text(operand)));
                out.push(("into", text(into)));
            }
            Operation::DropResultFailure { operand, .. } => out.push(("retire", text(operand))),
            Operation::ConstructVariant { into, .. } => out.push(("construct", text(into))),
            Operation::Export(place) => out.push(("export", text(place))),
            Operation::Cleanup(actions) => {
                for action in actions {
                    match action {
                        Obligation::Drop(place) => out.push(("drop", text(place))),
                        Obligation::EndStorage(place) => out.push(("end", text(place))),
                        other => panic!("unexpected cleanup {other:?}"),
                    }
                }
            }
            Operation::None => {}
            other => panic!("unexpected operation {other:?}"),
        }
    }
    out
}

fn expect(pairs: &[(&'static str, &str)]) -> Vec<Effect> {
    pairs.iter().map(|(k, p)| (*k, p.to_string())).collect()
}

#[test]
fn string_error_is_forwarded_unchanged_and_the_held_error_is_retired_once() {
    probe_with_typed(
        "propagation::text_err::string_error_is_forwarded_unchanged_and_the_held_error_is_retired_once",
        PATHS,
        |_, module, receipt, typed| {
            let role = typed.result_role().unwrap();
            let pin = role.representation.unwrap().storage_source;
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert!(graph.findings().is_empty());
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
                let root = graph
                    .roots()
                    .iter()
                    .find(|r| r.site().module == &module.key && r.site().node == decl.node)
                    .unwrap();
                assert_eq!(root.ordinary_completion(), Completion::Checked, "{name}");
                (report, root.ordinary_mir().unwrap())
            };
            let tail = "tail: string";

            let (report, root) = lower("forwards");
            for mir in [report.mir().unwrap(), root] {
                let (ok, err) = variant_edges(mir, mir.entry, &role.ok.id, b"input");
                let prefix: Vec<_> = straight_blocks(mir, mir.entry)
                    .into_iter()
                    .map(|b| &b.operation)
                    .collect();
                assert_eq!(
                    effects(&prefix),
                    expect(&[
                        ("move", "input: Result<bool, string>"),
                        ("into", "input"),
                        ("test", "input"),
                    ])
                );
                assert_eq!(
                    effects(&linear(mir, ok)),
                    expect(&[
                        ("take", "input"),
                        ("into", "flag"),
                        ("copy", "flag"),
                        ("into", "flag"),
                        ("construct", "Result.Ok(flag)"),
                        ("export", "Result.Ok(flag)"),
                        ("end", "flag"),
                        ("drop", tail),
                    ])
                );
                let failure = linear(mir, err);
                assert_eq!(
                    effects(&failure),
                    expect(&[
                        ("forward", "input"),
                        ("into", "input?"),
                        ("export", "input?"),
                        ("drop", tail),
                    ])
                );
                assert_forward(&failure, role, b"input", &[tail.as_bytes()]);
            }

            let (report, root) = lower("knownErr");
            for mir in [report.mir().unwrap(), root] {
                assert_eq!(
                    effects(&linear(mir, mir.entry)),
                    expect(&[
                        ("move", "input: Result<bool, string>.Err"),
                        ("into", "input"),
                        ("forward", "input"),
                        ("into", "input?"),
                        ("export", "input?"),
                        ("drop", tail),
                    ])
                );
            }

            let (report, root) = lower("whole");
            for mir in [report.mir().unwrap(), root] {
                assert_eq!(
                    effects(&linear(mir, mir.entry)),
                    expect(&[
                        ("move", "input: Result<bool, string>"),
                        ("into", "input"),
                        ("export", "input"),
                        ("drop", tail),
                    ])
                );
            }

            for name in ["retires", "retiresBound"] {
                let (report, root) = lower(name);
                for mir in [report.mir().unwrap(), root] {
                    let path = linear(mir, mir.entry);
                    assert_eq!(
                        effects(&path),
                        expect(&[
                            ("move", "input: Result<bool, string>.Err"),
                            ("into", "input"),
                            ("move", "source: Result<string, string>.Err"),
                            ("into", "source"),
                            ("forward", "source"),
                            ("into", "source?"),
                            ("export", "source?"),
                            ("retire", "input"),
                            ("drop", tail),
                        ]),
                        "{name}"
                    );
                    let [retire] = path
                        .iter()
                        .filter_map(|op| match op {
                            Operation::DropResultFailure {
                                operand,
                                variant,
                                wrapper,
                                storage_source,
                            } => Some((operand, *variant, *wrapper, *storage_source)),
                            _ => None,
                        })
                        .collect::<Vec<_>>()[..]
                    else {
                        panic!("{name}: one retirement");
                    };
                    assert_eq!(text(retire.0), "input");
                    assert_eq!(
                        (retire.1, retire.2, retire.3),
                        (&role.err.id, &role.wrapper.id, pin)
                    );
                    assert!(
                        matches!(path[2], Operation::ForwardResultFailure { variant, wrapper, .. }
                        if *variant == &role.err.id && *wrapper == &role.wrapper.id)
                    );
                }
            }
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
); 24] = [
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { let flag = input?; return Result.Ok(flag); }",
        Outcome::Checked,
        stats(3_550, 522, 4),
        stats(192_718, 5_498, 5),
        (187_456, 4_483, 4),
        (192_357, 5_437, 5),
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { let flag = ((input))?; return Result.Ok(flag); }",
        Outcome::Checked,
        stats(3_558, 524, 5),
        stats(192_846, 5_500, 5),
        (187_584, 4_485, 5),
        (192_485, 5_439, 5),
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { let flag = (input?); return Result.Ok(flag); }",
        Outcome::Checked,
        stats(3_553, 523, 4),
        stats(192_781, 5_499, 5),
        (187_519, 4_484, 4),
        (192_420, 5_438, 5),
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { let held = input; let flag = held?; return Result.Ok(flag); }",
        Outcome::Checked,
        stats(3_680, 586, 4),
        stats(192_969, 5_562, 5),
        (187_706, 4_547, 4),
        (192_608, 5_501, 5),
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { input?; return Result.Ok(true); }",
        Outcome::Checked,
        stats(3_400, 444, 4),
        stats(192_567, 5_420, 5),
        (187_306, 4_405, 4),
        (192_206, 5_359, 5),
    ),
    (
        "function probe(input: Result<bool, string>.Err, tail: string): Result<bool, string> { let flag = input?; return Result.Ok(flag); }",
        Outcome::Checked,
        stats(3_233, 353, 3),
        stats(192_401, 5_329, 5),
        (187_139, 4_314, 3),
        (192_040, 5_268, 5),
    ),
    (
        "function probe(input: Result<bool, string>.Ok, tail: string): Result<bool, string> { let flag = input?; return Result.Ok(flag); }",
        Outcome::Checked,
        stats(3_345, 409, 4),
        stats(192_513, 5_385, 5),
        (187_251, 4_370, 4),
        (192_152, 5_324, 5),
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { return input; }",
        Outcome::Checked,
        stats(3_105, 279, 3),
        stats(192_032, 5_255, 5),
        (186_771, 4_240, 3),
        (191_671, 5_194, 5),
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { let flag = input?; return (Result.Ok(flag)); }",
        Outcome::Checked,
        stats(3_555, 523, 5),
        stats(192_783, 5_499, 5),
        (187_521, 4_484, 5),
        (192_422, 5_438, 5),
    ),
    (
        "function probe(input: Result<bool, string>, flag: bool): Result<bool, string> { if (flag) { let value = input?; } else { let other = input?; } return Result.Ok(true); }",
        Outcome::Checked,
        stats(4_404, 991, 5),
        stats(193_993, 5_967, 5),
        (188_730, 4_952, 5),
        (193_632, 5_906, 5),
    ),
    (
        "function probe(input: Result<bool, string>, flag: bool): Result<bool, string> { while (true) { let value = input?; break; } return Result.Ok(true); }",
        Outcome::Checked,
        stats(3_665, 596, 5),
        stats(193_073, 5_572, 5),
        (187_811, 4_557, 5),
        (192_712, 5_511, 5),
    ),
    (
        "function probe(input: Result<bool, string>.Err, source: Result<string, string>.Err, tail: string): Result<bool, string> { let _ = input ? (source?); return Result.Ok(true); }",
        Outcome::Checked,
        stats(4_823, 668, 4),
        stats(194_291, 5_644, 5),
        (189_029, 4_629, 4),
        (193_930, 5_583, 5),
    ),
    (
        "function probe(input: Result<bool, string>.Err, source: Result<string, string>.Err, tail: string): Result<bool, string> { let flag = input ? (source?); return Result.Ok(flag); }",
        Outcome::Checked,
        stats(4_915, 722, 4),
        stats(194_444, 5_698, 5),
        (189_181, 4_683, 4),
        (194_083, 5_637, 5),
    ),
    (
        "function probe(input: Result<bool, string>.Err, source: Result<string, string>.Err, tail: string): Result<bool, string> { let _ = ((input)) ? ((source)?); return Result.Ok(true); }",
        Outcome::Checked,
        stats(4_835, 671, 5),
        stats(194_483, 5_647, 5),
        (189_221, 4_632, 5),
        (194_122, 5_586, 5),
    ),
    (
        "function probe(input: Result<bool, string>.Err, source: Result<string, string>.Err, tail: string): Result<bool, string> { let _ = input ? ((source?)); return Result.Ok(true); }",
        Outcome::Checked,
        stats(4_826, 669, 5),
        stats(194_354, 5_645, 5),
        (189_092, 4_630, 5),
        (193_993, 5_584, 5),
    ),
    (
        "function probe(input: Result<bool, string>.Err, source: Result<string, string>.Err, flag: bool): Result<bool, string> { if (flag) { let _ = input ? (source?); } else { let _ = input ? (source?); } return Result.Ok(true); }",
        Outcome::Checked,
        stats(5_871, 1_078, 6),
        stats(195_879, 6_054, 6),
        (190_603, 5_036, 6),
        (195_504, 5_990, 6),
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { let flag = input?; let again = input?; return Result.Ok(flag); }",
        Outcome::Rejected(
            "R0200",
            ("again = input", "input"),
            ("flag = input", "input"),
        ),
        stats(3_503, 509, 4),
        stats(192_854, 5_486, 5),
        (187_591, 4_471, 4),
        (192_493, 5_425, 5),
    ),
    (
        "function probe(source: Result<string, string>.Err, tail: string): Result<bool, string> { let _ = source ? (source?); return Result.Ok(true); }",
        Outcome::Rejected("R0200", ("(source?)", "source"), ("= source ?", "source")),
        stats(4_630, 567, 4),
        stats(193_919, 5_544, 5),
        (188_658, 4_529, 4),
        (193_558, 5_483, 5),
    ),
    (
        "function probe(input: Result<bool, string>): Result<bool, string> { let view = &input; let flag = input?; let _ = view; return Result.Ok(flag); }",
        Outcome::Rejected(
            "R0203",
            ("flag = input", "input"),
            ("view = &input", "&input"),
        ),
        stats(3_308, 382, 4),
        stats(192_658, 5_359, 5),
        (187_396, 4_344, 4),
        (192_297, 5_298, 5),
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { let flag = input ? tail; return Result.Ok(flag); }",
        Outcome::Blocked("input ? tail"),
        stats(3_025, 240, 4),
        stats(192_253, 5_216, 5),
        (186_991, 4_201, 4),
        (191_892, 5_155, 5),
    ),
    (
        "function carryFailure(source: Result<string, string>.Err): Result<string, string>.Err { return source; }\nfunction probe(input: Result<bool, string>.Err, source: Result<string, string>.Err, tail: string): Result<bool, string> { let _ = input ? (carryFailure(source)?); return Result.Ok(true); }",
        Outcome::Blocked("carryFailure(source)"),
        stats(4_510, 504, 4),
        stats(195_984, 5_737, 5),
        (190_721, 4_722, 4),
        (195_623, 5_676, 5),
    ),
    (
        "function label(value: string): string { return value; }\nfunction probe(input: Result<bool, string>.Err, source: Result<string, string>.Err, tail: string): Result<bool, string> { let _ = input ? (label(source?)); return Result.Ok(true); }",
        Outcome::Blocked("(label(source?))"),
        stats(4_124, 435, 4),
        stats(194_286, 5_481, 5),
        (189_023, 4_466, 4),
        (193_925, 5_420, 5),
    ),
    (
        "function probe(input: Result<string, string>, tail: string): Result<bool, string> { let flag = input?; return Result.Ok(true); }",
        Outcome::Blocked("input?"),
        stats(4_110, 430, 4),
        stats(193_278, 5_406, 5),
        (188_016, 4_391, 4),
        (192_917, 5_345, 5),
    ),
    (
        "function probe(input: Result<bool, i32>): Result<bool, string> { return Result.Ok(input ? \"outer\"); }",
        Outcome::Blocked("Result.Ok(input ? \"outer\")"),
        stats(2_976, 215, 3),
        stats(192_022, 5_191, 5),
        (186_762, 4_176, 3),
        (191_661, 5_130, 5),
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

const BRANCHING_CASE: &str = "if (flag) { let _ = input ? (source?); } else";
const BRANCHING_CASE_BEFORE_THE_DIVERGENCE_WALK: (Statistics, Statistics) =
    (stats(5_857, 1_075, 6), stats(195_865, 6_051, 6));

#[test]
fn string_error_cases_keep_their_outcomes_at_exact_caps() {
    for (source, outcome, targeted, whole, pre_equality, old) in CASES {
        probe(
            "propagation::text_err::string_error_cases_keep_their_outcomes_at_exact_caps",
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
                if source.contains(BRANCHING_CASE) {
                    let (old_targeted, old_whole) = BRANCHING_CASE_BEFORE_THE_DIVERGENCE_WALK;
                    crate::limit::assert_body_limit(&run_raw(limits(old_targeted).0));
                    crate::limit::assert_graph_limit(&analyze_ownership(
                        receipt,
                        limits(old_whole).0,
                    ));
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
