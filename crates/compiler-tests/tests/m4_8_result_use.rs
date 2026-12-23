use compiler::analysis::{
    AnalysisLimits, Statistics,
    typed::{TypedCompletion, analyze_typed},
};
use compiler::loader::{self, Graph, InstalledRequest, Limits, Origin};
use std::fs;

#[path = "support/installed.rs"]
mod installed;
#[path = "support/limit.rs"]
mod limit;
mod support;

#[test]
fn destructuring_commits_only_written_components() {
    installed(
        "destructuring_commits_only_written_components",
        "
        import std::result::Result;
        type Pair = { left: Result<bool>; right: Result<bool>; };
        function make(flag: bool): Result<bool> { return Result.Ok(flag); }
        function tuple(): void {
            let [_, owed]: [Result<bool>, Result<bool>] = [make(true), make(false)];
        }
        function record(): void {
            let Pair { left: _ } = Pair { left: make(true), right: make(false) };
        }
        ",
        &[("make(false)", None), ("make(false)", Some("owed"))],
    );
}

#[test]
fn match_observes_only_tested_discriminants_and_commits_on_guard_true() {
    installed(
        "match_observes_only_tested_discriminants_and_commits_on_guard_true",
        "
        import std::result::Result;
        function make(flag: bool): Result<bool> { return Result.Ok(flag); }
        function sibling(): void {
            let pair: [Result<bool>, Result<bool>] = [make(true), make(false)];
            match (pair) { [Result.Ok(_), kept] => {}, [Result.Err(_), kept] => {} };
        }
        function guardFalse(): void {
            let wrapped: Result<Result<bool>> = Result.Ok(make(true));
            match (wrapped) { Result.Ok(_) if false => {}, Result.Ok(owed) => {}, Result.Err(_) => {} };
        }
        function guardTrue(): void {
            let wrapped: Result<Result<bool>> = Result.Ok(make(false));
            match (wrapped) { Result.Ok(_) if true => {}, Result.Ok(fallback) => {}, Result.Err(_) => {} };
        }
        function forwarded(input: Result<Result<bool>>): Result<bool> {
            return match (input) { Result.Ok(payload) => payload, Result.Err(_) => Result.Ok(false) };
        }
        ",
        &[("make(false)", Some("kept")), ("make(false)", Some("kept")), ("make(true)", Some("owed"))],
    );
}

#[test]
fn guards_and_propagation_keep_payload_and_early_exit_edges_separate() {
    installed_with(
        "guards_and_propagation_keep_payload_and_early_exit_edges_separate",
        "
        import std::result::Result;
        import std::option::Option;
        function branch(input: Result<Result<bool>>, other: Result<bool>): void {
            guard let owed = input else { return; }
            let _ = other;
        }
        function direct(ignored: Result<Result<bool>>): void {
            guard ignored else { return; }
        }
        function boolean(owed: Result<bool>, ready: bool): void {
            guard ready else { return; }
            let _ = owed;
        }
        function option(input: Option<Result<bool>>): void {
            guard let owed = input else { return; }
        }
        function forward(input: Result<Result<bool>>): Result<bool> {
            return input?;
        }
        ",
        &[
            ("ignored: Result<Result<bool>>", None),
            ("input: Option<Result<bool>>", Some("owed")),
            ("input: Result<Result<bool>>", Some("owed")),
            ("other: Result<bool>", Some("other")),
            ("owed: Result<bool>", Some("owed")),
        ],
        |report| {
            use compiler::analysis::typed::ResultComponent;
            let role = report.result_role().unwrap();
            let uses = report.result_use().unwrap();
            let ignored = uses
                .discards()
                .iter()
                .find(|w| w.origin.span.bytes().starts_with(b"ignored:"))
                .unwrap();
            assert_eq!(
                ignored.component.as_ref(),
                &[ResultComponent::VariantPayload {
                    variant: &role.ok.id,
                    index: 0
                }]
            );
            assert_eq!(
                ignored.discard.span.bytes(),
                b"guard ignored else { return; }"
            );
            assert!(
                uses.discards()
                    .iter()
                    .any(|w| w.discard.span.bytes() == b"return;"
                        && w.origin.span.bytes().starts_with(b"other:"))
            );
        },
    );
}

#[test]
fn storage_projection_and_call_boundaries_preserve_independent_obligations() {
    installed(
        "storage_projection_and_call_boundaries_preserve_independent_obligations",
        "
        import std::result::{Result, isOk, ok};
        type Pair = { left: Result<bool>; right: Result<bool>; };
        function make(flag: bool): Result<bool> { return Result.Ok(flag); }
        function consume(input: Result<bool>): void { let _ = input; }
        function forwarded(value: Result<bool>): void { consume(value); }
        function retain(read: Result<bool>): void { let _ = ok(&read); }
        function aliases(handled: Result<bool>, owed: Result<bool>): void {
            let first = &handled;
            let second = first;
            isOk(second);
        }
        function projection(): Result<bool> {
            return (Pair { left: make(true), right: make(false) }).left;
        }
        function rebuild(original: Pair): Pair {
            return Pair { ...original, left: make(true) };
        }
        ",
        &[
            ("make(false)", None),
            ("original: Pair", Some("original")),
            ("owed: Result<bool>", Some("owed")),
            ("read: Result<bool>", Some("read")),
        ],
    );
}

