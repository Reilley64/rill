use super::*;
use compiler::analysis::ownership::{
    GraphCompletion, GraphReport, Mir, Operation, Report, Terminator, analyze_ownership, lower_root,
};
use compiler::analysis::scalars::BodyOwner;
use compiler::loader::DeclarationKind;

const JOINED: &str = r#"
import std::routine::join;
function joined(input: List<i32>): [i32, i32] {
    let numbers = input;
    let [first, second] = join([() => (&numbers)[0u64], () => (&numbers)[1u64]]);
    dispose(numbers);
    return [first, second];
}
"#;

const ORDER: &str = r#"
function joinedOrder(): bool {
    let input: List<i32> = [13i32, 29i32];
    let pair = joined(input);
    return pair[0] == 13i32 && pair[1] == 29i32;
}
expect joinedOrder();
"#;

struct Sibling {
    label: &'static str,
    source: &'static str,
    blocker: &'static str,
}

struct Admitted {
    label: &'static str,
    source: &'static str,
    completion: &'static str,
    sequence: &'static [(&'static str, &'static str)],
}

const SIBLINGS: &[Sibling] = &[
    Sibling {
        label: "list-index",
        source: r####"function f(input: List<i32>): bool { return (&input)[0u64] == 13i32; }"####,
        blocker: r####"(&input)[0u64] == 13i32"####,
    },
    Sibling {
        label: "list-index-and",
        source: r####"function f(input: List<i32>): bool { return (&input)[0u64] == 13i32 && (&input)[1u64] == 29i32; }"####,
        blocker: r####"(&input)[0u64] == 13i32 && (&input)[1u64] == 29i32"####,
    },
    Sibling {
        label: "ref-pair",
        source: r####"function f(pair: &[i32, i32]): bool { return pair[0] == 13i32; }"####,
        blocker: r####"pair[0] == 13i32"####,
    },
    Sibling {
        label: "nested",
        source: r####"function f(pair: [[i32, i32], i32]): bool { return pair[0][1] == 13i32; }"####,
        blocker: r####"pair[0][1] == 13i32"####,
    },
    Sibling {
        label: "lit-empty",
        source: r####"function f(): bool { let input: List<i32> = []; dispose(input); return true; }"####,
        blocker: r####"[]"####,
    },
    Sibling {
        label: "lit-local",
        source: r####"function f(a: i32): bool { let input: List<i32> = [13i32, a]; dispose(input); return true; }"####,
        blocker: r####"[13i32, a]"####,
    },
    Sibling {
        label: "lit-sum",
        source: r####"function f(a: i32): bool { let input: List<i32> = [13i32, a + 1i32]; dispose(input); return true; }"####,
        blocker: r####"[13i32, a + 1i32]"####,
    },
    Sibling {
        label: "lit-grouped",
        source: r####"function f(): bool { let input: List<i32> = [(13i32), 29i32]; dispose(input); return true; }"####,
        blocker: r####"[(13i32), 29i32]"####,
    },
    Sibling {
        label: "lit-neg",
        source: r####"function f(): bool { let input: List<i32> = [-13i32, 29i32]; dispose(input); return true; }"####,
        blocker: r####"[-13i32, 29i32]"####,
    },
    Sibling {
        label: "lit-i64",
        source: r####"function f(): bool { let input: List<i64> = [13i64, 29i64]; dispose(input); return true; }"####,
        blocker: r####"input"####,
    },
    Sibling {
        label: "lit-bool",
        source: r####"function f(): bool { let input: List<bool> = [true, false]; dispose(input); return true; }"####,
        blocker: r####"input"####,
    },
    Sibling {
        label: "lit-text",
        source: r####"function f(): bool { let input: List<string> = ["a", "b"]; dispose(input); return true; }"####,
        blocker: r####"input"####,
    },
    Sibling {
        label: "lit-return",
        source: r####"function f(): List<i32> { return [13i32, 29i32]; }"####,
        blocker: r####"[13i32, 29i32]"####,
    },
    Sibling {
        label: "lit-unannotated",
        source: r####"function f(): bool { let input = [13i32, 29i32]; return true; }"####,
        blocker: r####"[13i32, 29i32]"####,
    },
];

