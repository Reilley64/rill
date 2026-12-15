"""Fixture probes vs pins. usage: compare.py <commit> <probe file>... : for each fixture, measured typed/graph statistics (run, test) vs the old and new pin."""
import json, re, sys
def load(p):
    d = {}; name = None
    for l in open(p):
        if l.startswith("=== "): name = l[4:].strip()
        m = re.match(r"(run|test): typed (\w+) typed-stats (\d+) (\d+) (\d+), (?:graph (\w+), work (\d+) entries (\d+) depth (\d+)|no receipt)", l)
        if m and name:
            g = m.groups(); d.setdefault(name, {})[g[0]] = {"typed": tuple(int(x) for x in g[2:5]), "graph": tuple(int(x) for x in g[6:9]) if g[6] else None, "tc": g[1], "gc": g[5]}
    return d
if __name__ == "__main__":
    c = sys.argv[1]; meta = json.load(open(f"meta-{c}.json"))
    for p in sys.argv[2:]:
        d = load(p); print("##", p)
        for n, f in meta["fixtures"].items():
            if n not in d: print(n, "MISSING"); continue
            fam = "typed" if f["class"] == "typed" else "graph"
            r, t = d[n]["run"][fam], d[n]["test"][fam]
            print(n, f["file"], f["line"], fam, "old", tuple(f["old"]), "new", tuple(f["new"]), "| run", r, "test", t, "| matches:", "old" if tuple(f["old"]) in (r, t) else "", "new" if tuple(f["new"]) in (r, t) else "")
