"""Replay the re-pin commits against history. Reads git only; runs nothing.

For each commit and each changed test file, extract the pin rows (work, entries, depth) from the file before and after, align
them by position (difflib when rows were added or removed), and keep the rows whose triple moved. Each row is tagged:
  pin   an exact pin, or a literal one-short
  old   a literal whose preceding text names an old, parent or previous cap (kept by rule 2 and 11)
  tsv   a tab-separated row (legacy-caps.tsv and the digest tables)
"""
import collections, difflib, json, re, subprocess, sys

REPO = "/Users/reilley/.t3/projects/rill"
N = r"\d[\d_]*"
TUP = re.compile(rf"(?<![\w.])({N})[ \t]*,[ \t\r\n]*({N})[ \t]*,[ \t\r\n]*({N})(?![\w.])|(?<![\w.])({N})\t({N})\t({N})(?![\w.])")
LAB = re.compile(rf"\b(max_work|work|max_entries|entries|max_depth|depth)\s*[:=]\s*({N})")
OLD = re.compile(r"(?i)\b(old|parent|previous|pre_equality\w*|before)\b")

# The 19 re-pin commits, reconstructed (see report): 12 in the build, 7 in the fix pass (from 2026-12-08 11:20).
COMMITS = [
    "5fea4852", "c41c97b0", "72184191", "009e0163", "1f5f6b87", "37567914", "7e4f8eea", "39dcd55e",
    "d135ba57", "78690dae", "b2f64238", "86f824d9",
    "5351956d", "81f0e011", "a7722703", "54b32bbc", "d7a5cf1b", "c7760a1d", "a0f110e2",
]


def num(s):
    return int(s.replace("_", ""))


def git(*args):
    r = subprocess.run(["git", "-C", REPO, *args], capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else None


def extract(text):
    """[(triple, kind)] in file order."""
    found = []
    for m in TUP.finditer(text):
        g = [x for x in m.groups() if x is not None]
        kind = "tsv" if m.group(4) is not None else ("old" if OLD.search(text[max(0, m.start() - 90):m.start()]) else "pin")
        found.append((m.start(), tuple(num(x) for x in g), kind))
    lab, start = {}, None
    for m in LAB.finditer(text):
        k = m.group(1).replace("max_", "")
        if k in lab:
            lab, start = {}, None
        if not lab:
            start = m.start()
        lab[k] = num(m.group(2))
        if len(lab) == 3:
            kind = "old" if OLD.search(text[max(0, start - 90):start]) else "pin"
            found.append((start, (lab["work"], lab["entries"], lab["depth"]), kind))
            lab = {}
    found.sort()
    return [(t, k) for _, t, k in found]


def replay(commit):
    names = git("diff", "--name-only", commit + "^", commit, "--", "crates/compiler-tests", "crates/compiler/tests").split()
    moved = []
    for f in names:
        if not f.endswith((".rs", ".tsv")):
            continue
        a, b = git("show", f"{commit}^:{f}"), git("show", f"{commit}:{f}")
        if a is None or b is None:
            continue
        ra, rb = extract(a), extract(b)
        ta, tb = [t for t, _ in ra], [t for t, _ in rb]
        if len(ta) == len(tb):
            pairs = [(i, i) for i in range(len(ta))]
        else:
            pairs = []
            for tag, i1, i2, j1, j2 in difflib.SequenceMatcher(None, ta, tb, autojunk=False).get_opcodes():
                if tag in ("equal", "replace") and i2 - i1 == j2 - j1:
                    pairs += list(zip(range(i1, i2), range(j1, j2)))
        for i, j in pairs:
            if ta[i] != tb[j]:
                moved.append({"file": f, "old": ta[i], "new": tb[j], "kind": rb[j][1]})
    return moved


def diff_lines(commit):
    """(added, deleted) lines in test files: what a reviewer of the diff reads."""
    out = git("show", "--numstat", "--format=", commit, "--", "crates/compiler-tests", "crates/compiler/tests")
    a = d = 0
    for line in out.splitlines():
        x, y, f = line.split("\t")
        if f.endswith((".rs", ".tsv")) and x != "-":
            a += int(x)
            d += int(y)
    return a, d


def delta(row):
    return tuple(b - a for a, b in zip(row["old"], row["new"]))


if __name__ == "__main__":
    out = {}
    for c in sys.argv[1:] or COMMITS:
        rows = replay(c)
        out[c] = {"rows": rows, "lines": diff_lines(c), "subject": git("log", "-1", "--format=%ad %s", "--date=short", c).strip()[:100]}
        cl = collections.Counter(delta(r) for r in rows)
        print(c, len(rows), "rows,", len({r["file"] for r in rows}), "files,", len(cl), "clusters,", dict(collections.Counter(r["kind"] for r in rows)), cl.most_common(2), file=sys.stderr)
    json.dump(out, open("replay.json", "w"))
