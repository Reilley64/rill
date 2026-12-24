from contextlib import redirect_stderr, redirect_stdout
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
from types import SimpleNamespace
import tempfile
import unittest
from unittest.mock import patch

import yaml

import check_comments
import doctor
from check_docs import anchors, check


def git(root, *args):
    subprocess.run(["git", "-C", str(root), *args], check=True, capture_output=True)


def workflow_file(name):
    return yaml.load((doctor.ROOT / ".github/workflows" / name).read_text(), Loader=yaml.BaseLoader)


def matrix_entries(name, event):
    workflow = workflow_file("macos.yml" if event == "labeled" else name)
    matrix = workflow["jobs"][name.removesuffix(".yml")]["strategy"]["matrix"]
    if "include" in matrix:
        return matrix["include"]
    return [{"os": system} for system in matrix["os"]]


class GhExprError(Exception):
    pass


def _gh_tokenize(source):
    tokens, i = [], 0
    while i < len(source):
        char = source[i]
        if char.isspace():
            i += 1
        elif char == "'":
            end = source.index("'", i + 1)
            tokens.append(("str", source[i + 1:end]))
            i = end + 1
        elif char.isdigit():
            j = i
            while j < len(source) and (source[j].isdigit() or source[j] == "."):
                j += 1
            tokens.append(("num", float(source[i:j])))
            i = j
        elif source.startswith(("&&", "||", "==", "!="), i):
            tokens.append(("op", source[i:i + 2]))
            i += 2
        elif char in "()":
            tokens.append(("op", char))
            i += 1
        elif char in ">!":
            tokens.append(("op", char))
            i += 1
        elif char.isalpha() or char == "_":
            j = i
            while j < len(source) and (source[j].isalnum() or source[j] in "_."):
                j += 1
            tokens.append(("name", source[i:j]))
            i = j
        else:
            raise GhExprError(f"character {char!r} at offset {i}")
    tokens.append(("end", None))
    return tokens


def _gh_truthy(value):
    return value is not None and value is not False and value != ""


def _gh_number(value):
    if value is None:
        return 0.0
    if isinstance(value, bool):
        return 1.0 if value else 0.0
    if isinstance(value, (int, float)):
        return float(value)
    if isinstance(value, str):
        if value == "":
            return 0.0
        try:
            number = json.loads(value)
        except ValueError:
            return float("nan")
        if isinstance(number, bool) or not isinstance(number, (int, float)):
            return float("nan")
        return float(number)
    return float("nan")


class _GhEvaluator:

    def __init__(self, tokens, context):
        self.tokens = tokens
        self.pos = 0
        self.context = context

    def peek(self):
        return self.tokens[self.pos]

    def take(self):
        token = self.tokens[self.pos]
        self.pos += 1
        return token

    def expect(self, kind, value=None):
        token = self.take()
        if token != (kind, value) and (value is not None or token[0] != kind):
            raise GhExprError(f"expected {kind} {value}, found {token}")
        return token

    def parse(self):
        value = self.parse_or()
        self.expect("end")
        return value

    def parse_or(self):
        value = self.parse_and()
        while self.peek() == ("op", "||"):
            self.take()
            right = self.parse_and()
            value = right if not _gh_truthy(value) else value
        return value

    def parse_and(self):
        value = self.parse_comparison()
        while self.peek() == ("op", "&&"):
            self.take()
            right = self.parse_comparison()
            value = right if _gh_truthy(value) else value
        return value

    def parse_comparison(self):
        value = self.parse_primary()
        kind, token = self.peek()
        if kind == "op" and token in ("==", "!=", ">"):
            self.take()
            other = self.parse_primary()
            if token in ("==", "!="):
                if isinstance(value, str) and isinstance(other, str):
                    equal = value.casefold() == other.casefold()
                else:
                    equal = value == other
                return equal if token == "==" else not equal
            left, right = _gh_number(value), _gh_number(other)
            if left != left or right != right:
                return False
            return left > right
        return value

    def parse_primary(self):
        kind, token = self.take()
        if kind == "op" and token == "!":
            return not _gh_truthy(self.parse_primary())
        if kind == "op" and token == "(":
            value = self.parse_or()
            self.expect("op", ")")
            return value
        if kind in ("str", "num"):
            return token
        if kind == "name":
            node = self.context
            for part in token.split("."):
                if not isinstance(node, dict) or part not in node:
                    return None
                node = node[part]
            return node
        raise GhExprError(f"unexpected {kind} {token}")


def eval_gh_expression(expression, context):
    match = re.fullmatch(r"\s*\$\{\{(.*)\}\}\s*", expression, re.S)
    if match:
        expression = match.group(1)
    return _GhEvaluator(_gh_tokenize(expression), context).parse()


MACOS_VM_FALLBACK = ("matrix.os == 'macos-15' && github.run_attempt > 1 && "
                     "vars.MACOS_ARM64_FALLBACK == 'local' && "
                     "github.event.pull_request.head.repo.full_name == github.repository")

UPLOAD_STEPS = ("Package: Archive the staged prefix", "Publish: Upload the staged prefix")


def suite_steps(workflow, job, conditional=(), root=doctor.ROOT):
    """Expand the shared composite at its call site, preserving the caller's scope gate.

    A composite step takes the caller's gate and no condition of its own, except a step named in `conditional`,
    whose own condition joins the gate; any other step with a condition is refused."""
    steps = []
    for step in workflow["jobs"][job]["steps"]:
        if step.get("uses") != f"./.github/actions/{job}":
            steps.append(step)
            continue
        action = yaml.load((root / step["uses"] / "action.yml").read_text(), Loader=yaml.BaseLoader)
        for child in action["runs"]["steps"]:
            gate = step["if"]
            if "if" in child:
                if child["name"] not in conditional:
                    raise ValueError(f"{step['uses']}: step {child['name']!r} has a condition of its own")
                gate += " && " + child["if"]
            steps.append(child | {"if": gate})
    return steps


class SuiteStepsTests(unittest.TestCase):
    CALLER = {"jobs": {"suite": {"steps": [{"uses": "./.github/actions/suite", "if": "gate"}]}}}

    def expand(self, *children, **kwargs):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / ".github/actions/suite").mkdir(parents=True)
            (root / ".github/actions/suite/action.yml").write_text(
                yaml.dump({"runs": {"using": "composite", "steps": list(children)}}))
            return suite_steps(self.CALLER, "suite", root=root, **kwargs)

    def test_a_composite_step_with_its_own_condition_is_refused(self):
        with self.assertRaisesRegex(ValueError, "Stray: Skip on pull requests"):
            self.expand({"name": "Test: Run", "run": "true"},
                        {"name": "Stray: Skip on pull requests", "if": "github.event_name == 'push'", "run": "true"})

    def test_a_composite_step_with_a_named_condition_keeps_it_under_the_callers_gate(self):
        steps = self.expand({"name": "Test: Run", "run": "true"},
                            {"name": "Publish: Upload", "if": "other", "run": "true"},
                            conditional=("Publish: Upload",))
        self.assertEqual([step["if"] for step in steps], ["gate", "gate && other"])

    def test_an_unconditional_composite_step_takes_the_callers_gate(self):
        [step] = self.expand({"name": "Test: Run", "run": "true"})
        self.assertEqual(step["if"], "gate")


