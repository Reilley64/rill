"""Tests for the manual macOS VM fallback (ri-qlh.170).

The script's external boundaries are faked: the GitHub API, host sampling and
the tart command line. Every test drives the public entry point, so a refusal
or a cleanup guarantee is observed through what the script did or did not do.
"""
import io
from contextlib import redirect_stderr, redirect_stdout
import os
from pathlib import Path
import shutil
import stat
import tempfile
import unittest

import macos_vm


class FakeHost:
    """Programmable host sampling: load, free memory, free disk and running VMs."""

    def __init__(self, load1=3.0, mem_free_pct=70, disk_free_gb=90.0, vm_running=False):
        self.load1_value = load1
        self.mem_free_pct_value = mem_free_pct
        self.disk_free_gb_value = disk_free_gb
        self.vm_running = vm_running

    def load1(self):
        return self.load1_value

    def memory_free_pct(self):
        return self.mem_free_pct_value

    def disk_free_gb(self):
        return self.disk_free_gb_value

    def other_vm_running(self):
        return self.vm_running


class FakeGithub:
    """The GitHub API: records every call and answers from a programmed table."""

    def __init__(self):
        self.calls = []
        self.bodies = {}
        self.responses = {}

    def answer(self, method, path, status=200, body=None):
        self.responses[(method, path)] = (status, body)

    def request(self, method, path, body=None, token=None):
        self.calls.append((method, path))
        if body is not None:
            self.bodies[(method, path)] = body
        key = (method, path)
        if key not in self.responses:
            return (404, None)
        return self.responses[key]


class FakeProcess:
    def __init__(self, pid=4242):
        self.pid = pid
        self.returncode = None
        self.killed = []

    def poll(self):
        return self.returncode

    def wait(self, timeout=None):
        self.returncode = 0
        return 0

    def kill_group(self):
        self.killed.append("group")


class FakeShell:
    """The tart command line: records what ran and answers from a programmed table."""

    def __init__(self):
        self.started = []
        self.runs = []
        self.inputs = []
        self.processes = []

    def run(self, argv, input=None, timeout=None):
        self.runs.append(argv)
        self.inputs.append(input)
        return macos_vm.CommandResult(0, "", "")

    def start(self, argv):
        self.started.append(argv)
        process = FakeProcess()
        self.processes.append(process)
        return process


class Deps:
    def __init__(self, host=None, github=None, shell=None, credential="token", lock=None):
        self.host = host or FakeHost()
        self.github = github or FakeGithub()
        self.shell = shell or FakeShell()
        self.credential = credential
        self.lock = lock


def run_job(deps, run_id=123, job_id=456):
    err = io.StringIO()
    out = io.StringIO()
    with redirect_stderr(err), redirect_stdout(out):
        code = macos_vm.run_arm64_job(run_id=run_id, job_id=job_id, deps=deps)
    return code, err.getvalue(), out.getvalue()


