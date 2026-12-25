use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const BLESS_COMMAND: &str = "RILL_BLESS_MIR=1 mise run test:m5 -- mir_snapshots";
pub(crate) const NO_RECEIPT: &str = "no MIR: typing did not finish clean\n";
const DIFF_CAP: usize = 240;
const DIFF_CELLS: u64 = 16_000_000;

pub(crate) fn bless_decision(
    bless: Option<&std::ffi::OsStr>,
    ci: Option<&std::ffi::OsStr>,
) -> Result<bool, String> {
    let Some(value) = bless else {
        return Ok(false);
    };
    if ci.is_some() {
        return Err("RILL_BLESS_MIR is set while CI is set; bless outside CI".to_string());
    }
    if value != std::ffi::OsStr::new("1") {
        return Err(format!(
            "RILL_BLESS_MIR must be 1 to bless, not {:?}",
            value.to_string_lossy()
        ));
    }
    Ok(true)
}

pub(crate) fn unified_diff(old_label: &str, new_label: &str, old: &str, new: &str) -> String {
    let old_lines: Vec<&str> = old.split_inclusive('\n').collect();
    let new_lines: Vec<&str> = new.split_inclusive('\n').collect();
    let mut prefix = 0;
    while prefix < old_lines.len().min(new_lines.len()) && old_lines[prefix] == new_lines[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_lines.len() - prefix
        && suffix < new_lines.len() - prefix
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let old_mid = &old_lines[prefix..old_lines.len() - suffix];
    let new_mid = &new_lines[prefix..new_lines.len() - suffix];

    enum Row<'a> {
        Same(&'a str),
        Old(&'a str),
        New(&'a str),
    }
    let rows: Vec<Row> = if (old_mid.len() as u64) * (new_mid.len() as u64) <= DIFF_CELLS {
        let n = old_mid.len();
        let m = new_mid.len();
        let mut dp = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                dp[i][j] = if old_mid[i] == new_mid[j] {
                    dp[i + 1][j + 1] + 1
                } else {
                    dp[i][j + 1].max(dp[i + 1][j])
                };
            }
        }
        let mut rows = Vec::new();
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if old_mid[i] == new_mid[j] {
                rows.push(Row::Same(old_mid[i]));
                i += 1;
                j += 1;
            } else if dp[i + 1][j] >= dp[i][j + 1] {
                rows.push(Row::Old(old_mid[i]));
                i += 1;
            } else {
                rows.push(Row::New(new_mid[j]));
                j += 1;
            }
        }
        while i < n {
            rows.push(Row::Old(old_mid[i]));
            i += 1;
        }
        while j < m {
            rows.push(Row::New(new_mid[j]));
            j += 1;
        }
        rows
    } else {
        old_mid
            .iter()
            .map(|line| Row::Old(line))
            .chain(new_mid.iter().map(|line| Row::New(line)))
            .collect()
    };

    let mut numbered: Vec<(char, &str, usize, usize)> = Vec::new();
    let lead = prefix.saturating_sub(3);
    let trail_start = old_lines.len() - suffix;
    let trail_end = (trail_start + 3).min(old_lines.len());
    let (mut old_no, mut new_no) = (lead, lead);
    for line in &old_lines[lead..prefix] {
        numbered.push((' ', line, old_no, new_no));
        old_no += 1;
        new_no += 1;
    }
    for row in &rows {
        match row {
            Row::Same(line) => {
                numbered.push((' ', line, old_no, new_no));
                old_no += 1;
                new_no += 1;
            }
            Row::Old(line) => {
                numbered.push(('-', line, old_no, new_no));
                old_no += 1;
            }
            Row::New(line) => {
                numbered.push(('+', line, old_no, new_no));
                new_no += 1;
            }
        }
    }
    for line in &old_lines[trail_start..trail_end] {
        numbered.push((' ', line, old_no, new_no));
        old_no += 1;
        new_no += 1;
    }
    let mut out = String::new();
    out.push_str(&format!("--- {old_label}\n+++ {new_label}\n"));
    let mut cursor = 0;
    let mut index = 0;
    while index < numbered.len() {
        if numbered[index].0 == ' ' {
            index += 1;
            continue;
        }
        let start = index.saturating_sub(3).max(cursor);
        let mut end = index;
        let mut last_change: Option<usize> = None;
        while end < numbered.len() {
            if numbered[end].0 != ' ' {
                last_change = Some(end);
                end += 1;
            } else if last_change.is_some_and(|at| end - at <= 3) {
                end += 1;
            } else {
                break;
            }
        }
        cursor = end;
        let hunk = &numbered[start..end];
        let old_count = hunk
            .iter()
            .filter(|(kind, ..)| *kind == ' ' || *kind == '-')
            .count();
        let new_count = hunk
            .iter()
            .filter(|(kind, ..)| *kind == ' ' || *kind == '+')
            .count();
        let old_start = if old_count > 0 {
            hunk.iter()
                .find(|(kind, ..)| *kind == ' ' || *kind == '-')
                .unwrap()
                .2
                + 1
        } else {
            hunk[0].2
        };
        let new_start = if new_count > 0 {
            hunk.iter()
                .find(|(kind, ..)| *kind == ' ' || *kind == '+')
                .unwrap()
                .3
                + 1
        } else {
            hunk[0].3
        };
        out.push_str(&format!(
            "@@ -{old_start},{old_count} +{new_start},{new_count} @@\n"
        ));
        for (kind, line, ..) in hunk {
            out.push(*kind);
            out.push_str(line);
            if !line.ends_with('\n') {
                out.push('\n');
                out.push_str("\\ No newline at end of file\n");
            }
        }
        index = end;
    }
    let total = out.lines().count();
    if total > DIFF_CAP {
        let kept: String = out
            .lines()
            .take(DIFF_CAP)
            .map(|line| format!("{line}\n"))
            .collect();
        out = format!(
            "{kept}... {} more diff lines left out ...\n",
            total - DIFF_CAP
        );
    }
    out
}

