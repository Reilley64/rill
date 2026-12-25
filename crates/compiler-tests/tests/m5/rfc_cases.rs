use super::*;
use compiler::analysis::ownership::{GraphCompletion, Place, analyze_ownership, lower_root};
use compiler::analysis::scalars::{BodyOwner, Site};
use compiler::analysis::typed::TypedCompletion;
use compiler::loader::DeclarationKind;
use std::panic::{self, AssertUnwindSafe};

#[path = "rfc_cases/list_contents.rs"]
mod list_contents;
#[path = "rfc_cases/o07.rs"]
mod o07;
#[path = "rfc_cases/o07_forms.rs"]
mod o07_forms;
#[path = "rfc_cases/o07_self_borrow.rs"]
mod o07_self_borrow;
#[path = "rfc_cases/o10_owned_lists.rs"]
mod o10_owned_lists;
#[path = "rfc_cases/o12.rs"]
mod o12;
#[path = "rfc_cases/o20.rs"]
mod o20;
#[path = "rfc_cases/record_contents.rs"]
mod record_contents;

#[derive(Clone, Copy, Debug)]
enum Want {
    Checked,
    Rejected {
        code: &'static str,
        site: &'static str,
        related: &'static str,
    },
    Incomplete {
        blocker: &'static str,
    },
}

struct Root {
    name: &'static str,
    want: Want,
    graph: Option<Want>,
}

enum Outcome {
    Receipt {
        graph: GraphCompletion,
        roots: &'static [Root],
    },
    Typed {
        completion: TypedCompletion,
        signals: &'static [&'static str],
    },
}

struct Source {
    text: &'static str,
    outcome: Outcome,
}

const IMPORTS: &str = r#"
            import std::{List, Result, Err};
            import std::channel::{Receiver, Sender};
            import std::convert::{into, tryInto};
            import std::error::formatError;
            import std::iter::iterate;
            import std::mutex::LockGuard;
            import std::number::ParseError;
            import std::option::{Option, map as mapOption};
            import std::result::{isOk, map as mapResult};
            import std::shared::Shared;
    "#;

fn run(test: &str, sources: &[Source]) {
    run_with(test, sources, |_, _, _| {});
}

fn run_with(test: &str, sources: &[Source], extra: impl Fn(usize, &loader::Graph, &str)) {
    installed(test, |request| {
        for (index, source) in sources.iter().enumerate() {
            fs::write(&request.entry, format!("{IMPORTS}\n{}", source.text)).unwrap();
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
                let context = format!("source {index}, test_mode {test_mode}");
                match &source.outcome {
                    Outcome::Typed {
                        completion,
                        signals,
                    } => check_typed(&context, &typed, module, *completion, signals),
                    Outcome::Receipt { graph, roots } => {
                        assert_eq!(typed.completion(), TypedCompletion::Checked, "{context}");
                        check_receipt(&context, &typed, module, *graph, roots);
                    }
                }
                extra(index, &graph, &context);
            }
        }
    });
}

fn text(site: &Site<'_>) -> String {
    site.span.bytes().escape_ascii().to_string()
}

fn signals(typed: &TypedReport<'_>, module: &loader::Module) -> Vec<String> {
    let mut found = Vec::new();
    for finding in typed.bodies().findings() {
        if finding.site.module == &module.key {
            found.push(format!(
                "finding {} @ {}",
                finding.kind.code(),
                text(&finding.site)
            ));
        }
    }
    for obligation in typed.bodies().obligations() {
        if obligation.site.module == &module.key {
            found.push(format!(
                "obligation {:?} @ {}",
                obligation.reason,
                text(&obligation.site)
            ));
        }
    }
    for pending in typed
        .result_use()
        .into_iter()
        .flat_map(|uses| uses.pending())
    {
        if pending.site.module == &module.key {
            found.push(format!(
                "pending {:?} @ {}",
                pending.blocker,
                text(&pending.site)
            ));
        }
    }
    for overlap in typed.ownership_overlaps() {
        let related = typed
            .ownership_protection()
            .iter()
            .find(|p| {
                p.owner.id == overlap.owner.id
                    && p.family == overlap.family
                    && p.rule == overlap.rule
            })
            .and_then(|p| p.provider.as_ref())
            .map(|provider| {
                format!(
                    "{} {}",
                    provider.implementation.id.module.path,
                    provider.implementation.span.bytes().escape_ascii()
                )
            });
        found.push(format!(
            "overlap {} @ {} (related: {})",
            overlap.code(),
            overlap.implementation.span.bytes().escape_ascii(),
            related.as_deref().unwrap_or("none")
        ));
    }
    found
}

fn check_typed(
    context: &str,
    typed: &TypedReport<'_>,
    module: &loader::Module,
    completion: TypedCompletion,
    expected: &[&str],
) {
    assert_eq!(typed.completion(), completion, "{context}");
    assert!(typed.receipt().is_none(), "{context}");
    assert_eq!(signals(typed, module), expected, "{context}");
}

fn check_receipt<'g>(
    context: &str,
    typed: &TypedReport<'g>,
    module: &'g loader::Module,
    whole: GraphCompletion,
    roots: &[Root],
) {
    let mut mismatches = Vec::<String>::new();
    macro_rules! check {
        ($ok:expr, $($message:tt)+) => {
            if !$ok {
                mismatches.push(format!($($message)+));
            }
        };
    }
    macro_rules! check_eq {
        ($left:expr, $right:expr, $($message:tt)+) => {
            match (&$left, &$right) {
                (left, right) => {
                    if *left != *right {
                        mismatches.push(format!(
                            "{}: left {left:?}, right {right:?}",
                            format!($($message)+)
                        ));
                    }
                }
            }
        };
    }
    let receipt = typed.receipt().unwrap();
    let ownership = analyze_ownership(&receipt, AnalysisLimits::default())
        .expect_finished("the ownership run finishes");
    check_eq!(ownership.completion(), whole, "{context}");

    let mut rejected = Vec::new();
    for root in roots {
        let context = format!("{context}, {}", root.name);
        let declaration = module
            .declarations
            .iter()
            .find(|d| match root.name {
                "expect" => d.id.kind == DeclarationKind::Expectation,
                name => d.id.kind == DeclarationKind::Function && d.name.as_deref() == Some(name),
            })
            .unwrap();
        let query_raw = |limits| {
            if root.name == "expect" {
                lower_root(
                    &receipt,
                    module,
                    BodyOwner::Declaration(&declaration.id),
                    limits,
                )
            } else {
                lower_body(&receipt, module, &declaration.id, limits)
            }
            .unwrap()
        };
        let query = |limits| query_raw(limits).expect_finished("the body lowering finishes");
        let target = query(AnalysisLimits::default());
        let findings: Vec<_> = target
            .findings()
            .iter()
            .map(|f| (f.code(), text(&f.site), text(&f.related)))
            .collect();
        match root.want {
            Want::Checked => {
                check_eq!(target.completion(), Completion::Checked, "{context}");
                check!(
                    target.mir().is_some_and(|mir| !mir.blocks.is_empty()),
                    "{context}: no MIR blocks"
                );
                check!(
                    findings.is_empty() && target.blocked_at().is_none(),
                    "{context}: findings {findings:?} or a blocker"
                );
            }
            Want::Rejected {
                code,
                site,
                related,
            } => {
                check_eq!(target.completion(), Completion::SourceRejected, "{context}");
                check!(
                    target.mir().is_none() && target.blocked_at().is_none(),
                    "{context}: MIR or a blocker on a rejected root"
                );
                check_eq!(
                    findings,
                    [(code, site.to_string(), related.to_string())],
                    "{context}"
                );
            }
            Want::Incomplete { blocker } => {
                check_eq!(target.completion(), Completion::Incomplete, "{context}");
                check!(
                    target.mir().is_none() && findings.is_empty(),
                    "{context}: MIR or findings {findings:?} on an incomplete root"
                );
                check_eq!(
                    target.blocked_at().map(|site| text(&site)),
                    Some(blocker.to_owned()),
                    "{context}"
                );
            }
        }
        let graph_root = ownership
            .roots()
            .iter()
            .find(|r| r.site().module == &module.key && r.site().node == declaration.node)
            .unwrap();
        match root.graph.unwrap_or(root.want) {
            Want::Checked => {
                check_eq!(
                    graph_root.ordinary_completion(),
                    Completion::Checked,
                    "{context}"
                );
                check!(
                    graph_root
                        .ordinary_mir()
                        .is_some_and(|mir| !mir.blocks.is_empty()),
                    "{context}: no graph MIR blocks"
                );
                check!(
                    graph_root.blocked_at().is_none(),
                    "{context}: a graph blocker"
                );
            }
            Want::Rejected {
                code,
                site,
                related,
            } => {
                check_eq!(
                    graph_root.ordinary_completion(),
                    Completion::SourceRejected,
                    "{context}"
                );
                check!(
                    graph_root.ordinary_mir().is_none() && graph_root.blocked_at().is_none(),
                    "{context}: graph MIR or a blocker on a rejected root"
                );
                rejected.push((code, site.to_string(), related.to_string()));
            }
            Want::Incomplete { blocker } => {
                check_eq!(
                    graph_root.ordinary_completion(),
                    Completion::Incomplete,
                    "{context}"
                );
                check!(
                    graph_root.ordinary_mir().is_none(),
                    "{context}: graph MIR on an incomplete root"
                );
                check_eq!(
                    graph_root.blocked_at().map(|site| text(&site)),
                    Some(blocker.to_owned()),
                    "{context}"
                );
            }
        }
    }
    let mut recorded: Vec<_> = ownership
        .findings()
        .iter()
        .filter(|f| f.site.module == &module.key)
        .map(|f| (f.code(), text(&f.site), text(&f.related)))
        .collect();
    recorded.sort();
    rejected.sort();
    check_eq!(recorded, rejected, "{context}");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

const O1: &[Source] = &[Source {
    text: r#"
type Point = { x: i32; y: i32 };

function increment(value: &mut i32): void {
  *value += 1i32;
}
function shifted(point: Point): Point {
  let mut moved = point;
  increment(&mut moved.x);
  return moved;
}
expect shifted(Point { x: 2, y: 3 }).x == 3i32;
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::Incomplete,
        roots: &[
            Root {
                name: "increment",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "shifted",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "expect",
                want: Want::Checked,
                graph: None,
            },
        ],
    },
}];

