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
        arguments: vec![place_of(slots, module, argument, budget)?],
        into: place_of(slots, module, into, budget)?,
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
        argument: place_of(slots, module, *argument, budget)?,
        into: place_of(slots, module, into, budget)?,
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
    let empty = Held::default();
    let call = &calls[index];
    let mut retained = BTreeSet::new();
    let contents = if let Some(destination) = call.destination {
        let (access, contents, target) = match destination.storage {
            CallStorage::Local(slot) => (
                slot,
                slot,
                RetainedPlace::Local(place_of(slots, module, slot, budget)?),
            ),
            CallStorage::ThroughParameter {
                descriptor,
                contents,
            } => (
                descriptor,
                contents,
                RetainedPlace::ThroughParameter(place_of(slots, module, descriptor, budget)?),
            ),
            CallStorage::ThroughTwoHopParameter(route) => {
                initialized(&state[route.contents], node)?;
                (
                    route.descriptor,
                    route.contents,
                    RetainedPlace::ThroughTwoHopParameter {
                        parameter: place_of(slots, module, route.descriptor, budget)?,
                        argument: place_of(slots, module, destination.argument, budget)?,
                    },
                )
            }
            CallStorage::ThroughAlias { descriptor } => {
                match exact_target(state, destination.argument, node, budget)? {
                    ExactTarget::Local(target) => (
                        descriptor,
                        target,
                        RetainedPlace::ThroughAlias {
                            descriptor: place_of(slots, module, descriptor, budget)?,
                            target: place_of(slots, module, target, budget)?,
                        },
                    ),
                    ExactTarget::Caller {
                        parameter,
                        contents,
                    } => (
                        descriptor,
                        contents,
                        RetainedPlace::ThroughParameterAlias {
                            descriptor: place_of(slots, module, descriptor, budget)?,
                            parameter: place_of(slots, module, parameter, budget)?,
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
                    arguments: [
                        place_of(slots, module, call.args[0], budget)?,
                        place_of(slots, module, call.args[1], budget)?,
                        place_of(slots, module, call.args[2], budget)?,
                    ],
                    into: place_of(slots, module, call.into.ok_or(Stop::Pending(node))?, budget)?,
                }
            } else if retention.extra.is_some() {
                budget.step(call.args.len())?;
                budget.reserve(call.args.len())?;
                Operation::CallRetainingWithBool {
                    callee: call.callee,
                    destination,
                    arguments: call
                        .args
                        .iter()
                        .copied()
                        .map(|slot| place_of(slots, module, slot, budget))
                        .collect::<Result<Vec<_>, _>>()?,
                    input: place_of(
                        slots,
                        module,
                        retention.input.ok_or(Stop::Pending(node))?,
                        budget,
                    )?,
                    second_input: retention
                        .second_input
                        .map(|slot| place_of(slots, module, slot, budget))
                        .transpose()?,
                }
            } else if let Some(input) = retention.input {
                if let Some(second) = retention.second_input {
                    Operation::CallRetainingPair {
                        callee: call.callee,
                        destination,
                        inputs: [
                            place_of(slots, module, input, budget)?,
                            place_of(slots, module, second, budget)?,
                        ],
                    }
                } else {
                    Operation::CallRetaining {
                        callee: call.callee,
                        destination,
                        input: place_of(slots, module, input, budget)?,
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
                    text: place_of(slots, module, *argument, budget)?,
                }
            } else {
                Operation::Panic {
                    message: place_of(slots, module, *argument, budget)?,
                }
            }
        } else if matches!(call.result, CallResult::AppendText) {
            let [target, text] = call.args.as_slice() else {
                return Err(Stop::Pending(node));
            };
            Operation::AppendText {
                target: place_of(slots, module, *target, budget)?,
                text: place_of(slots, module, *text, budget)?,
            }
        } else if matches!(call.result, CallResult::ScalarCopy) {
            let [argument] = call.args.as_slice() else {
                return Err(Stop::Pending(node));
            };
            Operation::CallScalarCopy {
                implementation: call.callee,
                argument: place_of(slots, module, *argument, budget)?,
                into: call
                    .into
                    .map(|slot| place_of(slots, module, slot, budget))
                    .transpose()?,
            }
        } else if matches!(call.result, CallResult::RetainsExclusiveInput) {
            let [argument] = call.args.as_slice() else {
                return Err(Stop::Pending(node));
            };
            Operation::CallExclusiveView {
                callee: call.callee,
                argument: place_of(slots, module, *argument, budget)?,
                into: place_of(slots, module, call.into.ok_or(Stop::Pending(node))?, budget)?,
            }
        } else if matches!(call.result, CallResult::RetainsRecordInput) {
            let [argument] = call.args.as_slice() else {
                return Err(Stop::Pending(node));
            };
            Operation::CallBorrowingRecord {
                callee: call.callee,
                argument: place_of(slots, module, *argument, budget)?,
                into: place_of(slots, module, call.into.ok_or(Stop::Pending(node))?, budget)?,
            }
        } else if let Some(into) = call
            .into
            .filter(|&slot| slots[slot].scalar_borrow_temporary)
        {
            budget.step(call.args.len())?;
            budget.reserve(call.args.len())?;
            Operation::CallIntoTemporary {
                callee: call.callee,
                arguments: call
                    .args
                    .iter()
                    .copied()
                    .map(|slot| place_of(slots, module, slot, budget))
                    .collect::<Result<Vec<_>, _>>()?,
                into: place_of(slots, module, into, budget)?,
            }
        } else {
            Operation::Call {
                callee: call.callee,
                arguments: CallArguments::new(&call.args, slots, module, budget)?,
                into: call
                    .into
                    .map(|slot| place_of(slots, module, slot, budget))
                    .transpose()?,
            }
        },
    )
}