pub(crate) fn write_or_compare(
    dir: &Path,
    name: &str,
    normal: &str,
    test: &str,
    bless: bool,
) -> Vec<String> {
    let single = dir.join(format!("{name}.mir"));
    let split = [
        dir.join(format!("{name}.normal.mir")),
        dir.join(format!("{name}.test.mir")),
    ];
    let agree = normal == test;
    let wanted: Vec<(std::path::PathBuf, String)> = if agree {
        vec![(single.clone(), normal.to_string())]
    } else {
        vec![
            (split[0].clone(), normal.to_string()),
            (split[1].clone(), test.to_string()),
        ]
    };
    if bless {
        for (path, text) in &wanted {
            fs::write(path, text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        }
        for path in [single.clone(), split[0].clone(), split[1].clone()] {
            if !wanted.iter().any(|(want, _)| *want == path) && path.exists() {
                fs::remove_file(&path)
                    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            }
        }
        return Vec::new();
    }
    let mut failures = Vec::new();
    let single_exists = single.exists();
    let split_exists = split.iter().any(|path| path.exists());
    if single_exists && split_exists {
        failures.push(format!(
            "{name}: both the single and the split snapshot form exist"
        ));
    }
    if !agree && single_exists && !split_exists {
        let published = fs::read_to_string(&single)
            .unwrap_or_else(|error| panic!("{}: {error}", single.display()));
        let mut differ = false;
        for (word, text) in [("normal", normal), ("test", test)] {
            if text != published {
                differ = true;
                failures.push(format!(
                    "{} differs from the emitted text for {word} mode:\n{}regenerate with `{BLESS_COMMAND}`",
                    single.display(),
                    unified_diff(
                        &format!("{} (published)", single.display()),
                        &format!("{} (emitted {word} mode)", single.display()),
                        &published,
                        text
                    )
                ));
            }
        }
        if differ {
            failures.push(format!(
                "{name}: the two modes now differ; a bless writes {} and {} and removes {}",
                split[0].display(),
                split[1].display(),
                single.display()
            ));
        }
        return failures;
    }
    for (path, want) in &wanted {
        match fs::read_to_string(path) {
            Ok(text) if text == *want => {}
            Ok(text) => failures.push(format!(
                "{} differs from the emitted text:\n{}regenerate with `{BLESS_COMMAND}`",
                path.display(),
                unified_diff(
                    &format!("{} (published)", path.display()),
                    &format!("{} (emitted)", path.display()),
                    &text,
                    want
                )
            )),
            Err(_) => failures.push(format!("{} is missing", path.display())),
        }
    }
    failures
}

pub(crate) fn orphan_mir_files(dir: &Path, programs: &[String]) -> Vec<PathBuf> {
    let mut orphans = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return orphans;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(file) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !file.ends_with(".mir") {
            continue;
        }
        let belongs = programs.iter().any(|program| {
            file == format!("{program}.mir")
                || file == format!("{program}.normal.mir")
                || file == format!("{program}.test.mir")
        });
        if !belongs {
            orphans.push(path);
        }
    }
    orphans.sort();
    orphans
}

