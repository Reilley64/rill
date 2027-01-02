"""Print one line per job of both CI suites for a commit, then one verdict line.

TeamCity commit statuses are informational. Only the delivery gate checks the tested merge and reruns.
For historical Actions logs, `ci_head.py [sha]` reads the newest run of `Test: Scaffold checks` and of `Test: Native acceptance` for the commit
(default: the head of the current branch on origin) and the optional promotion run through `gh`. Each job of the run's latest attempt gets a line:
workflow, platform, run, the attempt it ran in, conclusion, duration, steps run, and what its log says (tests passed,
FAILED and panicked counts, the named checks). A job that ran no step is `not acquired`, not red. A job of an earlier
attempt that no later attempt replaced and did not succeed is listed as superseded. Completed job logs are fetched once
and cached under `target/ci-head/<sha>/`. A run in progress prints its running jobs and a `running` verdict.

`--compare <sha>` prints instead the test names that passed on this commit and not on the other (`+`), and the reverse
(`-`), per workflow and platform.
"""
import argparse
import concurrent.futures
import datetime
import json
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
CACHE = ROOT / "target" / "ci-head"
SCAFFOLD = "Test: Scaffold checks"
NATIVE = "Test: Native acceptance"
MACOS = "Test: macOS verification"
PROMOTION = "Test: Ubuntu AMD64 verification"
LABELS = {SCAFFOLD: "scaffold", NATIVE: "native"}
SECTIONS = (("codegen-llvm", "mise run test:codegen-llvm"), ("prototypes", "mise run test:prototypes"))
SNAPSHOT_TEST = "mir_snapshots::emitted_mir_matches_snapshot_files"
LOG_WORKERS = 4

PLATFORM = re.compile(r"\(([^()]+)\)$")
ANSI = re.compile(r"(?:\x1b|\^\[)\[[0-9;]*m")
GROUP = re.compile(r"##\[group\]Run (.*)")
STAMP = re.compile(r"^\d{4}-\d\d-\d\dT[\d:.]+Z ?")
RESULT_OK = re.compile(r"test result: ok\. (\d+) passed")
TEST_LINE = re.compile(r"\btest (.+?) \.\.\. (ok|FAILED)\s*$")
COMMENTS_LINE = re.compile(r"\[check:comments\].*check_comments: (.*)")
COMMENTS_FILES = re.compile(r"every comment in (\d+) Rust file")
DOCS_LINE = re.compile(r"\[check:docs\].*Checked (\d+) local documentation destinations; (\d+) errors?")
BAD_STEP_CONCLUSIONS = ("failure", "cancelled", "timed_out")


class Failure(Exception):
    pass


