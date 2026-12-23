"""Manual macOS VM fallback for the arm64 CI jobs (ri-qlh.170).

Runs one queued arm64 job of `.github/workflows/macos.yml` in a throwaway
macOS VM on the owner's Mac, after a hosted runner failed to acquire it. The
owner applies the `ci:macos-local` label to a pull request and starts this
script with the run and job IDs; a just-in-time runner takes the single job,
and the VM is deleted afterwards whatever the outcome.

The boundaries are injected for tests: `deps.github` is the GitHub API,
`deps.host` samples the machine and `deps.shell` runs the tart command line.
The credential is read from a host path named below, never from the
repository, never passed into the guest and never printed.
"""
import argparse
import fcntl
import http.client
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import time
import types
import urllib.error
import urllib.request
import uuid

REPO = "Reilley64/rill"
WORKFLOW_PATH = ".github/workflows/macos.yml"
LOCAL_LABEL = "ci:macos-local"
RUNNER_LABEL = "rill-vm-arm64"

# Named host paths, outside the repository. The owner creates the credential
# file; no agent does.
CREDENTIAL_PATH = "~/.config/rill/macos-vm-fallback.token"
LOCK_PATH = "~/.config/rill/macos-vm-fallback.lock"
LOG_DIR = "~/.cache/rill-macos-vm-fallback"

# Host limits, from the ci-6lqa4 prototype brief.
START_MAX_LOAD1 = 6.0
START_MIN_MEM_FREE_PCT = 25
RUN_MAX_LOAD1 = 12.0
MIN_DISK_FREE_GB = 37.0

BOOT_WAIT_S = 300
AGENT_WAIT_S = 300
JOB_TIMEOUT_MINUTES = 30
OVERALL_DEADLINE_S = JOB_TIMEOUT_MINUTES * 60 + AGENT_WAIT_S + 600
# GitHub can mark a runner busy before the job shows its runner_id; only a
# mismatch that persists this long means the runner took foreign work.
BUSY_GRACE_S = 30
# A JIT runner is offline until the guest connects; past this bound with no
# job of the run taken, the attempt ends instead of waiting out the deadline.
RUNNER_STARTUP_GRACE_S = 120
# Every run status that is not completed can hold, or later produce, a job.
SCAN_STATUSES = ("queued", "in_progress", "pending", "requested", "waiting")
# The strictest fork approval policy: a fork's workflow needs an approval.
FORK_APPROVAL_STRICTEST = "all_external_contributors"
# The launch is one short exec; the channel is allowed to be flaky between tries.
LAUNCH_ATTEMPTS = 5
LAUNCH_TIMEOUT_S = 30
LAUNCH_RETRY_S = 5
RUNNER_LOG_GUEST = "/tmp/rill-runner.log"
# The guest-side state that makes a retry idempotent: the runner's pid and a
# started marker, so a second exec never starts a second runner.
LAUNCH_STATE_GUEST = "/tmp/rill-runner-launch"

# The base VM the fallback clones per job; built once from Apple's restore
# file by the documented command in docs/agents/development.md.
BASE_IMAGE = "rill-macos-base"
TART_BIN = "~/.cache/rill-macos-vm-fallback/tart.app/Contents/MacOS/tart"
RUNNER_HOME = "/Users/admin/actions-runner"
# The generate-jitconfig endpoint requires the runner group; 1 is the default
# group in GitHub's own example. A 422 here means the group is wrong for this
# repository, and the owner must name it.
RUNNER_GROUP_ID = 1


class CommandResult:
    def __init__(self, returncode, stdout, stderr):
        self.returncode = returncode
        self.stdout = stdout
        self.stderr = stderr


def _check_host(deps):
    host = deps.host
    load = host.load1()
    if load > START_MAX_LOAD1:
        return f"host load {load:.2f} is above {START_MAX_LOAD1:g}; wait for the machine to settle"
    memory = host.memory_free_pct()
    if memory < START_MIN_MEM_FREE_PCT:
        return f"host free memory {memory}% is under {START_MIN_MEM_FREE_PCT}%"
    disk = host.disk_free_gb()
    if disk < MIN_DISK_FREE_GB:
        return f"host free disk {disk:.1f} GB is under {MIN_DISK_FREE_GB:g} GB"
    if host.other_vm_running():
        return "another macOS VM is running; the fallback allows one at a time"
    return None


