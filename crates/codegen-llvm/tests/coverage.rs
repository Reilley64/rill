mod support;

use compiler::analysis::compilable::capability::Shape;
use std::collections::BTreeSet;

const LOG: &str = "import std::log;\n";
const PANIC: &str = "import std::panic;\n";
const APPEND: &str = "import std::string::append;\n";

struct Program {
    test: &'static str,
    source: String,
    status: i32,
    stdout: &'static str,
    stderr: &'static str,
    covers: &'static [Shape],
}

fn programs() -> Vec<Program> {
    vec![
        Program {
            test: "a_string_literal_is_initialized_and_logged",
            source: format!("{LOG}log(\"hello\");\n"),
            status: 0,
            stdout: "hello\n",
            stderr: "",
            covers: &[
                Shape::Goto,
                Shape::Return,
                Shape::FinishStartup,
                Shape::Nothing,
                Shape::InitializeText,
                Shape::BorrowShared,
                Shape::Call,
                Shape::WriteLine,
                Shape::Cleanup,
                Shape::DropText,
                Shape::TextParameter,
                Shape::VoidResult,
            ],
        },
        Program {
            test: "a_view_crosses_a_function_into_log",
            source: format!(
                "{LOG}function hi(s: &string): void {{ log(s); }}\nhi(&\"through\");\n"
            ),
            status: 0,
            stdout: "through\n",
            stderr: "",
            covers: &[
                Shape::BorrowStaticText,
                Shape::CopyInto,
                Shape::EndStorage,
                Shape::TextViewParameter,
            ],
        },
        Program {
            test: "a_record_field_is_read_through_a_shared_reference",
            source: format!(
                "{LOG}type Point = {{ x: i32; }};\nfunction get_x(p: &Point): i32 {{ return p.x; }}\nlet p = Point {{ x: 7i32 }};\nif (get_x(&p) == 7i32) {{ log(\"ref\"); }}\n"
            ),
            status: 0,
            stdout: "ref\n",
            stderr: "",
            covers: &[Shape::DerefScalarField],
        },
        Program {
            test: "a_record_is_assigned_whole_from_another",
            source: format!(
                "{LOG}type P = {{ x: i32; }};\nlet mut p = P {{ x: 1i32 }};\nlet q = P {{ x: 2i32 }};\np = q;\nif (p.x == 2i32) {{ log(\"assigned\"); }}\n"
            ),
            status: 0,
            stdout: "assigned\n",
            stderr: "",
            covers: &[Shape::InstallRecord],
        },
        Program {
            test: "a_record_that_owns_a_string_is_assigned_whole_from_another",
            source: format!(
                "{LOG}import std::string::append;\ntype R = {{ s: string; n: i32; }};\nfunction f(): i32 {{ let mut x = \"coverage first string alpha\"; append(&mut x, &\" and grows\"); let mut y = \"coverage second string beta\"; append(&mut y, &\" and grown\"); let mut r = R {{ s: x, n: 2i32 }}; r = R {{ s: y, n: 5i32 }}; log(r.s); return r.n; }}\nif (f() == 5i32) {{ log(\"assigned\"); }}\n"
            ),
            status: 0,
            stdout: "coverage second string beta and grown\nassigned\n",
            stderr: "",
            covers: &[Shape::InstallRecord],
        },
        Program {
            test: "an_enum_is_assigned_whole_from_another_variant",
            source: format!(
                "{LOG}enum C {{ Red, Green }};\nfunction code(c: C): i32 {{ return match (c) {{ C.Red => 1i32, C.Green => 2i32 }}; }}\nlet mut c: C = C.Red;\nc = C.Green;\nif (code(c) == 2i32) {{ log(\"assigned\"); }}\n"
            ),
            status: 0,
            stdout: "assigned\n",
            stderr: "",
            covers: &[Shape::InstallEnum],
        },
        Program {
            test: "a_named_string_is_moved_into_log",
            source: format!("{LOG}let s = \"moved\";\nlog(s);\n"),
            status: 0,
            stdout: "moved\n",
            stderr: "",
            covers: &[Shape::MoveInto],
        },
        Program {
            test: "an_exclusive_string_grows_through_append",
            source: format!("{LOG}{APPEND}let mut s = \"a\";\nappend(&mut s, &\"b\");\nlog(&s);\n"),
            status: 0,
            stdout: "ab\n",
            stderr: "",
            covers: &[
                Shape::BorrowExclusive,
                Shape::ReborrowExclusive,
                Shape::AppendText,
                Shape::ExclusiveTextParameter,
            ],
        },
        Program {
            test: "a_generic_function_is_lowered_once_per_type_argument",
            source: "function keep<T>(value: T): void {}\nfunction relay<U>(value: U): void { keep(value); }\nlet s = \"b\";\nkeep(\"a\");\nkeep(&s);\nrelay(\"c\");\nkeep(\"d\");\n"
                .to_string(),
            status: 0,
            stdout: "",
            stderr: "",
            covers: &[Shape::GenericCall],
        },
        Program {
            test: "the_acceptance_program_lowers_every_construct_it_uses",
            source: support::HELLO.to_string(),
            status: 0,
            stdout: "Hello world\n",
            stderr: "",
            covers: &[
                Shape::Branch,
                Shape::InitializeInteger,
                Shape::TestVariant,
                Shape::TakePayload,
                Shape::Export,
                Shape::DisposeListText,
                Shape::DisposeListBytes,
                Shape::ReferenceParameter,
                Shape::ScalarParameter,
                Shape::AggregateResult,
            ],
        },
        Program {
            test: "a_panic_ends_the_program_with_status_101",
            source: format!("{PANIC}panic(\"x\");\n"),
            status: 101,
            stdout: "",
            stderr: "panic: x\n",
            covers: &[Shape::Panic, Shape::NeverResult],
        },
        Program {
            test: "a_boolean_literal_is_initialized",
            source: format!("{LOG}let yes = true;\nlet no = (((false)));\nlog(\"computed\");\n"),
            status: 0,
            stdout: "computed\n",
            stderr: "",
            covers: &[Shape::InitializeBoolean],
        },
        Program {
            test: "an_i32_sum_is_checked_and_compared",
            source: format!(
                "{LOG}function add(a: i32, b: i32): i32 {{ return a + b; }}\nlet ok = add(2, 3) == 5;\nlog(\"computed\");\n"
            ),
            status: 0,
            stdout: "computed\n",
            stderr: "",
            covers: &[Shape::CheckedAddI32, Shape::EqualI32, Shape::ScalarResult],
        },
        Program {
            test: "a_function_returns_a_boolean",
            source: format!(
                "{LOG}function same(a: i32, b: i32): bool {{ return a == b; }}\nlet ok = same(2, 2);\nlet no = same(2, 3);\nlog(\"computed\");\n"
            ),
            status: 0,
            stdout: "computed\n",
            stderr: "",
            covers: &[Shape::EqualI32, Shape::ScalarResult],
        },
        Program {
            test: "an_arithmetic_chain_gates_a_trap_on_its_result",
            source: format!(
                "{LOG}function id(x: i32): i32 {{ return x; }}\nlog(\"before\");\nlet s = id(7) - id(2);\nlet m = s * id(3);\nlet d = m / id(2);\nlet r = -d % id(5);\nlet n = -r;\nlet z = 1i32 / (n - 2i32);\n"
            ),
            status: 101,
            stdout: "before\n",
            stderr: "panic: attempt to divide by zero\n",
            covers: &[
                Shape::CheckedSubI32,
                Shape::CheckedMulI32,
                Shape::CheckedDivI32,
                Shape::CheckedRemI32,
                Shape::NegateI32,
            ],
        },
        Program {
            test: "a_branch_names_a_bool_local_and_logs_both_arms",
            source: format!(
                "{LOG}let ok = 1i32 == 1i32;\nif (ok) {{ log(\"yes\"); }} else {{ log(\"no\"); }}\n"
            ),
            status: 0,
            stdout: "yes\n",
            stderr: "",
            covers: &[Shape::EqualI32, Shape::Observe, Shape::Branch],
        },
        Program {
            test: "a_record_rebuild_replacing_its_string_field_installs_the_new_text",
            source: format!(
                "{LOG}type R = {{ s: string; n: i32; }};\nfunction eat(s: string): i32 {{ return 1i32; }}\nfunction f(r: R): R {{ return R {{ ...r, s: \"a string that is long enough to be on the heap for sure\" }}; }}\nlet r = f(R {{ s: \"a string that is long enough to be on the heap for sure\", n: 2i32 }});\nif (r.n == 2i32 && eat(r.s) == 1i32) {{ log(\"rebuilt\"); }}\n"
            ),
            status: 0,
            stdout: "rebuilt\n",
            stderr: "",
            covers: &[Shape::InstallText],
        },
        Program {
            test: "an_installed_scalar_local_gates_a_trap_on_its_value",
            source: "function id(x: i32): i32 { return x; }\nlet mut a = 1i32;\na = id(2);\nlet z = 1i32 / (a - 2i32);\n".to_string(),
            status: 101,
            stdout: "",
            stderr: "panic: attempt to divide by zero\n",
            covers: &[Shape::InstallScalar],
        },
        Program {
            test: "a_negated_bool_gates_a_trap_on_its_result",
            source: format!(
                "{LOG}log(\"before\");\nlet no = !false;\nif (no) {{ let z = 1i32 / 0i32; }}\nlog(\"after\");\n"
            ),
            status: 101,
            stdout: "before\n",
            stderr: "panic: attempt to divide by zero\n",
            covers: &[Shape::NotBool],
        },
        Program {
            test: "an_enum_unit_variant_is_built_and_matched",
            source: format!(
                "{LOG}enum Color {{ Red, Green }}\nfunction color_name(c: Color): i32 {{ return match (c) {{ Color.Red => 1i32, Color.Green => 2i32 }}; }}\nlet n = color_name(Color.Red);\nif (n == 1i32) {{ log(\"unit\"); }}\n"
            ),
            status: 0,
            stdout: "unit\n",
            stderr: "",
            covers: &[Shape::ConstructVariant],
        },
        Program {
            test: "an_owning_enum_is_built_and_dropped_through_its_glue",
            source: format!(
                "{LOG}enum V {{ Text(string), Num(i32), None }}\nlet v = V.Text(\"an owning enum string\");\nlog(\"built\");\n"
            ),
            status: 0,
            stdout: "built\n",
            stderr: "",
            covers: &[Shape::ConstructVariant, Shape::DropEnum],
        },
    ]
}

