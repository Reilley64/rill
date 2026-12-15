// throwaway probe (bead ci-gtx50): finished GraphReport / installed TypedReport holding a ResourceLimit part?
use compiler::analysis::AnalysisLimits;
use compiler::analysis::generics::{BodyCompletion, GoalBlocker, GoalState};
use compiler::analysis::ordinary::Completion as OC;
use compiler::analysis::ownership::{Completion, GraphCompletion, RootReport, analyze_ownership, lower_body, lower_root};
use compiler::analysis::scalars::{BodyOwner, ScalarFailureKind};
use compiler::analysis::typed::{TypedCompletion, TypedReport, analyze_typed};
use compiler::loader::{self, DeclarationKind, Graph};
use std::collections::BTreeMap;
use std::io::Write;
macro_rules! out {
    ($($t:tt)*) => {{
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(std::env::var("PROBE_OUT").unwrap()).unwrap();
        writeln!(f, $($t)*).unwrap();
    }};
}

fn roots<'a, 'g>(r: &'a compiler::analysis::ownership::GraphReport<'g>) -> impl Iterator<Item = (&'static str, usize, &'a RootReport<'g>)> {
    r.roots().iter().enumerate().map(|(i, x)| ("root", i, x)).chain(r.active_disposers().iter().enumerate().map(|(i, x)| ("disposer", i, x)))
}

fn typed_parts(graph: &Graph, t: &TypedReport<'_>) -> Vec<String> {
    let mut parts = Vec::new();
    if t.completion() == TypedCompletion::ResourceLimit { parts.push("completion".into()); }
    if t.inventory().completion() == OC::ResourceLimit { parts.push("inventory.completion".into()); }
    let r = t.bodies();
    if r.completion() == ScalarFailureKind::ResourceLimit { parts.push("bodies.completion".into()); }
    let unresolved = r.goals().iter().filter(|g| g.state == GoalState::Unresolved(GoalBlocker::ResourceLimit)).count();
    if unresolved > 0 { parts.push(format!("{unresolved} goal(s) Unresolved(ResourceLimit) of {}", r.goals().len())); }
    for module in graph.modules() {
        let mut owners = vec![BodyOwner::Startup];
        owners.extend(module.declarations.iter().filter(|d| matches!(d.id.kind, DeclarationKind::Function | DeclarationKind::Implementation | DeclarationKind::Expectation)).map(|d| BodyOwner::Declaration(&d.id)));
        for owner in owners {
            if let Ok(s) = r.body_status(module, owner) && s.completion == BodyCompletion::ResourceLimit {
                parts.push(format!("body_status ResourceLimit in {}", module.key.path));
            }
        }
    }
    parts
}

fn sample(max: usize, n: usize, dense: usize) -> Vec<usize> {
    let mut v: Vec<usize> = (0..=max).step_by((max / n).max(1)).collect();
    v.extend(max.saturating_sub(dense)..=max + 1);
    v.sort();
    v.dedup();
    v
}

