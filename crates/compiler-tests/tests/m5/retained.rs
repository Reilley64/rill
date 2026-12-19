use super::*;
use compiler::analysis::ownership::{Place, Report, RetainedPlace};

#[test]
fn original_two_hop_bool_store_distinguishes_incoming_and_local_backing() {
    probe(
        "retained::original_two_hop_bool_store_distinguishes_incoming_and_local_backing",
        r#"
            function keep(slot: &mut &mut &bool, input: &bool): void { **slot = input; }
            function leak(slot: &mut &mut &bool, input: &bool): void {
                let flag = true;
                **slot = &flag;
            }
        "#,
        |_, module, receipt| {
            let check_raw = |name, limits| {
                let decl = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap();
                lower_body(receipt, module, &decl.id, limits).unwrap()
            };
            let check = |name, limits| {
                check_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let lower = |name| check(name, AnalysisLimits::default());
            let keep = lower("keep");
            assert_retained_call_limits(&keep, |limits| check_raw("keep", limits));
            let mir = require_mir(&keep, "keep");
            let path: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| !matches!(op, Operation::None | Operation::Cleanup(_)))
                .collect();
            assert!(matches!(path.as_slice(), [
                Operation::Copy { from, into: Some(stage) },
                Operation::InstallThroughTwoHop { parameter, incoming },
            ] if from.root.span.bytes() == b"input: &bool"
                && parameter.root.span.bytes() == b"slot: &mut &mut &bool"
                && parameter.projection.is_none()
                && incoming.root.node == stage.root.node));

            let leak = lower("leak");
            assert_eq!(leak.completion(), Completion::SourceRejected, "{leak:?}");
            assert!(leak.mir().is_none());
            let [finding] = leak.findings() else {
                panic!("expected the store's escaped loan")
            };
            assert_eq!(finding.code(), "R0202");
            assert_eq!(finding.site.span.bytes(), b"**slot = &flag;");
            assert_eq!(finding.related.span.bytes(), b"&flag");
        },
    );
}

#[test]
fn original_two_hop_relay_checks_reached_bodies_and_preserves_backing() {
    probe(
        "retained::original_two_hop_relay_checks_reached_bodies_and_preserves_backing",
        r#"
            function keep(slot: &mut &mut &bool, input: &bool): void { **slot = input; }
            function leak(slot: &mut &mut &bool, input: &bool): void {
                let flag = true;
                **slot = &flag;
            }
            function relay(slot: &mut &mut &bool, input: &bool): void { keep(slot, input); }
            function relayBad(slot: &mut &mut &bool, input: &bool): void { leak(slot, input); }
            function relayLocal(slot: &mut &mut &bool, input: &bool): void {
                let flag = true;
                keep(slot, &flag);
            }
            function relayTwice(slot: &mut &mut &bool, input: &bool): void {
                let flag = true;
                keep(slot, &flag);
                keep(slot, input);
            }
            function feasible(slot: &mut &mut &bool, input: &bool): void {
                relay(slot, input);
                keep(slot, input);
                return;
            }
            function leakInConstantDeadBranch(slot: &mut &mut &bool, input: &bool): void {
                if (false) { leak(slot, input); }
                relay(slot, input);
                keep(slot, input);
                return;
            }
            function ignore(slot: &mut &mut &bool, input: &bool): void {}
            function early(slot: &mut &mut &bool, input: &bool): void {
                let flag = true;
                if (*input) { ignore(slot, &flag); return; }
            }
            function exclusiveSource(slot: &mut &mut &bool, input: &bool): void {
                let mut flag = true;
                let source = &mut flag;
                keep(slot, &*source);
                keep(slot, input);
                let read = *source;
            }
            function keptOld(slot: &mut &mut &bool, input: &bool): void {
                let mut a = true; let mut b = false;
                let first = &mut a; let second = &mut b;
                keep(slot, &*first); keep(slot, &*second);
                let read = *first;
            }
            function keptNew(slot: &mut &mut &bool, input: &bool): void {
                let mut a = true; let mut b = false;
                let first = &mut a; let second = &mut b;
                keep(slot, &*first); keep(slot, &*second);
                let read = *second;
            }
            function expires(slot: &mut &mut &bool, input: &bool): void {
                { let flag = true; keep(slot, &flag); }
                keep(slot, input);
            }
        "#,
        |_, module, receipt| {
            let decl = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
            };
            let check_raw =
                |name, limits| lower_body(receipt, module, &decl(name).id, limits).unwrap();
            let check = |name, limits| {
                check_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let lower = |name| check(name, AnalysisLimits::default());
            let relay = lower("relay");
            assert_retained_call_limits(&relay, |limits| check_raw("relay", limits));
            assert_eq!(
                relay.completion(),
                Completion::Checked,
                "blocked at {:?}",
                relay
                    .blocked_at()
                    .map(|site| site.span.bytes().escape_ascii().to_string())
            );
            let mir = require_mir(&relay, "relay");
            let path: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| !matches!(op, Operation::None | Operation::Cleanup(_)))
                .collect();
            assert!(matches!(path.as_slice(), [
                Operation::Reborrow { parent, holder, exclusive: true },
                Operation::Copy { from, into: Some(source) },
                Operation::CallRetaining {
                    callee,
                    destination: RetainedPlace::ThroughTwoHopParameter { parameter, argument },
                    input,
                },
            ] if *callee == &decl("keep").id
                && parent.root.span.bytes() == b"slot: &mut &mut &bool"
                && parameter.root.node == parent.root.node
                && parameter.projection.is_none()
                && argument.root.node == holder.root.node
                && from.root.span.bytes() == b"input: &bool"
                && input.root.node == source.root.node));
            let feasible = lower("feasible");
            require_mir(&feasible, "feasible");
            for (name, origin, site) in [
                ("relayBad", "leak", b"**slot = &flag;".as_slice()),
                ("leakInConstantDeadBranch", "leak", b"**slot = &flag;"),
                ("relayLocal", "relayLocal", b"keep(slot, &flag)"),
                ("relayTwice", "relayTwice", b"keep(slot, &flag)"),
                ("early", "early", b"ignore(slot, &flag)"),
            ] {
                let report = lower(name);
                assert_eq!(
                    report.completion(),
                    Completion::SourceRejected,
                    "{name}: {report:?}"
                );
                assert!(report.mir().is_none());
                let [finding] = report.findings() else {
                    panic!("expected one escaped loan for {name}")
                };
                assert_eq!(finding.code(), "R0202");
                assert_eq!(finding.site.span.bytes(), site);
                assert_eq!(finding.related.span.bytes(), b"&flag");
                let body = &module.syntax.nodes[decl(origin).node].span;
                for site in [finding.site, finding.related] {
                    assert_eq!(site.module, &module.key);
                    assert!(body.start() <= site.span.start() && site.span.end() <= body.end());
                }
                if name == "relayTwice" {
                    assert!(
                        finding.site.span.start() < finding.related.span.start()
                            && finding.related.span.end() < finding.site.span.end()
                    );
                }
            }
            for (name, code, site, related) in [
                (
                    "keptOld",
                    "R0201",
                    b"*first".as_slice(),
                    b"&*first".as_slice(),
                ),
                ("keptNew", "R0201", b"*second", b"&*second"),
                (
                    "exclusiveSource",
                    "R0201",
                    b"*source".as_slice(),
                    b"&*source".as_slice(),
                ),
                (
                    "expires",
                    "R0203",
                    b"{ let flag = true; keep(slot, &flag); }",
                    b"&flag",
                ),
            ] {
                let report = lower(name);
                assert_eq!(
                    report.completion(),
                    Completion::SourceRejected,
                    "{name}: {report:?}"
                );
                assert!(report.mir().is_none());
                let [finding] = report.findings() else {
                    panic!("expected one retained access restriction for {name}");
                };
                assert_eq!(finding.code(), code);
                assert_eq!(finding.site.span.bytes(), site);
                assert_eq!(finding.related.span.bytes(), related);
            }
        },
    );
}

#[test]
fn two_hop_relay_does_not_admit_aliases_or_changed_descriptors() {
    probe(
        "retained::two_hop_relay_does_not_admit_aliases_or_changed_descriptors",
        r#"
            function keep(slot: &mut &mut &bool, input: &bool): void { **slot = input; }
            function moved(slot: &mut &mut &bool, input: &bool): void {
                let alias = slot;
                keep(alias, input);
            }
            function consumed(slot: &mut &mut &bool, input: &bool): void {
                let alias = slot;
                keep(slot, input);
            }
            function borrowed(slot: &mut &mut &bool, input: &bool): void {
                keep(&mut *slot, input);
            }
            function innerMoved(slot: &mut &mut &bool, input: &bool): void {
                let inner = *slot;
                keep(slot, input);
            }
            function reachesInnerMoved(slot: &mut &mut &bool, input: &bool): void { innerMoved(slot, input); }
            function piped(slot: &mut &mut &bool, input: &bool): void {
                input |> keep(slot, _);
            }
        "#,
        |_, module, receipt| {
            let lower = |name| {
                let decl = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap();
                lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes")
            };
            for (name, site) in [
                ("moved", b"alias".as_slice()),
                ("borrowed", b"&mut *slot"),
                ("innerMoved", b"*slot"),
                ("reachesInnerMoved", b"*slot"),
                ("piped", b"input |> keep(slot, _)"),
            ] {
                let report = lower(name);
                assert_eq!(
                    report.completion(),
                    Completion::Incomplete,
                    "{name}: {report:?}"
                );
                assert_eq!(report.blocked_at().unwrap().span.bytes(), site, "{name}");
                assert!(report.findings().is_empty() && report.mir().is_none());
            }
            let consumed = lower("consumed");
            assert_eq!(consumed.completion(), Completion::SourceRejected);
            assert!(consumed.mir().is_none());
            let [finding] = consumed.findings() else {
                panic!("expected reuse of the moved outer parameter")
            };
            assert_eq!(finding.code(), "R0200");
            assert_eq!(finding.site.span.bytes(), b"slot");
            assert_eq!(finding.related.span.bytes(), b"slot");
            assert!(finding.related.span.end() < finding.site.span.start());
        },
    );
}

#[test]
fn retained_call_with_a_bool_destination_admits_one_independent_bool() {
    probe(
        "retained::retained_call_with_a_bool_destination_admits_one_independent_bool",
        r#"
            function touch(slot: &mut &bool): void {}
            function remember(slot: &mut &bool, source: &bool, gate: bool): void { *slot = source; }
            function rememberTwice(slot: &mut &bool, source: &bool, gate: bool, other: bool): void {
                *slot = source;
            }
            function alone(seed: &bool): void {
                let mut slot = seed;
                { let local = true; slot = &local; touch(&mut slot); }
                let last = slot;
            }
            function oneBool(flag: bool, seed: &bool): void {
                let left = true;
                let mut slot = seed;
                remember(&mut slot, &left, flag);
                let last = slot;
            }
            function oneBoolEnding(flag: bool, seed: &bool): void {
                let mut slot = seed;
                { let left = true; remember(&mut slot, &left, flag); }
                let last = slot;
            }
            function twoBools(flag: bool, again: bool, seed: &bool): void {
                let left = true;
                let mut slot = seed;
                rememberTwice(&mut slot, &left, flag, again);
                let last = slot;
            }
        "#,
        |_, module, receipt| {
            let lower = |name| {
                let decl = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap();
                lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes")
            };
            assert_eq!(lower("oneBool").completion(), Completion::Checked);
            for name in ["alone", "oneBoolEnding"] {
                let report = lower(name);
                assert_eq!(report.completion(), Completion::SourceRejected, "{name}");
                let [finding] = report.findings() else {
                    panic!("{name}: expected the ended source")
                };
                assert_eq!(finding.code(), "R0203", "{name}");
            }
            let report = lower("twoBools");
            assert_eq!(report.completion(), Completion::Incomplete);
            assert_eq!(
                report.blocked_at().unwrap().span.bytes(),
                b"rememberTwice(&mut slot, &left, flag, again)"
            );
            assert!(report.findings().is_empty() && report.mir().is_none());
        },
    );
}

#[test]
fn caller_owned_descriptor_cannot_retain_body_local_sources() {
    probe(
        "retained::caller_owned_descriptor_cannot_retain_body_local_sources",
        r#"
            function remember(slot: &mut &bool, input: &bool, text: string): void {
                *slot = input;
            }
            function restored(slot: &mut &bool, input: &bool): void {
                {
                    let flag = true;
                    *slot = &flag;
                    (*slot) = input;
                }
            }
            function escaped(slot: &mut &bool): void {
                let flag = true;
                *slot = &flag;
            }
            function movedSlot(slot: &mut &bool, input: &bool): void {
                let moved = slot;
                *slot = input;
            }
            function check(value: &mut bool): bool { return *value; }
            function beforeOverwrite(slot: &mut &bool, input: &bool): void {
                let mut flag = true;
                *slot = &flag;
                if (check(&mut flag)) { *slot = input; } else { *slot = input; }
            }
            function scopeBeforeOverwrite(slot: &mut &bool, input: &bool): void {
                { let flag = true; *slot = &flag; }
                *slot = input;
            }
            function returned(slot: &mut &bool, flag: bool): void {
                if (true) { *slot = &flag; return; }
            }
            function split(slot: &mut &bool, input: &bool, pick: bool): void {
                let flag = true;
                if (pick) { *slot = &flag; }
                else { *slot = input; }
            }
        "#,
        |_, module, receipt| {
            let check_raw = |name, limits| {
                let decl = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap();
                lower_body(receipt, module, &decl.id, limits).unwrap()
            };
            let check = |name, limits| {
                check_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let lower = |name| check(name, AnalysisLimits::default());
            let remembered = lower("remember");
            let mir = remembered
                .mir()
                .unwrap_or_else(|| panic!("remember: {:?}", remembered.completion()));
            let trace: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Copy { .. }
                            | Operation::InstallThrough { .. }
                            | Operation::Cleanup(_)
                    )
                })
                .collect();
            let [
                Operation::Copy {
                    from,
                    into: Some(staged),
                },
                Operation::InstallThrough {
                    descriptor,
                    incoming,
                },
                Operation::Cleanup(cleanup),
            ] = trace.as_slice()
            else {
                panic!("expected stage, store, and cleanup on one path: {trace:?}");
            };
            assert_eq!(from.root.span.bytes(), b"input: &bool");
            assert_eq!(staged.root.node, incoming.root.node);
            assert_eq!(descriptor.root.span.bytes(), b"slot: &mut &bool");
            assert!(cleanup.iter().any(|op| matches!(op, Obligation::Drop(text) if text.root.span.bytes() == b"text: string")));

            let limits = AnalysisLimits {
                max_work: remembered.statistics().work,
                max_entries: remembered.statistics().entries,
                ..AnalysisLimits::default()
            };
            assert!(check("remember", limits).mir().is_some());
            for short in [
                AnalysisLimits {
                    max_work: limits.max_work - 1,
                    ..limits
                },
                AnalysisLimits {
                    max_entries: limits.max_entries - 1,
                    ..limits
                },
            ] {
                let limited = check_raw("remember", short);
                crate::limit::assert_body_limit(&limited);
            }

            let restored = lower("restored");
            let mir = restored
                .mir()
                .expect("exact overwrite retires the local backing before it ends");
            let writes = writes_on_path(mir);
            assert!(
                matches!(writes.as_slice(), [(first, local), (second, input)]
                if first.root.node == second.root.node && local.root.span.bytes() == b"&flag" && input.root.span.bytes() == b"input")
            );

            for (name, code, source) in [
                ("beforeOverwrite", "R0201", b"&flag".as_slice()),
                ("scopeBeforeOverwrite", "R0203", b"&flag".as_slice()),
                ("escaped", "R0202", b"&flag".as_slice()),
                ("split", "R0202", b"&flag".as_slice()),
                ("returned", "R0202", b"&flag".as_slice()),
                ("movedSlot", "R0200", b"slot".as_slice()),
            ] {
                let rejected = lower(name);
                assert_eq!(rejected.completion(), Completion::SourceRejected, "{name}");
                assert!(rejected.mir().is_none());
                let [finding] = rejected.findings() else {
                    panic!("{name}: expected one finding")
                };
                assert_eq!(finding.code(), code, "{name}");
                assert_eq!(finding.related.span.bytes(), source, "{name}");
                if code == "R0202" {
                    assert_eq!(finding.site.span.bytes(), b"*slot = &flag;");
                }
            }
        },
    );
}

