use super::roots::assert_limits;
use super::*;
use compiler::analysis::ownership::{GraphCompletion, analyze_ownership, lower_root};
use compiler::analysis::scalars::BodyOwner;
use compiler::loader::Declaration;

type Triple = (usize, usize, usize);

struct Sibling {
    name: &'static str,
    source: &'static str,
    parent: Triple,
    blocked: &'static str,
}

const SIBLINGS: &[Sibling] = &[
    Sibling {
        name: "assignment through an exclusive deref",
        source: "let mut x = 1i32;\nlet r = &mut x;\n*r = 2i32;",
        parent: (190_610, 4_989, 5),
        blocked: "*r",
    },
    Sibling {
        name: "addition on a non-scalar local",
        source: "let mut p = 1u64;\nlet q = 2u64;\np += q;",
        parent: (190_483, 4_987, 5),
        blocked: "p += q;",
    },
    Sibling {
        name: "compound addition through an exclusive deref",
        source: "let mut x = 1i32;\nlet r = &mut x;\n*r += 1i32;",
        parent: (190_607, 4_989, 5),
        blocked: "*r += 1i32;",
    },
    Sibling {
        name: "compound addition on a grouped target",
        source: "let mut x = 1i32;\n(x) += 1i32;",
        parent: (190_411, 4_981, 5),
        blocked: "(x) += 1i32;",
    },
    Sibling {
        name: "compound addition on a non-scalar in a scope",
        source: "function f(): void {\n    let mut p = 1u64;\n    { p += 1u64; }\n}\nf();",
        parent: (190_983, 5_024, 5),
        blocked: "p += 1u64;",
    },
    Sibling {
        name: "compound addition on a non-scalar in a loop",
        source: "let mut go = true;\nlet mut p = 1u64;\nwhile (go) {\n    go = false;\n    p += 1u64;\n}",
        parent: (190_860, 4_994, 5),
        blocked: "p += 1u64;",
    },
    Sibling {
        name: "subtraction on a non-scalar local",
        source: "let mut p = 1u64;\nlet q = 2u64;\np -= q;",
        parent: (190_483, 4_987, 5),
        blocked: "p -= q;",
    },
    Sibling {
        name: "multiplication on a non-scalar local",
        source: "let mut p = 1u64;\nlet q = 2u64;\np *= q;",
        parent: (190_483, 4_987, 5),
        blocked: "p *= q;",
    },
    Sibling {
        name: "division on a non-scalar local",
        source: "let mut p = 1u64;\nlet q = 2u64;\np /= q;",
        parent: (190_483, 4_987, 5),
        blocked: "p /= q;",
    },
    Sibling {
        name: "remainder on a non-scalar local",
        source: "let mut p = 1u64;\nlet q = 2u64;\np %= q;",
        parent: (190_483, 4_987, 5),
        blocked: "p %= q;",
    },
    Sibling {
        name: "compound addition with an unsupported i32 operand",
        source: "let mut x = 1i32;\nx += x & 3i32;",
        parent: (190_473, 4_982, 5),
        blocked: "x += x & 3i32;",
    },
    Sibling {
        name: "compound subtraction with an unsupported i32 operand",
        source: "let mut x = 1i32;\nx -= x & 3i32;",
        parent: (190_473, 4_982, 5),
        blocked: "x -= x & 3i32;",
    },
    Sibling {
        name: "compound multiplication with an unsupported i32 operand",
        source: "let mut x = 1i32;\nx *= x & 3i32;",
        parent: (190_473, 4_982, 5),
        blocked: "x *= x & 3i32;",
    },
    Sibling {
        name: "compound division with an unsupported i32 operand",
        source: "let mut x = 1i32;\nx /= x & 3i32;",
        parent: (190_473, 4_982, 5),
        blocked: "x /= x & 3i32;",
    },
    Sibling {
        name: "compound remainder with an unsupported i32 operand",
        source: "let mut x = 1i32;\nx %= x & 3i32;",
        parent: (190_473, 4_982, 5),
        blocked: "x %= x & 3i32;",
    },
    Sibling {
        name: "grouped compound addition with an unsupported i32 operand",
        source: "let mut x = 1i32;\nx += (x & 3i32);",
        parent: (190_535, 4_983, 5),
        blocked: "x += (x & 3i32);",
    },
    Sibling {
        name: "scoped compound addition with an unsupported i32 operand",
        source: "function f(): void {\n    let mut x = 1i32;\n    { x += x & 3i32; }\n}\nf();",
        parent: (191_107, 5_026, 5),
        blocked: "x += x & 3i32;",
    },
    Sibling {
        name: "loop-wrapped compound addition with an unsupported i32 operand",
        source: "let mut go = true;\nlet mut x = 1i32;\nwhile (go) {\n    go = false;\n    x += x & 3i32;\n}",
        parent: (190_984, 4_996, 5),
        blocked: "x += x & 3i32;",
    },
];

