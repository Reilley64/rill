use super::output::{programs, startup};
use super::*;
use compiler::analysis::ownership::{CallArguments, INLINE_ARGUMENTS, Place, analyze_ownership};

const HEAD: &str = "import std::log;
import std::collection::get as at;
import std::string::append;
import std::option::Option;
let arguments = [\"Ada\", \"Lin\"];
";
const SELECT: &str = "  Option.Some(given) => given,
  Option.None => &\"world\",
};
log(name);
";

fn text(place: &Place<'_>) -> String {
    String::from_utf8_lossy(place.root.span.bytes()).into_owned()
}

fn lookup_call<'a, 'g>(mir: &'a Mir<'g>) -> (&'a [Place<'g>], &'a Place<'g>, Vec<&'a Place<'g>>) {
    let blocks = straight_blocks(mir, mir.entry);
    let at = blocks
        .iter()
        .position(|block| matches!(&block.operation, Operation::Call { arguments, .. } if arguments.len() == 2))
        .expect("the lookup call");
    let Operation::Call {
        arguments,
        into: Some(into),
        ..
    } = &blocks[at].operation
    else {
        panic!("the lookup call has no result place");
    };
    let readers = blocks[at + 1..]
        .iter()
        .filter_map(|block| match &block.operation {
            Operation::TestVariant { operand, .. }
            | Operation::TakeOptionPayload { operand, .. }
            | Operation::Copy { from: operand, .. } => Some(operand),
            _ => None,
        })
        .collect();
    (arguments, into, readers)
}

fn check(test: &str, body: &str, result: &str, first_reader: &str) {
    let source = format!("{}\n{HEAD}{body}", super::IMPORTS);
    programs(test, &[&source], |_, _, receipt| {
        let report = analyze_ownership(receipt, AnalysisLimits::default());
        let root = startup(&report);
        assert_eq!(root.completion(), Completion::Checked);
        let (arguments, into, readers) = lookup_call(root.mir().unwrap());
        assert_eq!(
            arguments.iter().map(text).collect::<Vec<_>>(),
            ["&arguments", "1u64"]
        );
        assert_eq!(text(into), result);
        assert_eq!(text(readers[0]), first_reader);
        assert_eq!(into.root.node, readers[0].root.node);
    });
}

#[test]
fn a_call_in_a_match_scrutinee_writes_the_place_the_test_reads() {
    check(
        "call_places::a_call_in_a_match_scrutinee_writes_the_place_the_test_reads",
        &format!("let name = match (at(&arguments, 1u64)) {{\n{SELECT}"),
        "at(&arguments, 1u64)",
        "at(&arguments, 1u64)",
    );
}

#[test]
fn a_call_in_a_grouped_match_scrutinee_writes_the_place_the_test_reads() {
    check(
        "call_places::a_call_in_a_grouped_match_scrutinee_writes_the_place_the_test_reads",
        &format!("let name = match ((at(&arguments, 1u64))) {{\n{SELECT}"),
        "(at(&arguments, 1u64))",
        "(at(&arguments, 1u64))",
    );
}

#[test]
fn a_let_bound_call_writes_the_place_the_later_copy_reads() {
    check(
        "call_places::a_let_bound_call_writes_the_place_the_later_copy_reads",
        &format!("let found = at(&arguments, 1u64);\nlet name = match (found) {{\n{SELECT}"),
        "found",
        "found",
    );
}

#[test]
fn a_call_with_more_than_four_arguments_publishes_every_argument_place() {
    let source = format!(
        "{}\nfunction total(a: i32, b: i32, c: i32, d: i32, e: i32): i32 {{ return a; }}\nlet sum = total(1i32, 2i32, 3i32, 4i32, 5i32);\n",
        super::IMPORTS
    );
    programs(
        "call_places::a_call_with_more_than_four_arguments_publishes_every_argument_place",
        &[&source],
        |_, _, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default());
            let root = startup(&report);
            assert_eq!(root.completion(), Completion::Checked);
            let mir = root.mir().unwrap();
            let arguments = straight_blocks(mir, mir.entry)
                .into_iter()
                .find_map(|block| match &block.operation {
                    Operation::Call { arguments, .. } if arguments.len() == 5 => Some(arguments),
                    _ => None,
                })
                .expect("the five-argument call");
            assert_eq!(
                arguments.iter().map(text).collect::<Vec<_>>(),
                ["1i32", "2i32", "3i32", "4i32", "5i32"]
            );
        },
    );
}

#[test]
fn a_call_holds_its_arguments_inline_up_to_the_inline_limit_and_in_a_vector_past_it() {
    for (count, inline) in [(INLINE_ARGUMENTS, true), (INLINE_ARGUMENTS + 1, false)] {
        let parameters = (0..count)
            .map(|index| format!("p{index}: i32"))
            .collect::<Vec<_>>()
            .join(", ");
        let values = (0..count)
            .map(|index| format!("{index}i32"))
            .collect::<Vec<_>>()
            .join(", ");
        let source = format!(
            "{}\nfunction total({parameters}): i32 {{ return p0; }}\nlet sum = total({values});\n",
            super::IMPORTS
        );
        programs(
            "call_places::a_call_holds_its_arguments_inline_up_to_the_inline_limit_and_in_a_vector_past_it",
            &[&source],
            |_, _, receipt| {
                let report = analyze_ownership(receipt, AnalysisLimits::default());
                let root = startup(&report);
                assert_eq!(root.completion(), Completion::Checked);
                let mir = root.mir().unwrap();
                let arguments = straight_blocks(mir, mir.entry)
                    .into_iter()
                    .find_map(|block| match &block.operation {
                        Operation::Call { arguments, .. } if arguments.len() == count => {
                            Some(arguments)
                        }
                        _ => None,
                    })
                    .expect("the call");
                assert_eq!(
                    matches!(arguments, CallArguments::Inline { .. }),
                    inline,
                    "{count} arguments"
                );
                assert_eq!(
                    arguments.iter().map(text).collect::<Vec<_>>(),
                    (0..count)
                        .map(|index| format!("{index}i32"))
                        .collect::<Vec<_>>()
                );
            },
        );
    }
}