class DocumentationTests(unittest.TestCase):
    def test_real_destinations_and_code_examples(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "guide.md").write_text('# A title\n\n<a id="old-title"></a>\n## Repeat\n## Repeat\n')
            (root / "README.md").write_text(
                '[`guide`](guide.md#a-title)\n[old](guide.md#old-title)\n'
                '[repeat](guide.md#repeat-1)\n[ref]: guide.md#a-title\n'
                '`[example](not-a-file.md)`\n```md\n[fenced](also-absent.md)\n```\n'
            )
            count, errors = check(root)
            self.assertEqual(count, 4)
            self.assertEqual(errors, [])

    def test_broken_destinations_are_reported(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "README.md").write_text('# Title\n[missing](absent.md)\n[anchor](#absent)\n')
            _, errors = check(root)
            self.assertEqual(len(errors), 2)
            self.assertIn("missing path", errors[0])
            self.assertIn("missing anchor", errors[1])

    def test_checkout_scans_the_commit_not_ignored_directories(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "repo"
            root.mkdir()
            git(root, "init", "-q")
            git(root, "config", "user.email", "test@example.com")
            git(root, "config", "user.name", "Test")
            (root / ".gitignore").write_text("/worktrees/\n")
            (root / "README.md").write_text("[guide](docs/guide.md#guide)\n[old](old.md)\n")
            (root / "old.md").write_text("# Old\n")
            (root / "docs").mkdir()
            (root / "docs/guide.md").write_text("# Guide\n[home](../README.md)\n")
            (root / "worktrees/other").mkdir(parents=True)
            (root / "worktrees/other/README.md").write_text("[bad](absent.md)\n")
            git(root, "add", ".gitignore", "README.md", "old.md", "docs")
            git(root, "commit", "-qm", "docs")
            export = Path(directory) / "export"
            export.mkdir()
            archive = subprocess.run(["git", "-C", str(root), "archive", "HEAD"],
                                     check=True, capture_output=True).stdout
            subprocess.run(["tar", "-x", "-C", str(export)], input=archive, check=True)
            self.assertEqual(check(export), (3, []))
            self.assertEqual(check(root), (3, []))

            (root / "draft.md").write_text("[bad](absent.md)\n")
            count, errors = check(root)
            self.assertEqual(count, 4)
            self.assertEqual(len(errors), 1)
            self.assertIn("draft.md:1: missing path", errors[0])

            (root / "old.md").unlink()
            count, errors = check(root)
            self.assertEqual(count, 4)
            self.assertEqual(len(errors), 2)
            self.assertIn("README.md:2: missing path: old.md", errors[0])

    def test_headings_in_nested_fences_are_not_anchors(self):
        self.assertEqual(anchors('````md\n```\n# Not an anchor\n```\n````\n# Actual\n'), {"actual"})


class CommentCheckSourceTests(unittest.TestCase):
    def refused(self, source, **kwargs):
        return [text for _, text in check_comments.check_source(source, **kwargs)]

    def test_plain_comments_are_refused_in_every_position(self):
        source = "// a note\nfn f() {} // trailing\n/* block */\n/*\n multi\n*/\n//// banner\n// TODO: later\n// let x = 1;\n"
        self.assertEqual(len(self.refused(source)), 7)
        self.assertEqual(check_comments.check_source("fn f() {}\n// note\n"), [(2, "// note")])

    def test_each_keep_list_form_passes(self):
        forms = {
            "line license header": "// SPDX-License-Identifier: MIT\n// Copyright 2026 Rill\nfn f() {}\n",
            "block license header": "/* Licensed under the MIT license. */\nfn f() {}\n",
            "doc on a public item": "/// Adds one.\n#[inline]\npub fn f() {}\n",
            "block doc on a public item": "/** Adds one. */\npub struct S;\n",
            "doc on an enum variant": "pub enum E {\n    /// The first.\n    A,\n}\n",
            "doc on a trait member": "pub trait T {\n    /// Runs.\n    fn run(&self);\n}\n",
            "inner doc on a public module": "//! The crate.\npub fn f() {}\n",
            "SAFETY on an unsafe block": "fn f() {\n    // SAFETY: the pointer is live.\n    unsafe { g() };\n}\n",
            "SAFETY on a let": "fn f() {\n    // SAFETY: held.\n    let x = unsafe { g() };\n}\n",
            "multi-line SAFETY on an unsafe impl": "// SAFETY: the cell is\n// only read here.\nunsafe impl Send for S {}\n",
            "RFC link": "// docs/rfcs/0007-ownership-borrowing-mutation-and-cleanup.md\nfn f() {}\n",
            "RFC link with anchor": "// docs/rfcs/0007-ownership.md#cleanup\nfn f() {}\n",
            "ADR link": "fn f() {} // docs/adr/0001-record.md\n",
        }
        for name, source in forms.items():
            with self.subTest(form=name):
                self.assertEqual(self.refused(source, inner_public=True), [])

    def test_lookalikes_are_refused(self):
        cases = {
            "doc on a private item": "/// Adds one.\nfn f() {}\n",
            "doc on a crate-visible item": "/// Adds one.\npub(crate) fn f() {}\n",
            "doc on a private field": "pub struct S {\n    /// The count.\n    n: u32,\n}\n",
            "inner doc on a private module": "//! The module.\nfn f() {}\n",
            "SAFETY off an unsafe block": "// SAFETY: fine.\nfn f() {}\n",
            "SAFETY on an unsafe fn": "// SAFETY: fine.\nunsafe fn f() {}\n",
            "license comment after code": "fn f() {}\n// License: MIT\n",
            "bead link with prose": "// see ri-qlh.18.6 for why\nfn f() {}\n",
            "RFC link with prose": "// docs/rfcs/0007-ownership.md says so\nfn f() {}\n",
            "bead id followed by prose": "// ri-qlh is why\nfn f() {}\n",
            "bead link": "fn f() {}\n// ri-qlh.18.6\n",
        }
        for name, source in cases.items():
            with self.subTest(case=name):
                self.assertTrue(self.refused(source), source)

    def test_a_doc_comment_is_not_a_contract_where_no_other_crate_can_call_the_item(self):
        self.assertEqual(self.refused("/// Adds one.\npub fn f() {}\n", api=False), ["/// Adds one."])
        self.assertEqual(self.refused("//! The crate.\npub fn f() {}\n", inner_public=True, api=False), ["//! The crate."])
        self.assertEqual(self.refused("// SAFETY: held.\nunsafe impl Send for S {}\n// docs/adr/0001-record.md\n", api=False), [])

    def test_a_license_is_a_header_that_begins_with_a_license_marker(self):
        for source in [
            "// This workaround has no license to exist, TODO.\nfn f() {}\n",
            "// A copyright note about why this is here.\nfn f() {}\n",
            "/* Not a licence header, only a note about SPDX. */\nfn f() {}\n",
        ]:
            with self.subTest(source=source):
                self.assertTrue(self.refused(source), source)
        for source in [
            "// SPDX-License-Identifier: MIT\nfn f() {}\n",
            "// Copyright 2026 Rill\n// All rights reserved.\nfn f() {}\n",
            "/* Licensed under the MIT license. */\nfn f() {}\n",
        ]:
            with self.subTest(source=source):
                self.assertEqual(self.refused(source), [], source)

    def test_a_comment_naming_a_bead_is_refused_in_every_position(self):
        for word in ["ri-qlh", "ri-ink", "ri-33m", "ri-de4wl", "ri-qlh.18.6", "ri-qlh.12", "ci-uaa1", "ri-e9t8", "ri-j60.3"]:
            for name, source in {
                "line": f"fn f() {{}}\n// {word}\n",
                "trailing": f"fn f() {{}} // {word}\n",
                "block": f"/* {word} */\nfn f() {{}}\n",
                "doc line": f"/// The exact {word} retaining call.\npub fn f() {{}}\n",
                "inner doc": f"//! The crate, {word}.\npub fn f() {{}}\n",
                "SAFETY": f"fn f() {{\n    // SAFETY: held, {word}.\n    unsafe {{ g() }};\n}}\n",
                "license": f"// Copyright 2026 Rill, {word}\nfn f() {{}}\n",
            }.items():
                with self.subTest(word=word, position=name):
                    self.assertTrue(self.refused(source, inner_public=True), source)

    def test_a_bead_id_outside_a_comment_or_inside_a_document_path_is_not_refused(self):
        for name, source in {
            "string literal": 'fn f() -> &\'static str {\n    "ri-qlh.12"\n}\n',
            "raw string literal": 'fn f() {\n    let s = r#"// ri-33m"#;\n}\n',
            "RFC path": "// docs/rfcs/0003-ci-foo-bar.md\nfn f() {}\n",
            "ADR path with anchor": "// docs/adr/0001-ri-abc4.md#ri-abc4\nfn f() {}\n",
            "lookalike word": "/// A semi-colon, the pri-vate name.\npub fn f() {}\n",
        }.items():
            with self.subTest(case=name):
                self.assertEqual(self.refused(source), [], source)

    def test_a_safety_group_keeps_only_its_justification(self):
        refused = {
            "TODO after SAFETY": "fn f() {\n    // SAFETY: held.\n    // TODO: remove this.\n    unsafe { g() };\n}\n",
            "NOTE after SAFETY": "fn f() {\n    // SAFETY: held.\n    // NOTE: the buffer is reused.\n    unsafe { g() };\n}\n",
            "unsafe after a statement": "fn f() {\n    // SAFETY: held.\n    h(); unsafe { g() };\n}\n",
            "unsafe attribute": "// SAFETY: held.\n#[unsafe(no_mangle)]\nfn f() {}\n",
        }
        for name, source in refused.items():
            with self.subTest(case=name):
                self.assertTrue(self.refused(source), source)
        kept = "fn f() {\n    // SAFETY: the buffer outlives\n    // this call, and no other thread reads it.\n    unsafe { g() };\n}\n"
        self.assertEqual(self.refused(kept), [])

    def test_an_inner_doc_passes_only_on_a_public_module(self):
        refused = {
            "private nested module": "//! The file.\nmod inner {\n    //! Private.\n}\n",
            "function body": "//! The file.\nfn f() {\n    //! Inside.\n}\n",
            "test module": "//! The file.\n#[cfg(test)]\nmod tests {\n    //! Tests.\n}\n",
        }
        for name, source in refused.items():
            with self.subTest(case=name):
                self.assertEqual(len(self.refused(source, inner_public=True)), 1, source)
        public = "//! The file.\npub mod inner {\n    //! The inner.\n}\n"
        self.assertEqual(self.refused(public, inner_public=True), [])

    def test_only_a_pub_item_outside_a_function_body_has_a_contract(self):
        refused = {
            "pub (crate)": "/// Adds one.\npub (crate) fn f() {}\n",
            "pub (super)": "/// Adds one.\npub (super) struct S;\n",
            "pub item in a function body": "pub fn outer() {\n    /// Inner.\n    pub struct Hidden;\n}\n",
            "pub item in a private function body": "fn outer() {\n    /// Inner.\n    pub fn inner() {}\n}\n",
            "pub item in a nested block of a body": "pub fn outer() {\n    if true {\n        /// Inner.\n        pub fn inner() {}\n    }\n}\n",
        }
        for name, source in refused.items():
            with self.subTest(case=name):
                self.assertEqual(len(self.refused(source)), 1, source)
        kept = {
            "pub fn": "/// Adds one.\npub fn f() {}\n",
            "pub method in an impl": "impl S {\n    /// Adds one.\n    pub fn f(&self) {}\n}\n",
            "pub item in a public module": "pub mod m {\n    /// Adds one.\n    pub fn f() {}\n}\n",
        }
        for name, source in kept.items():
            with self.subTest(case=name):
                self.assertEqual(self.refused(source), [], source)

    def test_a_field_of_a_struct_variant_of_a_pub_enum_is_public(self):
        public = "pub enum E {\n    /// A box.\n    Box {\n        /// Its width.\n        width: i32,\n    },\n}\n"
        self.assertEqual(self.refused(public), [])
        private = "enum E {\n    Box {\n        /// Its width.\n        width: i32,\n    },\n}\n"
        self.assertEqual(len(self.refused(private)), 1)
        field = "pub struct S {\n    /// The count.\n    n: u32,\n}\n"
        self.assertEqual(len(self.refused(field)), 1)

    def test_comment_markers_in_literals_are_not_comments(self):
        source = (
            'fn f() -> &\'static str {\n'
            '    let a = "// not a comment";\n'
            '    let b = r#"/* nor "this" */"#;\n'
            "    let c = '/';\n"
            "    let d = '\\'';\n"
            "    let e = b\"//\";\n"
            '    let g = "esc \\" // still inside";\n'
            '    "x"\n}\n'
        )
        self.assertEqual(self.refused(source), [])

    def test_doc_text_written_as_an_attribute_is_refused(self):
        cases = {
            "outer": '#[doc = "Adds one."]\npub fn f() {}\n',
            "inner": '#![doc = "The crate."]\npub fn f() {}\n',
            "raw string": '#[doc = r#"Adds one."#]\npub fn f() {}\n',
            "spaced": '# [ doc="Adds one." ]\npub fn f() {}\n',
            "inside cfg_attr": '#[cfg_attr(all(), doc = "Adds one.")]\npub fn f() {}\n',
            "on a private item": '#[doc = "Adds one."]\nfn f() {}\n',
        }
        for name, source in cases.items():
            with self.subTest(case=name):
                self.assertEqual(len(check_comments.check_source(source, inner_public=True)), 1, source)
        self.assertEqual(check_comments.check_source('fn f() {}\n#[doc = "narration"]\nfn g() {}\n'),
                         [(2, '#[doc = "narration"]')])

    def test_doc_attributes_without_prose_pass(self):
        cases = {
            "hidden": "#[doc(hidden)]\npub fn f() {}\n",
            "hidden with other attributes": "#[inline]\n#[doc(hidden)]\npub fn f() {}\n",
            "included file": '#[doc = include_str!("../README.md")]\npub fn f() {}\n',
            "in a string literal": 'fn f() -> &\'static str {\n    "#[doc = \\"x\\"]"\n}\n',
            "a binding named doc": 'fn f() {\n    let doc = "x";\n}\n',
            "in a comment form that is kept": "// docs/adr/0001-a.md\npub fn f() {}\n",
        }
        for name, source in cases.items():
            with self.subTest(case=name):
                self.assertEqual(self.refused(source), [], source)

    def test_a_doc_attribute_is_reported_only_when_it_touches_a_changed_line(self):
        source = '#[doc = "old"]\nfn f() {}\n#[doc = "new"]\nfn g() {}\n'
        self.assertEqual(check_comments.check_source(source, changed={3}), [(3, '#[doc = "new"]')])
        self.assertEqual(check_comments.check_source(source, changed=set()), [])

    def test_block_comments_nest(self):
        self.assertEqual(len(self.refused("/* outer /* inner */ still outer */\nfn f() {}\n")), 1)
        self.assertEqual(self.refused("fn f() {}\n/* a /* b */ // c */ fn g() {}\n// docs/adr/0001-a.md\n"), ["/* a /* b */ // c */"])

    def test_only_comments_touching_changed_lines_are_reported(self):
        source = "// old\nfn f() {}\n// new\n/*\nspan\n*/\n"
        self.assertEqual(check_comments.check_source(source, changed={3}), [(3, "// new")])
        self.assertEqual(check_comments.check_source(source, changed={5}), [(4, "/*")])
        self.assertEqual(check_comments.check_source(source, changed=set()), [])


class CommentCheckRillSourceTests(unittest.TestCase):
    def refused(self, source, **kwargs):
        return [text for _, text in check_comments.check_rill_source(source, **kwargs)]

    def test_narration_in_every_comment_position_is_refused(self):
        source = "// a note\nexport function f(): void; // trailing\n/* block */\n/*\n multi\n*/\n/// not a doc form\n//! not a doc form\n"
        self.assertEqual(len(self.refused(source)), 6)
        self.assertEqual(check_comments.check_rill_source("export function f(): void;\n// note\n"), [(2, "// note")])

    def test_link_only_comments_pass(self):
        for body in ["docs/rfcs/0002-modules-and-program-loading.md#x", "docs/adr/0001-a.md"]:
            with self.subTest(body=body):
                self.assertEqual(self.refused(f"// {body}\nexport function f(): void;\n"), [])
                self.assertEqual(self.refused(f"/* {body} */\nexport function f(): void;\n"), [])

    def test_a_comment_naming_a_bead_is_refused(self):
        for body in ["ri-qlh.68", "ci-7yus", "ri-33m", "ri-de4wl"]:
            with self.subTest(body=body):
                self.assertEqual(self.refused(f"// {body}\nexport function f(): void;\n"), [f"// {body}"])
                self.assertEqual(self.refused(f"/* {body} */\nexport function f(): void;\n"), [f"/* {body} */"])
        self.assertEqual(self.refused("// Copyright 2026 Rill, ri-33m\nexport function f(): void;\n"),
                         ["// Copyright 2026 Rill, ri-33m"])
        self.assertEqual(self.refused('export const s = "// ri-33m";\n// docs/rfcs/0003-ci-foo.md\n'), [])

    def test_a_link_with_prose_around_it_is_refused(self):
        self.assertEqual(len(self.refused("// see ri-qlh.68 for why\n// ri-qlh.68 explains it\n")), 2)

    def test_a_license_header_passes_only_at_the_top_of_the_file(self):
        header = "// Copyright 2026 The Rill Authors.\n// SPDX-License-Identifier: MIT\n"
        self.assertEqual(self.refused(header + "export function f(): void;\n"), [])
        self.assertEqual(len(self.refused("export function f(): void;\n" + header)), 2)

    def test_comment_markers_inside_literals_are_not_comments(self):
        source = (
            'let a = "// not";\n'
            'let b = "quote \\" // still text";\n'
            'let c = r#"/* not "# ;\n'
            "let d = '/';\n"
            'let e = `// text ${value} /* text`;\n'
        )
        self.assertEqual(self.refused(source), [])

    def test_a_comment_inside_a_template_hole_is_a_comment(self):
        self.assertEqual(self.refused("let a = `x ${ y /* note */ } z`;\n"), ["/* note */"])
        self.assertEqual(self.refused("let a = `x ${ y // note\n} z`;\n"), ["// note"])

    def test_block_comments_nest(self):
        source = "/* outer /* inner */ still outer */\nexport function f(): void;\n"
        self.assertEqual(check_comments.check_rill_source(source), [(1, "/* outer /* inner */ still outer */")])

    def test_only_comments_on_changed_lines_are_reported(self):
        source = "// old\nexport function f(): void;\n// new\n"
        self.assertEqual(check_comments.check_rill_source(source, changed={3}), [(3, "// new")])
        self.assertEqual(check_comments.check_rill_source(source, changed=set()), [])


class CommentCheckRunTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        git(self.root, "init", "-q", "-b", "main")
        git(self.root, "config", "user.email", "test@example.com")
        git(self.root, "config", "user.name", "Test")
        self.write("crates/a/src/lib.rs", "// old comment\npub fn f() {}\n")
        git(self.root, "add", ".")
        git(self.root, "commit", "-qm", "base")
        git(self.root, "update-ref", "refs/remotes/origin/main", "HEAD")
        git(self.root, "checkout", "-qb", "work")

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def commit(self):
        git(self.root, "add", ".")
        git(self.root, "commit", "-qm", "change")

    def run_check(self, *argv, env=None):
        out, err = io.StringIO(), io.StringIO()
        with patch.dict(os.environ, env or {}), redirect_stdout(out), redirect_stderr(err):
            code = check_comments.main(list(argv), root=self.root)
        return code, out.getvalue(), err.getvalue()

    def test_a_branch_with_no_new_comment_passes_despite_old_ones(self):
        self.write("crates/a/src/lib.rs", "// old comment\npub fn f() {}\npub fn g() {}\n")
        self.commit()
        self.assertEqual(self.run_check()[0], 0)

    def test_an_added_plain_comment_fails_with_the_instruction(self):
        self.write("crates/a/src/lib.rs", "// old comment\npub fn f() {}\n// workaround\nfn g() {}\n")
        self.commit()
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("crates/a/src/lib.rs:3: // workaround", err)
        self.assertNotIn("old comment", err)
        self.assertIn("Remove the comment. If it explains a workaround, fix the root cause; "
                      "if it states a rule, write a test or a type; "
                      "if it records a decision, link the RFC or ADR.", err)

    def test_a_moved_file_keeps_its_old_comments_and_a_comment_added_in_it_fails(self):
        self.write("crates/a/src/lib.rs", "// old comment\npub fn f() {}\n")
        git(self.root, "mv", "crates/a", "crates/b")
        self.commit()
        self.assertEqual(self.run_check()[0], 0)
        self.write("crates/b/src/lib.rs", "// old comment\npub fn f() {}\n// added\n")
        self.commit()
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("crates/b/src/lib.rs:3: // added", err)
        self.assertNotIn("old comment", err)

    def test_added_keep_list_forms_pass(self):
        self.write("crates/a/src/lib.rs", "// old comment\n/// Adds.\npub fn f() {}\n// docs/rfcs/0003-ci-foo.md\nfn g() {}\n")
        self.commit()
        self.assertEqual(self.run_check()[0], 0)

    def test_an_added_bead_link_fails_and_the_tree_check_names_it(self):
        self.write("crates/a/src/lib.rs", "// old comment\npub fn f() {}\n// ri-qlh.12\nfn g() {}\n/// A doc, ri-33m.\npub fn h() {}\n")
        self.commit()
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("crates/a/src/lib.rs:3: // ri-qlh.12", err)
        self.assertIn("crates/a/src/lib.rs:5: /// A doc, ri-33m.", err)
        self.assertIn("Code never names a bead", err)
        self.write("crates/a/src/lib.rs", "pub fn f() {}\n// docs/rfcs/0003-ci-foo.md\nfn g() {}\n")
        self.commit()
        self.assertEqual(self.run_check("--tree")[0], 0)

    def test_an_uncommitted_and_an_untracked_file_are_read(self):
        self.write("crates/a/src/lib.rs", "// old comment\npub fn f() {} // edit\n")
        self.write("runtime/new.rs", "// fresh\n")
        self.write("docs/note.rs", "// outside crates, runtime and tools\n")
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("crates/a/src/lib.rs:2: // edit", err)
        self.assertIn("runtime/new.rs:1: // fresh", err)
        self.assertIn("docs/note.rs:1: // outside crates, runtime and tools", err)

    def test_a_dispatched_run_diffs_against_the_merge_base_with_origin_main(self):
        self.write("crates/a/src/lib.rs", "// old comment\npub fn f() {}\n// first\n")
        self.commit()
        self.write("crates/a/src/lib.rs", "// old comment\npub fn f() {}\n// first\n// second\n")
        self.commit()
        code, _, err = self.run_check(env={"GITHUB_BASE_REF": ""})
        self.assertEqual(code, 1)
        self.assertIn(":3: // first", err)
        self.assertIn(":4: // second", err)

    def test_a_pull_request_run_diffs_against_its_base_branch(self):
        git(self.root, "checkout", "-q", "main")
        git(self.root, "checkout", "-qb", "integration")
        self.write("crates/a/src/lib.rs", "// old comment\npub fn f() {}\n// integrated\n")
        self.commit()
        git(self.root, "update-ref", "refs/remotes/origin/integration", "HEAD")
        git(self.root, "checkout", "-qb", "feature")
        self.write("crates/a/src/lib.rs", "// old comment\npub fn f() {}\n// integrated\n// mine\n")
        self.commit()
        code, _, err = self.run_check(env={"GITHUB_BASE_REF": "integration"})
        self.assertEqual(code, 1)
        self.assertIn(":4: // mine", err)
        self.assertNotIn("integrated", err)

    def test_a_missing_base_fails_and_names_the_checkout_depth(self):
        git(self.root, "update-ref", "-d", "refs/remotes/origin/main")
        with self.assertRaises(SystemExit) as raised:
            self.run_check()
        self.assertIn("fetch-depth: 0", str(raised.exception))

    def test_an_explicit_base_overrides_origin_main(self):
        self.write("crates/a/src/lib.rs", "// old comment\npub fn f() {}\n// added\n")
        self.commit()
        self.assertEqual(self.run_check("--base", "HEAD")[0], 0)
        self.assertEqual(self.run_check("--base", "HEAD~1")[0], 1)

    def add_crate(self, name, *, library, files):
        self.write(f"crates/{name}/Cargo.toml", f'[package]\nname = "{name}"\n')
        if library:
            self.write(f"crates/{name}/src/lib.rs", "pub fn f() {}\n")
        for relative in files:
            self.write(f"crates/{name}/{relative}", "/// Not a contract.\npub fn g() {}\n")
        self.commit()

    def assert_doc_refused(self, path):
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn(f"{path}:1: /// Not a contract.", err)

    def test_a_doc_comment_in_a_tests_directory_is_refused(self):
        self.add_crate("b", library=True, files=["tests/support/mod.rs"])
        self.assert_doc_refused("crates/b/tests/support/mod.rs")

    def test_a_doc_comment_in_a_benches_directory_is_refused(self):
        self.add_crate("b", library=True, files=["benches/speed.rs"])
        self.assert_doc_refused("crates/b/benches/speed.rs")

    def test_a_doc_comment_in_an_examples_directory_is_refused(self):
        self.add_crate("b", library=True, files=["examples/demo.rs"])
        self.assert_doc_refused("crates/b/examples/demo.rs")

    def test_a_doc_comment_in_a_binary_only_crate_is_refused(self):
        self.add_crate("b", library=False, files=["src/main.rs", "src/util.rs"])
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("crates/b/src/main.rs:1: /// Not a contract.", err)
        self.assertIn("crates/b/src/util.rs:1: /// Not a contract.", err)

    def test_an_inner_doc_in_a_binary_only_crate_is_refused(self):
        self.write("crates/b/Cargo.toml", '[package]\nname = "b"\n')
        self.write("crates/b/src/main.rs", "//! The binary.\nmod util;\nfn main() {}\n")
        self.write("crates/b/src/util.rs", "//! Helpers.\npub fn f() {}\n")
        self.commit()
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("crates/b/src/main.rs:1: //! The binary.", err)
        self.assertIn("crates/b/src/util.rs:1: //! Helpers.", err)

    def test_a_doc_comment_on_a_pub_item_in_a_library_src_passes(self):
        self.add_crate("b", library=True, files=["src/api.rs"])
        self.write("crates/b/src/lib.rs", "pub mod api;\n")
        self.write("crates/b/src/api.rs", "//! The API.\n/// Adds.\npub fn g() {}\n")
        self.commit()
        self.assertEqual(self.run_check()[0], 0)

    def test_tree_mode_refuses_a_doc_comment_in_a_binary_only_crate(self):
        self.add_crate("b", library=False, files=["src/main.rs"])
        code, _, err = self.run_check("--tree")
        self.assertEqual(code, 1)
        self.assertIn("crates/b/src/main.rs:1: /// Not a contract.", err)

    def test_tree_mode_reads_every_comment(self):
        code, out, err = self.run_check("--tree")
        self.assertEqual(code, 1)
        self.assertIn("crates/a/src/lib.rs:1: // old comment", err)
        self.write("crates/a/src/lib.rs", "pub fn f() {}\n")
        code, out, _ = self.run_check("--tree")
        self.assertEqual(code, 0)
        self.assertIn("every comment", out)

    def test_tree_mode_reads_a_rust_file_outside_crates_runtime_and_tools(self):
        self.write("tests/installed/runner.rs", "//! Narration.\nfn main() {}\n")
        self.write("build.rs", "fn main() {}\n// narration\n")
        code, _, err = self.run_check("--tree")
        self.assertEqual(code, 1)
        self.assertIn("tests/installed/runner.rs:1: //! Narration.", err)
        self.assertIn("build.rs:2: // narration", err)
        self.write("tests/installed/runner.rs", "fn main() {}\n")
        self.write("build.rs", "fn main() {}\n")
        self.write("crates/a/src/lib.rs", "pub fn f() {}\n")
        code, out, _ = self.run_check("--tree")
        self.assertEqual(code, 0)
        self.assertIn("3 Rust file(s)", out)

    def test_tree_mode_reads_only_rust_and_standard_library_rill_files(self):
        self.write("crates/a/src/lib.rs", "pub fn f() {}\n")
        self.write("prototypes/a.rill", "// a note\n")
        self.write("crates/a/tests/fixtures/a.rill", "// a note\n")
        self.write("scripts/a.py", "# a note\n")
        self.write(".github/workflows/a.yml", "# a note\n")
        code, out, _ = self.run_check("--tree")
        self.assertEqual(code, 0)
        self.assertIn("1 Rust file(s) and 0 Rill file(s)", out)

    def test_tree_mode_reads_every_standard_library_rill_file(self):
        self.write("crates/a/src/lib.rs", "pub fn f() {}\n")
        self.write("stdlib/a.rill", "// narration\nexport function f(): void;\n")
        self.write("stdlib/nested/b.rill", "export function g(): void;\n// narration\n")
        self.write("stdlib/c.rill", "// docs/adr/0001-a.md\nexport function h(): void;\n")
        self.write("prototypes/a.rill", "// design example\n")
        code, _, err = self.run_check("--tree")
        self.assertEqual(code, 1)
        self.assertIn("stdlib/a.rill:1: // narration", err)
        self.assertIn("stdlib/nested/b.rill:2: // narration", err)
        self.assertNotIn("stdlib/c.rill", err)
        self.assertNotIn("prototypes", err)
        self.write("stdlib/a.rill", "export function f(): void;\n")
        self.write("stdlib/nested/b.rill", "export function g(): void;\n")
        code, out, _ = self.run_check("--tree")
        self.assertEqual(code, 0)
        self.assertIn("1 Rust file(s) and 3 Rill file(s)", out)

    def test_a_comment_added_in_a_standard_library_rill_file_fails_and_a_link_passes(self):
        self.write("stdlib/a.rill", "export function f(): void;\n// docs/adr/0001-a.md\n")
        self.write("prototypes/a.rill", "// design example\n")
        self.commit()
        self.assertEqual(self.run_check()[0], 0)
        self.write("stdlib/a.rill", "export function f(): void;\n// docs/adr/0001-a.md\n// narration\n")
        self.commit()
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("stdlib/a.rill:3: // narration", err)
        self.assertNotIn("prototypes", err)

    def test_an_untracked_standard_library_rill_file_is_read_in_diff_mode(self):
        self.write("stdlib/new.rill", "// narration\n")
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("stdlib/new.rill:1: // narration", err)

    def test_a_comment_added_in_a_rust_file_outside_the_old_directories_fails(self):
        self.write("tests/installed/runner.rs", "fn main() {}\n// added\n")
        self.commit()
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("tests/installed/runner.rs:2: // added", err)

    def test_inner_docs_are_a_contract_only_on_a_public_module(self):
        self.write("crates/a/src/lib.rs", "pub mod open;\nmod shut;\n")
        self.write("crates/a/src/open.rs", "//! The open module.\n")
        self.write("crates/a/src/shut.rs", "//! The shut module.\n")
        self.commit()
        code, _, err = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("crates/a/src/shut.rs:1", err)
        self.assertNotIn("open.rs", err)

    def test_the_repository_wires_the_check_into_check_and_ci(self):
        tasks = doctor.tomllib.loads((doctor.ROOT / "mise.toml").read_text())["tasks"]
        self.assertIn("check:comments", tasks["check"]["depends"])
        self.assertEqual(tasks["check:comments"]["run"], "python tools/check_comments.py --tree")
        self.assertIn("check:repin", tasks["check"]["depends"])
        self.assertEqual(tasks["check:repin"]["run"], "python tools/check_repin.py")
        self.assertIn("check:staged-executables", tasks["check"]["depends"])
        self.assertEqual(tasks["check:staged-executables"]["run"], "python tools/check_staged_executables.py")
        for name in ["check.yml", "native.yml"]:
            workflow = yaml.load((doctor.ROOT / ".github/workflows" / name).read_text(), Loader=yaml.BaseLoader)
            checkouts = [step for job in workflow["jobs"].values() for step in job["steps"]
                         if step.get("uses", "").startswith("actions/checkout@")]
            self.assertTrue(checkouts)
            for step in checkouts:
                with self.subTest(workflow=name):
                    self.assertEqual(step["with"]["fetch-depth"], "0")


class ToolSelectionTests(unittest.TestCase):
    def check(self, *, uv_version=None, override=None, wrong_path=False):
        config = doctor.tomllib.loads((doctor.ROOT / "mise.toml").read_text())
        tools = config["tools"]
        rust = tools["core:rust"]["version"]
        uv = tools["aqua:astral-sh/uv"]
        root = Path("/fixture/mise")
        paths = {tool: root / "bin" / tool for tool in ["rustc", "cargo", "uv"]}
        answers = {
            ("mise", "--version"): config["min_version"],
            ("mise", "where", "core:python@" + tools["core:python"]): str(root),
            ("rustc", "--version"): f"rustc {rust} (fixture)",
            ("rustup", "which", "--toolchain", rust, "rustc"): str(paths["rustc"]),
            ("rustc", "--print", "sysroot"): str(root),
            ("cargo", "--version"): f"cargo {rust} (fixture)",
            ("uv", "--version"): f"uv {uv_version or uv} (fixture)",
            **{("mise", "which", tool): str(path) for tool, path in paths.items()},
        }
        with patch.object(doctor, "capture", side_effect=lambda *args: answers[args]), \
                patch.object(doctor.platform, "system", return_value="Linux"), \
                patch.object(doctor.platform, "machine", return_value="x86_64"), \
                patch.object(doctor.platform, "python_version", return_value=tools["core:python"]), \
                patch.object(doctor.sys, "executable", str(root / "bin/python")), \
                patch.object(doctor.shutil, "which", side_effect=lambda tool: str(Path("/ambient") / tool if wrong_path else paths[tool])), \
                patch.dict(os.environ, {"RUSTC_WRAPPER": override or "", "RUSTC": "", "RUSTC_WORKSPACE_WRAPPER": ""}), \
                redirect_stdout(io.StringIO()):
            doctor.check()

    def test_selected_tools_pass(self):
        self.check()

    def test_shadowed_uv_version_fails(self):
        with self.assertRaisesRegex(ValueError, "uv .* is required"):
            self.check(uv_version="0.0.0")

    def test_matching_version_outside_selected_path_fails(self):
        with self.assertRaisesRegex(ValueError, "outside the selected mise"):
            self.check(wrong_path=True)

    def test_cargo_compiler_wrapper_fails(self):
        with self.assertRaisesRegex(ValueError, "compiler overrides"):
            self.check(override="/ambient/wrapper")


class WorkspaceTests(unittest.TestCase):
    def test_internal_dependency_direction_and_private_packages(self):
        metadata = json.loads(subprocess.check_output(
            ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
            cwd=doctor.ROOT, text=True))
        allowed = {"rill-collection": set(), "rill-error-storage": set(),
                   "rill-runtime": {"rill-collection"}, "rill-test-support": set(),
                   "compiler": {"rill-collection", "rill-error-storage", "rill-test-support"},
                   "compiler-tests": {"compiler", "rill-collection", "rill-error-storage", "rill-test-support"},
                   "ide": {"compiler"}, "lsp": {"ide"},
                   "codegen-llvm": {"compiler", "rill-test-support"},
                   "cli": {"compiler", "lsp", "codegen-llvm", "rill-test-support"}}
        packages = {package["name"]: package for package in metadata["packages"]}
        self.assertEqual(set(packages), set(allowed))
        for name, package in packages.items():
            with self.subTest(package=name):
                self.assertEqual(package["publish"], [])
                internal = {dep["name"] for dep in package["dependencies"] if dep["name"] in packages}
                self.assertLessEqual(internal, allowed[name])
                if name in {"compiler", "compiler-tests", "ide", "lsp", "rill-collection", "rill-error-storage", "rill-runtime",
                            "rill-test-support"}:
                    self.assertFalse({"inkwell", "llvm-sys"} & {dep["name"] for dep in package["dependencies"]})


class OwnershipArchiveTests(unittest.TestCase):
    """build.rs builds the first-party archive for every host, and m5 compiles on every host."""

    def test_archive_is_not_gated_to_one_host(self):
        crate = doctor.ROOT / "crates" / "compiler"
        self.assertNotIn("return;", (crate / "build.rs").read_text())
        self.assertNotIn("#![cfg(", (doctor.ROOT / "crates" / "compiler-tests" / "tests" / "m5.rs").read_text())
        self.assertNotIn("cfg(", (crate / "src" / "loader" / "installed.rs").read_text())

    def test_check_runs_the_zero_test_guard_for_m5(self):
        tasks = doctor.tomllib.loads((doctor.ROOT / "mise.toml").read_text())["tasks"]
        self.assertIn("check:m5", tasks["check"]["depends"])
        self.assertEqual(tasks["check:m5"]["run"],
                         "cargo test --locked --no-default-features -p compiler-tests --test m5 -- --list | grep -c ': test$'")


class WorkflowTests(unittest.TestCase):
    def workflows(self):
        paths = sorted((doctor.ROOT / ".github/workflows").glob("*.yml"))
        self.assertTrue(paths, "No GitHub workflows found")
        for path in paths:
            yield path.name, yaml.load(path.read_text(), Loader=yaml.BaseLoader)

    def test_workflow_job_and_step_names_have_type_prefixes(self):
        stage = r"^(Build|Test|Release|Deploy|Operations)(?: and (build|test|release|deploy|operations))?: .+"
        for name, workflow in self.workflows():
            with self.subTest(workflow=name):
                self.assertRegex(workflow["name"], stage)
                for job in workflow["jobs"].values():
                    self.assertRegex(job.get("name", ""), stage)
                    for step in job["steps"]:
                        self.assertRegex(step.get("name", ""), r"^[A-Z][A-Za-z ,]+: .+")

    def test_rust_workflows_use_explicit_ci_homes(self):
        for name, workflow in self.workflows():
            if not any("jdx/mise-action@" in step.get("uses", "")
                       for job in workflow["jobs"].values() for step in job["steps"]):
                continue
            with self.subTest(workflow=name):
                self.assertEqual(workflow.get("env", {}).get("CARGO_HOME"),
                                 "${{ github.workspace }}/target/ci/cargo")
                self.assertEqual(workflow.get("env", {}).get("RUSTUP_HOME"),
                                 "${{ github.workspace }}/target/ci/rustup")


def run_scope_script(test, script, event, *changed):
    """Run a workflow's scope step in a repository whose last commit changes the given files."""
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        git = lambda *args: subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args],
                                           cwd=root, check=True, capture_output=True)
        git("init", "-q")
        (root / "README.md").write_text("base\n")
        git("add", "-A")
        git("commit", "-q", "-m", "base")
        for file in changed:
            (root / file).parent.mkdir(parents=True, exist_ok=True)
            (root / file).write_text("changed\n")
        git("add", "-A")
        git("commit", "-q", "--allow-empty", "-m", "change")
        output = root / "output"
        env = {**os.environ, "FILTER_PATHS": str(event == "pull_request").lower(), "GITHUB_OUTPUT": str(output)}
        result = subprocess.run(["bash", "-e", "-c", script], cwd=root, capture_output=True, text=True, env=env)
        test.assertEqual(result.returncode, 0, result.stderr)
        return output.read_text().strip()


