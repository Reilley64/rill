use super::*;
use crate::analysis::typed::CollectionOperation;
use crate::analysis::{ordinary::ImplementationFacts, scalars::BodyFacts};
use crate::loader::{GraphId, ModuleKey, Origin, keyed};
use std::collections::BTreeSet;
use std::fmt;

mod closed_release;
mod forwarding;
mod text;

pub use text::print_finding;
pub use text::print_root;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GraphCompletion {
    Incomplete,
    SourceRejected,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GraphObligation {
    IntrinsicCancellation,
    MaskingAndJoin,
    EmbeddedAndUnreachedSource,
}

/// The frame or terminal contract required at a reached site. Closed
/// specializations check their own bodies without closing unbound source roots.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DependencyContract<'g> {
    OrdinaryCall,
    CallableTransfer(CallableLayout),
    /// Closed ordinary specialization. `body` belongs to the implementation's
    /// module; `arrow_bodies` are the two checked arrow bodies in the caller.
    SynchronousListArrows {
        body: NodeId,
        arrow_bodies: [NodeId; 2],
    },
    /// Closed at the call by the caller's frame for a private once wrapper.
    /// `invocation` is the callee's `formal()` call and `origin` the actual
    /// formation in the caller; the callee's open source root is separate.
    DeclaredOnceInvocation {
        invocation: NodeId,
        origin: NodeId,
    },
    /// Closed at the call by the caller's frame for a private `&F` wrapper,
    /// which reads the lent actual and leaves it with the caller. Fields as
    /// for `DeclaredOnceInvocation`.
    DeclaredSharedInvocation {
        invocation: NodeId,
        origin: NodeId,
    },
    ScopedJoin {
        bridge: &'g DeclarationId,
        arrow_bodies: [NodeId; 2],
    },
    /// Closed at the call by the selected implementation's declared signature;
    /// the implementation's own open source root is separate.
    DeclaredSignature,
    ActiveDisposer,
    BuiltinDispose,
    ProtectedRelease {
        entry: &'g DeclarationId,
    },
    ListI32Disposal {
        bridge: &'g DeclarationId,
    },
    ListElementDisposal {
        bridge: &'g DeclarationId,
        element: ElementDisposal<'g>,
    },
    ListLookup {
        bridge: &'g DeclarationId,
    },
    ListI32Iteration {
        operation: CollectionOperation,
        bridge: &'g DeclarationId,
    },
    ListTextCollection {
        operation: CollectionOperation,
        bridge: &'g DeclarationId,
    },
    ListTextElementDisposal {
        bridge: &'g DeclarationId,
    },
    ListOptionTextCollection {
        operation: CollectionOperation,
        bridge: &'g DeclarationId,
    },
    OptionTextElementDisposal {
        some: &'g DeclarationId,
        none: &'g DeclarationId,
        bridge: &'g DeclarationId,
    },
    ListRecordTextCollection {
        operation: CollectionOperation,
        bridge: &'g DeclarationId,
    },
    RecordTextElementDisposal {
        record: &'g DeclarationId,
        bridge: &'g DeclarationId,
    },
    ResultConstructor,
    FreshResultConstructor {
        variant: &'g DeclarationId,
        wrapper: &'g DeclarationId,
        storage_source: &'g std::path::Path,
    },
    FreshResultErrorDisposal {
        origin: NodeId,
        variant: &'g DeclarationId,
        storage_source: &'g std::path::Path,
    },
    RetainedErrorDisplay,
}

#[derive(Clone, Copy, Debug)]
pub struct Dependency<'g> {
    pub site: Site<'g>,
    pub declaration: &'g DeclarationId,
    pub contract: DependencyContract<'g>,
}

/// A bounded delivery judgment. Unresolved is not evidence of no delivery.
#[derive(Debug)]
pub enum Delivery<'g, Proof> {
    Unresolved,
    Proved(Proof),
    Rejected {
        finding_id: usize,
        via_call: Option<RetainingCallSite<'g>>,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct RetainingCallSite<'g> {
    /// Block in the caller's ordinary MIR; not a delivery checkpoint.
    pub block: usize,
    pub site: Site<'g>,
    /// Index in this graph report's source roots, not an alias or local node ID.
    pub callee_root: usize,
}

/// Bounded proof for one selected unmasked call. For delivery after transfer,
/// use `call.callee_root` to read the callee's enabled-frame proof and ordinary
/// MIR, then run `suspended.caller_cleanup`. The ordinary suffix does not run.
#[derive(Debug)]
pub struct GraphRetainingCall<'g> {
    pub call: RetainingCallSite<'g>,
    pub caller_entry_site: Site<'g>,
    pub on_caller_entry_delivery: CancellationExit<'g>,
    pub suspended: SuspendedRetainingFrame<'g>,
}

/// A straight ordinary call forwarding one stable Bool into a checked retaining
/// call. The middle frame's `selected_call` identifies its entry, the leaf frame,
/// and its own suspended cleanup. Run leaf cleanup, then middle cleanup, then
/// `suspended.caller_cleanup`; neither call instruction is a checkpoint.
#[derive(Debug)]
pub struct GraphForwardedRetainingCall<'g> {
    pub call: RetainingCallSite<'g>,
    pub caller_entry_site: Site<'g>,
    pub on_caller_entry_delivery: CancellationExit<'g>,
    pub leaf_checkpoint: Site<'g>,
    pub suspended: SuspendedForwardingFrame<'g>,
}

#[derive(Debug)]
pub struct RootReport<'g> {
    site: Site<'g>,
    owner: BodyOwner<'g>,
    ordinary_completion: Completion,
    blocked_at: Option<Site<'g>>,
    ordinary_mir: Option<Mir<'g>>,
    enabled_frame: Delivery<'g, Cancellation<'g>>,
    selected_call: Delivery<'g, Box<GraphRetainingCall<'g>>>,
    forwarded_call: Delivery<'g, Box<GraphForwardedRetainingCall<'g>>>,
    replacement: Delivery<'g, Box<ReplacementCancellation<'g>>>,
    dependencies: Vec<Dependency<'g>>,
}

