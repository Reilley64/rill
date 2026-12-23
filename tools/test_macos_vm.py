import io
from contextlib import redirect_stderr, redirect_stdout
import os
from pathlib import Path
import shutil
import signal
import stat
import sys
import tempfile
import unittest

import macos_vm


class FakeHost:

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


class Sequence:

    def __init__(self, bodies):
        self.bodies = bodies


class FakeGithub:

    def __init__(self):
        self.calls = []
        self.bodies = {}
        self.responses = {}
        self.seen = {}

    def answer(self, method, path, status=200, body=None):
        self.responses[(method, path)] = (status, body)

    def request(self, method, path, body=None, token=None):
        self.calls.append((method, path))
        if body is not None:
            self.bodies[(method, path)] = body
        key = (method, path)
        if key not in self.responses:
            return (404, None)
        status, body = self.responses[key]
        if callable(body):
            body = body()
        if isinstance(body, Sequence):
            index = min(self.seen.get(key, 0), len(body.bodies) - 1)
            self.seen[key] = index + 1
            body = body.bodies[index]
        return (status, body)


class FakeProcess:
    def __init__(self, pid=4242, returncode=None):
        self.pid = pid
        self.returncode = returncode
        self.killed = []

    def poll(self):
        return self.returncode

    def wait(self, timeout=None):
        self.returncode = 0
        return 0

    def kill_group(self):
        self.killed.append("group")


class FakeClock:

    def __init__(self):
        self.t = 0.0

    def monotonic(self):
        return self.t

    def sleep(self, seconds):
        self.t += seconds


class FakeShell:

    def __init__(self):
        self.started = []
        self.runs = []
        self.inputs = []
        self.logs = []
        self.processes = []
        self.start_returns = []
        self.fail_run = None

    def run(self, argv, input=None, timeout=None):
        self.runs.append(argv)
        self.inputs.append(input)
        if self.fail_run is not None and self.fail_run(argv):
            return macos_vm.CommandResult(1, "", "probe failed")
        return macos_vm.CommandResult(0, "", "")

    def start(self, argv, log=None):
        self.started.append(argv)
        self.inputs.append(None)
        self.logs.append(log)
        if self.start_returns:
            process = self.start_returns.pop(0)
        else:
            process = FakeProcess()
        self.processes.append(process)
        return process


class Deps:
    def __init__(self, host=None, github=None, shell=None, credential="token", lock=None, clock=None,
                 log_dir=None):
        self.host = host or FakeHost()
        self.github = github or FakeGithub()
        self.shell = shell or FakeShell()
        self.credential = credential
        self.lock = lock
        self.clock = clock
        # Every run writes its logs here, so no test writes into the repository;
        # a default directory is removed when this Deps is collected.
        self._log_tmp = None
        if log_dir is None:
            self._log_tmp = tempfile.TemporaryDirectory(prefix="rill-vm-logs-")
            self.log_dir = self._log_tmp.name
        else:
            self.log_dir = log_dir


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
        return {"jobs": [{"id": job_id, "name": "Test: Scaffold checks (macos-15)", "status": status,
                          "labels": ["rill-vm-arm64"]}]}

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
        deps.github.answer("GET", self.RUN + "/jobs?per_page=100&page=1", body=job_body if job_body is not None else self.job_body())
        deps.github.answer("GET", "/repos/Reilley64/rill/issues/7/labels",
                           body=[{"name": "ci:macos-local"}] if labels is None else labels)
        return deps

    def test_a_job_without_the_runner_label_refuses(self):
        deps = self.queued_deps(job_body={"jobs": [{"id": 456, "name": "Test: Scaffold checks (macos-15)",
                                                    "status": "queued", "labels": ["macos-15"]}]})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("rill-vm-arm64", err)
        self.assertEqual(deps.shell.started, [])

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

    def test_a_run_that_names_no_pull_request_refuses(self):
        deps = self.queued_deps(run_body=self.run_body(pull_requests=[]))
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertEqual(deps.shell.started, [])
        self.assertIn("no pull request", err)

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

    RUN = "/repos/Reilley64/rill/actions/runs/123"

    def happy_deps(self):
        directory = tempfile.mkdtemp(prefix="rill-lock-")
        self.addCleanup(shutil.rmtree, directory, ignore_errors=True)
        deps = Deps(lock=str(Path(directory) / "lock"))
        token = Path(tempfile.mkdtemp(prefix="rill-token-")) / "token"
        token.write_text("SECRET-TOKEN-VALUE")
        os.chmod(token, 0o600)

        def discard():
            os.unlink(token)
            os.rmdir(token.parent)

        self.addCleanup(discard)
        deps.credential = str(token)
        deps.github.answer("GET", self.RUN, body={
            "status": "queued", "event": "pull_request", "path": ".github/workflows/macos.yml",
            "head_repository": {"full_name": "Reilley64/rill"}, "pull_requests": [{"number": 7}]})
        deps.github.answer("GET", self.RUN + "/jobs?per_page=100&page=1",
                           body={"jobs": [{"id": 456, "name": "Test: Scaffold checks (macos-15)", "status": "queued",
                                           "labels": ["rill-vm-arm64"]}]})
        deps.github.answer("GET", "/repos/Reilley64/rill/issues/7/labels", body=[{"name": "ci:macos-local"}])
        for state in macos_vm.SCAN_STATUSES:
            deps.github.answer("GET", f"/repos/Reilley64/rill/actions/runs?status={state}&per_page=100&page=1",
                               body={"workflow_runs": []})
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/permissions/fork-pr-contributor-approval",
                           body={"approval_policy": macos_vm.FORK_APPROVAL_STRICTEST})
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
        boot = next(argv for argv in deps.shell.started if "run" in argv)
        for flag in ("--no-graphics", "--no-audio", "--no-clipboard"):
            self.assertIn(flag, boot)
        self.assertNotIn("--dir", boot)
        self.assertIn(name, boot)
        self.assertTrue(any("exec" in run and name in run for run in deps.shell.runs))

    def test_two_runs_get_different_vm_names(self):
        first, second = self.happy_deps(), self.happy_deps()
        run_job(first)
        run_job(second)
        self.assertNotEqual(self.clones(first)[0][-1], self.clones(second)[0][-1])

    def test_a_held_lock_refuses_a_second_concurrent_run(self):
        import fcntl
        deps = self.happy_deps()
        handle = open(deps.lock, "a+")
        fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        try:
            code, err, _ = run_job(deps)
        finally:
            handle.close()
        self.assertNotEqual(code, 0)
        self.assertIn("lock", err.lower())
        self.assertEqual(deps.shell.started, [])
        self.assertEqual(self.clones(deps), [])

    def test_a_finished_run_releases_the_lock(self):
        import fcntl
        deps = self.happy_deps()
        run_job(deps)
        handle = open(deps.lock, "a+")
        fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        handle.close()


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
        self.assertEqual(body["runner_group_id"], macos_vm.RUNNER_GROUP_ID)
        self.assertIn("ENCRYPTED-CONFIG\n", deps.shell.inputs)
        self.assertFalse(any("ENCRYPTED-CONFIG" in part for argv in deps.shell.runs + deps.shell.started for part in argv))
        self.assertTrue(any("run.sh" in " ".join(argv) for argv in deps.shell.runs + deps.shell.started))
        name = self.vm_name(deps)
        self.assertTrue(all(log and name in log for log in deps.shell.logs), deps.shell.logs)

    def test_a_foreign_queued_run_refuses_before_any_vm_work(self):
        deps = self.happy_deps()
        foreign = {"workflow_runs": [{"id": 999, "path": ".github/workflows/macos.yml",
                                      "head_repository": {"full_name": "someone/rill"},
                                      "status": "queued"}]}
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs?status=queued&per_page=100&page=1",
                           body=foreign)
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs/999/jobs?per_page=100&page=1",
                           body={"jobs": [{"id": 1, "labels": ["rill-vm-arm64"]}]})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("someone/rill", err)
        self.assertEqual(deps.shell.started, [])
        self.assertEqual(self.clones(deps), [])
        self.assertNotIn(("POST", self.MINT), deps.github.calls)

    def test_a_foreign_run_that_does_not_ask_for_the_runner_label_is_allowed(self):
        deps = self.happy_deps()
        foreign = {"workflow_runs": [{"id": 999, "path": ".github/workflows/check.yml",
                                      "head_repository": {"full_name": "someone/rill"},
                                      "status": "queued"}]}
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs?status=queued&per_page=100&page=1",
                           body=foreign)
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs/999/jobs?per_page=100&page=1",
                           body={"jobs": [{"id": 1, "labels": ["ubuntu-24.04"]}]})
        code, _, _ = run_job(deps)
        self.assertEqual(code, 0)

    def test_a_scan_that_cannot_answer_refuses_rather_than_failing_open(self):
        deps = self.happy_deps()
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs?status=queued&per_page=100&page=1",
                           status=500, body=None)
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("500", err)
        self.assertEqual(deps.shell.started, [])

    def test_a_foreign_run_appearing_after_boot_refuses_and_cleans_up(self):
        deps = self.happy_deps()
        foreign = {"workflow_runs": [{"id": 999, "path": ".github/workflows/macos.yml",
                                      "head_repository": {"full_name": "someone/rill"},
                                      "status": "queued"}]}
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs?status=queued&per_page=100&page=1",
                           body=Sequence([{"workflow_runs": []}, foreign]))
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs/999/jobs?per_page=100&page=1",
                           body={"jobs": [{"id": 1, "labels": ["rill-vm-arm64"]}]})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("someone/rill", err)
        self.assertEqual(len(self.clones(deps)), 1)
        self.assertNotIn(("POST", self.MINT), deps.github.calls)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))

    def test_a_job_taken_by_another_runner_kills_the_vm(self):
        deps = self.happy_deps()
        deps.github.answer("GET", self.JOB,
                           body={"id": 456, "status": "in_progress", "runner_id": 12345,
                                 "runner_name": "someone-elses-runner"})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("someone-elses-runner", err)
        self.assertTrue(any(process.killed for process in deps.shell.processes))

    def test_either_arm64_job_of_the_run_may_take_the_runner(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        deps.github.answer("GET", self.RUN + "/jobs?per_page=100&page=1", body={"jobs": [
            {"id": 456, "name": "Test: Scaffold checks (macos-15)", "status": "queued", "labels": ["rill-vm-arm64"]},
            {"id": 457, "name": "Test: Native acceptance (macos-15)", "status": "queued", "labels": ["rill-vm-arm64"]}]})
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/jobs/456",
                           body={"id": 456, "status": "queued", "labels": ["rill-vm-arm64"]})
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/jobs/457",
                           body={"id": 457, "status": "completed", "conclusion": "success", "runner_id": 99})
        code, _, out = run_job(deps)
        self.assertEqual(code, 0)
        self.assertIn("457", out + "")

    def test_a_busy_runner_with_no_job_of_the_run_kills_the_vm(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        deps.github.answer("GET", self.JOB, body={"id": 456, "status": "queued", "labels": ["rill-vm-arm64"]})
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runners/99",
                           body={"id": 99, "status": "online", "busy": True})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("busy", err)
        self.assertTrue(any(process.killed for process in deps.shell.processes))

    def test_a_zero_runner_id_means_not_taken(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        deps.github.answer("GET", self.JOB,
                           body={"id": 456, "status": "in_progress", "runner_id": 0})
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runners/99",
                           body={"id": 99, "status": "online", "busy": False})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("took no job", err)
        self.assertNotIn("another runner", err)

    def test_a_job_that_left_the_queue_after_boot_refuses_before_minting(self):
        deps = self.happy_deps()
        queued = {"jobs": [{"id": 456, "name": "Test: Scaffold checks (macos-15)", "status": "queued",
                            "labels": ["rill-vm-arm64"]}]}
        started = {"jobs": [{"id": 456, "name": "Test: Scaffold checks (macos-15)", "status": "in_progress",
                             "labels": ["rill-vm-arm64"]}]}
        deps.github.answer("GET", self.RUN + "/jobs?per_page=100&page=1", body=Sequence([queued, started]))
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("queued", err)
        self.assertNotIn(("POST", self.MINT), deps.github.calls)

    def test_a_job_that_lost_the_runner_label_after_boot_refuses_before_minting(self):
        deps = self.happy_deps()
        labelled = {"jobs": [{"id": 456, "name": "Test: Scaffold checks (macos-15)", "status": "queued",
                              "labels": ["rill-vm-arm64"]}]}
        unlabeled = {"jobs": [{"id": 456, "name": "Test: Scaffold checks (macos-15)", "status": "queued",
                               "labels": ["macos-15"]}]}
        deps.github.answer("GET", self.RUN + "/jobs?per_page=100&page=1", body=Sequence([labelled, unlabeled]))
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("rill-vm-arm64", err)
        self.assertNotIn(("POST", self.MINT), deps.github.calls)

    def test_a_job_that_concluded_failure_fails_the_run(self):
        deps = self.happy_deps()
        deps.github.answer("GET", self.JOB,
                           body={"id": 456, "status": "completed", "conclusion": "failure", "runner_id": 99})
        code, err, _ = run_job(deps)
        self.assertEqual(code, 4)
        self.assertIn("failure", err)

    def test_a_foreign_work_verdict_does_not_hold_the_vm_for_a_log_copy(self):
        deps = self.happy_deps()
        deps.github.answer("GET", self.JOB,
                           body={"id": 456, "status": "in_progress", "runner_id": 12345,
                                 "runner_name": "someone-elses-runner"})
        run_job(deps)
        copies = [argv for argv in deps.shell.runs if "cat" in argv]
        self.assertEqual(copies, [])

    def test_a_deregistration_that_raises_still_finishes_cleanup(self):
        deps = self.happy_deps()
        original = deps.github.request

        def raising(method, path, body=None, token=None):
            if method == "DELETE":
                raise OSError("connection reset")
            return original(method, path, body=body, token=token)

        deps.github.request = raising
        code, _, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))

    def test_the_token_is_never_printed(self):
        deps = self.happy_deps()
        code, err, out = run_job(deps)
        self.assertEqual(code, 0)
        self.assertNotIn("SECRET-TOKEN-VALUE", err + out)


