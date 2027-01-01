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
            return self.scalar_match(node, matched, &info, into, next, depth);
        }
        if let Some(DataExpression::Match(matched)) = &facts.data
            && let Some(live) = self.admitted_enum_match(matched)?
        {
            return self.enum_match(node, matched, &live, into, next, depth);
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

enum InnerTestKind<'g> {
    Boolean(bool, NodeId),
    Integer(NodeId),
    Variant(&'g DeclarationId, NodeId),
}

struct ArmReads<'a, 'g> {
    tests: &'a [InnerTest<'g>],
    fail_end: Option<Pc>,
    boolean_ty: Option<&'a Type<'g>>,
    reads: &'a [(&'a ArmBinder<'g>, Slot)],
}

struct InnerTest<'g> {
    path: Vec<Projection<'g>>,
    ty: Type<'g>,
    slot_node: NodeId,
    kind: InnerTestKind<'g>,
}

struct ArmBinder<'g> {
    declaration: &'g DeclarationId,
    ty: Type<'g>,
    site: NodeId,
    path: Vec<Projection<'g>>,
}

struct WalkedPattern<'g> {
    tests: Vec<InnerTest<'g>>,
    binders: Vec<ArmBinder<'g>>,
    member_sites: Vec<(usize, NodeId)>,
}

struct WalkedArm<'x, 'g> {
    arm: &'x Arm<'g>,
    tests: Vec<InnerTest<'g>>,
    binders: Vec<ArmBinder<'g>>,
    member_sites: Vec<(usize, NodeId)>,
}

struct WalkState<'a, 'g> {
    binders: &'a [PatternBinder<'g>],
    used: Vec<bool>,
    tests: Vec<InnerTest<'g>>,
    members: Vec<ArmBinder<'g>>,
    member_sites: Vec<(usize, NodeId)>,
    slot_node: NodeId,
}

struct WalkPosition<'a, 'g> {
    child: &'a Pattern<'g>,
    site: NodeId,
    ty: &'a Type<'g>,
    path: Vec<Projection<'g>>,
    slot_node: NodeId,
}

