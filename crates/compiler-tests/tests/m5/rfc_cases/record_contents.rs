use super::o12::{Case, check_cases};
use super::*;
use compiler::analysis::ownership::RetainedPlace;

const READS: &str = r####"
type Point = { x: i32; y: i32 };
function viaParam(view: &Point): i32 { return view.x; }
function second(view: &Point): i32 { return view.y; }
function bound(view: &Point): i32 { let n = view.x; return n; }
function grouped(view: &Point): i32 { return (view).x; }
function looped(view: &Point): i32 { while (true) { return view.x; } return 0i32; }
function named(): i32 {
  let first = Point { x: 1, y: 2 };
  let view = &first;
  return view.x;
}
function late(): i32 {
  let first = Point { x: 1, y: 2 };
  let view = &first;
  let moved = first;
  return view.x;
}
"####;

#[test]
fn record_view_reads_check() {
    installed(
        "rfc_cases::record_contents::record_view_reads_check",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: READS,
                        typed_stats: (447264, 57014, 12),
                        graph: (GraphCompletion::Incomplete, (198293, 6121, 5)),
                        roots: &[
                            checked("viaParam", (2120, 137, 3)),
                            checked("second", (2120, 137, 3)),
                            checked("bound", (2234, 193, 3)),
                            checked("grouped", (2120, 137, 3)),
                            checked("looped", (2184, 171, 5)),
                            checked("named", (2725, 312, 4)),
                            checked("late", (3266, 460, 4)),
                        ],
                    }
                }],
            );
        },
    );
}

const READ_SIBLINGS: &str = r####"
type Point = { x: i32; y: i32 };
function exclusive(view: &mut Point): i32 { return view.x; }
function sum(view: &Point): i32 { return view.x + view.y; }
function compared(view: &Point): bool { return view.x == 1i32; }
function copied(view: &Point): Point { return *view; }
"####;

const NAMED_READS: &str = r####"
type Named = { name: string; id: i32 };
function text(view: &Named): string { return view.name; }
function id(view: &Named): i32 { return view.id; }
"####;

#[test]
fn unsupported_record_reads_pin_current_caps_and_blockers() {
    installed(
        "rfc_cases::record_contents::unsupported_record_reads_pin_current_caps_and_blockers",
        |request| {
            check_cases(
                &request,
                &[
                    const {
                        Case {
                            text: READ_SIBLINGS,
                            typed_stats: (441493, 56327, 12),
                            graph: (GraphCompletion::Incomplete, (193191, 5122, 5)),
                            roots: &[
                                incomplete("exclusive", "view.x", (1933, 45, 3)),
                                incomplete("sum", "view.x + view.y", (1932, 45, 3)),
                                incomplete("compared", "view.x == 1i32", (1932, 45, 3)),
                                incomplete("copied", "*view", (2288, 104, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NAMED_READS,
                            typed_stats: (437569, 55973, 12),
                            graph: (GraphCompletion::SourceRejected, (191510, 5102, 5)),
                            roots: &[
                                Root {
                                    name: "text",
                                    want: Want::Rejected {
                                        code: "R0501",
                                        site: "view.name",
                                        related: "view: &Named",
                                    },
                                    graph: None,
                                    stats: (1942, 55, 3),
                                },
                                checked("id", (2010, 82, 3)),
                            ],
                        }
                    },
                ],
            );
        },
    );
}

pub(super) const fn checked(name: &'static str, stats: Triple) -> Root {
    Root {
        name,
        want: Want::Checked,
        graph: None,
        stats,
    }
}

pub(super) const fn incomplete(name: &'static str, blocker: &'static str, stats: Triple) -> Root {
    Root {
        name,
        want: Want::Incomplete { blocker },
        graph: None,
        stats,
    }
}

pub(super) const fn rejected(
    name: &'static str,
    code: &'static str,
    site: &'static str,
    related: &'static str,
    stats: Triple,
) -> Root {
    Root {
        name,
        want: Want::Rejected {
            code,
            site,
            related,
        },
        graph: None,
        stats,
    }
}

const FORMS: &str = r####"
type Point = { x: i32; y: i32 };
function remember(slot: &mut &Point, source: &Point): void {
  *slot = source;
}
function grouped(): i32 {
  let first = Point { x: 1, y: 2 };
  let second = Point { x: 9, y: 10 };
  let mut view = &first;
  remember((&mut view), &second);
  return view.x;
}
function looped(): i32 {
  let first = Point { x: 1, y: 2 };
  let second = Point { x: 9, y: 10 };
  let mut view = &first;
  while (true) {
    remember(&mut view, &second);
    return view.x;
  }
  return 0i32;
}
function other(): i32 {
  let first = Point { x: 1, y: 2 };
  let second = Point { x: 9, y: 10 };
  let mut view = &first;
  remember(&mut view, &second);
  return view.y;
}
function groupedRead(): i32 {
  let first = Point { x: 1, y: 2 };
  let second = Point { x: 9, y: 10 };
  let mut view = &first;
  remember(&mut view, &second);
  return (view).x;
}
function early(): i32 {
  let first = Point { x: 1, y: 2 };
  let mut view = &first;
  if (true) {
    let second = Point { x: 9, y: 10 };
    remember(&mut view, &second);
  }
  return view.x;
}
function constantDead(): i32 {
  let first = Point { x: 1, y: 2 };
  let mut view = &first;
  if (false) {
    let second = Point { x: 9, y: 10 };
    remember(&mut view, &second);
  }
  return view.x;
}
function unread(): void {
  let first = Point { x: 1, y: 2 };
  let mut view = &first;
  if (true) {
    let second = Point { x: 9, y: 10 };
    remember(&mut view, &second);
  }
}
function released(): i32 {
  let first = Point { x: 1, y: 2 };
  let second = Point { x: 9, y: 10 };
  let mut view = &first;
  remember(&mut view, &second);
  let n = view.x;
  return n;
}
"####;

#[test]
fn stored_source_loans_reach_the_caller_view() {
    installed(
        "rfc_cases::record_contents::stored_source_loans_reach_the_caller_view",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: FORMS,
                        typed_stats: (461986, 60022, 12),
                        graph: (GraphCompletion::SourceRejected, (220536, 11145, 8)),
                        roots: &[
                            checked("remember", (2558, 339, 3)),
                            checked("grouped", (6658, 1199, 7)),
                            checked("looped", (6797, 1278, 8)),
                            checked("other", (6653, 1199, 6)),
                            checked("groupedRead", (6653, 1199, 6)),
                            rejected(
                                "early",
                                "R0203",
                                r####"{\n    let second = Point { x: 9, y: 10 };\n    remember(&mut view, &second);\n  }"####,
                                "&second",
                                (4282, 1018, 8),
                            ),
                            rejected(
                                "constantDead",
                                "R0203",
                                r####"{\n    let second = Point { x: 9, y: 10 };\n    remember(&mut view, &second);\n  }"####,
                                "&second",
                                (4282, 1018, 8),
                            ),
                            checked("unread", (6688, 1236, 8)),
                            checked("released", (6788, 1271, 6)),
                        ],
                    }
                }],
            );
        },
    );
}