const ADMITTED: &[Admitted] = &[
    Admitted {
        label: "scoped",
        source: r####"function f(pair: [i32, i32]): bool { { let ok = pair[0] == 13i32 && pair[1] == 29i32; } return true; }"####,
        completion: "Checked",
        sequence: &[
            ("Copy goto 1", "pair[0]"),
            ("Initialize goto 2", "13i32"),
            ("EqualI32 goto 3", "pair[0] == 13i32"),
            ("None branch 4 5", "pair[0] == 13i32 && pair[1] == 29i32"),
            ("Copy goto 6", "pair[1]"),
            (
                "Cleanup goto 7",
                "{ let ok = pair[0] == 13i32 && pair[1] == 29i32; }",
            ),
            ("Initialize goto 8", "29i32"),
            ("Initialize goto 9", "true"),
            ("EqualI32 goto 5", "pair[1] == 29i32"),
            ("Export goto 10", "return true;"),
            (
                "Cleanup goto 11",
                "{ { let ok = pair[0] == 13i32 && pair[1] == 29i32; } return true; }",
            ),
            (
                "None return",
                "{ { let ok = pair[0] == 13i32 && pair[1] == 29i32; } return true; }",
            ),
        ],
    },
    Admitted {
        label: "let-and",
        source: r####"function f(pair: [i32, i32]): bool { let ok = pair[0] == 13i32 && pair[1] == 29i32; return ok; }"####,
        completion: "Checked",
        sequence: &[
            ("Copy goto 1", "pair[0]"),
            ("Initialize goto 2", "13i32"),
            ("EqualI32 goto 3", "pair[0] == 13i32"),
            ("None branch 4 5", "pair[0] == 13i32 && pair[1] == 29i32"),
            ("Copy goto 6", "pair[1]"),
            ("Copy goto 7", "ok"),
            ("Initialize goto 8", "29i32"),
            ("Export goto 9", "return ok;"),
            ("EqualI32 goto 5", "pair[1] == 29i32"),
            (
                "Cleanup goto 10",
                "{ let ok = pair[0] == 13i32 && pair[1] == 29i32; return ok; }",
            ),
            (
                "Cleanup goto 11",
                "{ let ok = pair[0] == 13i32 && pair[1] == 29i32; return ok; }",
            ),
            (
                "None return",
                "{ let ok = pair[0] == 13i32 && pair[1] == 29i32; return ok; }",
            ),
        ],
    },
    Admitted {
        label: "param-pair",
        source: r####"function f(pair: [i32, i32]): bool { return pair[0] == 13i32 && pair[1] == 29i32; }"####,
        completion: "Checked",
        sequence: &[
            ("Copy goto 1", "pair[0]"),
            ("Initialize goto 2", "13i32"),
            ("EqualI32 goto 3", "pair[0] == 13i32"),
            ("None branch 4 5", "pair[0] == 13i32 && pair[1] == 29i32"),
            ("Copy goto 6", "pair[1]"),
            (
                "Export goto 7",
                "return pair[0] == 13i32 && pair[1] == 29i32;",
            ),
            ("Initialize goto 8", "29i32"),
            (
                "Cleanup goto 9",
                "{ return pair[0] == 13i32 && pair[1] == 29i32; }",
            ),
            ("EqualI32 goto 5", "pair[1] == 29i32"),
            (
                "None return",
                "{ return pair[0] == 13i32 && pair[1] == 29i32; }",
            ),
        ],
    },
    Admitted {
        label: "param-pair-eq",
        source: r####"function f(pair: [i32, i32]): bool { return pair[0] == 13i32; }"####,
        completion: "Checked",
        sequence: &[
            ("Copy goto 1", "pair[0]"),
            ("Initialize goto 2", "13i32"),
            ("EqualI32 goto 3", "pair[0] == 13i32"),
            ("Export goto 4", "return pair[0] == 13i32;"),
            ("Cleanup goto 5", "{ return pair[0] == 13i32; }"),
            ("None return", "{ return pair[0] == 13i32; }"),
        ],
    },
    Admitted {
        label: "reversed",
        source: r####"function f(pair: [i32, i32]): bool { return 13i32 == pair[0] && 29i32 == pair[1]; }"####,
        completion: "Checked",
        sequence: &[
            ("Initialize goto 1", "13i32"),
            ("Copy goto 2", "pair[0]"),
            ("EqualI32 goto 3", "13i32 == pair[0]"),
            ("None branch 4 5", "13i32 == pair[0] && 29i32 == pair[1]"),
            ("Initialize goto 6", "29i32"),
            (
                "Export goto 7",
                "return 13i32 == pair[0] && 29i32 == pair[1];",
            ),
            ("Copy goto 8", "pair[1]"),
            (
                "Cleanup goto 9",
                "{ return 13i32 == pair[0] && 29i32 == pair[1]; }",
            ),
            ("EqualI32 goto 5", "29i32 == pair[1]"),
            (
                "None return",
                "{ return 13i32 == pair[0] && 29i32 == pair[1]; }",
            ),
        ],
    },
    Admitted {
        label: "grouped",
        source: r####"function f(pair: [i32, i32]): bool { return ((pair[0] == 13i32)) && ((pair[1] == 29i32)); }"####,
        completion: "Checked",
        sequence: &[
            ("Copy goto 1", "pair[0]"),
            ("Initialize goto 2", "13i32"),
            ("EqualI32 goto 3", "pair[0] == 13i32"),
            (
                "None branch 4 5",
                "((pair[0] == 13i32)) && ((pair[1] == 29i32))",
            ),
            ("Copy goto 6", "pair[1]"),
            (
                "Export goto 7",
                "return ((pair[0] == 13i32)) && ((pair[1] == 29i32));",
            ),
            ("Initialize goto 8", "29i32"),
            (
                "Cleanup goto 9",
                "{ return ((pair[0] == 13i32)) && ((pair[1] == 29i32)); }",
            ),
            ("EqualI32 goto 5", "pair[1] == 29i32"),
            (
                "None return",
                "{ return ((pair[0] == 13i32)) && ((pair[1] == 29i32)); }",
            ),
        ],
    },
    Admitted {
        label: "grouped-op",
        source: r####"function f(pair: [i32, i32]): bool { return (pair[0]) == (13i32) && (pair[1]) == (29i32); }"####,
        completion: "Checked",
        sequence: &[
            ("Copy goto 1", "pair[0]"),
            ("Initialize goto 2", "13i32"),
            ("EqualI32 goto 3", "(pair[0]) == (13i32)"),
            (
                "None branch 4 5",
                "(pair[0]) == (13i32) && (pair[1]) == (29i32)",
            ),
            ("Copy goto 6", "pair[1]"),
            (
                "Export goto 7",
                "return (pair[0]) == (13i32) && (pair[1]) == (29i32);",
            ),
            ("Initialize goto 8", "29i32"),
            (
                "Cleanup goto 9",
                "{ return (pair[0]) == (13i32) && (pair[1]) == (29i32); }",
            ),
            ("EqualI32 goto 5", "(pair[1]) == (29i32)"),
            (
                "None return",
                "{ return (pair[0]) == (13i32) && (pair[1]) == (29i32); }",
            ),
        ],
    },
    Admitted {
        label: "mut-pair",
        source: r####"function f(): bool { let mut pair: [i32, i32] = [1i32, 2i32]; pair[0] = 5i32; return pair[0] == 13i32; }"####,
        completion: "Checked",
        sequence: &[
            ("Initialize goto 1", "1i32"),
            ("Initialize goto 2", "2i32"),
            ("Initialize goto 3", "[1i32, 2i32]"),
            ("Initialize goto 4", "5i32"),
            ("None goto 5", "pair[0] = 5i32;"),
            ("Install goto 6", "pair[0] = 5i32;"),
            ("Copy goto 7", "pair[0]"),
            ("Initialize goto 8", "13i32"),
            ("EqualI32 goto 9", "pair[0] == 13i32"),
            ("Export goto 10", "return pair[0] == 13i32;"),
            (
                "Cleanup goto 11",
                "{ let mut pair: [i32, i32] = [1i32, 2i32]; pair[0] = 5i32; return pair[0] == 13i32; }",
            ),
            (
                "None return",
                "{ let mut pair: [i32, i32] = [1i32, 2i32]; pair[0] = 5i32; return pair[0] == 13i32; }",
            ),
        ],
    },
    Admitted {
        label: "sum-and",
        source: r####"function f(a: i32, b: i32): bool { return a + b == 13i32 && a * 2i32 == b; }"####,
        completion: "Checked",
        sequence: &[
            ("CheckedI32Add goto 1", "a + b"),
            ("Initialize goto 2", "13i32"),
            ("EqualI32 goto 3", "a + b == 13i32"),
            ("None branch 4 5", "a + b == 13i32 && a * 2i32 == b"),
            ("CheckedI32Multiply goto 6", "a * 2i32"),
            ("Export goto 7", "return a + b == 13i32 && a * 2i32 == b;"),
            ("Copy goto 8", "b"),
            (
                "Cleanup goto 9",
                "{ return a + b == 13i32 && a * 2i32 == b; }",
            ),
            ("EqualI32 goto 5", "a * 2i32 == b"),
            ("None return", "{ return a + b == 13i32 && a * 2i32 == b; }"),
        ],
    },
    Admitted {
        label: "calls-and",
        source: r####"function seven(): i32 { return 7i32; } function f(): bool { return seven() == 7i32 && seven() == 8i32; }"####,
        completion: "Checked",
        sequence: &[
            ("Call goto 1", "seven()"),
            ("Initialize goto 2", "7i32"),
            ("EqualI32 goto 3", "seven() == 7i32"),
            ("None branch 4 5", "seven() == 7i32 && seven() == 8i32"),
            ("Call goto 6", "seven()"),
            (
                "Export goto 7",
                "return seven() == 7i32 && seven() == 8i32;",
            ),
            ("Initialize goto 8", "8i32"),
            (
                "None return",
                "{ return seven() == 7i32 && seven() == 8i32; }",
            ),
            ("EqualI32 goto 5", "seven() == 8i32"),
        ],
    },
    Admitted {
        label: "lit-one",
        source: r####"function f(): bool { let input: List<i32> = [13i32]; dispose(input); return true; }"####,
        completion: "Checked",
        sequence: &[
            ("Initialize goto 1", "13i32"),
            ("CommitListI32 goto 2", "[13i32]"),
            ("Cleanup goto 3", "dispose(input)"),
            ("Initialize goto 4", "dispose(input)"),
            ("None goto 5", "dispose(input);"),
            ("Initialize goto 6", "true"),
            ("Export goto 7", "return true;"),
            (
                "Cleanup goto 8",
                "{ let input: List<i32> = [13i32]; dispose(input); return true; }",
            ),
            (
                "None return",
                "{ let input: List<i32> = [13i32]; dispose(input); return true; }",
            ),
        ],
    },
    Admitted {
        label: "lit-two",
        source: r####"function f(): bool { let input: List<i32> = [13i32, 29i32]; dispose(input); return true; }"####,
        completion: "Checked",
        sequence: &[
            ("Initialize goto 1", "13i32"),
            ("Initialize goto 2", "29i32"),
            ("CommitListI32 goto 3", "[13i32, 29i32]"),
            ("Cleanup goto 4", "dispose(input)"),
            ("Initialize goto 5", "dispose(input)"),
            ("None goto 6", "dispose(input);"),
            ("Initialize goto 7", "true"),
            ("Export goto 8", "return true;"),
            (
                "Cleanup goto 9",
                "{ let input: List<i32> = [13i32, 29i32]; dispose(input); return true; }",
            ),
            (
                "None return",
                "{ let input: List<i32> = [13i32, 29i32]; dispose(input); return true; }",
            ),
        ],
    },
    Admitted {
        label: "lit-leak",
        source: r####"function f(): bool { let input: List<i32> = [13i32, 29i32]; return true; }"####,
        completion: "Checked",
        sequence: &[
            ("Initialize goto 1", "13i32"),
            ("Initialize goto 2", "29i32"),
            ("CommitListI32 goto 3", "[13i32, 29i32]"),
            ("Initialize goto 4", "true"),
            ("Export goto 5", "return true;"),
            (
                "Cleanup goto 6",
                "{ let input: List<i32> = [13i32, 29i32]; return true; }",
            ),
            (
                "None return",
                "{ let input: List<i32> = [13i32, 29i32]; return true; }",
            ),
        ],
    },
    Admitted {
        label: "lit-mut",
        source: r####"function f(): bool { let mut input: List<i32> = [13i32, 29i32]; dispose(input); return true; }"####,
        completion: "Checked",
        sequence: &[
            ("Initialize goto 1", "13i32"),
            ("Initialize goto 2", "29i32"),
            ("CommitListI32 goto 3", "[13i32, 29i32]"),
            ("Cleanup goto 4", "dispose(input)"),
            ("Initialize goto 5", "dispose(input)"),
            ("None goto 6", "dispose(input);"),
            ("Initialize goto 7", "true"),
            ("Export goto 8", "return true;"),
            (
                "Cleanup goto 9",
                "{ let mut input: List<i32> = [13i32, 29i32]; dispose(input); return true; }",
            ),
            (
                "None return",
                "{ let mut input: List<i32> = [13i32, 29i32]; dispose(input); return true; }",
            ),
        ],
    },
    Admitted {
        label: "lit-scoped",
        source: r####"function f(): bool { { let input: List<i32> = [13i32, 29i32]; dispose(input); } return true; }"####,
        completion: "Checked",
        sequence: &[
            ("Initialize goto 1", "13i32"),
            ("Initialize goto 2", "29i32"),
            ("CommitListI32 goto 3", "[13i32, 29i32]"),
            ("Cleanup goto 4", "dispose(input)"),
            ("Initialize goto 5", "dispose(input)"),
            ("None goto 6", "dispose(input);"),
            (
                "Cleanup goto 7",
                "{ let input: List<i32> = [13i32, 29i32]; dispose(input); }",
            ),
            ("Initialize goto 8", "true"),
            ("Export goto 9", "return true;"),
            (
                "None return",
                "{ { let input: List<i32> = [13i32, 29i32]; dispose(input); } return true; }",
            ),
        ],
    },
    Admitted {
        label: "lit-loop",
        source: r####"function f(again: bool): bool { while (again) { let input: List<i32> = [13i32, 29i32]; dispose(input); } return true; }"####,
        completion: "Checked",
        sequence: &[
            ("Copy goto 1", "again"),
            ("None branch 2 3", "again"),
            ("Initialize goto 4", "13i32"),
            ("Initialize goto 5", "true"),
            ("Initialize goto 6", "29i32"),
            ("Export goto 7", "return true;"),
            ("CommitListI32 goto 8", "[13i32, 29i32]"),
            (
                "Cleanup goto 9",
                "{ while (again) { let input: List<i32> = [13i32, 29i32]; dispose(input); } return true; }",
            ),
            ("Cleanup goto 10", "dispose(input)"),
            (
                "None return",
                "{ while (again) { let input: List<i32> = [13i32, 29i32]; dispose(input); } return true; }",
            ),
            ("Initialize goto 11", "dispose(input)"),
            ("None goto 12", "dispose(input);"),
            (
                "Cleanup goto 13",
                "{ let input: List<i32> = [13i32, 29i32]; dispose(input); }",
            ),
            (
                "None goto 0",
                "while (again) { let input: List<i32> = [13i32, 29i32]; dispose(input); }",
            ),
        ],
    },
    Admitted {
        label: "lit-arg",
        source: r####"function g(input: List<i32>): void { dispose(input); } function f(): void { g([13i32, 29i32]); }"####,
        completion: "Checked",
        sequence: &[
            ("Initialize goto 1", "13i32"),
            ("Initialize goto 2", "29i32"),
            ("CommitListI32 goto 3", "[13i32, 29i32]"),
            ("Call goto 4", "g([13i32, 29i32])"),
            ("None goto 5", "g([13i32, 29i32]);"),
            ("None return", "{ g([13i32, 29i32]); }"),
        ],
    },
    Admitted {
        label: "lit-moved-twice",
        source: r####"function f(): bool { let input: List<i32> = [13i32, 29i32]; dispose(input); dispose(input); return true; }"####,
        completion: "SourceRejected",
        sequence: &[],
    },
    Admitted {
        label: "not-equal",
        source: r####"function f(): bool { let input: List<i32> = [13i32, 29i32]; let pair = joined(input); return pair[0] != 13i32; }"####,
        completion: "Checked",
        sequence: &[
            ("Initialize goto 1", "13i32"),
            ("Initialize goto 2", "29i32"),
            ("CommitListI32 goto 3", "[13i32, 29i32]"),
            ("Move goto 4", "input"),
            ("Call goto 5", "joined(input)"),
            ("Copy goto 6", "pair[0]"),
            ("Initialize goto 7", "13i32"),
            ("NotEqualI32 goto 8", "pair[0] != 13i32"),
            ("Export goto 9", "return pair[0] != 13i32;"),
            (
                "Cleanup goto 10",
                "{ let input: List<i32> = [13i32, 29i32]; let pair = joined(input); return pair[0] != 13i32; }",
            ),
            (
                "None return",
                "{ let input: List<i32> = [13i32, 29i32]; let pair = joined(input); return pair[0] != 13i32; }",
            ),
        ],
    },
    Admitted {
        label: "or",
        source: r####"function f(): bool { let input: List<i32> = [13i32, 29i32]; let pair = joined(input); return pair[0] == 13i32 || pair[1] == 29i32; }"####,
        completion: "Checked",
        sequence: &[
            ("Initialize goto 1", "13i32"),
            ("Initialize goto 2", "29i32"),
            ("CommitListI32 goto 3", "[13i32, 29i32]"),
            ("Move goto 4", "input"),
            ("Call goto 5", "joined(input)"),
            ("Copy goto 6", "pair[0]"),
            ("Initialize goto 7", "13i32"),
            ("EqualI32 goto 8", "pair[0] == 13i32"),
            ("None branch 9 10", "pair[0] == 13i32 || pair[1] == 29i32"),
            (
                "Export goto 11",
                "return pair[0] == 13i32 || pair[1] == 29i32;",
            ),
            ("Copy goto 12", "pair[1]"),
            (
                "Cleanup goto 13",
                "{ let input: List<i32> = [13i32, 29i32]; let pair = joined(input); return pair[0] == 13i32 || pair[1] == 29i32; }",
            ),
            ("Initialize goto 14", "29i32"),
            (
                "None return",
                "{ let input: List<i32> = [13i32, 29i32]; let pair = joined(input); return pair[0] == 13i32 || pair[1] == 29i32; }",
            ),
            ("EqualI32 goto 9", "pair[1] == 29i32"),
        ],
    },
    Admitted {
        label: "and-true",
        source: r####"function f(): bool { let input: List<i32> = [13i32, 29i32]; let pair = joined(input); return pair[0] == 13i32 && true; }"####,
        completion: "Checked",
        sequence: &[
            ("Initialize goto 1", "13i32"),
            ("Initialize goto 2", "29i32"),
            ("CommitListI32 goto 3", "[13i32, 29i32]"),
            ("Move goto 4", "input"),
            ("Call goto 5", "joined(input)"),
            ("Copy goto 6", "pair[0]"),
            ("Initialize goto 7", "13i32"),
            ("EqualI32 goto 8", "pair[0] == 13i32"),
            ("None branch 9 10", "pair[0] == 13i32 && true"),
            ("Initialize goto 10", "true"),
            ("Export goto 11", "return pair[0] == 13i32 && true;"),
            (
                "Cleanup goto 12",
                "{ let input: List<i32> = [13i32, 29i32]; let pair = joined(input); return pair[0] == 13i32 && true; }",
            ),
            (
                "None return",
                "{ let input: List<i32> = [13i32, 29i32]; let pair = joined(input); return pair[0] == 13i32 && true; }",
            ),
        ],
    },
    Admitted {
        label: "chain",
        source: r####"function f(): bool { let input: List<i32> = [13i32, 29i32]; let pair = joined(input); return pair[0] == 13i32 && pair[1] == 29i32 && pair[0] == 1i32; }"####,
        completion: "Checked",
        sequence: &[
            ("Initialize goto 1", "13i32"),
            ("Initialize goto 2", "29i32"),
            ("CommitListI32 goto 3", "[13i32, 29i32]"),
            ("Move goto 4", "input"),
            ("Call goto 5", "joined(input)"),
            ("Copy goto 6", "pair[0]"),
            ("Initialize goto 7", "13i32"),
            ("EqualI32 goto 8", "pair[0] == 13i32"),
            ("None branch 9 10", "pair[0] == 13i32 && pair[1] == 29i32"),
            ("Copy goto 11", "pair[1]"),
            (
                "None branch 12 13",
                "pair[0] == 13i32 && pair[1] == 29i32 && pair[0] == 1i32",
            ),
            ("Initialize goto 14", "29i32"),
            ("Copy goto 15", "pair[0]"),
            (
                "Export goto 16",
                "return pair[0] == 13i32 && pair[1] == 29i32 && pair[0] == 1i32;",
            ),
            ("EqualI32 goto 10", "pair[1] == 29i32"),
            ("Initialize goto 17", "1i32"),
            (
                "Cleanup goto 18",
                "{ let input: List<i32> = [13i32, 29i32]; let pair = joined(input); return pair[0] == 13i32 && pair[1] == 29i32 && pair[0] == 1i32; }",
            ),
            ("EqualI32 goto 13", "pair[0] == 1i32"),
            (
                "None return",
                "{ let input: List<i32> = [13i32, 29i32]; let pair = joined(input); return pair[0] == 13i32 && pair[1] == 29i32 && pair[0] == 1i32; }",
            ),
        ],
    },
    Admitted {
        label: "while",
        source: r####"function f(pair: [i32, i32]): bool { while (pair[0] == 13i32 && pair[1] == 29i32) { } return true; }"####,
        completion: "Checked",
        sequence: &[
            ("Copy goto 1", "pair[0]"),
            ("Initialize goto 2", "13i32"),
            ("EqualI32 goto 3", "pair[0] == 13i32"),
            ("None branch 4 5", "pair[0] == 13i32 && pair[1] == 29i32"),
            ("Copy goto 6", "pair[1]"),
            ("None branch 7 8", "pair[0] == 13i32 && pair[1] == 29i32"),
            ("Initialize goto 9", "29i32"),
            (
                "None goto 10",
                "while (pair[0] == 13i32 && pair[1] == 29i32) { }",
            ),
            ("Initialize goto 11", "true"),
            ("EqualI32 goto 5", "pair[1] == 29i32"),
            ("Copy goto 12", "pair[0]"),
            ("Export goto 13", "return true;"),
            ("Initialize goto 14", "13i32"),
            (
                "Cleanup goto 15",
                "{ while (pair[0] == 13i32 && pair[1] == 29i32) { } return true; }",
            ),
            ("EqualI32 goto 3", "pair[0] == 13i32"),
            (
                "None return",
                "{ while (pair[0] == 13i32 && pair[1] == 29i32) { } return true; }",
            ),
        ],
    },
    Admitted {
        label: "if",
        source: r####"function f(pair: [i32, i32]): bool { if (pair[0] == 13i32 && pair[1] == 29i32) { return true; } return false; }"####,
        completion: "Checked",
        sequence: &[
            ("Copy goto 1", "pair[0]"),
            ("Initialize goto 2", "13i32"),
            ("EqualI32 goto 3", "pair[0] == 13i32"),
            ("None branch 4 5", "pair[0] == 13i32 && pair[1] == 29i32"),
            ("Copy goto 6", "pair[1]"),
            ("None branch 7 8", "pair[0] == 13i32 && pair[1] == 29i32"),
            ("Initialize goto 9", "29i32"),
            ("Initialize goto 10", "true"),
            ("Initialize goto 11", "false"),
            ("EqualI32 goto 5", "pair[1] == 29i32"),
            ("Export goto 12", "return true;"),
            ("Export goto 12", "return false;"),
            (
                "Cleanup goto 13",
                "{ if (pair[0] == 13i32 && pair[1] == 29i32) { return true; } return false; }",
            ),
            (
                "None return",
                "{ if (pair[0] == 13i32 && pair[1] == 29i32) { return true; } return false; }",
            ),
        ],
    },
];

