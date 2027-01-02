use crate::check::{Diagnostic, DriverError};
use crate::driver::{Ending, Expectation, Impossible, Operands, Outcome, Report, Value};
use compiler::source::Span;
use std::collections::BTreeMap;
use std::fmt::Write as _;

pub struct Located {
    pub span: Span,
    pub operands: Option<[Span; 2]>,
}

fn rendered_value(value: &Value) -> String {
    match value {
        Value::I32(value) => value.to_string(),
        Value::Bool(value) => value.to_string(),
    }
}

pub fn render(expectations: &[Expectation], report: &Report) -> String {
    let mut text = String::new();
    if let Ending::Impossible(reason) = report.ending {
        return DriverError::internal(format!(
            "the test program's records cannot be correct: {}; this is a tool failure, not a test result",
            describe(reason)
        ))
        .text();
    }
    for (index, (expectation, outcome)) in expectations.iter().zip(&report.results).enumerate() {
        let Expectation {
            location,
            expression,
        } = expectation;
        let _ = match outcome {
            Outcome::Pass => writeln!(text, "{location}: pass"),
            Outcome::Fail(None) => writeln!(text, "{location}: fail: {expression}"),
            Outcome::Fail(Some(Operands { left, right })) => writeln!(
                text,
                "{location}: fail: {expression}\n  left {}, right {}",
                rendered_value(left),
                rendered_value(right)
            ),
        };
        if let Some(live) = report.live.get(index) {
            let _ = writeln!(text, "  live allocations: {live}");
        }
    }
    let passed = report
        .results
        .iter()
        .filter(|outcome| **outcome == Outcome::Pass)
        .count();
    let _ = writeln!(
        text,
        "rill: {} discovered, {} evaluated, {passed} passed, {} failed",
        expectations.len(),
        report.results.len(),
        report.results.len() - passed
    );
    let how = match report.ending {
        Ending::Complete | Ending::Impossible(_) => return text,
        Ending::Panicked => "the test program panicked".to_owned(),
        Ending::Signaled(signal) => format!("a signal ended the test program ({signal})"),
        Ending::Interrupted(signal) => format!("rill was interrupted by signal {signal}"),
    };
    let _ = writeln!(text, "rill: ended early: {how}");
    if let Some(Expectation {
        location,
        expression,
    }) = expectations.get(report.results.len())
    {
        let _ = writeln!(
            text,
            "rill: first expectation without a record: {location}: {expression}"
        );
        if matches!(report.ending, Ending::Panicked)
            && let Some(live) = report.live.get(report.results.len())
        {
            let _ = writeln!(text, "  live allocations: {live}");
        }
    }
    text
}

fn describe(reason: Impossible) -> String {
    match reason {
        Impossible::Header => "the first line is not the record header".to_owned(),
        Impossible::Malformed => "a line is not a record".to_owned(),
        Impossible::OutOfOrder => {
            "a result is out of order, repeated or past the last expectation".to_owned()
        }
        Impossible::AfterSummary => "a record follows the summary".to_owned(),
        Impossible::SummaryCount => {
            "the summary count differs from the results sent or the expectations discovered"
                .to_owned()
        }
        Impossible::TruncatedLine => "the records end inside a line".to_owned(),
        Impossible::NoSummary => "the program exited with status 0 and sent no summary".to_owned(),
        Impossible::UnexpectedStatus(status) => {
            format!("the program exited with status {status}")
        }
    }
}

pub fn run_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!("{:x}-{nanos:x}", std::process::id())
}

pub fn jsonl_run(
    run_id: String,
    expectations: &[Expectation],
    located: &[Located],
    report: &Report,
) -> String {
    let mut records = Records::new(run_id);
    let discovered = expectations.len();
    if let Ending::Impossible(reason) = report.ending {
        let reason = describe(reason);
        records.driver_failure(
            &format!("the test program's records cannot be correct: {reason}"),
            &reason,
            discovered,
        );
        return records.finish();
    }
    for (place, outcome) in located.iter().zip(&report.results) {
        records.expectation(place, outcome);
    }
    let passed = report
        .results
        .iter()
        .filter(|outcome| **outcome == Outcome::Pass)
        .count();
    let counts = Counts {
        errors: 0,
        discovered,
        evaluated: report.results.len(),
        passed,
        failed: report.results.len() - passed,
    };
    let reason = match report.ending {
        Ending::Complete | Ending::Impossible(_) => None,
        Ending::Panicked => Some("panicked".to_owned()),
        Ending::Signaled(signal) => Some(format!("signal {signal}")),
        Ending::Interrupted(signal) => Some(format!("interrupted {signal}")),
    };
    let outcome = if reason.is_some() || counts.failed > 0 {
        "failed"
    } else {
        "passed"
    };
    let next = report.results.len();
    records.summary(&Summary {
        phase: "expectations",
        outcome,
        exact: true,
        counts,
        reason: reason.as_deref(),
        unrecorded: reason.as_ref().and_then(|_| located.get(next)),
    });
    records.finish()
}