def _check_credential(deps):
    path = Path(deps.credential).expanduser()
    if not path.is_file():
        return f"the admin credential file is absent: {path} (create it once, as the handoff says)"
    mode = path.stat().st_mode
    if mode & 0o077:
        return f"the admin credential file {path} is readable by group or others; chmod 600 it"
    if not path.read_text().strip():
        return f"the admin credential file {path} is empty"
    return None


class _RealClock:
    def monotonic(self):
        return time.monotonic()

    def sleep(self, seconds):
        time.sleep(seconds)


def _clock(deps):
    return getattr(deps, "clock", None) or _RealClock()


def _list_all(deps, path, key, params=""):
    """Every page of a GitHub listing endpoint. Fails closed: the status of
    the first page that does not answer comes back with what was gathered."""
    items = []
    page = 1
    while True:
        query = "&".join(part for part in (params, "per_page=100", f"page={page}") if part)
        status, listing = deps.github.request("GET", f"{path}?{query}")
        if status != 200 or not isinstance(listing, dict):
            return items, status
        page_items = listing.get(key) or []
        items.extend(page_items)
        if len(page_items) < 100:
            return items, 200
        page += 1


def _verify_job(deps, run_id, job_id):
    """Refuse unless the queued job is this repository's arm64 macOS job."""
    github = deps.github
    status, run = github.request("GET", f"/repos/{REPO}/actions/runs/{run_id}")
    if status != 200 or not isinstance(run, dict):
        return f"run {run_id} was not found (HTTP {status})"
    head = (run.get("head_repository") or {}).get("full_name")
    if head != REPO:
        return f"run {run_id} belongs to {head}, not {REPO}; the fallback refuses another repository's jobs"
    if run.get("event") != "pull_request":
        return f"run {run_id} is a {run.get('event')} event, not pull_request"
    if run.get("path") != WORKFLOW_PATH:
        return f"run {run_id} belongs to {run.get('path')}, not {WORKFLOW_PATH}"
    numbers = [pr.get("number") for pr in run.get("pull_requests") or []]
    if not numbers:
        return f"run {run_id} names no pull request"
    listed, status = _list_all(deps, f"/repos/{REPO}/actions/runs/{run_id}/jobs", "jobs")
    if status != 200:
        return f"the jobs of run {run_id} were not found (HTTP {status})"
    wanted = next((job for job in listed if job.get("id") == job_id), None)
    if wanted is None:
        return f"job {job_id} is not in run {run_id}"
    if wanted.get("status") != "queued":
        return f"job {job_id} is {wanted.get('status')}, not queued"
    if RUNNER_LABEL not in (wanted.get("labels") or []):
        return f"job {job_id} does not ask for the {RUNNER_LABEL} runner"
    for number in numbers:
        status, labels = github.request("GET", f"/repos/{REPO}/issues/{number}/labels")
        if status == 200 and isinstance(labels, list):
            if any(label.get("name") == LOCAL_LABEL for label in labels):
                return None
    return f"pull request {numbers[0]} does not carry the {LOCAL_LABEL} label"


def _acquire_lock(deps):
    """One VM at a time: an exclusive flock on the lock file, held for the run."""
    path = Path(deps.lock or LOCK_PATH).expanduser().resolve()
    path.parent.mkdir(parents=True, exist_ok=True)
    handle = open(path, "a+")
    try:
        fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        handle.close()
        return None, f"another fallback run holds the lock {path}"
    handle.seek(0)
    handle.truncate()
    handle.write(str(os.getpid()))
    handle.flush()
    return handle, None


def _wait_agent(deps, name, process):
    """Poll the guest agent until it answers or the wait runs out."""
    clock = _clock(deps)
    deadline = clock.monotonic() + AGENT_WAIT_S
    while True:
        probe = deps.shell.run([TART_BIN, "exec", name, "true"], timeout=20)
        if probe.returncode == 0:
            return None
        if process.poll() is not None:
            return f"the VM exited during boot (status {process.poll()})"
        if clock.monotonic() >= deadline:
            return f"the guest agent did not answer within {AGENT_WAIT_S} s"
        clock.sleep(2)