class WorkflowTriggerTests(unittest.TestCase):
    PREDICATE = "github.event.label.name == 'ci:macos'"

    def test_integration_runs_only_as_a_pr_and_main_still_runs_on_push(self):
        for name in ["check.yml", "native.yml"]:
            workflow = yaml.load((doctor.ROOT / ".github/workflows" / name).read_text(), Loader=yaml.BaseLoader)
            with self.subTest(workflow=name):
                self.assertEqual(workflow["on"]["push"], {"branches": ["main"]})
                self.assertEqual(workflow["on"]["pull_request"], {"types": ["opened", "synchronize", "reopened"]})
                job = workflow["jobs"][name.removesuffix(".yml")]
                self.assertNotIn("if", job)
                self.assertEqual(job["name"], workflow["name"] + " (${{ matrix.os }})")
                scope = next(step for step in job["steps"] if step.get("id") == "scope")
                self.assertEqual(scope["env"]["FILTER_PATHS"], "${{ github.event_name == 'pull_request' && !startsWith(github.head_ref, 'integration/') }}")
                self.assertIn("workflow_dispatch", workflow["on"])

    def test_macos_has_a_separate_label_only_workflow_and_preserves_required_names(self):
        mac = workflow_file("macos.yml")
        self.assertEqual(mac["name"], "Test: macOS verification")
        self.assertEqual(mac["on"], {"pull_request": {"types": ["labeled"]}})
        self.assertEqual(mac["permissions"], {"contents": "read"})
        self.assertEqual(set(mac["jobs"]), {"check", "native"})
        for name, job in mac["jobs"].items():
            linux = workflow_file(name + ".yml")
            self.assertEqual(job["if"], self.PREDICATE)
            self.assertEqual(job["name"], linux["name"] +
                             " (${{ " + self.PREDICATE + " && matrix.os || 'unrelated label' }})")
            self.assertEqual(mac["env"], linux["env"])
            self.assertEqual(job["runs-on"], "${{ " + MACOS_VM_FALLBACK + " && 'rill-vm-arm64' || matrix.os }}")
            shared = [s for s in linux["jobs"][name]["steps"] if s.get("uses") == f"./.github/actions/{name}"]
            self.assertEqual(len(shared), 1)
            self.assertEqual(job["steps"][-1], {k: v for k, v in shared[0].items() if k != "if"})
            if name == "native":
                self.assertEqual(shared[0]["with"], {"os": "${{ matrix.os }}", "llvm": "${{ matrix.llvm }}"})