#[test]
fn direct_calls_retain_compatible_inputs_not_the_access_loan() {
    probe(
        "retained::direct_calls_retain_compatible_inputs_not_the_access_loan",
        r#"
            function remember(slot: &mut &bool, input: &bool): void { *slot = input; }
            function clearLike(slot: &mut &bool, input: &bool): void { *slot = input; }
            function inReverse(input: &bool, slot: &mut &bool): void { *slot = input; }
            function broken(slot: &mut &bool, input: &bool): void {
                let inner = true;
                *slot = &inner;
            }
            function valid(seed: &bool, flag: bool): bool {
                let mut out = seed;
                remember(&mut out, &flag);
                return *out;
            }
            function expires(seed: &bool): bool {
                let mut out = seed;
                { let flag = true; remember(&mut out, &flag); }
                return *out;
            }
            function maybeExpires(seed: &bool, choose: bool): bool {
                let mut out = seed;
                { let flag = true; if (choose) { remember(&mut out, &flag); } }
                return *out;
            }
            function reverse(seed: &bool, flag: bool): bool {
                let mut out = seed;
                inReverse(&flag, &mut out);
                return *out;
            }
            function keepsOld(seed: &bool): bool {
                let mut out = seed;
                { let old = true; out = &old; clearLike(&mut out, seed); }
                return *out;
            }
            function replaced(seed: &bool): bool {
                let mut out = seed;
                { let flag = true; remember(&mut out, &flag); out = seed; }
                return *out;
            }
            function dead(seed: &bool): bool {
                let mut out = seed;
                { let flag = true; remember(&mut out, &flag); }
                return false;
            }
            function checkedCallee(seed: &bool): bool {
                let mut out = seed;
                broken(&mut out, seed);
                return *out;
            }
        "#,
        |_, module, receipt| {
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
            };
            let check_raw =
                |name, limits| lower_body(receipt, module, &declaration(name).id, limits).unwrap();
            let check = |name, limits| {
                check_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let lower = |name| check(name, AnalysisLimits::default());
            let remember = &declaration("remember").id;
            let valid = lower("valid");
            let mir = valid
                .mir()
                .unwrap_or_else(|| panic!("valid: {:?}", valid.completion()));
            let events: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Borrow { .. }
                            | Operation::CallRetaining { .. }
                            | Operation::Dereference(_)
                    )
                })
                .collect();
            let [
                Operation::Borrow {
                    source: dest,
                    exclusive: true,
                    ..
                },
                Operation::Borrow {
                    source,
                    holder,
                    exclusive: false,
                },
                Operation::CallRetaining {
                    callee,
                    destination: RetainedPlace::Local(destination),
                    input,
                },
                Operation::Dereference(read),
            ] = events.as_slice()
            else {
                panic!("expected access, input, retention and read: {events:?}")
            };
            assert_eq!(*callee, remember);
            assert_eq!(dest.root.span.bytes(), b"out");
            assert_eq!(source.root.span.bytes(), b"flag: bool");
            assert_eq!(destination.root.node, dest.root.node);
            assert_eq!(read.root.node, dest.root.node);
            assert_eq!(input.root.node, holder.root.node);

            let reverse = lower("reverse");
            let mir = reverse.mir().expect("same contract with reversed formals");
            let reverse_events: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Borrow { .. } | Operation::CallRetaining { .. }
                    )
                })
                .collect();
            assert!(matches!(reverse_events.as_slice(), [
                Operation::Borrow { source, holder, exclusive: false },
                Operation::Borrow { source: target, exclusive: true, .. },
                Operation::CallRetaining { callee, destination: RetainedPlace::Local(destination), input },
            ] if *callee == &declaration("inReverse").id && source.root.span.bytes() == b"flag: bool"
                && destination.root.span.bytes() == b"out" && target.root.node == destination.root.node
                && holder.root.node == input.root.node));

            for name in ["replaced", "dead"] {
                let report = lower(name);
                let mir = report
                    .mir()
                    .unwrap_or_else(|| panic!("{name}: {:?}", report.completion()));
                assert!(linear(mir, mir.entry).iter().any(|op| matches!(op,
                    Operation::CallRetaining { callee, destination: RetainedPlace::Local(destination), .. }
                    if *callee == remember && destination.root.span.bytes() == b"out")));
            }
            for (name, code, source) in [
                ("expires", "R0203", b"&flag".as_slice()),
                ("maybeExpires", "R0203", b"&flag".as_slice()),
                ("keepsOld", "R0203", b"&old".as_slice()),
                ("checkedCallee", "R0202", b"&inner".as_slice()),
            ] {
                let rejected = lower(name);
                assert_eq!(rejected.completion(), Completion::SourceRejected, "{name}");
                assert!(rejected.mir().is_none());
                let [finding] = rejected.findings() else {
                    panic!("{name}: expected diagnostic")
                };
                assert_eq!(finding.code(), code, "{name}");
                assert_eq!(finding.related.span.bytes(), source, "{name}");
            }
            let limits = AnalysisLimits {
                max_work: valid.statistics().work,
                max_entries: valid.statistics().entries,
                ..AnalysisLimits::default()
            };
            assert!(check("valid", limits).mir().is_some());
            for short in [
                AnalysisLimits {
                    max_work: limits.max_work - 1,
                    ..limits
                },
                AnalysisLimits {
                    max_entries: limits.max_entries - 1,
                    ..limits
                },
            ] {
                let limited = check_raw("valid", short);
                crate::limit::assert_body_limit(&limited);
            }
        },
    );
}

#[test]
fn loop_carried_input_reaches_destination_on_second_iteration() {
    probe(
        "retained::loop_carried_input_reaches_destination_on_second_iteration",
        r#"
            function remember(slot: &mut &bool, input: &bool): void { *slot = input; }
            function late(seed: &bool, enter: bool, twice: bool): bool {
                let mut flag = false;
                let mut carrier = seed;
                let mut out = seed;
                let mut more = enter;
                let mut phase = twice;
                while (more) {
                    remember(&mut out, carrier);
                    carrier = &flag;
                    more = phase;
                    phase = false;
                }
                flag = true;
                return *out;
            }
            function repaired(seed: &bool, enter: bool, twice: bool): bool {
                let mut flag = false;
                let mut carrier = seed;
                let mut out = seed;
                let mut more = enter;
                let mut phase = twice;
                while (more) {
                    remember(&mut out, carrier);
                    carrier = &flag;
                    more = phase;
                    phase = false;
                }
                out = seed;
                flag = true;
                return *out;
            }
            function one(seed: &bool): bool {
                let mut flag = false;
                let mut carrier = seed;
                let mut out = seed;
                remember(&mut out, carrier);
                carrier = &flag;
                flag = true;
                return *out;
            }
            function two(seed: &bool): bool {
                let mut flag = false;
                let mut carrier = seed;
                let mut out = seed;
                remember(&mut out, carrier);
                carrier = &flag;
                remember(&mut out, carrier);
                flag = true;
                return *out;
            }
        "#,
        |_, module, receipt| {
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
            };
            let check_raw =
                |name, limits| lower_body(receipt, module, &declaration(name).id, limits).unwrap();
            let check = |name, limits| {
                check_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let lower = |name| check(name, AnalysisLimits::default());
            for name in ["late", "two"] {
                let report = lower(name);
                assert_eq!(report.completion(), Completion::SourceRejected, "{name}");
                assert!(report.mir().is_none(), "{name}");
                let [finding] = report.findings() else {
                    panic!("{name}: expected one conflict, got {:?}", report.findings());
                };
                assert_eq!(finding.code(), "R0203", "{name}");
                assert_eq!(finding.site.span.bytes(), b"flag = true;", "{name}");
                assert_eq!(finding.related.span.bytes(), b"&flag", "{name}");
                let body = &module.syntax.nodes[declaration(name).node].span;
                for site in [finding.site, finding.related] {
                    assert_eq!(site.module, &module.key);
                    assert!(body.start() <= site.span.start() && site.span.end() <= body.end());
                }
                assert!(finding.related.span.end() < finding.site.span.start());
            }

            let one = lower("one");
            assert_eq!(one.completion(), Completion::Checked);
            assert!(one.findings().is_empty());
            require_mir(&one, "one");
            let repaired = lower("repaired");
            assert_eq!(repaired.completion(), Completion::Checked);
            assert!(repaired.findings().is_empty());
            let mir = require_mir(&repaired, "repaired");
            let remember = &declaration("remember").id;

            let prefix = straight_blocks(mir, mir.entry);
            assert!(
                !prefix
                    .iter()
                    .any(|block| matches!(block.operation, Operation::CallRetaining { .. }))
            );
            let mut head = *prefix.last().unwrap();
            let condition = head.site.node;
            let mut exit_roots = None;
            for iterations in 0..=2 {
                let (Terminator::Branch { yes, no } | Terminator::BranchOn { yes, no, .. }) =
                    head.terminator
                else {
                    panic!("expected loop test after {iterations} iterations");
                };
                assert_eq!(head.site.node, condition);
                assert_eq!(head.site.span.bytes(), b"more");

                let exit: Vec<_> = linear(mir, no)
                    .into_iter()
                    .filter(|op| match op {
                        Operation::Copy { from, .. } => from.root.span.bytes() == b"seed: &bool",
                        Operation::Install { .. }
                        | Operation::Dereference(_)
                        | Operation::CallRetaining { .. } => true,
                        _ => false,
                    })
                    .collect();
                let [
                    Operation::Copy {
                        into: Some(staged_seed),
                        ..
                    },
                    Operation::Install {
                        target: out,
                        incoming: seed,
                    },
                    Operation::Install { target: flag, .. },
                    Operation::Dereference(read),
                ] = exit.as_slice()
                else {
                    panic!(
                        "expected repair, write and read after {iterations} iterations: {exit:?}"
                    );
                };
                assert_eq!(seed.root.node, staged_seed.root.node);
                assert_eq!(out.root.span.bytes(), b"out");
                assert_eq!(flag.root.span.bytes(), b"flag");
                assert_eq!(read.root.node, out.root.node);
                let roots = (out.root.node, flag.root.node);
                assert_eq!(*exit_roots.get_or_insert(roots), roots);
                if iterations == 2 {
                    break;
                }

                let body = straight_blocks(mir, yes);
                let events: Vec<_> = body
                    .iter()
                    .map(|block| &block.operation)
                    .filter(|op| match op {
                        Operation::Borrow { .. } | Operation::CallRetaining { .. } => true,
                        Operation::Copy { from, .. } => from.root.span.bytes() == b"carrier",
                        Operation::Install { target, .. } => {
                            matches!(target.root.span.bytes(), b"carrier" | b"out" | b"flag")
                        }
                        _ => false,
                    })
                    .collect();
                assert!(
                    matches!(events.as_slice(), [
                        Operation::Borrow { source: access, holder: access_stage, exclusive: true },
                        Operation::Copy { from: carrier, into: Some(stage) },
                        Operation::CallRetaining { callee, destination: RetainedPlace::Local(destination), input },
                        Operation::Borrow { source, holder, exclusive: false },
                        Operation::Install { target, incoming },
                    ] if *callee == remember && access_stage.root.span.bytes() == b"&mut out"
                        && access.root.node == out.root.node && destination.root.node == out.root.node
                        && input.root.node == stage.root.node && source.root.node == flag.root.node
                        && holder.root.span.bytes() == b"&flag" && incoming.root.node == holder.root.node
                        && target.root.node == carrier.root.node),
                    "expected retention before carrier replacement: {events:?}"
                );
                head = *body.last().unwrap();
            }

            let stats = repaired.statistics();
            let exact = AnalysisLimits {
                max_work: stats.work,
                max_entries: stats.entries,
                max_depth: stats.max_depth,
            };
            let at_limit = check("repaired", exact);
            assert_eq!(at_limit.completion(), Completion::Checked);
            assert!(at_limit.findings().is_empty());
            require_mir(&at_limit, "repaired at exact limits");
            for short in [
                AnalysisLimits {
                    max_work: exact.max_work - 1,
                    ..exact
                },
                AnalysisLimits {
                    max_entries: exact.max_entries - 1,
                    ..exact
                },
            ] {
                let limited = check_raw("repaired", short);
                crate::limit::assert_body_limit(&limited);
            }
        },
    );
}

#[test]
fn retained_pipes_separate_formal_roles_from_staging_order() {
    probe(
        "retained::retained_pipes_separate_formal_roles_from_staging_order",
        r#"
            function remember(slot: &mut &bool, input: &bool): void { *slot = input; }
            function reversed(input: &bool, slot: &mut &bool): void { *slot = input; }
            function stash(slot: &mut &bool, input: &mut bool): void { *slot = &*input; }
            function pipedSource(seed: &bool, flag: bool): bool {
                let mut out = seed;
                &flag |> remember(&mut out, _);
                return *out;
            }
            function pipedDestination(seed: &bool, flag: bool): bool {
                let mut out = seed;
                &mut out |> reversed(&flag, _);
                return *out;
            }
            function copyBeforeBorrow(seed: &bool): bool {
                let mut out = seed;
                out |> remember(&mut out, _);
                return *out;
            }
            function copyAfterBorrow(seed: &bool): bool {
                let mut out = seed;
                &mut out |> reversed(out, _);
                return *out;
            }
            function forwarded(out: &mut &bool, source: &mut bool): void {
                source |> stash(out, _);
            }
            function suspended(seed: &bool): bool {
                let mut flag = true;
                let source = &mut flag;
                let mut out = seed;
                source |> stash(&mut out, _);
                let early = *source;
                return *out;
            }
            function resumes(seed: &bool): bool {
                let mut flag = true;
                let source = &mut flag;
                let mut out = seed;
                source |> stash(&mut out, _);
                let last = *out;
                let after = *source;
                return last;
            }
            function expired(seed: &bool): bool {
                let mut out = seed;
                { let flag = true; &flag |> remember(&mut out, _); }
                return *out;
            }
            function keepsOld(seed: &bool): bool {
                let mut out = seed;
                { let old = true; out = &old; &mut out |> reversed(seed, _); }
                return *out;
            }
            function overwritten(seed: &bool): bool {
                let mut out = seed;
                { let flag = true; &flag |> remember(&mut out, _); out = seed; }
                return *out;
            }
            function rejectsLocal(out: &mut &bool): void {
                let flag = true;
                &flag |> remember(out, _);
            }
            function broken(slot: &mut &bool, input: &bool): void {
                let local = true;
                *slot = &local;
            }
            function reachedBad(seed: &bool): bool {
                let mut out = seed;
                seed |> broken(&mut out, _);
                return *out;
            }
        "#,
        |_, module, receipt| {
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
            };
            let lower_raw =
                |name, limits| lower_body(receipt, module, &declaration(name).id, limits).unwrap();
            let lower = |name, limits| {
                lower_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let check = |name| lower(name, AnalysisLimits::default());
            let source = check("pipedSource");
            let mir = source
                .mir()
                .unwrap_or_else(|| panic!("pipedSource: {:?}", source.completion()));
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Borrow { .. }
                            | Operation::CallRetaining { .. }
                            | Operation::Dereference(_)
                    )
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::Borrow { source: flag, holder, exclusive: false },
                Operation::Borrow { source: out, exclusive: true, .. },
                Operation::CallRetaining { callee, destination: RetainedPlace::Local(dest), input },
                Operation::Dereference(read),
            ] if *callee == &declaration("remember").id && flag.root.span.bytes() == b"flag: bool"
                && out.root.span.bytes() == b"out" && dest.root.node == out.root.node && read.root.node == out.root.node
                && holder.root.node == input.root.node),
                "{route:?}"
            );
            let target = check("pipedDestination");
            let mir = target.mir().expect("the pipe input can be the destination");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Borrow { .. }
                            | Operation::CallRetaining { .. }
                            | Operation::Dereference(_)
                    )
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::Borrow { source: out, exclusive: true, .. },
                Operation::Borrow { source: flag, holder, exclusive: false },
                Operation::CallRetaining { callee, destination: RetainedPlace::Local(dest), input },
                Operation::Dereference(read),
            ] if *callee == &declaration("reversed").id && flag.root.span.bytes() == b"flag: bool"
                && out.root.span.bytes() == b"out" && dest.root.node == out.root.node && read.root.node == out.root.node
                && holder.root.node == input.root.node),
                "{route:?}"
            );
            let copied = check("copyBeforeBorrow");
            let mir = copied
                .mir()
                .expect("copying before borrowing does not borrow the descriptor slot");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| match op {
                    Operation::Copy { from, .. } => from.root.span.bytes() == b"out",
                    Operation::Borrow { .. } | Operation::CallRetaining { .. } => true,
                    _ => false,
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::Copy { from, into: Some(staged) },
                Operation::Borrow { source, exclusive: true, .. },
                Operation::CallRetaining { destination: RetainedPlace::Local(dest), input, .. },
            ] if from.root.node == source.root.node && from.root.node == dest.root.node
                && staged.root.node == input.root.node),
                "{route:?}"
            );
            let borrowed = check("copyAfterBorrow");
            assert_eq!(borrowed.completion(), Completion::SourceRejected);
            assert!(borrowed.mir().is_none());
            let [finding] = borrowed.findings() else {
                panic!("expected exactly one overlapping read")
            };
            assert_eq!(finding.code(), "R0201");
            assert_eq!(finding.site.span.bytes(), b"out");
            assert_eq!(finding.related.span.bytes(), b"&mut out");
            let forwarded = check("forwarded");
            let mir = forwarded
                .mir()
                .expect("both incoming access descriptors can reborrow");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Reborrow { .. } | Operation::CallRetaining { .. }
                    )
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::Reborrow { parent: source, holder, exclusive: true },
                Operation::Reborrow { parent: out, exclusive: true, .. },
                Operation::CallRetaining { callee, destination: RetainedPlace::ThroughParameter(dest), input },
            ] if *callee == &declaration("stash").id && source.root.span.bytes() == b"source: &mut bool"
                && out.root.span.bytes() == b"out: &mut &bool" && dest.root.node == out.root.node
                && holder.root.node == input.root.node),
                "{route:?}"
            );
            let resumed = check("resumes");
            let mir = resumed
                .mir()
                .expect("the retained source resumes after last use of the destination");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Reborrow { .. }
                            | Operation::CallRetaining { .. }
                            | Operation::Dereference(_)
                    )
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::Reborrow { parent, holder, exclusive: true },
                Operation::CallRetaining { destination: RetainedPlace::Local(out), input, .. },
                Operation::Dereference(last), Operation::Dereference(after),
            ] if holder.root.node == input.root.node && out.root.node == last.root.node
                && parent.root.node == after.root.node && parent.root.span.bytes() == b"source"),
                "{route:?}"
            );
            let suspended = check("suspended");
            assert_eq!(suspended.completion(), Completion::SourceRejected);
            assert!(suspended.mir().is_none());
            let [finding] = suspended.findings() else {
                panic!("expected one suspended source finding")
            };
            assert_eq!(finding.code(), "R0201");
            assert_eq!(finding.site.span.bytes(), b"*source");
            assert_eq!(finding.related.span.bytes(), b"source");
            let overwritten = check("overwritten");
            let mir = overwritten
                .mir()
                .expect("exact overwrite releases the piped backing");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::CallRetaining { .. }
                            | Operation::Install { .. }
                            | Operation::Dereference(_)
                    )
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::CallRetaining { callee, destination: RetainedPlace::Local(dest), input },
                Operation::Install { target, .. },
                Operation::Dereference(read),
            ] if *callee == &declaration("remember").id && input.root.span.bytes() == b"&flag"
                && dest.root.node == target.root.node && dest.root.node == read.root.node),
                "{route:?}"
            );
            for (name, code, related) in [
                ("expired", "R0203", "&flag"),
                ("keepsOld", "R0203", "&old"),
                ("rejectsLocal", "R0202", "&flag"),
                ("reachedBad", "R0202", "&local"),
            ] {
                let report = check(name);
                assert_eq!(report.completion(), Completion::SourceRejected, "{name}");
                assert!(report.mir().is_none());
                let [finding] = report.findings() else {
                    panic!("{name}: expected exactly one finding")
                };
                assert_eq!(finding.code(), code, "{name}");
                assert_eq!(finding.related.span.bytes(), related.as_bytes(), "{name}");
            }
            let limits = AnalysisLimits {
                max_work: source.statistics().work,
                max_entries: source.statistics().entries,
                ..AnalysisLimits::default()
            };
            assert!(lower("pipedSource", limits).mir().is_some());
            for short in [
                AnalysisLimits {
                    max_work: limits.max_work - 1,
                    ..limits
                },
                AnalysisLimits {
                    max_entries: limits.max_entries - 1,
                    ..limits
                },
            ] {
                let limited = lower_raw("pipedSource", short);
                crate::limit::assert_body_limit(&limited);
            }
        },
    );
}

