use super::*;
use crate::limit::{Measured, Triple};
use compiler::analysis::compilable::{
    Blocker, Compilability, TestCompilability, compilable_program, compilable_tests,
};
use compiler::analysis::conversions::{PairRequest, RoleHypothesis, analyze_conversions};
use compiler::analysis::generics::analyze_generics;
use compiler::analysis::ordinary::{InputContract::Established, analyze_ordinary, select_inputs};
use compiler::analysis::ownership::{analyze_ownership, lower_body, lower_root};
use compiler::analysis::scalars::BodyOwner;
use compiler::analysis::{DeclarationShape, Run, Type};
use compiler::loader::Binding;
use std::fmt::Debug;

const PROGRAM: &str = "import std::convert::into;
type Pair = { letter: char; number: u32 };
function convertTheLetter(pair: &Pair): u32 { return into<u32>(pair.letter); }
function useIt(): u32 { let pair = Pair { letter: 'x', number: 1u32 }; return convertTheLetter(&pair); }
function spin(flag: bool): i32 { let mut count = 0i32; while (flag) { count = count + 1i32; if (count > 3i32) { break; } } return count; }
let startup: i32 = spin(true);
";

const TESTS_PROGRAM: &str = "function one(): i32 { return 1i32; }
expect one() == 1i32;
";

type Found = (Triple, String);

fn finished<R: Measured + Debug, L>(run: Run<R, L>) -> Option<Found> {
    match run {
        Run::Finished(report) => Some((
            report.measured_triple(),
            format!(
                "{:?} {} {report:?}",
                report.measured_triple(),
                report.measured_completion()
            ),
        )),
        Run::ResourceLimit(_) => None,
    }
}

fn finished_with<R: Debug, L>(
    run: Run<R, L>,
    statistics: impl Fn(&R) -> compiler::analysis::Statistics,
) -> Option<Found> {
    match run {
        Run::Finished(report) => Some((
            triple(statistics(&report)),
            format!("{:?} {report:?}", statistics(&report)),
        )),
        Run::ResourceLimit(_) => None,
    }
}

fn triple(statistics: compiler::analysis::Statistics) -> Triple {
    (statistics.work, statistics.entries, statistics.max_depth)
}

fn boundary(entry: &str, source: &str, mut run: impl FnMut(AnalysisLimits) -> Option<Found>) {
    let measured = run(AnalysisLimits::default())
        .unwrap_or_else(|| panic!("{entry}: the default limits give a limited run\n{source}"));
    let cost = measured.0;
    assert!(
        cost.0 >= 1 && cost.1 >= 1 && cost.2 >= 1,
        "{entry}: the measured cost {cost:?} has an axis below one, so a one-short run cannot fail it\n{source}"
    );
    let exact = AnalysisLimits {
        max_work: cost.0,
        max_entries: cost.1,
        max_depth: cost.2,
    };
    let (_, report) = run(exact)
        .unwrap_or_else(|| panic!("{entry}: the exact cost {cost:?} is limited\n{source}"));
    assert!(
        report == measured.1,
        "{entry}: the exact cap's report differs from the default run\n{source}"
    );
    for (axis, limits) in [
        (
            "work",
            AnalysisLimits {
                max_work: cost.0 - 1,
                ..exact
            },
        ),
        (
            "entries",
            AnalysisLimits {
                max_entries: cost.1 - 1,
                ..exact
            },
        ),
        (
            "depth",
            AnalysisLimits {
                max_depth: cost.2 - 1,
                ..exact
            },
        ),
    ] {
        assert!(
            run(limits).is_none(),
            "{entry}: one short on {axis} finishes\n{source}"
        );
    }
}

fn standard_binding<'g>(
    graph: &'g compiler::loader::Graph,
    module: &str,
    name: &str,
) -> &'g Binding {
    graph
        .bindings()
        .iter()
        .find(|binding| {
            binding.public
                && binding.module.origin == Origin::Standard
                && binding.module.path == module
                && binding.name == name
        })
        .unwrap()
}

fn record_field<'g>(
    ordinary: &compiler::analysis::ordinary::OrdinaryAnalysis<'g>,
    record: &str,
    field: &str,
) -> Type<'g> {
    let found = ordinary
        .type_facts()
        .declarations()
        .find(|d| d.declaration.name.as_deref() == Some(record))
        .unwrap();
    let DeclarationShape::Record { fields } = &found.shape else {
        panic!("{record} is a record");
    };
    fields
        .iter()
        .find(|member| member.declaration.name.as_deref() == Some(field))
        .unwrap()
        .ty
        .clone()
}

fn installed_program(request: InstalledRequest) -> compiler::loader::Graph {
    fs::write(&request.entry, PROGRAM).unwrap();
    loader::load_installed(request).unwrap()
}