const O2: &[Source] = &[Source {
    text: r#"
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
expect selected() == 9i32;
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::Incomplete,
        roots: &[
            Root {
                name: "remember",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "selected",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "expect",
                want: Want::Checked,
                graph: None,
            },
        ],
    },
}];

const O3: &[Source] = &[Source {
    text: r#"
function identity<T>(value: T): T { return value; }
function carried(): i32 {
  let owner = 42i32;
  let view = identity(&owner);
  return *view;
}
expect carried() == 42i32;
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::Incomplete,
        roots: &[
            Root {
                name: "identity",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "carried",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "expect",
                want: Want::Checked,
                graph: None,
            },
        ],
    },
}];

const O4: &[Source] = &[Source {
    text: r#"
function invalidMove(): string {
  let first = "owned";
  let second = first;
  return first;
}
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::SourceRejected,
        roots: &[Root {
            name: "invalidMove",
            want: Want::Rejected {
                code: "R0200",
                site: r####"first"####,
                related: r####"first"####,
            },
            graph: None,
        }],
    },
}];

const O5: &[Source] = &[Source {
    text: r#"
type Pair = { left: i32; right: i32 };
function separate(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let left = &mut pair.left;
  let right = &mut pair.right;
  *left += 1i32;
  *right += 2i32;
  return pair.left + pair.right;
}
expect separate() == 6i32;
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::Incomplete,
        roots: &[
            Root {
                name: "separate",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "expect",
                want: Want::Checked,
                graph: None,
            },
        ],
    },
}];

const O5_LOANS: &[Source] = &[Source {
    text: r#"
type Pair = { left: i32; right: i32 };
function onlyLeft(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let left = &mut pair.left;
  *left += 1i32;
  return pair.left + pair.right;
}
function otherRead(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let left = &mut pair.left;
  let right = pair.right;
  *left += 1i32;
  return right;
}
function wholeReadAfter(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let left = &mut pair.left;
  let right = &mut pair.right;
  *left += 1i32;
  *right += 2i32;
  let whole = pair;
  return whole.left + whole.right;
}
function readLive(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let left = &mut pair.left;
  let sum = pair.left + pair.right;
  *left += 1i32;
  return sum;
}
function sameField(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let first = &mut pair.left;
  let second = &mut pair.left;
  *first += 1i32;
  *second += 1i32;
  return pair.right;
}
function wholeBeforeFirst(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let whole = &mut pair;
  let left = &mut pair.left;
  *left += 1i32;
  let kept = whole;
  return 1i32;
}
function wholeBeforeSecond(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let left = &mut pair.left;
  *left += 1i32;
  let whole = &mut pair;
  let right = &mut pair.right;
  *right += 2i32;
  let kept = whole;
  return 1i32;
}
function wholeBetween(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let left = &mut pair.left;
  let whole = &mut pair;
  *left += 1i32;
  let kept = whole;
  return 1i32;
}
function sharedWholeBeforeFirst(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let whole = &pair;
  let left = &mut pair.left;
  *left += 1i32;
  let kept = whole;
  return 1i32;
}
function wholeReadWhileLive(): i32 {
  let mut pair = Pair { left: 1, right: 2 };
  let left = &mut pair.left;
  let whole = pair;
  *left += 1i32;
  return 1i32;
}
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::SourceRejected,
        roots: &[
            Root {
                name: "onlyLeft",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "otherRead",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "wholeReadAfter",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "readLive",
                want: Want::Rejected {
                    code: "R0201",
                    site: r####"pair.left"####,
                    related: r####"&mut pair.left"####,
                },
                graph: None,
            },
            Root {
                name: "sameField",
                want: Want::Rejected {
                    code: "R0201",
                    site: r####"&mut pair.left"####,
                    related: r####"&mut pair.left"####,
                },
                graph: None,
            },
            Root {
                name: "wholeBeforeFirst",
                want: Want::Rejected {
                    code: "R0201",
                    site: r####"&mut pair.left"####,
                    related: r####"&mut pair"####,
                },
                graph: None,
            },
            Root {
                name: "wholeBeforeSecond",
                want: Want::Rejected {
                    code: "R0201",
                    site: r####"&mut pair.right"####,
                    related: r####"&mut pair"####,
                },
                graph: None,
            },
            Root {
                name: "wholeBetween",
                want: Want::Rejected {
                    code: "R0201",
                    site: r####"&mut pair"####,
                    related: r####"&mut pair.left"####,
                },
                graph: None,
            },
            Root {
                name: "sharedWholeBeforeFirst",
                want: Want::Rejected {
                    code: "R0201",
                    site: r####"&mut pair.left"####,
                    related: r####"&pair"####,
                },
                graph: None,
            },
            Root {
                name: "wholeReadWhileLive",
                want: Want::Rejected {
                    code: "R0201",
                    site: r####"pair"####,
                    related: r####"&mut pair.left"####,
                },
                graph: None,
            },
        ],
    },
}];

const O6: &[Source] = &[Source {
    text: r#"
function change(value: &mut i32): void { *value += 1i32; }
function twice(value: &mut i32): void {
  change(value);
  change(value);
}
function result(): i32 {
  let mut value = 1i32;
  twice(&mut value);
  return value;
}
expect result() == 3i32;
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::Incomplete,
        roots: &[
            Root {
                name: "change",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "twice",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "result",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "expect",
                want: Want::Checked,
                graph: None,
            },
        ],
    },
}];

const O7: &[Source] = &[Source {
    text: r#"
type Holder = { first: &mut i32; second: &i32 };
function overlap(): i32 {
  let mut value = 1i32;
  let mut holder = Holder { first: &mut value, second: &value };
  *holder.first += 1i32;
  return *holder.second;
}
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::SourceRejected,
        roots: &[Root {
            name: "overlap",
            want: Want::Rejected {
                code: "R0201",
                site: r####"&value"####,
                related: r####"&mut value"####,
            },
            graph: None,
        }],
    },
}];

const O8: &[Source] = &[Source {
    text: r#"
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
expect selected() == 9i32;
function poison(slot: &mut &Point): void {
  let local = Point { x: 1, y: 2 };
  *slot = &local;
}
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::SourceRejected,
        roots: &[
            Root {
                name: "remember",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "selected",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "expect",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "poison",
                want: Want::Rejected {
                    code: "R0202",
                    site: "*slot = &local;",
                    related: "&local",
                },
                graph: None,
            },
        ],
    },
}];

const O9: &[Source] = &[Source {
    text: r#"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function forwarded(dst: &mut List<&User>, source: &User): void { retain(dst, source); }
function local(dst: &mut List<&User>): void {
  let user = User { id: 1 };
  retain(dst, &user);
}
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::SourceRejected,
        roots: &[
            Root {
                name: "forwarded",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "local",
                want: Want::Rejected {
                    code: "R0202",
                    site: "retain(dst, &user)",
                    related: "&user",
                },
                graph: None,
            },
        ],
    },
}];

