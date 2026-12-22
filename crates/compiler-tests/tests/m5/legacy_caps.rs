use super::*;
use compiler::analysis::ownership::{analyze_ownership, lower_body, lower_root};
use compiler::analysis::scalars::BodyOwner;
use compiler::analysis::typed::TypedCompletion;
use compiler::analysis::{AnalysisLimits, Run, Statistics};
use std::collections::BTreeMap;

const MANIFEST: &str = include_str!("legacy-caps.tsv");

#[test]
fn replays_every_published_cap_triple() {
    installed(
        "legacy_caps::replays_every_published_cap_triple",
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
                let name = entry.unwrap().file_name().into_string().unwrap();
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

const PRE_EQUALITY_GRAPH: [(&str, (usize, usize, usize)); 17] = [
    ("shared", (243206, 25960, 10)),
    ("alias", (243206, 25960, 10)),
    ("competing", (214223, 5571, 10)),
    ("escape", (210417, 5194, 10)),
    ("slot-escape-good", (233659, 20423, 7)),
    ("grouped", (234037, 20429, 11)),
    ("release-live", (236457, 20915, 7)),
    ("release-after", (237290, 21197, 7)),
    ("disjoint-live", (213183, 5602, 10)),
    ("disjoint-dead", (249472, 32880, 10)),
    ("result-order", (241154, 25850, 11)),
    ("fixed-list", (191781, 4867, 6)),
    ("fixed-replacement", (203358, 8126, 3)),
    ("fwcap-literal", (190151, 4842, 6)),
    ("fwcap-grouped", (190283, 4844, 7)),
    ("fwcap-unrelated", (186093, 4126, 5)),
    ("fwcap-outer-guard", (190399, 4876, 7)),
];

#[test]
fn old_mixed_rejects_its_dormant_return_once_the_generic_drop_no_longer_pends() {
    installed(
        "legacy_caps::old_mixed_rejects_its_dormant_return_once_the_generic_drop_no_longer_pends",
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
                let old = AnalysisLimits {
                    max_work: 495417,
                    max_entries: 62320,
                    max_depth: 12,
                };
                crate::limit::assert_typed_limit(&analyze_typed(&graph, old));
            }
        },
    );
}

#[test]
fn the_grouped_typed_cap_before_operand_peeling_gives_resource_limit() {
    installed(
        "legacy_caps::the_grouped_typed_cap_before_operand_peeling_gives_resource_limit",
        |request| {
            let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/m5/legacy-caps");
            let app = request.entry.parent().unwrap();
            for stale in fs::read_dir(app).unwrap() {
                fs::remove_file(stale.unwrap().path()).unwrap();
            }
            for file in fs::read_dir(fixtures.join("grouped")).unwrap() {
                let file = file.unwrap();
                fs::copy(file.path(), app.join(file.file_name())).unwrap();
            }
            for test_mode in [false, true] {
                let graph = loader::load_installed(InstalledRequest {
                    test_mode,
                    ..request.clone()
                })
                .unwrap();
                let old = AnalysisLimits {
                    max_work: 511069,
                    max_entries: 65307,
                    max_depth: 13,
                };
                crate::limit::assert_typed_limit(&analyze_typed(&graph, old));
            }
        },
    );
}

#[test]
fn pre_equality_graph_caps_give_resource_limit() {
    graph_caps_give_resource_limit(
        "legacy_caps::pre_equality_graph_caps_give_resource_limit",
        &PRE_EQUALITY_GRAPH,
    );
}

