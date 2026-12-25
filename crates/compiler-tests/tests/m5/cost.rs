use crate::pipeline::{self, ModeSummary, Outcome};
use compiler::analysis::Statistics;
use std::{fs, io::Write, path::Path};

fn dump_roots(rows: &mut Vec<String>, name: &str, summary: &ModeSummary) {
    let Outcome::Analysed {
        graph: Some(graph), ..
    } = &summary.outcome
    else {
        return;
    };
    let mode = if summary.test_mode { "test" } else { "run" };
    for root in &graph.roots {
        rows.push(format!(
            "{name}\t{mode}\t{}\t{}\t{}\t{}",
            root.module,
            root.owner,
            root.completion,
            root.blocked_at.as_deref().unwrap_or("-")
        ));
    }
}

pub(crate) fn rows(name: &str, summary: &ModeSummary) -> Vec<String> {
    let mode = if summary.test_mode { "test" } else { "run" };
    let mut out = match &summary.outcome {
        Outcome::LoadFailed { kind, code, .. } => vec![format!(
            "{name}\t{mode}\tload\t{}:{}\t-\t-\t-",
            kind,
            code.as_deref().unwrap_or("-")
        )],
        Outcome::Panicked(message) => vec![format!(
            "{name}\t{mode}\t-\tpanic: {}\t-\t-\t-",
            flatten(message)
        )],
        Outcome::Analysed {
            typed,
            typed_statistics,
            graph,
        } => {
            let mut out = vec![format!(
                "{name}\t{mode}\ttyped\t{typed}\t{}\t{}\t{}",
                typed_statistics.work, typed_statistics.entries, typed_statistics.max_depth
            )];
            if let Some(graph) = graph {
                out.push(format!(
                    "{name}\t{mode}\tgraph\t{}\t{}\t{}\t{}",
                    graph.completion,
                    graph.statistics.work,
                    graph.statistics.entries,
                    graph.statistics.max_depth
                ));
            }
            out
        }
    };
    for rule in &summary.rules {
        out.push(format!(
            "{name}\t{mode}\t{}\t{}\t{}\t{}\t{}",
            rule.analysis, rule.outcome, rule.work, rule.entries, rule.depth
        ));
    }
    out
}

fn flatten(text: &str) -> String {
    text.replace(['\n', '\r', '\t'], " ")
}

pub(crate) fn measure_list(
    request: &compiler::loader::InstalledRequest,
    list: &Path,
    out: &Path,
) -> Vec<String> {
    let text = fs::read_to_string(list).expect("the program list is readable");
    let app = request.entry.parent().unwrap();
    let mut file = fs::File::create(out).expect("the result file is writable");
    let mut unanswered = Vec::new();
    let mut root_rows: Vec<String> = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let fields: Vec<&str> = line.split('\t').collect();
        let (name, kind, path) = (fields[0], fields[1], fields[2]);
        let entry = fields.get(3).copied().unwrap_or("main.rill");
        writeln!(file, "STARTED\t{name}").unwrap();
        file.flush().unwrap();
        if std::env::var_os("RILL_GUARD_MEASURE")
            .is_some_and(|value| value != "1" && value != "stderr")
        {
            unsafe { std::env::set_var("RILL_GUARD_MEASURE_PROGRAM", name) };
        }
        let staged = match kind {
            "file" => fs::read_to_string(path).map_or_else(
                |error| {
                    Err(if error.kind() == std::io::ErrorKind::NotFound {
                        "missing file".to_owned()
                    } else {
                        format!("unreadable file: {error}")
                    })
                },
                |source| {
                    pipeline::replace_with_source(app, "main.rill", &source);
                    Ok("main.rill".to_owned())
                },
            ),
            "dir" => {
                let root = Path::new(path);
                if !root.is_dir() {
                    Err("missing directory".to_owned())
                } else {
                    pipeline::replace_directory(app, root);
                    if app.join(entry).is_file() {
                        Ok(entry.to_owned())
                    } else {
                        Err(format!("missing entry {entry}"))
                    }
                }
            }
            other => Err(format!("unknown program kind {other}")),
        };
        let entry = match staged {
            Ok(entry) => entry,
            Err(reason) => {
                writeln!(file, "{name}\t-\t-\t{reason}\t-\t-\t-").unwrap();
                file.flush().unwrap();
                unanswered.push(format!("{name}: {reason}"));
                continue;
            }
        };
        for summary in pipeline::summarize_with_rules(request, app, &entry) {
            for row in rows(name, &summary) {
                writeln!(file, "{row}").unwrap();
            }
            dump_roots(&mut root_rows, name, &summary);
        }
        file.flush().unwrap();
    }
    if let Some(path) = std::env::var_os("RILL_M5_COST_ROOTS")
        && !root_rows.is_empty()
    {
        let mut roots = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(Path::new(&path))
            .expect("the root file is writable");
        let mut blob = root_rows.join("\n");
        blob.push('\n');
        roots.write_all(blob.as_bytes()).unwrap();
        roots.flush().unwrap();
    }
    writeln!(file, "DONE").unwrap();
    file.flush().unwrap();
    unanswered
}