class WatchAndCleanupTests(_ProvisionedDeps, unittest.TestCase):
    JOB = "/repos/Reilley64/rill/actions/jobs/456"
    MINT = "/repos/Reilley64/rill/actions/runners/generate-jitconfig"
    RUNNER_DELETE = "/repos/Reilley64/rill/actions/runners/99"

    def stuck_deps(self, clock=None):
        deps = self.happy_deps()
        deps.clock = clock or FakeClock()
        deps.github.answer("GET", self.JOB,
                           body={"id": 456, "status": "in_progress", "runner_id": 99})
        return deps

    def assert_vm_and_runner_removed(self, deps):
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))
        self.assertIn(("DELETE", self.RUNNER_DELETE), deps.github.calls)

    def test_an_agent_that_never_answers_times_out_and_cleans_up(self):
        deps = self.stuck_deps()
        deps.shell.fail_run = lambda argv: argv[-1] == "true"
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("guest agent", err)
        self.assertLess(deps.clock.t, macos_vm.AGENT_WAIT_S + 10)
        self.assertNotIn(("POST", self.MINT), deps.github.calls)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))
        self.assertTrue(any(process.killed for process in deps.shell.processes))

    def test_the_deadline_kills_the_job(self):
        deps = self.stuck_deps()
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("deadline", err)
        self.assertGreaterEqual(deps.clock.t, macos_vm.OVERALL_DEADLINE_S)
        self.assert_vm_and_runner_removed(deps)
        self.assertTrue(any(process.killed for process in deps.shell.processes))

    def test_load_above_the_run_limit_stops_the_job(self):
        deps = self.stuck_deps()
        reads = {"n": 0}

        def rising():
            reads["n"] += 1
            return 3.0 if reads["n"] <= 2 else 13.0

        deps.host.load1 = rising
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("load", err)
        self.assert_vm_and_runner_removed(deps)

    def test_disk_under_the_floor_stops_the_job(self):
        deps = self.stuck_deps()
        reads = {"n": 0}

        def falling():
            reads["n"] += 1
            return 90.0 if reads["n"] <= 1 else macos_vm.MIN_DISK_FREE_GB - 5

        deps.host.disk_free_gb = falling
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("disk", err)
        self.assert_vm_and_runner_removed(deps)

    def test_an_interrupt_cleans_up_the_vm_and_the_registration(self):
        deps = self.stuck_deps()
        reads = {"n": 0}

        def interrupting():
            reads["n"] += 1
            if reads["n"] > 1:
                raise KeyboardInterrupt
            return 3.0

        deps.host.load1 = interrupting
        with self.assertRaises(KeyboardInterrupt):
            run_job(deps)
        self.assert_vm_and_runner_removed(deps)

    def test_an_empty_credential_file_refuses(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "token"
            path.write_text("\n")
            os.chmod(path, 0o600)
            deps = Deps(credential=str(path))
            code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("empty", err)

    def test_the_lock_file_is_closed_after_the_run(self):
        import builtins
        from unittest.mock import patch
        deps = self.happy_deps()
        real_open = builtins.open
        opened = []

        def tracking_open(file, *args, **kwargs):
            handle = real_open(file, *args, **kwargs)
            opened.append(handle)
            return handle

        with patch("builtins.open", side_effect=tracking_open):
            run_job(deps)
        lock_handles = [handle for handle in opened if str(getattr(handle, "name", "")).endswith("lock")]
        self.assertTrue(lock_handles)
        self.assertTrue(all(handle.closed for handle in lock_handles))

    def test_a_cleanup_step_failing_does_not_skip_the_rest(self):
        class RaisingProcess(FakeProcess):
            def kill_group(self):
                raise OSError("boom")

        deps = self.stuck_deps()
        deps.github.answer("GET", self.JOB,
                           body={"id": 456, "status": "completed", "conclusion": "failure",
                                 "runner_id": 99})
        deps.shell.start_returns = [RaisingProcess(), RaisingProcess()]
        code, _, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))

    def test_a_cleanup_step_failing_without_a_message_still_fails_the_run(self):
        # A bare exception formats to an empty string; the step must still
        # be reported and counted, or a successful job would exit 0.
        class SilentProcess(FakeProcess):
            def kill_group(self):
                raise OSError()

        deps = self.happy_deps()
        deps.shell.start_returns = [SilentProcess(), SilentProcess()]
        code, _, _ = run_job(deps)
        self.assertEqual(code, 6)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))

    def test_a_failure_after_clone_still_deletes_the_vm(self):
        deps = self.happy_deps()
        deps.shell.fail_run = lambda argv: "set" in argv
        code, _, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))

    def test_a_lost_mint_response_is_resolved_by_name(self):
        deps = self.happy_deps()
        deps.github.answer("POST", self.MINT, status=500, body=None)
        cloned = []
        original_run = deps.shell.run

        def remember(argv, input=None, timeout=None):
            if "clone" in argv:
                cloned.append(argv[-1])
            return original_run(argv, input=input, timeout=timeout)

        deps.shell.run = remember
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runners?per_page=100&page=1",
                           body=lambda: {"runners": [{"id": 77, "name": cloned[-1] if cloned else ""}]})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("500", err)
        self.assertIn(("DELETE", "/repos/Reilley64/rill/actions/runners/77"), deps.github.calls)

    def test_a_runner_that_will_not_delete_is_reported(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        deps.github.answer("DELETE", "/repos/Reilley64/rill/actions/runners/99", status=409, body=None)
        code, err, _ = run_job(deps)
        self.assertEqual(code, 6)
        self.assertIn("99", err)
        self.assertIn("may still be registered", err)

    def test_a_credential_refusal_never_prints_the_file(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "token"
            path.write_text("SECRET-TOKEN-VALUE\n")
            os.chmod(path, stat.S_IRUSR | stat.S_IWUSR | stat.S_IRGRP)
            deps = Deps(credential=str(path))
            code, err, out = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("readable", err)
        self.assertNotIn("SECRET-TOKEN-VALUE", err + out)

    def test_the_token_never_leaves_the_credential(self):
        import json as json_module
        from unittest.mock import patch
        deps = self.happy_deps()
        table = deps.github
        recorded = []

        def fake_urlopen(request, timeout=None):
            import urllib.error as urlerror
            path = request.full_url[len(macos_vm.RealGithub.API):]
            recorded.append(dict(request.headers))
            status, body = table.request(request.get_method(), path,
                                         json_module.loads(request.data) if request.data else None)
            if status >= 400:
                raise urlerror.HTTPError(request.full_url, status, "", {}, None)
            payload = io.BytesIO(b"" if body is None else json_module.dumps(body).encode())
            payload.status = status

            class Context(io.BytesIO):
                def __enter__(self):
                    return self

                def __exit__(self, *exc):
                    return False

            response = Context(payload.getvalue())
            response.status = status
            return response

        deps.github = macos_vm.RealGithub(deps.credential)
        with patch.object(macos_vm.urllib.request, "urlopen", fake_urlopen):
            code, err, out = run_job(deps)
        self.assertEqual(code, 0)
        self.assertTrue(any(headers.get("Authorization") == "Bearer SECRET-TOKEN-VALUE"
                            for headers in recorded), recorded)
        argv_text = " ".join(part for argv in deps.shell.runs + deps.shell.started for part in argv)
        self.assertNotIn("SECRET-TOKEN-VALUE", argv_text + "".join(str(i) for i in deps.shell.inputs)
                         + err + out)

    def test_a_runner_marked_busy_before_its_job_shows_up_is_not_killed(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runners/99",
                           body={"id": 99, "status": "online", "busy": True})
        deps.github.answer("GET", self.JOB,
                           body=Sequence([{"id": 456, "status": "queued", "labels": ["rill-vm-arm64"]},
                                          {"id": 456, "status": "in_progress", "runner_id": 99},
                                          {"id": 456, "status": "completed", "conclusion": "success",
                                           "runner_id": 99}]))
        code, _, _ = run_job(deps)
        self.assertEqual(code, 0)

    def test_a_runner_busy_with_no_job_of_the_run_for_a_full_window_is_killed(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runners/99",
                           body={"id": 99, "status": "online", "busy": True})
        deps.github.answer("GET", self.JOB,
                           body={"id": 456, "status": "queued", "labels": ["rill-vm-arm64"]})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("busy", err)
        self.assertGreaterEqual(deps.clock.t, macos_vm.BUSY_GRACE_S)

    def test_the_guest_snippet_passes_the_blob_to_run_sh(self):
        import subprocess
        import time
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory) / "runner"
            home.mkdir()
            stub = home / "run.sh"
            stub.write_text("#!/bin/sh\necho \"$@\" > args.txt\nsleep 3\n")
            stub.chmod(0o755)
            original = (macos_vm.RUNNER_HOME, macos_vm.LAUNCH_STATE_GUEST, macos_vm.RUNNER_LOG_GUEST)
            macos_vm.RUNNER_HOME = str(home)
            macos_vm.LAUNCH_STATE_GUEST = str(Path(directory) / "state")
            macos_vm.RUNNER_LOG_GUEST = str(Path(directory) / "runner.log")
            try:
                command = macos_vm._launch_command("vm")
                with_newline = subprocess.run(command[4:], input="BLOBVAL\n", capture_output=True, text=True)
                self.assertEqual(with_newline.returncode, 0, with_newline.stderr)
                deadline = time.monotonic() + 5
                while not (home / "args.txt").exists() and time.monotonic() < deadline:
                    time.sleep(0.1)
                self.assertEqual((home / "args.txt").read_text().strip(), "--jitconfig BLOBVAL")
                (home / "args.txt").unlink()
                subprocess.run(command[4:], input="BLOBVAL", capture_output=True, text=True)
                time.sleep(0.5)
                self.assertFalse((home / "args.txt").exists(), "read without a newline must not start run.sh")
            finally:
                (macos_vm.RUNNER_HOME, macos_vm.LAUNCH_STATE_GUEST, macos_vm.RUNNER_LOG_GUEST) = original

    def test_five_simulated_detached_launches_complete_and_retrieve_their_result(self):
        completed = {"id": 456, "status": "completed", "conclusion": "success", "runner_id": 99}
        for run in range(5):
            with self.subTest(run=run):
                deps = self.happy_deps()
                deps.clock = FakeClock()
                deps.github.answer("GET", self.JOB,
                                   body=Sequence([{"id": 456, "status": "in_progress", "runner_id": 99}] * 72
                                                 + [completed]))
                code, _, out = run_job(deps)
                self.assertEqual(code, 0)
                self.assertGreaterEqual(deps.clock.t, 6 * 60)

    def test_a_launch_that_never_succeeds_deletes_the_vm_with_a_clear_error(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        deps.shell.fail_run = lambda argv: "run.sh" in " ".join(argv)
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("launch", err)
        launches = [argv for argv in deps.shell.runs if "run.sh" in " ".join(argv)]
        self.assertEqual(len(launches), macos_vm.LAUNCH_ATTEMPTS)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))
        self.assertIn(("DELETE", "/repos/Reilley64/rill/actions/runners/99"), deps.github.calls)

    def test_the_runner_log_is_copied_out_before_the_vm_is_deleted(self):
        deps = self.happy_deps()
        directory = tempfile.mkdtemp(prefix="rill-logs-")
        self.addCleanup(shutil.rmtree, directory, ignore_errors=True)
        deps.log_dir = directory
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runners?per_page=100&page=1",
                           body={"runners": []})
        code, _, _ = run_job(deps)
        self.assertEqual(code, 0)
        copied = [p for p in Path(directory).glob("*.runner.log")]
        self.assertEqual(len(copied), 1)

    def test_the_runner_log_is_copied_before_the_vm_is_stopped(self):
        deps = self.happy_deps()
        run_job(deps)
        commands = list(deps.shell.runs)
        cat = next(i for i, argv in enumerate(commands) if "cat" in argv)
        stop = next(i for i, argv in enumerate(commands) if "stop" in argv)
        self.assertLess(cat, stop)

    def test_a_run_that_never_launched_a_runner_copies_no_log(self):
        deps = self.happy_deps()
        deps.github.answer("POST", "/repos/Reilley64/rill/actions/runners/generate-jitconfig",
                           status=500, body=None)
        code, _, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertEqual([argv for argv in deps.shell.runs if "cat" in argv], [])

    def test_a_log_copy_that_interrupts_does_not_skip_cleanup(self):
        deps = self.happy_deps()
        original = deps.shell.run

        def interrupting(argv, input=None, timeout=None):
            if "cat" in argv:
                raise KeyboardInterrupt("signal in the copy")
            return original(argv, input=input, timeout=timeout)

        deps.shell.run = interrupting
        code, _, _ = run_job(deps)
        self.assertEqual(code, 0)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))

    def test_a_cleanup_step_that_interrupts_does_not_skip_the_rest(self):
        class InterruptingProcess(FakeProcess):
            def kill_group(self):
                raise KeyboardInterrupt("signal in cleanup")

        deps = self.happy_deps()
        deps.shell.start_returns = [InterruptingProcess()]
        code, _, _ = run_job(deps)
        self.assertEqual(code, 6)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))
        self.assertIn(("DELETE", "/repos/Reilley64/rill/actions/runners/99"), deps.github.calls)

    def test_a_runner_log_that_will_not_copy_changes_nothing(self):
        deps = self.happy_deps()
        directory = tempfile.mkdtemp(prefix="rill-logs-")
        self.addCleanup(shutil.rmtree, directory, ignore_errors=True)
        deps.log_dir = directory
        deps.shell.fail_run = lambda argv: "cat" in argv
        code, err, _ = run_job(deps)
        self.assertEqual(code, 0)
        self.assertIn("runner log", err)

    def test_a_sibling_that_finished_earlier_does_not_block_the_next_job(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        deps.github.answer("GET", self.RUN + "/jobs?per_page=100&page=1", body={"jobs": [
            {"id": 456, "name": "Test: Scaffold checks (macos-15)", "status": "completed",
             "conclusion": "success", "runner_id": 98, "labels": ["rill-vm-arm64"]},
            {"id": 457, "name": "Test: Native acceptance (macos-15)", "status": "queued",
             "labels": ["rill-vm-arm64"]}]})
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/jobs/456",
                           body={"id": 456, "status": "completed", "conclusion": "success", "runner_id": 98})
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/jobs/457",
                           body=Sequence([{"id": 457, "status": "queued", "labels": ["rill-vm-arm64"]},
                                          {"id": 457, "status": "completed", "conclusion": "success",
                                           "runner_id": 99}]))
        code, _, out = run_job(deps, job_id=457)
        self.assertEqual(code, 0)
        self.assertIn("457", out)

    def test_a_clone_that_never_finishes_still_cleans_up_the_vm(self):
        deps = self.happy_deps()
        deps.shell.fail_run = lambda argv: "clone" in argv
        code, _, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))


