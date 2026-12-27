"""Rewrites of functions of `dev` by open models, with the numbers of the trees, each said by models that never saw its repository."""
import os,json,sys,pickle,collections,numpy as np
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import lightgbm as lgb, train_rewrite as rw, train_chance as tc
from reader import stack,chance
S=Path(os.environ['SCI_WORK']); d=pickle.load(open('rows.pkl','rb')); X,y,f=d['X'],d['y'],d['fold']; where={p['repo']:int(k) for p,k in zip(d['pairs'],f)}
L=[json.loads(l) for l in open(S/'chances/rw/rw.jsonl')]; G=[json.loads(l) for l in open(S/'chances/rw/gen.jsonl')]
L=[l for l in L if 'set' in l]; G=[l for l in G if 'set' in l]
print(collections.Counter(l['set'] for l in L),collections.Counter(l['set'] for l in G)); print({k:(v if len(str(v))<60 else '…') for k,v in L[0].items()},L[0]['found'][0].keys())
L=[l for l in L if l['set']=='drafts']; print('drafts',len(L),'in a fold',sum(l['repo'].split('/')[-1] in where for l in L))
Q=[]
for l in L:
    k=where.get(l['repo'].split('/')[-1])
    if k is None: continue
    for gone in (False,True):
        found,F=rw.rows(l,gone,True)
        if found: Q.append((l,gone,k,found,F))
GQ=[(rw.rows(l,g,True)) for l in G for g in (False,True)]; GX=[x for fo,x in GQ if fo]; GY=[[c['right'] for c in fo] for fo,x in GQ if fo]
import re
ends={}
A={json.loads(l)['key']:json.loads(l) for l in open('ask-rewrites.jsonl')}
for l in open('executed-rewrites.jsonl'):
    q=json.loads(l)
    for c in q['found']: ends[(A[q['key']]['repo'],c['path'],c['lines'][0])]=c['lines'][1]
print('ends known',len(ends)); lost=0
own=lambda code:(re.findall(r'([A-Za-z_]\w*)\s*[(<]',code) or [''])[0]
files={}; out=[]
def text(repo,lang,c):
    if c.get('code'): return c['code']
    p=S/'dev'/repo/c['path'] if '/' in repo else S/'dev'/lang/repo/c['path']
    if p not in files: files[p]=p.read_text(errors='replace').split('\n')
    a=c['line']; b=ends.get((repo.split('/')[-1],c['path'],a)); return None if b is None else '\n'.join(files[p][a-1:b])
for k in range(5):
    tr=[q for q in Q if q[2]!=k]; m=lgb.train(rw.PARAMS|{'num_threads':2},lgb.Dataset(np.concatenate([q[4] for q in tr]+GX),np.array([c['right'] for q in tr for c in q[3]]+[v for g in GY for v in g],int)),260)
    known=stack(X[f!=k],y[f!=k])
    for l,gone,_,found,F in (q for q in Q if q[2]==k):
        for c,a in zip(found,m.predict(F)): c['again']=float(a)
        sure=lambda c:max(c['pair'],c['again']); i=min(range(len(found)),key=lambda i:(-sure(found[i]) if sure(found[i])>=.5 else 0,-found[i]['close']))
        x=np.r_[F[i][:45],tc.place(found,i)].astype(np.float32); c=found[i]
        t=text(l['repo'],l.get('lang'),c)
        if t is None: lost+=1; continue
        out.append(dict(i=len(out),fold=k,repo=l['repo'].split('/')[-1],gone=gone,right=bool(c['right']),x=x.tolist()+[float(chance(known(x[None]))[0])],
          a=dict(path=l.get('path') or 'draft.'+l['file'].rsplit('.')[-1],name=own(l['code']),code=l['code']),b=dict(path=c['path'],name=c['name'],code=t[:9000])))
print('lost',lost,len(out),'first right, original there',np.mean([o['right'] for o in out if not o['gone']]))
open('rwrows.jsonl','w').write(''.join(json.dumps(o)+'\n' for o in out))
