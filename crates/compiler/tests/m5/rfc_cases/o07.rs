use super::*;

struct Case {
    text: &'static str,
    typed_stats: Triple,
    graph: (GraphCompletion, Triple),
    roots: &'static [Root],
}

fn check(test: &str, case: &Case) {
    installed(test, |request| {
        fs::write(&request.entry, format!("{IMPORTS}\n{}", case.text)).unwrap();
        for test_mode in [false, true] {
            let request = InstalledRequest {
                test_mode,
                ..request.clone()
            };
            let graph = loader::load_installed(request).unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default());
            let context = format!("test_mode {test_mode}");
            assert_eq!(typed.completion(), TypedCompletion::Checked, "{context}");
            assert_eq!(
                typed.statistics(),
                statistics(case.typed_stats),
                "{context}"
            );
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            check_receipt(&context, &typed, module, case.graph, case.roots);
        }
    });
}

const CONSTRUCTION: Case = Case {
    text: r#"
type Holder = { first: &mut i32; second: &i32 };
type Reversed = { first: &i32; second: &mut i32 };
function overlapConstruct(): i32 {
  let mut value = 1i32;
  let holder = Holder { first: &mut value, second: &value };
  return 0i32;
}
function overlapReversed(): i32 {
  let mut value = 1i32;
  let holder = Reversed { first: &value, second: &mut value };
  return 0i32;
}
"#,
    typed_stats: (437823, 56085, 12),
    graph: (GraphCompletion::SourceRejected, (188531, 4475, 5)),
    roots: &[
        Root {
            name: "overlapConstruct",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&value"####,
                related: r####"&mut value"####,
            },
            graph: None,
            stats: (2472, 203, 5),
        },
        Root {
            name: "overlapReversed",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut value"####,
                related: r####"&value"####,
            },
            graph: None,
            stats: (2472, 203, 5),
        },
    ],
};

#[test]
fn overlapping_construction_rejects_r0201() {
    check(
        "rfc_cases::o07::overlapping_construction_rejects_r0201",
        &CONSTRUCTION,
    );
}

const REPLACEMENT: Case = Case {
    text: r#"
type Pair = { x: &mut i32; y: &mut i32 };
type Holder = { first: &mut i32; second: &i32 };
type Reversed = { first: &i32; second: &mut i32 };
function overlapNoUse(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  holder.y = &mut a;
  return 0i32;
}
function replacesFirst(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  holder.x = &mut b;
  return 0i32;
}
function sharedMember(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  holder.second = &a;
  return 0i32;
}
function sharedFirst(): i32 {
  let b = 2i32;
  let mut a = 1i32;
  let mut holder = Reversed { first: &b, second: &mut a };
  holder.first = &a;
  return 0i32;
}
function looped(flag: bool): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  while (flag) { holder.y = &mut a; }
  return 0i32;
}
"#,
    typed_stats: (448333, 57733, 12),
    graph: (GraphCompletion::SourceRejected, (196887, 5724, 6)),
    roots: &[
        Root {
            name: "overlapNoUse",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut a"####,
                related: r####"&mut a"####,
            },
            graph: None,
            stats: (2839, 385, 5),
        },
        Root {
            name: "replacesFirst",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut b"####,
                related: r####"&mut b"####,
            },
            graph: None,
            stats: (2834, 384, 5),
        },
        Root {
            name: "sharedMember",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&a"####,
                related: r####"&mut a"####,
            },
            graph: None,
            stats: (2839, 385, 5),
        },
        Root {
            name: "sharedFirst",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&a"####,
                related: r####"&mut a"####,
            },
            graph: None,
            stats: (2834, 384, 5),
        },
        Root {
            name: "looped",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut a"####,
                related: r####"&mut a"####,
            },
            graph: None,
            stats: (3085, 514, 6),
        },
    ],
};

#[test]
fn member_replacement_overlap_without_later_use() {
    check(
        "rfc_cases::o07::member_replacement_overlap_without_later_use",
        &REPLACEMENT,
    );
}

