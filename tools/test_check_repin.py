from contextlib import redirect_stderr, redirect_stdout
import io
import os
from pathlib import Path
import subprocess
import tempfile
import textwrap
import unittest
from unittest.mock import patch

import check_repin as check
import repin

TEST_FILE = "crates/compiler-tests/tests/m5/sample.rs"
CAPS = "crates/compiler-tests/tests/m5/legacy-caps.tsv"
MIR = "crates/compiler-tests/tests/m5/legacy-mir.tsv"
SOURCE = "crates/compiler/src/lib.rs"
OTHER_TESTS_FILE = "crates/cli/tests/check.rs"

TUPLES = textwrap.dedent('''\
    #[test]
    fn moved() {
        assert_pinned("moved", stats(449_579, 48_454, 12));
    }
    ''')
FIELDS = textwrap.dedent('''\
    #[test]
    fn moved() {
        let expected = Statistics {
            work: 1_000,
            entries: 20,
            max_depth: 3,
        };
    }
    ''')
CAPTURE = "const CAPTURE: Capture = Capture {\n    name: \"baseline\",\n    typed: [494_459, 62_869, 12],\n    graph: [207_986, 5_886, 5],\n};\n"
LIMITS = "let limits = Limits { max_work: 100, max_entries: 20, max_depth: 3 };\n"
CAPS_ROWS = "# header\nbaseline\t-\ttyped\tnormal\tChecked\t494459\t62869\t12\nbaseline\t-\tgraph\tnormal\tChecked\t10\t20\t3\n"
MIR_ROWS = "# header\nalias\tnormal\tchecks.rill#Startup\ta3650a2e2083a52a\nalias\ttest\tchecks.rill#Startup\t05bb8dd70c49cc0a\n"


