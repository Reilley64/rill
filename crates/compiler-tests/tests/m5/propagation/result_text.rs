use super::*;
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

const CASES: [(&str, Outcome); 19] = [
    (
        "function probe(input: Result<string, i32>, tail: string): Result<bool, i32> { let value = input?; return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<string, i32>, tail: string): Result<bool, i32> { let value = ((input))?; return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<string, i32>, tail: string): Result<bool, i32> { let value = (input?); return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<string, i32>, tail: string): Result<bool, i32> { let held = input; let value = held?; return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<string, i32>, tail: string): Result<bool, i32> { let _ = input?; return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<string, i32>, tail: string): Result<bool, i32> { input?; return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<string, i32>.Err, tail: string): Result<bool, i32> { let value = input?; return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<string, i32>.Ok, tail: string): Result<bool, i32> { let value = input?; return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<string, i32>, flag: bool): Result<bool, i32> { if (flag) { let value = input?; } else { let other = input?; } return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<string, i32>, flag: bool): Result<bool, i32> { while (true) { let value = input?; break; } return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<string, i32>): Result<bool, i32> { let _ = &input; let value = input?; return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<string, i32>): Result<bool, i32> { let value = input?; let moved = value; let again = value; return Result.Ok(true); }",
        Outcome::Rejected(
            "R0200",
            ("again = value", "value"),
            ("moved = value", "value"),
        ),
    ),
    (
        "function probe(input: Result<string, i32>): Result<bool, i32> { let value = input?; let other = input?; return Result.Ok(true); }",
        Outcome::Rejected(
            "R0200",
            ("other = input", "input"),
            ("value = input", "input"),
        ),
    ),
    (
        "function probe(input: Result<string, i32>): Result<bool, i32> { let view = &input; let value = input?; let _ = view; return Result.Ok(true); }",
        Outcome::Rejected(
            "R0203",
            ("value = input", "input"),
            ("view = &input", "&input"),
        ),
    ),
    (
        "function probe(input: Result<string, i32>): Result<bool, i32> { let value = input ? 7i32; return Result.Ok(true); }",
        Outcome::Blocked("input ? 7i32"),
    ),
    (
        "function take(value: string): bool { dispose(value); return true; }\nfunction probe(input: Result<string, i32>): Result<bool, i32> { let bit = take(input?); return Result.Ok(bit); }",
        Outcome::Blocked("input?"),
    ),
    (
        "function probe(input: Result<string, i32>): Result<string, i32> { let value = input?; return Result.Ok(value); }",
        Outcome::Blocked("Result.Ok(value)"),
    ),
    (
        "function probe(text: string): Result<bool, i32> { let value = Result<string, i32>.Ok(text)?; return Result.Ok(true); }",
        Outcome::Blocked("Result<string, i32>.Ok(text)?"),
    ),
    (
        "function make(text: string): Result<string, i32> { return Result.Ok(text); }\nfunction probe(text: string): Result<bool, i32> { let value = make(text)?; return Result.Ok(true); }",
        Outcome::Blocked("make(text)?"),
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

#[test]
fn owning_text_result_cases_keep_their_outcomes() {
    for (source, outcome) in CASES {
        probe(
            "propagation::result_text::owning_text_result_cases_keep_their_outcomes",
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
                let target = run(AnalysisLimits::default());
                assert_eq!(target.completion(), expected, "{source}");
                assert_eq!(target.mir().is_some(), expected == Completion::Checked);
                let graph = analyze_ownership(receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes");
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
