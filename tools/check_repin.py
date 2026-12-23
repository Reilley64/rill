"""Refuse a re-pin commit that changes a path outside the tests trees or has no message body.

A pin lives only in the tests tree that `repin.py` reads and rewrites, `crates/<repin.PACKAGE>/tests/**`
(`crates/compiler-tests/tests/**`); a number tuple in another crate's tests, a span in a CLI test for one, is not a pin.
A commit changes a pin when a hunk under that tree both removes and adds lines carrying pin literals and
the multiset of pin values on the removed lines differs from that on the added lines. A pin literal is a literal form
of `repin.py` (`LITERAL_FORMS`: a tuple, the `work:`, `entries:` and `max_depth:` fields, the `max_work:` limits) in a
`.rs` file, a numeric field of a `legacy-caps.tsv` row, or the digest of a `legacy-mir.tsv` row with the same key.
A tuple counts wherever it sits, square brackets included (`[1, 2, 3]`), except inside a string literal.
Limitation: the text alone does not separate a pin from another number triple, so a diagnostic span (line, column,
width) or a three-number array that a commit changes under `crates/compiler-tests/tests` is read as a pin, so the commit is held to the re-pin rules below.
Most pins are bare tuples in tables, with no helper or type on their line to tie them to, and `repin.py` finds a pin
by the values of a measured report, which this check has not: it reads the commit and runs no test.
A hunk that only adds pins, or moves or rewraps a pin with the same numbers, is not a re-pin.
Such a commit must change no path outside `crates/*/tests/**`, any crate's, and must have a message body.
The range is `--base`..`--head`; the head defaults to HEAD and the base to the merge base of `origin/main` and the head.
Merge commits are skipped. The checkout needs the full history of the base (`fetch-depth: 0`).
"""
import argparse
import collections
from pathlib import Path
import re
import subprocess
import sys

import repin

ROOT = Path(__file__).resolve().parents[1]
TESTS_TREE = re.compile(r"crates/[^/]+/tests/.+")
NUMBER = re.compile(r"\d[\d_]*")
LEXEME = re.compile(
    r"""(?P<skip>//[^\n]*|'(?:\\(?:u\{[^}]*\}|x[0-9a-fA-F]{2}|.)|[^'\\])')"""
    r"""|(?P<block>/\*)"""
    r"""|(?P<string>(?<!\w)[bc]?r(?P<hashes>\#*)"|")""",
    re.S)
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


def in_pin_tree(path):
    return path.startswith(f"crates/{repin.PACKAGE}/tests/")


