use std::borrow::Cow;

use super::Work;
use super::declarations::Budget;
use super::generics::{GenericReport, IntegratedInputs, analyze_integrated_bodies};
use super::ordinary::{OrdinaryAnalysis, analyze_typed_inventory};
use super::{
    AnalysisLimits, DeclarationShape, Graph, MemberType, Payload, Run, Stage, Statistics, Type,
    TypeTerm, VariantFacts,
};

mod collections;
mod completion;
mod core;
mod interfaces;
mod numeric;
mod ownership;
mod primitive;
mod result_use;
mod route;
#[cfg(test)]
mod route_stamps;
pub(in crate::analysis) use collections::CollectionCore;
pub use collections::{
    CollectionOperation, CollectionOverlap, CollectionProtection, CollectionProvider,
    CollectionRepresentation, CollectionStorage, ListRole, ListTraversal,
};
pub use completion::TypedCompletion;
pub(in crate::analysis) use core::InstalledOrdinaryScope;
pub(super) use core::PrimitiveCore;
pub use core::routine::RoutineRole;
pub use core::{
    DisplayProtection, ErrorBridge, ErrorOperation, ErrorProviders, ErrorRepresentation,
    OptionRole, PrimitiveBinding, PrimitiveCoverage, PrimitiveOverlap, PrimitiveProtection,
    PrimitiveProvider, PrimitiveRole, ResultRole,
};
pub use interfaces::{PublicInterfaceFinding, PublicInterfaceKind};
pub(in crate::analysis) use numeric::ConversionCore;
pub use numeric::values as conversion_values;
pub use numeric::{
    ConversionProtection, ConversionProvider, DecimalParse, DecimalParseError,
    InfallibleNumericContract, NumericConversion, NumericConversionError, RegisteredConversion,
};
pub use ownership::{
    NativeOwnershipAction, NativeOwnershipCall, NativeOwnershipProvider, NativeRepresentation,
    NativeRepresentationKind, OwnershipCoverage, OwnershipOverlap, OwnershipProtection,
    OwnershipRule,
};
pub use primitive::{Primitive, PrimitiveOperation, PrimitiveValue};
pub(in crate::analysis) use result_use::{PairCall, PairChild};
pub use result_use::{
    PendingResultUse, ResultComponent, ResultDiscard, ResultDiscardKind, ResultInstance,
    ResultUseBlocker, ResultUseReport, ScopedJoinCall, ScopedJoinReference, ScopedJoinSlot,
};
pub(in crate::analysis) use route::ImplementationRoute;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CoreBlocker {
    Roles,
    Providers,
    Protection,
    Representation,
}

#[derive(Debug)]
pub struct TypedReport<'g> {
    inventory: OrdinaryAnalysis<'g>,
    bodies: GenericReport<'g>,
    public_interface_findings: Vec<PublicInterfaceFinding<'g>>,
    core: core::InstalledCore<'g>,
    routine: Option<RoutineRole<'g>>,
    ownership: ownership::Report<'g>,
    collections: CollectionCore<'g>,
    collection_overlaps: Vec<CollectionOverlap<'g>>,
    completion: TypedCompletion,
    protected_violation: bool,
    core_blockers: Vec<CoreBlocker>,
    statistics: Statistics,
    not_performed: Vec<Stage>,
    result_use: Option<ResultUseReport<'g>>,
}

/// A typed run that ran out of budget. It keeps statistics and the facts of the inventory it
/// read, and no finding, receipt or verdict.
pub struct LimitedTyped<'g> {
    inventory: OrdinaryAnalysis<'g>,
    statistics: Statistics,
}

impl std::fmt::Debug for LimitedTyped<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LimitedTyped")
            .field("statistics", &self.statistics)
            .finish_non_exhaustive()
    }
}

impl<'g> LimitedTyped<'g> {
    pub fn statistics(&self) -> Statistics {
        self.statistics
    }

    pub fn known_declaration(
        &self,
        id: &crate::loader::DeclarationId,
    ) -> Option<&super::DeclarationFacts<'g>> {
        self.inventory.known_declaration(id)
    }

    pub fn known_header(
        &self,
        id: &crate::loader::DeclarationId,
    ) -> Option<super::ordinary::KnownHeader<'_, 'g>> {
        self.inventory.known_header(id)
    }

    pub fn known_family(
        &self,
        id: &crate::loader::DeclarationId,
    ) -> Option<&super::ordinary::FamilyFacts<'g>> {
        self.inventory.known_family(id)
    }

    #[cfg(test)]
    fn into_inventory(self) -> OrdinaryAnalysis<'g> {
        self.inventory
    }
}

#[derive(Debug)]
pub struct TypedReceipt<'a, 'g> {
    pub(super) report: &'a TypedReport<'g>,
}

impl<'g> TypedReceipt<'_, 'g> {
    pub fn context(&self) -> crate::loader::GraphId {
        self.report.inventory.context()
    }

    pub fn not_performed(&self) -> &[Stage] {
        self.report.not_performed()
    }

    pub fn statistics(&self) -> Statistics {
        self.report.statistics()
    }

    pub fn scoped_join(
        &self,
        module: &crate::loader::Module,
        node: crate::parser::NodeId,
    ) -> Result<Option<&ScopedJoinCall<'g>>, super::QueryError> {
        Ok(self.report.bodies().node(module, node)?.and_then(|fact| {
            let super::scalars::NodeFactKind::Expression(expression) = &fact.kind else {
                return None;
            };
            expression.call.as_ref()?.scoped_join.as_deref()
        }))
    }
}

impl<'g> TypedReport<'g> {
    pub fn completion(&self) -> TypedCompletion {
        self.completion
    }

    /// A partial report never grants a receipt, even when some bodies checked.
    pub fn receipt(&self) -> Option<TypedReceipt<'_, 'g>> {
        (self.completion == TypedCompletion::Checked).then_some(TypedReceipt { report: self })
    }

    pub fn statistics(&self) -> Statistics {
        self.statistics
    }