impl<'g> RootReport<'g> {
    pub fn site(&self) -> Site<'g> {
        self.site
    }
    pub fn owner(&self) -> BodyOwner<'g> {
        self.owner
    }
    /// Includes the ordinary closure and any recorded delivery rejection.
    /// `Checked` certifies ordinary MIR, not that delivery has been resolved.
    pub fn completion(&self) -> Completion {
        if matches!(self.enabled_frame, Delivery::Rejected { .. })
            || matches!(self.selected_call, Delivery::Rejected { .. })
            || matches!(self.forwarded_call, Delivery::Rejected { .. })
        {
            return Completion::SourceRejected;
        }
        self.ordinary_completion()
    }
    pub fn ordinary_completion(&self) -> Completion {
        self.ordinary_completion
    }
    /// Checks this named source frame assuming delivery is enabled, without
    /// asserting that any invocation reaches it in that context.
    pub fn enabled_frame(&self) -> &Delivery<'g, Cancellation<'g>> {
        &self.enabled_frame
    }
    /// The exact retaining call selected in this root, with its unmasked caller
    /// and leaf-callee premises checked. Ordinary parents do not inherit it.
    pub fn selected_call(&self) -> &Delivery<'g, Box<GraphRetainingCall<'g>>> {
        &self.selected_call
    }
    /// A bounded ordinary forwarding context, not general call propagation.
    /// For a rejection, follow `via_call` to the middle root's `selected_call`,
    /// then to the canonical leaf finding and its actual delivery site.
    pub fn forwarded_call(&self) -> &Delivery<'g, Box<GraphForwardedRetainingCall<'g>>> {
        &self.forwarded_call
    }
    /// The checked disposal-through-install interval, separate from an
    /// enabled-frame judgment. Resolve its body in `GraphReport::active_disposers`.
    pub fn replacement_cancellation(&self) -> &Delivery<'g, Box<ReplacementCancellation<'g>>> {
        &self.replacement
    }
    pub fn blocked_at(&self) -> Option<Site<'g>> {
        self.blocked_at
    }
    /// Ordinary MIR if no recorded judgment rejects this root.
    pub fn mir(&self) -> Option<&Mir<'g>> {
        if self.completion() != Completion::Checked {
            return None;
        }
        self.ordinary_mir()
    }
    /// The reusable ordinary contract, even if the delivery judgment rejects.
    /// Callees and active disposers are stored once, not in each caller's MIR.
    pub fn ordinary_mir(&self) -> Option<&Mir<'g>> {
        self.ordinary_mir.as_ref()
    }
    /// Reached ordinary edges from successful local lowering, not a census of
    /// delivery exits. A rejection may prevent edge discovery; an empty list
    /// isn't a coverage claim.
    pub fn dependencies(&self) -> &[Dependency<'g>] {
        &self.dependencies
    }
}

#[derive(Debug)]
pub struct GraphReport<'g> {
    context: GraphId,
    test_mode: bool,
    completion: GraphCompletion,
    source_roots: usize,
    bodies: Vec<RootReport<'g>>,
    findings: Vec<Finding<'g>>,
    statistics: Statistics,
}

/// A root a limited run reached: where it is and what owns it.
#[derive(Clone, Copy, Debug)]
pub struct KnownRoot<'g> {
    site: Site<'g>,
    owner: BodyOwner<'g>,
}

impl<'g> KnownRoot<'g> {
    pub fn site(&self) -> Site<'g> {
        self.site
    }
    pub fn owner(&self) -> BodyOwner<'g> {
        self.owner
    }
}

/// An ownership run that ran out of budget. It keeps the statistics it spent and the site and
/// owner of each source root it reached, and no finding, MIR, delivery judgment or completion.
pub struct LimitedGraph<'g> {
    drafts: Vec<RootDraft<'g>>,
    source_roots: usize,
    statistics: Statistics,
}

impl fmt::Debug for LimitedGraph<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("LimitedGraph")
            .field(
                "roots",
                &self.known_roots().map(Iterator::collect::<Vec<_>>),
            )
            .field("statistics", &self.statistics)
            .finish()
    }
}

impl<'g> LimitedGraph<'g> {
    pub fn statistics(&self) -> Statistics {
        self.statistics
    }

    /// The source roots reached, application then standard modules, in the order a finished
    /// run lists them. `None` when the run stopped before reaching any, which does not mean
    /// the program has none.
    pub fn known_roots(&self) -> Option<impl Iterator<Item = KnownRoot<'g>> + '_> {
        (self.source_roots > 0 && !self.drafts.is_empty()).then(|| {
            self.drafts
                .iter()
                .take(self.source_roots)
                .map(|root| KnownRoot {
                    site: root.site,
                    owner: root.owner,
                })
        })
    }
}

impl<'g> GraphReport<'g> {
    pub fn context(&self) -> GraphId {
        self.context.clone()
    }
    pub fn test_mode(&self) -> bool {
        self.test_mode
    }
    pub fn completion(&self) -> GraphCompletion {
        self.completion
    }
    /// Application then standard modules, by root-relative path and, after
    /// each startup, declaration offset.
    pub fn roots(&self) -> &[RootReport<'g>] {
        &self.bodies[..self.source_roots]
    }
    /// Reached active frames in discovery order. These do not discharge their
    /// implementation's source root or any protected release contract.
    pub fn active_disposers(&self) -> &[RootReport<'g>] {
        &self.bodies[self.source_roots..]
    }
    /// Ordinary findings in local checking order, then bounded delivery
    /// findings. Each canonical witness is recorded once, not once per caller.
    pub fn findings(&self) -> &[Finding<'g>] {
        &self.findings
    }
    pub fn open_obligations(&self) -> &'static [GraphObligation] {
        &[
            GraphObligation::IntrinsicCancellation,
            GraphObligation::MaskingAndJoin,
            GraphObligation::EmbeddedAndUnreachedSource,
        ]
    }
    pub fn statistics(&self) -> Statistics {
        self.statistics
    }
}

pub fn analyze_ownership<'g>(
    receipt: &TypedReceipt<'_, 'g>,
    limits: AnalysisLimits,
) -> Run<GraphReport<'g>, LimitedGraph<'g>> {
    let typed = receipt.report;
    let graph = typed.inventory().graph();
    let mut draft = Draft::default();
    let mut budget = Budget {
        limits,
        statistics: Statistics::default(),
    };
    let Ok(bodies) = analyze(typed, &mut draft, &mut budget) else {
        return Run::ResourceLimit(LimitedGraph {
            drafts: draft.bodies,
            source_roots: draft.source_roots,
            statistics: budget.statistics,
        });
    };
    let Draft {
        source_roots,
        findings,
        ..
    } = draft;
    Run::Finished(GraphReport {
        context: graph.id(),
        test_mode: graph.request().test_mode,
        completion: if findings.is_empty() {
            GraphCompletion::Incomplete
        } else {
            GraphCompletion::SourceRejected
        },
        source_roots,
        bodies,
        findings,
        statistics: budget.statistics,
    })
}

#[derive(Default)]
struct Draft<'g> {
    source_roots: usize,
    bodies: Vec<RootDraft<'g>>,
    findings: Vec<Finding<'g>>,
}

struct RootDraft<'g> {
    site: Site<'g>,
    owner: BodyOwner<'g>,
    blocked_at: Option<Site<'g>>,
    enabled_frame: Delivery<'g, Cancellation<'g>>,
    selected_call: Delivery<'g, Box<GraphRetainingCall<'g>>>,
    forwarded_call: Delivery<'g, Box<GraphForwardedRetainingCall<'g>>>,
    replacement: Delivery<'g, Box<ReplacementCancellation<'g>>>,
    dependencies: Vec<Dependency<'g>>,
}

#[derive(Default)]
struct ModuleFacts<'a, 'g> {
    nodes: NodeIndex<'a, 'g>,
    startup: usize,
}

#[derive(Clone, Copy, Default)]
struct RootFacts<'a, 'g> {
    body: Option<&'a BodyFacts<'g>>,
    header: Option<&'a DeclarationFacts<'g>>,
    implementation: Option<(&'a ImplementationFacts<'g>, bool)>,
}

