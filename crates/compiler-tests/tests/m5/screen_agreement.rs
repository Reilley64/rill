use super::*;
use compiler::analysis::ownership::analyze_ownership;
use std::collections::BTreeSet;
use std::path::Path;

type Triple = (usize, usize, usize);

enum Outcome {
    NoReceipt {
        reason: &'static str,
    },
    Checked(Triple),
    Incomplete {
        blocked: &'static str,
        triple: Triple,
    },
}

struct Agreement {
    name: &'static str,
    form: &'static str,
    source: &'static str,
    outcome: Outcome,
}

const AGREEMENTS: &[Agreement] = &[
    Agreement {
        name: "a literal operand",
        form: "Literal",
        source: "let mut x = 1i32;\nx += 2i32;",
        outcome: Outcome::Checked((190_592, 5_100, 5)),
    },
    Agreement {
        name: "a local operand",
        form: "Value",
        source: "let y = 2i32;\nlet mut x = 1i32;\nx += y;",
        outcome: Outcome::Checked((190_715, 5_094, 5)),
    },
    Agreement {
        name: "a field operand",
        form: "ProjectionRead",
        source: "type P = { v: i32 };\nlet p = P { v: 2 };\nlet mut x = 1i32;\nx += p.v;",
        outcome: Outcome::Checked((191_431, 5_245, 5)),
    },
    Agreement {
        name: "a call operand",
        form: "CallForm",
        source: "function h(): i32 { return 2i32; }\nlet mut x = 1i32;\nx += h();",
        outcome: Outcome::Checked((191_173, 5_145, 5)),
    },
    Agreement {
        name: "a nested arithmetic operand",
        form: "Arithmetic",
        source: "let mut x = 1i32;\nx += x + 1i32;",
        outcome: Outcome::Checked((190_831, 5_156, 5)),
    },
    Agreement {
        name: "a negated operand",
        form: "Negate",
        source: "let y = 2i32;\nlet mut x = 1i32;\nx += -y;",
        outcome: Outcome::Checked((190_876, 5_146, 5)),
    },
    Agreement {
        name: "a comparison operand",
        form: "Comparison",
        source: "let mut x = 1i32;\nx += x == 1i32;",
        outcome: Outcome::NoReceipt {
            reason: "a bool is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a conjunction operand",
        form: "Conjunction",
        source: "let x = 1i32;\nlet mut y = 1i32;\ny += x == 1i32 && x == 2i32;",
        outcome: Outcome::NoReceipt {
            reason: "a bool is not an i32 additive operand",
        },
    },
    Agreement {
        name: "an index read operand",
        form: "IndexRead",
        source: "function f(xs: List<i32>): i32 {\n    let mut x = 1i32;\n    x += (&xs)[0u64];\n    return x;\n}",
        outcome: Outcome::Checked((191_743, 5_302, 6)),
    },
    Agreement {
        name: "a template operand",
        form: "Template",
        source: "let x = 1i32;\nlet mut y = 1i32;\ny += `a${x}`;",
        outcome: Outcome::NoReceipt {
            reason: "a string is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a shared borrow operand",
        form: "Borrow",
        source: "let y = 2i32;\nlet mut x = 1i32;\nx += &y;",
        outcome: Outcome::NoReceipt {
            reason: "a reference is not an i32 additive operand",
        },
    },
    Agreement {
        name: "an exclusive borrow operand",
        form: "Borrow",
        source: "let mut y = 2i32;\nlet mut x = 1i32;\nx += &mut y;",
        outcome: Outcome::NoReceipt {
            reason: "a reference is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a dereference operand",
        form: "DerefScalar",
        source: "let y = 2i32;\nlet p = &y;\nlet mut x = 1i32;\nx += *p;",
        outcome: Outcome::Checked((191_173, 5_197, 5)),
    },
    Agreement {
        name: "a record dereference operand",
        form: "DerefOther",
        source: "type P = { v: i32 };\nlet p = P { v: 2 };\nlet q = &p;\nlet mut x = 1i32;\nx += *q;",
        outcome: Outcome::NoReceipt {
            reason: "a record is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a grouped operand",
        form: "Grouped",
        source: "let mut x = 1i32;\nx += ((2i32));",
        outcome: Outcome::Checked((190_718, 5_102, 5)),
    },
    Agreement {
        name: "an if expression operand",
        form: "IfExpression",
        source: "let flag: bool = true;\nlet mut x = 1i32;\nx += if (flag) 2i32 else 3i32;",
        outcome: Outcome::Checked((191_168, 5_206, 5)),
    },
    Agreement {
        name: "an if expression on a literal condition operand",
        form: "IfExpression",
        source: "let mut x = 1i32;\nx += if (true) 5i32 else 6i32;",
        outcome: Outcome::Checked((190_915, 5_178, 5)),
    },
    Agreement {
        name: "a match on i32 operand",
        form: "MatchExpression",
        source: "let mut x = 1i32;\nx += match (2i32) { 2 => 10i32, _ => 20i32 };",
        outcome: Outcome::Checked((191_259, 5_328, 6)),
    },
    Agreement {
        name: "a match on bool operand",
        form: "MatchExpression",
        source: "let flag: bool = true;\nlet mut x = 1i32;\nx += match (flag) { true => 1i32, false => 2i32, _ => 3i32 };",
        outcome: Outcome::Checked((191_481, 5_281, 6)),
    },
    Agreement {
        name: "a match with guard operand",
        form: "MatchExpression",
        source: "let mut x = 0i32;\nx += match (5i32) { 5 if true => 10i32, _ => 20i32 };",
        outcome: Outcome::Checked((191_702, 5_542, 7)),
    },
    Agreement {
        name: "a list literal operand",
        form: "ListLiteral",
        source: "let mut x = 1i32;\nx += [1i32, 2i32];",
        outcome: Outcome::NoReceipt {
            reason: "a list is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a tuple operand",
        form: "TupleMembers",
        source: "let mut x = 1i32;\nx += [1i32, 2i32];",
        outcome: Outcome::NoReceipt {
            reason: "a tuple is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a record construction operand",
        form: "ConstructionForm",
        source: "type P = { v: i32 };\nlet mut x = 1i32;\nx += P { v: 2 };",
        outcome: Outcome::NoReceipt {
            reason: "a record is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a closure operand",
        form: "Closure",
        source: "let mut x = 1i32;\nx += () => 1i32;",
        outcome: Outcome::NoReceipt {
            reason: "a closure is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a pipe operand",
        form: "PipeCall",
        source: "function h(a: i32): i32 { return a; }\nlet mut x = 1i32;\nx += x |> h;",
        outcome: Outcome::Checked((191_448, 5_217, 5)),
    },
    Agreement {
        name: "a literal call-condition argument",
        form: "Literal",
        source: "function g(a: i32): bool { return true; }\nif (g(1i32)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_286, 5_148, 6)),
    },
    Agreement {
        name: "a local call-condition argument",
        form: "Value",
        source: "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g(x)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_524, 5_205, 6)),
    },
    Agreement {
        name: "a field call-condition argument",
        form: "ProjectionRead",
        source: "type P = { v: i32 };\nlet p = P { v: 2 };\nfunction g(a: i32): bool { return true; }\nif (g(p.v)) { let y = 1i32; }",
        outcome: Outcome::Checked((192_141, 5_304, 6)),
    },
    Agreement {
        name: "a call call-condition argument",
        form: "CallForm",
        source: "function g(a: i32): bool { return true; }\nfunction h(): i32 { return 2i32; }\nif (g(h())) { let y = 1i32; }",
        outcome: Outcome::Checked((191_867, 5_193, 6)),
    },
    Agreement {
        name: "a negated call-condition argument",
        form: "Negate",
        source: "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g(-x)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_588, 5_206, 7)),
    },
    Agreement {
        name: "a nested arithmetic call-condition argument",
        form: "Arithmetic",
        source: "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g(x + 1i32)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_761, 5_265, 7)),
    },
    Agreement {
        name: "a comparison call-condition argument",
        form: "Comparison",
        source: "function gb(a: bool): bool { return a; }\nlet x = 1i32;\nif (gb(x == 1i32)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_798, 5_289, 7)),
    },
    Agreement {
        name: "a conjunction call-condition argument",
        form: "Conjunction",
        source: "function gb(a: bool): bool { return a; }\nlet x = 1i32;\nlet y = 2i32;\nif (gb(x == 1i32 && y == 2i32)) { let y = 1i32; }",
        outcome: Outcome::Checked((192_784, 5_638, 8)),
    },
    Agreement {
        name: "an index read call-condition argument",
        form: "IndexRead",
        source: "function g(a: i32): bool { return true; }\nfunction f(xs: List<i32>): void {\n    if (g((&xs)[0u64])) { let y = 1i32; }\n}",
        outcome: Outcome::Checked((192_167, 5_274, 9)),
    },
    Agreement {
        name: "a template call-condition argument",
        form: "Template",
        source: "function gv(s: string): bool { return true; }\nlet x = 1i32;\nif (gv(`a${x}`)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_655, 5_245, 7)),
    },
    Agreement {
        name: "a shared borrow call-condition argument",
        form: "Borrow",
        source: "function gs(s: &string): bool { return true; }\nlet s = \"abc\";\nif (gs(&s)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_653, 5_209, 7)),
    },
    Agreement {
        name: "an exclusive borrow call-condition argument",
        form: "Borrow",
        source: "function gm(s: &mut string): bool { return true; }\nlet mut s = \"abc\";\nif (gm(&mut s)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_653, 5_209, 7)),
    },
    Agreement {
        name: "a dereference call-condition argument",
        form: "DerefScalar",
        source: "function g(a: i32): bool { return true; }\nfunction f(p: &i32): void {\n    if (g(*p)) { let y = 1i32; }\n}\nlet x = 1i32;\nf(&x);",
        outcome: Outcome::Checked((192_520, 5_311, 6)),
    },
    Agreement {
        name: "a record dereference call-condition argument",
        form: "DerefOther",
        source: "type P = { v: i32 };\nfunction g(a: P): bool { return true; }\nlet p = P { v: 2 };\nlet q = &p;\nif (g(*q)) { let y = 1i32; }",
        outcome: Outcome::Incomplete {
            blocked: "*q",
            triple: (192_654, 5_258, 6),
        },
    },
    Agreement {
        name: "a grouped call-condition argument",
        form: "Grouped",
        source: "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g((x + 1i32))) { let y = 1i32; }",
        outcome: Outcome::Checked((191_826, 5_266, 8)),
    },
    Agreement {
        name: "an if expression call-condition argument",
        form: "IfExpression",
        source: "function g(a: i32): bool { return true; }\nlet flag: bool = true;\nif (g(if (flag) 1i32 else 2i32)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_860, 5_260, 8)),
    },
    Agreement {
        name: "an if expression on a literal condition call-condition argument",
        form: "IfExpression",
        source: "function g(a: i32): bool { return true; }\nif (g(if (true) 3i32 else 4i32)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_584, 5_217, 8)),
    },
    Agreement {
        name: "a match on i32 call-condition argument",
        form: "MatchExpression",
        source: "function g(a: i32): bool { return true; }\nif (g(match (1i32) { 1 => 5i32, _ => 6i32 })) { let y = 1i32; }",
        outcome: Outcome::Checked((191_898, 5_355, 9)),
    },
    Agreement {
        name: "a match on bool call-condition argument",
        form: "MatchExpression",
        source: "function gb(a: bool): bool { return a; }\nlet flag: bool = true;\nif (gb(match (flag) { true => true, false => false, _ => false })) { let y = 1i32; }",
        outcome: Outcome::Checked((192_164, 5_331, 9)),
    },
    Agreement {
        name: "a match with guard call-condition argument",
        form: "MatchExpression",
        source: "function g(a: i32): bool { return true; }\nif (g(match (5i32) { 5 if true => 10i32, _ => 20i32 })) { let y = 1i32; }",
        outcome: Outcome::Checked((192_359, 5_554, 10)),
    },
    Agreement {
        name: "a list literal call-condition argument",
        form: "ListLiteral",
        source: "function gl(xs: List<i32>): bool { return true; }\nif (gl([1i32, 2i32])) { let y = 1i32; }",
        outcome: Outcome::Checked((191_617, 5_217, 7)),
    },
    Agreement {
        name: "a tuple call-condition argument",
        form: "TupleMembers",
        source: "function g(a: [i32, i32]): bool { return true; }\nif (g([1i32, 2i32])) { let y = 1i32; }",
        outcome: Outcome::Checked((192_411, 5_361, 7)),
    },
    Agreement {
        name: "a record construction call-condition argument",
        form: "ConstructionForm",
        source: "type P = { v: i32 };\nfunction gp(p: P): bool { return true; }\nif (gp(P { v: 2 })) { let y = 1i32; }",
        outcome: Outcome::Checked((192_176, 5_300, 7)),
    },
    Agreement {
        name: "a closure call-condition argument",
        form: "Closure",
        source: "function gc(f: () => i32): bool { return true; }\nif (gc(() => 1i32)) { let y = 1i32; }",
        outcome: Outcome::NoReceipt {
            reason: "typed refuses a closure parameter type",
        },
    },
    Agreement {
        name: "a pipe call-condition argument",
        form: "PipeCall",
        source: "function g(a: i32): bool { return true; }\nfunction h(a: i32): i32 { return a; }\nlet x = 1i32;\nif (g(x |> h)) { let y = 1i32; }",
        outcome: Outcome::Checked((192_375, 5_324, 8)),
    },
];

fn lowering_form_variants() -> BTreeSet<String> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../compiler/src/analysis/ownership/build.rs");
    let text = fs::read_to_string(path).unwrap();
    let mut variants = BTreeSet::new();
    let mut inside = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if !inside {
            inside = trimmed.starts_with("enum LoweringForm");
            continue;
        }
        if trimmed == "}" {
            break;
        }
        if let Some(name) = trimmed.strip_suffix(',') {
            let name = name.trim();
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphabetic()) {
                variants.insert(name.to_owned());
            }
        }
    }
    assert!(
        !variants.is_empty(),
        "no LoweringForm variant found in crates/compiler/src/analysis/ownership/build.rs"
    );
    variants
}

#[test]
fn the_agreement_table_holds_one_entry_per_lowering_form_variant() {
    let variants = lowering_form_variants();
    let covered: BTreeSet<String> = AGREEMENTS
        .iter()
        .map(|entry| entry.form.to_owned())
        .collect();
    assert_eq!(
        variants, covered,
        "the agreement table must hold one entry per LoweringForm variant"
    );
}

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
            let (triple, blocked) = match &entry.outcome {
                Outcome::NoReceipt { reason } => {
                    assert!(
                        typed.receipt().is_none(),
                        "{}: the typed run publishes a receipt but the entry expects none: {reason}",
                        entry.name
                    );
                    continue;
                }
                Outcome::Checked(triple) => (*triple, None),
                Outcome::Incomplete { blocked, triple } => (*triple, Some(*blocked)),
            };
            let receipt = typed
                .receipt()
                .unwrap_or_else(|| panic!("{}: the typed run publishes no receipt", entry.name));
            let caps = AnalysisLimits {
                max_work: triple.0,
                max_entries: triple.1,
                max_depth: triple.2,
            };
            let owned = analyze_ownership(&receipt, caps)
                .expect_finished(&format!("{} keeps its 9067a293 cap", entry.name));
            crate::limit::assert_triple(&owned, triple, entry.name);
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
            match blocked {
                None => {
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
                Some(blocked) => {
                    let refused: Vec<_> = roots
                        .iter()
                        .copied()
                        .filter(|root| root.ordinary_completion() == Completion::Incomplete)
                        .collect();
                    let [root] = refused.as_slice() else {
                        panic!("{}: expected one Incomplete application root", entry.name);
                    };
                    assert!(root.ordinary_mir().is_none(), "{}", entry.name);
                    assert_eq!(
                        root.blocked_at().unwrap().span.bytes(),
                        blocked.as_bytes(),
                        "{}",
                        entry.name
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
                            entry.name
                        );
                        assert!(root.ordinary_mir().is_some(), "{}", entry.name);
                    }
                }
            }
        }
    });
}
