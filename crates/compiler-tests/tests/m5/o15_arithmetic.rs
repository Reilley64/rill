use super::*;
use compiler::analysis::ownership::{GraphCompletion, GraphReport, analyze_ownership, lower_root};
use compiler::analysis::scalars::BodyOwner;
use compiler::analysis::typed::TypedCompletion;
use compiler::loader::DeclarationKind;

const O15: &str = r#"
function counter(): i32 {
  let mut initial = 0i32;
  let mut next: mut () => i32 = () => {
    initial += 1i32;
    return initial;
  };
  let first = next();
  let second = next();
  return first * 10i32 + second;
}
expect counter() == 12i32;
"#;

const ORIGINAL_COUNTER: &str = r#"
function originalCounter(): i32 {
    let mut initial = 0i32;
    let mut next: mut () => i32 = () => { initial += 1i32; return initial; };
    let first = next();
    let second = next();
    return first * 10i32 + second;
}
expect originalCounter() == 12i32;
"#;

#[test]
fn rfc_counter_has_targeted_and_graph_mir() {
    counter_probe(
        "o15_arithmetic::rfc_counter_has_targeted_and_graph_mir",
        O15,
        "counter",
    );
}

#[test]
fn ledger_counter_has_targeted_and_graph_mir() {
    counter_probe(
        "o15_arithmetic::ledger_counter_has_targeted_and_graph_mir",
        ORIGINAL_COUNTER,
        "originalCounter",
    );
}

fn counter_probe(test: &str, source: &str, name: &str) {
    probe(test, source, |request, module, receipt| {
        let decl = named(module, name);
        let query_raw = |limits| lower_body(receipt, module, &decl.id, limits).unwrap();
        let query = |limits| query_raw(limits).expect_finished("the body lowering finishes");
        let target = query(AnalysisLimits::default());
        assert_eq!(
            target.completion(),
            Completion::Checked,
            "{:?}",
            target
                .blocked_at()
                .map(|s| s.span.bytes().escape_ascii().to_string())
        );
        assert!(target.findings().is_empty());
        check_counter(target.mir().unwrap());

        let graph = analyze_ownership(receipt, AnalysisLimits::default())
            .expect_finished("the ownership run finishes");
        let root = graph_root(&graph, module, decl.node);
        assert_eq!(root.ordinary_completion(), Completion::Checked);
        check_counter(root.ordinary_mir().unwrap());

        let expect = module
            .declarations
            .iter()
            .find(|d| d.id.kind == DeclarationKind::Expectation)
            .unwrap();
        let expectation = lower_root(
            receipt,
            module,
            BodyOwner::Declaration(&expect.id),
            AnalysisLimits::default(),
        )
        .unwrap()
        .expect_finished("the root lowering finishes");
        let root = graph_root(&graph, module, expect.node);
        assert!(expectation.findings().is_empty());
        for (completion, mir) in [
            (expectation.completion(), expectation.mir()),
            (root.ordinary_completion(), root.ordinary_mir()),
        ] {
            assert_eq!(completion, Completion::Checked);
            check_expectation(mir.unwrap(), &decl.id, &format!("{name}()"), "12i32");
        }

        let foreign = loader::load_installed(request.clone()).unwrap();
        let foreign = foreign
            .modules()
            .iter()
            .find(|m| m.key == module.key)
            .unwrap();
        let zero = AnalysisLimits {
            max_work: 0,
            max_entries: 0,
            max_depth: 0,
        };
        assert!(lower_body(receipt, foreign, &decl.id, zero).is_err());
        assert!(lower_body(receipt, module, &named(foreign, name).id, zero).is_err());
    });
}

#[test]
fn counter_graph_is_incomplete_at_default_limits() {
    probe(
        "o15_arithmetic::counter_graph_is_incomplete_at_default_limits",
        O15,
        |_, _, receipt| {
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert_eq!(graph.completion(), GraphCompletion::Incomplete);
        },
    );
}