#[test]
fn compound_assignment_siblings_keep_their_parent_caps_and_sites() {
    let test = "assignment_metering::compound_assignment_siblings_keep_their_parent_caps_and_sites";
    installed(test, |request| {
        for sibling in SIBLINGS {
            fs::write(
                &request.entry,
                format!("{}\n{}\n", super::IMPORTS, sibling.source),
            )
            .unwrap();
            let graph = loader::load_installed(InstalledRequest {
                test_mode: false,
                ..request.clone()
            })
            .unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let receipt = typed
                .receipt()
                .unwrap_or_else(|| panic!("{}: no typed receipt", sibling.name));
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            let caps = AnalysisLimits {
                max_work: sibling.parent.0,
                max_entries: sibling.parent.1,
                max_depth: sibling.parent.2,
            };
            let owned = analyze_ownership(&receipt, caps)
                .expect_finished(&format!("{} keeps its parent 2bdc7368 cap", sibling.name));
            assert_eq!(
                owned.completion(),
                GraphCompletion::Incomplete,
                "{}",
                sibling.name
            );
            let roots: Vec<_> = owned
                .roots()
                .iter()
                .filter(|root| root.site().module == &module.key)
                .collect();
            assert!(!roots.is_empty(), "{}", sibling.name);
            for root in roots {
                assert_eq!(
                    root.ordinary_completion(),
                    Completion::Incomplete,
                    "{}",
                    sibling.name
                );
                assert!(root.ordinary_mir().is_none(), "{}", sibling.name);
                assert_eq!(
                    root.blocked_at().unwrap().span.bytes(),
                    sibling.blocked.as_bytes(),
                    "{}",
                    sibling.name
                );
            }
        }
        for sibling in REFUSED_OPERANDS {
            fs::write(
                &request.entry,
                format!("{}\n{}\n", super::IMPORTS, sibling.source),
            )
            .unwrap();
            let graph = loader::load_installed(InstalledRequest {
                test_mode: false,
                ..request.clone()
            })
            .unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let receipt = typed
                .receipt()
                .unwrap_or_else(|| panic!("{}: no typed receipt", sibling.name));
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            let caps = AnalysisLimits {
                max_work: sibling.parent.0,
                max_entries: sibling.parent.1,
                max_depth: sibling.parent.2,
            };
            let owned = analyze_ownership(&receipt, caps)
                .expect_finished(&format!("{} keeps its parent 2bdc7368 cap", sibling.name));
            assert_eq!(
                owned.completion(),
                GraphCompletion::Incomplete,
                "{}",
                sibling.name
            );
            let roots: Vec<_> = owned
                .roots()
                .iter()
                .filter(|root| root.site().module == &module.key)
                .collect();
            assert!(!roots.is_empty(), "{}", sibling.name);
            let refused: Vec<_> = roots
                .iter()
                .copied()
                .filter(|root| root.ordinary_completion() == Completion::Incomplete)
                .collect();
            let [root] = refused.as_slice() else {
                panic!("{}: expected one Incomplete application root", sibling.name)
            };
            assert!(root.ordinary_mir().is_none(), "{}", sibling.name);
            assert_eq!(
                root.blocked_at().unwrap().span.bytes(),
                sibling.blocked.as_bytes(),
                "{}",
                sibling.name
            );
            for root in roots
                .iter()
                .copied()
                .filter(|root| root.ordinary_completion() != Completion::Incomplete)
            {
                assert_eq!(
                    root.ordinary_completion(),
                    Completion::Checked,
                    "{}",
                    sibling.name
                );
                assert!(root.ordinary_mir().is_some(), "{}", sibling.name);
            }
        }
    });
}

