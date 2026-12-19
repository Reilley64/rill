use super::*;

fn receipts_in_both_modes(test: &str, source: &str) {
    installed(test, |request| {
        fs::write(&request.entry, source).unwrap();
        for test_mode in [false, true] {
            let request = InstalledRequest {
                test_mode,
                ..request.clone()
            };
            let graph = loader::load_installed(request).unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            assert!(
                typed.receipt().is_some(),
                "test_mode {test_mode}: {:?}, core {:?}",
                typed.completion(),
                typed.core_blockers()
            );
            assert_eq!(typed.core_blockers(), []);
        }
    });
}

#[test]
fn an_empty_program_gets_a_receipt() {
    receipts_in_both_modes("typed_receipt::an_empty_program_gets_a_receipt", "");
}

#[test]
fn a_program_with_no_imports_gets_a_receipt() {
    receipts_in_both_modes(
        "typed_receipt::a_program_with_no_imports_gets_a_receipt",
        "function f(): i32 { return 1i32; }\n",
    );
}

#[test]
fn a_registration_of_either_arity_leaves_the_closed_err_constructor_unprotected() {
    let preamble = "import std::result::{Result, Err as Build};
        import std::error::display;
        type Local = {};
        implement display(e: &Local): string { return \"local\"; }\n";
    let cases = [
        ("none", String::new()),
        (
            "one value",
            "implement<T> Build<T, Local>(e: Local): Result<T, Local> { return Build(e); }".to_string(),
        ),
        (
            "value and cause",
            "implement<T> Build<T, Local>(e: Local, cause: Err<Local>): Result<T, Local> { return Build(e, cause); }"
                .to_string(),
        ),
    ];
    let cases: Vec<_> = cases
        .iter()
        .map(|(name, body)| (*name, format!("{preamble}{body}")))
        .collect();
    let cases: Vec<_> = cases.iter().map(|(n, s)| (*n, s.as_str())).collect();
    typed_each(
        "typed_receipt::a_registration_of_either_arity_leaves_the_closed_err_constructor_unprotected",
        &cases,
        |name, typed| {
            let role = typed.result_role().unwrap();
            assert!(role.constructor.is_some(), "{name}");
            assert_eq!(role.constructor_protected, name == "none", "{name}");
        },
    );
}