const O10: &[Source] = &[
    Source {
        text: r#"
type User = { id: i32 };
function extract(users: List<&User>): Option<&User> {
  for (let user of users) { return Option.Some(user); }
  return Option.None;
}
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "extract",
                want: Want::Checked,
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
import std::collection::get;
type User = { id: i32 };
function slot(users: List<&User>): Option<&&User> { return get(&users, 0u64); }
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::SourceRejected,
            roots: &[Root {
                name: "slot",
                want: Want::Rejected {
                    code: "R0202",
                    site: "return get(&users, 0u64);",
                    related: "get(&users, 0u64)",
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
import std::collection::get;
type User = { id: i32 };
function indexed(users: List<&User>, index: u64): Option<&&User> { return get(&users, index); }
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::SourceRejected,
            roots: &[Root {
                name: "indexed",
                want: Want::Rejected {
                    code: "R0202",
                    site: "return get(&users, index);",
                    related: "get(&users, index)",
                },
                graph: None,
            }],
        },
    },
];

const O10_SIBLINGS: &[Source] = &[
    Source {
        text: r#"
type User = { id: i32 };
function exclusive(users: List<&mut User>): Option<&mut User> {
  for (let user of users) { return Option.Some(user); }
  return Option.None;
}
"#,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[
                r####"pending Storage @ for (let user of users) { return Option.Some(user); }"####,
            ],
        },
    },
    Source {
        text: r#"
function scalar(users: List<&i32>): Option<&i32> {
  for (let number of users) { return Option.Some(number); }
  return Option.None;
}
"#,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[
                r####"pending Storage @ for (let number of users) { return Option.Some(number); }"####,
            ],
        },
    },
];

const O10_LOOKUP_SIBLINGS: &[Source] = &[Source {
    text: r#"
import std::collection::{get, first};
type User = { id: i32 };
function computed(users: List<&User>, index: u64): Option<&&User> { return get(&users, index + 1u64); }
function grouped(users: List<&User>): Option<&&User> { return get(&users, (0u64)); }
function view(users: &List<&User>): Option<&&User> { return get(users, 0u64); }
function head(users: List<&User>): Option<&&User> { return first(&users); }
function bound(users: List<&User>): Option<&&User> { let found = get(&users, 0u64); return found; }
function discarded(users: List<&User>): void { get(&users, 0u64); }
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::Incomplete,
        roots: &[
            Root {
                name: "computed",
                want: Want::Incomplete {
                    blocker: "get(&users, index + 1u64)",
                },
                graph: None,
            },
            Root {
                name: "grouped",
                want: Want::Incomplete {
                    blocker: "get(&users, (0u64))",
                },
                graph: None,
            },
            Root {
                name: "view",
                want: Want::Incomplete {
                    blocker: "get(users, 0u64)",
                },
                graph: None,
            },
            Root {
                name: "head",
                want: Want::Incomplete {
                    blocker: "first(&users)",
                },
                graph: None,
            },
            Root {
                name: "bound",
                want: Want::Incomplete { blocker: "found" },
                graph: None,
            },
            Root {
                name: "discarded",
                want: Want::Incomplete {
                    blocker: "get(&users, 0u64)",
                },
                graph: None,
            },
        ],
    },
}];

const O10_GET_SIBLINGS: &[Source] = &[
    Source {
        text: r#"
import std::collection::get;
type User = { id: i32 };
function mutable(users: List<&mut User>): Option<&&mut User> { return get(&users, 0u64); }
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "mutable",
                want: Want::Incomplete {
                    blocker: "users: List<&mut User>",
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
import std::collection::get;
function scalar(users: List<&i32>): Option<&&i32> { return get(&users, 0u64); }
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "scalar",
                want: Want::Incomplete {
                    blocker: "users: List<&i32>",
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
import std::collection::get;
type User = { id: i32 };
function owned(users: List<User>): Option<&User> { return get(&users, 0u64); }
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "owned",
                want: Want::Incomplete {
                    blocker: "users: List<User>",
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
import std::collection::get;
type User = { id: i32 };
function grouped(users: List<&User>): Option<&&User> { return get(&(users), 0u64); }
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "grouped",
                want: Want::Incomplete {
                    blocker: "get(&(users), 0u64)",
                },
                graph: None,
            }],
        },
    },
];

const O11: &[Source] = &[Source {
    text: r#"
function editAndView<L>(list: L): &i32;
implement editAndView(list: &mut List<i32>): &i32 { while (true) {} }
function conflict(input: List<i32>): i32 {
  let mut owned = input;
  let view = editAndView(&mut owned);
  let whole = &owned;
  return *view;
}
function ordered(input: List<i32>): i32 {
  let mut owned = input;
  let view = editAndView(&mut owned);
  let value = *view;
  let whole = &owned;
  return value;
}
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::SourceRejected,
        roots: &[
            Root {
                name: "conflict",
                want: Want::Rejected {
                    code: "R0201",
                    site: r####"&owned"####,
                    related: r####"&mut owned"####,
                },
                graph: None,
            },
            Root {
                name: "ordered",
                want: Want::Checked,
                graph: None,
            },
        ],
    },
}];

const O11_SIBLINGS: &[Source] = &[
    Source {
        text: r#"
function editAndCount<L>(list: L): i32;
implement editAndCount(list: &mut List<i32>): i32 { while (true) {} }
function count(input: List<i32>): i32 {
  let mut owned = input;
  let total = editAndCount(&mut owned);
  return total;
}
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "count",
                want: Want::Incomplete {
                    blocker: r####"editAndCount(&mut owned)"####,
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
function readView<L>(list: L): &i32;
implement readView(list: &List<i32>): &i32 { while (true) {} }
function shared(input: List<i32>): i32 {
  let owned = input;
  let view = readView(&owned);
  return *view;
}
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "shared",
                want: Want::Incomplete {
                    blocker: r####"readView(&owned)"####,
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
function editAndView<L>(list: L): &i32;
implement editAndView(list: &mut List<i32>): &i32 { while (true) {} }
function grouped(input: List<i32>): i32 {
  let mut owned = input;
  let view = editAndView((&mut owned));
  return *view;
}
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "grouped",
                want: Want::Incomplete {
                    blocker: r####"editAndView((&mut owned))"####,
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
function editAndView<L>(list: L): &i32;
implement editAndView(list: &mut List<i32>): &i32 { while (true) {} }
function looped(input: List<i32>): i32 {
  let mut owned = input;
  while (true) {
    let view = editAndView(&mut owned);
    return *view;
  }
  return 0i32;
}
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "looped",
                want: Want::Incomplete {
                    blocker: r####"editAndView(&mut owned)"####,
                },
                graph: None,
            }],
        },
    },
];

const O11_NEGATIVES: &[Source] = &[Source {
    text: r#"
function editAndView<L>(list: L): &i32;
implement editAndView(list: &mut List<i32>): &i32 { while (true) {} }
function indexed(input: List<i32>): i32 {
  let mut owned = input;
  let view = editAndView(&mut owned);
  let first = (&owned)[0u64];
  return *view;
}
function reborrowed(input: List<i32>): i32 {
  let mut owned = input;
  let view = editAndView(&mut owned);
  let again = &mut owned;
  return *view;
}
function disposed(input: List<i32>): i32 {
  let mut owned = input;
  let view = editAndView(&mut owned);
  dispose(owned);
  return *view;
}
function moved(input: List<i32>): i32 {
  let mut owned = input;
  let view = editAndView(&mut owned);
  let other = owned;
  return *view;
}
function escaped(input: List<i32>): &i32 {
  let mut owned = input;
  let view = editAndView(&mut owned);
  return view;
}
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::SourceRejected,
        roots: &[
            Root {
                name: "indexed",
                want: Want::Rejected {
                    code: "R0201",
                    site: r####"&owned"####,
                    related: r####"&mut owned"####,
                },
                graph: None,
            },
            Root {
                name: "reborrowed",
                want: Want::Rejected {
                    code: "R0201",
                    site: r####"&mut owned"####,
                    related: r####"&mut owned"####,
                },
                graph: None,
            },
            Root {
                name: "disposed",
                want: Want::Rejected {
                    code: "R0203",
                    site: r####"dispose(owned)"####,
                    related: r####"&mut owned"####,
                },
                graph: None,
            },
            Root {
                name: "moved",
                want: Want::Rejected {
                    code: "R0203",
                    site: r####"owned"####,
                    related: r####"&mut owned"####,
                },
                graph: None,
            },
            Root {
                name: "escaped",
                want: Want::Rejected {
                    code: "R0202",
                    site: r####"return view;"####,
                    related: r####"owned"####,
                },
                graph: None,
            },
        ],
    },
}];

const O12: &[Source] = &[Source {
    text: r#"
type Point = { x: i32; y: i32 };
function shifted(point: Point): Point { return point; }
function within(): i32 { return (&shifted(Point { x: 1, y: 2 })).x; }
function stored(): void {
  let view = &shifted(Point { x: 1, y: 2 });
  let later = view;
}
function literal(): &string { return &"static"; }
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::SourceRejected,
        roots: &[
            Root {
                name: "shifted",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "within",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "stored",
                want: Want::Rejected {
                    code: "R0203",
                    site: r####"let view = &shifted(Point { x: 1, y: 2 });"####,
                    related: r####"&shifted(Point { x: 1, y: 2 })"####,
                },
                graph: None,
            },
            Root {
                name: "literal",
                want: Want::Checked,
                graph: None,
            },
        ],
    },
}];

