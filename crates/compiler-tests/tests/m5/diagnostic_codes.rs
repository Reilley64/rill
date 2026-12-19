use super::*;
use compiler::analysis::compilable::{Blocker, Compilability, ProgramAnalysis};
use compiler::analysis::conversions::RegistrationIssueKind;
use compiler::analysis::ordinary::DeclarationIssue;
use compiler::analysis::typed::TypedCompletion;
use compiler::parser::FailureKind;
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

const NOT_A_FINDING: [&str; 3] = [
    "Self::IncompleteSignature",
    "Self::ResourceLimit",
    "Self::UnknownLayout { .. }",
];

struct CodeFunction {
    path: PathBuf,
    line: usize,
    owner: String,
    optional: bool,
    uncoded: Vec<String>,
}

fn code_functions() -> Vec<CodeFunction> {
    crate_sources("compiler")
        .iter()
        .flat_map(|(path, text)| code_functions_in(path, text))
        .collect()
}

fn code_functions_in(path: &Path, text: &str) -> Vec<CodeFunction> {
    let masked = mask(text);
    let mut found = Vec::new();
    for at in word_positions(&masked, "fn") {
        let Some(name) = masked[at + 2..].trim_start().strip_prefix("code") else {
            continue;
        };
        let Some(open) = name.trim_start().strip_prefix('(') else {
            continue;
        };
        let name_end = masked.len() - open.len();
        let close = closing(&masked, name_end - 1);
        let line = text[..at].lines().count();
        let brace = masked[close..]
            .find('{')
            .map(|offset| close + offset)
            .unwrap_or_else(|| panic!("{}:{line} has no body", path.display()));
        let returns = normalised(&masked[close + 1..brace]);
        if returns.is_empty() {
            continue;
        }
        let optional = returns == "-> Option<&'static str>";
        assert!(
            optional || returns == "-> &'static str",
            "{}:{line} returns something other than a code: {returns}",
            path.display()
        );
        let end = closing(&masked, brace);
        let site = format!("{}:{line}", path.display());
        let mut uncoded = Vec::new();
        let body = masked[brace + 1..end].trim();
        let body_start = end - masked[brace + 1..end].trim_start().len();
        if word_positions(body, "match").next() == Some(0) {
            let block = body_start + body.find('{').expect("a match has a block");
            assert!(
                closing(&masked, block) + 1 == body_start + body.len(),
                "{site} is neither one answer nor one match"
            );
            for (pattern, answer) in arms(&masked, block + 1, closing(&masked, block)) {
                assert!(
                    !answers_for_every_other_kind(&pattern),
                    "{site} gives every other kind one answer: {pattern} => {answer}"
                );
                match answer_is_none(&answer) {
                    Some(true) => uncoded.push(pattern),
                    Some(false) => {}
                    None => panic!(
                        "{site} answers with something other than a code or None: {pattern} => {answer}"
                    ),
                }
            }
        } else {
            match answer_is_none(&normalised(body)) {
                Some(true) => uncoded.push("every kind".to_owned()),
                Some(false) => {}
                None => panic!("{site} is neither one answer nor one match"),
            }
        }
        found.push(CodeFunction {
            path: path.to_path_buf(),
            line,
            owner: owner(&masked, at),
            optional,
            uncoded,
        });
    }
    found
}

fn answer_is_none(answer: &str) -> Option<bool> {
    let literal = |text: &str| {
        text.len() >= 2
            && text.starts_with('"')
            && text.ends_with('"')
            && text[1..text.len() - 1].chars().all(char::is_whitespace)
    };
    let answer = answer.trim();
    if answer == "None" {
        Some(true)
    } else if literal(answer)
        || answer
            .strip_prefix("Some(")
            .and_then(|inner| inner.strip_suffix(')'))
            .is_some_and(|inner| literal(inner.trim()))
    {
        Some(false)
    } else {
        None
    }
}

fn owner(masked: &str, at: usize) -> String {
    word_positions(masked, "impl")
        .filter_map(|start| {
            let open = start + masked[start..].find('{')?;
            (open < at && closing(masked, open) > at)
                .then(|| (start, impl_type(&masked[start + 4..open])))
        })
        .max_by_key(|(start, _)| *start)
        .map(|(_, owner)| owner)
        .unwrap_or_default()
}

