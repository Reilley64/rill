#![allow(dead_code)]

use compiler::analysis::conversions::{
    ConversionReport, LimitedConversions, LimitedPair, PairReport,
};
use compiler::analysis::generics::{GenericReport, LimitedGeneric};
use compiler::analysis::ordinary::{LimitedOrdinary, OrdinaryAnalysis};
use compiler::analysis::ownership::{GraphReport, LimitedBody, LimitedGraph, Report};
use compiler::analysis::typed::{LimitedTyped, TypedCompletion, TypedReceipt, TypedReport};
use compiler::analysis::{Run, Statistics};
use compiler::loader::Graph;
use std::cell::Cell;
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::panic::Location;
use std::sync::{Mutex, OnceLock};

pub(crate) type Triple = (usize, usize, usize);

pub(crate) fn report_path(repin: Option<OsString>, ci: Option<OsString>) -> Option<OsString> {
    assert!(
        repin.is_none() || ci.is_none(),
        "RILL_REPIN_REPORT is set while CI is set: report mode records pins instead of asserting them, so a CI run must not use it"
    );
    repin
}

fn report_file() -> Option<&'static Mutex<File>> {
    static FILE: OnceLock<Option<Mutex<File>>> = OnceLock::new();
    FILE.get_or_init(|| {
        let path = report_path(
            std::env::var_os("RILL_REPIN_REPORT"),
            std::env::var_os("CI"),
        )?;
        let file = OpenOptions::new().create(true).append(true).open(path);
        Some(Mutex::new(file.expect("RILL_REPIN_REPORT is not writable")))
    })
    .as_ref()
}

pub(crate) fn reporting() -> bool {
    report_file().is_some()
}

#[track_caller]
pub(crate) fn record(
    kind: &str,
    context: &str,
    pinned: Option<Triple>,
    measured: Triple,
    outcome: &str,
) {
    thread_local! {
        static ORDINAL: Cell<usize> = const { Cell::new(0) };
    }
    let Some(file) = report_file() else {
        return;
    };
    let ordinal = ORDINAL.with(|cell| cell.replace(cell.get() + 1));
    let at = Location::caller();
    let pinned = pinned.map_or_else(|| "-".to_owned(), |(w, e, d)| format!("{w},{e},{d}"));
    let line = format!(
        "{}\t{ordinal}\t{}:{}\t{kind}\t{}\t{pinned}\t{},{},{}\t{outcome}\n",
        std::thread::current().name().unwrap_or("?"),
        at.file(),
        at.line(),
        context.replace(['\t', '\n'], " "),
        measured.0,
        measured.1,
        measured.2,
    );
    file.lock()
        .unwrap()
        .write_all(line.as_bytes())
        .expect("RILL_REPIN_REPORT is not writable");
}

fn triple(statistics: Statistics) -> Triple {
    (statistics.work, statistics.entries, statistics.max_depth)
}

pub(crate) trait Measured {
    fn measured_triple(&self) -> Triple;
    fn measured_completion(&self) -> String;
}

macro_rules! measured_report {
    ($($report:ty),* $(,)?) => {
        $(impl Measured for $report {
            fn measured_triple(&self) -> Triple {
                triple(self.statistics())
            }

            fn measured_completion(&self) -> String {
                format!("{:?}", self.completion())
            }
        })*
    };
}

impl Measured for TypedReceipt<'_, '_> {
    fn measured_triple(&self) -> Triple {
        triple(self.statistics())
    }

    fn measured_completion(&self) -> String {
        format!("{:?}", TypedCompletion::Checked)
    }
}

measured_report!(
    GraphReport<'_>,
    Report<'_>,
    TypedReport<'_>,
    OrdinaryAnalysis<'_>,
    GenericReport<'_>,
    ConversionReport<'_, '_>,
);

macro_rules! measured_limit {
    ($($limited:ty),* $(,)?) => {
        $(impl Measured for $limited {
            fn measured_triple(&self) -> Triple {
                triple(self.statistics())
            }

            fn measured_completion(&self) -> String {
                "ResourceLimit".to_owned()
            }
        })*
    };
}

measured_limit!(
    LimitedTyped<'_>,
    LimitedOrdinary<'_>,
    LimitedGeneric,
    LimitedConversions,
    LimitedGraph<'_>,
    LimitedBody,
);

impl<R: Measured, L: Measured> Measured for Run<R, L> {
    fn measured_triple(&self) -> Triple {
        match self {
            Run::Finished(report) => report.measured_triple(),
            Run::ResourceLimit(limited) => limited.measured_triple(),
        }
    }

