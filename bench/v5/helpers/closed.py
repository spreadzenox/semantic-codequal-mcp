"""closed.py count | sheets: the closed part, by RULE.md "How the closed part is counted". Written before its results are back."""
import collections,glob,gzip,hashlib,json,os,random,sys
import numpy as np
sys.path.insert(0,'.'); import train as T
H=lambda s:hashlib.sha256(s.encode()).hexdigest(); known={}
for p in glob.glob('closed/pairs/**/*.gz',recursive=True):
    for l in gzip.open(p,'rt'): r=json.loads(l); known[T.key(r)]=r
asks=[]; why=collections.Counter()
for p in sorted(glob.glob('closed/found/*.gz')):
    for l in gzip.open(p,'rt'):
        d=json.loads(l)
        if 'names' in d: continue
        r=known[d['id']]; a=dict(id=d['id'],repo=r['repo'],commit=r['commit'],lang=r['lang'],plain=0,rank=0,chance=-1.,first=False,sure=False,fits=False,n=0)
        if 'why' in d: why[d['why']]+=1
        else:
            w=d['whole']; F=sorted(w['found'],key=lambda x:-x['order']); a.update(plain=w['plain'],n=d['functions'],sure=w['sure'],sec=w['seconds'][1])
            a['rank']=next((i for i,x in enumerate(F,1) if x['right'] or x['twin']),0)
            if F: a.update(chance=F[0]['chance'],first=F[0]['right'] or F[0]['twin'],fits=F[0]['fits'],top=F[0])
        asks.append(a)
lack=len(known)-len(asks); print(len(known),'closed pairs,',len(asks),'answered,',lack,'of a repository not fetched or stopped;',dict(why),len({a['repo'] for a in asks}),'repositories',len({(a['repo'],a['commit']) for a in asks}),'commits')
top=sorted(range(len(asks)),key=lambda i:-asks[i]['chance'])[:round(.15*len(asks))]
if sys.argv[1]=='count':
    allp=range(len(asks)); sh=lambda f,pick:T.share(T.commits(asks,[f(a) for a in asks],pick)); three=lambda a:0<a['rank']<=3
    print('first 3',sh(three,allp),'| first',sh(lambda a:a['rank']==1,allp),'| first 10',sh(lambda a:0<a['rank']<=10,allp)); print('plain: first 3',sh(lambda a:0<a['plain']<=3,allp),'| first',sh(lambda a:a['plain']==1,allp))
    d=[(0<a['rank']<=3)-(0<a['plain']<=3) for a in asks]; print('first 3, more than the plain one',T.share(T.commits(asks,d,allp)))
    print(f"15 %: {len(top)} pairs, level {asks[top[-1]]['chance']:.3f}, right by the commit {np.mean([asks[i]['first'] for i in top]):.1%}; {len({asks[i]['repo'] for i in top})} repositories; share of commits told {len({(asks[i]['repo'],asks[i]['commit']) for i in top})/len({(a['repo'],a['commit']) for a in asks}):.1%}")
    s=[a for a in asks if a['sure']]; print(f"speaks by itself: {len(s)} pairs, {len(s)/len(asks):.1%}, right by the commit {np.mean([a['first'] for a in s]):.1%}, {len({a['repo'] for a in s})} repositories")
    for name,of in (('language',lambda a:a['lang']),('functions',lambda a:'< 500' if a['n']<500 else '< 2,000' if a['n']<2000 else '< 10,000' if a['n']<10000 else 'more')):
        g=collections.defaultdict(list); [g[of(a)].append(i) for i,a in enumerate(asks) if a['n']]
        for k,v in sorted(g.items(),key=lambda x:-len(x[1])): print(f'  {name} {k:12} {len(v):5} pairs, first 3',sh(three,v),'plain',sh(lambda a:0<a['plain']<=3,v),'(under 30: nothing to conclude)' if len(v)<30 else '')
    print('seconds a function: median, 95 %, most',[round(float(x),3) for x in np.quantile([a['sec'] for a in asks if 'sec' in a],[.5,.95,1])])
if sys.argv[1]=='sheets':
    by={}
    for i in top:
        a=asks[i]; r=a['repo']
        if r not in by or H('judge:'+a['id'])<H('judge:'+by[r]['id']): by[r]=a
    R=sorted(by,key=lambda r:H('judge:'+r))[:100]; out=[]
    for n,r in enumerate(R):
        a=by[r]; k=known[a['id']]; t=a['top']; out.append(dict(id=H('sheet:'+a['id'])[:10],kind='closed',repo=r,lang=k['lang'],path=k['path'],name=k['name'],first=k['first'],code=k['code'],lines=t['lines'],chance=a['chance'],right=bool(a['first']),second=n<30,helper=dict(path=t['path'],name=t['name'],code=t['code'])))
    open('closed/items.jsonl','w').writelines(json.dumps(o)+'\n' for o in out); print(len(out),'items,',sum(o['second'] for o in out),'for the second reader')
