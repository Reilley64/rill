use super::*;
use compiler::analysis::ownership::{GraphReport, RootReport, analyze_ownership, print_root};
use compiler::analysis::scalars::BodyOwner;
use compiler::loader::{self, DeclarationKind};

pub(crate) fn stage_fixture(request: &InstalledRequest, fixture: &str) {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/m5");
    let app = request.entry.parent().unwrap();
    for stale in fs::read_dir(app).unwrap() {
        fs::remove_file(stale.unwrap().path()).unwrap();
    }
    for file in fs::read_dir(tests.join("legacy-caps").join(fixture)).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), app.join(file.file_name())).unwrap();
    }
}

fn root_named<'a, 'g>(
    graph: &'a loader::Graph,
    report: &'a GraphReport<'g>,
    module_path: &str,
    name: &str,
) -> &'a RootReport<'g> {
    report
        .roots()
        .iter()
        .find(|root| {
            root.site().module.path == module_path
                && match root.owner() {
                    BodyOwner::Startup => false,
                    BodyOwner::Declaration(id) => graph
                        .modules()
                        .iter()
                        .find(|m| m.key.path == module_path)
                        .and_then(|m| m.declarations.iter().find(|d| &d.id == id))
                        .is_some_and(|d| {
                            d.name.as_deref() == Some(name) && id.kind == DeclarationKind::Function
                        }),
                }
        })
        .expect("the named root exists")
}

fn print_all_roots(graph: &loader::Graph, report: &GraphReport<'_>) -> String {
    let mut text = String::new();
    for root in report.roots().iter().chain(report.active_disposers()) {
        text.push_str(&print_root(graph, report, root));
    }
    text
}

