import json
import os
from pathlib import Path
import re
import stat
import sys
import tempfile
import textwrap
import unittest
from unittest.mock import patch

import repin

SAMPLE = "crates/compiler-tests/tests/m5/sample.rs"

SOURCE = textwrap.dedent('''\
    #[test]
    fn moved() {
        let typed = analyze_typed(&graph, limits);
        crate::limit::assert_stats(
            typed.statistics(),
            Statistics {
                work: 1_000,
                entries: 20,
                max_depth: 3,
            },
            "typed",
        );
    }

    #[test]
    fn rejected() {
        let graph = analyze_ownership(&receipt, limits);
        crate::limit::assert_triple(used(graph), (2_277, 201, 6), "");
        assert_eq!(graph.completion(), GraphCompletion::Checked);
    }

    #[test]
    fn old_caps() {
        let old_caps = [(500, 10, 2), (700, 11, 2)];
        let body = lower_body(receipt, module, &id, limit);
        crate::limit::assert_triple(used(body), (500, 10, 2), "");
        crate::limit::assert_triple(used(body), (900, 12, 4), "");
    }

    #[test]
    fn only_old() {
        const PRE_EQUALITY_GRAPH: (usize, usize, usize) = (44, 5, 1);
        crate::limit::assert_triple(used(graph), PRE_EQUALITY_GRAPH, "");
    }

    #[test]
    fn shared_between() {
        crate::limit::assert_triple(used(first), (3_000, 30, 3), "");
        crate::limit::assert_triple(used(second), (3_000, 30, 3), "");
    }

    #[test]
    fn table() {
        for (name, caps) in [("a", (8_000, 80, 8)), ("b", (9_000, 90, 9))] {
            crate::limit::assert_triple(used(name), caps, name);
        }
    }
''')


def line_of(needle):
    return next(number for number, line in enumerate(SOURCE.splitlines(), 1) if needle in line)


def record(ordinal, line, pinned, measured, kind="stats", context="", outcome="Checked"):
    pinned = "-" if pinned is None else ",".join(map(str, pinned))
    return f"main\t{ordinal}\t{SAMPLE}:{line}\t{kind}\t{context}\t{pinned}\t{','.join(map(str, measured))}\t{outcome}"


FAILED = "---- {name} stdout ----\nthread '{name}' panicked at {site}:9:\nassertion `left == right` failed\n  left: Checked\n right: Incomplete\nnote: run with `RUST_BACKTRACE=1`\n"


def scenario_script(path, scenario):
    path.write_text(f"#!{sys.executable}\n" + textwrap.dedent('''\
        import os, signal, sys, time
        SCENARIO = %r
        args = sys.argv[1:]
        if args[0] == "--list":
            for name, test in SCENARIO.items():
                if "--ignored" not in args or test.get("ignored"):
                    print(name + ": test")
            sys.exit(0)
        test = SCENARIO[args[1]]
        with open(os.environ["RILL_REPIN_REPORT"], "w") as report:
            report.write("".join(line + "\\n" for line in test.get("lines", [])))
        if "stdout" in test:
            print(test["stdout"], end="")
        if test.get("tmpdir_file"):
            with open(test["tmpdir_file"], "w") as out:
                out.write(os.environ["TMPDIR"])
        if test.get("hang"):
            time.sleep(test["hang"])
        if test.get("kill_once") and not os.path.exists(test["kill_once"]):
            open(test["kill_once"], "w").close()
            os.kill(os.getpid(), signal.SIGKILL)
        if test.get("kill"):
            os.kill(os.getpid(), signal.SIGKILL)
        sys.exit(test.get("exit", 0))
    ''') % (scenario,))
    path.chmod(path.stat().st_mode | stat.S_IXUSR)


class Fixture(unittest.TestCase):
    def setUp(self):
        self._directory = tempfile.TemporaryDirectory()
        self.addCleanup(self._directory.cleanup)
        self.root = Path(self._directory.name)
        (self.root / SAMPLE).parent.mkdir(parents=True)
        (self.root / SAMPLE).write_text(SOURCE)
        self.env = {"PATH": os.environ["PATH"]}

    def report(self, scenario, timeout=30):
        script = self.root / "probe"
        scenario_script(script, scenario)
        results = repin.run_all([("m5", str(script), str(self.root))], self.root / "out", self.env, 2, timeout)
        return repin.make_report(self.root, results, 0, 2)