#[test]
fn a_scalar_destination_retains_both_compatible_shared_sources() {
    probe(
        "retained::a_scalar_destination_retains_both_compatible_shared_sources",
        r#"
            function keep(first: &bool, slot: &mut &bool, second: &bool): void { *slot = first; }
            function checked(seed: &bool, first: bool, second: bool): bool {
                let mut out = seed;
                keep(&first, &mut out, &second);
                return *out;
            }
            function expiredFirst(seed: &bool): bool {
                let mut out = seed;
                { let first = true; keep(&first, &mut out, seed); }
                return *out;
            }
            function expiredSecond(seed: &bool): bool {
                let mut out = seed;
                { let second = true; keep(seed, &mut out, &second); }
                return *out;
            }
            function expiredOld(seed: &bool): bool {
                let mut out = seed;
                { let old = true; out = &old; keep(seed, &mut out, seed); }
                return *out;
            }
            function overwrite(seed: &bool): bool {
                let mut out = seed;
                { let first = true; let second = true; keep(&first, &mut out, &second); out = seed; }
                return *out;
            }
            function relay(first: &bool, out: &mut &bool, second: &bool): void {
                keep(first, out, second);
            }
            function atEnd(first: &bool, second: &bool, slot: &mut &bool): void { *slot = second; }
            function viaAlias(seed: &bool, first: bool, second: bool): bool {
                let mut out = seed;
                { let access = &mut out; atEnd(&first, &second, access); }
                return *out;
            }
            function sharedView(seed: &bool): bool {
                let mut flag = true;
                let access = &mut flag;
                let mut out = seed;
                keep(seed, &mut out, &*access);
                let early = *access;
                return *out;
            }
            function localEscape(first: &bool, out: &mut &bool): void {
                let second = true;
                relay(first, out, &second);
            }
            function bad(first: &bool, slot: &mut &bool, second: &bool): void {
                let local = true;
                *slot = &local;
            }
            function reachedBad(seed: &bool): bool {
                let mut out = seed;
                bad(seed, &mut out, seed);
                return *out;
            }
            function wrongExclusive(first: &bool, slot: &mut &bool, second: &mut string): void { *slot = first; }
            function unsupportedExclusiveType(first: &bool, slot: &mut &bool, second: &mut string): void {
                wrongExclusive(first, slot, second);
            }
            function wrong(first: &bool, slot: &mut &bool, second: &string): void { *slot = first; }
            function unsupportedType(first: &bool, slot: &mut &bool, second: &string): void { wrong(first, slot, second); }
            function two(first: &mut &bool, second: &mut &bool, source: &bool): void {}
            function unsupportedDestinations(first: &mut &bool, second: &mut &bool, source: &bool): void { two(first, second, source); }
            function pipedShared(first: &bool, slot: &mut &bool, second: &bool): void { second |> keep(first, slot, _); }
        "#,
        |_, module, receipt| {
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
            };
            let lower_raw =
                |name, limits| lower_body(receipt, module, &declaration(name).id, limits).unwrap();
            let lower = |name, limits| {
                lower_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let check = |name| lower(name, AnalysisLimits::default());
            let report = check("checked");
            let mir = report
                .mir()
                .unwrap_or_else(|| panic!("checked: {:?}", report.completion()));
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Borrow { .. }
                            | Operation::CallRetainingPair { .. }
                            | Operation::Dereference(_)
                    )
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::Borrow { source: first, holder: first_stage, exclusive: false },
                Operation::Borrow { source: owner, exclusive: true, .. },
                Operation::Borrow { source: second, holder: second_stage, exclusive: false },
                Operation::CallRetainingPair { callee, destination: RetainedPlace::Local(dest), inputs: [a, b] },
                Operation::Dereference(read),
            ] if *callee == &declaration("keep").id && first.root.span.bytes() == b"first: bool" && second.root.span.bytes() == b"second: bool"
                && owner.root.span.bytes() == b"out" && dest.root.node == owner.root.node && dest.root.node == read.root.node
                && a.root.node == first_stage.root.node && b.root.node == second_stage.root.node),
                "{route:?}"
            );
            let relay = check("relay");
            let mir = relay
                .mir()
                .expect("forwarded destination stays in caller storage");
            assert!(linear(mir, mir.entry).iter().any(|op| matches!(op,
                Operation::CallRetainingPair { callee, destination: RetainedPlace::ThroughParameter(dest), inputs: [first, second] }
                if *callee == &declaration("keep").id && dest.root.span.bytes() == b"out: &mut &bool"
                    && first.root.span.bytes() == b"first" && second.root.span.bytes() == b"second")));
            let alias = check("viaAlias");
            let mir = alias
                .mir()
                .expect("the destination in the last formal resolves to its exact local target");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Reborrow { .. }
                            | Operation::CallRetainingPair { .. }
                            | Operation::Dereference(_)
                    )
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::Reborrow { parent, exclusive: true, .. },
                Operation::CallRetainingPair { callee, destination: RetainedPlace::ThroughAlias { descriptor, target }, inputs: [first, second] },
                Operation::Dereference(read),
            ] if *callee == &declaration("atEnd").id && parent.root.node == descriptor.root.node
                && descriptor.root.span.bytes() == b"access" && target.root.span.bytes() == b"out" && read.root.node == target.root.node
                && first.root.span.bytes() == b"&first" && second.root.span.bytes() == b"&second"),
                "{route:?}"
            );
            let shared = check("sharedView");
            assert_eq!(shared.completion(), Completion::SourceRejected);
            assert!(shared.mir().is_none());
            let [finding] = shared.findings() else {
                panic!("expected one exclusive-parent finding")
            };
            assert_eq!(finding.code(), "R0201");
            assert_eq!(finding.site.span.bytes(), b"*access");
            assert_eq!(finding.related.span.bytes(), b"&*access");
            let overwritten = check("overwrite");
            let mir = overwritten
                .mir()
                .expect("exact overwrite discharges both new sources");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::CallRetainingPair { .. }
                            | Operation::Install { .. }
                            | Operation::Dereference(_)
                    )
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::CallRetainingPair { destination: RetainedPlace::Local(dest), .. },
                Operation::Install { target, .. }, Operation::Dereference(read),
            ] if target.root.node == dest.root.node && read.root.node == dest.root.node),
                "{route:?}"
            );
            for (name, code, related) in [
                ("expiredFirst", "R0203", "&first"),
                ("expiredSecond", "R0203", "&second"),
                ("expiredOld", "R0203", "&old"),
                ("localEscape", "R0202", "&second"),
                ("reachedBad", "R0202", "&local"),
            ] {
                let report = check(name);
                assert_eq!(report.completion(), Completion::SourceRejected, "{name}");
                assert!(report.mir().is_none());
                let [finding] = report.findings() else {
                    panic!("{name}: expected exactly one finding")
                };
                assert_eq!(finding.code(), code, "{name}");
                assert_eq!(finding.related.span.bytes(), related.as_bytes(), "{name}");
            }
            for (name, site) in [
                (
                    "unsupportedExclusiveType",
                    "wrongExclusive(first, slot, second)",
                ),
                ("unsupportedType", "wrong(first, slot, second)"),
                ("unsupportedDestinations", "second"),
            ] {
                let report = check(name);
                assert_eq!(report.completion(), Completion::Incomplete, "{name}");
                assert!(report.mir().is_none());
                assert_eq!(
                    report.blocked_at().unwrap().span.bytes(),
                    site.as_bytes(),
                    "{name}"
                );
            }
            let limits = AnalysisLimits {
                max_work: report.statistics().work,
                max_entries: report.statistics().entries,
                ..AnalysisLimits::default()
            };
            let piped = check("pipedShared");
            let mir = piped
                .mir()
                .expect("two compatible shared sources can also be piped");
            assert!(linear(mir, mir.entry).iter().any(|op| matches!(op,
                Operation::CallRetainingPair { callee, destination: RetainedPlace::ThroughParameter(dest), inputs: [first, second] }
                if *callee == &declaration("keep").id && dest.root.span.bytes() == b"slot: &mut &bool"
                    && first.root.span.bytes() == b"first" && second.root.span.bytes() == b"second")));
            assert!(lower("checked", limits).mir().is_some());
            for short in [
                AnalysisLimits {
                    max_work: limits.max_work - 1,
                    ..limits
                },
                AnalysisLimits {
                    max_entries: limits.max_entries - 1,
                    ..limits
                },
            ] {
                let limited = lower_raw("checked", short);
                crate::limit::assert_body_limit(&limited);
            }
        },
    );
}

#[test]
fn paired_retention_keeps_both_exclusive_source_restrictions() {
    probe(
        "retained::paired_retention_keeps_both_exclusive_source_restrictions",
        r#"
            function stash(first: &mut bool, out: &mut &bool, second: &mut bool): void { *out = &*first; }
            function mixed(first: &bool, out: &mut &bool, second: &mut bool): void { *out = &*second; }
            function forward(first: &mut bool, out: &mut &bool, second: &mut bool): void {
                stash(first, out, second);
            }
            function forwardMixed(first: &bool, out: &mut &bool, second: &mut bool): void {
                mixed(first, out, second);
            }
            function resumes(seed: &bool, first: &mut bool, second: &mut bool): bool {
                let mut out = seed;
                stash(first, &mut out, second);
                let snapshot = *out;
                let one = *first;
                let two = *second;
                return snapshot;
            }
            function blockedFirst(seed: &bool, first: &mut bool, second: &mut bool): bool {
                let mut out = seed;
                stash(first, &mut out, second);
                let early = *first;
                return *out;
            }
            function blockedSecond(seed: &bool, first: &mut bool, second: &mut bool): bool {
                let mut out = seed;
                stash(first, &mut out, second);
                let early = *second;
                return *out;
            }
            function same(seed: &bool, input: &mut bool): void {
                let mut out = seed;
                stash(input, &mut out, (input));
            }
            function mixedOverlap(seed: &bool, input: &mut bool): void {
                let mut out = seed;
                mixed(&*input, &mut out, input);
            }
            function overwritten(seed: &bool, first: &mut bool, second: &mut bool): bool {
                let mut out = seed;
                stash(first, &mut out, second);
                out = seed;
                let one = *first;
                let two = *second;
                return *out;
            }
            function escapes(first: &mut bool, out: &mut &bool): void {
                let mut second = true;
                stash(first, out, &mut second);
            }
            function bad(first: &mut bool, out: &mut &bool, second: &mut bool): void {
                let mut local = true;
                *out = &local;
            }
            function reachesBad(first: &mut bool, out: &mut &bool, second: &mut bool): void { bad(first, out, second); }
        "#,
        |_, module, receipt| {
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
            };
            let lower_raw =
                |name, limits| lower_body(receipt, module, &declaration(name).id, limits).unwrap();
            let lower = |name, limits| {
                lower_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let check = |name| lower(name, AnalysisLimits::default());
            let forwarded = check("forward");
            let mir = forwarded
                .mir()
                .unwrap_or_else(|| panic!("forward: {:?}", forwarded.completion()));
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Reborrow { .. } | Operation::CallRetainingPair { .. }
                    )
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::Reborrow { parent: first, holder: first_stage, exclusive: true },
                Operation::Reborrow { parent: out, exclusive: true, .. },
                Operation::Reborrow { parent: second, holder: second_stage, exclusive: true },
                Operation::CallRetainingPair { callee, destination: RetainedPlace::ThroughParameter(dest), inputs: [a, b] },
            ] if *callee == &declaration("stash").id && first.root.span.bytes() == b"first: &mut bool"
                && second.root.span.bytes() == b"second: &mut bool" && out.root.span.bytes() == b"out: &mut &bool"
                && dest.root.node == out.root.node && a.root.node == first_stage.root.node && b.root.node == second_stage.root.node),
                "{route:?}"
            );
            let mixed = check("forwardMixed");
            let mir = mixed
                .mir()
                .expect("both shared and exclusive formals can feed the same destination");
            assert!(linear(mir, mir.entry).iter().any(|op| matches!(op,
                Operation::CallRetainingPair { callee, destination: RetainedPlace::ThroughParameter(dest), inputs: [a, b] }
                if *callee == &declaration("mixed").id && dest.root.span.bytes() == b"out: &mut &bool"
                    && a.root.span.bytes() == b"first" && b.root.span.bytes() == b"second")));
            let resumed = check("resumes");
            let mir = resumed
                .mir()
                .expect("both sources resume after the destination's last use");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::CallRetainingPair { .. } | Operation::Dereference(_)
                    )
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::CallRetainingPair { destination: RetainedPlace::Local(dest), .. },
                Operation::Dereference(last), Operation::Dereference(first), Operation::Dereference(second),
            ] if dest.root.node == last.root.node && first.root.span.bytes() == b"first: &mut bool" && second.root.span.bytes() == b"second: &mut bool"),
                "{route:?}"
            );
            let overwritten = check("overwritten");
            let mir = overwritten
                .mir()
                .expect("exact overwrite releases both exclusive restrictions");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::CallRetainingPair { .. }
                            | Operation::Install { .. }
                            | Operation::Dereference(_)
                    )
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::CallRetainingPair { destination: RetainedPlace::Local(dest), .. }, Operation::Install { target, .. },
                Operation::Dereference(first), Operation::Dereference(second), Operation::Dereference(read),
            ] if dest.root.node == target.root.node && dest.root.node == read.root.node
                && first.root.span.bytes() == b"first: &mut bool" && second.root.span.bytes() == b"second: &mut bool"),
                "{route:?}"
            );
            for (name, code, site, related) in [
                ("blockedFirst", "R0201", "*first", "first"),
                ("blockedSecond", "R0201", "*second", "second"),
                ("same", "R0201", "(input)", "input"),
                ("mixedOverlap", "R0201", "input", "&*input"),
                (
                    "escapes",
                    "R0202",
                    "stash(first, out, &mut second)",
                    "&mut second",
                ),
                ("reachesBad", "R0202", "*out = &local;", "&local"),
            ] {
                let report = check(name);
                assert_eq!(report.completion(), Completion::SourceRejected, "{name}");
                assert!(report.mir().is_none());
                let [finding] = report.findings() else {
                    panic!("{name}: expected exactly one finding")
                };
                assert_eq!(finding.code(), code, "{name}");
                assert_eq!(finding.site.span.bytes(), site.as_bytes(), "{name}");
                assert_eq!(finding.related.span.bytes(), related.as_bytes(), "{name}");
            }
            let limits = AnalysisLimits {
                max_work: forwarded.statistics().work,
                max_entries: forwarded.statistics().entries,
                ..AnalysisLimits::default()
            };
            assert!(lower("forward", limits).mir().is_some());
            for short in [
                AnalysisLimits {
                    max_work: limits.max_work - 1,
                    ..limits
                },
                AnalysisLimits {
                    max_entries: limits.max_entries - 1,
                    ..limits
                },
            ] {
                let limited = lower_raw("forward", short);
                crate::limit::assert_body_limit(&limited);
            }
        },
    );
}