def _recheck_queued(deps, run_id, job_id):
    """The job must still be queued after the VM is up, before anything is minted.

    Returns the problem and the ids of every arm64 job of the run: the runner
    may take any of them, and the fallback accepts whichever it takes."""
    listed, status = _list_all(deps, f"/repos/{REPO}/actions/runs/{run_id}/jobs", "jobs")
    if status != 200:
        return f"the jobs of run {run_id} were not found (HTTP {status})", []
    wanted = next((job for job in listed if job.get("id") == job_id), None)
    if wanted is None:
        return f"job {job_id} is not in run {run_id}", []
    if wanted.get("status") != "queued":
        return f"job {job_id} is {wanted.get('status')}, not queued", []
    if RUNNER_LABEL not in (wanted.get("labels") or []):
        return f"job {job_id} does not ask for the {RUNNER_LABEL} runner", []
    # Only jobs still queued: a sibling that finished on an earlier VM's runner
    # must not be watched, nor judged as foreign work.
    arm64 = [job.get("id") for job in listed
             if RUNNER_LABEL in (job.get("labels") or []) and job.get("status") == "queued"]
    return None, arm64 or [job_id]


def _check_fork_approval(deps):
    """A fork can edit a workflow onto the runner label; the repository's
    approval policy is what keeps an unapproved fork's job off the runner."""
    status, body = deps.github.request(
        "GET", f"/repos/{REPO}/actions/permissions/fork-pr-contributor-approval")
    if status != 200 or not isinstance(body, dict):
        return f"the repository's fork approval policy could not be read (HTTP {status})"
    policy = body.get("approval_policy")
    if policy != FORK_APPROVAL_STRICTEST:
        return (f"the repository's fork approval policy is {policy}, not "
                f"{FORK_APPROVAL_STRICTEST}: a fork's job could reach the runner without approval")
    return None


def _scan_for_foreign_jobs(deps, verified_run_id):
    """The JIT runner takes any queued job asking for its label, from any
    workflow file and any repository; refuse while another live run has such
    a job. Only the verified run is excluded, so a second labelled run of
    this repository refuses too. Fails closed: an unanswered scan, or a run
    whose jobs are not listed yet, is a refusal, not a pass."""
    for state in SCAN_STATUSES:
        runs, status = _list_all(deps, f"/repos/{REPO}/actions/runs", "workflow_runs", f"status={state}")
        if status != 200:
            return f"cannot confirm that no {state} job exists (HTTP {status})"
        for run in runs:
            if run.get("id") == verified_run_id:
                continue
            head = (run.get("head_repository") or {}).get("full_name")
            jobs, jstatus = _list_all(deps, f"/repos/{REPO}/actions/runs/{run.get('id')}/jobs", "jobs")
            if jstatus != 200:
                return f"cannot confirm the jobs of run {run.get('id')} (HTTP {jstatus})"
            if not jobs:
                return f"run {run.get('id')} of {head} lists no jobs yet; it cannot be cleared"
            if any(RUNNER_LABEL in (job.get("labels") or []) for job in jobs):
                return f"live {state} work of {head} asks for the {RUNNER_LABEL} runner"
    return None


def _mint_runner(deps, name):
    status, body = deps.github.request("POST", f"/repos/{REPO}/actions/runners/generate-jitconfig",
                                       body={"name": name, "labels": [RUNNER_LABEL],
                                             "runner_group_id": RUNNER_GROUP_ID})
    if status != 201 or not isinstance(body, dict):
        return None, f"minting a just-in-time runner failed (HTTP {status})"
    runner = body.get("runner") or {}
    blob = body.get("encoded_jit_config")
    if not runner.get("id") or not blob:
        return None, "the just-in-time runner response lacked a runner id or config"
    return runner["id"], blob


