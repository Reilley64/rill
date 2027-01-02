use compiler::analysis::compilable::messages;
use compiler::analysis::compilable::{
    Blocker, Compilability, ProgramAnalysis, TestCompilability, UNSUPPORTED_SHAPE,
    UncheckedFunction, UncheckedReason,
};
#[cfg(feature = "llvm")]
use compiler::analysis::compilable::{CompilableProgram, TestProgram};
use compiler::analysis::ownership::Finding;
use compiler::analysis::scalars::Site;
use compiler::analysis::typed::{TypedReport, analyze_typed};
use compiler::analysis::{AnalysisLimits, Run, Statistics};
use compiler::loader::{self, FailureKind, Graph, InstalledRequest, Limits};
use compiler::source::Span;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

pub const HOST_TARGET: &str = env!("RILL_HOST_TARGET");
pub const PRIMARY_REPORT_LIMIT: usize = 20;
pub const SOURCE_FAILURE: u8 = 1;
pub const INVOCATION_ERROR: u8 = 2;
pub const ANALYSIS_INCOMPLETE: u8 = 3;

const INTERNAL_FAILURE: &str = "R9000";
pub const INVALID_BUILD_SETTING: &str = "R0601";
pub const UNAVAILABLE_CONTEXT: &str = "R0602";
pub const INVALID_INVOCATION: &str = "R0603";
pub const IO_FAILURE: &str = "R0604";
pub const UNCHECKED_FUNCTION: &str = "R0702";
pub const DEAD_ARM: &str = "R0703";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

pub struct Diagnostic {
    pub code: &'static str,
    pub message: String,
    pub help: Option<&'static str>,
    pub severity: Severity,
    pub span: Option<Span>,
    pub notes: Vec<Note>,
}

pub struct Note {
    pub text: String,
    pub span: Option<Span>,
}

pub struct DriverError {
    pub code: &'static str,
    pub message: String,
}

impl DriverError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invocation(message: impl Into<String>) -> Self {
        Self::new(INVALID_INVOCATION, message)
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self::new(IO_FAILURE, message)
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(UNAVAILABLE_CONTEXT, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(INTERNAL_FAILURE, message)
    }

    pub fn report(&self, status: u8) -> ExitCode {
        self.print();
        ExitCode::from(status)
    }

    pub fn print(&self) {
        eprint!("{}", self.text());
    }

    pub fn text(&self) -> String {
        let mut report = String::new();
        render(
            &mut report,
            &Diagnostic {
                code: self.code,
                message: self.message.clone(),
                help: None,
                severity: Severity::Error,
                span: None,
                notes: Vec::new(),
            },
        );
        report
    }
}

pub trait Observer {
    fn loaded(&mut self, graph: &Graph) -> Result<(), DriverError>;
    fn refused(&mut self, diagnostics: &[Diagnostic]);
    fn failed(&mut self, diagnostics: &[&Diagnostic]);
}

struct Ignore;

impl Observer for Ignore {
    fn loaded(&mut self, _: &Graph) -> Result<(), DriverError> {
        Ok(())
    }

    fn refused(&mut self, _: &[Diagnostic]) {}

    fn failed(&mut self, _: &[&Diagnostic]) {}
}

pub fn run(entry: &str) -> ExitCode {
    with_analysis(entry, false, |_, _, analysis, limits, observer| {
        match (analysis.compilability(), analysis.test_compilability()) {
            (Compilability::Compilable(_), TestCompilability::Testable(_)) => {
                warn_advisory(analysis);
                ExitCode::SUCCESS
            }
            (program, tests) => refuse(
                [
                    match program {
                        Compilability::Compilable(_) => None,
                        Compilability::Blocked(blocker) => Some(blocker),
                    },
                    match tests {
                        TestCompilability::Testable(_) => None,
                        TestCompilability::Blocked(blocker) => Some(blocker),
                    },
                ]
                .into_iter()
                .flatten(),
                limits,
                observer,
            ),
        }
    })
}