#[test]
fn paired_retention_pipes_keep_formal_roles_and_input_first() {
    probe(
        "retained::paired_retention_pipes_keep_formal_roles_and_input_first",
        r#"
            function stash(first: &mut bool, out: &mut &bool, second: &mut bool): void { *out = &*first; }
            function forward(first: &mut bool, out: &mut &bool, second: &mut bool): void {
                second |> stash(first, out, _);
            }
            function destination(seed: &bool, first: &mut bool, second: &mut bool): bool {
                let mut out = seed;
                &mut out |> stash(first, _, second);
                return *out;
            }
            function conflict(seed: &bool, input: &mut bool): void {
                let mut out = seed;
                input |> stash((input), &mut out, _);
            }
            function keepsCopy(seed: &bool, first: &mut bool, second: &mut bool): bool {
                let mut out = seed;
                second |> stash(first, &mut out, _);
                let saved = out;
                out = seed;
                let early = *second;
                return *saved;
            }
            function overwritten(seed: &bool, first: &mut bool, second: &mut bool): bool {
                let mut out = seed;
                second |> stash(first, &mut out, _);
                out = seed;
                let after = *second;
                return *out;
            }
            function expires(seed: &bool, first: &mut bool): bool {
                let mut out = seed;
                { let mut inner = true; &mut inner |> stash(first, &mut out, _); }
                return *out;
            }
            function bad(first: &mut bool, out: &mut &bool, second: &mut bool): void {
                let local = true;
                *out = &local;
            }
            function reachedBad(first: &mut bool, out: &mut &bool, second: &mut bool): void {
                second |> bad(first, out, _);
            }
            function nested(value: [[bool, bool], bool], out: &mut &bool, source: &bool): void { *out = source; }
            function unsupportedNested(out: &mut &bool, source: &bool): void {
                source |> nested([[true, false], true], out, _);
            }
            function extra(first: &bool, out: &mut &bool, second: &bool, fourth: &bool): void { *out = first; }
            function unsupportedArity(first: &bool, out: &mut &bool, second: &bool, fourth: &bool): void {
                fourth |> extra(first, out, second, _);
            }
        "#,
        |_, module, receipt| {
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
            };
            let lower_raw =
                |name, limits| lower_body(receipt, module, &declaration(name).id, limits).unwrap();
            let lower = |name, limits| {
                lower_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let check = |name| lower(name, AnalysisLimits::default());
            let forwarded = check("forward");
            let mir = forwarded
                .mir()
                .unwrap_or_else(|| panic!("forward: {:?}", forwarded.completion()));
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Reborrow { .. } | Operation::CallRetainingPair { .. }
                    )
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::Reborrow { parent: second, holder: second_stage, exclusive: true },
                Operation::Reborrow { parent: first, holder: first_stage, exclusive: true },
                Operation::Reborrow { parent: out, exclusive: true, .. },
                Operation::CallRetainingPair { callee, destination: RetainedPlace::ThroughParameter(dest), inputs: [a, b] },
            ] if *callee == &declaration("stash").id && first.root.span.bytes() == b"first: &mut bool"
                && second.root.span.bytes() == b"second: &mut bool" && out.root.span.bytes() == b"out: &mut &bool"
                && dest.root.node == out.root.node && a.root.node == first_stage.root.node && b.root.node == second_stage.root.node),
                "{route:?}"
            );
            let dest = check("destination");
            let mir = dest
                .mir()
                .expect("the destination can evaluate first without becoming a source");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Borrow { .. }
                            | Operation::Reborrow { .. }
                            | Operation::CallRetainingPair { .. }
                            | Operation::Dereference(_)
                    )
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::Borrow { source: out, exclusive: true, .. },
                Operation::Reborrow { parent: first, holder: first_stage, exclusive: true },
                Operation::Reborrow { parent: second, holder: second_stage, exclusive: true },
                Operation::CallRetainingPair { callee, destination: RetainedPlace::Local(dest), inputs: [a, b] },
                Operation::Dereference(read),
            ] if *callee == &declaration("stash").id && out.root.span.bytes() == b"out" && dest.root.node == out.root.node && read.root.node == out.root.node
                && first.root.span.bytes() == b"first: &mut bool" && second.root.span.bytes() == b"second: &mut bool"
                && a.root.node == first_stage.root.node && b.root.node == second_stage.root.node),
                "{route:?}"
            );
            let overwritten = check("overwritten");
            let mir = overwritten
                .mir()
                .expect("without a surviving copy, overwrite releases the piped source");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::CallRetainingPair { .. }
                            | Operation::Install { .. }
                            | Operation::Dereference(_)
                    )
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::CallRetainingPair { destination: RetainedPlace::Local(dest), .. },
                Operation::Install { target, .. }, Operation::Dereference(second), Operation::Dereference(read),
            ] if dest.root.node == target.root.node && dest.root.node == read.root.node
                && second.root.span.bytes() == b"second: &mut bool"),
                "{route:?}"
            );
            for (name, code, related) in [
                ("conflict", "R0201", "input"),
                ("keepsCopy", "R0201", "second"),
                ("expires", "R0203", "&mut inner"),
                ("reachedBad", "R0202", "&local"),
            ] {
                let report = check(name);
                assert_eq!(report.completion(), Completion::SourceRejected, "{name}");
                assert!(report.mir().is_none());
                let [finding] = report.findings() else {
                    panic!("{name}: expected exactly one finding")
                };
                assert_eq!(finding.code(), code, "{name}");
                assert_eq!(finding.related.span.bytes(), related.as_bytes(), "{name}");
                if name == "conflict" {
                    assert_eq!(finding.site.span.bytes(), b"(input)");
                }
                if name == "keepsCopy" {
                    assert_eq!(finding.site.span.bytes(), b"*second");
                }
            }
            for (name, site) in [
                (
                    "unsupportedNested",
                    "source |> nested([[true, false], true], out, _)",
                ),
                ("unsupportedArity", "fourth |> extra(first, out, second, _)"),
            ] {
                let report = check(name);
                assert_eq!(report.completion(), Completion::Incomplete, "{name}");
                assert!(report.mir().is_none());
                assert_eq!(
                    report.blocked_at().unwrap().span.bytes(),
                    site.as_bytes(),
                    "{name}"
                );
            }
            let limits = AnalysisLimits {
                max_work: forwarded.statistics().work,
                max_entries: forwarded.statistics().entries,
                ..AnalysisLimits::default()
            };
            assert!(lower("forward", limits).mir().is_some());
            for short in [
                AnalysisLimits {
                    max_work: limits.max_work - 1,
                    ..limits
                },
                AnalysisLimits {
                    max_entries: limits.max_entries - 1,
                    ..limits
                },
            ] {
                let limited = lower_raw("forward", short);
                crate::limit::assert_body_limit(&limited);
            }
        },
    );
}

#[test]
fn forwarding_reborrows_the_descriptor_and_keeps_its_contents() {
    probe(
        "retained::forwarding_reborrows_the_descriptor_and_keeps_its_contents",
        r#"
            function remember(slot: &mut &bool, input: &bool): void {
                let old = *slot;
                *slot = input;
            }
            function savedCopy(slot: &mut &bool, input: &bool): &bool {
                let flag = true;
                *slot = &flag;
                let old = *slot;
                *slot = input;
                return old;
            }
            function relay(slot: &mut &bool, input: &bool): void {
                remember((slot), input);
                *slot = input;
            }
            function readsIncoming(slot: &mut &bool, input: &bool): &bool {
                let old = *slot;
                *slot = input;
                return old;
            }
            function suspended(slot: &mut &bool, input: &bool): void {
                remember(slot, *slot);
            }
            function relayRestored(slot: &mut &bool, input: &bool): void {
                { let flag = true; relay(slot, &flag); *slot = input; }
            }
            function caller(seed: &bool, flag: bool): bool {
                let mut out = seed;
                relay(&mut out, &flag);
                return *out;
            }
            function callerExpires(seed: &bool): bool {
                let mut out = seed;
                { let flag = true; relay(&mut out, &flag); }
                return *out;
            }
            function escapesThroughRelay(slot: &mut &bool, input: &bool): void {
                let flag = true;
                relay(slot, &flag);
            }
            function expiresBeforeOverwrite(slot: &mut &bool, input: &bool): void {
                { let flag = true; relay(slot, &flag); }
                *slot = input;
            }
            function preservesOld(slot: &mut &bool, input: &bool): void {
                { let old = true; *slot = &old; relay(slot, input); }
            }
            function movedDescriptor(slot: &mut &bool, input: &bool): void {
                let moved = slot;
                relay(slot, input);
            }
            function storesIncomingReborrow(slot: &mut &bool, src: &mut bool): void {
                *slot = &*src;
            }
            function forwardsIncomingReborrow(slot: &mut &bool, src: &mut bool): void {
                relay(slot, &*src);
            }
            function broaderContract(slot: &mut &bool, src: &mut bool, extra: bool): void {
                *slot = &*src;
            }
            function broaderMoved(slot: &mut &bool, src: &mut bool, choose: bool): void {
                let access = slot;
                if (choose) { let holder = src; *access = &*holder; }
            }
            function scalar(flag: &mut bool): bool { return *flag; }
            function broaderCaller(seed: &bool): bool {
                let mut flag = true;
                let mut marker = false;
                let access = &mut flag;
                let mut out = seed;
                broaderContract(&mut out, access, scalar(&mut marker));
                marker = true;
                let snapshot = *out;
                let after = *access;
                return snapshot;
            }
            function broaderLocal(slot: &mut &bool, src: &mut bool, extra: bool): void {
                let local = true;
                *slot = &local;
            }
            function broaderLocalEarly(slot: &mut &bool, src: &mut bool, extra: bool): void {
                let mut local = true;
                let holder = &mut local;
                if (extra) { *slot = &*holder; return; }
                *slot = &*src;
            }
            function forwardLocal(slot: &mut &bool, stable: &bool, extra: bool): void {
                let access = slot;
                let mut local = true;
                broaderContract(access, &mut local, extra);
                return;
            }
            function forwardRepaired(slot: &mut &bool, stable: &bool, extra: bool): void {
                let access = slot;
                let mut local = true;
                broaderContract(access, &mut local, extra);
                *access = stable;
                return;
            }
            function broaderReachesBad(seed: &bool): bool {
                let mut flag = true;
                let mut out = seed;
                broaderLocalEarly(&mut out, &mut flag, false);
                return *out;
            }
            function forwardsLocalReborrow(slot: &mut &bool, input: &bool): void {
                let mut local = true;
                let src = &mut local;
                relay(slot, &*src);
            }
            function rejectedCaller(seed: &bool): bool {
                let mut out = seed;
                escapesThroughRelay(&mut out, seed);
                return *out;
            }
        "#,
        |_, module, receipt| {
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
            };
            let check_raw =
                |name, limits| lower_body(receipt, module, &declaration(name).id, limits).unwrap();
            let check = |name, limits| {
                check_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let lower = |name| check(name, AnalysisLimits::default());
            let remember = lower("remember");
            let remember_mir = remember
                .mir()
                .unwrap_or_else(|| panic!("remember: {:?}", remember.completion()));
            let reads_and_writes: Vec<_> = linear(remember_mir, remember_mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::CopyThrough { .. } | Operation::InstallThrough { .. }
                    )
                })
                .collect();
            assert!(matches!(reads_and_writes.as_slice(), [
                Operation::CopyThrough { descriptor: from, into: Some(old) },
                Operation::InstallThrough { descriptor: into, .. },
            ] if from.root.node == into.root.node && old.root.span.bytes() == b"old"));
            let saved = lower("savedCopy");
            assert_eq!(saved.completion(), Completion::SourceRejected);
            assert!(saved.mir().is_none());
            let [finding] = saved.findings() else {
                panic!("expected the copied local backing to escape")
            };
            assert_eq!(finding.code(), "R0202");
            assert_eq!(finding.site.span.bytes(), b"return old;");

            let incoming = lower("readsIncoming");
            let mir = incoming
                .mir()
                .expect("a copied caller-backed descriptor can be returned");
            assert!(
                linear(mir, mir.entry)
                    .iter()
                    .any(|op| matches!(op, Operation::Export(_)))
            );

            let relay = lower("relay");
            let mir = relay
                .mir()
                .unwrap_or_else(|| panic!("relay: {:?}", relay.completion()));
            let steps: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Reborrow { .. }
                            | Operation::CallRetaining { .. }
                            | Operation::InstallThrough { .. }
                    )
                })
                .collect();
            let [
                Operation::Reborrow {
                    parent,
                    exclusive: true,
                    ..
                },
                Operation::CallRetaining {
                    callee,
                    destination: RetainedPlace::ThroughParameter(destination),
                    input,
                },
                Operation::InstallThrough { descriptor, .. },
            ] = steps.as_slice()
            else {
                panic!("expected reborrow, retained call and resumed write: {steps:?}")
            };
            assert_eq!(*callee, &declaration("remember").id);
            assert_eq!(parent.root.span.bytes(), b"slot: &mut &bool");
            assert_eq!(parent.root.node, destination.root.node);
            assert_eq!(parent.root.node, descriptor.root.node);
            assert_eq!(input.root.span.bytes(), b"input");

            let caller = lower("caller");
            let mir = caller
                .mir()
                .expect("both the relay and its reached callee check");
            assert!(
                linear(mir, mir.entry).iter().any(|op| matches!(op,
                Operation::CallRetaining { callee, destination: RetainedPlace::Local(destination), .. }
                if *callee == &declaration("relay").id && destination.root.span.bytes() == b"out"))
            );
            let restored = lower("relayRestored");
            let mir = restored
                .mir()
                .expect("a resumed exact write can remove the retained source");
            assert!(
                matches!(writes_on_path(mir).as_slice(), [(_, input)] if input.root.span.bytes() == b"input")
            );

            for (name, code, cause) in [
                ("callerExpires", "R0203", b"&flag".as_slice()),
                ("suspended", "R0201", b"slot".as_slice()),
                ("escapesThroughRelay", "R0202", b"&flag".as_slice()),
                ("expiresBeforeOverwrite", "R0203", b"&flag".as_slice()),
                ("preservesOld", "R0203", b"&old".as_slice()),
                ("movedDescriptor", "R0200", b"slot".as_slice()),
                ("rejectedCaller", "R0202", b"&flag".as_slice()),
            ] {
                let report = lower(name);
                assert_eq!(report.completion(), Completion::SourceRejected, "{name}");
                assert!(report.mir().is_none());
                let [finding] = report.findings() else {
                    panic!("{name}: expected one finding")
                };
                assert_eq!(finding.code(), code, "{name}");
                assert_eq!(finding.related.span.bytes(), cause, "{name}");
                if code == "R0202" {
                    assert_eq!(finding.site.span.bytes(), b"relay(slot, &flag)");
                }
            }
            let local = lower("forwardsLocalReborrow");
            assert_eq!(local.completion(), Completion::SourceRejected);
            assert!(local.mir().is_none());
            let [finding] = local.findings() else {
                panic!("expected a local backing escape")
            };
            assert_eq!(finding.code(), "R0202");
            assert_eq!(finding.site.span.bytes(), b"relay(slot, &*src)");
            assert_eq!(finding.related.span.bytes(), b"&mut local");

            for name in ["storesIncomingReborrow", "forwardsIncomingReborrow"] {
                let report = lower(name);
                assert_eq!(report.completion(), Completion::Checked, "{name}");
                assert!(report.mir().is_some(), "{name}");
            }
            let broader = lower("broaderContract");
            let mir = require_mir(&broader, "broaderContract");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Reborrow { .. } | Operation::InstallThrough { .. }
                    )
                })
                .collect();
            assert!(matches!(route.as_slice(), [
                Operation::Reborrow { parent: src, holder, exclusive: false },
                Operation::InstallThrough { descriptor: slot, incoming },
            ] if src.root.span.bytes() == b"src: &mut bool" && slot.root.span.bytes() == b"slot: &mut &bool"
                && holder.root.node == incoming.root.node));

            let moved = lower("broaderMoved");
            let mir = require_mir(&moved, "broaderMoved");
            let prefix = straight_blocks(mir, mir.entry);
            let (Terminator::Branch { yes, no } | Terminator::BranchOn { yes, no, .. }) =
                prefix.last().unwrap().terminator
            else {
                panic!("expected both normal exits")
            };
            let [access] = prefix
                .iter()
                .filter_map(|block| match block.operation {
                    Operation::Move {
                        from,
                        into: Some(access),
                    } if from.root.span.bytes() == b"slot: &mut &bool" => Some(access),
                    _ => None,
                })
                .collect::<Vec<_>>()[..]
            else {
                panic!("expected a moved destination descriptor")
            };
            let stored: Vec<_> = linear(mir, yes)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Move { .. }
                            | Operation::Reborrow { .. }
                            | Operation::InstallThrough { .. }
                    )
                })
                .collect();
            assert!(matches!(stored.as_slice(), [
                Operation::Move { from: src, into: Some(moved) },
                Operation::Reborrow { parent, holder, exclusive: false },
                Operation::InstallThrough { descriptor, incoming },
            ] if src.root.span.bytes() == b"src: &mut bool" && parent.root.node == moved.root.node
                && descriptor.root.node == access.root.node && holder.root.node == incoming.root.node));
            assert!(
                !linear(mir, no)
                    .iter()
                    .any(|op| matches!(op, Operation::InstallThrough { .. }))
            );

            for (name, site, related) in [
                ("broaderLocal", "*slot = &local;", "&local"),
                ("broaderLocalEarly", "*slot = &*holder;", "&mut local"),
                ("broaderReachesBad", "*slot = &*holder;", "&mut local"),
                (
                    "forwardLocal",
                    "broaderContract(access, &mut local, extra)",
                    "&mut local",
                ),
            ] {
                let report = lower(name);
                assert_eq!(report.completion(), Completion::SourceRejected, "{name}");
                assert!(report.mir().is_none(), "{name}");
                let [finding] = report.findings() else {
                    panic!("{name}: expected one escape")
                };
                assert_eq!(finding.code(), "R0202", "{name}");
                assert_eq!(finding.site.span.bytes(), site.as_bytes(), "{name}");
                assert_eq!(finding.related.span.bytes(), related.as_bytes(), "{name}");
            }

            let repaired = lower("forwardRepaired");
            let mir = require_mir(&repaired, "forwardRepaired");
            let effects: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::CallRetainingWithBool { .. } | Operation::InstallThrough { .. }
                    )
                })
                .collect();
            assert!(matches!(effects.as_slice(), [
                Operation::CallRetainingWithBool { callee, destination: RetainedPlace::ThroughParameterAlias { descriptor: alias, parameter }, .. },
                Operation::InstallThrough { descriptor, incoming },
            ] if *callee == &declaration("broaderContract").id && parameter.root.span.bytes() == b"slot: &mut &bool"
                && alias.root.span.bytes() == b"access" && alias.root.node == descriptor.root.node
                && incoming.root.span.bytes() == b"stable"));
            let reached = lower("broaderCaller");
            let mir = require_mir(&reached, "broaderCaller");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| match op {
                    Operation::Borrow { source, .. } => {
                        matches!(source.root.span.bytes(), b"out" | b"marker")
                    }
                    Operation::Reborrow { .. }
                    | Operation::Call { .. }
                    | Operation::CallRetainingWithBool { .. }
                    | Operation::Install { .. }
                    | Operation::Dereference(_) => true,
                    _ => false,
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::Borrow { source: out, holder: destination_stage, exclusive: true },
                Operation::Reborrow { parent, holder: source_stage, exclusive: true },
                Operation::Borrow { source: marker, exclusive: true, .. },
                Operation::Call { callee: scalar, .. },
                Operation::CallRetainingWithBool { callee, destination: RetainedPlace::Local(destination), arguments, input, second_input: None },
                Operation::Install { target, .. },
                Operation::Dereference(view),
                Operation::Dereference(resumed),
            ] if *scalar == &declaration("scalar").id && *callee == &declaration("broaderContract").id
                && out.root.span.bytes() == b"out" && [destination, view].iter().all(|place| place.root.node == out.root.node)
                && marker.root.span.bytes() == b"marker" && target.root.node == marker.root.node
                && parent.root.span.bytes() == b"access" && resumed.root.node == parent.root.node
                && input.root.node == source_stage.root.node && matches!(arguments.as_slice(), [dest, src, flag]
                    if dest.root.node == destination_stage.root.node && src.root.node == source_stage.root.node
                    && flag.root.span.bytes() == b"scalar(&mut marker)")),
                "{route:?}"
            );

            for (name, report) in [("caller", caller), ("broaderCaller", reached)] {
                assert_retained_call_limits(&report, |limits| check_raw(name, limits));
            }
        },
    );
}

