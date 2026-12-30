use super::*;

#[derive(Default)]
pub(in crate::analysis::ownership) struct Program<'a, 'g> {
    pub(in crate::analysis::ownership) slots: Slots<'g>,
    pub(in crate::analysis::ownership) code: Vec<Instruction<'g>>,
    pub(in crate::analysis::ownership) calls: Vec<Call<'a, 'g>>,
    pub(in crate::analysis::ownership) list_arrow_pairs: Vec<ListArrowPair<'g>>,
    pub(in crate::analysis::ownership) cleanups: Vec<Vec<Slot>>,
    pub(in crate::analysis::ownership) body_scope: Option<usize>,
    pub(in crate::analysis::ownership) observing_disposers: Vec<Slot>,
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
        self.slots[child].parent = Some(root);
        self.slots[root].moves |= self.slots[child].moves;
        for slot in self.slots[child].storage(child) {
            budget.step(1)?;
            self.slots[slot].owner = root;
        }
        Ok(())
    }

    /// The count of slots directly embedded under `root`, excluding the
    /// deeper descendants a nested record materialises below them.
    pub(super) fn direct_member_count(&self, root: Slot) -> usize {
        self.slots[root]
            .storage(root)
            .skip(1)
            .filter(|child| self.slots[*child].parent == Some(root))
            .count()
    }

    pub(super) fn allocate_slot(
        &mut self,
        (node, ty): (NodeId, &Type<'g>),
        moves: bool,
        cleanup: StorageCleanup<'g>,
        reference_option: Option<ReferenceOption>,
        budget: &mut Budget,
    ) -> ResultOf<Slot> {
        budget.reserve(1)?;
        let slot = self.slots.len();
        Ok(self.slots.push(
            Local {
                node,
                owner: slot,
                parent: None,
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
            ty.clone(),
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
            let ty = self.slots.ty(slot).clone();
            let source = self.slots[slot];
            self.slots.push(
                Local {
                    node: dest,
                    owner,
                    parent: source
                        .parent
                        .filter(|parent| *parent >= from)
                        .map(|parent| owner + (parent - from)),
                    ..source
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
            if self.slots[field].parent == Some(root)
                && matches!(self.slots[field].projection, Some(Projection::Field(f)) if f.id == *id)
            {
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
            if self.slots[field].parent == Some(child)
                && matches!(self.slots[field].projection, Some(Projection::Field(leaf)) if leaf.id == *inner)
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
            if self.slots[slot].parent == Some(root)
                && matches!(
                    self.slots[slot].projection,
                    Some(Projection::TupleElement(index)) if index == outer
                )
            {
                let Some(inner) = inner else {
                    return Ok(slot);
                };
                for leaf in self.slots[slot].storage(slot).skip(1) {
                    budget.step(1)?;
                    if self.slots[leaf].parent == Some(slot)
                        && matches!(
                            self.slots[leaf].projection,
                            Some(Projection::TupleElement(index)) if index == inner
                        )
                    {
                        return Ok(leaf);
                    }
                }
                return Err(Stop::Pending(node));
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
        if self.slots[slot].parent == Some(root)
            && matches!(
                self.slots[slot].projection,
                Some(Projection::TupleElement(index)) if index == position
            )
        {
            Ok(slot)
        } else {
            Err(Stop::Pending(node))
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