    pub fn public_interface_findings(&self) -> &[PublicInterfaceFinding<'g>] {
        &self.public_interface_findings
    }

    /// Stages not reached or outside this increment. An omitted stage is not a pass.
    pub fn not_performed(&self) -> &[Stage] {
        &self.not_performed
    }

    pub fn routine_role(&self) -> Option<RoutineRole<'g>> {
        self.routine
    }

    pub fn option_role(&self) -> Option<&OptionRole<'g>> {
        self.core.option.as_ref()
    }

    pub fn result_role(&self) -> Option<&ResultRole<'g>> {
        self.core.result.as_ref()
    }

    pub fn error_storage_source(&self) -> Option<&'g std::path::Path> {
        Some(self.error_representation()?.storage_source)
    }

    pub fn error_representation(&self) -> Option<&ErrorRepresentation<'g>> {
        self.core.result.as_ref()?.representation.as_ref()
    }

    pub fn error_providers(&self) -> Option<&ErrorProviders<'g>> {
        self.core.result.as_ref()?.providers.as_ref()
    }

    pub fn show_role(&self) -> Option<&'g super::Declaration> {
        self.core.show
    }

    pub fn copy_role(&self) -> Option<&'g super::Declaration> {
        self.core.primitives.copy
    }

    pub fn dispose_role(&self) -> Option<&'g super::Declaration> {
        self.core.primitives.dispose
    }

    pub fn equality_role(&self) -> Option<&'g super::Declaration> {
        self.core.primitives.equality
    }

    pub fn primitive_providers(&self) -> &[PrimitiveProvider<'g>] {
        &self.core.primitives.providers
    }

    /// The operation that a `log` or `panic` family of the pinned output module stands for.
    pub fn output_family(
        &self,
        family: &crate::loader::DeclarationId,
    ) -> Option<PrimitiveOperation> {
        self.core
            .primitives
            .output
            .iter()
            .find_map(|&(id, operation)| (id == family).then_some(operation))
    }

    pub(in crate::analysis) fn implementation_route(
        &self,
        implementation: &crate::loader::DeclarationId,
    ) -> Option<ImplementationRoute> {
        self.inventory.headers().get(implementation)?.route()
    }

    pub(in crate::analysis) fn output_family_fact(
        &self,
        family: &crate::loader::DeclarationId,
    ) -> Option<PrimitiveOperation> {
        self.inventory.headers().get(family)?.output()
    }

    /// The operation of a private `writeLine` or `panicText` binding in the pinned output module.
    pub fn output_bridge(
        &self,
        bridge: &crate::loader::DeclarationId,
    ) -> Option<PrimitiveOperation> {
        self.core
            .primitives
            .bridges
            .get(bridge)
            .copied()
            .filter(|operation| {
                matches!(
                    operation,
                    PrimitiveOperation::WriteLine | PrimitiveOperation::Panic
                )
            })
    }

    pub(in crate::analysis) fn output_count(&self) -> usize {
        self.core.primitives.output.len()
    }

    pub(in crate::analysis) fn bridge_count(&self) -> usize {
        self.core.primitives.bridges.len()
    }

    /// Whether `bridge` is the private `appendBytes` binding of the pinned string module.
    pub fn append_bridge(&self, bridge: &crate::loader::DeclarationId) -> bool {
        self.core.primitives.bridges.get(bridge) == Some(&PrimitiveOperation::AppendText)
    }

    /// The operation of a private `captureInputs` or `decodeArguments` binding in the pinned env module.
    pub fn env_bridge(&self, bridge: &crate::loader::DeclarationId) -> Option<PrimitiveOperation> {
        self.core
            .primitives
            .bridges
            .get(bridge)
            .copied()
            .filter(|operation| {
                matches!(
                    operation,
                    PrimitiveOperation::CaptureInputs | PrimitiveOperation::DecodeArguments
                )
            })
    }

    pub fn primitive_protection(&self) -> &[PrimitiveProtection<'g>] {
        &self.core.primitives.protection
    }

    pub fn into_role(&self) -> Option<&'g super::Declaration> {
        self.core.conversions.into
    }

    pub fn try_into_role(&self) -> Option<&'g super::Declaration> {
        self.core.conversions.try_into
    }

    pub fn into_registration_issues(&self) -> Option<&[super::conversions::RegistrationIssue<'g>]> {
        Some(
            &self
                .core
                .conversions
                .families
                .get(&self.into_role()?.id)?
                .issues,
        )
    }

    pub fn try_into_registration_issues(
        &self,
    ) -> Option<&[super::conversions::RegistrationIssue<'g>]> {
        Some(
            &self
                .core
                .conversions
                .families
                .get(&self.try_into_role()?.id)?
                .issues,
        )
    }

    pub fn conversion_provider(
        &self,
        implementation: &super::DeclarationId,
    ) -> Result<Option<RegisteredConversion<'g>>, super::QueryError> {
        if implementation.kind != crate::loader::DeclarationKind::Implementation {
            return Err(super::QueryError::InvalidRequest);
        }
        self.inventory.header_metadata(implementation)?;
        Ok(self
            .core
            .conversions
            .registered
            .get(implementation)
            .copied())
    }

    pub fn option_inspection(&self) -> Option<&'g super::Declaration> {
        self.core.option_inspection
    }

    pub fn result_inspection(&self) -> Option<&'g super::Declaration> {
        self.core.result_inspection
    }

    pub fn ownership_protection(&self) -> &[OwnershipProtection<'g>] {
        &self.ownership.protection
    }

    pub fn ownership_overlaps(&self) -> &[OwnershipOverlap<'g>] {
        &self.ownership.overlaps
    }

    pub fn native_representations(&self) -> &[NativeRepresentation<'g>] {
        &self.ownership.representations
    }

    /// A partial pass over owned occurrences. `None` means no admitted role or no work reached.
    pub fn result_use(&self) -> Option<&ResultUseReport<'g>> {
        self.result_use.as_ref()
    }

    pub fn list_role(&self) -> Option<ListRole<'g>> {
        self.collections.list
    }

    pub fn bytes_role(&self) -> Option<&'g super::Declaration> {
        self.core.conversions.bytes_representation()
    }

    pub fn list_operations_artifact(&self) -> Option<crate::loader::CollectionArtifact<'g>> {
        self.collections.list_operations_artifact()
    }

    pub fn list_lookup_bridge(&self) -> Option<&'g super::Declaration> {
        self.collections.lookup()
    }

    pub fn collection_representations(
        &self,
    ) -> impl Iterator<Item = CollectionRepresentation<'g>> + '_ {
        self.collections.representations()
    }

    pub fn collection_protection(&self) -> impl Iterator<Item = CollectionProtection<'g>> + '_ {
        self.collections.protection.iter().copied().flatten()
    }

    pub fn collection_overlaps(&self) -> &[CollectionOverlap<'g>] {
        &self.collection_overlaps
    }

    pub fn core_blockers(&self) -> &[CoreBlocker] {
        &self.core_blockers
    }

    pub fn inventory(&self) -> &OrdinaryAnalysis<'g> {
        &self.inventory
    }

    pub fn bodies(&self) -> &GenericReport<'g> {
        &self.bodies
    }

    #[cfg(test)]
    fn into_inventory(self) -> OrdinaryAnalysis<'g> {
        self.inventory
    }
}

