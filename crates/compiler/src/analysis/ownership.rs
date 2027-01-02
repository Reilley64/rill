use super::DeclarationFacts;
use super::declarations::{Budget, FieldClass};
use super::scalars::{BodyOwner, NodeFactKind, NodeFacts, Site};
use super::typed::{CollectionProvider, CollectionRepresentation, TypedReceipt, TypedReport};
use super::{
    AnalysisLimits, DeclarationShape, InvocationMode, Module, NodeId, QueryError, Run, Statistics,
    Type, TypeTerm, retained_bool_contents_type, retained_contents_type, retained_i32_record,
    retained_record_contents,
};
use crate::loader::{
    CollectionArtifact, Declaration, DeclarationId, DeclarationKind, DeclarationOrdinal, keyed,
};
use crate::source::Span;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;

mod build;
mod flow;
mod graph;
mod join;
mod scalar;
mod tail_calls;

pub use tail_calls::{Definitions, definitions_built, is_self_tail_call};

pub(in crate::analysis) use graph::Unresolved;
pub use graph::{
    Delivery, Dependency, DependencyContract, GraphCompletion, GraphForwardedRetainingCall,
    GraphObligation, GraphReport, GraphRetainingCall, KnownRoot, LimitedGraph, RetainingCallSite,
    RootReport, analyze_ownership, print_finding, print_root,
};
pub use join::{
    JoinChildState, JoinDelivery, JoinEntry, JoinEvent, JoinNext, JoinWait, ScopedJoinFrame,
    ScopedJoinProof,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Completion {
    Checked,
    SourceRejected,
    Incomplete,
}

#[derive(Debug)]
pub struct Finding<'g> {
    pub site: Site<'g>,
    pub related: Site<'g>,
    /// The backedge or suspended call at which an intrinsic exit exposes the store.
    pub cancellation_delivery: Option<Site<'g>>,
    kind: Conflict,
    internal_function: Option<&'g str>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Conflict {
    Moved,
    Access,
    ForbiddenMove,
    Escape,
    CancellationEscape { delivery: NodeId },
    Release,
    Internal,
}

impl Finding<'_> {
    pub fn code(&self) -> &'static str {
        match self.kind {
            Conflict::Moved => "R0200",
            Conflict::Access => "R0201",
            Conflict::ForbiddenMove => "R0501",
            Conflict::Escape | Conflict::CancellationEscape { .. } => "R0202",
            Conflict::Release => "R0203",
            Conflict::Internal => "R9000",
        }
    }

    /// Set for an `Internal` finding only: the name of the declaration whose
    /// lowering left the value at `site` initialised.
    pub fn internal_function(&self) -> Option<&str> {
        self.internal_function
    }
}

#[derive(Debug)]
pub struct Report<'g> {
    completion: Completion,
    findings: Vec<Finding<'g>>,
    rejected_forwarding_calls: Option<[Site<'g>; 2]>,
    blocked_at: Option<Site<'g>>,
    mir: Option<Mir<'g>>,
    statistics: Statistics,
}

/// A body lowering that ran out of budget. It keeps the statistics it spent and nothing else:
/// no finding, blocker, MIR or verdict.
#[derive(Debug)]
pub struct LimitedBody {
    statistics: Statistics,
}

impl LimitedBody {
    pub fn statistics(&self) -> Statistics {
        self.statistics
    }
}

impl<'g> Report<'g> {
    pub fn completion(&self) -> Completion {
        self.completion
    }
    pub fn findings(&self) -> &[Finding<'g>] {
        &self.findings
    }
    /// For a rejected forwarding context, the outer call and the retaining
    /// call, in that order. The finding identifies the actual leaf checkpoint.
    pub fn rejected_forwarding_calls(&self) -> Option<[Site<'g>; 2]> {
        self.rejected_forwarding_calls
    }
    pub fn blocked_at(&self) -> Option<Site<'g>> {
        self.blocked_at
    }
    pub fn mir(&self) -> Option<&Mir<'g>> {
        self.mir.as_ref()
    }
    pub fn statistics(&self) -> Statistics {
        self.statistics
    }
}

/// A node's slot type, for every node ownership created a slot for.
#[derive(Debug)]
pub struct SlotIndex<'m, 'g>(BTreeMap<NodeId, &'m Type<'g>>);

impl<'m, 'g> SlotIndex<'m, 'g> {
    /// The type [`Mir::slot_type`] returns for `node`: the first slot
    /// ownership created for it.
    pub fn get(&self, node: NodeId) -> Option<&'m Type<'g>> {
        self.0.get(&node).copied()
    }
}

#[derive(Debug)]
pub struct Mir<'g> {
    pub entry: usize,
    pub blocks: Vec<Block<'g>>,
    slot_types: Vec<(NodeId, Type<'g>)>,
    disposer_bodies: keyed::PathMap<&'g DeclarationId, Mir<'g>>,
    cancellation: Option<Cancellation<'g>>,
    replacement: Option<Box<ReplacementCancellation<'g>>>,
    active_leaf: Option<&'g DeclarationId>,
}

impl<'g> Mir<'g> {
    /// Every slot ownership created, in creation order, with the node it
    /// belongs to and the type it recorded where it created the slot.
    pub fn slot_types(&self) -> impl Iterator<Item = (NodeId, &Type<'g>)> {
        self.slot_types.iter().map(|(node, ty)| (*node, ty))
    }

    /// How many slots ownership created.
    pub fn slot_type_count(&self) -> usize {
        self.slot_types.len()
    }

    /// The slot types keyed by node: [`SlotIndex::get`] answers what
    /// [`Mir::slot_type`] answers.
    pub fn slot_index(&self) -> SlotIndex<'_, 'g> {
        let mut first = BTreeMap::new();
        for (node, ty) in &self.slot_types {
            first.entry(*node).or_insert(ty);
        }
        SlotIndex(first)
    }

    /// The type of the storage a place rooted at `node` names, as ownership
    /// recorded it where it created the node's first slot. A record's root slot
    /// comes before its members, so a place's root names the record, not a
    /// member.
    pub fn slot_type(&self, node: NodeId) -> Option<&Type<'g>> {
        self.slot_types
            .iter()
            .find(|(at, _)| *at == node)
            .map(|(_, ty)| ty)
    }

    /// On targeted root MIR, look up a reached active disposer. Graph reports
    /// store these frames separately in [`GraphReport::active_disposers`].
    pub fn disposer(&self, implementation: &DeclarationId) -> Option<&Mir<'g>> {
        self.disposer_bodies
            .iter()
            .find_map(|(id, body)| (**id == *implementation).then_some(body))
    }

    /// A checked disposal-through-install interval, not a whole-frame proof.
    pub fn replacement_cancellation(&self) -> Option<&ReplacementCancellation<'g>> {
        self.replacement.as_deref()
    }

    /// Intrinsic cancellation proof for a supported flat frame, including
    /// suspended state at an admitted retaining call or exact Bool forwarding call.
    /// `None` means unknown, not that cancellation is impossible. `Some` does
    /// not certify enclosing callers, deferred regions, or graph-wide roots.
    pub fn cancellation(&self) -> Option<&Cancellation<'g>> {
        self.cancellation.as_ref()
    }
}

/// A reached initialized replacement under ADR 0009. The two uses of the
/// destination denote different owners: displacement consumes the old value;
/// installation consumes the separate stage and initializes the destination.
#[derive(Debug)]
pub struct ReplacementCancellation<'g> {
    pub displacement: usize,
    pub installation: usize,
    pub staged: Place<'g>,
    pub installed: Place<'g>,
    pub implementation: &'g DeclarationId,
    pub deferred: DeferredDisposerCheckpoint<'g>,
    pub callee: &'g DeclarationId,
    pub entry: Site<'g>,
    pub post_install_call: usize,
    ordinary_suffix: usize,
    installed_cleanup: Vec<Cleanup<'g>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplacementRequest {
    Clear,
    Pending,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplacementTrigger {
    UnmaskAfterInstall,
    PostInstallYield,
}

/// Continue in the active disposer; the request survives its suffix and epilogue.
#[derive(Clone, Copy, Debug)]
pub struct DeferredResume {
    pub block: usize,
    pub request: ReplacementRequest,
}

#[derive(Debug)]
pub enum ReplacementSuccessor<'a, 'g> {
    Check(PostInstallCheck<'a, 'g>),
    Continue {
        block: usize,
        request: ReplacementRequest,
    },
    /// Terminal: run installed-owner cleanup under disposal deferral. There
    /// is no ordinary successor or second delivery from this cleanup.
    DisposeInstalledAndExit {
        trigger: ReplacementTrigger,
        cleanup: &'a [Cleanup<'g>],
        deferred: &'a DeferredDisposerCheckpoint<'g>,
    },
}

impl<'g> ReplacementCancellation<'g> {
    fn terminal(&self, trigger: ReplacementTrigger) -> ReplacementSuccessor<'_, 'g> {
        ReplacementSuccessor::DisposeInstalledAndExit {
            trigger,
            cleanup: &self.installed_cleanup,
            deferred: &self.deferred,
        }
    }

    /// After the active disposer returns and installation consumes the stage,
    /// unmasking can deliver a request already pending. Install is not a poll.
    pub fn after_install(
        &self,
        request: ReplacementRequest,
        delivery_enabled: bool,
    ) -> ReplacementSuccessor<'_, 'g> {
        if delivery_enabled && request == ReplacementRequest::Pending {
            self.terminal(ReplacementTrigger::UnmaskAfterInstall)
        } else {
            ReplacementSuccessor::Check(PostInstallCheck {
                interval: self,
                request,
                delivery_enabled,
            })
        }
    }
}

/// Only an installation that did not deliver reaches this check. No intervening
/// operation can change the enclosing mask or clear a pending request.
#[derive(Debug)]
pub struct PostInstallCheck<'a, 'g> {
    interval: &'a ReplacementCancellation<'g>,
    request: ReplacementRequest,
    delivery_enabled: bool,
}

impl<'a, 'g> PostInstallCheck<'a, 'g> {
    pub fn block(&self) -> usize {
        self.interval.post_install_call
    }
    pub fn request(&self) -> ReplacementRequest {
        self.request
    }

    /// The inputs are events at this check, not a replacement mask or a new
    /// value for carried state. A fresh request delivers only at an enabled yield.
    pub fn advance(self, fresh_request: bool, yielded: bool) -> ReplacementSuccessor<'a, 'g> {
        if self.delivery_enabled && fresh_request && yielded {
            self.interval.terminal(ReplacementTrigger::PostInstallYield)
        } else {
            ReplacementSuccessor::Continue {
                block: self.interval.ordinary_suffix,
                request: if fresh_request {
                    ReplacementRequest::Pending
                } else {
                    self.request
                },
            }
        }
    }
}

/// A yield with a request at this callee entry leaves the request pending.
/// There is no lexical exit: the caller keeps its stage and the active frame
/// keeps its live locals and remaining initialized fields as in ordinary MIR.
/// Resume the active body, including its field transfer and epilogue, before
/// continuing at the caller's installation block.
#[derive(Debug)]
pub struct DeferredDisposerCheckpoint<'g> {
    /// Indices in the checked active disposer MIR, not in the caller.
    pub call: usize,
    pub resume: usize,
    pub defer_fields: usize,
    pub operand: Place<'g>,
    pub remainder: Place<'g>,
}

impl DeferredDisposerCheckpoint<'_> {
    pub fn after_masked_yield(&self, request: ReplacementRequest) -> DeferredResume {
        DeferredResume {
            block: self.resume,
            request,
        }
    }
}

#[derive(Debug)]
pub struct Cancellation<'g> {
    /// The budget check before the first ordinary instruction of this frame.
    pub entry_site: Site<'g>,
    pub on_entry_delivery: CancellationExit<'g>,
    successors: BTreeMap<usize, CancellationSuccessor<'g>>,
}

impl<'g> Cancellation<'g> {
    /// The delivery proof associated with a reached ordinary MIR block.
    /// Within a known proof, absence means this block contributes no delivery edge.
    /// Call links describe checkpoints inside the callee, not polls at the call instruction.
    pub fn successor(&self, block: usize) -> Option<&CancellationSuccessor<'g>> {
        self.successors.get(&block)
    }
}

#[derive(Debug)]
pub enum CancellationSuccessor<'g> {
    /// Reached after the iteration's lexical cleanup, before the next test.
    LoopBackedge { on_delivery: CancellationExit<'g> },
    /// Delivery at the identified callee's entry exits the suspended caller,
    /// before any normal callee result is produced. The admitted callee has no
    /// arguments or owned state to clean at entry. This is not a caller poll.
    CalleeEntry {
        callee: &'g DeclarationId,
        entry: Site<'g>,
        on_delivery: CancellationExit<'g>,
    },
    /// Delivery in a nonempty, directly called retaining frame, not at the call instruction.
    RetainingCall(Box<RetainingCallCancellation<'g>>),
    /// Transfer a stable Bool into a callee with an admitted retaining call.
    ForwardedRetainingCall(Box<ForwardedRetainingCallCancellation<'g>>),
}

#[derive(Debug)]
pub struct ForwardedRetainingCallCancellation<'g> {
    pub callee: &'g DeclarationId,
    /// The callee's entry and its retaining call to the leaf are separate from this link.
    pub body: Mir<'g>,
    pub leaf_checkpoint: Site<'g>,
    pub suspended: SuspendedForwardingFrame<'g>,
}

#[derive(Debug)]
pub struct SuspendedForwardingFrame<'g> {
    pub argument: CancellationArgument<'g>,
    /// Run only after all delivered cleanup in the callee completes. This does not run
    /// the ordinary suffix or end the stage already transferred to the callee.
    pub caller_cleanup: Vec<Cleanup<'g>>,
}

