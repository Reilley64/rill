use super::output::{programs, startup};
use super::*;
use compiler::analysis::ownership::{Place, analyze_ownership};
use compiler::analysis::{Type, TypeTerm};
use compiler::parser::NodeId;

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
        let report = analyze_ownership(receipt, AnalysisLimits::default())
            .expect_finished("the ownership run finishes");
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

const SITES: &str = r#"
enum Parcel { Text(string), Empty }
type Pair = { name: string; flag: bool; }
type Inner = { text: string; flag: bool; }
type Outer = { child: Inner; sibling: Inner; rest: string; }
function variant(input: Parcel.Text): string { let Parcel.Text(text) = input; return text; }
function tuple(input: [[bool, string], [string, bool], string, string]): [string, bool] {
    let saved = input;
    let [_, child, tail, _] = (saved);
    let after = true;
    return child;
}
function record(incoming: Outer): string {
    let saved = incoming;
    let Outer { child: Inner { flag: _ }, sibling: Inner { text: kept } } = saved;
    let after = true;
    return kept;
}
function copied(input: Pair): string { let saved = input; return saved.name; }
function cursor(xs: List<i32>): void {
    for (let item of xs) { let _: i32 = item; }
}
function joined(input: List<i32>): [i32, i32] {
    let numbers = input;
    let [first, second] = join([() => (&numbers)[0u64], () => (&numbers)[1u64]]);
    dispose(numbers);
    return [first, second];
}
"#;

fn kind(ty: &Type<'_>) -> &'static str {
    match ty.as_ref() {
        TypeTerm::Nominal { .. } => "nominal",
        TypeTerm::Variant { .. } => "variant",
        TypeTerm::Tuple(_) => "tuple",
        TypeTerm::Reference { .. } => "reference",
        TypeTerm::Primitive(ty) => match ty.name() {
            "string" => "string",
            "bool" => "bool",
            "i32" => "i32",
            _ => "primitive",
        },
        _ => "other",
    }
}

fn arrow_bodies<'a, 'g>(mir: &'a Mir<'g>) -> Vec<&'a Mir<'g>> {
    let mut bodies = Vec::new();
    for block in &mir.blocks {
        match &block.operation {
            Operation::ScopedJoin(proof) => {
                bodies.extend(proof.frames.iter().map(|frame| &*frame.body));
            }
            Operation::CallListArrows { slots, .. } => {
                bodies.extend(slots.iter().map(|frame| &*frame.body));
            }
            _ => {}
        }
    }
    bodies
}

fn kinds(mir: &Mir<'_>) -> Vec<&'static str> {
    mir.slot_types().map(|(_, ty)| kind(ty)).collect()
}

#[test]
fn every_slot_ownership_creates_records_a_type() {
    let source = format!("{}\nimport std::routine::join;\n{SITES}", super::IMPORTS);
    programs(
        "slot_types::every_slot_ownership_creates_records_a_type",
        &[&source],
        |_, _, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let body = |name: &str| {
                report
                    .roots()
                    .iter()
                    .find(|root| {
                        String::from_utf8_lossy(root.site().span.bytes())
                            .starts_with(&format!("function {name}("))
                    })
                    .and_then(|root| root.mir())
                    .unwrap_or_else(|| panic!("{name} has no MIR"))
            };
            assert_eq!(
                kinds(body("variant")),
                ["variant", "string", "string", "string", "variant", "string"]
            );
            assert_eq!(
                kinds(body("copied")),
                [
                    "nominal", "string", "bool", "nominal", "string", "bool", "string"
                ]
            );
            assert_eq!(kinds(body("cursor")), ["nominal", "i32", "nominal", "i32"]);
            assert_eq!(
                kinds(body("tuple")),
                [
                    "tuple", "tuple", "bool", "string", "tuple", "string", "bool", "string",
                    "string", "tuple", "tuple", "bool", "string", "tuple", "string", "bool",
                    "string", "string", "tuple", "string", "bool", "string", "bool", "tuple",
                    "string", "bool", "tuple", "tuple", "bool", "string", "tuple", "string",
                    "bool", "string", "string"
                ]
            );
            assert_eq!(
                kinds(body("record")),
                [
                    "nominal", "nominal", "string", "bool", "nominal", "string", "bool", "string",
                    "nominal", "nominal", "string", "bool", "nominal", "string", "bool", "string",
                    "string", "bool", "string", "nominal", "nominal", "string", "bool", "nominal",
                    "string", "bool", "string"
                ]
            );
            assert_eq!(
                kinds(body("joined")),
                [
                    "nominal",
                    "nominal",
                    "i32",
                    "i32",
                    "tuple",
                    "i32",
                    "i32",
                    "primitive",
                    "tuple",
                    "i32",
                    "i32",
                    "other",
                    "reference",
                    "other",
                    "reference"
                ]
            );
            let bodies = arrow_bodies(body("joined"));
            assert_eq!(bodies.len(), 2);
            for body in bodies {
                assert_eq!(kinds(body), ["reference", "i32", "nominal"]);
            }
        },
    );
}

fn shapes(mir: &Mir<'_>, node: NodeId) -> Vec<&'static str> {
    mir.slot_types()
        .filter(|(at, _)| *at == node)
        .map(|(_, ty)| match ty.as_ref() {
            TypeTerm::Nominal { .. } => "record",
            TypeTerm::Primitive(ty) if ty.name() == "string" => "string",
            TypeTerm::Primitive(ty) if ty.name() == "bool" => "bool",
            _ => "other",
        })
        .collect()
}

#[test]
fn a_node_with_several_slots_reads_the_root_type_and_each_member_its_own() {
    let source = format!("{}\nimport std::routine::join;\n{SITES}", super::IMPORTS);
    programs(
        "slot_types::a_node_with_several_slots_reads_the_root_type_and_each_member_its_own",
        &[&source],
        |_, _, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = report
                .roots()
                .iter()
                .find(|root| {
                    String::from_utf8_lossy(root.site().span.bytes())
                        .starts_with("function record(")
                })
                .unwrap();
            assert_eq!(root.completion(), Completion::Checked);
            let mir = root.mir().unwrap();
            let Some(Operation::Move {
                from,
                into: Some(into),
            }) = mir
                .blocks
                .iter()
                .map(|block| &block.operation)
                .find(|operation| matches!(operation, Operation::Move { into: Some(_), .. }))
            else {
                panic!("the move of the record into `saved`")
            };
            let region = [
                "record", "record", "string", "bool", "record", "string", "bool", "string",
            ];
            for place in [from, into] {
                assert_eq!(shapes(mir, place.root.node), region);
                assert_eq!(mir.slot_type(place.root.node).map(kind), Some("nominal"));
            }
            assert_eq!(mir.slot_type(from.root.node), mir.slot_type(into.root.node));
        },
    );
}
