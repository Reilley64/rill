use super::*;

pub(super) fn borrow<'a, 'g>(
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
    let Action::Borrow {
        from,
        into,
        exclusive,
        retained_target,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    require_initialized(slots, state, from, node, budget)?;
    conflict(
        slots,
        state,
        &live[pc],
        from,
        (node, Conflict::Access),
        if exclusive {
            Access::Exclusive
        } else {
            Access::Observe
        },
        budget,
    )?;
    let mut loans = BTreeSet::new();
    insert_loan(
        &mut loans,
        Loan {
            source: from,
            site: node,
            exclusive,
            kind: LoanKind::Backing,
        },
        budget,
    )?;
    if !retained_target {
        let mut include = |loan: Loan, budget: &mut Budget| {
            insert_loan(
                &mut loans,
                Loan {
                    kind: if loan.kind.borrows_local_storage() {
                        LoanKind::Contents
                    } else {
                        loan.kind
                    },
                    ..loan
                },
                budget,
            )
        };
        visit_loans(state, slots[from].storage(from), budget, &mut include)?;
        budget.step(1)?;
        if let Some(target) = initialized(&state[from], node)?.exact_target {
            let contents = target.contents_slot();
            let root = slots[contents].carried_loan_root(contents);
            visit_loans(state, slots[root].storage(root), budget, &mut include)?;
        }
    }
    state[into] = State::Initialized(Held {
        loans: loan_set(loans, budget)?,
        exact_target: retained_target.then_some(ExactTarget::Local(from)),
        ..Held::default()
    });
    Ok(Operation::Borrow {
        source: place_of(slots, module, from, budget)?,
        holder: place_of(slots, module, into, budget)?,
        exclusive,
    })
}

pub(super) fn reborrow<'a, 'g>(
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
    let Action::Reborrow {
        parent,
        into,
        exclusive,
        suspends,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    let held = initialized(&state[parent], node)?;
    let access = if exclusive || suspends {
        Access::Exclusive
    } else {
        Access::Observe
    };
    conflict(
        slots,
        state,
        &live[pc],
        parent,
        (node, Conflict::Access),
        access,
        budget,
    )?;
    let owner = slots[parent].carried_loan_root(parent);
    let loans = if suspends || owner != parent {
        let mut loans = BTreeSet::new();
        include_loans(&mut loans, state, slots[owner].storage(owner), budget)?;
        if suspends {
            insert_loan(
                &mut loans,
                Loan {
                    source: parent,
                    site: node,
                    exclusive: true,
                    kind: LoanKind::Suspension,
                },
                budget,
            )?;
        }
        loan_set(loans, budget)?
    } else {
        held.loans.clone()
    };
    state[into] = State::Initialized(Held {
        loans,
        exact_target: if exclusive { held.exact_target } else { None },
        ..Held::default()
    });
    Ok(Operation::Reborrow {
        parent: place_of(slots, module, parent, budget)?,
        holder: place_of(slots, module, into, budget)?,
        exclusive,
    })
}

pub(super) fn dereference<'a, 'g>(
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
    let Action::Dereference {
        from,
        path,
        into,
        explicit_copy,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    initialized(&state[from], node)?;
    conflict(
        slots,
        state,
        &live[pc],
        from,
        (node, Conflict::Access),
        Access::Observe,
        budget,
    )?;
    if let Some(into) = into {
        let region = slots[into].storage(into);
        if region.len() == 1 {
            state[into] = State::Initialized(empty.clone());
        } else {
            budget.step(region.len())?;
            for member in region {
                state[member] = State::Initialized(empty.clone());
            }
        }
    }
    Ok(if let Some(into) = into.filter(|_| explicit_copy) {
        Operation::CopyReferent {
            from: place_of(slots, module, from, budget)?,
            into: place_of(slots, module, into, budget)?,
        }
    } else {
        budget.reserve(path.steps().len())?;
        let into = match into {
            Some(slot) => Some(place_of(slots, module, slot, budget)?),
            None => None,
        };
        Operation::Dereference {
            from: place_of(slots, module, from, budget)?,
            path,
            into,
        }
    })
}

pub(super) fn bind_borrowed_member<'a, 'g>(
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
    let Action::BindBorrowedMember {
        descriptor,
        projection,
        into,
        binding,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    let held = initialized(&state[descriptor], node)?;
    let transfers = binding == BorrowedMemberBinding::ExclusiveView;
    conflict(
        slots,
        state,
        &live[pc],
        descriptor,
        (node, Conflict::Access),
        if transfers {
            Access::Exclusive
        } else {
            Access::Observe
        },
        budget,
    )?;
    state[into] = State::Initialized(borrowed_member_value(
        binding, held, descriptor, node, budget,
    )?);
    if transfers {
        state[descriptor] = State::Vacant;
    }
    Ok(Operation::BindBorrowedMember {
        descriptor: place_of(slots, module, descriptor, budget)?,
        projection,
        into: place_of(slots, module, into, budget)?,
        binding,
    })
}