pub fn analyze_typed(
    graph: &Graph,
    limits: AnalysisLimits,
) -> Run<TypedReport<'_>, LimitedTyped<'_>> {
    typed_over(analyze_typed_inventory(graph, limits), limits)
}

fn typed_over<'g>(
    mut inventory: OrdinaryAnalysis<'g>,
    limits: AnalysisLimits,
) -> Run<TypedReport<'g>, LimitedTyped<'g>> {
    let graph = inventory.graph();
    let mut budget = Budget {
        limits,
        statistics: inventory.statistics(),
    };
    let roles = if inventory.limited() {
        Err(())
    } else {
        core::check_roles(&inventory, &mut budget)
    };
    let show = if roles.is_ok() {
        core::check_show(&inventory, &mut budget)
    } else {
        Err(())
    };
    let exhausted = show.is_err();
    let mut core = core::InstalledCore {
        option: roles.unwrap_or_default(),
        show: show.unwrap_or_default(),
        ..Default::default()
    };
    let result_roles = match core.option {
        Some(option) if !exhausted => core::check_result(&inventory, option, &mut budget),
        _ => Ok(None),
    };
    core.result = result_roles.unwrap_or_default();
    let mut ownership = ownership::Report::default();
    let authority_exhausted = exhausted
        || result_roles.is_err()
        || ownership::check(&inventory, &mut budget, &mut ownership).is_err();
    let authority_exhausted = authority_exhausted
        || core
            .primitives
            .check(&inventory, core.show, &mut budget)
            .is_err();
    let mut collections = CollectionCore::default();
    let mut collection_overlaps = Vec::new();
    let authority_exhausted = authority_exhausted
        || collections
            .check(
                &inventory,
                core.option,
                &core.primitives,
                &mut budget,
                &mut collection_overlaps,
            )
            .is_err()
        || core
            .conversions
            .check(
                &inventory,
                core.result,
                core.option,
                collections.list,
                &mut budget,
            )
            .is_err();
    let roles_complete = if authority_exhausted {
        Ok(false)
    } else {
        core::roles_complete(&inventory, &core, &collections, &ownership, &mut budget)
    };
    let routine_source = graph.installed_routine_source();
    let routine_role = match routine_source {
        Some(module) if !authority_exhausted => {
            core::routine::check(&inventory, module, &mut budget)
        }
        _ => Ok(None),
    };
    let routine = routine_role.unwrap_or_default();
    let ordinary_scope = matches!(roles_complete, Ok(true)).then(|| {
        core::InstalledOrdinaryScope::from_closed_roles(graph, routine, &core.primitives.output)
    });
    let mut bodies = analyze_integrated_bodies(
        &inventory,
        budget,
        IntegratedInputs {
            option: core.option,
            result: core.result,
            show: core.show,
            primitives: Some(&core.primitives),
            conversions: Some(&core.conversions),
            collections,
            native_ownership: &ownership.protection,
            ownership_overlaps: &ownership.overlaps,
            ordinary_scope,
            exhausted: authority_exhausted || roles_complete.is_err() || routine_role.is_err(),
        },
    );
    let mut budget = Budget {
        limits,
        statistics: bodies.statistics(),
    };
    let mut exhausted = bodies.exhausted();
    if !exhausted
        && inventory
            .mark_text_iteration_sources(bodies.take_text_iteration_sources(), &mut budget)
            .is_err()
    {
        exhausted = true;
    }
    if !exhausted && core::check_providers(&inventory, &bodies, &mut budget, &mut core).is_err() {
        exhausted = true;
    }
    let mut public_interface_findings = Vec::new();
    if !exhausted
        && interfaces::check(&inventory, &mut budget, &mut public_interface_findings).is_err()
    {
        exhausted = true;
    }
    let present = core::Present::of(graph, &mut budget).unwrap_or_else(|()| {
        exhausted = true;
        core::Present::default()
    });
    let installed = graph.installed_source_keys().is_some();
    let result_use = if !exhausted && (core.result.is_some() || installed && !present.result) {
        let mut report = ResultUseReport::default();
        if result_use::check(
            &inventory,
            &bodies,
            result_use::Inputs {
                result: core.result.map(|role| result_use::Container {
                    declaration: &role.declaration.id,
                    success: &role.ok.id,
                    failure: &role.err.id,
                }),
                option: core.option.map(|option| result_use::Container {
                    declaration: &option.declaration.id,
                    success: &option.some.id,
                    failure: &option.none.id,
                }),
                owned_bytes: core
                    .conversions
                    .bytes_representation()
                    .map(|bytes| &bytes.id),
                collections,
                native: &ownership,
                outcome_observer: core.result_inspection.map(|d| &d.id),
                routine,
            },
            &mut budget,
            &mut report,
        )
        .and_then(|()| report.attach_pair_calls(&mut bodies, &mut budget))
        .map(|()| report.attach_consumed_receivers(&mut bodies))
        .and_then(|()| {
            if report.pending().is_empty() && report.discards().is_empty() {
                report.attach_option_iterators(&mut inventory, &mut budget)?;
            }
            Ok(())
        })
        .is_err()
        {
            exhausted = true;
        }
        Some(report)
    } else {
        None
    };
    let routine_bound = result_use
        .as_ref()
        .is_some_and(ResultUseReport::routine_bound);
    let routine_protection = match routine {
        Some(role) if !exhausted => {
            super::ordinary::source::admitted_family(&inventory, &role.family.id, &mut budget)
                .map(|family| family.is_ok())
        }
        _ => Ok(routine_source.is_none()),
    };
    if routine_protection.is_err() {
        exhausted = true;
    }
    let mut core_inventories = core::InventoryCompleteness::default();
    if !exhausted
        && core::check_inventories(
            &inventory,
            &core,
            &collections,
            &ownership,
            &collection_overlaps,
            &mut budget,
            &mut core_inventories,
        )
        .is_err()
    {
        exhausted = true;
    }
    let representation_complete = installed
        && (!present.result || core.result.is_some_and(|r| r.representation.is_some()))
        && (!present.convert || core.conversions.bytes_representation().is_some())
        && collections.representations_complete(&present)
        && ownership.representations_complete();
    let core_blockers = [
        (
            !matches!(roles_complete, Ok(true)) || routine_source.is_some() && routine.is_none(),
            CoreBlocker::Roles,
        ),
        (
            !core_inventories.providers || routine_source.is_some() && !routine_bound,
            CoreBlocker::Providers,
        ),
        (
            !core_inventories.protection || !matches!(routine_protection, Ok(true)),
            CoreBlocker::Protection,
        ),
        (!representation_complete, CoreBlocker::Representation),
    ]
    .into_iter()
    .filter_map(|(blocked, kind)| blocked.then_some(kind))
    .collect();
    let mut not_performed = vec![Stage::Ownership, Stage::Execution];
    if result_use.is_none() {
        not_performed.push(Stage::ResultUse);
    }
    if core.option.is_none()
        && core.show.is_none()
        && core.primitives.copy.is_none()
        && core.primitives.dispose.is_none()
        && core.primitives.equality.is_none()
        && core.conversions.families.is_empty()
        && ownership.protection.iter().all(|p| p.provider.is_none())
    {
        not_performed.push(Stage::CoreAdmission);
    }
    if inventory.lexical().is_none() {
        not_performed.push(Stage::DeclarationTypes);
    }
    if !inventory.reached_validation() {
        not_performed.extend([
            Stage::DeclarationValidity,
            Stage::SignatureCompatibility,
            Stage::PositionValidity,
            Stage::Layout,
        ]);
    }
    let not_reached = bodies.not_reached();
    not_performed.extend_from_slice(not_reached);
    if not_reached.len() == 3 {
        not_performed.extend([Stage::Inference, Stage::Coverage, Stage::Evidence]);
    }
    let mut report = TypedReport {
        inventory,
        bodies,
        public_interface_findings,
        core,
        routine,
        ownership,
        collections,
        collection_overlaps,
        completion: TypedCompletion::Incomplete,
        protected_violation: core_inventories.protected_violation,
        core_blockers,
        statistics: budget.statistics,
        not_performed,
        result_use,
    };
    let finished = if exhausted {
        None
    } else {
        let finished = completion::finish(&report, &mut budget).ok();
        report.statistics = budget.statistics;
        finished
    };
    let Some(finished) = finished else {
        return Run::ResourceLimit(LimitedTyped {
            inventory: report.inventory,
            statistics: report.statistics,
        });
    };
    report.completion = finished;
    if finished == TypedCompletion::Checked {
        report.not_performed = vec![Stage::Ownership, Stage::Execution];
    }
    Run::Finished(report)
}

