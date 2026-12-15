mod support;

use std::collections::BTreeSet;
use support::Decision;

const LOG: &str = "import std::log;\n";
const ADD: &str = "function add(a: i32, b: i32): i32 { return a + b; }\n";

fn names(symbols: &[&str]) -> BTreeSet<String> {
    symbols.iter().map(|name| (*name).to_owned()).collect()
}

fn records(results: &[&str]) -> Vec<u8> {
    let mut text = String::from("rill-test 1\n");
    for (index, result) in results.iter().enumerate() {
        text.push_str(&format!("result {index} {result}\n"));
    }
    text.push_str(&format!("summary {}\n", results.len()));
    text.into_bytes()
}

#[test]
fn a_test_mode_object_and_a_program_mode_object_of_one_source_define_their_own_symbols() {
    let source = format!(
        "{LOG}{ADD}let v = add(1, 2);\nlog(\"computed\");\nexpect add(2, 3) == 5;\nexpect true;\n"
    );
    let Some(built) = support::emit_cases(
        "a_test_mode_object_and_a_program_mode_object_of_one_source_define_their_own_symbols",
        &[("both", &source)],
    ) else {
        return;
    };
    let case = &built.cases[0];
    assert_eq!(case.program.decision, Decision::Ready);
    assert_eq!(case.tests.decision, Decision::Ready);
    assert_eq!(case.program.error, None);
    assert_eq!(case.tests.error, None);
    assert_eq!(
        case.program.symbols(),
        names(&["rill_startup", "rill_startup_cleanup"])
    );
    assert_eq!(
        case.tests.symbols(),
        names(&["rill_test_count", "rill_tests"])
    );
}

#[test]
fn a_test_mode_object_reports_each_expectation_once_in_test_order() {
    let source = format!(
        "{ADD}expect true;\nexpect false;\nexpect add(2, 3) == 5;\nexpect add(2, 3) == 6;\n"
    );
    let Some(built) = support::emit_cases(
        "a_test_mode_object_reports_each_expectation_once_in_test_order",
        &[("order", &source)],
    ) else {
        return;
    };
    let case = &built.cases[0];
    assert_eq!(case.tests.decision, Decision::Ready);
    assert_eq!(case.tests.error, None);
    let run = case.run_tests();
    assert_eq!(run.status, Some(0), "{run:?}");
    assert!(run.stdout.is_empty() && run.stderr.is_empty(), "{run:?}");
    assert_eq!(
        run.records,
        records(&["pass", "fail", "pass", "fail left i32 5 right i32 6"]),
        "{run:?}"
    );
}

#[test]
fn a_program_with_no_expectation_defines_an_empty_table() {
    let source = format!("{LOG}log(\"startup\");\n");
    let Some(built) = support::emit_cases(
        "a_program_with_no_expectation_defines_an_empty_table",
        &[("empty", &source)],
    ) else {
        return;
    };
    let case = &built.cases[0];
    assert_eq!(case.tests.decision, Decision::Ready);
    assert_eq!(case.tests.error, None);
    assert_eq!(
        case.tests.symbols(),
        names(&["rill_test_count", "rill_tests"])
    );
    let run = case.run_tests();
    assert_eq!(run.status, Some(0), "{run:?}");
    assert!(run.stdout.is_empty() && run.stderr.is_empty(), "{run:?}");
    assert_eq!(run.records, records(&[]), "{run:?}");
}