class RefusalTests(unittest.TestCase):
    RUN = "/repos/Reilley64/rill/actions/runs/123"

    def run_body(self, **overrides):
        body = {
            "status": "queued",
            "event": "pull_request",
            "path": ".github/workflows/macos.yml",
            "head_repository": {"full_name": "Reilley64/rill"},
            "pull_requests": [{"number": 7}],
        }
        body.update(overrides)
        return body

    def job_body(self, job_id=456, status="queued"):
        return {"jobs": [{"id": job_id, "name": "Test: Scaffold checks (macos-15)", "status": status}]}

    def queued_deps(self, run_body=None, job_body=None, labels=None):
        deps = Deps()
        token = Path(tempfile.mkdtemp(prefix="rill-token-")) / "token"
        token.write_text("gh-secret")
        os.chmod(token, 0o600)

        def discard():
            os.unlink(token)
            os.rmdir(token.parent)

        self.addCleanup(discard)
        deps.credential = str(token)
        deps.github.answer("GET", self.RUN, body=run_body if run_body is not None else self.run_body())
        deps.github.answer("GET", self.RUN + "/jobs", body=job_body if job_body is not None else self.job_body())
        deps.github.answer("GET", "/repos/Reilley64/rill/issues/7/labels",
                           body=[{"name": "ci:macos-local"}] if labels is None else labels)
        return deps

    def test_a_job_of_a_fork_refuses(self):
        deps = self.queued_deps(run_body=self.run_body(head_repository={"full_name": "someone/rill"}))
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertEqual(deps.shell.started, [])
        self.assertIn("someone/rill", err)

    def test_a_run_that_is_not_a_pull_request_event_refuses(self):
        deps = self.queued_deps(run_body=self.run_body(event="push"))
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertEqual(deps.shell.started, [])
        self.assertIn("pull_request", err)

    def test_a_run_of_another_workflow_file_refuses(self):
        deps = self.queued_deps(run_body=self.run_body(path=".github/workflows/native.yml"))
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertEqual(deps.shell.started, [])
        self.assertIn("native.yml", err)

    def test_a_job_that_is_not_queued_refuses(self):
        deps = self.queued_deps(job_body=self.job_body(status="in_progress"))
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertEqual(deps.shell.started, [])
        self.assertIn("queued", err)

    def test_a_pull_request_without_the_local_label_refuses(self):
        deps = self.queued_deps(labels=[{"name": "ci:macos"}, {"name": "enhancement"}])
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertEqual(deps.shell.started, [])
        self.assertIn("ci:macos-local", err)

    def test_a_busy_host_refuses_before_any_api_or_vm_work(self):
        deps = Deps(host=FakeHost(load1=macos_vm.START_MAX_LOAD1 + 0.5))
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertEqual(deps.github.calls, [])
        self.assertEqual(deps.shell.started, [])
        self.assertIn("load", err)

    def test_low_free_memory_refuses_before_any_api_or_vm_work(self):
        deps = Deps(host=FakeHost(mem_free_pct=macos_vm.START_MIN_MEM_FREE_PCT - 1))
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertEqual(deps.github.calls, [])
        self.assertEqual(deps.shell.started, [])
        self.assertIn("memory", err)

    def test_low_free_disk_refuses_before_any_api_or_vm_work(self):
        deps = Deps(host=FakeHost(disk_free_gb=macos_vm.MIN_DISK_FREE_GB - 0.5))
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertEqual(deps.github.calls, [])
        self.assertEqual(deps.shell.started, [])
        self.assertIn("disk", err)

    def test_another_running_vm_refuses_before_any_api_or_vm_work(self):
        deps = Deps(host=FakeHost(vm_running=True))
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertEqual(deps.github.calls, [])
        self.assertEqual(deps.shell.started, [])
        self.assertIn("VM", err)

    def test_a_missing_credential_refuses_with_the_path_it_looks_for(self):
        with tempfile.TemporaryDirectory() as directory:
            deps = Deps(credential=str(Path(directory) / "absent.token"))
            code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("absent.token", err)
        self.assertEqual(deps.github.calls, [])
        self.assertEqual(deps.shell.started, [])

    def test_a_credential_readable_by_others_refuses(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "token"
            path.write_text("gh-secret")
            os.chmod(path, stat.S_IRUSR | stat.S_IWUSR | stat.S_IRGRP)
            deps = Deps(credential=str(path))
            code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn(str(path), err)
        self.assertEqual(deps.github.calls, [])


class _ProvisionedDeps:
    """A verified, queued arm64 job with a private credential and a free lock."""

    RUN = "/repos/Reilley64/rill/actions/runs/123"

    def happy_deps(self):
        directory = tempfile.mkdtemp(prefix="rill-lock-")
        self.addCleanup(shutil.rmtree, directory, ignore_errors=True)
        deps = Deps(lock=str(Path(directory) / "lock"))
        token = Path(tempfile.mkdtemp(prefix="rill-token-")) / "token"
        token.write_text("gh-secret")
        os.chmod(token, 0o600)

        def discard():
            os.unlink(token)
            os.rmdir(token.parent)

        self.addCleanup(discard)
        deps.credential = str(token)
        deps.github.answer("GET", self.RUN, body={
            "status": "queued", "event": "pull_request", "path": ".github/workflows/macos.yml",
            "head_repository": {"full_name": "Reilley64/rill"}, "pull_requests": [{"number": 7}]})
        deps.github.answer("GET", self.RUN + "/jobs",
                           body={"jobs": [{"id": 456, "name": "Test: Scaffold checks (macos-15)", "status": "queued"}]})
        deps.github.answer("GET", "/repos/Reilley64/rill/issues/7/labels", body=[{"name": "ci:macos-local"}])
        deps.github.answer("POST", "/repos/Reilley64/rill/actions/runners/generate-jitconfig", status=201,
                           body={"runner": {"id": 99, "name": "minted", "status": "offline"},
                                 "encoded_jit_config": "ENCRYPTED-CONFIG"})
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/jobs/456",
                           body={"id": 456, "status": "completed", "conclusion": "success", "runner_id": 99})
        return deps

    def clones(self, deps):
        return [argv for argv in deps.shell.runs if "clone" in argv]

    def vm_name(self, deps):
        return self.clones(deps)[0][-1]