pub(in crate::analysis) struct RejectionLists<'a, 'g> {
    pub graph: &'g Graph,
    pub body_findings: &'a [super::scalars::ScalarFinding<'g>],
    pub annotation_findings: &'a super::PartialFacts<'g>,
    pub public_interface_findings: &'a [PublicInterfaceFinding<'g>],
    pub result_discards: &'a [ResultDiscard<'g>],
    pub declaration_issues: &'a [super::ordinary::DeclarationIssue<'g>],
    pub conversion_families:
        &'a crate::loader::keyed::DeclarationTable<'g, super::conversions::ConversionFamily<'g>>,
    pub ownership_overlaps: &'a [OwnershipOverlap<'g>],
    pub collection_overlaps: &'a [CollectionOverlap<'g>],
    pub primitive_protection: &'a [PrimitiveProtection<'g>],
    pub unprotected_result_constructor: Option<&'g super::Declaration>,
}

impl<'g> TypedReport<'g> {
    pub(in crate::analysis) fn rejection_lists(&self) -> RejectionLists<'_, 'g> {
        let Self {
            inventory,
            bodies,
            public_interface_findings,
            core,
            ownership,
            collection_overlaps,
            result_use,
            routine: _routine,
            collections: _collections,
            completion: _completion,
            protected_violation: _protected_violation,
            core_blockers: _core_blockers,
            statistics: _statistics,
            not_performed: _not_performed,
        } = self;
        RejectionLists {
            graph: inventory.graph(),
            body_findings: bodies.findings(),
            annotation_findings: bodies.annotations(),
            public_interface_findings,
            result_discards: result_use.as_ref().map_or(&[], ResultUseReport::discards),
            declaration_issues: inventory.declaration_issues(),
            conversion_families: &core.conversions.families,
            ownership_overlaps: &ownership.overlaps,
            collection_overlaps,
            primitive_protection: &core.primitives.protection,
            unprotected_result_constructor: core
                .result
                .as_ref()
                .filter(|role| !role.constructor_protected)
                .and_then(|role| role.constructor),
        }
    }
}

