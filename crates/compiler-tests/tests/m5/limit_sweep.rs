use super::*;
use crate::limit::{Measured, Triple};
use compiler::analysis::conversions::{PairRequest, RoleHypothesis, analyze_conversions};
use compiler::analysis::declarations::{Contract, PreludeContracts, Schema, check_declarations};
use compiler::analysis::generics::{GenericReport, OutputAgreement, analyze_generics};
use compiler::analysis::ordinary::{InputContract::Established, analyze_ordinary, select_inputs};
use compiler::analysis::ownership::{analyze_ownership, lower_body, lower_root};
use compiler::analysis::scalars::{BodyOwner, check_scalars};
use compiler::analysis::{DeclarationShape, Run, Type, TypeTerm, analyze_declaration_types};
use compiler::loader::{
    Binding, DeclarationKind, Graph, Limits, Prelude, Request, Selector, Target, load,
};
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

fn caps(cost: Triple) -> Vec<AnalysisLimits> {
    let exact = AnalysisLimits {
        max_work: cost.0,
        max_entries: cost.1,
        max_depth: cost.2,
    };
    let work = (0..=cost.0).map(|max_work| AnalysisLimits { max_work, ..exact });
    let entries = (0..=cost.1).map(|max_entries| AnalysisLimits {
        max_entries,
        ..exact
    });
    let depth = (0..=cost.2).map(|max_depth| AnalysisLimits { max_depth, ..exact });
    work.chain(entries).chain(depth).collect()
}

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

fn checked<R: Debug, F: Debug, L>(
    result: Result<R, Run<F, L>>,
    receipt: impl Fn(&R) -> compiler::analysis::Statistics,
    failure: impl Fn(&F) -> compiler::analysis::Statistics,
) -> Option<Found> {
    match result {
        Ok(found) => Some((triple(receipt(&found)), format!("receipt {found:?}"))),
        Err(Run::Finished(found)) => Some((triple(failure(&found)), format!("failure {found:?}"))),
        Err(Run::ResourceLimit(_)) => None,
    }
}

fn triple(statistics: compiler::analysis::Statistics) -> Triple {
    (statistics.work, statistics.entries, statistics.max_depth)
}

#[derive(Default)]
struct Sweeps {
    runs: BTreeMap<&'static str, usize>,
    limited: BTreeMap<&'static str, usize>,
}

impl Sweeps {
    #[track_caller]
    fn sweep(
        &mut self,
        entry: &'static str,
        source: &str,
        cost: Triple,
        mut run: impl FnMut(AnalysisLimits) -> Option<Found>,
    ) {
        let (measured, exact) = run(AnalysisLimits {
            max_work: cost.0,
            max_entries: cost.1,
            max_depth: cost.2,
        })
        .unwrap_or_else(|| panic!("{entry}: the exact cost {cost:?} is limited\n{source}"));
        assert_eq!(
            measured, cost,
            "{entry}: the exact cap's statistics differ from its cost\n{source}"
        );
        let (_, default) = run(AnalysisLimits::default())
            .unwrap_or_else(|| panic!("{entry}: the default limits give a limited run\n{source}"));
        assert_eq!(
            default, exact,
            "{entry}: the default limits differ from the exact cap\n{source}"
        );
        for cap in caps(cost) {
            *self.runs.entry(entry).or_default() += 1;
            let below = cap.max_work < cost.0 || cap.max_entries < cost.1 || cap.max_depth < cost.2;
            match run(cap) {
                None => *self.limited.entry(entry).or_default() += 1,
                Some((used, found)) => {
                    assert!(
                        !below,
                        "{entry}: at {cap:?}, below the exact cost {cost:?} on an axis, a run finishes\n{source}"
                    );
                    assert!(
                        used.0 <= cap.max_work
                            && used.1 <= cap.max_entries
                            && used.2 <= cap.max_depth,
                        "{entry}: a run finishes with statistics {used:?} that exceed its cap {cap:?}\n{source}"
                    );
                    assert!(
                        found == exact,
                        "{entry}: at {cap:?} a run finishes with a report that differs from the exact cap {cost:?}\n{source}"
                    );
                }
            }
        }
    }
}

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture(std::path::PathBuf);

