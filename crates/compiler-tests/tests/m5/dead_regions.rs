use super::output::programs;
use super::*;
use compiler::analysis::compilable::ProgramAnalysis;
use compiler::analysis::ownership::analyze_ownership;
use compiler::analysis::typed::TypedCompletion;

const IMPORT: &str = "import std::{log, panic};\n";
const MOVED_TWICE: &str = "let s = \"a\"; log(s); log(s);";

struct Case {
    name: &'static str,
    body: &'static str,
    region: &'static str,
}

const UNREACHED: [Case; 6] = [
    Case {
        name: "after a panic",
        body: "panic(\"boom\");\nlet s = \"a\"; log(s); log(s);\n",
        region: MOVED_TWICE,
    },
    Case {
        name: "after a panic in a scope",
        body: "{ panic(\"boom\"); let s = \"a\"; log(s); log(s); }\n",
        region: MOVED_TWICE,
    },
    Case {
        name: "after a return",
        body: "function f(): void { return; let s = \"a\"; log(s); log(s); }\nf();\n",
        region: MOVED_TWICE,
    },
    Case {
        name: "after a break",
        body: "let go = true;\nwhile (go) { break; let s = \"a\"; log(s); log(s); }\n",
        region: MOVED_TWICE,
    },
    Case {
        name: "after a continue",
        body: "let go = true;\nwhile (go) { continue; let s = \"a\"; log(s); log(s); }\n",
        region: MOVED_TWICE,
    },
    Case {
        name: "after branches that all return",
        body: "function f(c: bool): void {\n if (c) { return; } else { return; }\n let s = \"a\"; log(s); log(s);\n}\nf(true);\n",
        region: MOVED_TWICE,
    },
];

const REACHED: [(&str, &str); 4] = [
    (
        "before a panic",
        "let s = \"a\"; log(s); log(s);\npanic(\"boom\");\n",
    ),
    (
        "before a break",
        "let go = true;\nwhile (go) { let s = \"a\"; log(s); log(s); break; }\n",
    ),
    (
        "before a return",
        "function f(): void { let s = \"a\"; log(s); log(s); return; }\nf();\n",
    ),
    (
        "in a branch that can be taken",
        "let c = true;\nif (c) { let s = \"a\"; log(s); log(s); }\n",
    ),
];

fn application_roots<'a, 'g>(
    report: &'a compiler::analysis::ownership::GraphReport<'g>,
) -> impl Iterator<Item = &'a compiler::analysis::ownership::RootReport<'g>> {
    report.roots().iter().filter(|root| {
        root.site().module.origin == Origin::Application && root.site().module.path == "main.rill"
    })
}

#[test]
fn ownership_does_not_analyse_a_region_no_feasible_edge_reaches() {
    let sources: Vec<String> = UNREACHED
        .iter()
        .map(|case| format!("{IMPORT}{}", case.body))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "dead_regions::ownership_does_not_analyse_a_region_no_feasible_edge_reaches",
        &sources,
        |index, _, receipt| {
            let case = &UNREACHED[index];
            let source = sources[index];
            let start = source.find(case.region).unwrap();
            let end = start + case.region.len();
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            assert!(report.findings().is_empty(), "{}", case.name);
            let mut roots = 0;
            for root in application_roots(&report) {
                roots += 1;
                assert_eq!(root.completion(), Completion::Checked, "{}", case.name);
                let mir = root.mir().expect("the reachable code has MIR");
                for block in &mir.blocks {
                    let span = block.site.span;
                    assert!(
                        span.start() < start || end <= span.start(),
                        "{}: MIR at {:?}",
                        case.name,
                        String::from_utf8_lossy(span.bytes())
                    );
                }
            }
            assert!(roots >= 1, "{}", case.name);
        },
    );
}