fn impl_type(header: &str) -> String {
    let header = normalised(header);
    let mut header = header.split(" where ").next().unwrap();
    if header.starts_with('<') {
        let (mut depth, mut previous) = (0usize, ' ');
        for (at, character) in header.char_indices() {
            match character {
                '<' => depth += 1,
                '>' if previous != '-' => {
                    depth -= 1;
                    if depth == 0 {
                        header = &header[at + 1..];
                        break;
                    }
                }
                _ => {}
            }
            previous = character;
        }
    }
    let target = header
        .rsplit_once(" for ")
        .map_or(header, |(_, target)| target);
    let path: String = target
        .trim()
        .chars()
        .take_while(|c| *c == '_' || *c == ':' || c.is_alphanumeric())
        .collect();
    path.rsplit("::").next().unwrap().to_owned()
}

fn normalised(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn answers_for_every_other_kind(pattern: &str) -> bool {
    let unguarded = pattern.split(" if ").next().unwrap();
    match alternatives(unguarded).as_slice() {
        [one] => {
            let mut bound = *one;
            while let Some(rest) = ["ref mut ", "ref ", "mut "]
                .iter()
                .find_map(|prefix| bound.strip_prefix(prefix))
            {
                bound = rest;
            }
            if let Some((_, rest)) = bound.split_once(" @ ") {
                return answers_for_every_other_kind(rest);
            }
            if let Some(inner) = bound
                .strip_prefix('(')
                .and_then(|bound| bound.strip_suffix(')'))
            {
                return answers_for_every_other_kind(inner);
            }
            bound == "_"
                || (bound.starts_with(|first: char| first == '_' || first.is_ascii_lowercase())
                    && bound.chars().all(|c| c == '_' || c.is_ascii_alphanumeric()))
        }
        many => many.iter().any(|one| answers_for_every_other_kind(one)),
    }
}

fn alternatives(pattern: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let (mut depth, mut from) = (0usize, 0);
    for (at, character) in pattern.char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '|' if depth == 0 => {
                found.push(pattern[from..at].trim());
                from = at + 1;
            }
            _ => {}
        }
    }
    found.push(pattern[from..].trim());
    found.retain(|alternative| !alternative.is_empty());
    found
}

fn word_positions<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    let word_character = |c: char| c == '_' || c.is_alphanumeric();
    text.match_indices(word)
        .map(|(at, _)| at)
        .filter(move |&at| {
            !text[..at].ends_with(word_character)
                && !text[at + word.len()..].starts_with(word_character)
        })
}

fn closing(text: &str, open: usize) -> usize {
    let mut depth = 0usize;
    for (offset, character) in text[open..].char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    return open + offset;
                }
            }
            _ => {}
        }
    }
    panic!(
        "a delimiter is never closed: {}",
        &text[open..][..40.min(text.len() - open)]
    );
}

fn arms(text: &str, from: usize, to: usize) -> Vec<(String, String)> {
    let mut arms = Vec::new();
    let mut at = from;
    while !text[at..to].trim().is_empty() {
        let arrow = depth_zero(text, at, to, "=>").expect("an arm has an arrow");
        let pattern = normalised(&text[at..arrow]);
        let start = arrow + 2;
        let rest = text[start..to].trim_start();
        let start = to - rest.len();
        let end = if rest.starts_with('{') {
            closing(text, start) + 1
        } else {
            depth_zero(text, start, to, ",").unwrap_or(to)
        };
        let mut answer = normalised(&text[start..end]);
        while let Some(inner) = answer.strip_prefix("{ ").and_then(|a| a.strip_suffix(" }")) {
            answer = inner.to_owned();
        }
        arms.push((pattern, answer));
        let after = text[end..to].trim_start();
        at = to - after.strip_prefix(',').unwrap_or(after).len();
    }
    arms
}

