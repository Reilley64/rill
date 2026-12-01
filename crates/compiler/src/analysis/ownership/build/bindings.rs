use super::*;

pub(in crate::analysis::ownership) struct Bindings<'a, 'g> {
    pub(in crate::analysis::ownership) named: OrdinalMap<Slot>,
    pub(in crate::analysis::ownership) exclusive_field_reborrows: usize,
    pub(in crate::analysis::ownership) nested_record_values: OrdinalMap<Slot>,
    pub(in crate::analysis::ownership) nested_tuple_parameters: OrdinalMap<Slot>,
    pub(in crate::analysis::ownership) nested_tuple_bindings: OrdinalMap<TupleBinding>,
    pub(in crate::analysis::ownership) narrow_variant_parameters:
        BTreeMap<*const DeclarationId, NarrowVariantParameter<'a, 'g>>,
    pub(in crate::analysis::ownership) whole_child_patterns: BTreeSet<NodeId>,
}

#[derive(Clone, Copy)]
pub(in crate::analysis::ownership) struct TupleBinding {
    pub(in crate::analysis::ownership) root: Slot,
    pub(in crate::analysis::ownership) initializer: Slot,
}

impl Bindings<'_, '_> {
    pub(super) fn new() -> Self {
        Self {
            named: OrdinalMap::new(),
            exclusive_field_reborrows: 0,
            nested_record_values: OrdinalMap::new(),
            nested_tuple_parameters: OrdinalMap::new(),
            nested_tuple_bindings: OrdinalMap::new(),
            narrow_variant_parameters: BTreeMap::new(),
            whole_child_patterns: BTreeSet::new(),
        }
    }

    pub(super) fn nested_record_root(
        &self,
        path: &PlacePath<'_>,
        budget: &mut Budget,
    ) -> ResultOf<Option<Slot>> {
        if self.nested_record_values.is_empty() {
            return Ok(None);
        }
        budget.step(1)?;
        Ok(self.nested_record_values.get(path.root).copied())
    }

    pub(super) fn binding_destination(
        &self,
        node: NodeId,
        id: &DeclarationId,
        budget: &mut Budget,
    ) -> ResultOf<(Slot, bool)> {
        budget.step(1)?;
        if let Some(&slot) = self.named.get(id) {
            return Ok((slot, false));
        }
        budget.step(1)?;
        self.nested_record_values
            .get(id)
            .map(|&slot| (slot, true))
            .ok_or(Stop::Pending(node))
    }

    pub(super) fn named_nested_tuple_root(
        &self,
        path: &PlacePath<'_>,
        budget: &mut Budget,
    ) -> ResultOf<Option<Slot>> {
        budget.step(1)?;
        Ok(match path.root.kind {
            DeclarationKind::Parameter => self.nested_tuple_parameters.get(path.root).copied(),
            _ => self
                .nested_tuple_bindings
                .get(path.root)
                .map(|binding| binding.root),
        })
    }
}
