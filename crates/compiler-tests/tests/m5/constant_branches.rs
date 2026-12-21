use super::output::programs;
use super::*;
use compiler::analysis::ownership::{GraphReport, RootReport, analyze_ownership};
use compiler::analysis::scalars::NodeFactKind;
use compiler::analysis::typed::TypedCompletion;
use compiler::parser::NodeKind;

const IMPORT: &str = "import std::{log, panic};\n";
const MOVED_TWICE: &str = "let s = \"a\"; log(s); log(s);";

fn application_roots<'a, 'g>(
    report: &'a GraphReport<'g>,
) -> impl Iterator<Item = &'a RootReport<'g>> {
    report.roots().iter().filter(|root| {
        root.site().module.origin == Origin::Application && root.site().module.path == "main.rill"
    })
}

fn assert_second_use_after_first(name: &str, source: &str, report: &GraphReport<'_>) {
    let [finding] = report.findings() else {
        panic!("{name}: expected one finding, got {:?}", report.findings())
    };
    let first = source.find("log(s)").unwrap() + "log(".len();
    let second = source.rfind("log(s)").unwrap() + "log(".len();
    assert_eq!(finding.code(), "R0200", "{name}");
    assert_eq!(finding.site.span.bytes(), b"s", "{name}");
    assert_eq!(finding.site.span.start(), second, "{name}");
    assert_eq!(finding.related.span.bytes(), b"s", "{name}");
    assert_eq!(finding.related.span.start(), first, "{name}");
    assert!(
        application_roots(report).any(|root| {
            root.completion() == Completion::SourceRejected && root.mir().is_none()
        }),
        "{name}"
    );
}

fn assert_region_not_analysed(name: &str, source: &str, region: &str, report: &GraphReport<'_>) {
    let start = source.rfind(region).unwrap();
    let end = start + region.len();
    assert!(report.findings().is_empty(), "{name}");
    let mut roots = 0;
    for root in application_roots(report) {
        roots += 1;
        assert_eq!(root.completion(), Completion::Checked, "{name}");
        let mir = root.mir().expect("the reachable code has MIR");
        for block in &mir.blocks {
            let span = block.site.span;
            assert!(
                span.start() < start || end <= span.start(),
                "{name}: MIR at {:?}",
                String::from_utf8_lossy(span.bytes())
            );
        }
    }
    assert!(roots >= 1, "{name}");
}

const CONSTANT_DEAD: [(&str, &str); 7] = [
    (
        "if (false)",
        "if (false) { let s = \"a\"; log(s); log(s); }\n",
    ),
    (
        "if ((false))",
        "if ((false)) { let s = \"a\"; log(s); log(s); }\n",
    ),
    (
        "the else of if (true)",
        "if (true) { log(\"a\"); } else { let s = \"a\"; log(s); log(s); }\n",
    ),
    (
        "after if (true) { return; }",
        "function f(): void { if (true) { return; } let s = \"a\"; log(s); log(s); }\nf();\n",
    ),
    (
        "a condition bound to false",
        "let never = false;\nif (never) { let s = \"a\"; log(s); log(s); }\n",
    ),
    (
        "while (false)",
        "while (false) { let s = \"a\"; log(s); log(s); }\n",
    ),
    (
        "the body of while (true)",
        "while (true) { let s = \"a\"; log(s); log(s); }\n",
    ),
];

#[test]
fn ownership_reports_a_use_after_move_in_a_branch_only_a_constant_condition_makes_dead() {
    let sources: Vec<String> = CONSTANT_DEAD
        .iter()
        .map(|(_, body)| format!("{IMPORT}{body}"))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "constant_branches::ownership_reports_a_use_after_move_in_a_branch_only_a_constant_condition_makes_dead",
        &sources,
        |index, _, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert_second_use_after_first(CONSTANT_DEAD[index].0, sources[index], &report);
        },
    );
}

const MOVED_THEN_LIVE_USE: [(&str, &str); 2] = [
    (
        "a move in if (false)",
        "let s = \"a\";\nif (false) { log(s); }\nlog(s);\n",
    ),
    (
        "a move in the else of if (true)",
        "let s = \"a\";\nif (true) { log(\"a\"); } else { log(s); }\nlog(s);\n",
    ),
];

