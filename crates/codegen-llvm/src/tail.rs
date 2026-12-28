use crate::lower::Body;
use crate::mono::Instance;
use crate::types::Type;
use compiler::analysis::ownership::{Mir, Operation, tail_arguments_borrow, tail_owes_nothing};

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