pub(in crate::analysis) const SCALAR_RECORD_DEPTH: usize = 16;

pub(in crate::analysis) fn scalar_record(
    typed: &TypedReport<'_>,
    ty: &Type<'_>,
    depth: usize,
    budget: &mut Budget,
) -> Work<bool> {
    record_inventory(
        typed.inventory(),
        typed.option_role().map(|role| role.declaration),
        ty,
        depth,
        budget,
        RecordAdmission::Scalar,
        false,
    )
}

// docs/rfcs/0005-types-records-enums-and-inference.md
pub(in crate::analysis) fn owned_record(
    typed: &TypedReport<'_>,
    ty: &Type<'_>,
    depth: usize,
    budget: &mut Budget,
) -> Work<bool> {
    record_inventory(
        typed.inventory(),
        typed.option_role().map(|role| role.declaration),
        ty,
        depth,
        budget,
        RecordAdmission::Scalar,
        true,
    )
}

#[derive(Clone, Copy)]
enum RecordAdmission {
    Scalar,
    Payload,
}

fn record_inventory(
    inventory: &OrdinaryAnalysis<'_>,
    option: Option<&super::Declaration>,
    ty: &Type<'_>,
    depth: usize,
    budget: &mut Budget,
    admission: RecordAdmission,
    owned: bool,
) -> Work<bool> {
    if matches!(admission, RecordAdmission::Scalar) {
        budget.step(1)?;
    }
    if depth > SCALAR_RECORD_DEPTH {
        return Ok(false);
    }
    let TypeTerm::Nominal {
        declaration,
        arguments,
    } = ty.as_ref()
    else {
        return Ok(false);
    };
    if !arguments.is_empty() {
        return Ok(false);
    }
    let Some(facts) = inventory.type_facts().declarations.get(declaration) else {
        return Ok(false);
    };
    if (matches!(admission, RecordAdmission::Payload) || owned)
        && inventory.custom_dispose(declaration)
    {
        return Ok(false);
    }
    let DeclarationShape::Record { fields } = &facts.shape else {
        return Ok(false);
    };
    if matches!(admission, RecordAdmission::Scalar) {
        for field in fields {
            budget.step(1)?;
            if !field_inventory(
                inventory,
                option,
                &field.ty,
                depth + 1,
                budget,
                admission,
                owned,
            )? {
                return Ok(false);
            }
        }
    } else {
        budget.step(1 + fields.len())?;
        for field in fields {
            if !field_inventory(
                inventory,
                option,
                &field.ty,
                depth + 1,
                budget,
                admission,
                owned,
            )? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn field_inventory(
    inventory: &OrdinaryAnalysis<'_>,
    option: Option<&super::Declaration>,
    ty: &Type<'_>,
    depth: usize,
    budget: &mut Budget,
    admission: RecordAdmission,
    owned: bool,
) -> Work<bool> {
    match ty.as_ref() {
        TypeTerm::Primitive(p) => {
            Ok(matches!(p.name(), "i32" | "bool") || (owned && p.name() == "string"))
        }
        TypeTerm::Variant { .. } => {
            admitted_enum_inventory(inventory, option, ty, depth, budget, owned)
        }
        TypeTerm::Nominal { .. } => {
            if admitted_enum_inventory(inventory, option, ty, depth, budget, owned)? {
                return Ok(true);
            }
            record_inventory(inventory, option, ty, depth, budget, admission, owned)
        }
        _ => Ok(false),
    }
}

pub(in crate::analysis) enum OuterDisposer<'g> {
    None,
    Found(&'g crate::loader::DeclarationId),
    Undecided,
}

pub(in crate::analysis) fn resolve_outer_disposer<'g>(
    typed: &TypedReport<'g>,
    ty: &Type<'g>,
    budget: &mut Budget,
) -> Work<OuterDisposer<'g>> {
    let Some(dispose) = typed.dispose_role() else {
        return Ok(OuterDisposer::Undecided);
    };
    let inventory = typed.inventory();
    let family = match super::ordinary::source::admitted_family(inventory, &dispose.id, budget)? {
        Ok(family) => family,
        Err(_) => return Ok(OuterDisposer::Undecided),
    };
    budget.reserve(1)?;
    let viable = super::ordinary::source::project(family, &[Some(ty.clone())], &[], budget)?;
    match super::ordinary::source::rank(family, &viable, budget)? {
        Some(super::ordinary::HypotheticalOutcome::NoMatch) => Ok(OuterDisposer::None),
        Some(super::ordinary::HypotheticalOutcome::Winner(winner)) => {
            budget.step(viable.len())?;
            let Some(selected) = viable
                .iter()
                .find(|choice| &choice.body.source.declaration == winner && choice.covers)
            else {
                return Ok(OuterDisposer::Undecided);
            };
            if !selected.body.header.binders.is_empty() || !selected.substitution.is_empty() {
                return Ok(OuterDisposer::Undecided);
            }
            let headers = inventory.headers();
            for id in [&dispose.id, winner] {
                if !headers.get(id).is_some_and(|h| h.requirements.is_empty()) {
                    return Ok(OuterDisposer::Undecided);
                }
            }
            Ok(OuterDisposer::Found(winner))
        }
        _ => Ok(OuterDisposer::Undecided),
    }
}

pub(in crate::analysis) fn record_copies_out_of_reference<'g>(
    typed: &TypedReport<'g>,
    ty: &Type<'g>,
    budget: &mut Budget,
) -> Work<bool> {
    Ok(scalar_record(typed, ty, 0, budget)?
        && matches!(
            resolve_outer_disposer(typed, ty, budget)?,
            OuterDisposer::None
        ))
}

pub(in crate::analysis) const ENUM_VARIANT_LIMIT: usize = 256;

// docs/rfcs/0005-types-records-enums-and-inference.md
pub(in crate::analysis) fn admitted_enum(
    typed: &TypedReport<'_>,
    ty: &Type<'_>,
    depth: usize,
    budget: &mut Budget,
) -> Work<bool> {
    admitted_enum_inventory(
        typed.inventory(),
        typed.option_role().map(|role| role.declaration),
        ty,
        depth,
        budget,
        false,
    )
}