#[test]
fn a_move_in_a_constant_dead_branch_counts_against_a_later_use_on_the_live_path() {
    let sources: Vec<String> = MOVED_THEN_LIVE_USE
        .iter()
        .map(|(_, body)| format!("{IMPORT}{body}"))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "constant_branches::a_move_in_a_constant_dead_branch_counts_against_a_later_use_on_the_live_path",
        &sources,
        |index, _, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert_second_use_after_first(MOVED_THEN_LIVE_USE[index].0, sources[index], &report);
        },
    );
}

const FEASIBLE_CONTROLS: [(&str, &str); 3] = [
    (
        "a move in a branch that can be taken",
        "let s = \"a\";\nlet c = true;\nif (c) { log(s); }\nlog(s);\n",
    ),
    (
        "a move on the only live edge of a constant condition",
        "let s = \"a\";\nif (true) { log(s); }\nlog(s);\n",
    ),
    (
        "a move in a loop that can run",
        "let s = \"a\";\nlet go = true;\nwhile (go) { log(s); break; }\nlog(s);\n",
    ),
];

#[test]
fn the_same_moves_in_feasible_branches_are_the_same_use_after_move() {
    let sources: Vec<String> = FEASIBLE_CONTROLS
        .iter()
        .map(|(_, body)| format!("{IMPORT}{body}"))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "constant_branches::the_same_moves_in_feasible_branches_are_the_same_use_after_move",
        &sources,
        |index, _, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert_second_use_after_first(FEASIBLE_CONTROLS[index].0, sources[index], &report);
        },
    );
}

struct Loop {
    name: &'static str,
    body: &'static str,
    analysed_after: bool,
}

const LOOPS: [Loop; 7] = [
    Loop {
        name: "while (true) with no break",
        body: "while (true) { log(\"x\"); }\n",
        analysed_after: false,
    },
    Loop {
        name: "while ((true)) with no break",
        body: "while ((true)) { log(\"x\"); }\n",
        analysed_after: false,
    },
    Loop {
        name: "while (((true))) with no break",
        body: "while (((true))) { log(\"x\"); }\n",
        analysed_after: false,
    },
    Loop {
        name: "while (true) with a break",
        body: "while (true) { break; }\n",
        analysed_after: true,
    },
    Loop {
        name: "while ((true)) with a break",
        body: "while ((true)) { break; }\n",
        analysed_after: true,
    },
    Loop {
        name: "while (true) whose inner loop breaks",
        body: "while (true) { while (true) { break; } }\n",
        analysed_after: false,
    },
    Loop {
        name: "a loop on a condition bound to true",
        body: "let always = true;\nwhile (always) { log(\"x\"); }\n",
        analysed_after: true,
    },
];

#[test]
fn only_the_token_true_with_no_break_makes_the_code_after_a_loop_unanalysed() {
    let sources: Vec<String> = LOOPS
        .iter()
        .map(|case| format!("{IMPORT}{}{MOVED_TWICE}\n", case.body))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "constant_branches::only_the_token_true_with_no_break_makes_the_code_after_a_loop_unanalysed",
        &sources,
        |index, _, receipt| {
            let case = &LOOPS[index];
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            if case.analysed_after {
                assert_second_use_after_first(case.name, sources[index], &report);
            } else {
                assert_region_not_analysed(case.name, sources[index], MOVED_TWICE, &report);
            }
        },
    );
}

#[test]
fn a_loop_on_a_constant_comparison_lowers_and_the_code_after_it_is_analysed() {
    let source = format!("{IMPORT}while (1i32 == 1i32) {{ log(\"x\"); }}\n{MOVED_TWICE}\n");
    programs(
        "constant_branches::a_loop_on_a_constant_comparison_lowers_and_the_code_after_it_is_analysed",
        &[source.as_str()],
        |_, _, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert_second_use_after_first("while (1i32 == 1i32)", &source, &report);
        },
    );
}