def _launch_command(name):
    """One short exec that starts the runner detached inside the guest. The
    exit status says whether a runner process is up, and repeated execs find
    the first one's state instead of starting a second runner."""
    return [TART_BIN, "exec", "-i", name, "/bin/sh", "-c",
            'export PATH="/usr/bin:/bin:/usr/sbin:/sbin:$PATH"; '
            'STATE=%s; LOG=%s; RUNNER=%s; '
            'mkdir -p "$STATE" 2>/dev/null; '
            'IFS= read -r JIT_BLOB || { echo "no complete config line on stdin" >&2; exit 2; }; '
            '[ -n "$JIT_BLOB" ] || { echo "empty config on stdin" >&2; exit 2; }; '
            'cd "$RUNNER" || { echo "no runner at $RUNNER" >&2; exit 3; }; '
            '[ -e "$STATE/started" ] && { echo launched; exit 0; }; '
            'OLD=$(cat "$STATE/pid" 2>/dev/null); '
            'if [ -n "$OLD" ] && kill -0 "$OLD" 2>/dev/null; then echo launched; exit 0; fi; '
            'if [ ! -d "$STATE/claim" ]; then '
            'mkdir "$STATE/claim" 2>/dev/null || { echo "launch state busy" >&2; exit 4; }; '
            'elif [ -n "$OLD" ]; then '
            'rm -rf "$STATE/claim"; mkdir "$STATE/claim" 2>/dev/null || { echo "launch state busy" >&2; exit 4; }; '
            'else '
            'echo "launch state busy" >&2; exit 4; '
            'fi; '
            'nohup ./run.sh --jitconfig "$JIT_BLOB" >"$LOG" 2>&1 </dev/null & '
            'echo $! >"$STATE/pid"; '
            'sleep 2; '
            'PID=$(cat "$STATE/pid" 2>/dev/null); '
            'if [ -n "$PID" ] && kill -0 "$PID" 2>/dev/null; then '
            'touch "$STATE/started"; rmdir "$STATE/claim" 2>/dev/null; echo launched; exit 0; fi; '
            'rm -f "$STATE/pid"; rmdir "$STATE/claim" 2>/dev/null; '
            'echo "the runner did not stay up" >&2; exit 5'
            % (LAUNCH_STATE_GUEST, RUNNER_LOG_GUEST, RUNNER_HOME)]


def _launch_runner(deps, name, blob):
    clock = _clock(deps)
    result = None
    for attempt in range(LAUNCH_ATTEMPTS):
        result = deps.shell.run(_launch_command(name), input=blob + "\n",
                                timeout=LAUNCH_TIMEOUT_S)
        if result.returncode == 0:
            return None
        if attempt + 1 < LAUNCH_ATTEMPTS:
            clock.sleep(LAUNCH_RETRY_S)
    detail = result.stderr.strip()[:200] if result else "no output"
    return f"the runner would not launch in the guest after {LAUNCH_ATTEMPTS} attempts: {detail}"


def _poll_run_jobs(deps, job_ids, runner_id):
    """Split the run's jobs into the one ours took and one another runner took.

    A runner_id of 0 or null means the job was not acquired, as GitHub
    reports for an unacquired job. The third value says whether every job
    read answered: a verdict taken while one did not could be wrong."""
    taken = foreign = None
    answered = True
    for job_id in job_ids:
        status, job = deps.github.request("GET", f"/repos/{REPO}/actions/jobs/{job_id}")
        if status != 200 or not isinstance(job, dict):
            answered = False
            continue
        runner = job.get("runner_id")
        if runner in (None, 0):
            continue
        if runner == runner_id:
            taken = job
        elif foreign is None:
            foreign = job
    return taken, foreign, answered


def _judge_taken(taken, foreign):
    if taken is not None:
        if taken.get("status") == "completed":
            if taken.get("conclusion") != "success":
                return 4, f"job {taken.get('id')} ({taken.get('name')}) concluded {taken.get('conclusion')}, not success"
            return 0, f"job {taken.get('id')} ({taken.get('name')}) succeeded"
        return None
    if foreign is not None:
        return 4, (f"a job of the run was taken by another runner "
                   f"({foreign.get('runner_name') or foreign.get('runner_id')}), not ours")
    return None


def _log_dir(deps):
    return Path(deps.log_dir).expanduser().resolve()


def _copy_runner_log(deps, name):
    """Best effort: a failed job's log is worth keeping, never worth failing for."""
    result = deps.shell.run([TART_BIN, "exec", name, "cat", RUNNER_LOG_GUEST], timeout=60)
    if result.returncode != 0:
        return f"the runner log could not be copied out of the guest ({result.stderr.strip()[:120]})"
    path = Path(_log_dir(deps)) / f"{name}.runner.log"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(result.stdout)
    return None


