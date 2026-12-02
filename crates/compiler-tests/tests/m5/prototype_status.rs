use crate::pipeline::{self, ModeSummary, Outcome};
use compiler::analysis::AnalysisLimits;
use compiler::analysis::ownership::Completion;
use compiler::analysis::typed::analyze_typed;
use compiler::loader;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const COMMITTED: &str = include_str!("prototype-status.tsv");
const SLICES: &str = include_str!("prototype-slices.tsv");
const HELLO_WORLD: &str = "import std::log;\n\nlog(\"hello world\");\n";
const STRING_APPEND: &str = include_str!("../../../../tests/prototypes/string-append.rill");
const STRING_APPEND_GROWTH: &str =
    include_str!("../../../../tests/prototypes/string-append-growth.rill");
const HEADER: &str = "# Prototype status: one row per program and installed load mode, regenerated through the public pipeline by prototype_status::committed_table_matches_the_pipeline (`mise run status:prototypes`).\n\
# Columns: program, mode (run, test), load (ok, or the first failure as kind:code:message:source text), typed (typed completion, - without one), then the application roots of the ownership graph by completion (checked counts roots with MIR; - without a receipt).\n\
# Then runs (ok when the acceptance test passes the program through the real rill binary on every platform, - otherwise; carried through from this file and held equal to the acceptance test's passing set by `mise run test:prototypes`) and slice (the slice or bucket from prototype-slices.tsv, with the missing feature for buckets D and E).\n\
program\tmode\tload\ttyped\tchecked\tincomplete\tsource_rejected\tresource_limit\truns\tslice\n";

struct Program {
    name: String,
    source: Source,
}

enum Source {
    Text(String),
    Directory { root: PathBuf, entry: String },
}

fn imports(text: &str, module: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start();
        let line = line.strip_prefix("export ").unwrap_or(line);
        line.strip_prefix("import ")
            .and_then(|rest| rest.trim_start().strip_prefix(module))
            .is_some_and(|rest| rest.starts_with([':', ';', ' ']))
    })
}

