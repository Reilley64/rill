use compiler::analysis::AnalysisLimits;
use compiler::analysis::ownership::{
    Cleanup as Obligation, Completion, Mir, Operation, Terminator, lower_body,
};
use compiler::analysis::typed::{TypedReceipt, TypedReport, analyze_typed};
use compiler::loader::{self, InstalledRequest, Origin};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[path = "m5/assignment_metering.rs"]
mod assignment_metering;
#[path = "m5/boundaries.rs"]
mod boundaries;
#[path = "m5/call_places.rs"]
mod call_places;
#[path = "m5/cancellation.rs"]
mod cancellation;
#[path = "m5/captures.rs"]
mod captures;
#[path = "m5/compilable.rs"]
mod compilable;
#[path = "m5/constant_branches.rs"]
mod constant_branches;
#[path = "m5/cost.rs"]
mod cost;
#[path = "m5/dead_regions.rs"]
mod dead_regions;
#[path = "m5/declaration_ordinal.rs"]
mod declaration_ordinal;
#[path = "m5/diagnostic_codes.rs"]
mod diagnostic_codes;
#[path = "m5/disposers.rs"]
mod disposers;
#[path = "m5/env.rs"]
mod env;
#[path = "m5/field_routes.rs"]
mod field_routes;
#[path = "m5/forwarded_results.rs"]
mod forwarded_results;
#[path = "m5/fresh_result_storage.rs"]
mod fresh_result_storage;
#[path = "m5/generic_calls.rs"]
mod generic_calls;
#[path = "m5/get_match.rs"]
mod get_match;
#[path = "m5/get_match_siblings.rs"]
mod get_match_siblings;
#[path = "m5/graph.rs"]
mod graph;
#[path = "m5/grouped_operands.rs"]
mod grouped_operands;
#[path = "m5/guards.rs"]
mod guards;
#[path = "m5/iteration.rs"]
mod iteration;
#[path = "m5/iteration_result_use.rs"]
mod iteration_result_use;
#[path = "m5/legacy_caps.rs"]
mod legacy_caps;
#[path = "m5/legacy_mir.rs"]
mod legacy_mir;
#[path = "support/limit.rs"]
mod limit;
#[path = "m5/limit_sweep.rs"]
mod limit_sweep;
#[path = "m5/load_on_use.rs"]
mod load_on_use;
#[path = "m5/o05_field_arithmetic.rs"]
mod o05_field_arithmetic;
#[path = "m5/o15_arithmetic.rs"]
mod o15_arithmetic;
#[path = "m5/o16_join_order.rs"]
mod o16_join_order;
#[path = "m5/operand_slot_scan.rs"]
mod operand_slot_scan;
#[path = "m5/optional_module_scan.rs"]
mod optional_module_scan;
#[path = "m5/output.rs"]
mod output;
#[path = "m5/ownership_name_scan.rs"]
mod ownership_name_scan;
#[path = "support/path_pair.rs"]
mod path_pair;
#[path = "m5/patterns.rs"]
mod patterns;
#[path = "support/pipeline.rs"]
mod pipeline;
#[path = "m5/probe.rs"]
mod probe;
#[path = "m5/propagation.rs"]
mod propagation;
#[path = "m5/prototype_status.rs"]
mod prototype_status;
#[path = "m5/records.rs"]
mod records;
#[path = "m5/rejection_lists.rs"]
mod rejection_lists;
#[path = "m5/repin_report.rs"]
mod repin_report;
#[path = "m5/retained.rs"]
mod retained;
#[path = "m5/rfc_cases.rs"]
mod rfc_cases;
#[path = "m5/roots.rs"]
mod roots;
#[path = "m5/scoped_jobs.rs"]
mod scoped_jobs;
#[path = "m5/scoped_join.rs"]
mod scoped_join;
#[path = "m5/screen_agreement.rs"]
mod screen_agreement;
#[path = "m5/slot_types.rs"]
mod slot_types;
#[path = "m5/std_boundaries.rs"]
mod std_boundaries;
#[path = "m5/std_records.rs"]
mod std_records;
mod support;
#[path = "m5/test_mode.rs"]
mod test_mode;
#[path = "m5/tuples.rs"]
mod tuples;
#[path = "m5/typed_receipt.rs"]
mod typed_receipt;

