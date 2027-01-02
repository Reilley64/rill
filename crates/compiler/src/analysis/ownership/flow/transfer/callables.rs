use super::*;

pub(super) fn form_closure<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        module,
        slots,
        copied_origins,
        declared_shared_frame,
        ..
    } = *frame;
    let Step { node, action, .. } = step;
    let Action::FormClosure {
        capture,
        second,
        into,
        mode,
        cell_addend,
        layout,
        local_exclusive,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    let first = initialized(&state[capture], node)?;
    let loans = if let Some(second) = second {
        initialized(&state[second], node)?;
        let mut loans = BTreeSet::new();
        for slot in [capture, second] {
            include_loans(&mut loans, state, slots[slot].storage(slot), budget)?;
        }
        loan_set(loans, budget)?
    } else {
        first.loans.clone()
    };
    let drop_of =
        |slot: Slot| (slots[slot].cleanup == StorageCleanup::Drop).then_some(slots[slot].node);
    let track_single = if second.is_none() && cell_addend.is_none() && !copied_origins.is_empty() {
        budget.step(1)?;
        copied_origins.contains(&node)
    } else {
        false
    };
    let callable_owner = if local_exclusive {
        let transport = if let (Some(layout), Some(second)) = (layout, second) {
            budget.step(1)?;
            (matches!(
                first.loans.as_ref(),
                [Loan {
                    exclusive: true,
                    kind: LoanKind::Backing,
                    ..
                }]
            ) && initialized(&state[second], node)?.loans.is_empty())
            .then_some(layout)
        } else {
            None
        };
        Some(CallableOwner::LocalExclusive(transport))
    } else if track_single {
        Some(CallableOwner::LocalCapture(node))
    } else {
        layout.map(CallableOwner::Pair)
    };
    state[into] = State::Initialized(Held {
        loans,
        capture_drops: [drop_of(capture), second.and_then(drop_of)],
        callable_owner,
        pair_origin: (second.is_some() && !local_exclusive).then_some((node, mode)),
        single_body: match cell_addend {
            Some(addend) => Some(Box::new(SingleBody::MutableCell(MutableCell {
                origin: node,
                field: slots[capture].node,
                addend,
            }))),
            None => (declared_shared_frame
                && second.is_none()
                && !local_exclusive
                && mode == InvocationMode::ReadOnly)
                .then(|| Box::new(SingleBody::Scalar(node))),
        },
        ..Held::default()
    });
    state[capture] = State::Vacant;
    let closure = place_of(slots, module, into, budget)?.root;
    Ok(if let Some(second) = second {
        state[second] = State::Vacant;
        Operation::FormClosurePair {
            closure,
            captures: [
                place_of(slots, module, capture, budget)?.root,
                place_of(slots, module, second, budget)?.root,
            ],
            mode,
        }
    } else {
        Operation::FormClosure {
            closure,
            capture: place_of(slots, module, capture, budget)?.root,
            mode,
        }
    })
}