#[derive(Debug)]
pub struct RetainingCallCancellation<'g> {
    pub callee: &'g DeclarationId,
    /// Formal order. The callee now owns these values; caller cleanup does not end the stages.
    pub arguments: [CancellationArgument<'g>; 3],
    /// Its entry and reached backedges carry the callee's terminal cleanup.
    pub body: Mir<'g>,
    pub destination: Place<'g>,
    /// Conservative backing for caller cleanup at either delivery site, not
    /// the exact contents at a single checkpoint. Excludes the access stage.
    pub possible_backing: Vec<Place<'g>>,
    /// Runs only after the callee checks the slot and cleans its frame, for either delivery site.
    pub caller_cleanup: Vec<Cleanup<'g>>,
}

/// Caller state for bounded delivery inside the selected callee. The callee
/// checks its outward slot and cleans its own frame before this cleanup runs.
#[derive(Debug)]
pub struct SuspendedRetainingFrame<'g> {
    /// Formal order; transferred stages are not caller cleanup operands.
    pub arguments: [CancellationArgument<'g>; 3],
    pub destination: Place<'g>,
    /// Conservative old and compatible input backing, excluding the access stage.
    pub possible_backing: Vec<Place<'g>>,
    pub caller_cleanup: Vec<Cleanup<'g>>,
}

#[derive(Debug)]
pub struct CancellationArgument<'g> {
    pub staged: Place<'g>,
    pub parameter: Place<'g>,
}

/// The terminal successor of an actual budget yield with a pending intrinsic
/// request and delivery enabled. A check without a yield, a yield without a
/// request, or disabled delivery does not take this edge. The ordinary MIR
/// path is separate; this successor neither exports a result nor returns.
#[derive(Debug)]
pub struct CancellationExit<'g> {
    /// Checked before any cleanup. The caller's slot is not a cleanup operand.
    pub retained: Option<RetainedAtDelivery<'g>>,
    pub cleanup: Vec<Cleanup<'g>>,
}

#[derive(Debug)]
pub struct RetainedAtDelivery<'g> {
    pub parameter: Place<'g>,
    /// The last checked outward write; `None` preserves incoming contents.
    pub last_store: Option<Site<'g>>,
}

#[derive(Debug)]
pub struct Block<'g> {
    pub site: Site<'g>,
    pub operation: Operation<'g>,
    pub terminator: Terminator<'g>,
    fresh_result_storage: Option<flow::transfer::FreshStorage<'g>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Place<'g> {
    pub root: Site<'g>,
    pub path: PlaceSteps<'g>,
}

/// The member steps of a place after its root, in written order. A root
/// place carries an empty path and shares one allocation-free value.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaceSteps<'g>(Option<std::sync::Arc<[Projection<'g>]>>);

pub const INLINE_ARGUMENTS: usize = 4;

/// The places a call reads its arguments from, in argument order.
pub enum CallArguments<'g> {
    Inline {
        len: usize,
        places: [Place<'g>; INLINE_ARGUMENTS],
    },
    Spilled(Vec<Place<'g>>),
}

impl<'g> CallArguments<'g> {
    fn new(
        arguments: &[Slot],
        locals: &[Local<'g>],
        module: &'g Module,
        budget: &mut Budget,
    ) -> Result<Self, Stop> {
        let Some(&first) = arguments.first() else {
            return Ok(Self::Spilled(Vec::new()));
        };
        if arguments.len() <= INLINE_ARGUMENTS {
            let first_place = place_of(locals, module, first, budget)?;
            let mut places: [Place<'g>; INLINE_ARGUMENTS] =
                std::array::from_fn(|_| first_place.clone());
            for (place, &slot) in places.iter_mut().zip(arguments) {
                *place = place_of(locals, module, slot, budget)?;
            }
            return Ok(Self::Inline {
                len: arguments.len(),
                places,
            });
        }
        budget.step(arguments.len())?;
        budget.reserve(arguments.len())?;
        let mut built = Vec::with_capacity(arguments.len());
        for &slot in arguments {
            built.push(place_of(locals, module, slot, budget)?);
        }
        Ok(Self::Spilled(built))
    }
}

impl<'g> std::ops::Deref for CallArguments<'g> {
    type Target = [Place<'g>];

    fn deref(&self) -> &[Place<'g>] {
        match self {
            Self::Inline { len, places } => &places[..*len],
            Self::Spilled(places) => places,
        }
    }
}

impl std::fmt::Debug for CallArguments<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Projection<'g> {
    Field(&'g Declaration),
    TupleElement(usize),
    /// An owned position of the exact statically known variant, not a tag test.
    VariantPayload {
        variant: &'g DeclarationId,
        index: usize,
    },
}

impl<'g> PartialEq for Projection<'g> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Field(a), Self::Field(b)) => a.id == b.id,
            (Self::TupleElement(a), Self::TupleElement(b)) => a == b,
            (
                Self::VariantPayload {
                    variant: a,
                    index: c,
                },
                Self::VariantPayload {
                    variant: b,
                    index: d,
                },
            ) => a == b && c == d,
            _ => false,
        }
    }
}

impl<'g> PlaceSteps<'g> {
    pub(super) fn root() -> Self {
        Self(None)
    }

    pub(super) fn of(steps: Vec<Projection<'g>>) -> Self {
        if steps.is_empty() {
            Self(None)
        } else {
            Self(Some(steps.into()))
        }
    }

    pub fn steps(&self) -> &[Projection<'g>] {
        self.0.as_deref().unwrap_or_default()
    }

    pub fn is_root(&self) -> bool {
        self.0.is_none()
    }
}

