"""Compare probe output at two revisions: does (fixture - baseline) survive the change?
usage: additivity.py <old probe> <new probe> [typed|graph]   baseline of fixture X = section `base:X` if present, else `empty`."""
import re, sys
FAM = sys.argv[3] if len(sys.argv) > 3 else "graph"
def load(p):
    d = {}; name = None
    for l in open(p):
        if l.startswith("==="): name = l[4:].strip()
        m = re.match(r"run: typed (\w+)(?: typed-stats (\d+) (\d+) (\d+))?, graph (\w+), work (\d+) entries (\d+) depth (\d+)", l)
        if m and name:
            g = m.groups(); d[name] = tuple(int(x) for x in (g[1:4] if FAM == "typed" else g[5:8]))
    return d
o, n = load(sys.argv[1]), load(sys.argv[2])
print(f"{'fixture':34} {'whole pin moved':>20} {'baseline moved':>16} {'delta-over-baseline moved':>26}   {'delta-over-EMPTY moved':>22}")
for k in o:
    if k.startswith("base:") or k == "empty": continue
    b = "base:" + k if "base:" + k in o else "empty"
    mv = tuple(n[k][i] - o[k][i] for i in range(3))
    bm = tuple(n[b][i] - o[b][i] for i in range(3))
    dm = tuple(mv[i] - bm[i] for i in range(3))
    em = tuple(mv[i] - (n["empty"][i] - o["empty"][i]) for i in range(3))
    print(f"{k:34} {str(mv):>20} {str(bm):>16} {str(dm):>26}   {str(em):>22}")