def run_tool(command):
    result = subprocess.run(command, cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace")
    if result.returncode != 0:
        raise Failure(f"{' '.join(command)}: {result.stderr.strip() or 'exit ' + str(result.returncode)}")
    return result.stdout


def gh(*args):
    return run_tool(["gh", *args])


def default_head():
    branch = run_tool(["git", "rev-parse", "--abbrev-ref", "HEAD"]).strip()
    if branch == "HEAD":
        raise Failure("detached HEAD: pass a commit sha")
    remote = run_tool(["git", "ls-remote", "origin", f"refs/heads/{branch}"]).split()
    if not remote:
        raise Failure(f"origin has no branch {branch}: pass a commit sha")
    return remote[0]


def resolve(ref):
    return gh("api", f"repos/{{owner}}/{{repo}}/commits/{ref}", "--jq", ".sha").strip()


def fetch_runs(sha):
    path = f"repos/{{owner}}/{{repo}}/actions/runs?head_sha={sha}&per_page=100"
    pages = json.loads(gh("api", path, "--paginate", "--slurp"))
    return [dict(databaseId=row["id"], workflowName=row["name"], attempt=row["run_attempt"],
                 createdAt=row["created_at"], displayTitle=row["display_title"], conclusion=row["conclusion"])
            for page in pages for row in page["workflow_runs"]]


def fetch_attempt(run_id, attempt):
    return json.loads(gh("run", "view", str(run_id), "--attempt", str(attempt), "--json", "jobs"))["jobs"]


def fetch_log(job_id):
    return gh("run", "view", "--job", str(job_id), "--log")


def cached_log(sha, job_id):
    path = CACHE / sha / f"job-{job_id}.log"
    if path.exists():
        return path.read_text(encoding="utf-8", errors="replace")
    text = fetch_log(job_id)
    if not text.strip():
        raise Failure("empty log")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return text


def parse_time(text):
    if not text:
        return None
    moment = datetime.datetime.fromisoformat(text.replace("Z", "+00:00"))
    return moment if moment.year > 2000 else None


def format_duration(seconds):
    seconds = max(0, int(seconds))
    hours, rest = divmod(seconds, 3600)
    minutes, seconds = divmod(rest, 60)
    return f"{hours}h{minutes:02}m{seconds:02}s" if hours else f"{minutes}m{seconds:02}s"


def steps_run(job):
    return [
        step for step in job.get("steps", [])
        if step.get("status") == "in_progress" or (step.get("status") == "completed" and step.get("conclusion") != "skipped")
    ]


def job_state(job):
    if job["status"] != "completed":
        return "running" if job["status"] == "in_progress" else "queued"
    if job.get("conclusion") == "skipped":
        return "skipped"
    if not steps_run(job):
        return "not acquired"
    return "ok" if job.get("conclusion") == "success" else "red"


def failing_step(job):
    for step in job.get("steps", []):
        if step.get("conclusion") in BAD_STEP_CONCLUSIONS:
            return step["name"]
    return None


def log_lines(text):
    for raw in text.splitlines():
        parts = raw.split("\t", 2)
        if len(parts) == 3:
            yield parts[1], ANSI.sub("", STAMP.sub("", parts[2].lstrip("\ufeff")))


def analyze_log(text):
    """Totals and named checks of one job log: lines read as `job<TAB>step<TAB>timestamp text`.

The step column reads UNKNOWN STEP in a log of an earlier attempt, so the Native totals follow the `##[group]Run` lines instead."""
    found = {"passed": 0, "failed": 0, "panicked": 0, "section_passed": {}, "ok_names": set(), "failed_names": set()}
    comments = docs = section = None
    for _, line in log_lines(text):
        group = GROUP.search(line)
        if group:
            section = next((name for name, command in SECTIONS if command in group.group(1)), None)
        result = RESULT_OK.search(line)
        if result:
            count = int(result.group(1))
            found["passed"] += count
            if section:
                found["section_passed"][section] = found["section_passed"].get(section, 0) + count
        test = TEST_LINE.search(line)
        if test:
            (found["ok_names"] if test.group(2) == "ok" else found["failed_names"]).add(test.group(1))
            found["failed"] += test.group(2) == "FAILED"
        found["panicked"] += "panicked at" in line
        match = COMMENTS_LINE.search(line)
        if match:
            files = COMMENTS_FILES.search(match.group(1))
            comments = ("ok" if "all in the keep list" in match.group(1) else "FAIL") + (f"({files.group(1)} files)" if files else "")
        match = DOCS_LINE.search(line)
        if match:
            docs = f"ok({match.group(1)} destinations)" if match.group(2) == "0" else f"FAIL({match.group(2)} errors)"
    found["snapshots"] = "FAIL" if SNAPSHOT_TEST in found["failed_names"] else "ok" if SNAPSHOT_TEST in found["ok_names"] else "-"
    found["comments"] = comments or "-"
    found["docs"] = docs or "-"
    return found


def describe(job, workflow, run_id, attempt, now):
    start, end = parse_time(job.get("startedAt")), parse_time(job.get("completedAt"))
    state = job_state(job)
    if state in ("running", "queued"):
        duration = f"{format_duration((now - start).total_seconds())}+" if start and state == "running" else "-"
        result = state
    else:
        duration = format_duration((end - start).total_seconds()) if start and end else "-"
        result = state if state in ("not acquired", "skipped") else job["conclusion"]
    match = PLATFORM.search(job["name"])
    if workflow in (MACOS, PROMOTION):
        workflow = job["name"].rsplit(" (", 1)[0]
    return {
        "workflow": workflow,
        "platform": match.group(1),
        "name": job["name"],
        "id": job["databaseId"],
        "run": run_id,
        "attempt": attempt,
        "state": state,
        "result": result,
        "duration": duration,
        "steps": f"{len(steps_run(job))}/{len(job.get('steps', []))}",
        "failing_step": failing_step(job),
        "superseded": False,
        "analysis": None,
    }


def latest_runs(runs):
    newest = {}
    for run in runs:
        if run["conclusion"] == "skipped" or run.get("displayTitle") == "Metadata only":
            continue
        name = run["workflowName"]
        if (name in LABELS or name in (MACOS, PROMOTION)) and (name not in newest or (run["createdAt"], run["databaseId"]) > (newest[name]["createdAt"], newest[name]["databaseId"])):
            newest[name] = run
    return newest


def collect_run(run, now):
    """Described jobs of the run's latest attempt, with the attempt each ran in, and its superseded jobs that did not succeed.

    A rerun gives every job a new id and copies the results of the jobs it did not rerun, so a job is the same job in
    every attempt that lists its name with its start time."""
    latest = run["attempt"]
    attempts = {number: [job for job in fetch_attempt(run["databaseId"], number) if PLATFORM.search(job["name"])] for number in range(1, latest + 1)}

    def key(job):
        return job["name"], job.get("startedAt")

    first_seen = {}
    for number in sorted(attempts):
        for job in attempts[number]:
            first_seen.setdefault(key(job), number)
    described = [describe(job, run["workflowName"], run["databaseId"], first_seen[key(job)], now) for job in attempts[latest]]
    current = {key(job) for job in attempts[latest]}
    for number in range(latest - 1, 0, -1):
        for job in attempts[number]:
            if key(job) in current or job.get("conclusion") == "success":
                continue
            current.add(key(job))
            old = describe(job, run["workflowName"], run["databaseId"], number, now)
            old["superseded"] = True
            described.append(old)
    return described


def attach_logs(sha, jobs):
    wanted = [job for job in jobs if not job["superseded"] and job["state"] in ("ok", "red")]

    def read(job):
        try:
            job["analysis"] = analyze_log(cached_log(sha, job["id"]))
        except Failure as error:
            job["analysis"] = {"error": str(error).splitlines()[0][:80]}

    with concurrent.futures.ThreadPoolExecutor(LOG_WORKERS) as pool:
        list(pool.map(read, wanted))


def teamcity(sha, promoted):
    statuses = json.loads(gh("api", f"repos/{{owner}}/{{repo}}/commits/{sha}/statuses?per_page=100"))
    jobs, missing = [], []
    for platform in ["ubuntu-24.04-arm", "macOS ARM64"]:
        if platform == "macOS ARM64" and not promoted and not any(
                s["context"].startswith("TeamCity: ") and s["context"].endswith(f"({platform})") for s in statuses):
            continue
        for suite in LABELS:
            name = suite.replace("Test:", "TeamCity:") + f" ({platform})"
            row = next((s for s in statuses if s["context"] == name), None)
            if not row or (row.get("creator") or {}).get("id") != 376583781:
                missing.append(name)
                continue
            link = row.get("target_url") or ""
            job = "Rill_" + ("Mac" if platform == "macOS ARM64" else "Arm") + LABELS[suite].title()
            routes = [f"/buildConfiguration/{job}/"]
            if row["state"] != "success":
                routes.append("/build/")
            if not any(re.fullmatch(re.escape("https://teamcity.tail893c25.ts.net" + route) + r"[1-9]\d*", link)
                       for route in routes):
                missing.append(name)
                continue
            jobs.append(dict(workflow=suite, platform=platform, run=link, attempt=1, superseded=False,
                             state={"success": "ok", "pending": "running"}.get(row["state"], "red"),
                             result=row["state"], analysis=None, failing_step=link, duration="-", steps="-"))
    return jobs, missing


def collect(sha, now):
    runs = latest_runs(fetch_runs(sha))
    jobs = []
    missing = set(LABELS)
    for run in runs.values():
        for job in collect_run(run, now):
            if job["workflow"] in LABELS and job["platform"] not in ("unrelated label", "out of scope"):
                jobs.append(job)
                if not job["superseded"]:
                    missing.discard(run["workflowName"])
    jobs.sort(key=lambda job: (list(LABELS).index(job["workflow"]), job["platform"], job["attempt"]))
    attach_logs(sha, jobs)
    absent = [workflow for workflow in LABELS if workflow in missing]
    if MACOS in runs:
        promotion = {(job["workflow"], job["platform"]) for job in jobs
                     if job["run"] == runs[MACOS]["databaseId"] and not job["superseded"]}
        platforms = {"macos-15", "macos-15-intel" if (SCAFFOLD, "macos-15-intel") in promotion else "ubuntu-24.04"}
        if promotion != {(workflow, platform) for workflow in LABELS for platform in platforms}:
            absent.append(MACOS)
    if not runs.keys() & LABELS.keys():
        reports, absent = teamcity(sha, PROMOTION in runs)
        promoted = PROMOTION in runs or any(j["platform"] == "macOS ARM64" for j in reports)
        amd64 = {j["workflow"] for j in jobs if not j["superseded"] and j["platform"] == "ubuntu-24.04"}
        if promoted and amd64 != set(LABELS):
            absent.append(PROMOTION)
        jobs.extend(reports)
    return jobs, absent


def log_columns(job):
    found = job["analysis"]
    if found is None:
        return ""
    if "error" in found:
        return f"log unavailable ({found['error']})"
    if job["state"] == "ok" and found["snapshots"] == "-" and job["workflow"] == SCAFFOLD:
        return "log incomplete: a green job whose log lacks the snapshot test (GitHub served a truncated log)"
    columns = f"passed {found['passed']} FAILED {found['failed']} panicked {found['panicked']}"
    if job["workflow"] == SCAFFOLD:
        return f"{columns} snapshots {found['snapshots']} comments {found['comments']} docs {found['docs']}"
    codegen = found["section_passed"].get("codegen-llvm", "-")
    prototypes = found["section_passed"].get("prototypes", "-")
    return f"{columns} codegen-llvm {codegen} prototypes {prototypes}"


def job_line(job):
    if isinstance(job["run"], str):
        return f"{LABELS[job['workflow']]:<8} {job['platform']:<16} {job['result']} {job['run']}"
    attempt = f"attempt {job['attempt']}" + (" (superseded)" if job["superseded"] else "")
    head = f"{LABELS[job['workflow']]:<8} {job['platform']:<16} run {job['run']} {attempt} {job['result']:<12} {job['duration']:>8} steps {job['steps']}"
    return f"{head} {log_columns(job)}".rstrip()


def verdict(sha, jobs, missing):
    current = [job for job in jobs if not job["superseded"]]

    def named(states):
        return ", ".join(f"{LABELS[job['workflow']]} {job['platform']}{extra(job)}" for job in current if job["state"] in states)

    def extra(job):
        if job["state"] == "red":
            return f" ({job['failing_step'] or 'no step recorded'})"
        return f" {job['state']}"

    parts = []
    if named(("red",)):
        parts.append(f"red: {named(('red',))}")
    absent = [f"no run of {workflow}" for workflow in missing]
    unresolved = named(("not acquired", "skipped"))
    if unresolved or absent:
        parts.append("no result: " + ", ".join([unresolved] * bool(unresolved) + absent))
    if named(("running", "queued")):
        parts.append(f"running: {named(('running', 'queued'))}")
    if not parts:
        counts = {workflow: sum(job["workflow"] == workflow for job in current) for workflow in LABELS}
        total = set(counts.values())
        parts.append(f"green on {total.pop()} in both workflows" if len(total) == 1 else "green: " + ", ".join(f"{LABELS[w]} {n}" for w, n in counts.items()))
    prefix = "reported statuses" if any(isinstance(j["run"], str) for j in current) else "verdict"
    return f"{prefix} {sha[:8]}: " + "; ".join(parts)


def compare_lines(sha, other, jobs, other_jobs):
    def names(listed):
        return {
            (job["workflow"], job["platform"]): job["analysis"]["ok_names"]
            for job in listed
            if job["analysis"] and "ok_names" in job["analysis"] and not job["superseded"]
        }

    now_names, then_names = names(jobs), names(other_jobs)
    lines = [f"compare {other[:8]} -> {sha[:8]}"]
    platforms = {(job["workflow"], job["platform"]) for job in jobs + other_jobs if not job["superseded"]}
    for key in sorted(platforms, key=lambda key: (list(LABELS).index(key[0]), key[1])):
        if key not in now_names or key not in then_names:
            lines.append(f"{LABELS[key[0]]} {key[1]}: comparison unavailable")
            continue
        added = sorted(now_names[key] - then_names[key])
        removed = sorted(then_names[key] - now_names[key])
        lines.append(f"{LABELS[key[0]]} {key[1]}: +{len(added)} -{len(removed)}")
        lines.extend(f"  + {name}" for name in added)
        lines.extend(f"  - {name}" for name in removed)
    return lines


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("sha", nargs="?", help="commit to read (default: the current branch head on origin)")
    parser.add_argument("--compare", metavar="SHA", help="print the passed-test names added and removed against this commit")
    args = parser.parse_args(argv)
    try:
        sha = resolve(args.sha) if args.sha else default_head()
        now = datetime.datetime.now(datetime.timezone.utc)
        jobs, missing = collect(sha, now)
        if args.compare:
            other = resolve(args.compare)
            other_jobs, _ = collect(other, now)
            print("\n".join(compare_lines(sha, other, jobs, other_jobs)))
            return 0
        for job in jobs:
            print(job_line(job))
        print(verdict(sha, jobs, missing))
        return 0
    except Failure as error:
        print(f"ci_head: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
