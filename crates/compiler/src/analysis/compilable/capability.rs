//! What the backend lowers today, as data the compilable-program rule reads.
//!
//! [`Shape`] lists every construct the backend lowers. A program that uses
//! anything else is not compilable yet: the rule reports it as R0605 at the
//! first unadmitted construct, from `check`, `build` and `run` alike. The
//! backend keeps its own refusals only as internal errors, because a program
//! that passes the rule never reaches one.
use super::{CheckedBody, Mode, Node};
use crate::analysis::declarations::Budget;
use crate::analysis::ownership::{
    Block, Cleanup, ElementDisposal, Mir, Operation, Place, PlaceSteps, Projection, SlotIndex,
    Terminator,
};
use crate::analysis::scalars::{BodyOwner, LiteralValue, NodeFactKind, NodeFacts, Site};
use crate::analysis::typed::TypedReport;
use crate::analysis::{DeclarationFacts, DeclarationShape, Payload, Type, TypeTerm};
use crate::loader::{DeclarationId, DeclarationKind, Graph, ModuleKey, keyed};
use crate::parser::NodeId;
use std::collections::{BTreeMap, BTreeSet};

type Work<T> = Result<T, ()>;

macro_rules! declare_shapes {
    ($($variant:ident $(= $doc:literal)*),* $(,)?) => {
        /// A construct the backend lowers.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub enum Shape {
            $(
                $(#[doc = $doc])*
                $variant,
            )*
        }

        impl Shape {
            /// Every shape the backend lowers. A program that uses a construct outside
            /// this list is not compilable.
            pub const ALL: &'static [Shape] = &[$(Shape::$variant,)*];
        }
    };
}

declare_shapes! {
    Goto,
    Return,
    FinishStartup,
    FinishExpectation = "The end of an expectation whose Boolean result was exported. The rule admits it in test mode only.",
    Nothing,
    InitializeText,
    BorrowStaticText = "A shared view of a string literal's static bytes.",
    BorrowShared,
    BorrowExclusive,
    ReborrowExclusive,
    CopyInto,
    InstallScalar = "Replace the contents of an i32 or bool place with an initialized value.",
    InstallRecord = "Replace the contents of an admitted record place with another value of the same type.",
    InstallEnum = "Replace the contents of an admitted enum place with another value of the same type.",
    InstallText = "Replace the contents of a string member place of an admitted record or enum with an initialized value.",
    MoveInto,
    Observe = "A read of a place with no destination.",
    DerefScalarField = "Read an i32, bool or admitted scalar record field through a shared reference to its record.",
    Call,
    GenericCall = "A call whose callee has type parameters: the backend lowers one instance of the callee per list of type arguments.",
    WriteLine,
    AppendText = "Append a string view to the owned string an exclusive descriptor refers to.",
    Panic = "End the program, reporting a string. Nothing after it is lowered.",
    Cleanup,
    EndStorage = "A cleanup action that ends storage and does nothing else.",
    DropText,
    DropEnum = "Release the heap an owning enum value holds, through its drop glue.",
    Branch,
    InitializeInteger,
    InitializeBoolean,
    CheckedAddI32,
    CheckedMulI32,
    CheckedSubI32,
    CheckedDivI32,
    CheckedRemI32,
    NegateI32,
    NotBool = "Reverse a bool value: the result is true exactly where the operand is false.",
    EqualI32,
    TestVariant,
    TakePayload = "Move the payload of an enum's first variant into a place.",
    ConstructVariant = "Build a value of an enum variant: store its tag and, when it has one, its payload.",
    Export,
    DisposeListText,
    DisposeListBytes,
    TextParameter,
    TextViewParameter,
    ExclusiveTextParameter,
    ReferenceParameter = "A parameter that is a reference to something but a string.",
    ScalarParameter,
    AggregateResult,
    ScalarResult,
    VoidResult,
    NeverResult,
}

pub(super) struct Facts<'a, 'g> {
    graph: &'a Graph,
    typed: &'a TypedReport<'g>,
    modules: Vec<&'g ModuleKey>,
    body_modules: Vec<usize>,
    nodes: Vec<BTreeMap<NodeId, &'a NodeFacts<'g>>>,
    functions: keyed::PathMap<&'g DeclarationId, &'a DeclarationFacts<'g>>,
}

impl<'a, 'g> Facts<'a, 'g> {
    pub(super) fn new(
        graph: &'a Graph,
        typed: &'a TypedReport<'g>,
        bodies: impl Iterator<Item = &'g ModuleKey>,
        budget: &mut Budget,
    ) -> Work<Self> {
        let mut modules: Vec<&'g ModuleKey> = Vec::new();
        let mut body_modules = Vec::new();
        let mut nodes = Vec::new();
        let mut width = 0usize;
        for module in bodies {
            budget.step(modules.len().max(1))?;
            budget.reserve(1)?;
            let at = match modules
                .iter()
                .position(|known| std::ptr::eq(*known, module))
            {
                Some(at) => at,
                None => {
                    budget.reserve(2)?;
                    width = width.max(module.path.len().checked_add(1).ok_or(())?);
                    modules.push(module);
                    nodes.push(BTreeMap::new());
                    modules.len() - 1
                }
            };
            body_modules.push(at);
        }
        for fact in typed.bodies().typed_nodes() {
            budget.step(modules.len().max(1))?;
            if let Some(at) = modules
                .iter()
                .position(|known| std::ptr::eq(*known, fact.site.module))
            {
                budget.reserve(1)?;
                nodes[at].insert(fact.site.node, fact);
            }
        }
        let mut functions = keyed::PathMap::new();
        for fact in typed.inventory().type_facts().declarations() {
            budget.step(1)?;
            if matches!(fact.shape, DeclarationShape::Function { .. })
                && fact.declaration.id.kind == DeclarationKind::Function
            {
                budget.step(modules.len().checked_mul(width).ok_or(())?)?;
                if !modules
                    .iter()
                    .any(|known| fact.declaration.id.module == **known)
                {
                    continue;
                }
                budget.reserve(1)?;
                functions.insert(&fact.declaration.id, fact, budget)?;
            }
        }
        Ok(Self {
            graph,
            typed,
            modules,
            body_modules,
            nodes,
            functions,
        })
    }

    fn table(
        &self,
        body: usize,
        module: &ModuleKey,
    ) -> Option<&BTreeMap<NodeId, &'a NodeFacts<'g>>> {
        let at = *self.body_modules.get(body)?;
        std::ptr::eq(self.modules[at], module).then(|| &self.nodes[at])
    }

    fn expression(
        &self,
        body: usize,
        site: Site<'g>,
    ) -> Option<&'a crate::analysis::scalars::ExpressionFacts<'g>> {
        match self.table(body, site.module)?.get(&site.node)?.kind {
            NodeFactKind::Expression(ref expression) => Some(expression),
            _ => None,
        }
    }

    fn pattern_integer_literal(&self, body: usize, site: Site<'g>) -> bool {
        self.table(body, site.module)
            .and_then(|table| table.get(&site.node))
            .is_some_and(|fact| {
                matches!(
                    &fact.kind,
                    NodeFactKind::PatternLiteral { evidence, .. }
                        if matches!(evidence.value, LiteralValue::Integer { .. })
                )
            })
    }