const POISON: &str = r####"
type Point = { x: i32; y: i32 };
function remember(slot: &mut &Point, source: &Point): void {
  *slot = source;
}
function poison(slot: &mut &Point): void {
  let local = Point { x: 1, y: 2 };
  *slot = &local;
}
function forward(slot: &mut &Point, source: &Point): void {
  remember(slot, source);
}
function forwardLocal(slot: &mut &Point): void {
  let local = Point { x: 1, y: 2 };
  remember(slot, &local);
}
function keep(slot: &mut &Point): void {
  let local = Point { x: 1, y: 2 };
  let view = &local;
}
function twice(slot: &mut &Point, a: &Point, b: &Point): void {
  *slot = a;
  *slot = b;
}
"####;

#[test]
fn callee_stores_of_locals_escape_and_of_parameters_do_not() {
    installed(
        "rfc_cases::record_contents::callee_stores_of_locals_escape_and_of_parameters_do_not",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: POISON,
                        typed_stats: (446307, 57192, 12),
                        graph: (GraphCompletion::SourceRejected, (199798, 6468, 6)),
                        roots: &[
                            checked("remember", (2300, 210, 3)),
                            rejected(
                                "poison",
                                "R0202",
                                "*slot = &local;",
                                "&local",
                                (2759, 331, 4),
                            ),
                            checked("forward", (4700, 460, 5)),
                            rejected(
                                "forwardLocal",
                                "R0202",
                                "remember(slot, &local)",
                                "&local",
                                (2951, 420, 6),
                            ),
                            checked("keep", (2835, 360, 4)),
                            checked("twice", (2493, 295, 3)),
                        ],
                    }
                }],
            );
        },
    );
}

const EMPTY_BODY: &str = r####"
type Point = { x: i32; y: i32 };
function remember(slot: &mut &Point, source: &Point): void { }
function selected(): i32 {
  let first = Point { x: 1, y: 2 };
  let second = Point { x: 9, y: 10 };
  let mut view = &first;
  remember(&mut view, &second);
  return view.x;
}
function early(): i32 {
  let first = Point { x: 1, y: 2 };
  let mut view = &first;
  if (true) {
    let second = Point { x: 9, y: 10 };
    remember(&mut view, &second);
  }
  return view.x;
}
"####;

