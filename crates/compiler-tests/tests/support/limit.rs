#![allow(dead_code)]

use compiler::analysis::conversions::{
    ConversionReport, ErrorAgreement, LimitedConversions, LimitedPair, PairBlocker, PairOutcome,
    PairReport,
};
use compiler::analysis::generics::{GenericReport, GoalState, LimitedGeneric, OutputAgreement};
use compiler::analysis::ordinary::{
    LimitedOrdinary, LimitedSelection, OrdinaryAnalysis, SelectionReport,
};
use compiler::analysis::ownership::{Completion, GraphCompletion, GraphReport, Report};
use compiler::analysis::typed::{
    LimitedTyped, TypedCompletion, TypedReceipt, TypedReport, analyze_typed,
};
use compiler::analysis::{AnalysisLimits, Run, Statistics};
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

#[track_caller]
pub(crate) fn assert_stats(
    measured: &impl Measured,
    pinned: Statistics,
    context: impl std::fmt::Display,
) {
    if reporting() {
        record(
            "stats",
            &context.to_string(),
            Some(triple(pinned)),
            measured.measured_triple(),
            &measured.measured_completion(),
        );
        return;
    }
    assert_eq!(measured.measured_triple(), triple(pinned), "{context}");
}

#[track_caller]
pub(crate) fn assert_triple(
    measured: &impl Measured,
    pinned: Triple,
    context: impl std::fmt::Display,
) {
    if reporting() {
        record(
            "triple",
            &context.to_string(),
            Some(pinned),
            measured.measured_triple(),
            &measured.measured_completion(),
        );
        return;
    }
    assert_eq!(measured.measured_triple(), pinned, "{context}");
}

#[track_caller]
pub(crate) fn measured<R: Measured>(
    kind: &str,
    context: &str,
    limits: AnalysisLimits,
    call: impl Fn(AnalysisLimits) -> R,
) -> R {
    if !reporting() {
        return call(limits);
    }
    let full = call(AnalysisLimits::default());
    let pinned = (limits.max_work, limits.max_entries, limits.max_depth);
    let pins = limits.max_work != AnalysisLimits::default().max_work;
    record(
        kind,
        context,
        pins.then_some(pinned),
        full.measured_triple(),
        &full.measured_completion(),
    );
    full
}

const UNNAMED: &str =
    "publishes something its accessor list does not name (publishes_nothing_at_limit)";