const O13: &[Source] = &[
    Source {
        text: r#"
function joined(flag: bool, left: string, right: string, seed: &string): void {
  let mut slot = seed;
  if (flag) { slot = &left; } else { slot = &right; }
  dispose(left);
  let last = slot;
}
function loops(flag: bool, left: string, seed: &string): void {
  let mut slot = seed;
  while (flag) { slot = &left; continue; }
  dispose(left);
  let last = slot;
}
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::SourceRejected,
            roots: &[
                Root {
                    name: "joined",
                    want: Want::Rejected {
                        code: "R0203",
                        site: r####"dispose(left)"####,
                        related: r####"&left"####,
                    },
                    graph: None,
                },
                Root {
                    name: "loops",
                    want: Want::Rejected {
                        code: "R0203",
                        site: r####"dispose(left)"####,
                        related: r####"&left"####,
                    },
                    graph: None,
                },
            ],
        },
    },
    Source {
        text: r#"
function remember<D, S>(slot: D, source: S): void;
implement remember(slot: &mut &string, source: &string): void { while (true) {} }
function clear(slot: &mut &string): void { }
function joined(flag: bool, left: string, right: string, seed: &string): void {
  let mut slot = seed;
  if (flag) { remember(&mut slot, &left); } else { remember(&mut slot, &right); }
  clear(&mut slot);
  dispose(left);
  let last = slot;
}
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::SourceRejected,
            roots: &[
                Root {
                    name: "clear",
                    want: Want::Checked,
                    graph: None,
                },
                Root {
                    name: "joined",
                    want: Want::Rejected {
                        code: "R0203",
                        site: r####"dispose(left)"####,
                        related: r####"&left"####,
                    },
                    graph: None,
                },
            ],
        },
    },
];

const O13_PLAIN: &[Source] = &[Source {
    text: r#"
function remember(slot: &mut &string, source: &string): void { }
function clear(slot: &mut &string): void { }
function joined(flag: bool, left: string, right: string, seed: &string): void {
  let mut slot = seed;
  if (flag) { remember(&mut slot, &left); } else { remember(&mut slot, &right); }
  clear(&mut slot);
  dispose(left);
  let last = slot;
}
function loops(flag: bool, left: string, seed: &string): void {
  let mut slot = seed;
  while (flag) { remember(&mut slot, &left); continue; }
  clear(&mut slot);
  dispose(left);
  let last = slot;
}
function released(flag: bool, left: string, right: string, seed: &string): void {
  let mut slot = seed;
  if (flag) { remember(&mut slot, &left); } else { remember(&mut slot, &right); }
  clear(&mut slot);
  let last = slot;
  dispose(left);
  dispose(right);
}
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::SourceRejected,
        roots: &[
            Root {
                name: "remember",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "clear",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "joined",
                want: Want::Rejected {
                    code: "R0203",
                    site: r####"dispose(left)"####,
                    related: r####"&left"####,
                },
                graph: None,
            },
            Root {
                name: "loops",
                want: Want::Rejected {
                    code: "R0203",
                    site: r####"dispose(left)"####,
                    related: r####"&left"####,
                },
                graph: None,
            },
            Root {
                name: "released",
                want: Want::Checked,
                graph: None,
            },
        ],
    },
}];

const O13_FAMILY: &[Source] = &[Source {
    text: r#"
function remember<D, S>(slot: D, source: S): void;
implement remember(slot: &mut &string, source: &string): void { while (true) {} }
function clear(slot: &mut &string): void { }
function loops(flag: bool, left: string, seed: &string): void {
  let mut slot = seed;
  while (flag) { remember(&mut slot, &left); continue; }
  clear(&mut slot);
  dispose(left);
  let last = slot;
}
function released(flag: bool, left: string, right: string, seed: &string): void {
  let mut slot = seed;
  if (flag) { remember(&mut slot, &left); } else { remember(&mut slot, &right); }
  clear(&mut slot);
  let last = slot;
  dispose(left);
  dispose(right);
}
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::SourceRejected,
        roots: &[
            Root {
                name: "loops",
                want: Want::Rejected {
                    code: "R0203",
                    site: r####"dispose(left)"####,
                    related: r####"&left"####,
                },
                graph: None,
            },
            Root {
                name: "released",
                want: Want::Checked,
                graph: None,
            },
        ],
    },
}];

const O13_SIBLINGS: &[Source] = &[
    Source {
        text: r#"
function remember<D, S, G>(slot: D, source: S, gate: G): void;
implement remember(slot: &mut &string, source: &string, gate: bool): void { while (true) {} }
function gated(flag: bool, left: string, seed: &string): void {
  let mut slot = seed;
  remember(&mut slot, &left, flag);
  dispose(left);
  let last = slot;
}
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "gated",
                want: Want::Incomplete {
                    blocker: r####"remember(&mut slot, &left, flag)"####,
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
function remember<D, A, B, C>(slot: D, first: A, second: B, third: C): void;
implement remember(slot: &mut &string, first: &string, second: &string, third: &string): void { while (true) {} }
function triple(left: string, middle: string, right: string, seed: &string): void {
  let mut slot = seed;
  remember(&mut slot, &left, &middle, &right);
  dispose(left);
  let last = slot;
}
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "triple",
                want: Want::Incomplete {
                    blocker: r####"remember(&mut slot, &left, &middle, &right)"####,
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
function remember<D, S>(slot: D, source: S): void;
implement remember(slot: &mut &string, source: &string): void { while (true) {} }
function grouped(left: string, seed: &string): void {
  let mut slot = seed;
  remember((&mut slot), &left);
  dispose(left);
  let last = slot;
}
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "grouped",
                want: Want::Incomplete {
                    blocker: r####"remember((&mut slot), &left)"####,
                },
                graph: None,
            }],
        },
    },
];

const O14: &[Source] = &[Source {
    text: r#"
import std::core::dispose as release;
type Owner = { text: string; }
implement release(value: Owner): void { dispose(value.text); }
function replace(old: Owner, next: string): Owner {
  let mut slot = old;
  slot = Owner { text: next };
  return slot;
}
function stale(old: Owner, next: string): void {
  let mut slot = old;
  let view = &slot;
  slot = Owner { text: next };
  let last = view;
}
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::SourceRejected,
        roots: &[
            Root {
                name: "replace",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "stale",
                want: Want::Rejected {
                    code: "R0203",
                    site: r####"slot = Owner { text: next };"####,
                    related: r####"&slot"####,
                },
                graph: None,
            },
        ],
    },
}];

const O15: &[Source] = &[Source {
    text: r#"
function counter(): i32 {
  let mut initial = 0i32;
  let mut next: mut () => i32 = () => {
    initial += 1i32;
    return initial;
  };
  let first = next();
  let second = next();
  return first * 10i32 + second;
}
expect counter() == 12i32;
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::Incomplete,
        roots: &[
            Root {
                name: "counter",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "expect",
                want: Want::Checked,
                graph: None,
            },
        ],
    },
}];

const O16: &[Source] = &[Source {
    text: r#"
import std::routine::join;
function joined(input: List<i32>): [i32, i32] {
    let numbers = input;
    let [first, second] = join([() => (&numbers)[0u64], () => (&numbers)[1u64]]);
    dispose(numbers);
    return [first, second];
}
function joinedOrder(): bool {
    let input: List<i32> = [13i32, 29i32];
    let pair = joined(input);
    return pair[0] == 13i32 && pair[1] == 29i32;
}
expect joinedOrder();
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::Incomplete,
        roots: &[
            Root {
                name: "joined",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "joinedOrder",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "expect",
                want: Want::Checked,
                graph: None,
            },
        ],
    },
}];

const O17: &[Source] = &[
    Source {
        text: r#"
function exclusiveCopy(seed: bool): once () => &mut bool {
  let mut flag = seed;
  let job: once () => &mut bool = () => &mut flag;
  return copy(&job);
}
"#,
        outcome: Outcome::Typed {
            completion: TypedCompletion::SourceRejected,
            signals: &[
                r####"finding R0302 @ copy(&job)"####,
                r####"pending TypedInput @ copy(&job)"####,
                r####"pending TypedInput @ return copy(&job);"####,
            ],
        },
    },
    Source {
        text: r#"
function repeated(left: string, right: string): [string, string] {
  let job: once () => [string, string] = () => [left, right];
  let _ = job();
  return job();
}
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::SourceRejected,
            roots: &[Root {
                name: "repeated",
                want: Want::Rejected {
                    code: "R0200",
                    site: r####"job()"####,
                    related: r####"job()"####,
                },
                graph: None,
            }],
        },
    },
];

