use super::*;

#[derive(Clone, Copy)]
enum Operand {
    Local(Slot),
    Field(Slot, NodeId, usize),
    Product(Slot, NodeId, usize),
    Literal(Slot, NodeId, usize),
    Value(Slot, NodeId, usize),
}

impl Operand {
    fn slot(self) -> Slot {
        match self {
            Operand::Local(slot)
            | Operand::Field(slot, ..)
            | Operand::Product(slot, ..)
            | Operand::Literal(slot, ..)
            | Operand::Value(slot, ..) => slot,
        }
    }
}

impl<'a, 'g> Build<'a, 'g, '_> {
    pub(super) fn checked_i32_arithmetic(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let into = into.ok_or(Stop::Pending(node))?;
        let pending = Stop::Pending(node);
        let syntax = &self.module.syntax.nodes;
        let [left, right] = *syntax[node].children.as_slice() else {
            return Err(pending);
        };
        let (left, left_depth) = self.ungroup_expression_at(left, depth + 1)?;
        let (right, right_depth) = self.ungroup_expression_at(right, depth + 1)?;
        match syntax[node].kind {
            NodeKind::Binary("*") => {
                let immediate = self
                    .normal_value(right)
                    .ok()
                    .and_then(|facts| self.arithmetic_literal(right, facts));
                if let Some(literal) = immediate {
                    let left = self.arithmetic_operand(left, node, left_depth)?;
                    let mut next = next;
                    if let Operand::Field(slot, site, _)
                    | Operand::Literal(slot, site, _)
                    | Operand::Value(slot, site, _) = left
                    {
                        next = self.emit(site, Action::End(slot), Edges::Next(next))?;
                    }
                    let pc = self.emit(
                        node,
                        Action::CheckedI32Multiply {
                            left: left.slot(),
                            literal,
                            into,
                        },
                        Edges::Next(next),
                    )?;
                    return match left {
                        Operand::Field(slot, site, site_depth)
                        | Operand::Product(slot, site, site_depth)
                        | Operand::Literal(slot, site, site_depth)
                        | Operand::Value(slot, site, site_depth) => {
                            self.expression(site, Some(slot), pc, site_depth)
                        }
                        Operand::Local(_) => Ok(pc),
                    };
                }
                let right = self.arithmetic_operand(right, node, right_depth)?;
                let left = self.arithmetic_operand(left, node, left_depth)?;
                let mut next = next;
                for operand in [right, left] {
                    if let Operand::Field(slot, site, _)
                    | Operand::Literal(slot, site, _)
                    | Operand::Value(slot, site, _) = operand
                    {
                        next = self.emit(site, Action::End(slot), Edges::Next(next))?;
                    }
                }
                let mut pc = self.emit(
                    node,
                    Action::CheckedI32Mul {
                        left: left.slot(),
                        right: right.slot(),
                        into,
                    },
                    Edges::Next(next),
                )?;
                if let Operand::Field(slot, site, site_depth)
                | Operand::Literal(slot, site, site_depth)
                | Operand::Value(slot, site, site_depth) = right
                {
                    pc = self.expression(site, Some(slot), pc, site_depth)?;
                }
                match left {
                    Operand::Field(slot, site, site_depth)
                    | Operand::Product(slot, site, site_depth)
                    | Operand::Literal(slot, site, site_depth)
                    | Operand::Value(slot, site, site_depth) => {
                        self.expression(site, Some(slot), pc, site_depth)
                    }
                    Operand::Local(_) => Ok(pc),
                }
            }
            NodeKind::Binary("+") => {
                let right = self.arithmetic_operand(right, node, right_depth)?;
                let left = if syntax[left].kind == NodeKind::Binary("*") {
                    Operand::Product(self.slot(left, &facts.ty)?, left, left_depth)
                } else {
                    self.arithmetic_operand(left, node, left_depth)?
                };
                let mut next = next;
                for operand in [right, left] {
                    if let Operand::Field(slot, site, _)
                    | Operand::Product(slot, site, _)
                    | Operand::Literal(slot, site, _)
                    | Operand::Value(slot, site, _) = operand
                    {
                        next = self.emit(site, Action::End(slot), Edges::Next(next))?;
                    }
                }
                let mut pc = self.emit(
                    node,
                    Action::CheckedI32Add {
                        left: left.slot(),
                        right: right.slot(),
                        into,
                    },
                    Edges::Next(next),
                )?;
                if let Operand::Field(slot, site, site_depth)
                | Operand::Literal(slot, site, site_depth)
                | Operand::Value(slot, site, site_depth) = right
                {
                    pc = self.expression(site, Some(slot), pc, site_depth)?;
                }
                match left {
                    Operand::Product(slot, site, site_depth) => {
                        let product = self.normal_value(site)?;
                        self.checked_i32_arithmetic(site, product, Some(slot), pc, site_depth)
                    }
                    Operand::Field(slot, site, site_depth)
                    | Operand::Literal(slot, site, site_depth)
                    | Operand::Value(slot, site, site_depth) => {
                        self.expression(site, Some(slot), pc, site_depth)
                    }
                    Operand::Local(_) => Ok(pc),
                }
            }
            NodeKind::Binary("-" | "/" | "%") => {
                let right = self.arithmetic_operand(right, node, right_depth)?;
                let left = self.arithmetic_operand(left, node, left_depth)?;
                let mut next = next;
                for operand in [right, left] {
                    if let Operand::Field(slot, site, _)
                    | Operand::Literal(slot, site, _)
                    | Operand::Value(slot, site, _) = operand
                    {
                        next = self.emit(site, Action::End(slot), Edges::Next(next))?;
                    }
                }
                let action = match syntax[node].kind {
                    NodeKind::Binary("-") => Action::CheckedI32Sub {
                        left: left.slot(),
                        right: right.slot(),
                        into,
                    },
                    NodeKind::Binary("/") => Action::CheckedI32Div {
                        left: left.slot(),
                        right: right.slot(),
                        into,
                    },
                    _ => Action::CheckedI32Rem {
                        left: left.slot(),
                        right: right.slot(),
                        into,
                    },
                };
                let mut pc = self.emit(node, action, Edges::Next(next))?;
                if let Operand::Field(slot, site, site_depth)
                | Operand::Literal(slot, site, site_depth)
                | Operand::Value(slot, site, site_depth) = right
                {
                    pc = self.expression(site, Some(slot), pc, site_depth)?;
                }
                match left {
                    Operand::Field(slot, site, site_depth)
                    | Operand::Product(slot, site, site_depth)
                    | Operand::Literal(slot, site, site_depth)
                    | Operand::Value(slot, site, site_depth) => {
                        self.expression(site, Some(slot), pc, site_depth)
                    }
                    Operand::Local(_) => Ok(pc),
                }
            }
            _ => Err(pending),
        }
    }

    pub(super) fn negate_i32(
        &mut self,
        node: NodeId,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let into = into.ok_or(Stop::Pending(node))?;
        let pending = Stop::Pending(node);
        let syntax = &self.module.syntax.nodes;
        let [operand] = *syntax[node].children.as_slice() else {
            return Err(pending);
        };
        let (operand, operand_depth) = self.ungroup_expression_at(operand, depth + 1)?;
        if let Ok(facts) = self.value(operand)
            && syntax[operand].kind == NodeKind::Literal
            && matches!(
                facts.literal.map(|literal| literal.value),
                Some(LiteralValue::Integer { magnitude, negative: true })
                    if magnitude <= 2147483648
            )
        {
            return self.emit(operand, Action::Init(into), Edges::Next(next));
        }
        if syntax[operand].kind == NodeKind::Prefix("-") {
            let inner = self.normal_value(operand)?;
            let inner_slot = self.slot(operand, &inner.ty)?;
            let pc = self.emit(
                node,
                Action::NegateI32 {
                    operand: inner_slot,
                    into,
                },
                Edges::Next(next),
            )?;
            return self.expression(operand, Some(inner_slot), pc, operand_depth);
        }
        let operand = self.arithmetic_operand(operand, node, operand_depth)?;
        let mut next = next;
        if let Operand::Field(slot, site, _) | Operand::Literal(slot, site, _) = operand {
            next = self.emit(site, Action::End(slot), Edges::Next(next))?;
        }
        let pc = self.emit(
            node,
            Action::NegateI32 {
                operand: operand.slot(),
                into,
            },
            Edges::Next(next),
        )?;
        match operand {
            Operand::Field(slot, site, site_depth)
            | Operand::Product(slot, site, site_depth)
            | Operand::Literal(slot, site, site_depth)
            | Operand::Value(slot, site, site_depth) => {
                self.expression(site, Some(slot), pc, site_depth)
            }
            Operand::Local(_) => Ok(pc),
        }
    }

    pub(super) fn exclusive_field_reborrow(&self, initializer: NodeId, ty: &Type<'g>) -> bool {
        let syntax = &self.module.syntax.nodes;
        let (NodeKind::Prefix("&mut"), &[field]) = (
            syntax[initializer].kind,
            syntax[initializer].children.as_slice(),
        ) else {
            return false;
        };
        let (NodeKind::Field, &[record, _]) =
            (syntax[field].kind, syntax[field].children.as_slice())
        else {
            return false;
        };
        let (
            Ok(field_facts),
            TypeTerm::Reference {
                mutable: true,
                referent,
            },
        ) = (self.value(field), ty.as_ref())
        else {
            return false;
        };
        syntax[record].kind == NodeKind::ValueReference
            && field_facts.ty == *referent
            && matches!(referent.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32")
            && field_facts.access == Access::Owned
            && field_facts.place == TypedPlace::Writable
            && field_facts.path.as_ref().is_some_and(|path| {
                path.root.kind == DeclarationKind::Binding
                    && matches!(path.projections.as_slice(), [PathProjection::Field(_)])
            })
    }

    pub(super) fn add_through_exclusive_i32(
        &mut self,
        node: NodeId,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let pending = Stop::Pending(node);
        let syntax = &self.module.syntax.nodes;
        let [left, right] = *syntax[node].children.as_slice() else {
            return Err(pending);
        };
        if syntax[right].kind != NodeKind::Literal {
            return Err(pending);
        }
        let (NodeKind::Prefix("*"), &[target]) =
            (syntax[left].kind, syntax[left].children.as_slice())
        else {
            return Err(pending);
        };
        let member_target = syntax[target].kind == NodeKind::Field;
        if syntax[target].kind != NodeKind::ValueReference && !member_target {
            return Err(pending);
        }
        let target_facts = self.value(target)?;
        let TypeTerm::Reference {
            mutable: true,
            referent,
        } = target_facts.ty.as_ref()
        else {
            return Err(pending);
        };
        let (Some(path), true) = (
            target_facts.path.as_ref(),
            matches!(referent.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32"),
        ) else {
            return Err(pending);
        };
        if member_target {
            if !matches!(path.projections.as_slice(), [PathProjection::Field(_)])
                || path.root.kind != DeclarationKind::Binding
                || target_facts.access != Access::Owned
            {
                return Err(pending);
            }
        } else if !path.projections.is_empty()
            || target_facts.access != Access::Owned
            || target_facts.binding != Some(path.root)
        {
            return Err(pending);
        }
        let mut local_descriptor = None;
        match path.root.kind {
            DeclarationKind::Binding if member_target => {}
            DeclarationKind::Parameter => {}
            DeclarationKind::Binding if self.bindings.exclusive_field_reborrows != 0 => {
                if target_facts
                    .initializer
                    .is_some_and(|init| !self.exclusive_field_reborrow(init, &target_facts.ty))
                {
                    return Err(pending);
                }
                let slot = self.place(target)?;
                if !self.program.slots[slot].exclusive_field_reborrow {
                    return Err(pending);
                }
                local_descriptor = Some(slot);
            }
            _ => return Err(pending),
        }
        let (place, literal) = (self.value(left)?, self.value(right)?);
        if place.ty != *referent
            || literal.ty != *referent
            || place.place != TypedPlace::Writable
            || self.arithmetic_literal(right, literal).is_none()
        {
            return Err(pending);
        }
        self.depth(depth + 1)?;
        self.normal_value(target)?;
        self.normal_value(left)?;
        self.normal_value(right)?;
        let ty = place.ty.clone();
        let descriptor = match local_descriptor {
            Some(slot) => slot,
            None => self.place(target)?,
        };
        let current = self.slot(left, &ty)?;
        let operand = self.slot(right, &ty)?;
        let sum = self.slot(node, &ty)?;
        let install = self.emit(
            node,
            Action::InstallScalarThrough {
                descriptor,
                incoming: sum,
            },
            Edges::Next(next),
        )?;
        let end_operand = self.emit(right, Action::End(operand), Edges::Next(install))?;
        let end_current = self.emit(left, Action::End(current), Edges::Next(end_operand))?;
        let add = self.emit(
            node,
            Action::CheckedI32Add {
                left: current,
                right: operand,
                into: sum,
            },
            Edges::Next(end_current),
        )?;
        let operand_init = self.expression(right, Some(operand), add, depth + 1)?;
        self.expression(left, Some(current), operand_init, depth + 1)
    }

    pub(super) fn compound_assignment(
        &mut self,
        node: NodeId,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let pending = Stop::Pending(node);
        let syntax = &self.module.syntax.nodes;
        let [left, right] = *syntax[node].children.as_slice() else {
            return Err(pending);
        };
        if syntax[left].kind == NodeKind::Prefix("*")
            && matches!(syntax[node].kind, NodeKind::Assignment("+="))
        {
            return self.add_through_exclusive_i32(node, next, depth);
        }
        if syntax[left].kind != NodeKind::ValueReference && syntax[left].kind != NodeKind::Field {
            return Err(pending);
        }
        self.compound_scalar_i32(node, left, right, next, depth)
    }

    fn compound_scalar_i32(
        &mut self,
        node: NodeId,
        left: NodeId,
        right: NodeId,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let pending = Stop::Pending(node);
        let syntax = &self.module.syntax.nodes;
        let facts = self.value(left)?;
        let (Some(path), TypeTerm::Primitive(target_ty)) = (facts.path.as_ref(), facts.ty.as_ref())
        else {
            return Err(pending);
        };
        if target_ty.name() != "i32"
            || !path
                .projections
                .iter()
                .all(|projection| matches!(projection, PathProjection::Field(_)))
            || facts.access != Access::Owned
            || facts.place != TypedPlace::Writable
        {
            return Err(pending);
        }
        if self.expression_certainly_refused(right) {
            return Err(pending);
        }
        self.depth(depth + 1)?;
        let (right, right_depth) = self.ungroup_expression_at(right, depth + 1)?;
        let right_facts = self.value(right)?;
        if !matches!(
            right_facts.ty.as_ref(),
            TypeTerm::Primitive(right_ty) if right_ty.name() == "i32"
        ) {
            return Err(pending);
        }
        let right_operand = self.arithmetic_operand(right, node, right_depth)?;
        let target = self.read_value_place(left, facts)?;
        let sum = self.slot(node, &facts.ty)?;
        let action = match syntax[node].kind {
            NodeKind::Assignment("+=") => Action::CheckedI32Add {
                left: target,
                right: right_operand.slot(),
                into: sum,
            },
            NodeKind::Assignment("-=") => Action::CheckedI32Sub {
                left: target,
                right: right_operand.slot(),
                into: sum,
            },
            NodeKind::Assignment("*=") => Action::CheckedI32Mul {
                left: target,
                right: right_operand.slot(),
                into: sum,
            },
            NodeKind::Assignment("/=") => Action::CheckedI32Div {
                left: target,
                right: right_operand.slot(),
                into: sum,
            },
            _ => Action::CheckedI32Rem {
                left: target,
                right: right_operand.slot(),
                into: sum,
            },
        };
        let install = self.emit(
            node,
            Action::Install {
                target,
                incoming: sum,
            },
            Edges::Next(next),
        )?;
        let displace = self.emit(
            node,
            Action::Displace {
                target,
                incoming: sum,
            },
            Edges::Next(install),
        )?;
        let mut chain = displace;
        if let Operand::Field(slot, site, _)
        | Operand::Literal(slot, site, _)
        | Operand::Value(slot, site, _) = right_operand
        {
            chain = self.emit(site, Action::End(slot), Edges::Next(chain))?;
        }
        let add = self.emit(node, action, Edges::Next(chain))?;
        if let Operand::Field(slot, site, site_depth)
        | Operand::Literal(slot, site, site_depth)
        | Operand::Value(slot, site, site_depth) = right_operand
        {
            return self.expression(site, Some(slot), add, site_depth);
        }
        Ok(add)
    }

    pub(super) fn i32_equality(
        &mut self,
        node: NodeId,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let into = into.ok_or(Stop::Pending(node))?;
        let [left, right] = *self.module.syntax.nodes[node].children.as_slice() else {
            return Err(Stop::Pending(node));
        };
        let left_ty = &self.normal_value(left)?.ty;
        let right_ty = &self.normal_value(right)?.ty;
        let left_slot = self.slot(left, left_ty)?;
        let right_slot = self.slot(right, right_ty)?;
        let left_temp = self.call_field_operand(left, depth + 1)?;
        let right_temp = self.call_field_operand(right, depth + 1)?;
        self.budget
            .reserve(usize::from(left_temp.is_some()) + usize::from(right_temp.is_some()))?;
        let scratch: Vec<Slot> = left_temp
            .iter()
            .chain(&right_temp)
            .map(|temp| temp.scratch)
            .collect();
        let next = self.cleanup(node, &scratch, next)?;
        let kind = self.module.syntax.nodes[node].kind;
        let compare = self.emit(
            node,
            match kind {
                NodeKind::Binary("!=") => Action::NotEqualI32 {
                    left: left_slot,
                    right: right_slot,
                    into,
                },
                NodeKind::Binary("<") => Action::LessI32 {
                    left: left_slot,
                    right: right_slot,
                    into,
                },
                NodeKind::Binary("<=") => Action::LessEqI32 {
                    left: left_slot,
                    right: right_slot,
                    into,
                },
                NodeKind::Binary(">") => Action::GreaterI32 {
                    left: left_slot,
                    right: right_slot,
                    into,
                },
                NodeKind::Binary(">=") => Action::GreaterEqI32 {
                    left: left_slot,
                    right: right_slot,
                    into,
                },
                _ => Action::EqualI32 {
                    left: left_slot,
                    right: right_slot,
                    into,
                },
            },
            Edges::Next(next),
        )?;
        let right = self.stage_value(right, right_slot, compare, right_temp, depth + 1)?;
        self.stage_value(left, left_slot, right, left_temp, depth + 1)
    }

    fn call_field_operand(
        &mut self,
        operand: NodeId,
        depth: usize,
    ) -> ResultOf<Option<ProjectedTemporary>> {
        let nodes = &self.module.syntax.nodes;
        let mut shape = operand;
        while nodes[shape].kind == NodeKind::Group {
            shape = nodes[shape].children[0];
        }
        if nodes[shape].kind != NodeKind::Field {
            return Ok(None);
        }
        let (shape, _) = self.ungroup_expression_at(operand, depth)?;
        self.temporary_projection(shape, true)
    }

    pub(super) fn not_bool(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let into = into.ok_or(Stop::Pending(node))?;
        let pending = Stop::Pending(node);
        let syntax = &self.module.syntax.nodes;
        let [operand] = *syntax[node].children.as_slice() else {
            return Err(pending);
        };
        if self.expression_certainly_refused(operand) {
            return Err(pending);
        }
        let (operand, operand_depth) = self.ungroup_expression_at(operand, depth + 1)?;
        let slot = self.allocate_slot((node, &facts.ty), true, StorageCleanup::Unlowered, None)?;
        let pc = self.emit(
            node,
            Action::NotBool {
                operand: slot,
                into,
            },
            Edges::Next(next),
        )?;
        self.expression(operand, Some(slot), pc, operand_depth)
    }

    pub(super) fn bool_logic(
        &mut self,
        node: NodeId,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let into = into.ok_or(Stop::Pending(node))?;
        let [left, right] = *self.module.syntax.nodes[node].children.as_slice() else {
            return Err(Stop::Pending(node));
        };
        if self.expression_certainly_refused(left) || self.expression_certainly_refused(right) {
            return Err(Stop::Pending(node));
        }
        if ![left, right]
            .into_iter()
            .all(|operand| self.flows_normally(operand))
        {
            return Err(Stop::Pending(node));
        }
        let left_facts = self.normal_value(left)?;
        if Self::outcomes(left_facts) == (false, false) {
            return Err(Stop::Pending(node));
        }
        let evaluated = self.expression(right, Some(into), next, depth + 1)?;
        let conjunction = self.module.syntax.nodes[node].kind == NodeKind::Binary("&&");
        let (yes, no) = if conjunction {
            (evaluated, next)
        } else {
            (next, evaluated)
        };
        let branch = self.emit(
            node,
            Action::None,
            Edges::BranchOn {
                test: into,
                yes,
                no,
            },
        )?;
        self.expression(left, Some(into), branch, depth + 1)
    }

    fn arithmetic_literal(&self, node: NodeId, facts: &ExpressionFacts<'g>) -> Option<i32> {
        let (
            NodeKind::Literal,
            LiteralValue::Integer {
                magnitude,
                negative: false,
            },
        ) = (self.module.syntax.nodes[node].kind, facts.literal?.value)
        else {
            return None;
        };
        i32::try_from(magnitude).ok()
    }

    fn arithmetic_local_path<'f>(
        &self,
        node: NodeId,
        facts: &'f ExpressionFacts<'g>,
    ) -> Option<&'f PlacePath<'g>> {
        let path = facts.path.as_ref()?;
        (self.module.syntax.nodes[node].kind == NodeKind::ValueReference
            && facts.access == Access::Owned
            && path.projections.is_empty()
            && facts.binding.is_some_and(|id| std::ptr::eq(id, path.root)))
        .then_some(path)
    }

    fn arithmetic_operand(
        &mut self,
        operand: NodeId,
        node: NodeId,
        depth: usize,
    ) -> ResultOf<Operand> {
        let facts = match self.normal_value(operand) {
            Ok(facts) => facts,
            Err(Stop::Pending(_)) if self.exiting_match(operand, depth)?.is_some() => {
                self.value(operand)?
            }
            Err(error) => return Err(error),
        };
        if self.arithmetic_literal(operand, facts).is_some() {
            return Ok(Operand::Literal(
                self.slot(operand, &facts.ty)?,
                operand,
                depth,
            ));
        }
        if projection(facts).is_some() {
            return Ok(Operand::Field(
                self.slot(operand, &facts.ty)?,
                operand,
                depth,
            ));
        }
        if let Some(path) = self.arithmetic_local_path(operand, facts) {
            self.budget.step(1)?;
            return self
                .bindings
                .named
                .get(path.root)
                .copied()
                .map(Operand::Local)
                .ok_or(Stop::Pending(node));
        }
        Ok(Operand::Value(
            self.slot(operand, &facts.ty)?,
            operand,
            depth,
        ))
    }
}
