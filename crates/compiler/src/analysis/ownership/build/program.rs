use super::*;

#[derive(Default)]
pub(in crate::analysis::ownership) struct Program<'a, 'g> {
    pub(in crate::analysis::ownership) slots: Vec<Local<'g>>,
    pub(in crate::analysis::ownership) code: Vec<Instruction<'g>>,
    pub(in crate::analysis::ownership) calls: Vec<Call<'a, 'g>>,
    pub(in crate::analysis::ownership) list_arrow_pairs: Vec<ListArrowPair<'g>>,
    pub(in crate::analysis::ownership) cleanups: Vec<Vec<Slot>>,
    pub(in crate::analysis::ownership) body_scope: Option<usize>,
    pub(in crate::analysis::ownership) observing_disposers: Vec<Slot>,
    pub(in crate::analysis::ownership) slot_types: Vec<(NodeId, Option<Type<'g>>)>,
}

impl<'g> Program<'_, 'g> {
    pub(super) fn embed_member(
        &mut self,
        root: Slot,
        child: Slot,
        projection: Projection<'g>,
        budget: &mut Budget,
    ) -> ResultOf<()> {
        budget.step(1)?;
        self.slots[child].projection = Some(projection);
        self.slots[root].moves |= self.slots[child].moves;
        for slot in self.slots[child].storage(child) {
            budget.step(1)?;
            self.slots[slot].owner = root;
        }
        Ok(())
    }

    pub(super) fn push_slot(&mut self, local: Local<'g>, ty: Option<Type<'g>>) -> Slot {
        let slot = self.slots.len();
        self.slot_types.push((local.node, ty));
        self.slots.push(local);
        slot
    }

    pub(super) fn set_slot_type(&mut self, slot: Slot, ty: &Type<'g>) {
        self.slot_types[slot].1.get_or_insert_with(|| ty.clone());
    }

    pub(super) fn allocate_slot(
        &mut self,
        (node, ty): (NodeId, Option<Type<'g>>),
        moves: bool,
        cleanup: StorageCleanup<'g>,
        reference_option: Option<ReferenceOption>,
        budget: &mut Budget,
    ) -> ResultOf<Slot> {
        budget.reserve(1)?;
        let slot = self.slots.len();
        Ok(self.push_slot(
            Local {
                node,
                owner: slot,
                projection: None,
                members: 0,
                reference_member: false,
                has_guard_field: false,
                custom_disposer: None,
                scalar_borrow_temporary: false,
                exclusive_field_reborrow: false,
                exclusive_member: false,
                reference_option,
                moves,
                cleanup,
            },
            ty,
        ))
    }

    pub(super) fn clone_region(
        &mut self,
        from: Slot,
        dest: NodeId,
        budget: &mut Budget,
    ) -> ResultOf<Slot> {
        let region = self.slots[from].storage(from);
        let owner = self.slots.len();
        budget.step(region.len())?;
        budget.reserve(region.len())?;
        for slot in region {
            let ty = self.slot_types[slot].1.clone();
            self.push_slot(
                Local {
                    node: dest,
                    owner,
                    ..self.slots[slot]
                },
                ty,
            );
        }
        Ok(owner)
    }

    pub(super) fn field(
        &mut self,
        node: NodeId,
        root: Slot,
        id: &DeclarationId,
        budget: &mut Budget,
    ) -> ResultOf<Slot> {
        for field in self.slots[root].storage(root).skip(1) {
            budget.step(1)?;
            if matches!(self.slots[field].projection, Some(Projection::Field(f)) if f.id == *id) {
                return Ok(field);
            }
        }
        Err(Stop::Pending(node))
    }

    pub(super) fn nested_field(
        &mut self,
        node: NodeId,
        root: Slot,
        outer: &DeclarationId,
        inner: &DeclarationId,
        budget: &mut Budget,
    ) -> ResultOf<(Slot, Slot)> {
        let child = self.field(node, root, outer, budget)?;
        for field in self.slots[child].storage(child).skip(1) {
            budget.step(1)?;
            if matches!(self.slots[field].projection, Some(Projection::NestedField { outer: parent, inner: leaf })
                if parent.id == *outer && leaf.id == *inner)
            {
                return Ok((child, field));
            }
        }
        Err(Stop::Pending(node))
    }

    pub(super) fn nested_tuple_member_slot(
        &mut self,
        node: NodeId,
        root: Slot,
        outer: usize,
        inner: Option<usize>,
        budget: &mut Budget,
    ) -> ResultOf<Slot> {
        for slot in self.slots[root].storage(root).skip(1) {
            budget.step(1)?;
            match (inner, self.slots[slot].projection) {
                (None, Some(Projection::TupleElement(index))) if index == outer => return Ok(slot),
                (Some(index), Some(Projection::NestedTupleElement { outer: a, inner: b }))
                    if (a, b) == (outer, index) =>
                {
                    return Ok(slot);
                }
                _ => {}
            }
        }
        Err(Stop::Pending(node))
    }

    pub(super) fn element(
        &mut self,
        node: NodeId,
        root: Slot,
        position: usize,
        budget: &mut Budget,
    ) -> ResultOf<Slot> {
        budget.step(1)?;
        if position >= self.slots[root].members {
            return Err(Stop::Pending(node));
        }
        let slot = root + 1 + position;
        match self.slots[slot].projection {
            Some(Projection::TupleElement(index)) if index == position => Ok(slot),
            _ => Err(Stop::Pending(node)),
        }
    }

    pub(super) fn emit(
        &mut self,
        node: NodeId,
        action: Action<'g>,
        edges: Edges,
        budget: &mut Budget,
    ) -> ResultOf<Pc> {
        budget.reserve(1)?;
        let pc = self.code.len();
        self.code.push(Instruction {
            node,
            action,
            edges,
        });
        Ok(pc)
    }

    pub(super) fn emit_cleanup(
        &mut self,
        node: NodeId,
        slots: &[Slot],
        next: Pc,
        action: fn(usize) -> Action<'g>,
        budget: &mut Budget,
    ) -> ResultOf<Pc> {
        if slots.is_empty() {
            return Ok(next);
        }
        budget.reserve(1 + slots.len())?;
        let index = self.cleanups.len();
        self.cleanups.push(slots.to_vec());
        self.emit(node, action(index), Edges::Next(next), budget)
    }
}