#[test]
fn counter_expectation_is_checked_on_the_installed_baseline() {
    let baseline = include_str!("../../../../tests/installed/typed/main.rill");
    let checks = include_str!("../../../../tests/installed/typed/checks.rill");
    let counter = ORIGINAL_COUNTER.replace("originalCounter", "counter");
    installed(
        "o15_arithmetic::counter_expectation_is_checked_on_the_installed_baseline",
        |request| {
            fs::write(
                &request.entry,
                format!("{baseline}{}", counter.trim_start()),
            )
            .unwrap();
            fs::write(request.entry.with_file_name("checks.rill"), checks).unwrap();
            for test_mode in [false, true] {
                let graph = loader::load_installed(InstalledRequest {
                    test_mode,
                    ..request.clone()
                })
                .unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().unwrap();
                let module = graph
                    .modules()
                    .iter()
                    .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                    .unwrap();
                let expect = module
                    .declarations
                    .iter()
                    .find(|d| {
                        d.id.kind == DeclarationKind::Expectation
                            && d.span.bytes().starts_with(b"expect counter(")
                    })
                    .unwrap();
                let query = |cap| {
                    lower_root(&receipt, module, BodyOwner::Declaration(&expect.id), cap)
                        .unwrap()
                        .expect_finished("the root lowering finishes")
                };
                let target = query(AnalysisLimits::default());
                assert_eq!(target.completion(), Completion::Checked);
                assert!(target.findings().is_empty());
                let counter = &named(module, "counter").id;
                check_expectation(target.mir().unwrap(), counter, "counter()", "12i32");
                let graph = analyze_ownership(&receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes");
                let root = graph_root(&graph, module, expect.node);
                assert_eq!(root.ordinary_completion(), Completion::Checked);
                check_expectation(root.ordinary_mir().unwrap(), counter, "counter()", "12i32");
            }
        },
    );
}

fn check_expectation(mir: &Mir<'_>, callee: &loader::DeclarationId, call: &str, literal: &str) {
    let path = straight_blocks(mir, mir.entry);
    assert_eq!(
        path.last().unwrap().terminator,
        Terminator::FinishExpectation
    );
    let ops = path
        .iter()
        .map(|block| &block.operation)
        .filter(|op| !matches!(op, Operation::None))
        .collect::<Vec<_>>();
    let [
        Operation::Call { callee: called, .. },
        Operation::Initialize(right_value),
        Operation::EqualI32 { left, right, into },
        Operation::Export(exported),
    ] = ops.as_slice()
    else {
        panic!("expected call, literal, comparison and export: {ops:?}");
    };
    assert_eq!(*called, callee);
    assert_eq!(left.root.span.bytes(), call.as_bytes());
    assert_eq!(right.root.span.bytes(), literal.as_bytes());
    assert_eq!(right.root.node, right_value.root.node);
    assert_eq!(
        into.root.span.bytes(),
        format!("{call} == {literal}").as_bytes()
    );
    assert_eq!(exported.root.node, into.root.node);
}

#[test]
fn unsupported_equality_keeps_its_blocker_sites() {
    probe(
        "o15_arithmetic::unsupported_equality_keeps_its_blocker_sites",
        r#"
function seven(): i32 { return 7i32; }
function ready(): bool { return true; }
function wide(): i64 { return 7i64; }
function different(left: i32, right: i32): bool { return left != right; }
function computed(left: i32, right: i32): bool { return left * right == right; }
expect seven() != 7i32;
expect ready() == true;
expect wide() == 7i64;
expect seven() < 8i32;
expect seven() + 1i32 == 8i32;
expect ((seven() + 1i32)) == 8i32;
expect seven() == 7i32 && true;
"#,
        |_, module, receipt| {
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert_eq!(graph.completion(), GraphCompletion::Incomplete);
            checked_roots(
                module,
                receipt,
                &graph,
                &[
                    "function computed(",
                    "expect seven() + 1i32 == 8i32;",
                    "expect ((seven() + 1i32)) == 8i32;",
                    "function different(",
                    "expect seven() != 7i32;",
                    "expect ready() == true;",
                    "expect seven() < 8i32;",
                    "expect seven() == 7i32 && true;",
                ],
            );
            for (root, blocker) in [("expect wide() == 7i64;", "wide() == 7i64")] {
                let decl = written(module, root);
                let query = |cap| {
                    lower_root(receipt, module, BodyOwner::Declaration(&decl.id), cap)
                        .unwrap()
                        .expect_finished("the root lowering finishes")
                };
                let target = query(AnalysisLimits::default());
                assert_eq!(target.completion(), Completion::Incomplete, "{root}");
                assert!(target.mir().is_none() && target.findings().is_empty());
                assert_eq!(
                    target.blocked_at().unwrap().span.bytes(),
                    blocker.as_bytes()
                );
                let graph_root = graph_root(&graph, module, decl.node);
                assert_eq!(graph_root.ordinary_completion(), Completion::Incomplete);
                assert!(graph_root.ordinary_mir().is_none());
                assert_eq!(
                    graph_root.blocked_at().unwrap().span.bytes(),
                    blocker.as_bytes()
                );
            }
        },
    );
}

#[test]
fn i32_equality_is_not_a_counter_special_case() {
    probe(
        "o15_arithmetic::i32_equality_is_not_a_counter_special_case",
        r#"
function seven(): i32 { return 7i32; }
function same(left: i32, right: i32): bool { return left == right; }
function scaled(left: i32, right: i32): bool { return ((left * 10i32 + right)) == (right); }
expect seven() == 7i32;
expect (((seven()))) == ((7i32));
expect 7i32 == seven();
"#,
        |_, module, receipt| {
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert_eq!(graph.completion(), GraphCompletion::Incomplete);
            let seven = &named(module, "seven").id;
            for root in [
                "function same(",
                "function scaled(",
                "expect seven() == 7i32;",
                "expect (((seven()))) == ((7i32));",
                "expect 7i32 == seven();",
            ] {
                let decl = written(module, root);
                let query = |cap| {
                    lower_root(receipt, module, BodyOwner::Declaration(&decl.id), cap)
                        .unwrap()
                        .expect_finished("the root lowering finishes")
                };
                let target = query(AnalysisLimits::default());
                assert_eq!(target.completion(), Completion::Checked, "{root}");
                assert!(target.findings().is_empty());
                let graph_root = graph_root(&graph, module, decl.node);
                assert_eq!(graph_root.ordinary_completion(), Completion::Checked);
                for mir in [target.mir().unwrap(), graph_root.ordinary_mir().unwrap()] {
                    match root {
                        "function same(" => {
                            let [
                                Operation::EqualI32 { left, right, into },
                                Operation::Export(exported),
                            ] = equality_effects(mir, Terminator::Return).as_slice()
                            else {
                                panic!("{root}: expected comparison then export");
                            };
                            assert_eq!(left.root.span.bytes(), b"left");
                            assert_eq!(right.root.span.bytes(), b"right");
                            assert_eq!(into.root.span.bytes(), b"left == right");
                            assert_eq!(exported.root.node, into.root.node);
                        }
                        "function scaled(" => {
                            let [
                                Operation::CheckedI32Multiply { .. },
                                Operation::CheckedI32Add { into: sum, .. },
                                Operation::EqualI32 { left, right, into },
                                Operation::Export(exported),
                            ] = equality_effects(mir, Terminator::Return).as_slice()
                            else {
                                panic!("{root}: expected arithmetic, comparison, export");
                            };
                            assert_eq!(left.root.node, sum.root.node);
                            assert_eq!(left.root.span.bytes(), b"((left * 10i32 + right))");
                            assert_eq!(right.root.span.bytes(), b"(right)");
                            assert_eq!(exported.root.node, into.root.node);
                        }
                        "expect seven() == 7i32;" => {
                            check_expectation(mir, seven, "seven()", "7i32")
                        }
                        "expect (((seven()))) == ((7i32));" => {
                            check_expectation(mir, seven, "(((seven())))", "((7i32))")
                        }
                        _ => {
                            let [
                                Operation::Initialize(literal),
                                Operation::Call { callee: called, .. },
                                Operation::EqualI32 { left, right, into },
                                Operation::Export(exported),
                            ] = equality_effects(mir, Terminator::FinishExpectation).as_slice()
                            else {
                                panic!("{root}: expected literal, call, comparison, export");
                            };
                            assert_eq!(*called, seven);
                            assert_eq!(left.root.node, literal.root.node);
                            assert_eq!(right.root.span.bytes(), b"seven()");
                            assert_eq!(into.root.span.bytes(), b"7i32 == seven()");
                            assert_eq!(exported.root.node, into.root.node);
                        }
                    }
                }
            }
        },
    );
}

fn equality_effects<'a, 'g>(mir: &'a Mir<'g>, end: Terminator) -> Vec<&'a Operation<'g>> {
    let path = straight_blocks(mir, mir.entry);
    assert_eq!(path.last().unwrap().terminator, end);
    path.iter()
        .map(|block| &block.operation)
        .filter(|op| {
            arithmetic_effect(op)
                || matches!(
                    op,
                    Operation::Call { .. } | Operation::Initialize(_) | Operation::EqualI32 { .. }
                )
        })
        .collect()
}

fn written<'g>(module: &'g loader::Module, prefix: &str) -> &'g loader::Declaration {
    module
        .declarations
        .iter()
        .find(|d| d.span.bytes().starts_with(prefix.as_bytes()))
        .unwrap()
}

