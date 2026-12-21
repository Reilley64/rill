use super::*;
use compiler::analysis::ownership::{Cleanup, Mir, Operation, Terminator};

pub(super) struct Form {
    pub(super) text: &'static str,
    pub(super) typed_stats: Triple,
    pub(super) graph: (GraphCompletion, Triple),
    pub(super) roots: &'static [Root],
    pub(super) sequences: &'static [(&'static str, &'static [&'static str])],
}

fn place(place: &Place<'_>) -> String {
    let mut name = text(&place.root);
    match place.projection {
        None => {}
        Some(_) => match place.field() {
            Some(field) => name = format!("{name}.{}", field.name.as_deref().unwrap_or("?")),
            None => panic!("a projection this test does not pin: {place:?}"),
        },
    }
    name
}

fn cleanup(order: &[Cleanup<'_>]) -> String {
    let order: Vec<_> = order
        .iter()
        .map(|obligation| match obligation {
            Cleanup::EndStorage(at) => format!("end {}", place(at)),
            Cleanup::Drop(at) => format!("drop {}", place(at)),
            other => panic!("a cleanup this test does not pin: {other:?}"),
        })
        .collect();
    format!("cleanup [{}]", order.join(", "))
}

fn through_the_yes_edges<'a, 'g>(mir: &'a Mir<'g>) -> Vec<Option<&'a Operation<'g>>> {
    let mut steps = Vec::new();
    let mut pc = mir.entry;
    for _ in 0..mir.blocks.len() {
        let block = &mir.blocks[pc];
        steps.push(Some(&block.operation));
        match block.terminator {
            Terminator::Goto(next) => pc = next,
            Terminator::Branch { yes, .. } | Terminator::BranchOn { yes, .. } => {
                steps.push(None);
                pc = yes;
            }
            Terminator::Return => return steps,
            other => panic!("expected a path of gotos and branches, got {other:?}"),
        }
    }
    panic!("path did not reach a return");
}

fn sequence(module: &loader::Module, mir: &Mir<'_>) -> Vec<String> {
    let mut found = Vec::new();
    for operation in through_the_yes_edges(mir) {
        let Some(operation) = operation else {
            found.push("branch yes".to_owned());
            continue;
        };
        found.push(match operation {
            Operation::None => continue,
            Operation::Initialize(at) => format!("init {}", place(at)),
            Operation::Copy { from, into } => {
                format!("copy {} -> {}", place(from), place(&into.unwrap()))
            }
            Operation::Move { from, into } => {
                format!("move {} -> {}", place(from), place(&into.unwrap()))
            }
            Operation::Borrow {
                source,
                holder,
                exclusive,
            } => format!(
                "borrow{} {} -> {}",
                if *exclusive { " mut" } else { "" },
                place(source),
                place(holder)
            ),
            Operation::Dereference(at) => format!("deref {}", place(at)),
            Operation::CheckedI32Add { left, right, into } => {
                format!("add {} {} -> {}", place(left), place(right), place(into))
            }
            Operation::InstallThrough {
                descriptor,
                incoming,
            } => format!("install {} <- {}", place(descriptor), place(incoming)),
            Operation::Install { target, incoming } => {
                format!("replace {} <- {}", place(target), place(incoming))
            }
            Operation::Call { callee, .. } => {
                let callee = module.declarations.iter().find(|d| &d.id == *callee);
                format!("call {}", callee.unwrap().name.as_deref().unwrap())
            }
            Operation::Export(at) => format!("export {}", place(at)),
            Operation::Cleanup(order) => cleanup(order),
            other => panic!("an operation this test does not pin: {other:?}"),
        });
    }
    found
}

pub(super) fn check(test: &str, form: &Form) {
    installed(test, |request| {
        fs::write(&request.entry, format!("{IMPORTS}\n{}", form.text)).unwrap();
        for test_mode in [false, true] {
            let request = InstalledRequest {
                test_mode,
                ..request.clone()
            };
            let graph = loader::load_installed(request).unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let context = format!("test_mode {test_mode}");
            assert_eq!(typed.completion(), TypedCompletion::Checked, "{context}");
            crate::limit::assert_stats(&typed, statistics(form.typed_stats), &context);
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            check_receipt(&context, &typed, module, form.graph, form.roots);
            let receipt = typed.receipt().unwrap();
            for (name, expected) in form.sequences {
                let declaration = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap();
                let body = lower_body(&receipt, module, &declaration.id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                assert_eq!(
                    sequence(module, body.mir().unwrap()),
                    *expected,
                    "{context}, {name}"
                );
            }
            let checked = form
                .roots
                .iter()
                .filter(|r| matches!(r.want, Want::Checked))
                .count();
            assert_eq!(checked, form.sequences.len(), "{context}");
        }
    });
}

const WITH_TEXT: Form = Form {
    text: r#"
type Named = { first: &mut i32; name: string };
type Named2 = { first: &mut i32; second: &i32; name: string };
function withText(): i32 {
  let mut a = 1i32;
  let mut holder = Named { first: &mut a, name: "x" };
  *holder.first += 1i32;
  return 0i32;
}
function withTextOverlap(): i32 {
  let mut a = 1i32;
  let holder = Named2 { first: &mut a, second: &a, name: "x" };
  return 0i32;
}
"#,
    typed_stats: (440214, 56496, 12),
    graph: (GraphCompletion::SourceRejected, (194373, 5655, 5)),
    roots: &[
        Root {
            name: "withText",
            want: Want::Checked,
            graph: None,
            stats: (3055, 486, 5),
        },
        Root {
            name: "withTextOverlap",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&a"####,
                related: r####"&mut a"####,
            },
            graph: None,
            stats: (2536, 225, 5),
        },
    ],
    sequences: &[(
        "withText",
        &[
            "init a",
            "borrow mut a -> holder.first",
            "init holder.name",
            "init holder",
            "deref holder.first",
            "init 1i32",
            "add *holder.first 1i32 -> *holder.first += 1i32;",
            "install holder.first <- *holder.first += 1i32;",
            "init 0i32",
            "export 0i32",
            "cleanup [drop holder.name, end holder.first, end holder, end a]",
        ],
    )],
};

#[test]
fn with_text_record_pins_its_sequence_and_the_overlap_twin() {
    check(
        "rfc_cases::o07_forms::with_text_record_pins_its_sequence_and_the_overlap_twin",
        &WITH_TEXT,
    );
}

const PARAMETER: Form = Form {
    text: r#"
type Holder = { first: &mut i32; second: &i32 };
function readFirst(h: Holder): i32 { return *h.first; }
function readSecond(h: Holder): i32 { return *h.second; }
function forward(h: Holder): i32 { return readFirst(h); }
function callRead(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let h = Holder { first: &mut a, second: &b };
  return readFirst(h);
}
function readOwnerWhileLive(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let h = Holder { first: &mut a, second: &b };
  let seen = a;
  return readFirst(h);
}
function borrowOwnerWhileLive(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let h = Holder { first: &mut a, second: &b };
  let view = &a;
  return readFirst(h);
}
function writeOwnerWhileLive(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let h = Holder { first: &mut a, second: &b };
  a = 5i32;
  return readFirst(h);
}
"#,
    typed_stats: (449947, 57685, 12),
    graph: (GraphCompletion::SourceRejected, (204287, 7242, 5)),
    roots: &[
        Root {
            name: "readFirst",
            want: Want::Checked,
            graph: None,
            stats: (2557, 236, 3),
        },
        Root {
            name: "readSecond",
            want: Want::Checked,
            graph: None,
            stats: (2558, 236, 3),
        },
        Root {
            name: "forward",
            want: Want::Checked,
            graph: None,
            stats: (5603, 585, 5),
        },
        Root {
            name: "callRead",
            want: Want::Checked,
            graph: None,
            stats: (5987, 771, 5),
        },
        Root {
            name: "readOwnerWhileLive",
            want: Want::Rejected {
                code: "R0201",
                site: r####"a"####,
                related: r####"&mut a"####,
            },
            graph: None,
            stats: (3266, 476, 5),
        },
        Root {
            name: "borrowOwnerWhileLive",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&a"####,
                related: r####"&mut a"####,
            },
            graph: None,
            stats: (3268, 476, 5),
        },
        Root {
            name: "writeOwnerWhileLive",
            want: Want::Rejected {
                code: "R0203",
                site: r####"a = 5i32;"####,
                related: r####"&mut a"####,
            },
            graph: None,
            stats: (3325, 511, 5),
        },
    ],
    sequences: &[
        (
            "readFirst",
            &[
                "deref h: Holder.first",
                "export *h.first",
                "cleanup [end h: Holder.second, end h: Holder.first, end h: Holder]",
            ],
        ),
        (
            "readSecond",
            &[
                "deref h: Holder.second",
                "export *h.second",
                "cleanup [end h: Holder.second, end h: Holder.first, end h: Holder]",
            ],
        ),
        (
            "forward",
            &[
                "move h: Holder -> h",
                "call readFirst",
                "export readFirst(h)",
                "cleanup []",
            ],
        ),
        (
            "callRead",
            &[
                "init a",
                "init b",
                "borrow mut a -> h.first",
                "borrow b -> h.second",
                "init h",
                "move h -> h",
                "call readFirst",
                "export readFirst(h)",
                "cleanup [end b, end a]",
            ],
        ),
    ],
};

