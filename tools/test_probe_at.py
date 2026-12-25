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
    } >> "$FAKE_MISE_LOG"
    exit 0
    ''')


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
        self.repo.mkdir()
        self.git("init", "-q", "-b", "main")
        self.git("commit", "-q", "--allow-empty", "-m", "before the probe")
        self.old = self.git("rev-parse", "HEAD").strip()
        self.write("crates/compiler-tests/tests/m5/probe.rs", "fn probe() {}\n")
        self.write("sources.rill", "sources\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "fixture")
        self.rev = self.git("rev-parse", "HEAD").strip()

    def git(self, *args):
        return subprocess.run(
            ["git", *args], cwd=self.repo, env=self.env, check=True, capture_output=True, text=True
        ).stdout

    def write(self, name, text):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def probe(self, *args):
        return subprocess.run(
            ["bash", str(SCRIPT), *args],
            cwd=self.repo,
            env=self.env,
            capture_output=True,
            text=True,
        )

    def test_a_missing_argument_prints_the_usage(self):
        result = self.probe()
        self.assertEqual(result.returncode, 2)
        self.assertIn("usage:", result.stderr)
        self.assertIn("tools/probe_at.sh <rev> <sources file>", result.stderr)

    def test_the_probe_runs_in_a_detached_worktree_with_its_own_target(self):
        result = self.probe(self.rev, "sources.rill")
        self.assertEqual(result.returncode, 0, result.stderr)
        log = dict(line.split(": ", 1) for line in self.log.read_text().splitlines())
        self.assertTrue(log["args"].startswith("run probe:m5 -- "))
        self.assertTrue(log["args"].endswith("/sources.rill"))
        worktree = Path(log["pwd"])
        self.assertEqual(worktree.parent.name, "worktrees")
        self.assertTrue(worktree.name.startswith("probe-at."))
        self.assertEqual(log["target"], f"{worktree}/target")
        self.assertFalse(worktree.exists(), "the worktree is removed on exit")
        self.assertEqual(self.git("worktree", "list").count("\n"), 1)

    def test_a_revision_without_a_probe_is_refused_before_anything_runs(self):
        result = self.probe(self.old, "sources.rill")
        self.assertEqual(result.returncode, 2)
        self.assertIn("has no probe", result.stderr)
        self.assertFalse(self.log.exists())


if __name__ == "__main__":
    unittest.main()
