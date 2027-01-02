use super::*;
use crate::analysis::declarations::FieldClass;
use crate::analysis::ordinary;
use crate::analysis::scalars::data::{
    Access, Construction, Constructor, DataExpression, PathProjection, Pattern, PatternBinder,
    PatternFacts, PatternProjection, PlacePath,
};
use crate::analysis::scalars::generics::{
    GoalJudgment, GoalState,
    callables::{ArrowFacts, CaptureFact, CaptureForm, InvocationFacts},
};
use crate::analysis::scalars::{
    BooleanSet, CallFacts, ErrorConstruction, ExpressionFacts, Flow, LiteralValue,
    Place as TypedPlace, Propagation, PropagationTarget,
};
use crate::analysis::typed::{
    CollectionOperation, CollectionStorage, ErrorOperation, NativeOwnershipAction,
    NativeOwnershipProvider, NativeRepresentationKind, OptionRole, OwnershipCoverage,
    OwnershipRule, Primitive, PrimitiveCoverage, PrimitiveOperation, PrimitiveRole, ResultRole,
};
use crate::analysis::{MemberType, Payload, retained_record_candidate};
use crate::loader::{Intrinsic, Origin};
use crate::parser::NodeKind;
use std::sync::Arc;

mod bindings;
pub(super) use bindings::{Bindings, TupleBinding};
mod callables;
mod calls;
mod guards;
pub(super) use callables::CallableEvidence;
pub(super) use guards::AdmittedGuard;
mod i32_arithmetic;
mod interpolation;
mod iteration;
mod list_arrows;
mod list_get;
mod list_literal;
mod list_source;
mod match_expression;
mod option_calls;
mod patterns;
mod program;
mod propagation;
mod slots;
pub(super) use iteration::Disposals;
pub(super) use program::Program;
pub(super) use slots::Slots;
mod types;
pub(super) use types::TypeQueries;
mod scoped_result;
pub(super) use scoped_result::lower_fresh_scoped_children;
mod reference_results;
pub(super) use list_arrows::{ArrowBody, ListArrowPair, reached_exclusive_pair};
pub(super) use reference_results::{check_scoped_reference_results, lower_reference_child};

enum PropagatingCallOutput<'a, 'g> {
    Value(&'a Type<'g>),
    TextPair(&'a Type<'g>),
    CheckedPipeCarrier { primitive_arguments_checked: bool },
}

#[derive(Clone, Copy)]
enum ExpressionProof<'t, 'g> {
    CallCarrier(&'t Type<'g>),
    NestedTupleParent(&'t PlacePath<'g>),
    NestedTupleSource(Slot),
    NarrowVariantSource(Slot),
    NamedNestedTupleLeaf,
    NestedRecordConstruction,
    UnloweredRebuildRead(Slot),
    NamedRecordRebuild,
    PatternRecord {
        constructor: NodeId,
        returning: Pc,
        depth: usize,
    },
    NestedRecordFieldTemporary(ProjectedTemporary),
}

struct PropagatingValueCall<'a, 'g> {
    node: NodeId,
    call: &'a CallFacts<'g>,
    result: &'a Type<'g>,
    discard_needs_cleanup: bool,
    arguments: PropagatingArguments,
}

struct PropagatingArguments {
    continuing: Vec<PropagatingArgument>,
    terminal_failure: Option<PropagatingArgument>,
    can_return: bool,
    pipe_formal: Option<usize>,
    returning: Pc,
}

fn argument_staging_order(
    arguments: &[NodeId],
    pipe_formal: Option<usize>,
) -> impl DoubleEndedIterator<Item = (usize, NodeId)> + ExactSizeIterator + Clone {
    (0..arguments.len()).map(move |position| {
        let formal = match pipe_formal {
            Some(pipe) if position == 0 => pipe,
            Some(pipe) if position <= pipe => position - 1,
            _ => position,
        };
        (formal, arguments[formal])
    })
}

#[derive(Clone, Copy)]
struct PropagatingArgument {
    evaluation_position: usize,
    root: NodeId,
    can_return: bool,
}

enum OptionPayload<'t, 'g> {
    Bool,
    Text(&'t Type<'g>),
    Reference { ty: &'t Type<'g>, exclusive: bool },
}

#[derive(Clone, Copy)]
enum OptionTakeSource<'a, 'g> {
    Move(Slot),
    ReadReferenceCarrier(NodeId, Slot),
    RelayCall(option_calls::OptionRelayCall<'a, 'g>),
    Constructor,
    Factory,
    PipeStep,
}

#[derive(Clone, Copy)]
struct CheckedPropagation<'a, 'g> {
    facts: &'a ExpressionFacts<'g>,
    exit: &'a Propagation<'g>,
    wrap: Option<&'a ErrorConstruction<'g>>,
    fresh: Option<&'a ErrorConstruction<'g>>,
    piped: bool,
    source: NodeId,
    operand: &'a Type<'g>,
    wrapper: Option<&'g DeclarationId>,
    option_take: Option<(&'a Type<'g>, OptionTakeSource<'a, 'g>)>,
    result_text: Option<&'a Type<'g>>,
}

#[derive(Clone, Copy)]
pub(super) struct ForwardingStatement {
    pub(super) call: NodeId,
    pub(super) prefix: usize,
}

#[derive(Clone, Copy)]
pub(super) struct ListDeliveryLoop {
    pub(super) node: NodeId,
    pub(super) test: NodeId,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct RetainingGateValues([bool; 2]);

impl Default for RetainingGateValues {
    fn default() -> Self {
        Self([true; 2])
    }
}

impl RetainingGateValues {
    pub(super) fn any(self) -> bool {
        self.0 != [false; 2]
    }
}

#[derive(Default)]
pub(super) struct ForwardingDelivery<'g> {
    pub(super) statement: Option<ForwardingStatement>,
    pub(super) retaining_gate: Option<&'g DeclarationId>,
    pub(super) retaining_gate_values: RetainingGateValues,
    pub(super) list_delivery_loop: Option<ListDeliveryLoop>,
}

impl<'g> ForwardingDelivery<'g> {
    pub(super) fn refine_retaining_gate(
        &mut self,
        module: &Module,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        value: bool,
    ) {
        if let Some(gate) = self.retaining_gate
            && matches!(
                module.syntax.nodes[node].kind,
                NodeKind::ValueReference | NodeKind::Group
            )
            && facts.access == Access::Owned
            && facts.place == TypedPlace::ReadOnly
            && facts.refinement.is_none()
            && facts
                .path
                .as_ref()
                .is_some_and(|path| std::ptr::eq(path.root, gate) && path.projections.is_empty())
        {
            self.retaining_gate_values.0[usize::from(!value)] = false;
        }
    }
}

fn flows_normally(flow: &Flow) -> bool {
    flow.normal
        && !flow.pending
        && !flow.returns
        && flow.breaks.is_empty()
        && flow.continues.is_empty()
}

fn owns_text(ty: &TypeTerm<'_>) -> bool {
    matches!(ty, TypeTerm::Primitive(p) if p.name() == "string")
}

enum RebuildBase<'g> {
    Temporary,
    Copy,
    InPlace { place: Slot, path: PlacePath<'g> },
}

struct RebuildPlan<'g> {
    kind: RebuildBase<'g>,
    admitted: bool,
}

fn primitive_reference(ty: &TypeTerm<'_>) -> bool {
    matches!(ty, TypeTerm::Reference { referent, .. } if matches!(referent.as_ref(), TypeTerm::Primitive(_)))
}

fn shared_record_reference(ty: &TypeTerm<'_>) -> bool {
    matches!(ty, TypeTerm::Reference { mutable: false, referent }
        if matches!(referent.as_ref(), TypeTerm::Nominal { .. }))
}

fn exclusive_i32_reference(ty: &TypeTerm<'_>) -> bool {
    matches!(ty, TypeTerm::Reference { mutable: true, referent }
        if matches!(referent.as_ref(), TypeTerm::Primitive(p) if p.name() == "i32"))
}

fn shared_primitive_reference(ty: &TypeTerm<'_>) -> bool {
    matches!(ty, TypeTerm::Reference { mutable: false, .. }) && primitive_reference(ty)
}

fn callable_field(ty: &TypeTerm<'_>) -> Option<CallableField> {
    match ty {
        TypeTerm::Primitive(p) if p.name() == "string" => Some(CallableField::OwnedString),
        TypeTerm::Primitive(p) if p.name() != "void" => {
            Some(CallableField::OwnedPrimitive(p.name()))
        }
        TypeTerm::Reference {
            mutable: false,
            referent,
        } => match referent.as_ref() {
            TypeTerm::Primitive(p) if p.name() != "void" => {
                Some(CallableField::SharedPrimitive(p.name()))
            }
            _ => None,
        },
        TypeTerm::Reference {
            mutable: true,
            referent,
        } if matches!(referent.as_ref(), TypeTerm::Primitive(p) if p.name() == "bool") => {
            Some(CallableField::ExclusiveBool)
        }
        _ => None,
    }
}

fn callable_transport_layout(
    first: CallableField,
    second: CallableField,
) -> Option<CallableLayout> {
    if matches!((first, second), (CallableField::ExclusiveBool, field)
        if field != CallableField::OwnedPrimitive("bool"))
        || second == CallableField::ExclusiveBool
    {
        return None;
    }
    Some(CallableLayout([first, second]))
}

fn callable_pair_result<'a, 'g>(
    ty: &'a TypeTerm<'g>,
    allow_read_only: bool,
) -> Option<&'a Type<'g>> {
    let TypeTerm::Callable {
        mode,
        parameters,
        result,
    } = ty
    else {
        return None;
    };
    if !parameters.is_empty()
        || !(*mode == InvocationMode::Once || allow_read_only && *mode == InvocationMode::ReadOnly)
    {
        return None;
    }
    let TypeTerm::Tuple(fields) = result.as_ref() else {
        return None;
    };
    let [first, second] = fields.as_slice() else {
        return None;
    };
    let first = callable_field(first)?;
    if first == CallableField::ExclusiveBool && *mode != InvocationMode::Once {
        return None;
    }
    callable_transport_layout(first, callable_field(second)?)?;
    Some(result)
}

fn shared_pattern_member_type(ty: &TypeTerm<'_>) -> bool {
    matches!(ty, TypeTerm::Primitive(_)) || shared_primitive_reference(ty)
}

fn borrowed_binding_mode(
    access: Access,
    binder: &PatternBinder<'_>,
) -> Option<BorrowedMemberBinding> {
    if !shared_pattern_member_type(binder.source_type.as_ref()) {
        return None;
    }
    if binder.ty == binder.source_type {
        Some(if shared_primitive_reference(binder.ty.as_ref()) {
            BorrowedMemberBinding::CopyReference
        } else {
            BorrowedMemberBinding::CopyScalar
        })
    } else if matches!(binder.ty.as_ref(), TypeTerm::Reference { mutable, referent }
        if *mutable == (access == Access::Writable) && *referent == binder.source_type)
    {
        Some(if access == Access::Writable {
            BorrowedMemberBinding::ExclusiveView
        } else {
            BorrowedMemberBinding::SharedView
        })
    } else {
        None
    }
}

fn projection<'g>(facts: &ExpressionFacts<'g>) -> Option<(NodeId, Projection<'g>)> {
    match &facts.data {
        Some(DataExpression::Projection(field)) => {
            Some((field.base, Projection::Field(field.field)))
        }
        Some(DataExpression::TupleIndex {
            base, component, ..
        }) => Some((*base, Projection::TupleElement(*component))),
        _ => None,
    }
}

enum LoweringForm {
    ProjectionRead,
    Grouped,
    Literal,
    Arithmetic,
    Negate,
    Comparison,
    NotBool,
    BoolLogic,
    IndexRead,
    Template,
    Value,
    Borrow,
    DerefScalar,
    DerefOther,
    IfExpression,
    MatchExpression,
    ListLiteral,
    TupleMembers,
    ConstructionForm,
    Closure,
    CallForm,
    PipeCall,
}

enum ProductMember<'g> {
    Field(&'g DeclarationId),
    NestedField {
        outer: &'g DeclarationId,
        inner: &'g DeclarationId,
    },
    TupleElement(usize),
    NestedTupleElement {
        outer: usize,
        inner: usize,
    },
}

fn product_member<'g>(
    access: Access,
    route: &[PatternProjection<'g>],
) -> Option<ProductMember<'g>> {
    let members = match (access, route) {
        (Access::Owned, members) => members,
        (_, [PatternProjection::Dereference, members @ ..]) => members,
        _ => return None,
    };
    match members {
        [PatternProjection::Field(field)] => Some(ProductMember::Field(field)),
        [
            PatternProjection::Field(outer),
            PatternProjection::Field(inner),
        ] if access == Access::Owned => Some(ProductMember::NestedField { outer, inner }),
        [PatternProjection::TupleElement(position)] => Some(ProductMember::TupleElement(*position)),
        [
            PatternProjection::TupleElement(outer),
            PatternProjection::TupleElement(inner),
        ] => Some(ProductMember::NestedTupleElement {
            outer: *outer,
            inner: *inner,
        }),
        _ => None,
    }
}

fn whole_product_child(binder: &PatternBinder<'_>) -> bool {
    matches!(
        (binder.projections.as_slice(), binder.source_type.as_ref()),
        ([PatternProjection::Field(_)], TypeTerm::Nominal { .. })
            | ([PatternProjection::TupleElement(_)], TypeTerm::Tuple(_))
    )
}

enum Binding<'a, 'g> {
    Discard,
    Name {
        declaration: &'g DeclarationId,
        ty: &'a Type<'g>,
        site: NodeId,
    },
    IrrefutableProduct {
        shape: NodeId,
        facts: &'a PatternFacts<'g>,
        access: Access,
        nested_reborrow: Option<&'a PlacePath<'g>>,
    },
    IrrefutableVariant {
        source: NodeId,
        from: Slot,
        binder: Option<(NodeId, &'a PatternBinder<'g>)>,
    },
}

#[derive(Clone, Copy)]
pub(super) struct NarrowVariantParameter<'a, 'g> {
    slot: Slot,
    parent: &'g DeclarationId,
    variant: &'g DeclarationId,
    payload: &'a Type<'g>,
}

impl NarrowVariantParameter<'_, '_> {
    fn has_type(&self, ty: &TypeTerm<'_>) -> bool {
        matches!(ty, TypeTerm::Variant { parent, declaration } if std::ptr::eq(*declaration, self.variant)
            && matches!(parent.as_ref(), TypeTerm::Nominal { declaration, arguments }
                if std::ptr::eq(*declaration, self.parent) && arguments.is_empty()))
    }
}

#[derive(Clone, Copy)]
enum AssignmentPlan<'a, 'g> {
    General,
    Exact(&'a Type<'g>),
    NestedTuple(Slot),
    StagedNestedRecord(Slot),
    NestedRecordLeaf { ty: &'a Type<'g>, child: Slot },
}

#[derive(Clone, Copy)]
struct ProjectedTemporary {
    site: NodeId,
    base: NodeId,
    scratch: Slot,
    member: Slot,
}

struct ListI32Read<'a, 'g> {
    base: NodeId,
    base_depth: usize,
    view: &'a ExpressionFacts<'g>,
    index: u64,
    owner: &'g DeclarationId,
    representation: CollectionArtifact<'g>,
    provider: CollectionArtifact<'g>,
}

impl<'g> ListI32Read<'_, 'g> {
    fn action(self, view: Slot, into: Option<Slot>) -> Action<'g> {
        Action::ReadListI32 {
            view,
            index: self.index,
            into,
            owner: self.owner,
            representation: self.representation,
            provider: self.provider,
        }
    }
}

