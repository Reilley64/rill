# usage: run.py <prefix> <out.tsv> <dir>
import subprocess, sys, glob, os, concurrent.futures as cf, re
prefix, out, d = sys.argv[1:4]
def one(f):
    try:
        p = subprocess.run([prefix+"/bin/rill","check",os.path.basename(f)], cwd=os.path.dirname(f), capture_output=True, text=True, timeout=120)
        txt = p.stdout+p.stderr; st = p.returncode
    except subprocess.TimeoutExpired:
        txt, st = "TIMEOUT", -1
    return os.path.basename(f), st, txt
files = sorted(glob.glob(d+"/*.rill"))
with cf.ThreadPoolExecutor(3) as ex: rows = list(ex.map(one, files))
with open(out,"w") as o:
    for n,st,txt in rows: o.write(f"{n}\t{st}\t{txt!r}\n")
def key(st,txt): return (st, tuple(sorted(set(re.findall(r'(?:error|warning)\[(R\d+)\]', txt)))), 'incomplete' in txt)
import collections
for k,v in sorted(collections.Counter(key(s,t) for _,s,t in rows).items()): print(k,v)
