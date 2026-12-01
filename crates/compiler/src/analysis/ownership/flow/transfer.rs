use super::*;
use crate::analysis::ownership::Frame as LoweringFrame;

pub(super) struct Frame<'r, 'a, 'g> {
    pub(super) typed: &'a TypedReport<'g>,
    pub(super) module: &'g Module,
    pub(super) slots: &'r [Local<'g>],
    pub(super) calls: &'r [Call<'a, 'g>],
    pub(super) live: &'r [BTreeSet<Slot>],
    pub(super) params: &'r [Slot],
    pub(super) retained: &'r BTreeMap<Slot, RetainedContents>,
    pub(super) retains_exclusive_bool: bool,
    pub(super) cleanups: &'r [Vec<Slot>],
    pub(super) body_scope: Option<usize>,
    pub(super) list_arrow_pairs: &'r [build::ListArrowPair<'g>],
    pub(super) incoming_list_arrow: Option<IncomingListArrow>,
    pub(super) copied_origins: &'r BTreeSet<NodeId>,
    pub(super) declared_shared_frame: bool,
    pub(super) callable_frame: Option<CallableFrame>,
    pub(super) active: Option<DisposerFrame>,
    pub(super) unsupported_cleanup: &'r [Slot],
    pub(super) disposer: build::DisposerLookup<'a, 'g>,
    pub(super) cleanup_context: CleanupContext<'a, 'g>,
    pub(super) remainder: Option<Slot>,
    pub(super) indexed: bool,
}