const PRE_STD_RECORDS_GRAPH: [(&str, (usize, usize, usize)); 22] = [
    ("alias", (249470, 27592, 10)),
    ("competing", (220487, 7203, 10)),
    ("d1-mixed-wrapper", (203090, 6516, 5)),
    ("d3-implicit-guard", (190145, 4947, 5)),
    ("disjoint-dead", (254424, 33834, 10)),
    ("disjoint-live", (218135, 6556, 10)),
    ("escape", (215364, 6148, 10)),
    ("fixed-list", (196691, 5821, 6)),
    ("fixed-replacement", (208629, 9092, 5)),
    ("foreign-rc", (198192, 6153, 6)),
    ("fwcap-grouped", (195111, 5798, 7)),
    ("fwcap-literal", (194979, 5796, 6)),
    ("fwcap-outer-guard", (195227, 5830, 7)),
    ("fwcap-unrelated", (190993, 5080, 5)),
    ("grouped", (238984, 21383, 11)),
    ("release-after", (242243, 22151, 7)),
    ("release-live", (241409, 21869, 7)),
    ("result-order", (246103, 26804, 11)),
    ("retaining-rc", (251336, 15488, 11)),
    ("safe-rc", (204492, 7899, 11)),
    ("shared", (249470, 27592, 10)),
    ("slot-escape-good", (238606, 21377, 7)),
];

#[test]
fn graph_caps_before_std_records_give_resource_limit() {
    graph_caps_give_resource_limit(
        "legacy_caps::graph_caps_before_std_records_give_resource_limit",
        &PRE_STD_RECORDS_GRAPH,
    );
}

