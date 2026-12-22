use super::*;
use compiler::analysis::ownership::analyze_ownership;
use std::collections::BTreeSet;
use std::path::Path;

type Triple = (usize, usize, usize);

enum Position {
    Operand,
    Argument,
    LogicOperand,
}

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
    position: Position,
    source: &'static str,
    outcome: Outcome,
}

const AGREEMENTS: &[Agreement] = &[
    Agreement {
        name: "a literal operand",
        form: "Literal",
        position: Position::Operand,
        source: "let mut x = 1i32;\nx += 2i32;",
        outcome: Outcome::Checked((190_592, 5_100, 5)),
    },
    Agreement {
        name: "a local operand",
        form: "Value",
        position: Position::Operand,
        source: "let y = 2i32;\nlet mut x = 1i32;\nx += y;",
        outcome: Outcome::Checked((190_715, 5_094, 5)),
    },
    Agreement {
        name: "a field operand",
        form: "ProjectionRead",
        position: Position::Operand,
        source: "type P = { v: i32 };\nlet p = P { v: 2 };\nlet mut x = 1i32;\nx += p.v;",
        outcome: Outcome::Checked((191_431, 5_245, 5)),
    },
    Agreement {
        name: "a call operand",
        form: "CallForm",
        position: Position::Operand,
        source: "function h(): i32 { return 2i32; }\nlet mut x = 1i32;\nx += h();",
        outcome: Outcome::Checked((191_173, 5_145, 5)),
    },
    Agreement {
        name: "a nested arithmetic operand",
        form: "Arithmetic",
        position: Position::Operand,
        source: "let mut x = 1i32;\nx += x + 1i32;",
        outcome: Outcome::Checked((190_831, 5_156, 5)),
    },
    Agreement {
        name: "a negated operand",
        form: "Negate",
        position: Position::Operand,
        source: "let y = 2i32;\nlet mut x = 1i32;\nx += -y;",
        outcome: Outcome::Checked((190_876, 5_146, 5)),
    },
    Agreement {
        name: "a comparison operand",
        form: "Comparison",
        position: Position::Operand,
        source: "let mut x = 1i32;\nx += x == 1i32;",
        outcome: Outcome::NoReceipt {
            reason: "a bool is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a conjunction operand",
        form: "BoolLogic",
        position: Position::Operand,
        source: "let x = 1i32;\nlet mut y = 1i32;\ny += x == 1i32 && x == 2i32;",
        outcome: Outcome::NoReceipt {
            reason: "a bool is not an i32 additive operand",
        },
    },
    Agreement {
        name: "an index read operand",
        form: "IndexRead",
        position: Position::Operand,
        source: "function f(xs: List<i32>): i32 {\n    let mut x = 1i32;\n    x += (&xs)[0u64];\n    return x;\n}",
        outcome: Outcome::Checked((191_743, 5_302, 6)),
    },
    Agreement {
        name: "a template operand",
        form: "Template",
        position: Position::Operand,
        source: "let x = 1i32;\nlet mut y = 1i32;\ny += `a${x}`;",
        outcome: Outcome::NoReceipt {
            reason: "a string is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a shared borrow operand",
        form: "Borrow",
        position: Position::Operand,
        source: "let y = 2i32;\nlet mut x = 1i32;\nx += &y;",
        outcome: Outcome::NoReceipt {
            reason: "a reference is not an i32 additive operand",
        },
    },
    Agreement {
        name: "an exclusive borrow operand",
        form: "Borrow",
        position: Position::Operand,
        source: "let mut y = 2i32;\nlet mut x = 1i32;\nx += &mut y;",
        outcome: Outcome::NoReceipt {
            reason: "a reference is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a dereference operand",
        form: "DerefScalar",
        position: Position::Operand,
        source: "let y = 2i32;\nlet p = &y;\nlet mut x = 1i32;\nx += *p;",
        outcome: Outcome::Checked((191_173, 5_197, 5)),
    },
    Agreement {
        name: "a record dereference operand",
        form: "DerefOther",
        position: Position::Operand,
        source: "type P = { v: i32 };\nlet p = P { v: 2 };\nlet q = &p;\nlet mut x = 1i32;\nx += *q;",
        outcome: Outcome::NoReceipt {
            reason: "a record is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a grouped operand",
        form: "Grouped",
        position: Position::Operand,
        source: "let mut x = 1i32;\nx += ((2i32));",
        outcome: Outcome::Checked((190_718, 5_102, 5)),
    },
    Agreement {
        name: "an if expression operand",
        form: "IfExpression",
        position: Position::Operand,
        source: "let flag: bool = true;\nlet mut x = 1i32;\nx += if (flag) 2i32 else 3i32;",
        outcome: Outcome::Checked((191_168, 5_206, 5)),
    },
    Agreement {
        name: "an if expression on a literal condition operand",
        form: "IfExpression",
        position: Position::Operand,
        source: "let mut x = 1i32;\nx += if (true) 5i32 else 6i32;",
        outcome: Outcome::Checked((190_915, 5_178, 5)),
    },
    Agreement {
        name: "a match on i32 operand",
        form: "MatchExpression",
        position: Position::Operand,
        source: "let mut x = 1i32;\nx += match (2i32) { 2 => 10i32, _ => 20i32 };",
        outcome: Outcome::Checked((191_259, 5_328, 6)),
    },
    Agreement {
        name: "a match on bool operand",
        form: "MatchExpression",
        position: Position::Operand,
        source: "let flag: bool = true;\nlet mut x = 1i32;\nx += match (flag) { true => 1i32, false => 2i32, _ => 3i32 };",
        outcome: Outcome::Checked((191_481, 5_281, 6)),
    },
    Agreement {
        name: "a match with guard operand",
        form: "MatchExpression",
        position: Position::Operand,
        source: "let mut x = 0i32;\nx += match (5i32) { 5 if true => 10i32, _ => 20i32 };",
        outcome: Outcome::Checked((191_702, 5_542, 7)),
    },
    Agreement {
        name: "a list literal operand",
        form: "ListLiteral",
        position: Position::Operand,
        source: "let mut x = 1i32;\nx += [1i32, 2i32];",
        outcome: Outcome::NoReceipt {
            reason: "a list is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a tuple operand",
        form: "TupleMembers",
        position: Position::Operand,
        source: "let mut x = 1i32;\nx += [1i32, 2i32];",
        outcome: Outcome::NoReceipt {
            reason: "a tuple is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a record construction operand",
        form: "ConstructionForm",
        position: Position::Operand,
        source: "type P = { v: i32 };\nlet mut x = 1i32;\nx += P { v: 2 };",
        outcome: Outcome::NoReceipt {
            reason: "a record is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a closure operand",
        form: "Closure",
        position: Position::Operand,
        source: "let mut x = 1i32;\nx += () => 1i32;",
        outcome: Outcome::NoReceipt {
            reason: "a closure is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a pipe operand",
        form: "PipeCall",
        position: Position::Operand,
        source: "function h(a: i32): i32 { return a; }\nlet mut x = 1i32;\nx += x |> h;",
        outcome: Outcome::Checked((191_448, 5_217, 5)),
    },
    Agreement {
        name: "a negation compound-assignment operand",
        form: "NotBool",
        position: Position::Operand,
        source: "let b: bool = true;\nlet mut x = 1i32;\nx += !b;",
        outcome: Outcome::NoReceipt {
            reason: "a bool is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a conjunction compound-assignment operand",
        form: "BoolLogic",
        position: Position::Operand,
        source: "let a: bool = true;\nlet b: bool = true;\nlet mut x = 1i32;\nx += a && b;",
        outcome: Outcome::NoReceipt {
            reason: "a bool is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a disjunction compound-assignment operand",
        form: "BoolLogic",
        position: Position::Operand,
        source: "let a: bool = true;\nlet b: bool = true;\nlet mut x = 1i32;\nx += a || b;",
        outcome: Outcome::NoReceipt {
            reason: "a bool is not an i32 additive operand",
        },
    },
    Agreement {
        name: "a literal call-condition argument",
        form: "Literal",
        position: Position::Argument,
        source: "function g(a: i32): bool { return true; }\nif (g(1i32)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_286, 5_148, 6)),
    },
    Agreement {
        name: "a local call-condition argument",
        form: "Value",
        position: Position::Argument,
        source: "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g(x)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_524, 5_205, 6)),
    },
    Agreement {
        name: "a field call-condition argument",
        form: "ProjectionRead",
        position: Position::Argument,
        source: "type P = { v: i32 };\nlet p = P { v: 2 };\nfunction g(a: i32): bool { return true; }\nif (g(p.v)) { let y = 1i32; }",
        outcome: Outcome::Checked((192_141, 5_304, 6)),
    },
    Agreement {
        name: "a call call-condition argument",
        form: "CallForm",
        position: Position::Argument,
        source: "function g(a: i32): bool { return true; }\nfunction h(): i32 { return 2i32; }\nif (g(h())) { let y = 1i32; }",
        outcome: Outcome::Checked((191_867, 5_193, 6)),
    },
    Agreement {
        name: "a negated call-condition argument",
        form: "Negate",
        position: Position::Argument,
        source: "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g(-x)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_588, 5_206, 7)),
    },
    Agreement {
        name: "a nested arithmetic call-condition argument",
        form: "Arithmetic",
        position: Position::Argument,
        source: "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g(x + 1i32)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_761, 5_265, 7)),
    },
    Agreement {
        name: "a comparison call-condition argument",
        form: "Comparison",
        position: Position::Argument,
        source: "function gb(a: bool): bool { return a; }\nlet x = 1i32;\nif (gb(x == 1i32)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_798, 5_289, 7)),
    },
    Agreement {
        name: "an equality conjunction call-condition argument",
        form: "BoolLogic",
        position: Position::Argument,
        source: "function gb(a: bool): bool { return a; }\nlet x = 1i32;\nlet y = 2i32;\nif (gb(x == 1i32 && y == 2i32)) { let y = 1i32; }",
        outcome: Outcome::Checked((192_587, 5_522, 8)),
    },
    Agreement {
        name: "an index read call-condition argument",
        form: "IndexRead",
        position: Position::Argument,
        source: "function g(a: i32): bool { return true; }\nfunction f(xs: List<i32>): void {\n    if (g((&xs)[0u64])) { let y = 1i32; }\n}",
        outcome: Outcome::Checked((192_167, 5_274, 9)),
    },
    Agreement {
        name: "a template call-condition argument",
        form: "Template",
        position: Position::Argument,
        source: "function gv(s: string): bool { return true; }\nlet x = 1i32;\nif (gv(`a${x}`)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_655, 5_245, 7)),
    },
    Agreement {
        name: "a shared borrow call-condition argument",
        form: "Borrow",
        position: Position::Argument,
        source: "function gs(s: &string): bool { return true; }\nlet s = \"abc\";\nif (gs(&s)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_653, 5_209, 7)),
    },
    Agreement {
        name: "an exclusive borrow call-condition argument",
        form: "Borrow",
        position: Position::Argument,
        source: "function gm(s: &mut string): bool { return true; }\nlet mut s = \"abc\";\nif (gm(&mut s)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_653, 5_209, 7)),
    },
    Agreement {
        name: "a dereference call-condition argument",
        form: "DerefScalar",
        position: Position::Argument,
        source: "function g(a: i32): bool { return true; }\nfunction f(p: &i32): void {\n    if (g(*p)) { let y = 1i32; }\n}\nlet x = 1i32;\nf(&x);",
        outcome: Outcome::Checked((192_520, 5_311, 6)),
    },
    Agreement {
        name: "a record dereference call-condition argument",
        form: "DerefOther",
        position: Position::Argument,
        source: "type P = { v: i32 };\nfunction g(a: P): bool { return true; }\nlet p = P { v: 2 };\nlet q = &p;\nif (g(*q)) { let y = 1i32; }",
        outcome: Outcome::Incomplete {
            blocked: "*q",
            triple: (192_654, 5_258, 6),
        },
    },
    Agreement {
        name: "a grouped call-condition argument",
        form: "Grouped",
        position: Position::Argument,
        source: "function g(a: i32): bool { return true; }\nlet x = 1i32;\nif (g((x + 1i32))) { let y = 1i32; }",
        outcome: Outcome::Checked((191_826, 5_266, 8)),
    },
    Agreement {
        name: "an if expression call-condition argument",
        form: "IfExpression",
        position: Position::Argument,
        source: "function g(a: i32): bool { return true; }\nlet flag: bool = true;\nif (g(if (flag) 1i32 else 2i32)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_860, 5_260, 8)),
    },
    Agreement {
        name: "an if expression on a literal condition call-condition argument",
        form: "IfExpression",
        position: Position::Argument,
        source: "function g(a: i32): bool { return true; }\nif (g(if (true) 3i32 else 4i32)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_584, 5_217, 8)),
    },
    Agreement {
        name: "a match on i32 call-condition argument",
        form: "MatchExpression",
        position: Position::Argument,
        source: "function g(a: i32): bool { return true; }\nif (g(match (1i32) { 1 => 5i32, _ => 6i32 })) { let y = 1i32; }",
        outcome: Outcome::Checked((191_898, 5_355, 9)),
    },
    Agreement {
        name: "a match on bool call-condition argument",
        form: "MatchExpression",
        position: Position::Argument,
        source: "function gb(a: bool): bool { return a; }\nlet flag: bool = true;\nif (gb(match (flag) { true => true, false => false, _ => false })) { let y = 1i32; }",
        outcome: Outcome::Checked((192_164, 5_331, 9)),
    },
    Agreement {
        name: "a match with guard call-condition argument",
        form: "MatchExpression",
        position: Position::Argument,
        source: "function g(a: i32): bool { return true; }\nif (g(match (5i32) { 5 if true => 10i32, _ => 20i32 })) { let y = 1i32; }",
        outcome: Outcome::Checked((192_359, 5_554, 10)),
    },
    Agreement {
        name: "a list literal call-condition argument",
        form: "ListLiteral",
        position: Position::Argument,
        source: "function gl(xs: List<i32>): bool { return true; }\nif (gl([1i32, 2i32])) { let y = 1i32; }",
        outcome: Outcome::Checked((191_617, 5_217, 7)),
    },
    Agreement {
        name: "a tuple call-condition argument",
        form: "TupleMembers",
        position: Position::Argument,
        source: "function g(a: [i32, i32]): bool { return true; }\nif (g([1i32, 2i32])) { let y = 1i32; }",
        outcome: Outcome::Checked((192_411, 5_361, 7)),
    },
    Agreement {
        name: "a record construction call-condition argument",
        form: "ConstructionForm",
        position: Position::Argument,
        source: "type P = { v: i32 };\nfunction gp(p: P): bool { return true; }\nif (gp(P { v: 2 })) { let y = 1i32; }",
        outcome: Outcome::Checked((192_176, 5_300, 7)),
    },
    Agreement {
        name: "a closure call-condition argument",
        form: "Closure",
        position: Position::Argument,
        source: "function gc(f: () => i32): bool { return true; }\nif (gc(() => 1i32)) { let y = 1i32; }",
        outcome: Outcome::NoReceipt {
            reason: "typed refuses a closure parameter type",
        },
    },
    Agreement {
        name: "a generic closure call-condition argument",
        form: "Closure",
        position: Position::Argument,
        source: "function g<F>(f: F): bool { return true; }\nif (g(() => 1i32)) { let y = 1i32; }",
        outcome: Outcome::Incomplete {
            blocked: "g(() => 1i32)",
            triple: (191_128, 5_059, 5),
        },
    },
    Agreement {
        name: "a pipe call-condition argument",
        form: "PipeCall",
        position: Position::Argument,
        source: "function g(a: i32): bool { return true; }\nfunction h(a: i32): i32 { return a; }\nlet x = 1i32;\nif (g(x |> h)) { let y = 1i32; }",
        outcome: Outcome::Checked((192_375, 5_324, 8)),
    },
    Agreement {
        name: "a negation call-condition argument",
        form: "NotBool",
        position: Position::Argument,
        source: "function gb(a: bool): bool { return a; }\nlet b: bool = true;\nif (gb(!b)) { let y = 1i32; }",
        outcome: Outcome::Checked((191_722, 5_246, 7)),
    },
    Agreement {
        name: "a conjunction call-condition argument",
        form: "BoolLogic",
        position: Position::Argument,
        source: "function gb(a: bool): bool { return a; }\nlet a: bool = true;\nlet b: bool = true;\nif (gb(a && b)) { let y = 1i32; }",
        outcome: Outcome::Checked((192_091, 5_304, 7)),
    },
    Agreement {
        name: "a disjunction call-condition argument",
        form: "BoolLogic",
        position: Position::Argument,
        source: "function gb(a: bool): bool { return a; }\nlet a: bool = true;\nlet b: bool = true;\nif (gb(a || b)) { let y = 1i32; }",
        outcome: Outcome::Checked((192_091, 5_304, 7)),
    },
    Agreement {
        name: "a literal conjunction operand",
        form: "Literal",
        position: Position::LogicOperand,
        source: "if (true && true) { let y = 1i32; }",
        outcome: Outcome::Checked((190_631, 5_067, 5)),
    },
    Agreement {
        name: "a local conjunction operand",
        form: "Value",
        position: Position::LogicOperand,
        source: "let b: bool = true;\nif (b && true) { let y = 1i32; }",
        outcome: Outcome::Checked((190_928, 5_124, 5)),
    },
    Agreement {
        name: "a projection conjunction operand",
        form: "ProjectionRead",
        position: Position::LogicOperand,
        source: "type P = { f: bool };\nlet p = P { f: true };\nif (p.f && true) { let y = 1i32; }",
        outcome: Outcome::Checked((191_485, 5_223, 5)),
    },
    Agreement {
        name: "a call conjunction operand",
        form: "CallForm",
        position: Position::LogicOperand,
        source: "function gb(a: bool): bool { return a; }\nif (gb(true) && true) { let y = 1i32; }",
        outcome: Outcome::Checked((191_470, 5_181, 7)),
    },
    Agreement {
        name: "a comparison conjunction operand",
        form: "Comparison",
        position: Position::LogicOperand,
        source: "let mut x = 1i32;\nif (x == 1i32 && true) { let y = 1i32; }",
        outcome: Outcome::Checked((191_136, 5_208, 6)),
    },
    Agreement {
        name: "a negation conjunction operand",
        form: "NotBool",
        position: Position::LogicOperand,
        source: "let b: bool = true;\nif (!b && true) { let y = 1i32; }",
        outcome: Outcome::Checked((191_059, 5_164, 6)),
    },
    Agreement {
        name: "a nested conjunction operand",
        form: "BoolLogic",
        position: Position::LogicOperand,
        source: "let a: bool = true;\nlet b: bool = true;\nif (a && b && true) { let y = 1i32; }",
        outcome: Outcome::Checked((191_411, 5_215, 6)),
    },
    Agreement {
        name: "a grouped conjunction operand",
        form: "Grouped",
        position: Position::LogicOperand,
        source: "let b: bool = true;\nif ((b) && true) { let y = 1i32; }",
        outcome: Outcome::Checked((190_992, 5_125, 6)),
    },
    Agreement {
        name: "an if expression conjunction operand",
        form: "IfExpression",
        position: Position::LogicOperand,
        source: "let flag: bool = true;\nif ((if (flag) true else false) && true) { let y = 1i32; }",
        outcome: Outcome::Checked((191_252, 5_171, 8)),
    },
    Agreement {
        name: "a match on bool conjunction operand",
        form: "MatchExpression",
        position: Position::LogicOperand,
        source: "let flag: bool = true;\nif ((match (flag) { true => true, false => false, _ => false }) && true) { let y = 1i32; }",
        outcome: Outcome::Checked((191_542, 5_238, 9)),
    },
    Agreement {
        name: "a dereference conjunction operand",
        form: "DerefScalar",
        position: Position::LogicOperand,
        source: "let b: bool = true;\nlet p = &b;\nif (*p && true) { let y = 1i32; }",
        outcome: Outcome::Checked((191_290, 5_176, 5)),
    },
    Agreement {
        name: "a match with guard conjunction operand",
        form: "MatchExpression",
        position: Position::LogicOperand,
        source: "if ((match (5i32) { 5 if true => true, _ => false }) && true) { let y = 1i32; }",
        outcome: Outcome::Checked((191_711, 5_477, 10)),
    },
    Agreement {
        name: "a local right conjunction operand",
        form: "Value",
        position: Position::LogicOperand,
        source: "let b: bool = true;\nif (true && b) { let y = 1i32; }",
        outcome: Outcome::Checked((190_938, 5_128, 5)),
    },
    Agreement {
        name: "a local disjunction operand",
        form: "Value",
        position: Position::LogicOperand,
        source: "let b: bool = true;\nif (b || true) { let y = 1i32; }",
        outcome: Outcome::Checked((190_928, 5_124, 5)),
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
        if trimmed.is_empty() {
            continue;
        }
        let name = trimmed.strip_suffix(',').unwrap_or(trimmed).trim();
        assert!(
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphabetic()),
            "unparseable LoweringForm variant line: {trimmed:?}"
        );
        variants.insert(name.to_owned());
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
    for form in &variants {
        let operand = AGREEMENTS
            .iter()
            .any(|entry| entry.form == form && matches!(entry.position, Position::Operand));
        let argument = AGREEMENTS
            .iter()
            .any(|entry| entry.form == form && matches!(entry.position, Position::Argument));
        assert!(
            operand && argument,
            "{form}: the table must hold an operand and a call-argument entry"
        );
        let receipt = AGREEMENTS
            .iter()
            .any(|entry| entry.form == form && !matches!(entry.outcome, Outcome::NoReceipt { .. }));
        assert!(
            receipt,
            "{form}: the table must hold one receipt-bearing entry"
        );
    }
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
