use super::compilable::assert_no_source_finding;
use super::*;
use compiler::analysis::compilable::capability::Shape;
use compiler::analysis::compilable::{
    Blocker, ComparisonOperator, Compilability, ProgramAnalysis, TestCompilability,
};
use compiler::analysis::scalars::Site;
use compiler::analysis::typed::TypedReport;

const MASK: &str = "function mask(a: i32, b: i32): i32 { return a & b; }\n";
const REUSE: &str =
    "function reuse(value: string): bool { let taken = value; let again = value; return true; }\n";

type Files<'a> = &'a [(&'a str, &'a str)];

fn analysed(
    test: &str,
    variants: &[Files<'_>],
    verify: impl for<'g, 't> Fn(
        &'g loader::Graph,
        &'t TypedReport<'g>,
        Compilability<'t, 'g>,
        TestCompilability<'t, 'g>,
    ),
) {
    installed(test, |request| {
        for files in variants {
            for (name, source) in *files {
                fs::write(request.entry.with_file_name(name), source).unwrap();
            }
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                let limits = AnalysisLimits::default();
                let graph = loader::load_installed(request).unwrap();
                let typed = analyze_typed(&graph, limits).expect_finished("the typed run finishes");
                let analysis = ProgramAnalysis::new(&graph, &typed, limits);
                verify(
                    &graph,
                    &typed,
                    analysis.compilability(),
                    analysis.test_compilability(),
                );
            }
        }
    });
}

fn unsupported_test_site<'g>(
    graph: &'g loader::Graph,
    typed: &TypedReport<'g>,
    result: TestCompilability<'_, 'g>,
) -> Site<'g> {
    assert_no_source_finding(graph, typed);
    match result {
        TestCompilability::Blocked(Blocker::Incomplete { site }) => site,
        other => panic!("expected the unsupported-shape blocker, found {other:?}"),
    }
}

fn unsupported_program_site<'g>(result: Compilability<'_, 'g>) -> Site<'g> {
    match result {
        Compilability::Blocked(Blocker::Incomplete { site }) => site,
        other => panic!("expected the unsupported-shape blocker, found {other:?}"),
    }
}

#[test]
fn the_first_unsupported_expectation_in_test_order_blocks_in_both_import_orders() {
    let alpha = "export function one(): void {}\nexpect (3i32 & 1i32) == 1i32;\nexpect (5i32 & 3i32) == 1i32;\n";
    let beta = "export function two(): void {}\nexpect (7i32 & 1i32) == 1i32;\n";
    let alpha_first =
        "import alpha::one;\nimport beta::two;\nexpect (2i32 & 3i32) == 2i32;\none();\ntwo();\n";
    let beta_first =
        "import beta::two;\nimport alpha::one;\nexpect (2i32 & 3i32) == 2i32;\ntwo();\none();\n";
    analysed(
        "test_mode::the_first_unsupported_expectation_in_test_order_blocks_in_both_import_orders",
        &[
            &[
                ("alpha.rill", alpha),
                ("beta.rill", beta),
                ("main.rill", alpha_first),
            ],
            &[
                ("alpha.rill", alpha),
                ("beta.rill", beta),
                ("main.rill", beta_first),
            ],
        ],
        |graph, typed, _, tests| {
            let site = unsupported_test_site(graph, typed, tests);
            assert_eq!(site.module.path, "alpha.rill");
            assert_eq!(site.span.bytes(), b"(3i32 & 1i32) == 1i32");
        },
    );
}

#[test]
fn an_unsupported_startup_is_not_a_root_of_test_mode() {
    let program = "let bad = 3i32 & 1i32;\nexpect (5i32 & 3i32) == 1i32;\n";
    analysed(
        "test_mode::an_unsupported_startup_is_not_a_root_of_test_mode",
        &[&[("main.rill", program)]],
        |graph, typed, program, tests| {
            assert_eq!(
                unsupported_program_site(program).span.bytes(),
                b"3i32 & 1i32"
            );
            let site = unsupported_test_site(graph, typed, tests);
            assert_eq!(site.span.bytes(), b"(5i32 & 3i32) == 1i32");
        },
    );
}