const FAMILY: &str = r####"
type Point = { x: i32; y: i32 };
function remember<D, S>(slot: D, source: S): void;
implement remember(slot: &mut &Point, source: &Point): void { while (true) {} }
function selected(): i32 {
  let first = Point { x: 1, y: 2 };
  let second = Point { x: 9, y: 10 };
  let mut view = &first;
  remember(&mut view, &second);
  return view.x;
}
"####;

#[test]
fn empty_body_and_family_calls_with_record_contents() {
    installed(
        "rfc_cases::record_contents::empty_body_and_family_calls_with_record_contents",
        |request| {
            check_cases(
                &request,
                &[
                    const {
                        Case {
                            text: EMPTY_BODY,
                            typed_stats: (442132, 56863, 12),
                            graph: (GraphCompletion::SourceRejected, (198160, 6595, 8)),
                            roots: &[
                                checked("remember", (2140, 138, 1)),
                                checked("selected", (5931, 845, 6)),
                                rejected(
                                    "early",
                                    "R0203",
                                    r####"{\n    let second = Point { x: 9, y: 10 };\n    remember(&mut view, &second);\n  }"####,
                                    "&second",
                                    (3974, 864, 8),
                                ),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: FAMILY,
                            typed_stats: (441628, 56883, 12),
                            graph: (GraphCompletion::Incomplete, (194385, 5163, 5)),
                            roots: &[incomplete(
                                "selected",
                                "remember(&mut view, &second)",
                                (2688, 181, 3),
                            )],
                        }
                    },
                ],
            );
            old_caps(
                &request,
                &[
                    (EMPTY_BODY, (328191, 48344, 12)),
                    (FAMILY, (327695, 48334, 12)),
                ],
            );
        },
    );
}

fn old_caps(request: &InstalledRequest, olds: &[(&str, Triple)]) {
    for (text, old) in olds {
        fs::write(&request.entry, format!("{IMPORTS}\n{text}")).unwrap();
        for test_mode in [false, true] {
            let request = InstalledRequest {
                test_mode,
                ..request.clone()
            };
            let graph = loader::load_installed(request).unwrap();
            let (old, _) = limits(statistics(*old));
            let typed = analyze_typed(&graph, old);
            crate::limit::assert_typed_limit(&typed);
        }
    }
}

const UNSUPPORTED: &[Source] = &[
    Source {
        text: r####"
    type Named = { name: string; id: i32 };
    function remember(slot: &mut &Named, source: &Named): void {
      *slot = source;
    }
    function selected(): i32 {
      let first = Named { name: "a", id: 1 };
      let second = Named { name: "b", id: 2 };
      let mut view = &first;
      remember(&mut view, &second);
      return view.id;
    }
    "####,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[
                r####"pending Storage @ *slot = source;"####,
                r####"pending Storage @ &mut view"####,
            ],
            stats: (435307, 55552, 12),
        },
    },
    Source {
        text: r####"
    type Point = { x: i32; y: i32 };
    type Line = { start: Point; id: i32 };
    function remember(slot: &mut &Line, source: &Line): void {
      *slot = source;
    }
    function selected(): i32 {
      let first = Line { start: Point { x: 1, y: 2 }, id: 1 };
      let second = Line { start: Point { x: 3, y: 4 }, id: 2 };
      let mut view = &first;
      remember(&mut view, &second);
      return view.id;
    }
    "####,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[
                r####"pending Storage @ *slot = source;"####,
                r####"pending Storage @ &mut view"####,
            ],
            stats: (437007, 55806, 12),
        },
    },
    Source {
        text: r####"
    enum Shape { Circle, Square }
    function remember(slot: &mut &Shape, source: &Shape): void {
      *slot = source;
    }
    function selected(a: &Shape, b: &Shape): i32 {
      let mut view = a;
      remember(&mut view, b);
      return 1i32;
    }
    "####,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[r####"pending Storage @ *slot = source;"####],
            stats: (434166, 55320, 12),
        },
    },
    Source {
        text: r####"
    type Point = { x: i32; y: i32 };
    function remember(slot: &mut &mut Point, source: &mut Point): void {
      *slot = source;
    }
    function selected(): i32 {
      let mut first = Point { x: 1, y: 2 };
      let mut second = Point { x: 9, y: 10 };
      let mut view = &mut first;
      remember(&mut view, &mut second);
      return view.x;
    }
    "####,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[
                r####"pending Storage @ *slot = source;"####,
                r####"pending Storage @ &mut view"####,
            ],
            stats: (435233, 55550, 12),
        },
    },
    Source {
        text: r####"
    type Box<T> = { value: T };
    function remember(slot: &mut &Box<i32>, source: &Box<i32>): void {
      *slot = source;
    }
    function selected(): i32 {
      let first = Box { value: 1i32 };
      let second = Box { value: 9i32 };
      let mut view = &first;
      remember(&mut view, &second);
      return view.value;
    }
    "####,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[
                r####"pending Storage @ *slot = source;"####,
                r####"pending Storage @ &mut view"####,
            ],
            stats: (435215, 55532, 12),
        },
    },
];