fn run(name: &str, source: &str, modules: &[(&str, &str)]) {
    let test = format!("limit_probe_graph::{}", if name == "s1" { "s1" } else { "s2" });
    crate::installed(&test, |request| {
        std::fs::write(&request.entry, format!("{}\n{source}", crate::IMPORTS)).unwrap();
        for (file, source) in modules {
            std::fs::write(request.entry.with_file_name(file), source).unwrap();
        }
        for test_mode in [false, true] {
            let request = loader::InstalledRequest { test_mode, ..request.clone() };
            let graph = loader::load_installed(request).unwrap();
            let limits = AnalysisLimits::default();
            let typed = analyze_typed(&graph, limits);
            let t0 = std::time::Instant::now();
            let receipt = typed.receipt().expect("typed receipt");
            let exact = analyze_ownership(&receipt, limits);
            let stats = exact.statistics();
            out!("PROBE graph source={name} test_mode={test_mode}: typed {:?} {:?}; graph {:?} work/entries/depth {}/{}/{}; roots={} disposers={}; one run {:?}",
                typed.completion(), typed.statistics(), exact.completion(), stats.work, stats.entries, stats.max_depth, exact.roots().len(), exact.active_disposers().len(), t0.elapsed());
            let mut by_completion: BTreeMap<String, usize> = BTreeMap::new();
            for (_, _, r) in roots(&exact) { *by_completion.entry(format!("{:?}", r.completion())).or_default() += 1; }
            out!("   exact roots by completion: {by_completion:?}; inventory_complete={}", exact.inventory_complete());
            let exact_view: Vec<_> = roots(&exact).map(|(_, _, r)| (r.completion(), r.ordinary_completion(), r.mir().is_some(), r.blocked_at().map(|s| s.span.start()))).collect();
            let exact_findings = exact.findings().len();
            let exact_cap = AnalysisLimits { max_work: stats.work, max_entries: stats.entries, max_depth: stats.max_depth };
            let mut caps: Vec<(String, AnalysisLimits)> = sample(stats.work, stats.work, 300).into_iter().map(|w| (format!("work={w}"), AnalysisLimits { max_work: w, ..exact_cap })).collect();
            caps.extend(sample(stats.entries, stats.entries, 100).into_iter().map(|e| (format!("entries={e}"), AnalysisLimits { max_entries: e, ..exact_cap })));
            caps.extend((0..=stats.max_depth + 1).map(|d| (format!("depth={d}"), AnalysisLimits { max_depth: d, ..exact_cap })));
            let (mut limited, mut finished, mut bad_part, mut differs, mut limited_wrongly_complete) = (0, 0, 0, 0, 0);
            let mut examples = Vec::new();
            for (at, cap) in &caps {
                let r = analyze_ownership(&receipt, *cap);
                if r.completion() == GraphCompletion::ResourceLimit {
                    limited += 1;
                    continue;
                }
                finished += 1;
                let rl: Vec<_> = roots(&r).filter(|(_, _, x)| x.completion() == Completion::ResourceLimit || x.ordinary_completion() == Completion::ResourceLimit).map(|(k, i, _)| format!("{k}#{i}")).collect();
                if !rl.is_empty() { bad_part += 1; if examples.len() < 3 { examples.push(format!("{at}: {rl:?}")); } }
                let view: Vec<_> = roots(&r).map(|(_, _, x)| (x.completion(), x.ordinary_completion(), x.mir().is_some(), x.blocked_at().map(|s| s.span.start()))).collect();
                if view != exact_view || r.findings().len() != exact_findings || r.completion() != exact.completion() {
                    differs += 1;
                    if examples.len() < 6 { examples.push(format!("{at}: DIFFERS from exact report")); }
                }
                let _ = &mut limited_wrongly_complete;
            }
            out!("   graph sweep: {} caps; limited={limited} finished={finished}; finished-with-RL-root={bad_part}; finished-but-differs-from-exact={differs}; {examples:?}", caps.len());

            // installed typed sweep (finished typed report: any limited part?)
            let tstats = typed.statistics();
            let tmax = AnalysisLimits { max_work: tstats.work, max_entries: tstats.entries, max_depth: tstats.max_depth };
            let mut tcaps: Vec<(String, AnalysisLimits)> = sample(tstats.work, 2500, 300).into_iter().map(|w| (format!("work={w}"), AnalysisLimits { max_work: w, ..tmax })).collect();
            tcaps.extend(sample(tstats.entries, 500, 100).into_iter().map(|e| (format!("entries={e}"), AnalysisLimits { max_entries: e, ..tmax })));
            tcaps.extend((0..=tstats.max_depth + 1).map(|d| (format!("depth={d}"), AnalysisLimits { max_depth: d, ..tmax })));
            let (mut tl, mut tf, mut tbad) = (0, 0, 0);
            let mut ex = Vec::new();
            for (at, cap) in &tcaps {
                let t = analyze_typed(&graph, *cap);
                if t.completion() == TypedCompletion::ResourceLimit { tl += 1; continue; }
                tf += 1;
                let parts = typed_parts(&graph, &t);
                if !parts.is_empty() { tbad += 1; if ex.len() < 3 { ex.push(format!("{at}: {parts:?}")); } }
            }
            out!("   typed sweep: typed work/entries/depth {}/{}/{}; {} caps; limited={tl} finished={tf}; finished-with-RL-part={tbad}; {ex:?}", tstats.work, tstats.entries, tstats.max_depth, tcaps.len());

            // lower_root / lower_body at sampled caps
            let module = graph.modules().iter().find(|m| m.key.origin == loader::Origin::Application && m.key.path == "main.rill").unwrap();
            let (mut ll, mut lf) = (0, 0);
            for d in module.declarations.iter().filter(|d| d.id.kind == DeclarationKind::Function) {
                let full = lower_body(&receipt, module, &d.id, limits).unwrap();
                let s = full.statistics();
                for w in sample(s.work, 60, 40) {
                    let r = lower_body(&receipt, module, &d.id, AnalysisLimits { max_work: w, ..limits }).unwrap();
                    if r.completion() == Completion::ResourceLimit { ll += 1; } else { lf += 1; }
                    let _ = lower_root(&receipt, module, BodyOwner::Declaration(&d.id), AnalysisLimits { max_work: w, ..limits });
                }
            }
            out!("   lower_body sweep: limited={ll} finished={lf} (a body Report holds only completion/findings/mir/blocked_at/statistics: no separate part)");
        }
    });
}

#[test]
fn s1() {
    run("s1", include_str!("limit_probe_s1.txt"), &[]);
}
#[test]
fn s2() {
    run("s2", include_str!("limit_probe_s2.txt"), &[("borrow_api.rill", "export function relay(value: &string): &string { return value; }")]);
}
