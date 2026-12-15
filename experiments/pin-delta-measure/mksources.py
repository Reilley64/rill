"""Write the probe sources for a commit: one empty-program baseline per load set (the fixture's own import lines, at main.rill; the probe
prepends the m5 IMPORTS block, as the tests do) plus the spot-check fixtures. usage: mksources.py <commit> -> sources-<commit>.txt, meta-<commit>.json"""
import json, sys, collections
import assign

def build(c, per_cluster=1, limit=26):
    rows = json.load(open(f"assigned-{c}.json"))
    keys = collections.Counter()
    for r in rows:
        k, why = assign.loadset(r)
        if k is not None: keys[k] += 1
    keys[("import std::core::dispose as release;", "import std::mutex::LockGuard;")] += 0  # duplicate-import variant, measured to see if it differs
    cand = json.load(open(f"cand-{c}.json"))
    by = collections.defaultdict(list)
    for r in cand: by[tuple(r["delta"])].append(r)
    picked = []
    for d, rs in sorted(by.items(), key=lambda kv: -len(kv[1])):
        rs = sorted(rs, key=lambda r: len(r["source"]))
        picked.append(rs[0])
        if len(rs) > 4 and len(picked) < limit: picked += [rs[len(rs) // 2], rs[-1] if len(rs[-1]["source"]) < 2500 else rs[len(rs) // 3]]
        if len(picked) >= limit: break
    for k in keys:  # one fixture per own-import set
        if k and not any(assign.loadset(p)[0] == k for p in picked):
            rs = [r for r in cand if assign.loadset(r)[0] == k]
            if rs: picked.append(sorted(rs, key=lambda r: len(r["source"]))[0])
    out = []; meta = {"bases": {}, "fixtures": {}}
    for i, k in enumerate(sorted(keys)):
        name = "base:" + ("empty" if not k else "+".join(x.replace("import std::", "").rstrip(";").replace(" ", "_") for x in k))
        meta["bases"][name] = list(k)
        out.append(f"=== {name}\n" + "\n".join(k) + "\n")
    for i, r in enumerate(picked):
        name = f"fx{i:02d}"
        k = assign.loadset(r)[0]
        meta["fixtures"][name] = {"file": r["file"].split("tests/")[-1], "line": r["line_new"], "old": r["old"], "new": r["new"], "class": r["class"],
                                  "base": ("base:" + ("empty" if not k else "+".join(x.replace("import std::", "").rstrip(";").replace(" ", "_") for x in k)))}
        out.append(f"=== {name}\n{r['source'].strip(chr(10))}\n")
    open(f"sources-{c}.txt", "w").write("".join(out))
    json.dump(meta, open(f"meta-{c}.json", "w"), indent=1)
    print(c, len(meta["bases"]), "bases,", len(meta["fixtures"]), "fixtures")

if __name__ == "__main__":
    for c in sys.argv[1:]: build(c)