pub(super) fn copy_closure<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    facts: &BuildFacts<'a, 'g>,
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        module,
        slots,
        live,
        ..
    } = *frame;
    let Step {
        pc, node, action, ..
    } = step;
    let Action::CopyClosure { from, into } = action else {
        unreachable!("dispatched on this action")
    };
    use crate::analysis::{
        scalars::{data::DataExpression, generics::CaptureCopyAction},
        typed::PrimitiveOperation,
    };
    budget.step(facts.nodes().len().checked_ilog2().unwrap_or(0) as usize + 1)?;
    let Some(NodeFactKind::Expression(value)) = facts.nodes().get(&node).map(|f| &f.kind) else {
        return Err(Stop::Pending(node));
    };
    let Some(DataExpression::CallableCopy(selection)) = &value.data else {
        return Err(Stop::Pending(node));
    };
    let source = initialized(&state[from], node)?;
    let origin = match source.callable_owner {
        Some(CallableOwner::LocalCapture(origin)) => Some(origin),
        Some(CallableOwner::Pair(_)) => source.pair_origin.map(|(origin, _)| origin),
        _ => None,
    };
    if origin != Some(selection.origin.node)
        || !source.loans.is_empty()
        || matches!(&state[into], State::Initialized(_))
    {
        return Err(Stop::Pending(node));
    }
    conflict(
        slots,
        state,
        &live[pc],
        from,
        (node, Conflict::Access),
        Access::Observe,
        budget,
    )?;
    let mut drops = [None; 2];
    let fields = selection.captures.len();
    if fields == 0 || fields > drops.len() {
        return Err(Stop::Pending(node));
    }
    budget.step(fields)?;
    budget.reserve(fields)?;
    let mut captures = Vec::with_capacity(fields);
    for (drop, capture) in drops.iter_mut().zip(&selection.captures) {
        let field = capture.site;
        let effect = match capture.action {
            CaptureCopyAction::Scalar(p) => CaptureCopyEffect::Scalar {
                field,
                implementation: &p.implementation.id,
                primitive: p.primitive,
            },
            CaptureCopyAction::Text { copy, dispose } => {
                let (Some(copy), Some(dispose)) = (copy.binding, dispose.binding) else {
                    return Err(Stop::Pending(node));
                };
                if copy.operation != PrimitiveOperation::CopyText
                    || dispose.operation != PrimitiveOperation::DisposeText
                {
                    return Err(Stop::Pending(node));
                }
                *drop = Some(field.node);
                CaptureCopyEffect::Text {
                    field,
                    copy: copy.operation,
                    dispose: dispose.operation,
                }
            }
        };
        captures.push(effect);
    }
    if source.capture_drops != drops {
        return Err(Stop::Pending(node));
    }
    state[into] = State::Initialized(Held {
        capture_drops: drops,
        callable_owner: source.callable_owner,
        pair_origin: source.pair_origin,
        ..Held::default()
    });
    Ok(Operation::CopyClosure {
        from: place_of(slots, module, from, budget)?,
        into: place_of(slots, module, into, budget)?,
        origin: selection.origin,
        captures,
    })
}

pub(super) fn invoke_mutable_i32_cell<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        module,
        slots,
        live,
        ..
    } = *frame;
    let Step {
        pc, node, action, ..
    } = step;
    let empty = Held::default();
    let Action::InvokeMutableI32Cell { receiver, into } = action else {
        unreachable!("dispatched on this action")
    };
    let Some(SingleBody::MutableCell(cell)) = initialized(&state[receiver], node)?
        .single_body
        .as_deref()
        .copied()
    else {
        return Err(Stop::Pending(node));
    };
    conflict(
        slots,
        state,
        &live[pc],
        receiver,
        (node, Conflict::Access),
        Access::Exclusive,
        budget,
    )?;
    state[into] = State::Initialized(empty.clone());
    Ok(Operation::InvokeMutableI32Cell {
        receiver: place_of(slots, module, receiver, budget)?,
        origin: site_at(module, cell.origin),
        field: site_at(module, cell.field),
        addend: cell.addend,
        into: place_of(slots, module, into, budget)?,
    })
}

