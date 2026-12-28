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
    let mut holder = *into;
    let mut terminator = call.terminator;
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
            } if Some(*from) == holder => holder = Some(*into),
            Operation::Export(place) if Some(*place) == holder => {}
            Operation::Cleanup(actions)
                if actions
                    .iter()
                    .all(|action| matches!(action, Cleanup::EndStorage(_))) => {}
            _ => return false,
        }
        terminator = block.terminator;
    }
}

/// The whole eligibility decision over the MIR, without any LLVM: the call
/// targets the same instance (`same_instance`, as the monomorphizer resolved
/// it), no argument in `traced_arguments` borrows storage of this activation,
/// and nothing is owed between the call and the return. `traced_arguments`
/// are the call's arguments whose type can hold a reference; the caller
/// resolves each argument's slot type and passes only those that can.
/// `parameter_nodes` are the nodes of the function's own parameters: a place
/// with no recorded definition is an incoming parameter only when its root is
/// one of them.
pub fn is_self_tail_call(
    mir: &Mir<'_>,
    at: usize,
    same_instance: bool,
    traced_arguments: &[Place<'_>],
    parameter_nodes: &[NodeId],
) -> bool {
    let blocks = mir.blocks.as_slice();
    same_instance
        && !tail_arguments_borrow(blocks, traced_arguments, parameter_nodes)
        && tail_owes_nothing(blocks, at)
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
        } if names(into) => Some(Definition::Source(*from)),
        Operation::Move {
            from,
            into: Some(into),
        } if names(into) => Some(Definition::Source(*from)),
        Operation::Reborrow { parent, holder, .. } if names(holder) => {
            Some(Definition::Source(*parent))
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
        | Operation::Dereference(_)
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
mod tests {
    use super::super::CallArguments;
    use super::*;
    use crate::analysis::scalars::Site;
    use crate::loader::{ModuleKey, Origin};
    use crate::source::Snapshot;

    struct Fixture {
        module: ModuleKey,
        span: crate::source::Span,
        callee: crate::loader::DeclarationId,
    }

    impl Fixture {
        fn new() -> Self {
            let snapshot = Snapshot::capture("tail-calls", b"x").unwrap();
            let span = snapshot.eof();
            Self {
                module: ModuleKey {
                    origin: Origin::Application,
                    path: "tail-calls.rill".to_owned(),
                },
                span,
                callee: loaded_declaration_id(),
            }
        }

        fn place(&self, node: usize) -> Place<'_> {
            Place {
                root: Site {
                    module: &self.module,
                    node,
                    span: &self.span,
                },
                projection: None,
            }
        }

        fn block<'a>(&'a self, operation: Operation<'a>, terminator: Terminator<'a>) -> Block<'a> {
            Block {
                site: self.place(0).root,
                operation,
                terminator,
                fresh_result_storage: None,
            }
        }

        fn mir<'a>(&'a self, blocks: Vec<Block<'a>>) -> Mir<'a> {
            Mir {
                entry: 0,
                blocks,
                slot_types: Vec::new(),
                disposer_bodies: crate::loader::keyed::PathMap::new(),
                cancellation: None,
                replacement: None,
                active_leaf: None,
            }
        }

        fn call<'a>(&'a self, arguments: Vec<Place<'a>>, into: Option<Place<'a>>) -> Operation<'a> {
            Operation::Call {
                callee: &self.callee,
                arguments: CallArguments::Spilled(arguments),
                into,
            }
        }
    }

    fn loaded_declaration_id() -> crate::loader::DeclarationId {
        use crate::loader::{Limits, Request, Selector, load};
        static CALLEE: std::sync::OnceLock<crate::loader::DeclarationId> =
            std::sync::OnceLock::new();
        CALLEE
            .get_or_init(|| {
                let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
                let request = Request {
                    entry: root.join("prototypes/00-hello.rill"),
                    standard_root: root.join("stdlib"),
                    prelude: crate::loader::Prelude {
                        copy: Selector {
                            module: "core.rill".into(),
                            name: "copy".into(),
                        },
                        dispose: Selector {
                            module: "core.rill".into(),
                            name: "dispose".into(),
                        },
                    },
                    target: "tail-call-tests".into(),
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
            .clone()
    }

    #[test]
    fn the_whole_rule_refuses_a_borrow_whose_cleanup_only_ends_storage() {
        let fixture = Fixture::new();
        let local = fixture.place(1);
        let holder = fixture.place(2);
        let result = fixture.place(3);
        let blocks = vec![
            fixture.block(
                Operation::Borrow {
                    source: local,
                    holder,
                    exclusive: false,
                },
                Terminator::Goto(1),
            ),
            fixture.block(
                fixture.call(vec![holder], Some(result)),
                Terminator::Goto(2),
            ),
            fixture.block(Operation::Export(result), Terminator::Goto(3)),
            fixture.block(
                Operation::Cleanup(vec![Cleanup::EndStorage(result)]),
                Terminator::Return,
            ),
        ];
        let mir = fixture.mir(blocks);
        assert!(tail_owes_nothing(mir.blocks.as_slice(), 1));
        assert!(!is_self_tail_call(&mir, 1, true, &[holder], &[]));
        assert!(!is_self_tail_call(&mir, 1, false, &[], &[]));
    }

    #[test]
    fn the_whole_rule_accepts_a_forwarded_parameter_with_a_clean_tail() {
        let fixture = Fixture::new();
        let parameter = fixture.place(1);
        let argument = fixture.place(2);
        let result = fixture.place(3);
        let blocks = vec![
            fixture.block(
                Operation::Copy {
                    from: parameter,
                    into: Some(argument),
                },
                Terminator::Goto(1),
            ),
            fixture.block(
                fixture.call(vec![argument], Some(result)),
                Terminator::Goto(2),
            ),
            fixture.block(Operation::Export(result), Terminator::Goto(3)),
            fixture.block(
                Operation::Cleanup(vec![Cleanup::EndStorage(result)]),
                Terminator::Return,
            ),
        ];
        let mir = fixture.mir(blocks);
        assert!(is_self_tail_call(&mir, 1, true, &[argument], &[1]));
    }

    #[test]
    fn a_parameter_root_written_by_an_unlisted_producer_is_not_a_tail_call() {
        let fixture = Fixture::new();
        let parameter = fixture.place(1);
        let input = fixture.place(2);
        let blocks = vec![fixture.block(
            Operation::CallRetaining {
                callee: &fixture.callee,
                destination: super::super::RetainedPlace::Local(parameter),
                input,
            },
            Terminator::Return,
        )];
        assert!(tail_arguments_borrow(&blocks, &[parameter], &[1]));
    }

    #[test]
    fn a_borrow_of_a_value_with_no_cleanup_is_not_a_tail_call() {
        let fixture = Fixture::new();
        let local = fixture.place(1);
        let holder = fixture.place(2);
        let argument = fixture.place(3);
        let blocks = vec![
            fixture.block(
                Operation::Borrow {
                    source: local,
                    holder,
                    exclusive: false,
                },
                Terminator::Goto(1),
            ),
            fixture.block(
                Operation::Copy {
                    from: holder,
                    into: Some(argument),
                },
                Terminator::Goto(2),
            ),
            fixture.block(Operation::None, Terminator::Return),
        ];
        assert!(tail_arguments_borrow(&blocks, &[argument], &[]));
    }

    #[test]
    fn a_borrow_passed_through_a_reborrow_is_not_a_tail_call() {
        let fixture = Fixture::new();
        let local = fixture.place(1);
        let holder = fixture.place(2);
        let reborrowed = fixture.place(3);
        let argument = fixture.place(4);
        let blocks = vec![
            fixture.block(
                Operation::Borrow {
                    source: local,
                    holder,
                    exclusive: false,
                },
                Terminator::Goto(1),
            ),
            fixture.block(
                Operation::Reborrow {
                    parent: holder,
                    holder: reborrowed,
                    exclusive: false,
                },
                Terminator::Goto(1),
            ),
            fixture.block(
                Operation::Copy {
                    from: reborrowed,
                    into: Some(argument),
                },
                Terminator::Goto(1),
            ),
            fixture.block(Operation::None, Terminator::Return),
        ];
        assert!(tail_arguments_borrow(&blocks, &[argument], &[]));
    }

    #[test]
    fn a_producer_that_is_not_a_borrow_is_not_a_tail_call() {
        let fixture = Fixture::new();
        let descriptor = fixture.place(1);
        let argument = fixture.place(2);
        let blocks = vec![fixture.block(
            Operation::CopyReferent {
                from: descriptor,
                into: argument,
            },
            Terminator::Return,
        )];
        assert!(tail_arguments_borrow(&blocks, &[argument], &[]));
    }

    #[test]
    fn a_static_literal_borrow_is_eligible() {
        let fixture = Fixture::new();
        let argument = fixture.place(1);
        let blocks = vec![fixture.block(
            Operation::BorrowStatic {
                holder: argument,
                literal: argument.root,
            },
            Terminator::Return,
        )];
        assert!(!tail_arguments_borrow(&blocks, &[argument], &[]));
    }

    #[test]
    fn a_forwarded_reference_parameter_is_eligible() {
        let fixture = Fixture::new();
        let parameter = fixture.place(1);
        let argument = fixture.place(2);
        let blocks = vec![
            fixture.block(
                Operation::Copy {
                    from: parameter,
                    into: Some(argument),
                },
                Terminator::Return,
            ),
            fixture.block(Operation::None, Terminator::Return),
        ];
        assert!(!tail_arguments_borrow(&blocks, &[argument], &[1]));
    }

    #[test]
    fn an_exclusive_reborrow_of_a_reference_parameter_is_eligible() {
        let fixture = Fixture::new();
        let parameter = fixture.place(1);
        let holder = fixture.place(2);
        let argument = fixture.place(3);
        let blocks = vec![
            fixture.block(
                Operation::Reborrow {
                    parent: parameter,
                    holder,
                    exclusive: true,
                },
                Terminator::Goto(1),
            ),
            fixture.block(
                Operation::Copy {
                    from: holder,
                    into: Some(argument),
                },
                Terminator::Goto(1),
            ),
            fixture.block(Operation::None, Terminator::Return),
        ];
        assert!(!tail_arguments_borrow(&blocks, &[argument], &[1]));
    }
}