class Repository:
    def __init__(self, test):
        directory = tempfile.TemporaryDirectory()
        test.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.env = {**os.environ, "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.com",
                    "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.com", "GIT_CONFIG_GLOBAL": os.devnull}
        self.git("init", "-q", "-b", "main")
        self.git("config", "commit.gpgsign", "false")

    def git(self, *args):
        result = subprocess.run(["git", *args], cwd=self.root, env=self.env, capture_output=True, text=True)
        if result.returncode:
            raise AssertionError(f"git {' '.join(args)}: {result.stderr}")
        return result.stdout.strip()

    def write(self, path, text):
        (self.root / path).parent.mkdir(parents=True, exist_ok=True)
        (self.root / path).write_text(text)

    def commit_files(self, message, files):
        for path, text in files.items():
            self.write(path, text)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)
        return self.git("rev-parse", "HEAD")

    def check(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            code = check.main(list(args), root=self.root)
        return code, out.getvalue(), err.getvalue()


class RePinRulesTests(unittest.TestCase):
    def setUp(self):
        self.repo = Repository(self)
        self.base = self.repo.commit_files("Start\n\nThe starting files.", {
            TEST_FILE: TUPLES, SOURCE: "pub fn a() {}\n", CAPS: CAPS_ROWS, MIR: MIR_ROWS})

    def verdict(self):
        return self.repo.check("--base", self.base)

    def test_a_pin_and_a_path_outside_the_tests_fail_naming_the_commit_the_subject_the_rule_and_the_path(self):
        commit = self.repo.commit_files("Re-pin and fix\n\nThe fix moves the cost.", {
            TEST_FILE: TUPLES.replace("449_579", "449_418"), SOURCE: "pub fn a() { 1; }\n"})
        code, _, err = self.verdict()
        self.assertEqual(code, 1)
        self.assertIn(f"{commit[:8]} Re-pin and fix", err)
        self.assertIn("changes a pin", err)
        self.assertIn(f"{TEST_FILE}:3", err)
        self.assertIn("a path outside crates/*/tests/**: crates/compiler/src/lib.rs", err)
        self.assertNotIn("no message body", err)

    def test_a_pin_and_no_body_fail_naming_the_commit_the_subject_and_the_rule(self):
        commit = self.repo.commit_files("Re-pin the sample", {TEST_FILE: TUPLES.replace("48_454", "48_000")})
        code, _, err = self.verdict()
        self.assertEqual(code, 1)
        self.assertIn(f"{commit[:8]} Re-pin the sample", err)
        self.assertIn("changes a pin", err)
        self.assertIn("has no message body", err)
        self.assertNotIn("outside", err)

    def test_a_re_pin_with_a_body_that_touches_only_tests_passes(self):
        self.repo.commit_files("Re-pin the sample\n\nThe cost fell by 161.", {TEST_FILE: TUPLES.replace("449_579", "449_418")})
        code, out, err = self.verdict()
        self.assertEqual((code, err), (0, ""))
        self.assertIn("1 commit(s)", out)

    def test_a_commit_that_only_adds_pins_passes_with_no_body_and_a_source_change(self):
        self.repo.commit_files("Add a pinned test", {
            TEST_FILE: TUPLES + "#[test]\nfn added() {\n    assert_pinned(\"added\", stats(1_000, 20, 3));\n}\n",
            CAPS: CAPS_ROWS + "baseline\t-\tbody\tnormal\tChecked\t5\t6\t1\n",
            MIR: MIR_ROWS + "alias\tnormal\tchecks.rill#Other\t0123456789abcdef\n",
            SOURCE: "pub fn a() { 1; }\n"})
        self.assertEqual(self.verdict()[0], 0)

    def test_a_merge_commit_is_skipped_and_the_commits_it_merges_are_not(self):
        self.repo.git("checkout", "-q", "-b", "side")
        self.repo.commit_files("Side\n\nAdds a file.", {"crates/compiler-tests/tests/m5/other.rs": "fn other() {}\n"})
        self.repo.git("checkout", "-q", "main")
        self.repo.commit_files("Main\n\nAdds a file.", {"crates/compiler-tests/tests/m5/third.rs": "fn third() {}\n"})
        self.repo.git("merge", "-q", "--no-ff", "--no-commit", "side")
        self.repo.write(TEST_FILE, TUPLES.replace("12", "13"))
        self.repo.write(SOURCE, "pub fn a() { 2; }\n")
        self.repo.git("add", "-A")
        self.repo.git("commit", "-q", "-m", "Merge side")
        code, out, err = self.verdict()
        self.assertEqual((code, err), (0, ""))
        self.assertIn("2 commit(s)", out)
        self.repo.commit_files("Re-pin", {TEST_FILE: TUPLES.replace("12", "14")})
        self.assertIn("Re-pin", self.verdict()[2])

    def test_a_renamed_pin_field_with_new_numbers_is_a_pin(self):
        commit = self.repo.commit_files("Rename and re-pin", {
            TEST_FILE: TUPLES.replace("stats(449_579, 48_454, 12)", "typed_stats(450_001, 49_000, 12)")})
        code, _, err = self.verdict()
        self.assertEqual(code, 1)
        self.assertIn(f"{commit[:8]} Rename and re-pin", err)
        self.assertIn("has no message body", err)
        self.assertIn(f"{TEST_FILE}:3", err)

    def test_a_renamed_pin_field_with_the_same_numbers_is_not_a_pin(self):
        self.repo.commit_files("Rename", {TEST_FILE: TUPLES.replace("stats(", "typed_stats(")})
        self.assertEqual(self.verdict()[0], 0)

    def test_a_pin_moved_to_another_line_with_the_same_numbers_is_not_a_pin(self):
        moved = textwrap.dedent('''\
            #[test]
            fn moved() {
                let cost = stats(449_579, 48_454, 12);
                assert_pinned("moved", cost);
            }
            ''')
        self.repo.commit_files("Move", {TEST_FILE: moved})
        self.assertEqual(self.verdict()[0], 0)

    def test_a_pin_rewrapped_across_lines_with_the_same_numbers_is_not_a_pin(self):
        wrapped = TUPLES.replace("stats(449_579, 48_454, 12)", "stats(\n        449_579,\n        48_454,\n        12,\n    )")
        self.repo.commit_files("Wrap", {TEST_FILE: wrapped})
        self.assertEqual(self.verdict()[0], 0)

    def test_a_pin_rewrapped_with_a_number_changed_is_a_pin(self):
        wrapped = TUPLES.replace("stats(449_579, 48_454, 12)", "stats(\n        449_579,\n        48_000,\n        12,\n    )")
        self.repo.commit_files("Wrap and re-pin", {TEST_FILE: wrapped})
        self.assertEqual(self.verdict()[0], 1)

    def test_a_hunk_that_adds_a_pin_and_removes_a_line_without_one_is_not_a_pin(self):
        self.repo.commit_files("Add\n\nA comment line.", {TEST_FILE: TUPLES + "// the cost\n"})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Replace", {TEST_FILE: TUPLES + "assert_pinned(\"added\", stats(1_000, 20, 3));\n"})
        self.assertEqual(self.repo.check("--base", base)[0], 0)

    def test_a_number_that_moves_outside_a_pin_literal_is_not_a_re_pin(self):
        self.repo.commit_files("Add\n\nA constant.", {TEST_FILE: TUPLES + "const COUNT: usize = 3;\n"})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Change", {TEST_FILE: TUPLES + "const COUNT: usize = 4;\n"})
        self.assertEqual(self.repo.check("--base", base)[0], 0)

    def test_a_field_form_pin_across_lines_is_a_pin(self):
        self.repo.commit_files("Add\n\nA field pin.", {TEST_FILE: FIELDS})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Re-pin", {TEST_FILE: FIELDS.replace("1_000", "1_200")})
        code, _, err = self.repo.check("--base", base)
        self.assertEqual(code, 1)
        self.assertIn("has no message body", err)
        self.assertIn(f"{TEST_FILE}:4", err)

    def test_a_limits_form_pin_is_a_pin(self):
        self.repo.commit_files("Add\n\nA limit.", {TEST_FILE: LIMITS})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Re-pin", {TEST_FILE: LIMITS.replace("max_work: 100", "max_work: 90")})
        self.assertEqual(self.repo.check("--base", base)[0], 1)

    def test_a_pin_in_a_crate_without_a_tests_tree_is_not_checked(self):
        self.repo.commit_files("Add\n\nA source file.", {SOURCE: TUPLES})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Change", {SOURCE: TUPLES.replace("12", "13")})
        self.assertEqual(self.repo.check("--base", base)[0], 0)

    def test_a_caps_row_with_a_moved_number_is_a_pin(self):
        self.repo.commit_files("Re-pin the cap", {CAPS: CAPS_ROWS.replace("62869", "62870")})
        code, _, err = self.verdict()
        self.assertEqual(code, 1)
        self.assertIn("has no message body", err)
        self.assertIn(f"{CAPS}: row baseline - typed normal", err)

    def test_a_caps_row_that_changes_its_outcome_only_is_not_a_pin(self):
        self.repo.commit_files("Flip", {CAPS: CAPS_ROWS.replace("Checked\t10", "Incomplete\t10")})
        self.assertEqual(self.verdict()[0], 0)

    def test_a_caps_row_that_changes_its_outcome_and_a_number_together_is_a_pin(self):
        self.repo.commit_files("Re-pin the cap", {CAPS: CAPS_ROWS.replace("Checked\t494459", "ResourceLimit\t494460")})
        code, _, err = self.verdict()
        self.assertEqual(code, 1)
        self.assertIn(f"{CAPS}: row baseline - typed normal", err)

    def test_a_caps_row_that_gains_a_number_where_there_was_none_is_not_a_pin(self):
        self.repo.commit_files("Gain", {CAPS: CAPS_ROWS.replace("baseline\t-\tgraph\tnormal\tChecked\t10\t20\t3", "baseline\t-\tgraph\tnormal\tIncomplete\t-\t-\t-")})
        self.assertEqual(self.verdict()[0], 0)

    def test_a_mir_digest_with_the_same_key_is_a_pin(self):
        self.repo.commit_files("Re-bless the digest", {MIR: MIR_ROWS.replace("a3650a2e2083a52a", "ffffffffffffffff")})
        code, _, err = self.verdict()
        self.assertEqual(code, 1)
        self.assertIn("has no message body", err)
        self.assertIn(f"{MIR}: row alias normal checks.rill#Startup", err)

    def test_a_removed_mir_row_is_not_a_pin(self):
        self.repo.commit_files("Drop a row", {MIR: "# header\nalias\ttest\tchecks.rill#Startup\t05bb8dd70c49cc0a\n"})
        self.assertEqual(self.verdict()[0], 0)

    def test_a_renamed_test_file_with_a_moved_pin_is_a_pin(self):
        padded = TUPLES + "fn other() {}\n" * 20
        self.repo.commit_files("Pad\n\nA longer file.", {TEST_FILE: padded})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.git("mv", TEST_FILE, "crates/compiler-tests/tests/m5/renamed.rs")
        self.repo.write("crates/compiler-tests/tests/m5/renamed.rs", padded.replace("449_579", "1"))
        self.repo.git("add", "-A")
        self.repo.git("commit", "-q", "-m", "Move and re-pin")
        self.assertEqual(self.repo.check("--base", base)[0], 1)

    def test_a_re_pin_still_fails_with_diff_noprefix_set_in_the_repository_config(self):
        self.repo.git("config", "diff.noprefix", "true")
        self.repo.commit_files("Re-pin and fix\n\nThe fix moves the cost.", {
            TEST_FILE: TUPLES.replace("449_579", "449_418"), SOURCE: "pub fn a() { 1; }\n"})
        self.assertEqual(self.verdict()[0], 1)

    def test_a_re_pin_in_a_path_with_a_space_fails(self):
        spaced = "crates/compiler-tests/tests/m5/a sample.rs"
        self.repo.commit_files("Add\n\nA spaced file.", {spaced: TUPLES})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Re-pin and fix\n\nThe fix moves the cost.", {
            spaced: TUPLES.replace("449_579", "449_418"), SOURCE: "pub fn a() { 1; }\n"})
        code, _, err = self.repo.check("--base", base)
        self.assertEqual(code, 1)
        self.assertIn(f"{spaced}:3", err)

    def test_a_list_of_three_numbers_in_square_brackets_changed_beside_a_source_change_is_a_pin(self):
        self.repo.commit_files("Add\n\nA list.", {TEST_FILE: TUPLES + "const LIST: [usize; 3] = [1, 2, 3];\n"})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Change", {TEST_FILE: TUPLES + "const LIST: [usize; 3] = [4, 5, 6];\n", SOURCE: "pub fn a() { 1; }\n"})
        self.assertEqual(self.repo.check("--base", base)[0], 1)

    def test_a_named_field_holding_a_bare_list_changed_beside_a_source_change_is_a_pin(self):
        self.repo.commit_files("Add\n\nA capture.", {TEST_FILE: TUPLES + CAPTURE})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Change", {TEST_FILE: TUPLES + CAPTURE.replace("494_459", "494_460"), SOURCE: "pub fn a() { 1; }\n"})
        code, _, err = self.repo.check("--base", base)
        self.assertEqual(code, 1)
        self.assertIn(f"{TEST_FILE}:", err)

    def test_a_named_field_holding_a_bare_list_changed_in_a_commit_with_no_body_is_a_pin(self):
        self.repo.commit_files("Add\n\nA capture.", {TEST_FILE: TUPLES + CAPTURE})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Change", {TEST_FILE: TUPLES + CAPTURE.replace("494_459", "494_460")})
        code, _, err = self.repo.check("--base", base)
        self.assertEqual(code, 1)
        self.assertIn("no message body", err)

    def test_a_three_number_call_inside_a_string_changed_beside_a_source_change_is_not_a_pin(self):
        self.repo.commit_files("Add\n\nA string.", {TEST_FILE: TUPLES + 'const CALL: &str = "f(1, 2, 3)";\n'})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Change", {TEST_FILE: TUPLES + 'const CALL: &str = "f(4, 5, 6)";\n', SOURCE: "pub fn a() { 1; }\n"})
        self.assertEqual(self.repo.check("--base", base)[0], 0)

    def test_a_parenthesized_triple_changed_beside_a_source_change_is_a_pin_after_a_bracket_and_a_string(self):
        before = 'const LIST: [usize; 2] = [1, 2];\nconst CALL: &str = "[";\nconst PIN: (usize, usize, usize) = (1, 2, 3);\n'
        self.repo.commit_files("Add\n\nA triple.", {TEST_FILE: TUPLES + before})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Change", {TEST_FILE: TUPLES + before.replace("(1, 2, 3)", "(4, 5, 6)"), SOURCE: "pub fn a() { 1; }\n"})
        self.assertEqual(self.repo.check("--base", base)[0], 1)

    def test_a_parenthesized_triple_in_a_table_in_square_brackets_changed_beside_a_source_change_is_a_pin(self):
        before = 'const TABLE: [(&str, (usize, usize, usize)); 1] = [\n    ("a", (1, 2, 3)),\n];\n'
        self.repo.commit_files("Add\n\nA table.", {TEST_FILE: TUPLES + before})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Change", {TEST_FILE: TUPLES + before.replace("(1, 2, 3)", "(4, 5, 6)"), SOURCE: "pub fn a() { 1; }\n"})
        code, _, err = self.repo.check("--base", base)
        self.assertEqual(code, 1)
        self.assertIn(f"{TEST_FILE}:", err)

    def test_a_string_continued_over_a_line_with_a_backslash_does_not_hide_the_pins_after_it(self):
        before = 'const TEXT: &str = "a \\\nb";\nconst PIN: (usize, usize, usize) = (1, 2, 3);\nconst END: &str = "z";\n'
        self.repo.commit_files("Add\n\nA triple.", {TEST_FILE: TUPLES + before})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Change", {TEST_FILE: TUPLES + before.replace("(1, 2, 3)", "(4, 5, 6)"), SOURCE: "pub fn a() { 1; }\n"})
        self.assertEqual(self.repo.check("--base", base)[0], 1)

    def test_a_comment_with_an_unclosed_bracket_does_not_hide_a_pin_after_it(self):
        before = "// an open [ here\nconst PIN: (usize, usize, usize) = (1, 2, 3);\n"
        self.repo.commit_files("Add\n\nA triple.", {TEST_FILE: TUPLES + before})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Change", {TEST_FILE: TUPLES + before.replace("(1, 2, 3)", "(4, 5, 6)"), SOURCE: "pub fn a() { 1; }\n"})
        self.assertEqual(self.repo.check("--base", base)[0], 1)

    def assert_a_form_before_a_pin_does_not_hide_it(self, form):
        before = form + 'const PIN: (usize, usize, usize) = (1, 2, 3);\nconst END: &str = "z";\n'
        self.repo.commit_files("Add\n\nA triple.", {TEST_FILE: TUPLES + before})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Change", {TEST_FILE: TUPLES + before.replace("(1, 2, 3)", "(4, 5, 6)"), SOURCE: "pub fn a() { 1; }\n"})
        self.assertEqual(self.repo.check("--base", base)[0], 1)

    def test_a_raw_string_with_an_odd_number_of_inner_quotes_does_not_hide_a_pin_after_it(self):
        self.assert_a_form_before_a_pin_does_not_hide_it('const TEXT: &str = r#"say "hi"#;\n')

    def test_a_raw_string_ending_in_a_backslash_does_not_hide_a_pin_after_it(self):
        self.assert_a_form_before_a_pin_does_not_hide_it('const TEXT: &str = r"C:\\";\n')

    def test_a_block_comment_holding_a_quote_does_not_hide_a_pin_after_it(self):
        self.assert_a_form_before_a_pin_does_not_hide_it('/* say "hi */\n')

    def test_a_nested_block_comment_holding_a_quote_does_not_hide_a_pin_after_it(self):
        self.assert_a_form_before_a_pin_does_not_hide_it('/* outer /* inner */ say " */\n')

    def test_a_byte_string_and_a_raw_byte_string_do_not_hide_a_pin_after_them(self):
        self.assert_a_form_before_a_pin_does_not_hide_it('const A: &[u8] = b"\\"";\nconst B: &[u8] = br#"say "hi"#;\n')

    def test_a_char_literal_holding_a_quote_does_not_hide_a_pin_after_it(self):
        self.assert_a_form_before_a_pin_does_not_hide_it("const A: char = '\"';\nconst B: u8 = b'\"';\nconst C: char = '\\'';\n")

    def test_a_lifetime_is_not_a_char_literal_and_does_not_hide_a_pin_after_it(self):
        self.assert_a_form_before_a_pin_does_not_hide_it("fn first<'a>(x: &'a str) -> &'a str { x }\n")

    def test_a_triple_inside_a_raw_string_that_holds_a_quote_and_a_hash_is_not_a_pin(self):
        before = 'const CALL: &str = r##"a "# f(1, 2, 3) "##;\n'
        self.repo.commit_files("Add\n\nA string.", {TEST_FILE: TUPLES + before})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Change", {TEST_FILE: TUPLES + before.replace("(1, 2, 3)", "(4, 5, 6)"), SOURCE: "pub fn a() { 1; }\n"})
        self.assertEqual(self.repo.check("--base", base)[0], 0)

    def test_a_failure_lists_every_path_outside_the_tests_trees(self):
        self.repo.commit_files("Re-pin", {TEST_FILE: TUPLES.replace("12", "13"), SOURCE: "pub fn b() {}\n", "docs/a.md": "a\n"})
        err = self.verdict()[2]
        self.assertIn("crates/compiler/src/lib.rs, docs/a.md", err)

    def test_a_number_tuple_changed_under_another_crates_tests_beside_a_source_change_is_not_a_pin(self):
        self.repo.commit_files("Add\n\nA span row.", {OTHER_TESTS_FILE: TUPLES})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Change a span", {OTHER_TESTS_FILE: TUPLES.replace("12", "13"), SOURCE: "pub fn a() { 1; }\n"})
        self.assertEqual(self.repo.check("--base", base)[0:3:2], (0, ""))

    def test_the_same_change_under_the_pinned_package_beside_a_source_change_is_still_refused(self):
        self.repo.commit_files("Change a pin", {TEST_FILE: TUPLES.replace("12", "13"), SOURCE: "pub fn a() { 1; }\n"})
        code, _, err = self.verdict()
        self.assertEqual(code, 1)
        self.assertIn(f"{TEST_FILE}:3", err)
        self.assertIn("a path outside crates/*/tests/**: crates/compiler/src/lib.rs", err)

    def test_the_legacy_tables_of_the_pinned_package_are_still_read_beside_a_source_change(self):
        self.repo.commit_files("Re-pin the cap", {CAPS: CAPS_ROWS.replace("62869", "62870"), SOURCE: "pub fn a() { 1; }\n"})
        self.assertIn(f"{CAPS}: row baseline - typed normal", self.verdict()[2])
        self.repo.git("reset", "-q", "--hard", self.base)
        self.repo.commit_files("Re-bless the digest", {MIR: MIR_ROWS.replace("a3650a2e2083a52a", "ffffffffffffffff"), SOURCE: "pub fn a() { 1; }\n"})
        self.assertIn(f"{MIR}: row alias normal checks.rill#Startup", self.verdict()[2])

    def test_a_legacy_table_under_another_crates_tests_is_not_read(self):
        other = "crates/cli/tests/m5/legacy-caps.tsv"
        self.repo.commit_files("Add\n\nA table.", {other: CAPS_ROWS})
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit_files("Change a row", {other: CAPS_ROWS.replace("62869", "62870"), SOURCE: "pub fn a() { 1; }\n"})
        self.assertEqual(self.repo.check("--base", base)[0], 0)

    def test_the_tree_that_holds_pins_follows_the_package_the_re_pin_tool_reads(self):
        with patch.object(repin, "PACKAGE", "cli"):
            self.repo.commit_files("Add\n\nA span row.", {OTHER_TESTS_FILE: TUPLES})
            base = self.repo.git("rev-parse", "HEAD")
            self.repo.commit_files("Change", {OTHER_TESTS_FILE: TUPLES.replace("12", "13"), SOURCE: "pub fn a() { 1; }\n"})
            self.assertEqual(self.repo.check("--base", base)[0], 1)
            self.repo.git("reset", "-q", "--hard", base)
            self.repo.commit_files("Change", {TEST_FILE: TUPLES.replace("12", "13"), SOURCE: "pub fn a() { 1; }\n"})
            self.assertEqual(self.repo.check("--base", base)[0], 0)