#[test]
fn ownership_from_installed_source() {
    probe(
        "ownership_from_installed_source",
        r#"
            function split(flag: bool, text: string): void {
                if (flag) { let taken = text; }
            }
            function bad(flag: bool, text: string): string {
                if (flag) { let taken = text; }
                return text;
            }
            function moved(text: string): string {
                let taken = text;
                return taken;
            }
            function lastUse(text: string): string {
                let view = &text;
                let duplicate = view;
                let last = duplicate;
                return text;
            }
            function liveAlias(text: string): &string {
                let view = &text;
                let duplicate = view;
                let taken = text;
                return duplicate;
            }
            function ownSlot(text: string): &string {
                let view = &text;
                return view;
            }
            function forward(view: &string): &string {
                let duplicate = view;
                return duplicate;
            }
            function exclusive(): void {
                let mut flag = true;
                let access = &mut flag;
                let copy = flag;
                let last = access;
            }
            function chooseView(flag: bool, left: &string, right: &string): &string {
                if (flag) { return left; }
                return right;
            }
            function callRetainsBoth(flag: bool, left: string, right: string): &string {
                let view = chooseView(flag, &left, &right);
                let gone = right;
                return view;
            }
            function check(flag: &bool): bool { return *flag; }
            function callNoBorrow(): bool {
                let mut flag = true;
                let value = check(&flag);
                flag = false;
                return value;
            }
            function releaseScalar(flag: bool): bool {
                dispose(flag);
                return flag;
            }
            function repeatMove(flag: bool, text: string): void {
                while (flag) { let taken = text; continue; }
            }
            function restore(flag: bool, text: string, next: string): string {
                let mut state = text;
                while (flag) {
                    let previous = state;
                    state = "new";
                    continue;
                }
                state = next;
                return state;
            }
            function leave(text: string, other: string): void {
                while (true) {
                    let first = text;
                    let second = other;
                    break;
                }
            }
            function ownedCapture(text: string): void {
                let job = () => text;
            }
            function consumedCapture(text: string): string {
                let job = () => text;
                return text;
            }
            function escapingCapture(text: string): () => &string {
                return () => &text;
            }
            function copiedCapture(flag: bool): bool {
                let job = () => flag;
                return flag;
            }
            function ordered(seed: &string): void {
                let mut dependent = seed;
                let source = "later";
                dependent = &source;
            }
            function leavesScope(seed: &string): &string {
                let mut view = seed;
                if (true) {
                    let owner = "inner";
                    view = &owner;
                }
                return view;
            }
            function readMut(flag: &mut bool): bool { return *flag; }
            function resumeParent(): bool {
                let mut flag = true;
                let parent = &mut flag;
                let first = readMut(parent);
                return *parent;
            }
            function freeze(flag: &mut bool): &bool { return &*flag; }
            function suspendParent(): bool {
                let mut flag = true;
                let parent = &mut flag;
                let child = freeze(parent);
                let tooSoon = *parent;
                return *child;
            }
            function unsupported(value: List<bool>): void { }
            function discardOwned(text: string): void { let _ = text; }
            function descriptorSlot(input: &bool): &&bool { return &input; }
            function keepBacking(input: &mut bool): &bool {
                let parent = input;
                return freeze(parent);
            }
            function usePair(first: &mut bool, second: &bool): bool { return *second; }
            function conflictingArgs(): bool {
                let mut flag = true;
                return usePair(&mut flag, &flag);
            }
            function nestedView(text: string): void {
                let view = &text;
                let slot = &view;
                let taken = text;
                let last = slot;
            }
            function reinitialized(seed: &string): void {
                let mut view = seed;
                let mut owner = "old";
                view = &owner;
                owner = "new";
            }
            function groupedBorrow(): bool {
                let mut flag = true;
                return readMut((&mut flag));
            }
            function localEscape(): &bool { let invalid = true; return &invalid; }
            function transitivelyBad(): bool { let result = localEscape(); return *result; }
            function recursive(flag: bool): bool {
                if (flag) { return true; }
                return recursive(true);
            }
        "#,
        |request, module, receipt| {
            let lower = |name| {
                let id = &module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
                    .id;
                lower_body(receipt, module, id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes")
            };
            let split = lower("split");
            let id = &module
                .declarations
                .iter()
                .find(|d| d.name.as_deref() == Some("split"))
                .unwrap()
                .id;
            let limits = AnalysisLimits {
                max_work: split.statistics().work,
                ..AnalysisLimits::default()
            };
            assert!(
                lower_body(receipt, module, id, limits)
                    .unwrap()
                    .expect_finished("the body lowering finishes")
                    .mir()
                    .is_some()
            );
            let limited = lower_body(
                receipt,
                module,
                id,
                AnalysisLimits {
                    max_work: limits.max_work - 1,
                    ..limits
                },
            )
            .unwrap();
            crate::limit::assert_body_limit(&limited);
            let entries = split.statistics().entries;
            assert!(
                lower_body(
                    receipt,
                    module,
                    id,
                    AnalysisLimits {
                        max_entries: entries,
                        ..limits
                    }
                )
                .unwrap()
                .expect_finished("the body lowering finishes")
                .mir()
                .is_some()
            );
            let limited = lower_body(
                receipt,
                module,
                id,
                AnalysisLimits {
                    max_entries: entries - 1,
                    ..limits
                },
            )
            .unwrap();
            crate::limit::assert_body_limit(&limited);
            let other = loader::load_installed(request.clone()).unwrap();
            let foreign = other
                .modules()
                .iter()
                .find(|m| m.key == module.key)
                .unwrap();
            assert!(lower_body(receipt, foreign, id, limits).is_err());
            let unsupported = lower("unsupported");
            assert_eq!(unsupported.completion(), Completion::Incomplete);
            assert!(unsupported.mir().is_none());
            assert_eq!(
                unsupported.blocked_at().unwrap().span.bytes(),
                b"value: List<bool>"
            );
            let mir = split.mir().unwrap_or_else(|| panic!("{split:?}"));
            let (taken, not_taken) = branch_targets(mir);
            assert!(
                matches!(path_drops(mir, taken).as_slice(), [Obligation::Drop(taken)] if taken.root.span.bytes() == b"taken")
            );
            assert!(
                matches!(path_drops(mir, not_taken).as_slice(), [Obligation::Drop(text)] if text.root.span.bytes() == b"text: string")
            );
            let leave = lower("leave");
            let mir = leave
                .mir()
                .unwrap_or_else(|| panic!("{:?}", leave.completion()));
            assert!(
                matches!(path_drops(mir, mir.entry).as_slice(), [Obligation::Drop(second), Obligation::Drop(first)] if second.root.span.bytes() == b"second" && first.root.span.bytes() == b"first")
            );
            let restore = lower("restore");
            let mir = restore
                .mir()
                .unwrap_or_else(|| panic!("{:?}", restore.completion()));
            assert!(
                mir.blocks.iter().enumerate().any(
                    |(i, block)| matches!(block.terminator, Terminator::Goto(next) if next < i)
                )
            );
            let drops: Vec<_> = mir.blocks.iter().filter(|b| matches!(b.operation, Operation::Drop(place) if place.root.span.bytes() == b"state")).collect();
            assert_eq!(
                drops.len(),
                1,
                "replace the initialized state after exiting the loop"
            );
            let Terminator::Goto(next) = drops[0].terminator else {
                panic!("drop must continue to install");
            };
            assert!(
                matches!(mir.blocks[next].operation, Operation::Install { target, .. } if target.root.span.bytes() == b"state")
            );

            for (name, caps, cleanup) in [
                (
                    "ordered",
                    (3_040, 590, 4),
                    &[
                        ("end", &b"dependent"[..]),
                        ("drop", b"source"),
                        ("end", b"seed: &string"),
                    ][..],
                ),
                (
                    "reinitialized",
                    (3_135, 648, 4),
                    &[
                        ("drop", &b"owner"[..]),
                        ("drop", b"owner"),
                        ("end", b"view"),
                        ("end", b"seed: &string"),
                    ][..],
                ),
            ] {
                assert_whole_cleanup(receipt, module, name, caps, cleanup);
            }
            let caller = lower("transitivelyBad");
            assert_eq!(caller.completion(), Completion::SourceRejected);
            assert!(caller.mir().is_none());
            assert_eq!(caller.findings()[0].code(), "R0202");
            assert_eq!(caller.findings()[0].related.span.bytes(), b"invalid");

            let rejected = lower("bad");
            assert_eq!(rejected.completion(), Completion::SourceRejected);
            assert!(rejected.mir().is_none());
            let [finding] = rejected.findings() else {
                panic!("{rejected:?}")
            };
            assert_eq!(finding.code(), "R0200");
            assert_eq!(finding.site.span.bytes(), b"text");
            assert_eq!(finding.related.span.bytes(), b"text");
            assert!(finding.related.span.start() < finding.site.span.start());

            let returned = lower("moved");
            let mir = returned.mir().unwrap();
            assert!(path_drops(mir, mir.entry).is_empty());

            let wildcard = lower("discardOwned");
            let mir = wildcard
                .mir()
                .unwrap_or_else(|| panic!("{:?}", wildcard.completion()));
            assert!(
                matches!(path_drops(mir, mir.entry).as_slice(), [Obligation::Drop(value)] if value.root.span.bytes() == b"text")
            );

            let captured = lower("ownedCapture");
            let mir = captured
                .mir()
                .unwrap_or_else(|| panic!("{:?}", captured.completion()));
            assert!(
                matches!(path_drops(mir, mir.entry).as_slice(), [Obligation::DropCapture { closure, field }] if closure.span.bytes() == b"job" && field.span.bytes() == b"text")
            );
            for name in [
                "lastUse",
                "forward",
                "chooseView",
                "check",
                "callNoBorrow",
                "copiedCapture",
                "readMut",
                "resumeParent",
                "freeze",
                "keepBacking",
                "groupedBorrow",
                "recursive",
            ] {
                let report = lower(name);
                assert_eq!(
                    report.completion(),
                    Completion::Checked,
                    "{name}: {report:?}"
                );
            }
            for (name, code) in [
                ("liveAlias", "R0203"),
                ("ownSlot", "R0202"),
                ("exclusive", "R0201"),
                ("callRetainsBoth", "R0203"),
                ("releaseScalar", "R0200"),
                ("repeatMove", "R0200"),
                ("consumedCapture", "R0200"),
                ("escapingCapture", "R0202"),
                ("leavesScope", "R0203"),
                ("suspendParent", "R0201"),
                ("descriptorSlot", "R0202"),
                ("conflictingArgs", "R0201"),
                ("nestedView", "R0203"),
            ] {
                let report = lower(name);
                assert_eq!(
                    report.completion(),
                    Completion::SourceRejected,
                    "{name}: {report:?}"
                );
                assert_eq!(report.findings()[0].code(), code, "{name}: {report:?}");
                assert!(report.mir().is_none());
            }
        },
    );
}

#[test]
fn installed_multi_module_borrow_join_and_early_exit() {
    probe_report_with_modules(
        "installed_multi_module_borrow_join_and_early_exit",
        r#"
            import borrow_api::{relay};
            function observe(view: &string): void {}
            function accepted(flag: bool, gate: Option<bool>, left: string, right: string): Option<bool> {
                let mut view = relay(&left);
                if (flag) { view = relay(&right); }
                let bit = gate?;
                observe(view);
                return Option.Some(bit);
            }
            function rejected(flag: bool, gate: Option<bool>, left: string, right: string): Option<bool> {
                let mut view = relay(&left);
                if (flag) { view = relay(&right); }
                let bit = gate?;
                dispose(right);
                observe(view);
                return Option.Some(bit);
            }
        "#,
        &[(
            "borrow_api.rill",
            "export function relay(value: &string): &string { return value; }",
        )],
        |_, module, typed| {
            let receipt = typed.receipt().unwrap_or_else(|| {
                panic!(
                    "multi-module M4 handoff: {:?}, core {:?}, body obligations {:?}",
                    typed.completion(),
                    typed.core_blockers(),
                    typed
                        .bodies()
                        .obligations()
                        .iter()
                        .map(|o| (o.reason, o.site.span.bytes().escape_ascii().to_string()))
                        .collect::<Vec<_>>()
                )
            });
            let relay = &typed
                .inventory()
                .type_facts()
                .declarations()
                .map(|facts| facts.declaration)
                .find(|decl| {
                    decl.id.module.origin == Origin::Application
                        && decl.id.module.path == "borrow_api.rill"
                        && decl.name.as_deref() == Some("relay")
                })
                .unwrap()
                .id;
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
            };
            let lower = |name| {
                lower_body(
                    &receipt,
                    module,
                    &declaration(name).id,
                    AnalysisLimits::default(),
                )
                .unwrap()
                .expect_finished("the body lowering finishes")
            };
            let accepted = lower("accepted");
            let mir = accepted.mir().unwrap_or_else(|| {
                panic!(
                    "multi-module accepted: {:?} at {:?}",
                    accepted.completion(),
                    accepted.blocked_at().map(|site| (
                        &site.module.path,
                        site.span.bytes().escape_ascii().to_string()
                    ))
                )
            });
            let before = straight_blocks(mir, mir.entry);
            let (yes, no) = branch_targets(mir);
            assert!(
                matches!(before.iter().filter_map(|block| match &block.operation {
                Operation::Borrow { .. } | Operation::Call { .. } => Some(&block.operation),
                _ => None,
            }).collect::<Vec<_>>().as_slice(), [Operation::Borrow { source, exclusive: false, .. }, Operation::Call { callee, .. }]
                if source.root.span.bytes() == b"left: string" && *callee == relay)
            );
            let through_yes = straight_blocks(mir, yes);
            let through_no = straight_blocks(mir, no);
            assert!(
                matches!(through_yes.iter().filter_map(|block| match &block.operation {
                Operation::Borrow { .. } | Operation::Call { .. } | Operation::Install { .. } => Some(&block.operation),
                _ => None,
            }).collect::<Vec<_>>().as_slice(), [Operation::Borrow { source, exclusive: false, .. }, Operation::Call { callee, .. }, Operation::Install { target, .. }]
                if source.root.span.bytes() == b"right: string" && *callee == relay && target.root.span.bytes() == b"view")
            );
            assert!(!through_no.iter().any(|block| matches!(
                block.operation,
                Operation::Call { .. } | Operation::Install { .. }
            )));
            let option = typed.option_role().unwrap();
            for arm in [through_yes, through_no] {
                let join = arm.last().unwrap();
                let (Operation::TestVariant { operand, success }, Terminator::Branch { yes, no }) =
                    (&join.operation, join.terminator)
                else {
                    panic!("expected the propagation split after each incoming path")
                };
                assert_eq!(operand.root.span.bytes(), b"gate");
                assert_eq!(*success, &option.some.id);
                let failure = linear(mir, no);
                let success = linear(mir, yes);
                let drops: &[&[u8]] = &[b"right: string", b"left: string"];
                propagation::assert_return(&failure, &option.none.id, false, drops);
                propagation::assert_return(&success, &option.some.id, true, drops);
                assert!(
                    !failure
                        .iter()
                        .any(|op| matches!(op, Operation::Call { .. }))
                );
                let route: Vec<_> = success
                    .into_iter()
                    .filter(|op| {
                        matches!(
                            op,
                            Operation::CopyOptionPayload { .. }
                                | Operation::Copy { .. }
                                | Operation::Call { .. }
                                | Operation::ConstructVariant { .. }
                                | Operation::Export(_)
                        )
                    })
                    .collect();
                assert!(matches!(route.as_slice(), [
                    Operation::CopyOptionPayload { operand: taken, into: bit },
                    Operation::Copy { from: view, into: Some(argument) }, Operation::Call { callee, .. },
                    Operation::Copy { from: returned, into: Some(staged) },
                    Operation::ConstructVariant { variant, payload: Some(payload), into }, Operation::Export(result),
                ] if taken.root.node == operand.root.node && bit.root.span.bytes() == b"bit"
                    && view.root.span.bytes() == b"view" && argument.root.span.bytes() == b"view" && *callee == &declaration("observe").id
                    && returned.root.node == bit.root.node && staged.root.node == payload.root.node
                    && *variant == &option.some.id && into.root.node == result.root.node));
            }
            let rejected = lower("rejected");
            assert_eq!(rejected.completion(), Completion::SourceRejected);
            assert!(rejected.mir().is_none());
            let [finding] = rejected.findings() else {
                panic!("expected one joined dependency finding")
            };
            assert_eq!(finding.code(), "R0203");
            let body = &module.syntax.nodes[declaration("rejected").node].span;
            for site in [&finding.site, &finding.related] {
                assert_eq!(site.module, &module.key);
                assert!(body.start() <= site.span.start() && site.span.end() <= body.end());
            }
            assert_eq!(finding.site.span.bytes(), b"dispose(right)");
            assert_eq!(finding.related.span.bytes(), b"&right");
        },
    );
}