def _find_foreign_job_of_runner(deps, runner_id, verified_run_id):
    """The id of a live run whose jobs our runner holds, or None: the runner
    API does not say which job a busy runner holds; the jobs do. A query that
    does not answer yields None, and the busy grace still ends the attempt."""
    for state in SCAN_STATUSES:
        runs, status = _list_all(deps, f"/repos/{REPO}/actions/runs", "workflow_runs", f"status={state}")
        if status != 200:
            continue
        for run in runs:
            if run.get("id") == verified_run_id:
                continue
            jobs, jstatus = _list_all(deps, f"/repos/{REPO}/actions/runs/{run.get('id')}/jobs", "jobs")
            if jstatus != 200:
                return None
            if any(job.get("runner_id") == runner_id for job in jobs):
                return run.get("id")
    return None


def _runner_gone_verdict(deps, job_ids, runner_id, reason, outcome):
    """Re-read the run's jobs once, to cover a completion race. A job ours
    took that has not concluded means the runner is not gone after all, and
    an unanswered read means nothing is known: both keep watching."""
    taken, foreign, answered = _poll_run_jobs(deps, job_ids, runner_id)
    if not answered:
        return None
    verdict = _judge_taken(taken, foreign)
    if verdict:
        if foreign is not None:
            outcome["foreign"] = True
        return verdict
    if taken is not None or foreign is not None:
        return None
    return 4, reason


def _watch_job(deps, job_ids, runner_id, verified_run_id, outcome):
    """Watch the one job: its result is the truth; host limits and the deadline stop it.

    The runner was launched detached inside the guest, so the job's terminus on
    GitHub is the only signal. A runner gone or offline with no job of the run
    taken, one that took work of another run, and one that never comes online
    are terminal at once: the attempt ends and the VM is deleted, rather than
    waiting out the deadline. An unanswered runner read is unknown, never gone.
    A verdict that another runner's work is involved sets outcome["foreign"],
    and cleanup then skips the log copy, which can hold the VM for 60 s."""
    clock = _clock(deps)
    deadline = clock.monotonic() + OVERALL_DEADLINE_S
    startup_deadline = clock.monotonic() + RUNNER_STARTUP_GRACE_S
    busy_since = None
    seen_online = False
    while True:
        taken, foreign, answered = _poll_run_jobs(deps, job_ids, runner_id)
        verdict = _judge_taken(taken, foreign)
        if verdict:
            if foreign is not None:
                outcome["foreign"] = True
            return verdict
        if taken is None and foreign is None:
            status, runner = deps.github.request("GET", f"/repos/{REPO}/actions/runners/{runner_id}")
            if status == 200 and isinstance(runner, dict):
                online = bool(runner.get("busy")) or runner.get("status") == "online"
                if online:
                    seen_online = True
                if runner.get("busy"):
                    now = clock.monotonic()
                    busy_since = now if busy_since is None else busy_since
                    foreign_run = _find_foreign_job_of_runner(deps, runner_id, verified_run_id)
                    if foreign_run is not None:
                        outcome["foreign"] = True
                        return 4, f"the runner took work from run {foreign_run}, not of the verified run"
                    if now - busy_since >= BUSY_GRACE_S:
                        outcome["foreign"] = True
                        return 4, "the runner is busy but no job of the run is its; it took work from elsewhere"
                else:
                    busy_since = None
                    if answered and not online:
                        if seen_online:
                            verdict = _runner_gone_verdict(deps, job_ids, runner_id,
                                                           "the runner went offline and no job of the run was taken by it",
                                                           outcome)
                            if verdict:
                                return verdict
                        elif clock.monotonic() >= startup_deadline:
                            return 4, (f"the runner never came online within {RUNNER_STARTUP_GRACE_S} s "
                                       "and no job of the run was taken by it")
            elif status == 404 and answered:
                verdict = _runner_gone_verdict(deps, job_ids, runner_id,
                                               "the runner's record is gone and no job of the run was taken by it",
                                               outcome)
                if verdict:
                    return verdict
        if clock.monotonic() >= deadline:
            return 5, f"the fallback deadline of {OVERALL_DEADLINE_S} s passed"
        load = deps.host.load1()
        if load > RUN_MAX_LOAD1:
            return 5, f"host load {load:.2f} passed {RUN_MAX_LOAD1:g} during the job"
        disk = deps.host.disk_free_gb()
        if disk < MIN_DISK_FREE_GB:
            return 5, f"host free disk {disk:.1f} GB passed under {MIN_DISK_FREE_GB:g} GB during the job"
        clock.sleep(5)


