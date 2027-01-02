import datetime
import io
import json
from pathlib import Path
import tempfile
import unittest
from contextlib import redirect_stdout
from unittest.mock import patch

import ci_head

SHA = "a" * 40
OTHER = "b" * 40
NOW = datetime.datetime(2026, 12, 2, 2, 0, 0, tzinfo=datetime.timezone.utc)
PLATFORMS = ("ubuntu-24.04", "ubuntu-24.04-arm", "macos-15", "macos-15-intel")
SCAFFOLD_STEPS = ("Set up job", "Source: Check out the repository", "Test and scan: Check the LLVM-free scaffold", "Complete job")
NATIVE_STEPS = ("Set up job", "Test: Run the LLVM backend smoke", "Test: Run the prototype acceptance through the staged rill", "Complete job")


def step(name, conclusion="success", status="completed"):
    return {"name": name, "status": status, "conclusion": conclusion}


def job(workflow, platform, job_id, steps, status="completed", conclusion="success", started="2026-12-02T01:00:00Z", completed="2026-12-02T01:05:30Z"):
    return {
        "databaseId": job_id,
        "name": f"{workflow} ({platform})",
        "status": status,
        "conclusion": conclusion,
        "startedAt": started,
        "completedAt": completed,
        "steps": steps,
    }


def green(workflow, names, base, **moments):
    return [job(workflow, platform, base + index, [step(name) for name in names], **moments) for index, platform in enumerate(PLATFORMS)]


def prune():
    return job("Build: Prune superseded Cargo build caches", "x", 9, [step("Set up job")]) | {"name": "Build: Prune superseded Cargo build caches"}


def run(workflow, run_id, attempt=1, status="completed", conclusion="success", created="2026-12-02T01:00:00Z"):
    return {"databaseId": run_id, "workflowName": workflow, "attempt": attempt, "status": status, "conclusion": conclusion, "event": "push", "createdAt": created}


def line(step_name, text, job_name="Test: Scaffold checks (ubuntu-24.04)", stamp="2026-12-02T01:01:00.0000000Z"):
    return f"{job_name}\t{step_name}\t{stamp} {text}\n"


SCAFFOLD_LOG = (
    "Test: Scaffold checks (ubuntu-24.04)\tSet up job\t\ufeff2026-12-02T01:00:01.0000000Z Current runner version\n"
    + line("Test and scan: Check the LLVM-free scaffold", "^[[38;5;14m[check:comments]^[[0m check_comments: every comment in 300 Rust file(s) and 20 Rill file(s): all in the keep list")
    + line("Test and scan: Check the LLVM-free scaffold", "^[[35m[check:docs]^[[0m Checked 1903 local documentation destinations; 0 errors.")
    + line("Test and scan: Check the LLVM-free scaffold", "\x1b[34m[test]\x1b[0m test result: ok. 13 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s")
    + line("Test and scan: Check the LLVM-free scaffold", "^[[34m[test]^[[0m test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s")
    + line("Test and scan: Check the LLVM-free scaffold", "^[[34m[test]^[[0m test legacy_outcomes::replays_every_published_outcome ... ok")
    + line("Test and scan: Check the LLVM-free scaffold", "^[[34m[test]^[[0m test legacy_outcomes::old_mixed_rejects_its_dormant_return_once_the_generic_drop_no_longer_pends ... ok")
    + line("Test and scan: Check the LLVM-free scaffold", "^[[34m[test]^[[0m test legacy_outcomes::nested_caller_and_rejected_are_source_rejected_at_their_slot_write ... ok")
    + line("Test and scan: Check the LLVM-free scaffold", "^[[34m[test]^[[0m test mir_snapshots::emitted_mir_matches_snapshot_files ... ok")
    + line("Test and scan: Check the LLVM-free scaffold", "^[[34m[test]^[[0m test a::plain ... ok")
)

RED_LOG = (
    SCAFFOLD_LOG
    + line("Test and scan: Check the LLVM-free scaffold", "^[[34m[test]^[[0m test legacy_outcomes::replays_every_published_outcome ... FAILED")
    + line("Test and scan: Check the LLVM-free scaffold", "^[[34m[test]^[[0m test mir_snapshots::emitted_mir_matches_snapshot_files ... FAILED")
    + line("Test and scan: Check the LLVM-free scaffold", "thread 'x' panicked at crates/a.rs:1:1:")
    + line("Test and scan: Check the LLVM-free scaffold", "thread 'y' panicked at crates/b.rs:2:2:")
)

