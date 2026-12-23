# RFC 0012: Predicate refinement types

| Field | Value |
| --- | --- |
| ID | 0012 |
| Status | Draft |
| Owner | Rill project owner |
| Source inputs | Owner design interview of 2026-12-23, recorded under [interview decisions](#interview-decisions). No ticket records that interview. Repository inputs use commit `6746cb446e6d0b59b85ed9f6e85de844c168884b`. [ADR 0003](../adr/0003-overloads-need-a-declaration.md), [ADR 0004](../adr/0004-named-types-are-nominal.md), [ADR 0007](../adr/0007-explicit-mutation-with-conservative-borrow-dependencies.md), [ADR 0010](../adr/0010-file-modules-explicit-exports-and-privacy.md), [ADR 0011](../adr/0011-explicit-numeric-widths-and-utf8-string-views.md), [ADR 0012](../adr/0012-enums-replace-unions-and-literal-overloads.md), [ADR 0013](../adr/0013-caused-by-errors-with-explicit-wrapping.md), [ADR 0017](../adr/0017-user-implementable-conversions.md). Prior art: Vekris, Cosman and Jhala, [Refinement Types for TypeScript](https://arxiv.org/pdf/1604.02480). |
| RFC dependencies | [RFC 0003: conditionals](0003-expressions-bindings-and-control-flow.md#conditional-expressions-and-statements) and [assignment](0003-expressions-bindings-and-control-flow.md#assignment-and-replacement). [RFC 0004: canonical patterns](0004-functions-overloads-and-generic-requirements.md#family-shape-and-canonical-patterns), [placement permission](0004-functions-overloads-and-generic-requirements.md#collection-and-placement-permission) and [call selection](0004-functions-overloads-and-generic-requirements.md#ordinary-call-selection). [RFC 0005: type identity](0005-types-records-enums-and-inference.md#type-forms-and-identity) and [joins](0005-types-records-enums-and-inference.md#permitted-type-relationships-and-joins). [RFC 0006: literals](0006-numbers-strings-and-primitive-operations.md#numeric-literal-spelling) and [integer traps](0006-numbers-strings-and-primitive-operations.md#integer-operations-and-traps). [RFC 0007: borrows](0007-ownership-borrowing-mutation-and-cleanup.md#borrow-acquisition-overlap-and-reborrowing). [RFC 0009: pair identity](0009-user-implementable-conversions.md#pair-collection-and-canonical-identity) and [calls](0009-user-implementable-conversions.md#calls-and-independently-established-endpoints). All six dependencies are Draft. |
| Replaces / superseded by | None. |
| Decision | Not yet decided |
| Reviewed revision | Not yet reviewed |

## Summary and scope

This RFC proposes refinement types. A refinement type is a named type that holds the values of an integer type that satisfy a predicate. The compiler enforces the predicate. A lint profile does not.

```rill
type Positive = i32 where self > 0;
type NonZero = i32 where self != 0;
type Port = u16 where self > 0;
type Percentage = i32 where self >= 0 && self <= 100;
```

The RFC covers language behavior and one standard conversion contract. It owns these rules:

- The declaration and its predicate.
- Admission of a refinement value where its base or an implied refinement is expected.
- The rule that a refinement never selects an overload.
- Compile-time checks of literals and narrowing by a direct test.
- Assignment and borrow rules for refinement places.
- Runtime validation through `tryInto`.

These items are outside this proposal:

- Predicates that relate two values, including function preconditions over several parameters.
- Whole-record invariants such as `lo <= hi`.
- Floating-point, string, list, record and enum bases.
- Proof about arithmetic results, loop invariants and inference of predicates.
- A claim that a refinement removes every panic. See [the division case](#unary-predicates-and-the-division-case).

The owner confirmed the declaration spelling in the interview. The [syntax annex](../grammar/v0-syntax-v1.md) is not yet amended.

## Motivation

A domain value frequently has a smaller valid set than its numeric type. A port is not zero. A percentage is between 0 and 100. A divisor is not zero.

Rill has two ways to express such a rule now. Neither is satisfactory.

- A function can accept the plain numeric type and check the value at run time. The signature does not show the rule. Each caller can omit the check.
- A module can wrap the value in a record with a private field. [ADR 0010](../adr/0010-file-modules-explicit-exports-and-privacy.md) then blocks outside construction. The wrapper loses operators and every numeric interface. The compiler does not check the module's own constructor.

A refinement type puts the rule in the signature. The compiler rejects a call that does not establish the rule. The value keeps the representation and the operations of its base.

These scenarios are illustrative. No measurement of Rill programs supports them.

## Guide-level explanation

This section describes a proposed feature. No compiler implements it.

A refinement declaration names a base type and a predicate. In the predicate, `self` is the candidate value.

```rill
type NonZero = i32 where self != 0;

function divide(a: i32, b: NonZero): i32 {
  return a / b;
}
```

**Use a refinement as its base.** The compiler accepts a `NonZero` value where it expects an `i32`. Arithmetic on it produces `i32`, because arithmetic can leave the valid set.

**Use a refinement as a wider refinement.** The compiler accepts a `Positive` value where it expects a `NonZero`. The compiler knows that each positive value is not zero.

**Establish a refinement.** A program has three ways to obtain a refinement value from a base value.

1. Write a literal.
2. Test an immutable binding with `if` or `guard`.
3. Validate at run time with `tryInto`.

A literal: `let p: Port = 8080;` compiles. `let p: Port = 0;` is a compile error.

A test: inside `if (b != 0) { ... }`, the compiler accepts `b` as a `NonZero`. After `guard b != 0 else { return 0; }`, it accepts `b` in the remaining scope.

A validation: `tryInto<Port>(value)` returns a `Result`.

Example excerpt, not checked. Assume the declarations above and imports of `tryInto`, `Result` and `ConversionError`.

```rill
function safeDivide(a: i32, b: i32): i32 {
  if (b != 0) {
    return divide(a, b);
  }
  return 0;
}

function parsePort(raw: u16): Result<Port, ConversionError> {
  return tryInto<Port>(raw);
}
```

**Limits to know.**

- The compiler does not reason about arithmetic. `p + 1` has the base type. Test or validate the result to get a refinement again.
- A test narrows an immutable binding only. Bind a field or a mutable value to a new `let` first.
- A mutable refinement binding must hold a valid value after each assignment.
- A refinement does not select an overload. `show(port)` uses the `u16` implementation.
- The compiler does not accept a `List<Positive>` where it expects a `List<i32>`.

## Syntax and reference semantics

This section owns the rules below. Other RFCs own the rules that it links. The [interview decisions](#interview-decisions) table lists the directions that the owner confirmed.

### Declaration

The form is:

```ebnf
refinement_declaration = "type", identifier, "=", named_type,
                         "where", predicate, ";" ;
```

- The token after `=` selects the form. `{` starts a record shape. Any other token starts a refinement declaration.
- The declaration must end with `;`.
- `self` is a contextual name. It has this meaning only inside a refinement predicate. The [reserved keyword set](0003-expressions-bindings-and-control-flow.md#identifiers-keywords-and-ordinary-names) does not change.
- `where` is already reserved. On a function it starts a requirement list. After the base of a type declaration it starts a predicate.
- `Base` is the `named_type`. It is an integer primitive type or another refinement type.
- The declaration has no generic parameters in this version.
- The declaration follows the visibility and module rules of other type declarations.
- A refinement type is not a type alias. [RFC 0005](0005-types-records-enums-and-inference.md#type-forms-and-identity) continues to have no alias feature.

The underlying base of a refinement is the integer primitive at the end of its `Base` chain. `type PrivilegedPort = Port where self < 1024;` has the underlying base `u16`.

A refinement has the size, alignment and bit pattern of its underlying base. A program cannot observe a representation difference. Inline-layout checking and implicit-copy classification treat a refinement as its underlying base. The `noBorrow`, `sendable` and `shareable` predicates do the same.

### Predicate fragment

A predicate uses a closed fragment. It mentions only `self` and integer literals.

The grammar is:

```ebnf
predicate   = or_pred ;
or_pred     = and_pred, { "||", and_pred } ;
and_pred    = not_pred, { "&&", not_pred } ;
not_pred    = "!", not_pred | "(", predicate, ")" | comparison ;
comparison  = "self", compare_op, bound | bound, compare_op, "self" ;
compare_op  = "==" | "!=" | "<" | "<=" | ">" | ">=" ;
bound       = [ "-" ], integer_literal ;
```

Each `bound` is a literal of the underlying base. [RFC 0006](0006-numbers-strings-and-primitive-operations.md#numeric-literal-spelling) owns its spelling and range check. A bound outside the base range is a compile error. A bound can carry the suffix of the underlying base and no other suffix.

The fragment has no function calls, arithmetic, field access, other bindings or named constants.

### Value sets and implication

Each refinement `R` with underlying base `B` has a value set `D(R)`. The value set is a subset of the values of `B`.

- For a comparison, `D` is the set of `B` values that make the comparison true.
- `&&` is intersection. `||` is union. `!` is the complement within `B`.
- For a refinement over another refinement, `D(R)` is `D(Base)` intersected with the set of the predicate.

The compiler stores `D(R)` in a canonical form. The form is an ordered list of closed intervals. The intervals are disjoint and no two are adjacent. Two refinements have equal value sets exactly when their canonical forms are equal.

Refinement `S` implies refinement `T` when both have the same underlying base and `D(S)` is a subset of `D(T)`. The compiler decides this on the canonical forms. The result does not depend on a solver, a time limit or a compiler version.

The compiler computes each bound as an exact integer. `i128` and `u128` bases therefore need arithmetic wider than a machine word. The number of intervals is at most linear in the number of comparisons. This RFC sets no separate limit on predicate size.

| Type | Underlying base | Canonical value set |
| --- | --- | --- |
| `Positive` | `i32` | `[1, 2147483647]` |
| `NonZero` | `i32` | `[-2147483648, -1]`, `[1, 2147483647]` |
| `Percentage` | `i32` | `[0, 100]` |
| `Port` | `u16` | `[1, 65535]` |

`Positive` implies `NonZero`. `Percentage` does not imply `NonZero`, because 0 is in its set. `Port` implies no type in this table, because its base differs.

A declaration with an empty value set is a compile error. A declaration whose value set equals its whole `Base` set is a compile error. The second rule prevents an alias written as a refinement.

### Admission

Refinement admission is the rule that accepts a value of one type where another type is expected. This RFC calls it admission. RFC 0004 and RFC 0009 use the word for the same kind of rule, the permitted relations at an input. Other RFCs also use it for unrelated rules. It is not a conversion. It has no run-time effect.

The compiler admits a value of refinement type `S` where it expects type `T` in these cases:

1. `T` is the underlying base of `S`.
2. `T` is a refinement and `S` implies `T`.

Admission applies to an owned value. It applies to a read-only borrow, so the compiler admits `&S` where it expects `&T`. [RFC 0007](0007-ownership-borrowing-mutation-and-cleanup.md#borrow-acquisition-overlap-and-reborrowing) excludes mutation while that borrow is live.

Admission does not apply in these positions:

- An exclusive borrow. The compiler does not admit `&mut S` where it expects `&mut T`, in either direction.
- A generic argument. `List<Positive>` and `List<i32>` are different types for assignment, parameters and returns.
- An element of an existing tuple. RFC 0005 gives tuples no covariance.
- A different underlying base. The compiler does not admit a `Percentage` where it expects a `u8`. [ADR 0011](../adr/0011-explicit-numeric-widths-and-utf8-string-views.md) requires an explicit conversion.

A fresh List or tuple literal is not an existing container. The compiler checks each element against its expected element type by admission, as [RFC 0005 does for fresh elements](0005-types-records-enums-and-inference.md#admission-joins-and-bracket-categories).

Two refinements with equal value sets admit each other. They keep separate names in diagnostics and separate defining modules.

A primitive operator applied to a refinement operand uses the underlying base. Its result has the base type. [RFC 0006](0006-numbers-strings-and-primitive-operations.md#integer-operations-and-traps) continues to own overflow and division traps for these operations.

A `match` types a scrutinee of refinement type as its underlying base. Literal patterns use the base type under the [pattern rules of RFC 0005](0005-types-records-enums-and-inference.md#pattern-typing-scopes-and-explicit-narrowing). A name pattern binds the scrutinee with its refinement type.

Coverage uses the value set of the refinement as the domain of that position. The [literal coverage rule of RFC 0005](0005-types-records-enums-and-inference.md#finite-constructor-coverage) already compares distinct literal rows with a finite integer domain. For `type Digit = u8 where self <= 9;`, arms for `0` through `9` are complete without a wildcard arm. A literal pattern outside the value set is valid, and its arm never runs. A narrowing fact does not change the domain.

The join of two branch types is the shared type when both are identical. If they differ and have the same underlying base, the join is that base. A refinement and its own base also join at the base. An immediate expected type checks each branch by admission instead. These rules follow the [enum join rules of RFC 0005](0005-types-records-enums-and-inference.md#permitted-type-relationships-and-joins).

Inference of a type parameter uses the written type of each argument. It does not apply admission to find a common type argument. Conflicting argument types need an explicit type argument. For a standalone generic `max<T>(a: T, b: T): T`, the compiler rejects the call `max(p, x)` with a `Positive` and an `i32`. It accepts `max<i32>(p, x)`. A family call differs: its arguments match implementation patterns under [matching](#overload-and-conversion-identity).

### Overload and conversion identity

A refinement never selects an implementation. Two rules give that result.

**Matching.** [RFC 0004 call selection](0004-functions-overloads-and-generic-requirements.md#ordinary-call-selection) matches input patterns with the permitted type relations. This RFC adds one relation: a refinement argument matches a fixed pattern of its underlying base. The positions are those of [admission](#admission). Enum variants match a parent pattern in the same way.

- A `Positive` argument matches an `i32` pattern. `&Positive` matches `&i32`.
- `&mut Positive` does not match `&mut i32`.
- `List<Positive>` does not match `List<i32>`. It can match a generic `List<T>` pattern with `T = Positive`.
- A pattern variable captures the exact written type, as [RFC 0004 requires](0004-functions-overloads-and-generic-requirements.md#canonical-keys-and-admitted-static-shapes). `(T, T)` does not match a `Positive` and an `i32`.
- Matching never reads a predicate or a narrowing fact.
- A refinement declaration gives its module no [placement permission](0004-functions-overloads-and-generic-requirements.md#collection-and-placement-permission).

**Specificity.** The new relation adds no alternative to the comparison of two patterns. RFC 0004 ranks the original patterns and their original alternatives. That ranking does not change when a program declares a refinement. Without this rule, `(i32, i32)` would stop being more specific than `(T, T)`, because only the first would match a `Positive` with an `i32`. A plain `i32` call with both implementations would then become ambiguous.

The compiler first finds the patterns that match. It then selects the most specific of them by the unchanged ranking. `add(p, p)` with two `Positive` arguments matches both `(i32, i32)` and `(T, T)`. It selects `(i32, i32)`.

The result type of a call is the result type of the selected implementation. That call has type `i32`.

An implementation cannot select on a refinement. RFC 0004 defines an implementation as a substitution for the type parameters of its family declaration. That substitution must not contain a refinement type at any depth. A violation is a compile error at the `implement` site. The compiler reports it without a call.

```rill
function show<T>(value: &T): string;

implement show(value: &Port): string { /* body */ }        // rejected
implement show(value: &List<Port>): string { /* body */ }  // rejected
implement show(value: &u16): string { /* body */ }         // accepted
```

Without this rule, the first implementation would become the `u16` implementation and reject most `u16` arguments. The diagnostic must name the refinement and its underlying base. It must state the two corrections: implement for the base, or put the refinement in a record.

A refinement remains valid in these positions:

- A parameter or result of a standalone function, such as `divide`.
- A position that the family declaration fixes. With `function scale<T>(value: T, by: Positive): T;`, each implementation repeats `by: Positive`.
- A type argument at a call, a field, a local binding or a standalone signature.

For matching, a fixed refinement position counts as its underlying base. After selection, the compiler checks that argument by admission, with narrowing facts. It checks each argument of a standalone function in the same way.

### Family use at a refinement type

A `where` requirement or an explicit family argument can name a refinement. Examples are `where show(T)` with `T = Positive` and the call `show<Positive>(&p)`. RFC 0004 turns such an argument into an [exact filter](0004-functions-overloads-and-generic-requirements.md#input-selection-and-completion-boundaries) on each implementation. An exact filter would exclude the `i32` implementation of `show`, as it excludes a parent-enum implementation for a variant argument. Generic code over a refinement would then have no `show`, equality or `copy`.

This RFC changes the filter for a refinement. Two rules apply:

1. At a declared input position where [admission](#admission) applies, the filter treats a refinement as equal to its underlying base. At each other position the filter stays exact. The other positions include a place under `&mut` and a generic argument.
2. The declared result, with the written type arguments, must equal the selected implementation's result exactly. RFC 0004 already [requires this equality](0004-functions-overloads-and-generic-requirements.md#symbolic-bodies-and-evidence-goals).

Selection among the implementations that pass the filter uses the unchanged ranking. A requirement and a direct call therefore select the same implementation.

Both rules also apply to the conversion families. The source argument of `into` and `tryInto` is a declared input position, so rule 1 applies to it. The destination stays exact. The comparison of two conversion pairs under [RFC 0009](0009-user-implementable-conversions.md#pair-relations-and-source-context) adds no refinement alternative.

| Use | Implementation selected | Outcome |
| --- | --- | --- |
| Requirement `show(Positive)` for `show<T>(value: &T): string` | `show(value: &i32)` | Holds. Rule 1 admits the implementation. The result is `string` in both. |
| Requirement `add(Positive)` for `add<T>(a: T, b: T): T` | `add(a: i32, b: i32): i32` | Does not hold. The declared result is `Positive`. Rule 2 fails. |
| Requirement `bump(Positive)` for `bump<T>(x: &mut T): void` | None | Does not hold. The position is under `&mut`, so the filter is exact. |
| Requirement `show(List<Positive>)` | Generic `show(value: &List<T>)` | Holds with `T = Positive` when `show(Positive)` holds. A `&List<i32>` implementation does not pass the filter. |

The compiler checks a generic body once with symbolic type parameters. It is sound for `T = Positive` because each operation on `T` has evidence at `Positive`.

Three compiler-provided operations return their input value unchanged. They keep the refinement type. Their result at a refinement type is that refinement type:

- An implicit copy or a move.
- Canonical `copy<T>(&T): T` from [RFC 0007](0007-ownership-borrowing-mutation-and-cleanup.md#copies-and-consuming-operations). After M6 it is the only way to duplicate a scalar.
- The standard identity `into<T, T>`. Its equal-type test compares the written types. `into<Port>(p)` with `p: Port` therefore returns a `Port`.

No other operation has this property. `wrappingAdd`, `saturatingAdd` and each operation that computes a new value return the base.

A type that needs its own `show` or other family behavior uses a record that contains the refinement.

Monomorphization can share one instance between a refinement instantiation and its base instantiation when both run the same code. That sharing is an implementation choice and is not observable.

### Literals

The compiler types a literal with an expected refinement type `R` at the underlying base of `R`. It then checks membership in `D(R)`. A literal outside the set is a compile error.

A declared slot gives a literal an expected refinement type. The declared slots are an annotation, a parameter, a field, a return type, an assignment destination and an element type of a fresh container. A type parameter that an earlier argument fixed to a refinement is also a declared slot.

A sibling branch or an operand of refinement type gives a literal the underlying base only. `if (c) p else 0` with `p: Positive` has type `i32`. `p + 1` and `p == 0` type their literals as `i32`. RFC 0003 lets a sibling supply context to an unresolved literal. This rule limits that context to the base.

A suffixed literal keeps its suffix type under RFC 0006. With an expected refinement type, that suffix must name the underlying base. `let p: Port = 80u16;` is valid. `let p: Port = 80i32;` is a type mismatch.

The literal can be a directly negated literal under the [RFC 0006 rule](0006-numbers-strings-and-primitive-operations.md#numeric-literal-spelling). The compiler evaluates no other expression. It rejects `let p: Port = 80 + 1;`, because the addition has type `u16`.

### Narrowing

A narrowing test is a predicate of the fragment with one binding in place of `self`. The binding must meet each condition:

- It is an immutable local `let` binding or a parameter.
- Its type is an integer primitive or a refinement.

Narrowing applies to the statement form and the expression form of `if` in [RFC 0003](0003-expressions-bindings-and-control-flow.md#conditional-expressions-and-statements). Parentheses around the condition do not change it. A `while` condition records no fact.

An `if` condition can be one narrowing test. Let `C` be the value set of the test and `X` the value set of the binding's type. Inside the first branch, the binding has the fact set `X` intersected with `C`. Inside the `else` branch, it has `X` minus `C`. Nested tests intersect their fact sets.

An `if` condition can also be a top-level `&&` of narrowing tests on different bindings. Each binding gets its fact set inside the first branch. The `else` branch gets no fact, because either test can be the one that failed.

The compiler admits the binding where it expects refinement `T` when the fact set is a subset of `D(T)`.

A fact also applies inside an arrow function written in the scope of the fact. The arrow captures the tested value, and the binding is immutable. The fact therefore holds for the captured value.

The declared type of the binding does not change. Inference, joins and call selection use the declared type. Only the admission check reads the fact set.

A Boolean [`guard` statement](0003-expressions-bindings-and-control-flow.md#guards-and-successful-payload-bindings) can have the same two condition forms. Each tested binding has its fact set in the scope that follows the guard. RFC 0003 requires that the failure block does not fall through. The failure block gets no fact.

```rill
function safeDivide(a: i32, b: i32): i32 {
  guard b != 0 else { return 0; }
  return divide(a, b);
}
```

The compiler records no fact for these forms:

- A `let mut` binding.
- A field path, index expression or call result.
- A condition that joins tests on different bindings with `||` or `!`.
- A comparison of two bindings, or a form outside the fragment.
- Code after an `if`, including code after an early `return` in a branch. Use `guard` for that pattern.
- A `guard let` form. It binds a payload and tests no fragment predicate.

### Mutable places

A place of refinement type holds a member of its value set at all times. This applies to a `let mut` binding and to a record field.

- Each assignment to the place requires a right side that the compiler admits to the place's type.
- The compiler rejects a compound assignment such as `p -= 10`, because its result has the base type.
- No scope or borrow permits a temporarily invalid value.

A record field can have a refinement type. Construction and field assignment check it as above. A record declaration cannot have a `where` predicate in this version.

### Runtime validation

For each refinement `R` with underlying base `B`, the compiler provides one conversion pair. Its destination is `R`, its source is `B` and its error is `ConversionError`.

```rill
tryInto<Port>(value)   // Result<Port, ConversionError>
```

- The pair evaluates its argument once. It returns `Ok` with the same value when the value is in `D(R)`. It returns `Err` in the other case. It does not panic.
- The destination is the refinement itself. RFC 0009 requires the destination to equal the requested type.
- The source matches by admission, as a [permitted source admission of RFC 0009](0009-user-implementable-conversions.md#whole-pair-matching-and-specificity). `tryInto<Positive>(percentage)` therefore uses the `i32` pair.
- The compiler provides no pair for a source with a different underlying base. [RFC 0009](0009-user-implementable-conversions.md#calls-and-independently-established-endpoints) does not chain conversions. Write `tryInto<u16>(x)` and then `tryInto<Port>(...)`.
- The compiler provides no `into` pair with a refinement destination.

**Error.** A failed validation returns `ConversionError` with a new unit variant. The variant is `OutsideRefinement`. It has no payload, as the other standard conversion errors have none.

The error does not name the refinement or the rejected value. The origin of the `Err` wrapper identifies the `tryInto` call. A program that needs more detail wraps the error under [ADR 0013](../adr/0013-caused-by-errors-with-explicit-wrapping.md).

A width conversion and a validation have the same error type. They compose without a wrapper:

```rill
let port = tryInto<Port>(tryInto<u16>(x)?)?;
```

[RFC 0006](0006-numbers-strings-and-primitive-operations.md#protected-numeric-conversions-and-explicit-arithmetic-helpers) owns `ConversionError`. It needs an amendment for the new variant.

**User pairs.** A user can register an `into` or `tryInto` pair whose destination is a refinement. These conditions apply:

- The registration is in the module that declares the refinement, or in the family's defining module. A refinement is a destination endpoint for [RFC 0009 placement](0009-user-implementable-conversions.md#endpoint-placement-permission).
- The source type is not the underlying base of the refinement. That pair belongs to the compiler. Collection rejects a registration for it.
- The source type contains no refinement. Such a pair would reject values that its base pattern appears to accept. Collection rejects it.
- The body gets no special permission. It must produce the refinement value through a literal, a narrowing test or the compiler-provided pair.

Example excerpt, not checked. Assume a user enum `PortError`.

```rill
implement tryInto<Port>(value: &string): Result<Port, PortError> {
  /* parse a u16, then validate it with tryInto<Port> */
}
```

A generic decoder that requires `tryInto(T, &string, E)` can then use `T = Port`. The pair for `Port` and the pair for `u16` have different destinations, so the first does not replace the second.

### Unary predicates and the division case

A predicate constrains one value. It cannot relate two values.

`divide(a: i32, b: NonZero)` still panics when `a` is the minimum `i32` and `b` is `-1`. The exact precondition relates `a` and `b`. This version cannot state it. A refinement therefore removes the zero-divisor panic and does not make division total.

Operators keep the checked behavior of [RFC 0006](0006-numbers-strings-and-primitive-operations.md#integer-operations-and-traps) for every operand type. A compiler can remove a check that it proves unreachable. That removal is not observable.

A program can use a narrower unary type to avoid the case. Examples are a `Positive` divisor or a dividend type that excludes the minimum.

## Valid/invalid examples and diagnostics

These are proposed cases. They are not compiler results. Each case is an excerpt. Assume the four declarations in [the summary](#summary-and-scope) and `divide` from [the guide](#guide-level-explanation).

| Case | Context | Expected outcome | Owning rule | Evidence |
| --- | --- | --- | --- | --- |
| P1 | `let p: Port = 8080;` | Accepted. | [Literals](#literals) | NotChecked |
| P2 | `let p: Port = 0;` | Compile-time rejection. The literal is outside the value set. | [Literals](#literals) | NotChecked |
| P3 | `let p: Port = 80 + 1;` | Compile-time rejection. The right side has type `u16`. | [Literals](#literals) | NotChecked |
| P4 | `x: Positive`, call `divide(10, x)` | Accepted. `Positive` implies `NonZero`. | [Value sets](#value-sets-and-implication) | NotChecked |
| P5 | `x: Percentage`, call `divide(10, x)` | Compile-time rejection. 0 is in `Percentage`. | [Value sets](#value-sets-and-implication) | NotChecked |
| P6 | `p: Port`, expression `p + 1` passed to a `u16` parameter | Accepted. The sum has type `u16`. It can panic on overflow. | [Admission](#admission) | NotChecked |
| P7 | `x: Percentage`, passed to a `u8` parameter | Compile-time rejection. The bases differ. | [Admission](#admission) | NotChecked |
| P8 | `xs: List<Positive>`, passed to a `List<i32>` parameter | Compile-time rejection. | [Admission](#admission) | NotChecked |
| P9 | `let mut p: Positive = 5;` then `&mut p` passed to a `&mut i32` parameter | Compile-time rejection. | [Admission](#admission) | NotChecked |
| P10 | `p: Positive`, `&p` passed to a `&i32` parameter | Accepted. | [Admission](#admission) | NotChecked |
| P11 | `implement show(value: &Port)` for the family `show<T>(value: &T)`. Separately, `implement show(value: &List<Port>)`. | Compile-time rejection at each `implement` site, without a call. | [Identity](#overload-and-conversion-identity) | NotChecked |
| P12 | `b: i32` parameter, `if (b != 0) { return divide(a, b); }` | Accepted. | [Narrowing](#narrowing) | NotChecked |
| P13 | `b: i32` parameter, `if (b == 0) 0 else divide(a, b)` as an expression | Accepted. The `else` fact set excludes 0. | [Narrowing](#narrowing) | NotChecked |
| P14 | `let mut b: i32`, `if (b != 0) { return divide(a, b); }` | Compile-time rejection. A mutable binding has no fact. | [Narrowing](#narrowing) | NotChecked |
| P15 | `if (cfg.port > 0) { listen(cfg.port); }`, where `listen` takes `Port` | Compile-time rejection. A field path has no fact. | [Narrowing](#narrowing) | NotChecked |
| P16 | `x: i32` parameter, `if (x >= 0) { if (x <= 100) { takesPercentage(x); } }` | Accepted. Nested facts intersect. | [Narrowing](#narrowing) | NotChecked |
| P17 | `let mut p: Positive = 5; p -= 10;` | Compile-time rejection. | [Mutable places](#mutable-places) | NotChecked |
| P18 | `tryInto<Port>(0u16)` | Runtime `Err` with `ConversionError`. No panic. | [Validation](#runtime-validation) | NotChecked |
| P19 | `x: i32`, `tryInto<Port>(x)` with no user pair for that source | Compile-time rejection. No pair has this source base. | [Validation](#runtime-validation) | NotChecked |
| P20 | A user writes `implement tryInto<Positive>(value: i32)`. | Collection rejects the registration. | [Validation](#runtime-validation) | NotChecked |
| P21 | `divide(-2147483648, tryInto<NonZero>(-1i32)?)` | Accepted. It panics when evaluated. | [Division case](#unary-predicates-and-the-division-case) | NotChecked |
| P22 | `type Never = i32 where self > 0 && self < 0;` | Compile-time rejection. The value set is empty. | [Value sets](#value-sets-and-implication) | NotChecked |
| P23 | `type PrivilegedPort = Port where self < 1024;` then a `PrivilegedPort` passed to a `Port` parameter | Accepted. | [Declaration](#declaration) | NotChecked |
| P24 | Family `scale<T>(value: T, by: Positive): T` with `implement scale(value: i32, by: Positive)` | Accepted. The declaration fixes the refinement position. | [Identity](#overload-and-conversion-identity) | NotChecked |
| P25 | A user writes `implement into<UserId>(value: Port)`. | Collection rejects the registration. | [Validation](#runtime-validation) | NotChecked |
| P26 | `p: Port`, call `show(p)` with an implementation for `u16` | Accepted. The call uses the `u16` implementation. | [Identity](#overload-and-conversion-identity) | NotChecked |
| P27 | `function double<T>(x: T): T where add(T)`, called as `double(p)` with `p: Positive` and only `add(i32, i32): i32` | Compile-time rejection. The requirement `add(Positive)` does not hold. | [Family use](#family-use-at-a-refinement-type) | NotChecked |
| P28 | `let mut p: Positive = 5;` then `bump(&mut p)` with only `bump(x: &mut i32)` | Compile-time rejection. No pattern matches. | [Identity](#overload-and-conversion-identity) | NotChecked |
| P29 | `xs: List<Positive>`, call `show(&xs)` with `implement<T> show(value: &List<T>) where show(T)` and `show(value: &i32)` | Accepted. | [Family use](#family-use-at-a-refinement-type) | NotChecked |
| P30 | `a: i32` and `b: i32` parameters, `if (a > 0 && b != 0) { takesPositive(a); return divide(1, b); }` | Accepted. Each binding has its fact in the first branch. | [Narrowing](#narrowing) | NotChecked |
| P31 | `p: Positive`, `x: i32`, call `max(p, x)` for the standalone generic function `max<T>(a: T, b: T): T`. Separately, `max<i32>(p, x)`. | The first call is rejected for conflicting type arguments. The second is accepted. | [Admission](#admission) | NotChecked |
| P32 | `b: i32` parameter, `guard b != 0 else { return 0; }` then `return divide(a, b);` | Accepted. The guard gives `b` its fact in the following scope. | [Narrowing](#narrowing) | NotChecked |
| P33 | `xs: List<Positive>`, call `show(&xs)` with both `show(value: &List<i32>)` and `implement<T> show(value: &List<T>) where show(T)` | Accepted. Only the generic pattern matches. | [Family use](#family-use-at-a-refinement-type) | NotChecked |
| P34 | The module that declares `Port` writes `implement tryInto<Port>(value: &string)`. Separately, another module writes it. | The first registration is accepted. The second is rejected for placement. | [Validation](#runtime-validation) | NotChecked |
| P35 | `x: i32`, `tryInto<Port>(tryInto<u16>(x)?)?` in a function that returns `Result<Port, ConversionError>` | Accepted. Both steps have the same error type. | [Validation](#runtime-validation) | NotChecked |
| P36 | `type Bad = u16 where self > 0` with no final semicolon | Syntax rejection. | [Declaration](#declaration) | NotChecked |
| P37 | `b: i32` parameter, `guard b != 0 else { return 0; }` then the arrow `(a: i32) => divide(a, b)` | Accepted. The fact holds for the captured value. | [Narrowing](#narrowing) | NotChecked |
| P38 | `p: Positive`, `let s = add(p, p);` with only `add(a: i32, b: i32): i32` | Accepted. `s` has type `i32`. | [Identity](#overload-and-conversion-identity) | NotChecked |
| P39 | `type Digit = u8 where self <= 9;`, `d: Digit`, a `match (d)` with arms for `0` through `9` and no wildcard arm. Separately, the same match without the `9` arm. | The first is accepted. The second is rejected for incomplete coverage, with 9 as the uncovered value. | [Admission](#admission) | NotChecked |
| P40 | `p: Positive`, `let x = if (c) p else 0;`. Separately, `let y: Positive = if (c) p else 0;`. | The first is accepted and `x` has type `i32`. The second is rejected, because the annotation gives `0` the expected type `Positive`. | [Literals](#literals) | NotChecked |

Each rejection uses an existing code from the [diagnostic code registry](../diagnostic-codes.md) where its problem kind fits. This RFC proposes two new problem kinds. The registry does not contain them until acceptance. The code numbers follow the registry at `origin/main` on 2026-12-23.

| Rejection | Cases | Code |
| --- | --- | --- |
| A literal outside the value set, or a bound outside the base range | P2, P40 | R0002 |
| A value that is not admitted to the expected type | P3, P5, P7, P8, P9, P14, P15, P17 | R0100 |
| No pattern matches the refinement argument | P28 | R0300 |
| Conflicting inferred type arguments | P31 | R0301 |
| A requirement that does not hold at the refinement type | P27 | R0302 |
| Incomplete match coverage | P39 | R0106 on `origin/main` |
| A user registration of the compiler-provided pair | P20 | R0311 |
| A conversion registered outside the permitted modules | P34 | R0312 |
| No conversion pair for the source type | P19 | R0314 |
| A malformed declaration or predicate | P36 | R0001 |
| An empty value set or a whole-base value set | P22 | Proposed R0111, invalid refinement declaration |
| A refinement in an implementation substitution or a conversion source | P11, P25 | Proposed R0306, refinement in a selecting position |

This RFC fixes no message text. An R0100 explanation must name the refinement and, where one exists, a value that the proof does not exclude.

## Feature interactions

**Nominal types.** [ADR 0004](../adr/0004-named-types-are-nominal.md) makes each named type distinct. A refinement keeps a distinct name and defining module. Admission is a new, limited exception to exact type equality. This RFC proposes that exception for owner review.

**Literal types.** [ADR 0012](../adr/0012-enums-replace-unions-and-literal-overloads.md) removed literal types and literal overloads. A program can write `type Five = i32 where self == 5;`. That type does not restore the removed features. It cannot select an overload, and a literal does not infer it without an expected type.

**Numeric conversions.** [ADR 0011](../adr/0011-explicit-numeric-widths-and-utf8-string-views.md) requires `tryInto` between widths, also for values known to fit. This RFC keeps that rule. A refinement never makes a cross-base conversion implicit or infallible.

**Conversions.** [RFC 0009](0009-user-implementable-conversions.md#pair-collection-and-canonical-identity) owns pair collection. This RFC adds compiler-provided pairs, a destination endpoint rule and two collection rejections. RFC 0009 must reference those rules before joint review. RFC 0006 must add the new `ConversionError` variant.

**Pattern narrowing.** [RFC 0005](0005-types-records-enums-and-inference.md#pattern-typing-scopes-and-explicit-narrowing) narrows an enum value inside a match arm. That rule and this RFC's narrowing are separate. A match guard records no refinement fact in this version.

**Flow facts.** [RFC 0006](0006-numbers-strings-and-primitive-operations.md#proposed-m43-literal-and-primitive-checking) forbids evaluation of comparisons to check types. [RFC 0003](0003-expressions-bindings-and-control-flow.md#proposed-finite-boolean-and-exit-analysis) infers no path correlation. Narrowing evaluates nothing. It reads the written form of a condition. It is still a new kind of fact for type checking, and this RFC proposes it as a departure from those two rules.

**Terms.** RFC 0005 uses "refinement" and "refinable place" for a variant view inside a match arm. That use is unrelated to a refinement type. On acceptance, RFC 0005 changes those words to its own term, variant view.

**Ownership.** Integer types are copyable. A refinement has the copy behavior of its underlying base. This RFC adds no cleanup, dependency or capture rule.

**Privacy.** A module can still keep an invariant behind `private` fields. That method remains the way to protect a relation between two fields.

## Compatibility and migration

No released compiler exists. The effects below are on designs and source examples.

- The declaration form is new. The [version-1 syntax annex](../grammar/v0-syntax-v1.md) rejects it now. No accepted source changes meaning.
- `where` gets a second position, after the base of a type declaration. `self` gets a contextual meaning inside a predicate.
- Each predicate comparison parses as a comparison under the [generic-argument commitment rule](../grammar/v0-syntax-v1.md#generic-arguments-versus-comparisons). That rule commits only when the tokens after `<` scan as a type argument. A bound is an integer literal or a negated literal. Neither can start a type.
- A new `ConversionError` variant changes each exhaustive match on that enum in existing examples.
- Existing prototypes that validate integers by hand continue to work. Migration to a refinement is optional.
- Changing a published refinement's predicate changes which callers compile. Narrowing the value set can break callers. Widening it can break code that relied on implication. Widening it also breaks each `match` that covered the old value set without a wildcard arm, as a new enum variant does.
- The feature does not change ABI compatibility, because the representation is the base representation.

### Amendments on acceptance

This RFC changes no other document before acceptance. The owner chose this order in the interview. On acceptance, apply these amendments:

| Document | Amendment |
| --- | --- |
| [Syntax annex](../grammar/v0-syntax-v1.md) and its EBNF | Add `refinement_declaration` and the predicate productions from [declaration](#declaration) and [predicate fragment](#predicate-fragment). Record the new EBNF digest. |
| [RFC 0003](0003-expressions-bindings-and-control-flow.md) | Reference [narrowing](#narrowing) from the `if` and `guard` rules. State that `self` is contextual in a predicate. |
| [RFC 0004](0004-functions-overloads-and-generic-requirements.md) | Add the refinement-to-base relation for matching, with no new comparison alternative. Add the filter rule for a refinement family argument. Reference the substitution rule and the treatment of fixed refinement positions. |
| [RFC 0005](0005-types-records-enums-and-inference.md) | Add the refinement declaration to the type forms. Reference [admission](#admission) and its join rule. Replace "refinable place" and "refinement" in the pattern rules with variant-view wording. |
| [RFC 0006](0006-numbers-strings-and-primitive-operations.md) | Add the unit variant `OutsideRefinement` to `ConversionError`, with display and equality. Reference the [literal check](#literals). |
| [RFC 0007](0007-ownership-borrowing-mutation-and-cleanup.md) | State that copies and moves keep a refinement type. |
| [RFC 0009](0009-user-implementable-conversions.md) | Add the compiler-provided pairs, the refinement destination endpoint, refinement source admission and the two collection rejections. State that the identity test compares written types. |
| [Diagnostic code registry](../diagnostic-codes.md) | Add R0111 and R0306 with the meanings in [the diagnostics table](#validinvalid-examples-and-diagnostics). |
| [Library catalogue](../standard-library-contracts.md) | Add the `ConversionError` variant and the compiler-provided pairs to `std::convert`. |

## Security/resource implications

A refinement guarantees only that a value of that type is in the value set. The guarantee depends on the rules in [admission](#admission) and [mutable places](#mutable-places). No proof of those rules exists.

- The feature gives no guarantee about panics, overflow or resource use.
- Native code that writes a refinement value through a trusted binding is outside this guarantee. [RFC 0011](0011-trusted-native-c-bindings.md) would need a validation rule for such values.
- Validation costs one membership test on an integer. The test compares the value with each interval bound.
- The canonical form grows at most linearly with the number of comparisons in a predicate.
- Admission and narrowing have no run-time cost.

## Rationale, alternatives and prior art

**Do nothing.** Private-field records already protect an invariant. They lose operators and numeric interfaces, and the compiler does not check the constructor. The interview rejected this option for domain invariants.

**A lint profile.** A lint can report a missing check. It cannot make a signature a guarantee. The owner settled this choice before the interview.

**Solver-decided implication.** The cited paper reduces subtyping to a validity query for an SMT solver in its section 3.2. That method accepts more programs. Acceptance can then depend on the solver version and its time limit. This RFC uses a closed fragment with an exact procedure.

**Declared chains only.** A refinement could imply only the types in its own `Base` chain. Two equivalent types from different modules would then not work together. The value-set procedure avoids that at small cost.

**Refinements in overload identity.** A `show(Port)` implementation separate from `show(u16)` is useful. Selection would then need implication to rank candidates. `Positive` and `Percentage` overlap and neither implies the other. A narrowing test could also change which body runs. ADR 0012 removed literal overloads for a related reason.

**Refinement overloads by value set.** Identity could use the value set, with set inclusion as specificity and overlap as an error. Prior art differs.

Ada excludes subtypes from overload resolution ([AARM 8.6](https://adaic.org/resources/add_content/standards/05aarm/html/AA-8-6.html)). Sail tries overloads in written order ([Sail manual](https://alasdair.github.io/manual.html)). Raku selects by `subset` at run time and breaks ties by declaration order ([Raku functions](http://docs.raku.org/language/functions)). The drafting agent found no language that ranks overloads by predicate implication. This RFC can be relaxed to that design later without breaking a valid program. The owner kept the present rule for this version.

**A separate matching mode.** An earlier draft matched by an erased key and rejected a `List<Positive>` call when a `List<i32>` implementation existed. That call never ran a generic body in place of the specific one. RFC 0004 already matches enum variants by permitted relations, and a `List<Variant>` call uses a generic implementation. This RFC uses the same rule for both.

**Flow analysis for mutable bindings.** The paper converts assignments to SSA form and infers loop invariants in its section 2.2.2. This RFC narrows immutable bindings only. A fact then cannot become false, and no invalidation rule is necessary.

**Temporary violation.** The compiler could check a mutable place when its scope or borrow ends. Each read in between would then be unreliable. The paper permits a violation only inside a constructor, in its section 4.4.

**Relational predicates.** The paper lets a refinement mention other parameters and immutable fields. Examples are `idx<a>` in section 2.1.1 and `natLE<this.w>` in section 2.2.3. That power needs a solver and immutable fields. Rill has neither. The paper also forbids a refinement that mentions a mutable field. This RFC keeps the same principle.

**Runtime validation.** The paper has no run-time check. It lists a dynamic cast as future work in its section 4.1. This RFC adds validation through the existing `tryInto` family and adds no new vocabulary.

The paper's type names are transparent abbreviations. Its overloading checks one body against several signatures. Neither gives a model for Rill's nominal names or static family selection. Those rules in this RFC are Rill decisions.

## Implementation implications

No implementation exists. Nobody has written compiler, checker or library code for this feature.

Fixed behavior: the value set of each declaration, the implication result, the admission positions, the matching relation and the validation result.

Permitted choices: the data structure for value sets, the sharing of generic instances and the removal of unreachable checks.

Foreseeable work:

- Parse the declaration and the predicate fragment.
- Compute canonical value sets with arithmetic that does not overflow at the base limits.
- Add admission to assignment, argument, return and field checks.
- Add the refinement-to-base relation to pattern matching. Reject a refinement in an implementation substitution.
- Record fact sets for immutable bindings in `if` branches and after guards.
- Use value sets as literal domains in match coverage.
- Generate the validation pair and add the new `ConversionError` variant to the standard library.
- Add the two new diagnostic codes and the explanations for the reused codes.

This draft makes no commitment to a milestone.

## Evidence and checking plan

| Artifact / revision | Evidence label | Rule/question exercised | Checker/tool and command/environment | Observed outcome | Limits |
| --- | --- | --- | --- | --- | --- |
| Refinement Types for TypeScript, arXiv 1604.02480, sections 2.1.1, 2.1.2, 2.2.2, 2.2.3, 3.2, 4.1 and 4.4 | HandChecked | Prior-art statements in the rationale. | Drafting agent read a local text extraction on 2026-12-23. | The cited sections contain the stated rules. | The extraction lost some symbols. The supplemental rules were not read. |
| ADRs 0003, 0004, 0007, 0010, 0011, 0012 and 0017 at the repository commit | HandChecked | Existing constraints named in this draft. | Drafting agent read the files on 2026-12-23. | The quoted constraints are present. | The [readiness record](#readiness-record) states which parts of RFCs 0003 through 0009 the drafting agent read. |
| Value-set table in this draft | HandChecked | The four canonical sets and the stated implications. | Drafting agent computed them by hand on 2026-12-23. | The table matches the declarations. | No tool computed the sets. |
| [Generic-argument commitment rule](../grammar/v0-syntax-v1.md#generic-arguments-versus-comparisons) and type grammar at the repository commit | HandChecked | Whether a predicate comparison can commit as a generic reference. | Drafting agent read the rule and the `type_expression` productions on 2026-12-23. | No bound can start a type argument, so no commitment occurs. | No parser ran. |
| Diagnostic code registry, version 1, at the repository commit | HandChecked | Fit of each rejection to an existing problem kind. | Drafting agent read all registry entries on 2026-12-23. | Nine rejection groups fit existing codes. Two need new kinds. | The registry owner has not reviewed the mapping. |
| Diagnostic code registry at `origin/main` commit `f72e36295d` | HandChecked | Whether the proposed code numbers are free. | Drafting agent listed the registry headings on 2026-12-23. | That revision assigns R0104 and R0305 to other problem kinds. It adds R0106 for incomplete patterns. R0111 and R0306 are unused there. | The registry can change again before acceptance. |
| P1 through P40, this draft | NotChecked | All owned rules. | No implementation or test run. | No observed result. | Expected results appear above. |

### Planned checks. Not executed evidence

- Compare the canonical-form procedure with direct enumeration for each predicate over a small base such as `i8`.
- Check implication against enumeration for each pair of those predicates.
- Check P1 through P40 in the compiler when the parser, checker and conversion collection exist.
- Check P18 and P21 at run time on each supported target.
- Search for an admission path that puts a value outside the set into a refinement place. Include exclusive borrows, generic containers, closures and native bindings.

## Open/deferred questions

**In-scope semantic blockers.** The owner resolved findings F1 through F6 of the [readiness record](#readiness-record). The drafting agent knows of no other unanswered in-scope choice. The reading record lists what it read.

**Acceptance steps.** Nobody has applied the [amendments on acceptance](#amendments-on-acceptance). The readiness record names the joint review set.

**Implementation and validation gates.** All implementation work in [implementation implications](#implementation-implications) is open. The [source coverage map](README.md#source-to-rfc-coverage-map) has one row for the interview.

**Outside this proposal.**

- Named compile-time constants in predicates and in literal checks. Rill has no constant declaration. This version uses literals only.
- A panicking validation form.
- Narrowing from a match guard, an early return or a mutable binding.
- Overloads that select on a refinement by value set.
- Validation in one step from an integer source with a different base. The owner deferred it in the interview. General conversion chaining stays excluded by RFC 0009.
- Relational predicates and function preconditions.
- Whole-record invariants and immutable fields.
- Floating-point bases and a length measure for strings and lists.
- Generic refinement declarations and read-only covariance of containers.

## Decision and change history

### Readiness record

The drafting agent ran the [ReviewReady checklist](README.md#canonical-reviewready-checklist) three times on 2026-12-23 at the owner's request. The third review followed a wider read of the dependency RFCs. Result of the third review, after the owner's later rulings: ten criteria pass and one is partial. The RFC stays Draft under direction 51.

**Joint review set.** Review this RFC with RFCs 0003, 0004, 0005, 0006, 0007 and 0009 at repository commit `f72e36295d`. The branch contains a merge of that commit. The six files are the same there as at `6746cb446e6d0b59b85ed9f6e85de844c168884b`, where the checker read them. This RFC's revision is a commit on branch `docs/rfc-0012-refinement-types`. A reviewer must record the exact commit. All six dependencies are Draft at that commit.

| Criterion | Result | Evidence and gaps |
| --- | --- | --- |
| Identity and responsibility | Pass | ID, filename, register row and metadata agree. The scope and owner are stated. No placeholder remains. |
| Source reconciliation and coverage | Pass | The interview table maps each direction to a section. The coverage map has one row. The interview has no ticket or comment record. The owner accepted that limit in direction 42. |
| Understandable proposal | Pass | Motivation, guide, cases and non-goals form one unit. |
| Complete proposed semantics | Pass | Findings F1 through F6 are resolved. The checker knows of no unanswered in-scope choice. The reading record limits that statement. |
| Dependencies and annexes | Partial | The joint review set is named above. The checker read the reference rules of each dependency, with the gaps in the reading record. The dependencies are Draft, so their rules can change. |
| Cases and diagnostics | Pass | 40 cases have context, outcome, rule and label. Each rejection maps to a code. All cases are NotChecked. |
| Compatibility and risk | Pass | Source, ABI, predicate-change and resource effects are stated. No soundness claim is made. |
| Implementation and evidence honesty | Pass | No implementation exists and the text says so. Evidence rows are HandChecked or NotChecked. |
| Open and deferred work | Pass | Future scope is separate from the rules. No finding is open. |
| Readability and traceability | Pass | The style record lists the checks. The ASD-STE100 vocabulary audit is unverified. The owner accepted that recorded gap in direction 48. RFCs 0005 and 0007 record the same gap. |
| Decision discipline | Pass | Status is Draft. No acceptance is claimed. Each interview direction is recorded as a source input. |

**Findings of the first and second reviews.** The owner resolved each one.

- F1. The draft matched calls by an erased key with a later check. Direction 39 adopted the matching relations of RFC 0004 and RFC 0009.
- F2. The draft did not state whether a fact applies inside an arrow function. Direction 40 states it.
- F3. RFC 0005 uses "refinement" for a variant view. Direction 41 keeps the term here and changes RFC 0005 on acceptance.
- F4. A `match` on a refinement value had no rule. Direction 44 states it.

**Findings of the third review.**

- F5. Direction 39 was incomplete in two ways. First, RFC 0004 compares patterns by their matching sets. A refinement relation in those sets would make `(i32, i32)` and `(T, T)` incomparable in each program that declares a refinement. Second, RFC 0004 filters a requirement such as `show(Positive)` by exact equality. That filter excludes the `i32` implementation. The text now states a [specificity rule](#overload-and-conversion-identity) and a [filter rule](#family-use-at-a-refinement-type). Both keep each outcome that the owner confirmed. Direction 45 confirms the two rules.
- F6. The RFC does not state which contexts give a literal an expected refinement type. RFC 0003 lets an established sibling branch or operand supply context to an unresolved literal. Direction 46 states the rule.

**Reading record.** The checker read these parts of the reference rules by 2026-12-23:

- RFC 0003: all rules from expressions through result-use checking. Of lexical tokens, only the keyword and identifier rules.
- RFC 0004: all reference rules.
- RFC 0005: all reference rules.
- RFC 0006: types, literal spelling, integer operations, literal and primitive checking, numeric conversions and the core conversion interface. Not read: the parser grammar, text rules, literal scanning and interpolation.
- RFC 0007: all reference rules.
- RFC 0008: public shapes through infix wrapping. The rest was searched by keyword only.
- RFC 0009: all reference rules.

The checker did not read the example, interaction and rationale parts of those RFCs.

**Notes from the wider read.**

- F7. Direction 44 rests on a statement that a `match` on an integer always needs a wildcard arm. That statement is wrong. RFC 0005 permits exact literal coverage of a finite integer domain. Direction 47 replaces that coverage rule with coverage by the value set.
- The wider read added four statements with no new decision. They cover the conversion scope of the filter rule and the suffix rule for literals and bounds. They also cover the property predicates. Direction 49 confirms the first three. Direction 47 replaced the fourth.

**Style record.** A script checked sentence length and dash use. The checker read the complete text once against the listed rules of the [writing style](README.md#writing-style). The checker rewrote the passive sentences that it found in prose and split one long list block. These gaps remain:

- No ASD-STE100 vocabulary audit was performed. The checker does not have the standard's dictionary.
- Table cells and history rows keep short passive forms.

### Interview decisions

The owner confirmed these directions in the design interview of 2026-12-23. The interview is a source input. It is not acceptance of this RFC.

| No. | Direction | Section |
| --- | --- | --- |
| 1 | A refinement is admitted as its own base. Operators produce the base. | [Admission](#admission) |
| 2 | Different bases are never implicitly compatible. | [Admission](#admission) |
| 3 | The compiler decides implication over a closed fragment with an exact procedure and no SMT solver. | [Value sets](#value-sets-and-implication) |
| 4 | A refinement does not select an overload and gives no placement permission. Direction 39 states the mechanism. | [Identity](#overload-and-conversion-identity) |
| 5 | Generic arguments are invariant. `List<Positive>` is not accepted as `List<i32>`. | [Admission](#admission), [Identity](#overload-and-conversion-identity) |
| 6 | Refined field types are included. Whole-record invariants are deferred. | [Mutable places](#mutable-places) |
| 7 | Literals are checked at compile time. | [Literals](#literals) |
| 8 | A direct test narrows an immutable binding in both branches. | [Narrowing](#narrowing) |
| 9 | A mutable refinement binding is valid after each assignment. | [Mutable places](#mutable-places) |
| 10 | Admission applies to owned values and `&T`, never to `&mut T`. | [Admission](#admission) |
| 11 | Validation uses a compiler-provided `tryInto` pair for the own base. Users cannot implement that pair. Direction 31 amends the wider ban. | [Validation](#runtime-validation) |
| 12 | One standard error type reports each validation failure. Direction 32 selects it. | [Validation](#runtime-validation) |
| 13 | Validation accepts the refinement's own base only. | [Validation](#runtime-validation) |
| 14 | Predicates are unary. The minimum-by-minus-one division panic is a recorded non-goal. | [Division case](#unary-predicates-and-the-division-case) |
| 15 | Bases are integers only. | [Declaration](#declaration) |
| 16 | A refinement over a refinement is the conjunction over the underlying base. | [Declaration](#declaration) |
| 17 | An implementation cannot select on a refinement. The same rule applies to the source of a user conversion. | [Identity](#overload-and-conversion-identity), [Validation](#runtime-validation) |
| 18 | The predicate grammar is as written. Named constants stay outside it. | [Predicate fragment](#predicate-fragment) |
| 19 | Value sets use the canonical interval form with exact integer bounds. No separate size limit applies. | [Value sets](#value-sets-and-implication) |
| 20 | An empty value set and a whole-base value set are compile errors. | [Value sets](#value-sets-and-implication) |
| 21 | Different types of one base join at the base. An expected type checks each branch by admission. | [Admission](#admission) |
| 22 | Generic inference uses written types. Conflicts need an explicit type argument. | [Admission](#admission) |
| 23 | A top-level `&&` of tests on different bindings narrows each binding in the first branch only. | [Narrowing](#narrowing) |
| 24 | Code after an early `return` gets no fact in this version. | [Narrowing](#narrowing) |
| 25 | Erasure stays for this version. Refinement overloads are possible future work. | [Rationale](#rationale-alternatives-and-prior-art) |
| 26 | A family requirement at a refinement type holds only when the implementation's result matches. Value-preserving built-in operations keep the refinement. | [Family use](#family-use-at-a-refinement-type) |
| 27 | Superseded by direction 39. It rejected a call when the most specific erased match failed its check. | [Rationale](#rationale-alternatives-and-prior-art) |
| 28 | A Boolean `guard` on a narrowing test gives its fact to the following scope. | [Narrowing](#narrowing) |
| 29 | The declaration is `type Name = Base where predicate;` with a required semicolon. | [Declaration](#declaration) |
| 30 | `self` is contextual inside a predicate and is not reserved. | [Declaration](#declaration) |
| 31 | The declaring module can register conversions into a refinement from a source other than its own base. | [Validation](#runtime-validation) |
| 32 | Validation fails with `ConversionError` and a new unit variant. The error carries no name or value. | [Validation](#runtime-validation) |
| 33 | Other documents change only on acceptance. This RFC lists the amendments. | [Amendments](#amendments-on-acceptance) |
| 34 | The new `ConversionError` variant is `OutsideRefinement`. | [Validation](#runtime-validation) |
| 35 | Copies, moves, canonical `copy` and identity `into` keep a refinement. No other operation does. | [Family use](#family-use-at-a-refinement-type) |
| 36 | Rejections reuse existing codes where they fit. Two new codes are proposed. The numbers changed to R0111 and R0306 after a check against `origin/main`. | [Diagnostics](#validinvalid-examples-and-diagnostics) |
| 37 | The glossary gains four entries. The relation is named refinement admission. | [Admission](#admission) |
| 38 | Named constants are outside this proposal. One-step validation from another integer base is deferred. | [Open questions](#opendeferred-questions) |
| 39 | A refinement argument matches its base through the permitted relations of RFC 0004 and RFC 0009. No erased key or separate check exists. | [Identity](#overload-and-conversion-identity) |
| 40 | A fact applies inside an arrow function written in its scope. | [Narrowing](#narrowing) |
| 41 | This RFC keeps the term refinement type. RFC 0005 changes its wording on acceptance. | [Feature interactions](#feature-interactions) |
| 42 | The interview table is the source record. The coverage map has one row for it. | [Interview decisions](#interview-decisions) |
| 43 | The style criterion uses scripted checks and a manual read. The ASD-STE100 vocabulary audit is recorded as not performed. | [Readiness record](#readiness-record) |
| 44 | A `match` types a refinement scrutinee as its base. Direction 47 supersedes its coverage rule. | [Admission](#admission) |
| 45 | Ranking of implementations ignores refinements. A requirement filter treats a refinement as its base at admission positions. | [Identity](#overload-and-conversion-identity), [Family use](#family-use-at-a-refinement-type) |
| 46 | A sibling branch or operand gives a literal the underlying base only. A declared slot gives the refinement. | [Literals](#literals) |
| 47 | `match` coverage on a refinement uses its value set. | [Admission](#admission) |
| 48 | The readability criterion is met with the ASD-STE100 vocabulary audit recorded as unverified. | [Readiness record](#readiness-record) |
| 49 | The filter rule covers conversion sources. A suffix on a literal or a bound names the underlying base. The property predicates treat a refinement as its base. | [Family use](#family-use-at-a-refinement-type), [Literals](#literals), [Declaration](#declaration) |
| 50 | The pull request for this RFC carries the list of directions. The owner's approval of it is the durable confirmation. | [Interview decisions](#interview-decisions) |
| 51 | The RFC stays Draft until a reviewer other than the drafting agent reads it against RFCs 0004 and 0005. | [Readiness record](#readiness-record) |

### Human decisions and amendments

| Date / actor | Kind and scope of change | Reviewed revision or snapshot | Decision link / rationale |
| --- | --- | --- | --- |
| 2026-12-23, drafting agent | Drafted this RFC from the interview decisions. Added proposed details where the interview left a rule open. | Not yet reviewed. | The owner requested this RFC. The request did not accept its rules. |
| 2026-12-23, drafting agent | Added the rejection of refinements in implementation substitutions and in user conversion sources. Replaced case P11 and added P24 through P26. | Not yet reviewed. | The owner confirmed direction 17 in the same interview. |
| 2026-12-23, drafting agent | Recorded directions 18 through 26. Added family use at a refinement type, conjunction narrowing and cases P27 through P31. Extended the family-use rule to parameters, which the interview did not cover. | Not yet reviewed. | The owner confirmed directions 18 through 26 in the same interview. The parameter extension is listed as an open question. |
| 2026-12-23, drafting agent | Recorded directions 27 and 28. Added guard narrowing and cases P32 and P33. Removed the two matching open questions. | Not yet reviewed. | The owner confirmed directions 27 and 28 in the same interview. The parameter condition of direction 27 was presented with the no-fallback question. |
| 2026-12-23, drafting agent | Recorded directions 29 through 32. Fixed the declaration grammar. Replaced `RefinementError` with a `ConversionError` variant. Permitted user conversions into a refinement from other sources. Added cases P34 through P36. | Not yet reviewed. | The owner confirmed directions 29 through 32 in the same interview. Directions 31 and 32 amend directions 11 and 12. |
| 2026-12-23, drafting agent | Recorded directions 33 through 38. Added the amendment list, the diagnostics mapping and the list of exempt operations. Cleared the blocker list. | Not yet reviewed. | The owner confirmed directions 33 through 38 in the same interview. |
| 2026-12-23, drafting agent | Ran the readiness checklist. Corrected example syntax and three statements of fact. Recorded findings F1 through F3. | Working-tree draft, no commit. | The owner requested the review. The RFC stays Draft. |
| 2026-12-23, drafting agent | Recorded directions 39 through 43. Replaced the erased-key rule with the matching relation of RFC 0004. Added arrow-function facts and cases P37 and P38. Ran the readiness checklist again and recorded finding F4. | Working-tree draft, no commit. | The owner confirmed directions 39 through 43. Direction 39 supersedes direction 27. The RFC stays Draft. |
| 2026-12-23, drafting agent | Recorded direction 44. Added the match rule and case P39. Closed finding F4 in the readiness record. | Working-tree draft, no commit. | The owner confirmed direction 44. The RFC stays Draft. |
| 2026-12-23, drafting agent | Read more of RFCs 0003 through 0009. Corrected the matching and family-use rules under finding F5. Added tuple, fresh-literal, layout and copy-classification statements. Rewrote passive prose. Named the joint review set. Ran the readiness checklist a third time. | The commit that first contains this row, on branch `docs/rfc-0012-refinement-types`. | The owner requested the read, the style pass and the commit. Findings F5 and F6 await the owner. The RFC stays Draft. |
| 2026-12-23, drafting agent | Recorded directions 45 and 46. Added the literal context rule and case P40. Closed findings F5 and F6 in the readiness record. | The commit that first contains this row. | The owner confirmed directions 45 and 46. The RFC stays Draft. |
| 2026-12-23, drafting agent | Read the remaining reference rules of RFCs 0003 through 0009, with the gaps in the reading record. Added four clarifying statements. Recorded note F7 on the premise of direction 44. | The commit that first contains this row. | The owner requested the read. The RFC stays Draft. |
| 2026-12-23, drafting agent | Recorded direction 47. Changed `match` coverage to the value set and replaced case P39. | The commit that first contains this row. | The owner confirmed direction 47 after note F7. It supersedes the coverage part of direction 44. The RFC stays Draft. |
| 2026-12-23, drafting agent | Recorded directions 48 through 51. Merged `origin/main` at `f72e36295d`. Updated the readiness record and the joint review set. | The commit that first contains this row. | The owner confirmed directions 48 through 51 and requested a draft pull request. The RFC stays Draft. |