def _best_effort(label, step):
    """Run one cleanup step: report any failure — an exception or a non-zero
    command — count it, and never raise, so the next step still runs."""
    try:
        result = step()
    except BaseException as error:
        print(f"cleanup warning: {label} failed: {error}", file=sys.stderr)
        return 1
    if isinstance(result, CommandResult) and result.returncode != 0:
        detail = result.stderr.strip()[:120] or f"exit {result.returncode}"
        print(f"cleanup warning: {label} failed: {detail}", file=sys.stderr)
        return 1
    return 0


def _cleanup(deps, name, processes, runner_id, vm_may_exist, mint_attempted,
             launch_attempted, booted, outcome):
    """Leave nothing behind: copy the log, kill the groups, stop and delete the
    VM, drop the runner. Every step runs even when an earlier one fails; the
    return counts the failures, so a successful job can still fail."""
    problems = 0
    if launch_attempted and not outcome.get("foreign"):
        try:
            log_problem = _copy_runner_log(deps, name)
            if log_problem:
                print(f"warning: {log_problem}", file=sys.stderr)
        except BaseException as error:
            print(f"warning: the runner log could not be copied out of the guest ({error})", file=sys.stderr)
    if vm_may_exist:
        if booted:
            problems += _best_effort("tart stop", lambda: deps.shell.run([TART_BIN, "stop", name], timeout=120))
            for process in processes:
                problems += _best_effort("kill the VM's process group", process.kill_group)
        problems += _best_effort("tart delete", lambda: deps.shell.run([TART_BIN, "delete", name], timeout=300))
    if runner_id is not None:
        problems += _best_effort("deregister the runner", lambda: _deregister(deps, name, runner_id))
    elif mint_attempted:
        try:
            named = list(_runners_named(deps, name))
        except BaseException as error:
            print(f"cleanup warning: looking up runners named {name} failed: {error}", file=sys.stderr)
            named = []
        for candidate in named:
            problems += _best_effort("deregister the runner",
                                     lambda candidate=candidate: _deregister(deps, name, candidate))
    return problems


def _deregister(deps, name, runner_id):
    clock = _clock(deps)
    status = None
    for _ in range(3):
        status, _body = deps.github.request("DELETE", f"/repos/{REPO}/actions/runners/{runner_id}")
        if status in (204, 404):
            return
        clock.sleep(2)
    removal = f"gh api -X DELETE repos/{REPO}/actions/runners/{runner_id}"
    if status == 422:
        print(f"cleanup warning: runner {name} (id {runner_id}) is busy; "
              f"remove it once its job ends with: {removal}", file=sys.stderr)
    else:
        print(f"cleanup warning: runner {name} (id {runner_id}) may still be registered; "
              f"remove it with: {removal}", file=sys.stderr)


def _runners_named(deps, name):
    """Find runners by name, for a mint whose response was lost."""
    runners, status = _list_all(deps, f"/repos/{REPO}/actions/runners", "runners")
    if status != 200:
        print(f"cleanup warning: the runner listing failed (HTTP {status}); "
              f"a runner named {name} may still be registered", file=sys.stderr)
        return
    for runner in runners:
        if runner.get("name") == name and runner.get("id"):
            yield runner["id"]


