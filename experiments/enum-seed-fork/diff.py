import sys,ast,re,collections
def load(f): return {r[0]:(r[1],ast.literal_eval(r[2])) for r in (l.rstrip('\n').split('\t') for l in open(f))}
a=load(sys.argv[1]); b=load(sys.argv[2])
d=[k for k in a if a[k]!=b[k]]
def v(x): return x[0]+':'+','.join(sorted(set(re.findall(r'\[(R\d+)\]',x[1]))))+(' incomplete' if 'incomplete' in x[1] else '')
moved=[k for k in d if v(a[k])!=v(b[k])]
print('programs',len(a),'output differs',len(d),'verdict moved',len(moved))
c=collections.Counter((v(a[k]),v(b[k])) for k in moved); print(c)
for i,n in enumerate(['domain','source','shape']):
    print(n,collections.Counter(k[:-5].split('__')[i] for k in moved).most_common())
