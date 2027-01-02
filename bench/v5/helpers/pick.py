"""items for the readers: what the search says in the ten histories (each function and helper once), of functions taken by chance in the open repositories, and 60 open pairs as the commits made them"""
import gzip,json,glob,random,hashlib,collections,sys,numpy as np
import final as F
rng=random.Random(11); I=[]; hid=lambda *a: hashlib.sha1(' '.join(map(str,a)).encode()).hexdigest()[:10]
def callable_(path,name):
    c,_,own=name.replace('::','.').rpartition('.'); f=path.rsplit('/',1)[-1]; stem,_,end=f.partition('.')
    return own not in('_','__init__','__construct','constructor','init','initialize','') and c.split('.')[-1]!=own and not(end in('cs','java') and own==stem)
H=[]; seen=set(); n=0
for p in sorted(glob.glob('hist/*.gz')):
    for l in gzip.open(p,'rt'):
        d=json.loads(l)
        if 'seconds' not in d: continue
        n+=1; f=[x for x in d['found'] if not x['fresh'] and x['code'] and callable_(x['path'],x['name'])][:1]
        if not f or f[0]['chance']<.3 or not callable_(d['path'],d['name'] or 'x'): continue
        x=f[0]; k=(p,d['path'],d['name'],x['path'],x['name'])
        if k in seen: continue
        seen.add(k); H.append(dict(id=hid(*k),kind='history',repo=p[5:-9],commit=d['id'],lang=d['path'].rsplit('.',1)[-1],path=d['path'],name=d['name'] or '(no name)',first=d['at'][0],code=d['code'],lines=x['lines'],chance=x['chance'],helper=dict(path=x['path'],name=x['name'],code=x['code'])))
print(n,'functions of histories;',len(H),'said once each',collections.Counter(int(h['chance']*10) for h in H),collections.Counter(h['repo'] for h in H))
for lo,hi,m in((.3,.4,25),(.4,.5,40),(.5,.6,50),(.6,1.1,60)):
    s=[h for h in H if lo<=h['chance']<hi]; rng.shuffle(s); c=collections.Counter(); t=[]
    for h in s:
        if c[h['repo']]<max(6,m//3) and len(t)<m: c[h['repo']]+=1; t.append(h)
    I+=t; print(lo,len(s),'taken',len(t))
names,asks,X,y,q=F.get(); z=np.load('g/oof-1.0.npz'); s,c=z['s'],z['c']; t=F.top(s,q,len(asks)); any_=np.array([a['any'] for a in asks]); start=np.searchsorted(q,np.arange(len(asks)))
C=[i for i in t if any_[q[i]] and c[i]>=.4]; rng.shuffle(C); rs=set(); C=[i for i in C if not(asks[q[i]]['repo'] in rs or rs.add(asks[q[i]]['repo']))]; hi=[i for i in C if c[i]>=.5][:40]; lo=[i for i in C if c[i]<.5][:20]; want={asks[q[i]]['id']:(i-start[q[i]],float(c[i])) for i in hi+lo}
pairs=[i for i,a in enumerate(asks) if not a['any']]; rng.shuffle(pairs); rs=set(); P={}
for i in pairs:
    if asks[i]['repo'] not in rs and len(P)<60: rs.add(asks[i]['repo']); P[asks[i]['id']]=asks[i]
sys.path.insert(0,'.'); T=F.T
for a in {asks[q[i]]['repo'] for i in hi+lo}:
    for l in gzip.open('g/found/'+a.replace('/','__')+'.jsonl.gz','rt'):
        d=json.loads(l)
        if d.get('random') and d['id'] in want:
            j,ch=want[d['id']]; x=d['found'][j]
            if callable_(x['path'],x['name']) and callable_(d['path'],d['name'] or 'x'): I.append(dict(id=hid('any',d['id']),kind='chance',repo=a,lang=d['language'],path=d['path'],name=d['name'],first=d['first'],code=d['code'],lines=x['lines'],chance=ch,helper=dict(path=x['path'],name=x['name'],code=x['code'])))
for p in glob.glob('open/*.gz'):
    for l in gzip.open(p,'rt'):
        r=json.loads(l); k=T.key(r)
        if k in P: I.append(dict(id=hid('pair',k),kind='pair',repo=r['repo'],lang=r['lang'],path=r['path'],name=r['name'],first=r['first'],code=r['code'],lines=r['run'],chance=None,helper=dict(path=r['helper']['path'],name=r['helper']['name'],code=r['helper']['code'])))
print(len(I),collections.Counter(i['kind'] for i in I)); open('items.jsonl','w').writelines(json.dumps(i)+'\n' for i in I)
