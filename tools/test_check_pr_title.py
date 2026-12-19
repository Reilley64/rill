from contextlib import redirect_stderr, redirect_stdout
import io
import os
import unittest
from unittest.mock import patch

import check_pr_title as check


class AcceptedTitleTests(unittest.TestCase):
    def test_a_type_and_description_is_accepted(self):
        self.assertIsNone(check.problem("feat: run expectations through rill test"))

    def test_every_conventional_commits_type_is_accepted(self):
        for kind in ["feat", "fix", "docs", "style", "refactor", "perf", "test", "build", "ci", "chore", "revert"]:
            with self.subTest(kind=kind):
                self.assertIsNone(check.problem(f"{kind}: a change"))

    def test_a_scope_is_accepted(self):
        self.assertIsNone(check.problem("docs(research): recover two research notes"))
        self.assertIsNone(check.problem("fix(compiler-tests): pin the cap"))

    def test_a_breaking_marker_is_accepted_with_and_without_a_scope(self):
        self.assertIsNone(check.problem("feat!: drop the old flag"))
        self.assertIsNone(check.problem("feat(cli)!: drop the old flag"))

    def test_a_trailing_pull_request_number_is_part_of_the_description(self):
        self.assertIsNone(check.problem("ci: request both macOS profiles with a PR label (#85)"))

    def test_a_colon_in_the_description_is_accepted(self):
        self.assertIsNone(check.problem("feat: M6 slice 2: expectations run through rill test"))


class RefusedTitleTests(unittest.TestCase):
    def test_a_title_without_a_type_is_refused(self):
        self.assertIsNotNone(check.problem("M6.2: Run expectations through rill test"))
        self.assertIsNotNone(check.problem("Run expectations through rill test"))

    def test_a_type_outside_the_list_is_refused(self):
        for kind in ["merge", "feature", "wip", "M6"]:
            with self.subTest(kind=kind):
                self.assertIsNotNone(check.problem(f"{kind}: a change"))

    def test_an_upper_case_type_is_refused(self):
        self.assertIsNotNone(check.problem("Feat: a change"))
        self.assertIsNotNone(check.problem("FIX: a change"))

    def test_an_empty_description_is_refused(self):
        for title in ["feat:", "feat: ", "feat(cli): ", "feat!:", "feat(cli)!:"]:
            with self.subTest(title=title):
                self.assertIsNotNone(check.problem(title))

    def test_an_empty_title_is_refused(self):
        self.assertIsNotNone(check.problem(""))
        self.assertIsNotNone(check.problem("   "))

    def test_a_missing_space_after_the_colon_is_refused(self):
        self.assertIsNotNone(check.problem("feat:a change"))

    def test_leading_and_trailing_space_is_refused(self):
        for title in [" feat: a change", "feat: a change ", "feat:  a change", "\tfeat: a change", "feat: a change\n"]:
            with self.subTest(title=title):
                self.assertIsNotNone(check.problem(title))

    def test_an_empty_scope_is_refused(self):
        self.assertIsNotNone(check.problem("feat(): a change"))

    def test_a_malformed_scope_is_refused(self):
        for title in ["feat(cli: a change", "feat(a b): a change", "feat(cli)(ide): a change", "feat (cli): a change"]:
            with self.subTest(title=title):
                self.assertIsNotNone(check.problem(title))

    def test_a_breaking_marker_before_the_scope_is_refused(self):
        self.assertIsNotNone(check.problem("feat!(cli): a change"))

    def test_a_title_over_several_lines_is_refused(self):
        self.assertIsNotNone(check.problem("feat: a change\nand another"))


class MainTests(unittest.TestCase):
    def run_main(self, environment):
        out, err = io.StringIO(), io.StringIO()
        with patch.dict(os.environ, environment, clear=True), redirect_stdout(out), redirect_stderr(err):
            code = check.main([])
        return code, out.getvalue(), err.getvalue()

    def test_an_accepted_title_in_the_environment_exits_zero(self):
        code, out, err = self.run_main({"TITLE": "fix(compiler): a change"})
        self.assertEqual((code, err), (0, ""))
        self.assertIn("fix(compiler): a change", out)

    def test_a_refused_title_exits_one_and_says_what_is_accepted(self):
        code, out, err = self.run_main({"TITLE": "M6.2: Run expectations"})
        self.assertEqual((code, out), (1, ""))
        self.assertIn("M6.2: Run expectations", err)
        for kind in check.TYPES:
            self.assertIn(kind, err)

    def test_a_missing_title_variable_exits_one(self):
        code, _, err = self.run_main({})
        self.assertEqual(code, 1)
        self.assertIn("TITLE", err)

    def test_a_title_with_shell_syntax_is_read_as_text(self):
        code, _, _ = self.run_main({"TITLE": "feat: $(touch pwned) `id` \"quoted\""})
        self.assertEqual(code, 0)


if __name__ == "__main__":
    unittest.main()
