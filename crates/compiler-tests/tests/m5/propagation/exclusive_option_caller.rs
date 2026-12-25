use super::*;
use compiler::analysis::typed::TypedCompletion;
use compiler::analysis::{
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

fn exclusive_relay_caller(
    test: &str,
    name: &str,
    caller: &str,
    expect: Expect,
    graph_completion: GraphCompletion,
) {
    let source = format!("{SIBLINGS}{caller}");
    let expected = expect.completion();
    let checked = expected == Completion::Checked;
    probe(test, &source, |_, module, receipt| {
        let function = declaration(module, name);
        let report = lower_body(receipt, module, &function.id, AnalysisLimits::default())
            .unwrap()
            .expect_finished("the body lowering finishes");
        assert_eq!(
            report.completion(),
            expected,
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

        let report = analyze_ownership(receipt, AnalysisLimits::default())
            .expect_finished("the ownership run finishes");
        assert_eq!(report.completion(), graph_completion, "{name}");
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
fn exclusive_option_relay_callers_keep_their_outcomes() {
    let test =
        "propagation::exclusive_option_caller::exclusive_option_relay_callers_keep_their_outcomes";
    for (name, call) in [
        ("callerPostfix", "forward(input)"),
        ("callerGroup", "((forward(((input)))))"),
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
            GraphCompletion::Incomplete,
        );
    }
}

#[test]
fn unsupported_exclusive_relay_siblings_keep_their_blockers() {
    let test = "propagation::exclusive_option_caller::unsupported_exclusive_relay_siblings_keep_their_blockers";
    for (name, call, site) in [
        (
            "callerComputed",
            "forward(((forward(input))))",
            "forward(((forward(input))))?",
        ),
        ("callerPipe", "input |> forward(_)", "input |> forward(_)?"),
        (
            "callerGroupPipe",
            "(input |> forward(_))",
            "(input |> forward(_))?",
        ),
        ("callerGeneric", "generic(input)", "generic(input)?"),
        (
            "callerMultiple",
            "choose(input, input)",
            "choose(input, input)?",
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
            GraphCompletion::Incomplete,
        );
    }
}

#[test]
fn exclusive_option_relay_checks_reached_moves_and_loans() {
    let test = "propagation::exclusive_option_caller::exclusive_option_relay_checks_reached_moves_and_loans";
    for (name, caller, expect, graph_completion) in [
        (
            "reuse",
            r#"
function reuse(input: Option<&mut bool>): Option<&mut bool> {
    let view = forward(input)?;
    return input;
}
"#,
            Expect::Rejected("R0200", "input", "input"),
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
            GraphCompletion::Incomplete,
        ),
    ] {
        exclusive_relay_caller(test, name, caller, expect, graph_completion);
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
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            assert_eq!(typed.completion(), TypedCompletion::Incomplete);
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
        },
    );
}

#[test]
fn unpropagated_call_and_other_payload_stay_incomplete() {
    let test =
        "propagation::exclusive_option_caller::unpropagated_call_and_other_payload_stay_incomplete";
    for (name, caller, site) in [
        (
            "caller",
            r#"
function caller(input: Option<&mut bool>): Option<&mut bool> {
    return forward(input);
}
"#,
            "forward(input)",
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
        ),
    ] {
        exclusive_relay_caller(
            test,
            name,
            caller,
            Expect::Incomplete(site),
            GraphCompletion::Incomplete,
        );
    }
}
