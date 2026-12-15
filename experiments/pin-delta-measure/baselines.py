import json, sys, compare
def deltas(c):
    B = compare.load(f"logs/probe-B-{c}.txt"); C = compare.load(f"logs/probe-C-{c}.txt")
    out = {}
    for n in B:
        if not n.startswith("base:"): continue
        d = {}
        for fam in ("typed", "graph"):
            for mode in ("run", "test"):
                b, k = B[n][mode].get(fam), C[n][mode].get(fam)
                d[(fam, mode)] = (b, k, tuple(y - x for x, y in zip(b, k)) if b and k else None)
        out[n] = d
    return out
if __name__ == "__main__":
    for c in sys.argv[1:]:
        print("==", c)
        for n, d in deltas(c).items():
            print(f"  {n:50} typed B {d[('typed','run')][0]} -> C {d[('typed','run')][1]} delta {d[('typed','run')][2]} | test-mode delta {d[('typed','test')][2]} | graph delta {d[('graph','run')][2]} test {d[('graph','test')][2]}")
