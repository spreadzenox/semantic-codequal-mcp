"""final.py load | trees | texts | stack …: the last training, from the search of the frozen program on all open pairs and on functions taken by chance"""
import sys,gzip,json,glob,pickle,hashlib,os,numpy as np
sys.path.insert(0,'.'); import train as T,lightgbm as lgb
W=os.environ.get('W','g/')
def load():
    known={}
    for p in glob.glob('open/*.gz'):
        for l in gzip.open(p,'rt'): r=json.loads(l); known[T.key(r)]=r
    asks=[]; X=[]; y=[]; q=[]; texts=gzip.open(W+'texts.jsonl.gz','wt',compresslevel=3); names=None; why={}
    for p in sorted(glob.glob(W+'found/*.gz')):
        repo=os.path.basename(p)[:-9].replace('__','/',1)
        for l in gzip.open(p,'rt'):
            d=json.loads(l)
            if 'names' in d: names=d['names']; continue
            i=len(asks)
            if d.get('random'): a=dict(id=d['id'],repo=repo,commit='any',lang=d['language'],any=True,path=d['path'],name=d['name'],functions=d['functions']); first,code,found=d['first'],d['code'],d['found']
            else:
                r=known[d['id']]; a={k:r[k] for k in('repo','commit','lang','held','covered','there_before','run','first','path','name','statements')}|dict(id=d['id'],helper=r['helper']['name'],any=False); first,code,found=r['first'],r['code'],[]
                if 'why' in d: why[d['why']]=why.get(d['why'],0)+1
                else: a|=dict(plain=d['whole']['plain'],meaning=d['whole']['meaning'],today=d['today'],functions=d['functions']); found=d['whole']['found']
            asks.append(a); code=code.split('\n'); rows=[]
            for x in found:
                s,e=x['lines']; w='\n'.join(code[max(0,s-first):e-first+1])[:1500]; rows.append([w,x['path'],x['name'],x.get('code') or '']); X.append(np.array(x['f'],'f4')); y.append(bool(x.get('right') or x.get('twin'))); q.append(i)
            texts.write(json.dumps(rows)+'\n')
    texts.close(); np.savez(W+'all.npz',names=np.array(names),asks=np.array(asks,dtype=object),X=np.stack(X),y=np.array(y),q=np.array(q)); print(len(asks),'asks',sum(a['any'] for a in asks),'by chance',len(y),'rows',why)
def get(): z=np.load(W+'all.npz',allow_pickle=True); return list(z['names']),z['asks'].tolist(),z['X'],z['y'],z['q']
fold=lambda r:int(hashlib.sha256(('choose:'+r.lower()).encode()).hexdigest(),16)%5
P=dict(T.SHARED); ROUNDS=300
def weights(asks,q,light):
    w=T.weights(asks,None,q); any_=np.array([a['any'] for a in asks]); return np.where(any_[q],w*light,w)
def order(X,y,q,w,can):
    m=can[q]; return lgb.train(dict(P,objective='lambdarank',lambdarank_truncation_level=8),lgb.Dataset(X[m],y[m].astype(int),weight=w[m],group=np.bincount(q[m])[np.unique(q[m])]),ROUNDS)
def speak(X,y,q,w): return lgb.train(dict(P,objective='binary'),lgb.Dataset(X,y.astype(int),weight=w),ROUNDS)
def oof(X,y,q,asks,light=1.):
    f=np.array([fold(a['repo']) for a in asks]); can=np.zeros(len(asks),bool); can[q[y]]=True; w=weights(asks,q,light); s=np.zeros(len(y)); c=np.zeros(len(y))
    for k in range(5): tr=f[q]!=k; te=~tr; s[te]=order(X[tr],y[tr],q[tr],w[tr],can).predict(X[te]); c[te]=speak(X[tr],y[tr],q[tr],w[tr]).predict(X[te])
    return s,c
def top(s,q,n):
    o=np.lexsort((-s,q)); return o[np.r_[0,np.flatnonzero(np.diff(q[o]))+1]]
def show(name,s,c,y,q,asks):
    n=len(asks); any_=np.array([a['any'] for a in asks]); pick=np.flatnonzero(~any_); r=T.ranks(s,y,q,n); t=top(s,q,n); t0=t[~any_[q[t]]]; ta=t[any_[q[t]]]; o=t0[np.argsort(-c[t0])]
    print(f"{name:26}",T.share(T.commits(asks,r==1,pick)),T.share(T.commits(asks,(r>0)&(r<=3),pick)),end='  '); out=[]
    for k in(.1,.15,.2,.25,.3): z=o[:int(k*len(pick))]; lim=c[z[-1]]; out.append(f"{int(100*k)}%:{y[z].mean():.2f}/{100*(c[ta]>=lim).sum()/any_.sum():.1f}")
    print('told: right by the commit / functions by chance told %:',' '.join(out),flush=True)
def place(s,q):
    o=np.lexsort((-s,q)); p=np.empty(len(q),int); st=np.searchsorted(q[o],q[o]); p[o]=np.arange(len(q))-st; return p
if __name__=='__main__':
    if sys.argv[1]=='load': load(); sys.exit()
    names,asks,X,y,q=get(); n=len(asks)
    if sys.argv[1]=='trees':
        for light in(0.,.3,1.):
            if light==0: m=~np.array([a['any'] for a in asks])[q]; 
            s,c=oof(X,y,q,asks,max(light,1e-6)); show(f'trees, chance ones {light}',s,c,y,q,asks); np.savez(W+f'oof-{light}.npz',s=s,c=c)
    if sys.argv[1]=='texts':
        s=np.load(W+'oof-1.0.npz')['s']; p=place(s,q); start=np.searchsorted(q,np.arange(n)); out=[]
        for i,l in enumerate(gzip.open(W+'texts.jsonl.gz','rt')):
            rows=json.loads(l); a=asks[i]; b=start[i]; out.append(dict(repo=a['repo'],lang=a['lang'],path=a['path'],name=a['name'],any=a['any'],rows=[(j,*r,bool(y[b+j]),int(p[b+j])) for j,r in enumerate(rows) if (p[b+j]<24 or y[b+j]) and r[0].strip() and r[3]]))
        pickle.dump(out,open(W+'texts.pkl','wb')); print(sum(len(d['rows']) for d in out),'rows')
    if sys.argv[1]=='stack':
        base=np.load(W+'oof-1.0.npz'); p=place(base['s'],q); start=np.searchsorted(q,np.arange(n)); show('trees',base['s'],base['c'],y,q,asks)
        for f in sys.argv[2:]:
            f,_,most=f.partition(':'); z=np.load(f); D=pickle.load(open(W+'texts.pkl','rb')); v=np.full(len(y),np.nan,'f4'); v[[start[i]+D[i]['rows'][j][0] for i,j in z['at']]]=z['s']
            v[p>=int(most or 24)]=np.nan; b=np.full(n,-np.inf,'f4'); ok=~np.isnan(v); np.maximum.at(b,q[ok],v[ok]); d=v-b[q]; Z=np.stack([np.where(ok,v,-99),np.where(ok,d,-99)],1).astype('f4')
            s,c=oof(np.hstack([X,Z]),y,q,asks); show(f'{os.path.basename(f)} {most}',s,c,y,q,asks); np.savez(W+f'stack-{os.path.basename(f)[:-4]}-{most or 24}.npz',s=s,c=c)