impl<'a, 'g> Build<'a, 'g, '_> {
    fn admitted_enum_match<'x>(
        &mut self,
        matched: &'x Match<'g>,
    ) -> ResultOf<Option<Vec<WalkedArm<'x, 'g>>>> {
        let carrier = self.value(matched.scrutinee)?.ty.clone();
        let scratch_ty = match carrier.as_ref() {
            TypeTerm::Reference {
                mutable: false,
                referent,
            } => referent.clone(),
            _ => carrier.clone(),
        };
        if !crate::analysis::typed::owned_enum(self.types.typed, &scratch_ty, 0, self.budget)? {
            return Ok(None);
        }
        let Some(variants) = crate::analysis::typed::enum_variant_facts(
            self.types.typed.inventory(),
            &scratch_ty,
            self.budget,
        )?
        else {
            return Ok(None);
        };
        if variants.is_empty() || matched.arms.is_empty() {
            return Ok(None);
        }
        self.budget.reserve(variants.len())?;
        self.budget.step(matched.arms.len() * variants.len())?;
        let verdicts = dead_enum_arms(matched, &variants);
        let mut live: Vec<WalkedArm<'x, 'g>> = Vec::new();
        for (arm, &dead) in matched.arms.iter().zip(&verdicts) {
            self.budget.step(1 + variants.len())?;
            if dead {
                continue;
            }
            let Some(WalkedPattern {
                tests,
                binders,
                member_sites,
            }) = self.walk_arm_pattern(arm, &carrier, &variants)?
            else {
                return Ok(None);
            };
            live.push(WalkedArm {
                arm,
                tests,
                binders,
                member_sites,
            });
        }
        let Some(last) = live.last() else {
            return Ok(None);
        };
        if last.arm.guard.is_some() {
            return Ok(None);
        }
        Ok(Some(live))
    }

    fn walk_arm_pattern<'x>(
        &mut self,
        arm: &'x Arm<'g>,
        carrier: &Type<'g>,
        variants: &[crate::analysis::VariantFacts<'g>],
    ) -> ResultOf<Option<WalkedPattern<'g>>> {
        let nodes = &self.module.syntax.nodes;
        self.budget.step(1)?;
        match arm.pattern.pattern.as_ref() {
            Pattern::Wildcard if arm.pattern.binders.is_empty() => Ok(Some(WalkedPattern {
                tests: Vec::new(),
                binders: Vec::new(),
                member_sites: Vec::new(),
            })),
            Pattern::Any if arm.pattern.binders.len() == 1 => {
                let binder = &arm.pattern.binders[0];
                if !binder.projections.is_empty() || binder.mutable || binder.ty != *carrier {
                    return Ok(None);
                }
                self.budget.reserve(1)?;
                Ok(Some(WalkedPattern {
                    tests: Vec::new(),
                    binders: vec![ArmBinder {
                        declaration: binder.declaration,
                        ty: binder.ty.clone(),
                        site: arm.site.node,
                        path: Vec::new(),
                    }],
                    member_sites: Vec::new(),
                }))
            }
            Pattern::Constructor(Constructor::Variant(id), sub, _) => {
                let Some(found) = variants
                    .iter()
                    .find(|variant| std::ptr::eq(&variant.declaration.id, *id))
                else {
                    return Ok(None);
                };
                if sub.is_empty() {
                    if !arm.pattern.binders.is_empty() {
                        return Ok(None);
                    }
                    return Ok(Some(WalkedPattern {
                        tests: Vec::new(),
                        binders: Vec::new(),
                        member_sites: Vec::new(),
                    }));
                }
                let (types, members): (Vec<Type<'g>>, Vec<&'g Declaration>) = match &found.payload {
                    Payload::Tuple(types) => (types.clone(), Vec::new()),
                    Payload::Record(members) => (
                        members.iter().map(|member| member.ty.clone()).collect(),
                        members.iter().map(|member| member.declaration).collect(),
                    ),
                    Payload::Unit => return Ok(None),
                };
                let Some(&pattern_node) = nodes[arm.site.node].children.first() else {
                    return Ok(None);
                };
                self.budget.step(sub.len() + arm.pattern.binders.len())?;
                if sub.len() != types.len() {
                    return Ok(None);
                }
                let mut state = WalkState {
                    binders: &arm.pattern.binders,
                    used: vec![false; arm.pattern.binders.len()],
                    tests: Vec::new(),
                    members: Vec::new(),
                    member_sites: Vec::new(),
                    slot_node: pattern_node,
                };
                let walked = self.walk_sub_patterns(
                    pattern_node,
                    sub,
                    &types,
                    &members,
                    Some(*id),
                    &[],
                    &mut state,
                )?;
                if !walked || state.used.iter().any(|paired| !paired) {
                    return Ok(None);
                }
                Ok(Some(WalkedPattern {
                    tests: state.tests,
                    binders: state.members,
                    member_sites: state.member_sites,
                }))
            }
            _ => Ok(None),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_sub_patterns(
        &mut self,
        pattern_node: NodeId,
        sub: &[std::sync::Arc<Pattern<'g>>],
        types: &[Type<'g>],
        members: &[&'g Declaration],
        variant: Option<&'g DeclarationId>,
        prefix: &[Projection<'g>],
        state: &mut WalkState<'_, 'g>,
    ) -> ResultOf<bool> {
        let nodes = &self.module.syntax.nodes;
        self.budget.step(1 + sub.len())?;
        if prefix.len() > 64 {
            return Ok(false);
        }
        match nodes[pattern_node].kind {
            NodeKind::PayloadPattern => {
                let Some(variant) = variant else {
                    return Ok(false);
                };
                let mut ok = true;
                for (index, child) in sub.iter().enumerate() {
                    let Some(&site) = nodes[pattern_node].children.get(index + 1) else {
                        ok = false;
                        break;
                    };
                    let site = self.ungroup(site)?;
                    let mut path = prefix.to_vec();
                    path.push(Projection::VariantPayload { variant, index });
                    if path.len() == 1 && !state.member_sites.iter().any(|(seen, _)| *seen == index)
                    {
                        state.member_sites.push((index, site));
                    }
                    let position = WalkPosition {
                        child: child.as_ref(),
                        site,
                        ty: &types[index],
                        path,
                        slot_node: state.slot_node,
                    };
                    if !self.walk_member_pattern(&position, state)? {
                        ok = false;
                        break;
                    }
                }
                Ok(ok)
            }
            NodeKind::RecordPattern => {
                let first = usize::from(
                    nodes[pattern_node]
                        .children
                        .first()
                        .is_some_and(|&child| nodes[child].kind == NodeKind::PatternPath),
                );
                let mut seen = vec![false; types.len()];
                let mut ok = true;
                for &field in nodes[pattern_node].children[first..].iter() {
                    self.budget.step(1)?;
                    let NodeKind::PatternField { shorthand } = nodes[field].kind else {
                        ok = false;
                        break;
                    };
                    let Some(&site) = nodes[field].children.get(usize::from(!shorthand)) else {
                        ok = false;
                        break;
                    };
                    let site = self.ungroup(site)?;
                    let Some(&spelling) = nodes[field].children.first() else {
                        ok = false;
                        break;
                    };
                    let spelling = nodes[spelling].span.bytes();
                    let Some(index) = members.iter().position(|member| {
                        member
                            .name
                            .as_ref()
                            .is_some_and(|name| name.as_bytes() == spelling)
                    }) else {
                        ok = false;
                        break;
                    };
                    if seen[index] {
                        ok = false;
                        break;
                    }
                    seen[index] = true;
                    let Some(child) = sub.get(index) else {
                        ok = false;
                        break;
                    };
                    let mut path = prefix.to_vec();
                    match variant {
                        Some(variant) => path.push(Projection::VariantPayload { variant, index }),
                        None => path.push(Projection::Field(members[index])),
                    }
                    if path.len() == 1 && !state.member_sites.iter().any(|(seen, _)| *seen == index)
                    {
                        state.member_sites.push((index, site));
                    }
                    let position = WalkPosition {
                        child: child.as_ref(),
                        site,
                        ty: &types[index],
                        path,
                        slot_node: state.slot_node,
                    };
                    if !self.walk_member_pattern(&position, state)? {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    for (index, child) in sub.iter().enumerate() {
                        let omitted = match variant {
                            Some(_) => matches!(child.as_ref(), Pattern::Wildcard),
                            None => {
                                matches!(child.as_ref(), Pattern::Any | Pattern::Wildcard)
                            }
                        };
                        if !seen[index] && !omitted {
                            ok = false;
                            break;
                        }
                    }
                }
                Ok(ok)
            }
            _ => Ok(false),
        }
    }

    fn binding_declaration(&mut self, site: NodeId) -> ResultOf<Option<&'g DeclarationId>> {
        let nodes = &self.module.syntax.nodes;
        let mut node = site;
        for _ in 0..4 {
            self.budget.step(1)?;
            if let Some(NodeFactKind::Binding(binding)) = self.fact(&node).map(|fact| &fact.kind) {
                return Ok(Some(binding.declaration));
            }
            let unwrappable = matches!(
                nodes[node].kind,
                NodeKind::NamePattern | NodeKind::Group | NodeKind::GroupPattern
            );
            if !unwrappable && nodes[node].children.len() != 1 {
                return Ok(None);
            }
            let Some(&child) = nodes[node].children.first() else {
                return Ok(None);
            };
            node = child;
        }
        Ok(None)
    }

    fn walk_member_pattern(
        &mut self,
        position: &WalkPosition<'_, 'g>,
        state: &mut WalkState<'_, 'g>,
    ) -> ResultOf<bool> {
        self.budget.step(1)?;
        if position.path.len() > 64 {
            return Ok(false);
        }
        let nodes = &self.module.syntax.nodes;
        match position.child {
            Pattern::Any => {
                let Some(declaration) = self.binding_declaration(position.site)? else {
                    return Ok(false);
                };
                let binders = state.binders;
                let Some(paired_at) = binders
                    .iter()
                    .position(|binder| std::ptr::eq(binder.declaration, declaration))
                else {
                    return Ok(false);
                };
                let binder = &binders[paired_at];
                if state.used[paired_at] || binder.mutable || binder.ty != *position.ty {
                    return Ok(false);
                }
                state.used[paired_at] = true;
                self.budget.reserve(1)?;
                self.budget.step(1)?;
                state.members.push(ArmBinder {
                    declaration: binder.declaration,
                    ty: binder.ty.clone(),
                    site: position.site,
                    path: position.path.clone(),
                });
                Ok(true)
            }
            Pattern::Wildcard => Ok(nodes[position.site].kind == NodeKind::Wildcard),
            Pattern::Constructor(Constructor::Boolean(found), sub, Some(literal))
                if sub.is_empty()
                    && matches!(position.ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "bool") =>
            {
                self.budget.reserve(1)?;
                self.budget.step(1)?;
                state.tests.push(InnerTest {
                    path: position.path.clone(),
                    ty: position.ty.clone(),
                    slot_node: position.slot_node,
                    kind: InnerTestKind::Boolean(*found, *literal),
                });
                Ok(true)
            }
            Pattern::Constructor(Constructor::Integer { .. }, sub, Some(literal))
                if sub.is_empty() && scalar::scalar(position.ty) == Some(Primitive::I32) =>
            {
                self.budget.reserve(1)?;
                self.budget.step(1)?;
                state.tests.push(InnerTest {
                    path: position.path.clone(),
                    ty: position.ty.clone(),
                    slot_node: position.slot_node,
                    kind: InnerTestKind::Integer(*literal),
                });
                Ok(true)
            }
            Pattern::Constructor(Constructor::Variant(nested), sub, _) => {
                self.walk_nested_variant(position, state, nested, sub)
            }
            Pattern::Constructor(Constructor::Record(record), sub, _) => {
                self.walk_nested_record(position, state, record, sub)
            }
            _ => Ok(false),
        }
    }

    fn walk_nested_variant(
        &mut self,
        position: &WalkPosition<'_, 'g>,
        state: &mut WalkState<'_, 'g>,
        nested: &'g DeclarationId,
        sub: &[std::sync::Arc<Pattern<'g>>],
    ) -> ResultOf<bool> {
        self.budget.step(1)?;
        let Some(variants) = crate::analysis::typed::enum_variant_facts(
            self.types.typed.inventory(),
            position.ty,
            self.budget,
        )?
        else {
            return Ok(false);
        };
        let Some(found) = variants
            .iter()
            .find(|variant| std::ptr::eq(&variant.declaration.id, nested))
        else {
            return Ok(false);
        };
        let (types, members): (Vec<Type<'g>>, Vec<&'g Declaration>) = match &found.payload {
            Payload::Tuple(types) => (types.clone(), Vec::new()),
            Payload::Record(members) => (
                members.iter().map(|member| member.ty.clone()).collect(),
                members.iter().map(|member| member.declaration).collect(),
            ),
            Payload::Unit => (Vec::new(), Vec::new()),
        };
        self.budget.step(sub.len() + 1)?;
        if sub.len() != types.len() {
            return Ok(false);
        }
        self.budget.reserve(1)?;
        self.budget.step(1)?;
        state.tests.push(InnerTest {
            path: position.path.clone(),
            ty: position.ty.clone(),
            slot_node: position.slot_node,
            kind: InnerTestKind::Variant(nested, position.site),
        });
        if sub.is_empty() {
            return Ok(true);
        }
        self.walk_sub_patterns(
            position.site,
            sub,
            &types,
            &members,
            Some(nested),
            &position.path,
            state,
        )
    }

    fn walk_nested_record(
        &mut self,
        position: &WalkPosition<'_, 'g>,
        state: &mut WalkState<'_, 'g>,
        record: &'g DeclarationId,
        sub: &[std::sync::Arc<Pattern<'g>>],
    ) -> ResultOf<bool> {
        self.budget.step(1)?;
        let TypeTerm::Nominal {
            declaration,
            arguments,
        } = position.ty.as_ref()
        else {
            return Ok(false);
        };
        if !arguments.is_empty() || !std::ptr::eq(*declaration, record) {
            return Ok(false);
        }
        let Some(facts) = self
            .types
            .typed
            .inventory()
            .type_facts()
            .declarations
            .get(declaration)
        else {
            return Ok(false);
        };
        let DeclarationShape::Record { fields } = &facts.shape else {
            return Ok(false);
        };
        let types: Vec<Type<'g>> = fields.iter().map(|field| field.ty.clone()).collect();
        let members: Vec<&'g Declaration> = fields.iter().map(|field| field.declaration).collect();
        self.budget.step(sub.len() + 1)?;
        if sub.len() != types.len() {
            return Ok(false);
        }
        self.walk_sub_patterns(
            position.site,
            sub,
            &types,
            &members,
            None,
            &position.path,
            state,
        )
    }

    fn enum_match(
        &mut self,
        node: NodeId,
        matched: &Match<'g>,
        live: &[WalkedArm<'_, 'g>],
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let carrier = &self.value(matched.scrutinee)?.ty;
        let scratch = self.slot(matched.scrutinee, carrier)?;
        let scratch_ty = match carrier.as_ref() {
            TypeTerm::Reference {
                mutable: false,
                referent,
            } => referent.clone(),
            _ => carrier.clone(),
        };
        let declaration = match scratch_ty.as_ref() {
            TypeTerm::Nominal { declaration, .. } if declaration.kind == DeclarationKind::Enum => {
                *declaration
            }
            TypeTerm::Variant { parent, .. } => {
                let TypeTerm::Nominal {
                    declaration: parent_id,
                    ..
                } = parent.as_ref()
                else {
                    return Err(Stop::Pending(node));
                };
                if parent_id.kind != DeclarationKind::Enum {
                    return Err(Stop::Pending(node));
                }
                *parent_id
            }
            _ => return Err(Stop::Pending(node)),
        };
        let Some(facts) = self
            .types
            .typed
            .inventory()
            .type_facts()
            .declarations
            .get(declaration)
        else {
            return Err(Stop::Pending(node));
        };
        let DeclarationShape::Enum { .. } = &facts.shape else {
            return Err(Stop::Pending(node));
        };
        let boolean_ty = if live.iter().any(|walked| {
            walked
                .tests
                .iter()
                .any(|test| matches!(test.kind, InnerTestKind::Integer(_)))
        }) {
            let intrinsics = &self.types.typed.inventory().graph().prelude().intrinsics;
            self.budget.step(intrinsics.len())?;
            let intrinsic = intrinsics
                .iter()
                .find(|candidate| candidate.name() == "bool")
                .ok_or(Stop::Pending(node))?;
            Some(Arc::new(TypeTerm::Primitive(intrinsic)))
        } else {
            None
        };
        let mut fail_end: Option<Pc> = None;
        for walked in live.iter().rev() {
            let arm = walked.arm;
            self.budget.step(1)?;
            let tests: &[InnerTest<'g>] = if fail_end.is_none() {
                &[]
            } else {
                &walked.tests
            };
            let whole_slot = match walked.binders.iter().find(|binder| binder.path.is_empty()) {
                Some(binder) => Some(self.local(binder.declaration, binder.site, &binder.ty)?),
                None => None,
            };
            let members: Vec<&ArmBinder<'g>> = walked
                .binders
                .iter()
                .filter(|binder| !binder.path.is_empty())
                .collect();
            let by_ref = matches!(carrier.as_ref(), TypeTerm::Reference { mutable: false, .. });
            let mut owned: Vec<(usize, &'g DeclarationId, Slot)> = Vec::new();
            let mut scalar_members: Vec<(&ArmBinder<'g>, Slot)> = Vec::new();
            let mut binder_slots: Vec<Slot> = Vec::new();
            binder_slots.extend(whole_slot);
            for member in &members {
                let owns = crate::analysis::typed::needs_drop(
                    self.types.typed,
                    &member.ty,
                    0,
                    self.budget,
                )?;
                if owns && by_ref {
                    return Err(Stop::Pending(node));
                }
                let owned_entry = if owns {
                    let [Projection::VariantPayload { variant, index }] = member.path.as_slice()
                    else {
                        return Err(Stop::Pending(node));
                    };
                    Some((*index, *variant))
                } else {
                    None
                };
                let slot = self.local(member.declaration, member.site, &member.ty)?;
                if self.nested_record_storage(&member.ty)? {
                    self.budget.reserve(1)?;
                    self.budget.step(1)?;
                    self.bindings
                        .nested_record_values
                        .insert(member.declaration, slot);
                }
                binder_slots.push(slot);
                match owned_entry {
                    Some((index, variant)) => owned.push((index, variant, slot)),
                    None => scalar_members.push((member, slot)),
                }
            }
            let mut after_body = next;
            for &slot in binder_slots.iter().rev() {
                after_body = self.end_binder_slot(node, slot, after_body)?;
            }
            let mut arm_exits = self.statement_exits;
            for &slot in &binder_slots {
                arm_exits = self.end_binder_on_exits(node, slot, arm_exits)?;
            }
            let mut temps: Vec<Slot> = Vec::new();
            let mut take_into: Vec<(usize, Slot)> = Vec::new();
            let take_variant = if !owned.is_empty() {
                let variant = owned[0].1;
                for &(index, _, slot) in &owned {
                    take_into.push((index, slot));
                }
                let bound: Vec<usize> = owned.iter().map(|&(index, _, _)| index).collect();
                let Some(facts) = crate::analysis::typed::enum_variant_facts(
                    self.types.typed.inventory(),
                    &scratch_ty,
                    self.budget,
                )?
                else {
                    return Err(Stop::Pending(node));
                };
                let Some(found) = facts
                    .iter()
                    .find(|entry| std::ptr::eq(&entry.declaration.id, variant))
                else {
                    return Err(Stop::Pending(node));
                };
                let member_tys: Vec<Type<'g>> = match &found.payload {
                    Payload::Tuple(types) => types.clone(),
                    Payload::Record(members) => {
                        members.iter().map(|member| member.ty.clone()).collect()
                    }
                    Payload::Unit => Vec::new(),
                };
                let mut omitted = 0usize;
                for (index, ty) in member_tys.iter().enumerate() {
                    if bound.contains(&index) {
                        continue;
                    }
                    if crate::analysis::typed::needs_drop(self.types.typed, ty, 0, self.budget)? {
                        let site = walked
                            .member_sites
                            .iter()
                            .find(|(seen, _)| *seen == index)
                            .map(|(_, site)| *site);
                        let site = match site {
                            Some(site) => site,
                            None => {
                                omitted += 1;
                                if omitted > 1 {
                                    return Err(Stop::Pending(node));
                                }
                                let Some(&pattern_node) =
                                    self.module.syntax.nodes[arm.site.node].children.first()
                                else {
                                    return Err(Stop::Pending(node));
                                };
                                pattern_node
                            }
                        };
                        let temp = self.slot(site, ty)?;
                        take_into.push((index, temp));
                        temps.push(temp);
                    }
                }
                Some(variant)
            } else {
                None
            };
            let body = self.arm_body(arm, into, after_body, arm_exits, depth + 1)?;
            let entry = match (take_variant, arm.guard) {
                (Some(variant), None) => {
                    let mut after_take = body;
                    for &temp in temps.iter().rev() {
                        after_take = self.end_binder_slot(node, temp, after_take)?;
                    }
                    let end_scratch =
                        self.emit(node, Action::End(scratch), Edges::Next(after_take))?;
                    let take = self.emit(
                        node,
                        Action::TakeVariantPayload {
                            operand: scratch,
                            variant,
                            into: take_into,
                        },
                        Edges::Next(end_scratch),
                    )?;
                    if !scalar_members.is_empty() || !tests.is_empty() {
                        self.member_reads(
                            node,
                            carrier,
                            scratch,
                            arm.site.node,
                            &ArmReads {
                                tests,
                                fail_end,
                                boolean_ty: boolean_ty.as_ref(),
                                reads: &scalar_members,
                            },
                            take,
                        )?
                    } else {
                        take
                    }
                }
                (Some(variant), Some(guard)) => {
                    let fail = match fail_end {
                        Some(previous) => previous,
                        None => return Err(Stop::Pending(node)),
                    };
                    let mut fail = fail;
                    for &slot in binder_slots.iter().rev() {
                        fail = self.end_binder_slot(node, slot, fail)?;
                    }
                    let mut after_take = body;
                    for &temp in temps.iter().rev() {
                        after_take = self.end_binder_slot(node, temp, after_take)?;
                    }
                    let end_scratch =
                        self.emit(node, Action::End(scratch), Edges::Next(after_take))?;
                    let take = self.emit(
                        node,
                        Action::TakeVariantPayload {
                            operand: scratch,
                            variant,
                            into: take_into,
                        },
                        Edges::Next(end_scratch),
                    )?;
                    let continuation = self.condition(guard, take, fail, depth + 1)?;
                    if !scalar_members.is_empty() || !tests.is_empty() {
                        self.member_reads(
                            node,
                            carrier,
                            scratch,
                            arm.site.node,
                            &ArmReads {
                                tests,
                                fail_end,
                                boolean_ty: boolean_ty.as_ref(),
                                reads: &scalar_members,
                            },
                            continuation,
                        )?
                    } else {
                        continuation
                    }
                }
                (None, _) => {
                    let end = self.emit(node, Action::End(scratch), Edges::Next(body))?;
                    match arm.guard {
                        Some(guard) => {
                            let fail = match fail_end {
                                Some(previous) => previous,
                                None => return Err(Stop::Pending(node)),
                            };
                            let mut fail = fail;
                            for &slot in binder_slots.iter().rev() {
                                fail = self.end_binder_slot(node, slot, fail)?;
                            }
                            if let Some(slot) = whole_slot {
                                let owns = walked
                                    .binders
                                    .iter()
                                    .find(|binder| binder.path.is_empty())
                                    .map(|whole| {
                                        crate::analysis::typed::needs_drop(
                                            self.types.typed,
                                            &whole.ty,
                                            0,
                                            self.budget,
                                        )
                                    })
                                    .transpose()?
                                    .unwrap_or(false);
                                if owns {
                                    let read = self.emit(
                                        node,
                                        Action::Read {
                                            from: scratch,
                                            into: Some(slot),
                                        },
                                        Edges::Next(end),
                                    )?;
                                    self.condition(guard, read, fail, depth + 1)?
                                } else {
                                    let continuation =
                                        self.condition(guard, end, fail, depth + 1)?;
                                    self.emit(
                                        node,
                                        Action::Read {
                                            from: scratch,
                                            into: Some(slot),
                                        },
                                        Edges::Next(continuation),
                                    )?
                                }
                            } else if !scalar_members.is_empty() || !tests.is_empty() {
                                let continuation = self.condition(guard, end, fail, depth + 1)?;
                                self.member_reads(
                                    node,
                                    carrier,
                                    scratch,
                                    arm.site.node,
                                    &ArmReads {
                                        tests,
                                        fail_end,
                                        boolean_ty: boolean_ty.as_ref(),
                                        reads: &scalar_members,
                                    },
                                    continuation,
                                )?
                            } else {
                                self.condition(guard, end, fail, depth + 1)?
                            }
                        }
                        None => {
                            if !scalar_members.is_empty() || !tests.is_empty() {
                                self.member_reads(
                                    node,
                                    carrier,
                                    scratch,
                                    arm.site.node,
                                    &ArmReads {
                                        tests,
                                        fail_end,
                                        boolean_ty: boolean_ty.as_ref(),
                                        reads: &scalar_members,
                                    },
                                    end,
                                )?
                            } else if let Some(slot) = whole_slot {
                                self.emit(
                                    node,
                                    Action::Read {
                                        from: scratch,
                                        into: Some(slot),
                                    },
                                    Edges::Next(end),
                                )?
                            } else {
                                end
                            }
                        }
                    }
                }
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

    fn member_reads(
        &mut self,
        node: NodeId,
        carrier: &Type<'g>,
        scratch: Slot,
        desc_node: NodeId,
        arm_reads: &ArmReads<'_, 'g>,
        continuation: Pc,
    ) -> ResultOf<Pc> {
        let by_ref = matches!(carrier.as_ref(), TypeTerm::Reference { mutable: false, .. });
        let desc = if by_ref {
            scratch
        } else {
            let reference: Type<'g> = Arc::new(TypeTerm::Reference {
                mutable: false,
                referent: carrier.clone(),
            });
            self.slot(desc_node, &reference)?
        };
        let mut head = continuation;
        if !by_ref {
            head = self.emit(node, Action::End(desc), Edges::Next(head))?;
        }
        for &(member, slot) in arm_reads.reads.iter().rev() {
            let path = self.place_steps(member.path.clone())?;
            head = self.emit(
                node,
                Action::Dereference {
                    from: desc,
                    path,
                    into: Some(slot),
                    explicit_copy: false,
                },
                Edges::Next(head),
            )?;
        }
        if !arm_reads.tests.is_empty() {
            let mut fail = match arm_reads.fail_end {
                Some(target) => target,
                None => return Err(Stop::Pending(node)),
            };
            if !by_ref {
                fail = self.emit(node, Action::End(desc), Edges::Next(fail))?;
            }
            for test in arm_reads.tests.iter().rev() {
                head = self.inner_test(node, desc, test, arm_reads.boolean_ty, head, fail)?;
            }
        }
        if !by_ref {
            head = self.emit(
                node,
                Action::Borrow {
                    from: scratch,
                    into: desc,
                    exclusive: false,
                    retained_target: false,
                },
                Edges::Next(head),
            )?;
        }
        Ok(head)
    }

    fn inner_test(
        &mut self,
        node: NodeId,
        desc: Slot,
        test: &InnerTest<'g>,
        boolean_ty: Option<&Type<'g>>,
        yes: Pc,
        no: Pc,
    ) -> ResultOf<Pc> {
        let path = self.place_steps(test.path.clone())?;
        match &test.kind {
            InnerTestKind::Boolean(polarity, site) => {
                let temp = self.slot(*site, &test.ty)?;
                let end_yes = self.emit(*site, Action::End(temp), Edges::Next(yes))?;
                let end_no = self.emit(*site, Action::End(temp), Edges::Next(no))?;
                let (yes_edge, no_edge) = if *polarity {
                    (end_yes, end_no)
                } else {
                    (end_no, end_yes)
                };
                let branch = self.emit(
                    *site,
                    Action::None,
                    Edges::BranchOn {
                        test: temp,
                        yes: yes_edge,
                        no: no_edge,
                    },
                )?;
                self.emit(
                    node,
                    Action::Dereference {
                        from: desc,
                        path,
                        into: Some(temp),
                        explicit_copy: false,
                    },
                    Edges::Next(branch),
                )
            }
            InnerTestKind::Variant(success, site) => {
                let temp = self.slot(*site, &test.ty)?;
                let end_yes = self.emit(*site, Action::End(temp), Edges::Next(yes))?;
                let end_no = self.emit(*site, Action::End(temp), Edges::Next(no))?;
                let tested = self.emit(
                    *site,
                    Action::TestVariant {
                        operand: temp,
                        success,
                    },
                    Edges::Branch {
                        yes: end_yes,
                        no: end_no,
                    },
                )?;
                self.emit(
                    *site,
                    Action::Dereference {
                        from: desc,
                        path,
                        into: Some(temp),
                        explicit_copy: false,
                    },
                    Edges::Next(tested),
                )
            }
            InnerTestKind::Integer(site) => {
                let literal = self.slot(*site, &test.ty)?;
                let operand = self.slot(test.slot_node, &test.ty)?;
                let boolean = self.slot(node, boolean_ty.ok_or(Stop::Pending(node))?)?;
                let end_test_yes = self.emit(*site, Action::End(boolean), Edges::Next(yes))?;
                let end_test_no = self.emit(*site, Action::End(boolean), Edges::Next(no))?;
                let branch = self.emit(
                    *site,
                    Action::None,
                    Edges::BranchOn {
                        test: boolean,
                        yes: end_test_yes,
                        no: end_test_no,
                    },
                )?;
                let end_literal = self.emit(*site, Action::End(literal), Edges::Next(branch))?;
                let end_operand =
                    self.emit(*site, Action::End(operand), Edges::Next(end_literal))?;
                let compare = self.emit(
                    *site,
                    Action::EqualI32 {
                        left: operand,
                        right: literal,
                        into: boolean,
                    },
                    Edges::Next(end_operand),
                )?;
                let read = self.emit(
                    *site,
                    Action::Dereference {
                        from: desc,
                        path,
                        into: Some(operand),
                        explicit_copy: false,
                    },
                    Edges::Next(compare),
                )?;
                self.emit(*site, Action::Init(literal), Edges::Next(read))
            }
        }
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
            self.emit(node, Action::None, Edges::Sink)?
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
            out.returning = Some(self.end_binder_slot(node, slot, target)?);
        }
        if let Some(looping) = out.looping {
            out.looping = Some(Loop {
                breaks: self.end_binder_slot(node, slot, looping.breaks)?,
                continues: self.end_binder_slot(node, slot, looping.continues)?,
            });
        }
        Ok(out)
    }

    fn end_binder_slot(&mut self, node: NodeId, slot: Slot, next: Pc) -> ResultOf<Pc> {
        if self.program.slots[slot].members == 0 {
            self.emit(node, Action::End(slot), Edges::Next(next))
        } else {
            self.cleanup(node, &[slot], next)
        }
    }
}
