"""settle.py <seeds…>: what is told where the reader is believed and where `reuse.model` is, each seed: gain, announced against observed, languages.
The setting of `announced` in `crates/sci-engine/src/model.rs` comes from here (set on commits and rewrites, first seed)."""
from pathlib import Path
import sys,json,pickle,numpy as np
from scipy.optimize import minimize
sys.path.insert(0,str(Path(__file__).resolve().parents[1])); from reader import chance
M=dict(np.load('mix-recipe.npz')); s1,s2,Y,F,isrow,w,older=(M[k] for k in('s1','s2','Y','F','isrow','w','older'))
d=pickle.load(open('rows.pkl','rb')); n=len(d['y']); now=d['now'].astype(bool); repo=np.array([p['repo'] for p in d['pairs']]); lang=np.array([p['lang'] for p in d['pairs']]); names,ri=np.unique(repo,return_inverse=True); base=np.load('trees.npz')['chance']
W=[json.loads(l) for l in open('rwrows.jsonl')]; gone=np.array([x['gone'] for x in W]); G=np.r_[np.zeros(n,bool),gone]; there=~isrow&~G; out=~isrow&G; pr=np.r_[now,np.zeros(len(W),bool)]; ev=1/np.bincount(ri)[ri]; ew=np.r_[ev,np.ones(len(W))]
def even(m): c=np.bincount(ri[m[:n]],minlength=len(names)); return np.r_[1/np.maximum(c,1)[ri],np.ones(len(W))]
def ap(p,t,v=None): v=np.ones(len(t)) if v is None else v; o=np.argsort(-p,kind='stable'); c=np.cumsum((v*t)[o]); return np.sum(c/np.maximum(np.cumsum(v[o]),1e-9)*(v*t)[o])/c[-1]
rng=np.random.default_rng(5); draws=[np.bincount(rng.integers(0,len(names),len(names)),minlength=len(names))[ri] for _ in range(2000)]
def gain(p,m):
    t=Y[:n][m]; g=[ap(p[m],t,v[m])-ap(base[m],t,v[m]) for v in draws if (v[m]*t).sum()>0]; return ap(p[m],t),ap(p[m],t)-ap(base[m],t),*np.percentile(g,[2.5,97.5])
g=s2-s1>1.5
def setting(s,m,wt): C=np.c_[np.ones(m.sum()),s[m],older[m]]; return minimize(lambda q:np.average(np.logaddexp(0,C@q)-Y[m]*(C@q),weights=wt[m]),[0,.8,0]).x
def bands(c,m,tag):
    v=even(m) if m[:n].any() else w; s=[]
    for lo,hi in ((0,.1),(.1,.3),(.3,.5),(.5,.6),(.6,.7),(.7,1.01)):
        b=m&(c>=lo)&(c<hi); s.append(f"{np.average(c[b],weights=v[b]):.2f}/{np.average(Y[b],weights=v[b]):.2f} ({b.sum()})" if b.any() else '-')
    print(f"    {tag:10}",'  '.join(s))
def report(tag,c):
    print(f"  {tag}: AP %.3f %+.3f (%+.3f to %+.3f)"%gain(c[:n],np.ones(n,bool)),"printed %.3f %+.3f (%+.3f to %+.3f)"%gain(c[:n],now),f"| rewrites: right told {np.mean((c>=.5)[there]&(Y[there]==1)):.0%} wrong {np.mean((c>=.5)[there]&(Y[there]==0)):.1%} gone {np.mean((c>=.5)[out]):.1%}")
    bands(c,isrow,'rows'); bands(c,pr,'printed'); bands(c,~isrow,'rewrites')
report('trees as shipped, left out',chance(s2))
for name in sys.argv[1:]:
    z=np.load(f'oof/{name}.npy')[0][:,0]; Z={}; stem=dict(S17f='rwz-',S17f1='rwz1-',S17f2='rwz2-')[name]
    for k in range(5):
        for l in open(f'{stem}{k}.jsonl'): q=json.loads(l); Z[q[0]]=q[1]
    s=(np.r_[z,[Z[x['i']] for x in W]]+s1)/2; print('==',name,'alone AP %.3f'%ap(z,Y[:n]))
    for tag,wt in (('set on commits and rewrites',w),('set on commits',even(isrow)*isrow)):
        c=chance(s2)
        for k in range(5): q=setting(s,(F!=k)&~g&(wt>0),wt); h=(F==k)&~g; c[h]=chance(q[0]+q[1]*s[h])
        if name==sys.argv[1] and wt is w: keep=c
        report(tag,c); print('    setting on all',setting(s,~g&(wt>0),wt).round(3))
for l in sorted(set(lang)): m=lang==l; print(f"  {l:11}{m.sum():4} pairs %.3f %+.3f (%+.3f to %+.3f)"%gain(keep[:n],m))
# What is told, against the rules alone (renamed copies first, then the share of common pieces), language by language.
X=d['X']; at=list(d['names']).index; rule=np.where(X[:,at('renamed')]>0,2,0)+np.nan_to_num(X[:,at('grams')]); fin=keep[:n]; t=Y[:n]
for l in ('all',*sorted(set(lang))):
    m=np.ones(n,bool) if l=='all' else lang==l; g=[ap(fin[m],t[m],v[m])-ap(rule[m],t[m],v[m]) for v in draws if (v[m]*t[m]).sum()>0]
    print(f"  {l:11}{m.sum():5} pairs, rules {ap(rule[m],t[m]):.3f}, trees {ap(base[m],t[m]):.3f}, told {ap(fin[m],t[m]):.3f}; told - rules %+.3f to %+.3f"%tuple(np.percentile(g,[2.5,97.5])))