#[test]
fn member_replacement_overlap_gives_r0201_at_its_parent_caps() {
    at_parent_caps(
        "rfc_cases::o07::member_replacement_overlap_gives_r0201_at_its_parent_caps",
        REPLACEMENT.text,
        (201866, 6418, 6),
        &[
            ("overlapNoUse", (3061, 491, 5)),
            ("replacesFirst", (3056, 490, 5)),
            ("sharedMember", (3061, 491, 5)),
            ("sharedFirst", (3056, 490, 5)),
            ("looped", (3679, 789, 6)),
        ],
        Parent::Rejects("R0201"),
    );
}

const REBORROW: Case = Case {
    text: r#"
type Pair = { x: &mut i32; y: &mut i32 };
type Holder = { first: &mut i32; second: &i32 };
function same(r: &mut i32): &mut i32 { return r; }
function peek(r: &mut i32): i32 { return *r; }
function reborrowDirect(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  holder.y = &mut *holder.x;
  return 0i32;
}
function reborrowThenWrite(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  holder.y = &mut *holder.x;
  *holder.y += 1i32;
  return 0i32;
}
function reborrowLocal(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  let r = &mut *holder.x;
  holder.y = r;
  return 0i32;
}
function reborrowCall(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  holder.y = same(&mut *holder.x);
  return 0i32;
}
function reborrowParam(h: Pair): i32 {
  let mut k = h;
  k.y = &mut *k.x;
  return 0i32;
}
function reborrowShared(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  holder.second = &*holder.first;
  return 0i32;
}
function siblingReplacedAfter(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  let mut c = 3i32;
  holder.y = &mut *holder.x;
  holder.x = &mut c;
  *holder.x += 1i32;
  *holder.y += 1i32;
  return 0i32;
}
function reborrowKept(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  let r = &mut *holder.x;
  return 0i32;
}
function reborrowRead(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  let r = &mut *holder.x;
  return *r;
}
function reborrowPassed(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  return peek(&mut *holder.x);
}
function reborrowSharedKept(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  let r = &*holder.first;
  return *r;
}
"#,
    typed_stats: (469219, 60745, 12),
    graph: (GraphCompletion::SourceRejected, (215082, 8614, 6)),
    roots: &[
        Root {
            name: "reborrowDirect",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = &mut *holder.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
            stats: (3241, 577, 5),
        },
        Root {
            name: "reborrowThenWrite",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = &mut *holder.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
            stats: (3457, 684, 5),
        },
        Root {
            name: "reborrowLocal",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = r;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
            stats: (3354, 625, 5),
        },
        Root {
            name: "reborrowCall",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = same(&mut *holder.x);"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
            stats: (3336, 629, 6),
        },
        Root {
            name: "reborrowParam",
            want: Want::Rejected {
                code: "R0201",
                site: r####"k.y = &mut *k.x;"####,
                related: r####"&mut *k.x"####,
            },
            graph: None,
            stats: (3401, 545, 4),
        },
        Root {
            name: "reborrowShared",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.second = &*holder.first;"####,
                related: r####"&*holder.first"####,
            },
            graph: None,
            stats: (3241, 577, 5),
        },
        Root {
            name: "siblingReplacedAfter",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = &mut *holder.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
            stats: (3910, 908, 5),
        },
        Root {
            name: "reborrowKept",
            want: Want::Checked,
            graph: None,
            stats: (3328, 611, 5),
        },
        Root {
            name: "reborrowRead",
            want: Want::Checked,
            graph: None,
            stats: (3343, 613, 5),
        },
        Root {
            name: "reborrowPassed",
            want: Want::Checked,
            graph: None,
            stats: (5814, 933, 6),
        },
        Root {
            name: "reborrowSharedKept",
            want: Want::Checked,
            graph: None,
            stats: (3344, 613, 5),
        },
    ],
};

#[test]
fn member_replacement_through_a_sibling_reborrow_rejects_r0201() {
    check(
        "rfc_cases::o07::member_replacement_through_a_sibling_reborrow_rejects_r0201",
        &REBORROW,
    );
}

