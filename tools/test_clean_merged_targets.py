import os
from pathlib import Path
import subprocess
import tempfile
import unittest

import clean_merged_targets as clean

NOW = 1_800_000_000
OLD = NOW - 2 * 60 * 60
FRESH = NOW - 5 * 60


def git(repo, *args):
    environment = {
        **os.environ,
        "GIT_AUTHOR_NAME": "t",
        "GIT_AUTHOR_EMAIL": "t@example.com",
        "GIT_COMMITTER_NAME": "t",
        "GIT_COMMITTER_EMAIL": "t@example.com",
    }
    return subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True, text=True, env=environment).stdout.strip()


def build(path, age, payload=b"x" * 100):
    target = Path(path) / "target"
    (target / "debug").mkdir(parents=True)
    (target / "debug" / "artifact").write_bytes(payload)
    for entry in (target / "debug" / "artifact", target / "debug", target):
        os.utime(entry, (age, age))
    return target


class CleanMergedTargetsTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        git(self.root, "init", "--bare", "-b", "main", "origin.git")
        self.repo = self.root / "repo"
        git(self.root, "clone", "-q", str(self.root / "origin.git"), "repo")
        git(self.repo, "checkout", "-q", "-b", "main")
        git(self.repo, "commit", "-q", "--allow-empty", "-m", "first")
        git(self.repo, "push", "-q", "origin", "main")
        self.output = []

    def worktree(self, name, *options, base="origin/main"):
        path = self.root / name
        git(self.repo, "worktree", "add", "-q", str(path), *options, base)
        return path

    def commit(self, path):
        git(path, "commit", "-q", "--allow-empty", "-m", "work")

    def run_clean(self):
        return clean.clean(self.repo, now=NOW, out=self.output.append)

    def test_a_merged_worktree_loses_its_target_and_reports_path_and_bytes(self):
        path = self.worktree("merged", "-b", "merged")
        target = build(path, OLD, b"x" * 300)
        self.assertEqual(self.run_clean(), 300)
        self.assertFalse(target.exists())
        self.assertIn(f"removed {target}: 300 bytes", self.output)
        self.assertTrue(path.is_dir())

    def test_an_unmerged_worktree_keeps_its_target(self):
        path = self.worktree("unmerged", "-b", "unmerged")
        self.commit(path)
        target = build(path, OLD)
        self.assertEqual(self.run_clean(), 0)
        self.assertTrue(target.is_dir())
        self.assertFalse(any(line.startswith(("removed", "skipped")) for line in self.output))

    def test_a_detached_merged_head_loses_its_target(self):
        target = build(self.worktree("detached", "--detach"), OLD)
        self.run_clean()
        self.assertFalse(target.exists())

    def test_a_head_merged_only_into_an_integration_branch_loses_its_target(self):
        git(self.repo, "push", "-q", "origin", "main:refs/heads/integration/next")
        path = self.worktree("integrated", "-b", "integrated")
        self.commit(path)
        git(path, "push", "-q", "origin", "integrated:refs/heads/integration/next")
        git(self.repo, "fetch", "-q", "origin")
        target = build(path, OLD)
        self.run_clean()
        self.assertFalse(target.exists())

    def test_a_recently_written_target_is_skipped_and_listed(self):
        target = build(self.worktree("fresh", "-b", "fresh"), OLD)
        os.utime(target / "debug", (FRESH, FRESH))
        self.assertEqual(self.run_clean(), 0)
        self.assertTrue(target.is_dir())
        self.assertIn(f"skipped {target}: written 5 minutes ago", self.output)

    def test_a_recent_child_of_target_is_skipped(self):
        target = build(self.worktree("child", "-b", "child"), OLD)
        os.utime(target / "debug", (FRESH, FRESH))
        os.utime(target, (OLD, OLD))
        self.run_clean()
        self.assertTrue(target.is_dir())

    def test_a_fresh_file_deep_under_target_is_skipped_and_listed(self):
        target = build(self.worktree("deep", "-b", "deep"), OLD)
        deps = target / "debug" / "deps"
        deps.mkdir()
        (deps / "libnew.rlib").write_bytes(b"x")
        os.utime(deps / "libnew.rlib", (FRESH, FRESH))
        for entry in (deps, target / "debug", target):
            os.utime(entry, (OLD, OLD))
        self.assertEqual(self.run_clean(), 0)
        self.assertTrue(target.is_dir())
        self.assertIn(f"skipped {target}: written 5 minutes ago", self.output)

    def test_a_symlink_under_target_is_not_followed_when_reading_the_newest_write(self):
        target = build(self.worktree("linked", "-b", "linked"), OLD)
        outside = self.root / "outside"
        outside.mkdir()
        (outside / "fresh").write_bytes(b"x")
        os.utime(outside / "fresh", (FRESH, FRESH))
        (target / "debug" / "link").symlink_to(outside)
        os.utime(target / "debug" / "link", (OLD, OLD), follow_symlinks=False)
        os.utime(target / "debug", (OLD, OLD))
        self.run_clean()
        self.assertFalse(target.exists())
        self.assertTrue((outside / "fresh").is_file())

    def test_a_worktree_on_an_unborn_branch_is_skipped_and_listed_and_the_run_goes_on(self):
        unborn = self.worktree("unborn", "--detach")
        git(unborn, "checkout", "-q", "--orphan", "unborn")
        unborn_target = build(unborn, OLD)
        merged_target = build(self.worktree("merged", "-b", "merged"), OLD, b"x" * 40)
        self.assertEqual(self.run_clean(), 40)
        self.assertTrue(unborn_target.is_dir())
        self.assertFalse(merged_target.exists())
        self.assertIn(f"skipped {unborn_target}: HEAD does not resolve", self.output)

    def test_the_main_worktree_keeps_its_target(self):
        target = build(self.repo, OLD)
        self.worktree("other", "-b", "other")
        self.assertEqual(self.run_clean(), 0)
        self.assertTrue(target.is_dir())

    def test_a_worktree_without_a_target_is_ignored(self):
        self.worktree("bare-of-build", "-b", "bare-of-build")
        self.assertEqual(self.run_clean(), 0)
        self.assertEqual(self.output, ["freed 0 bytes from 0 worktree(s)"])

    def test_the_run_ends_with_the_total_freed(self):
        build(self.worktree("one", "-b", "one"), OLD, b"x" * 10)
        build(self.worktree("two", "-b", "two"), OLD, b"x" * 20)
        self.assertEqual(self.run_clean(), 30)
        self.assertEqual(self.output[-1], "freed 30 bytes from 2 worktree(s)")


if __name__ == "__main__":
    unittest.main()
