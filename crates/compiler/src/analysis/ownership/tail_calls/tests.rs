use super::super::CallArguments;
use super::*;
use crate::analysis::ownership::{PlaceSteps, Projection};
use crate::analysis::scalars::Site;
use crate::loader::{ModuleKey, Origin};
use crate::source::Snapshot;
use std::convert::Infallible;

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
            path: PlaceSteps::root(),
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
    static CALLEE: std::sync::OnceLock<crate::loader::DeclarationId> = std::sync::OnceLock::new();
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
                holder: holder.clone(),
                exclusive: false,
            },
            Terminator::Goto(1),
        ),
        fixture.block(
            fixture.call(vec![holder.clone()], Some(result.clone())),
            Terminator::Goto(2),
        ),
        fixture.block(Operation::Export(result.clone()), Terminator::Goto(3)),
        fixture.block(
            Operation::Cleanup(vec![Cleanup::EndStorage(result)]),
            Terminator::Return,
        ),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(tail_owes_nothing(mir.blocks.as_slice(), 1));
    assert!(
        !is_self_tail_call(
            &mir,
            1,
            || Ok::<_, Infallible>(true),
            || vec![holder],
            || &defs
        )
        .unwrap()
    );
    assert!(
        !is_self_tail_call(&mir, 1, || Ok::<_, Infallible>(false), Vec::new, || &defs).unwrap()
    );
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
                into: Some(argument.clone()),
            },
            Terminator::Goto(1),
        ),
        fixture.block(
            fixture.call(vec![argument.clone()], Some(result.clone())),
            Terminator::Goto(2),
        ),
        fixture.block(Operation::Export(result.clone()), Terminator::Goto(3)),
        fixture.block(
            Operation::Cleanup(vec![Cleanup::EndStorage(result)]),
            Terminator::Return,
        ),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[1], |_| true);
    assert!(
        is_self_tail_call(
            &mir,
            1,
            || Ok::<_, Infallible>(true),
            || vec![argument],
            || &defs
        )
        .unwrap()
    );
}

#[test]
fn a_parameter_root_written_by_an_unlisted_producer_is_not_a_tail_call() {
    let fixture = Fixture::new();
    let parameter = fixture.place(1);
    let input = fixture.place(2);
    let blocks = vec![fixture.block(
        Operation::CallRetaining {
            callee: &fixture.callee,
            destination: super::super::RetainedPlace::Local(parameter.clone()),
            input,
        },
        Terminator::Return,
    )];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[1], |_| true);
    assert!(tail_arguments_borrow(&[parameter], &defs));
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
                holder: holder.clone(),
                exclusive: false,
            },
            Terminator::Goto(1),
        ),
        fixture.block(
            Operation::Copy {
                from: holder,
                into: Some(argument.clone()),
            },
            Terminator::Goto(2),
        ),
        fixture.block(Operation::None, Terminator::Return),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(tail_arguments_borrow(&[argument], &defs));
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
                holder: holder.clone(),
                exclusive: false,
            },
            Terminator::Goto(1),
        ),
        fixture.block(
            Operation::Reborrow {
                parent: holder,
                holder: reborrowed.clone(),
                exclusive: false,
            },
            Terminator::Goto(1),
        ),
        fixture.block(
            Operation::Copy {
                from: reborrowed,
                into: Some(argument.clone()),
            },
            Terminator::Goto(1),
        ),
        fixture.block(Operation::None, Terminator::Return),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(tail_arguments_borrow(&[argument], &defs));
}

#[test]
fn a_producer_that_is_not_a_borrow_is_not_a_tail_call() {
    let fixture = Fixture::new();
    let descriptor = fixture.place(1);
    let argument = fixture.place(2);
    let blocks = vec![fixture.block(
        Operation::CopyReferent {
            from: descriptor,
            into: argument.clone(),
        },
        Terminator::Return,
    )];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(tail_arguments_borrow(&[argument], &defs));
}

