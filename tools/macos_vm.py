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
import os
from pathlib import Path
import sys
import time
import uuid

REPO = "Reilley64/rill"
WORKFLOW_PATH = ".github/workflows/macos.yml"
LOCAL_LABEL = "ci:macos-local"
RUNNER_LABEL = "rill-vm-arm64"

# Named host paths, outside the repository. The owner creates the credential
# file; no agent does.
CREDENTIAL_PATH = "~/.config/rill/macos-vm-fallback.token"
LOCK_PATH = "~/.config/rill/macos-vm-fallback.lock"

# Host limits, from the ci-6lqa4 prototype brief.
START_MAX_LOAD1 = 6.0
START_MIN_MEM_FREE_PCT = 25
RUN_MAX_LOAD1 = 12.0
MIN_DISK_FREE_GB = 37.0

BOOT_WAIT_S = 300
AGENT_WAIT_S = 300
JOB_TIMEOUT_MINUTES = 30

# The base VM the fallback clones per job; built once from Apple's restore
# file by the documented command in docs/agents/development.md.
BASE_IMAGE = "rill-macos-base"
TART_BIN = "~/.local/bin/tart"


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
    return None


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
    status, jobs = github.request("GET", f"/repos/{REPO}/actions/runs/{run_id}/jobs")
    if status != 200 or not isinstance(jobs, dict):
        return f"the jobs of run {run_id} were not found (HTTP {status})"
    wanted = next((job for job in jobs.get("jobs", []) if job.get("id") == job_id), None)
    if wanted is None:
        return f"job {job_id} is not in run {run_id}"
    if wanted.get("status") != "queued":
        return f"job {job_id} is {wanted.get('status')}, not queued"
    for number in numbers:
        status, labels = github.request("GET", f"/repos/{REPO}/issues/{number}/labels")
        if status == 200 and isinstance(labels, list):
            if any(label.get("name") == LOCAL_LABEL for label in labels):
                return None
    return f"pull request {numbers[0]} does not carry the {LOCAL_LABEL} label"


def _acquire_lock(deps):
    """One VM at a time: a lock file holding the live pid of the running job."""
    path = Path(deps.lock or LOCK_PATH).expanduser()
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.exists():
        try:
            holder = int(path.read_text().strip())
        except ValueError:
            holder = None
        if holder is not None:
            try:
                os.kill(holder, 0)
                alive = True
            except (ProcessLookupError, PermissionError):
                alive = False
            if alive:
                return None, f"another fallback run holds the lock {path} (pid {holder})"
    path.write_text(str(os.getpid()))
    return path, None


def _boot_vm(deps, name):
    """Clone the base image and boot a copy; the guest agent must answer."""
    tart = TART_BIN
    result = deps.shell.run([tart, "clone", BASE_IMAGE, name])
    if result.returncode != 0:
        return f"cloning {BASE_IMAGE} failed: {result.stderr.strip()}"
    deps.shell.run([tart, "set", name, "--cpu", "4", "--memory", "8192"])
    process = deps.shell.start([tart, "run", "--no-graphics", "--no-audio", "--no-clipboard", name])
    deadline = time.monotonic() + AGENT_WAIT_S
    while time.monotonic() < deadline:
        probe = deps.shell.run([tart, "exec", name, "true"])
        if probe.returncode == 0:
            return None
        if process.poll() is not None:
            return f"the VM exited during boot (status {process.poll()})"
        time.sleep(2)
    return f"the guest agent did not answer within {AGENT_WAIT_S} s"


def run_arm64_job(run_id, job_id, deps):
    for check in (_check_host, _check_credential):
        problem = check(deps)
        if problem:
            print(f"refusing to start: {problem}", file=sys.stderr)
            return 2
    problem = _verify_job(deps, run_id, job_id)
    if problem:
        print(f"refusing to start: {problem}", file=sys.stderr)
        return 2
    lock, problem = _acquire_lock(deps)
    if problem:
        print(f"refusing to start: {problem}", file=sys.stderr)
        return 2
    try:
        name = f"rill-ci-{run_id}-{uuid.uuid4().hex[:8]}"
        problem = _boot_vm(deps, name)
        if problem:
            print(f"failed: {problem}", file=sys.stderr)
            return 3
        return 0
    finally:
        if lock is not None and lock.exists():
            lock.unlink()