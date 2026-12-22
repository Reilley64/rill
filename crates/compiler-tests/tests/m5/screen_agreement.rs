use super::*;
use compiler::analysis::ownership::analyze_ownership;

type Triple = (usize, usize, usize);

struct Agreement {
    name: &'static str,
    source: &'static str,
    pinned_at: Option<Triple>,
}

const AGREEMENTS: &[Agreement] = &[
    Agreement {
        name: "a literal operand",
        source: "let mut x = 1i32;\nx += 2i32;",
        pinned_at: Some((190_592, 5_100, 5)),
    },
    Agreement {
        name: "a local operand",
        source: "let y = 2i32;\nlet mut x = 1i32;\nx += y;",
        pinned_at: Some((190_715, 5_094, 5)),
    },
    Agreement {
        name: "a field operand",
        source: "type P = { v: i32 };\nlet p = P { v: 2 };\nlet mut x = 1i32;\nx += p.v;",
        pinned_at: Some((191_431, 5_245, 5)),
    },
    Agreement {
        name: "a call operand",
        source: "function h(): i32 { return 2i32; }\nlet mut x = 1i32;\nx += h();",
        pinned_at: Some((191_173, 5_145, 5)),
    },
    Agreement {
        name: "a nested arithmetic operand",
        source: "let mut x = 1i32;\nx += x + 1i32;",
        pinned_at: Some((190_831, 5_156, 5)),
    },
    Agreement {
        name: "a comparison operand",
        source: "let mut x = 1i32;\nx += x == 1i32;",
        pinned_at: None,
    },
    Agreement {
        name: "a shared borrow operand",
        source: "let y = 2i32;\nlet mut x = 1i32;\nx += &y;",
        pinned_at: None,
    },
    Agreement {
        name: "an exclusive borrow operand",
        source: "let mut y = 2i32;\nlet mut x = 1i32;\nx += &mut y;",
        pinned_at: None,
    },
    Agreement {
        name: "a dereference operand",
        source: "let y = 2i32;\nlet p = &y;\nlet mut x = 1i32;\nx += *p;",
        pinned_at: Some((191_173, 5_197, 5)),
    },
    Agreement {
        name: "a grouped operand",
        source: "let mut x = 1i32;\nx += ((2i32));",
        pinned_at: Some((190_718, 5_102, 5)),
    },
    Agreement {
        name: "an if expression operand",
        source: "let flag: bool = true;\nlet mut x = 1i32;\nx += if (flag) 2i32 else 3i32;",
        pinned_at: Some((191_168, 5_206, 5)),
    },
    Agreement {
        name: "an if expression on a literal condition operand",
        source: "let mut x = 1i32;\nx += if (true) 5i32 else 6i32;",
        pinned_at: Some((190_915, 5_178, 5)),
    },
    Agreement {
        name: "a match on i32 operand",
        source: "let mut x = 1i32;\nx += match (2i32) { 2 => 10i32, _ => 20i32 };",
        pinned_at: Some((191_259, 5_328, 6)),
    },
    Agreement {
        name: "a match on bool operand",
        source: "let flag: bool = true;\nlet mut x = 1i32;\nx += match (flag) { true => 1i32, false => 2i32, _ => 3i32 };",
        pinned_at: Some((191_481, 5_281, 6)),
    },
    Agreement {
        name: "a match with guard operand",
        source: "let mut x = 0i32;\nx += match (5i32) { 5 if true => 10i32, _ => 20i32 };",
        pinned_at: Some((191_702, 5_542, 7)),
    },
    Agreement {
        name: "a negation compound-assignment operand",
        source: "let b: bool = true;\nlet mut x = 1i32;\nx += !b;",
        pinned_at: None,
    },
    Agreement {
        name: "a conjunction compound-assignment operand",
        source: "let a: bool = true;\nlet b: bool = true;\nlet mut x = 1i32;\nx += a && b;",
        pinned_at: None,
    },
    Agreement {
        name: "a disjunction compound-assignment operand",
        source: "let a: bool = true;\nlet b: bool = true;\nlet mut x = 1i32;\nx += a || b;",
        pinned_at: None,
    },
    Agreement {
        name: "a literal call-condition argument",
        source: "function g(a: i32): bool { return true; }\nif (g(1i32)) { let y = 1i32; }",
        pinned_at: Some((191_286, 5_148, 6)),
    },
    Agreement {
        name: "a local call-condition argument",
        source: "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g(x)) { let y = 1i32; }",
        pinned_at: Some((191_524, 5_205, 6)),
    },
    Agreement {
        name: "a field call-condition argument",
        source: "type P = { v: i32 };\nlet p = P { v: 2 };\nfunction g(a: i32): bool { return true; }\nif (g(p.v)) { let y = 1i32; }",
        pinned_at: Some((192_141, 5_304, 6)),
    },
    Agreement {
        name: "a call call-condition argument",
        source: "function g(a: i32): bool { return true; }\nfunction h(): i32 { return 2i32; }\nif (g(h())) { let y = 1i32; }",
        pinned_at: Some((191_867, 5_193, 6)),
    },
    Agreement {
        name: "a nested arithmetic call-condition argument",
        source: "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g(x + 1i32)) { let y = 1i32; }",
        pinned_at: Some((191_761, 5_265, 7)),
    },
    Agreement {
        name: "a comparison call-condition argument",
        source: "function gb(a: bool): bool { return a; }\nlet x = 1i32;\nif (gb(x == 1i32)) { let y = 1i32; }",
        pinned_at: Some((191_798, 5_289, 7)),
    },
    Agreement {
        name: "a shared borrow call-condition argument",
        source: "function gs(s: &string): bool { return true; }\nlet s = \"abc\";\nif (gs(&s)) { let y = 1i32; }",
        pinned_at: Some((191_653, 5_209, 7)),
    },
    Agreement {
        name: "an exclusive borrow call-condition argument",
        source: "function gm(s: &mut string): bool { return true; }\nlet mut s = \"abc\";\nif (gm(&mut s)) { let y = 1i32; }",
        pinned_at: Some((191_653, 5_209, 7)),
    },
    Agreement {
        name: "a dereference call-condition argument",
        source: "function g(a: i32): bool { return true; }\nfunction f(p: &i32): void {\n    if (g(*p)) { let y = 1i32; }\n}\nlet x = 1i32;\nf(&x);",
        pinned_at: Some((192_520, 5_311, 6)),
    },
    Agreement {
        name: "a grouped call-condition argument",
        source: "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g((x + 1i32))) { let y = 1i32; }",
        pinned_at: Some((191_826, 5_266, 8)),
    },
    Agreement {
        name: "an if expression call-condition argument",
        source: "function g(a: i32): bool { return true; }\nlet flag: bool = true;\nif (g(if (flag) 1i32 else 2i32)) { let y = 1i32; }",
        pinned_at: Some((191_860, 5_260, 8)),
    },
    Agreement {
        name: "an if expression on a literal condition call-condition argument",
        source: "function g(a: i32): bool { return true; }\nif (g(if (true) 3i32 else 4i32)) { let y = 1i32; }",
        pinned_at: Some((191_584, 5_217, 8)),
    },
    Agreement {
        name: "a match on i32 call-condition argument",
        source: "function g(a: i32): bool { return true; }\nif (g(match (1i32) { 1 => 5i32, _ => 6i32 })) { let y = 1i32; }",
        pinned_at: Some((191_898, 5_355, 9)),
    },
    Agreement {
        name: "a match on bool call-condition argument",
        source: "function gb(a: bool): bool { return a; }\nlet flag: bool = true;\nif (gb(match (flag) { true => true, false => false, _ => false })) { let y = 1i32; }",
        pinned_at: Some((192_164, 5_331, 9)),
    },
    Agreement {
        name: "a match with guard call-condition argument",
        source: "function g(a: i32): bool { return true; }\nif (g(match (5i32) { 5 if true => 10i32, _ => 20i32 })) { let y = 1i32; }",
        pinned_at: Some((192_359, 5_554, 10)),
    },
    Agreement {
        name: "a negation call-condition argument",
        source: "function gb(a: bool): bool { return a; }\nlet b: bool = true;\nif (gb(!b)) { let y = 1i32; }",
        pinned_at: Some((191_722, 5_246, 7)),
    },
    Agreement {
        name: "a conjunction call-condition argument",
        source: "function gb(a: bool): bool { return a; }\nlet a: bool = true;\nlet b: bool = true;\nif (gb(a && b)) { let y = 1i32; }",
        pinned_at: Some((192_091, 5_304, 7)),
    },
    Agreement {
        name: "a disjunction call-condition argument",
        source: "function gb(a: bool): bool { return a; }\nlet a: bool = true;\nlet b: bool = true;\nif (gb(a || b)) { let y = 1i32; }",
        pinned_at: Some((192_091, 5_304, 7)),
    },
    Agreement {
        name: "a literal conjunction operand",
        source: "if (true && true) { let y = 1i32; }",
        pinned_at: Some((190_631, 5_067, 5)),
    },
    Agreement {
        name: "a local conjunction operand",
        source: "let b: bool = true;\nif (b && true) { let y = 1i32; }",
        pinned_at: Some((190_928, 5_124, 5)),
    },
    Agreement {
        name: "a projection conjunction operand",
        source: "type P = { f: bool };\nlet p = P { f: true };\nif (p.f && true) { let y = 1i32; }",
        pinned_at: Some((191_485, 5_223, 5)),
    },
    Agreement {
        name: "a call conjunction operand",
        source: "function gb(a: bool): bool { return a; }\nif (gb(true) && true) { let y = 1i32; }",
        pinned_at: Some((191_470, 5_181, 7)),
    },
    Agreement {
        name: "a comparison conjunction operand",
        source: "let mut x = 1i32;\nif (x == 1i32 && true) { let y = 1i32; }",
        pinned_at: Some((191_136, 5_208, 6)),
    },
    Agreement {
        name: "a negation conjunction operand",
        source: "let b: bool = true;\nif (!b && true) { let y = 1i32; }",
        pinned_at: Some((191_059, 5_164, 6)),
    },
    Agreement {
        name: "a nested conjunction operand",
        source: "let a: bool = true;\nlet b: bool = true;\nif (a && b && true) { let y = 1i32; }",
        pinned_at: Some((191_411, 5_215, 6)),
    },
    Agreement {
        name: "a grouped conjunction operand",
        source: "let b: bool = true;\nif ((b) && true) { let y = 1i32; }",
        pinned_at: Some((190_992, 5_125, 6)),
    },
    Agreement {
        name: "an if expression conjunction operand",
        source: "let flag: bool = true;\nif ((if (flag) true else false) && true) { let y = 1i32; }",
        pinned_at: Some((191_252, 5_171, 8)),
    },
    Agreement {
        name: "a match on bool conjunction operand",
        source: "let flag: bool = true;\nif ((match (flag) { true => true, false => false, _ => false }) && true) { let y = 1i32; }",
        pinned_at: Some((191_542, 5_238, 9)),
    },
    Agreement {
        name: "a dereference conjunction operand",
        source: "let b: bool = true;\nlet p = &b;\nif (*p && true) { let y = 1i32; }",
        pinned_at: Some((191_290, 5_176, 5)),
    },
    Agreement {
        name: "a match with guard conjunction operand",
        source: "if ((match (5i32) { 5 if true => true, _ => false }) && true) { let y = 1i32; }",
        pinned_at: Some((191_711, 5_477, 10)),
    },
    Agreement {
        name: "a local right conjunction operand",
        source: "let b: bool = true;\nif (true && b) { let y = 1i32; }",
        pinned_at: Some((190_938, 5_128, 5)),
    },
    Agreement {
        name: "a local disjunction operand",
        source: "let b: bool = true;\nif (b || true) { let y = 1i32; }",
        pinned_at: Some((190_928, 5_124, 5)),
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
                    entry.pinned_at.is_none(),
                    "{}: the typed run publishes no receipt but the entry expects a graph",
                    entry.name
                );
                continue;
            };
            let pinned = entry
                .pinned_at
                .unwrap_or_else(|| panic!("{}: no pinned figure", entry.name));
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