class CleanupGuaranteeTests(_ProvisionedDeps, unittest.TestCase):
    """Cleanup always runs: a failing step is reported, and nothing — an
    exception in the log copy, a second signal — skips the remaining steps."""

    RUNNER_DELETE = "/repos/Reilley64/rill/actions/runners/99"

    def read_only(self, path):
        os.chmod(path, 0o500)
        self.addCleanup(lambda: (os.chmod(path, 0o700), shutil.rmtree(path, ignore_errors=True)))

    def test_a_log_copy_that_raises_does_not_skip_cleanup(self):
        deps = self.happy_deps()
        locked = Path(tempfile.mkdtemp(prefix="rill-ro-logs-"))
        self.read_only(locked)
        deps.log_dir = str(locked)
        code, err, _ = run_job(deps)
        self.assertEqual(code, 0)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))
        self.assertIn("runner log", err)

    def test_a_run_from_an_unwritable_working_directory_still_completes(self):
        deps = self.happy_deps()
        locked = Path(tempfile.mkdtemp(prefix="rill-ro-cwd-"))
        self.read_only(locked)
        previous = os.getcwd()
        os.chdir(locked)
        self.addCleanup(os.chdir, previous)
        code, _, _ = run_job(deps)
        self.assertEqual(code, 0)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))

    def test_cleanup_stops_the_vm_then_deletes_it(self):
        deps = self.happy_deps()
        run_job(deps)
        commands = [argv for argv in deps.shell.runs]
        stop = next(i for i, argv in enumerate(commands) if "stop" in argv)
        delete = next(i for i, argv in enumerate(commands) if "delete" in argv)
        self.assertLess(stop, delete)

    def test_a_failed_tart_stop_is_reported_and_makes_the_run_fail(self):
        deps = self.happy_deps()
        deps.shell.fail_run = lambda argv: "stop" in argv
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("stop", err)

    def test_a_failed_tart_delete_is_reported_and_makes_the_run_fail(self):
        deps = self.happy_deps()
        deps.shell.fail_run = lambda argv: "delete" in argv
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("delete", err)

    def test_a_runner_deletion_answered_404_is_silent_success(self):
        deps = self.happy_deps()
        deps.github.answer("DELETE", self.RUNNER_DELETE, status=404, body=None)
        code, err, _ = run_job(deps)
        self.assertEqual(code, 0)
        self.assertNotIn("may still be registered", err)

    def test_a_busy_runner_refusal_is_reported_with_the_id_and_the_removal_command(self):
        deps = self.happy_deps()
        deps.github.answer("DELETE", self.RUNNER_DELETE, status=422, body=None)
        code, err, _ = run_job(deps)
        self.assertEqual(code, 6)
        self.assertIn("99", err)
        self.assertIn("busy", err)
        self.assertIn("wait for its job to end", err)
        self.assertIn("gh api repos/Reilley64/rill/actions/runners", err)
        self.assertIn("gh api -X DELETE repos/Reilley64/rill/actions/runners/99", err)
        deletes = [call for call in deps.github.calls if call == ("DELETE", self.RUNNER_DELETE)]
        self.assertEqual(len(deletes), 3)

    def test_a_deregistration_that_fails_makes_the_run_fail(self):
        deps = self.happy_deps()
        deps.github.answer("DELETE", self.RUNNER_DELETE, status=500, body=None)
        code, err, _ = run_job(deps)
        self.assertEqual(code, 6)
        self.assertIn("99", err)
        self.assertIn("gh api -X DELETE repos/Reilley64/rill/actions/runners/99", err)

    def test_a_deregistration_that_raises_is_reported_with_the_id_and_the_command(self):
        deps = self.happy_deps()
        original = deps.github.request

        def raising(method, path, body=None, token=None):
            if method == "DELETE":
                raise OSError("connection reset")
            return original(method, path, body=body, token=token)

        deps.github.request = raising
        code, err, _ = run_job(deps)
        self.assertEqual(code, 6)
        self.assertIn("99", err)
        self.assertIn("gh api -X DELETE repos/Reilley64/rill/actions/runners/99", err)