fn graph_caps_give_resource_limit(test: &str, caps: &[(&str, (usize, usize, usize))]) {
    installed(test, |request| {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/m5/legacy-caps");
        let app = request.entry.parent().unwrap();
        let mut failures = Vec::new();
        for &(fixture, (max_work, max_entries, max_depth)) in caps {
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
                let old = AnalysisLimits {
                    max_work,
                    max_entries,
                    max_depth,
                };
                if analyze_ownership(&receipt, old).as_limited().is_none() {
                    failures.push(format!(
                        "{fixture} test_mode={test_mode}: the run finished at {old:?}"
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    });
}

type BaseMatrixCap = (&'static str, Option<&'static str>, (usize, usize, usize));

const BASE_MATRIX: [BaseMatrixCap; 7] = [
    ("retaining-rc", None, (246818, 14458, 11)),
    (
        "retaining-rc",
        Some("nestedGoodWithOwner"),
        (12151, 3338, 6),
    ),
    ("retaining-rc", Some("nestedCaller"), (10348, 2397, 6)),
    ("safe-rc", None, (199807, 6904, 11)),
    ("safe-rc", Some("nestedGoodWithOwner"), (9679, 2102, 6)),
    ("foreign-rc", None, (193281, 5176, 6)),
    ("foreign-rc", Some("rejected"), (7463, 895, 6)),
];

// docs/rfcs/0007-ownership-borrowing-mutation-and-cleanup.md
#[test]
fn base_matrix_caps_give_resource_limit() {
    matrix_caps_give_resource_limit(
        "legacy_caps::base_matrix_caps_give_resource_limit",
        &BASE_MATRIX,
    );
}

const PRE_CONSTANT_BRANCHES: [BaseMatrixCap; 6] = [
    ("fwcap-outer-guard", None, (195588, 5891, 7)),
    ("fwcap-outer-guard", Some("outer"), (7665, 975, 7)),
    ("retaining-rc", None, (251707, 15551, 11)),
    ("retaining-rc", Some("alwaysOuter"), (10569, 2427, 7)),
    ("retaining-rc", Some("skippedOuter"), (3016, 587, 4)),
    ("retaining-rc", Some("breakOnly"), (3837, 956, 4)),
];

#[test]
fn caps_before_constant_branches_became_feasible_give_resource_limit() {
    matrix_caps_give_resource_limit(
        "legacy_caps::caps_before_constant_branches_became_feasible_give_resource_limit",
        &PRE_CONSTANT_BRANCHES,
    );
}

const PRE_BOOL_LOGIC: [BaseMatrixCap; 2] = [
    ("retaining-rc", None, (252189, 15757, 11)),
    ("retaining-rc", Some("computedOuter"), (2947, 549, 5)),
];

#[test]
fn caps_before_bool_logic_give_resource_limit() {
    matrix_caps_give_resource_limit(
        "legacy_caps::caps_before_bool_logic_give_resource_limit",
        &PRE_BOOL_LOGIC,
    );
}

fn matrix_caps_give_resource_limit(test: &str, caps: &[BaseMatrixCap]) {
    installed(test, |request| {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/m5/legacy-caps");
        let app = request.entry.parent().unwrap();
        let mut failures = Vec::new();
        for &(fixture, subject, (max_work, max_entries, max_depth)) in caps {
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
                let old = AnalysisLimits {
                    max_work,
                    max_entries,
                    max_depth,
                };
                let at = format!("{fixture} {subject:?} test_mode={test_mode} at {old:?}");
                let Some(name) = subject else {
                    if analyze_ownership(&receipt, old).as_limited().is_none() {
                        failures.push(format!("{at}: the run finished"));
                    }
                    continue;
                };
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
                let report = lower_root(&receipt, module, BodyOwner::Declaration(id), old).unwrap();
                if report.as_limited().is_none() {
                    failures.push(format!("{at}: the run finished"));
                }
                if matches!(name, "nestedCaller" | "rejected") {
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
                    if now.completion() != Completion::SourceRejected
                        || found != [("R0202", &b"*slot = &flag;"[..], &b"&flag"[..])]
                    {
                        failures.push(format!("{at}: now {:?} {found:?}", now.completion()));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    });
}

struct Row<'a> {
    fixture: &'a str,
    subject: &'a str,
    query: &'a str,
    mode: &'a str,
    outcome: &'a str,
    caps: Option<Statistics>,
    line: usize,
}

impl<'a> Row<'a> {
    fn parse(text: &'a str, line: usize) -> Self {
        let cells = text.split('\t').collect::<Vec<_>>();
        assert_eq!(cells.len(), 8, "legacy-caps.tsv:{line}: expected 8 columns");
        let number = |cell: &str| cell.parse::<usize>().unwrap();
        let caps = (cells[5] != "-").then(|| Statistics {
            work: number(cells[5]),
            entries: number(cells[6]),
            max_depth: number(cells[7]),
        });
        assert!(
            matches!(cells[3], "normal" | "test"),
            "legacy-caps.tsv:{line}: unknown mode {}",
            cells[3]
        );
        Row {
            fixture: cells[0],
            subject: cells[1],
            query: cells[2],
            mode: cells[3],
            outcome: cells[4],
            caps,
            line,
        }
    }
}

impl Row<'_> {
    fn limits(&self) -> AnalysisLimits {
        let caps = self.caps.expect("a replayed row publishes its caps");
        AnalysisLimits {
            max_work: caps.work,
            max_entries: caps.entries,
            max_depth: caps.max_depth,
        }
    }
}

struct Observed {
    outcome: String,
    statistics: Statistics,
    published: bool,
}

fn replay(
    label: &str,
    row: &Row<'_>,
    failures: &mut Vec<String>,
    query: impl Fn(AnalysisLimits) -> Observed,
) {
    let caps = row.caps.expect("a replayed row publishes its caps");
    let exact = row.limits();
    let at = format!(
        "{label} {} {} (legacy-caps.tsv:{})",
        row.subject, row.query, row.line
    );
    let observed = query(exact);
    if crate::limit::reporting() {
        crate::limit::record(
            "legacy-caps",
            &at,
            Some((caps.work, caps.entries, caps.max_depth)),
            (
                observed.statistics.work,
                observed.statistics.entries,
                observed.statistics.max_depth,
            ),
            &observed.outcome,
        );
        if observed.outcome == row.outcome {
            return;
        }
    }
    if (observed.outcome.as_str(), observed.statistics) != (row.outcome, caps) {
        let unlimited = query(AnalysisLimits::default());
        failures.push(format!(
            "{at}: published {} {caps:?}; at that cap {} {:?}; at default limits {} {:?}",
            row.outcome,
            observed.outcome,
            observed.statistics,
            unlimited.outcome,
            unlimited.statistics
        ));
        return;
    }
    for (axis, short) in [
        (
            "work",
            caps.work.checked_sub(1).map(|n| AnalysisLimits {
                max_work: n,
                ..exact
            }),
        ),
        (
            "entries",
            caps.entries.checked_sub(1).map(|n| AnalysisLimits {
                max_entries: n,
                ..exact
            }),
        ),
        (
            "depth",
            caps.max_depth.checked_sub(1).map(|n| AnalysisLimits {
                max_depth: n,
                ..exact
            }),
        ),
    ]
    .into_iter()
    .filter_map(|(axis, short)| Some((axis, short?)))
    {
        let limited = query(short);
        if limited.outcome != "ResourceLimit" || limited.published {
            failures.push(format!(
                "{at}: one short on {axis} gave {} (published: {})",
                limited.outcome, limited.published
            ));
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
            "{label} standard-modules (legacy-caps.tsv:{}): published {}; loaded {standard}",
            published.line, published.outcome
        ));
    }

    let typed_row = only("typed");
    replay(label, typed_row, failures, |limits| {
        match analyze_typed(&graph, limits) {
            Run::Finished(typed) => Observed {
                outcome: format!("{:?}", typed.completion()),
                statistics: typed.statistics(),
                published: typed.receipt().is_some(),
            },
            Run::ResourceLimit(limited) => Observed {
                outcome: "ResourceLimit".to_owned(),
                statistics: limited.statistics(),
                published: false,
            },
        }
    });
    let typed =
        analyze_typed(&graph, AnalysisLimits::default()).expect_finished("the typed run finishes");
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
        replay(label, row, failures, |limits| {
            match analyze_ownership(&receipt, limits) {
                Run::Finished(report) => Observed {
                    outcome: format!("{:?}", report.completion()),
                    statistics: report.statistics(),
                    published: false,
                },
                Run::ResourceLimit(limited) => Observed {
                    outcome: "ResourceLimit".to_owned(),
                    statistics: limited.statistics(),
                    published: false,
                },
            }
        });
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
                "{label}: no root {} (legacy-caps.tsv:{})",
                row.subject, row.line
            )
        });
        match row.query {
            "graph-root" => {
                let seen = format!("{:?}/{:?}", root.completion(), root.ordinary_completion());
                if seen != row.outcome {
                    failures.push(format!(
                        "{label} {} graph-root (legacy-caps.tsv:{}): published {}; now {seen}",
                        row.subject, row.line, row.outcome
                    ));
                }
            }
            "root" => replay(label, row, failures, |limits| {
                match lower_root(&receipt, module, root.owner(), limits).unwrap() {
                    Run::Finished(report) => Observed {
                        outcome: format!("{:?}", report.completion()),
                        statistics: report.statistics(),
                        published: report.mir().is_some(),
                    },
                    Run::ResourceLimit(limited) => Observed {
                        outcome: "ResourceLimit".to_owned(),
                        statistics: limited.statistics(),
                        published: false,
                    },
                }
            }),
            "body" => replay(label, row, failures, |limits| {
                let BodyOwner::Declaration(id) = root.owner() else {
                    panic!("{label}: {} is not a function", row.subject);
                };
                match lower_body(&receipt, module, id, limits).unwrap() {
                    Run::Finished(report) => Observed {
                        outcome: format!("{:?}", report.completion()),
                        statistics: report.statistics(),
                        published: report.mir().is_some(),
                    },
                    Run::ResourceLimit(limited) => Observed {
                        outcome: "ResourceLimit".to_owned(),
                        statistics: limited.statistics(),
                        published: false,
                    },
                }
            }),
            other => panic!(
                "{label}: unknown query {other} (legacy-caps.tsv:{})",
                row.line
            ),
        }
    }
}