fn depth_zero(text: &str, from: usize, to: usize, target: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, character) in text[from..to].char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ if depth == 0 && text[from + offset..to].starts_with(target) => {
                return Some(from + offset);
            }
            _ => {}
        }
    }
    None
}

fn raw_string_start(characters: &[char], at: usize) -> Option<(usize, usize)> {
    if at > 0 && (characters[at - 1] == '_' || characters[at - 1].is_alphanumeric()) {
        return None;
    }
    let mut cursor = at;
    if characters[cursor] == 'b' {
        cursor += 1;
    }
    if characters.get(cursor) != Some(&'r') {
        return None;
    }
    cursor += 1;
    let hashes = characters[cursor..]
        .iter()
        .take_while(|c| **c == '#')
        .count();
    (characters.get(cursor + hashes) == Some(&'"')).then_some((cursor + hashes + 1 - at, hashes))
}

fn mask(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut masked = String::with_capacity(text.len());
    let mut at = 0;
    while at < characters.len() {
        let character = characters[at];
        let next = characters.get(at + 1).copied();
        if character == '/' && next == Some('/') {
            while at < characters.len() && characters[at] != '\n' {
                masked.push(' ');
                at += 1;
            }
        } else if character == '/' && next == Some('*') {
            let mut depth = 0;
            while at < characters.len() {
                if characters[at] == '/' && characters.get(at + 1) == Some(&'*') {
                    depth += 1;
                    masked.push_str("  ");
                    at += 2;
                } else if characters[at] == '*' && characters.get(at + 1) == Some(&'/') {
                    depth -= 1;
                    masked.push_str("  ");
                    at += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    masked.push(if characters[at] == '\n' { '\n' } else { ' ' });
                    at += 1;
                }
            }
        } else if let Some((prefix, hashes)) = raw_string_start(&characters, at) {
            let content = at + prefix;
            let close = (content..characters.len())
                .find(|&index| {
                    characters[index] == '"'
                        && characters[index + 1..]
                            .iter()
                            .take_while(|c| **c == '#')
                            .count()
                            >= hashes
                })
                .unwrap_or(characters.len() - 1);
            masked.push_str(&" ".repeat(prefix - 1));
            masked.push('"');
            for skipped in &characters[content..close] {
                masked.push(if *skipped == '\n' { '\n' } else { ' ' });
            }
            masked.push('"');
            masked.push_str(&" ".repeat(hashes));
            at = (close + 1 + hashes).min(characters.len());
        } else if character == '"' {
            masked.push('"');
            at += 1;
            while at < characters.len() && characters[at] != '"' {
                let step = if characters[at] == '\\' { 2 } else { 1 };
                for skipped in &characters[at..(at + step).min(characters.len())] {
                    masked.push(if *skipped == '\n' { '\n' } else { ' ' });
                }
                at += step;
            }
            masked.push('"');
            at += 1;
        } else if character == '\''
            && matches!(
                (next, characters.get(at + 2)),
                (Some('\\'), _) | (Some(_), Some('\''))
            )
        {
            let close = (at + 2..characters.len())
                .find(|&index| characters[index] == '\'')
                .unwrap_or(characters.len() - 1);
            masked.push_str(&" ".repeat(close + 1 - at));
            at = close + 1;
        } else {
            masked.push(character);
            at += 1;
        }
    }
    masked
}

const MULTI_LINE_NONE_ARM: &str = "impl Kind {
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::Coded => Some(\"R0001\"),
            Self::Missing
            | Self::Other { .. }
            => None,
        }
    }
}
";

const NOT_WRITTEN_PUB_FN_CODE: &str = "impl Kind {
    pub(crate) fn code (&self)
        -> Option<&'static str>
    {
        match self {
            Self::Coded => Some(\"R0001\"),
            Self::Missing => None,
        }
    }
}
";

const BINDING_ARM: &str = "impl Kind {
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::Coded => Some(\"R0001\"),
            other => None,
        }
    }
}
";

const WILDCARD_AFTER_AN_ARM: &str = "impl Kind {
    pub fn code(&self) -> &'static str {
        match self { Self::Coded => \"R0001\", _ => \"R0002\" }
    }
}
";