impl<'g> Place<'g> {
    pub fn field(&self) -> Option<&'g Declaration> {
        match self.path.steps() {
            [Projection::Field(field)] => Some(*field),
            _ => None,
        }
    }

    pub fn tuple_element(&self) -> Option<usize> {
        match self.path.steps() {
            [Projection::TupleElement(position)] => Some(*position),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum ElementIndex<P> {
    Literal(u64),
    Local(P),
}

#[derive(Debug)]
pub enum Operation<'g> {
    None,
    Initialize(Place<'g>),
    Copy {
        from: Place<'g>,
        into: Option<Place<'g>>,
    },
    Move {
        from: Place<'g>,
        into: Option<Place<'g>>,
    },
    /// Move the initialized string stages in written order into a new backing
    /// using the linked `List::from_elements`. No partial List is published.
    CommitListText {
        elements: Vec<Place<'g>>,
        into: Place<'g>,
        backing: CollectionRepresentation<'g>,
        provider: CollectionArtifact<'g>,
    },
    /// Move the initialized record stages in written order into a new backing
    /// using the linked `List::from_elements`. No partial List is published.
    CommitListRecordText {
        elements: Vec<Place<'g>>,
        into: Place<'g>,
        backing: CollectionRepresentation<'g>,
        provider: CollectionArtifact<'g>,
    },
    /// Move the initialized i32 stages in written order into a new backing
    /// using the linked `List::from_elements`. Each stage ends; no partial
    /// List is published.
    CommitListI32 {
        elements: Vec<Place<'g>>,
        into: Place<'g>,
        backing: CollectionRepresentation<'g>,
        provider: CollectionArtifact<'g>,
    },
    OpenOwnedListI32 {
        source: Place<'g>,
        cursor: Place<'g>,
        backing: CollectionRepresentation<'g>,
        provider: CollectionProvider<'g>,
    },
    /// Call the selected `next` once. The yes edge takes `Some`'s i32 into
    /// the binder (or discards it); the no edge sees `None` and an empty cursor.
    AdvanceOwnedListI32 {
        cursor: Place<'g>,
        into: Option<Place<'g>>,
        some: &'g DeclarationId,
        none: &'g DeclarationId,
        provider: CollectionProvider<'g>,
    },
    OpenOwnedListText {
        source: Place<'g>,
        cursor: Place<'g>,
        source_backing: CollectionRepresentation<'g>,
        cursor_backing: CollectionRepresentation<'g>,
        provider: CollectionProvider<'g>,
    },
    /// Remove one string from the cursor on Some and initialize `into` alone.
    /// On None the cursor is empty and `into` stays vacant.
    AdvanceOwnedListText {
        cursor: Place<'g>,
        into: Place<'g>,
        some: &'g DeclarationId,
        none: &'g DeclarationId,
        provider: CollectionProvider<'g>,
    },
    OpenOwnedListOptionText {
        source: Place<'g>,
        cursor: Place<'g>,
        source_backing: CollectionRepresentation<'g>,
        cursor_backing: CollectionRepresentation<'g>,
        provider: CollectionProvider<'g>,
    },
    /// Branch on outer Option<Option<string>>. Only outer Some initializes
    /// `into`, moving the inner Option unchanged, including an inner None.
    AdvanceOwnedListOptionText {
        cursor: Place<'g>,
        into: Place<'g>,
        some: &'g DeclarationId,
        none: &'g DeclarationId,
        provider: CollectionProvider<'g>,
    },
    OpenOwnedListRecordText {
        source: Place<'g>,
        cursor: Place<'g>,
        source_backing: CollectionRepresentation<'g>,
        cursor_backing: CollectionRepresentation<'g>,
        provider: CollectionProvider<'g>,
    },
    /// Remove one record from the cursor on Some and initialize every field
    /// of `into`. On None the cursor is empty and `into` stays vacant.
    AdvanceOwnedListRecordText {
        cursor: Place<'g>,
        into: Place<'g>,
        some: &'g DeclarationId,
        none: &'g DeclarationId,
        provider: CollectionProvider<'g>,
    },
    Borrow {
        source: Place<'g>,
        holder: Place<'g>,
        exclusive: bool,
    },
    Reborrow {
        parent: Place<'g>,
        holder: Place<'g>,
        exclusive: bool,
    },
    /// Read through a shared reference: `from` is the plain reference place,
    /// `path` the member steps into the referent and `into` the destination
    /// place when the read initialises one.
    Dereference {
        from: Place<'g>,
        path: PlaceSteps<'g>,
        into: Option<Place<'g>>,
    },
    /// Read an i32 through the checked view using the linked `List::index` action.
    /// An exclusive view here belongs to a transferred child environment;
    /// reading does not copy the descriptor or create another loan.
    /// The full u64 is checked against the backing at evaluation; out of
    /// bounds is fatal. Only success initializes `into` and reaches the
    /// normal successor.
    ReadListI32 {
        view: Place<'g>,
        backing: Place<'g>,
        exclusive: bool,
        index: u64,
        into: Option<Place<'g>>,
        owner: &'g DeclarationId,
        representation: CollectionArtifact<'g>,
        provider: CollectionArtifact<'g>,
    },
    /// `get` of a List by index: initialize `into` with an Option
    /// whose payload refers to the List's element slot (not a copy of the
    /// stored element). `into` holds a shared loan of `list`, so the reference
    /// ends before the List does. Never traps: an index past the end gives None.
    LookupListElement {
        list: Place<'g>,
        index: ElementIndex<Place<'g>>,
        into: Place<'g>,
        lookup: &'g DeclarationId,
    },
    /// Compare the initialized i32 scratch value with the written literal,
    /// ending the scratch and initializing the bool result.
    EqualI32Literal {
        from: Place<'g>,
        literal: i32,
        into: Place<'g>,
    },
    /// Multiply the initialized i32 by the written literal, checked in every
    /// build. Only success initializes `into` and reaches the normal
    /// successor; overflow panics without unwinding or delivering a stop.
    CheckedI32Multiply {
        left: Place<'g>,
        literal: i32,
        into: Place<'g>,
    },
    /// Multiply the initialized i32 operands left-to-right, checked in every
    /// build. Only success initializes `into` and reaches the normal
    /// successor; overflow panics without unwinding or delivering a stop.
    CheckedI32Mul {
        left: Place<'g>,
        right: Place<'g>,
        into: Place<'g>,
    },
    /// Read the initialized i32 operands left-to-right and add them. As for
    /// `CheckedI32Multiply`, overflow has no cleanup or normal successor.
    CheckedI32Add {
        left: Place<'g>,
        right: Place<'g>,
        into: Place<'g>,
    },
    /// Read the initialized i32 operands left-to-right and subtract them. As
    /// for `CheckedI32Add`, the overflow trap has no cleanup or normal
    /// successor.
    CheckedI32Sub {
        left: Place<'g>,
        right: Place<'g>,
        into: Place<'g>,
    },
    /// Divide the initialized i32 operands, truncating toward zero; a zero
    /// divisor or `i32::MIN` divided by `-1` traps. As for `CheckedI32Add`,
    /// a trap has no cleanup or normal successor.
    CheckedI32Div {
        left: Place<'g>,
        right: Place<'g>,
        into: Place<'g>,
    },
    /// Take the remainder of the initialized i32 operands, with the
    /// dividend's sign; a zero divisor or `i32::MIN` remainder `-1` traps. As
    /// for `CheckedI32Add`, a trap has no cleanup or normal successor.
    CheckedI32Rem {
        left: Place<'g>,
        right: Place<'g>,
        into: Place<'g>,
    },
    /// Read the initialized i32 operand and store its negation; negating
    /// `i32::MIN` traps. As for `CheckedI32Add`, a trap has no cleanup or
    /// normal successor.
    NegateI32 {
        operand: Place<'g>,
        into: Place<'g>,
    },
    NotBool {
        operand: Place<'g>,
        into: Place<'g>,
    },
    EqualI32 {
        left: Place<'g>,
        right: Place<'g>,
        into: Place<'g>,
    },
    NotEqualI32 {
        left: Place<'g>,
        right: Place<'g>,
        into: Place<'g>,
    },
    LessI32 {
        left: Place<'g>,
        right: Place<'g>,
        into: Place<'g>,
    },
    LessEqI32 {
        left: Place<'g>,
        right: Place<'g>,
        into: Place<'g>,
    },
    GreaterI32 {
        left: Place<'g>,
        right: Place<'g>,
        into: Place<'g>,
    },
    GreaterEqI32 {
        left: Place<'g>,
        right: Place<'g>,
        into: Place<'g>,
    },
    /// Format the initialized i32 scratch values of a template's holes in
    /// written order through the selected primitive Show, ending each
    /// scratch and initializing the owned string result. Text pieces are
    /// the template's own; no owner other than the scratch values ends.
    FormatI32Template {
        holes: Vec<Place<'g>>,
        into: Place<'g>,
    },
    /// Initialize a descriptor over a direct, uninterpolated string literal's
    /// program-lifetime static backing (RFC 0006). The backing has no owner:
    /// nothing ends with the holder, and the descriptor carries no loan.
    BorrowStatic {
        holder: Place<'g>,
        literal: Site<'g>,
    },
    CopyReferent {
        from: Place<'g>,
        into: Place<'g>,
    },
    /// Bind a fixed projection relative to a borrow's referent.
    /// No mode moves a member out of the aggregate.
    BindBorrowedMember {
        descriptor: Place<'g>,
        projection: PlaceSteps<'g>,
        into: Place<'g>,
        binding: BorrowedMemberBinding,
    },
    FormClosure {
        closure: Site<'g>,
        capture: Site<'g>,
        mode: InvocationMode,
    },
    FormScopedValueArrow {
        environment: Place<'g>,
        capture: Option<Place<'g>>,
    },
    /// Move the actual checked child output into its unpublished join stage.
    /// The export place identifies the stage within this child. Retirement
    /// describes cleanup only if cancellation later abandons that stage.
    StageScopedValue {
        from: Place<'g>,
        retirement: Cleanup<'g>,
    },
    FormClosurePair {
        closure: Site<'g>,
        captures: [Site<'g>; 2],
        mode: InvocationMode,
    },
    /// Copy the initialized fields in selection order into distinct owned
    /// storage. Scalar fields use the checked scalar copy; text fields execute
    /// CopyText and acquire their own DropCapture obligation. No invocation.
    CopyClosure {
        from: Place<'g>,
        into: Place<'g>,
        origin: Site<'g>,
        captures: Vec<CaptureCopyEffect<'g>>,
    },
    /// A direct call. Each argument is read from its place and a result
    /// is written to `into`, whatever syntax the call's node sits in.
    Call {
        callee: &'g DeclarationId,
        arguments: CallArguments<'g>,
        into: Option<Place<'g>>,
    },
    /// Write the string a staged shared descriptor refers to, and one
    /// newline, to standard output. The call ends the descriptor only.
    WriteLine {
        text: Place<'g>,
    },
    /// Report the string a staged shared descriptor refers to and end the
    /// program. It never returns: no successor block is reached.
    Panic {
        message: Place<'g>,
    },
    /// Append the string a staged shared descriptor refers to to the owned
    /// string an exclusive descriptor refers to. The call ends both
    /// descriptors only.
    AppendText {
        target: Place<'g>,
        text: Place<'g>,
    },
    /// Move a staged pair owner through a closed ordinary specialization, not
    /// an erased invocation or a proof for the callee's open source root.
    CallCallableTransfer {
        callee: &'g DeclarationId,
        argument: Place<'g>,
        into: Place<'g>,
        layout: CallableLayout,
        body: Arc<Mir<'g>>,
    },
    /// Invoke the selected ordinary application body, not a joined child
    /// operation. Both transferred environments end on the normal edge.
    CallListArrows {
        implementation: &'g DeclarationId,
        body: Site<'g>,
        slots: Box<[ListArrowFrame<'g>; 2]>,
    },
    /// Checked commit, wait, and cleanup successors, not an ordinary call.
    ScopedJoin(Box<ScopedJoinProof<'g>>),
    /// Call the selected scalar copy body, ending only the argument stage.
    CallScalarCopy {
        implementation: &'g DeclarationId,
        argument: Place<'g>,
        into: Option<Place<'g>>,
    },
    DisposeText {
        operand: Place<'g>,
        element: TextElementDisposal<'g>,
    },
    /// Transfer the original named operand to the selected scalar disposer.
    /// The callee ends its parameter storage; there is no argument copy.
    CallScalarDispose {
        implementation: &'g DeclarationId,
        operand: Place<'g>,
    },
    /// Call with a staged shared record descriptor. The result may retain the
    /// whole record access and the sources carried by its contents.
    CallBorrowingRecord {
        callee: &'g DeclarationId,
        argument: Place<'g>,
        into: Place<'g>,
    },
    /// Call a family's selected implementation with one staged exclusive
    /// borrow. The caller's contract is the implementation's declared
    /// signature (RFC 0007 line 204), not its body. The returned read-only
    /// view keeps the exclusive restriction on the borrowed place until the
    /// view's last use; it is not a shared downgrade.
    CallExclusiveView {
        callee: &'g DeclarationId,
        argument: Place<'g>,
        into: Place<'g>,
    },
    CallIntoTemporary {
        callee: &'g DeclarationId,
        arguments: Vec<Place<'g>>,
        into: Place<'g>,
    },
    /// Consume a known once environment and transfer its two captured values
    /// into the corresponding result tuple positions.
    InvokeClosurePair {
        receiver: Place<'g>,
        origin: Site<'g>,
        into: Place<'g>,
    },
    /// Move the staged actual pair owner into the private callee's sole
    /// formal and consume it by the callee's one checked once invocation,
    /// whose output the callee returns. As for `InvokeClosurePair`, the two
    /// captured values transfer into `into` and its references keep the
    /// environment's carried sources. `formal` and `invocation` are the
    /// callee's parameter and `formal()` call; `origin` is the actual formation.
    /// No other owner ends; the callee's open source root is not checked.
    InvokeDeclaredOnce {
        callee: &'g DeclarationId,
        formal: Site<'g>,
        invocation: Site<'g>,
        argument: Place<'g>,
        origin: Site<'g>,
        into: Place<'g>,
    },
    /// Pass the staged shared loan of `receiver` to the private callee's sole
    /// `&F` formal, whose one checked read-only invocation through it is the
    /// callee's result. The receiver's one-capture body is its Bool capture,
    /// so `into` is a copy of it and keeps no loan. The frame ends only the
    /// loan in `argument`; `receiver` stays initialized with the caller.
    /// `formal`, `invocation` and `origin` are as for `InvokeDeclaredOnce`.
    InvokeDeclaredShared {
        callee: &'g DeclarationId,
        formal: Site<'g>,
        invocation: Site<'g>,
        argument: Place<'g>,
        receiver: Place<'g>,
        origin: Site<'g>,
        into: Place<'g>,
    },
    /// Copy both values from a known pair environment into a fresh result,
    /// in the order established by FormClosurePair. Descriptors retain their
    /// carried sources without borrowing the receiver's storage. The
    /// environment remains initialized.
    InvokeReadOnlyClosurePair {
        receiver: Place<'g>,
        origin: Site<'g>,
        into: Place<'g>,
    },
    /// Exclusively access the receiver for this operation. Update its sole
    /// owned capture with checked i32 addition, then copy the updated cell
    /// into the result. Overflow panics before the store. `field` identifies
    /// the capture stage of the forming arrow, not the outer scalar's storage.
    InvokeMutableI32Cell {
        receiver: Place<'g>,
        origin: Site<'g>,
        field: Site<'g>,
        addend: i32,
        into: Place<'g>,
    },
    /// A direct call may retain an input's backing in the destination's
    /// contents, including the exclusive restriction on a shared view.
    CallRetaining {
        callee: &'g DeclarationId,
        destination: RetainedPlace<'g>,
        input: Place<'g>,
    },
    /// A direct call that passes the destination alone. It adds no source and
    /// ends none: the contents keep every source they already held.
    CallRetainingNoInput {
        callee: &'g DeclarationId,
        destination: RetainedPlace<'g>,
    },
    /// A direct call can retain either of two compatible Bool inputs.
    /// Input stages are listed in parameter order, omitting the destination.
    CallRetainingPair {
        callee: &'g DeclarationId,
        destination: RetainedPlace<'g>,
        inputs: [Place<'g>; 2],
    },
    /// `arguments` lists already-staged operands in formal parameter order.
    /// Only compatible reference inputs contribute backing; the Bool stage carries none.
    CallRetainingWithBool {
        callee: &'g DeclarationId,
        destination: RetainedPlace<'g>,
        arguments: Vec<Place<'g>>,
        input: Place<'g>,
        second_input: Option<Place<'g>>,
    },
    /// A direct call with staged `(destination, seed, gate)` in formal order.
    /// Only `seed` can add backing to the destination. Neither the canonical
    /// `Option<bool>` gate nor the result carries loans.
    CallRetainingWithOptionBool {
        callee: &'g DeclarationId,
        destination: RetainedPlace<'g>,
        arguments: [Place<'g>; 3],
        into: Place<'g>,
    },
    TestVariant {
        operand: Place<'g>,
        path: PlaceSteps<'g>,
        success: &'g DeclarationId,
    },
    CopyOptionPayload {
        operand: Place<'g>,
        into: Place<'g>,
    },
    /// Consume a proved Some carrier and transfer its payload into a slot.
    TakeOptionPayload {
        operand: Place<'g>,
        into: Place<'g>,
    },
    /// Vacate a proved variant carrier and initialise the slot of each
    /// owned member a binder takes; the `release` indices name the variant's
    /// other owned members, which the backend releases in place at their
    /// offsets.
    TakeVariantPayload {
        operand: Place<'g>,
        variant: &'g DeclarationId,
        into: Vec<(usize, Place<'g>)>,
        release: Vec<usize>,
    },
    EndEmptyOption(Place<'g>),
    ConstructVariant {
        variant: &'g DeclarationId,
        payload: Option<Place<'g>>,
        into: Place<'g>,
    },
    /// Consume the payload into a fresh, cause-free `Result.Err` in `into`.
    /// Its origin is this block's source snapshot and `site.span.start()`.
    ConstructResultError {
        constructor: &'g DeclarationId,
        variant: &'g DeclarationId,
        wrapper: &'g DeclarationId,
        payload: Place<'g>,
        into: Place<'g>,
    },
    TakeResultSuccess {
        operand: Place<'g>,
        into: Option<Place<'g>>,
    },
    ForwardResultFailure {
        operand: Place<'g>,
        into: Place<'g>,
        variant: &'g DeclarationId,
        wrapper: &'g DeclarationId,
    },
    /// Retire a proved failed stage on an interrupted wrapping RHS. Consume
    /// its installed `OwnedErr<i32>` or `OwnedErr<string>` (including origin,
    /// owned payload and retained chain) using the pinned storage's drop,
    /// with no wrapper-level dispatch or rendering.
    DropResultFailure {
        operand: Place<'g>,
        variant: &'g DeclarationId,
        wrapper: &'g DeclarationId,
        storage_source: &'g std::path::Path,
    },
    /// Consume the staged failed Result and outer payload into a new
    /// `Result.Err` in `into`. The cause keeps the inner origin and chain;
    /// only the outer wrapper gets `origin`. `cause_display` names the
    /// retained renderer, not a call during wrapping. The inner i32 uses
    /// scalar cleanup.
    WrapResultFailure {
        operand: Place<'g>,
        payload: Place<'g>,
        into: Place<'g>,
        variant: &'g DeclarationId,
        wrapper: &'g DeclarationId,
        origin: &'g Span,
        cause_display: &'g DeclarationId,
    },
    Dispose {
        callee: &'g DeclarationId,
        operand: Place<'g>,
    },
    /// `dispose` of a shared descriptor ends that named value. It releases no
    /// owner, and copies of the descriptor keep their own loans.
    EndDescriptor {
        operand: Place<'g>,
    },
    Install {
        target: Place<'g>,
        incoming: Place<'g>,
    },
    CopyThrough {
        descriptor: Place<'g>,
        into: Option<Place<'g>>,
    },
    /// Replace the contents of an exact local or caller destination through
    /// its initialized exclusive access descriptor.
    InstallThrough {
        descriptor: Place<'g>,
        incoming: Place<'g>,
    },
    /// Install at `**parameter`, leaving the exclusive descriptor at
    /// `*parameter` in place.
    InstallThroughTwoHop {
        parameter: Place<'g>,
        incoming: Place<'g>,
    },
    Export(Place<'g>),
    Drop(Place<'g>),
    DropCapture {
        closure: Site<'g>,
        field: Site<'g>,
    },
    Cleanup(Vec<Cleanup<'g>>),
}

/// Entry and return bindings for one normal arrow frame. The transferred
/// environment supplies `capture`; its `EndStorage` ends that loan. `backing`
/// stays in the caller; `incoming_backing` is its non-owning name in `body`.
#[derive(Debug)]
pub struct ListArrowFrame<'g> {
    pub origin: Site<'g>,
    pub invocation: Site<'g>,
    pub body_site: Site<'g>,
    pub environment: Place<'g>,
    pub capture: Place<'g>,
    pub backing: Place<'g>,
    pub incoming_backing: Place<'g>,
    pub result: Place<'g>,
    pub body: Arc<Mir<'g>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BorrowedMemberBinding {
    CopyScalar,
    /// Copy a stored shared reference with carried dependencies, not the
    /// loan used to access the enclosing aggregate.
    CopyReference,
    SharedSlot,
    SharedView,
    /// Consume the fresh staged descriptor and transfer its original
    /// exclusive restriction to the sole writable member view.
    ExclusiveView,
}

#[derive(Clone, Debug)]
pub enum RetainedPlace<'g> {
    Local(Place<'g>),
    ThroughParameter(Place<'g>),
    /// The final contents at `**parameter`, passed via the staged exclusive
    /// reborrow of `parameter`. The descriptor at `*parameter` stays in place.
    ThroughTwoHopParameter {
        parameter: Place<'g>,
        argument: Place<'g>,
    },
    ThroughAlias {
        descriptor: Place<'g>,
        target: Place<'g>,
    },
    /// A local binding holds the exclusive access moved from this parameter.
    ThroughParameterAlias {
        descriptor: Place<'g>,
        parameter: Place<'g>,
    },
}

/// Capture storage in a checked pair, in formation order. This describes
/// ordinary ownership and cleanup, not a runtime layout or invocation ABI.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct CallableLayout(pub [CallableField; 2]);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CallableField {
    OwnedPrimitive(&'static str),
    SharedPrimitive(&'static str),
    ExclusiveBool,
    OwnedString,
}

/// Effect on one initialized field of the source environment, not a call
/// into the closure body or a bytewise copy of its representation.
#[derive(Clone, Copy, Debug)]
pub enum CaptureCopyEffect<'g> {
    Scalar {
        field: Site<'g>,
        implementation: &'g DeclarationId,
        primitive: super::typed::Primitive,
    },
    Text {
        field: Site<'g>,
        copy: super::typed::PrimitiveOperation,
        dispose: super::typed::PrimitiveOperation,
    },
}

#[derive(Clone, Debug)]
pub enum Cleanup<'g> {
    EndStorage(Place<'g>),
    Drop(Place<'g>),
    DropFreshResultError {
        operand: Place<'g>,
        origin: Site<'g>,
        variant: &'g DeclarationId,
        wrapper: &'g DeclarationId,
        storage_source: &'g std::path::Path,
    },
    /// Consume an owned `Option<string>`, dropping its string only in `some`.
    DropOptionPayload {
        operand: Place<'g>,
        some: &'g DeclarationId,
    },
    DropCapture {
        closure: Site<'g>,
        field: Site<'g>,
    },
    /// Consume the environment in reverse capture order, dropping each
    /// owned string and ending primitive and descriptor storage without access
    /// to the descriptor's referent.
    ConsumeCallableTransfer {
        operand: Place<'g>,
        layout: CallableLayout,
    },
    InvokeDisposer {
        operand: Place<'g>,
        implementation: &'g DeclarationId,
    },
    ReleaseGuard {
        operand: Place<'g>,
        implementation: &'g DeclarationId,
        entry: &'g DeclarationId,
    },
    /// Consume the canonical List<i32> backing. Its scalar elements have no drop action.
    DisposeListI32 {
        operand: Place<'g>,
        implementation: &'g DeclarationId,
        bridge: &'g DeclarationId,
    },
    /// Consume a whole canonical List whose elements each have ownership that can
    /// dispose, releasing the elements in reverse order through `element`.
    DisposeList {
        operand: Place<'g>,
        implementation: &'g DeclarationId,
        bridge: &'g DeclarationId,
        element: ElementDisposal<'g>,
    },
    /// Retire only the remaining backing. The checked i32 element disposer
    /// has no effect, including when `next` has already observed exhaustion.
    DisposeOwnedListIterI32 {
        cursor: Place<'g>,
        implementation: &'g DeclarationId,
        bridge: &'g DeclarationId,
    },
    /// Consume a whole canonical List<string>, releasing elements in reverse order.
    DisposeListText {
        operand: Place<'g>,
        implementation: &'g DeclarationId,
        bridge: &'g DeclarationId,
        element: TextElementDisposal<'g>,
    },
    /// Consume only the unyielded suffix, invoking `element` in reverse position
    /// order. After None the bridge retires the empty backing with no element calls.
    DisposeOwnedListIterText {
        cursor: Place<'g>,
        implementation: &'g DeclarationId,
        bridge: &'g DeclarationId,
        element: TextElementDisposal<'g>,
    },
    /// Retire a still-initialized yielded carrier according to its actual tag.
    DropYieldedOptionText {
        operand: Place<'g>,
        element: OptionTextDisposal<'g>,
    },
    /// Release the unopened List in reverse order, checking each actual tag.
    DisposeListOptionText {
        operand: Place<'g>,
        implementation: &'g DeclarationId,
        bridge: &'g DeclarationId,
        element: OptionTextDisposal<'g>,
    },
    /// Retire the remaining backing in reverse position order. For each
    /// initialized element, inspect its own tag and dispose only a Some payload.
    /// An exhausted cursor has no elements, even if the last yield was None.
    DisposeOwnedListIterOptionText {
        cursor: Place<'g>,
        implementation: &'g DeclarationId,
        bridge: &'g DeclarationId,
        element: OptionTextDisposal<'g>,
    },
    /// Retire the remaining backing in reverse position order. Each
    /// remaining record is a whole element: `element` releases its fields.
    /// Fields of the current item are not here; they are the binder's own.
    DisposeOwnedListIterRecordText {
        cursor: Place<'g>,
        implementation: &'g DeclarationId,
        bridge: &'g DeclarationId,
        element: RecordTextDisposal<'g>,
    },
    DeferDisposerFields {
        from: Place<'g>,
        into: Place<'g>,
    },
}

/// What disposes one element of a `Cleanup::DisposeList`. `Owner` is an opaque
/// runtime-backed owner of the named type, dropped once per element.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ElementDisposal<'g> {
    Owner(&'g DeclarationId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextElementDisposal<'g> {
    pub implementation: &'g DeclarationId,
    pub bridge: &'g DeclarationId,
}

/// Structural disposal after ruling out an outer or variant disposer for
/// this exact carrier. On `none` there is no payload operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OptionTextDisposal<'g> {
    pub some: &'g DeclarationId,
    pub none: &'g DeclarationId,
    pub payload: TextElementDisposal<'g>,
}

/// Default structural disposal of one application record whose fields are
/// all owned strings, after ruling out a custom disposer for the record:
/// each field in reverse declaration order through the protected string
/// winner `field`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RecordTextDisposal<'g> {
    pub record: &'g DeclarationId,
    pub field: TextElementDisposal<'g>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Terminator<'g> {
    Goto(usize),
    Branch {
        yes: usize,
        no: usize,
    },
    /// A branch that names the bool place it tests.
    BranchOn {
        test: Place<'g>,
        yes: usize,
        no: usize,
    },
    Return,
    /// End the module's lexical startup frame; there is no callable result.
    FinishStartup,
    /// Export the staged Bool after expression cleanup, without a callable return.
    FinishExpectation,
}

/// Lower a single root and validate its reached dependencies in this capture.
/// `Checked` certifies only this scoped judgment, not whole-capture ownership
/// or execution. Non-function roots do not carry a cancellation proof.
pub fn lower_root<'g>(
    receipt: &TypedReceipt<'_, 'g>,
    module: &'g Module,
    owner: BodyOwner<'_>,
    limits: AnalysisLimits,
) -> Result<Run<Report<'g>, LimitedBody>, QueryError> {
    let typed = receipt.report;
    validate_request(typed, module, owner)?;
    let mut budget = Budget {
        limits,
        statistics: Statistics::default(),
    };
    let lookup_work = match owner {
        BodyOwner::Startup => 1,
        BodyOwner::Declaration(id) => match id.kind {
            DeclarationKind::Function => 2,
            DeclarationKind::Implementation | DeclarationKind::Expectation => {
                3 + module.declarations.len().max(1).ilog2() as usize
            }
            _ => return Err(QueryError::InvalidRequest),
        },
    };
    if budget.step(lookup_work).is_err() {
        return Ok(report(Err((module, Stop::Limit)), budget.statistics));
    }
    let plan = match owner {
        BodyOwner::Startup => RootPlan::Startup,
        BodyOwner::Declaration(id) if id.kind == DeclarationKind::Function => {
            let header = typed
                .inventory()
                .type_facts()
                .declarations
                .get(id)
                .ok_or(QueryError::InvalidRequest)?;
            RootPlan::Function(header)
        }
        BodyOwner::Declaration(id)
            if matches!(
                id.kind,
                DeclarationKind::Implementation | DeclarationKind::Expectation
            ) =>
        {
            let index = module
                .declarations
                .binary_search_by(|candidate| {
                    (candidate.id.start, candidate.id.kind, candidate.id.ordinal)
                        .cmp(&(id.start, id.kind, id.ordinal))
                })
                .ok()
                .filter(|&index| module.declarations[index].id == *id)
                .ok_or(QueryError::InvalidRequest)?;
            let declaration = &module.declarations[index];
            if id.kind == DeclarationKind::Implementation {
                RootPlan::Implementation(declaration)
            } else {
                RootPlan::Expectation(declaration)
            }
        }
        BodyOwner::Declaration(_) => return Err(QueryError::InvalidRequest),
    };
    Ok(check_root(typed, module, plan, budget))
}

fn validate_request(
    typed: &TypedReport<'_>,
    module: &Module,
    owner: BodyOwner<'_>,
) -> Result<(), QueryError> {
    let graph = typed.inventory().graph();
    if let BodyOwner::Declaration(id) = owner
        && (id.context != graph.id() || id.module != module.key)
    {
        return Err(QueryError::InvalidRequest);
    }
    if !graph.owns_module(module) {
        return Err(QueryError::InvalidRequest);
    }
    Ok(())
}

/// Lower the selected body after validating reached direct calls and disposers.
/// `Checked` certifies ordinary MIR; see `Mir::cancellation` for the separate,
/// bounded intrinsic-exit proof. Neither is a whole-capture receipt or execution.
pub fn lower_body<'g>(
    receipt: &TypedReceipt<'_, 'g>,
    module: &'g Module,
    declaration: &DeclarationId,
    limits: AnalysisLimits,
) -> Result<Run<Report<'g>, LimitedBody>, QueryError> {
    if declaration.kind != DeclarationKind::Function {
        return Err(QueryError::InvalidRequest);
    }
    let typed = receipt.report;
    validate_request(typed, module, BodyOwner::Declaration(declaration))?;
    let header = typed
        .inventory()
        .type_facts()
        .declarations
        .get(declaration)
        .ok_or(QueryError::InvalidRequest)?;
    Ok(check_root(
        typed,
        module,
        RootPlan::Function(header),
        Budget {
            limits,
            statistics: Statistics::default(),
        },
    ))
}

fn check_root<'g>(
    typed: &TypedReport<'g>,
    module: &'g Module,
    plan: RootPlan<'_, 'g>,
    mut budget: Budget,
) -> Run<Report<'g>, LimitedBody> {
    let mut rejected_forwarding_calls = None;
    let mut result = checked_graph(
        typed,
        module,
        plan,
        &mut rejected_forwarding_calls,
        &mut budget,
    );
    if let Err((at, Stop::Rejected { .. })) = result
        && budget.reserve(1).is_err()
    {
        result = Err((at, Stop::Limit));
    }
    match report(result, budget.statistics) {
        Run::Finished(mut report) => {
            report.rejected_forwarding_calls = rejected_forwarding_calls;
            Run::Finished(report)
        }
        limited => limited,
    }
}

fn report<'g>(
    result: Result<Mir<'g>, (&'g Module, Stop)>,
    statistics: Statistics,
) -> Run<Report<'g>, LimitedBody> {
    let (completion, findings, blocked_at, mir) = match result {
        Ok(mir) => (Completion::Checked, Vec::new(), None, Some(mir)),
        Err((
            module,
            Stop::Rejected {
                site,
                related,
                kind,
            },
        )) => (
            Completion::SourceRejected,
            vec![finding(module, site, related, kind)],
            None,
            None,
        ),
        Err((module, Stop::Pending(node))) => (
            Completion::Incomplete,
            Vec::new(),
            Some(site_at(module, node)),
            None,
        ),
        Err((module, Stop::Internal { site, function })) => (
            Completion::SourceRejected,
            vec![finding(
                module,
                site,
                function.unwrap_or(module.syntax.root),
                Conflict::Internal,
            )],
            None,
            None,
        ),
        Err((_, Stop::Limit)) => return Run::ResourceLimit(LimitedBody { statistics }),
    };
    Run::Finished(Report {
        completion,
        findings,
        rejected_forwarding_calls: None,
        blocked_at,
        mir,
        statistics,
    })
}

fn finding<'g>(module: &'g Module, site: NodeId, related: NodeId, kind: Conflict) -> Finding<'g> {
    Finding {
        site: site_at(module, site),
        related: site_at(module, related),
        cancellation_delivery: match kind {
            Conflict::CancellationEscape { delivery } => Some(site_at(module, delivery)),
            _ => None,
        },
        internal_function: match kind {
            Conflict::Internal => declaration_name(module, related),
            _ => None,
        },
        kind,
    }
}

fn declaration_name(module: &Module, node: NodeId) -> Option<&str> {
    let signature = module.syntax.nodes[node].children.first()?;
    let name = module.syntax.nodes[*signature]
        .children
        .iter()
        .map(|&child| &module.syntax.nodes[child])
        .find(|node| {
            matches!(
                node.kind,
                crate::parser::NodeKind::Name | crate::parser::NodeKind::QualifiedName
            )
        })?;
    std::str::from_utf8(name.span.bytes()).ok()
}

enum RootPlan<'a, 'g> {
    Function(&'a DeclarationFacts<'g>),
    Implementation(&'g Declaration),
    Expectation(&'g Declaration),
    Startup,
}

fn checked_graph<'g>(
    typed: &TypedReport<'g>,
    module: &'g Module,
    plan: RootPlan<'_, 'g>,
    rejected_forwarding_calls: &mut Option<[Site<'g>; 2]>,
    budget: &mut Budget,
) -> Result<Mir<'g>, (&'g Module, Stop)> {
    let lookup = typed.list_lookup_bridge().map(|bridge| &bridge.id);
    let mut scalar_module = None;
    let mut reached = |mir: &Mir<'g>,
                       pending: &mut VecDeque<(&'g Module, &'g DeclarationId, bool)>,
                       seen: &mut keyed::PathMap<&'g DeclarationId, Option<Site<'g>>>,
                       budget: &mut Budget|
     -> ResultOf<()> {
        graph::visit_dependencies_with(mir, lookup, budget, |_, edge, budget| {
            let is_disposer = match edge.contract {
                DependencyContract::OrdinaryCall => false,
                DependencyContract::ActiveDisposer => true,
                DependencyContract::CallableTransfer(_)
                | DependencyContract::SynchronousListArrows { .. }
                | DependencyContract::DeclaredOnceInvocation { .. }
                | DependencyContract::DeclaredSharedInvocation { .. }
                | DependencyContract::ScopedJoin { .. }
                | DependencyContract::DeclaredSignature
                | DependencyContract::BuiltinDispose
                | DependencyContract::ProtectedRelease { .. }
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
                | DependencyContract::ResultConstructor
                | DependencyContract::FreshResultConstructor { .. }
                | DependencyContract::FreshResultErrorDisposal { .. }
                | DependencyContract::RetainedErrorDisplay => return Ok(()),
            };
            if graph::closed_bridge(typed, &edge, budget)? {
                return Ok(());
            }
            let callee = edge.declaration;
            if seen.contains_key(callee, budget)? {
                return Ok(());
            }
            let scalar = !is_disposer && callee.kind == DeclarationKind::Implementation;
            let modules = match scalar_module.filter(|_| scalar) {
                Some(module) => std::slice::from_ref(module),
                None => typed.inventory().graph().modules(),
            };
            let mut target = None;
            for candidate in modules {
                budget.step(1)?;
                if candidate.key == callee.module {
                    target = Some(candidate);
                    break;
                }
            }
            let target = target.ok_or(Stop::Pending(edge.site.node))?;
            if scalar {
                scalar_module = Some(target);
            }
            budget.reserve(2)?;
            seen.insert(callee, None, budget)?;
            pending.push_back((target, callee, is_disposer));
            Ok(())
        })
    };

    let mut seen = keyed::PathMap::new();
    let mut pending = VecDeque::new();
    let mut cache = QueryCache::default();
    let lowering = Lowering::new(budget, &mut cache);
    let (root_site, lowered) = match plan {
        RootPlan::Function(header) => {
            lowering
                .budget
                .reserve(1)
                .map_err(|()| (module, Stop::Limit))?;
            seen.insert(&header.declaration.id, None, lowering.budget)
                .map_err(|()| (module, Stop::Limit))?;
            (
                header.declaration.node,
                lower(
                    typed,
                    module,
                    header,
                    Frame::OrdinaryFunction,
                    true,
                    None,
                    lowering,
                ),
            )
        }
        RootPlan::Implementation(declaration) => (
            declaration.node,
            lower_implementation(typed, module, declaration, lowering),
        ),
        RootPlan::Expectation(declaration) => (
            declaration.node,
            lower_expectation(typed, module, declaration, lowering),
        ),
        RootPlan::Startup => (module.syntax.root, lower_startup(typed, module, lowering)),
    };
    let Lowered {
        mir: mut root,
        trace,
        replacement,
        ..
    } = lowered.map_err(|stop| (module, stop))?;
    reached(&root, &mut pending, &mut seen, budget).map_err(|stop| (module, stop))?;
    let mut retaining = match &trace {
        Some(trace) => trace
            .prepare_retaining_call(&root, budget)
            .map_err(|stop| (module, stop))?,
        None => None,
    };
    let forwarding = trace
        .as_ref()
        .and_then(|trace| trace.forwarding_call(&root));
    let mut middle: Option<flow::forwarding::ForwardingCallee<'_, 'g>> = None;
    let mut direct = pending.len();
    let mut scalar_targets = None;
    let mut replacement_entry = None;
    let mut matching_active = false;
    let mut known_entry = false;
    let mut unknown_entry = false;
    while let Some((target, id, is_disposer)) = pending.pop_front() {
        budget.step(1).map_err(|()| (target, Stop::Limit))?;
        let missing = (module, Stop::Pending(root_site));
        let retaining_target =
            !is_disposer && retaining.as_ref().is_some_and(|call| call.callee == id);
        let forwarding_target =
            !is_disposer && forwarding.is_some_and(|(_, callee)| std::ptr::eq(callee, id));
        let retaining_leaf = !is_disposer
            && middle
                .as_ref()
                .is_some_and(|middle| std::ptr::eq(middle.leaf, id));
        let enabled = retaining_target || forwarding_target || retaining_leaf;
        let lowered = if !is_disposer && id.kind == DeclarationKind::Implementation {
            let index = match &mut scalar_targets {
                Some(index) => index,
                None => scalar_targets.insert(
                    scalar::TargetIndex::new(typed, target, target.syntax.root, budget)
                        .map_err(|stop| (target, stop))?,
                ),
            };
            index
                .lower_selected(typed, target, id, target.syntax.root, budget)
                .map(|mir| Lowered {
                    mir,
                    trace: None,
                    replacement: None,
                    empty_entry: None,
                    retains: false,
                    dead_arms: Vec::new(),
                })
        } else {
            let (selected, frame) = if is_disposer {
                let role = typed
                    .dispose_role()
                    .ok_or((module, Stop::Pending(root_site)))?;
                let families = typed.inventory();
                let family = families
                    .captured_family(&role.id)
                    .ok_or((module, Stop::Pending(root_site)))?;
                budget
                    .step(family.implementations.len())
                    .map_err(|()| (target, Stop::Limit))?;
                let selected = family
                    .implementations
                    .iter()
                    .find(|body| body.source.declaration == *id)
                    .map(|body| &body.header);
                (selected, Frame::ActiveDisposer)
            } else {
                let declarations = &typed.inventory().type_facts().declarations;
                (declarations.get(id), Frame::OrdinaryFunction)
            };
            let selected = selected.ok_or(missing)?;
            if !graph::admits_generic_body(typed, selected) {
                return Err((target, Stop::Pending(selected.declaration.node)));
            }
            lower(
                typed,
                target,
                selected,
                frame,
                enabled,
                None,
                Lowering::new(budget, &mut cache),
            )
        };
        let Lowered {
            mir,
            empty_entry,
            trace: callee_trace,
            ..
        } = lowered.map_err(|stop| (target, stop))?;
        if let Some(candidate) = &replacement {
            if std::ptr::eq(id, candidate.site.callee) {
                replacement_entry = empty_entry;
            }
            if is_disposer && std::ptr::eq(id, candidate.site.implementation) {
                matching_active = mir
                    .active_leaf
                    .is_some_and(|leaf| std::ptr::eq(leaf, candidate.site.callee));
            }
        }
        if direct != 0 {
            direct -= 1;
            known_entry |= empty_entry.is_some();
            unknown_entry |= empty_entry.is_none();
            if let Some(entry) = empty_entry {
                *seen
                    .get_mut(id, budget)
                    .map_err(|()| (target, Stop::Limit))?
                    .unwrap() = Some(entry);
            }
        }
        reached(&mir, &mut pending, &mut seen, budget).map_err(|stop| (target, stop))?;
        if let Some(call) = retaining.take_if(|_| retaining_target) {
            if let Some(callee_trace) = callee_trace {
                root.cancellation = call.finish(callee_trace, mir, budget)?;
            }
        } else if forwarding_target {
            middle = callee_trace
                .and_then(|trace| flow::forwarding::ForwardingCallee::new(id, mir, trace));
        } else if let Some(middle) = middle.take_if(|_| retaining_leaf) {
            if let Some(leaf) = callee_trace {
                root.cancellation = middle.finish(
                    (trace.as_ref().unwrap(), &root, forwarding.unwrap().0),
                    (leaf, mir),
                    rejected_forwarding_calls,
                    budget,
                )?;
            }
        } else if is_disposer {
            budget.reserve(1).map_err(|()| (target, Stop::Limit))?;
            root.disposer_bodies
                .insert(id, mir, budget)
                .map_err(|()| (target, Stop::Limit))?;
        }
    }
    if let Some(trace) = trace.filter(|_| root.cancellation.is_none()) {
        root.cancellation = trace
            .finish(
                &root,
                |_, callee, budget| Ok(seen.get(callee, budget)?.copied().flatten()),
                known_entry,
                unknown_entry,
                budget,
            )
            .map_err(|stop| (module, stop))?;
    }
    if matching_active
        && let (Some(candidate), Some(entry)) = (replacement, replacement_entry)
        && let Some(body) = root
            .disposer_bodies
            .get(candidate.site.implementation, budget)
            .map_err(|()| (module, Stop::Limit))?
    {
        root.replacement = candidate
            .finish(&root, body, entry, budget)
            .map_err(|stop| (module, stop))?;
    }
    Ok(root)
}

struct Lowered<'a, 'g> {
    mir: Mir<'g>,
    trace: Option<flow::CancellationTrace<'a, 'g>>,
    replacement: Option<flow::ReplacementCandidate<'g>>,
    empty_entry: Option<Site<'g>>,
    retains: bool,
    dead_arms: Vec<Site<'g>>,
}

#[derive(Default)]
struct QueryCache<'a, 'g> {
    target_nodes: BTreeMap<*const Module, Arc<NodeIndex<'a, 'g>>>,
    callable_proofs: BTreeMap<(*const DeclarationId, CallableLayout), ResultOf<Arc<Mir<'g>>>>,
    #[cfg(test)]
    join_probe: Option<flow::scoped_join::tests::Probe<'g>>,
}

struct Lowering<'q, 'a, 'g> {
    budget: &'q mut Budget,
    cache: Option<&'q mut QueryCache<'a, 'g>>,
}

impl<'q, 'a, 'g> Lowering<'q, 'a, 'g> {
    fn new(budget: &'q mut Budget, cache: &'q mut QueryCache<'a, 'g>) -> Self {
        Self {
            budget,
            cache: Some(cache),
        }
    }
}

impl<'a, 'g> QueryCache<'a, 'g> {
    fn target_nodes(
        &self,
        module: &Module,
        budget: &mut Budget,
    ) -> ResultOf<Option<Arc<NodeIndex<'a, 'g>>>> {
        if self.target_nodes.is_empty() {
            return Ok(None);
        }
        budget.step(1)?;
        Ok(self.target_nodes.get(&std::ptr::from_ref(module)).cloned())
    }

    fn share_target_nodes(
        &mut self,
        module: &Module,
        facts: &mut BuildFacts<'a, 'g>,
        budget: &mut Budget,
    ) -> ResultOf<()> {
        if let BuildFacts::Local(nodes) = facts {
            budget.step(1)?;
            budget.reserve(2)?;
            let nodes = Arc::new(std::mem::take(nodes));
            self.target_nodes
                .insert(std::ptr::from_ref(module), Arc::clone(&nodes));
            *facts = BuildFacts::Shared(nodes);
        }
        Ok(())
    }

    fn callable_transfer(
        &mut self,
        typed: &TypedReport<'g>,
        module: &'g Module,
        header: &DeclarationFacts<'g>,
        layout: CallableLayout,
        nodes: &NodeIndex<'_, 'g>,
        budget: &mut Budget,
    ) -> ResultOf<Arc<Mir<'g>>> {
        let key = (std::ptr::from_ref(&header.declaration.id), layout);
        budget.step(1)?;
        if let Some(proof) = self.callable_proofs.get(&key) {
            return proof.clone();
        }
        let proof = lower(
            typed,
            module,
            header,
            Frame::CallableTransfer(layout),
            false,
            Some(nodes),
            Lowering {
                budget,
                cache: None,
            },
        )
        .and_then(|lowered| {
            graph::visit_dependencies(&lowered.mir, budget, |_, edge, _| {
                Err(Stop::Pending(edge.site.node))
            })?;
            Ok(lowered.mir)
        });
        if matches!(proof, Err(Stop::Limit)) {
            return Err(Stop::Limit);
        }
        budget.step(1)?;
        budget.reserve(1 + usize::from(proof.is_ok()))?;
        let proof = proof.map(Arc::new);
        self.callable_proofs.insert(key, proof.clone());
        proof
    }
}

enum Frame {
    OrdinaryFunction,
    CallableTransfer(CallableLayout),
    PlainImplementation { body: NodeId },
    ScalarCopy { body: NodeId },
    ScalarI32Equality { body: NodeId },
    ActiveDisposer,
}

fn lower<'a, 'g>(
    typed: &'a TypedReport<'g>,
    module: &'g Module,
    header: &'a DeclarationFacts<'g>,
    frame: Frame,
    collect_trace: bool,
    facts: Option<&'a NodeIndex<'a, 'g>>,
    Lowering { budget, cache }: Lowering<'_, 'a, 'g>,
) -> ResultOf<Lowered<'a, 'g>> {
    let entry_site = header.declaration.node;
    let DeclarationShape::Function { parameters, result } = &header.shape else {
        return Err(Stop::Pending(entry_site));
    };
    let body = match frame {
        Frame::PlainImplementation { body }
        | Frame::ScalarCopy { body }
        | Frame::ScalarI32Equality { body } => body,
        _ => *module.syntax.nodes[entry_site]
            .children
            .get(1)
            .ok_or(Stop::Pending(entry_site))?,
    };
    let mut retains_exclusive_bool = false;
    if matches!(parameters.len(), 2..=4) {
        budget.step(parameters.len())?;
        let mut destination = None;
        for (position, parameter) in parameters.iter().enumerate() {
            if retained_contents_of(typed, &parameter.ty, budget)?.is_some() {
                destination = Some(position);
                break;
            }
        }
        if let Some(destination) = destination {
            retains_exclusive_bool =
                retained_contract(typed, parameters, result, destination, budget)?
                    .is_some_and(|contract| contract.exclusive_source);
        }
    }
    let two_hop = retained_two_hop_bool_contract(header);
    let mut build = Build::new(
        typed,
        module,
        body,
        Some((&header.declaration.id, result)),
        facts,
        cache.as_deref(),
        budget,
    )?;
    if matches!(frame, Frame::ScalarCopy { .. }) {
        let [formal] = parameters.as_slice() else {
            return Err(Stop::Pending(entry_site));
        };
        build.check_scalar_copy_body(formal, result)?;
    }
    build.contract.retains_exclusive_bool = retains_exclusive_bool;
    build.contract.symbolic_parameters = graph::admits_generic_body(typed, header);
    build.budget.reserve(parameters.len())?;
    let mut params = Vec::with_capacity(parameters.len());
    let mut owns_guard = false;
    for parameter in parameters {
        if matches!(parameter.ty.as_ref(), TypeTerm::Callable { .. })
            && !matches!(frame, Frame::CallableTransfer(_))
        {
            return Err(Stop::Pending(parameter.declaration.node));
        }
        let slot = build.parameter(parameter)?;
        params.push(slot);
        owns_guard |= build.program.slots[slot].contains_guard();
        if let Some(ty) = retained_destination_contents(typed, &parameter.ty, build.budget)? {
            let contents = build.slot(parameter.declaration.node, ty)?;
            build.budget.reserve(1)?;
            build
                .contract
                .retained
                .insert(slot, RetainedContents::OneHop(contents));
        } else if let Some((destination, ty)) = two_hop
            && destination.declaration.id == parameter.declaration.id
        {
            let contents = build.slot(parameter.declaration.node, ty)?;
            build.budget.reserve(1)?;
            build
                .contract
                .retained
                .insert(slot, RetainedContents::TwoHop(contents));
        } else if matches!(parameter.ty.as_ref(),
            TypeTerm::Reference { mutable: true, referent }
                if matches!(referent.as_ref(), TypeTerm::Primitive(p) if p.name() == "bool"))
        {
            build.budget.reserve(1)?;
            build.contract.incoming_exclusive_bools.push(slot);
        }
    }
    if owns_guard {
        build.budget.step(parameters.len())?;
        for parameter in parameters {
            if let TypeTerm::Reference { mutable, referent } = parameter.ty.as_ref()
                && (build
                    .types
                    .guard_provider(referent, build.budget)?
                    .is_some()
                    || (build.types.guard_wrapper(referent, build.budget)? && *mutable))
            {
                return Err(Stop::Pending(parameter.declaration.node));
            }
        }
    }
    let active = if matches!(frame, Frame::ActiveDisposer) {
        let ([slot], [parameter]) = (params.as_slice(), parameters.as_slice()) else {
            return Err(Stop::Pending(entry_site));
        };
        if build.program.slots[*slot].custom_disposer != Some(&header.declaration.id) {
            return Err(Stop::Pending(entry_site));
        }
        let remainder = if build.bindings.nested_record_values.is_empty() {
            build.slot(body, &parameter.ty)?
        } else {
            build.clone_region(*slot, body)?
        };
        Some(DisposerFrame {
            operand: *slot,
            remainder,
        })
    } else {
        None
    };
    let end = build.emit(body, Action::None, Edges::End)?;
    let end = if let Frame::CallableTransfer(layout) = frame {
        let output = build.slot(body, result)?;
        build.contract.callable_frame = Some(CallableFrame { layout, output });
        build.emit(body, Action::Export(output), Edges::Next(end))?
    } else {
        end
    };
    let end = match active {
        Some(frame) => build.cleanup(body, &[frame.remainder], end)?,
        None => end,
    };
    if collect_trace
        && matches!(frame, Frame::OrdinaryFunction)
        && let ([destination, _, _], [bool_destination, _, gate]) =
            (params.as_slice(), parameters.as_slice())
        && retained_bool_contents_type(&bool_destination.ty).is_some()
        && matches!(
            build.contract.retained.get(destination),
            Some(RetainedContents::OneHop(_))
        )
        && matches!(gate.ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "bool")
    {
        build.delivery.retaining_gate = Some(&gate.declaration.id);
    }
    let finish = build.cleanup_scope(body, &params, end)?;
    let entry = if matches!(frame, Frame::ScalarI32Equality { .. }) {
        scalar::lower_i32_equality(&mut build, parameters, &params, finish)?
    } else {
        build.statement(
            body,
            finish,
            Exits {
                returning: Some(finish),
                looping: None,
            },
            1,
        )?
    };
    let empty_entry = (matches!(frame, Frame::OrdinaryFunction)
        && module.key.origin == crate::loader::Origin::Application
        && parameters.is_empty()
        && matches!(result.as_ref(), TypeTerm::Primitive(p) if p.name() == "void")
        && module.syntax.nodes[body].kind == crate::parser::NodeKind::Block
        && module.syntax.nodes[body].children.is_empty())
    .then(|| site_at(module, body));
    let mut lowered = flow::run(build, entry, params, active, collect_trace, cache).map_err(
        |stop| match stop {
            Stop::Internal {
                site,
                function: None,
            } => Stop::Internal {
                site,
                function: Some(header.declaration.node),
            },
            other => other,
        },
    )?;
    lowered.empty_entry = empty_entry;
    Ok(lowered)
}

fn lower_implementation<'a, 'g>(
    typed: &'a TypedReport<'g>,
    module: &'g Module,
    declaration: &'g Declaration,
    Lowering { budget, cache }: Lowering<'_, 'a, 'g>,
) -> ResultOf<Lowered<'a, 'g>> {
    use crate::loader::Origin;

    let site = declaration.node;
    budget.step(1)?;
    let standard = module.key.origin == Origin::Standard;
    let inventory = typed.inventory();
    let route = if standard {
        Some(
            typed
                .implementation_route(&declaration.id)
                .ok_or(Stop::Pending(site))?,
        )
    } else {
        None
    };
    let mut attachment = None;
    for candidate in inventory.graph().implementations() {
        budget.step(1)?;
        if candidate.declaration == declaration.id {
            attachment = Some(candidate);
            break;
        }
    }
    let source = attachment.ok_or(Stop::Pending(site))?;
    if (!standard && source.family.module.origin != Origin::Application)
        || source.family.kind != DeclarationKind::Family
    {
        return Err(Stop::Pending(site));
    }
    let family = inventory
        .captured_family(&source.family)
        .ok_or(Stop::Pending(site))?;
    if !standard && !family.header.binders.is_empty() {
        return Err(Stop::Pending(site));
    }
    budget.step(family.implementations.len())?;
    let implementation = family
        .implementations
        .iter()
        .find(|body| std::ptr::eq(body.source, source))
        .ok_or(Stop::Pending(site))?;
    let body = if route == Some(scalar::Route::Collection) {
        implementation.source.body_node
    } else {
        concrete_implementation_body(implementation)?
    };
    let facts = typed
        .bodies()
        .checked_body(module, BodyOwner::Declaration(&declaration.id), budget)?
        .ok_or(Stop::Pending(site))?;
    let frame = if standard {
        scalar::implementation_frame(typed, module, declaration, implementation, facts, budget)?
    } else {
        Frame::PlainImplementation { body }
    };
    lower(
        typed,
        module,
        &implementation.header,
        frame,
        false,
        None,
        Lowering { budget, cache },
    )
}

fn concrete_implementation_body(
    implementation: &super::ordinary::ImplementationFacts<'_>,
) -> ResultOf<NodeId> {
    if implementation.compatibility != super::ordinary::Compatibility::Compatible
        || !implementation.header.binders.is_empty()
    {
        return Err(Stop::Pending(implementation.header.declaration.node));
    }
    Ok(implementation.source.body_node)
}

fn lower_expectation<'a, 'g>(
    typed: &'a TypedReport<'g>,
    module: &'g Module,
    declaration: &'g Declaration,
    lowering: Lowering<'_, 'a, 'g>,
) -> ResultOf<Lowered<'a, 'g>> {
    let root = declaration.node;
    let result = typed
        .bodies()
        .checked_body(
            module,
            BodyOwner::Declaration(&declaration.id),
            lowering.budget,
        )?
        .and_then(|body| body.result.as_ref())
        .ok_or(Stop::Pending(root))?;
    lower_expectation_body(typed, module, root, result, None, lowering)
}

fn lower_expectation_body<'a, 'g>(
    typed: &'a TypedReport<'g>,
    module: &'g Module,
    root: NodeId,
    result: &'a Type<'g>,
    facts: Option<&'a NodeIndex<'a, 'g>>,
    Lowering { budget, cache }: Lowering<'_, 'a, 'g>,
) -> ResultOf<Lowered<'a, 'g>> {
    let mut build = Build::new(typed, module, root, None, facts, cache.as_deref(), budget)?;
    let entry = build.expectation(result)?;
    flow::run(build, entry, Vec::new(), None, false, cache).map_err(|stop| match stop {
        Stop::Internal {
            site,
            function: None,
        } => Stop::Internal {
            site,
            function: Some(root),
        },
        other => other,
    })
}

fn lower_startup<'a, 'g>(
    typed: &'a TypedReport<'g>,
    module: &'g Module,
    lowering: Lowering<'_, 'a, 'g>,
) -> ResultOf<Lowered<'a, 'g>> {
    let root = module.syntax.root;
    typed
        .bodies()
        .checked_body(module, BodyOwner::Startup, lowering.budget)?
        .ok_or(Stop::Pending(root))?;
    lower_startup_body(typed, module, None, lowering)
}

fn lower_startup_body<'a, 'g>(
    typed: &'a TypedReport<'g>,
    module: &'g Module,
    facts: Option<&'a NodeIndex<'a, 'g>>,
    Lowering { budget, cache }: Lowering<'_, 'a, 'g>,
) -> ResultOf<Lowered<'a, 'g>> {
    let mut build = Build::new(
        typed,
        module,
        module.syntax.root,
        None,
        facts,
        cache.as_deref(),
        budget,
    )?;
    let entry = build.startup()?;
    flow::run(build, entry, Vec::new(), None, false, cache)
}

fn retained_two_hop_bool_type<'a, 'g>(ty: &'a TypeTerm<'g>) -> Option<&'a Type<'g>> {
    let TypeTerm::Reference {
        mutable: true,
        referent,
    } = ty
    else {
        return None;
    };
    retained_bool_contents_type(referent)
}

fn retained_two_hop_bool_contract<'a, 'g>(
    header: &'a DeclarationFacts<'g>,
) -> Option<(&'a super::MemberType<'g>, &'a Type<'g>)> {
    if header.declaration.id.kind != DeclarationKind::Function || !header.binders.is_empty() {
        return None;
    }
    let DeclarationShape::Function { parameters, result } = &header.shape else {
        return None;
    };
    let [destination, source] = parameters.as_slice() else {
        return None;
    };
    let contents = retained_two_hop_bool_type(&destination.ty)?;
    (source.ty == *contents
        && matches!(result.as_ref(), TypeTerm::Primitive(p) if p.name() == "void"))
    .then_some((destination, contents))
}

struct RetainedContract<'a, 'g> {
    contents: &'a Type<'g>,
    extra: Option<RetainedCallExtra>,
    exclusive_source: bool,
}

#[derive(Clone, Copy)]
enum RetainedCallExtra {
    Bool { position: usize },
    OptionBool,
}

fn retained_contract<'a, 'g>(
    typed: &TypedReport<'g>,
    parameters: &'a [super::MemberType<'g>],
    result: &Type<'g>,
    destination: usize,
    budget: &mut Budget,
) -> ResultOf<Option<RetainedContract<'a, 'g>>> {
    let Some(destination_ty) = parameters.get(destination).map(|formal| &formal.ty) else {
        return Ok(None);
    };
    let contents = retained_destination_contents(typed, destination_ty, budget)?;
    retained_contract_of(
        parameters.iter().map(|formal| &formal.ty),
        result,
        destination,
        contents,
        &mut |count| Ok(budget.step(count)?),
    )
}