    fn pattern_bool_literal(&self, body: usize, site: Site<'g>) -> bool {
        self.table(body, site.module)
            .and_then(|table| table.get(&site.node))
            .is_some_and(|fact| {
                matches!(
                    &fact.kind,
                    NodeFactKind::PatternLiteral { evidence, .. }
                        if matches!(evidence.value, LiteralValue::Boolean(_))
                )
            })
    }

    fn site_is_bool(&self, body: usize, site: Site<'g>) -> bool {
        self.expression(body, site)
            .is_some_and(|expression| bool_primitive(&expression.ty))
    }

    fn string_literal(&self, body: usize, site: Site<'g>) -> bool {
        self.expression(body, site).is_some_and(|expression| {
            matches!(expression.ty.as_ref(), TypeTerm::Primitive(ty) if ty.name() == "string")
                && expression
                    .literal
                    .is_some_and(|literal| literal.value == LiteralValue::Decoded)
        })
    }

    fn bool_literal(&self, body: usize, site: Site<'g>) -> bool {
        self.expression(body, site).is_some_and(|expression| {
            matches!(expression.ty.as_ref(), TypeTerm::Primitive(ty) if ty.name() == "bool")
                && expression
                    .literal
                    .is_some_and(|literal| matches!(literal.value, LiteralValue::Boolean(_)))
        })
    }

    fn plain_call(&self, body: usize, site: Site<'g>) -> bool {
        self.expression(body, site)
            .and_then(|expression| expression.call.as_deref())
            .is_some_and(|call| call.pipe_input.is_none() && call.defaults.is_empty())
    }

    fn integer_literal(&self, body: usize, site: Site<'g>) -> bool {
        self.expression(body, site).is_some_and(|expression| {
            let TypeTerm::Primitive(ty) = expression.ty.as_ref() else {
                return false;
            };
            expression.literal.is_some_and(|literal| {
                let LiteralValue::Integer {
                    magnitude,
                    negative,
                } = literal.value
                else {
                    return false;
                };
                if negative {
                    return ty.name() == "i32" && magnitude <= 2147483648;
                }
                match ty.name() {
                    "u64" => u64::try_from(magnitude).is_ok(),
                    "i32" => i32::try_from(magnitude).is_ok(),
                    _ => false,
                }
            })
        })
    }

    fn is_bridge(&self, id: &DeclarationId, budget: &mut Budget) -> Work<bool> {
        if self.typed.env_bridge(id).is_some() {
            return Ok(true);
        }
        match self.typed.list_lookup_bridge() {
            Some(bridge) => same_declaration(&bridge.id, id, budget),
            None => Ok(false),
        }
    }