class ReportTests(Fixture):
    def test_a_moved_pin_is_reported_with_its_site_family_and_triples(self):
        report = self.report({
            "moved": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (1010, 21, 4), context="typed"),
                                record(1, 40, None, (5, 6, 7), kind="typed-limit", outcome="ResourceLimit")]},
            "steady": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (1000, 20, 3))]},
        })
        (pin,) = report["moved"]
        self.assertEqual(
            (pin["test"], pin["site"], pin["family"], pin["old"], pin["new"]),
            ("moved", f"{SAMPLE}:{line_of('assert_stats(')}", "typed", [1000, 20, 3], [1010, 21, 4]))
        self.assertEqual((report["tests"], report["pins"], report["failures"]), (2, 2, []))
        self.assertEqual(report["counts"]["typed"]["depth_changes"], 1)

    def test_the_family_is_read_from_the_binding_of_the_measured_value(self):
        source = "let used = target.statistics();\nlet graph = analyze_ownership(&receipt, limits);\ncrate::limit::assert_triple((used.work, used.entries, used.max_depth), caps, name);\n"
        record_ = {"kind": "triple", "site": "x.rs:3"}
        self.assertEqual(repin.family_of(record_, source), "graph")
        self.assertEqual(repin.family_of(record_, "let used = typed.statistics();\nlet a = 1;\ncrate::limit::assert_triple((used.work, used.entries, used.max_depth), caps, name);\n"), "typed")
        self.assertEqual(repin.family_of({"kind": "pair-limit", "site": "x.rs:1"}, ""), "limit")
        self.assertEqual(repin.family_of({"kind": "stats", "site": "x.rs:1"}, "assert_stats(a, b, c);\n"), "unknown")

    def test_an_outcome_change_is_a_failure_and_never_a_pin(self):
        site = f"{SAMPLE}:{line_of('GraphCompletion::Checked')}"
        report = self.report({"rejected": {
            "lines": [record(0, line_of("(2_277"), (2277, 201, 6), (2290, 201, 6), kind="triple")],
            "stdout": FAILED.format(name="rejected", site=site), "exit": 101}})
        (failure,) = report["failures"]
        self.assertEqual(
            (failure["status"], failure["site"], failure["left"], failure["right"], failure["moved_pins"]),
            ("failed", site, "Checked", "Incomplete", 1))
        self.assertEqual(report["moved"][0]["family"], "graph")

    def test_a_kill_and_a_timeout_are_each_named_and_an_ignored_test_does_not_run(self):
        report = self.report({"killed": {"kill": True}, "stuck": {"hang": 30}, "skipped": {"ignored": True, "exit": 1}}, timeout=1)
        statuses = {run["test"]: (run["status"], run["signal"]) for run in report["runs"]}
        self.assertEqual(statuses, {"killed": ("signal", "SIGKILL"), "stuck": ("timeout", "SIGKILL")})
        self.assertEqual(report["failures"][1]["message"], "")

    def test_a_launch_killed_once_is_run_again_and_a_kill_that_repeats_is_reported_after_three_attempts(self):
        report = self.report({"flaky": {"kill_once": str(self.root / "flag")}, "doomed": {"kill": True}})
        runs = {run["test"]: (run["status"], run["attempts"]) for run in report["runs"]}
        self.assertEqual(runs, {"flaky": ("ok", ["SIGKILL", "ok"]), "doomed": ("signal", ["SIGKILL"] * 3)})
        self.assertEqual([failure["test"] for failure in report["failures"]], ["doomed"])

    def test_each_binary_runs_with_its_own_scratch_directory_under_the_report_directory(self):
        script = self.root / "probe"
        scenario_script(script, {"one": {"tmpdir_file": str(self.root / "seen")}})
        repin.run_all([("m5", str(script), str(self.root))], self.root / "out", {**self.env, "TMPDIR": "/var/folders/huge"}, 1, 30)
        self.assertEqual((self.root / "seen").read_text(), str(self.root / "out/tmp/m5"))
        self.assertTrue((self.root / "out/tmp/m5").is_dir())

    def test_progress_is_reported_every_fifty_tests_so_a_long_run_is_not_silent(self):
        script = self.root / "probe"
        scenario_script(script, {f"t{index:03}": {} for index in range(120)})
        seen = []
        repin.run_all([("m5", str(script), str(self.root))], self.root / "out", self.env, 4, 30, None, lambda done, total: seen.append((done, total)))
        self.assertEqual(seen, [(50, 120), (100, 120)])

    def test_the_filter_selects_tests_by_name(self):
        script = self.root / "probe"
        scenario_script(script, {"one": {}, "two": {}})
        results = repin.run_all([("m5", str(script), str(self.root))], self.root / "out", self.env, 1, 30, "tw")
        self.assertEqual([result["test"] for result in results], ["two"])

    def test_counts_name_the_families_and_the_changes(self):
        moved = [
            {"family": "typed", "old": [10, 1, 2], "new": [15, 1, 2]},
            {"family": "typed", "old": [10, 1, 2], "new": [4, 2, 3]},
            {"family": "graph", "old": [9, 9, 9], "new": [9, 9, 9]},
        ]
        text = repin.format_counts(moved, [], 7, 12)
        self.assertIn("7 tests run, 12 pins checked, 3 moved, 0 failures", text)
        self.assertIn("typed: moved 2, rising 1, falling 1, work change -6 to +5, entries changes 1, depth changes 1", text)

    def test_each_pin_records_the_outcome_of_the_run_that_measured_it(self):
        report = self.report({"moved": {"lines": [
            record(0, line_of("assert_stats("), (1000, 20, 3), (1010, 21, 3), outcome="Incomplete"),
            record(1, line_of("(2_277"), (2277, 201, 6), (2277, 201, 6), kind="triple", outcome="Checked")]}})
        (run,) = report["runs"]
        self.assertEqual([(pin["ordinal"], pin["outcome"]) for pin in run["pins"]], [(0, "Incomplete"), (1, "Checked")])
        self.assertEqual(report["moved"][0]["outcome"], "Incomplete")

    def test_a_moved_pin_measured_at_resource_limit_is_cap_now_short_with_no_new_value(self):
        report = self.report({"moved": {"lines": [
            record(0, line_of("assert_stats("), (1000, 20, 3), (990, 18, 3), outcome="ResourceLimit"),
            record(1, line_of("(2_277"), (2277, 201, 6), (2290, 201, 6), kind="triple", outcome="Checked")]}})
        self.assertEqual([pin["ordinal"] for pin in report["moved"]], [1])
        (short,) = report["cap_now_short"]
        self.assertEqual((short["key"], short["old"], short["outcome"], "new" in short), ("m5::moved#0", [1000, 20, 3], "ResourceLimit", False))
        self.assertNotIn("typed", report["counts"])
        self.assertEqual(report["clusters"], [{"rows": 1, "delta": [13, 0, 0]}])
        text = repin.format_counts(report["moved"], report["failures"], report["tests"], report["pins"], report)
        self.assertIn("1 moved", text)
        self.assertIn("cap now short: 1", text)

    def test_an_old_cap_that_still_gives_resource_limit_is_reported_apart_from_moved_pins(self):
        report = self.report({"only_old": {"lines": [
            record(0, line_of("used(graph), PRE"), (44, 5, 1), (40, 4, 1), kind="triple", outcome="ResourceLimit")]}})
        self.assertEqual(report["moved"], [])
        (held,) = report["old_caps_giving_resource_limit"]
        self.assertEqual((held["key"], held["old"], "new" in held), ("m5::only_old#0", [44, 5, 1], False))
        self.assertEqual(report["clusters"], [])
        self.assertIn("old caps that still give ResourceLimit: 1", repin.format_counts([], [], report["tests"], report["pins"], report))

    def test_an_old_cap_that_no_longer_gives_resource_limit_is_a_failure_that_is_neither_moved_nor_clustered(self):
        report = self.report({"only_old": {"lines": [
            record(0, line_of("used(graph), PRE"), (44, 5, 1), (45, 5, 1), kind="triple", outcome="Checked")]}})
        self.assertEqual((report["moved"], report["old_caps_giving_resource_limit"], report["clusters"], report["counts"]), ([], [], [], {}))
        (failure,) = report["failures"]
        self.assertEqual((failure["key"], failure["status"], failure["old"], failure["follows_pin"]), ("m5::only_old#0", "old-cap-moved", [44, 5, 1], True))
        self.assertIn("PRE_EQUALITY_GRAPH", failure["message"])
        text = repin.format_counts(report["moved"], report["failures"], report["tests"], report["pins"], report)
        self.assertIn("0 moved, 1 failures that are not pins", text)
        self.assertIn("m5::only_old", repin.format_failures(report["failures"]))
        changed, refused = repin.apply_report(self.root, report, [(1, 0, 0)], ["m5::only_old#0"])
        self.assertEqual((changed, (self.root / SAMPLE).read_text()), ([], SOURCE))
        self.assertIn("old cap", refused[0]["reason"])

    def old_cap_report(self, measured, outcome="Checked", kind="analyze_typed"):
        return self.report({"only_old": {"lines": [
            record(0, line_of("used(graph), PRE"), (44, 5, 1), measured, kind=kind, outcome=outcome)]}})

    def test_an_old_cap_at_or_above_the_cost_on_every_axis_is_information_that_names_its_test(self):
        for outcome in ("Checked", "SourceRejected", "Incomplete"):
            for measured in ((40, 4, 0), (44, 5, 1), (44, 4, 1), (40, 5, 1), (44, 5, 0)):
                with self.subTest(outcome=outcome, measured=measured):
                    report = self.old_cap_report(measured, outcome)
                    self.assertEqual((report["moved"], report["failures"], report["old_caps_giving_resource_limit"], report["clusters"]), ([], [], [], []))
                    (above,) = report["old_caps_above_cost"]
                    self.assertEqual((above["key"], above["old"], above["measured"], above["outcome"]), ("m5::only_old#0", [44, 5, 1], list(measured), outcome))
                    text = repin.format_counts(report["moved"], report["failures"], report["tests"], report["pins"], report)
                    self.assertIn("0 moved, 0 failures that are not pins", text)
                    self.assertIn("old caps above the new cost that still hold: 1", text)
                    (line,) = repin.format_old_caps_above_cost(report["old_caps_above_cost"]).splitlines()
                    self.assertIn("m5::only_old", line)
                    self.assertIn("m5::only_old#0", line)

    def test_an_old_cap_below_the_cost_on_any_axis_stays_a_failure(self):
        for axis, measured in ("work", (45, 5, 1)), ("entries", (44, 6, 1)), ("depth", (44, 5, 2)), ("work only", (45, 4, 0)):
            with self.subTest(axis=axis):
                report = self.old_cap_report(measured)
                self.assertEqual(report["old_caps_above_cost"], [])
                (failure,) = report["failures"]
                self.assertEqual((failure["key"], failure["status"]), ("m5::only_old#0", "old-cap-moved"))
                self.assertIn("below the measured cost on some axis", failure["message"])
                self.assertNotIn("no longer gives", failure["message"])
                text = repin.format_counts(report["moved"], report["failures"], report["tests"], report["pins"], report)
                self.assertNotIn("old caps above the new cost", text)

    def test_an_equality_record_named_old_or_parent_is_never_information_when_unchanged(self):
        for kind in ("triple", "stats"):
            with self.subTest(kind=kind):
                report = self.old_cap_report((44, 5, 1), kind=kind)
                self.assertEqual(report["pins"], 1)
                self.assertEqual(
                    (report["moved"], report["failures"], report["old_caps_giving_resource_limit"], report["old_caps_above_cost"], report["unknown_completion"]),
                    ([], [], [], [], []))

    def test_an_equality_record_named_old_or_parent_that_falls_keeps_the_class_it_had(self):
        for kind in ("triple", "stats"):
            for measured in ((40, 4, 0), (44, 5, 0), (40, 5, 1)):
                with self.subTest(kind=kind, measured=measured):
                    report = self.old_cap_report(measured, kind=kind)
                    self.assertEqual((report["moved"], report["old_caps_giving_resource_limit"], report["old_caps_above_cost"]), ([], [], []))
                    (failure,) = report["failures"]
                    self.assertEqual((failure["key"], failure["status"], failure["old"]), ("m5::only_old#0", "old-cap-moved", [44, 5, 1]))
                    self.assertIn("PRE_EQUALITY_GRAPH", failure["message"])

    def test_a_legacy_caps_row_or_an_unknown_kind_named_old_or_parent_that_falls_is_a_failure(self):
        for kind in ("legacy-caps", "some_new_kind"):
            for measured in ((40, 4, 0), (44, 5, 0), (40, 5, 1)):
                with self.subTest(kind=kind, measured=measured):
                    report = self.old_cap_report(measured, kind=kind)
                    self.assertEqual((report["moved"], report["old_caps_giving_resource_limit"], report["old_caps_above_cost"]), ([], [], []))
                    (failure,) = report["failures"]
                    self.assertEqual((failure["key"], failure["status"], failure["old"]), ("m5::only_old#0", "old-cap-moved", [44, 5, 1]))

    def test_an_equality_record_named_old_or_parent_at_resource_limit_is_an_old_cap_that_still_gives_it(self):
        report = self.old_cap_report((40, 4, 0), "ResourceLimit", kind="triple")
        self.assertEqual((report["moved"], report["failures"], report["old_caps_above_cost"]), ([], [], []))
        (held,) = report["old_caps_giving_resource_limit"]
        self.assertEqual(held["key"], "m5::only_old#0")

    def test_a_cap_that_is_not_named_old_or_parent_is_never_information(self):
        report = self.report({"moved": {"lines": [
            record(0, line_of("assert_stats("), (1000, 20, 3), (990, 18, 3)),
            record(1, line_of("(2_277"), (2277, 201, 6), (2277, 201, 6), kind="triple")]}})
        self.assertEqual(([pin["ordinal"] for pin in report["moved"]], report["old_caps_above_cost"], report["failures"]), ([0], [], []))

    def test_apply_refuses_an_old_cap_above_the_cost_and_names_it_in_the_reason(self):
        report = self.old_cap_report((40, 4, 1))
        changed, refused = repin.apply_report(self.root, report, [(-4, -1, 0)], ["m5::only_old#0"])
        self.assertEqual((changed, (self.root / SAMPLE).read_text()), ([], SOURCE))
        (item,) = refused
        self.assertEqual((item["test"], item["reason"].split(":")[0]), ("only_old", "old cap above the new cost that still holds"))

    def test_a_pin_of_unknown_empty_or_missing_completion_is_reported_apart_from_moved_pins(self):
        for outcome in ("unknown", ""):
            with self.subTest(outcome=outcome):
                report = self.report({"moved": {"lines": [
                    record(0, line_of("assert_stats("), (1000, 20, 3), (990, 18, 3), outcome=outcome),
                    record(1, line_of("(2_277"), (2277, 201, 6), (2290, 201, 6), kind="triple", outcome="Checked")]}})
                self.assertEqual([pin["ordinal"] for pin in report["moved"]], [1])
                (unknown,) = report["unknown_completion"]
                self.assertEqual((unknown["key"], unknown["old"], unknown["outcome"], "new" in unknown), ("m5::moved#0", [1000, 20, 3], outcome, False))
                self.assertEqual((report["cap_now_short"], report["old_caps_giving_resource_limit"], report["failures"]), ([], [], []))
                self.assertEqual(report["clusters"], [{"rows": 1, "delta": [13, 0, 0]}])
                self.assertNotIn("typed", report["counts"])
                text = repin.format_counts(report["moved"], report["failures"], report["tests"], report["pins"], report)
                self.assertIn("1 moved", text)
                self.assertIn("unknown completion: 1", text)

    def test_only_the_completion_enum_variants_are_known_completions(self):
        for outcome in ("Checked", "SourceRejected", "Incomplete"):
            with self.subTest(known=outcome):
                report = self.report({"moved": {"lines": [
                    record(0, line_of("assert_stats("), (1000, 20, 3), (990, 18, 3), outcome=outcome)]}})
                self.assertEqual(([pin["outcome"] for pin in report["moved"]], report["unknown_completion"]), ([outcome], []))
        for outcome in (" unknown", "unknown ", "?", "null", "None", "checked", "CHECKED", "Checked ", " Checked", "Check ed",
                        "resourcelimit", "ResourceLimit ", "Complete", "0", "false", "[\"unknown\"]"):
            with self.subTest(unknown=outcome):
                report = self.report({"moved": {"lines": [
                    record(0, line_of("assert_stats("), (1000, 20, 3), (990, 18, 3), outcome=outcome)]}})
                (unknown,) = report["unknown_completion"]
                self.assertEqual((unknown["key"], unknown["outcome"]), ("m5::moved#0", outcome))
                self.assertEqual((report["moved"], report["cap_now_short"], report["old_caps_giving_resource_limit"], report["clusters"]), ([], [], [], []))
                text = repin.format_counts(report["moved"], report["failures"], report["tests"], report["pins"], report)
                self.assertIn("unknown completion: 1", text)

    def test_a_record_without_the_outcome_column_is_reported_under_unknown_completion(self):
        seven_fields = record(0, line_of("assert_stats("), (1000, 20, 3), (990, 18, 3)).rsplit("\t", 1)[0]
        self.assertEqual(len(seven_fields.split("\t")), 7)
        (parsed,) = repin.parse_records(seven_fields + "\n")
        self.assertEqual((parsed["pinned"], parsed["measured"], parsed["outcome"]), ((1000, 20, 3), (990, 18, 3), None))
        report = self.report({"moved": {"lines": [seven_fields]}})
        self.assertEqual(report["pins"], 1)
        (unknown,) = report["unknown_completion"]
        self.assertEqual((unknown["key"], unknown["old"], unknown["outcome"]), ("m5::moved#0", [1000, 20, 3], None))
        self.assertEqual((report["moved"], report["failures"]), ([], []))
        text = repin.format_counts(report["moved"], report["failures"], report["tests"], report["pins"], report)
        self.assertIn("unknown completion: 1", text)

    def test_an_unchanged_record_without_a_known_completion_is_reported_under_unknown_completion(self):
        unchanged = record(0, line_of("assert_stats("), (1000, 20, 3), (1000, 20, 3))
        for line in (unchanged.rsplit("\t", 1)[0], unchanged.replace("Checked", "unknown"), unchanged.replace("Checked", "")):
            with self.subTest(line=line):
                report = self.report({"unchanged": {"lines": [line]}})
                self.assertEqual(report["pins"], 1)
                (unknown,) = report["unknown_completion"]
                self.assertEqual((unknown["key"], unknown["old"], unknown["measured"]), ("m5::unchanged#0", [1000, 20, 3], [1000, 20, 3]))
                self.assertEqual((report["moved"], report["failures"], report["cap_now_short"]), ([], [], []))
                text = repin.format_counts(report["moved"], report["failures"], report["tests"], report["pins"], report)
                self.assertIn("unknown completion: 1", text)

    def test_the_moved_legacy_caps_rows_do_not_scan_the_tests_tree_at_report_time(self):
        directory = "crates/compiler-tests/tests"
        site_text = "fn replay() {\n    record();\n}\n\nfn held() {\n    let old_caps = (20_000, 5, 2);\n    record();\n}\n"
        (self.root / directory / "m5").mkdir(parents=True, exist_ok=True)
        (self.root / directory / "m5/legacy_caps.rs").write_text(site_text)
        for index in range(6):
            (self.root / directory / f"other_{index}.rs").write_text(f"fn other_{index}() {{\n    let value = (10_000, {index}, 2);\n}}\n")
        site = f"{directory}/m5/legacy_caps.rs"
        rows = [f"main\t{index}\t{site}:2\tlegacy-caps\tfixture\t{10_000 + index},5,2\t{10_001 + index},5,2\tChecked\n" for index in range(40)]
        rows.append(f"main\t40\t{site}:7\tlegacy-caps\tfixture\t20000,5,2\t19999,5,2\tResourceLimit\n")
        results = [{"bin": "m5", "test": "replay", "status": "ok", "elapsed_s": 0, "records": repin.parse_records("".join(rows))}]

        class Scanning:
            texts = set()

            def __init__(self, pattern):
                self.pattern = pattern

            def finditer(self, text):
                Scanning.texts.add(text)
                return self.pattern.finditer(text)

        forms = tuple((form, Scanning(pattern), slots) for form, pattern, slots in repin.LITERAL_FORMS)
        with patch.object(repin, "LITERAL_FORMS", forms), patch.object(repin, "PAIR", Scanning(repin.PAIR)):
            moved, failures, _pins, _steady, cap_now_short, old_caps_giving_resource_limit, _unknown, _above = repin.classify(results, self.root)
        self.assertEqual((len(moved), failures, cap_now_short, [pin["old"] for pin in old_caps_giving_resource_limit]), (40, [], [], [[20000, 5, 2]]))
        self.assertEqual({pin["family"] for pin in moved}, {"legacy-caps"})
        self.assertLessEqual(Scanning.texts, {site_text})

    def apply_all_clusters(self, report):
        return repin.apply_report(self.root, report, [tuple(cluster["delta"]) for cluster in report["clusters"]], [])

    def test_the_legacy_caps_rows_are_a_family_of_their_own_and_unknown_stays_for_the_rest(self):
        row = {"kind": "legacy-caps", "site": "crates/compiler-tests/tests/m5/legacy_caps.rs:430"}
        self.assertEqual(repin.family_of(row, ""), "legacy-caps")
        self.assertEqual(repin.family_of({"kind": "stats", "site": "crates/compiler-tests/tests/m5/legacy_caps.rs:430"}, "assert_stats(a, b, c);\n"), "legacy-caps")
        self.assertEqual(repin.family_of({"kind": "stats", "site": "x.rs:1"}, "assert_stats(a, b, c);\n"), "unknown")
        moved = [{"family": "legacy-caps", "old": [10, 1, 2], "new": [15, 1, 2]}, {"family": "unknown", "old": [10, 1, 2], "new": [4, 2, 3]}]
        text = repin.format_counts(moved, [], 7, 12)
        self.assertIn("legacy-caps: moved 1, rising 1", text)
        self.assertIn("unknown: moved 1, rising 0", text)

    def test_a_pin_of_a_legacy_caps_row_is_refused_by_apply_because_the_row_is_edited_by_hand(self):
        row = {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (1001, 20, 3), kind="legacy-caps")]}
        report = self.report({"moved": row})
        self.assertEqual(report["moved"][0]["family"], "legacy-caps")
        changed, refused = self.apply_all_clusters(report)
        self.assertEqual(changed, [])
        self.assertIn("legacy-caps.tsv", refused[0]["reason"])

    def test_a_test_that_failed_after_recording_a_pin_is_marked_and_counted_as_stopped_early(self):
        site = f"{SAMPLE}:{line_of('GraphCompletion::Checked')}"
        report = self.report({
            "stopped": {"lines": [record(0, line_of("(2_277"), (2277, 201, 6), (2277, 201, 6), kind="triple")],
                        "stdout": FAILED.format(name="stopped", site=site), "exit": 101},
            "early": {"stdout": FAILED.format(name="early", site=site), "exit": 101},
            "killed": {"lines": [record(0, line_of("(2_277"), (2277, 201, 6), (2278, 201, 6), kind="triple")], "kill": True},
            "fine": {"lines": [record(0, line_of("(2_277"), (2277, 201, 6), (2277, 201, 6), kind="triple")]}})
        marks = {failure["test"]: failure["more_pins_may_follow"] for failure in report["failures"]}
        self.assertEqual(marks, {"early": False, "killed": True, "stopped": True})
        self.assertEqual({run["test"]: run["more_pins_may_follow"] for run in report["runs"]},
                         {"early": False, "fine": False, "killed": True, "stopped": True})
        text = repin.format_counts(report["moved"], report["failures"], report["tests"], report["pins"], report)
        self.assertIn("2 tests stopped early: more pins may follow", text)

    def test_a_moved_pin_has_a_key_and_the_cluster_table_counts_the_pins_that_moved_by_the_same_triple(self):
        report = self.report({
            "first": {"lines": [record(0, line_of("used(first)"), (3000, 30, 3), (3008, 34, 3), kind="triple"),
                                record(1, line_of("used(second)"), (3000, 30, 3), (3008, 34, 3), kind="triple")]},
            "second": {"lines": [record(0, line_of("used(second)"), (3000, 30, 3), (3008, 34, 3), kind="triple")]},
            "fall": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (990, 20, 2))]}})
        self.assertEqual(sorted(pin["key"] for pin in report["moved"]), ["m5::fall#0", "m5::first#0", "m5::first#1", "m5::second#0"])
        self.assertEqual(report["clusters"], [{"rows": 3, "delta": [8, 4, 0]}, {"rows": 1, "delta": [-10, 0, -1]}])
        self.assertEqual(repin.format_clusters(report["clusters"]).splitlines(), [
            "3 rows moved by exactly (+8, +4, +0)", "1 rows moved by exactly (-10, +0, -1)"])
        text = repin.format_counts(report["moved"], [], 3, 4, report)
        self.assertIn("3 rows moved by exactly (+8, +4, +0)", text)

    def test_count_writes_the_report_exactly_as_report_does_and_then_prints_the_counts(self):
        report = self.report({"moved": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (1010, 21, 3))]}})
        out = self.root / "counted"
        outputs = {}
        for mode in ("report", "count"):
            with patch.object(repin, "run_pass", return_value=(out / mode, report)), patch("builtins.print") as printed:
                self.assertEqual(repin.main([mode], root=self.root), 0)
            outputs[mode] = "\n".join(call.args[0] for call in printed.call_args_list)
        self.assertEqual((out / "report" / "report.json").read_text(), (out / "count" / "report.json").read_text())
        self.assertEqual(json.loads((out / "count" / "report.json").read_text())["moved"][0]["key"], "m5::moved#0")
        self.assertIn("1 moved", outputs["count"])
        self.assertIn("1 rows moved by exactly (+10, +1, +0)", outputs["count"])
        self.assertIn(str(out / "count" / "report.json"), outputs["count"])

    def test_report_mode_is_refused_when_ci_is_set(self):
        with patch.dict(os.environ, {"CI": "true"}), self.assertRaises(repin.Failure):
            repin.environment()

    def test_test_binaries_are_read_from_cargo_messages(self):
        def artifact(name, kind, test, executable):
            return json.dumps({
                "reason": "compiler-artifact", "target": {"name": name, "kind": kind}, "profile": {"test": test},
                "executable": executable, "manifest_path": "/w/crates/compiler-tests/Cargo.toml"})

        messages = "\n".join([
            artifact("m5", ["test"], True, "/t/m5-1"), artifact("lib", ["lib"], True, "/t/lib-1"),
            artifact("cli", ["bin"], False, "/t/cli"), artifact("m4", ["test"], True, None), "warning"])
        self.assertEqual(repin.test_executables(messages), [("m5", "/t/m5-1", "/w/crates/compiler-tests")])


