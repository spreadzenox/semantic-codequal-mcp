"""The verdict on the last sheets, written before the answers: right is `call`, by the mean of two readers; where the second did not read, what he says of the same word of the first, over all that both have read."""
import collections,glob,gzip,json,re,random
import numpy as np
K={(k:=json.loads(l))['id']:k for l in open('last/key.jsonl')}; V=collections.defaultdict(dict); W=('call','near','no')
for D,ids in (('last',K),('read',{json.loads(l)['id'] for l in open('read/key.jsonl')})):
    for f in glob.glob(D+'/answers/*.txt'):
        j='sonnet' if f.endswith('-sonnet.txt') else 'second'
        for l in open(f):
            m=re.match(r'\W*([0-9a-f]{10})\W+(\w+)',l)
            if m and m[1] in ids and m[2].lower() in W: V[m[1]][j]=m[2].lower()
both=[(v['sonnet'],v['second']) for v in V.values() if len(v)==2]; P={s:(sum(b=='call' for a,b in both if a==s)+.5)/(sum(a==s for a,_ in both)+1) for s in W}
print('answered',{t:(sum('sonnet' in V[i] for i,k in K.items() if k['kind']==t),sum('second' in V[i] for i,k in K.items() if k['kind']==t),'of',sum(k['kind']==t for k in K.values())) for t in('closed','confirm')},'| both',len(both),'agree',f"{sum(a==b for a,b in both)/max(1,len(both)):.0%}",'second says call',{k:round(v,2) for k,v in P.items()})
good=lambda i:((V[i]['sonnet']=='call')+(V[i]['second']=='call' if 'second' in V[i] else P[V[i]['sonnet']]))/2
for t in('closed','confirm'):
    I=[i for i,k in K.items() if k['kind']==t and 'sonnet' in V[i]]; g=[good(i) for i in I]; by=collections.defaultdict(list); [by[K[i]['repo']].append(x) for i,x in zip(I,g)]; R=list(by); rng=random.Random(1)
    b=sorted(np.mean([x for r in rng.choices(R,k=len(R)) for x in by[r]]) for _ in range(4000)) if g else [0]
    print(t,len(I),'items; first reader',collections.Counter(V[i]['sonnet'] for i in I),'second',collections.Counter(V[i].get('second') for i in I if 'second' in V[i]),f"| right {np.mean(g):.1%} ({b[100]:.0%} to {b[-101]:.0%}): {'HELD' if np.mean(g)>=.8 else 'NOT HELD'}; call or near by the first {np.mean([V[i]['sonnet']!='no' for i in I]):.0%}")
    if t=='closed': print('   the commit agrees and the first reader says',collections.Counter((K[i]['right'],V[i]['sonnet']) for i in I))
    else:
        print('   by history',{r:(len(v),round(float(np.mean(v)),2)) for r,v in by.items()})
        com=n=0; today=set()
        for f in glob.glob('conf/*.gz'):
            for l in gzip.open(f,'rt'):
                d=json.loads(l)
                if 'commit' in d: com+=1; today|={d['commit']} if d['today'] else set()
        new=set(c for i in I for c in K[i]['commits']); bad={c for i in I if good(i)<.5 for c in K[i]['commits']}
        print(f'   {com} commits; check speaks today in {len(today)}, this in {len(new)}, either in {len(today|new)}; judged false: this in {len(bad)} commits, {len(bad)/com:.1%}')