#[test]
fn scalar_stages_do_not_narrow_or_extend_retained_backing() {
    probe(
        "retained::scalar_stages_do_not_narrow_or_extend_retained_backing",
        r#"
            function scalar(flag: &mut bool): bool { return *flag; }
            function pair(first: &mut bool, choose: bool, slot: &mut &bool, second: &mut bool): void {
                if (choose) { *slot = &*first; return; }
            }
            function piped(seed: &bool, unused: &mut bool): bool {
                let mut flag = true;
                let mut marker = false;
                let access = &mut flag;
                let mut out = seed;
                scalar(&mut marker) |> pair(access, _, &mut out, unused);
                marker = true;
                let snapshot = *out;
                let resumed = *unused;
                return snapshot;
            }
            function forwarded(slot: &mut &bool, first: &mut bool, second: &mut bool, choose: bool): void {
                let out = slot;
                pair(first, choose, out, (second));
            }
            function keepsUnused(seed: &bool, first: &mut bool, unused: &mut bool): bool {
                let mut out = seed;
                pair(first, false, &mut out, unused);
                let early = *unused;
                return *out;
            }
            function keepsOld(first: &mut bool, unused: &mut bool): bool {
                let mut old = true;
                let prior = &mut old;
                let mut out = &*prior;
                pair(first, true, &mut out, unused);
                let early = *prior;
                return *out;
            }
            function overlap(slot: &mut &bool, first: &mut bool, unused: &mut bool): void {
                pair(first, scalar(first), slot, unused);
            }
            function unproved(slot: &mut &bool, src: &mut bool, one: bool, two: bool): void {
                *slot = &*src;
            }
            function reachesUnproved(slot: &mut &bool, src: &mut bool): void {
                unproved(slot, src, false, true);
            }
        "#,
        |_, module, receipt| {
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
            };
            let check_raw =
                |name, limits| lower_body(receipt, module, &declaration(name).id, limits).unwrap();
            let check = |name, limits| {
                check_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let lower = |name| check(name, AnalysisLimits::default());
            let pair = lower("pair");
            let mir = require_mir(&pair, "pair");
            let (returned, fallthrough) = branch_targets(mir);
            assert!(
                matches!(linear(mir, returned).into_iter().filter(|op| matches!(op, Operation::InstallThrough { .. })).collect::<Vec<_>>().as_slice(), [
                Operation::InstallThrough { descriptor, incoming },
            ] if descriptor.root.span.bytes() == b"slot: &mut &bool" && incoming.root.span.bytes() == b"&*first")
            );
            assert!(
                !linear(mir, fallthrough)
                    .iter()
                    .any(|op| matches!(op, Operation::InstallThrough { .. }))
            );

            let piped = lower("piped");
            assert_retained_call_limits(&piped, |limits| check_raw("piped", limits));
            let mir = require_mir(&piped, "piped");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| match op {
                    Operation::Borrow { source, .. } => {
                        matches!(source.root.span.bytes(), b"marker" | b"out")
                    }
                    Operation::Call { .. }
                    | Operation::Reborrow { .. }
                    | Operation::CallRetainingWithBool { .. } => true,
                    _ => false,
                })
                .collect();
            assert!(
                matches!(route.as_slice(), [
                Operation::Borrow { source: marker, exclusive: true, .. },
                Operation::Call { callee: scalar, .. },
                Operation::Reborrow { parent: first, holder: first_stage, exclusive: true },
                Operation::Borrow { source: out, holder: out_stage, exclusive: true },
                Operation::Reborrow { parent: second, holder: second_stage, exclusive: true },
                Operation::CallRetainingWithBool { callee, destination: RetainedPlace::Local(slot), arguments, input, second_input: Some(retained_second) },
            ] if marker.root.span.bytes() == b"marker" && *scalar == &declaration("scalar").id
                && first.root.span.bytes() == b"access" && second.root.span.bytes() == b"unused: &mut bool"
                && *callee == &declaration("pair").id && out.root.span.bytes() == b"out" && slot.root.node == out.root.node
                && input.root.node == first_stage.root.node && retained_second.root.node == second_stage.root.node
                && matches!(arguments.as_slice(), [a, b, c, d] if a.root.node == first_stage.root.node
                    && b.root.span.bytes() == b"scalar(&mut marker)" && c.root.node == out_stage.root.node
                    && d.root.node == second_stage.root.node)),
                "{route:?}"
            );

            let forwarded = lower("forwarded");
            let mir = require_mir(&forwarded, "forwarded");
            assert!(
                matches!(linear(mir, mir.entry).into_iter().filter(|op| matches!(op, Operation::CallRetainingWithBool { .. })).collect::<Vec<_>>().as_slice(), [
                Operation::CallRetainingWithBool { destination: RetainedPlace::ThroughParameterAlias { descriptor, parameter }, arguments, .. },
            ] if descriptor.root.span.bytes() == b"out" && parameter.root.span.bytes() == b"slot: &mut &bool"
                && arguments[3].root.span.bytes() == b"(second)")
            );

            for (name, site, related) in [
                ("keepsUnused", "*unused", "unused"),
                ("keepsOld", "*prior", "&*prior"),
                ("overlap", "first", "first"),
            ] {
                let report = lower(name);
                assert_eq!(report.completion(), Completion::SourceRejected, "{name}");
                assert!(report.mir().is_none(), "{name}");
                let [finding] = report.findings() else {
                    panic!("{name}: expected one access conflict")
                };
                assert_eq!(finding.code(), "R0201", "{name}");
                assert_eq!(finding.site.span.bytes(), site.as_bytes(), "{name}");
                assert_eq!(finding.related.span.bytes(), related.as_bytes(), "{name}");
                if name == "overlap" {
                    let call = module
                        .syntax
                        .nodes
                        .iter()
                        .find(|node| {
                            node.span.bytes() == b"pair(first, scalar(first), slot, unused)"
                        })
                        .unwrap();
                    assert_eq!(
                        finding.related.span.start(),
                        call.span.start() + b"pair(".len()
                    );
                    assert_eq!(
                        finding.site.span.start(),
                        call.span.start() + b"pair(first, scalar(".len()
                    );
                }
            }
            for (name, blocked) in [
                ("unproved", "*slot = &*src;"),
                ("reachesUnproved", "unproved(slot, src, false, true)"),
            ] {
                let report = lower(name);
                assert_eq!(report.completion(), Completion::Incomplete, "{name}");
                assert!(report.mir().is_none(), "{name}");
                assert_eq!(
                    report.blocked_at().unwrap().span.bytes(),
                    blocked.as_bytes(),
                    "{name}"
                );
            }
        },
    );
}

#[test]
fn direct_calls_retain_sources_in_named_record_fields() {
    probe(
        "retained::direct_calls_retain_sources_in_named_record_fields",
        r#"
            type Holder = { value: &bool; sibling: &bool; text: string; }
            function remember(slot: &mut &bool, input: &bool): void { *slot = input; }
            function valid(seed: &bool, flag: bool): bool {
                let mut holder = Holder { value: seed, sibling: seed, text: "tag" };
                remember(&mut holder.value, &flag);
                let saved = holder.value;
                return *saved;
            }
            function readSibling(seed: &bool): bool {
                let mut holder = Holder { value: seed, sibling: seed, text: "tag" };
                remember(&mut holder.value, holder.sibling);
                let saved = holder.value;
                return *saved;
            }
            function expires(seed: &bool): bool {
                let mut holder = Holder { value: seed, sibling: seed, text: "tag" };
                { let flag = true; remember(&mut holder.value, &flag); }
                let saved = holder.value;
                return *saved;
            }
            function oldExpires(seed: &bool): bool {
                let mut holder = Holder { value: seed, sibling: seed, text: "tag" };
                { let old = true; holder.value = &old; remember(&mut holder.value, seed); }
                let saved = holder.value;
                return *saved;
            }
            function restored(seed: &bool): bool {
                let mut holder = Holder { value: seed, sibling: seed, text: "tag" };
                { let flag = true; remember(&mut holder.value, &flag); holder.value = seed; }
                let saved = holder.value;
                return *saved;
            }
            function copyExpires(seed: &bool): bool {
                let mut holder = Holder { value: seed, sibling: seed, text: "tag" };
                let mut saved = seed;
                {
                    let flag = true;
                    remember(&mut holder.value, &flag);
                    saved = holder.value;
                    holder.value = seed;
                }
                return *saved;
            }
            function blockedByWhole(seed: &bool): bool {
                let mut holder = Holder { value: seed, sibling: seed, text: "tag" };
                let whole = &holder;
                remember(&mut holder.value, seed);
                let _ = whole;
                return false;
            }
        "#,
        |_, module, receipt| {
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
            };
            let check_raw =
                |name, limits| lower_body(receipt, module, &declaration(name).id, limits).unwrap();
            let check = |name, limits| {
                check_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let lower = |name| check(name, AnalysisLimits::default());
            let role = &declaration("remember").id;
            let valid = lower("valid");
            assert!(valid.mir().is_some(), "valid: {:?}", valid.completion());
            for name in ["valid", "readSibling", "restored"] {
                let report = lower(name);
                let mir = report
                    .mir()
                    .unwrap_or_else(|| panic!("{name}: {:?}", report.completion()));
                let ops = linear(mir, mir.entry);
                let field = &field_named(module, "value").id;
                let (access, borrowed) = ops
                    .iter()
                    .enumerate()
                    .find_map(|(at, op)| match op {
                        Operation::Borrow {
                            source,
                            exclusive: true,
                            ..
                        } if source.field().is_some_and(|f| &f.id == field) => Some((at, source)),
                        _ => None,
                    })
                    .expect("exclusive field storage borrow");
                let (invoke, destination, input) = ops
                    .iter()
                    .enumerate()
                    .find_map(|(at, op)| match op {
                        Operation::CallRetaining {
                            callee,
                            destination: RetainedPlace::Local(destination),
                            input,
                        } if *callee == role => Some((at, destination, input)),
                        _ => None,
                    })
                    .expect("retention on the same field");
                assert_eq!(borrowed.root.node, destination.root.node);
                assert_eq!(destination.field().map(|f| &f.id), Some(field));
                assert!(access < invoke);
                let staged = ops[access + 1..invoke]
                    .iter()
                    .find_map(|op| match op {
                        Operation::Copy {
                            from,
                            into: Some(into),
                        } if name == "readSibling"
                            && from
                                .field()
                                .is_some_and(|f| f.id == field_named(module, "sibling").id) =>
                        {
                            Some(into)
                        }
                        Operation::Borrow {
                            holder,
                            exclusive: false,
                            ..
                        } if name != "readSibling" => Some(holder),
                        _ => None,
                    })
                    .expect("stage the shared input after the exclusive field borrow");
                assert_eq!(staged.root.node, input.root.node);
                assert!(
                    matches!(path_drops(mir, mir.entry).as_slice(), [Obligation::Drop(text)]
                    if text.field().is_some_and(|f| f.name.as_deref() == Some("text")))
                );
            }
            for (name, code, related) in [
                ("expires", "R0203", b"&flag".as_slice()),
                ("oldExpires", "R0203", b"&old".as_slice()),
                ("copyExpires", "R0203", b"&flag".as_slice()),
                ("blockedByWhole", "R0201", b"&holder".as_slice()),
            ] {
                let rejected = lower(name);
                assert_eq!(rejected.completion(), Completion::SourceRejected, "{name}");
                assert!(rejected.mir().is_none());
                let [finding] = rejected.findings() else {
                    panic!("{name}: expected ownership error")
                };
                assert_eq!(finding.code(), code);
                assert_eq!(finding.related.span.bytes(), related);
            }
            let limits = AnalysisLimits {
                max_work: valid.statistics().work,
                max_entries: valid.statistics().entries,
                ..AnalysisLimits::default()
            };
            assert!(check("valid", limits).mir().is_some());
            for short in [
                AnalysisLimits {
                    max_work: limits.max_work - 1,
                    ..limits
                },
                AnalysisLimits {
                    max_entries: limits.max_entries - 1,
                    ..limits
                },
            ] {
                let limited = check_raw("valid", short);
                crate::limit::assert_body_limit(&limited);
            }
        },
    );
}

#[test]
fn exclusive_aliases_retain_sources_in_the_proved_target() {
    probe(
        "retained::exclusive_aliases_retain_sources_in_the_proved_target",
        r#"
            type Holder = { value: &bool; text: string; }
            function remember(slot: &mut &bool, input: &bool): void { *slot = input; }
            function valid(seed: &bool, flag: bool): bool {
                let mut out = seed;
                let access = &mut out;
                let moved = access;
                remember(moved, &flag);
                return *out;
            }
            function field(seed: &bool, flag: bool): bool {
                let mut holder = Holder { value: seed, text: "tag" };
                let access = &mut holder.value;
                remember(access, &flag);
                let saved = holder.value;
                return *saved;
            }
            function expires(seed: &bool): bool {
                let mut out = seed;
                let access = &mut out;
                { let flag = true; remember(access, &flag); }
                return *out;
            }
            function moved(seed: &bool): bool {
                let mut out = seed;
                let access = &mut out;
                let moved = access;
                remember(access, seed);
                return *out;
            }
            function stillExclusive(seed: &bool): bool {
                let mut out = seed;
                let access = &mut out;
                remember(access, seed);
                let value = *out;
                remember(access, seed);
                return value;
            }
            function expiresAtTarget(seed: &bool): bool {
                let mut outer = seed;
                let mut access = &mut outer;
                { let mut inner = seed; access = &mut inner; }
                remember(access, seed);
                return false;
            }
            function expiresThroughAlias(seed: &bool): void {
                let mut out = seed;
                let access = &mut out;
                { let flag = true; remember(access, &flag); }
                remember(access, seed);
            }
            function readBool(value: &mut bool): bool { return *value; }
            function conflictsThroughAlias(seed: &bool): bool {
                let mut out = seed;
                let access = &mut out;
                let mut flag = true;
                remember(access, &flag);
                let value = readBool(&mut flag);
                remember(access, seed);
                return value;
            }
            function choosesTarget(seed: &bool, flag: bool, choose: bool): bool {
                let mut left = seed;
                let mut right = seed;
                let mut access = &mut left;
                if (choose) { access = &mut right; }
                remember(access, &flag);
                return *left;
            }
            function viewOfAlias(seed: &bool): bool {
                let mut out = seed;
                let access = &mut out;
                let mut flag = true;
                remember(access, &flag);
                let view = &access;
                let value = readBool(&mut flag);
                let _ = view;
                return value;
            }
        "#,
        |_, module, receipt| {
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| {
                        d.name.as_deref() == Some(name)
                            && d.id.kind == loader::DeclarationKind::Function
                    })
                    .unwrap()
            };
            let check_raw =
                |name, limits| lower_body(receipt, module, &declaration(name).id, limits).unwrap();
            let check = |name, limits| {
                check_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let lower = |name| check(name, AnalysisLimits::default());
            let role = &declaration("remember").id;
            let valid = lower("valid");
            for (name, descriptor_name, target_name) in [
                ("valid", b"moved".as_slice(), b"out".as_slice()),
                ("field", b"access".as_slice(), b"holder".as_slice()),
            ] {
                let report = lower(name);
                let mir = report
                    .mir()
                    .unwrap_or_else(|| panic!("{name}: {:?}", report.completion()));
                let events: Vec<_> = linear(mir, mir.entry)
                    .into_iter()
                    .filter(|op| {
                        matches!(
                            op,
                            Operation::Borrow { .. }
                                | Operation::Reborrow { .. }
                                | Operation::CallRetaining { .. }
                        )
                    })
                    .collect();
                let [
                    Operation::Borrow {
                        source: borrowed,
                        exclusive: true,
                        ..
                    },
                    Operation::Reborrow {
                        parent,
                        exclusive: true,
                        ..
                    },
                    Operation::Borrow {
                        holder: staged,
                        exclusive: false,
                        ..
                    },
                    Operation::CallRetaining {
                        callee,
                        destination: RetainedPlace::ThroughAlias { descriptor, target },
                        input,
                    },
                ] = events.as_slice()
                else {
                    panic!("expected exact borrow, reborrow and retained call: {events:?}")
                };
                assert_eq!(*callee, role);
                assert_eq!(parent.root.node, descriptor.root.node);
                assert_eq!(descriptor.root.span.bytes(), descriptor_name);
                assert_eq!(target.root.span.bytes(), target_name);
                assert_eq!(target.root.node, borrowed.root.node);
                assert_eq!(staged.root.node, input.root.node);
                if name == "field" {
                    let field = &field_named(module, "value").id;
                    assert_eq!(target.field().map(|f| &f.id), Some(field));
                    assert_eq!(borrowed.field().map(|f| &f.id), Some(field));
                    assert!(
                        matches!(path_drops(mir, mir.entry).as_slice(), [Obligation::Drop(text)]
                        if text.field().is_some_and(|f| f.name.as_deref() == Some("text")))
                    );
                } else {
                    assert!(target.projection.is_none());
                }
            }
            for (name, code, cause) in [
                ("expires", "R0203", b"&flag".as_slice()),
                ("moved", "R0200", b"access".as_slice()),
                ("stillExclusive", "R0201", b"&mut out".as_slice()),
                ("expiresAtTarget", "R0203", b"&mut inner".as_slice()),
                ("expiresThroughAlias", "R0203", b"&flag".as_slice()),
                ("conflictsThroughAlias", "R0201", b"&flag".as_slice()),
                ("viewOfAlias", "R0201", b"&flag".as_slice()),
            ] {
                let bad = lower(name);
                assert_eq!(bad.completion(), Completion::SourceRejected, "{name}");
                assert!(bad.mir().is_none());
                let [finding] = bad.findings() else {
                    panic!("{name}: expected one finding")
                };
                assert_eq!(finding.code(), code, "{name}");
                assert_eq!(finding.related.span.bytes(), cause, "{name}");
            }
            let chosen = lower("choosesTarget");
            let mir = chosen
                .mir()
                .expect("retain the exact target on each incoming path");
            let (yes, no) = branch_targets(mir);
            for (edge, expected) in [(yes, b"right".as_slice()), (no, b"left".as_slice())] {
                assert!(linear(mir, edge).iter().any(|op| matches!(op,
                    Operation::CallRetaining { callee, destination: RetainedPlace::ThroughAlias { target, .. }, .. }
                        if *callee == role && target.root.span.bytes() == expected)));
            }
            let limits = AnalysisLimits {
                max_work: valid.statistics().work,
                max_entries: valid.statistics().entries,
                ..AnalysisLimits::default()
            };
            assert!(check("valid", limits).mir().is_some());
            for short in [
                AnalysisLimits {
                    max_work: limits.max_work - 1,
                    ..limits
                },
                AnalysisLimits {
                    max_entries: limits.max_entries - 1,
                    ..limits
                },
            ] {
                let limited = check_raw("valid", short);
                crate::limit::assert_body_limit(&limited);
            }
        },
    );
}

