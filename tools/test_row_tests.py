from contextlib import redirect_stderr, redirect_stdout
import io
from pathlib import Path
import tempfile
import unittest
from unittest import mock

import doctor
import row_tests

MATRIX = """| Row | Test | Outcome |
| --- | --- | --- |
| O1 | `o01_first` | Checked |
| K3 | none | Checked |
| `C12` | none | Checked |
| Other | none | not a row id |
"""


def run(*argv):
    out, err = io.StringIO(), io.StringIO()
    with redirect_stdout(out), redirect_stderr(err):
        code = row_tests.main(list(argv))
    return code, out.getvalue(), err.getvalue()


class RowTestsTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        (self.root / "matrix.md").write_text(MATRIX)
        self.tests = self.root / "tests"
        self.tests.mkdir()
        root_patch = mock.patch.object(row_tests, "ROOT", self.root)
        root_patch.start()
        self.addCleanup(root_patch.stop)

    def write(self, name, text):
        path = self.tests / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def mapping(self):
        rows = row_tests.matrix_rows((self.root / "matrix.md").read_text())
        tests = [
            *row_tests.source_tests(self.tests),
            *row_tests.ui_programs(self.root / "tests" / "ui"),
        ]
        return row_tests.row_tests(rows, tests)

    def test_rows_are_the_table_rows_whose_first_cell_is_an_id(self):
        rows = row_tests.matrix_rows(MATRIX)
        self.assertEqual(rows, {"O1": "o01", "K3": "k03", "C12": "c12"})

    def test_a_test_belongs_to_a_row_by_fn_name_or_by_file_and_directory_name(self):
        self.write("m5.rs", "#[test]\nfn o01_first() {}\n#[test]\nfn unrelated() {}\n")
        self.write("m5/k03_forms.rs", "#[test]\nfn anything() {}\n")
        self.write("m5/c12/mod.rs", "#[test]\npub fn anything_else() {}\n")
        self.assertEqual(self.mapping(), {
            "O1": ["m5.rs::o01_first"],
            "K3": ["m5/k03_forms.rs::anything"],
            "C12": ["m5/c12/mod.rs::anything_else"],
        })

    def test_a_prefix_matches_a_whole_segment_only(self):
        self.write("m5.rs", "#[test]\nfn o010_other() {}\n#[test]\nfn o1_unpadded() {}\n#[test]\nfn o01x() {}\n")
        self.assertEqual(self.mapping()["O1"], [])

    def test_attributes_around_test_count_and_ignore_does_not(self):
        self.write("m5.rs", (
            '#[cfg(all(target_arch = "aarch64"))]\n#[test]\n#[should_panic]\nfn o01_gated() {}\n'
            "#[test]\n#[ignore]\nfn o01_ignored() {}\n"
            "fn o01_helper() {}\n"
        ))
        self.assertEqual(self.mapping()["O1"], ["m5.rs::o01_gated"])

    def test_check_fails_naming_each_row_without_a_test(self):
        self.write("m5.rs", "#[test]\nfn o01_first() {}\n")
        code, out, err = run("check", str(self.root / "matrix.md"), str(self.tests))
        self.assertEqual(code, 1)
        self.assertIn("row K3 has no test: name one `k03_...`", err)
        self.assertIn("row C12 has no test", err)
        self.assertNotIn("row O1", err)

    def test_check_passes_when_every_row_has_a_test(self):
        self.write("m5.rs", "#[test]\nfn o01_first() {}\n#[test]\nfn k03_x() {}\n#[test]\nfn c12_x() {}\n")
        self.assertEqual(run("check", str(self.root / "matrix.md"), str(self.tests)), (0, "", ""))

    def test_a_matrix_with_no_row_is_an_error_not_a_pass(self):
        (self.root / "matrix.md").write_text("| Row |\n| --- |\n")
        with self.assertRaises(SystemExit):
            run("check", str(self.root / "matrix.md"), str(self.tests))

    def register(self, pending):
        return mock.patch.object(row_tests, "MATRICES", ((self.root / "matrix.md", self.tests, pending),))

    def test_check_fails_when_no_matrix_is_registered(self):
        with mock.patch.object(row_tests, "MATRICES", ()):
            code, _, err = run("check")
        self.assertEqual(code, 1)
        self.assertIn("no matrix is registered", err)

    def test_map_fails_when_no_matrix_is_registered(self):
        with mock.patch.object(row_tests, "MATRICES", ()):
            code, _, err = run("map")
        self.assertEqual(code, 1)
        self.assertIn("no matrix is registered", err)

    def test_check_passes_a_pending_row_that_has_no_test(self):
        self.write("m5.rs", "#[test]\nfn o01_first() {}\n#[test]\nfn k03_x() {}\n")
        with self.register({"C12": "no honest test yet"}):
            self.assertEqual(run("check"), (0, "", ""))

    def test_check_fails_a_row_that_is_neither_pending_nor_tested(self):
        self.write("m5.rs", "#[test]\nfn o01_first() {}\n")
        with self.register({"C12": "no honest test yet"}):
            code, _, err = run("check")
        self.assertEqual(code, 1)
        self.assertIn("row K3 has no test", err)
        self.assertNotIn("row C12", err)

    def test_check_fails_a_pending_row_that_has_a_test(self):
        self.write("m5.rs", "#[test]\nfn o01_first() {}\n#[test]\nfn k03_x() {}\n#[test]\nfn c12_x() {}\n")
        with self.register({"C12": "no honest test yet"}):
            code, _, err = run("check")
        self.assertEqual(code, 1)
        self.assertIn("row C12 is marked pending but has a test: remove the mark", err)
        self.assertNotIn("row O1", err)

    def test_check_fails_a_pending_mark_for_an_id_that_is_not_a_row(self):
        self.write("m5.rs", "#[test]\nfn o01_first() {}\n#[test]\nfn k03_x() {}\n#[test]\nfn c12_x() {}\n")
        with self.register({"Z9": "no such row"}):
            code, _, err = run("check")
        self.assertEqual(code, 1)
        self.assertIn("pending row Z9 is not a row of the matrix", err)

    def test_map_prints_a_pending_row_with_its_reason(self):
        self.write("m5.rs", "#[test]\nfn o01_first() {}\n#[test]\nfn k03_x() {}\n")
        with self.register({"C12": "no honest test yet"}):
            code, out, _ = run("map")
        self.assertEqual(code, 0)
        self.assertIn("| C12 | pending: no honest test yet |", out)
        self.assertIn("| O1 | `m5.rs::o01_first` |", out)

    def test_a_row_repeated_in_a_later_table_or_named_in_a_combined_cell_is_one_row(self):
        text = (
            "| # | Invariant |\n| --- | --- |\n| T1 | a |\n| T2 | b |\n| T3 | c |\n\n"
            "| Fault | Breaks |\n| --- | --- |\n| `fault-a` | T1 |\n\n"
            "| Rule | Path |\n| --- | --- |\n| T3 | x |\n| T1 | y |\n| T2, T3 | z |\n"
        )
        self.assertEqual(row_tests.matrix_rows(text), {"T1": "t01", "T2": "t02", "T3": "t03"})

    def test_map_prints_one_line_per_row(self):
        self.write("m5.rs", "#[test]\nfn o01_first() {}\n")
        code, out, _ = run("map", str(self.root / "matrix.md"), str(self.tests))
        self.assertEqual(code, 0)
        self.assertIn("| O1 | `m5.rs::o01_first` |", out)
        self.assertIn("| K3 | none |", out)

    def test_a_rill_program_counts_for_the_row_in_its_name(self):
        self.write("ui/fam/o01_first.rill", "//@ check-pass\nlet x = 1i32;\n")
        self.assertEqual(self.mapping()["O1"], ["tests/ui/fam/o01_first.rill::o01_first"])
        self.assertEqual(self.mapping()["K3"], [])

    def test_a_program_directory_counts_by_its_name_when_main_rill_is_there(self):
        self.write("ui/fam/k03_forms/main.rill", "//@ run-pass\n")
        self.write("ui/fam/k03_forms/k03_helper.rill", "// a module beside main.rill is not a test\n")
        self.assertEqual(self.mapping()["K3"], ["tests/ui/fam/k03_forms/main.rill::k03_forms"])

    def test_every_directive_the_runner_accepts_counts(self):
        for name, directive in [
            ("o01_a", "//@ check-pass"),
            ("o01_b", "//@ check-fail"),
            ("o01_c", "//@ run-pass"),
            ("o01_d", "//@ test-pass"),
            ("o01_e", "//@ test-fail"),
            ("o01_f", "//@ run-fail status=101"),
        ]:
            self.write(f"ui/fam/{name}.rill", f"{directive}\nlet x = 1i32;\n")
        self.assertEqual(len(self.mapping()["O1"]), 6)

    def test_files_the_runner_would_not_run_do_not_count(self):
        self.write("ui/fam/o01_no_directive.rill", "let x = 1i32;\n")
        self.write("ui/fam/o01_unknown_directive.rill", "//@ bogus\n")
        self.write("ui/fam/o01_bad_status.rill", "//@ run-fail status=x\n")
        self.write("ui/fam/o01_zero_status.rill", "//@ run-fail status=0\n")
        self.write("ui/fam/o01_plus_zero_status.rill", "//@ run-fail status=+0\n")
        self.write("ui/fam/o01_negative_zero_status.rill", "//@ run-fail status=-0\n")
        self.write("ui/fam/o01_padded_zero_status.rill", "//@ run-fail status=00\n")
        self.write("ui/fam/o01_status_too_large.rill", "//@ run-fail status=2147483648\n")
        self.write("ui/fam/o01_underscore_status.rill", "//@ run-fail status=1_0\n")
        self.write("ui/fam/o01_space_status.rill", "//@ run-fail status= 101\n")
        self.write("ui/fam/O01_upper.rill", "//@ check-pass\n")
        self.write("ui/fam/o01_X.rill", "//@ check-pass\n")
        self.write("ui/fam/o01-dash.rill", "//@ check-pass\n")
        self.write("ui/fam/o01_saved_only.stderr", "a saved report\n")
        self.write("ui/fam/c12_nodir/helper.rill", "//@ check-pass\n")
        self.write("ui/.hidden/o01_dot.rill", "//@ check-pass\n")
        self.write("ui/stray.rill", "//@ check-pass\n")
        self.assertEqual(self.mapping()["O1"], [])
        self.assertEqual(self.mapping()["C12"], [])

    def test_check_fails_a_pending_row_that_is_held_only_by_a_file(self):
        self.write("ui/fam/o01_first.rill", "//@ check-pass\n")
        with self.register({"O1": "no honest test yet"}):
            code, _, err = run("check")
        self.assertEqual(code, 1)
        self.assertIn("row O1 is marked pending but has a test: remove the mark", err)

    def test_map_counts_a_row_held_only_by_a_file(self):
        self.write("ui/fam/k03_first.rill", "//@ check-fail\n")
        code, out, _ = run("map", str(self.root / "matrix.md"), str(self.tests))
        self.assertEqual(code, 0)
        self.assertIn("| K3 | `tests/ui/fam/k03_first.rill::k03_first` |", out)


    def test_the_documentation_task_runs_the_check(self):
        tasks = doctor.tomllib.loads((doctor.ROOT / "mise.toml").read_text())["tasks"]
        self.assertIn("python tools/row_tests.py check", tasks["check:docs"]["run"])
        self.assertIn("check:docs", tasks["check"]["depends"])


if __name__ == "__main__":
    unittest.main()