struct WorkItem<'a, 'g> {
    module: &'g Module,
    module_index: usize,
    declaration: Option<&'g Declaration>,
    facts: RootFacts<'a, 'g>,
    active: Option<usize>,
    parents: Vec<usize>,
    ordinary_completion: Completion,
    blocked_at: Option<Site<'g>>,
    ordinary: Option<Mir<'g>>,
    empty_entry: Option<Site<'g>>,
    retains: RetainsFact,
    delivery_points: Option<(bool, usize)>,
    trace: Option<flow::CancellationTrace<'a, 'g>>,
    replacement: Option<(flow::ReplacementCandidate<'g>, usize, usize)>,
    replacement_proof: Option<Box<ReplacementCancellation<'g>>>,
    call_targets: BTreeMap<usize, usize>,
    enabled_proof: Option<Cancellation<'g>>,
    retaining_parameters: Option<[Place<'g>; 3]>,
    selected_proof: Option<Box<GraphRetainingCall<'g>>>,
    selected_gate: Option<Place<'g>>,
    retaining_leaf: Option<usize>,
    forwarded_proof: Option<Box<GraphForwardedRetainingCall<'g>>>,
}

type FindingIndex = BTreeMap<(usize, NodeId, NodeId, Conflict), usize>;

fn record_finding<'g>(
    report: &mut Draft<'g>,
    findings: &mut FindingIndex,
    item: &WorkItem<'_, 'g>,
    site: NodeId,
    related: NodeId,
    kind: Conflict,
    budget: &mut Budget,
) -> Result<usize, ()> {
    let key = (item.module_index, site, related, kind);
    budget.step(1)?;
    if let Some(&index) = findings.get(&key) {
        return Ok(index);
    }
    budget.reserve(2)?;
    let index = report.findings.len();
    findings.insert(key, index);
    report
        .findings
        .push(finding(item.module, site, related, kind));
    Ok(index)
}

pub(super) fn charge_key(key: &ModuleKey, probes: usize, budget: &mut Budget) -> Result<(), ()> {
    keyed::charge_probes(key, probes, budget)
}

type RootIndex = BTreeMap<(usize, usize, DeclarationKind), usize>;

fn local_key(module: usize, id: &DeclarationId) -> (usize, usize, DeclarationKind) {
    (module, id.start, id.kind)
}

fn find_root(
    modules: &[Module],
    roots: &RootIndex,
    id: &DeclarationId,
    budget: &mut Budget,
) -> Result<Option<usize>, ()> {
    let Some(module) = keyed::module_position(modules, &id.module, budget)? else {
        return Ok(None);
    };
    budget.step(1)?;
    Ok(roots.get(&local_key(module, id)).copied())
}

fn push_body<'a, 'g>(
    module: &'g Module,
    module_index: usize,
    declaration: Option<&'g Declaration>,
    report: &mut Draft<'g>,
    work: &mut Vec<WorkItem<'a, 'g>>,
    budget: &mut Budget,
) -> Result<usize, ()> {
    budget.reserve(2)?;
    let index = work.len();
    report.bodies.push(RootDraft {
        site: site_at(module, declaration.map_or(module.syntax.root, |d| d.node)),
        owner: declaration.map_or(BodyOwner::Startup, |d| BodyOwner::Declaration(&d.id)),
        blocked_at: None,
        enabled_frame: Delivery::Unresolved,
        selected_call: Delivery::Unresolved,
        forwarded_call: Delivery::Unresolved,
        replacement: Delivery::Unresolved,
        dependencies: Vec::new(),
    });
    work.push(WorkItem {
        module,
        module_index,
        declaration,
        facts: RootFacts::default(),
        active: None,
        parents: Vec::new(),
        ordinary_completion: Completion::Incomplete,
        blocked_at: None,
        ordinary: None,
        empty_entry: None,
        retains: RetainsFact::default(),
        delivery_points: None,
        trace: None,
        replacement: None,
        replacement_proof: None,
        call_targets: BTreeMap::new(),
        enabled_proof: None,
        retaining_parameters: None,
        selected_proof: None,
        selected_gate: None,
        retaining_leaf: None,
        forwarded_proof: None,
    });
    Ok(index)
}

fn analyze<'g>(
    typed: &TypedReport<'g>,
    report: &mut Draft<'g>,
    budget: &mut Budget,
) -> Result<Vec<RootReport<'g>>, ()> {
    let inventory = typed.inventory();
    let graph = inventory.graph();
    let modules = graph.modules();
    let mut work = Vec::new();
    let mut by_declaration = BTreeMap::new();
    let mut facts = Vec::new();
    let mut family_count = 0usize;
    for (module_index, module) in modules.iter().enumerate() {
        budget.reserve(1)?;
        let startup = push_body(module, module_index, None, report, &mut work, budget)?;
        facts.push(ModuleFacts {
            startup,
            ..ModuleFacts::default()
        });
        report.source_roots += 1;
        for declaration in &module.declarations {
            budget.step(1)?;
            match declaration.id.kind {
                DeclarationKind::Family if declaration.scope.is_none() => {
                    family_count = family_count.checked_add(1).ok_or(())?;
                    continue;
                }
                DeclarationKind::Function
                | DeclarationKind::Implementation
                | DeclarationKind::Expectation => {}
                _ => continue,
            }
            budget.reserve(1)?;
            let index = push_body(
                module,
                module_index,
                Some(declaration),
                report,
                &mut work,
                budget,
            )?;
            by_declaration.insert(local_key(module_index, &declaration.id), index);
            report.source_roots += 1;
        }
    }
    for node in typed.bodies().typed_nodes() {
        budget.step(1)?;
        if let Some(module) = keyed::module_position(modules, node.site.module, budget)? {
            budget.reserve(1)?;
            facts[module].nodes.insert(node.site.node, node);
        }
    }
    for body in typed.bodies().checked_bodies() {
        budget.step(1)?;
        if let Some(module) = keyed::module_position(modules, body.site.module, budget)? {
            let index = match body.owner {
                BodyOwner::Startup => Some(facts[module].startup),
                BodyOwner::Declaration(id) => {
                    budget.step(1)?;
                    by_declaration.get(&local_key(module, id)).copied()
                }
            };
            if let Some(index) = index {
                work[index].facts.body = Some(body);
            }
        }
    }
    for header in inventory.type_facts().declarations() {
        budget.step(1)?;
        let id = &header.declaration.id;
        if id.kind == DeclarationKind::Function
            && let Some(index) = find_root(modules, &by_declaration, id, budget)?
        {
            work[index].facts.header = Some(header);
        }
    }
    let mut families = BTreeSet::new();
    for source in graph.implementations() {
        budget.step(1)?;
        let id = &source.family;
        let Some(module) = keyed::module_position(modules, &id.module, budget)? else {
            continue;
        };
        let key = local_key(module, id);
        budget.step(1)?;
        if families.contains(&key) {
            continue;
        }
        budget.reserve(1)?;
        families.insert(key);
        charge_key(&id.module, family_count, budget)?;
        if let Some(family) = inventory.captured_family(id) {
            for body in &family.implementations {
                budget.step(1)?;
                if let Some(index) =
                    find_root(modules, &by_declaration, &body.source.declaration, budget)?
                {
                    work[index].facts.implementation =
                        Some((body, family.header.binders.is_empty()));
                }
            }
        }
    }

    let dispose = typed.dispose_role().map(|role| &role.id);
    let lookup = typed.list_lookup_bridge().map(|bridge| &bridge.id);
    let mut reverse_edges = 0usize;
    let mut findings = FindingIndex::new();
    let mut cache = QueryCache::default();
    let mut index = 0;
    while index < work.len() {
        budget.step(1)?;
        let item = &work[index];
        let module = item.module;
        let lowered = lower_indexed(
            typed,
            item,
            &facts[item.module_index].nodes,
            index >= report.source_roots,
            Lowering::new(budget, &mut cache),
        );
        match lowered {
            Err(Stop::Limit) => return Err(()),
            Err(Stop::Pending(node)) => {
                let root = &mut report.bodies[index];
                root.blocked_at = Some(site_at(module, node));
            }
            Err(Stop::Rejected {
                site,
                related,
                kind,
            }) => {
                record_finding(report, &mut findings, item, site, related, kind, budget)?;
                work[index].ordinary_completion = Completion::SourceRejected;
            }
            Ok(Lowered {
                mir,
                trace,
                replacement,
                empty_entry,
                retains,
            }) => {
                let mut displaced_body = None;
                let mut post_install_leaf = None;
                visit_dependencies_with(&mir, lookup, budget, |block, edge, budget| {
                    budget.reserve(1)?;
                    if matches!(
                        edge.contract,
                        DependencyContract::CallableTransfer(_)
                            | DependencyContract::DeclaredOnceInvocation { .. }
                            | DependencyContract::DeclaredSharedInvocation { .. }
                            | DependencyContract::DeclaredSignature
                            | DependencyContract::SynchronousListArrows { .. }
                            | DependencyContract::ScopedJoin { .. }
                            | DependencyContract::ListI32Disposal { .. }
                            | DependencyContract::ListElementDisposal { .. }
                            | DependencyContract::ListLookup { .. }
                            | DependencyContract::ListI32Iteration { .. }
                            | DependencyContract::ListTextCollection { .. }
                            | DependencyContract::ListTextElementDisposal { .. }
                            | DependencyContract::ListOptionTextCollection { .. }
                            | DependencyContract::OptionTextElementDisposal { .. }
                            | DependencyContract::ListRecordTextCollection { .. }
                            | DependencyContract::RecordTextElementDisposal { .. }
                            | DependencyContract::FreshResultConstructor { .. }
                            | DependencyContract::FreshResultErrorDisposal { .. }
                    ) || closed_release::proved(
                        typed,
                        module,
                        &facts[work[index].module_index].nodes,
                        work[index].facts.header,
                        &mir.blocks[block],
                        edge,
                        index >= report.source_roots,
                        family_count,
                        budget,
                    )? || closed_bridge(typed, &edge, budget)?
                    {
                        report.bodies[index].dependencies.push(edge);
                        return Ok(());
                    }
                    let id = edge.declaration;
                    let target = match edge.contract {
                        DependencyContract::OrdinaryCall
                            if matches!(
                                id.kind,
                                DeclarationKind::Function | DeclarationKind::Implementation
                            ) =>
                        {
                            find_root(modules, &by_declaration, id, budget)?
                        }
                        DependencyContract::ActiveDisposer
                            if id.kind == DeclarationKind::Implementation
                                && id.module.origin == Origin::Application =>
                        'active: {
                            let Some(source) = find_root(modules, &by_declaration, id, budget)?
                            else {
                                break 'active None;
                            };
                            let item = &work[source];
                            if let Some(target) = item.active {
                                break 'active Some(target);
                            }
                            let (Some((body, _)), Some(dispose)) =
                                (item.facts.implementation, dispose)
                            else {
                                break 'active None;
                            };
                            charge_key(&body.source.family.module, 1, budget)?;
                            if &body.source.family != dispose {
                                break 'active None;
                            }
                            let source_facts = item.facts;
                            let target = push_body(
                                item.module,
                                item.module_index,
                                item.declaration,
                                report,
                                &mut work,
                                budget,
                            )?;
                            work[target].facts = source_facts;
                            work[source].active = Some(target);
                            Some(target)
                        }
                        _ => None,
                    };
                    report.bodies[index].dependencies.push(edge);
                    if let Some(target) = target {
                        budget.reserve(1)?;
                        work[target].parents.push(index);
                        reverse_edges += 1;
                        if let Some(candidate) = &replacement {
                            match edge.contract {
                                DependencyContract::ActiveDisposer
                                    if block == candidate.site.displacement =>
                                {
                                    displaced_body = Some(target);
                                }
                                DependencyContract::OrdinaryCall
                                    if block == candidate.site.post_install_call =>
                                {
                                    post_install_leaf = Some(target);
                                }
                                _ => {}
                            }
                        }
                        if trace.is_some() && edge.contract == DependencyContract::OrdinaryCall {
                            budget.reserve(1)?;
                            work[index].call_targets.insert(block, target);
                        }
                    } else {
                        let root = &mut report.bodies[index];
                        root.blocked_at.get_or_insert(edge.site);
                    }
                    Ok(())
                })
                .map_err(|_| ())?;
                let item = &mut work[index];
                item.ordinary = Some(mir);
                item.delivery_points = trace.as_ref().map(|trace| trace.delivery_points());
                item.trace = trace;
                item.retains = retains;
                item.replacement = replacement
                    .zip(displaced_body)
                    .zip(post_install_leaf)
                    .map(|((candidate, body), leaf)| (candidate, body, leaf));
                item.empty_entry = empty_entry;
            }
        }
        index += 1;
    }

    budget.step(work.len().checked_mul(5).ok_or(())?)?;
    budget.step(reverse_edges.checked_mul(2).ok_or(())?)?;
    budget.reserve(work.len())?;
    let mut queue = VecDeque::with_capacity(work.len());
    for (root, item) in report.bodies.iter().zip(&mut work) {
        item.blocked_at = root.blocked_at;
        if item.ordinary_completion != Completion::SourceRejected {
            item.ordinary_completion = if root.blocked_at.is_some() {
                Completion::Incomplete
            } else {
                Completion::Checked
            };
        }
    }
    propagate(&mut work, &mut queue, Completion::SourceRejected);
    propagate(&mut work, &mut queue, Completion::Incomplete);
    check_enabled_frames(&mut work, report, &mut findings, budget)?;
    check_selected_calls(&mut work, report, budget)?;
    guard_retained_deliveries(&mut work, report, budget)?;

    budget.step(work.len())?;
    budget.reserve(work.len())?;
    let mut roots = Vec::with_capacity(work.len());
    for (root, item) in std::mem::take(&mut report.bodies).into_iter().zip(work) {
        let RootDraft {
            site,
            owner,
            blocked_at: _,
            mut enabled_frame,
            mut selected_call,
            mut forwarded_call,
            mut replacement,
            dependencies,
        } = root;
        if let Some(proof) = item.enabled_proof {
            enabled_frame = Delivery::Proved(proof);
        }
        if let Some(proof) = item.selected_proof {
            selected_call = Delivery::Proved(proof);
        }
        if let Some(proof) = item.forwarded_proof {
            forwarded_call = Delivery::Proved(proof);
        }
        if let Some(proof) = item.replacement_proof {
            replacement = Delivery::Proved(proof);
        }
        roots.push(RootReport {
            site,
            owner,
            ordinary_completion: item.ordinary_completion,
            blocked_at: item.blocked_at,
            ordinary_mir: (item.ordinary_completion == Completion::Checked)
                .then_some(item.ordinary)
                .flatten(),
            enabled_frame,
            selected_call,
            forwarded_call,
            replacement,
            dependencies,
        });
    }
    Ok(roots)
}

