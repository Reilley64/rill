// throwaway probe (bead ci-gtx50): does a loader ResourceLimit failure carry findings?
use compiler::loader::{FailureKind, Limits, Prelude, Request, Selector, load};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use compiler::parser::ParseLimits;

struct Fixture(PathBuf);
impl Fixture {
    fn new(tag: &str, files: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!("limit-probe-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let f = Self(root);
        f.write("std/core.rill", "export function copy<T>(value: &T): T; export function dispose<T>(value: T): void;");
        for (p, s) in files { f.write(p, s); }
        f
    }
    fn write(&self, path: &str, source: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    fn request(&self, limits: Limits) -> Request {
        Request {
            entry: self.0.join("app/main.rill"),
            standard_root: self.0.join("std"),
            prelude: Prelude {
                copy: Selector { module: "core.rill".into(), name: "copy".into() },
                dispose: Selector { module: "core.rill".into(), name: "dispose".into() },
            },
            target: "probe".into(),
            options: BTreeMap::new(),
            test_mode: false,
            limits,
        }
    }
}
impl Drop for Fixture { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

fn outcome(f: &Fixture, limits: Limits) -> String {
    match load(f.request(limits)) {
        Ok(_) => "Ok".into(),
        Err(e) => {
            let codes: Vec<_> = e.findings.iter().map(|d| d.code).collect();
            format!("{:?} findings={} {:?} msg={:?}", e.kind, e.findings.len(), codes, e.message)
        }
    }
}

fn sweep(name: &str, f: &Fixture, field: &str, set: impl Fn(&mut Limits, usize), upto: usize) {
    let mut limited_with_findings = 0usize;
    let mut limited = 0usize;
    let mut first_non_limit = None;
    let mut last_limit = None;
    let mut rows: Vec<(usize, String)> = Vec::new();
    for v in 0..=upto {
        let mut l = Limits::default();
        set(&mut l, v);
        let r = match load(f.request(l)) {
            Ok(_) => ("Ok".to_string(), 0, false),
            Err(e) => {
                let lim = e.kind == FailureKind::ResourceLimit;
                let codes: Vec<_> = e.findings.iter().map(|d| d.code).collect();
                (format!("{:?} findings={} {:?} msg={:?}", e.kind, e.findings.len(), codes, e.message), e.findings.len(), lim)
            }
        };
        if r.2 { limited += 1; last_limit = Some(v); if r.1 > 0 { limited_with_findings += 1; rows.push((v, r.0.clone())); } }
        else if first_non_limit.is_none() { first_non_limit = Some((v, r.0.clone())); }
    }
    println!("PROBE {name} sweep {field} 0..={upto}: ResourceLimit at {limited} values (last {last_limit:?}), WITH findings at {limited_with_findings}; first non-limit {first_non_limit:?}");
    for (v, s) in rows.iter().take(6) { println!("   YES {field}={v}: {s}"); }
    if rows.len() > 6 { println!("   ... {} more", rows.len() - 6); }
}

#[test]
fn probe_loader_limits() {
    // 1. nesting past parser limit (cli check.rs source), no finding
    let depth = ParseLimits::default().max_nesting + 1;
    let nested = format!("let x = {}1i32{};\n", "(".repeat(depth), ")".repeat(depth));
    let f = Fixture::new("nest", &[("app/main.rill", &nested)]);
    println!("PROBE nest default limits: {}", outcome(&f, Limits::default()));
    println!("PROBE nest max_nesting=default-1.. : {}", outcome(&f, Limits { parser: ParseLimits { max_nesting: depth - 1, ..ParseLimits::default() }, ..Limits::default() }));
    // nested past the parser limit AND an import finding in another module (finding before limit?)
    let f = Fixture::new("nestfind", &[
        ("app/main.rill", "import api::{Missing}; import big;"),
        ("app/api.rill", "export type X = {};"),
        ("app/big.rill", &nested),
    ]);
    println!("PROBE nest+missing-import default: {}", outcome(&f, Limits::default()));

    // 2. finding + limit sweeps
    let missing = Fixture::new("missing", &[
        ("app/main.rill", "import api::{M1}; import api::{M2}; import api::{M3}; import api::{X as Y}; import api::{M4};"),
        ("app/api.rill", "export type X = {};"),
    ]);
    println!("PROBE missing default: {}", outcome(&missing, Limits::default()));
    sweep("missing-imports", &missing, "max_work", |l, v| l.max_work = v, 4000);
    sweep("missing-imports", &missing, "max_modules", |l, v| l.max_modules = v, 10);
    sweep("missing-imports", &missing, "max_probes", |l, v| l.max_probes = v, 200);
    sweep("missing-imports", &missing, "max_directory_entries", |l, v| l.max_directory_entries = v, 50);
    sweep("missing-imports", &missing, "max_source_bytes", |l, v| l.max_source_bytes = v, 400);
    sweep("missing-imports", &missing, "max_total_bytes", |l, v| l.max_total_bytes = v, 1500);
    sweep("missing-imports", &missing, "parser.max_work", |l, v| l.parser.max_work = v, 400);
    sweep("missing-imports", &missing, "parser.max_nesting", |l, v| l.parser.max_nesting = v, 8);

    let collide = Fixture::new("collide", &[
        ("app/main.rill", "function X(): void {} import api::{X};"),
        ("app/api.rill", "export type X = {}; export function X(): void {}"),
    ]);
    println!("PROBE collision default: {}", outcome(&collide, Limits::default()));
    sweep("collision", &collide, "max_work", |l, v| l.max_work = v, 4000);

    let privimpl = Fixture::new("privimpl", &[
        ("app/family.rill", "function hidden<T>(value: &T): bool; export function pub<T>(value: &T): bool;"),
        ("app/main.rill", "import family as F; implement F::hidden(value: &i32): bool { return true; } implement F::hidden(value: &bool): bool { return true; } implement F::pub(value: &i32): bool { return true; } implement F::nothere(value: &i32): bool { return true; }"),
    ]);
    println!("PROBE private-implementation default: {}", outcome(&privimpl, Limits::default()));
    sweep("private-implementation", &privimpl, "max_work", |l, v| l.max_work = v, 4000);
    sweep("private-implementation", &privimpl, "max_probes", |l, v| l.max_probes = v, 200);
    sweep("private-implementation", &privimpl, "max_modules", |l, v| l.max_modules = v, 10);

    // finding in module, limit in a later parse (lexical / syntax rejected followed by limit)
    let syn = Fixture::new("syn", &[
        ("app/main.rill", "import a; import b; import c;"),
        ("app/a.rill", "export type A = ;"),
        ("app/b.rill", "export type B = {};"),
        ("app/c.rill", "export type C = {};"),
    ]);
    println!("PROBE syntax-error default: {}", outcome(&syn, Limits::default()));
    sweep("syntax-error", &syn, "max_work", |l, v| l.max_work = v, 2000);
    sweep("syntax-error", &syn, "max_modules", |l, v| l.max_modules = v, 10);
    let lex = Fixture::new("lex", &[
        ("app/main.rill", "import a; import b;"),
        ("app/a.rill", "export type A = \u{1}{};"),
        ("app/b.rill", "export type B = {};"),
    ]);
    println!("PROBE lexical-error default: {}", outcome(&lex, Limits::default()));
    sweep("lexical-error", &lex, "max_work", |l, v| l.max_work = v, 2000);
    sweep("lexical-error", &lex, "max_modules", |l, v| l.max_modules = v, 10);
}
