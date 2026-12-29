use super::*;
use crate::analysis::scalars::data::{
    Arm, Constructor, Match, Pattern, PatternFacts, PatternProjection,
};
use storage::{Address, BooleanValue};

enum MatchStorage<'a, 'g> {
    Value,
    Boolean(Option<&'a Address<'g>>),
}

impl<'a, 'g> Check<'a, 'g> {
    pub(super) fn commit_pattern(
        &mut self,
        state: &mut Residence<'g>,
        root: Root<'g>,
        prefix: &[ResultComponent<'g>],
        facts: &PatternFacts<'g>,
    ) -> Work<()> {
        if facts.access == Access::Owned {
            self.budget.reserve(prefix.len())?;
            self.acknowledge_pattern(state, root, &mut prefix.to_vec(), &facts.pattern, 1)?;
        }
        self.pattern_binders(state, root, prefix, facts, false)
    }

    fn pattern_binders(
        &mut self,
        state: &mut Residence<'g>,
        root: Root<'g>,
        prefix: &[ResultComponent<'g>],
        facts: &PatternFacts<'g>,
        restore: bool,
    ) -> Work<()> {
        for binder in &facts.binders {
            self.budget
                .reserve(prefix.len() + binder.projections.len() + 1)?;
            let mut source = (root, prefix.to_vec());
            let mut borrowed = facts.access != Access::Owned;
            let mut resolved = true;
            for projection in &binder.projections {
                source.1.push(match projection {
                    PatternProjection::Field(field) => ResultComponent::Field(field),
                    PatternProjection::TupleElement(index) => ResultComponent::TupleElement(*index),
                    PatternProjection::Payload { variant, index } => {
                        ResultComponent::VariantPayload {
                            variant,
                            index: *index,
                        }
                    }
                    PatternProjection::Dereference => {
                        borrowed = true;
                        let Some(address) = state.alias(source.0, &source.1, self.budget)? else {
                            resolved = false;
                            break;
                        };
                        source = address;
                        continue;
                    }
                });
            }
            let local = Root::Local(binder.declaration);
            if !resolved || borrowed {
                if restore {
                    state.take(local, &[], self.budget)?;
                } else if resolved && matches!(binder.ty.as_ref(), TypeTerm::Reference { .. }) {
                    state.store(local, &[], Content::Alias(source), self.budget)?;
                }
            } else if restore {
                self.move_value(state, local, &[], source.0, &source.1)?;
            } else {
                self.move_value(state, source.0, &source.1, local, &[])?;
            }
        }
        Ok(())
    }

    fn acknowledge_pattern(
        &mut self,
        state: &mut Residence<'g>,
        root: Root<'g>,
        path: &mut Vec<ResultComponent<'g>>,
        pattern: &Pattern<'g>,
        depth: usize,
    ) -> Work<()> {
        self.depth(depth)?;
        match pattern {
            Pattern::Wildcard => {
                state.take(root, path, self.budget)?;
            }
            Pattern::Constructor(tag, children, _) => {
                for (index, child) in children.iter().enumerate() {
                    let component = self.pattern_component(tag, index)?;
                    self.budget.reserve(1)?;
                    path.push(component);
                    self.acknowledge_pattern(state, root, path, child, depth + 1)?;
                    path.pop();
                }
            }
            Pattern::Any => {}
        }
        Ok(())
    }

    pub(super) fn split_pattern(
        &mut self,
        mut state: Residence<'g>,
        address: &Address<'g>,
        pattern: &Pattern<'g>,
        failed: &mut Alternatives<'g>,
        depth: usize,
    ) -> Work<Option<Residence<'g>>> {
        self.depth(depth)?;
        let Pattern::Constructor(tag, children, site) = pattern else {
            return Ok(Some(state));
        };
        let alias = state.alias(address.0, &address.1, self.budget)?;
        let (root, path) = alias.as_ref().unwrap_or(address);
        if !matches!(tag, Constructor::Record(_) | Constructor::Tuple(_)) {
            let mut copy = None;
            let mut outcome = if let Constructor::Boolean(expected) = tag {
                match state.boolean_value(*root, path, self.budget)? {
                    Some(BooleanValue::Known(actual)) => Some(actual == *expected),
                    Some(BooleanValue::Copy(value)) => {
                        copy = Some((value, *expected));
                        None
                    }
                    None => None,
                }
            } else {
                state.test(*root, path, tag, self.budget)?
            };
            if matches!(tag, Constructor::Variant(_)) {
                if alias.is_none()
                    && outcome.is_none()
                    && let Some(site) = site.or(match address.0 {
                        Root::Temporary(node) => Some(node),
                        Root::Local(_) => None,
                    })
                {
                    for candidate in state.aliases_under(*root, path, self.budget)? {
                        self.forget_address(&mut state, &candidate, site)?;
                    }
                }
                state.observe(*root, path, self.budget)?;
            }
            if outcome.is_none()
                && let Constructor::Variant(variant) = tag
                && self.every_other_excluded(&state, *root, path, variant)?
            {
                outcome = Some(true);
            }
            match outcome {
                Some(true) => {}
                Some(false) => {
                    self.budget.reserve(1)?;
                    failed.push(state);
                    return Ok(None);
                }
                None => {
                    let mut no = state.fork(self.budget)?;
                    if let Some((copy, expected)) = copy {
                        no.refine_boolean_copy(&copy, !expected, self.budget)?;
                        state.refine_boolean_copy(&copy, expected, self.budget)?;
                    } else {
                        self.budget.reserve(
                            1 + match tag {
                                Constructor::Text(t) => t.len(),
                                _ => 0,
                            },
                        )?;
                        let tag = Arc::new(tag.clone());
                        no.store(*root, path, Content::Test(tag.clone(), false), self.budget)?;
                        state.store(*root, path, Content::Test(tag, true), self.budget)?;
                    }
                    self.budget.reserve(1)?;
                    failed.push(no);
                }
            }
        }
        for (index, child) in children.iter().enumerate() {
            self.budget.reserve(1 + path.len())?;
            let mut projection = path.clone();
            projection.push(self.pattern_component(tag, index)?);
            let Some(next) =
                self.split_pattern(state, &(*root, projection), child, failed, depth + 1)?
            else {
                return Ok(None);
            };
            state = next;
        }
        Ok(Some(state))
    }

    fn every_other_excluded(
        &mut self,
        state: &Residence<'g>,
        root: Root<'g>,
        path: &[ResultComponent<'g>],
        variant: &'g DeclarationId,
    ) -> Work<bool> {
        let &(_, members) = self
            .variants
            .get(variant, self.budget)?
            .expect("every constructor variant has a payload");
        for member in members {
            let other = &member.declaration.id;
            if other != variant
                && state.test(root, path, &Constructor::Variant(other), self.budget)? != Some(false)
            {
                return Ok(false);
            }
        }
        Ok(members.len() > 1)
    }

    pub(super) fn match_expression(
        &mut self,
        node: NodeId,
        matched: &Match<'g>,
        state: Residence<'g>,
        depth: usize,
        unused_bool: bool,
    ) -> Work<Alternatives<'g>> {
        self.depth(depth)?;
        let root = Root::Temporary(matched.scrutinee);
        let scrutinee = self.expression_facts(matched.scrutinee)?;
        let boolean = scrutinee.is_some_and(
            |fact| matches!(fact.ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "bool"),
        );
        let original = scrutinee
            .filter(|fact| {
                boolean
                    || (fact.access == Access::Owned
                        && !matches!(fact.ty.as_ref(), TypeTerm::Reference { .. }))
            })
            .and_then(|fact| fact.path.as_ref());
        let source = self.address(&state, original)?;
        if boolean {
            let written = scrutinee.is_some_and(|fact| fact.written_before);
            let source = source.map(|source| (source, written));
            return self.boolean_match(node, matched, state, source, unused_bool, depth);
        }
        let remaining = self.expression(matched.scrutinee, state, depth + 1)?;
        if let Some(source) = source {
            self.budget.reserve(1)?;
            self.match_views.push((source, root));
            let result = self.match_arms(
                node,
                matched,
                remaining,
                MatchStorage::Value,
                unused_bool,
                depth,
            );
            self.match_views.pop();
            result
        } else {
            self.match_arms(
                node,
                matched,
                remaining,
                MatchStorage::Value,
                unused_bool,
                depth,
            )
        }
    }

    fn boolean_match(
        &mut self,
        node: NodeId,
        matched: &Match<'g>,
        state: Residence<'g>,
        source: Option<(Address<'g>, bool)>,
        unused: bool,
        depth: usize,
    ) -> Work<Alternatives<'g>> {
        let written = source.as_ref().is_some_and(|(_, written)| *written);
        let source = source.map(|(source, _)| source);
        let mut unobserved = false;
        if let [arm] = matched.arms.as_slice()
            && arm.guard.is_none()
        {
            unobserved = matches!(&*arm.pattern.pattern, Pattern::Wildcard)
                || self.unused_boolean_binder(arm)?;
        }
        let usage = if unobserved {
            ValueUse::Statement
        } else if source.is_none() {
            ValueUse::Scrutinee
        } else {
            ValueUse::Used
        };
        let mut remaining = self.expression_with_use(matched.scrutinee, state, depth + 1, usage)?;
        let snapshot = MatchStorage::Boolean(None);
        if unobserved {
            if let Some(source) = source {
                self.budget.reserve(1)?;
                self.wildcard_sources.push((source, written));
                let result = self.match_arms(node, matched, remaining, snapshot, unused, depth);
                self.wildcard_sources.pop();
                return result;
            }
            return self.match_arms(node, matched, remaining, snapshot, unused, depth);
        }
        let root = Root::Temporary(matched.scrutinee);
        let Some(source) = source else {
            for state in &mut remaining {
                if state.boolean_value(root, &[], self.budget)?.is_none() {
                    state.new_boolean_copy(root, &[], self.budget)?;
                }
            }
            return self.match_arms(node, matched, remaining, snapshot, unused, depth);
        };
        if self.boolean_match_preserves_state(matched, depth + 1, unused)? {
            for state in &mut remaining {
                self.budget.step(1)?;
                state.take(root, &[], self.budget)?;
            }
            return Ok(remaining);
        }
        let mut test_source = true;
        for arm in &matched.arms {
            self.budget.step(1)?;
            if arm.guard.is_some() || !arm.pattern.binders.is_empty() {
                test_source = false;
                break;
            }
        }
        let mut result = Vec::new();
        for mut state in remaining {
            let fresh = if test_source {
                state.take(root, &[], self.budget)?;
                None
            } else if state.boolean_value(root, &[], self.budget)?.is_none() {
                let copy = state.new_boolean_copy(source.0, &source.1, self.budget)?;
                state.store(root, &[], Content::BooleanCopy(copy.clone()), self.budget)?;
                Some(copy)
            } else {
                None
            };
            let snapshots = self.singleton(state)?;
            let storage = MatchStorage::Boolean(test_source.then_some(&source));
            let mut completed =
                self.match_arms(node, matched, snapshots, storage, unused, depth)?;
            for state in &mut completed {
                if unused {
                    let root = Root::Temporary(node);
                    let output = state.take(root, &[], self.budget)?;
                    self.discard(output, root, node, ResultDiscardKind::Expression)?;
                }
                if let Some(copy) = &fresh {
                    state.remove_single_boolean_copy(copy, self.budget)?;
                }
            }
            if let [first, second] = completed.as_mut_slice()
                && first.join_boolean(second, &source, self.budget)?
            {
                completed.pop();
            }
            if result.is_empty() {
                result = completed;
            } else {
                self.budget.reserve(completed.len())?;
                result.extend(completed);
            }
        }
        Ok(result)
    }

    fn unused_boolean_binder(&mut self, arm: &Arm<'g>) -> Work<bool> {
        if arm.pattern.binders.is_empty() {
            return Ok(false);
        }
        let nodes = &self.module.syntax.nodes;
        let body = &nodes[arm.body];
        let node = if body.kind == NodeKind::Block {
            let [statement] = body.children.as_slice() else {
                return Ok(false);
            };
            let statement = &nodes[*statement];
            if statement.kind != NodeKind::ExpressionStatement {
                return Ok(false);
            }
            statement.children[0]
        } else {
            arm.body
        };
        if nodes[node].kind != NodeKind::Call || nodes[node].children.len() != 1 {
            return Ok(false);
        }
        Ok(self.expression_facts(node)?.is_some_and(|value| {
            value
                .call
                .as_ref()
                .is_some_and(|call| call.arguments.is_empty())
        }))
    }

    fn boolean_match_preserves_state(
        &mut self,
        matched: &Match<'g>,
        depth: usize,
        unused_bool: bool,
    ) -> Work<bool> {
        if !matched.coverage.exhaustive() {
            return Ok(false);
        }
        for arm in &matched.arms {
            self.budget.step(1)?;
            if arm.guard.is_some() {
                return Ok(false);
            }
            if unused_bool
                && self.module.syntax.nodes[arm.body].kind != NodeKind::Block
                && self.pure_scalar_value(arm.body, depth)?
            {
                continue;
            }
            if !self.discards_only_scalar_reads(arm.body, depth)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn wildcard_at(&mut self, mut node: NodeId, mut depth: usize) -> Work<bool> {
        while self.module.syntax.nodes[node].kind == NodeKind::GroupPattern {
            self.depth(depth)?;
            node = self.module.syntax.nodes[node].children[0];
            depth += 1;
        }
        self.depth(depth)?;
        Ok(self.module.syntax.nodes[node].kind == NodeKind::Wildcard)
    }

    fn discards_only_scalar_reads(&mut self, node: NodeId, depth: usize) -> Work<bool> {
        self.depth(depth)?;
        let syntax = &self.module.syntax.nodes[node];
        match syntax.kind {
            NodeKind::Block => {
                for &child in &syntax.children {
                    if !self.discards_only_scalar_reads(child, depth + 1)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            NodeKind::Binding { .. }
                if self.module.syntax.nodes[syntax.children[0]].kind == NodeKind::Wildcard
                    || (self.module.syntax.nodes[syntax.children[0]].kind
                        == NodeKind::GroupPattern
                        && self.wildcard_at(syntax.children[0], depth + 1)?) =>
            {
                let source = *syntax.children.last().unwrap();
                self.pure_scalar_value(source, depth + 1)
            }
            _ => Ok(false),
        }
    }

    pub(super) fn pure_scalar_value(&mut self, node: NodeId, depth: usize) -> Work<bool> {
        let (leaf, _) = self.value_root_at(node, depth)?;
        let kind = self.module.syntax.nodes[leaf].kind;
        Ok(matches!(kind, NodeKind::Literal | NodeKind::ValueReference)
            && self.facts(leaf)?.is_some_and(|fact| {
                fact.flow.normal && !fact.flow.pending && matches!(&fact.kind, NodeFactKind::Expression(v)
                    if v.ordinary_context.is_none() && v.access == Access::Owned
                    && matches!(v.ty.as_ref(), TypeTerm::Primitive(p) if p.name() != "never")
                    && (kind == NodeKind::Literal || v.path.as_ref().is_some_and(|p| p.projections.is_empty())))
            }))
    }

    fn match_arms(
        &mut self,
        node: NodeId,
        matched: &Match<'g>,
        mut remaining: Alternatives<'g>,
        storage: MatchStorage<'_, 'g>,
        unused_bool: bool,
        depth: usize,
    ) -> Work<Alternatives<'g>> {
        let root = Root::Temporary(matched.scrutinee);
        let snapshot = (root, Vec::new());
        let (copy_bool, address) = match storage {
            MatchStorage::Value => (false, &snapshot),
            MatchStorage::Boolean(source) => (true, source.unwrap_or(&snapshot)),
        };
        let place = match remaining.first() {
            Some(state) => state.alias(address.0, &address.1, self.budget)?,
            None => None,
        };
        let mut result = Vec::new();
        for arm in &matched.arms {
            self.budget.step(1)?;
            let mut failed = Vec::new();
            let mut entered = false;
            for state in std::mem::take(&mut remaining) {
                if !arm.guard_reachable {
                    failed.extend(self.singleton(state)?);
                    continue;
                }
                let Some(mut state) = self.split_pattern(
                    state,
                    address,
                    &arm.pattern.pattern,
                    &mut failed,
                    depth + 1,
                )?
                else {
                    continue;
                };
                if copy_bool {
                    if let Some(binder) = arm.pattern.binders.first() {
                        let local = Root::Local(binder.declaration);
                        if arm.guard.is_none() {
                            state.move_boolean(root, local, self.budget)?;
                        } else if let Some(value) = state.boolean_value(root, &[], self.budget)? {
                            self.install_boolean(&mut state, local, value)?;
                        }
                    }
                } else {
                    self.pattern_binders(&mut state, root, &[], &arm.pattern, false)?;
                }
                if copy_bool && arm.guard.is_none() {
                    if arm.body_reachable {
                        entered = true;
                        result.extend(self.match_body(
                            node,
                            root,
                            arm,
                            state,
                            unused_bool,
                            depth,
                        )?);
                    }
                    continue;
                }
                let states = if let Some(guard) = arm.guard {
                    self.branch_condition(guard, state, depth + 1)?
                } else {
                    self.budget.reserve(1)?;
                    vec![(true, state)]
                };
                for (truth, mut state) in states {
                    if !truth {
                        if copy_bool {
                            if let Some(binder) = arm.pattern.binders.first() {
                                state.take(Root::Local(binder.declaration), &[], self.budget)?;
                            }
                        } else {
                            self.pattern_binders(&mut state, root, &[], &arm.pattern, true)?;
                        }
                        failed.extend(self.singleton(state)?);
                        continue;
                    }
                    if !arm.body_reachable {
                        continue;
                    }
                    entered = true;
                    result.extend(self.match_body(node, root, arm, state, unused_bool, depth)?);
                }
            }
            if !entered {
                self.dead_node(arm.body, Residence::default(), depth + 1)?;
            }
            remaining = failed;
        }
        let result = control::distinct(result, self.budget)?;
        let variant = matched
            .arms
            .iter()
            .find_map(|arm| match &*arm.pattern.pattern {
                Pattern::Constructor(Constructor::Variant(variant), ..) => Some(*variant),
                _ => None,
            });
        match (place, variant) {
            (Some(place), Some(variant)) => self.join_variants(result, &place, variant),
            _ => Ok(result),
        }
    }

    fn join_variants(
        &mut self,
        states: Alternatives<'g>,
        place: &Address<'g>,
        variant: &'g DeclarationId,
    ) -> Work<Alternatives<'g>> {
        if states.len() < 2 {
            return Ok(states);
        }
        let &(_, members) = self
            .variants
            .get(variant, self.budget)?
            .expect("every constructor variant has a payload");
        let (root, path) = place;
        let mut copies = storage::CopyNumbers::default();
        let mut index = std::collections::HashMap::<u64, Vec<usize>>::new();
        let mut groups: Vec<(Residence<'g>, Vec<bool>, Alternatives<'g>)> = Vec::new();
        for mut state in states {
            self.budget.reserve(members.len())?;
            let mut possible = Vec::new();
            for member in members {
                let tag = Constructor::Variant(&member.declaration.id);
                possible.push(state.test(*root, path, &tag, self.budget)? != Some(false));
            }
            let mut rest = state.fork(self.budget)?;
            rest.drop_variant_tests(*root, path, self.budget)?;
            rest.normalize(self.budget)?;
            let key = rest.key(&mut copies, self.budget)?;
            let mut found = None;
            for &old in index.get(&key).into_iter().flatten() {
                if rest.equals(&groups[old].0, self.budget)? {
                    found = Some(old);
                    break;
                }
            }
            self.budget.reserve(1)?;
            if let Some(old) = found {
                for (seen, more) in groups[old].1.iter_mut().zip(possible) {
                    *seen |= more;
                }
                groups[old].2.push(state);
            } else {
                index.entry(key).or_default().push(groups.len());
                groups.push((rest, possible, vec![state]));
            }
        }
        let mut result = Vec::new();
        for (mut rest, possible, originals) in groups {
            if originals.len() == 1 {
                result.extend(originals);
                continue;
            }
            for (member, possible) in members.iter().zip(possible) {
                if !possible {
                    let tag = Arc::new(Constructor::Variant(&member.declaration.id));
                    rest.store(*root, path, Content::Test(tag, false), self.budget)?;
                }
            }
            result.push(rest);
        }
        Ok(result)
    }

    fn match_body(
        &mut self,
        node: NodeId,
        root: Root<'g>,
        arm: &Arm<'g>,
        mut state: Residence<'g>,
        unused_bool: bool,
        depth: usize,
    ) -> Work<Alternatives<'g>> {
        if arm.pattern.access == Access::Owned {
            self.acknowledge_pattern(&mut state, root, &mut Vec::new(), &arm.pattern.pattern, 1)?;
        }
        let block = self.module.syntax.nodes[arm.body].kind == NodeKind::Block;
        let mut next = if block {
            self.statement(arm.body, state, depth + 1)?
        } else {
            let usage = if unused_bool {
                ValueUse::Statement
            } else {
                ValueUse::Used
            };
            self.expression_with_use(arm.body, state, depth + 1, usage)?
        };
        let scope = arm.site.span.start();
        for state in &mut next {
            if !block {
                let from = Root::Temporary(arm.body);
                let to = Root::Temporary(node);
                if !state.transfer_boolean_copy(from, to, false, self.budget)? {
                    self.move_value(state, from, &[], to, &[])?;
                }
            }
            let unbound = state.take(root, &[], self.budget)?;
            self.discard(unbound, root, arm.site.node, ResultDiscardKind::ScopeExit)?;
            self.exit_scope(state, scope, arm.site.node)?;
        }
        Ok(next)
    }

    fn pattern_component(
        &mut self,
        tag: &Constructor<'g>,
        index: usize,
    ) -> Work<ResultComponent<'g>> {
        self.budget.step(1)?;
        Ok(match tag {
            Constructor::Tuple(_) => ResultComponent::TupleElement(index),
            Constructor::Record(id) => {
                let declarations = &self.inventory.type_facts().declarations;
                let DeclarationShape::Record { fields } = &declarations[*id].shape else {
                    unreachable!()
                };
                ResultComponent::Field(&fields[index].declaration.id)
            }
            Constructor::Variant(variant) => match self
                .variants
                .get(variant, self.budget)?
                .expect("every constructor variant has a payload")
                .0
            {
                Payload::Record(fields) => ResultComponent::Field(&fields[index].declaration.id),
                _ => ResultComponent::VariantPayload { variant, index },
            },
            _ => unreachable!("literal patterns have no children"),
        })
    }
}