class ApplyTests(Fixture):
    def apply_all(self, report):
        return repin.apply_report(self.root, report, [tuple(cluster["delta"]) for cluster in report["clusters"]], [])

    def apply(self, scenario):
        report = self.report(scenario)
        changed, refused = self.apply_all(report)
        return changed, refused, (self.root / SAMPLE).read_text()

    def test_a_moved_pin_is_applied_in_the_struct_form_and_keeps_its_underscores(self):
        changed, refused, text = self.apply({"moved": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (1_234, 21, 3))]}})
        self.assertEqual((len(changed), refused), (1, []))
        self.assertIn("work: 1_234,\n            entries: 21,\n            max_depth: 3,", text)
        self.assertEqual(text.replace("1_234", "1_000").replace("entries: 21", "entries: 20"), SOURCE)

    def test_a_tuple_pin_is_applied_in_place(self):
        _, _, text = self.apply({"rejected": {"lines": [record(0, line_of("(2_277"), (2277, 201, 6), (10_500, 99, 6), kind="triple")]}})
        self.assertIn("(10_500, 99, 6)", text)

    def test_an_outcome_change_is_refused_and_the_source_is_left_alone(self):
        site = f"{SAMPLE}:{line_of('GraphCompletion::Checked')}"
        changed, refused, text = self.apply({"rejected": {
            "lines": [record(0, line_of("(2_277"), (2277, 201, 6), (2290, 201, 6), kind="triple")],
            "stdout": FAILED.format(name="rejected", site=site), "exit": 101}})
        self.assertEqual((changed, text), ([], SOURCE))
        self.assertEqual(len(refused), 1)
        self.assertIn("not a pin", refused[0]["reason"])

    def test_an_old_cap_literal_is_left_alone_when_the_pin_is_in_its_call(self):
        changed, refused, text = self.apply({"old_caps": {"lines": [
            record(0, line_of('(500, 10, 2), ""'), (500, 10, 2), (510, 10, 2), kind="triple")]}})
        self.assertEqual((len(changed), refused), (1, []))
        self.assertIn("let old_caps = [(500, 10, 2), (700, 11, 2)];", text)
        self.assertIn('used(body), (510, 10, 2), ""', text)

    def test_an_old_cap_literal_is_refused_when_it_is_the_only_match(self):
        changed, refused, text = self.apply({"only_old": {"lines": [
            record(0, line_of("used(graph), PRE"), (44, 5, 1), (45, 5, 1), kind="triple")]}})
        self.assertEqual((changed, text), ([], SOURCE))
        self.assertIn("old cap", refused[0]["reason"])

    def test_an_old_cap_literal_is_refused_when_the_function_holds_it_alone(self):
        changed, refused, text = self.apply({"old_caps": {"lines": [
            record(0, line_of('used(body), (900'), (700, 11, 2), (701, 11, 2), kind="triple")]}})
        self.assertEqual((changed, text), ([], SOURCE))
        self.assertIn("old cap", refused[0]["reason"])

    def test_a_parent_cap_beside_its_exact_cap_stays_and_a_name_in_a_string_does_not_count(self):
        other = self.root / "crates/compiler-tests/tests/m5/rows.rs"
        other.write_text("fn rows() {\n    let row = Row {\n        parent: Some((71_000, 900, 6)),\n        exact: (71_000, 900, 6),\n        name: \"old parent\",\n    };\n}\n")
        changed, refused, _ = self.apply({"moved": {"lines": [record(0, line_of("assert_stats("), (71000, 900, 6), (71_001, 900, 6))]}})
        self.assertEqual((len(changed), refused), (1, []))
        self.assertEqual(other.read_text().splitlines()[2:4], ["        parent: Some((71_000, 900, 6)),", "        exact: (71_001, 900, 6),"])
        self.assertIsNone(repin.old_cap_name('let case = ("old parent", (1, 2, 3));', 28))

    def test_the_same_triple_in_two_cases_moves_together_unless_another_pin_holds_it(self):
        other = self.root / "crates/compiler-tests/tests/m5/cases.rs"
        other.write_text("const A: (usize, usize, usize) = (81_000, 90, 4);\nconst B: (usize, usize, usize) = (81_000, 90, 4);\n")
        moved = {"lines": [record(0, line_of("assert_stats("), (81000, 90, 4), (81_001, 90, 4))]}
        changed, refused, _ = self.apply({"moved": moved})
        self.assertEqual((len(changed), refused), (2, []))
        other.write_text(other.read_text().replace("81_001", "81_000"))
        changed, refused, _ = self.apply({"moved": moved, "held": {"lines": [record(0, line_of("assert_triple(used(graph)"), (81000, 90, 4), (81_000, 90, 4), kind="triple")]}})
        self.assertEqual(changed, [])
        self.assertIn("same triple stays", refused[0]["reason"])

    def test_a_literal_that_one_run_measures_two_ways_is_refused(self):
        changed, refused, text = self.apply({"table": {"lines": [
            record(0, line_of("used(name)"), (8000, 80, 8), (8001, 80, 8), kind="triple"),
            record(1, line_of("used(name)"), (8000, 80, 8), (8002, 80, 8), kind="triple")]}})
        self.assertEqual((changed, text), ([], SOURCE))
        self.assertEqual(len(refused), 2)
        self.assertIn("different", refused[0]["reason"])

    def test_two_pins_on_two_literals_are_each_applied_where_they_sit(self):
        changed, refused, _ = self.apply({
            "first": {"lines": [record(0, line_of("used(first)"), (3000, 30, 3), (3001, 30, 3), kind="triple")]},
            "second": {"lines": [record(0, line_of("used(second)"), (3000, 30, 3), (3002, 30, 3), kind="triple")]},
        })
        self.assertEqual((len(changed), refused), (2, []))

    def test_pins_in_a_table_are_each_applied_to_their_own_literal(self):
        changed, refused, text = self.apply({"table": {"lines": [
            record(0, line_of("used(name)"), (8000, 80, 8), (8001, 80, 8), kind="triple"),
            record(1, line_of("used(name)"), (9000, 90, 9), (9002, 90, 9), kind="triple")]}})
        self.assertEqual((len(changed), refused), (2, []))
        self.assertIn('[("a", (8_001, 80, 8)), ("b", (9_002, 90, 9))]', text)

    def test_a_failure_that_follows_a_moved_pin_does_not_hold_the_pin_back(self):
        site = f"{SAMPLE}:{line_of('GraphCompletion::Checked')}"
        report = self.report({"rejected": {
            "lines": [record(0, line_of("(2_277"), (2277, 201, 6), (2290, 201, 6), kind="triple")],
            "stdout": FAILED.format(name="rejected", site=site).replace("Incomplete", "ResourceLimit"), "exit": 101}})
        self.assertTrue(report["failures"][0]["follows_pin"])
        changed, refused = self.apply_all(report)
        self.assertEqual((len(changed), refused), (1, []))
        self.assertIn("(2_290, 201, 6)", (self.root / SAMPLE).read_text())

    def test_a_table_read_by_a_helper_is_found_by_its_unique_triple_in_the_tests_tree(self):
        other = self.root / "crates/compiler-tests/tests/m5/cases.rs"
        other.write_text("const CASES: [(&str, (usize, usize, usize)); 2] = [\n    (\"a\", (51_000, 700, 5)),\n    (\"b\", (52_000, 800, 5)),\n];\n")
        changed, refused, _ = self.apply({"moved": {"lines": [record(0, line_of("assert_stats("), (52000, 800, 5), (52_100, 800, 5))]}})
        self.assertEqual((len(changed), refused), (1, []))
        self.assertIn('("b", (52_100, 800, 5))', other.read_text())
        self.assertIn('("a", (51_000, 700, 5))', other.read_text())

    def test_a_table_that_pins_work_and_entries_only_is_applied_when_depth_stays(self):
        other = self.root / "crates/compiler-tests/tests/m5/pairs.rs"
        other.write_text('const ROWS: [(&str, Option<(usize, usize)>); 1] = [("row", Some((438231, 56717)))];\n')
        changed, refused, _ = self.apply({"moved": {"lines": [record(0, line_of("assert_stats("), (438231, 56717, 12), (438240, 56717, 12))]}})
        self.assertEqual((len(changed), refused), (1, []))
        self.assertIn("Some((438240, 56717))", other.read_text())

    def test_an_old_cap_that_equals_a_pin_is_skipped_for_the_other_literal(self):
        other = self.root / "crates/compiler-tests/tests/m5/olds.rs"
        other.write_text("const PRE_EQUALITY_GRAPH: (usize, usize, usize) = (61_000, 900, 6);\nconst NEW: (usize, usize, usize) = (61_000, 900, 6);\n")
        changed, refused, _ = self.apply({"moved": {"lines": [record(0, line_of("assert_stats("), (61000, 900, 6), (61_500, 900, 6))]}})
        self.assertEqual((len(changed), refused), (1, []))
        self.assertEqual(other.read_text().splitlines(), [
            "const PRE_EQUALITY_GRAPH: (usize, usize, usize) = (61_000, 900, 6);",
            "const NEW: (usize, usize, usize) = (61_500, 900, 6);"])

    def test_a_zero_pin_is_a_fixture_and_stays(self):
        changed, refused, text = self.apply({"moved": {"lines": [record(0, line_of("assert_stats("), (0, 0, 0), (1, 1, 1))]}})
        self.assertEqual((changed, text), ([], SOURCE))
        self.assertIn("zero work", refused[0]["reason"])

    def test_a_pin_with_no_literal_is_refused_and_listed(self):
        changed, refused, _ = self.apply({"moved": {"lines": [record(0, line_of("assert_stats("), (7, 7, 7), (8, 8, 8))]}})
        self.assertEqual(changed, [])
        self.assertIn("no unique literal", refused[0]["reason"])

    def test_a_source_that_changed_since_the_report_is_refused(self):
        report = self.report({"moved": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (1001, 20, 3))]}})
        (self.root / SAMPLE).write_text("// edited\n" + SOURCE)
        changed, refused = self.apply_all(report)
        self.assertEqual(changed, [])
        self.assertIn("changed since the report", refused[0]["reason"])

    def test_the_command_applies_a_saved_report(self):
        report = self.report({"moved": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (1001, 20, 3))]}})
        path = self.root / "report.json"
        path.write_text(json.dumps(report))
        with patch("builtins.print") as printed:
            self.assertEqual(repin.main(["apply", "--report", str(path), "--cluster=1,0,0"], root=self.root), 0)
        self.assertIn("changed 1 literals, refused 0 pins", printed.call_args_list[0].args[0])
        self.assertIn("work: 1_001", (self.root / SAMPLE).read_text())


    def test_apply_names_no_cluster_and_no_residual_applies_nothing_and_prints_the_cluster_table(self):
        report = self.report({"moved": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (1001, 20, 3))]}})
        path = self.root / "report.json"
        path.write_text(json.dumps(report))
        with patch("builtins.print") as printed:
            self.assertEqual(repin.main(["apply", "--report", str(path)], root=self.root), 0)
        output = "\n".join(call.args[0] for call in printed.call_args_list)
        self.assertEqual((self.root / SAMPLE).read_text(), SOURCE)
        self.assertIn("1 rows moved by exactly (+1, +0, +0)", output)
        self.assertIn("applied nothing", output)

    def test_a_pin_in_no_named_cluster_and_not_residual_is_refused_by_name(self):
        report = self.report({
            "first": {"lines": [record(0, line_of("used(first)"), (3000, 30, 3), (3001, 30, 3), kind="triple")]},
            "second": {"lines": [record(0, line_of("used(second)"), (3000, 30, 3), (3002, 30, 3), kind="triple")]}})
        changed, refused = repin.apply_report(self.root, report, [(1, 0, 0)], [])
        self.assertEqual([item["test"] for item in changed], ["first"])
        (item,) = refused
        self.assertEqual(item["test"], "second")
        self.assertIn("m5::second#0 is in no named cluster and not residual", item["reason"])
        self.assertIn("(3_001, 30, 3)", (self.root / SAMPLE).read_text())
        self.assertIn("used(second)", (self.root / SAMPLE).read_text())

    def test_a_residual_pin_is_applied_by_its_key_and_an_existing_refusal_still_holds_for_a_named_pin(self):
        report = self.report({
            "moved": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (1_234, 21, 3))]},
            "only_old": {"lines": [record(0, line_of("used(graph), PRE"), (44, 5, 1), (45, 5, 1), kind="triple", outcome="Checked")]}})
        changed, refused = repin.apply_report(self.root, report, [(1, 0, 0)], ["m5::moved#0"])
        self.assertEqual([item["test"] for item in changed], ["moved"])
        (item,) = refused
        self.assertEqual(item["test"], "only_old")
        self.assertIn("old cap", item["reason"])
        (self.root / SAMPLE).write_text(SOURCE)
        changed, refused = repin.apply_report(self.root, report, [(1, 0, 0)], ["m5::only_old#0"])
        self.assertEqual(changed, [])
        self.assertIn("old cap", [item for item in refused if item["test"] == "only_old"][0]["reason"])

    def test_apply_refuses_a_cap_now_short_and_an_old_cap_that_still_gives_resource_limit_with_the_reason(self):
        report = self.report({
            "moved": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (990, 18, 3), outcome="ResourceLimit")]},
            "only_old": {"lines": [record(0, line_of("used(graph), PRE"), (44, 5, 1), (40, 4, 1), kind="triple", outcome="ResourceLimit")]}})
        changed, refused = repin.apply_report(self.root, report, [(1, 0, 0)], ["m5::moved#0", "m5::only_old#0"])
        self.assertEqual((changed, (self.root / SAMPLE).read_text()), ([], SOURCE))
        self.assertEqual(sorted((item["test"], item["reason"].split(":")[0]) for item in refused),
                         [("moved", "cap now short"), ("only_old", "old cap that still gives ResourceLimit")])

    def test_apply_refuses_a_pin_of_unknown_completion_and_a_resource_limit_pin_under_moved_of_an_older_report(self):
        for outcome in ("unknown", "", "ResourceLimit", None):
            with self.subTest(outcome=outcome):
                report = self.report({"moved": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (990, 18, 3))]}})
                for key in ("cap_now_short", "old_caps_giving_resource_limit", "unknown_completion"):
                    del report[key]
                if outcome is None:
                    del report["moved"][0]["outcome"]
                else:
                    report["moved"][0]["outcome"] = outcome
                changed, refused = repin.apply_report(self.root, report, [(-10, -2, 0)], ["m5::moved#0"])
                self.assertEqual((changed, (self.root / SAMPLE).read_text()), ([], SOURCE))
                (item,) = refused
                self.assertIn("m5::moved#0", item["reason"])
                self.assertIn("completion", item["reason"])

    def test_apply_refuses_a_pin_whose_edited_completion_is_not_a_variant_name(self):
        for outcome in (0, False, ["unknown"], "?", "checked", " Checked", "Checked ", "ResourceLimit "):
            with self.subTest(outcome=outcome):
                report = self.report({"moved": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (990, 18, 3))]}})
                report["moved"][0]["outcome"] = outcome
                changed, refused = repin.apply_report(self.root, report, [(-10, -2, 0)], ["m5::moved#0"])
                self.assertEqual((changed, (self.root / SAMPLE).read_text()), ([], SOURCE))
                (item,) = refused
                self.assertIn("m5::moved#0 has unknown completion", item["reason"])

    def test_apply_refuses_a_pin_of_unknown_completion_by_key_with_the_reason(self):
        report = self.report({"moved": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (990, 18, 3), outcome="unknown")]}})
        changed, refused = repin.apply_report(self.root, report, [(-10, -2, 0)], ["m5::moved#0"])
        self.assertEqual((changed, (self.root / SAMPLE).read_text()), ([], SOURCE))
        (item,) = refused
        self.assertEqual((item["test"], item["old"]), ("moved", [1000, 20, 3]))
        self.assertIn("m5::moved#0", item["reason"])
        self.assertIn("unknown completion", item["reason"])

    def test_the_command_takes_clusters_and_residuals_more_than_once(self):
        report = self.report({
            "first": {"lines": [record(0, line_of("used(first)"), (3000, 30, 3), (3001, 30, 3), kind="triple")]},
            "second": {"lines": [record(0, line_of("used(second)"), (3000, 30, 3), (3002, 30, 3), kind="triple")]},
            "moved": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (999, 20, 3))]}})
        path = self.root / "report.json"
        path.write_text(json.dumps(report))
        with patch("builtins.print") as printed:
            repin.main(["apply", "--report", str(path), "--cluster=1,0,0", "--cluster", "+2,+0,0", "--residual", "m5::moved#0"], root=self.root)
        self.assertIn("changed 3 literals, refused 0 pins", printed.call_args_list[0].args[0])


