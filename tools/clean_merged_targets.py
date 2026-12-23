"""Remove target/ from the linked worktrees of this repository whose work is merged.

A linked worktree counts as merged when its HEAD commit is an ancestor of origin/main or of an
origin/integration/* branch. The main worktree is never touched. A target/ with a file or directory
written anywhere under it within the last 60 minutes is skipped and listed, because a worktree just
branched from an integration tip counts as merged while its build runs. A worktree whose HEAD does not
resolve (an unborn branch) is skipped and listed.
"""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
RECENT_SECONDS = 60 * 60
MERGED_REFS = ("refs/remotes/origin/main", "refs/remotes/origin/integration/")


def git(repo, *args, check=True):
    return subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True, check=check)


def linked_worktrees(repo):
    entries = []
    for block in git(repo, "worktree", "list", "--porcelain").stdout.split("\n\n"):
        fields = dict(line.partition(" ")[::2] for line in block.strip().splitlines())
        if "worktree" in fields:
            entries.append((Path(fields["worktree"]), "bare" in fields or "prunable" in fields))
    return [path for path, unusable in entries[1:] if not unusable]


def merged_into_origin(repo, commit):
    refs = git(repo, "for-each-ref", "--format=%(refname)", *MERGED_REFS).stdout.split()
    return any(git(repo, "merge-base", "--is-ancestor", commit, ref, check=False).returncode == 0 for ref in refs)


def entries(target):
    yield target, target.lstat()
    for directory, names, files in os.walk(target):
        for name in names + files:
            path = Path(directory, name)
            try:
                yield path, path.lstat()
            except FileNotFoundError:
                continue


def last_written(target):
    return max(info.st_mtime for _, info in entries(target))


def size(target):
    total, seen = 0, set()
    for path, info in entries(target):
        if path.is_symlink() or not path.is_dir():
            if (info.st_dev, info.st_ino) not in seen:
                seen.add((info.st_dev, info.st_ino))
                total += info.st_size
    return total


def clean(repo, now=None, out=print):
    now = time.time() if now is None else now
    freed = removed = 0
    for worktree in linked_worktrees(repo):
        target = worktree / "target"
        if target.is_symlink() or not target.is_dir():
            continue
        resolved = git(worktree, "rev-parse", "--verify", "HEAD", check=False)
        if resolved.returncode:
            out(f"skipped {target}: HEAD does not resolve")
            continue
        if not merged_into_origin(repo, resolved.stdout.strip()):
            continue
        age = now - last_written(target)
        if age < RECENT_SECONDS:
            out(f"skipped {target}: written {int(age // 60)} minutes ago")
            continue
        bytes_freed = size(target)
        shutil.rmtree(target)
        out(f"removed {target}: {bytes_freed} bytes")
        freed += bytes_freed
        removed += 1
    out(f"freed {freed} bytes from {removed} worktree(s)")
    return freed


def main():
    argparse.ArgumentParser(description=__doc__.splitlines()[0]).parse_args()
    clean(ROOT)
    return 0


if __name__ == "__main__":
    sys.exit(main())
