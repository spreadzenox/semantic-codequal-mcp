"""data2.pkl: data.pkl, with every merged copy, and a pool of pairs nobody judged for the teacher to speak on; student.json, the cut tokenizer."""
import os,json,pickle,random,re,collections,sys
from pathlib import Path
import numpy as np
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import train_chance as tc
from reader import stack,chance,FOLDS
R=Path(os.environ['SCI_WORK'])/'reader'; S=Path(os.environ['SCI_WORK']); rng=random.Random(3)
D=pickle.load(open(R/'modal/data.pkl','rb')); X,y,f=D['X'],D['y'],D['fold']; dev={p.name for p in (S/'dev').glob('*/*')}
D['merged']=[json.loads(l) for l in open(R/'merged.jsonl')]; assert all(e['repo'].split('/')[-1] in dev for e in D['merged']); print('merged',len(D['merged']))
where={r['repo']:int(k) for r,k in zip(D['rows'],f)}
side=lambda x,c:dict(path=x['path'],name=x['name'],code=c[:9000]); flat=lambda s:re.sub(r'\s+','',s)
by=collections.defaultdict(list); seen=set()
for l in open(S/'chances/t2/told.jsonl'):
    r=json.loads(l); assert r['repo'] in dev
    for i,c in enumerate(r['found']):
        if not c['code'] or not c['f'] or len(c['f'])!=X.shape[1]-4: continue
        p=c['told'] or c['chance'] or 0; k=(r['repo'],flat(r['code']),flat(c['code']))
        if k in seen or rng.random()>(1 if p>=.15 else .5 if p>=.07 else .12): continue
        seen.add(k); pl=tc.place(r['found'],i) if c['again'] is not None else [np.nan]*4
        by[r['repo']].append((dict(repo=r['repo'],a=side(r,r['code']),b=side(c,c['code'])),[*c['f'],*pl],p))
pool=[]
for v in by.values(): rng.shuffle(v); pool+=v[:1500]
rng.shuffle(pool); PX=np.array([p[1] for p in pool],np.float32); PX[~np.isfinite(PX)]=np.nan
D['pool']=[p[0] for p in pool]; D['poolX']=PX; print('pool',len(pool),'chance over .3',sum(p[2]>=.3 for p in pool),'repositories',len(by),'none in a fold',sum(p['repo'] not in where for p in D['pool']))
own=np.array([where.get(p['repo'],-1) for p in D['pool']]); D['poolfold']=own
# What trees say of the pool, without the held fold k nor the pair's own; k = 5 holds nothing.
sup={}; fits={}
for k in range(6):
    s=np.zeros(len(pool),np.float32)
    for j in set(own):
        q=tuple(sorted({j,k}-{-1,5}))
        if q not in fits: m=~np.isin(f,q); fits[q]=stack(X[m],y[m],seeds=2)
        s[own==j]=chance(fits[q](PX[own==j]))
    sup[k]=s
D['poolsupport']=sup; D['support'][5]=D['base'].astype(np.float32)
# Vocabulary: what the training texts use once lines are trimmed; no text of `rows` is needed for it.
from tokenizers import Tokenizer
t=json.load(open(R/'tok/tokenizer.json')); t['normalizer']=None; t['added_tokens']=[]; t['post_processor']=None
full=Tokenizer.from_str(json.dumps(t)); n=collections.Counter()
def lean(s): return '\n'.join(x for x in (re.sub(r'[ \t\r\f\v]+',' ',l).strip(' ') for l in s.split('\n')) if x)
texts=[lean(f"{e[s]['path']} {e[s]['name']}\n{e[s]['code'][:3000]}") for name in ('pool','gen','aux','drafts','merged') for e in D[name] for s in 'ab']
for i in range(0,len(texts),4000):
    for e in full.encode_batch(texts[i:i+4000]): n.update(e.tokens)
V=t['model']['vocab']; made={}
for i,m in enumerate(t['model']['merges']):
    a,b=m if isinstance(m,list) else m.split(' '); made.setdefault(a+b,(i,a,b))
keep={v for v in V if len(v)==1}
def add(x):
    if x in keep: return
    if x in made: add(made[x][1]); add(made[x][2])
    keep.add(x)
for w,_ in n.most_common():
    if len(keep)>=16000: break
    add(w)
total=sum(n.values()); print('kept',len(keep),'covers',sum(v for k,v in n.items() if k in keep)/total)
merges=[m for m in t['model']['merges'] if (lambda a,b:a in keep and b in keep and a+b in keep)(*(m if isinstance(m,list) else m.split(' ')))]
old=sorted(keep,key=lambda x:V[x]); new={w:i+4 for i,w in enumerate(old)}   # 0 cls, 1 sep, 2 pad, 3 unknown
t['model']['vocab']=new; t['model']['merges']=merges; t['model']['unk_token']=None
json.dump(dict(tokenizer=json.dumps(t),old=[50281,50282,50283,50280]+[V[w] for w in old]),open(R/'modal/student.json','w'))
cut=Tokenizer.from_str(json.dumps(t)); L=[len(cut.encode(x).ids) for x in texts[:3000]]; Lf=[len(full.encode(x).ids) for x in texts[:3000]]
print('merges',len(merges),'mean length',np.mean(L),'before the cut',np.mean(Lf))
pickle.dump(D,open(R/'modal/data2.pkl','wb')); print((R/'modal/data2.pkl').stat().st_size)
