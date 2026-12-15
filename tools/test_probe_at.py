import os
from pathlib import Path
import subprocess
import tempfile
import textwrap
import unittest

SCRIPT = Path(__file__).resolve().parent / "probe_at.sh"

FAKE_MISE = textwrap.dedent('''\
    #!/bin/sh
    {
        echo "args: $*"
        echo "pwd: $(pwd)"
        echo "target: $CARGO_TARGET_DIR"
        echo "tmpdir: $TMPDIR"
        echo "report: $RILL_REPIN_REPORT"
        echo "ci: ${CI-unset}"
        echo "file: $(cat crates/compiler-tests/tests/m5/foo.rs)"
    } >> "$FAKE_MISE_LOG"
    if [ -n "$FAKE_RECORDS" ]; then
        printf '%b' "$FAKE_RECORDS" >> "$RILL_REPIN_REPORT"
    fi
    exit "${FAKE_STATUS:-0}"
    ''')

REPORT_MODE = "std::env::var_os(\"RILL_REPIN_REPORT\")\n"
RECORDS = (
    "m5::foo::sums\\t0\\tfoo.rs:10\\tgraph\\t\\t-\\t194968,5221,5\\tIncomplete\\n"
    "m5::foo::sums\\t1\\tfoo.rs:20\\tbody\\tlit\\t2324,122,3\\t2324,122,3\\tIncomplete\\n"
)


class ProbeAtTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.repo = root / "repo"
        self.log = root / "mise.log"
        bin_dir = root / "bin"
        bin_dir.mkdir()
        mise = bin_dir / "mise"
        mise.write_text(FAKE_MISE)
        mise.chmod(0o755)
        self.env = {
            **os.environ,
            "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}",
            "FAKE_MISE_LOG": str(self.log),
            "GIT_CONFIG_GLOBAL": os.devnull,
            "GIT_CONFIG_SYSTEM": os.devnull,
            "GIT_AUTHOR_NAME": "t",
            "GIT_AUTHOR_EMAIL": "t@example.com",
            "GIT_COMMITTER_NAME": "t",
            "GIT_COMMITTER_EMAIL": "t@example.com",
        }
        self.env.pop("RILL_REPIN_REPORT", None)
        self.repo.mkdir()
        self.git("init", "-q", "-b", "main")
        self.write("crates/compiler-tests/tests/support/limit.rs", REPORT_MODE)
        self.write("crates/compiler-tests/tests/m5/foo.rs", "parent\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "parent")
        self.parent = self.git("rev-parse", "HEAD").strip()
        self.write("crates/compiler-tests/tests/m5/foo.rs", "candidate\n")

    def git(self, *args):
        return subprocess.run(
            ["git", *args], cwd=self.repo, env=self.env, check=True, capture_output=True, text=True
        ).stdout

    def write(self, name, text):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def probe(self, *args, **env):
        return subprocess.run(
            ["bash", str(SCRIPT), *args],
            cwd=self.repo,
            env={**self.env, **env},
            capture_output=True,
            text=True,
        )

    def test_it_prints_each_measurement_of_the_candidates_file_run_at_the_parent(self):
        result = self.probe(
            "--test", "sums", self.parent, "crates/compiler-tests/tests/m5/foo.rs", FAKE_RECORDS=RECORDS
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            result.stdout.splitlines(),
            [
                "test\tordinal\tmeasured\toutcome",
                "m5::foo::sums\t0\t194968,5221,5\tIncomplete",
                "m5::foo::sums\t1\t2324,122,3\tIncomplete",
            ],
        )

    def test_the_file_is_the_candidates_and_the_run_is_in_a_detached_worktree_with_its_own_target(self):
        self.probe(
            "--test",
            "sums",
            self.parent,
            "crates/compiler-tests/tests/m5/foo.rs",
            FAKE_RECORDS=RECORDS,
            CI="true",
        )
        log = dict(line.split(": ", 1) for line in self.log.read_text().splitlines())
        self.assertEqual(
            log["args"],
            "exec -- cargo test --locked --no-default-features -p compiler-tests --test m5 -- sums --test-threads=1",
        )
        self.assertEqual(log["file"], "candidate")
        worktree = Path(log["pwd"])
        self.assertEqual(worktree.parent.name, "worktrees")
        self.assertTrue(worktree.name.startswith("probe-at."))
        self.assertEqual(log["target"], f"{worktree}/target")
        self.assertEqual(log["tmpdir"], f"{worktree}/target/tmp")
        self.assertTrue(log["report"].startswith(str(worktree)))
        self.assertEqual(log["ci"], "unset", "report mode refuses to run when CI is set")
        self.assertFalse(worktree.exists(), "the worktree is removed on exit")
        self.assertEqual(self.git("worktree", "list").count("\n"), 1)
        self.assertEqual((self.repo / "crates/compiler-tests/tests/m5/foo.rs").read_text(), "candidate\n")

    def test_a_failing_run_still_prints_what_it_recorded_and_keeps_its_status(self):
        result = self.probe(
            "--test",
            "sums",
            self.parent,
            "crates/compiler-tests/tests/m5/foo.rs",
            FAKE_RECORDS=RECORDS,
            FAKE_STATUS="101",
        )
        self.assertEqual(result.returncode, 101)
        self.assertIn("m5::foo::sums\t0\t194968,5221,5\tIncomplete", result.stdout)

    def test_a_run_that_recorded_nothing_fails(self):
        result = self.probe("--test", "sums", self.parent, "crates/compiler-tests/tests/m5/foo.rs")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("recorded no measurement", result.stderr)

    def test_a_revision_without_report_mode_is_refused_before_anything_runs(self):
        self.write("crates/compiler-tests/tests/support/limit.rs", "no report mode\n")
        self.git("commit", "-q", "-am", "old")
        old = self.git("rev-parse", "HEAD").strip()
        result = self.probe("--test", "sums", old, "crates/compiler-tests/tests/m5/foo.rs", FAKE_RECORDS=RECORDS)
        self.assertEqual(result.returncode, 2)
        self.assertIn("has no re-pin report mode", result.stderr)
        self.assertFalse(self.log.exists())

    def test_a_file_outside_the_test_binaries_is_refused(self):
        self.write("README.md", "x\n")
        result = self.probe("--test", "sums", self.parent, "README.md")
        self.assertEqual(result.returncode, 2)
        self.assertIn("is not under crates/compiler-tests/tests/", result.stderr)
        self.assertFalse(self.log.exists())

    def test_a_missing_argument_prints_the_usage(self):
        result = self.probe("--test", "sums", self.parent)
        self.assertEqual(result.returncode, 2)
        self.assertIn("usage:", result.stderr)
        self.assertIn("--test <filter> <rev> <test file>", result.stderr)


if __name__ == "__main__":
    unittest.main()
