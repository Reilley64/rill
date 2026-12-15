import io
import subprocess
import tempfile
import unittest
from pathlib import Path

import repeat


class Runner:
    """Stands in for subprocess: records commands, fails the build or the listed runs."""

    def __init__(self, failing_runs=(), build_status=0):
        self.failing_runs = set(failing_runs)
        self.build_status = build_status
        self.commands = []

    def __call__(self, command):
        self.commands.append(command)
        if "--no-run" in command:
            return subprocess.CompletedProcess(command, self.build_status, stdout="build output\n")
        number = len(self.commands) - 1
        status = 101 if number in self.failing_runs else 0
        return subprocess.CompletedProcess(command, status, stdout=f"output of run {number}\n")


class RepeatTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.logs = Path(directory.name)

    def repeat(self, argv, runner):
        out, err = io.StringIO(), io.StringIO()
        status = repeat.main(argv, run=runner, logs=self.logs, out=out, err=err)
        return status, out.getvalue(), err.getvalue()

    def test_a_target_is_a_package_and_a_test_binary_joined_by_a_colon(self):
        runner = Runner()
        self.repeat(["rill-runtime:harness", "2", "27"], runner)
        self.assertEqual(
            runner.commands[0],
            ["cargo", "test", "--locked", "-p", "rill-runtime", "--test", "harness", "--no-run"],
        )
        self.assertEqual(
            runner.commands[1],
            ["cargo", "test", "--locked", "-p", "rill-runtime", "--test", "harness", "--", "--test-threads=27"],
        )

    def test_the_target_is_built_once_and_run_that_many_times(self):
        runner = Runner()
        self.repeat(["rill-runtime:harness", "5", "3"], runner)
        builds = [command for command in runner.commands if "--no-run" in command]
        self.assertEqual(len(builds), 1)
        self.assertEqual(len(runner.commands), 6)

    def test_every_run_passing_exits_zero_and_prints_the_count(self):
        status, out, _ = self.repeat(["rill-runtime:harness", "4", "8"], Runner())
        self.assertEqual(status, 0)
        self.assertEqual(out.splitlines(), ["runs=4 threads=8 failed=0"])

    def test_each_failed_run_gets_a_line_and_the_exit_status_is_their_count(self):
        status, out, _ = self.repeat(["rill-runtime:harness", "5", "8"], Runner(failing_runs={2, 4}))
        lines = out.splitlines()
        self.assertEqual(status, 2)
        self.assertEqual(len(lines), 3)
        self.assertTrue(lines[0].startswith("run 2 FAILED (status 101)"), lines[0])
        self.assertTrue(lines[1].startswith("run 4 FAILED (status 101)"), lines[1])
        self.assertEqual(lines[2], "runs=5 threads=8 failed=2")

    def test_a_failed_run_keeps_its_output_in_the_log_its_line_names(self):
        _, out, _ = self.repeat(["rill-runtime:harness", "3", "8"], Runner(failing_runs={2}))
        path = Path(out.splitlines()[0].rsplit(" ", 1)[1])
        self.assertEqual(path.parent, self.logs)
        self.assertEqual(path.read_text(), "output of run 2\n")

    def test_a_failure_count_above_255_exits_255(self):
        runner = Runner(failing_runs=range(1, 301))
        status, out, _ = self.repeat(["rill-runtime:harness", "300", "8"], runner)
        self.assertEqual(status, 255)
        self.assertEqual(out.splitlines()[-1], "runs=300 threads=8 failed=300")

    def test_a_build_failure_runs_nothing_and_exits_2_with_the_build_output(self):
        runner = Runner(build_status=101)
        status, out, err = self.repeat(["rill-runtime:harness", "3", "8"], runner)
        self.assertEqual(status, 2)
        self.assertEqual(len(runner.commands), 1)
        self.assertEqual(out, "")
        self.assertIn("build output", err)

    def test_bad_arguments_exit_2_with_a_usage_line_and_run_nothing(self):
        for argv in (
            [],
            ["rill-runtime:harness", "3"],
            ["rill-runtime:harness", "3", "8", "9"],
            ["harness", "3", "8"],
            ["rill-runtime:", "3", "8"],
            [":harness", "3", "8"],
            ["rill-runtime:harness", "0", "8"],
            ["rill-runtime:harness", "3", "0"],
            ["rill-runtime:harness", "many", "8"],
            ["rill-runtime:harness", "3", "-1"],
        ):
            with self.subTest(argv=argv):
                runner = Runner()
                status, out, err = self.repeat(argv, runner)
                self.assertEqual(status, 2)
                self.assertEqual(runner.commands, [])
                self.assertEqual(out, "")
                self.assertIn("usage:", err)


if __name__ == "__main__":
    unittest.main()
