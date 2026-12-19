use super::*;
use compiler::analysis::Statistics;
use compiler::analysis::ownership::{Completion, GraphCompletion, analyze_ownership, lower_root};
use compiler::analysis::scalars::{BodyOwner, ScalarUnsupported};
use compiler::analysis::typed::TypedCompletion;
use compiler::loader::DeclarationKind;

fn standard_paths(graph: &loader::Graph) -> Vec<&str> {
    let mut paths: Vec<_> = graph
        .modules()
        .iter()
        .filter(|m| m.key.origin == Origin::Standard)
        .map(|m| m.key.path.as_str())
        .collect();
    paths.sort_unstable();
    paths
}

fn modes(request: &InstalledRequest) -> [InstalledRequest; 2] {
    [false, true].map(|test_mode| InstalledRequest {
        test_mode,
        ..request.clone()
    })
}

fn limits((max_work, max_entries, max_depth): (usize, usize, usize)) -> AnalysisLimits {
    AnalysisLimits {
        max_work,
        max_entries,
        max_depth,
    }
}

fn statistics((work, entries, max_depth): (usize, usize, usize)) -> Statistics {
    Statistics {
        work,
        entries,
        max_depth,
    }
}

fn shorts((work, entries, depth): (usize, usize, usize)) -> [(usize, usize, usize); 3] {
    [
        (work - 1, entries, depth),
        (work, entries - 1, depth),
        (work, entries, depth - 1),
    ]
}

#[track_caller]
fn assert_pinned(
    graph: &loader::Graph,
    typed: (usize, usize, usize),
    ownership: (usize, usize, usize),
    context: &str,
) {
    let report = analyze_typed(graph, limits(typed)).expect_finished("the typed run finishes");
    assert_eq!(report.completion(), TypedCompletion::Checked, "{context}");
    crate::limit::assert_stats(&report, statistics(typed), context);
    for short in shorts(typed) {
        crate::limit::assert_typed_limit(&analyze_typed(graph, limits(short)));
    }
    let receipt = report.receipt().expect("typed receipt");
    let report = analyze_ownership(&receipt, limits(ownership))
        .expect_finished("the ownership run finishes");
    assert_eq!(
        report.completion(),
        GraphCompletion::Incomplete,
        "{context}"
    );
    crate::limit::assert_stats(&report, statistics(ownership), context);
    for short in shorts(ownership) {
        crate::limit::assert_graph_limit(&analyze_ownership(&receipt, limits(short)));
    }
}

#[test]
fn an_empty_program_loads_core_rill_alone_and_pins_its_statistics() {
    installed(
        "load_on_use::an_empty_program_loads_core_rill_alone_and_pins_its_statistics",
        |request| {
            fs::write(&request.entry, "").unwrap();
            for request in modes(&request) {
                let context = format!("test_mode {}", request.test_mode);
                let graph = loader::load_installed(request).unwrap();
                assert_eq!(standard_paths(&graph), ["core.rill"], "{context}");
                assert_pinned(&graph, (29124, 4937, 6), (12941, 1501, 3), &context);
            }
        },
    );
}

#[test]
fn a_tampered_pinned_source_is_refused_whatever_the_program_imports() {
    installed(
        "load_on_use::a_tampered_pinned_source_is_refused_whatever_the_program_imports",
        |request| {
            let standard = request
                .entry
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("lib/rill/std");
            fs::write(&request.entry, "").unwrap();
            let names = include_str!("../../../../tests/installed/typed/stdlib-sources.txt")
                .lines()
                .chain(
                    include_str!("../../../../tests/installed/typed/routine-sources.txt").lines(),
                );
            for name in names {
                let path = standard.join(name);
                let pinned = fs::read(&path).unwrap();
                fs::write(
                    &path,
                    [pinned.as_slice(), b"\nfunction other(): void {}\n"].concat(),
                )
                .unwrap();
                for request in modes(&request) {
                    let context = format!("{name} test_mode {}", request.test_mode);
                    let error = loader::load_installed(request)
                        .expect_err(&context)
                        .expect_finished(&context);
                    assert_eq!(
                        error.kind,
                        loader::FailureKind::InstallationUnavailable,
                        "{context}"
                    );
                    assert_eq!(
                        error.message, "installed source differs from toolchain pin",
                        "{context}"
                    );
                }
                fs::write(&path, pinned).unwrap();
            }
            loader::load_installed(request).unwrap();
        },
    );
}

