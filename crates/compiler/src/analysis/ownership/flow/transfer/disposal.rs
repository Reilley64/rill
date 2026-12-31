use super::*;

pub(super) fn dispose<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        module,
        slots,
        live,
        types,
        ..
    } = *frame;
    let Step {
        pc, node, action, ..
    } = step;
    let dispose = types.dispose;
    let Action::Dispose {
        operand: slot,
        target,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    require_initialized(slots, state, slot, node, budget)?;
    forbid_custom_partial(slots, state, slot, node)?;
    forbid_active_escape(&state[slot], node)?;
    conflict(
        slots,
        state,
        &live[pc],
        slot,
        (node, Conflict::Release),
        Access::Exclusive,
        budget,
    )?;
    let implementation = owed_disposer(slots[slot], &state[slot]);
    let storage = slots[slot].storage(slot);
    budget.step(storage.len())?;
    state[storage].fill(State::Moved(node));
    retire_loans(slots, state, &[slot], budget)?;
    Ok(if let Some(implementation) = implementation {
        budget.reserve(1)?;
        Operation::Cleanup(vec![Cleanup::InvokeDisposer {
            operand: place_of(slots, module, slot, budget)?,
            implementation,
        }])
    } else if let Some(release) = slots[slot].guard_release() {
        budget.reserve(1)?;
        Operation::Cleanup(vec![
            release.cleanup(place_of(slots, module, slot, budget)?),
        ])
    } else if let StorageCleanup::DisposeListI32(disposal) = slots[slot].cleanup {
        budget.reserve(1)?;
        Operation::Cleanup(vec![
            disposal.cleanup(place_of(slots, module, slot, budget)?),
        ])
    } else if let StorageCleanup::DisposeListText(disposal) = slots[slot].cleanup {
        budget.reserve(1)?;
        Operation::Cleanup(vec![Cleanup::DisposeListText {
            operand: place_of(slots, module, slot, budget)?,
            implementation: disposal.list.implementation,
            bridge: disposal.list.bridge,
            element: disposal.element,
        }])
    } else if let WrittenDisposal::Text(element) = target {
        Operation::DisposeText {
            operand: place_of(slots, module, slot, budget)?,
            element,
        }
    } else if let WrittenDisposal::Scalar(implementation) = target {
        Operation::CallScalarDispose {
            implementation,
            operand: place_of(slots, module, slot, budget)?,
        }
    } else if let WrittenDisposal::Descriptor = target {
        Operation::EndDescriptor {
            operand: place_of(slots, module, slot, budget)?,
        }
    } else {
        Operation::Dispose {
            callee: dispose.ok_or(Stop::Pending(node))?,
            operand: place_of(slots, module, slot, budget)?,
        }
    })
}

pub(super) fn displace<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        slots,
        live,
        cleanup_context,
        ..
    } = *frame;
    let Step {
        pc, node, action, ..
    } = step;
    let Action::Displace { target, .. } = action else {
        unreachable!("dispatched on this action")
    };
    let owner = slots[target].owner;
    if owner != target {
        budget.step(1)?;
        if !matches!(state[owner], State::Initialized(_)) {
            return Err(Stop::Pending(node));
        }
    }
    Ok(if slots[target].needs_boundary_cleanup() {
        if disposal_origin(&state[target]).is_some() {
            return Err(Stop::Pending(node));
        }
        Operation::Cleanup(cleanup_boundary(
            cleanup_context,
            slots,
            state,
            &[target],
            &live[pc],
            (node, Boundary::Replacement),
            budget,
        )?)
    } else {
        conflict(
            slots,
            state,
            &live[pc],
            target,
            (node, Conflict::Release),
            Access::Exclusive,
            budget,
        )?;
        let displaced = std::mem::replace(&mut state[target], State::Vacant);
        retire_loans(slots, state, &[target], budget)?;
        cleanup_operation(cleanup_context, slots, target, displaced, node, budget)?
    })
}

pub(super) fn install<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let Action::Install { target, incoming } = action else {
        unreachable!("dispatched on this action")
    };
    require_initialized(slots, state, incoming, node, budget)?;
    if slots[target].members != slots[incoming].members {
        return Err(Stop::Pending(node));
    }
    member_replacement_overlap(slots, state, target, incoming, node, budget)?;
    let storage = slots[target].storage(target);
    budget.step(storage.len())?;
    for member in storage {
        state[member] = std::mem::replace(&mut state[incoming + (member - target)], State::Vacant);
    }
    Ok(Operation::Install {
        target: place_of(slots, module, target, budget)?,
        incoming: place_of(slots, module, incoming, budget)?,
    })
}