#[test]
fn a_loop_on_a_constant_expression_is_a_constant_condition_that_ownership_cannot_yet_lower() {
    let source = format!("{IMPORT}while (!false) {{ log(\"x\"); }}\n{MOVED_TWICE}\n");
    programs(
        "constant_branches::a_loop_on_a_constant_expression_is_a_constant_condition_that_ownership_cannot_yet_lower",
        &[source.as_str()],
        |_, _, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert!(report.findings().is_empty(), "while (!false)");
            let roots: Vec<_> = application_roots(&report)
                .filter(|root| root.completion() == Completion::Incomplete)
                .collect();
            let [root] = roots.as_slice() else {
                panic!("while (!false): expected one Incomplete root")
            };
            assert!(root.mir().is_none(), "while (!false)");
            assert_eq!(
                root.blocked_at().unwrap().span.bytes(),
                b"!false",
                "while (!false)"
            );
        },
    );
}

const CONSTANT_BOOL_MATCHES: [(&str, &str); 2] = [
    (
        "a match on true",
        "match (true) { true => { log(\"a\"); }, false => { let s = \"a\"; log(s); log(s); } };\n",
    ),
    (
        "a match on a condition bound to true",
        "let t = true;\nmatch (t) { true => { log(\"a\"); }, false => { let s = \"a\"; log(s); log(s); } };\n",
    ),
];

const CONSTANT_OPTION_MATCH: (&str, &str, &[u8]) = (
    "a match arm whose guard is false",
    "match (Option.Some(1i32)) { Option.Some(n) if false => { let s = \"a\"; log(s); log(s); }, _ => { log(\"x\"); } };\n",
    b"match (Option.Some(1i32)) { Option.Some(n) if false => { let s = \"a\"; log(s); log(s); }, _ => { log(\"x\"); } }",
);