const REBORROW_TAKE: Case = Case {
    text: r#"
type Pair = { x: &mut i32; y: &mut i32 };
function take(h: Pair): i32 { return 0i32; }
function takeAfterReborrow(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  holder.y = &mut *holder.x;
  return take(holder);
}
"#,
    typed_stats: (436991, 55991, 12),
    graph: (GraphCompletion::SourceRejected, (189242, 4708, 5)),
    roots: &[
        Root {
            name: "take",
            want: Want::Checked,
            graph: None,
            stats: (2397, 168, 3),
        },
        Root {
            name: "takeAfterReborrow",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = &mut *holder.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
            stats: (3265, 472, 5),
        },
    ],
};

#[test]
fn a_record_holding_a_sibling_reborrow_rejects_at_the_replacement_before_it_is_taken() {
    check(
        "rfc_cases::o07::a_record_holding_a_sibling_reborrow_rejects_at_the_replacement_before_it_is_taken",
        &REBORROW_TAKE,
    );
}

// ri-qlh.12
const OVER_REJECTION: Case = Case {
    text: r#"
type Pair = { x: &mut i32; y: &mut i32 };
type Holder = { first: &mut i32; second: &i32 };
function storeFromBuilt(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut c = 3i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  let other = Pair { x: &mut c, y: &mut *holder.x };
  holder.y = other.x;
  return 0i32;
}
function storeFromBuiltThenWrite(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut c = 3i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  let other = Pair { x: &mut c, y: &mut *holder.x };
  holder.y = other.x;
  *holder.y += 1i32;
  return 0i32;
}
function storeFromSetMember(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut c = 3i32;
  let mut d = 4i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  let mut other = Pair { x: &mut c, y: &mut d };
  other.y = &mut *holder.x;
  holder.y = other.x;
  return 0i32;
}
function storeReborrowOfRead(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut c = 3i32;
  let mut d = 4i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  let mut other = Pair { x: &mut c, y: &mut d };
  other.y = &mut *holder.x;
  holder.y = &mut *other.x;
  return 0i32;
}
function storeReborrowViaLocal(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut c = 3i32;
  let mut d = 4i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  let mut other = Pair { x: &mut c, y: &mut d };
  other.y = &mut *holder.x;
  let r = &mut *other.x;
  holder.y = r;
  return 0i32;
}
function storeSharedFromShared(): i32 {
  let mut a = 1i32;
  let e = 5i32;
  let f = 6i32;
  let mut c = 3i32;
  let mut h = Holder { first: &mut a, second: &e };
  let mut o = Holder { first: &mut c, second: &f };
  o.second = &*h.first;
  let k = &*o.first;
  h.second = k;
  return 0i32;
}
"#,
    typed_stats: (458433, 60319, 12),
    graph: (GraphCompletion::SourceRejected, (212649, 9075, 5)),
    roots: &[
        Root {
            name: "storeFromBuilt",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = other.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
            stats: (4001, 820, 5),
        },
        Root {
            name: "storeFromBuiltThenWrite",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = other.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
            stats: (4263, 953, 5),
        },
        Root {
            name: "storeFromSetMember",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = other.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
            stats: (4455, 1037, 5),
        },
        Root {
            name: "storeReborrowOfRead",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = &mut *other.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
            stats: (4442, 1039, 5),
        },
        Root {
            name: "storeReborrowViaLocal",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = r;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
            stats: (4618, 1115, 5),
        },
        Root {
            name: "storeSharedFromShared",
            want: Want::Rejected {
                code: "R0201",
                site: r####"h.second = k;"####,
                related: r####"&*h.first"####,
            },
            graph: None,
            stats: (4609, 1115, 5),
        },
    ],
};

#[test]
fn member_replacement_pins_an_over_rejection_of_sound_stores_from_another_record() {
    check(
        "rfc_cases::o07::member_replacement_pins_an_over_rejection_of_sound_stores_from_another_record",
        &OVER_REJECTION,
    );
}

