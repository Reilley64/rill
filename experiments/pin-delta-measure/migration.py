"""Whole-graph and typed pins per file on a revision (default: origin/integration/m6-upkeep-2), by the same extractor and labels as the replay.
usage: migration.py [rev]"""
import collections, json, re, subprocess, sys
import assign
from rows import extract
from replay import git
rev = sys.argv[1] if len(sys.argv) > 1 else "origin/integration/m6-upkeep-2"
names = git("ls-tree", "-r", "--name-only", rev, "--", "crates/compiler-tests/tests").split()
per = collections.defaultdict(collections.Counter); tot = collections.Counter(); tsv = collections.Counter()
for f in names:
    if not f.endswith((".rs", ".tsv")): continue
    t = git("show", f"{rev}:{f}")
    for s, e, tr, kind in extract(t):
        w, en, d = tr
        before = " ".join(t[max(0, s - 160):s].split())
        r = {"new": tr, "kind": kind, "before": before}
        cls = assign.classify(r)
        if cls == "legacy-caps.tsv":
            if en >= 40000 and w >= 300000: tsv["typed"] += 1
            elif w >= 100000 and en >= 3000: tsv["graph"] += 1
            continue
        if cls in ("typed", "graph"): per[f][cls] += 1; tot[cls] += 1
        elif cls == "old/parent cap" and ((en >= 40000 and w >= 300000) or (w >= 100000 and en >= 3000)): tot["old/parent (kept absolute)"] += 1
json.dump({f: dict(c) for f, c in per.items()}, open("migration-per-file.json", "w"), indent=1)
print(rev, "files with typed or graph pins:", len(per), "typed rows", tot["typed"], "graph rows", tot["graph"], "| old/parent literals of that size, left alone:", tot["old/parent (kept absolute)"], "| legacy-caps.tsv rows:", dict(tsv))
fam = collections.defaultdict(lambda: collections.Counter())
for f, c in per.items():
    top = f.split("tests/")[-1]; parts = top.split("/"); family = (parts[1] if parts[0] == "m5" and len(parts) > 2 else parts[-1]).replace(".rs", "")
    fam[family].update(c); fam[family]["files"] += 1
for k, c in sorted(fam.items(), key=lambda kv: -(kv[1]["typed"] + kv[1]["graph"])): print(f"  family {k:30} files {c['files']:3} typed {c['typed']:4} graph {c['graph']:4}")
for f, c in sorted(per.items(), key=lambda kv: -(kv[1]["typed"] + kv[1]["graph"])): print(f"  {f.split('tests/')[-1]:60} typed {c['typed']:4} graph {c['graph']:4}")
