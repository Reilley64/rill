//! Spike for prototype/pin-design (bead ci-8u47e). Not part of the rig: `run.sh` copies this file and its pins next to
//! m5.rs, adds one `mod` line, runs the targeted tests, and restores the tree.
//!
//! The pins of three real tests, rewritten as delta pins:
//!   * load_on_use::an_empty_program_loads_core_rill_alone_and_pins_its_statistics (the empty-program pin) -> `baseline_rows_are_exact`
//!   * o15_arithmetic::rfc_counter_caps_include_the_charged_local_reads (graph pin and two parent caps)  -> `o15_counter_*`
//!   * captures::declared_shared::declared_shared_formal_reads_the_lent_actual_in_one_call_frame (typed pin) -> `declared_shared_*`
//! A fixture's pin is its measured cost minus the measured cost of the empty program with the same imports (the baseline),
//! so a standard-library change moves the baseline rows and no fixture row. Everything else in those tests is untouched.
use super::*;
use compiler::analysis::ownership::{GraphCompletion, analyze_ownership};
use compiler::analysis::typed::TypedReport;

const PINS: &str = include_str!("delta-spike-pins.tsv");
type Triple = (usize, usize, usize);

fn row(key: &str, family: &str) -> (bool, i64, i64, usize) {
    for line in PINS.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<_> = line.split('\t').collect();
        if f[0] == key && f[1] == family {
            return (f[2] == "abs", f[3].parse().unwrap(), f[4].parse().unwrap(), f[5].parse().unwrap());
        }
    }
    panic!("no pin row {key} {family}")
}

/// The pinned cap of `key`: the measured baseline plus the pinned delta (depth absolute).
fn cap(baseline: Triple, key: &str, family: &str) -> Triple {
    let (abs, w, e, d) = row(key, family);
    assert!(!abs, "{key} is a baseline row");
    ((baseline.0 as i64 + w) as usize, (baseline.1 as i64 + e) as usize, d)
}

fn limits((max_work, max_entries, max_depth): Triple) -> AnalysisLimits {
    AnalysisLimits { max_work, max_entries, max_depth }
}

fn shorts((w, e, d): Triple) -> [Triple; 3] {
    [(w - 1, e, d), (w, e - 1, d), (w, e, d - 1)]
}

/// Typed and graph statistics of the empty program with the harness imports, in the mode of `request`.
fn baseline(request: &InstalledRequest) -> (Triple, Triple) {
    // Same file name as the fixture's entry: module paths are charged by length, so `baseline.rill` costs 28 work more than `main.rill`.
    let dir = request.entry.with_file_name("baseline-app");
    fs::create_dir_all(&dir).unwrap();
    let entry = dir.join(request.entry.file_name().unwrap());
    fs::write(&entry, IMPORTS).unwrap();
    let graph = loader::load_installed(InstalledRequest { entry, ..request.clone() }).unwrap();
    let typed = analyze_typed(&graph, AnalysisLimits::default());
    let s = typed.statistics();
    let g = analyze_ownership(&typed.receipt().unwrap(), AnalysisLimits::default()).statistics();
    ((s.work, s.entries, s.max_depth), (g.work, g.entries, g.max_depth))
}

fn abs(key: &str, family: &str) -> Triple {
    let (_, w, e, d) = row(key, family);
    (w as usize, e as usize, d)
}

/// The fixture's measured cost, minus the baseline, must equal its pinned delta; depth must equal its pinned depth.
#[track_caller]
fn assert_delta(measured: Triple, baseline: Triple, key: &str, family: &str) {
    let (_, w, e, d) = row(key, family);
    let got = (measured.0 as i64 - baseline.0 as i64, measured.1 as i64 - baseline.1 as i64, measured.2);
    assert_eq!(got, (w, e, d), "{key} {family}: measured minus baseline {baseline:?} (work, entries, depth)");
}

fn triple(s: compiler::analysis::Statistics) -> Triple {
    (s.work, s.entries, s.max_depth)
}

#[test]
fn baseline_rows_are_exact() {
    installed("delta_spike::baseline_rows_are_exact", |request| {
        for test_mode in [false, true] {
            let (typed, graph) = baseline(&InstalledRequest { test_mode, ..request.clone() });
            assert_eq!(typed, abs("baseline:imports", "typed"), "typed baseline, test_mode {test_mode}");
            assert_eq!(graph, abs("baseline:imports", "graph"), "graph baseline, test_mode {test_mode}");
        }
    });
}