struct TestProgram {
    test: &'static str,
    source: &'static str,
    results: &'static [&'static str],
    covers: &'static [Shape],
}

fn test_programs() -> Vec<TestProgram> {
    vec![
        TestProgram {
            test: "an_expectation_is_lowered_and_finished",
            source: "function add(a: i32, b: i32): i32 { return a + b; }\nexpect add(2, 3) == 5;\nexpect false;\n",
            results: &["pass", "fail"],
            covers: &[
                Shape::FinishExpectation,
                Shape::CheckedAddI32,
                Shape::EqualI32,
                Shape::ScalarResult,
                Shape::ScalarParameter,
                Shape::InitializeBoolean,
                Shape::Export,
            ],
        },
        TestProgram {
            test: "an_expectation_record_shows_each_arithmetic_result",
            source: "function id(x: i32): i32 { return x; }\nexpect id(7) - id(2) == 5;\nexpect id(3) * id(4) == 12;\nexpect -7i32 / id(2) == -3i32;\nexpect -7i32 % id(2) == -1i32;\nexpect -id(7) == 0i32 - 7i32;\nexpect -id(3) == 0i32;\n",
            results: &[
                "pass",
                "pass",
                "pass",
                "pass",
                "pass",
                "fail left i32 -3 right i32 0",
            ],
            covers: &[
                Shape::CheckedSubI32,
                Shape::CheckedMulI32,
                Shape::CheckedDivI32,
                Shape::CheckedRemI32,
                Shape::NegateI32,
                Shape::FinishExpectation,
                Shape::EqualI32,
                Shape::ScalarParameter,
            ],
        },
    ]
}

