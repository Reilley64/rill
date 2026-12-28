use super::{Block, Cleanup, Operation, Place, Terminator};
use std::collections::BTreeSet;

/// Whether the blocks from the call at `at` to its return hold only moves or
/// copies of the call's own result, its export, and cleanups that only end
/// storage. The call's own result is the place its `into` names; a copy or
/// move of it hands the holder on, and an export reports the holder without
/// consuming it.
pub fn tail_owes_nothing(blocks: &[Block<'_>], at: usize) -> bool {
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

/// Whether any of `places` borrows storage of the activation the blocks
/// belong to. A place borrows one when the definitions ownership recorded for
/// it lead back to a `Borrow` of a place of this activation, or to any
/// producer that is not a static literal borrow, a copy or move from another
/// traced place, or an incoming parameter: a place with no definition at all
/// is an incoming parameter, whose value the caller supplied. `places` are
/// the call's arguments whose type can hold a reference: the caller resolves
/// each argument's slot type and passes only those that can.
pub fn tail_arguments_borrow<'g>(blocks: &[Block<'g>], places: &[Place<'g>]) -> bool {
    places
        .iter()
        .any(|place| place_borrows(blocks, place, &mut Vec::new()))
}

enum Definition<'g> {
    BorrowStatic,
    Source(Place<'g>),
    Borrow,
    Other,
}

fn place_borrows<'g>(blocks: &[Block<'g>], place: &Place<'g>, seen: &mut Vec<Place<'g>>) -> bool {
    if seen.contains(place) {
        return false;
    }
    seen.push(*place);
    for block in blocks {
        let Some(definition) = definition_of(&block.operation, place) else {
            continue;
        };
        match definition {
            Definition::BorrowStatic => {}
            Definition::Source(source) => {
                if place_borrows(blocks, &source, seen) {
                    return true;
                }
            }
            Definition::Borrow | Definition::Other => return true,
        }
    }
    false
}

fn definition_of<'g>(operation: &Operation<'g>, place: &Place<'_>) -> Option<Definition<'g>> {
    match operation {
        Operation::Copy {
            from,
            into: Some(into),
        } if into == place => Some(Definition::Source(*from)),
        Operation::Move {
            from,
            into: Some(into),
        } if into == place => Some(Definition::Source(*from)),
        Operation::Reborrow { parent, holder, .. } if holder == place => {
            Some(Definition::Source(*parent))
        }
        Operation::Borrow { holder, .. } if holder == place => Some(Definition::Borrow),
        Operation::BorrowStatic { holder, .. } if holder == place => {
            Some(Definition::BorrowStatic)
        }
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
            if into == place =>
        {
            Some(Definition::Other)
        }
        Operation::Install { target, .. }
        | Operation::InstallThrough {
            descriptor: target, ..
        }
        | Operation::InstallThroughTwoHop {
            parameter: target, ..
        } if target == place =>
        {
            Some(Definition::Other)
        }
        Operation::OpenOwnedListI32 { cursor, .. }
        | Operation::OpenOwnedListText { cursor, .. }
        | Operation::OpenOwnedListOptionText { cursor, .. }
        | Operation::OpenOwnedListRecordText { cursor, .. }
            if cursor == place =>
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
        } if into == place =>
        {
            Some(Definition::Other)
        }
        Operation::FormScopedValueArrow { environment, .. } if environment == place => {
            Some(Definition::Other)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::scalars::Site;
    use crate::loader::{ModuleKey, Origin};
    use crate::source::Snapshot;

    struct Fixture {
        module: ModuleKey,
        snapshot: Snapshot,
        span: crate::source::Span,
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
                snapshot,
                span,
            }
        }

        fn place<'a>(&'a self, node: usize) -> Place<'a> {
            Place {
                root: Site {
                    module: &self.module,
                    node,
                    span: &self.span,
                },
                projection: None,
            }
        }

        fn block<'a>(
            &'a self,
            operation: Operation<'a>,
            terminator: Terminator<'a>,
        ) -> Block<'a> {
            Block {
                site: self.place(0).root,
                operation,
                terminator,
                fresh_result_storage: None,
            }
        }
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
        assert!(tail_arguments_borrow(&blocks, &[argument]));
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
        assert!(tail_arguments_borrow(&blocks, &[argument]));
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
        assert!(tail_arguments_borrow(&blocks, &[argument]));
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
        assert!(!tail_arguments_borrow(&blocks, &[argument]));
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
        assert!(!tail_arguments_borrow(&blocks, &[argument]));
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
        assert!(!tail_arguments_borrow(&blocks, &[argument]));
    }
}