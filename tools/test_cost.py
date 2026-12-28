import collections
import contextlib
import io
import os
import threading
import time
from pathlib import Path
import stat
import sys
import tempfile
import unittest
from unittest import mock

import cost


@contextlib.contextmanager
def quiet_stdout():
    """Keep the cost tools' stdout out of the test log; the CI step runs them directly and needs
    their reports there. Stderr stays visible, so a failing test still shows its assertion."""
    sys.stdout.flush()
    saved = os.dup(1)
    try:
        null = os.open(os.devnull, os.O_WRONLY)
        try:
            os.dup2(null, 1)
            try:
                yield
            finally:
                sys.stdout.flush()
                os.dup2(saved, 1)
        finally:
            os.close(null)
    finally:
        os.close(saved)


FAKE_WORKER = """#!{python}
import os, sys, time
names = []
with open(os.environ["RILL_M5_COST_LIST"]) as list_file:
    for line in list_file:
        line = line.rstrip("\\n")
        if line:
            names.append(line.split("\\t")[0])
out = open(os.environ["RILL_M5_COST_OUT"], "a")
invocations = os.environ.get("RILL_M5_COST_INVOCATIONS")
def write(row):
    out.write(row + "\\n")
    out.flush()
def note(name):
    if invocations:
        with open(invocations, "a") as log:
            log.write(name + "\\n")
for name in names:
    note(name)
    if name.startswith("silent-"):
        time.sleep(600)
    write("STARTED\\t" + name)
    if name.startswith("crash-"):
        os._exit(134)
    if name.startswith("hang-"):
        time.sleep(600)
    if name.startswith("panic-"):
        write(name + "\\t-\\t-\\tpanic: the harness broke\\t-\\t-\\t-")
    elif name.startswith("missing-"):
        write(name + "\\t-\\t-\\tmissing file\\t-\\t-\\t-")
    else:
        write(name + "\\trun\ttyped\tChecked\t10\t7\t3")
        write(name + "\\trun\tgraph\tIncomplete\t5\t4\t2")
    if name.startswith("done-"):
        break
write("DONE")
out.close()
if any(name.startswith("wait-") for name in names):
    time.sleep(1)
    marker = os.environ.get("RILL_M5_COST_EXITMARKER")
    if marker:
        with open(marker, "w") as handle:
            handle.write("exited\\n")
"""

STATUS = """# comment
program\tmode\tload\ttyped\tchecked\tincomplete\tsource_rejected\tresource_limit\truns\tslice
hello-world\trun\tok\tChecked\t1\t0\t0\t0\t-\t1
hello-world\ttest\tok\tChecked\t1\t0\t0\t0\t-\t1
string-append\trun\tok\tChecked\t1\t0\t0\t0\t-\t1
string-append-growth\trun\tok\tChecked\t1\t0\t0\t0\t-\t1
prototypes/00-hello.rill\trun\tok\tChecked\t1\t0\t0\t0\t-\t1
prototypes/21-diagnostics/empty.rill\trun\tok\tChecked\t2\t0\t0\t0\t-\tA
prototypes/07-modules/main.rill\trun\tok\tChecked\t13\t0\t0\t0\t-\t4
"""

PROTOTYPE_STATUS_RS = '''const HELLO_WORLD: &str = "import std::log;\\n\\nlog(\\"hello world\\");\\n";
const STRING_APPEND: &str = include_str!("../../../../tests/prototypes/string-append.rill");
'''


class CostDriverTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="rill-cost-driver-")).resolve()
        self.spawns = []
        self.worker = self.root / "fake-worker"
        self.worker.write_text(FAKE_WORKER.format(python=sys.executable))
        self.worker.chmod(self.worker.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        (self.root / "tests" / "cost").mkdir(parents=True)
        status = self.root / "crates" / "compiler-tests" / "tests" / "m5"
        status.mkdir(parents=True)
        (status / "prototype-status.tsv").write_text(STATUS)
        (status / "prototype_status.rs").write_text(PROTOTYPE_STATUS_RS)
        prototypes = self.root / "prototypes"
        (prototypes / "21-diagnostics").mkdir(parents=True)
        (prototypes / "00-hello.rill").write_text("import std::log;\nlog(\"hi\");\n")
        (prototypes / "21-diagnostics" / "empty.rill").write_text("")
        modules = prototypes / "07-modules"
        modules.mkdir()
        (modules / "main.rill").write_text("import std::log;\n")
        embedded = self.root / "tests" / "prototypes"
        embedded.mkdir(parents=True)
        (embedded / "string-append.rill").write_text("import std::log;\n")
        (embedded / "string-append-growth.rill").write_text("import std::log;\n")

    def tearDown(self):
        for process in self.spawns:
            if process.poll() is None:
                cost.kill(process)
        import shutil
        shutil.rmtree(self.root, ignore_errors=True)

    def run_driver(self, *args):
        argv = ["--bin", str(self.worker), *args]
        with quiet_stdout():
            return cost.main(argv, root=self.root)

    # Failure-only bounds: the start-up waits below end when their condition holds or the
    # worker finishes or exits, long before these; a limit is reached only in a failing run.
    WAIT_LIMIT = 120.0
    BARRIER_LIMIT = 60.0

    def patched_monitor(self, ready):
        """Patch cost.monitor so worker start-up happens before the driver's per-program
        timeout: record every spawned worker, wait until ready(process, out, text) holds or
        that worker ends on its own, then call the real monitor with the test's timeout."""
        real_monitor = cost.monitor

        def monitor(process, out, timeout):
            self.spawns.append(process)
            deadline = time.monotonic() + self.WAIT_LIMIT
            while time.monotonic() < deadline:
                text = out.read_text() if out.exists() else ""
                if ready(process, out, text) or text.endswith("DONE\n") or process.poll() is not None:
                    break
                time.sleep(0.01)
            return real_monitor(process, out, timeout)

        return mock.patch.object(cost, "monitor", monitor)

    def assertWorkersDead(self):
        """Every worker the driver spawned has exited: a hung program was killed rather
        than waited out or orphaned. Assert before tearDown cleans up leftovers."""
        for process in self.spawns:
            self.assertIsNotNone(process.poll(), f"worker pid {process.pid} survived the driver")

    def test_shards_run_concurrently(self):
        self.empty_status()
        for index in range(4):
            self.corpus(f"prog-{index}.rill", "x")
        barrier = threading.Barrier(4)

        def meet(process, out, text):
            try:
                barrier.wait(timeout=self.BARRIER_LIMIT)
            except threading.BrokenBarrierError:
                raise AssertionError(
                    "fewer than 4 shards reached monitor: the shards ran one after another"
                ) from None
            return True

        with self.patched_monitor(meet):
            self.assertEqual(self.run_driver("--jobs", "4"), 0)

    def test_relative_paths_resolve_against_the_working_directory(self):
        sandbox = self.root / "sandbox"
        (sandbox / "corpus").mkdir(parents=True)
        (sandbox / "corpus" / "rel.rill").write_text("x")
        status = sandbox / "crates" / "compiler-tests" / "tests" / "m5"
        status.mkdir(parents=True)
        (status / "prototype-status.tsv").write_text(
            "# comment\nprogram\tmode\tload\ttyped\tchecked\tincomplete\tsource_rejected\tresource_limit\truns\tslice\n"
        )
        previous = os.getcwd()
        os.chdir(sandbox)
        self.addCleanup(os.chdir, previous)
        argv = ["--bin", str(self.worker), "--jobs", "1", "--corpus", "corpus",
                "--out", "target/cost/cost.tsv"]
        with quiet_stdout():
            status = cost.main(argv, root=sandbox)
        self.assertEqual(status, 0)
        self.assertIn("rel.rill", (sandbox / "target" / "cost" / "cost.tsv").read_text())
        listing = (sandbox / "target" / "cost" / "shard-0.list").read_text().splitlines()
        self.assertTrue(listing)
        for row in listing:
            fields = row.split("\t")
            self.assertTrue(fields[2].startswith("/"), f"a staged path is not absolute: {fields}")

    def test_stale_outputs_do_not_survive_a_failure(self):
        out = self.root / "target" / "cost"
        out.mkdir(parents=True)
        (out / "cost.tsv").write_text("stale\n")
        (out / "unanswered.tsv").write_text("stale\n")
        self.assertEqual(self.run_driver("--corpus", str(self.root / "no-such-corship")), 2)
        self.assertFalse((out / "cost.tsv").exists())
        self.assertFalse((out / "unanswered.tsv").exists())

    def test_a_failing_build_deletes_the_stale_outputs_before_it_builds(self):
        out = self.root / "target" / "cost"
        out.mkdir(parents=True)
        (out / "cost.tsv").write_text("stale\n")
        (out / "unanswered.tsv").write_text("stale\n")
        fake_bin = self.root / "bin"
        fake_bin.mkdir()
        cargo = fake_bin / "cargo"
        cargo.write_text("#!/bin/sh\nexit 1\n")
        cargo.chmod(cargo.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        previous = os.environ["PATH"]
        os.environ["PATH"] = f"{fake_bin}{os.pathsep}{previous}"
        self.addCleanup(lambda: os.environ.__setitem__("PATH", previous))
        with quiet_stdout():
            status = cost.main(["--corpus", str(self.root / "tests" / "cost"), "--jobs", "1"], root=self.root)
        self.assertEqual(status, 2)
        self.assertFalse((out / "cost.tsv").exists())
        self.assertFalse((out / "unanswered.tsv").exists())

    def test_a_worker_that_hangs_before_measuring_anything_is_killed_and_fails(self):
        self.empty_status()
        self.corpus("silent-one.rill", "x")
        invocations = self.root / "invocations.log"
        os.environ["RILL_M5_COST_INVOCATIONS"] = str(invocations)
        self.addCleanup(os.environ.pop, "RILL_M5_COST_INVOCATIONS", None)
        noted = []

        def reached_loop(process, out, text):
            if not noted and invocations.exists() and "silent-one.rill" in invocations.read_text():
                noted.append(time.monotonic())
            return bool(noted)

        errors = io.StringIO()
        with contextlib.redirect_stderr(errors), self.patched_monitor(reached_loop):
            status = self.run_driver("--jobs", "1", "--timeout", "1")
        self.assertEqual(status, 2)
        self.assertIn("ended (timeout) before measuring anything", errors.getvalue())
        self.assertWorkersDead()
        # The 15 s bound shows the driver's timeout ended the run rather than the worker's
        # 600 s sleep; assertWorkersDead above proves the kill. The clock starts when the
        # worker is proven running, so start-up time is not part of it.
        self.assertTrue(noted, "the worker never reached its loop: start-up, not the hang, was killed")
        self.assertLess(time.monotonic() - noted[0], 15.0)

    def test_a_crash_resumes_after_the_blamed_program_without_re_measuring_the_earlier_ones(self):
        self.empty_status()
        for name in ("a", "crash-x", "c", "d"):
            self.corpus(f"{name}.rill", "x")
        invocations = self.root / "invocations.log"
        os.environ["RILL_M5_COST_INVOCATIONS"] = str(invocations)
        self.addCleanup(os.environ.pop, "RILL_M5_COST_INVOCATIONS", None)
        self.assertEqual(self.run_driver("--jobs", "1"), 1)
        counts = collections.Counter(invocations.read_text().split())
        self.assertEqual(counts, collections.Counter({"a.rill": 1, "crash-x.rill": 1, "c.rill": 1, "d.rill": 1}))

    def test_a_directory_inside_a_family_without_main_rill_is_no_answer_and_its_files_are_not_programs(self):
        self.empty_status()
        self.corpus("family/broken/helper.rill", "x")
        self.corpus("family/good.rill", "x")
        self.assertEqual(self.run_driver("--jobs", "1"), 1)
        self.assertIn("family/good.rill\trun\ttyped", self.read("target/cost/cost.tsv"))
        self.assertNotIn("helper.rill", self.read("target/cost/cost.tsv"))
        self.assertTrue(
            self.read("target/cost/unanswered.tsv").startswith("family/broken\tno main.rill")
        )

    def test_a_worker_that_sleeps_after_done_is_not_raced(self):
        self.empty_status()
        self.corpus("wait-one.rill", "x")
        marker = self.root / "worker-exited"
        os.environ["RILL_M5_COST_EXITMARKER"] = str(marker)
        self.addCleanup(os.environ.pop, "RILL_M5_COST_EXITMARKER", None)
        self.assertEqual(self.run_driver("--jobs", "1"), 0)
        self.assertIn("wait-one.rill\trun\ttyped", self.read("target/cost/cost.tsv"))
        self.assertTrue(marker.exists(), "the driver returned before the worker exited")

    def corpus(self, name, text):
        path = self.root / "tests" / "cost" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    def empty_status(self):
        status = self.root / "crates" / "compiler-tests" / "tests" / "m5" / "prototype-status.tsv"
        status.write_text("# comment\nprogram\tmode\tload\ttyped\tchecked\tincomplete\tsource_rejected\tresource_limit\truns\tslice\n")

    def read(self, relative):
        return (self.root / relative).read_text()

    def test_measures_every_program_and_writes_the_seven_column_table(self):
        self.empty_status()
        self.corpus("alpha.rill", "import std::log;\n")
        self.assertEqual(self.run_driver("--jobs", "1"), 0)
        self.assertEqual(
            self.read("target/cost/cost.tsv"),
            "program\tmode\tanalysis\toutcome\twork\tentries\tdepth\n"
            "alpha.rill\trun\ttyped\tChecked\t10\t7\t3\n"
            "alpha.rill\trun\tgraph\tIncomplete\t5\t4\t2\n",
        )
        self.assertEqual(self.read("target/cost/unanswered.tsv"), "")

    def test_rows_sort_by_program_then_mode_then_analysis(self):
        self.empty_status()
        self.corpus("b.rill", "import std::log;\n")
        self.corpus("a.rill", "import std::log;\n")
        self.assertEqual(self.run_driver("--jobs", "1"), 0)
        lines = self.read("target/cost/cost.tsv").splitlines()
        self.assertEqual(lines[1].split("\t")[0], "a.rill")
        self.assertEqual(lines[-1].split("\t")[0], "b.rill")

    def test_a_crashed_program_is_blamed_and_the_programs_after_it_are_still_measured(self):
        self.corpus("crash-one.rill", "x")
        self.corpus("after-crash.rill", "x")
        self.assertEqual(self.run_driver("--jobs", "1"), 1)
        self.assertIn(
            "after-crash.rill\trun\ttyped\tChecked\t10\t7\t3", self.read("target/cost/cost.tsv")
        )
        unanswered = self.read("target/cost/unanswered.tsv")
        self.assertTrue(unanswered.startswith("crash-one.rill\tcrashed"), unanswered)
        self.assertNotIn("after-crash", unanswered)

    def test_a_hung_program_is_killed_blamed_and_the_rest_still_run(self):
        self.corpus("hang-one.rill", "x")
        self.corpus("later.rill", "x")

        def hung(process, out, text):
            return "STARTED\thang-one.rill" in text

        with self.patched_monitor(hung):
            status = self.run_driver("--jobs", "1", "--timeout", "1")
        self.assertEqual(status, 1)
        self.assertIn("later.rill\trun\ttyped", self.read("target/cost/cost.tsv"))
        self.assertTrue(
            self.read("target/cost/unanswered.tsv").startswith("hang-one.rill\ttimeout")
        )
        self.assertWorkersDead()

    def test_a_panic_is_listed_with_its_reason_and_fails_the_task(self):
        self.corpus("panic-one.rill", "x")
        self.assertEqual(self.run_driver("--jobs", "1"), 1)
        self.assertEqual(
            self.read("target/cost/unanswered.tsv"),
            "panic-one.rill\tpanic: the harness broke\n",
        )

    def test_a_missing_file_is_listed_with_its_reason(self):
        self.corpus("missing-one.rill", "x")
        self.assertEqual(self.run_driver("--jobs", "1"), 1)
        self.assertEqual(
            self.read("target/cost/unanswered.tsv"), "missing-one.rill\tmissing file\n"
        )

    def test_corpus_directories_group_programs_and_a_plain_directory_is_walked_not_a_program(self):
        self.corpus("family/one.rill", "x")
        self.corpus("family/two/main.rill", "x")
        (self.root / "tests" / "cost" / "notes").mkdir()
        (self.root / "tests" / "cost" / "notes" / "readme.txt").write_text("not a program\n")
        (self.root / "tests" / "cost" / ".gitattributes").write_text("* -whitespace\n")
        self.assertEqual(self.run_driver("--jobs", "1"), 0)
        table = self.read("target/cost/cost.tsv")
        self.assertIn("family/one.rill\trun\ttyped", table)
        self.assertIn("family/two/main.rill\trun\ttyped", table)
        self.assertNotIn("readme.txt", table)
        self.assertNotIn(".gitattributes", table)
        self.assertEqual(self.read("target/cost/unanswered.tsv"), "")

    def test_two_runs_write_byte_identical_tables(self):
        self.corpus("alpha.rill", "import std::log;\n")
        self.assertEqual(self.run_driver("--jobs", "2"), 0)
        first = (self.root / "target" / "cost" / "cost.tsv").read_bytes()
        self.assertEqual(self.run_driver("--jobs", "2"), 0)
        self.assertEqual(first, (self.root / "target" / "cost" / "cost.tsv").read_bytes())

    def test_prototypes_are_taken_from_the_status_table_under_their_listed_names(self):
        self.assertEqual(self.run_driver("--jobs", "1"), 0)
        listed = self.read("target/cost/cost.tsv")
        for name in [
            "hello-world",
            "string-append",
            "string-append-growth",
            "prototypes/00-hello.rill",
            "prototypes/07-modules/main.rill",
            "prototypes/21-diagnostics/empty.rill",
        ]:
            self.assertIn(name + "\trun\t", listed, f"{name} missing from:\n{listed}")

    def test_hello_world_is_measured_from_the_constant_not_from_a_different_file(self):
        self.run_driver("--jobs", "1")
        lists = sorted((self.root / "target" / "cost").glob("shard-*.list"))
        self.assertEqual(len(lists), 1)
        staged = Path(lists[0].read_text().split("\t")[2])
        self.assertEqual(staged.read_text(), 'import std::log;\n\nlog("hello world");\n')

    def test_a_prototype_of_several_files_is_staged_as_its_directory_with_its_entry(self):
        self.run_driver("--jobs", "1")
        rows = (self.root / "target" / "cost" / "shard-0.list").read_text().splitlines()
        entry = [row.split("\t") for row in rows if row.startswith("prototypes/07-modules")]
        self.assertEqual(entry, [["prototypes/07-modules/main.rill", "dir",
                                  str(self.root / "prototypes" / "07-modules"), "main.rill"]])

    def test_a_listed_prototype_that_is_missing_is_reported(self):
        (self.root / "prototypes" / "00-hello.rill").unlink()
        self.assertEqual(self.run_driver("--jobs", "1"), 1)
        self.assertTrue(
            self.read("target/cost/unanswered.tsv").startswith(
                "prototypes/00-hello.rill\tmissing file"
            )
        )

    def test_the_status_file_can_name_prototypes_of_another_tree(self):
        (self.root / "prototypes" / "01-extra.rill").write_text("import std::log;\n")
        other = self.root / "other-tree"
        other.mkdir()
        (other / "prototype-status.tsv").write_text(
            "# comment\nprogram\tmode\tload\ttyped\tchecked\tincomplete\tsource_rejected\tresource_limit\truns\tslice\n"
            "prototypes/01-extra.rill\trun	ok	Checked	1	0	0	0	-	1\n"
        )
        self.assertEqual(
            self.run_driver("--jobs", "1", "--status", str(other / "prototype-status.tsv")), 0
        )
        listed = self.read("target/cost/cost.tsv")
        self.assertIn("prototypes/01-extra.rill\trun	", listed)
        self.assertNotIn("prototypes/00-hello.rill", listed)

    def test_a_name_that_is_neither_prototypes_nor_embedded_fails_the_run(self):
        status = self.root / "crates" / "compiler-tests" / "tests" / "m5" / "prototype-status.tsv"
        status.write_text(STATUS + "mystery/program.rill\trun\tok\t-\t-\t-\t-\t-\t-\t1\n")
        self.assertNotEqual(self.run_driver("--jobs", "1"), 0)


if __name__ == "__main__":
    unittest.main()