#[test]
fn replacement_keeps_the_declaration_rank() {
    probe(
        "replacement_keeps_the_declaration_rank",
        r#"
            function rank(): void {
                let mut a = "a";
                let b = "b";
                a = "c";
            }
        "#,
        |_, module, receipt| {
            assert_whole_cleanup(
                receipt,
                module,
                "rank",
                (2_101, 131, 3),
                &[("drop", b"a"), ("drop", b"b"), ("drop", b"a")],
            );
        },
    );
}

fn probe(
    test: &str,
    source: &str,
    mut verify: impl for<'g> FnMut(&InstalledRequest, &'g loader::Module, &TypedReceipt<'_, 'g>),
) {
    probe_with_typed(test, source, |request, module, receipt, _| {
        verify(request, module, receipt);
    });
}

fn probe_with_typed(
    test: &str,
    source: &str,
    mut verify: impl for<'g> FnMut(
        &InstalledRequest,
        &'g loader::Module,
        &TypedReceipt<'_, 'g>,
        &TypedReport<'g>,
    ),
) {
    probe_report(test, source, |request, module, typed| {
        let receipt = typed.receipt().unwrap_or_else(|| {
            panic!(
                "{:?}: {:?}; {:?}; {:?}; pending Result uses {:?}",
                typed.completion(),
                typed.core_blockers(),
                typed
                    .bodies()
                    .findings()
                    .iter()
                    .map(|f| f.kind)
                    .collect::<Vec<_>>(),
                typed
                    .bodies()
                    .obligations()
                    .iter()
                    .map(|o| o.reason)
                    .collect::<Vec<_>>(),
                typed.result_use().map(|r| r
                    .pending()
                    .iter()
                    .map(|p| (p.blocker, p.site.span.bytes().escape_ascii().to_string()))
                    .collect::<Vec<_>>())
            )
        });
        verify(request, module, &receipt, typed);
    });
}