#[test]
fn a_match_on_a_constant_bool_lowers_and_the_dead_arm_is_analysed() {
    for (name, body) in CONSTANT_BOOL_MATCHES {
        let source = format!("{IMPORT}{body}");
        programs(
            "constant_branches::a_match_on_a_constant_bool_lowers_and_the_dead_arm_is_analysed",
            &[source.as_str()],
            |_, _, receipt| {
                let report = analyze_ownership(receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes");
                assert_second_use_after_first(name, &source, &report);
            },
        );
    }
}

#[test]
fn an_option_match_arm_with_a_false_guard_stays_incomplete_at_the_match() {
    let (name, body, blocker) = CONSTANT_OPTION_MATCH;
    let source = format!("{IMPORT}{body}");
    probe_report(
        "constant_branches::an_option_match_arm_with_a_false_guard_stays_incomplete_at_the_match",
        &source,
        |_, _, typed| {
            let receipt = typed.receipt().expect(name);
            let report = analyze_ownership(&receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert!(report.findings().is_empty(), "{name}");
            let roots: Vec<_> = application_roots(&report)
                .filter(|root| root.completion() == Completion::Incomplete)
                .collect();
            let [root] = roots.as_slice() else {
                panic!("{name}: expected one Incomplete root")
            };
            assert!(root.mir().is_none(), "{name}");
            assert_eq!(root.blocked_at().unwrap().span.bytes(), blocker, "{name}");
        },
    );
}

const RE_INITIALISED_IN_DEAD_BRANCH: [(&str, &str); 3] = [
    (
        "if (false)",
        "let mut s = \"a\";\nlog(s);\nif (false) { s = \"b\"; }\nlog(s);\n",
    ),
    (
        "the else of if (true)",
        "let mut s = \"a\";\nlog(s);\nif (true) { log(\"a\"); } else { s = \"b\"; }\nlog(s);\n",
    ),
    (
        "while (false)",
        "let mut s = \"a\";\nlog(s);\nwhile (false) { s = \"b\"; }\nlog(s);\n",
    ),
];

#[test]
fn a_constant_dead_branch_grants_nothing_to_live_code() {
    let sources: Vec<String> = RE_INITIALISED_IN_DEAD_BRANCH
        .iter()
        .map(|(_, body)| format!("{IMPORT}{body}"))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "constant_branches::a_constant_dead_branch_grants_nothing_to_live_code",
        &sources,
        |index, _, receipt| {
            let name = RE_INITIALISED_IN_DEAD_BRANCH[index].0;
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert_second_use_after_first(name, sources[index], &report);
        },
    );
}

struct Reach {
    name: &'static str,
    body: &'static str,
    ownership_skips: bool,
    typed_unreachable: bool,
}

const MARKER: &str = "{marker}";

const REACH: [Reach; 16] = [
    Reach {
        name: "after a return",
        body: "function f(): void { return; {marker} }\nf();\n",
        ownership_skips: true,
        typed_unreachable: true,
    },
    Reach {
        name: "after a panic",
        body: "panic(\"boom\");\n{marker}\n",
        ownership_skips: true,
        typed_unreachable: true,
    },
    Reach {
        name: "after while (true) with no break",
        body: "while (true) { log(\"x\"); }\n{marker}\n",
        ownership_skips: true,
        typed_unreachable: true,
    },
    Reach {
        name: "after while ((true)) with no break",
        body: "while ((true)) { log(\"x\"); }\n{marker}\n",
        ownership_skips: true,
        typed_unreachable: true,
    },
    Reach {
        name: "after while (true) whose inner loop breaks",
        body: "while (true) { while (true) { break; } }\n{marker}\n",
        ownership_skips: true,
        typed_unreachable: true,
    },
    Reach {
        name: "after while (true) with a break",
        body: "while (true) { break; }\n{marker}\n",
        ownership_skips: false,
        typed_unreachable: false,
    },
    Reach {
        name: "after a loop on a condition bound to true with a break",
        body: "let always = true;\nwhile (always) { break; }\n{marker}\n",
        ownership_skips: false,
        typed_unreachable: false,
    },
    Reach {
        name: "after a loop on a condition bound to true",
        body: "let always = true;\nwhile (always) { log(\"x\"); }\n{marker}\n",
        ownership_skips: false,
        typed_unreachable: true,
    },
    Reach {
        name: "in while (false)",
        body: "while (false) { {marker} }\n",
        ownership_skips: false,
        typed_unreachable: true,
    },
    Reach {
        name: "in if (false)",
        body: "if (false) { {marker} }\n",
        ownership_skips: false,
        typed_unreachable: true,
    },
    Reach {
        name: "in a condition bound to false",
        body: "let never = false;\nif (never) { {marker} }\n",
        ownership_skips: false,
        typed_unreachable: true,
    },
    Reach {
        name: "in the else of if (true)",
        body: "if (true) { log(\"a\"); } else { {marker} }\n",
        ownership_skips: false,
        typed_unreachable: true,
    },
    Reach {
        name: "after if (true) { return; }",
        body: "function f(): void { if (true) { return; } {marker} }\nf();\n",
        ownership_skips: false,
        typed_unreachable: true,
    },
    Reach {
        name: "after if (true) with no else",
        body: "if (true) { log(\"a\"); }\n{marker}\n",
        ownership_skips: false,
        typed_unreachable: false,
    },
    Reach {
        name: "in a condition bound to true",
        body: "let always = true;\nif (always) { {marker} }\n",
        ownership_skips: false,
        typed_unreachable: false,
    },
    Reach {
        name: "after branches that all return",
        body: "function f(c: bool): void { if (c) { return; } else { return; } {marker} }\nf(true);\n",
        ownership_skips: true,
        typed_unreachable: true,
    },
];

fn typed_unreachable(module: &loader::Module, typed: &TypedReport<'_>, marker: usize) -> bool {
    let nodes = &module.syntax.nodes;
    let mut parent = vec![None; nodes.len()];
    for (id, node) in nodes.iter().enumerate() {
        for &child in &node.children {
            parent[child] = Some(id);
        }
    }
    let facts = |node: usize| typed.bodies().node(module, node).unwrap();
    let normal = |node: usize| facts(node).is_none_or(|facts| facts.flow.normal);
    let boolean = |node: usize| match facts(node).map(|facts| &facts.kind) {
        Some(NodeFactKind::Expression(expression)) => expression.boolean,
        _ => None,
    };
    let can_be_true = |node: usize| boolean(node).is_none_or(|set| set.can_be_true());
    let can_be_false = |node: usize| boolean(node).is_none_or(|set| set.can_be_false());
    let mut node = marker;
    while let Some(above) = parent[node] {
        let children = &nodes[above].children;
        match nodes[above].kind {
            NodeKind::Block | NodeKind::Module => {
                let earlier = children.iter().take_while(|&&child| child != node);
                if earlier.into_iter().any(|&child| !normal(child)) {
                    return true;
                }
            }
            NodeKind::IfStatement => {
                if node == children[1] && !can_be_true(children[0]) {
                    return true;
                }
                if children.get(2) == Some(&node) && !can_be_false(children[0]) {
                    return true;
                }
            }
            NodeKind::While => {
                if node == children[1] && !can_be_true(children[0]) {
                    return true;
                }
            }
            NodeKind::Function => break,
            _ => {}
        }
        node = above;
    }
    false
}

#[test]
fn ownership_never_skips_a_region_typed_flow_considers_reachable() {
    let sources: Vec<String> = REACH
        .iter()
        .map(|case| format!("{IMPORT}{}", case.body.replace(MARKER, MOVED_TWICE)))
        .collect();
    for (case, source) in REACH.iter().zip(&sources) {
        let test =
            "constant_branches::ownership_never_skips_a_region_typed_flow_considers_reachable";
        probe_report(test, source, |_, module, typed| {
            assert_eq!(
                typed.completion(),
                TypedCompletion::Checked,
                "{}",
                case.name
            );
            let marker = module
                .syntax
                .nodes
                .iter()
                .position(|node| {
                    matches!(node.kind, NodeKind::Binding { .. })
                        && node.span.bytes().starts_with(b"let s = ")
                })
                .unwrap_or_else(|| panic!("{}: no marker", case.name));
            let receipt = typed.receipt().unwrap();
            let report = analyze_ownership(&receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            for root in application_roots(&report) {
                assert_ne!(root.completion(), Completion::Incomplete, "{}", case.name);
            }
            let ownership_skips = report.findings().is_empty();
            let typed_unreachable = typed_unreachable(module, typed, marker);
            assert_eq!(ownership_skips, case.ownership_skips, "{}", case.name);
            assert_eq!(typed_unreachable, case.typed_unreachable, "{}", case.name);
            assert!(
                !ownership_skips || typed_unreachable,
                "{}: ownership skips a region typed flow reaches",
                case.name
            );
        });
    }
}

fn nested_blocks(layers: usize) -> String {
    format!("{}return;{}", "{ ".repeat(layers), " }".repeat(layers))
}

#[test]
fn the_divergence_walk_pays_for_each_node_and_each_layer_and_screens_before_it_pays() {
    let deep = nested_blocks(40);
    let cases: [(&str, &str, (usize, usize, usize)); 8] = [
        ("one returning block", "{ return; }", (1934, 42, 3)),
        (
            "blocks nested four deep",
            "{ { { { return; } } } }",
            (1961, 48, 6),
        ),
        ("blocks nested forty deep", &deep, (2285, 120, 42)),
        (
            "an if and else that both return",
            "if (c) { return; } else { return; }",
            (1996, 69, 4),
        ),
        (
            "an if and else that both return, nested",
            "if (c) { { return; } } else { if (c) { return; } else { return; } }",
            (2086, 103, 6),
        ),
        ("while (true)", "while (true) { }", (1988, 73, 4)),
        ("while (((true)))", "while (((true))) { }", (2000, 75, 6)),
        ("while (c), not a literal", "while (c) { }", (2171, 160, 4)),
    ];
    for (name, body, pinned) in cases {
        let source = format!("function f(c: bool): void {{ {body} let after = 1i32; }}\n");
        probe_with_typed(
            "constant_branches::the_divergence_walk_pays_for_each_node_and_each_layer_and_screens_before_it_pays",
            &source,
            |_, module, receipt, _| {
                let id = &module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some("f"))
                    .unwrap()
                    .id;
                let run_raw = |limits| lower_body(receipt, module, id, limits).unwrap();
                let run = |limits| run_raw(limits).expect_finished("the body lowering finishes");
                let report = run(AnalysisLimits::default());
                assert_eq!(report.completion(), Completion::Checked, "{name}");
                let spent = report.statistics();
                crate::limit::assert_triple(&report, pinned, name);
                let exact = AnalysisLimits {
                    max_work: spent.work,
                    max_entries: spent.entries,
                    max_depth: spent.max_depth,
                };
                assert_eq!(run(exact).statistics(), spent, "{name}");
                for short in [
                    AnalysisLimits {
                        max_work: exact.max_work - 1,
                        ..exact
                    },
                    AnalysisLimits {
                        max_entries: exact.max_entries - 1,
                        ..exact
                    },
                    AnalysisLimits {
                        max_depth: exact.max_depth - 1,
                        ..exact
                    },
                ] {
                    crate::limit::assert_body_limit(&run_raw(short));
                }
            },
        );
    }
}

#[test]
fn a_nest_of_blocks_pays_the_divergence_walk_once_per_node() {
    let source: String = [10, 20, 40]
        .iter()
        .map(|layers| {
            format!(
                "function f{layers}(c: bool): void {{ {} let after = 1i32; }}\n",
                nested_blocks(*layers)
            )
        })
        .collect();
    probe_with_typed(
        "constant_branches::a_nest_of_blocks_pays_the_divergence_walk_once_per_node",
        &source,
        |_, module, receipt, _| {
            let measure = |layers: usize| {
                let name = format!("f{layers}");
                let id = &module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some(name.as_str()))
                    .unwrap()
                    .id;
                let run_raw = |limits| lower_body(receipt, module, id, limits).unwrap();
                let run = |limits| run_raw(limits).expect_finished("the body lowering finishes");
                let report = run(AnalysisLimits::default());
                assert_eq!(report.completion(), Completion::Checked, "{layers} layers");
                let exact = report.statistics();
                let limits = AnalysisLimits {
                    max_work: exact.work,
                    max_entries: exact.entries,
                    max_depth: exact.max_depth,
                };
                assert_eq!(run(limits).statistics(), exact, "{layers} layers");
                for short in [
                    AnalysisLimits {
                        max_work: limits.max_work - 1,
                        ..limits
                    },
                    AnalysisLimits {
                        max_entries: limits.max_entries - 1,
                        ..limits
                    },
                    AnalysisLimits {
                        max_depth: limits.max_depth - 1,
                        ..limits
                    },
                ] {
                    crate::limit::assert_body_limit(&run_raw(short));
                }
                exact
            };
            let (ten, twenty, forty) = (measure(10), measure(20), measure(40));
            assert_eq!(
                forty.work - twenty.work,
                2 * (twenty.work - ten.work),
                "work grows by the same amount per layer"
            );
            assert_eq!(
                forty.entries - twenty.entries,
                2 * (twenty.entries - ten.entries),
                "entries grow by the same amount per layer"
            );
            assert_eq!(forty.max_depth - twenty.max_depth, 20);
            assert_eq!(twenty.max_depth - ten.max_depth, 10);
        },
    );
}