fn programs(prototypes: &Path) -> Vec<Program> {
    let mut found = Vec::new();
    for entry in fs::read_dir(prototypes).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        if path.is_dir() {
            let mut files: Vec<(String, String)> = fs::read_dir(&path)
                .unwrap()
                .map(|file| file.unwrap().file_name().into_string().unwrap())
                .filter(|file| file.ends_with(".rill"))
                .map(|file| {
                    let text = fs::read_to_string(path.join(&file)).unwrap();
                    (file, text)
                })
                .collect();
            files.sort();
            let mains: Vec<String> = files
                .iter()
                .filter(|(file, _)| {
                    let stem = file.trim_end_matches(".rill");
                    !files
                        .iter()
                        .any(|(other, text)| other != file && imports(text, stem))
                })
                .map(|(file, _)| file.clone())
                .collect();
            for main in mains {
                found.push(Program {
                    name: format!("prototypes/{name}/{main}"),
                    source: Source::Directory {
                        root: path.clone(),
                        entry: main,
                    },
                });
            }
        } else if name.ends_with(".rill") {
            found.push(Program {
                name: format!("prototypes/{name}"),
                source: Source::Text(fs::read_to_string(&path).unwrap()),
            });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    for (index, (name, text)) in [
        ("hello-world", HELLO_WORLD),
        ("string-append", STRING_APPEND),
        ("string-append-growth", STRING_APPEND_GROWTH),
    ]
    .into_iter()
    .enumerate()
    {
        found.insert(
            index,
            Program {
                name: name.into(),
                source: Source::Text(text.into()),
            },
        );
    }
    found
}

fn row(program: &str, summary: &ModeSummary) -> String {
    let mode = if summary.test_mode { "test" } else { "run" };
    let (load, typed, counts) = match &summary.outcome {
        Outcome::LoadFailed {
            kind,
            code,
            message,
            text,
        } => (
            format!(
                "{kind}:{}:{message}:{}",
                code.as_deref().unwrap_or("-"),
                text.chars().take(60).collect::<String>()
            ),
            "-".to_owned(),
            None,
        ),
        Outcome::Panicked(_) => ("panic".to_owned(), "-".to_owned(), None),
        Outcome::Analysed { typed, graph } => (
            "ok".to_owned(),
            typed.clone(),
            graph.as_ref().map(|graph| {
                let count = |completion: Completion| {
                    graph
                        .roots
                        .iter()
                        .filter(|root| root.completion == completion)
                        .count()
                };
                [
                    graph
                        .roots
                        .iter()
                        .filter(|root| root.completion == Completion::Checked && root.has_mir)
                        .count(),
                    count(Completion::Incomplete),
                    count(Completion::SourceRejected),
                    count(Completion::ResourceLimit),
                ]
            }),
        ),
    };
    let counts = counts.map_or_else(
        || ["-".to_owned(), "-".into(), "-".into(), "-".into()],
        |counts| counts.map(|count| count.to_string()),
    );
    format!("{program}\t{mode}\t{load}\t{typed}\t{}", counts.join("\t"))
}

fn data_rows(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines()
        .filter(|line| !line.starts_with('#') && !line.starts_with("program\t"))
        .map(|line| line.split('\t').collect())
}

fn complete(computed: &str, committed: &str, slices: &str) -> Result<String, String> {
    let mut mappings = BTreeMap::new();
    for fields in data_rows(slices) {
        let [program, slice, missing] = fields[..] else {
            return Err(format!(
                "a slice row is not program, slice, feature: {fields:?}"
            ));
        };
        mappings.insert(program, (slice, missing));
    }
    let mut carried = BTreeMap::new();
    let mut modes: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for fields in data_rows(committed) {
        let runs = fields.get(8).copied().unwrap_or("-");
        if !matches!(runs, "ok" | "-") {
            return Err(format!(
                "{} {}: runs reads {runs:?}, not ok or -",
                fields[0], fields[1]
            ));
        }
        carried.insert((fields[0], fields[1]), runs);
        modes.entry(fields[0]).or_default().insert(runs);
    }
    if let Some((program, _)) = modes.iter().find(|(_, runs)| runs.len() > 1) {
        return Err(format!(
            "{program} reads ok in one mode row but not the other"
        ));
    }
    let mut table = HEADER.to_owned();
    let mut placed = BTreeSet::new();
    for row in computed.lines() {
        let mut fields = row.split('\t');
        let (program, mode) = (fields.next().unwrap(), fields.next().unwrap());
        let (slice, missing) = mappings
            .get(program)
            .ok_or_else(|| format!("{program} has no row in prototype-slices.tsv"))?;
        placed.insert(program);
        let slice = if *missing == "-" {
            (*slice).to_owned()
        } else {
            format!("{slice}: {missing}")
        };
        let runs = carried.get(&(program, mode)).copied().unwrap_or("-");
        table += &format!("{row}\t{runs}\t{slice}\n");
    }
    if let Some(program) = mappings.keys().find(|program| !placed.contains(**program)) {
        return Err(format!(
            "prototype-slices.tsv maps {program}, which is no program of the table"
        ));
    }
    Ok(table)
}

#[test]
fn committed_table_matches_the_pipeline() {
    crate::installed(
        "prototype_status::committed_table_matches_the_pipeline",
        |request| {
            let app = request.entry.parent().unwrap().to_path_buf();
            let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let mut computed = String::new();
            for program in programs(&repo.join("prototypes")) {
                let entry = match &program.source {
                    Source::Text(source) => {
                        pipeline::replace_with_source(&app, "main.rill", source);
                        "main.rill"
                    }
                    Source::Directory { root, entry } => {
                        pipeline::replace_directory(&app, root);
                        entry
                    }
                };
                for summary in pipeline::summarize(&request, &app, entry) {
                    computed += &row(&program.name, &summary);
                    computed.push('\n');
                }
            }
            let table =
                complete(&computed, COMMITTED, SLICES).unwrap_or_else(|reason| panic!("{reason}"));
            if std::env::var_os("RILL_PROTOTYPE_STATUS_WRITE").is_some() {
                fs::write(
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/m5/prototype-status.tsv"),
                    &table,
                )
                .unwrap();
                return;
            }
            let changed: Vec<String> = COMMITTED
                .lines()
                .filter(|line| !table.lines().any(|now| now == *line))
                .map(|line| format!("- {line}"))
                .chain(
                    table
                        .lines()
                        .filter(|line| !COMMITTED.lines().any(|then| then == *line))
                        .map(|line| format!("+ {line}")),
                )
                .collect();
            assert!(
                changed.is_empty() && table == COMMITTED,
                "the committed prototype status differs; regenerate it with `mise run status:prototypes` and review the diff:\n{}",
                changed.join("\n")
            );
        },
    );
}

#[test]
fn rows_count_the_roots_by_completion() {
    crate::installed(
        "prototype_status::rows_count_the_roots_by_completion",
        |request| {
            let app = request.entry.parent().unwrap().to_path_buf();
            pipeline::replace_with_source(
                &app,
                "main.rill",
                r#"
                function moved(text: string): string {
                    let taken = text;
                    return taken;
                }
                function reused(flag: bool, text: string): string {
                    if (flag) { let taken = text; }
                    return text;
                }
                function called(): i32 { let f = () => 1i32; return f(); }
            "#,
            );
            let rows: Vec<String> = pipeline::summarize(&request, &app, "main.rill")
                .iter()
                .map(|summary| row("counted", summary))
                .collect();
            assert_eq!(
                rows,
                [
                    "counted\trun\tok\tChecked\t2\t1\t1\t0",
                    "counted\ttest\tok\tChecked\t2\t1\t1\t0"
                ]
            );
        },
    );
}

#[test]
fn protected_overlap_rejection_reports_r0500() {
    crate::installed(
        "prototype_status::protected_overlap_rejection_reports_r0500",
        |request| {
            let app = request.entry.parent().unwrap().to_path_buf();
            let source = fs::read_to_string(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../prototypes/21-diagnostics/rejections/protected-overlap.rill"),
            )
            .unwrap();
            pipeline::replace_with_source(&app, "main.rill", &source);
            let graph = loader::load_installed(request).expect("the rejection source loads");
            let typed = analyze_typed(&graph, AnalysisLimits::default());
            let codes: Vec<String> = typed
                .ownership_overlaps()
                .iter()
                .map(|overlap| overlap.code().to_string())
                .collect();
            assert_eq!(codes, ["R0500"]);
        },
    );
}

const LOADED: &str = "alpha\trun\tok\tChecked\t1\t0\t0\t0\nalpha\ttest\tok\tChecked\t1\t0\t0\t0\n";
const MAPPED: &str = "# header\nprogram\tslice\tmissing_feature\nalpha\t1\t-\n";

fn committed(runs: [&str; 2]) -> String {
    format!(
        "# header\nprogram\tmode\tload\nalpha\trun\tok\tChecked\t1\t0\t0\t0\t{}\t1\nalpha\ttest\tok\tChecked\t1\t0\t0\t0\t{}\t1\n",
        runs[0], runs[1]
    )
}

#[test]
fn the_runs_value_is_carried_through_and_the_slice_is_joined() {
    let table = complete(LOADED, &committed(["ok", "ok"]), MAPPED).unwrap();
    assert!(table.ends_with(
        "alpha\trun\tok\tChecked\t1\t0\t0\t0\tok\t1\nalpha\ttest\tok\tChecked\t1\t0\t0\t0\tok\t1\n"
    ));
    let table = complete(LOADED, "", MAPPED).unwrap();
    assert!(table.contains("\t0\t-\t1\n"));
}

#[test]
fn a_bucket_row_names_its_missing_feature() {
    let slices = "alpha\tD\tneeds an OS source\n";
    let table = complete(LOADED, "", slices).unwrap();
    assert!(table.ends_with("\t-\tD: needs an OS source\n"));
}

#[test]
fn a_program_without_a_slice_mapping_fails() {
    let error = complete(LOADED, "", "program\tslice\tmissing_feature\n").unwrap_err();
    assert_eq!(error, "alpha has no row in prototype-slices.tsv");
}

#[test]
fn a_slice_mapping_without_a_program_fails() {
    let slices = format!("{MAPPED}beta\t2\t-\n");
    let error = complete(LOADED, "", &slices).unwrap_err();
    assert_eq!(
        error,
        "prototype-slices.tsv maps beta, which is no program of the table"
    );
}

#[test]
fn a_runs_value_other_than_ok_or_dash_fails() {
    for value in ["yes", "OK", "", "ok "] {
        let error = complete(LOADED, &committed([value, value]), MAPPED).unwrap_err();
        assert_eq!(
            error,
            format!("alpha run: runs reads {value:?}, not ok or -")
        );
    }
}

#[test]
fn a_program_reading_ok_in_one_mode_row_only_fails() {
    let error = complete(LOADED, &committed(["ok", "-"]), MAPPED).unwrap_err();
    assert_eq!(error, "alpha reads ok in one mode row but not the other");
}