fn probe_report(
    test: &str,
    source: &str,
    verify: impl for<'g> FnMut(&InstalledRequest, &'g loader::Module, &TypedReport<'g>),
) {
    probe_report_with_modules(test, source, &[], verify);
}

fn typed_each<T: Copy>(
    test: &str,
    cases: &[(T, &str)],
    mut verify: impl for<'g> FnMut(T, &TypedReport<'g>),
) {
    installed(test, |request| {
        for &(tag, source) in cases {
            fs::write(&request.entry, format!("{IMPORTS}\n{source}")).unwrap();
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                let graph = loader::load_installed(request).unwrap();
                verify(
                    tag,
                    &analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes"),
                );
            }
        }
    });
}

struct ResultUseOutcome {
    completion: compiler::analysis::typed::TypedCompletion,
    discards: Vec<(String, compiler::analysis::typed::ResultDiscardKind)>,
    pending: Vec<(compiler::analysis::typed::ResultUseBlocker, String)>,
}

fn result_use_outcome(typed: &TypedReport<'_>) -> ResultUseOutcome {
    let text =
        |site: &compiler::analysis::scalars::Site<'_>| site.span.bytes().escape_ascii().to_string();
    let uses = typed.result_use().unwrap();
    ResultUseOutcome {
        completion: typed.completion(),
        discards: uses
            .discards()
            .iter()
            .filter(|d| d.origin.module.origin == Origin::Application)
            .map(|d| (text(&d.origin), d.kind))
            .collect(),
        pending: uses
            .pending()
            .iter()
            .filter(|p| p.site.module.origin == Origin::Application)
            .map(|p| (p.blocker, text(&p.site)))
            .collect(),
    }
}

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