fn decl<'g>(module: &'g loader::Module, name: &str) -> &'g loader::Declaration {
    module
        .declarations
        .iter()
        .find(|d| {
            if name == "expect" {
                d.id.kind == DeclarationKind::Expectation
            } else {
                d.id.kind == DeclarationKind::Function && d.name.as_deref() == Some(name)
            }
        })
        .unwrap()
}

fn root_query<'g>(
    receipt: &TypedReceipt<'_, 'g>,
    module: &'g loader::Module,
    name: &str,
    limits: AnalysisLimits,
) -> Report<'g> {
    root_query_raw(receipt, module, name, limits).expect_finished("the body lowering finishes")
}

fn root_query_raw<'g>(
    receipt: &TypedReceipt<'_, 'g>,
    module: &'g loader::Module,
    name: &str,
    limits: AnalysisLimits,
) -> compiler::analysis::Run<Report<'g>, compiler::analysis::ownership::LimitedBody> {
    let declaration = decl(module, name);
    if name == "expect" {
        lower_root(
            receipt,
            module,
            BodyOwner::Declaration(&declaration.id),
            limits,
        )
    } else {
        lower_body(receipt, module, &declaration.id, limits)
    }
    .unwrap()
}

fn graph_of<'g>(receipt: &TypedReceipt<'_, 'g>) -> GraphReport<'g> {
    analyze_ownership(receipt, AnalysisLimits::default())
        .expect_finished("the ownership run finishes")
}