const O18: &[Source] = &[Source {
    text: r#"
import std::core::dispose as release;
type Plain = { keep: string; last: string; }
type Custom = { keep: string; last: string; }
implement release(value: Custom): void { let moved = value.keep; }
function plain(value: Plain): string { return value.keep; }
function custom(value: Custom): string { return value.keep; }
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::SourceRejected,
        roots: &[
            Root {
                name: "plain",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "custom",
                want: Want::Rejected {
                    code: "R0501",
                    site: r####"value.keep"####,
                    related: r####"value: Custom"####,
                },
                graph: None,
            },
        ],
    },
}];

const O19: &[Source] = &[Source {
    text: r#"
import std::core::dispose as release;
type Holder = { view: &string; }
implement release(value: Holder): void { let seen = value.view; }
function ordered(seed: &string): void {
  let mut holder = Holder { view: seed };
  let source = "later";
  holder = Holder { view: &source };
}
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::Incomplete,
        roots: &[Root {
            name: "ordered",
            want: Want::Checked,
            graph: None,
        }],
    },
}];

const O20: &[Source] = &[Source {
    text: r#"
type Outer = { lock: LockGuard<i32>; value: i32; }
function render(outer: Outer): string { return `${outer.value}-${outer.value}`; }
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::Incomplete,
        roots: &[Root {
            name: "render",
            want: Want::Checked,
            graph: None,
        }],
    },
}];

const O22: &[Source] = &[
    Source {
        text: r#"
function aliased(owner: string): void {
  let view = &owner;
  let other = view;
  dispose(view);
  dispose(owner);
  let last = other;
}
function ended(owner: string): void {
  let view = &owner;
  let other = view;
  dispose(view);
  let last = other;
}
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::SourceRejected,
            roots: &[
                Root {
                    name: "aliased",
                    want: Want::Rejected {
                        code: "R0203",
                        site: r####"dispose(owner)"####,
                        related: r####"&owner"####,
                    },
                    graph: None,
                },
                Root {
                    name: "ended",
                    want: Want::Checked,
                    graph: None,
                },
            ],
        },
    },
    Source {
        text: r#"
function aliased(owner: string): void {
  let view = &owner;
  let other = view;
  dispose(owner);
  let last = other;
}
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::SourceRejected,
            roots: &[Root {
                name: "aliased",
                want: Want::Rejected {
                    code: "R0203",
                    site: r####"dispose(owner)"####,
                    related: r####"&owner"####,
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
function reused(owner: string): void {
  let view = &owner;
  dispose(view);
  let again = view;
}
function released(owner: string): void {
  let view = &owner;
  dispose(view);
  dispose(owner);
}
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::SourceRejected,
            roots: &[
                Root {
                    name: "released",
                    want: Want::Checked,
                    graph: None,
                },
                Root {
                    name: "reused",
                    want: Want::Rejected {
                        code: "R0200",
                        site: r####"view"####,
                        related: r####"dispose(view)"####,
                    },
                    graph: None,
                },
            ],
        },
    },
];

const O23: &[Source] = &[Source {
    text: r#"
function onlyOwned<T>(value: T): T where noBorrow(T) { return value; }
function generic<T>(value: T): T { return onlyOwned(value); }
function concrete(): i32 { return onlyOwned(1i32); }
"#,
    outcome: Outcome::Typed {
        completion: TypedCompletion::SourceRejected,
        signals: &[
            r####"finding R0302 @ onlyOwned(value)"####,
            r####"pending TypedInput @ onlyOwned(value)"####,
            r####"pending TypedInput @ return onlyOwned(value);"####,
        ],
    },
}];

const O24: &[Source] = &[Source {
    text: r#"
import std::routine::join;
function joined(input: &i32, other: &i32): [&i32, &i32] { return join([() => input, () => other]); }
function released(first: i32, second: i32): i32 {
  let [a, b] = joined(&first, &second);
  let retained = b;
  dispose(first);
  return *retained;
}
function afterUse(first: i32, second: i32): i32 {
  let [a, b] = joined(&first, &second);
  let retained = b;
  let value = *retained;
  dispose(first);
  return value;
}
function childLocal(input: &i32): [&i32, &i32] {
  return join([() => input, () => { let local = 2i32; return &local; }]);
}
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::SourceRejected,
        roots: &[
            Root {
                name: "joined",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "released",
                want: Want::Rejected {
                    code: "R0203",
                    site: r####"dispose(first)"####,
                    related: r####"&first"####,
                },
                graph: None,
            },
            Root {
                name: "afterUse",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "childLocal",
                want: Want::Rejected {
                    code: "R0202",
                    site: r####"return &local;"####,
                    related: r####"local"####,
                },
                graph: None,
            },
        ],
    },
}];

const EXCLUSIVE_WRITES_AT_PARENT: &[Source] = &[
    Source {
        text: r#"
function bump(value: &mut i64): void { *value += 1i64; }
"#,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[r####"pending Storage @ *value += 1i64;"####],
        },
    },
    Source {
        text: r#"
function bump(value: &i32): void { *value += 1i32; }
"#,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[
                r####"finding R0108 @ *value += 1i32;"####,
                r####"pending Storage @ *value += 1i32;"####,
            ],
        },
    },
    Source {
        text: r#"
function bump(value: &mut i32): void { *value = 1i32; }
"#,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[r####"pending Storage @ *value = 1i32;"####],
        },
    },
    Source {
        text: r#"
function bump(value: &mut i32): void { *value -= 1i32; }
"#,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[r####"pending Storage @ *value -= 1i32;"####],
        },
    },
    Source {
        text: r#"
function bump(value: &mut i32): void { *value *= 2i32; }
"#,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[r####"pending Storage @ *value *= 2i32;"####],
        },
    },
    Source {
        text: r#"
type Pair = { x: i32; y: i32 };
function bump(value: &mut Pair): void { value.x += 1i32; }
"#,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[r####"pending Storage @ value.x += 1i32;"####],
        },
    },
];

const EXCLUSIVE_WRITE_SIBLINGS: &[Source] = &[Source {
    text: r#"
function control(value: &mut i32): void { *value += 1i32; }
function groupedTarget(value: &mut i32): void { (*value) += 1i32; }
function groupedOperand(value: &mut i32): void { *value += (1i32); }
function groupedDescriptor(value: &mut i32): void { *(value) += 1i32; }
function scoped(value: &mut i32): void { { *value += 1i32; } }
function looped(value: &mut i32, flag: bool): void { while (flag) { *value += 1i32; } }
function dead(value: &mut i32): void { return; *value += 1i32; }
function computed(value: &mut i32, step: i32): void { *value += step; }
function viaLocal(value: &mut i32): void { let view = value; *view += 1i32; }
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::Incomplete,
        roots: &[
            Root {
                name: "control",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "groupedTarget",
                want: Want::Incomplete {
                    blocker: r####"(*value) += 1i32;"####,
                },
                graph: None,
            },
            Root {
                name: "groupedOperand",
                want: Want::Incomplete {
                    blocker: r####"*value += (1i32);"####,
                },
                graph: None,
            },
            Root {
                name: "groupedDescriptor",
                want: Want::Incomplete {
                    blocker: r####"*(value) += 1i32;"####,
                },
                graph: None,
            },
            Root {
                name: "scoped",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "looped",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "dead",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "computed",
                want: Want::Incomplete {
                    blocker: r####"*value += step;"####,
                },
                graph: None,
            },
            Root {
                name: "viaLocal",
                want: Want::Incomplete {
                    blocker: r####"*view += 1i32;"####,
                },
                graph: None,
            },
        ],
    },
}];

const CALL_FIELD_EQUALITY: &[Source] = &[Source {
    text: r#"
type Point = { x: i32; y: i32 };
type Outer = { inner: Point };
function mk(): Point { return Point { x: 2i32, y: 3i32 }; }
function wrap(): Outer { return Outer { inner: mk() }; }
function bare(): bool { return mk().x == 2i32; }
function grouped(): bool { return ((mk()).x) == (2i32); }
function both(): bool { return mk().x == mk().y; }
function viaLocal(n: i32): bool { return n == mk().x; }
function bound(): i32 { let n = mk().x; return n; }
function nested(): bool { return wrap().inner.x == 2i32; }
function dead(): bool { return false; return mk().x == 2i32; }
function looped(flag: bool): bool { while (flag) { return mk().x == 2i32; } return false; }
"#,
    outcome: Outcome::Receipt {
        graph: GraphCompletion::Incomplete,
        roots: &[
            Root {
                name: "mk",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "wrap",
                want: Want::Incomplete {
                    blocker: r####"Outer { inner: mk() }"####,
                },
                graph: None,
            },
            Root {
                name: "bare",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "grouped",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "both",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "viaLocal",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "bound",
                want: Want::Incomplete {
                    blocker: r####"mk().x"####,
                },
                graph: None,
            },
            Root {
                name: "nested",
                want: Want::Incomplete {
                    blocker: r####"wrap().inner.x == 2i32"####,
                },
                graph: None,
            },
            Root {
                name: "dead",
                want: Want::Checked,
                graph: None,
            },
            Root {
                name: "looped",
                want: Want::Checked,
                graph: None,
            },
        ],
    },
}];

