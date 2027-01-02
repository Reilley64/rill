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
mod scoped;
mod through;
mod values;

pub(in crate::analysis::ownership) use carriers::FreshStorage;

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
    pub(super) types: &'r build::TypeQueries<'a, 'g>,
    pub(super) cleanup_context: CleanupContext<'r, 'a, 'g>,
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
            types: Some(self.types),
            slots: self.slots,
            locals: self.body_scope.map_or(&[], |scope| &self.cleanups[scope]),
            params: self.params,
            retained: self.retained,
            indexed: self.indexed,
        }
    }
}

#[derive(Clone)]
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
    pub(super) fresh_result_storage: Option<FreshStorage<'g>>,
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
        callable_frame,
        unsupported_cleanup,
        ..
    } = *frame;
    let node = step.node;
    let action = step.action.clone();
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
        Action::BorrowStatic { .. } => values::borrow_static(frame, step, state, budget)?,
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
        Action::TestVariant { .. } => carriers::test_variant(frame, step, state, budget)?,
        Action::CopyOptionPayload { .. } => {
            carriers::copy_option_payload(frame, step, state, budget)?
        }
        Action::TakeOptionPayload { .. } => {
            carriers::take_option_payload(frame, step, state, budget)?
        }
        Action::TakeVariantPayload { .. } => {
            carriers::take_variant_payload(frame, step, state, budget)?
        }
        Action::EndEmptyOption(_) => carriers::end_empty_option(frame, step, state, budget)?,
        Action::ConstructVariant { .. } => carriers::construct_variant(frame, step, state, budget)?,
        Action::ConstructResultError { .. } => {
            carriers::construct_result_error(frame, step, state, effects, budget)?
        }
        Action::TakeResultSuccess { .. } => {
            carriers::take_result_success(frame, step, state, budget)?
        }
        Action::ForwardResultFailure { .. } => {
            carriers::forward_result_failure(frame, step, state, budget)?
        }
        Action::DropResultFailure { .. } => {
            carriers::drop_result_failure(frame, step, state, budget)?
        }
        Action::WrapResultFailure { .. } => {
            carriers::wrap_result_failure(frame, step, state, budget)?
        }
        Action::ForbiddenBorrowedMove(_) => carriers::forbidden_borrowed_move(frame, step, state)?,
        Action::Borrow { .. } => borrows::borrow(frame, step, state, budget)?,
        Action::Reborrow { .. } => borrows::reborrow(frame, step, state, budget)?,
        Action::Dereference { .. } => borrows::dereference(frame, step, state, budget)?,
        Action::BindBorrowedMember { .. } => {
            borrows::bind_borrowed_member(frame, step, state, budget)?
        }
        Action::Call(_) => calls::call(frame, step, state, facts, cache, effects, budget)?,
        Action::FormListArrow { .. } => scoped::form_list_arrow(frame, step, state, budget)?,
        Action::FormScopedValueArrow { .. } => {
            scoped::form_scoped_value_arrow(frame, step, state, budget)?
        }
        Action::CheckScopedReferenceResults { .. } => {
            scoped::check_scoped_reference_results(frame, step, state, facts, budget)?
        }
        Action::OverlappingScopedJoin { .. } => return Err(Stop::Pending(node)),
        Action::ScopedJoin { .. } => {
            scoped_join::scoped_join(frame, step, state, facts, effects, budget)?
        }
        Action::CallListArrows { .. } => scoped::call_list_arrows(frame, step, state, budget)?,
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
        Action::CheckedI32Multiply { .. }
        | Action::CheckedI32Add { .. }
        | Action::CheckedI32Sub { .. }
        | Action::CheckedI32Div { .. }
        | Action::CheckedI32Rem { .. }
        | Action::CheckedI32Mul { .. } => {
            scalars::checked_i32_arithmetic(frame, step, state, budget)?
        }
        Action::NegateI32 { .. } => scalars::negate_i32(frame, step, state, budget)?,
        Action::NotBool { .. } => scalars::not_bool(frame, step, state, budget)?,
        Action::EqualI32 { .. }
        | Action::NotEqualI32 { .. }
        | Action::LessI32 { .. }
        | Action::LessEqI32 { .. }
        | Action::GreaterI32 { .. }
        | Action::GreaterEqI32 { .. } => scalars::equal_i32(frame, step, state, budget)?,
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
