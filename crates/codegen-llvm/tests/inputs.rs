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

const HOLD: &str = "import std::panic;
import std::env::{inputs, args};

guard let snapshot = inputs() else {
  panic(\"a\");
}
guard let arguments = args(&snapshot) else {
  panic(\"b\");
}
";

#[test]
fn the_startup_inputs_and_its_text_arguments_are_dropped_at_scope_end_with_nothing_live() {
    let Some(built) = built(
        "the_startup_inputs_and_its_text_arguments_are_dropped_at_scope_end_with_nothing_live",
        HOLD,
    ) else {
        return;
    };
    let output = built.run_checking(&[OsString::from("Ada"), OsString::from("")]);
    assert_eq!(output.stdout, b"");
    assert_eq!(output.stderr, b"live allocations: 0\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn a_bytes_drop_lowers_to_the_bytes_glue_and_no_text_glue() {
    let Some(built) = built(
        "a_bytes_drop_lowers_to_the_bytes_glue_and_no_text_glue",
        "import std::panic;\nimport std::env::inputs;\n\nguard let snapshot = inputs() else {\n  panic(\"a\");\n}\n",
    ) else {
        return;
    };
    let object = std::fs::read(built.object()).unwrap();
    let has = |needle: &[u8]| object.windows(needle.len()).any(|window| window == needle);
    assert!(has(b"rill.drop.list<bytes>"));
    assert!(has(b"rill.drop.bytes"));
    assert!(!has(b"rill.drop.string"));
    assert!(!has(b"rill.drop.list<string>"));
    let output = built.run_checking(&[OsString::from("Ada")]);
    assert_eq!(output.stderr, b"live allocations: 0\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn a_result_crosses_a_user_function_through_the_callers_result_pointer() {
    let Some(built) = built(
        "a_result_crosses_a_user_function_through_the_callers_result_pointer",
        "import std::{List, Result, log, panic};\nimport std::env::{inputs, args, Inputs, EnvError};\nimport std::collection::{get as at};\nimport std::option::Option;\n\nfunction arguments(source: &Inputs): Result<List<string>, EnvError> {\n  return args(source);\n}\n\nguard let snapshot = inputs() else {\n  panic(\"a\");\n}\nguard let list = arguments(&snapshot) else {\n  panic(\"b\");\n}\nlet name = match (at(&list, 0u64)) {\n  Option.Some(first) => first,\n  Option.None => &\"none\",\n};\nlog(name);\n",
    ) else {
        return;
    };
    let output = built.run_checking(&[]);
    assert!(output.stdout.ends_with(b"/program\n") || output.stdout.ends_with(b"/checking\n"));
    assert_eq!(output.stderr, b"live allocations: 0\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn a_list_is_one_pointer_word_in_a_result_whatever_its_declared_fields_say() {
    let Some(built) = built(
        "a_list_is_one_pointer_word_in_a_result_whatever_its_declared_fields_say",
        "import std::{List, Result, log, panic};\nimport std::env::{inputs, args, Inputs, EnvError};\nimport std::collection::{get as at};\nimport std::option::Option;\n\nfunction arguments(source: &Inputs): Result<List<string>, EnvError> {\n  return args(source);\n}\n\nguard let snapshot = inputs() else {\n  panic(\"a\");\n}\nguard let list = arguments(&snapshot) else {\n  panic(\"b\");\n}\nlet name = match (at(&list, 2u64)) {\n  Option.Some(second) => second,\n  Option.None => &\"none\",\n};\nlog(name);\n",
    ) else {
        return;
    };
    let output = built.run_checking(&[OsString::from("x"), OsString::from("y")]);
    assert_eq!(output.stdout, b"y\n");
    assert_eq!(output.stderr, b"live allocations: 0\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn the_acceptance_programs_generic_instance_comes_from_the_monomorphization_pass_with_its_type_argument()
 {
    let Some(built) = built(
        "the_acceptance_programs_generic_instance_comes_from_the_monomorphization_pass_with_its_type_argument",
        HELLO,
    ) else {
        return;
    };
    let object = std::fs::read(built.object()).unwrap();
    let symbols = |needle: &[u8]| {
        object
            .windows(needle.len())
            .filter(|window| *window == needle)
            .count()
    };
    assert_eq!(
        symbols(b"rill.std.collection.rill."),
        1,
        "get is the one standard collection body"
    );
    assert_eq!(symbols(b".implementation<string>"), 1, "get at string");
    assert_eq!(symbols(b".implementation<&string>"), 0);
}