class RangeTests(unittest.TestCase):
    def setUp(self):
        self.repo = Repository(self)
        self.repo.commit_files("Start\n\nThe starting files.", {TEST_FILE: TUPLES})
        self.repo.git("update-ref", "refs/remotes/origin/main", "HEAD")

    def test_the_default_range_starts_at_the_merge_base_with_origin_main(self):
        self.repo.git("checkout", "-q", "-b", "work")
        self.repo.commit_files("Re-pin", {TEST_FILE: TUPLES.replace("12", "13")})
        code, _, err = self.repo.check()
        self.assertEqual(code, 1)
        self.assertIn("Re-pin", err)

    def test_the_range_is_empty_on_origin_main_itself(self):
        code, out, err = self.repo.check()
        self.assertEqual((code, err), (0, ""))
        self.assertIn("0 commit(s)", out)

    def test_base_and_head_select_one_historical_commit(self):
        bad = self.repo.commit_files("Re-pin", {TEST_FILE: TUPLES.replace("12", "13")})
        self.repo.commit_files("Fine\n\nA file.", {"crates/compiler-tests/tests/m5/b.rs": "fn b() {}\n"})
        self.assertEqual(self.repo.check()[0], 1)
        self.assertEqual(self.repo.check("--base", f"{bad}^", "--head", bad)[0], 1)
        self.assertEqual(self.repo.check("--base", bad, "--head", "HEAD")[0], 0)

    def test_head_alone_starts_at_the_merge_base_of_origin_main_and_that_head(self):
        self.repo.git("checkout", "-q", "-b", "other")
        bad = self.repo.commit_files("Re-pin", {TEST_FILE: TUPLES.replace("12", "13")})
        self.repo.git("checkout", "-q", "main")
        self.repo.commit_files("Fine\n\nA file.", {"crates/compiler-tests/tests/m5/b.rs": "fn b() {}\n"})
        self.repo.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.repo.git("checkout", "-q", "other")
        self.repo.git("checkout", "-q", "main")
        self.assertEqual(self.repo.check("--head", bad)[0], 1)

    def test_head_alone_starts_after_origin_main_when_the_checkout_is_behind_it(self):
        self.repo.git("checkout", "-q", "-b", "behind")
        self.repo.git("checkout", "-q", "main")
        self.repo.commit_files("Re-pin", {TEST_FILE: TUPLES.replace("12", "13")})
        self.repo.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.repo.commit_files("Fine\n\nA file.", {"crates/compiler-tests/tests/m5/b.rs": "fn b() {}\n"})
        ahead = self.repo.git("rev-parse", "HEAD")
        self.repo.git("checkout", "-q", "behind")
        code, out, err = self.repo.check("--head", ahead)
        self.assertEqual((code, err), (0, ""))
        self.assertIn("1 commit(s)", out)

    def test_a_missing_origin_main_stops_with_a_message(self):
        self.repo.git("update-ref", "-d", "refs/remotes/origin/main")
        with self.assertRaises(SystemExit) as stopped:
            self.repo.check()
        self.assertIn("no merge base of origin/main and HEAD", str(stopped.exception))


if __name__ == "__main__":
    unittest.main()
