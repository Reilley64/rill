"""Objective candidate list: commits (non-merge) on integration/m6-1-hello whose changed lines under the compiler test directories are mostly digit-only edits."""
import re, subprocess, sys
REPO = "/Users/reilley/.t3/projects/rill"
def git(*a): return subprocess.run(["git", "-C", REPO, *a], capture_output=True, text=True).stdout
base = sys.argv[1]; since = sys.argv[2]
out = []
for line in git("log", "--no-merges", "--reverse", f"--since={since}", "--format=%H\t%ad\t%s", "--date=format:%m-%d %H:%M", base).splitlines():
    h, ad, s = line.split("\t", 2)
    d = git("show", "-U0", "--format=", h, "--", "crates/compiler-tests/tests", "crates/compiler/tests")
    minus = [l[1:] for l in d.splitlines() if l.startswith("-") and not l.startswith("---")]
    plus = [l[1:] for l in d.splitlines() if l.startswith("+") and not l.startswith("+++")]
    if not minus: continue
    mask = lambda x: re.sub(r"\d[\d_]*", "#", x).strip()
    from collections import Counter
    cm = Counter(mask(x) for x in minus); cp = Counter(mask(x) for x in plus)
    digit_only = sum((cm & cp).values())     # lines whose only difference is digits (multiset match)
    digit_only_lines = sum(1 for x in minus if mask(x) in cp and re.search(r"\d", x))
    if len(minus) >= 15 and digit_only_lines / len(minus) >= 0.6:
        out.append((h[:8], ad, len(minus), digit_only_lines, s[:80]))
for o in out: print(*o, sep=" | ")
print(len(out), sum(o[2] for o in out))