NATIVE_LOG = (
    line("UNKNOWN STEP", "##[group]Run mise run test:codegen-llvm", job_name="Test: Native acceptance (ubuntu-24.04)")
    + line("UNKNOWN STEP", "test result: ok. 12 passed; 0 failed; 0 ignored", job_name="Test: Native acceptance (ubuntu-24.04)")
    + line("UNKNOWN STEP", "test result: ok. 7 passed; 0 failed; 0 ignored", job_name="Test: Native acceptance (ubuntu-24.04)")
    + line("UNKNOWN STEP", "##[group]Run mise run build:prototypes", job_name="Test: Native acceptance (ubuntu-24.04)")
    + line("UNKNOWN STEP", "##[group]Run mise run test:prototypes", job_name="Test: Native acceptance (ubuntu-24.04)")
    + line("UNKNOWN STEP", "test result: ok. 27 passed; 0 failed; 0 ignored", job_name="Test: Native acceptance (ubuntu-24.04)")
)


class FakeGithub:
    def __init__(self, runs, attempts, logs):
        self.runs = runs
        self.attempts = attempts
        self.logs = logs
        self.log_fetches = []

    def fetch_runs(self, sha):
        return self.runs[sha]

    def fetch_attempt(self, run_id, attempt):
        return self.attempts[(run_id, attempt)]

    def fetch_log(self, job_id):
        self.log_fetches.append(job_id)
        text = self.logs.get(job_id)
        if text is None:
            raise ci_head.Failure("no log")
        return text


