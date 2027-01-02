use super::*;

pub(super) fn commit_list<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let empty = Held::default();
    let Action::CommitList {
        first,
        count,
        into,
        backing,
        provider,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    if matches!(state[into], State::Initialized(_)) {
        return Err(Stop::Pending(node));
    }
    let width = slots[first].storage(first).len();
    let scalars = matches!(slots[into].cleanup, StorageCleanup::DisposeListI32(_));
    budget.step(count * width)?;
    budget.reserve(count)?;
    let mut elements = Vec::with_capacity(count);
    for (index, stage) in state[first..first + count * width]
        .chunks_mut(width)
        .enumerate()
    {
        for slot in stage.iter_mut() {
            initialized(slot, node)?;
            *slot = if scalars {
                State::Vacant
            } else {
                State::Moved(node)
            };
        }
        elements.push(place_of(slots, module, first + index * width, budget)?);
    }
    state[into] = State::Initialized(empty.clone());
    Ok(if scalars {
        Operation::CommitListI32 {
            elements,
            into: place_of(slots, module, into, budget)?,
            backing,
            provider,
        }
    } else if width == 1 {
        Operation::CommitListText {
            elements,
            into: place_of(slots, module, into, budget)?,
            backing,
            provider,
        }
    } else {
        Operation::CommitListRecordText {
            elements,
            into: place_of(slots, module, into, budget)?,
            backing,
            provider,
        }
    })
}