impl Fixture {
    fn new(source: &str) -> Self {
        let fixture = Self(std::env::temp_dir().join(format!(
            "rill-limit-sweep-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir(&fixture.0).unwrap();
        fixture.write("app/main.rill", source);
        fixture.write(
            "std/core.rill",
            "export function copy<T>(value: &T): T; export function dispose<T>(value: T): void;",
        );
        fixture.write(
            "std/convert.rill",
            "export function into<To, From>(value: From): To;",
        );
        fixture
    }

    fn write(&self, path: &str, source: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }

    fn load(&self) -> Graph {
        load(Request {
            entry: self.0.join("app/main.rill"),
            standard_root: self.0.join("std"),
            prelude: Prelude {
                copy: Selector {
                    module: "core.rill".into(),
                    name: "copy".into(),
                },
                dispose: Selector {
                    module: "core.rill".into(),
                    name: "dispose".into(),
                },
            },
            target: "limit-sweep".into(),
            options: BTreeMap::new(),
            test_mode: false,
            limits: Limits::default(),
        })
        .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn contracts(graph: &Graph) -> PreludeContracts<'_> {
    PreludeContracts {
        copy: Contract {
            declaration: &graph.prelude().copy,
            schema: Schema::BorrowedCopy,
        },
        dispose: Contract {
            declaration: &graph.prelude().dispose,
            schema: Schema::ConsumingDispose,
        },
    }
}

fn named_type<'g>(graph: &'g Graph, name: &str) -> Type<'g> {
    let id = &graph
        .modules()
        .iter()
        .flat_map(|module| &module.declarations)
        .find(|declaration| declaration.name.as_deref() == Some(name))
        .unwrap()
        .id;
    Arc::new(TypeTerm::Nominal {
        declaration: id,
        arguments: Vec::new(),
    })
}

fn standard_export<'g>(graph: &'g Graph, name: &str) -> &'g Binding {
    graph
        .bindings()
        .iter()
        .find(|binding| {
            binding.public && binding.module.origin == Origin::Standard && binding.name == name
        })
        .unwrap()
}

const TAIL: &str = "enum E { Left, Right } function g(): bool { return true; } \
    function f<A>(a: A): bool; implement f(a: E): bool { return true; }";

const LIBRARY_SOURCES: [&str; 7] = [
    "type Gone = { x: Missing };",
    "type P = { x: bool; x: bool };",
    "type Loop = { a: Loop };",
    "function id<T>(x: T): T { return x; }
     function two<A, B>(a: A, b: B): A { return id(a); }
     let q = two(1i32, true);",
    "function inner<T,E>(value: T): E;
     implement<U> inner(value: U): i32 { return 1i32; }
     function outer<T,E>(value: T): E;
     implement<U,E> outer(value: U): E where inner(U,E) { while (true) {} }
     let pending: bool = outer(true);",
    "enum Input { Tag }
     type Wrap<T> = { value: T };
     type Observed = { goal: Wrap<Input>; source: Input.Tag; receiver: Input };
     implement<T> into<Wrap<T>>(value: T): Wrap<T> { return Wrap<T> { value: value }; }
     implement into<Wrap<Input>>(value: Input): Wrap<Input> { return Wrap<Input> { value: value }; }
     function use1(i: Input): Wrap<Input> { return into(i); }
     let w: Wrap<i32> = into(1i32);",
    "function a(): i32 { return true; }",
];

fn library_entries(sweeps: &mut Sweeps, body: &str, known: &mut usize) {
    let source = format!("import std::convert::into; {body} {TAIL}");
    let fixture = Fixture::new(&source);
    let graph = fixture.load();
    let limits = AnalysisLimits::default();

    let typed = analyze_typed(&graph, limits).expect_finished("the default limits finish");
    sweeps.sweep("analyze_typed", &source, typed.measured_triple(), |cap| {
        finished(analyze_typed(&graph, cap))
    });

    let ordinary = analyze_ordinary(&graph, limits).expect_finished("the default limits finish");
    sweeps.sweep(
        "analyze_ordinary",
        &source,
        ordinary.measured_triple(),
        |cap| finished(analyze_ordinary(&graph, cap)),
    );

    let generics = analyze_generics(&ordinary, limits).expect_finished("the default limits finish");
    sweeps.sweep(
        "analyze_generics",
        &source,
        generics.measured_triple(),
        |cap| finished(analyze_generics(&ordinary, cap)),
    );

    let binding = standard_export(&graph, "into");
    let roles = [RoleHypothesis::Infallible(binding)];
    let conversions = analyze_conversions(&ordinary, &roles, limits)
        .unwrap()
        .expect_finished("the default limits finish");
    sweeps.sweep(
        "analyze_conversions",
        &source,
        conversions.measured_triple(),
        |cap| finished(analyze_conversions(&ordinary, &roles, cap).unwrap()),
    );
    let bodies = conversions
        .bodies(limits)
        .expect_finished("the default limits finish");
    sweeps.sweep(
        "ConversionReport::bodies",
        &source,
        bodies.measured_triple(),
        |cap| finished(conversions.bodies(cap)),
    );

    let family = &graph
        .modules()
        .iter()
        .flat_map(|module| &module.declarations)
        .find(|declaration| declaration.name.as_deref() == Some("f"))
        .unwrap()
        .id;
    let input = [Established(named_type(&graph, "E"))];
    if let Ok(selection) = select_inputs(&ordinary, family, &input, &[], limits) {
        let selection = selection.expect_finished("the default limits finish");
        sweeps.sweep(
            "select_inputs",
            &source,
            triple(selection.statistics),
            |cap| {
                let run = select_inputs(&ordinary, family, &input, &[], cap).unwrap();
                if let Run::ResourceLimit(limited) = &run {
                    *known += usize::from(limited.known_matches().is_some());
                }
                finished_with(run, |report| report.statistics)
            },
        );
    }

    if let Some(observed) = ordinary
        .type_facts()
        .declarations()
        .find(|d| d.declaration.name.as_deref() == Some("Observed"))
    {
        let DeclarationShape::Record { fields } = &observed.shape else {
            panic!("Observed is a record");
        };
        let Target::Declaration(id) = &binding.target else {
            panic!("into is a declaration");
        };
        let request = PairRequest {
            destination: &fields[0].ty,
            source: &fields[1].ty,
            source_filter: None,
            expected_error: None,
        };
        let pair = conversions
            .query_pair(id, request, limits)
            .unwrap()
            .expect_finished("the default limits finish");
        sweeps.sweep("query_pair", &source, triple(pair.statistics), |cap| {
            finished_with(
                conversions.query_pair(id, request, cap).unwrap(),
                |report| report.statistics,
            )
        });
    }
}

