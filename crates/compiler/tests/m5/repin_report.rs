use crate::limit::report_path;
use std::ffi::OsString;

#[test]
#[should_panic(expected = "RILL_REPIN_REPORT is set while CI is set")]
fn report_mode_is_refused_when_ci_is_set() {
    report_path(
        Some(OsString::from("pins.tsv")),
        Some(OsString::from("true")),
    );
}

#[test]
fn report_mode_is_allowed_outside_ci() {
    assert_eq!(
        report_path(Some(OsString::from("pins.tsv")), None),
        Some(OsString::from("pins.tsv"))
    );
}

#[test]
fn ci_without_report_mode_asserts_every_pin() {
    assert_eq!(report_path(None, Some(OsString::from("true"))), None);
}
