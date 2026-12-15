use super::Work;
use super::declarations::Budget;
use super::generics::{GenericReport, IntegratedInputs, analyze_integrated_bodies};
use super::ordinary::{OrdinaryAnalysis, analyze_typed_inventory};
use super::scalars::ScalarFailureKind;
use super::{AnalysisLimits, Graph, Run, Stage, Statistics};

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
    let mut completion = bodies.completion();
    if completion != ScalarFailureKind::ResourceLimit
        && inventory
            .mark_text_iteration_sources(bodies.take_text_iteration_sources(), &mut budget)
            .is_err()
    {
        completion = ScalarFailureKind::ResourceLimit;
    }
    if completion != ScalarFailureKind::ResourceLimit
        && core::check_providers(&inventory, &bodies, &mut budget, &mut core).is_err()
    {
        completion = ScalarFailureKind::ResourceLimit;
    }
    let mut public_interface_findings = Vec::new();
    if completion != ScalarFailureKind::ResourceLimit
        && interfaces::check(&inventory, &mut budget, &mut public_interface_findings).is_err()
    {
        completion = ScalarFailureKind::ResourceLimit;
    }
    let present = core::Present::of(graph, &mut budget).unwrap_or_else(|()| {
        completion = ScalarFailureKind::ResourceLimit;
        core::Present::default()
    });
    let installed = graph.installed_source_keys().is_some();
    let result_use = if completion != ScalarFailureKind::ResourceLimit
        && (core.result.is_some() || installed && !present.result)
    {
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
            completion = ScalarFailureKind::ResourceLimit;
        } else if !report.pending().is_empty() {
            completion = ScalarFailureKind::Incomplete;
        }
        Some(report)
    } else {
        None
    };
    let routine_bound = result_use
        .as_ref()
        .is_some_and(ResultUseReport::routine_bound);
    let routine_protection = match routine {
        Some(role) if completion != ScalarFailureKind::ResourceLimit => {
            super::ordinary::source::admitted_family(&inventory, &role.family.id, &mut budget)
                .map(|family| family.is_ok())
        }
        _ => Ok(routine_source.is_none()),
    };
    if routine_protection.is_err() {
        completion = ScalarFailureKind::ResourceLimit;
    }
    let mut core_inventories = core::InventoryCompleteness::default();
    if completion != ScalarFailureKind::ResourceLimit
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
        completion = ScalarFailureKind::ResourceLimit;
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
    let finished = if completion == ScalarFailureKind::ResourceLimit {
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

impl TypedReport<'_> {
    #[doc(hidden)]
    pub fn publishes_nothing_at_limit(&self) -> bool {
        let Self {
            inventory,
            bodies,
            public_interface_findings,
            core,
            ownership,
            collections,
            collection_overlaps,
            result_use,
            routine: _routine,
            completion: _completion,
            protected_violation: _protected_violation,
            core_blockers: _core_blockers,
            statistics: _statistics,
            not_performed: _not_performed,
        } = self;
        inventory.publishes_nothing_at_limit()
            && bodies.publishes_nothing_at_limit()
            && public_interface_findings.is_empty()
            && core.publishes_nothing_at_limit()
            && ownership.publishes_nothing_at_limit()
            && collections.publishes_nothing_at_limit()
            && collection_overlaps.is_empty()
            && result_use
                .as_ref()
                .is_none_or(ResultUseReport::publishes_nothing_at_limit)
    }
}
