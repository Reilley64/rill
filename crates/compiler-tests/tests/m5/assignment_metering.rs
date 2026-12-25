use super::*;
use compiler::analysis::ownership::{GraphCompletion, analyze_ownership, lower_root};
use compiler::analysis::scalars::BodyOwner;
use compiler::loader::Declaration;

struct Sibling {
    name: &'static str,
    source: &'static str,
    blocked: &'static str,
}

const SIBLINGS: &[Sibling] = &[
    Sibling {
        name: "assignment through an exclusive deref",
        source: "let mut x = 1i32;\nlet r = &mut x;\n*r = 2i32;",
        blocked: "*r",
    },
    Sibling {
        name: "addition on a non-scalar local",
        source: "let mut p = 1u64;\nlet q = 2u64;\np += q;",
        blocked: "p += q;",
    },
    Sibling {
        name: "compound addition through an exclusive deref",
        source: "let mut x = 1i32;\nlet r = &mut x;\n*r += 1i32;",
        blocked: "*r += 1i32;",
    },
    Sibling {
        name: "compound addition on a grouped target",
        source: "let mut x = 1i32;\n(x) += 1i32;",
        blocked: "(x) += 1i32;",
    },
    Sibling {
        name: "compound addition on a non-scalar in a scope",
        source: "function f(): void {\n    let mut p = 1u64;\n    { p += 1u64; }\n}\nf();",
        blocked: "p += 1u64;",
    },
    Sibling {
        name: "compound addition on a non-scalar in a loop",
        source: "let mut go = true;\nlet mut p = 1u64;\nwhile (go) {\n    go = false;\n    p += 1u64;\n}",
        blocked: "p += 1u64;",
    },
    Sibling {
        name: "subtraction on a non-scalar local",
        source: "let mut p = 1u64;\nlet q = 2u64;\np -= q;",
        blocked: "p -= q;",
    },
    Sibling {
        name: "multiplication on a non-scalar local",
        source: "let mut p = 1u64;\nlet q = 2u64;\np *= q;",
        blocked: "p *= q;",
    },
    Sibling {
        name: "division on a non-scalar local",
        source: "let mut p = 1u64;\nlet q = 2u64;\np /= q;",
        blocked: "p /= q;",
    },
    Sibling {
        name: "remainder on a non-scalar local",
        source: "let mut p = 1u64;\nlet q = 2u64;\np %= q;",
        blocked: "p %= q;",
    },
    Sibling {
        name: "compound addition with an unsupported i32 operand",
        source: "let mut x = 1i32;\nx += x & 3i32;",
        blocked: "x += x & 3i32;",
    },
    Sibling {
        name: "compound subtraction with an unsupported i32 operand",
        source: "let mut x = 1i32;\nx -= x & 3i32;",
        blocked: "x -= x & 3i32;",
    },
    Sibling {
        name: "compound multiplication with an unsupported i32 operand",
        source: "let mut x = 1i32;\nx *= x & 3i32;",
        blocked: "x *= x & 3i32;",
    },
    Sibling {
        name: "compound division with an unsupported i32 operand",
        source: "let mut x = 1i32;\nx /= x & 3i32;",
        blocked: "x /= x & 3i32;",
    },
    Sibling {
        name: "compound remainder with an unsupported i32 operand",
        source: "let mut x = 1i32;\nx %= x & 3i32;",
        blocked: "x %= x & 3i32;",
    },
    Sibling {
        name: "grouped compound addition with an unsupported i32 operand",
        source: "let mut x = 1i32;\nx += (x & 3i32);",
        blocked: "x += (x & 3i32);",
    },
    Sibling {
        name: "scoped compound addition with an unsupported i32 operand",
        source: "function f(): void {\n    let mut x = 1i32;\n    { x += x & 3i32; }\n}\nf();",
        blocked: "x += x & 3i32;",
    },
    Sibling {
        name: "loop-wrapped compound addition with an unsupported i32 operand",
        source: "let mut go = true;\nlet mut x = 1i32;\nwhile (go) {\n    go = false;\n    x += x & 3i32;\n}",
        blocked: "x += x & 3i32;",
    },
];