fn retained_contents_of<'a, 'g>(
    typed: &TypedReport<'g>,
    ty: &'a TypeTerm<'g>,
    budget: &mut Budget,
) -> ResultOf<Option<&'a Type<'g>>> {
    if let Some(contents) = retained_contents_type(ty) {
        return Ok(Some(contents));
    }
    Ok(retained_record_contents(typed.inventory(), ty, budget)?)
}

fn retained_destination_contents<'a, 'g>(
    typed: &TypedReport<'g>,
    ty: &'a TypeTerm<'g>,
    budget: &mut Budget,
) -> ResultOf<Option<&'a Type<'g>>> {
    if let Some(contents) = retained_contents_of(typed, ty, budget)? {
        return Ok(Some(contents));
    }
    match retained_list_candidate(typed, ty) {
        Some(contents) => Ok(retained_i32_record(typed.inventory(), contents, budget)?),
        None => Ok(None),
    }
}

fn retained_list_candidate<'a, 'g>(
    typed: &TypedReport<'g>,
    ty: &'a TypeTerm<'g>,
) -> Option<&'a Type<'g>> {
    let TypeTerm::Reference {
        mutable: true,
        referent,
    } = ty
    else {
        return None;
    };
    let TypeTerm::Nominal {
        declaration,
        arguments,
    } = referent.as_ref()
    else {
        return None;
    };
    if !typed
        .list_role()
        .is_some_and(|list| std::ptr::eq(*declaration, &list.declaration.id))
    {
        return None;
    }
    let [element] = arguments.as_slice() else {
        return None;
    };
    matches!(element.as_ref(), TypeTerm::Reference { mutable: false, referent: record }
    if matches!(record.as_ref(), TypeTerm::Nominal { declaration, arguments }
        if declaration.kind == DeclarationKind::Record
            && declaration.module.origin == crate::loader::Origin::Application
            && arguments.is_empty()
            && !matches!(
                typed.inventory().field_class(declaration),
                FieldClass::Text | FieldClass::Other
            )))
    .then_some(element)
}

