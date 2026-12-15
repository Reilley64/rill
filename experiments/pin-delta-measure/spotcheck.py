"""Additivity spot-check: probe the fixture itself at B and C; (fixture - baseline) at each, and the change, against step 3's arithmetic. usage: spotcheck.py <commit>"""
import json, sys, compare, table
c = sys.argv[1]; meta = json.load(open(f"meta-{c}.json")); fam0 = table.FAM[c]
B = compare.load(f"logs/probe-B-{c}.txt"); C = compare.load(f"logs/probe-C-{c}.txt")
rows = []
print(f"{'fixture':6} {'row':34} {'base set':34} {'fx-base @B':>18} {'fx-base @C':>18} {'change':>16} {'step3 resid':>14} {'agree':>6}")
agree = n = 0
for name, f in meta["fixtures"].items():
    fam = "typed" if f["class"] == "typed" else "graph"
    try:
        fb, fc = B[name]["run"][fam], C[name]["run"][fam]
        bb, bc = B[f["base"]]["run"][fam], C[f["base"]]["run"][fam]
    except (KeyError, TypeError): continue
    if fb != tuple(f["old"]) or fc != tuple(f["new"]): continue  # not a valid fixture (a fragment): it does not measure the row
    ob = tuple(x - y for x, y in zip(fb, bb)); oc = tuple(x - y for x, y in zip(fc, bc)); ch = tuple(y - x for x, y in zip(ob, oc))
    pin_d = tuple(y - x for x, y in zip(f["old"], f["new"])); based = tuple(y - x for x, y in zip(bb, bc))
    s3 = tuple(x - y for x, y in zip(pin_d, based))
    ok = ch == s3; agree += ok; n += 1
    print(f"{name:6} {f['file'].split('/')[-1][:22]+':'+str(f['line']):34} {f['base'][5:][:34]:34} {str(ob):>18} {str(oc):>18} {str(ch):>16} {str(s3):>14} {'yes' if ok else 'NO':>6}")
print(f"{agree}/{n} agree")