#[test]
fn record_parameter_pins_its_sequences_and_the_source_use_twins() {
    check(
        "rfc_cases::o07_forms::record_parameter_pins_its_sequences_and_the_source_use_twins",
        &PARAMETER,
    );
}

const RETURNING: Form = Form {
    text: r#"
type Holder = { first: &mut i32; second: &i32 };
function make(p: &mut i32, q: &i32): Holder { return Holder { first: p, second: q }; }
function useMake(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let h = make(&mut a, &b);
  return 0i32;
}
function makeLocalMut(q: &i32): Holder {
  let mut a = 1i32;
  return Holder { first: &mut a, second: q };
}
function makeLocalBound(q: &i32): Holder {
  let mut a = 1i32;
  let h = Holder { first: &mut a, second: q };
  return h;
}
"#,
    typed_stats: (442376, 56758, 12),
    graph: (GraphCompletion::SourceRejected, (196679, 5842, 5)),
    roots: &[
        Root {
            name: "make",
            want: Want::Checked,
            graph: None,
            stats: (2583, 247, 4),
        },
        Root {
            name: "useMake",
            want: Want::Incomplete {
                blocker: r####"make(&mut a, &b)"####,
            },
            graph: None,
            stats: (2358, 136, 3),
        },
        Root {
            name: "makeLocalMut",
            want: Want::Rejected {
                code: "R0202",
                site: r####"return Holder { first: &mut a, second: q };"####,
                related: r####"a"####,
            },
            graph: None,
            stats: (2577, 252, 5),
        },
        Root {
            name: "makeLocalBound",
            want: Want::Rejected {
                code: "R0202",
                site: r####"return h;"####,
                related: r####"a"####,
            },
            graph: None,
            stats: (3073, 376, 5),
        },
    ],
    sequences: &[(
        "make",
        &[
            "move p: &mut i32 -> Holder { first: p, second: q }.first",
            "copy q: &i32 -> Holder { first: p, second: q }.second",
            "init Holder { first: p, second: q }",
            "export Holder { first: p, second: q }",
            "cleanup [end q: &i32]",
        ],
    )],
};

