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


if __name__ == "__main__":
    unittest.main()
