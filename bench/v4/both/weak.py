"""data.pkl for the GPU: judged rows, votes of open models on other pairs, rewrites, merged copies; the trees said with two folds left out."""
import os,json,pickle,random,subprocess,collections,sys
from pathlib import Path
import numpy as np
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from jury import key
from reader import stack,chance,FOLDS
R=Path(os.environ['SCI_WORK'])/'reader'; S=Path(os.environ['SCI_WORK'])
d=pickle.load(open(R/'rows.pkl','rb')); base=np.load(R/'trees.npz')['same learner']
out=dict(rows=d['pairs'],y=d['y'].astype(np.float32),fold=d['fold'],X=d['X'],base=base)
# Trees for the rows of the others, without fold k nor their own fold.
sup={}
X,y,f=d['X'],d['y'],d['fold']; pair={}
for k in range(FOLDS):
    p=base.copy()
    for j in range(FOLDS):
        if j==k: continue
        q=tuple(sorted((j,k)))
        if q not in pair: pair[q]=stack(X[~np.isin(f,q)],y[~np.isin(f,q)],seeds=2)
        p[f==j]=chance(pair[q](X[f==j]))
    sup[k]=p.astype(np.float32)
out['support']=sup
side=lambda s:dict(path=s['path'],name=s['name'],code=s['code'][:9000])
dev={p.name for p in (S/'dev').glob('*/*')}
aux=[];models=collections.Counter()
for i in '123':
    V=collections.defaultdict(dict)
    for l in open(S/f'pairs/votes-{i}.jsonl'):
        v=json.loads(l); V[v['key']][v['model']]=v['vote']; models[v['model']]+=1
    for l in open(S/f'pairs/pairs-{i}.jsonl'):
        p=json.loads(l); q=list(V.get(key(p),{}).values())
        if len(q)<2: continue
        assert p['repo'] in dev,p['repo']
        aux.append(dict(repo=p['repo'],a=side(p['a']),b=side(p['b']),y=dict(dup=float(np.mean([v=='dup' for v in q])),near=float(np.mean([v=='near' for v in q])))))
print('aux',len(aux),models)
out['aux']=aux
rng=random.Random(1)
def rewrites(code,name,ext,cands,repo):
    """The original against the closest others."""
    rows=[]
    right=[c for c in cands if c['right'] and c['code']]; wrong=[c for c in cands if not c['right'] and c['code']]
    if right:
        for c,v in [(right[0],1.)]+[(c,0.) for c in wrong[:2]]:
            rows.append(dict(repo=repo,a=dict(path='draft.'+ext,name='',code=code[:9000]),b=dict(path=c['path'],name=c['name'],code=c['code'][:9000]),y=dict(rewrite=v)))
    return rows
corpus={}
for r in json.loads(subprocess.run(['zstd','-dc',str(S/'rewrites/rewr.json.zst')],capture_output=True).stdout):
    corpus[r['name']]={(g['p'],g['n'].split('.')[-1]):g['c'] for g in r['functions']}
gen=[]
for l in open(S/'chances/rw/gen.jsonl'):
    q=json.loads(l)
    if q.get('set')!='gen': continue
    C=corpus.get(q['repo'].split('/')[-1],{})
    gen+=rewrites(q['code'],q['name'],q['file'].rsplit('.')[-1],[dict(path=c['path'],name=c['name'],right=c['right'],code=C.get((c['path'],c['name'].split('.')[-1]))) for c in q['found']],q['repo'])
out['gen']=gen; print('gen',len(gen),sum(g['y']['rewrite'] for g in gen))
dr=[]
E_=R/'executed-rewrites.jsonl'
if E_.exists():
    asked={json.loads(l)['key']:json.loads(l) for l in open(R/'ask-rewrites.jsonl')}; files={}
    last=lambda n:n.rsplit('.')[-1]
    for l in open(E_):
        q=json.loads(l); a=asked[q['key']]; root=S/'dev'/a['lang']/a['repo']; cs=[]
        for c in q['found']:
            p=root/c['path']
            if p not in files: files[p]=p.read_text(errors='replace').split('\n')
            cs.append(dict(path=c['path'],name=c['name'],right=c['path']==a['file'] and last(c['name'])==last(a['name']),code='\n'.join(files[p][c['lines'][0]-1:c['lines'][1]])))
        dr+=rewrites(a['code'],a['name'],a['path'].split('.')[-1],cs,a['repo'])
out['drafts']=dr; print('drafts',len(dr),sum(g['y']['rewrite'] for g in dr))
M=R/'merged.jsonl'
out['merged']=[json.loads(l) for l in open(M)] if M.exists() else []
print('merged',len(out['merged']))
pickle.dump(out,open(R/'modal/data.pkl','wb')); print(Path(R/'modal/data.pkl').stat().st_size)