pub fn jsonl_tool_failure(run_id: String, message: &str) -> String {
    let mut records = Records::new(run_id);
    records.driver_failure(message, message, 0);
    records.finish()
}

pub fn jsonl_refusal(run_id: String, diagnostics: &[Diagnostic]) -> String {
    let mut records = Records::new(run_id);
    for diagnostic in diagnostics {
        records.diagnostic(diagnostic);
    }
    records.summary(&Summary {
        phase: "frontEnd",
        outcome: "rejected",
        exact: true,
        counts: Counts {
            errors: diagnostics.len(),
            ..Counts::default()
        },
        reason: None,
        unrecorded: None,
    });
    records.finish()
}

#[derive(Default)]
struct Counts {
    errors: usize,
    discovered: usize,
    evaluated: usize,
    passed: usize,
    failed: usize,
}

struct Summary<'a> {
    phase: &'a str,
    outcome: &'a str,
    exact: bool,
    counts: Counts,
    reason: Option<&'a str>,
    unrecorded: Option<&'a Located>,
}

struct Records {
    run_id: String,
    text: String,
    sequence: usize,
    digests: BTreeMap<String, u64>,
}

impl Records {
    fn new(run_id: String) -> Self {
        Self {
            run_id,
            text: String::new(),
            sequence: 0,
            digests: BTreeMap::new(),
        }
    }

    fn finish(self) -> String {
        self.text
    }

    fn open(&mut self, kind: &str) {
        self.sequence += 1;
        let _ = write!(
            self.text,
            "{{\"schemaVersion\":1,\"runId\":{},\"sequence\":\"{}\",\"kind\":\"{kind}\",\"context\":null,",
            quoted(&self.run_id),
            self.sequence
        );
    }

    fn close(&mut self) {
        self.text.push_str("}\n");
    }

    fn location(&mut self, span: &Span) -> String {
        let snapshot = span.snapshot();
        let identity = snapshot.identity();
        let digest = *self
            .digests
            .entry(identity.to_owned())
            .or_insert_with(|| fnv1a(snapshot.bytes()));
        let mut text = format!(
            "{{\"uri\":{},\"sourceSnapshotId\":\"fnv1a64-{digest:016x}\",\"startByte\":\"{}\",\"endByte\":\"{}\"",
            quoted(&uri(identity)),
            span.start(),
            span.end()
        );
        if let Some((start, end)) = span.coordinates() {
            let _ = write!(
                text,
                ",\"start\":{{\"line\":\"{}\",\"column\":\"{}\"}},\"end\":{{\"line\":\"{}\",\"column\":\"{}\"}}",
                start.line + 1,
                start.scalar + 1,
                end.line + 1,
                end.scalar + 1
            );
        }
        text.push('}');
        text
    }

    fn id(span: &Span) -> String {
        format!(
            "{}#{}-{}",
            uri(span.snapshot().identity()),
            span.start(),
            span.end()
        )
    }

    fn diagnostic(&mut self, diagnostic: &Diagnostic) {
        let primary = match &diagnostic.span {
            Some(span) => format!("{{\"location\":{},\"label\":\"\"}}", self.location(span)),
            None => "null".to_owned(),
        };
        let help = diagnostic.help.map(quoted).unwrap_or_default();
        self.open("diagnostic");
        let _ = write!(
            self.text,
            "\"diagnostic\":{{\"code\":{},\"severity\":\"error\",\"message\":{},\"primary\":{primary},\"related\":[],\"notes\":[],\"help\":[{help}],\"suggestions\":[]}}",
            quoted(diagnostic.code),
            quoted(&diagnostic.message)
        );
        self.close();
    }

