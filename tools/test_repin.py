import json
import os
from pathlib import Path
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


def record(ordinal, line, pinned, measured, kind="stats", context="", outcome=""):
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
    def apply(self, scenario):
        report = self.report(scenario)
        changed, refused = repin.apply_report(self.root, report)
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
        changed, refused = repin.apply_report(self.root, report)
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
        changed, refused = repin.apply_report(self.root, report)
        self.assertEqual(changed, [])
        self.assertIn("changed since the report", refused[0]["reason"])

    def test_the_command_applies_a_saved_report(self):
        report = self.report({"moved": {"lines": [record(0, line_of("assert_stats("), (1000, 20, 3), (1001, 20, 3))]}})
        path = self.root / "report.json"
        path.write_text(json.dumps(report))
        with patch("builtins.print") as printed:
            self.assertEqual(repin.main(["apply", "--report", str(path)], root=self.root), 0)
        self.assertIn("changed 1 literals, refused 0 pins", printed.call_args[0][0])
        self.assertIn("work: 1_001", (self.root / SAMPLE).read_text())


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
