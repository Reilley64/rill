"""Tests for tools/macos-image/watch-run.py: the watched command owns a process
group, and every stop path — timeout, host limit, signal to the watcher or a
silent stall — ends the whole group and leaves no member alive. The runs use
a temp disk path and non-binding limits, so they pass off macOS too."""
import io
from contextlib import redirect_stderr
import importlib.util
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import unittest

WATCH_RUN = Path(__file__).resolve().parent / "macos-image" / "watch-run.py"

# A watched command that survives SIGTERM, so only the kill path can end it.
UNYIELDING = "trap '' TERM; echo $$ > {pidfile}; while :; do sleep 0.2; done"


def load_watch_run():
    spec = importlib.util.spec_from_file_location("watch_run", WATCH_RUN)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def pid_is_gone(pid):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return True
        time.sleep(0.1)
    return False


class WatchRunTests(unittest.TestCase):
    def portable(self, directory):
        return ["--disk-path", directory, "--max-load", "100", "--min-disk-gb", "0"]

    def test_the_command_status_passes_through(self):
        module = load_watch_run()
        with tempfile.TemporaryDirectory() as directory:
            flags = self.portable(directory)
            self.assertEqual(module.main(["--timeout", "30"] + flags + ["--", "/bin/sh", "-c", "exit 5"]), 5)
            self.assertEqual(module.main(["--timeout", "30"] + flags + ["--", "/bin/sh", "-c", "exit 0"]), 0)

    def test_the_signal_handlers_are_restored_after_a_run(self):
        module = load_watch_run()
        before = {sig: signal.getsignal(sig) for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)}
        with tempfile.TemporaryDirectory() as directory:
            module.main(["--timeout", "30"] + self.portable(directory) + ["--", "/bin/sh", "-c", "exit 0"])
        for sig, handler in before.items():
            self.assertIs(signal.getsignal(sig), handler)

    def test_the_timeout_stops_the_whole_group(self):
        module = load_watch_run()
        with tempfile.TemporaryDirectory() as directory:
            pidfile = Path(directory) / "pid"
            code = module.main(["--timeout", "1", "--term-grace-s", "1"] + self.portable(directory) +
                               ["--", "/bin/sh", "-c", UNYIELDING.format(pidfile=pidfile)])
            self.assertEqual(code, 70)
            self.assertTrue(pid_is_gone(int(pidfile.read_text())), "the watched process survived")

    def test_a_silent_command_is_stopped_at_the_stall_bound(self):
        module = load_watch_run()
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / "build.log"
            err = io.StringIO()
            with redirect_stderr(err):
                code = module.main(["--timeout", "30", "--max-stall-s", "1", "--term-grace-s", "1"] +
                                   self.portable(directory) + ["--log", str(log), "--",
                                   "/bin/sh", "-c", UNYIELDING.format(pidfile=Path(directory) / "pid")])
            self.assertEqual(code, 70)
            # Every stop path exits 70, so the reason is what pins the bound.
            self.assertIn("no output", err.getvalue())

    def test_a_host_load_stop_reports_its_reason(self):
        module = load_watch_run()
        with tempfile.TemporaryDirectory() as directory:
            err = io.StringIO()
            with redirect_stderr(err):
                code = module.main(["--timeout", "30", "--term-grace-s", "1", "--disk-path", directory,
                                    "--max-load", "-1", "--min-disk-gb", "0"] +
                                   ["--", "/bin/sh", "-c", UNYIELDING.format(pidfile=Path(directory) / "pid")])
            self.assertEqual(code, 70)
            self.assertIn("host load", err.getvalue())

    def test_a_low_disk_stop_reports_its_reason(self):
        module = load_watch_run()
        with tempfile.TemporaryDirectory() as directory:
            err = io.StringIO()
            with redirect_stderr(err):
                code = module.main(["--timeout", "30", "--term-grace-s", "1", "--max-load", "100",
                                    "--min-disk-gb", "100000", "--disk-path", directory] +
                                   ["--", "/bin/sh", "-c", UNYIELDING.format(pidfile=Path(directory) / "pid")])
            self.assertEqual(code, 70)
            self.assertIn("disk", err.getvalue())

    def test_a_child_that_ignores_term_is_killed_after_the_leader_dies(self):
        module = load_watch_run()
        with tempfile.TemporaryDirectory() as directory:
            pidfile = Path(directory) / "pid"
            script = Path(directory) / "group.sh"
            # The watched shell exits on TERM; its child ignores it and lives
            # unless the kill reaches the whole group after the leader is gone.
            script.write_text(
                "#!/bin/sh\n"
                f"/bin/sh -c \"trap '' TERM; echo \\$\\$ > {pidfile}; "
                "while :; do sleep 0.2; done\" &\n"
                "wait\n"
            )
            code = module.main(["--timeout", "1", "--term-grace-s", "1"] + self.portable(directory) +
                               ["--", "/bin/sh", str(script)])
            self.assertEqual(code, 70)
            self.assertTrue(pid_is_gone(int(pidfile.read_text())),
                            "the group member survived its leader")

    def test_a_signal_to_the_watcher_stops_the_group(self):
        with tempfile.TemporaryDirectory() as directory:
            pidfile = Path(directory) / "pid"
            watcher = subprocess.Popen(
                [sys.executable, "-B", str(WATCH_RUN), "--timeout", "60", "--term-grace-s", "1"] +
                self.portable(directory) +
                ["--", "/bin/sh", "-c", UNYIELDING.format(pidfile=pidfile)],
                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            try:
                deadline = time.monotonic() + 10
                while not pidfile.exists() and time.monotonic() < deadline:
                    time.sleep(0.1)
                self.assertTrue(pidfile.exists(), "the watched command never started")
                watcher.send_signal(signal.SIGTERM)
                self.assertEqual(watcher.wait(timeout=30), 70)
                self.assertTrue(pid_is_gone(int(pidfile.read_text())),
                                "the watched process survived the signal to the watcher")
            finally:
                if watcher.poll() is None:
                    watcher.kill()
                    watcher.wait(timeout=10)
                if pidfile.exists():
                    try:
                        os.kill(int(pidfile.read_text()), signal.SIGKILL)
                    except ProcessLookupError:
                        pass


if __name__ == "__main__":
    unittest.main()
