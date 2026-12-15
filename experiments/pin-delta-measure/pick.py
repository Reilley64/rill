"""Candidate fixtures for the spot-check: a typed/graph row whose window holds exactly one plain source literal and no const, format! or
other-module reference, so the literal is the fixture the test measures. usage: pick.py <commit>  -> cand-<commit>.json"""
import json, re, sys, collections
import assign
from assign import STR, SHAPE
from replay import git

def unescape(s):
    return re.sub(r'\\(n|t|"|\\)', lambda m: {"n": "\n", "t": "\t", '"': '"', "\\": "\\"}[m.group(1)], s)

def cands(commit):
    o = json.load(open(f"assigned-{commit}.json"))
    from rows import extract
    cache = {}
    out = []
    for r in o:
        if r["class"] not in ("typed", "graph") or r["other_module"] or not r["source_found"] or r["consts"]:
            continue
        f = r["file"]
        if f not in cache:
            text = git("show", f"{commit}:{f}")
            cache[f] = (text, extract(text))
        text, tr = cache[f]
        s = r["offset_new"]
        ends = [x[1] for x in tr if x[1] <= s]
        k = len(ends) - 1
        win = text[ends[k] if ends else 0:s]
        while not any(SHAPE.search(m.group(2) or m.group(3) or "") and len(m.group(2) or m.group(3) or "") > 25 for m in STR.finditer(win)) and k > 0 and len(win) < 3000:
            k -= 1; win = text[ends[k]:s]
        lits = [m for m in STR.finditer(win) if SHAPE.search(m.group(2) or m.group(3) or "") and len(m.group(2) or m.group(3) or "") > 25]
        if len(lits) != 1 or "format!" in win or "&format" in win or "concat!" in win:
            continue
        m = lits[0]
        src = m.group(2) if m.group(2) is not None else unescape(m.group(3))
        r2 = dict(r); r2["source"] = src; r2["delta"] = tuple(b - a for a, b in zip(r["old"], r["new"]))
        r2.pop("before", None); r2.pop("after", None)
        out.append(r2)
    return out

if __name__ == "__main__":
    for c in sys.argv[1:]:
        o = cands(c)
        json.dump(o, open(f"cand-{c}.json", "w"))
        cl = collections.Counter(r["delta"] for r in o)
        print(c, len(o), "candidates;", len(cl), "delta clusters")
        for d, n in cl.most_common(15):
            ex = [r for r in o if r["delta"] == d][:1]
            print("   ", d, n, [(e["file"].split("tests/")[1], e["line_new"], len(e["source"]), e["imports"][:0]) for e in ex])