#[test]
fn lexical_dead_source_and_conditional_paths_do_not_merge() {
    installed(
        "lexical_dead_source_and_conditional_paths_do_not_merge",
        "
        import std::result::{Result, isOk};
        function afterReturn(x: Result<bool>): Result<bool> {
            return x;
            x;
        }
        function deadBranch(y: Result<bool>): void {
            if (false) { y; }
            let _ = y;
        }
        function shortCircuit(flag: bool, owed: Result<bool>): void {
            flag && isOk(&owed);
        }
        function correlated(flag: bool, accounted: Result<bool>): void {
            if (flag) { let _ = accounted; }
            if (!flag) { let _ = accounted; }
        }
        function known(accounted: Result<bool>): void {
            let definite: Result<bool> = Result.Ok(true);
            if (isOk(&definite)) { let _ = accounted; }
        }
        ",
        &[
            ("owed: Result<bool>", Some("owed")),
            ("x: Result<bool>", None),
            ("y: Result<bool>", None),
        ],
    );
}

#[test]
fn argument_staging_and_unresolved_aliases_preserve_only_provable_witnesses() {
    installed(
        "argument_staging_and_unresolved_aliases_preserve_only_provable_witnesses",
        "
        import std::result::Result;
        function make(flag: bool): Result<bool> { return Result.Ok(flag); }
        function take(first: Result<bool>, flag: bool): void { let _ = first; }
        function early(input: Result<bool>): Result<bool> {
            take(make(true), input?);
            return Result.Ok(false);
        }
        function edit(place: &mut Result<bool>): void { *place = Result.Ok(true); }
        function caller(affected: Result<bool>, untouched: Result<bool>): void {
            let mut slot = affected;
            edit(&mut slot);
        }
        ",
        &[
            ("make(true)", None),
            ("untouched: Result<bool>", Some("untouched")),
        ],
    );
}

#[test]
fn loop_iterations_keep_coexisting_occurrences_at_the_same_origin() {
    installed(
        "loop_iterations_keep_coexisting_occurrences_at_the_same_origin",
        "
        import std::result::Result;
        function make(flag: bool): Result<bool> { return Result.Ok(flag); }
        function again(flag: bool): bool { return flag; }
        function looped(flag: bool): void {
            let mut previous = make(false);
            let mut retained = make(false);
            while (again(flag)) {
                let _ = retained;
                retained = previous;
                previous = make(true);
                continue;
            }
        }
        ",
        &[
            ("make(false)", Some("previous")),
            ("make(false)", Some("retained")),
            ("make(false)", Some("retained")),
            ("make(true)", Some("previous")),
            ("make(true)", Some("retained")),
        ],
    );
}

#[test]
fn opaque_storage_does_not_erase_an_independent_witness() {
    installed(
        "opaque_storage_does_not_erase_an_independent_witness",
        "
        import std::collection::List;
        import std::result::{Result, isOk};
        function opaque(owed: Result<bool>, items: List<Result<bool>>, index: u64): void {
            let _ = &items[index];
        }
        function identity(value: &Result<bool>): &Result<bool> { return value; }
        function alias(first: Result<bool>, second: Result<bool>): void {
            isOk(identity(&first));
        }
        ",
        &[
            ("owed: Result<bool>", Some("owed")),
            ("second: Result<bool>", Some("second")),
        ],
    );
}

#[test]
fn a_computed_dereference_checks_the_discard_of_its_operand_temporary() {
    installed(
        "a_computed_dereference_checks_the_discard_of_its_operand_temporary",
        "
        import std::result::Result;
        function pick(ignored: &Result<bool>.Ok, answer: &bool): &bool { return answer; }
        function check(answer: &bool): bool { return *pick(&Result.Ok(true), answer); }
        ",
        &[("Result.Ok(true)", None)],
    );
}

#[test]
fn a_statement_discards_its_borrowed_temporary_before_later_divergence() {
    installed_with(
        "a_statement_discards_its_borrowed_temporary_before_later_divergence",
        "
        import std::result::{Result, isOk};
        function missedDiscard(): never { *(&Result.Ok(true)); while (true) {} }
        function observed(): never { let _ = isOk(&Result.Ok(false)); while (true) {} }
        ",
        &[("Result.Ok(true)", None)],
        |report| {
            let witness = report
                .result_use()
                .unwrap()
                .discards()
                .iter()
                .find(|w| w.origin.module.origin == Origin::Application)
                .unwrap();
            assert_eq!(witness.discard.span.bytes(), b"*(&Result.Ok(true));");
        },
    );
}