fn probe_report_with_modules(
    test: &str,
    source: &str,
    modules: &[(&str, &str)],
    mut verify: impl for<'g> FnMut(&InstalledRequest, &'g loader::Module, &TypedReport<'g>),
) {
    installed(test, |request| {
        fs::write(&request.entry, format!("{IMPORTS}\n{source}")).unwrap();
        for (file, source) in modules {
            fs::write(request.entry.with_file_name(file), source).unwrap();
        }
        for test_mode in [false, true] {
            let request = InstalledRequest {
                test_mode,
                ..request.clone()
            };
            let graph = loader::load_installed(request.clone()).unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();

            verify(&request, module, &typed);
        }
    });
}

fn assert_pre_equality_graph_cap(
    receipt: &TypedReceipt<'_, '_>,
    (work, entries, depth): (usize, usize, usize),
) {
    let old = AnalysisLimits {
        max_work: work,
        max_entries: entries,
        max_depth: depth,
    };
    let report = compiler::analysis::ownership::analyze_ownership(receipt, old);
    crate::limit::assert_graph_limit(&report);
}

fn assert_old_graph_cap(
    receipt: &TypedReceipt<'_, '_>,
    (work, entries, depth): (usize, usize, usize),
) {
    let old = AnalysisLimits {
        max_work: work,
        max_entries: entries,
        max_depth: depth,
    };
    let report = compiler::analysis::ownership::analyze_ownership(receipt, old);
    crate::limit::assert_graph_limit(&report);
}