#[test]
fn an_expectation_that_panics_ends_the_run_with_status_101_after_the_results_before_it() {
    let source =
        format!("{ADD}expect add(1, 2) == 3;\nexpect add(2147483647i32, 1) == 0;\nexpect true;\n");
    let Some(built) = support::emit_cases(
        "an_expectation_that_panics_ends_the_run_with_status_101_after_the_results_before_it",
        &[("overflow", &source)],
    ) else {
        return;
    };
    let case = &built.cases[0];
    assert_eq!(case.tests.decision, Decision::Ready);
    assert_eq!(case.tests.error, None);
    let run = case.run_tests();
    assert_eq!(run.status, Some(101), "{run:?}");
    assert!(run.stdout.is_empty(), "{run:?}");
    assert_eq!(
        run.stderr, b"panic: attempt to add with overflow\n",
        "{run:?}"
    );
    assert_eq!(
        run.records,
        b"rill-test 1\nresult 0 pass\n".to_vec(),
        "{run:?}"
    );
}

const OPERAND_REPORT: &str = "rill_rt_test_operand_i32";

#[test]
fn a_failed_top_level_i32_equality_sends_both_operands_and_no_other_record_has_a_suffix() {
    let source = format!(
        "{LOG}{ADD}function seen(n: i32): i32 {{ log(\"seen\"); return n; }}\nfunction isFive(n: i32): bool {{ return n == 5; }}\nexpect add(2, 2) == 5;\nexpect add(2, 3) == 5;\nexpect false;\nexpect isFive(4);\nexpect (((seen(7) == seen(8))));\nexpect 1i32 + 2i32 == 4i32;\nexpect add(2147483646, 1) == 0;\n"
    );
    let Some(built) = support::emit_cases(
        "a_failed_top_level_i32_equality_sends_both_operands_and_no_other_record_has_a_suffix",
        &[("operands", &source)],
    ) else {
        return;
    };
    let case = &built.cases[0];
    assert_eq!(case.tests.decision, Decision::Ready);
    assert_eq!(case.tests.error, None);
    let run = case.run_tests();
    assert_eq!(run.status, Some(0), "{run:?}");
    assert_eq!(run.stdout, b"seen\nseen\n", "{run:?}");
    assert!(run.stderr.is_empty(), "{run:?}");
    assert_eq!(
        run.records,
        records(&[
            "fail left i32 4 right i32 5",
            "pass",
            "fail",
            "fail",
            "fail left i32 7 right i32 8",
            "fail left i32 3 right i32 4",
            "fail left i32 2147483647 right i32 0",
        ]),
        "{run:?}"
    );
}

#[test]
fn each_top_level_i32_equality_reports_its_two_operands_once_and_no_other_code_reports() {
    let cases = [
        ("one", format!("{ADD}expect add(2, 2) == 5;\n"), 2),
        (
            "two",
            format!("{ADD}expect add(2, 2) == 5;\nexpect (add(1, 1)) == add(1, 1);\n"),
            4,
        ),
        (
            "helper-and-literals",
            format!(
                "function isFive(n: i32): bool {{ return n == 5; }}\nexpect false;\nexpect isFive(4);\n"
            ),
            0,
        ),
    ];
    let sources: Vec<(&str, &str)> = cases
        .iter()
        .map(|(name, source, _)| (*name, source.as_str()))
        .collect();
    let Some(built) = support::emit_cases(
        "each_top_level_i32_equality_reports_its_two_operands_once_and_no_other_code_reports",
        &sources,
    ) else {
        return;
    };
    for (case, (name, _, reports)) in built.cases.iter().zip(&cases) {
        assert_eq!(case.tests.decision, Decision::Ready, "{name}");
        assert_eq!(case.tests.calls_to(OPERAND_REPORT), *reports, "{name}");
        assert_eq!(case.program.calls_to(OPERAND_REPORT), 0, "{name}: program");
    }
}

struct Form {
    name: &'static str,
    helpers: &'static str,
    expression: &'static str,
}

impl Form {
    fn source(&self) -> String {
        format!(
            "{LOG}{}let v = {};\nlog(\"computed\");\nexpect {};\n",
            self.helpers, self.expression, self.expression
        )
    }
}