#[cfg(feature = "llvm")]
pub fn with_program(
    entry: &str,
    compilable: impl FnOnce(&Graph, &TypedReport<'_>, &CompilableProgram<'_, '_>) -> ExitCode,
) -> ExitCode {
    with_analysis(
        entry,
        false,
        |graph, typed, analysis, limits, observer| match analysis.compilability() {
            Compilability::Compilable(program) => compilable(graph, typed, &program),
            Compilability::Blocked(blocker) => refuse([blocker], limits, observer),
        },
    )
}

#[cfg(feature = "llvm")]
pub fn with_test_program(
    entry: &str,
    observer: &mut dyn Observer,
    testable: impl FnOnce(&Graph, &TypedReport<'_>, &TestProgram<'_, '_>) -> ExitCode,
) -> ExitCode {
    with_analysis_refusing(
        entry,
        true,
        observer,
        |graph, typed, analysis, limits, observer| match analysis.test_compilability() {
            TestCompilability::Testable(program) => testable(graph, typed, &program),
            TestCompilability::Blocked(blocker) => refuse([blocker], limits, observer),
        },
    )
}

fn with_analysis(
    entry: &str,
    test_mode: bool,
    decide: impl FnOnce(
        &Graph,
        &TypedReport<'_>,
        &ProgramAnalysis<'_, '_>,
        AnalysisLimits,
        &mut dyn Observer,
    ) -> ExitCode,
) -> ExitCode {
    with_analysis_refusing(entry, test_mode, &mut Ignore, decide)
}

fn with_analysis_refusing(
    entry: &str,
    test_mode: bool,
    observer: &mut dyn Observer,
    decide: impl FnOnce(
        &Graph,
        &TypedReport<'_>,
        &ProgramAnalysis<'_, '_>,
        AnalysisLimits,
        &mut dyn Observer,
    ) -> ExitCode,
) -> ExitCode {
    if !Path::new(entry).is_file() {
        return DriverError::invocation(format!(
            "entry '{}' is not a readable file",
            escape(entry)
        ))
        .report(INVOCATION_ERROR);
    }
    let request = InstalledRequest {
        entry: entry.into(),
        target: HOST_TARGET.into(),
        options: Default::default(),
        test_mode,
        limits: Limits::default(),
    };
    let graph = match loader::load_installed(request) {
        Ok(graph) => graph,
        Err(failure) => return load_failure(failure, observer),
    };
    if let Err(error) = observer.loaded(&graph) {
        return error.report(INVOCATION_ERROR);
    }
    let limits = AnalysisLimits::default();
    let typed = match analyze_typed(&graph, limits) {
        Run::Finished(typed) => typed,
        Run::ResourceLimit(limited) => {
            let blocker = Blocker::ResourceLimit {
                statistics: limited.statistics(),
            };
            return blocked(blocker, limits, observer);
        }
    };
    let analysis = ProgramAnalysis::new(&graph, &typed, limits);
    decide(&graph, &typed, &analysis, limits, observer)
}

fn same_place(left: &Site<'_>, right: &Site<'_>) -> bool {
    left.span.snapshot().identity() == right.span.snapshot().identity()
        && (left.span.start(), left.span.end()) == (right.span.start(), right.span.end())
}

fn refuse<'r, 'g: 'r>(
    blockers: impl IntoIterator<Item = Blocker<'r, 'g>>,
    limits: AnalysisLimits,
    observer: &mut dyn Observer,
) -> ExitCode {
    let mut sites: Vec<Site<'g>> = Vec::new();
    for blocker in blockers {
        match blocker {
            Blocker::Incomplete { site } => {
                if !sites.iter().any(|known| same_place(known, &site)) {
                    sites.push(site);
                }
            }
            other => return blocked(other, limits, observer),
        }
    }
    reject(
        sites
            .into_iter()
            .map(|site| Diagnostic {
                code: UNSUPPORTED_SHAPE,
                message: "valid source whose shape the compiler cannot compile yet".into(),
                help: None,
                severity: Severity::Error,
                span: Some(site.span.clone()),
                notes: Vec::new(),
            })
            .collect(),
        observer,
    )
}

fn blocked(
    blocker: Blocker<'_, '_>,
    limits: AnalysisLimits,
    observer: &mut dyn Observer,
) -> ExitCode {
    match blocker {
        Blocker::Incomplete { .. } => unreachable!("an unsupported shape is reported by refuse"),
        Blocker::SourceRejected { findings } => reject(
            findings
                .into_iter()
                .map(|finding| Diagnostic {
                    code: finding.code(),
                    message: if finding.code() == INTERNAL_FAILURE {
                        internal_failure_message(finding)
                    } else {
                        messages::ownership(finding.code()).into()
                    },
                    help: None,
                    severity: Severity::Error,
                    span: Some(finding.site.span.clone()),
                    notes: Vec::new(),
                })
                .collect(),
            observer,
        ),
        Blocker::TypedRejected { findings } => {
            if findings.is_empty() {
                let (report, status) = unlocated_rejection();
                eprint!("{report}");
                return ExitCode::from(status);
            }
            reject(
                findings
                    .into_iter()
                    .map(|finding| Diagnostic {
                        code: finding.code,
                        message: finding.description.into(),
                        help: finding.help,
                        severity: Severity::Error,
                        span: Some(finding.site.span.clone()),
                        notes: Vec::new(),
                    })
                    .collect(),
                observer,
            )
        }
        Blocker::TypedUnlocated { core_blockers } => {
            let reasons: Vec<&str> = core_blockers
                .into_iter()
                .map(messages::core_blocker)
                .collect();
            incomplete(&format!(
                "typed analysis could not finish and names no source site ({})",
                reasons.join("; ")
            ))
        }
        Blocker::ResourceLimit { statistics } => limit_reached(&exhausted(statistics, limits)),
    }
}

fn exhausted(statistics: Statistics, limits: AnalysisLimits) -> String {
    let reached: Vec<String> = [
        ("work", statistics.work, limits.max_work),
        ("entries", statistics.entries, limits.max_entries),
        ("depth", statistics.max_depth, limits.max_depth),
    ]
    .into_iter()
    .filter(|&(_, used, cap)| used >= cap)
    .map(|(name, used, cap)| format!("{name} {used} of {cap}"))
    .collect();
    if reached.is_empty() {
        "an analysis limit".into()
    } else {
        reached.join(", ")
    }
}

fn load_failure(failure: loader::Failure, observer: &mut dyn Observer) -> ExitCode {
    let failure = match failure {
        Run::Finished(failure) => failure,
        Run::ResourceLimit(limited) => {
            return limit_reached(&format!("the loader limit ({})", limited.message));
        }
    };
    match failure.kind {
        FailureKind::SourceRejected if !failure.findings.is_empty() => reject(
            failure
                .findings
                .into_iter()
                .map(|finding| Diagnostic {
                    code: finding.code,
                    message: finding.message,
                    help: None,
                    severity: Severity::Error,
                    span: finding.span,
                    notes: Vec::new(),
                })
                .collect(),
            observer,
        ),
        FailureKind::SourceRejected => reject(
            vec![Diagnostic {
                code: INTERNAL_FAILURE,
                message: located_message(failure.message, failure.path),
                help: None,
                severity: Severity::Error,
                span: None,
                notes: Vec::new(),
            }],
            observer,
        ),
        FailureKind::InputFailure | FailureKind::SourceChanged => {
            DriverError::io(located_message(failure.message, failure.path)).report(SOURCE_FAILURE)
        }
        FailureKind::InvalidRequest => {
            DriverError::invocation(failure.message).report(INVOCATION_ERROR)
        }
        FailureKind::InstallationUnavailable => {
            DriverError::unavailable(located_message(failure.message, failure.path))
                .report(SOURCE_FAILURE)
        }
    }
}

fn located_message(mut message: String, path: Option<PathBuf>) -> String {
    if let Some(path) = path {
        let _ = write!(message, ": {}", path.display());
    }
    message
}

fn internal_failure_message(finding: &Finding<'_>) -> String {
    let value = String::from_utf8_lossy(finding.site.span.bytes())
        .trim()
        .to_string();
    internal_failure_text(&value, finding.internal_function())
}

fn internal_failure_text(value: &str, function: Option<&str>) -> String {
    match function {
        Some(name) => format!(
            "the lowering of {name} returned with the owned value {value:?} still initialised and no cleanup emitted; this is a compiler failure, not a source error"
        ),
        None => format!(
            "the lowering left the owned value {value:?} initialised where a body ends with no cleanup emitted; this is a compiler failure, not a source error"
        ),
    }
}

#[cfg(test)]
mod end_owned_report {
    use super::internal_failure_text;

    #[test]
    fn an_internal_ownership_failure_names_the_function_and_the_value() {
        let named = internal_failure_text("s", Some("f"));
        assert!(
            named.starts_with(
                "the lowering of f returned with the owned value \"s\" still initialised"
            ),
            "{named}"
        );
        assert!(
            named.ends_with("this is a compiler failure, not a source error"),
            "{named}"
        );
        let anonymous = internal_failure_text("s", None);
        assert!(
            anonymous.starts_with("the lowering left the owned value \"s\" initialised"),
            "{anonymous}"
        );
        assert!(
            anonymous.ends_with("this is a compiler failure, not a source error"),
            "{anonymous}"
        );
    }
}

fn reject(mut diagnostics: Vec<Diagnostic>, observer: &mut dyn Observer) -> ExitCode {
    diagnostics.sort_by_key(|diagnostic| {
        diagnostic.span.as_ref().map(|span| {
            (
                span.snapshot().identity().to_owned(),
                span.start(),
                span.end(),
            )
        })
    });
    let internal: Vec<&Diagnostic> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == INTERNAL_FAILURE)
        .collect();
    if internal.is_empty() {
        observer.refused(&diagnostics);
    } else {
        observer.failed(&internal);
    }
    let mut report = String::new();
    for diagnostic in diagnostics.iter().take(PRIMARY_REPORT_LIMIT) {
        render(&mut report, diagnostic);
    }
    if let Some(omitted) = diagnostics
        .len()
        .checked_sub(PRIMARY_REPORT_LIMIT)
        .filter(|&n| n > 0)
    {
        report.push_str(&omission(omitted, PRIMARY_REPORT_LIMIT));
    }
    eprint!("{report}");
    ExitCode::from(if internal.is_empty() {
        SOURCE_FAILURE
    } else {
        ANALYSIS_INCOMPLETE
    })
}