fn propagate(work: &mut [WorkItem<'_, '_>], queue: &mut VecDeque<usize>, completion: Completion) {
    queue.extend(
        work.iter()
            .enumerate()
            .filter_map(|(i, item)| (item.ordinary_completion == completion).then_some(i)),
    );
    while let Some(index) = queue.pop_front() {
        let blocked_at = work[index].blocked_at;
        for i in 0..work[index].parents.len() {
            let parent = work[index].parents[i];
            let item = &mut work[parent];
            if item.ordinary_completion != completion
                && item.ordinary_completion != Completion::SourceRejected
            {
                item.ordinary_completion = completion;
                item.blocked_at = blocked_at;
                queue.push_back(parent);
            }
        }
    }
}

fn guard_retained_deliveries<'g>(
    work: &mut [WorkItem<'_, 'g>],
    report: &mut Draft<'g>,
    budget: &mut Budget,
) -> Result<(), ()> {
    let measure = std::env::var_os("RILL_GUARD_MEASURE").is_some();
    let mut marked = Vec::new();
    for index in 0..report.source_roots {
        budget.step(1)?;
        let item = &work[index];
        if item.retains.any()
            && item.module.key.origin == Origin::Application
            && item.ordinary_completion == Completion::Checked
            && item.enabled_proof.is_none()
            && item.selected_proof.is_none()
            && item.forwarded_proof.is_none()
            && !matches!(
                report.bodies[index].enabled_frame,
                Delivery::Rejected { .. }
            )
            && !matches!(
                report.bodies[index].selected_call,
                Delivery::Rejected { .. }
            )
            && !matches!(
                report.bodies[index].forwarded_call,
                Delivery::Rejected { .. }
            )
        {
            let site = report.bodies[index].site;
            work[index].ordinary_completion = Completion::Incomplete;
            work[index].blocked_at.get_or_insert(site);
            marked.push(index);
        }
    }
    if measure {
        for &index in &marked {
            log_guard_mark(work, index, "direct");
        }
    }
    if marked.is_empty() {
        return Ok(());
    }
    let before: Vec<Completion> = work.iter().map(|item| item.ordinary_completion).collect();
    budget.step(work.len())?;
    budget.reserve(work.len())?;
    let mut queue = VecDeque::with_capacity(work.len());
    propagate(work, &mut queue, Completion::Incomplete);
    if measure {
        for (index, item) in work.iter().enumerate() {
            if before[index] != item.ordinary_completion
                && item.ordinary_completion == Completion::Incomplete
            {
                log_guard_mark(work, index, "propagated");
            }
        }
    }
    Ok(())
}

