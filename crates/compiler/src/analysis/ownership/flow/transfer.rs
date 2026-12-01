use super::*;

mod borrows;
mod callables;
mod calls;
mod carriers;
mod cleanup;
mod disposal;
mod exits;
mod lists;
mod scalars;
mod through;
mod values;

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
        live,
        list_arrow_pairs,
        callable_frame,
        active,
        unsupported_cleanup,
        ..
    } = *frame;
    let Step {
        pc,
        node,
        site,
        edges,
        action,
    } = step;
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
        Action::Init(_) => values::init(frame, step, state, budget)?,
        Action::BorrowStatic(_) => values::borrow_static(frame, step, state)?,
        Action::CommitList { .. } => lists::commit_list(frame, step, state, budget)?,
        Action::OpenOwnedList { .. } => lists::open_owned_list(frame, step, state, budget)?,
        Action::AdvanceOwnedList { .. } => lists::advance_owned_list(frame, step, state, budget)?,
        Action::Read { .. } | Action::Move { .. } => {
            values::read_or_move(frame, step, state, budget)?
        }
        Action::CheckRebuild { .. } => values::check_rebuild(frame, step, state, budget)?,
        Action::CheckNestedFieldBase(_) => {
            values::check_nested_field_base(frame, step, state, budget)?
        }
        Action::UnloweredRebuildRead(_) => values::unlowered_rebuild_read(step, state, budget)?,
        Action::TestVariant { .. } => carriers::test_variant(frame, step, state)?,
        Action::CopyOptionPayload { .. } => carriers::copy_option_payload(frame, step, state)?,
        Action::TakeOptionPayload { .. } => carriers::take_option_payload(frame, step, state)?,
        Action::EndEmptyOption(_) => carriers::end_empty_option(frame, step, state)?,
        Action::ConstructVariant { .. } => carriers::construct_variant(frame, step, state)?,
        Action::ConstructResultError { .. } => {
            carriers::construct_result_error(frame, step, state, effects)?
        }
        Action::TakeResultSuccess { .. } => carriers::take_result_success(frame, step, state)?,
        Action::ForwardResultFailure { .. } => {
            carriers::forward_result_failure(frame, step, state)?
        }
        Action::DropResultFailure { .. } => carriers::drop_result_failure(frame, step, state)?,
        Action::WrapResultFailure { .. } => carriers::wrap_result_failure(frame, step, state)?,
        Action::ForbiddenBorrowedMove(_) => carriers::forbidden_borrowed_move(frame, step, state)?,
        Action::Borrow { .. } => borrows::borrow(frame, step, state, budget)?,
        Action::Reborrow { .. } => borrows::reborrow(frame, step, state, budget)?,
        Action::Dereference { .. } => borrows::dereference(frame, step, state, budget)?,
        Action::BindBorrowedMember { .. } => {
            borrows::bind_borrowed_member(frame, step, state, budget)?
        }
        Action::Call(_) => calls::call(frame, step, state, facts, cache, effects, budget)?,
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
        Action::FormClosure { .. } => callables::form_closure(frame, step, state, budget)?,
        Action::CopyClosure { .. } => callables::copy_closure(frame, step, state, facts, budget)?,
        Action::InvokeMutableI32Cell { .. } => {
            callables::invoke_mutable_i32_cell(frame, step, state, budget)?
        }
        Action::InvokeClosurePair { .. } => {
            callables::invoke_closure_pair(frame, step, state, facts, budget)?
        }
        Action::InvokeDeclaredShared { .. } => {
            callables::invoke_declared_shared(frame, step, state, budget)?
        }
        Action::Dispose { .. } => disposal::dispose(frame, step, state, budget)?,
        Action::Displace { .. } => disposal::displace(frame, step, state, budget)?,
        Action::Install { .. } => disposal::install(frame, step, state, budget)?,
        Action::ReadListI32 { .. } => lists::read_list_i32(frame, step, state, budget)?,
        Action::LookupListElement { .. } => lists::lookup_list_element(frame, step, state, budget)?,
        Action::EqualI32Literal { .. } => scalars::equal_i32_literal(frame, step, state, budget)?,
        Action::CheckedI32Multiply { .. } | Action::CheckedI32Add { .. } => {
            scalars::checked_i32_arithmetic(frame, step, state, budget)?
        }
        Action::EqualI32 { .. } => scalars::equal_i32(frame, step, state, budget)?,
        Action::FormatI32Template { .. } => {
            scalars::format_i32_template(frame, step, state, budget)?
        }
        Action::CopyThrough { .. } => through::copy_through(frame, step, state, budget)?,
        Action::InstallThrough { .. } => through::install_through(frame, step, state, budget)?,
        Action::InstallScalarThrough { .. } => {
            through::install_scalar_through(frame, step, state, budget)?
        }
        Action::InstallThroughTwoHop { .. } => {
            through::install_through_two_hop(frame, step, state, budget)?
        }
        Action::CheckRetained => through::check_retained_action(frame, step, state, budget)?,
        Action::CheckCallableReturn(_) | Action::Export(_) | Action::StageScopedValue(_) => {
            exits::exit(frame, step, state, effects, budget)?
        }
        Action::Cleanup(_) | Action::EndScope(_) => {
            cleanup::cleanup_scope(frame, step, state, budget)?
        }
        Action::End(_) => cleanup::end(frame, step, state, budget)?,
    })
}
