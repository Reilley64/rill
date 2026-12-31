use super::*;

pub(super) fn init<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let empty = Held::default();
    let Action::Init(slot) = action else {
        unreachable!("dispatched on this action")
    };
    for field in slots[slot].storage(slot).skip(1) {
        budget.step(1)?;
        initialized(&state[field], node)?;
    }
    state[slot] = State::Initialized(empty.clone());
    Ok(Operation::Initialize(place_of(
        slots, module, slot, budget,
    )?))
}

pub(super) fn borrow_static<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { action, .. } = step;
    let empty = Held::default();
    let Action::BorrowStatic { into, literal } = action else {
        unreachable!("dispatched on this action")
    };
    state[into] = State::Initialized(empty.clone());
    Ok(Operation::BorrowStatic {
        holder: place_of(slots, module, into, budget)?,
        literal: site_at(module, literal),
    })
}

pub(super) fn read_or_move<'a, 'g>(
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
    let (Action::Read { from, into } | Action::Move { from, into }) = action else {
        unreachable!("dispatched on this action")
    };
    require_initialized(slots, state, from, node, budget)?;
    let moves = matches!(action, Action::Move { .. }) || slots[from].moves;
    if moves {
        forbid_custom_partial(slots, state, from, node)?;
    }
    let kind = if moves {
        Conflict::Release
    } else {
        Conflict::Access
    };
    let access = if moves {
        Access::Exclusive
    } else {
        Access::Observe
    };
    conflict(slots, state, &live[pc], from, (node, kind), access, budget)?;
    if let Some(into) = into
        && slots[from].members != slots[into].members
    {
        return Err(Stop::Pending(node));
    }
    let carried = if into.is_some() {
        aggregate_carried_loans(state, slots, from, budget)?
    } else {
        None
    };
    let region = slots[from].storage(from);
    budget.step(region.len())?;
    for member in region {
        let mut held = if moves {
            std::mem::replace(&mut state[member], State::Moved(node))
        } else {
            state[member].clone()
        };
        if let Some(into) = into {
            if let (Some(loans), State::Initialized(value)) = (&carried, &mut held) {
                value.loans = loans.clone();
            }
            state[into + (member - from)] = held;
        }
    }
    if moves {
        retire_loans(slots, state, &[from], budget)?;
    }
    Ok(if moves {
        Operation::Move {
            from: place_of(slots, module, from, budget)?,
            into: into
                .map(|slot| place_of(slots, module, slot, budget))
                .transpose()?,
        }
    } else {
        Operation::Copy {
            from: place_of(slots, module, from, budget)?,
            into: into
                .map(|slot| place_of(slots, module, slot, budget))
                .transpose()?,
        }
    })
}

pub(super) fn check_rebuild<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { slots, live, .. } = *frame;
    let Step {
        pc, node, action, ..
    } = step;
    let Action::CheckRebuild { base, staged } = action else {
        unreachable!("dispatched on this action")
    };
    budget.step(1)?;
    initialized(&state[base], node)?;
    if let Some((first, count)) = staged {
        let region = slots[base].storage(base);
        budget.step(region.len() + count)?;
        for member in region.chain(first..first + count) {
            if !matches!(&state[member], State::Initialized(held)
                        if held.loans.is_empty() && held.exact_target.is_none())
            {
                return Err(Stop::Pending(node));
            }
        }
        forbid_active_escape(&state[base], node)?;
        conflict(
            slots,
            state,
            &live[pc],
            base,
            (node, Conflict::Release),
            Access::Exclusive,
            budget,
        )?;
    }
    Ok(Operation::None)
}

pub(super) fn check_nested_field_base<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let Action::CheckNestedFieldBase(child) = action else {
        unreachable!("dispatched on this action")
    };
    budget.step(2)?;
    initialized(&state[slots[child].owner], node)?;
    initialized(&state[child], node)?;
    Ok(Operation::None)
}

pub(super) fn unlowered_rebuild_read<'g>(
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Step { node, action, .. } = step;
    let Action::UnloweredRebuildRead(source) = action else {
        unreachable!("dispatched on this action")
    };
    budget.step(1)?;
    initialized(&state[source], node)?;
    Err(Stop::Pending(node))
}
