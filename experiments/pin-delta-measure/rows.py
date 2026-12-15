"""Moved pin rows of a commit, with position and context (reuses replay.py's triple extraction and alignment).
usage: rows.py <commit>...  -> rows-<commit>.json: [{file, line_new, old, new, kind, before, after, offset_new}]"""
import difflib, json, re, sys
import replay
from replay import TUP, LAB, OLD, num, git

def extract(text):
    found = []
    for m in TUP.finditer(text):
        g = [x for x in m.groups() if x is not None]
        kind = "tsv" if m.group(4) is not None else ("old" if OLD.search(text[max(0, m.start() - 90):m.start()]) else "pin")
        found.append((m.start(), m.end(), tuple(num(x) for x in g), kind))
    # labelled chains: work, entries, depth, each label within 80 characters of the one before (replay.py mixed unrelated labels)
    chain = None
    for m in LAB.finditer(text):
        k = m.group(1).replace("max_", "")
        if chain and m.start() - chain["end"] <= 80 and k == chain["next"]:
            chain["v"].append(num(m.group(2))); chain["end"] = m.end(); chain["next"] = {"entries": "depth", "depth": None}[k]
            if k == "depth":
                v = chain["v"]
                kind = "old" if OLD.search(text[max(0, chain["start"] - 90):chain["start"]]) else "pin"
                found.append((chain["start"], m.end(), tuple(v), kind))
                chain = None
        elif k == "work":
            chain = {"start": m.start(), "end": m.end(), "v": [num(m.group(2))], "next": "entries"}
        else:
            chain = None
    found.sort()
    return found

def rows(commit):
    names = git("diff", "--name-only", commit + "^", commit, "--", "crates/compiler-tests", "crates/compiler/tests").split()
    out = []
    for f in names:
        if not f.endswith((".rs", ".tsv")):
            continue
        a, b = git("show", f"{commit}^:{f}"), git("show", f"{commit}:{f}")
        if a is None or b is None:
            continue
        ra, rb = extract(a), extract(b)
        ta, tb = [r[2] for r in ra], [r[2] for r in rb]
        if len(ta) == len(tb):
            pairs = [(i, i) for i in range(len(ta))]
        else:
            pairs = []
            for tag, i1, i2, j1, j2 in difflib.SequenceMatcher(None, ta, tb, autojunk=False).get_opcodes():
                if tag in ("equal", "replace") and i2 - i1 == j2 - j1:
                    pairs += list(zip(range(i1, i2), range(j1, j2)))
        for i, j in pairs:
            if ta[i] != tb[j]:
                s, e, t, kind = rb[j]
                out.append({"file": f, "line_new": b.count("\n", 0, s) + 1, "old": ta[i], "new": tb[j], "kind": kind,
                            "before": b[max(0, s - 160):s], "after": b[e:e + 40], "offset_new": s})
    return out

if __name__ == "__main__":
    for c in sys.argv[1:]:
        r = rows(c)
        json.dump(r, open(f"rows-{c}.json", "w"), indent=0)
        print(c, len(r))