fn summary(outcome: Outcome) -> ModeSummary {
    ModeSummary {
        test_mode: false,
        outcome,
        rules: Vec::new(),
    }
}

fn statistics(work: usize, entries: usize, depth: usize) -> Statistics {
    Statistics {
        work,
        entries,
        max_depth: depth,
    }
}

fn graph(
    completion: &str,
    work: usize,
    entries: usize,
    depth: usize,
) -> crate::pipeline::GraphSummary {
    crate::pipeline::GraphSummary {
        completion: completion.to_owned(),
        roots: Vec::new(),
        findings: Vec::new(),
        statistics: statistics(work, entries, depth),
    }
}

fn line(row: &str) -> String {
    row.to_owned()
}

#[test]
fn a_load_refusal_is_one_row_with_its_code_and_no_figures() {
    let summary = summary(Outcome::LoadFailed {
        kind: "SourceRejected".to_owned(),
        code: Some("R0400".to_owned()),
        message: "import has no public target:nope".to_owned(),
        text: String::new(),
    });
    assert_eq!(
        rows("refused.rill", &summary),
        [line(
            "refused.rill\trun\tload\tSourceRejected:R0400\t-\t-\t-"
        )]
    );
}

#[test]
fn a_load_refusal_without_a_code_writes_a_dash() {
    let summary = summary(Outcome::LoadFailed {
        kind: "IoError".to_owned(),
        code: None,
        message: "the file is gone".to_owned(),
        text: String::new(),
    });
    assert_eq!(
        rows("refused.rill", &summary),
        [line("refused.rill\trun\tload\tIoError:-\t-\t-\t-")]
    );
}

#[test]
fn an_analysed_program_writes_a_typed_row_and_a_graph_row_when_it_has_a_receipt() {
    let summary = summary(Outcome::Analysed {
        typed: "Checked".to_owned(),
        typed_statistics: statistics(10, 7, 3),
        graph: Some(graph("Incomplete", 5, 4, 2)),
    });
    assert_eq!(
        rows("good.rill", &summary),
        [
            line("good.rill\trun\ttyped\tChecked\t10\t7\t3"),
            line("good.rill\trun\tgraph\tIncomplete\t5\t4\t2"),
        ]
    );
}

#[test]
fn a_typed_run_without_a_receipt_writes_no_graph_row() {
    let summary = summary(Outcome::Analysed {
        typed: "Incomplete".to_owned(),
        typed_statistics: statistics(10, 7, 3),
        graph: None,
    });
    assert_eq!(
        rows("good.rill", &summary),
        [line("good.rill\trun\ttyped\tIncomplete\t10\t7\t3")]
    );
}

#[test]
fn a_resource_limit_is_an_outcome_with_its_figures() {
    let summary = summary(Outcome::Analysed {
        typed: "ResourceLimit".to_owned(),
        typed_statistics: statistics(1_000_001, 7, 3),
        graph: None,
    });
    assert_eq!(
        rows("capped.rill", &summary),
        [line(
            "capped.rill\trun\ttyped\tResourceLimit\t1000001\t7\t3"
        )]
    );
}