struct RefusedOperand {
    name: &'static str,
    source: &'static str,
    parent: Triple,
    blocked: &'static str,
}

const REFUSED_OPERANDS: &[RefusedOperand] = &[
    RefusedOperand {
        name: "compound addition with a call operand whose argument is unsupported",
        source: "function h1(a: i32): i32 { return a; }\nlet mut x = 1i32;\nx += h1(x & 3i32);",
        parent: (191_184, 5_059, 5),
        blocked: "x += h1(x & 3i32);",
    },
    RefusedOperand {
        name: "compound addition with a negated call operand",
        source: "function h1(a: i32): i32 { return a; }\nlet mut x = 1i32;\nx += h1(-(x & 3i32));",
        parent: (191_308, 5_061, 5),
        blocked: "x += h1(-(x & 3i32));",
    },
    RefusedOperand {
        name: "compound subtraction with a grouped call operand",
        source: "function h1(a: i32): i32 { return a; }\nlet mut x = 1i32;\nx -= (h1(x & 3i32));",
        parent: (191_246, 5_060, 5),
        blocked: "x -= (h1(x & 3i32));",
    },
    RefusedOperand {
        name: "compound addition with a variable index read",
        source: "function f(xs: &List<i32>, i: u64): i32 {\n    let mut x = 1i32;\n    x += xs[i];\n    return x;\n}",
        parent: (191_142, 5_015, 5),
        blocked: "x += xs[i];",
    },
    RefusedOperand {
        name: "compound addition with a literal index read",
        source: "function f(xs: &List<i32>): i32 {\n    let mut x = 1i32;\n    x += xs[0u64];\n    return x;\n}",
        parent: (191_072, 5_010, 5),
        blocked: "x += xs[0u64];",
    },
];

fn grouped(text: &str, layers: usize) -> String {
    format!("{}{text}{}", "(".repeat(layers), ")".repeat(layers))
}