#[test]
fn unsupported_record_contents_stay_incomplete() {
    run(
        "rfc_cases::record_contents::unsupported_record_contents_stay_incomplete",
        UNSUPPORTED,
    );
}

const FORWARD_NAMED: &str = r####"type T = { name: string; id: i32 };
function touch(slot: &mut &T): void { }
function touchTwo(slot: &mut &T, source: &T): void { }
function touchF<D, S>(dst: D, source: S): void;
implement touchF(dst: &mut &T, source: &T): void { while (true) {} }
function touchOne<D>(dst: D): void;
implement touchOne(dst: &mut &T): void { while (true) {} }
function f(slot: &mut &T, s: &T): void { touchTwo(slot, s); }
"####;

const FORWARD_NAMED_PIPE: &str = r####"type T = { name: string; id: i32 };
function touch(slot: &mut &T): void { }
function touchTwo(slot: &mut &T, source: &T): void { }
function touchF<D, S>(dst: D, source: S): void;
implement touchF(dst: &mut &T, source: &T): void { while (true) {} }
function touchOne<D>(dst: D): void;
implement touchOne(dst: &mut &T): void { while (true) {} }
function f(slot: &mut &T, s: &T): void { slot |> touchTwo(s); }
"####;

const FORWARD_NESTED: &str = r####"type Inner = { id: i32 };
type T = { inner: Inner; id: i32 };
function touch(slot: &mut &T): void { }
function touchTwo(slot: &mut &T, source: &T): void { }
function touchF<D, S>(dst: D, source: S): void;
implement touchF(dst: &mut &T, source: &T): void { while (true) {} }
function touchOne<D>(dst: D): void;
implement touchOne(dst: &mut &T): void { while (true) {} }
function f(slot: &mut &T, s: &T): void { touchTwo(slot, s); }
"####;

const FORWARD_ENUM: &str = r####"enum T { A, B }
function touch(slot: &mut &T): void { }
function touchTwo(slot: &mut &T, source: &T): void { }
function touchF<D, S>(dst: D, source: S): void;
implement touchF(dst: &mut &T, source: &T): void { while (true) {} }
function touchOne<D>(dst: D): void;
implement touchOne(dst: &mut &T): void { while (true) {} }
function f(slot: &mut &T, s: &T): void { touchTwo(slot, s); }
"####;

