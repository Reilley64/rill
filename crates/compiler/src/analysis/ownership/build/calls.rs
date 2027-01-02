use super::*;

impl<'a, 'g> Build<'a, 'g, '_> {
    fn retained_call_contract(
        &mut self,
        node: NodeId,
        call: &crate::analysis::scalars::CallFacts<'g>,
        position: usize,
        result: &Type<'g>,
        value_use: bool,
    ) -> ResultOf<RetainedContract<'a, 'g>> {
        let (formals, declared_result) = if call.callee.kind == DeclarationKind::Family {
            self.selected_signature(node, call)?
        } else {
            self.direct_application_signature(node, call)?
        };
        if declared_result != result {
            return Err(Stop::Pending(node));
        }
        let contract = if value_use
            && call.pipe_input.is_none()
            && matches!(declared_result.as_ref(), TypeTerm::Nominal { .. })
            && self.types.bool_option_role(declared_result).is_some()
        {
            let ([destination, seed, gate], 0) = (formals, position) else {
                return Err(Stop::Pending(node));
            };
            self.budget.step(3)?;
            let contents =
                retained_bool_contents_type(&destination.ty).ok_or(Stop::Pending(node))?;
            if seed.ty != *contents || gate.ty != *declared_result {
                return Err(Stop::Pending(node));
            }
            RetainedContract {
                contents,
                extra: Some(RetainedCallExtra::OptionBool),
                exclusive_source: false,
            }
        } else {
            retained_contract(
                self.types.typed,
                formals,
                declared_result,
                position,
                self.budget,
            )?
            .ok_or(Stop::Pending(node))?
        };
        for (formal, &actual) in formals.iter().zip(&call.arguments) {
            self.budget.step(1)?;
            if self.value(actual)?.ty != formal.ty {
                return Err(Stop::Pending(node));
            }
        }
        Ok(contract)
    }

    fn two_hop_call_route(
        &mut self,
        node: NodeId,
        call: &CallFacts<'g>,
        result: &Type<'g>,
        depth: usize,
    ) -> ResultOf<OriginalTwoHopBool> {
        let [destination, input] = call.arguments.as_slice() else {
            return Err(Stop::Pending(node));
        };
        self.budget.step(1)?;
        if self.module.syntax.nodes[node].kind != NodeKind::Call
            || call.pipe_input.is_some()
            || !call.defaults.is_empty()
            || call.selection.is_some()
            || !matches!(result.as_ref(), TypeTerm::Primitive(p) if p.name() == "void")
        {
            return Err(Stop::Pending(node));
        }
        let declarations = &self.types.typed.inventory().type_facts().declarations;
        let header = declarations.get(call.callee).ok_or(Stop::Pending(node))?;
        let (formal, contents) =
            retained_two_hop_bool_contract(header).ok_or(Stop::Pending(node))?;
        if self.normal_value(*input)?.ty != *contents {
            return Err(Stop::Pending(*input));
        }
        let (destination, _) = self.ungroup_expression_at(*destination, depth)?;
        let (root, ty) = self.immutable_named_value(destination)?;
        if *ty != formal.ty {
            return Err(Stop::Pending(destination));
        }
        self.original_two_hop_parameter(destination, root)
    }

    fn call_destination(
        &mut self,
        call: &crate::analysis::scalars::CallFacts<'g>,
        position: usize,
        args: &[Slot],
        contract: RetainedContract<'a, 'g>,
        depth: usize,
    ) -> ResultOf<CallDestination> {
        self.budget.step(args.len())?;
        let independent = contract.extra.map(|extra| match extra {
            RetainedCallExtra::Bool { position } => position,
            RetainedCallExtra::OptionBool => 2,
        });
        let mut sources = (0..args.len())
            .filter(|&i| i != position && independent != Some(i))
            .map(|i| args[i]);
        let input = sources.next();
        let second_input = sources.next();
        let destination = |storage| CallDestination {
            storage,
            argument: args[position],
            input,
            second_input,
            extra: contract.extra,
        };
        let option_call = matches!(contract.extra, Some(RetainedCallExtra::OptionBool));
        let (argument, _) = self.ungroup_expression_at(call.arguments[position], depth)?;
        let syntax = &self.module.syntax.nodes[argument];
        if syntax.kind == NodeKind::ValueReference {
            self.budget.step(1)?;
            let Some(path) = &self.value(argument)?.path else {
                return Err(Stop::Pending(argument));
            };
            if !path.projections.is_empty() {
                return Err(Stop::Pending(argument));
            }
            self.budget.step(2)?;
            let descriptor = *self
                .bindings
                .named
                .get(path.root)
                .ok_or(Stop::Pending(argument))?;
            let storage = if let Some(&RetainedContents::OneHop(contents)) =
                self.contract.retained.get(&descriptor)
            {
                CallStorage::ThroughParameter {
                    descriptor,
                    contents,
                }
            } else if !option_call && path.root.kind == DeclarationKind::Binding {
                CallStorage::ThroughAlias { descriptor }
            } else {
                return Err(Stop::Pending(argument));
            };
            return Ok(destination(storage));
        }
        if option_call || syntax.kind != NodeKind::Prefix("&mut") {
            return Err(Stop::Pending(argument));
        }
        let target = syntax.children[0];
        self.budget.step(1)?;
        let facts = self.value(target)?;
        let Some(path) = &facts.path else {
            return Err(Stop::Pending(target));
        };
        if facts.access != Access::Owned
            || facts.ty != *contract.contents
            || path.root.kind != DeclarationKind::Binding
        {
            return Err(Stop::Pending(target));
        }
        if !matches!(path.projections.as_slice(), [] | [PathProjection::Field(_)]) {
            return Err(Stop::Pending(target));
        }
        let place = self.resolve_place(target, path)?;
        Ok(destination(CallStorage::Local(place)))
    }

    fn lower_propagating_argument(
        &mut self,
        argument: PropagatingArgument,
        into: Option<Slot>,
        next: Pc,
        failure_cleanup: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        self.budget.step(2)?;
        self.propagate(argument.root, into, next, failure_cleanup, depth + 1, false)
    }

    fn stage_propagating_argument(
        &mut self,
        exits: &mut Vec<(PropagatingArgument, Pc)>,
        position: usize,
        slot: Slot,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Option<Pc>> {
        if exits.is_empty() {
            return Ok(None);
        }
        self.budget.step(1)?;
        let Some((argument, failure_cleanup)) =
            exits.pop_if(|(argument, _)| argument.evaluation_position == position)
        else {
            return Ok(None);
        };
        self.lower_propagating_argument(argument, Some(slot), next, failure_cleanup, depth)
            .map(Some)
    }

    pub(super) fn lower_propagating_value_call(
        &mut self,
        statement: NodeId,
        checked: PropagatingValueCall<'a, 'g>,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let PropagatingValueCall {
            node,
            call,
            result,
            discard_needs_cleanup,
            arguments,
        } = checked;
        let (into, next) =
            if into.is_none() && arguments.terminal_failure.is_none() && discard_needs_cleanup {
                let slot = self.slot(node, result)?;
                (Some(slot), self.cleanup(statement, &[slot], next)?)
            } else {
                (into, next)
            };
        self.call_with_propagating_arguments(node, call, into, next, depth, arguments)
    }

    pub(super) fn call_with_propagating_arguments(
        &mut self,
        node: NodeId,
        call: &crate::analysis::scalars::CallFacts<'g>,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
        arguments: PropagatingArguments,
    ) -> ResultOf<Pc> {
        if Some(call.callee) == self.types.dispose
            || into.is_some_and(|slot| self.program.slots[slot].contains_guard())
        {
            return Err(Stop::Pending(node));
        }
        let PropagatingArguments {
            continuing,
            terminal_failure,
            pipe_formal,
            returning,
            ..
        } = arguments;
        let reached = terminal_failure.map_or(call.arguments.len(), |arg| arg.evaluation_position);
        let order = argument_staging_order(&call.arguments, pipe_formal).take(reached);
        self.budget
            .reserve(reached + usize::from(terminal_failure.is_none()))?;
        let mut args = Vec::with_capacity(reached);
        for (_, arg) in order.clone() {
            self.budget.step(1)?;
            let ty = &self.value(arg)?.ty;
            args.push(self.slot(arg, ty)?);
        }
        self.budget.reserve(continuing.len())?;
        let mut argument_exits = Vec::with_capacity(continuing.len());
        for argument in continuing {
            self.budget.step(1)?;
            let failure_cleanup = if argument.can_return {
                self.cleanup(
                    argument.root,
                    &args[..argument.evaluation_position],
                    returning,
                )?
            } else {
                returning
            };
            argument_exits.push((argument, failure_cleanup));
        }
        let (call_index, mut entry) = if let Some(argument) = terminal_failure {
            let failure_cleanup = self.cleanup(argument.root, &args, returning)?;
            (
                None,
                self.lower_propagating_argument(argument, None, next, failure_cleanup, depth)?,
            )
        } else {
            if let Some(pipe) = pipe_formal {
                self.budget.step(pipe + 1)?;
                args[..=pipe].rotate_left(1);
            }
            let index = self.program.calls.len();
            self.program.calls.push(Call {
                callee: call.callee,
                forwarding_prefix: None,
                args: std::mem::take(&mut args),
                into,
                result: CallResult::Plain,
                destination: None,
            });
            (
                Some(index),
                self.emit(node, Action::Call(index), Edges::Next(next))?,
            )
        };
        for (position, (formal, arg)) in order.enumerate().rev() {
            self.budget.step(1)?;
            let slot = match call_index {
                Some(index) => self.program.calls[index].args[formal],
                None => args[position],
            };
            entry = if let Some(early) =
                self.stage_propagating_argument(&mut argument_exits, position, slot, entry, depth)?
            {
                early
            } else if position > 0 && self.is_exiting_value(arg) {
                let wrapped =
                    self.exits_ending_slots(node, &args[..position], self.statement_exits)?;
                let parent = std::mem::replace(&mut self.statement_exits, wrapped);
                let out = self.expression(arg, Some(slot), entry, depth + 1);
                self.statement_exits = parent;
                out?
            } else {
                self.expression(arg, Some(slot), entry, depth + 1)?
            };
        }
        Ok(entry)
    }

    fn borrows_record_result(
        &mut self,
        node: NodeId,
        call: &CallFacts<'g>,
        result: &Type<'g>,
        depth: usize,
    ) -> ResultOf<bool> {
        let (None, &[arg]) = (call.pipe_input, call.arguments.as_slice()) else {
            return Ok(false);
        };
        let TypeTerm::Reference {
            mutable: false,
            referent,
        } = result.as_ref()
        else {
            return Ok(false);
        };
        if !matches!(referent.as_ref(), TypeTerm::Primitive(_))
            && !shared_primitive_reference(referent)
        {
            return Ok(false);
        }
        self.budget.step(1)?;
        let actual = self.value(arg)?;
        let TypeTerm::Reference {
            mutable: false,
            referent: record,
        } = actual.ty.as_ref()
        else {
            return Ok(false);
        };
        if !matches!(record.as_ref(), TypeTerm::Nominal { .. }) {
            return Ok(false);
        }
        let leaf = match referent.as_ref() {
            TypeTerm::Reference {
                mutable: false,
                referent: leaf,
            } => leaf.as_ref(),
            ty => ty,
        };
        if !matches!(leaf, TypeTerm::Primitive(p) if p.name() == "bool")
            || !call.defaults.is_empty()
            || call.selection.is_some()
        {
            return Err(Stop::Pending(node));
        }
        let (formals, declared_result) = self.direct_application_signature(node, call)?;
        let fields = self.shared_record_fields(node, record)?;
        let [formal] = formals else {
            return Err(Stop::Pending(node));
        };
        self.budget.step(2 + fields.len())?;
        if formal.ty != actual.ty
            || declared_result != result
            || !fields.iter().any(|field| {
                shared_primitive_reference(&field.ty)
                    && (field.ty == *result || field.ty == *referent)
            })
        {
            return Err(Stop::Pending(node));
        }

        let (argument, argument_depth) = self.ungroup_expression_at(arg, depth + 1)?;
        let syntax = &self.module.syntax.nodes[argument];
        match syntax.kind {
            NodeKind::ValueReference => {
                let path = actual.path.as_ref().ok_or(Stop::Pending(arg))?;
                if path.root.kind != DeclarationKind::Parameter || !path.projections.is_empty() {
                    return Err(Stop::Pending(arg));
                }
            }
            NodeKind::Prefix("&") => {
                let (source, _) =
                    self.ungroup_expression_at(syntax.children[0], argument_depth + 1)?;
                let (owner, _) = self.named_owned_place(source)?.ok_or(Stop::Pending(arg))?;
                if owner.ty != *record {
                    return Err(Stop::Pending(arg));
                }
            }
            _ => return Err(Stop::Pending(arg)),
        }

        Ok(true)
    }

    pub(super) fn written_scalar_argument(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        call: &CallFacts<'g>,
        depth: usize,
    ) -> ResultOf<NodeId> {
        let pending = || Stop::Pending(node);
        let syntax = &self.module.syntax.nodes[node];
        let (NodeKind::Call, [callee, argument], [typed_argument]) = (
            syntax.kind,
            syntax.children.as_slice(),
            call.arguments.as_slice(),
        ) else {
            return Err(pending());
        };
        let (callee, _) = self.ungroup_expression_at(*callee, depth + 1)?;
        self.budget.step(1)?;
        if argument != typed_argument
            || call.pipe_input.is_some()
            || !call.defaults.is_empty()
            || facts.admission.is_some()
            || facts.ordinary_context.is_some()
            || !matches!(self.fact(&callee).map(|fact| &fact.kind),
                Some(NodeFactKind::Callee { declaration }) if std::ptr::eq(*declaration, call.callee))
        {
            return Err(pending());
        }
        Ok(*argument)
    }

    fn written_scalar_copy(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        call: &CallFacts<'g>,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let pending = || Stop::Pending(node);
        let argument = self.written_scalar_argument(node, facts, call, depth)?;
        if into.is_some_and(|slot| self.program.slots[slot].contains_guard()) {
            return Err(pending());
        }
        let input = &self.normal_value(argument)?.ty;
        let implementation = scalar::call_target(
            self.types.typed,
            self.module,
            node,
            call,
            facts,
            (input, None),
            self.budget,
        )?;
        let (root, argument_depth) = self.ungroup_expression_at(argument, depth + 1)?;
        let syntax = &self.module.syntax.nodes[root];
        match syntax.kind {
            NodeKind::ValueReference if self.named_owned_place(root)?.is_some() => {}
            NodeKind::Prefix("&") => {
                let [owner] = syntax.children.as_slice() else {
                    return Err(pending());
                };
                let (owner, _) = self.ungroup_expression_at(*owner, argument_depth + 1)?;
                let Some((owner, _)) = self.named_owned_place(owner)? else {
                    return Err(pending());
                };
                if owner.ty != facts.ty {
                    return Err(pending());
                }
            }
            _ => return Err(pending()),
        }

        let stage = self.slot(argument, input)?;
        self.budget.reserve(2)?;
        let index = self.program.calls.len();
        self.program.calls.push(Call {
            callee: implementation,
            forwarding_prefix: None,
            args: vec![stage],
            into,
            result: CallResult::ScalarCopy,
            destination: None,
        });
        let invoke = self.emit(node, Action::Call(index), Edges::Next(next))?;
        self.expression(argument, Some(stage), invoke, depth + 1)
    }

    fn scalar_dispose_target(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        call: &CallFacts<'g>,
        depth: usize,
        text: Option<TextElementDisposal<'g>>,
    ) -> ResultOf<&'g DeclarationId> {
        let pending = || Stop::Pending(node);
        let argument = self.written_scalar_argument(node, facts, call, depth)?;
        let (name, _) = self.ungroup_expression_at(argument, depth + 1)?;
        let (named, path) = self.named_owned_place(name)?.ok_or_else(pending)?;
        let actual = self.normal_value(argument)?;
        if !named.binding.is_some_and(|id| std::ptr::eq(id, path.root))
            || actual.ty != named.ty
            || actual.access != Access::Owned
            || !matches!(&actual.path, Some(actual) if std::ptr::eq(actual.root, path.root) && actual.projections.is_empty())
        {
            return Err(pending());
        }
        scalar::call_target(
            self.types.typed,
            self.module,
            node,
            call,
            facts,
            (&actual.ty, text),
            self.budget,
        )
    }

    fn record_field_dispose_target(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        call: &CallFacts<'g>,
        depth: usize,
        element: TextElementDisposal<'g>,
    ) -> ResultOf<()> {
        let pending = || Stop::Pending(node);
        let argument = self.written_scalar_argument(node, facts, call, depth)?;
        let (field, _) = self.ungroup_expression_at(argument, depth + 1)?;
        let actual = self.normal_value(argument)?;
        if self.module.syntax.nodes[field].kind != NodeKind::Field
            || actual.access != Access::Owned
            || !matches!(&actual.path, Some(path)
                if matches!(path.root.kind, DeclarationKind::Binding | DeclarationKind::Parameter)
                    && matches!(path.projections.as_slice(), [PathProjection::Field(_)]))
        {
            return Err(pending());
        }
        scalar::call_target(
            self.types.typed,
            self.module,
            node,
            call,
            facts,
            (&actual.ty, Some(element)),
            self.budget,
        )?;
        Ok(())
    }

    fn check_list_dispose_call(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        call: &CallFacts<'g>,
        argument: NodeId,
        disposal: ListDisposal<'g>,
        depth: usize,
    ) -> ResultOf<()> {
        let pending = || Stop::Pending(node);
        let (name, _) = self.ungroup_expression_at(argument, depth + 1)?;
        let (named, path) = self.named_owned_place(name)?.ok_or_else(pending)?;
        let actual = self.normal_value(argument)?;
        let Some(DataExpression::CanonicalCall(goal)) = &facts.data else {
            return Err(pending());
        };
        self.budget
            .step(1 + disposal.implementation.module.path.len())?;
        let goal = self
            .types
            .typed
            .bodies()
            .goal(goal)
            .map_err(|_| pending())?;
        if facts.ordinary_context.is_some()
            || !call.defaults.is_empty()
            || !(self.types.is_list_i32(&named.ty) || self.types.is_list_text(&named.ty))
            || actual.ty != named.ty
            || actual.access != Access::Owned
            || !matches!(&actual.path, Some(actual) if std::ptr::eq(actual.root, path.root) && actual.projections.is_empty())
            || goal.state != GoalState::Proved
            || goal.premise.is_some()
            || !matches!(&goal.judgment, GoalJudgment::Determine { family, inputs, .. }
                if std::ptr::eq(*family, call.callee) && matches!(inputs.as_slice(), [input] if *input == actual.ty))
            || !goal.selection.as_ref().is_some_and(|s| {
                s.implementation == disposal.implementation
                    && matches!(named.ty.as_ref(), TypeTerm::Nominal { arguments,.. } if matches!((arguments.as_slice(),s.substitution.as_slice()),([ty],[element]) if element.position==0 && *ty==element.argument))
            })
        {
            return Err(pending());
        }
        Ok(())
    }

    fn generic_shape(
        &self,
        result: &Type<'g>,
        callee: &DeclarationId,
        call: &CallFacts<'g>,
    ) -> bool {
        let typed = self.types.typed;
        if !typed
            .inventory()
            .type_facts()
            .declarations
            .get(callee)
            .is_some_and(|header| super::super::graph::admits_generic_body(typed, header))
        {
            return false;
        }
        let direct = |ty: &TypeTerm<'g>| {
            self.types.direct_call_type(ty)
                || matches!(
                    ty,
                    TypeTerm::Parameter { .. } | TypeTerm::Reference { mutable: false, .. }
                )
        };
        direct(result)
            && call
                .arguments
                .iter()
                .all(|&argument| self.value(argument).is_ok_and(|value| direct(&value.ty)))
    }

    fn family_view_shape(
        &self,
        facts: &ExpressionFacts<'g>,
        call: &CallFacts<'g>,
        into: Option<Slot>,
    ) -> bool {
        let syntax = &self.module.syntax.nodes;
        let [argument] = call.arguments.as_slice() else {
            return false;
        };
        let Some(selection) = call.selection.as_ref() else {
            return false;
        };
        let list = self.value(*argument).is_ok_and(|value| {
            matches!(value.ty.as_ref(), TypeTerm::Reference { mutable: true, referent }
                if self.types.is_list_i32(referent))
        });
        into.is_some()
            && !self.in_loop
            && list
            && selection.implementation.module == self.module.key
            && selection.implementation.kind == DeclarationKind::Implementation
            && selection.substitution.is_empty()
            && call.callee.kind == DeclarationKind::Family
            && call.callee.module.origin == Origin::Application
            && call.pipe_input.is_none()
            && call.defaults.is_empty()
            && call.scoped_join.is_none()
            && call.list_arrows.is_none()
            && syntax[*argument].kind == NodeKind::Prefix("&mut")
            && matches!(syntax[*argument].children.as_slice(), [operand]
                if syntax[*operand].kind == NodeKind::ValueReference)
            && matches!(facts.ty.as_ref(), TypeTerm::Reference { mutable: false, referent }
                if scalar::scalar(referent) == Some(Primitive::I32))
    }

    fn selected_signature(
        &mut self,
        node: NodeId,
        call: &CallFacts<'g>,
    ) -> ResultOf<(&'a [MemberType<'g>], &'a Type<'g>)> {
        let pending = || Stop::Pending(node);
        let selection = call.selection.as_ref().ok_or_else(pending)?;
        let implementation = selection.implementation;
        self.budget.step(1 + self.module.key.path.len())?;
        if implementation.module != self.module.key
            || implementation.kind != DeclarationKind::Implementation
            || !selection.substitution.is_empty()
        {
            return Err(pending());
        }
        let typed = self.types.typed;
        let ordinary = typed.inventory();
        let family = ordinary.captured_family(call.callee).ok_or_else(pending)?;
        self.budget.step(family.implementations.len())?;
        let header = &family
            .implementations
            .iter()
            .find(|body| body.source.declaration == *implementation)
            .ok_or_else(pending)?
            .header;
        let DeclarationShape::Function { parameters, result } = &header.shape else {
            return Err(pending());
        };
        if !header.binders.is_empty() || parameters.len() != call.arguments.len() {
            return Err(pending());
        }
        Ok((parameters, result))
    }

    fn family_retaining_shape(&self, facts: &ExpressionFacts<'g>, call: &CallFacts<'g>) -> bool {
        let syntax = &self.module.syntax.nodes;
        let Some(&destination) = call.arguments.first() else {
            return false;
        };
        let Some(selection) = call.selection.as_ref() else {
            return false;
        };
        if selection.implementation.module != self.module.key
            || selection.implementation.kind != DeclarationKind::Implementation
            || !selection.substitution.is_empty()
            || call.callee.kind != DeclarationKind::Family
            || call.callee.module.origin != Origin::Application
            || call.pipe_input.is_some()
            || !call.defaults.is_empty()
            || call.scoped_join.is_some()
            || call.list_arrows.is_some()
        {
            return false;
        }
        let plain = syntax[destination].kind == NodeKind::ValueReference;
        if !plain
            && !(syntax[destination].kind == NodeKind::Prefix("&mut")
                && matches!(syntax[destination].children.as_slice(), [operand]
                    if syntax[*operand].kind == NodeKind::ValueReference))
        {
            return false;
        }
        let mut types: [Option<&'a Type<'g>>; 4] = [None; 4];
        let Some(slots) = types.get_mut(..call.arguments.len()) else {
            return false;
        };
        for (slot, &argument) in slots.iter_mut().zip(&call.arguments) {
            let Ok(value) = self.value(argument) else {
                return false;
            };
            *slot = Some(&value.ty);
        }
        let contents = slots[0].and_then(|ty| {
            if plain {
                retained_list_candidate(self.types.typed, ty)
            } else {
                retained_contents_type(ty)
            }
        });
        retained_contract_of(
            slots.iter().map(|ty| ty.unwrap()),
            &facts.ty,
            0,
            contents,
            &mut |_| Ok(()),
        )
        .is_ok_and(|contract| contract.is_some())
    }

    fn call_family_selected(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        call: &CallFacts<'g>,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let pending = || Stop::Pending(node);
        let (Some(into), Some(selection), [argument]) =
            (into, call.selection.as_ref(), call.arguments.as_slice())
        else {
            return Err(pending());
        };
        let implementation = selection.implementation;
        let (parameters, result) = self.selected_signature(node, call)?;
        let [formal] = parameters else {
            return Err(pending());
        };
        let actual = self.normal_value(*argument)?;
        if *result != facts.ty
            || formal.ty != actual.ty
            || !matches!(formal.ty.as_ref(), TypeTerm::Reference { mutable: true, referent }
                if self.types.is_list_i32(referent))
        {
            return Err(pending());
        }
        let actual_ty = actual.ty.clone();
        let stage = self.slot(*argument, &actual_ty)?;
        self.budget.reserve(2)?;
        let index = self.program.calls.len();
        self.program.calls.push(Call {
            callee: implementation,
            forwarding_prefix: None,
            args: vec![stage],
            into: Some(into),
            result: CallResult::RetainsExclusiveInput,
            destination: None,
        });
        let call_pc = self.emit(node, Action::Call(index), Edges::Next(next))?;
        self.expression(*argument, Some(stage), call_pc, depth + 1)
    }

    pub(super) fn output_call_statement(
        &self,
        node: NodeId,
    ) -> Option<(&'a ExpressionFacts<'g>, &'a CallFacts<'g>)> {
        let facts = self.value(node).ok()?;
        let call = facts.call.as_deref()?;
        (matches!(facts.ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "never")
            && self.output_operation(call.callee) == Some(PrimitiveOperation::Panic))
        .then_some((facts, call))
    }

    pub(super) fn output_operation(&self, callee: &DeclarationId) -> Option<PrimitiveOperation> {
        let typed = self.types.typed;
        typed
            .output_bridge(callee)
            .or_else(|| typed.output_family_fact(callee))
    }

    fn append_callee(
        &mut self,
        facts: &ExpressionFacts<'g>,
        call: &CallFacts<'g>,
    ) -> ResultOf<bool> {
        let typed = self.types.typed;
        if typed.append_bridge(call.callee) {
            return Ok(true);
        }
        if call.callee.module.origin != Origin::Standard
            || call.callee.kind != DeclarationKind::Function
            || !Self::append_shape(facts, call)
        {
            return Ok(false);
        }
        let graph = typed.inventory().graph();
        Ok(graph
            .optional_standard(crate::loader::OptionalStandard::String)
            .filter(|module| graph.is_pinned_standard_source(module))
            .is_some_and(|module| module.key == call.callee.module))
    }

    fn append_shape(facts: &ExpressionFacts<'g>, call: &CallFacts<'g>) -> bool {
        call.arguments.len() == 2
            && matches!(
                call.callee.kind,
                DeclarationKind::Family | DeclarationKind::Function
            )
            && call.substitution.is_empty()
            && call.selection.is_none()
            && call.pipe_input.is_none()
            && call.defaults.is_empty()
            && call.scoped_join.is_none()
            && call.list_arrows.is_none()
            && matches!(facts.ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "void")
    }

    pub(super) fn diverging_call_statement(&self, node: NodeId) -> Option<&'a ExpressionFacts<'g>> {
        let facts = self.value(node).ok()?;
        let call = facts.call.as_deref()?;
        (matches!(facts.ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "never")
            && !self.flows_normally(node)
            && Self::direct_application_call(call))
        .then_some(facts)
    }

    pub(super) fn call_output(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        call: &CallFacts<'g>,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let pending = || Stop::Pending(node);
        let [argument] = call.arguments.as_slice() else {
            return Err(pending());
        };
        if call.callee.kind != DeclarationKind::Family
            || call.pipe_input.is_some()
            || !call.defaults.is_empty()
            || call.scoped_join.is_some()
            || call.list_arrows.is_some()
        {
            return Err(pending());
        }
        let actual = self.value(*argument)?.ty.clone();
        let text = |ty: &TypeTerm<'_>| matches!(ty, TypeTerm::Primitive(p) if p.name() == "string");
        let borrowed = matches!(actual.as_ref(), TypeTerm::Reference { mutable: false, referent }
            if text(referent));
        let result_is =
            |name: &str| matches!(facts.ty.as_ref(), TypeTerm::Primitive(p) if p.name() == name);
        let (callee, result, shape_ok) = if call.substitution.is_empty() {
            (
                call.callee,
                CallResult::Plain,
                borrowed && call.selection.is_none(),
            )
        } else if let (Some(selection), [substitution]) =
            (call.selection.as_ref(), call.substitution.as_slice())
        {
            (
                selection.implementation,
                CallResult::Plain,
                (borrowed || text(&actual))
                    && selection.substitution.is_empty()
                    && selection.implementation.module == call.callee.module
                    && selection.implementation.kind == DeclarationKind::Implementation
                    && substitution.argument == actual,
            )
        } else {
            return Err(pending());
        };
        if !shape_ok {
            return Err(pending());
        }
        keyed::charge(
            &call.callee.module,
            self.types.typed.bridge_count(),
            self.budget,
        )?;
        let result = if call.substitution.is_empty() {
            match self.types.typed.output_bridge(call.callee) {
                Some(PrimitiveOperation::WriteLine) if result_is("void") => CallResult::WriteLine,
                Some(PrimitiveOperation::Panic) if result_is("never") => CallResult::Panic,
                _ => return Err(pending()),
            }
        } else {
            match self.types.typed.output_family(call.callee) {
                Some(PrimitiveOperation::WriteLine) if result_is("void") => result,
                Some(PrimitiveOperation::Panic) if result_is("never") => result,
                _ => return Err(pending()),
            }
        };
        self.budget.reserve(2)?;
        let stage = self.slot(*argument, &actual)?;
        let index = self.program.calls.len();
        self.program.calls.push(Call {
            callee,
            forwarding_prefix: None,
            args: vec![stage],
            into,
            result,
            destination: None,
        });
        let call_pc = self.emit(node, Action::Call(index), Edges::Next(next))?;
        self.expression(*argument, Some(stage), call_pc, depth + 1)
    }

    fn call_append(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        call: &CallFacts<'g>,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let pending = || Stop::Pending(node);
        let [target, text] = call.arguments.as_slice() else {
            return Err(pending());
        };
        let bridge = call.callee.kind == DeclarationKind::Family;
        if !Self::append_shape(facts, call) {
            return Err(pending());
        }
        let target_ty = self.value(*target)?.ty.clone();
        let text_ty = self.value(*text)?.ty.clone();
        let string =
            |ty: &TypeTerm<'_>| matches!(ty, TypeTerm::Primitive(p) if p.name() == "string");
        if !matches!(target_ty.as_ref(), TypeTerm::Reference { mutable: true, referent } if string(referent))
            || !matches!(text_ty.as_ref(), TypeTerm::Reference { mutable: false, referent } if string(referent))
        {
            return Err(pending());
        }
        if bridge {
            keyed::charge(
                &call.callee.module,
                self.types.typed.bridge_count(),
                self.budget,
            )?;
            if !self.types.typed.append_bridge(call.callee) {
                return Err(pending());
            }
        }
        self.budget.reserve(3)?;
        let target_stage = self.slot(*target, &target_ty)?;
        let text_stage = self.slot(*text, &text_ty)?;
        let index = self.program.calls.len();
        self.program.calls.push(Call {
            callee: call.callee,
            forwarding_prefix: None,
            args: vec![target_stage, text_stage],
            into,
            result: if bridge {
                CallResult::AppendText
            } else {
                CallResult::Plain
            },
            destination: None,
        });
        let call_pc = self.emit(node, Action::Call(index), Edges::Next(next))?;
        let staged_text = self.expression(*text, Some(text_stage), call_pc, depth + 1)?;
        self.budget.step(1)?;
        let root = self.ungroup(*target)?;
        if matches!(
            self.module.syntax.nodes[root].kind,
            NodeKind::Prefix("&mut")
        ) {
            return self.expression(*target, Some(target_stage), staged_text, depth + 1);
        }
        self.budget.step(1)?;
        let parent = self.place(root)?;
        self.emit(
            *target,
            Action::Reborrow {
                parent,
                into: target_stage,
                exclusive: true,
                suspends: true,
            },
            Edges::Next(staged_text),
        )
    }

    fn admitted_shared_record_argument(&mut self, ty: &Type<'g>) -> ResultOf<bool> {
        let TypeTerm::Reference {
            mutable: false,
            referent,
        } = ty.as_ref()
        else {
            return Ok(false);
        };
        Ok(crate::analysis::typed::owned_record(
            self.types.typed,
            referent,
            0,
            self.budget,
        )?)
    }

    fn admitted_shared_enum_argument(&mut self, ty: &Type<'g>) -> ResultOf<bool> {
        let TypeTerm::Reference {
            mutable: false,
            referent,
        } = ty.as_ref()
        else {
            return Ok(false);
        };
        Ok(crate::analysis::typed::owned_enum(
            self.types.typed,
            referent,
            0,
            self.budget,
        )?)
    }

    fn scalar_borrow_temporary_argument(
        &mut self,
        arg: NodeId,
        arg_ty: &Type<'g>,
    ) -> ResultOf<Option<(NodeId, Slot)>> {
        let borrow_node = self.ungroup(arg)?;
        if self.module.syntax.nodes[borrow_node].kind != NodeKind::Prefix("&") {
            return Ok(None);
        }
        let TypeTerm::Reference {
            mutable: false,
            referent,
        } = arg_ty.as_ref()
        else {
            return Ok(None);
        };
        let producer = self.ungroup(self.module.syntax.nodes[borrow_node].children[0])?;
        let producer_kind = self.module.syntax.nodes[producer].kind;
        if !matches!(
            producer_kind,
            NodeKind::Call | NodeKind::Construction | NodeKind::Field
        ) {
            return Ok(None);
        }
        self.budget.step(1)?;
        let produced = self.value(producer)?;
        if matches!(producer_kind, NodeKind::Field) && produced.path.is_some() {
            return Ok(None);
        }
        let stage_ty: &Type<'g> = if produced.ty == *referent {
            &produced.ty
        } else if let TypeTerm::Variant { parent, .. } = produced.ty.as_ref()
            && **parent == **referent
        {
            referent
        } else {
            return Ok(None);
        };
        if produced.access != Access::Owned {
            return Ok(None);
        }
        let owned =
            crate::analysis::typed::owned_record(self.types.typed, stage_ty, 0, self.budget)?;
        let owned_enum =
            crate::analysis::typed::owned_enum(self.types.typed, stage_ty, 0, self.budget)?;
        if !(self.scalar_record(stage_ty)?
            || crate::analysis::typed::admitted_enum(self.types.typed, stage_ty, 0, self.budget)?
            || owned
            || owned_enum)
        {
            return Ok(None);
        }
        let backing = self.slot(producer, stage_ty)?;
        if self.program.slots[backing].moves && !owned && !owned_enum {
            return Err(Stop::Pending(arg));
        }
        Ok(Some((producer, backing)))
    }

    pub(super) fn call(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
        checked_carrier: Option<&Type<'g>>,
    ) -> ResultOf<Pc> {
        let Some(call) = facts.call.as_deref() else {
            let into = into.ok_or(Stop::Pending(node))?;
            if matches!(facts.ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32") {
                self.budget.step(1)?;
                let invocation = self
                    .fact(&node)
                    .and_then(|fact| fact.callable.as_ref()?.invocation.as_deref())
                    .filter(|invocation| invocation.mode == InvocationMode::Mutable)
                    .ok_or(Stop::Pending(node))?;
                return self.invoke_mutable_cell(node, invocation, into, next, depth);
            }
            return self.invoke_closure_pair(node, into, next, depth);
        };
        if Some(call.callee) == self.types.dispose {
            if call.pipe_input.is_some() {
                return Err(Stop::Pending(node));
            }
            let [arg] = call.arguments.as_slice() else {
                return Err(Stop::Pending(node));
            };
            let written = self.value(*arg)?;
            let path = written.path.as_ref().ok_or(Stop::Pending(*arg))?;
            let operand = if path.projections.is_empty() {
                self.resolve_place(*arg, path)?
            } else {
                self.read_value_place(*arg, written)?
            };
            let mut target = WrittenDisposal::Ordinary;
            if let Some(release) = self.program.slots[operand].guard_release() {
                let Some(DataExpression::NativeOwnership(native)) = &facts.data else {
                    return Err(Stop::Pending(node));
                };
                if native.action != NativeOwnershipAction::GuardRelease
                    || native.implementation != release.implementation
                    || native.entry != release.entry
                    || !matches!(native.substitution.as_slice(), [binding]
                        if matches!(binding.argument.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32"))
                {
                    return Err(Stop::Pending(node));
                }
            } else if let StorageCleanup::DisposeListI32(disposal)
            | StorageCleanup::DisposeListText(TextListDisposal {
                list: disposal, ..
            }) = self.program.slots[operand].cleanup
            {
                self.check_list_dispose_call(node, facts, call, *arg, disposal, depth)?;
            } else if matches!(&facts.data, Some(DataExpression::DescriptorEnd)) {
                if !path.projections.is_empty() {
                    return Err(Stop::Pending(node));
                }
                target = WrittenDisposal::Descriptor;
            } else {
                let actual = self.value(*arg)?;
                if scalar::scalar(&actual.ty).is_some()
                    && actual
                        .path
                        .as_ref()
                        .is_some_and(|path| path.projections.is_empty())
                {
                    target = WrittenDisposal::Scalar(
                        self.scalar_dispose_target(node, facts, call, depth, None)?,
                    );
                } else if owns_text(&actual.ty)
                    && let Some(disposal) = self.disposals.text_list
                {
                    self.scalar_dispose_target(node, facts, call, depth, Some(disposal.element))?;
                    target = WrittenDisposal::Text(disposal.element);
                } else if owns_text(&actual.ty)
                    && let Some(element) = self.disposals.record_field
                {
                    self.record_field_dispose_target(node, facts, call, depth, element)?;
                    target = WrittenDisposal::Text(element);
                } else if !matches!(actual.ty.as_ref(), TypeTerm::Primitive(_))
                    && !matches!((self.program.slots[operand].custom_disposer, &call.selection),
                        (Some(expected), Some(selection))
                            if selection.implementation == expected && selection.substitution.is_empty())
                {
                    return Err(Stop::Pending(node));
                }
            }
            let next = if let Some(into) = into {
                self.emit(node, Action::Init(into), Edges::Next(next))?
            } else {
                next
            };
            return self.emit(node, Action::Dispose { operand, target }, Edges::Next(next));
        }
        if self
            .types
            .typed
            .copy_role()
            .is_some_and(|copy| call.callee == &copy.id)
        {
            if checked_carrier.is_some() {
                return Err(Stop::Pending(node));
            }
            if matches!(&facts.data, Some(DataExpression::CallableCopy(_))) {
                return self.copy_closure(node, facts, call, into, next, depth);
            }
            return self.written_scalar_copy(node, facts, call, into, next, depth);
        }
        if checked_carrier.is_none() && self.output_operation(call.callee).is_some() {
            return self.call_output(node, facts, call, into, next, depth);
        }
        if checked_carrier.is_none() && self.append_callee(facts, call)? {
            return self.call_append(node, facts, call, into, next, depth);
        }
        if checked_carrier.is_none()
            && let Some(join) = call.scoped_join.as_deref()
        {
            if join.slots.iter().any(|slot| slot.result_origin.is_some()) {
                return self.stage_fresh_scoped_result(node, join, into, next, depth);
            }
            if join
                .slots
                .iter()
                .all(|slot| slot.reference_result.is_some())
            {
                return self.stage_scoped_reference_results(node, join, into, next, depth);
            }
        }
        if checked_carrier.is_none()
            && list_arrows::list_arrow_result_pair(&facts.ty, call.scoped_join.is_some())
        {
            let route = if let Some(join) = call.scoped_join.as_deref() {
                Some(list_arrows::ListArrowUse::Scoped(join))
            } else if call.selection.is_some() {
                call.list_arrows
                    .as_deref()
                    .map(list_arrows::ListArrowUse::Serial)
            } else {
                None
            };
            if let Some(route) = route {
                return self.call_two_list_arrows(node, route, into, next, depth);
            }
        }
        if checked_carrier.is_none()
            && into.is_some_and(|slot| {
                self.program.slots[slot].reference_option == Some(ReferenceOption::Shared)
            })
            && let Some(lookup) = self.list_element_lookup(facts)
        {
            return self.call_list_element_reference(node, lookup, into, next);
        }
        if checked_carrier.is_none()
            && let Some(into) = into.filter(|&slot| {
                self.program.slots[slot].reference_option == Some(ReferenceOption::Shared)
            })
            && let Some(callee) = self.list_lookup_callee(call)
        {
            return self.call_list_lookup(node, call, callee, into, next, depth);
        }
        let generic_callee = Self::generic_callee(call).filter(|&callee| {
            checked_carrier.is_none()
                && call.pipe_input.is_none()
                && call.defaults.is_empty()
                && call.scoped_join.is_none()
                && call.list_arrows.is_none()
                && self.generic_shape(&facts.ty, callee, call)
        });
        let generic = generic_callee.is_some();
        if checked_carrier.is_none() && !call.substitution.is_empty() && !generic {
            if self.family_view_shape(facts, call, into) {
                return self.call_family_selected(node, facts, call, into, next, depth);
            }
            if !self.family_retaining_shape(facts, call) {
                return self.call_declared_once(node, facts, call, into, next, depth);
            }
        }
        let family_store = checked_carrier.is_none() && !call.substitution.is_empty() && !generic;
        let result_call = self.result_call == Some(node) && Self::forwardable_call(call);
        if !(family_store || generic || result_call || Self::direct_application_call(call))
            || into.is_some_and(|slot| self.program.slots[slot].contains_guard())
        {
            return Err(Stop::Pending(node));
        }
        let result = checked_carrier.unwrap_or(&facts.ty);
        if self.types.is_list_i32(result)
            || self.types.is_list_text(result)
            || self.types.reference_option(result)
        {
            return Err(Stop::Pending(node));
        }
        if checked_carrier.is_none() && matches!(result.as_ref(), TypeTerm::Callable { .. }) {
            return self.call_callable_transfer(node, call, result, into, next, depth);
        }
        let borrows_record = checked_carrier.is_none()
            && !generic
            && into.is_some()
            && self.borrows_record_result(node, call, result, depth)?;
        let symbolic = |ty: &TypeTerm<'g>| {
            generic
                && matches!(
                    ty,
                    TypeTerm::Parameter { .. } | TypeTerm::Reference { mutable: false, .. }
                )
        };
        if !(borrows_record
            || self.types.direct_call_type(result)
            || symbolic(result)
            || checked_carrier.is_some() && self.types.admitted_option(result).is_some())
        {
            return Err(Stop::Pending(node));
        }
        let piped = call.pipe_input.is_some();
        let ordinary_pipe = piped && checked_carrier.is_none();
        let mut tuple_or_leaf_admitted =
            ordinary_pipe && self.admits_direct_tuple_or_leaf_call(call, result)?;
        let mut pipe_retention = None;
        if ordinary_pipe && !tuple_or_leaf_admitted {
            if !matches!(call.arguments.len(), 2..=4)
                || !matches!(result.as_ref(), TypeTerm::Primitive(p) if p.name() == "void")
            {
                return Err(Stop::Pending(node));
            }
            for (position, &arg) in call.arguments.iter().enumerate() {
                self.budget.step(1)?;
                let arg_ty = self.value(arg)?.ty.clone();
                if self
                    .types
                    .retained_contents(&arg_ty, self.budget)?
                    .is_some()
                {
                    pipe_retention = Some((
                        position,
                        self.retained_call_contract(node, call, position, result, false)?,
                    ));
                    break;
                }
            }
            if pipe_retention.is_none() {
                return Err(Stop::Pending(node));
            }
        }
        let mut retains_result = primitive_reference(result)
            || generic && matches!(result.as_ref(), TypeTerm::Reference { mutable: false, .. });
        if matches!(
            result.as_ref(),
            TypeTerm::Nominal { .. } | TypeTerm::Tuple(_)
        ) {
            let output = into.ok_or(Stop::Pending(node))?;
            for member in self.program.slots[output].storage(output).skip(1) {
                self.budget.step(1)?;
                if self.program.slots[member].reference_member {
                    if !matches!(result.as_ref(), TypeTerm::Tuple(_)) {
                        return Err(Stop::Pending(node));
                    }
                    retains_result = true;
                }
            }
        }
        let record_destination = call.arguments.iter().any(|&arg| {
            self.value(arg).is_ok_and(|value| {
                retained_record_candidate(&value.ty).is_some()
                    || retained_list_candidate(self.types.typed, &value.ty).is_some()
            })
        });
        self.budget.reserve(call.arguments.len() + 1)?;
        let mut args = Vec::with_capacity(call.arguments.len());
        let mut forwarding_prefix = None;
        let mut destination = None;
        let mut two_hop = None;
        let mut pipe_formal = None;
        for (position, &arg) in call.arguments.iter().enumerate() {
            self.budget.step(1)?;
            if Some(arg) == call.pipe_input {
                pipe_formal = Some(position);
            }
            let value = self.value(arg)?;
            let ty = value.ty.clone();
            if let Some(ForwardingStatement {
                call: statement,
                prefix,
            }) = self.delivery.statement
                && statement == node
                && call.arguments.len() == 1
                && !piped
                && scalar::scalar(&ty) == Some(Primitive::Bool)
                && value.refinement.is_none()
                && value.access == Access::Owned
                && value.place == TypedPlace::ReadOnly
                && value.path.as_ref().is_some_and(|p| {
                    p.root.kind == DeclarationKind::Parameter && p.projections.is_empty()
                })
            {
                forwarding_prefix = Some(prefix);
            }
            if self.types.reference_option(&ty) {
                return Err(Stop::Pending(arg));
            }
            if retained_two_hop_bool_type(&ty).is_some() {
                if position != 0 || checked_carrier.is_some() {
                    return Err(Stop::Pending(arg));
                }
                two_hop = Some(self.two_hop_call_route(node, call, result, depth + 1)?);
            } else if self.types.retained_contents(&ty, self.budget)?.is_some() {
                if !piped && destination.replace(position).is_some() {
                    return Err(Stop::Pending(arg));
                }
            } else if family_store && retained_list_candidate(self.types.typed, &ty).is_some() {
                return Err(Stop::Pending(node));
            } else if !borrows_record
                && !self.types.direct_call_type(&ty)
                && !symbolic(&ty)
                && !tuple_or_leaf_admitted
                && !((record_destination || result_call) && shared_record_reference(&ty))
                && !self.admitted_shared_record_argument(&ty)?
                && !self.admitted_shared_enum_argument(&ty)?
                && !crate::analysis::typed::owned_enum(self.types.typed, &ty, 0, self.budget)?
            {
                if !self.admits_direct_tuple_or_leaf_call(call, result)? {
                    return Err(Stop::Pending(arg));
                }
                tuple_or_leaf_admitted = true;
            }
            let slot = self.slot(arg, &ty)?;
            if self.program.slots[slot].contains_guard() {
                return Err(Stop::Pending(arg));
            }
            args.push(slot);
        }
        let index = self.program.calls.len();
        let retention = match (pipe_retention, destination) {
            (Some(checked), _) => Some(checked),
            (None, Some(position)) => Some((
                position,
                self.retained_call_contract(
                    node,
                    call,
                    position,
                    result,
                    into.is_some() && checked_carrier.is_none(),
                )?,
            )),
            (None, None) => None,
        };
        let destination = if let Some(route) = two_hop {
            Some(CallDestination {
                storage: CallStorage::ThroughTwoHopParameter(route),
                argument: args[0],
                input: Some(args[1]),
                second_input: None,
                extra: None,
            })
        } else {
            retention
                .map(|(position, contract)| {
                    self.call_destination(call, position, &args, contract, depth + 1)
                })
                .transpose()?
        };
        let callee = match (&call.selection, generic_callee) {
            (_, Some(callee)) => callee,
            (Some(selection), None) if family_store => selection.implementation,
            _ => call.callee,
        };
        let mut temporary_borrows: Vec<(NodeId, NodeId, Slot)> = Vec::new();
        let mut call_next = next;
        if call.pipe_input.is_none() && !borrows_record && !retains_result && destination.is_none()
        {
            for &arg in call.arguments.iter() {
                let ty = self.value(arg)?.ty.clone();
                if let Some((producer, backing)) =
                    self.scalar_borrow_temporary_argument(arg, &ty)?
                {
                    temporary_borrows.push((arg, producer, backing));
                }
            }
            if !temporary_borrows.is_empty() {
                let backings: Vec<Slot> = temporary_borrows.iter().map(|t| t.2).collect();
                call_next = self.cleanup(node, &backings, next)?;
            }
        }
        self.program.calls.push(Call {
            callee,
            forwarding_prefix,
            args,
            into,
            result: if borrows_record {
                CallResult::RetainsRecordInput
            } else if retains_result {
                CallResult::RetainsInputs
            } else {
                CallResult::Plain
            },
            destination,
        });
        let mut next = self.emit(node, Action::Call(index), Edges::Next(call_next))?;
        for (position, (i, arg)) in argument_staging_order(&call.arguments, pipe_formal)
            .enumerate()
            .rev()
        {
            self.budget.step(1)?;
            let slot = self.program.calls[index].args[i];
            let root = if destination.is_some() {
                self.ungroup_expression_at(arg, depth + 1)?.0
            } else {
                self.ungroup(arg)?
            };
            let existing_exclusive = matches!(
                self.value(arg)?.ty.as_ref(),
                TypeTerm::Reference { mutable: true, .. }
            ) && !matches!(
                self.module.syntax.nodes[root].kind,
                NodeKind::Prefix("&mut")
            );
            next = if existing_exclusive {
                let parent = match destination {
                    Some(CallDestination {
                        storage:
                            CallStorage::ThroughParameter { descriptor, .. }
                            | CallStorage::ThroughTwoHopParameter(OriginalTwoHopBool {
                                descriptor, ..
                            })
                            | CallStorage::ThroughAlias { descriptor, .. },
                        argument,
                        ..
                    }) if argument == slot => descriptor,
                    _ => {
                        self.budget.step(1)?;
                        self.place(root)?
                    }
                };
                self.emit(
                    arg,
                    Action::Reborrow {
                        parent,
                        into: slot,
                        exclusive: true,
                        suspends: true,
                    },
                    Edges::Next(next),
                )?
            } else if let Some((_, producer, backing)) =
                temporary_borrows.iter().find(|t| t.0 == arg).copied()
            {
                let borrow_pc = self.emit(
                    arg,
                    Action::Borrow {
                        from: backing,
                        into: slot,
                        exclusive: false,
                        retained_target: false,
                    },
                    Edges::Next(next),
                )?;
                self.expression(producer, Some(backing), borrow_pc, depth + 1)?
            } else if position > 0 && self.is_exiting_value(arg) {
                let mut prior_slots: Vec<Slot> = Vec::with_capacity(position);
                for (j, prior) in
                    argument_staging_order(&call.arguments, pipe_formal).take(position)
                {
                    prior_slots.push(self.program.calls[index].args[j]);
                    if let Some((_, _, backing)) = temporary_borrows.iter().find(|t| t.0 == prior) {
                        prior_slots.push(*backing);
                    }
                }
                let wrapped = self.exits_ending_slots(node, &prior_slots, self.statement_exits)?;
                let parent = std::mem::replace(&mut self.statement_exits, wrapped);
                let out = self.expression(arg, Some(slot), next, depth + 1);
                self.statement_exits = parent;
                out?
            } else {
                self.expression(arg, Some(slot), next, depth + 1)?
            };
        }
        Ok(next)
    }
}
