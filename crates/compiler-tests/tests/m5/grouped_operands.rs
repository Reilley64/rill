use super::*;
use compiler::analysis::ownership::lower_root;
use compiler::analysis::scalars::BodyOwner;
use compiler::loader::Declaration;

struct Row {
    name: &'static str,
    body: &'static str,
    operand: &'static str,
    root: &'static str,
    ladder: bool,
}

fn grouped(text: &str, layers: usize) -> String {
    format!("{}{text}{}", "(".repeat(layers), ")".repeat(layers))
}

fn without_groups(text: &str) -> String {
    text.chars().filter(|c| !matches!(c, '(' | ')')).collect()
}

fn declaration<'g>(module: &'g loader::Module, name: &str) -> &'g Declaration {
    module
        .declarations
        .iter()
        .find(|d| d.name.as_deref() == Some(name))
        .unwrap()
}

struct Lowered {
    completion: Completion,
    blocker: Option<String>,
    operations: Vec<String>,
}

fn check_rows(test: &str, rows: &[Row]) {
    installed(test, |request| {
        for row in rows {
            for test_mode in [false, true] {
                let mut lowered = Vec::new();
                let mut depths: Vec<usize> = Vec::new();
                for layers in 0..3 {
                    let body = row.body.replace("{op}", &grouped(row.operand, layers));
                    fs::write(&request.entry, format!("{}\n{body}\n", super::IMPORTS)).unwrap();
                    let graph = loader::load_installed(InstalledRequest {
                        test_mode,
                        ..request.clone()
                    })
                    .unwrap();
                    let typed = analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes");
                    let receipt = typed.receipt().unwrap_or_else(|| {
                        panic!("{} at {layers} layer(s) has no typed receipt", row.name)
                    });
                    let module = graph
                        .modules()
                        .iter()
                        .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                        .unwrap();
                    let id = &declaration(module, row.root).id;
                    let owner = BodyOwner::Declaration(id);
                    let report = lower_root(&receipt, module, owner, AnalysisLimits::default())
                        .unwrap()
                        .expect_finished("the root lowering finishes");
                    if row.ladder {
                        assert_eq!(report.completion(), Completion::Checked, "{}", row.name);
                    }
                    depths.push(report.statistics().max_depth);
                    lowered.push(Lowered {
                        completion: report.completion(),
                        blocker: report
                            .blocked_at()
                            .map(|site| String::from_utf8_lossy(site.span.bytes()).into_owned()),
                        operations: report
                            .mir()
                            .map(|mir| {
                                mir.blocks
                                    .iter()
                                    .map(|block| {
                                        let debug = format!("{:?}", block.operation);
                                        let end = debug
                                            .find(|c: char| !c.is_alphanumeric())
                                            .unwrap_or(debug.len());
                                        debug[..end].to_owned()
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    });
                }
                for (layers, grouped) in lowered.iter().enumerate().skip(1) {
                    let name = format!("{} at {layers} layer(s)", row.name);
                    assert_eq!(grouped.completion, lowered[0].completion, "{name}");
                    assert_eq!(
                        grouped.blocker.as_deref().map(without_groups),
                        lowered[0].blocker.as_deref().map(without_groups),
                        "{name}"
                    );
                    assert_eq!(grouped.operations, lowered[0].operations, "{name}");
                    if row.ladder {
                        assert_eq!(depths[layers], depths[0] + layers, "{name}");
                    }
                }
            }
        }
    });
}

#[test]
fn a_grouped_formatting_operand_is_deeper_than_its_bare_form_and_adds_no_uses() {
    check_rows(
        "grouped_operands::a_grouped_formatting_operand_is_deeper_than_its_bare_form_and_adds_no_uses",
        &[
            Row {
                name: "dispose of a list",
                body: "function f(values: List<i32>): void { dispose({op}); }",
                operand: "values",
                root: "f",
                ladder: true,
            },
            Row {
                name: "copy of a string borrow",
                body: "function f(text: string): string { return copy({op}); }",
                operand: "&text",
                root: "f",
                ladder: false,
            },
            Row {
                name: "copy of a shared value",
                body: "function retain(source: &Shared<i32>): Shared<i32> { return copy({op}); }",
                operand: "source",
                root: "retain",
                ladder: false,
            },
        ],
    );
}

#[test]
fn a_grouped_conversion_operand_is_deeper_than_its_bare_form_and_adds_no_uses() {
    check_rows(
        "grouped_operands::a_grouped_conversion_operand_is_deeper_than_its_bare_form_and_adds_no_uses",
        &[
            Row {
                name: "into with a numeric operand",
                body: "function f(v: u8): i32 { return into<i32>({op}); }",
                operand: "v",
                root: "f",
                ladder: false,
            },
            Row {
                name: "tryInto of a borrowed string",
                body: "function f(input: &string): Result<i32, ParseError> { return tryInto<i32>({op}); }",
                operand: "input",
                root: "f",
                ladder: false,
            },
        ],
    );
}

#[test]
fn a_grouped_generic_call_operand_is_deeper_than_its_bare_form_and_adds_no_uses() {
    check_rows(
        "grouped_operands::a_grouped_generic_call_operand_is_deeper_than_its_bare_form_and_adds_no_uses",
        &[
            Row {
                name: "a generic that returns its operand",
                body: "function id<T>(x: T): T { return x; }\nfunction f(v: i32): i32 { return id({op}); }",
                operand: "v",
                root: "f",
                ladder: true,
            },
            Row {
                name: "a generic that borrows its operand",
                body: "function first<A>(x: &A): bool { return true; }\nfunction f(v: i32): bool { return first({op}); }",
                operand: "&v",
                root: "f",
                ladder: true,
            },
            Row {
                name: "isOk of a borrow",
                body: "function f(value: Result<bool, i32>): bool { return isOk({op}); }",
                operand: "&value",
                root: "f",
                ladder: false,
            },
        ],
    );
}

#[test]
fn a_grouped_ordinary_call_or_iteration_operand_is_deeper_than_its_bare_form_and_adds_no_uses() {
    check_rows(
        "grouped_operands::a_grouped_ordinary_call_or_iteration_operand_is_deeper_than_its_bare_form_and_adds_no_uses",
        &[
            Row {
                name: "iterate",
                body: "function f(values: List<i32>): void { let it = iterate({op}); dispose(it); }",
                operand: "values",
                root: "f",
                ladder: false,
            },
            Row {
                name: "for over a list",
                body: "function f(values: List<i32>): void { for (let _ of {op}) { continue; } }",
                operand: "values",
                root: "f",
                ladder: false,
            },
            Row {
                name: "a lookup in a borrowed list",
                body: "import std::collection::get as at;\nfunction f(users: List<i32>): Option<&i32> { return at({op}, 0u64); }",
                operand: "&users",
                root: "f",
                ladder: false,
            },
        ],
    );
}

#[test]
fn a_grouped_propagated_operand_is_deeper_than_its_bare_form_and_adds_no_uses() {
    check_rows(
        "grouped_operands::a_grouped_propagated_operand_is_deeper_than_its_bare_form_and_adds_no_uses",
        &[Row {
            name: "an option propagated with a question mark",
            body: "function f(gate: Option<bool>): Option<bool> { if (true) { let bit = {op}?; } return Option.Some(true); }",
            operand: "gate",
            root: "f",
            ladder: true,
        }],
    );
}
