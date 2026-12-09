"""Refuse a re-pin commit that changes a path outside the tests trees or has no message body.

A commit changes a pin when a hunk under `crates/*/tests/**` removes a line and adds a line that are equal once
their numbers are masked and differ in a pin literal: a literal form of `repin.py` (`LITERAL_FORMS`: a tuple, the
`work:`, `entries:` and `max_depth:` fields, the `max_work:` limits) in a `.rs` file, a numeric field of a
`legacy-caps.tsv` row, or the digest of a `legacy-mir.tsv` row with the same key. Adding a pin is not a re-pin.
Such a commit must change no path outside `crates/*/tests/**` and must have a message body.
The range is `--base`..`--head`; the base defaults to the merge base of `origin/main` and HEAD and the head to HEAD.
Merge commits are skipped. The checkout needs the full history of the base (`fetch-depth: 0`).
"""
import argparse
from pathlib import Path
import re
import subprocess
import sys

import repin

ROOT = Path(__file__).resolve().parents[1]
TESTS_TREE = re.compile(r"crates/[^/]+/tests/.+")
NUMBER = re.compile(r"\d[\d_]*")
HUNK = re.compile(r"@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")
CAPS_TABLE = "legacy-caps.tsv"
MIR_TABLE = "legacy-mir.tsv"
CAPS_KEY_COLUMNS = 4
MIR_KEY_COLUMNS = 3


def run(root, *args, check=True):
    result = subprocess.run(["git", "-C", str(root), "-c", "core.quotePath=false", *args], capture_output=True, text=True)
    if check and result.returncode:
        raise SystemExit(f"check_repin: git {' '.join(args)} failed: {result.stderr.strip()}")
    return result


def blob(root, commit, path):
    result = run(root, "show", f"{commit}:{path}", check=False)
    return result.stdout if result.returncode == 0 else ""


def in_tests_tree(path):
    return bool(TESTS_TREE.fullmatch(path))


def merge_base(root, base):
    result = run(root, "merge-base", base, "HEAD", check=False)
    if result.returncode:
        raise SystemExit(f"check_repin: no merge base of {base} and HEAD. "
                         f"Fetch the full history of the base, for example `fetch-depth: 0` in actions/checkout. "
                         f"{result.stderr.strip()}")
    return result.stdout.strip()


def changed_paths(root, commit):
    """Every path a commit changes, both sides of a rename, as (old path, new path) pairs; a missing side is None."""
    pairs = []
    for line in run(root, "diff", "--name-status", "-M", f"{commit}^", commit).stdout.splitlines():
        status, *paths = line.split("\t")
        pairs.append((paths[0], paths[-1]) if status[0] in "RC" else
                     (None, paths[0]) if status == "A" else (paths[0], None) if status == "D" else (paths[0], paths[0]))
    return pairs


def hunks(root, commit):
    """Map (old path, new path) to its hunks of `git diff -U0`: a list of (removed, added), each a list of (line number, text)."""
    found = {}
    old = new = current = None
    for line in run(root, "diff", "-U0", "--no-color", "--no-ext-diff", "-M", f"{commit}^", commit).stdout.splitlines():
        if line.startswith("diff --git "):
            old = new = None
            current = None
        elif current is None and line.startswith("--- "):
            old = None if line == "--- /dev/null" else line[6:]
        elif current is None and line.startswith("+++ "):
            new = None if line == "+++ /dev/null" else line[6:]
        elif line.startswith("@@"):
            start = HUNK.match(line)
            current = found.setdefault((old, new), [])
            current.append(([], []))
            removed_at, added_at = int(start[1]), int(start[3])
        elif current is not None and line.startswith("-"):
            current[-1][0].append((removed_at, line[1:]))
            removed_at += 1
        elif current is not None and line.startswith("+"):
            current[-1][1].append((added_at, line[1:]))
            added_at += 1
    return found


def literal_slots(text):
    """The character ranges of the numbers that sit in a pin literal of `repin.LITERAL_FORMS`."""
    return [match.span(slot + 1)
            for _form, pattern, slots in repin.LITERAL_FORMS
            for match in pattern.finditer(text)
            for slot in slots]


def line_starts(text):
    starts, offset = [], 0
    for line in text.split("\n"):
        starts.append(offset)
        offset += len(line) + 1
    return starts