pub(crate) fn graph_limit_flaws(report: &GraphReport<'_>) -> Vec<&'static str> {
    let mut flaws = Vec::new();
    if report.completion() != GraphCompletion::ResourceLimit {
        flaws.push("completion is not ResourceLimit");
    }
    if !report.findings().is_empty() {
        flaws.push("publishes a finding");
    }
    if report
        .roots()
        .iter()
        .chain(report.active_disposers())
        .any(|root| root.mir().is_some() || root.ordinary_mir().is_some())
    {
        flaws.push("publishes MIR");
    }
    if flaws.is_empty() && !report.publishes_nothing_at_limit() {
        flaws.push(UNNAMED);
    }
    flaws
}

pub(crate) fn body_limit_flaws(report: &Report<'_>) -> Vec<&'static str> {
    let mut flaws = Vec::new();
    if report.completion() != Completion::ResourceLimit {
        flaws.push("completion is not ResourceLimit");
    }
    if !report.findings().is_empty() {
        flaws.push("publishes a finding");
    }
    if report.mir().is_some() {
        flaws.push("publishes MIR");
    }
    if flaws.is_empty() && !report.publishes_nothing_at_limit() {
        flaws.push(UNNAMED);
    }
    flaws
}

pub(crate) fn conversion_use_flaws(graph: &Graph, report: &GenericReport<'_>) -> Vec<&'static str> {
    let mut flaws = Vec::new();
    for module in graph.modules() {
        for node in 0..module.syntax.nodes.len() {
            if let Some(use_) = report.conversion_use(module, node).unwrap()
                && use_.premise.is_none()
            {
                if matches!(
                    use_.outcome,
                    Some(PairOutcome::NoMatch | PairOutcome::NumericGap | PairOutcome::Ambiguous)
                ) {
                    flaws.push("publishes a conversion use outcome that is a finding");
                }
                if matches!(use_.error_agreement, ErrorAgreement::Disagrees { .. }) {
                    flaws.push("publishes a conversion use error disagreement");
                }
                if use_.result_agreement == Some(false) || use_.descriptor_agreement == Some(false)
                {
                    flaws.push("publishes a conversion use agreement that is a mismatch");
                }
                if use_.blockers.contains(&PairBlocker::Registration) {
                    flaws.push("publishes a Registration blocker");
                }
                if let Some(goal) = &use_.goal {
                    let goal = report.goal(goal).unwrap();
                    if goal.state == GoalState::Disproved
                        || matches!(
                            goal.conversion_outcome,
                            Some(
                                PairOutcome::NoMatch
                                    | PairOutcome::NumericGap
                                    | PairOutcome::Ambiguous
                            )
                        )
                    {
                        flaws.push("publishes a conversion use goal verdict that is a finding");
                    }
                }
            }
            let disagrees = |agreement: &OutputAgreement<'_>| {
                matches!(agreement, OutputAgreement::Disagrees { .. })
            };
            if report
                .ordinary_call(module, node)
                .unwrap()
                .is_some_and(|call| disagrees(&call.output_agreement))
                || report
                    .ordinary_value(module, node)
                    .unwrap()
                    .is_some_and(|value| disagrees(&value.output_agreement))
            {
                flaws.push("publishes an output disagreement");
            }
        }
    }
    flaws.dedup();
    flaws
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
pub(crate) fn assert_typed_limits_below(graph: &Graph, full: &TypedReport<'_>) {
    let stats = full.statistics();
    let exact = AnalysisLimits {
        max_work: stats.work,
        max_entries: stats.entries,
        max_depth: stats.max_depth,
    };
    assert_eq!(
        analyze_typed(graph, exact)
            .expect_finished("the exact cap finishes")
            .statistics(),
        stats,
        "the exact cap replays the run"
    );
    let work = (0..64)
        .map(|step| stats.work * step / 64)
        .chain(stats.work.saturating_sub(64)..stats.work);
    for max_work in work {
        assert_typed_limit_uses(
            graph,
            &analyze_typed(graph, AnalysisLimits { max_work, ..exact }),
        );
    }
    assert_typed_limit_uses(
        graph,
        &analyze_typed(
            graph,
            AnalysisLimits {
                max_entries: exact.max_entries - 1,
                ..exact
            },
        ),
    );
    assert_typed_limit_uses(
        graph,
        &analyze_typed(
            graph,
            AnalysisLimits {
                max_depth: exact.max_depth - 1,
                ..exact
            },
        ),
    );
}

#[track_caller]
pub(crate) fn assert_typed_limit_uses(
    _graph: &Graph,
    run: &Run<TypedReport<'_>, LimitedTyped<'_>>,
) {
    assert_typed_limit(run);
}

#[track_caller]
pub(crate) fn assert_graph_limit(report: &GraphReport<'_>) {
    record(
        "graph-limit",
        "",
        None,
        triple(report.statistics()),
        "ResourceLimit",
    );
    let flaws = graph_limit_flaws(report);
    assert!(flaws.is_empty(), "{flaws:?} at {:?}", report.statistics());
}

#[track_caller]
pub(crate) fn assert_body_limit(report: &Report<'_>) {
    record(
        "body-limit",
        "",
        None,
        triple(report.statistics()),
        "ResourceLimit",
    );
    let flaws = body_limit_flaws(report);
    assert!(flaws.is_empty(), "{flaws:?} at {:?}", report.statistics());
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
pub(crate) fn assert_conversion_limit(
    _graph: &Graph,
    run: &Run<ConversionReport<'_, '_>, LimitedConversions>,
) {
    let Run::ResourceLimit(limited) = run else {
        panic!("the run did not stop at its limit: {run:?}");
    };
    record(
        "conversion-limit",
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
pub(crate) fn assert_selection_limit(run: &Run<SelectionReport<'_>, LimitedSelection<'_>>) {
    let Run::ResourceLimit(limited) = run else {
        panic!("the run did not stop at its limit: {run:?}");
    };
    record(
        "selection-limit",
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