fn assert_old_targeted_cap(
    receipt: &TypedReceipt<'_, '_>,
    module: &loader::Module,
    owner: compiler::analysis::scalars::BodyOwner<'_>,
    (work, entries, depth): (usize, usize, usize),
) {
    let old = AnalysisLimits {
        max_work: work,
        max_entries: entries,
        max_depth: depth,
    };
    let report = compiler::analysis::ownership::lower_root(receipt, module, owner, old).unwrap();
    crate::limit::assert_body_limit(&report);
}

fn assert_whole_cleanup(
    receipt: &TypedReceipt<'_, '_>,
    module: &loader::Module,
    name: &str,
    (work, entries, depth): (usize, usize, usize),
    cleanup: &[(&str, &[u8])],
) {
    let id = &module
        .declarations
        .iter()
        .find(|d| d.name.as_deref() == Some(name))
        .unwrap()
        .id;
    let exact = AnalysisLimits {
        max_work: work,
        max_entries: entries,
        max_depth: depth,
    };
    let report = lower_body(receipt, module, id, exact)
        .unwrap()
        .expect_finished("the body lowering finishes");
    assert_eq!(
        report.completion(),
        Completion::Checked,
        "{name}: {report:?}"
    );
    let s = report.statistics();
    assert_eq!(
        (s.work, s.entries, s.max_depth),
        (work, entries, depth),
        "{name}"
    );
    let mir = report.mir().unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let actual: Vec<(&str, String)> = linear(mir, mir.entry)
        .into_iter()
        .flat_map(|operation| match operation {
            Operation::Drop(place) => vec![("drop", text(place.root.span.bytes()))],
            Operation::Cleanup(order) => order
                .iter()
                .map(|obligation| match obligation {
                    Obligation::Drop(place) => ("drop", text(place.root.span.bytes())),
                    Obligation::EndStorage(place) => ("end", text(place.root.span.bytes())),
                    other => panic!("{name}: unexpected cleanup {other:?}"),
                })
                .collect(),
            _ => vec![],
        })
        .collect();
    let cleanup: Vec<(&str, String)> = cleanup
        .iter()
        .map(|(kind, place)| (*kind, text(place)))
        .collect();
    assert_eq!(actual, cleanup, "{name}");
    for short in [
        AnalysisLimits {
            max_work: work - 1,
            ..exact
        },
        AnalysisLimits {
            max_entries: entries - 1,
            ..exact
        },
        AnalysisLimits {
            max_depth: depth - 1,
            ..exact
        },
    ] {
        let limited = lower_body(receipt, module, id, short).unwrap();
        crate::limit::assert_body_limit(&limited);
    }
}