#[test]
fn arithmetic_local_reads_do_not_depend_on_the_module_path() {
    const SHORT: &str = "short.rill";
    const LONG: &str = "arithmetic_read_from_a_module_with_a_much_longer_path.rill";
    const BODIES: &str = r#"
export function mix(left: i32, right: i32): i32 { return left * 10i32 + right; }
export function pick(left: i32, right: i32): i32 { return right; }
"#;
    installed(
        "o15_arithmetic::arithmetic_local_reads_do_not_depend_on_the_module_path",
        |request| {
            fs::write(
                &request.entry,
                format!(
                    "{IMPORTS}\nimport short::mix as shortMix;\n\
                     import arithmetic_read_from_a_module_with_a_much_longer_path::mix as longMix;\n"
                ),
            )
            .unwrap();
            for file in [SHORT, LONG] {
                fs::write(request.entry.with_file_name(file), BODIES).unwrap();
            }
            for test_mode in [false, true] {
                let graph = loader::load_installed(InstalledRequest {
                    test_mode,
                    ..request.clone()
                })
                .unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().unwrap();
                let work = |path: &str, name: &str| {
                    let module = graph
                        .modules()
                        .iter()
                        .find(|m| m.key.origin == Origin::Application && m.key.path == path)
                        .unwrap();
                    let target = lower_body(
                        &receipt,
                        module,
                        &named(module, name).id,
                        AnalysisLimits::default(),
                    )
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                    assert_eq!(target.completion(), Completion::Checked, "{path} {name}");
                    target.statistics().work as isize
                };
                let arithmetic = work(LONG, "mix") - work(SHORT, "mix");
                let control = work(LONG, "pick") - work(SHORT, "pick");
                assert_eq!(arithmetic - control, 0);
            }
        },
    );
}