fn retained_contract_of<'a, 'g, I>(
    types: I,
    result: &Type<'g>,
    destination: usize,
    contents: Option<&'a Type<'g>>,
    step: &mut dyn FnMut(usize) -> ResultOf<()>,
) -> ResultOf<Option<RetainedContract<'a, 'g>>>
where
    I: ExactSizeIterator<Item = &'a Type<'g>> + Clone,
{
    let count = types.len();
    if !matches!(count, 1..=4)
        || !matches!(result.as_ref(), TypeTerm::Primitive(p) if p.name() == "void")
    {
        return Ok(None);
    }
    step(1)?;
    let Some(destination_ty) = types.clone().nth(destination) else {
        return Ok(None);
    };
    let Some(contents) = contents else {
        return Ok(None);
    };
    let bool_contents = retained_bool_contents_type(destination_ty).is_some();
    let scalar_contents = retained_contents_type(destination_ty).is_some();
    let mut scalar = None;
    let mut sources = 0;
    let mut exclusive_source = false;
    for (index, ty) in types.enumerate() {
        step(1)?;
        if index == destination {
            continue;
        }
        if *ty == *contents {
            sources += 1;
        } else if scalar_contents
            && matches!((contents.as_ref(), ty.as_ref()), (
            TypeTerm::Reference { referent: stored, .. },
            TypeTerm::Reference { mutable: true, referent: source },
        ) if stored == source)
        {
            sources += 1;
            exclusive_source = true;
        } else if bool_contents
            && matches!(ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "bool")
            && scalar.is_none()
        {
            scalar = Some(index);
        } else {
            return Ok(None);
        }
    }
    Ok(matches!(sources, 0..=2)
        .then_some(RetainedContract {
            contents,
            extra: scalar.map(|position| RetainedCallExtra::Bool { position }),
            exclusive_source,
        })
        .filter(|_| sources > 0 || count == 1))
}

