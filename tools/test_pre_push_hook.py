import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import textwrap
import unittest

HOOKS = Path(__file__).resolve().parent.parent / ".githooks"

FAKE_MISE = textwrap.dedent('''\
    #!/bin/sh
    echo "$*" >> "$FAKE_MISE_LOG"
    case "$1" in
        run)
            exit "${FAKE_DOCS_STATUS:-0}"
            ;;
        exec)
            shift 2
            echo "$PWD TMPDIR=$TMPDIR CARGO_TARGET_DIR=${CARGO_TARGET_DIR-unset}" >> "$FAKE_MISE_EXEC"
            if [ -n "$FAKE_MISE_REAL" ]; then
                exec "$@"
            fi
            exit "${FAKE_BUILD_STATUS:-0}"
            ;;
    esac
    exit 2
    ''')

LIB = "pub mod helper;\npub mod extra;\n"
HELPER = "pub fn helper(x: u32) -> u32 {\n    x\n}\n"
EXTRA = "pub fn extra() -> u32 {\n    0\n}\n"


class PrePushHookTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.work = root / "work"
        self.remote = root / "remote.git"
        self.log = root / "mise.log"
        self.exec_log = root / "mise-exec.log"
        bin_dir = root / "bin"
        bin_dir.mkdir()
        mise = bin_dir / "mise"
        mise.write_text(FAKE_MISE)
        mise.chmod(0o755)
        self.env = {
            **os.environ,
            "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}",
            "FAKE_MISE_LOG": str(self.log),
            "FAKE_MISE_EXEC": str(self.exec_log),
            "GIT_CONFIG_GLOBAL": os.devnull,
            "GIT_CONFIG_SYSTEM": os.devnull,
            "GIT_AUTHOR_NAME": "t",
            "GIT_AUTHOR_EMAIL": "t@example.com",
            "GIT_COMMITTER_NAME": "t",
            "GIT_COMMITTER_EMAIL": "t@example.com",
            "CARGO_TARGET_DIR": str(root / "target"),
        }
        self.env.pop("FAKE_MISE_REAL", None)
        self.work.mkdir()
        subprocess.run(["git", "init", "-q", "--bare", "-b", "main", str(self.remote)], check=True, env=self.env)
        self.git("init", "-q", "-b", "main")
        self.git("config", "core.hooksPath", str(HOOKS))
        self.git("remote", "add", "origin", str(self.remote))
        self.write("Cargo.toml", '[package]\nname = "sample"\nversion = "0.0.0"\nedition = "2021"\n\n[workspace]\n')
        self.write("src/lib.rs", LIB)
        self.write("src/helper.rs", HELPER)
        self.write("src/extra.rs", EXTRA)
        subprocess.run(["cargo", "generate-lockfile"], cwd=self.work, env=self.env, check=True, capture_output=True)
        self.commit("base")
        self.git("push", "-q", "origin", "main")
        self.log.unlink(missing_ok=True)
        self.exec_log.unlink(missing_ok=True)

    def git(self, *args, check=True):
        return subprocess.run(["git", *args], cwd=self.work, env=self.env, check=check, capture_output=True, text=True)

    def write(self, name, text):
        path = self.work / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def commit(self, message):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)

    def mise_calls(self):
        return self.log.read_text().splitlines() if self.log.exists() else []

    def build_places(self):
        return [line.split(" ", 1)[0] for line in self.exec_log.read_text().splitlines()] if self.exec_log.exists() else []

    def builds(self):
        return [call for call in self.mise_calls() if call.startswith("exec")]

    def push(self, *refspec):
        return self.git("push", "origin", *refspec, check=False)

    def remote_has(self, branch):
        probe = subprocess.run(
            ["git", "rev-parse", "--verify", "-q", f"refs/heads/{branch}"],
            cwd=self.remote, env=self.env, capture_output=True,
        )
        return probe.returncode == 0

    def merge_main_into_topic(self):
        self.git("checkout", "-q", "-b", "topic")
        self.write("src/extra.rs", "pub fn extra() -> u32 {\n    1\n}\n")
        self.commit("topic")
        self.git("checkout", "-q", "main")
        self.write("src/helper.rs", "pub fn helper(x: u32, y: u32) -> u32 {\n    x + y\n}\n")
        self.commit("main")
        self.git("checkout", "-q", "topic")
        self.git("merge", "-q", "--no-ff", "-m", "merge main", "main")

    def test_a_new_branch_with_a_merge_runs_the_build(self):
        self.merge_main_into_topic()
        pushed = self.push("topic")
        self.assertEqual(pushed.returncode, 0, pushed.stderr)
        self.assertEqual(self.builds(), ["exec -- cargo check --locked --no-default-features --workspace --all-targets"])
        self.assertTrue(self.remote_has("topic"))

    def test_a_new_branch_without_a_merge_does_not_run_the_build(self):
        self.git("checkout", "-q", "-b", "topic")
        self.write("src/extra.rs", "pub fn extra() -> u32 {\n    1\n}\n")
        self.commit("topic")
        pushed = self.push("topic")
        self.assertEqual(pushed.returncode, 0, pushed.stderr)
        self.assertEqual(self.builds(), [])
        self.assertEqual(self.mise_calls(), ["run check:docs"])

    def test_an_update_whose_new_commits_hold_a_merge_runs_the_build(self):
        self.git("checkout", "-q", "-b", "topic")
        self.write("src/extra.rs", "pub fn extra() -> u32 {\n    1\n}\n")
        self.commit("topic")
        self.assertEqual(self.push("topic").returncode, 0)
        self.log.unlink()
        self.git("checkout", "-q", "main")
        self.write("src/helper.rs", "pub fn helper(x: u32, y: u32) -> u32 {\n    x + y\n}\n")
        self.commit("main")
        self.git("checkout", "-q", "topic")
        self.git("merge", "-q", "--no-ff", "-m", "merge main", "main")
        self.assertEqual(self.push("topic").returncode, 0)
        self.assertEqual(len(self.builds()), 1)

    def test_an_update_after_a_merge_already_on_the_remote_does_not_run_the_build(self):
        self.merge_main_into_topic()
        self.assertEqual(self.push("topic").returncode, 0)
        self.log.unlink()
        self.write("src/extra.rs", "pub fn extra() -> u32 {\n    2\n}\n")
        self.commit("more")
        self.assertEqual(self.push("topic").returncode, 0)
        self.assertEqual(self.builds(), [])

    def test_a_new_branch_whose_merge_is_on_another_remote_ref_does_not_run_the_build(self):
        self.merge_main_into_topic()
        self.assertEqual(self.push("topic").returncode, 0)
        self.git("fetch", "-q", "origin")
        self.log.unlink()
        self.assertEqual(self.push("topic:copy").returncode, 0)
        self.assertEqual(self.builds(), [])

    def test_a_deletion_does_not_run_the_build(self):
        self.merge_main_into_topic()
        self.assertEqual(self.push("topic").returncode, 0)
        self.log.unlink()
        pushed = self.push(":topic")
        self.assertEqual(pushed.returncode, 0, pushed.stderr)
        self.assertEqual(self.builds(), [])
        self.assertFalse(self.remote_has("topic"))

    def test_a_failing_build_refuses_the_push(self):
        self.merge_main_into_topic()
        self.env["FAKE_BUILD_STATUS"] = "1"
        pushed = self.push("topic")
        self.assertNotEqual(pushed.returncode, 0)
        self.assertEqual(len(self.builds()), 1)
        self.assertFalse(self.remote_has("topic"))

    def test_a_failing_docs_check_refuses_the_push_before_any_build(self):
        self.merge_main_into_topic()
        self.env["FAKE_DOCS_STATUS"] = "1"
        pushed = self.push("topic")
        self.assertNotEqual(pushed.returncode, 0)
        self.assertEqual(self.builds(), [])
        self.assertFalse(self.remote_has("topic"))

    def test_a_merge_whose_tree_does_not_compile_is_refused_by_a_real_cargo(self):
        self.assertIsNotNone(shutil.which("cargo"))
        self.git("checkout", "-q", "-b", "topic")
        self.write("src/extra.rs", "pub fn extra() -> u32 {\n    crate::helper::helper(1)\n}\n")
        self.commit("topic calls helper with one argument")
        self.git("checkout", "-q", "main")
        self.write("src/helper.rs", "pub fn helper(x: u32, y: u32) -> u32 {\n    x + y\n}\n")
        self.commit("main gives helper a second argument")
        self.git("checkout", "-q", "topic")
        merged = self.git("merge", "-q", "--no-ff", "-m", "merge main", "main", check=False)
        self.assertEqual(merged.returncode, 0, merged.stdout + merged.stderr)
        self.env["FAKE_MISE_REAL"] = "1"
        pushed = self.push("topic")
        self.assertNotEqual(pushed.returncode, 0)
        self.assertIn("this function takes 2 arguments but 1 argument was supplied", pushed.stderr)
        self.assertFalse(self.remote_has("topic"))

    def test_a_merge_whose_tree_compiles_is_pushed_by_a_real_cargo(self):
        self.merge_main_into_topic()
        self.env["FAKE_MISE_REAL"] = "1"
        pushed = self.push("topic")
        self.assertEqual(pushed.returncode, 0, pushed.stderr)
        self.assertTrue(self.remote_has("topic"))

    def clone_of_the_remote(self, name):
        clone = Path(self.remote).parent / name
        subprocess.run(["git", "clone", "-q", str(self.remote), str(clone)], check=True, env=self.env, capture_output=True)
        return clone

    def remote_moves_on_without_the_local_repository(self, branch):
        other = self.clone_of_the_remote("other")
        for command in (["checkout", "-q", "-B", branch, "origin/main"], ["commit", "-q", "--allow-empty", "-m", "elsewhere"],
                        ["push", "-q", "-f", "origin", branch]):
            subprocess.run(["git", *command], cwd=other, env=self.env, check=True, capture_output=True)

    def test_a_force_push_over_a_remote_commit_that_is_not_local_is_not_refused(self):
        self.remote_moves_on_without_the_local_repository("topic")
        self.git("checkout", "-q", "-b", "topic")
        self.write("src/extra.rs", "pub fn extra() -> u32 {\n    1\n}\n")
        self.commit("topic")
        pushed = self.git("push", "--force", "origin", "topic", check=False)
        self.assertEqual(pushed.returncode, 0, pushed.stderr)
        self.assertEqual(self.builds(), [])
        self.assertTrue(self.remote_has("topic"))

    def test_a_force_push_over_a_remote_commit_that_is_not_local_checks_the_range_of_a_new_branch(self):
        self.remote_moves_on_without_the_local_repository("topic")
        self.merge_main_into_topic()
        pushed = self.git("push", "--force", "origin", "topic", check=False)
        self.assertEqual(pushed.returncode, 0, pushed.stderr)
        self.assertEqual(len(self.builds()), 1)

    def test_the_hook_passes_shellcheck_without_a_suppression(self):
        text = (HOOKS / "pre-push").read_text()
        self.assertNotIn("shellcheck disable", text)
        if shutil.which("shellcheck") is None:
            self.skipTest("shellcheck is not installed")
        checked = subprocess.run(["shellcheck", str(HOOKS / "pre-push")], capture_output=True, text=True)
        self.assertEqual(checked.returncode, 0, checked.stdout)

    def test_a_clean_push_of_the_checked_out_commit_builds_in_place(self):
        self.merge_main_into_topic()
        self.assertEqual(self.push("topic").returncode, 0)
        self.assertEqual([Path(place).resolve() for place in self.build_places()], [self.work.resolve()])

    def test_a_push_of_another_branch_builds_that_branch_in_a_detached_worktree_under_target(self):
        self.merge_main_into_topic()
        self.git("checkout", "-q", "main")
        pushed = self.push("topic")
        self.assertEqual(pushed.returncode, 0, pushed.stderr)
        (place,) = self.build_places()
        self.assertTrue(Path(place).resolve().is_relative_to((self.work / "target").resolve()), place)
        self.assertFalse(Path(place).exists())
        self.assertEqual(self.git("worktree", "list", "--porcelain").stdout.count("worktree "), 1)

    def test_a_push_with_uncommitted_edits_builds_the_pushed_commit_in_a_detached_worktree(self):
        self.merge_main_into_topic()
        self.write("src/extra.rs", "this does not compile\n")
        pushed = self.push("topic")
        self.assertEqual(pushed.returncode, 0, pushed.stderr)
        (place,) = self.build_places()
        self.assertNotEqual(Path(place).resolve(), self.work.resolve())
        self.assertTrue(Path(place).resolve().is_relative_to((self.work / "target").resolve()), place)
        self.assertEqual((self.work / "src/extra.rs").read_text(), "this does not compile\n")

    def test_a_push_with_an_untracked_file_builds_in_a_detached_worktree(self):
        self.merge_main_into_topic()
        self.write("notes.txt", "not committed\n")
        self.assertEqual(self.push("topic").returncode, 0)
        (place,) = self.build_places()
        self.assertNotEqual(Path(place).resolve(), self.work.resolve())

    def test_the_worktree_is_removed_when_the_build_fails(self):
        self.merge_main_into_topic()
        self.git("checkout", "-q", "main")
        self.env["FAKE_BUILD_STATUS"] = "1"
        self.assertNotEqual(self.push("topic").returncode, 0)
        (place,) = self.build_places()
        self.assertFalse(Path(place).exists())
        self.assertEqual(self.git("worktree", "list", "--porcelain").stdout.count("worktree "), 1)

    def test_a_merge_pushed_from_another_checkout_is_what_a_real_cargo_checks(self):
        self.git("checkout", "-q", "-b", "topic")
        self.write("src/extra.rs", "pub fn extra() -> u32 {\n    crate::helper::helper(1)\n}\n")
        self.commit("topic calls helper with one argument")
        self.git("checkout", "-q", "main")
        self.write("src/helper.rs", "pub fn helper(x: u32, y: u32) -> u32 {\n    x + y\n}\n")
        self.commit("main gives helper a second argument")
        self.git("checkout", "-q", "topic")
        self.git("merge", "-q", "--no-ff", "-m", "merge main", "main")
        self.git("checkout", "-q", "main")
        self.env["FAKE_MISE_REAL"] = "1"
        pushed = self.push("topic")
        self.assertNotEqual(pushed.returncode, 0)
        self.assertIn("this function takes 2 arguments but 1 argument was supplied", pushed.stderr)
        self.assertFalse(self.remote_has("topic"))

    def test_the_build_gets_a_tmpdir_under_target_and_the_callers_target_directory(self):
        self.merge_main_into_topic()
        self.assertEqual(self.push("topic").returncode, 0)
        (line,) = self.exec_log.read_text().splitlines()
        _place, tmpdir, target = line.split(" ")
        self.assertEqual(Path(tmpdir.removeprefix("TMPDIR=")).resolve().parent, (self.work / "target").resolve())
        self.assertEqual(target, f"CARGO_TARGET_DIR={self.env['CARGO_TARGET_DIR']}")

    def test_a_build_without_a_target_directory_in_the_environment_gets_none(self):
        self.merge_main_into_topic()
        del self.env["CARGO_TARGET_DIR"]
        self.assertEqual(self.push("topic").returncode, 0)
        self.assertTrue(self.exec_log.read_text().strip().endswith("CARGO_TARGET_DIR=unset"))


if __name__ == "__main__":
    unittest.main()