fn kind(operation: &Operation<'_>) -> String {
    format!("{operation:?}")
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap()
        .to_string()
}

fn blocks(mir: &Mir<'_>) -> Vec<(String, String)> {
    mir.blocks
        .iter()
        .map(|step| {
            let next = match step.terminator.clone() {
                Terminator::Goto(next) => format!("goto {next}"),
                Terminator::Branch { yes, no } | Terminator::BranchOn { yes, no, .. } => {
                    format!("branch {yes} {no}")
                }
                Terminator::Return => "return".to_string(),
                other => panic!("unexpected terminator {other:?}"),
            };
            (
                format!("{} {next}", kind(&step.operation)),
                step.site.span.bytes().escape_ascii().to_string(),
            )
        })
        .collect()
}

fn walk<'a>(mir: &Mir<'a>, mut block: usize) -> (Vec<(String, String)>, Terminator<'a>) {
    let mut path = Vec::new();
    for _ in 0..=mir.blocks.len() {
        let step = &mir.blocks[block];
        path.push((
            kind(&step.operation),
            step.site.span.bytes().escape_ascii().to_string(),
        ));
        match step.terminator.clone() {
            Terminator::Goto(next) => block = next,
            terminator => return (path, terminator),
        }
    }
    panic!("path did not end");
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn check_order_mir(mir: &Mir<'_>) {
    const WHOLE: &str = "pair[0] == 13i32 && pair[1] == 29i32";
    const RETURN: &str = "return pair[0] == 13i32 && pair[1] == 29i32;";
    const BODY: &str = "{ let input: List<i32> = [13i32, 29i32]; let pair = joined(input); return pair[0] == 13i32 && pair[1] == 29i32; }";
    let squash = |list: Vec<(String, String)>| -> Vec<(String, String)> {
        list.into_iter()
            .map(|(a, b)| {
                (
                    a,
                    b.replace("\\n", " ")
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                )
            })
            .collect()
    };
    let (prefix, terminator) = walk(mir, mir.entry);
    assert_eq!(
        squash(prefix),
        pairs(&[
            ("Initialize", "13i32"),
            ("Initialize", "29i32"),
            ("CommitListI32", "[13i32, 29i32]"),
            ("Move", "input"),
            ("Call", "joined(input)"),
            ("Copy", "pair[0]"),
            ("Initialize", "13i32"),
            ("EqualI32", "pair[0] == 13i32"),
            ("None", WHOLE),
        ])
    );
    let (Terminator::Branch { yes, no } | Terminator::BranchOn { yes, no, .. }) = terminator else {
        panic!("expected the short-circuit branch: {terminator:?}");
    };
    let tail = [("Export", RETURN), ("Cleanup", BODY), ("None", BODY)];
    let (taken, end) = walk(mir, yes);
    assert!(matches!(end, Terminator::Return));
    assert_eq!(
        squash(taken),
        pairs(
            &[
                &[
                    ("Copy", "pair[1]"),
                    ("Initialize", "29i32"),
                    ("EqualI32", "pair[1] == 29i32"),
                ][..],
                &tail,
            ]
            .concat()
        )
    );
    let (skipped, end) = walk(mir, no);
    assert!(matches!(end, Terminator::Return));
    assert_eq!(squash(skipped), pairs(&tail));
}

fn each(
    test: &str,
    sources: &[(&str, String)],
    mut check: impl for<'g> FnMut(&str, &'g loader::Module, &TypedReceipt<'_, 'g>),
) {
    installed(test, |request| {
        for (label, source) in sources {
            fs::write(&request.entry, format!("{IMPORTS}\n{source}")).unwrap();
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
                let receipt = typed.receipt().unwrap();
                check(&format!("{label}, test_mode {test_mode}"), module, &receipt);
            }
        }
    });
}