#[test]
fn the_scan_reads_a_none_arm_that_runs_over_several_lines() {
    let found = code_functions_in(Path::new("fixture.rs"), MULTI_LINE_NONE_ARM);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].uncoded, ["Self::Missing | Self::Other { .. }"]);
}

#[test]
fn the_scan_finds_a_code_function_not_written_pub_fn_code() {
    let found = code_functions_in(Path::new("fixture.rs"), NOT_WRITTEN_PUB_FN_CODE);
    assert_eq!(found.len(), 1);
    assert!(found[0].optional);
    assert_eq!(found[0].uncoded, ["Self::Missing"]);
}

#[test]
#[should_panic(expected = "gives every other kind one answer")]
fn the_scan_refuses_a_binding_arm_that_answers_for_every_other_kind() {
    code_functions_in(Path::new("fixture.rs"), BINDING_ARM);
}

#[test]
#[should_panic(expected = "gives every other kind one answer")]
fn the_scan_refuses_a_wildcard_arm_that_shares_a_line_with_another_arm() {
    code_functions_in(Path::new("fixture.rs"), WILDCARD_AFTER_AN_ARM);
}

const CODE_FUNCTION_PARAMETERS: &str = "impl Kind {
    pub fn code(&self, extra: u8) -> &'static str {
        match self { Self::Coded => \"R0001\", Self::Other => \"R0002\" }
    }
}
impl Trailing {
    pub fn code(&self,) -> Option<&'static str> {
        match self { Self::Coded => Some(\"R0001\"), Self::Missing => None }
    }
}
impl Owned {
    pub fn code(mut self) -> &'static str {
        match self { Self::Coded => \"R0001\", Self::Other => \"R0002\" }
    }
}
";

const NOT_A_CODE_FUNCTION: &str = "impl Scanner {
    fn code(&mut self) {
        self.at += 1;
    }
}
";

const AFTER_A_RAW_STRING: &str = "const A: &str = r#\"a \" quote\"#;
const B: &[u8] = br##\"b \"# quote\"##;
const C: &str = r\"c \\\";
impl Kind {
    pub fn code(&self) -> &'static str {
        match self { Self::Coded => \"R0001\", Self::Other => \"R0002\" }
    }
}
";

const AFTER_A_NESTED_COMMENT: &str =
    "/* outer /* inner fn code(&self) -> &'static str { \"R0009\" } */ still outer
fn code(&self) -> &'static str { \"R0008\" } */
impl Kind {
    pub fn code(&self) -> &'static str {
        match self { Self::Coded => \"R0001\", Self::Other => \"R0002\" }
    }
}
";

const NESTED_MATCH_WILDCARD: &str = "impl Kind {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Coded => match self.inner {
                Inner::First => \"R0001\",
                _ => \"R0002\",
            },
            Self::Other => \"R0003\",
        }
    }
}
";

const RETURN_NONE_ARM: &str = "impl Kind {
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::Coded => Some(\"R0001\"),
            Self::Missing => { return None; }
        }
    }
}
";

const OPTION_NONE_ARM: &str = "impl Kind {
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::Coded => Some(\"R0001\"),
            Self::Missing => Option::None,
        }
    }
}
";

const OR_PATTERN_WITH_WILDCARD: &str = "impl Kind {
    pub fn code(&self) -> &'static str {
        match self { Self::Coded => \"R0001\", Self::Other | _ => \"R0002\" }
    }
}
";

const PARENTHESISED_WILDCARD: &str = "impl Kind {
    pub fn code(&self) -> &'static str {
        match self { Self::Coded => \"R0001\", (_) => \"R0002\" }
    }
}
";

const BODY_WITHOUT_A_MATCH: &str = "impl Kind {
    pub fn code(&self) -> Option<&'static str> {
        if let Self::Coded = self { Some(\"R0001\") } else { None }
    }
}
";

const NESTED_IMPLS: &str = "impl<'g> Outer<'g> {
    pub fn code(&self) -> &'static str { \"R0001\" }
}
impl Trait for Inner<'_> {
    pub fn code(&self) -> &'static str { \"R0002\" }
}
";