fn lowers_tests(test: &str) {
    let program = test_programs()
        .into_iter()
        .find(|program| program.test == test)
        .expect("a test-mode program for this test");
    let Some(built) = support::emit_cases(test, &[("main", program.source)]) else {
        return;
    };
    let case = &built.cases[0];
    assert_eq!(case.tests.error, None);
    assert!(case.tests.object().exists());
    let run = case.run_tests();
    assert_eq!(run.status, Some(0), "{run:?}");
    let mut records = String::from("rill-test 1\n");
    for (index, result) in program.results.iter().enumerate() {
        records.push_str(&format!("result {index} {result}\n"));
    }
    records.push_str(&format!("summary {}\n", program.results.len()));
    assert_eq!(run.records, records.into_bytes(), "{run:?}");
    let found: BTreeSet<_> = case.tests.shapes.iter().map(String::as_str).collect();
    for shape in program.covers {
        assert!(
            found.contains(format!("{shape:?}").as_str()),
            "{shape:?} is not in {found:?}"
        );
    }
}

fn lowers(test: &str) {
    let program = programs()
        .into_iter()
        .find(|program| program.test == test)
        .expect("a program for this test");
    let Some(built) = support::emit(test, &program.source) else {
        return;
    };
    assert_eq!(built.error, None);
    assert!(built.object().exists());
    let output = built.run();
    assert_eq!(output.status.code(), Some(program.status), "{output:?}");
    assert_eq!(output.stdout, program.stdout.as_bytes(), "{output:?}");
    assert_eq!(output.stderr, program.stderr.as_bytes(), "{output:?}");
    let found: BTreeSet<_> = built.shapes.iter().map(String::as_str).collect();
    for shape in program.covers {
        assert!(
            found.contains(format!("{shape:?}").as_str()),
            "{shape:?} is not in {found:?}"
        );
    }
}

