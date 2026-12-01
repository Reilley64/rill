use super::*;

pub(super) fn cleanup_scope<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        slots,
        live,
        cleanups,
        cleanup_context,
        remainder,
        ..
    } = *frame;
    let Step {
        pc, node, action, ..
    } = step;
    let (Action::Cleanup(index) | Action::EndScope(index)) = action else {
        unreachable!("dispatched on this action")
    };
    Ok(Operation::Cleanup(cleanup_boundary(
        cleanup_context,
        slots,
        state,
        &cleanups[index],
        &live[pc],
        (
            node,
            Boundary::End {
                lexical: matches!(action, Action::EndScope(_)),
                remainder,
            },
        ),
        budget,
    )?))
}

pub(super) fn end<'a, 'g>(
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
    let Action::End(slot) = action else {
        unreachable!("dispatched on this action")
    };
    Ok(if matches!(state[slot], State::Initialized(_)) {
        conflict(
            slots,
            state,
            &live[pc],
            slot,
            (node, Conflict::Release),
            Access::EndScope,
            budget,
        )?;
        let ended = std::mem::replace(&mut state[slot], State::Vacant);
        retire_loans(slots, state, &[slot], budget)?;
        cleanup_operation(cleanup_context, slots[slot], ended, node, budget)?
    } else {
        state[slot] = State::Vacant;
        Operation::None
    })
}