def run_arm64_job(run_id, job_id, deps):
    _INTERRUPTS.begin()
    for check in (_check_host, _check_credential):
        problem = check(deps)
        if problem:
            print(f"refusing to start: {problem}", file=sys.stderr)
            return 2
    problem = _verify_job(deps, run_id, job_id)
    if problem is None:
        problem = _check_fork_approval(deps)
    if problem is None:
        problem = _scan_for_foreign_jobs(deps, run_id)
    if problem:
        print(f"refusing to start: {problem}", file=sys.stderr)
        return 2
    lock, problem = _acquire_lock(deps)
    if problem:
        print(f"refusing to start: {problem}", file=sys.stderr)
        return 2
    name = f"rill-ci-{run_id}-{uuid.uuid4().hex[:8]}"
    processes = []
    runner_id = None
    mint_attempted = False
    vm_may_exist = False
    launch_attempted = False
    booted = False
    outcome = {"foreign": False}
    log_path = str(_log_dir(deps) / f"{name}.log")

    def attempt():
        nonlocal runner_id, mint_attempted, vm_may_exist, launch_attempted, booted
        # The clone may have created the VM before failing, so cleanup treats it
        # as possibly existing from here on; deleting a missing VM is harmless.
        vm_may_exist = True
        clone = deps.shell.run([TART_BIN, "clone", BASE_IMAGE, name], timeout=300)
        if clone.returncode != 0:
            print(f"failed: cloning {BASE_IMAGE} failed: {clone.stderr.strip()}", file=sys.stderr)
            return 3
        sized = deps.shell.run([TART_BIN, "set", name, "--cpu", "4", "--memory", "8192"], timeout=60)
        if sized.returncode != 0:
            print(f"failed: sizing {name} failed: {sized.stderr.strip()}", file=sys.stderr)
            return 3
        booted = True
        boot = deps.shell.start([TART_BIN, "run", "--no-graphics", "--no-audio", "--no-clipboard", name],
                                log=log_path)
        processes.append(boot)
        problem = _wait_agent(deps, name, boot)
        job_ids = [job_id]
        if problem is None:
            problem, job_ids = _recheck_queued(deps, run_id, job_id)
        if problem is None:
            problem = _check_fork_approval(deps)
        if problem is None:
            problem = _scan_for_foreign_jobs(deps, run_id)
        if problem:
            print(f"failed: {problem}", file=sys.stderr)
            return 3
        mint_attempted = True
        runner_id, blob = _mint_runner(deps, name)
        if runner_id is None:
            print(f"failed: {blob}", file=sys.stderr)
            return 3
        launch_attempted = True
        problem = _launch_runner(deps, name, blob)
        if problem:
            print(f"failed: {problem}", file=sys.stderr)
            return 3
        code, problem = _watch_job(deps, job_ids, runner_id, run_id, outcome)
        if problem:
            print(f"{'failed' if code else 'done'}: {problem}", file=sys.stderr if code else sys.stdout)
        return code

    code = 2
    try:
        try:
            code = attempt()
        finally:
            # From here on signals are only recorded, so cleanup always runs.
            _INTERRUPTS.latch()
    finally:
        try:
            problems = _cleanup(deps, name, processes, runner_id, vm_may_exist,
                                mint_attempted, launch_attempted, booted, outcome)
        finally:
            if lock is not None:
                lock.close()
    if code == 0 and problems:
        print(f"failed: {problems} cleanup step(s) did not succeed", file=sys.stderr)
        return 6
    return code

class SamplingError(Exception):
    pass


def memory_free_pct_from(output):
    match = re.search(r"free percentage: (\d+)%", output)
    if not match:
        raise SamplingError(f"no memory percentage in: {output.strip()[:80]!r}")
    return int(match.group(1))


class RealHost:
    """The machine itself, sampled the way the ci-6lqa4 prototype did."""

    def load1(self):
        return os.getloadavg()[0]

    def memory_free_pct(self):
        result = subprocess.run(["memory_pressure"], capture_output=True, text=True)
        return memory_free_pct_from(result.stdout)

    def disk_free_gb(self):
        stats = os.statvfs("/System/Volumes/Data")
        return stats.f_bavail * stats.f_frsize / 1e9

    def other_vm_running(self):
        found = subprocess.run(["pgrep", "-f", "com.apple.Virtualization.VirtualMachine"],
                               capture_output=True, text=True)
        return bool(found.stdout.strip())


