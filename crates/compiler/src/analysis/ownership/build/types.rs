use super::*;

pub(in crate::analysis::ownership) struct TypeQueries<'a, 'g> {
    pub(in crate::analysis::ownership) typed: &'a TypedReport<'g>,
    pub(in crate::analysis::ownership) dispose: Option<&'g DeclarationId>,
    proved_variant_cleanup: Vec<Type<'g>>,
}

impl<'a, 'g> TypeQueries<'a, 'g> {
    pub(super) fn new(typed: &'a TypedReport<'g>) -> Self {
        Self {
            typed,
            dispose: typed.dispose_role().map(|d| &d.id),
            proved_variant_cleanup: Vec::new(),
        }
    }

    pub(super) fn is_list_i32(&self, ty: &Type<'g>) -> bool {
        matches!(ty.as_ref(), TypeTerm::Nominal { declaration, arguments }
            if self.typed.list_role().is_some_and(|list| std::ptr::eq(*declaration, &list.declaration.id))
                && matches!(arguments.as_slice(), [element] if scalar::scalar(element) == Some(Primitive::I32)))
    }

    pub(super) fn is_bytes(&self, ty: &Type<'g>) -> bool {
        matches!(ty.as_ref(), TypeTerm::Nominal { declaration, arguments }
            if arguments.is_empty()
                && self.typed.bytes_role().is_some_and(|bytes| std::ptr::eq(*declaration, &bytes.id)))
    }

    pub(super) fn is_bytes_list(&self, ty: &Type<'g>) -> bool {
        matches!(ty.as_ref(), TypeTerm::Nominal { arguments, .. }
            if self.is_list(ty) && matches!(arguments.as_slice(), [element] if self.is_bytes(element)))
    }

    pub(super) fn unit_enum(&self, ty: &Type<'g>) -> bool {
        let TypeTerm::Nominal {
            declaration,
            arguments,
        } = ty.as_ref()
        else {
            return false;
        };
        if declaration.kind != DeclarationKind::Enum || !arguments.is_empty() {
            return false;
        }
        let Some(facts) = self
            .typed
            .inventory()
            .type_facts()
            .declarations
            .get(declaration)
        else {
            return false;
        };
        let DeclarationShape::Enum { variants } = &facts.shape else {
            return false;
        };
        facts.binders.is_empty()
            && !variants.is_empty()
            && variants.iter().all(|v| matches!(v.payload, Payload::Unit))
    }

    pub(super) fn is_shared_record_reference(&self, ty: &Type<'g>) -> bool {
        matches!(ty.as_ref(), TypeTerm::Reference { mutable: false, referent }
            if matches!(referent.as_ref(), TypeTerm::Nominal { declaration, arguments }
                if declaration.kind == DeclarationKind::Record
                    && declaration.module.origin == Origin::Application
                    && arguments.is_empty()))
    }

    pub(super) fn is_list_shared_record_reference(&self, ty: &Type<'g>) -> bool {
        matches!(ty.as_ref(), TypeTerm::Nominal { declaration, arguments }
            if self.typed.list_role().is_some_and(|list| std::ptr::eq(*declaration, &list.declaration.id))
                && matches!(arguments.as_slice(), [element] if self.is_shared_record_reference(element)))
    }

    pub(super) fn is_list(&self, ty: &Type<'g>) -> bool {
        matches!(ty.as_ref(), TypeTerm::Nominal { declaration, arguments }
            if self.typed.list_role().is_some_and(|list| std::ptr::eq(*declaration, &list.declaration.id))
                && arguments.len() == 1)
    }

    pub(super) fn is_list_text(&self, ty: &Type<'g>) -> bool {
        matches!(ty.as_ref(), TypeTerm::Nominal { declaration, arguments }
            if self.typed.list_role().is_some_and(|list| std::ptr::eq(*declaration, &list.declaration.id))
                && matches!(arguments.as_slice(), [element] if owns_text(element)))
    }

