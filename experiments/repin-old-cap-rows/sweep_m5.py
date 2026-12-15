"""Run tools/repin.py report over bin m5 one two-level module prefix at a time (so the bead claim can be
heartbeated between chunks) and print every record whose pinned triple names an old cap, by classification.
Usage: python experiments/repin-old-cap-rows/sweep_m5.py <out-dir>   (needs CARGO_TARGET_DIR and TMPDIR set)"""
import collections, glob, json, os, subprocess, sys
from pathlib import Path
out = Path(sys.argv[1]).resolve()
exe = [p for p in glob.glob("target/debug/deps/m5-*") if not p.endswith(".d") and os.access(p, os.X_OK)][0]
names = [l[:-6] for l in subprocess.run([exe, "--list", "--format", "terse"], capture_output=True, text=True).stdout.splitlines() if l.endswith(": test")]
prefixes = sorted({"::".join(n.split("::")[:2]) + "::" for n in names if n.count("::") >= 2} | {n for n in names if n.count("::") < 2})
print(len(names), "tests,", len(prefixes), "chunks", flush=True)
agg = collections.Counter(); fails = []; moved = []; pins = 0; ran = 0
for i, p in enumerate(prefixes):
    subprocess.run(["gc", "bd", "heartbeat", "ci-m29gq"], env={**os.environ, "BEADS_ACTOR": "prototyper"}, capture_output=True)
    d = out / f"chunk{i:03d}"
    subprocess.run([sys.executable, "tools/repin.py", "report", "--bin", "m5", "--filter", p, "--jobs", "8", "--out", str(d)], capture_output=True, text=True)
    rj = d / "report.json"
    if not rj.exists():
        print("no report for", p); continue
    r = json.loads(rj.read_text()); ran += r["tests"]; pins += r["pins"]
    fails += r["failures"]; moved += r["moved"]
    for k in ("cap_now_short", "old_cap_holds", "unknown_completion"): agg[k] += len(r[k])
    print(i, p, r["tests"], "tests", len(r["moved"]), "moved", len(r["failures"]), "failures", flush=True)
print("TOTAL tests", ran, "pins", pins, "moved", len(moved), "failures", len(fails), dict(agg))
(out / "merged.json").write_text(json.dumps({"moved": moved, "failures": fails, "counts": dict(agg), "tests": ran, "pins": pins}, indent=1))
print(collections.Counter((f["status"], f["bin"], f["test"], f["site"]) for f in fails))