class MacosVmFallbackTests(unittest.TestCase):

    def context(self, attempt="1", fallback=None, head="Reilley64/rill", os="macos-15", label="ci:macos"):
        context = {"github": {"run_attempt": attempt,
                              "event": {"label": {"name": label},
                                        "pull_request": {"head": {"repo": {"full_name": head}}}},
                              "repository": "Reilley64/rill"},
                   "matrix": {"os": os, "llvm": "macos-arm64"}}
        if fallback is not None:
            context["vars"] = {"MACOS_ARM64_FALLBACK": fallback}
        return context

    def display(self, name, context):
        inner = re.search(r"\$\{\{(.*)\}\}", name, re.S).group(1)
        return name.replace("${{" + inner + "}}", str(eval_gh_expression(inner, context)))

    def test_a_first_attempt_is_hosted_whatever_the_variable_says(self):
        mac = workflow_file("macos.yml")
        for name, job in mac["jobs"].items():
            with self.subTest(job=name):
                for os in ["macos-15", "macos-15-intel"]:
                    context = self.context(attempt="1", fallback="local", os=os)
                    self.assertEqual(eval_gh_expression(job["runs-on"], context), os)

    def test_a_later_attempt_is_hosted_when_the_variable_is_unset_empty_or_other(self):
        mac = workflow_file("macos.yml")
        for name, job in mac["jobs"].items():
            with self.subTest(job=name):
                for fallback in [None, "", "remote"]:
                    context = self.context(attempt="2", fallback=fallback)
                    self.assertEqual(eval_gh_expression(job["runs-on"], context), "macos-15")

    def test_a_second_attempt_with_the_variable_routes_the_arm64_rows_to_the_vm(self):
        mac = workflow_file("macos.yml")
        for name, job in mac["jobs"].items():
            with self.subTest(job=name):
                context = self.context(attempt="2", fallback="local")
                self.assertEqual(eval_gh_expression(job["runs-on"], context), "rill-vm-arm64")
                self.assertTrue(self.display(job["name"], context).endswith("(macos-15)"))

    def test_a_fork_or_missing_head_repository_never_routes_to_the_vm(self):
        mac = workflow_file("macos.yml")
        for name, job in mac["jobs"].items():
            with self.subTest(job=name):
                for head in ["someone/rill", None]:
                    context = self.context(attempt="2", fallback="local", head=head)
                    self.assertEqual(eval_gh_expression(job["runs-on"], context), "macos-15")

    def test_the_intel_rows_never_route_to_the_vm(self):
        mac = workflow_file("macos.yml")
        for name, job in mac["jobs"].items():
            with self.subTest(job=name):
                context = self.context(attempt="2", fallback="local", os="macos-15-intel")
                self.assertEqual(eval_gh_expression(job["runs-on"], context), "macos-15-intel")

    def test_the_removed_label_skips_both_jobs(self):
        mac = workflow_file("macos.yml")
        for name, job in mac["jobs"].items():
            with self.subTest(job=name):
                self.assertIs(eval_gh_expression(job["if"], self.context(label="ci:macos-local")), False)

    def test_the_check_names_are_main_s(self):
        mac = workflow_file("macos.yml")
        self.assertEqual(mac["jobs"]["check"]["name"],
                         "Test: Scaffold checks (${{ github.event.label.name == 'ci:macos' && matrix.os || 'unrelated label' }})")
        self.assertEqual(mac["jobs"]["native"]["name"],
                         "Test: Native acceptance (${{ github.event.label.name == 'ci:macos' && matrix.os || 'unrelated label' }})")

    def test_the_fetch_step_runs_only_under_the_fallback_and_the_cache_step_only_outside_it(self):
        mac = workflow_file("macos.yml")
        for name, job in mac["jobs"].items():
            with self.subTest(job=name):
                gated = {step["name"]: step for step in job["steps"] if "if" in step}
                self.assertEqual(set(gated), {"Setup: Restore the Cargo build cache",
                                              "Setup: Fetch the locked Cargo dependencies"})
                fetch = gated["Setup: Fetch the locked Cargo dependencies"]
                self.assertEqual(fetch["if"], MACOS_VM_FALLBACK)
                self.assertEqual(fetch["run"], "mise exec -- cargo fetch --locked")
                cache = gated["Setup: Restore the Cargo build cache"]
                self.assertEqual(cache["if"], "${{ !(" + MACOS_VM_FALLBACK + ") }}")
                for attempt, fallback, expected in [("1", "local", (False, True)),
                                                    ("2", "local", (True, False)),
                                                    ("2", None, (False, True))]:
                    context = self.context(attempt=attempt, fallback=fallback)
                    self.assertIs(eval_gh_expression(fetch["if"], context), expected[0])
                    self.assertIs(eval_gh_expression(cache["if"], context), expected[1])
                names = [step["name"] for step in job["steps"]]
                self.assertLess(names.index(fetch["name"]), names.index("Test: Native acceptance" if name == "native"
                                                                        else "Test: Scaffold checks"))


