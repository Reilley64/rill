use crate::error::BackendError;
use crate::facts::Facts;
use crate::lower::Body;
use crate::mono::Instance;
use crate::types::{Repr, Type};
use compiler::analysis::ownership::{
    Definitions, Mir, Operation, Place, SlotIndex, is_self_tail_call as tail_rule,
};
use compiler::parser::NodeId;
use std::cell::OnceCell;

#[allow(
    clippy::too_many_arguments,
    reason = "the rule's inputs are the MIR, the instance, the slot index, the target resolver, the parameter nodes, the type facts and the shared index"
)]
pub(crate) fn is_self_tail_call<'d>(
    mir: &Mir<'_>,
    at: usize,
    instance: &Instance<Body>,
    slots: &SlotIndex<'_, '_>,
    target_resolver: impl FnOnce() -> Result<Instance<Body>, BackendError>,
    parameter_nodes: &[NodeId],
    facts: &Facts<'_, '_>,
    definitions: &'d OnceCell<Definitions>,
) -> Result<bool, BackendError> {
    let Operation::Call { arguments, .. } = &mir.blocks[at].operation else {
        return Ok(false);
    };
    let args = arguments;
    let substitution = &instance.substitution;
    tail_rule(
        mir,
        at,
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
                .cloned()
                .collect()
        },
        || {
            definitions.get_or_init(|| {
                Definitions::collect(mir, parameter_nodes, |place| {
                    result_holds_reference(facts, slots, substitution, place)
                })
            })
        },
    )
}

fn result_holds_reference(
    facts: &Facts<'_, '_>,
    slots: &SlotIndex<'_, '_>,
    substitution: &[Type],
    place: &Place<'_>,
) -> bool {
    let Some(term) = slots.get(place.root.node) else {
        return true;
    };
    let Some(resolved) = Type::resolve(term, substitution) else {
        return true;
    };
    holds_reference(facts, &resolved, &mut Vec::new())
}

fn holds_reference(facts: &Facts<'_, '_>, ty: &Type, seen: &mut Vec<Type>) -> bool {
    match ty {
        Type::Reference { .. } => true,
        Type::Tuple(elements) => elements
            .iter()
            .any(|element| holds_reference(facts, element, seen)),
        Type::Primitive(_) => false,
        Type::Nominal { .. } => {
            if seen.contains(ty) {
                return false;
            }
            seen.push(ty.clone());
            let Some(layout) = facts.layout(ty) else {
                return true;
            };
            match layout.repr {
                Repr::Record(members) => members
                    .iter()
                    .any(|member| holds_reference(facts, &member.ty, seen)),
                Repr::Enum { variants, .. } => variants.iter().any(|variant| {
                    variant
                        .payload
                        .iter()
                        .any(|member| holds_reference(facts, &member.ty, seen))
                }),
                Repr::Unit | Repr::Int(_) | Repr::Text | Repr::View | Repr::Pointer => true,
            }
        }
    }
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

#[cfg(test)]
mod holds_tests {
    use super::holds_reference;
    use crate::facts::Facts;
    use crate::types::{Declared, Type};
    use compiler::analysis::AnalysisLimits;
    use compiler::analysis::typed::analyze_typed;
    use compiler::loader::{Limits, Prelude, Request, Selector, load};

    #[test]
    fn a_nested_option_of_a_reference_holds() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let request = Request {
            entry: root.join("tests/ui/tail_calls/eligible_option_forward.rill"),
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
            target: "tail-holds-tests".into(),
            options: Default::default(),
            test_mode: false,
            limits: Limits::default(),
        };
        let graph = load(request).expect("the test program loads");
        let typed = analyze_typed(&graph, AnalysisLimits::default())
            .expect_finished("the typed run finishes");
        let facts = Facts::new(&graph, &typed);
        let mut option = None;
        for module in graph.modules() {
            for declaration in &module.declarations {
                if declaration.name.as_deref() == Some("Option") {
                    option = Some(declaration.id.clone());
                }
            }
        }
        let option = option.expect("the program loads Option");
        let reference = Type::Reference {
            mutable: false,
            referent: Box::new(Type::Primitive("i32")),
        };
        let inner = Type::Nominal {
            declaration: Declared(option.clone()),
            arguments: vec![reference],
        };
        let outer = Type::Nominal {
            declaration: Declared(option.clone()),
            arguments: vec![inner],
        };
        assert!(holds_reference(&facts, &outer, &mut Vec::new()));
        let plain = Type::Nominal {
            declaration: Declared(option),
            arguments: vec![Type::Primitive("i32")],
        };
        assert!(!holds_reference(&facts, &plain, &mut Vec::new()));
    }
}
