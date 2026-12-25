use super::*;

const OWNED_LIST_BORROWS: &[Source] = &[
    Source {
        text: r#"
import std::collection::get;
function text(items: List<string>): Option<&string> { return get(&items, 1u64); }
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "text",
                want: Want::Incomplete {
                    blocker: "items: List<string>",
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
import std::collection::get;
function number(items: List<i32>): Option<&i32> { return get(&items, 1u64); }
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "number",
                want: Want::Incomplete {
                    blocker: "get(&items, 1u64)",
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
import std::collection::get;
function view(items: List<&string>): Option<&&string> { return get(&items, 1u64); }
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "view",
                want: Want::Incomplete {
                    blocker: "items: List<&string>",
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
import std::collection::get;
function generic<U>(items: List<U>): Option<&U> { return get(&items, 1u64); }
"#,
        outcome: Outcome::Typed {
            completion: TypedCompletion::Incomplete,
            signals: &[r####"pending Containment @ items: List<U>"####],
        },
    },
    Source {
        text: r#"
import std::collection::first;
function head(items: List<string>): Option<&string> { return first(&items); }
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "head",
                want: Want::Incomplete {
                    blocker: "items: List<string>",
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
import std::collection::get;
function text(items: List<string>): Option<&string> { return get(&(items), 1u64); }
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "text",
                want: Want::Incomplete {
                    blocker: "items: List<string>",
                },
                graph: None,
            }],
        },
    },
    Source {
        text: r#"
import std::collection::get;
function text(items: List<string>): Option<&string> { return get(&((items)), 1u64); }
"#,
        outcome: Outcome::Receipt {
            graph: GraphCompletion::Incomplete,
            roots: &[Root {
                name: "text",
                want: Want::Incomplete {
                    blocker: "items: List<string>",
                },
                graph: None,
            }],
        },
    },
];

#[test]
fn a_borrow_of_an_owned_list_selects_the_family_for_every_element_type() {
    run(
        "rfc_cases::o10_owned_lists::a_borrow_of_an_owned_list_selects_the_family_for_every_element_type",
        OWNED_LIST_BORROWS,
    );
}