pub(crate) fn check_snapshot_headings(text: &str, context: &str) -> Vec<String> {
    let mut failures = Vec::new();
    let mut headings: Vec<&str> = Vec::new();
    for block in text.split("\n\n") {
        let Some(first) = block.lines().next().filter(|line| !line.is_empty()) else {
            continue;
        };
        if first.starts_with("completion ")
            || first.starts_with("finding ")
            || first.starts_with("no MIR: ")
        {
            continue;
        }
        headings.push(first);
    }
    for (position, heading) in headings.iter().enumerate() {
        let name = root_name_of(heading);
        if let Some(duplicate) = headings[position + 1..]
            .iter()
            .find(|other| root_name_of(other) == name)
        {
            failures.push(format!(
                "{context}: two snapshot headings print the same name {duplicate:?}"
            ));
        }
        if heading.contains('@') {
            failures.push(format!(
                "{context}: the snapshot heading {heading:?} holds an offset"
            ));
        }
    }
    failures
}

pub(crate) fn root_name_of(heading: &str) -> &str {
    let heading = heading
        .rsplit_once(", blocked at ")
        .map_or(heading, |(name, _)| name);
    let heading = match heading.rfind(" (") {
        Some(at) if heading.ends_with(')') => &heading[..at],
        _ => heading,
    };
    heading.rsplit_once(' ').map_or(heading, |(name, word)| {
        if matches!(word, "Checked" | "SourceRejected" | "Incomplete") {
            name
        } else {
            heading
        }
    })
}

fn temp_case(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rill-snapshots-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

struct CaseDir(PathBuf);
impl std::ops::Deref for CaseDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}
impl Drop for CaseDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_diff_shows_context_and_marks_changes() {
    let old = "a\nb\nc\nd\ne\nf\ng\n";
    let new = "a\nb\nc\nX\ne\nf\ng\n";
    let diff = unified_diff("old", "new", old, new);
    assert!(diff.contains("@@"), "the diff has no hunk header:\n{diff}");
    assert!(
        diff.contains("-d\n"),
        "the diff drops the removed line:\n{diff}"
    );
    assert!(
        diff.contains("+X\n"),
        "the diff drops the added line:\n{diff}"
    );
    assert!(diff.contains(" c\n"), "the diff keeps context:\n{diff}");
    assert!(
        diff.contains("e\n"),
        "the diff keeps trailing context:\n{diff}"
    );
}

#[test]
fn the_diff_caps_a_large_change_and_counts_omitted() {
    let old: String = (0..2000).map(|i| format!("line {i}\n")).collect();
    let new: String = (0..2000).map(|i| format!("changed {i}\n")).collect();
    let diff = unified_diff("old", "new", &old, &new);
    let lines = diff.lines().count();
    assert!(
        lines <= DIFF_CAP + 1,
        "the diff prints {lines} lines, over the cap"
    );
    assert!(
        diff.contains("left out"),
        "the capped diff does not say how many lines were left out:\n{}",
        &diff[diff.len().saturating_sub(200)..]
    );
}

#[test]
fn the_diff_shows_a_missing_final_newline() {
    let diff = unified_diff("old", "new", "a\nb\n", "a\nb");
    assert!(
        diff.contains("\\ No newline at end of file"),
        "a missing final newline shows no marker:\n{diff}"
    );
}

