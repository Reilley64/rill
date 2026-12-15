use crate::driver::{Ending, Expectation, Operands, Outcome, Report, Value};
use std::fmt::Write as _;

pub fn render(expectations: &[Expectation], report: &Report) -> String {
    let mut text = String::new();
    if let Ending::Impossible(reason) = report.ending {
        let _ = writeln!(
            text,
            "rill: the test program wrote a record that cannot be correct ({reason:?}); this is a tool failure, not a test result"
        );
        return text;
    }
    for (expectation, outcome) in expectations.iter().zip(&report.results) {
        let Expectation {
            location,
            expression,
        } = expectation;
        let _ = match outcome {
            Outcome::Pass => writeln!(text, "{location}: pass"),
            Outcome::Fail(None) => writeln!(text, "{location}: fail: {expression}"),
            Outcome::Fail(Some(Operands { left, right })) => {
                let (Value::I32(left), Value::I32(right)) = (left, right);
                writeln!(
                    text,
                    "{location}: fail: {expression}\n  left {left}, right {right}"
                )
            }
        };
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
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::{Impossible, Operands, Value};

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
            "rill: the test program wrote a record that cannot be correct (Malformed); this is a tool failure, not a test result\n"
        );
    }
}
