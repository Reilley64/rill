"""Final table and per-row evidence for the four commits. usage: final.py -> table.md, rows-final-<commit>.tsv"""
import collections, json, table
PROTO = {"5fea4852": 50, "c41c97b0": 48, "78690dae": 10, "009e0163": 243}
PRE = {"5fea4852": "34773bc8", "c41c97b0": "effd975e", "78690dae": "58ee255e", "009e0163": "482c65ea"}
out = []; summary = {}
for c in ["5fea4852", "c41c97b0", "78690dae", "009e0163"]:
    res, bd = table.run(c); fam = table.FAM[c]; rows = res["rows"]; un = res["unassigned"]
    sets = sorted({r["set"] for r in rows})
    moved_sets = [s for s in sets if bd[s][(fam, "run")][2][:2] != (0, 0)]
    stay = [r for r in rows if r["stays"]]; move = [r for r in rows if not r["stays"]]
    def cause(r):
        if r["delta"][2]: return "depth"
        b = r["base"]
        if b[0] > 1000 and r["resid"][0] <= -0.5 * b[0]: return "outcome (typed Incomplete: no baseline share)"
        return "per-use charge"
    causes = collections.Counter(cause(r) for r in move)
    total = len(rows) + len(un)
    lo = len(moved_sets) + len(move); hi = lo + len(un)
    summary[c] = dict(total=total, assigned=len(rows), unassigned=len(un), sets=len(sets), base_moved=len(moved_sets), fixture_moving=len(move), causes=dict(causes), lo=lo, hi=hi,
                      factor=f"{total/hi:.1f} to {total/lo:.1f}", proto=PROTO[c], excluded=dict(res["excluded"]), moved_sets=moved_sets)
    with open(f"rows-final-{c}.tsv", "w") as f:
        f.write("file\tline\tfamily\told\tnew\tdelta\tload set\tset baseline delta\tresidual\tstatus\n")
        for r in rows:
            f.write(f"{r['file'].split('tests/')[-1]}\t{r['line_new']}\t{r['class']}\t{tuple(r['old'])}\t{tuple(r['new'])}\t{r['delta']}\t{r['set']}\t{r['base']}\t{r['resid']}\t{'stays' if r['stays'] else 'moves: ' + cause(r)}\n")
        for r in un:
            f.write(f"{r['file'].split('tests/')[-1]}\t{r['line_new']}\t{r['class']}\t{tuple(r['old'])}\t{tuple(r['new'])}\t{r['delta']}\t-\t-\t-\tunassigned: {r['why']}\n")
    out.append((c, summary[c], bd, res))
json.dump(summary, open("summary.json", "w"), indent=1)
for c, s, bd, res in out:
    print(f"{c} (P = {PRE[c]}): rows {s['total']} (assigned {s['assigned']}, unassigned {s['unassigned']}); sets {s['sets']}; baseline rows moved {s['base_moved']}; fixture rows moving {s['fixture_moving']} {s['causes']}; under design {s['lo']}..{s['hi']}; factor {s['factor']}; prototype {s['proto']}; excluded {s['excluded']}")
