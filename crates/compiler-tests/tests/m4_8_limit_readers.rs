#[path = "support/limit.rs"]
mod limit;

use compiler::analysis::conversions::{RoleHypothesis, analyze_conversions};
use compiler::analysis::generics::{
    BodyCompletion, GenericReport, LimitedGeneric, OutputAgreement, analyze_generics,
};
use compiler::analysis::ordinary::{InputContract::Established, OrdinaryAnalysis, select_inputs};
use compiler::analysis::scalars::BodyOwner;
use compiler::analysis::typed::{TypedCompletion, TypedReport, analyze_typed};
use compiler::analysis::{AnalysisLimits, Run, Type, TypeTerm};
use compiler::loader::{
    Binding, DeclarationKind, Graph, Limits, Origin, Prelude, Request, Selector, load,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new(source: &str) -> Self {
        let f = Self(std::env::temp_dir().join(format!(
            "rill-m4-8-readers-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir(&f.0).unwrap();
        f.write("app/main.rill", source);
        f.write(
            "std/core.rill",
            "export function copy<T>(value: &T): T; export function dispose<T>(value: T): void;",
        );
        f.write(
            "std/convert.rill",
            "export function into<To, From>(value: From): To;",
        );
        f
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
            target: "readers-test".into(),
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

fn named_type<'g>(graph: &'g Graph, name: &str) -> Type<'g> {
    let id = &graph
        .modules()
        .iter()
        .flat_map(|m| &m.declarations)
        .find(|d| d.name.as_deref() == Some(name))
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
        .find(|b| b.public && b.module.origin == Origin::Standard && b.name == name)
        .unwrap()
}

fn checked_run(graph: &Graph, run: &Run<GenericReport<'_>, LimitedGeneric>) -> usize {
    run.as_finished()
        .map_or(0, |report| checked_bodies(graph, report))
}

fn checked_bodies(graph: &Graph, report: &GenericReport<'_>) -> usize {
    graph
        .modules()
        .iter()
        .flat_map(|module| module.declarations.iter().map(move |d| (module, d)))
        .filter(|(_, d)| {
            matches!(
                d.id.kind,
                DeclarationKind::Function | DeclarationKind::Implementation
            )
        })
        .filter(|(module, d)| {
            report
                .body_status(module, BodyOwner::Declaration(&d.id))
                .is_ok_and(|status| status.completion == BodyCompletion::Checked)
        })
        .count()
}

#[derive(Debug)]
struct Permits {
    typed_checked: usize,
    receipt: usize,
    typed_bodies: usize,
    selection: usize,
    generics: usize,
    conversions: usize,
    conversion_report_open: usize,
}

fn permits(graph: &Graph, report: &TypedReport<'_>) -> Permits {
    let limits = AnalysisLimits::default();
    let inventory: &OrdinaryAnalysis<'_> = report.inventory();
    let family = &graph.implementations()[0].family;
    let e = named_type(graph, "E");
    let selection = select_inputs(inventory, family, &[Established(e)], &[], limits)
        .ok()
        .and_then(Run::finished)
        .map_or(0, |selection| usize::from(selection.outcome.is_some()));
    let binding = standard_export(graph, "into");
    let conversions =
        analyze_conversions(inventory, &[RoleHypothesis::Infallible(binding)], limits)
            .ok()
            .and_then(Run::finished)
            .map_or((0, 0), |conversion| {
                (1, checked_run(graph, &conversion.bodies(limits)))
            });
    Permits {
        typed_checked: usize::from(report.completion() == TypedCompletion::Checked),
        receipt: usize::from(report.receipt().is_some()),
        typed_bodies: checked_bodies(graph, report.bodies()),
        selection,
        generics: checked_run(graph, &analyze_generics(inventory, limits)),
        conversions: conversions.1,
        conversion_report_open: conversions.0,
    }
}

fn dominated(limited: &Permits, exact: &Permits) -> bool {
    limited.typed_checked <= exact.typed_checked
        && limited.receipt <= exact.receipt
        && limited.typed_bodies <= exact.typed_bodies
        && limited.selection <= exact.selection
        && limited.generics <= exact.generics
        && limited.conversions <= exact.conversions
        && limited.conversion_report_open <= exact.conversion_report_open
}

const TAIL: &str = "enum E { Left, Right } function g(): bool { return true; } \
    function f<A>(a: A): bool; implement f(a: E): bool { return true; }";

#[track_caller]
fn sweep(source: &str) {
    let source = format!("import std::convert::into; {source} {TAIL}");
    let fixture = Fixture::new(&source);
    let graph = fixture.load();
    let full = analyze_typed(&graph, AnalysisLimits::default())
        .expect_finished("the default limits finish");
    let stats = full.statistics();
    let exact_permits = permits(&graph, &full);
    let exact = AnalysisLimits {
        max_work: stats.work,
        max_entries: stats.entries,
        max_depth: stats.max_depth,
    };
    let mut caps = (0..stats.work)
        .map(|max_work| AnalysisLimits { max_work, ..exact })
        .collect::<Vec<_>>();
    caps.push(AnalysisLimits {
        max_entries: exact.max_entries - 1,
        ..exact
    });
    caps.push(AnalysisLimits {
        max_depth: exact.max_depth - 1,
        ..exact
    });
    let mut limited = 0;
    for cap in caps {
        let run = analyze_typed(&graph, cap);
        let Run::Finished(report) = &run else {
            limited += 1;
            limit::assert_typed_limit(&run);
            continue;
        };
        let found = permits(&graph, report);
        assert!(
            dominated(&found, &exact_permits),
            "at {cap:?}: {found:?} is more permissive than the exact cap {exact_permits:?}"
        );
    }
    assert!(limited > 0, "the sweep saw no limited report");
}

#[test]
fn limited_typed_reports_are_never_more_permissive_with_a_missing_type() {
    sweep("type Gone = { x: Missing };");
}

#[test]
fn limited_typed_reports_are_never_more_permissive_with_a_duplicate_field() {
    sweep("type P = { x: bool; x: bool };");
}

#[test]
fn limited_typed_reports_are_never_more_permissive_with_a_self_recursive_type() {
    sweep("type Loop = { a: Loop };");
}

#[test]
fn limited_typed_reports_are_never_more_permissive_with_a_missing_and_a_recursive_type() {
    sweep("type Gone = { x: Missing }; type Loop = { a: Loop };");
}

#[test]
fn a_limited_typed_inventory_reads_resource_limit() {
    let fixture = Fixture::new(&format!(
        "import std::convert::into; type Gone = {{ x: Missing }}; {TAIL}"
    ));
    let graph = fixture.load();
    let full = analyze_typed(&graph, AnalysisLimits::default())
        .expect_finished("the default limits finish");
    let stats = full.statistics();
    let report = analyze_typed(
        &graph,
        AnalysisLimits {
            max_work: stats.work - 1,
            max_entries: stats.entries,
            max_depth: stats.max_depth,
        },
    );
    limit::assert_typed_limit(&report);
}

#[test]
fn a_limited_selection_names_no_outcome() {
    use compiler::analysis::ordinary::analyze_ordinary;
    let mut known_matches = 0;
    for source in [
        "enum E { Left, Right } function f<A>(a: A): bool; implement f(a: E): bool { return true; }",
        "enum E { Left, Right } enum G { Up } function f<A>(a: A): bool; implement f(a: G): bool { return true; }",
    ] {
        let fixture = Fixture::new(source);
        let graph = fixture.load();
        let family = &graph.implementations()[0].family;
        let e = named_type(&graph, "E");
        let full = analyze_ordinary(&graph, AnalysisLimits::default())
            .expect_finished("the default limits finish");
        let exact = select_inputs(
            &full,
            family,
            &[Established(e.clone())],
            &[],
            AnalysisLimits::default(),
        )
        .unwrap()
        .expect_finished("the default limits finish");
        let work = exact.statistics.work;
        let mut limited = 0;
        for max_work in 0..work {
            let report = select_inputs(
                &full,
                family,
                &[Established(e.clone())],
                &[],
                AnalysisLimits {
                    max_work,
                    ..AnalysisLimits::default()
                },
            )
            .unwrap();
            if let Run::ResourceLimit(known) = &report {
                limited += 1;
                limit::assert_selection_limit(&report);
                known_matches += usize::from(known.known_matches().is_some());
            }
        }
        assert!(limited > 0, "{source}");
    }
    assert!(known_matches > 0, "no limited selection knew a match");
}

fn agreements(graph: &Graph, report: &GenericReport<'_>) -> BTreeMap<(bool, usize, usize), u8> {
    let rank = |agreement: &OutputAgreement<'_>| match agreement {
        OutputAgreement::NotDetermined => 0,
        OutputAgreement::Agrees => 1,
        OutputAgreement::Disagrees { .. } => 2,
    };
    let mut found = BTreeMap::new();
    for (index, module) in graph.modules().iter().enumerate() {
        for node in 0..module.syntax.nodes.len() {
            if let Some(call) = report.ordinary_call(module, node).unwrap() {
                found.insert((true, index, node), rank(&call.output_agreement));
            }
            if let Some(value) = report.ordinary_value(module, node).unwrap() {
                found.insert((false, index, node), rank(&value.output_agreement));
            }
        }
    }
    found
}

#[test]
fn an_output_disagreement_is_published_by_a_finished_run_and_never_by_a_limited_one() {
    let fixture = Fixture::new(
        "import std::convert::into;
         function inner<T,E>(value: T): E;
         implement<U> inner(value: U): i32 { return 1i32; }
         function outer<T,E>(value: T): E;
         implement<U,E> outer(value: U): E where inner(U,E) { while (true) {} }
         let pending: bool = outer(true);",
    );
    let graph = fixture.load();
    let binding = standard_export(&graph, "into");
    let readers = |report: &TypedReport<'_>| {
        let limits = AnalysisLimits::default();
        let inventory = report.inventory();
        let conversions =
            analyze_conversions(inventory, &[RoleHypothesis::Infallible(binding)], limits)
                .ok()
                .and_then(Run::finished)
                .and_then(|conversion| conversion.bodies(limits).finished())
                .map(|bodies| agreements(&graph, &bodies))
                .unwrap_or_default();
        let generics = analyze_generics(inventory, limits)
            .finished()
            .map(|bodies| agreements(&graph, &bodies))
            .unwrap_or_default();
        [agreements(&graph, report.bodies()), generics, conversions]
    };
    let full = analyze_typed(&graph, AnalysisLimits::default())
        .expect_finished("the default limits finish");
    let exact_readers = readers(&full);
    for (reader, exact) in exact_readers.iter().enumerate() {
        assert!(
            exact.values().any(|&agreement| agreement == 2),
            "reader {reader} publishes the disagreement at the exact cap"
        );
    }
    let stats = full.statistics();
    let exact = AnalysisLimits {
        max_work: stats.work,
        max_entries: stats.entries,
        max_depth: stats.max_depth,
    };
    let mut caps = (0..stats.work)
        .map(|max_work| AnalysisLimits { max_work, ..exact })
        .collect::<Vec<_>>();
    caps.push(AnalysisLimits {
        max_entries: exact.max_entries - 1,
        ..exact
    });
    caps.push(AnalysisLimits {
        max_depth: exact.max_depth - 1,
        ..exact
    });
    let mut limited = 0;
    for cap in caps {
        let run = analyze_typed(&graph, cap);
        let Run::Finished(report) = &run else {
            limited += 1;
            limit::assert_typed_limit(&run);
            continue;
        };
        assert_eq!(readers(report), exact_readers, "at {cap:?}");
    }
    assert!(limited > 0, "the sweep saw no limited report");
}