// docs/rfcs/0005-types-records-enums-and-inference.md
pub(in crate::analysis) fn owned_enum(
    typed: &TypedReport<'_>,
    ty: &Type<'_>,
    depth: usize,
    budget: &mut Budget,
) -> Work<bool> {
    admitted_enum_inventory(
        typed.inventory(),
        typed.option_role().map(|role| role.declaration),
        ty,
        depth,
        budget,
        true,
    )
}

// docs/rfcs/0005-types-records-enums-and-inference.md
pub(in crate::analysis) fn needs_drop(
    typed: &TypedReport<'_>,
    ty: &Type<'_>,
    depth: usize,
    budget: &mut Budget,
) -> Work<bool> {
    needs_drop_inventory(
        typed.inventory(),
        typed.option_role().map(|role| role.declaration),
        ty,
        depth,
        budget,
    )
}

fn option_owned_argument(option: Option<&super::Declaration>, ty: &Type<'_>) -> bool {
    let Some(option) = option else {
        return false;
    };
    let parent = match ty.as_ref() {
        TypeTerm::Variant { parent, .. } => parent.as_ref(),
        other @ TypeTerm::Nominal { .. } => other,
        _ => return false,
    };
    let TypeTerm::Nominal {
        declaration,
        arguments,
    } = parent
    else {
        return false;
    };
    if !std::ptr::eq(*declaration, &option.id) || arguments.len() != 1 {
        return false;
    }
    matches!(
        arguments[0].as_ref(),
        TypeTerm::Nominal { .. } | TypeTerm::Variant { .. }
    )
}

