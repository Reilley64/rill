"""sources-<commit>-valid.txt: the baselines and up to 8 fixtures whose probe at C reads as their new pin (used by findpre.py). usage: mkvalid.py <commit>..."""
import json, sys, compare
for c in sys.argv[1:]:
    meta = json.load(open(f"meta-{c}.json")); d = compare.load(f"logs/probe-C-{c}.txt"); keep = []
    for s in open(f"sources-{c}.txt").read().split("=== ")[1:]:
        name = s.split("\n", 1)[0]
        if name.startswith("base:"): keep.append(s); continue
        f = meta["fixtures"][name]; fam = "typed" if f["class"] == "typed" else "graph"
        if name in d and d[name]["run"].get(fam) == tuple(f["new"]): keep.append(s)
    valid = [s.split("\n", 1)[0] for s in keep if not s.startswith("base:")]
    chosen = set(valid[::max(1, len(valid) // 8)][:8])
    open(f"sources-{c}-valid.txt", "w").write("".join("=== " + s for s in keep if s.startswith("base:") or s.split("\n", 1)[0] in chosen))