impl<'r, 'a, 'g> Frame<'r, 'a, 'g> {
    pub(super) fn cancellation(&self) -> CancellationFrame<'r, 'g>
    where
        'a: 'r,
    {
        CancellationFrame {
            module: self.module,
            disposer: Some(self.disposer),
            slots: self.slots,
            locals: self.body_scope.map_or(&[], |scope| &self.cleanups[scope]),
            params: self.params,
            retained: self.retained,
            indexed: self.indexed,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Step<'g> {
    pub(super) pc: Pc,
    pub(super) node: NodeId,
    pub(super) site: Site<'g>,
    pub(super) edges: Edges,
    pub(super) action: Action<'g>,
}

#[derive(Default)]
pub(super) struct Effects<'g> {
    pub(super) join_resume: Option<Pc>,
    pub(super) fresh_result_storage: Option<&'g std::path::Path>,
    pub(super) callable_exported: bool,
    pub(super) ends_candidate: bool,
}

pub(super) fn transfer<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut Vec<State>,
    facts: &mut BuildFacts<'a, 'g>,
    cache: Option<&mut QueryCache<'a, 'g>>,
    effects: &mut Effects<'g>,
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        typed,
        module,
        slots,
        calls,
        live,
        retained,
        retains_exclusive_bool,
        cleanups,
        list_arrow_pairs,
        incoming_list_arrow,
        copied_origins,
        declared_shared_frame,
        callable_frame,
        active,
        unsupported_cleanup,
        disposer,
        cleanup_context,
        remainder,
        ..
    } = *frame;
    let Step {
        pc,
        node,
        site,
        edges,
        action,
    } = step;
    let dispose = disposer.dispose;
    let local = |slot: Slot| slots[slot].place(module);
    let empty = Held::default();
    if callable_frame.is_some() {
        budget.step(1 + unsupported_cleanup.len())?;
        if matches!(
            action,
            Action::Call(_)
                | Action::Dispose { .. }
                | Action::ConstructResultError { .. }
                | Action::WrapResultFailure { .. }
                | Action::DropResultFailure { .. }
                | Action::CopyClosure { .. }
                | Action::CallListArrows { .. }
                | Action::ScopedJoin { .. }
                | Action::InvokeClosurePair { .. }
                | Action::InvokeDeclaredShared { .. }
                | Action::InvokeMutableI32Cell { .. }
        ) || unsupported_cleanup
            .iter()
            .any(|&slot| matches!(state[slot], State::Initialized(_)))
        {
            return Err(Stop::Pending(node));
        }
    }
    Ok(match action {
        Action::None | Action::BudgetBackedge { .. } => Operation::None,
        Action::Init(slot) => {
            for field in slots[slot].storage(slot).skip(1) {
                budget.step(1)?;
                initialized(&state[field], node)?;
            }
            state[slot] = State::Initialized(empty.clone());
            Operation::Initialize(local(slot))
        }
        Action::BorrowStatic(slot) => {
            state[slot] = State::Initialized(empty.clone());
            Operation::BorrowStatic {
                holder: local(slot),
            }
        }
        Action::CommitList {
            first,
            count,
            into,
            backing,
            provider,
        } => {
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
                elements.push(local(first + index * width));
            }
            state[into] = State::Initialized(empty.clone());
            if scalars {
                Operation::CommitListI32 {
                    elements,
                    into: local(into),
                    backing,
                    provider,
                }
            } else if width == 1 {
                Operation::CommitListText {
                    elements,
                    into: local(into),
                    backing,
                    provider,
                }
            } else {
                Operation::CommitListRecordText {
                    elements,
                    into: local(into),
                    backing,
                    provider,
                }
            }
        }
        Action::OpenOwnedList {
            source,
            cursor,
            backing,
            source_backing,
            provider,
        } => {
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
            if matches!(
                slots[cursor].cleanup,
                StorageCleanup::DisposeOwnedListIterRecordText(_)
            ) {
                Operation::OpenOwnedListRecordText {
                    source: local(source),
                    cursor: local(cursor),
                    source_backing: source_backing.ok_or(Stop::Pending(node))?,
                    cursor_backing: backing,
                    provider,
                }
            } else if matches!(
                slots[cursor].cleanup,
                StorageCleanup::DisposeOwnedListIterOptionText(_)
            ) {
                Operation::OpenOwnedListOptionText {
                    source: local(source),
                    cursor: local(cursor),
                    source_backing: source_backing.ok_or(Stop::Pending(node))?,
                    cursor_backing: backing,
                    provider,
                }
            } else if let Some(source_backing) = source_backing {
                Operation::OpenOwnedListText {
                    source: local(source),
                    cursor: local(cursor),
                    source_backing,
                    cursor_backing: backing,
                    provider,
                }
            } else {
                Operation::OpenOwnedListI32 {
                    source: local(source),
                    cursor: local(cursor),
                    backing,
                    provider,
                }
            }
        }
        Action::AdvanceOwnedList {
            cursor,
            into,
            some,
            none,
            provider,
        } => {
            require_initialized(slots, state, cursor, node, budget)?;
            if let Some(slot) = into {
                let region = slots[slot].storage(slot);
                budget.step(region.len() - 1)?;
                if !state[region].iter().all(|s| matches!(s, State::Vacant)) {
                    return Err(Stop::Pending(node));
                }
            }
            if matches!(
                slots[cursor].cleanup,
                StorageCleanup::DisposeOwnedListIterRecordText(_)
            ) {
                Operation::AdvanceOwnedListRecordText {
                    cursor: local(cursor),
                    into: local(into.ok_or(Stop::Pending(node))?),
                    some,
                    none,
                    provider,
                }
            } else if matches!(
                slots[cursor].cleanup,
                StorageCleanup::DisposeOwnedListIterOptionText(_)
            ) {
                Operation::AdvanceOwnedListOptionText {
                    cursor: local(cursor),
                    into: local(into.ok_or(Stop::Pending(node))?),
                    some,
                    none,
                    provider,
                }
            } else if matches!(
                slots[cursor].cleanup,
                StorageCleanup::DisposeOwnedListIterText(_)
            ) {
                Operation::AdvanceOwnedListText {
                    cursor: local(cursor),
                    into: local(into.ok_or(Stop::Pending(node))?),
                    some,
                    none,
                    provider,
                }
            } else {
                Operation::AdvanceOwnedListI32 {
                    cursor: local(cursor),
                    into: into.map(local),
                    some,
                    none,
                    provider,
                }
            }
        }
        Action::Read { from, into } | Action::Move { from, into } => {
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
            if moves {
                Operation::Move {
                    from: local(from),
                    into: into.map(local),
                }
            } else {
                Operation::Copy {
                    from: local(from),
                    into: into.map(local),
                }
            }
        }
        Action::CheckRebuild { base, staged } => {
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
            Operation::None
        }
        Action::CheckNestedFieldBase(child) => {
            budget.step(2)?;
            initialized(&state[slots[child].owner], node)?;
            initialized(&state[child], node)?;
            Operation::None
        }
        Action::UnloweredRebuildRead(source) => {
            budget.step(1)?;
            initialized(&state[source], node)?;
            return Err(Stop::Pending(node));
        }
        Action::TestVariant { operand, success } => {
            initialized(&state[operand], node)?;
            Operation::TestVariant {
                operand: local(operand),
                success,
            }
        }
        Action::CopyOptionPayload { operand, into } => {
            initialized(&state[operand], node)?;
            state[into] = State::Initialized(empty.clone());
            Operation::CopyOptionPayload {
                operand: local(operand),
                into: local(into),
            }
        }
        Action::TakeOptionPayload { operand, into } => {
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
            Operation::TakeOptionPayload {
                operand: local(operand),
                into: local(into),
            }
        }
        Action::EndEmptyOption(operand) => {
            initialized(&state[operand], node)?;
            state[operand] = State::Vacant;
            Operation::EndEmptyOption(local(operand))
        }
        Action::ConstructVariant {
            variant,
            payload,
            into,
            fresh_result_ok,
        } => {
            state[into] = if let Some(payload) = payload {
                initialized(&state[payload], node)?;
                let value = std::mem::replace(&mut state[payload], State::Vacant);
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
            Operation::ConstructVariant {
                variant,
                payload: payload.map(local),
                into: local(into),
            }
        }
        Action::ConstructResultError {
            constructor,
            variant,
            wrapper,
            payload,
            into,
            fresh_storage,
        } => {
            initialized(&state[payload], node)?;
            state[into] = std::mem::replace(&mut state[payload], State::Vacant);
            if let Some(storage) = fresh_storage
                && let State::Initialized(held) = &mut state[into]
            {
                held.origin = ValueOrigin::FreshResultErr(node);
                effects.fresh_result_storage = Some(storage);
            }
            Operation::ConstructResultError {
                constructor,
                variant,
                wrapper,
                payload: local(payload),
                into: local(into),
            }
        }
        Action::TakeResultSuccess { operand, into } => {
            initialized(&state[operand], node)?;
            state[operand] = State::Vacant;
            if let Some(into) = into {
                state[into] = State::Initialized(empty.clone());
            }
            Operation::TakeResultSuccess {
                operand: local(operand),
                into: into.map(local),
            }
        }
        Action::ForwardResultFailure {
            operand,
            into,
            variant,
            wrapper,
        } => {
            initialized(&state[operand], node)?;
            state[into] = std::mem::replace(&mut state[operand], State::Vacant);
            if let State::Initialized(held) = &mut state[into] {
                held.origin = ValueOrigin::Untracked;
            }
            Operation::ForwardResultFailure {
                operand: local(operand),
                into: local(into),
                variant,
                wrapper,
            }
        }
        Action::DropResultFailure {
            operand,
            variant,
            wrapper,
            storage_source,
        } => {
            initialized(&state[operand], node)?;
            state[operand] = State::Vacant;
            Operation::DropResultFailure {
                operand: local(operand),
                variant,
                wrapper,
                storage_source,
            }
        }
        Action::WrapResultFailure {
            operand,
            payload,
            into,
            variant,
            wrapper,
            origin,
            cause_display,
        } => {
            initialized(&state[operand], node)?;
            initialized(&state[payload], node)?;
            state[into] = std::mem::replace(&mut state[operand], State::Vacant);
            if let State::Initialized(held) = &mut state[into] {
                held.origin = ValueOrigin::Untracked;
            }
            state[payload] = State::Vacant;
            Operation::WrapResultFailure {
                operand: local(operand),
                payload: local(payload),
                into: local(into),
                variant,
                wrapper,
                origin,
                cause_display,
            }
        }
        Action::ForbiddenBorrowedMove(slot) => {
            initialized(&state[slot], node)?;
            return Err(Stop::Rejected {
                site: node,
                related: slots[slot].node,
                kind: Conflict::ForbiddenMove,
            });
        }
        Action::Borrow {
            from,
            into,
            exclusive,
            retained_target,
        } => {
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
            Operation::Borrow {
                source: local(from),
                holder: local(into),
                exclusive,
            }
        }
        Action::Reborrow {
            parent,
            into,
            exclusive,
            suspends,
        } => {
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
            Operation::Reborrow {
                parent: local(parent),
                holder: local(into),
                exclusive,
            }
        }
        Action::Dereference {
            from,
            into,
            explicit_copy,
        } => {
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
                state[into] = State::Initialized(empty.clone());
            }
            if let Some(into) = into.filter(|_| explicit_copy) {
                Operation::CopyReferent {
                    from: local(from),
                    into: local(into),
                }
            } else {
                Operation::Dereference(local(from))
            }
        }
        Action::BindBorrowedMember {
            descriptor,
            projection,
            into,
            binding,
        } => {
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
            Operation::BindBorrowedMember {
                descriptor: local(descriptor),
                projection,
                into: local(into),
                binding,
            }
        }
        Action::Call(index)
            if let CallResult::RetainsOptionCarrier(header) = calls[index].result =>
        {
            let call = &calls[index];
            let ([argument], Some(into)) = (call.args.as_slice(), call.into) else {
                return Err(Stop::Pending(node));
            };
            let argument = *argument;
            let actual = initialized(&state[argument], node)?;
            forbid_active_escape(&state[argument], node)?;
            if cache.is_none() {
                return Err(Stop::Pending(node));
            }
            let body = lower(
                typed,
                module,
                header,
                LoweringFrame::OrdinaryFunction,
                false,
                Some(facts.nodes()),
                Lowering {
                    budget,
                    cache: None,
                },
            )?;
            graph::visit_dependencies(&body.mir, budget, |_, edge, _| {
                Err(Stop::Pending(edge.site.node))
            })?;
            budget.reserve(1)?;
            state[into] = State::Initialized(Held {
                loans: actual.loans.clone(),
                ..Held::default()
            });
            state[argument] = State::Vacant;
            Operation::CallIntoTemporary {
                callee: call.callee,
                arguments: vec![local(argument)],
                into: local(into),
            }
        }
        Action::Call(index) if let CallResult::TransfersCallable(header) = calls[index].result => {
            let call = &calls[index];
            let ([argument], Some(into)) = (call.args.as_slice(), call.into) else {
                return Err(Stop::Pending(node));
            };
            let actual = initialized(&state[*argument], node)?;
            let (layout, exclusive) = match actual.callable_owner {
                Some(CallableOwner::Pair(layout)) => (layout, false),
                Some(CallableOwner::LocalExclusive(Some(layout))) => (layout, true),
                _ => return Err(Stop::Pending(node)),
            };
            budget.step(actual.loans.len())?;
            let backed = if exclusive {
                matches!(actual.loans.as_ref(),
                            [Loan { source, exclusive: true, kind: LoanKind::Backing, .. }]
                                if *source != *argument && matches!(state[*source], State::Initialized(_)))
            } else {
                !actual
                    .loans
                    .iter()
                    .any(|loan| loan.exclusive || loan.source == *argument)
            };
            if !backed || !matches!(state[into], State::Vacant) {
                return Err(Stop::Pending(node));
            }
            let cache = cache.ok_or(Stop::Pending(node))?;
            cache.share_target_nodes(module, facts, budget)?;
            let body = cache
                .callable_transfer(typed, module, header, layout, facts.nodes(), budget)
                .map_err(|stop| match stop {
                    Stop::Pending(_) => Stop::Pending(node),
                    _ => stop,
                })?;
            let loans = actual.loans.clone();
            state[*argument] = State::Vacant;
            state[into] = State::Initialized(Held {
                loans,
                callable_owner: Some(CallableOwner::Returned(layout)),
                ..Held::default()
            });
            effects.ends_candidate = true;
            Operation::CallCallableTransfer {
                callee: call.callee,
                argument: local(*argument),
                into: local(into),
                layout,
                body,
            }
        }
        Action::Call(index) => {
            let call = &calls[index];
            let mut retained = BTreeSet::new();
            let contents = if let Some(destination) = call.destination {
                let (access, contents, target) = match destination.storage {
                    CallStorage::Local(slot) => (slot, slot, RetainedPlace::Local(local(slot))),
                    CallStorage::ThroughParameter {
                        descriptor,
                        contents,
                    } => (
                        descriptor,
                        contents,
                        RetainedPlace::ThroughParameter(local(descriptor)),
                    ),
                    CallStorage::ThroughTwoHopParameter(route) => {
                        initialized(&state[route.contents], node)?;
                        (
                            route.descriptor,
                            route.contents,
                            RetainedPlace::ThroughTwoHopParameter {
                                parameter: local(route.descriptor),
                                argument: local(destination.argument),
                            },
                        )
                    }
                    CallStorage::ThroughAlias { descriptor } => {
                        match exact_target(state, destination.argument, node, budget)? {
                            ExactTarget::Local(target) => (
                                descriptor,
                                target,
                                RetainedPlace::ThroughAlias {
                                    descriptor: local(descriptor),
                                    target: local(target),
                                },
                            ),
                            ExactTarget::Caller {
                                parameter,
                                contents,
                            } => (
                                descriptor,
                                contents,
                                RetainedPlace::ThroughParameterAlias {
                                    descriptor: local(descriptor),
                                    parameter: local(parameter),
                                },
                            ),
                        }
                    }
                };
                initialized(&state[access], node)?;
                let mut loans = BTreeSet::new();
                include_loans(&mut loans, state, slots[contents].storage(contents), budget)?;
                for slot in destination
                    .input
                    .into_iter()
                    .chain(destination.second_input)
                {
                    initialized(&state[slot], node)?;
                    include_loans(&mut loans, state, slots[slot].storage(slot), budget)?;
                }
                let local_store = if matches!(
                    target,
                    RetainedPlace::ThroughParameter(_)
                        | RetainedPlace::ThroughTwoHopParameter { .. }
                        | RetainedPlace::ThroughParameterAlias { .. }
                ) {
                    match &state[contents] {
                        State::Initialized(old)
                            if old.loans.iter().any(|l| l.kind.borrows_local_storage()) =>
                        {
                            old.local_store
                        }
                        _ => loans
                            .iter()
                            .find(|l| l.kind.borrows_local_storage())
                            .map(|l| (node, l.site)),
                    }
                } else {
                    None
                };
                let held = Held {
                    local_store,
                    loans: loan_set(loans, budget)?,
                    origin: if matches!(
                        target,
                        RetainedPlace::ThroughParameter(_)
                            | RetainedPlace::ThroughTwoHopParameter { .. }
                            | RetainedPlace::ThroughParameterAlias { .. }
                    ) {
                        ValueOrigin::RetainedStore(node)
                    } else {
                        ValueOrigin::Untracked
                    },
                    ..Held::default()
                };
                Some((target, contents, destination, held))
            } else {
                None
            };
            for &arg in &call.args {
                require_initialized(slots, state, arg, node, budget)?;
                forbid_active_escape(&state[arg], node)?;
                let storage = slots[arg].storage(arg);
                if matches!(
                    call.result,
                    CallResult::RetainsInputs
                        | CallResult::RetainsRecordInput
                        | CallResult::RetainsExclusiveInput
                ) && call.into.is_some()
                {
                    include_loans(&mut retained, state, storage.clone(), budget)?;
                }
                budget.step(storage.len())?;
                state[storage].fill(State::Vacant);
            }
            if let Some(into) = call.into {
                let storage = slots[into].storage(into);
                budget.step(storage.len())?;
                state[storage].fill(State::Initialized(empty.clone()));
                state[into] = State::Initialized(Held {
                    loans: loan_set(retained, budget)?,
                    ..Held::default()
                });
            }
            if let Some((destination, contents, retention, held)) = contents {
                state[contents] = State::Initialized(held);
                if let Some(RetainedCallExtra::OptionBool) = retention.extra {
                    budget.step(call.args.len())?;
                    Operation::CallRetainingWithOptionBool {
                        callee: call.callee,
                        destination,
                        arguments: std::array::from_fn(|i| local(call.args[i])),
                        into: local(call.into.ok_or(Stop::Pending(node))?),
                    }
                } else if retention.extra.is_some() {
                    budget.step(call.args.len())?;
                    budget.reserve(call.args.len())?;
                    Operation::CallRetainingWithBool {
                        callee: call.callee,
                        destination,
                        arguments: call.args.iter().copied().map(local).collect(),
                        input: local(retention.input.ok_or(Stop::Pending(node))?),
                        second_input: retention.second_input.map(local),
                    }
                } else if let Some(input) = retention.input {
                    if let Some(second) = retention.second_input {
                        Operation::CallRetainingPair {
                            callee: call.callee,
                            destination,
                            inputs: [local(input), local(second)],
                        }
                    } else {
                        Operation::CallRetaining {
                            callee: call.callee,
                            destination,
                            input: local(input),
                        }
                    }
                } else {
                    Operation::CallRetainingNoInput {
                        callee: call.callee,
                        destination,
                    }
                }
            } else if matches!(call.result, CallResult::WriteLine | CallResult::Panic) {
                let [argument] = call.args.as_slice() else {
                    return Err(Stop::Pending(node));
                };
                if matches!(call.result, CallResult::WriteLine) {
                    Operation::WriteLine {
                        text: local(*argument),
                    }
                } else {
                    Operation::Panic {
                        message: local(*argument),
                    }
                }
            } else if matches!(call.result, CallResult::AppendText) {
                let [target, text] = call.args.as_slice() else {
                    return Err(Stop::Pending(node));
                };
                Operation::AppendText {
                    target: local(*target),
                    text: local(*text),
                }
            } else if matches!(call.result, CallResult::ScalarCopy) {
                let [argument] = call.args.as_slice() else {
                    return Err(Stop::Pending(node));
                };
                Operation::CallScalarCopy {
                    implementation: call.callee,
                    argument: local(*argument),
                    into: call.into.map(local),
                }
            } else if matches!(call.result, CallResult::RetainsExclusiveInput) {
                let [argument] = call.args.as_slice() else {
                    return Err(Stop::Pending(node));
                };
                Operation::CallExclusiveView {
                    callee: call.callee,
                    argument: local(*argument),
                    into: local(call.into.ok_or(Stop::Pending(node))?),
                }
            } else if matches!(call.result, CallResult::RetainsRecordInput) {
                let [argument] = call.args.as_slice() else {
                    return Err(Stop::Pending(node));
                };
                Operation::CallBorrowingRecord {
                    callee: call.callee,
                    argument: local(*argument),
                    into: local(call.into.ok_or(Stop::Pending(node))?),
                }
            } else if let Some(into) = call
                .into
                .filter(|&slot| slots[slot].scalar_borrow_temporary)
            {
                budget.step(call.args.len())?;
                budget.reserve(call.args.len())?;
                Operation::CallIntoTemporary {
                    callee: call.callee,
                    arguments: call.args.iter().copied().map(local).collect(),
                    into: local(into),
                }
            } else {
                Operation::Call(call.callee)
            }
        }
        Action::FormListArrow {
            capture,
            into,
            mode,
        } => {
            let staged = initialized(&state[capture], node)?;
            state[into] = State::Initialized(Held {
                loans: staged.loans.clone(),
                callable_owner: Some(CallableOwner::ListArrow(node)),
                ..Held::default()
            });
            state[capture] = State::Vacant;
            Operation::FormClosure {
                closure: local(into).root,
                capture: local(capture).root,
                mode,
            }
        }
        Action::FormScopedValueArrow { capture, into } => {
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
            Operation::FormScopedValueArrow {
                environment: local(into),
                capture: capture.map(local),
            }
        }
        Action::CheckScopedReferenceResults {
            entries,
            body_depths,
        } => {
            for stage in entries {
                budget.step(1)?;
                initialized(&state[stage], node)?;
            }
            build::check_scoped_reference_results(
                typed,
                module,
                facts.nodes(),
                node,
                body_depths,
                budget,
            )?;
            return Err(Stop::Pending(node));
        }
        Action::OverlappingScopedJoin { .. } => return Err(Stop::Pending(node)),
        Action::ScopedJoin {
            pair,
            receivers,
            into,
            role,
        } => {
            let Edges::Next(resume) = edges else {
                return Err(Stop::Pending(node));
            };
            if active.is_some() {
                return Err(Stop::Pending(node));
            }
            let mut ordinary_frames = || -> ResultOf<_> {
                let deferred;
                let frames = match pair {
                    ScopedFrames::FreshResult { .. } => return Err(Stop::Pending(node)),
                    ScopedFrames::Prepared(index) => &list_arrow_pairs[index],
                    ScopedFrames::DisjointExclusive {
                        sources,
                        tuple_depth,
                    } => {
                        deferred = build::reached_exclusive_pair(
                            typed,
                            module,
                            facts.nodes(),
                            node,
                            (sources, tuple_depth),
                            slots,
                            budget,
                        )?;
                        &deferred
                    }
                };
                budget.reserve(2)?;
                for (receiver, child) in receivers.into_iter().zip(&frames.children) {
                    if matches!(child.body, build::ArrowBody::Reference(_)) {
                        budget.step(1)?;
                        initialized(&state[receiver], node)?;
                    }
                    conflict(
                        slots,
                        state,
                        &live[pc],
                        receiver,
                        (node, Conflict::Access),
                        Access::Exclusive,
                        budget,
                    )?;
                    let exclusive = matches!(
                        child.body,
                        build::ArrowBody::List {
                            exclusive: true,
                            ..
                        }
                    );
                    conflict(
                        slots,
                        state,
                        &live[pc],
                        child.source,
                        (node, Conflict::Access),
                        if exclusive {
                            Access::ThroughExclusive(receiver)
                        } else {
                            Access::Observe
                        },
                        budget,
                    )?;
                }
                let mut frame = |i: usize| -> ResultOf<_> {
                    let child = &frames.children[i];
                    let environment = local(receivers[i]);
                    let (incoming_list_backing, exclusive, body) = match &child.body {
                        build::ArrowBody::List {
                            incoming_backing,
                            exclusive,
                            mir,
                        } => (Some(*incoming_backing), *exclusive, Arc::clone(mir)),
                        build::ArrowBody::Reference(ty) => (
                            None,
                            false,
                            build::lower_reference_child(
                                typed,
                                module,
                                child,
                                environment.root.node,
                                ty,
                                budget,
                            )?,
                        ),
                    };
                    Ok(ScopedJoinFrame {
                        origin: environment.root,
                        invocation: child.invocation,
                        body_site: child.body_site,
                        environment,
                        capture: Some(child.capture),
                        backing: Some(local(child.source)),
                        incoming_list_backing,
                        exclusive,
                        result: local(into + 1 + i),
                        body,
                        value: false,
                        result_origin: None,
                    })
                };
                Ok([frame(0)?, frame(1)?])
            };
            let parent = frame.cancellation();
            let frames_and_exit = if let ScopedFrames::FreshResult { tuple_depth } = pair {
                let before_commit = scoped_join::before_fresh_commit(
                    &parent, state, receivers, &live[pc], site, budget,
                )?;
                let frames = build::lower_fresh_scoped_children(
                    typed,
                    module,
                    facts.nodes(),
                    node,
                    tuple_depth,
                    std::array::from_fn(|i| (local(receivers[i]), local(into + 1 + i))),
                    budget,
                )?;
                (frames, Some(before_commit))
            } else {
                (ordinary_frames()?, None)
            };
            let (proof, resume, parent_state) = scoped_join::installed::check(
                &parent,
                state,
                (receivers, into),
                frames_and_exit,
                (site, resume),
                role,
                budget,
            )?;
            *state = parent_state;
            effects.join_resume = Some(resume);
            Operation::ScopedJoin(proof)
        }
        Action::CallListArrows {
            pair,
            receivers,
            into,
        } => {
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
                let environment = local(receiver);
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
                    capture: body.capture,
                    backing: local(body.source),
                    incoming_backing: *incoming_backing,
                    result: local(into + 1 + position),
                    body: Arc::clone(mir),
                })
            };
            let slots = Box::new([invoke(0)?, invoke(1)?]);
            state[into] = State::Initialized(empty.clone());
            Operation::CallListArrows {
                implementation: pair.implementation,
                body: pair.body,
                slots,
            }
        }
        Action::FormClosure {
            capture,
            second,
            into,
            mode,
            cell_addend,
            layout,
            local_exclusive,
        } => {
            let first = initialized(&state[capture], node)?;
            let loans = if let Some(second) = second {
                initialized(&state[second], node)?;
                let mut loans = BTreeSet::new();
                for slot in [capture, second] {
                    include_loans(&mut loans, state, slots[slot].storage(slot), budget)?;
                }
                loan_set(loans, budget)?
            } else {
                first.loans.clone()
            };
            let drop_of = |slot: Slot| {
                (slots[slot].cleanup == StorageCleanup::Drop).then_some(slots[slot].node)
            };
            let track_single =
                if second.is_none() && cell_addend.is_none() && !copied_origins.is_empty() {
                    budget.step(1)?;
                    copied_origins.contains(&node)
                } else {
                    false
                };
            let callable_owner = if local_exclusive {
                let transport = if let (Some(layout), Some(second)) = (layout, second) {
                    budget.step(1)?;
                    (matches!(
                        first.loans.as_ref(),
                        [Loan {
                            exclusive: true,
                            kind: LoanKind::Backing,
                            ..
                        }]
                    ) && initialized(&state[second], node)?.loans.is_empty())
                    .then_some(layout)
                } else {
                    None
                };
                Some(CallableOwner::LocalExclusive(transport))
            } else if track_single {
                Some(CallableOwner::LocalCapture(node))
            } else {
                layout.map(CallableOwner::Pair)
            };
            state[into] = State::Initialized(Held {
                loans,
                capture_drops: [drop_of(capture), second.and_then(drop_of)],
                callable_owner,
                pair_origin: (second.is_some() && !local_exclusive).then_some((node, mode)),
                single_body: match cell_addend {
                    Some(addend) => Some(Box::new(SingleBody::MutableCell(MutableCell {
                        origin: node,
                        field: slots[capture].node,
                        addend,
                    }))),
                    None => (declared_shared_frame
                        && second.is_none()
                        && !local_exclusive
                        && mode == InvocationMode::ReadOnly)
                        .then(|| Box::new(SingleBody::Scalar(node))),
                },
                ..Held::default()
            });
            state[capture] = State::Vacant;
            let closure = local(into).root;
            if let Some(second) = second {
                state[second] = State::Vacant;
                Operation::FormClosurePair {
                    closure,
                    captures: [local(capture).root, local(second).root],
                    mode,
                }
            } else {
                Operation::FormClosure {
                    closure,
                    capture: local(capture).root,
                    mode,
                }
            }
        }
        Action::CopyClosure { from, into } => {
            use crate::analysis::{
                scalars::{data::DataExpression, generics::CaptureCopyAction},
                typed::PrimitiveOperation,
            };
            budget.step(facts.nodes().len().checked_ilog2().unwrap_or(0) as usize + 1)?;
            let Some(NodeFactKind::Expression(value)) = facts.nodes().get(&node).map(|f| &f.kind)
            else {
                return Err(Stop::Pending(node));
            };
            let Some(DataExpression::CallableCopy(selection)) = &value.data else {
                return Err(Stop::Pending(node));
            };
            let source = initialized(&state[from], node)?;
            let origin = match source.callable_owner {
                Some(CallableOwner::LocalCapture(origin)) => Some(origin),
                Some(CallableOwner::Pair(_)) => source.pair_origin.map(|(origin, _)| origin),
                _ => None,
            };
            if origin != Some(selection.origin.node)
                || !source.loans.is_empty()
                || matches!(&state[into], State::Initialized(_))
            {
                return Err(Stop::Pending(node));
            }
            conflict(
                slots,
                state,
                &live[pc],
                from,
                (node, Conflict::Access),
                Access::Observe,
                budget,
            )?;
            let mut drops = [None; 2];
            let fields = selection.captures.len();
            if fields == 0 || fields > drops.len() {
                return Err(Stop::Pending(node));
            }
            budget.step(fields)?;
            budget.reserve(fields)?;
            let mut captures = Vec::with_capacity(fields);
            for (drop, capture) in drops.iter_mut().zip(&selection.captures) {
                let field = capture.site;
                let effect = match capture.action {
                    CaptureCopyAction::Scalar(p) => CaptureCopyEffect::Scalar {
                        field,
                        implementation: &p.implementation.id,
                        primitive: p.primitive,
                    },
                    CaptureCopyAction::Text { copy, dispose } => {
                        let (Some(copy), Some(dispose)) = (copy.binding, dispose.binding) else {
                            return Err(Stop::Pending(node));
                        };
                        if copy.operation != PrimitiveOperation::CopyText
                            || dispose.operation != PrimitiveOperation::DisposeText
                        {
                            return Err(Stop::Pending(node));
                        }
                        *drop = Some(field.node);
                        CaptureCopyEffect::Text {
                            field,
                            copy: copy.operation,
                            dispose: dispose.operation,
                        }
                    }
                };
                captures.push(effect);
            }
            if source.capture_drops != drops {
                return Err(Stop::Pending(node));
            }
            state[into] = State::Initialized(Held {
                capture_drops: drops,
                callable_owner: source.callable_owner,
                pair_origin: source.pair_origin,
                ..Held::default()
            });
            Operation::CopyClosure {
                from: local(from),
                into: local(into),
                origin: selection.origin,
                captures,
            }
        }
        Action::InvokeMutableI32Cell { receiver, into } => {
            let Some(SingleBody::MutableCell(cell)) = initialized(&state[receiver], node)?
                .single_body
                .as_deref()
                .copied()
            else {
                return Err(Stop::Pending(node));
            };
            conflict(
                slots,
                state,
                &live[pc],
                receiver,
                (node, Conflict::Access),
                Access::Exclusive,
                budget,
            )?;
            state[into] = State::Initialized(empty.clone());
            Operation::InvokeMutableI32Cell {
                receiver: local(receiver),
                origin: site_at(module, cell.origin),
                field: site_at(module, cell.field),
                addend: cell.addend,
                into: local(into),
            }
        }
        Action::InvokeClosurePair {
            receiver,
            into,
            call,
        } => {
            let descriptor = initialized(&state[receiver], node)?;
            let owner = if descriptor.pair_origin.is_some() {
                receiver
            } else if matches!(call, PairCall::ReadOnly { .. })
                && descriptor.callable_owner.is_none()
                && !descriptor.loans.is_empty()
            {
                budget.step(facts.nodes().len().checked_ilog2().unwrap_or(0) as usize + 1)?;
                let invocation = facts
                    .nodes()
                    .get(&node)
                    .and_then(|fact| fact.callable.as_ref()?.invocation.as_deref())
                    .ok_or(Stop::Pending(node))?;
                if invocation.access != crate::analysis::scalars::data::Access::ReadOnly {
                    return Err(Stop::Pending(node));
                }
                shared_pair_owner(descriptor, node, budget)?
            } else {
                return Err(Stop::Pending(node));
            };
            let held = initialized(&state[owner], node)?;
            let (origin, mode) = held.pair_origin.ok_or(Stop::Pending(node))?;
            if matches!(call, PairCall::DeclaredOnce { .. }) && origin != slots[receiver].node {
                return Err(Stop::Pending(node));
            }
            let (kind, access) = if let PairCall::ReadOnly { typed_origin } = call {
                if mode != InvocationMode::ReadOnly
                    || typed_origin.is_some_and(|expected| origin != expected)
                    || held.capture_drops != [None, None]
                {
                    return Err(Stop::Pending(node));
                }
                (Conflict::Access, Access::Observe)
            } else {
                (Conflict::Release, Access::Exclusive)
            };
            let loans = held.loans.clone();
            conflict(
                slots,
                state,
                &live[pc],
                receiver,
                (node, kind),
                access,
                budget,
            )?;
            if owner != receiver {
                conflict(
                    slots,
                    state,
                    &live[pc],
                    owner,
                    (node, Conflict::Access),
                    Access::Observe,
                    budget,
                )?;
            }
            let storage = slots[into].storage(into);
            budget.step(storage.len())?;
            state[storage].fill(State::Initialized(empty.clone()));
            state[into] = State::Initialized(Held {
                loans,
                ..Held::default()
            });
            match call {
                PairCall::ReadOnly { .. } => Operation::InvokeReadOnlyClosurePair {
                    receiver: local(owner),
                    origin: site_at(module, origin),
                    into: local(into),
                },
                PairCall::Once => {
                    state[receiver] = State::Moved(node);
                    retire_loans(slots, state, &[receiver], budget)?;
                    Operation::InvokeClosurePair {
                        receiver: local(receiver),
                        origin: site_at(module, origin),
                        into: local(into),
                    }
                }
                PairCall::DeclaredOnce {
                    callee,
                    formal,
                    invocation,
                } => {
                    state[receiver] = State::Moved(node);
                    retire_loans(slots, state, &[receiver], budget)?;
                    Operation::InvokeDeclaredOnce {
                        callee,
                        formal: site_at(module, formal),
                        invocation: site_at(module, invocation),
                        argument: local(receiver),
                        origin: site_at(module, origin),
                        into: local(into),
                    }
                }
            }
        }
        Action::InvokeDeclaredShared {
            argument,
            into,
            callee,
            formal,
            invocation,
        } => {
            let descriptor = initialized(&state[argument], node)?;
            if descriptor.callable_owner.is_some()
                || descriptor.pair_origin.is_some()
                || descriptor.single_body.is_some()
            {
                return Err(Stop::Pending(node));
            }
            let owner = shared_pair_owner(descriptor, node, budget)?;
            let held = initialized(&state[owner], node)?;
            let Some(SingleBody::Scalar(origin)) = held.single_body.as_deref().copied() else {
                return Err(Stop::Pending(node));
            };
            if held.capture_drops != [None, None] || !held.loans.is_empty() {
                return Err(Stop::Pending(node));
            }
            for slot in [argument, owner] {
                conflict(
                    slots,
                    state,
                    &live[pc],
                    slot,
                    (node, Conflict::Access),
                    Access::Observe,
                    budget,
                )?;
            }
            state[into] = State::Initialized(empty.clone());
            state[argument] = State::Moved(node);
            retire_loans(slots, state, &[argument], budget)?;
            Operation::InvokeDeclaredShared {
                callee,
                formal: site_at(module, formal),
                invocation: site_at(module, invocation),
                argument: local(argument),
                receiver: local(owner),
                origin: site_at(module, origin),
                into: local(into),
            }
        }
        Action::Dispose {
            operand: slot,
            target,
        } => {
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
            if let Some(implementation) = implementation {
                budget.reserve(1)?;
                Operation::Cleanup(vec![Cleanup::InvokeDisposer {
                    operand: local(slot),
                    implementation,
                }])
            } else if let Some(release) = slots[slot].guard_release() {
                budget.reserve(1)?;
                Operation::Cleanup(vec![release.cleanup(local(slot))])
            } else if let StorageCleanup::DisposeListI32(disposal) = slots[slot].cleanup {
                budget.reserve(1)?;
                Operation::Cleanup(vec![disposal.cleanup(local(slot))])
            } else if let StorageCleanup::DisposeListText(disposal) = slots[slot].cleanup {
                budget.reserve(1)?;
                Operation::Cleanup(vec![Cleanup::DisposeListText {
                    operand: local(slot),
                    implementation: disposal.list.implementation,
                    bridge: disposal.list.bridge,
                    element: disposal.element,
                }])
            } else if let WrittenDisposal::Text(element) = target {
                Operation::DisposeText {
                    operand: local(slot),
                    element,
                }
            } else if let WrittenDisposal::Scalar(implementation) = target {
                Operation::CallScalarDispose {
                    implementation,
                    operand: local(slot),
                }
            } else if let WrittenDisposal::Descriptor = target {
                Operation::EndDescriptor {
                    operand: local(slot),
                }
            } else {
                Operation::Dispose {
                    callee: dispose.ok_or(Stop::Pending(node))?,
                    operand: local(slot),
                }
            }
        }
        Action::Displace { target, .. } => {
            let owner = slots[target].owner;
            if owner != target {
                budget.step(1)?;
                if !matches!(state[owner], State::Initialized(_)) {
                    return Err(Stop::Pending(node));
                }
            }
            if slots[target].needs_boundary_cleanup() {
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
                cleanup_operation(cleanup_context, slots[target], displaced, node, budget)?
            }
        }
        Action::Install { target, incoming } => {
            require_initialized(slots, state, incoming, node, budget)?;
            if slots[target].members != slots[incoming].members {
                return Err(Stop::Pending(node));
            }
            member_replacement_overlap(slots, state, target, incoming, node, budget)?;
            let storage = slots[target].storage(target);
            budget.step(storage.len())?;
            for member in storage {
                state[member] =
                    std::mem::replace(&mut state[incoming + (member - target)], State::Vacant);
            }
            Operation::Install {
                target: local(target),
                incoming: local(incoming),
            }
        }
        Action::ReadListI32 {
            view,
            index,
            into,
            owner,
            representation,
            provider,
        } => {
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
            Operation::ReadListI32 {
                view: local(view),
                backing: local(backing),
                exclusive,
                index,
                into: into.map(local),
                owner,
                representation,
                provider,
            }
        }
        Action::LookupListElement {
            list,
            index,
            into,
            lookup,
        } => {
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
            Operation::LookupListElement {
                list: local(list),
                index: match index {
                    ElementIndex::Literal(literal) => ElementIndex::Literal(literal),
                    ElementIndex::Local(key) => ElementIndex::Local(local(key)),
                },
                into: local(into),
                lookup,
            }
        }
        Action::EqualI32Literal {
            from,
            literal,
            into,
        } => {
            budget.step(1)?;
            require_initialized(slots, state, from, node, budget)?;
            if !matches!(state[into], State::Vacant) {
                return Err(Stop::Pending(node));
            }
            state[from] = State::Vacant;
            state[into] = State::Initialized(empty.clone());
            Operation::EqualI32Literal {
                from: local(from),
                literal,
                into: local(into),
            }
        }
        Action::CheckedI32Multiply { left, into, .. }
        | Action::CheckedI32Add { left, into, .. } => {
            let right = match action {
                Action::CheckedI32Add { right, .. } => Some(right),
                _ => None,
            };
            for operand in std::iter::once(left).chain(right) {
                require_initialized(slots, state, operand, node, budget)?;
                conflict(
                    slots,
                    state,
                    &live[pc],
                    operand,
                    (node, Conflict::Access),
                    Access::Observe,
                    budget,
                )?;
            }
            budget.step(1)?;
            if !matches!(state[into], State::Vacant) {
                return Err(Stop::Pending(node));
            }
            state[into] = State::Initialized(empty.clone());
            match action {
                Action::CheckedI32Multiply { literal, .. } => Operation::CheckedI32Multiply {
                    left: local(left),
                    literal,
                    into: local(into),
                },
                Action::CheckedI32Add { right, .. } => Operation::CheckedI32Add {
                    left: local(left),
                    right: local(right),
                    into: local(into),
                },
                _ => unreachable!(),
            }
        }
        Action::EqualI32 { left, right, into } => {
            require_initialized(slots, state, left, node, budget)?;
            require_initialized(slots, state, right, node, budget)?;
            if !matches!(state[into], State::Vacant) {
                return Err(Stop::Pending(node));
            }
            state[left] = State::Vacant;
            state[right] = State::Vacant;
            state[into] = State::Initialized(empty.clone());
            Operation::EqualI32 {
                left: local(left),
                right: local(right),
                into: local(into),
            }
        }
        Action::FormatI32Template { first, count, into } => {
            budget.step(count)?;
            budget.reserve(count)?;
            let mut holes = Vec::with_capacity(count);
            for scratch in first..first + count {
                require_initialized(slots, state, scratch, node, budget)?;
                holes.push(local(scratch));
            }
            if !matches!(state[into], State::Vacant) {
                return Err(Stop::Pending(node));
            }
            for scratch in &mut state[first..first + count] {
                *scratch = State::Vacant;
            }
            state[into] = State::Initialized(empty.clone());
            Operation::FormatI32Template {
                holes,
                into: local(into),
            }
        }
        Action::CopyThrough { descriptor, into } => {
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
                let loans =
                    if let Some(loans) = aggregate_carried_loans(state, slots, contents, budget)? {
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
            Operation::CopyThrough {
                descriptor: local(descriptor),
                into: into.map(local),
            }
        }
        Action::InstallThrough {
            descriptor,
            incoming,
        } => {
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
            Operation::InstallThrough {
                descriptor: local(descriptor),
                incoming: local(incoming),
            }
        }
        Action::InstallScalarThrough {
            descriptor,
            incoming,
        } => {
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
            Operation::InstallThrough {
                descriptor: local(descriptor),
                incoming: local(incoming),
            }
        }
        Action::InstallThroughTwoHop { route, incoming } => {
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
            Operation::InstallThroughTwoHop {
                parameter: local(route.descriptor),
                incoming: local(incoming),
            }
        }
        Action::CheckRetained => {
            check_retained(
                retained,
                state,
                (node, Conflict::Escape),
                retains_exclusive_bool,
                budget,
            )?;
            Operation::None
        }
        Action::CheckCallableReturn(slot)
        | Action::Export(slot)
        | Action::StageScopedValue(slot) => {
            require_initialized(slots, state, slot, node, budget)?;
            let owner = initialized(&state[slot], node)?.callable_owner;
            forbid_active_escape(&state[slot], node)?;
            let mut escape: Option<Loan> = None;
            visit_loans(state, slots[slot].storage(slot), budget, |loan, _| {
                if loan.kind.borrows_local_storage()
                    && escape.is_none_or(|old| loan.kind < old.kind)
                {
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
            operation
        }
        Action::Cleanup(index) | Action::EndScope(index) => Operation::Cleanup(cleanup_boundary(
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
        )?),
        Action::End(slot) => {
            if matches!(state[slot], State::Initialized(_)) {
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
            }
        }
    })
}