fn print_debug_all_roots(report: &GraphReport<'_>) -> String {
    report
        .roots()
        .iter()
        .chain(report.active_disposers())
        .map(|root| format!("{root:?}"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn analyze(
    request: InstalledRequest,
    check: impl FnOnce(&loader::Graph, &GraphReport<'_>),
) {
    let graph = loader::load_installed(request).unwrap();
    let typed =
        analyze_typed(&graph, AnalysisLimits::default()).expect_finished("the typed run finishes");
    let receipt = typed.receipt().expect("the program gave no receipt");
    let report = analyze_ownership(&receipt, AnalysisLimits::default())
        .expect_finished("the ownership run finishes");
    check(&graph, &report);
}

#[test]
fn a_checked_root_prints_its_verdict_blocks_and_slots() {
    installed(
        "mir_printer::a_checked_root_prints_its_verdict_blocks_and_slots",
        |request| {
            fs::write(
                request.entry.clone(),
                "\
function pick(flag: bool, left: i32, right: i32): i32 {
    if (flag) { return left; }
    return right;
}
export function ready(): bool { return true; }
",
            )
            .unwrap();
            analyze(request, |graph, report| {
                let pick = root_named(graph, report, "main.rill", "pick");
                assert_eq!(
                    print_root(graph, report, pick),
                    "\
main.rill#Function:pick Checked
L1 (entry)
  Copy from=flag into=None
  None
  BranchOn test=flag yes=L2 no=L3
L2
  Copy from=left into=<left>
  Goto L4
L3
  Copy from=right into=<right>
  Goto L5
L4
  Export <left>
  Goto L6
L5
  Export <right>
  Goto L6
L6
  Cleanup
    EndStorage right
    EndStorage left
    EndStorage flag
  None
  Return
slot flag : bool
slot left : i32
slot right : i32
slot <right> : i32
slot <left> : i32
enabled frame proved
  cancellation entry at main.rill { if(flag) { return left; } return right; }
  entry delivery retains nothing
  EndStorage right
  EndStorage left
  EndStorage flag
selected call unresolved
forwarded call unresolved
replacement unresolved
"
                );
                let ready = root_named(graph, report, "main.rill", "ready");
                assert_eq!(
                    print_root(graph, report, ready),
                    "\
main.rill#Function:ready Checked
L1 (entry)
  Initialize <true>
  Export <true>
  None
  Return
slot <true> : bool
enabled frame proved
  cancellation entry at main.rill { return true; }
  entry delivery retains nothing
  entry delivery cleans nothing
selected call unresolved
forwarded call unresolved
replacement unresolved
"
                );
            });
        },
    );
}

#[test]
fn a_comment_edit_to_the_standard_library_leaves_the_text_unchanged() {
    installed(
        "mir_printer::a_comment_edit_to_the_standard_library_leaves_the_text_unchanged",
        |request| {
            let app = request.entry.parent().unwrap();
            let stdlib = request
                .entry
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("lib/rill/std");
            fs::write(
                app.join("main.rill"),
                "import std::extra_probe::{P, helper};\nfunction take(p: &P): i32 { return helper(); }\n",
            )
            .unwrap();
            fs::write(
                stdlib.join("extra_probe.rill"),
                "\
// comment above
export type P = { x: i32 };
export function helper(): i32 {
    // comment inside
    return 7i32;
}
expect helper() == 7i32;
",
            )
            .unwrap();
            let load = |request: InstalledRequest| -> (String, String) {
                let mut pair = (String::new(), String::new());
                analyze(request, |graph, report| {
                    pair = (
                        print_debug_all_roots(report),
                        print_all_roots(graph, report),
                    );
                });
                pair
            };
            let (before_debug, before_text) = load(request.clone());
            let extra = stdlib.join("extra_probe.rill");
            let original = fs::read_to_string(&extra).unwrap();
            let edited = original
                .replace(
                    "export function helper(): i32 {\n",
                    "export function helper(): i32 {\n    // another comment\n",
                )
                .replace(
                    "expect helper() == 7i32;",
                    "expect /* one more comment */ helper() == 7i32;",
                );
            assert_ne!(original, edited, "the edit must change the file");
            fs::write(&extra, &edited).unwrap();
            let (after_debug, after_text) = load(request);
            assert_ne!(
                before_debug, after_debug,
                "the Debug text must move at this program so the test cannot pass vacuously"
            );
            assert_eq!(before_text, after_text);
        },
    );
}

#[test]
fn the_text_holds_nothing_that_depends_on_the_platform_or_the_checkout() {
    installed(
        "mir_printer::the_text_holds_nothing_that_depends_on_the_platform_or_the_checkout",
        |request| {
            stage_fixture(&request, "live-parent-err");
            let target = env!("RILL_ANALYSIS_TARGET");
            let install = request
                .entry
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .to_path_buf();
            let mut text = String::new();
            analyze(request.clone(), |graph, report| {
                text = print_all_roots(graph, report);
            });
            let canonical = fs::canonicalize(&install).unwrap();
            for (what, needle) in [
                ("an install path", install.display().to_string()),
                (
                    "the canonical install path",
                    canonical.display().to_string(),
                ),
                ("a pointer", "0x".to_string()),
                ("the target triple", target.to_string()),
            ] {
                assert!(
                    !text.contains(&needle),
                    "the text holds {what}: {}",
                    &text[text
                        .floor_char_boundary(text.find(&needle).unwrap_or(0).saturating_sub(80))
                        ..text.ceil_char_boundary(
                            (text.find(&needle).unwrap_or(0) + 80).min(text.len())
                        )]
                );
            }
            let second = std::env::temp_dir().join(format!(
                "rill-m5-second-install-{}-{}",
                std::process::id(),
                "mir_printer"
            ));
            fs::create_dir_all(&second).unwrap();
            copy_tree(&install, &second);
            let request = InstalledRequest {
                entry: second.join("app/main.rill"),
                ..request.clone()
            };
            let mut second_text = String::new();
            analyze(request, |graph, report| {
                second_text = print_all_roots(graph, report);
            });
            fs::remove_dir_all(&second).unwrap();
            assert_eq!(
                text, second_text,
                "the same text from two installs at different paths"
            );
        },
    );
}

fn copy_tree(from: &Path, to: &Path) {
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            fs::create_dir_all(&target).unwrap();
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

fn heading_of(text: &str) -> &str {
    text.lines().next().expect("the printer prints a heading")
}

#[test]
fn root_names_are_unique_and_hold_no_offset() {
    installed(
        "mir_printer::root_names_are_unique_and_hold_no_offset",
        |request| {
            let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/m5");
            let mut fixtures: Vec<String> = fs::read_dir(tests.join("legacy-caps"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| tests.join("legacy-caps").join(name).is_dir())
                .collect();
            fixtures.sort();
            let mut without_receipt = 0;
            for fixture in &fixtures {
                let published =
                    fs::read_to_string(tests.join("legacy-caps").join(format!("{fixture}.mir")))
                        .unwrap();
                if published == snapshots::NO_RECEIPT {
                    without_receipt += 1;
                }
                stage_fixture(&request, fixture);
                assert_program_root_names(&request, fixture);
            }
            assert_eq!(
                without_receipt, 11,
                "the programs whose snapshot file says no receipt"
            );
            fs::write(
                request.entry.clone(),
                "\
function ready(): bool { return true; }
expect ready();
expect ready();
",
            )
            .unwrap();
            for test_mode in [false, true] {
                let request = InstalledRequest {
                    test_mode,
                    ..request.clone()
                };
                analyze(request, |graph, report| {
                    assert_unique_root_names("equal-expectations", graph, report);
                });
            }
        },
    );
}

fn assert_program_root_names(request: &InstalledRequest, fixture: &str) {
    let published = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/m5/legacy-caps")
            .join(format!("{fixture}.mir")),
    )
    .unwrap();
    let no_receipt = published == snapshots::NO_RECEIPT;
    for test_mode in [false, true] {
        let graph = loader::load_installed(InstalledRequest {
            test_mode,
            ..request.clone()
        })
        .unwrap();
        let typed = analyze_typed(&graph, AnalysisLimits::default())
            .expect_finished("the typed run finishes");
        match typed.receipt() {
            None => assert!(
                no_receipt,
                "{fixture}: the program gave no receipt but its snapshot file holds roots"
            ),
            Some(receipt) => {
                assert!(
                    !no_receipt,
                    "{fixture}: the snapshot file says no receipt but the program gave one"
                );
                let report = analyze_ownership(&receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes");
                assert_unique_root_names(fixture, &graph, &report);
            }
        }
    }
}

fn assert_unique_root_names(fixture: &str, graph: &loader::Graph, report: &GraphReport<'_>) {
    let mut names: Vec<String> = Vec::new();
    for root in report.roots().iter().chain(report.active_disposers()) {
        let text = print_root(graph, report, root);
        let heading = heading_of(&text).to_string();
        let name = snapshots::root_name_of(&heading).to_string();
        assert!(
            !name.contains('@'),
            "{fixture}: the name {name} holds an offset"
        );
        assert!(
            !names.contains(&name),
            "{fixture}: two roots print the same name {name}"
        );
        names.push(name);
    }
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn check_join_sections(text: &str) -> usize {
    let lines: Vec<&str> = text.lines().collect();
    let mut checked = 0;
    for (index, line) in lines.iter().enumerate() {
        if !line.trim_start().starts_with("ScopedJoin ") {
            continue;
        }
        let depth = indent_of(line);
        let mut end = lines.len();
        let mut skip: Option<(usize, usize)> = None;
        for (offset, other) in lines.iter().enumerate().skip(index + 1) {
            if other.trim().is_empty() {
                continue;
            }
            let other_depth = indent_of(other);
            if other_depth <= depth {
                end = offset;
                break;
            }
            if skip.is_none() && other.trim_start().starts_with("ScopedJoin ") {
                let nested_depth = other_depth;
                for (inner, later) in lines.iter().enumerate().skip(offset + 1) {
                    if later.trim().is_empty() {
                        continue;
                    }
                    if indent_of(later) <= nested_depth {
                        skip = Some((offset, inner));
                        break;
                    }
                }
                if skip.is_none() {
                    skip = Some((offset, lines.len()));
                }
            }
        }
        let fixture = format!("{}:{}:", text.lines().next().unwrap_or("?"), index);
        let mut definitions: Vec<String> = Vec::new();
        let mut targets: Vec<String> = Vec::new();
        let mut current_wait: Option<(usize, String)> = None;
        for (offset, line) in lines
            .iter()
            .enumerate()
            .skip(index + 1)
            .take(end.saturating_sub(index + 1))
        {
            if skip.is_some_and(|(from, to)| offset >= from && offset < to) {
                continue;
            }
            let trimmed = line.trim_start();
            let depth = indent_of(line);
            if let Some(name) = trimmed.strip_prefix("wait ") {
                current_wait = Some((depth, name.to_string()));
                definitions.push(name.to_string());
            }
            if trimmed.ends_with(" stays") {
                assert!(
                    current_wait.as_ref().is_some_and(|(at, _)| depth > *at),
                    "{fixture} line {offset}: stays outside a wait state: {line}"
                );
            }
            if let Some(at) = trimmed.rfind("waiting ") {
                let target = trimmed[at + "waiting ".len()..].to_string();
                if let Some((_, name)) = current_wait.as_ref().filter(|(at, _)| depth > *at) {
                    assert_ne!(
                        target, *name,
                        "{fixture} line {offset}: a transition inside {name} waits for itself and must print stays: {line}"
                    );
                }
                targets.push(target);
            }
        }
        for (position, name) in definitions.iter().enumerate() {
            assert!(
                !definitions[position + 1..].contains(name),
                "{fixture} two wait states print the same name {name}"
            );
        }
        for target in &targets {
            assert!(
                definitions.contains(target),
                "{fixture} a transition waits for {target}, which has no wait line; waits are {definitions:?}"
            );
        }
        checked += 1;
    }
    checked
}

#[test]
fn join_wait_states_are_unique_and_each_has_a_wait_line() {
    installed(
        "mir_printer::join_wait_states_are_unique_and_each_has_a_wait_line",
        |request| {
            stage_fixture(&request, "grouped");
            analyze(request, |graph, report| {
                let mut checked = 0;
                for root in report.roots().iter().chain(report.active_disposers()) {
                    checked += check_join_sections(&print_root(graph, report, root));
                }
                assert!(checked > 0, "the fixture prints a join to check");
            });
        },
    );
}

#[test]
fn a_rejected_forwarded_call_names_its_call_and_callee() {
    installed(
        "mir_printer::a_rejected_forwarded_call_names_its_call_and_callee",
        |request| {
            stage_fixture(&request, "foreign-rc");
            analyze(request, |graph, report| {
                let mut found = false;
                for root in report.roots().iter().chain(report.active_disposers()) {
                    let text = print_root(graph, report, root);
                    if !text.starts_with("main.rill#Function:rejected ") {
                        continue;
                    }
                    found = true;
                    assert!(
                        text.contains(
                            "  forwarded call rejected via call at main.rill unsafeMiddle(enter) callee left.rill#Function:bad\n"
                        ),
                        "the rejected forwarded call names neither its call nor its callee:\n{text}"
                    );
                }
                assert!(found, "the rejected root exists");
            });
        },
    );
}

#[test]
fn a_deferred_checkpoint_tells_its_three_blocks_apart_without_debug_text() {
    installed(
        "mir_printer::a_deferred_checkpoint_tells_its_three_blocks_apart_without_debug_text",
        |request| {
            let cost = Path::new(env!("CARGO_MANIFEST_DIR")).join(
                "../../tests/cost/cancellation/installed-defers-delivery-through-replacement.rill",
            );
            fs::write(request.entry.clone(), fs::read_to_string(&cost).unwrap()).unwrap();
            analyze(request, |graph, report| {
                let mut found = false;
                for root in report.roots().iter().chain(report.active_disposers()) {
                    let text = print_root(graph, report, root);
                    for line in text.lines() {
                        let Some(rest) = line.split_once("deferred call=").map(|(_, r)| r) else {
                            continue;
                        };
                        found = true;
                        let (call, after_call) = rest
                            .split_once(" resume=")
                            .map_or((rest, ""), |(a, b)| (a, b));
                        let (resume, after_resume) = after_call
                            .split_once(" defer fields=")
                            .map_or((after_call, ""), |(a, b)| (a, b));
                        let (fields, _) = after_resume
                            .split_once(" operand=")
                            .map_or((after_resume, ""), |(a, b)| (a, b));
                        for (what, reference) in
                            [("call", call), ("resume", resume), ("defer fields", fields)]
                        {
                            assert!(
                                !reference.ends_with(" {") && !reference.ends_with('('),
                                "the deferred {what} reference holds Debug text: {line}"
                            );
                        }
                        assert_ne!(
                            call, resume,
                            "the deferred checkpoint tells its blocks apart: {line}"
                        );
                        assert_ne!(
                            call, fields,
                            "the deferred checkpoint tells its blocks apart: {line}"
                        );
                        assert_ne!(
                            resume, fields,
                            "the deferred checkpoint tells its blocks apart: {line}"
                        );
                    }
                }
                assert!(found, "the deferred checkpoint prints");
            });
        },
    );
}

#[test]
fn two_implementations_of_one_family_are_told_apart_by_their_headers() {
    installed(
        "mir_printer::two_implementations_of_one_family_are_told_apart_by_their_headers",
        |request| {
            let shared = "SharedNamePrefixLongerThanOneHundredTwentyCharacters".repeat(3);
            fs::write(
                request.entry.clone(),
                format!(
                    "import std::core::dispose;\ntype T{shared}First = {{ value: i32 }};\ntype T{shared}Second = {{ value: i32 }};\nimplement dispose(value: T{shared}First): void {{ }}\nimplement dispose(value: T{shared}Second): void {{ }}\n"
                ),
            )
            .unwrap();
            analyze(request, |graph, report| {
                let text = print_all_roots(graph, report);
                for tail in ["First", "Second"] {
                    let name = format!("Implementation:dispose(value: T{shared}{tail}): void");
                    assert!(
                        text.contains(&name),
                        "the implementation is named by its header as written: {name} not found"
                    );
                    assert!(
                        !text.contains(&format!("{name}#")),
                        "{name} carries an ordinal it does not need"
                    );
                }
            });
        },
    );
}

fn print_installed(request: InstalledRequest) -> String {
    let mut text = String::new();
    analyze(request, |graph, report| {
        text = print_all_roots(graph, report);
    });
    text
}

fn print_root_named(request: InstalledRequest, name: &str) -> String {
    let mut text = String::new();
    analyze(request, |graph, report| {
        let root = root_named(graph, report, "main.rill", name);
        text = print_root(graph, report, root);
    });
    text
}

#[test]
fn a_comment_only_edit_to_one_module_leaves_every_roots_text_unchanged() {
    installed(
        "mir_printer::a_comment_only_edit_to_one_module_leaves_every_roots_text_unchanged",
        |request| {
            let app = request.entry.parent().unwrap().to_path_buf();
            let helper = |comments: usize| {
                let mut text = String::new();
                for _ in 0..comments {
                    text.push_str("// a comment line\n");
                }
                text.push_str("export function store(slot: &mut &bool, input: &bool, enter: bool): void { while (enter) { continue; } *slot = input; }\n");
                text
            };
            fs::write(app.join("helper.rill"), helper(0)).unwrap();
            fs::write(
                request.entry.clone(),
                "\
import helper::store;
export function caller(enter: bool): void {
    let prior = true;
    let input = false;
    let mut slot = &prior;
    store(&mut slot, &input, enter);
}
",
            )
            .unwrap();
            let plain = print_installed(request.clone());
            fs::write(app.join("helper.rill"), helper(12)).unwrap();
            let commented = print_installed(request.clone());
            assert_eq!(
                plain, commented,
                "a comment-only edit changed the printed text"
            );
            assert!(
                plain.contains("of helper.rill#Function:store"),
                "a place of another function prints with that function's name: {plain}"
            );
        },
    );
}

#[test]
fn a_type_declaration_prints_with_its_module() {
    installed(
        "mir_printer::a_type_declaration_prints_with_its_module",
        |request| {
            let app = request.entry.parent().unwrap().to_path_buf();
            for module in ["a", "b"] {
                fs::write(
                    app.join(format!("{module}.rill")),
                    "export type Item = { value: i32 };\n",
                )
                .unwrap();
            }
            let mut roots = [String::new(), String::new()];
            for (index, module) in ["a", "b"].into_iter().enumerate() {
                fs::write(
                    request.entry.clone(),
                    format!(
                        "import {module}::Item;\nfunction pick(item: Item): i32 {{ return item.value; }}\n"
                    ),
                )
                .unwrap();
                roots[index] = print_root_named(request.clone(), "pick");
            }
            assert_ne!(
                roots[0], roots[1],
                "two programs that print alike at the base now differ"
            );
            assert!(roots[0].contains("a.rill#Record:Item"));
            assert!(roots[1].contains("b.rill#Record:Item"));
        },
    );
}

#[test]
fn a_long_source_text_stays_one_whole_line() {
    installed(
        "mir_printer::a_long_source_text_stays_one_whole_line",
        |request| {
            let mut texts = [String::new(), String::new()];
            for (index, tail) in ["AAAA", "BBBB"].into_iter().enumerate() {
                let literal = format!("{}{tail}", "a".repeat(120));
                fs::write(
                    request.entry.clone(),
                    format!("import std::log;\nfunction loud(): void {{ log(&\"{literal}\"); }}\n"),
                )
                .unwrap();
                texts[index] = print_installed(request.clone());
                assert!(
                    texts[index].contains(&literal),
                    "the source text is not cut at {tail}"
                );
            }
            assert_ne!(
                texts[0], texts[1],
                "two programs that print alike at the base now differ"
            );
        },
    );
}

#[test]
fn a_rejected_judgment_names_the_function_its_finding_is_in() {
    installed(
        "mir_printer::a_rejected_judgment_names_the_function_its_finding_is_in",
        |request| {
            stage_fixture(&request, "foreign-rc");
            let text = print_installed(request.clone());
            for judgment in [
                "enabled frame rejected finding R0202 in left.rill#Function:unsafeBody",
                "selected call rejected finding R0202 in left.rill#Function:unsafeBody",
                "forwarded call rejected finding R0202 in left.rill#Function:unsafeBody",
            ] {
                assert!(
                    text.contains(judgment),
                    "the rejected judgment names its function: {judgment}"
                );
            }
        },
    );
}

#[test]
fn a_rejected_root_without_mir_prints_the_findings_in_it() {
    installed(
        "mir_printer::a_rejected_root_without_mir_prints_the_findings_in_it",
        |request| {
            stage_fixture(&request, "competing");
            let text = print_installed(request.clone());
            assert!(
                text.contains("main.rill#Function:joined SourceRejected\nfinding R0201 site=main.rill &mut numbers related=main.rill &numbers\n"),
                "the rejected root prints the findings in it"
            );
        },
    );
}

#[test]
fn a_rejected_root_without_mir_names_what_rejects_it() {
    installed(
        "mir_printer::a_rejected_root_without_mir_names_what_rejects_it",
        |request| {
            stage_fixture(&request, "competing");
            let text = print_installed(request.clone());
            assert!(
                text.contains("main.rill#Function:joinedOrder SourceRejected\nrejected through main.rill#Function:joined\n"),
                "the rejected root names the dependency it is rejected through"
            );
            assert!(
                text.contains("main.rill#Expectation:expect joinedOrder(); SourceRejected\nrejected through main.rill#Function:joinedOrder\n"),
                "the expectation names the dependency it is rejected through"
            );
        },
    );
}

#[test]
fn a_printer_test_cannot_pass_on_a_program_that_gives_no_receipt() {
    installed(
        "mir_printer::a_printer_test_cannot_pass_on_a_program_that_gives_no_receipt",
        |request| {
            stage_fixture(&request, "erased-slot");
            let analyzed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                analyze(request, |_graph, _report| {})
            }));
            let Err(payload) = analyzed else {
                panic!("the printer analyze passed a program that gave no receipt");
            };
            let message = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or_default();
            assert!(
                message.contains("gave no receipt"),
                "the analyze stopped for another reason: {message}"
            );
        },
    );
}

#[test]
fn the_three_i32_comparisons_print_their_operands_and_result() {
    installed(
        "mir_printer::the_three_i32_comparisons_print_their_operands_and_result",
        |request| {
            fs::write(
                request.entry.clone(),
                "\
function le(a: i32, b: i32): bool { return a <= b; }
function gt(a: i32, b: i32): bool { return a > b; }
function ge(a: i32, b: i32): bool { return a >= b; }
",
            )
            .unwrap();
            let text = print_installed(request.clone());
            for line in [
                "LessEqI32 left=<a> right=<b> into=<a <= b>",
                "GreaterI32 left=<a> right=<b> into=<a > b>",
                "GreaterEqI32 left=<a> right=<b> into=<a >= b>",
            ] {
                assert!(text.contains(line), "the comparison prints as {line}");
            }
        },
    );
}

#[test]
fn a_prefix_ampersand_in_a_type_prints_tight() {
    installed(
        "mir_printer::a_prefix_ampersand_in_a_type_prints_tight",
        |request| {
            fs::write(
                request.entry.clone(),
                "\
function take(value: &&bool): void;
implement take(value: &&bool): void { }
",
            )
            .unwrap();
            let text = print_installed(request.clone());
            assert!(
                text.contains("take(value: &&bool)"),
                "the prefix && in a type prints tight: {text}"
            );
        },
    );
}

#[test]
fn a_rejected_active_disposer_prints_rejected_through_it() {
    installed(
        "mir_printer::a_rejected_active_disposer_prints_rejected_through_it",
        |request| {
            fs::write(
                request.entry.clone(),
                "\
import std::core::dispose as release;
type Twice = { manual: string; }
implement release(value: Twice): void { dispose(value.manual); dispose(value.manual); }
function twice(value: Twice): void { }
",
            )
            .unwrap();
            let text = print_root_named(request.clone(), "twice");
            assert!(
                text.contains("rejected through disposer"),
                "a rejected active disposer prints rejected through: {text}"
            );
        },
    );
}

#[test]
fn a_rejected_root_without_mir_prints_its_own_findings_and_what_rejects_it() {
    installed(
        "mir_printer::a_rejected_root_without_mir_prints_its_own_findings_and_what_rejects_it",
        |request| {
            fs::write(
                request.entry.clone(),
                "\
function broken(): &bool { let local = true; return &local; }
function unsafeBody(slot: &mut &bool, input: &bool, enter: bool): void {
    let flag = true;
    *slot = &flag;
    while (enter) { continue; }
    *slot = input;
    let x = broken();
}
function bad(enter: bool): void {
    let prior = false;
    let input = true;
    let mut slot = &prior;
    unsafeBody(&mut slot, &input, enter);
}
function outer(enter: bool): void { bad(enter); }
",
            )
            .unwrap();
            let text = print_installed(request.clone());
            assert!(
                text.contains("main.rill#Function:unsafeBody SourceRejected\nfinding R0202 site=main.rill * slot = &flag; related=main.rill &flag delivery=main.rill while(enter) { continue; }\nrejected through main.rill#Function:broken\nenabled frame rejected finding R0202 in main.rill#Function:unsafeBody\n"),
                "a rejected root prints its own findings and then what rejects it: {text}"
            );
        },
    );
}

#[test]
fn a_self_recursive_rejected_root_is_not_named_as_its_own_reason() {
    installed(
        "mir_printer::a_self_recursive_rejected_root_is_not_named_as_its_own_reason",
        |request| {
            fs::write(
                request.entry.clone(),
                "\
function c(): &bool { let local = true; return &local; }
function a(n: bool): bool { return b(n); }
function b(n: bool): bool { if (n) { return a(false); } let x = c(); return true; }
function self(n: bool): bool { if (n) { return self(false); } let x = c(); return true; }
function twoCalls(): bool { let x = c(); let y = c(); return a(true); }
",
            )
            .unwrap();
            let text = print_installed(request.clone());
            assert!(
                text.contains("main.rill#Function:self SourceRejected\nrejected through main.rill#Function:c\nenabled frame unresolved\n"),
                "the recursive root names its rejected callee and nothing else: {text}"
            );
            assert!(
                !text.contains("rejected through main.rill#Function:self"),
                "a rejected root is never named as its own reason: {text}"
            );
        },
    );
}

#[test]
fn a_finding_in_a_nested_function_belongs_to_the_innermost_function() {
    installed(
        "mir_printer::a_finding_in_a_nested_function_belongs_to_the_innermost_function",
        |request| {
            fs::write(
                request.entry.clone(),
                "\
function outer(enter: bool): &bool {
    function inner(flag: bool): &bool { let local = flag; return &local; }
    return inner(enter);
}
",
            )
            .unwrap();
            let text = print_installed(request.clone());
            assert!(
                text.contains("main.rill#Function:inner SourceRejected\nfinding R0202 site=main.rill return &local; related=main.rill local\nenabled frame unresolved\n"),
                "the finding of the nested function belongs to it: {text}"
            );
        },
    );
}

#[test]
fn a_nested_function_prints_its_places_under_its_own_heading() {
    installed(
        "mir_printer::a_nested_function_prints_its_places_under_its_own_heading",
        |request| {
            fs::write(
                request.entry.clone(),
                "\
function outer(enter: bool): bool {
    function inner(enter: bool): bool { let flag = enter; return flag; }
    let flag = inner(enter);
    return flag;
}
",
            )
            .unwrap();
            let text = print_root_named(request.clone(), "inner");
            assert_eq!(
                text,
                "\
main.rill#Function:inner Checked
L1 (entry)
  Copy from=enter into=flag
  Copy from=flag into=<flag>
  Export <flag>
  Cleanup
    EndStorage flag
  Cleanup
    EndStorage enter
  None
  Return
slot enter : bool
slot flag : bool
slot <flag> : bool
enabled frame proved
  cancellation entry at main.rill { let flag = enter; return flag; }
  entry delivery retains nothing
  EndStorage enter
selected call unresolved
forwarded call unresolved
replacement unresolved
"
            );
        },
    );
}

#[test]
fn a_startup_root_prints_only_findings_of_its_own_module() {
    installed(
        "mir_printer::a_startup_root_prints_only_findings_of_its_own_module",
        |request| {
            let app = request.entry.parent().unwrap().to_path_buf();
            fs::write(
                app.join("lib.rill"),
                "\
export function bad(): &bool { let local = true; return &local; }
export function viaBad(): bool { let x = bad(); return true; }
let text = \"a\";
let moved = text;
let again = text;
",
            )
            .unwrap();
            fs::write(
                request.entry.clone(),
                "\
import lib::viaBad;
let x = viaBad();
",
            )
            .unwrap();
            let text = print_installed(request.clone());
            assert!(
                text.contains("main.rill#Startup SourceRejected\nrejected through lib.rill#Function:viaBad\nenabled frame unresolved\n"),
                "the startup root prints only the findings of its own module: {text}"
            );
        },
    );
}

#[test]
fn a_rejected_root_names_only_a_rejected_dependency() {
    installed(
        "mir_printer::a_rejected_root_names_only_a_rejected_dependency",
        |request| {
            fs::write(
                request.entry.clone(),
                "\
function checked(): bool { return true; }
function broken(): &bool { let local = true; return &local; }
function caller(): void { let x = checked(); let y = broken(); }
",
            )
            .unwrap();
            let text = print_installed(request.clone());
            assert!(
                text.contains("main.rill#Function:caller SourceRejected\nrejected through main.rill#Function:broken\nenabled frame unresolved\n"),
                "only the rejected dependency is named: {text}"
            );
        },
    );
}