#[test]
fn moved_incoming_access_keeps_the_original_caller_destination() {
    probe(
        "retained::moved_incoming_access_keeps_the_original_caller_destination",
        r#"
            function remember(slot: &mut &bool, input: &bool): void { *slot = input; }
            function relay(slot: &mut &bool, input: &bool): void {
                let access = slot;
                remember(access, input);
                let moved = access;
                remember(moved, input);
            }
            function valid(seed: &bool, flag: bool): bool {
                let mut out = seed;
                relay(&mut out, &flag);
                return *out;
            }
            function chooses(first: &mut &bool, second: &mut &bool, input: &bool, choose: bool): void {
                let mut access = first;
                if (choose) { access = second; }
                remember(access, input);
            }
            function callerExpires(seed: &bool): bool {
                let mut out = seed;
                { let flag = true; relay(&mut out, &flag); }
                return *out;
            }
            function wrongAccess(slot: &mut &bool, input: &bool): void {
                let access = slot;
                remember(slot, input);
            }
            function escape(slot: &mut &bool, input: &bool): void {
                let flag = true;
                let access = slot;
                remember(access, &flag);
            }
            function escapeAfterMove(slot: &mut &bool, input: &bool): void {
                let flag = true;
                *slot = &flag;
                let access = slot;
                remember(access, input);
            }
            function endsBeforeReturn(slot: &mut &bool, input: &bool): void {
                let access = slot;
                { let flag = true; remember(access, &flag); }
            }
            function stillExternal(slot: &mut &bool, input: &bool): void {
                let flag = true;
                { let access = slot; remember(access, &flag); }
            }
            function rejectedCaller(seed: &bool): void {
                let mut out = seed;
                escape(&mut out, seed);
            }
        "#,
        |_, module, receipt| {
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| {
                        d.name.as_deref() == Some(name)
                            && d.id.kind == loader::DeclarationKind::Function
                    })
                    .unwrap()
            };
            let check_raw =
                |name, limits| lower_body(receipt, module, &declaration(name).id, limits).unwrap();
            let check = |name, limits| {
                check_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let lower = |name| check(name, AnalysisLimits::default());
            let remember = &declaration("remember").id;
            let relay = lower("relay");
            let mir = relay
                .mir()
                .unwrap_or_else(|| panic!("relay: {:?}", relay.completion()));
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Move { .. }
                            | Operation::Copy { .. }
                            | Operation::Reborrow { .. }
                            | Operation::CallRetaining { .. }
                    )
                })
                .collect();
            let [
                Operation::Move {
                    from: original,
                    into: Some(access),
                },
                Operation::Reborrow {
                    parent: first_parent,
                    exclusive: true,
                    ..
                },
                Operation::Copy {
                    from: first_source,
                    into: Some(first_staged),
                },
                Operation::CallRetaining {
                    callee: first,
                    destination:
                        RetainedPlace::ThroughParameterAlias {
                            descriptor: first_desc,
                            parameter: first_param,
                        },
                    input: first_input,
                },
                Operation::Move {
                    from,
                    into: Some(moved),
                },
                Operation::Reborrow {
                    parent: next_parent,
                    exclusive: true,
                    ..
                },
                Operation::Copy {
                    from: next_source,
                    into: Some(next_staged),
                },
                Operation::CallRetaining {
                    callee: next,
                    destination:
                        RetainedPlace::ThroughParameterAlias {
                            descriptor: next_desc,
                            parameter: next_param,
                        },
                    input: next_input,
                },
            ] = route.as_slice()
            else {
                panic!("expected moves, reborrows and writes to original parameter: {route:?}")
            };
            assert_eq!(*first, remember);
            assert_eq!(*next, remember);
            assert_eq!(first_source.root.span.bytes(), b"input: &bool");
            assert_eq!(first_source.root.node, next_source.root.node);
            assert_eq!(first_input.root.node, first_staged.root.node);
            assert_eq!(next_input.root.node, next_staged.root.node);
            assert_eq!(original.root.span.bytes(), b"slot: &mut &bool");
            assert_eq!(original.root.node, first_param.root.node);
            assert_eq!(original.root.node, next_param.root.node);
            for place in [first_parent, first_desc, from] {
                assert_eq!(access.root.node, place.root.node);
            }
            for place in [next_parent, next_desc] {
                assert_eq!(moved.root.node, place.root.node);
            }
            let chosen = lower("chooses");
            let mir = chosen
                .mir()
                .expect("the exact destination is preserved on each path");
            let (yes, no) = branch_targets(mir);
            for (edge, expected) in [
                (yes, b"second: &mut &bool".as_slice()),
                (no, b"first: &mut &bool".as_slice()),
            ] {
                let calls: Vec<_> = linear(mir, edge)
                    .into_iter()
                    .filter(|op| matches!(op, Operation::CallRetaining { .. }))
                    .collect();
                assert!(matches!(calls.as_slice(), [
                    Operation::CallRetaining { callee, destination: RetainedPlace::ThroughParameterAlias { parameter, descriptor }, .. }
                ] if *callee == remember && parameter.root.span.bytes() == expected && descriptor.root.span.bytes() == b"access"));
            }
            let valid = lower("valid");
            let mir = valid
                .mir()
                .expect("the owner and both the relay and its reached callee check");
            assert!(linear(mir, mir.entry).iter().any(|op| matches!(op,
                Operation::CallRetaining { callee, destination: RetainedPlace::Local(place), .. }
                if *callee == &declaration("relay").id && place.root.span.bytes() == b"out")));

            for (name, code, related) in [
                ("callerExpires", "R0203", b"&flag".as_slice()),
                ("wrongAccess", "R0200", b"slot".as_slice()),
                ("escape", "R0202", b"&flag".as_slice()),
                ("escapeAfterMove", "R0202", b"&flag".as_slice()),
                ("endsBeforeReturn", "R0203", b"&flag".as_slice()),
                ("stillExternal", "R0202", b"&flag".as_slice()),
                ("rejectedCaller", "R0202", b"&flag".as_slice()),
            ] {
                let report = lower(name);
                assert_eq!(report.completion(), Completion::SourceRejected, "{name}");
                assert!(report.mir().is_none());
                let [finding] = report.findings() else {
                    panic!("{name}: expected ownership diagnostic")
                };
                assert_eq!(finding.code(), code);
                assert_eq!(finding.related.span.bytes(), related);
                if code == "R0202" {
                    let store = if name == "escapeAfterMove" {
                        b"*slot = &flag;".as_slice()
                    } else {
                        b"remember(access, &flag)"
                    };
                    assert_eq!(finding.site.span.bytes(), store);
                }
            }
            let limits = AnalysisLimits {
                max_work: valid.statistics().work,
                max_entries: valid.statistics().entries,
                ..AnalysisLimits::default()
            };
            assert!(check("valid", limits).mir().is_some());
            for short in [
                AnalysisLimits {
                    max_work: limits.max_work - 1,
                    ..limits
                },
                AnalysisLimits {
                    max_entries: limits.max_entries - 1,
                    ..limits
                },
            ] {
                let limited = check_raw("valid", short);
                crate::limit::assert_body_limit(&limited);
            }
        },
    );
}

#[test]
fn exact_alias_reads_and_writes_keep_value_and_access_separate() {
    probe(
        "retained::exact_alias_reads_and_writes_keep_value_and_access_separate",
        r#"
            function readIncoming(slot: &mut &bool): &bool {
                let access = slot;
                return *access;
            }
            function replace(seed: &bool): bool {
                let mut out = seed;
                let mut other = seed;
                let mut access = &mut other;
                {
                    let flag = true;
                    out = &flag;
                    access = &mut out;
                    *access = seed;
                }
                let result = *access;
                return *result;
            }
            function copyBeforeReplacement(seed: &bool): bool {
                let mut out = seed;
                let access = &mut out;
                let mut saved = seed;
                { let flag = true; *access = &flag; saved = *access; *access = seed; }
                return *saved;
            }
            type Holder = { value: &bool; sibling: &bool; }
            function futureFieldCopy(seed: &bool): bool {
                let mut holder = Holder { value: seed, sibling: seed };
                let access = &mut holder.value;
                { let flag = true; holder.sibling = &flag; }
                let value = *access;
                return *value;
            }
            function copiedFieldEscape(seed: &bool): &bool {
                let flag = true;
                let mut holder = Holder { value: seed, sibling: &flag };
                let access = &mut holder.value;
                return *access;
            }
            function withWrite(value: &mut bool, seed: &bool): &bool { return seed; }
            function beforeCommit(seed: &bool): void {
                let mut flag = true;
                let mut out = &flag;
                let access = &mut out;
                *access = withWrite(&mut flag, seed);
            }
            function remember(slot: &mut &bool, input: &bool): void { *slot = input; }
            function suspended(seed: &bool): void {
                let mut out = seed;
                let access = &mut out;
                remember(access, *access);
            }
        "#,
        |_, module, receipt| {
            let check_raw = |name, limits| {
                let decl = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap();
                lower_body(receipt, module, &decl.id, limits).unwrap()
            };
            let check = |name, limits| {
                check_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let lower = |name| check(name, AnalysisLimits::default());
            let incoming = lower("readIncoming");
            let mir = incoming
                .mir()
                .unwrap_or_else(|| panic!("readIncoming: {:?}", incoming.completion()));
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| matches!(op, Operation::CopyThrough { .. } | Operation::Export(_)))
                .collect();
            assert!(matches!(route.as_slice(), [
                Operation::CopyThrough { descriptor, into: Some(copied) },
                Operation::Export(exported),
            ] if descriptor.root.span.bytes() == b"access" && copied.root.node == exported.root.node));

            let replaced = lower("replace");
            let mir = replaced
                .mir()
                .expect("an exact overwrite retires the old backing from live access");
            let ops = linear(mir, mir.entry);
            let route: Vec<_> = ops
                .iter()
                .copied()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::InstallThrough { .. }
                            | Operation::CopyThrough { .. }
                            | Operation::Dereference(_)
                    )
                })
                .collect();
            let [
                Operation::InstallThrough {
                    descriptor: write,
                    incoming,
                },
                Operation::CopyThrough {
                    descriptor: read,
                    into: Some(copied),
                },
                Operation::Dereference(used),
            ] = route.as_slice()
            else {
                panic!("expected alias write, copy and use: {route:?}");
            };
            assert_eq!(write.root.span.bytes(), b"access");
            assert_eq!(write.root.node, read.root.node);
            assert_eq!(copied.root.node, used.root.node);
            let (before_write, _) = ops.split_at(
                ops.iter()
                    .position(|op| matches!(op, Operation::InstallThrough { .. }))
                    .unwrap(),
            );
            let transfers: Vec<_> = before_write
                .iter()
                .copied()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Borrow {
                            exclusive: true,
                            ..
                        } | Operation::Install { .. }
                            | Operation::Copy { .. }
                    )
                })
                .collect();
            assert!(matches!(transfers.as_slice(), [..,
                Operation::Borrow { source, holder, exclusive: true },
                Operation::Install { target, incoming: access },
                Operation::Copy { from, into: Some(staged) },
            ] if source.root.span.bytes() == b"out" && holder.root.node == access.root.node && target.root.node == write.root.node
                && from.root.span.bytes() == b"seed: &bool" && staged.root.node == incoming.root.node));

            let limits = AnalysisLimits {
                max_work: replaced.statistics().work,
                max_entries: replaced.statistics().entries,
                ..AnalysisLimits::default()
            };
            assert_eq!(check("replace", limits).completion(), Completion::Checked);
            for short in [
                AnalysisLimits {
                    max_work: limits.max_work - 1,
                    ..limits
                },
                AnalysisLimits {
                    max_entries: limits.max_entries - 1,
                    ..limits
                },
            ] {
                let short = check_raw("replace", short);
                crate::limit::assert_body_limit(&short);
            }
            for (name, code, site, related) in [
                (
                    "futureFieldCopy",
                    "R0203",
                    b"{ let flag = true; holder.sibling = &flag; }".as_slice(),
                    b"&flag".as_slice(),
                ),
                (
                    "copiedFieldEscape",
                    "R0202",
                    b"return *access;".as_slice(),
                    b"flag".as_slice(),
                ),
                (
                    "beforeCommit",
                    "R0201",
                    b"&mut flag".as_slice(),
                    b"&flag".as_slice(),
                ),
                (
                    "copyBeforeReplacement",
                    "R0203",
                    b"{ let flag = true; *access = &flag; saved = *access; *access = seed; }"
                        .as_slice(),
                    b"&flag".as_slice(),
                ),
                (
                    "suspended",
                    "R0201",
                    b"*access".as_slice(),
                    b"access".as_slice(),
                ),
            ] {
                let report = lower(name);
                assert_eq!(report.completion(), Completion::SourceRejected, "{name}");
                assert!(report.mir().is_none());
                let [finding] = report.findings() else {
                    panic!("{name}: expected ownership diagnostic")
                };
                assert_eq!(finding.code(), code, "{name}");
                assert_eq!(
                    std::str::from_utf8(finding.site.span.bytes()),
                    std::str::from_utf8(site),
                    "{name} primary"
                );
                assert_eq!(
                    std::str::from_utf8(finding.related.span.bytes()),
                    std::str::from_utf8(related),
                    "{name} related"
                );
            }
        },
    );
}