fn publishes_a_disagreement(graph: &Graph, report: &GenericReport<'_>) -> bool {
    let disagrees =
        |agreement: &OutputAgreement<'_>| matches!(agreement, OutputAgreement::Disagrees { .. });
    graph.modules().iter().any(|module| {
        (0..module.syntax.nodes.len()).any(|node| {
            report
                .ordinary_call(module, node)
                .unwrap()
                .is_some_and(|call| disagrees(&call.output_agreement))
                || report
                    .ordinary_value(module, node)
                    .unwrap()
                    .is_some_and(|value| disagrees(&value.output_agreement))
        })
    })
}

#[test]
fn every_reader_of_a_finished_run_publishes_an_output_disagreement() {
    let source = format!("import std::convert::into; {} {TAIL}", LIBRARY_SOURCES[4]);
    let fixture = Fixture::new(&source);
    let graph = fixture.load();
    let limits = AnalysisLimits::default();

    let typed = analyze_typed(&graph, limits).expect_finished("the default limits finish");
    let generics =
        analyze_generics(typed.inventory(), limits).expect_finished("the default limits finish");
    let roles = [RoleHypothesis::Infallible(standard_export(&graph, "into"))];
    let conversions = analyze_conversions(typed.inventory(), &roles, limits)
        .unwrap()
        .expect_finished("the default limits finish");
    let bodies = conversions
        .bodies(limits)
        .expect_finished("the default limits finish");

    let silent: Vec<&str> = [
        ("the typed report's bodies()", typed.bodies()),
        ("analyze_generics", &generics),
        ("ConversionReport::bodies", &bodies),
    ]
    .into_iter()
    .filter(|(_, report)| !publishes_a_disagreement(&graph, report))
    .map(|(reader, _)| reader)
    .collect();
    assert_eq!(
        silent,
        Vec::<&str>::new(),
        "readers that lose the disagreement of a finished run"
    );
}

const CHECK_SOURCES: [&str; 4] = [
    "type Point = { x: i32 }; function f(p: &mut Point): i32 { p.x = 2; return p.x; }",
    "type Gone = { x: Missing };",
    "function a(): i32 { return true; }",
    "enum E { A(bool), B } function f(x: E): i32 { return match (x) { E.A(true) => 1, E.A(false) => 2, E.B => 3 }; }",
];