const ADMITTED: [(Form, &str); 19] = [
    (
        Form {
            name: "add-and-compare",
            helpers: ADD,
            expression: "add(2, 3) == 5",
        },
        "pass",
    ),
    (
        Form {
            name: "add-and-compare-grouped",
            helpers: "function add(a: i32, b: i32): i32 { return (((a + b))); }\n",
            expression: "(((add(2, 3) == 5)))",
        },
        "pass",
    ),
    (
        Form {
            name: "bool-literal-true",
            helpers: "",
            expression: "true",
        },
        "pass",
    ),
    (
        Form {
            name: "bool-literal-false",
            helpers: "",
            expression: "false",
        },
        "fail",
    ),
    (
        Form {
            name: "bool-literal-true-grouped",
            helpers: "",
            expression: "(((true)))",
        },
        "pass",
    ),
    (
        Form {
            name: "bool-literal-false-grouped",
            helpers: "",
            expression: "(((false)))",
        },
        "fail",
    ),
    (
        Form {
            name: "i32-literal",
            helpers: "",
            expression: "1i32 == 1i32",
        },
        "pass",
    ),
    (
        Form {
            name: "i32-literal-grouped",
            helpers: "",
            expression: "(((1i32))) == (((1i32)))",
        },
        "pass",
    ),
    (
        Form {
            name: "i32-parameter-and-result",
            helpers: "function same(n: i32): i32 { return n; }\n",
            expression: "same(7) == 7",
        },
        "pass",
    ),
    (
        Form {
            name: "i32-parameter-and-result-grouped",
            helpers: "function same(n: i32): i32 { return (((n))); }\n",
            expression: "same(7) == 7",
        },
        "pass",
    ),
    (
        Form {
            name: "sum-of-literals",
            helpers: "",
            expression: "1i32 + 2i32 == 3i32",
        },
        "pass",
    ),
    (
        Form {
            name: "sum-of-literals-grouped",
            helpers: "",
            expression: "(((1i32 + 2i32))) == 3i32",
        },
        "pass",
    ),
    (
        Form {
            name: "sum-of-a-local-and-a-literal",
            helpers: "function bump(): i32 { let a = 1i32; return a + 2i32; }\n",
            expression: "bump() == 3i32",
        },
        "pass",
    ),
    (
        Form {
            name: "equality-of-literals",
            helpers: "",
            expression: "1i32 == 2i32",
        },
        "fail left i32 1 right i32 2",
    ),
    (
        Form {
            name: "equality-of-calls",
            helpers: "function one(): i32 { return 1i32; }\n",
            expression: "one() == one()",
        },
        "pass",
    ),
    (
        Form {
            name: "bool-result-of-a-comparison",
            helpers: "function same(a: i32, b: i32): bool { return a == b; }\n",
            expression: "same(2, 2)",
        },
        "pass",
    ),
    (
        Form {
            name: "bool-result-of-a-comparison-grouped",
            helpers: "function same(a: i32, b: i32): bool { return (((a == b))); }\n",
            expression: "(((same(2, 3))))",
        },
        "fail",
    ),
    (
        Form {
            name: "bool-result-of-a-literal",
            helpers: "function yes(): bool { return true; }\n",
            expression: "yes()",
        },
        "pass",
    ),
    (
        Form {
            name: "bool-parameter-and-result",
            helpers: "function same(flag: bool): bool { return flag; }\n",
            expression: "same(false)",
        },
        "fail",
    ),
];