def rust_pin_change(old_text, new_text, file_hunks):
    """The first (old line, new line) pair that a hunk removes and adds with a number moved inside a pin literal, else None."""
    old_slots, new_slots = literal_slots(old_text), literal_slots(new_text)
    old_starts, new_starts = line_starts(old_text), line_starts(new_text)
    for removed, added in file_hunks:
        added_by_mask = {}
        for number, text in added:
            added_by_mask.setdefault(NUMBER.sub("#", text), []).append((number, text))
        for old_number, old_line in removed:
            for new_number, new_line in added_by_mask.get(NUMBER.sub("#", old_line), []):
                for before, after in zip(NUMBER.finditer(old_line), NUMBER.finditer(new_line)):
                    if before[0] == after[0]:
                        continue
                    at_old = old_starts[old_number - 1] + before.start()
                    at_new = new_starts[new_number - 1] + after.start()
                    if any(a <= at_old < b for a, b in old_slots) or any(a <= at_new < b for a, b in new_slots):
                        return old_number, new_number
    return None


def table_rows(text):
    return {tuple(line.split("\t")) for line in text.splitlines() if line and not line.startswith("#")}


def table_pin_change(name, old_text, new_text):
    """The key of the first row of a legacy table whose numeric field (caps) or digest (MIR) differs, else None."""
    old_rows, new_rows = table_rows(old_text), table_rows(new_text)

    def key(row):
        if name == MIR_TABLE:
            return row[:MIR_KEY_COLUMNS]
        return row[:CAPS_KEY_COLUMNS] + tuple(NUMBER.sub("#", cell) if NUMBER.fullmatch(cell) else cell
                                              for cell in row[CAPS_KEY_COLUMNS:])

    gone = {key(row) for row in old_rows - new_rows}
    for row in sorted(new_rows - old_rows):
        if key(row) in gone:
            return row[:MIR_KEY_COLUMNS if name == MIR_TABLE else CAPS_KEY_COLUMNS]
    return None


def pin_change(root, commit, pairs):
    """Where the commit changes a pin under a tests tree, as `path:line` or `path: row`, else None."""
    file_hunks = hunks(root, commit)
    for old_path, new_path in pairs:
        if not (old_path and new_path and in_tests_tree(old_path) and in_tests_tree(new_path)):
            continue
        name = new_path.rsplit("/", 1)[-1]
        if name in (CAPS_TABLE, MIR_TABLE):
            row = table_pin_change(name, blob(root, f"{commit}^", old_path), blob(root, commit, new_path))
            if row:
                return f"{new_path}: row {' '.join(row)}"
        elif new_path.endswith(".rs") and (old_path, new_path) in file_hunks:
            found = rust_pin_change(blob(root, f"{commit}^", old_path), blob(root, commit, new_path), file_hunks[(old_path, new_path)])
            if found:
                return f"{new_path}:{found[1]}"
    return None


def check_commit(root, commit):
    """The rules a commit breaks, as lines naming the rule; empty when it is not a re-pin or keeps both rules."""
    body = run(root, "log", "-1", "--format=%b", commit).stdout.strip()
    pairs = changed_paths(root, commit)
    outside = sorted({path for pair in pairs for path in pair if path and not in_tests_tree(path)})
    if body and not outside:
        return []
    where = pin_change(root, commit, pairs)
    if where is None:
        return []
    broken = []
    if outside:
        broken.append(f"changes a pin ({where}) and a path outside crates/*/tests/**: {', '.join(outside)}")
    if not body:
        broken.append(f"changes a pin ({where}) and has no message body")
    return broken


def main(argv=None, root=ROOT):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--base", help="the commit before the range; default is the merge base of origin/main and HEAD")
    parser.add_argument("--head", default="HEAD", help="the last commit of the range; default is HEAD")
    options = parser.parse_args(argv)
    root = Path(root)

    base = run(root, "rev-parse", options.base).stdout.strip() if options.base else merge_base(root, "origin/main")
    head = run(root, "rev-parse", options.head).stdout.strip()
    commits = run(root, "rev-list", "--no-merges", "--reverse", f"{base}..{head}").stdout.split()
    problems = []
    for commit in commits:
        broken = check_commit(root, commit)
        if broken:
            subject = run(root, "log", "-1", "--format=%s", commit).stdout.strip()
            problems.append(f"{commit[:8]} {subject}\n" + "".join(f"  {rule}\n" for rule in broken))
    if problems:
        print("".join(problems), file=sys.stderr)
        print(f"check_repin: {len(problems)} of {len(commits)} commit(s) break a re-pin rule. "
              "A re-pin commit changes only crates/*/tests/** and has a message body "
              "that gives the reason (docs/agents/compiler-metering.md, rule 11).", file=sys.stderr)
        return 1
    print(f"check_repin: {len(commits)} commit(s) in {base[:8]}..{head[:8]}: every re-pin keeps to the tests and has a body")
    return 0


if __name__ == "__main__":
    sys.exit(main())
