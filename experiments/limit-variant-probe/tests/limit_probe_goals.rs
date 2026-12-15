// throwaway probe (bead ci-gtx50): over a corpus of test sources, does any finished GenericReport keep a goal Unresolved(ResourceLimit)?
use compiler::analysis::AnalysisLimits;
use compiler::analysis::generics::{GoalBlocker, GoalState, analyze_generics};
use compiler::analysis::conversions::{RoleHypothesis, analyze_conversions};
use compiler::analysis::ordinary::analyze_ordinary;
use compiler::analysis::scalars::ScalarFailureKind;
use compiler::analysis::typed::{TypedCompletion, analyze_typed};
use compiler::loader::{Limits, Origin, Prelude, Request, Selector, load};
use std::collections::BTreeMap;
use std::fs;

#[test]
fn probe_goal_states_over_corpus() {
    let corpus = include_str!("limit_probe_corpus.txt");
    let root = std::env::temp_dir().join(format!("limit-probe-goals-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("app")).unwrap();
    fs::create_dir_all(root.join("std")).unwrap();
    fs::write(root.join("std/core.rill"), "export function copy<T>(value: &T): T; export function dispose<T>(value: T): void;").unwrap();
    fs::write(root.join("std/convert.rill"), "export function into<To, From>(value: From): To;").unwrap();
    fs::write(root.join("std/aliases.rill"), "export import convert::{into as from};").unwrap();
    let (mut loaded, mut skipped, mut with_goals) = (0, 0, 0);
    let mut states: BTreeMap<String, usize> = BTreeMap::new();
    let (mut finished_reports, mut hits) = (0, 0);
    let mut examples = Vec::new();
    for (n, source) in corpus.split("\n=====SPLIT=====\n").enumerate() {
        fs::write(root.join("app/main.rill"), source).unwrap();
        let request = Request {
            entry: root.join("app/main.rill"),
            standard_root: root.join("std"),
            prelude: Prelude {
                copy: Selector { module: "core.rill".into(), name: "copy".into() },
                dispose: Selector { module: "core.rill".into(), name: "dispose".into() },
            },
            target: "probe".into(),
            options: BTreeMap::new(),
            test_mode: false,
            limits: Limits::default(),
        };
        let Ok(graph) = load(request) else { skipped += 1; continue };
        loaded += 1;
        let limits = AnalysisLimits::default();
        let typed = analyze_typed(&graph, limits);
        let ord = analyze_ordinary(&graph, limits);
        let into = graph.bindings().iter().find(|b| b.public && b.module.origin == Origin::Standard && b.name == "into");
        let roles: Vec<_> = into.map(RoleHypothesis::Infallible).into_iter().collect();
        let mut reports = vec![("typed.bodies", typed.bodies().goals().len(), typed.completion() != TypedCompletion::ResourceLimit, typed.bodies().goals().iter().map(|g| g.state).collect::<Vec<_>>())];
        let g = analyze_generics(&ord, limits);
        reports.push(("analyze_generics", g.goals().len(), g.completion() != ScalarFailureKind::ResourceLimit, g.goals().iter().map(|g| g.state).collect()));
        if let Ok(c) = analyze_conversions(&ord, &roles, limits) {
            let b = c.bodies(limits);
            reports.push(("conversions.bodies", b.goals().len(), b.completion() != ScalarFailureKind::ResourceLimit, b.goals().iter().map(|g| g.state).collect()));
        }
        for (name, count, finished, s) in reports {
            if count > 0 { with_goals += 1; }
            for st in &s { *states.entry(format!("{} {st:?}", if finished { "finished" } else { "LIMITED " })).or_default() += 1; }
            if finished {
                finished_reports += 1;
                if s.iter().any(|st| *st == GoalState::Unresolved(GoalBlocker::ResourceLimit)) {
                    hits += 1;
                    if examples.len() < 5 { examples.push(format!("corpus #{n} {name}: {}", source.chars().take(200).collect::<String>())); }
                }
            }
        }
    }
    println!("PROBE goals corpus: {loaded} sources loaded, {skipped} skipped (do not load against the stub std); {with_goals} reports with >=1 goal; {finished_reports} finished reports");
    println!("   goal states over all reports: {states:#?}");
    println!("   FINISHED reports with a goal Unresolved(ResourceLimit): {hits} {examples:?}");
    let _ = fs::remove_dir_all(&root);
}