    fn expectation(&mut self, located: &Located, outcome: &Outcome) {
        let location = self.location(&located.span);
        let observations = match outcome {
            Outcome::Fail(Some(Operands { left, right })) => {
                let spans = located.operands.as_ref();
                let left = self.observation("left", left, spans.map(|spans| &spans[0]));
                let right = self.observation("right", right, spans.map(|spans| &spans[1]));
                format!("{left},{right}")
            }
            Outcome::Pass | Outcome::Fail(None) => String::new(),
        };
        let status = if *outcome == Outcome::Pass {
            "passed"
        } else {
            "failed"
        };
        self.open("expectationResult");
        let _ = write!(
            self.text,
            "\"expectation\":{{\"id\":{},\"location\":{location},\"expression\":{},\"status\":\"{status}\",\"observations\":[{observations}],\"previewBudget\":{{\"maxDepth\":\"4\",\"maxChildren\":\"8\",\"maxRenderedBytes\":\"4096\"}},\"previewIncomplete\":false}}",
            quoted(&Self::id(&located.span)),
            quoted(&String::from_utf8_lossy(located.span.bytes())),
        );
        self.close();
    }

    fn observation(&mut self, role: &str, value: &Value, span: Option<&Span>) -> String {
        let (word, rendered) = match value {
            Value::I32(value) => ("i32", value.to_string()),
            Value::Bool(value) => ("bool", value.to_string()),
        };
        let (expression, location) = match span {
            Some(span) => (
                String::from_utf8_lossy(span.bytes()).into_owned(),
                format!(",\"location\":{}", self.location(span)),
            ),
            None => (String::new(), String::new()),
        };
        format!(
            "{{\"expression\":{},\"role\":\"{role}\",\"status\":\"captured\"{location},\"type\":\"{word}\",\"rendered\":\"{rendered}\"}}",
            quoted(&expression)
        )
    }

    fn driver_failure(&mut self, message: &str, reason: &str, discovered: usize) {
        self.tool_failure(message);
        self.summary(&Summary {
            phase: "driver",
            outcome: "failed",
            exact: false,
            counts: Counts {
                discovered,
                ..Counts::default()
            },
            reason: Some(reason),
            unrecorded: None,
        });
    }

    fn tool_failure(&mut self, message: &str) {
        self.open("toolFailure");
        let _ = write!(
            self.text,
            "\"failure\":{{\"code\":\"R9000\",\"message\":{},\"phase\":\"driver\",\"analysisTrusted\":false}}",
            quoted(message)
        );
        self.close();
    }

    fn summary(&mut self, summary: &Summary<'_>) {
        let Counts {
            errors,
            discovered,
            evaluated,
            passed,
            failed,
        } = summary.counts;
        let reason = summary
            .reason
            .map(|reason| format!(",\"reason\":{}", quoted(reason)))
            .unwrap_or_default();
        let unrecorded = match summary.unrecorded {
            Some(located) => format!(
                ",\"firstUnrecorded\":{{\"id\":{},\"location\":{},\"expression\":{}}}",
                quoted(&Self::id(&located.span)),
                self.location(&located.span),
                quoted(&String::from_utf8_lossy(located.span.bytes()))
            ),
            None => String::new(),
        };
        self.open("summary");
        let _ = write!(
            self.text,
            "\"summary\":{{\"operation\":\"test\",\"phase\":\"{}\",\"outcome\":\"{}\",\"analysisComplete\":true,\"reportComplete\":{},\"countsExact\":{},\"counts\":{{\"errors\":\"{errors}\",\"warnings\":\"0\",\"expectationsDiscovered\":\"{discovered}\",\"expectationsEvaluated\":\"{evaluated}\",\"expectationsPassed\":\"{passed}\",\"expectationsFailed\":\"{failed}\",\"omittedPrimaryReports\":\"0\"}}{reason}{unrecorded}}}",
            summary.phase, summary.outcome, summary.exact, summary.exact
        );
        self.close();
    }
}

