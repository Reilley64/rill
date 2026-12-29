use super::*;

#[derive(Clone, Copy)]
pub(in crate::analysis::ownership) struct DeliveryShape {
    pub(in crate::analysis::ownership) flat: bool,
    pub(in crate::analysis::ownership) loop_delivery: bool,
    pub(in crate::analysis::ownership) forwarding_backedge: bool,
    pub(in crate::analysis::ownership) loop_owner: bool,
    pub(in crate::analysis::ownership) branching: bool,
    pub(in crate::analysis::ownership) calls_reached: usize,
    pub(in crate::analysis::ownership) call_block: Option<usize>,
}

pub(super) struct Admission<'a, 'g> {
    candidate: bool,
    replacement_candidate: bool,
    fresh_result: bool,
    delivery: DeliveryShape,
    displacement: Option<usize>,
    active_leaf: Option<&'g DeclarationId>,
    single_active_call: bool,
    active: bool,
    list_delivery_loop: Option<build::ListDeliveryLoop>,
    return_contract: Option<(&'g DeclarationId, &'a Type<'g>)>,
}

impl<'a, 'g> Admission<'a, 'g> {
    pub(super) fn new(build: &Build<'a, 'g, '_>, collect_trace: bool, active: bool) -> Self {
        let application_function =
            collect_trace && build.module.key.origin == crate::loader::Origin::Application;
        Self {
            candidate: application_function
                && !build.contract.retains_exclusive_bool
                && build.contract.retained.len() <= 1
                && !matches!(
                    build.contract.retained.values().next(),
                    Some(RetainedContents::TwoHop(_))
                ),
            replacement_candidate: application_function && build.contract.retained.is_empty(),
            fresh_result: false,
            delivery: DeliveryShape {
                flat: true,
                loop_delivery: false,
                forwarding_backedge: false,
                loop_owner: false,
                branching: false,
                calls_reached: 0,
                call_block: None,
            },
            displacement: None,
            active_leaf: None,
            single_active_call: true,
            active,
            list_delivery_loop: build.delivery.list_delivery_loop,
            return_contract: build.contract.return_contract,
        }
    }

    pub(super) fn screen_slots(&mut self, slots: &[Local<'_>], retained_is_empty: bool) {
        for slot in slots {
            if slot.reference_option.is_some()
                || matches!(
                    slot.cleanup,
                    StorageCleanup::DisposeOwnedListIterI32(_)
                        | StorageCleanup::DisposeListText(_)
                        | StorageCleanup::DisposeOwnedListIterText(_)
                        | StorageCleanup::DisposeListOptionText { .. }
                        | StorageCleanup::DisposeOwnedListIterOptionText(_)
                        | StorageCleanup::DisposeOwnedListIterRecordText(_)
                )
            {
                self.candidate = false;
                self.replacement_candidate = false;
            }
            self.delivery.loop_owner |= matches!(
                slot.cleanup,
                StorageCleanup::DisposeListI32(_) | StorageCleanup::ReleaseGuard(_)
            );
            self.fresh_result |= matches!(slot.cleanup, StorageCleanup::FreshBoolResult(_));
            self.candidate = self.candidate
                && slot.projection.is_none()
                && slot.members == 0
                && slot.custom_disposer.is_none()
                && matches!(
                    slot.cleanup,
                    StorageCleanup::End
                        | StorageCleanup::Drop
                        | StorageCleanup::DisposeListI32(_)
                        | StorageCleanup::ReleaseGuard(_)
                        | StorageCleanup::FreshBoolResult(_)
                );
        }
        self.candidate &=
            !self.delivery.loop_owner || (self.list_delivery_loop.is_some() && retained_is_empty);
    }

    pub(super) fn screen_parameter(&mut self, parameter: &Local<'_>) {
        self.candidate &= !matches!(parameter.cleanup, StorageCleanup::FreshBoolResult(_));
    }

    pub(super) fn end_candidate(&mut self) {
        self.candidate = false;
    }

    pub(super) fn observe(
        &mut self,
        (action, edges, node): (Action<'_>, Edges, NodeId),
        block: usize,
        slots: &[Local<'_>],
        calls: &[Call<'_, '_>],
        indexed: bool,
        budget: &mut Budget,
    ) -> ResultOf<()> {
        if self.active && matches!(action, Action::BudgetBackedge { .. }) {
            self.single_active_call = false;
        }
        if self.delivery.loop_owner
            && self.candidate
            && let Some(build::ListDeliveryLoop {
                node: loop_node,
                test,
            }) = self.list_delivery_loop
        {
            self.candidate = !matches!(action, Action::Call(_))
                && (!matches!(action, Action::BudgetBackedge { .. }) || node == loop_node)
                && (!matches!(edges, Edges::Branch { .. } | Edges::BranchOn { .. })
                    || node == test);
        }
        if matches!(
            action,
            Action::CallListArrows { .. } | Action::ScopedJoin { .. }
        ) {
            self.candidate = false;
            self.replacement_candidate = false;
            self.single_active_call = false;
        }
        if self.candidate {
            self.delivery.flat &= flat_action(action.clone(), slots);
            self.fresh_result |= matches!(
                action,
                Action::ConstructVariant {
                    fresh_result_ok: true,
                    ..
                } | Action::ConstructResultError {
                    fresh_storage: Some(_),
                    ..
                }
            );
            if let Action::BudgetBackedge {
                forwarding_possible,
            } = action
            {
                self.delivery.loop_delivery = true;
                self.delivery.forwarding_backedge |= forwarding_possible;
            }
            self.delivery.branching |=
                matches!(edges, Edges::Branch { .. } | Edges::BranchOn { .. });
            if let Action::Call(index) = action.clone() {
                self.delivery.calls_reached += 1;
                self.delivery.call_block = Some(block);
                if let Some((id, _)) = self.return_contract {
                    let callee = calls[index].callee;
                    if callee.start == id.start && callee.kind == id.kind {
                        if indexed {
                            budget.step(id.module.path.len().checked_add(1).ok_or(Stop::Limit)?)?;
                        }
                        self.delivery.flat &= callee != id;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn after(&mut self, action: Action<'_>, operation: &Operation<'g>, block: usize) {
        if self.active
            && let Operation::Call { callee: id, .. } = operation
        {
            self.single_active_call &= self.active_leaf.replace(*id).is_none();
        }
        if self.replacement_candidate
            && matches!(action, Action::Displace { .. })
            && matches!(operation, Operation::Cleanup(actions)
                if matches!(actions.as_slice(), [Cleanup::InvokeDisposer { .. }]))
        {
            self.replacement_candidate = self.displacement.replace(block).is_none();
        }
    }

    pub(super) fn delivery(&self) -> Option<DeliveryShape> {
        let DeliveryShape {
            flat,
            loop_delivery,
            loop_owner,
            calls_reached,
            ..
        } = self.delivery;
        (self.candidate
            && (!loop_owner || (flat && loop_delivery))
            && (!self.fresh_result || loop_delivery || calls_reached != 0))
            .then_some(self.delivery)
    }

    pub(super) fn displacement(&self) -> Option<usize> {
        self.displacement.filter(|_| self.replacement_candidate)
    }

    pub(super) fn active_leaf(&self) -> Option<&'g DeclarationId> {
        self.active_leaf.filter(|_| self.single_active_call)
    }
}
