mod support;

use support::HELLO;

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
fn built(test: &str, source: &str) -> Option<support::Built> {
    let built = support::emit(test, source)?;
    assert_eq!(built.error, None);
    Some(built)
}

#[test]
fn the_acceptance_program_greets_the_first_argument() {
    let Some(built) = built("the_acceptance_program_greets_the_first_argument", HELLO) else {
        return;
    };
    let output = built.run_checking(&[OsString::from("Ada")]);
    assert_eq!(output.stdout, b"Hello Ada\n");
    assert_eq!(output.stderr, b"live allocations: 0\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn the_acceptance_program_greets_the_world_without_an_argument() {
    let Some(built) = built(
        "the_acceptance_program_greets_the_world_without_an_argument",
        HELLO,
    ) else {
        return;
    };
    let output = built.run_checking(&[]);
    assert_eq!(output.stdout, b"Hello world\n");
    assert_eq!(output.stderr, b"live allocations: 0\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn a_non_utf8_argument_ends_the_acceptance_program_through_its_guard_with_no_cleanup() {
    let Some(built) = built(
        "a_non_utf8_argument_ends_the_acceptance_program_through_its_guard_with_no_cleanup",
        HELLO,
    ) else {
        return;
    };
    let output = built.run_checking(&[OsString::from_vec(vec![0x66, 0xff])]);
    assert_eq!(output.stdout, b"");
    assert_eq!(
        output.stderr,
        b"panic: an argument is not valid UTF-8\nlive allocations: 5\n".as_slice()
    );
    assert_eq!(output.status.code(), Some(101));
}
