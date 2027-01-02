use super::*;

#[derive(Clone, Copy)]
pub(in crate::analysis::ownership) struct FreshStorage<'g>(&'g std::path::Path);

impl std::fmt::Debug for FreshStorage<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl<'g> FreshStorage<'g> {
    pub(in crate::analysis::ownership) fn path(self) -> &'g std::path::Path {
        self.0
    }
}

pub(super) fn test_variant<'a, 'g>(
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
    let Action::TestVariant {
        operand,
        path,
        success,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    initialized(&state[operand], node)?;
    if !path.is_root() {
        conflict(
            slots,
            state,
            &live[pc],
            operand,
            (node, Conflict::Access),
            Access::Observe,
            budget,
        )?;
        budget.reserve(path.steps().len())?;
    }
    Ok(Operation::TestVariant {
        operand: place_of(slots, module, operand, budget)?,
        path,
        success,
    })
}

pub(super) fn copy_option_payload<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let empty = Held::default();
    let Action::CopyOptionPayload { operand, into } = action else {
        unreachable!("dispatched on this action")
    };
    initialized(&state[operand], node)?;
    state[into] = State::Initialized(empty.clone());
    Ok(Operation::CopyOptionPayload {
        operand: place_of(slots, module, operand, budget)?,
        into: place_of(slots, module, into, budget)?,
    })
}

pub(super) fn take_option_payload<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let empty = Held::default();
    let Action::TakeOptionPayload { operand, into } = action else {
        unreachable!("dispatched on this action")
    };
    initialized(&state[operand], node)?;
    let value = std::mem::replace(&mut state[operand], State::Vacant);
    state[into] = if matches!(
        slots[operand].reference_option,
        Some(ReferenceOption::Shared | ReferenceOption::Exclusive)
    ) {
        value
    } else {
        State::Initialized(empty.clone())
    };
    Ok(Operation::TakeOptionPayload {
        operand: place_of(slots, module, operand, budget)?,
        into: place_of(slots, module, into, budget)?,
    })
}

pub(super) fn end_empty_option<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let Action::EndEmptyOption(operand) = action else {
        unreachable!("dispatched on this action")
    };
    initialized(&state[operand], node)?;
    state[operand] = State::Vacant;
    Ok(Operation::EndEmptyOption(place_of(
        slots, module, operand, budget,
    )?))
}