#[test]
fn a_static_literal_borrow_is_eligible() {
    let fixture = Fixture::new();
    let argument = fixture.place(1);
    let blocks = vec![fixture.block(
        Operation::BorrowStatic {
            holder: argument.clone(),
            literal: argument.root,
        },
        Terminator::Return,
    )];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(!tail_arguments_borrow(&[argument], &defs));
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
                into: Some(argument.clone()),
            },
            Terminator::Return,
        ),
        fixture.block(Operation::None, Terminator::Return),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[1], |_| true);
    assert!(!tail_arguments_borrow(&[argument], &defs));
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
                holder: holder.clone(),
                exclusive: true,
            },
            Terminator::Goto(1),
        ),
        fixture.block(
            Operation::Copy {
                from: holder,
                into: Some(argument.clone()),
            },
            Terminator::Goto(1),
        ),
        fixture.block(Operation::None, Terminator::Return),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[1], |_| true);
    assert!(!tail_arguments_borrow(&[argument], &defs));
}

#[test]
fn a_copy_or_move_of_the_call_s_own_result_is_accepted() {
    let fixture = Fixture::new();
    let result = fixture.place(1);
    let held = fixture.place(2);
    let moved = fixture.place(3);
    let blocks = vec![
        fixture.block(
            fixture.call(vec![], Some(result.clone())),
            Terminator::Goto(1),
        ),
        fixture.block(
            Operation::Copy {
                from: result,
                into: Some(held.clone()),
            },
            Terminator::Goto(2),
        ),
        fixture.block(
            Operation::Move {
                from: held,
                into: Some(moved),
            },
            Terminator::Goto(3),
        ),
        fixture.block(Operation::None, Terminator::Return),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(tail_owes_nothing(mir.blocks.as_slice(), 0));
    assert!(is_self_tail_call(&mir, 0, || Ok::<_, Infallible>(true), Vec::new, || &defs).unwrap());
}

#[test]
fn a_copy_of_another_place_after_the_call_is_refused() {
    let fixture = Fixture::new();
    let result = fixture.place(1);
    let other = fixture.place(2);
    let destination = fixture.place(3);
    let blocks = vec![
        fixture.block(fixture.call(vec![], Some(result)), Terminator::Goto(1)),
        fixture.block(
            Operation::Copy {
                from: other,
                into: Some(destination),
            },
            Terminator::Goto(2),
        ),
        fixture.block(Operation::None, Terminator::Return),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(!tail_owes_nothing(mir.blocks.as_slice(), 0));
    assert!(!is_self_tail_call(&mir, 0, || Ok::<_, Infallible>(true), Vec::new, || &defs).unwrap());
}

#[test]
fn a_move_of_another_place_after_the_call_is_refused() {
    let fixture = Fixture::new();
    let result = fixture.place(1);
    let other = fixture.place(2);
    let destination = fixture.place(3);
    let blocks = vec![
        fixture.block(fixture.call(vec![], Some(result)), Terminator::Goto(1)),
        fixture.block(
            Operation::Move {
                from: other,
                into: Some(destination),
            },
            Terminator::Goto(2),
        ),
        fixture.block(Operation::None, Terminator::Return),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(!tail_owes_nothing(mir.blocks.as_slice(), 0));
    assert!(!is_self_tail_call(&mir, 0, || Ok::<_, Infallible>(true), Vec::new, || &defs).unwrap());
}

#[test]
fn a_call_that_owes_something_asks_neither_the_target_nor_the_arguments() {
    let fixture = Fixture::new();
    let result = fixture.place(1);
    let other = fixture.place(2);
    let destination = fixture.place(3);
    let blocks = vec![
        fixture.block(fixture.call(vec![], Some(result)), Terminator::Goto(1)),
        fixture.block(
            Operation::Copy {
                from: other,
                into: Some(destination),
            },
            Terminator::Goto(2),
        ),
        fixture.block(Operation::None, Terminator::Return),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    let asked_instance = std::cell::Cell::new(0);
    let asked_arguments = std::cell::Cell::new(0);
    assert!(
        !is_self_tail_call(
            &mir,
            0,
            || {
                asked_instance.set(1);
                Ok::<_, Infallible>(true)
            },
            || {
                asked_arguments.set(1);
                Vec::new()
            },
            || &defs
        )
        .unwrap()
    );
    assert_eq!(asked_instance.get(), 0);
    assert_eq!(asked_arguments.get(), 0);
}

#[test]
fn another_instance_asks_no_arguments() {
    let fixture = Fixture::new();
    let result = fixture.place(1);
    let argument = fixture.place(2);
    let blocks = vec![
        fixture.block(
            fixture.call(vec![argument.clone()], Some(result.clone())),
            Terminator::Goto(1),
        ),
        fixture.block(Operation::Export(result.clone()), Terminator::Goto(2)),
        fixture.block(
            Operation::Cleanup(vec![Cleanup::EndStorage(result)]),
            Terminator::Return,
        ),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    let asked_arguments = std::cell::Cell::new(0);
    assert!(
        !is_self_tail_call(
            &mir,
            0,
            || Ok::<_, Infallible>(false),
            || {
                asked_arguments.set(1);
                vec![argument]
            },
            || &defs
        )
        .unwrap()
    );
    assert_eq!(asked_arguments.get(), 0);
}

#[test]
fn a_target_error_comes_out_of_the_rule() {
    let fixture = Fixture::new();
    let result_place = fixture.place(1);
    let other = fixture.place(2);
    let destination = fixture.place(3);
    let owed_mir = fixture.mir(vec![
        fixture.block(
            fixture.call(vec![], Some(result_place.clone())),
            Terminator::Goto(1),
        ),
        fixture.block(
            Operation::Copy {
                from: other,
                into: Some(destination),
            },
            Terminator::Goto(2),
        ),
        fixture.block(Operation::None, Terminator::Return),
    ]);
    let owed_defs = Definitions::collect(&owed_mir, &[], |_| true);
    let asked = std::cell::Cell::new(0);
    let owed_answer = is_self_tail_call(
        &owed_mir,
        0,
        || {
            asked.set(1);
            Err::<bool, String>("a target error".to_owned())
        },
        Vec::new,
        || &owed_defs,
    );
    assert!(matches!(owed_answer, Ok(false)));
    assert_eq!(asked.get(), 0);

    let clean_mir = fixture.mir(vec![
        fixture.block(
            fixture.call(vec![], Some(result_place.clone())),
            Terminator::Goto(1),
        ),
        fixture.block(Operation::Export(result_place.clone()), Terminator::Goto(2)),
        fixture.block(
            Operation::Cleanup(vec![Cleanup::EndStorage(result_place)]),
            Terminator::Return,
        ),
    ]);
    let clean_defs = Definitions::collect(&clean_mir, &[], |_| true);
    let clean_answer = is_self_tail_call(
        &clean_mir,
        0,
        || Err::<bool, String>("a target error".to_owned()),
        Vec::new,
        || &clean_defs,
    );
    assert!(clean_answer.is_err());
}

#[test]
fn an_export_of_another_place_after_the_call_is_refused() {
    let fixture = Fixture::new();
    let result = fixture.place(1);
    let other = fixture.place(2);
    let blocks = vec![
        fixture.block(fixture.call(vec![], Some(result)), Terminator::Goto(1)),
        fixture.block(Operation::Export(other), Terminator::Goto(2)),
        fixture.block(Operation::None, Terminator::Return),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(!tail_owes_nothing(mir.blocks.as_slice(), 0));
    assert!(!is_self_tail_call(&mir, 0, || Ok::<_, Infallible>(true), Vec::new, || &defs).unwrap());
}

#[test]
fn a_call_result_that_can_hold_a_reference_is_not_a_tail_call() {
    let fixture = Fixture::new();
    let argument = fixture.place(1);
    let blocks = vec![fixture.block(
        fixture.call(vec![], Some(argument.clone())),
        Terminator::Return,
    )];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(tail_arguments_borrow(&[argument], &defs));
}

#[test]
fn a_call_result_that_cannot_hold_a_reference_is_eligible() {
    let fixture = Fixture::new();
    let argument = fixture.place(1);
    let blocks = vec![fixture.block(
        fixture.call(vec![], Some(argument.clone())),
        Terminator::Return,
    )];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| false);
    assert!(!tail_arguments_borrow(&[argument], &defs));
}

#[test]
fn the_definitions_index_is_scanned_once_per_function() {
    let fixture = Fixture::new();
    for (chain, arguments, calls) in [(5usize, 1usize, 1usize), (40, 8, 8), (160, 8, 1)] {
        let mut blocks: Vec<Block<'_>> = Vec::new();
        let mut source = fixture.place(1);
        for link in 0..chain {
            let into = fixture.place(2 + link);
            blocks.push(fixture.block(
                Operation::Copy {
                    from: source,
                    into: Some(into.clone()),
                },
                Terminator::Goto(blocks.len() + 1),
            ));
            source = into;
        }
        let result = fixture.place(2 + chain);
        for _ in 0..calls {
            let call_arguments: Vec<Place<'_>> = std::iter::repeat_with(|| source.clone())
                .take(arguments)
                .collect();
            blocks.push(fixture.block(
                fixture.call(call_arguments, Some(result.clone())),
                Terminator::Goto(blocks.len() + 1),
            ));
        }
        blocks.push(fixture.block(Operation::None, Terminator::Return));
        let mir = fixture.mir(blocks);
        let defs = Definitions::collect(&mir, &[1], |_| true);
        assert_eq!(
            defs.scanned_blocks,
            mir.blocks.len(),
            "chain {chain} x{arguments} x{calls}: the index scans each block once"
        );
        let scanned = defs.scanned_blocks;
        for _ in 0..calls {
            assert!(!tail_arguments_borrow(&[source.clone()], &defs));
        }
        assert_eq!(
            defs.scanned_blocks, scanned,
            "chain {chain} x{arguments} x{calls}: answering an argument is a lookup"
        );
    }
}

#[test]
fn a_variant_payload_that_borrows_is_not_a_tail_call() {
    let fixture = Fixture::new();
    let local = fixture.place(1);
    let holder = fixture.place(2);
    let argument = fixture.place(3);
    let blocks = vec![
        fixture.block(
            Operation::Borrow {
                source: local,
                holder: holder.clone(),
                exclusive: false,
            },
            Terminator::Goto(1),
        ),
        fixture.block(
            Operation::ConstructVariant {
                variant: &fixture.callee,
                payload: Some(holder),
                into: argument.clone(),
            },
            Terminator::Return,
        ),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(tail_arguments_borrow(&[argument], &defs));
}

#[test]
fn an_install_of_a_borrow_is_not_a_tail_call() {
    let fixture = Fixture::new();
    let local = fixture.place(1);
    let holder = fixture.place(2);
    let argument = fixture.place(3);
    let blocks = vec![
        fixture.block(
            Operation::Borrow {
                source: local,
                holder: holder.clone(),
                exclusive: false,
            },
            Terminator::Goto(1),
        ),
        fixture.block(
            Operation::Install {
                target: argument.clone(),
                incoming: holder,
            },
            Terminator::Return,
        ),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(tail_arguments_borrow(&[argument], &defs));
}

#[test]
fn an_append_target_stays_eligible() {
    let fixture = Fixture::new();
    let target = fixture.place(1);
    let text = fixture.place(2);
    let argument = fixture.place(3);
    let blocks = vec![
        fixture.block(Operation::AppendText { target, text }, Terminator::Goto(1)),
        fixture.block(
            Operation::Copy {
                from: fixture.place(1),
                into: Some(argument.clone()),
            },
            Terminator::Return,
        ),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(!tail_arguments_borrow(&[argument], &defs));
}

#[test]
fn a_copy_of_a_place_nobody_defines_is_not_a_tail_call() {
    let fixture = Fixture::new();
    let unknown = fixture.place(9);
    let argument = fixture.place(1);
    let blocks = vec![fixture.block(
        Operation::Copy {
            from: unknown.clone(),
            into: Some(argument.clone()),
        },
        Terminator::Return,
    )];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(tail_arguments_borrow(&[unknown], &defs), "the place itself");
    assert!(tail_arguments_borrow(&[argument], &defs), "a copy of it");
}

#[test]
fn a_place_with_no_definition_is_not_a_tail_call() {
    let fixture = Fixture::new();
    let argument = fixture.place(1);
    let blocks = vec![fixture.block(
        fixture.call(vec![argument.clone()], Some(fixture.place(2))),
        Terminator::Return,
    )];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(tail_arguments_borrow(&[argument], &defs));
}

#[test]
fn a_parameter_passed_on_directly_is_eligible() {
    let fixture = Fixture::new();
    let parameter = fixture.place(1);
    let blocks = vec![fixture.block(
        fixture.call(vec![parameter.clone()], Some(fixture.place(2))),
        Terminator::Return,
    )];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[1], |_| true);
    assert!(!tail_arguments_borrow(&[parameter], &defs));
}

#[test]
fn a_taken_variant_payload_from_a_parameter_is_eligible() {
    let fixture = Fixture::new();
    let operand = fixture.place(1);
    let first = fixture.place(2);
    let second = fixture.place(3);
    let blocks = vec![fixture.block(
        Operation::TakeVariantPayload {
            operand,
            variant: &fixture.callee,
            into: vec![(0, first.clone()), (1, second.clone())],
            release: vec![],
        },
        Terminator::Return,
    )];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[1], |_| true);
    assert!(!tail_arguments_borrow(&[first, second], &defs));
}

#[test]
fn a_taken_variant_payload_follows_a_moved_operand() {
    let fixture = Fixture::new();
    let parameter = fixture.place(1);
    let operand = fixture.place(2);
    let payload = fixture.place(3);
    let blocks = vec![
        fixture.block(
            Operation::Move {
                from: parameter,
                into: Some(operand.clone()),
            },
            Terminator::Goto(1),
        ),
        fixture.block(
            Operation::TakeVariantPayload {
                operand,
                variant: &fixture.callee,
                into: vec![(0, payload.clone())],
                release: vec![],
            },
            Terminator::Return,
        ),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[1], |_| true);
    assert!(!tail_arguments_borrow(&[payload], &defs));
}

#[test]
fn a_taken_variant_payload_of_a_borrow_is_not_eligible() {
    let fixture = Fixture::new();
    let local = fixture.place(1);
    let operand = fixture.place(2);
    let payload = fixture.place(3);
    let blocks = vec![
        fixture.block(
            Operation::Borrow {
                source: local,
                holder: operand.clone(),
                exclusive: false,
            },
            Terminator::Goto(1),
        ),
        fixture.block(
            Operation::TakeVariantPayload {
                operand,
                variant: &fixture.callee,
                into: vec![(0, payload.clone())],
                release: vec![],
            },
            Terminator::Return,
        ),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[], |_| true);
    assert!(tail_arguments_borrow(&[payload], &defs));
}

#[test]
fn a_dereference_result_uses_its_read_type() {
    let fixture = Fixture::new();
    let from = fixture.place(1);
    let into = fixture.place(2);
    let blocks = vec![fixture.block(
        Operation::Dereference {
            from,
            path: PlaceSteps::root(),
            into: Some(into.clone()),
        },
        Terminator::Return,
    )];
    let mir = fixture.mir(blocks);
    let holds = Definitions::collect(&mir, &[], |_| true);
    assert!(tail_arguments_borrow(std::slice::from_ref(&into), &holds));
    let plain = Definitions::collect(&mir, &[], |_| false);
    assert!(!tail_arguments_borrow(&[into], &plain));
}

#[test]
fn a_non_root_variant_test_does_not_borrow_its_operand() {
    let fixture = Fixture::new();
    let operand = fixture.place(1);
    let argument = fixture.place(2);
    let path = PlaceSteps::of(vec![Projection::VariantPayload {
        variant: &fixture.callee,
        index: 0,
    }]);
    let blocks = vec![
        fixture.block(
            Operation::TestVariant {
                operand: operand.clone(),
                path,
                success: &fixture.callee,
            },
            Terminator::Goto(1),
        ),
        fixture.block(
            Operation::Copy {
                from: operand,
                into: Some(argument.clone()),
            },
            Terminator::Return,
        ),
    ];
    let mir = fixture.mir(blocks);
    let defs = Definitions::collect(&mir, &[1], |_| true);
    assert!(!tail_arguments_borrow(&[argument], &defs));
}
