// docs/rfcs/0003-expressions-bindings-and-control-flow.md
use super::*;
use crate::analysis::scalars::data::{Arm, Match, dead_enum_arms};

struct OptionMatch<'a, 'g> {
    scrutinee: NodeId,
    carrier: &'a Type<'g>,
    binder: &'a PatternBinder<'g>,
    binder_site: NodeId,
    yes: NodeId,
    no: NodeId,
}

impl<'a, 'g> Build<'a, 'g, '_> {
    fn admitted_option_match(&self, facts: &'a ExpressionFacts<'g>) -> Option<OptionMatch<'a, 'g>> {
        let Some(DataExpression::Match(matched)) = &facts.data else {
            return None;
        };
        let [first, second] = matched.arms.as_slice() else {
            return None;
        };
        let carrier = &self.value(matched.scrutinee).ok()?.ty;
        let (
            role,
            OptionPayload::Reference {
                ty,
                exclusive: false,
            },
        ) = self.types.admitted_option(carrier)?
        else {
            return None;
        };
        if facts.ty != *ty {
            return None;
        }
        let tag = |arm: &Arm<'g>| match arm.pattern.pattern.as_ref() {
            Pattern::Constructor(Constructor::Variant(tag), _, _) => Some(*tag),
            _ => None,
        };
        let (some, none) = if tag(first)? == &role.some.id && tag(second)? == &role.none.id {
            (first, second)
        } else if tag(second)? == &role.some.id && tag(first)? == &role.none.id {
            (second, first)
        } else {
            return None;
        };
        let [binder] = some.pattern.binders.as_slice() else {
            return None;
        };
        let nodes = &self.module.syntax.nodes;
        let &[pattern, ..] = nodes[some.site.node].children.as_slice() else {
            return None;
        };
        let (NodeKind::PayloadPattern, &[_, binder_site]) =
            (nodes[pattern].kind, nodes[pattern].children.as_slice())
        else {
            return None;
        };
        if nodes[binder_site].kind != NodeKind::NamePattern {
            return None;
        }
        let named = self.written_root(some.body);
        let borrowed = self.written_root(none.body);
        let literal = nodes[borrowed]
            .children
            .first()
            .map(|&child| self.written_root(child));
        (some.guard.is_none()
            && none.guard.is_none()
            && some.body_reachable
            && none.body_reachable
            && none.pattern.binders.is_empty()
            && some.pattern.access == Access::Owned
            && binder.ty == *ty
            && !binder.mutable
            && nodes[named].kind == NodeKind::ValueReference
            && self.value(named).is_ok_and(|value| {
                value.path.as_ref().is_some_and(|path| {
                    path.projections.is_empty() && std::ptr::eq(path.root, binder.declaration)
                })
            })
            && nodes[borrowed].kind == NodeKind::Prefix("&")
            && literal.is_some_and(|literal| nodes[literal].kind == NodeKind::Literal))
        .then_some(OptionMatch {
            scrutinee: matched.scrutinee,
            carrier,
            binder,
            binder_site,
            yes: some.body,
            no: none.body,
        })
    }

    pub(super) fn match_expression(
        &mut self,
        node: NodeId,
        facts: &'a ExpressionFacts<'g>,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let pending = || Stop::Pending(node);
        if let Some(DataExpression::Match(matched)) = &facts.data
            && let Some(info) = self.admitted_scalar_match(matched)
        {
            return self.scalar_match(node, matched, &info, into, next, depth + 1);
        }
        if let Some(DataExpression::Match(matched)) = &facts.data
            && let Some(live) = self.admitted_enum_match(matched)?
        {
            return self.enum_match(node, matched, &live, into, next, depth + 1);
        }
        let matched = self.admitted_option_match(facts).ok_or_else(pending)?;
        let into = into.ok_or_else(pending)?;
        let role = *self.types.typed.option_role().ok_or_else(pending)?;
        let scratch = self.slot(matched.scrutinee, matched.carrier)?;
        let given = self.local(
            matched.binder.declaration,
            matched.binder_site,
            &matched.binder.ty,
        )?;
        let end_given = self.emit(node, Action::End(given), Edges::Next(next))?;
        let yes_body = self.expression(matched.yes, Some(into), end_given, depth + 1)?;
        let yes = self.emit(
            node,
            Action::TakeOptionPayload {
                operand: scratch,
                into: given,
            },
            Edges::Next(yes_body),
        )?;
        let no_body = self.expression(matched.no, Some(into), next, depth + 1)?;
        let no = self.emit(node, Action::End(scratch), Edges::Next(no_body))?;
        let split = self.emit(
            node,
            Action::TestVariant {
                operand: scratch,
                success: &role.some.id,
            },
            Edges::Branch { yes, no },
        )?;
        self.expression(matched.scrutinee, Some(scratch), split, depth + 1)
    }
}