#[test]
fn compilable_program_exact_cap_finishes_and_work_and_entries_one_short_limit() {
    installed(
        "boundaries::compilable_program_exact_cap_finishes_and_work_and_entries_one_short_limit",
        |request| {
            let graph = installed_program(request);
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the default limits finish");
            let receipt = typed.receipt().expect("the typed run gives a receipt");
            let report = analyze_ownership(&receipt, AnalysisLimits::default())
                .expect_finished("the default limits finish");
            let run = |caps: AnalysisLimits| compilable_program(&graph, &typed, &report, caps);
            let measured = run(AnalysisLimits::default());
            let cost = match &measured {
                Compilability::Compilable(program) => program.statistics(),
                Compilability::Blocked(blocker) => {
                    panic!(
                        "the rule blocks instead of publishing statistics: {blocker:?}\n{PROGRAM}"
                    )
                }
            };
            assert!(
                cost.work >= 1 && cost.entries >= 1,
                "the rule spends no work or entries: {cost:?}\n{PROGRAM}"
            );
            let exact = AnalysisLimits {
                max_work: cost.work,
                max_entries: cost.entries,
                max_depth: cost.max_depth,
            };
            let at_exact = run(exact);
            assert!(
                format!("{at_exact:?}") == format!("{measured:?}"),
                "the exact caps change what the rule reports\n{PROGRAM}"
            );
            for (axis, limits) in [
                (
                    "work",
                    AnalysisLimits {
                        max_work: cost.work - 1,
                        ..exact
                    },
                ),
                (
                    "entries",
                    AnalysisLimits {
                        max_entries: cost.entries - 1,
                        ..exact
                    },
                ),
            ] {
                let limited = run(limits);
                assert!(
                    matches!(
                        limited,
                        Compilability::Blocked(Blocker::ResourceLimit { .. })
                    ),
                    "the rule at the {axis} cap one short does not give the limited variant\n{PROGRAM}"
                );
            }
        },
    );
}

#[test]
fn compilable_tests_exact_cap_finishes_and_work_and_entries_one_short_limit() {
    installed(
        "boundaries::compilable_tests_exact_cap_finishes_and_work_and_entries_one_short_limit",
        |request| {
            fs::write(&request.entry, TESTS_PROGRAM).unwrap();
            let graph = loader::load_installed(request).unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the default limits finish");
            let receipt = typed.receipt().expect("the typed run gives a receipt");
            let report = analyze_ownership(&receipt, AnalysisLimits::default())
                .expect_finished("the default limits finish");
            let run = |caps: AnalysisLimits| compilable_tests(&graph, &typed, &report, caps);
            let measured = run(AnalysisLimits::default());
            let cost = match &measured {
                TestCompilability::Testable(program) => program.statistics(),
                TestCompilability::Blocked(blocker) => {
                    panic!(
                        "the rule blocks instead of publishing statistics: {blocker:?}\n{TESTS_PROGRAM}"
                    )
                }
            };
            assert!(
                cost.work >= 1 && cost.entries >= 1,
                "the rule spends no work or entries: {cost:?}\n{TESTS_PROGRAM}"
            );
            let exact = AnalysisLimits {
                max_work: cost.work,
                max_entries: cost.entries,
                max_depth: cost.max_depth,
            };
            let at_exact = run(exact);
            assert!(
                format!("{at_exact:?}") == format!("{measured:?}"),
                "the exact caps change what the rule reports\n{TESTS_PROGRAM}"
            );
            for (axis, limits) in [
                (
                    "work",
                    AnalysisLimits {
                        max_work: cost.work - 1,
                        ..exact
                    },
                ),
                (
                    "entries",
                    AnalysisLimits {
                        max_entries: cost.entries - 1,
                        ..exact
                    },
                ),
            ] {
                let limited = run(limits);
                assert!(
                    matches!(
                        limited,
                        TestCompilability::Blocked(Blocker::ResourceLimit { .. })
                    ),
                    "the rule at the {axis} cap one short does not give the limited variant\n{TESTS_PROGRAM}"
                );
            }
        },
    );
}

#[test]
fn analyze_typed_exact_cap_finishes_and_each_axis_one_short_limits() {
    installed(
        "boundaries::analyze_typed_exact_cap_finishes_and_each_axis_one_short_limits",
        |request| {
            let graph = installed_program(request);
            boundary("analyze_typed", PROGRAM, |caps| {
                finished(analyze_typed(&graph, caps))
            });
        },
    );
}

#[test]
fn analyze_ordinary_exact_cap_finishes_and_each_axis_one_short_limits() {
    installed(
        "boundaries::analyze_ordinary_exact_cap_finishes_and_each_axis_one_short_limits",
        |request| {
            let graph = installed_program(request);
            boundary("analyze_ordinary", PROGRAM, |caps| {
                finished(analyze_ordinary(&graph, caps))
            });
        },
    );
}

#[test]
fn analyze_generics_exact_cap_finishes_and_each_axis_one_short_limits() {
    installed(
        "boundaries::analyze_generics_exact_cap_finishes_and_each_axis_one_short_limits",
        |request| {
            let graph = installed_program(request);
            let ordinary = analyze_ordinary(&graph, AnalysisLimits::default())
                .expect_finished("the default limits finish");
            boundary("analyze_generics", PROGRAM, |caps| {
                finished(analyze_generics(&ordinary, caps))
            });
        },
    );
}