fn check_typed(typed: &TypedReport<'_>, base: Triple, key: &str) {
    assert_delta(triple(typed.statistics()), base, key, "typed");
}

#[test]
fn o15_counter_graph_delta() {
    probe_with_typed("delta_spike::o15_counter_graph_delta", &o15_source(), |request, _, receipt, typed| {
        let (tb, gb) = baseline(request);
        check_typed(typed, tb, "o15-counter");
        let exact = cap(gb, "o15-counter", "graph");
        let graph = analyze_ownership(receipt, limits(exact));
        assert_eq!(graph.completion(), GraphCompletion::Incomplete);
        assert_delta(triple(graph.statistics()), gb, "o15-counter", "graph");
        for short in shorts(exact) {
            crate::limit::assert_graph_limit(&analyze_ownership(receipt, limits(short)));
        }
        for parent in ["o15-counter:parent-1", "o15-counter:parent-2"] {
            crate::limit::assert_graph_limit(&analyze_ownership(receipt, limits(cap(gb, parent, "graph"))));
        }
    });
}

#[test]
fn declared_shared_typed_and_graph_delta() {
    probe_with_typed(
        "delta_spike::declared_shared_typed_and_graph_delta",
        &format!("{SHARED}{CALLER}"),
        |request, _, receipt, typed| {
            let (tb, gb) = baseline(request);
            check_typed(typed, tb, "declared-shared");
            let exact = cap(gb, "declared-shared", "graph");
            assert_delta(triple(analyze_ownership(receipt, limits(exact)).statistics()), gb, "declared-shared", "graph");
            for short in shorts(exact) {
                crate::limit::assert_graph_limit(&analyze_ownership(receipt, limits(short)));
            }
        },
    );
}

/// SPIKE_O15_EDIT=<from>=<to> edits the fixture's own source (run 2: `10i32=100i32` is +1 typed work and +1 typed entry).
fn o15_source() -> String {
    match std::env::var("SPIKE_O15_EDIT") {
        Ok(edit) => {
            let (from, to) = edit.split_once('=').unwrap();
            assert!(O15.contains(from));
            O15.replace(from, to)
        }
        Err(_) => O15.to_string(),
    }
}

const SHARED: &str = "function run<F>(job: &F): bool where callable(F, [], bool) { return job(); }\n";
const CALLER: &str = "function caller(flag: bool): bool { let f: () => bool = () => flag; return run(&f); }\n";
const O15: &str = r#"
function counter(): i32 {
  let mut initial = 0i32;
  let mut next: mut () => i32 = () => {
    initial += 1i32;
    return initial;
  };
  let first = next();
  let second = next();
  return first * 10i32 + second;
}
expect counter() == 12i32;
"#;

/// Design (d) check: is the whole-graph delta the sum of the per-root targeted costs? Prints, asserts nothing.
#[test]
fn per_root_sum_vs_graph_delta() {
    use compiler::analysis::ownership::{lower_body, lower_root};
    use compiler::analysis::scalars::BodyOwner;
    use compiler::loader::DeclarationKind;
    probe_with_typed("delta_spike::per_root_sum_vs_graph_delta", &o15_source(), |request, module, receipt, _| {
        let (_, gb) = baseline(request);
        let g = triple(analyze_ownership(receipt, AnalysisLimits::default()).statistics());
        let counter = module.declarations.iter().find(|d| d.id.kind != DeclarationKind::Expectation && d.span.bytes().starts_with(b"function counter")).unwrap();
        let expect = module.declarations.iter().find(|d| d.id.kind == DeclarationKind::Expectation).unwrap();
        let body = triple(lower_body(receipt, module, &counter.id, AnalysisLimits::default()).unwrap().statistics());
        let root = triple(lower_root(receipt, module, BodyOwner::Declaration(&expect.id), AnalysisLimits::default()).unwrap().statistics());
        eprintln!(
            "SPIKE per-root: graph - baseline = ({}, {}); lower_body(counter) + lower_root(expect) = ({}, {}); body {body:?} root {root:?}",
            g.0 - gb.0, g.1 - gb.1, body.0 + root.0, body.1 + root.1
        );
    });
}