class PullRequestTitleWorkflowTests(unittest.TestCase):
    NAME = "Test: Pull request title"

    def workflow(self):
        return workflow_file("pr-title.yml")

    def test_a_title_edit_reruns_the_check_without_the_scaffold_suite(self):
        workflow = self.workflow()
        self.assertEqual(workflow["on"], {"pull_request": {"types": ["opened", "edited", "reopened", "synchronize"]}})
        self.assertEqual(workflow["permissions"], {"contents": "read"})
        self.assertEqual(len(workflow["jobs"]), 1)
        job = next(iter(workflow["jobs"].values()))
        self.assertNotIn("strategy", job)
        self.assertNotIn("if", job)
        self.assertLessEqual(int(job["timeout-minutes"]), 5)

    def test_the_job_name_is_the_required_status_context(self):
        workflow = self.workflow()
        self.assertEqual(workflow["name"], self.NAME)
        self.assertEqual(next(iter(workflow["jobs"].values()))["name"], self.NAME)

    def test_the_title_reaches_the_tool_only_through_the_environment(self):
        job = next(iter(self.workflow()["jobs"].values()))
        checks = [step for step in job["steps"] if "tools/check_pr_title.py" in step.get("run", "")]
        self.assertEqual(len(checks), 1)
        self.assertEqual(checks[0]["env"], {"TITLE": "${{ github.event.pull_request.title }}"})
        for step in job["steps"]:
            self.assertNotIn("${{", step.get("run", ""), step["name"])

    def test_the_accepted_types_in_the_guide_are_the_tools_types(self):
        import check_pr_title
        guide = (doctor.ROOT / ".github/AGENTS.md").read_text()
        section = guide.split("## Pull request titles", 1)[1].split("\n## ", 1)[0]
        listed = re.search(r"^Accepted types: (.+)\.$", section, re.M)
        self.assertIsNotNone(listed, "The guide has no 'Accepted types:' line")
        self.assertEqual(re.findall(r"`([a-z]+)`", listed.group(1)), list(check_pr_title.TYPES))


class WorkflowMatrixTests(unittest.TestCase):
    def test_only_a_label_request_selects_both_macos_profiles_instead_of_linux(self):
        for name in ["check.yml", "native.yml"]:
            with self.subTest(workflow=name):
                for event in ["pull_request", "push", "workflow_dispatch"]:
                    self.assertEqual([entry["os"] for entry in matrix_entries(name, event)], ["ubuntu-24.04", "ubuntu-24.04-arm"])
                self.assertEqual([entry["os"] for entry in matrix_entries(name, "labeled")], ["macos-15", "macos-15-intel"])

    def test_every_native_entry_names_its_llvm_archive(self):
        for event in ["pull_request", "push", "workflow_dispatch", "labeled"]:
            with self.subTest(event=event):
                for entry in matrix_entries("native.yml", event):
                    self.assertTrue(entry.get("llvm"), f"{entry['os']} has no llvm value for matrix.llvm")


class ConcurrencyTests(unittest.TestCase):
    def test_a_newer_push_to_a_pull_request_cancels_its_run_and_nothing_else_is_cancelled(self):
        for name in ["check.yml", "native.yml"]:
            workflow = yaml.load((doctor.ROOT / ".github/workflows" / name).read_text(), Loader=yaml.BaseLoader)
            with self.subTest(workflow=name):
                concurrency = workflow["concurrency"]
                self.assertEqual(concurrency["cancel-in-progress"], "${{ github.event_name == 'pull_request' }}")
                group = concurrency["group"]
                self.assertIn("github.workflow", group)
                self.assertIn("github.event_name == 'pull_request'", group)
                self.assertIn("github.event.pull_request.number", group)
                self.assertIn("github.run_id", group)

    def test_a_run_that_is_not_a_pull_request_run_has_a_group_of_its_own(self):
        for name in ["check.yml", "native.yml"]:
            workflow = yaml.load((doctor.ROOT / ".github/workflows" / name).read_text(), Loader=yaml.BaseLoader)
            with self.subTest(workflow=name):
                group = workflow["concurrency"]["group"]
                condition, _, alternative = group.rpartition(" && ")[2].partition(" || ")
                self.assertTrue(condition.startswith("format('pr-{0}', github.event.pull_request.number)"), group)
                self.assertEqual(alternative.rstrip(" }"), "format('run-{0}', github.run_id)")

    def test_the_two_workflows_never_share_a_group(self):
        groups = [yaml.load((doctor.ROOT / ".github/workflows" / name).read_text(), Loader=yaml.BaseLoader)["concurrency"]["group"]
                  for name in ["check.yml", "native.yml"]]
        self.assertTrue(all(group.startswith("${{ github.workflow }}-") for group in groups))


class ScaffoldScopeTests(unittest.TestCase):
    SCOPE = "Setup: Decide whether code paths changed"
    GATE = "steps.scope.outputs.code == 'true'"
    DOCS = "Policy: Check the documentation, the comments and the re-pins"
    COST_REPORT = "Test: Report the corpus cost against the base"
    UPLOAD = "Publish: Upload the cost report"
    COMMENT = "Publish: Comment the cost report on the pull request"
    UNGATED = ["Source: Check out the repository", SCOPE, "Setup: Install mise", "Setup: Install the locked tools", DOCS]

    def steps(self):
        workflow = yaml.load((doctor.ROOT / ".github/workflows/check.yml").read_text(), Loader=yaml.BaseLoader)
        return suite_steps(workflow, "check")

    def scope(self, event, *changed):
        script = next(step["run"] for step in self.steps() if step["name"] == self.SCOPE)
        return run_scope_script(self, script, event, *changed)

    def test_a_docs_only_pull_request_skips_the_cargo_steps_and_a_code_pull_request_runs_them(self):
        self.assertEqual(self.scope("pull_request", "docs/a.md", "README.md", "GLOSSARY.md", ".github/AGENTS.md", "assets/icon.svg"), "code=false")
        self.assertEqual(self.scope("pull_request"), "code=false")
        for path in ["crates/cli/src/main.rs", "crates/compiler-tests/tests/m5.rs", "stdlib/a.rill", "runtime/a.c", "tests/a.rs",
                     "tools/check_docs.py", "tools/llvm/a.py", "prototypes/21-diagnostics/a.json", "experiments/a/test_a.py",
                     ".githooks/pre-push", ".github/actions/check/action.yml", ".github/workflows/check.yml", ".github/workflows/native.yml", "Cargo.toml", "Cargo.lock",
                     "clippy.toml", "mise.toml", "mise.lock"]:
            with self.subTest(path=path):
                self.assertEqual(self.scope("pull_request", "docs/a.md", path), "code=true")

    def test_pushes_dispatch_and_macos_always_run_in_full(self):
        for event in ["push", "workflow_dispatch", "labeled"]:
            with self.subTest(event=event):
                self.assertEqual(self.scope(event, "docs/a.md"), "code=true")
                self.assertEqual(self.scope(event), "code=true")

    def test_the_scope_step_follows_the_checkout_and_every_cargo_step_is_gated_on_it(self):
        steps = self.steps()
        names = [step["name"] for step in steps]
        self.assertEqual(names[:2], self.UNGATED[:2])
        self.assertEqual([step["name"] for step in steps if "if" not in step], self.UNGATED[:4])
        for step in steps:
            if step["name"] not in self.UNGATED:
                with self.subTest(step=step["name"]):
                    self.assertTrue(step["if"].startswith(self.GATE), step["if"])
        [report] = [step for step in steps if step["name"] == self.COST_REPORT]
        self.assertTrue(report["if"].startswith(self.GATE), report["if"])
        self.assertIn("matrix.os == 'ubuntu-24.04'", report["if"])
        self.assertIn("github.event_name != 'push'", report["if"])
        [upload] = [step for step in steps if step["name"] == self.UPLOAD]
        self.assertEqual(
            upload["if"],
            f"{self.GATE} && !cancelled() && steps.cost-report.outcome != 'skipped'",
        )
        [comment] = [step for step in steps if step["name"] == self.COMMENT]
        self.assertTrue(comment["if"].startswith(f"{self.GATE} && !cancelled() && steps.cost-report.outcome != 'skipped'"))
        self.assertIn("env.COST_PR_COMMENT == 'true'", comment["if"])
        self.assertIn("github.event_name == 'pull_request'", comment["if"])
        for name in ["Setup: Restore the Cargo build cache", "Test and scan: Check the LLVM-free scaffold",
                     "Build: Build the CLI scaffold", "Scan: Validate GitHub workflows", "Policy: Preserve the committed locks"]:
            with self.subTest(step=name):
                [step] = [step for step in steps if step["name"] == name]
                self.assertEqual(step["if"], self.GATE)

    def test_the_cost_report_runs_when_the_scaffold_checks_fail_but_not_when_the_run_is_cancelled(self):
        workflow = yaml.load((doctor.ROOT / ".github/workflows/check.yml").read_text(), Loader=yaml.BaseLoader)
        steps = workflow["jobs"]["check"]["steps"]
        [scaffold] = [step for step in steps if step.get("uses") == "./.github/actions/check"]
        self.assertEqual(scaffold["id"], "scaffold")
        [report] = [step for step in steps if step["name"] == self.COST_REPORT]
        self.assertTrue(report["if"].startswith(self.GATE), report["if"])
        self.assertIn("!cancelled()", report["if"])
        self.assertIn("steps.scaffold.outcome != 'skipped'", report["if"])

    def test_the_documentation_checks_run_exactly_when_the_repository_checks_do_not(self):
        steps = self.steps()
        [docs] = [step for step in steps if step["name"] == self.DOCS]
        self.assertEqual(docs["if"], "steps.scope.outputs.code != 'true'")
        self.assertEqual(docs["run"], "mise run check:docs\nmise run check:comments\nmise run check:repin\n")
        tasks = doctor.tomllib.loads((doctor.ROOT / "mise.toml").read_text())["tasks"]
        self.assertIn("check:docs", tasks["check"]["depends"])
        self.assertIn("check:comments", tasks["check"]["depends"])
        self.assertIn("check:repin", tasks["check"]["depends"])
        [full] = [step for step in steps if step.get("run") == "mise run check"]
        self.assertEqual(full["if"], self.GATE)

    def test_a_rust_file_outside_the_code_paths_is_still_checked_for_comments(self):
        self.assertEqual(self.scope("pull_request", "docs/deep/a.rs"), "code=false")
        [docs] = [step for step in self.steps() if step["name"] == self.DOCS]
        self.assertEqual(docs["if"], "steps.scope.outputs.code != 'true'")
        self.assertIn("mise run check:comments", docs["run"])