fn site_at(module: &Module, node: NodeId) -> Site<'_> {
    Site {
        module: &module.key,
        node,
        span: &module.syntax.nodes[node].span,
    }
}

pub(in crate::analysis::ownership) fn place_of<'g>(
    locals: &[Local<'g>],
    module: &'g Module,
    slot: Slot,
    budget: &mut Budget,
) -> ResultOf<Place<'g>> {
    let root_local = locals[slot];
    debug_assert!(root_local.projection.is_none() || root_local.parent.is_some());
    let mut hops = 0;
    let mut parent = root_local.parent;
    while let Some(at) = parent {
        budget.step(1)?;
        hops += 1;
        parent = locals[at].parent;
    }
    if hops == 0 {
        return Ok(Place {
            root: site_at(module, root_local.node),
            path: PlaceSteps::root(),
        });
    }
    budget.reserve(hops)?;
    let mut steps: Vec<Projection<'g>> = Vec::with_capacity(hops);
    let mut cur = slot;
    while let Some(at) = locals[cur].parent {
        if let Some(projection) = locals[cur].projection {
            steps.push(projection);
        }
        cur = at;
    }
    steps.reverse();
    Ok(Place {
        root: site_at(module, root_local.node),
        path: PlaceSteps::of(steps),
    })
}