fn log_guard_mark(work: &[WorkItem<'_, '_>], index: usize, how: &str) {
    let item = &work[index];
    let owner = match item.declaration {
        None => "startup".to_owned(),
        Some(declaration) => format!(
            "{:?}:{}",
            declaration.id.kind,
            declaration.name.as_deref().unwrap_or("#")
        ),
    };
    let delivery = match item.delivery_points {
        Some((loop_delivery, calls)) => format!("loop={loop_delivery} calls={calls}"),
        None => match item.ordinary.as_ref() {
            Some(mir) => format!(
                "unproved loop={} calls={}",
                block_graph_has_cycle(&mir.blocks),
                mir.blocks
                    .iter()
                    .filter(|block| is_call_operation(&block.operation))
                    .count()
            ),
            None => "unmeasured".to_owned(),
        },
    };
    let line = format!(
        "guard {} {} {} {how} trace={} retained(one={},two={},exclusive={}) replacement={} delivery={delivery}",
        std::env::var("RILL_GUARD_MEASURE_PROGRAM").unwrap_or_else(|_| "-".to_owned()),
        item.module.key.path,
        owner,
        if item.delivery_points.is_some() {
            "B"
        } else {
            "A"
        },
        item.retains.one_hop,
        item.retains.two_hop,
        item.retains.exclusive_bool,
        item.replacement_proof.is_some(),
    );
    let mut line = line;
    line.push('\n');
    match std::env::var("RILL_GUARD_MEASURE") {
        Ok(path) if path != "1" && path != "stderr" => {
            use std::io::Write;
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                let _ = file.write_all(line.as_bytes());
            }
        }
        _ => eprintln!("{line}"),
    }
}

fn is_call_operation(operation: &Operation<'_>) -> bool {
    matches!(
        operation,
        Operation::Call { .. }
            | Operation::CallBorrowingRecord { .. }
            | Operation::CallCallableTransfer { .. }
            | Operation::CallExclusiveView { .. }
            | Operation::CallIntoTemporary { .. }
            | Operation::CallListArrows { .. }
            | Operation::CallRetaining { .. }
            | Operation::CallRetainingNoInput { .. }
            | Operation::CallRetainingPair { .. }
            | Operation::CallRetainingWithBool { .. }
            | Operation::CallRetainingWithOptionBool { .. }
            | Operation::CallScalarCopy { .. }
            | Operation::CallScalarDispose { .. }
    )
}

