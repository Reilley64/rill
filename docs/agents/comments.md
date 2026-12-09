# Comments in Rust and Rill code

Policy for `//` and `/* */` comments in every tracked Rust source (`.rs`) in the repository and in every Rill source under `stdlib/` (`stdlib/**/*.rill`). [Rill sources](#rill-sources) lists what is in scope and what is not. A comment cannot be checked; a test, a type or a diagnostic can. Agents copy what they read, so a comment that excuses a workaround breeds more workarounds.

## Policy

Write no new comment unless it is one of these four forms. The list is closed: a comment that fits no form goes, however true or useful it reads.

1. A license header.
2. A doc comment (`///`, `//!`) on a public API contract: what a caller may rely on. A doc comment on a private item, or one that narrates the implementation, is not a contract. Nor is one where no other crate can call the item: in a file under `tests/`, `benches/` or `examples/`, or in a crate with no `src/lib.rs`.
3. `// SAFETY:` on an `unsafe` block or `unsafe impl`, stating why the invariants hold.
4. A comment that is only a path to an RFC or ADR in this repository. The whole comment is the path: a `docs/rfcs/...` path or a `docs/adr/...` path.

No comment names a bead id, in any source file this policy covers (every tracked `.rs`; `stdlib/**/*.rill`). Code never links to beads. Commit messages and bead comments may still name beads: they are not code. The bead names the site instead (file, function or test, and what the line marked).

Nothing else is kept. In particular these are not forms 1 to 4 and go:

- A note on behavior forced by a dependency, platform or protocol.
- A lint suppression's justification written as a comment. A `reason` argument on the attribute is not a comment; see [Lint reasons](#lint-reasons).
- A `TODO`, `FIXME` or `NOTE`, a banner, narration, and commented-out code.
- A link with prose around it.
- A bead id, alone or with prose.

## Rill sources

`stdlib/**/*.rill` is executable source that agents copy from, so the policy's forms apply to its `//` and `/* */` comments. Rill comments are lexed as `crates/compiler/src/lexer.rs` lexes them: a line comment runs to the end of the line, and a block comment nests. A `//` inside a string, character, raw string or template text is not a comment.

Two of the four forms exist for Rill: form 1, a license header at the top of the file, and form 4, a comment that is only a link. Rill has no doc-comment or SAFETY form (forms 2 and 3), so `///` and `//!` are plain comments there and go.

Outside the policy, by path:

- `prototypes/**/*.rill`: design examples for readers.
- `.rill` test fixtures: `crates/compiler-tests/tests/**`, `tests/**`.
- Rill quoted inside a Rust string, including a Rust test.
- Workflow YAML (`.github/workflows/*.yml`): [.github/AGENTS.md](../../.github/AGENTS.md) governs its comments, and nothing lints them.

`tools/check_comments.py` reads `stdlib/**/*.rill` in `--tree` and diff mode. A narration comment in a `stdlib/` file fails; a comment that is only an RFC or ADR path passes; a comment that names a bead id fails; a comment in any path above is not read.

## Lint reasons

A concise `reason = "..."` argument on a narrow `#[expect(..)]` or `#[allow(..)]` attribute is attribute metadata, not a comment, and the closed list does not apply to it. The chief of staff ruled so as D5 in the comment of 2026-12-01 19:33 on `ri-qlh.18`, after the review on `ri-qlh.18.16`, and the strings that ruling approved stay.

- Narrow: the attribute sits on the smallest item or statement the lint fires on.
- Concise: one clause saying why that lint is silenced there. A `reason` may not carry unrelated prose: no history, no TODO, no explanation of a workaround, no link with prose around it.
- A free-form `//` or `/* */` justification beside a suppression is not allowed, with or without a `reason`.
- Doc text goes in `///` or `//!` on a public contract. `#[doc = "..."]` is refused whatever it says; `#[doc(hidden)]` carries no prose and passes. `tools/check_comments.py` enforces this.

The check cannot judge whether a `reason` is concise or related; the reviewer does.

## Instead of a comment

- A workaround: fix the root cause, then delete the workaround.
- A rule or invariant: write a test or a type that enforces it.
- A decision: record it in an RFC or ADR and link it with form 4, or record it on a bead that names the site.

Code that needs a comment to excuse it is a defect, not a documented limitation. Fix the code.

## Reviewing

`mise run check:comments` decides form, not substance. A reviewer makes these three checks on every diff that touches a comment:

1. A surviving doc comment is a contract a caller can rely on, not narration on a `pub` item. The check reads `pub` and cannot tell whether a caller outside the crate sees the item, so ask of each doc comment: what may a caller rely on? Refuse one that describes how the item is built, which test calls it or how a future edit is caught.
2. A comment that names a bead is a finding; the bead names the site instead.
3. A bead that records an unresolved behavior gap stays open until its root cause is fixed through that bead. Moving a workaround's prose to a bead is not a fix, and re-running a test that pins `Incomplete` does not close it. Refuse a change that reports the gap as resolved because its comment became a bead.