class RealGithub:
    """The GitHub REST API, authenticated with the host credential file.

    A network failure answers status 0, so a blip fails one check instead of
    aborting the run or the cleanup with an exception."""

    API = "https://api.github.com"
    VERSION = "2026-03-10"

    def __init__(self, credential_path):
        self.credential_path = Path(credential_path).expanduser()
        self._token = None

    def _auth(self):
        if self._token is None:
            self._token = self.credential_path.read_text().strip()
        return self._token

    def request(self, method, path, body=None, token=None):
        data = json.dumps(body).encode() if body is not None else None
        request = urllib.request.Request(self.API + path, data=data, method=method)
        request.add_header("Authorization", "Bearer " + self._auth())
        request.add_header("Accept", "application/vnd.github+json")
        request.add_header("X-GitHub-Api-Version", self.VERSION)
        try:
            with urllib.request.urlopen(request, timeout=60) as response:
                payload = response.read()
                return response.status, json.loads(payload) if payload else None
        except urllib.error.HTTPError as error:
            return error.code, None
        except (urllib.error.URLError, TimeoutError, OSError, http.client.HTTPException, ValueError):
            return 0, None


class RealProcess:
    def __init__(self, popen, input_text=None):
        self._popen = popen
        self.pid = popen.pid
        self.killed = []
        if input_text is not None:
            popen.stdin.write(input_text.encode())
            popen.stdin.close()

    def poll(self):
        return self._popen.poll()

    def wait(self, timeout=None):
        return self._popen.wait(timeout=timeout)

    def kill_group(self):
        self.killed.append("group")
        if self.poll() is not None:
            return
        for sig in (signal.SIGTERM, signal.SIGKILL):
            try:
                os.killpg(self._popen.pid, sig)
            except (ProcessLookupError, PermissionError):
                return
            try:
                self._popen.wait(timeout=15)
                return
            except subprocess.TimeoutExpired:
                pass


class RealShell:
    """The tart command line. Started commands own their process group."""

    ENV = {**os.environ, "TART_NO_AUTO_PRUNE": "1"}

    @staticmethod
    def _expand(argv):
        return [os.path.expanduser(argv[0]), *argv[1:]]

    def run(self, argv, timeout=None, input=None):
        try:
            done = subprocess.run(self._expand(argv),
                                  input=input.encode() if input is not None else None,
                                  capture_output=True, timeout=timeout, env=self.ENV,
                                  start_new_session=True)
        except subprocess.TimeoutExpired:
            return CommandResult(124, "", f"timed out after {timeout} s")
        return CommandResult(done.returncode, done.stdout.decode("utf-8", "replace"),
                             done.stderr.decode("utf-8", "replace"))

    def start(self, argv, input=None, log=None):
        sink = open(log, "ab") if log else subprocess.DEVNULL
        popen = subprocess.Popen(self._expand(argv), stdin=subprocess.PIPE if input is not None else subprocess.DEVNULL,
                                 stdout=sink, stderr=sink, start_new_session=True, env=self.ENV)
        if sink is not subprocess.DEVNULL:
            sink.close()
        return RealProcess(popen, input)


class _Interrupts:
    """One raise per run: the first signal ends the attempt, and later ones
    are only recorded, so a second signal during cleanup cannot stop it."""

    def __init__(self):
        self.latched = False
        self.signaled = []

    def begin(self):
        self.latched = False
        self.signaled = []

    def handler(self, signum, _frame):
        if self.latched:
            self.signaled.append(signum)
            return
        self.latched = True
        raise KeyboardInterrupt(f"signal {signum}")

    def latch(self):
        self.latched = True


_INTERRUPTS = _Interrupts()


def _install_signal_handlers():
    for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, _INTERRUPTS.handler)


def main(argv=None):
    _install_signal_handlers()
    parser = argparse.ArgumentParser(description="Run one queued arm64 CI job in a throwaway macOS VM.")
    parser.add_argument("--run", type=int, required=True, help="the GitHub Actions run id")
    parser.add_argument("--job", type=int, required=True, help="the job id inside that run")
    parser.add_argument("--credential", default=CREDENTIAL_PATH, help="the admin credential file (default: the named path)")
    parser.add_argument("--lock", default=LOCK_PATH, help="the one-VM-at-a-time lock file")
    args = parser.parse_args(argv)
    deps = types.SimpleNamespace(host=RealHost(), github=RealGithub(args.credential), shell=RealShell(),
                                 credential=args.credential, lock=args.lock, clock=None,
                                 log_dir=str(Path(LOG_DIR).expanduser()))
    return run_arm64_job(args.run, args.job, deps)


if __name__ == "__main__":
    sys.exit(main())