#[test]
fn returning_function_pins_its_sequence_its_caller_and_the_local_twins() {
    check(
        "rfc_cases::o07_forms::returning_function_pins_its_sequence_its_caller_and_the_local_twins",
        &RETURNING,
    );
}

const NESTED: Form = Form {
    text: r#"
type DeepShared = { top: &&i32 };
type Deep = { top: &mut &mut i32 };
type Holder = { first: &mut i32; second: &i32 };
type Wrap = { inner: Holder; n: i32 };
function refToShared(): i32 {
  let a = 1i32;
  let r = &a;
  let rr = &r;
  let h = DeepShared { top: rr };
  return 0i32;
}
function refToRef(): i32 {
  let mut a = 1i32;
  let mut r = &mut a;
  let rr = &mut r;
  let h = Deep { top: rr };
  return 0i32;
}
function nestedHolder(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let inner = Holder { first: &mut a, second: &b };
  let outer = Wrap { inner: inner, n: 1i32 };
  return 0i32;
}
function nestedLiteral(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let outer = Wrap { inner: Holder { first: &mut a, second: &b }, n: 1i32 };
  return 0i32;
}
"#,
    typed_stats: (446696, 57467, 12),
    graph: (GraphCompletion::Incomplete, (197187, 5398, 5)),
    roots: &[
        Root {
            name: "refToShared",
            want: Want::Incomplete {
                blocker: r####"h"####,
            },
            graph: None,
            stats: (2372, 146, 1),
        },
        Root {
            name: "refToRef",
            want: Want::Incomplete {
                blocker: r####"h"####,
            },
            graph: None,
            stats: (2372, 146, 1),
        },
        Root {
            name: "nestedHolder",
            want: Want::Incomplete {
                blocker: r####"outer"####,
            },
            graph: None,
            stats: (2731, 204, 1),
        },
        Root {
            name: "nestedLiteral",
            want: Want::Incomplete {
                blocker: r####"outer"####,
            },
            graph: None,
            stats: (2368, 142, 1),
        },
    ],
    sequences: &[],
};