#[test]
fn joined_order_and_its_expectation_check_with_ordered_mir() {
    each(
        "o16_join_order::joined_order_and_its_expectation_check_with_ordered_mir",
        &[("O16", format!("{JOINED}{ORDER}"))],
        |context, module, receipt| {
            let order = root_query(receipt, module, "joinedOrder", AnalysisLimits::default());
            assert_eq!(order.completion(), Completion::Checked, "{context}");
            assert!(order.findings().is_empty() && order.blocked_at().is_none());
            check_order_mir(order.mir().unwrap());
            let whole = graph_of(receipt);
            let declaration = decl(module, "joinedOrder");
            let root = whole
                .roots()
                .iter()
                .find(|r| r.site().module == &module.key && r.site().node == declaration.node)
                .unwrap();
            assert_eq!(root.ordinary_completion(), Completion::Checked, "{context}");
            check_order_mir(root.ordinary_mir().unwrap());

            let expect = root_query(receipt, module, "expect", AnalysisLimits::default());
            assert_eq!(expect.completion(), Completion::Checked, "{context}");
            let mir = expect.mir().unwrap();
            let (path, end) = walk(mir, mir.entry);
            assert!(
                matches!(end, Terminator::FinishExpectation),
                "{context}: {end:?}"
            );
            let calls: Vec<_> = path.iter().filter(|(name, _)| name == "Call").collect();
            assert_eq!(
                calls
                    .iter()
                    .map(|(_, site)| site.as_str())
                    .collect::<Vec<_>>(),
                ["joinedOrder()"],
                "{context}"
            );
            assert_eq!(whole.completion(), GraphCompletion::Incomplete);
        },
    );
}

