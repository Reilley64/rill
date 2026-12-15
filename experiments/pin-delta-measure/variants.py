"""Does a fixture's residual (change of fixture minus baseline) grow with the number of uses? K copies of one declaration, at B and C."""
import re, sys, compare
def load(p):
    d = {}; name = None
    for l in open(p):
        if l.startswith("=== "): name = l[4:].strip()
        m = re.match(r"run: typed (\w+) typed-stats (\d+) (\d+) (\d+), (?:graph (\w+), work (\d+) entries (\d+) depth (\d+)|no receipt)", l)
        if m and name:
            g = m.groups(); d[name] = {"tc": g[0], "typed": tuple(map(int, g[1:4])), "gc": g[4], "graph": tuple(map(int, g[5:8])) if g[4] else None}
    return d
for c, fam in (("5fea4852", "typed"), ("c41c97b0", "typed"), ("009e0163", "typed"), ("78690dae", "graph")):
    B, C = load(f"logs/var-B-{c}.txt"), load(f"logs/var-C-{c}.txt")
    print(f"== {c} ({fam}); residual = change of (fixture - baseline) between B and C")
    for kind in ("alias", "render", "get"):
        base = "base:collection::get" if kind == "get" else "base:empty"
        bd = tuple(y - x for x, y in zip(B[base][fam], C[base][fam]))
        line = []
        for K in (1, 2, 4, 8, 16):
            n = f"var:{kind}:{K}"
            if B[n][fam] is None or C[n][fam] is None: line.append(f"K={K}: none"); continue
            fd = tuple(y - x for x, y in zip(B[n][fam], C[n][fam]))
            line.append(f"K={K}: {tuple(a - b for a, b in zip(fd, bd))} [{C[n]['tc']}/{C[n]['gc']}]")
        print(f"  {kind:7} base delta {bd}: " + "  ".join(line))