fn scan(source: &str) -> Vec<CodeFunction> {
    code_functions_in(Path::new("fixture.rs"), source)
}

#[test]
fn the_scan_finds_a_code_function_with_any_parameter_list() {
    let found = scan(CODE_FUNCTION_PARAMETERS);
    assert_eq!(found.len(), 3);
    assert_eq!(
        found
            .iter()
            .map(|function| function.optional)
            .collect::<Vec<_>>(),
        [false, true, false]
    );
    assert_eq!(found[1].uncoded, ["Self::Missing"]);
}

#[test]
fn the_scan_leaves_a_function_that_returns_nothing_alone() {
    assert!(scan(NOT_A_CODE_FUNCTION).is_empty());
}

#[test]
fn the_scan_finds_a_code_function_after_a_raw_string_holding_a_quote() {
    assert_eq!(scan(AFTER_A_RAW_STRING).len(), 1);
}

#[test]
fn the_scan_ignores_a_code_function_inside_a_nested_block_comment() {
    assert_eq!(scan(AFTER_A_NESTED_COMMENT).len(), 1);
}

#[test]
fn the_scan_names_the_type_that_holds_a_code_function() {
    let owners: Vec<_> = scan(NESTED_IMPLS)
        .into_iter()
        .map(|function| function.owner)
        .collect();
    assert_eq!(owners, ["Outer", "Inner"]);
}

#[test]
#[should_panic(expected = "answers with something other than a code")]
fn the_scan_refuses_a_nested_match() {
    scan(NESTED_MATCH_WILDCARD);
}

#[test]
#[should_panic(expected = "answers with something other than a code")]
fn the_scan_refuses_a_return_none_arm() {
    scan(RETURN_NONE_ARM);
}

#[test]
#[should_panic(expected = "answers with something other than a code")]
fn the_scan_refuses_an_option_none_arm() {
    scan(OPTION_NONE_ARM);
}

#[test]
#[should_panic(expected = "gives every other kind one answer")]
fn the_scan_refuses_a_wildcard_inside_an_or_pattern() {
    scan(OR_PATTERN_WITH_WILDCARD);
}

#[test]
#[should_panic(expected = "gives every other kind one answer")]
fn the_scan_refuses_a_parenthesised_wildcard() {
    scan(PARENTHESISED_WILDCARD);
}

#[test]
#[should_panic(expected = "neither one answer nor one match")]
fn the_scan_refuses_a_body_that_is_not_one_match() {
    scan(BODY_WITHOUT_A_MATCH);
}

const CODE_FUNCTIONS: [(&str, &str); 12] = [
    ("analysis.rs", "FindingKind"),
    ("analysis/conversions.rs", "RegistrationIssueKind"),
    ("analysis/ordinary.rs", "DeclarationIssue"),
    ("analysis/ownership.rs", "Finding"),
    ("analysis/scalars.rs", "ScalarFindingKind"),
    ("analysis/typed/collections.rs", "CollectionOverlap"),
    ("analysis/typed/core/scalar.rs", "PrimitiveOverlap"),
    ("analysis/typed/interfaces.rs", "PublicInterfaceFinding"),
    ("analysis/typed/ownership.rs", "OwnershipOverlap"),
    ("analysis/typed/result_use.rs", "ResultDiscard"),
    ("lexer.rs", "DiagnosticKind"),
    ("parser.rs", "FailureKind"),
];

fn function_names(functions: &[CodeFunction]) -> Vec<String> {
    let mut names: Vec<String> = functions
        .iter()
        .map(|function| {
            let path = function.path.to_string_lossy();
            let relative = path
                .rsplit_once("/compiler/src/")
                .map_or(&*path, |(_, tail)| tail);
            format!("{relative} {}", function.owner)
        })
        .collect();
    names.sort();
    names
}

#[test]
fn the_code_functions_are_exactly_the_ones_the_registry_expects() {
    let expected: Vec<String> = CODE_FUNCTIONS
        .iter()
        .map(|(path, owner)| format!("{path} {owner}"))
        .collect();
    assert_eq!(function_names(&code_functions()), expected);
}

