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
    let mut found = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    for (at, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with("pub fn code(") {
            continue;
        }
        let indent = &line[..line.len() - trimmed.len()];
        let optional = trimmed.ends_with("-> Option<&'static str> {");
        assert!(
            optional || trimmed.ends_with("-> &'static str {"),
            "{}:{} returns something other than a code: {trimmed}",
            path.display(),
            at + 1
        );
        let end = lines[at + 1..]
            .iter()
            .position(|next| *next == format!("{indent}}}"))
            .map(|offset| at + 1 + offset)
            .unwrap_or_else(|| panic!("{}:{} has no end", path.display(), at + 1));
        let mut uncoded = Vec::new();
        for (offset, body) in lines[at + 1..end].iter().enumerate() {
            let arm = body.trim();
            assert!(
                !arm.starts_with("_ =>"),
                "{}:{} gives every other kind one answer: {body}",
                path.display(),
                at + 2 + offset
            );
            if let Some(pattern) = arm.strip_suffix("=> None,") {
                uncoded.push(pattern.trim().to_owned());
            }
        }
        found.push(CodeFunction {
            path: path.to_path_buf(),
            line: at + 1,
            optional,
            uncoded,
        });
    }
    found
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

#[test]
fn every_code_function_answers_for_every_kind_by_an_exhaustive_match() {
    let functions = code_functions();
    assert!(
        functions.len() >= 10,
        "found {} code functions",
        functions.len()
    );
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
            let typed = analyze_typed(&graph, limits);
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
            let typed = analyze_typed(&graph, limits);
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