class CiHeadTest(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        cache = patch.object(ci_head, "CACHE", Path(self.directory.name))
        cache.start()
        self.addCleanup(cache.stop)

    def install(self, fake):
        for name in ("fetch_runs", "fetch_attempt", "fetch_log"):
            patcher = patch.object(ci_head, name, getattr(fake, name))
            patcher.start()
            self.addCleanup(patcher.stop)

    def green_head(self, runs_sha=SHA, scaffold_run=100, native_run=200, scaffold_base=1000, native_base=2000):
        logs = {}
        for base in (scaffold_base, native_base):
            for index in range(4):
                logs[base + index] = SCAFFOLD_LOG if base == scaffold_base else NATIVE_LOG
        runs = {runs_sha: [run(ci_head.SCAFFOLD, scaffold_run), run(ci_head.NATIVE, native_run)]}
        attempts = {
            (scaffold_run, 1): green(ci_head.SCAFFOLD, SCAFFOLD_STEPS, scaffold_base) + [prune()],
            (native_run, 1): green(ci_head.NATIVE, NATIVE_STEPS, native_base) + [prune()],
        }
        return runs, attempts, logs

    def report(self, sha=SHA):
        jobs, missing = ci_head.collect(sha, NOW)
        lines = [ci_head.job_line(item) for item in jobs]
        return lines, ci_head.verdict(sha, jobs, missing)

    def test_mac_label_run_extends_both_linux_suites_without_replacing_either(self):
        runs, attempts, logs = self.green_head()
        runs[SHA].append(run("Test: macOS verification", 300))
        attempts[300, 1] = attempts[100, 1][2:4] + attempts[200, 1][2:4]
        attempts[100, 1] = attempts[100, 1][:2]
        attempts[200, 1] = attempts[200, 1][:2]
        self.install(FakeGithub(runs, attempts, logs))
        lines, verdict = self.report()
        self.assertEqual(len(lines), 8)
        self.assertIn("green on 4", verdict)
        attempts[300, 1][0]["conclusion"] = "failure"
        self.assertIn("red: scaffold macos-15", self.report()[1])

    def test_teamcity_reports_the_latest_status_and_requires_promotion_pairs(self):
        rows = [dict(context=f"TeamCity: {name[6:]} (ubuntu-24.04-arm)", state="success",
                     creator={"id": 376583781}, target_url="https://teamcity.tail893c25.ts.net/buildConfiguration/Rill_Arm" + suite.title() + "/43")
                for name, suite in ci_head.LABELS.items()]
        with patch.object(ci_head, "fetch_runs", return_value=[]), patch.object(ci_head, "gh", side_effect=lambda *a: json.dumps(rows)):
            self.assertIn("reported statuses", self.report()[1])
            self.assertIn("green", self.report()[1])
            rows.insert(0, dict(rows[0], state="pending", target_url="https://teamcity.tail893c25.ts.net/build/44"))
            self.assertIn("running", self.report()[1])
            rows[0]["state"] = "failure"
            self.assertIn("red", self.report()[1])
            rows[0]["creator"] = {"id": 1}
            self.assertIn("no result", self.report()[1])
            rows.pop(0)
            reports, _ = ci_head.collect(SHA, NOW)
            historical = dict(reports[0], analysis={"ok_names": {"passed"}})
            comparison = ci_head.compare_lines(SHA, OTHER, reports, [historical])
            self.assertIn("unavailable", "\n".join(comparison))
            self.assertNotIn("- passed", "\n".join(comparison))
            rows.extend([dict(row, context=row["context"].replace("ubuntu-24.04-arm", "macOS ARM64"),
                              target_url=row["target_url"].replace("Rill_Arm", "Rill_Mac")) for row in rows])
            self.assertIn("no result", self.report()[1])
            with patch.object(ci_head, "fetch_runs", return_value=[run(ci_head.PROMOTION, 7)]), patch.object(ci_head, "fetch_attempt", return_value=[]):
                self.assertIn("no result", self.report()[1])

    def test_promotion_needs_both_suites_on_both_platforms(self):
        runs, attempts, logs = self.green_head()
        runs[SHA].append(run(ci_head.MACOS, 300, status="queued", conclusion=""))
        promotion = []
        for number in [100, 200]:
            jobs = attempts[number, 1]
            promotion.extend([jobs[0], jobs[2]])
            attempts[number, 1] = [jobs[1]]
        self.install(FakeGithub(runs, attempts, logs))
        for count in range(4):
            attempts[300, 1] = promotion[:count]
            self.assertIn("no result", self.report()[1])
        attempts[300, 1] = promotion
        self.assertIn("green on 3", self.report()[1])

    def test_green_head_prints_a_line_per_job_and_a_green_verdict(self):
        runs, attempts, logs = self.green_head()
        self.install(FakeGithub(runs, attempts, logs))
        lines, verdict = self.report()
        self.assertEqual(len(lines), 8)
        scaffold = next(text for text in lines if text.startswith("scaffold ubuntu-24.04 "))
        self.assertIn("attempt 1 success", scaffold)
        self.assertIn("5m30s", scaffold)
        self.assertIn("steps 4/4", scaffold)
        self.assertIn("passed 22 FAILED 0 panicked 0 snapshots ok comments ok(300 files) docs ok(1903 destinations)", scaffold)
        native = next(text for text in lines if text.startswith("native   ubuntu-24.04 "))
        self.assertIn("passed 46 FAILED 0 panicked 0 codegen-llvm 19 prototypes 27", native)
        self.assertEqual(verdict, f"verdict {SHA[:8]}: green on 4 in both workflows")

    def test_a_job_that_ran_no_step_is_not_acquired_and_the_verdict_has_no_result(self):
        runs, attempts, logs = self.green_head()
        macos = job(ci_head.NATIVE, "macos-15", 2002, [], conclusion="cancelled", started="2026-12-02T00:50:00Z", completed="2026-12-02T01:05:00Z")
        attempts[(200, 1)] = [macos if item["name"].endswith("(macos-15)") else item for item in attempts[(200, 1)]]
        del logs[2002]
        self.install(FakeGithub(runs, attempts, logs))
        lines, verdict = self.report()
        macos_line = next(text for text in lines if text.startswith("native   macos-15 "))
        self.assertIn("not acquired", macos_line)
        self.assertIn("15m00s", macos_line)
        self.assertIn("steps 0/0", macos_line)
        self.assertNotIn("passed", macos_line)
        self.assertEqual(verdict, f"verdict {SHA[:8]}: no result: native macos-15 not acquired")

    def test_a_rerun_lists_the_jobs_it_superseded_and_the_attempt_each_job_ran_in(self):
        runs, attempts, logs = self.green_head()
        runs[SHA][1] = run(ci_head.NATIVE, 200, attempt=3)
        lost = lambda base, started: job(ci_head.NATIVE, "macos-15", base, [], conclusion="cancelled", started=started, completed=started)
        attempt_one = [lost(2102, "2026-12-02T00:50:00Z") if item["name"].endswith("(macos-15)") else item for item in attempts[(200, 1)]]
        attempt_two = [lost(2202, "2026-12-02T01:10:00Z") if item["name"].endswith("(macos-15)") else item | {"databaseId": item["databaseId"] + 100} for item in attempts[(200, 1)]]
        carried = [item | {"databaseId": item["databaseId"] + 200} for item in attempts[(200, 1)]]
        attempts[(200, 1)], attempts[(200, 2)], attempts[(200, 3)] = attempt_one, attempt_two, carried
        logs.update({item["databaseId"]: NATIVE_LOG for item in carried})
        self.install(FakeGithub(runs, attempts, logs))
        lines, verdict = self.report()
        macos = [text for text in lines if text.startswith("native   macos-15 ")]
        self.assertEqual(len(macos), 3)
        self.assertIn("attempt 1 (superseded) not acquired", macos[0])
        self.assertIn("attempt 2 (superseded) not acquired", macos[1])
        self.assertIn("attempt 3 success", macos[2])
        ubuntu = next(text for text in lines if text.startswith("native   ubuntu-24.04 "))
        self.assertIn("attempt 1 success", ubuntu)
        self.assertEqual(verdict, f"verdict {SHA[:8]}: green on 4 in both workflows")

    def test_a_red_job_names_its_failing_step_and_its_failed_checks(self):
        runs, attempts, logs = self.green_head()
        names = SCAFFOLD_STEPS[:2] + ("Test and scan: Check the LLVM-free scaffold",)
        failed = job(ci_head.SCAFFOLD, "ubuntu-24.04", 1000, [step(name) for name in names[:2]] + [step(names[2], conclusion="failure")], conclusion="failure")
        attempts[(100, 1)] = [failed] + [item for item in attempts[(100, 1)] if item["databaseId"] != 1000]
        logs[1000] = RED_LOG
        self.install(FakeGithub(runs, attempts, logs))
        lines, verdict = self.report()
        failed_line = next(text for text in lines if text.startswith("scaffold ubuntu-24.04 "))
        self.assertIn("failure", failed_line)
        self.assertIn("steps 3/3", failed_line)
        self.assertIn("FAILED 2 panicked 2 snapshots FAIL", failed_line)
        self.assertEqual(verdict, f"verdict {SHA[:8]}: red: scaffold ubuntu-24.04 (Test and scan: Check the LLVM-free scaffold)")

    def test_a_running_head_marks_its_running_and_queued_jobs(self):
        runs, attempts, logs = self.green_head()
        runs[SHA] = [run(ci_head.SCAFFOLD, 100, status="in_progress", conclusion=""), run(ci_head.NATIVE, 200)]
        busy = job(ci_head.SCAFFOLD, "macos-15-intel", 1003, [step("Set up job"), step("Test and scan: Check the LLVM-free scaffold", conclusion="", status="in_progress")], status="in_progress", conclusion="", started="2026-12-02T01:45:00Z", completed="0001-01-01T00:00:00Z")
        waiting = job(ci_head.SCAFFOLD, "macos-15", 1002, [], status="queued", conclusion="", started="0001-01-01T00:00:00Z", completed="0001-01-01T00:00:00Z")
        attempts[(100, 1)] = [item for item in attempts[(100, 1)] if item["databaseId"] not in (1002, 1003)] + [busy, waiting]
        self.install(FakeGithub(runs, attempts, logs))
        lines, verdict = self.report()
        busy_line = next(text for text in lines if text.startswith("scaffold macos-15-intel "))
        self.assertIn("running", busy_line)
        self.assertIn("15m00s+", busy_line)
        self.assertIn("steps 2/2", busy_line)
        self.assertNotIn("passed", busy_line)
        self.assertIn("steps 0/0", next(text for text in lines if text.startswith("scaffold macos-15 ")))
        self.assertEqual(verdict, f"verdict {SHA[:8]}: running: scaffold macos-15 queued, scaffold macos-15-intel running")

    def test_a_workflow_with_no_run_is_no_result(self):
        runs, attempts, logs = self.green_head()
        runs[SHA] = runs[SHA][:1]
        self.install(FakeGithub(runs, attempts, logs))
        _, verdict = self.report()
        self.assertEqual(verdict, f"verdict {SHA[:8]}: no result: no run of {ci_head.NATIVE}")

    def test_a_skipped_metadata_edit_does_not_replace_the_latest_engineering_run(self):
        for workflow in [ci_head.SCAFFOLD, ci_head.NATIVE, ci_head.MACOS]:
            checked = run(workflow, 1)
            edited = run(workflow, 2, conclusion="skipped")
            self.assertEqual(ci_head.latest_runs([checked, edited]), {workflow: checked})
            edited.update(status="queued", conclusion="", displayTitle="Metadata only")
            self.assertEqual(ci_head.latest_runs([checked, edited]), {workflow: checked})

    def test_a_page_of_metadata_edits_does_not_hide_engineering(self):
        checked = dict(name=ci_head.NATIVE, id=1, run_attempt=1, created_at="2026-12-02T01:00:00Z",
                       display_title="Native", conclusion="success")
        edited = dict(checked, id=2, display_title="Metadata only", conclusion=None)
        pages = [{"workflow_runs": [edited] * 100}, {"workflow_runs": [checked]}]
        with patch.object(ci_head, "gh", return_value=json.dumps(pages)) as gh:
            latest = ci_head.latest_runs(ci_head.fetch_runs(SHA))
        self.assertIn("--paginate", gh.call_args.args)
        self.assertEqual(latest[ci_head.NATIVE]["databaseId"], 1)

    def test_a_run_without_jobs_is_not_green(self):
        runs = [run(name, i, status="queued", conclusion="") for i, name in enumerate(ci_head.LABELS)]
        with patch.object(ci_head, "fetch_runs", return_value=runs), patch.object(ci_head, "fetch_attempt", return_value=[]):
            jobs, missing = ci_head.collect(SHA, NOW)
        self.assertIn("no result", ci_head.verdict(SHA, jobs, missing))

    def test_the_newest_run_of_a_workflow_decides(self):
        runs, attempts, logs = self.green_head()
        runs[SHA].append(run(ci_head.SCAFFOLD, 99, conclusion="failure", created="2026-12-01T01:00:00Z"))
        self.install(FakeGithub(runs, attempts, logs))
        lines, _ = self.report()
        self.assertEqual({text.split()[3] for text in lines if text.startswith("scaffold")}, {"100"})

    def test_a_log_is_fetched_once_and_cached_under_the_commit(self):
        runs, attempts, logs = self.green_head()
        fake = FakeGithub(runs, attempts, logs)
        self.install(fake)
        self.report()
        first = len(fake.log_fetches)
        self.report()
        self.assertEqual(first, 8)
        self.assertEqual(len(fake.log_fetches), first)
        self.assertTrue((ci_head.CACHE / SHA / "job-1000.log").exists())

    def test_a_green_scaffold_job_whose_log_lacks_the_snapshot_test_is_flagged_incomplete(self):
        runs, attempts, logs = self.green_head()
        logs[1000] = line("Test and scan: Check the LLVM-free scaffold", "test result: ok. 3 passed; 0 failed")
        self.install(FakeGithub(runs, attempts, logs))
        lines, _ = self.report()
        flagged = next(text for text in lines if text.startswith("scaffold ubuntu-24.04 "))
        self.assertIn("log incomplete", flagged)
        self.assertNotIn("passed 3", flagged)

    def test_a_missing_log_is_reported_and_not_cached(self):
        runs, attempts, logs = self.green_head()
        del logs[1000]
        fake = FakeGithub(runs, attempts, logs)
        self.install(fake)
        lines, _ = self.report()
        self.assertIn("log unavailable (no log)", next(text for text in lines if text.startswith("scaffold ubuntu-24.04 ")))
        self.assertFalse((ci_head.CACHE / SHA / "job-1000.log").exists())

    def test_compare_lists_the_passed_names_added_and_removed(self):
        runs, attempts, logs = self.green_head()
        other_runs, other_attempts, other_logs = self.green_head(OTHER, 300, 400, 3000, 4000)
        other_logs.update({3000 + index: SCAFFOLD_LOG.replace("a::plain", "a::gone") for index in range(4)})
        runs.update(other_runs)
        attempts.update(other_attempts)
        logs.update(other_logs)
        self.install(FakeGithub(runs, attempts, logs))
        jobs, _ = ci_head.collect(SHA, NOW)
        others, _ = ci_head.collect(OTHER, NOW)
        lines = ci_head.compare_lines(SHA, OTHER, jobs, others)
        self.assertEqual(lines[0], f"compare {OTHER[:8]} -> {SHA[:8]}")
        self.assertIn("scaffold ubuntu-24.04: +1 -1", lines)
        self.assertIn("  + a::plain", lines)
        self.assertIn("  - a::gone", lines)
        self.assertIn("native ubuntu-24.04: +0 -0", lines)

    def test_main_prints_the_job_lines_and_the_verdict(self):
        runs, attempts, logs = self.green_head()
        self.install(FakeGithub(runs, attempts, logs))
        output = io.StringIO()
        with patch.object(ci_head, "resolve", return_value=SHA), redirect_stdout(output):
            self.assertEqual(ci_head.main([SHA]), 0)
        printed = output.getvalue().splitlines()
        self.assertEqual(len(printed), 9)
        self.assertTrue(printed[-1].startswith("verdict "))

    def test_log_analysis_strips_both_color_forms_and_the_byte_order_mark(self):
        found = ci_head.analyze_log(SCAFFOLD_LOG)
        self.assertEqual((found["passed"], found["failed"], found["panicked"]), (22, 0, 0))
        self.assertEqual(found["comments"], "ok(300 files)")

    def test_durations(self):
        self.assertEqual(ci_head.format_duration(27 * 60 + 3), "27m03s")
        self.assertEqual(ci_head.format_duration(3723), "1h02m03s")


if __name__ == "__main__":
    unittest.main()
