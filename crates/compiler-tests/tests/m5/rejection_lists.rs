use super::*;
use compiler::analysis::compilable::{Blocker, Compilability, ProgramAnalysis};

const SHIFT: &str =
    "type Point = { x: i32; y: i32 };\nfunction shift(point: &mut Point): void { point.x += 1; }\n";

type Found = (Option<&'static str>, &'static str);

struct List {
    name: &'static str,
    program: &'static str,
    found: &'static [Found],
}

const LISTS: &[List] = &[
    List {
        name: "body findings",
        program: "function f(): bool { return 1i32; }\n",
        found: &[(Some("R0100"), "1i32")],
    },
    List {
        name: "annotation findings",
        program: "type B = { x: Missing; };\n",
        found: &[(None, "Missing")],
    },
    List {
        name: "public interface findings",
        program: "type Hidden = { value: bool };\nexport enum Bad { Tag([Hidden,bool]) }\n",
        found: &[(Some("R0401"), "[Hidden,bool]")],
    },
    List {
        name: "Result discards",
        program: "import std::{Result, Err};\nfunction f(): bool { let owed = Err<bool,i32>(1i32); return true; }\n",
        found: &[(Some("R0103"), "return true;")],
    },
    List {
        name: "duplicate members",
        program: "type A = { x: i32; x: i32; };\n",
        found: &[(None, "x: i32")],
    },
    List {
        name: "inline cycles",
        program: "type C = { x: C; };\n",
        found: &[(Some("R0406"), "x: C")],
    },
    List {
        name: "duplicate conversion pairs",
        program: "import std::convert::into;\nimport std::convert::into as from;\ntype Local = {};\nimplement into<Local>(value: bool): Local { return Local {}; }\nimplement from<Local>(value: bool): Local { return Local {}; }\n",
        found: &[(Some("R0310"), "implement from<Local>(value: bool): Local")],
    },
    List {
        name: "protected conversion pairs",
        program: "import std::convert::into;\nimplement into<u8>(value: i32): u8 { return 0u8; }\n",
        found: &[
            (Some("R0311"), "implement into<u8>(value: i32): u8"),
            (Some("R0312"), "implement into<u8>(value: i32): u8"),
        ],
    },
    List {
        name: "conversions outside their endpoints' modules",
        program: "import std::convert::into;\nimplement into<i32>(value: &string): i32 { return 0i32; }\n",
        found: &[(Some("R0312"), "implement into<i32>(value: &string): i32")],
    },
    List {
        name: "ownership overlaps",
        program: "import std::mutex::LockGuard;\nimport std::core::dispose as release;\ntype Payload = { id: i32; }\nimplement release(value: LockGuard<Payload>): void { }\n",
        found: &[(
            Some("R0500"),
            "implement release(value: LockGuard<Payload>): void { }",
        )],
    },
    List {
        name: "collection overlaps",
        program: "import std::collection::List;\nimport std::iter::{OwnedListIter, iterate};\ntype Key = { value: i32 };\nimplement iterate<List<Key>, OwnedListIter<Key>>(source: List<Key>): OwnedListIter<Key> { while (true) {} }\n",
        found: &[(
            Some("R0500"),
            "implement iterate<List<Key>, OwnedListIter<Key>>(source: List<Key>): OwnedListIter<Key> { while (true) {} }",
        )],
    },
    List {
        name: "primitive overlaps",
        program: "import std::core::copy as clone;\nimplement clone(value: &i32): i32 { return *value; }\n",
        found: &[(
            Some("R0500"),
            "implement clone(value: &i32): i32 { return *value; }",
        )],
    },
    List {
        name: "the closed Err constructor",
        program: "import std::result::{Result, Err as Build};\nimport std::error::display;\ntype Local = {};\nimplement display(e: &Local): string { return \"local\"; }\nimplement<T> Build<T, Local>(e: Local): Result<T, Local> { return Build(e); }\n",
        found: &[
            (
                None,
                "implement<T> Build<T, Local>(e: Local): Result<T, Local>",
            ),
            (
                None,
                "implement<T> Build<T, Local>(e: Local): Result<T, Local>",
            ),
        ],
    },
];

#[test]
fn every_list_typed_completion_rejects_on_is_read_by_the_precedence_path() {
    installed(
        "rejection_lists::every_list_typed_completion_rejects_on_is_read_by_the_precedence_path",
        |request| {
            let mut failures = Vec::new();
            for list in LISTS {
                for (shape, program) in [
                    ("alone", list.program.to_owned()),
                    (
                        "beside an unsupported line",
                        format!("{}{SHIFT}", list.program),
                    ),
                ] {
                    fs::write(&request.entry, &program).unwrap();
                    let graph = loader::load_installed(request.clone()).unwrap();
                    let limits = AnalysisLimits::default();
                    let typed = analyze_typed(&graph, limits);
                    assert!(typed.receipt().is_none(), "{} {shape}", list.name);
                    let analysis = ProgramAnalysis::new(&graph, &typed, limits);
                    let found: Vec<_> = match analysis.compilability() {
                        Compilability::Blocked(Blocker::TypedRejected { findings }) => findings
                            .iter()
                            .map(|finding| {
                                (
                                    finding.code,
                                    String::from_utf8(finding.site.span.bytes().to_vec()).unwrap(),
                                )
                            })
                            .collect(),
                        other => {
                            failures.push(format!(
                                "{} {shape}: not a typed rejection: {other:?}",
                                list.name
                            ));
                            continue;
                        }
                    };
                    let wanted: Vec<_> = list
                        .found
                        .iter()
                        .map(|&(code, text)| (code, text.to_owned()))
                        .collect();
                    if found != wanted {
                        failures.push(format!(
                            "{} {shape}: found {found:?}, wanted {wanted:?}",
                            list.name
                        ));
                    }
                }
            }
            assert!(failures.is_empty(), "{}", failures.join("\n"));
        },
    );
}