#[test]
fn the_diff_keeps_two_far_apart_changes_separate() {
    let base: Vec<String> = (0..1500).map(|i| format!("line {i}")).collect();
    let mut old = base.clone();
    let mut new = base;
    old[5] = "line 5 changed".to_string();
    old[1495] = "line 1495 changed".to_string();
    new[5] = "line 5 changed here".to_string();
    new[1495] = "line 1495 changed here".to_string();
    let old_text = format!("{}\n", old.join("\n"));
    let new_text = format!("{}\n", new.join("\n"));
    let diff = unified_diff("old", "new", &old_text, &new_text);
    let removals = diff
        .lines()
        .filter(|line| line.starts_with('-') && !line.starts_with("---"))
        .count();
    let additions = diff
        .lines()
        .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
        .count();
    let hunks = diff.lines().filter(|line| line.starts_with("@@")).count();
    assert_eq!(removals, 2, "the diff shows {removals} removals:\n{diff}");
    assert_eq!(
        additions, 2,
        "the diff shows {additions} additions:\n{diff}"
    );
    assert_eq!(hunks, 2, "the diff shows {hunks} hunks:\n{diff}");
    assert!(!diff.contains("left out"), "the diff omits lines:\n{diff}");
}

#[test]
fn compare_passes_when_the_files_match() {
    let dir = CaseDir(temp_case("match"));
    fs::write(dir.join("prog.mir"), "text\n").unwrap();
    let failures = write_or_compare(&dir, "prog", "text\n", "text\n", false);
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn compare_fails_on_a_changed_line_with_a_diff() {
    let dir = CaseDir(temp_case("changed"));
    fs::write(dir.join("prog.mir"), "a\nb\nc\n").unwrap();
    let failures = write_or_compare(&dir, "prog", "a\nb\nX\n", "a\nb\nX\n", false);
    assert_eq!(failures.len(), 1, "{failures:?}");
    let failure = &failures[0];
    assert!(failure.contains("prog.mir"), "{failure}");
    assert!(
        failure.contains("-c\n") && failure.contains("+X\n"),
        "{failure}"
    );
    assert!(failure.contains(BLESS_COMMAND), "{failure}");
}

#[test]
fn compare_fails_on_a_missing_file() {
    let dir = CaseDir(temp_case("missing"));
    let failures = write_or_compare(&dir, "prog", "text\n", "text\n", false);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("prog.mir"), "{}", failures[0]);
}

#[test]
fn compare_diffs_each_mode_against_a_stale_single_file_when_the_modes_differ() {
    let dir = CaseDir(temp_case("stale-single-differ"));
    fs::write(dir.join("prog.mir"), "a\nb\n").unwrap();
    let failures = write_or_compare(&dir, "prog", "a\nb\n", "a\nX\n", false);
    assert!(!failures.is_empty(), "the stale single passed the compare");
    let joined = failures.join("\n");
    assert!(joined.contains("test mode"), "{joined}");
    assert!(
        joined.contains("-b\n") && joined.contains("+X\n"),
        "{joined}"
    );
    assert!(
        joined.contains("prog.normal.mir") && joined.contains("prog.test.mir"),
        "{joined}"
    );
}

#[test]
fn compare_fails_when_both_forms_are_present() {
    let dir = CaseDir(temp_case("both"));
    fs::write(dir.join("prog.mir"), "text\n").unwrap();
    fs::write(dir.join("prog.normal.mir"), "text\n").unwrap();
    fs::write(dir.join("prog.test.mir"), "text\n").unwrap();
    let failures = write_or_compare(&dir, "prog", "text\n", "text\n", false);
    assert!(
        !failures.is_empty(),
        "both forms present and the compare passed"
    );
}

#[test]
fn bless_writes_the_split_when_the_modes_differ() {
    let dir = CaseDir(temp_case("split"));
    fs::write(dir.join("prog.mir"), "old\n").unwrap();
    let failures = write_or_compare(&dir, "prog", "normal text\n", "test text\n", true);
    assert!(failures.is_empty(), "{failures:?}");
    assert!(!dir.join("prog.mir").exists(), "bless left the single file");
    assert_eq!(
        fs::read_to_string(dir.join("prog.normal.mir")).unwrap(),
        "normal text\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join("prog.test.mir")).unwrap(),
        "test text\n"
    );
}