fn check_entries(sweeps: &mut Sweeps, source: &str) {
    let fixture = Fixture::new(source);
    let graph = fixture.load();
    let limits = AnalysisLimits::default();

    let types = analyze_declaration_types(&graph, limits);
    let cost = match &types {
        Ok(receipt) => receipt.statistics(),
        Err(Run::Finished(failure)) => failure.statistics,
        Err(Run::ResourceLimit(_)) => panic!("the default limits finish"),
    };
    sweeps.sweep("analyze_declaration_types", source, triple(cost), |cap| {
        checked(
            analyze_declaration_types(&graph, cap),
            |receipt| receipt.statistics(),
            |failure| failure.statistics,
        )
    });
    let Ok(types) = types else { return };

    let declarations = check_declarations(&types, contracts(&graph), limits);
    let cost = match &declarations {
        Ok(receipt) => receipt.statistics(),
        Err(Run::Finished(failure)) => failure.statistics,
        Err(Run::ResourceLimit(_)) => panic!("the default limits finish"),
    };
    sweeps.sweep("check_declarations", source, triple(cost), |cap| {
        checked(
            check_declarations(&types, contracts(&graph), cap),
            |receipt| receipt.statistics(),
            |failure| failure.statistics,
        )
    });
    let Ok(declarations) = declarations else {
        return;
    };

    let scalars = check_scalars(&declarations, limits);
    let cost = match &scalars {
        Ok(receipt) => receipt.statistics(),
        Err(Run::Finished(failure)) => failure.statistics,
        Err(Run::ResourceLimit(_)) => panic!("the default limits finish"),
    };
    sweeps.sweep("check_scalars", source, triple(cost), |cap| {
        checked(
            check_scalars(&declarations, cap),
            |receipt| receipt.statistics(),
            |failure| failure.statistics,
        )
    });

    let data = compiler::analysis::data::check_data(&declarations, limits);
    let cost = match &data {
        Ok(receipt) => receipt.statistics(),
        Err(Run::Finished(failure)) => failure.statistics,
        Err(Run::ResourceLimit(_)) => panic!("the default limits finish"),
    };
    sweeps.sweep("check_data", source, triple(cost), |cap| {
        checked(
            compiler::analysis::data::check_data(&declarations, cap),
            |receipt| receipt.statistics(),
            |failure| failure.statistics,
        )
    });
}

const INSTALLED_SOURCE: &str = "
    function kept(flag: bool, text: string): string {
        if (flag) { let taken = text; }
        return text;
    }
    function moved(text: string): string {
        let taken = text;
        return taken;
    }
    let startup: string = moved(\"a\");
";

fn installed_entries(sweeps: &mut Sweeps, request: InstalledRequest) {
    fs::write(&request.entry, INSTALLED_SOURCE).unwrap();
    let graph = loader::load_installed(request).unwrap();
    let limits = AnalysisLimits::default();
    let source = INSTALLED_SOURCE;

    let typed = analyze_typed(&graph, limits).expect_finished("the default limits finish");
    sweeps.sweep("analyze_typed", source, typed.measured_triple(), |cap| {
        finished(analyze_typed(&graph, cap))
    });
    let receipt = typed.receipt().expect("the typed run gives a receipt");

    let ownership =
        analyze_ownership(&receipt, limits).expect_finished("the default limits finish");
    sweeps.sweep(
        "analyze_ownership",
        source,
        ownership.measured_triple(),
        |cap| finished(analyze_ownership(&receipt, cap)),
    );

    let module = graph
        .modules()
        .iter()
        .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
        .unwrap();
    let owners = module
        .declarations
        .iter()
        .filter(|declaration| declaration.id.kind == DeclarationKind::Function)
        .map(|declaration| &declaration.id);
    for id in owners {
        let body = lower_body(&receipt, module, id, limits)
            .unwrap()
            .expect_finished("the default limits finish");
        sweeps.sweep("lower_body", source, body.measured_triple(), |cap| {
            finished(lower_body(&receipt, module, id, cap).unwrap())
        });
        let owner = BodyOwner::Declaration(id);
        let root = lower_root(&receipt, module, owner, limits)
            .unwrap()
            .expect_finished("the default limits finish");
        sweeps.sweep("lower_root", source, root.measured_triple(), |cap| {
            finished(lower_root(&receipt, module, owner, cap).unwrap())
        });
    }
    let startup = lower_root(&receipt, module, BodyOwner::Startup, limits)
        .unwrap()
        .expect_finished("the default limits finish");
    sweeps.sweep("lower_root", source, startup.measured_triple(), |cap| {
        finished(lower_root(&receipt, module, BodyOwner::Startup, cap).unwrap())
    });
}

#[test]
fn at_every_cap_a_source_gives_the_limited_variant_or_the_exact_caps_report() {
    installed(
        "limit_sweep::at_every_cap_a_source_gives_the_limited_variant_or_the_exact_caps_report",
        |request| {
            let mut sweeps = Sweeps::default();
            let mut known_selection = 0;
            for body in LIBRARY_SOURCES {
                library_entries(&mut sweeps, body, &mut known_selection);
            }
            for source in CHECK_SOURCES {
                check_entries(&mut sweeps, source);
            }
            installed_entries(&mut sweeps, request);
            for entry in [
                "analyze_typed",
                "analyze_ordinary",
                "analyze_generics",
                "analyze_conversions",
                "ConversionReport::bodies",
                "select_inputs",
                "query_pair",
                "analyze_ownership",
                "lower_body",
                "lower_root",
                "analyze_declaration_types",
                "check_declarations",
                "check_scalars",
                "check_data",
            ] {
                assert!(
                    sweeps.limited.get(entry).copied().unwrap_or(0) > 0,
                    "no run of {entry} was limited: {:?}",
                    sweeps.runs
                );
            }
            assert!(known_selection > 0, "no limited selection knew a match");
        },
    );
}