    fn argument_type(&self, body: usize, module: &ModuleKey, node: NodeId) -> Option<Type<'g>> {
        match self.table(body, module)?.get(&node)?.kind {
            NodeFactKind::Expression(ref expression) => Some(expression.ty.clone()),
            _ => None,
        }
    }

    fn derive(
        &self,
        callee: &DeclarationId,
        call: &crate::analysis::scalars::CallFacts<'g>,
        body: usize,
        module: &ModuleKey,
        instance: &[Type<'g>],
        budget: &mut Budget,
    ) -> Work<Option<Vec<Type<'g>>>> {
        let Some(header) = self.header(callee, budget)? else {
            return Ok(None);
        };
        let DeclarationShape::Function { parameters, .. } = &header.shape else {
            return Ok(None);
        };
        if parameters.len() != call.arguments.len() {
            return Ok(None);
        }
        budget.reserve(header.binders.len())?;
        let mut found: Vec<Option<Type<'g>>> = vec![None; header.binders.len()];
        for (parameter, &argument) in parameters.iter().zip(&call.arguments) {
            budget.step(1)?;
            let Some(actual) = self.argument_type(body, module, argument) else {
                return Ok(None);
            };
            let Some(actual) = resolve(&actual, instance, budget)? else {
                return Ok(None);
            };
            if !unify(&parameter.ty, &actual, &mut found, budget)? {
                return Ok(None);
            }
        }
        budget.reserve(found.len())?;
        Ok(found
            .into_iter()
            .map(|argument| argument.filter(lowered_argument))
            .collect())
    }

    fn is_bytes(&self, ty: &Type<'g>, budget: &mut Budget) -> Work<bool> {
        match (ty.as_ref(), self.typed.bytes_role()) {
            (TypeTerm::Nominal { declaration, .. }, Some(role)) => {
                same_declaration(&role.id, declaration, budget)
            }
            _ => Ok(false),
        }
    }

    fn is_text(&self, ty: &Type<'g>, budget: &mut Budget) -> Work<bool> {
        if matches!(ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "string") {
            return Ok(true);
        }
        self.is_bytes(ty, budget)
    }

    fn list_element(&self, ty: &Type<'g>, budget: &mut Budget) -> Work<Option<Type<'g>>> {
        let Some(role) = self.typed.list_role() else {
            return Ok(None);
        };
        match ty.as_ref() {
            TypeTerm::Nominal {
                declaration,
                arguments,
            } if same_declaration(declaration, &role.declaration.id, budget)? => {
                Ok(match arguments.as_slice() {
                    [element] => Some(element.clone()),
                    _ => None,
                })
            }
            _ => Ok(None),
        }
    }

    fn laid_out(&self, ty: &Type<'g>, depth: usize, budget: &mut Budget) -> Work<bool> {
        budget.step(1)?;
        if depth > 16 {
            return Ok(false);
        }
        Ok(match ty.as_ref() {
            TypeTerm::Primitive(p) => matches!(
                p.name(),
                "string"
                    | "void"
                    | "never"
                    | "bool"
                    | "char"
                    | "i8"
                    | "u8"
                    | "i16"
                    | "u16"
                    | "i32"
                    | "u32"
                    | "i64"
                    | "u64"
            ),
            TypeTerm::Reference {
                mutable: false,
                referent,
            } => self.is_text(referent, budget)? || self.laid_out(referent, depth + 1, budget)?,
            TypeTerm::Reference {
                mutable: true,
                referent,
            } => matches!(referent.as_ref(), TypeTerm::Primitive(p) if p.name() == "string"),
            TypeTerm::Nominal {
                declaration,
                arguments,
            } => {
                if let Some(element) = self.list_element(ty, budget)? {
                    return self.is_text(&element, budget);
                }
                if self.is_bytes(ty, budget)? {
                    return Ok(true);
                }
                let Some(facts) = self
                    .typed
                    .inventory()
                    .type_facts()
                    .declarations
                    .get(declaration)
                else {
                    return Ok(false);
                };
                let count = match &facts.shape {
                    DeclarationShape::Record { fields } => fields.len(),
                    DeclarationShape::Enum { variants } => {
                        if variants.len() > crate::analysis::typed::ENUM_VARIANT_LIMIT {
                            return Ok(false);
                        }
                        budget.step(variants.len())?;
                        variants
                            .iter()
                            .map(|variant| match &variant.payload {
                                Payload::Unit => 0,
                                Payload::Tuple(types) => types.len(),
                                Payload::Record(fields) => fields.len(),
                            })
                            .sum()
                    }
                    DeclarationShape::Function { .. } => return Ok(false),
                };
                budget.reserve(count)?;
                let mut members: Vec<Type<'g>> = Vec::new();
                match &facts.shape {
                    DeclarationShape::Record { fields } => {
                        members.extend(fields.iter().map(|field| field.ty.clone()));
                    }
                    DeclarationShape::Enum { variants } => {
                        for variant in variants {
                            match &variant.payload {
                                Payload::Unit => {}
                                Payload::Tuple(types) => members.extend(types.iter().cloned()),
                                Payload::Record(fields) => {
                                    members.extend(fields.iter().map(|field| field.ty.clone()));
                                }
                            }
                        }
                    }
                    DeclarationShape::Function { .. } => return Ok(false),
                }
                for member in &members {
                    budget.step(1)?;
                    let Some(member) = resolve(member, arguments, budget)? else {
                        return Ok(false);
                    };
                    if !self.laid_out(&member, depth + 1, budget)? {
                        return Ok(false);
                    }
                }
                true
            }
            TypeTerm::Tuple(_)
            | TypeTerm::Parameter { .. }
            | TypeTerm::Variant { .. }
            | TypeTerm::Callable { .. } => false,
        })
    }

    fn other_parameter(&self, ty: &Type<'g>, budget: &mut Budget) -> Work<Option<Shape>> {
        Ok(match ty.as_ref() {
            TypeTerm::Primitive(p)
                if matches!(
                    p.name(),
                    "bool" | "char" | "i8" | "u8" | "i16" | "u16" | "i32" | "u32" | "i64" | "u64"
                ) =>
            {
                Some(Shape::ScalarParameter)
            }
            TypeTerm::Reference {
                mutable: false,
                referent,
            } if matches!(referent.as_ref(), TypeTerm::Nominal { .. })
                && !self.is_text(referent, budget)?
                && (self.laid_out(ty, 0, budget)?
                    || self.owned_record(referent, 0, budget)?
                    || self.owned_enum(referent, 0, budget)?) =>
            {
                Some(Shape::ReferenceParameter)
            }
            TypeTerm::Nominal { .. } if self.owned_record(ty, 0, budget)? => {
                Some(Shape::ScalarParameter)
            }
            TypeTerm::Nominal { .. } | TypeTerm::Variant { .. }
                if self.owned_enum(ty, 0, budget)? =>
            {
                Some(Shape::ScalarParameter)
            }
            _ => None,
        })
    }

    fn other_result(&self, ty: &Type<'g>, budget: &mut Budget) -> Work<Option<Shape>> {
        Ok(match ty.as_ref() {
            TypeTerm::Primitive(p) if matches!(p.name(), "i32" | "bool") => {
                Some(Shape::ScalarResult)
            }
            TypeTerm::Nominal { .. }
                if !self.is_text(ty, budget)?
                    && self.list_element(ty, budget)?.is_none()
                    && (self.laid_out(ty, 0, budget)? || self.owned_record(ty, 0, budget)?) =>
            {
                Some(Shape::AggregateResult)
            }
            TypeTerm::Nominal { .. } | TypeTerm::Variant { .. }
                if self.owned_enum(ty, 0, budget)? =>
            {
                Some(Shape::AggregateResult)
            }
            _ => None,
        })
    }

    fn place_is_string(
        &self,
        slots: &mut Slots<'_, 'g>,
        node: NodeId,
        budget: &mut Budget,
    ) -> Work<bool> {
        Ok(slots
            .get(node, budget)?
            .is_some_and(|ty| match ty.as_ref() {
                TypeTerm::Primitive(p) => p.name() == "string",
                TypeTerm::Parameter { .. } => true,
                _ => false,
            }))
    }

    fn place_leaf_is_scalar(
        &self,
        slots: &mut Slots<'_, 'g>,
        place: &Place<'_>,
        budget: &mut Budget,
    ) -> Work<bool> {
        let Some(root) = slots.get(place.root.node, budget)? else {
            return Ok(false);
        };
        let Some(leaf) = self.field_leaf_type(root, place.path.steps(), budget)? else {
            return Ok(false);
        };
        Ok(matches!(
            leaf.as_ref(),
            TypeTerm::Primitive(p) if p.name() == "i32" || p.name() == "bool"
        ))
    }

    fn install_admitted_record(
        &self,
        slots: &mut Slots<'_, 'g>,
        target: &Place<'_>,
        incoming: &Place<'_>,
        budget: &mut Budget,
    ) -> Work<bool> {
        let Some(root) = slots.get(target.root.node, budget)? else {
            return Ok(false);
        };
        let Some(leaf) = self.field_leaf_type(root, target.path.steps(), budget)? else {
            return Ok(false);
        };
        let Some(incoming_ty) = slots.get(incoming.root.node, budget)? else {
            return Ok(false);
        };
        if leaf != *incoming_ty {
            return Ok(false);
        }
        if self.scalar_record(&leaf, 0, budget)? {
            return Ok(true);
        }
        if !self.owned_record(&leaf, 0, budget)? {
            return Ok(false);
        }
        if target.path.is_root() {
            return Ok(true);
        }
        Ok(self.owned_record(root, 0, budget)? || self.owned_enum(root, 0, budget)?)
    }

    fn install_admitted_enum(
        &self,
        slots: &mut Slots<'_, 'g>,
        target: &Place<'_>,
        incoming: &Place<'_>,
        budget: &mut Budget,
    ) -> Work<bool> {
        let Some(root) = slots.get(target.root.node, budget)? else {
            return Ok(false);
        };
        let Some(leaf) = self.field_leaf_type(root, target.path.steps(), budget)? else {
            return Ok(false);
        };
        let Some(incoming_ty) = slots.get(incoming.root.node, budget)? else {
            return Ok(false);
        };
        if leaf != *incoming_ty {
            return Ok(false);
        }
        if self.admitted_enum(&leaf, 0, budget)? {
            return Ok(true);
        }
        if !self.owned_enum(&leaf, 0, budget)? {
            return Ok(false);
        }
        if target.path.is_root() {
            return Ok(true);
        }
        Ok(self.owned_record(root, 0, budget)? || self.owned_enum(root, 0, budget)?)
    }

    fn member_place_is_string(
        &self,
        slots: &mut Slots<'_, 'g>,
        place: &Place<'_>,
        budget: &mut Budget,
    ) -> Work<bool> {
        if place.path.is_root() {
            return Ok(false);
        }
        let Some(root) = slots.get(place.root.node, budget)? else {
            return Ok(false);
        };
        if !(self.owned_record(root, 0, budget)? || self.owned_enum(root, 0, budget)?) {
            return Ok(false);
        }
        let Some(leaf) = self.field_leaf_type(root, place.path.steps(), budget)? else {
            return Ok(false);
        };
        Ok(matches!(leaf.as_ref(), TypeTerm::Primitive(p) if p.name() == "string"))
    }

    fn install_admitted_text(
        &self,
        slots: &mut Slots<'_, 'g>,
        target: &Place<'_>,
        incoming: &Place<'_>,
        budget: &mut Budget,
    ) -> Work<bool> {
        if target.path.is_root() {
            return Ok(false);
        }
        let Some(root) = slots.get(target.root.node, budget)? else {
            return Ok(false);
        };
        if !(self.owned_record(root, 0, budget)? || self.owned_enum(root, 0, budget)?) {
            return Ok(false);
        }
        let Some(leaf) = self.field_leaf_type(root, target.path.steps(), budget)? else {
            return Ok(false);
        };
        let Some(incoming_ty) = slots.get(incoming.root.node, budget)? else {
            return Ok(false);
        };
        Ok(leaf == *incoming_ty
            && matches!(leaf.as_ref(), TypeTerm::Primitive(p) if p.name() == "string"))
    }

    fn field_leaf_type(
        &self,
        start: &Type<'g>,
        steps: &[Projection<'g>],
        budget: &mut Budget,
    ) -> Work<Option<Type<'g>>> {
        let mut current = start.clone();
        for step in steps {
            budget.step(1)?;
            let TypeTerm::Nominal { declaration, .. } = (match current.as_ref() {
                TypeTerm::Variant { parent, .. } => parent.as_ref(),
                other => other,
            }) else {
                return Ok(None);
            };
            let Some(facts) = self
                .typed
                .inventory()
                .type_facts()
                .declarations
                .get(declaration)
            else {
                return Ok(None);
            };
            match step {
                Projection::Field(field) => {
                    let DeclarationShape::Record { fields } = &facts.shape else {
                        return Ok(None);
                    };
                    let Some(member) = fields
                        .iter()
                        .find(|member| member.declaration.id == field.id)
                    else {
                        return Ok(None);
                    };
                    current = member.ty.clone();
                }
                Projection::VariantPayload { variant, index } => {
                    let Some(variants) = crate::analysis::typed::enum_variant_facts(
                        self.typed.inventory(),
                        &current,
                        budget,
                    )?
                    else {
                        return Ok(None);
                    };
                    let Some(found) = variants
                        .iter()
                        .find(|entry| entry.declaration.id == **variant)
                    else {
                        return Ok(None);
                    };
                    let Some(next) = (match &found.payload {
                        Payload::Tuple(types) => types.get(*index).cloned(),
                        Payload::Record(members) => {
                            members.get(*index).map(|member| member.ty.clone())
                        }
                        Payload::Unit => None,
                    }) else {
                        return Ok(None);
                    };
                    current = next;
                }
                _ => return Ok(None),
            };
        }
        Ok(Some(current))
    }

    fn deref_admitted_scalar_field(
        &self,
        slots: &mut Slots<'_, 'g>,
        from: &Place<'_>,
        path: &PlaceSteps<'_>,
        budget: &mut Budget,
    ) -> Work<bool> {
        let Some(root) = slots.get(from.root.node, budget)? else {
            return Ok(false);
        };
        let TypeTerm::Reference {
            mutable: false,
            referent,
        } = root.as_ref()
        else {
            return Ok(false);
        };
        let Some(leaf) = self.field_leaf_type(referent, path.steps(), budget)? else {
            return Ok(false);
        };
        Ok(matches!(
            leaf.as_ref(),
            TypeTerm::Primitive(p) if p.name() == "i32" || p.name() == "bool"
        ) || super::super::typed::record_copies_out_of_reference(self.typed, &leaf, budget)?
            || self.admitted_enum(&leaf, 0, budget)?)
    }

    fn scalar_record(&self, ty: &Type<'g>, depth: usize, budget: &mut Budget) -> Work<bool> {
        super::super::typed::scalar_record(self.typed, ty, depth, budget)
    }

    fn admitted_enum(&self, ty: &Type<'g>, depth: usize, budget: &mut Budget) -> Work<bool> {
        super::super::typed::admitted_enum(self.typed, ty, depth, budget)
    }

    fn owned_record(&self, ty: &Type<'g>, depth: usize, budget: &mut Budget) -> Work<bool> {
        super::super::typed::owned_record(self.typed, ty, depth, budget)
    }

    fn owned_enum(&self, ty: &Type<'g>, depth: usize, budget: &mut Budget) -> Work<bool> {
        super::super::typed::owned_enum(self.typed, ty, depth, budget)
    }

    fn needs_drop(&self, ty: &Type<'g>, depth: usize, budget: &mut Budget) -> Work<bool> {
        super::super::typed::needs_drop(self.typed, ty, depth, budget)
    }

    fn place_is_admitted_record(
        &self,
        slots: &mut Slots<'_, 'g>,
        node: NodeId,
        budget: &mut Budget,
    ) -> Work<bool> {
        Ok(slots
            .get(node, budget)?
            .is_some_and(|ty| matches!(self.owned_record(ty, 0, budget), Ok(true))))
    }

    fn place_leaf_is_admitted_enum(
        &self,
        slots: &mut Slots<'_, 'g>,
        place: &Place<'_>,
        budget: &mut Budget,
    ) -> Work<bool> {
        let Some(root) = slots.get(place.root.node, budget)? else {
            return Ok(false);
        };
        let Some(leaf) = self.field_leaf_type(root, place.path.steps(), budget)? else {
            return Ok(false);
        };
        self.owned_enum(&leaf, 0, budget)
    }

    fn place_leaf_is_owned_enum(
        &self,
        slots: &mut Slots<'_, 'g>,
        place: &Place<'_>,
        budget: &mut Budget,
    ) -> Work<bool> {
        let Some(root) = slots.get(place.root.node, budget)? else {
            return Ok(false);
        };
        let Some(leaf) = self.field_leaf_type(root, place.path.steps(), budget)? else {
            return Ok(false);
        };
        Ok(self.owned_enum(&leaf, 0, budget)? && self.needs_drop(&leaf, 0, budget)?)
    }

    fn place_is_admitted_member(
        &self,
        slots: &mut Slots<'_, 'g>,
        place: &Place<'_>,
        budget: &mut Budget,
    ) -> Work<bool> {
        let Some(root) = slots.get(place.root.node, budget)? else {
            return Ok(false);
        };
        if !(self.owned_record(root, 0, budget)? || self.owned_enum(root, 0, budget)?) {
            return Ok(false);
        }
        Ok(self
            .field_leaf_type(root, place.path.steps(), budget)?
            .is_some())
    }

    fn test_variant_operand_is_enum(
        &self,
        slots: &mut Slots<'_, 'g>,
        node: NodeId,
        path: &PlaceSteps<'_>,
        budget: &mut Budget,
    ) -> Work<bool> {
        let Some(ty) = slots.get(node, budget)? else {
            return Ok(false);
        };
        if !path.is_root() {
            let TypeTerm::Reference {
                mutable: false,
                referent,
            } = ty.as_ref()
            else {
                return Ok(false);
            };
            let Some(leaf) = self.field_leaf_type(referent, path.steps(), budget)? else {
                return Ok(false);
            };
            return self.owned_enum(&leaf, 0, budget);
        }
        Ok(match ty.as_ref() {
            TypeTerm::Reference {
                mutable: false,
                referent,
            } => self.owned_enum(referent, 0, budget)?,
            TypeTerm::Nominal { declaration, .. } => declaration.kind == DeclarationKind::Enum,
            TypeTerm::Variant { parent, .. } => match parent.as_ref() {
                TypeTerm::Nominal { declaration, .. } => declaration.kind == DeclarationKind::Enum,
                _ => false,
            },
            _ => false,
        })
    }

    fn header(
        &self,
        id: &DeclarationId,
        budget: &mut Budget,
    ) -> Work<Option<&'a DeclarationFacts<'g>>> {
        if id.kind != DeclarationKind::Implementation {
            return Ok(self.functions.get(id, budget)?.copied());
        }
        let Some(implementation) = self.graph.implementation(id) else {
            return Ok(None);
        };
        let inventory = self.typed.inventory();
        let Some(family) = inventory.captured_family(&implementation.family) else {
            return Ok(None);
        };
        for candidate in &family.implementations {
            budget.step(1)?;
            if same_declaration(&candidate.source.declaration, id, budget)? {
                return Ok(Some(&candidate.header));
            }
        }
        Ok(None)
    }

    fn signature(
        &self,
        id: &DeclarationId,
        shapes: &mut Shapes,
        budget: &mut Budget,
    ) -> Work<bool> {
        let Some(facts) = self.header(id, budget)? else {
            return Ok(false);
        };
        let DeclarationShape::Function { parameters, result } = &facts.shape else {
            return Ok(false);
        };
        if !facts.binders.is_empty() {
            shapes.generic = true;
            return Ok(matches!(
                id.kind,
                DeclarationKind::Function | DeclarationKind::Implementation
            ) && self
                .typed
                .inventory()
                .headers()
                .get(id)
                .is_some_and(|header| header.requirements.is_empty()));
        }
        for parameter in parameters {
            budget.step(1)?;
            let shape = match parameter.ty.as_ref() {
                TypeTerm::Primitive(ty) if ty.name() == "string" => Shape::TextParameter,
                TypeTerm::Reference {
                    mutable: false,
                    referent,
                } if matches!(referent.as_ref(), TypeTerm::Primitive(ty) if ty.name() == "string") => {
                    Shape::TextViewParameter
                }
                TypeTerm::Reference {
                    mutable: true,
                    referent,
                } if matches!(referent.as_ref(), TypeTerm::Primitive(ty) if ty.name() == "string") => {
                    Shape::ExclusiveTextParameter
                }
                _ => match self.other_parameter(&parameter.ty, budget)? {
                    Some(shape) => shape,
                    None => return Ok(false),
                },
            };
            shapes.note(shape, budget)?;
        }
        budget.step(1)?;
        let shape = match result.as_ref() {
            TypeTerm::Primitive(ty) if ty.name() == "void" => Shape::VoidResult,
            TypeTerm::Primitive(ty) if ty.name() == "never" => Shape::NeverResult,
            _ => match self.other_result(result, budget)? {
                Some(shape) => shape,
                None => return Ok(false),
            },
        };
        shapes.note(shape, budget)?;
        Ok(true)
    }
}

