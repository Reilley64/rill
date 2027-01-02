use super::{Block, Cleanup, Mir, Operation, Place, RetainedPlace, Terminator};
use crate::parser::NodeId;
use std::collections::BTreeSet;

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
/// borrows storage of this activation. `parameter_nodes` are the nodes of
/// the function's own parameters: a place with no recorded definition is an
/// incoming parameter only when its root is one of them. `traced_arguments`
/// must yield every argument whose type can hold a reference, because the
/// rule relies on it: one left out escapes the borrow walk. Both inputs are
/// asked only when every earlier clause held.
pub fn is_self_tail_call<'g, E>(
    mir: &Mir<'g>,
    at: usize,
    parameter_nodes: &[NodeId],
    same_instance: impl FnOnce() -> Result<bool, E>,
    traced_arguments: impl FnOnce() -> Vec<Place<'g>>,
) -> Result<bool, E> {
    let blocks = mir.blocks.as_slice();
    Ok(tail_owes_nothing(blocks, at)
        && same_instance()?
        && !tail_arguments_borrow(blocks, &traced_arguments(), parameter_nodes))
}

fn tail_arguments_borrow<'g>(
    blocks: &[Block<'g>],
    places: &[Place<'g>],
    parameter_nodes: &[NodeId],
) -> bool {
    places
        .iter()
        .any(|place| place_borrows(blocks, place, parameter_nodes, &mut Vec::new()))
}

enum Definition<'g> {
    BorrowStatic,
    Source(Place<'g>),
    Borrow,
    Other,
}

fn place_borrows(
    blocks: &[Block<'_>],
    place: &Place<'_>,
    parameter_nodes: &[NodeId],
    seen: &mut Vec<NodeId>,
) -> bool {
    if seen.contains(&place.root.node) {
        return false;
    }
    seen.push(place.root.node);
    let mut defined = false;
    for block in blocks {
        let Some(definition) = definition_of(&block.operation, place) else {
            continue;
        };
        defined = true;
        match definition {
            Definition::BorrowStatic => {}
            Definition::Source(source) => {
                if place_borrows(blocks, &source, parameter_nodes, seen) {
                    return true;
                }
            }
            Definition::Borrow | Definition::Other => return true,
        }
    }
    !defined && !parameter_nodes.contains(&place.root.node)
}

fn definition_of<'g>(operation: &Operation<'g>, place: &Place<'_>) -> Option<Definition<'g>> {
    let names = |candidate: &Place| candidate.root.node == place.root.node;
    match operation {
        Operation::Copy {
            from,
            into: Some(into),
        } if names(into) => Some(Definition::Source(from.clone())),
        Operation::Move {
            from,
            into: Some(into),
        } if names(into) => Some(Definition::Source(from.clone())),
        Operation::Reborrow { parent, holder, .. } if names(holder) => {
            Some(Definition::Source(parent.clone()))
        }
        Operation::Borrow { holder, .. } if names(holder) => Some(Definition::Borrow),
        Operation::BorrowStatic { holder, .. } if names(holder) => Some(Definition::BorrowStatic),
        Operation::CommitListText { into, .. }
        | Operation::CommitListRecordText { into, .. }
        | Operation::CommitListI32 { into, .. }
        | Operation::AdvanceOwnedListText { into, .. }
        | Operation::AdvanceOwnedListOptionText { into, .. }
        | Operation::AdvanceOwnedListRecordText { into, .. }
        | Operation::LookupListElement { into, .. }
        | Operation::EqualI32Literal { into, .. }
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
        | Operation::GreaterEqI32 { into, .. }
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
        | Operation::ConstructVariant { into, .. }
        | Operation::ConstructResultError { into, .. }
        | Operation::ForwardResultFailure { into, .. }
        | Operation::WrapResultFailure { into, .. }
            if names(into) =>
        {
            Some(Definition::Other)
        }
        Operation::TakeVariantPayload { into, .. }
            if into.iter().any(|(_, place)| names(place)) =>
        {
            Some(Definition::Other)
        }
        Operation::AdvanceOwnedListI32 {
            into: Some(into), ..
        }
        | Operation::ReadListI32 {
            into: Some(into), ..
        }
        | Operation::Call {
            into: Some(into), ..
        }
        | Operation::CallScalarCopy {
            into: Some(into), ..
        }
        | Operation::CopyThrough {
            into: Some(into), ..
        }
        | Operation::Dereference {
            into: Some(into), ..
        }
        | Operation::TakeResultSuccess {
            into: Some(into), ..
        } if names(into) => Some(Definition::Other),
        Operation::Install { target, .. }
        | Operation::InstallThrough {
            descriptor: target, ..
        }
        | Operation::InstallThroughTwoHop {
            parameter: target, ..
        } if names(target) => Some(Definition::Other),
        Operation::OpenOwnedListI32 { cursor, .. }
        | Operation::OpenOwnedListText { cursor, .. }
        | Operation::OpenOwnedListOptionText { cursor, .. }
        | Operation::OpenOwnedListRecordText { cursor, .. }
            if names(cursor) =>
        {
            Some(Definition::Other)
        }
        Operation::FormScopedValueArrow { environment, .. } if names(environment) => {
            Some(Definition::Other)
        }
        Operation::CallRetaining { destination, .. }
        | Operation::CallRetainingNoInput { destination, .. }
        | Operation::CallRetainingPair { destination, .. }
        | Operation::CallRetainingWithBool { destination, .. }
            if retained_names(destination, place) =>
        {
            Some(Definition::Other)
        }
        Operation::CallRetainingWithOptionBool {
            destination, into, ..
        } if retained_names(destination, place) || names(into) => Some(Definition::Other),
        Operation::None
        | Operation::Initialize(_)
        | Operation::Dereference { .. }
        | Operation::EndEmptyOption(_)
        | Operation::Drop(_)
        | Operation::Export(_)
        | Operation::WriteLine { .. }
        | Operation::Panic { .. }
        | Operation::AppendText { .. }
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
        | Operation::Copy { .. }
        | Operation::Move { .. }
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
        | Operation::Borrow { .. }
        | Operation::Reborrow { .. }
        | Operation::ReadListI32 { .. }
        | Operation::LookupListElement { .. }
        | Operation::EqualI32Literal { .. }
        | Operation::CheckedI32Multiply { .. }
        | Operation::CheckedI32Mul { .. }
        | Operation::CheckedI32Add { .. }
        | Operation::CheckedI32Sub { .. }
        | Operation::CheckedI32Div { .. }
        | Operation::CheckedI32Rem { .. }
        | Operation::NegateI32 { .. }
        | Operation::NotBool { .. }
        | Operation::EqualI32 { .. }
        | Operation::NotEqualI32 { .. }
        | Operation::LessI32 { .. }
        | Operation::LessEqI32 { .. }
        | Operation::GreaterI32 { .. }
        | Operation::GreaterEqI32 { .. }
        | Operation::FormatI32Template { .. }
        | Operation::BorrowStatic { .. }
        | Operation::CopyReferent { .. }
        | Operation::BindBorrowedMember { .. }
        | Operation::FormScopedValueArrow { .. }
        | Operation::CopyClosure { .. }
        | Operation::Call { .. }
        | Operation::CallCallableTransfer { .. }
        | Operation::CallScalarCopy { .. }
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
        | Operation::TakeOptionPayload { .. }
        | Operation::TakeVariantPayload { .. }
        | Operation::ConstructVariant { .. }
        | Operation::ConstructResultError { .. }
        | Operation::TakeResultSuccess { .. }
        | Operation::ForwardResultFailure { .. }
        | Operation::WrapResultFailure { .. }
        | Operation::Install { .. }
        | Operation::CopyThrough { .. }
        | Operation::InstallThrough { .. }
        | Operation::InstallThroughTwoHop { .. }
        | Operation::DropResultFailure { .. } => None,
    }
}

fn retained_names(destination: &RetainedPlace<'_>, place: &Place<'_>) -> bool {
    let same = |candidate: &Place| candidate.root.node == place.root.node;
    match destination {
        RetainedPlace::Local(inner) | RetainedPlace::ThroughParameter(inner) => same(inner),
        RetainedPlace::ThroughTwoHopParameter {
            parameter,
            argument,
        }
        | RetainedPlace::ThroughAlias {
            descriptor: parameter,
            target: argument,
        } => same(parameter) || same(argument),
        RetainedPlace::ThroughParameterAlias {
            descriptor,
            parameter,
        } => same(descriptor) || same(parameter),
    }
}

#[cfg(test)]
mod tests;