#[test]
fn unsupported_siblings_keep_their_blockers() {
    let sources: Vec<_> = SIBLINGS
        .iter()
        .map(|s| (s.label, format!("{JOINED}{}", s.source)))
        .collect();
    each(
        "o16_join_order::unsupported_siblings_keep_their_blockers",
        &sources,
        |context, module, receipt| {
            let label = context.split(',').next().unwrap();
            let sibling = SIBLINGS.iter().find(|s| s.label == label).unwrap();
            let target = root_query(receipt, module, "f", AnalysisLimits::default());
            assert_eq!(target.completion(), Completion::Incomplete, "{context}");
            assert!(target.mir().is_none() && target.findings().is_empty());
            assert_eq!(
                target
                    .blocked_at()
                    .unwrap()
                    .span
                    .bytes()
                    .escape_ascii()
                    .to_string(),
                sibling.blocker,
                "{context}"
            );
        },
    );
}

#[test]
fn admitted_shapes_check_and_refuse_with_their_sequences() {
    let sources: Vec<_> = ADMITTED
        .iter()
        .map(|s| (s.label, format!("{JOINED}{}", s.source)))
        .collect();
    each(
        "o16_join_order::admitted_shapes_check_and_refuse_with_their_sequences",
        &sources,
        |context, module, receipt| {
            let label = context.split(',').next().unwrap();
            let shape = ADMITTED.iter().find(|s| s.label == label).unwrap();
            let target = root_query(receipt, module, "f", AnalysisLimits::default());
            match shape.completion {
                "Checked" => {
                    assert_eq!(target.completion(), Completion::Checked, "{context}");
                    assert!(target.findings().is_empty());
                    let expected = pairs(shape.sequence);
                    assert_eq!(blocks(target.mir().unwrap()), expected, "{context}");
                    let whole = graph_of(receipt);
                    let declaration = decl(module, "f");
                    let root = whole
                        .roots()
                        .iter()
                        .find(|r| {
                            r.site().module == &module.key && r.site().node == declaration.node
                        })
                        .unwrap();
                    assert_eq!(root.ordinary_completion(), Completion::Checked, "{context}");
                    assert_eq!(blocks(root.ordinary_mir().unwrap()), expected, "{context}");
                }
                _ => {
                    assert_eq!(target.completion(), Completion::SourceRejected, "{context}");
                    assert!(target.mir().is_none());
                    let [finding] = target.findings() else {
                        panic!("{context}: one finding expected");
                    };
                    assert_eq!(finding.code(), "R0200", "{context}");
                    assert_eq!(finding.site.span.bytes(), b"dispose(input)", "{context}");
                }
            }
        },
    );
}