impl<'a, 'g> Facts<'a, 'g> {
    fn instance(
        &self,
        id: &DeclarationId,
        arguments: &[Type<'g>],
        shapes: &mut Shapes,
        budget: &mut Budget,
    ) -> Work<bool> {
        let Some(facts) = self.header(id, budget)? else {
            return Ok(false);
        };
        let DeclarationShape::Function { parameters, result } = &facts.shape else {
            return Ok(false);
        };
        for parameter in parameters {
            budget.step(1)?;
            let resolved = resolve(&parameter.ty, arguments, budget)?;
            let shape = match resolved.as_deref() {
                Some(TypeTerm::Primitive(ty)) if ty.name() == "string" => Shape::TextParameter,
                Some(TypeTerm::Reference {
                    mutable: false,
                    referent,
                }) if matches!(referent.as_ref(), TypeTerm::Primitive(ty) if ty.name() == "string") => {
                    Shape::TextViewParameter
                }
                _ => {
                    let Some(resolved) = resolved else {
                        return Ok(false);
                    };
                    match self.other_parameter(&resolved, budget)? {
                        Some(shape) => shape,
                        None => return Ok(false),
                    }
                }
            };
            shapes.note(shape, budget)?;
        }
        budget.step(1)?;
        let resolved = resolve(result, arguments, budget)?;
        let shape = match resolved.as_deref() {
            Some(TypeTerm::Primitive(ty)) if ty.name() == "void" => Shape::VoidResult,
            Some(TypeTerm::Primitive(ty)) if ty.name() == "never" => Shape::NeverResult,
            _ => {
                let Some(resolved) = resolved else {
                    return Ok(false);
                };
                match self.other_result(&resolved, budget)? {
                    Some(shape) => shape,
                    None => return Ok(false),
                }
            }
        };
        shapes.note(shape, budget)?;
        Ok(true)
    }
}

#[derive(Debug, Default)]
pub(super) struct Shapes {
    found: BTreeSet<Shape>,
    pub(super) generic: bool,
}

impl Shapes {
    fn note(&mut self, shape: Shape, budget: &mut Budget) -> Work<()> {
        budget.step(1)?;
        if !self.found.contains(&shape) {
            budget.reserve(1)?;
            self.found.insert(shape);
        }
        Ok(())
    }

