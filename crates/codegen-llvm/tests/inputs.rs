mod support;

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

const HELLO: &str = "import std::{log, panic};
import std::env::{inputs, args};
import std::collection::{get as at};
import std::string::append;
import std::option::Option;

guard let snapshot = inputs() else {
  panic(\"startup inputs are unavailable\");
}
guard let arguments = args(&snapshot) else {
  panic(\"an argument is not valid UTF-8\");
}

let name = match (at(&arguments, 1u64)) {
  Option.Some(given) => given,
  Option.None => &\"world\",
};

let mut greeting = \"Hello \";
append(&mut greeting, name);
log(&greeting);
";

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