#[test]
fn o01_shifted_point_checks_through_exclusive_deref_storage() {
    run(
        "rfc_cases::o01_shifted_point_checks_through_exclusive_deref_storage",
        O1,
    );
}

#[test]
fn o02_remembered_slot_carries_the_stored_source_to_the_caller() {
    run(
        "rfc_cases::o02_remembered_slot_carries_the_stored_source_to_the_caller",
        O2,
    );
}

#[test]
fn o03_identity_forwards_a_reference_and_its_roots_check_through_a_generic_call() {
    run(
        "rfc_cases::o03_identity_forwards_a_reference_and_its_roots_check_through_a_generic_call",
        O3,
    );
}

#[test]
fn o04_invalid_move_is_r0200() {
    run("rfc_cases::o04_invalid_move_is_r0200", O4);
}

#[test]
fn o05_disjoint_field_loans_check_through_local_field_descriptors() {
    run(
        "rfc_cases::o05_disjoint_field_loans_check_through_local_field_descriptors",
        O5,
    );
}

#[test]
fn o05_field_loan_conflicts_reject_and_disjoint_forms_check() {
    run(
        "rfc_cases::o05_field_loan_conflicts_reject_and_disjoint_forms_check",
        O5_LOANS,
    );
}

#[test]
fn o06_reborrowing_calls_check_through_exclusive_deref_storage() {
    run(
        "rfc_cases::o06_reborrowing_calls_check_through_exclusive_deref_storage",
        O6,
    );
}

#[test]
fn o01_unadmitted_exclusive_writes_keep_their_outcomes() {
    run(
        "rfc_cases::o01_unadmitted_exclusive_writes_keep_their_outcomes",
        EXCLUSIVE_WRITES_AT_PARENT,
    );
}

#[test]
fn o01_exclusive_i32_write_siblings_keep_their_screens() {
    run(
        "rfc_cases::o01_exclusive_i32_write_siblings_keep_their_screens",
        EXCLUSIVE_WRITE_SIBLINGS,
    );
}

#[test]
fn o01_call_field_equality_operands_check_and_siblings_keep_their_screens() {
    run(
        "rfc_cases::o01_call_field_equality_operands_check_and_siblings_keep_their_screens",
        CALL_FIELD_EQUALITY,
    );
}

#[test]
fn o07_overlapping_reference_fields_reject_r0201() {
    run(
        "rfc_cases::o07_overlapping_reference_fields_reject_r0201",
        O7,
    );
}

#[test]
fn o08_poisoned_slot_rejects_the_escape_of_a_callee_local() {
    run(
        "rfc_cases::o08_poisoned_slot_rejects_the_escape_of_a_callee_local",
        O8,
    );
}

#[test]
fn o09_retained_list_source_checks_forwarded_and_rejects_local() {
    run(
        "rfc_cases::o09_retained_list_source_checks_forwarded_and_rejects_local",
        O9,
    );
}

#[test]
fn o10_extracted_reference_checks_and_slot_reference_is_rejected() {
    run(
        "rfc_cases::o10_extracted_reference_checks_and_slot_reference_is_rejected",
        O10,
    );
}

#[test]
fn o10_extraction_siblings_keep_their_outcomes() {
    run(
        "rfc_cases::o10_extraction_siblings_keep_their_outcomes",
        O10_SIBLINGS,
    );
}

#[test]
fn o10_lookup_siblings_stay_incomplete() {
    run(
        "rfc_cases::o10_lookup_siblings_stay_incomplete",
        O10_LOOKUP_SIBLINGS,
    );
}

#[test]
fn o10_get_siblings_check_through_an_owned_list_borrow() {
    run(
        "rfc_cases::o10_get_siblings_check_through_an_owned_list_borrow",
        O10_GET_SIBLINGS,
    );
}

#[test]
fn o11_exclusive_return_view_rejects_whole_read_before_last_use() {
    run(
        "rfc_cases::o11_exclusive_return_view_rejects_whole_read_before_last_use",
        O11,
    );
}

#[test]
fn o11_unsupported_family_call_siblings_stay_incomplete_at_their_calls() {
    run(
        "rfc_cases::o11_unsupported_family_call_siblings_stay_incomplete_at_their_calls",
        O11_SIBLINGS,
    );
}

#[test]
fn o11_family_view_over_a_non_list_stays_incomplete() {
    installed(
        "rfc_cases::o11_family_view_over_a_non_list_stays_incomplete",
        |request| {
            o12::check_cases(
                &request,
                &[
                    o12::Case {
                        text: r####"
type Box = { x: i32 };
function viewOf<L>(item: L): &i32;
implement viewOf(item: &mut Box): &i32 { while (true) {} }
function nonList(input: Box): i32 {
  let mut owned = input;
  let view = viewOf(&mut owned);
  return *view;
}
"####,
                        graph: GraphCompletion::Incomplete,
                        roots: &[Root {
                            name: "nonList",
                            want: Want::Incomplete {
                                blocker: r####"viewOf(&mut owned)"####,
                            },
                            graph: None,
                        }],
                    },
                    o12::Case {
                        text: r####"
function viewOf<L>(item: L): &i32;
implement viewOf(item: &mut i32): &i32 { while (true) {} }
function scalar(input: i32): i32 {
  let mut owned = input;
  let view = viewOf(&mut owned);
  return *view;
}
"####,
                        graph: GraphCompletion::Incomplete,
                        roots: &[Root {
                            name: "scalar",
                            want: Want::Incomplete {
                                blocker: r####"viewOf(&mut owned)"####,
                            },
                            graph: None,
                        }],
                    },
                ],
            );
        },
    );
}

#[test]
fn decided_conjunction_left_stays_incomplete_at_the_conjunction() {
    installed(
        "rfc_cases::decided_conjunction_left_stays_incomplete_at_the_conjunction",
        |request| {
            o12::check_cases(
                &request,
                &[o12::Case {
                    text: r####"
function stop(): never { while (true) {} }
function id(x: i32): i32 { return x; }
function decidedLeft(a: i32, b: i32): bool { return id(if (true) stop() else 1i32) == b && a == b; }
"####,
                    graph: GraphCompletion::Incomplete,
                    roots: &[Root {
                        name: "decidedLeft",
                        want: Want::Incomplete {
                            blocker: r####"id(if (true) stop() else 1i32) == b && a == b"####,
                        },
                        graph: None,
                    }],
                }],
            );
        },
    );
}

#[test]
fn decided_conjunction_right_stays_incomplete_at_the_conjunction() {
    installed(
        "rfc_cases::decided_conjunction_right_stays_incomplete_at_the_conjunction",
        |request| {
            o12::check_cases(
                &request,
                &[o12::Case {
                    text: r####"
function stop(): never { while (true) {} }
function id(x: i32): i32 { return x; }
function decidedRight(a: i32, b: i32): bool { return a == b && id(if (true) stop() else 1i32) == b; }
"####,
                    graph: GraphCompletion::Incomplete,
                    roots: &[Root {
                        name: "decidedRight",
                        want: Want::Incomplete {
                            blocker: r####"a == b && id(if (true) stop() else 1i32) == b"####,
                        },
                        graph: None,
                    }],
                }],
            );
        },
    );
}

#[test]
fn o11_whole_list_uses_before_the_view_ends_do_not_check() {
    run(
        "rfc_cases::o11_whole_list_uses_before_the_view_ends_do_not_check",
        O11_NEGATIVES,
    );
}

#[test]
fn o12_borrowed_temporary_lives_through_its_statement_and_static_view_checks() {
    run(
        "rfc_cases::o12_borrowed_temporary_lives_through_its_statement_and_static_view_checks",
        O12,
    );
}

#[test]
fn o13_joined_retained_sources_reject_early_release() {
    run(
        "rfc_cases::o13_joined_retained_sources_reject_early_release",
        O13,
    );
}

#[test]
fn o13_plain_string_retained_contract_rejects_early_release() {
    run(
        "rfc_cases::o13_plain_string_retained_contract_rejects_early_release",
        O13_PLAIN,
    );
}

#[test]
fn o13_family_store_in_a_loop_rejects_and_after_the_last_use_checks() {
    run(
        "rfc_cases::o13_family_store_in_a_loop_rejects_and_after_the_last_use_checks",
        O13_FAMILY,
    );
}

#[test]
fn o13_unsupported_family_store_siblings_stay_incomplete_at_their_calls() {
    run(
        "rfc_cases::o13_unsupported_family_store_siblings_stay_incomplete_at_their_calls",
        O13_SIBLINGS,
    );
}