#[test]
fn a_refused_call_condition_keeps_its_parent_cap_and_site() {
    let test = "assignment_metering::a_refused_call_condition_keeps_its_parent_cap_and_site";
    installed(test, |request| {
        fs::write(
            &request.entry,
            format!(
                "{}\n{}\n",
                super::IMPORTS,
                "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g(x & 3i32)) { let y = 1i32; }"
            ),
        )
        .unwrap();
        let graph = loader::load_installed(InstalledRequest {
            test_mode: false,
            ..request.clone()
        })
        .unwrap();
        let typed = analyze_typed(&graph, AnalysisLimits::default())
            .expect_finished("the typed run finishes");
        let receipt = typed
            .receipt()
            .unwrap_or_else(|| panic!("{test}: no typed receipt"));
        let module = graph
            .modules()
            .iter()
            .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
            .unwrap();
        let caps = AnalysisLimits {
            max_work: 191_332,
            max_entries: 5_072,
            max_depth: 6,
        };
        let owned = analyze_ownership(&receipt, caps)
            .expect_finished("the refused call condition keeps its parent 2bdc7368 cap");
        assert_eq!(owned.completion(), GraphCompletion::Incomplete, "{test}");
        let roots: Vec<_> = owned
            .roots()
            .iter()
            .filter(|root| {
                root.site().module == &module.key
                    && root.ordinary_completion() == Completion::Incomplete
            })
            .collect();
        let [root] = roots.as_slice() else {
            panic!("{test}: expected one Incomplete application root")
        };
        assert!(root.ordinary_mir().is_none(), "{test}");
        assert_eq!(
            root.blocked_at().unwrap().span.bytes(),
            b"x & 3i32",
            "{test}"
        );
        for sibling in REFUSED_CONDITIONS {
            fs::write(
                &request.entry,
                format!("{}\n{}\n", super::IMPORTS, sibling.source),
            )
            .unwrap();
            let graph = loader::load_installed(InstalledRequest {
                test_mode: false,
                ..request.clone()
            })
            .unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let receipt = typed
                .receipt()
                .unwrap_or_else(|| panic!("{}: no typed receipt", sibling.name));
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            let caps = AnalysisLimits {
                max_work: sibling.parent.0,
                max_entries: sibling.parent.1,
                max_depth: sibling.parent.2,
            };
            let owned = analyze_ownership(&receipt, caps)
                .expect_finished(&format!("{} keeps its parent 2bdc7368 cap", sibling.name));
            assert_eq!(
                owned.completion(),
                GraphCompletion::Incomplete,
                "{}",
                sibling.name
            );
            let roots: Vec<_> = owned
                .roots()
                .iter()
                .filter(|root| {
                    root.site().module == &module.key
                        && root.ordinary_completion() == Completion::Incomplete
                })
                .collect();
            let [root] = roots.as_slice() else {
                panic!("{}: expected one Incomplete application root", sibling.name)
            };
            assert!(root.ordinary_mir().is_none(), "{}", sibling.name);
            assert_eq!(
                root.blocked_at().unwrap().span.bytes(),
                sibling.blocked.as_bytes(),
                "{}",
                sibling.name
            );
        }
    });
}

struct RefusedCondition {
    name: &'static str,
    source: &'static str,
    parent: Triple,
    blocked: &'static str,
}

const REFUSED_CONDITIONS: &[RefusedCondition] = &[
    RefusedCondition {
        name: "a call condition whose argument is a nested refused call",
        source: "function g(a: i32): bool { return true; }\nfunction h1(a: i32): i32 { return a; }\nlet x = 1i32;\nif (g(h1(x & 3i32))) { let y = 1i32; }",
        parent: (192_051, 5_153, 8),
        blocked: "x & 3i32",
    },
    RefusedCondition {
        name: "a call condition whose argument is an index read",
        source: "function g(a: i32): bool { return true; }\nfunction f(xs: &List<i32>, i: u64): void {\n    if (g(xs[i])) { let y = 1i32; }\n}",
        parent: (191_735, 5_092, 6),
        blocked: "xs[i]",
    },
];

