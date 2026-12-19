#![allow(dead_code)]

use compiler::analysis::typed::analyze_typed;
use compiler::analysis::{AnalysisLimits, Statistics};
use compiler::loader::Graph;
use std::{fs, path::Path};

const SHORT: &str = "p";
const LONG: &str = "a_module_whose_path_is_much_longer_than_the_short_one";

pub(crate) struct Route<'a> {
    pub header: &'a str,
    pub source: &'a str,
    pub control: &'a str,
    pub export: &'a str,
}

pub(crate) fn typed_work(graph: &Graph) -> Statistics {
    analyze_typed(graph, AnalysisLimits::default())
        .expect_finished("the typed run finishes")
        .statistics()
}

pub(crate) fn typed_limit(graph: &Graph, limits: AnalysisLimits) {
    crate::limit::assert_typed_limit(&analyze_typed(graph, limits));
}

pub(crate) struct Growth {
    pub route: usize,
    pub control: usize,
}

pub(crate) fn work_over_a_longer_module_path(
    entry: &Path,
    load: impl Fn(bool) -> Graph,
    route: &Route,
    work: impl Fn(&Graph) -> Statistics,
    limit: impl Fn(&Graph, AnalysisLimits),
) -> [Growth; 2] {
    let measure = |source: &str, stem: &str, test_mode: bool| {
        fs::write(
            entry.with_file_name(format!("{stem}.rill")),
            format!("{}{source}", route.header),
        )
        .unwrap();
        fs::write(
            entry,
            format!("{}import {stem}::{};\n", route.header, route.export),
        )
        .unwrap();
        let graph = load(test_mode);
        let statistics = work(&graph);
        (graph, statistics)
    };
    [false, true].map(|test_mode| {
        let (_, short) = measure(route.source, SHORT, test_mode);
        let (long_graph, long) = measure(route.source, LONG, test_mode);
        let (_, control_short) = measure(route.control, SHORT, test_mode);
        let (_, control_long) = measure(route.control, LONG, test_mode);
        assert_eq!(long.entries, short.entries);
        assert_eq!(long.max_depth, short.max_depth);
        limit(
            &long_graph,
            AnalysisLimits {
                max_work: short.work,
                max_entries: short.entries,
                max_depth: short.max_depth,
            },
        );
        Growth {
            route: long.work - short.work,
            control: control_long.work - control_short.work,
        }
    })
}
