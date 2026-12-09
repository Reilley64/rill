use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

const ALLOWED: [(&str, &str); 1] = [("typed/numeric.rs", "utf8_error")];

const DEFINITIONS: [&str; 2] = ["typed/collections.rs", "typed/core.rs"];

const CALLS: [(&str, usize); 2] = [("pinned_module(", 1), ("Source::Path(", 0)];

struct Scan {
    definitions: BTreeSet<String>,
    sites: BTreeSet<(String, String)>,
    calls: usize,
}

fn analysis_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../compiler/src/analysis")
}

pub(super) fn read_tree(root: &Path, directory: &Path, into: &mut Vec<(String, String)>) {
    let mut entries: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            read_tree(root, &path, into);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            into.push((name.to_owned(), fs::read_to_string(&path).unwrap()));
        }
    }
}

fn typed_sources() -> Vec<(String, String)> {
    let root = analysis_root();
    let mut sources = Vec::new();
    read_tree(&root, &root.join("typed"), &mut sources);
    sources
}

fn optional_paths() -> BTreeSet<String> {
    let loader = fs::read_to_string(analysis_root().join("../loader.rs")).unwrap();
    let start = loader
        .find("fn path(self) -> &'static str")
        .expect("OptionalStandard::path");
    let body = &loader[start..];
    let body = &body[..body.find("\n    }\n").unwrap()];
    let paths: BTreeSet<String> = body
        .split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect();
    for known in [
        "output.rill",
        "string.rill",
        "core.rill",
        "compare.rill",
        "format.rill",
    ] {
        assert!(paths.contains(known), "{known} {paths:?}");
    }
    paths
}

pub(super) fn is_identifier(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn arguments(text: &str, open: usize) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut depth = 0;
    let mut start = open + 1;
    let mut found = Vec::new();
    let mut at = open;
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                at += 1;
                while bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    found.push(text[start..at].trim());
                    return found;
                }
            }
            b',' if depth == 1 => {
                found.push(text[start..at].trim());
                start = at + 1;
            }
            _ => (),
        }
        at += 1;
    }
    panic!("unclosed call at byte {open}");
}

pub(super) fn enclosing_function(text: &str, at: usize) -> String {
    let mut end = at;
    while let Some(position) = text[..end].rfind("fn ") {
        let before = position.checked_sub(1).map(|index| text.as_bytes()[index]);
        if before.is_none_or(|byte| !is_identifier(byte)) {
            let name = &text[position + 3..];
            let length = name.bytes().take_while(|&byte| is_identifier(byte)).count();
            return name[..length].to_owned();
        }
        end = position;
    }
    panic!("no function encloses byte {at}");
}

fn scan(sources: &[(String, String)], optional: &BTreeSet<String>) -> Scan {
    let mut scan = Scan {
        definitions: BTreeSet::new(),
        sites: BTreeSet::new(),
        calls: 0,
    };
    for (file, text) in sources {
        if text.contains("fn pinned_module") {
            scan.definitions.insert(file.clone());
        }
        for (call, index) in CALLS {
            for (position, _) in text.match_indices(call) {
                if position > 0 && is_identifier(text.as_bytes()[position - 1]) {
                    continue;
                }
                if text[..position].ends_with("fn ") {
                    continue;
                }
                scan.calls += 1;
                let open = position + call.len() - 1;
                let path = arguments(text, open)[index];
                let literal = path
                    .strip_prefix('"')
                    .and_then(|path| path.strip_suffix('"'));
                if literal.is_some_and(|path| optional.contains(path)) {
                    scan.sites
                        .insert((file.clone(), enclosing_function(text, position)));
                }
            }
        }
    }
    scan
}

fn verdict(
    sources: &[(String, String)],
    optional: &BTreeSet<String>,
    allowed: &[(&str, &str)],
) -> Result<(), String> {
    let scan = scan(sources, optional);
    let allowed: BTreeSet<(String, String)> = allowed
        .iter()
        .map(|&(file, function)| (file.to_owned(), function.to_owned()))
        .collect();
    let mut flaws = Vec::new();
    for (file, function) in scan.sites.difference(&allowed) {
        flaws.push(format!(
            "{file}: {function} passes an optional module path to the pinned_module scan; find it through optional_module"
        ));
    }
    for (file, function) in allowed.difference(&scan.sites) {
        flaws.push(format!(
            "{file}: {function} is listed but no longer passes an optional module path to the pinned_module scan; remove the entry"
        ));
    }
    let definitions: BTreeSet<String> = DEFINITIONS.map(str::to_owned).into();
    if scan.definitions != definitions {
        flaws.push(format!(
            "pinned_module is defined in {:?}, not {definitions:?}",
            scan.definitions
        ));
    }
    if scan.calls == 0 {
        flaws.push("the scan found no pinned_module call".to_owned());
    }
    if flaws.is_empty() {
        Ok(())
    } else {
        Err(flaws.join("\n"))
    }
}

fn source(file: &str, text: &str) -> Vec<(String, String)> {
    vec![(file.to_owned(), text.to_owned())]
}

#[test]
fn an_optional_module_path_reaches_the_pinned_module_scan_only_at_the_listed_sites() {
    verdict(&typed_sources(), &optional_paths(), &ALLOWED).unwrap();
}

#[test]
fn both_pinned_module_definitions_are_read() {
    let scan = scan(&typed_sources(), &optional_paths());
    assert_eq!(
        scan.definitions
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        DEFINITIONS
    );
}

#[test]
fn a_site_that_passes_an_optional_path_and_is_not_listed_fails_the_guard() {
    let optional = optional_paths();
    let mut sources = typed_sources();
    sources.extend(source(
        "typed/core.rs",
        "pub(super) fn pinned_module() {}\nfn fresh(graph: &Graph) {\n    pinned_module(\n        graph,\n        \"format.rill\",\n        budget,\n    )\n}\n",
    ));
    sources.extend(source(
        "typed/core/inventories.rs",
        "fn table() { let _ = (Source::Path(\"compare.rill\"), 1); }\n",
    ));
    let flaws = verdict(&sources, &optional, &ALLOWED).unwrap_err();
    assert!(flaws.contains("typed/core.rs: fresh passes"), "{flaws}");
    assert!(
        flaws.contains("typed/core/inventories.rs: table passes"),
        "{flaws}"
    );
}

#[test]
fn a_listed_site_that_no_longer_matches_fails_the_guard() {
    let optional = optional_paths();
    let stale = [
        ("typed/numeric.rs", "utf8_error"),
        ("typed/numeric.rs", "bytes_role"),
    ];
    let flaws = verdict(&typed_sources(), &optional, &stale).unwrap_err();
    assert!(
        flaws.contains("typed/numeric.rs: bytes_role is listed"),
        "{flaws}"
    );
    let flaws = verdict(&typed_sources(), &optional, &[]).unwrap_err();
    assert!(
        flaws.contains("typed/numeric.rs: utf8_error passes"),
        "{flaws}"
    );
}

#[test]
fn a_site_that_passes_a_module_that_is_not_optional_or_computes_its_path_is_not_listed() {
    let optional = optional_paths();
    let mut sources = typed_sources();
    sources.extend(source(
        "typed/core.rs",
        "fn other(graph: &Graph) { pinned_module(graph, \"option.rill\", budget); pinned_module(graph, key, budget); }\n",
    ));
    verdict(&sources, &optional, &ALLOWED).unwrap();
}
