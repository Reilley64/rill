"""Which revision still holds the old pins? Probe the validated fixtures at candidate revisions; count those that read as their old pin.
usage: findpre.py <commit> <rev>..."""
import json, subprocess, sys, compare
c = sys.argv[1]; meta = json.load(open(f"meta-{c}.json"))
for rev in sys.argv[2:]:
    out = f"logs/findpre-{c}-{rev}.txt"
    r = subprocess.run(["./probe.sh", rev, f"sources-{c}-valid.txt", out], capture_output=True, text=True)
    if r.returncode: print(rev, "probe failed", r.stderr[-300:]); continue
    d = compare.load(out); n_old = n_new = n = 0; other = []
    for name, f in meta["fixtures"].items():
        if name not in d: continue
        fam = "typed" if f["class"] == "typed" else "graph"
        m = d[name]["run"].get(fam)
        n += 1
        if m == tuple(f["old"]): n_old += 1
        elif m == tuple(f["new"]): n_new += 1
        else: other.append((name, m, tuple(f["old"])))
    print(c, rev, subprocess.run(["git", "log", "-1", "--format=%s", rev], capture_output=True, text=True).stdout.strip()[:70], "| fixtures", n, "old", n_old, "new", n_new, "other", len(other), other[:2])