impl<'a, 'g, 'b> Build<'a, 'g, 'b> {
    pub(super) fn new(
        typed: &'a TypedReport<'g>,
        module: &'g Module,
        body: NodeId,
        return_contract: Option<(&'g DeclarationId, &'a Type<'g>)>,
        indexed_facts: Option<&'a NodeIndex<'a, 'g>>,
        cache: Option<&QueryCache<'a, 'g>>,
        budget: &'b mut Budget,
    ) -> ResultOf<Self> {
        let facts = if let Some(nodes) = indexed_facts {
            BuildFacts::Indexed(nodes)
        } else if let Some(cache) = cache
            && let Some(nodes) = cache.target_nodes(module, budget)?
        {
            BuildFacts::Shared(nodes)
        } else {
            let mut facts = BTreeMap::new();
            for fact in typed.bodies().typed_nodes() {
                budget.step(1)?;
                if std::ptr::eq(fact.site.module, &module.key) {
                    budget.reserve(1)?;
                    facts.insert(fact.site.node, fact);
                }
            }
            BuildFacts::Local(facts)
        };
        Ok(Self::with_facts(
            typed,
            module,
            body,
            return_contract,
            facts,
            budget,
        ))
    }

    fn with_facts(
        typed: &'a TypedReport<'g>,
        module: &'g Module,
        body: NodeId,
        return_contract: Option<(&'g DeclarationId, &'a Type<'g>)>,
        facts: BuildFacts<'a, 'g>,
        budget: &'b mut Budget,
    ) -> Self {
        Self {
            types: TypeQueries::new(typed),
            module,
            body,
            facts,
            bindings: Bindings::new(),
            contract: FrameContract {
                return_contract,
                ..FrameContract::default()
            },
            disposals: Disposals::default(),
            program: Program::default(),
            delivery: ForwardingDelivery::default(),
            in_loop: false,
            in_failure: false,
            statement_exits: Exits {
                returning: None,
                looping: None,
            },
            result_call: None,
            admitted_results: BTreeMap::new(),
            divergence: BTreeMap::new(),
            scalar_copy_read: None,
            callable_evidence: CallableEvidence::default(),
            consumed_receiver: None,
            dead_arms: Vec::new(),
            budget,
        }
    }

    fn fact(&self, node: &NodeId) -> Option<&'a NodeFacts<'g>> {
        self.facts.nodes().get(node).copied()
    }

    pub(super) fn check_scalar_copy_body(
        &mut self,
        formal: &MemberType<'g>,
        result: &Type<'g>,
    ) -> ResultOf<()> {
        let body = self.body;
        let pending = Stop::Pending(body);
        let nodes = &self.module.syntax.nodes;
        self.budget.step(7)?;
        let (NodeKind::Block, [statement]) = (nodes[body].kind, nodes[body].children.as_slice())
        else {
            return Err(pending);
        };
        let (NodeKind::Return, [read]) = (
            nodes[*statement].kind,
            nodes[*statement].children.as_slice(),
        ) else {
            return Err(pending);
        };
        let (NodeKind::Prefix("*"), [operand]) =
            (nodes[*read].kind, nodes[*read].children.as_slice())
        else {
            return Err(pending);
        };
        let formal = &formal.declaration.id;
        if !matches!(self.fact(statement).map(|fact| &fact.kind),
            Some(NodeFactKind::Return { target }) if self.contract.return_contract.is_some_and(|(owner, _)| std::ptr::eq(*target, owner)))
        {
            return Err(pending);
        }
        let descriptor = self.normal_value(*operand)?;
        let value = self.normal_value(*read)?;
        if nodes[*operand].kind != NodeKind::ValueReference
            || !descriptor
                .binding
                .is_some_and(|binding| std::ptr::eq(binding, formal))
            || !matches!(&descriptor.path, Some(path) if std::ptr::eq(path.root, formal) && path.projections.is_empty())
            || descriptor.access != Access::Owned
            || scalar::shared_input(&descriptor.ty, result).is_none()
            || &value.ty != result
            || value.access != Access::ReadOnly
            || value.place != TypedPlace::ReadOnly
            || !value.read_only_projection
            || !matches!(&value.path, Some(path) if std::ptr::eq(path.root, formal)
                && path.projections.as_slice() == [PathProjection::Dereference])
            || descriptor.call.is_some()
            || descriptor.data.is_some()
            || descriptor.admission.is_some()
            || value.call.is_some()
            || value.data.is_some()
            || value.admission.is_some()
        {
            return Err(pending);
        }
        self.scalar_copy_read = Some(*read);
        Ok(())
    }

    fn depth(&mut self, depth: usize) -> ResultOf<()> {
        self.budget.step(1)?;
        if depth > self.budget.limits.max_depth.min(64) {
            return Err(Stop::Limit);
        }
        self.budget.statistics.max_depth = self.budget.statistics.max_depth.max(depth);
        Ok(())
    }

    pub(super) fn parameter(&mut self, parameter: &'a MemberType<'g>) -> ResultOf<Slot> {
        let node = parameter.declaration.node;
        let ty = &parameter.ty;
        if let Some(iteration) = parameter.option_iteration_source {
            return self.option_list_parameter(parameter, iteration);
        }
        if self.types.is_list_text(ty) {
            if !parameter.text_iteration_source {
                return Err(Stop::Pending(node));
            }
            if self.disposals.text_list.is_none() {
                self.disposals.text_list = Some(TextListDisposal {
                    list: self.types.list_disposal(node, self.budget)?,
                    element: self.text_element_disposal(node)?,
                });
            }
        }
        if matches!(ty.as_ref(), TypeTerm::Variant { declaration, .. } if declaration.module.origin == Origin::Application)
            && self.contract.return_contract.is_some_and(|(owner, _)| {
                owner.kind == DeclarationKind::Function
                    && owner.module.origin == Origin::Application
            })
        {
            return self.narrow_variant_parameter(parameter);
        }
        if self.types.is_list_shared_record_reference(ty) {
            let disposal = self.types.list_disposal(node, self.budget)?;
            let slot = self.allocate_slot(
                (node, ty),
                true,
                StorageCleanup::DisposeListI32(disposal),
                None,
            )?;
            self.budget.reserve(1)?;
            self.budget.step(1)?;
            self.bindings.named.insert(&parameter.declaration.id, slot);
            return Ok(slot);
        }
        if let Some(slot) = self.nested_record_region(node, ty)? {
            self.budget.reserve(1)?;
            self.budget.step(1)?;
            self.bindings
                .nested_record_values
                .insert(&parameter.declaration.id, slot);
            return Ok(slot);
        }
        if let Some(slot) = self.nested_tuple_region(node, ty)? {
            self.budget.reserve(1)?;
            self.budget.step(1)?;
            self.bindings
                .nested_tuple_parameters
                .insert(&parameter.declaration.id, slot);
            return Ok(slot);
        }
        self.local(&parameter.declaration.id, node, ty)
    }

    fn narrow_variant_parameter(&mut self, parameter: &'a MemberType<'g>) -> ResultOf<Slot> {
        let node = parameter.declaration.node;
        let pending = || Stop::Pending(node);
        let ty = &parameter.ty;
        let TypeTerm::Variant {
            parent,
            declaration,
        } = ty.as_ref()
        else {
            return Err(pending());
        };
        let TypeTerm::Nominal {
            declaration: parent_id,
            arguments,
        } = parent.as_ref()
        else {
            return Err(pending());
        };
        self.budget.step(2)?;
        if !arguments.is_empty()
            || parent_id.kind != DeclarationKind::Enum
            || parent_id.module.origin != Origin::Application
            || declaration.kind != DeclarationKind::Variant
        {
            return Err(pending());
        }
        let headers = &self.types.typed.inventory().type_facts().declarations;
        let facts = headers.get(parent_id).ok_or_else(pending)?;
        let DeclarationShape::Enum { variants } = &facts.shape else {
            return Err(pending());
        };
        if !facts.binders.is_empty() {
            return Err(pending());
        }
        self.budget.step(variants.len())?;
        let variant = variants
            .iter()
            .find(|variant| std::ptr::eq(&variant.declaration.id, *declaration))
            .ok_or_else(pending)?;
        let Payload::Tuple(types) = &variant.payload else {
            return Err(pending());
        };
        let [payload] = types.as_slice() else {
            return Err(pending());
        };
        let TypeTerm::Primitive(intrinsic) = payload.as_ref() else {
            return Err(pending());
        };
        let primitive = Primitive::named(intrinsic.name()).ok_or_else(pending)?;
        if self
            .types
            .outer_disposer(node, parent, self.budget)?
            .is_some()
            || self.types.outer_disposer(node, ty, self.budget)?.is_some()
        {
            return Err(pending());
        }
        let protection = self.types.typed.primitive_protection();
        self.budget.step(protection.len())?;
        let winner = protection
            .iter()
            .find(|scope| {
                self.types
                    .dispose
                    .is_some_and(|id| std::ptr::eq(scope.family, id))
                    && scope.role == PrimitiveRole::Dispose
                    && scope.primitive == primitive
                    && scope.coverage == PrimitiveCoverage::Clear
            })
            .and_then(|scope| scope.required_winner)
            .ok_or_else(pending)?;
        let providers = self.types.typed.primitive_providers();
        self.budget.step(providers.len())?;
        if !providers.iter().any(|provider| {
            self.types
                .dispose
                .is_some_and(|id| std::ptr::eq(provider.family, id))
                && provider.role == PrimitiveRole::Dispose
                && provider.primitive == primitive
                && std::ptr::eq(&provider.implementation.id, winner)
                && provider.binding.map(|binding| binding.operation)
                    == (primitive == Primitive::String).then_some(PrimitiveOperation::DisposeText)
        }) {
            return Err(pending());
        }
        let projection = Projection::VariantPayload {
            variant: &variant.declaration.id,
            index: 0,
        };
        let slot = self.aggregate(node, ty, None, std::iter::once((projection, payload)))?;
        self.budget.reserve(1)?;
        self.bindings.narrow_variant_parameters.insert(
            std::ptr::from_ref(&parameter.declaration.id),
            NarrowVariantParameter {
                slot,
                parent: parent_id,
                variant: declaration,
                payload,
            },
        );
        Ok(slot)
    }

    fn nested_tuple_region(&mut self, node: NodeId, ty: &Type<'g>) -> ResultOf<Option<Slot>> {
        let TypeTerm::Tuple(elements) = ty.as_ref() else {
            return Ok(None);
        };
        if !matches!(
            self.primitive_tuple_width(elements, |_| Ok(true))?,
            Some((_, true))
        ) {
            return Ok(None);
        }
        if self.types.outer_disposer(node, ty, self.budget)?.is_some() {
            return Err(Stop::Pending(node));
        }
        let root = self.aggregate_root(node, ty, None, 0)?;
        for (outer, element) in elements.iter().enumerate() {
            self.budget.step(1)?;
            let child = if let TypeTerm::Tuple(inner) = element.as_ref() {
                if self
                    .types
                    .outer_disposer(node, element, self.budget)?
                    .is_some()
                {
                    return Err(Stop::Pending(node));
                }
                self.aggregate(
                    node,
                    element,
                    None,
                    inner
                        .iter()
                        .enumerate()
                        .map(|(inner, ty)| (Projection::TupleElement(inner), ty)),
                )?
            } else {
                self.slot(node, element)?
            };
            self.embed_member(root, child, Projection::TupleElement(outer))?;
        }
        self.program.slots[root].members = self.program.slots.len() - root - 1;
        Ok(Some(root))
    }

    fn nested_record_region(&mut self, node: NodeId, ty: &Type<'g>) -> ResultOf<Option<Slot>> {
        self.nested_record_region_at(node, ty, 0, false)
    }

    fn nested_record_region_at(
        &mut self,
        node: NodeId,
        ty: &Type<'g>,
        depth: usize,
        variant_member: bool,
    ) -> ResultOf<Option<Slot>> {
        if depth > crate::analysis::typed::SCALAR_RECORD_DEPTH {
            return Err(Stop::Pending(node));
        }
        let Some(fields) = self.types.record_fields(ty.as_ref()) else {
            return Ok(None);
        };
        let mut nested = false;
        for field in fields {
            self.budget.step(1)?;
            if self.types.record_fields(&field.ty).is_some() {
                nested = true;
                break;
            }
        }
        if !nested
            && !crate::analysis::typed::scalar_record(self.types.typed, ty, 0, self.budget)?
            && !((variant_member || depth > 0)
                && crate::analysis::typed::owned_record(self.types.typed, ty, 0, self.budget)?)
        {
            return Ok(None);
        }
        let disposer = self.types.outer_disposer(node, ty, self.budget)?;
        let root = self.aggregate_root(node, ty, disposer, 0)?;
        for outer in fields {
            self.budget.step(1)?;
            let child = if matches!(outer.ty.as_ref(), TypeTerm::Primitive(_))
                || self.types.unit_enum(&outer.ty)
                || self.admitted_enum_member(&outer.ty)?
            {
                self.slot(node, &outer.ty)?
            } else {
                let inner_fields = self
                    .types
                    .record_fields(&outer.ty)
                    .ok_or(Stop::Pending(node))?;
                self.budget.step(inner_fields.len())?;
                if self
                    .types
                    .outer_disposer(node, &outer.ty, self.budget)?
                    .is_some()
                {
                    return Err(Stop::Pending(node));
                }
                if inner_fields
                    .iter()
                    .all(|inner| matches!(inner.ty.as_ref(), TypeTerm::Primitive(_)))
                {
                    self.aggregate(
                        node,
                        &outer.ty,
                        None,
                        inner_fields
                            .iter()
                            .map(|inner| (Projection::Field(inner.declaration), &inner.ty)),
                    )?
                } else if crate::analysis::typed::scalar_record(
                    self.types.typed,
                    &outer.ty,
                    0,
                    self.budget,
                )? || crate::analysis::typed::owned_record(
                    self.types.typed,
                    &outer.ty,
                    0,
                    self.budget,
                )? {
                    self.nested_record_region_at(node, &outer.ty, depth + 1, variant_member)?
                        .ok_or(Stop::Pending(node))?
                } else {
                    return Err(Stop::Pending(node));
                }
            };
            self.embed_member(root, child, Projection::Field(outer.declaration))?;
        }
        self.program.slots[root].members = self.program.slots.len() - root - 1;
        Ok(Some(root))
    }

    fn embed_member(
        &mut self,
        root: Slot,
        child: Slot,
        projection: Projection<'g>,
    ) -> ResultOf<()> {
        self.program
            .embed_member(root, child, projection, self.budget)
    }

    fn local(&mut self, id: &'g DeclarationId, node: NodeId, ty: &Type<'g>) -> ResultOf<Slot> {
        let slot = self.slot(node, ty)?;
        self.budget.reserve(1)?;
        self.budget.step(1)?;
        self.bindings.named.insert(id, slot);
        Ok(slot)
    }

    pub(super) fn slot(&mut self, node: NodeId, ty: &Type<'g>) -> ResultOf<Slot> {
        let mut reference_option = None;
        let (moves, cleanup) = match ty.as_ref() {
            TypeTerm::Primitive(_) if owns_text(ty) => (true, StorageCleanup::Drop),
            TypeTerm::Primitive(_) => (false, StorageCleanup::End),
            TypeTerm::Reference { mutable, .. } => (*mutable, StorageCleanup::End),
            TypeTerm::Callable { .. } => (true, StorageCleanup::End),
            TypeTerm::Parameter { .. } if self.contract.symbolic_parameters => {
                (true, StorageCleanup::Drop)
            }
            TypeTerm::Nominal { .. }
                if let Some(release) = self.types.guard_release(ty, self.budget)? =>
            {
                (true, StorageCleanup::ReleaseGuard(release))
            }
            TypeTerm::Nominal { .. } if self.types.is_list_i32(ty) => (
                true,
                StorageCleanup::DisposeListI32(self.types.list_disposal(node, self.budget)?),
            ),
            TypeTerm::Nominal { .. } if self.types.is_list_text(ty) => (
                true,
                StorageCleanup::DisposeListText(
                    self.disposals.text_list.ok_or(Stop::Pending(node))?,
                ),
            ),
            TypeTerm::Nominal { .. } if self.types.is_bytes(ty) => (true, StorageCleanup::Drop),
            TypeTerm::Nominal { .. } if self.types.is_bytes_list(ty) => (
                true,
                StorageCleanup::DisposeList(self.types.bytes_list_disposal(
                    node,
                    ty,
                    self.budget,
                )?),
            ),
            TypeTerm::Nominal { .. } | TypeTerm::Variant { .. }
                if let Some((role, payload)) = self.types.admitted_option(ty) =>
            {
                self.types.prove_no_variant_disposer(
                    node,
                    ty,
                    [role.some, role.none],
                    self.budget,
                )?;
                match payload {
                    OptionPayload::Bool => (false, StorageCleanup::End),
                    OptionPayload::Text(_) if matches!(ty.as_ref(), TypeTerm::Variant { declaration, .. } if *declaration == &role.none.id) => {
                        (false, StorageCleanup::End)
                    }
                    OptionPayload::Text(_) => {
                        (true, StorageCleanup::DropOptionPayload(&role.some.id))
                    }
                    OptionPayload::Reference { exclusive, .. } => {
                        let storage = if matches!(ty.as_ref(), TypeTerm::Variant { declaration, .. } if *declaration == &role.none.id)
                        {
                            ReferenceOption::Empty
                        } else if exclusive {
                            ReferenceOption::Exclusive
                        } else {
                            ReferenceOption::Shared
                        };
                        reference_option = Some(storage);
                        (storage == ReferenceOption::Exclusive, StorageCleanup::End)
                    }
                }
            }
            TypeTerm::Nominal { .. } | TypeTerm::Variant { .. }
                if let Some((role, variant)) = self.types.scalar_result_role(ty) =>
            {
                self.types
                    .prove_no_variant_disposer(node, ty, [role.ok, role.err], self.budget)?;
                if variant == Some(&role.ok.id) {
                    (false, StorageCleanup::End)
                } else if let Some(representation) = role.representation
                    && let Some(payload) = self.types.bool_result_error(ty)
                {
                    let _: fn(rill_error_storage::OwnedErr<i32>) = std::mem::drop;
                    (
                        true,
                        StorageCleanup::FreshBoolResult(FreshResultStorage {
                            err: &role.err.id,
                            wrapper: &role.wrapper.id,
                            payload,
                            storage_source: representation.storage_source,
                        }),
                    )
                } else {
                    (true, StorageCleanup::Unlowered)
                }
            }
            TypeTerm::Nominal { .. } | TypeTerm::Variant { .. }
                if let Some((role, _)) = self.types.text_result_role(ty) =>
            {
                self.types
                    .prove_no_variant_disposer(node, ty, [role.ok, role.err], self.budget)?;
                (true, StorageCleanup::Unlowered)
            }
            TypeTerm::Nominal { .. } | TypeTerm::Variant { .. }
                if let Some((role, _)) = self.types.text_error_result_role(ty) =>
            {
                self.types
                    .prove_no_variant_disposer(node, ty, [role.ok, role.err], self.budget)?;
                (true, StorageCleanup::Unlowered)
            }
            TypeTerm::Nominal { .. } | TypeTerm::Variant { .. }
                if crate::analysis::typed::owned_enum(self.types.typed, ty, 0, self.budget)? =>
            {
                if crate::analysis::typed::needs_drop(self.types.typed, ty, 0, self.budget)? {
                    (true, StorageCleanup::Drop)
                } else {
                    (false, StorageCleanup::End)
                }
            }
            TypeTerm::Nominal { .. } => {
                if self.nested_record_storage(ty)? {
                    return self
                        .nested_record_region(node, ty)?
                        .ok_or(Stop::Pending(node));
                }
                let fields = self
                    .types
                    .owned_record_fields(ty)
                    .ok_or(Stop::Pending(node))?;
                let disposer = self.types.outer_disposer(node, ty, self.budget)?;
                return self.aggregate(
                    node,
                    ty,
                    disposer,
                    fields
                        .iter()
                        .map(|field| (Projection::Field(field.declaration), &field.ty)),
                );
            }
            TypeTerm::Tuple(elements) => {
                if self.types.outer_disposer(node, ty, self.budget)?.is_some() {
                    return Err(Stop::Pending(node));
                }
                return self.aggregate(
                    node,
                    ty,
                    None,
                    elements
                        .iter()
                        .enumerate()
                        .map(|(i, element)| (Projection::TupleElement(i), element)),
                );
            }
            _ => return Err(Stop::Pending(node)),
        };
        self.allocate_slot((node, ty), moves, cleanup, reference_option)
    }

    fn forwarded_result_slot(&mut self, value: NodeId, ty: &Type<'g>) -> ResultOf<Option<Slot>> {
        let Some(role) = self.types.forwarded_result_role(ty) else {
            return Ok(None);
        };
        let mut inner = value;
        while self.module.syntax.nodes[inner].kind == NodeKind::Group {
            inner = self.module.syntax.nodes[inner].children[0];
        }
        let Some(call) = self.value(inner)?.call.as_deref() else {
            return Ok(None);
        };
        if !Self::forwardable_call(call) {
            return Ok(None);
        }
        self.ungroup(value)?;
        self.types
            .prove_no_variant_disposer(value, ty, [role.ok, role.err], self.budget)?;
        self.allocate_slot((value, ty), true, StorageCleanup::Unlowered, None)
            .map(Some)
    }

    fn allocate_slot(
        &mut self,
        (node, ty): (NodeId, &Type<'g>),
        moves: bool,
        cleanup: StorageCleanup<'g>,
        reference_option: Option<ReferenceOption>,
    ) -> ResultOf<Slot> {
        self.program
            .allocate_slot((node, ty), moves, cleanup, reference_option, self.budget)
    }

    fn primitive_tuple_width(
        &mut self,
        elements: &[Type<'g>],
        allows_nesting: impl FnOnce(&mut Self) -> ResultOf<bool>,
    ) -> ResultOf<Option<(usize, bool)>> {
        let mut allows_nesting = Some(allows_nesting);
        let mut width = elements.len();
        let mut nested = false;
        self.budget.step(width)?;
        for element in elements {
            match element.as_ref() {
                TypeTerm::Primitive(_) => {}
                TypeTerm::Tuple(inner) => {
                    if let Some(check) = allows_nesting.take()
                        && !check(self)?
                    {
                        return Ok(None);
                    }
                    if !self.types.primitive_tuple_elements(inner, self.budget)? {
                        return Ok(None);
                    }
                    nested = true;
                    width = width.checked_add(inner.len()).ok_or(Stop::Limit)?;
                }
                _ => return Ok(None),
            }
        }
        Ok(Some((width, nested)))
    }

    fn admits_direct_tuple_or_leaf_call(
        &mut self,
        call: &crate::analysis::scalars::CallFacts<'g>,
        result: &Type<'g>,
    ) -> ResultOf<bool> {
        if !(matches!(result.as_ref(), TypeTerm::Primitive(_)) || primitive_reference(result)) {
            return Ok(false);
        }
        let declarations = &self.types.typed.inventory().type_facts().declarations;
        let Some(function) = declarations.get(call.callee) else {
            return Ok(false);
        };
        let DeclarationShape::Function {
            parameters,
            result: output,
        } = &function.shape
        else {
            return Ok(false);
        };
        if parameters.len() != call.arguments.len() || output != result {
            return Ok(false);
        }
        for (formal, &node) in parameters.iter().zip(&call.arguments) {
            self.budget.step(3)?;
            let actual = &self.value(node)?.ty;
            if !matches!(actual.as_ref(), TypeTerm::Primitive(_))
                && !shared_primitive_reference(actual)
            {
                let TypeTerm::Reference { mutable, referent } = actual.as_ref() else {
                    return Ok(false);
                };
                let TypeTerm::Tuple(elements) = referent.as_ref() else {
                    return Ok(false);
                };
                let Some((width, _)) = self.primitive_tuple_width(elements, |this| {
                    Ok(!mutable
                        || this
                            .whole_named_owned_place(node)?
                            .is_some_and(|(_, path)| path.root.kind == DeclarationKind::Parameter))
                })?
                else {
                    return Ok(false);
                };
                self.budget.step(width.checked_add(2).ok_or(Stop::Limit)?)?;
            }
            if *actual != formal.ty {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn generic_callee(call: &crate::analysis::scalars::CallFacts<'g>) -> Option<&'g DeclarationId> {
        (call.selection.is_none()
            && call.callee.kind == DeclarationKind::Function
            && !call.substitution.is_empty())
        .then_some(call.callee)
    }

    fn forwardable_call(call: &crate::analysis::scalars::CallFacts<'g>) -> bool {
        matches!(
            call.callee.kind,
            DeclarationKind::Function | DeclarationKind::Family
        ) && call.substitution.is_empty()
            && call.selection.is_none()
    }

    fn direct_application_call(call: &crate::analysis::scalars::CallFacts<'g>) -> bool {
        call.callee.kind == DeclarationKind::Function
            && call.callee.module.origin == Origin::Application
            && call.substitution.is_empty()
    }

    fn direct_application_signature(
        &mut self,
        node: NodeId,
        call: &crate::analysis::scalars::CallFacts<'g>,
    ) -> ResultOf<(&'a [MemberType<'g>], &'a Type<'g>)> {
        if !Self::direct_application_call(call) {
            return Err(Stop::Pending(node));
        }
        let declarations = &self.types.typed.inventory().type_facts().declarations;
        let signature = declarations.get(call.callee).ok_or(Stop::Pending(node))?;
        let DeclarationShape::Function { parameters, result } = &signature.shape else {
            return Err(Stop::Pending(node));
        };
        if parameters.len() != call.arguments.len() {
            return Err(Stop::Pending(node));
        }
        Ok((parameters, result))
    }

    fn check_exact_primitive_call(
        &mut self,
        node: NodeId,
        call: &CallFacts<'g>,
        expected: &Type<'g>,
    ) -> ResultOf<()> {
        let (parameters, result) = self.direct_application_signature(node, call)?;
        if result != expected {
            return Err(Stop::Pending(node));
        }
        self.check_exact_call_arguments(node, parameters, &call.arguments, false)
    }

    fn check_exact_call_arguments(
        &mut self,
        node: NodeId,
        parameters: &[MemberType<'g>],
        arguments: &[NodeId],
        allow_scalar_carriers: bool,
    ) -> ResultOf<()> {
        for (formal, &arg) in parameters.iter().zip(arguments) {
            self.budget.step(2)?;
            if !(matches!(formal.ty.as_ref(), TypeTerm::Primitive(_))
                || allow_scalar_carriers
                    && (self.types.bool_option_role(&formal.ty).is_some()
                        || self.types.scalar_result_role(&formal.ty).is_some()))
                || self.value(arg)?.ty != formal.ty
            {
                return Err(Stop::Pending(node));
            }
        }
        Ok(())
    }

    fn aggregate_root(
        &mut self,
        node: NodeId,
        ty: &Type<'g>,
        custom_disposer: Option<&'g DeclarationId>,
        members: usize,
    ) -> ResultOf<Slot> {
        self.budget.reserve(1 + members)?;
        let root = self.program.slots.len();
        self.program.slots.push(
            Local {
                node,
                owner: root,
                parent: None,
                projection: None,
                members,
                reference_member: false,
                has_guard_field: false,
                custom_disposer,
                scalar_borrow_temporary: false,
                exclusive_field_reborrow: false,
                exclusive_member: false,
                reference_option: None,
                moves: custom_disposer.is_some(),
                cleanup: StorageCleanup::End,
            },
            ty.clone(),
        );
        Ok(root)
    }

    fn admitted_enum_member(&mut self, ty: &Type<'g>) -> ResultOf<bool> {
        if self.types.unit_enum(ty) {
            return Ok(true);
        }
        let TypeTerm::Nominal { declaration, .. } = ty.as_ref() else {
            return Ok(false);
        };
        if !crate::analysis::typed::owned_enum(self.types.typed, ty, 0, self.budget)? {
            return Ok(false);
        }
        let headers = &self.types.typed.inventory().type_facts().declarations;
        let Some(facts) = headers.get(declaration) else {
            return Ok(false);
        };
        let DeclarationShape::Enum { variants } = &facts.shape else {
            return Ok(false);
        };
        Ok(!variants.is_empty())
    }

    fn aggregate<'t>(
        &mut self,
        node: NodeId,
        ty: &Type<'g>,
        custom_disposer: Option<&'g DeclarationId>,
        members: impl ExactSizeIterator<Item = (Projection<'g>, &'t Type<'g>)>,
    ) -> ResultOf<Slot>
    where
        'g: 't,
    {
        let root = self.aggregate_root(node, ty, custom_disposer, members.len())?;
        let mut observed = false;
        for (projection, ty) in members {
            self.budget.step(1)?;
            let exclusive_member = custom_disposer.is_none()
                && matches!(projection, Projection::Field(_))
                && exclusive_i32_reference(ty);
            let reference_member = shared_primitive_reference(ty) || exclusive_member;
            observed |= reference_member;
            self.program.slots[root].exclusive_member |= exclusive_member;
            let cleanup = if owns_text(ty) || self.types.is_bytes(ty) {
                StorageCleanup::Drop
            } else if reference_member
                || matches!(ty.as_ref(), TypeTerm::Primitive(_))
                || matches!(
                    projection,
                    Projection::Field(_) | Projection::VariantPayload { .. }
                ) && self.types.unit_enum(ty)
            {
                StorageCleanup::End
            } else if matches!(projection, Projection::Field(_)) && self.types.is_bytes_list(ty) {
                StorageCleanup::DisposeList(self.types.bytes_list_disposal(
                    node,
                    ty,
                    self.budget,
                )?)
            } else if matches!(projection, Projection::Field(_))
                && let Some(release) = self.types.guard_release(ty, self.budget)?
            {
                self.program.slots[root].has_guard_field = true;
                StorageCleanup::ReleaseGuard(release)
            } else if matches!(
                projection,
                Projection::Field(_) | Projection::VariantPayload { .. }
            ) && matches!(
                ty.as_ref(),
                TypeTerm::Nominal { .. } | TypeTerm::Variant { .. }
            ) && self.admitted_enum_member(ty)?
            {
                if crate::analysis::typed::needs_drop(self.types.typed, ty, 0, self.budget)? {
                    StorageCleanup::Drop
                } else {
                    StorageCleanup::End
                }
            } else {
                return Err(Stop::Pending(node));
            };
            let moves = cleanup != StorageCleanup::End || exclusive_member;
            self.program.slots[root].moves |= moves;
            self.program.slots.push(
                Local {
                    node,
                    owner: root,
                    parent: Some(root),
                    projection: Some(projection),
                    members: 0,
                    reference_member,
                    has_guard_field: false,
                    custom_disposer: None,
                    scalar_borrow_temporary: false,
                    exclusive_field_reborrow: false,
                    exclusive_member: false,
                    reference_option: None,
                    moves,
                    cleanup,
                },
                ty.clone(),
            );
        }
        if observed && custom_disposer.is_some() {
            self.budget.reserve(1)?;
            self.program.observing_disposers.push(root);
        }
        Ok(root)
    }

    fn value(&self, node: NodeId) -> ResultOf<&'a ExpressionFacts<'g>> {
        let Some(NodeFactKind::Expression(value)) = self.fact(&node).map(|f| &f.kind) else {
            return Err(Stop::Pending(node));
        };
        Ok(value)
    }

    fn normal_value(&mut self, node: NodeId) -> ResultOf<&'a ExpressionFacts<'g>> {
        self.budget.step(1)?;
        let fact = self.fact(&node).ok_or(Stop::Pending(node))?;
        let NodeFactKind::Expression(facts) = &fact.kind else {
            return Err(Stop::Pending(node));
        };
        if !flows_normally(&fact.flow) {
            return Err(Stop::Pending(node));
        }
        Ok(facts)
    }

    fn exiting_match(
        &mut self,
        node: NodeId,
        depth: usize,
    ) -> ResultOf<Option<(NodeId, &'a ExpressionFacts<'g>)>> {
        let (node, _) = self.ungroup_expression_at(node, depth)?;
        self.budget.step(1)?;
        let Some(fact) = self.fact(&node) else {
            return Ok(None);
        };
        let NodeFactKind::Expression(facts) = &fact.kind else {
            return Ok(None);
        };
        if !matches!(facts.data, Some(DataExpression::Match(_)))
            || fact.flow.pending
            || flows_normally(&fact.flow)
        {
            return Ok(None);
        }
        Ok(Some((node, facts)))
    }

    fn exiting_parent(&mut self, node: NodeId, depth: usize) -> ResultOf<bool> {
        let (node, _) = self.ungroup_expression_at(node, depth)?;
        if !matches!(
            self.module.syntax.nodes[node].kind,
            NodeKind::Call | NodeKind::Construction
        ) {
            return Ok(false);
        }
        let Some(fact) = self.fact(&node) else {
            return Ok(false);
        };
        let NodeFactKind::Expression(_) = &fact.kind else {
            return Ok(false);
        };
        if flows_normally(&fact.flow) || fact.flow.pending || !fact.flow.normal {
            return Ok(false);
        }
        let mut saw_exiting = false;
        for &child in &self.module.syntax.nodes[node].children {
            self.budget.step(1)?;
            let child = match &self.module.syntax.nodes[child].kind {
                NodeKind::InitializerField { shorthand: false } => {
                    self.module.syntax.nodes[child].children[1]
                }
                NodeKind::Spread => self.module.syntax.nodes[child].children[0],
                _ => child,
            };
            let is_exiting = self.exiting_match(child, depth + 1)?.is_some();
            if is_exiting {
                saw_exiting = true;
            } else if self.fact(&child).is_some() && !self.flows_normally(child) {
                return Ok(false);
            }
        }
        Ok(saw_exiting)
    }

    pub(super) fn flows_normally(&self, node: NodeId) -> bool {
        self.fact(&node)
            .is_some_and(|fact| flows_normally(&fact.flow))
    }

    fn is_exiting_value(&self, node: NodeId) -> bool {
        let root = self.written_root(node);
        self.fact(&root).is_some_and(|fact| match &fact.kind {
            NodeFactKind::Expression(inner) => {
                matches!(inner.data, Some(DataExpression::Match(_)))
                    && !fact.flow.pending
                    && !flows_normally(&fact.flow)
            }
            _ => false,
        })
    }

    fn exits_ending_slots(
        &mut self,
        node: NodeId,
        slots: &[Slot],
        exits: Exits,
    ) -> ResultOf<Exits> {
        if slots.is_empty() {
            return Ok(exits);
        }
        let mut out = exits;
        if let Some(target) = out.returning {
            out.returning = Some(self.cleanup(node, slots, target)?);
        }
        if let Some(looping) = out.looping {
            out.looping = Some(Loop {
                breaks: self.cleanup(node, slots, looping.breaks)?,
                continues: self.cleanup(node, slots, looping.continues)?,
            });
        }
        Ok(out)
    }

    fn expression_certainly_refused(&self, node: NodeId) -> bool {
        let mut node = node;
        while self.module.syntax.nodes[node].kind == NodeKind::Group {
            node = self.module.syntax.nodes[node].children[0];
        }
        let Some(NodeFactKind::Expression(facts)) = self.fact(&node).map(|f| &f.kind) else {
            return false;
        };
        match self.lowered_form(node) {
            None => true,
            Some(LoweringForm::CallForm) => self.call_arguments_certainly_refused(node),
            Some(LoweringForm::IndexRead) => self.list_i32_read_form_refused(facts, false),
            Some(LoweringForm::NotBool | LoweringForm::BoolLogic) => self.module.syntax.nodes[node]
                .children
                .iter()
                .any(|&child| self.expression_certainly_refused(child)),
            Some(
                LoweringForm::ProjectionRead
                | LoweringForm::Grouped
                | LoweringForm::Literal
                | LoweringForm::Arithmetic
                | LoweringForm::Negate
                | LoweringForm::Comparison
                | LoweringForm::Template
                | LoweringForm::Value
                | LoweringForm::Borrow
                | LoweringForm::DerefScalar
                | LoweringForm::DerefOther
                | LoweringForm::IfExpression
                | LoweringForm::MatchExpression
                | LoweringForm::ListLiteral
                | LoweringForm::TupleMembers
                | LoweringForm::ConstructionForm
                | LoweringForm::Closure
                | LoweringForm::PipeCall,
            ) => false,
        }
    }

    fn lowered_form(&self, node: NodeId) -> Option<LoweringForm> {
        let syntax = &self.module.syntax.nodes[node];
        let Some(NodeFactKind::Expression(facts)) = self.fact(&node).map(|f| &f.kind) else {
            return None;
        };
        if projection(facts).is_some() {
            return Some(LoweringForm::ProjectionRead);
        }
        match syntax.kind {
            NodeKind::Group => Some(LoweringForm::Grouped),
            NodeKind::Literal => Some(LoweringForm::Literal),
            NodeKind::Binary("*" | "+" | "-" | "/" | "%") if facts.bounded_i32_arithmetic => {
                Some(LoweringForm::Arithmetic)
            }
            NodeKind::Prefix("-") if facts.bounded_i32_arithmetic => Some(LoweringForm::Negate),
            NodeKind::Binary("==" | "!=" | "<" | "<=" | ">" | ">=")
                if facts.i32_equality || facts.bool_equality =>
            {
                Some(LoweringForm::Comparison)
            }
            NodeKind::Prefix("!") if facts.not_bool => Some(LoweringForm::NotBool),
            NodeKind::Binary("&&" | "||") if facts.bool_logic => Some(LoweringForm::BoolLogic),
            NodeKind::Index => Some(LoweringForm::IndexRead),
            NodeKind::Template => Some(LoweringForm::Template),
            NodeKind::ValueReference => Some(LoweringForm::Value),
            NodeKind::Prefix("&" | "&mut") => Some(LoweringForm::Borrow),
            NodeKind::Prefix("*") if matches!(facts.ty.as_ref(), TypeTerm::Primitive(p) if p.name() != "string") => {
                Some(LoweringForm::DerefScalar)
            }
            NodeKind::Prefix("*") => Some(LoweringForm::DerefOther),
            NodeKind::IfExpression => Some(LoweringForm::IfExpression),
            NodeKind::Match => Some(LoweringForm::MatchExpression),
            NodeKind::Bracket if matches!(facts.data, Some(DataExpression::List { .. })) => {
                Some(LoweringForm::ListLiteral)
            }
            NodeKind::Bracket => Some(LoweringForm::TupleMembers),
            NodeKind::Construction => Some(LoweringForm::ConstructionForm),
            NodeKind::Arrow => Some(LoweringForm::Closure),
            NodeKind::Call => Some(LoweringForm::CallForm),
            NodeKind::Pipe
                if self.module.syntax.nodes[syntax.children[1]].kind
                    == (NodeKind::PipeStep { propagate: false })
                    && facts
                        .call
                        .as_ref()
                        .is_some_and(|call| call.pipe_input.is_some()) =>
            {
                Some(LoweringForm::PipeCall)
            }
            _ if matches!(&facts.data, Some(DataExpression::Construction(_))) => {
                Some(LoweringForm::ConstructionForm)
            }
            _ => None,
        }
    }

    fn list_i32_read_form_refused(&self, facts: &ExpressionFacts<'g>, exclusive: bool) -> bool {
        let Some(DataExpression::ListIndex {
            declaration,
            selector,
            ..
        }) = facts.data.as_ref()
        else {
            return true;
        };
        let list = self.types.typed.list_role();
        if !list.is_some_and(|list| std::ptr::eq(*declaration, &list.declaration.id))
            || facts.access
                != if exclusive {
                    Access::Writable
                } else {
                    Access::ReadOnly
                }
            || facts.place
                != if exclusive {
                    TypedPlace::Writable
                } else {
                    TypedPlace::ReadOnly
                }
            || scalar::scalar(&facts.ty) != Some(Primitive::I32)
        {
            return true;
        }
        let nodes = &self.module.syntax.nodes;
        if !matches!(nodes[*selector].kind, NodeKind::Literal | NodeKind::Group) {
            return true;
        }
        facts.path.as_ref().is_some_and(|p| {
            p.root.kind == DeclarationKind::Parameter
                && matches!(
                    p.projections.as_slice(),
                    [PathProjection::Dereference, PathProjection::ListElement]
                )
        })
    }

    fn call_arguments_certainly_refused(&self, node: NodeId) -> bool {
        self.value(node).is_ok_and(|facts| {
            facts.call.as_ref().is_some_and(|call| {
                call.arguments
                    .iter()
                    .any(|&argument| self.expression_certainly_refused(argument))
            })
        })
    }

    fn place(&mut self, node: NodeId) -> ResultOf<Slot> {
        let path = self.value(node)?.path.as_ref().ok_or(Stop::Pending(node))?;
        self.resolve_place(node, path)
    }

    fn nested_record_root(&mut self, path: &PlacePath<'g>) -> ResultOf<Option<Slot>> {
        self.bindings.nested_record_root(path, self.budget)
    }

    fn scalar_field_through_reference(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
    ) -> ResultOf<Option<(Slot, PlaceSteps<'g>)>> {
        if !self.copies_from_reference(facts)? {
            return Ok(None);
        }
        let Some(path) = facts.path.as_ref() else {
            return Ok(None);
        };
        self.budget.step(1)?;
        let root = *self
            .bindings
            .named
            .get(path.root)
            .ok_or(Stop::Pending(node))?;
        let TypeTerm::Reference {
            mutable: false,
            referent,
        } = self.program.slots.ty(root).as_ref()
        else {
            return Ok(None);
        };
        let mut current = referent.clone();
        let mut steps = Vec::new();
        for projection in &path.projections[1..] {
            self.budget.step(1)?;
            let PathProjection::Field(id) = projection else {
                return Ok(None);
            };
            let members = self
                .types
                .record_fields(current.as_ref())
                .ok_or(Stop::Pending(node))?;
            self.budget.reserve(members.len())?;
            let member = members
                .iter()
                .find(|member| member.declaration.id == **id)
                .ok_or(Stop::Pending(node))?;
            steps.push(Projection::Field(member.declaration));
            current = member.ty.clone();
        }
        let steps = self.place_steps(steps)?;
        Ok(Some((root, steps)))
    }

    fn read_value_place(&mut self, node: NodeId, facts: &ExpressionFacts<'g>) -> ResultOf<Slot> {
        let path = facts.path.as_ref().ok_or(Stop::Pending(node))?;
        if facts.access == Access::Owned
            && let Some(root) = self.nested_record_root(path)?
        {
            let mut current = root;
            for projection in path.projections.iter() {
                self.budget.step(1)?;
                match projection {
                    PathProjection::Field(field) => {
                        current = self.field(node, current, field)?;
                    }
                    _ => return Err(Stop::Pending(node)),
                }
            }
            return Ok(current);
        }
        self.resolve_place(node, path)
    }

    fn assignment_target(
        &mut self,
        left: NodeId,
        facts: &'a ExpressionFacts<'g>,
        value: NodeId,
        rhs_depth: usize,
    ) -> ResultOf<(Slot, AssignmentPlan<'a, 'g>)> {
        let path = facts.path.as_ref().ok_or(Stop::Pending(left))?;
        if facts.access == Access::Owned
            && facts.place == TypedPlace::Writable
            && matches!(facts.ty.as_ref(), TypeTerm::Tuple(_))
            && path.projections.is_empty()
            && !self.bindings.nested_tuple_bindings.is_empty()
        {
            self.budget.step(1)?;
            if let Some(&TupleBinding { root: target, .. }) =
                self.bindings.nested_tuple_bindings.get(path.root)
            {
                let from = self
                    .nested_tuple_transfer_source(value, &facts.ty)?
                    .ok_or(Stop::Pending(value))?;
                return Ok((target, AssignmentPlan::NestedTuple(from)));
            }
        }
        if facts.place == TypedPlace::Writable
            && path.root.kind != DeclarationKind::Parameter
            && let Some(target) = self.named_nested_tuple_leaf(left, facts)?
        {
            self.budget.step(1)?;
            if self.value(value)?.ty != facts.ty {
                return Err(Stop::Pending(value));
            }
            return Ok((target, AssignmentPlan::Exact(&facts.ty)));
        }
        if facts.access == Access::Owned
            && facts.place == TypedPlace::Writable
            && path.projections.is_empty()
            && let Some(target) = self.nested_record_root(path)?
        {
            let (name, _) = self.ungroup_expression_at(value, rhs_depth)?;
            let incoming = match self.nested_transfer_slot(name, value, &facts.ty)? {
                Some(slot) => slot,
                None => {
                    let produced = self.value(value)?;
                    if !(produced.access == Access::Owned
                        || self.copies_from_reference(produced)?)
                    {
                        return Err(Stop::Pending(value));
                    }
                    if !crate::analysis::typed::owned_record(
                        self.types.typed,
                        &facts.ty,
                        0,
                        self.budget,
                    )? {
                        return Err(Stop::Pending(value));
                    }
                    self.slot(value, &facts.ty)?
                }
            };
            return Ok((target, AssignmentPlan::StagedNestedRecord(incoming)));
        }
        if facts.access == Access::Owned
            && facts.place == TypedPlace::Writable
            && !owns_text(&facts.ty)
            && !path.projections.is_empty()
            && path
                .projections
                .iter()
                .all(|projection| matches!(projection, PathProjection::Field(_)))
            && let Some(root) = self.nested_record_root(path)?
        {
            let mut child = root;
            for projection in path.projections.iter() {
                self.budget.step(1)?;
                let PathProjection::Field(field) = projection else {
                    return Err(Stop::Pending(left));
                };
                child = self.field(left, child, field)?;
            }
            self.budget.step(1)?;
            if self.program.slots[child].members == 0 {
                return Ok((child, AssignmentPlan::Exact(&facts.ty)));
            }
            let source = self.ungroup(value)?;
            let produced = if let Some((named, _)) = self.whole_named_owned_place(value)? {
                if named.ty != facts.ty {
                    return Err(Stop::Pending(value));
                }
                named
            } else {
                let value_facts = self.value(source)?;
                if !(value_facts.access == Access::Owned
                    || self.copies_from_reference(value_facts)?)
                {
                    return Err(Stop::Pending(value));
                }
                if !crate::analysis::typed::owned_record(
                    self.types.typed,
                    &value_facts.ty,
                    0,
                    self.budget,
                )? {
                    return Err(Stop::Pending(value));
                }
                value_facts
            };
            self.budget.step(1)?;
            return Ok((child, AssignmentPlan::Exact(&produced.ty)));
        }
        if facts.access == Access::Owned
            && facts.place == TypedPlace::Writable
            && path.root.kind == DeclarationKind::Binding
            && owns_text(&facts.ty)
            && let [PathProjection::Field(field)] = path.projections.as_slice()
            && let Some(root) = self.nested_record_root(path)?
        {
            return Ok((self.field(left, root, field)?, AssignmentPlan::General));
        }
        if facts.access == Access::Owned
            && facts.place == TypedPlace::Writable
            && path.root.kind == DeclarationKind::Binding
            && owns_text(&facts.ty)
            && let [PathProjection::Field(outer), PathProjection::Field(inner)] =
                path.projections.as_slice()
            && let Some(root) = self.nested_record_root(path)?
        {
            let (child, target) = self.nested_field(left, root, outer, inner)?;
            let (name, _) = self.ungroup_expression_at(value, rhs_depth)?;
            let Some((source, _)) = self.named_owned_place(name)? else {
                return Err(Stop::Pending(value));
            };
            self.budget.step(1)?;
            if source.ty != facts.ty {
                return Err(Stop::Pending(value));
            }
            return Ok((
                target,
                AssignmentPlan::NestedRecordLeaf {
                    ty: &source.ty,
                    child,
                },
            ));
        }
        Ok((self.resolve_place(left, path)?, AssignmentPlan::General))
    }

    fn nested_transfer_slot(
        &mut self,
        value: NodeId,
        dest: NodeId,
        expected: &Type<'g>,
    ) -> ResultOf<Option<Slot>> {
        if self.bindings.nested_record_values.is_empty() {
            return Ok(None);
        }
        let Some((facts, path)) = self.whole_named_owned_place(value)? else {
            return Ok(None);
        };
        let Some(from) = self.nested_record_root(path)? else {
            return Ok(None);
        };
        self.budget.step(1)?;
        if facts.ty != *expected {
            return Err(Stop::Pending(value));
        }
        self.clone_region(from, dest).map(Some)
    }

    fn named_nested_tuple_leaf(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
    ) -> ResultOf<Option<Slot>> {
        if facts.access != Access::Owned
            || !matches!(facts.ty.as_ref(), TypeTerm::Primitive(_))
            || self.bindings.nested_tuple_parameters.is_empty()
                && self.bindings.nested_tuple_bindings.is_empty()
        {
            return Ok(None);
        }
        let Some(path) = &facts.path else {
            return Ok(None);
        };
        let (outer, inner) = match path.projections.as_slice() {
            [PathProjection::TupleElement(outer)] => (*outer, None),
            [
                PathProjection::TupleElement(outer),
                PathProjection::TupleElement(inner),
            ] => (*outer, Some(*inner)),
            _ => return Ok(None),
        };
        let Some(root) = self.named_nested_tuple_root(path)? else {
            return Ok(None);
        };
        if !matches!(&facts.data, Some(DataExpression::TupleIndex { .. })) {
            let inner = self.ungroup(node)?;
            if inner == node {
                return Ok(None);
            }
            self.budget.step(1)?;
            if !matches!(
                &self.value(inner)?.data,
                Some(DataExpression::TupleIndex { .. })
            ) {
                return Ok(None);
            }
        }
        self.nested_tuple_member_slot(node, root, outer, inner)
            .map(Some)
    }

    fn named_nested_tuple_root(&mut self, path: &PlacePath<'g>) -> ResultOf<Option<Slot>> {
        self.bindings.named_nested_tuple_root(path, self.budget)
    }

    fn nested_tuple_transfer_source(
        &mut self,
        value: NodeId,
        expected: &Type<'g>,
    ) -> ResultOf<Option<Slot>> {
        if !matches!(expected.as_ref(), TypeTerm::Tuple(_))
            || self.bindings.nested_tuple_parameters.is_empty()
                && self.bindings.nested_tuple_bindings.is_empty()
        {
            return Ok(None);
        }
        let Some((facts, path)) = self.whole_named_owned_place(value)? else {
            return Ok(None);
        };
        let Some(from) = self.named_nested_tuple_root(path)? else {
            return Ok(None);
        };
        self.budget
            .step(self.program.slots[from].storage(from).len())?;
        if facts.ty != *expected {
            return Err(Stop::Pending(value));
        }
        Ok(Some(from))
    }

    pub(super) fn clone_region(&mut self, from: Slot, dest: NodeId) -> ResultOf<Slot> {
        self.program.clone_region(from, dest, self.budget)
    }

    fn construction_propagates(&mut self, initializer: NodeId) -> ResultOf<bool> {
        if self.module.syntax.nodes[initializer].kind != NodeKind::Construction {
            return Ok(false);
        }
        let Some(DataExpression::Construction(data)) = &self.value(initializer)?.data else {
            return Ok(false);
        };
        for field in &data.fields {
            self.budget.step(1)?;
            let (expr, _) = self.ungroup_expression_at(field.expression, 1)?;
            if self.module.syntax.nodes[expr].kind == NodeKind::Propagate {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn nested_construction_slot(
        &mut self,
        value: NodeId,
        dest: NodeId,
        expected: &Type<'g>,
    ) -> ResultOf<Option<Slot>> {
        if !matches!(expected.as_ref(), TypeTerm::Nominal { arguments, .. } if arguments.is_empty())
        {
            return Ok(None);
        }
        let source = self.ungroup(value)?;
        self.budget.step(2)?;
        if self.module.syntax.nodes[source].kind != NodeKind::Construction {
            return Ok(None);
        }
        let Some(DataExpression::Construction(data)) = &self.value(source)?.data else {
            return Ok(None);
        };
        if data.base.is_some() || !data.arguments.is_empty() || data.ty != *expected {
            return Ok(None);
        }
        self.nested_record_region(dest, expected)
    }

    fn binding_destination(&mut self, node: NodeId, id: &DeclarationId) -> ResultOf<(Slot, bool)> {
        self.bindings.binding_destination(node, id, self.budget)
    }

    fn resolve_place(&mut self, node: NodeId, path: &PlacePath<'g>) -> ResultOf<Slot> {
        self.budget.step(1)?;
        let root = *self
            .bindings
            .named
            .get(path.root)
            .ok_or(Stop::Pending(node))?;
        match path.projections.as_slice() {
            [] => Ok(root),
            [PathProjection::Field(field)] => self.field(node, root, field),
            [PathProjection::TupleElement(element)] => self.element(node, root, *element),
            _ => Err(Stop::Pending(node)),
        }
    }

    fn field(&mut self, node: NodeId, root: Slot, id: &DeclarationId) -> ResultOf<Slot> {
        self.program.field(node, root, id, self.budget)
    }

    fn nested_field(
        &mut self,
        node: NodeId,
        root: Slot,
        outer: &DeclarationId,
        inner: &DeclarationId,
    ) -> ResultOf<(Slot, Slot)> {
        self.program
            .nested_field(node, root, outer, inner, self.budget)
    }

    fn nested_tuple_member_slot(
        &mut self,
        node: NodeId,
        root: Slot,
        outer: usize,
        inner: Option<usize>,
    ) -> ResultOf<Slot> {
        self.program
            .nested_tuple_member_slot(node, root, outer, inner, self.budget)
    }

    fn element(&mut self, node: NodeId, root: Slot, position: usize) -> ResultOf<Slot> {
        self.program.element(node, root, position, self.budget)
    }

    fn member(&mut self, node: NodeId, root: Slot, projection: Projection<'g>) -> ResultOf<Slot> {
        match projection {
            Projection::Field(field) => self.field(node, root, &field.id),
            Projection::TupleElement(position) => self.element(node, root, position),
            Projection::VariantPayload { variant, index } => {
                self.variant_payload_member(node, root, variant, index)
            }
        }
    }

    fn variant_payload_member(
        &mut self,
        node: NodeId,
        root: Slot,
        variant: &'g DeclarationId,
        index: usize,
    ) -> ResultOf<Slot> {
        for child in self.program.slots[root].storage(root).skip(1) {
            self.budget.step(1)?;
            if self.program.slots[child].parent == Some(root)
                && matches!(
                    self.program.slots[child].projection,
                    Some(Projection::VariantPayload { variant: v, index: i })
                        if std::ptr::eq(v, variant) && i == index
                )
            {
                return Ok(child);
            }
        }
        Err(Stop::Pending(node))
    }

    fn construct_variant_payload(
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
        let member_tys = self.variant_payload_member_types(node, &data.ty, declaration)?;
        if member_tys.len() != data.arguments.len() {
            return Err(Stop::Pending(node));
        }
        let staging =
            self.variant_payload_staging(node, declaration, &data.ty.clone(), &member_tys, depth)?;
        let mut after = next;
        for index in (0..data.arguments.len()).rev() {
            let child = self.variant_payload_member(node, staging, declaration, index)?;
            if crate::analysis::typed::needs_drop(
                self.types.typed,
                &member_tys[index],
                0,
                self.budget,
            )? {
                continue;
            }
            after = self.emit(node, Action::End(child), Edges::Next(after))?;
        }
        let construct = self.emit(
            node,
            Action::ConstructVariant {
                variant: declaration,
                payload: Some(staging),
                into,
                fresh_result_ok: false,
            },
            Edges::Next(after),
        )?;
        let init = self.emit(node, Action::Init(staging), Edges::Next(construct))?;
        let mut tail = init;
        for (index, value) in data.arguments.iter().enumerate().rev() {
            let child = self.variant_payload_member(node, staging, declaration, index)?;
            if index > 0 && self.is_exiting_value(*value) {
                let mut staged = Vec::with_capacity(index);
                for earlier in 0..index {
                    staged.push(self.variant_payload_member(
                        node,
                        staging,
                        declaration,
                        earlier,
                    )?);
                }
                let wrapped = self.exits_ending_slots(node, &staged, self.statement_exits)?;
                let parent = std::mem::replace(&mut self.statement_exits, wrapped);
                let out = self.expression(*value, Some(child), tail, depth + 1);
                self.statement_exits = parent;
                tail = out?;
            } else {
                tail = self.expression(*value, Some(child), tail, depth + 1)?;
            }
        }
        Ok(tail)
    }

    fn variant_payload_staging(
        &mut self,
        node: NodeId,
        variant: &'g DeclarationId,
        ty: &Type<'g>,
        member_tys: &[Type<'g>],
        depth: usize,
    ) -> ResultOf<Slot> {
        let root = self.aggregate_root(node, ty, None, member_tys.len())?;
        for (index, member_ty) in member_tys.iter().enumerate() {
            self.budget.step(1)?;
            let child = if matches!(member_ty.as_ref(), TypeTerm::Primitive(_))
                || self.types.unit_enum(member_ty)
                || self.admitted_enum_member(member_ty)?
            {
                self.slot(node, member_ty)?
            } else {
                self.nested_record_region_at(node, member_ty, depth + 1, true)?
                    .ok_or(Stop::Pending(node))?
            };
            self.embed_member(root, child, Projection::VariantPayload { variant, index })?;
        }
        self.program.slots[root].members = self.program.slots.len() - root - 1;
        Ok(root)
    }

    fn variant_payload_record_members(
        &mut self,
        node: NodeId,
        ty: &Type<'g>,
        variant: &'g DeclarationId,
    ) -> ResultOf<Vec<(&'g Declaration, Type<'g>)>> {
        let Some(variants) = crate::analysis::typed::enum_variant_facts(
            self.types.typed.inventory(),
            ty,
            self.budget,
        )?
        else {
            return Err(Stop::Pending(node));
        };
        self.budget.step(variants.len())?;
        let found = variants
            .iter()
            .find(|entry| std::ptr::eq(&entry.declaration.id, variant))
            .ok_or(Stop::Pending(node))?;
        match &found.payload {
            Payload::Record(members) => Ok(members
                .iter()
                .map(|member| (member.declaration, member.ty.clone()))
                .collect()),
            _ => Err(Stop::Pending(node)),
        }
    }

    fn construct_variant_record_fields(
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
        let members = self.variant_payload_record_members(node, &data.ty, declaration)?;
        if members.len() != data.fields.len() {
            return Err(Stop::Pending(node));
        }
        let mut positions: Vec<(usize, NodeId)> = Vec::with_capacity(data.fields.len());
        self.budget.reserve(data.fields.len())?;
        for written in &data.fields {
            self.budget.step(1)?;
            let index = members
                .iter()
                .position(|member| member.0.id == written.field.id)
                .ok_or(Stop::Pending(node))?;
            if positions.iter().any(|(taken, _)| *taken == index) {
                return Err(Stop::Pending(node));
            }
            positions.push((index, written.expression));
        }
        let member_tys: Vec<Type<'g>> = members.iter().map(|(_, ty)| ty.clone()).collect();
        let staging =
            self.variant_payload_staging(node, declaration, &data.ty.clone(), &member_tys, depth)?;
        let mut after = next;
        for index in (0..member_tys.len()).rev() {
            let child = self.variant_payload_member(node, staging, declaration, index)?;
            if crate::analysis::typed::needs_drop(
                self.types.typed,
                &member_tys[index],
                0,
                self.budget,
            )? {
                continue;
            }
            after = self.emit(node, Action::End(child), Edges::Next(after))?;
        }
        let construct = self.emit(
            node,
            Action::ConstructVariant {
                variant: declaration,
                payload: Some(staging),
                into,
                fresh_result_ok: false,
            },
            Edges::Next(after),
        )?;
        let init = self.emit(node, Action::Init(staging), Edges::Next(construct))?;
        let mut tail = init;
        for (written_index, &(member_index, value)) in positions.iter().enumerate().rev() {
            let child = self.variant_payload_member(node, staging, declaration, member_index)?;
            if written_index > 0 && self.is_exiting_value(value) {
                let mut staged = Vec::with_capacity(written_index);
                for &(earlier_index, _) in positions.iter().take(written_index) {
                    staged.push(self.variant_payload_member(
                        node,
                        staging,
                        declaration,
                        earlier_index,
                    )?);
                }
                let wrapped = self.exits_ending_slots(node, &staged, self.statement_exits)?;
                let parent = std::mem::replace(&mut self.statement_exits, wrapped);
                let out = self.expression(value, Some(child), tail, depth + 1);
                self.statement_exits = parent;
                tail = out?;
            } else {
                tail = self.expression(value, Some(child), tail, depth + 1)?;
            }
        }
        Ok(tail)
    }

    fn variant_payload_member_types(
        &mut self,
        node: NodeId,
        ty: &Type<'g>,
        variant: &'g DeclarationId,
    ) -> ResultOf<Vec<Type<'g>>> {
        let Some(variants) = crate::analysis::typed::enum_variant_facts(
            self.types.typed.inventory(),
            ty,
            self.budget,
        )?
        else {
            return Err(Stop::Pending(node));
        };
        self.budget.step(variants.len())?;
        let found = variants
            .iter()
            .find(|entry| std::ptr::eq(&entry.declaration.id, variant))
            .ok_or(Stop::Pending(node))?;
        Ok(match &found.payload {
            Payload::Tuple(types) => types.to_vec(),
            Payload::Record(members) => members.iter().map(|member| member.ty.clone()).collect(),
            Payload::Unit => Vec::new(),
        })
    }

    fn place_steps(&mut self, steps: Vec<Projection<'g>>) -> ResultOf<PlaceSteps<'g>> {
        self.budget.reserve(steps.len())?;
        Ok(PlaceSteps::of(steps))
    }

    pub(super) fn emit(&mut self, node: NodeId, action: Action<'g>, edges: Edges) -> ResultOf<Pc> {
        self.program.emit(node, action, edges, self.budget)
    }

    pub(super) fn cleanup(&mut self, node: NodeId, slots: &[Slot], next: Pc) -> ResultOf<Pc> {
        self.emit_cleanup(node, slots, next, Action::Cleanup)
    }

    pub(super) fn cleanup_scope(&mut self, node: NodeId, slots: &[Slot], next: Pc) -> ResultOf<Pc> {
        self.emit_cleanup(node, slots, next, Action::EndScope)
    }

    fn emit_cleanup(
        &mut self,
        node: NodeId,
        slots: &[Slot],
        next: Pc,
        action: fn(usize) -> Action<'g>,
    ) -> ResultOf<Pc> {
        self.program
            .emit_cleanup(node, slots, next, action, self.budget)
    }

    fn bool_deref_descriptor_slot(&mut self, node: NodeId, path: &PlacePath<'g>) -> ResultOf<Slot> {
        let dereference = self.ungroup(node)?;
        let syntax = &self.module.syntax.nodes[dereference];
        if syntax.kind != NodeKind::Prefix("*")
            || path.projections.as_slice() != [PathProjection::Dereference]
        {
            return Err(Stop::Pending(node));
        }
        self.budget.step(2)?;
        let source = self.value(syntax.children[0])?;
        let ty = source.ty.clone();
        if self.types.retained_contents(&ty, self.budget)?.is_none() {
            return Err(Stop::Pending(node));
        }
        self.bindings
            .named
            .get(path.root)
            .copied()
            .ok_or(Stop::Pending(node))
    }

    fn immutable_named_value(
        &mut self,
        node: NodeId,
    ) -> ResultOf<(&'g DeclarationId, &'a Type<'g>)> {
        self.budget.step(1)?;
        let facts = self.normal_value(node)?;
        let path = facts.path.as_ref().ok_or(Stop::Pending(node))?;
        if self.module.syntax.nodes[node].kind != NodeKind::ValueReference
            || facts.place != TypedPlace::ReadOnly
            || facts.access != Access::Owned
            || facts.binding != Some(path.root)
            || !path.projections.is_empty()
            || facts.refinement.is_some()
        {
            return Err(Stop::Pending(node));
        }
        Ok((path.root, &facts.ty))
    }

    fn original_two_hop_parameter(
        &mut self,
        node: NodeId,
        root: &DeclarationId,
    ) -> ResultOf<OriginalTwoHopBool> {
        if root.kind != DeclarationKind::Parameter {
            return Err(Stop::Pending(node));
        }
        self.budget.step(2)?;
        let descriptor = *self.bindings.named.get(root).ok_or(Stop::Pending(node))?;
        let Some(&RetainedContents::TwoHop(contents)) = self.contract.retained.get(&descriptor)
        else {
            return Err(Stop::Pending(node));
        };
        Ok(OriginalTwoHopBool {
            descriptor,
            contents,
        })
    }

    fn terminal_two_hop_store(
        &mut self,
        node: NodeId,
        left: NodeId,
        rhs: NodeId,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        self.budget.step(1)?;
        let binding = match self.module.syntax.nodes[self.body].children.as_slice() {
            [store] if *store == node => None,
            [binding, store] if *store == node => Some(*binding),
            _ => return Err(Stop::Pending(left)),
        };
        let nodes = &self.module.syntax.nodes;
        self.depth(depth + 1)?;
        let (NodeKind::Prefix("*"), [inner]) = (nodes[left].kind, nodes[left].children.as_slice())
        else {
            return Err(Stop::Pending(left));
        };
        self.depth(depth + 2)?;
        let (NodeKind::Prefix("*"), [parameter]) =
            (nodes[*inner].kind, nodes[*inner].children.as_slice())
        else {
            return Err(Stop::Pending(*inner));
        };
        self.depth(depth + 3)?;
        let (root, parameter_ty) = self.immutable_named_value(*parameter)?;
        let route = self.original_two_hop_parameter(*parameter, root)?;
        let TypeTerm::Reference {
            mutable: true,
            referent: inner_ty,
        } = parameter_ty.as_ref()
        else {
            return Err(Stop::Pending(*parameter));
        };
        let shared_ty = retained_bool_contents_type(inner_ty).ok_or(Stop::Pending(*inner))?;
        for (hop, ty, projections) in [
            (*inner, inner_ty, &[PathProjection::Dereference][..]),
            (
                left,
                shared_ty,
                &[PathProjection::Dereference, PathProjection::Dereference][..],
            ),
        ] {
            let facts = self.normal_value(hop)?;
            if facts.ty != *ty
                || facts.place != TypedPlace::Writable
                || facts.access != Access::Writable
                || facts.refinement.is_some()
                || facts.read_only_projection
                || !facts
                    .path
                    .as_ref()
                    .is_some_and(|path| path.root == root && path.projections == projections)
            {
                return Err(Stop::Pending(hop));
            }
        }
        if let Some(binding) = binding {
            self.budget.step(3)?;
            let (NodeKind::Binding { mutable: false }, [name, literal]) =
                (nodes[binding].kind, nodes[binding].children.as_slice())
            else {
                return Err(Stop::Pending(binding));
            };
            self.depth(depth + 1)?;
            let (NodeKind::Prefix("&"), [flag]) = (nodes[rhs].kind, nodes[rhs].children.as_slice())
            else {
                return Err(Stop::Pending(rhs));
            };
            let TypeTerm::Reference {
                referent: bool_ty, ..
            } = shared_ty.as_ref()
            else {
                return Err(Stop::Pending(rhs));
            };
            self.depth(depth + 2)?;
            let (backing, backing_ty) = self.immutable_named_value(*flag)?;
            if backing_ty != bool_ty
                || self.normal_value(rhs)?.ty != *shared_ty
                || nodes[*name].kind != NodeKind::NamePattern
                || nodes[*literal].kind != NodeKind::Literal
                || self.normal_value(*literal)?.ty != *bool_ty
                || !matches!(self.binding(binding, depth + 1)?, Binding::Name { declaration, .. }
                    if declaration == backing)
            {
                return Err(Stop::Pending(rhs));
            }
        } else {
            self.depth(depth + 1)?;
            let (source, source_ty) = self.immutable_named_value(rhs)?;
            if source_ty != shared_ty || source.kind != DeclarationKind::Parameter {
                return Err(Stop::Pending(rhs));
            }
        }
        let incoming = self.slot(rhs, shared_ty)?;
        let install = self.emit(
            node,
            Action::InstallThroughTwoHop { route, incoming },
            Edges::Next(next),
        )?;
        self.expression(rhs, Some(incoming), install, depth + 1)
    }

    fn check_retained(&mut self, node: NodeId, next: Pc) -> ResultOf<Pc> {
        if self.contract.retained.is_empty() {
            Ok(next)
        } else {
            self.emit(node, Action::CheckRetained, Edges::Next(next))
        }
    }

    pub(super) fn expectation(&mut self, result: &Type<'g>) -> ResultOf<Pc> {
        let root = self.body;
        let [expression] = self.module.syntax.nodes[root].children[..] else {
            return Err(Stop::Pending(root));
        };
        if !matches!(result.as_ref(), TypeTerm::Primitive(p) if p.name() == "bool")
            || self.normal_value(expression)?.ty != *result
        {
            return Err(Stop::Pending(expression));
        }
        let output = self.slot(expression, result)?;
        let finish = self.emit(expression, Action::Export(output), Edges::FinishExpectation)?;
        let (projected, projection_depth) = self.ungroup_expression_at(expression, 1)?;
        if let Some(temporary) = self.temporary_projection(projected, true)? {
            let cleanup = self.cleanup(expression, &[temporary.scratch], finish)?;
            return self.stage_value(
                expression,
                output,
                cleanup,
                Some(temporary),
                projection_depth + 1,
            );
        }
        self.expression(expression, Some(output), finish, 1)
    }

    pub(super) fn startup(&mut self) -> ResultOf<Pc> {
        let root = self.body;
        self.depth(1)?;
        let mut children = Vec::new();
        for &child in &self.module.syntax.nodes[root].children {
            self.budget.step(1)?;
            if !matches!(
                self.module.syntax.nodes[child].kind,
                NodeKind::Export
                    | NodeKind::Function
                    | NodeKind::Import
                    | NodeKind::Record
                    | NodeKind::Enum
                    | NodeKind::Expect
                    | NodeKind::Implementation
            ) {
                self.budget.reserve(1)?;
                children.push(child);
            }
        }
        let end = self.emit(root, Action::None, Edges::FinishStartup)?;
        self.sequence(
            root,
            &children,
            end,
            Exits {
                returning: None,
                looping: None,
            },
            1,
        )
    }

    fn sequence(
        &mut self,
        node: NodeId,
        children: &[NodeId],
        next: Pc,
        exits: Exits,
        depth: usize,
    ) -> ResultOf<Pc> {
        let mut locals = Vec::new();
        let mut prefix = children.len();
        let mut straight = node == self.body;
        let mut forwarding = None;
        let mut ends_program = false;
        for (index, &child) in children.iter().enumerate() {
            self.budget.step(1)?;
            let statement = &self.module.syntax.nodes[child];
            if straight {
                match (statement.kind, statement.children.as_slice()) {
                    (NodeKind::ExpressionStatement, [value])
                        if self.module.syntax.nodes[*value].kind == NodeKind::Call =>
                    {
                        straight = forwarding.replace(*value).is_none();
                    }
                    (
                        NodeKind::ExpressionStatement | NodeKind::Binding { .. } | NodeKind::Return,
                        _,
                    ) => (),
                    _ => straight = false,
                }
            }
            let control = if matches!(statement.kind, NodeKind::Binding { .. }) {
                let initializer = *statement.children.last().unwrap();
                self.declare_binding(child, initializer, &mut locals, depth + 2)?;
                initializer
            } else if let Some(guard) = self.admitted_guard(child)? {
                self.declare_guard_binder(guard, &mut locals)?;
                child
            } else {
                child
            };
            if let Some(facts) = self.fact(&control)
                && !facts.flow.normal
                && !facts.flow.pending
                && self.structurally_diverges(control, depth + 1)?
            {
                prefix = index + 1;
                ends_program = matches!(
                    statement.kind,
                    NodeKind::ExpressionStatement | NodeKind::Block
                ) && facts.flow.diverges
                    && !facts.flow.returns
                    && facts.flow.breaks.is_empty()
                    && facts.flow.continues.is_empty();
                break;
            }
        }
        let exits = Exits {
            returning: exits
                .returning
                .map(|target| self.cleanup_scope(node, &locals, target))
                .transpose()?,
            looping: match exits.looping {
                Some(looping) => Some(Loop {
                    breaks: self.cleanup_scope(node, &locals, looping.breaks)?,
                    continues: self.cleanup_scope(node, &locals, looping.continues)?,
                }),
                None => None,
            },
        };
        let exit_site = if node == self.module.syntax.root && prefix != 0 {
            children[prefix - 1]
        } else {
            node
        };
        let mut tail = if ends_program {
            next
        } else {
            self.cleanup_scope(exit_site, &locals, next)?
        };
        if node == self.body {
            if straight {
                self.delivery.statement =
                    forwarding.map(|call| ForwardingStatement { call, prefix });
            }
            if !locals.is_empty()
                && let Action::EndScope(index) = self.program.code[tail].action
            {
                self.program.body_scope = Some(index);
            }
            tail = self.check_retained(node, tail)?;
        }
        for &child in children[..prefix].iter().rev() {
            tail = self.statement(child, tail, exits, depth + 1)?;
            if node == self.body && self.module.syntax.nodes[child].kind == NodeKind::While {
                let syntax = &self.module.syntax.nodes;
                let [test, inner] = syntax[child].children[..] else {
                    unreachable!()
                };
                let simple = match syntax[inner].children.as_slice() {
                    [] => true,
                    [one] => syntax[*one].kind == NodeKind::Continue,
                    _ => false,
                };
                if simple
                    && let Action::Read { from, into: None } = self.program.code[tail].action
                    && from < u64::BITS as usize
                    && syntax[self.program.slots[from].node].kind == NodeKind::Parameter
                    && let Edges::Next(branch) = self.program.code[tail].edges
                    && self.program.code[branch].node == test
                    && matches!(
                        self.program.code[branch].edges,
                        Edges::Branch { .. } | Edges::BranchOn { .. }
                    )
                {
                    self.delivery.list_delivery_loop = Some(ListDeliveryLoop { node: child, test });
                }
            }
        }
        Ok(tail)
    }

    pub(super) fn statement(
        &mut self,
        node: NodeId,
        next: Pc,
        exits: Exits,
        depth: usize,
    ) -> ResultOf<Pc> {
        let parent = std::mem::replace(&mut self.statement_exits, exits);
        let out = self.statement_lower(node, next, exits, depth);
        self.statement_exits = parent;
        out
    }

    fn statement_lower(
        &mut self,
        node: NodeId,
        next: Pc,
        exits: Exits,
        depth: usize,
    ) -> ResultOf<Pc> {
        self.depth(depth)?;
        let syntax = &self.module.syntax.nodes[node];
        let children = &syntax.children;
        match syntax.kind {
            NodeKind::Block => self.sequence(node, children, next, exits, depth),
            NodeKind::Function => Ok(next),
            NodeKind::Binding { .. } => {
                let value = *children.last().unwrap();
                let binding = self.binding(node, depth + 1)?;
                let (initializer, initializer_depth) =
                    self.ungroup_expression_at(value, depth + 1)?;
                if self.propagates_directly(initializer)? {
                    let into = match binding {
                        Binding::Discard => None,
                        Binding::Name { declaration, .. } => {
                            Some(self.binding_destination(node, declaration)?.0)
                        }
                        _ => return Err(Stop::Pending(node)),
                    };
                    return self.propagate(
                        initializer,
                        into,
                        next,
                        exits.returning.ok_or(Stop::Pending(initializer))?,
                        initializer_depth,
                        true,
                    );
                }
                if let Some(call) = self.check_value_call_propagation(
                    initializer,
                    matches!(binding, Binding::Name { .. }),
                    exits.returning,
                    initializer_depth,
                )? {
                    let into = match binding {
                        Binding::Discard => None,
                        Binding::Name { declaration, .. } => {
                            Some(self.binding_destination(node, declaration)?.0)
                        }
                        _ => return Err(Stop::Pending(node)),
                    };
                    return self.lower_propagating_value_call(
                        node,
                        call,
                        into,
                        next,
                        initializer_depth,
                    );
                }
                match binding {
                    Binding::Discard => self.discard(node, value, next, depth + 1),
                    Binding::Name {
                        declaration, ty, ..
                    } => {
                        if matches!(ty.as_ref(), TypeTerm::Tuple(_))
                            && !self.bindings.nested_tuple_bindings.is_empty()
                        {
                            self.budget.step(1)?;
                            if let Some(&TupleBinding {
                                root: into,
                                initializer: from,
                            }) = self.bindings.nested_tuple_bindings.get(declaration)
                            {
                                return self.expression_with_proof(
                                    value,
                                    Some(into),
                                    next,
                                    depth + 1,
                                    Some(ExpressionProof::NestedTupleSource(from)),
                                );
                            }
                        }
                        let (into, nested) = self.binding_destination(node, declaration)?;
                        if nested && !self.construction_propagates(initializer)? {
                            return self.expression_with_proof(
                                value,
                                Some(into),
                                next,
                                depth + 1,
                                Some(ExpressionProof::NestedRecordConstruction),
                            );
                        }
                        self.budget.step(1)?;
                        if self.module.syntax.nodes[initializer].kind == NodeKind::Construction {
                            if let Some(entry) = self.initialize_propagating_record(
                                initializer,
                                into,
                                next,
                                exits.returning,
                                initializer_depth,
                            )? {
                                return Ok(entry);
                            }
                            return self.expression_with_proof(
                                value,
                                Some(into),
                                next,
                                depth + 1,
                                Some(ExpressionProof::NamedRecordRebuild),
                            );
                        }
                        if self.module.syntax.nodes[initializer].kind == NodeKind::Bracket
                            && let Some(entry) = self.initialize_propagating_tuple(
                                initializer,
                                into,
                                next,
                                exits.returning,
                                initializer_depth,
                            )?
                        {
                            return Ok(entry);
                        }
                        if matches!(
                            self.module.syntax.nodes[initializer].kind,
                            NodeKind::Prefix("*" | "&")
                        ) && let Some(entry) = self.binding_temporary_borrow(
                            node,
                            initializer,
                            into,
                            next,
                            initializer_depth,
                        )? {
                            return Ok(entry);
                        }
                        let temporary = self.temporary_projection(initializer, false)?;
                        let tail = if let Some(temp) = temporary {
                            self.cleanup(node, &[temp.scratch], next)?
                        } else {
                            next
                        };
                        self.stage_named_transfer(value, into, tail, temporary, depth + 1, false)
                    }
                    Binding::IrrefutableProduct {
                        facts,
                        access,
                        nested_reborrow,
                        ..
                    } => {
                        let record = exits
                            .returning
                            .filter(|_| {
                                access == Access::Owned
                                    && self.module.syntax.nodes[initializer].kind
                                        == NodeKind::Construction
                            })
                            .map(|returning| ExpressionProof::PatternRecord {
                                constructor: initializer,
                                returning,
                                depth: initializer_depth,
                            });
                        self.bind_product(
                            node,
                            facts,
                            (access, nested_reborrow),
                            record,
                            next,
                            depth + 1,
                        )
                    }
                    Binding::IrrefutableVariant {
                        source,
                        from,
                        binder,
                    } => self.bind_narrow_variant(node, source, from, binder, next, depth + 1),
                }
            }
            NodeKind::ExpressionStatement => {
                self.expression_statement(node, children[0], next, exits, depth)
            }
            NodeKind::Assignment("+=")
            | NodeKind::Assignment("-=")
            | NodeKind::Assignment("*=")
            | NodeKind::Assignment("/=")
            | NodeKind::Assignment("%=") => self.compound_assignment(node, next, depth),
            NodeKind::Assignment("=") => {
                let (left, value) = (children[0], children[1]);
                self.budget.step(1)?;
                let facts = self.value(left)?;
                if let Some(path) = &facts.path
                    && path.projections.as_slice() == [PathProjection::Dereference]
                {
                    let descriptor = self.bool_deref_descriptor_slot(left, path)?;
                    self.budget.step(1)?;
                    let ty = &self.value(value)?.ty;
                    let incoming = self.slot(value, ty)?;
                    let install = self.emit(
                        node,
                        Action::InstallThrough {
                            descriptor,
                            incoming,
                        },
                        Edges::Next(next),
                    )?;
                    return self.expression(value, Some(incoming), install, depth + 1);
                }
                if facts.path.as_ref().is_some_and(|path| {
                    path.projections.as_slice()
                        == [PathProjection::Dereference, PathProjection::Dereference]
                }) {
                    return self.terminal_two_hop_store(node, left, value, next, depth);
                }
                let (target, source) = self.assignment_target(left, facts, value, depth + 1)?;
                if self.program.slots[target].reference_option.is_some()
                    || matches!(
                        self.program.slots[target].cleanup,
                        StorageCleanup::DisposeListI32(_)
                            | StorageCleanup::DisposeList(_)
                            | StorageCleanup::DisposeListText(_)
                    )
                    || self.program.slots[target].projection.is_some()
                        && self.program.slots[target].guard_release().is_some()
                {
                    return Err(Stop::Pending(left));
                }
                let (incoming, temporary) = if let AssignmentPlan::NestedTuple(from) = source {
                    (self.clone_region(from, value)?, None)
                } else if let AssignmentPlan::StagedNestedRecord(incoming) = source {
                    (incoming, None)
                } else {
                    let ty = if let AssignmentPlan::Exact(ty)
                    | AssignmentPlan::NestedRecordLeaf { ty, .. } = source
                    {
                        ty
                    } else {
                        self.budget.step(1)?;
                        let value_facts = self.value(value)?;
                        if let TypeTerm::Variant { parent, .. } = value_facts.ty.as_ref()
                            && **parent == *facts.ty
                        {
                            &facts.ty
                        } else {
                            &value_facts.ty
                        }
                    };
                    let incoming = self.slot(value, ty)?;
                    let initializer = self.ungroup(value)?;
                    (incoming, self.temporary_projection(initializer, false)?)
                };
                let next = if let Some(temp) = temporary {
                    self.cleanup(node, &[temp.scratch], next)?
                } else {
                    next
                };
                let install = self.emit(
                    node,
                    Action::Install { target, incoming },
                    Edges::Next(next),
                )?;
                let displace = self.emit(
                    node,
                    Action::Displace { target, incoming },
                    Edges::Next(install),
                )?;
                if let AssignmentPlan::NestedTuple(from) = source {
                    return self.expression_with_proof(
                        value,
                        Some(incoming),
                        displace,
                        depth + 1,
                        Some(ExpressionProof::NestedTupleSource(from)),
                    );
                }
                let proof = self.rebuild_transfer_proof(value)?;
                let stage = self.stage_named_transfer(
                    value,
                    incoming,
                    displace,
                    temporary,
                    depth + 1,
                    proof,
                )?;
                if let AssignmentPlan::NestedRecordLeaf { child, .. } = source {
                    return self.emit(
                        node,
                        Action::CheckNestedFieldBase(child),
                        Edges::Next(stage),
                    );
                }
                Ok(stage)
            }
            NodeKind::Return => {
                let (_, result) = self.contract.return_contract.ok_or(Stop::Pending(node))?;
                let returning =
                    self.check_retained(node, exits.returning.ok_or(Stop::Pending(node))?)?;
                if let Some(&value) = children.first() {
                    if let Some(CallableFrame { output, .. }) = self.contract.callable_frame {
                        let checked = self.emit(
                            node,
                            Action::CheckCallableReturn(output),
                            Edges::Next(returning),
                        )?;
                        let proof = self.rebuild_transfer_proof(value)?;
                        return self.stage_named_transfer(
                            value,
                            output,
                            checked,
                            None,
                            depth + 1,
                            proof,
                        );
                    }
                    if matches!(result.as_ref(), TypeTerm::Primitive(p) if p.name() == "void") {
                        return self.expression_statement(node, value, returning, exits, depth);
                    }
                    let facts = self.value(value)?;
                    if self.types.is_list_i32(result) || self.types.is_list_text(result) {
                        return Err(Stop::Pending(value));
                    }
                    let lookup = self.list_element_lookup(facts).is_some()
                        || facts.call.as_deref().is_some_and(|call| {
                            self.types.reference_option(&facts.ty)
                                && self.list_lookup_callee(call).is_some()
                        });
                    if !lookup && facts.call.is_some() && self.types.reference_option(&facts.ty) {
                        return Err(Stop::Pending(value));
                    }
                    let ty = facts.ty.clone();
                    let tuple_source = self.nested_tuple_transfer_source(value, result)?;
                    let mut forwarded = false;
                    let output = if let Some(from) = tuple_source {
                        self.clone_region(from, value)?
                    } else if let Some(slot) = self.nested_transfer_slot(value, value, result)? {
                        slot
                    } else if let Some(slot) = self.scoped_result_destination(value, value, &ty)? {
                        slot
                    } else if self.types.text_error_result_role(&ty).is_some()
                        && self.fact(&value).is_none_or(|fact| fact.flow.returns)
                    {
                        return Err(Stop::Pending(value));
                    } else if let Some(slot) = self.forwarded_result_slot(value, &ty)? {
                        forwarded = true;
                        slot
                    } else if lookup {
                        self.list_element_option_slot(value, &ty)?
                    } else {
                        self.slot(value, &ty)?
                    };
                    if self.program.slots[output].contains_guard() {
                        return Err(Stop::Pending(value));
                    }
                    let export = self.emit(node, Action::Export(output), Edges::Next(returning))?;
                    if let Some(from) = tuple_source {
                        return self.expression_with_proof(
                            value,
                            Some(output),
                            export,
                            depth + 1,
                            Some(ExpressionProof::NestedTupleSource(from)),
                        );
                    }
                    let projected = self.ungroup(value)?;
                    if let Some(entry) =
                        self.borrowed_temporary_field(node, projected, output, export, depth + 1)?
                    {
                        return Ok(entry);
                    }
                    let temporary = self.temporary_projection(projected, true)?;
                    let finish = if let Some(temp) = temporary {
                        self.cleanup(node, &[temp.scratch], export)?
                    } else {
                        export
                    };
                    let outer = self.result_call;
                    self.result_call = forwarded.then_some(projected);
                    let proof = self.rebuild_transfer_proof(value)?;
                    let staged = self.stage_named_transfer(
                        value,
                        output,
                        finish,
                        temporary,
                        depth + 1,
                        proof,
                    );
                    self.result_call = outer;
                    staged
                } else {
                    Ok(returning)
                }
            }
            NodeKind::IfStatement => {
                let cond = children[0];
                let facts = self.value(cond)?;
                let postfix = self.admits_bool_postfix(self.written_root(cond));
                let (can_be_true, can_be_false) =
                    if postfix && !self.fact(&cond).is_some_and(|f| f.flow.normal) {
                        (false, false)
                    } else {
                        Self::feasible_outcomes(facts)
                    };
                let parent = self.delivery.retaining_gate_values;
                let yes = if can_be_true {
                    self.delivery
                        .refine_retaining_gate(self.module, cond, facts, true);
                    let yes = self.statement(children[1], next, exits, depth + 1)?;
                    self.delivery.retaining_gate_values = parent;
                    yes
                } else {
                    next
                };
                let no = if let Some(&alternate) = children.get(2).filter(|_| can_be_false) {
                    self.delivery
                        .refine_retaining_gate(self.module, cond, facts, false);
                    let no = self.statement(alternate, next, exits, depth + 1)?;
                    self.delivery.retaining_gate_values = parent;
                    no
                } else {
                    next
                };
                if postfix {
                    let returning = exits.returning.ok_or(Stop::Pending(cond))?;
                    return self.propagate_condition(cond, yes, no, returning, depth + 1);
                }
                self.condition(cond, yes, no, depth + 1)
            }
            NodeKind::While => {
                let cond = children[0];
                let facts = self.value(cond)?;
                let (can_be_true, _) = Self::feasible_outcomes(facts);
                let exits_loop = !(facts.boolean == Some(BooleanSet::TRUE)
                    && self.is_true_token(cond, depth + 1)?);
                let yes = if can_be_true {
                    let parent = self.delivery.retaining_gate_values;
                    self.delivery
                        .refine_retaining_gate(self.module, cond, facts, true);
                    let backedge = self.emit(
                        node,
                        Action::BudgetBackedge {
                            forwarding_possible: self.delivery.retaining_gate_values.any(),
                        },
                        Edges::End,
                    )?;
                    let looping = Some(Loop {
                        breaks: next,
                        continues: backedge,
                    });
                    let outer = std::mem::replace(&mut self.in_loop, true);
                    let yes = self.statement(
                        children[1],
                        backedge,
                        Exits { looping, ..exits },
                        depth + 1,
                    );
                    self.in_loop = outer;
                    let yes = yes?;
                    self.delivery.retaining_gate_values = parent;
                    let head = self.while_condition(cond, yes, next, exits_loop, depth + 1)?;
                    self.program.code[backedge].edges = Edges::Next(head);
                    return Ok(head);
                } else {
                    next
                };
                self.while_condition(cond, yes, next, exits_loop, depth + 1)
            }
            NodeKind::For => self.owned_list_iteration(node, next, exits, depth),
            NodeKind::Guard => self.guard(node, next, exits, depth),
            NodeKind::Break => Ok(exits.looping.ok_or(Stop::Pending(node))?.breaks),
            NodeKind::Continue => Ok(exits.looping.ok_or(Stop::Pending(node))?.continues),
            _ => Err(Stop::Pending(node)),
        }
    }

    fn borrowed_temporary_field(
        &mut self,
        statement: NodeId,
        value: NodeId,
        output: Slot,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Option<Pc>> {
        let facts = self.value(value)?;
        let Some((base, Projection::Field(field))) = projection(facts) else {
            return Ok(None);
        };
        if facts.path.is_some()
            || facts.access != Access::ReadOnly
            || !matches!(facts.ty.as_ref(), TypeTerm::Primitive(_))
            || owns_text(&facts.ty)
        {
            return Ok(None);
        }
        let nodes = &self.module.syntax.nodes;
        let peel = |mut node: NodeId| {
            while nodes[node].kind == NodeKind::Group {
                node = nodes[node].children[0];
            }
            node
        };
        let borrow = peel(base);
        if nodes[borrow].kind != NodeKind::Prefix("&") {
            return Ok(None);
        }
        let call_node = peel(nodes[borrow].children[0]);
        if nodes[call_node].kind != NodeKind::Call {
            return Ok(None);
        }
        let produced = self.value(call_node)?;
        let Some(call) = produced.call.as_deref() else {
            return Ok(None);
        };
        if produced.path.is_some()
            || produced.access != Access::Owned
            || !matches!(produced.ty.as_ref(), TypeTerm::Nominal { .. })
        {
            return Ok(None);
        }
        if self.scalar_record_with_custom_disposer(&produced.ty) {
            return Err(Stop::Pending(value));
        }
        if !self.scalar_record(&produced.ty)? {
            return Ok(None);
        }
        let (borrow, depth) = self.ungroup_expression_at(base, depth + 1)?;
        let (call_node, _) =
            self.ungroup_expression_at(self.module.syntax.nodes[borrow].children[0], depth + 1)?;
        let descriptor = self.normal_value(borrow)?;
        if !matches!(descriptor.ty.as_ref(), TypeTerm::Reference { mutable: false, referent } if *referent == produced.ty)
        {
            return Err(Stop::Pending(value));
        }
        let (_, result) = self.direct_application_signature(call_node, call)?;
        if result != &produced.ty {
            return Err(Stop::Pending(value));
        }
        let backing = self.slot(call_node, &produced.ty)?;
        if self.program.slots[backing].custom_disposer.is_some()
            || self.program.slots[backing].moves
            || self.program.slots[backing].contains_guard()
        {
            return Err(Stop::Pending(value));
        }
        self.program.slots[backing].scalar_borrow_temporary = true;
        let member = self.field(value, backing, &field.id)?;
        let Some(projection) = self.program.slots[member].projection else {
            return Err(Stop::Pending(value));
        };
        let holder = self.slot(borrow, &descriptor.ty)?;
        self.program.slots[holder].scalar_borrow_temporary = true;
        let finish = self.cleanup(statement, &[backing, holder], next)?;
        let action = Action::BindBorrowedMember {
            descriptor: holder,
            projection: self.place_steps(vec![projection])?,
            into: output,
            binding: BorrowedMemberBinding::CopyScalar,
        };
        let read = self.emit(value, action, Edges::Next(finish))?;
        let take = self.emit(
            borrow,
            Action::Borrow {
                from: backing,
                into: holder,
                exclusive: false,
                retained_target: false,
            },
            Edges::Next(read),
        )?;
        self.expression(call_node, Some(backing), take, depth + 1)
            .map(Some)
    }

    fn binding_temporary_borrow(
        &mut self,
        statement: NodeId,
        root: NodeId,
        into: Slot,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Option<Pc>> {
        let (read, borrow, depth) = if self.module.syntax.nodes[root].kind == NodeKind::Prefix("*")
        {
            let (borrow, depth) =
                self.ungroup_expression_at(self.module.syntax.nodes[root].children[0], depth + 1)?;
            (Some(root), borrow, depth)
        } else {
            (None, root, depth)
        };
        let syntax = &self.module.syntax.nodes[borrow];
        if syntax.kind != NodeKind::Prefix("&") {
            return Ok(None);
        }
        let producer = syntax.children[0];
        let (call_node, _) = self.ungroup_expression_at(producer, depth + 1)?;
        if self.module.syntax.nodes[call_node].kind != NodeKind::Call {
            return Ok(None);
        }
        self.budget.step(1)?;
        let produced = self.value(call_node)?;
        let Some(call) = produced.call.as_deref() else {
            return Ok(None);
        };
        let descriptor = self.normal_value(borrow)?;
        let shared_view = matches!(descriptor.ty.as_ref(), TypeTerm::Reference { mutable: false, referent } if *referent == produced.ty);
        if produced.path.is_some() || produced.access != Access::Owned || !shared_view {
            return Ok(None);
        }
        let boolean = matches!(produced.ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "bool");
        if !boolean {
            if read.is_some() {
                return Ok(None);
            }
            if self.scalar_record_with_custom_disposer(&produced.ty) {
                return Err(Stop::Pending(call_node));
            }
            if !self.scalar_record(&produced.ty)? {
                return Ok(None);
            }
            let (_, result) = self.direct_application_signature(call_node, call)?;
            if result != &produced.ty {
                return Err(Stop::Pending(call_node));
            }
        } else {
            if let Some(read) = read
                && self.normal_value(read)?.ty != produced.ty
            {
                return Ok(None);
            }
            self.check_exact_primitive_call(call_node, call, &produced.ty)?;
            let cleanup = self.types.typed.primitive_protection();
            self.budget.step(cleanup.len())?;
            if !cleanup.iter().any(|scope| {
                Some(scope.family) == self.types.dispose
                    && scope.role == PrimitiveRole::Dispose
                    && scope.primitive.name() == "bool"
                    && scope.coverage == PrimitiveCoverage::Clear
                    && scope.required_winner.is_some()
            }) {
                return Err(Stop::Pending(call_node));
            }
        }

        let backing = self.slot(call_node, &produced.ty)?;
        if !boolean
            && (self.program.slots[backing].custom_disposer.is_some()
                || self.program.slots[backing].moves
                || self.program.slots[backing].contains_guard())
        {
            return Err(Stop::Pending(call_node));
        }
        self.program.slots[backing].scalar_borrow_temporary = true;
        let (holder, after_borrow) = if let Some(read) = read {
            let holder = self.slot(borrow, &descriptor.ty)?;
            self.program.slots[holder].scalar_borrow_temporary = true;
            let finish = self.cleanup(statement, &[backing, holder], next)?;
            let observe = self.emit(
                read,
                Action::Dereference {
                    from: holder,
                    path: PlaceSteps::root(),
                    into: Some(into),
                    explicit_copy: true,
                },
                Edges::Next(finish),
            )?;
            (holder, observe)
        } else {
            (into, self.cleanup(statement, &[backing], next)?)
        };
        let take = self.emit(
            borrow,
            Action::Borrow {
                from: backing,
                into: holder,
                exclusive: false,
                retained_target: false,
            },
            Edges::Next(after_borrow),
        )?;
        self.expression(producer, Some(backing), take, depth + 1)
            .map(Some)
    }

    fn ungroup_expression_at(
        &mut self,
        mut node: NodeId,
        mut depth: usize,
    ) -> ResultOf<(NodeId, usize)> {
        loop {
            self.depth(depth)?;
            let syntax = &self.module.syntax.nodes[node];
            if syntax.kind != NodeKind::Group {
                return Ok((node, depth));
            }
            node = syntax.children[0];
            depth += 1;
        }
    }

    fn temporary_projection(
        &mut self,
        node: NodeId,
        allow_field: bool,
    ) -> ResultOf<Option<ProjectedTemporary>> {
        self.budget.step(1)?;
        self.temporary_projection_with_facts(node, self.value(node)?, allow_field)
    }

    fn projection_over_built_source(&mut self, node: NodeId, peel_groups: bool) -> ResultOf<bool> {
        let mut cur = node;
        for _ in 0..=crate::analysis::typed::SCALAR_RECORD_DEPTH {
            self.budget.step(1)?;
            while peel_groups && self.module.syntax.nodes[cur].kind == NodeKind::Group {
                let [child] = self.module.syntax.nodes[cur].children.as_slice() else {
                    return Ok(false);
                };
                cur = *child;
            }
            let kind = self.module.syntax.nodes[cur].kind;
            if kind == NodeKind::Construction || kind == NodeKind::Call {
                return Ok(true);
            }
            let facts = self.value(cur)?;
            let Some((base, _)) = projection(facts) else {
                return Ok(false);
            };
            cur = base;
        }
        Ok(false)
    }

    fn projection_over_construction(&mut self, node: NodeId, peel_groups: bool) -> ResultOf<bool> {
        let mut cur = node;
        for _ in 0..=crate::analysis::typed::SCALAR_RECORD_DEPTH {
            self.budget.step(1)?;
            while peel_groups && self.module.syntax.nodes[cur].kind == NodeKind::Group {
                let [child] = self.module.syntax.nodes[cur].children.as_slice() else {
                    return Ok(false);
                };
                cur = *child;
            }
            if self.module.syntax.nodes[cur].kind == NodeKind::Construction {
                return Ok(true);
            }
            let facts = self.value(cur)?;
            let Some((base, _)) = projection(facts) else {
                return Ok(false);
            };
            cur = base;
        }
        Ok(false)
    }

    fn temporary_projection_with_facts(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        allow_field: bool,
    ) -> ResultOf<Option<ProjectedTemporary>> {
        if facts.path.is_some() || facts.access != Access::Owned {
            return Ok(None);
        }
        let Some((base, projection)) = projection(facts) else {
            return Ok(None);
        };
        if !allow_field && matches!(projection, Projection::Field(_)) {
            return Ok(None);
        }
        self.budget.step(1)?;
        let ty = self.value(base)?.ty.clone();
        let scratch = if self.projection_over_construction(base, false)?
            && self.types.record_fields(ty.as_ref()).is_some()
        {
            self.nested_record_region_at(base, &ty, 0, false)?
                .ok_or(Stop::Pending(node))?
        } else {
            self.slot(base, &ty)?
        };
        let member = self.member(node, scratch, projection)?;
        Ok(Some(ProjectedTemporary {
            site: node,
            base,
            scratch,
            member,
        }))
    }

    fn stage_named_transfer(
        &mut self,
        value: NodeId,
        into: Slot,
        next: Pc,
        temporary: Option<ProjectedTemporary>,
        depth: usize,
        rebuild: bool,
    ) -> ResultOf<Pc> {
        if temporary.is_some() {
            self.stage_value(value, into, next, temporary, depth)
        } else {
            let proof = if rebuild {
                ExpressionProof::NamedRecordRebuild
            } else {
                ExpressionProof::NamedNestedTupleLeaf
            };
            self.expression_with_proof(value, Some(into), next, depth, Some(proof))
        }
    }

    fn rebuild_transfer_proof(&mut self, value: NodeId) -> ResultOf<bool> {
        let ungrouped = self.ungroup(value)?;
        if self.module.syntax.nodes[ungrouped].kind == NodeKind::Construction {
            let facts = self.value(ungrouped)?;
            if let Some(DataExpression::Construction(data)) = facts.data.as_ref()
                && data.base.is_some()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn stage_value(
        &mut self,
        value: NodeId,
        into: Slot,
        next: Pc,
        temporary: Option<ProjectedTemporary>,
        depth: usize,
    ) -> ResultOf<Pc> {
        if let Some(temp) = temporary {
            let read = self.emit(
                temp.site,
                Action::Read {
                    from: temp.member,
                    into: Some(into),
                },
                Edges::Next(next),
            )?;
            self.expression(temp.base, Some(temp.scratch), read, depth)
        } else {
            self.expression(value, Some(into), next, depth)
        }
    }

    fn expression_statement(
        &mut self,
        node: NodeId,
        value: NodeId,
        next: Pc,
        exits: Exits,
        depth: usize,
    ) -> ResultOf<Pc> {
        let (expression, expression_depth) = self.ungroup_expression_at(value, depth + 1)?;
        if self.propagates_directly(expression)? {
            let returning = exits.returning.ok_or(Stop::Pending(expression))?;
            self.propagate(expression, None, next, returning, expression_depth, true)
        } else if let Some(call) =
            self.check_value_call_propagation(expression, true, exits.returning, expression_depth)?
        {
            self.lower_propagating_value_call(node, call, None, next, expression_depth)
        } else if let Some((facts, call)) = self.output_call_statement(expression) {
            self.call_output(expression, facts, call, None, next, expression_depth)
        } else if self.in_failure
            && let Some(facts) = self.diverging_call_statement(expression)
        {
            self.call(expression, facts, None, next, expression_depth, None)
        } else if self.fact(&expression).is_some_and(|fact| match &fact.kind {
            NodeFactKind::Expression(inner) => {
                matches!(inner.data, Some(DataExpression::Match(_)))
                    && !fact.flow.pending
                    && !flows_normally(&fact.flow)
            }
            _ => false,
        }) {
            let facts = self.value(expression)?;
            let void_never = matches!(
                facts.ty.as_ref(),
                TypeTerm::Primitive(p) if p.name() == "void" || p.name() == "never"
            );
            let (into, arm_next) = if void_never {
                (None, next)
            } else {
                let slot = self.slot(expression, &facts.ty)?;
                let end = if self.program.slots[slot].needs_boundary_cleanup() {
                    self.cleanup(expression, &[slot], next)?
                } else {
                    self.emit(expression, Action::End(slot), Edges::Next(next))?
                };
                (Some(slot), end)
            };
            self.match_expression(expression, facts, into, arm_next, expression_depth)
        } else {
            self.discard(node, value, next, depth + 1)
        }
    }

    fn discard(
        &mut self,
        statement: NodeId,
        value: NodeId,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let facts = self.value(value)?;
        let ty = facts.ty.clone();
        let slot = self.slot(value, &ty)?;
        if matches!(
            self.program.slots[slot].cleanup,
            StorageCleanup::FreshBoolResult(_)
        ) && facts.path.is_none()
        {
            self.program.slots[slot].cleanup = StorageCleanup::Unlowered;
        }
        let end = if self.program.slots[slot].needs_boundary_cleanup() {
            self.cleanup(statement, &[slot], next)?
        } else {
            self.emit(statement, Action::End(slot), Edges::Next(next))?
        };
        self.expression(value, Some(slot), end, depth)
    }

    fn ungroup(&mut self, mut node: NodeId) -> ResultOf<NodeId> {
        while matches!(
            self.module.syntax.nodes[node].kind,
            NodeKind::Group | NodeKind::GroupPattern
        ) {
            self.budget.step(1)?;
            node = self.module.syntax.nodes[node].children[0];
        }
        Ok(node)
    }

    fn outcomes(facts: &ExpressionFacts<'_>) -> (bool, bool) {
        facts
            .boolean
            .map_or((true, true), |b| (b.can_be_true(), b.can_be_false()))
    }

    fn structurally_diverges(&mut self, node: NodeId, depth: usize) -> ResultOf<bool> {
        let nodes = &self.module.syntax.nodes;
        if !matches!(
            nodes[node].kind,
            NodeKind::Block | NodeKind::IfStatement | NodeKind::While
        ) {
            return Ok(true);
        }
        self.budget.step(1)?;
        if let Some(&(diverges, reached_at)) = self.divergence.get(&node) {
            debug_assert_eq!(
                depth, reached_at,
                "a hit charges no depth, so a node must be reached from one depth only"
            );
            return Ok(diverges);
        }
        let diverges = self.walk_divergence(node, depth)?;
        self.budget.reserve(1)?;
        self.divergence.insert(node, (diverges, depth));
        Ok(diverges)
    }

    fn walk_divergence(&mut self, node: NodeId, depth: usize) -> ResultOf<bool> {
        let nodes = &self.module.syntax.nodes;
        let children = nodes[node].children.as_slice();
        self.depth(depth)?;
        match nodes[node].kind {
            NodeKind::Block => {
                for &child in children {
                    if self.child_diverges(child, depth + 1)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            NodeKind::IfStatement => {
                self.budget.step(1)?;
                if self.fact(&children[0]).is_some_and(|f| !f.flow.normal) {
                    return Ok(true);
                }
                Ok(children.len() == 3
                    && self.child_diverges(children[1], depth + 1)?
                    && self.child_diverges(children[2], depth + 1)?)
            }
            NodeKind::While => {
                self.budget.step(1)?;
                if self.fact(&children[0]).is_some_and(|f| !f.flow.normal) {
                    return Ok(true);
                }
                self.is_true_token(children[0], depth + 1)
            }
            _ => Ok(true),
        }
    }

    fn child_diverges(&mut self, child: NodeId, depth: usize) -> ResultOf<bool> {
        self.budget.step(1)?;
        match self.fact(&child) {
            None => Ok(true),
            Some(facts) if facts.flow.normal => Ok(false),
            Some(_) => self.structurally_diverges(child, depth),
        }
    }

    fn feasible_outcomes(facts: &ExpressionFacts<'_>) -> (bool, bool) {
        match facts.boolean {
            Some(set) if set == BooleanSet::EMPTY => (false, false),
            _ => (true, true),
        }
    }

    fn is_true_token(&mut self, mut node: NodeId, mut depth: usize) -> ResultOf<bool> {
        while self.module.syntax.nodes[node].kind == NodeKind::Group {
            self.depth(depth)?;
            node = self.module.syntax.nodes[node].children[0];
            depth += 1;
        }
        if self.module.syntax.nodes[node].kind != NodeKind::Literal {
            return Ok(false);
        }
        let literal = self.value(node)?.literal;
        Ok(literal.map(|literal| literal.value) == Some(LiteralValue::Boolean(true)))
    }

    fn condition(&mut self, node: NodeId, yes: Pc, no: Pc, depth: usize) -> ResultOf<Pc> {
        let (branch, slot, named) = self.branch_named(node, yes, no, depth)?;
        if named {
            return Ok(branch);
        }
        self.expression(node, slot, branch, depth + 1)
    }

    fn while_condition(
        &mut self,
        node: NodeId,
        yes: Pc,
        no: Pc,
        exits: bool,
        depth: usize,
    ) -> ResultOf<Pc> {
        let (branch, slot, named) = if exits {
            self.branch_named(node, yes, no, depth)?
        } else {
            self.value(node)?;
            let head = self.emit(node, Action::None, Edges::Next(yes))?;
            (head, None, false)
        };
        if named {
            return Ok(branch);
        }
        self.expression(node, slot, branch, depth + 1)
    }

    fn branch(&mut self, node: NodeId, yes: Pc, no: Pc) -> ResultOf<Pc> {
        let edges = match Self::feasible_outcomes(self.value(node)?) {
            (false, true) => Edges::Next(no),
            (true, false) => Edges::Next(yes),
            (true, true) => Edges::Branch { yes, no },
            (false, false) => return Err(Stop::Pending(node)),
        };
        self.emit(node, Action::None, edges)
    }

    fn branch_named(
        &mut self,
        node: NodeId,
        yes: Pc,
        no: Pc,
        depth: usize,
    ) -> ResultOf<(Pc, Option<Slot>, bool)> {
        let facts = self.value(node)?;
        let edges = match Self::feasible_outcomes(facts) {
            (false, true) => Edges::Next(no),
            (true, false) => Edges::Next(yes),
            (true, true) => Edges::Branch { yes, no },
            (false, false) => return Err(Stop::Pending(node)),
        };
        let Edges::Branch { yes, no } = edges else {
            let pc = self.emit(node, Action::None, edges)?;
            return Ok((pc, None, false));
        };
        let shape = self.condition_shape(node);
        if self.module.syntax.nodes[shape].kind == NodeKind::ValueReference {
            let term = self.emit(node, Action::None, Edges::Branch { yes, no })?;
            let read = self.expression(node, None, term, depth + 1)?;
            if let Action::Read { from, into: None } = self.program.code[read].action {
                self.program.code[term].edges = Edges::BranchOn {
                    test: from,
                    yes,
                    no,
                };
                return Ok((read, None, true));
            }
            return Err(Stop::Pending(node));
        }
        let named_slot = match self.lowered_form(shape) {
            Some(LoweringForm::Literal | LoweringForm::Comparison) => true,
            Some(LoweringForm::NotBool | LoweringForm::BoolLogic) => {
                !self.expression_certainly_refused(shape)
            }
            Some(LoweringForm::CallForm) => !self.call_arguments_certainly_refused(shape),
            Some(LoweringForm::ProjectionRead) => self.admitted_condition_projection(shape)?,
            Some(
                LoweringForm::Grouped
                | LoweringForm::Arithmetic
                | LoweringForm::Negate
                | LoweringForm::IndexRead
                | LoweringForm::Template
                | LoweringForm::Value
                | LoweringForm::Borrow
                | LoweringForm::DerefScalar
                | LoweringForm::DerefOther
                | LoweringForm::IfExpression
                | LoweringForm::MatchExpression
                | LoweringForm::ListLiteral
                | LoweringForm::TupleMembers
                | LoweringForm::ConstructionForm
                | LoweringForm::Closure
                | LoweringForm::PipeCall,
            )
            | None => false,
        };
        if named_slot {
            let slot =
                self.allocate_slot((node, &facts.ty), true, StorageCleanup::Unlowered, None)?;
            let pc = self.emit(
                node,
                Action::None,
                Edges::BranchOn {
                    test: slot,
                    yes,
                    no,
                },
            )?;
            return Ok((pc, Some(slot), false));
        }
        let pc = self.emit(node, Action::None, Edges::Branch { yes, no })?;
        Ok((pc, None, false))
    }

    fn condition_shape(&self, node: NodeId) -> NodeId {
        let mut node = node;
        while self.module.syntax.nodes[node].kind == NodeKind::Group {
            node = self.module.syntax.nodes[node].children[0];
        }
        node
    }

    fn propagate_condition(
        &mut self,
        node: NodeId,
        yes: Pc,
        no: Pc,
        returning: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let (postfix, postfix_depth) = self.ungroup_expression_at(node, depth + 1)?;
        let checked = self.checked_propagation(postfix, self.value(postfix)?, postfix_depth)?;
        let flow = &self.fact(&postfix).ok_or(Stop::Pending(postfix))?.flow;
        if flow.pending
            || flow.normal != checked.exit.can_continue
            || flow.returns != checked.exit.can_return
        {
            return Err(Stop::Pending(postfix));
        }
        let branch = if checked.exit.can_continue {
            self.branch(node, yes, no)?
        } else {
            no
        };
        self.depth(postfix_depth)?;
        self.lower_checked_propagation(postfix, None, branch, returning, postfix_depth, checked)
    }

    fn expression(
        &mut self,
        node: NodeId,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        self.expression_with_proof(node, into, next, depth, None)
    }

    fn incoming_shared_reference_field(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
    ) -> ResultOf<(Slot, Projection<'g>)> {
        let Some(DataExpression::Projection(field)) = &facts.data else {
            return Err(Stop::Pending(node));
        };
        if facts.access != Access::ReadOnly || !shared_primitive_reference(&facts.ty) {
            return Err(Stop::Pending(node));
        }
        self.budget.step(1)?;
        if self.module.syntax.nodes[field.base].kind != NodeKind::ValueReference {
            return Err(Stop::Pending(node));
        }
        let base = self.value(field.base)?;
        let TypeTerm::Reference {
            mutable: false,
            referent,
        } = base.ty.as_ref()
        else {
            return Err(Stop::Pending(node));
        };
        let path = base.path.as_ref().ok_or(Stop::Pending(node))?;
        if path.root.kind != DeclarationKind::Parameter
            || !path.projections.is_empty()
            || !facts.path.as_ref().is_some_and(|projected| {
                projected.root == path.root
                    && matches!(projected.projections.as_slice(),
                        [PathProjection::Dereference, PathProjection::Field(id)] if **id == field.field.id)
            })
        {
            return Err(Stop::Pending(node));
        }
        let fields = self.shared_record_fields(node, referent)?;
        self.budget.step(fields.len() + 1)?;
        let member = fields
            .iter()
            .find(|member| member.declaration.id == field.field.id && member.ty == facts.ty)
            .ok_or(Stop::Pending(node))?;
        self.budget.step(1)?;
        let descriptor = *self
            .bindings
            .named
            .get(path.root)
            .ok_or(Stop::Pending(node))?;
        Ok((descriptor, Projection::Field(member.declaration)))
    }

    fn check_list_i32_read(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        depth: usize,
        exclusive: bool,
    ) -> ResultOf<ListI32Read<'a, 'g>> {
        let pending = || Stop::Pending(node);
        if self.list_i32_read_form_refused(facts, exclusive) {
            return Err(pending());
        }
        let Some(DataExpression::ListIndex { base, selector, .. }) = facts.data.as_ref() else {
            return Err(pending());
        };
        let list = self.types.typed.list_role().ok_or_else(pending)?;
        let nodes = &self.module.syntax.nodes;
        let (selector, _) = self.ungroup_expression_at(*selector, depth + 1)?;
        if nodes[selector].kind != NodeKind::Literal {
            return Err(pending());
        }
        let index = self.normal_value(selector)?;
        let Some(LiteralValue::Integer {
            magnitude,
            negative: false,
        }) = index.literal.map(|literal| literal.value)
        else {
            return Err(pending());
        };
        if scalar::scalar(&index.ty) != Some(Primitive::U64) {
            return Err(pending());
        }
        let index = u64::try_from(magnitude).map_err(|_| pending())?;
        let (base, base_depth) = self.ungroup_expression_at(*base, depth + 1)?;
        let view = self.normal_value(base)?;
        if !matches!(view.ty.as_ref(), TypeTerm::Reference { mutable, referent }
            if *mutable == exclusive && self.types.is_list_i32(referent))
        {
            return Err(pending());
        }
        let provider = self
            .types
            .typed
            .list_operations_artifact()
            .ok_or_else(pending)?;
        let mut representation = None;
        for repr in self.types.typed.collection_representations() {
            self.budget.step(1)?;
            if repr.storage == CollectionStorage::Elements
                && std::ptr::eq(repr.declaration, list.declaration)
                && std::ptr::eq(repr.artifact.context(), provider.context())
            {
                representation = Some(repr.artifact);
                break;
            }
        }
        let representation = representation.ok_or_else(pending)?;
        Ok(ListI32Read {
            base,
            base_depth,
            view,
            index,
            owner: &list.declaration.id,
            representation,
            provider,
        })
    }

    fn read_list_i32(
        &mut self,
        node: NodeId,
        facts: &ExpressionFacts<'g>,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
    ) -> ResultOf<Pc> {
        let pending = || Stop::Pending(node);
        let read = self.check_list_i32_read(node, facts, depth, false)?;
        let ListI32Read {
            base,
            base_depth,
            view,
            ..
        } = read;
        let (slot, temporary) = match self.module.syntax.nodes[base].kind {
            NodeKind::ValueReference => {
                let path = view.path.as_ref().ok_or_else(pending)?;
                if !path.projections.is_empty() {
                    return Err(pending());
                }
                (self.resolve_place(base, path)?, false)
            }
            NodeKind::Prefix("&") => {
                let operand = self.module.syntax.nodes[base].children[0];
                let (operand, _) = self.ungroup_expression_at(operand, base_depth + 1)?;
                if self.module.syntax.nodes[operand].kind != NodeKind::ValueReference {
                    return Err(pending());
                }
                (self.slot(base, &view.ty)?, true)
            }
            _ => return Err(pending()),
        };
        let next = if temporary {
            self.cleanup(node, &[slot], next)?
        } else {
            next
        };
        let read = self.emit(node, read.action(slot, into), Edges::Next(next))?;
        if temporary {
            self.expression(base, Some(slot), read, base_depth)
        } else {
            Ok(read)
        }
    }

    fn expression_with_proof(
        &mut self,
        node: NodeId,
        into: Option<Slot>,
        next: Pc,
        depth: usize,
        proof: Option<ExpressionProof<'_, 'g>>,
    ) -> ResultOf<Pc> {
        self.depth(depth)?;
        let checked_carrier = match proof {
            Some(ExpressionProof::CallCarrier(carrier)) => Some(carrier),
            _ => None,
        };
        if checked_carrier.is_some() {
            self.budget.step(2)?;
        }
        let syntax = &self.module.syntax.nodes[node];
        let facts = match self.normal_value(node) {
            Ok(facts) => facts,
            Err(Stop::Pending(_)) => {
                if let Some((match_node, facts)) = self.exiting_match(node, depth)? {
                    return self.match_expression(match_node, facts, into, next, depth);
                }
                if let Some(ExpressionProof::PatternRecord {
                    constructor,
                    returning,
                    ..
                }) = proof
                    && node == constructor
                {
                    return self
                        .initialize_propagating_record(
                            node,
                            into.ok_or(Stop::Pending(node))?,
                            next,
                            Some(returning),
                            depth,
                        )?
                        .ok_or(Stop::Pending(node));
                }
                if self.exiting_parent(node, depth)? {
                    self.value(node)?
                } else {
                    return Err(Stop::Pending(node));
                }
            }
            Err(error) => return Err(error),
        };
        if syntax.kind == NodeKind::Propagate
            && let Some(ExpressionProof::PatternRecord {
                constructor,
                returning,
                depth: record_depth,
            }) = proof
        {
            let into = into.ok_or(Stop::Pending(node))?;
            self.budget.step(1)?;
            let Some(DataExpression::Construction(data)) = &self.value(constructor)?.data else {
                return Err(Stop::Pending(constructor));
            };
            let checked = self.checked_record_postfix(
                constructor,
                data,
                self.program.slots[into].owner,
                node,
                record_depth,
            )?;
            if checked.exit.can_return || !checked.exit.can_continue {
                return Err(Stop::Pending(node));
            }
            return self.lower_checked_propagation(
                node,
                Some(into),
                next,
                returning,
                depth,
                checked,
            );
        }
        if let Some(DataExpression::Construction(data)) = &facts.data
            && (self.types.admitted_option(&data.ty).is_some()
                || self.types.scalar_result_role(&data.ty).is_some()
                || self.types.text_error_result_role(&data.ty).is_some())
        {
            return self.construct_variant(
                node,
                data,
                into.ok_or(Stop::Pending(node))?,
                next,
                depth + 1,
            );
        }
        if let Some(DataExpression::ErrorConstruction(data)) = &facts.data {
            return self.construct_scalar_error(
                node,
                facts,
                data,
                into.ok_or(Stop::Pending(node))?,
                next,
                depth + 1,
            );
        }
        if let Some(DataExpression::Construction(data)) = &facts.data
            && matches!(data.ty.as_ref(), TypeTerm::Variant { .. })
            && crate::analysis::typed::owned_enum(self.types.typed, &data.ty, 0, self.budget)?
        {
            let TypeTerm::Variant { declaration, .. } = data.ty.as_ref() else {
                return Err(Stop::Pending(node));
            };
            if data.base.is_none() && data.fields.is_empty() && !data.arguments.is_empty() {
                return self.construct_variant_payload(
                    node,
                    data,
                    into.ok_or(Stop::Pending(node))?,
                    next,
                    depth + 1,
                );
            }
            if data.base.is_none() && data.arguments.is_empty() && !data.fields.is_empty() {
                return self.construct_variant_record_fields(
                    node,
                    data,
                    into.ok_or(Stop::Pending(node))?,
                    next,
                    depth + 1,
                );
            }
            if !data.arguments.is_empty() || !data.fields.is_empty() || data.base.is_some() {
                return Err(Stop::Pending(node));
            }
            let into = into.ok_or(Stop::Pending(node))?;
            self.budget.step(1)?;
            return self.emit(
                node,
                Action::ConstructVariant {
                    variant: declaration,
                    payload: None,
                    into,
                    fresh_result_ok: false,
                },
                Edges::Next(next),
            );
        }
        if let Some(ExpressionProof::NestedRecordFieldTemporary(temp)) = proof
            && node == temp.site
        {
            let into = into.ok_or(Stop::Pending(node))?;
            let finish = self.cleanup(node, &[temp.scratch], next)?;
            return self.stage_value(node, into, finish, Some(temp), depth + 1);
        }
        let form = match self.lowered_form(node) {
            Some(form) => form,
            None => return Err(Stop::Pending(node)),
        };
        let action = match form {
            LoweringForm::ProjectionRead => {
                let Some((base, projection)) = projection(facts) else {
                    return Err(Stop::Pending(node));
                };
                let action = if let Some(ExpressionProof::UnloweredRebuildRead(slot)) = proof {
                    Action::UnloweredRebuildRead(slot)
                } else if facts.access != Access::Owned && owns_text(&facts.ty) {
                    let path = facts.path.as_ref().ok_or(Stop::Pending(node))?;
                    self.budget.step(1)?;
                    let root = *self
                        .bindings
                        .named
                        .get(path.root)
                        .ok_or(Stop::Pending(node))?;
                    Action::ForbiddenBorrowedMove(root)
                } else if let Some((from, path)) =
                    self.scalar_field_through_reference(node, facts)?
                {
                    Action::Dereference {
                        from,
                        path,
                        into,
                        explicit_copy: false,
                    }
                } else if matches!(projection, Projection::Field(_))
                    && facts.access == Access::ReadOnly
                    && shared_primitive_reference(&facts.ty)
                {
                    let into = into.ok_or(Stop::Pending(node))?;
                    let (descriptor, projection) =
                        self.incoming_shared_reference_field(node, facts)?;
                    Action::BindBorrowedMember {
                        descriptor,
                        projection: self.place_steps(vec![projection])?,
                        into,
                        binding: BorrowedMemberBinding::CopyReference,
                    }
                } else if facts.path.is_none() && self.projection_over_built_source(base, true)? {
                    let output = into.ok_or(Stop::Pending(node))?;
                    let temporary = self.temporary_projection(node, true)?;
                    let Some(temporary) = temporary else {
                        return Err(Stop::Pending(node));
                    };
                    let cleanup = self.cleanup(node, &[temporary.scratch], next)?;
                    let read = self.emit(
                        node,
                        Action::Read {
                            from: temporary.member,
                            into: Some(output),
                        },
                        Edges::Next(cleanup),
                    )?;
                    return self.expression(temporary.base, Some(temporary.scratch), read, depth);
                } else {
                    let leaf = if matches!(proof, Some(ExpressionProof::NamedNestedTupleLeaf)) {
                        self.named_nested_tuple_leaf(node, facts)?
                    } else {
                        None
                    };
                    Action::Read {
                        from: match leaf {
                            Some(slot) => slot,
                            None => self.read_value_place(node, facts)?,
                        },
                        into,
                    }
                };
                return self.emit(node, action, Edges::Next(next));
            }
            LoweringForm::Grouped => {
                return self.expression_with_proof(
                    syntax.children[0],
                    into,
                    next,
                    depth + 1,
                    proof,
                );
            }
            LoweringForm::Literal => into.map_or(Action::None, Action::Init),
            LoweringForm::Arithmetic => {
                return self.checked_i32_arithmetic(node, facts, into, next, depth);
            }
            LoweringForm::Negate => {
                return self.negate_i32(node, into, next, depth);
            }
            LoweringForm::Comparison => {
                return self.i32_equality(node, into, next, depth);
            }
            LoweringForm::NotBool => {
                return self.not_bool(node, facts, into, next, depth);
            }
            LoweringForm::BoolLogic => {
                return self.bool_logic(node, into, next, depth);
            }
            LoweringForm::IndexRead => return self.read_list_i32(node, facts, into, next, depth),
            LoweringForm::Template => {
                return self.i32_interpolation(node, facts, into, next, depth);
            }
            LoweringForm::Value => Action::Read {
                from: match proof {
                    Some(
                        ExpressionProof::NestedTupleSource(slot)
                        | ExpressionProof::NarrowVariantSource(slot),
                    ) => slot,
                    _ => self.read_value_place(node, facts)?,
                },
                into,
            },
            LoweringForm::Borrow => {
                let (operand, _) = self.ungroup_expression_at(syntax.children[0], depth + 1)?;
                let into = into.ok_or(Stop::Pending(node))?;
                let exclusive = syntax.kind == NodeKind::Prefix("&mut");
                let source = &self.module.syntax.nodes[operand];
                let tuple_parent = if exclusive {
                    match proof {
                        Some(ExpressionProof::NestedTupleParent(path)) => Some(path),
                        _ => self.exclusive_tuple_reborrow_path(operand, &facts.ty)?,
                    }
                } else {
                    None
                };
                if let Some(path) = tuple_parent {
                    Action::Reborrow {
                        parent: self.resolve_place(operand, path)?,
                        into,
                        exclusive: true,
                        suspends: true,
                    }
                } else if source.kind == NodeKind::Prefix("*") && primitive_reference(&facts.ty) {
                    let parent = source.children[0];
                    let suspends = matches!(
                        self.value(parent)?.ty.as_ref(),
                        TypeTerm::Reference { mutable: true, .. }
                    );
                    let parent = self.place(parent)?;
                    if self.program.slots[parent].contains_guard() {
                        return Err(Stop::Pending(node));
                    }
                    Action::Reborrow {
                        parent,
                        into,
                        exclusive,
                        suspends,
                    }
                } else if !exclusive
                    && matches!(source.kind, NodeKind::Literal | NodeKind::Template)
                    && self.static_string_view(facts, operand)?
                {
                    Action::BorrowStatic {
                        into,
                        literal: operand,
                    }
                } else {
                    let operand_facts = self.value(operand)?;
                    if !exclusive
                        && operand_facts.access == Access::ReadOnly
                        && shared_primitive_reference(&operand_facts.ty)
                        && matches!(operand_facts.data, Some(DataExpression::Projection(_)))
                        && matches!(facts.ty.as_ref(), TypeTerm::Reference { mutable: false, referent }
                            if *referent == operand_facts.ty)
                    {
                        let (descriptor, projection) =
                            self.incoming_shared_reference_field(operand, operand_facts)?;
                        let action = Action::BindBorrowedMember {
                            descriptor,
                            projection: self.place_steps(vec![projection])?,
                            into,
                            binding: BorrowedMemberBinding::SharedSlot,
                        };
                        return self.emit(node, action, Edges::Next(next));
                    }
                    if matches!(
                        self.types.admitted_option(&operand_facts.ty),
                        Some((_, OptionPayload::Text(_) | OptionPayload::Reference { .. }))
                    ) {
                        return Err(Stop::Pending(node));
                    }
                    let path = operand_facts.path.as_ref().ok_or(Stop::Pending(operand))?;
                    let from = if operand_facts.access == Access::Owned
                        && matches!(operand_facts.ty.as_ref(), TypeTerm::Primitive(_))
                        && let [PathProjection::Field(outer), PathProjection::Field(inner)] =
                            path.projections.as_slice()
                        && let Some(root) = self.nested_record_root(path)?
                    {
                        if (exclusive && operand_facts.place != TypedPlace::Writable)
                            || !matches!(facts.ty.as_ref(), TypeTerm::Reference { mutable, referent }
                                if *mutable == exclusive && *referent == operand_facts.ty)
                        {
                            return Err(Stop::Pending(operand));
                        }
                        self.nested_field(operand, root, outer, inner)?.1
                    } else if let Some(root) = self.nested_record_root(path)?
                        && operand_facts.access == Access::Owned
                        && matches!(
                            facts.ty.as_ref(),
                            TypeTerm::Reference { referent, .. }
                                if matches!(
                                    referent.as_ref(),
                                    TypeTerm::Primitive(p) if p.name() == "i32" || p.name() == "bool"
                                ) || crate::analysis::typed::scalar_record(
                                    self.types.typed,
                                    referent,
                                    0,
                                    self.budget,
                                )?
                                || (!exclusive
                                    && path.projections.is_empty()
                                    && crate::analysis::typed::owned_record(
                                        self.types.typed,
                                        referent,
                                        0,
                                        self.budget,
                                    )?)
                        )
                    {
                        let mut current = root;
                        for projection in path.projections.iter() {
                            self.budget.step(1)?;
                            let PathProjection::Field(field) = projection else {
                                return Err(Stop::Pending(operand));
                            };
                            current = self.field(operand, current, field)?;
                        }
                        current
                    } else {
                        self.resolve_place(operand, path)?
                    };
                    if self.program.slots[from].contains_guard()
                        || (matches!(
                            self.program.slots[from].projection,
                            Some(Projection::TupleElement(_))
                        ) && (operand_facts.access != Access::Owned
                            || !matches!(operand_facts.ty.as_ref(), TypeTerm::Primitive(_))))
                    {
                        return Err(Stop::Pending(node));
                    }
                    Action::Borrow {
                        from,
                        into,
                        exclusive,
                        retained_target: self
                            .types
                            .retained_contents(&facts.ty, self.budget)?
                            .is_some(),
                    }
                }
            }
            LoweringForm::DerefScalar => {
                let from = self.place(syntax.children[0])?;
                if self.program.slots[from].guard_release().is_some() {
                    return Err(Stop::Pending(node));
                }
                Action::Dereference {
                    from,
                    path: PlaceSteps::root(),
                    into,
                    explicit_copy: self.scalar_copy_read == Some(node),
                }
            }
            LoweringForm::DerefOther => {
                let Some(path) = &facts.path else {
                    return Err(Stop::Pending(node));
                };
                let descriptor = self.bool_deref_descriptor_slot(node, path)?;
                Action::CopyThrough { descriptor, into }
            }
            LoweringForm::IfExpression => {
                let into = into.ok_or(Stop::Pending(node))?;
                let (cond, yes_expr, no_expr) = match syntax.children.as_slice() {
                    [cond, yes_expr, no_expr] => (*cond, *yes_expr, *no_expr),
                    _ => return Err(Stop::Pending(node)),
                };
                let yes = self.expression(yes_expr, Some(into), next, depth + 1)?;
                let no = self.expression(no_expr, Some(into), next, depth + 1)?;
                return self.condition(cond, yes, no, depth + 1);
            }
            LoweringForm::MatchExpression => {
                return self.match_expression(node, facts, into, next, depth + 1);
            }
            LoweringForm::ListLiteral => {
                return self.list_literal(node, facts, into, next, depth);
            }
            LoweringForm::TupleMembers => {
                let into = into.ok_or(Stop::Pending(node))?;
                let Some(DataExpression::Tuple { elements }) = &facts.data else {
                    return Err(Stop::Pending(node));
                };
                if self.program.slots[into].members != elements.len() {
                    return Err(Stop::Pending(node));
                }
                let initializers = elements
                    .iter()
                    .enumerate()
                    .map(|(i, &value)| (Projection::TupleElement(i), value));
                return self.initialize_members(node, into, next, depth + 1, initializers, None);
            }
            LoweringForm::ConstructionForm => {
                let into = into.ok_or(Stop::Pending(node))?;
                let Some(DataExpression::Construction(data)) = facts.data.as_ref() else {
                    return Err(Stop::Pending(node));
                };
                if !data.arguments.is_empty() {
                    return Err(Stop::Pending(node));
                }
                if let Some(base) = data.base {
                    let base_node = self.ungroup(base)?;
                    let admitted = crate::analysis::typed::owned_record(
                        self.types.typed,
                        &data.ty,
                        0,
                        self.budget,
                    )?;
                    let kind = self
                        .rebuild_base_kind(base, base_node, admitted)?
                        .ok_or(Stop::Pending(node))?;
                    let staged = matches!(kind, RebuildBase::Temporary | RebuildBase::Copy);
                    if !matches!(proof, Some(ExpressionProof::NamedRecordRebuild)) && !staged {
                        return Err(Stop::Pending(node));
                    }
                    return self.rebuild_record(
                        node,
                        base,
                        into,
                        next,
                        depth + 1,
                        RebuildPlan { kind, admitted },
                    );
                }
                let nested = matches!(proof, Some(ExpressionProof::NestedRecordConstruction));
                if nested {
                    self.check_nested_record_fields(node, data)?;
                } else if self.program.direct_member_count(into) != data.fields.len() {
                    return Err(Stop::Pending(node));
                }
                let initializers = data
                    .fields
                    .iter()
                    .map(|field| (Projection::Field(field.field), field.expression));
                return self.initialize_members(node, into, next, depth + 1, initializers, proof);
            }
            LoweringForm::Closure => {
                return self.closure(node, into.ok_or(Stop::Pending(node))?, next, depth + 1);
            }
            LoweringForm::CallForm => {
                return self.call(node, facts, into, next, depth + 1, checked_carrier);
            }
            LoweringForm::PipeCall => {
                return self.call(node, facts, into, next, depth + 1, None);
            }
        };
        self.emit(node, action, Edges::Next(next))
    }

    fn scalar_record_with_custom_disposer(&self, ty: &Type<'g>) -> bool {
        let TypeTerm::Nominal { declaration, .. } = ty.as_ref() else {
            return false;
        };
        let inventory = self.types.typed.inventory();
        inventory.field_class(declaration) == FieldClass::TextFreeScalars
            && inventory.custom_dispose(declaration)
    }

    fn nested_record_storage(&mut self, ty: &Type<'g>) -> ResultOf<bool> {
        let Some(fields) = self.types.owned_record_fields(ty) else {
            return Ok(false);
        };
        self.budget.step(fields.len())?;
        if !fields
            .iter()
            .any(|field| self.types.record_fields(&field.ty).is_some())
        {
            return Ok(false);
        }
        Ok(crate::analysis::typed::owned_record(
            self.types.typed,
            ty,
            0,
            self.budget,
        )?)
    }

    fn scalar_record(&mut self, ty: &Type<'g>) -> ResultOf<bool> {
        if let TypeTerm::Nominal { declaration, .. } = ty.as_ref()
            && matches!(
                self.types.typed.inventory().field_class(declaration),
                FieldClass::Text
            )
        {
            return Ok(false);
        }
        let Some(fields) = self.types.record_fields(ty) else {
            return Ok(false);
        };
        self.budget.step(fields.len())?;
        for field in fields {
            let flat = (matches!(field.ty.as_ref(), TypeTerm::Primitive(_))
                && !owns_text(&field.ty))
                || self.types.unit_enum(&field.ty)
                || self.admitted_enum_member(&field.ty)?;
            if !flat {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn admitted_condition_projection(&mut self, node: NodeId) -> ResultOf<bool> {
        let Ok(facts) = self.value(node) else {
            return Ok(false);
        };
        let Some((base, Projection::Field(_))) = projection(facts) else {
            return Ok(false);
        };
        let Ok(base_facts) = self.value(base) else {
            return Ok(false);
        };
        if crate::analysis::typed::scalar_record(self.types.typed, &base_facts.ty, 0, self.budget)?
        {
            return Ok(true);
        }
        if let TypeTerm::Reference {
            mutable: false,
            referent,
        } = base_facts.ty.as_ref()
            && crate::analysis::typed::scalar_record(self.types.typed, referent, 0, self.budget)?
        {
            return Ok(true);
        }
        Ok(false)
    }

    fn static_string_view(
        &mut self,
        borrow: &ExpressionFacts<'g>,
        literal: NodeId,
    ) -> ResultOf<bool> {
        let TypeTerm::Reference {
            mutable: false,
            referent,
        } = borrow.ty.as_ref()
        else {
            return Ok(false);
        };
        let operand = self.value(literal)?;
        if !matches!(referent.as_ref(), TypeTerm::Primitive(p) if p.name() == "string")
            || operand.ty != *referent
            || matches!(operand.data, Some(DataExpression::Interpolation(_)))
        {
            return Ok(false);
        }
        let pieces = &self.module.syntax.nodes[literal].children;
        self.budget.step(pieces.len())?;
        Ok(pieces
            .iter()
            .all(|&piece| self.module.syntax.nodes[piece].kind == NodeKind::TemplateText))
    }

    fn copies_from_reference(&mut self, facts: &ExpressionFacts<'g>) -> ResultOf<bool> {
        let Some(path) = facts.path.as_ref() else {
            return Ok(false);
        };
        if !matches!(path.projections.first(), Some(PathProjection::Dereference))
            || path.projections.len() < 2
            || !path.projections[1..]
                .iter()
                .all(|projection| matches!(projection, PathProjection::Field(_)))
        {
            return Ok(false);
        }
        let leaf_scalar = matches!(
            facts.ty.as_ref(),
            TypeTerm::Primitive(p) if !matches!(p.name(), "string" | "void")
        );
        Ok(leaf_scalar
            || crate::analysis::typed::record_copies_out_of_reference(
                self.types.typed,
                &facts.ty,
                self.budget,
            )?
            || crate::analysis::typed::admitted_enum(self.types.typed, &facts.ty, 0, self.budget)?)
    }

    fn rebuild_base_kind(
        &mut self,
        base: NodeId,
        base_node: NodeId,
        admitted: bool,
    ) -> ResultOf<Option<RebuildBase<'g>>> {
        let base_facts = self.value(base_node)?;
        if matches!(
            self.module.syntax.nodes[base_node].kind,
            NodeKind::Call | NodeKind::Construction
        ) {
            return Ok(Some(RebuildBase::Temporary));
        }
        if matches!(base_facts.data, Some(DataExpression::Projection(_)))
            && base_facts.path.is_none()
            && base_facts.access == Access::Owned
        {
            return Ok(Some(RebuildBase::Temporary));
        }
        if let Some((_, path)) = self.whole_named_owned_place(base)? {
            let place = match self.nested_record_root(path)? {
                Some(root) => root,
                None => self.resolve_place(base, path)?,
            };
            if self.program.slots[place].moves {
                return Ok(Some(RebuildBase::InPlace {
                    place,
                    path: path.clone(),
                }));
            }
            if admitted {
                return Ok(Some(RebuildBase::Copy));
            }
            return Ok(None);
        }
        if self.copies_from_reference(base_facts)? {
            return Ok(Some(RebuildBase::Copy));
        }
        let field_projection = base_facts.path.as_ref().is_some_and(|path| {
            !path.projections.is_empty()
                && path
                    .projections
                    .iter()
                    .all(|projection| matches!(projection, PathProjection::Field(_)))
        });
        if base_facts.access == Access::Owned && field_projection {
            let child = self.read_value_place(base_node, base_facts)?;
            if self.program.slots[child].moves {
                if !crate::analysis::typed::owned_record(
                    self.types.typed,
                    &base_facts.ty,
                    0,
                    self.budget,
                )? {
                    return Ok(None);
                }
                let path = base_facts.path.clone().ok_or(Stop::Pending(base_node))?;
                return Ok(Some(RebuildBase::InPlace { place: child, path }));
            }
        }
        if !field_projection || !admitted {
            return Ok(None);
        }
        Ok(Some(RebuildBase::Copy))
    }

    fn rebuild_record(
        &mut self,
        node: NodeId,
        base: NodeId,
        into: Slot,
        next: Pc,
        depth: usize,
        plan: RebuildPlan<'g>,
    ) -> ResultOf<Pc> {
        let Some(DataExpression::Construction(data)) = self.value(node)?.data.as_ref() else {
            return Err(Stop::Pending(node));
        };
        let fields = self
            .types
            .record_fields(&data.ty)
            .ok_or(Stop::Pending(node))?;
        let admitted = plan.admitted;
        self.budget.step(3 + fields.len())?;
        let all_primitive = fields
            .iter()
            .all(|field| matches!(field.ty.as_ref(), TypeTerm::Primitive(_)));
        if self.program.direct_member_count(into) != fields.len() || (!admitted && !all_primitive) {
            return Err(Stop::Pending(node));
        }
        let base_node = self.ungroup(base)?;
        let base_facts = self.value(base_node)?;
        let (input, from, base_path, staged_base) = match plan.kind {
            RebuildBase::Temporary | RebuildBase::Copy => {
                let temp = self
                    .nested_record_region(base_node, &data.ty)?
                    .ok_or(Stop::Pending(node))?;
                (base_facts, temp, None, true)
            }
            RebuildBase::InPlace { place, path } => (base_facts, place, Some(path), false),
        };
        if input.ty != data.ty
            || (!self.program.slots[from].moves && !admitted)
            || self.program.direct_member_count(from) != fields.len()
        {
            return Err(Stop::Pending(node));
        }

        struct Replacement {
            value: NodeId,
            target: Slot,
            incoming: Slot,
            unlowered_read: Option<Slot>,
        }
        self.budget.reserve(data.fields.len())?;
        let mut replacements = Vec::with_capacity(data.fields.len());
        let mut stage_with: Vec<Type<'g>> = Vec::with_capacity(data.fields.len());
        let first_stage = self.program.slots.len();
        let mut observable = false;
        for (index, field) in data.fields.iter().enumerate() {
            let value = self.ungroup(field.expression)?;
            self.budget.step(3)?;
            let facts = self.value(value)?;
            let reference_copy = self.copies_from_reference(facts)?;
            if facts.access != Access::Owned && !reference_copy {
                return Err(Stop::Pending(value));
            }
            if !matches!(facts.ty.as_ref(), TypeTerm::Primitive(_)) {
                let member = fields
                    .iter()
                    .find(|member| member.declaration.id == field.field.id)
                    .ok_or(Stop::Pending(value))?;
                if !crate::analysis::typed::scalar_record(
                    self.types.typed,
                    &member.ty,
                    0,
                    self.budget,
                )? && !crate::analysis::typed::admitted_enum(
                    self.types.typed,
                    &member.ty,
                    0,
                    self.budget,
                )? && !crate::analysis::typed::owned_enum(
                    self.types.typed,
                    &member.ty,
                    0,
                    self.budget,
                )? && !crate::analysis::typed::owned_record(
                    self.types.typed,
                    &member.ty,
                    0,
                    self.budget,
                )? {
                    return Err(Stop::Pending(value));
                }
                if let TypeTerm::Variant { parent, .. } = facts.ty.as_ref()
                    && **parent == *member.ty
                {
                    stage_with.push(member.ty.clone());
                } else {
                    stage_with.push(facts.ty.clone());
                }
            } else {
                stage_with.push(facts.ty.clone());
            }
            let unlowered_read = match self.module.syntax.nodes[value].kind {
                NodeKind::Literal
                | NodeKind::ValueReference
                | NodeKind::Call
                | NodeKind::Construction
                | NodeKind::Match
                | NodeKind::Binary("*" | "+" | "-" | "/" | "%")
                | NodeKind::Prefix("-") => None,
                NodeKind::Field if facts.path.is_none() && facts.access == Access::Owned => None,
                NodeKind::Field => {
                    let Some(source) = &facts.path else {
                        return Err(Stop::Pending(value));
                    };
                    if source
                        .projections
                        .iter()
                        .all(|projection| matches!(projection, PathProjection::Field(_)))
                    {
                        let remaining = base_path.as_ref().and_then(|path| {
                            (source.root == path.root)
                                .then(|| {
                                    source
                                        .projections
                                        .as_slice()
                                        .strip_prefix(path.projections.as_slice())
                                })
                                .flatten()
                        });
                        if remaining.is_some()
                            && (owns_text(&facts.ty)
                                || crate::analysis::typed::owned_record(
                                    self.types.typed,
                                    &facts.ty,
                                    0,
                                    self.budget,
                                )?)
                        {
                            let Some([PathProjection::Field(member)]) = remaining else {
                                return Err(Stop::Pending(value));
                            };
                            Some(self.field(value, from, member)?)
                        } else {
                            None
                        }
                    } else if reference_copy {
                        None
                    } else {
                        return Err(Stop::Pending(value));
                    }
                }
                _ => return Err(Stop::Pending(value)),
            };
            let target = self.field(node, from, &field.field.id)?;
            if self.program.slots[target].moves && std::mem::replace(&mut observable, true) {
                return Err(Stop::Pending(node));
            }
            let incoming = self.slot(field.expression, &stage_with[index])?;
            replacements.push(Replacement {
                value: field.expression,
                target,
                incoming,
                unlowered_read,
            });
        }

        let staged_slots = self.program.slots.len() - first_stage;
        let entry = if staged_base {
            self.cleanup(node, &[from], next)?
        } else {
            next
        };
        let mut tail = self.emit(
            node,
            Action::Move {
                from,
                into: Some(into),
            },
            Edges::Next(entry),
        )?;
        for &Replacement {
            target, incoming, ..
        } in replacements.iter().rev()
        {
            tail = self.emit(
                node,
                Action::Install { target, incoming },
                Edges::Next(tail),
            )?;
            tail = self.emit(
                node,
                Action::Displace { target, incoming },
                Edges::Next(tail),
            )?;
        }
        tail = self.emit(
            node,
            Action::CheckRebuild {
                base: from,
                staged: Some((first_stage, staged_slots)),
            },
            Edges::Next(tail),
        )?;
        for (index, replacement) in replacements.iter().enumerate().rev() {
            let proof = replacement
                .unlowered_read
                .map(ExpressionProof::UnloweredRebuildRead);
            if self.is_exiting_value(replacement.value) {
                let mut exit_slots: Vec<Slot> = if staged_base { vec![from] } else { Vec::new() };
                exit_slots.extend(replacements[..index].iter().map(|r| r.incoming));
                let wrapped = self.exits_ending_slots(node, &exit_slots, self.statement_exits)?;
                let parent = std::mem::replace(&mut self.statement_exits, wrapped);
                let out = self.expression_with_proof(
                    replacement.value,
                    Some(replacement.incoming),
                    tail,
                    depth,
                    proof,
                );
                self.statement_exits = parent;
                tail = out?;
            } else {
                tail = self.expression_with_proof(
                    replacement.value,
                    Some(replacement.incoming),
                    tail,
                    depth,
                    proof,
                )?;
            }
        }
        let end = self.emit(
            base,
            Action::CheckRebuild {
                base: from,
                staged: None,
            },
            Edges::Next(tail),
        )?;
        if staged_base {
            return self.expression(base_node, Some(from), end, depth);
        }
        Ok(end)
    }

    fn check_nested_record_fields(
        &mut self,
        node: NodeId,
        data: &Construction<'g>,
    ) -> ResultOf<()> {
        let fields = self
            .types
            .record_fields(&data.ty)
            .ok_or(Stop::Pending(node))?;
        if data.fields.len() != fields.len() {
            return Err(Stop::Pending(node));
        }
        for written in &data.fields {
            self.budget.step(1 + fields.len())?;
            let member = fields
                .iter()
                .find(|member| member.declaration.id == written.field.id)
                .ok_or(Stop::Pending(written.expression))?;
            if matches!(member.ty.as_ref(), TypeTerm::Primitive(_)) {
                continue;
            }
            let expression = self.ungroup(written.expression)?;
            let produced = self.value(expression)?;
            self.budget.step(1)?;
            if !(produced.access == Access::Owned || self.copies_from_reference(produced)?) {
                return Err(Stop::Pending(written.expression));
            }
        }
        Ok(())
    }

    fn initialize_propagating_record(
        &mut self,
        node: NodeId,
        into: Slot,
        next: Pc,
        returning: Option<Pc>,
        depth: usize,
    ) -> ResultOf<Option<Pc>> {
        self.budget.step(1)?;
        let Some(DataExpression::Construction(data)) = &self.value(node)?.data else {
            return Ok(None);
        };
        if data.base.is_some() || !data.arguments.is_empty() {
            return Ok(None);
        }
        let mut postfix = None;
        for (position, field) in data.fields.iter().enumerate() {
            let (root, root_depth) = self.ungroup_expression_at(field.expression, depth + 1)?;
            if self.module.syntax.nodes[root].kind == NodeKind::Propagate
                && postfix.replace((position, root, root_depth)).is_some()
            {
                return Err(Stop::Pending(node));
            }
        }
        let Some((position, postfix, postfix_depth)) = postfix else {
            return Ok(None);
        };
        let returning = returning.ok_or(Stop::Pending(postfix))?;
        let checked = self.checked_record_postfix(node, data, into, postfix, depth)?;
        let written = |index: usize| {
            let field = &data.fields[index];
            (Projection::Field(field.field), field.expression)
        };
        self.lower_interrupted_members(
            (node, into),
            (next, returning),
            depth,
            (position, postfix, postfix_depth),
            checked,
            (data.fields.len(), written),
        )
        .map(Some)
    }

    fn initialize_propagating_tuple(
        &mut self,
        node: NodeId,
        into: Slot,
        next: Pc,
        returning: Option<Pc>,
        depth: usize,
    ) -> ResultOf<Option<Pc>> {
        let Some((position, elements)) = self.propagating_tuple_element(node, into) else {
            return Ok(None);
        };
        self.budget.step(1)?;
        let (postfix, postfix_depth) = self.ungroup_expression_at(elements[position], depth + 1)?;
        let returning = returning.ok_or(Stop::Pending(postfix))?;
        self.budget.step(elements.len())?;
        if self.contains_unadmitted_propagation(node, Some(postfix), depth)? {
            return Err(Stop::Pending(node));
        }
        self.budget.step(4)?;
        let checked = self.checked_propagation(postfix, self.value(postfix)?, postfix_depth)?;
        let flow = &self.fact(&node).ok_or(Stop::Pending(node))?.flow;
        if flow.pending
            || flow.normal != checked.exit.can_continue
            || flow.returns != checked.exit.can_return
            || !flow.breaks.is_empty()
            || !flow.continues.is_empty()
        {
            return Err(Stop::Pending(node));
        }
        let written = |index: usize| (Projection::TupleElement(index), elements[index]);
        self.lower_interrupted_members(
            (node, into),
            (next, returning),
            depth,
            (position, postfix, postfix_depth),
            checked,
            (elements.len(), written),
        )
        .map(Some)
    }

    fn propagating_tuple_element(&self, node: NodeId, into: Slot) -> Option<(usize, &'a [NodeId])> {
        let fact = self.fact(&node)?;
        let NodeFactKind::Expression(facts) = &fact.kind else {
            return None;
        };
        let (Some(DataExpression::Tuple { elements }), TypeTerm::Tuple(types)) =
            (&facts.data, facts.ty.as_ref())
        else {
            return None;
        };
        if !fact.flow.returns
            || elements.len() != types.len()
            || self.program.slots[into].members != elements.len()
            || !types
                .iter()
                .all(|ty| matches!(ty.as_ref(), TypeTerm::Primitive(_)))
        {
            return None;
        }
        let mut postfix = None;
        for (position, &element) in elements.iter().enumerate() {
            if self.ordinary_flow(element) {
                continue;
            }
            if !self.admits_bool_postfix(self.written_root(element))
                || postfix.replace(position).is_some()
            {
                return None;
            }
        }
        Some((postfix?, elements.as_slice()))
    }

    fn admits_bool_postfix(&self, postfix: NodeId) -> bool {
        let syntax = &self.module.syntax.nodes[postfix];
        if syntax.kind != NodeKind::Propagate {
            return false;
        }
        let operand = syntax.children[0];
        let (Ok(facts), Ok(input), Some((id, result))) = (
            self.value(postfix),
            self.value(operand),
            self.contract.return_contract,
        ) else {
            return false;
        };
        let (Some(DataExpression::Propagation(exit)), Some(role)) =
            (&facts.data, self.types.bool_option_role(result))
        else {
            return false;
        };
        matches!(exit.target, PropagationTarget::Callable(target) if target == id)
            && exit.error.is_none()
            && exit.success == &role.some.id
            && exit.failure == &role.none.id
            && input.access == Access::Owned
            && self.types.bool_option_role(&input.ty).is_some()
            && self.ordinary_flow(operand)
    }

    fn ordinary_flow(&self, node: NodeId) -> bool {
        self.fact(&node).is_some_and(|fact| {
            fact.flow.normal
                && !fact.flow.pending
                && !fact.flow.returns
                && fact.flow.breaks.is_empty()
                && fact.flow.continues.is_empty()
        })
    }

    pub(super) fn written_root(&self, mut node: NodeId) -> NodeId {
        let nodes = &self.module.syntax.nodes;
        while nodes[node].kind == NodeKind::Group {
            node = nodes[node].children[0];
        }
        node
    }

    fn lower_interrupted_members(
        &mut self,
        (node, into): (NodeId, Slot),
        (next, returning): (Pc, Pc),
        depth: usize,
        (position, postfix, postfix_depth): (usize, NodeId, usize),
        checked: CheckedPropagation<'a, 'g>,
        (len, written): (usize, impl Fn(usize) -> (Projection<'g>, NodeId)),
    ) -> ResultOf<Pc> {
        let mut failure = returning;
        if checked.exit.can_return {
            for index in 0..position {
                let slot = self.member(node, into, written(index).0)?;
                failure = self.emit(postfix, Action::End(slot), Edges::Next(failure))?;
            }
        }
        let (reached, mut tail) = if checked.exit.can_continue {
            (len, self.emit(node, Action::Init(into), Edges::Next(next))?)
        } else {
            (position + 1, next)
        };
        for index in (0..reached).rev() {
            self.budget.step(1)?;
            let (projection, expression) = written(index);
            if index == position {
                let target = checked
                    .exit
                    .can_continue
                    .then(|| self.member(node, into, projection))
                    .transpose()?;
                self.depth(postfix_depth)?;
                tail = self.lower_checked_propagation(
                    postfix,
                    target,
                    tail,
                    failure,
                    postfix_depth,
                    checked,
                )?;
            } else {
                let target = self.member(node, into, projection)?;
                tail = self.expression(expression, Some(target), tail, depth + 1)?;
            }
        }
        Ok(tail)
    }

    fn checked_record_postfix(
        &mut self,
        node: NodeId,
        data: &Construction<'g>,
        into: Slot,
        postfix: NodeId,
        depth: usize,
    ) -> ResultOf<CheckedPropagation<'a, 'g>> {
        let fields = self
            .types
            .record_fields(&data.ty)
            .ok_or(Stop::Pending(node))?;
        self.budget.step(fields.len())?;
        if data.base.is_some()
            || !data.arguments.is_empty()
            || self.program.slots[into].members != fields.len()
            || fields.len() != data.fields.len()
            || !fields
                .iter()
                .all(|f| matches!(f.ty.as_ref(), TypeTerm::Primitive(_)))
            || self.contains_unadmitted_propagation(node, Some(postfix), depth)?
        {
            return Err(Stop::Pending(node));
        }
        self.budget.step(4)?;
        let checked = self.checked_propagation(postfix, self.value(postfix)?, depth)?;
        let flow = &self.fact(&node).ok_or(Stop::Pending(node))?.flow;
        if self.types.bool_option_role(checked.operand).is_none()
            || flow.pending
            || flow.normal != checked.exit.can_continue
            || flow.returns != checked.exit.can_return
            || !flow.breaks.is_empty()
            || !flow.continues.is_empty()
        {
            return Err(Stop::Pending(node));
        }
        Ok(checked)
    }

    fn initialize_members(
        &mut self,
        node: NodeId,
        into: Slot,
        next: Pc,
        depth: usize,
        initializers: impl DoubleEndedIterator<Item = (Projection<'g>, NodeId)>,
        source: Option<ExpressionProof<'_, 'g>>,
    ) -> ResultOf<Pc> {
        let mut tail = self.emit(node, Action::Init(into), Edges::Next(next))?;
        let initializers: Vec<(Projection<'g>, NodeId)> = initializers.collect();
        self.budget.reserve(initializers.len())?;
        for index in (0..initializers.len()).rev() {
            let (projection, value) = initializers[index];
            let target = self.member(node, into, projection)?;
            let proof = if matches!(source, Some(ExpressionProof::NestedRecordConstruction)) {
                let initializer = self.ungroup(value)?;
                self.temporary_projection(initializer, false)?
                    .map(ExpressionProof::NestedRecordFieldTemporary)
            } else {
                source.filter(|p| matches!(p, ExpressionProof::PatternRecord { constructor, .. } if *constructor == node))
            };
            if index > 0 && self.is_exiting_value(value) {
                let mut member_slots = Vec::with_capacity(index);
                for initializer in initializers.iter().take(index) {
                    member_slots.push(self.member(node, into, initializer.0)?);
                }
                let wrapped = self.exits_ending_slots(node, &member_slots, self.statement_exits)?;
                let parent = std::mem::replace(&mut self.statement_exits, wrapped);
                let out = self.expression_with_proof(value, Some(target), tail, depth, proof);
                self.statement_exits = parent;
                tail = out?;
            } else {
                tail = self.expression_with_proof(value, Some(target), tail, depth, proof)?;
            }
        }
        Ok(tail)
    }
}
