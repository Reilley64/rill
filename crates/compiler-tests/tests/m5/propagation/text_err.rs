use super::*;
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

const CASES: [(&str, Outcome); 24] = [
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { let flag = input?; return Result.Ok(flag); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { let flag = ((input))?; return Result.Ok(flag); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { let flag = (input?); return Result.Ok(flag); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { let held = input; let flag = held?; return Result.Ok(flag); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { input?; return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>.Err, tail: string): Result<bool, string> { let flag = input?; return Result.Ok(flag); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>.Ok, tail: string): Result<bool, string> { let flag = input?; return Result.Ok(flag); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { return input; }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { let flag = input?; return (Result.Ok(flag)); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>, flag: bool): Result<bool, string> { if (flag) { let value = input?; } else { let other = input?; } return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>, flag: bool): Result<bool, string> { while (true) { let value = input?; break; } return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>.Err, source: Result<string, string>.Err, tail: string): Result<bool, string> { let _ = input ? (source?); return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>.Err, source: Result<string, string>.Err, tail: string): Result<bool, string> { let flag = input ? (source?); return Result.Ok(flag); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>.Err, source: Result<string, string>.Err, tail: string): Result<bool, string> { let _ = ((input)) ? ((source)?); return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>.Err, source: Result<string, string>.Err, tail: string): Result<bool, string> { let _ = input ? ((source?)); return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>.Err, source: Result<string, string>.Err, flag: bool): Result<bool, string> { if (flag) { let _ = input ? (source?); } else { let _ = input ? (source?); } return Result.Ok(true); }",
        Outcome::Checked,
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { let flag = input?; let again = input?; return Result.Ok(flag); }",
        Outcome::Rejected(
            "R0200",
            ("again = input", "input"),
            ("flag = input", "input"),
        ),
    ),
    (
        "function probe(source: Result<string, string>.Err, tail: string): Result<bool, string> { let _ = source ? (source?); return Result.Ok(true); }",
        Outcome::Rejected("R0200", ("(source?)", "source"), ("= source ?", "source")),
    ),
    (
        "function probe(input: Result<bool, string>): Result<bool, string> { let view = &input; let flag = input?; let _ = view; return Result.Ok(flag); }",
        Outcome::Rejected(
            "R0203",
            ("flag = input", "input"),
            ("view = &input", "&input"),
        ),
    ),
    (
        "function probe(input: Result<bool, string>, tail: string): Result<bool, string> { let flag = input ? tail; return Result.Ok(flag); }",
        Outcome::Blocked("input ? tail"),
    ),
    (
        "function carryFailure(source: Result<string, string>.Err): Result<string, string>.Err { return source; }\nfunction probe(input: Result<bool, string>.Err, source: Result<string, string>.Err, tail: string): Result<bool, string> { let _ = input ? (carryFailure(source)?); return Result.Ok(true); }",
        Outcome::Blocked("carryFailure(source)"),
    ),
    (
        "function label(value: string): string { return value; }\nfunction probe(input: Result<bool, string>.Err, source: Result<string, string>.Err, tail: string): Result<bool, string> { let _ = input ? (label(source?)); return Result.Ok(true); }",
        Outcome::Blocked("(label(source?))"),
    ),
    (
        "function probe(input: Result<string, string>, tail: string): Result<bool, string> { let flag = input?; return Result.Ok(true); }",
        Outcome::Blocked("input?"),
    ),
    (
        "function probe(input: Result<bool, i32>): Result<bool, string> { return Result.Ok(input ? \"outer\"); }",
        Outcome::Blocked("Result.Ok(input ? \"outer\")"),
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
fn string_error_cases_keep_their_outcomes() {
    for (source, outcome) in CASES {
        probe(
            "propagation::text_err::string_error_cases_keep_their_outcomes",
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
