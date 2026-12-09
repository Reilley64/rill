use super::optional_module_scan::{enclosing_function, read_tree};
use std::{collections::BTreeSet, fs, path::Path};

const ALLOWED: [(&str, &str); 6] = [
    ("ownership/build/calls.rs", "check_list_dispose_call"),
    ("ownership/build/callables.rs", "call_callable_transfer"),
    ("ownership/build/callables.rs", "call_declared_once"),
    ("ownership/build/calls.rs", "selected_signature"),
    ("ownership/build/option_calls.rs", "check_option_relay_call"),
    ("ownership/flow/admission.rs", "observe"),
];

const SPELLINGS: [&str; 4] = [".rill\"", ".key.path", "module.path", "standard_module"];

fn ownership_sources() -> Vec<(String, String)> {
    let analysis = Path::new(env!("CARGO_MANIFEST_DIR")).join("../compiler/src/analysis");
    let mut sources = vec![(
        "ownership.rs".to_owned(),
        fs::read_to_string(analysis.join("ownership.rs")).unwrap(),
    )];
    read_tree(&analysis, &analysis.join("ownership"), &mut sources);
    sources.retain(|(file, _)| !file.ends_with("/tests.rs"));
    sources
}

fn code(text: &str) -> String {
    text.lines()
        .map(|line| {
            if line.trim_start().starts_with("//") {
                ""
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn sites(sources: &[(String, String)]) -> BTreeSet<(String, String)> {
    let mut found = BTreeSet::new();
    for (file, text) in sources {
        let text = code(text);
        for spelling in SPELLINGS {
            for (position, _) in text.match_indices(spelling) {
                found.insert((file.clone(), enclosing_function(&text, position)));
            }
        }
    }
    found
}

fn verdict(sources: &[(String, String)], allowed: &[(&str, &str)]) -> Result<(), String> {
    let found = sites(sources);
    let allowed: BTreeSet<(String, String)> = allowed
        .iter()
        .map(|&(file, function)| (file.to_owned(), function.to_owned()))
        .collect();
    let mut flaws = Vec::new();
    for (file, function) in found.difference(&allowed) {
        flaws.push(format!(
            "{file}: {function} reads a module's file name or path spelling; read the typed fact the decision stands for"
        ));
    }
    for (file, function) in allowed.difference(&found) {
        flaws.push(format!(
            "{file}: {function} is listed but no longer reads a module path; remove the entry"
        ));
    }
    if flaws.is_empty() {
        Ok(())
    } else {
        Err(flaws.join("\n"))
    }
}

#[test]
fn no_ownership_decision_reads_a_module_file_name_or_path_spelling() {
    verdict(&ownership_sources(), &ALLOWED).unwrap();
}

#[test]
fn the_scan_reads_the_ownership_tree_and_finds_the_listed_charges() {
    let sources = ownership_sources();
    let files: BTreeSet<&str> = sources.iter().map(|(file, _)| file.as_str()).collect();
    for read in [
        "ownership.rs",
        "ownership/scalar.rs",
        "ownership/build/calls.rs",
        "ownership/build/guards.rs",
    ] {
        assert!(files.contains(read), "{read} {files:?}");
    }
    assert!(files.iter().all(|file| !file.ends_with("/tests.rs")));
    assert_eq!(
        sites(&sources),
        ALLOWED
            .iter()
            .map(|&(file, function)| (file.to_owned(), function.to_owned()))
            .collect()
    );
}

#[test]
fn a_new_site_fails_the_guard_in_each_spelling() {
    let mut sources = ownership_sources();
    sources.push((
        "ownership/scalar.rs".to_owned(),
        "fn by_name(module: &Module) -> bool { module.key.path == \"x\" }\nfn literal() { let _ = \"collection.rill\"; }\nfn legacy(module: &Module) { standard_module(module); }\nfn callee(call: &Call) { call.callee.module.path.len(); }\n"
            .to_owned(),
    ));
    let flaws = verdict(&sources, &ALLOWED).unwrap_err();
    for function in ["by_name", "literal", "legacy", "callee"] {
        assert!(
            flaws.contains(&format!("ownership/scalar.rs: {function} reads")),
            "{flaws}"
        );
    }
}

#[test]
fn a_listed_site_that_no_longer_reads_a_path_fails_the_guard() {
    let stale: Vec<_> = ALLOWED
        .into_iter()
        .chain([("ownership/build/guards.rs", "failure_ends_path")])
        .collect();
    let flaws = verdict(&ownership_sources(), &stale).unwrap_err();
    assert!(
        flaws.contains("ownership/build/guards.rs: failure_ends_path is listed"),
        "{flaws}"
    );
    let flaws = verdict(&ownership_sources(), &[]).unwrap_err();
    assert!(
        flaws.contains("ownership/build/calls.rs: selected_signature reads"),
        "{flaws}"
    );
}

#[test]
fn a_comment_that_names_a_path_is_not_a_site() {
    let mut sources = ownership_sources();
    sources.push((
        "ownership/scalar.rs".to_owned(),
        "fn quiet() {\n    // output.rill\" and module.path\n}\n".to_owned(),
    ));
    assert!(
        sites(&sources)
            .iter()
            .all(|(_, function)| function != "quiet")
    );
}
