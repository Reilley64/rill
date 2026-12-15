"""Classify moved rows and assign each typed/graph row to a load set.
Load-set rule: the fixture's import lines (the shared m5 IMPORTS block, which every in-test fixture gets, plus every `import ...;` in
the Rill text the row's window holds) and its module path (main.rill, unless the window loads another module or a directory).
Window: the text between the end of the previous triple in the file and the start of this one; extended back over source-less windows;
UPPER_CASE consts and `let name = <literal>` locals named in the window are resolved to their literals.
usage: assign.py <commit>... -> assigned-<commit>.json"""
import json, re, sys
import rustitems
from rows import extract
from replay import git

IMPORT = re.compile(r"\bimport\s+std(?:::\w+)*(?:::\{[^}]*\})?(?:\s+as\s+\w+)?\s*;")
STR = re.compile(r'r(#*)"(.*?)"\1|"((?:[^"\\]|\\.)*)"', re.S)
CONST = re.compile(r'\b(?:const|static)\s+([A-Z][A-Z0-9_]+)\s*:\s*&str\s*=\s*((?:r#*"(?:.|\n)*?"#*|"(?:[^"\\]|\\[\s\S])*")(?:\s*\+\s*(?:r#*"(?:.|\n)*?"#*|"(?:[^"\\]|\\[\s\S])*"|[A-Z0-9_]+))*)\s*;')
SHAPE = re.compile(r"\b(function|let|import|implement|record|enum|export)\b")
OTHERMOD = re.compile(r"with_file_name|include_str!|replace_directory|copy_tree|probe_report_with_modules\(|tests/installed")

SHARED_IMPORTS = {
    "import std::{List, Result, Err};", "import std::channel::{Receiver, Sender};", "import std::convert::{into, tryInto};",
    "import std::error::formatError;", "import std::iter::iterate;", "import std::mutex::LockGuard;", "import std::number::ParseError;",
    "import std::option::{Option, map as mapOption};", "import std::result::{isOk, map as mapResult};", "import std::shared::Shared;",
}

# a literal is an old or parent cap when the label right before it says so (replay.py also matched the word `before` anywhere in 90 characters, which hit fixture code)
OLDLAB = re.compile(r"(?:\bparent\s*:\s*(?:Some\(\s*)?\(?\s*|\b(?:old|previous|parent|before)_?\w*\s*[:=]\s*(?:Some\(\s*)?\(?\s*|\bOLD_\w+[^;]*?=\s*\(?\s*|\bPRE_\w+[^;]*?=\s*\(?\s*|\bold_?\w*\(\s*)$")

def classify(r):
    w, e, d = r["new"]
    if r["kind"] == "tsv": return "legacy-caps.tsv"
    if OLDLAB.search(" ".join(r["before"].split())): return "old/parent cap"
    if e >= 40000 and w >= 300000: return "typed"
    if w >= 100000 and e >= 3000: return "graph"
    return "targeted"

def norm_imports(text):
    return sorted({" ".join(m.group(0).replace("\\n", " ").split()) for m in IMPORT.finditer(text)})

def all_consts(commit):
    d = {}
    names = git("ls-tree", "-r", "--name-only", commit, "--", "crates/compiler-tests", "crates/compiler/tests").split()
    for f in names:
        if f.endswith(".rs"):
            for m in CONST.finditer(git("show", f"{commit}:{f}") or ""):
                d.setdefault(m.group(1), []).append(m.group(2))
    return d

def item_lits(text, consts, depth=1):
    lits = " ".join((m.group(2) or m.group(3) or "") for m in STR.finditer(text))
    names = {i for i in re.findall(r"\b[A-Z][A-Z0-9_]{2,}\b", text) if i in consts}
    for i in names: lits += " " + consts[i]
    return lits

def ctx_imports(text, its, consts, off):
    """(imports of the enclosing fn's string consts, imports of its inline literals); for a const/struct table, the same over the fns that use it."""
    for s, e, kind, name in its:
        if s <= off < e: break
    else: return {"consts": {}, "inline": []}
    if kind == "fn": fns = [text[s:e]]
    else: fns = [t for (a, b, k, n) in its if k == "fn" and name and re.search(r"\b" + re.escape(name) + r"\b", (t := text[a:b]))]
    cs, inline = {}, set()
    for f in fns:
        for i in {i for i in re.findall(r"\b[A-Z][A-Z0-9_]{2,}\b", f) if i in consts}:
            imp = [x for x in norm_imports(consts[i]) if x not in SHARED_IMPORTS]
            if imp: cs[i] = imp
        inline |= set(norm_imports(" ".join((m.group(2) or m.group(3) or "") for m in STR.finditer(f))))
    return {"consts": cs, "inline": sorted(inline)}