#[derive(Clone, Copy)]
struct ScalarMatchInfo {
    scrutinee: NodeId,
    boolean: bool,
}

impl<'a, 'g> Build<'a, 'g, '_> {
    fn admitted_enum_match<'x>(
        &mut self,
        matched: &'x Match<'g>,
    ) -> ResultOf<Option<Vec<&'x Arm<'g>>>> {
        let carrier = self.value(matched.scrutinee)?.ty.clone();
        let scratch_ty = match carrier.as_ref() {
            TypeTerm::Reference {
                mutable: false,
                referent,
            } => referent.clone(),
            _ => carrier.clone(),
        };
        if !crate::analysis::typed::admitted_enum(self.types.typed, &scratch_ty, 0, self.budget)? {
            return Ok(None);
        }
        let (declaration, required) = match scratch_ty.as_ref() {
            TypeTerm::Nominal {
                declaration,
                arguments,
            } if arguments.is_empty() && declaration.kind == DeclarationKind::Enum => {
                (*declaration, None)
            }
            TypeTerm::Variant {
                parent,
                declaration,
            } => {
                let TypeTerm::Nominal {
                    declaration: parent_id,
                    arguments,
                } = parent.as_ref()
                else {
                    return Ok(None);
                };
                if !arguments.is_empty() || parent_id.kind != DeclarationKind::Enum {
                    return Ok(None);
                }
                (*parent_id, Some(*declaration))
            }
            _ => return Ok(None),
        };
        let Some(facts) = self
            .types
            .typed
            .inventory()
            .type_facts()
            .declarations
            .get(declaration)
        else {
            return Ok(None);
        };
        let DeclarationShape::Enum { variants } = &facts.shape else {
            return Ok(None);
        };
        if variants.is_empty() || matched.arms.is_empty() {
            return Ok(None);
        }
        self.budget.reserve(variants.len())?;
        let verdicts = dead_enum_arms(matched, variants);
        let mut live: Vec<&Arm<'g>> = Vec::new();
        let mut wild = false;
        let mut covered = vec![false; variants.len()];
        for (arm, &dead) in matched.arms.iter().zip(&verdicts) {
            self.budget.step(1 + variants.len())?;
            if dead {
                continue;
            }
            let binders_ok = match arm.pattern.pattern.as_ref() {
                Pattern::Any => arm.pattern.binders.len() == 1,
                _ => arm.pattern.binders.is_empty(),
            };
            if !binders_ok {
                return Ok(None);
            }
            let unguarded = arm.guard.is_none();
            match arm.pattern.pattern.as_ref() {
                Pattern::Wildcard => {
                    if unguarded {
                        wild = true;
                    }
                }
                Pattern::Any if arm.pattern.binders.len() == 1 => {
                    let binder = &arm.pattern.binders[0];
                    if !binder.projections.is_empty() || binder.mutable || &binder.ty != &carrier {
                        return Ok(None);
                    }
                    if unguarded {
                        wild = true;
                    }
                }
                Pattern::Constructor(Constructor::Variant(id), sub, _) if sub.is_empty() => {
                    let Some(at) = variants
                        .iter()
                        .position(|variant| std::ptr::eq(&variant.declaration.id, *id))
                    else {
                        return Ok(None);
                    };
                    if unguarded {
                        covered[at] = true;
                    }
                }
                _ => {
                    return Ok(None);
                }
            }
            live.push(arm);
        }
        let complete = wild
            || match required {
                Some(variant) => variants
                    .iter()
                    .position(|entry| std::ptr::eq(&entry.declaration.id, variant))
                    .is_some_and(|at| covered[at]),
                None => covered.iter().all(|&slot| slot),
            };
        if !complete {
            return Ok(None);
        }
        Ok(Some(live))
    }

    fn enum_match(
        &mut self,
        node: NodeId,
        matched: &Match<'g>,
        live: &[&Arm<'g>],
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let carrier = &self.value(matched.scrutinee)?.ty;
        let scratch = self.slot(matched.scrutinee, carrier)?;
        let mut fail_end: Option<Pc> = None;
        for arm in live.iter().rev() {
            self.budget.step(1)?;
            let binder = match arm.pattern.pattern.as_ref() {
                Pattern::Any => {
                    let [binder] = arm.pattern.binders.as_slice() else {
                        return Err(Stop::Pending(node));
                    };
                    Some((binder.declaration, binder.ty.clone()))
                }
                _ => None,
            };
            let binder_slot = match &binder {
                Some((id, ty)) => Some(self.local(id, arm.site.node, ty)?),
                None => None,
            };
            let mut after_body = next;
            if let Some(slot) = binder_slot {
                after_body = self.emit(node, Action::End(slot), Edges::Next(next))?;
            }
            let mut arm_exits = self.statement_exits;
            if let Some(slot) = binder_slot {
                arm_exits = self.end_binder_on_exits(node, slot, arm_exits)?;
            }
            let body = self.arm_body(arm, into, after_body, arm_exits, depth + 1)?;
            let end = self.emit(node, Action::End(scratch), Edges::Next(body))?;
            let entry = match (arm.guard, binder_slot) {
                (Some(guard), _) => {
                    let fail = match fail_end {
                        Some(previous) => previous,
                        None => return Err(Stop::Pending(node)),
                    };
                    let fail = match binder_slot {
                        Some(slot) => self.emit(node, Action::End(slot), Edges::Next(fail))?,
                        None => fail,
                    };
                    let guard = self.condition(guard, end, fail, depth + 1)?;
                    match binder_slot {
                        Some(slot) => self.emit(
                            node,
                            Action::Read {
                                from: scratch,
                                into: Some(slot),
                            },
                            Edges::Next(guard),
                        )?,
                        None => guard,
                    }
                }
                (None, Some(slot)) => self.emit(
                    node,
                    Action::Read {
                        from: scratch,
                        into: Some(slot),
                    },
                    Edges::Next(end),
                )?,
                (None, None) => end,
            };
            let gate = match arm.pattern.pattern.as_ref() {
                Pattern::Constructor(Constructor::Variant(id), _, _) => Some(*id),
                _ => None,
            };
            fail_end = Some(match (fail_end, gate) {
                (None, _) => entry,
                (Some(previous), Some(success)) => self.emit(
                    node,
                    Action::TestVariant {
                        operand: scratch,
                        success,
                    },
                    Edges::Branch {
                        yes: entry,
                        no: previous,
                    },
                )?,
                (Some(_), None) => entry,
            });
        }
        let fail_end = fail_end.ok_or(Stop::Pending(node))?;
        self.expression(matched.scrutinee, Some(scratch), fail_end, depth + 1)
    }
}