// ri-qlh.12
const CALL_RESULT_CARRIES_EVERY_LOAN: Case = Case {
    text: r#"
type Pair = { x: &mut i32; y: &mut i32 };
function pickFirst(a: &mut i32, b: &mut i32): &mut i32 { return a; }
function storePickedFirst(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut c = 3i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  holder.y = pickFirst(&mut c, &mut *holder.x);
  return 0i32;
}
"#,
    typed_stats: (437804, 56120, 12),
    graph: (GraphCompletion::SourceRejected, (189258, 4707, 6)),
    roots: &[
        Root {
            name: "pickFirst",
            want: Want::Checked,
            graph: None,
            stats: (2092, 128, 3),
        },
        Root {
            name: "storePickedFirst",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = pickFirst(&mut c, &mut *holder.x);"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
            stats: (3117, 519, 6),
        },
    ],
};

#[test]
fn member_replacement_pins_a_call_result_that_carries_every_argument_loan() {
    check(
        "rfc_cases::o07::member_replacement_pins_a_call_result_that_carries_every_argument_loan",
        &CALL_RESULT_CARRIES_EVERY_LOAN,
    );
}

pub(super) enum Parent {
    Exceeds,
    Rejects(&'static str),
}

pub(super) fn at_parent_caps(
    test: &str,
    text: &str,
    graph_caps: Triple,
    roots: &[(&str, Triple)],
    parent: Parent,
) {
    installed(test, |request| {
        fs::write(&request.entry, format!("{IMPORTS}\n{text}")).unwrap();
        for test_mode in [false, true] {
            let request = InstalledRequest {
                test_mode,
                ..request.clone()
            };
            let graph = loader::load_installed(request).unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default());
            assert_eq!(typed.completion(), TypedCompletion::Checked);
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            let receipt = typed.receipt().unwrap();
            let (old, _) = limits(statistics(graph_caps));
            let whole = analyze_ownership(&receipt, old);
            match parent {
                Parent::Exceeds => crate::limit::assert_graph_limit(&whole),
                Parent::Rejects(_) => {
                    assert_eq!(whole.completion(), GraphCompletion::SourceRejected)
                }
            }
            for &(name, caps) in roots {
                let declaration = module
                    .declarations
                    .iter()
                    .find(|d| {
                        d.id.kind == DeclarationKind::Function && d.name.as_deref() == Some(name)
                    })
                    .unwrap();
                let (old, _) = limits(statistics(caps));
                let report = lower_body(&receipt, module, &declaration.id, old).unwrap();
                match parent {
                    Parent::Exceeds => crate::limit::assert_body_limit(&report),
                    Parent::Rejects(code) => {
                        assert_eq!(report.completion(), Completion::SourceRejected, "{name}");
                        assert!(report.mir().is_none() && report.blocked_at().is_none());
                        let codes: Vec<_> = report.findings().iter().map(|f| f.code()).collect();
                        assert_eq!(codes, [code], "{name}");
                    }
                }
            }
        }
    });
}

const TWINS: Case = Case {
    text: r#"
type Pair = { x: &mut i32; y: &mut i32 };
type One = { first: &mut i32 };
function refFirst(r: &i32, o: One): i32 { return 0i32; }
function movedTwice(): i32 {
  let mut a = 1i32;
  let h = One { first: &mut a };
  let h2 = h;
  let h3 = h;
  return 0i32;
}
function memberAndReferent(): i32 {
  let mut a = 1i32;
  return refFirst(&a, One { first: &mut a });
}
function dupParam(p: &mut i32): i32 {
  let h = Pair { x: p, y: p };
  return 0i32;
}
"#,
    typed_stats: (441630, 56387, 12),
    graph: (GraphCompletion::SourceRejected, (191776, 4990, 7)),
    roots: &[
        Root {
            name: "refFirst",
            want: Want::Checked,
            graph: None,
            stats: (2440, 190, 3),
        },
        Root {
            name: "movedTwice",
            want: Want::Rejected {
                code: "R0200",
                site: r####"h"####,
                related: r####"h"####,
            },
            graph: None,
            stats: (3354, 409, 5),
        },
        Root {
            name: "memberAndReferent",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut a"####,
                related: r####"&a"####,
            },
            graph: None,
            stats: (2508, 223, 7),
        },
        Root {
            name: "dupParam",
            want: Want::Rejected {
                code: "R0200",
                site: r####"p"####,
                related: r####"p"####,
            },
            graph: None,
            stats: (2471, 205, 4),
        },
    ],
};