#[test]
fn nested_reference_shapes_stay_incomplete() {
    check(
        "rfc_cases::o07_forms::nested_reference_shapes_stay_incomplete",
        &NESTED,
    );
}

#[test]
fn tuple_with_an_exclusive_element_stays_typed_incomplete() {
    installed(
        "rfc_cases::o07_forms::tuple_with_an_exclusive_element_stays_typed_incomplete",
        |request| {
            fs::write(
                &request.entry,
                format!(
                    "{IMPORTS}\n{}",
                    r#"
function tupleForm(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let t = [&mut a, &b];
  return 0i32;
}
"#
                ),
            )
            .unwrap();
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                let graph = loader::load_installed(request).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let module = graph
                    .modules()
                    .iter()
                    .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                    .unwrap();
                check_typed(
                    &format!("test_mode {test_mode}"),
                    &graph,
                    &typed,
                    module,
                    TypedCompletion::Incomplete,
                    &[
                        r####"finding R0100 @ &b"####,
                        r####"pending TypedInput @ [&mut a, &b]"####,
                        r####"pending Storage @ let t = [&mut a, &b];"####,
                    ],
                    (431174, 55050, 12),
                );
            }
        },
    );
}

const MEMBER_REPLACEMENT: Form = Form {
    text: r#"
type Pair = { x: &mut i32; y: &mut i32 };
type Holder = { first: &mut i32; second: &i32 };
function replaceMember(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut c = 3i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  holder.y = &mut c;
  *holder.x += 1i32;
  return 0i32;
}
function replaceNoUse(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut c = 3i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  holder.y = &mut c;
  return 0i32;
}
function sameOwnerAgain(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  holder.y = &mut b;
  *holder.y += 1i32;
  return 0i32;
}
function sharedReplace(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let c = 3i32;
  let mut holder = Holder { first: &mut a, second: &b };
  holder.second = &c;
  *holder.first += 1i32;
  return *holder.second;
}
function overlapThenUse(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  holder.y = &mut a;
  *holder.x += 1i32;
  return 0i32;
}
function localReferent(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  if (true) { let mut c = 3i32; holder.y = &mut c; }
  *holder.y += 1i32;
  return 0i32;
}
"#,
    typed_stats: (453262, 58846, 12),
    graph: (GraphCompletion::SourceRejected, (209638, 8824, 6)),
    roots: &[
        Root {
            name: "replaceMember",
            want: Want::Checked,
            graph: None,
            stats: (3863, 884, 5),
        },
        Root {
            name: "replaceNoUse",
            want: Want::Checked,
            graph: None,
            stats: (3312, 602, 5),
        },
        Root {
            name: "sameOwnerAgain",
            want: Want::Checked,
            graph: None,
            stats: (3719, 805, 5),
        },
        Root {
            name: "sharedReplace",
            want: Want::Checked,
            graph: None,
            stats: (3935, 898, 5),
        },
        Root {
            name: "overlapThenUse",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut a"####,
                related: r####"&mut a"####,
            },
            graph: None,
            stats: (3149, 530, 5),
        },
        Root {
            name: "localReferent",
            want: Want::Rejected {
                code: "R0203",
                site: r####"{ let mut c = 3i32; holder.y = &mut c; }"####,
                related: r####"&mut c"####,
            },
            graph: None,
            stats: (3829, 907, 6),
        },
    ],
    sequences: &[
        (
            "replaceMember",
            &[
                "init a",
                "init b",
                "init c",
                "borrow mut a -> holder.x",
                "borrow mut b -> holder.y",
                "init holder",
                "borrow mut c -> &mut c",
                "replace holder.y <- &mut c",
                "deref holder.x",
                "init 1i32",
                "add *holder.x 1i32 -> *holder.x += 1i32;",
                "install holder.x <- *holder.x += 1i32;",
                "init 0i32",
                "export 0i32",
                "cleanup [end holder.y, end holder.x, end holder, end c, end b, end a]",
            ],
        ),
        (
            "replaceNoUse",
            &[
                "init a",
                "init b",
                "init c",
                "borrow mut a -> holder.x",
                "borrow mut b -> holder.y",
                "init holder",
                "borrow mut c -> &mut c",
                "replace holder.y <- &mut c",
                "init 0i32",
                "export 0i32",
                "cleanup [end holder.y, end holder.x, end holder, end c, end b, end a]",
            ],
        ),
        (
            "sameOwnerAgain",
            &[
                "init a",
                "init b",
                "borrow mut a -> holder.x",
                "borrow mut b -> holder.y",
                "init holder",
                "borrow mut b -> &mut b",
                "replace holder.y <- &mut b",
                "deref holder.y",
                "init 1i32",
                "add *holder.y 1i32 -> *holder.y += 1i32;",
                "install holder.y <- *holder.y += 1i32;",
                "init 0i32",
                "export 0i32",
                "cleanup [end holder.y, end holder.x, end holder, end b, end a]",
            ],
        ),
        (
            "sharedReplace",
            &[
                "init a",
                "init b",
                "init c",
                "borrow mut a -> holder.first",
                "borrow b -> holder.second",
                "init holder",
                "borrow c -> &c",
                "replace holder.second <- &c",
                "deref holder.first",
                "init 1i32",
                "add *holder.first 1i32 -> *holder.first += 1i32;",
                "install holder.first <- *holder.first += 1i32;",
                "deref holder.second",
                "export *holder.second",
                "cleanup [end holder.second, end holder.first, end holder, end c, end b, end a]",
            ],
        ),
    ],
};