#[test]
fn a_dereference_compound_operand_is_checked_again() {
    let test = "assignment_metering::a_dereference_compound_operand_is_checked_again";
    installed(test, |request| {
        for (name, source, at_a23b1497) in [
            (
                "a shared-reference parameter deref",
                "function f(p: &i32): i32 {\n    let mut x = 1i32;\n    x += *p;\n    return x;\n}\nlet y = 2i32;\nlet r = f(&y);",
                (192_064, 5_319, 6),
            ),
            (
                "a shared-reference local deref",
                "let y = 2i32;\nlet p = &y;\nlet mut x = 1i32;\nx += *p;",
                (191_173, 5_197, 5),
            ),
            (
                "a grouped deref",
                "function f(p: &i32): i32 {\n    let mut x = 1i32;\n    x *= (*p);\n    return x;\n}\nlet y = 2i32;\nlet r = f(&y);",
                (192_127, 5_320, 6),
            ),
            (
                "an exclusive-reference parameter deref",
                "function f(p: &mut i32): i32 {\n    let mut x = 1i32;\n    x += *p;\n    return x;\n}\nlet mut y = 2i32;\nlet r = f(&mut y);",
                (192_064, 5_319, 6),
            ),
            (
                "an exclusive-reference local deref",
                "let mut y = 2i32;\nlet p = &mut y;\nlet mut x = 1i32;\nx += *p;",
                (191_172, 5_197, 5),
            ),
        ] {
            fs::write(&request.entry, format!("{}\n{}\n", super::IMPORTS, source)).unwrap();
            let graph = loader::load_installed(InstalledRequest {
                test_mode: false,
                ..request.clone()
            })
            .unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let receipt = typed
                .receipt()
                .unwrap_or_else(|| panic!("{name}: no typed receipt"));
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            let caps = AnalysisLimits {
                max_work: at_a23b1497.0,
                max_entries: at_a23b1497.1,
                max_depth: at_a23b1497.2,
            };
            let owned = analyze_ownership(&receipt, caps)
                .expect_finished(&format!("{name} keeps its a23b1497 cap"));
            crate::limit::assert_triple(&owned, at_a23b1497, name);
            let roots: Vec<_> = owned
                .roots()
                .iter()
                .filter(|root| root.site().module == &module.key)
                .collect();
            assert!(!roots.is_empty(), "{name}");
            for root in roots {
                assert_eq!(root.ordinary_completion(), Completion::Checked, "{name}");
                assert!(root.ordinary_mir().is_some(), "{name}");
            }
        }
    });
}

fn declaration<'g>(module: &'g loader::Module, name: &str) -> &'g Declaration {
    module
        .declarations
        .iter()
        .find(|d| d.name.as_deref() == Some(name))
        .unwrap()
}

const COMPOUND_LADDER: [Triple; LAYERS] = [(2227, 188, 3), (2230, 189, 4), (2233, 190, 5)];

const ASSIGNMENT_FORMS: &[(&str, &str, [Triple; LAYERS])] = &[
    (
        "assignment",
        "=",
        [(2244, 196, 3), (2249, 197, 4), (2254, 198, 5)],
    ),
    ("addition", "+=", COMPOUND_LADDER),
    ("subtraction", "-=", COMPOUND_LADDER),
    ("multiplication", "*=", COMPOUND_LADDER),
    ("division", "/=", COMPOUND_LADDER),
    ("remainder", "%=", COMPOUND_LADDER),
];

const LAYERS: usize = 3;