#[test]
fn a_program_with_no_expectation_is_testable_whatever_its_startup() {
    analysed(
        "test_mode::a_program_with_no_expectation_is_testable_whatever_its_startup",
        &[&[("main.rill", "let bad = 3i32 & 1i32;\n")]],
        |_, _, program, tests| {
            assert!(matches!(
                program,
                Compilability::Blocked(Blocker::Incomplete { .. })
            ));
            let TestCompilability::Testable(tests) = tests else {
                panic!("expected a testable program, found {tests:?}")
            };
            assert!(tests.expectations().is_empty());
            assert!(tests.functions().is_empty());
        },
    );
}

#[test]
fn an_unsupported_function_reached_by_an_expectation_blocks_with_its_span() {
    let program = format!("{MASK}expect mask(3i32, 1i32) == 1i32;\n");
    analysed(
        "test_mode::an_unsupported_function_reached_by_an_expectation_blocks_with_its_span",
        &[&[("main.rill", &program)]],
        |graph, typed, program, tests| {
            assert!(matches!(program, Compilability::Compilable(_)));
            let site = unsupported_test_site(graph, typed, tests);
            assert_eq!(site.span.bytes(), b"a & b");
        },
    );
}

#[test]
fn a_source_finding_is_reported_as_itself_in_test_mode() {
    let program = format!("{REUSE}expect true == true;\n");
    analysed(
        "test_mode::a_source_finding_is_reported_as_itself_in_test_mode",
        &[&[("main.rill", &program)]],
        |_, _, program, tests| {
            let Compilability::Blocked(Blocker::SourceRejected { findings: program }) = program
            else {
                panic!("expected SourceRejected in program mode")
            };
            let TestCompilability::Blocked(Blocker::SourceRejected { findings: tests }) = tests
            else {
                panic!("expected SourceRejected in test mode")
            };
            let found = |findings: &[&compiler::analysis::ownership::Finding<'_>]| {
                findings
                    .iter()
                    .map(|finding| (finding.code(), finding.site.span.bytes().to_vec()))
                    .collect::<Vec<_>>()
            };
            assert_eq!(found(&tests), found(&program));
            assert_eq!(found(&tests), [("R0200", b"value".to_vec())]);
        },
    );
}

fn testable<'r, 'g>(
    result: TestCompilability<'r, 'g>,
) -> compiler::analysis::compilable::TestProgram<'r, 'g> {
    match result {
        TestCompilability::Testable(program) => program,
        TestCompilability::Blocked(blocker) => panic!("blocked: {blocker:?}"),
    }
}

#[test]
fn the_test_program_lists_the_expectations_in_test_order_in_both_import_orders() {
    let alpha = "export function one(): i32 { return 1i32; }\nexpect one() == 1i32;\nexpect 2i32 == 2i32;\n";
    let beta = "export function two(): i32 { return 2i32; }\nexpect two() == 2i32;\n";
    let alpha_first = "import alpha::one;\nimport beta::two;\nlet first = one();\nlet second = two();\nexpect 3i32 == 3i32;\n";
    let beta_first = "import beta::two;\nimport alpha::one;\nlet second = two();\nlet first = one();\nexpect 3i32 == 3i32;\n";
    analysed(
        "test_mode::the_test_program_lists_the_expectations_in_test_order_in_both_import_orders",
        &[
            &[
                ("alpha.rill", alpha),
                ("beta.rill", beta),
                ("main.rill", alpha_first),
            ],
            &[
                ("alpha.rill", alpha),
                ("beta.rill", beta),
                ("main.rill", beta_first),
            ],
        ],
        |_, _, _, tests| {
            let tests = testable(tests);
            let listed: Vec<_> = tests
                .expectations()
                .iter()
                .map(|expectation| {
                    let (start, _) = expectation.span().coordinates().unwrap();
                    (
                        expectation.body().site().module.path.as_str(),
                        start.human().unwrap(),
                        expectation.text().into_owned(),
                    )
                })
                .collect();
            assert_eq!(
                listed,
                [
                    ("alpha.rill", (2, 8), "one() == 1i32".to_owned()),
                    ("alpha.rill", (3, 8), "2i32 == 2i32".to_owned()),
                    ("beta.rill", (2, 8), "two() == 2i32".to_owned()),
                    ("main.rill", (5, 8), "3i32 == 3i32".to_owned()),
                ]
            );
            let functions: Vec<_> = tests
                .functions()
                .iter()
                .map(|body| body.site().module.path.as_str())
                .collect();
            assert_eq!(functions, ["alpha.rill", "beta.rill"]);
        },
    );
}

