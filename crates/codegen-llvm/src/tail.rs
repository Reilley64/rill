use crate::lower::Body;
use crate::mono::Instance;
use crate::types::Type;
use compiler::analysis::ownership::{Mir, Operation, is_self_tail_call as tail_rule};
use compiler::parser::NodeId;

pub(crate) fn is_self_tail_call(
    mir: &Mir<'_>,
    at: usize,
    instance: &Instance<Body>,
    target: Option<&Instance<Body>>,
    parameter_nodes: &[NodeId],
) -> bool {
    let Operation::Call { arguments, .. } = &mir.blocks[at].operation else {
        return false;
    };
    let same_instance = target.is_some_and(|target| target == instance);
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
    tail_rule(mir, at, same_instance, &places, parameter_nodes)
}

fn reference_capable(term: &compiler::analysis::TypeTerm<'_>, substitution: &[Type]) -> bool {
    match Type::resolve(term, substitution) {
        Some(resolved) => type_can_hold_reference(&resolved),
        None => true,
    }
}

fn type_can_hold_reference(ty: &Type) -> bool {
    match ty {
        Type::Reference { .. } => true,
        Type::Tuple(elements) => elements.iter().any(type_can_hold_reference),
        // A nominal container can hold references in its type arguments and,
        // out of sight here, in record or enum fields: trace it.
        Type::Nominal { .. } => true,
        _ => false,
    }
}