pub(super) fn invoke_closure_pair<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    facts: &BuildFacts<'a, 'g>,
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        module,
        slots,
        live,
        ..
    } = *frame;
    let Step {
        pc, node, action, ..
    } = step;
    let empty = Held::default();
    let Action::InvokeClosurePair {
        receiver,
        into,
        call,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    let descriptor = initialized(&state[receiver], node)?;
    let owner = if descriptor.pair_origin.is_some() {
        receiver
    } else if matches!(call, PairCall::ReadOnly { .. })
        && descriptor.callable_owner.is_none()
        && !descriptor.loans.is_empty()
    {
        budget.step(facts.nodes().len().checked_ilog2().unwrap_or(0) as usize + 1)?;
        let invocation = facts
            .nodes()
            .get(&node)
            .and_then(|fact| fact.callable.as_ref()?.invocation.as_deref())
            .ok_or(Stop::Pending(node))?;
        if invocation.access != crate::analysis::scalars::data::Access::ReadOnly {
            return Err(Stop::Pending(node));
        }
        shared_pair_owner(descriptor, node, budget)?
    } else {
        return Err(Stop::Pending(node));
    };
    let held = initialized(&state[owner], node)?;
    let (origin, mode) = held.pair_origin.ok_or(Stop::Pending(node))?;
    if matches!(call, PairCall::DeclaredOnce { .. }) && origin != slots[receiver].node {
        return Err(Stop::Pending(node));
    }
    let (kind, access) = if let PairCall::ReadOnly { typed_origin } = call {
        if mode != InvocationMode::ReadOnly
            || typed_origin.is_some_and(|expected| origin != expected)
            || held.capture_drops != [None, None]
        {
            return Err(Stop::Pending(node));
        }
        (Conflict::Access, Access::Observe)
    } else {
        (Conflict::Release, Access::Exclusive)
    };
    let loans = held.loans.clone();
    conflict(
        slots,
        state,
        &live[pc],
        receiver,
        (node, kind),
        access,
        budget,
    )?;
    if owner != receiver {
        conflict(
            slots,
            state,
            &live[pc],
            owner,
            (node, Conflict::Access),
            Access::Observe,
            budget,
        )?;
    }
    let storage = slots[into].storage(into);
    budget.step(storage.len())?;
    state[storage].fill(State::Initialized(empty.clone()));
    state[into] = State::Initialized(Held {
        loans,
        ..Held::default()
    });
    Ok(match call {
        PairCall::ReadOnly { .. } => Operation::InvokeReadOnlyClosurePair {
            receiver: place_of(slots, module, owner, budget)?,
            origin: site_at(module, origin),
            into: place_of(slots, module, into, budget)?,
        },
        PairCall::Once => {
            state[receiver] = State::Moved(node);
            retire_loans(slots, state, &[receiver], budget)?;
            Operation::InvokeClosurePair {
                receiver: place_of(slots, module, receiver, budget)?,
                origin: site_at(module, origin),
                into: place_of(slots, module, into, budget)?,
            }
        }
        PairCall::DeclaredOnce {
            callee,
            formal,
            invocation,
        } => {
            state[receiver] = State::Moved(node);
            retire_loans(slots, state, &[receiver], budget)?;
            Operation::InvokeDeclaredOnce {
                callee,
                formal: site_at(module, formal),
                invocation: site_at(module, invocation),
                argument: place_of(slots, module, receiver, budget)?,
                origin: site_at(module, origin),
                into: place_of(slots, module, into, budget)?,
            }
        }
    })
}

pub(super) fn invoke_declared_shared<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        module,
        slots,
        live,
        ..
    } = *frame;
    let Step {
        pc, node, action, ..
    } = step;
    let empty = Held::default();
    let Action::InvokeDeclaredShared {
        argument,
        into,
        callee,
        formal,
        invocation,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    let descriptor = initialized(&state[argument], node)?;
    if descriptor.callable_owner.is_some()
        || descriptor.pair_origin.is_some()
        || descriptor.single_body.is_some()
    {
        return Err(Stop::Pending(node));
    }
    let owner = shared_pair_owner(descriptor, node, budget)?;
    let held = initialized(&state[owner], node)?;
    let Some(SingleBody::Scalar(origin)) = held.single_body.as_deref().copied() else {
        return Err(Stop::Pending(node));
    };
    if held.capture_drops != [None, None] || !held.loans.is_empty() {
        return Err(Stop::Pending(node));
    }
    for slot in [argument, owner] {
        conflict(
            slots,
            state,
            &live[pc],
            slot,
            (node, Conflict::Access),
            Access::Observe,
            budget,
        )?;
    }
    state[into] = State::Initialized(empty.clone());
    state[argument] = State::Moved(node);
    retire_loans(slots, state, &[argument], budget)?;
    Ok(Operation::InvokeDeclaredShared {
        callee,
        formal: site_at(module, formal),
        invocation: site_at(module, invocation),
        argument: place_of(slots, module, argument, budget)?,
        receiver: place_of(slots, module, owner, budget)?,
        origin: site_at(module, origin),
        into: place_of(slots, module, into, budget)?,
    })
}