fn quoted(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            character if character.is_control() => {
                let _ = write!(quoted, "\\u{:04x}", u32::from(character));
            }
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

fn uri(identity: &str) -> String {
    let mut uri = String::from("file://");
    for byte in identity.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            uri.push(char::from(byte));
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    uri
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::Severity;
    use compiler::source::Snapshot;

    fn expectations() -> Vec<Expectation> {
        (1..=3)
            .map(|line| Expectation {
                location: format!("a.rill:{line}:8"),
                expression: format!("e{line}"),
            })
            .collect()
    }

    fn report(results: &[Outcome], ending: Ending) -> Report {
        Report {
            results: results.to_vec(),
            live: Vec::new(),
            summary: None,
            ending,
        }
    }

    #[test]
    fn a_complete_run_lists_each_expectation_then_the_counts() {
        let report = report(
            &[Outcome::Pass, Outcome::Fail(None), Outcome::Pass],
            Ending::Complete,
        );
        assert_eq!(
            render(&expectations(), &report),
            "a.rill:1:8: pass\na.rill:2:8: fail: e2\na.rill:3:8: pass\nrill: 3 discovered, 3 evaluated, 2 passed, 1 failed\n"
        );
    }

    #[test]
    fn a_checked_report_prints_live_allocations_for_every_expectation() {
        let mut report = report(
            &[Outcome::Pass, Outcome::Fail(None), Outcome::Pass],
            Ending::Complete,
        );
        report.live = vec![0, 2, 0];
        assert_eq!(
            render(&expectations(), &report),
            "a.rill:1:8: pass\n  live allocations: 0\na.rill:2:8: fail: e2\n  live allocations: 2\na.rill:3:8: pass\n  live allocations: 0\nrill: 3 discovered, 3 evaluated, 2 passed, 1 failed\n"
        );
    }

    #[test]
    fn a_failure_with_operands_shows_them_on_the_line_after_its_text() {
        let report = report(
            &[
                Outcome::Fail(Some(Operands {
                    left: Value::I32(i32::MIN),
                    right: Value::I32(7),
                })),
                Outcome::Fail(None),
            ],
            Ending::Complete,
        );
        assert_eq!(
            render(&expectations(), &report),
            "a.rill:1:8: fail: e1\n  left -2147483648, right 7\na.rill:2:8: fail: e2\nrill: 3 discovered, 2 evaluated, 0 passed, 2 failed\n"
        );
    }

    #[test]
    fn a_failure_with_bool_operands_renders_them_true_and_false() {
        let report = report(
            &[Outcome::Fail(Some(Operands {
                left: Value::Bool(true),
                right: Value::Bool(false),
            }))],
            Ending::Complete,
        );
        assert_eq!(
            render(&expectations(), &report),
            "a.rill:1:8: fail: e1\n  left true, right false\nrill: 3 discovered, 1 evaluated, 0 passed, 1 failed\n"
        );
    }

    #[test]
    fn a_checked_panic_prints_the_pending_count_but_other_early_ends_do_not() {
        let mut panicked = report(&[Outcome::Pass], Ending::Panicked);
        panicked.live = vec![0, 4];
        assert_eq!(
            render(&expectations(), &panicked),
            "a.rill:1:8: pass\n  live allocations: 0\nrill: 3 discovered, 1 evaluated, 1 passed, 0 failed\nrill: ended early: the test program panicked\nrill: first expectation without a record: a.rill:2:8: e2\n  live allocations: 4\n"
        );
        for ending in [Ending::Signaled(9), Ending::Interrupted(2)] {
            let mut early = report(&[Outcome::Pass], ending);
            early.live = vec![0, 4];
            let text = render(&expectations(), &early);
            assert!(
                text.contains("first expectation without a record"),
                "{text}"
            );
            assert!(!text.contains("live allocations: 4"), "{text}");
        }
    }

    #[test]
    fn a_signal_or_an_interrupt_ends_the_run_early_and_names_the_next_expectation() {
        for (ending, how) in [
            (Ending::Signaled(9), "a signal ended the test program (9)"),
            (Ending::Interrupted(2), "rill was interrupted by signal 2"),
        ] {
            assert_eq!(
                render(&expectations(), &report(&[Outcome::Fail(None)], ending)),
                format!(
                    "a.rill:1:8: fail: e1\nrill: 3 discovered, 1 evaluated, 0 passed, 1 failed\nrill: ended early: {how}\nrill: first expectation without a record: a.rill:2:8: e2\n"
                )
            );
        }
    }

    #[test]
    fn a_panic_ends_the_run_early_as_a_panic_and_not_as_a_signal() {
        assert_eq!(
            render(
                &expectations(),
                &report(&[Outcome::Fail(None)], Ending::Panicked)
            ),
            "a.rill:1:8: fail: e1\nrill: 3 discovered, 1 evaluated, 0 passed, 1 failed\nrill: ended early: the test program panicked\nrill: first expectation without a record: a.rill:2:8: e2\n"
        );
    }

    #[test]
    fn an_early_end_after_every_record_names_no_expectation() {
        let report = report(
            &[Outcome::Pass, Outcome::Pass, Outcome::Pass],
            Ending::Signaled(15),
        );
        let text = render(&expectations(), &report);
        assert!(text.ends_with("rill: ended early: a signal ended the test program (15)\n"));
        assert!(!text.contains("first expectation"));
    }

    #[test]
    fn an_impossible_record_reports_a_tool_failure_and_no_result() {
        let report = report(&[Outcome::Pass], Ending::Impossible(Impossible::Malformed));
        assert_eq!(
            render(&expectations(), &report),
            "error[R9000]: the test program's records cannot be correct: a line is not a record; this is a tool failure, not a test result\n"
        );
    }

    #[test]
    fn a_report_prints_every_pass_and_every_failure_and_no_omission_line() {
        let report = report(
            &[Outcome::Fail(None), Outcome::Pass, Outcome::Fail(None)],
            Ending::Complete,
        );
        assert_eq!(
            render(&expectations(), &report),
            "a.rill:1:8: fail: e1\na.rill:2:8: pass\na.rill:3:8: fail: e3\nrill: 3 discovered, 3 evaluated, 1 passed, 2 failed\n"
        );
    }

    #[test]
    fn an_internal_failure_of_the_driver_writes_one_tool_failure_and_a_failed_summary() {
        let records = lines(&jsonl_tool_failure("r".to_owned(), "a finding"));
        assert_eq!(
            records,
            [
                r#"{"schemaVersion":1,"runId":"r","sequence":"1","kind":"toolFailure","context":null,"failure":{"code":"R9000","message":"a finding","phase":"driver","analysisTrusted":false}}"#,
                r#"{"schemaVersion":1,"runId":"r","sequence":"2","kind":"summary","context":null,"summary":{"operation":"test","phase":"driver","outcome":"failed","analysisComplete":true,"reportComplete":false,"countsExact":false,"counts":{"errors":"0","warnings":"0","expectationsDiscovered":"0","expectationsEvaluated":"0","expectationsPassed":"0","expectationsFailed":"0","omittedPrimaryReports":"0"},"reason":"a finding"}}"#,
            ]
        );
    }

    fn source() -> Snapshot {
        Snapshot::capture(
            "/work/a b.rill",
            b"expect 1 == 2;\nexpect true;\nexpect false;\n",
        )
        .unwrap()
    }

    fn located() -> Vec<Located> {
        let snapshot = source();
        [(7, 13), (22, 26), (35, 40)]
            .into_iter()
            .map(|(start, end)| Located {
                span: snapshot.span(start, end).unwrap(),
                operands: None,
            })
            .collect()
    }

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    const FIRST_LOCATION: &str = r#"{"uri":"file:///work/a%20b.rill","sourceSnapshotId":"fnv1a64-443805f287ee941d","startByte":"7","endByte":"13","start":{"line":"1","column":"8"},"end":{"line":"1","column":"14"}}"#;

    const SECOND_LOCATION: &str = r#"{"uri":"file:///work/a%20b.rill","sourceSnapshotId":"fnv1a64-443805f287ee941d","startByte":"22","endByte":"26","start":{"line":"2","column":"8"},"end":{"line":"2","column":"12"}}"#;

    #[test]
    fn quoting_escapes_the_json_specials_and_controls_and_keeps_other_text() {
        assert_eq!(
            quoted("a\"b\\c\nd\re\tf\u{1}g\u{85}h é €"),
            "\"a\\\"b\\\\c\\nd\\re\\tf\\u0001g\\u0085h é €\""
        );
    }

    #[test]
    fn a_uri_percent_encodes_every_byte_outside_the_unreserved_set_and_slash() {
        assert_eq!(uri("/a b/é#?%.rill"), "file:///a%20b/%C3%A9%23%3F%25.rill");
    }

    #[test]
    fn the_snapshot_digest_is_fnv_1a_over_the_bytes() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn a_run_id_is_not_empty_and_needs_no_escaping() {
        let id = run_id();
        assert!(
            !id.is_empty()
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        );
    }

    #[test]
    fn a_failed_expectation_with_operands_carries_two_captured_observations() {
        let mut places = located();
        let snapshot = source();
        places[0].operands = Some([snapshot.span(7, 8).unwrap(), snapshot.span(12, 13).unwrap()]);
        let report = report(
            &[Outcome::Fail(Some(Operands {
                left: Value::I32(i32::MIN),
                right: Value::I32(7),
            }))],
            Ending::Complete,
        );
        let text = jsonl_run("r".to_owned(), &expectations()[..1], &places[..1], &report);
        let records = lines(&text);
        assert_eq!(records.len(), 2);
        assert!(
            records[0].contains(r#""observations":[{"expression":"1","role":"left","status":"captured","location":{"uri":"file:///work/a%20b.rill","#),
            "{}",
            records[0]
        );
        assert!(
            records[0].contains(
                r#""type":"i32","rendered":"-2147483648"},{"expression":"2","role":"right""#
            ),
            "{}",
            records[0]
        );
        assert!(
            records[0].contains(r#""type":"i32","rendered":"7"}],"previewBudget""#),
            "{}",
            records[0]
        );
        assert!(
            records[1].contains(r#""outcome":"failed""#),
            "{}",
            records[1]
        );
    }

    #[test]
    fn a_failed_expectation_with_bool_operands_reports_them_as_bool() {
        let mut places = located();
        let snapshot = source();
        places[0].operands = Some([snapshot.span(7, 8).unwrap(), snapshot.span(12, 13).unwrap()]);
        let report = report(
            &[Outcome::Fail(Some(Operands {
                left: Value::Bool(true),
                right: Value::Bool(false),
            }))],
            Ending::Complete,
        );
        let text = jsonl_run("r".to_owned(), &expectations()[..1], &places[..1], &report);
        let records = lines(&text);
        assert_eq!(records.len(), 2);
        assert!(
            records[0]
                .contains(r#""type":"bool","rendered":"true"},{"expression":"2","role":"right""#),
            "{}",
            records[0]
        );
        assert!(
            records[0].contains(r#""type":"bool","rendered":"false"}],"previewBudget""#),
            "{}",
            records[0]
        );
    }

    #[test]
    fn an_early_end_names_the_reason_and_the_first_expectation_without_a_record() {
        for (ending, reason) in [
            (Ending::Panicked, "panicked"),
            (Ending::Signaled(9), "signal 9"),
            (Ending::Interrupted(15), "interrupted 15"),
        ] {
            let text = jsonl_run(
                "r".to_owned(),
                &expectations(),
                &located(),
                &report(&[Outcome::Pass], ending),
            );
            let records = lines(&text);
            assert_eq!(records.len(), 2, "{text}");
            assert_eq!(
                records[1],
                format!(
                    r#"{{"schemaVersion":1,"runId":"r","sequence":"2","kind":"summary","context":null,"summary":{{"operation":"test","phase":"expectations","outcome":"failed","analysisComplete":true,"reportComplete":true,"countsExact":true,"counts":{{"errors":"0","warnings":"0","expectationsDiscovered":"3","expectationsEvaluated":"1","expectationsPassed":"1","expectationsFailed":"0","omittedPrimaryReports":"0"}},"reason":"{reason}","firstUnrecorded":{{"id":"file:///work/a%20b.rill#22-26","location":{},"expression":"true"}}}}}}"#,
                    SECOND_LOCATION
                )
            );
        }
    }

    #[test]
    fn an_early_end_after_every_record_names_no_expectation_in_the_summary() {
        let text = jsonl_run(
            "r".to_owned(),
            &expectations(),
            &located(),
            &report(
                &[Outcome::Pass, Outcome::Pass, Outcome::Pass],
                Ending::Signaled(15),
            ),
        );
        assert!(text.contains(r#""reason":"signal 15""#));
        assert!(!text.contains("firstUnrecorded"));
    }

    #[test]
    fn an_impossible_record_writes_a_tool_failure_and_a_failed_summary_with_no_result() {
        let report = report(
            &[Outcome::Pass],
            Ending::Impossible(Impossible::UnexpectedStatus(7)),
        );
        let text = jsonl_run("r".to_owned(), &expectations(), &located(), &report);
        let records = lines(&text);
        assert_eq!(
            records,
            [
                r#"{"schemaVersion":1,"runId":"r","sequence":"1","kind":"toolFailure","context":null,"failure":{"code":"R9000","message":"the test program's records cannot be correct: the program exited with status 7","phase":"driver","analysisTrusted":false}}"#,
                r#"{"schemaVersion":1,"runId":"r","sequence":"2","kind":"summary","context":null,"summary":{"operation":"test","phase":"driver","outcome":"failed","analysisComplete":true,"reportComplete":false,"countsExact":false,"counts":{"errors":"0","warnings":"0","expectationsDiscovered":"3","expectationsEvaluated":"0","expectationsPassed":"0","expectationsFailed":"0","omittedPrimaryReports":"0"},"reason":"the program exited with status 7"}}"#,
            ]
        );
    }

    #[test]
    fn jsonl_is_identical_when_live_counts_are_present() {
        let plain = report(&[Outcome::Pass, Outcome::Fail(None)], Ending::Complete);
        let mut checked = report(&[Outcome::Pass, Outcome::Fail(None)], Ending::Complete);
        checked.live = vec![0, 7];
        assert_eq!(
            jsonl_run("r".to_owned(), &expectations(), &located(), &plain),
            jsonl_run("r".to_owned(), &expectations(), &located(), &checked)
        );
    }

    #[test]
    fn a_complete_run_with_a_failure_and_one_without_end_failed_and_passed() {
        let failed = jsonl_run(
            "r".to_owned(),
            &expectations(),
            &located(),
            &report(
                &[Outcome::Pass, Outcome::Fail(None), Outcome::Pass],
                Ending::Complete,
            ),
        );
        assert!(failed.contains(r#""outcome":"failed""#));
        assert!(!failed.contains("reason"));
        let passed = jsonl_run(
            "r".to_owned(),
            &expectations(),
            &located(),
            &report(&[Outcome::Pass; 3], Ending::Complete),
        );
        assert!(passed.contains(r#""outcome":"passed""#));
    }

    #[test]
    fn a_refusal_writes_a_diagnostic_for_each_finding_then_a_rejected_summary() {
        let snapshot = source();
        let diagnostics = [
            Diagnostic {
                code: "R0605",
                message: "a \"quoted\" message".to_owned(),
                help: None,
                severity: Severity::Error,
                span: Some(snapshot.span(7, 13).unwrap()),
                notes: Vec::new(),
            },
            Diagnostic {
                code: "R9000",
                message: "no place".to_owned(),
                help: None,
                severity: Severity::Error,
                span: None,
                notes: Vec::new(),
            },
        ];
        let records = lines(&jsonl_refusal("r".to_owned(), &diagnostics));
        assert_eq!(
            records,
            [
                format!(
                    r#"{{"schemaVersion":1,"runId":"r","sequence":"1","kind":"diagnostic","context":null,"diagnostic":{{"code":"R0605","severity":"error","message":"a \"quoted\" message","primary":{{"location":{FIRST_LOCATION},"label":""}},"related":[],"notes":[],"help":[],"suggestions":[]}}}}"#
                ),
                r#"{"schemaVersion":1,"runId":"r","sequence":"2","kind":"diagnostic","context":null,"diagnostic":{"code":"R9000","severity":"error","message":"no place","primary":null,"related":[],"notes":[],"help":[],"suggestions":[]}}"#.to_owned(),
                r#"{"schemaVersion":1,"runId":"r","sequence":"3","kind":"summary","context":null,"summary":{"operation":"test","phase":"frontEnd","outcome":"rejected","analysisComplete":true,"reportComplete":true,"countsExact":true,"counts":{"errors":"2","warnings":"0","expectationsDiscovered":"0","expectationsEvaluated":"0","expectationsPassed":"0","expectationsFailed":"0","omittedPrimaryReports":"0"}}}"#.to_owned(),
            ]
        );
    }
}