fn check_counter(mir: &Mir<'_>) {
    let path = linear(mir, mir.entry);
    let effects: Vec<_> = path
        .iter()
        .copied()
        .filter(|op| matches!(op, Operation::InvokeMutableI32Cell { .. }) || arithmetic_effect(op))
        .collect();
    let [
        Operation::InvokeMutableI32Cell {
            receiver,
            origin,
            field,
            into: first,
            addend: 1,
        },
        Operation::InvokeMutableI32Cell {
            receiver: second_receiver,
            origin: second_origin,
            field: second_field,
            into: second,
            addend: 1,
        },
        mul,
        add,
        export,
    ] = effects.as_slice()
    else {
        panic!("expected both same-cell calls, checked arithmetic, then export");
    };
    assert_eq!(receiver.root.node, second_receiver.root.node);
    assert_eq!(origin.node, second_origin.node);
    assert_eq!(field.node, second_field.node);
    assert_ne!(first.root.node, second.root.node);
    let inputs = check_mix(&[*mul, *add, *export], 10, [b"first", b"second"]);
    assert_eq!(inputs, [first.root.node, second.root.node]);
    let exported = path
        .iter()
        .position(|op| matches!(op, Operation::Export(_)))
        .unwrap();
    let ended: Vec<_> = path
        .iter()
        .enumerate()
        .filter_map(|(i, op)| {
            matches!(op, Operation::Cleanup(actions) if actions.iter().any(|a|
            matches!(a, Obligation::EndStorage(place) if place.root.node == receiver.root.node)))
            .then_some(i)
        })
        .collect();
    assert!(matches!(ended.as_slice(), [i] if *i > exported));
}

fn arithmetic_effect(op: &Operation<'_>) -> bool {
    matches!(
        op,
        Operation::CheckedI32Multiply { .. }
            | Operation::CheckedI32Add { .. }
            | Operation::Export(_)
    )
}

