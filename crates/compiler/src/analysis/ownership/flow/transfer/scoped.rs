use super::*;

pub(super) fn form_list_arrow<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, .. } = step;
    let Action::FormListArrow {
        capture,
        into,
        mode,
    } = step.action
    else {
        unreachable!("dispatched on this action")
    };
    let staged = initialized(&state[capture], node)?;
    state[into] = State::Initialized(Held {
        loans: staged.loans.clone(),
        callable_owner: Some(CallableOwner::ListArrow(node)),
        ..Held::default()
    });
    state[capture] = State::Vacant;
    Ok(Operation::FormClosure {
        closure: place_of(slots, module, into, budget)?.root,
        capture: place_of(slots, module, capture, budget)?.root,
        mode,
    })
}

pub(super) fn form_scoped_value_arrow<'a, 'g>(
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
    let Step { pc, node, .. } = step;
    let Action::FormScopedValueArrow { capture, into } = step.action else {
        unreachable!("dispatched on this action")
    };
    if !matches!(state[into], State::Vacant) {
        return Err(Stop::Pending(node));
    }
    if let Some(from) = capture {
        require_initialized(slots, state, from, node, budget)?;
        conflict(
            slots,
            state,
            &live[pc],
            from,
            (node, Conflict::Access),
            Access::Observe,
            budget,
        )?;
        if initialized(&state[from], node)? != &Held::default() {
            return Err(Stop::Pending(node));
        }
    }
    state[into] = State::Initialized(Held {
        callable_owner: Some(CallableOwner::ScopedValue(slots[into].node)),
        ..Held::default()
    });
    Ok(Operation::FormScopedValueArrow {
        environment: place_of(slots, module, into, budget)?,
        capture: capture
            .map(|slot| place_of(slots, module, slot, budget))
            .transpose()?,
    })
}

pub(super) fn check_scoped_reference_results<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    facts: &mut BuildFacts<'a, 'g>,
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { typed, module, .. } = *frame;
    let Step { node, .. } = step;
    let Action::CheckScopedReferenceResults {
        entries,
        body_depths,
    } = step.action
    else {
        unreachable!("dispatched on this action")
    };
    for stage in entries {
        budget.step(1)?;
        initialized(&state[stage], node)?;
    }
    build::check_scoped_reference_results(typed, module, facts.nodes(), node, body_depths, budget)?;
    Err(Stop::Pending(node))
}

pub(super) fn call_list_arrows<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        module,
        slots,
        live,
        list_arrow_pairs,
        ..
    } = *frame;
    let Step { pc, node, .. } = step;
    let empty = Held::default();
    let Action::CallListArrows {
        pair,
        receivers,
        into,
    } = step.action
    else {
        unreachable!("dispatched on this action")
    };
    let pair = &list_arrow_pairs[pair];
    budget.reserve(2)?;
    let mut invoke = |position: usize| -> ResultOf<ListArrowFrame<'g>> {
        let receiver = receivers[position];
        let body = &pair.children[position];
        let build::ArrowBody::List {
            incoming_backing,
            exclusive: false,
            mir,
        } = &body.body
        else {
            return Err(Stop::Pending(node));
        };
        let environment = place_of(slots, module, receiver, budget)?;
        let origin = environment.root;
        let held = initialized(&state[receiver], node)?;
        budget.step(1)?;
        if held.callable_owner != Some(CallableOwner::ListArrow(origin.node))
            || !matches!(held.loans.as_ref(), [Loan {
                        source, site, exclusive: false, kind: LoanKind::Backing,
                    }] if *source == body.source && *site == body.capture.root.node)
        {
            return Err(Stop::Pending(node));
        }
        require_initialized(slots, state, body.source, node, budget)?;
        for (slot, access) in [
            (receiver, Access::Exclusive),
            (body.source, Access::Observe),
        ] {
            conflict(
                slots,
                state,
                &live[pc],
                slot,
                (node, Conflict::Access),
                access,
                budget,
            )?;
        }
        state[receiver] = State::Moved(node);
        retire_loans(slots, state, &[receiver], budget)?;
        state[into + 1 + position] = State::Initialized(empty.clone());
        Ok(ListArrowFrame {
            origin,
            invocation: body.invocation,
            body_site: body.body_site,
            environment,
            capture: body.capture.clone(),
            backing: place_of(slots, module, body.source, budget)?,
            incoming_backing: incoming_backing.clone(),
            result: place_of(slots, module, into + 1 + position, budget)?,
            body: Arc::clone(mir),
        })
    };
    let slots = Box::new([invoke(0)?, invoke(1)?]);
    state[into] = State::Initialized(empty.clone());
    Ok(Operation::CallListArrows {
        implementation: pair.implementation,
        body: pair.body,
        slots,
    })
}
