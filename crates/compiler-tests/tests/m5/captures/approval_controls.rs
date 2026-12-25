use super::*;
use compiler::analysis::{
    scalars::ScalarUnsupported::{self, FamilySelection, Requirements},
    typed::TypedCompletion,
};

struct Pin<'a> {
    source: &'a str,
    completion: TypedCompletion,
    obligations: &'a [(ScalarUnsupported, &'a str)],
}

fn assert_pinned(test: &str, pin: &Pin) {
    probe_report(test, pin.source, |_request, module, typed| {
        assert_eq!(typed.completion(), pin.completion, "{}", pin.source);
        assert_ne!(typed.completion(), TypedCompletion::SourceRejected);
        assert_eq!(
            typed.receipt().is_some(),
            pin.completion == TypedCompletion::Checked
        );
        assert!(typed.bodies().findings().is_empty());
        assert!(typed.core_blockers().is_empty());
        let obligations: Vec<_> = typed
            .bodies()
            .obligations()
            .iter()
            .map(|o| {
                assert_eq!(o.site.module, &module.key);
                (o.reason, o.site)
            })
            .collect();
        assert_eq!(
            obligations
                .iter()
                .map(|(reason, site)| (*reason, site.span.bytes().escape_ascii().to_string()))
                .collect::<Vec<_>>(),
            pin.obligations
                .iter()
                .map(|(reason, site)| (*reason, site.escape_default().to_string()))
                .collect::<Vec<_>>(),
        );
        for (reason, site) in obligations {
            if matches!(reason, FamilySelection | Requirements) {
                assert!(typed.bodies().node(module, site.node).unwrap().is_none());
            }
        }
    });
}

#[test]
fn fresh_wrapper_copy_is_incomplete_not_rejected() {
    const TEST: &str = "captures::approval_controls::fresh_wrapper_copy_is_incomplete_not_rejected";
    const DECLARATION: &str = "implement copy(value: &Holder): Holder {\n    let fresh: once () => bool = () => true;\n    return Holder { task: fresh };\n}";
    for source in [
        r#"
type Holder = { task: once () => bool; };
implement copy(value: &Holder): Holder {
    let fresh: once () => bool = () => true;
    return Holder { task: fresh };
}
function probe(seed: bool): void {
    let mut flag = seed;
    let task: once () => bool = () => { let _ = &mut flag; return seed; };
    let packed = Holder { task: task };
    let _ = copy(&packed);
    let _ = packed;
}
"#,
        r#"
type Holder = { task: once () => bool; };
implement copy(value: &Holder): Holder {
    let fresh: once () => bool = () => true;
    return Holder { task: fresh };
}
function probe(seed: bool): void {
    let task: once () => bool = () => seed;
    let packed = Holder { task: task };
    let _ = copy(&packed);
    let _ = packed;
}
"#,
    ] {
        assert_pinned(
            TEST,
            &Pin {
                source,
                completion: TypedCompletion::Incomplete,
                obligations: &[
                    (ScalarUnsupported::DeclarationPrerequisite, DECLARATION),
                    (
                        ScalarUnsupported::DeclarationPrerequisite,
                        "Holder { task: task }",
                    ),
                    (ScalarUnsupported::BindingType, "packed"),
                    (FamilySelection, "copy(&packed)"),
                    (ScalarUnsupported::BindingType, "packed"),
                ],
            },
        );
    }
}

#[test]
fn guard_job_does_not_enter_the_join() {
    const TEST: &str = "captures::approval_controls::guard_job_does_not_enter_the_join";
    const JOIN: &str = "import std::routine::join;";
    let list_join = |parameters: &str, second: &str| {
        format!(
            "{JOIN}\nfunction joined(input: List<i32>{parameters}): [i32, i32] {{
    let numbers = input;
    let [first, second] = join([() => (&numbers)[0u64], {second}]);
    dispose(numbers);
    return [first, second];
}}\n"
        )
    };
    let control = list_join("", "() => (&numbers)[1u64]");
    let guarded = list_join(
        ", lease: LockGuard<i32>",
        "() => { let _ = lease; return (&numbers)[1u64]; }",
    );
    assert_pinned(
        TEST,
        &Pin {
            source: &control,
            completion: TypedCompletion::Checked,
            obligations: &[],
        },
    );
    assert_pinned(
        TEST,
        &Pin {
            source: &guarded,
            completion: TypedCompletion::Incomplete,
            obligations: &[
                (
                    FamilySelection,
                    "join([() => (&numbers)[0u64], () => { let _ = lease; return (&numbers)[1u64]; }])",
                ),
                (ScalarUnsupported::BindingType, "second"),
                (ScalarUnsupported::BindingType, "first"),
            ],
        },
    );
    let direct = "function joined(lease: LockGuard<i32>): [bool, bool] {
    return join([() => true, () => { let _ = lease; return true; }]);
}";
    assert_pinned(
        TEST,
        &Pin {
            source: &format!("{JOIN}\n{direct}\n"),
            completion: TypedCompletion::Incomplete,
            obligations: &[(
                FamilySelection,
                "join([() => true, () => { let _ = lease; return true; }])",
            )],
        },
    );
}

#[test]
fn guard_capture_requirements_are_incomplete_at_the_call() {
    const TEST: &str =
        "captures::approval_controls::guard_capture_requirements_are_incomplete_at_the_call";
    for predicate in ["sendable", "shareable"] {
        let source = format!(
            "function need<T>(value: T): bool where {predicate}(T) {{ let _ = value; return true; }}
function probe(lease: LockGuard<i32>): bool {{ return need(() => {{ let _ = lease; return true; }}); }}\n"
        );
        assert_pinned(
            TEST,
            &Pin {
                source: &source,
                completion: TypedCompletion::Incomplete,
                obligations: &[(Requirements, "need(() => { let _ = lease; return true; })")],
            },
        );
    }
}