#[test]
fn analyze_conversions_exact_cap_finishes_and_each_axis_one_short_limits() {
    installed(
        "boundaries::analyze_conversions_exact_cap_finishes_and_each_axis_one_short_limits",
        |request| {
            let graph = installed_program(request);
            let ordinary = analyze_ordinary(&graph, AnalysisLimits::default())
                .expect_finished("the default limits finish");
            let binding = standard_binding(&graph, "convert.rill", "into");
            let roles = [RoleHypothesis::Infallible(binding)];
            boundary("analyze_conversions", PROGRAM, |caps| {
                finished(analyze_conversions(&ordinary, &roles, caps).unwrap())
            });
        },
    );
}

#[test]
fn select_inputs_exact_cap_finishes_and_each_axis_one_short_limits() {
    installed(
        "boundaries::select_inputs_exact_cap_finishes_and_each_axis_one_short_limits",
        |request| {
            let graph = installed_program(request);
            let ordinary = analyze_ordinary(&graph, AnalysisLimits::default())
                .expect_finished("the default limits finish");
            let copy = standard_binding(&graph, "core.rill", "copy");
            let compiler::loader::Target::Declaration(family) = &copy.target else {
                panic!("copy is a declaration");
            };
            let letter = record_field(&ordinary, "Pair", "letter");
            let input = [Established(letter)];
            boundary("select_inputs", PROGRAM, |caps| {
                finished_with(
                    select_inputs(&ordinary, family, &input, &[], caps).unwrap(),
                    |report| report.statistics,
                )
            });
        },
    );
}

#[test]
fn query_pair_exact_cap_finishes_and_each_axis_one_short_limits() {
    installed(
        "boundaries::query_pair_exact_cap_finishes_and_each_axis_one_short_limits",
        |request| {
            let graph = installed_program(request);
            let ordinary = analyze_ordinary(&graph, AnalysisLimits::default())
                .expect_finished("the default limits finish");
            let binding = standard_binding(&graph, "convert.rill", "into");
            let roles = [RoleHypothesis::Infallible(binding)];
            let conversions = analyze_conversions(&ordinary, &roles, AnalysisLimits::default())
                .unwrap()
                .expect_finished("the default limits finish");
            let letter = record_field(&ordinary, "Pair", "letter");
            let number = record_field(&ordinary, "Pair", "number");
            let compiler::loader::Target::Declaration(id) = &binding.target else {
                panic!("into is a declaration");
            };
            let request = PairRequest {
                destination: &number,
                source: &letter,
                source_filter: None,
                expected_error: None,
            };
            boundary("query_pair", PROGRAM, |caps| {
                finished_with(
                    conversions.query_pair(id, request, caps).unwrap(),
                    |report| report.statistics,
                )
            });
        },
    );
}

#[test]
fn analyze_ownership_exact_cap_finishes_and_each_axis_one_short_limits() {
    installed(
        "boundaries::analyze_ownership_exact_cap_finishes_and_each_axis_one_short_limits",
        |request| {
            let graph = installed_program(request);
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the default limits finish");
            let receipt = typed.receipt().expect("the typed run gives a receipt");
            boundary("analyze_ownership", PROGRAM, |caps| {
                finished(analyze_ownership(&receipt, caps))
            });
        },
    );
}

#[test]
fn lower_body_exact_cap_finishes_and_each_axis_one_short_limits() {
    installed(
        "boundaries::lower_body_exact_cap_finishes_and_each_axis_one_short_limits",
        |request| {
            let graph = installed_program(request);
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the default limits finish");
            let receipt = typed.receipt().expect("the typed run gives a receipt");
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            let owners = module
                .declarations
                .iter()
                .filter(|declaration| {
                    declaration.id.kind == compiler::loader::DeclarationKind::Function
                })
                .map(|declaration| &declaration.id);
            for id in owners {
                let id = id.clone();
                boundary("lower_body", PROGRAM, |caps| {
                    finished(lower_body(&receipt, module, &id, caps).unwrap())
                });
            }
        },
    );
}

#[test]
fn lower_root_exact_cap_finishes_and_each_axis_one_short_limits() {
    installed(
        "boundaries::lower_root_exact_cap_finishes_and_each_axis_one_short_limits",
        |request| {
            let graph = installed_program(request);
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the default limits finish");
            let receipt = typed.receipt().expect("the typed run gives a receipt");
            let module = graph
                .modules()
                .iter()
                .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                .unwrap();
            let owners = module
                .declarations
                .iter()
                .filter(|declaration| {
                    declaration.id.kind == compiler::loader::DeclarationKind::Function
                })
                .map(|declaration| &declaration.id);
            for id in owners {
                let owner = BodyOwner::Declaration(id);
                boundary("lower_root", PROGRAM, |caps| {
                    finished(lower_root(&receipt, module, owner, caps).unwrap())
                });
            }
            let owner = BodyOwner::Startup;
            boundary("lower_root", PROGRAM, |caps| {
                finished(lower_root(&receipt, module, owner, caps).unwrap())
            });
        },
    );
}