pub(super) fn open_owned_list<'a, 'g>(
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
    let Action::OpenOwnedList {
        source,
        cursor,
        backing,
        source_backing,
        provider,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    require_initialized(slots, state, source, node, budget)?;
    conflict(
        slots,
        state,
        &live[pc],
        source,
        (node, Conflict::Release),
        Access::Exclusive,
        budget,
    )?;
    state[source] = State::Moved(node);
    retire_loans(slots, state, &[source], budget)?;
    state[cursor] = State::Initialized(empty.clone());
    Ok(
        if matches!(
            slots[cursor].cleanup,
            StorageCleanup::DisposeOwnedListIterRecordText(_)
        ) {
            Operation::OpenOwnedListRecordText {
                source: place_of(slots, module, source, budget)?,
                cursor: place_of(slots, module, cursor, budget)?,
                source_backing: source_backing.ok_or(Stop::Pending(node))?,
                cursor_backing: backing,
                provider,
            }
        } else if matches!(
            slots[cursor].cleanup,
            StorageCleanup::DisposeOwnedListIterOptionText(_)
        ) {
            Operation::OpenOwnedListOptionText {
                source: place_of(slots, module, source, budget)?,
                cursor: place_of(slots, module, cursor, budget)?,
                source_backing: source_backing.ok_or(Stop::Pending(node))?,
                cursor_backing: backing,
                provider,
            }
        } else if let Some(source_backing) = source_backing {
            Operation::OpenOwnedListText {
                source: place_of(slots, module, source, budget)?,
                cursor: place_of(slots, module, cursor, budget)?,
                source_backing,
                cursor_backing: backing,
                provider,
            }
        } else {
            Operation::OpenOwnedListI32 {
                source: place_of(slots, module, source, budget)?,
                cursor: place_of(slots, module, cursor, budget)?,
                backing,
                provider,
            }
        },
    )
}

pub(super) fn advance_owned_list<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let Action::AdvanceOwnedList {
        cursor,
        into,
        some,
        none,
        provider,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    require_initialized(slots, state, cursor, node, budget)?;
    if let Some(slot) = into {
        let region = slots[slot].storage(slot);
        budget.step(region.len() - 1)?;
        if !state[region].iter().all(|s| matches!(s, State::Vacant)) {
            return Err(Stop::Pending(node));
        }
    }
    Ok(
        if matches!(
            slots[cursor].cleanup,
            StorageCleanup::DisposeOwnedListIterRecordText(_)
        ) {
            Operation::AdvanceOwnedListRecordText {
                cursor: place_of(slots, module, cursor, budget)?,
                into: place_of(slots, module, into.ok_or(Stop::Pending(node))?, budget)?,
                some,
                none,
                provider,
            }
        } else if matches!(
            slots[cursor].cleanup,
            StorageCleanup::DisposeOwnedListIterOptionText(_)
        ) {
            Operation::AdvanceOwnedListOptionText {
                cursor: place_of(slots, module, cursor, budget)?,
                into: place_of(slots, module, into.ok_or(Stop::Pending(node))?, budget)?,
                some,
                none,
                provider,
            }
        } else if matches!(
            slots[cursor].cleanup,
            StorageCleanup::DisposeOwnedListIterText(_)
        ) {
            Operation::AdvanceOwnedListText {
                cursor: place_of(slots, module, cursor, budget)?,
                into: place_of(slots, module, into.ok_or(Stop::Pending(node))?, budget)?,
                some,
                none,
                provider,
            }
        } else {
            Operation::AdvanceOwnedListI32 {
                cursor: place_of(slots, module, cursor, budget)?,
                into: into
                    .map(|slot| place_of(slots, module, slot, budget))
                    .transpose()?,
                some,
                none,
                provider,
            }
        },
    )
}

pub(super) fn read_list_i32<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        module,
        slots,
        live,
        incoming_list_arrow,
        ..
    } = *frame;
    let Step {
        pc, node, action, ..
    } = step;
    let empty = Held::default();
    let Action::ReadListI32 {
        view,
        index,
        into,
        owner,
        representation,
        provider,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    budget.step(1)?;
    let held = initialized(&state[view], node)?;
    let [
        Loan {
            source: backing,
            exclusive,
            kind: LoanKind::Backing,
            ..
        },
    ] = held.loans.as_ref()
    else {
        return Err(Stop::Pending(node));
    };
    let (backing, exclusive) = (*backing, *exclusive);
    if exclusive
        && incoming_list_arrow
            != Some(IncomingListArrow {
                view,
                backing,
                exclusive: true,
            })
    {
        return Err(Stop::Pending(node));
    }
    require_initialized(slots, state, backing, node, budget)?;
    conflict(
        slots,
        state,
        &live[pc],
        view,
        (node, Conflict::Access),
        Access::Observe,
        budget,
    )?;
    conflict(
        slots,
        state,
        &live[pc],
        backing,
        (node, Conflict::Access),
        if exclusive {
            Access::ThroughExclusive(view)
        } else {
            Access::Observe
        },
        budget,
    )?;
    if let Some(into) = into {
        state[into] = State::Initialized(empty.clone());
    }
    Ok(Operation::ReadListI32 {
        view: place_of(slots, module, view, budget)?,
        backing: place_of(slots, module, backing, budget)?,
        exclusive,
        index,
        into: into
            .map(|slot| place_of(slots, module, slot, budget))
            .transpose()?,
        owner,
        representation,
        provider,
    })
}

pub(super) fn lookup_list_element<'a, 'g>(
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
    let Action::LookupListElement {
        list,
        index,
        into,
        lookup,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    require_initialized(slots, state, list, node, budget)?;
    conflict(
        slots,
        state,
        &live[pc],
        list,
        (node, Conflict::Access),
        Access::Observe,
        budget,
    )?;
    if let ElementIndex::Local(key) = index {
        require_initialized(slots, state, key, node, budget)?;
    }
    let mut loans = BTreeSet::new();
    insert_loan(
        &mut loans,
        Loan {
            source: list,
            site: node,
            exclusive: false,
            kind: LoanKind::ElementSlot,
        },
        budget,
    )?;
    visit_loans(
        state,
        slots[list].storage(list),
        budget,
        |loan: Loan, budget: &mut Budget| {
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
        },
    )?;
    state[into] = State::Initialized(Held {
        loans: loan_set(loans, budget)?,
        ..Held::default()
    });
    Ok(Operation::LookupListElement {
        list: place_of(slots, module, list, budget)?,
        index: match index {
            ElementIndex::Literal(literal) => ElementIndex::Literal(literal),
            ElementIndex::Local(key) => ElementIndex::Local(place_of(slots, module, key, budget)?),
        },
        into: place_of(slots, module, into, budget)?,
        lookup,
    })
}
