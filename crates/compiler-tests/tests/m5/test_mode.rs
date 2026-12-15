use super::compilable::assert_no_source_finding;
use super::*;
use compiler::analysis::compilable::{Blocker, Compilability, ProgramAnalysis, TestCompilability};
use compiler::analysis::scalars::Site;
use compiler::analysis::typed::TypedReport;

const MINUS: &str = "function minus(a: i32, b: i32): i32 { return a - b; }\n";
const BOOLEAN_HELPER: &str = "function isReady(): bool { return true; }\n";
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
                let typed = analyze_typed(&graph, limits);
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
    let alpha = "export function one(): void {}\nexpect true == true;\nexpect false == false;\n";
    let beta = "export function two(): void {}\nexpect true == false;\n";
    let alpha_first =
        "import alpha::one;\nimport beta::two;\nexpect false == true;\none();\ntwo();\n";
    let beta_first =
        "import beta::two;\nimport alpha::one;\nexpect false == true;\ntwo();\none();\n";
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
            assert_eq!(site.span.bytes(), b"true == true");
        },
    );
}

#[test]
fn an_unsupported_startup_is_not_a_root_of_test_mode() {
    let program = "let bad = 3i32 - 1i32;\nexpect true == true;\n";
    analysed(
        "test_mode::an_unsupported_startup_is_not_a_root_of_test_mode",
        &[&[("main.rill", program)]],
        |graph, typed, program, tests| {
            assert_eq!(
                unsupported_program_site(program).span.bytes(),
                b"3i32 - 1i32"
            );
            let site = unsupported_test_site(graph, typed, tests);
            assert_eq!(site.span.bytes(), b"true == true");
        },
    );
}

#[test]
fn a_program_with_no_expectation_is_testable_whatever_its_startup() {
    analysed(
        "test_mode::a_program_with_no_expectation_is_testable_whatever_its_startup",
        &[&[("main.rill", "let bad = 3i32 - 1i32;\n")]],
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
    let program = format!("{BOOLEAN_HELPER}expect isReady();\n");
    analysed(
        "test_mode::an_unsupported_function_reached_by_an_expectation_blocks_with_its_span",
        &[&[("main.rill", &program)]],
        |graph, typed, _, tests| {
            let site = unsupported_test_site(graph, typed, tests);
            assert!(
                site.span.bytes().starts_with(b"function isReady("),
                "{:?}",
                String::from_utf8_lossy(site.span.bytes())
            );
        },
    );
}

#[test]
fn an_incomplete_function_reached_by_an_expectation_blocks_with_its_span() {
    let program = format!("{MINUS}expect minus(3i32, 1i32) == 2i32;\n");
    analysed(
        "test_mode::an_incomplete_function_reached_by_an_expectation_blocks_with_its_span",
        &[&[("main.rill", &program)]],
        |graph, typed, program, tests| {
            assert!(matches!(program, Compilability::Compilable(_)));
            let site = unsupported_test_site(graph, typed, tests);
            assert_eq!(site.span.bytes(), b"a - b");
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