#[test]
fn a_tampered_error_storage_is_refused_by_a_program_that_loads_no_error_rill() {
    installed(
        "load_on_use::a_tampered_error_storage_is_refused_by_a_program_that_loads_no_error_rill",
        |request| {
            let storage = request
                .entry
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join(concat!(
                    "lib/rill/runtime/",
                    env!("RILL_ANALYSIS_TARGET"),
                    "/error.rs"
                ));
            fs::write(&request.entry, "").unwrap();
            let pinned = fs::read(&storage).unwrap();
            fs::write(&storage, "// not the pinned implementation\n").unwrap();
            for request in modes(&request) {
                let context = format!("test_mode {}", request.test_mode);
                let error = loader::load_installed(request)
                    .expect_err(&context)
                    .expect_finished(&context);
                assert_eq!(
                    error.kind,
                    loader::FailureKind::InstallationUnavailable,
                    "{context}"
                );
                assert_eq!(
                    error.message, "installed error storage differs from toolchain pin",
                    "{context}"
                );
            }
            fs::write(&storage, pinned).unwrap();
            loader::load_installed(request).unwrap();
        },
    );
}

fn sets(test: &str, cases: &[(&str, &[&str])]) {
    installed(test, |request| {
        for (source, expected) in cases {
            fs::write(&request.entry, source).unwrap();
            for request in modes(&request) {
                let context = format!("{source:?} test_mode {}", request.test_mode);
                let graph = loader::load_installed(request).expect(&context);
                let mut expected = expected.to_vec();
                expected.sort_unstable();
                assert_eq!(standard_paths(&graph), expected, "{context}");
            }
        }
    });
}

#[test]
fn importing_option_loads_option_rill_and_nothing_it_does_not_need() {
    sets(
        "load_on_use::importing_option_loads_option_rill_and_nothing_it_does_not_need",
        &[
            (
                "import std::option::Option;\n",
                &["core.rill", "option.rill", "std.rill"],
            ),
            (
                "import std::{Option};\n",
                &["core.rill", "option.rill", "std.rill"],
            ),
            (
                "import std::option;\n",
                &["core.rill", "option.rill", "std.rill"],
            ),
        ],
    );
}

#[test]
fn a_named_import_loads_only_the_targets_it_names() {
    const CORE: &str = "core.rill";
    const STD: &str = "std.rill";
    sets(
        "load_on_use::a_named_import_loads_only_the_targets_it_names",
        &[
            ("", &[CORE]),
            ("import std::{copy, dispose};\n", &[CORE, STD]),
            (
                "import std::{List};\n",
                &[CORE, "collection.rill", "option.rill", STD],
            ),
            (
                "import std::{Result};\n",
                &[
                    CORE,
                    "error.rill",
                    "format.rill",
                    "option.rill",
                    "result.rill",
                    STD,
                ],
            ),
            (
                "import std::{Error};\n",
                &[
                    CORE,
                    "error.rill",
                    "format.rill",
                    "option.rill",
                    "result.rill",
                    STD,
                ],
            ),
            ("import std::log;\n", &[CORE, "output.rill", STD]),
            ("import std::panic;\n", &[CORE, "output.rill", STD]),
            ("import std::{log, panic};\n", &[CORE, "output.rill", STD]),
            ("import std::output::log;\n", &[CORE, "output.rill", STD]),
        ],
    );
}

