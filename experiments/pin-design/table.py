"""Replay table: one row per re-pin commit, from replay.json (run replay.py first)."""
import json, collections, subprocess
from replay import COMMITS, git
D = json.load(open("replay.json"))
def dele(c):
    out = git("show", "--numstat", "--format=", c, "--", "crates/compiler-tests", "crates/compiler/tests")
    return sum(int(l.split("\t")[1]) for l in out.splitlines() if l.split("\t")[2].endswith((".rs", ".tsv")) and l.split("\t")[1] != "-")
tot = collections.Counter()
print("| commit | deleted lines | rows moved | files | delta clusters | (a) data rows, files | (b) rows if baseline = empty only | (b) rows if one baseline per load set | cluster summary |")
print("|---|--:|--:|--:|--:|---|--:|--:|--:|")
for c in COMMITS:
    rows = D[c]["rows"]; L = dele(c); R = len(rows); F = len({r["file"] for r in rows})
    cl = collections.Counter(tuple(b - a for a, b in zip(r["old"], r["new"])) for r in rows)
    big = [k for k, v in cl.items() if v >= 10]
    b_empty = R - (cl.most_common(1)[0][1] if cl else 0) + (1 if cl else 0)
    b_sets = len(big) + sum(v for k, v in cl.items() if v < 10)
    tot["L"] += L; tot["R"] += R; tot["big"] += L if c in ("5fea4852", "c41c97b0", "009e0163", "7e4f8eea", "d135ba57", "78690dae") else 0
    if R < 30:
        print(f"| {c} | {L} | {R} | {F} | {len(cl)} | small: same rows | - | - | - |")
    else:
        print(f"| {c} | {L} | {R} | {F} | {len(cl)} | {R} rows, 1 file | {b_empty} | {b_sets} | {len(cl)} |")
print(f"\ntotal deleted lines {tot['L']}; the six big commits {tot['big']} ({100*tot['big']/tot['L']:.0f}%); rows moved {tot['R']}")