pub fn omission(omitted: usize, limit: usize) -> String {
    format!("rill: {omitted} more reports omitted; the limit is {limit}\n")
}

fn unlocated_rejection() -> (String, u8) {
    let mut report = String::new();
    render(
        &mut report,
        &Diagnostic {
            code: INTERNAL_FAILURE,
            message: "the program is rejected for a finding this report does not locate".into(),
            help: None,
            severity: Severity::Error,
            span: None,
            notes: Vec::new(),
        },
    );
    (report, ANALYSIS_INCOMPLETE)
}

type WarnKey = (String, usize, &'static str);

fn warn_key(site: &Site<'_>, code: &'static str) -> WarnKey {
    (site.module.path.clone(), site.span.start(), code)
}

fn warn_advisory(analysis: &ProgramAnalysis<'_, '_>) {
    let mut entries: Vec<(WarnKey, Diagnostic)> = Vec::new();
    for function in analysis.unchecked_functions() {
        let site = function.site;
        entries.push((warn_key(&site, UNCHECKED_FUNCTION), warning(&function)));
    }
    for site in analysis.dead_arms() {
        entries.push((warn_key(&site, DEAD_ARM), dead_arm_warning(&site)));
    }
    if entries.is_empty() {
        return;
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut report = String::new();
    for (_, diagnostic) in entries.iter().take(PRIMARY_REPORT_LIMIT) {
        render(&mut report, diagnostic);
    }
    if let Some(omitted) = entries
        .len()
        .checked_sub(PRIMARY_REPORT_LIMIT)
        .filter(|&n| n > 0)
    {
        report.push_str(&omission(omitted, PRIMARY_REPORT_LIMIT));
    }
    eprint!("{report}");
}

fn dead_arm_warning(site: &Site<'_>) -> Diagnostic {
    Diagnostic {
        code: DEAD_ARM,
        message: "match arm that can never be selected".to_owned(),
        help: None,
        severity: Severity::Warning,
        span: Some(site.span.clone()),
        notes: Vec::new(),
    }
}

const NOT_FULLY_CHECKED: &str =
    "was not fully checked, so ownership errors in it may not be reported";
const CONSTRUCT_NOTE: &str = "the ownership check does not support this yet";
const DECLARATION_NOTE: &str =
    "the ownership check does not support a declaration of this form yet";
const CANCELLATION_NOTE: &str =
    "the ownership check could not decide whether this is safe if the function is cancelled";
const NOT_REACHED_NOTE: &str = "neither the entry file's startup nor an expectation reaches it";
const DISPOSE_NO_DROP_NOTE: &str = "the ownership check reads a dispose body only where code it could follow drops a value known to be of this type, and it found none";

fn warning(function: &UncheckedFunction<'_>) -> Diagnostic {
    let subject = match (function.implementation, function.name) {
        (true, Some(name)) => format!("this implementation of `{name}`"),
        (true, None) => "this implementation".to_owned(),
        (false, Some(name)) => format!("the function `{name}`"),
        (false, None) => "this function".to_owned(),
    };
    let (text, span) = match function.reason {
        UncheckedReason::Construct(site) => (CONSTRUCT_NOTE, Some(site.span.clone())),
        UncheckedReason::Declaration => (DECLARATION_NOTE, None),
        UncheckedReason::Cancellation => (CANCELLATION_NOTE, None),
        UncheckedReason::DisposeWithoutFrame => (DISPOSE_NO_DROP_NOTE, None),
    };
    Diagnostic {
        code: UNCHECKED_FUNCTION,
        message: format!("{subject} {NOT_FULLY_CHECKED}"),
        help: None,
        severity: Severity::Warning,
        span: Some(function.site.span.clone()),
        notes: vec![
            Note {
                text: text.to_owned(),
                span,
            },
            Note {
                text: NOT_REACHED_NOTE.to_owned(),
                span: None,
            },
        ],
    }
}

fn render(report: &mut String, diagnostic: &Diagnostic) {
    let message = escape(&diagnostic.message);
    let severity = match diagnostic.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    writeln!(report, "{severity}[{}]: {message}", diagnostic.code).unwrap();
    let gutter = diagnostic
        .span
        .as_ref()
        .map_or(1, |span| excerpt(report, span));
    for note in &diagnostic.notes {
        let _ = writeln!(
            report,
            "{} = note: {}",
            " ".repeat(gutter),
            escape(&note.text)
        );
        if let Some(span) = &note.span {
            let _ = excerpt(report, span);
        }
    }
    if let Some(help) = diagnostic.help {
        let _ = writeln!(report, "{} = help: {}", " ".repeat(gutter), escape(help));
    }
}

fn excerpt(report: &mut String, span: &Span) -> usize {
    let _ = writeln!(report, " --> {}", location(span));
    let Some((start, _)) = span.coordinates() else {
        return 1;
    };
    let bytes = span.snapshot().bytes();
    let line_start = span.start() - start.utf8;
    let line_end = bytes[span.start()..]
        .iter()
        .position(|byte| matches!(byte, b'\n' | b'\r'))
        .map_or(bytes.len(), |offset| span.start() + offset);
    let line = String::from_utf8_lossy(&bytes[line_start..line_end]);
    let number = (start.line + 1).to_string();
    let gutter = " ".repeat(number.len());
    let skipped = escape(&String::from_utf8_lossy(&bytes[line_start..span.start()]));
    let marked_end = span.end().min(line_end);
    let marked = escape(&String::from_utf8_lossy(&bytes[span.start()..marked_end]));
    let width = marked.chars().count().max(1);
    let _ = writeln!(report, "{gutter} |");
    let _ = writeln!(report, "{number} | {}", escape(&line));
    let _ = writeln!(
        report,
        "{gutter} | {}{}",
        " ".repeat(skipped.chars().count()),
        "^".repeat(width)
    );
    number.len()
}

pub fn location(span: &Span) -> String {
    let identity = escape(span.snapshot().identity());
    match span.coordinates() {
        Some((start, _)) => format!("{identity}:{}:{}", start.line + 1, start.scalar + 1),
        None => format!("{identity}:byte {}", span.start()),
    }
}

pub fn escape(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            if c.is_control() {
                c.escape_default().collect::<Vec<_>>()
            } else {
                vec![c]
            }
        })
        .collect()
}