#[test]
fn a_string_literal_is_initialized_and_logged() {
    lowers("a_string_literal_is_initialized_and_logged");
}

#[test]
fn an_enum_unit_variant_is_built_and_matched() {
    lowers("an_enum_unit_variant_is_built_and_matched");
}

#[test]
fn an_owning_enum_is_built_and_dropped_through_its_glue() {
    lowers("an_owning_enum_is_built_and_dropped_through_its_glue");
}

#[test]
fn a_view_crosses_a_function_into_log() {
    lowers("a_view_crosses_a_function_into_log");
}

#[test]
fn a_named_string_is_moved_into_log() {
    lowers("a_named_string_is_moved_into_log");
}

#[test]
fn an_exclusive_string_grows_through_append() {
    lowers("an_exclusive_string_grows_through_append");
}

#[test]
fn a_generic_function_is_lowered_once_per_type_argument() {
    lowers("a_generic_function_is_lowered_once_per_type_argument");
    let program = programs()
        .into_iter()
        .find(|program| program.test == "a_generic_function_is_lowered_once_per_type_argument")
        .unwrap();
    let Some(built) = support::emit(program.test, &program.source) else {
        return;
    };
    let object = std::fs::read(built.object()).unwrap();
    let symbols = |needle: &[u8]| {
        object
            .windows(needle.len())
            .filter(|w| *w == needle)
            .count()
    };
    assert_eq!(symbols(b".function<string>"), 2, "keep and relay at string");
    assert_eq!(symbols(b".function<&string>"), 1, "keep at a view");
}

#[test]
fn a_negated_bool_gates_a_trap_on_its_result() {
    lowers("a_negated_bool_gates_a_trap_on_its_result");
}

#[test]
fn the_acceptance_program_lowers_every_construct_it_uses() {
    lowers("the_acceptance_program_lowers_every_construct_it_uses");
}

#[test]
fn a_panic_ends_the_program_with_status_101() {
    lowers("a_panic_ends_the_program_with_status_101");
}

#[test]
fn a_boolean_literal_is_initialized() {
    lowers("a_boolean_literal_is_initialized");
}

#[test]
fn an_i32_sum_is_checked_and_compared() {
    lowers("an_i32_sum_is_checked_and_compared");
}

#[test]
fn a_function_returns_a_boolean() {
    lowers("a_function_returns_a_boolean");
}

#[test]
fn an_arithmetic_chain_gates_a_trap_on_its_result() {
    lowers("an_arithmetic_chain_gates_a_trap_on_its_result");
}

#[test]
fn a_branch_names_a_bool_local_and_logs_both_arms() {
    lowers("a_branch_names_a_bool_local_and_logs_both_arms");
}

#[test]
fn an_installed_scalar_local_gates_a_trap_on_its_value() {
    lowers("an_installed_scalar_local_gates_a_trap_on_its_value");
}

#[test]
fn an_i32_sum_that_overflows_panics_through_the_runtime() {
    let test = "an_i32_sum_that_overflows_panics_through_the_runtime";
    let source = format!(
        "{LOG}function add(a: i32, b: i32): i32 {{ return a + b; }}\nlet ok = add(2147483647i32, 1) == 0;\nlog(\"unreached\");\n"
    );
    let Some(built) = support::emit(test, &source) else {
        return;
    };
    assert_eq!(built.error, None);
    let output = built.run();
    assert_eq!(output.status.code(), Some(101), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        output.stderr, b"panic: attempt to add with overflow\n",
        "{output:?}"
    );
}

#[test]
fn an_expectation_is_lowered_and_finished() {
    lowers_tests("an_expectation_is_lowered_and_finished");
}

#[test]
fn an_expectation_record_shows_each_arithmetic_result() {
    lowers_tests("an_expectation_record_shows_each_arithmetic_result");
}

#[test]
fn every_shape_the_rule_admits_has_a_program() {
    let covered: BTreeSet<Shape> = programs()
        .iter()
        .flat_map(|program| program.covers.iter().copied())
        .chain(
            test_programs()
                .iter()
                .flat_map(|program| program.covers.iter().copied()),
        )
        .collect();
    let listed: BTreeSet<Shape> = Shape::ALL.iter().copied().collect();
    assert_eq!(Shape::ALL.len(), listed.len(), "a shape is listed twice");
    assert_eq!(
        covered, listed,
        "a shape the rule admits has no program, in program mode or in test mode"
    );
}