fn block_graph_has_cycle(blocks: &[Block<'_>]) -> bool {
    fn visit(block: usize, blocks: &[Block<'_>], color: &mut Vec<u8>) -> bool {
        color[block] = 1;
        let edges: &[usize] = match &blocks[block].terminator {
            Terminator::Goto(target) => std::slice::from_ref(target),
            Terminator::Branch { yes, no } | Terminator::BranchOn { yes, no, .. } => &[*yes, *no],
            _ => &[],
        };
        for &next in edges {
            if color[next] == 1 || (color[next] == 0 && visit(next, blocks, color)) {
                return true;
            }
        }
        color[block] = 2;
        false
    }
    let mut color = vec![0u8; blocks.len()];
    (0..blocks.len()).any(|block| color[block] == 0 && visit(block, blocks, &mut color))
}

fn check_enabled_frames<'g>(
    work: &mut [WorkItem<'_, 'g>],
    report: &mut Draft<'g>,
    findings: &mut FindingIndex,
    budget: &mut Budget,
) -> Result<(), ()> {
    for index in 0..report.source_roots {
        budget.step(1)?;
        if let Some((candidate, body, leaf)) = work[index].replacement.take()
            && work[index].ordinary_completion == Completion::Checked
            && let Some(entry) = work[leaf].empty_entry
        {
            work[index].replacement_proof = candidate
                .finish(
                    work[index].ordinary.as_ref().unwrap(),
                    work[body].ordinary.as_ref().unwrap(),
                    entry,
                    budget,
                )
                .map_err(|_| ())?;
        }
        let Some(trace) = work[index].trace.take() else {
            continue;
        };
        let item = &work[index];
        let ordinary_checked = item.ordinary_completion == Completion::Checked;
        let mut known_entry = false;
        let mut unknown_entry = !ordinary_checked;
        let retaining_block = trace.retaining_call_block().filter(|_| ordinary_checked);
        let mut retaining_leaf = None;
        for (&block, &target) in &item.call_targets {
            budget.step(1)?;
            known_entry |= work[target].empty_entry.is_some();
            unknown_entry |= work[target].empty_entry.is_none();
            if retaining_block == Some(block)
                && matches!(item.ordinary.as_ref().unwrap().blocks[block].operation,
                    Operation::CallRetainingWithBool { second_input: None, ref arguments, .. } if arguments.len() == 3)
            {
                retaining_leaf = Some(target);
            }
        }
        match trace.finish(
            item.ordinary.as_ref().unwrap(),
            |block, _, budget| {
                budget.step(1)?;
                Ok(item
                    .call_targets
                    .get(&block)
                    .and_then(|&target| work[target].empty_entry))
            },
            known_entry,
            unknown_entry,
            budget,
        ) {
            Ok(Some(proof)) => {
                work[index].retaining_parameters = trace.retaining_parameters();
                work[index].enabled_proof = Some(proof);
            }
            Err(Stop::Limit) => return Err(()),
            Err(Stop::Rejected {
                site,
                related,
                kind: kind @ Conflict::CancellationEscape { .. },
            }) => {
                budget.reserve(1)?;
                let finding_id =
                    record_finding(report, findings, item, site, related, kind, budget)?;
                report.bodies[index].enabled_frame = Delivery::Rejected {
                    finding_id,
                    via_call: None,
                };
                if ordinary_checked {
                    work[index].retaining_parameters = trace.retaining_parameters();
                }
            }
            Ok(None) | Err(Stop::Pending(_) | Stop::Rejected { .. }) => {}
        }
        if retaining_block.is_some() {
            work[index].retaining_leaf = retaining_leaf;
            work[index].trace = Some(trace);
        }
    }
    Ok(())
}

fn check_selected_calls<'g>(
    work: &mut [WorkItem<'_, 'g>],
    report: &mut Draft<'g>,
    budget: &mut Budget,
) -> Result<(), ()> {
    let mut forwarding_candidates = Vec::new();
    for index in 0..report.source_roots {
        budget.step(1)?;
        let Some(trace) = work[index].trace.take() else {
            continue;
        };
        let block = trace.retaining_call_block().unwrap();
        let item = &work[index];
        budget.step(1)?;
        let Some(&callee_root) = item.call_targets.get(&block) else {
            continue;
        };
        let mir = item.ordinary.as_ref().unwrap();
        let Some(parameters) = work[callee_root].retaining_parameters else {
            if callee_root != index
                && let Some((_, callee)) = trace.forwarding_call(mir)
                && work[callee_root]
                    .retaining_leaf
                    .is_some_and(|leaf| forwarding::has_leaf_checkpoint(work, report, leaf))
                && work[callee_root]
                    .declaration
                    .is_some_and(|declaration| std::ptr::eq(&declaration.id, callee))
            {
                budget.reserve(1)?;
                forwarding_candidates.push((index, block, callee_root));
                work[index].trace = Some(trace);
            }
            continue;
        };
        let call = match trace.prepare_retaining_call(mir, budget) {
            Ok(Some(call)) => call,
            Err(Stop::Limit) => return Err(()),
            Ok(None) | Err(Stop::Pending(_) | Stop::Rejected { .. }) => continue,
        };
        let site = RetainingCallSite {
            block,
            site: mir.blocks[block].site,
            callee_root,
        };
        let gate = call.forwarded_parameter();
        if let Delivery::Rejected { finding_id, .. } = report.bodies[callee_root].enabled_frame {
            budget.reserve(1)?;
            work[index].selected_gate = gate;
            report.bodies[index].selected_call = Delivery::Rejected {
                finding_id,
                via_call: Some(site),
            };
            continue;
        }
        match call.finish_caller(parameters, budget) {
            Ok(Some((entry, suspended))) => {
                work[index].selected_gate = gate;
                work[index].selected_proof = Some(Box::new(GraphRetainingCall {
                    call: site,
                    caller_entry_site: entry.entry_site,
                    on_caller_entry_delivery: entry.on_entry_delivery,
                    suspended,
                }));
            }
            Err(Stop::Limit) => return Err(()),
            Ok(None) | Err(Stop::Pending(_) | Stop::Rejected { .. }) => {}
        }
    }
    forwarding::check(work, report, forwarding_candidates, budget)
}

pub(super) fn admits_generic_body<'g>(
    typed: &TypedReport<'g>,
    header: &DeclarationFacts<'g>,
) -> bool {
    fn mentions_parameter(ty: &TypeTerm<'_>) -> bool {
        match ty {
            TypeTerm::Parameter { .. } => true,
            TypeTerm::Primitive(_) => false,
            TypeTerm::Reference { referent, .. } => mentions_parameter(referent),
            TypeTerm::Nominal { arguments, .. } => {
                arguments.iter().any(|ty| mentions_parameter(ty))
            }
            TypeTerm::Variant { parent, .. } => mentions_parameter(parent),
            TypeTerm::Tuple(elements) => elements.iter().any(|ty| mentions_parameter(ty)),
            TypeTerm::Callable {
                parameters, result, ..
            } => parameters.iter().any(|ty| mentions_parameter(ty)) || mentions_parameter(result),
        }
    }
    fn symbolic(ty: &TypeTerm<'_>) -> bool {
        match ty {
            TypeTerm::Parameter { .. } => true,
            TypeTerm::Reference { referent, .. } => symbolic(referent),
            other => !mentions_parameter(other),
        }
    }
    let bare = |ty: &TypeTerm<'_>| matches!(ty, TypeTerm::Parameter { .. });
    let borrowed_list = |ty: &TypeTerm<'_>| {
        matches!(ty, TypeTerm::Reference { mutable: false, referent }
            if matches!(referent.as_ref(), TypeTerm::Nominal { declaration, arguments }
                if typed.list_role().is_some_and(|role| std::ptr::eq(*declaration, &role.declaration.id))
                    && matches!(arguments.as_slice(), [element] if bare(element))))
    };
    let borrowed_option = |ty: &TypeTerm<'_>| {
        matches!(ty, TypeTerm::Nominal { declaration, arguments }
            if typed.option_role().is_some_and(|role| std::ptr::eq(*declaration, &role.declaration.id))
                && matches!(arguments.as_slice(), [payload]
                    if matches!(payload.as_ref(), TypeTerm::Reference { mutable: false, referent } if bare(referent))))
    };
    header.binders.is_empty()
        || matches!(&header.shape, DeclarationShape::Function { parameters, result }
                if (symbolic(result) || borrowed_option(result))
                    && parameters.iter().all(|parameter| symbolic(&parameter.ty) || borrowed_list(&parameter.ty)))
            && typed
                .inventory()
                .headers()
                .get(&header.declaration.id)
                .is_some_and(|metadata| metadata.requirements.is_empty())
}