#[test]
fn an_unsupported_startup_does_not_block_a_supported_expectation() {
    analysed(
        "test_mode::an_unsupported_startup_does_not_block_a_supported_expectation",
        &[&[(
            "main.rill",
            "let bad = 3i32 & 1i32;\nexpect 1i32 == 1i32;\n",
        )]],
        |_, _, program, tests| {
            assert_eq!(
                unsupported_program_site(program).span.bytes(),
                b"3i32 & 1i32"
            );
            let tests = testable(tests);
            let [expectation] = tests.expectations() else {
                panic!("one expectation")
            };
            assert_eq!(expectation.text(), "1i32 == 1i32");
        },
    );
}

#[test]
fn an_unsupported_function_no_expectation_reaches_does_not_block_test_mode() {
    let program = format!("{MASK}expect 1i32 == 1i32;\n");
    analysed(
        "test_mode::an_unsupported_function_no_expectation_reaches_does_not_block_test_mode",
        &[&[("main.rill", &program)]],
        |_, _, _, tests| {
            let tests = testable(tests);
            assert_eq!(tests.expectations().len(), 1);
            assert!(tests.functions().is_empty());
        },
    );
}

#[test]
fn finish_expectation_is_admitted_in_test_mode_only() {
    analysed(
        "test_mode::finish_expectation_is_admitted_in_test_mode_only",
        &[&[("main.rill", "expect 1i32 == 1i32;\n")]],
        |_, _, program, tests| {
            let Compilability::Compilable(program) = program else {
                panic!("a program with an empty startup is compilable: {program:?}")
            };
            assert!(!program.shapes().contains(&Shape::FinishExpectation));
            assert!(testable(tests).shapes().contains(&Shape::FinishExpectation));
        },
    );
}

#[test]
fn a_recursive_call_below_an_expectation_is_admitted() {
    let program = "function loop(n: i32): i32 { return loop(n); }\nexpect loop(1i32) == 1i32;\n";
    analysed(
        "test_mode::a_recursive_call_below_an_expectation_is_admitted",
        &[&[("main.rill", program)]],
        |graph, typed, program_result, tests| {
            assert_no_source_finding(graph, typed);
            let Compilability::Compilable(_) = program_result else {
                panic!("a recursive program is compilable: {program_result:?}")
            };
            let tests = testable(tests);
            let [expectation] = tests.expectations() else {
                panic!("one expectation")
            };
            assert_eq!(expectation.text(), "loop(1i32) == 1i32");
        },
    );
}

#[test]
fn a_grouped_expectation_keeps_its_grouping_in_its_text() {
    analysed(
        "test_mode::a_grouped_expectation_keeps_its_grouping_in_its_text",
        &[&[("main.rill", "expect (((true)));\n")]],
        |_, _, _, tests| {
            let tests = testable(tests);
            let [expectation] = tests.expectations() else {
                panic!("one expectation")
            };
            assert_eq!(expectation.text(), "(((true)))");
        },
    );
}

