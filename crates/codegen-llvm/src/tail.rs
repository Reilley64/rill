use crate::lower::Body;
use crate::mono::Instance;
use crate::types::Type;
use compiler::analysis::ownership::{Mir, Operation, tail_arguments_borrow, tail_owes_nothing};

/// Whether the call at `at` is a self tail call: it targets the same
/// instance the blocks belong to, nothing is owed between the call and the
/// return, and no argument borrows storage of this activation. `target` is
/// the instance the call resolves to, as the monomorphizer resolved it, or
/// `None` when the call does not resolve to one.
pub(crate) fn is_self_tail_call(
    mir: &Mir<'_>,
    at: usize,
    instance: &Instance<Body>,
    target: Option<&Instance<Body>>,
) -> bool {
    let Operation::Call { arguments, .. } = &mir.blocks[at].operation else {
        return false;
    };
    if !target.is_some_and(|target| target == instance) {
        return false;
    }
    let slots = mir.slot_index();
    let places: Vec<_> = arguments
        .iter()
        .filter(|argument| {
            slots
                .get(argument.root.node)
                .is_none_or(|term| reference_capable(term, &instance.substitution))
        })
        .copied()
        .collect();
    !tail_arguments_borrow(mir.blocks.as_slice(), &places)
        && tail_owes_nothing(mir.blocks.as_slice(), at)
}

fn reference_capable(term: &compiler::analysis::TypeTerm<'_>, substitution: &[Type]) -> bool {
    match Type::resolve(term, substitution) {
        Some(Type::Reference { .. }) => true,
        Some(_) => false,
        None => true,
    }
}