#[test]
fn o14_replacement_reaches_the_old_disposer_and_a_stale_view_rejects() {
    run(
        "rfc_cases::o14_replacement_reaches_the_old_disposer_and_a_stale_view_rejects",
        O14,
    );
}

#[test]
fn o15_counter_body_and_its_expectation_check() {
    run("rfc_cases::o15_counter_body_and_its_expectation_check", O15);
}

#[test]
fn o16_two_shared_jobs_check_through_the_join() {
    run("rfc_cases::o16_two_shared_jobs_check_through_the_join", O16);
}

#[test]
fn o17_exclusive_copy_and_repeated_once_reject() {
    run(
        "rfc_cases::o17_exclusive_copy_and_repeated_once_reject",
        O17,
    );
}

#[test]
fn o18_custom_disposer_rejects_field_extraction() {
    run(
        "rfc_cases::o18_custom_disposer_rejects_field_extraction",
        O18,
    );
}

#[test]
fn o19_cleanup_order_disposes_the_holder_before_its_source() {
    run(
        "rfc_cases::o19_cleanup_order_disposes_the_holder_before_its_source",
        O19,
    );
}

fn place_text(place: &Place<'_>, epilogue: Option<usize>) -> String {
    let root = if Some(place.root.node) == epilogue {
        "epilogue".to_string()
    } else {
        String::from_utf8_lossy(place.root.span.bytes()).into_owned()
    };
    match place.field() {
        Some(field) => format!("{root}.{}", field.name.as_deref().unwrap()),
        None => root,
    }
}

fn o19_sequence(mir: &Mir<'_>) -> Vec<(&'static str, String)> {
    let blocks = straight_blocks(mir, mir.entry);
    assert!(matches!(
        blocks.last().unwrap().terminator,
        Terminator::Return
    ));
    let mut epilogue = None;
    let mut events = Vec::new();
    for block in blocks {
        let text = |place: &Place<'_>| place_text(place, epilogue);
        match &block.operation {
            Operation::None => {}
            Operation::Initialize(place) => events.push(("init", text(place))),
            Operation::Copy { from, into } => events.push((
                "copy",
                match into {
                    Some(into) => format!("{} -> {}", text(from), text(into)),
                    None => text(from),
                },
            )),
            Operation::Borrow {
                source,
                holder,
                exclusive: false,
            } => events.push(("borrow", format!("{} -> {}", text(source), text(holder)))),
            Operation::Install { target, incoming } => {
                events.push(("install", format!("{} -> {}", text(incoming), text(target))))
            }
            Operation::Cleanup(actions) => {
                for action in actions {
                    if let Obligation::DeferDisposerFields { into, .. } = action {
                        epilogue = Some(into.root.node);
                    }
                    let text = |place: &Place<'_>| place_text(place, epilogue);
                    events.push(match action {
                        Obligation::EndStorage(place) => ("end", text(place)),
                        Obligation::Drop(place) => ("drop", text(place)),
                        Obligation::InvokeDisposer { operand, .. } => ("disposer", text(operand)),
                        Obligation::DeferDisposerFields { from, into } => {
                            ("defer", format!("{} -> {}", text(from), text(into)))
                        }
                        other => panic!("unexpected cleanup {other:?}"),
                    });
                }
            }
            other => panic!("unexpected operation {other:?}"),
        }
    }
    events
}

#[test]
fn o19_cleanup_sequence_disposes_the_holder_before_drop_source() {
    installed(
        "rfc_cases::o19_cleanup_sequence_disposes_the_holder_before_drop_source",
        |request| {
            fs::write(&request.entry, format!("{IMPORTS}\n{}", O19[0].text)).unwrap();
            let expected: Vec<(&str, String)> = [
                ("copy", "seed: &string -> holder.view"),
                ("init", "holder"),
                ("init", "source"),
                ("borrow", "source -> Holder { view: &source }.view"),
                ("init", "Holder { view: &source }"),
                ("disposer", "holder"),
                ("install", "Holder { view: &source } -> holder"),
                ("disposer", "holder"),
                ("drop", "source"),
                ("end", "seed: &string"),
            ]
            .into_iter()
            .map(|(kind, place)| (kind, place.to_string()))
            .collect();
            let active: Vec<(&str, String)> = [
                ("copy", "value: Holder.view -> seen"),
                ("end", "seen"),
                ("defer", "value: Holder -> epilogue"),
                ("end", "epilogue.view"),
                ("end", "epilogue"),
            ]
            .into_iter()
            .map(|(kind, place)| (kind, place.to_string()))
            .collect();
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                let graph = loader::load_installed(request).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().unwrap();
                let module = graph
                    .modules()
                    .iter()
                    .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                    .unwrap();
                let find = |kind, name: Option<&str>| {
                    module
                        .declarations
                        .iter()
                        .find(|d| {
                            d.id.kind == kind && (name.is_none() || d.name.as_deref() == name)
                        })
                        .unwrap()
                };
                let ordered = find(DeclarationKind::Function, Some("ordered"));
                let release = find(DeclarationKind::Implementation, None);
                let targeted = lower_body(&receipt, module, &ordered.id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                assert_eq!(targeted.completion(), Completion::Checked);
                let mir = targeted.mir().unwrap();
                assert_eq!(o19_sequence(mir), expected, "test_mode {test_mode}");
                let disposer = mir.disposer(&release.id).unwrap();
                assert_eq!(o19_sequence(disposer), active, "test_mode {test_mode}");

                let report = analyze_ownership(&receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes");
                let root = report
                    .roots()
                    .iter()
                    .find(|r| r.site().module == &module.key && r.site().node == ordered.node)
                    .unwrap();
                assert_eq!(root.ordinary_completion(), Completion::Checked);
                assert_eq!(
                    o19_sequence(root.ordinary_mir().unwrap()),
                    expected,
                    "test_mode {test_mode}"
                );
                let [frame] = report.active_disposers() else {
                    panic!("one active disposer, test_mode {test_mode}");
                };
                assert_eq!(frame.site().node, release.node);
                assert_eq!(frame.ordinary_completion(), Completion::Checked);
                assert_eq!(
                    o19_sequence(frame.ordinary_mir().unwrap()),
                    active,
                    "test_mode {test_mode}"
                );
            }
        },
    );
}

#[test]
fn o20_interpolation_reads_through_the_guard_owner_and_checks() {
    run(
        "rfc_cases::o20_interpolation_reads_through_the_guard_owner_and_checks",
        O20,
    );
}

#[test]
fn o21_guard_release_replacement_reports_r0500() {
    run(
        "rfc_cases::o21_guard_release_replacement_reports_r0500",
        O21,
    );
}

const O21: &[Source] = &[
    Source {
        text: r#"
import std::core::dispose as release;
import std::mutex::LockGuard;
type Payload = { id: i32; }
implement release(value: LockGuard<Payload>): void { }
"#,
        outcome: Outcome::Typed {
            completion: TypedCompletion::SourceRejected,
            signals: &[
                r####"overlap R0500 @ implement release(value: LockGuard<Payload>): void { } (related: mutex.rill implement<T> dispose(value: LockGuard<T>): void { releaseGuard(value); })"####,
            ],
        },
    },
    Source {
        text: r#"
import std::core::dispose as release;
import std::mutex::LockGuard;
type Payload = { id: i32; }
implement release(value: LockGuard<Payload>): void { let text = "a"; let view = &text; release(view); }
"#,
        outcome: Outcome::Typed {
            completion: TypedCompletion::SourceRejected,
            signals: &[
                r####"overlap R0500 @ implement release(value: LockGuard<Payload>): void { let text = \"a\"; let view = &text; release(view); } (related: mutex.rill implement<T> dispose(value: LockGuard<T>): void { releaseGuard(value); })"####,
            ],
        },
    },
    Source {
        text: r#"
import std::core::dispose as release;
import std::mutex::LockGuard;
type Payload = { id: i32; }
implement release(value: LockGuard<Payload>): void { }
function ended(owner: string): void {
  let view = &owner;
  release(view);
}
"#,
        outcome: Outcome::Typed {
            completion: TypedCompletion::SourceRejected,
            signals: &[
                r####"overlap R0500 @ implement release(value: LockGuard<Payload>): void { } (related: mutex.rill implement<T> dispose(value: LockGuard<T>): void { releaseGuard(value); })"####,
            ],
        },
    },
    Source {
        text: r#"
import std::core::dispose as release;
import std::mutex::LockGuard;
type Payload = { id: i32; }
implement release(value: LockGuard<Payload>): void { let mut text = "a"; let view = &mut text; release(view); }
"#,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[
                r####"obligation FamilySelection @ release(view)"####,
                r####"pending TypedInput @ release(view)"####,
                r####"overlap R0500 @ implement release(value: LockGuard<Payload>): void { let mut text = \"a\"; let view = &mut text; release(view); } (related: mutex.rill implement<T> dispose(value: LockGuard<T>): void { releaseGuard(value); })"####,
            ],
        },
    },
];