pub(super) fn take_variant_payload<'a, 'g>(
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
    let Action::TakeVariantPayload {
        operand,
        variant,
        into,
        release,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    require_initialized(slots, state, operand, node, budget)?;
    forbid_custom_partial(slots, state, operand, node)?;
    conflict(
        slots,
        state,
        &live[pc],
        operand,
        (node, Conflict::Release),
        Access::Exclusive,
        budget,
    )?;
    let region = slots[operand].storage(operand);
    budget.step(region.len())?;
    for member in region {
        state[member] = State::Moved(node);
    }
    retire_loans(slots, state, &[operand], budget)?;
    let empty = Held::default();
    let mut targets = Vec::with_capacity(into.len());
    for (index, slot) in into {
        budget.reserve(1)?;
        let target = slots[slot].storage(slot);
        budget.step(target.len())?;
        for member in target {
            state[member] = State::Initialized(empty.clone());
        }
        targets.push((index, place_of(slots, module, slot, budget)?));
    }
    Ok(Operation::TakeVariantPayload {
        operand: place_of(slots, module, operand, budget)?,
        variant,
        into: targets,
        release,
    })
}

pub(super) fn construct_variant<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let empty = Held::default();
    let Action::ConstructVariant {
        variant,
        payload,
        into,
        fresh_result_ok,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    state[into] = if let Some(payload) = payload {
        initialized(&state[payload], node)?;
        let value = std::mem::replace(&mut state[payload], State::Vacant);
        for member in slots[payload].storage(payload).skip(1) {
            budget.step(1)?;
            if slots[member].parent != Some(payload) {
                continue;
            }
            let mut owns = false;
            for slot in slots[member].storage(member) {
                budget.step(1)?;
                owns |= matches!(slots[slot].cleanup, StorageCleanup::Drop);
            }
            if owns {
                for slot in slots[member].storage(member) {
                    state[slot] = State::Vacant;
                }
            }
        }
        if matches!(
            slots[into].reference_option,
            Some(ReferenceOption::Shared | ReferenceOption::Exclusive)
        ) {
            value
        } else {
            State::Initialized(empty.clone())
        }
    } else {
        State::Initialized(empty.clone())
    };
    if fresh_result_ok && let State::Initialized(held) = &mut state[into] {
        held.origin = ValueOrigin::FreshResultOk;
    }
    Ok(Operation::ConstructVariant {
        variant,
        payload: payload
            .map(|slot| place_of(slots, module, slot, budget))
            .transpose()?,
        into: place_of(slots, module, into, budget)?,
    })
}

pub(super) fn construct_result_error<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    effects: &mut Effects<'g>,
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let Action::ConstructResultError {
        constructor,
        variant,
        wrapper,
        payload,
        into,
        fresh_storage,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    initialized(&state[payload], node)?;
    state[into] = std::mem::replace(&mut state[payload], State::Vacant);
    if let Some(storage) = fresh_storage
        && let State::Initialized(held) = &mut state[into]
    {
        held.origin = ValueOrigin::FreshResultErr(node);
        effects.fresh_result_storage = Some(FreshStorage(storage));
    }
    Ok(Operation::ConstructResultError {
        constructor,
        variant,
        wrapper,
        payload: place_of(slots, module, payload, budget)?,
        into: place_of(slots, module, into, budget)?,
    })
}

pub(super) fn take_result_success<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let empty = Held::default();
    let Action::TakeResultSuccess { operand, into } = action else {
        unreachable!("dispatched on this action")
    };
    initialized(&state[operand], node)?;
    state[operand] = State::Vacant;
    if let Some(into) = into {
        state[slots[into].storage(into)].fill(State::Initialized(empty.clone()));
    }
    Ok(Operation::TakeResultSuccess {
        operand: place_of(slots, module, operand, budget)?,
        into: into
            .map(|slot| place_of(slots, module, slot, budget))
            .transpose()?,
    })
}

pub(super) fn forward_result_failure<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let Action::ForwardResultFailure {
        operand,
        into,
        variant,
        wrapper,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    initialized(&state[operand], node)?;
    state[into] = std::mem::replace(&mut state[operand], State::Vacant);
    if let State::Initialized(held) = &mut state[into] {
        held.origin = ValueOrigin::Untracked;
    }
    Ok(Operation::ForwardResultFailure {
        operand: place_of(slots, module, operand, budget)?,
        into: place_of(slots, module, into, budget)?,
        variant,
        wrapper,
    })
}

pub(super) fn drop_result_failure<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let Action::DropResultFailure {
        operand,
        variant,
        wrapper,
        storage_source,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    initialized(&state[operand], node)?;
    state[operand] = State::Vacant;
    Ok(Operation::DropResultFailure {
        operand: place_of(slots, module, operand, budget)?,
        variant,
        wrapper,
        storage_source,
    })
}

pub(super) fn wrap_result_failure<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let Action::WrapResultFailure {
        operand,
        payload,
        into,
        variant,
        wrapper,
        origin,
        cause_display,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    initialized(&state[operand], node)?;
    initialized(&state[payload], node)?;
    state[into] = std::mem::replace(&mut state[operand], State::Vacant);
    if let State::Initialized(held) = &mut state[into] {
        held.origin = ValueOrigin::Untracked;
    }
    state[payload] = State::Vacant;
    Ok(Operation::WrapResultFailure {
        operand: place_of(slots, module, operand, budget)?,
        payload: place_of(slots, module, payload, budget)?,
        into: place_of(slots, module, into, budget)?,
        variant,
        wrapper,
        origin,
        cause_display,
    })
}

pub(super) fn forbidden_borrowed_move<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
) -> ResultOf<Operation<'g>> {
    let Frame { slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let Action::ForbiddenBorrowedMove(slot) = action else {
        unreachable!("dispatched on this action")
    };
    initialized(&state[slot], node)?;
    Err(Stop::Rejected {
        site: node,
        related: slots[slot].node,
        kind: Conflict::ForbiddenMove,
    })
}