#[test]
fn construction_twins_the_review_found_unpinned() {
    check(
        "rfc_cases::o07::construction_twins_the_review_found_unpinned",
        &TWINS,
    );
}

// ri-qlh.44
const LOANS: Case = Case {
    text: r#"
type Holder = { first: &mut i32; second: &i32 };
type Pair = { x: &mut i32; y: &mut i32 };
type Named = { first: &mut i32; name: string };
function disjoint(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  *holder.first += 1i32;
  return *holder.second;
}
function twice(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  *holder.first += 1i32;
  *holder.first += 2i32;
  return *holder.second;
}
function endsBeforeSource(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  *holder.first += 1i32;
  return a;
}
function twoOwners(): i32 {
  let mut a = 1i32;
  let mut b = 1i32;
  let mut holder = Pair { x: &mut a, y: &mut b };
  *holder.x += 1i32;
  *holder.y += 1i32;
  return a + b;
}
function groupedBorrows(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: (&mut a), second: (&b) };
  *holder.first += 1i32;
  return 0i32;
}
function looped(flag: bool): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  while (flag) { *holder.first += 1i32; }
  return 0i32;
}
function replaced(): i32 {
  let mut a = 1i32;
  let mut b = 1i32;
  let mut holder = Holder { first: &mut a, second: &b };
  holder = Holder { first: &mut b, second: &a };
  *holder.first += 1i32;
  return 0i32;
}
function withText(): i32 {
  let mut a = 1i32;
  let mut holder = Named { first: &mut a, name: "x" };
  *holder.first += 1i32;
  return 0i32;
}
function sameOwnerTwice(): i32 {
  let mut a = 1i32;
  let mut holder = Pair { x: &mut a, y: &mut a };
  *holder.x += 1i32;
  return 0i32;
}
function readOwnerWhileHeld(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  let seen = a;
  *holder.first += 1i32;
  return seen;
}
function secondHeldOverFirst(): i32 {
  let mut a = 1i32;
  let mut b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  let mut other = Holder { first: &mut b, second: &a };
  *holder.first += 1i32;
  return 0i32;
}
function scopedOverlap(): i32 {
  let mut a = 1i32;
  if (true) {
    let mut holder = Holder { first: &mut a, second: &a };
    *holder.first += 1i32;
  }
  return 0i32;
}
function assignThrough(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  *holder.first = 5i32;
  return 0i32;
}
function groupedTarget(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  *(holder.first) += 1i32;
  return 0i32;
}
function movedOut(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  let moved = holder.first;
  *moved += 1i32;
  return 0i32;
}
function reborrowed(): i32 {
  let mut a = 1i32;
  let b = 2i32;
  let mut holder = Holder { first: &mut a, second: &b };
  let view = &mut *holder.first;
  *view += 1i32;
  return 0i32;
}
"#,
    typed_stats: (479333, 62821, 12),
    graph: (GraphCompletion::SourceRejected, (228036, 11538, 7)),
    roots: &[
        Root {
            name: "disjoint",
            want: Want::Checked,
            graph: None,
            stats: (3897, 886, 5),
        },
        Root {
            name: "twice",
            want: Want::Checked,
            graph: None,
            stats: (4521, 1198, 5),
        },
        Root {
            name: "endsBeforeSource",
            want: Want::Checked,
            graph: None,
            stats: (3869, 882, 5),
        },
        Root {
            name: "twoOwners",
            want: Want::Checked,
            graph: None,
            stats: (4584, 1214, 5),
        },
        Root {
            name: "groupedBorrows",
            want: Want::Checked,
            graph: None,
            stats: (3831, 872, 6),
        },
        Root {
            name: "looped",
            want: Want::Checked,
            graph: None,
            stats: (4262, 1074, 5),
        },
        Root {
            name: "replaced",
            want: Want::Checked,
            graph: None,
            stats: (4741, 1209, 5),
        },
        Root {
            name: "withText",
            want: Want::Checked,
            graph: None,
            stats: (3675, 804, 5),
        },
        Root {
            name: "sameOwnerTwice",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut a"####,
                related: r####"&mut a"####,
            },
            graph: None,
            stats: (3275, 600, 5),
        },
        Root {
            name: "readOwnerWhileHeld",
            want: Want::Rejected {
                code: "R0201",
                site: r####"a"####,
                related: r####"&mut a"####,
            },
            graph: None,
            stats: (3516, 720, 5),
        },
        Root {
            name: "secondHeldOverFirst",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut b"####,
                related: r####"&b"####,
            },
            graph: None,
            stats: (3959, 821, 5),
        },
        Root {
            name: "scopedOverlap",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&a"####,
                related: r####"&mut a"####,
            },
            graph: None,
            stats: (3374, 662, 7),
        },
        Root {
            name: "assignThrough",
            want: Want::Incomplete {
                blocker: r####"*holder.first"####,
            },
            graph: None,
            stats: (2937, 438, 3),
        },
        Root {
            name: "groupedTarget",
            want: Want::Incomplete {
                blocker: r####"*(holder.first) += 1i32;"####,
            },
            graph: None,
            stats: (2935, 438, 3),
        },
        Root {
            name: "movedOut",
            want: Want::Incomplete {
                blocker: r####"*moved += 1i32;"####,
            },
            graph: None,
            stats: (2942, 443, 3),
        },
        Root {
            name: "reborrowed",
            want: Want::Incomplete {
                blocker: r####"*view += 1i32;"####,
            },
            graph: None,
            stats: (2942, 443, 3),
        },
    ],
};