#[test]
fn every_code_function_answers_for_every_kind_by_an_exhaustive_match() {
    let functions = code_functions();
    let optional: Vec<_> = functions
        .iter()
        .filter(|function| function.optional)
        .map(|function| format!("{}:{}", function.path.display(), function.line))
        .collect();
    assert_eq!(
        optional.len(),
        3,
        "kinds that may have no code: {optional:?}"
    );
}

#[test]
fn exactly_three_kinds_have_no_code() {
    let mut uncoded: Vec<String> = code_functions()
        .into_iter()
        .flat_map(|function| function.uncoded)
        .collect();
    uncoded.sort();
    assert_eq!(uncoded, NOT_A_FINDING);
    assert_eq!(RegistrationIssueKind::IncompleteSignature.code(), None);
    assert_eq!(FailureKind::ResourceLimit.code(), None);
    for kind in [
        RegistrationIssueKind::FamilySignature,
        RegistrationIssueKind::MissingDestination,
        RegistrationIssueKind::IncompatibleSignature,
        RegistrationIssueKind::DuplicatePair,
        RegistrationIssueKind::OutsideEndpointOwners,
        RegistrationIssueKind::ProtectedIdentity,
        RegistrationIssueKind::ProtectedNumericPair,
        RegistrationIssueKind::UnderdeterminedError,
    ] {
        assert!(kind.code().is_some(), "{kind:?}");
    }
    for kind in [
        FailureKind::Lexical,
        FailureKind::InputMismatch,
        FailureKind::Syntax {
            expected: "pattern",
        },
        FailureKind::MisplacedExpectation,
    ] {
        assert!(kind.code().is_some(), "{kind:?}");
    }
}

#[test]
fn an_incomplete_conversion_signature_is_never_published_as_a_finding() {
    installed(
        "diagnostic_codes::an_incomplete_conversion_signature_is_never_published_as_a_finding",
        |request| {
            fs::write(
                &request.entry,
                "import std::convert::into;\ntype Local = {};\nimplement into<Missing>(value: bool): Local { return Local {}; }\n",
            )
            .unwrap();
            let graph = loader::load_installed(request).unwrap();
            let limits = AnalysisLimits::default();
            let typed = analyze_typed(&graph, limits).expect_finished("the typed run finishes");
            let issues = typed.into_registration_issues().unwrap();
            assert_eq!(
                issues.iter().map(|issue| issue.kind).collect::<Vec<_>>(),
                [RegistrationIssueKind::IncompleteSignature]
            );
            let analysis = ProgramAnalysis::new(&graph, &typed, limits);
            let Compilability::Blocked(Blocker::TypedRejected { findings }) =
                analysis.compilability()
            else {
                panic!("the missing type is a finding");
            };
            let found: Vec<_> = findings
                .iter()
                .map(|finding| (finding.code, finding.site.span.bytes()))
                .collect();
            assert_eq!(found, [("R0400", b"Missing".as_slice())]);
        },
    );
}

#[test]
fn an_unknown_layout_is_never_published_as_a_finding() {
    installed(
        "diagnostic_codes::an_unknown_layout_is_never_published_as_a_finding",
        |request| {
            fs::write(
                &request.entry,
                "type Capture<T> = { work: (T) => T };\ntype Host = { inner: Capture<i32> };\n",
            )
            .unwrap();
            let graph = loader::load_installed(request).unwrap();
            let limits = AnalysisLimits::default();
            let typed = analyze_typed(&graph, limits).expect_finished("the typed run finishes");
            assert_eq!(typed.completion(), TypedCompletion::Incomplete);
            let issues = typed.inventory().declaration_issues();
            assert!(
                !issues.is_empty()
                    && issues
                        .iter()
                        .all(|issue| matches!(issue, DeclarationIssue::UnknownLayout { .. })),
                "{issues:?}"
            );
            assert!(issues.iter().all(|issue| issue.code().is_none()));
            let analysis = ProgramAnalysis::new(&graph, &typed, limits);
            let Compilability::Blocked(Blocker::TypedUnlocated { .. }) = analysis.compilability()
            else {
                panic!("an unknown layout is not a finding");
            };
        },
    );
}
