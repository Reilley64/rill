use crate::error::BackendError;
use crate::lower::Body;
use crate::mono::Instance;
use crate::types::Type;
use compiler::analysis::ownership::{Mir, Operation, SlotIndex, is_self_tail_call as tail_rule};
use compiler::parser::NodeId;

pub(crate) fn is_self_tail_call(
    mir: &Mir<'_>,
    at: usize,
    instance: &Instance<Body>,
    slots: &SlotIndex<'_, '_>,
    target_resolver: impl FnOnce() -> Result<Instance<Body>, BackendError>,
    parameter_nodes: &[NodeId],
) -> Result<bool, BackendError> {
    let Operation::Call { arguments, .. } = &mir.blocks[at].operation else {
        return Ok(false);
    };
    let args = arguments;
    let substitution = &instance.substitution;
    tail_rule(
        mir,
        at,
        parameter_nodes,
        || {
            let target = target_resolver()?;
            Ok(target == *instance)
        },
        || {
            args.iter()
                .filter(|argument| {
                    slots
                        .get(argument.root.node)
                        .is_none_or(|term| reference_capable(term, substitution))
                })
                .copied()
                .collect()
        },
    )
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
        Type::Nominal { .. } => true,
        Type::Primitive(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{reference_capable, type_can_hold_reference};
    use crate::types::Type;
    use compiler::analysis::TypeTerm;
    use compiler::loader::{Limits, Prelude, Request, Selector, load};
    use std::sync::OnceLock;

    fn a_declaration() -> &'static compiler::loader::DeclarationId {
        static DECLARATION: OnceLock<compiler::loader::DeclarationId> = OnceLock::new();
        DECLARATION.get_or_init(|| {
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let request = Request {
                entry: root.join("prototypes/00-hello.rill"),
                standard_root: root.join("stdlib"),
                prelude: Prelude {
                    copy: Selector {
                        module: "core.rill".into(),
                        name: "copy".into(),
                    },
                    dispose: Selector {
                        module: "core.rill".into(),
                        name: "dispose".into(),
                    },
                },
                target: "tail-filter-tests".into(),
                options: Default::default(),
                test_mode: false,
                limits: Limits::default(),
            };
            let graph = load(request).expect("the test program loads");
            for module in graph.modules() {
                if let Some(declaration) = module.declarations.first() {
                    return declaration.id.clone();
                }
            }
            panic!("the loaded program carries no declaration");
        })
    }

    fn reference() -> Type {
        Type::Reference {
            mutable: false,
            referent: Box::new(Type::Primitive("i32")),
        }
    }

    #[test]
    fn a_reference_argument_is_looked_at() {
        let term = TypeTerm::Parameter {
            declaration: a_declaration(),
            position: 0,
        };
        assert!(reference_capable(&term, &[reference()]));
    }

    #[test]
    fn a_tuple_holding_a_reference_is_looked_at() {
        let tuple = Type::Tuple(vec![Type::Primitive("i32"), reference()]);
        assert!(type_can_hold_reference(&tuple));
    }

    #[test]
    fn a_nominal_argument_is_looked_at() {
        let term = TypeTerm::Nominal {
            declaration: a_declaration(),
            arguments: vec![],
        };
        assert!(reference_capable(&term, &[]));
    }

    #[test]
    fn an_unresolved_argument_is_looked_at() {
        let term = TypeTerm::Parameter {
            declaration: a_declaration(),
            position: 0,
        };
        assert!(reference_capable(&term, &[]));
    }

    #[test]
    fn a_scalar_argument_is_not_looked_at() {
        assert!(!type_can_hold_reference(&Type::Primitive("i32")));
    }

    #[test]
    fn an_owned_string_argument_is_not_looked_at() {
        assert!(!type_can_hold_reference(&Type::Primitive("string")));
    }
}
