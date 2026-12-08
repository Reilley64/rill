use super::*;
use crate::analysis::ownership::Frame as LoweringFrame;

pub(super) fn call<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    facts: &mut BuildFacts<'a, 'g>,
    cache: Option<&mut QueryCache<'a, 'g>>,
    effects: &mut Effects<'g>,
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Action::Call(index) = step.action else {
        unreachable!("dispatched on this action")
    };
    match frame.calls[index].result {
        CallResult::RetainsOptionCarrier(_) => {
            retains_option_carrier(frame, step, state, facts, cache, budget)
        }
        CallResult::TransfersCallable(_) => {
            transfers_callable(frame, step, state, facts, cache, effects, budget)
        }
        _ => ordinary(frame, step, state, budget),
    }
}

fn retains_option_carrier<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    facts: &mut BuildFacts<'a, 'g>,
    cache: Option<&mut QueryCache<'a, 'g>>,
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        typed,
        module,
        slots,
        calls,
        ..
    } = *frame;
    let Step { node, action, .. } = step;
    let Action::Call(index) = action else {
        unreachable!("dispatched on this action")
    };
    let local = |slot: Slot| slots[slot].place(module);
    let CallResult::RetainsOptionCarrier(header) = calls[index].result else {
        unreachable!("dispatched on this result")
    };
    let call = &calls[index];
    let ([argument], Some(into)) = (call.args.as_slice(), call.into) else {
        return Err(Stop::Pending(node));
    };
    let argument = *argument;
    let actual = initialized(&state[argument], node)?;
    forbid_active_escape(&state[argument], node)?;
    if cache.is_none() {
        return Err(Stop::Pending(node));
    }
    let body = lower(
        typed,
        module,
        header,
        LoweringFrame::OrdinaryFunction,
        false,
        Some(facts.nodes()),
        Lowering {
            budget,
            cache: None,
        },
    )?;
    graph::visit_dependencies(&body.mir, budget, |_, edge, _| {
        Err(Stop::Pending(edge.site.node))
    })?;
    budget.reserve(1)?;
    state[into] = State::Initialized(Held {
        loans: actual.loans.clone(),
        ..Held::default()
    });
    state[argument] = State::Vacant;
    Ok(Operation::CallIntoTemporary {
        callee: call.callee,
        arguments: vec![local(argument)],
        into: local(into),
    })
}

fn transfers_callable<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    facts: &mut BuildFacts<'a, 'g>,
    cache: Option<&mut QueryCache<'a, 'g>>,
    effects: &mut Effects<'g>,
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        typed,
        module,
        slots,
        calls,
        ..
    } = *frame;
    let Step { node, action, .. } = step;
    let Action::Call(index) = action else {
        unreachable!("dispatched on this action")
    };
    let local = |slot: Slot| slots[slot].place(module);
    let CallResult::TransfersCallable(header) = calls[index].result else {
        unreachable!("dispatched on this result")
    };
    let call = &calls[index];
    let ([argument], Some(into)) = (call.args.as_slice(), call.into) else {
        return Err(Stop::Pending(node));
    };
    let actual = initialized(&state[*argument], node)?;
    let (layout, exclusive) = match actual.callable_owner {
        Some(CallableOwner::Pair(layout)) => (layout, false),
        Some(CallableOwner::LocalExclusive(Some(layout))) => (layout, true),
        _ => return Err(Stop::Pending(node)),
    };
    budget.step(actual.loans.len())?;
    let backed = if exclusive {
        matches!(actual.loans.as_ref(),
                            [Loan { source, exclusive: true, kind: LoanKind::Backing, .. }]
                                if *source != *argument && matches!(state[*source], State::Initialized(_)))
    } else {
        !actual
            .loans
            .iter()
            .any(|loan| loan.exclusive || loan.source == *argument)
    };
    if !backed || !matches!(state[into], State::Vacant) {
        return Err(Stop::Pending(node));
    }
    let cache = cache.ok_or(Stop::Pending(node))?;
    cache.share_target_nodes(module, facts, budget)?;
    let body = cache
        .callable_transfer(typed, module, header, layout, facts.nodes(), budget)
        .map_err(|stop| match stop {
            Stop::Pending(_) => Stop::Pending(node),
            _ => stop,
        })?;
    let loans = actual.loans.clone();
    state[*argument] = State::Vacant;
    state[into] = State::Initialized(Held {
        loans,
        callable_owner: Some(CallableOwner::Returned(layout)),
        ..Held::default()
    });
    effects.ends_candidate = true;
    Ok(Operation::CallCallableTransfer {
        callee: call.callee,
        argument: local(*argument),
        into: local(into),
        layout,
        body,
    })
}

