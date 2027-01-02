use super::*;

pub(super) fn copy_through<'a, 'g>(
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
    let Action::CopyThrough { descriptor, into } = action else {
        unreachable!("dispatched on this action")
    };
    let target = exact_target(state, descriptor, node, budget)?;
    conflict(
        slots,
        state,
        &live[pc],
        descriptor,
        (node, Conflict::Access),
        Access::Observe,
        budget,
    )?;
    if let Some(into) = into {
        let contents = target.contents_slot();
        let loans = if let Some(loans) = aggregate_carried_loans(state, slots, contents, budget)? {
            loans
        } else {
            match &state[contents] {
                State::Initialized(value) => value.loans.clone(),
                State::Vacant => empty.loans.clone(),
                State::Moved(_) => return Err(Stop::Pending(node)),
            }
        };
        state[into] = State::Initialized(Held {
            loans,
            ..Held::default()
        });
    }
    Ok(Operation::CopyThrough {
        descriptor: place_of(slots, module, descriptor, budget)?,
        into: into
            .map(|slot| place_of(slots, module, slot, budget))
            .transpose()?,
    })
}

pub(super) fn install_through<'a, 'g>(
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
    let Action::InstallThrough {
        descriptor,
        incoming,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    let target = exact_target(state, descriptor, node, budget)?;
    let mut value = initialized(&state[incoming], node)?.clone();
    conflict(
        slots,
        state,
        &live[pc],
        descriptor,
        (node, Conflict::Access),
        Access::Exclusive,
        budget,
    )?;
    value.origin = if matches!(target, ExactTarget::Caller { .. }) {
        ValueOrigin::RetainedStore(node)
    } else {
        ValueOrigin::Untracked
    };
    value.local_store = if matches!(target, ExactTarget::Caller { .. }) {
        assigned_local_store(&value, node)
    } else {
        None
    };
    state[target.contents_slot()] = State::Initialized(value);
    state[incoming] = State::Vacant;
    Ok(Operation::InstallThrough {
        descriptor: place_of(slots, module, descriptor, budget)?,
        incoming: place_of(slots, module, incoming, budget)?,
    })
}

pub(super) fn install_scalar_through<'a, 'g>(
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
    let Action::InstallScalarThrough {
        descriptor,
        incoming,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    initialized(&state[descriptor], node)?;
    initialized(&state[incoming], node)?;
    conflict(
        slots,
        state,
        &live[pc],
        descriptor,
        (node, Conflict::Access),
        Access::Exclusive,
        budget,
    )?;
    state[incoming] = State::Vacant;
    Ok(Operation::InstallThrough {
        descriptor: place_of(slots, module, descriptor, budget)?,
        incoming: place_of(slots, module, incoming, budget)?,
    })
}

pub(super) fn install_through_two_hop<'a, 'g>(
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
    let Action::InstallThroughTwoHop { route, incoming } = action else {
        unreachable!("dispatched on this action")
    };
    initialized(&state[route.descriptor], node)?;
    initialized(&state[route.contents], node)?;
    let mut value = initialized(&state[incoming], node)?.clone();
    conflict(
        slots,
        state,
        &live[pc],
        route.descriptor,
        (node, Conflict::Access),
        Access::Exclusive,
        budget,
    )?;
    value.origin = ValueOrigin::RetainedStore(node);
    value.local_store = assigned_local_store(&value, node);
    state[route.contents] = State::Initialized(value);
    state[incoming] = State::Vacant;
    Ok(Operation::InstallThroughTwoHop {
        parameter: place_of(slots, module, route.descriptor, budget)?,
        incoming: place_of(slots, module, incoming, budget)?,
    })
}

pub(super) fn check_retained_action<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        retained,
        retains_exclusive_bool,
        ..
    } = *frame;
    let Step { node, .. } = step;
    check_retained(
        retained,
        state,
        (node, Conflict::Escape),
        retains_exclusive_bool,
        budget,
    )?;
    Ok(Operation::None)
}
