import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import cost
import cost_report
from test_cost import FAKE_WORKER, quiet_stdout

COST_PY = Path(cost.__file__).read_text()


def row(program, mode, analysis, outcome, work, entries, depth):
    return [program, mode, analysis, outcome, str(work), str(entries), str(depth)]


class CostReportTests(unittest.TestCase):
    def test_the_report_default_budget_matches_the_compiler_default_limits(self):
        source = (cost_report.ROOT / "crates" / "compiler" / "src" / "analysis.rs").read_text()
        default = source.split("impl Default for AnalysisLimits", 1)[1]
        for axis, field in (("work", "max_work"), ("entries", "max_entries"), ("depth", "max_depth")):
            found = re.search(rf"{field}: ([\d_]+)", default)
            self.assertIsNotNone(found, f"no {field} in AnalysisLimits::default")
            self.assertEqual(cost_report.BUDGET[axis], int(found.group(1).replace("_", "")))

    def test_the_first_and_closest_lines_name_only_programs_outside_the_list(self):
        head = [row("listed.rill", "run", "typed", "Checked", 1_600_000, 7, 3),
                row("plain.rill", "run", "typed", "Checked", 100_000, 7, 3)]
        text, _ = self.compare([], head, exceptions=[("listed.rill", "typed", "pinned")],
                               base_rev="b1", head_rev="h2")
        first, _, rest = text.partition("\n")
        self.assertIn("plain.rill", first)
        self.assertNotIn("listed.rill", first)
        closest = next(line for line in rest.splitlines() if "Closest to the limit" in line)
        self.assertIn("plain.rill", closest)
        self.assertNotIn("listed.rill", closest)

    def test_a_row_over_the_limit_in_test_mode_alone_fails(self):
        head = [row("a.rill", "test", "typed", "Checked", 1_600_000, 7, 3)]
        _, violations = self.compare([], head, base_rev="b1", head_rev="h2")
        self.assertEqual(len(violations), 1, violations)

    def test_a_program_new_at_the_head_counts_as_changed(self):
        head = [row("new.rill", "run", "typed", "Checked", 10, 7, 3)]
        text, _ = self.compare([], head, base_rev="b1", head_rev="h2")
        self.assertIn("1 of 1 programs changed", text)

    def test_a_whole_new_analysis_is_one_line_not_one_row_per_program(self):
        base = [row("a.rill", "run", "typed", "Checked", 10, 7, 3),
                row("b.rill", "run", "typed", "Checked", 10, 7, 3)]
        head = base + [row("a.rill", "run", "compilable", "Compilable", 100, 7, 0),
                       row("b.rill", "run", "compilable", "Compilable", 100, 7, 0),
                       row("a.rill", "test", "testable", "Testable", 110, 8, 0),
                       row("b.rill", "test", "testable", "Testable", 110, 8, 0)]
        text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])
        self.assertIn("no change in 2 programs", text)
        self.assertIn(
            "- New analysis compilable: 2 new rows; the base measured no row of this analysis.",
            text,
        )
        self.assertIn(
            "- New analysis testable: 2 new rows; the base measured no row of this analysis.",
            text,
        )
        self.assertNotIn("| a.rill | run | compilable |", text)

    def test_a_program_without_a_base_row_of_a_measured_analysis_is_listed_as_new(self):
        base = [row("a.rill", "run", "typed", "Checked", 10, 7, 3),
                row("a.rill", "run", "compilable", "Compilable", 100, 7, 0)]
        head = base + [row("b.rill", "run", "typed", "Checked", 10, 7, 3),
                       row("b.rill", "run", "compilable", "Compilable", 100, 7, 0)]
        text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])
        self.assertIn("1 of 2 programs changed", text)
        self.assertIn(
            "| b.rill | run | compilable | new \u2192 Compilable | - \u2192 100 | - \u2192 7 | - \u2192 0 |",
            text,
        )

    def test_a_new_analysis_row_over_the_margin_still_fails(self):
        base = [row("a.rill", "run", "typed", "Checked", 10, 7, 3)]
        head = base + [row("a.rill", "run", "compilable", "Compilable", 1_600_000, 7, 0)]
        _, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
        self.assertEqual(len(violations), 1, violations)
        self.assertIn("a.rill run compilable: work 1600000 exceeds 1,500,000", violations[0])

    def test_a_new_analysis_row_at_resource_limit_still_fails(self):
        base = [row("a.rill", "run", "typed", "Checked", 10, 7, 3)]
        head = base + [row("a.rill", "run", "testable", "ResourceLimit", 900, 7, 0)]
        _, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
        self.assertEqual(len(violations), 1, violations)
        self.assertIn("a.rill run testable: outcome ResourceLimit", violations[0])

    def test_an_exception_naming_a_rule_analysis_is_honoured(self):
        base = [row("a.rill", "run", "typed", "Checked", 10, 7, 3)]
        head = base + [row("a.rill", "run", "compilable", "ResourceLimit", 900, 7, 0)]
        text, violations = self.compare(
            base, head,
            exceptions=[("a.rill", "compilable", "pinned")],
            base_rev="b1", head_rev="h2",
        )
        self.assertEqual(violations, [])
        self.assertIn("Listed: a.rill compilable:", text)

    def test_a_changed_rule_row_shows_its_cost_move_like_any_other_analysis(self):
        base = [row("a.rill", "run", "compilable", "Compilable", 100, 7, 0),
                row("b.rill", "run", "testable", "Testable", 200, 8, 0)]
        head = [row("a.rill", "run", "compilable", "Compilable", 110, 7, 0),
                row("b.rill", "run", "testable", "Testable", 200, 8, 0)]
        text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])
        self.assertIn("1 of 2 programs changed", text)
        self.assertIn(
            "| a.rill | run | compilable | Compilable | 100 \u2192 110 (+10) | 7 | 0 |",
            text,
        )
        self.assertNotIn("| b.rill ", text)

    def test_a_changed_rule_outcome_is_shown_like_any_other_analysis(self):
        base = [row("a.rill", "run", "testable", "Testable", 200, 8, 0)]
        head = [row("a.rill", "run", "testable", "Incomplete", 210, 8, 0)]
        text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])
        self.assertIn("1 of 1 programs changed", text)
        self.assertIn(
            "| a.rill | run | testable | Testable \u2192 Incomplete | 200 \u2192 210 (+10) | 8 | 0 |",
            text,
        )

    def test_a_listed_program_with_no_answer_at_the_head_still_fails(self):
        _, violations = self.compare(
            [], [], head_unanswered=[("a.rill", "panic: x")],
            exceptions=[("a.rill", "typed", "pinned")], base_rev="b1", head_rev="h2",
        )
        self.assertEqual(len(violations), 1, violations)
        self.assertIn("a.rill: no answer at the head", violations[0])

    def test_a_listed_row_exactly_at_the_limit_is_back_within(self):
        head = [row("a.rill", "run", "typed", "Checked", 1_500_000, 150_000, 48)]
        text, violations = self.compare([], head, exceptions=[("a.rill", "typed", "pinned")],
                                        base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])
        self.assertIn("Listed: a.rill typed: back within the limit", text)

    def test_changed_rows_are_ordered_by_the_relative_rise_in_work(self):
        base = [row("a.rill", "run", "typed", "Checked", 100, 7, 3),
                row("b.rill", "run", "typed", "Checked", 100, 7, 3)]
        head = [row("a.rill", "run", "typed", "Checked", 300, 7, 3),
                row("b.rill", "run", "typed", "Checked", 110, 7, 3)]
        text, _ = self.compare(base, head, base_rev="b1", head_rev="h2")
        table = [line for line in text.splitlines()
                 if line.startswith("| ") and not line.startswith(("| Program", "| ---"))]
        self.assertEqual([line.split("|")[1].strip() for line in table], ["a.rill", "b.rill"])

    def compare(self, base_rows, head_rows, head_unanswered=(), **kwargs):
        return cost_report.compare(
            base_rows, head_rows, list(head_unanswered), **kwargs
        )

    def test_no_change_writes_the_limits_line_and_says_no_change(self):
        rows = [
            row("a.rill", "run", "typed", "Checked", 10, 7, 3),
            row("a.rill", "run", "graph", "Incomplete", 5, 4, 2),
            row("a.rill", "test", "typed", "Checked", 10, 7, 3),
            row("a.rill", "test", "graph", "Incomplete", 5, 4, 2),
            row("b.rill", "run", "typed", "Checked", 20, 8, 4),
        ]
        text, violations = self.compare(rows, rows, base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])
        self.assertIn("1,500,000 work", text)
        self.assertIn("150,000 entries", text)
        self.assertIn("depth 48", text)
        self.assertIn("no change in 2 programs (base b1, head h2)", text)
        self.assertIn(
            "highest outside the list: work b.rill (20), entries b.rill (8), depth b.rill (4)",
            text,
        )
        self.assertNotIn("| a.rill |", text)

    def test_the_first_two_lines_are_separated_by_a_blank_line(self):
        base = [row("a.rill", "run", "typed", "Checked", 10, 7, 3)]
        changed = [row("a.rill", "run", "typed", "Checked", 12, 7, 3)]
        for head in (base, changed):
            with self.subTest(head=head[0][4]):
                text, _ = self.compare(base, head, base_rev="b1", head_rev="h2")
                lines = text.splitlines()
                self.assertTrue(lines[0].startswith("Compiler cost: limit"), lines[0])
                self.assertEqual(lines[1], "", "Markdown joins the first two lines into one paragraph")
                self.assertTrue(lines[2].startswith("Compiler cost:"), lines[2])

    def test_a_moved_cost_appears_with_old_and_new_and_does_not_fail(self):
        base = [
            row("a.rill", "run", "typed", "Checked", 10, 7, 3),
            row("a.rill", "run", "graph", "Incomplete", 5, 4, 2),
            row("a.rill", "test", "typed", "Checked", 10, 7, 3),
            row("a.rill", "test", "graph", "Incomplete", 5, 4, 2),
        ]
        head = [
            row("a.rill", "run", "typed", "Checked", 12, 7, 3),
            row("a.rill", "run", "graph", "Incomplete", 5, 4, 2),
            row("a.rill", "test", "typed", "Checked", 10, 7, 3),
            row("a.rill", "test", "graph", "Incomplete", 5, 4, 2),
        ]
        text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])
        self.assertIn("| Program | Mode | Analysis | Outcome | Work | Entries | Depth |", text)
        self.assertIn("| a.rill | run | typed | Checked | 10 \u2192 12 (+2) | 7 | 3 |", text)
        self.assertNotIn("| a.rill | test |", text)
        self.assertIn("1 of 1 programs changed (base b1, head h2)", text)

    def test_a_program_over_the_margin_on_an_axis_fails_and_is_named(self):
        over = (("work", 1_500_001, 7, 3), ("entries", 10, 150_001, 3), ("depth", 10, 7, 49))
        for axis, work, entries, depth in over:
            with self.subTest(axis=axis):
                base = [row("a.rill", "run", "typed", "Checked", 10, 7, 3)]
                head = [row("a.rill", "run", "typed", "Checked", work, entries, depth)]
                text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
                self.assertTrue(violations, f"over the {axis} limit did not fail")
                self.assertIn("a.rill", "\n".join(violations))
                self.assertIn(axis, "\n".join(violations))

    def test_a_program_exactly_at_the_margin_passes(self):
        base = [row("a.rill", "run", "typed", "Checked", 10, 7, 3)]
        head = [row("a.rill", "run", "typed", "Checked", 1_500_000, 150_000, 48)]
        text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])

    def test_a_program_with_an_answer_at_the_base_and_none_at_the_head_fails(self):
        base = [row("a.rill", "run", "typed", "Checked", 10, 7, 3)]
        text, violations = self.compare(
            base, [], head_unanswered=[("a.rill", "missing file")], base_rev="b1", head_rev="h2"
        )
        self.assertEqual(len(violations), 1, violations)
        self.assertIn("a.rill", violations[0])
        self.assertIn("missing file", violations[0])
        self.assertIn("a.rill", text)

    def test_no_answer_at_the_base_with_an_answer_at_the_head_does_not_fail(self):
        head = [row("a.rill", "run", "typed", "Checked", 10, 7, 3)]
        text, violations = self.compare(
            [], head, base_rev="b1", head_rev="h2"
        )
        self.assertEqual(violations, [])

    def test_an_unlisted_program_whose_outcome_becomes_resource_limit_fails_under_the_margin(self):
        base = [row("a.rill", "run", "typed", "Checked", 10, 7, 3)]
        head = [row("a.rill", "run", "typed", "ResourceLimit", 500_000, 7, 3)]
        text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
        self.assertTrue(
            any("ResourceLimit" in violation and "a.rill" in violation for violation in violations),
            violations,
        )

    def test_a_load_that_stops_at_a_limit_fails_and_a_load_refused_for_the_source_does_not(self):
        base = [row("a.rill", "run", "typed", "Checked", 10, 7, 3)]
        for outcome, fails in (("ResourceLimit:-", True), ("SourceRejected:R0400", False)):
            with self.subTest(outcome=outcome):
                head = [row("a.rill", "run", "load", outcome, "-", "-", "-")]
                text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
                self.assertEqual(bool(violations), fails, violations)

    def test_figures_then_a_load_refusal_is_a_changed_outcome_shown_first_and_passes(self):
        base = [
            row("a.rill", "run", "typed", "Checked", 10, 7, 3),
            row("a.rill", "run", "graph", "Incomplete", 5, 4, 2),
        ]
        head = [row("a.rill", "run", "load", "SourceRejected:R0400", "-", "-", "-")]
        text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])
        self.assertIn("Checked", text)
        rows = [line for line in text.splitlines() if line.startswith("| a.rill ")]
        self.assertTrue(rows, "the load refusal is not in the table")

    def test_a_changed_outcome_is_shown_before_a_larger_cost_rise_when_its_own_work_rises_less_or_falls(self):
        # z.rill's outcome changes while its work rises by less than a.rill's or falls; only the
        # changed-outcome keys put it first, and its name sorts last so no tie-break can hide that.
        for new_work in (150, 50):
            with self.subTest(work=new_work):
                base = [
                    row("a.rill", "run", "typed", "Checked", 10, 7, 3),
                    row("z.rill", "run", "typed", "Incomplete", 100, 7, 3),
                ]
                head = [
                    row("a.rill", "run", "typed", "Checked", 700, 7, 3),
                    row("z.rill", "run", "typed", "Checked", new_work, 7, 3),
                ]
                text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
                self.assertEqual(violations, [])
                rows = [line for line in text.splitlines() if line.startswith("| a.rill ") or line.startswith("| z.rill ")]
                self.assertEqual(len(rows), 2, rows)
                self.assertLess(text.index(next(line for line in rows if line.startswith("| z.rill "))),
                                text.index(next(line for line in rows if line.startswith("| a.rill "))))

    def test_a_collapsed_changed_outcome_row_is_shown_before_a_larger_cost_rise(self):
        base = [
            row("a.rill", "run", "typed", "Checked", 10, 7, 3),
            row("z.rill", "run", "typed", "Incomplete", 100, 7, 3),
            row("z.rill", "test", "typed", "Incomplete", 100, 7, 3),
        ]
        head = [
            row("a.rill", "run", "typed", "Checked", 700, 7, 3),
            row("z.rill", "run", "typed", "Checked", 50, 7, 3),
            row("z.rill", "test", "typed", "Checked", 50, 7, 3),
        ]
        text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])
        rows = [line for line in text.splitlines() if line.startswith("| a.rill ") or line.startswith("| z.rill ")]
        self.assertIn("| z.rill | both |", "\n".join(rows), rows)
        self.assertLess(text.index(next(line for line in rows if line.startswith("| z.rill "))),
                        text.index(next(line for line in rows if line.startswith("| a.rill "))))

    def test_a_load_refusal_is_shown_before_another_changed_outcome_with_the_same_infinite_rise(self):
        # Both rows rise infinitely (figures to none and back); only the shape-changed key
        # puts the refusal first, as a changed outcome shown first requires.
        base = [
            row("a.rill", "run", "graph", "Incomplete", 5, 4, 2),
            row("z.rill", "run", "typed", "Checked", 10, 7, 3),
        ]
        head = [
            row("a.rill", "run", "typed", "Checked", 10, 7, 3),
            row("z.rill", "run", "load", "SourceRejected:R0400", "-", "-", "-"),
        ]
        text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])
        rows = [line for line in text.splitlines() if line.startswith("| a.rill ") or line.startswith("| z.rill ")]
        self.assertLess(text.index(next(line for line in rows if line.startswith("| z.rill "))),
                        text.index(next(line for line in rows if line.startswith("| a.rill "))))

    def test_a_listed_row_passes_and_is_named(self):
        rows = [row("a.rill", "run", "graph", "ResourceLimit", 10, 7, 3)]
        text, violations = self.compare(rows, rows, base_rev="b1", head_rev="h2")
        self.assertTrue(violations, "an unlisted ResourceLimit row must fail")
        text, violations = self.compare(
            rows, rows,
            exceptions=[("a.rill", "graph", "the test asserts the limit itself")],
            base_rev="b1", head_rev="h2",
        )
        self.assertEqual(violations, [])
        self.assertIn("a.rill", text)
        self.assertIn("the test asserts the limit itself", text)

    def test_a_listed_programs_other_analysis_stays_checked(self):
        base = [
            row("a.rill", "run", "typed", "Checked", 10, 7, 3),
            row("a.rill", "run", "graph", "Checked", 5, 7, 2),
        ]
        head = [
            row("a.rill", "run", "typed", "Checked", 1_600_000, 7, 3),
            row("a.rill", "run", "graph", "Checked", 5, 150_001, 2),
        ]
        text, violations = self.compare(
            base, head, exceptions=[("a.rill", "typed", "listed")], base_rev="b1", head_rev="h2"
        )
        self.assertTrue(any("graph" in violation for violation in violations), violations)
        self.assertFalse(any("typed" in violation for violation in violations), violations)

    def test_a_listed_row_back_within_the_limit_is_reported(self):
        base = [row("a.rill", "run", "graph", "ResourceLimit", 900_000, 7, 3)]
        head = [row("a.rill", "run", "graph", "Checked", 10, 7, 3)]
        text, violations = self.compare(
            base, head, exceptions=[("a.rill", "graph", "listed")], base_rev="b1", head_rev="h2"
        )
        self.assertEqual(violations, [])
        self.assertIn("back within the limit", text)

    def test_an_exception_naming_an_unmeasured_program_or_analysis_is_reported_not_fatal(self):
        rows = [row("a.rill", "run", "typed", "Checked", 10, 7, 3)]
        text, violations = self.compare(
            rows, rows,
            exceptions=[("ghost.rill", "typed", "gone"), ("a.rill", "graph", "never measured")],
            base_rev="b1", head_rev="h2",
        )
        self.assertEqual(violations, [])
        self.assertIn("ghost.rill", text)
        self.assertIn("a.rill graph", text)

    def test_a_removed_program_is_named_and_does_not_fail(self):
        rows = [row("a.rill", "run", "typed", "Checked", 10, 7, 3)]
        text, violations = self.compare(rows, rows, removed=["b.rill"], base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])
        self.assertIn("b.rill", text)

    def test_modes_that_agree_collapse_into_one_both_row_and_modes_that_do_not_stay_apart(self):
        base = [
            row("a.rill", "run", "typed", "Checked", 10, 7, 3),
            row("a.rill", "test", "typed", "Checked", 10, 7, 3),
        ]
        agreeing = [
            row("a.rill", "run", "typed", "Checked", 12, 7, 3),
            row("a.rill", "test", "typed", "Checked", 12, 7, 3),
        ]
        text, _ = self.compare(base, agreeing, base_rev="b1", head_rev="h2")
        self.assertIn("| a.rill | both | typed | Checked | 10 \u2192 12 (+2) | 7 | 3 |", text)
        differing = [
            row("a.rill", "run", "typed", "Checked", 12, 7, 3),
            row("a.rill", "test", "typed", "Checked", 13, 7, 3),
        ]
        text, _ = self.compare(base, differing, base_rev="b1", head_rev="h2")
        self.assertIn("| a.rill | run | typed | Checked | 10 \u2192 12 (+2) | 7 | 3 |", text)
        self.assertIn("| a.rill | test | typed | Checked | 10 \u2192 13 (+3) | 7 | 3 |", text)
        self.assertNotIn("both", text)

    def test_the_report_names_the_row_closest_to_the_limit(self):
        rows = [
            row("a.rill", "run", "typed", "Checked", 600_000, 7, 3),
            row("b.rill", "run", "typed", "Checked", 10, 140_000, 3),
        ]
        text, violations = self.compare(rows, rows, base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])
        self.assertIn("Closest to the limit: b.rill, 70.0% of the entries budget (fails above 75%).", text)

    def test_a_vanished_graph_row_is_a_changed_outcome_not_a_missing_answer(self):
        base = [
            row("a.rill", "run", "typed", "Checked", 10, 7, 3),
            row("a.rill", "run", "graph", "Incomplete", 5, 4, 2),
        ]
        head = [row("a.rill", "run", "typed", "Checked", 10, 7, 3)]
        text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])
        self.assertIn("| a.rill | run | graph | Incomplete \u2192 - | 5 \u2192 - | 4 \u2192 - | 2 \u2192 - |", text)

    def test_a_panic_in_one_mode_fails_the_program_whose_other_mode_survives(self):
        base = [
            row("a.rill", "run", "typed", "Checked", 10, 7, 3),
            row("a.rill", "test", "typed", "Checked", 10, 7, 3),
        ]
        head = [row("a.rill", "run", "typed", "Checked", 12, 7, 3)]
        text, violations = self.compare(
            base, head, head_unanswered=[("a.rill", "panic: the harness broke")],
            base_rev="b1", head_rev="h2",
        )
        self.assertEqual(len(violations), 1, violations)
        self.assertIn("a.rill", violations[0])
        self.assertIn("| a.rill | run | typed | Checked | 10 \u2192 12 (+2) | 7 | 3 |", text)

    def test_truncation_keeps_whole_rows_and_says_how_many_were_left_out(self):
        lines = ["header", "| Program | Mode | Analysis | Outcome | Work | Entries | Depth |", "| --- | --- | --- | --- | --- | --- | --- |"]
        lines.extend(f"| p{i:04d}.rill | run | typed | Checked | 1 | 2 | 3 |" for i in range(500))
        lines.extend(["- Listed: x (r)", "Failing:", "- y.rill run typed: work 800000 exceeds 750,000"])
        text = "\n".join(lines) + "\n"
        kept, omitted = cost_report.truncate(text, 4_000)
        self.assertLessEqual(len(kept.encode()), 4_000)
        self.assertIn("rows omitted", kept)
        self.assertEqual(omitted, 500 - sum(1 for line in kept.splitlines() if line.startswith("| p")))
        self.assertTrue(all(line.endswith("|") for line in kept.splitlines() if line.startswith("| p")))
        self.assertIn("- Listed: x (r)", kept)
        self.assertIn("- y.rill run typed: work 800000 exceeds 750,000", kept)

    def test_truncation_of_text_that_fits_is_the_text(self):
        self.assertEqual(cost_report.truncate("small\n", 100), ("small\n", 0))

    def test_the_table_and_the_lists_are_separated_by_blank_lines(self):
        base = [row("a.rill", "run", "typed", "Checked", 10, 7, 3), row("b.rill", "run", "typed", "Checked", 10, 7, 3)]
        head = [row("a.rill", "run", "typed", "Checked", 12, 7, 3), row("b.rill", "run", "typed", "Checked", 1_600_000, 7, 3)]
        text, _ = self.compare(
            base, head,
            exceptions=[("b.rill", "typed", "r")], removed=["c.rill"],
            base_rev="b1", head_rev="h2",
        )
        lines = text.splitlines()
        table_at = next(i for i, line in enumerate(lines) if line.startswith("| Program"))
        self.assertEqual(lines[table_at - 1], "")
        last_table = max(i for i, line in enumerate(lines) if line.startswith("|"))
        self.assertEqual(lines[last_table + 1], "")
        bullets = [line for line in lines if line.startswith("- ")]
        self.assertTrue(any(line.startswith("- Listed: b.rill") for line in bullets))
        self.assertTrue(any(line.startswith("- Removed from the corpus: c.rill") for line in bullets))
        self.assertTrue(any(line.startswith("- Closest to the limit:") for line in bullets))
        for line in lines:
            if line.startswith("Listed") or line.startswith("Removed") or line.startswith("Closest"):
                self.fail(f"an unbulleted list line breaks the Markdown: {line}")

    def test_a_program_with_no_answer_at_the_head_fails_even_when_the_base_had_none_either(self):
        text, violations = self.compare(
            [], [], head_unanswered=[("a.rill", "missing file")], base_rev="b1", head_rev="h2"
        )
        self.assertTrue(any("a.rill" in violation for violation in violations), violations)
        self.assertIn("a.rill", text)

    def test_a_load_refusal_is_one_changed_outcome_row_shown_first(self):
        base = [
            row("a.rill", "run", "typed", "Checked", 10, 7, 3),
            row("a.rill", "run", "graph", "Incomplete", 5, 4, 2),
            row("b.rill", "run", "typed", "Checked", 10, 7, 3),
        ]
        head = [
            row("a.rill", "run", "load", "SourceRejected:R0400", "-", "-", "-"),
            row("b.rill", "run", "typed", "Incomplete", 700_000, 7, 3),
        ]
        text, violations = self.compare(base, head, base_rev="b1", head_rev="h2")
        self.assertEqual(violations, [])
        rows = [line for line in text.splitlines() if line.startswith("| a.rill ") or line.startswith("| b.rill ")]
        self.assertEqual(len([line for line in rows if line.startswith("| a.rill ")]), 1, rows)
        refusal = next(line for line in rows if line.startswith("| a.rill "))
        self.assertIn("SourceRejected:R0400", refusal)
        self.assertIn("Checked", refusal)
        self.assertLess(text.index(refusal), text.index(next(line for line in rows if line.startswith("| b.rill "))))