class ForkPolicyAndScanTests(_ProvisionedDeps, unittest.TestCase):
    """The scan covers every non-completed status, paginates, and excludes
    only the verified run; the repository's fork approval policy must be the
    strictest or the script refuses to start, and says so."""

    POLICY = "/repos/Reilley64/rill/actions/permissions/fork-pr-contributor-approval"

    def test_a_fork_approval_policy_that_is_not_the_strictest_refuses(self):
        deps = self.happy_deps()
        deps.github.answer("GET", self.POLICY, body={"approval_policy": "first_time_contributors"})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("first_time_contributors", err)
        self.assertIn("all_external_contributors", err)
        self.assertEqual(deps.shell.started, [])

    def test_an_unreadable_fork_approval_policy_refuses(self):
        deps = self.happy_deps()
        deps.github.answer("GET", self.POLICY, status=500, body=None)
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("500", err)
        self.assertEqual(deps.shell.started, [])

    def test_the_strictest_policy_is_accepted(self):
        deps = self.happy_deps()
        deps.github.answer("GET", self.POLICY, body={"approval_policy": "all_external_contributors"})
        code, _, _ = run_job(deps)
        self.assertEqual(code, 0)

    def test_a_foreign_run_in_a_status_beyond_queued_and_in_progress_refuses(self):
        deps = self.happy_deps()
        for state in ("pending", "requested", "waiting"):
            deps.github.answer(
                "GET", f"/repos/Reilley64/rill/actions/runs?status={state}&per_page=100&page=1",
                body={"workflow_runs": [{"id": 999, "head_repository": {"full_name": "someone/rill"}}]})
            deps.github.answer("GET", f"/repos/Reilley64/rill/actions/runs/999/jobs?per_page=100&page=1",
                               body={"jobs": [{"id": 1, "labels": ["rill-vm-arm64"]}]})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("someone/rill", err)
        self.assertEqual(deps.shell.started, [])

    def test_a_foreign_run_whose_jobs_span_pages_still_refuses(self):
        deps = self.happy_deps()
        foreign = {"workflow_runs": [{"id": 999, "head_repository": {"full_name": "someone/rill"}}]}
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs?status=queued&per_page=100&page=1",
                           body=foreign)
        first_page = {"jobs": [{"id": i, "labels": ["macos-15"]} for i in range(100)]}
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs/999/jobs?per_page=100&page=1",
                           body=first_page)
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs/999/jobs?per_page=100&page=2",
                           body={"jobs": [{"id": 9990, "labels": ["rill-vm-arm64"]}]})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("asks for the rill-vm-arm64 runner", err)

    def test_a_live_run_that_lists_no_jobs_refuses(self):
        deps = self.happy_deps()
        foreign = {"workflow_runs": [{"id": 999, "head_repository": {"full_name": "someone/rill"}}]}
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs?status=queued&per_page=100&page=1",
                           body=foreign)
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs/999/jobs?per_page=100&page=1",
                           body={"jobs": []})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("no jobs", err)

    def test_another_live_run_of_this_repository_asking_for_the_runner_refuses(self):
        deps = self.happy_deps()
        own = {"workflow_runs": [{"id": 998, "head_repository": {"full_name": "Reilley64/rill"}}]}
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs?status=queued&per_page=100&page=1",
                           body=own)
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs/998/jobs?per_page=100&page=1",
                           body={"jobs": [{"id": 2, "labels": ["rill-vm-arm64"]}]})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("rill-vm-arm64", err)

    def test_a_policy_that_weakened_after_boot_stops_before_minting(self):
        deps = self.happy_deps()
        deps.github.answer("GET", self.POLICY, body=Sequence([
            {"approval_policy": "all_external_contributors"},
            {"approval_policy": "first_time_contributors"}]))
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("first_time_contributors", err)
        self.assertNotIn(("POST", "/repos/Reilley64/rill/actions/runners/generate-jitconfig"),
                         deps.github.calls)

    def test_a_foreign_run_whose_jobs_cannot_be_read_refuses(self):
        deps = self.happy_deps()
        foreign = {"workflow_runs": [{"id": 999, "head_repository": {"full_name": "someone/rill"}}]}
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs?status=queued&per_page=100&page=1",
                           body=foreign)
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs/999/jobs?per_page=100&page=1",
                           status=500, body=None)
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("500", err)
        self.assertEqual(deps.shell.started, [])

    def test_the_verified_run_itself_is_not_scanned_against(self):
        deps = self.happy_deps()
        self_run = {"workflow_runs": [{"id": 123, "head_repository": {"full_name": "Reilley64/rill"}}]}
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs?status=queued&per_page=100&page=1",
                           body=self_run)
        code, _, _ = run_job(deps)
        self.assertEqual(code, 0)

    def test_a_foreign_run_under_each_single_scanned_status_refuses(self):
        # One status at a time, with literal names: dropping any single
        # status from the scan must turn its case red.
        for state in ("queued", "in_progress", "pending", "requested", "waiting"):
            with self.subTest(state=state):
                deps = self.happy_deps()
                foreign = {"workflow_runs": [{"id": 999, "head_repository": {"full_name": "someone/rill"}}]}
                deps.github.answer(
                    "GET", f"/repos/Reilley64/rill/actions/runs?status={state}&per_page=100&page=1",
                    body=foreign)
                deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs/999/jobs?per_page=100&page=1",
                                   body={"jobs": [{"id": 1, "labels": ["rill-vm-arm64"]}]})
                code, err, _ = run_job(deps)
                self.assertNotEqual(code, 0)
                self.assertIn("someone/rill", err)
                self.assertEqual(deps.shell.started, [])

    def test_a_policy_answer_without_an_approval_policy_refuses(self):
        for body in ({}, {"approval_policy": None}):
            with self.subTest(body=body):
                deps = self.happy_deps()
                deps.github.answer("GET", self.POLICY, body=body)
                code, err, _ = run_job(deps)
                self.assertNotEqual(code, 0)
                self.assertEqual(deps.shell.started, [])


