use super::*;

impl<'a, 'g> Build<'a, 'g, '_> {
    pub(super) fn binding(&mut self, node: NodeId, depth: usize) -> ResultOf<Binding<'a, 'g>> {
        let pattern = self.module.syntax.nodes[node].children[0];
        let shape = self.ungroup(pattern)?;
        match self.module.syntax.nodes[shape].kind {
            NodeKind::Wildcard => Ok(Binding::Discard),
            NodeKind::NamePattern if shape != pattern => {
                let Some(NodeFactKind::Pattern(facts)) = self.fact(&pattern).map(|f| &f.kind)
                else {
                    return Err(Stop::Pending(pattern));
                };
                let [binder] = facts.binders.as_slice() else {
                    return Err(Stop::Pending(pattern));
                };
                if facts.access != Access::Owned
                    || !facts.coverage.exhaustive()
                    || !binder.projections.is_empty()
                {
                    return Err(Stop::Pending(pattern));
                }
                Ok(Binding::Name {
                    declaration: binder.declaration,
                    ty: &binder.ty,
                    site: shape,
                })
            }
            NodeKind::PayloadPattern => self.irrefutable_variant(node, pattern, depth),
            kind @ (NodeKind::BracketPattern | NodeKind::RecordPattern) => {
                self.budget.step(1)?;
                let Some(NodeFactKind::Pattern(facts)) = self.fact(&pattern).map(|f| &f.kind)
                else {
                    return Err(Stop::Pending(pattern));
                };
                if facts.access != Access::Owned || !facts.coverage.exhaustive() {
                    return Err(Stop::Pending(pattern));
                }
                let mut nested_reborrow = None;
                let access = match (kind, facts.ty.as_ref()) {
                    (NodeKind::BracketPattern, TypeTerm::Tuple(_))
                    | (NodeKind::RecordPattern, TypeTerm::Nominal { .. }) => Access::Owned,
                    (
                        NodeKind::BracketPattern,
                        TypeTerm::Reference {
                            mutable: false,
                            referent,
                        },
                    ) if let TypeTerm::Tuple(elements) = referent.as_ref() => {
                        self.budget.step(elements.len())?;
                        let mut nested = false;
                        let mut reference = false;
                        for element in elements {
                            match element.as_ref() {
                                TypeTerm::Primitive(_) => {}
                                TypeTerm::Tuple(inner)
                                    if self
                                        .types
                                        .primitive_tuple_elements(inner, self.budget)? =>
                                {
                                    nested = true
                                }
                                ty if shared_primitive_reference(ty) => reference = true,
                                _ => return Err(Stop::Pending(pattern)),
                            }
                        }
                        if nested && reference {
                            return Err(Stop::Pending(pattern));
                        }
                        Access::ReadOnly
                    }
                    (
                        NodeKind::RecordPattern,
                        TypeTerm::Reference {
                            mutable: false,
                            referent,
                        },
                    ) if matches!(referent.as_ref(), TypeTerm::Nominal { .. }) => Access::ReadOnly,
                    (
                        NodeKind::BracketPattern,
                        TypeTerm::Reference {
                            mutable: true,
                            referent,
                        },
                    ) if let TypeTerm::Tuple(elements) = referent.as_ref() => {
                        nested_reborrow =
                            self.check_exclusive_pattern_source(pattern, facts, elements)?;
                        Access::Writable
                    }
                    _ => return Err(Stop::Pending(pattern)),
                };
                Ok(Binding::IrrefutableProduct {
                    shape,
                    facts,
                    access,
                    nested_reborrow,
                })
            }
            _ => {
                let Some(NodeFactKind::Binding(binding)) = self.fact(&node).map(|f| &f.kind) else {
                    return Err(Stop::Pending(node));
                };
                let ty = binding.ty.as_ref().ok_or(Stop::Pending(node))?;
                Ok(Binding::Name {
                    declaration: binding.declaration,
                    ty,
                    site: pattern,
                })
            }
        }
    }

    fn variant_pattern_at(
        &mut self,
        mut node: NodeId,
        mut depth: usize,
    ) -> ResultOf<(NodeId, usize)> {
        loop {
            self.depth(depth)?;
            let syntax = &self.module.syntax.nodes[node];
            if syntax.kind != NodeKind::GroupPattern {
                return Ok((node, depth));
            }
            node = syntax.children[0];
            depth += 1;
        }
    }

    fn irrefutable_variant(
        &mut self,
        node: NodeId,
        pattern: NodeId,
        depth: usize,
    ) -> ResultOf<Binding<'a, 'g>> {
        let pending = Stop::Pending(pattern);
        let (shape, pattern_depth) = self.variant_pattern_at(pattern, depth)?;
        let statement = &self.module.syntax.nodes[node];
        let Some(source) = statement.children.last() else {
            return Err(pending);
        };
        let [_, child] = self.module.syntax.nodes[shape].children.as_slice() else {
            return Err(pending);
        };
        let (read, _) = self.ungroup_expression_at(*source, depth)?;
        let (child, _) = self.variant_pattern_at(*child, pattern_depth + 1)?;
        let Some(NodeFactKind::Pattern(facts)) = self.fact(&pattern).map(|fact| &fact.kind) else {
            return Err(pending);
        };
        if statement.kind != (NodeKind::Binding { mutable: false })
            || facts.access != Access::Owned
            || !facts.coverage.exhaustive()
            || !std::ptr::eq(facts.source.module, &self.module.key)
            || facts.source.node != *source
        {
            return Err(pending);
        }
        let (input, path) = self.named_owned_place(read)?.ok_or(Stop::Pending(read))?;
        self.budget.step(1)?;
        let parameter = self
            .bindings
            .narrow_variant_parameters
            .get(&std::ptr::from_ref(path.root))
            .copied()
            .ok_or(Stop::Pending(read))?;
        let initializer = self.normal_value(*source)?;
        if !input
            .binding
            .is_some_and(|binding| std::ptr::eq(binding, path.root))
            || !parameter.has_type(&input.ty)
            || !parameter.has_type(&facts.ty)
            || !parameter.has_type(&initializer.ty)
            || input.refinement.is_some()
            || initializer.refinement.is_some()
            || input.admission.is_some()
            || initializer.admission.is_some()
            || input.data.is_some()
            || input.call.is_some()
            || input.place == TypedPlace::Value
            || initializer.access != Access::Owned
            || !initializer.path.as_ref().is_some_and(|source| {
                std::ptr::eq(source.root, path.root) && source.projections.is_empty()
            })
        {
            return Err(Stop::Pending(read));
        }
        let from = parameter.slot;
        let Some(Projection::VariantPayload { variant, index }) =
            self.program.slots[from + 1].projection
        else {
            return Err(pending);
        };
        let Pattern::Constructor(Constructor::Variant(tag), children, Some(site)) =
            facts.pattern.as_ref()
        else {
            return Err(pending);
        };
        let [typed_child] = children.as_slice() else {
            return Err(pending);
        };
        if !std::ptr::eq(*tag, variant) || *site != shape {
            return Err(pending);
        }
        let syntax = &self.module.syntax.nodes;
        let binder = match (
            syntax[child].kind,
            typed_child.as_ref(),
            facts.binders.as_slice(),
        ) {
            (NodeKind::Wildcard, Pattern::Wildcard, []) => None,
            (NodeKind::NamePattern, Pattern::Any, [binder]) => {
                self.budget.step(1)?;
                graph::charge_key(&self.module.key, 1, self.budget)?;
                if binder.declaration.kind != DeclarationKind::Binding
                    || binder.declaration.module != self.module.key
                    || binder.declaration.start != syntax[child].span.start()
                    || binder.mutable
                    || &binder.ty != parameter.payload
                    || &binder.source_type != parameter.payload
                    || !matches!(binder.projections.as_slice(), [PatternProjection::Payload { variant: projected, index: position }] if std::ptr::eq(*projected, variant) && *position == index)
                {
                    return Err(pending);
                }
                Some((child, binder))
            }
            _ => return Err(Stop::Pending(child)),
        };
        Ok(Binding::IrrefutableVariant {
            source: *source,
            from,
            binder,
        })
    }

    pub(super) fn bind_narrow_variant(
        &mut self,
        node: NodeId,
        source: NodeId,
        from: Slot,
        binder: Option<(NodeId, &PatternBinder<'g>)>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let scratch = self.clone_region(from, source)?;
        let mut tail = self.cleanup(node, &[scratch], next)?;
        if let Some((site, binder)) = binder {
            self.budget.step(1)?;
            let into = *self
                .bindings
                .named
                .get(binder.declaration)
                .ok_or(Stop::Pending(site))?;
            tail = self.emit(
                site,
                Action::Read {
                    from: scratch + 1,
                    into: Some(into),
                },
                Edges::Next(tail),
            )?;
        }
        self.expression_with_proof(
            source,
            Some(scratch),
            tail,
            depth,
            Some(ExpressionProof::NarrowVariantSource(from)),
        )
    }

    pub(super) fn exclusive_tuple_reborrow_path(
        &mut self,
        operand: NodeId,
        result: &Type<'g>,
    ) -> ResultOf<Option<&'a PlacePath<'g>>> {
        if self.module.syntax.nodes[operand].kind != NodeKind::Prefix("*") {
            return Ok(None);
        }
        let TypeTerm::Reference {
            mutable: true,
            referent,
        } = result.as_ref()
        else {
            return Ok(None);
        };
        let TypeTerm::Tuple(elements) = referent.as_ref() else {
            return Ok(None);
        };
        if !self.types.primitive_tuple_elements(elements, self.budget)? {
            return Ok(None);
        }
        self.named_exclusive_tuple_parent(operand, result, elements.len())
    }

    fn named_exclusive_tuple_parent(
        &mut self,
        operand: NodeId,
        result: &Type<'g>,
        width: usize,
    ) -> ResultOf<Option<&'a PlacePath<'g>>> {
        let Some((input, path)) =
            self.whole_named_owned_place(self.module.syntax.nodes[operand].children[0])?
        else {
            return Ok(None);
        };
        self.budget.step(width)?;
        Ok((*result == input.ty).then_some(path))
    }

    pub(super) fn whole_named_owned_place(
        &mut self,
        node: NodeId,
    ) -> ResultOf<Option<(&'a ExpressionFacts<'g>, &'a PlacePath<'g>)>> {
        let name = self.ungroup(node)?;
        self.named_owned_place(name)
    }

    pub(super) fn named_owned_place(
        &mut self,
        name: NodeId,
    ) -> ResultOf<Option<(&'a ExpressionFacts<'g>, &'a PlacePath<'g>)>> {
        self.budget.step(1)?;
        if self.module.syntax.nodes[name].kind != NodeKind::ValueReference {
            return Ok(None);
        }
        self.budget.step(1)?;
        let input = self.value(name)?;
        Ok(input
            .path
            .as_ref()
            .filter(|path| {
                input.access == Access::Owned
                    && matches!(
                        path.root.kind,
                        DeclarationKind::Binding | DeclarationKind::Parameter
                    )
                    && path.projections.is_empty()
            })
            .map(|path| (input, path)))
    }

    fn check_exclusive_pattern_source(
        &mut self,
        pattern: NodeId,
        facts: &PatternFacts<'g>,
        elements: &[Type<'g>],
    ) -> ResultOf<Option<&'a PlacePath<'g>>> {
        let source = self.ungroup(facts.source.node)?;
        let syntax = &self.module.syntax.nodes[source];
        if syntax.kind != NodeKind::Prefix("&mut") {
            return Err(Stop::Pending(pattern));
        }
        let operand = self.ungroup(syntax.children[0])?;
        self.budget.step(facts.binders.len())?;
        let nested_reborrow = if self.module.syntax.nodes[operand].kind == NodeKind::Prefix("*") {
            let (width, nested) = self
                .primitive_tuple_width(elements, |_| Ok(true))?
                .ok_or(Stop::Pending(pattern))?;
            let path = self
                .named_exclusive_tuple_parent(operand, &facts.ty, width)?
                .ok_or(Stop::Pending(pattern))?;
            if nested && path.root.kind != DeclarationKind::Parameter {
                return Err(Stop::Pending(pattern));
            }
            nested.then_some(path)
        } else {
            self.budget.step(1)?;
            let input = self.value(operand)?;
            if self.module.syntax.nodes[operand].kind != NodeKind::ValueReference
                || input.access != Access::Owned
                || !matches!(&input.path, Some(path) if path.root.kind == DeclarationKind::Binding
                    && path.projections.is_empty())
                || !self.types.primitive_tuple_elements(elements, self.budget)?
            {
                return Err(Stop::Pending(pattern));
            }
            None
        };
        let supported = match facts.binders.as_slice() {
            [binder] => matches!(
                borrowed_binding_mode(Access::Writable, binder),
                Some(BorrowedMemberBinding::CopyScalar | BorrowedMemberBinding::ExclusiveView)
            ),
            binders => binders.iter().all(|binder| {
                borrowed_binding_mode(Access::Writable, binder)
                    == Some(BorrowedMemberBinding::CopyScalar)
            }),
        };
        if !supported {
            return Err(Stop::Pending(pattern));
        }
        Ok(nested_reborrow)
    }

    pub(super) fn declare_binding(
        &mut self,
        node: NodeId,
        initializer: NodeId,
        locals: &mut Vec<Slot>,
        depth: usize,
    ) -> ResultOf<()> {
        let pattern = self.module.syntax.nodes[node].children[0];
        match self.binding(node, depth)? {
            Binding::Discard => Ok(()),
            Binding::IrrefutableVariant { binder, .. } => {
                if let Some((site, binder)) = binder {
                    self.budget.reserve(1)?;
                    locals.push(self.local(binder.declaration, site, &binder.ty)?);
                }
                Ok(())
            }
            Binding::Name {
                declaration,
                ty,
                site,
            } => {
                if self.body == self.module.syntax.root && self.text_list_literal(initializer, ty) {
                    self.admit_text_list_owner(site)?;
                }
                let nested = match self.nested_transfer_slot(initializer, site, ty)? {
                    Some(slot) => Some(slot),
                    None => self.nested_construction_slot(initializer, site, ty)?,
                };
                let local = if let Some(slot) = nested {
                    self.budget.reserve(1)?;
                    self.budget.step(1)?;
                    self.bindings.nested_record_values.insert(declaration, slot);
                    slot
                } else if let Some(from) = self.nested_tuple_transfer_source(initializer, ty)? {
                    let slot = self.clone_region(from, site)?;
                    self.budget.reserve(1)?;
                    self.budget.step(1)?;
                    self.bindings.nested_tuple_bindings.insert(
                        declaration,
                        TupleBinding {
                            root: slot,
                            initializer: from,
                        },
                    );
                    slot
                } else if let Some(slot) = self.scoped_result_destination(initializer, site, ty)? {
                    self.budget.reserve(1)?;
                    self.budget.step(1)?;
                    self.bindings.named.insert(declaration, slot);
                    slot
                } else {
                    let slot = self.local(declaration, site, ty)?;
                    if self.nested_record_storage(ty)? {
                        self.budget.reserve(1)?;
                        self.budget.step(1)?;
                        self.bindings.nested_record_values.insert(declaration, slot);
                    }
                    slot
                };
                if self.exclusive_field_reborrow(initializer, ty) {
                    self.program.slots[local].exclusive_field_reborrow = true;
                    self.bindings.exclusive_field_reborrows += 1;
                }
                self.budget.reserve(1)?;
                locals.push(local);
                Ok(())
            }
            Binding::IrrefutableProduct {
                shape,
                facts,
                access,
                ..
            } => {
                self.budget.step(1)?;
                let syntax = &self.module.syntax.nodes[shape];
                let mut binders = facts.binders.iter();
                self.budget.reserve(binders.len())?;
                if syntax.kind == NodeKind::RecordPattern {
                    self.declare_record_pattern(node, shape, access, false, &mut binders, locals)?;
                    return if binders.next().is_none() {
                        Ok(())
                    } else {
                        Err(Stop::Pending(pattern))
                    };
                }
                for (position, &child) in syntax.children.iter().enumerate() {
                    self.budget.step(1)?;
                    let name = self.ungroup(child)?;
                    let syntax = &self.module.syntax.nodes[name];
                    if syntax.kind == NodeKind::BracketPattern {
                        for (inner, &child) in syntax.children.iter().enumerate() {
                            self.budget.step(1)?;
                            let leaf = self.ungroup(child)?;
                            match self.module.syntax.nodes[leaf].kind {
                                NodeKind::Wildcard => continue,
                                NodeKind::NamePattern => {}
                                _ => return Err(Stop::Pending(leaf)),
                            }
                            let binder = binders.next().ok_or(Stop::Pending(leaf))?;
                            if !matches!(product_member(access, &binder.projections),
                                Some(ProductMember::NestedTupleElement { outer, inner: index })
                                    if outer == position && index == inner)
                            {
                                return Err(Stop::Pending(leaf));
                            }
                            self.declare_product_local(node, leaf, binder, locals)?;
                        }
                        continue;
                    }
                    if syntax.kind == NodeKind::Wildcard {
                        continue;
                    }
                    if syntax.kind != NodeKind::NamePattern {
                        return Err(Stop::Pending(name));
                    }
                    let binder = binders.next().ok_or(Stop::Pending(name))?;
                    if !matches!(product_member(access, &binder.projections), Some(ProductMember::TupleElement(index)) if index == position)
                    {
                        return Err(Stop::Pending(name));
                    }
                    self.declare_product_local(node, name, binder, locals)?;
                }
                if binders.next().is_some() {
                    return Err(Stop::Pending(pattern));
                }
                Ok(())
            }
        }
    }

    fn declare_record_pattern(
        &mut self,
        node: NodeId,
        shape: NodeId,
        access: Access,
        nested: bool,
        binders: &mut std::slice::Iter<'_, PatternBinder<'g>>,
        locals: &mut Vec<Slot>,
    ) -> ResultOf<()> {
        self.budget.step(2)?;
        let syntax = &self.module.syntax.nodes[shape];
        let first =
            usize::from(syntax.children.first().is_some_and(|&child| {
                self.module.syntax.nodes[child].kind == NodeKind::PatternPath
            }));
        for &child in &syntax.children[first..] {
            self.budget.step(1)?;
            let field = &self.module.syntax.nodes[child];
            let NodeKind::PatternField { shorthand } = field.kind else {
                return Err(Stop::Pending(child));
            };
            let name = self.ungroup(field.children[usize::from(!shorthand)])?;
            self.budget.step(1)?;
            let kind = self.module.syntax.nodes[name].kind;
            if kind == NodeKind::RecordPattern && access == Access::Owned && !nested {
                self.declare_record_pattern(node, name, access, true, binders, locals)?;
            } else if kind != NodeKind::Wildcard {
                if !shorthand && kind != NodeKind::NamePattern {
                    return Err(Stop::Pending(name));
                }
                let binder = binders.next().ok_or(Stop::Pending(name))?;
                if !matches!(
                    (nested, product_member(access, &binder.projections)),
                    (false, Some(ProductMember::Field(_)))
                        | (true, Some(ProductMember::NestedField { .. }))
                ) {
                    return Err(Stop::Pending(name));
                }
                self.declare_product_local(node, name, binder, locals)?;
            }
        }
        Ok(())
    }

    fn declare_product_local(
        &mut self,
        node: NodeId,
        name: NodeId,
        binder: &PatternBinder<'g>,
        locals: &mut Vec<Slot>,
    ) -> ResultOf<()> {
        self.budget.step(1)?;
        if binder.declaration.start != self.module.syntax.nodes[name].span.start() {
            return Err(Stop::Pending(name));
        }
        if whole_product_child(binder) {
            self.budget.reserve(1)?;
            self.bindings.whole_child_patterns.insert(node);
        }
        locals.push(self.local(binder.declaration, name, &binder.ty)?);
        Ok(())
    }

    pub(super) fn shared_record_fields(
        &mut self,
        site: NodeId,
        referent: &Type<'g>,
    ) -> ResultOf<&'a [MemberType<'g>]> {
        let fields = self
            .types
            .record_fields(referent.as_ref())
            .ok_or(Stop::Pending(site))?;
        self.budget.step(fields.len())?;
        if !fields
            .iter()
            .all(|field| shared_pattern_member_type(field.ty.as_ref()))
            || self
                .types
                .outer_disposer(site, referent, self.budget)?
                .is_some()
        {
            return Err(Stop::Pending(site));
        }
        Ok(fields)
    }

    pub(super) fn bind_product(
        &mut self,
        node: NodeId,
        facts: &PatternFacts<'g>,
        (access, nested_reborrow): (Access, Option<&PlacePath<'g>>),
        record: Option<ExpressionProof<'a, 'g>>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let shared_fields = if access == Access::ReadOnly
            && let TypeTerm::Reference { referent, .. } = facts.ty.as_ref()
            && matches!(referent.as_ref(), TypeTerm::Nominal { .. })
        {
            let pattern = self.module.syntax.nodes[node].children[0];
            Some(self.shared_record_fields(pattern, referent)?)
        } else {
            None
        };
        let source = facts.source.node;
        let (mut nested_record, mut nested_tuple) = (false, false);
        let mut whole_child = false;
        if access == Access::Owned
            && let Pattern::Constructor(kind, children, _) = facts.pattern.as_ref()
        {
            if !self.bindings.whole_child_patterns.is_empty() {
                self.budget.step(1)?;
                whole_child = self.bindings.whole_child_patterns.contains(&node);
            }
            nested_record = whole_child && matches!(kind, Constructor::Record(_));
            nested_tuple = whole_child && matches!(kind, Constructor::Tuple(_));
            self.budget.step(children.len())?;
            for child in children {
                match (kind, child.as_ref()) {
                    (Constructor::Record(_), Pattern::Constructor(Constructor::Record(_), ..)) => {
                        nested_record = true
                    }
                    (Constructor::Tuple(_), Pattern::Constructor(Constructor::Tuple(_), ..)) => {
                        nested_tuple = true
                    }
                    _ => {}
                }
            }
        }
        let mut tuple_literal = None;
        let tuple_source = if nested_tuple {
            let (root, source_depth) = self.ungroup_expression_at(source, depth)?;
            self.budget.step(1)?;
            if self.module.syntax.nodes[root].kind == NodeKind::Bracket && !whole_child {
                tuple_literal = Some((root, source_depth));
                None
            } else {
                Some(
                    self.nested_tuple_transfer_source(root, &facts.ty)?
                        .ok_or(Stop::Pending(source))?,
                )
            }
        } else {
            None
        };
        let scratch = if let Some(from) = tuple_source {
            self.clone_region(from, source)?
        } else if tuple_literal.is_some() {
            self.nested_tuple_region(source, &facts.ty)?
                .ok_or(Stop::Pending(source))?
        } else if nested_record {
            self.nested_transfer_slot(source, source, &facts.ty)?
                .ok_or(Stop::Pending(source))?
        } else {
            self.slot(source, &facts.ty)?
        };
        if self.program.slots[scratch].custom_disposer.is_some()
            || self.program.slots[scratch].contains_guard()
        {
            return Err(Stop::Pending(node));
        }
        let mut tail = if access != Access::Owned {
            self.emit(node, Action::End(scratch), Edges::Next(next))?
        } else {
            self.cleanup(node, &[scratch], next)?
        };
        for binder in facts.binders.iter().rev() {
            self.budget.step(1)?;
            let into = *self
                .bindings
                .named
                .get(binder.declaration)
                .ok_or(Stop::Pending(node))?;
            let site = self.program.slots[into].node;
            if (nested_record || nested_tuple)
                && !matches!(binder.source_type.as_ref(), TypeTerm::Primitive(_))
                && !whole_product_child(binder)
            {
                return Err(Stop::Pending(site));
            }
            let member = product_member(access, &binder.projections).ok_or(Stop::Pending(site))?;
            let action = if access != Access::Owned {
                let projection = match member {
                    ProductMember::TupleElement(position) => {
                        self.place_steps(vec![Projection::TupleElement(position)])?
                    }
                    ProductMember::NestedTupleElement { outer, inner } => {
                        self.place_steps(vec![
                            Projection::TupleElement(outer),
                            Projection::TupleElement(inner),
                        ])?
                    }
                    ProductMember::Field(field) => {
                        let fields = shared_fields.ok_or(Stop::Pending(site))?;
                        self.budget.step(fields.len())?;
                        let field = fields
                            .iter()
                            .find(|candidate| &candidate.declaration.id == field)
                            .ok_or(Stop::Pending(site))?;
                        self.place_steps(vec![Projection::Field(field.declaration)])?
                    }
                    ProductMember::NestedField { .. } => return Err(Stop::Pending(site)),
                };
                let binding = borrowed_binding_mode(access, binder).ok_or(Stop::Pending(site))?;
                Action::BindBorrowedMember {
                    descriptor: scratch,
                    projection,
                    into,
                    binding,
                }
            } else {
                let from = match member {
                    ProductMember::TupleElement(position) if nested_tuple => {
                        self.nested_tuple_member_slot(site, scratch, position, None)?
                    }
                    ProductMember::TupleElement(position) => {
                        self.element(site, scratch, position)?
                    }
                    ProductMember::Field(field) => self.field(site, scratch, field)?,
                    ProductMember::NestedField { outer, inner } => {
                        self.nested_field(site, scratch, outer, inner)?.1
                    }
                    ProductMember::NestedTupleElement { outer, inner } if nested_tuple => {
                        self.nested_tuple_member_slot(site, scratch, outer, Some(inner))?
                    }
                    ProductMember::NestedTupleElement { .. } => return Err(Stop::Pending(site)),
                };
                Action::Read {
                    from,
                    into: Some(into),
                }
            };
            tail = self.emit(site, action, Edges::Next(tail))?;
        }
        if let Some((literal, source_depth)) = tuple_literal {
            return self.initialize_tuple_pattern_literal(
                literal,
                scratch,
                &facts.ty,
                tail,
                source_depth,
            );
        }
        if !nested_record
            && let Some(ExpressionProof::PatternRecord {
                constructor, depth, ..
            }) = record
        {
            return self.expression_with_proof(constructor, Some(scratch), tail, depth, record);
        }
        let proof = tuple_source
            .map(ExpressionProof::NestedTupleSource)
            .or_else(|| nested_reborrow.map(ExpressionProof::NestedTupleParent));
        self.expression_with_proof(source, Some(scratch), tail, depth, proof)
    }

    fn initialize_tuple_pattern_literal(
        &mut self,
        node: NodeId,
        into: Slot,
        expected: &Type<'g>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let (node, depth) = self.ungroup_expression_at(node, depth)?;
        let facts = self.normal_value(node)?;
        let (NodeKind::Bracket, Some(DataExpression::Tuple { elements }), TypeTerm::Tuple(types)) = (
            &self.module.syntax.nodes[node].kind,
            &facts.data,
            expected.as_ref(),
        ) else {
            return Err(Stop::Pending(node));
        };
        self.budget
            .step(self.program.slots[into].storage(into).len())?;
        if facts.access != Access::Owned || facts.ty != *expected || elements.len() != types.len() {
            return Err(Stop::Pending(node));
        }
        let mut tail = self.emit(node, Action::Init(into), Edges::Next(next))?;
        for (position, (&value, ty)) in elements.iter().zip(types).enumerate().rev() {
            let target = self.nested_tuple_member_slot(node, into, position, None)?;
            tail = match ty.as_ref() {
                TypeTerm::Tuple(_) => {
                    self.initialize_tuple_pattern_literal(value, target, ty, tail, depth + 1)?
                }
                TypeTerm::Primitive(_) => self.expression(value, Some(target), tail, depth + 1)?,
                _ => return Err(Stop::Pending(value)),
            };
        }
        Ok(tail)
    }
}
