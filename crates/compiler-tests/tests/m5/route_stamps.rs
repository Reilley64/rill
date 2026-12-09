use super::*;
use compiler::analysis::typed::{
    CollectionOperation, ImplementationRoute, OwnershipCoverage, Primitive, PrimitiveRole,
};
use compiler::loader::{Declaration, DeclarationKind};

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

fn standard_paths(graph: &loader::Graph) -> Vec<&str> {
    let mut paths: Vec<_> = graph
        .modules()
        .iter()
        .filter(|m| m.key.origin == Origin::Standard)
        .map(|m| m.key.path.as_str())
        .collect();
    paths.sort_unstable();
    paths
}

fn scanned_route(
    typed: &TypedReport<'_>,
    graph: &loader::Graph,
    declaration: &Declaration,
) -> Option<ImplementationRoute> {
    let family = &graph.implementation(&declaration.id)?.family;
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

fn routes(
    graph: &loader::Graph,
    typed: &TypedReport<'_>,
) -> Vec<(String, Option<ImplementationRoute>)> {
    let mut found = Vec::new();
    for module in graph
        .modules()
        .iter()
        .filter(|m| m.key.origin == Origin::Standard)
    {
        for declaration in &module.declarations {
            if declaration.id.kind != DeclarationKind::Implementation {
                continue;
            }
            let stamped = typed.implementation_route(&declaration.id);
            assert_eq!(
                stamped,
                scanned_route(typed, graph, declaration),
                "{} in {}",
                String::from_utf8_lossy(declaration.span.bytes()),
                module.key.path
            );
            found.push((module.key.path.clone(), stamped));
        }
    }
    found
}

fn count(
    found: &[(String, Option<ImplementationRoute>)],
    route: Option<ImplementationRoute>,
) -> usize {
    found
        .iter()
        .filter(|(_, stamped)| *stamped == route)
        .count()
}

fn check(test: &str, source: &'static str, verify: impl Fn(&loader::Graph, &TypedReport<'_>)) {
    installed(test, |request| {
        fs::write(&request.entry, source).unwrap();
        for test_mode in [false, true] {
            let graph = loader::load_installed(InstalledRequest {
                test_mode,
                ..request.clone()
            })
            .unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default());
            verify(&graph, &typed);
        }
    });
}

#[test]
fn a_graph_of_core_alone_stamps_only_the_provider_routes() {
    check(
        "route_stamps::a_graph_of_core_alone_stamps_only_the_provider_routes",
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
        "route_stamps::a_graph_without_collection_stamps_the_output_family_and_no_collection_route",
        HELLO_WORLD,
        |graph, typed| {
            let paths = standard_paths(graph);
            assert!(paths.contains(&"output.rill"), "{paths:?}");
            assert!(!paths.contains(&"collection.rill"), "{paths:?}");
            let found = routes(graph, typed);
            assert_eq!(count(&found, Some(ImplementationRoute::Collection)), 0);
            assert!(count(&found, Some(ImplementationRoute::Output)) > 0);
            for family in graph
                .modules()
                .iter()
                .flat_map(|m| &m.declarations)
                .filter(|d| d.id.kind == DeclarationKind::Family)
            {
                assert_eq!(
                    typed.output_family_fact(&family.id),
                    typed.output_family(&family.id),
                    "{}",
                    String::from_utf8_lossy(family.span.bytes())
                );
            }
        },
    );
}

#[test]
fn a_graph_without_output_stamps_the_collection_winners_and_no_output_route() {
    check(
        "route_stamps::a_graph_without_output_stamps_the_collection_winners_and_no_output_route",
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
        "route_stamps::a_graph_with_collection_and_output_stamps_every_route_the_scan_finds",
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
        "route_stamps::an_overlapping_collection_scope_stamps_no_route_where_the_scan_finds_none",
        OVERLAPPING_FIRST,
        |graph, typed| {
            assert!(typed.collection_protection().any(|scope| {
                scope.operation == CollectionOperation::First
                    && scope.provider.is_some()
                    && scope.coverage == OwnershipCoverage::Overlap
            }));
            let first = typed
                .collection_protection()
                .find(|scope| scope.operation == CollectionOperation::First)
                .and_then(|scope| scope.provider)
                .unwrap();
            assert_eq!(typed.implementation_route(&first.implementation.id), None);
            let found = routes(graph, typed);
            assert!(count(&found, Some(ImplementationRoute::Collection)) > 0);
        },
    );
}
