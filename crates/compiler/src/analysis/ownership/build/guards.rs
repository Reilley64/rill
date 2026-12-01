use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GuardCarrier {
    Option,
    Result,
}

#[derive(Clone, Copy)]
pub(super) struct AdmittedGuard<'a, 'g> {
    carrier: GuardCarrier,
    pub(super) pattern: NodeId,
    pub(super) binder: Option<&'a PatternBinder<'g>>,
    pub(super) operand: NodeId,
    failure: NodeId,
}

impl<'a, 'g> Build<'a, 'g, '_> {
    pub(super) fn admitted_guard(&self, node: NodeId) -> Option<AdmittedGuard<'a, 'g>> {
        let nodes = &self.module.syntax.nodes;
        let syntax = &nodes[node];
        let [binding, failure] = syntax.children[..] else {
            return None;
        };
        if syntax.kind != NodeKind::Guard || nodes[binding].kind != NodeKind::GuardBinding {
            return None;
        }
        let [pattern, operand] = nodes[binding].children[..] else {
            return None;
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
            _ => return None,
        };
        let ty = &self.value(operand).ok()?.ty;
        let carrier = if self.types.admitted_option(ty).is_some_and(|(_, payload)| {
            matches!(payload, OptionPayload::Bool | OptionPayload::Text(_))
        }) {
            GuardCarrier::Option
        } else if self
            .types
            .scalar_result_role(ty)
            .is_some_and(|(_, variant)| variant.is_none())
            || self
                .types
                .text_error_result_role(ty)
                .is_some_and(|(_, success)| !owns_text(success))
        {
            GuardCarrier::Result
        } else {
            return None;
        };
        let diverges = self
            .fact(&failure)
            .is_some_and(|fact| !fact.flow.normal && !fact.flow.pending)
            && self.failure_ends_path(failure, carrier);
        let root = self.written_root(operand);
        let source = self.value(root).ok()?;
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
        (diverges && named_or_called).then_some(AdmittedGuard {
            carrier,
            pattern,
            binder,
            operand,
            failure,
        })
    }

    fn failure_ends_path(&self, block: NodeId, carrier: GuardCarrier) -> bool {
        let nodes = &self.module.syntax.nodes;
        if nodes[block].kind != NodeKind::Block {
            return false;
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
                        && (self.output_call(call) || self.diverging_call_statement(call).is_some())
                }
                _ => false,
            };
            if !admitted {
                return false;
            }
            if self
                .fact(&statement)
                .is_some_and(|fact| !fact.flow.normal && !fact.flow.pending)
            {
                return true;
            }
        }
        false
    }

    fn output_call(&self, node: NodeId) -> bool {
        self.value(node).is_ok_and(|facts| {
            facts.call.as_deref().is_some_and(|call| {
                call.callee.module.origin == Origin::Standard
                    && call.callee.module.path == "output.rill"
            })
        })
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
        let guard = self.admitted_guard(node).ok_or(Stop::Pending(node))?;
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
        let role = self
            .types
            .scalar_result_role(carrier)
            .map(|(role, _)| role)
            .or_else(|| {
                self.types
                    .text_error_result_role(carrier)
                    .map(|(role, _)| role)
            })
            .ok_or(Stop::Pending(node))?;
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
        let outer = std::mem::replace(&mut self.in_failure, true);
        let no = self.statement(guard.failure, end, exits, depth + 1);
        self.in_failure = outer;
        let no = no?;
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
        self.expression(source, Some(scratch), split, source_depth)
    }
}