    pub(super) fn list_disposal(
        &self,
        node: NodeId,
        budget: &mut Budget,
    ) -> ResultOf<ListDisposal<'g>> {
        let pending = || Stop::Pending(node);
        let list = self.typed.list_role().ok_or_else(pending)?;
        for scope in self.typed.collection_protection() {
            budget.step(1)?;
            if scope.operation != CollectionOperation::DisposeList
                || !std::ptr::eq(scope.owner, list.declaration)
                || !self
                    .dispose
                    .is_some_and(|id| std::ptr::eq(id, &scope.family.id))
                || scope.coverage != OwnershipCoverage::Clear
            {
                continue;
            }
            let provider = scope.provider.ok_or_else(pending)?;
            for repr in self.typed.collection_representations() {
                budget.step(1)?;
                if repr.storage == CollectionStorage::Elements
                    && std::ptr::eq(repr.declaration, list.declaration)
                    && repr.artifact.same_capture(provider.artifact)
                {
                    return Ok(ListDisposal {
                        implementation: &provider.implementation.id,
                        bridge: &provider.bridge.id,
                    });
                }
            }
        }
        Err(pending())
    }

    pub(super) fn bytes_list_disposal(
        &self,
        node: NodeId,
        ty: &Type<'g>,
        budget: &mut Budget,
    ) -> ResultOf<ElementListDisposal<'g>> {
        let TypeTerm::Nominal { arguments, .. } = ty.as_ref() else {
            return Err(Stop::Pending(node));
        };
        let [element] = arguments.as_slice() else {
            return Err(Stop::Pending(node));
        };
        let TypeTerm::Nominal { declaration, .. } = element.as_ref() else {
            return Err(Stop::Pending(node));
        };
        Ok(ElementListDisposal {
            list: self.list_disposal(node, budget)?,
            element: ElementDisposal::Owner(declaration),
        })
    }

    pub(super) fn guard_release(
        &self,
        ty: &TypeTerm<'g>,
        budget: &mut Budget,
    ) -> ResultOf<Option<GuardRelease<'g>>> {
        let TypeTerm::Nominal {
            declaration,
            arguments,
        } = ty
        else {
            return Ok(None);
        };
        let [argument] = arguments.as_slice() else {
            return Ok(None);
        };
        if !matches!(argument.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32") {
            return Ok(None);
        }
        let Some(provider) = self.guard_provider(ty, budget)? else {
            return Ok(None);
        };
        let representations = self.typed.native_representations();
        budget.step(representations.len())?;
        Ok(representations
            .iter()
            .any(|representation| {
                &representation.owner.id == *declaration
                    && representation.kind == NativeRepresentationKind::GuardPayloadAndSource
                    && std::ptr::eq(representation.artifact, provider.artifact)
            })
            .then_some(GuardRelease {
                implementation: &provider.implementation.id,
                entry: &provider.entry.id,
            }))
    }

    pub(in crate::analysis::ownership) fn guard_provider(
        &self,
        ty: &TypeTerm<'g>,
        budget: &mut Budget,
    ) -> ResultOf<Option<&'a NativeOwnershipProvider<'g>>> {
        let TypeTerm::Nominal { declaration, .. } = ty else {
            return Ok(None);
        };
        let scopes = self.typed.ownership_protection();
        budget.step(scopes.len())?;
        Ok(scopes.iter().find_map(|scope| {
            (&scope.owner.id == *declaration
                && Some(scope.family) == self.dispose
                && scope.rule == OwnershipRule::Required(NativeOwnershipAction::GuardRelease)
                && scope.coverage == OwnershipCoverage::Clear)
                .then_some(scope.provider.as_ref())
                .flatten()
        }))
    }

    pub(super) fn primitive_tuple_elements(
        &self,
        elements: &[Type<'g>],
        budget: &mut Budget,
    ) -> ResultOf<bool> {
        budget.step(elements.len())?;
        Ok(elements
            .iter()
            .all(|element| matches!(element.as_ref(), TypeTerm::Primitive(_))))
    }

    pub(super) fn direct_call_type(&self, ty: &TypeTerm<'g>) -> bool {
        matches!(
            ty,
            TypeTerm::Primitive(_) | TypeTerm::Nominal { .. } | TypeTerm::Tuple(_)
        ) || primitive_reference(ty)
            || self.bool_option_role(ty).is_some()
            || self.scalar_result_role(ty).is_some()
    }

    pub(super) fn bool_option_role(&self, ty: &TypeTerm<'g>) -> Option<OptionRole<'g>> {
        let (role, payload) = self.admitted_option(ty)?;
        matches!(payload, OptionPayload::Bool).then_some(role)
    }

    pub(super) fn admitted_option<'t>(
        &self,
        ty: &'t TypeTerm<'g>,
    ) -> Option<(OptionRole<'g>, OptionPayload<'t, 'g>)> {
        let role = *self.typed.option_role()?;
        let parent = match ty {
            TypeTerm::Variant {
                parent,
                declaration,
            } if *declaration == &role.some.id || *declaration == &role.none.id => parent,
            other => other,
        };
        let TypeTerm::Nominal {
            declaration,
            arguments,
        } = parent
        else {
            return None;
        };
        let [payload] = arguments.as_slice() else {
            return None;
        };
        if *declaration != &role.declaration.id {
            return None;
        }
        let payload = match payload.as_ref() {
            TypeTerm::Primitive(p) if p.name() == "bool" => OptionPayload::Bool,
            TypeTerm::Primitive(p) if p.name() == "string" => OptionPayload::Text(payload),
            TypeTerm::Reference {
                mutable: false,
                referent,
            } if owns_text(referent)
                || self.is_shared_record_reference(payload)
                || matches!(referent.as_ref(), TypeTerm::Parameter { .. }) =>
            {
                OptionPayload::Reference {
                    ty: payload,
                    exclusive: false,
                }
            }
            TypeTerm::Reference {
                mutable: true,
                referent,
            } if scalar::scalar(referent) == Some(Primitive::Bool) => OptionPayload::Reference {
                ty: payload,
                exclusive: true,
            },
            _ => return None,
        };
        Some((role, payload))
    }

    pub(super) fn reference_option(&self, ty: &TypeTerm<'g>) -> bool {
        matches!(
            self.admitted_option(ty),
            Some((_, OptionPayload::Reference { .. }))
        )
    }

    pub(super) fn scalar_result_role(
        &self,
        ty: &TypeTerm<'g>,
    ) -> Option<(&'a ResultRole<'g>, Option<&'g DeclarationId>)> {
        let role = self.typed.result_role()?;
        role.representation?;
        let (parent, variant) = match ty {
            TypeTerm::Variant {
                parent,
                declaration,
            } if *declaration == &role.ok.id || *declaration == &role.err.id => {
                (parent.as_ref(), Some(*declaration))
            }
            other => (other, None),
        };
        let TypeTerm::Nominal {
            declaration,
            arguments,
        } = parent
        else {
            return None;
        };
        let [success, error] = arguments.as_slice() else {
            return None;
        };
        (*declaration == &role.declaration.id
            && matches!(success.as_ref(), TypeTerm::Primitive(p) if matches!(p.name(), "bool" | "i32"))
            && matches!(error.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32"))
            .then_some((role, variant))
    }

    pub(super) fn bool_result_error(&self, ty: &TypeTerm<'g>) -> Option<&'g Intrinsic> {
        self.scalar_result_role(ty)?;
        let parent = match ty {
            TypeTerm::Variant { parent, .. } => parent.as_ref(),
            parent => parent,
        };
        let TypeTerm::Nominal { arguments, .. } = parent else {
            return None;
        };
        let [success, error] = arguments.as_slice() else {
            return None;
        };
        match error.as_ref() {
            TypeTerm::Primitive(error) if scalar::scalar(success) == Some(Primitive::Bool) => {
                Some(*error)
            }
            _ => None,
        }
    }

    pub(super) fn text_result_role<'t>(
        &self,
        ty: &'t TypeTerm<'g>,
    ) -> Option<(&'a ResultRole<'g>, &'t Type<'g>)> {
        let role = self.typed.result_role()?;
        role.representation?;
        let parent = match ty {
            TypeTerm::Variant {
                parent,
                declaration,
            } if *declaration == &role.ok.id || *declaration == &role.err.id => parent.as_ref(),
            other => other,
        };
        let TypeTerm::Nominal {
            declaration,
            arguments,
        } = parent
        else {
            return None;
        };
        let [success, error] = arguments.as_slice() else {
            return None;
        };
        (*declaration == &role.declaration.id
            && owns_text(success)
            && matches!(error.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32"))
        .then_some((role, success))
    }

    pub(super) fn text_error_result_role<'t>(
        &self,
        ty: &'t TypeTerm<'g>,
    ) -> Option<(&'a ResultRole<'g>, &'t Type<'g>)> {
        let role = self.typed.result_role()?;
        role.representation?;
        let parent = match ty {
            TypeTerm::Variant {
                parent,
                declaration,
            } if *declaration == &role.ok.id || *declaration == &role.err.id => parent.as_ref(),
            other => other,
        };
        let TypeTerm::Nominal {
            declaration,
            arguments,
        } = parent
        else {
            return None;
        };
        let [success, error] = arguments.as_slice() else {
            return None;
        };
        (*declaration == &role.declaration.id
            && (owns_text(success) || scalar::scalar(success) == Some(Primitive::Bool))
            && owns_text(error))
        .then_some((role, success))
    }

    pub(super) fn guard_result_role<'t>(
        &self,
        ty: &'t TypeTerm<'g>,
    ) -> Option<(&'a ResultRole<'g>, &'t Type<'g>)> {
        let role = self.typed.result_role()?;
        let TypeTerm::Nominal {
            declaration,
            arguments,
        } = ty
        else {
            return None;
        };
        let [success, _] = arguments.as_slice() else {
            return None;
        };
        (role.representation.is_some()
            && *declaration == &role.declaration.id
            && self.movable_owner_shape(success))
        .then_some((role, success))
    }

    pub(super) fn guard_payload_is_record(&self, success: &Type<'g>) -> bool {
        matches!(
            success.as_ref(),
            TypeTerm::Nominal { declaration, arguments }
                if declaration.kind == DeclarationKind::Record
                    && arguments.is_empty()
                    && !self.is_bytes(success)
        )
    }

    pub(super) fn guard_payload_owned(
        &self,
        success: &Type<'g>,
        budget: &mut Budget,
    ) -> ResultOf<bool> {
        self.movable_owner(success, budget)
    }

    fn movable_owner_shape(&self, ty: &Type<'g>) -> bool {
        match ty.as_ref() {
            TypeTerm::Primitive(_) => true,
            TypeTerm::Nominal {
                declaration,
                arguments,
            } => {
                self.is_list_i32(ty)
                    || self.is_list_text(ty)
                    || self.is_bytes(ty)
                    || self.is_bytes_list(ty)
                    || declaration.kind == DeclarationKind::Record && arguments.is_empty()
            }
            _ => false,
        }
    }

    fn movable_owner(&self, ty: &Type<'g>, budget: &mut Budget) -> ResultOf<bool> {
        let TypeTerm::Nominal {
            declaration,
            arguments,
        } = ty.as_ref()
        else {
            return Ok(true);
        };
        if declaration.kind != DeclarationKind::Record || !arguments.is_empty() || self.is_bytes(ty)
        {
            return Ok(true);
        }
        let declarations = &self.typed.inventory().type_facts().declarations;
        budget.step(1 + declarations.len().max(1).ilog2() as usize)?;
        graph::charge_key(&declaration.module, 1, budget)?;
        let Some(fields) = self.owned_record_fields(ty) else {
            return Ok(false);
        };
        for field in fields {
            budget.step(1)?;
            let supported = match field.ty.as_ref() {
                TypeTerm::Nominal { .. } if self.unit_enum(&field.ty) => true,
                _ => {
                    self.movable_owner_shape(&field.ty) && self.movable_owner(&field.ty, budget)?
                }
            };
            if !supported {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn forwarded_result_role(&self, ty: &TypeTerm<'g>) -> Option<&'a ResultRole<'g>> {
        let role = self.typed.result_role()?;
        let TypeTerm::Nominal {
            declaration,
            arguments,
        } = ty
        else {
            return None;
        };
        (role.representation.is_some()
            && *declaration == &role.declaration.id
            && arguments.len() == 2
            && self.scalar_result_role(ty).is_none()
            && self.text_result_role(ty).is_none()
            && self.text_error_result_role(ty).is_none())
        .then_some(role)
    }

    pub(super) fn prove_no_variant_disposer(
        &mut self,
        node: NodeId,
        ty: &Type<'g>,
        variants: [&'g Declaration; 2],
        budget: &mut Budget,
    ) -> ResultOf<()> {
        let parent = match ty.as_ref() {
            TypeTerm::Variant { parent, .. } => parent,
            _ => ty,
        };
        for proved in &self.proved_variant_cleanup {
            budget.step(1)?;
            if proved == parent {
                return Ok(());
            }
        }
        if self.outer_disposer(node, parent, budget)?.is_some() {
            return Err(Stop::Pending(node));
        }
        for variant in variants {
            budget.reserve(1)?;
            let ty = Arc::new(TypeTerm::Variant {
                parent: parent.clone(),
                declaration: &variant.id,
            });
            if self.outer_disposer(node, &ty, budget)?.is_some() {
                return Err(Stop::Pending(node));
            }
        }
        budget.reserve(1)?;
        self.proved_variant_cleanup.push(parent.clone());
        Ok(())
    }

    pub(super) fn record_fields(&self, ty: &TypeTerm<'g>) -> Option<&'a [MemberType<'g>]> {
        let TypeTerm::Nominal { declaration, .. } = ty else {
            return None;
        };
        if declaration.module.origin != Origin::Application {
            return None;
        }
        self.owned_record_fields(ty)
    }

    pub(super) fn owned_record_fields(&self, ty: &TypeTerm<'g>) -> Option<&'a [MemberType<'g>]> {
        let TypeTerm::Nominal {
            declaration,
            arguments,
        } = ty
        else {
            return None;
        };
        if !arguments.is_empty() {
            return None;
        }
        let inventory = self.typed.inventory();
        let declarations = &inventory.type_facts().declarations;
        let facts = declarations.get(declaration)?;
        let DeclarationShape::Record { fields } = &facts.shape else {
            return None;
        };
        facts.binders.is_empty().then_some(fields.as_slice())
    }

    pub(in crate::analysis::ownership) fn guard_wrapper(
        &self,
        ty: &TypeTerm<'g>,
        budget: &mut Budget,
    ) -> ResultOf<bool> {
        if let Some(fields) = self.record_fields(ty) {
            for field in fields {
                budget.step(1)?;
                if self.guard_provider(&field.ty, budget)?.is_some() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub(in crate::analysis::ownership) fn outer_disposer(
        &self,
        node: NodeId,
        ty: &Type<'g>,
        budget: &mut Budget,
    ) -> ResultOf<Option<&'g DeclarationId>> {
        let inventory = self.typed.inventory();
        let dispose = self.dispose.ok_or(Stop::Pending(node))?;
        let family = ordinary::source::admitted_family(inventory, dispose, budget)?
            .map_err(|_| Stop::Pending(node))?;
        budget.reserve(1)?;
        let viable = ordinary::source::project(family, &[Some(ty.clone())], &[], budget)?;
        match ordinary::source::rank(family, &viable, budget)? {
            Some(HypotheticalOutcome::NoMatch) => Ok(None),
            Some(HypotheticalOutcome::Winner(winner)) => {
                budget.step(viable.len())?;
                let selected = viable
                    .iter()
                    .find(|choice| &choice.body.source.declaration == winner && choice.covers)
                    .ok_or(Stop::Pending(node))?;
                if !selected.body.header.binders.is_empty() || !selected.substitution.is_empty() {
                    return Err(Stop::Pending(node));
                }
                let headers = inventory.headers();
                for id in [dispose, winner] {
                    if !headers.get(id).is_some_and(|h| h.requirements.is_empty()) {
                        return Err(Stop::Pending(node));
                    }
                }
                Ok(Some(winner))
            }
            _ => Err(Stop::Pending(node)),
        }
    }

    pub(in crate::analysis::ownership) fn prove_fresh_error_drop(
        &self,
        storage: FreshResultStorage<'g>,
        node: NodeId,
        budget: &mut Budget,
    ) -> ResultOf<()> {
        budget.reserve(3)?;
        let wrapper = Arc::new(TypeTerm::Nominal {
            declaration: storage.wrapper,
            arguments: vec![Arc::new(TypeTerm::Primitive(storage.payload))],
        });
        if self.outer_disposer(node, &wrapper, budget)?.is_some() {
            return Err(Stop::Pending(node));
        }
        Ok(())
    }

    pub(super) fn retained_contents<'t>(
        &self,
        ty: &'t TypeTerm<'g>,
        budget: &mut Budget,
    ) -> ResultOf<Option<&'t Type<'g>>> {
        retained_destination_contents(self.typed, ty, budget)
    }
}
