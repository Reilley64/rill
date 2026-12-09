use super::optional_module_scan::{enclosing_function, is_identifier, read_tree};
use std::{collections::BTreeSet, fs, path::Path};

const ALLOWED: [(&str, &str, &str); 2] = [
    (
        "scalars/generics/conversion_uses.rs",
        "conversion_call_step",
        "leaf",
    ),
    (
        "scalars/generics/ordinary_calls.rs",
        "separate_ordinary_findings",
        "finding.site.node",
    ),
];

const FILES: [&str; 3] = [
    "scalars/formatting.rs",
    "scalars/numeric_conversion.rs",
    "scalars/core.rs",
];

const DIRECTORIES: [&str; 2] = ["scalars/core", "scalars/generics"];

const OWN: &str = "node";

const PEELS: [&str; 2] = ["self.source_leaf(", "peel("];

fn scalar_sources() -> Vec<(String, String)> {
    let analysis = Path::new(env!("CARGO_MANIFEST_DIR")).join("../compiler/src/analysis");
    let mut sources: Vec<(String, String)> = FILES
        .iter()
        .map(|file| {
            (
                (*file).to_owned(),
                fs::read_to_string(analysis.join(file)).unwrap(),
            )
        })
        .collect();
    for directory in DIRECTORIES {
        read_tree(&analysis, &analysis.join(directory), &mut sources);
    }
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

fn function_start(text: &str, at: usize) -> usize {
    let mut end = at;
    while let Some(position) = text[..end].rfind("fn ") {
        let before = position.checked_sub(1).map(|index| text.as_bytes()[index]);
        if before.is_none_or(|byte| !is_identifier(byte)) {
            return position;
        }
        end = position;
    }
    panic!("no function encloses byte {at}");
}

fn reads(text: &str) -> Vec<(usize, String)> {
    let mut squeezed = String::new();
    let mut origin = Vec::new();
    for (at, character) in text.char_indices() {
        if !character.is_whitespace() {
            squeezed.push(character);
            origin.extend(std::iter::repeat_n(at, character.len_utf8()));
        }
    }
    let mut found = Vec::new();
    for (opener, closer, spelling) in [
        (b'[', b']', "inference.slots["),
        (b'(', b')', "inference.slots.get("),
    ] {
        for (position, _) in squeezed.match_indices(spelling) {
            if position > 0 && is_identifier(squeezed.as_bytes()[position - 1]) {
                continue;
            }
            let start = position + spelling.len();
            let mut depth = 1;
            let mut end = start;
            for (offset, byte) in squeezed.bytes().enumerate().skip(start) {
                if byte == opener || byte == b'(' || byte == b'[' {
                    depth += 1;
                } else if byte == closer || byte == b')' || byte == b']' {
                    depth -= 1;
                }
                if depth == 0 {
                    end = offset;
                    break;
                }
            }
            let index = squeezed[start..end].trim_start_matches('&');
            found.push((origin[position], index.to_owned()));
        }
    }
    found
}

fn peeled(text: &str, at: usize, index: &str) -> bool {
    let body = &text[function_start(text, at)..at];
    PEELS
        .iter()
        .any(|peel| body.contains(&format!("let {index} = {peel}")))
}

fn sites(sources: &[(String, String)]) -> BTreeSet<(String, String, String)> {
    let mut found = BTreeSet::new();
    for (file, text) in sources {
        let text = code(text);
        for (at, index) in reads(&text) {
            if index == OWN || peeled(&text, at, &index) {
                continue;
            }
            found.insert((file.clone(), enclosing_function(&text, at), index));
        }
    }
    found
}

fn verdict(sources: &[(String, String)], allowed: &[(&str, &str, &str)]) -> Result<(), String> {
    let found = sites(sources);
    let allowed: BTreeSet<(String, String, String)> = allowed
        .iter()
        .map(|&(file, function, index)| (file.to_owned(), function.to_owned(), index.to_owned()))
        .collect();
    let mut flaws = Vec::new();
    for (file, function, index) in found.difference(&allowed) {
        flaws.push(format!(
            "{file}: {function} reads the slot of {index} without peeling its groups; read an operand through operand_slot"
        ));
    }
    for (file, function, index) in allowed.difference(&found) {
        flaws.push(format!(
            "{file}: {function} is listed but no longer reads the slot of {index} unpeeled; remove the entry"
        ));
    }
    if flaws.is_empty() {
        Ok(())
    } else {
        Err(flaws.join("\n"))
    }
}

#[test]
fn an_operand_slot_is_read_through_operand_slot_except_at_the_listed_sites() {
    verdict(&scalar_sources(), &ALLOWED).unwrap();
}

fn source(file: &str, text: &str) -> Vec<(String, String)> {
    vec![(file.to_owned(), text.to_owned())]
}

#[test]
fn a_raw_read_of_an_operand_that_is_not_listed_fails_the_guard() {
    let sources = source(
        "scalars/formatting.rs",
        "fn fresh(inference: &Inference) -> bool {\n    inference\n        .slots[&argument]\n        .ty\n        .is_some()\n}\nfn fetched(inference: &Inference) {\n    inference.slots.get(&operand);\n}\n",
    );
    let flaws = verdict(&sources, &[]).unwrap_err();
    assert!(
        flaws.contains("scalars/formatting.rs: fresh reads the slot of argument"),
        "{flaws}"
    );
    assert!(
        flaws.contains("scalars/formatting.rs: fetched reads the slot of operand"),
        "{flaws}"
    );
}

#[test]
fn a_read_of_the_node_itself_or_of_a_peeled_leaf_is_not_listed() {
    let sources = source(
        "scalars/formatting.rs",
        "fn own(inference: &Inference) { inference.slots[&node].blocked; }\nfn peeled(&mut self, inference: &Inference) {\n    let leaf = self.source_leaf(module, argument)?;\n    inference.slots[&leaf].blocked;\n    let owner = peel(&mut self.elab, module, argument)?;\n    inference.slots[&owner].blocked;\n}\nfn comment(inference: &Inference) {\n    // inference.slots[&argument]\n}\n",
    );
    verdict(&sources, &[]).unwrap();
}

#[test]
fn a_listed_read_that_no_longer_exists_fails_the_guard() {
    let sources = source(
        "scalars/formatting.rs",
        "fn own(inference: &Inference) { inference.slots[&node].blocked; }\n",
    );
    let flaws = verdict(&sources, &[("scalars/formatting.rs", "gone", "argument")]).unwrap_err();
    assert!(
        flaws.contains("scalars/formatting.rs: gone is listed"),
        "{flaws}"
    );
}

#[test]
fn the_scan_reads_the_call_conversion_formatting_and_propagation_files() {
    let files: BTreeSet<String> = scalar_sources().into_iter().map(|(file, _)| file).collect();
    for file in [
        "scalars/formatting.rs",
        "scalars/numeric_conversion.rs",
        "scalars/core.rs",
        "scalars/core/errors.rs",
        "scalars/generics/calls.rs",
        "scalars/generics/conversion_uses.rs",
        "scalars/generics/ordinary_calls.rs",
    ] {
        assert!(files.contains(file), "{file}");
    }
}
