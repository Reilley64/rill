use super::*;
use compiler::analysis::conversions::RegistrationIssueKind;
use compiler::analysis::scalars::ScalarFindingKind;

#[test]
fn std_types_with_private_fields_reject_brace_construction_in_user_source() {
    let cases = [
        ("Sender", "let bad = Sender { storage: 0 };"),
        ("Receiver", "let bad = Receiver { storage: 0 };"),
        ("LockGuard", "let bad = LockGuard { storage: 0 };"),
        ("Shared", "let bad = Shared { storage: 0 };"),
        ("List", "let bad = List { storage: 0 };"),
        (
            "OwnedListIter",
            "import std::iter::OwnedListIter; let bad = OwnedListIter { storage: 0 };",
        ),
        (
            "ListIter",
            "import std::iter::ListIter; let bad = ListIter { storage: 0 };",
        ),
        (
            "ListIterMut",
            "import std::iter::ListIterMut; let bad = ListIterMut { storage: 0 };",
        ),
        (
            "SourceLocation",
            "import std::error::SourceLocation; let bad = SourceLocation { file: \"a\", byteOffset: 0u64 };",
        ),
        (
            "Cause",
            "import std::error::Cause; let bad = Cause { storage: 0 };",
        ),
        (
            "Error",
            "import std::error::Error; let bad = Error { message: \"a\" };",
        ),
    ];
    typed_each(
        "std_boundaries::std_types_with_private_fields_reject_brace_construction_in_user_source",
        &cases,
        |name, typed| {
            let findings: Vec<_> = typed
                .bodies()
                .findings()
                .iter()
                .filter(|finding| finding.site.module.origin == Origin::Application)
                .map(|finding| {
                    (
                        finding.kind,
                        finding.kind.code(),
                        finding.site.span.bytes().starts_with(name.as_bytes()),
                    )
                })
                .collect();
            assert_eq!(
                findings,
                [(ScalarFindingKind::PrivateValue, Some("R0401"), true)],
                "{name}"
            );
        },
    );
}

#[test]
fn a_public_field_construction_is_the_control_for_the_private_field_rejection() {
    typed_each(
        "std_boundaries::a_public_field_construction_is_the_control_for_the_private_field_rejection",
        &[(
            (),
            "type Open = { value: i32 }; let ok = Open { value: 0 };",
        )],
        |(), typed| {
            assert!(
                typed
                    .bodies()
                    .findings()
                    .iter()
                    .all(|finding| finding.site.module.origin != Origin::Application)
            );
        },
    );
}

#[test]
fn primitive_only_conversion_pairs_register_only_in_the_standard_convert_module() {
    let cases = [
        (
            "bool to char into",
            "implement into<char>(input: bool): char { return 'a'; }",
            true,
            false,
        ),
        (
            "string to bool tryInto",
            "import std::number::ParseError;
             implement tryInto<bool>(input: &string): Result<bool, ParseError> { return Result.Ok(true); }",
            false,
            true,
        ),
        (
            "char to u32 into, registered by the standard convert module",
            "implement into<u32>(input: char): u32 { return 0u32; }",
            true,
            false,
        ),
        (
            "a pair with a local endpoint",
            "type Mine = { value: i32 };
             implement into<u32>(input: Mine): u32 { return 0u32; }",
            false,
            false,
        ),
        (
            "the standard pairs in use",
            "import std::char::ScalarError;
             function point(v: char): u32 { return into(v); }
             function scalar(v: u32): Result<char, ScalarError> { return tryInto(v); }",
            false,
            false,
        ),
    ];
    let outside = |issues: Option<&[compiler::analysis::conversions::RegistrationIssue<'_>]>| {
        issues
            .unwrap()
            .iter()
            .any(|issue| issue.kind == RegistrationIssueKind::OutsideEndpointOwners)
    };
    for (name, source, into_outside, try_into_outside) in cases {
        typed_each(
            "std_boundaries::primitive_only_conversion_pairs_register_only_in_the_standard_convert_module",
            &[((), source)],
            |(), typed| {
                assert_eq!(
                    outside(typed.into_registration_issues()),
                    into_outside,
                    "{name}"
                );
                assert_eq!(
                    outside(typed.try_into_registration_issues()),
                    try_into_outside,
                    "{name}"
                );
            },
        );
    }
}