fn check_mix(ops: &[&Operation<'_>], factor: i32, inputs: [&[u8]; 2]) -> [usize; 2] {
    let [
        Operation::CheckedI32Multiply {
            left,
            literal,
            into: product,
        },
        Operation::CheckedI32Add {
            left: add_left,
            right,
            into: sum,
        },
        Operation::Export(output),
    ] = ops
    else {
        panic!("expected checked multiplication, addition, then export");
    };
    assert_eq!(*literal, factor);
    assert_eq!([left.root.span.bytes(), right.root.span.bytes()], inputs);
    assert_eq!(add_left.root.node, product.root.node);
    assert_eq!(output.root.node, sum.root.node);
    [left.root.node, right.root.node]
}

#[test]
fn checked_arithmetic_is_not_a_counter_special_case() {
    probe(
        "o15_arithmetic::checked_arithmetic_is_not_a_counter_special_case",
        r#"
function mix(left: i32, right: i32): i32 { return (((left) * ((0x11i32)))) + ((right)); }
function otherWidth(left: i64, right: i64): i64 { return left * 10i64 + right; }
function computedRight(left: i32, right: i32): i32 { return left + (right * 10i32); }
"#,
        |_, module, receipt| {
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let query = |name| {
                lower_body(
                    receipt,
                    module,
                    &named(module, name).id,
                    AnalysisLimits::default(),
                )
                .unwrap()
                .expect_finished("the body lowering finishes")
            };
            let mix = query("mix");
            let root = graph_root(&graph, module, named(module, "mix").node);
            for mir in [mix.mir().unwrap(), root.ordinary_mir().unwrap()] {
                let ops: Vec<_> = linear(mir, mir.entry)
                    .into_iter()
                    .filter(|op| arithmetic_effect(op))
                    .collect();
                check_mix(&ops, 17, [b"left: i32", b"right: i32"]);
            }
            for (name, expected) in [("otherWidth", "left * 10i64 + right")] {
                let target = query(name);
                let root = graph_root(&graph, module, named(module, name).node);
                assert!(target.findings().is_empty());
                for (completion, mir, blocked) in [
                    (target.completion(), target.mir(), target.blocked_at()),
                    (
                        root.ordinary_completion(),
                        root.ordinary_mir(),
                        root.blocked_at(),
                    ),
                ] {
                    assert_eq!(completion, Completion::Incomplete, "{name}");
                    assert!(mir.is_none());
                    assert_eq!(blocked.unwrap().span.bytes(), expected.as_bytes());
                }
            }
            let target = query("computedRight");
            let root = graph_root(&graph, module, named(module, "computedRight").node);
            assert!(target.findings().is_empty());
            for (completion, mir) in [
                (target.completion(), target.mir()),
                (root.ordinary_completion(), root.ordinary_mir()),
            ] {
                assert_eq!(completion, Completion::Checked, "computedRight");
                assert!(mir.is_some());
            }
            assert!(target.blocked_at().is_none());
            assert!(root.blocked_at().is_none());
        },
    );
}

#[test]
fn arithmetic_forms_check_at_their_sites() {
    probe(
        "o15_arithmetic::arithmetic_forms_check_at_their_sites",
        r#"
function direct(left: i32, right: i32): i32 { return left * right; }
function computed(left: i32, right: i32): i32 { return left * (4i32 + 6i32) + right; }
function grouped(left: i32, right: i32): i32 {
    return (((left * (((((((((4i32 + 6i32)))))))))))) + right;
}
function scoped(left: i32, gate: bool): i32 {
    if (gate) {
        let right = 3i32;
        return left * (4i32 + 6i32) + right;
    }
    return left;
}
function screened(xs: List<i32>, left: i32, right: i32): i32 {
    for (let item of xs) { return left * (4i32 + 6i32) + right; }
    return 0i32;
}
"#,
        |_, module, receipt| {
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert_eq!(graph.completion(), GraphCompletion::Incomplete);
            checked_rows(
                module,
                receipt,
                &graph,
                &["direct", "computed", "grouped", "scoped"],
            );
            for (name, expected) in [(
                "screened",
                "for (let item of xs) { return left * (4i32 + 6i32) + right; }",
            )] {
                let decl = named(module, name);
                let query = |cap| lower_body(receipt, module, &decl.id, cap).unwrap();
                let target =
                    query(AnalysisLimits::default()).expect_finished("the body lowering finishes");
                assert_eq!(target.completion(), Completion::Incomplete, "{name}");
                assert!(target.mir().is_none() && target.findings().is_empty());
                assert_eq!(
                    target.blocked_at().unwrap().span.bytes(),
                    expected.as_bytes()
                );
                let root = graph_root(&graph, module, decl.node);
                assert_eq!(root.ordinary_completion(), Completion::Incomplete, "{name}");
                assert!(root.ordinary_mir().is_none());
                assert_eq!(root.blocked_at().unwrap().span.bytes(), expected.as_bytes());
            }
        },
    );
}

#[test]
fn arrow_body_arithmetic_stays_incomplete_at_its_sites() {
    probe(
        "o15_arithmetic::arrow_body_arithmetic_stays_incomplete_at_its_sites",
        r#"
function arrowInvoked(first: i32, second: i32): i32 {
    let f = () => first * 10i32 + second;
    return f();
}
function arrowUninvoked(first: i32, second: i32): i32 {
    let f = () => first * 10i32 + second;
    return first;
}
"#,
        |_, module, receipt| {
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert_eq!(graph.completion(), GraphCompletion::Incomplete);
            for (name, expected) in [
                ("arrowInvoked", "f()"),
                ("arrowUninvoked", "() => first * 10i32 + second"),
            ] {
                let decl = named(module, name);
                let query = |cap| lower_body(receipt, module, &decl.id, cap).unwrap();
                let target =
                    query(AnalysisLimits::default()).expect_finished("the body lowering finishes");
                assert_eq!(target.completion(), Completion::Incomplete, "{name}");
                assert!(target.mir().is_none() && target.findings().is_empty());
                assert_eq!(
                    target.blocked_at().unwrap().span.bytes(),
                    expected.as_bytes()
                );
                let root = graph_root(&graph, module, decl.node);
                assert_eq!(root.ordinary_completion(), Completion::Incomplete, "{name}");
                assert_eq!(root.blocked_at().unwrap().span.bytes(), expected.as_bytes());
            }
        },
    );
}

#[test]
fn mixed_widths_do_not_issue_a_typed_receipt() {
    probe_report(
        "o15_arithmetic::mixed_widths_do_not_issue_a_typed_receipt",
        "function mixed(left: i32, right: i64): i32 { return left * 10i32 + right; }",
        |_, _, typed| {
            assert_eq!(typed.completion(), TypedCompletion::Incomplete);
            assert!(typed.receipt().is_none());
            assert!(
                typed
                    .bodies()
                    .findings()
                    .iter()
                    .any(|finding| finding.kind.code() == "R0100")
            );
        },
    );
}

#[test]
fn checked_traps_are_retained_when_evaluated_but_not_hoisted() {
    probe(
        "o15_arithmetic::checked_traps_are_retained_when_evaluated_but_not_hoisted",
        r#"
function trapAdd(owner: string): i32 {
    let high = 2147483647i32;
    let one = 1i32;
    return high + one;
}
function discard(owner: string): i32 {
    let high = 2147483647i32;
    let one = 1i32;
    high * 2i32 + one;
    return 0i32;
}
function skip(owner: string): i32 {
    let high = 2147483647i32;
    let one = 1i32;
    return 0i32;
    high * 2i32 + one;
}
function constantDead(owner: string): i32 {
    let high = 2147483647i32;
    let one = 1i32;
    if (false) { high * 2i32 + one; }
    return 0i32;
}
"#,
        |_, module, receipt| {
            let graph = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            for (name, expected, branch) in [
                ("trapAdd", &[b"+".as_slice()][..], None),
                ("discard", &[b"*".as_slice(), b"+".as_slice()][..], None),
                ("skip", &[][..], None),
                ("constantDead", &[][..], Some(false)),
                (
                    "constantDead",
                    &[b"*".as_slice(), b"+".as_slice()][..],
                    Some(true),
                ),
            ] {
                let decl = named(module, name);
                let target = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                let root = graph_root(&graph, module, decl.node);
                for mir in [target.mir().unwrap(), root.ordinary_mir().unwrap()] {
                    let path = match branch {
                        None => linear(mir, mir.entry),
                        Some(taken) => branch_path(mir, taken),
                    };
                    let mut checked = Vec::new();
                    let mut export = None;
                    let mut dropped = 0;
                    for op in path {
                        match op {
                            Operation::CheckedI32Multiply {
                                left, literal: 2, ..
                            } => {
                                assert_eq!(left.root.span.bytes(), b"high");
                                assert!(export.is_none());
                                checked.push(b"*".as_slice());
                            }
                            Operation::CheckedI32Add { right, into, .. } => {
                                assert_eq!(right.root.span.bytes(), b"one");
                                assert!(export.is_none());
                                if name == "trapAdd" {
                                    assert_eq!(into.root.span.bytes(), b"high + one");
                                }
                                checked.push(b"+".as_slice());
                            }
                            Operation::Export(output) => export = Some(output.root.span.bytes()),
                            Operation::Drop(place)
                                if place.root.span.bytes() == b"owner: string" =>
                            {
                                assert!(export.is_some());
                                dropped += 1;
                            }
                            Operation::Cleanup(actions) => {
                                for action in actions {
                                    if matches!(action, Obligation::Drop(place) if place.root.span.bytes() == b"owner: string")
                                    {
                                        assert!(export.is_some());
                                        dropped += 1;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    assert_eq!(checked, expected, "{name}");
                    assert_eq!(dropped, 1, "{name}");
                    assert_eq!(
                        export,
                        Some(if name == "trapAdd" {
                            b"high + one".as_slice()
                        } else {
                            b"0i32".as_slice()
                        })
                    );
                }
            }
        },
    );
}

fn branch_path<'a, 'g>(mir: &'a Mir<'g>, taken: bool) -> Vec<&'a Operation<'g>> {
    let mut ops = Vec::new();
    let mut pc = mir.entry;
    for _ in 0..mir.blocks.len() {
        let block = &mir.blocks[pc];
        ops.push(&block.operation);
        match block.terminator {
            Terminator::Goto(next) => pc = next,
            Terminator::Branch { yes, no } | Terminator::BranchOn { yes, no, .. } => {
                pc = if taken { yes } else { no }
            }
            Terminator::Return => return ops,
            other => panic!("expected a path with one branch, got {other:?}"),
        }
    }
    panic!("path did not reach a return");
}

fn checked_rows(
    module: &loader::Module,
    receipt: &TypedReceipt<'_, '_>,
    graph: &GraphReport<'_>,
    rows: &[&str],
) {
    for &name in rows {
        let decl = named(module, name);
        let target = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
            .unwrap()
            .expect_finished("the body lowering finishes");
        assert_eq!(target.completion(), Completion::Checked, "{name}");
        assert!(target.findings().is_empty() && target.blocked_at().is_none());
        assert!(target.mir().is_some());
        let root = graph_root(graph, module, decl.node);
        assert_eq!(root.ordinary_completion(), Completion::Checked, "{name}");
    }
}

fn checked_roots(
    module: &loader::Module,
    receipt: &TypedReceipt<'_, '_>,
    graph: &GraphReport<'_>,
    rows: &[&str],
) {
    for &prefix in rows {
        let decl = written(module, prefix);
        let target = lower_root(
            receipt,
            module,
            BodyOwner::Declaration(&decl.id),
            AnalysisLimits::default(),
        )
        .unwrap()
        .expect_finished("the root lowering finishes");
        assert_eq!(target.completion(), Completion::Checked, "{prefix}");
        assert!(target.findings().is_empty() && target.blocked_at().is_none());
        assert!(target.mir().is_some());
        let root = graph_root(graph, module, decl.node);
        assert_eq!(root.ordinary_completion(), Completion::Checked, "{prefix}");
    }
}

fn named<'g>(module: &'g loader::Module, name: &str) -> &'g loader::Declaration {
    module
        .declarations
        .iter()
        .find(|d| d.name.as_deref() == Some(name))
        .unwrap()
}

fn graph_root<'a, 'g>(
    graph: &'a GraphReport<'g>,
    module: &'g loader::Module,
    node: usize,
) -> &'a compiler::analysis::ownership::RootReport<'g> {
    graph
        .roots()
        .iter()
        .find(|r| r.site().module == &module.key && r.site().node == node)
        .unwrap()
}