#[test]
fn a_whole_facade_import_loads_every_re_export_target() {
    const CORE: &str = "core.rill";
    sets(
        "load_on_use::a_whole_facade_import_loads_every_re_export_target",
        &[(
            "import std;\n",
            &[
                CORE,
                "collection.rill",
                "error.rill",
                "format.rill",
                "option.rill",
                "output.rill",
                "result.rill",
                "std.rill",
            ],
        )],
    );
}

#[test]
fn each_compiler_need_loads_its_module_and_the_modules_it_depends_on() {
    const CORE: &str = "core.rill";
    sets(
        "load_on_use::each_compiler_need_loads_its_module_and_the_modules_it_depends_on",
        &[
            (
                "function f(): i32 { let a = g()?; return a; }\n",
                &[CORE, "option.rill"],
            ),
            (
                "function f(): i32 { let a = g() ? h(); return a; }\n",
                &[CORE, "option.rill"],
            ),
            (
                "function f(): i32 { let a = 1i32 |> g?; return a; }\n",
                &[CORE, "option.rill"],
            ),
            (
                "function f(): i32 { let a = [1i32]; return 1i32; }\n",
                &[CORE, "collection.rill", "option.rill"],
            ),
            (
                "function f(xs: i32): i32 { return xs[0u64]; }\n",
                &[CORE, "collection.rill", "option.rill"],
            ),
            (
                "function f(xs: i32): void { for (let x of xs) { } }\n",
                &[CORE, "collection.rill", "iter.rill", "option.rill"],
            ),
            (
                "function f(): string { return `${1i32}`; }\n",
                &[CORE, "format.rill"],
            ),
            (
                "import std::convert::into;\n",
                &[
                    CORE,
                    "bytes.rill",
                    "char.rill",
                    "collection.rill",
                    "compare.rill",
                    "convert.rill",
                    "error.rill",
                    "format.rill",
                    "number.rill",
                    "option.rill",
                    "result.rill",
                    "std.rill",
                    "string.rill",
                ],
            ),
        ],
    );
}

#[test]
fn a_program_that_loads_bytes_also_loads_string() {
    installed(
        "load_on_use::a_program_that_loads_bytes_also_loads_string",
        |request| {
            let mut loaded_bytes = 0;
            for source in [
                "import std::convert::into;\n",
                "import std::convert::tryInto;\n",
                "import std::bytes::Bytes;\n",
                "import std::{Result};\nimport std::bytes::Bytes;\n",
            ] {
                fs::write(&request.entry, source).unwrap();
                for request in modes(&request) {
                    let context = format!("{source:?} test_mode {}", request.test_mode);
                    let graph = loader::load_installed(request).expect(&context);
                    let paths = standard_paths(&graph);
                    if paths.contains(&"bytes.rill") {
                        loaded_bytes += 1;
                        assert!(paths.contains(&"string.rill"), "{context}: {paths:?}");
                    }
                }
            }
            assert!(loaded_bytes >= 2, "{loaded_bytes}");
        },
    );
}

#[test]
fn bytes_rill_imports_string_rill() {
    let source = include_str!("../../../../stdlib/bytes.rill");
    assert!(
        source
            .lines()
            .any(|line| line.starts_with("import std::string::")),
        "bytes.rill no longer imports std::string"
    );
}