fn needs_drop_inventory(
    inventory: &OrdinaryAnalysis<'_>,
    option: Option<&super::Declaration>,
    ty: &Type<'_>,
    depth: usize,
    budget: &mut Budget,
) -> Work<bool> {
    if let TypeTerm::Primitive(prim) = ty.as_ref() {
        return Ok(prim.name() == "string");
    }
    if option_owned_argument(option, ty) {
        let Some(variants) = enum_variant_facts(inventory, ty, budget)? else {
            return Ok(false);
        };
        for variant in variants.iter() {
            budget.step(1)?;
            match &variant.payload {
                Payload::Tuple(types) => {
                    for member in types {
                        budget.step(1)?;
                        if needs_drop_inventory(inventory, option, member, depth + 1, budget)? {
                            return Ok(true);
                        }
                    }
                }
                Payload::Record(members) => {
                    for member in members {
                        budget.step(1)?;
                        if needs_drop_inventory(inventory, option, &member.ty, depth + 1, budget)? {
                            return Ok(true);
                        }
                    }
                }
                Payload::Unit => {}
            }
        }
        return Ok(false);
    }
    if depth > SCALAR_RECORD_DEPTH {
        return Ok(false);
    }
    let declaration = match ty.as_ref() {
        TypeTerm::Variant { parent, .. } => match parent.as_ref() {
            TypeTerm::Nominal {
                declaration,
                arguments,
            } if arguments.is_empty() => declaration,
            _ => return Ok(false),
        },
        TypeTerm::Nominal {
            declaration,
            arguments,
        } if arguments.is_empty() => declaration,
        _ => return Ok(false),
    };
    if inventory.custom_dispose(declaration) {
        return Ok(false);
    }
    let Some(facts) = inventory.type_facts().declarations.get(declaration) else {
        return Ok(false);
    };
    budget.step(1)?;
    match &facts.shape {
        DeclarationShape::Enum { variants } => {
            if variants.len() > ENUM_VARIANT_LIMIT {
                return Ok(false);
            }
            budget.reserve(variants.len())?;
            for variant in variants {
                match &variant.payload {
                    Payload::Unit => {}
                    Payload::Tuple(types) => {
                        for member in types {
                            if needs_drop_inventory(inventory, option, member, depth + 1, budget)? {
                                return Ok(true);
                            }
                        }
                    }
                    Payload::Record(members) => {
                        for member in members {
                            if needs_drop_inventory(
                                inventory,
                                option,
                                &member.ty,
                                depth + 1,
                                budget,
                            )? {
                                return Ok(true);
                            }
                        }
                    }
                }
            }
            Ok(false)
        }
        DeclarationShape::Record { fields } => {
            for field in fields {
                if needs_drop_inventory(inventory, option, &field.ty, depth + 1, budget)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        DeclarationShape::Function { .. } => Ok(false),
    }
}

// docs/rfcs/0005-types-records-enums-and-inference.md
pub(in crate::analysis) fn enum_variant_facts<'g, 'i>(
    inventory: &'i OrdinaryAnalysis<'g>,
    ty: &Type<'g>,
    budget: &mut Budget,
) -> Work<Option<Cow<'i, [VariantFacts<'g>]>>> {
    let parent = match ty.as_ref() {
        TypeTerm::Variant { parent, .. } => parent.as_ref(),
        other @ TypeTerm::Nominal { .. } => other,
        _ => return Ok(None),
    };
    let TypeTerm::Nominal {
        declaration,
        arguments,
    } = parent
    else {
        return Ok(None);
    };
    let Some(facts) = inventory.type_facts().declarations.get(declaration) else {
        return Ok(None);
    };
    let DeclarationShape::Enum { variants } = &facts.shape else {
        return Ok(None);
    };
    if arguments.is_empty() {
        return Ok(Some(Cow::Borrowed(variants.as_slice())));
    }
    budget.reserve(variants.len())?;
    let mut resolved = Vec::with_capacity(variants.len());
    for variant in variants {
        budget.reserve(1)?;
        let payload = match &variant.payload {
            Payload::Unit => Payload::Unit,
            Payload::Tuple(types) => {
                let Some(types) =
                    super::compilable::capability::resolve_all(types, arguments, budget)?
                else {
                    return Ok(None);
                };
                Payload::Tuple(types)
            }
            Payload::Record(members) => {
                let mut resolved_members = Vec::with_capacity(members.len());
                for member in members {
                    budget.reserve(1)?;
                    let Some(member_ty) =
                        super::compilable::capability::resolve(&member.ty, arguments, budget)?
                    else {
                        return Ok(None);
                    };
                    resolved_members.push(MemberType {
                        declaration: member.declaration,
                        ty: member_ty,
                        text_iteration_source: member.text_iteration_source,
                        option_iteration_source: member.option_iteration_source,
                    });
                }
                Payload::Record(resolved_members)
            }
        };
        resolved.push(VariantFacts {
            declaration: variant.declaration,
            payload,
        });
    }
    Ok(Some(Cow::Owned(resolved)))
}

fn admitted_enum_inventory(
    inventory: &OrdinaryAnalysis<'_>,
    option: Option<&super::Declaration>,
    ty: &Type<'_>,
    depth: usize,
    budget: &mut Budget,
    owned: bool,
) -> Work<bool> {
    if depth > SCALAR_RECORD_DEPTH {
        return Ok(false);
    }
    let parent = match ty.as_ref() {
        TypeTerm::Variant { parent, .. } => parent.as_ref(),
        other @ TypeTerm::Nominal { .. } => other,
        _ => return Ok(false),
    };
    let TypeTerm::Nominal {
        declaration,
        arguments,
    } = parent
    else {
        return Ok(false);
    };
    let is_option = option.is_some_and(|role| std::ptr::eq(*declaration, &role.id));
    if declaration.kind != crate::loader::DeclarationKind::Enum {
        return Ok(false);
    }
    if is_option {
        if !matches!(arguments.as_slice(), [_]) {
            return Ok(false);
        }
    } else if !arguments.is_empty()
        || declaration.module.origin != crate::loader::Origin::Application
    {
        return Ok(false);
    }
    let Some(facts) = inventory.type_facts().declarations.get(declaration) else {
        return Ok(false);
    };
    if inventory.custom_dispose(declaration) || (!is_option && !facts.binders.is_empty()) {
        return Ok(false);
    }
    let Some(variants) = enum_variant_facts(inventory, ty, budget)? else {
        return Ok(false);
    };
    if variants.len() > ENUM_VARIANT_LIMIT {
        return Ok(false);
    }
    let owned_payload = owned && (!is_option || option_owned_argument(option, ty));
    budget.step(1 + variants.len())?;
    for variant in variants.iter() {
        match &variant.payload {
            Payload::Unit => {}
            Payload::Tuple(types) => {
                for ty in types {
                    if !field_inventory(
                        inventory,
                        option,
                        ty,
                        depth + 1,
                        budget,
                        RecordAdmission::Payload,
                        owned_payload,
                    )? {
                        return Ok(false);
                    }
                }
            }
            Payload::Record(members) => {
                for member in members {
                    if !field_inventory(
                        inventory,
                        option,
                        &member.ty,
                        depth + 1,
                        budget,
                        RecordAdmission::Payload,
                        owned_payload,
                    )? {
                        return Ok(false);
                    }
                }
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod scalar_record_tests {
    use super::*;
    use crate::loader::{self, Limits, Prelude, Request, Selector};
    use std::fs;
    use std::sync::Arc;

    fn load_test_graph(tag: &str, source: &str) -> loader::Graph {
        let root =
            std::env::temp_dir().join(format!("rill-scalar-record-{tag}-{}", std::process::id()));
        let app = root.join("app");
        let standard = root.join("std");
        fs::create_dir_all(&app).unwrap();
        fs::create_dir_all(&standard).unwrap();
        let entry = app.join("main.rill");
        fs::write(&entry, source).unwrap();
        fs::write(
            standard.join("core.rill"),
            "export function copy<T>(value: &T): T; export function dispose<T>(value: T): void;",
        )
        .unwrap();
        let select = |name: &str| Selector {
            module: "core.rill".into(),
            name: name.into(),
        };
        let loaded = loader::load(Request {
            entry,
            standard_root: standard,
            prelude: Prelude {
                copy: select("copy"),
                dispose: select("dispose"),
            },
            target: env!("RILL_ANALYSIS_TARGET").into(),
            options: Default::default(),
            test_mode: false,
            limits: Limits::default(),
        });
        fs::remove_dir_all(root).unwrap();
        loaded.unwrap()
    }

    fn nominal_of<'g>(graph: &'g loader::Graph, name: &str, arguments: Vec<Type<'g>>) -> Type<'g> {
        let decl = graph
            .modules()
            .iter()
            .flat_map(|m| &m.declarations)
            .find(|d| d.name.as_deref() == Some(name))
            .unwrap();
        Arc::new(TypeTerm::Nominal {
            declaration: &decl.id,
            arguments,
        })
    }

    #[test]
    fn the_predicate_decides_every_shape_directly() {
        let graph = load_test_graph(
            "predicate",
            "
            type P = { x: i32; y: bool };
            type I = { x: i32 };
            type L = { a: i32; inner: I };
            type W = { v: i64 };
            type S = { v: string };
            type G<T> = { v: T };
            type Tag<T> = { x: i32 };
            enum E { Tup(i32) }
            enum ES { Text(string) }
            enum EI { Num(i32) }
            enum ER { Rec(S) }
            type LS = { a: i32; inner: S };
            enum ER2 { Rec(LS) }
            type WE = { e: ES };
            enum WW { W(i64) }
            type DS = { v: string };
            implement dispose(value: DS): void {}
            ",
        );
        let limits = AnalysisLimits::default();
        let inventory = analyze_typed_inventory(&graph, limits);
        let mut budget = Budget {
            limits,
            statistics: inventory.statistics(),
        };
        let dummy = Arc::new(TypeTerm::Tuple(vec![]));
        let p = nominal_of(&graph, "P", vec![]);
        let i = nominal_of(&graph, "I", vec![]);
        let l = nominal_of(&graph, "L", vec![]);
        let e = nominal_of(&graph, "E", vec![]);
        let w = nominal_of(&graph, "W", vec![]);
        let srec = nominal_of(&graph, "S", vec![]);
        let g = nominal_of(&graph, "G", vec![dummy.clone()]);
        let tag = nominal_of(&graph, "Tag", vec![dummy.clone()]);
        let mut asks = |ty: &Type, depth: usize| {
            record_inventory(
                &inventory,
                None,
                ty,
                depth,
                &mut budget,
                RecordAdmission::Scalar,
                false,
            )
            .unwrap()
        };

        assert!(asks(&p, 0), "a scalar record admits");
        assert!(asks(&i, 0), "an inner record admits");
        assert!(asks(&l, 0), "a nested record admits");
        assert!(!asks(&l, 17), "the depth guard refuses");
        assert!(!asks(&dummy, 0), "a tuple is not a record");
        assert!(!asks(&g, 0), "generic arguments refuse");
        assert!(
            !asks(&tag, 0),
            "a phantom generic instantiates with arguments and refuses"
        );
        assert!(!asks(&e, 0), "an enum is not a record");
        assert!(!asks(&w, 0), "an i64 field refuses");
        assert!(!asks(&srec, 0), "a string field refuses");

        let mut asks_owned = |ty: &Type, depth: usize| {
            record_inventory(
                &inventory,
                None,
                ty,
                depth,
                &mut budget,
                RecordAdmission::Scalar,
                true,
            )
            .unwrap()
        };
        assert!(asks_owned(&p, 0), "the owned walk admits a scalar record");
        assert!(asks_owned(&srec, 0), "the owned walk admits a string field");
        assert!(
            !asks_owned(&w, 0),
            "an i64 field refuses in the owned walk too"
        );

        let mut needs = |ty: &Type, depth: usize| {
            needs_drop_inventory(&inventory, None, ty, depth, &mut budget).unwrap()
        };
        let es = nominal_of(&graph, "ES", vec![]);
        let ei = nominal_of(&graph, "EI", vec![]);
        let er = nominal_of(&graph, "ER", vec![]);
        let er2 = nominal_of(&graph, "ER2", vec![]);
        let we = nominal_of(&graph, "WE", vec![]);
        let ww = nominal_of(&graph, "WW", vec![]);
        let ds = nominal_of(&graph, "DS", vec![]);
        let ls = nominal_of(&graph, "LS", vec![]);
        assert!(!needs(&p, 0), "a scalar-only record does not");
        assert!(needs(&srec, 0), "a record with a string field needs drop");
        assert!(needs(&es, 0), "an enum with a string variant needs drop");
        assert!(!needs(&ei, 0), "a scalar-only enum does not");
        assert!(
            needs(&er, 0),
            "a record in a variant needs drop when it owns a string"
        );
        assert!(
            needs(&er2, 0),
            "a record in a record in a variant needs drop"
        );
        assert!(needs(&we, 0), "an owning enum in a record needs drop");
        assert!(
            !needs(&ww, 0),
            "an enum whose only member is an i64 does not"
        );
        assert!(
            !needs(&ds, 0),
            "a record with a string but a custom disposer does not need the generated glue"
        );
        assert!(
            !needs(&ls, 17),
            "the depth guard refuses in the owned walk too"
        );
    }

    #[test]
    fn every_owned_admitted_type_that_holds_a_string_needs_drop_at_every_depth() {
        let graph = load_test_graph(
            "ties-walks",
            "
            type P = { x: i32; y: bool };
            type I = { x: i32 };
            type L = { a: i32; inner: I };
            type W = { v: i64 };
            type S = { v: string };
            enum E { Tup(i32) }
            enum ES { Text(string) }
            enum EI { Num(i32) }
            enum ER { Rec(S) }
            type LS = { a: i32; inner: S };
            enum ER2 { Rec(LS) }
            type WE = { e: ES };
            enum WW { W(i64) }
            type DS = { v: string };
            implement dispose(value: DS): void {}
            enum Opt<T> { Some(T), None }
            ",
        );
        let limits = AnalysisLimits::default();
        let inventory = analyze_typed_inventory(&graph, limits);
        let mut rows: Vec<(&str, Type, bool)> = Vec::new();
        for (name, holds_string) in [
            ("P", false),
            ("I", false),
            ("L", false),
            ("W", false),
            ("S", true),
            ("E", false),
            ("ES", true),
            ("EI", false),
            ("ER", true),
            ("LS", true),
            ("ER2", true),
            ("WE", true),
            ("WW", false),
            ("DS", true),
        ] {
            rows.push((name, nominal_of(&graph, name, vec![]), holds_string));
        }
        let opt_decl = graph
            .modules()
            .iter()
            .flat_map(|m| &m.declarations)
            .find(|d| d.name.as_deref() == Some("Opt"))
            .unwrap();
        let s_ty = nominal_of(&graph, "S", vec![]);
        let i_ty = nominal_of(&graph, "I", vec![]);
        rows.push(("OptS", nominal_of(&graph, "Opt", vec![s_ty]), true));
        rows.push(("OptI", nominal_of(&graph, "Opt", vec![i_ty]), false));
        for (name, ty, holds_string) in &rows {
            for depth in 0..=SCALAR_RECORD_DEPTH {
                let mut budget = Budget {
                    limits,
                    statistics: inventory.statistics(),
                };
                let admitted = record_inventory(
                    &inventory,
                    Some(opt_decl),
                    ty,
                    depth,
                    &mut budget,
                    RecordAdmission::Scalar,
                    true,
                )
                .unwrap()
                    || admitted_enum_inventory(
                        &inventory,
                        Some(opt_decl),
                        ty,
                        depth,
                        &mut budget,
                        true,
                    )
                    .unwrap();
                let needs =
                    needs_drop_inventory(&inventory, Some(opt_decl), ty, depth, &mut budget)
                        .unwrap();
                assert!(
                    !admitted || !holds_string || needs,
                    "{name} at depth {depth}: admitted as owned while holding a string, yet it needs no drop"
                );
            }
        }
    }
}