    fn measured_completion(&self) -> String {
        match self {
            Run::Finished(report) => report.measured_completion(),
            Run::ResourceLimit(limited) => limited.measured_completion(),
        }
    }
}

pub(crate) fn header_finding(graph: &Graph, report: &OrdinaryAnalysis<'_>) -> bool {
    graph
        .modules()
        .iter()
        .flat_map(|module| &module.declarations)
        .any(|declaration| {
            report
                .header_metadata(&declaration.id)
                .unwrap()
                .is_some_and(|header| header.type_metadata().findings().next().is_some())
        })
}

pub(crate) fn conversion_headers(graph: &Graph, report: &ConversionReport<'_, '_>) -> usize {
    graph
        .modules()
        .iter()
        .flat_map(|module| &module.declarations)
        .filter(|declaration| report.header_metadata(&declaration.id).unwrap().is_some())
        .count()
}

pub(crate) fn conversion_header_finding(graph: &Graph, report: &ConversionReport<'_, '_>) -> bool {
    graph
        .modules()
        .iter()
        .flat_map(|module| &module.declarations)
        .any(|declaration| {
            report
                .header_metadata(&declaration.id)
                .unwrap()
                .is_some_and(|header| header.type_metadata().findings().next().is_some())
        })
}

#[track_caller]
fn assert_stopped_at_limit<'a, T, F: std::fmt::Debug, L>(
    result: &'a Result<T, Run<F, L>>,
    what: &str,
) -> &'a L {
    match result {
        Err(Run::ResourceLimit(limited)) => limited,
        Err(Run::Finished(failure)) => {
            panic!("{what} finished instead of stopping at its limit: {failure:?}")
        }
        Ok(_) => panic!("{what} succeeded instead of stopping at its limit"),
    }
}

#[track_caller]
pub(crate) fn assert_load_limit<T, F: std::fmt::Debug, L>(result: &Result<T, Run<F, L>>) -> &L {
    assert_stopped_at_limit(result, "the load")
}

#[track_caller]
pub(crate) fn assert_failure_limit<T, F: std::fmt::Debug, L>(result: &Result<T, Run<F, L>>) -> &L {
    assert_stopped_at_limit(result, "the run")
}

#[track_caller]
pub(crate) fn assert_graph_limit(run: &Run<GraphReport<'_>, LimitedGraph<'_>>) {
    let Run::ResourceLimit(limited) = run else {
        panic!("the run did not stop at its limit: {run:?}");
    };
    record(
        "graph-limit",
        "",
        None,
        triple(limited.statistics()),
        "ResourceLimit",
    );
}

#[track_caller]
pub(crate) fn assert_body_limit(run: &Run<Report<'_>, LimitedBody>) {
    let Run::ResourceLimit(limited) = run else {
        panic!("the run did not stop at its limit: {run:?}");
    };
    record(
        "body-limit",
        "",
        None,
        triple(limited.statistics()),
        "ResourceLimit",
    );
}

#[track_caller]
pub(crate) fn assert_typed_limit(run: &Run<TypedReport<'_>, LimitedTyped<'_>>) {
    let Run::ResourceLimit(limited) = run else {
        panic!("the run did not stop at its limit: {run:?}");
    };
    record(
        "typed-limit",
        "",
        None,
        triple(limited.statistics()),
        "ResourceLimit",
    );
}

#[track_caller]
pub(crate) fn assert_ordinary_limit(
    _graph: &Graph,
    run: &Run<OrdinaryAnalysis<'_>, LimitedOrdinary<'_>>,
) {
    let Run::ResourceLimit(limited) = run else {
        panic!("the run did not stop at its limit: {run:?}");
    };
    record(
        "ordinary-limit",
        "",
        None,
        triple(limited.statistics()),
        "ResourceLimit",
    );
}

#[track_caller]
pub(crate) fn assert_pair_limit(run: &Run<PairReport<'_>, LimitedPair<'_>>) {
    let Run::ResourceLimit(limited) = run else {
        panic!("the run did not stop at its limit: {run:?}");
    };
    record(
        "pair-limit",
        "",
        None,
        triple(limited.statistics()),
        "ResourceLimit",
    );
}

#[track_caller]
pub(crate) fn assert_generics_limit(run: &Run<GenericReport<'_>, LimitedGeneric>) {
    let Run::ResourceLimit(limited) = run else {
        panic!("the run did not stop at its limit: {run:?}");
    };
    record(
        "generics-limit",
        "",
        None,
        triple(limited.statistics()),
        "ResourceLimit",
    );
}
