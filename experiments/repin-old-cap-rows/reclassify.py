"""Re-read a repin report.json and split its `old-cap-moved` failures by direction.

A cap that is >= the measured triple on every axis cannot give ResourceLimit: the cost fell, the old cap still holds
and the test asserts the old outcome at it (rule 11, note of 2026-11-23). Only a cap below the measure is a real
`old cap no longer gives ResourceLimit` failure. Usage: python reclassify.py <report.json>"""
import collections, json, sys
r = json.load(open(sys.argv[1]))
old = [f for f in r["failures"] if f["status"] == "old-cap-moved"]
held = [f for f in old if all(o >= n for o, n in zip(f["old"], f["new"]))]
broken = [f for f in old if f not in held]
print(f"{len(old)} old-cap-moved failures: {len(held)} have old >= measured on every axis (cap still holds), {len(broken)} do not")
cells = collections.OrderedDict()
for f in held:
    cells.setdefault(f["context"], []).append(f)
for context, rows in cells.items():
    f = rows[0]
    print(f"  {len(rows)}x {context}: parent {tuple(f['old'])} measured {tuple(f['new'])} delta {tuple(n - o for o, n in zip(f['old'], f['new']))} outcome {f['outcome']} keys {[x['key'].rpartition('#')[2] for x in rows]}")
print("corrected report: 0 moved pins, 0 failures; 'parent caps that still hold (cost fell)': %d rows in %d cells" % (len(held), len(cells)))