const MEMBER_REPLACEMENT_SIBLINGS: Form = Form {
    text: r#"
type Pair = { x: &mut i32; y: &mut i32 };
type Holder = { first: &mut i32; second: &i32 };
function exclusiveOverlap(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  holder.first = &mut a;
  return 0i32;
}
function blockLocalNoUse(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  if (true) { let mut c = 3i32; holder.y = &mut c; }
  return 0i32;
}
function recordUpdateOverlap(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  let next = Pair { ...holder, y: &mut a };
  return 0i32;
}
"#,
    typed_stats: (443181, 57156, 12),
    graph: (GraphCompletion::Incomplete, (198122, 6214, 6)),
    roots: &[
        Root {
            name: "exclusiveOverlap",
            want: Want::Checked,
            graph: None,
            stats: (3018, 452, 5),
        },
        Root {
            name: "blockLocalNoUse",
            want: Want::Checked,
            graph: None,
            stats: (3491, 701, 6),
        },
        Root {
            name: "recordUpdateOverlap",
            want: Want::Incomplete {
                blocker: r####"Pair { ...holder, y: &mut a }"####,
            },
            graph: None,
            stats: (2759, 217, 3),
        },
    ],
    sequences: &[
        (
            "exclusiveOverlap",
            &[
                "init a",
                "init b",
                "borrow mut a -> holder.first",
                "borrow b -> holder.second",
                "init holder",
                "borrow mut a -> &mut a",
                "replace holder.first <- &mut a",
                "init 0i32",
                "export 0i32",
                "cleanup [end holder.second, end holder.first, end holder, end b, end a]",
            ],
        ),
        (
            "blockLocalNoUse",
            &[
                "init a",
                "init b",
                "borrow mut a -> holder.x",
                "borrow mut b -> holder.y",
                "init holder",
                "init true",
                "branch yes",
                "init c",
                "borrow mut c -> &mut c",
                "replace holder.y <- &mut c",
                "cleanup [end c]",
                "init 0i32",
                "export 0i32",
                "cleanup [end holder.y, end holder.x, end holder, end b, end a]",
            ],
        ),
    ],
};