def run(commit):
    G = all_consts(commit)
    rows = json.load(open(f"rows-{commit}.json"))
    out = []
    cache = {}
    for r in rows:
        r["class"] = classify(r)
        if r["class"] in ("typed", "graph"):
            f = r["file"]
            if f not in cache:
                text = git("show", f"{commit}:{f}")
                tr = extract(text)
                consts = {m.group(1): m.group(2) for m in CONST.finditer(text)}
                for k, v in G.items(): consts.setdefault(k, v[0])
                its = rustitems.items(text)
                cache[f] = (text, tr, consts, its)
            text, tr, consts, its = cache[f]
            s = r["offset_new"]
            ends = [x[1] for x in tr if x[1] <= s]
            lo = ends[-1] if ends else 0
            win = text[lo:s]
            # extend back over windows with no source text
            k = len(ends) - 1
            def has_src(w):
                return any(SHAPE.search(m.group(2) or m.group(3) or "") for m in STR.finditer(w)) or any(i in consts for i in re.findall(r"\b[A-Z][A-Z0-9_]{2,}\b", w))
            while not has_src(win) and k > 0 and len(win) < 6000:
                k -= 1; lo = ends[k]; win = text[lo:s]
            lits = " ".join((m.group(2) or m.group(3) or "") for m in STR.finditer(win))
            idents = set(re.findall(r"\b[A-Z][A-Z0-9_]{2,}\b", win))
            res = [i for i in idents if i in consts]
            for i in res: lits += " " + consts[i]
            r["source_found"] = bool(SHAPE.search(lits))
            r["consts"] = sorted(res)
            r["imports"] = norm_imports(lits)
            r["calls"] = sorted(set(re.findall(r"(?<![\w.])(join|get|first|log|panic|release)\s*\(", lits)))
            r["other_module"] = bool(OTHERMOD.search(win))
            r["ctx_imports"] = ctx_imports(text, its, consts, s)
            r["win_head"] = " ".join(win.split())[:200]
        out.append(r)
    json.dump(out, open(f"assigned-{commit}.json", "w"), indent=0)
    return out

if __name__ == "__main__":
    import collections
    for c in sys.argv[1:]:
        o = run(c)
        print(c, dict(collections.Counter(r["class"] for r in o)))
        t = [r for r in o if r["class"] in ("typed", "graph")]
        print("  source not found:", sum(1 for r in t if not r["source_found"]), " other-module flag:", sum(1 for r in t if r["other_module"]))
        print("  import sets:", collections.Counter(tuple(r["imports"]) for r in t).most_common(12))


def loadset(r):
    """(key, reason): key is the tuple of the fixture's own import lines beyond the shared block; reason is why there is none."""
    if r["class"] not in ("typed", "graph"): return None, "not a typed or graph pin"
    if r["other_module"]: return None, "another module or a directory fixture"
    ctx = r.get("ctx_imports", {"consts": {}, "inline": []})
    extra_consts = {k: v for k, v in ctx["consts"].items() if any(i not in r["imports"] for i in v)}
    inline_extra = [i for i in ctx["inline"] if i not in r["imports"] and i not in SHARED_IMPORTS]
    if extra_consts or inline_extra:
        # rule R2: the test body composes the fixture from one named const that carries the imports, and no inline literal adds any
        if len(extra_consts) == 1 and not inline_extra and not [i for i in r["imports"] if i not in SHARED_IMPORTS]:
            (nm, imp), = extra_consts.items()
            return tuple(sorted(imp)), None
        return None, "composed in the test body (the enclosing fn or its users add imports the window lacks: %s)" % "; ".join(sorted({i for v in extra_consts.values() for i in v} | set(inline_extra)))
    if not r["source_found"]: return None, "no source literal in reach"
    own = [i for i in r["imports"] if i not in SHARED_IMPORTS]
    need = {"join": "routine::join", "get": "collection::", "first": "collection::", "log": "log", "panic": "panic", "release": "core::dispose"}
    for call in r.get("calls", []):
        if not any(need[call] in i for i in own):
            return None, f"calls `{call}(` but no import of std::{need[call].rstrip(':')} in reach (the fixture is composed elsewhere)"
    if len(r["imports"]) > 14 or len(own) > 4: return None, "window spans several fixtures"
    return tuple(own), None