fn lower_indexed<'a, 'g>(
    typed: &'a TypedReport<'g>,
    item: &WorkItem<'a, 'g>,
    nodes: &'a NodeIndex<'a, 'g>,
    active: bool,
    lowering: Lowering<'_, 'a, 'g>,
) -> ResultOf<Lowered<'a, 'g>> {
    let WorkItem {
        module,
        declaration,
        facts,
        ..
    } = *item;
    let site = declaration.map_or(module.syntax.root, |d| d.node);
    let pending = || Stop::Pending(site);
    let body = facts
        .body
        .filter(|body| !body.flow.pending)
        .ok_or_else(pending)?;
    let nodes = Some(nodes);
    let Some(declaration) = declaration else {
        if body.site.node != site {
            return Err(pending());
        }
        return lower_startup_body(typed, module, nodes, lowering);
    };
    if !matches!(body.owner, BodyOwner::Declaration(owner) if std::ptr::eq(owner, &declaration.id))
    {
        return Err(pending());
    }
    let (header, frame, collect_trace) = match declaration.id.kind {
        DeclarationKind::Expectation => {
            if body.site.node != site {
                return Err(pending());
            }
            let result = body.result.as_ref().ok_or_else(pending)?;
            return lower_expectation_body(typed, module, site, result, nodes, lowering);
        }
        DeclarationKind::Function => {
            let header = facts.header.ok_or_else(pending)?;
            if !std::ptr::eq(header.declaration, declaration)
                || !admits_generic_body(typed, header)
                || module.syntax.nodes[site].children.get(1) != Some(&body.site.node)
            {
                return Err(pending());
            }
            (header, Frame::OrdinaryFunction, true)
        }
        DeclarationKind::Implementation if module.key.origin == Origin::Application => {
            let (implementation, closed_family) = facts.implementation.ok_or_else(pending)?;
            let source = implementation.source;
            if !std::ptr::eq(implementation.header.declaration, declaration)
                || source.body_node != body.site.node
            {
                return Err(pending());
            }
            let body = concrete_implementation_body(implementation)?;
            let frame = if active {
                if module.syntax.nodes[site].children.get(1) != Some(&body) {
                    return Err(pending());
                }
                Frame::ActiveDisposer
            } else if closed_family
                && source.family.module.origin == Origin::Application
                && source.family.kind == DeclarationKind::Family
            {
                Frame::PlainImplementation { body }
            } else {
                return Err(pending());
            };
            (&implementation.header, frame, false)
        }
        DeclarationKind::Implementation if module.key.origin == Origin::Standard => {
            let (implementation, _) = facts.implementation.ok_or_else(pending)?;
            let frame = scalar::implementation_frame(
                typed,
                module,
                declaration,
                implementation,
                body,
                lowering.budget,
            )?;
            (&implementation.header, frame, false)
        }
        _ => return Err(pending()),
    };
    lower(typed, module, header, frame, collect_trace, nodes, lowering)
}

pub(super) fn closed_bridge<'g>(
    typed: &TypedReport<'g>,
    edge: &Dependency<'g>,
    budget: &mut Budget,
) -> ResultOf<bool> {
    if edge.contract != DependencyContract::OrdinaryCall
        || edge.declaration.kind != DeclarationKind::Family
    {
        return Ok(false);
    }
    charge_key(&edge.declaration.module, 1, budget)?;
    Ok(typed.env_bridge(edge.declaration).is_some())
}

pub(super) fn visit_dependencies<'g>(
    mir: &Mir<'g>,
    budget: &mut Budget,
    visit: impl FnMut(usize, Dependency<'g>, &mut Budget) -> ResultOf<()>,
) -> ResultOf<()> {
    visit_dependencies_with(mir, None, budget, visit)
}