def merge_base(root, base, head):
    result = run(root, "merge-base", base, head, check=False)
    if result.returncode:
        raise SystemExit(f"check_repin: no merge base of {base} and {head}. "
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
    for line in run(root, "diff", "-U0", "--no-color", "--no-ext-diff", "--src-prefix=a/", "--dst-prefix=b/", "-M", f"{commit}^", commit).stdout.splitlines():
        if line.startswith("diff --git "):
            old = new = None
            current = None
        elif current is None and line.startswith("--- "):
            old = None if line == "--- /dev/null" else line[6:].rstrip("\t")
        elif current is None and line.startswith("+++ "):
            new = None if line == "+++ /dev/null" else line[6:].rstrip("\t")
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


def block_comment_end(text, start):
    """The offset after the block comment that opens at `start`; block comments nest, and an unclosed one runs to the end."""
    depth, at = 1, start + 2
    while depth and at < len(text):
        if text.startswith("/*", at):
            depth, at = depth + 1, at + 2
        elif text.startswith("*/", at):
            depth, at = depth - 1, at + 2
        else:
            at += 1
    return at


def string_end(text, token):
    """The offset after the string literal whose opening is `token`, plain, byte, C or raw; an unclosed one runs to the end."""
    if token["hashes"] is not None:
        close = text.find('"' + token["hashes"], token.end())
        return len(text) if close < 0 else close + 1 + len(token["hashes"])
    at = token.end()
    while at < len(text) and text[at] != '"':
        at += 2 if text[at] == "\\" else 1
    return min(at + 1, len(text))


def outside_strings(text):
    """`text` with every string literal blanked; offsets and line breaks stay.

    The text is lexed as rustc lexes it: a line comment, a nested block comment and a character literal are skipped, so
    a quote in one opens no string, and a raw string of any number of `#` ends at its own closing quote and hashes."""
    chars = list(text)
    at = 0
    while token := LEXEME.search(text, at):
        if token["block"]:
            at = block_comment_end(text, token.start())
        elif token["skip"]:
            at = token.end()
        else:
            at = string_end(text, token)
            chars[token.start():at] = re.sub(r"[^\n]", " ", text[token.start():at])
    return "".join(chars)


def pin_values_by_line(text):
    """Map a 1-based line number to the values of the numbers on it that sit in a pin literal of `repin.LITERAL_FORMS`."""
    by_line = {}
    pins_only = outside_strings(text)
    for form, pattern, slots in repin.LITERAL_FORMS:
        for match in pattern.finditer(pins_only if form == "tuple" else text):
            for slot in slots:
                start, end = match.span(slot + 1)
                by_line.setdefault(text.count("\n", 0, start) + 1, []).append(repin.number(match[slot + 1]))
    return by_line


def rust_pin_change(old_text, new_text, file_hunks):
    """The first added line of a hunk whose removed and added lines both carry pin values that differ as multisets, else None."""
    old_pins, new_pins = pin_values_by_line(old_text), pin_values_by_line(new_text)
    for removed, added in file_hunks:
        removed_values = collections.Counter(value for number, _ in removed for value in old_pins.get(number, ()))
        added_values = collections.Counter(value for number, _ in added for value in new_pins.get(number, ()))
        if removed_values and added_values and removed_values != added_values:
            return next(number for number, _ in added if number in new_pins)
    return None


def table_rows(text):
    return {tuple(line.split("\t")) for line in text.splitlines() if line and not line.startswith("#")}


def table_pin_change(name, old_text, new_text):
    """The key of the first row of a legacy table whose numeric field (caps) or digest (MIR) differs, else None.

    A caps row is read by its key columns; a numeric field counts only where both rows have a number, so a row that
    changes its outcome only is not a pin and one that changes its outcome and a number together is."""
    old_rows, new_rows = table_rows(old_text), table_rows(new_text)
    mir = name == MIR_TABLE
    columns = MIR_KEY_COLUMNS if mir else CAPS_KEY_COLUMNS
    gone = collections.defaultdict(list)
    for row in old_rows - new_rows:
        gone[row[:columns]].append(row)
    def moved(old, new):
        if mir:
            return old[columns:] != new[columns:]
        return any(NUMBER.fullmatch(before) and NUMBER.fullmatch(after) and repin.number(before) != repin.number(after)
                   for before, after in zip(old[columns:], new[columns:]))

    for row in sorted(new_rows - old_rows):
        if any(moved(old, row) for old in gone.get(row[:columns], ())):
            return row[:columns]
    return None


def pin_change(root, commit, pairs):
    """Where the commit changes a pin under the tree `repin.py` reads, as `path:line` or `path: row`, else None."""
    file_hunks = hunks(root, commit)
    for old_path, new_path in pairs:
        if not (old_path and new_path and in_pin_tree(old_path) and in_pin_tree(new_path)):
            continue
        name = new_path.rsplit("/", 1)[-1]
        if name in (CAPS_TABLE, MIR_TABLE):
            row = table_pin_change(name, blob(root, f"{commit}^", old_path), blob(root, commit, new_path))
            if row:
                return f"{new_path}: row {' '.join(row)}"
        elif new_path.endswith(".rs") and (old_path, new_path) in file_hunks:
            found = rust_pin_change(blob(root, f"{commit}^", old_path), blob(root, commit, new_path), file_hunks[(old_path, new_path)])
            if found is not None:
                return f"{new_path}:{found}"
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
    parser.add_argument("--base", help="the commit before the range; default is the merge base of origin/main and the head")
    parser.add_argument("--head", default="HEAD", help="the last commit of the range; default is HEAD")
    options = parser.parse_args(argv)
    root = Path(root)

    head = run(root, "rev-parse", options.head).stdout.strip()
    base = run(root, "rev-parse", options.base).stdout.strip() if options.base else merge_base(root, "origin/main", options.head)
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