fn ordinary<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        module,
        slots,
        calls,
        ..
    } = *frame;
    let Step { node, action, .. } = step;
    let Action::Call(index) = action else {
        unreachable!("dispatched on this action")
    };
    let local = |slot: Slot| slots[slot].place(module);
    let empty = Held::default();
    let call = &calls[index];
    let mut retained = BTreeSet::new();
    let contents = if let Some(destination) = call.destination {
        let (access, contents, target) = match destination.storage {
            CallStorage::Local(slot) => (slot, slot, RetainedPlace::Local(local(slot))),
            CallStorage::ThroughParameter {
                descriptor,
                contents,
            } => (
                descriptor,
                contents,
                RetainedPlace::ThroughParameter(local(descriptor)),
            ),
            CallStorage::ThroughTwoHopParameter(route) => {
                initialized(&state[route.contents], node)?;
                (
                    route.descriptor,
                    route.contents,
                    RetainedPlace::ThroughTwoHopParameter {
                        parameter: local(route.descriptor),
                        argument: local(destination.argument),
                    },
                )
            }
            CallStorage::ThroughAlias { descriptor } => {
                match exact_target(state, destination.argument, node, budget)? {
                    ExactTarget::Local(target) => (
                        descriptor,
                        target,
                        RetainedPlace::ThroughAlias {
                            descriptor: local(descriptor),
                            target: local(target),
                        },
                    ),
                    ExactTarget::Caller {
                        parameter,
                        contents,
                    } => (
                        descriptor,
                        contents,
                        RetainedPlace::ThroughParameterAlias {
                            descriptor: local(descriptor),
                            parameter: local(parameter),
                        },
                    ),
                }
            }
        };
        initialized(&state[access], node)?;
        let mut loans = BTreeSet::new();
        include_loans(&mut loans, state, slots[contents].storage(contents), budget)?;
        for slot in destination
            .input
            .into_iter()
            .chain(destination.second_input)
        {
            initialized(&state[slot], node)?;
            include_loans(&mut loans, state, slots[slot].storage(slot), budget)?;
        }
        let local_store = if matches!(
            target,
            RetainedPlace::ThroughParameter(_)
                | RetainedPlace::ThroughTwoHopParameter { .. }
                | RetainedPlace::ThroughParameterAlias { .. }
        ) {
            match &state[contents] {
                State::Initialized(old)
                    if old.loans.iter().any(|l| l.kind.borrows_local_storage()) =>
                {
                    old.local_store
                }
                _ => loans
                    .iter()
                    .find(|l| l.kind.borrows_local_storage())
                    .map(|l| (node, l.site)),
            }
        } else {
            None
        };
        let held = Held {
            local_store,
            loans: loan_set(loans, budget)?,
            origin: if matches!(
                target,
                RetainedPlace::ThroughParameter(_)
                    | RetainedPlace::ThroughTwoHopParameter { .. }
                    | RetainedPlace::ThroughParameterAlias { .. }
            ) {
                ValueOrigin::RetainedStore(node)
            } else {
                ValueOrigin::Untracked
            },
            ..Held::default()
        };
        Some((target, contents, destination, held))
    } else {
        None
    };
    for &arg in &call.args {
        require_initialized(slots, state, arg, node, budget)?;
        forbid_active_escape(&state[arg], node)?;
        let storage = slots[arg].storage(arg);
        if matches!(
            call.result,
            CallResult::RetainsInputs
                | CallResult::RetainsRecordInput
                | CallResult::RetainsExclusiveInput
        ) && call.into.is_some()
        {
            include_loans(&mut retained, state, storage.clone(), budget)?;
        }
        budget.step(storage.len())?;
        state[storage].fill(State::Vacant);
    }
    if let Some(into) = call.into {
        let storage = slots[into].storage(into);
        budget.step(storage.len())?;
        state[storage].fill(State::Initialized(empty.clone()));
        state[into] = State::Initialized(Held {
            loans: loan_set(retained, budget)?,
            ..Held::default()
        });
    }
    Ok(
        if let Some((destination, contents, retention, held)) = contents {
            state[contents] = State::Initialized(held);
            if let Some(RetainedCallExtra::OptionBool) = retention.extra {
                budget.step(call.args.len())?;
                Operation::CallRetainingWithOptionBool {
                    callee: call.callee,
                    destination,
                    arguments: std::array::from_fn(|i| local(call.args[i])),
                    into: local(call.into.ok_or(Stop::Pending(node))?),
                }
            } else if retention.extra.is_some() {
                budget.step(call.args.len())?;
                budget.reserve(call.args.len())?;
                Operation::CallRetainingWithBool {
                    callee: call.callee,
                    destination,
                    arguments: call.args.iter().copied().map(local).collect(),
                    input: local(retention.input.ok_or(Stop::Pending(node))?),
                    second_input: retention.second_input.map(local),
                }
            } else if let Some(input) = retention.input {
                if let Some(second) = retention.second_input {
                    Operation::CallRetainingPair {
                        callee: call.callee,
                        destination,
                        inputs: [local(input), local(second)],
                    }
                } else {
                    Operation::CallRetaining {
                        callee: call.callee,
                        destination,
                        input: local(input),
                    }
                }
            } else {
                Operation::CallRetainingNoInput {
                    callee: call.callee,
                    destination,
                }
            }
        } else if matches!(call.result, CallResult::WriteLine | CallResult::Panic) {
            let [argument] = call.args.as_slice() else {
                return Err(Stop::Pending(node));
            };
            if matches!(call.result, CallResult::WriteLine) {
                Operation::WriteLine {
                    text: local(*argument),
                }
            } else {
                Operation::Panic {
                    message: local(*argument),
                }
            }
        } else if matches!(call.result, CallResult::AppendText) {
            let [target, text] = call.args.as_slice() else {
                return Err(Stop::Pending(node));
            };
            Operation::AppendText {
                target: local(*target),
                text: local(*text),
            }
        } else if matches!(call.result, CallResult::ScalarCopy) {
            let [argument] = call.args.as_slice() else {
                return Err(Stop::Pending(node));
            };
            Operation::CallScalarCopy {
                implementation: call.callee,
                argument: local(*argument),
                into: call.into.map(local),
            }
        } else if matches!(call.result, CallResult::RetainsExclusiveInput) {
            let [argument] = call.args.as_slice() else {
                return Err(Stop::Pending(node));
            };
            Operation::CallExclusiveView {
                callee: call.callee,
                argument: local(*argument),
                into: local(call.into.ok_or(Stop::Pending(node))?),
            }
        } else if matches!(call.result, CallResult::RetainsRecordInput) {
            let [argument] = call.args.as_slice() else {
                return Err(Stop::Pending(node));
            };
            Operation::CallBorrowingRecord {
                callee: call.callee,
                argument: local(*argument),
                into: local(call.into.ok_or(Stop::Pending(node))?),
            }
        } else if let Some(into) = call
            .into
            .filter(|&slot| slots[slot].scalar_borrow_temporary)
        {
            budget.step(call.args.len())?;
            budget.reserve(call.args.len())?;
            Operation::CallIntoTemporary {
                callee: call.callee,
                arguments: call.args.iter().copied().map(local).collect(),
                into: local(into),
            }
        } else {
            budget.step(call.args.len())?;
            budget.reserve(call.args.len())?;
            Operation::Call {
                callee: call.callee,
                arguments: call.args.iter().copied().map(local).collect(),
                into: call.into.map(local),
            }
        },
    )
}
