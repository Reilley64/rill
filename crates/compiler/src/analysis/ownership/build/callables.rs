use super::*;

#[derive(Default)]
pub(in crate::analysis::ownership) struct CallableEvidence {
    pub(in crate::analysis::ownership) copied_origins: BTreeSet<NodeId>,
    pub(in crate::analysis::ownership) declared_shared_frame: bool,
}

impl<'a, 'g> Build<'a, 'g, '_> {
    pub(super) fn closure(
        &mut self,
        node: NodeId,
        into: Slot,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        self.budget.step(1)?;
        let arrow = self
            .fact(&node)
            .and_then(|f| f.callable.as_ref()?.arrow.as_deref())
            .ok_or(Stop::Pending(node))?;
        let body = self.module.syntax.nodes[node].children[1];
        let mode = arrow.mode.ok_or(Stop::Pending(node))?;
        if arrow.premise.is_some() || !arrow.parameters.is_empty() {
            return Err(Stop::Pending(node));
        }
        if mode == InvocationMode::Mutable
            && matches!(arrow.result.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32")
        {
            return self.mutable_i32_cell(node, body, arrow, into, next, depth);
        }
        let (first, (first_site, first_depth), second) = match arrow.captures.as_slice() {
            [capture] => {
                let written = self.ungroup_expression_at(body, depth)?;
                if self.ungroup_expression_at(capture.site.node, depth)?.0 != written.0 {
                    return Err(Stop::Pending(node));
                }
                (capture, written, None)
            }
            [first, second] => {
                let (body, depth) = self.ungroup_expression_at(body, depth)?;
                self.budget.step(1)?;
                let Some(DataExpression::Tuple { elements }) = &self.value(body)?.data else {
                    return Err(Stop::Pending(node));
                };
                let [left, right] = elements.as_slice() else {
                    return Err(Stop::Pending(node));
                };
                let left = self.ungroup_expression_at(*left, depth + 1)?;
                let right = self.ungroup_expression_at(*right, depth + 1)?;
                let written = [left.0, right.0];
                let a = self.ungroup_expression_at(first.site.node, depth + 1)?.0;
                let b = self.ungroup_expression_at(second.site.node, depth + 1)?.0;
                if written == [a, b] {
                    (first, left, Some((second, right)))
                } else if written == [b, a] {
                    (second, left, Some((first, right)))
                } else {
                    return Err(Stop::Pending(node));
                }
            }
            _ => return Err(Stop::Pending(node)),
        };
        let carries_exclusive = |capture: &CaptureFact<'_>| {
            matches!(
                capture.ty.as_ref(),
                TypeTerm::Reference { mutable: true, .. }
            )
        };
        let local_exclusive =
            carries_exclusive(first) || second.is_some_and(|(fact, _)| carries_exclusive(fact));
        let capture = self.capture_slot(first, first_site, first_depth)?;
        let exclusive_bool_pair = mode == InvocationMode::Mutable
            && first.form == CaptureForm::ExplicitBorrow { mutable: true }
            && second.is_some_and(|(fact, _)| {
                fact.form == CaptureForm::Value
                    && matches!(fact.ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "bool")
            });
        let second = second
            .map(|(fact, (site, depth))| {
                let slot = self.capture_slot(fact, site, depth)?;
                let moves_source = |fact: &CaptureFact<'_>, slot: Slot| {
                    self.program.slots[slot].moves
                        && !matches!(fact.form, CaptureForm::ExplicitBorrow { .. })
                };
                if std::ptr::eq(first.path.root, fact.path.root)
                    && (moves_source(first, capture) || moves_source(fact, slot))
                {
                    return Err(Stop::Pending(node));
                }
                Ok((site, slot, depth))
            })
            .transpose()?;
        let layout = match (callable_field(&first.ty), second) {
            (Some(field), Some((site, slot, _)))
                if field != CallableField::ExclusiveBool || exclusive_bool_pair =>
            {
                let cost = if field == CallableField::ExclusiveBool {
                    1 + self.facts.nodes().len().max(1).ilog2() as usize
                } else {
                    1
                };
                self.budget.step(cost)?;
                callable_field(&self.value(site)?.ty).and_then(|second| {
                    let layout = callable_transport_layout(field, second)?;
                    let matches_cleanup = |field, slot: Slot| {
                        self.program.slots[slot].cleanup
                            == match field {
                                CallableField::OwnedString => StorageCleanup::Drop,
                                _ => StorageCleanup::End,
                            }
                    };
                    (matches_cleanup(field, capture) && matches_cleanup(second, slot))
                        .then_some(layout)
                })
            }
            _ => None,
        };
        let form = self.emit(
            node,
            Action::FormClosure {
                capture,
                second: second.map(|(_, slot, _)| slot),
                into,
                mode,
                cell_addend: None,
                layout,
                local_exclusive,
            },
            Edges::Next(next),
        )?;
        let tail = if let Some((site, slot, depth)) = second {
            self.expression(site, Some(slot), form, depth)?
        } else {
            form
        };
        self.expression(first_site, Some(capture), tail, first_depth)
    }

    fn mutable_i32_cell(
        &mut self,
        node: NodeId,
        body: NodeId,
        arrow: &ArrowFacts<'g>,
        into: Slot,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        self.depth(depth)?;
        self.budget.step(8)?;
        let pending = Stop::Pending(node);
        let syntax = &self.module.syntax.nodes;
        let (NodeKind::Block, [update, returning]) =
            (syntax[body].kind, syntax[body].children.as_slice())
        else {
            return Err(pending);
        };
        self.depth(depth + 1)?;
        let (NodeKind::Assignment("+="), [write, operand]) =
            (syntax[*update].kind, syntax[*update].children.as_slice())
        else {
            return Err(pending);
        };
        let (NodeKind::Return, [read]) = (
            syntax[*returning].kind,
            syntax[*returning].children.as_slice(),
        ) else {
            return Err(pending);
        };
        if !std::ptr::eq(arrow.site.module, &self.module.key)
            || arrow.site.node != node
            || !matches!(self.fact(returning).map(|f| &f.kind),
                Some(NodeFactKind::ArrowReturn { target }) if *target == node)
        {
            return Err(pending);
        }
        let (write, write_depth) = self.ungroup_expression_at(*write, depth + 2)?;
        let (read, _) = self.ungroup_expression_at(*read, depth + 2)?;
        let (operand, _) = self.ungroup_expression_at(*operand, depth + 2)?;
        let [first, second] = arrow.captures.as_slice() else {
            return Err(pending);
        };
        let capture = if [first.site.node, second.site.node] == [write, read] {
            first
        } else if [second.site.node, first.site.node] == [write, read] {
            second
        } else {
            return Err(pending);
        };
        if capture.path.root.kind != DeclarationKind::Binding {
            return Err(pending);
        }
        for use_ in [first, second] {
            let value = self.normal_value(use_.site.node)?;
            if !std::ptr::eq(use_.site.module, &self.module.key)
                || !use_.reachable
                || use_.through.is_some()
                || use_.form != CaptureForm::Value
                || use_.access != Access::Owned
                || use_.ty != arrow.result
                || use_.storage.as_ref() != Some(&arrow.result)
                || !std::ptr::eq(use_.path.root, capture.path.root)
                || !use_.path.projections.is_empty()
                || syntax[use_.site.node].kind != NodeKind::ValueReference
                || !value
                    .binding
                    .is_some_and(|id| std::ptr::eq(id, capture.path.root))
                || value.ty != arrow.result
                || (use_.site.node == write && value.place != TypedPlace::Writable)
            {
                return Err(pending);
            }
        }
        let literal = self.normal_value(operand)?;
        let Some(LiteralValue::Integer {
            magnitude,
            negative: false,
        }) = literal.literal.map(|e| e.value)
        else {
            return Err(pending);
        };
        if syntax[operand].kind != NodeKind::Literal || literal.ty != arrow.result {
            return Err(pending);
        }
        let addend = i32::try_from(magnitude).map_err(|_| pending)?;
        let stage = self.capture_slot(capture, write, write_depth)?;
        let form = self.emit(
            node,
            Action::FormClosure {
                capture: stage,
                second: None,
                into,
                mode: InvocationMode::Mutable,
                cell_addend: Some(addend),
                layout: None,
                local_exclusive: false,
            },
            Edges::Next(next),
        )?;
        self.expression(write, Some(stage), form, write_depth)
    }

    fn capture_slot(
        &mut self,
        capture: &CaptureFact<'g>,
        shape: NodeId,
        depth: usize,
    ) -> ResultOf<Slot> {
        let node = capture.site.node;
        self.budget.step(1)?;
        let syntax = &self.module.syntax.nodes[shape];
        if !capture.reachable || capture.through.is_some() || !capture.path.projections.is_empty() {
            return Err(Stop::Pending(node));
        }
        if matches!(
            capture.ty.as_ref(),
            TypeTerm::Reference { mutable: true, .. }
        ) {
            return self.local_exclusive_capture_slot(capture, shape, depth);
        }
        if !matches!(
            (capture.form, syntax.kind),
            (
                CaptureForm::ExplicitBorrow { mutable: false },
                NodeKind::Prefix("&")
            ) | (
                CaptureForm::Value | CaptureForm::CarriedReference { mutable: false },
                NodeKind::ValueReference
            )
        ) || !(matches!(capture.ty.as_ref(), TypeTerm::Primitive(_))
            || primitive_reference(&capture.ty))
        {
            return Err(Stop::Pending(node));
        }
        self.slot(node, &capture.ty)
    }

    fn local_exclusive_capture_slot(
        &mut self,
        capture: &CaptureFact<'g>,
        shape: NodeId,
        depth: usize,
    ) -> ResultOf<Slot> {
        let pending = Stop::Pending(capture.site.node);
        let TypeTerm::Reference {
            mutable: true,
            referent,
        } = capture.ty.as_ref()
        else {
            return Err(pending);
        };
        if !std::ptr::eq(capture.site.module, &self.module.key)
            || !matches!(referent.as_ref(), TypeTerm::Primitive(p) if p.name() == "bool")
            || capture.storage.as_ref() != Some(&capture.ty)
        {
            return Err(pending);
        }
        let syntax = &self.module.syntax.nodes[shape];
        let (source, ty, needs_writable) = match (capture.form, syntax.kind) {
            (CaptureForm::ExplicitBorrow { mutable: true }, NodeKind::Prefix("&mut"))
                if capture.access == Access::Writable
                    && capture.path.root.kind == DeclarationKind::Binding =>
            {
                let (operand, _) = self.ungroup_expression_at(syntax.children[0], depth + 1)?;
                if self.module.syntax.nodes[operand].kind != NodeKind::ValueReference {
                    return Err(pending);
                }
                (operand, referent, true)
            }
            (CaptureForm::CarriedReference { mutable: true }, NodeKind::ValueReference)
                if capture.access == Access::Owned
                    && capture.demand == Some(InvocationMode::Once) =>
            {
                (shape, &capture.ty, false)
            }
            _ => return Err(pending),
        };
        let value = self.normal_value(source)?;
        if value.access != Access::Owned
            || value.ty != *ty
            || (needs_writable && value.place != TypedPlace::Writable)
            || !value.path.as_ref().is_some_and(|path| {
                path.projections.is_empty() && std::ptr::eq(path.root, capture.path.root)
            })
        {
            return Err(pending);
        }
        self.slot(capture.site.node, &capture.ty)
    }

    pub(super) fn invoke_closure_pair(
        &mut self,
        node: NodeId,
        into: Slot,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        self.budget.step(2)?;
        let invocation = self
            .fact(&node)
            .and_then(|fact| fact.callable.as_ref()?.invocation.as_deref())
            .ok_or(Stop::Pending(node))?;
        let syntax = &self.module.syntax.nodes[node];
        let path = invocation.path.as_ref().ok_or(Stop::Pending(node))?;
        let borrowed = invocation.mode == InvocationMode::ReadOnly
            && invocation.access == Access::ReadOnly
            && path.projections.as_slice() == [PathProjection::Dereference];
        if syntax.kind != NodeKind::Call
            || syntax.children.as_slice() != [invocation.receiver]
            || !matches!(
                invocation.mode,
                InvocationMode::Once | InvocationMode::ReadOnly
            )
            || invocation.assumption.is_some()
            || path.root.kind != DeclarationKind::Binding
            || (!borrowed && (invocation.access != Access::Owned || !path.projections.is_empty()))
        {
            return Err(Stop::Pending(node));
        }
        let receiver = if invocation.mode == InvocationMode::ReadOnly {
            self.ungroup_expression_at(invocation.receiver, depth + 1)?
                .0
        } else {
            self.ungroup(invocation.receiver)?
        };
        if self.module.syntax.nodes[receiver].kind != NodeKind::ValueReference {
            return Err(Stop::Pending(node));
        }
        let value = self.value(receiver)?;
        let (ty, path) = if borrowed {
            self.budget.step(2)?;
            let TypeTerm::Reference {
                mutable: false,
                referent,
            } = value.ty.as_ref()
            else {
                return Err(Stop::Pending(node));
            };
            let descriptor = value.path.as_ref().ok_or(Stop::Pending(node))?;
            if value.access != Access::Owned
                || !std::ptr::eq(descriptor.root, path.root)
                || !descriptor.projections.is_empty()
            {
                return Err(Stop::Pending(node));
            }
            (referent, descriptor)
        } else {
            (&value.ty, path)
        };
        let TypeTerm::Callable {
            mode,
            parameters,
            result,
        } = ty.as_ref()
        else {
            return Err(Stop::Pending(node));
        };
        let TypeTerm::Tuple(elements) = result.as_ref() else {
            return Err(Stop::Pending(node));
        };
        if *mode != invocation.mode
            || !parameters.is_empty()
            || elements.len() != 2
            || self.program.slots[into].members != 2
        {
            return Err(Stop::Pending(node));
        }
        let call = if *mode == InvocationMode::ReadOnly {
            self.budget.step(3)?;
            if self.program.slots[into].moves
                || !elements.iter().all(|ty| {
                    matches!(ty.as_ref(), TypeTerm::Primitive(_)) && !owns_text(ty)
                        || shared_primitive_reference(ty)
                })
            {
                return Err(Stop::Pending(node));
            }
            if borrowed {
                self.budget.step(2)?;
                if !matches!(elements.as_slice(), [descriptor, bit]
                    if matches!(descriptor.as_ref(), TypeTerm::Reference { mutable: false, referent }
                        if scalar::scalar(referent) == Some(Primitive::Bool))
                        && scalar::scalar(bit) == Some(Primitive::Bool))
                {
                    return Err(Stop::Pending(node));
                }
            }
            let arrow = self
                .fact(&invocation.receiver)
                .and_then(|fact| fact.callable.as_ref()?.arrow.as_deref());
            if arrow.is_some_and(|arrow| {
                !std::ptr::eq(arrow.site.module, &self.module.key)
                    || arrow.mode != Some(InvocationMode::ReadOnly)
                    || arrow.result != *result
            }) {
                return Err(Stop::Pending(node));
            }
            PairCall::ReadOnly {
                typed_origin: arrow.map(|arrow| arrow.site.node),
            }
        } else {
            if invocation.consumed_receiver {
                self.consumed_receiver = Some(node);
            }
            PairCall::Once
        };
        let receiver = self.resolve_place(receiver, path)?;
        self.emit(
            node,
            Action::InvokeClosurePair {
                receiver,
                into,
                call,
            },
            Edges::Next(next),
        )
    }

    pub(super) fn copy_closure(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        call: &CallFacts<'g>,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let pending = || Stop::Pending(node);
        let into = into.ok_or_else(pending)?;
        let argument = self.written_scalar_argument(node, facts, call, depth)?;
        let (borrow, depth) = self.ungroup_expression_at(argument, depth + 1)?;
        let syntax = &self.module.syntax.nodes[borrow];
        let (NodeKind::Prefix("&"), [owner]) = (syntax.kind, syntax.children.as_slice()) else {
            return Err(pending());
        };
        let (owner, _) = self.ungroup_expression_at(*owner, depth + 1)?;
        let (value, path) = self.named_owned_place(owner)?.ok_or_else(pending)?;
        if value.ty != facts.ty {
            return Err(pending());
        }
        let from = self.resolve_place(owner, path)?;
        let Some(DataExpression::CallableCopy(copy)) = &facts.data else {
            return Err(pending());
        };
        self.budget.reserve(1)?;
        self.callable_evidence
            .copied_origins
            .insert(copy.origin.node);
        self.emit(node, Action::CopyClosure { from, into }, Edges::Next(next))
    }

    pub(super) fn invoke_mutable_cell(
        &mut self,
        node: NodeId,
        invocation: &InvocationFacts<'g>,
        into: Slot,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        self.budget.step(2)?;
        let pending = Stop::Pending(node);
        let syntax = &self.module.syntax.nodes[node];
        let Some(path) = &invocation.path else {
            return Err(pending);
        };
        if syntax.kind != NodeKind::Call
            || syntax.children.as_slice() != [invocation.receiver]
            || invocation.access != Access::Owned
            || invocation.assumption.is_some()
            || path.root.kind != DeclarationKind::Binding
            || !path.projections.is_empty()
        {
            return Err(pending);
        }
        let (receiver, _) = self.ungroup_expression_at(invocation.receiver, depth + 1)?;
        let value = self.normal_value(receiver)?;
        if self.module.syntax.nodes[receiver].kind != NodeKind::ValueReference
            || value.place != TypedPlace::Writable
            || !value.binding.is_some_and(|id| std::ptr::eq(id, path.root))
            || !matches!(value.ty.as_ref(), TypeTerm::Callable {
                mode: InvocationMode::Mutable, parameters, result,
            } if parameters.is_empty() && matches!(result.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32")
                && *result == self.value(node)?.ty)
        {
            return Err(pending);
        }
        let receiver = self.resolve_place(receiver, path)?;
        self.emit(
            node,
            Action::InvokeMutableI32Cell { receiver, into },
            Edges::Next(next),
        )
    }

    pub(super) fn call_callable_transfer(
        &mut self,
        node: NodeId,
        call: &crate::analysis::scalars::CallFacts<'g>,
        result: &Type<'g>,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let pending = || Stop::Pending(node);
        let (Some(into), [argument]) = (into, call.arguments.as_slice()) else {
            return Err(pending());
        };
        self.ungroup_expression_at(*argument, depth + 1)?;
        self.budget.step(1 + self.module.key.path.len())?;
        if call.callee.module != self.module.key
            || call.pipe_input.is_some()
            || !call.defaults.is_empty()
            || call.selection.is_some()
        {
            return Err(pending());
        }
        let headers = &self.types.typed.inventory().type_facts().declarations;
        let header = headers
            .get(call.callee)
            .filter(|header| std::ptr::eq(call.callee, &header.declaration.id))
            .ok_or_else(pending)?;
        let DeclarationShape::Function {
            parameters,
            result: declared,
        } = &header.shape
        else {
            return Err(pending());
        };
        let [formal] = parameters.as_slice() else {
            return Err(pending());
        };
        let actual = self.normal_value(*argument)?;
        let pair = callable_pair_result(declared, false).ok_or_else(pending)?;
        if header.declaration.public
            || header.declaration.scope.is_some()
            || !header.binders.is_empty()
            || callable_pair_result(&formal.ty, false) != Some(pair)
            || callable_pair_result(result, false) != Some(pair)
            || callable_pair_result(&actual.ty, true) != Some(pair)
            || actual.access != Access::Owned
        {
            return Err(pending());
        }
        let actual_ty = actual.ty.clone();
        let stage = self.slot(*argument, &actual_ty)?;
        self.budget.reserve(2)?;
        let index = self.program.calls.len();
        self.program.calls.push(Call {
            callee: &header.declaration.id,
            forwarding_prefix: None,
            args: vec![stage],
            into: Some(into),
            result: CallResult::TransfersCallable(header),
            destination: None,
        });
        let transfer = self.emit(node, Action::Call(index), Edges::Next(next))?;
        self.expression(*argument, Some(stage), transfer, depth + 1)
    }

    fn wrapper_invokes_formal(&self, wrapper: &Declaration) -> bool {
        let syntax = &self.module.syntax.nodes;
        let [_, body] = syntax[wrapper.node].children.as_slice() else {
            return false;
        };
        let [returned] = syntax[*body].children.as_slice() else {
            return false;
        };
        let [invocation] = syntax[*returned].children.as_slice() else {
            return false;
        };
        syntax[*body].kind == NodeKind::Block
            && syntax[*returned].kind == NodeKind::Return
            && syntax[*invocation].kind == NodeKind::Call
            && matches!(syntax[*invocation].children.as_slice(), [receiver]
                if syntax[*receiver].kind == NodeKind::ValueReference)
            && self.fact(invocation).is_some_and(|fact| {
                fact.callable
                    .as_ref()
                    .is_some_and(|callable| callable.invocation.is_some())
            })
    }

    pub(super) fn call_declared_once(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        call: &CallFacts<'g>,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let pending = || Stop::Pending(node);
        let at_call = |stop| match stop {
            Stop::Pending(_) => pending(),
            stop => stop,
        };
        let syntax = &self.module.syntax.nodes;
        let (Some(into), [argument], [substitution]) = (
            into,
            call.arguments.as_slice(),
            call.substitution.as_slice(),
        ) else {
            return Err(pending());
        };
        let lent = syntax[*argument].kind == NodeKind::Prefix("&");
        let written_actual = if lent {
            matches!(syntax[*argument].children.as_slice(), [operand]
                if syntax[*operand].kind == NodeKind::ValueReference)
                && scalar::scalar(&facts.ty) == Some(Primitive::Bool)
                && matches!(substitution.argument.as_ref(), TypeTerm::Callable {
                    mode: InvocationMode::ReadOnly,
                    parameters,
                    result,
                } if parameters.is_empty() && *result == facts.ty)
        } else {
            syntax[*argument].kind == NodeKind::Arrow
                && self.program.slots[into].members == 2
                && matches!(facts.ty.as_ref(), TypeTerm::Tuple(elements)
                    if matches!(elements.as_slice(), [descriptor, bit]
                        if matches!(descriptor.as_ref(), TypeTerm::Reference { mutable: false, referent }
                            if scalar::scalar(referent) == Some(Primitive::Bool))
                            && scalar::scalar(bit) == Some(Primitive::Bool)))
        };
        if !written_actual
            || call.callee.kind != DeclarationKind::Function
            || call.callee.module.origin != Origin::Application
            || call.pipe_input.is_some()
            || !call.defaults.is_empty()
            || call.selection.is_some()
            || call.scoped_join.is_some()
            || !matches!(syntax[node].children.as_slice(), [_, written] if written == argument)
        {
            return Err(pending());
        }
        if lent {
            let declarations = &self.module.declarations;
            let wrapper = call.declaration;
            if declarations
                .as_ptr_range()
                .contains(&std::ptr::from_ref(wrapper))
                && !self.wrapper_invokes_formal(wrapper)
            {
                return Err(pending());
            }
            self.budget
                .step((usize::BITS - declarations.len().leading_zeros() + 1) as usize)?;
            declarations
                .binary_search_by_key(&(call.callee.start, call.callee.kind), |d| {
                    (d.id.start, d.id.kind)
                })
                .ok()
                .map(|index| &declarations[index])
                .filter(|wrapper| std::ptr::eq(&wrapper.id, call.callee))
                .ok_or_else(pending)?;
        }
        self.budget.step(1 + self.module.key.path.len())?;
        if call.callee.module != self.module.key {
            return Err(pending());
        }
        let headers = &self.types.typed.inventory().type_facts().declarations;
        let header = headers
            .get(call.callee)
            .filter(|header| std::ptr::eq(call.callee, &header.declaration.id))
            .ok_or_else(pending)?;
        let ([binder], DeclarationShape::Function { parameters, result }) =
            (header.binders.as_slice(), &header.shape)
        else {
            return Err(pending());
        };
        let [formal] = parameters.as_slice() else {
            return Err(pending());
        };
        let subject = match (lent, formal.ty.as_ref()) {
            (false, _) => &formal.ty,
            (
                true,
                TypeTerm::Reference {
                    mutable: false,
                    referent,
                },
            ) => referent,
            (true, _) => return Err(pending()),
        };
        if header.declaration.public
            || header.declaration.scope.is_some()
            || binder.position != 0
            || substitution.position != 0
            || !std::ptr::eq(substitution.binder, &binder.declaration.id)
            || !matches!(subject.as_ref(), TypeTerm::Parameter { declaration, position: 0 }
                if std::ptr::eq(*declaration, &binder.declaration.id))
            || *result != facts.ty
        {
            return Err(pending());
        }
        let actual = if lent {
            self.normal_value(syntax[*argument].children[0])
        } else {
            self.normal_value(*argument)
        }
        .map_err(at_call)?;
        if actual.access != Access::Owned
            || actual.ty != substitution.argument
            || !matches!(actual.ty.as_ref(), TypeTerm::Callable { mode, parameters, result: output }
                if parameters.is_empty() && *output == *result
                    && (!lent || *mode == InvocationMode::ReadOnly))
            || lent
                && !actual.path.as_ref().is_some_and(|path| {
                    path.root.kind == DeclarationKind::Binding && path.projections.is_empty()
                })
        {
            return Err(pending());
        }
        let [_, body] = syntax[header.declaration.node].children.as_slice() else {
            return Err(pending());
        };
        let [returned] = syntax[*body].children.as_slice() else {
            return Err(pending());
        };
        let [invocation] = syntax[*returned].children.as_slice() else {
            return Err(pending());
        };
        if syntax[*body].kind != NodeKind::Block
            || syntax[*returned].kind != NodeKind::Return
            || syntax[*invocation].kind != NodeKind::Call
        {
            return Err(pending());
        }
        self.budget
            .step(4 * (self.facts.nodes().len().checked_ilog2().unwrap_or(0) as usize + 1) + 1)?;
        if !matches!(self.fact(returned).map(|fact| &fact.kind),
            Some(NodeFactKind::Return { target }) if std::ptr::eq(*target, call.callee))
        {
            return Err(pending());
        }
        let invoked = self
            .fact(invocation)
            .and_then(|fact| fact.callable.as_ref()?.invocation.as_deref())
            .ok_or_else(pending)?;
        let path = invoked.path.as_ref().ok_or_else(pending)?;
        let receiver = self.value(invoked.receiver).map_err(at_call)?;
        let (mode, access, projections, predicate) = if lent {
            (
                InvocationMode::ReadOnly,
                Access::ReadOnly,
                [PathProjection::Dereference].as_slice(),
                "callable",
            )
        } else {
            (
                InvocationMode::Once,
                Access::Owned,
                [].as_slice(),
                "callableOnce",
            )
        };
        if syntax[*invocation].children.as_slice() != [invoked.receiver]
            || syntax[invoked.receiver].kind != NodeKind::ValueReference
            || invoked.mode != mode
            || invoked.access != access
            || !std::ptr::eq(path.root, &formal.declaration.id)
            || path.projections.as_slice() != projections
            || !lent && receiver.access != Access::Owned
            || receiver.ty != formal.ty
            || self.value(*invocation).map_err(at_call)?.ty != *result
        {
            return Err(pending());
        }
        let goal = invoked
            .assumption
            .as_ref()
            .and_then(|id| self.types.typed.bodies().goal(id).ok())
            .ok_or_else(pending)?;
        let metadata = self.types.typed.inventory().headers();
        let metadata = metadata.get(call.callee).ok_or_else(pending)?;
        let [requirement] = metadata.requirements.as_slice() else {
            return Err(pending());
        };
        if !metadata.defaults.is_empty()
            || goal.state != GoalState::Assumption
            || goal.premise.is_some()
            || goal.hypothetical.is_some()
            || !std::ptr::eq(goal.source.module, &self.module.key)
            || goal.source.node != requirement.node
            || !matches!(&goal.judgment, GoalJudgment::Requirement {
                target: ordinary::RequirementTarget::Predicate(id),
                arguments,
            } if id.name() == predicate
                && matches!(arguments.as_slice(), [job, inputs, output]
                    if job == subject && output == result
                        && matches!(inputs.as_ref(), TypeTerm::Tuple(inputs) if inputs.is_empty())))
        {
            return Err(pending());
        }
        if lent {
            let stage = self.slot(*argument, &self.value(*argument).map_err(at_call)?.ty)?;
            let frame = self.emit(
                node,
                Action::InvokeDeclaredShared {
                    argument: stage,
                    into,
                    callee: &header.declaration.id,
                    formal: formal.declaration.node,
                    invocation: *invocation,
                },
                Edges::Next(next),
            )?;
            self.callable_evidence.declared_shared_frame = true;
            return self.expression(*argument, Some(stage), frame, depth + 1);
        }
        let stage = self.slot(*argument, &actual.ty)?;
        let frame = self.emit(
            node,
            Action::InvokeClosurePair {
                receiver: stage,
                into,
                call: PairCall::DeclaredOnce {
                    callee: &header.declaration.id,
                    formal: formal.declaration.node,
                    invocation: *invocation,
                },
            },
            Edges::Next(next),
        )?;
        self.closure(*argument, stage, frame, depth + 1)
    }
}