#[test]
fn retained_shared_view_preserves_incoming_exclusive_access() {
    probe(
        "retained::retained_shared_view_preserves_incoming_exclusive_access",
        r#"
            function remember(slot: &mut &bool, input: &bool): void { *slot = input; }
            function stash(slot: &mut &bool, src: &mut bool): void { *slot = &*src; }
            function both(slot: &mut &bool, src: &mut bool): void { stash(slot, src); }
            function forward(src: &mut bool, slot: &mut &bool): void {
                { let access = src; remember(slot, &*access); }
            }
            function resumes(seed: &bool): bool {
                let mut flag = true;
                let access = &mut flag;
                let mut out = seed;
                forward(access, &mut out);
                let snapshot = *out;
                let after = *access;
                return snapshot;
            }
            function suspended(seed: &bool): bool {
                let mut flag = true;
                let access = &mut flag;
                let mut out = seed;
                stash(&mut out, access);
                let early = *access;
                return *out;
            }
            function blockedOwner(seed: &bool): bool {
                let mut flag = true;
                let mut out = seed;
                stash(&mut out, &mut flag);
                let early = flag;
                return *out;
            }
            function expires(seed: &bool): bool {
                let mut out = seed;
                { let mut flag = true; stash(&mut out, &mut flag); }
                return *out;
            }
            function localEscape(slot: &mut &bool): void {
                let mut flag = true;
                stash(slot, &mut flag);
            }
            function keepsOld(seed: &bool): bool {
                let mut flag = true;
                let access = &mut flag;
                let mut out = seed;
                stash(&mut out, access);
                remember(&mut out, seed);
                let early = *access;
                return *out;
            }
            function replacesOld(seed: &bool): bool {
                let mut flag = true;
                let access = &mut flag;
                let mut out = seed;
                stash(&mut out, access);
                remember(&mut out, seed);
                out = seed;
                let after = *access;
                return *out;
            }
            function bad(slot: &mut &bool, src: &mut bool): void {
                let mut local = true;
                { let holder = &mut local; *slot = &*holder; }
            }
            function reachesBad(seed: &bool): bool {
                let mut flag = true;
                let mut out = seed;
                bad(&mut out, &mut flag);
                return *out;
            }
        "#,
        |_, module, receipt| {
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
            };
            let check_raw =
                |name, limits| lower_body(receipt, module, &declaration(name).id, limits).unwrap();
            let check = |name, limits| {
                check_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let lower = |name| check(name, AnalysisLimits::default());
            let stash = lower("stash");
            let mir = stash
                .mir()
                .unwrap_or_else(|| panic!("stash: {:?}", stash.completion()));
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Reborrow { .. } | Operation::InstallThrough { .. }
                    )
                })
                .collect();
            assert!(matches!(route.as_slice(), [
                Operation::Reborrow { parent, holder, exclusive: false },
                Operation::InstallThrough { descriptor, incoming },
            ] if parent.root.span.bytes() == b"src: &mut bool" && descriptor.root.span.bytes() == b"slot: &mut &bool"
                && holder.root.node == incoming.root.node));
            let both = lower("both");
            let mir = both
                .mir()
                .expect("the source and destination can reborrow distinct arguments");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Reborrow { .. } | Operation::CallRetaining { .. }
                    )
                })
                .collect();
            assert!(matches!(route.as_slice(), [
                Operation::Reborrow { parent: out, exclusive: true, .. },
                Operation::Reborrow { parent: src, holder, exclusive: true },
                Operation::CallRetaining {
                    callee, destination: RetainedPlace::ThroughParameter(destination), input,
                },
            ] if out.root.span.bytes() == b"slot: &mut &bool" && src.root.span.bytes() == b"src: &mut bool"
                && destination.root.node == out.root.node && holder.root.node == input.root.node
                && *callee == &declaration("stash").id));
            let forward = lower("forward");
            let mir = forward
                .mir()
                .expect("the caller backing outlives the moved local descriptor");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Move { .. }
                            | Operation::Reborrow { .. }
                            | Operation::CallRetaining { .. }
                    )
                })
                .collect();
            assert!(matches!(route.as_slice(), [
                Operation::Move { from: source, into: Some(access) },
                Operation::Reborrow { parent: slot, exclusive: true, .. },
                Operation::Reborrow { parent, holder, exclusive: false },
                Operation::CallRetaining { callee, destination: RetainedPlace::ThroughParameter(destination), input },
            ] if source.root.span.bytes() == b"src: &mut bool" && access.root.span.bytes() == b"access"
                && access.root.node == parent.root.node && holder.root.node == input.root.node
                && slot.root.span.bytes() == b"slot: &mut &bool" && slot.root.node == destination.root.node
                && *callee == &declaration("remember").id));
            let resumes = lower("resumes");
            let mir = resumes
                .mir()
                .unwrap_or_else(|| panic!("resumes: {:?}", resumes.completion()));
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Reborrow { .. }
                            | Operation::CallRetaining { .. }
                            | Operation::Dereference(_)
                    )
                })
                .collect();
            assert!(matches!(route.as_slice(), [
                Operation::Reborrow { parent, holder, exclusive: true },
                Operation::CallRetaining { callee, destination: RetainedPlace::Local(out), input },
                Operation::Dereference(view),
                Operation::Dereference(resumed),
            ] if *callee == &declaration("forward").id && parent.root.span.bytes() == b"access"
                && out.root.span.bytes() == b"out" && out.root.node == view.root.node
                && parent.root.node == resumed.root.node && holder.root.node == input.root.node));
            let limits = AnalysisLimits {
                max_entries: resumes.statistics().entries,
                max_work: resumes.statistics().work,
                ..AnalysisLimits::default()
            };
            assert_eq!(check("resumes", limits).completion(), Completion::Checked);
            for short in [
                AnalysisLimits {
                    max_work: limits.max_work - 1,
                    ..limits
                },
                AnalysisLimits {
                    max_entries: limits.max_entries - 1,
                    ..limits
                },
            ] {
                let report = check_raw("resumes", short);
                crate::limit::assert_body_limit(&report);
            }
            let replaces = lower("replacesOld");
            let mir = replaces
                .mir()
                .expect("only an exact overwrite kills old retained backing");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::CallRetaining { .. }
                            | Operation::Install { .. }
                            | Operation::Dereference(_)
                    )
                })
                .collect();
            assert!(matches!(route.as_slice(), [
                Operation::CallRetaining { callee: first, destination: RetainedPlace::Local(old), .. },
                Operation::CallRetaining { callee: second, destination: RetainedPlace::Local(still_old), .. },
                Operation::Install { target: replacement, .. },
                Operation::Dereference(resumed),
                Operation::Dereference(new),
            ] if *first == &declaration("stash").id && *second == &declaration("remember").id
                && old.root.span.bytes() == b"out" && resumed.root.span.bytes() == b"access"
                && [still_old, replacement, new].iter().all(|place| place.root.node == old.root.node)));
            for (name, code, cause) in [
                ("suspended", "R0201", b"access".as_slice()),
                ("keepsOld", "R0201", b"access".as_slice()),
                ("reachesBad", "R0202", b"&mut local".as_slice()),
                ("blockedOwner", "R0201", b"&mut flag".as_slice()),
                ("expires", "R0203", b"&mut flag".as_slice()),
                ("localEscape", "R0202", b"&mut flag".as_slice()),
            ] {
                let report = lower(name);
                assert_eq!(report.completion(), Completion::SourceRejected, "{name}");
                assert!(report.mir().is_none(), "{name}");
                let [finding] = report.findings() else {
                    panic!("{name}: expected one finding")
                };
                assert_eq!(finding.code(), code, "{name}");
                assert_eq!(finding.related.span.bytes(), cause, "{name}");
            }
        },
    );
}

#[test]
fn moved_incoming_write_checks_the_original_caller_contents() {
    probe(
        "retained::moved_incoming_write_checks_the_original_caller_contents",
        r#"
            function overwrite(slot: &mut &bool, seed: &bool): &bool {
                let access = slot;
                {
                    let flag = true;
                    *access = &flag;
                    *access = seed;
                }
                return *access;
            }
            function escapes(slot: &mut &bool): void {
                let flag = true;
                { let access = slot; *access = &flag; }
            }
            function expires(slot: &mut &bool, seed: &bool): void {
                let access = slot;
                { let flag = true; *access = &flag; }
                *access = seed;
            }
            function originalMoved(slot: &mut &bool, seed: &bool): void {
                let access = slot;
                *slot = seed;
                *access = seed;
            }
            function touch(place: &mut &mut &bool): void {}
            function forgetOrigin(slot: &mut &bool): void {
                let mut access = slot;
                touch(&mut access);
            }
        "#,
        |_, module, receipt| {
            let lower = |name| {
                let decl = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap();
                lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes")
            };
            let report = lower("overwrite");
            let mir = report
                .mir()
                .expect("the overwrite retires the caller contents' local backing");
            let route: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::Move { .. }
                            | Operation::Borrow { .. }
                            | Operation::Copy { .. }
                            | Operation::InstallThrough { .. }
                            | Operation::CopyThrough { .. }
                            | Operation::Export(_)
                    )
                })
                .collect();
            assert!(matches!(route.as_slice(), [
                Operation::Move { from: original, into: Some(access) },
                Operation::Borrow { source: flag, holder, exclusive: false },
                Operation::InstallThrough { descriptor: first, incoming: borrowed },
                Operation::Copy { from: seed, into: Some(staged) },
                Operation::InstallThrough { descriptor: second, incoming },
                Operation::CopyThrough { descriptor: read, into: Some(copied) },
                Operation::Export(exported),
            ] if original.root.span.bytes() == b"slot: &mut &bool" && access.root.span.bytes() == b"access"
                && flag.root.span.bytes() == b"flag" && seed.root.span.bytes() == b"seed: &bool"
                && [first, second, read].iter().all(|place| place.root.node == access.root.node)
                && borrowed.root.node == holder.root.node && incoming.root.node == staged.root.node
                && copied.root.node == exported.root.node));
            for (name, code, site, related) in [
                ("escapes", "R0202", "*access = &flag;", "&flag"),
                (
                    "expires",
                    "R0203",
                    "{ let flag = true; *access = &flag; }",
                    "&flag",
                ),
                ("originalMoved", "R0200", "*slot = seed;", "slot"),
            ] {
                let report = lower(name);
                assert_eq!(report.completion(), Completion::SourceRejected, "{name}");
                assert!(report.mir().is_none(), "{name}");
                let [finding] = report.findings() else {
                    panic!("{name}: expected one finding")
                };
                assert_eq!(finding.code(), code, "{name}");
                assert_eq!(
                    std::str::from_utf8(finding.site.span.bytes()),
                    Ok(site),
                    "{name} primary"
                );
                assert_eq!(
                    std::str::from_utf8(finding.related.span.bytes()),
                    Ok(related),
                    "{name} related"
                );
            }
        },
    );
}

#[test]
fn terminal_nested_retained_writes_receive_typed_receipts() {
    use compiler::analysis::scalars::data::{Access, PathProjection};
    use compiler::analysis::scalars::{NodeFactKind, Place};
    use compiler::analysis::{Stage, TypeTerm};

    probe_with_typed(
        "retained::terminal_nested_retained_writes_receive_typed_receipts",
        r#"
            function keep(slot: &mut &mut &bool, input: &bool): void { **slot = input; }
            function leak(slot: &mut &mut &bool, input: &bool): void {
                let flag = true;
                **slot = &flag;
            }
            function relay(slot: &mut &mut &bool, input: &bool): void { keep(slot, input); }
        "#,
        |request, module, receipt, typed| {
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
            };
            let nodes = &module.syntax.nodes;
            let value = |node| {
                let facts = typed.bodies().node(module, node).unwrap().unwrap();
                let NodeFactKind::Expression(expression) = &facts.kind else {
                    panic!("expected expression facts")
                };
                expression
            };
            for (name, rhs) in [("keep", b"input".as_slice()), ("leak", b"&flag")] {
                let function = declaration(name);
                let body = nodes[function.node].children[1];
                let store = *nodes[body].children.last().unwrap();
                let left = nodes[store].children[0];
                let right = nodes[store].children[1];
                let inner = nodes[left].children[0];
                let slot = nodes[inner].children[0];
                let original = value(slot).binding.unwrap();
                assert_eq!(original.kind, loader::DeclarationKind::Parameter);
                let slot_decl = module
                    .declarations
                    .iter()
                    .find(|d| d.id == *original)
                    .unwrap();
                assert_eq!(slot_decl.span.bytes(), b"slot: &mut &mut &bool");
                assert!(
                    function.span.start() <= slot_decl.span.start()
                        && slot_decl.span.end() <= function.span.end()
                );
                assert_eq!(value(slot).path.as_ref().unwrap().root, original);
                assert!(value(slot).path.as_ref().unwrap().projections.is_empty());
                for (hop, count) in [(inner, 1), (left, 2)] {
                    let hop = value(hop);
                    assert_eq!((hop.place, hop.access), (Place::Writable, Access::Writable));
                    let path = hop.path.as_ref().unwrap();
                    assert_eq!(path.root, original);
                    assert_eq!(path.projections, vec![PathProjection::Dereference; count]);
                }
                for (descriptor, referent) in [(slot, inner), (inner, left)] {
                    assert!(
                        matches!(value(descriptor).ty.as_ref(), TypeTerm::Reference { mutable: true, referent: ty }
                        if ty == &value(referent).ty)
                    );
                }
                assert!(
                    matches!(value(left).ty.as_ref(), TypeTerm::Reference { mutable: false, referent }
                    if matches!(referent.as_ref(), TypeTerm::Primitive(p) if p.name() == "bool"))
                );
                assert_eq!(value(left).ty, value(right).ty);
                assert_eq!(nodes[right].span.bytes(), rhs);
                let backing = if name == "leak" {
                    nodes[right].children[0]
                } else {
                    right
                };
                let path = value(backing).path.as_ref().unwrap();
                assert!(path.projections.is_empty());
                let backing = module
                    .declarations
                    .iter()
                    .find(|d| d.id == *path.root)
                    .unwrap();
                assert_eq!(
                    backing.span.bytes(),
                    if name == "leak" {
                        &b"flag"[..]
                    } else {
                        b"input: &bool"
                    }
                );
                assert!(
                    function.span.start() <= backing.span.start()
                        && backing.span.end() <= function.span.end()
                );
            }
            let relay = nodes
                .iter()
                .position(|node| node.span.bytes() == b"keep(slot, input)")
                .unwrap();
            assert_eq!(
                value(relay).call.as_ref().unwrap().callee,
                &declaration("keep").id
            );
            let uses = typed.result_use().unwrap();
            assert!(uses.pending().is_empty() && uses.discards().is_empty());
            assert_eq!(
                receipt.not_performed(),
                &[Stage::Ownership, Stage::Execution]
            );

            let graph = loader::load_installed(request.clone()).unwrap();
            let stats = receipt.statistics();
            let exact = AnalysisLimits {
                max_work: stats.work,
                max_entries: stats.entries,
                max_depth: stats.max_depth,
            };
            assert!(
                analyze_typed(&graph, exact)
                    .expect_finished("the typed run finishes")
                    .receipt()
                    .is_some()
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
                let limited = analyze_typed(&graph, short);
                crate::limit::assert_typed_limit(&limited);
            }
        },
    );
}

#[test]
fn nested_retained_write_handoff_preserves_unrelated_result_discard() {
    use compiler::analysis::typed::{ResultDiscardKind, TypedCompletion};

    probe_report(
        "retained::nested_retained_write_handoff_preserves_unrelated_result_discard",
        r#"
            function unused(slot: &mut &mut &bool, input: &bool, owed: Result<bool>.Ok): void {
                **slot = input;
            }
        "#,
        |_, _, typed| {
            assert_eq!(typed.completion(), TypedCompletion::SourceRejected);
            assert!(typed.core_blockers().is_empty() && typed.receipt().is_none());
            let uses = typed.result_use().unwrap();
            assert!(uses.pending().is_empty());
            let [discard] = uses.discards() else {
                panic!("expected the original Result discard")
            };
            assert_eq!(discard.code(), "R0103");
            assert_eq!(discard.kind, ResultDiscardKind::ScopeExit);
            assert_eq!(discard.origin.span.bytes(), b"owed: Result<bool>.Ok");
            assert_eq!(discard.storage.unwrap().start, discard.origin.span.start());
        },
    );
}

#[test]
fn nested_retained_write_handoff_requires_unchanged_original_bool_route() {
    use compiler::analysis::scalars::{NodeFactKind, Place};
    use compiler::analysis::typed::{ResultUseBlocker, TypedCompletion};

    probe_report(
        "retained::nested_retained_write_handoff_requires_unchanged_original_bool_route",
        r#"
            function moved(slot: &mut &mut &bool, input: &bool): void {
                let alias = slot;
                **alias = input;
            }
            function redirected(slot: &mut &mut &bool, inner: &mut &bool, input: &bool): void {
                *slot = inner;
                **slot = input;
            }
            function joined(slot: &mut &mut &bool, other: &mut &mut &bool, input: &bool, choose: bool): void {
                let mut alias = slot;
                if (choose) { alias = other; }
                **alias = input;
            }
            function touch(slot: &mut &mut &bool): void {}
            function afterCall(slot: &mut &mut &bool, input: &bool): void {
                touch(slot);
                **slot = input;
            }
            function forward(slot: &mut &mut &bool): &mut &mut &bool { return slot; }
            function computed(slot: &mut &mut &bool, input: &bool): void {
                **forward(slot) = input;
            }
            type Box = { access: &mut &mut &bool; }
            function projected(b: &mut Box, input: &bool): void { **b.access = input; }
            function captured(slot: &mut &mut &bool, input: &bool): mut () => void {
                return () => { **slot = input; };
            }
            function namedAlias(slot: &mut &mut &bool, aliased: &bool): void {
                let alias = aliased;
                **slot = alias;
            }
            function borrowedParameter(slot: &mut &mut &bool, flag: bool): void {
                **slot = &flag;
            }
            function displacedResult(slot: &mut &mut Result<bool, i32>, input: Result<bool, i32>): void {
                **slot = input;
            }
            function pointeeResult(slot: &mut &mut &Result<bool, i32>, input: &Result<bool, i32>): void {
                **slot = input;
            }
            function unrelatedBinder<T>(slot: &mut &mut &bool, input: &bool): void {
                **slot = input;
            }
            function unknown<T>(slot: &mut &mut T, input: T): void {
                **slot = input;
            }
        "#,
        |_, module, typed| {
            assert_eq!(typed.completion(), TypedCompletion::Incomplete);
            assert!(typed.core_blockers().is_empty() && typed.receipt().is_none());
            assert!(
                typed.bodies().findings().is_empty(),
                "{:?}",
                typed
                    .bodies()
                    .findings()
                    .iter()
                    .map(|f| (f.kind, String::from_utf8_lossy(f.site.span.bytes())))
                    .collect::<Vec<_>>()
            );
            let pending = typed.result_use().unwrap().pending();
            for (name, store) in [
                ("moved", "**alias = input;"),
                ("redirected", "**slot = input;"),
                ("joined", "**alias = input;"),
                ("afterCall", "**slot = input;"),
                ("computed", "**forward(slot) = input;"),
                ("projected", "**b.access = input;"),
                ("captured", "**slot = input;"),
                ("namedAlias", "**slot = alias;"),
                ("borrowedParameter", "**slot = &flag;"),
                ("displacedResult", "**slot = input;"),
                ("pointeeResult", "**slot = input;"),
                ("unrelatedBinder", "**slot = input;"),
                ("unknown", "**slot = input;"),
            ] {
                let function = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap();
                let blocked = pending
                    .iter()
                    .find(|p| {
                        p.blocker == ResultUseBlocker::Storage
                            && p.site.module == &module.key
                            && function.span.start() <= p.site.span.start()
                            && p.site.span.end() <= function.span.end()
                            && p.site.span.bytes() == store.as_bytes()
                    })
                    .unwrap_or_else(|| panic!("missing Storage blocker for {name}"));
                let facts = typed.bodies();
                assert!(matches!(
                    facts.node(module, blocked.site.node).unwrap().unwrap().kind,
                    NodeFactKind::Statement
                ));
                let destination = module.syntax.nodes[blocked.site.node].children[0];
                assert!(
                    matches!(&facts.node(module, destination).unwrap().unwrap().kind,
                    NodeFactKind::Expression(v) if v.place == Place::Writable),
                    "{name}"
                );
            }
        },
    );
}