#[derive(Clone)]
enum Stop {
    Rejected {
        site: NodeId,
        related: NodeId,
        kind: Conflict,
    },
    Pending(NodeId),
    Limit,
    Internal {
        site: NodeId,
        function: Option<NodeId>,
    },
}
impl From<()> for Stop {
    fn from((): ()) -> Self {
        Self::Limit
    }
}
type ResultOf<T> = Result<T, Stop>;
type Slot = usize;
type Pc = usize;

#[derive(Clone, Copy)]
struct DisposerFrame {
    operand: Slot,
    remainder: Slot,
}

#[derive(Clone, Copy)]
struct Local<'g> {
    node: NodeId,
    owner: Slot,
    parent: Option<Slot>,
    projection: Option<Projection<'g>>,
    members: usize,
    reference_member: bool,
    has_guard_field: bool,
    custom_disposer: Option<&'g DeclarationId>,
    scalar_borrow_temporary: bool,
    exclusive_field_reborrow: bool,
    // docs/rfcs/0007-ownership-borrowing-mutation-and-cleanup.md
    exclusive_member: bool,
    reference_option: Option<ReferenceOption>,
    moves: bool,
    cleanup: StorageCleanup<'g>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReferenceOption {
    Shared,
    Exclusive,
    Empty,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct GuardRelease<'g> {
    implementation: &'g DeclarationId,
    entry: &'g DeclarationId,
}