#[test]
fn refined_projection_can_forward_a_payload_without_acknowledging_other_paths() {
    installed_with(
        "refined_projection_can_forward_a_payload_without_acknowledging_other_paths",
        "
        import std::result::Result;
        enum Packet { Payload { value: Result<bool> }, Empty }
        function forward(input: Packet): Result<bool> {
            return match (input) { Packet.Payload {} => input.value, Packet.Empty => Result.Ok(false) };
        }
        ",
        &[],
        |report| {
            assert!(!report.result_use().unwrap().pending().iter().any(|p| p.site.module.origin == Origin::Application));
        },
    );
}

#[test]
fn implementation_parameters_use_the_captured_header_and_canonical_role() {
    installed(
        "implementation_parameters_use_the_captured_header_and_canonical_role",
        "
        import std::result::Result as Outcome;
        enum Result { Ok(bool), Err(bool) }
        function dropInput<T>(value: T): void;
        implement dropInput(value: Outcome<bool>): void {}
        function namesake(unrelated: Result): void {}
        ",
        &[("value: Outcome<bool>", Some("value"))],
    );
}

#[test]
fn typed_arrow_entries_check_parameters_without_assuming_a_capture_layout() {
    installed(
        "typed_arrow_entries_check_parameters_without_assuming_a_capture_layout",
        "
        import std::result::{Result, isOk};
        function callbacks(borrowed: Result<bool>, untouched: Result<bool>): void {
            let handler = (argument: Result<bool>) => {};
            handler(Result.Ok(true));
            let observer = () => isOk(&borrowed);
            observer();
        }
        ",
        &[
            ("argument: Result<bool>", Some("argument")),
            ("untouched: Result<bool>", Some("untouched")),
        ],
    );
}

#[test]
fn list_literal_stores_each_result_and_borrowing_does_not_acknowledge_it() {
    installed(
        "list_literal_stores_each_result_and_borrowing_does_not_acknowledge_it",
        "
        import std::collection::List;
        import std::result::Result;
        function make(flag: bool): Result<bool> { return Result.Ok(flag); }
        function remember(index: u64): void {
            let items: List<Result<bool>> = [make(true), make(false)];
            let _ = &items[index];
        }
        function acknowledge(): void {
            let items: List<Result<bool>> = [make(true)];
            let _ = items;
        }
        ",
        &[
            ("make(false)", Some("items")),
            ("make(true)", Some("items")),
        ],
    );
}

#[test]
fn collection_representations_distinguish_retained_outcomes_from_borrowed_storage() {
    installed_with(
        "collection_representations_distinguish_retained_outcomes_from_borrowed_storage",
        "
        import std::collection::List;
        import std::iter::{OwnedListIter, ListIter, ListIterMut};
        import std::result::Result;
        function check(
            scalars: List<i32>,
            remaining: OwnedListIter<Result<bool>>,
            shared: ListIter<Result<bool>>,
            exclusive: ListIterMut<Result<bool>>,
        ): void {}
        ",
        &[],
        |report| {
            use compiler::analysis::typed::ResultUseBlocker;
            let pending: Vec<_> = report
                .result_use()
                .unwrap()
                .pending()
                .iter()
                .filter(|p| {
                    p.site.module.origin == Origin::Application
                        && p.blocker == ResultUseBlocker::Containment
                })
                .map(|p| p.site.span.bytes())
                .collect();
            assert_eq!(pending, [b"remaining: OwnedListIter<Result<bool>>"]);
            assert!(
                !report
                    .result_use()
                    .unwrap()
                    .pending()
                    .iter()
                    .any(|p| p.site.module.path == "iter.rill"
                        && p.site.span.bytes() == b"intoOwned(source)")
            );
        },
    );
}

#[test]
fn scalar_list_iteration_keeps_the_empty_exit() {
    installed_with(
        "scalar_list_iteration_keeps_the_empty_exit",
        "
        import std::collection::List;
        import std::result::Result;
        function visit(owed: Result<bool>, source: List<i32>): void {
            for (let item of source) {
                if (item == 0i32) { let _ = owed; break; }
            }
        }
        ",
        &[("owed: Result<bool>", Some("owed"))],
        |report| {
            assert!(
                !report.result_use().unwrap().pending().iter().any(|p| p
                    .site
                    .span
                    .bytes()
                    .starts_with(b"for (let item of source)"))
            )
        },
    );
}