class VmLifecycleTests(_ProvisionedDeps, unittest.TestCase):
    def test_a_verified_job_boots_a_fresh_isolated_clone_of_the_base_image(self):
        deps = self.happy_deps()
        code, _, _ = run_job(deps)
        self.assertEqual(code, 0)
        clones = self.clones(deps)
        self.assertEqual(len(clones), 1)
        self.assertIn(macos_vm.BASE_IMAGE, clones[0])
        name = clones[0][-1]
        self.assertTrue(name)
        self.assertEqual(len(deps.shell.started), 1)
        argv = deps.shell.started[0]
        self.assertIn("run", argv)
        for flag in ("--no-graphics", "--no-audio", "--no-clipboard"):
            self.assertIn(flag, argv)
        self.assertNotIn("--dir", argv)
        self.assertIn(name, argv)
        self.assertTrue(any("exec" in run and name in run for run in deps.shell.runs))

    def test_two_runs_get_different_vm_names(self):
        first, second = self.happy_deps(), self.happy_deps()
        run_job(first)
        run_job(second)
        self.assertNotEqual(self.clones(first)[0][-1], self.clones(second)[0][-1])

    def test_a_held_lock_refuses_a_second_concurrent_run(self):
        deps = self.happy_deps()
        Path(deps.lock).write_text(str(os.getpid()))
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("lock", err.lower())
        self.assertEqual(deps.shell.started, [])
        self.assertEqual(self.clones(deps), [])

    def test_a_finished_run_releases_the_lock(self):
        deps = self.happy_deps()
        run_job(deps)
        self.assertFalse(os.path.exists(deps.lock))


class MintAndRunTests(_ProvisionedDeps, unittest.TestCase):
    JOB = "/repos/Reilley64/rill/actions/jobs/456"
    MINT = "/repos/Reilley64/rill/actions/runners/generate-jitconfig"

    def test_the_deadline_exceeds_the_job_timeout_plus_boot(self):
        self.assertGreater(macos_vm.OVERALL_DEADLINE_S, macos_vm.JOB_TIMEOUT_MINUTES * 60 + macos_vm.AGENT_WAIT_S)

    def test_the_minted_runner_takes_the_single_job_with_its_blob_on_stdin(self):
        deps = self.happy_deps()
        code, _, _ = run_job(deps)
        self.assertEqual(code, 0)
        self.assertIn(("POST", self.MINT), deps.github.calls)
        body = deps.github.bodies[("POST", self.MINT)]
        self.assertEqual(body["labels"], [macos_vm.RUNNER_LABEL])
        self.assertEqual(body["name"], self.vm_name(deps))
        self.assertIn("ENCRYPTED-CONFIG", deps.shell.inputs)
        self.assertFalse(any("ENCRYPTED-CONFIG" in part for argv in deps.shell.runs + deps.shell.started for part in argv))
        self.assertTrue(any("run.sh" in " ".join(argv) for argv in deps.shell.runs + deps.shell.started))

    def test_a_foreign_queued_run_refuses_before_any_vm_work(self):
        deps = self.happy_deps()
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs?status=queued",
                           body={"workflow_runs": [{"id": 999, "path": ".github/workflows/macos.yml",
                                                    "head_repository": {"full_name": "someone/rill"},
                                                    "status": "queued"}]})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("someone/rill", err)
        self.assertEqual(deps.shell.started, [])
        self.assertEqual(self.clones(deps), [])
        self.assertNotIn(("POST", self.MINT), deps.github.calls)

    def test_a_job_taken_by_another_runner_kills_the_vm(self):
        deps = self.happy_deps()
        deps.github.answer("GET", self.JOB,
                           body={"id": 456, "status": "in_progress", "runner_id": 12345,
                                 "runner_name": "someone-elses-runner"})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("someone-elses-runner", err)
        self.assertTrue(any(process.killed for process in deps.shell.processes))


if __name__ == "__main__":
    unittest.main()