const REVISITED_NESTS: [(&str, &str); 8] = [
    ("blocks nested four deep", "{ { { { return; } } } }"),
    (
        "an if and else nested in blocks",
        "{ { if (c) { return; } else { { return; } } } }",
    ),
    (
        "a loop on the token true in blocks",
        "{ { while (true) { } } }",
    ),
    (
        "a grouped loop on the token true in blocks",
        "{ { while (((true))) { } } }",
    ),
    (
        "a block in the body of a loop on the token true",
        "while (true) { { { return; } } }",
    ),
    (
        "blocks after a binding",
        "let kept = 1i32; { { { return; } } }",
    ),
    (
        "blocks in the body of a loop on a condition",
        "while (c) { { { return; } } }",
    ),
    (
        "a diverging if inside a diverging if",
        "if (c) { if (c) { return; } else { return; } } else { { return; } }",
    ),
];

#[test]
fn a_node_the_divergence_table_serves_again_is_reached_from_the_depth_that_filled_it() {
    for (name, body) in REVISITED_NESTS {
        let source = format!("function f(c: bool): void {{ {body} let after = 1i32; }}\n");
        probe_with_typed(
            "constant_branches::a_node_the_divergence_table_serves_again_is_reached_from_the_depth_that_filled_it",
            &source,
            |_, module, receipt, _| {
                let id = &module
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some("f"))
                    .unwrap()
                    .id;
                let report = lower_body(receipt, module, id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                assert_eq!(report.completion(), Completion::Checked, "{name}");
            },
        );
    }
}