COMPLETION_ENUMS = (
    ("crates/compiler/src/analysis/ownership.rs", "Completion"),
    ("crates/compiler/src/analysis/ownership/graph.rs", "GraphCompletion"),
    ("crates/compiler/src/analysis/typed/completion.rs", "TypedCompletion"),
    ("crates/compiler/src/analysis/ordinary.rs", "Completion"),
    ("crates/compiler/src/analysis/scalars.rs", "ScalarFailureKind"),
)


LIMIT_RS = "crates/compiler-tests/tests/support/limit.rs"


def limited_outcome():
    text = (repin.ROOT / LIMIT_RS).read_text()
    arm = re.search(r"Run::ResourceLimit\(\w+\) => \w+\.measured_completion\(\),", text)
    limited = re.search(r'macro_rules! measured_limit \{.*?fn measured_completion\(&self\) -> String \{\s*"([A-Z]\w*)"\.to_owned\(\)', text, re.S)
    assert arm and limited, f"{LIMIT_RS} no longer reports a limited run through measured_completion"
    return limited.group(1)


class CompletionVariantTests(unittest.TestCase):
    def test_the_known_completions_are_the_variants_of_the_enums_limit_rs_writes(self):
        variants = set()
        for path, name in COMPLETION_ENUMS:
            with self.subTest(enum=f"{path}::{name}"):
                body = re.search(rf"pub enum {name} \{{\n(.*?)\n\}}", (repin.ROOT / path).read_text(), re.S)
                self.assertIsNotNone(body)
                names = [line.strip().rstrip(",") for line in body.group(1).splitlines()]
                self.assertTrue(names and all(re.fullmatch(r"[A-Z]\w*", item) for item in names), names)
                variants |= set(names)
        limited = limited_outcome()
        self.assertNotIn(limited, variants)
        self.assertEqual(variants | {limited}, set(repin.KNOWN_COMPLETIONS))