class RunnerGoneTests(_ProvisionedDeps, unittest.TestCase):
    """A runner gone or offline with no job of the verified run taken, or
    one that took work of another run, ends the attempt at once instead of
    waiting out the deadline."""

    RUNNER = "/repos/Reilley64/rill/actions/runners/99"
    JOB = "/repos/Reilley64/rill/actions/jobs/456"

    def queued_deps(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        deps.github.answer("GET", self.JOB,
                           body={"id": 456, "status": "queued", "labels": ["rill-vm-arm64"]})
        return deps

    def test_an_online_runner_given_no_job_ends_at_the_idle_bound(self):
        # The reviewer's probe: the runner is online and idle and never takes
        # anything; past a stated bound the attempt ends instead of idling to
        # the deadline as an open receiver.
        deps = self.queued_deps()
        deps.github.answer("GET", self.RUNNER, body={"id": 99, "status": "online", "busy": False})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("took no job", err)
        self.assertGreaterEqual(deps.clock.t, 120)
        self.assertLess(deps.clock.t, 126)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))

    def test_a_job_cancelled_before_pickup_ends_the_attempt_at_once(self):
        deps = self.queued_deps()
        deps.github.answer("GET", self.JOB,
                           body={"id": 456, "name": "n", "runner_id": 0,
                                 "status": "completed", "conclusion": "cancelled"})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("cancelled", err)
        self.assertLess(deps.clock.t, 60)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))

    def test_a_sibling_still_queued_keeps_the_attempt_alive(self):
        # A job that concluded without a runner ends the attempt only when
        # every watched job is in that state; a queued sibling can still take
        # the runner.
        deps = self.happy_deps()
        deps.clock = FakeClock()
        deps.github.answer("GET", self.RUN + "/jobs?per_page=100&page=1", body={"jobs": [
            {"id": 456, "name": "scaffold", "status": "queued", "labels": ["rill-vm-arm64"]},
            {"id": 457, "name": "native", "status": "queued", "labels": ["rill-vm-arm64"]}]})
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/jobs/456",
                           body={"id": 456, "status": "completed", "conclusion": "cancelled", "runner_id": 0})
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/jobs/457",
                           body=Sequence([{"id": 457, "status": "queued", "labels": ["rill-vm-arm64"]},
                                          {"id": 457, "status": "in_progress", "runner_id": 99},
                                          {"id": 457, "status": "completed", "conclusion": "success",
                                           "runner_id": 99}]))
        deps.github.answer("GET", self.RUNNER, body={"id": 99, "status": "online", "busy": False})
        code, err, _ = run_job(deps, job_id=456)
        self.assertEqual(code, 0, err)

    def test_an_offline_runner_with_an_unanswered_read_keeps_watching(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        deps.github.answer("GET", self.RUNNER, body={"id": 99, "status": "offline", "busy": False})
        reads = {"n": 0}
        original = deps.github.request

        def unanswered_then_done(method, path, body=None, token=None):
            if path.endswith("/actions/jobs/456"):
                reads["n"] += 1
                if reads["n"] <= 8:
                    return (500, None)
            return original(method, path, body=body, token=token)

        deps.github.request = unanswered_then_done
        code, _, _ = run_job(deps)
        self.assertEqual(code, 0)

    def test_a_gone_runner_with_an_unanswered_job_read_keeps_watching(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        deps.github.answer("GET", self.RUNNER, status=404, body=None)
        reads = {"n": 0}
        original = deps.github.request

        def flaky(method, path, body=None, token=None):
            if path.endswith("/actions/jobs/456"):
                reads["n"] += 1
                if reads["n"] <= 2:
                    return (500, None)
            return original(method, path, body=body, token=token)

        deps.github.request = flaky
        code, _, _ = run_job(deps)
        self.assertEqual(code, 0)

    def test_a_gone_runner_whose_re_read_shows_the_job_running_keeps_watching(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        deps.github.answer("GET", self.RUNNER, status=404, body=None)
        deps.github.answer("GET", self.JOB, body=Sequence([
            {"id": 456, "status": "queued", "labels": ["rill-vm-arm64"]},
            {"id": 456, "status": "in_progress", "runner_id": 99},
            {"id": 456, "status": "completed", "conclusion": "success", "runner_id": 99}]))
        code, _, _ = run_job(deps)
        self.assertEqual(code, 0)

    def test_a_runner_record_that_is_gone_ends_the_attempt_at_once(self):
        deps = self.queued_deps()
        deps.github.answer("GET", self.RUNNER, status=404, body=None)
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("gone", err)
        self.assertLess(deps.clock.t, macos_vm.OVERALL_DEADLINE_S // 2)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))

    def test_a_runner_offline_after_being_online_ends_the_attempt(self):
        deps = self.queued_deps()
        deps.github.answer("GET", self.RUNNER,
                           body=Sequence([{"id": 99, "status": "online", "busy": False},
                                          {"id": 99, "status": "offline", "busy": False}]))
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("offline", err)
        self.assertLess(deps.clock.t, macos_vm.OVERALL_DEADLINE_S // 2)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))

    def test_a_runner_that_never_comes_online_ends_after_the_startup_grace(self):
        deps = self.queued_deps()
        deps.github.answer("GET", self.RUNNER, body={"id": 99, "status": "offline", "busy": False})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("never came online", err)
        self.assertGreaterEqual(deps.clock.t, macos_vm.RUNNER_STARTUP_GRACE_S)
        self.assertLess(deps.clock.t, macos_vm.OVERALL_DEADLINE_S)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))

    def test_a_busy_runner_holding_a_job_of_another_run_ends_the_attempt_at_once(self):
        deps = self.queued_deps()
        deps.github.answer("GET", self.RUNNER, body={"id": 99, "status": "online", "busy": True})
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs?status=in_progress&per_page=100&page=1",
                           body={"workflow_runs": [{"id": 999, "head_repository": {"full_name": "someone/rill"}}]})
        deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs/999/jobs?per_page=100&page=1",
                           body={"jobs": [{"id": 5, "status": "in_progress", "runner_id": 99}]})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("999", err)
        self.assertLess(deps.clock.t, macos_vm.BUSY_GRACE_S)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))

    def test_unattributed_busy_past_the_grace_deletes_the_vm(self):
        deps = self.queued_deps()
        deps.github.answer("GET", self.RUNNER, body={"id": 99, "status": "online", "busy": True})
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("busy", err)
        # The bound is part of the ruling: the attempt ends inside one poll
        # of 30 s, judged with literals so a changed bound goes red.
        self.assertGreaterEqual(deps.clock.t, 30)
        self.assertLess(deps.clock.t, 36)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))
        self.assertIn(("DELETE", "/repos/Reilley64/rill/actions/runners/99"), deps.github.calls)

    def test_a_runner_busy_while_github_goes_silent_ends_at_the_grace(self):
        # The reviewer's probe: the runner is busy with unattributed work and
        # then every read stops answering; the grace runs on the clock, so
        # the attempt ends at the grace and not at the deadline.
        deps = self.queued_deps()
        deps.github.answer("GET", self.RUNNER, body={"id": 99, "status": "online", "busy": True})
        original = deps.github.request

        def silent(method, path, body=None, token=None):
            if method == "GET" and deps.clock.t >= 15:
                return (macos_vm.NETWORK_FAILURE, None)
            return original(method, path, body=body, token=token)

        deps.github.request = silent
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("busy", err)
        self.assertGreaterEqual(deps.clock.t, 30)
        self.assertLess(deps.clock.t, 36)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))
        self.assertIn(("DELETE", "/repos/Reilley64/rill/actions/runners/99"), deps.github.calls)

    def test_github_answering_nothing_ends_the_attempt_and_deletes_the_vm(self):
        deps = self.queued_deps()
        original = deps.github.request

        def runner_silent(method, path, body=None, token=None):
            if method == "GET" and "/actions/runners/" in path:
                return (macos_vm.NETWORK_FAILURE, None)
            return original(method, path, body=body, token=token)

        deps.github.request = runner_silent
        code, err, _ = run_job(deps)
        self.assertNotEqual(code, 0)
        self.assertIn("answered nothing", err)
        self.assertGreaterEqual(deps.clock.t, 60)
        self.assertLess(deps.clock.t, 66)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))
        self.assertIn(("DELETE", "/repos/Reilley64/rill/actions/runners/99"), deps.github.calls)

    def test_the_silence_bound_is_measured_after_the_reads_that_block(self):
        # Every request takes 10 s and the runner read never answers, so
        # knowledge freezes at the watch start. The silence bound must fire
        # on a clock read after the blocking reads: three 25 s polls put it
        # at 60 s, while a clock taken before the job reads returns only
        # one poll later, at 85 s.
        deps = self.queued_deps()
        original = deps.github.request

        def slow(method, path, body=None, token=None):
            deps.clock.t += 10
            if method == "GET" and "/actions/runners/" in path:
                return (macos_vm.NETWORK_FAILURE, None)
            return original(method, path, body=body, token=token)

        deps.github.request = slow
        code, problem = macos_vm._watch_job(deps, [456], 99, 123, {"foreign": False})
        self.assertEqual(code, 5)
        self.assertIn("answered nothing", problem)
        self.assertLess(deps.clock.t, 68)

    def test_a_transient_github_failure_does_not_end_a_healthy_run(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        reads = {"n": 0}
        original = deps.github.request

        def flaky(method, path, body=None, token=None):
            if method == "GET" and "/actions/runners/" in path:
                reads["n"] += 1
                if reads["n"] <= 5:
                    return (macos_vm.NETWORK_FAILURE, None)
            return original(method, path, body=body, token=token)

        deps.github.request = flaky
        deps.github.answer("GET", self.JOB, body=Sequence(
            [{"id": 456, "status": "queued", "labels": ["rill-vm-arm64"]}] * 6 +
            [{"id": 456, "status": "in_progress", "runner_id": 99},
             {"id": 456, "status": "completed", "conclusion": "success", "runner_id": 99}]))
        code, _, _ = run_job(deps)
        self.assertEqual(code, 0)

    def test_brief_job_read_failures_around_a_late_pickup_do_not_kill_the_run(self):
        # busy_since must clear when our job is seen on our runner: two brief
        # job-read failures long after the pickup must not fire the grace.
        deps = self.queued_deps()
        deps.github.answer("GET", self.RUNNER, body={"id": 99, "status": "online", "busy": True})
        original = deps.github.request
        jobs = {"id": 456, "name": "n", "labels": ["rill-vm-arm64"]}

        def timed(method, path, body=None, token=None):
            if path.endswith("/actions/jobs/456"):
                t = deps.clock.t
                if t < 15:
                    return (200, dict(jobs, status="queued"))
                if t < 40:
                    return (200, dict(jobs, status="in_progress", runner_id=99))
                if t < 50:
                    return (macos_vm.NETWORK_FAILURE, None)
                return (200, dict(jobs, status="completed", conclusion="success", runner_id=99))
            return original(method, path, body=body, token=token)

        deps.github.request = timed
        code, err, _ = run_job(deps)
        self.assertEqual(code, 0, err)

    def test_the_attribution_scan_stops_at_its_deadline(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        original = deps.github.request

        def slow(method, path, body=None, token=None):
            deps.clock.t += 25
            return original(method, path, body=body, token=token)

        deps.github.request = slow
        found = macos_vm._find_foreign_job_of_runner(deps, 99, 123, until=30)
        self.assertIsNone(found)
        self.assertLess(deps.clock.t, 30 + 50)

    def test_github_requests_use_the_short_named_timeout(self):
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "token"
            path.write_text("SECRET")
            os.chmod(path, 0o600)
            github = macos_vm.RealGithub(str(path))
            captured = {}

            def fake_urlopen(request, timeout=None):
                captured["timeout"] = timeout
                raise macos_vm.urllib.error.URLError("down")

            with patch.object(macos_vm.urllib.request, "urlopen", fake_urlopen):
                status, body = github.request("GET", "/repos/Reilley64/rill")
        self.assertEqual(status, macos_vm.NETWORK_FAILURE)
        self.assertEqual(captured["timeout"], macos_vm.REQUEST_TIMEOUT_S)


class SignalHandlingTests(unittest.TestCase):
    """The real handlers, in a child process that receives real signals: the
    first ends the attempt, later ones during cleanup are only recorded."""

    CHILD = """
import os, signal, sys, tempfile, shutil
from pathlib import Path
sys.path.insert(0, sys.argv[1])
import macos_vm
from test_macos_vm import Deps, FakeClock, FakeGithub, FakeShell
signal.alarm(60)

RUN = "/repos/Reilley64/rill/actions/runs/123"
MINT = "/repos/Reilley64/rill/actions/runners/generate-jitconfig"
JOB = "/repos/Reilley64/rill/actions/jobs/456"

tmp = Path(tempfile.mkdtemp(prefix="rill-signal-"))
try:
    token = tmp / "token"
    token.write_text("SECRET")
    os.chmod(token, 0o600)

    class Github(FakeGithub):
        def request(self, method, path, body=None, token=None):
            if path.startswith("/repos/Reilley64/rill/actions/runs?status="):
                self.calls.append((method, path))
                return (200, {"workflow_runs": []})
            if method == "DELETE":
                print("deregistered", flush=True)
            return super().request(method, path, body=body, token=token)

    class Shell(FakeShell):
        def run(self, argv, input=None, timeout=None):
            result = super().run(argv, input=input, timeout=timeout)
            if "delete" in argv:
                print("deleting", flush=True)
                sys.stdin.readline()
            return result

    deps = Deps(github=Github(), shell=Shell(), clock=FakeClock(),
                credential=str(token), lock=str(tmp / "lock"), log_dir=str(tmp))
    deps.github.answer("GET", RUN, body={
        "status": "queued", "event": "pull_request", "path": ".github/workflows/macos.yml",
        "head_repository": {"full_name": "Reilley64/rill"}, "pull_requests": [{"number": 7}]})
    deps.github.answer("GET", RUN + "/jobs?per_page=100&page=1", body={"jobs": [
        {"id": 456, "name": "Test: Scaffold checks (macos-15)", "status": "queued",
         "labels": ["rill-vm-arm64"]}]})
    deps.github.answer("GET", "/repos/Reilley64/rill/issues/7/labels", body=[{"name": "ci:macos-local"}])
    deps.github.answer("POST", MINT, status=201, body={"runner": {"id": 99},
                                                       "encoded_jit_config": "BLOB"})
    mode = sys.argv[2] if len(sys.argv) > 2 else "interrupt"
    if mode == "interrupt":
        deps.github.answer("GET", JOB, body={"id": 456, "status": "in_progress", "runner_id": 99})
    else:
        deps.github.answer("GET", JOB, body={"id": 456, "status": "completed", "conclusion": "success",
                                             "runner_id": 99})
    deps.github.answer("GET", "/repos/Reilley64/rill/actions/permissions/fork-pr-contributor-approval",
                       body={"approval_policy": "all_external_contributors"})

    if mode == "interrupt":
        polls = {"n": 0}

        def load1():
            polls["n"] += 1
            if polls["n"] == 2:
                print("watching", flush=True)
                sys.stdin.readline()
            return 3.0

        deps.host.load1 = load1
    macos_vm._install_signal_handlers()
    code = None
    try:
        code = macos_vm.run_arm64_job(123, 456, deps)
    except KeyboardInterrupt:
        print("interrupted", flush=True)
    if mode == "clean":
        print(f"result {code}", flush=True)
    print("cleanup-complete", flush=True)
finally:
    shutil.rmtree(tmp, ignore_errors=True)
"""

    def test_signals_during_and_after_the_attempt_never_skip_cleanup(self):
        import subprocess
        import time
        with tempfile.TemporaryDirectory() as directory:
            script = Path(directory) / "child.py"
            script.write_text(self.CHILD)
            child = subprocess.Popen([sys.executable, "-B", str(script), str(Path(__file__).parent)],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
            try:
                self.assertEqual(child.stdout.readline().strip(), "watching")
                os.kill(child.pid, signal.SIGTERM)
                self.assertEqual(child.stdout.readline().strip(), "deleting")
                os.kill(child.pid, signal.SIGTERM)
                os.kill(child.pid, signal.SIGHUP)
                os.kill(child.pid, signal.SIGINT)
                child.stdin.write("\n")
                child.stdin.flush()
                out = child.stdout.read()
                child.wait(timeout=30)
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait(timeout=10)
        self.assertEqual(child.returncode, 0)
        order = ["watching", "deleting"] + [line for line in out.splitlines() if line.strip()]
        self.assertEqual(order, ["watching", "deleting", "deregistered", "interrupted", "cleanup-complete"],
                         out)

    def test_a_single_signal_during_cleanup_does_not_change_the_result(self):
        import subprocess
        with tempfile.TemporaryDirectory() as directory:
            script = Path(directory) / "child.py"
            script.write_text(self.CHILD)
            child = subprocess.Popen([sys.executable, "-B", str(script), str(Path(__file__).parent), "clean"],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
            try:
                while True:
                    line = child.stdout.readline()
                    if not line:
                        self.fail("child died before the cleanup reached its delete step")
                    if line.strip() == "deleting":
                        break
                os.kill(child.pid, signal.SIGTERM)
                child.stdin.write("\n")
                child.stdin.flush()
                out = child.stdout.read()
                child.wait(timeout=30)
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait(timeout=10)
        self.assertEqual(child.returncode, 0)
        self.assertEqual([line for line in out.splitlines() if line.strip()],
                         ["deregistered", "result 0", "cleanup-complete"], out)

    def test_main_installs_the_latching_handlers_for_all_three_signals(self):
        # Python's default SIGINT already raises KeyboardInterrupt, so one
        # signal proves nothing: the installed handlers must be compared.
        import signal as sig_module
        from unittest.mock import patch
        watched = (sig_module.SIGINT, sig_module.SIGTERM, sig_module.SIGHUP)
        before = {sig: sig_module.getsignal(sig) for sig in watched}

        def restore():
            for sig, handler in before.items():
                sig_module.signal(sig, handler)

        self.addCleanup(restore)
        deps = Deps(host=FakeHost(load1=macos_vm.START_MAX_LOAD1 + 5))
        with patch.object(macos_vm, "RealHost", lambda: deps.host), \
             patch.object(macos_vm, "RealGithub", lambda path: deps.github), \
             patch.object(macos_vm, "RealShell", lambda: deps.shell):
            code = macos_vm.main(["--run", "123", "--job", "456",
                                  "--credential", deps.credential, "--lock", deps.lock])
        self.assertNotEqual(code, 0)
        for sig in watched:
            self.assertEqual(sig_module.getsignal(sig), macos_vm._INTERRUPTS.handler)


class GuestLaunchTests(_ProvisionedDeps, unittest.TestCase):
    """The launch snippet itself, under /bin/sh: its exit status says
    whether a runner process started, and a retry never starts a second one."""

    def patch_constant(self, name, value):
        original = getattr(macos_vm, name)
        setattr(macos_vm, name, str(value))
        self.addCleanup(setattr, macos_vm, name, original)

    def guest_dirs(self):
        directory = Path(tempfile.mkdtemp(prefix="rill-guest-"))
        self.addCleanup(shutil.rmtree, directory, ignore_errors=True)
        runner = directory / "runner"
        runner.mkdir()
        self.patch_constant("RUNNER_HOME", runner)
        self.patch_constant("LAUNCH_STATE_GUEST", directory / "state")
        self.patch_constant("RUNNER_LOG_GUEST", directory / "runner.log")
        return runner

    def run_snippet(self, stdin):
        import subprocess
        command = macos_vm._launch_command("vm")
        return subprocess.run(command[4:], input=stdin, capture_output=True, text=True, timeout=30)

    def counting_runner(self, runner, body="sleep 3"):
        counter = runner.parent / "count"
        stub = runner / "run.sh"
        stub.write_text(f'#!/bin/sh\necho x >> {counter}\n{body}\n')
        stub.chmod(0o755)
        return counter

    def test_the_snippet_reports_failure_when_the_runner_directory_is_missing(self):
        directory = Path(tempfile.mkdtemp(prefix="rill-guest-"))
        self.addCleanup(shutil.rmtree, directory, ignore_errors=True)
        self.patch_constant("RUNNER_HOME", directory / "absent")
        self.patch_constant("LAUNCH_STATE_GUEST", directory / "state")
        self.patch_constant("RUNNER_LOG_GUEST", directory / "runner.log")
        result = self.run_snippet("BLOBVAL\n")
        self.assertNotEqual(result.returncode, 0)

    def test_the_snippet_refuses_an_empty_config(self):
        self.guest_dirs()
        for stdin in ("", "\n"):
            result = self.run_snippet(stdin)
            self.assertNotEqual(result.returncode, 0, repr(stdin))

    def test_the_snippet_reports_failure_when_the_runner_does_not_stay_up(self):
        runner = self.guest_dirs()
        counter = self.counting_runner(runner, body="exit 0")
        result = self.run_snippet("BLOBVAL\n")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(counter.read_text().count("x"), 1)

    def test_the_snippet_returns_promptly_while_the_runner_is_still_running(self):
        import time
        runner = self.guest_dirs()
        self.counting_runner(runner, body="sleep 10")
        begin = time.monotonic()
        result = self.run_snippet("BLOBVAL\n")
        elapsed = time.monotonic() - begin
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertLess(elapsed, 8, "the snippet waited on the runner's streams")

    def test_a_claim_without_a_pid_never_spawns(self):
        runner = self.guest_dirs()
        counter = self.counting_runner(runner)
        state = Path(macos_vm.LAUNCH_STATE_GUEST)
        state.mkdir(parents=True, exist_ok=True)
        (state / "claim").mkdir()
        result = self.run_snippet("BLOBVAL\n")
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(counter.exists(), "a claim with no pid must not spawn")

    def test_the_snippet_never_starts_a_runner_that_exited(self):
        import time
        runner = self.guest_dirs()
        counter = self.counting_runner(runner, body="sleep 3")
        first = self.run_snippet("BLOBVAL\n")
        self.assertEqual(first.returncode, 0, first.stderr)
        time.sleep(4)
        second = self.run_snippet("BLOBVAL\n")
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertEqual(counter.read_text().count("x"), 1)

    def test_the_snippet_starts_the_runner_once_across_repeated_execs(self):
        runner = self.guest_dirs()
        counter = self.counting_runner(runner)
        first = self.run_snippet("BLOBVAL\n")
        second = self.run_snippet("BLOBVAL\n")
        self.assertEqual(first.returncode, 0, first.stderr)
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertEqual(counter.read_text().count("x"), 1)

    def test_the_snippet_relaunches_when_the_recorded_pid_is_dead(self):
        runner = self.guest_dirs()
        counter = self.counting_runner(runner)
        state = Path(macos_vm.LAUNCH_STATE_GUEST)
        state.mkdir(parents=True, exist_ok=True)
        (state / "pid").write_text("999999\n")
        result = self.run_snippet("BLOBVAL\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(counter.read_text().count("x"), 1)

    def test_the_snippet_relaunches_when_a_dead_pid_holds_a_claim(self):
        import subprocess
        runner = self.guest_dirs()
        counter = self.counting_runner(runner)
        dead = subprocess.Popen(["/bin/sleep", "0.1"])
        dead.wait()  # a reaped pid: certainly dead, and not an invented number
        state = Path(macos_vm.LAUNCH_STATE_GUEST)
        state.mkdir(parents=True, exist_ok=True)
        (state / "pid").write_text(f"{dead.pid}\n")
        (state / "claim").mkdir()
        result = self.run_snippet("BLOBVAL\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(counter.read_text().count("x"), 1)

    def test_the_snippet_does_not_relaunch_when_the_recorded_pid_is_alive(self):
        runner = self.guest_dirs()
        counter = self.counting_runner(runner, body="sleep 3")
        first = self.run_snippet("BLOBVAL\n")
        self.assertEqual(first.returncode, 0, first.stderr)
        second = self.run_snippet("BLOBVAL\n")
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertEqual(counter.read_text().count("x"), 1)

    def test_a_launch_that_fails_then_succeeds_retries_and_completes(self):
        deps = self.happy_deps()
        deps.clock = FakeClock()
        attempts = {"n": 0}
        original_run = deps.shell.run

        def flaky(argv, input=None, timeout=None):
            result = original_run(argv, input=input, timeout=timeout)
            if "run.sh" in " ".join(argv):
                attempts["n"] += 1
                if attempts["n"] <= 2:
                    return macos_vm.CommandResult(1, "", "guest-side failure")
            return result

        deps.shell.run = flaky
        code, _, _ = run_job(deps)
        self.assertEqual(code, 0)
        self.assertEqual(attempts["n"], 3)


class RaisingStream:
    """A stream that is gone: every write and flush raises, and there is no
    fileno to mute — the reviewer's p3 shape."""

    def write(self, text):
        raise OSError(5, "Input/output error")

    def flush(self):
        raise OSError(5, "Input/output error")


class DeadStreamTests(unittest.TestCase):
    """N1: a report that cannot be written — stderr or stdout really closed,
    as when the terminal is gone or tee died with Ctrl-C — never skips a
    cleanup step and never changes the exit status. The reviewer's probes,
    as child processes with closed pipes."""

    CHILD = """
import os, sys, tempfile, shutil
from pathlib import Path
sys.path.insert(0, sys.argv[1])
import macos_vm
from test_macos_vm import Deps, FakeClock, FakeGithub, FakeShell

report = Path(sys.argv[2])
mode = sys.argv[3]

tmp = Path(tempfile.mkdtemp(prefix="rill-n1-"))
try:
    token = tmp / "token"
    token.write_text("SECRET")
    os.chmod(token, 0o600)
    calls = []

    class Shell(FakeShell):
        def run(self, argv, input=None, timeout=None):
            calls.append(argv[1] if len(argv) > 1 else "")
            joined = " ".join(argv)
            if mode in ("logcopy", "launch") and "cat" in argv:
                return macos_vm.CommandResult(1, "", "agent channel degraded")
            if mode == "launch" and "run.sh" in joined:
                raise KeyboardInterrupt("signal 1")
            if mode == "stop" and "stop" in argv:
                return macos_vm.CommandResult(1, "", "VM is running")
            return super().run(argv, input=input, timeout=timeout)

    deps = Deps(shell=Shell(), clock=FakeClock(), credential=str(token),
                lock=str(tmp / "lock"), log_dir=str(tmp))
    deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs/123", body={
        "status": "queued", "event": "pull_request", "path": ".github/workflows/macos.yml",
        "head_repository": {"full_name": "Reilley64/rill"}, "pull_requests": [{"number": 7}]})
    deps.github.answer("GET", "/repos/Reilley64/rill/actions/runs/123/jobs?per_page=100&page=1",
                       body={"jobs": [{"id": 456, "name": "Test: Scaffold checks (macos-15)",
                                       "status": "queued", "labels": ["rill-vm-arm64"]}]})
    deps.github.answer("GET", "/repos/Reilley64/rill/issues/7/labels", body=[{"name": "ci:macos-local"}])
    for state in macos_vm.SCAN_STATUSES:
        deps.github.answer("GET", f"/repos/Reilley64/rill/actions/runs?status={state}&per_page=100&page=1",
                           body={"workflow_runs": []})
    deps.github.answer("GET", "/repos/Reilley64/rill/actions/permissions/fork-pr-contributor-approval",
                       body={"approval_policy": "all_external_contributors"})
    deps.github.answer("POST", "/repos/Reilley64/rill/actions/runners/generate-jitconfig", status=201,
                       body={"runner": {"id": 99}, "encoded_jit_config": "BLOB"})
    deps.github.answer("GET", "/repos/Reilley64/rill/actions/jobs/456",
                       body={"id": 456, "name": "Test: Scaffold checks (macos-15)",
                             "status": "completed", "conclusion": "success", "runner_id": 99})
    code = None
    raised = None
    try:
        code = macos_vm.run_arm64_job(123, 456, deps)
    except BaseException as error:
        raised = type(error).__name__
    report.write_text("code=%s raised=%s calls=%s deleted=%s deregistered=%s killed=%s" % (
        code, raised, sorted(set(calls)),
        any("delete" in argv for argv in deps.shell.runs),
        ("DELETE", "/repos/Reilley64/rill/actions/runners/99") in deps.github.calls,
        any(process.killed for process in deps.shell.processes)))
finally:
    shutil.rmtree(tmp, ignore_errors=True)
"""

    def run_child(self, mode, dead_stdout=False):
        import subprocess
        err_read, err_write = os.pipe()
        os.close(err_read)  # the read end is gone before the child writes a word
        out_read = out_write = None
        if dead_stdout:
            out_read, out_write = os.pipe()
            os.close(out_read)
        with tempfile.TemporaryDirectory() as directory:
            script = Path(directory) / "child.py"
            script.write_text(self.CHILD)
            report = Path(directory) / "report"
            child = subprocess.Popen(
                [sys.executable, "-B", str(script), str(Path(__file__).parent), str(report), mode],
                stdout=out_write if dead_stdout else subprocess.PIPE,
                stderr=err_write, stdin=subprocess.DEVNULL)
            os.close(err_write)
            if out_write is not None:
                os.close(out_write)
            try:
                child.communicate(timeout=120)
                status = child.wait(timeout=30)
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait(timeout=10)
            self.assertEqual(status, 0, "the child process itself must not die on the closed pipes")
            self.assertTrue(report.exists(), "the child never wrote its report")
            return report.read_text()

    def assert_full_cleanup(self, report):
        self.assertIn("deleted=True", report)
        self.assertIn("deregistered=True", report)
        self.assertIn("killed=True", report)
        self.assertRegex(report, r"calls=\[[^\]]*'stop'")

    def test_a_closed_stderr_with_a_failing_log_copy_still_cleans_up_everything(self):
        # The reviewer's probe: a real closed pipe on stderr, the job
        # succeeded, and the documented agent-channel fault fails the copy.
        report = self.run_child("logcopy")
        self.assertIn("code=0", report)
        self.assert_full_cleanup(report)

    def test_an_interrupt_during_launch_with_a_failing_log_copy_still_cleans_up(self):
        report = self.run_child("launch")
        self.assertIn("raised=KeyboardInterrupt", report)
        self.assert_full_cleanup(report)

    def test_a_failing_tart_stop_with_a_closed_stderr_keeps_the_right_status(self):
        report = self.run_child("stop")
        self.assertIn("code=6", report)
        self.assertRegex(report, r"calls=\[[^\]]*'delete'")
        self.assertIn("deregistered=True", report)

    def test_closed_stdout_and_stderr_together_leave_the_status_intact(self):
        report = self.run_child("logcopy", dead_stdout=True)
        self.assertIn("code=0", report)
        self.assert_full_cleanup(report)


class DeadStreamInProcessTests(_ProvisionedDeps, unittest.TestCase):
    """The reviewer's p3 shape in-process: a stderr whose every write and
    flush raises OSError(5) and that has no fileno to mute."""

    def test_a_stderr_that_raises_on_write_never_skips_cleanup(self):
        deps = self.happy_deps()
        deps.shell.fail_run = lambda argv: "cat" in argv
        previous = sys.stderr
        sys.stderr = RaisingStream()
        try:
            code = macos_vm.run_arm64_job(123, 456, deps)
        finally:
            sys.stderr = previous
        self.assertEqual(code, 0)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))

    def test_an_interrupt_during_launch_with_a_raising_stderr_still_cleans_up(self):
        deps = self.happy_deps()
        original = deps.shell.run

        def launching(argv, input=None, timeout=None):
            if "run.sh" in " ".join(argv):
                raise KeyboardInterrupt("signal 1")
            if "cat" in argv:
                return macos_vm.CommandResult(1, "", "agent gone")
            return original(argv, input=input, timeout=timeout)

        deps.shell.run = launching
        previous = sys.stderr
        sys.stderr = RaisingStream()
        try:
            with self.assertRaises(KeyboardInterrupt):
                macos_vm.run_arm64_job(123, 456, deps)
        finally:
            sys.stderr = previous
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))
        self.assertIn(("DELETE", "/repos/Reilley64/rill/actions/runners/99"), deps.github.calls)

    def test_a_failing_tart_stop_with_a_raising_stderr_keeps_the_right_status(self):
        deps = self.happy_deps()
        deps.shell.fail_run = lambda argv: "stop" in argv
        previous = sys.stderr
        sys.stderr = RaisingStream()
        try:
            code = macos_vm.run_arm64_job(123, 456, deps)
        finally:
            sys.stderr = previous
        self.assertEqual(code, 6)
        self.assertTrue(any("delete" in argv for argv in deps.shell.runs))


class RealProcessTests(unittest.TestCase):
    def test_killing_a_live_subprocess_group_works(self):
        import subprocess
        import time
        popen = subprocess.Popen(["/bin/sh", "-c", "sleep 30"], start_new_session=True)
        process = macos_vm.RealProcess(popen)
        process.kill_group()
        self.assertTrue(process.killed)
        self.assertIsNotNone(popen.poll())

    def test_killing_an_already_finished_subprocess_does_not_kill_anyone(self):
        import subprocess
        popen = subprocess.Popen(["/bin/sh", "-c", "exit 0"], start_new_session=True)
        popen.wait()
        process = macos_vm.RealProcess(popen)
        process.kill_group()
        self.assertTrue(process.killed)

    def test_a_permission_error_from_killpg_is_swallowed(self):
        import subprocess
        from unittest.mock import patch
        popen = subprocess.Popen(["/bin/sh", "-c", "sleep 30"], start_new_session=True)
        process = macos_vm.RealProcess(popen)
        try:
            with patch.object(macos_vm.os, "killpg", side_effect=PermissionError):
                process.kill_group()
        finally:
            popen.kill()
            popen.wait()

    def test_the_real_shell_passes_input_through(self):
        result = macos_vm.RealShell().run(["/bin/cat"], input="BLOBVAL\n", timeout=10)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "BLOBVAL\n")

    def test_a_started_command_owns_its_own_process_group(self):
        process = macos_vm.RealShell().start(["/bin/sh", "-c", "sleep 5"])
        try:
            self.assertEqual(os.getpgid(process.pid), process.pid)
        finally:
            process.kill_group()
            process.wait(timeout=10)

    def test_the_runner_command_carries_an_sbin_aware_path(self):
        command = macos_vm._launch_command("vm")
        self.assertIn("/sbin", command[-1])
        self.assertIn("/usr/sbin", command[-1])

    def test_a_run_command_owns_its_own_session(self):
        # Without its own session a terminal Ctrl-C reaches the tart
        # commands RealShell.run starts.
        result = macos_vm.RealShell().run(
            [sys.executable, "-c", "import os, sys; sys.exit(0 if os.getsid(0) == os.getpid() else 1)"],
            timeout=30)
        self.assertEqual(result.returncode, 0)

    def test_kill_group_escalates_to_sigkill_when_term_is_ignored(self):
        import subprocess
        import time
        with tempfile.TemporaryDirectory() as directory:
            pidfile = Path(directory) / "pid"
            popen = subprocess.Popen(
                ["/bin/sh", "-c", f'trap "" TERM; echo $$ > {pidfile}; while :; do sleep 0.2; done'],
                start_new_session=True)
            deadline = time.monotonic() + 10
            while not pidfile.exists() and time.monotonic() < deadline:
                time.sleep(0.1)
            self.assertTrue(pidfile.exists(), "the child never installed its TERM trap")
            process = macos_vm.RealProcess(popen)
            original = macos_vm.KILL_WAIT_S
            macos_vm.KILL_WAIT_S = 1
            self.addCleanup(setattr, macos_vm, "KILL_WAIT_S", original)
            try:
                process.kill_group()
                self.assertIsNotNone(popen.poll(), "the TERM-proof process survived the KILL escalation")
            finally:
                if popen.poll() is None:
                    popen.kill()
                    popen.wait()


class HostSamplingTests(unittest.TestCase):
    def test_the_memory_pressure_output_yields_the_free_percentage(self):
        sample = ("Pageouts: 28222\n\nSystem-wide memory free percentage: 70%\n")
        self.assertEqual(macos_vm.memory_free_pct_from(sample), 70)

    def test_a_sample_without_the_percentage_is_refused(self):
        with self.assertRaises(macos_vm.SamplingError):
            macos_vm.memory_free_pct_from("nothing here")


class GithubAdapterTests(unittest.TestCase):
    """The adapter never lets an error escape: every failure comes back as
    the network-failure status the watch loop and the scan understand."""

    def github_with(self, urlopen):
        from unittest.mock import patch
        directory = tempfile.mkdtemp(prefix="rill-gh-")
        self.addCleanup(shutil.rmtree, directory, ignore_errors=True)
        path = Path(directory) / "token"
        path.write_text("SECRET")
        os.chmod(path, 0o600)
        github = macos_vm.RealGithub(str(path))
        return patch.object(macos_vm.urllib.request, "urlopen", urlopen), github

    def test_a_truncated_response_is_a_network_failure(self):
        import http.client

        def truncated(request, timeout=None):
            raise http.client.IncompleteRead(b"partial")

        patcher, github = self.github_with(truncated)
        with patcher:
            self.assertEqual(github.request("GET", "/repos/Reilley64/rill"),
                             (macos_vm.NETWORK_FAILURE, None))

    def test_an_invalid_json_body_is_a_network_failure(self):
        def garbage(request, timeout=None):
            payload = io.BytesIO(b"not json")

            class Context(io.BytesIO):
                status = 200

                def __enter__(self):
                    return self

                def __exit__(self, *exc):
                    return False

            return Context(payload.getvalue())

        patcher, github = self.github_with(garbage)
        with patcher:
            self.assertEqual(github.request("GET", "/repos/Reilley64/rill"),
                             (macos_vm.NETWORK_FAILURE, None))


class ProductionPathTests(_ProvisionedDeps, unittest.TestCase):
    """main()'s own wiring: the log directory expands under the real HOME,
    so nothing is written into the working directory or into the repository."""

    def test_the_log_directory_is_expanded_under_home_and_absolutised(self):
        import types
        home = Path(tempfile.mkdtemp(prefix="rill-home2-"))
        self.addCleanup(shutil.rmtree, home, ignore_errors=True)
        previous = os.environ.get("HOME")
        os.environ["HOME"] = str(home)

        def restore():
            if previous is None:
                os.environ.pop("HOME", None)
            else:
                os.environ["HOME"] = previous

        self.addCleanup(restore)
        expanded = macos_vm._log_dir(types.SimpleNamespace(log_dir="~/rill-logs"))
        self.assertEqual(expanded, (home / "rill-logs").resolve())
        relative = macos_vm._log_dir(types.SimpleNamespace(log_dir="rel-logs"))
        self.assertTrue(relative.is_absolute())

    def test_main_expands_the_log_directory_under_home(self):
        from unittest.mock import patch
        home = Path(tempfile.mkdtemp(prefix="rill-home-"))
        self.addCleanup(shutil.rmtree, home, ignore_errors=True)
        cwd = Path(tempfile.mkdtemp(prefix="rill-cwd-"))
        self.addCleanup(shutil.rmtree, cwd, ignore_errors=True)
        deps = self.happy_deps()
        previous_home = os.environ.get("HOME")
        previous_cwd = os.getcwd()
        os.environ["HOME"] = str(home)
        os.chdir(cwd)
        try:
            with patch.object(macos_vm, "RealHost", lambda: deps.host), \
                 patch.object(macos_vm, "RealGithub", lambda path: deps.github), \
                 patch.object(macos_vm, "RealShell", lambda: deps.shell):
                code = macos_vm.main(["--run", "123", "--job", "456",
                                      "--credential", deps.credential, "--lock", deps.lock])
        finally:
            os.chdir(previous_cwd)
            if previous_home is None:
                os.environ.pop("HOME", None)
            else:
                os.environ["HOME"] = previous_home
        self.assertEqual(code, 0)
        logs = list((home / ".cache" / "rill-macos-vm-fallback").glob("*.runner.log"))
        self.assertEqual(len(logs), 1, f"expected the runner log under {home}")
        self.assertEqual(list(cwd.iterdir()), [], "the working directory must stay empty")


if __name__ == "__main__":
    unittest.main()
