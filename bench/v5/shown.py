"""What two readers both found, and what sci shows of it: from the files of useful.py run. shown2.py <folder> [need]"""
import json,sys,collections
from pathlib import Path
sys.path.insert(0,str(Path(__file__).parent))
from recall import groups,hits,clean
import os; R=Path(os.environ['SCI_WORK']); off={'nicglazkov__highway-radar-sabre-plus','ltpitt__Pebblin','open-kitty__spec-kitty-events','gilador__gas','phalladar__MacDirStat','watermelon-music__Watermelon-apk'}
need=int(sys.argv[2]) if len(sys.argv)>2 else 2; c=collections.Counter()
for d in sorted((R/'audits').iterdir()):
    s=Path(sys.argv[1])/f'{d.name}.json'
    if not s.exists(): continue
    x=json.loads(s.read_text()); fam=[f['places'] for f in x['families']]; data=[f['places'] for f in x.get('data',[])]
    rows=[(f.stem,clean(y['places'])) for f in sorted(d.glob('audit-*.jsonl')) for y in map(json.loads,filter(str.strip,f.open())) if y['list']=='DUP']
    G=[g for g in groups([r for r in rows if r[1]],2) if len({r for r,_ in g})>=need]
    w='new languages' if d.name in off else 'read'
    for g in G:
        a=any(hits(p,t)>=2 for _,p in g for t in fam); b=any(hits(p,t)>=2 for _,p in g for t in data)
        c[w,'of']+=1; c[w,'code']+=a; c[w,'data']+=b; c[w,'either']+=a or b
print(dict(c))