#[test]
fn staged_loans_conflict_unless_the_owners_are_distinct() {
    check(
        "rfc_cases::o07::staged_loans_conflict_unless_the_owners_are_distinct",
        &LOANS,
    );
}

// ri-qlh.44
const SIBLINGS: Case = Case {
    text: r#"
import std::core::dispose as release;
type Bools = { flag: &mut bool; n: i32 };
type Texts = { view: &mut string };
type Wide = { wide: &mut i64 };
type Guarded = { view: &mut i32 };
implement release(value: Guarded): void {}
function boolMember(): i32 {
  let mut f = true;
  let h = Bools { flag: &mut f, n: 1 };
  return 0i32;
}
function textMember(): i32 {
  let mut s = "a";
  let h = Texts { view: &mut s };
  return 0i32;
}
function wideMember(): i32 {
  let mut w = 1i64;
  let h = Wide { wide: &mut w };
  return 0i32;
}
function guarded(): i32 {
  let mut a = 1i32;
  let h = Guarded { view: &mut a };
  return 0i32;
}
"#,
    typed_stats: (446109, 56685, 12),
    graph: (GraphCompletion::Incomplete, (190693, 4432, 5)),
    roots: &[
        Root {
            name: "boolMember",
            want: Want::Incomplete {
                blocker: r####"h"####,
            },
            graph: None,
            stats: (2312, 120, 1),
        },
        Root {
            name: "textMember",
            want: Want::Incomplete {
                blocker: r####"h"####,
            },
            graph: None,
            stats: (2310, 119, 1),
        },
        Root {
            name: "wideMember",
            want: Want::Incomplete {
                blocker: r####"h"####,
            },
            graph: None,
            stats: (2310, 119, 1),
        },
        Root {
            name: "guarded",
            want: Want::Incomplete {
                blocker: r####"h"####,
            },
            graph: None,
            stats: (2337, 121, 1),
        },
    ],
};

#[test]
fn unsupported_reference_members_keep_their_parent_caps() {
    check(
        "rfc_cases::o07::unsupported_reference_members_keep_their_parent_caps",
        &SIBLINGS,
    );
}
