use super::*;

struct Case {
    text: &'static str,
    graph: GraphCompletion,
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
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let context = format!("test_mode {test_mode}");
            assert_eq!(typed.completion(), TypedCompletion::Checked, "{context}");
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
    graph: GraphCompletion::SourceRejected,
    roots: &[
        Root {
            name: "overlapConstruct",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&value"####,
                related: r####"&mut value"####,
            },
            graph: None,
        },
        Root {
            name: "overlapReversed",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut value"####,
                related: r####"&value"####,
            },
            graph: None,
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
    graph: GraphCompletion::SourceRejected,
    roots: &[
        Root {
            name: "overlapNoUse",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut a"####,
                related: r####"&mut a"####,
            },
            graph: None,
        },
        Root {
            name: "replacesFirst",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut b"####,
                related: r####"&mut b"####,
            },
            graph: None,
        },
        Root {
            name: "sharedMember",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&a"####,
                related: r####"&mut a"####,
            },
            graph: None,
        },
        Root {
            name: "sharedFirst",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&a"####,
                related: r####"&mut a"####,
            },
            graph: None,
        },
        Root {
            name: "looped",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut a"####,
                related: r####"&mut a"####,
            },
            graph: None,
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
    graph: GraphCompletion::SourceRejected,
    roots: &[
        Root {
            name: "reborrowDirect",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = &mut *holder.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
        },
        Root {
            name: "reborrowThenWrite",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = &mut *holder.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
        },
        Root {
            name: "reborrowLocal",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = r;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
        },
        Root {
            name: "reborrowCall",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = same(&mut *holder.x);"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
        },
        Root {
            name: "reborrowParam",
            want: Want::Rejected {
                code: "R0201",
                site: r####"k.y = &mut *k.x;"####,
                related: r####"&mut *k.x"####,
            },
            graph: None,
        },
        Root {
            name: "reborrowShared",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.second = &*holder.first;"####,
                related: r####"&*holder.first"####,
            },
            graph: None,
        },
        Root {
            name: "siblingReplacedAfter",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = &mut *holder.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
        },
        Root {
            name: "reborrowKept",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "reborrowRead",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "reborrowPassed",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "reborrowSharedKept",
            want: Want::Checked,
            graph: None,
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
    graph: GraphCompletion::SourceRejected,
    roots: &[
        Root {
            name: "take",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "takeAfterReborrow",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = &mut *holder.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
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
    graph: GraphCompletion::SourceRejected,
    roots: &[
        Root {
            name: "storeFromBuilt",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = other.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
        },
        Root {
            name: "storeFromBuiltThenWrite",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = other.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
        },
        Root {
            name: "storeFromSetMember",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = other.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
        },
        Root {
            name: "storeReborrowOfRead",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = &mut *other.x;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
        },
        Root {
            name: "storeReborrowViaLocal",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = r;"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
        },
        Root {
            name: "storeSharedFromShared",
            want: Want::Rejected {
                code: "R0201",
                site: r####"h.second = k;"####,
                related: r####"&*h.first"####,
            },
            graph: None,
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
    graph: GraphCompletion::SourceRejected,
    roots: &[
        Root {
            name: "pickFirst",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "storePickedFirst",
            want: Want::Rejected {
                code: "R0201",
                site: r####"holder.y = pickFirst(&mut c, &mut *holder.x);"####,
                related: r####"&mut *holder.x"####,
            },
            graph: None,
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
    graph: GraphCompletion::SourceRejected,
    roots: &[
        Root {
            name: "refFirst",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "movedTwice",
            want: Want::Rejected {
                code: "R0200",
                site: r####"h"####,
                related: r####"h"####,
            },
            graph: None,
        },
        Root {
            name: "memberAndReferent",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut a"####,
                related: r####"&a"####,
            },
            graph: None,
        },
        Root {
            name: "dupParam",
            want: Want::Rejected {
                code: "R0200",
                site: r####"p"####,
                related: r####"p"####,
            },
            graph: None,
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
    graph: GraphCompletion::SourceRejected,
    roots: &[
        Root {
            name: "disjoint",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "twice",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "endsBeforeSource",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "twoOwners",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "groupedBorrows",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "looped",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "replaced",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "withText",
            want: Want::Checked,
            graph: None,
        },
        Root {
            name: "sameOwnerTwice",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut a"####,
                related: r####"&mut a"####,
            },
            graph: None,
        },
        Root {
            name: "readOwnerWhileHeld",
            want: Want::Rejected {
                code: "R0201",
                site: r####"a"####,
                related: r####"&mut a"####,
            },
            graph: None,
        },
        Root {
            name: "secondHeldOverFirst",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&mut b"####,
                related: r####"&b"####,
            },
            graph: None,
        },
        Root {
            name: "scopedOverlap",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&a"####,
                related: r####"&mut a"####,
            },
            graph: None,
        },
        Root {
            name: "assignThrough",
            want: Want::Incomplete {
                blocker: r####"*holder.first"####,
            },
            graph: None,
        },
        Root {
            name: "groupedTarget",
            want: Want::Incomplete {
                blocker: r####"*(holder.first) += 1i32;"####,
            },
            graph: None,
        },
        Root {
            name: "movedOut",
            want: Want::Incomplete {
                blocker: r####"*moved += 1i32;"####,
            },
            graph: None,
        },
        Root {
            name: "reborrowed",
            want: Want::Incomplete {
                blocker: r####"*view += 1i32;"####,
            },
            graph: None,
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
    graph: GraphCompletion::Incomplete,
    roots: &[
        Root {
            name: "boolMember",
            want: Want::Incomplete {
                blocker: r####"h"####,
            },
            graph: None,
        },
        Root {
            name: "textMember",
            want: Want::Incomplete {
                blocker: r####"h"####,
            },
            graph: None,
        },
        Root {
            name: "wideMember",
            want: Want::Incomplete {
                blocker: r####"h"####,
            },
            graph: None,
        },
        Root {
            name: "guarded",
            want: Want::Incomplete {
                blocker: r####"h"####,
            },
            graph: None,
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