#[test]
fn forwarded_record_slot_roots_keep_their_parent_caps_and_outcomes() {
    installed(
        "rfc_cases::record_contents::forwarded_record_slot_roots_keep_their_parent_caps_and_outcomes",
        |request| {
            check_cases(
                &request,
                &[
                    const {
                        Case {
                            text: FORWARD_NAMED,
                            typed_stats: (444879, 56701, 12),
                            graph: (GraphCompletion::Incomplete, (196020, 5148, 5)),
                            roots: &[
                                checked("touch", (2010, 83, 1)),
                                checked("touchTwo", (2054, 101, 1)),
                                incomplete("f", "slot", (1981, 66, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: FORWARD_NAMED_PIPE,
                            typed_stats: (444888, 56705, 12),
                            graph: (GraphCompletion::Incomplete, (196020, 5145, 5)),
                            roots: &[
                                checked("touch", (2010, 83, 1)),
                                checked("touchTwo", (2054, 101, 1)),
                                incomplete("f", "slot |> touchTwo(s)", (1981, 63, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: FORWARD_NESTED,
                            typed_stats: (445934, 56771, 12),
                            graph: (GraphCompletion::Incomplete, (196086, 5149, 5)),
                            roots: &[
                                checked("touch", (2012, 84, 1)),
                                checked("touchTwo", (2056, 102, 1)),
                                incomplete("f", "slot", (1983, 67, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: FORWARD_ENUM,
                            typed_stats: (444585, 56698, 12),
                            graph: (GraphCompletion::Incomplete, (195896, 5146, 5)),
                            roots: &[
                                checked("touch", (2006, 81, 1)),
                                checked("touchTwo", (2050, 99, 1)),
                                incomplete("f", "slot", (1977, 64, 3)),
                            ],
                        }
                    },
                ],
            );
        },
    );
}

#[test]
fn caller_sequence_of_a_record_retaining_call() {
    installed(
        "rfc_cases::record_contents::caller_sequence_of_a_record_retaining_call",
        |request| {
            for text in [REMEMBER_SELECTED, EMPTY_BODY] {
                fs::write(&request.entry, format!("{IMPORTS}\n{text}")).unwrap();
                for test_mode in [false, true] {
                    let request = InstalledRequest {
                        test_mode,
                        ..request.clone()
                    };
                    let graph = loader::load_installed(request).unwrap();
                    let typed = analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes");
                    let receipt = typed.receipt().unwrap();
                    let module = super::o12::application(&graph);
                    let declaration = module
                        .declarations
                        .iter()
                        .find(|d| {
                            d.id.kind == DeclarationKind::Function
                                && d.name.as_deref() == Some("selected")
                        })
                        .unwrap();
                    let report =
                        lower_body(&receipt, module, &declaration.id, AnalysisLimits::default())
                            .unwrap()
                            .expect_finished("the body lowering finishes");
                    let mir = report.mir().expect("selected checks");
                    let ops: Vec<String> = straight_blocks(mir, mir.entry)
                        .iter()
                        .filter_map(|block| describe(&block.operation))
                        .collect();
                    assert_eq!(ops, EXPECTED_SEQUENCE, "test_mode {test_mode}");
                }
            }
        },
    );
}

const REMEMBER_SELECTED: &str = r####"
type Point = { x: i32; y: i32 };
function remember(slot: &mut &Point, source: &Point): void {
  *slot = source;
}
function selected(): i32 {
  let first = Point { x: 1, y: 2 };
  let second = Point { x: 9, y: 10 };
  let mut view = &first;
  remember(&mut view, &second);
  return view.x;
}
"####;

fn place(place: &compiler::analysis::ownership::Place<'_>) -> String {
    String::from_utf8_lossy(place.root.span.bytes()).into_owned()
}

fn describe(operation: &Operation<'_>) -> Option<String> {
    Some(match operation {
        Operation::None => return None,
        Operation::Initialize(value) => format!("init {}", place(value)),
        Operation::Borrow {
            source,
            holder,
            exclusive,
        } => format!(
            "borrow{} {} -> {}",
            if *exclusive { " exclusive" } else { "" },
            place(source),
            place(holder)
        ),
        Operation::CallRetaining {
            destination: RetainedPlace::Local(destination),
            input,
            ..
        } => format!("retain {} <- {}", place(destination), place(input)),
        Operation::Dereference(value) => format!("read {}", place(value)),
        Operation::Export(value) => format!("export {}", place(value)),
        Operation::Cleanup(actions) => actions
            .iter()
            .map(|action| match action {
                Obligation::EndStorage(value) => format!("end {}", place(value)),
                other => panic!("unexpected cleanup {other:?}"),
            })
            .collect::<Vec<_>>()
            .join("; "),
        other => panic!("unexpected operation {other:?}"),
    })
}
const EXPECTED_SEQUENCE: [&str; 13] = [
    "init first",
    "init first",
    "init first",
    "init second",
    "init second",
    "init second",
    "borrow first -> view",
    "borrow exclusive view -> &mut view",
    "borrow second -> &second",
    "retain view <- &second",
    "read view",
    "export view.x",
    "end view; end second; end second; end second; end first; end first; end first",
];

#[test]
fn record_roots_pre_charge_caps_now_give_resource_limit() {
    installed(
        "rfc_cases::record_contents::record_roots_pre_charge_caps_now_give_resource_limit",
        |request| {
            super::list_contents::old_root_caps(
                &request,
                &[
                    (
                        READS,
                        &[
                            ("viaParam", (2093, 137, 3)),
                            ("second", (2093, 137, 3)),
                            ("bound", (2206, 193, 3)),
                            ("grouped", (2093, 137, 3)),
                            ("looped", (2153, 170, 5)),
                            ("named", (2699, 312, 4)),
                            ("late", (3240, 460, 4)),
                        ],
                        (193340, 5239, 5),
                    ),
                    (NAMED_READS, &[("id", (1983, 82, 3))], (186564, 4221, 5)),
                    (
                        FORMS,
                        &[("constantDead", (3049, 491, 4))],
                        super::list_contents::NO_GRAPH_CAP,
                    ),
                    (FAMILY, &[("selected", (2663, 181, 3))], (189426, 4282, 5)),
                ],
            );
        },
    );
}