class NativeAcceptanceTests(unittest.TestCase):
    BUILD_STEP = "Build: Stage the prototypes installation"
    TEST_STEP = "Test: Run the prototype acceptance through the staged rill"
    SMOKE_STEP = "Test: Run the LLVM backend smoke"
    CLI_UNIT_STEP = "Test: Run the cli unit tests with LLVM"
    CLI_INTEGRATION_STEP = "Test: Run the cli integration tests with LLVM"
    RUNTIME_STEP = "Test: Verify native runtime acceptance is unavailable"
    RELEASE_STEP = "Build and test: Verify the product gates stop at the unavailable build task"
    SCOPE = "Setup: Decide whether native paths changed"
    GATE = "steps.scope.outputs.native == 'true'"
    BUILD_STUB = f'exec "{sys.executable}" tools/unavailable.py build\n'

    def native_steps(self):
        workflow = yaml.load((doctor.ROOT / ".github/workflows/native.yml").read_text(), Loader=yaml.BaseLoader)
        return suite_steps(workflow, "native", UPLOAD_STEPS)

    def scope(self, event, *changed):
        script = next(step["run"] for step in self.native_steps() if step["name"] == self.SCOPE)
        return run_scope_script(self, script, event, *changed)

    def test_a_docs_only_pull_request_skips_the_heavy_steps_and_a_code_pull_request_runs_them(self):
        self.assertEqual(self.scope("pull_request", "docs/a.md", "tools/other.py", "README.md"), "native=false")
        self.assertEqual(self.scope("pull_request"), "native=false")
        for path in ["crates/cli/src/main.rs", "stdlib/a.rill", "runtime/a.c", "tests/a.rs", "tools/unavailable.py",
                     "tools/stage_typed_installation.py", "tools/llvm/a.py", "Cargo.toml", "Cargo.lock", "mise.toml", "mise.lock",
                     ".github/workflows/native.yml", ".github/workflows/macos.yml", ".github/actions/native/action.yml"]:
            with self.subTest(path=path):
                self.assertEqual(self.scope("pull_request", "docs/a.md", path), "native=true")

    NATIVE_RUN = re.compile(r"mise run ([\w:-]+)")
    INCLUDED = re.compile(r'include_(?:str|bytes)!\(\s*"([^"]+)"')

    def native_inputs(self):
        """Every repository path the Native steps read: files the tests embed, and tools the mise tasks run."""
        root = doctor.ROOT
        paths = set()
        for source in [*(root / "crates/cli/tests").rglob("*.rs"), *(root / "crates/codegen-llvm").rglob("*.rs")]:
            for literal in self.INCLUDED.findall(source.read_text()):
                paths.add((source.parent / literal).resolve().relative_to(root).as_posix())
        tasks = doctor.tomllib.loads((root / "mise.toml").read_text())["tasks"]
        pending = [match for step in self.native_steps() for match in self.NATIVE_RUN.findall(step.get("run", ""))]
        seen = set()
        while pending:
            name = pending.pop()
            if name in seen:
                continue
            seen.add(name)
            task = tasks[name]
            pending += task.get("depends", [])
            commands = [task["run"]] if isinstance(task["run"], str) else task["run"]
            paths.update(path for command in commands for path in re.findall(r"tools/[\w/.-]+\.py", command))
        return paths

    def test_every_input_the_native_steps_read_is_in_the_pull_request_scope(self):
        inputs = self.native_inputs()
        self.assertIn("prototypes/00-hello.rill", inputs)
        self.assertIn("tools/doctor.py", inputs)
        for path in sorted(inputs):
            with self.subTest(path=path):
                self.assertEqual(self.scope("pull_request", "docs/a.md", path), "native=true")

    def test_a_prototype_change_runs_the_native_steps(self):
        self.assertEqual(self.scope("pull_request", "prototypes/07-modules/a.rill"), "native=true")

    def test_pushes_dispatch_and_macos_always_run_the_heavy_steps(self):
        for event in ["push", "workflow_dispatch", "labeled"]:
            with self.subTest(event=event):
                self.assertEqual(self.scope(event, "docs/a.md"), "native=true")

    def test_every_step_after_the_scope_step_is_gated_on_it(self):
        steps = self.native_steps()
        names = [step["name"] for step in steps]
        self.assertEqual(names[:2], ["Source: Check out the repository", self.SCOPE])
        for step in steps[2:]:
            with self.subTest(step=step["name"]):
                condition = step.get("if", "")
                self.assertTrue(self.GATE in condition or condition == "github.event_name == 'workflow_dispatch'", condition)
        for name in ["Setup: Restore the Cargo build cache", "Setup: Install the trimmed LLVM",
                     self.SMOKE_STEP, self.CLI_UNIT_STEP, self.CLI_INTEGRATION_STEP, self.BUILD_STEP, self.TEST_STEP, self.RUNTIME_STEP]:
            with self.subTest(step=name):
                [step] = [step for step in steps if step["name"] == name]
                self.assertEqual(step["if"], self.GATE)
        [save] = [step for step in steps if step["name"] == "Setup: Save the Cargo build cache"]
        self.assertTrue(save["if"].startswith(self.GATE + "\n&& ") or save["if"].startswith(self.GATE + " && "), save["if"])

    def run_step(self, mise_script, step_name, command):
        steps = self.native_steps()
        self.assertEqual([step["name"] for step in steps].count(step_name), 1)
        script = next(step["run"] for step in steps if step["name"] == step_name)
        self.assertEqual([step["name"] for step in steps if command in step.get("run", "")], [step_name])
        with tempfile.TemporaryDirectory() as directory:
            mise = Path(directory) / "mise"
            mise.write_text("#!/bin/sh\n" + mise_script)
            mise.chmod(0o755)
            env = {**os.environ, "PATH": f"{directory}{os.pathsep}{os.environ['PATH']}"}
            return subprocess.run(["bash", "-e", "-c", script], cwd=doctor.ROOT,
                                  capture_output=True, text=True, env=env)

    def test_the_prototype_steps_run_the_real_tasks_against_the_llvm_prefix(self):
        steps = self.native_steps()
        names = [step["name"] for step in steps]
        for name, command in [(self.BUILD_STEP, "mise run build:prototypes"),
                              (self.TEST_STEP, "mise run test:prototypes")]:
            with self.subTest(step=name):
                [step] = [step for step in steps if step["name"] == name]
                self.assertEqual(step["run"], command)
                self.assertEqual(step["env"]["LLVM_SYS_231_PREFIX"],
                                 "${{ github.workspace }}/target/toolchains/llvm-23.1.5/${{ inputs.llvm }}")
                self.assertEqual(step["env"]["LLVM_SYS_231_STRICT_VERSIONING"], "1")
        self.assertLess(names.index(self.BUILD_STEP), names.index(self.TEST_STEP))
        self.assertEqual([step["name"] for step in steps if "test:runtime" in step.get("run", "")], [self.RUNTIME_STEP])

    def test_the_cli_unit_tests_run_with_llvm_right_after_the_backend_smoke(self):
        steps = self.native_steps()
        names = [step["name"] for step in steps]
        self.assertEqual(names.count(self.CLI_UNIT_STEP), 1)
        self.assertEqual(names.index(self.CLI_UNIT_STEP), names.index(self.SMOKE_STEP) + 1)
        [smoke] = [step for step in steps if step["name"] == self.SMOKE_STEP]
        [step] = [step for step in steps if step["name"] == self.CLI_UNIT_STEP]
        self.assertEqual(step["run"], "mise run test:cli-unit")
        self.assertEqual(step["env"], smoke["env"])
        self.assertEqual(step["if"], self.GATE)

    def test_the_cli_unit_task_runs_the_binary_unit_tests_with_the_default_features(self):
        mise = doctor.tomllib.loads((doctor.ROOT / "mise.toml").read_text())["tasks"]
        task = mise["test:cli-unit"]
        self.assertEqual(task["run"][-1], "cargo test --locked -p cli --bins")
        self.assertEqual(task["env"]["LLVM_SYS_231_STRICT_VERSIONING"], "1")
        self.assertEqual(task["env"]["TMPDIR"], "{{ config_root }}/target/tmp/cli-unit")
        self.assertIn("mkdir -p target/tmp/cli-unit", task["run"])
        tasks = list(mise)
        self.assertEqual(tasks.index("test:cli-unit"), tasks.index("test:prototypes") + 1)

    def test_the_cli_integration_tests_run_with_llvm_right_after_the_cli_unit_tests(self):
        steps = self.native_steps()
        names = [step["name"] for step in steps]
        self.assertEqual(names.count(self.CLI_INTEGRATION_STEP), 1)
        self.assertEqual(names.index(self.CLI_INTEGRATION_STEP), names.index(self.CLI_UNIT_STEP) + 1)
        [unit] = [step for step in steps if step["name"] == self.CLI_UNIT_STEP]
        [step] = [step for step in steps if step["name"] == self.CLI_INTEGRATION_STEP]
        self.assertEqual(step["run"], "mise run test:cli-integration")
        self.assertEqual(step["env"], unit["env"])
        self.assertEqual(step["if"], self.GATE)

    def test_the_cli_integration_task_runs_every_test_target_but_prototypes_with_the_default_features(self):
        mise = doctor.tomllib.loads((doctor.ROOT / "mise.toml").read_text())["tasks"]
        task = mise["test:cli-integration"]
        self.assertEqual(task["env"]["LLVM_SYS_231_STRICT_VERSIONING"], "1")
        self.assertEqual(task["env"]["TMPDIR"], "{{ config_root }}/target/tmp/cli-integration")
        self.assertIn("mkdir -p target/tmp/cli-integration", task["run"])
        self.assertNotIn("RILL_PROTOTYPES_PREFIX", task["env"])
        tasks = list(mise)
        self.assertEqual(tasks.index("test:cli-integration"), tasks.index("test:cli-unit") + 1)

    @staticmethod
    def cli_test_files():
        return sorted(path.stem for path in (doctor.ROOT / "crates/cli/tests").glob("*.rs"))

    def test_the_cli_integration_task_selects_its_targets_by_a_rule_not_a_list(self):
        mise = doctor.tomllib.loads((doctor.ROOT / "mise.toml").read_text())["tasks"]
        command = mise["test:cli-integration"]["run"][-1]
        self.assertIn("cargo metadata", command)
        self.assertIn("prototypes", command)
        for name in set(self.cli_test_files()) - {"prototypes"}:
            with self.subTest(target=name):
                self.assertNotIn(f"{name}.rs", command)
                self.assertNotIn(f"--test {name}", command)

    def test_the_cli_integration_task_runs_exactly_the_targets_the_selection_names(self):
        mise = doctor.tomllib.loads((doctor.ROOT / "mise.toml").read_text())["tasks"]
        command = mise["test:cli-integration"]["run"][-1]
        with tempfile.TemporaryDirectory() as directory:
            cargo = Path(directory) / "cargo"
            cargo.write_text('#!/bin/sh\nif [ "$1" = metadata ]; then exec "$REAL_CARGO" "$@"; fi\necho "cargo $*"\n')
            cargo.chmod(0o755)
            env = {**os.environ, "PATH": f"{directory}{os.pathsep}{os.environ['PATH']}",
                   "REAL_CARGO": shutil.which("cargo") or "cargo"}
            result = subprocess.run(["bash", "-e", "-c", command], cwd=doctor.ROOT,
                                    capture_output=True, text=True, env=env)
        self.assertEqual(result.returncode, 0, result.stderr)
        expected = "".join(f" --test {name}" for name in self.cli_test_files() if name != "prototypes")
        self.assertEqual(result.stdout.strip(), f"cargo test --locked -p cli{expected}")

    def run_cli_integration_with(self, fake_tool, script):
        mise = doctor.tomllib.loads((doctor.ROOT / "mise.toml").read_text())["tasks"]
        command = mise["test:cli-integration"]["run"][-1]
        with tempfile.TemporaryDirectory() as directory:
            tool = Path(directory) / fake_tool
            tool.write_text(f"#!/bin/sh\n{script}\n")
            tool.chmod(0o755)
            env = {**os.environ, "PATH": f"{directory}{os.pathsep}{os.environ['PATH']}"}
            if fake_tool != "cargo":
                cargo = Path(directory) / "cargo"
                cargo.write_text('#!/bin/sh\nif [ "$1" = metadata ]; then exec "$REAL_CARGO" "$@"; fi\necho "cargo $*"\n')
                cargo.chmod(0o755)
                env["REAL_CARGO"] = shutil.which("cargo") or "cargo"
            return subprocess.run(["bash", "-e", "-c", command], cwd=doctor.ROOT, capture_output=True, text=True, env=env)

    def test_the_cli_integration_task_fails_when_the_target_selection_fails(self):
        for fake_tool, script in (("cargo", 'if [ "$1" = metadata ]; then exit 1; fi\necho "cargo $*"'), ("python", "exit 1")):
            with self.subTest(failing=fake_tool):
                result = self.run_cli_integration_with(fake_tool, script)
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertNotIn("cargo test", result.stdout)

    def test_the_cli_integration_task_fails_when_the_target_selection_is_empty(self):
        for name, script in (("no packages", 'if [ "$1" = metadata ]; then echo \'{"packages": []}\'; exit 0; fi\necho "cargo $*"'),
                             ("no test targets", 'if [ "$1" = metadata ]; then echo \'{"packages": [{"name": "cli", "targets": []}]}\'; exit 0; fi\necho "cargo $*"')):
            with self.subTest(selection=name):
                result = self.run_cli_integration_with("cargo", script)
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertNotIn("cargo test", result.stdout)

    PACKAGE_STEP, PUBLISH_STEP = UPLOAD_STEPS
    UPLOAD_GATE = f"{GATE} && ("

    def upload_condition(self, event_name, head_repo=None, head_ref=None):
        """Evaluate the composite's own upload condition for one event, as GitHub would."""
        action = yaml.load((doctor.ROOT / ".github/actions/native/action.yml").read_text(), Loader=yaml.BaseLoader)
        [package] = [step for step in action["runs"]["steps"] if step["name"] == self.PACKAGE_STEP]
        [publish] = [step for step in action["runs"]["steps"] if step["name"] == self.PUBLISH_STEP]
        self.assertEqual(package["if"], publish["if"])
        pull_request = SimpleNamespace(head=SimpleNamespace(repo=SimpleNamespace(full_name=head_repo), ref=head_ref))
        github = SimpleNamespace(event_name=event_name, repository="owner/rill",
                                 event=SimpleNamespace(pull_request=pull_request))
        expression = package["if"].replace("&&", " and ").replace("||", " or ").replace("startsWith(", "starts_with(")
        return eval(expression, {"__builtins__": {}}, {"github": github, "starts_with": lambda text, prefix: text.lower().startswith(prefix.lower())})

    def test_the_staged_prefix_is_packaged_and_uploaded_right_after_it_is_staged(self):
        steps = self.native_steps()
        names = [step["name"] for step in steps]
        self.assertEqual(names[names.index(self.BUILD_STEP) + 1:][:2], [self.PACKAGE_STEP, self.PUBLISH_STEP])
        self.assertLess(names.index(self.PUBLISH_STEP), names.index(self.TEST_STEP))
        for name in [self.PACKAGE_STEP, self.PUBLISH_STEP]:
            with self.subTest(step=name):
                [step] = [step for step in steps if step["name"] == name]
                self.assertTrue(step["if"].startswith(self.UPLOAD_GATE) and step["if"].endswith(")"), step["if"])

    def test_the_prefix_is_uploaded_for_pushes_and_same_repository_integration_pull_requests_only(self):
        for label, expected, args in [
            ("a push to main", True, ("push",)),
            ("a same-repository integration pull request", True, ("pull_request", "owner/rill", "integration/m6-upkeep-2")),
            ("a ci:macos label run on the same integration pull request", True, ("pull_request", "owner/rill", "integration/m6-upkeep-2")),
            ("a fork pull request from an integration head", False, ("pull_request", "fork/rill", "integration/m6-upkeep-2")),
            ("a same-repository pull request from another head", False, ("pull_request", "owner/rill", "feature/integration/x")),
            ("a same-repository pull request from the bare name", False, ("pull_request", "owner/rill", "integration")),
            ("a dispatched run", False, ("workflow_dispatch",)),
        ]:
            with self.subTest(event=label):
                self.assertIs(self.upload_condition(*args), expected)

    def test_the_prefix_artifact_is_named_for_the_platform_and_kept_three_days(self):
        [step] = [step for step in self.native_steps() if step["name"] == self.PUBLISH_STEP]
        self.assertRegex(step["uses"], r"^actions/upload-artifact@[0-9a-f]{40}$")
        self.assertEqual(step["with"]["name"], "rill-prefix-${{ inputs.os }}")
        self.assertEqual(step["with"]["retention-days"], "3")
        self.assertEqual(step["with"]["if-no-files-found"], "error")
        [package] = [step for step in self.native_steps() if step["name"] == self.PACKAGE_STEP]
        self.assertIn(step["with"]["path"], package["run"])

    def test_the_prefix_tarball_keeps_the_staged_file_modes(self):
        [package] = [step for step in self.native_steps() if step["name"] == self.PACKAGE_STEP]
        [publish] = [step for step in self.native_steps() if step["name"] == self.PUBLISH_STEP]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            binary = root / "target/prototypes/prefix/bin/rill"
            binary.parent.mkdir(parents=True)
            binary.write_text("#!/bin/sh\n")
            binary.chmod(0o755)
            data = root / "target/prototypes/prefix/lib/rill/std/a.rill"
            data.parent.mkdir(parents=True)
            data.write_text("x\n")
            data.chmod(0o644)
            subprocess.run(["bash", "-e", "-c", package["run"]], cwd=root, check=True)
            archive = root / publish["with"]["path"]
            self.assertTrue(archive.is_file())
            unpacked = root / "unpacked"
            unpacked.mkdir()
            subprocess.run(["tar", "-xzf", archive, "-C", unpacked], check=True)
            self.assertEqual((unpacked / "bin/rill").stat().st_mode & 0o777, 0o755)
            self.assertEqual((unpacked / "lib/rill/std/a.rill").stat().st_mode & 0o777, 0o644)

    def test_the_runtime_stub_is_asserted_on_every_run_that_runs_the_native_steps(self):
        step = next(step for step in self.native_steps() if step["name"] == self.RUNTIME_STEP)
        self.assertEqual(step["if"], "steps.scope.outputs.native == 'true'")

    def test_the_runtime_stub_is_asserted_so_the_job_is_not_red_by_design(self):
        result = self.run_step(
            f'[ "$1 $2" = "run test:runtime" ] && exec "{sys.executable}" tools/unavailable.py test:runtime\nexit 64\n',
            self.RUNTIME_STEP, "mise run test:runtime")
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_real_runtime_result_or_other_failure_still_fails_the_runtime_step(self):
        for script in ["exit 0\n", "echo 'compile error' >&2\nexit 1\n",
                       "echo 'unrelated is not implemented in this scaffold' >&2\nexit 2\n"]:
            with self.subTest(script=script):
                result = self.run_step(script, self.RUNTIME_STEP, "mise run test:runtime")
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("::error::test:runtime no longer reports the scaffold stub", result.stdout)

    def run_release(self, mise_script):
        guard = '[ "$1 $2" != "run verify:product-gates" ] && exit 64\n'
        return self.run_step(guard + mise_script, self.RELEASE_STEP, "mise run verify:product-gates")

    def test_the_release_step_runs_only_on_dispatch(self):
        step = next(step for step in self.native_steps() if step["name"] == self.RELEASE_STEP)
        self.assertEqual(step["if"], "github.event_name == 'workflow_dispatch'")

    def test_the_release_step_runs_the_product_gates_and_not_the_repository_checks(self):
        step = next(step for step in self.native_steps() if step["name"] == self.RELEASE_STEP)
        self.assertIn("mise run verify:product-gates", step["run"])
        self.assertNotIn("verify:release", step["run"])
        self.assertNotIn("mise run check", step["run"])

    def test_the_build_stub_is_asserted(self):
        result = self.run_release(self.BUILD_STUB)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_a_failing_gate_still_fails_the_release_step(self):
        for script in ["echo 'gate failed' >&2\nexit 1\n", "echo 'gate failed' >&2\nexit 2\n",
                       "echo 'build is not implemented in this scaffold' >&2\nexit 1\n"]:
            with self.subTest(script=script):
                self.assertNotEqual(self.run_release(script).returncode, 0)

    def test_a_changed_stub_or_a_successful_release_fails_the_release_step(self):
        for script in ["exit 0\n", "echo 'build exists' >&2\nexit 2\n",
                       "echo 'unrelated is not implemented in this scaffold' >&2\nexit 2\n"]:
            with self.subTest(script=script):
                result = self.run_release(script)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("::error::verify:product-gates no longer stops at the build stub", result.stdout)


