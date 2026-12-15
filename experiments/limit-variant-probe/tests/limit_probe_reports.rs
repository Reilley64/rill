// throwaway probe (bead ci-gtx50): can a FINISHED report hold a part that reads ResourceLimit?
use compiler::analysis::conversions::{PairRequest, RoleHypothesis, analyze_conversions};
use compiler::analysis::generics::{BodyCompletion, GenericReport, GoalBlocker, GoalState, analyze_generics};
use compiler::analysis::ordinary::{
    Completion as OC, InputContract::Established, OrdinaryAnalysis, analyze_ordinary, select_inputs,
};
use compiler::analysis::scalars::{BodyOwner, ScalarFailureKind};
use compiler::analysis::typed::{TypedCompletion, TypedReport, analyze_typed};
use compiler::analysis::{AnalysisLimits, DeclarationShape, Type, TypeTerm};
use compiler::loader::{DeclarationKind, Graph, Limits, Origin, Prelude, Request, Selector, Target, load};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

struct Fixture(PathBuf);
impl Fixture {
    fn new(tag: usize, source: &str) -> Self {
        let f = Self(std::env::temp_dir().join(format!("limit-probe-reports-{tag}-{}", std::process::id())));
        let _ = fs::remove_dir_all(&f.0);
        fs::create_dir_all(f.0.join("app")).unwrap();
        fs::create_dir_all(f.0.join("std")).unwrap();
        fs::write(f.0.join("app/main.rill"), source).unwrap();
        fs::write(f.0.join("std/core.rill"), "export function copy<T>(value: &T): T; export function dispose<T>(value: T): void;").unwrap();
        fs::write(f.0.join("std/convert.rill"), "export function into<To, From>(value: From): To;").unwrap();
        f
    }
    fn load(&self) -> Graph {
        load(Request {
            entry: self.0.join("app/main.rill"),
            standard_root: self.0.join("std"),
            prelude: Prelude {
                copy: Selector { module: "core.rill".into(), name: "copy".into() },
                dispose: Selector { module: "core.rill".into(), name: "dispose".into() },
            },
            target: "probe".into(),
            options: BTreeMap::new(),
            test_mode: false,
            limits: Limits::default(),
        })
        .unwrap()
    }
}
impl Drop for Fixture { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

#[derive(Default, Debug)]
struct Tally {
    runs: usize,
    limited: usize,
    finished: usize,
    finished_with_rl_part: usize,
    examples: Vec<String>,
}
impl Tally {
    fn note(&mut self, limited: bool, parts: Vec<String>, at: &str) {
        self.runs += 1;
        if limited { self.limited += 1; return; }
        self.finished += 1;
        if !parts.is_empty() {
            self.finished_with_rl_part += 1;
            if self.examples.len() < 3 { self.examples.push(format!("{at}: {parts:?}")); }
        }
    }
}

fn generic_parts(graph: &Graph, r: &GenericReport<'_>) -> Vec<String> {
    let mut parts = Vec::new();
    if r.completion() == ScalarFailureKind::ResourceLimit { parts.push("completion".into()); }
    let unresolved = r.goals().iter().filter(|g| g.state == GoalState::Unresolved(GoalBlocker::ResourceLimit)).count();
    if unresolved > 0 { parts.push(format!("{unresolved} goal(s) Unresolved(GoalBlocker::ResourceLimit) of {}", r.goals().len())); }
    for module in graph.modules() {
        let mut owners = vec![BodyOwner::Startup];
        let ids: Vec<_> = module.declarations.iter().filter(|d| matches!(d.id.kind, DeclarationKind::Function | DeclarationKind::Implementation | DeclarationKind::Expectation)).map(|d| &d.id).collect();
        owners.extend(ids.iter().map(|id| BodyOwner::Declaration(id)));
        for owner in owners {
            if let Ok(s) = r.body_status(module, owner) && s.completion == BodyCompletion::ResourceLimit {
                parts.push(format!("body_status ResourceLimit in {}", module.key.path));
            }
        }
    }
    parts
}

fn typed_parts(graph: &Graph, t: &TypedReport<'_>) -> Vec<String> {
    let mut parts = Vec::new();
    if t.completion() == TypedCompletion::ResourceLimit { parts.push("completion".into()); }
    if t.inventory().completion() == OC::ResourceLimit { parts.push("inventory.completion".into()); }
    parts.extend(generic_parts(graph, t.bodies()).into_iter().map(|p| format!("bodies: {p}")));
    parts
}

fn named_type<'g>(graph: &'g Graph, name: &str) -> Option<Type<'g>> {
    let id = &graph.modules().iter().flat_map(|m| &m.declarations).find(|d| d.name.as_deref() == Some(name))?.id;
    Some(Arc::new(TypeTerm::Nominal { declaration: id, arguments: Vec::new() }))
}

