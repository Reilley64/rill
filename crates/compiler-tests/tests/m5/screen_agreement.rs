use super::*;
use compiler::analysis::ownership::analyze_ownership;

type Triple = (usize, usize, usize);

struct Agreement {
    name: &'static str,
    source: &'static str,
    at_a23b1497: Option<Triple>,
}

const AGREEMENTS: &[Agreement] = &[
    Agreement {
        name: "a literal operand",
        source: "let mut x = 1i32;\nx += 2i32;",
        at_a23b1497: Some((190_592, 5_100, 5)),
    },
    Agreement {
        name: "a local operand",
        source: "let y = 2i32;\nlet mut x = 1i32;\nx += y;",
        at_a23b1497: Some((190_715, 5_094, 5)),
    },
    Agreement {
        name: "a field operand",
        source: "type P = { v: i32 };\nlet p = P { v: 2 };\nlet mut x = 1i32;\nx += p.v;",
        at_a23b1497: Some((191_431, 5_245, 5)),
    },
    Agreement {
        name: "a call operand",
        source: "function h(): i32 { return 2i32; }\nlet mut x = 1i32;\nx += h();",
        at_a23b1497: Some((191_173, 5_145, 5)),
    },
    Agreement {
        name: "a nested arithmetic operand",
        source: "let mut x = 1i32;\nx += x + 1i32;",
        at_a23b1497: Some((190_831, 5_156, 5)),
    },
    Agreement {
        name: "a comparison operand",
        source: "let mut x = 1i32;\nx += x == 1i32;",
        at_a23b1497: None,
    },
    Agreement {
        name: "a shared borrow operand",
        source: "let y = 2i32;\nlet mut x = 1i32;\nx += &y;",
        at_a23b1497: None,
    },
    Agreement {
        name: "an exclusive borrow operand",
        source: "let mut y = 2i32;\nlet mut x = 1i32;\nx += &mut y;",
        at_a23b1497: None,
    },
    Agreement {
        name: "a dereference operand",
        source: "let y = 2i32;\nlet p = &y;\nlet mut x = 1i32;\nx += *p;",
        at_a23b1497: Some((191_173, 5_197, 5)),
    },
    Agreement {
        name: "a grouped operand",
        source: "let mut x = 1i32;\nx += ((2i32));",
        at_a23b1497: Some((190_718, 5_102, 5)),
    },
    Agreement {
        name: "a literal call-condition argument",
        source: "function g(a: i32): bool { return true; }\nif (g(1i32)) { let y = 1i32; }",
        at_a23b1497: Some((191_286, 5_148, 6)),
    },
    Agreement {
        name: "a local call-condition argument",
        source: "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g(x)) { let y = 1i32; }",
        at_a23b1497: Some((191_524, 5_205, 6)),
    },
    Agreement {
        name: "a field call-condition argument",
        source: "type P = { v: i32 };\nlet p = P { v: 2 };\nfunction g(a: i32): bool { return true; }\nif (g(p.v)) { let y = 1i32; }",
        at_a23b1497: Some((192_141, 5_304, 6)),
    },
    Agreement {
        name: "a call call-condition argument",
        source: "function g(a: i32): bool { return true; }\nfunction h(): i32 { return 2i32; }\nif (g(h())) { let y = 1i32; }",
        at_a23b1497: Some((191_867, 5_193, 6)),
    },
    Agreement {
        name: "a nested arithmetic call-condition argument",
        source: "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g(x + 1i32)) { let y = 1i32; }",
        at_a23b1497: Some((191_761, 5_265, 7)),
    },
    Agreement {
        name: "a comparison call-condition argument",
        source: "function gb(a: bool): bool { return a; }\nlet x = 1i32;\nif (gb(x == 1i32)) { let y = 1i32; }",
        at_a23b1497: Some((191_798, 5_289, 7)),
    },
    Agreement {
        name: "a shared borrow call-condition argument",
        source: "function gs(s: &string): bool { return true; }\nlet s = \"abc\";\nif (gs(&s)) { let y = 1i32; }",
        at_a23b1497: Some((191_653, 5_209, 7)),
    },
    Agreement {
        name: "an exclusive borrow call-condition argument",
        source: "function gm(s: &mut string): bool { return true; }\nlet mut s = \"abc\";\nif (gm(&mut s)) { let y = 1i32; }",
        at_a23b1497: Some((191_653, 5_209, 7)),
    },
    Agreement {
        name: "a dereference call-condition argument",
        source: "function g(a: i32): bool { return true; }\nfunction f(p: &i32): void {\n    if (g(*p)) { let y = 1i32; }\n}\nlet x = 1i32;\nf(&x);",
        at_a23b1497: Some((192_520, 5_311, 6)),
    },
    Agreement {
        name: "a grouped call-condition argument",
        source: "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g((x + 1i32))) { let y = 1i32; }",
        at_a23b1497: Some((191_826, 5_266, 8)),
    },
];

#[test]
fn the_screens_agree_with_the_lowering_on_every_admitted_first_level_form() {
    let test =
        "screen_agreement::the_screens_agree_with_the_lowering_on_every_admitted_first_level_form";
    installed(test, |request| {
        for entry in AGREEMENTS {
            fs::write(
                &request.entry,
                format!("{}\n{}\n", super::IMPORTS, entry.source),
            )
            .unwrap();
            let graph = loader::load_installed(InstalledRequest {
                test_mode: false,
                ..request.clone()
            })
            .unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let Some(receipt) = typed.receipt() else {
                assert!(
                    entry.at_a23b1497.is_none(),
                    "{}: the typed run publishes no receipt but the entry expects a graph",
                    entry.name
                );
                continue;
            };
            let pinned = entry
                .at_a23b1497
                .unwrap_or_else(|| panic!("{}: no a23b1497 figure", entry.name));
            let caps = AnalysisLimits {
                max_work: pinned.0,
                max_entries: pinned.1,
                max_depth: pinned.2,
            };
            let owned = analyze_ownership(&receipt, caps)
                .expect_finished(&format!("{} keeps its a23b1497 cap", entry.name));
            crate::limit::assert_triple(&owned, pinned, entry.name);
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            let roots: Vec<_> = owned
                .roots()
                .iter()
                .filter(|root| root.site().module == &module.key)
                .collect();
            assert!(!roots.is_empty(), "{}", entry.name);
            for root in roots {
                assert_eq!(
                    root.ordinary_completion(),
                    Completion::Checked,
                    "{}",
                    entry.name
                );
                assert!(root.ordinary_mir().is_some(), "{}", entry.name);
            }
        }
    });
}
