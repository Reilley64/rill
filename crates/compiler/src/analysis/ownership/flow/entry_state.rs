use super::*;

pub(super) fn entry_state(
    program: &build::Program<'_, '_>,
    contract: &FrameContract<'_, '_>,
    params: &[Slot],
    active: Option<DisposerFrame>,
    body: NodeId,
    budget: &mut Budget,
) -> ResultOf<(Vec<State>, Vec<Slot>)> {
    let slots = &program.slots;
    let empty = Held::default();
    budget.reserve(slots.len())?;
    let mut state: Vec<_> = slots.iter().map(|_| State::Vacant).collect();
    for &slot in params {
        let region = slots[slot].storage(slot);
        budget.step(region.len())?;
        state[region].fill(State::Initialized(empty.clone()));
        if let Some(option @ (ReferenceOption::Shared | ReferenceOption::Exclusive)) =
            slots[slot].reference_option
        {
            let exclusive = option == ReferenceOption::Exclusive;
            budget.reserve(1)?;
            state[slot] = State::Initialized(Held {
                loans: Arc::from([Loan {
                    source: slot,
                    site: slots[slot].node,
                    exclusive,
                    kind: if exclusive {
                        LoanKind::IncomingExclusive
                    } else {
                        LoanKind::IncomingSharedOptionBacking
                    },
                }]),
                ..Held::default()
            });
        }
    }
    for &source in &contract.incoming_shared_i32 {
        budget.step(1 + params.len().max(1).ilog2() as usize)?;
        if params.binary_search(&source).is_err() {
            return Err(Stop::Pending(body));
        }
        budget.reserve(1)?;
        state[source] = State::Initialized(Held {
            loans: Arc::from([Loan {
                source,
                site: slots[source].node,
                exclusive: false,
                kind: LoanKind::IncomingSharedI32,
            }]),
            ..Held::default()
        });
    }
    if let Some(IncomingListArrow {
        view,
        backing,
        exclusive,
    }) = contract.incoming_list_arrow
    {
        budget.reserve(1)?;
        state[view] = State::Initialized(Held {
            loans: Arc::from([Loan {
                source: backing,
                site: slots[view].node,
                exclusive,
                kind: LoanKind::Backing,
            }]),
            ..Held::default()
        });
    }
    let mut unsupported_cleanup = Vec::new();
    if let Some(CallableFrame { layout, .. }) = contract.callable_frame {
        budget.step(slots.len())?;
        for (slot, local) in slots.iter().enumerate() {
            if local.custom_disposer.is_some()
                || !matches!(local.cleanup, StorageCleanup::End | StorageCleanup::Drop)
            {
                budget.reserve(1)?;
                unsupported_cleanup.push(slot);
            }
        }
        let [formal] = params else {
            return Err(Stop::Pending(body));
        };
        budget.reserve(1)?;
        state[*formal] = State::Initialized(Held {
            callable_owner: Some(CallableOwner::Formal(layout)),
            loans: Arc::from([Loan {
                source: *formal,
                site: slots[*formal].node,
                exclusive: layout.0[0] == CallableField::ExclusiveBool,
                kind: LoanKind::IncomingCallableBacking,
            }]),
            ..Held::default()
        });
    }
    for &source in &contract.incoming_exclusive_bools {
        budget.step(1)?;
        budget.reserve(1)?;
        state[source] = State::Initialized(Held {
            loans: Arc::from([Loan {
                source,
                site: slots[source].node,
                exclusive: true,
                kind: LoanKind::IncomingExclusive,
            }]),
            ..Held::default()
        });
    }
    for (&parameter, &contents) in &contract.retained {
        budget.step(1)?;
        match contents {
            RetainedContents::OneHop(contents) => {
                state[parameter] = State::Initialized(Held {
                    exact_target: Some(ExactTarget::Caller {
                        parameter,
                        contents,
                    }),
                    ..Held::default()
                });
            }
            RetainedContents::TwoHop(contents) => {
                state[contents] = State::Initialized(empty.clone());
            }
        }
    }
    if let Some(frame) = active {
        state[frame.operand] = State::Initialized(Held {
            disposal_started_at: Some(slots[frame.operand].node),
            ..Held::default()
        });
    }
    Ok((state, unsupported_cleanup))
}