#[test]
fn bless_joins_when_the_modes_agree() {
    let dir = CaseDir(temp_case("join"));
    fs::write(dir.join("prog.normal.mir"), "one\n").unwrap();
    fs::write(dir.join("prog.test.mir"), "two\n").unwrap();
    let failures = write_or_compare(&dir, "prog", "same\n", "same\n", true);
    assert!(failures.is_empty(), "{failures:?}");
    assert!(
        !dir.join("prog.normal.mir").exists(),
        "bless left the split file"
    );
    assert!(
        !dir.join("prog.test.mir").exists(),
        "bless left the split file"
    );
    assert_eq!(fs::read_to_string(dir.join("prog.mir")).unwrap(), "same\n");
}

#[test]
fn bless_decision_takes_only_the_value_one_and_never_under_ci() {
    use std::ffi::OsStr;
    let one = Some(OsStr::new("1"));
    assert_eq!(bless_decision(None, None), Ok(false));
    assert_eq!(bless_decision(one, None), Ok(true));
    assert_eq!(bless_decision(None, Some(OsStr::new("true"))), Ok(false));
    assert!(bless_decision(one, Some(OsStr::new("true"))).is_err());
    for value in ["", "0", "true", "yes"] {
        assert!(
            bless_decision(Some(OsStr::new(value)), None).is_err(),
            "{value:?} blessed"
        );
    }
}

#[test]
fn compare_fails_when_the_modes_agree_but_only_the_split_exists() {
    let dir = CaseDir(temp_case("split-stale"));
    fs::write(dir.join("prog.normal.mir"), "same\n").unwrap();
    fs::write(dir.join("prog.test.mir"), "same\n").unwrap();
    let failures = write_or_compare(&dir, "prog", "same\n", "same\n", false);
    assert!(!failures.is_empty(), "the stale split passed the compare");
}

#[test]
fn headings_must_be_unique_and_hold_no_offset() {
    let good = "main.rill#Function:a Checked\nL1\n\nmain.rill#Function:b Checked\nL2\n";
    assert!(check_snapshot_headings(good, "case").is_empty());
    let equal = "main.rill#Expectation:expect x(); Checked\nL1\n\nmain.rill#Expectation:expect x(); Checked\nL2\n";
    let failures = check_snapshot_headings(equal, "case");
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].contains("main.rill#Expectation:expect x();"),
        "{}",
        failures[0]
    );
    let offset = "main.rill#Expectation@73 Checked\nL1\n";
    let failures = check_snapshot_headings(offset, "case");
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains('@'), "{}", failures[0]);
    let equal_names = "main.rill#Expectation:expect x(); Checked\nL1\n\nmain.rill#Expectation:expect x(); SourceRejected\nL2\n";
    let failures = check_snapshot_headings(equal_names, "case");
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].contains("main.rill#Expectation:expect x();"),
        "{}",
        failures[0]
    );
    let ordinary = "main.rill#Function:bad SourceRejected (ordinary Checked)\nL1\n\nmain.rill#Function:bad Checked\nL2\n";
    let failures = check_snapshot_headings(ordinary, "case");
    assert_eq!(failures.len(), 1, "{failures:?}");
}

#[test]
fn the_heading_check_ignores_the_completion_and_finding_lines() {
    let text = "main.rill#Function:a Checked\nL1\n\ncompletion SourceRejected@73\nfinding R0202 site=main.rill x related=main.rill y\n";
    assert!(check_snapshot_headings(text, "case").is_empty());
}

#[test]
fn orphan_mir_files_names_files_without_a_program() {
    let dir = CaseDir(temp_case("orphans"));
    fs::write(dir.join("one.mir"), "a\n").unwrap();
    fs::write(dir.join("one.normal.mir"), "a\n").unwrap();
    fs::write(dir.join("two.other.mir"), "a\n").unwrap();
    fs::write(dir.join("notes.txt"), "a\n").unwrap();
    let orphans = orphan_mir_files(&dir, &["one".to_string()]);
    let names: Vec<String> = orphans
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["two.other.mir".to_string()], "{names:?}");
}