    pub(super) fn into_set(self) -> BTreeSet<Shape> {
        self.found
    }
}

pub(super) fn first_unadmitted<'g>(
    body: &CheckedBody<'_, 'g>,
    at_body: usize,
    mode: Mode,
    facts: &Facts<'_, 'g>,
    shapes: &mut Shapes,
    budget: &mut Budget,
) -> Work<Option<Site<'g>>> {
    if let BodyOwner::Declaration(id) = body.owner()
        && id.kind != DeclarationKind::Expectation
        && !facts.signature(id, shapes, budget)?
    {
        return Ok(Some(body.site()));
    }
    let mir = body.mir();
    budget.reserve(mir.blocks.len())?;
    let mut seen = vec![false; mir.blocks.len()];
    let mut slots = Slots::new(mir);
    budget.reserve(1)?;
    let mut pending = vec![mir.entry];
    while let Some(at) = pending.pop() {
        budget.step(1)?;
        let Some(block) = mir.blocks.get(at) else {
            return Ok(Some(body.site()));
        };
        if std::mem::replace(&mut seen[at], true) {
            continue;
        }
        if !operation(block, at_body, &mut slots, facts, shapes, budget)? {
            return Ok(Some(match &block.operation {
                Operation::BorrowStatic { literal, .. } => *literal,
                _ => block.site,
            }));
        }
        if matches!(block.operation, Operation::Panic { .. }) {
            continue;
        }
        match block.terminator.clone() {
            Terminator::Goto(next) => {
                shapes.note(Shape::Goto, budget)?;
                budget.reserve(1)?;
                pending.push(next);
            }
            Terminator::Return => shapes.note(Shape::Return, budget)?,
            Terminator::FinishStartup => shapes.note(Shape::FinishStartup, budget)?,
            Terminator::Branch { yes, no } => {
                if !matches!(block.operation, Operation::TestVariant { .. }) {
                    return Ok(Some(block.site));
                }
                shapes.note(Shape::Branch, budget)?;
                budget.reserve(2)?;
                pending.push(no);
                pending.push(yes);
            }
            Terminator::BranchOn { yes, no, test } => {
                if !plain(&test)
                    || !(facts.site_is_bool(at_body, block.site)
                        || facts.pattern_integer_literal(at_body, block.site)
                        || facts.pattern_bool_literal(at_body, block.site))
                {
                    return Ok(Some(block.site));
                }
                shapes.note(Shape::Branch, budget)?;
                budget.reserve(2)?;
                pending.push(no);
                pending.push(yes);
            }
            Terminator::FinishExpectation if mode == Mode::Tests => {
                shapes.note(Shape::FinishExpectation, budget)?
            }
            Terminator::FinishExpectation => return Ok(Some(block.site)),
        }
    }
    Ok(None)
}

pub(super) fn same_declaration(
    left: &DeclarationId,
    right: &DeclarationId,
    budget: &mut Budget,
) -> Work<bool> {
    keyed::charge_probes(&left.module, 1, budget)?;
    Ok(left == right)
}

