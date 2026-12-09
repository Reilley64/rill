use super::*;

pub(super) fn exit<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    effects: &mut Effects<'g>,
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        module,
        slots,
        callable_frame,
        cleanup_context,
        ..
    } = *frame;
    let Step { node, action, .. } = step;
    let local = |slot: Slot| slots[slot].place(module);
    let (Action::CheckCallableReturn(slot) | Action::Export(slot) | Action::StageScopedValue(slot)) =
        action
    else {
        unreachable!("dispatched on this action")
    };
    require_initialized(slots, state, slot, node, budget)?;
    let owner = initialized(&state[slot], node)?.callable_owner;
    forbid_active_escape(&state[slot], node)?;
    let mut escape: Option<Loan> = None;
    visit_loans(state, slots[slot].storage(slot), budget, |loan, _| {
        if loan.kind.borrows_local_storage() && escape.is_none_or(|old| loan.kind < old.kind) {
            escape = Some(loan);
        }
        Ok(())
    })?;
    if let Some(loan) = escape {
        return Err(Stop::Rejected {
            site: node,
            related: if callable_frame.is_some()
                || matches!(owner, Some(CallableOwner::Returned(_)))
                || slots[loan.source].projection.is_some()
                || loan.kind == LoanKind::ElementSlot
            {
                loan.site
            } else {
                slots[loan.source].node
            },
            kind: Conflict::Escape,
        });
    }
    if let Some(CallableFrame { layout, output }) = callable_frame {
        if slot != output || owner != Some(CallableOwner::Formal(layout)) {
            return Err(Stop::Pending(node));
        }
        if matches!(action, Action::CheckCallableReturn(_)) {
            return Ok(Operation::None);
        }
        effects.callable_exported = true;
    } else if matches!(
        owner,
        Some(CallableOwner::LocalExclusive(_) | CallableOwner::Returned(_))
    ) {
        return Err(Stop::Pending(node));
    }
    let operation = if matches!(action, Action::StageScopedValue(_)) {
        budget.step(1)?;
        let held = initialized(&state[slot], node)?;
        if slots[slot].members != 0
            || slots[slot].custom_disposer.is_some()
            || !held.loans.is_empty()
            || owner.is_some()
            || !matches!(
                slots[slot].cleanup,
                StorageCleanup::End | StorageCleanup::FreshBoolResult(_)
            )
        {
            return Err(Stop::Pending(node));
        }
        Operation::StageScopedValue {
            from: local(slot),
            retirement: cleanup_of(cleanup_context, slots[slot], held, node, budget)?,
        }
    } else {
        Operation::Export(local(slot))
    };
    let region = slots[slot].storage(slot);
    budget.step(region.len())?;
    state[region].fill(State::Vacant);
    Ok(operation)
}