#[test]
fn compound_assignment_siblings_stay_incomplete_at_their_sites() {
    let test = "assignment_metering::compound_assignment_siblings_stay_incomplete_at_their_sites";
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
            let owned = analyze_ownership(&receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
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
            let owned = analyze_ownership(&receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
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
    blocked: &'static str,
}

const REFUSED_OPERANDS: &[RefusedOperand] = &[
    RefusedOperand {
        name: "compound addition with a call operand whose argument is unsupported",
        source: "function h1(a: i32): i32 { return a; }\nlet mut x = 1i32;\nx += h1(x & 3i32);",
        blocked: "x += h1(x & 3i32);",
    },
    RefusedOperand {
        name: "compound addition with a negated call operand",
        source: "function h1(a: i32): i32 { return a; }\nlet mut x = 1i32;\nx += h1(-(x & 3i32));",
        blocked: "x += h1(-(x & 3i32));",
    },
    RefusedOperand {
        name: "compound subtraction with a grouped call operand",
        source: "function h1(a: i32): i32 { return a; }\nlet mut x = 1i32;\nx -= (h1(x & 3i32));",
        blocked: "x -= (h1(x & 3i32));",
    },
    RefusedOperand {
        name: "compound addition with a variable index read",
        source: "function f(xs: &List<i32>, i: u64): i32 {\n    let mut x = 1i32;\n    x += xs[i];\n    return x;\n}",
        blocked: "x += xs[i];",
    },
    RefusedOperand {
        name: "compound addition with a literal index read",
        source: "function f(xs: &List<i32>): i32 {\n    let mut x = 1i32;\n    x += xs[0u64];\n    return x;\n}",
        blocked: "x += xs[0u64];",
    },
];

fn grouped(text: &str, layers: usize) -> String {
    format!("{}{text}{}", "(".repeat(layers), ")".repeat(layers))
}

#[test]
fn a_refused_call_condition_stays_incomplete_at_its_site() {
    let test = "assignment_metering::a_refused_call_condition_stays_incomplete_at_its_site";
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
        let owned = analyze_ownership(&receipt, AnalysisLimits::default())
            .expect_finished("the ownership run finishes");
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
            let owned = analyze_ownership(&receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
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
    blocked: &'static str,
}

const REFUSED_CONDITIONS: &[RefusedCondition] = &[
    RefusedCondition {
        name: "a call condition whose argument is a nested refused call",
        source: "function g(a: i32): bool { return true; }\nfunction h1(a: i32): i32 { return a; }\nlet x = 1i32;\nif (g(h1(x & 3i32))) { let y = 1i32; }",
        blocked: "x & 3i32",
    },
    RefusedCondition {
        name: "a call condition whose argument is an index read",
        source: "function g(a: i32): bool { return true; }\nfunction f(xs: &List<i32>, i: u64): void {\n    if (g(xs[i])) { let y = 1i32; }\n}",
        blocked: "xs[i]",
    },
];

#[test]
fn a_dereference_compound_operand_is_checked_again() {
    let test = "assignment_metering::a_dereference_compound_operand_is_checked_again";
    installed(test, |request| {
        for (name, source) in [
            (
                "a shared-reference parameter deref",
                "function f(p: &i32): i32 {\n    let mut x = 1i32;\n    x += *p;\n    return x;\n}\nlet y = 2i32;\nlet r = f(&y);",
            ),
            (
                "a shared-reference local deref",
                "let y = 2i32;\nlet p = &y;\nlet mut x = 1i32;\nx += *p;",
            ),
            (
                "a grouped deref",
                "function f(p: &i32): i32 {\n    let mut x = 1i32;\n    x *= (*p);\n    return x;\n}\nlet y = 2i32;\nlet r = f(&y);",
            ),
            (
                "an exclusive-reference parameter deref",
                "function f(p: &mut i32): i32 {\n    let mut x = 1i32;\n    x += *p;\n    return x;\n}\nlet mut y = 2i32;\nlet r = f(&mut y);",
            ),
            (
                "an exclusive-reference local deref",
                "let mut y = 2i32;\nlet p = &mut y;\nlet mut x = 1i32;\nx += *p;",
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
            let owned = analyze_ownership(&receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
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

const ASSIGNMENT_FORMS: &[(&str, &str)] = &[
    ("assignment", "="),
    ("addition", "+="),
    ("subtraction", "-="),
    ("multiplication", "*="),
    ("division", "/="),
    ("remainder", "%="),
];

const LAYERS: usize = 3;

#[test]
fn grouped_assignment_values_are_deeper_than_their_bare_forms() {
    let test = "assignment_metering::grouped_assignment_values_are_deeper_than_their_bare_forms";
    installed(test, |request| {
        for &(name, op) in ASSIGNMENT_FORMS {
            let mut lowered = Vec::new();
            for layers in 0..LAYERS {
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
                lowered.push((
                    report.completion(),
                    report
                        .blocked_at()
                        .map(|site| String::from_utf8_lossy(site.span.bytes()).into_owned()),
                    report.statistics(),
                ));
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
    blocked: &'static str,
}

const BOOL_LOGIC_REFUSED_CALLERS: &[BoolLogicRefusedCaller] = &[
    BoolLogicRefusedCaller {
        name: "compound addition with a refused not-argument call",
        source: "function h(b: bool): i32 { return 2i32; }\nfunction f(a: u64): i32 { let mut x = 1i32; x += h(!(a == 2u64)); return x; }",
        blocked: "x += h(!(a == 2u64));",
    },
    BoolLogicRefusedCaller {
        name: "compound addition with a refused and-argument call",
        source: "function h(b: bool): i32 { return 2i32; }\nfunction f(a: u64): i32 { let mut x = 1i32; x += h(a == 2u64 && true); return x; }",
        blocked: "x += h(a == 2u64 && true);",
    },
];

#[test]
fn bool_logic_refused_callers_stay_incomplete_at_their_sites() {
    let test = "assignment_metering::bool_logic_refused_callers_stay_incomplete_at_their_sites";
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
    blocked: &'static str,
}

const CALL_FORM_REFUSED_CALLERS: &[CallFormRefusedCaller] = &[CallFormRefusedCaller {
    name: "if condition with a refused not-argument call",
    source: "function gb(b: bool): bool { return b; }\nfunction f(a: u64): bool { if (gb(!(a == 2u64))) { return true; } return false; }",
    blocked: "!(a == 2u64)",
}];

#[test]
fn call_form_refused_caller_stays_incomplete_at_its_site() {
    let test = "assignment_metering::call_form_refused_caller_stays_incomplete_at_its_site";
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
    blocked: &'static str,
}

const BOOL_LOGIC_CONTROL_FLOWS: &[BoolLogicControlFlow] = &[
    BoolLogicControlFlow {
        name: "if condition with refused conjunction",
        source: "function f(input: List<i32>): bool { if ((&input)[0u64] == 13i32 && true) { return true; } return false; }",
        blocked: "(&input)[0u64] == 13i32 && true",
    },
    BoolLogicControlFlow {
        name: "if condition with refused disjunction",
        source: "function f(input: List<i32>): bool { if ((&input)[0u64] == 13i32 || true) { return true; } return false; }",
        blocked: "(&input)[0u64] == 13i32 || true",
    },
    BoolLogicControlFlow {
        name: "while condition with refused conjunction",
        source: "function f(input: List<i32>): bool { let mut go = true; while ((&input)[0u64] == 13i32 && true) { go = false; } return go; }",
        blocked: "(&input)[0u64] == 13i32 && true",
    },
    BoolLogicControlFlow {
        name: "nested not with refused inner",
        source: "function f(): bool { return !(!(1i64 == 2i64)); }",
        blocked: "!(!(1i64 == 2i64))",
    },
    BoolLogicControlFlow {
        name: "not with refused conjunction",
        source: "function f(input: List<i32>): bool { return !((&input)[0u64] == 13i32 && true); }",
        blocked: "!((&input)[0u64] == 13i32 && true)",
    },
    BoolLogicControlFlow {
        name: "conjunction over call with refused not-argument",
        source: "function gb(b: bool): bool { return b; }\nfunction f(a: u64): bool { return gb(!(a == 2u64)) && true; }",
        blocked: "gb(!(a == 2u64)) && true",
    },
];

#[test]
fn bool_logic_control_flows_stay_incomplete_at_their_sites() {
    let test = "assignment_metering::bool_logic_control_flows_stay_incomplete_at_their_sites";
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
            let owned = analyze_ownership(&receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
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