#[test]
fn refused_negations_keep_their_blockers() {
    let sources: Vec<(&str, String)> = vec![
        (
            "not-i64-eq",
            "function f(): bool { return !(1i64 == 2i64); }".to_string(),
        ),
        (
            "not-i64-eq-grouped",
            "function f(): bool { return !((1i64 == 2i64)); }".to_string(),
        ),
        (
            "not-index-eq",
            "function f(input: List<i32>): bool { return !((&input)[0u64] == 13i32); }".to_string(),
        ),
        (
            "if-not-index-eq",
            "function f(input: List<i32>): bool { if (!((&input)[0u64] == 13i32)) { return true; } return false; }".to_string(),
        ),
    ];
    let shapes = [
        ("not-i64-eq", "!(1i64 == 2i64)"),
        ("not-i64-eq-grouped", "!((1i64 == 2i64))"),
        ("not-index-eq", "!((&input)[0u64] == 13i32)"),
        ("if-not-index-eq", "!((&input)[0u64] == 13i32)"),
    ];
    each(
        "o16_join_order::refused_negations_keep_their_blockers",
        &sources,
        |context, module, receipt| {
            let label = context.split(',').next().unwrap();
            let shape = shapes
                .iter()
                .find(|(s_label, _)| *s_label == label)
                .unwrap();
            let target = root_query(receipt, module, "f", AnalysisLimits::default());
            assert_eq!(target.completion(), Completion::Incomplete, "{context}");
            assert!(target.mir().is_none() && target.findings().is_empty());
            assert_eq!(
                target
                    .blocked_at()
                    .unwrap()
                    .span
                    .bytes()
                    .escape_ascii()
                    .to_string(),
                shape.1,
                "{context}"
            );
        },
    );
}

#[test]
fn a_refused_negation_at_startup_keeps_its_blocker() {
    let sources = [(
        "startup-negation",
        "let a: u64 = 1u64;\nlet v: bool = !(a == 2u64);".to_string(),
    )];
    each(
        "o16_join_order::a_refused_negation_at_startup_keeps_its_blocker",
        &sources,
        |context, module, receipt| {
            let whole = graph_of(receipt);
            let roots: Vec<_> = whole
                .roots()
                .iter()
                .filter(|root| root.site().module == &module.key)
                .collect();
            let [root] = roots.as_slice() else {
                panic!("{context}: expected one root, found {}", roots.len());
            };
            assert_eq!(
                root.ordinary_completion(),
                Completion::Incomplete,
                "{context}"
            );
            assert!(root.ordinary_mir().is_none(), "{context}");
            assert_eq!(
                root.blocked_at().unwrap().span.bytes(),
                b"!(a == 2u64)",
                "{context}"
            );
        },
    );
}