fn linear<'a, 'g>(mir: &'a Mir<'g>, mut pc: usize) -> Vec<&'a Operation<'g>> {
    let mut ops = Vec::new();
    for _ in 0..mir.blocks.len() {
        let block = &mir.blocks[pc];
        ops.push(&block.operation);
        match block.terminator {
            Terminator::Goto(next) => pc = next,
            Terminator::Return => return ops,
            other => panic!("expected linear path, got {other:?}"),
        }
    }
    panic!("path did not reach a return");
}

fn render_path(mir: &Mir<'_>, pc: usize) -> Vec<String> {
    use compiler::analysis::ownership::Place;
    let place = |place: &Place<'_>| {
        let root = String::from_utf8_lossy(place.root.span.bytes()).into_owned();
        match (place.projection, place.field()) {
            (None, _) => root,
            (Some(_), Some(field)) => format!("{root}.{}", field.name.as_deref().unwrap()),
            (Some(projection), None) => panic!("unexpected projection {projection:?}"),
        }
    };
    linear(mir, pc)
        .into_iter()
        .map(|operation| match operation {
            Operation::None => "none".to_string(),
            Operation::Initialize(value) => format!("init {}", place(value)),
            Operation::Export(value) => format!("export {}", place(value)),
            Operation::Move {
                from,
                into: Some(into),
            } => format!("move {} -> {}", place(from), place(into)),
            Operation::Install { target, incoming } => {
                format!("install {} <- {}", place(target), place(incoming))
            }
            Operation::Cleanup(actions) => {
                let actions: Vec<_> = actions
                    .iter()
                    .map(|action| match action {
                        Obligation::EndStorage(value) => format!("end {}", place(value)),
                        Obligation::Drop(value) => format!("drop {}", place(value)),
                        Obligation::ReleaseGuard { operand, .. } => {
                            format!("release {}", place(operand))
                        }
                        other => panic!("unexpected cleanup {other:?}"),
                    })
                    .collect();
                format!("cleanup [{}]", actions.join("; "))
            }
            other => panic!("unexpected operation {}", &format!("{other:?}")[..40]),
        })
        .collect()
}

