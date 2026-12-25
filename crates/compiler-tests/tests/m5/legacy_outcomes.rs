use super::*;
use compiler::analysis::AnalysisLimits;
use compiler::analysis::ownership::{analyze_ownership, lower_root};
use compiler::analysis::scalars::BodyOwner;
use compiler::analysis::typed::TypedCompletion;
use std::collections::BTreeMap;

const MANIFEST: &str = include_str!("legacy-outcomes.tsv");

#[test]
fn replays_every_published_outcome() {
    installed(
        "legacy_outcomes::replays_every_published_outcome",
        |request| {
            let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/m5/legacy-caps");
            let app = request.entry.parent().unwrap();
            let mut rows = BTreeMap::<&str, Vec<Row>>::new();
            for (number, line) in MANIFEST.lines().enumerate() {
                if !line.starts_with('#') {
                    let row = Row::parse(line, number + 1);
                    rows.entry(row.fixture).or_default().push(row);
                }
            }
            for entry in fs::read_dir(&fixtures).unwrap() {
                let entry = entry.unwrap();
                if !entry.file_type().unwrap().is_dir() {
                    continue;
                }
                let name = entry.file_name().into_string().unwrap();
                assert!(
                    rows.contains_key(name.as_str()),
                    "{name} has no manifest row"
                );
            }
            let mut failures = Vec::new();
            for (fixture, rows) in rows {
                for stale in fs::read_dir(app).unwrap() {
                    fs::remove_file(stale.unwrap().path()).unwrap();
                }
                for file in fs::read_dir(fixtures.join(fixture)).unwrap() {
                    let file = file.unwrap();
                    fs::copy(file.path(), app.join(file.file_name())).unwrap();
                }
                for test_mode in [false, true] {
                    let mode = if test_mode { "test" } else { "normal" };
                    let request = InstalledRequest {
                        test_mode,
                        ..request.clone()
                    };
                    let rows = rows
                        .iter()
                        .filter(|row| row.mode == mode)
                        .collect::<Vec<_>>();
                    assert!(!rows.is_empty(), "{fixture} has no {mode} rows");
                    replay_fixture(&format!("{fixture} {mode}"), request, &rows, &mut failures);
                }
            }
            assert!(
                failures.is_empty(),
                "{} published rows did not reproduce:\n{}",
                failures.len(),
                failures.join("\n")
            );
        },
    );
}

#[test]
fn old_mixed_rejects_its_dormant_return_once_the_generic_drop_no_longer_pends() {
    installed(
        "legacy_outcomes::old_mixed_rejects_its_dormant_return_once_the_generic_drop_no_longer_pends",
        |request| {
            let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/m5/legacy-caps");
            let app = request.entry.parent().unwrap();
            for stale in fs::read_dir(app).unwrap() {
                fs::remove_file(stale.unwrap().path()).unwrap();
            }
            for file in fs::read_dir(fixtures.join("old-mixed")).unwrap() {
                let file = file.unwrap();
                fs::copy(file.path(), app.join(file.file_name())).unwrap();
            }
            for test_mode in [false, true] {
                let graph = loader::load_installed(InstalledRequest {
                    test_mode,
                    ..request.clone()
                })
                .unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                assert_eq!(typed.completion(), TypedCompletion::SourceRejected);
                let found: Vec<_> = typed
                    .bodies()
                    .findings()
                    .iter()
                    .filter(|finding| finding.site.module.origin == Origin::Application)
                    .map(|finding| (finding.kind.code(), finding.site.span.bytes()))
                    .collect();
                assert_eq!(found, [("R0100", b"7i32".as_slice())]);
            }
        },
    );
}

// docs/rfcs/0007-ownership-borrowing-mutation-and-cleanup.md
#[test]
fn nested_caller_and_rejected_are_source_rejected_at_their_slot_write() {
    installed(
        "legacy_outcomes::nested_caller_and_rejected_are_source_rejected_at_their_slot_write",
        |request| {
            let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/m5/legacy-caps");
            let app = request.entry.parent().unwrap();
            for (fixture, name) in [("retaining-rc", "nestedCaller"), ("foreign-rc", "rejected")] {
                for stale in fs::read_dir(app).unwrap() {
                    fs::remove_file(stale.unwrap().path()).unwrap();
                }
                for file in fs::read_dir(fixtures.join(fixture)).unwrap() {
                    let file = file.unwrap();
                    fs::copy(file.path(), app.join(file.file_name())).unwrap();
                }
                for test_mode in [false, true] {
                    let graph = loader::load_installed(InstalledRequest {
                        test_mode,
                        ..request.clone()
                    })
                    .unwrap();
                    let typed = analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes");
                    let receipt = typed.receipt().unwrap();
                    let module = graph
                        .modules()
                        .iter()
                        .find(|m| m.key.origin == Origin::Application && m.key.path == "main.rill")
                        .unwrap();
                    let id = &module
                        .declarations
                        .iter()
                        .find(|d| d.name.as_deref() == Some(name))
                        .unwrap()
                        .id;
                    let now = lower_root(
                        &receipt,
                        module,
                        BodyOwner::Declaration(id),
                        AnalysisLimits::default(),
                    )
                    .unwrap()
                    .expect_finished("the root lowering finishes");
                    let found = now
                        .findings()
                        .iter()
                        .map(|f| (f.code(), f.site.span.bytes(), f.related.span.bytes()))
                        .collect::<Vec<_>>();
                    assert_eq!(
                        now.completion(),
                        Completion::SourceRejected,
                        "{fixture} {name}"
                    );
                    assert_eq!(
                        found,
                        [("R0202", &b"*slot = &flag;"[..], &b"&flag"[..])],
                        "{fixture} {name}"
                    );
                }
            }
        },
    );
}

