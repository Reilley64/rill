use std::fs;
use std::path::{Path, PathBuf};

const REGISTRY: &str = include_str!("../../../../docs/diagnostic-codes.md");

fn sources(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

fn crate_sources(name: &str) -> Vec<(PathBuf, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../")
        .join(name)
        .join("src");
    let mut paths = Vec::new();
    sources(&root, &mut paths);
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let text = fs::read_to_string(&path).unwrap();
            (path, text)
        })
        .collect()
}

fn code_literals(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    (0..bytes.len().saturating_sub(6))
        .filter(|&at| {
            bytes[at] == b'"'
                && bytes[at + 1] == b'R'
                && bytes[at + 2..at + 6].iter().all(u8::is_ascii_digit)
                && bytes[at + 6] == b'"'
        })
        .map(|at| &text[at + 1..at + 6])
        .collect()
}

#[test]
fn every_code_the_compiler_and_the_driver_name_has_a_registry_heading() {
    let mut used = Vec::new();
    for name in ["compiler", "cli"] {
        for (path, text) in crate_sources(name) {
            for code in code_literals(&text) {
                used.push((code.to_owned(), path.clone()));
            }
        }
    }
    assert!(used.len() > 40, "found {} code literals", used.len());
    let missing: Vec<String> = used
        .iter()
        .filter(|(code, _)| !REGISTRY.contains(&format!("### {code}. ")))
        .map(|(code, path)| format!("{code} in {}", path.display()))
        .collect();
    assert!(missing.is_empty(), "no registry heading for: {missing:?}");
}

#[test]
fn every_code_function_returns_a_code_for_every_kind_by_an_exhaustive_match() {
    let mut checked = 0;
    for (path, text) in crate_sources("compiler") {
        let lines: Vec<&str> = text.lines().collect();
        for (at, line) in lines.iter().enumerate() {
            let trimmed = line.trim_start();
            if !trimmed.starts_with("pub fn code(") {
                continue;
            }
            checked += 1;
            let indent = &line[..line.len() - trimmed.len()];
            assert!(
                trimmed.ends_with("-> &'static str {"),
                "{}:{} returns no code for some kind: {trimmed}",
                path.display(),
                at + 1
            );
            let end = lines[at + 1..]
                .iter()
                .position(|next| *next == format!("{indent}}}"))
                .map(|offset| at + 1 + offset)
                .unwrap_or_else(|| panic!("{}:{} has no end", path.display(), at + 1));
            for (offset, body) in lines[at + 1..end].iter().enumerate() {
                assert!(
                    !body.trim_start().starts_with("_ =>"),
                    "{}:{} gives every other kind one code: {body}",
                    path.display(),
                    at + 2 + offset
                );
            }
        }
    }
    assert!(checked >= 10, "found {checked} code functions");
}
