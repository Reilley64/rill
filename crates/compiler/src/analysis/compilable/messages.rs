//! The text a driver prints for each kind of finding the rule reports.
use crate::analysis::FindingKind;
use crate::analysis::conversions::RegistrationIssueKind;
use crate::analysis::scalars::ScalarFindingKind;
use crate::analysis::typed::{CoreBlocker, PublicInterfaceKind, ResultDiscardKind};

/// The message of an ownership finding, by its registered code.
pub fn ownership(code: &str) -> &'static str {
    match code {
        "R0200" => "value used after it was moved",
        "R0201" => "conflicting access",
        "R0202" => "reference escapes the value it borrows",
        "R0203" => "value released while it is borrowed",
        "R0501" => "this operation uses a capability the value does not allow",
        _ => "ownership rule violated",
    }
}

pub(super) fn scalar_help(kind: ScalarFindingKind) -> Option<&'static str> {
    match kind {
        ScalarFindingKind::ErrAsValue => Some("write (value) => Err(value) to adapt it"),
        _ => None,
    }
}

pub(super) fn scalar(kind: ScalarFindingKind) -> &'static str {
    match kind {
        ScalarFindingKind::ReturnCoverage => "not every path returns a value",
        ScalarFindingKind::TypeMismatch => "the type of this value is not the type expected here",
        ScalarFindingKind::LiteralRange => "the literal is out of range for its type",
        ScalarFindingKind::NumericContext => "nothing here gives this number a type",
        ScalarFindingKind::InsufficientContext => "the type cannot be inferred here",
        ScalarFindingKind::ErrAsValue => "Err is not a function value",
        ScalarFindingKind::TransferWithoutLoop => {
            "a break or continue must be inside a loop of the same function"
        }
        ScalarFindingKind::ReturnWithoutFunction => "a return must be inside a function",
        ScalarFindingKind::PropagationWithoutTarget => {
            "no enclosing function can receive the failure this ? passes on"
        }
        ScalarFindingKind::PropagationOperand => {
            "a ? needs an owned Result or Option, which this is not"
        }
        ScalarFindingKind::GuardErrorOnOption => {
            "an error binding needs a Result; an Option has no error"
        }
        ScalarFindingKind::ErrCauseNotErr => "the cause of an Err must itself be an Err",
        ScalarFindingKind::MissingValue => "the name is not defined",
        ScalarFindingKind::MissingRequirement => "an operation this code needs is not available",
        ScalarFindingKind::NoApplicableImplementation => {
            "no implementation applies to these argument types"
        }
        ScalarFindingKind::AmbiguousImplementation => {
            "more than one implementation applies and none is the most specific"
        }
        ScalarFindingKind::DuplicateImplementation => {
            "another implementation has the same parameter pattern"
        }
        ScalarFindingKind::UnauthorizedImplementation => {
            "this implementation is not allowed in this module"
        }
        ScalarFindingKind::MissingConversionPair => "no conversion applies between these types",
        ScalarFindingKind::ConversionErrorMismatch => {
            "the conversion's error type is not the one the caller expects"
        }
        ScalarFindingKind::AmbiguousConversionPair => {
            "more than one conversion applies between these types"
        }
        ScalarFindingKind::ProtectedNumericGap => {
            "no conversion applies between these numeric types"
        }
        ScalarFindingKind::PrivateValue => "this value is private",
        ScalarFindingKind::StartupCapture => {
            "a named function cannot use a variable that startup declares"
        }
        ScalarFindingKind::DuplicateBinding => "this name is already bound in this scope",
        ScalarFindingKind::Arity => "the call has the wrong number of arguments",
        ScalarFindingKind::ReadOnly => "this place is read-only",
        ScalarFindingKind::GuardFallthrough => "a guard here can fall through without a result",
        ScalarFindingKind::ExpectationBoolean => "an expectation must be a bool",
        ScalarFindingKind::MissingField => "a field is missing",
        ScalarFindingKind::DuplicateField => "a field is written twice",
        ScalarFindingKind::NonExhaustive => "the match does not cover every case",
        ScalarFindingKind::RefutableBinding => "this pattern can fail to match",
        ScalarFindingKind::TagChange => "a variant cannot be changed here",
        ScalarFindingKind::InvalidTupleIndex => "the tuple has no such position",
    }
}