const REFUSED: [Form; 13] = [
    Form {
        name: "subtraction",
        helpers: "function sub(a: i32, b: i32): i32 { return a - b; }\n",
        expression: "sub(3, 1) == 2",
    },
    Form {
        name: "subtraction-grouped",
        helpers: "function sub(a: i32, b: i32): i32 { return (((a - b))); }\n",
        expression: "sub(3, 1) == 2",
    },
    Form {
        name: "subtraction-of-literals",
        helpers: "",
        expression: "3i32 - 1i32 == 2i32",
    },
    Form {
        name: "negation",
        helpers: "function neg(a: i32): i32 { return -a; }\n",
        expression: "neg(3) == 0",
    },
    Form {
        name: "negated-literal",
        helpers: "",
        expression: "-3i32 == 0i32",
    },
    Form {
        name: "match-on-a-number",
        helpers: "function pick(a: i32): i32 { return match (a) { 1 => 2, _ => 3 }; }\n",
        expression: "pick(1) == 2",
    },
    Form {
        name: "if-on-a-comparison",
        helpers: "function when(a: i32): bool { if (a == 1) { return true; } return false; }\n",
        expression: "when(1)",
    },
    Form {
        name: "equality-of-bools",
        helpers: "",
        expression: "true == true",
    },
    Form {
        name: "equality-of-bool-results",
        helpers: "function yes(): bool { return true; }\n",
        expression: "yes() == yes()",
    },
    Form {
        name: "a-sum-of-a-field-and-a-literal",
        helpers: "type Pair = { left: i32; right: i32 };\nfunction bump(pair: Pair): i32 { return pair.left + 1i32; }\n",
        expression: "bump(Pair { left: 1, right: 2 }) == 2",
    },
    Form {
        name: "self-recursion",
        helpers: "function again(n: i32): i32 { return again(n); }\n",
        expression: "again(1) == 1",
    },
    Form {
        name: "self-recursion-grouped",
        helpers: "function again(n: i32): i32 { return (((again(n)))); }\n",
        expression: "again(1) == 1",
    },
    Form {
        name: "mutual-recursion",
        helpers: "function even(n: i32): i32 { return odd(n); }\nfunction odd(n: i32): i32 { return even(n); }\n",
        expression: "even(1) == 1",
    },
];

#[test]
fn check_and_the_test_mode_build_agree_on_every_admitted_scalar_form() {
    let sources: Vec<String> = ADMITTED.iter().map(|(form, _)| form.source()).collect();
    let cases: Vec<(&str, &str)> = ADMITTED
        .iter()
        .zip(&sources)
        .map(|((form, _), source)| (form.name, source.as_str()))
        .collect();
    let Some(built) = support::emit_cases(
        "check_and_the_test_mode_build_agree_on_every_admitted_scalar_form",
        &cases,
    ) else {
        return;
    };
    for (case, (form, expected)) in built.cases.iter().zip(&ADMITTED) {
        let name = form.name;
        assert_eq!(case.program.decision, Decision::Ready, "{name}: program");
        assert_eq!(case.program.error, None, "{name}: program");
        assert_eq!(case.tests.decision, Decision::Ready, "{name}: tests");
        assert_eq!(case.tests.error, None, "{name}: tests");
        let run = case.run_tests();
        assert_eq!(run.status, Some(0), "{name}: {run:?}");
        assert!(
            run.stdout.is_empty() && run.stderr.is_empty(),
            "{name}: {run:?}"
        );
        assert_eq!(run.records, records(&[expected]), "{name}: {run:?}");
    }
}

#[test]
fn check_and_the_test_mode_build_refuse_every_refused_scalar_form_at_the_same_site() {
    let sources: Vec<String> = REFUSED.iter().map(Form::source).collect();
    let cases: Vec<(&str, &str)> = REFUSED
        .iter()
        .zip(&sources)
        .map(|(form, source)| (form.name, source.as_str()))
        .collect();
    let Some(built) = support::emit_cases(
        "check_and_the_test_mode_build_refuse_every_refused_scalar_form_at_the_same_site",
        &cases,
    ) else {
        return;
    };
    for case in &built.cases {
        let name = &case.name;
        assert!(
            matches!(case.program.decision, Decision::Incomplete(_)),
            "{name}: program {:?}",
            case.program.decision
        );
        assert_eq!(case.tests.decision, case.program.decision, "{name}");
        assert!(!case.tests.object().exists(), "{name}: wrote an object");
    }
}