fn type_width(ty: &TypeTerm<'_>) -> usize {
    let path = |declaration: &DeclarationId| declaration.module.path.len().saturating_add(1);
    match ty {
        TypeTerm::Primitive(_) => 1,
        TypeTerm::Parameter { declaration, .. } => path(declaration),
        TypeTerm::Reference { referent, .. } => type_width(referent).saturating_add(1),
        TypeTerm::Nominal {
            declaration,
            arguments,
        } => arguments.iter().fold(path(declaration), |sum, argument| {
            sum.saturating_add(type_width(argument))
        }),
        TypeTerm::Variant {
            parent,
            declaration,
        } => path(declaration).saturating_add(type_width(parent)),
        TypeTerm::Tuple(elements) => elements
            .iter()
            .fold(1, |sum, element| sum.saturating_add(type_width(element))),
        TypeTerm::Callable {
            parameters, result, ..
        } => parameters
            .iter()
            .fold(type_width(result), |sum, parameter| {
                sum.saturating_add(type_width(parameter))
            }),
    }
}

fn lowered_argument(ty: &Type<'_>) -> bool {
    let string = |ty: &TypeTerm<'_>| matches!(ty, TypeTerm::Primitive(p) if p.name() == "string");
    string(ty)
        || matches!(ty.as_ref(), TypeTerm::Reference { mutable: false, referent } if string(referent))
}

pub(in crate::analysis) fn resolve<'g>(
    ty: &Type<'g>,
    arguments: &[Type<'g>],
    budget: &mut Budget,
) -> Work<Option<Type<'g>>> {
    budget.step(1)?;
    Ok(Some(match ty.as_ref() {
        TypeTerm::Primitive(_) => ty.clone(),
        TypeTerm::Parameter { position, .. } => match arguments.get(*position) {
            Some(argument) => argument.clone(),
            None => return Ok(None),
        },
        TypeTerm::Reference { mutable, referent } => {
            let Some(referent) = resolve(referent, arguments, budget)? else {
                return Ok(None);
            };
            budget.reserve(1)?;
            std::sync::Arc::new(TypeTerm::Reference {
                mutable: *mutable,
                referent,
            })
        }
        TypeTerm::Nominal {
            declaration,
            arguments: inner,
        } => {
            let Some(inner) = resolve_all(inner, arguments, budget)? else {
                return Ok(None);
            };
            budget.reserve(1)?;
            std::sync::Arc::new(TypeTerm::Nominal {
                declaration,
                arguments: inner,
            })
        }
        TypeTerm::Tuple(elements) => {
            let Some(elements) = resolve_all(elements, arguments, budget)? else {
                return Ok(None);
            };
            budget.reserve(1)?;
            std::sync::Arc::new(TypeTerm::Tuple(elements))
        }
        TypeTerm::Variant { .. } | TypeTerm::Callable { .. } => return Ok(None),
    }))
}

pub(in crate::analysis) fn resolve_all<'g>(
    types: &[Type<'g>],
    arguments: &[Type<'g>],
    budget: &mut Budget,
) -> Work<Option<Vec<Type<'g>>>> {
    budget.reserve(types.len())?;
    let mut resolved = Vec::with_capacity(types.len());
    for ty in types {
        let Some(ty) = resolve(ty, arguments, budget)? else {
            return Ok(None);
        };
        resolved.push(ty);
    }
    Ok(Some(resolved))
}

pub(super) fn first_unadmitted_instance<'r, 'g>(
    bodies: &[(Node, CheckedBody<'r, 'g>)],
    starts: std::ops::Range<usize>,
    facts: &Facts<'_, 'g>,
    shapes: &mut Shapes,
    budget: &mut Budget,
) -> Work<Option<Site<'g>>> {
    budget.reserve(bodies.len())?;
    let mut index = keyed::PathMap::new();
    for (at, (_, body)) in bodies.iter().enumerate() {
        budget.step(1)?;
        if let BodyOwner::Declaration(id) = body.owner() {
            budget.reserve(1)?;
            index.insert(id, at, budget)?;
        }
    }
    budget.reserve(starts.len())?;
    let mut seen: Vec<(usize, Vec<Type<'g>>)> = starts.map(|start| (start, Vec::new())).collect();
    let mut next = 0;
    while next < seen.len() {
        budget.step(1)?;
        budget.reserve(seen[next].1.len())?;
        let (at, instance) = seen[next].clone();
        next += 1;
        let (_, body) = &bodies[at];
        for block in &body.mir().blocks {
            budget.step(1)?;
            let Operation::Call { callee, .. } = &block.operation else {
                continue;
            };
            let Some(call) = facts
                .expression(at, block.site)
                .and_then(|expression| expression.call.as_deref())
            else {
                return Ok(Some(block.site));
            };
            if facts.is_bridge(callee, budget)? {
                continue;
            }
            let published = if same_declaration(call.callee, callee, budget)? {
                Some(&call.substitution)
            } else {
                match &call.selection {
                    Some(selection)
                        if same_declaration(selection.implementation, callee, budget)? =>
                    {
                        Some(&selection.substitution)
                    }
                    _ => None,
                }
            };
            let arguments: Vec<Type<'g>> = match published {
                Some(published) => {
                    budget.reserve(published.len())?;
                    let mut arguments: Vec<Option<Type<'g>>> = vec![None; published.len()];
                    for entry in published {
                        let Some(argument) = resolve(&entry.argument, &instance, budget)?
                            .filter(lowered_argument)
                            .filter(|_| entry.position < arguments.len())
                        else {
                            return Ok(Some(block.site));
                        };
                        arguments[entry.position] = Some(argument);
                    }
                    budget.reserve(arguments.len())?;
                    let Some(arguments) = arguments.into_iter().collect::<Option<Vec<_>>>() else {
                        return Ok(Some(block.site));
                    };
                    arguments
                }
                None => {
                    let Some(arguments) =
                        facts.derive(callee, call, at, block.site.module, &instance, budget)?
                    else {
                        return Ok(Some(block.site));
                    };
                    arguments
                }
            };
            let Some(&target) = index.get(callee, budget)? else {
                return Ok(Some(block.site));
            };
            if !arguments.is_empty() {
                shapes.note(Shape::GenericCall, budget)?;
            }
            let width: usize = arguments.iter().map(|ty| type_width(ty)).sum();
            budget.step(seen.len().saturating_mul(width.max(1)))?;
            if seen
                .iter()
                .any(|(at, known)| *at == target && *known == arguments)
            {
                continue;
            }
            if !arguments.is_empty() && !facts.instance(callee, &arguments, shapes, budget)? {
                return Ok(Some(block.site));
            }
            budget.reserve(1)?;
            seen.push((target, arguments));
        }
    }
    Ok(None)
}

fn unify<'g>(
    term: &Type<'g>,
    actual: &Type<'g>,
    found: &mut [Option<Type<'g>>],
    budget: &mut Budget,
) -> Work<bool> {
    budget.step(1)?;
    Ok(match (term.as_ref(), actual.as_ref()) {
        (TypeTerm::Parameter { position, .. }, _) => match found.get_mut(*position) {
            Some(Some(known)) => {
                budget.step(type_width(actual))?;
                known == actual
            }
            Some(slot) => {
                *slot = Some(actual.clone());
                true
            }
            None => false,
        },
        (TypeTerm::Primitive(left), TypeTerm::Primitive(right)) => left == right,
        (
            TypeTerm::Reference {
                mutable: left_mutable,
                referent: left,
            },
            TypeTerm::Reference {
                mutable: right_mutable,
                referent: right,
            },
        ) => left_mutable == right_mutable && unify(left, right, found, budget)?,
        (
            TypeTerm::Nominal {
                declaration: left_declaration,
                arguments: left,
            },
            TypeTerm::Nominal {
                declaration: right_declaration,
                arguments: right,
            },
        ) => {
            if !same_declaration(left_declaration, right_declaration, budget)?
                || left.len() != right.len()
            {
                return Ok(false);
            }
            for (left, right) in left.iter().zip(right) {
                if !unify(left, right, found, budget)? {
                    return Ok(false);
                }
            }
            true
        }
        _ => false,
    })
}