#[test]
fn conditional_iteration_does_not_prove_a_yield_or_a_retained_discard() {
    installed_with(
        "conditional_iteration_does_not_prove_a_yield_or_a_retained_discard",
        "
        import std::collection::List;
        import std::result::Result;
        function make(flag: bool): Result<bool> { return Result.Ok(flag); }
        function unresolved(source: List<Result<bool>>, unsettled: Result<bool>): void {
            for (let item of source) { make(false); break; }
        }
        ",
        &[("make(false)", None)],
        |report| {
            use compiler::analysis::typed::{ResultUseBlocker, TypedCompletion};
            assert_eq!(report.completion(), TypedCompletion::Incomplete);
            assert!(report.result_use().unwrap().pending().iter().any(|p| {
                p.site.span.bytes().starts_with(b"for (let item of source)")
                    && matches!(
                        p.blocker,
                        ResultUseBlocker::Storage | ResultUseBlocker::Control
                    )
            }));
        },
    );
}

#[test]
fn unclassified_generic_storage_can_be_forwarded_or_acknowledged_parametrically() {
    installed_with(
        "unclassified_generic_storage_can_be_forwarded_or_acknowledged_parametrically",
        "
        import std::result::Result;
        function forward<T>(returned: T): T { return returned; }
        function acknowledge<T>(explicit: T): void { let _ = explicit; }
        function implicit<T>(unknown: T): void {}
        ",
        &[],
        |report| {
            use compiler::analysis::typed::ResultUseBlocker;
            let unknown: Vec<_> = report
                .result_use()
                .unwrap()
                .pending()
                .iter()
                .filter(|p| {
                    p.site.module.origin == Origin::Application
                        && p.blocker == ResultUseBlocker::Containment
                })
                .map(|p| p.site.span.bytes())
                .collect();
            assert!(unknown.is_empty(), "{unknown:?}");
        },
    );
}

fn pending_in_application(report: &compiler::analysis::typed::TypedReport<'_>) -> Vec<String> {
    report
        .result_use()
        .unwrap()
        .pending()
        .iter()
        .filter(|p| p.site.module.origin == Origin::Application)
        .map(|p| format!("{:?} {}", p.blocker, p.site.span.bytes().escape_ascii()))
        .collect()
}

