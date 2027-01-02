"""RULE.md, "A call, or nearly": both ways on the open pairs, the level by the commits, then the answers already read."""
# Run from the folder that holds g2/all.npz, n0/ (the read items asked again) and read/.
import os; os.environ['W']='g2/'
import sys,gzip,json,collections,numpy as np,lightgbm as lgb,final as F
sys.argv=['x']; from got import K,V
names,asks,X,y,q=F.get(); n=len(asks); any_=np.array([a['any'] for a in asks]); C=collections.Counter
ix={k:i for i,k in enumerate(names)}
def fit(X): g=lambda k:X[:,ix[k]]; return (g('acts_there')==0)&(g('statements_here')<=1)&(g('otherwise')==0)&(g('torn')==0)&(g('apart')==0)&(g('misfit')==0)
both=[(v['sonnet'],v['codex']) for v in V.values() if len(v)==2]; P={s:np.mean([c=='call' for t,c in both if t==s]) for s in('call','near','no')}; print('Codex says call when Sonnet says',{k:round(float(v),2) for k,v in P.items()},len(both))
def mean(i): v=V[i]; return ((v['sonnet']=='call')+(v['codex']=='call' if 'codex' in v else P[v['sonnet']]))/2
def hist():
    out=[]
    for f in __import__('glob').glob('n0/*.gz'):
        for l in gzip.open(f,'rt'):
            d=json.loads(l)
            if d.get('new') is True and d['found']: out.append((d['id'],d['found'],np.array([x['f'] for x in d['found']],'f4')))
    return out
import hashlib; hid=lambda *a: hashlib.sha1(' '.join(map(str,a)).encode()).hexdigest()[:10]; CH={a['id']:hid('any',a['id']) for a in asks if a['any'] and hid('any',a['id']) in V}
H=hist(); open_={a['repo'].lower() for a in asks}; print('read again',len(H),'their repositories among the open',len({K[i]['repo'].replace('__','/',1).lower() for i,*_ in H}&open_)); print('conditions met, share of rows: right',fit(X)[y].mean().round(3),'wrong',fit(X)[~y].mean().round(4))
for c in('acts_there','statements_here','otherwise','torn','apart','misfit'):
    g=X[:,ix[c]]; ok=g<=(1 if c=='statements_here' else 0); print(f'   {c:16} right rows that pass {ok[y].mean():.2f}, wrong {ok[~y].mean():.2f}')
light=1.; w=F.weights(asks,q,light); can=np.zeros(n,bool); can[q[y]]=True; start=np.searchsorted(q,np.arange(n))
for name,cols in (('S',slice(0,62)),('T',slice(0,72))):
    Z=X[:,cols]; s,c=F.oof(Z,y,q,asks,light); F.show(name+', trees',s,c,y,q,asks); np.savez(f'g2/oof-{name}.npz',s=s,c=c)
    m1,m2=F.order(Z,y,q,w,can),F.speak(Z,y,q,w)
    for filt in((True,) if name=='S' else (False,True)):
        t=F.top(s,q,n); ok=fit(X)[t] if filt else np.ones(len(t),bool); a=any_[q[t]]; ca=np.sort(c[t][a&ok])[::-1]; most=int(.005*any_.sum()); L=float(np.nextafter(ca[most],1)) if len(ca)>most else 0.
        told=ok&(c[t]>=L); print(f"== {name}{' and the conditions' if filt else ''}: level {L:.3f}; pairs told {(told&~a).sum()/(~any_).sum():.1%}, right by the commit {y[t][told&~a].mean():.1%}; by chance told {(told&a).sum()} of {any_.sum()}")
        r=[]; other=C()
        for i,rows,M in H:
            Q=M[:,cols]; j=int(np.argmax(m1.predict(Q))); h=K[i]['helper']; ch=float(m2.predict(Q[j:j+1])[0])
            if ch<L or filt and not fit(M[j:j+1])[0]: continue
            if (rows[j]['path'],rows[j]['name'])!=(h['path'],h['name']): other['history, another function named']+=1; continue
            r.append((i,'history',ch))
        for k in t:
            z=asks[q[k]]
            if z['any'] and z['id'] in CH: 
                i=CH[z['id']]
                if c[k]<L or filt and not fit(X[k:k+1])[0]: continue
                r.append((i,'chance',float(c[k])))
        if r: print('   read answers that pass',len(r),C(V[i]['sonnet'] for i,*_ in r),'both kinds',C((k,V[i]['sonnet']) for i,k,_ in r),f"call by the mean of the two {np.mean([mean(i) for i,*_ in r]):.0%}",dict(other))
        json.dump(r,open(f"g2/pass-{name}{int(filt)}.json",'w'))
