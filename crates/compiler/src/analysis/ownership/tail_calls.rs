use super::{Block, Cleanup, Mir, Operation, Place, RetainedPlace, Terminator};
use crate::parser::NodeId;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};

static DEFINITIONS_BUILT: AtomicUsize = AtomicUsize::new(0);

/// The number of definition indexes built in this process. A tool that shares
/// one index over the call sites of a function reads the difference around
/// lowering: each function with a candidate call builds one.
pub fn definitions_built() -> usize {
    DEFINITIONS_BUILT.load(Ordering::Relaxed)
}

fn tail_owes_nothing(blocks: &[Block<'_>], at: usize) -> bool {
    let Some(call) = blocks.get(at) else {
        return false;
    };
    let Operation::Call { into, .. } = &call.operation else {
        return false;
    };
    let mut holder = into.clone();
    let mut terminator = call.terminator.clone();
    let mut seen = BTreeSet::new();
    loop {
        let next = match terminator {
            Terminator::Return => return true,
            Terminator::Goto(next) => next,
            _ => return false,
        };
        if !seen.insert(next) {
            return false;
        }
        let block = &blocks[next];
        match &block.operation {
            Operation::None => {}
            Operation::Copy {
                from,
                into: Some(into),
            }
            | Operation::Move {
                from,
                into: Some(into),
            } if Some(from.clone()) == holder => holder = Some(into.clone()),
            Operation::Export(place) if Some(place.clone()) == holder => {}
            Operation::Cleanup(actions)
                if actions
                    .iter()
                    .all(|action| matches!(action, Cleanup::EndStorage(_))) => {}
            _ => return false,
        }
        terminator = block.terminator.clone();
    }
}

/// The whole eligibility decision over the MIR: nothing is owed between the
/// call and the return, the call targets the same instance, and no argument
/// borrows storage of this activation. `traced_arguments` must yield every
/// argument whose type can hold a reference, because the rule relies on it:
/// one left out escapes the borrow walk. `definitions` yields the function's
/// indexed definitions; both are asked only when every earlier clause held.
pub fn is_self_tail_call<'g, 'd, E>(
    mir: &Mir<'g>,
    at: usize,
    same_instance: impl FnOnce() -> Result<bool, E>,
    traced_arguments: impl FnOnce() -> Vec<Place<'g>>,
    definitions: impl FnOnce() -> &'d Definitions,
) -> Result<bool, E> {
    let blocks = mir.blocks.as_slice();
    Ok(tail_owes_nothing(blocks, at)
        && same_instance()?
        && !tail_arguments_borrow(&traced_arguments(), definitions()))
}

fn tail_arguments_borrow(places: &[Place<'_>], definitions: &Definitions) -> bool {
    places.iter().any(|place| definitions.borrows(place))
}

enum Definition<'g> {
    BorrowStatic,
    Value,
    Source(Place<'g>),
    Borrow,
    Other,
}

/// The definitions of every place of one function's MIR, indexed once: a
/// traced argument is answered by looking its root node up. A place borrows
/// storage of the activation when any definition is a borrow or an unlisted
/// producer, when any definition leads to such a place, or when nothing
/// defines it and it is not one of `parameter_nodes`.
#[derive(Default)]
pub struct Definitions {
    borrows: BTreeSet<NodeId>,
    defined: BTreeSet<NodeId>,
    parameter_nodes: Vec<NodeId>,
    #[allow(dead_code, reason = "the growth test reads it")]
    scanned_blocks: usize,
}

impl Definitions {
    /// Index every definition in `mir` once. `parameter_nodes` are the nodes
    /// of the function's own parameters: a place with no recorded definition
    /// is an incoming parameter only when its root is one of them.
    /// `result_holds` answers whether the result of a call into a place can
    /// hold a reference; an argument built from such a call result borrows.
    pub fn collect<'g>(
        mir: &Mir<'g>,
        parameter_nodes: &[NodeId],
        result_holds: impl Fn(&Place<'g>) -> bool,
    ) -> Self {
        DEFINITIONS_BUILT.fetch_add(1, Ordering::Relaxed);
        let mut defined: BTreeSet<NodeId> = BTreeSet::new();
        let mut seeds: BTreeSet<NodeId> = BTreeSet::new();
        let mut dependents: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        let mut scanned_blocks = 0usize;
        for block in mir.blocks.iter() {
            scanned_blocks += 1;
            let mut record = |place: &Place<'_>, definition: Definition<'_>| {
                let node = place.root.node;
                defined.insert(node);
                match definition {
                    Definition::Borrow | Definition::Other => {
                        seeds.insert(node);
                    }
                    Definition::Source(source) => {
                        dependents.entry(source.root.node).or_default().push(node);
                    }
                    Definition::BorrowStatic | Definition::Value => {}
                }
            };
            match &block.operation {
                Operation::None => {}
                Operation::Initialize(place) => record(place, Definition::Value),
                Operation::Copy {
                    from,
                    into: Some(into),
                }
                | Operation::Move {
                    from,
                    into: Some(into),
                } => record(into, Definition::Source(from.clone())),
                Operation::Reborrow { parent, holder, .. } => {
                    record(holder, Definition::Source(parent.clone()))
                }
                Operation::Borrow { holder, .. } => record(holder, Definition::Borrow),
                Operation::BorrowStatic { holder, .. } => record(holder, Definition::BorrowStatic),
                Operation::AppendText { target, .. } => record(target, Definition::Value),
                Operation::CommitListText { into, .. }
                | Operation::CommitListRecordText { into, .. }
                | Operation::CommitListI32 { into, .. }
                | Operation::AdvanceOwnedListText { into, .. }
                | Operation::AdvanceOwnedListOptionText { into, .. }
                | Operation::AdvanceOwnedListRecordText { into, .. }
                | Operation::LookupListElement { into, .. }
                | Operation::FormatI32Template { into, .. }
                | Operation::CopyReferent { into, .. }
                | Operation::BindBorrowedMember { into, .. }
                | Operation::CopyClosure { into, .. }
                | Operation::CallCallableTransfer { into, .. }
                | Operation::CallBorrowingRecord { into, .. }
                | Operation::CallExclusiveView { into, .. }
                | Operation::CallIntoTemporary { into, .. }
                | Operation::InvokeClosurePair { into, .. }
                | Operation::InvokeDeclaredOnce { into, .. }
                | Operation::InvokeDeclaredShared { into, .. }
                | Operation::InvokeReadOnlyClosurePair { into, .. }
                | Operation::InvokeMutableI32Cell { into, .. }
                | Operation::CopyOptionPayload { into, .. }
                | Operation::TakeOptionPayload { into, .. }
                | Operation::ConstructResultError { into, .. }
                | Operation::ForwardResultFailure { into, .. }
                | Operation::WrapResultFailure { into, .. } => record(into, Definition::Other),
                Operation::EqualI32Literal { into, .. }
                | Operation::CheckedI32Multiply { into, .. }
                | Operation::CheckedI32Mul { into, .. }
                | Operation::CheckedI32Add { into, .. }
                | Operation::CheckedI32Sub { into, .. }
                | Operation::CheckedI32Div { into, .. }
                | Operation::CheckedI32Rem { into, .. }
                | Operation::NegateI32 { into, .. }
                | Operation::NotBool { into, .. }
                | Operation::EqualI32 { into, .. }
                | Operation::NotEqualI32 { into, .. }
                | Operation::LessI32 { into, .. }
                | Operation::LessEqI32 { into, .. }
                | Operation::GreaterI32 { into, .. }
                | Operation::GreaterEqI32 { into, .. } => record(into, Definition::Value),
                Operation::ConstructVariant { payload, into, .. } => match payload {
                    Some(payload) => record(into, Definition::Source(payload.clone())),
                    None => record(into, Definition::Value),
                },
                Operation::TakeVariantPayload { operand, into, .. } => {
                    for (_, place) in into {
                        record(place, Definition::Source(operand.clone()));
                    }
                }
                Operation::AdvanceOwnedListI32 {
                    into: Some(into), ..
                }
                | Operation::ReadListI32 {
                    into: Some(into), ..
                }
                | Operation::CallScalarCopy {
                    into: Some(into), ..
                }
                | Operation::CopyThrough {
                    into: Some(into), ..
                }
                | Operation::TakeResultSuccess {
                    into: Some(into), ..
                } => record(into, Definition::Other),
                Operation::Call {
                    into: Some(into), ..
                }
                | Operation::Dereference {
                    into: Some(into), ..
                } => {
                    if result_holds(into) {
                        record(into, Definition::Other);
                    } else {
                        record(into, Definition::Value);
                    }
                }
                Operation::Install { target, incoming } => {
                    record(target, Definition::Source(incoming.clone()))
                }
                Operation::InstallThrough {
                    descriptor: target, ..
                }
                | Operation::InstallThroughTwoHop {
                    parameter: target, ..
                } => record(target, Definition::Other),
                Operation::OpenOwnedListI32 { cursor, .. }
                | Operation::OpenOwnedListText { cursor, .. }
                | Operation::OpenOwnedListOptionText { cursor, .. }
                | Operation::OpenOwnedListRecordText { cursor, .. } => {
                    record(cursor, Definition::Other)
                }
                Operation::FormScopedValueArrow { environment, .. } => {
                    record(environment, Definition::Other)
                }
                Operation::CallRetaining { destination, .. }
                | Operation::CallRetainingNoInput { destination, .. }
                | Operation::CallRetainingPair { destination, .. }
                | Operation::CallRetainingWithBool { destination, .. } => {
                    for place in retained_places(destination) {
                        record(&place, Definition::Other);
                    }
                }
                Operation::CallRetainingWithOptionBool {
                    destination, into, ..
                } => {
                    for place in retained_places(destination) {
                        record(&place, Definition::Other);
                    }
                    record(into, Definition::Other);
                }
                Operation::Copy { .. }
                | Operation::Move { .. }
                | Operation::Call { .. }
                | Operation::AdvanceOwnedListI32 { .. }
                | Operation::ReadListI32 { .. }
                | Operation::CallScalarCopy { .. }
                | Operation::CopyThrough { .. }
                | Operation::Dereference { .. }
                | Operation::TakeResultSuccess { .. }
                | Operation::EndEmptyOption(_)
                | Operation::Drop(_)
                | Operation::Export(_)
                | Operation::WriteLine { .. }
                | Operation::Panic { .. }
                | Operation::FormClosure { .. }
                | Operation::StageScopedValue { .. }
                | Operation::FormClosurePair { .. }
                | Operation::CallListArrows { .. }
                | Operation::ScopedJoin(_)
                | Operation::DisposeText { .. }
                | Operation::CallScalarDispose { .. }
                | Operation::Dispose { .. }
                | Operation::EndDescriptor { .. }
                | Operation::DropCapture { .. }
                | Operation::Cleanup(_)
                | Operation::TestVariant { .. }
                | Operation::DropResultFailure { .. } => {}
            }
        }
        let mut borrows = seeds.clone();
        for source in dependents.keys() {
            if !defined.contains(source) && !parameter_nodes.contains(source) {
                borrows.insert(*source);
            }
        }
        let mut stack: Vec<NodeId> = borrows.iter().copied().collect();
        while let Some(root) = stack.pop() {
            if let Some(dependent) = dependents.get(&root) {
                for &dependent in dependent {
                    if borrows.insert(dependent) {
                        stack.push(dependent);
                    }
                }
            }
        }
        Self {
            borrows,
            defined,
            parameter_nodes: parameter_nodes.to_vec(),
            scanned_blocks,
        }
    }

    /// Whether `place` borrows storage of the activation whose MIR was
    /// indexed, following definitions through copies, moves, reborrows,
    /// installs and variant payloads. A taken variant payload follows its
    /// operand; an unlisted producer remains a borrow.
    pub fn borrows(&self, place: &Place<'_>) -> bool {
        let node = place.root.node;
        self.borrows.contains(&node)
            || (!self.defined.contains(&node) && !self.parameter_nodes.contains(&node))
    }
}

fn retained_places<'g>(destination: &RetainedPlace<'g>) -> Vec<Place<'g>> {
    match destination {
        RetainedPlace::Local(inner) | RetainedPlace::ThroughParameter(inner) => {
            vec![inner.clone()]
        }
        RetainedPlace::ThroughTwoHopParameter {
            parameter,
            argument,
        }
        | RetainedPlace::ThroughAlias {
            descriptor: parameter,
            target: argument,
        } => vec![parameter.clone(), argument.clone()],
        RetainedPlace::ThroughParameterAlias {
            descriptor,
            parameter,
        } => vec![descriptor.clone(), parameter.clone()],
    }
}

#[cfg(test)]
mod tests;
