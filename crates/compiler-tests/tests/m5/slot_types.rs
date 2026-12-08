use super::output::{programs, startup};
use super::*;
use compiler::analysis::TypeTerm;
use compiler::analysis::ownership::{Place, analyze_ownership};

const HEAD: &str = "import std::log;
import std::collection::get as at;
import std::option::Option;
let arguments = [\"Ada\", \"Lin\"];
";

fn read_places<'a, 'g>(mir: &'a Mir<'g>) -> Vec<(&'a Place<'g>, &'static str)> {
    let mut places = Vec::new();
    for block in &mir.blocks {
        match &block.operation {
            Operation::Initialize(place) => places.push((place, "initialize")),
            Operation::Export(place) => places.push((place, "export")),
            Operation::Copy { from, into } | Operation::Move { from, into } => {
                places.push((from, "from"));
                places.extend(into.as_ref().map(|into| (into, "into")));
            }
            Operation::Call {
                arguments, into, ..
            } => {
                places.extend(arguments.iter().map(|argument| (argument, "argument")));
                places.extend(into.as_ref().map(|into| (into, "result")));
            }
            Operation::TakeOptionPayload { operand, into } => {
                places.push((operand, "operand"));
                places.push((into, "payload"));
            }
            _ => {}
        }
    }
    places
}

fn is_string(mir: &Mir<'_>, place: &Place<'_>) -> bool {
    matches!(
        mir.slot_type(place.root.node).map(|ty| ty.as_ref()),
        Some(TypeTerm::Primitive(ty)) if ty.name() == "string"
    )
}

fn check(test: &str, source: &str, verify: impl Fn(&Mir<'_>)) {
    let source = format!("{}\n{source}", super::IMPORTS);
    programs(test, &[&source], |_, _, receipt| {
        let report = analyze_ownership(receipt, AnalysisLimits::default());
        let root = startup(&report);
        assert_eq!(root.completion(), Completion::Checked);
        let mir = root.mir().unwrap();
        for (place, role) in read_places(mir) {
            assert!(
                mir.slot_type(place.root.node).is_some(),
                "the {role} place `{}` has no recorded type",
                String::from_utf8_lossy(place.root.span.bytes())
            );
        }
        verify(mir);
    });
}

#[test]
fn a_grouped_binder_and_its_ungrouped_control_record_the_same_type_for_their_place() {
    for binding in [
        "let s = \"kept\";",
        "let (s) = \"kept\";",
        "let ((s)) = \"kept\";",
    ] {
        check(
            "slot_types::a_grouped_binder_and_its_ungrouped_control_record_the_same_type_for_their_place",
            &format!("import std::log;\n{binding}\nlog(&s);\n"),
            |mir| {
                let initialized = read_places(mir)
                    .into_iter()
                    .find(|(_, role)| *role == "initialize")
                    .map(|(place, _)| place)
                    .expect("the binder is initialized");
                assert!(is_string(mir, initialized), "{binding}");
            },
        );
    }
}

#[test]
fn a_match_arm_binder_records_its_payload_type_where_typed_analysis_has_no_binding_fact() {
    check(
        "slot_types::a_match_arm_binder_records_its_payload_type_where_typed_analysis_has_no_binding_fact",
        &format!(
            "{HEAD}let name = match (at(&arguments, 1u64)) {{\n  Option.Some(given) => given,\n  Option.None => &\"world\",\n}};\nlog(name);\n"
        ),
        |mir| {
            let payloads: Vec<_> = read_places(mir)
                .into_iter()
                .filter(|(_, role)| *role == "payload")
                .collect();
            assert!(!payloads.is_empty());
            for (place, _) in payloads {
                assert!(matches!(
                    mir.slot_type(place.root.node).map(|ty| ty.as_ref()),
                    Some(TypeTerm::Reference { mutable: false, .. })
                ));
            }
        },
    );
}

#[test]
fn a_move_or_a_copy_reads_and_writes_places_of_one_recorded_type() {
    check(
        "slot_types::a_move_or_a_copy_reads_and_writes_places_of_one_recorded_type",
        &format!(
            "{HEAD}let name = match (at(&arguments, 1u64)) {{\n  Option.Some(given) => given,\n  Option.None => &\"world\",\n}};\nlog(name);\n"
        ),
        |mir| {
            let mut compared = 0;
            for block in &mir.blocks {
                if let Operation::Copy {
                    from,
                    into: Some(into),
                }
                | Operation::Move {
                    from,
                    into: Some(into),
                } = &block.operation
                {
                    compared += 1;
                    assert_eq!(mir.slot_type(from.root.node), mir.slot_type(into.root.node));
                }
            }
            assert!(compared > 0);
        },
    );
}