#[test]
fn a_standard_module_that_nothing_uses_moves_no_pin() {
    const SOURCES: [&str; 3] = [
        "",
        "import std::log;\nlog(\"hello\");\n",
        "import std::option::Option;\nfunction keep(value: Option<i32>): Option<i32> { return value; }\n",
    ];
    installed(
        "load_on_use::a_standard_module_that_nothing_uses_moves_no_pin",
        |request| {
            let standard = request
                .entry
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("lib/rill/std");
            let measure = |request: &InstalledRequest| {
                let graph = loader::load_installed(request.clone()).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().expect("typed receipt");
                let report = analyze_ownership(&receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes");
                (
                    standard_paths(&graph)
                        .into_iter()
                        .map(str::to_owned)
                        .collect::<Vec<_>>(),
                    graph.declaration_count(),
                    typed.statistics(),
                    report.statistics(),
                )
            };
            let mut before = Vec::new();
            for source in SOURCES {
                fs::write(&request.entry, source).unwrap();
                for request in modes(&request) {
                    before.push(measure(&request));
                }
            }
            fs::write(
                standard.join("unused.rill"),
                "export function spare(): i32 { return 1i32; }\n",
            )
            .unwrap();
            let mut after = Vec::new();
            for source in SOURCES {
                fs::write(&request.entry, source).unwrap();
                for request in modes(&request) {
                    after.push(measure(&request));
                }
            }
            assert_eq!(after, before);
            fs::write(&request.entry, "import std::unused::spare;\n").unwrap();
            let graph = loader::load_installed(request).unwrap();
            assert!(standard_paths(&graph).contains(&"unused.rill"));
        },
    );
}

#[track_caller]
fn assert_absent_modules_stay_unloaded_at_pinned_costs(
    test: &str,
    prefix: &'static str,
    absent: &'static [&'static str],
    pinned: [(usize, usize, usize); 4],
) {
    installed(test, |request| {
        for name in ["ma", "mb", "mc"] {
            fs::write(
                request.entry.with_file_name(format!("{name}.rill")),
                format!("export function {name}(): i32 {{ return 1i32; }}\n"),
            )
            .unwrap();
        }
        for request in modes(&request) {
            for (count, typed) in pinned.into_iter().enumerate() {
                let context = format!("test_mode {} modules {count}", request.test_mode);
                let imports: String = ["ma", "mb", "mc"][..count]
                    .iter()
                    .map(|name| format!("import {name}::{name};\n"))
                    .collect();
                fs::write(&request.entry, format!("{prefix}{imports}")).unwrap();
                let graph = loader::load_installed(request.clone()).unwrap();
                let paths = standard_paths(&graph);
                for module in absent {
                    assert!(!paths.contains(module), "{module} {context}");
                }
                let report = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                assert_eq!(report.completion(), TypedCompletion::Checked, "{context}");
                crate::limit::assert_stats(&report, statistics(typed), &context);
                let report =
                    analyze_typed(&graph, limits(typed)).expect_finished("the typed run finishes");
                assert_eq!(report.completion(), TypedCompletion::Checked, "{context}");
                for short in shorts(typed) {
                    crate::limit::assert_typed_limit(&analyze_typed(&graph, limits(short)));
                }
            }
        }
    });
}

#[test]
fn optional_modules_the_program_does_not_import_stay_unloaded_at_pinned_typed_costs() {
    assert_absent_modules_stay_unloaded_at_pinned_costs(
        "load_on_use::optional_modules_the_program_does_not_import_stay_unloaded_at_pinned_typed_costs",
        "",
        &["output.rill", "string.rill", "format.rill", "compare.rill"],
        [
            (29124, 4937, 6),
            (29758, 5016, 6),
            (30784, 5095, 6),
            (31440, 5174, 6),
        ],
    );
}

#[test]
fn the_string_module_stays_unloaded_for_a_program_that_loads_result_at_pinned_typed_costs() {
    assert_absent_modules_stay_unloaded_at_pinned_costs(
        "load_on_use::the_string_module_stays_unloaded_for_a_program_that_loads_result_at_pinned_typed_costs",
        "import std::{Error};\n",
        &["output.rill", "string.rill", "compare.rill"],
        [
            (161519, 27063, 12),
            (163512, 27142, 12),
            (165321, 27221, 12),
            (167133, 27300, 12),
        ],
    );
}

