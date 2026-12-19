use super::*;
use compiler::analysis::typed::TypedCompletion;
use compiler::analysis::{
    Statistics,
    ownership::{DependencyContract, GraphCompletion, Place, analyze_ownership},
    scalars::BodyOwner,
};

const SIBLINGS: &str = r#"
function forward(input: Option<&mut bool>): Option<&mut bool> {
    let view = input?;
    return Option.Some(view);
}
function choose(left: Option<&mut bool>, right: Option<&mut bool>): Option<&mut bool> {
    let view = left?;
    return Option.Some(view);
}
function generic<T>(input: Option<T>): Option<T> { return input; }
"#;

fn declaration<'g>(module: &'g loader::Module, name: &str) -> &'g loader::Declaration {
    module
        .declarations
        .iter()
        .find(|d| d.name.as_deref() == Some(name))
        .unwrap()
}

fn same(left: Place<'_>, right: Place<'_>) -> bool {
    left.projection.is_none() && right.projection.is_none() && left.root.node == right.root.node
}

#[derive(Clone, Copy)]
enum Expect {
    Checked,
    Incomplete(&'static str),
    Rejected(&'static str, &'static str, &'static str),
}

impl Expect {
    fn completion(self) -> Completion {
        match self {
            Self::Checked => Completion::Checked,
            Self::Incomplete(_) => Completion::Incomplete,
            Self::Rejected(..) => Completion::SourceRejected,
        }
    }
}

fn pinned(
    (work, entries, max_depth): (usize, usize, usize),
) -> (Statistics, AnalysisLimits, Vec<AnalysisLimits>) {
    let exact = AnalysisLimits {
        max_work: work,
        max_entries: entries,
        max_depth,
    };
    let short = [
        work.checked_sub(1)
            .map(|max_work| AnalysisLimits { max_work, ..exact }),
        entries.checked_sub(1).map(|max_entries| AnalysisLimits {
            max_entries,
            ..exact
        }),
        max_depth
            .checked_sub(1)
            .map(|max_depth| AnalysisLimits { max_depth, ..exact }),
    ]
    .into_iter()
    .flatten()
    .collect();
    let stats = Statistics {
        work,
        entries,
        max_depth,
    };
    (stats, exact, short)
}

fn exclusive_relay_caller(
    test: &str,
    name: &str,
    caller: &str,
    expect: Expect,
    target: (usize, usize, usize),
    graph: [(usize, usize, usize); 3],
    graph_completion: GraphCompletion,
) {
    let source = format!("{SIBLINGS}{caller}");
    let expected = expect.completion();
    let checked = expected == Completion::Checked;
    probe(test, &source, |_, module, receipt| {
        let function = declaration(module, name);
        let (stats, exact, short) = pinned(target);
        let report = lower_body(receipt, module, &function.id, exact)
            .unwrap()
            .expect_finished("the body lowering finishes");
        assert_eq!(
            (report.completion(), report.statistics()),
            (expected, stats),
            "{name}: blocked at {:?}",
            report
                .blocked_at()
                .map(|s| s.span.bytes().escape_ascii().to_string())
        );
        assert_eq!(report.mir().is_some(), checked, "{name}");
        match expect {
            Expect::Checked => assert!(report.findings().is_empty()),
            Expect::Incomplete(site) => {
                assert!(report.findings().is_empty());
                assert_eq!(
                    report.blocked_at().map(|s| s.span.bytes()),
                    Some(site.as_bytes()),
                    "{name}"
                );
            }
            Expect::Rejected(code, site, related) => {
                let [finding] = report.findings() else {
                    panic!("{name}: one reached finding")
                };
                assert_eq!(
                    (
                        finding.code(),
                        finding.site.span.bytes(),
                        finding.related.span.bytes()
                    ),
                    (code, site.as_bytes(), related.as_bytes()),
                    "{name}"
                );
                assert_eq!(finding.site.module, &module.key);
                assert!(finding.related.span.start() < finding.site.span.start());
            }
        }
        for cap in short {
            let limited = lower_body(receipt, module, &function.id, cap).unwrap();
            crate::limit::assert_body_limit(&limited);
        }

        let [graph, parent, pre_equality] = graph;
        crate::limit::assert_graph_limit(&analyze_ownership(receipt, pinned(parent).1));
        crate::limit::assert_graph_limit(&analyze_ownership(receipt, pinned(pre_equality).1));
        let (stats, exact, short) = pinned(graph);
        let report =
            analyze_ownership(receipt, exact).expect_finished("the ownership run finishes");
        assert_eq!(
            (report.completion(), report.statistics()),
            (graph_completion, stats),
            "{name}"
        );
        let root = report
            .roots()
            .iter()
            .find(|root| {
                matches!(root.owner(),
                BodyOwner::Declaration(id) if std::ptr::eq(id, &function.id))
            })
            .unwrap();
        assert_eq!(root.ordinary_completion(), expected, "{name}");
        assert_eq!(root.ordinary_mir().is_some(), checked, "{name}");
        match expect {
            Expect::Checked => {
                let forward = &declaration(module, "forward").id;
                let relayed: Vec<_> = root
                    .dependencies()
                    .iter()
                    .filter(|edge| std::ptr::eq(edge.declaration, forward))
                    .map(|edge| edge.contract)
                    .collect();
                assert_eq!(relayed, [DependencyContract::OrdinaryCall], "{name}");
            }
            Expect::Incomplete(site) => {
                assert_eq!(
                    root.blocked_at().map(|s| s.span.bytes()),
                    Some(site.as_bytes()),
                    "{name}"
                );
                assert!(root.dependencies().is_empty(), "{name}");
            }
            Expect::Rejected(code, site, related) => {
                let found: Vec<_> = report
                    .findings()
                    .iter()
                    .filter(|f| f.site.module == &module.key)
                    .map(|f| (f.code(), f.site.span.bytes(), f.related.span.bytes()))
                    .collect();
                assert_eq!(
                    found,
                    [(code, site.as_bytes(), related.as_bytes())],
                    "{name}"
                );
            }
        }
        for cap in short {
            let limited = analyze_ownership(receipt, cap);
            crate::limit::assert_graph_limit(&limited);
        }
    });
}

#[test]
fn exclusive_option_relay_moves_the_carrier_and_descriptor() {
    let source = format!(
        "{SIBLINGS}{}",
        r#"
function callerPostfix(input: Option<&mut bool>, tail: string): Option<&mut bool> {
    let view = forward(input)?;
    return Option.Some(view);
}
"#
    );
    probe_with_typed(
        "propagation::exclusive_option_caller::exclusive_option_relay_moves_the_carrier_and_descriptor",
        &source,
        |_, module, receipt, typed| {
            let caller = declaration(module, "callerPostfix");
            let forward = declaration(module, "forward");
            let option = typed.option_role().unwrap();
            let report = lower_body(receipt, module, &caller.id, AnalysisLimits::default())
                .unwrap()
                .expect_finished("the body lowering finishes");
            let mir = report.mir().unwrap_or_else(|| {
                panic!(
                    "blocked at {:?}",
                    report.blocked_at().map(|s| s.span.bytes())
                )
            });
            assert!(report.findings().is_empty());
            assert!(!mir.blocks.iter().any(|b| matches!(
                b.operation,
                Operation::Copy { .. } | Operation::CopyOptionPayload { .. }
            )));
            let prefix = straight_blocks(mir, mir.entry);
            let [moved, invoke, test] = prefix.as_slice() else {
                panic!("move, call and branch exactly once")
            };
            let Operation::Move {
                from: input,
                into: Some(argument),
            } = moved.operation
            else {
                panic!("move the named carrier into the call stage");
            };
            assert_eq!(input.root.span.bytes(), b"input: Option<&mut bool>");
            assert!(!same(input, argument));
            let Operation::CallIntoTemporary {
                callee,
                arguments,
                into,
            } = &invoke.operation
            else {
                panic!("publish the selected call's staged result");
            };
            assert!(std::ptr::eq(*callee, &forward.id));
            assert!(matches!(arguments.as_slice(), [passed] if same(*passed, argument)));
            assert!(!same(*into, argument) && !same(*into, input));
            assert!(
                matches!(test.operation, Operation::TestVariant { operand, .. } if same(operand, *into))
            );
            let (some, none) = variant_edges(mir, mir.entry, &option.some.id, b"forward(input)");
            let success = linear(mir, some);
            let [
                Operation::TakeOptionPayload {
                    operand,
                    into: view,
                },
                Operation::Move {
                    from,
                    into: Some(descriptor),
                },
                Operation::ConstructVariant {
                    variant,
                    payload: Some(payload),
                    into: out,
                },
                Operation::Export(exported),
                ..,
            ] = success.as_slice()
            else {
                panic!("take and move one descriptor into the exported Some")
            };
            assert!(same(*operand, *into));
            assert_eq!(view.root.span.bytes(), b"view");
            assert!(same(*from, *view) && same(*descriptor, *payload) && same(*out, *exported));
            assert_eq!(*variant, &option.some.id);
            assert_return(&success, &option.some.id, true, &[b"tail: string"]);
            let failure = linear(mir, none);
            assert!(matches!(failure.as_slice(),
                [Operation::EndEmptyOption(operand), Operation::ConstructVariant { payload: None, .. },
                 Operation::Export(_), ..] if same(*operand, *into)));
            assert_return(&failure, &option.none.id, false, &[b"tail: string"]);
            for op in success.iter().chain(&failure) {
                if let Operation::Cleanup(cleanup) = op {
                    assert!(cleanup.iter().all(|entry| !matches!(entry,
                        Obligation::EndStorage(p) if same(*p, input) || same(*p, argument)
                            || same(*p, *into) || same(*p, *view))));
                }
            }
            assert!(mir.cancellation().is_none());
        },
    );
}

#[test]
fn exclusive_option_relay_callers_check_at_pinned_caps() {
    let test =
        "propagation::exclusive_option_caller::exclusive_option_relay_callers_check_at_pinned_caps";
    for (name, call, target, graph) in [
        (
            "callerPostfix",
            "forward(input)",
            (9022, 1651, 4),
            [(200670, 7124, 5), (200309, 7063, 5), (195872, 6109, 4)],
        ),
        (
            "callerGroup",
            "((forward(((input)))))",
            (9042, 1659, 8),
            [(200922, 7128, 8), (200561, 7067, 8), (196124, 6113, 8)],
        ),
    ] {
        let caller = format!(
            "function {name}(input: Option<&mut bool>): Option<&mut bool> {{\n    \
             let view = {call}?;\n    return Option.Some(view);\n}}\n"
        );
        exclusive_relay_caller(
            test,
            name,
            &caller,
            Expect::Checked,
            target,
            graph,
            GraphCompletion::Incomplete,
        );
    }
}

#[test]
fn unsupported_exclusive_relay_siblings_keep_parent_caps() {
    let test = "propagation::exclusive_option_caller::unsupported_exclusive_relay_siblings_keep_parent_caps";
    for (name, call, site, target, graph) in [
        (
            "callerComputed",
            "forward(((forward(input))))",
            "forward(((forward(input))))?",
            (3099, 275, 4),
            [(198566, 6296, 5), (198205, 6235, 5), (193300, 5281, 4)],
        ),
        (
            "callerPipe",
            "input |> forward(_)",
            "input |> forward(_)?",
            (3088, 270, 4),
            [(198255, 6291, 5), (197894, 6230, 5), (192990, 5276, 4)],
        ),
        (
            "callerGroupPipe",
            "(input |> forward(_))",
            "(input |> forward(_))?",
            (3094, 272, 4),
            [(198381, 6293, 5), (198020, 6232, 5), (193115, 5278, 4)],
        ),
        (
            "callerGeneric",
            "generic(input)",
            "generic(input)?",
            (3091, 271, 4),
            [(198318, 6292, 5), (197957, 6231, 5), (193052, 5277, 4)],
        ),
        (
            "callerMultiple",
            "choose(input, input)",
            "choose(input, input)?",
            (3093, 272, 4),
            [(198380, 6293, 5), (198019, 6232, 5), (193114, 5278, 4)],
        ),
    ] {
        let caller = format!(
            "function {name}(input: Option<&mut bool>): Option<&mut bool> {{\n    \
             let view = {call}?;\n    return Option.Some(view);\n}}\n"
        );
        exclusive_relay_caller(
            test,
            name,
            &caller,
            Expect::Incomplete(site),
            target,
            graph,
            GraphCompletion::Incomplete,
        );
    }
}

#[test]
fn exclusive_option_relay_checks_reached_moves_and_loans() {
    let test = "propagation::exclusive_option_caller::exclusive_option_relay_checks_reached_moves_and_loans";
    for (name, caller, expect, target, graph, graph_completion) in [
        (
            "reuse",
            r#"
function reuse(input: Option<&mut bool>): Option<&mut bool> {
    let view = forward(input)?;
    return input;
}
"#,
            Expect::Rejected("R0200", "input", "input"),
            (5097, 960, 4),
            [(200266, 6982, 5), (199905, 6921, 5), (195468, 5967, 4)],
            GraphCompletion::SourceRejected,
        ),
        (
            "conflict",
            r#"
function conflict(): Option<bool> {
    let mut flag = false;
    let input: Option<&mut bool> = Option.Some(&mut flag);
    let view = forward(input)?;
    let _ = &flag;
    return Option.Some(*view);
}
"#,
            Expect::Rejected("R0201", "&flag", "&mut flag"),
            (6531, 1336, 5),
            [(202241, 7358, 5), (201880, 7297, 5), (197442, 6343, 5)],
            GraphCompletion::SourceRejected,
        ),
        (
            "escape",
            r#"
function escape(): Option<&mut bool> {
    let mut flag = false;
    let input: Option<&mut bool> = Option.Some(&mut flag);
    let view = forward(input)?;
    return Option.Some(view);
}
"#,
            Expect::Rejected("R0202", "return Option.Some(view);", "flag"),
            (5492, 1182, 5),
            [(201082, 7204, 5), (200721, 7143, 5), (196283, 6189, 5)],
            GraphCompletion::SourceRejected,
        ),
        (
            "release",
            r#"
function release(): Option<bool> {
    let mut flag = false;
    let input: Option<&mut bool> = Option.Some(&mut flag);
    let view = forward(input)?;
    dispose(flag);
    return Option.Some(*view);
}
"#,
            Expect::Rejected("R0203", "dispose(flag)", "&mut flag"),
            (6647, 1345, 5),
            [(202477, 7367, 5), (202116, 7306, 5), (197678, 6352, 5)],
            GraphCompletion::SourceRejected,
        ),
        (
            "dead",
            r#"
function dead(): Option<bool> {
    let mut flag = false;
    let input: Option<&mut bool> = Option.Some(&mut flag);
    let view = forward(input)?;
    let result = *view;
    dispose(flag);
    return Option.Some(result);
}
"#,
            Expect::Checked,
            (13447, 2461, 5),
            [(203311, 7670, 5), (202950, 7609, 5), (198511, 6655, 5)],
            GraphCompletion::Incomplete,
        ),
    ] {
        exclusive_relay_caller(test, name, caller, expect, target, graph, graph_completion);
    }
}

#[test]
fn write_through_a_relayed_view_has_no_typed_receipt() {
    let source = format!(
        "{SIBLINGS}{}",
        r#"
function writeThrough(input: Option<&mut bool>): Option<bool> {
    let view = forward(input)?;
    *view = true;
    return Option.Some(true);
}
"#
    );
    probe_report(
        "propagation::exclusive_option_caller::write_through_a_relayed_view_has_no_typed_receipt",
        &source,
        |request, _, _| {
            let graph = loader::load_installed(request.clone()).unwrap();
            let (stats, exact, short) = pinned((438_549, 56_009, 12));
            let typed = crate::limit::measured("analyze_typed", "typed", exact, |l| {
                analyze_typed(&graph, l).expect_finished("the typed run finishes")
            });
            assert_eq!(typed.completion(), TypedCompletion::Incomplete);
            crate::limit::assert_stats(&typed, stats, "");
            assert!(typed.receipt().is_none());
            let pending: Vec<_> = typed
                .result_use()
                .into_iter()
                .flat_map(|uses| uses.pending())
                .map(|p| {
                    (
                        format!("{:?}", p.blocker),
                        p.site.span.bytes().escape_ascii().to_string(),
                    )
                })
                .collect();
            assert_eq!(
                pending,
                [("Storage".to_string(), "*view = true;".to_string())]
            );
            for cap in short {
                let limited = analyze_typed(&graph, cap);
                crate::limit::assert_typed_limit(&limited);
            }
        },
    );
}

#[test]
fn unpropagated_call_and_other_payload_stay_incomplete() {
    let test =
        "propagation::exclusive_option_caller::unpropagated_call_and_other_payload_stay_incomplete";
    for (name, caller, site, target, graph) in [
        (
            "caller",
            r#"
function caller(input: Option<&mut bool>): Option<&mut bool> {
    return forward(input);
}
"#,
            "forward(input)",
            (3052, 253, 4),
            [(198038, 6274, 5), (197677, 6213, 5), (192773, 5259, 4)],
        ),
        (
            "otherPayload",
            r#"
function otherPayload(input: Option<&mut i32>): Option<&mut i32> {
    let view = input?;
    return Option.Some(view);
}
"#,
            "input: Option<&mut i32>",
            (1945, 51, 0),
            [(197052, 6072, 5), (196691, 6011, 5), (191788, 5057, 4)],
        ),
    ] {
        exclusive_relay_caller(
            test,
            name,
            caller,
            Expect::Incomplete(site),
            target,
            graph,
            GraphCompletion::Incomplete,
        );
    }
}
