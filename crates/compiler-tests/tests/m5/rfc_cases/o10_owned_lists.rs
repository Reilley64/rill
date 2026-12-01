use super::*;

const OWNED_LIST_BORROWS: &[Source] = &[
    Source {
        text: r#"
import std::collection::get;
function text(items: List<string>): Option<&string> { return get(&items, 1u64); }
"#,
        outcome: Outcome::Receipt {
            typed_stats: (437711, 56205, 12),
            graph: (GraphCompletion::Incomplete, (187774, 4266, 5)),
            pre_equality_graph: None,
            roots: &[Root {
                name: "text",
                want: Want::Incomplete {
                    blocker: "items: List<string>",
                },
                graph: None,
                stats: (1869, 13, 0),
            }],
        },
    },
    Source {
        text: r#"
import std::collection::get;
function number(items: List<i32>): Option<&i32> { return get(&items, 1u64); }
"#,
        outcome: Outcome::Receipt {
            typed_stats: (437687, 56205, 12),
            graph: (GraphCompletion::Incomplete, (187803, 4272, 5)),
            pre_equality_graph: None,
            roots: &[Root {
                name: "number",
                want: Want::Incomplete {
                    blocker: "get(&items, 1u64)",
                },
                graph: None,
                stats: (1898, 19, 2),
            }],
        },
    },
    Source {
        text: r#"
import std::collection::get;
function view(items: List<&string>): Option<&&string> { return get(&items, 1u64); }
"#,
        outcome: Outcome::Receipt {
            typed_stats: (437819, 56243, 12),
            graph: (GraphCompletion::Incomplete, (187898, 4268, 5)),
            pre_equality_graph: None,
            roots: &[Root {
                name: "view",
                want: Want::Incomplete {
                    blocker: "items: List<&string>",
                },
                graph: None,
                stats: (1873, 15, 0),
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
            stats: (433754, 55416, 12),
        },
    },
    Source {
        text: r#"
import std::collection::first;
function head(items: List<string>): Option<&string> { return first(&items); }
"#,
        outcome: Outcome::Receipt {
            typed_stats: (437150, 56038, 12),
            graph: (GraphCompletion::Incomplete, (187712, 4265, 5)),
            pre_equality_graph: None,
            roots: &[Root {
                name: "head",
                want: Want::Incomplete {
                    blocker: "items: List<string>",
                },
                graph: None,
                stats: (1867, 12, 0),
            }],
        },
    },
    Source {
        text: r#"
import std::collection::get;
function text(items: List<string>): Option<&string> { return get(&(items), 1u64); }
"#,
        outcome: Outcome::Receipt {
            typed_stats: (437526, 56166, 12),
            graph: (GraphCompletion::Incomplete, (187836, 4267, 5)),
            pre_equality_graph: None,
            roots: &[Root {
                name: "text",
                want: Want::Incomplete {
                    blocker: "items: List<string>",
                },
                graph: None,
                stats: (1871, 14, 0),
            }],
        },
    },
    Source {
        text: r#"
import std::collection::get;
function text(items: List<string>): Option<&string> { return get(&((items)), 1u64); }
"#,
        outcome: Outcome::Receipt {
            typed_stats: (437585, 56181, 12),
            graph: (GraphCompletion::Incomplete, (187898, 4268, 5)),
            pre_equality_graph: None,
            roots: &[Root {
                name: "text",
                want: Want::Incomplete {
                    blocker: "items: List<string>",
                },
                graph: None,
                stats: (1873, 15, 0),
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

#[test]
fn the_typed_caps_before_the_owned_list_borrow_now_give_resource_limit() {
    installed(
        "rfc_cases::o10_owned_lists::the_typed_caps_before_the_owned_list_borrow_now_give_resource_limit",
        |request| {
            let pinned = [
                (0, (433906, 55359, 12)),
                (1, (433882, 55359, 12)),
                (2, (434002, 55397, 12)),
                (3, (433579, 55388, 12)),
                (5, (433647, 55294, 12)),
                (6, (433706, 55309, 12)),
            ];
            for (index, pinned) in pinned {
                let source = &OWNED_LIST_BORROWS[index];
                fs::write(&request.entry, format!("{IMPORTS}\n{}", source.text)).unwrap();
                for test_mode in [false, true] {
                    let request = InstalledRequest {
                        test_mode,
                        ..request.clone()
                    };
                    let graph = loader::load_installed(request).unwrap();
                    let (old, _) = limits(statistics(pinned));
                    crate::limit::assert_typed_limit(&analyze_typed(&graph, old));
                }
            }
        },
    );
}