#[test]
fn member_replacement_pins_its_sequence_and_twins() {
    check(
        "rfc_cases::o07_forms::member_replacement_pins_its_sequence_and_twins",
        &MEMBER_REPLACEMENT,
    );
    check(
        "rfc_cases::o07_forms::member_replacement_pins_its_sequence_and_twins",
        &MEMBER_REPLACEMENT_SIBLINGS,
    );
}

#[test]
fn member_replacement_pre_sibling_check_caps_now_give_resource_limit() {
    let test =
        "rfc_cases::o07_forms::member_replacement_pre_sibling_check_caps_now_give_resource_limit";
    super::o07::at_parent_caps(
        test,
        MEMBER_REPLACEMENT.text,
        (204371, 7771, 6),
        &[
            ("replaceMember", (3834, 884, 5)),
            ("replaceNoUse", (3283, 602, 5)),
            ("sameOwnerAgain", (3691, 805, 5)),
            ("sharedReplace", (3906, 898, 5)),
            ("localReferent", (3491, 735, 6)),
        ],
        super::o07::Parent::Exceeds,
    );
    super::o07::at_parent_caps(
        test,
        MEMBER_REPLACEMENT_SIBLINGS.text,
        (192944, 5221, 6),
        &[
            ("exclusiveOverlap", (2990, 452, 5)),
            ("blockLocalNoUse", (3232, 589, 6)),
        ],
        super::o07::Parent::Exceeds,
    );
}

#[test]
fn member_replacement_parent_caps_now_give_resource_limit() {
    super::o07::at_parent_caps(
        "rfc_cases::o07_forms::member_replacement_parent_caps_now_give_resource_limit",
        MEMBER_REPLACEMENT.text,
        (204349, 7769, 6),
        &[
            ("replaceMember", (3832, 884, 5)),
            ("replaceNoUse", (3271, 600, 5)),
            ("sameOwnerAgain", (3689, 805, 5)),
            ("sharedReplace", (3904, 898, 5)),
            ("overlapThenUse", (3120, 530, 5)),
            ("localReferent", (3489, 735, 6)),
        ],
        super::o07::Parent::Exceeds,
    );
}