#[test]
fn negation_grouped_variants_add_depth_not_operations() {
    let admitted = "function bare(b: bool): bool { return !b; }\nfunction grouped(b: bool): bool { return !((b)); }";
    let refused = "function bare(): bool { return !(1i64 == 2i64); }\nfunction grouped(): bool { return !((1i64 == 2i64)); }";
    each(
        "o16_join_order::negation_grouped_variants_add_depth_not_operations",
        &[
            ("refused", refused.to_string()),
            ("admitted", admitted.to_string()),
        ],
        |context, module, receipt| {
            if context.starts_with("admitted") {
                let bare = root_query(receipt, module, "bare", AnalysisLimits::default());
                let grouped = root_query(receipt, module, "grouped", AnalysisLimits::default());
                assert_eq!(bare.completion(), Completion::Checked, "{context}");
                assert_eq!(grouped.completion(), Completion::Checked, "{context}");
                let names = |report: &Report<'_>| {
                    report
                        .mir()
                        .unwrap()
                        .blocks
                        .iter()
                        .map(|step| kind(&step.operation))
                        .collect::<Vec<_>>()
                };
                assert_eq!(names(&bare), names(&grouped), "{context}");
                assert!(
                    grouped.statistics().max_depth > bare.statistics().max_depth,
                    "{context}"
                );
                return;
            }
            let bare = root_query(receipt, module, "bare", AnalysisLimits::default());
            let grouped = root_query(receipt, module, "grouped", AnalysisLimits::default());
            for (target, blocked) in [(&bare, "!(1i64 == 2i64)"), (&grouped, "!((1i64 == 2i64))")] {
                assert_eq!(target.completion(), Completion::Incomplete, "{context}");
                assert!(target.mir().is_none(), "{context}");
                assert_eq!(
                    target.blocked_at().unwrap().span.bytes(),
                    blocked.as_bytes(),
                    "{context}"
                );
            }
        },
    );
}

#[test]
fn grouped_operands_add_depth_not_operations() {
    let bare =
        "function f(pair: [i32, i32]): bool { return pair[0] == 13i32 && pair[1] == 29i32; }";
    let grouped = "function f(pair: [i32, i32]): bool { return ((pair[0] == 13i32)) && ((pair[1] == 29i32)); }";
    let sources = [
        ("bare", format!("{JOINED}{bare}")),
        ("grouped", format!("{JOINED}{grouped}")),
    ];
    each(
        "o16_join_order::grouped_operands_add_depth_not_operations",
        &sources,
        |context, module, receipt| {
            let target = root_query(receipt, module, "f", AnalysisLimits::default());
            assert_eq!(target.completion(), Completion::Checked, "{context}");
            let names: Vec<_> = target
                .mir()
                .unwrap()
                .blocks
                .iter()
                .map(|b| {
                    format!("{:?}", b.operation)
                        .split(|c: char| !c.is_alphanumeric())
                        .next()
                        .unwrap()
                        .to_string()
                })
                .collect();
            let admitted = if context.starts_with("bare") {
                "param-pair"
            } else {
                "grouped"
            };
            let shape = ADMITTED.iter().find(|s| s.label == admitted).unwrap();
            assert_eq!(
                blocks(target.mir().unwrap()),
                pairs(shape.sequence),
                "{context}"
            );
            assert_eq!(
                names,
                [
                    "Copy",
                    "Initialize",
                    "EqualI32",
                    "None",
                    "Copy",
                    "Export",
                    "Initialize",
                    "Cleanup",
                    "EqualI32",
                    "None"
                ]
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>(),
                "{context}"
            );
        },
    );
}

#[test]
fn a_list_literal_stages_each_element_then_commits_once_with_no_stage_left_live() {
    probe(
        "o16_join_order::a_list_literal_stages_each_element_then_commits_once_with_no_stage_left_live",
        "function lit(): void { let input: List<i32> = [13i32, 29i32]; dispose(input); }",
        |_, module, receipt| {
            let decl = module
                .declarations
                .iter()
                .find(|d| d.name.as_deref() == Some("lit"))
                .unwrap();
            let target = lower_body(receipt, module, &decl.id, AnalysisLimits::default())
                .unwrap()
                .expect_finished("the body lowering finishes");
            assert_eq!(target.completion(), Completion::Checked);
            let mir = target.mir().unwrap();
            assert_eq!(
                outline(mir),
                [
                    "Initialize @ 13i32",
                    "Initialize @ 29i32",
                    "CommitListI32 @ [13i32, 29i32]",
                    "cleanup [DisposeListI32] @ dispose(input)",
                    "Initialize @ dispose(input)",
                    "None @ dispose(input);",
                    "cleanup [] @ { let input: List<i32> = [13i32, 29i32]; dispose(input); }",
                    "None @ { let input: List<i32> = [13i32, 29i32]; dispose(input); }",
                ]
            );
            let commits: Vec<_> = straight_blocks(mir, mir.entry)
                .into_iter()
                .filter_map(|block| match &block.operation {
                    Operation::CommitListI32 { elements, into, .. } => Some((elements, into)),
                    _ => None,
                })
                .collect();
            let [(elements, into)] = commits.as_slice() else {
                panic!("expected one commitment")
            };
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            assert_eq!(
                elements
                    .iter()
                    .map(|stage| text(stage.root.span.bytes()))
                    .collect::<Vec<_>>(),
                ["13i32", "29i32"]
            );
            assert_eq!(text(into.root.span.bytes()), "input");
        },
    );
}