class SharedSuiteTests(unittest.TestCase):
    def tasks(self):
        return doctor.tomllib.loads((doctor.ROOT / "mise.toml").read_text())["tasks"]

    def test_the_release_task_still_runs_everything_and_the_ci_task_runs_all_but_the_checks(self):
        tasks = self.tasks()
        self.assertEqual(tasks["verify:release"]["run"],
                         ["mise run check", "mise run build", "mise run test:language", "mise run test:stdlib", "mise run test:runtime"])
        self.assertEqual(tasks["verify:product-gates"]["run"], tasks["verify:release"]["run"][1:])
        self.assertNotIn("depends", tasks["verify:release"])
        self.assertNotIn("depends", tasks["verify:product-gates"])

    def test_native_acceptance_calls_no_task_that_runs_the_checks_scaffold_checks_runs(self):
        workflow = yaml.load((doctor.ROOT / ".github/workflows/native.yml").read_text(), Loader=yaml.BaseLoader)
        scripts = "\n".join(step.get("run", "") for step in suite_steps(workflow, "native", UPLOAD_STEPS))
        self.assertNotRegex(scripts, r"mise run (check|verify:release)\b")
        check = yaml.load((doctor.ROOT / ".github/workflows/check.yml").read_text(), Loader=yaml.BaseLoader)
        self.assertIn("mise run check", [step.get("run") for step in suite_steps(check, "check")])

    def test_scaffold_checks_runs_wherever_native_acceptance_runs(self):
        triggers = {}
        for name in ["check.yml", "native.yml"]:
            workflow = yaml.load((doctor.ROOT / ".github/workflows" / name).read_text(), Loader=yaml.BaseLoader)
            triggers[name] = workflow["on"]
        self.assertEqual(triggers["check.yml"], triggers["native.yml"])

    def test_scaffold_checks_runs_on_the_platforms_native_acceptance_runs_on(self):
        for event in ["pull_request", "push", "workflow_dispatch", "labeled"]:
            with self.subTest(event=event):
                self.assertEqual([entry["os"] for entry in matrix_entries("check.yml", event)],
                                 [entry["os"] for entry in matrix_entries("native.yml", event)])