pub(super) fn interface(kind: PublicInterfaceKind) -> &'static str {
    match kind {
        PublicInterfaceKind::Payload => "a public declaration exposes a private payload type",
        PublicInterfaceKind::Default => "a public declaration exposes a private default",
        PublicInterfaceKind::Requirement => "a public declaration exposes a private requirement",
    }
}

pub(super) fn discard(kind: ResultDiscardKind) -> &'static str {
    match kind {
        ResultDiscardKind::Expression => "a Result is discarded by an expression statement",
        ResultDiscardKind::Replacement => "a Result is discarded by an assignment",
        ResultDiscardKind::ScopeExit => "a Result is discarded when its scope ends",
    }
}

pub fn core_blocker(blocker: CoreBlocker) -> &'static str {
    match blocker {
        CoreBlocker::Roles => "the standard library's roles could not be established",
        CoreBlocker::Providers => "the standard library's providers could not be established",
        CoreBlocker::Protection => "the standard library's protections could not be established",
        CoreBlocker::Representation => {
            "the standard library's representations could not be established"
        }
    }
}

pub(super) fn annotation(kind: FindingKind) -> &'static str {
    match kind {
        FindingKind::MissingType => "the type is not defined",
        FindingKind::PrivateType => "the type is private",
        FindingKind::NotAType => "this name is not a type",
        FindingKind::ExcessArguments => "more type arguments are given than the type takes",
        FindingKind::DuplicateBinder => "this type parameter name is already used",
        FindingKind::InvalidVariantParent => "a variant must belong to an enum",
        FindingKind::MissingVariant => "the enum has no variant with this name",
        FindingKind::AmbiguousVariant => "more than one variant has this name",
        FindingKind::NonTrailingDefault => {
            "a type parameter with a default cannot come before one without"
        }
        FindingKind::InvalidDefaultDependency => {
            "this default names a type parameter that is not visible here"
        }
        FindingKind::DuplicateLocalDeclaration => "this name is already declared in this scope",
    }
}

pub(super) const DUPLICATE_MEMBER: &str = "another member of this declaration has the same name";

pub(super) const PRELUDE_SIGNATURE: &str =
    "this declaration does not have the signature the language requires";

pub(super) const INLINE_CYCLE: &str =
    "this type contains itself, so no value of it has a finite layout";

pub(super) const OVERLAP: &str =
    "this implementation could replace an ownership action the language requires";

pub(super) const CONSTRUCTOR_REGISTRATION: &str =
    "a standard constructor that no implementation may replace has an implementation here";

pub(super) fn registration(kind: RegistrationIssueKind) -> &'static str {
    match kind {
        RegistrationIssueKind::FamilySignature => {
            "the conversion family's signature is not the one the language requires"
        }
        RegistrationIssueKind::MissingDestination => "this conversion names no destination type",
        RegistrationIssueKind::IncompatibleSignature => {
            "this conversion's signature does not fit its family"
        }
        RegistrationIssueKind::IncompleteSignature => {
            "this conversion's signature cannot be checked yet"
        }
        RegistrationIssueKind::DuplicatePair => {
            "another conversion has the same source and destination"
        }
        RegistrationIssueKind::OutsideEndpointOwners => {
            "a conversion may only be declared in the module of one of its types"
        }
        RegistrationIssueKind::ProtectedIdentity | RegistrationIssueKind::ProtectedNumericPair => {
            "this conversion replaces one the language defines"
        }
        RegistrationIssueKind::UnderdeterminedError => {
            "this fallible conversion does not determine its error type"
        }
    }
}