struct Slots<'m, 'g> {
    mir: &'m Mir<'g>,
    index: Option<SlotIndex<'m, 'g>>,
}

impl<'m, 'g> Slots<'m, 'g> {
    fn new(mir: &'m Mir<'g>) -> Self {
        Self { mir, index: None }
    }

    fn get(&mut self, node: NodeId, budget: &mut Budget) -> Work<Option<&'m Type<'g>>> {
        let index = match &mut self.index {
            Some(index) => index,
            empty => {
                budget.reserve(self.mir.slot_type_count())?;
                empty.insert(self.mir.slot_index())
            }
        };
        budget.step(1)?;
        Ok(index.get(node))
    }
}

fn plain(place: &Place<'_>) -> bool {
    place.path.is_root()
}

fn plain_or_field(place: &Place<'_>) -> bool {
    place
        .path
        .steps()
        .iter()
        .all(|step| matches!(step, Projection::Field(_)))
}

fn bool_primitive(ty: &Type<'_>) -> bool {
    matches!(ty.as_ref(), TypeTerm::Primitive(ty) if ty.name() == "bool")
}

fn operation<'g>(
    block: &Block<'g>,
    body: usize,
    slots: &mut Slots<'_, 'g>,
    facts: &Facts<'_, 'g>,
    shapes: &mut Shapes,
    budget: &mut Budget,
) -> Work<bool> {
    let site = block.site;
    let shape = match &block.operation {
        Operation::None => Some(Shape::Nothing),
        Operation::Initialize(place) => {
            if !plain(place) {
                if facts.place_is_admitted_member(slots, place, budget)? {
                    if facts.integer_literal(body, site)
                        || facts.pattern_integer_literal(body, site)
                    {
                        Some(Shape::InitializeInteger)
                    } else if facts.bool_literal(body, site) {
                        Some(Shape::InitializeBoolean)
                    } else if facts.string_literal(body, site) {
                        Some(Shape::InitializeText)
                    } else {
                        Some(Shape::Nothing)
                    }
                } else {
                    None
                }
            } else if facts.string_literal(body, site) {
                Some(Shape::InitializeText)
            } else if facts.integer_literal(body, site) || facts.pattern_integer_literal(body, site)
            {
                Some(Shape::InitializeInteger)
            } else if facts.place_is_admitted_record(slots, place.root.node, budget)?
                || facts.place_leaf_is_admitted_enum(slots, place, budget)?
            {
                Some(Shape::Nothing)
            } else {
                facts
                    .bool_literal(body, site)
                    .then_some(Shape::InitializeBoolean)
            }
        }
        Operation::TestVariant { operand, path, .. } => {
            if plain(operand)
                && facts.test_variant_operand_is_enum(slots, operand.root.node, path, budget)?
            {
                Some(Shape::TestVariant)
            } else {
                None
            }
        }
        Operation::ConstructVariant { into, .. } => {
            if (plain_or_field(into) || facts.place_is_admitted_member(slots, into, budget)?)
                && facts.place_leaf_is_admitted_enum(slots, into, budget)?
            {
                Some(Shape::ConstructVariant)
            } else {
                None
            }
        }
        Operation::TakeOptionPayload { operand, into } => {
            (plain(operand) && plain(into)).then_some(Shape::TakePayload)
        }
        Operation::TakeVariantPayload { operand, into, .. } => (plain(operand)
            && into.iter().all(|(_, place)| plain(place)))
        .then_some(Shape::TakePayload),
        Operation::TakeResultSuccess { operand, into } => {
            (plain(operand) && into.as_ref().is_none_or(plain)).then_some(Shape::TakePayload)
        }
        Operation::Export(place) => plain(place).then_some(Shape::Export),
        Operation::BorrowStatic { holder, literal } => {
            if plain(holder) && facts.string_literal(body, *literal) {
                Some(Shape::BorrowStaticText)
            } else {
                None
            }
        }
        Operation::Borrow {
            source,
            holder,
            exclusive: false,
        } => (plain(source) && plain(holder)).then_some(Shape::BorrowShared),
        Operation::Borrow {
            source,
            holder,
            exclusive: true,
        } => (plain(source) && plain(holder)).then_some(Shape::BorrowExclusive),
        Operation::Reborrow {
            parent,
            holder,
            exclusive: true,
        } => (plain(parent) && plain(holder)).then_some(Shape::ReborrowExclusive),
        Operation::AppendText { target, text } => {
            (plain(target) && plain(text)).then_some(Shape::AppendText)
        }
        Operation::Copy {
            from,
            into: Some(into),
        } => (plain_or_field(from)
            && (plain_or_field(into) || facts.place_is_admitted_member(slots, into, budget)?))
        .then_some(Shape::CopyInto),
        Operation::Copy { from, into: None } => plain_or_field(from).then_some(Shape::Observe),
        Operation::Dereference { from, path, into } => {
            if into.as_ref().is_none_or(plain_or_field)
                && !path.steps().is_empty()
                && facts.deref_admitted_scalar_field(slots, from, path, budget)?
            {
                Some(Shape::DerefScalarField)
            } else {
                None
            }
        }
        Operation::Move {
            from,
            into: Some(into),
        } => (plain_or_field(from)
            && (plain_or_field(into) || facts.place_is_admitted_member(slots, into, budget)?))
        .then_some(Shape::MoveInto),
        Operation::CheckedI32Add { left, right, into } => (plain_or_field(left)
            && plain_or_field(right)
            && (plain_or_field(into) || facts.place_is_admitted_member(slots, into, budget)?))
        .then_some(Shape::CheckedAddI32),
        Operation::CheckedI32Mul { left, right, into } => (plain_or_field(left)
            && plain_or_field(right)
            && (plain_or_field(into) || facts.place_is_admitted_member(slots, into, budget)?))
        .then_some(Shape::CheckedMulI32),
        Operation::CheckedI32Multiply { left, into, .. } => (plain_or_field(left)
            && (plain_or_field(into) || facts.place_is_admitted_member(slots, into, budget)?))
        .then_some(Shape::CheckedMulI32),
        Operation::CheckedI32Sub { left, right, into } => (plain_or_field(left)
            && plain_or_field(right)
            && (plain_or_field(into) || facts.place_is_admitted_member(slots, into, budget)?))
        .then_some(Shape::CheckedSubI32),
        Operation::CheckedI32Div { left, right, into } => (plain_or_field(left)
            && plain_or_field(right)
            && (plain_or_field(into) || facts.place_is_admitted_member(slots, into, budget)?))
        .then_some(Shape::CheckedDivI32),
        Operation::CheckedI32Rem { left, right, into } => (plain_or_field(left)
            && plain_or_field(right)
            && (plain_or_field(into) || facts.place_is_admitted_member(slots, into, budget)?))
        .then_some(Shape::CheckedRemI32),
        Operation::NegateI32 { operand, into } => (plain(operand)
            && (plain_or_field(into) || facts.place_is_admitted_member(slots, into, budget)?))
        .then_some(Shape::NegateI32),
        Operation::NotBool { operand, into } => {
            (plain(operand) && plain(into)).then_some(Shape::NotBool)
        }
        Operation::Install { target, incoming } => {
            if plain_or_field(target) && plain(incoming) {
                if facts.place_leaf_is_scalar(slots, target, budget)? {
                    Some(Shape::InstallScalar)
                } else if facts.install_admitted_record(slots, target, incoming, budget)? {
                    Some(Shape::InstallRecord)
                } else if facts.install_admitted_enum(slots, target, incoming, budget)? {
                    Some(Shape::InstallEnum)
                } else if facts.install_admitted_text(slots, target, incoming, budget)? {
                    Some(Shape::InstallText)
                } else {
                    None
                }
            } else {
                None
            }
        }
        Operation::EqualI32 { left, right, into }
        | Operation::NotEqualI32 { left, right, into }
        | Operation::LessI32 { left, right, into }
        | Operation::LessEqI32 { left, right, into }
        | Operation::GreaterI32 { left, right, into }
        | Operation::GreaterEqI32 { left, right, into } => (plain_or_field(left)
            && plain_or_field(right)
            && (plain_or_field(into) || facts.place_is_admitted_member(slots, into, budget)?))
        .then_some(Shape::EqualI32),
        Operation::Call { .. } => facts.plain_call(body, site).then_some(Shape::Call),
        Operation::WriteLine { text } => plain(text).then_some(Shape::WriteLine),
        Operation::Panic { message } => plain(message).then_some(Shape::Panic),
        Operation::Cleanup(actions) => {
            for action in actions {
                budget.step(1)?;
                let Some(shape) = cleanup(action, slots, facts, budget)? else {
                    return Ok(false);
                };
                shapes.note(shape, budget)?;
            }
            Some(Shape::Cleanup)
        }
        Operation::Reborrow {
            exclusive: false, ..
        }
        | Operation::Move { into: None, .. }
        | Operation::CommitListText { .. }
        | Operation::CommitListRecordText { .. }
        | Operation::CommitListI32 { .. }
        | Operation::OpenOwnedListI32 { .. }
        | Operation::AdvanceOwnedListI32 { .. }
        | Operation::OpenOwnedListText { .. }
        | Operation::AdvanceOwnedListText { .. }
        | Operation::OpenOwnedListOptionText { .. }
        | Operation::AdvanceOwnedListOptionText { .. }
        | Operation::OpenOwnedListRecordText { .. }
        | Operation::AdvanceOwnedListRecordText { .. }
        | Operation::ReadListI32 { .. }
        | Operation::LookupListElement { .. }
        | Operation::EqualI32Literal { .. }
        | Operation::FormatI32Template { .. }
        | Operation::CopyReferent { .. }
        | Operation::BindBorrowedMember { .. }
        | Operation::FormClosure { .. }
        | Operation::FormScopedValueArrow { .. }
        | Operation::StageScopedValue { .. }
        | Operation::FormClosurePair { .. }
        | Operation::CopyClosure { .. }
        | Operation::CallCallableTransfer { .. }
        | Operation::CallListArrows { .. }
        | Operation::ScopedJoin(_)
        | Operation::CallScalarCopy { .. }
        | Operation::DisposeText { .. }
        | Operation::CallScalarDispose { .. }
        | Operation::CallBorrowingRecord { .. }
        | Operation::CallExclusiveView { .. }
        | Operation::CallIntoTemporary { .. }
        | Operation::InvokeClosurePair { .. }
        | Operation::InvokeDeclaredOnce { .. }
        | Operation::InvokeDeclaredShared { .. }
        | Operation::InvokeReadOnlyClosurePair { .. }
        | Operation::InvokeMutableI32Cell { .. }
        | Operation::CallRetaining { .. }
        | Operation::CallRetainingNoInput { .. }
        | Operation::CallRetainingPair { .. }
        | Operation::CallRetainingWithBool { .. }
        | Operation::CallRetainingWithOptionBool { .. }
        | Operation::CopyOptionPayload { .. }
        | Operation::EndEmptyOption(_)
        | Operation::ConstructResultError { .. }
        | Operation::ForwardResultFailure { .. }
        | Operation::DropResultFailure { .. }
        | Operation::WrapResultFailure { .. }
        | Operation::Dispose { .. }
        | Operation::EndDescriptor { .. }
        | Operation::CopyThrough { .. }
        | Operation::InstallThrough { .. }
        | Operation::InstallThroughTwoHop { .. }
        | Operation::DropCapture { .. } => None,
        Operation::Drop(place) => {
            let text = (plain(place) && facts.place_is_string(slots, place.root.node, budget)?)
                || (!plain(place) && facts.member_place_is_string(slots, place, budget)?);
            if text {
                Some(Shape::DropText)
            } else if facts.place_leaf_is_owned_enum(slots, place, budget)? {
                Some(Shape::DropEnum)
            } else {
                None
            }
        }
    };
    match shape {
        Some(shape) => {
            shapes.note(shape, budget)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

fn cleanup<'g>(
    action: &Cleanup<'g>,
    slots: &mut Slots<'_, 'g>,
    facts: &Facts<'_, 'g>,
    budget: &mut Budget,
) -> Work<Option<Shape>> {
    Ok(match action {
        Cleanup::EndStorage(_) => Some(Shape::EndStorage),
        Cleanup::Drop(place) => {
            let text = (plain(place) && facts.place_is_string(slots, place.root.node, budget)?)
                || (!plain(place) && facts.member_place_is_string(slots, place, budget)?);
            if text {
                Some(Shape::DropText)
            } else if facts.place_leaf_is_owned_enum(slots, place, budget)? {
                Some(Shape::DropEnum)
            } else {
                None
            }
        }
        Cleanup::DisposeListText { operand, .. } => {
            plain(operand).then_some(Shape::DisposeListText)
        }
        Cleanup::DisposeList {
            operand,
            element: ElementDisposal::Owner(owner),
            ..
        } => {
            let direct =
                operand.path.is_root() || matches!(operand.path.steps(), [Projection::Field(_)]);
            match facts.typed.bytes_role() {
                Some(role) if direct && same_declaration(&role.id, owner, budget)? => {
                    Some(Shape::DisposeListBytes)
                }
                _ => None,
            }
        }
        Cleanup::DropFreshResultError { .. }
        | Cleanup::DropOptionPayload { .. }
        | Cleanup::DropCapture { .. }
        | Cleanup::ConsumeCallableTransfer { .. }
        | Cleanup::InvokeDisposer { .. }
        | Cleanup::ReleaseGuard { .. }
        | Cleanup::DisposeListI32 { .. }
        | Cleanup::DisposeOwnedListIterI32 { .. }
        | Cleanup::DisposeOwnedListIterText { .. }
        | Cleanup::DropYieldedOptionText { .. }
        | Cleanup::DisposeListOptionText { .. }
        | Cleanup::DisposeOwnedListIterOptionText { .. }
        | Cleanup::DisposeOwnedListIterRecordText { .. }
        | Cleanup::DeferDisposerFields { .. } => None,
    })
}
