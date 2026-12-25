use super::*;
use compiler::analysis::ownership::{GraphReport, analyze_ownership, print_finding, print_root};

const BLESS: &str = "RILL_BLESS_MIR";
const NO_RECEIPT: &str = "no MIR: typing did not finish clean\n";

#[test]
fn emitted_mir_matches_snapshot_files() {
    installed(
        "mir_snapshots::emitted_mir_matches_snapshot_files",
        |request| {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/m5/legacy-caps");
            let bless = snapshots::bless_decision(
                std::env::var_os(BLESS).as_deref(),
                std::env::var_os("CI").as_deref(),
            )
            .unwrap_or_else(|error| panic!("{error}"));
            let mut fixtures: Vec<String> = fs::read_dir(&dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| dir.join(name).is_dir())
                .collect();
            fixtures.sort();
            assert!(!fixtures.is_empty(), "legacy-caps holds no program");
            let app = request.entry.parent().unwrap();
            let mut failures: Vec<String> = Vec::new();
            for fixture in &fixtures {
                for stale in fs::read_dir(app).unwrap() {
                    fs::remove_file(stale.unwrap().path()).unwrap();
                }
                for file in fs::read_dir(dir.join(fixture)).unwrap() {
                    let file = file.unwrap();
                    fs::copy(file.path(), app.join(file.file_name())).unwrap();
                }
                let mut texts = [String::new(), String::new()];
                for (mode, test_mode) in texts.iter_mut().zip([false, true]) {
                    let graph = loader::load_installed(InstalledRequest {
                        test_mode,
                        ..request.clone()
                    })
                    .unwrap();
                    let typed = analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes");
                    *mode = match typed.receipt() {
                        None => NO_RECEIPT.to_string(),
                        Some(receipt) => {
                            let report = analyze_ownership(&receipt, AnalysisLimits::default())
                                .expect_finished("the ownership run finishes");
                            snapshot_text(&graph, &report)
                        }
                    };
                }
                failures.extend(snapshots::write_or_compare(
                    &dir, fixture, &texts[0], &texts[1], bless,
                ));
            }
            let orphans = snapshots::orphan_mir_files(&dir, &fixtures);
            if bless {
                for orphan in orphans {
                    let display = orphan.display().to_string();
                    fs::remove_file(&orphan).unwrap_or_else(|error| panic!("{display}: {error}"));
                }
            } else {
                for orphan in orphans {
                    failures.push(format!(
                        "{} is a snapshot file without a program",
                        orphan.display()
                    ));
                }
            }
            if !bless {
                for fixture in &fixtures {
                    for path in [
                        dir.join(format!("{fixture}.mir")),
                        dir.join(format!("{fixture}.normal.mir")),
                        dir.join(format!("{fixture}.test.mir")),
                    ] {
                        if let Ok(text) = fs::read_to_string(&path) {
                            failures.extend(snapshots::check_snapshot_headings(
                                &text,
                                &path.display().to_string(),
                            ));
                        }
                    }
                }
            }
            assert!(
                failures.is_empty(),
                "{} snapshot problems; if the emitted MIR was meant to change, regenerate with `{}`:\n{}",
                failures.len(),
                snapshots::BLESS_COMMAND,
                failures.join("\n")
            );
        },
    );
}

fn snapshot_text(graph: &loader::Graph, report: &GraphReport<'_>) -> String {
    let mut blocks: Vec<String> = Vec::new();
    for root in report.roots().iter().chain(report.active_disposers()) {
        if root.site().module.origin != Origin::Application {
            continue;
        }
        let text = print_root(graph, report, root);
        assert!(
            !text.contains("\n\n"),
            "a root's printed text holds a blank line"
        );
        blocks.push(text.trim_end_matches('\n').to_string());
    }
    blocks.push(format!("completion {:?}", report.completion()));
    let mut findings: Vec<String> = Vec::new();
    for finding in report.findings() {
        if finding.site.module.origin != Origin::Application {
            continue;
        }
        findings.push(print_finding(graph, report, finding));
    }
    let mut file = blocks.join("\n\n");
    if !findings.is_empty() {
        file.push('\n');
        file.push_str(&findings.join("\n"));
    }
    format!("{file}\n")
}
