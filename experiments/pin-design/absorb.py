"""For commits where the probe measured the baselines (empty program, and empty program with the fixture's imports),
classify each moved row of the replay: 'baseline' (its delta equals a measured baseline delta: design (b) would not touch it),
'whole, residual' (same entries shift as a baseline but a different work shift: (b) must still move it) and 'other'
(targeted lower_body / lower_root pins, digests, small rows: (b) does not apply to them)."""
import json, collections
D = json.load(open("replay.json"))
B = {  # measured baseline deltas (work, entries, depth): evidence/additivity-*.txt
    "d135ba57": {"graph": [(2721, 662, 0), (2727, 662, 0), (2745, 662, 0)]},
    "81f0e011": {"typed": [(-95, 0, 0), (-98, 0, 0), (-94, 0, 0)]},
    "7e4f8eea": {"typed": [(1776, 306, 0), (1771, 306, 0), (1793, 306, 0)], "graph": [(1856, 158, 0), (1869, 158, 0), (1880, 158, 0)]},
}
for c, fam in B.items():
    rows = D[c]["rows"]; cnt = collections.Counter()
    base = {d for v in fam.values() for d in v}; ents = {d[1] for v in fam.values() for d in v}
    for r in rows:
        d = tuple(b - a for a, b in zip(r["old"], r["new"]))
        if d in base: cnt["baseline"] += 1
        elif d[1] in ents and abs(d[0]) > 50: cnt["whole, residual"] += 1
        else: cnt["other"] += 1
    print(c, len(rows), dict(cnt))
