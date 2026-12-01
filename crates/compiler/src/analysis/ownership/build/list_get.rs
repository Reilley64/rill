// docs/rfcs/0007-ownership-borrowing-mutation-and-cleanup.md
use super::*;

#[derive(Clone, Copy)]
pub(super) struct ListElementLookup<'a, 'g> {
    operand: NodeId,
    key: NodeId,
    list: &'a ExpressionFacts<'g>,
}

impl<'a, 'g> Build<'a, 'g, '_> {
    pub(super) fn list_element_lookup(
        &self,
        facts: &ExpressionFacts<'g>,
    ) -> Option<ListElementLookup<'a, 'g>> {
        let call = facts.call.as_deref()?;
        let [receiver, key] = call.arguments.as_slice() else {
            return None;
        };
        let nodes = &self.module.syntax.nodes;
        if call.pipe_input.is_some()
            || !call.defaults.is_empty()
            || call.scoped_join.is_some()
            || call.list_arrows.is_some()
            || nodes[*receiver].kind != NodeKind::Prefix("&")
            || !matches!(
                nodes[*key].kind,
                NodeKind::Literal | NodeKind::ValueReference
            )
        {
            return None;
        }
        let [operand] = nodes[*receiver].children.as_slice() else {
            return None;
        };
        let TypeTerm::Nominal { arguments, .. } = facts.ty.as_ref() else {
            return None;
        };
        let [payload] = arguments.as_slice() else {
            return None;
        };
        if !self.types.typed.option_role().is_some_and(|role| {
            matches!(facts.ty.as_ref(), TypeTerm::Nominal { declaration, .. }
                if *declaration == &role.declaration.id)
        }) || !matches!(payload.as_ref(), TypeTerm::Reference { mutable: false, referent }
            if self.types.is_shared_record_reference(referent))
        {
            return None;
        }
        let list = self.value(*operand).ok()?;
        if nodes[*operand].kind != NodeKind::ValueReference
            || list.access != Access::Owned
            || !self.types.is_list_shared_record_reference(&list.ty)
            || !list.path.as_ref().is_some_and(|path| {
                matches!(
                    path.root.kind,
                    DeclarationKind::Binding | DeclarationKind::Parameter
                ) && path.projections.is_empty()
            })
            || !self.types.typed.collection_protection().any(|scope| {
                scope.operation == CollectionOperation::Get && scope.family.id == *call.callee
            })
        {
            return None;
        }
        Some(ListElementLookup {
            operand: *operand,
            key: *key,
            list,
        })
    }

    pub(super) fn list_element_option_slot(
        &mut self,
        node: NodeId,
        ty: &Type<'g>,
    ) -> ResultOf<Slot> {
        let role = *self.types.typed.option_role().ok_or(Stop::Pending(node))?;
        self.types
            .prove_no_variant_disposer(node, ty, [role.some, role.none], self.budget)?;
        self.allocate_slot(
            node,
            false,
            StorageCleanup::End,
            Some(ReferenceOption::Shared),
        )
    }

    pub(super) fn call_list_element_reference(
        &mut self,
        node: NodeId,
        lookup: ListElementLookup<'a, 'g>,
        into: Option<Slot>,
        next: Pc,
    ) -> ResultOf<Pc> {
        let pending = || Stop::Pending(node);
        let into = into.ok_or_else(pending)?;
        let bridge = self.types.typed.list_lookup_bridge().ok_or_else(pending)?;
        let key = self.normal_value(lookup.key)?;
        if scalar::scalar(&key.ty) != Some(Primitive::U64) {
            return Err(pending());
        }
        let index = if self.module.syntax.nodes[lookup.key].kind == NodeKind::Literal {
            let Some(LiteralValue::Integer {
                magnitude,
                negative: false,
            }) = key.literal.map(|literal| literal.value)
            else {
                return Err(pending());
            };
            ElementIndex::Literal(u64::try_from(magnitude).map_err(|_| pending())?)
        } else {
            let path = key.path.as_ref().ok_or_else(pending)?;
            if key.access != Access::Owned
                || !matches!(
                    path.root.kind,
                    DeclarationKind::Binding | DeclarationKind::Parameter
                )
                || !path.projections.is_empty()
            {
                return Err(pending());
            }
            ElementIndex::Local(self.resolve_place(lookup.key, path)?)
        };
        let path = lookup.list.path.as_ref().ok_or_else(pending)?;
        let list = self.resolve_place(lookup.operand, path)?;
        self.emit(
            node,
            Action::LookupListElement {
                list,
                index,
                into,
                lookup: &bridge.id,
            },
            Edges::Next(next),
        )
    }
}
