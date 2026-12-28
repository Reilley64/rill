use std::fs;
use std::path::Path;

const MATRIX: &str = include_str!("../../../docs/prototypes/01-basics.md");

const EXCLUDED: &[(&str, &str)] = &[
    ("PL1", "the startup place is this table's own row"),
    ("PL2", "the function place is this table's own row"),
    ("PL3", "the expectation place is this table's own row"),
    ("PR1", "the acceptance program's run row, tested by pr01_"),
    ("PR2", "the acceptance program's test row, tested by pr02_"),
    (
        "FD1",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD2",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD3",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD4",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD5",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD6",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD7",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD8",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD9",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD10",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
    (
        "FD11",
        "a failure-detail report row, not a form; the fd tests cover it",
    ),
];

fn matrix_rows() -> Vec<&'static str> {
    MATRIX
        .lines()
        .filter_map(|line| {
            let cell = line.split('|').nth(1)?.trim();
            let id = cell.trim_matches('`');
            let letters = id.chars().take_while(|c| c.is_ascii_uppercase()).count();
            let digits = id[letters..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .count();
            let shaped = (1..=2).contains(&letters)
                && (1..=3).contains(&digits)
                && letters + digits == id.chars().count();
            shaped.then_some(id)
        })
        .collect()
}

fn padded_row(row: &str) -> String {
    let letters = row.chars().take_while(|c| c.is_ascii_uppercase()).count();
    format!(
        "{}{:02}",
        row[..letters].to_lowercase(),
        row[letters..].parse::<u32>().unwrap()
    )
}

#[test]
fn the_form_files_hold_three_places_for_every_matrix_row() {
    let rows = matrix_rows();
    assert!(!rows.is_empty(), "no matrix row found in {MATRIX:?}");
    let excluded_ids: Vec<&str> = EXCLUDED.iter().map(|(id, _)| *id).collect();
    let covered: Vec<String> = rows
        .iter()
        .copied()
        .filter(|row| !excluded_ids.contains(row))
        .map(padded_row)
        .collect();
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/ui/forms");
    let mut names: Vec<String> = fs::read_dir(&directory)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", directory.display()))
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".rill"))
        .collect();
    names.sort();
    for row in &covered {
        for place in ["pl01", "pl02", "pl03"] {
            let name = format!("{place}_{row}.rill");
            assert!(
                names.contains(&name),
                "matrix row {row} has no form file {name}"
            );
        }
    }
    for name in &names {
        let rest = name.strip_suffix(".rill").unwrap();
        let (place, row) = rest
            .split_once('_')
            .unwrap_or_else(|| panic!("{name} is not a form file"));
        assert!(
            matches!(place, "pl01" | "pl02" | "pl03"),
            "{name} is not a form file"
        );
        assert!(
            covered.contains(&row.to_string()),
            "form file {name} names a row the table does not cover"
        );
        let text = fs::read_to_string(directory.join(name))
            .unwrap_or_else(|error| panic!("cannot read {name}: {error}"));
        let first = text.lines().next().unwrap_or_default();
        if place == "pl03" {
            assert!(
                first == "//@ test-pass" || first == "//@ test-fail",
                "{name} is not a test directive: {first:?}"
            );
            assert!(
                text.lines().any(|line| line.starts_with("expect ")),
                "{name} has no expect line"
            );
        } else {
            assert!(
                first == "//@ run-pass" || is_run_fail(first),
                "{name} is not a run directive: {first:?}"
            );
        }
    }
}

fn is_run_fail(line: &str) -> bool {
    line.strip_prefix("//@ run-fail status=")
        .and_then(|status| status.parse::<i32>().ok())
        .is_some_and(|status| status != 0)
}