fn limit_reached(limit: &str) -> ExitCode {
    incomplete(&format!("reached {limit}"))
}

fn incomplete(reason: &str) -> ExitCode {
    report_failure(
        &format!("analysis is incomplete: {reason}; this is not a passed check"),
        ANALYSIS_INCOMPLETE,
    )
}

fn report_failure(message: &str, status: u8) -> ExitCode {
    eprintln!("rill: {}", escape(message));
    ExitCode::from(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rejection_with_no_location_is_an_internal_failure_with_status_three() {
        let (report, status) = unlocated_rejection();
        assert_eq!(
            report,
            "error[R9000]: the program is rejected for a finding this report does not locate\n"
        );
        assert_eq!(status, 3);
    }

    fn load_failure_with(code: &'static str) -> loader::FinishedFailure {
        loader::FinishedFailure {
            kind: FailureKind::SourceRejected,
            path: None,
            span: None,
            message: String::new(),
            findings: vec![loader::Finding {
                code,
                span: None,
                message: "a finding".into(),
                candidates: Vec::new(),
                witnesses: Vec::new(),
            }],
            partial: Box::default(),
        }
    }

    #[test]
    fn a_loader_finding_with_the_internal_code_exits_3_and_a_source_finding_exits_1() {
        assert_eq!(
            load_failure(Run::Finished(load_failure_with("R9000")), &mut Ignore),
            ExitCode::from(ANALYSIS_INCOMPLETE)
        );
        assert_eq!(
            load_failure(Run::Finished(load_failure_with("R0001")), &mut Ignore),
            ExitCode::from(SOURCE_FAILURE)
        );
    }

    #[derive(Default)]
    struct Recording {
        refused: Vec<&'static str>,
        failed: Vec<String>,
    }

    impl Observer for Recording {
        fn loaded(&mut self, _: &Graph) -> Result<(), DriverError> {
            Ok(())
        }

        fn refused(&mut self, diagnostics: &[Diagnostic]) {
            self.refused
                .extend(diagnostics.iter().map(|diagnostic| diagnostic.code));
        }

        fn failed(&mut self, diagnostics: &[&Diagnostic]) {
            self.failed.extend(
                diagnostics
                    .iter()
                    .map(|diagnostic| diagnostic.message.clone()),
            );
        }
    }

    #[test]
    fn a_loader_finding_with_the_internal_code_is_a_tool_failure_not_a_refusal() {
        let mut observer = Recording::default();
        load_failure(Run::Finished(load_failure_with("R9000")), &mut observer);
        assert_eq!(observer.refused, Vec::<&str>::new());
        assert_eq!(observer.failed, vec!["a finding"]);
    }

    #[test]
    fn a_source_rejection_with_no_finding_is_a_tool_failure_with_status_three() {
        let mut observer = Recording::default();
        let mut failure = load_failure_with("R9000");
        failure.findings.clear();
        failure.message = "the loader's own words".into();
        failure.path = Some("/work/app/main.rill".into());
        assert_eq!(
            load_failure(Run::Finished(failure), &mut observer),
            ExitCode::from(ANALYSIS_INCOMPLETE)
        );
        assert_eq!(observer.refused, Vec::<&str>::new());
        assert_eq!(
            observer.failed,
            vec!["the loader's own words: /work/app/main.rill"]
        );
    }

    #[test]
    fn a_source_rejection_with_no_finding_and_no_path_keeps_only_the_loader_message() {
        let mut observer = Recording::default();
        let mut failure = load_failure_with("R9000");
        failure.findings.clear();
        failure.message = "the loader's own words".into();
        load_failure(Run::Finished(failure), &mut observer);
        assert_eq!(observer.failed, vec!["the loader's own words"]);
    }

    #[test]
    fn an_installation_that_cannot_supply_the_load_exits_one_without_a_finding() {
        let mut observer = Recording::default();
        let failure = loader::FinishedFailure {
            kind: FailureKind::InstallationUnavailable,
            path: None,
            span: None,
            message: "cannot locate the running toolchain executable".into(),
            findings: Vec::new(),
            partial: Box::default(),
        };
        assert_eq!(
            load_failure(Run::Finished(failure), &mut observer),
            ExitCode::from(SOURCE_FAILURE)
        );
        assert_eq!(observer.refused, Vec::<&str>::new());
        assert_eq!(observer.failed, Vec::<String>::new());
    }

    #[test]
    fn a_loader_source_finding_is_a_refusal_not_a_tool_failure() {
        let mut observer = Recording::default();
        load_failure(Run::Finished(load_failure_with("R0001")), &mut observer);
        assert_eq!(observer.refused, vec!["R0001"]);
        assert_eq!(observer.failed, Vec::<String>::new());
    }
}
