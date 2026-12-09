use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GuardCarrier {
    Option,
    Result,
}

#[derive(Clone, Copy)]
pub(in crate::analysis::ownership) struct AdmittedGuard<'a, 'g> {
    carrier: GuardCarrier,
    result: Option<&'a ResultRole<'g>>,
    pub(super) pattern: NodeId,
    pub(super) binder: Option<&'a PatternBinder<'g>>,
    pub(super) operand: NodeId,
    failure: NodeId,
}

impl<'a, 'g> Build<'a, 'g, '_> {
    pub(super) fn admitted_guard(
        &mut self,
        node: NodeId,
    ) -> ResultOf<Option<AdmittedGuard<'a, 'g>>> {
        let Some((guard, success)) = self.guard_shape(node)? else {
            return Ok(None);
        };
        let Some(success) = success.filter(|success| self.types.guard_payload_is_record(success))
        else {
            return Ok(Some(guard));
        };
        self.budget.step(1)?;
        if let Some(admitted) = self.admitted_results.get(&node) {
            return Ok(*admitted);
        }
        let admitted = self
            .types
            .guard_payload_owned(&success, self.budget)?
            .then_some(guard);
        self.budget.reserve(1)?;
        self.admitted_results.insert(node, admitted);
        Ok(admitted)
    }

    fn guard_shape(
        &mut self,
        node: NodeId,
    ) -> ResultOf<Option<(AdmittedGuard<'a, 'g>, Option<Type<'g>>)>> {
        let nodes = &self.module.syntax.nodes;
        let syntax = &nodes[node];
        let [binding, failure] = syntax.children[..] else {
            return Ok(None);
        };
        if syntax.kind != NodeKind::Guard || nodes[binding].kind != NodeKind::GuardBinding {
            return Ok(None);
        }
        let [pattern, operand] = nodes[binding].children[..] else {
            return Ok(None);
        };
        let binder = match (
            nodes[pattern].kind,
            self.fact(&pattern).map(|fact| &fact.kind),
        ) {
            (NodeKind::Wildcard, _) => None,
            (NodeKind::NamePattern, Some(NodeFactKind::Pattern(facts)))
                if facts.access == Access::Owned
                    && facts.coverage.exhaustive()
                    && matches!(facts.binders.as_slice(), [binder] if binder.projections.is_empty()) =>
            {
                facts.binders.first()
            }
            _ => return Ok(None),
        };
        let Ok(operand_facts) = self.value(operand) else {
            return Ok(None);
        };
        let ty = &operand_facts.ty;
        let mut result = None;
        let carrier = if self.types.admitted_option(ty).is_some_and(|(_, payload)| {
            matches!(payload, OptionPayload::Bool | OptionPayload::Text(_))
        }) {
            GuardCarrier::Option
        } else if let Some((role, success)) = self.types.guard_result_role(ty)
            && (self.body == self.module.syntax.root || !self.types.is_list_text(success))
        {
            result = Some((role, success.clone()));
            GuardCarrier::Result
        } else {
            return Ok(None);
        };
        let diverges = self
            .fact(&failure)
            .is_some_and(|fact| !fact.flow.normal && !fact.flow.pending)
            && self.failure_ends_path(failure, carrier)?;
        let root = self.written_root(operand);
        let Ok(source) = self.value(root) else {
            return Ok(None);
        };
        let named_or_called = match nodes[root].kind {
            NodeKind::ValueReference => source
                .path
                .as_ref()
                .is_some_and(|path| path.projections.is_empty()),
            NodeKind::Call => source
                .call
                .as_deref()
                .is_some_and(|call| call.pipe_input.is_none()),
            _ => false,
        };
        if !(diverges && named_or_called) {
            return Ok(None);
        }
        let (result, success) = match result {
            Some((role, success)) => (Some(role), Some(success)),
            None => (None, None),
        };
        let guard = AdmittedGuard {
            carrier,
            result,
            pattern,
            binder,
            operand,
            failure,
        };
        Ok(Some((guard, success)))
    }

    fn failure_ends_path(&mut self, block: NodeId, carrier: GuardCarrier) -> ResultOf<bool> {
        let nodes = &self.module.syntax.nodes;
        if nodes[block].kind != NodeKind::Block {
            return Ok(false);
        }
        for &statement in &nodes[block].children {
            let admitted = match (nodes[statement].kind, nodes[statement].children[..].len()) {
                (NodeKind::Break | NodeKind::Continue, _) => carrier == GuardCarrier::Option,
                (NodeKind::Return, 0) => carrier == GuardCarrier::Option,
                (NodeKind::Return, 1) => {
                    carrier == GuardCarrier::Option
                        && self.body != self.module.syntax.root
                        && self.plain_value(nodes[statement].children[0])
                }
                (NodeKind::ExpressionStatement, 1) => {
                    let call = nodes[statement].children[0];
                    nodes[call].kind == NodeKind::Call
                        && self.value(call).is_ok_and(|facts| {
                            facts.call.as_deref().is_some_and(|call_facts| {
                                call_facts.pipe_input.is_none()
                                    && call_facts
                                        .arguments
                                        .iter()
                                        .all(|&argument| self.plain_value(argument))
                            })
                        })
                        && (self.output_call(call)?
                            || self.diverging_call_statement(call).is_some())
                }
                _ => false,
            };
            if !admitted {
                return Ok(false);
            }
            if self
                .fact(&statement)
                .is_some_and(|fact| !fact.flow.normal && !fact.flow.pending)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn output_call(&mut self, node: NodeId) -> ResultOf<bool> {
        let Some(call) = self
            .value(node)
            .ok()
            .and_then(|facts| facts.call.as_deref())
        else {
            return Ok(false);
        };
        Ok(self.output_operation(call.callee)?.is_some())
    }
    fn plain_value(&self, node: NodeId) -> bool {
        let nodes = &self.module.syntax.nodes;
        let primitive = |node| {
            self.value(node)
                .is_ok_and(|facts| matches!(facts.ty.as_ref(), TypeTerm::Primitive(_)))
        };
        match nodes[node].kind {
            NodeKind::Literal | NodeKind::ValueReference => primitive(node),
            NodeKind::Prefix("&") => {
                nodes[nodes[node].children[0]].kind == NodeKind::ValueReference
                    && self.value(node).is_ok_and(|facts| {
                        matches!(
                            facts.ty.as_ref(),
                            TypeTerm::Reference { mutable: false, .. }
                        )
                    })
            }
            _ => false,
        }
    }

    pub(super) fn declare_guard_binder(
        &mut self,
        guard: AdmittedGuard<'a, 'g>,
        locals: &mut Vec<Slot>,
    ) -> ResultOf<()> {
        if let Some(binder) = guard.binder {
            if self.body == self.module.syntax.root && self.types.is_list_text(&binder.ty) {
                self.admit_text_list_owner(guard.pattern)?;
            }
            let local = self.local(binder.declaration, guard.pattern, &binder.ty)?;
            self.budget.reserve(1)?;
            locals.push(local);
        }
        Ok(())
    }

    pub(super) fn guard(
        &mut self,
        node: NodeId,
        next: Pc,
        exits: Exits,
        depth: usize,
    ) -> ResultOf<Pc> {
        let guard = self.admitted_guard(node)?.ok_or(Stop::Pending(node))?;
        let AdmittedGuard {
            binder,
            operand,
            failure,
            ..
        } = guard;
        let into = match binder {
            Some(binder) => {
                let (slot, nested) = self.binding_destination(guard.pattern, binder.declaration)?;
                if nested {
                    return Err(Stop::Pending(node));
                }
                Some(slot)
            }
            None => None,
        };
        let (source, source_depth) = self.ungroup_expression_at(operand, depth + 2)?;
        if guard.carrier == GuardCarrier::Result {
            return self.guard_result(
                guard,
                into,
                (source, source_depth),
                (next, exits),
                (node, depth),
            );
        }
        let facts = self.value(source)?;
        let carrier = &self.value(operand)?.ty;
        let (role, payload) = self
            .types
            .admitted_option(carrier)
            .ok_or(Stop::Pending(node))?;
        let take = match payload {
            OptionPayload::Text(ty) => {
                let take = self.check_option_text_source(node, source, carrier, facts)?;
                Some((ty, take))
            }
            _ => None,
        };
        let scratch = self.slot(source, carrier)?;
        let end = self.emit(
            node,
            Action::None,
            if self.body == self.module.syntax.root {
                Edges::FinishStartup
            } else {
                Edges::End
            },
        )?;
        let clean = if take.is_some() {
            Action::EndEmptyOption(scratch)
        } else {
            Action::End(scratch)
        };
        let exits = Exits {
            returning: exits
                .returning
                .map(|target| self.emit(node, clean, Edges::Next(target)))
                .transpose()?,
            looping: match exits.looping {
                Some(looping) => Some(Loop {
                    breaks: self.emit(node, clean, Edges::Next(looping.breaks))?,
                    continues: self.emit(node, clean, Edges::Next(looping.continues))?,
                }),
                None => None,
            },
        };
        let outer = std::mem::replace(&mut self.in_failure, true);
        let no = self.statement(failure, end, exits, depth + 1);
        self.in_failure = outer;
        let no = no?;
        let yes = if let Some((ty, _)) = take {
            let (into, next) = match into {
                Some(into) => (into, next),
                None => {
                    let payload = self.slot(guard.pattern, ty)?;
                    (payload, self.cleanup(node, &[payload], next)?)
                }
            };
            self.emit(
                node,
                Action::TakeOptionPayload {
                    operand: scratch,
                    into,
                },
                Edges::Next(next),
            )?
        } else {
            let end = self.emit(node, Action::End(scratch), Edges::Next(next))?;
            match into {
                Some(into) => self.emit(
                    node,
                    Action::CopyOptionPayload {
                        operand: scratch,
                        into,
                    },
                    Edges::Next(end),
                )?,
                None => end,
            }
        };
        let split = self.emit(
            node,
            Action::TestVariant {
                operand: scratch,
                success: &role.some.id,
            },
            Edges::Branch { yes, no },
        )?;
        match take {
            Some((_, OptionTakeSource::Factory)) => self.expression_with_proof(
                source,
                Some(scratch),
                split,
                source_depth,
                Some(ExpressionProof::CallCarrier(carrier)),
            ),
            Some((_, OptionTakeSource::Move(from))) => self.emit(
                source,
                Action::Move {
                    from,
                    into: Some(scratch),
                },
                Edges::Next(split),
            ),
            _ => self.expression(source, Some(scratch), split, source_depth),
        }
    }

    fn guard_result(
        &mut self,
        guard: AdmittedGuard<'a, 'g>,
        into: Option<Slot>,
        (source, source_depth): (NodeId, usize),
        (next, exits): (Pc, Exits),
        (node, depth): (NodeId, usize),
    ) -> ResultOf<Pc> {
        let carrier = &self.value(guard.operand)?.ty;
        let role = guard.result.ok_or(Stop::Pending(node))?;
        let scratch = if self.types.scalar_result_role(carrier).is_some() {
            self.slot(source, carrier)?
        } else {
            self.types.prove_no_variant_disposer(
                source,
                carrier,
                [role.ok, role.err],
                self.budget,
            )?;
            self.allocate_slot((source, carrier), true, StorageCleanup::Unlowered, None)?
        };
        let end = self.emit(
            node,
            Action::None,
            if self.body == self.module.syntax.root {
                Edges::FinishStartup
            } else {
                Edges::End
            },
        )?;
        let outer = std::mem::replace(&mut self.in_failure, true);
        let no = self.statement(guard.failure, end, exits, depth + 1);
        self.in_failure = outer;
        let no = no?;
        let (_, success) = self
            .types
            .guard_result_role(carrier)
            .ok_or(Stop::Pending(node))?;
        let (into, next) = match into {
            None if !matches!(success.as_ref(), TypeTerm::Primitive(_)) || owns_text(success) => {
                if self.body == self.module.syntax.root && self.types.is_list_text(success) {
                    self.admit_text_list_owner(guard.pattern)?;
                }
                let payload = self.slot(guard.pattern, success)?;
                (Some(payload), self.cleanup(node, &[payload], next)?)
            }
            into => (into, next),
        };
        let yes = self.emit(
            node,
            Action::TakeResultSuccess {
                operand: scratch,
                into,
            },
            Edges::Next(next),
        )?;
        let split = self.emit(
            node,
            Action::TestVariant {
                operand: scratch,
                success: &role.ok.id,
            },
            Edges::Branch { yes, no },
        )?;
        let outer = self.result_call.replace(source);
        let lowered = self.expression(source, Some(scratch), split, source_depth);
        self.result_call = outer;
        lowered
    }
}