class CostReportMainTests(unittest.TestCase):
    STATUS = "# comment\nprogram\tmode\tload\ttyped\tchecked\tincomplete\tsource_rejected\tresource_limit\truns\tslice\n"
    BROKEN_BUT_HELPING = (
        "import sys\n"
        "if '--help' in sys.argv:\n"
        "    print('usage: [--status FILE] ...')\n"
        "    sys.exit(0)\n"
        "raise RuntimeError('the base measurement broke')\n"
    )
    MEASURING_BASE = (
        "import sys\n"
        "from pathlib import Path\n"
        "argv = sys.argv[1:]\n"
        "if '--help' in argv:\n"
        "    print('usage: [--status FILE] [--out FILE]')\n"
        "    raise SystemExit(0)\n"
        "out = Path(argv[argv.index('--out') + 1])\n"
        "out.parent.mkdir(parents=True, exist_ok=True)\n"
        "out.write_text(\n"
        "    'program\\tmode\\tanalysis\\toutcome\\twork\\tentries\\tdepth\\n'\n"
        "    'keep.rill\\trun\\ttyped\\tChecked\\t{work}\\t7\\t3\\n'\n"
        ")\n"
        "raise SystemExit({exit})\n"
    )
    HEAD_TABLE = (
        "program\tmode\tanalysis\toutcome\twork\tentries\tdepth\n"
        "extra.rill\trun\tgraph\tIncomplete\t5\t4\t2\n"
        "extra.rill\trun\ttyped\tChecked\t10\t7\t3\n"
        "keep.rill\trun\tgraph\tIncomplete\t5\t4\t2\n"
        "keep.rill\trun\ttyped\tChecked\t12\t7\t3\n"
    )

    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="rill-cost-report-")).resolve()
        self.worker = self.root / "fake-worker"
        self.worker.write_text(FAKE_WORKER.format(python=sys.executable))
        self.worker.chmod(self.worker.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        (self.root / "prototypes").mkdir()
        status = self.root / "crates" / "compiler-tests" / "tests" / "m5"
        status.mkdir(parents=True)
        (status / "prototype-status.tsv").write_text(self.STATUS)
        self.git("init", "-q")
        self.git("config", "user.email", "test@example.com")
        self.git("config", "user.name", "test")

    def tearDown(self):
        shutil.rmtree(self.root, ignore_errors=True)

    def git(self, *args):
        result = subprocess.run(["git", "-C", str(self.root), *args], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def make_repo(self, measurement_in_base, base_cost_py=None, head_only_prototype=False):
        m5 = self.root / "crates" / "compiler-tests" / "tests"
        (self.root / "tests" / "cost").mkdir(parents=True)
        (self.root / "tests" / "cost" / "keep.rill").write_text("x")
        (self.root / "tests" / "cost" / "gone.rill").write_text("y")
        if measurement_in_base:
            self.write_measurement_files(base_cost_py)
        self.git("add", "-A")
        self.git("commit", "-qm", "base")
        base_rev = self.git("rev-parse", "HEAD").strip()
        (self.root / "tests" / "cost" / "gone.rill").unlink()
        (self.root / "tests" / "cost" / "extra.rill").write_text("z")
        if head_only_prototype:
            (self.root / "prototypes" / "head-only.rill").write_text("import std::log;\n")
            status = self.root / "crates" / "compiler-tests" / "tests" / "m5" / "prototype-status.tsv"
            status.write_text(self.STATUS + "prototypes/head-only.rill	run	ok	Checked	1	0	0	0	-	1\n")
        if not measurement_in_base:
            self.write_measurement_files()
        self.git("add", "-A")
        self.git("commit", "-qm", "head")
        out = self.root / "target" / "cost"
        out.mkdir(parents=True, exist_ok=True)
        (out / "cost.tsv").write_text(self.HEAD_TABLE)
        (out / "unanswered.tsv").write_text("")
        return base_rev

    def write_measurement_files(self, cost_py=None):
        (self.root / "tools").mkdir(exist_ok=True)
        (self.root / "tools" / "cost.py").write_text(cost_py if cost_py is not None else COST_PY)
        (self.root / "crates" / "compiler-tests" / "tests" / "m5.rs").write_text("mod cost;\n")
        (self.root / "crates" / "compiler-tests" / "tests" / "m5").mkdir(parents=True, exist_ok=True)
        (self.root / "crates" / "compiler-tests" / "tests" / "m5" / "cost.rs").write_text("// worker\n")
        (self.root / "crates" / "compiler-tests" / "tests" / "support").mkdir(parents=True, exist_ok=True)
        (self.root / "crates" / "compiler-tests" / "tests" / "support" / "pipeline.rs").write_text("// pipeline\n")

    def report(self, *extra):
        argv = [
            "--base", self.base_rev, "--bin", str(self.worker), "--jobs", "1",
            "--out", str(self.root / "target" / "cost" / "report.md"), *extra,
        ]
        with quiet_stdout():
            return cost_report.main(argv, root=self.root)

    def test_the_base_is_measured_in_a_worktree_and_a_removed_program_is_named(self):
        self.base_rev = self.make_repo(measurement_in_base=False)
        self.assertEqual(self.report(), 0)
        report = (self.root / "target" / "cost" / "report.md").read_text()
        self.assertIn("| keep.rill | run | typed | Checked | 10 \u2192 12 (+2) | 7 | 3 |", report)
        self.assertIn("Removed from the corpus: gone.rill", report)
        self.assertTrue((self.root / "target" / "cost" / "base-cost.tsv").exists())

    def test_a_base_that_has_its_own_measuring_files_uses_them(self):
        self.base_rev = self.make_repo(
            measurement_in_base=True,
            base_cost_py=self.MEASURING_BASE.format(work=11, exit=0),
        )
        (self.root / "tools" / "cost.py").write_text(COST_PY)
        self.assertEqual(self.report(), 0)
        report = (self.root / "target" / "cost" / "report.md").read_text()
        self.assertIn("| keep.rill | run | typed | Checked | 11 \u2192 12 (+1) | 7 | 3 |", report)

    def test_the_base_measurement_uses_the_heads_corpus_prototypes_and_status(self):
        self.base_rev = self.make_repo(measurement_in_base=False, head_only_prototype=True)
        self.assertEqual(self.report(), 0)
        base_cost = (self.root / "target" / "cost" / "base-cost.tsv").read_text()
        self.assertIn("extra.rill", base_cost)
        self.assertNotIn("gone.rill", base_cost)
        self.assertIn("prototypes/head-only.rill", base_cost)
        self.assertEqual((self.root / "target" / "cost" / "base-unanswered.tsv").read_text(), "")

    def test_a_base_measurement_with_unanswered_programs_still_compares(self):
        self.base_rev = self.make_repo(measurement_in_base=False)
        (self.root / "tests" / "cost" / "panic-x.rill").write_text("x")
        self.assertEqual(self.report(), 0)
        report = (self.root / "target" / "cost" / "report.md").read_text()
        self.assertNotIn("no comparison", report)
        unanswered = (self.root / "target" / "cost" / "base-unanswered.tsv").read_text()
        self.assertTrue(unanswered.startswith("panic-x.rill\t"), unanswered)

    def test_a_base_measurement_that_exits_2_with_a_table_gives_no_comparison(self):
        self.base_rev = self.make_repo(
            measurement_in_base=True, base_cost_py=self.MEASURING_BASE.format(work=10, exit=2)
        )
        self.assertEqual(self.report(), 2)
        report = (self.root / "target" / "cost" / "report.md").read_text()
        self.assertIn("no comparison", report)

    def test_the_base_worktree_is_gone_after_the_report(self):
        self.base_rev = self.make_repo(measurement_in_base=False)
        self.assertEqual(self.report(), 0)
        self.assertFalse((self.root / "target" / "cost" / "base").exists())
        self.assertNotIn("cost/base", self.git("worktree", "list"))

    def test_an_exception_list_with_comment_lines_is_read_through_main(self):
        self.base_rev = self.make_repo(measurement_in_base=False)
        (self.root / "tools" / "cost-exceptions.tsv").write_text(
            "# a comment line\nprogram\tanalysis\treason\nkeep.rill\ttyped\tpinned\n"
        )
        self.assertEqual(self.report(), 0)
        report = (self.root / "target" / "cost" / "report.md").read_text()
        self.assertIn("Listed: keep.rill typed", report)

    def test_a_base_worktree_left_registered_by_an_interrupted_report_does_not_block_the_next_run(self):
        self.base_rev = self.make_repo(measurement_in_base=False)
        base_dir = self.root / "target" / "cost" / "base"
        base_dir.mkdir(parents=True)
        self.git("worktree", "add", "--detach", str(base_dir), self.base_rev)
        shutil.rmtree(base_dir)
        self.assertEqual(self.report(), 0)
        report = (self.root / "target" / "cost" / "report.md").read_text()
        self.assertIn("Removed from the corpus: gone.rill", report)

    def test_a_base_worktree_left_locked_and_registered_by_an_interrupted_report_does_not_block_the_next_run(self):
        self.base_rev = self.make_repo(measurement_in_base=False)
        base_dir = self.root / "target" / "cost" / "base"
        base_dir.mkdir(parents=True)
        self.git("worktree", "add", "--detach", str(base_dir), self.base_rev)
        self.git("worktree", "lock", "--reason", "interrupted", str(base_dir))
        shutil.rmtree(base_dir)
        self.assertEqual(self.report(), 0)
        report = (self.root / "target" / "cost" / "report.md").read_text()
        self.assertIn("Removed from the corpus: gone.rill", report)

    def test_a_failing_report_is_still_written_before_the_step_fails(self):
        self.base_rev = self.make_repo(measurement_in_base=False)
        (self.root / "target" / "cost" / "cost.tsv").write_text(
            self.HEAD_TABLE.replace("12\t7\t3", "1600000\t7\t3")
        )
        self.assertEqual(self.report(), 1)
        report = (self.root / "target" / "cost" / "report.md").read_text()
        self.assertIn("Failing:", report)

    def test_the_comment_file_says_how_many_rows_it_left_out(self):
        self.base_rev = self.make_repo(measurement_in_base=False)
        rows = ["extra.rill\trun\ttyped\tChecked\t10\t7\t3", "keep.rill\trun\ttyped\tChecked\t12\t7\t3"]
        rows += [f"p{i:05d}.rill\trun\ttyped\tChecked\t{i}\t1\t1" for i in range(5_000)]
        (self.root / "target" / "cost" / "cost.tsv").write_text(
            "program\tmode\tanalysis\toutcome\twork\tentries\tdepth\n" + "\n".join(rows) + "\n"
        )
        comment = self.root / "target" / "cost" / "comment.md"
        self.assertEqual(self.report("--comment-file", str(comment)), 0)
        text = comment.read_text()
        self.assertLessEqual(len(text), 65_000)
        self.assertIn("rows omitted", text)

    def test_the_summary_file_says_how_many_rows_it_left_out(self):
        self.base_rev = self.make_repo(measurement_in_base=False)
        rows = ["extra.rill\trun\ttyped\tChecked\t10\t7\t3", "keep.rill\trun\ttyped\tChecked\t12\t7\t3"]
        rows += [f"p{i:05d}.rill\trun\ttyped\tChecked\t{i}\t1\t1" for i in range(5_000)]
        (self.root / "target" / "cost" / "cost.tsv").write_text(
            "program\tmode\tanalysis\toutcome\twork\tentries\tdepth\n" + "\n".join(rows) + "\n"
        )
        saved = cost_report.SUMMARY_LIMIT
        cost_report.SUMMARY_LIMIT = 2_000
        self.addCleanup(setattr, cost_report, "SUMMARY_LIMIT", saved)
        summary = self.root / "summary.md"
        os.environ["GITHUB_STEP_SUMMARY"] = str(summary)
        self.addCleanup(os.environ.pop, "GITHUB_STEP_SUMMARY", None)
        self.assertEqual(self.report("--summary"), 0)
        text = summary.read_text()
        self.assertLessEqual(len(text), 2_000)
        self.assertIn("rows omitted", text)

    def test_the_summary_file_gets_the_report(self):
        self.base_rev = self.make_repo(measurement_in_base=False)
        summary = self.root / "summary.md"
        os.environ["GITHUB_STEP_SUMMARY"] = str(summary)
        self.addCleanup(os.environ.pop, "GITHUB_STEP_SUMMARY", None)
        self.assertEqual(self.report("--summary"), 0)
        self.assertIn("Compiler cost:", summary.read_text())

    def test_needs_overlay_decides_from_the_bases_own_cost_script(self):
        (self.root / "tools").mkdir()
        self.assertTrue(cost_report.needs_overlay(self.root))
        (self.root / "tools" / "cost.py").write_text(COST_PY)
        self.assertFalse(cost_report.needs_overlay(self.root))
        (self.root / "tools" / "cost.py").write_text(
            "import argparse\nargparse.ArgumentParser(description='old').parse_args()\n"
        )
        self.assertTrue(cost_report.needs_overlay(self.root))

    def test_the_overlay_adds_the_cost_module_to_a_base_test_root_that_declares_none(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            m5 = base / "crates" / "compiler-tests" / "tests"
            m5.mkdir(parents=True)
            (m5 / "m5.rs").write_text('#[path = "m5/other.rs"]\nmod other;\n')
            cost_report.declare_cost_module(base)
            self.assertEqual(
                (m5 / "m5.rs").read_text(),
                '#[path = "m5/other.rs"]\nmod other;\n#[path = "m5/cost.rs"]\nmod cost;\n',
            )

    def test_the_overlay_keeps_a_base_test_root_that_already_declares_the_cost_module(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            m5 = base / "crates" / "compiler-tests" / "tests"
            m5.mkdir(parents=True)
            (m5 / "m5.rs").write_text('mod cost;\n')
            cost_report.declare_cost_module(base)
            self.assertEqual((m5 / "m5.rs").read_text(), 'mod cost;\n')

    def test_the_overlay_leaves_a_base_without_a_test_root_alone(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            cost_report.declare_cost_module(base)
            self.assertFalse((base / "crates").exists())

    def test_the_overlay_copies_the_pipeline_the_worker_rows_read(self):
        self.assertIn(
            "crates/compiler-tests/tests/support/pipeline.rs",
            cost_report.OVERLAY_FILES,
        )

    def test_a_base_measurement_that_writes_no_table_fails_the_step_with_a_report(self):
        self.base_rev = self.make_repo(measurement_in_base=True, base_cost_py=self.BROKEN_BUT_HELPING)
        self.assertEqual(self.report(), 2)
        report = (self.root / "target" / "cost" / "report.md").read_text()
        self.assertIn("no comparison", report)

    def test_a_missing_head_table_writes_a_no_comparison_report_and_fails(self):
        self.base_rev = self.make_repo(measurement_in_base=False)
        (self.root / "target" / "cost" / "cost.tsv").unlink()
        self.assertEqual(self.report(), 2)
        report = (self.root / "target" / "cost" / "report.md").read_text()
        self.assertIn("no comparison", report)

if __name__ == "__main__":
    unittest.main()