struct Row<'a> {
    fixture: &'a str,
    subject: &'a str,
    query: &'a str,
    mode: &'a str,
    outcome: &'a str,
    line: usize,
}

impl<'a> Row<'a> {
    fn parse(text: &'a str, line: usize) -> Self {
        let cells = text.split('\t').collect::<Vec<_>>();
        assert_eq!(
            cells.len(),
            5,
            "legacy-outcomes.tsv:{line}: expected 5 columns"
        );
        assert!(
            matches!(cells[3], "normal" | "test"),
            "legacy-outcomes.tsv:{line}: unknown mode {}",
            cells[3]
        );
        Row {
            fixture: cells[0],
            subject: cells[1],
            query: cells[2],
            mode: cells[3],
            outcome: cells[4],
            line,
        }
    }
}

fn replay_fixture(
    label: &str,
    request: InstalledRequest,
    rows: &[&Row<'_>],
    failures: &mut Vec<String>,
) {
    let graph = loader::load_installed(request).unwrap_or_else(|e| {
        let e = e.expect_finished("the installed load finishes within its budget");
        panic!("{label}: {:?} {:?} {}", e.kind, e.path, e.message);
    });
    let only = |query: &str| {
        let mut found = rows
            .iter()
            .filter(|row| row.query == query && row.subject == "-");
        let row = found
            .next()
            .unwrap_or_else(|| panic!("{label}: no {query} row"));
        assert!(found.next().is_none(), "{label}: two {query} rows");
        *row
    };
    let standard = graph
        .modules()
        .iter()
        .filter(|m| m.key.origin == Origin::Standard)
        .count();
    let published = only("standard-modules");
    if standard.to_string() != published.outcome {
        failures.push(format!(
            "{label} standard-modules (legacy-outcomes.tsv:{}): published {}; loaded {standard}",
            published.line, published.outcome
        ));
    }

    let typed_row = only("typed");
    let typed =
        analyze_typed(&graph, AnalysisLimits::default()).expect_finished("the typed run finishes");
    if format!("{:?}", typed.completion()) != typed_row.outcome {
        failures.push(format!(
            "{} typed (legacy-outcomes.tsv:{}): published {}; now {:?}",
            label,
            typed_row.line,
            typed_row.outcome,
            typed.completion()
        ));
    }
    if rows
        .iter()
        .all(|row| matches!(row.query, "standard-modules" | "typed"))
    {
        return;
    }
    let receipt = typed
        .receipt()
        .unwrap_or_else(|| panic!("{label}: rows past the typed query need a receipt"));
    for row in rows.iter().filter(|row| row.query == "graph") {
        let report = analyze_ownership(&receipt, AnalysisLimits::default())
            .expect_finished("the ownership run finishes");
        if format!("{:?}", report.completion()) != row.outcome {
            failures.push(format!(
                "{label} graph (legacy-outcomes.tsv:{}): published {}; now {:?}",
                row.line,
                row.outcome,
                report.completion()
            ));
        }
    }
    let ownership = analyze_ownership(&receipt, AnalysisLimits::default())
        .expect_finished("the ownership run finishes");

    let mut roots = BTreeMap::new();
    for root in ownership.roots() {
        let module = root.site().module;
        if module.origin != Origin::Application {
            continue;
        }
        let module = graph.modules().iter().find(|m| &m.key == module).unwrap();
        let name = match root.owner() {
            BodyOwner::Startup => "Startup".to_string(),
            BodyOwner::Declaration(id) => {
                let declaration = module.declarations.iter().find(|d| &d.id == id).unwrap();
                match &declaration.name {
                    Some(name) if id.kind == loader::DeclarationKind::Function => {
                        format!("Function:{name}")
                    }
                    _ => format!("{:?}@{}", id.kind, id.start),
                }
            }
        };
        let subject = format!("{}#{name}", module.key.path);
        assert!(
            roots.insert(subject.clone(), (module, root)).is_none(),
            "{label}: two {subject} roots"
        );
    }
    for row in rows.iter().filter(|row| row.subject != "-") {
        let (module, root) = roots.get(row.subject).unwrap_or_else(|| {
            panic!(
                "{label}: no root {} (legacy-outcomes.tsv:{})",
                row.subject, row.line
            )
        });
        match row.query {
            "graph-root" => {
                let seen = format!("{:?}/{:?}", root.completion(), root.ordinary_completion());
                if seen != row.outcome {
                    failures.push(format!(
                        "{label} {} graph-root (legacy-outcomes.tsv:{}): published {}; now {seen}",
                        row.subject, row.line, row.outcome
                    ));
                }
            }
            "root" => {
                let report = lower_root(&receipt, module, root.owner(), AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the root lowering finishes");
                if format!("{:?}", report.completion()) != row.outcome {
                    failures.push(format!(
                        "{label} {} root (legacy-outcomes.tsv:{}): published {}; now {:?}",
                        row.subject,
                        row.line,
                        row.outcome,
                        report.completion()
                    ));
                }
            }
            "body" => {
                let BodyOwner::Declaration(id) = root.owner() else {
                    panic!("{label}: {} is not a function", row.subject);
                };
                let report = lower_body(&receipt, module, id, AnalysisLimits::default())
                    .unwrap()
                    .expect_finished("the body lowering finishes");
                if format!("{:?}", report.completion()) != row.outcome {
                    failures.push(format!(
                        "{label} {} body (legacy-outcomes.tsv:{}): published {}; now {:?}",
                        row.subject,
                        row.line,
                        row.outcome,
                        report.completion()
                    ));
                }
            }
            other => panic!(
                "{label}: unknown query {other} (legacy-outcomes.tsv:{})",
                row.line
            ),
        }
    }
}