#[test]
fn retained_write_handoff_does_not_grant_captured_or_result_storage() {
    use compiler::analysis::typed::{ResultUseBlocker, TypedCompletion};

    probe_report(
        "retained::retained_write_handoff_does_not_grant_captured_or_result_storage",
        r#"
            function captured(slot: &mut &bool, input: &bool): mut () => void {
                return () => { *slot = input; };
            }
            function captureMoved(slot: &mut &bool, input: &bool): mut () => void {
                let access = slot;
                return () => { *access = input; };
            }
            function forward(slot: &mut &bool): &mut &bool { return slot; }
            function callProduced(slot: &mut &bool, input: &bool): void {
                let access = forward(slot);
                *access = (input);
            }
            function touch(place: &mut &mut &bool): void {}
            function invalidated(slot: &mut &bool, input: &bool): void {
                let mut access = slot;
                touch(&mut access);
                *access = (((input)));
            }
            function joined(slot: &mut &bool, other: &mut &bool, input: &bool, choose: bool): void {
                let mut access = slot;
                if (choose) { access = forward(other); }
                *access = ((input));
            }
            function unknown(slot: &mut Result<bool, i32>, incoming: Result<bool, i32>): void {
                *slot = incoming;
            }
        "#,
        |_, _, typed| {
            assert_eq!(typed.completion(), TypedCompletion::Incomplete);
            assert!(typed.core_blockers().is_empty());
            assert!(typed.receipt().is_none());
            let pending = typed.result_use().expect("Result-use evidence").pending();
            for store in [
                b"*slot = input;".as_slice(),
                b"*access = input;",
                b"*access = (input);",
                b"*access = ((input));",
                b"*access = (((input)));",
                b"*slot = incoming;",
            ] {
                assert!(
                    pending
                        .iter()
                        .any(|p| p.blocker == ResultUseBlocker::Storage
                            && p.site.span.bytes() == store),
                    "missing blocker for {store:?}"
                );
            }
        },
    );
}

#[test]
fn direct_retaining_option_call_checks_reached_propagation_exits() {
    probe_with_typed(
        "retained::direct_retaining_option_call_checks_reached_propagation_exits",
        r#"
            function before(slot: &mut &bool, seed: &bool, gate: Option<bool>): Option<bool> {
                let flag = true;
                *slot = &flag;
                *slot = seed;
                let bit = gate?;
                return Option.Some(bit);
            }
            function after(slot: &mut &bool, seed: &bool, gate: Option<bool>): Option<bool> {
                let flag = true;
                *slot = &flag;
                let bit = gate?;
                *slot = seed;
                return Option.Some(bit);
            }
            function callerOK(slot: &mut &bool, seed: &bool, gate: Option<bool>): Option<bool> {
                return before(slot, seed, gate);
            }
            function callerBad(slot: &mut &bool, seed: &bool, gate: Option<bool>): Option<bool> {
                return after(slot, seed, gate);
            }
            function groupedDest(slot: &mut &bool, seed: &bool, gate: Option<bool>): Option<bool> {
                return before((((((((slot))))))), seed, gate);
            }
            function knownSome(slot: &mut &bool, seed: &bool, gate: Option<bool>.Some): Option<bool> {
                let flag = true;
                *slot = &flag;
                let bit = gate?;
                *slot = seed;
                return Option.Some(bit);
            }
        "#,
        |_, module, receipt, typed| {
            let declaration = |name| {
                module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap()
            };
            let check_raw =
                |name, limits| lower_body(receipt, module, &declaration(name).id, limits).unwrap();
            let check = |name, limits| {
                check_raw(name, limits).expect_finished("the body lowering finishes")
            };
            let lower = |name| check(name, AnalysisLimits::default());
            let good = lower("callerOK");
            let bad = lower("callerBad");
            assert_eq!(
                (good.completion(), bad.completion()),
                (Completion::Checked, Completion::SourceRejected),
                "callerOK blocked at {:?}; callerBad blocked at {:?}",
                good.blocked_at()
                    .map(|site| site.span.bytes().escape_ascii().to_string()),
                bad.blocked_at()
                    .map(|site| site.span.bytes().escape_ascii().to_string()),
            );
            let mir = require_mir(&good, "callerOK");
            let path: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| !matches!(op, Operation::None))
                .collect();
            let [
                Operation::Reborrow {
                    parent,
                    holder,
                    exclusive: true,
                },
                Operation::Copy {
                    from: seed,
                    into: Some(staged_seed),
                },
                Operation::Copy {
                    from: gate,
                    into: Some(staged_gate),
                },
                Operation::CallRetainingWithOptionBool {
                    callee,
                    destination: RetainedPlace::ThroughParameter(destination),
                    arguments: [slot_arg, seed_arg, gate_arg],
                    into,
                },
                Operation::Export(export),
                Operation::Cleanup(cleanup),
            ] = path.as_slice()
            else {
                panic!(
                    "expected one written-order staging, retaining call, export and cleanup: {path:?}"
                );
            };
            assert_eq!(*callee, &declaration("before").id);
            assert_eq!(parent.root.span.bytes(), b"slot: &mut &bool");
            assert_eq!(seed.root.span.bytes(), b"seed: &bool");
            assert_eq!(gate.root.span.bytes(), b"gate: Option<bool>");
            assert_eq!(destination.root.node, parent.root.node);
            assert_eq!(slot_arg.root.node, holder.root.node);
            assert_eq!(seed_arg.root.node, staged_seed.root.node);
            assert_eq!(gate_arg.root.node, staged_gate.root.node);
            assert_eq!(into.root.node, export.root.node);
            assert!(matches!(cleanup.as_slice(), [
                Obligation::EndStorage(ended_gate),
                Obligation::EndStorage(ended_seed),
                Obligation::EndStorage(ended_slot),
            ] if ended_gate.root.node == gate.root.node && ended_seed.root.node == seed.root.node
                && ended_slot.root.node == parent.root.node));
            assert_retained_call_limits(&good, |limits| check_raw("callerOK", limits));
            let grouped = lower("groupedDest");
            require_mir(&grouped, "groupedDest");
            assert!(grouped.statistics().max_depth > good.statistics().max_depth);
            assert_retained_call_limits(&grouped, |limits| check_raw("groupedDest", limits));

            assert!(bad.mir().is_none());
            let [finding] = bad.findings() else {
                panic!("expected the reached callee's escaped loan")
            };
            assert_eq!(finding.code(), "R0202");
            assert_eq!(finding.site.span.bytes(), b"*slot = &flag;");
            assert_eq!(finding.related.span.bytes(), b"&flag");
            let after = &module.syntax.nodes[declaration("after").node].span;
            assert!(
                after.start() < finding.site.span.start() && finding.site.span.end() < after.end()
            );

            let option = typed.option_role().unwrap();
            let before = lower("before");
            let mir = require_mir(&before, "before");
            let prefix = straight_blocks(mir, mir.entry);
            let stores: Vec<_> = prefix
                .iter()
                .filter(|block| matches!(block.operation, Operation::InstallThrough { .. }))
                .map(|block| block.site.span.bytes())
                .collect();
            assert_eq!(stores, [b"*slot = &flag;".as_slice(), b"*slot = seed;"]);
            assert!(matches!(prefix.last().unwrap().operation,
                Operation::TestVariant { success, .. } if success == &option.some.id));
            let (some, none) = branch_targets(mir);
            propagation::assert_return(&linear(mir, some), &option.some.id, true, &[]);
            propagation::assert_return(&linear(mir, none), &option.none.id, false, &[]);

            let known = lower("knownSome");
            let mir = require_mir(&known, "knownSome");
            let path = linear(mir, mir.entry);
            assert!(
                !path
                    .iter()
                    .any(|op| matches!(op, Operation::TestVariant { .. }))
            );
            propagation::assert_return(&path, &option.some.id, true, &[]);
        },
    );
}

#[test]
fn retaining_option_call_preserves_old_and_possible_new_backing_in_caller() {
    probe(
        "retained::retaining_option_call_preserves_old_and_possible_new_backing_in_caller",
        r#"
            function ignore(slot: &mut &bool, seed: &bool, gate: Option<bool>): Option<bool> {
                return Option.Some(true);
            }
            function newBacking(slot: &mut &bool, seed: &bool, gate: Option<bool>): Option<bool> {
                let flag = true;
                let saved = ignore(slot, &flag, gate);
                let bit = saved?;
                *slot = seed;
                return Option.Some(bit);
            }
            function oldBacking(slot: &mut &bool, seed: &bool, gate: Option<bool>): Option<bool> {
                let flag = true;
                *slot = &flag;
                return ignore(slot, seed, gate);
            }
            function repaired(slot: &mut &bool, seed: &bool, gate: Option<bool>): Option<bool> {
                let flag = true;
                let saved = ignore(slot, &flag, gate);
                *slot = seed;
                return saved;
            }
        "#,
        |_, module, receipt| {
            let lower = |name| {
                let declaration = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap();
                lower_body(receipt, module, &declaration.id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes")
            };
            require_mir(&lower("ignore"), "ignore");
            for (name, call) in [
                ("newBacking", b"ignore(slot, &flag, gate)".as_slice()),
                ("oldBacking", b"*slot = &flag;".as_slice()),
            ] {
                let report = lower(name);
                assert_eq!(
                    report.completion(),
                    Completion::SourceRejected,
                    "{name}: {report:?}"
                );
                assert!(report.mir().is_none());
                let [finding] = report.findings() else {
                    panic!("expected a retained caller loan to escape in {name}");
                };
                assert_eq!(finding.code(), "R0202");
                assert_eq!(finding.site.span.bytes(), call);
                assert_eq!(finding.related.span.bytes(), b"&flag");
            }

            let report = lower("repaired");
            let mir = require_mir(&report, "repaired");
            let path: Vec<_> = linear(mir, mir.entry)
                .into_iter()
                .filter(|op| {
                    matches!(
                        op,
                        Operation::CallRetainingWithOptionBool { .. }
                            | Operation::InstallThrough { .. }
                            | Operation::Export(_)
                    )
                })
                .collect();
            assert!(matches!(path.as_slice(), [
                Operation::CallRetainingWithOptionBool { destination: RetainedPlace::ThroughParameter(dest), .. },
                Operation::InstallThrough { descriptor, incoming },
                Operation::Export(_),
            ] if dest.root.node == descriptor.root.node && incoming.root.span.bytes() == b"seed"));
        },
    );
}

#[test]
fn retaining_option_call_requires_exact_direct_signature_and_incoming_destination() {
    probe(
        "retained::retaining_option_call_requires_exact_direct_signature_and_incoming_destination",
        r#"
            function keep(slot: &mut &bool, seed: &bool, gate: Option<bool>): Option<bool> {
                return gate;
            }
            function keepText(slot: &mut &bool, seed: &bool, gate: Option<string>): Option<string> {
                return gate;
            }
            function keepSome(slot: &mut &bool, seed: &bool, gate: Option<bool>.Some): Option<bool>.Some {
                return gate;
            }
            function keepExtra(slot: &mut &bool, seed: &bool, other: &bool, gate: Option<bool>): Option<bool> {
                return gate;
            }
            function wrongPayload(slot: &mut &bool, seed: &bool, gate: Option<string>): Option<string> {
                return keepText(slot, seed, gate);
            }
            function refinedActual(slot: &mut &bool, seed: &bool, gate: Option<bool>.Some): Option<bool> {
                return keep(slot, seed, gate);
            }
            function refinedSignature(slot: &mut &bool, seed: &bool, gate: Option<bool>.Some): Option<bool>.Some {
                return keepSome(slot, seed, gate);
            }
            function extraSource(slot: &mut &bool, seed: &bool, other: &bool, gate: Option<bool>): Option<bool> {
                return keepExtra(slot, seed, other, gate);
            }
            function pipe(slot: &mut &bool, seed: &bool, gate: Option<bool>): Option<bool> {
                return gate |> keep(slot, seed, _);
            }
            function local(seed: &bool, gate: Option<bool>): Option<bool> {
                let mut out = seed;
                return keep(&mut out, seed, gate);
            }
        "#,
        |_, module, receipt| {
            for (name, site) in [
                ("wrongPayload", b"keepText(slot, seed, gate)".as_slice()),
                ("refinedActual", b"keep(slot, seed, gate)"),
                ("refinedSignature", b"keepSome(slot, seed, gate)"),
                ("extraSource", b"keepExtra(slot, seed, other, gate)"),
                ("pipe", b"gate |> keep(slot, seed, _)"),
                ("local", b"&mut out"),
            ] {
                let declaration = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap();
                let report =
                    lower_body(receipt, module, &declaration.id, AnalysisLimits::default())
                        .unwrap()
                        .expect_finished("the body lowering finishes");
                assert_eq!(
                    report.completion(),
                    Completion::Incomplete,
                    "{name}: {report:?}"
                );
                assert_eq!(report.blocked_at().unwrap().span.bytes(), site, "{name}");
                assert!(report.mir().is_none());
            }
        },
    );
}

fn assert_retained_call_limits<'g>(
    report: &Report<'g>,
    check: impl Fn(
        AnalysisLimits,
    )
        -> compiler::analysis::Run<Report<'g>, compiler::analysis::ownership::LimitedBody>,
) {
    let stats = report.statistics();
    let limits = AnalysisLimits {
        max_work: stats.work,
        max_entries: stats.entries,
        max_depth: stats.max_depth,
    };
    assert!(
        check(limits)
            .expect_finished("the body lowering finishes")
            .mir()
            .is_some()
    );
    for short in [
        AnalysisLimits {
            max_work: limits.max_work - 1,
            ..limits
        },
        AnalysisLimits {
            max_entries: limits.max_entries - 1,
            ..limits
        },
        AnalysisLimits {
            max_depth: limits.max_depth - 1,
            ..limits
        },
    ] {
        crate::limit::assert_body_limit(&check(short));
    }
}

fn require_mir<'a, 'g>(report: &'a Report<'g>, name: &str) -> &'a Mir<'g> {
    report.mir().unwrap_or_else(|| {
        panic!(
            "{name}: {:?}, {:?}, {:?}",
            report.completion(),
            report.blocked_at(),
            report.findings()
        )
    })
}

fn field_named<'g>(module: &'g loader::Module, name: &str) -> &'g loader::Declaration {
    module
        .declarations
        .iter()
        .find(|d| d.id.kind == loader::DeclarationKind::Field && d.name.as_deref() == Some(name))
        .unwrap()
}

fn writes_on_path<'g>(mir: &Mir<'g>) -> Vec<(Place<'g>, Place<'g>)> {
    linear(mir, mir.entry)
        .into_iter()
        .filter_map(|op| match *op {
            Operation::InstallThrough {
                descriptor,
                incoming,
            } => Some((descriptor, incoming)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_two_hop_store_after_another_action_or_a_reassigned_parameter_has_no_typed_receipt() {
    use compiler::analysis::typed::{ResultUseBlocker, TypedCompletion};

    typed_each(
        "retained::a_two_hop_store_after_another_action_or_a_reassigned_parameter_has_no_typed_receipt",
        &[
            (
                &[(ResultUseBlocker::Storage, "**slot = input;")][..],
                "function extra(slot: &mut &mut &bool, input: &bool): void { let extra = true; **slot = input; }",
            ),
            (
                &[(ResultUseBlocker::Storage, "**slot = input;")][..],
                "function extras(slot: &mut &mut &bool, input: &bool): void { let first = true; let second = true; **slot = input; }",
            ),
            (
                &[
                    (ResultUseBlocker::Storage, "slot = other;"),
                    (ResultUseBlocker::Storage, "**slot = input;"),
                ][..],
                "function reassigned(slot: &mut &mut &bool, other: &mut &mut &bool, input: &bool): void { slot = other; **slot = input; }",
            ),
        ],
        |expected, typed| {
            assert_eq!(typed.completion(), TypedCompletion::Incomplete);
            assert!(typed.receipt().is_none());
            let pending: Vec<_> = typed
                .result_use()
                .unwrap()
                .pending()
                .iter()
                .map(|p| (p.blocker, p.site.span.bytes().escape_ascii().to_string()))
                .collect();
            let expected: Vec<_> = expected
                .iter()
                .map(|(blocker, site)| (*blocker, site.to_string()))
                .collect();
            assert_eq!(pending, expected);
        },
    );
}