const TAIL: &str = "enum E { Left, Right } function g(): bool { return true; } function f<A>(a: A): bool; implement f(a: E): bool { return true; }";

fn caps_for(max: AnalysisLimits, stride: usize) -> Vec<(String, AnalysisLimits)> {
    let mut caps: Vec<_> = (0..=max.max_work).step_by(stride).map(|w| (format!("work={w}"), AnalysisLimits { max_work: w, ..max })).collect();
    for w in max.max_work.saturating_sub(150)..=max.max_work + 1 { caps.push((format!("work={w}"), AnalysisLimits { max_work: w, ..max })); }
    for e in [0, max.max_entries / 2, max.max_entries.saturating_sub(1)] { caps.push((format!("entries={e}"), AnalysisLimits { max_entries: e, ..max })); }
    for d in [0, 1, max.max_depth.saturating_sub(1)] { caps.push((format!("depth={d}"), AnalysisLimits { max_depth: d, ..max })); }
    caps
}

#[test]
fn probe_finished_reports_hold_no_limited_part() {
    let sources = [
        ("missing-type", format!("import std::convert::into; type Gone = {{ x: Missing }}; {TAIL}")),
        ("duplicate-field", format!("import std::convert::into; type P = {{ x: bool; x: bool }}; {TAIL}")),
        ("self-recursive", format!("import std::convert::into; type Loop = {{ a: Loop }}; {TAIL}")),
        ("where-goals", format!("import std::convert::into;
         function inner<T,E>(value: T): E;
         implement<U> inner(value: U): i32 {{ return 1i32; }}
         function outer<T,E>(value: T): E;
         implement<U,E> outer(value: U): E where inner(U,E) {{ while (true) {{}} }}
         let pending: bool = outer(true); {TAIL}")),
        ("conversions", format!("import std::convert::into;
         enum Input {{ Tag }}
         type Wrap<T> = {{ value: T }};
         type Observed = {{ goal: Wrap<Input>; source: Input.Tag; receiver: Input }};
         implement<T> into<Wrap<T>>(value: T): Wrap<T> {{ return Wrap<T> {{ value: value }}; }}
         implement into<Wrap<Input>>(value: Input): Wrap<Input> {{ return Wrap<Input> {{ value: value }}; }}
         function use1(i: Input): Wrap<Input> {{ return into(i); }}
         let w: Wrap<i32> = into(1i32); {TAIL}")),
        ("body-findings", format!("import std::convert::into; function a(): i32 {{ return true; }} function b(x: Nope): bool {{ return y; }} let z: bool = a(); {TAIL}")),
        ("generic-calls", format!("import std::convert::into; function id<T>(x: T): T {{ return x; }} function two<A,B>(a: A, b: B): A {{ return id(a); }} let q = two(1i32, true); let r = id(id(id(true))); {TAIL}")),
    ];
    for (n, (name, source)) in sources.iter().enumerate() {
        let fixture = Fixture::new(n, source);
        let graph = fixture.load();
        let limits = AnalysisLimits::default();
        let full_typed = analyze_typed(&graph, limits);
        let stats = full_typed.statistics();
        let max = AnalysisLimits { max_work: stats.work, max_entries: stats.entries, max_depth: stats.max_depth };
        let stride = (stats.work / 600).max(1);
        let full_ord = analyze_ordinary(&graph, limits);
        let mut t = [("analyze_typed", Tally::default()), ("analyze_ordinary", Tally::default()), ("analyze_generics(full inv)", Tally::default()), ("analyze_conversions(full inv)", Tally::default()), ("conversions.bodies", Tally::default()), ("select_inputs(full inv)", Tally::default()), ("query_pair", Tally::default()), ("generics(limited ordinary inv)", Tally::default()), ("conversions(limited ordinary inv)", Tally::default()), ("select_inputs(limited ordinary inv)", Tally::default()), ("generics(limited typed inv)", Tally::default()), ("conversions(limited typed inv)", Tally::default())];
        let into = graph.bindings().iter().find(|b| b.public && b.module.origin == Origin::Standard && b.name == "into");
        let roles: Vec<_> = into.map(RoleHypothesis::Infallible).into_iter().collect();
        let family = graph.implementations().first().map(|i| &i.family);
        let input_e = named_type(&graph, "E");
        for (at, cap) in caps_for(max, stride) {
            let ty = analyze_typed(&graph, cap);
            t[0].1.note(ty.completion() == TypedCompletion::ResourceLimit, typed_parts(&graph, &ty), &at);
            let ord = analyze_ordinary(&graph, cap);
            t[1].1.note(ord.completion() == OC::ResourceLimit, if ord.completion() == OC::ResourceLimit { vec!["completion".into()] } else { vec![] }, &at);
            let g = analyze_generics(&full_ord, cap);
            t[2].1.note(g.completion() == ScalarFailureKind::ResourceLimit, generic_parts(&graph, &g), &at);
            if let Ok(c) = analyze_conversions(&full_ord, &roles, cap) {
                let lim = c.completion() == OC::ResourceLimit;
                t[3].1.note(lim, vec![], &at);
                let b = c.bodies(cap);
                t[4].1.note(b.completion() == ScalarFailureKind::ResourceLimit, generic_parts(&graph, &b), &at);
                // pair query on the first two named record fields of Observed if present
                if let Some(Target::Declaration(id)) = into.map(|b| &b.target)
                    && let Some(obs) = full_ord.type_facts().declarations().find(|d| d.declaration.name.as_deref() == Some("Observed"))
                    && let DeclarationShape::Record { fields } = &obs.shape
                {
                    let req = PairRequest { destination: &fields[0].ty, source: &fields[1].ty, source_filter: None, expected_error: None };
                    if let Ok(p) = c.query_pair(id, req, cap) {
                        t[6].1.note(p.completion == OC::ResourceLimit, vec![], &at);
                    }
                }
            }
            if let (Some(f), Some(e)) = (family, &input_e) {
                if let Ok(s) = select_inputs(&full_ord, f, &[Established(e.clone())], &[], cap) {
                    t[5].1.note(s.completion == OC::ResourceLimit, vec![], &at);
                }
            }
            // a limited inventory fed on at default caps
            if ord.completion() == OC::ResourceLimit {
                let g = analyze_generics(&ord, limits);
                t[7].1.note(g.completion() == ScalarFailureKind::ResourceLimit, generic_parts(&graph, &g), &at);
                if let Ok(c) = analyze_conversions(&ord, &roles, limits) {
                    t[8].1.note(c.completion() == OC::ResourceLimit, vec![], &at);
                    let b = c.bodies(limits);
                    if b.completion() != ScalarFailureKind::ResourceLimit { t[8].1.examples.push(format!("{at}: conversions.bodies over limited inventory FINISHED")); }
                }
                if let (Some(f), Some(e)) = (family, &input_e) {
                    if let Ok(s) = select_inputs(&ord, f, &[Established(e.clone())], &[], limits) {
                        t[9].1.note(s.completion == OC::ResourceLimit, vec![], &at);
                    }
                }
            }
            if ty.completion() == TypedCompletion::ResourceLimit {
                let inv: &OrdinaryAnalysis<'_> = ty.inventory();
                let g = analyze_generics(inv, limits);
                t[10].1.note(g.completion() == ScalarFailureKind::ResourceLimit, generic_parts(&graph, &g), &at);
                if let Ok(c) = analyze_conversions(inv, &roles, limits) {
                    t[11].1.note(c.completion() == OC::ResourceLimit, vec![], &at);
                }
            }
        }
        println!("PROBE reports source={name} exact work/entries/depth = {}/{}/{} typed_exact={:?} ord_exact={:?}; goals(full typed)={} (unresolved-RL {})", stats.work, stats.entries, stats.max_depth, full_typed.completion(), full_ord.completion(),
            full_typed.bodies().goals().len(), full_typed.bodies().goals().iter().filter(|g| g.state == GoalState::Unresolved(GoalBlocker::ResourceLimit)).count());
        for (name, tally) in &t {
            println!("   {name:40} runs={} limited={} finished={} FINISHED_WITH_RL_PART={} {:?}", tally.runs, tally.limited, tally.finished, tally.finished_with_rl_part, tally.examples);
        }
    }
}