#[test]
fn a_panic_is_a_no_answer_row() {
    let summary = summary(Outcome::Panicked("the harness broke".to_owned()));
    assert_eq!(
        rows("bad.rill", &summary),
        [line("bad.rill\trun\t-\tpanic: the harness broke\t-\t-\t-")]
    );
}

#[test]
fn a_panic_message_with_a_tab_or_a_newline_stays_one_row() {
    let summary = summary(Outcome::Panicked("first\tsecond\nthird\rfourth".to_owned()));
    assert_eq!(
        rows("bad.rill", &summary),
        [line(
            "bad.rill\trun\t-\tpanic: first second third fourth\t-\t-\t-"
        )]
    );
}

#[test]
fn the_mode_column_names_the_load_mode() {
    let mut summary = summary(Outcome::Panicked("x".to_owned()));
    summary.test_mode = true;
    assert_eq!(
        rows("p.rill", &summary),
        [line("p.rill\ttest\t-\tpanic: x\t-\t-\t-")]
    );
}

fn rule(
    analysis: &'static str,
    outcome: &str,
    work: usize,
    entries: usize,
    depth: usize,
) -> crate::pipeline::RuleSummary {
    crate::pipeline::RuleSummary {
        analysis,
        outcome: outcome.to_owned(),
        work,
        entries,
        depth,
    }
}

#[test]
fn an_analysed_program_writes_its_rule_rows_after_the_typed_and_graph_rows() {
    let mut summary = summary(Outcome::Analysed {
        typed: "Checked".to_owned(),
        typed_statistics: statistics(10, 7, 3),
        graph: Some(graph("Incomplete", 5, 4, 2)),
    });
    summary.rules = vec![
        rule("compilable", "Compilable", 15383, 360, 0),
        rule("testable", "Testable", 15671, 363, 0),
    ];
    assert_eq!(
        rows("good.rill", &summary),
        [
            line("good.rill\trun\ttyped\tChecked\t10\t7\t3"),
            line("good.rill\trun\tgraph\tIncomplete\t5\t4\t2"),
            line("good.rill\trun\tcompilable\tCompilable\t15383\t360\t0"),
            line("good.rill\trun\ttestable\tTestable\t15671\t363\t0"),
        ]
    );
}

#[test]
fn a_blocked_rule_row_in_test_mode_names_its_mode_and_blocker() {
    let mut summary = summary(Outcome::Analysed {
        typed: "Checked".to_owned(),
        typed_statistics: statistics(10, 7, 3),
        graph: Some(graph("Incomplete", 5, 4, 2)),
    });
    summary.test_mode = true;
    summary.rules = vec![rule("testable", "Incomplete", 13389, 322, 0)];
    assert_eq!(
        rows("good.rill", &summary),
        [
            line("good.rill\ttest\ttyped\tChecked\t10\t7\t3"),
            line("good.rill\ttest\tgraph\tIncomplete\t5\t4\t2"),
            line("good.rill\ttest\ttestable\tIncomplete\t13389\t322\t0"),
        ]
    );
}