#[test]
fn grouped_assignment_values_are_deeper_than_their_bare_forms() {
    let test = "assignment_metering::grouped_assignment_values_are_deeper_than_their_bare_forms";
    installed(test, |request| {
        for &(name, op, pins) in ASSIGNMENT_FORMS {
            let mut lowered = Vec::new();
            for (layers, pin) in pins.iter().copied().enumerate() {
                let source = format!(
                    "function f(): i32 {{\n    let mut x = 1i32;\n    let y = 2i32;\n    x {op} {};\n    return x;\n}}\n",
                    grouped("y", layers)
                );
                fs::write(&request.entry, format!("{}\n{source}", super::IMPORTS)).unwrap();
                let graph = loader::load_installed(InstalledRequest {
                    test_mode: false,
                    ..request.clone()
                })
                .unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed
                    .receipt()
                    .unwrap_or_else(|| panic!("{name} at {layers} layer(s): no typed receipt"));
                let module = graph
                    .modules()
                    .iter()
                    .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                    .unwrap();
                let id = &declaration(module, "f").id;
                let owner = BodyOwner::Declaration(id);
                let report = lower_root(&receipt, module, owner, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the root lowering finishes");
                assert_eq!(report.completion(), Completion::Checked, "{name}");
                assert_limits(&receipt, module, owner, &report, pin);
                lowered.push((
                    report.completion(),
                    report
                        .blocked_at()
                        .map(|site| String::from_utf8_lossy(site.span.bytes()).into_owned()),
                    report.statistics(),
                ));
            }
            if crate::limit::reporting() {
                continue;
            }
            for (layers, (completion, blocker, stats)) in lowered.iter().enumerate().skip(1) {
                assert_eq!(*completion, lowered[0].0, "{name} at {layers} layer(s)");
                assert_eq!(
                    blocker.as_deref(),
                    lowered[0].1.as_deref(),
                    "{name} at {layers} layer(s)"
                );
                assert_eq!(
                    stats.max_depth,
                    lowered[0].2.max_depth + layers,
                    "{name} at {layers} layer(s)"
                );
            }
        }
    });
}

struct BoolLogicRefusedCaller {
    name: &'static str,
    source: &'static str,
    figure: Triple,
    blocked: &'static str,
}

const BOOL_LOGIC_REFUSED_CALLERS: &[BoolLogicRefusedCaller] = &[
    BoolLogicRefusedCaller {
        name: "compound addition with a refused not-argument call",
        source: "function h(b: bool): i32 { return 2i32; }\nfunction f(a: u64): i32 { let mut x = 1i32; x += h(!(a == 2u64)); return x; }",
        figure: (191_776, 5_086, 5),
        blocked: "x += h(!(a == 2u64));",
    },
    BoolLogicRefusedCaller {
        name: "compound addition with a refused and-argument call",
        source: "function h(b: bool): i32 { return 2i32; }\nfunction f(a: u64): i32 { let mut x = 1i32; x += h(a == 2u64 && true); return x; }",
        figure: (191_776, 5_086, 5),
        blocked: "x += h(a == 2u64 && true);",
    },
];

#[test]
fn bool_logic_refused_callers_are_measured_at_their_new_figures() {
    let test = "assignment_metering::bool_logic_refused_callers_are_measured_at_their_new_figures";
    installed(test, |request| {
        for caller in BOOL_LOGIC_REFUSED_CALLERS {
            fs::write(
                &request.entry,
                format!("{}\n{}\n", super::IMPORTS, caller.source),
            )
            .unwrap();
            let graph = loader::load_installed(InstalledRequest {
                test_mode: false,
                ..request.clone()
            })
            .unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let receipt = typed
                .receipt()
                .unwrap_or_else(|| panic!("{}: no typed receipt", caller.name));
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            let owned = analyze_ownership(&receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            crate::limit::assert_triple(&owned, caller.figure, caller.name);
            let measured = owned.statistics();
            let exact = AnalysisLimits {
                max_work: measured.work,
                max_entries: measured.entries,
                max_depth: measured.max_depth,
            };
            for short in [
                exact.max_work.checked_sub(1).map(|work| AnalysisLimits {
                    max_work: work,
                    ..exact
                }),
                exact
                    .max_entries
                    .checked_sub(1)
                    .map(|entries| AnalysisLimits {
                        max_entries: entries,
                        ..exact
                    }),
                exact.max_depth.checked_sub(1).map(|depth| AnalysisLimits {
                    max_depth: depth,
                    ..exact
                }),
            ]
            .into_iter()
            .flatten()
            {
                let limited = analyze_ownership(&receipt, short);
                crate::limit::assert_graph_limit(&limited);
            }
            let roots: Vec<_> = owned
                .roots()
                .iter()
                .filter(|root| root.site().module == &module.key)
                .collect();
            assert!(!roots.is_empty(), "{}", caller.name);
            let incomplete_roots: Vec<_> = roots
                .iter()
                .filter(|root| root.ordinary_completion() == Completion::Incomplete)
                .collect();
            assert!(
                !incomplete_roots.is_empty(),
                "{}: no Incomplete roots",
                caller.name
            );
            for root in incomplete_roots {
                assert_eq!(
                    root.blocked_at().unwrap().span.bytes(),
                    caller.blocked.as_bytes(),
                    "{}",
                    caller.name
                );
            }
        }
    });
}

struct CallFormRefusedCaller {
    name: &'static str,
    source: &'static str,
    figure: Triple,
    blocked: &'static str,
}

const CALL_FORM_REFUSED_CALLERS: &[CallFormRefusedCaller] = &[CallFormRefusedCaller {
    name: "if condition with a refused not-argument call",
    source: "function gb(b: bool): bool { return b; }\nfunction f(a: u64): bool { if (gb(!(a == 2u64))) { return true; } return false; }",
    figure: (191_790, 5_086, 6),
    blocked: "!(a == 2u64)",
}];

#[test]
fn call_form_refused_caller_is_measured_at_its_new_figure() {
    let test = "assignment_metering::call_form_refused_caller_is_measured_at_its_new_figure";
    installed(test, |request| {
        for caller in CALL_FORM_REFUSED_CALLERS {
            fs::write(
                &request.entry,
                format!("{}\n{}\n", super::IMPORTS, caller.source),
            )
            .unwrap();
            let graph = loader::load_installed(InstalledRequest {
                test_mode: false,
                ..request.clone()
            })
            .unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let receipt = typed
                .receipt()
                .unwrap_or_else(|| panic!("{}: no typed receipt", caller.name));
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            let owned = analyze_ownership(&receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            crate::limit::assert_triple(&owned, caller.figure, caller.name);
            let measured = owned.statistics();
            let exact = AnalysisLimits {
                max_work: measured.work,
                max_entries: measured.entries,
                max_depth: measured.max_depth,
            };
            for short in [
                exact.max_work.checked_sub(1).map(|work| AnalysisLimits {
                    max_work: work,
                    ..exact
                }),
                exact
                    .max_entries
                    .checked_sub(1)
                    .map(|entries| AnalysisLimits {
                        max_entries: entries,
                        ..exact
                    }),
                exact.max_depth.checked_sub(1).map(|depth| AnalysisLimits {
                    max_depth: depth,
                    ..exact
                }),
            ]
            .into_iter()
            .flatten()
            {
                let limited = analyze_ownership(&receipt, short);
                crate::limit::assert_graph_limit(&limited);
            }
            let roots: Vec<_> = owned
                .roots()
                .iter()
                .filter(|root| root.site().module == &module.key)
                .collect();
            assert!(!roots.is_empty(), "{}", caller.name);
            let incomplete_roots: Vec<_> = roots
                .iter()
                .filter(|root| root.ordinary_completion() == Completion::Incomplete)
                .collect();
            assert!(
                !incomplete_roots.is_empty(),
                "{}: no Incomplete roots",
                caller.name
            );
            for root in incomplete_roots {
                assert_eq!(
                    root.blocked_at().unwrap().span.bytes(),
                    caller.blocked.as_bytes(),
                    "{}",
                    caller.name
                );
            }
        }
    });
}

struct BoolLogicControlFlow {
    name: &'static str,
    source: &'static str,
    parent: Triple,
    blocked: &'static str,
}

const BOOL_LOGIC_CONTROL_FLOWS: &[BoolLogicControlFlow] = &[
    BoolLogicControlFlow {
        name: "if condition with refused conjunction",
        source: "function f(input: List<i32>): bool { if ((&input)[0u64] == 13i32 && true) { return true; } return false; }",
        parent: (191_400, 5_010, 5),
        blocked: "(&input)[0u64] == 13i32 && true",
    },
    BoolLogicControlFlow {
        name: "if condition with refused disjunction",
        source: "function f(input: List<i32>): bool { if ((&input)[0u64] == 13i32 || true) { return true; } return false; }",
        parent: (191_404, 5_011, 5),
        blocked: "(&input)[0u64] == 13i32 || true",
    },
    BoolLogicControlFlow {
        name: "while condition with refused conjunction",
        source: "function f(input: List<i32>): bool { let mut go = true; while ((&input)[0u64] == 13i32 && true) { go = false; } return go; }",
        parent: (191_604, 5_024, 5),
        blocked: "(&input)[0u64] == 13i32 && true",
    },
    BoolLogicControlFlow {
        name: "nested not with refused inner",
        source: "function f(): bool { return !(!(1i64 == 2i64)); }",
        parent: (190_800, 4_990, 5),
        blocked: "!(!(1i64 == 2i64))",
    },
    BoolLogicControlFlow {
        name: "not with refused conjunction",
        source: "function f(input: List<i32>): bool { return !((&input)[0u64] == 13i32 && true); }",
        parent: (191_199, 5_002, 5),
        blocked: "!((&input)[0u64] == 13i32 && true)",
    },
    BoolLogicControlFlow {
        name: "conjunction over call with refused not-argument",
        source: "function gb(b: bool): bool { return b; }\nfunction f(a: u64): bool { return gb(!(a == 2u64)) && true; }",
        parent: (191_581, 5_074, 5),
        blocked: "gb(!(a == 2u64)) && true",
    },
];

#[test]
fn bool_logic_control_flows_are_measured_at_their_parent_figures() {
    let test = "assignment_metering::bool_logic_control_flows_are_measured_at_their_parent_figures";
    installed(test, |request| {
        for flow in BOOL_LOGIC_CONTROL_FLOWS {
            fs::write(
                &request.entry,
                format!("{}\n{}\n", super::IMPORTS, flow.source),
            )
            .unwrap();
            let graph = loader::load_installed(InstalledRequest {
                test_mode: false,
                ..request.clone()
            })
            .unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let receipt = typed
                .receipt()
                .unwrap_or_else(|| panic!("{}: no typed receipt", flow.name));
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            let caps = AnalysisLimits {
                max_work: flow.parent.0,
                max_entries: flow.parent.1,
                max_depth: flow.parent.2,
            };
            let owned = analyze_ownership(&receipt, caps)
                .expect_finished(&format!("{} keeps its parent cap", flow.name));
            crate::limit::assert_triple(&owned, flow.parent, flow.name);
            let measured = owned.statistics();
            let exact = AnalysisLimits {
                max_work: measured.work,
                max_entries: measured.entries,
                max_depth: measured.max_depth,
            };
            for short in [
                exact.max_work.checked_sub(1).map(|work| AnalysisLimits {
                    max_work: work,
                    ..exact
                }),
                exact
                    .max_entries
                    .checked_sub(1)
                    .map(|entries| AnalysisLimits {
                        max_entries: entries,
                        ..exact
                    }),
                exact.max_depth.checked_sub(1).map(|depth| AnalysisLimits {
                    max_depth: depth,
                    ..exact
                }),
            ]
            .into_iter()
            .flatten()
            {
                let limited = analyze_ownership(&receipt, short);
                crate::limit::assert_graph_limit(&limited);
            }
            assert_eq!(
                owned.completion(),
                GraphCompletion::Incomplete,
                "{}",
                flow.name
            );
            let roots: Vec<_> = owned
                .roots()
                .iter()
                .filter(|root| root.site().module == &module.key)
                .collect();
            assert!(!roots.is_empty(), "{}", flow.name);
            let incomplete_roots: Vec<_> = roots
                .iter()
                .filter(|root| root.ordinary_completion() == Completion::Incomplete)
                .collect();
            assert!(
                !incomplete_roots.is_empty(),
                "{}: no Incomplete roots",
                flow.name
            );
            for root in incomplete_roots {
                assert_eq!(
                    root.blocked_at().unwrap().span.bytes(),
                    flow.blocked.as_bytes(),
                    "{}",
                    flow.name
                );
            }
        }
    });
}