#[test]
fn an_expectation_computes_each_operand_once_and_ends_with_its_cleanup_then_the_export() {
    let source = "function add(a: i32, b: i32): i32 { return a + b; }\nexpect add(2, 2) == 5;\nexpect (add(1, 1)) == add(1, 1);\n";
    analysed(
        "test_mode::an_expectation_computes_each_operand_once_and_ends_with_its_cleanup_then_the_export",
        &[&[("main.rill", source)]],
        |_, _, _, tests| {
            let tests = testable(tests);
            let [single, doubled] = tests.expectations() else {
                panic!("two expectations")
            };
            for (expectation, calls) in [(single, 1), (doubled, 2)] {
                let mir = expectation.body().mir();
                let path = straight_blocks(mir, mir.entry);
                let last = path.len() - 1;
                assert_eq!(path[last].terminator, Terminator::FinishExpectation);
                let operations: Vec<_> = path.iter().map(|block| &block.operation).collect();
                assert_eq!(
                    operations
                        .iter()
                        .filter(|operation| matches!(operation, Operation::Call { .. }))
                        .count(),
                    calls
                );
                let equalities: Vec<_> = operations
                    .iter()
                    .filter_map(|operation| match operation {
                        Operation::EqualI32 { left, right, into } => Some((left, right, into)),
                        _ => None,
                    })
                    .collect();
                let [(left, right, into)] = equalities.as_slice() else {
                    panic!("exactly one equality: {operations:?}")
                };
                for operand in [left, right] {
                    let writes = operations
                        .iter()
                        .filter(|operation| match operation {
                            Operation::Initialize(place) => place.root.node == operand.root.node,
                            Operation::Call {
                                into: Some(place), ..
                            } => place.root.node == operand.root.node,
                            _ => false,
                        })
                        .count();
                    assert_eq!(writes, 1, "each operand is written once");
                }
                assert!(matches!(
                    &path[last].operation,
                    Operation::Export(exported) if exported.root.node == into.root.node
                ));
                let cleanups: Vec<usize> = path
                    .iter()
                    .enumerate()
                    .filter(|(_, block)| matches!(&block.operation, Operation::Cleanup(_)))
                    .map(|(at, _)| at)
                    .collect();
                assert!(
                    cleanups.iter().all(|at| *at < last),
                    "cleanup comes before the export and the finish"
                );
                assert!(
                    cleanups.is_empty(),
                    "slice 2 admits no owned temporary in an expectation, so its cleanup is empty"
                );
            }
        },
    );
}

#[test]
fn the_published_comparison_decision_names_every_admitted_top_level_form_and_no_other() {
    let source = concat!(
        "function id(x: i32): i32 { return x; }\n",
        "expect 1i32 == 2i32;\n",
        "expect 1i32 != 2i32;\n",
        "expect 1i32 < 2i32;\n",
        "expect 1i32 <= 2i32;\n",
        "expect 1i32 > 2i32;\n",
        "expect 1i32 >= 2i32;\n",
        "expect true == false;\n",
        "expect true != false;\n",
        "expect (1i32 == 2i32);\n",
        "expect 2i32 == 1i32;\n",
        "expect id(1) + 1i32 == 2i32;\n",
        "expect false;\n",
        "expect (if (true) 1i32 == 2i32 else 3i32 == 4i32);\n",
        "expect (match (1i32) { 1 => 1i32 == 2i32, _ => 3i32 == 4i32 });\n",
    );
    analysed(
        "test_mode::the_published_comparison_decision_names_every_admitted_top_level_form_and_no_other",
        &[&[("main.rill", source)]],
        |_, _, _, tests| {
            let tests = testable(tests);
            let expectations = tests.expectations();
            let expected: &[Option<(ComparisonOperator, [&str; 2])>] = &[
                Some((ComparisonOperator::Equal, ["1i32", "2i32"])),
                Some((ComparisonOperator::NotEqual, ["1i32", "2i32"])),
                Some((ComparisonOperator::Less, ["1i32", "2i32"])),
                Some((ComparisonOperator::LessEqual, ["1i32", "2i32"])),
                Some((ComparisonOperator::Greater, ["1i32", "2i32"])),
                Some((ComparisonOperator::GreaterEqual, ["1i32", "2i32"])),
                Some((ComparisonOperator::Equal, ["true", "false"])),
                Some((ComparisonOperator::NotEqual, ["true", "false"])),
                Some((ComparisonOperator::Equal, ["1i32", "2i32"])),
                Some((ComparisonOperator::Equal, ["2i32", "1i32"])),
                Some((ComparisonOperator::Equal, ["id(1) + 1i32", "2i32"])),
                None,
                None,
                None,
            ];
            assert_eq!(expectations.len(), expected.len());
            for (expectation, want) in expectations.iter().zip(expected) {
                let decision = expectation.comparison();
                match (decision, want) {
                    (None, None) => {}
                    (Some(comparison), Some((operator, operands))) => {
                        assert_eq!(comparison.operator(), *operator);
                        let spans = comparison.operand_spans();
                        assert_eq!(
                            [
                                String::from_utf8_lossy(spans[0].bytes()).into_owned(),
                                String::from_utf8_lossy(spans[1].bytes()).into_owned(),
                            ],
                            operands.map(str::to_owned),
                            "{}",
                            expectation.text()
                        );
                    }
                    (other, want) => panic!(
                        "{}: the decision is {:?}, expected {want:?}",
                        expectation.text(),
                        other.is_some()
                    ),
                }
            }
        },
    );
}