#[test]
fn a_list_measures_every_program_and_reports_what_has_no_answer() {
    crate::installed(
        "cost::a_list_measures_every_program_and_reports_what_has_no_answer",
        |request| {
            let app = request.entry.parent().unwrap().to_path_buf();
            let work =
                std::env::temp_dir().join(format!("rill-cost-list-test-{}", std::process::id()));
            let _cleanup = DirGuard(&work);
            fs::create_dir_all(&work).unwrap();
            fs::create_dir(work.join("no-main")).unwrap();
            fs::write(work.join("no-main/notes.txt"), "not a program\n").unwrap();
            fs::write(
                work.join("good.rill"),
                "import std::log;\nlog(\"hello world\");\n",
            )
            .unwrap();
            fs::write(
                work.join("after.rill"),
                "import std::log;\nlog(\"again\");\n",
            )
            .unwrap();
            fs::write(work.join("refused.rill"), "import std::map;\n").unwrap();
            let list = work.join("list.tsv");
            fs::write(
            &list,
            format!(
                "no-main\tdir\t{}\tmain.rill\ngood.rill\tfile\t{}\nafter.rill\tfile\t{}\nrefused.rill\tfile\t{}\n",
                work.join("no-main").display(),
                work.join("good.rill").display(),
                work.join("after.rill").display(),
                work.join("refused.rill").display(),
            ),
        )
        .unwrap();
            let out = work.join("out.tsv");
            let unanswered = measure_list(&request, &list, &out);
            assert_eq!(
                unanswered,
                ["no-main: missing entry main.rill"],
                "{unanswered:?}"
            );
            let text = fs::read_to_string(&out).unwrap();
            let started: Vec<&str> = text
                .lines()
                .filter(|line| line.starts_with("STARTED\t"))
                .collect();
            assert_eq!(started.len(), 4, "{text}");
            for expected in [
                "no-main\t-\t-\tmissing entry main.rill\t-\t-\t-",
                "good.rill\trun\ttyped\tChecked\t",
                "good.rill\trun\tgraph\t",
                "good.rill\trun\tcompilable\t",
                "good.rill\trun\ttestable\t",
                "good.rill\ttest\ttyped\tChecked\t",
                "good.rill\ttest\tgraph\t",
                "good.rill\ttest\ttestable\t",
                "after.rill\trun\ttyped\tChecked\t",
                "refused.rill\trun\tload\tSourceRejected:R0400\t-\t-\t-",
            ] {
                assert!(text.contains(expected), "no {expected:?} in:\n{text}");
            }
            for forbidden in [
                "good.rill\ttest\tcompilable",
                "refused.rill\trun\tcompilable",
                "refused.rill\trun\ttestable",
                "refused.rill\ttest\ttestable",
            ] {
                assert!(
                    !text.contains(forbidden),
                    "unexpected {forbidden:?} in:\n{text}"
                );
            }
            assert!(text.ends_with("DONE\n"), "{text}");
            let app_files: Vec<String> = fs::read_dir(&app)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            assert!(app_files.contains(&"main.rill".to_owned()), "{app_files:?}");
        },
    );
}

#[test]
fn a_directory_program_is_staged_with_its_entry_and_measured() {
    crate::installed(
        "cost::a_directory_program_is_staged_with_its_entry_and_measured",
        |request| {
            let work =
                std::env::temp_dir().join(format!("rill-cost-dir-test-{}", std::process::id()));
            let _cleanup = DirGuard(&work);
            fs::create_dir_all(&work).unwrap();
            let prog = work.join("prog");
            fs::create_dir(&prog).unwrap();
            fs::write(
                prog.join("helper.rill"),
                "export function helper(): i32 { return 1i32; }\n",
            )
            .unwrap();
            fs::write(prog.join("other.rill"), "import helper::helper;\n").unwrap();
            let list = work.join("list.tsv");
            fs::write(
                &list,
                format!("prog\tdir\t{}\tother.rill\n", prog.display()),
            )
            .unwrap();
            let out = work.join("out.tsv");
            let unanswered = measure_list(&request, &list, &out);
            assert!(unanswered.is_empty(), "{unanswered:?}");
            let text = fs::read_to_string(&out).unwrap();
            for expected in [
                "prog\trun\ttyped\tChecked\t",
                "prog\ttest\ttyped\tChecked\t",
            ] {
                assert!(text.contains(expected), "no {expected:?} in:\n{text}");
            }
        },
    );
}

struct DirGuard<'a>(&'a Path);
impl Drop for DirGuard<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0);
    }
}

#[test]
#[ignore = "run through `mise run cost:measure`"]
fn cost_measure() {
    let list = std::env::var_os("RILL_M5_COST_LIST")
        .expect("RILL_M5_COST_LIST names the program list (an absolute path)");
    let out = std::env::var_os("RILL_M5_COST_OUT")
        .expect("RILL_M5_COST_OUT names the result file (an absolute path)");
    crate::installed("cost::cost_measure", |request| {
        let unanswered = measure_list(&request, Path::new(&list), Path::new(&out));
        assert!(
            unanswered.is_empty(),
            "programs with no answer:\n{}",
            unanswered.join("\n")
        );
    });
}