impl<'a, 'g> Build<'a, 'g, '_> {
    fn admitted_scalar_match(&self, matched: &Match<'g>) -> Option<ScalarMatchInfo> {
        if matched.arms.is_empty() {
            return None;
        }
        let scrutinee = matched.scrutinee;
        let ty = &self.value(scrutinee).ok()?.ty;
        let boolean = matches!(ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "bool");
        if !boolean && scalar::scalar(ty) != Some(Primitive::I32) {
            return None;
        }
        for arm in &matched.arms {
            if !arm.pattern.binders.is_empty() {
                return None;
            }
            match arm.pattern.pattern.as_ref() {
                Pattern::Wildcard => {}
                Pattern::Constructor(Constructor::Integer { .. }, sub, Some(_))
                    if !boolean && sub.is_empty() => {}
                Pattern::Constructor(Constructor::Boolean(_), sub, Some(_))
                    if boolean && sub.is_empty() => {}
                _ => return None,
            }
            if let Some(guard) = arm.guard
                && !matches!(
                    self.value(guard).ok()?.ty.as_ref(),
                    TypeTerm::Primitive(p) if p.name() == "bool"
                )
            {
                return None;
            }
        }
        Some(ScalarMatchInfo { scrutinee, boolean })
    }

    fn scalar_match(
        &mut self,
        node: NodeId,
        matched: &Match<'g>,
        info: &ScalarMatchInfo,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let pending = || Stop::Pending(node);
        let is_wildcard = |arm: &Arm<'g>| matches!(arm.pattern.pattern.as_ref(), Pattern::Wildcard);
        let coverage = |literal: bool| {
            matched.arms.iter().position(|arm| {
                arm.guard.is_none()
                    && matches!(
                        arm.pattern.pattern.as_ref(),
                        Pattern::Constructor(Constructor::Boolean(found), _, Some(_))
                            if *found == literal
                    )
            })
        };
        let mut live = usize::MAX;
        let fall_through = match matched
            .arms
            .iter()
            .position(|arm| is_wildcard(arm) && arm.guard.is_none())
        {
            Some(at) => {
                if info.boolean
                    && let (Some(yes), Some(no)) = (coverage(true), coverage(false))
                {
                    live = yes.max(no);
                }
                at
            }
            None if !info.boolean => return Err(pending()),
            None => {
                if !matched.arms.iter().any(is_wildcard) {
                    return self.bool_complete_match(node, matched, info, into, next, depth);
                }
                live = coverage(true)
                    .ok_or_else(pending)?
                    .max(coverage(false).ok_or_else(pending)?);
                matched.arms.len() - 1
            }
        };
        let scrutinee_ty = &self.value(info.scrutinee)?.ty.clone();
        let boolean_ty = if info.boolean {
            None
        } else {
            let intrinsics = &self.types.typed.inventory().graph().prelude().intrinsics;
            self.budget.step(intrinsics.len())?;
            let intrinsic = intrinsics
                .iter()
                .find(|candidate| candidate.name() == "bool")
                .ok_or_else(pending)?;
            Some(Arc::new(TypeTerm::Primitive(intrinsic)))
        };
        let scratch = self.slot(info.scrutinee, scrutinee_ty)?;
        let sink = if fall_through > live {
            self.emit(node, Action::None, Edges::End)?
        } else {
            next
        };
        let mut fail_end = self.arm_body(
            &matched.arms[fall_through],
            into,
            if fall_through > live { sink } else { next },
            if fall_through > live {
                Exits {
                    returning: None,
                    looping: None,
                }
            } else {
                self.statement_exits
            },
            depth + 1,
        )?;
        fail_end = self.emit(node, Action::End(scratch), Edges::Next(fail_end))?;
        if let Some(guard) = matched.arms[fall_through].guard {
            fail_end = self.condition(guard, fail_end, fail_end, depth + 1)?;
        }
        for (at, arm) in matched.arms[..fall_through].iter().enumerate().rev() {
            let body = self.arm_body(
                arm,
                into,
                if at > live { sink } else { next },
                if at > live {
                    Exits {
                        returning: None,
                        looping: None,
                    }
                } else {
                    self.statement_exits
                },
                depth + 1,
            )?;
            let entry = match arm.guard {
                Some(guard) => {
                    let end_scratch = self.emit(node, Action::End(scratch), Edges::Next(body))?;
                    self.condition(guard, end_scratch, fail_end, depth + 1)?
                }
                None => self.emit(node, Action::End(scratch), Edges::Next(body))?,
            };
            fail_end = match arm.pattern.pattern.as_ref() {
                Pattern::Constructor(Constructor::Boolean(true), _, Some(_)) => self.emit(
                    info.scrutinee,
                    Action::None,
                    Edges::BranchOn {
                        test: scratch,
                        yes: entry,
                        no: fail_end,
                    },
                )?,
                Pattern::Constructor(Constructor::Boolean(false), _, Some(_)) => self.emit(
                    info.scrutinee,
                    Action::None,
                    Edges::BranchOn {
                        test: scratch,
                        yes: fail_end,
                        no: entry,
                    },
                )?,
                Pattern::Constructor(Constructor::Integer { .. }, _, Some(site)) => {
                    let literal = self.slot(*site, scrutinee_ty)?;
                    let operand = self.slot(arm.site.node, scrutinee_ty)?;
                    let boolean = boolean_ty.clone().ok_or_else(pending)?;
                    let test = self.slot(node, &boolean)?;
                    let end_test_yes = self.emit(*site, Action::End(test), Edges::Next(entry))?;
                    let end_test_no = self.emit(*site, Action::End(test), Edges::Next(fail_end))?;
                    let branch = self.emit(
                        *site,
                        Action::None,
                        Edges::BranchOn {
                            test,
                            yes: end_test_yes,
                            no: end_test_no,
                        },
                    )?;
                    let end_literal =
                        self.emit(*site, Action::End(literal), Edges::Next(branch))?;
                    let end_operand =
                        self.emit(*site, Action::End(operand), Edges::Next(end_literal))?;
                    let compare = self.emit(
                        *site,
                        Action::EqualI32 {
                            left: operand,
                            right: literal,
                            into: test,
                        },
                        Edges::Next(end_operand),
                    )?;
                    let copy = self.emit(
                        *site,
                        Action::Read {
                            from: scratch,
                            into: Some(operand),
                        },
                        Edges::Next(compare),
                    )?;
                    self.emit(*site, Action::Init(literal), Edges::Next(copy))?
                }
                Pattern::Wildcard => entry,
                _ => return Err(pending()),
            };
        }
        self.expression(info.scrutinee, Some(scratch), fail_end, depth + 1)
    }

    fn bool_complete_match(
        &mut self,
        node: NodeId,
        matched: &Match<'g>,
        info: &ScalarMatchInfo,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let pending = || Stop::Pending(node);
        let mut yes: Option<&Arm<'g>> = None;
        let mut no: Option<&Arm<'g>> = None;
        for arm in &matched.arms {
            if arm.guard.is_some() {
                return Err(pending());
            }
            match arm.pattern.pattern.as_ref() {
                Pattern::Constructor(Constructor::Boolean(possible), _, Some(_)) => {
                    if *possible {
                        if yes.is_none() {
                            yes = Some(arm);
                        }
                    } else if no.is_none() {
                        no = Some(arm);
                    }
                }
                _ => return Err(pending()),
            }
        }
        let (yes, no) = (yes.ok_or_else(pending)?, no.ok_or_else(pending)?);
        let yes_body = self.arm_body(yes, into, next, self.statement_exits, depth + 1)?;
        let no_body = self.arm_body(no, into, next, self.statement_exits, depth + 1)?;
        let scrutinee_ty = &self.value(info.scrutinee)?.ty.clone();
        let scratch = self.slot(info.scrutinee, scrutinee_ty)?;
        let end_yes = self.emit(node, Action::End(scratch), Edges::Next(yes_body))?;
        let end_no = self.emit(node, Action::End(scratch), Edges::Next(no_body))?;
        let split = self.emit(
            info.scrutinee,
            Action::None,
            Edges::BranchOn {
                test: scratch,
                yes: end_yes,
                no: end_no,
            },
        )?;
        self.expression(info.scrutinee, Some(scratch), split, depth + 1)
    }

    fn arm_body(
        &mut self,
        arm: &Arm<'g>,
        into: Option<Slot>,
        next: Pc,
        exits: Exits,
        depth: usize,
    ) -> ResultOf<Pc> {
        if self.module.syntax.nodes[arm.body].kind == NodeKind::Block {
            self.statement(arm.body, next, exits, depth)
        } else {
            let parent = std::mem::replace(&mut self.statement_exits, exits);
            let out = self.expression(arm.body, into, next, depth);
            self.statement_exits = parent;
            out
        }
    }

    fn end_binder_on_exits(&mut self, node: NodeId, slot: Slot, exits: Exits) -> ResultOf<Exits> {
        let mut out = exits;
        if let Some(target) = out.returning {
            out.returning = Some(self.emit(node, Action::End(slot), Edges::Next(target))?);
        }
        if let Some(looping) = out.looping {
            out.looping = Some(Loop {
                breaks: self.emit(node, Action::End(slot), Edges::Next(looping.breaks))?,
                continues: self.emit(node, Action::End(slot), Edges::Next(looping.continues))?,
            });
        }
        Ok(out)
    }
}
