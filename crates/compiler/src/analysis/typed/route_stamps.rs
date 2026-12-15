use super::*;
use crate::analysis::installed_probe::{installed_probe, probe_root};
use crate::analysis::ownership::analyze_ownership;
use crate::loader::{self, Declaration, DeclarationKind, InstalledRequest, Origin};
use std::path::PathBuf;

const HELLO_WORLD: &str = "import std::log;\n\nlog(\"hello world\");\n";
const LIST_ONLY: &str =
    "import std::collection::first;\n\nlet xs = [1, 2];\nlet head = first(&xs);\n";
const LIST_AND_OUTPUT: &str = "import std::log;
import std::collection::{first, get as at};
import std::string::append;
import std::option::Option;

let arguments = [\"Ada\", \"Lin\"];
let name = match (at(&arguments, 1u64)) {
  Option.Some(given) => given,
  Option.None => &\"world\",
};
let mut greeting = \"Hello \";
append(&mut greeting, name);
log(&greeting);
";
const OVERLAPPING_FIRST: &str = "import std::collection::{List, first};
import std::option::Option;

type Key = { value: i32 };
implement first<&List<Key>, &Key>(source: &List<Key>): Option<&Key> { return Option.None; }
function use(xs: &List<Key>): void { let head = first(xs); }
";

fn graphs(root: &std::path::Path, source: &str, mut check: impl FnMut(&loader::Graph)) {
    std::fs::write(root.join("main.rill"), source).unwrap();
    for test_mode in [false, true] {
        let graph = loader::load_installed(InstalledRequest {
            entry: PathBuf::from(root).join("main.rill"),
            target: env!("RILL_ANALYSIS_TARGET").into(),
            options: Default::default(),
            test_mode,
            limits: Default::default(),
        })
        .unwrap();
        check(&graph);
    }
}

fn standard_implementations(graph: &loader::Graph) -> Vec<&Declaration> {
    graph
        .modules()
        .iter()
        .filter(|module| module.key.origin == Origin::Standard)
        .flat_map(|module| &module.declarations)
        .filter(|declaration| declaration.id.kind == DeclarationKind::Implementation)
        .collect()
}

fn standard_families(graph: &loader::Graph) -> Vec<&Declaration> {
    graph
        .modules()
        .iter()
        .filter(|module| module.key.origin == Origin::Standard)
        .flat_map(|module| &module.declarations)
        .filter(|declaration| declaration.id.kind == DeclarationKind::Family)
        .collect()
}

fn standard_paths(graph: &loader::Graph) -> Vec<&str> {
    let mut paths: Vec<_> = graph
        .modules()
        .iter()
        .filter(|module| module.key.origin == Origin::Standard)
        .map(|module| module.key.path.as_str())
        .collect();
    paths.sort_unstable();
    paths
}

fn scanned_route(
    typed: &TypedReport<'_>,
    declaration: &Declaration,
) -> Option<ImplementationRoute> {
    if typed.collection_protection().any(|scope| {
        scope.coverage == OwnershipCoverage::Clear
            && scope
                .provider
                .is_some_and(|provider| provider.implementation.id == declaration.id)
            && matches!(
                scope.operation,
                CollectionOperation::Get
                    | CollectionOperation::First
                    | CollectionOperation::CopyList
                    | CollectionOperation::DisposeList
            )
    }) {
        return Some(ImplementationRoute::Collection);
    }
    let family = &typed
        .inventory()
        .graph()
        .implementation(&declaration.id)?
        .family;
    if typed.output_family(family).is_some() {
        return Some(ImplementationRoute::Output);
    }
    let provider = typed
        .primitive_providers()
        .iter()
        .find(|provider| std::ptr::eq(provider.implementation, declaration))?;
    match (provider.role, provider.primitive) {
        (PrimitiveRole::Equality, Primitive::I32) => Some(ImplementationRoute::Equality),
        (PrimitiveRole::Copy | PrimitiveRole::Dispose, _) => Some(ImplementationRoute::Scalar),
        _ => None,
    }
}

fn routes(graph: &loader::Graph, typed: &TypedReport<'_>) -> Vec<Option<ImplementationRoute>> {
    standard_implementations(graph)
        .into_iter()
        .map(|declaration| {
            let stamped = typed.implementation_route(&declaration.id);
            assert_eq!(
                stamped,
                scanned_route(typed, declaration),
                "{} in {}",
                String::from_utf8_lossy(declaration.span.bytes()),
                declaration.id.module.path
            );
            stamped
        })
        .collect()
}

fn count(found: &[Option<ImplementationRoute>], route: Option<ImplementationRoute>) -> usize {
    found.iter().filter(|stamped| **stamped == route).count()
}

fn check(name: &str, source: &str, verify: impl Fn(&loader::Graph, &TypedReport<'_>)) {
    let Some(root) = probe_root() else {
        return installed_probe(module_path!(), name, source);
    };
    graphs(&root, source, |graph| {
        let typed = analyze_typed(graph, AnalysisLimits::default());
        verify(
            graph,
            typed.as_finished().expect("the default limits finish"),
        );
    });
}

#[test]
fn a_graph_of_core_alone_stamps_only_the_provider_routes() {
    check(
        "a_graph_of_core_alone_stamps_only_the_provider_routes",
        "",
        |graph, typed| {
            assert_eq!(standard_paths(graph), ["core.rill"]);
            let found = routes(graph, typed);
            assert!(count(&found, Some(ImplementationRoute::Scalar)) > 0);
            for route in [
                ImplementationRoute::Collection,
                ImplementationRoute::Output,
                ImplementationRoute::Equality,
            ] {
                assert_eq!(count(&found, Some(route)), 0, "{route:?}");
            }
        },
    );
}

#[test]
fn a_graph_without_collection_stamps_the_output_family_and_no_collection_route() {
    check(
        "a_graph_without_collection_stamps_the_output_family_and_no_collection_route",
        HELLO_WORLD,
        |graph, typed| {
            let paths = standard_paths(graph);
            assert!(paths.contains(&"output.rill"), "{paths:?}");
            assert!(!paths.contains(&"collection.rill"), "{paths:?}");
            let found = routes(graph, typed);
            assert_eq!(count(&found, Some(ImplementationRoute::Collection)), 0);
            assert!(count(&found, Some(ImplementationRoute::Output)) > 0);
            let mut stamped = 0;
            for family in standard_families(graph) {
                let fact = typed.output_family_fact(&family.id);
                assert_eq!(
                    fact,
                    typed.output_family(&family.id),
                    "{}",
                    String::from_utf8_lossy(family.span.bytes())
                );
                stamped += usize::from(fact.is_some());
            }
            assert!(stamped > 0);
        },
    );
}

#[test]
fn a_graph_without_output_stamps_the_collection_winners_and_no_output_route() {
    check(
        "a_graph_without_output_stamps_the_collection_winners_and_no_output_route",
        LIST_ONLY,
        |graph, typed| {
            let paths = standard_paths(graph);
            assert!(paths.contains(&"collection.rill"), "{paths:?}");
            assert!(!paths.contains(&"output.rill"), "{paths:?}");
            let found = routes(graph, typed);
            assert!(count(&found, Some(ImplementationRoute::Collection)) > 0);
            assert_eq!(count(&found, Some(ImplementationRoute::Output)), 0);
        },
    );
}

#[test]
fn a_graph_with_collection_and_output_stamps_every_route_the_scan_finds() {
    check(
        "a_graph_with_collection_and_output_stamps_every_route_the_scan_finds",
        LIST_AND_OUTPUT,
        |graph, typed| {
            let found = routes(graph, typed);
            for route in [ImplementationRoute::Collection, ImplementationRoute::Output] {
                assert!(count(&found, Some(route)) > 0, "{route:?}");
            }
        },
    );
}

#[test]
fn an_overlapping_collection_scope_stamps_no_route_where_the_scan_finds_none() {
    check(
        "an_overlapping_collection_scope_stamps_no_route_where_the_scan_finds_none",
        OVERLAPPING_FIRST,
        |graph, typed| {
            let first = typed
                .collection_protection()
                .find(|scope| {
                    scope.operation == CollectionOperation::First
                        && scope.provider.is_some()
                        && scope.coverage == OwnershipCoverage::Overlap
                })
                .and_then(|scope| scope.provider)
                .expect("an overlapping first scope");
            assert_eq!(typed.implementation_route(&first.implementation.id), None);
            let found = routes(graph, typed);
            assert!(count(&found, Some(ImplementationRoute::Collection)) > 0);
        },
    );
}

type TypedRun<'g> = Run<TypedReport<'g>, LimitedTyped<'g>>;

#[derive(Debug, PartialEq)]
struct Outcome {
    completion: Option<TypedCompletion>,
    statistics: Statistics,
    protection: Vec<String>,
    ownership: Option<(String, Statistics, usize)>,
}

fn outcome(run: &TypedRun<'_>, limits: AnalysisLimits) -> Outcome {
    let typed = match run {
        Run::Finished(typed) => typed,
        Run::ResourceLimit(limited) => {
            return Outcome {
                completion: None,
                statistics: limited.statistics(),
                protection: Vec::new(),
                ownership: None,
            };
        }
    };
    let ownership = typed
        .receipt()
        .map(|receipt| match analyze_ownership(&receipt, limits) {
            Run::Finished(report) => (
                format!("{:?}", report.completion()),
                report.statistics(),
                report.findings().len(),
            ),
            Run::ResourceLimit(limited) => ("ResourceLimit".to_owned(), limited.statistics(), 0),
        });
    Outcome {
        completion: Some(typed.completion()),
        statistics: typed.statistics(),
        protection: typed
            .collection_protection()
            .map(|scope| {
                format!(
                    "{:?} {:?} {:?}",
                    scope.operation,
                    scope.coverage,
                    scope
                        .provider
                        .map(|provider| provider.implementation.id.ordinal)
                )
            })
            .collect(),
        ownership,
    }
}

fn inventory_of<'a, 'g>(run: &'a TypedRun<'g>) -> &'a OrdinaryAnalysis<'g> {
    match run {
        Run::Finished(typed) => &typed.inventory,
        Run::ResourceLimit(limited) => &limited.inventory,
    }
}

fn into_inventory(run: TypedRun<'_>) -> OrdinaryAnalysis<'_> {
    match run {
        Run::Finished(typed) => typed.into_inventory(),
        Run::ResourceLimit(limited) => limited.into_inventory(),
    }
}

fn stamps(graph: &loader::Graph, run: &TypedRun<'_>) -> Vec<String> {
    let headers = inventory_of(run).headers();
    let implementations = standard_implementations(graph)
        .into_iter()
        .map(|declaration| {
            let header = headers.get(&declaration.id);
            format!("{:?}", header.and_then(|header| header.route()))
        });
    let families = standard_families(graph).into_iter().map(|declaration| {
        let header = headers.get(&declaration.id);
        format!("{:?}", header.and_then(|header| header.output()))
    });
    implementations.chain(families).collect()
}

fn typed_at<'g>(
    graph: &'g loader::Graph,
    inventory: Option<OrdinaryAnalysis<'g>>,
    limits: AnalysisLimits,
) -> TypedRun<'g> {
    let inventory =
        inventory.unwrap_or_else(|| analyze_typed_inventory(graph, AnalysisLimits::default()));
    typed_over(inventory, limits)
}

fn written(graph: &loader::Graph, run: &TypedRun<'_>) -> usize {
    stamps(graph, run)
        .iter()
        .filter(|stamp| *stamp != "None")
        .count()
}

fn midway_caps(graph: &loader::Graph) -> Vec<AnalysisLimits> {
    let full = AnalysisLimits::default();
    let floor = analyze_typed_inventory(graph, full).statistics().work;
    let whole = typed_at(graph, None, full);
    let (total, complete) = (
        outcome(&whole, full).statistics.work,
        written(graph, &whole),
    );
    let at = |work| AnalysisLimits {
        max_work: work,
        ..full
    };
    let smallest = |reached: &dyn Fn(usize) -> bool| {
        let (mut low, mut high) = (floor, total);
        while low < high {
            let middle = low + (high - low) / 2;
            if reached(written(graph, &typed_at(graph, None, at(middle)))) {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
    };
    let first = smallest(&|count| count > 0);
    let last = smallest(&|count| count == complete);
    let mut caps = Vec::new();
    for work in [first, first + (last - first) / 2, last - 1] {
        let limited = typed_at(graph, None, at(work));
        let count = written(graph, &limited);
        if limited.as_limited().is_some() && 0 < count && count < complete {
            caps.push(at(work));
        }
    }
    caps
}

#[test]
fn an_inventory_reused_across_typed_runs_gives_the_routes_and_outcomes_of_a_fresh_one() {
    let name = "an_inventory_reused_across_typed_runs_gives_the_routes_and_outcomes_of_a_fresh_one";
    let Some(root) = probe_root() else {
        return installed_probe(module_path!(), name, "");
    };
    let full = AnalysisLimits::default();
    for source in [HELLO_WORLD, LIST_ONLY, LIST_AND_OUTPUT, OVERLAPPING_FIRST] {
        graphs(&root, source, |graph| {
            let fresh_full = typed_at(graph, None, full);
            assert!(fresh_full.as_finished().is_some());
            let full_stamps = stamps(graph, &fresh_full);
            let full_outcome = outcome(&fresh_full, full);
            let caps = midway_caps(graph);
            assert!(
                !caps.is_empty(),
                "no cap stops after some stamps and before the last"
            );
            for limits in caps {
                let fresh_midway = typed_at(graph, None, limits);
                let midway_outcome = outcome(&fresh_midway, limits);
                assert_eq!(midway_outcome.completion, None);
                assert_eq!(midway_outcome.ownership, None);
                let midway_stamps = stamps(graph, &fresh_midway);

                let first = typed_at(graph, None, limits);
                assert_eq!(outcome(&first, limits), midway_outcome);
                let second = typed_at(graph, Some(into_inventory(first)), full);
                let finished = second
                    .as_finished()
                    .unwrap_or_else(|| panic!("the reused inventory finishes at {limits:?}"));
                assert_eq!(
                    finished.completion(),
                    fresh_full.as_finished().unwrap().completion(),
                    "{limits:?}"
                );
                assert_eq!(
                    format!("{:?}", finished.receipt()),
                    format!("{:?}", fresh_full.as_finished().unwrap().receipt()),
                    "{limits:?}"
                );
                assert_eq!(stamps(graph, &second), full_stamps, "{limits:?}");
                assert_eq!(outcome(&second, full), full_outcome, "{limits:?}");

                let first = typed_at(graph, None, full);
                assert_eq!(outcome(&first, full), full_outcome);
                let second = typed_at(graph, Some(into_inventory(first)), limits);
                assert_eq!(outcome(&second, limits), midway_outcome, "{limits:?}");
                assert!(second.as_finished().is_none());
                assert_eq!(stamps(graph, &second), full_stamps, "{limits:?}");
                for (kept, own) in full_stamps.iter().zip(&midway_stamps) {
                    assert!(own == "None" || own == kept, "{own} {kept}");
                }
            }
        });
    }
}
