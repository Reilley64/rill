"""Per commit: rows today, load sets, baseline rows moved, fixture rows that still move, rows under the design. usage: table.py <commit>... """
import json, sys, collections
import assign, baselines
FAM = {"5fea4852": "typed", "c41c97b0": "typed", "009e0163": "typed", "78690dae": "graph"}
def name_of(k): return "base:" + ("empty" if not k else "+".join(x.replace("import std::", "").rstrip(";").replace(" ", "_") for x in k))
def run(c, verbose=False):
    rows = json.load(open(f"assigned-{c}.json")); bd = baselines.deltas(c); fam = FAM[c]
    res = {"rows": [], "unassigned": [], "excluded": collections.Counter()}
    for r in rows:
        if r["class"] not in ("typed", "graph"): res["excluded"][r["class"]] += 1; continue
        k, why = assign.loadset(r)
        d = tuple(b - a for a, b in zip(r["old"], r["new"]))
        r["delta"] = d; r["why"] = why
        if k is None: res["unassigned"].append(r); continue
        n = name_of(k)
        if n not in bd: r["why"] = f"load set {n} not measured"; res["unassigned"].append(r); continue
        b = bd[n][(r["class"], "run")][2]
        assert bd[n][(r["class"], "run")][2] == bd[n][(r["class"], "test")][2]
        r["set"] = n; r["base"] = b
        r["resid"] = tuple(x - y for x, y in zip(d, b))
        r["stays"] = d[2] == 0 and r["resid"][:2] == (0, 0)
        res["rows"].append(r)
    return res, bd
if __name__ == "__main__":
    for c in sys.argv[1:]:
        res, bd = run(c); rows = res["rows"]; fam = FAM[c]
        total = len(rows) + len(res["unassigned"])
        sets = sorted({r["set"] for r in rows})
        moved_sets = [s for s in sets if bd[s][(fam, "run")][2][:2] != (0, 0)]
        stay = sum(r["stays"] for r in rows); move = len(rows) - stay
        print(f"== {c}  family {fam}\n  excluded {dict(res['excluded'])}\n  rows today {total}  (assigned {len(rows)}, unassigned {len(res['unassigned'])})")
        print(f"  load sets touched {len(sets)}; baseline rows moved {len(moved_sets)}")
        print(f"  fixture rows that stay unmoved {stay}; still move {move}")
        cl = collections.Counter(r["resid"] for r in rows if not r["stays"])
        print("  residual clusters (work, entries, depth) beyond the baseline:", cl.most_common(12), "...", len(cl), "distinct")
        under_lo = len(moved_sets) + move; under_hi = under_lo + len(res["unassigned"])
        print(f"  rows under design: {under_lo} (unassigned rows as unmoved) .. {under_hi} (unassigned rows still moving); factor {total/under_hi:.2f} .. {total/under_lo:.2f}")