#[test]
fn a_generic_drop_is_discharged_by_each_call_from_its_substitution() {
    installed_with(
        "a_generic_drop_is_discharged_by_each_call_from_its_substitution",
        "
        import std::result::Result;
        function drop<T>(value: T): void {}
        function viaI32(): void { drop(1i32); }
        function viaString(): void { drop(\"a\"); }
        function viaView(text: &string): void { drop(text); }
        ",
        &[],
        |report| assert_eq!(pending_in_application(report), Vec::<String>::new()),
    );
}

fn instances(report: &compiler::analysis::typed::TypedReport<'_>) -> Vec<String> {
    use compiler::analysis::TypeTerm;
    fn render(ty: &TypeTerm<'_>) -> String {
        match ty {
            TypeTerm::Primitive(primitive) => primitive.name().to_owned(),
            TypeTerm::Nominal {
                declaration,
                arguments,
            } => {
                let arguments: Vec<_> = arguments.iter().map(|ty| render(ty)).collect();
                format!("{}<{}>", declaration.module.path, arguments.join(", "))
            }
            _ => "other".to_owned(),
        }
    }
    report
        .result_use()
        .unwrap()
        .discards()
        .iter()
        .map(|discard| {
            let instance = discard.instance.as_ref().expect("an instance");
            let substitution: Vec<_> = instance
                .substitution
                .iter()
                .map(|entry| render(&entry.argument))
                .collect();
            format!(
                "{} exit {} via {} with {}",
                discard.origin.span.bytes().escape_ascii(),
                discard.discard.span.bytes().escape_ascii(),
                instance.call.span.bytes().escape_ascii(),
                substitution.join(", ")
            )
        })
        .collect()
}

#[test]
fn a_generic_drop_of_a_result_reports_the_discard_at_the_generic_body_exit() {
    installed_with(
        "a_generic_drop_of_a_result_reports_the_discard_at_the_generic_body_exit",
        "
        import std::result::Result;
        function drop<T>(value: T): void {}
        function viaResult(owed: Result<bool, bool>): void { drop(owed); }
        ",
        &[("value: T", Some("value"))],
        |report| {
            assert_eq!(
                instances(report),
                ["value: T exit {} via drop(owed) with result.rill<bool, bool>"]
            );
            assert_eq!(
                report.completion(),
                compiler::analysis::typed::TypedCompletion::SourceRejected
            );
            assert!(report.result_use().unwrap().pending().is_empty());
            assert!(
                report
                    .bodies()
                    .findings()
                    .iter()
                    .all(|finding| finding.site.module.origin != Origin::Application)
            );
        },
    );
}

#[test]
fn every_call_that_makes_a_generic_body_discard_a_result_has_its_own_finding() {
    installed_with(
        "every_call_that_makes_a_generic_body_discard_a_result_has_its_own_finding",
        "
        import std::result::Result;
        function drop<T>(value: T): void {}
        function first(owed: Result<i32, i32>): void { drop(owed); }
        function second(owed: Result<bool, bool>): void { drop(owed); }
        function clean(text: string): void { drop(text); }
        ",
        &[("value: T", Some("value")), ("value: T", Some("value"))],
        |report| {
            assert_eq!(
                instances(report),
                [
                    "value: T exit {} via drop(owed) with result.rill<i32, i32>",
                    "value: T exit {} via drop(owed) with result.rill<bool, bool>",
                ]
            );
        },
    );
}

#[test]
fn a_recursive_generic_body_forwards_its_parameter_and_discards_nothing() {
    installed_with(
        "a_recursive_generic_body_forwards_its_parameter_and_discards_nothing",
        "
        import std::result::Result;
        function forever<T>(value: T): void { forever(value); }
        function viaText(): void { forever(\"a\"); }
        function viaResult(owed: Result<bool, bool>): void { forever(owed); }
        ",
        &[],
        |report| {
            assert_eq!(pending_in_application(report), Vec::<String>::new());
            assert!(report.result_use().unwrap().discards().is_empty());
        },
    );
}

#[test]
fn a_predicate_passes_through_a_second_generic_function() {
    installed_with(
        "a_predicate_passes_through_a_second_generic_function",
        "
        import std::result::Result;
        function drop<T>(value: T): void {}
        function relay<T>(value: T): void { drop(value); }
        function viaString(): void { relay(\"a\"); }
        ",
        &[],
        |report| assert_eq!(pending_in_application(report), Vec::<String>::new()),
    );
}

#[test]
fn a_predicate_that_no_call_can_discharge_leaves_the_call_incomplete() {
    installed_with(
        "a_predicate_that_no_call_can_discharge_leaves_the_call_incomplete",
        "
        import std::result::Result;
        function drop<T>(value: T): void {}
        function viaArrow(value: () => void): void { drop(value); }
        ",
        &[],
        |report| {
            assert_eq!(
                report.completion(),
                compiler::analysis::typed::TypedCompletion::Incomplete
            );
            assert_eq!(
                pending_in_application(report),
                ["Containment value: T", "CallBoundary drop(value)"]
            );
        },
    );
}

#[test]
fn disposing_list_storage_does_not_observe_result_elements() {
    installed_with(
        "disposing_list_storage_does_not_observe_result_elements",
        "
        import std::core::{dispose as release};
        import std::collection::List;
        import std::iter::iterate;
        import std::result::Result;
        function make(): Result<bool> { return Result.Ok(true); }
        function disposeList(): void {
            let values = [make()];
            release(iterate(&values));
            release(values);
        }
        ",
        &[("make()", None)],
        |report| {
            let discard = report
                .result_use()
                .unwrap()
                .discards()
                .iter()
                .find(|w| w.origin.module.origin == Origin::Application)
                .unwrap();
            assert_eq!(discard.discard.span.bytes(), b"release(values)");
            use compiler::analysis::typed::ResultUseBlocker;
            let pending = report.result_use().unwrap().pending();
            for path in ["collection.rill", "iter.rill"] {
                assert!(!pending.iter().any(|p| {
                    p.site.module.path == path
                        && matches!(
                            p.blocker,
                            ResultUseBlocker::Containment | ResultUseBlocker::CallBoundary
                        )
                }));
            }
        },
    );
}

#[test]
fn resource_limit_publishes_no_result_discard() {
    installed_graphs(
        "resource_limit_publishes_no_result_discard",
        "
        import std::result::Result;
        type Pair = { left: Result<bool>; right: Result<bool>; };
        function make(flag: bool): Result<bool> { return Result.Ok(flag); }
        function tuple(): void {
            let [_, owed]: [Result<bool>, Result<bool>] = [make(true), make(false)];
        }
        function record(): void {
            let Pair { left: _ } = Pair { left: make(true), right: make(false) };
        }
        ",
        |graph| {
            let full = analyze_typed(graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let discards = |report: &compiler::analysis::typed::TypedReport<'_>| {
                report.result_use().map_or(0, |uses| uses.discards().len())
            };
            let published = discards(&full);
            assert!(published > 0);
            let stats = full.statistics();
            let exact = AnalysisLimits {
                max_work: stats.work,
                max_entries: stats.entries,
                max_depth: stats.max_depth,
            };
            let at = analyze_typed(graph, exact).expect_finished("the typed run finishes");
            assert_eq!(
                (at.completion(), at.statistics()),
                (full.completion(), stats)
            );
            assert_eq!(discards(&at), published);
            for short in [
                AnalysisLimits {
                    max_work: exact.max_work - 1,
                    ..exact
                },
                AnalysisLimits {
                    max_entries: exact.max_entries - 1,
                    ..exact
                },
                AnalysisLimits {
                    max_depth: exact.max_depth - 1,
                    ..exact
                },
            ] {
                limit::assert_typed_limit(&analyze_typed(graph, short));
            }
            for step in 0..64 {
                let limited = analyze_typed(
                    graph,
                    AnalysisLimits {
                        max_work: stats.work * step / 64,
                        ..exact
                    },
                );
                limit::assert_typed_limit(&limited);
            }
            for work in stats.work - 64..stats.work {
                limit::assert_typed_limit(&analyze_typed(
                    graph,
                    AnalysisLimits {
                        max_work: work,
                        ..exact
                    },
                ));
            }
        },
    );
}

fn settled(report: &compiler::analysis::typed::TypedReport<'_>) {
    let pending: Vec<_> = report
        .result_use()
        .unwrap()
        .pending()
        .iter()
        .filter(|p| p.site.module.origin == Origin::Application)
        .map(|p| (p.blocker, p.site.span.bytes().escape_ascii().to_string()))
        .collect();
    assert!(pending.is_empty(), "{pending:?}");
}

#[test]
fn a_guard_over_a_result_without_an_error_binding_leaves_nothing_pending() {
    installed_with(
        "a_guard_over_a_result_without_an_error_binding_leaves_nothing_pending",
        "
        import std::result::Result;
        function scalar(flag: bool): Result<bool, i32> { return Result.Ok(flag); }
        function text(flag: bool): Result<string, string> { return Result.Ok(\"a\"); }
        function fromScalar(): void {
            guard let value = scalar(true) else { return; }
        }
        function fromText(): void {
            guard let value = text(true) else { return; }
        }
        function fromParameter(input: Result<bool, i32>): void {
            guard let value = input else { return; }
        }
        function grouped(): void {
            guard let value = ((scalar(true))) else { return; }
        }
        ",
        &[],
        settled,
    );
}

#[test]
fn a_never_field_holds_no_result_and_hides_no_sibling_result() {
    installed_with(
        "a_never_field_holds_no_result_and_hides_no_sibling_result",
        "
        import std::result::Result;
        type Sealed = { private storage: never };
        type Beside = { private storage: never; owed: Result<bool, i32> };
        type Nested = { private sealed: Sealed; owed: Result<bool, i32> };
        function direct(input: Beside): void {}
        function nested(input: Nested): void {}
        ",
        &[
            ("input: Beside", Some("input")),
            ("input: Nested", Some("input")),
        ],
        settled,
    );
}

#[test]
fn a_user_record_of_never_fields_keeps_its_alternatives_and_owes_nothing() {
    installed_with(
        "a_user_record_of_never_fields_keeps_its_alternatives_and_owes_nothing",
        "
        import std::result::Result;
        import std::option::Option;
        type Sealed = { private storage: never };
        type Holder = { private inner: Option<Sealed> };
        function make(flag: bool): Result<bool, i32> { return Result.Ok(flag); }
        function failing(flag: bool): Result<bool, Holder> { return Result.Ok(flag); }
        function viaOption(input: Option<Sealed>): void {
            guard let held = input else { return; }
            let owed = make(true);
        }
        function viaHolder(): void {
            guard let value = failing(true) else { return; }
            let owed = make(true);
        }
        ",
        &[("make(true)", Some("owed")), ("make(true)", Some("owed"))],
        settled,
    );
}

#[test]
fn a_record_whose_field_is_not_never_still_owes_its_contained_result() {
    installed(
        "a_record_whose_field_is_not_never_still_owes_its_contained_result",
        "
        import std::result::Result;
        type Owing = { private owed: Result<bool, i32> };
        function failing(flag: bool): Result<bool, Owing> { return Result.Ok(flag); }
        function viaOwing(): void {
            guard let value = failing(true) else { return; }
        }
        ",
        &[("failing(true)", None)],
    );
}

fn installed(test: &str, source: &str, expected: &[(&str, Option<&str>)]) {
    installed_with(test, source, expected, |_| {});
}

fn installed_with(
    test: &str,
    source: &str,
    expected: &[(&str, Option<&str>)],
    verify: impl Fn(&compiler::analysis::typed::TypedReport<'_>),
) {
    installed_graphs(test, source, |graph| {
        let report = analyze_typed(graph, AnalysisLimits::default())
            .expect_finished("the typed run finishes");
        assert!(report.result_role().is_some());
        let uses = report.result_use().unwrap();
        let mut actual: Vec<_> = uses
            .discards()
            .iter()
            .filter(|w| w.origin.module.origin == Origin::Application)
            .map(|w| {
                assert_eq!(w.code(), "R0103");
                (
                    std::str::from_utf8(w.origin.span.bytes()).unwrap(),
                    w.storage.map(|id| {
                        let module = graph.modules().iter().find(|m| m.key == id.module).unwrap();
                        module
                            .declarations
                            .iter()
                            .find(|d| d.id == *id)
                            .unwrap()
                            .name
                            .as_deref()
                            .unwrap()
                    }),
                )
            })
            .collect();
        actual.sort_unstable();
        let findings: Vec<_> = report
            .bodies()
            .findings()
            .iter()
            .filter(|f| f.site.module.origin == Origin::Application)
            .map(|f| (f.kind, f.site.span.bytes().escape_ascii().to_string()))
            .collect();
        assert!(findings.is_empty(), "{findings:?}");
        let pending: Vec<_> = uses
            .pending()
            .iter()
            .filter(|p| p.site.module.origin == Origin::Application)
            .map(|p| (p.blocker, p.site.span.bytes().escape_ascii().to_string()))
            .collect();
        assert_eq!(actual, expected, "pending Result use: {pending:?}");
        verify(&report);
    });
}

fn installed_graphs(test: &str, source: &str, each: impl Fn(&Graph)) {
    installed_sources(test, &[source], |_, graph| each(graph));
}

fn installed_sources(test: &str, sources: &[&str], each: impl Fn(usize, &Graph)) {
    if let Some(root) = installed::child_root() {
        let entry = root.join("app/main.rill");
        for (index, source) in sources.iter().enumerate() {
            fs::write(&entry, source).unwrap();
            for test_mode in [false, true] {
                let graph = loader::load_installed(InstalledRequest {
                    entry: entry.clone(),
                    target: env!("RILL_ANALYSIS_TARGET").into(),
                    options: Default::default(),
                    test_mode,
                    limits: Limits::default(),
                })
                .unwrap();
                each(index, &graph);
            }
        }
        return;
    }
    installed::run_in_child(
        test,
        installed::Install {
            std: vec![
                "core.rill",
                "option.rill",
                "result.rill",
                "error.rill",
                "format.rill",
                "collection.rill",
                "iter.rill",
            ],
            error_source: true,
            archive: false,
            app: &[],
        },
    );
}

#[test]
fn a_list_loop_whose_body_always_returns_can_still_end_without_a_yield() {
    installed_graphs(
        "a_list_loop_whose_body_always_returns_can_still_end_without_a_yield",
        "
        import std::collection::List;
        function first(source: List<i32>): void {
            for (let item of source) { return; }
        }
        ",
        |graph| {
            use compiler::analysis::scalars::BodyOwner;
            let report = analyze_typed(graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application)
                .unwrap();
            let function = module
                .declarations
                .iter()
                .find(|d| d.name.as_deref() == Some("first"))
                .unwrap();
            let flow = &report
                .bodies()
                .body(module, BodyOwner::Declaration(&function.id))
                .unwrap()
                .expect("checked body")
                .flow;
            assert!(flow.normal && flow.returns);
        },
    );
}

const SWAP_HEAD: &str = "import std::result::Result;
    function make(): Result<bool, bool> { return Result.Ok(true); }
    function f<T, U>(x: T, y: U, again: bool): void { k(x, y, again); }
    ";
const SWAP_K: &str = "function k<A, B>(a: A, b: B, again: bool): void { if (again) { f(b, a, false); } else { let _ = a; } }
    ";

fn swap_hole() -> String {
    format!("{SWAP_HEAD}{SWAP_K}function start(): void {{ f(make(), 1i32, true); }}")
}

fn swap_unrolled() -> String {
    format!(
        "{SWAP_HEAD}function k<A, B>(a: A, b: B, again: bool): void {{ if (again) {{ f2(b, a, false); }} else {{ let _ = a; }} }}
        function f2<T, U>(x: T, y: U, again: bool): void {{ k2(x, y, again); }}
        function k2<A, B>(a: A, b: B, again: bool): void {{ let _ = a; }}
        function start(): void {{ f(make(), 1i32, true); }}"
    )
}

fn swap_unrolled_with_back_call() -> String {
    format!(
        "{SWAP_HEAD}function k<A, B>(a: A, b: B, again: bool): void {{ if (again) {{ f2(b, a, false); }} else {{ let _ = a; }} }}
        function f2<T, U>(x: T, y: U, again: bool): void {{ k2(x, y, again); }}
        function k2<A, B>(a: A, b: B, again: bool): void {{ if (again) {{ f2(b, a, false); }} else {{ let _ = a; }} }}
        function start(): void {{ f(make(), 1i32, true); }}"
    )
}

fn discards_and_completion(
    report: &compiler::analysis::typed::TypedReport<'_>,
) -> (TypedCompletion, Vec<String>, Vec<String>) {
    (
        report.completion(),
        instances(report),
        pending_in_application(report),
    )
}

#[test]
fn a_back_call_that_swaps_its_binders_reports_the_result_the_unrolled_form_reports() {
    installed_sources(
        "a_back_call_that_swaps_its_binders_reports_the_result_the_unrolled_form_reports",
        &[&swap_hole(), &swap_unrolled()],
        |index, graph| {
            let report = analyze_typed(graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let uses = report.result_use().unwrap();
            let rendered: Vec<_> = uses
                .discards()
                .iter()
                .filter(|w| w.origin.module.origin == Origin::Application)
                .map(|w| {
                    assert_eq!(w.code(), "R0103");
                    w.origin.span.bytes().escape_ascii().to_string()
                })
                .collect();
            assert_eq!(rendered, ["b: B"]);
            let (completion, instances, pending) = discards_and_completion(&report);
            assert_eq!(completion, TypedCompletion::SourceRejected);
            assert_eq!(pending, Vec::<String>::new());
            let exit = [
                "{ if (again) { f(b, a, false); } else { let _ = a; } }",
                "{ let _ = a; }",
            ][index];
            assert_eq!(
                instances,
                [format!(
                    "b: B exit {exit} via f(make(), 1i32, true) with result.rill<bool, bool>, i32"
                )]
            );
        },
    );
}

#[test]
fn a_call_that_reaches_the_generic_body_directly_reports_the_result() {
    installed_sources(
        "a_call_that_reaches_the_generic_body_directly_reports_the_result",
        &[&format!(
            "{SWAP_HEAD}{SWAP_K}function start(): void {{ k(1i32, make(), false); }}"
        )],
        |_, graph| {
            let report = analyze_typed(graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let (completion, instances, pending) = discards_and_completion(&report);
            assert_eq!(completion, TypedCompletion::SourceRejected);
            assert_eq!(pending, Vec::<String>::new());
            assert_eq!(
                instances,
                [
                    "b: B exit { if (again) { f(b, a, false); } else { let _ = a; } } via k(1i32, make(), false) with i32, result.rill<bool, bool>"
                ]
            );
        },
    );
}

#[test]
fn a_back_call_that_swaps_its_binders_and_acknowledges_both_is_checked() {
    installed_sources(
        "a_back_call_that_swaps_its_binders_and_acknowledges_both_is_checked",
        &[&format!(
            "{SWAP_HEAD}function k<A, B>(a: A, b: B, again: bool): void {{ if (again) {{ f(b, a, false); }} else {{ let _ = a; let _ = b; }} }}
            function start(): void {{ f(make(), 1i32, true); }}"
        )],
        |_, graph| {
            let report = analyze_typed(graph, AnalysisLimits::default()).expect_finished("the typed run finishes");
            let (completion, instances, pending) = discards_and_completion(&report);
            assert_eq!(completion, TypedCompletion::Checked);
            assert_eq!(instances, Vec::<String>::new());
            assert_eq!(pending, Vec::<String>::new());
        },
    );
}

#[test]
fn a_back_call_that_grows_the_type_ends_in_resource_limit() {
    installed_graphs(
        "a_back_call_that_grows_the_type_ends_in_resource_limit",
        "import std::option::Option;
        function f<T>(x: T, again: bool): void { k(x, again); }
        function k<A>(a: A, again: bool): void { if (again) { f(Option.Some(a), false); } }
        function start(): void { f(1i32, true); }",
        |graph| {
            let report = analyze_typed(graph, AnalysisLimits::default());
            limit::assert_typed_limit(&report);
        },
    );
}

#[test]
fn an_unrolled_swap_with_its_own_back_call_is_rejected_only_with_raised_limits() {
    installed_graphs(
        "an_unrolled_swap_with_its_own_back_call_is_rejected_only_with_raised_limits",
        &swap_unrolled_with_back_call(),
        |graph| {
            let default = analyze_typed(graph, AnalysisLimits::default());
            limit::assert_typed_limit(&default);
            let raised = analyze_typed(
                graph,
                AnalysisLimits {
                    max_work: 4_000_000,
                    max_entries: 400_000,
                    max_depth: 64,
                },
            )
            .expect_finished("the typed run finishes");
            let cost = Statistics {
                work: 2_128_366,
                entries: 330_944,
                max_depth: 51,
            };
            limit::assert_stats(&raised, cost, "");
            let exact = AnalysisLimits {
                max_work: cost.work,
                max_entries: cost.entries,
                max_depth: cost.max_depth,
            };
            assert_eq!(
                analyze_typed(graph, exact)
                    .expect_finished("the typed run finishes")
                    .completion(),
                TypedCompletion::SourceRejected
            );
            for short in [
                AnalysisLimits {
                    max_work: exact.max_work - 1,
                    ..exact
                },
                AnalysisLimits {
                    max_entries: exact.max_entries - 1,
                    ..exact
                },
                AnalysisLimits {
                    max_depth: exact.max_depth - 1,
                    ..exact
                },
            ] {
                limit::assert_typed_limit(&analyze_typed(graph, short));
            }
            let (completion, instances, pending) = discards_and_completion(&raised);
            assert_eq!(completion, TypedCompletion::SourceRejected);
            assert_eq!(pending, Vec::<String>::new());
            assert_eq!(
                instances,
                [
                    "b: B exit { if (again) { f2(b, a, false); } else { let _ = a; } } via f(make(), 1i32, true) with result.rill<bool, bool>, i32"
                ]
            );
        },
    );
}
