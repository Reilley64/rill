"""Tests for the base-vs-head program comparison tool.

Most tests drive the public command line with stub installation prefixes
whose bin/rill is a small script, so no LLVM and no compiler build is needed.
A few tests import the module in process instead, to patch it or call one of
its functions.
"""
import os
from pathlib import Path
import re
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
TOOL = ROOT / "tools" / "compare_programs.py"


def write_script(path, body):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("#!/bin/sh\n" + body)
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def make_prefix(root, name, body):
    prefix = root / name
    write_script(prefix / "bin" / "rill", body)
    return prefix


RAN = 'echo out\nexit 0\n'
REFUSES = 'echo "error[R0605]: valid source whose shape the compiler cannot compile yet" >&2\nexit 1\n'
LIMITS = 'echo "rill: analysis is incomplete: reached work 2000000 of 2000000; this is not a passed check" >&2\nexit 3\n'

# The endings of the module docstring's table, each stub printing what the driver prints at
# ed2d8b82 (crates/cli/src/check.rs, compile.rs, driver.rs, report.rs and the runtime).
NEUTRAL = {"check": "exit 0\n", "run": "echo out\nexit 0\n",
           "test": "echo \"rill: 0 discovered, 0 evaluated, 0 passed, 0 failed\" >&2\nexit 0\n"}
ENDINGS = {
    "check": {
        "ck_ok": NEUTRAL["check"],
        "ck_src": 'echo "error[R0605]: valid source whose shape the compiler cannot compile yet" >&2\nexit 1\n',
        "ck_src2": 'echo "error[R0200]: value used after it was moved" >&2\nexit 1\n',
        "ck_r0602": 'echo "error[R0602]: installed source differs from toolchain pin: std/source.rill" >&2\nexit 1\n',
        "ck_r0603": 'echo "error[R0603]: entry \'a.rill\' is not a readable file" >&2\nexit 2\n',
        "ck_r0604": 'echo "error[R0604]: No such file or directory (os error 2): a.rill" >&2\nexit 1\n',
        "ck_noanswer": "head -c 2000000 /dev/zero\nexit 0\n",
        "ck_r9000": 'echo "error[R9000]: the program is rejected for a finding this report does not locate" >&2\nexit 3\n',
        "ck_limit": LIMITS,
        "ck_rill_died": 'echo "thread \'main\' panicked at crates/cli/src/check.rs:1:1: boom" >&2\nexit 101\n',
        "ck_sig": "kill -SEGV $$\n",
    },
    "run": {
        "rn_ok": NEUTRAL["run"],
        "rn_ok2": "echo other\nexit 0\n",
        "rn_panic": 'echo "panic: boom" >&2\nexit 101\n',
        "rn_sig": "kill -SEGV $$\n",
        "rn_rill_died": 'echo "thread \'main\' panicked at crates/codegen-llvm/src/lower.rs:1:1: boom" >&2\nexit 101\n',
        "rn_src": 'echo "error[R0605]: valid source whose shape the compiler cannot compile yet" >&2\nexit 1\n',
        "rn_r0602": 'echo "error[R0602]: the installation has no runtime archive at lib/rill/runtime/t/librill_runtime.a" >&2\nexit 1\n',
        "rn_r0603": 'echo "error[R0603]: expected at most one entry path; use \'rill --help\'" >&2\nexit 2\n',
        "rn_r0604": 'echo "error[R0604]: cc failed to link the program (exit status: 1)" >&2\nexit 1\n',
        "rn_r9000": 'echo "error[R9000]: the backend failed: z; this is a compiler failure, not a source error" >&2\nexit 3\n',
        "rn_limit": LIMITS,
        "rn_noanswer": "head -c 2000000 /dev/zero\nexit 0\n",
    },
    "test": {
        "rt_pass": 'echo "a.rill:1:8: pass" >&2\necho "rill: 1 discovered, 1 evaluated, 1 passed, 0 failed" >&2\nexit 0\n',
        "rt_fail": 'echo "a.rill:1:8: fail: e == 1" >&2\necho "rill: 1 discovered, 1 evaluated, 0 passed, 1 failed" >&2\nexit 1\n',
        "rt_panic": ('echo "rill: 1 discovered, 0 evaluated, 0 passed, 0 failed" >&2\n'
                     'echo "rill: ended early: the test program panicked" >&2\n'
                     'echo "rill: first expectation without a record: a.rill:1:8: e" >&2\n'
                     "exit 1\n"),
        "rt_signal": ('echo "rill: 1 discovered, 0 evaluated, 0 passed, 0 failed" >&2\n'
                      'echo "rill: ended early: a signal ended the test program (11)" >&2\n'
                      'echo "rill: first expectation without a record: a.rill:1:8: e" >&2\n'
                      "exit 1\n"),
        "rt_impossible": 'echo "error[R9000]: the test program\'s records cannot be correct: a line is not a record; this is a tool failure, not a test result" >&2\nexit 3\n',
        "rt_src": 'echo "error[R0605]: valid source whose shape the compiler cannot compile yet" >&2\nexit 1\n',
        "rt_r0602": 'echo "error[R0602]: the installation has no runtime archive at lib/rill/runtime/t/librill_runtime_test.a" >&2\nexit 1\n',
        "rt_r0603": 'echo "error[R0603]: command options are not supported besides --report-format and --report-file; use \'rill --help\'" >&2\nexit 2\n',
        "rt_r0604": 'echo "error[R0604]: cannot run the test program: no such file or directory (os error 2)" >&2\nexit 1\n',
        "rt_backend": 'echo "error[R9000]: the backend failed: z; this is a compiler failure, not a source error" >&2\nexit 3\n',
        "rt_limit": LIMITS,
        "rt_rill_died": 'echo "thread \'main\' panicked at crates/cli/src/driver.rs:1:1: boom" >&2\nexit 101\n',
        "rt_interrupted": ('echo "rill: 1 discovered, 0 evaluated, 0 passed, 0 failed" >&2\n'
                           'echo "rill: ended early: rill was interrupted by signal 15" >&2\n'
                           "exit 143\n"),
        "rt_noanswer": "head -c 2000000 /dev/zero\nexit 0\n",
    },
}

# The class of every ending, from the table: ran and crashed are the base-ran group; a head
# in the crash or rill-died sets is a crash at the head; the refused group covers source
# refusals, the toolchain codes and the limit stop; no-answer is the output cap.
CLASS_RAN = frozenset({"ck_ok", "rn_ok", "rn_ok2", "rn_panic", "rt_pass", "rt_fail", "rt_panic"})
CLASS_CRASHED = frozenset({"rn_sig", "rt_signal"})
CLASS_RILL_DIED = frozenset({"ck_rill_died", "ck_sig", "rn_rill_died", "rt_rill_died", "rt_interrupted"})
CLASS_REFUSED = frozenset({"ck_src", "ck_src2", "ck_r0602", "ck_r0603", "ck_r0604", "ck_r9000",
                           "rn_src", "rn_r0602", "rn_r0603", "rn_r0604", "rn_r9000",
                           "rt_src", "rt_r0602", "rt_impossible", "rt_r0603", "rt_r0604",
                           "rt_backend"})
CLASS_LIMIT = frozenset({"ck_limit", "rn_limit", "rt_limit"})
CLASS_NO_ANSWER = frozenset({"ck_noanswer", "rn_noanswer", "rt_noanswer"})
BASE_RAN_OR_CRASHED = CLASS_RAN | CLASS_CRASHED
BASE_TOOLCHAIN_GROUP = CLASS_REFUSED | CLASS_LIMIT | CLASS_RILL_DIED


R0602_ENDINGS = frozenset({"ck_r0602", "rn_r0602", "rt_r0602"})
# An impossible record and a backend failure under test are both error[R9000] at status 3:
# the codes and the status agree, so they are same-refused whatever the message text (the
# table's RT5 and RT7). Written out, not derived.
SAME_REFUSED_BY_CODE = frozenset({("rt_impossible", "rt_backend"), ("rt_backend", "rt_impossible")})


def pair_expectations(command):
    """{(base ending, head ending): (verdict, fails)} for one command, from the literal
    class sets above — the table's verdict section expanded; never the tool's own rule. A pair
    carrying an R0602 ending fails the task whatever its verdict (C3)."""
    endings = tuple(ENDINGS[command])
    expected = {}
    for base in endings:
        for head in endings:
            if base in BASE_RAN_OR_CRASHED:
                if base == head:
                    expected[(base, head)] = ("same", False)
                elif head in CLASS_CRASHED or head in CLASS_RILL_DIED:
                    expected[(base, head)] = ("regression-crashed", True)
                elif head in CLASS_LIMIT:
                    expected[(base, head)] = ("regression-limit", True)
                elif head in CLASS_REFUSED:
                    expected[(base, head)] = ("regression-refused", True)
                elif head in CLASS_NO_ANSWER:
                    expected[(base, head)] = ("regression-no-answer", True)
                elif head in CLASS_RAN:
                    expected[(base, head)] = ("regression-changed", True)
                else:
                    raise AssertionError(f"{command}: uncategorised head ending {head}")
            elif base in BASE_TOOLCHAIN_GROUP:
                if head in CLASS_CRASHED or head in CLASS_RILL_DIED:
                    expected[(base, head)] = ("crashed", False)
                elif head in CLASS_RAN:
                    expected[(base, head)] = ("newly-accepted", False)
                elif head in CLASS_REFUSED or head in CLASS_LIMIT:
                    expected[(base, head)] = (("same-refused", False) if base == head
                                              else ("changed-refused", False))
                elif head in CLASS_NO_ANSWER:
                    expected[(base, head)] = ("no-answer", False)
                else:
                    raise AssertionError(f"{command}: uncategorised head ending {head}")
            elif base in CLASS_NO_ANSWER:
                expected[(base, head)] = ("no-answer", False)
            else:
                raise AssertionError(f"{command}: uncategorised base ending {base}")
    for (base, head), (verdict, fails) in expected.items():
        if base in R0602_ENDINGS or head in R0602_ENDINGS:
            expected[(base, head)] = (verdict, True)
        elif (base, head) in SAME_REFUSED_BY_CODE:
            expected[(base, head)] = ("same-refused", False)
    return expected