impl<'g> GuardRelease<'g> {
    fn cleanup(self, operand: Place<'g>) -> Cleanup<'g> {
        Cleanup::ReleaseGuard {
            operand,
            implementation: self.implementation,
            entry: self.entry,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StorageCleanup<'g> {
    End,
    Drop,
    DropOptionPayload(&'g DeclarationId),
    Unlowered,
    FreshBoolResult(FreshResultStorage<'g>),
    ReleaseGuard(GuardRelease<'g>),
    DisposeListI32(ListDisposal<'g>),
    DisposeList(ElementListDisposal<'g>),
    DisposeOwnedListIterI32(ListDisposal<'g>),
    DisposeListText(TextListDisposal<'g>),
    DisposeOwnedListIterText(TextListDisposal<'g>),
    DisposeListOptionText {
        disposal: OptionTextListDisposal<'g>,
        iteration: NodeId,
    },
    DisposeOwnedListIterOptionText(OptionTextListDisposal<'g>),
    DropYieldedOptionText(OptionTextDisposal<'g>),
    DisposeOwnedListIterRecordText(RecordTextListDisposal<'g>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FreshResultStorage<'g> {
    err: &'g DeclarationId,
    wrapper: &'g DeclarationId,
    payload: &'g crate::loader::Intrinsic,
    storage_source: &'g std::path::Path,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ElementListDisposal<'g> {
    list: ListDisposal<'g>,
    element: ElementDisposal<'g>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct TextListDisposal<'g> {
    list: ListDisposal<'g>,
    element: TextElementDisposal<'g>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct OptionTextListDisposal<'g> {
    list: ListDisposal<'g>,
    element: OptionTextDisposal<'g>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RecordTextListDisposal<'g> {
    list: ListDisposal<'g>,
    element: RecordTextDisposal<'g>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ListDisposal<'g> {
    implementation: &'g DeclarationId,
    bridge: &'g DeclarationId,
}

impl<'g> ListDisposal<'g> {
    fn cleanup(self, operand: Place<'g>) -> Cleanup<'g> {
        Cleanup::DisposeListI32 {
            operand,
            implementation: self.implementation,
            bridge: self.bridge,
        }
    }
}

impl<'g> Local<'g> {
    fn storage(self, slot: Slot) -> Range<Slot> {
        slot..slot + 1 + self.members
    }

    fn needs_boundary_cleanup(self) -> bool {
        self.members > 0
            || self.custom_disposer.is_some()
            || matches!(
                self.cleanup,
                StorageCleanup::ReleaseGuard(_)
                    | StorageCleanup::DisposeListI32(_)
                    | StorageCleanup::DisposeList(_)
                    | StorageCleanup::DisposeOwnedListIterI32(_)
                    | StorageCleanup::DisposeListText(_)
                    | StorageCleanup::DisposeOwnedListIterText(_)
                    | StorageCleanup::DisposeListOptionText { .. }
                    | StorageCleanup::DisposeOwnedListIterOptionText(_)
                    | StorageCleanup::DisposeOwnedListIterRecordText(_)
            )
    }

    fn guard_release(self) -> Option<GuardRelease<'g>> {
        match self.cleanup {
            StorageCleanup::ReleaseGuard(release) => Some(release),
            _ => None,
        }
    }

    fn contains_guard(self) -> bool {
        self.has_guard_field || self.guard_release().is_some()
    }

    fn carried_loan_root(self, slot: Slot) -> Slot {
        if self.reference_member {
            self.owner
        } else {
            slot
        }
    }
}

#[derive(Clone, Copy)]
enum PairCall<'g> {
    Once,
    ReadOnly {
        typed_origin: Option<NodeId>,
    },
    DeclaredOnce {
        callee: &'g DeclarationId,
        formal: NodeId,
        invocation: NodeId,
    },
}

#[derive(Clone, Copy)]
enum ScopedFrames {
    Prepared(usize),
    FreshResult {
        tuple_depth: usize,
    },
    DisjointExclusive {
        sources: [Slot; 2],
        tuple_depth: usize,
    },
}

#[derive(Clone, Copy)]
enum WrittenDisposal<'g> {
    Ordinary,
    Scalar(&'g DeclarationId),
    Text(TextElementDisposal<'g>),
    // docs/rfcs/0007-ownership-borrowing-mutation-and-cleanup.md
    Descriptor,
}

#[derive(Clone)]
enum Action<'g> {
    None,
    BudgetBackedge {
        forwarding_possible: bool,
    },
    Init(Slot),
    BorrowStatic {
        into: Slot,
        literal: NodeId,
    },
    CommitList {
        first: Slot,
        count: usize,
        into: Slot,
        backing: CollectionRepresentation<'g>,
        provider: CollectionArtifact<'g>,
    },
    OpenOwnedList {
        source: Slot,
        cursor: Slot,
        backing: CollectionRepresentation<'g>,
        source_backing: Option<CollectionRepresentation<'g>>,
        provider: CollectionProvider<'g>,
    },
    AdvanceOwnedList {
        cursor: Slot,
        into: Option<Slot>,
        some: &'g DeclarationId,
        none: &'g DeclarationId,
        provider: CollectionProvider<'g>,
    },
    Read {
        from: Slot,
        into: Option<Slot>,
    },
    Move {
        from: Slot,
        into: Option<Slot>,
    },
    CheckRebuild {
        base: Slot,
        staged: Option<(Slot, usize)>,
    },
    CheckNestedFieldBase(Slot),
    UnloweredRebuildRead(Slot),
    ForbiddenBorrowedMove(Slot),
    Borrow {
        from: Slot,
        into: Slot,
        exclusive: bool,
        retained_target: bool,
    },
    Reborrow {
        parent: Slot,
        into: Slot,
        exclusive: bool,
        suspends: bool,
    },
    Dereference {
        from: Slot,
        path: PlaceSteps<'g>,
        into: Option<Slot>,
        explicit_copy: bool,
    },
    BindBorrowedMember {
        descriptor: Slot,
        projection: PlaceSteps<'g>,
        into: Slot,
        binding: BorrowedMemberBinding,
    },
    ReadListI32 {
        view: Slot,
        index: u64,
        into: Option<Slot>,
        owner: &'g DeclarationId,
        representation: CollectionArtifact<'g>,
        provider: CollectionArtifact<'g>,
    },
    LookupListElement {
        list: Slot,
        index: ElementIndex<Slot>,
        into: Slot,
        lookup: &'g DeclarationId,
    },
    EqualI32Literal {
        from: Slot,
        literal: i32,
        into: Slot,
    },
    CheckedI32Multiply {
        left: Slot,
        literal: i32,
        into: Slot,
    },
    CheckedI32Mul {
        left: Slot,
        right: Slot,
        into: Slot,
    },
    CheckedI32Add {
        left: Slot,
        right: Slot,
        into: Slot,
    },
    CheckedI32Sub {
        left: Slot,
        right: Slot,
        into: Slot,
    },
    CheckedI32Div {
        left: Slot,
        right: Slot,
        into: Slot,
    },
    CheckedI32Rem {
        left: Slot,
        right: Slot,
        into: Slot,
    },
    NegateI32 {
        operand: Slot,
        into: Slot,
    },
    NotBool {
        operand: Slot,
        into: Slot,
    },
    EqualI32 {
        left: Slot,
        right: Slot,
        into: Slot,
    },
    NotEqualI32 {
        left: Slot,
        right: Slot,
        into: Slot,
    },
    LessI32 {
        left: Slot,
        right: Slot,
        into: Slot,
    },
    LessEqI32 {
        left: Slot,
        right: Slot,
        into: Slot,
    },
    GreaterI32 {
        left: Slot,
        right: Slot,
        into: Slot,
    },
    GreaterEqI32 {
        left: Slot,
        right: Slot,
        into: Slot,
    },
    FormatI32Template {
        first: Slot,
        count: usize,
        into: Slot,
    },
    Call(usize),
    CopyClosure {
        from: Slot,
        into: Slot,
    },
    InvokeClosurePair {
        receiver: Slot,
        into: Slot,
        call: PairCall<'g>,
    },
    InvokeDeclaredShared {
        argument: Slot,
        into: Slot,
        callee: &'g DeclarationId,
        formal: NodeId,
        invocation: NodeId,
    },
    InvokeMutableI32Cell {
        receiver: Slot,
        into: Slot,
    },
    TestVariant {
        operand: Slot,
        path: PlaceSteps<'g>,
        success: &'g DeclarationId,
    },
    CopyOptionPayload {
        operand: Slot,
        into: Slot,
    },
    TakeOptionPayload {
        operand: Slot,
        into: Slot,
    },
    TakeVariantPayload {
        operand: Slot,
        variant: &'g DeclarationId,
        into: Vec<(usize, Slot)>,
        release: Vec<usize>,
    },
    EndEmptyOption(Slot),
    ConstructVariant {
        variant: &'g DeclarationId,
        payload: Option<Slot>,
        into: Slot,
        fresh_result_ok: bool,
    },
    ConstructResultError {
        constructor: &'g DeclarationId,
        variant: &'g DeclarationId,
        wrapper: &'g DeclarationId,
        payload: Slot,
        into: Slot,
        fresh_storage: Option<&'g std::path::Path>,
    },
    TakeResultSuccess {
        operand: Slot,
        into: Option<Slot>,
    },
    ForwardResultFailure {
        operand: Slot,
        into: Slot,
        variant: &'g DeclarationId,
        wrapper: &'g DeclarationId,
    },
    DropResultFailure {
        operand: Slot,
        variant: &'g DeclarationId,
        wrapper: &'g DeclarationId,
        storage_source: &'g std::path::Path,
    },
    WrapResultFailure {
        operand: Slot,
        payload: Slot,
        into: Slot,
        variant: &'g DeclarationId,
        wrapper: &'g DeclarationId,
        origin: &'g Span,
        cause_display: &'g DeclarationId,
    },
    FormListArrow {
        capture: Slot,
        into: Slot,
        mode: InvocationMode,
    },
    FormScopedValueArrow {
        capture: Option<Slot>,
        into: Slot,
    },
    StageScopedValue(Slot),
    CallListArrows {
        pair: usize,
        receivers: [Slot; 2],
        into: Slot,
    },
    ScopedJoin {
        pair: ScopedFrames,
        receivers: [Slot; 2],
        into: Slot,
        role: super::typed::RoutineRole<'g>,
    },
    OverlappingScopedJoin {
        receivers: [Slot; 2],
        into: Slot,
    },
    CheckScopedReferenceResults {
        entries: [Slot; 2],
        body_depths: [usize; 2],
    },
    FormClosure {
        capture: Slot,
        second: Option<Slot>,
        into: Slot,
        mode: InvocationMode,
        cell_addend: Option<i32>,
        layout: Option<CallableLayout>,
        local_exclusive: bool,
    },
    Dispose {
        operand: Slot,
        target: WrittenDisposal<'g>,
    },
    Displace {
        target: Slot,
        incoming: Slot,
    },
    Install {
        target: Slot,
        incoming: Slot,
    },
    CopyThrough {
        descriptor: Slot,
        into: Option<Slot>,
    },
    InstallThrough {
        descriptor: Slot,
        incoming: Slot,
    },
    InstallThroughTwoHop {
        route: OriginalTwoHopBool,
        incoming: Slot,
    },
    InstallScalarThrough {
        descriptor: Slot,
        incoming: Slot,
    },
    CheckRetained,
    End(Slot),
    Cleanup(usize),
    EndScope(usize),
    CheckCallableReturn(Slot),
    Export(Slot),
}

#[derive(Clone, Copy)]
enum Edges {
    Next(Pc),
    Branch { yes: Pc, no: Pc },
    BranchOn { test: Slot, yes: Pc, no: Pc },
    End,
    FinishStartup,
    FinishExpectation,
}

#[derive(Clone)]
struct Instruction<'g> {
    node: NodeId,
    action: Action<'g>,
    edges: Edges,
}

#[derive(Clone, Copy)]
struct Exits {
    returning: Option<Pc>,
    looping: Option<Loop>,
}

#[derive(Clone, Copy)]
struct Loop {
    breaks: Pc,
    continues: Pc,
}

type NodeIndex<'a, 'g> = BTreeMap<NodeId, &'a NodeFacts<'g>>;

enum BuildFacts<'a, 'g> {
    Local(NodeIndex<'a, 'g>),
    Shared(Arc<NodeIndex<'a, 'g>>),
    Indexed(&'a NodeIndex<'a, 'g>),
}

impl<'a, 'g> BuildFacts<'a, 'g> {
    fn nodes(&self) -> &NodeIndex<'a, 'g> {
        match self {
            Self::Local(nodes) => nodes,
            Self::Shared(nodes) => nodes,
            Self::Indexed(nodes) => nodes,
        }
    }

    fn is_indexed(&self) -> bool {
        matches!(self, Self::Indexed(_))
    }
}

pub(in crate::analysis) struct OrdinalMap<V>(BTreeMap<DeclarationOrdinal, V>);

impl<V> OrdinalMap<V> {
    pub(in crate::analysis) fn new() -> Self {
        Self(BTreeMap::new())
    }

    pub(in crate::analysis) fn get(&self, id: &DeclarationId) -> Option<&V> {
        self.0.get(&id.ordinal)
    }

    pub(in crate::analysis) fn insert(&mut self, id: &DeclarationId, value: V) -> Option<V> {
        self.0.insert(id.ordinal, value)
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<V> std::ops::Index<&DeclarationId> for OrdinalMap<V> {
    type Output = V;

    fn index(&self, id: &DeclarationId) -> &V {
        &self.0[&id.ordinal]
    }
}

#[derive(Default)]
struct FrameContract<'a, 'g> {
    retained: BTreeMap<Slot, RetainedContents>,
    retains_exclusive_bool: bool,
    symbolic_parameters: bool,
    incoming_exclusive_bools: Vec<Slot>,
    incoming_shared_i32: BTreeSet<Slot>,
    incoming_list_arrow: Option<IncomingListArrow>,
    callable_frame: Option<CallableFrame>,
    return_contract: Option<(&'g DeclarationId, &'a Type<'g>)>,
}

#[derive(Clone, Copy, PartialEq)]
struct IncomingListArrow {
    view: Slot,
    backing: Slot,
    exclusive: bool,
}

#[derive(Clone, Copy)]
struct CallableFrame {
    layout: CallableLayout,
    output: Slot,
}

struct Build<'a, 'g, 'b> {
    types: build::TypeQueries<'a, 'g>,
    module: &'g Module,
    body: NodeId,
    facts: BuildFacts<'a, 'g>,
    bindings: build::Bindings<'a, 'g>,
    contract: FrameContract<'a, 'g>,
    disposals: build::Disposals<'g>,
    program: build::Program<'a, 'g>,
    delivery: build::ForwardingDelivery<'g>,
    in_loop: bool,
    in_failure: bool,
    statement_exits: Exits,
    result_call: Option<NodeId>,
    admitted_results: BTreeMap<NodeId, Option<build::AdmittedGuard<'a, 'g>>>,
    divergence: BTreeMap<NodeId, (bool, usize)>,
    scalar_copy_read: Option<NodeId>,
    callable_evidence: build::CallableEvidence,
    consumed_receiver: Option<NodeId>,
    dead_arms: Vec<Site<'g>>,
    budget: &'b mut Budget,
}

#[derive(Clone, Copy)]
enum RetainedContents {
    OneHop(Slot),
    TwoHop(Slot),
}

impl RetainedContents {
    fn slot(self) -> Slot {
        match self {
            Self::OneHop(slot) | Self::TwoHop(slot) => slot,
        }
    }
}

#[derive(Clone, Copy)]
struct OriginalTwoHopBool {
    descriptor: Slot,
    contents: Slot,
}

struct Call<'a, 'g> {
    callee: &'g DeclarationId,
    forwarding_prefix: Option<usize>,
    args: Vec<Slot>,
    into: Option<Slot>,
    result: CallResult<'a, 'g>,
    destination: Option<CallDestination>,
}

#[derive(Clone, Copy)]
enum CallResult<'a, 'g> {
    Plain,
    ScalarCopy,
    RetainsInputs,
    RetainsRecordInput,
    RetainsExclusiveInput,
    RetainsOptionCarrier(&'a DeclarationFacts<'g>),
    TransfersCallable(&'a DeclarationFacts<'g>),
    WriteLine,
    Panic,
    AppendText,
}

#[derive(Clone, Copy)]
struct CallDestination {
    storage: CallStorage,
    argument: Slot,
    input: Option<Slot>,
    second_input: Option<Slot>,
    extra: Option<RetainedCallExtra>,
}

#[derive(Clone, Copy)]
enum CallStorage {
    Local(Slot),
    ThroughParameter { descriptor: Slot, contents: Slot },
    ThroughTwoHopParameter(OriginalTwoHopBool),
    ThroughAlias { descriptor: Slot },
}