fn outline(mir: &Mir<'_>) -> Vec<String> {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let kind = |value: &dyn std::fmt::Debug| {
        format!("{value:?}")
            .chars()
            .take_while(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    straight_blocks(mir, mir.entry)
        .into_iter()
        .map(|block| {
            let operation = match &block.operation {
                Operation::Cleanup(actions) => {
                    let actions: Vec<_> = actions
                        .iter()
                        .map(|action| match action {
                            Obligation::EndStorage(place) => {
                                format!("end {}", text(place.root.span.bytes()))
                            }
                            Obligation::Drop(place) => {
                                format!("drop {}", text(place.root.span.bytes()))
                            }
                            other => kind(other),
                        })
                        .collect();
                    format!("cleanup [{}]", actions.join("; "))
                }
                other => kind(other),
            };
            format!("{operation} @ {}", text(block.site.span.bytes()))
        })
        .collect()
}

fn straight_blocks<'a, 'g>(
    mir: &'a Mir<'g>,
    mut pc: usize,
) -> Vec<&'a compiler::analysis::ownership::Block<'g>> {
    let mut path = Vec::new();
    for _ in 0..mir.blocks.len() {
        let block = &mir.blocks[pc];
        path.push(block);
        match block.terminator {
            Terminator::Goto(next) => pc = next,
            _ => return path,
        }
    }
    panic!("expected a finite path to a branch or return");
}

fn branch_targets(mir: &Mir<'_>) -> (usize, usize) {
    let mut block = mir.entry;
    for _ in 0..mir.blocks.len() {
        match mir.blocks[block].terminator {
            Terminator::Goto(next) => block = next,
            Terminator::Branch { yes, no } | Terminator::BranchOn { yes, no, .. } => {
                return (yes, no);
            }
            other => panic!("expected a branch, found {other:?}"),
        }
    }
    panic!("expected a reachable branch");
}

fn path_drops<'g>(mir: &Mir<'g>, mut block: usize) -> Vec<Obligation<'g>> {
    let mut drops = Vec::new();
    for _ in 0..mir.blocks.len() {
        let step = &mir.blocks[block];
        match &step.operation {
            Operation::Drop(local) => drops.push(Obligation::Drop(*local)),
            Operation::DropCapture { closure, field } => drops.push(Obligation::DropCapture {
                closure: *closure,
                field: *field,
            }),
            Operation::Cleanup(obligations) => {
                drops.extend(obligations.iter().copied().filter(|op| {
                    !matches!(
                        op,
                        Obligation::EndStorage(_) | Obligation::DeferDisposerFields { .. }
                    )
                }))
            }
            _ => {}
        }
        match step.terminator {
            Terminator::Goto(next) => block = next,
            Terminator::Return => return drops,
            other => panic!("unexpected {other:?}"),
        }
    }
    panic!("cleanup path did not reach its return");
}

fn installed(test: &str, check: impl FnOnce(InstalledRequest)) {
    let target = env!("RILL_ANALYSIS_TARGET");
    if let Some(root) = std::env::var_os("RILL_M5_PROBE_ROOT") {
        check(InstalledRequest {
            entry: PathBuf::from(root).join("app/main.rill"),
            target: target.into(),
            options: Default::default(),
            test_mode: false,
            limits: Default::default(),
        });
        return;
    }
    let root = std::env::temp_dir().join(format!("rill-m5-{test}-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let _cleanup = Cleanup(&root);
    let runtime = root.join("lib/rill/runtime").join(target);
    let stdlib = root.join("lib/rill/std");
    for path in [&root.join("bin"), &root.join("app"), &stdlib, &runtime] {
        fs::create_dir_all(path).unwrap();
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for name in include_str!("../../../tests/installed/typed/stdlib-sources.txt")
        .lines()
        .chain(include_str!("../../../tests/installed/typed/routine-sources.txt").lines())
    {
        fs::create_dir_all(stdlib.join(name).parent().unwrap()).unwrap();
        fs::copy(repo.join("stdlib").join(name), stdlib.join(name)).unwrap();
    }
    fs::copy(
        env!("RILL_OWNERSHIP_ARCHIVE"),
        runtime.join("librill_ownership.rlib"),
    )
    .unwrap();
    fs::copy(
        repo.join("runtime/error/src/lib.rs"),
        runtime.join("error.rs"),
    )
    .unwrap();
    let output = support::run_copied_probe(
        Command::new(root.join("bin/m5-probe"))
            .args(["--exact", test, "--include-ignored", "--nocapture"])
            .env("RILL_M5_PROBE_ROOT", &root)
            .current_dir(root.join("app")),
    )
    .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[should_panic(expected = "ran no test")]
fn installed_fails_when_the_child_runs_no_test() {
    installed("installed_child_name_that_matches_no_test", |_| {});
}

struct Cleanup<'a>(&'a Path);
impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0);
    }
}