class CompareProgramsTest(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory(prefix="compare-programs-test-")
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.corpus = self.root / "corpus"
        self.corpus.mkdir()
        (self.corpus / "a.rill").write_text("log(\"a\");\n")
        (self.corpus / "b.rill").write_text("log(\"b\");\n")

    def run_tool(self, base_body=RAN, head_body=RAN, extra=(), timeout="5", out=None):
        base = make_prefix(self.root, "prefix-base", base_body)
        head = make_prefix(self.root, "prefix-head", head_body)
        out = out or (self.root / f"out-{len(list(self.root.glob('out-*')))}")
        command = [
            sys.executable, str(TOOL), "base-rev", "--head", "head-rev",
            "--base-prefix", str(base), "--head-prefix", str(head),
            "--corpus", str(self.corpus), "--timeout", timeout, "--out", str(out),
        ] + list(extra)
        result = subprocess.run(command, capture_output=True, text=True, timeout=180)
        return result, out

    def read(self, out, name):
        path = out / name
        self.assertTrue(path.is_file(), f"{name} was not written; tool output: {path}")
        return path.read_text()

    def test_identical_sides_pass_and_write_a_report(self):
        result, out = self.run_tool()
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        report = self.read(out, "report.tsv")
        self.assertIn("a.rill", report)
        self.assertIn("check", report)
        self.assertIn("run", report)
        self.assertIn("test", report)
        self.read(out, "summary.txt")

    def test_base_refused_program_accepted_at_head_is_newly_accepted_not_a_failure(self):
        result, out = self.run_tool(base_body=REFUSES)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("newly accepted: 6", summary)
        self.assertIn("a.rill check: base refused(1) -> head ran(0)", summary)

    def test_changed_output_at_head_fails(self):
        result, out = self.run_tool(head_body='echo different\nexit 0\n')
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        report = self.read(out, "report.tsv")
        self.assertIn("output", report)

    def test_both_refused_is_not_a_failure_even_when_the_diagnostic_changes(self):
        head = 'echo "error[R0200]: value used after it was moved" >&2\nexit 1\n'
        result, out = self.run_tool(base_body=REFUSES, head_body=head)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_timeout_is_reported_and_never_counted_as_equal(self):
        result, out = self.run_tool(head_body="sleep 30\n", timeout="5")
        # base ran and head timed out: a regression, reported as a timeout
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("a.rill check: base ran(0) -> head timed out", summary)
        self.assertIn("a.rill run: base ran(0) -> head timed out", summary)

    def test_both_timing_out_is_listed_and_does_not_fail(self):
        # a.rill times out at both ends; b.rill answers, so the comparison measured something.
        body = 'case "$2" in */a.rill) sleep 30;; *) echo out;; esac\nexit 0\n'
        result, out = self.run_tool(base_body=body, head_body=body, timeout="5")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("timeouts and no answers: 3", summary)
        self.assertIn("a.rill check: base timed out", summary)

    def test_a_timeout_kills_the_whole_process_group(self):
        # The stub hangs a.rill's check on a grandchild that ignores SIGTERM too and publishes
        # its pid once the handler is installed, so a slow machine cannot have the SIGTERM kill
        # it before it ignores any and leave the escalation untested. Nothing may survive.
        grandchild = self.root / "grandchild.pid"
        body = (
            'case "$2" in */a.rill) if [ "$1" = check ]; then\n'
            "  python3 -c 'import os, signal, time; signal.signal(signal.SIGTERM, signal.SIG_IGN); "
            f'open("{grandchild}", "w").write(str(os.getpid())); time.sleep(300)' "' &\n"
            "  wait\n"
            "fi;; esac\n"
            "echo out\n"
            "exit 0\n")
        result, out = self.run_tool(head_body=body, timeout="5")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        # Give a late survivor a moment, then demand the group is gone.
        self.assertTrue(grandchild.is_file(), "the stub never published its grandchild's pid")
        deadline = time.time() + 5
        while time.time() < deadline:
            try:
                os.kill(int(grandchild.read_text()), 0)
            except (ProcessLookupError, ValueError):
                break
            time.sleep(0.2)
        else:
            self.fail("a grandchild survived the timeout kill")

    def test_a_survivor_of_a_normal_exit_is_killed_too(self):
        grandchild = self.root / "normal-grandchild.pid"
        body = (
            "python3 -c 'import time; time.sleep(300)' &\n"
            f"echo $! > {grandchild}\n"
            "echo out\n"
            "exit 0\n"
        )
        result, out = self.run_tool(base_body=body, head_body=body)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertTrue(grandchild.is_file(), "the stub never published its child's pid")
        pid = int(grandchild.read_text())
        self.addCleanup(lambda: os.kill(pid, signal.SIGKILL) if _alive(pid) else None)
        deadline = time.time() + 5
        while time.time() < deadline:
            if not _alive(pid):
                break
            time.sleep(0.2)
        else:
            self.fail("a child of a normally exited rill survived")

    def test_a_signal_to_the_tool_kills_the_running_program(self):
        for signum in (signal.SIGTERM, signal.SIGHUP):
            with self.subTest(signal=signum.name):
                pid_file = self.root / f"loop-{signum.name}.pid"
                body = f'trap "" TERM HUP\necho $$ > {pid_file}\nwhile :; do sleep 1; done\n'
                base = make_prefix(self.root, f"prefix-loop-{signum.name}", body)
                head = make_prefix(self.root, f"prefix-ok-{signum.name}", RAN)
                out = self.root / f"out-signal-{signum.name}"
                command = [sys.executable, str(TOOL), "base-rev", "--head", "head-rev",
                           "--base-prefix", str(base), "--head-prefix", str(head),
                           "--corpus", str(self.corpus), "--timeout", "60", "--out", str(out)]
                tool = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                        text=True, start_new_session=True)
                deadline = time.time() + 30
                while time.time() < deadline and not (pid_file.is_file() and pid_file.read_text().strip()):
                    time.sleep(0.05)
                self.assertTrue(pid_file.is_file() and pid_file.read_text().strip(),
                                "the stub never published its pid")
                child = int(pid_file.read_text())
                self.addCleanup(lambda c=child: os.kill(c, signal.SIGKILL) if _alive(c) else None)
                tool.send_signal(signum)
                _, error = tool.communicate(timeout=60)
                self.assertIn(tool.returncode, (129, 130, 143), f"tool rc {tool.returncode}: {error}")
                deadline = time.time() + 5
                while time.time() < deadline and _alive(child):
                    time.sleep(0.1)
                self.assertFalse(_alive(child), "the program survived a signal to the tool")

    def test_an_exception_inside_a_run_kills_the_group(self):
        import compare_programs
        pid_file = self.root / "flaky.pid"
        stub = make_prefix(self.root, "prefix-flaky", f"echo $$ > {pid_file}\nsleep 30\n")
        stage = self.root / "stage-flaky"
        stage.mkdir()
        real_popen = subprocess.Popen
        state = {"calls": 0}

        class FlakyPopen(real_popen):
            def wait(self, timeout=None):
                state["calls"] += 1
                ready = pid_file.is_file() and bool(pid_file.read_text().strip())
                if state["calls"] >= 3 and (ready or state["calls"] > 400):
                    raise RuntimeError("boom")
                return real_popen.wait(self, timeout)

        original = compare_programs.subprocess.Popen
        compare_programs.subprocess.Popen = FlakyPopen
        try:
            with self.assertRaises(RuntimeError):
                compare_programs.run_one(stub / "bin" / "rill", "run", self.corpus / "a.rill", 5, stage)
        finally:
            compare_programs.subprocess.Popen = original
        deadline = time.time() + 10
        while time.time() < deadline and not (pid_file.is_file() and pid_file.read_text().strip()):
            time.sleep(0.05)
        self.assertTrue(pid_file.is_file(), "the stub never published its pid")
        child = int(pid_file.read_text())
        deadline = time.time() + 5
        while time.time() < deadline and _alive(child):
            time.sleep(0.1)
        self.assertFalse(_alive(child), "the program survived an exception inside the run")

    def with_signal_handlers(self):
        import compare_programs
        saved = {sig: signal.getsignal(sig) for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)}
        for sig in saved:
            signal.signal(sig, compare_programs._interrupt)

        def restore():
            for sig, handler in saved.items():
                signal.signal(sig, handler)
            compare_programs._SIGNALED = None
        self.addCleanup(restore)

    def test_a_signal_between_fork_and_record_kills_the_child(self):
        # N4: a signal landing between the fork and the record must still kill the child; the
        # spawn-gap check consumes it.
        import compare_programs
        self.with_signal_handlers()
        pid_file = self.root / "sig-gap.pid"
        stub = make_prefix(self.root, "prefix-sig-gap", f"trap '' TERM HUP INT\necho $$ > {pid_file}\nsleep 30\n")
        stage = self.root / "stage-sig-gap"
        stage.mkdir()
        real_popen = subprocess.Popen
        state = {"fired": False}

        class SignallingPopen(real_popen):
            def __init__(self, *args, **kwargs):
                super().__init__(*args, **kwargs)
                if kwargs.get("start_new_session") and not state["fired"]:
                    state["fired"] = True
                    os.kill(os.getpid(), signal.SIGTERM)

        real_kill = compare_programs.kill_group

        def kill_after_startup(process):
            # Let the stub publish its pid and set its traps before the kill lands.
            deadline = time.time() + 5
            while time.time() < deadline and not (pid_file.is_file() and pid_file.read_text().strip()):
                time.sleep(0.05)
            return real_kill(process)

        original = compare_programs.subprocess.Popen
        original_kill = compare_programs.kill_group
        compare_programs.subprocess.Popen = SignallingPopen
        compare_programs.kill_group = kill_after_startup
        try:
            with self.assertRaises(compare_programs._Interrupted):
                compare_programs.run_one(stub / "bin" / "rill", "run", self.corpus / "a.rill", 30, stage)
        finally:
            compare_programs.subprocess.Popen = original
            compare_programs.kill_group = original_kill
        deadline = time.time() + 5
        while time.time() < deadline and not (pid_file.is_file() and pid_file.read_text().strip()):
            time.sleep(0.05)
        self.assertTrue(pid_file.is_file() and pid_file.read_text().strip(),
                        "the stub never published its pid")
        child = int(pid_file.read_text())
        deadline = time.time() + 5
        while time.time() < deadline and _alive(child):
            time.sleep(0.1)
        self.assertFalse(_alive(child), "the program survived a signal between fork and record")

    def test_signals_during_a_kill_leave_no_child(self):
        # N4: signals arriving while a group is being killed cannot interrupt the kill; every
        # member dies and the run ends by the first signal.
        import compare_programs
        self.with_signal_handlers()
        pid_file = self.root / "kill-signal.pid"
        base = make_prefix(self.root, "prefix-ks-base", RAN)
        head = make_prefix(self.root, "prefix-ks-head", f"trap '' TERM HUP INT\necho $$ > {pid_file}\nsleep 30\n")
        out = self.root / "out-kill-signal"
        real_kill = compare_programs.kill_group

        def kill_with_signals(process):
            for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
                os.kill(os.getpid(), sig)
            return real_kill(process)

        original = compare_programs.kill_group
        compare_programs.kill_group = kill_with_signals
        try:
            rc = compare_programs.main(["base-rev", "--head", "head-rev",
                                        "--base-prefix", str(base), "--head-prefix", str(head),
                                        "--corpus", str(self.corpus), "--timeout", "5",
                                        "--out", str(out)])
        finally:
            compare_programs.kill_group = original
        self.assertIn(rc, (129, 130, 143), f"tool rc {rc}")
        self.assertTrue(pid_file.is_file(), "the stub never published its pid")
        child = int(pid_file.read_text())
        deadline = time.time() + 5
        while time.time() < deadline and _alive(child):
            time.sleep(0.1)
        self.assertFalse(_alive(child), "a child survived the kill it was signalled during")

    def test_an_error_in_the_poll_loop_and_a_signal_during_its_kill_leave_no_child(self):
        # N6: an ordinary error in the poll loop is followed by signals during the kill of that
        # error; the group still dies and the error still surfaces.
        import compare_programs
        self.with_signal_handlers()
        pid_file = self.root / "poll-error.pid"
        stub = make_prefix(self.root, "prefix-poll-error",
                           f"trap '' TERM HUP INT\necho $$ > {pid_file}\nsleep 30\n")
        stage = self.root / "stage-poll-error"
        stage.mkdir()
        real_popen = subprocess.Popen
        state = {"calls": 0}

        class FlakyPopen(real_popen):
            def wait(self, timeout=None):
                state["calls"] += 1
                if state["calls"] == 2:
                    raise RuntimeError("boom")
                return real_popen.wait(self, timeout)

        real_kill = compare_programs.kill_group

        def kill_with_signals(process):
            # Let the stub publish its pid and set its traps before the signals land.
            deadline = time.time() + 5
            while time.time() < deadline and not (pid_file.is_file() and pid_file.read_text().strip()):
                time.sleep(0.05)
            for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
                os.kill(os.getpid(), sig)
            return real_kill(process)

        original_popen = compare_programs.subprocess.Popen
        original_kill = compare_programs.kill_group
        compare_programs.subprocess.Popen = FlakyPopen
        compare_programs.kill_group = kill_with_signals
        try:
            with self.assertRaises(RuntimeError):
                compare_programs.run_one(stub / "bin" / "rill", "run", self.corpus / "a.rill", 30, stage)
        finally:
            compare_programs.subprocess.Popen = original_popen
            compare_programs.kill_group = original_kill
        self.assertTrue(pid_file.is_file(), "the stub never published its pid")
        child = int(pid_file.read_text())
        deadline = time.time() + 5
        while time.time() < deadline and _alive(child):
            time.sleep(0.1)
        self.assertFalse(_alive(child), "the program survived the kill of an errored poll")

    def run_build_tool_in_process(self, repo, binder, patch):
        code = ("import os, signal, sys\nsys.path.insert(0, 'tools')\n"
                "import compare_programs as t\n" + patch +
                "\nsys.exit(t.main(sys.argv[1:]))")
        env = {**os.environ, "LLVM_SYS_231_PREFIX": "/x",
               "PATH": f"{binder}:{os.environ['PATH']}"}
        return subprocess.run([sys.executable, "-c", code, "HEAD",
                               "--corpus", str(repo / "corpus"), "--out", str(repo / "out")],
                              cwd=repo, env=env, capture_output=True, text=True)

    SIGNAL_BEFORE_REMOVE = '''r = t.subprocess.run\ndef f(a, *x, **k):\n    if "remove" in a:\n        os.kill(os.getpid(), signal.SIGTERM)\n    return r(a, *x, **k)\nt.subprocess.run = f'''

    SIGNAL_AFTER_MKDTMP = '''m = t.tempfile.mkdtemp\ndef f(*a, **k):\n    v = m(*a, **k)\n    os.kill(os.getpid(), signal.SIGTERM)\n    return v\nt.tempfile.mkdtemp = f'''

    def test_a_signal_before_the_worktree_removal_leaves_no_worktree(self):
        # N6: a signal just before git worktree remove must not leave the build worktree behind.
        repo = self.build_repo()
        binder = self.stub_mise(repo, self.STAGED, "remove-signal")
        result = self.run_build_tool_in_process(repo, binder, self.SIGNAL_BEFORE_REMOVE)
        self.assertEqual(result.returncode, 143, result.stdout + result.stderr)
        worktrees = repo / "worktrees"
        self.assertTrue(worktrees.is_dir())
        self.assertEqual(os.listdir(worktrees), [], "the build worktree was left behind")

    def test_a_signal_just_after_mkdtemp_leaves_no_directory(self):
        # N6: a signal just after the build directory is made must not leave it behind.
        repo = self.build_repo()
        binder = self.stub_mise(repo, self.STAGED, "mkdtemp-signal")
        result = self.run_build_tool_in_process(repo, binder, self.SIGNAL_AFTER_MKDTMP)
        self.assertEqual(result.returncode, 143, result.stdout + result.stderr)
        worktrees = repo / "worktrees"
        self.assertTrue(worktrees.is_dir())
        self.assertEqual(os.listdir(worktrees), [], "the build directory was left behind")

    def main_with_summary_patched(self, patch):
        import compare_programs
        self.with_signal_handlers()
        out = self.root / f"out-summary-{len(list(self.root.glob('out-*')))}"
        base = make_prefix(self.root, f"prefix-sm-base-{out.name}", RAN)
        head = make_prefix(self.root, f"prefix-sm-head-{out.name}", RAN)
        original = compare_programs.write_summary
        def patched(*args, **kwargs):
            return patch(original, *args, **kwargs)
        compare_programs.write_summary = patched
        try:
            return compare_programs.main(["base-rev", "--head", "head-rev",
                                          "--base-prefix", str(base), "--head-prefix", str(head),
                                          "--corpus", str(self.corpus), "--timeout", "5",
                                          "--out", str(out)]), out
        finally:
            compare_programs.write_summary = original

    def test_a_failure_writing_the_summary_exits_two_and_leaves_no_complete_report(self):
        # N5: a failure inside the summary exits 2, never the regression code 1.
        def failing(original, *args, **kwargs):
            raise OSError("the disk is full")
        rc, out = self.main_with_summary_patched(failing)
        self.assertEqual(rc, 2)
        self.assertFalse((out / "report.tsv").exists(), "a report that looks complete was left")

    def test_a_signal_during_the_summary_exits_by_the_signal_and_leaves_no_complete_report(self):
        # N5: a signal inside the summary exits by the signal's status, never 1.
        def signalling(original, *args, **kwargs):
            os.kill(os.getpid(), signal.SIGTERM)
            return original(*args, **kwargs)
        rc, out = self.main_with_summary_patched(signalling)
        self.assertEqual(rc, 143)
        self.assertFalse((out / "report.tsv").exists(), "a report that looks complete was left")
        self.assertFalse((out / "summary.txt").exists(), "a summary that looks complete was left")

    def build_repo(self, build_timeout="60"):
        repo = self.root / "build-repo"
        (repo / "tools").mkdir(parents=True)
        for name in ("cost.py", "compare_gen.py", "compare_programs.py"):
            shutil.copy(ROOT / "tools" / name, repo / "tools" / name)
        source = (repo / "tools" / "compare_programs.py").read_text()
        self.assertIn(f"BUILD_TIMEOUT = 3600.0", source)
        (repo / "tools" / "compare_programs.py").write_text(
            source.replace("BUILD_TIMEOUT = 3600.0", f"BUILD_TIMEOUT = {build_timeout}"))
        (repo / ".gitignore").write_text("target\nworktrees\n__pycache__\n")
        (repo / "corpus").mkdir()
        (repo / "corpus" / "a.rill").write_text("x\n")
        git = ["git", "-c", "user.name=t", "-c", "user.email=t@t"]
        subprocess.run(git + ["init", "-q"], cwd=repo, check=True)
        subprocess.run(git + ["add", "-A"], cwd=repo, check=True)
        subprocess.run(git + ["commit", "-qm", "x"], cwd=repo, check=True)
        return repo

    def stub_mise(self, repo, body, name):
        binder = self.root / f"bin-{name}"
        binder.mkdir(exist_ok=True)
        mise = binder / "mise"
        mise.write_text('#!/bin/sh\n[ "$1" = trust ] && exit 0\n' + body)
        mise.chmod(0o755)
        return binder

    def run_build_tool(self, repo, binder, timeout="90"):
        env = {**os.environ, "LLVM_SYS_231_PREFIX": "/x"}
        env["PATH"] = f"{binder}:{os.environ['PATH']}"
        return subprocess.run([sys.executable, "tools/compare_programs.py", "HEAD",
                               "--corpus", str(repo / "corpus"), "--out", str(repo / "out")],
                              cwd=repo, env=env, capture_output=True, text=True, timeout=float(timeout))

    def wait_for_pid(self, pid_file):
        deadline = time.time() + 30
        while time.time() < deadline and not (pid_file.is_file() and pid_file.read_text().strip()):
            time.sleep(0.05)
        self.assertTrue(pid_file.is_file() and pid_file.read_text().strip(),
                        "the stub build never published its child's pid")
        return int(pid_file.read_text())

    STAGED = ('mkdir -p target/prototypes/prefix/bin\n'
              'printf "#!/bin/sh\\necho out\\n" > target/prototypes/prefix/bin/rill\n'
              'chmod +x target/prototypes/prefix/bin/rill\n')

    def test_a_build_that_leaves_a_background_child_does_not_hold_the_tool(self):
        repo = self.build_repo()
        pid_file = self.root / "build-child.pid"
        binder = self.stub_mise(repo, self.STAGED + f"sleep 300 & echo $! > {pid_file}\n", "child")
        started = time.time()
        result = self.run_build_tool(repo, binder)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertLess(time.time() - started, 20, "the tool waited on a build survivor")
        child = self.wait_for_pid(pid_file)
        deadline = time.time() + 5
        while time.time() < deadline and _alive(child):
            time.sleep(0.1)
        self.assertFalse(_alive(child), "the build survivor outlived the tool")

    def test_a_build_past_its_limit_is_a_tool_error_and_kills_its_group(self):
        repo = self.build_repo("3.0")
        pid_file = self.root / "build-limit.pid"
        binder = self.stub_mise(repo, f"sleep 300 & echo $! > {pid_file}\nwait\n", "limit")
        started = time.time()
        result = self.run_build_tool(repo, binder)
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertIn("timed out", result.stderr)
        self.assertNotIn("Traceback", result.stderr)
        self.assertLess(time.time() - started, 20)
        child = self.wait_for_pid(pid_file)
        deadline = time.time() + 5
        while time.time() < deadline and _alive(child):
            time.sleep(0.1)
        self.assertFalse(_alive(child), "the build worker survived the limit kill")

    def test_a_signal_during_a_build_kills_the_build_and_leaves_no_worktree(self):
        repo = self.build_repo(build_timeout="60")
        pid_file = self.root / "build-signal.pid"
        binder = self.stub_mise(repo, f"sleep 300 & echo $! > {pid_file}\nwait\n", "signal")
        env = {**os.environ, "LLVM_SYS_231_PREFIX": "/x"}
        env["PATH"] = f"{binder}:{os.environ['PATH']}"
        tool = subprocess.Popen([sys.executable, "tools/compare_programs.py", "HEAD",
                                 "--corpus", str(repo / "corpus"), "--out", str(repo / "out")],
                                cwd=repo, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                text=True, start_new_session=True)
        child = self.wait_for_pid(pid_file)
        self.addCleanup(lambda: os.kill(child, signal.SIGKILL) if _alive(child) else None)
        tool.send_signal(signal.SIGTERM)
        _, error = tool.communicate(timeout=60)
        self.assertIn(tool.returncode, (129, 130, 143), f"tool rc {tool.returncode}: {error}")
        deadline = time.time() + 5
        while time.time() < deadline and _alive(child):
            time.sleep(0.1)
        self.assertFalse(_alive(child), "the build worker survived a signal to the tool")
        self.assertEqual(os.listdir(repo / "worktrees"), [], "the build worktree was left behind")

    def test_a_partial_cached_prefix_is_not_trusted(self):
        repo = self.build_repo()
        sha = subprocess.run(["git", "rev-parse", "HEAD"], cwd=repo, capture_output=True,
                             text=True, check=True).stdout.strip()
        partial = repo / "target" / "compare-cache" / sha / "prefix" / "bin"
        partial.mkdir(parents=True)
        (partial / "rill").write_text('#!/bin/sh\necho "rill: no library" >&2\nexit 2\n')
        (partial / "rill").chmod(0o755)
        binder = self.stub_mise(repo, self.STAGED, "partial")
        result = self.run_build_tool(repo, binder)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_a_stateful_program_gives_the_same_verdict_on_identical_sides(self):
        body = "if [ -e db ]; then echo second; else touch db; echo first; fi\nexit 0\n"
        result, out = self.run_tool(base_body=body, head_body=body)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_output_over_the_cap_is_deterministic_for_identical_sides(self):
        body = "head -c 1500000 /dev/zero\nexit 0\n"
        seen = set()
        for index in range(3):
            out = self.root / f"out-cap-{index}"
            result, _ = self.run_tool(base_body=body, head_body=body, out=out)
            summary = self.read(out, "summary.txt")
            self.assertIn("hit the output cap", summary)
            seen.add((result.returncode, "hit the output cap" in summary))
        self.assertEqual(len(seen), 1, f"identical sides gave different verdicts: {seen}")

    def test_the_stage_path_does_not_reach_the_report(self):
        # A program echoing its own staged path: the report must be identical across output
        # directories, so the stage path is normalised out of every fingerprint.
        body = 'echo "$2"\nexit 0\n'
        _, out1 = self.run_tool(base_body=body, head_body="echo different\nexit 0\n", out=self.root / "out-path-1")
        _, out2 = self.run_tool(base_body=body, head_body="echo different\nexit 0\n", out=self.root / "out-path-2")
        self.assertEqual(self.read(out1, "report.tsv"), self.read(out2, "report.tsv"))

    def test_exit_status_change_at_head_fails(self):
        # The head exits 5 on run and test but passes check, so only the status comparison catches it.
        head = 'if [ "$1" = check ]; then exit 0; fi\necho out\nexit 5\n'
        result, out = self.run_tool(head_body=head)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("base ran(0)", summary)
        self.assertIn("head 5", summary)

    def test_a_stderr_change_at_head_fails(self):
        result, out = self.run_tool(head_body="echo out\necho different >&2\nexit 0\n")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)

    def test_base_limit_accepted_at_head_is_newly_accepted(self):
        result, out = self.run_tool(base_body=LIMITS)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("newly accepted: 6", summary)

    def test_a_head_that_only_stops_at_a_limit_fails(self):
        # ri-qlh.182 F1: a lone regression-limit must decide the exit status through
        # write_summary's own call to exit_status, which no other test drives one kind at a
        # time. The head stops at the limit on every program; base ran everywhere.
        result, out = self.run_tool(head_body=LIMITS)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("a.rill check: base ran(0) -> head limit(3)", summary)
        self.assertIn("regressions: 6", summary)
        # The 1 comes from the regression rows alone: neither side went unanswered and no
        # toolchain failure was recorded.
        self.assertNotIn("answered no program", summary)
        self.assertNotIn("R0602 toolchain failures", summary)

    def test_a_crash_at_head_after_a_refusal_at_base_is_listed_apart(self):
        head = 'if [ "$1" = check ]; then exit 0; fi\nkill -SEGV $$\n'
        result, out = self.run_tool(base_body=REFUSES, head_body=head)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("crashes at the head: 4", summary)
        self.assertIn("head crashed(139)", summary)

    def test_a_changed_refusal_code_is_listed_and_does_not_fail(self):
        head = 'echo "error[R0200]: value used after it was moved" >&2\nexit 1\n'
        result, out = self.run_tool(base_body=REFUSES, head_body=head)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("changed refusals: 6", summary)
        self.assertIn("R0605", summary)

    def test_the_programs_own_error_text_at_a_run_that_started_is_not_a_refusal(self):
        # L4: check passes at both sides, so a run-time error form is the program's own stderr;
        # the differing output is then a regression, not a hidden same-refused.
        base = 'if [ "$1" = check ]; then exit 0; fi\necho "error[R0001]: printed by the program" >&2\nexit 0\n'
        head = 'if [ "$1" = check ]; then exit 0; fi\necho "error[R0001]: printed by the program" >&2\necho changed\nexit 0\n'
        result, out = self.run_tool(base_body=base, head_body=head)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)

    def test_a_head_timeout_after_a_base_refusal_is_no_answer_not_a_crash(self):
        base = 'case "$2" in */a.rill) echo "error[R0605]: x" >&2; exit 1;; *) echo out;; esac\nexit 0\n'
        head = 'case "$2" in */a.rill) sleep 30;; *) echo out;; esac\nexit 0\n'
        result, out = self.run_tool(base_body=base, head_body=head, timeout="5")
        # b.rill answers at both sides, so the comparison measured something.
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("a.rill run: head timed out", summary)

    def test_a_program_refused_at_both_with_an_unanswered_base_side_is_listed(self):
        # c.rill runs at both sides so the comparison measures something; a and b keep the heading.
        (self.corpus / "c.rill").write_text("x\n")
        base = ('case "$2" in */c.rill) ;; *)\n'
                '  if [ "$1" = check ]; then echo "error[R0605]: x" >&2; exit 1; fi\n'
                '  sleep 30;;\nesac\nexit 0\n')
        head = 'case "$2" in */c.rill) ;; *) echo "error[R0605]: x" >&2; exit 1;; esac\nexit 0\n'
        result, out = self.run_tool(base_body=base, head_body=head, timeout="5")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("refused at both with an unanswered side: 2", summary)
        self.assertIn("a.rill:", summary)

    def test_a_program_printing_its_cwd_or_tmpdir_gives_the_same_verdict(self):
        # Both sides run under the same fixed paths, so printing them cannot regress.
        body = "pwd\nprintenv TMPDIR\nexit 0\n"
        result, out = self.run_tool(base_body=body, head_body=body)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_a_leftover_run_directory_does_not_break_a_run(self):
        stage = self.root / "out-leftover" / "stage"
        (stage / ".run" / "cwd").mkdir(parents=True)
        result, out = self.run_tool(out=self.root / "out-leftover")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_a_build_log_outlives_a_failed_build(self):
        repo = self.build_repo()
        binder = self.stub_mise(repo, "echo 'no compiler here' >&2\nexit 1\n", "failbuild")
        result = self.run_build_tool(repo, binder)
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        match = re.search(r"log in (\S+)", result.stderr)
        self.assertIsNotNone(match, result.stderr)
        self.assertTrue(Path(match.group(1)).is_file(), f"the named build log {match.group(1)} does not exist")

    def test_an_unreadable_staged_file_fails_the_build_without_poisoning_the_cache(self):
        repo = self.build_repo()
        binder = self.stub_mise(repo, self.STAGED + "mkdir -p target/prototypes/prefix/lib/rill\n"
                                       "printf x > target/prototypes/prefix/lib/rill/broken\n"
                                       "chmod 000 target/prototypes/prefix/lib/rill/broken\n", "unreadable")
        result = self.run_build_tool(repo, binder)
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        cache = repo / "target" / "compare-cache"
        for entry in cache.glob("*/prefix"):
            self.fail(f"a prefix was cached despite the failed build: {entry}")
        self.assertEqual(list(cache.glob("*/prefix.partial.*")), [], "a partial copy was left in the cache")

    def test_a_git_call_past_its_limit_is_a_tool_error(self):
        repo = self.root / "git-limit-repo"
        (repo / "tools").mkdir(parents=True)
        source = (ROOT / "tools" / "compare_programs.py").read_text().replace("GIT_TIMEOUT = 120.0", "GIT_TIMEOUT = 1.0")
        (repo / "tools" / "compare_programs.py").write_text(source)
        shutil.copy(ROOT / "tools" / "cost.py", repo / "tools" / "cost.py")
        shutil.copy(ROOT / "tools" / "compare_gen.py", repo / "tools" / "compare_gen.py")
        binder = repo / "bin"
        binder.mkdir()
        slow_git = binder / "git"
        slow_git.write_text('#!/bin/sh\nsleep 30\n')
        slow_git.chmod(0o755)
        env = {**os.environ, "PATH": f"{binder}:{os.environ['PATH']}"}
        result = subprocess.run([sys.executable, "tools/compare_programs.py", "HEAD",
                                 "--head-prefix", str(make_prefix(self.root, "prefix-gl", RAN)),
                                 "--corpus", str(self.corpus), "--out", str(repo / "out")],
                                cwd=repo, env=env, capture_output=True, text=True, timeout=60)
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertIn("timed out", result.stderr)
        self.assertNotIn("Traceback", result.stderr)

    def test_a_crash_on_check_after_a_refusal_at_base_is_listed_apart(self):
        # a.rill's head check crashes after the base refused; b.rill keeps the head answering.
        head = ('case "$2" in */a.rill) if [ "$1" = check ]; then kill -SEGV $$; fi; '
                'echo "error[R0605]: x" >&2; exit 1;; esac\n'
                'echo "error[R0605]: y" >&2\nexit 1\n')
        result, out = self.run_tool(base_body=REFUSES, head_body=head)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("crashes at the head: 1", summary)
        self.assertIn("head crashed(139)", summary)

    def test_a_refused_head_row_carries_the_error_status(self):
        head = 'echo "rill: no library" >&2\nexit 2\n'
        result, out = self.run_tool(head_body=head)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        report = self.read(out, "report.tsv")
        self.assertIn("head error(2)", report)

    def test_a_program_refused_at_both_with_changed_codes_and_an_unanswered_base_side_is_listed(self):
        # c.rill runs at both sides so the comparison measures something; a and b keep their rows.
        (self.corpus / "c.rill").write_text("x\n")
        base = ('case "$2" in */a.rill) echo "error[R0605]: x" >&2; exit 1;; esac\n'
                'case "$2" in */b.rill) if [ "$1" = check ]; then echo "error[R0605]: y" >&2; exit 1; fi; sleep 30;; esac\nexit 0\n')
        head = ('case "$2" in */a.rill) echo "error[R0200]: x" >&2; exit 1;; '
                '*/b.rill) if [ "$1" = check ]; then echo "error[R0200]: y" >&2; exit 1; fi;; '
                '*/c.rill) ;; *) echo out;; esac\nexit 0\n')
        result, out = self.run_tool(base_body=base, head_body=head, timeout="5")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        # a.rill's check changed code while its run and test answer — not the heading.
        # b.rill's check changed code at both sides while its base run times out — listed.
        self.assertIn("changed refusals: 4", summary)
        self.assertIn("refused at both with an unanswered side: 1", summary)
        self.assertIn("b.rill:", summary)

    def test_progress_goes_to_standard_error_and_the_report_stays_clean(self):
        corpus = self.root / "corpus-100"
        corpus.mkdir()
        for index in range(100):
            (corpus / f"p{index:03}.rill").write_text("x\n")
        result, out = self.run_tool(extra=("--corpus", str(corpus)))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("compare:programs: 100 programs", result.stderr)
        report = self.read(out, "report.tsv")
        self.assertEqual(len(report.splitlines()), 301)
        self.assertNotIn("s elapsed", report)

    def test_an_interrupted_run_leaves_a_partial_report(self):
        (self.corpus / "c.rill").write_text("x\n")
        pid_file = self.root / "slow-head.pid"
        head = f'case "$2" in */c.rill) echo $$ > {pid_file}; sleep 60;; esac\necho out\nexit 0\n'
        out = self.root / "out-partial-run"
        command = [sys.executable, str(TOOL), "base-rev", "--head", "head-rev",
                   "--base-prefix", str(make_prefix(self.root, "prefix-pb", RAN)),
                   "--head-prefix", str(make_prefix(self.root, "prefix-ph", head)),
                   "--corpus", str(self.corpus), "--timeout", "60", "--out", str(out)]
        tool = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                text=True, start_new_session=True)
        deadline = time.time() + 30
        while time.time() < deadline and not (pid_file.is_file() and pid_file.read_text().strip()):
            time.sleep(0.05)
        self.assertTrue(pid_file.is_file() and pid_file.read_text().strip(),
                        "the stub never reached its slow program")
        tool.send_signal(signal.SIGTERM)
        _, error = tool.communicate(timeout=60)
        self.assertEqual(tool.returncode, 143, error)
        partial = out / "report.partial.tsv"
        self.assertTrue(partial.is_file(), "the interrupted run left no partial report")
        text = partial.read_text()
        self.assertIn("a.rill", text)
        self.assertIn("b.rill", text)
        self.assertNotIn("c.rill", text)
        self.assertFalse((out / "report.tsv").exists())
        self.assertFalse((out / "summary.txt").exists())

    def test_a_failed_rerun_does_not_keep_the_previous_run_s_report(self):
        result, out = self.run_tool(out=self.root / "out-reuse")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        empty = self.root / "corpus-empty-rerun"
        empty.mkdir()
        result2, _ = self.run_tool(extra=("--corpus", str(empty)), out=self.root / "out-reuse")
        self.assertEqual(result2.returncode, 2, result2.stdout + result2.stderr)
        self.assertFalse((out / "report.tsv").exists())
        self.assertFalse((out / "summary.txt").exists())

    def test_both_limiting_with_different_work_counts_is_not_a_changed_refusal(self):
        # L1 covers refusal codes; a limit stop at both sides stays same-refused whatever the counts.
        base = 'echo "rill: analysis is incomplete: reached work 1000000 of 1000000" >&2\nexit 3\n'
        head = 'echo "rill: analysis is incomplete: reached work 2000000 of 2000000" >&2\nexit 3\n'
        result, out = self.run_tool(base_body=base, head_body=head)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("changed refusals: 0", summary)

    def test_allowlist_covers_a_difference_and_a_stale_row_fails(self):
        # a.rill regresses at the head on every command; b.rill does not differ.
        head = ('case "$2" in */a.rill) echo "error[R0605]: x" >&2; exit 1;; esac\necho out\nexit 0\n')
        allow = self.root / "allow.tsv"
        allow.write_text(
            "# program\tcommand\tverdict\tbead\treason\n"
            "a.rill\tcheck\tregression-refused\tri-qlh.172.4\tthe dead-arm rule decides it\n"
            "a.rill\trun\tregression-refused\tri-qlh.172.4\tthe dead-arm rule decides it\n"
            "a.rill\ttest\tregression-refused\tri-qlh.172.4\tthe dead-arm rule decides it\n"
        )
        result, out = self.run_tool(head_body=head, extra=("--allow", str(allow)))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("allowed differences: 3", summary)
        self.assertIn("a.rill check regression-refused: ri-qlh.172.4", summary)
        self.assertIn("[allowed]", summary)
        # A row covers its one program, command and verdict: a check-only row leaves the
        # run and test regressions uncovered, so the task still fails.
        partial = self.root / "allow-partial.tsv"
        partial.write_text("a.rill\tcheck\tregression-refused\tri-qlh.172.4\tdecided\n")
        result2, out2 = self.run_tool(head_body=head, extra=("--allow", str(partial)),
                                      out=self.root / "out-partial")
        self.assertEqual(result2.returncode, 1, result2.stdout + result2.stderr)
        # Now the same comparison with nothing differing: every row is stale and fails.
        stale = self.root / "allow-stale.tsv"
        stale.write_text("a.rill\tcheck\tregression-refused\tri-qlh.172.4\tdecided\n"
                         "b.rill\trun\tsame\tri-qlh.172.5\tdecided\n")
        result3, out3 = self.run_tool(extra=("--allow", str(stale)), out=self.root / "out-stale3")
        self.assertEqual(result3.returncode, 1, result3.stdout + result3.stderr)
        summary3 = self.read(out3, "summary.txt")
        self.assertIn("stale allowlist rows: 2", summary3)
        self.assertIn("b.rill run same", summary3)

    def test_allowlist_row_without_a_bead_is_rejected(self):
        allow = self.root / "allow-nobead.tsv"
        allow.write_text("a.rill\tcheck\tregression\t\tno bead named\n")
        result, out = self.run_tool(extra=("--allow", str(allow)))
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertIn("with a bead named", result.stderr)

    def default_sources_repo(self, probes=True, seeds=True):
        # A scratch checkout holding the default corpus sources, minus whatever a test leaves out.
        repo = self.root / f"default-src-{len(list(self.root.glob('default-src-*')))}"
        (repo / "tools").mkdir(parents=True)
        for name in ("cost.py", "compare_gen.py", "compare_programs.py"):
            shutil.copy(ROOT / "tools" / name, repo / "tools" / name)
        status = repo / "crates" / "compiler-tests" / "tests" / "m5"
        status.mkdir(parents=True)
        (status / "prototype-status.tsv").write_text("")
        (repo / "prototypes").mkdir()
        (repo / "tests" / "cost").mkdir(parents=True)
        # A program that runs: with the old silent-skip guards the tool would measure it and
        # exit 0, so a missing source can only pass by exiting 2 and naming the path.
        (repo / "tests" / "cost" / "a.rill").write_text("x\n")
        if probes:
            (repo / "tests" / "compare" / "programs").mkdir(parents=True)
        if seeds:
            (repo / "tests" / "compare").mkdir(parents=True, exist_ok=True)
            (repo / "tests" / "compare" / "seeds.tsv").write_text("")
        return repo

    def run_default_tool(self, repo):
        stub = make_prefix(self.root, f"prefix-ds-{len(list(self.root.glob('prefix-ds-*')))}", RAN)
        return subprocess.run([sys.executable, "tools/compare_programs.py", "HEAD",
                               "--base-prefix", str(stub), "--head-prefix", str(stub),
                               "--out", str(repo / "out")],
                              cwd=repo, capture_output=True, text=True, timeout=120)

    def test_a_missing_probes_directory_is_a_tool_error(self):
        # N7: half the corpus vanishing silently is a tool error, not a smaller comparison.
        repo = self.default_sources_repo(probes=False)
        result = self.run_default_tool(repo)
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertIn("tests/compare/programs", result.stderr)
        self.assertNotIn("Traceback", result.stderr)

    def test_a_missing_seeds_file_is_a_tool_error(self):
        repo = self.default_sources_repo(seeds=False)
        result = self.run_default_tool(repo)
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertIn("seeds.tsv", result.stderr)
        self.assertNotIn("Traceback", result.stderr)

    def test_a_missing_corpus_directory_is_a_tool_error(self):
        result, out = self.run_tool(extra=("--corpus", str(self.root / "no-such-dir")))
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertIn("compare:programs:", result.stderr)
        self.assertNotIn("Traceback", result.stderr)

    def test_an_empty_corpus_fails(self):
        empty = self.root / "empty-corpus"
        empty.mkdir()
        result, out = self.run_tool(extra=("--corpus", str(empty)))
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertIn("compare:programs:", result.stderr)

    def test_a_listed_program_without_a_file_fails(self):
        (self.corpus / "family" / "sub").mkdir(parents=True)
        result, out = self.run_tool()
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertIn("listed but has no file", result.stderr)
        self.assertIn("family/sub", result.stderr)

    def test_a_side_that_answers_no_program_fails(self):
        broken = 'echo "rill: no library" >&2\nexit 2\n'
        result, out = self.run_tool(base_body=broken, head_body=broken)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("answered no program", summary)

    def test_the_same_two_sides_give_the_same_report_twice(self):
        _, out1 = self.run_tool(out=self.root / "out-det-1")
        _, out2 = self.run_tool(out=self.root / "out-det-2")
        self.assertEqual(self.read(out1, "report.tsv"), self.read(out2, "report.tsv"))
        self.assertEqual(self.read(out1, "summary.txt"), self.read(out2, "summary.txt"))

    def test_a_corpus_directory_program_runs_through_its_entry(self):
        family = self.corpus / "family"
        family.mkdir()
        (family / "main.rill").write_text("log(\"m\");\n")
        (family / "helper.rill").write_text("log(\"h\");\n")
        result, out = self.run_tool()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("family/main.rill", self.read(out, "report.tsv"))

    def test_a_base_run_refusal_that_the_head_accepts_is_newly_accepted(self):
        # N1: check passed at both sides and the base refused run with a toolchain code; the head
        # runs it. The driver's statuses say refused, so the delivery is an improvement.
        base = ('case "$2" in */a.rill) if [ "$1" != check ]; then echo "error[R0604]: cc failed" >&2; exit 1; fi;; esac\n'
                'echo out\nexit 0\n')
        result, out = self.run_tool(base_body=base)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("a.rill run: base refused(1) -> head ran(0)", summary)

    def test_both_sides_refusing_a_run_with_different_codes_is_a_changed_refusal(self):
        # N1: the run is refused at both sides with different codes; that is listed, not failed.
        base = ('case "$2" in */a.rill) if [ "$1" != check ]; then echo "error[R0604]: cc failed" >&2; exit 1; fi;; esac\n'
                'echo out\nexit 0\n')
        head = ('case "$2" in */a.rill) if [ "$1" != check ]; then echo "error[R9000]: the backend failed" >&2; exit 3; fi;; esac\n'
                'echo out\nexit 0\n')
        result, out = self.run_tool(base_body=base, head_body=head)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("a.rill run: base error[R0604] -> head error[R9000]", summary)

    def test_a_base_run_that_panicked_with_its_own_error_text_and_a_head_refusal_is_a_regression(self):
        # N1: check refused at both sides; the base's run exited 101 carrying a panic line and
        # the error form on its own stderr (a real program panic writes both, ADR 0035) and the
        # head refuses run. 101 with a "panic: " line is the program's own status, so it ran.
        base = ('case "$2" in */a.rill)\n'
                '  if [ "$1" = check ]; then echo "error[R0605]: shape" >&2; exit 1; fi\n'
                '  if [ "$1" = run ]; then echo "error[R0001]: mine" >&2; echo "panic: q" >&2; exit 101; fi\n'
                '  ;;\nesac\necho out\nexit 0\n')
        head = ('case "$2" in */a.rill)\n'
                '  if [ "$1" = check ]; then echo "error[R0605]: shape" >&2; exit 1; fi\n'
                '  if [ "$1" = run ]; then echo "error[R0604]: cc failed" >&2; exit 1; fi\n'
                '  ;;\nesac\necho out\nexit 0\n')
        result, out = self.run_tool(base_body=base, head_body=head)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("a.rill run: base ran(101) -> head refused(1)", summary)

    def test_a_head_refusal_after_a_base_run_is_labelled_refused(self):
        # N1: the base ran and the head refused; the label says refused, not a bare status.
        head = ('case "$2" in */a.rill) if [ "$1" != check ]; then echo "error[R0605]: x" >&2; exit 1; fi;; esac\n'
                'echo out\nexit 0\n')
        result, out = self.run_tool(head_body=head)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("a.rill run: base ran(0) -> head refused(1)", summary)

    def test_a_head_panic_after_a_base_refusal_is_newly_accepted_with_its_status(self):
        # N8: 101 is a panic the program chose (d02_panic_arm_taken panics by design): it is
        # listed as newly accepted with its status, not under crashes.
        head = ('case "$2" in */a.rill) if [ "$1" = run ]; then echo "panic: q" >&2; exit 101; fi;; esac\n'
                'echo out\nexit 0\n')
        result, out = self.run_tool(base_body=REFUSES, head_body=head)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("a.rill run: base refused(1) -> head ran(101)", summary)
        self.assertIn("crashes at the head: 0", summary)

    def test_a_side_whose_run_is_refused_by_a_broken_toolchain_everywhere_fails(self):
        # N2: a cc that always fails refuses every run with R0604; a toolchain failure is not an
        # answer about a program, so neither side measured anything.
        cc = ('if [ "$1" = check ]; then echo out; exit 0; fi\n'
              'echo "error[R0604]: cc failed" >&2\nexit 1\n')
        result, out = self.run_tool(base_body=cc, head_body=cc)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("the base side answered no program", summary)
        self.assertIn("the head side answered no program", summary)

    def test_an_installation_that_answers_only_a_toolchain_code_fails(self):
        # N2: an installation that answers R0602 to everything measures nothing.
        broken = 'echo "error[R0602]: the installation is broken" >&2\nexit 1\n'
        result, out = self.run_tool(base_body=broken, head_body=broken)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("the base side answered no program", summary)

    def test_a_base_whose_run_times_out_for_every_program_fails(self):
        # N2: the base runs no program under run and the head prints something else; the
        # comparison measured nothing on the base.
        base = '[ "$1" = run ] && sleep 30\necho out\nexit 0\n'
        result, out = self.run_tool(base_body=base, timeout="5")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("the base side answered no program", summary)

    def test_an_allowlist_row_for_a_changed_output_covers_no_crash_refusal_or_timeout(self):
        # N3/N4, C1: the head does one behaviour on a.rill's run or test only — crash,
        # refusal, limit or timeout — while the other commands stay identical; b.rill answers,
        # so the comparison measures. A row decided for a changed output covers none of them:
        # each fails the task, and only a row naming the measured verdict covers it. Under
        # test a crash is the driver's ended-early signal form at status 1, not a signal of
        # the stub itself, which under test would be rill dying.
        behaviors = {
            "crashed": "kill -SEGV $$",
            "refused": 'echo "error[R0605]: x" >&2; exit 1',
            "limit": 'echo "rill: analysis is incomplete: z" >&2; exit 3',
            "no-answer": "sleep 30",
        }
        test_crashed = ('echo "rill: 1 discovered, 0 evaluated, 0 passed, 0 failed" >&2; '
                        'echo "rill: ended early: a signal ended the test program (11)" >&2; '
                        "exit 1")
        for command in ("run", "test"):
            for measured, body in behaviors.items():
                with self.subTest(command=command, behaviour=measured):
                    if command == "test" and measured == "crashed":
                        body = test_crashed
                    head = ('case "$2" in */a.rill) if [ "$1" = ' + command + ' ]; then '
                            + body + "; fi;; esac\n"
                            "echo out\nexit 0\n")
                    changed = self.root / f"allow-changed-{command}-{measured}.tsv"
                    changed.write_text(f"a.rill\t{command}\tregression-changed\tri-x.1\tdecided\n")
                    result, out = self.run_tool(head_body=head, timeout="5",
                                                extra=("--allow", str(changed)),
                                                out=self.root / f"out-n3-{command}-{measured}")
                    self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                    summary = self.read(out, "summary.txt")
                    self.assertIn(f"a.rill {command}", summary)
                    self.assertNotIn("[allowed]", summary)
                    right = self.root / f"allow-right-{command}-{measured}.tsv"
                    right.write_text(f"a.rill\t{command}\tregression-{measured}\tri-x.1\tdecided\n")
                    result2, out2 = self.run_tool(head_body=head, timeout="5",
                                                  extra=("--allow", str(right)),
                                                  out=self.root / f"out-n3r-{command}-{measured}")
                    self.assertEqual(result2.returncode, 0, result2.stdout + result2.stderr)

    def test_output_over_the_cap_is_killed_not_collected_forever(self):
        # Only a.rill's check prints for ever: large writes pass the 1 MiB cap at once and the
        # 60 s limit is far away, so the test is independent of the machine's speed. The ulimit
        # bounds what a cap-removed mutant can grow while the loop still never ends. Stays red
        # when the cap is removed (the run ends "timed out") and when the cap's kill is removed
        # (the writer survives).
        pid_file = self.root / "cap-writer.pid"
        head = ('case "$2" in */a.rill) if [ "$1" = check ]; then\n'
                "  ulimit -f 131072\n"
                f"  echo $$ > {pid_file}\n"
                "  while :; do head -c 1000000 /dev/zero; done\n"
                "fi;; esac\n"
                "echo out\n"
                "exit 0\n")
        result, out = self.run_tool(head_body=head, timeout="60")
        self.assertTrue(pid_file.is_file(), "the stub never published its pid")
        writer = int(pid_file.read_text())

        def kill_writer():
            try:
                os.killpg(writer, signal.SIGKILL)
            except OSError:
                pass
        self.addCleanup(kill_writer)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("a.rill check: base ran(0) -> head hit the output cap", summary)
        # The program that prints for ever is killed, not left writing behind the tool.
        deadline = time.time() + 5
        while time.time() < deadline and _alive(writer):
            time.sleep(0.1)
        self.assertFalse(_alive(writer), "the writer survived the cap kill")


    def test_a_signal_in_the_test_program_is_a_crash(self):
        # C1: a signal in the test program is status 1 with the driver's ended-early line; it
        # is a crash, not a changed output, and a row for a changed output covers none of it.
        signal = ('echo "rill: 1 discovered, 0 evaluated, 0 passed, 0 failed" >&2;'
                  ' echo "rill: ended early: a signal ended the test program (11)" >&2;'
                  ' echo "rill: first expectation without a record: a.rill:1:8: e" >&2;'
                  ' exit 1')
        head = (f'case "$2" in */a.rill) [ "$1" = test ] && {{ {signal}; }};; esac\n'
                'echo out\nexit 0\n')
        result, out = self.run_tool(head_body=head)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        report = self.read(out, "report.tsv")
        self.assertIn("a.rill\ttest\tregression-crashed\tbase ran(0) -> head crashed(1)", report)
        # A row decided for a changed output covers no crash: the task still fails.
        changed = self.root / "allow-c1-changed.tsv"
        changed.write_text("a.rill\ttest\tregression-changed\tri-x.1\tdecided\n")
        result2, out2 = self.run_tool(head_body=head, extra=("--allow", str(changed)),
                                      out=self.root / "out-c1-changed")
        self.assertEqual(result2.returncode, 1, result2.stdout + result2.stderr)
        # The row naming the measured verdict covers it.
        right = self.root / "allow-c1-right.tsv"
        right.write_text("a.rill\ttest\tregression-crashed\tri-x.1\tdecided\n")
        result3, out3 = self.run_tool(head_body=head, extra=("--allow", str(right)),
                                      out=self.root / "out-c1-right")
        self.assertEqual(result3.returncode, 0, result3.stdout + result3.stderr)

    def test_a_test_signal_after_a_base_refusal_is_listed_as_a_crash(self):
        # C1: a crash at the head after a base refusal is listed under crashes, not failed.
        signal = ('echo "rill: 1 discovered, 0 evaluated, 0 passed, 0 failed" >&2;'
                  ' echo "rill: ended early: a signal ended the test program (11)" >&2;'
                  ' exit 1')
        base = ('case "$2" in */a.rill) [ "$1" = test ] && { echo "error[R0605]: x" >&2; exit 1; };; esac\n'
                'echo out\nexit 0\n')
        head = (f'case "$2" in */a.rill) [ "$1" = test ] && {{ {signal}; }};; esac\n'
                'echo out\nexit 0\n')
        result, out = self.run_tool(base_body=base, head_body=head)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("crashes at the head: 1", summary)
        self.assertIn("a.rill test: base refused(1) -> head crashed(1)", summary)

    def test_a_panic_of_rill_itself_at_the_head_is_a_crash_not_a_changed_output(self):
        # C2: status 101 without a "panic: " line is rill panicking itself: a crash of the
        # head, which a row for a changed output does not cover.
        rill_died = 'echo "thread \'main\' panicked at crates/codegen-llvm/src/lower.rs:1:1: boom" >&2; exit 101'
        head = (f'case "$2" in */a.rill) [ "$1" = run ] && {{ {rill_died}; }};; esac\n'
                'echo out\nexit 0\n')
        result, out = self.run_tool(head_body=head)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        report = self.read(out, "report.tsv")
        self.assertIn("a.rill\trun\tregression-crashed\tbase ran(0) -> head crashed(101)", report)
        changed = self.root / "allow-c2-changed.tsv"
        changed.write_text("a.rill\trun\tregression-changed\tri-x.1\tdecided\n")
        result2, out2 = self.run_tool(head_body=head, extra=("--allow", str(changed)),
                                      out=self.root / "out-c2-changed")
        self.assertEqual(result2.returncode, 1, result2.stdout + result2.stderr)

    def test_a_panic_of_rill_itself_at_the_base_is_newly_accepted_when_the_head_runs(self):
        # C2: a panic of rill itself at the base is a toolchain failure, so a head that runs
        # is newly accepted and not a failure.
        base = ('case "$2" in */a.rill) [ "$1" = run ] && { echo "thread \'main\' panicked at x.rs:1:1: boom" >&2; exit 101; };; esac\n'
                'echo out\nexit 0\n')
        result, out = self.run_tool(base_body=base)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("a.rill run: base rill-died(101) -> head ran(0)", summary)
        self.assertIn("regressions: 0", summary)

    def test_a_base_whose_run_is_a_panic_of_rill_itself_everywhere_answers_nothing(self):
        # C2: a rill death is not "some run ran", so a base that panics everywhere measured
        # nothing and fails the task.
        base = '[ "$1" = run ] && { echo "thread \'main\' panicked at x.rs:1:1: boom" >&2; exit 101; }\necho out\nexit 0\n'
        result, out = self.run_tool(base_body=base)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("the base side answered no program", summary)

    def test_an_r0602_at_the_head_fails_naming_side_and_program(self):
        # C3: R0602 on either side fails the task, naming the side and the program, and no
        # allowlist row covers it. Only test is broken at the head here.
        r0602 = 'echo "error[R0602]: the installation has no runtime archive at lib/rill/runtime/t/librill_runtime_test.a" >&2; exit 1'
        head = (f'case "$2" in */a.rill) [ "$1" = test ] && {{ {r0602}; }};; esac\n'
                'echo out\nexit 0\n')
        result, out = self.run_tool(head_body=head)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("head a.rill test", summary)
        row = self.root / "allow-c3.tsv"
        row.write_text("a.rill\ttest\tregression-refused\tri-x.1\tdecided\n")
        result2, out2 = self.run_tool(head_body=head, extra=("--allow", str(row)),
                                      out=self.root / "out-c3-allowed")
        self.assertEqual(result2.returncode, 1, result2.stdout + result2.stderr)

    def test_an_r0602_at_the_base_fails_naming_side_and_program(self):
        # C3: the same at the base, where the verdict alone (newly accepted) would pass.
        r0602 = 'echo "error[R0602]: the installation has no runtime archive at lib/rill/runtime/t/librill_runtime_test.a" >&2; exit 1'
        base = (f'case "$2" in */a.rill) [ "$1" = test ] && {{ {r0602}; }};; esac\n'
                'echo out\nexit 0\n')
        result, out = self.run_tool(base_body=base)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        summary = self.read(out, "summary.txt")
        self.assertIn("base a.rill test", summary)

    def test_an_r0602_printed_by_a_program_that_ran_does_not_fail(self):
        # C3: the code is recorded only for an outcome that is a toolchain failure; a program
        # that ran and printed the code on its own stderr is not scanned.
        body = 'echo "error[R0602]: mine" >&2\necho out\nexit 0\n'
        result, out = self.run_tool(base_body=body, head_body=body)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_an_impossible_record_under_a_discovered_line_of_the_programs_own_is_not_ran(self):
        # The driver's report for an impossible record carries no counts line, so a counts
        # line in the stream is the program's own text and the R9000 below it decides: a
        # toolchain refusal, never two runs whose output changed.
        head = ('echo "rill: 1 discovered, 1 evaluated, 1 passed, 0 failed" >&2\n'
                'echo "error[R9000]: the test program\'s records cannot be correct: z; this is a tool failure, not a test result" >&2\n'
                "exit 3\n")
        result, out = self.run_tool(head_body=head)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        report = self.read(out, "report.tsv")
        self.assertIn('a.rill\ttest\tregression-refused', report)

    def test_the_pair_table_of_every_ending(self):
        # The table-driven test: every pair (base ending, head ending) of the module
        # docstring's table gives the verdict and the failure the table states. One run over
        # all pairs checks the verdicts, one run over the non-failing pairs must give rc 0,
        # and phase 3 below decides every pair's pass or fail again from those rows, in
        # process: no further run is started.
        commands = ("check", "run", "test")
        pairs = [(command, base, head)
                 for command in commands
                 for base in tuple(ENDINGS[command])
                 for head in tuple(ENDINGS[command])]
        expected = {command: pair_expectations(command) for command in commands}

        def stub_for(side):
            lines = ["#!/bin/sh", 'case "$2" in']
            for index, (command, base, head) in enumerate(pairs):
                program = f"p{index:03}.rill"
                name = base if side == "base" else head
                body = ENDINGS[command][name]
                lines.append(f'*/{program})')
                lines.append('  case $1 in')
                for side_command in commands:
                    ending = body if side_command == command else NEUTRAL[side_command]
                    lines.append(f'    {side_command}) {{ {ending}}};;')
                lines.append('  esac')
                lines.append('  ;;')
            lines.append('*/control.rill)')
            lines.append('  case $1 in')
            for side_command in commands:
                lines.append(f'    {side_command}) {{ {NEUTRAL[side_command]}}};;')
            lines.append('  esac')
            lines.append('  ;;')
            lines.append('esac')
            lines.append('exit 0')
            return "\n".join(lines) + "\n"

        base_prefix = make_prefix(self.root, "pair-base", stub_for("base"))
        head_prefix = make_prefix(self.root, "pair-head", stub_for("head"))

        def corpus_dir(name, indices, with_control):
            directory = self.root / name
            directory.mkdir()
            for index in indices:
                (directory / f"p{index:03}.rill").write_text("x\n")
            if with_control:
                (directory / "control.rill").write_text("x\n")
            return directory

        def run_pair_tool(corpus, out, timeout="20"):
            return subprocess.run(
                [sys.executable, str(TOOL), "base-rev", "--head", "head-rev",
                 "--base-prefix", str(base_prefix), "--head-prefix", str(head_prefix),
                 "--corpus", str(corpus), "--timeout", timeout, "--out", str(out)],
                capture_output=True, text=True, timeout=600)

        # Phase 1: one run over all pairs beside a healthy control; every row must carry the
        # table's verdict.
        all_indices = list(range(len(pairs)))
        corpus = corpus_dir("pair-corpus", all_indices, with_control=True)
        out = self.root / "pair-out"
        result = run_pair_tool(corpus, out)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr[-2000:])
        rows = {}
        for line in self.read(out, "report.tsv").splitlines()[1:]:
            program, command, verdict, detail = line.split("\t")
            rows[(program, command)] = (verdict, detail)
        for index, (command, base, head) in enumerate(pairs):
            program = f"p{index:03}.rill"
            want_verdict, _ = expected[command][(base, head)]
            for side_command in commands:
                want = want_verdict if side_command == command else "same"
                got = rows.get((program, side_command))
                self.assertIsNotNone(got, f"{program} {side_command}: no row")
                self.assertEqual(got[0], want,
                                 f"{program} {side_command}: base {base}, head {head}: {got[1]}")

        # Phase 2: the non-failing pairs alone must pass.
        passing = [index for index, (command, base, head) in enumerate(pairs)
                   if not expected[command][(base, head)][1]]
        corpus2 = corpus_dir("pair-corpus-pass", passing, with_control=True)
        result2 = run_pair_tool(corpus2, self.root / "pair-out-pass")
        self.assertEqual(result2.returncode, 0, result2.stdout + result2.stderr[-2000:])

        # Phase 3: every pair's pass or fail is decided again by itself from the rows phase 1
        # measured, with no process per pair: a pair whose verdict no longer fails is seen even
        # though the run over all pairs stays red on the other failures. The control's rows are
        # phase 1's, and they answer both sides as a run beside the control did; r0602 comes
        # from phase 1's summary, the tool's own detection and not the expectation table.
        import compare_programs
        control_rows = [(program, command, verdict, detail)
                        for (program, command), (verdict, detail) in rows.items()
                        if program == "control.rill"]
        r0602_by_program = {}
        for line in self.read(out, "summary.txt").splitlines():
            match = re.fullmatch(r"  (base|head) (p\d+\.rill) (check|run|test): error\[R0602\]", line)
            if match:
                r0602_by_program.setdefault(match.group(2), []).append(match.groups())
        for index, (command, base, head) in enumerate(pairs):
            program = f"p{index:03}.rill"
            want = 1 if expected[command][(base, head)][1] else 0
            judged = [(program, side_command, *rows[(program, side_command)])
                      for side_command in commands] + control_rows
            status = compare_programs.exit_status(
                judged, {}, [], {"base": True, "head": True}, r0602_by_program.get(program, ()))
            self.assertEqual(status, want,
                             f"pair {index} ({command} {base} -> {head}) exit status {status}, expected {want}")


def _alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


if __name__ == "__main__":
    unittest.main()