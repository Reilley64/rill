use super::*;
use compiler::analysis::ownership::{GraphReport, RootReport, analyze_ownership, print_root};
use compiler::analysis::scalars::BodyOwner;
use compiler::loader::{self, DeclarationKind};

fn stage_fixture(request: &InstalledRequest, fixture: &str) {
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
                            d.name.as_deref() == Some(name)
                                && id.kind == DeclarationKind::Function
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

fn print_debug_all_roots(graph: &loader::Graph, report: &GraphReport<'_>) -> String {
    report
        .roots()
        .iter()
        .chain(report.active_disposers())
        .map(|root| format!("{root:?}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn analyze(request: InstalledRequest, check: impl FnOnce(&loader::Graph, &GraphReport<'_>)) {
    let graph = loader::load_installed(request).unwrap();
    let typed = analyze_typed(&graph, AnalysisLimits::default())
        .expect_finished("the typed run finishes");
    let Some(receipt) = typed.receipt() else {
        return;
    };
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
  cancellation entry at main.rill { if ( flag ) { return left ; } return right ; }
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
  cancellation entry at main.rill { return true ; }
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
                "import std::extra_probe::P;\nfunction take(p: &P): i32 { return 0i32; }\n",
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
",
            )
            .unwrap();
            let load = |request: InstalledRequest| -> (String, String) {
                let mut pair = (String::new(), String::new());
                analyze(request, |graph, report| {
                    pair = (
                        print_debug_all_roots(graph, report),
                        print_all_roots(graph, report),
                    );
                });
                pair
            };
            let (before_debug, before_text) = load(request.clone());
            let extra = stdlib.join("extra_probe.rill");
            let original = fs::read_to_string(&extra).unwrap();
            let edited = original.replace(
                "export function helper(): i32 {\n",
                "export function helper(): i32 {\n    // another comment\n",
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
            let install = request.entry.parent().unwrap().parent().unwrap().to_path_buf();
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
                    &text[text.floor_char_boundary(text.find(&needle).unwrap_or(0).saturating_sub(80))
                        ..text.ceil_char_boundary((text.find(&needle).unwrap_or(0) + 80).min(text.len()))]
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
            assert_eq!(text, second_text, "the same text from two installs at different paths");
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

fn root_name_of(heading: &str) -> &str {
    let heading = heading
        .rsplit_once(", blocked at ")
        .map_or(heading, |(name, _)| name);
    heading
        .rsplit_once(' ')
        .map_or(heading, |(name, word)| {
            if matches!(word, "Checked" | "SourceRejected" | "Incomplete") {
                name
            } else {
                heading
            }
        })
}

#[test]
fn root_names_are_unique_and_hold_no_offset() {
    installed("mir_printer::root_names_are_unique_and_hold_no_offset", |request| {
        let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/m5");
        let mut fixtures: Vec<String> = fs::read_dir(tests.join("legacy-caps"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        fixtures.sort();
        for fixture in &fixtures {
            stage_fixture(&request, fixture);
            assert_program_root_names(&request, fixture);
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
    });
}

fn assert_program_root_names(request: &InstalledRequest, fixture: &str) {
    for test_mode in [false, true] {
        let mode = if test_mode { "test" } else { "normal" };
        let mut names: Vec<String> = Vec::new();
        analyze(
            InstalledRequest {
                test_mode,
                ..request.clone()
            },
            |graph, report| {
        for root in report.roots().iter().chain(report.active_disposers()) {
            let text = print_root(graph, report, root);
            let heading = heading_of(&text).to_string();
            let name = root_name_of(&heading).to_string();
            assert!(
                !name.contains('@'),
                "{fixture} {mode}: the name {name} holds an offset"
            );
            assert!(
                !names.contains(&name),
                "{fixture} {mode}: two roots print the same name {name}"
            );
            names.push(name);
        }
            },
        );
    }
}
#[test]
fn probe_extra_roots() {
    installed("mir_printer::probe_extra_roots", |request| {
        let app = request.entry.parent().unwrap();
        let stdlib = request.entry.parent().unwrap().parent().unwrap().join("lib/rill/std");
        fs::write(app.join("main.rill"), "import std::extra_probe::P;\nfunction take(p: &P): i32 { return 0i32; }\n").unwrap();
        fs::write(stdlib.join("extra_probe.rill"), "// above\nexport type P = { x: i32 };\nexport function helper(): i32 {\n    // inside\n    return 7i32;\n}\n").unwrap();
        let out = PathBuf::from(std::env::var("FAULT_OUT").expect("FAULT_OUT"));
        analyze(request, |graph, report| {
            let mut text = String::new();
            for root in report.roots().iter().chain(report.active_disposers()) {
                text.push_str(&format!("ROOT {} debug-len={}\n", heading_of(&print_root(graph, report, root)), format!("{root:?}").len()));
            }
            fs::write(out, text).unwrap();
        });
    });
}