class CappedKindTests(unittest.TestCase):
    def kinds_written(self, pattern, paths):
        return {kind for path in paths for kind in re.findall(pattern, path.read_text())}

    def test_the_capped_kinds_are_the_kinds_limit_measured_is_called_with(self):
        tests = list((repin.ROOT / "crates" / repin.PACKAGE / "tests").glob("**/*.rs"))
        self.assertEqual(self.kinds_written(r'limit::measured\(\s*"([^"]+)"', tests), set(repin.CAPPED_KINDS))

    def test_no_other_record_is_a_capped_kind(self):
        tests = repin.ROOT / "crates" / repin.PACKAGE / "tests"
        written = self.kinds_written(r'\brecord\(\s*"([^"]+)"', [tests / "support" / "limit.rs", tests / "m5" / "legacy_caps.rs"])
        self.assertTrue({"stats", "triple", "legacy-caps"} <= written, written)
        self.assertEqual(written & set(repin.CAPPED_KINDS), set())


class ParsePanicTests(unittest.TestCase):
    def test_the_last_panic_gives_site_message_and_sides(self):
        text = (
            "thread 'a' panicked at x.rs:1:2:\nfirst\nnote: x\n"
            "thread 'a' panicked at y.rs:7:9:\nassertion `left == right` failed: ctx\n  left: 1\n right: 2\nnote: run")
        self.assertEqual(
            repin.parse_panic(text),
            ("y.rs:7", "assertion `left == right` failed: ctx\n  left: 1\n right: 2", "1", "2"))
        self.assertEqual(repin.parse_panic("fine"), (None, "", None, None))


if __name__ == "__main__":
    unittest.main()
