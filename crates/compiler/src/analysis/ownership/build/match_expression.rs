// docs/rfcs/0003-expressions-bindings-and-control-flow.md
use super::*;
use crate::analysis::scalars::data::Arm;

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
