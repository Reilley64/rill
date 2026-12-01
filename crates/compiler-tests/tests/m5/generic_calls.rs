use super::output::{program, sequence, startup};
use super::*;
use compiler::analysis::ownership::{GraphReport, RootReport, analyze_ownership};
use compiler::analysis::scalars::BodyOwner;

fn function<'a, 'g>(report: &'a GraphReport<'g>, prefix: &str) -> &'a RootReport<'g> {
    report
        .roots()
        .iter()
        .find(|root| {
            root.site().module.path == "main.rill"
                && matches!(root.owner(), BodyOwner::Declaration(_))
                && root.site().span.bytes().starts_with(prefix.as_bytes())
        })
        .unwrap()
}

const KEEP: &str = "function keep<T>(value: T): void { }\n";

#[test]
fn a_user_generic_function_called_with_a_string_reaches_checked_as_one_ordered_sequence() {
    program(
        "generic_calls::a_user_generic_function_called_with_a_string_reaches_checked_as_one_ordered_sequence",
        &format!("{KEEP}keep(\"a\");\n"),
        |_, receipt| {
            let report = analyze_ownership(receipt, AnalysisLimits::default());
            let start = startup(&report);
            assert_eq!(start.completion(), Completion::Checked);
            assert_eq!(
                sequence(&report, start.mir().unwrap()),
                ["init \"a\"", "call function keep<T>(value: T): void"]
            );
            let body = function(&report, "function keep");
            assert_eq!(body.completion(), Completion::Checked);
            assert_eq!(sequence(&report, body.mir().unwrap()), ["drop value: T"]);
        },
    );
}
