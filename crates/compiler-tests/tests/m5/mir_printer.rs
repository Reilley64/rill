use super::*;
use compiler::analysis::ownership::{GraphReport, RootReport, analyze_ownership, print_root};
use compiler::analysis::scalars::BodyOwner;
use compiler::loader::{self, DeclarationKind};

fn stage_fixture(request: &InstalledRequest, fixture: &str) {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/m5");
    let app = request.entry.parent().unwrap();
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

#[test]
fn a_checked_root_prints_its_verdict_blocks_and_slots() {
    installed(
        "mir_printer::a_checked_root_prints_its_verdict_blocks_and_slots",
        |request| {
            stage_fixture(&request, "baseline");
            let graph = loader::load_installed(request).unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let receipt = typed.receipt().expect("the program type-checks");
            let report = analyze_ownership(&receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            let root = root_named(&graph, &report, "checks.rill", "ready");
            let text = print_root(&graph, &report, root);
            assert_eq!(
                text,
                "\
checks.rill#Function:ready Checked
L1
  Initialize <true>
  Goto L1
  Export <true>
  Goto L1
  None
  Return
slot <true> : bool
enabled frame proved
  cancellation entry at checks.rill { return true; }
  entry delivery retains nothing
  entry delivery cleans nothing
selected call unresolved
forwarded call unresolved
replacement unresolved
"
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

fn print_retired_parent_error(request: InstalledRequest) -> (String, String) {
    let graph = loader::load_installed(request).unwrap();
    let typed =
        analyze_typed(&graph, AnalysisLimits::default()).expect_finished("the typed run finishes");
    let receipt = typed.receipt().expect("the program type-checks");
    let report = analyze_ownership(&receipt, AnalysisLimits::default())
        .expect_finished("the ownership run finishes");
    let root = root_named(&graph, &report, "main.rill", "retiredParentError");
    (format!("{root:?}"), print_root(&graph, &report, root))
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
                "import std::extra_probe::P;\nfunction take(p: &P): i32 { return 0i32; }\n",
            )
            .unwrap();
            fs::write(
                stdlib.join("extra_probe.rill"),
                "export type P = { x: i32 };\n",
            )
            .unwrap();
            let print_take = |request: InstalledRequest| -> (String, String) {
                let graph = loader::load_installed(request).unwrap();
                let typed = analyze_typed(&graph, AnalysisLimits::default())
                    .expect_finished("the typed run finishes");
                let receipt = typed.receipt().expect("the program type-checks");
                let report = analyze_ownership(&receipt, AnalysisLimits::default())
                    .expect_finished("the ownership run finishes");
                let root = root_named(&graph, &report, "main.rill", "take");
                (format!("{root:?}"), print_root(&graph, &report, root))
            };
            let (before_debug, before_text) = print_take(request.clone());
            let extra = stdlib.join("extra_probe.rill");
            let original = fs::read_to_string(&extra).unwrap();
            fs::write(&extra, format!("// one comment line\n{original}")).unwrap();
            let (after_debug, after_text) = print_take(request);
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
            let (_debug, text) = print_retired_parent_error(request.clone());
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
            let (_debug, second_text) = print_retired_parent_error(request);
            fs::remove_dir_all(&second).unwrap();
            assert_eq!(
                text, second_text,
                "the same text from two installs at different paths"
            );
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
        },
    );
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
                .collect();
            fixtures.sort();
            for fixture in fixtures {
                stage_fixture(&request, &fixture);
                assert_program_root_names(&request, &fixture);
            }
            fs::write(
                request.entry.clone(),
                "\
function ready(): bool { return true; }
expect ready();
expect ready();
",
            )
            .unwrap();
            assert_program_root_names(&request, "equal-expectations");
        },
    );
}

fn assert_program_root_names(request: &InstalledRequest, fixture: &str) {
    for test_mode in [false, true] {
        let mode = if test_mode { "test" } else { "normal" };
        let graph = loader::load_installed(InstalledRequest {
            test_mode,
            ..request.clone()
        })
        .unwrap();
        let typed = analyze_typed(&graph, AnalysisLimits::default())
            .expect_finished("the typed run finishes");
        let Some(receipt) = typed.receipt() else {
            continue;
        };
        let report = analyze_ownership(&receipt, AnalysisLimits::default())
            .expect_finished("the ownership run finishes");
        let mut headings: Vec<String> = Vec::new();
        for root in report.roots().iter().chain(report.active_disposers()) {
            let text = print_root(&graph, &report, root);
            let heading = heading_of(&text).to_string();
            assert!(
                !heading.contains('@'),
                "{fixture} {mode}: the name {} holds an offset",
                heading_of(&text)
            );
            assert!(
                !headings.contains(&heading),
                "{fixture} {mode}: two roots print the same name {}",
                heading_of(&text)
            );
            headings.push(heading);
        }
    }
}