class CargoCacheTests(unittest.TestCase):
    CACHE_PIN = re.compile(r"^actions/cache/(restore|save)@[0-9a-f]{40}$")
    HASH = "${{ hashFiles('Cargo.lock', 'mise.lock') }}"
    MAIN_PUSH = "github.event_name == 'push' && github.ref == 'refs/heads/main'"
    WORKFLOWS = [("check.yml", "check", "check"), ("native.yml", "native", "native")]
    SCOPE_GATES = {"check.yml": "steps.scope.outputs.code == 'true'", "native.yml": "steps.scope.outputs.native == 'true'"}

    def load(self, file, job):
        workflow = yaml.load((doctor.ROOT / ".github/workflows" / file).read_text(), Loader=yaml.BaseLoader)
        return workflow, workflow["jobs"][job]

    def cache_steps(self, file, job):
        steps = suite_steps(self.load(file, job)[0], job, UPLOAD_STEPS if job == "native" else ())
        return steps, [step for step in steps if step.get("uses", "").startswith("actions/cache")]

    def systems(self, file, job):
        return [entry["os"] for event in ("push", "labeled") for entry in matrix_entries(file, event)]

    def test_the_cargo_cache_is_restored_by_every_in_scope_run_and_keyed_by_workflow_platform_and_lockfiles(self):
        for file, job, prefix in self.WORKFLOWS:
            with self.subTest(workflow=file):
                steps, cache = self.cache_steps(file, job)
                restore = [step for step in cache if "/restore@" in step["uses"]]
                self.assertEqual(len(restore), 1)
                [restore] = restore
                self.assertRegex(restore["uses"], self.CACHE_PIN)
                self.assertEqual(restore["with"]["key"], f"cargo-{prefix}-${{{{ matrix.os }}}}-lock-{self.HASH}")
                self.assertEqual(restore["with"]["restore-keys"].strip(), f"cargo-{prefix}-${{{{ matrix.os }}}}-lock-")
                self.assertNotIn("github.sha", restore["with"]["key"])
                self.assertNotIn("mise.toml", restore["with"]["key"])
                self.assertEqual(restore["if"], self.SCOPE_GATES[file])
                first_build = next(i for i, s in enumerate(steps) if re.search(r"^mise run (check|setup:llvm)$", s.get("run", ""), re.M))
                self.assertLess(steps.index(restore), first_build)

    def test_the_two_workflows_never_share_a_cache_entry(self):
        keys = {file: self.cache_steps(file, job)[1][0]["with"]["key"] for file, job, _ in self.WORKFLOWS}
        self.assertEqual(len(set(keys.values())), 2)
        for file, _, prefix in self.WORKFLOWS:
            other = next(other for other, _, _ in self.WORKFLOWS if other != file)
            restore_keys = self.cache_steps(file, "check" if file == "check.yml" else "native")[1][0]["with"]["restore-keys"]
            for line in restore_keys.splitlines():
                self.assertFalse(keys[other].replace("${{ matrix.os }}", "ubuntu-24.04").startswith(line.replace("${{ matrix.os }}", "ubuntu-24.04")))

    def test_a_platform_never_restores_another_platforms_cache(self):
        for file, job, _ in self.WORKFLOWS:
            systems = self.systems(file, job)
            [restore] = [step for step in self.cache_steps(file, job)[1] if "/restore@" in step["uses"]]

            def render(template, system):
                return template.replace("${{ matrix.os }}", system).replace(self.HASH, "HASH")

            for system in systems:
                prefixes = [render(line, system) for line in restore["with"]["restore-keys"].splitlines()]
                for other in systems:
                    with self.subTest(workflow=file, system=system, other=other):
                        key = render(restore["with"]["key"], other)
                        self.assertEqual(any(key.startswith(prefix) for prefix in prefixes), system == other)

    def test_only_main_pushes_save_the_cargo_cache_once_per_lockfile(self):
        for file, job, _ in self.WORKFLOWS:
            with self.subTest(workflow=file):
                steps, cache = self.cache_steps(file, job)
                [restore] = [step for step in cache if "/restore@" in step["uses"]]
                save = [step for step in cache if "/save@" in step["uses"]]
                self.assertEqual(len(save), 1)
                [save] = save
                self.assertRegex(save["uses"], self.CACHE_PIN)
                self.assertEqual(save["with"]["path"], restore["with"]["path"])
                self.assertEqual(save["with"]["key"], restore["with"]["key"])
                self.assertEqual(steps[-1], save)
                condition = " ".join(save["if"].split())
                self.assertIn(f"steps.{restore['id']}.outputs.cache-hit != 'true'", condition)
                self.assertTrue(condition.endswith(self.MAIN_PUSH), condition)
                self.assertNotIn("pull_request", condition)
                self.assertIn(self.SCOPE_GATES[file], condition)

    def test_a_slow_or_failed_save_cannot_fail_the_job(self):
        for file, job, _ in self.WORKFLOWS:
            with self.subTest(workflow=file):
                [save] = [step for step in self.cache_steps(file, job)[1] if "/save@" in step["uses"]]
                self.assertEqual(save["continue-on-error"], "true")
                self.assertLessEqual(int(save["timeout-minutes"]), 5)

    def test_ci_builds_are_not_incremental_so_the_cached_target_directory_stays_small(self):
        for file, job, _ in self.WORKFLOWS:
            with self.subTest(workflow=file):
                self.assertEqual(self.load(file, job)[0]["env"]["CARGO_INCREMENTAL"], "0")

    def test_ci_builds_keep_line_tables_only_so_backtraces_name_file_and_line(self):
        for file, job, _ in self.WORKFLOWS:
            with self.subTest(workflow=file):
                env = self.load(file, job)[0]["env"]
                self.assertEqual(env["CARGO_PROFILE_DEV_DEBUG"], "line-tables-only")
                self.assertEqual(env["CARGO_PROFILE_TEST_DEBUG"], "line-tables-only")

    def test_the_two_workflows_cache_the_same_paths(self):
        paths = {self.cache_steps(file, job)[1][0]["with"]["path"] for file, job, _ in self.WORKFLOWS}
        self.assertEqual(len(paths), 1)

    def test_one_entry_per_workflow_and_platform_survives_on_each_branch(self):
        for file, job, prefix in self.WORKFLOWS:
            with self.subTest(workflow=file):
                workflow, build = self.load(file, job)
                prune = workflow["jobs"]["prune"]
                self.assertEqual(prune["needs"], job)
                condition = " ".join(prune["if"].split())
                self.assertIn("github.event_name == 'push'", condition)
                self.assertEqual(condition, "${{ !cancelled() && " + self.MAIN_PUSH + " }}")
                self.assertEqual(prune["permissions"], {"actions": "write"})
                self.assertNotIn("actions", workflow.get("permissions", {}))
                self.assertNotIn("permissions", build)
                self.assertFalse([step for step in prune["steps"] if "uses" in step], "the prune job runs no third-party code")
                [step] = prune["steps"]
                script = step["run"]
                self.assertIn(f'--key "cargo-{prefix}-$os-lock-"', script)
                self.assertIn('--ref "$GITHUB_REF"', script)
                self.assertIn("--sort created_at --order desc", script)
                self.assertIn(".[1:]", script)
                for system in self.systems(file, job):
                    self.assertIn(system, script)

    def run_prune(self, file, listing):
        _, prune = self.load(file, "prune")
        script = prune["steps"][0]["run"]
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / "log"
            gh = Path(directory) / "gh"
            gh.write_text(
                "#!/bin/sh\n"
                f'echo "$@" >> {log}\n'
                'if [ "$1 $2" = "cache list" ]; then\n'
                '  key=""; while [ $# -gt 0 ]; do [ "$1" = "--key" ] && key="$2"; shift; done\n'
                f'  cat {directory}/"$key".json 2>/dev/null | python3 -c "import json,sys; [print(i) for i in json.load(sys.stdin)[1:]]"\n'
                "fi\n")
            gh.chmod(0o755)
            for key, ids in listing.items():
                (Path(directory) / f"{key}.json").write_text(json.dumps(ids))
            env = {**os.environ, "PATH": f"{directory}{os.pathsep}{os.environ['PATH']}", "GITHUB_REF": "refs/heads/main"}
            result = subprocess.run(["bash", "-e", "-c", script], capture_output=True, text=True, env=env)
            self.assertEqual(result.returncode, 0, result.stderr)
            return [line for line in log.read_text().splitlines() if line.startswith("cache delete")]

    def test_the_prune_step_deletes_every_entry_but_the_newest_of_its_workflow_and_platform(self):
        for file, _, prefix in self.WORKFLOWS:
            with self.subTest(workflow=file):
                listing = {f"cargo-{prefix}-ubuntu-24.04-lock-": [30, 20, 10], f"cargo-{prefix}-macos-15-lock-": [7]}
                self.assertEqual(self.run_prune(file, listing), ["cache delete 20", "cache delete 10"])


class TestTaskTests(unittest.TestCase):
    def test_rust_test_tasks_are_locked_and_llvm_free(self):
        tasks = doctor.tomllib.loads((doctor.ROOT / "mise.toml").read_text())["tasks"]
        self.assertEqual(tasks["test"]["depends"], ["doctor"])
        self.assertEqual(tasks["test"]["run"],
                         "cargo test --locked --no-default-features -p compiler -p compiler-tests -p ide -p lsp -p cli -p rill-collection -p rill-error-storage -p rill-runtime -p rill-test-support")
        self.assertEqual(tasks["test:compiler"]["depends"], ["doctor"])
        self.assertEqual(tasks["test:compiler"]["run"],
                         "cargo test --locked -p compiler -p compiler-tests --no-default-features")

    def test_check_reuses_tests_and_keeps_formatting_and_clippy(self):
        tasks = doctor.tomllib.loads((doctor.ROOT / "mise.toml").read_text())["tasks"]
        self.assertEqual(tasks["check"]["depends"].count("test"), 1)
        self.assertIn("check:rust", tasks["check"]["depends"])
        self.assertEqual(tasks["check:rust"]["run"], [
            "cargo fmt --all -- --check",
            "cargo clippy --locked --no-default-features -p compiler -p compiler-tests -p ide -p lsp -p cli -p rill-collection -p rill-error-storage -p rill-runtime -p rill-test-support --all-targets -- -D warnings",
            "cargo clippy --locked -p rill-runtime --features checking --all-targets -- -D warnings",
            "cargo clippy --locked -p rill-runtime --features test-entry --all-targets -- -D warnings",
        ])


class PrePushHookTests(unittest.TestCase):
    def test_setup_enables_the_tracked_hook(self):
        tasks = doctor.tomllib.loads((doctor.ROOT / "mise.toml").read_text())["tasks"]
        self.assertIn("git config core.hooksPath .githooks", tasks["setup"]["run"])

    def test_hook_runs_the_documentation_check_and_is_executable(self):
        hook = doctor.ROOT / ".githooks/pre-push"
        self.assertTrue(os.access(hook, os.X_OK))
        self.assertIn("mise run check:docs", hook.read_text())

    def test_hook_refuses_a_push_with_a_broken_fragment_and_accepts_a_clean_one(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            (base / "remote").mkdir()
            git(base / "remote", "init", "-q", "--bare")
            work = base / "work"
            work.mkdir()
            git(work, "init", "-q", "-b", "main")
            git(work, "config", "user.email", "test@example.com")
            git(work, "config", "user.name", "Test")
            git(work, "remote", "add", "origin", str(base / "remote"))
            (work / ".githooks").mkdir()
            (work / "tools").mkdir()
            hook = work / ".githooks/pre-push"
            hook.write_text((doctor.ROOT / ".githooks/pre-push").read_text())
            hook.chmod(0o755)
            (work / "tools/check_docs.py").write_text((doctor.ROOT / "tools/check_docs.py").read_text())
            # A stand-in for mise: `mise run check:docs` runs the checker as the real task does.
            bin_dir = base / "bin"
            bin_dir.mkdir()
            mise = bin_dir / "mise"
            mise.write_text(f'#!/bin/sh\n[ "$1 $2" = "run check:docs" ] && exec "{sys.executable}" tools/check_docs.py\nexit 64\n')
            mise.chmod(0o755)
            git(work, "config", "core.hooksPath", ".githooks")
            env = {**os.environ, "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}"}

            def push():
                return subprocess.run(["git", "-C", str(work), "push", "origin", "HEAD:main"],
                                      capture_output=True, text=True, env=env)

            (work / "README.md").write_text("# Title\n[ok](#title)\n")
            git(work, "add", ".")
            git(work, "commit", "-qm", "clean")
            self.assertEqual(push().returncode, 0)

            (work / "README.md").write_text("# Title\n[bad](#absent)\n")
            git(work, "commit", "-qam", "broken")
            refused = push()
            self.assertNotEqual(refused.returncode, 0)
            self.assertIn("missing anchor", refused.stderr)


class ScaffoldStatusTests(unittest.TestCase):
    def test_product_suites_cannot_pass_as_empty_checks(self):
        script = Path(__file__).with_name("unavailable.py")
        for name in ["build", "test:language", "test:stdlib", "test:runtime", "test:lsp-client"]:
            with self.subTest(task=name):
                result = subprocess.run([sys.executable, script, name], capture_output=True, text=True)
                self.assertEqual(result.returncode, 2)
                self.assertEqual(result.stdout, "")
                self.assertIn("not implemented", result.stderr)
                self.assertIn(name, result.stderr)


class StageTypedInstallationTests(unittest.TestCase):
    def load(self):
        spec = importlib.util.spec_from_file_location("stage_typed_installation_under_test", Path(__file__).with_name("stage_typed_installation.py"))
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module

    def test_importing_the_module_runs_no_subprocess(self):
        with patch("subprocess.run", side_effect=AssertionError("a subprocess ran at import")):
            self.load()

    def test_the_host_profile_is_read_from_rustc_once(self):
        module = self.load()
        completed = subprocess.CompletedProcess([], 0, stdout="rustc 1\nhost: x86_64-unknown-linux-gnu\n")
        with patch("subprocess.run", return_value=completed) as run:
            self.assertEqual(module.host_profile(), "x86_64-unknown-linux-gnu")
            self.assertEqual(module.host_profile(), "x86_64-unknown-linux-gnu")
        run.assert_called_once()

    def stage_with_fake_cargo(self, llvm):
        module = self.load()
        with tempfile.TemporaryDirectory() as scratch:
            built = Path(scratch)
            for name in ["rill", "m4_8_installed", "librill_ownership.rlib"]:
                (built / name).write_text(name)
            for directory in ["product", "checking", "test-entry"]:
                (built / directory).mkdir()
                (built / directory / "librill_runtime.a").write_text(directory)
            features = []

            def cargo(command, **_):
                stdout = []
                if "--features" in command:
                    feature = command[command.index("--features") + 1]
                    features.append(feature)
                    archive = f"{feature}/librill_runtime.a"
                    stdout.append({"reason": "compiler-artifact", "target": {"name": "rill_runtime", "kind": ["staticlib"]},
                                   "filenames": [str(built / archive)]})
                else:
                    stdout += [
                        {"reason": "compiler-artifact", "target": {"name": "rill_runtime", "kind": ["staticlib"]},
                         "filenames": [str(built / "product/librill_runtime.a")]},
                        {"reason": "compiler-artifact", "package_id": "compiler 0", "target": {"name": "compiler", "kind": ["lib"]}},
                        {"reason": "build-script-executed", "package_id": "compiler 0", "out_dir": str(built)},
                        {"reason": "compiler-artifact", "target": {"name": "rill", "kind": ["bin"]}, "executable": str(built / "rill")},
                        {"reason": "compiler-artifact", "target": {"name": "m4_8_installed", "kind": ["example"]},
                         "executable": str(built / "m4_8_installed")},
                    ]
                return subprocess.CompletedProcess(command, 0, stdout="\n".join(json.dumps(record) for record in stdout))

            prefix = built / "prefix"
            with patch.object(module, "host_profile", return_value="x86_64-unknown-linux-gnu"), \
                    patch.dict(os.environ, {"LLVM_SYS_231_PREFIX": scratch}), \
                    patch("subprocess.run", side_effect=cargo):
                module.stage(prefix, llvm)
            runtime = prefix / "lib/rill/runtime/x86_64-unknown-linux-gnu"
            staged = {path.name: path.read_text() for path in runtime.iterdir() if path.suffix == ".a"}
            return staged, features

    def test_the_test_runtime_archive_is_staged_beside_the_product_archive_in_every_staging(self):
        for llvm in (True, False):
            with self.subTest(llvm=llvm):
                staged, features = self.stage_with_fake_cargo(llvm)
                self.assertEqual(staged["librill_runtime.a"], "product")
                self.assertEqual(staged["librill_runtime_test.a"], "test-entry")
                self.assertEqual(staged.get("librill_runtime_checking.a"), "checking" if llvm else None)
                self.assertIn("test-entry", features)


if __name__ == "__main__":
    unittest.main()