#[test]
fn o22_descriptor_disposal_ends_only_that_descriptor_and_owner_disposal_rejects() {
    run(
        "rfc_cases::o22_descriptor_disposal_ends_only_that_descriptor_and_owner_disposal_rejects",
        O22,
    );
}

#[test]
fn o23_generic_no_borrow_evidence_rejects_r0302() {
    run(
        "rfc_cases::o23_generic_no_borrow_evidence_rejects_r0302",
        O23,
    );
}

#[test]
fn o24_scoped_children_keep_caller_sources_and_native_has_no_source_form() {
    run(
        "rfc_cases::o24_scoped_children_keep_caller_sources_and_native_has_no_source_form",
        O24,
    );
}

const O19_NEIGHBOURS: &str = r#"
import std::core::dispose as release;
type Holder = { view: &string; }
implement release(value: Holder): void { let seen = value.view; }
type Exclusive = { view: &mut string; }
implement release(value: Exclusive): void {}
type Deep = { view: &&string; }
implement release(value: Deep): void {}
function scoped(seed: &string): void {
  let mut holder = Holder { view: seed };
  if (true) { let source = "inner"; holder = Holder { view: &source }; }
}
function early(seed: &string): void {
  let mut holder = Holder { view: seed };
  let source = "later";
  holder = Holder { view: &source };
  dispose(source);
}
function grouped(seed: &string): void {
  let mut holder = (Holder { view: (seed) });
  let source = "later";
  holder = (Holder { view: (&source) });
}
function looped(seed: &string, flag: bool): void {
  let mut holder = Holder { view: seed };
  let source = "later";
  while (flag) { holder = Holder { view: &source }; }
}
function exclusive(seed: string): void {
  let mut source = seed;
  let holder = Exclusive { view: &mut source };
}
function deep(seed: &string): void {
  let holder = Deep { view: &seed };
}
"#;

#[test]
fn o19_neighbours_reject_an_earlier_ending_source() {
    installed(
        "rfc_cases::o19_neighbours_reject_an_earlier_ending_source",
        |request| {
            fs::write(&request.entry, format!("{IMPORTS}\n{O19_NEIGHBOURS}")).unwrap();
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                let graph = loader::load_installed(request).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                assert_eq!(typed.completion(), TypedCompletion::Checked);
                let module = graph
                    .modules()
                    .iter()
                    .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                    .unwrap();
                check_receipt(
                    &format!("test_mode {test_mode}"),
                    &typed,
                    module,
                    GraphCompletion::SourceRejected,
                    &[
                        Root {
                            name: "scoped",
                            want: Want::Rejected {
                                code: "R0203",
                                site: r####"{ let source = \"inner\"; holder = Holder { view: &source }; }"####,
                                related: r####"&source"####,
                            },
                            graph: None,
                        },
                        Root {
                            name: "early",
                            want: Want::Rejected {
                                code: "R0203",
                                site: r####"dispose(source)"####,
                                related: r####"&source"####,
                            },
                            graph: None,
                        },
                        Root {
                            name: "grouped",
                            want: Want::Checked,
                            graph: None,
                        },
                        Root {
                            name: "looped",
                            want: Want::Checked,
                            graph: None,
                        },
                        Root {
                            name: "exclusive",
                            want: Want::Incomplete {
                                blocker: r####"holder"####,
                            },
                            graph: None,
                        },
                        Root {
                            name: "deep",
                            want: Want::Incomplete {
                                blocker: r####"holder"####,
                            },
                            graph: None,
                        },
                    ],
                );
            }
        },
    );
}

#[test]
fn o19_displacing_a_holder_with_a_disposer_reads_its_old_view() {
    probe(
        "rfc_cases::o19_displacing_a_holder_with_a_disposer_reads_its_old_view",
        r#"
            import std::core::dispose as release;
            type Holder = { view: &string; }
            implement release(value: Holder): void { let seen = value.view; }
            type Plain = { view: &string; }
            function displaced(seed: string, other: &string): void {
                let source = seed;
                let mut holder = Holder { view: &source };
                dispose(source);
                holder = Holder { view: other };
            }
            function displacedPlain(seed: string, other: &string): void {
                let source = seed;
                let mut holder = Plain { view: &source };
                dispose(source);
                holder = Plain { view: other };
            }
        "#,
        |_, module, receipt| {
            let lower = |name| {
                let decl = module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name))
                    .unwrap();
                lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes")
            };
            assert_eq!(lower("displacedPlain").completion(), Completion::Checked);
            let report = lower("displaced");
            assert_eq!(report.completion(), Completion::SourceRejected);
            let [finding] = report.findings() else {
                panic!("expected the displacement to read the old view")
            };
            assert_eq!(finding.code(), "R0203");
            assert_eq!(finding.site.span.bytes(), b"dispose(source)");
            assert_eq!(finding.related.span.bytes(), b"&source");
        },
    );
}

const FIELD_THROUGH_REFERENCE: &str = r####"
type Point = { x: i32; y: i32 };
function viaParam(view: &Point): i32 { return view.x; }
function afterLocals(view: &Point): i32 {
  let a = 1i32;
  let b = 2i32;
  let c = 3i32;
  return view.x;
}
"####;

#[test]
fn field_through_reference_checks_its_roots() {
    installed(
        "rfc_cases::field_through_reference_checks_its_roots",
        |request| {
            o12::check_cases(
                &request,
                &[const {
                    o12::Case {
                        text: FIELD_THROUGH_REFERENCE,
                        graph: GraphCompletion::Incomplete,
                        roots: &[
                            record_contents::checked("viaParam"),
                            record_contents::checked("afterLocals"),
                        ],
                    }
                }],
            );
        },
    );
}

const CALL_FIELD_SCRATCH: &str = r####"
type Point = { x: i32; y: i32 };
function a(): Point { return Point { x: 2i32, y: 3i32 }; }
function b(): Point { return Point { x: 2i32, y: 3i32 }; }
function same(): bool { return a().x == b().x; }
function one(): bool { return a().x == 2i32; }
function plain(n: i32): bool { return n == 2i32; }
"####;

#[test]
fn call_field_equality_checks_its_roots() {
    installed(
        "rfc_cases::call_field_equality_checks_its_roots",
        |request| {
            o12::check_cases(
                &request,
                &[const {
                    o12::Case {
                        text: CALL_FIELD_SCRATCH,
                        graph: GraphCompletion::Incomplete,
                        roots: &[
                            record_contents::checked("a"),
                            record_contents::checked("b"),
                            record_contents::checked("same"),
                            record_contents::checked("one"),
                            record_contents::checked("plain"),
                        ],
                    }
                }],
            );
        },
    );
}

#[test]
fn check_receipt_collects_every_mismatch_before_it_fails() {
    installed(
        "rfc_cases::check_receipt_collects_every_mismatch_before_it_fails",
        |request| {
            fs::write(
                &request.entry,
                format!("{IMPORTS}\nfunction first(): i32 {{ return 1i32; }}\n"),
            )
            .unwrap();
            let graph = loader::load_installed(request).unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            let roots = [Root {
                name: "first",
                want: Want::Incomplete { blocker: "never" },
                graph: None,
            }];
            let failure = panic::catch_unwind(AssertUnwindSafe(|| {
                check_receipt(
                    "whole",
                    &typed,
                    module,
                    GraphCompletion::SourceRejected,
                    &roots,
                );
            }))
            .expect_err("the wrong wants must fail");
            let message = failure.downcast_ref::<String>().unwrap();
            assert!(
                message.lines().any(|line| line.starts_with("whole: left "))
                    && message
                        .lines()
                        .any(|line| line.starts_with("whole, first: left ")),
                "{message}"
            );
        },
    );
}

#[test]
fn call_field_equality_ends_the_projected_results_after_the_comparison() {
    probe(
        "rfc_cases::call_field_equality_ends_the_projected_results_after_the_comparison",
        r#"
type Two = { x: i32; y: i32 };
function make(): Two { return Two { x: 1, y: 2 }; }
function eq(): bool { return make().x == make().y; }
"#,
        |_, module, receipt| {
            let decl = module
                .declarations
                .iter()
                .find(|d| d.name.as_deref() == Some("eq"))
                .unwrap();
            let target = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                .unwrap()
                .expect_finished("the body lowering finishes");
            assert_eq!(target.completion(), Completion::Checked);
            let path = outline(target.mir().unwrap());
            assert_eq!(
                path[..5],
                [
                    "Call @ make()",
                    "Copy @ make().x",
                    "Call @ make()",
                    "Copy @ make().y",
                    "EqualI32 @ make().x == make().y",
                ]
            );
            assert_eq!(
                path[5],
                format!(
                    "cleanup [{}] @ make().x == make().y",
                    ["end make()"; 6].join("; ")
                )
            );
        },
    );
}