#[test]
fn append_is_the_one_new_proved_root_and_sets_no_depth() {
    installed(
        "load_on_use::append_is_the_one_new_proved_root_and_sets_no_depth",
        |request| {
            fs::write(&request.entry, format!("{}\n", crate::IMPORTS)).unwrap();
            for request in modes(&request) {
                let context = format!("test_mode {}", request.test_mode);
                let graph = loader::load_installed(request).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().expect("typed receipt");
                let report = analyze_ownership(&receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes");
                let before = statistics((185093, 4091, 5));
                crate::limit::assert_graph_limit(&analyze_ownership(
                    &receipt,
                    limits((before.work, before.entries, before.max_depth)),
                ));
                crate::limit::assert_graph_limit(&analyze_ownership(
                    &receipt,
                    limits((before.work + 1856, before.entries + 158, 5)),
                ));
                crate::limit::assert_graph_limit(&analyze_ownership(
                    &receipt,
                    limits((before.work + 1856 + 2721, before.entries + 158 + 662, 5)),
                ));
                crate::limit::assert_stats(
                    &report,
                    statistics((
                        before.work + 1856 + 2721 + 361,
                        before.entries + 158 + 662 + 61,
                        5,
                    )),
                    &context,
                );
                assert_eq!(report.roots().len(), 167, "{context}");
                let string = graph
                    .modules()
                    .iter()
                    .find(|m| m.key.origin == Origin::Standard && m.key.path == "string.rill")
                    .unwrap();
                let append = string
                    .declarations
                    .iter()
                    .find(|d| d.name.as_deref() == Some("append"))
                    .unwrap();
                let root = report
                    .roots()
                    .iter()
                    .find(|r| matches!(r.owner(), BodyOwner::Declaration(id) if *id == append.id))
                    .unwrap();
                assert_eq!(root.completion(), Completion::Checked, "{context}");
                assert!(root.mir().is_some(), "{context}");
                let alone = lower_root(
                    &receipt,
                    string,
                    BodyOwner::Declaration(&append.id),
                    AnalysisLimits::default(),
                )
                .unwrap()
                .expect_finished("the root lowering finishes");
                assert!(alone.statistics().max_depth <= before.max_depth);
                super::roots::assert_limits(
                    &receipt,
                    string,
                    BodyOwner::Declaration(&append.id),
                    &alone,
                    (2220, 163, 5),
                );
            }
        },
    );
}

#[test]
fn get_and_first_are_the_new_proved_roots_and_set_no_depth() {
    installed(
        "load_on_use::get_and_first_are_the_new_proved_roots_and_set_no_depth",
        |request| {
            fs::write(&request.entry, format!("{}\n", crate::IMPORTS)).unwrap();
            for request in modes(&request) {
                let context = format!("test_mode {}", request.test_mode);
                let graph = loader::load_installed(request).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().expect("typed receipt");
                let report = analyze_ownership(&receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes");
                let before = statistics((186949, 4249, 5));
                crate::limit::assert_graph_limit(&analyze_ownership(
                    &receipt,
                    limits((before.work, before.entries, before.max_depth)),
                ));
                crate::limit::assert_graph_limit(&analyze_ownership(
                    &receipt,
                    limits((before.work + 2721, before.entries + 662, 5)),
                ));
                crate::limit::assert_stats(
                    &report,
                    statistics((before.work + 2721 + 361, before.entries + 662 + 61, 5)),
                    &context,
                );
                assert_eq!(report.roots().len(), 167, "{context}");
                let collection = graph
                    .modules()
                    .iter()
                    .find(|m| m.key.origin == Origin::Standard && m.key.path == "collection.rill")
                    .unwrap();
                let completions: Vec<_> = report
                    .roots()
                    .iter()
                    .filter(|root| {
                        root.site().module.path == "collection.rill"
                            && matches!(root.owner(), BodyOwner::Declaration(id)
                                if id.kind == DeclarationKind::Implementation)
                    })
                    .map(|root| {
                        let text = root.site().span.bytes();
                        let name = [
                            "implement<T> copy",
                            "implement<T> dispose",
                            "implement<T> get",
                            "implement<T> first",
                        ]
                        .into_iter()
                        .find(|prefix| text.starts_with(prefix.as_bytes()))
                        .unwrap();
                        let alone = lower_root(
                            &receipt,
                            collection,
                            root.owner(),
                            AnalysisLimits::default(),
                        )
                        .unwrap()
                        .expect_finished("the root lowering finishes");
                        assert!(alone.statistics().max_depth <= before.max_depth, "{name}");
                        (name, root.completion())
                    })
                    .collect();
                assert_eq!(
                    completions,
                    [
                        ("implement<T> copy", Completion::Incomplete),
                        ("implement<T> dispose", Completion::Incomplete),
                        ("implement<T> get", Completion::Checked),
                        ("implement<T> first", Completion::Checked),
                    ],
                    "{context}"
                );
            }
        },
    );
}

#[test]
fn a_missing_module_a_syntax_need_requires_is_incomplete_and_unnamed() {
    installed(
        "load_on_use::a_missing_module_a_syntax_need_requires_is_incomplete_and_unnamed",
        |request| {
            let std = request
                .entry
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("lib/rill/std");
            for (absent, source, present, reason) in [
                (
                    "collection.rill",
                    "function f(): i32 { let a = [1i32]; return 1i32; }\n",
                    ["collection.rill", "core.rill", "option.rill"].as_slice(),
                    ScalarUnsupported::CoreAdmission,
                ),
                (
                    "format.rill",
                    "function f(): string { return `${1i32}`; }\n",
                    ["core.rill", "format.rill"].as_slice(),
                    ScalarUnsupported::Formatting,
                ),
            ] {
                fs::write(&request.entry, source).unwrap();
                for request in modes(&request) {
                    let context = format!("{source:?} test_mode {}", request.test_mode);
                    let graph = loader::load_installed(request.clone()).expect(&context);
                    assert_eq!(standard_paths(&graph), present, "{context}");
                    let report = analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes");
                    assert_eq!(report.completion(), TypedCompletion::Checked, "{context}");

                    let hidden = std.join("hidden.rill");
                    fs::rename(std.join(absent), &hidden).unwrap();
                    let graph = loader::load_installed(request).expect(&context);
                    let paths = standard_paths(&graph);
                    assert!(!paths.contains(&absent), "{context}: {paths:?}");
                    let report = analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes");
                    assert_eq!(
                        report.completion(),
                        TypedCompletion::Incomplete,
                        "{context}"
                    );
                    assert!(report.core_blockers().is_empty(), "{context}");
                    assert!(report.bodies().findings().is_empty(), "{context}");
                    let obligations: Vec<_> = report
                        .bodies()
                        .obligations()
                        .iter()
                        .map(|o| (o.reason, o.site.span.bytes().escape_ascii().to_string()))
                        .collect();
                    assert_eq!(obligations.len(), 1, "{context}: {obligations:?}");
                    assert_eq!(obligations[0].0, reason, "{context}");
                    fs::rename(hidden, std.join(absent)).unwrap();
                }
            }

            fs::write(
                &request.entry,
                "import std::{Option};\nfunction f(x: Option<i32>): i32 { let a = x?; return 1i32; }\n",
            )
            .unwrap();
            let hidden = std.join("hidden.rill");
            fs::rename(std.join("option.rill"), hidden).unwrap();
            for request in modes(&request) {
                let context = format!("test_mode {}", request.test_mode);
                let error = loader::load_installed(request)
                    .unwrap_err()
                    .expect_finished("the load finishes within its budget");
                assert_eq!(error.kind, loader::FailureKind::SourceRejected, "{context}");
                assert_eq!(error.path, None, "{context}");
                assert!(!error.findings.is_empty(), "{context}: {error:?}");
                assert!(
                    error
                        .findings
                        .iter()
                        .all(|f| f.code == "R0400" && f.message == "import has no public target"),
                    "{context}: {error:?}"
                );
            }
        },
    );
}
