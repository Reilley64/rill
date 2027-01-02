use super::*;

impl<'a, 'g> Build<'a, 'g, '_> {
    pub(super) fn propagates_directly(&mut self, node: NodeId) -> ResultOf<bool> {
        self.budget.step(1)?;
        let syntax = &self.module.syntax.nodes[node];
        Ok(match syntax.kind {
            NodeKind::Propagate | NodeKind::Wrap => true,
            NodeKind::Pipe => {
                self.budget.step(1)?;
                self.module.syntax.nodes[syntax.children[1]].kind
                    == (NodeKind::PipeStep { propagate: true })
            }
            _ => false,
        })
    }

    pub(super) fn checked_propagation(
        &mut self,
        node: NodeId,
        facts: &'a ExpressionFacts<'g>,
        depth: usize,
    ) -> ResultOf<CheckedPropagation<'a, 'g>> {
        self.checked_propagation_at(node, facts, depth, false)
    }

    fn checked_propagation_at(
        &mut self,
        node: NodeId,
        facts: &'a ExpressionFacts<'g>,
        depth: usize,
        statement: bool,
    ) -> ResultOf<CheckedPropagation<'a, 'g>> {
        let syntax = &self.module.syntax.nodes[node];
        let (id, result) = self.contract.return_contract.ok_or(Stop::Pending(node))?;
        let (exit, wrap, fresh) = match &facts.data {
            Some(DataExpression::Propagation(exit)) => (exit.as_ref(), None, None),
            Some(DataExpression::Wrapping(wrap)) => (&wrap.branch, Some(&wrap.construction), None),
            Some(DataExpression::ErrorPipe {
                construction,
                propagation,
            }) if syntax.kind == NodeKind::Pipe
                && propagation.can_return
                && !propagation.can_continue =>
            {
                (propagation.as_ref(), None, Some(construction.as_ref()))
            }
            _ => return Err(Stop::Pending(node)),
        };
        if !matches!(exit.target, PropagationTarget::Callable(target) if target == id) {
            return Err(Stop::Pending(node));
        }
        let piped = syntax.kind == NodeKind::Pipe;
        let (source, operand, source_facts) = if let Some(construction) = fresh {
            (node, &construction.result, None)
        } else if piped {
            (node, self.propagating_pipe_result(node, facts)?, None)
        } else {
            let source = syntax.children[0];
            let operand = self.value(source)?;
            if operand.access != Access::Owned {
                return Err(Stop::Pending(node));
            }
            (source, &operand.ty, Some(operand))
        };
        let mut result_text = None;
        let mut text_error = false;
        let (wrapper, option_take) = if let Some(error) = &exit.error {
            let role = if let Some((role, _)) = self.types.scalar_result_role(operand) {
                role
            } else if !piped
                && fresh.is_none()
                && let Some((role, success)) = self.types.text_error_result_role(operand)
                && (!owns_text(success) || !exit.can_continue)
            {
                text_error = true;
                role
            } else if statement
                && syntax.kind == NodeKind::Propagate
                && let Some((role, payload)) = self.types.text_result_role(operand)
                && source_facts
                    .and_then(|facts| facts.path.as_ref())
                    .is_some_and(|path| {
                        path.projections.is_empty()
                            && matches!(
                                path.root.kind,
                                DeclarationKind::Binding | DeclarationKind::Parameter
                            )
                    })
            {
                result_text = Some(payload);
                role
            } else {
                return Err(Stop::Pending(node));
            };
            let returns = if text_error {
                !matches!(result.as_ref(), TypeTerm::Variant { .. })
                    && self
                        .types
                        .text_error_result_role(result)
                        .is_some_and(|(_, success)| !owns_text(success))
                    && owns_text(&error.payload)
            } else {
                matches!(self.types.scalar_result_role(result), Some((_, None)))
                    && matches!(error.payload.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32")
            };
            if !returns
                || exit.success != &role.ok.id
                || exit.failure != &role.err.id
                || error.wrapper != &role.wrapper.id
            {
                return Err(Stop::Pending(node));
            }
            (Some(error.wrapper), None)
        } else {
            let (role, payload) = self
                .types
                .admitted_option(operand)
                .ok_or(Stop::Pending(node))?;
            let forwards_reference = match &payload {
                OptionPayload::Reference { ty: reference, .. } => {
                    matches!(result.as_ref(), TypeTerm::Nominal { declaration, arguments }
                        if *declaration == &role.declaration.id
                            && matches!(arguments.as_slice(), [ty] if ty == *reference))
                }
                _ => false,
            };
            if wrap.is_some()
                || exit.success != &role.some.id
                || exit.failure != &role.none.id
                || !(self.types.bool_option_role(result).is_some() || forwards_reference)
            {
                return Err(Stop::Pending(node));
            }
            let take = match payload {
                OptionPayload::Bool => None,
                OptionPayload::Reference { ty, .. } if syntax.kind == NodeKind::Propagate => {
                    let (name, source_depth) = self.ungroup_expression_at(source, depth)?;
                    let source = if self.module.syntax.nodes[name].kind == NodeKind::Call {
                        OptionTakeSource::RelayCall(self.check_option_relay_call(
                            node,
                            name,
                            operand,
                            source_depth,
                        )?)
                    } else {
                        let (_, path) = self.named_owned_place(name)?.ok_or(Stop::Pending(node))?;
                        let from = self.resolve_place(name, path)?;
                        OptionTakeSource::ReadReferenceCarrier(name, from)
                    };
                    Some((ty, source))
                }
                OptionPayload::Reference { .. } => return Err(Stop::Pending(node)),
                OptionPayload::Text(ty) => {
                    let source = if piped {
                        OptionTakeSource::PipeStep
                    } else if syntax.kind == NodeKind::Propagate {
                        self.check_option_text_source(
                            node,
                            source,
                            operand,
                            source_facts.ok_or(Stop::Pending(node))?,
                        )?
                    } else {
                        return Err(Stop::Pending(node));
                    };
                    Some((ty, source))
                }
            };
            (None, take)
        };
        Ok(CheckedPropagation {
            facts,
            exit,
            wrap,
            fresh,
            piped,
            source,
            operand,
            wrapper,
            option_take,
            result_text,
        })
    }

    pub(super) fn check_option_text_source(
        &mut self,
        node: NodeId,
        source: NodeId,
        operand: &Type<'g>,
        facts: &'a ExpressionFacts<'g>,
    ) -> ResultOf<OptionTakeSource<'a, 'g>> {
        self.budget.step(1)?;
        if let Some(path) = facts
            .path
            .as_ref()
            .filter(|path| path.projections.is_empty())
        {
            self.budget.step(1)?;
            return Ok(OptionTakeSource::Move(self.resolve_place(source, path)?));
        }
        let root = self.ungroup(source)?;
        let origin = if root == source {
            facts
        } else {
            self.budget.step(1)?;
            self.value(root)?
        };
        if matches!(origin.data, Some(DataExpression::Construction(_))) {
            return Ok(OptionTakeSource::Constructor);
        }
        self.budget.step(1)?;
        let call = origin.call.as_deref().ok_or(Stop::Pending(node))?;
        if self.module.syntax.nodes[root].kind != NodeKind::Call || call.pipe_input.is_some() {
            return Err(Stop::Pending(node));
        }
        self.check_exact_primitive_call(node, call, operand)?;
        Ok(OptionTakeSource::Factory)
    }

    pub(super) fn propagate(
        &mut self,
        node: NodeId,
        into: Option<Slot>,
        next: Pc,
        return_cleanup: Pc,
        depth: usize,
        statement: bool,
    ) -> ResultOf<Pc> {
        self.depth(depth)?;
        let facts = self.value(node)?;
        let checked = self.checked_propagation_at(node, facts, depth, statement)?;
        self.lower_checked_propagation(node, into, next, return_cleanup, depth, checked)
    }

    pub(super) fn lower_checked_propagation(
        &mut self,
        node: NodeId,
        into: Option<Slot>,
        next: Pc,
        return_cleanup: Pc,
        depth: usize,
        checked: CheckedPropagation<'a, 'g>,
    ) -> ResultOf<Pc> {
        let CheckedPropagation {
            facts,
            exit,
            wrap,
            fresh,
            piped,
            source,
            operand,
            wrapper,
            option_take,
            result_text,
        } = checked;
        let pipe_arguments = if piped
            && fresh.is_none()
            && let Some(call) = facts.call.as_deref()
            && let Some(arguments) = self.propagating_arguments(
                node,
                PropagatingCallOutput::CheckedPipeCarrier {
                    primitive_arguments_checked: matches!(
                        option_take,
                        Some((_, OptionTakeSource::PipeStep))
                    ),
                },
                call,
                Some(return_cleanup),
                depth,
            )? {
            self.budget.step(1)?;
            let flow = &self.fact(&node).ok_or(Stop::Pending(node))?.flow;
            let reaches_step = arguments.terminal_failure.is_none();
            if flow.pending
                || flow.normal != (reaches_step && exit.can_continue)
                || flow.returns != (arguments.can_return || reaches_step && exit.can_return)
            {
                return Err(Stop::Pending(node));
            }
            if !reaches_step {
                return self
                    .call_with_propagating_arguments(node, call, None, next, depth, arguments);
            }
            Some((call, arguments))
        } else {
            None
        };
        let (_, result) = self.contract.return_contract.ok_or(Stop::Pending(node))?;
        let scratch = self.slot(source, operand)?;
        let return_slot = if exit.can_return {
            let output = self.slot(node, result)?;
            let returning = self.check_retained(node, return_cleanup)?;
            let export = self.emit(node, Action::Export(output), Edges::Next(returning))?;
            Some((output, export))
        } else {
            None
        };
        let (success, failure) = if let Some(wrapper) = wrapper {
            let success = if !exit.can_continue {
                None
            } else {
                let (into, next) = match (into, result_text) {
                    (None, Some(ty)) => {
                        let payload = self.slot(node, ty)?;
                        (Some(payload), self.cleanup(node, &[payload], next)?)
                    }
                    _ => (into, next),
                };
                Some(self.emit(
                    node,
                    Action::TakeResultSuccess {
                        operand: scratch,
                        into,
                    },
                    Edges::Next(next),
                )?)
            };
            let failure = return_slot
                .map(|(output, export)| {
                    if let Some(data) = wrap {
                        self.wrap_result_failure(
                            node,
                            scratch,
                            data,
                            (output, export),
                            return_cleanup,
                            depth,
                        )
                    } else {
                        self.emit(
                            node,
                            Action::ForwardResultFailure {
                                operand: scratch,
                                into: output,
                                variant: exit.failure,
                                wrapper,
                            },
                            Edges::Next(export),
                        )
                    }
                })
                .transpose()?;
            (success, failure)
        } else {
            let success = if !exit.can_continue {
                None
            } else if let Some((ty, _)) = option_take {
                let (into, next) = if let Some(into) = into {
                    (into, next)
                } else {
                    let payload = self.slot(node, ty)?;
                    (payload, self.cleanup(node, &[payload], next)?)
                };
                Some(self.emit(
                    node,
                    Action::TakeOptionPayload {
                        operand: scratch,
                        into,
                    },
                    Edges::Next(next),
                )?)
            } else {
                let end = self.emit(node, Action::End(scratch), Edges::Next(next))?;
                Some(if let Some(into) = into {
                    self.emit(
                        node,
                        Action::CopyOptionPayload {
                            operand: scratch,
                            into,
                        },
                        Edges::Next(end),
                    )?
                } else {
                    end
                })
            };
            let failure = if let Some((output, export)) = return_slot {
                let empty = self.emit(
                    node,
                    Action::ConstructVariant {
                        variant: exit.failure,
                        payload: None,
                        into: output,
                        fresh_result_ok: false,
                    },
                    Edges::Next(export),
                )?;
                let end = if option_take.is_some() {
                    Action::EndEmptyOption(scratch)
                } else {
                    Action::End(scratch)
                };
                Some(self.emit(node, end, Edges::Next(empty))?)
            } else {
                None
            };
            (success, failure)
        };
        let split = match (success, failure) {
            (Some(yes), Some(no)) => self.emit(
                node,
                Action::TestVariant {
                    operand: scratch,
                    path: PlaceSteps::root(),
                    success: exit.success,
                },
                Edges::Branch { yes, no },
            )?,
            (Some(edge), None) | (None, Some(edge)) => edge,
            (None, None) => return Err(Stop::Pending(node)),
        };
        if let Some(construction) = fresh {
            self.construct_scalar_error(node, facts, construction, scratch, split, depth)
        } else if let Some((call, arguments)) = pipe_arguments {
            self.call_with_propagating_arguments(node, call, Some(scratch), split, depth, arguments)
        } else if piped {
            self.call(node, facts, Some(scratch), split, depth, Some(operand))
        } else if let Some((_, OptionTakeSource::Factory)) = option_take {
            self.expression_with_proof(
                source,
                Some(scratch),
                split,
                depth,
                Some(ExpressionProof::CallCarrier(operand)),
            )
        } else if let Some((_, OptionTakeSource::RelayCall(call))) = option_take {
            self.stage_option_relay_call(call, scratch, split)
        } else if let Some((_, OptionTakeSource::ReadReferenceCarrier(name, from))) = option_take {
            self.emit(
                name,
                Action::Read {
                    from,
                    into: Some(scratch),
                },
                Edges::Next(split),
            )
        } else if let Some((_, OptionTakeSource::Move(from))) = option_take {
            self.depth(depth)?;
            self.emit(
                source,
                Action::Move {
                    from,
                    into: Some(scratch),
                },
                Edges::Next(split),
            )
        } else {
            self.expression(source, Some(scratch), split, depth)
        }
    }

    pub(super) fn contains_unadmitted_propagation(
        &mut self,
        node: NodeId,
        admitted_root: Option<NodeId>,
        depth: usize,
    ) -> ResultOf<bool> {
        self.depth(depth)?;
        if Some(node) != admitted_root && self.propagates_directly(node)? {
            return Ok(true);
        }
        self.budget.step(1)?;
        for &child in &self.module.syntax.nodes[node].children {
            if self.contains_unadmitted_propagation(child, admitted_root, depth + 1)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn check_skipped_argument(
        &mut self,
        enclosing: NodeId,
        mut arg: NodeId,
        root: Option<NodeId>,
        mut depth: usize,
    ) -> ResultOf<()> {
        if let Some(root) = root {
            while arg != root {
                self.depth(depth)?;
                self.budget.step(1)?;
                arg = self.module.syntax.nodes[arg].children[0];
                depth += 1;
            }
            self.depth(depth)?;
            self.budget.step(2)?;
            let facts = self.value(root)?;
            let checked = self.checked_propagation(root, facts, depth)?;
            if let Some(wrap) = checked.wrap
                && checked.exit.can_return
            {
                self.checked_wrap_failure(root, wrap)?;
            }
            if let Some(fresh) = checked.fresh {
                self.checked_scalar_error(root, facts, fresh)?;
            } else if !checked.piped {
                self.check_skipped_carrier_producer(checked.source)?;
            }
            if checked.piped && checked.fresh.is_none() {
                let call = facts.call.as_deref().ok_or(Stop::Pending(root))?;
                return self.check_skipped_pipe(
                    enclosing,
                    root,
                    call,
                    checked.option_take.is_some(),
                    depth,
                );
            }
        }
        if self.contains_unadmitted_propagation(arg, root, depth)? {
            return Err(Stop::Pending(enclosing));
        }
        Ok(())
    }

    fn check_skipped_carrier_producer(&mut self, source: NodeId) -> ResultOf<()> {
        let node = self.ungroup(source)?;
        self.budget.step(2)?;
        let facts = self.value(node)?;
        if let Some(DataExpression::ErrorConstruction(data)) = &facts.data {
            self.checked_scalar_error(node, facts, data)?;
        } else if let Some(DataExpression::Construction(data)) = &facts.data {
            self.checked_variant_payload(node, data)?;
        } else {
            match self.module.syntax.nodes[node].kind {
                _ if projection(facts).is_some() => {}
                NodeKind::ValueReference => {}
                NodeKind::Call
                    if facts
                        .call
                        .as_deref()
                        .is_some_and(Self::direct_application_call) => {}
                _ => return Err(Stop::Pending(node)),
            }
        }
        Ok(())
    }

    fn check_skipped_pipe(
        &mut self,
        enclosing: NodeId,
        root: NodeId,
        call: &CallFacts<'g>,
        primitive_arguments_checked: bool,
        depth: usize,
    ) -> ResultOf<()> {
        self.budget.step(3)?;
        let [input, step] = self.module.syntax.nodes[root].children[..] else {
            return Err(Stop::Pending(root));
        };
        self.depth(depth + 1)?;
        let (callable, arguments) = match self.module.syntax.nodes[step].children[..] {
            [callable] => (callable, None),
            [callable, arguments] => (callable, Some(arguments)),
            _ => return Err(Stop::Pending(root)),
        };
        self.check_skipped_argument(enclosing, callable, None, depth + 2)?;
        let check_operand = |this: &mut Self, arg, depth| -> ResultOf<bool> {
            let root = this.ungroup(arg)?;
            let direct = this.propagates_directly(root)?;
            this.check_skipped_argument(enclosing, arg, direct.then_some(root), depth)?;
            Ok(direct)
        };
        let mut has_propagating_argument = check_operand(self, input, depth + 1)?;
        if let Some(arguments) = arguments {
            self.depth(depth + 2)?;
            self.budget.step(1)?;
            for &arg in &self.module.syntax.nodes[arguments].children {
                has_propagating_argument |= check_operand(self, arg, depth + 3)?;
            }
        }
        if has_propagating_argument && !primitive_arguments_checked {
            self.check_primitive_pipe_arguments(root, call)?;
        }
        Ok(())
    }

    fn check_primitive_pipe_arguments(
        &mut self,
        node: NodeId,
        call: &CallFacts<'g>,
    ) -> ResultOf<()> {
        for &arg in &call.arguments {
            self.budget.step(1)?;
            if !matches!(self.value(arg)?.ty.as_ref(), TypeTerm::Primitive(_)) {
                return Err(Stop::Pending(node));
            }
        }
        Ok(())
    }

    pub(super) fn check_value_call_propagation(
        &mut self,
        node: NodeId,
        allow_text_pair: bool,
        returning: Option<Pc>,
        depth: usize,
    ) -> ResultOf<Option<PropagatingValueCall<'a, 'g>>> {
        self.budget.step(1)?;
        let kind = self.module.syntax.nodes[node].kind;
        if !matches!(kind, NodeKind::Call | NodeKind::Pipe) {
            return Ok(None);
        }
        self.budget.step(1)?;
        if let Some(fact) = self.fact(&node)
            && let NodeFactKind::Expression(facts) = &fact.kind
            && let Some(call) = facts.call.as_deref()
        {
            let text_pair = allow_text_pair
                && kind == NodeKind::Call
                && matches!(facts.ty.as_ref(), TypeTerm::Tuple(_));
            let output = if text_pair {
                PropagatingCallOutput::TextPair(&facts.ty)
            } else {
                PropagatingCallOutput::Value(&facts.ty)
            };
            let Some(arguments) =
                self.propagating_arguments(node, output, call, returning, depth)?
            else {
                return Ok(None);
            };
            if fact.flow.pending
                || fact.flow.normal != arguments.terminal_failure.is_none()
                || fact.flow.returns != arguments.can_return
                || text_pair
                    && (fact.flow.diverges
                        || !fact.flow.breaks.is_empty()
                        || !fact.flow.continues.is_empty())
            {
                return Err(Stop::Pending(node));
            }
            Ok(Some(PropagatingValueCall {
                node,
                call,
                result: &facts.ty,
                discard_needs_cleanup: text_pair || owns_text(&facts.ty),
                arguments,
            }))
        } else {
            Ok(None)
        }
    }

    fn propagating_arguments(
        &mut self,
        node: NodeId,
        output: PropagatingCallOutput<'_, 'g>,
        call: &crate::analysis::scalars::CallFacts<'g>,
        returning: Option<Pc>,
        depth: usize,
    ) -> ResultOf<Option<PropagatingArguments>> {
        let pipe_formal = if let Some(input) = call.pipe_input {
            let mut position = None;
            for (i, &arg) in call.arguments.iter().enumerate() {
                self.budget.step(1)?;
                if arg == input {
                    position = Some(i);
                    break;
                }
            }
            Some(position.ok_or(Stop::Pending(node))?)
        } else {
            None
        };
        let order = || argument_staging_order(&call.arguments, pipe_formal).enumerate();
        let mut roots = Vec::new();
        let mut terminal_root_index = None;
        let mut can_return = false;
        for (position, (_, arg)) in order() {
            self.budget.step(1)?;
            let root = self.ungroup(arg)?;
            if self.propagates_directly(root)? {
                self.budget.step(1)?;
                let fact = self.fact(&root).ok_or(Stop::Pending(root))?;
                let NodeFactKind::Expression(value) = &fact.kind else {
                    return Err(Stop::Pending(root));
                };
                let exit = match &value.data {
                    Some(DataExpression::Propagation(exit)) => exit.as_ref(),
                    Some(DataExpression::Wrapping(wrap)) => &wrap.branch,
                    Some(DataExpression::ErrorPipe { propagation, .. }) => propagation.as_ref(),
                    _ => return Err(Stop::Pending(root)),
                };
                let mut composed_pipe = false;
                if terminal_root_index.is_none() {
                    self.budget.step(1)?;
                    if self.module.syntax.nodes[root].kind == NodeKind::Pipe
                        && let Some(pipe) = value.call.as_deref()
                    {
                        for &inner in &pipe.arguments {
                            self.budget.step(1)?;
                            let inner = self.ungroup(inner)?;
                            if self.propagates_directly(inner)? {
                                composed_pipe = true;
                                break;
                            }
                        }
                    }
                }
                let (continues, returns) = if composed_pipe {
                    let flow = &fact.flow;
                    if flow.pending
                        || flow.diverges
                        || !flow.breaks.is_empty()
                        || !flow.continues.is_empty()
                    {
                        return Err(Stop::Pending(root));
                    }
                    (flow.normal, flow.returns)
                } else {
                    (exit.can_continue, exit.can_return)
                };
                if !(returns || continues) {
                    return Err(Stop::Pending(node));
                }
                if terminal_root_index.is_none() {
                    can_return |= returns;
                    if !continues {
                        terminal_root_index = Some(roots.len());
                    }
                }
                self.budget.reserve(1)?;
                roots.push(PropagatingArgument {
                    evaluation_position: position,
                    root,
                    can_return: returns,
                });
            }
        }
        let Some(first) = roots.first() else {
            return Ok(None);
        };
        let returning = returning.ok_or(Stop::Pending(first.root))?;
        match output {
            PropagatingCallOutput::Value(expected) => {
                if !(owns_text(expected)
                    || matches!(expected.as_ref(), TypeTerm::Primitive(p) if matches!(p.name(), "bool" | "i32")))
                {
                    return Err(Stop::Pending(node));
                }
                self.check_exact_primitive_call(node, call, expected)?;
            }
            PropagatingCallOutput::TextPair(expected) => {
                self.budget.step(2)?;
                if !matches!(expected.as_ref(), TypeTerm::Tuple(fields)
                    if matches!(fields.as_slice(), [left, right] if owns_text(left) && owns_text(right)))
                {
                    return Err(Stop::Pending(node));
                }
                let ([arg], [postfix]) = (call.arguments.as_slice(), roots.as_slice()) else {
                    return Err(Stop::Pending(node));
                };
                self.budget.step(3)?;
                let syntax = &self.module.syntax.nodes[postfix.root];
                let argument = self.fact(arg).ok_or(Stop::Pending(*arg))?;
                let NodeFactKind::Expression(value) = &argument.kind else {
                    return Err(Stop::Pending(*arg));
                };
                let flow = &argument.flow;
                if call.pipe_input.is_some()
                    || syntax.kind != NodeKind::Propagate
                    || flow.pending
                    || flow.diverges
                    || !flow.breaks.is_empty()
                    || !flow.continues.is_empty()
                    || flow.normal != terminal_root_index.is_none()
                    || flow.returns != postfix.can_return
                    || !matches!(value.ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "bool")
                    || self
                        .types
                        .bool_option_role(&self.value(syntax.children[0])?.ty)
                        .is_none()
                    || self.contains_unadmitted_propagation(node, Some(postfix.root), depth)?
                {
                    return Err(Stop::Pending(node));
                }
                self.check_exact_primitive_call(node, call, expected)?;
                if terminal_root_index.is_some()
                    && self
                        .types
                        .outer_disposer(node, expected, self.budget)?
                        .is_some()
                {
                    return Err(Stop::Pending(node));
                }
            }
            PropagatingCallOutput::CheckedPipeCarrier {
                primitive_arguments_checked: true,
            } => {}
            PropagatingCallOutput::CheckedPipeCarrier {
                primitive_arguments_checked: false,
            } => {
                self.check_primitive_pipe_arguments(node, call)?;
            }
        }
        let terminal_failure = if let Some(index) = terminal_root_index {
            self.budget.step(1)?;
            let terminal = roots[index];
            let mut skipped = roots[index + 1..].iter().peekable();
            for (position, (_, arg)) in order().skip(terminal.evaluation_position + 1) {
                self.budget.step(1)?;
                let admitted_root = skipped
                    .next_if(|argument| argument.evaluation_position == position)
                    .map(|argument| argument.root);
                self.check_skipped_argument(node, arg, admitted_root, depth + 1)?;
            }
            roots.truncate(index);
            Some(terminal)
        } else {
            None
        };
        for argument in &roots {
            self.budget.step(1)?;
            if argument.can_return {
                continue;
            }
            self.budget.step(1)?;
            let syntax = &self.module.syntax.nodes[argument.root];
            if syntax.kind == NodeKind::Wrap
                && self.contains_unadmitted_propagation(syntax.children[1], None, depth + 1)?
            {
                return Err(Stop::Pending(node));
            }
        }
        Ok(Some(PropagatingArguments {
            continuing: roots,
            terminal_failure,
            can_return,
            pipe_formal,
            returning,
        }))
    }

    fn propagating_pipe_result(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
    ) -> ResultOf<&'a Type<'g>> {
        let call = facts.call.as_deref().ok_or(Stop::Pending(node))?;
        if call.pipe_input.is_none() {
            return Err(Stop::Pending(node));
        }
        let (parameters, result) = self.direct_application_signature(node, call)?;
        let option = self.types.admitted_option(result);
        if matches!(option, Some((_, OptionPayload::Reference { .. })))
            || !(option.is_some() || self.types.scalar_result_role(result).is_some())
        {
            return Err(Stop::Pending(node));
        }
        let owns_payload = matches!(option, Some((_, OptionPayload::Text(_))));
        self.check_exact_call_arguments(node, parameters, &call.arguments, !owns_payload)?;
        Ok(result)
    }

    fn checked_wrap_failure(
        &mut self,
        node: NodeId,
        data: &ErrorConstruction<'g>,
    ) -> ResultOf<(&'a Flow, &'g Span, &'g DeclarationId)> {
        let flow = self.wrap_failure_shape(node, data)?;
        let (origin, display) = self.wrap_failure_premises(node, data)?;
        Ok((flow, origin, display))
    }

    fn wrap_failure_shape(
        &mut self,
        node: NodeId,
        data: &ErrorConstruction<'g>,
    ) -> ResultOf<&'a Flow> {
        let role = self.types.typed.result_role().ok_or(Stop::Pending(node))?;
        let [left, right] = self.module.syntax.nodes[node].children[..] else {
            return Err(Stop::Pending(node));
        };
        let retained = data.retained.as_ref().ok_or(Stop::Pending(node))?;
        let (_, result) = self.contract.return_contract.ok_or(Stop::Pending(node))?;
        self.budget.step(1)?;
        let rhs = self.fact(&right).ok_or(Stop::Pending(right))?;
        let NodeFactKind::Expression(value) = &rhs.kind else {
            return Err(Stop::Pending(right));
        };
        let primitive =
            |ty: &Type<'g>, name| matches!(ty.as_ref(), TypeTerm::Primitive(p) if p.name() == name);
        let payloads = |name| primitive(&retained.payload, name) && primitive(&data.payload, name);
        if data.operation != ErrorOperation::Wrap
            || data.result != *result
            || data.failure != &role.err.id
            || data.wrapper != &role.wrapper.id
            || data.value != right
            || retained.operand != left
            || !matches!(&*retained.wrapper, TypeTerm::Nominal { declaration, arguments }
                if *declaration == data.wrapper && matches!(arguments.as_slice(), [payload] if *payload == retained.payload))
            || !(payloads("i32") || payloads("string") && !rhs.flow.normal)
            || value.ty != data.payload
        {
            return Err(Stop::Pending(node));
        }
        Ok(&rhs.flow)
    }

    fn wrap_failure_premises(
        &mut self,
        node: NodeId,
        data: &ErrorConstruction<'g>,
    ) -> ResultOf<(&'g Span, &'g DeclarationId)> {
        let retained = data.retained.as_ref().ok_or(Stop::Pending(node))?;
        self.budget.step(4)?;
        let bodies = self.types.typed.bodies();
        for goal in [&retained.no_borrow, &retained.sendable, &retained.shareable] {
            if !bodies
                .goal(goal)
                .is_ok_and(|fact| fact.state == GoalState::Proved)
            {
                return Err(Stop::Pending(node));
            }
        }
        let display = bodies
            .goal(&retained.display)
            .map_err(|_| Stop::Pending(node))?;
        let selected = display
            .selection
            .as_ref()
            .filter(|selected| {
                display.state == GoalState::Proved && selected.substitution.is_empty()
            })
            .ok_or(Stop::Pending(node))?;
        let tokens = &self.module.syntax.lexed.tokens;
        self.budget
            .step(1 + tokens.len().checked_ilog2().unwrap_or(0) as usize)?;
        let origin = &tokens
            .get(tokens.partition_point(|token| token.span.start() < data.origin.start()))
            .filter(|token| token.span == data.origin && token.span.bytes() == b"?")
            .ok_or(Stop::Pending(node))?
            .span;
        Ok((origin, selected.implementation))
    }

    fn wrap_result_failure(
        &mut self,
        node: NodeId,
        operand: Slot,
        data: &ErrorConstruction<'g>,
        output: (Slot, Pc),
        return_cleanup: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let flow = self.wrap_failure_shape(node, data)?;
        let i32_error =
            matches!(data.payload.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32");
        let premises = if i32_error {
            Some(self.wrap_failure_premises(node, data)?)
        } else {
            None
        };
        let right = data.value;
        let (root, root_depth) = self.ungroup_expression_at(right, depth)?;
        let facts = self.value(root)?;
        let postfix = self.module.syntax.nodes[root].kind == NodeKind::Propagate
            && matches!(facts.data, Some(DataExpression::Propagation(_)));
        if !postfix && !i32_error {
            return Err(Stop::Pending(right));
        }
        let (origin, cause_display) = match premises {
            Some(premises) => premises,
            None => self.wrap_failure_premises(node, data)?,
        };
        let payload = (!postfix || flow.normal)
            .then(|| self.slot(right, &data.payload))
            .transpose()?;
        let (rhs, temporary) = if postfix {
            let checked = self.checked_propagation(root, facts, root_depth)?;
            if checked.wrapper != Some(data.wrapper)
                || flow.normal != checked.exit.can_continue
                || flow.returns != checked.exit.can_return
                || flow.pending
                || flow.diverges
                || !flow.breaks.is_empty()
                || !flow.continues.is_empty()
            {
                return Err(Stop::Pending(right));
            }
            (Some((root_depth, checked)), None)
        } else {
            (
                None,
                self.temporary_projection_with_facts(root, facts, false)?,
            )
        };
        let (into, export) = output;
        let next = if let Some(payload) = payload {
            let next = if let Some(temp) = temporary {
                self.cleanup(node, &[temp.scratch], export)?
            } else {
                export
            };
            self.emit(
                node,
                Action::WrapResultFailure {
                    operand,
                    payload,
                    into,
                    variant: data.failure,
                    wrapper: data.wrapper,
                    origin,
                    cause_display,
                },
                Edges::Next(next),
            )?
        } else {
            export
        };
        if let Some((depth, checked)) = rhs {
            let returning = if flow.returns {
                self.retire_wrap_operand(node, root, operand, data, return_cleanup)?
            } else {
                return_cleanup
            };
            self.lower_checked_propagation(root, payload, next, returning, depth, checked)
        } else {
            self.stage_value(
                right,
                payload.ok_or(Stop::Pending(right))?,
                next,
                temporary,
                depth,
            )
        }
    }

    fn retire_wrap_operand(
        &mut self,
        node: NodeId,
        rhs: NodeId,
        operand: Slot,
        data: &ErrorConstruction<'g>,
        next: Pc,
    ) -> ResultOf<Pc> {
        let representation = self
            .types
            .typed
            .result_role()
            .and_then(|role| role.representation)
            .ok_or(Stop::Pending(node))?;
        let retained = data.retained.as_ref().ok_or(Stop::Pending(node))?;
        if self
            .types
            .outer_disposer(node, &retained.wrapper, self.budget)?
            .is_some()
        {
            return Err(Stop::Pending(node));
        }
        let _: fn(rill_error_storage::OwnedErr<i32>) = std::mem::drop;
        let _: fn(rill_error_storage::OwnedErr<String>) = std::mem::drop;
        self.emit(
            rhs,
            Action::DropResultFailure {
                operand,
                variant: data.failure,
                wrapper: data.wrapper,
                storage_source: representation.storage_source,
            },
            Edges::Next(next),
        )
    }

    pub(super) fn construct_variant(
        &mut self,
        node: NodeId,
        data: &Construction<'g>,
        into: Slot,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let TypeTerm::Variant { declaration, .. } = data.ty.as_ref() else {
            return Err(Stop::Pending(node));
        };
        let payload = if let Some(value) = self.checked_variant_payload(node, data)? {
            self.budget.step(1)?;
            let ty = &self.value(value)?.ty;
            Some((value, self.slot(value, ty)?))
        } else {
            None
        };
        let construct = self.emit(
            node,
            Action::ConstructVariant {
                variant: declaration,
                payload: payload.map(|(_, slot)| slot),
                into,
                fresh_result_ok: self.types.scalar_result_role(&data.ty).is_some_and(
                    |(role, _)| {
                        *declaration == &role.ok.id
                            && self.types.bool_result_error(&data.ty).is_some()
                    },
                ),
            },
            Edges::Next(next),
        )?;
        if let Some((value, slot)) = payload {
            self.expression(value, Some(slot), construct, depth)
        } else {
            Ok(construct)
        }
    }

    fn checked_variant_payload(
        &mut self,
        node: NodeId,
        data: &Construction<'g>,
    ) -> ResultOf<Option<NodeId>> {
        let TypeTerm::Variant { declaration, .. } = data.ty.as_ref() else {
            return Err(Stop::Pending(node));
        };
        let option = self.types.admitted_option(&data.ty).map(|(role, _)| role);
        let user_variant =
            crate::analysis::typed::admitted_enum(self.types.typed, &data.ty, 0, self.budget)?;
        match data.arguments.as_slice() {
            [] if option.is_some_and(|role| *declaration == &role.none.id) => Ok(None),
            [value]
                if option.is_some_and(|role| *declaration == &role.some.id)
                    || self
                        .types
                        .scalar_result_role(&data.ty)
                        .is_some_and(|(role, _)| *declaration == &role.ok.id)
                    || self.types.text_error_result_role(&data.ty).is_some_and(
                        |(role, success)| *declaration == &role.ok.id && !owns_text(success),
                    )
                    || (user_variant && data.fields.is_empty()) =>
            {
                Ok(Some(*value))
            }
            _ if !data.arguments.is_empty() && data.fields.is_empty() && user_variant => Ok(None),
            _ => Err(Stop::Pending(node)),
        }
    }

    fn checked_scalar_error(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        data: &ErrorConstruction<'g>,
    ) -> ResultOf<(NodeId, &'g DeclarationId)> {
        let (role, None) = self
            .types
            .scalar_result_role(&data.result)
            .ok_or(Stop::Pending(node))?
        else {
            return Err(Stop::Pending(node));
        };
        let syntax = &self.module.syntax.nodes[node];
        let piped = syntax.kind == NodeKind::Pipe;
        let (origin_node, origin) = match syntax.kind {
            NodeKind::Call if facts.ty == data.result => (node, &syntax.span),
            NodeKind::Pipe if matches!(facts.data, Some(DataExpression::ErrorPipe { .. })) => {
                self.budget.step(1)?;
                let step = syntax.children[1];
                (step, &self.module.syntax.nodes[step].span)
            }
            _ => return Err(Stop::Pending(node)),
        };
        let providers = role.providers.ok_or(Stop::Pending(node))?;
        if data.operation != ErrorOperation::Construct
            || data.retained.is_some()
            || data.failure != &role.err.id
            || data.wrapper != &role.wrapper.id
            || data.origin.snapshot() != origin.snapshot()
            || data.origin.start() != origin.start()
            || data.origin.end() != origin.start()
            || !matches!(data.payload.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32")
            || !facts.call.as_ref().is_some_and(|call| {
                call.callee == &providers.constructor.id
                    && call.arguments.as_slice() == [data.value]
                    && (!piped || call.pipe_input == Some(data.value))
            })
        {
            return Err(Stop::Pending(node));
        }
        self.budget.step(1)?;
        if self.value(data.value)?.ty != data.payload {
            return Err(Stop::Pending(node));
        }
        Ok((origin_node, &providers.constructor.id))
    }

    pub(super) fn construct_scalar_error(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        data: &ErrorConstruction<'g>,
        into: Slot,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let (origin_node, constructor) = self.checked_scalar_error(node, facts, data)?;
        let fresh_storage = match self.program.slots[into].cleanup {
            StorageCleanup::FreshBoolResult(storage)
                if self.types.bool_result_error(&data.result).is_some() =>
            {
                Some(storage.storage_source)
            }
            _ => None,
        };
        let payload = self.slot(data.value, &data.payload)?;
        let construct = self.emit(
            origin_node,
            Action::ConstructResultError {
                constructor,
                variant: data.failure,
                wrapper: data.wrapper,
                payload,
                into,
                fresh_storage,
            },
            Edges::Next(next),
        )?;
        self.expression(data.value, Some(payload), construct, depth)
    }
}