#[test]
fn the_same_statements_on_a_path_that_runs_are_a_use_after_move() {
    let sources: Vec<String> = REACHED
        .iter()
        .map(|(_, body)| format!("{IMPORT}{body}"))
        .collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    programs(
        "dead_regions::the_same_statements_on_a_path_that_runs_are_a_use_after_move",
        &sources,
        |index, _, receipt| {
            let name = REACHED[index].0;
            let source = sources[index];
            let report = analyze_ownership(receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let [finding] = report.findings() else {
                panic!("{name}: expected one finding")
            };
            assert_eq!(finding.code(), "R0200", "{name}");
            let first = source.find("log(s)").unwrap() + "log(".len();
            let second = source.rfind("log(s)").unwrap() + "log(".len();
            assert_eq!(finding.site.span.bytes(), b"s", "{name}");
            assert_eq!(finding.site.span.start(), second, "{name}");
            assert_eq!(finding.related.span.bytes(), b"s", "{name}");
            assert_eq!(finding.related.span.start(), first, "{name}");
            assert!(
                application_roots(&report).any(|root| {
                    root.completion() == Completion::SourceRejected && root.mir().is_none()
                }),
                "{name}"
            );
        },
    );
}

fn assert_typed_findings(test: &str, source: &str, code: &str, site: &[u8]) {
    probe_report(test, source, |_, module, typed| {
        assert_eq!(
            typed.completion(),
            TypedCompletion::SourceRejected,
            "{test}"
        );
        assert!(typed.receipt().is_none(), "{test}");
        let located: Vec<_> = typed
            .bodies()
            .findings()
            .iter()
            .filter(|finding| finding.site.module == &module.key)
            .map(|finding| (finding.kind.code(), finding.site.span.bytes()))
            .collect();
        assert_eq!(located, [(code, site)], "{test}");
    });
}

#[test]
fn a_typed_error_in_a_region_no_edge_reaches_still_rejects() {
    assert_typed_findings(
        "dead_regions::a_typed_error_in_a_region_no_edge_reaches_still_rejects",
        &format!("{IMPORT}function f(): i32 {{ panic(\"boom\"); return true; }}\n"),
        "R0100",
        b"true",
    );
}

#[test]
fn a_typed_error_on_a_path_that_runs_rejects_the_same_way() {
    assert_typed_findings(
        "dead_regions::a_typed_error_on_a_path_that_runs_rejects_the_same_way",
        &format!("{IMPORT}function f(): i32 {{ log(\"a\"); return true; }}\n"),
        "R0100",
        b"true",
    );
}

const FALLIBLE: &str = "function check(): Result<bool, i32> { return Result.Ok(true); }\n";

fn assert_unused_result(test: &str, body: &str) {
    probe_report(test, &format!("{IMPORT}{FALLIBLE}{body}"), |_, _, typed| {
        assert_eq!(
            typed.completion(),
            TypedCompletion::SourceRejected,
            "{test}"
        );
        assert!(typed.receipt().is_none(), "{test}");
        let uses = typed.result_use().unwrap();
        let [discard] = uses.discards() else {
            panic!("{test}: expected one unacknowledged Result")
        };
        assert_eq!(discard.code(), "R0103", "{test}");
        assert_eq!(discard.discard.span.bytes(), b"check();", "{test}");
    });
}

#[test]
fn dead_code_after_a_panic_hides_no_unused_result() {
    assert_unused_result(
        "dead_regions::dead_code_after_a_panic_hides_no_unused_result",
        "panic(\"boom\");\ncheck();\n",
    );
}

#[test]
fn dead_code_after_a_return_hides_no_unused_result() {
    assert_unused_result(
        "dead_regions::dead_code_after_a_return_hides_no_unused_result",
        "function f(): void { return; check(); }\n",
    );
}

#[test]
fn dead_code_in_a_branch_that_cannot_be_taken_hides_no_unused_result() {
    assert_unused_result(
        "dead_regions::dead_code_in_a_branch_that_cannot_be_taken_hides_no_unused_result",
        "if (false) { check(); }\n",
    );
}

#[test]
fn dead_code_in_a_constant_dead_branch_hides_no_unused_result() {
    for body in [
        "if ((false)) { check(); }\n",
        "if (true) { log(\"a\"); } else { check(); }\n",
        "function f(): void { if (true) { return; } check(); }\n",
        "while (false) { check(); }\n",
    ] {
        assert_unused_result(
            "dead_regions::dead_code_in_a_constant_dead_branch_hides_no_unused_result",
            body,
        );
    }
}

#[test]
fn the_same_statement_on_a_path_that_runs_is_an_unused_result() {
    assert_unused_result(
        "dead_regions::the_same_statement_on_a_path_that_runs_is_an_unused_result",
        "check();\npanic(\"boom\");\n",
    );
}

const POINT: &str = "type Point = { x: i32; y: i32 };\n";

fn assert_typed_completion(test: &str, body: &str, expected: TypedCompletion) {
    probe_report(test, &format!("{IMPORT}{POINT}{body}"), |_, _, typed| {
        assert_eq!(typed.completion(), expected, "{test}");
        assert_eq!(
            typed.receipt().is_some(),
            expected == TypedCompletion::Checked
        );
    });
}

fn assert_typed_incomplete_at_its_blocker(test: &str, body: &str) {
    installed(test, |request| {
        fs::write(&request.entry, format!("{IMPORT}{POINT}{body}")).unwrap();
        for test_mode in [false, true] {
            let request = InstalledRequest {
                test_mode,
                ..request.clone()
            };
            let graph = loader::load_installed(request).unwrap();
            let limits = AnalysisLimits::default();
            let typed = analyze_typed(&graph, limits).expect_finished("the typed run finishes");
            assert_eq!(typed.completion(), TypedCompletion::Incomplete, "{test}");
            assert!(typed.receipt().is_none());
            let analysis = ProgramAnalysis::new(&graph, &typed, limits);
            let site =
                super::compilable::unsupported_site(&graph, &typed, analysis.compilability());
            assert_eq!(site.span.bytes(), b"point.x += 1i32;", "{test}");
        }
    });
}

fn shift(body: &str) -> String {
    format!("function shift(point: &mut Point): void {{ {body} }}\n")
}

#[test]
fn a_typed_control_without_the_unsupported_construct_is_checked() {
    assert_typed_completion(
        "dead_regions::a_typed_control_without_the_unsupported_construct_is_checked",
        &shift("return;"),
        TypedCompletion::Checked,
    );
}

#[test]
fn a_typed_unsupported_construct_on_a_path_that_runs_leaves_typed_incomplete() {
    assert_typed_incomplete_at_its_blocker(
        "dead_regions::a_typed_unsupported_construct_on_a_path_that_runs_leaves_typed_incomplete",
        &shift("point.x += 1i32; panic(\"boom\");"),
    );
}

#[test]
fn a_typed_unsupported_construct_after_a_panic_leaves_typed_incomplete() {
    assert_typed_incomplete_at_its_blocker(
        "dead_regions::a_typed_unsupported_construct_after_a_panic_leaves_typed_incomplete",
        &shift("panic(\"boom\"); point.x += 1i32;"),
    );
}

#[test]
fn a_typed_unsupported_construct_after_a_return_leaves_typed_incomplete() {
    assert_typed_incomplete_at_its_blocker(
        "dead_regions::a_typed_unsupported_construct_after_a_return_leaves_typed_incomplete",
        &shift("return; point.x += 1i32;"),
    );
}