pub(super) fn visit_dependencies_with<'g>(
    mir: &Mir<'g>,
    lookup: Option<&'g DeclarationId>,
    budget: &mut Budget,
    mut visit: impl FnMut(usize, Dependency<'g>, &mut Budget) -> ResultOf<()>,
) -> ResultOf<()> {
    use crate::analysis::typed::ListTraversal::Owned;
    use DependencyContract::*;
    for (index, block) in mir.blocks.iter().enumerate() {
        budget.step(1)?;
        let mut emit = |declaration, contract, budget: &mut Budget| {
            visit(
                index,
                Dependency {
                    site: block.site,
                    declaration,
                    contract,
                },
                budget,
            )
        };
        match block.operation {
            Operation::Call { callee, .. } if lookup == Some(callee) => {
                emit(callee, ListLookup { bridge: callee }, budget)?
            }
            Operation::Call { callee, .. }
            | Operation::CallBorrowingRecord { callee, .. }
            | Operation::CallIntoTemporary { callee, .. } => emit(callee, OrdinaryCall, budget)?,
            Operation::CallRetaining { callee, .. }
            | Operation::CallRetainingNoInput { callee, .. }
            | Operation::CallRetainingPair { callee, .. }
            | Operation::CallRetainingWithBool { callee, .. }
            | Operation::CallRetainingWithOptionBool { callee, .. } => {
                let contract = if callee.kind == DeclarationKind::Implementation {
                    DeclaredSignature
                } else {
                    OrdinaryCall
                };
                emit(callee, contract, budget)?
            }
            Operation::OpenOwnedListI32 { provider, .. }
            | Operation::AdvanceOwnedListI32 { provider, .. } => emit(
                &provider.implementation.id,
                ListI32Iteration {
                    operation: if matches!(block.operation, Operation::OpenOwnedListI32 { .. }) {
                        CollectionOperation::Iterate(Owned)
                    } else {
                        CollectionOperation::Next(Owned)
                    },
                    bridge: &provider.bridge.id,
                },
                budget,
            )?,
            Operation::OpenOwnedListText { provider, .. }
            | Operation::AdvanceOwnedListText { provider, .. } => emit(
                &provider.implementation.id,
                ListTextCollection {
                    operation: if matches!(block.operation, Operation::OpenOwnedListText { .. }) {
                        CollectionOperation::Iterate(Owned)
                    } else {
                        CollectionOperation::Next(Owned)
                    },
                    bridge: &provider.bridge.id,
                },
                budget,
            )?,
            Operation::OpenOwnedListOptionText { provider, .. }
            | Operation::AdvanceOwnedListOptionText { provider, .. } => emit(
                &provider.implementation.id,
                ListOptionTextCollection {
                    operation: if matches!(
                        block.operation,
                        Operation::OpenOwnedListOptionText { .. }
                    ) {
                        CollectionOperation::Iterate(Owned)
                    } else {
                        CollectionOperation::Next(Owned)
                    },
                    bridge: &provider.bridge.id,
                },
                budget,
            )?,
            Operation::OpenOwnedListRecordText { provider, .. }
            | Operation::AdvanceOwnedListRecordText { provider, .. } => emit(
                &provider.implementation.id,
                ListRecordTextCollection {
                    operation: if matches!(
                        block.operation,
                        Operation::OpenOwnedListRecordText { .. }
                    ) {
                        CollectionOperation::Iterate(Owned)
                    } else {
                        CollectionOperation::Next(Owned)
                    },
                    bridge: &provider.bridge.id,
                },
                budget,
            )?,
            Operation::CallExclusiveView { callee, .. } => emit(callee, DeclaredSignature, budget)?,
            Operation::CallCallableTransfer { callee, layout, .. } => {
                emit(callee, CallableTransfer(layout), budget)?
            }
            Operation::InvokeDeclaredOnce {
                callee,
                invocation,
                origin,
                ..
            } => emit(
                callee,
                DeclaredOnceInvocation {
                    invocation: invocation.node,
                    origin: origin.node,
                },
                budget,
            )?,
            Operation::InvokeDeclaredShared {
                callee,
                invocation,
                origin,
                ..
            } => emit(
                callee,
                DeclaredSharedInvocation {
                    invocation: invocation.node,
                    origin: origin.node,
                },
                budget,
            )?,
            Operation::CallListArrows {
                implementation,
                body,
                ref slots,
            } => {
                emit(
                    implementation,
                    SynchronousListArrows {
                        body: body.node,
                        arrow_bodies: [slots[0].body_site.node, slots[1].body_site.node],
                    },
                    budget,
                )?;
            }
            Operation::ScopedJoin(ref join) => {
                emit(
                    join.implementation,
                    ScopedJoin {
                        bridge: join.bridge,
                        arrow_bodies: join.frames.each_ref().map(|frame| frame.body_site.node),
                    },
                    budget,
                )?;
                for cleanup in &join.parent_exit.cleanup {
                    budget.step(1)?;
                    if let Cleanup::DisposeListI32 {
                        implementation,
                        bridge,
                        ..
                    } = cleanup
                    {
                        emit(implementation, ListI32Disposal { bridge }, budget)?;
                    }
                }
                for frame in &join.frames {
                    if frame.result_origin.is_none() {
                        continue;
                    }
                    for child in &frame.body.blocks {
                        budget.step(1)?;
                        let (declaration, contract) = match child.operation {
                            Operation::ConstructResultError {
                                constructor,
                                variant,
                                wrapper,
                                ..
                            } => (
                                constructor,
                                FreshResultConstructor {
                                    variant,
                                    wrapper,
                                    storage_source: child
                                        .fresh_result_storage
                                        .ok_or(Stop::Pending(child.site.node))?
                                        .path(),
                                },
                            ),
                            Operation::StageScopedValue {
                                retirement:
                                    Cleanup::DropFreshResultError {
                                        origin,
                                        variant,
                                        wrapper,
                                        storage_source,
                                        ..
                                    },
                                ..
                            } => (
                                wrapper,
                                FreshResultErrorDisposal {
                                    origin: origin.node,
                                    variant,
                                    storage_source,
                                },
                            ),
                            _ => continue,
                        };
                        visit(
                            index,
                            Dependency {
                                site: child.site,
                                declaration,
                                contract,
                            },
                            budget,
                        )?;
                    }
                }
            }
            Operation::CopyClosure { ref captures, .. } => {
                budget.step(captures.len())?;
                for capture in captures {
                    if let CaptureCopyEffect::Scalar { implementation, .. } = capture {
                        emit(implementation, OrdinaryCall, budget)?;
                    }
                }
            }
            Operation::CallScalarCopy { implementation, .. }
            | Operation::CallScalarDispose { implementation, .. } => {
                emit(implementation, OrdinaryCall, budget)?
            }
            Operation::DisposeText { element, .. } => emit(
                element.implementation,
                ListTextElementDisposal {
                    bridge: element.bridge,
                },
                budget,
            )?,
            Operation::Dispose { callee, .. } => emit(callee, BuiltinDispose, budget)?,
            Operation::ConstructResultError {
                constructor,
                variant,
                wrapper,
                ..
            } => emit(
                constructor,
                block
                    .fresh_result_storage
                    .map_or(ResultConstructor, |storage_source| FreshResultConstructor {
                        variant,
                        wrapper,
                        storage_source: storage_source.path(),
                    }),
                budget,
            )?,
            Operation::WrapResultFailure { cause_display, .. } => {
                emit(cause_display, RetainedErrorDisplay, budget)?
            }
            Operation::Cleanup(ref actions) => {
                budget.step(actions.len())?;
                for action in actions {
                    match *action {
                        Cleanup::DropFreshResultError {
                            origin,
                            variant,
                            wrapper,
                            storage_source,
                            ..
                        } => emit(
                            wrapper,
                            FreshResultErrorDisposal {
                                origin: origin.node,
                                variant,
                                storage_source,
                            },
                            budget,
                        )?,
                        Cleanup::InvokeDisposer { implementation, .. } => {
                            emit(implementation, ActiveDisposer, budget)?
                        }
                        Cleanup::ReleaseGuard {
                            implementation,
                            entry,
                            ..
                        } => emit(implementation, ProtectedRelease { entry }, budget)?,
                        Cleanup::DisposeListI32 {
                            implementation,
                            bridge,
                            ..
                        } => emit(implementation, ListI32Disposal { bridge }, budget)?,
                        Cleanup::DisposeList {
                            implementation,
                            bridge,
                            element,
                            ..
                        } => emit(
                            implementation,
                            ListElementDisposal { bridge, element },
                            budget,
                        )?,
                        Cleanup::DisposeOwnedListIterI32 {
                            implementation,
                            bridge,
                            ..
                        } => emit(
                            implementation,
                            ListI32Iteration {
                                operation: CollectionOperation::DisposeIterator(Owned),
                                bridge,
                            },
                            budget,
                        )?,
                        Cleanup::DisposeListText {
                            implementation,
                            bridge,
                            element,
                            ..
                        }
                        | Cleanup::DisposeOwnedListIterText {
                            implementation,
                            bridge,
                            element,
                            ..
                        } => {
                            emit(
                                implementation,
                                ListTextCollection {
                                    operation: if matches!(action, Cleanup::DisposeListText { .. })
                                    {
                                        CollectionOperation::DisposeList
                                    } else {
                                        CollectionOperation::DisposeIterator(Owned)
                                    },
                                    bridge,
                                },
                                budget,
                            )?;
                            emit(
                                element.implementation,
                                ListTextElementDisposal {
                                    bridge: element.bridge,
                                },
                                budget,
                            )?;
                        }
                        Cleanup::DisposeListOptionText {
                            implementation,
                            bridge,
                            element,
                            ..
                        }
                        | Cleanup::DisposeOwnedListIterOptionText {
                            implementation,
                            bridge,
                            element,
                            ..
                        } => {
                            emit(
                                implementation,
                                ListOptionTextCollection {
                                    operation: if matches!(
                                        action,
                                        Cleanup::DisposeListOptionText { .. }
                                    ) {
                                        CollectionOperation::DisposeList
                                    } else {
                                        CollectionOperation::DisposeIterator(Owned)
                                    },
                                    bridge,
                                },
                                budget,
                            )?;
                            emit(
                                element.payload.implementation,
                                OptionTextElementDisposal {
                                    some: element.some,
                                    none: element.none,
                                    bridge: element.payload.bridge,
                                },
                                budget,
                            )?;
                        }
                        Cleanup::DisposeOwnedListIterRecordText {
                            implementation,
                            bridge,
                            element,
                            ..
                        } => {
                            emit(
                                implementation,
                                ListRecordTextCollection {
                                    operation: CollectionOperation::DisposeIterator(Owned),
                                    bridge,
                                },
                                budget,
                            )?;
                            emit(
                                element.field.implementation,
                                RecordTextElementDisposal {
                                    record: element.record,
                                    bridge: element.field.bridge,
                                },
                                budget,
                            )?;
                        }
                        Cleanup::DropYieldedOptionText { element, .. } => emit(
                            element.payload.implementation,
                            OptionTextElementDisposal {
                                some: element.some,
                                none: element.none,
                                bridge: element.payload.bridge,
                            },
                            budget,
                        )?,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}
