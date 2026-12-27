"""Copies that a later commit merged: two functions that look alike, and a commit after which one calls the other, or both a new one."""
import json,re,subprocess,sys,os,shutil,random,collections,hashlib
from pathlib import Path
R=Path(os.environ['SCI_WORK'])/'reader'; DEV=Path(os.environ['SCI_WORK'])/'dev'; B=Path(os.environ['SCI_WORK'])/'reader/bin/functions'
EXT={'py','js','ts','tsx','jsx','mjs','go','rs','c','h','cc','cpp','hpp','cxx','cs','rb','php'}
SKIP=re.compile(r'(^|/)(vendor|node_modules|dist|build|third_party|generated|external)/|\.min\.|\.pb\.|\.designer\.',re.I)
DEPTH=1500
word=re.compile(r'\w+|[^\w\s]')
def git(d,*a,inp=None,t=300): return subprocess.run(['git','-c','core.hooksPath=/dev/null','-C',str(d),*a],input=inp,capture_output=True,timeout=t).stdout
def shingles(code):
    w=word.findall(code); return {hash(tuple(w[i:i+4])) for i in range(len(w)-3)}, len(w)
def last(n): return re.split(r'[.:]',n)[-1]
def one(lang,name,commit):
    d=R/'tmp-mine'; shutil.rmtree(d,ignore_errors=True); d.mkdir()
    git(d,'init','-q','.')
    try: subprocess.run(['git','-c','core.hooksPath=/dev/null','-C',str(d),'fetch','-q','--depth',str(DEPTH),'https://github.com/'+name.replace('__','/'),commit or 'HEAD'],capture_output=True,timeout=300)
    except subprocess.TimeoutExpired: return None
    log=git(d,'log','--first-parent','--no-renames','--numstat','--format=@%H','-m','FETCH_HEAD',t=600).decode(errors='replace')
    commits=[];cur=None
    for l in log.split('\n'):
        if l.startswith('@'): cur=(l[1:],[]);commits.append(cur)
        elif l and cur:
            x=l.split('\t')
            if len(x)==3 and x[0]!='-' and x[2].rsplit('.')[-1] in EXT and not SKIP.search(x[2]): cur[1].append((int(x[0]),int(x[1]),x[2]))
    commits=[(c,f) for c,f in commits[:-1] if 1<=len(f)<=25 and sum(x[1] for x in f)>=8 and any(x[1]>x[0] for x in f)]
    # Contents before and after.
    want=[]
    for c,f in commits:
        for _,_,p in f: want+=[(c+'~1',p),(c,p)]
    want=[w for w in want if '\n' not in w[1]]
    texts={}
    raw=git(d,'cat-file','--batch',inp=''.join(f'{c}:{p}\n' for c,p in want).encode(),t=900); at=0
    for w in want:
        e=raw.find(b'\n',at)
        if e<0: break
        h=raw[at:e].split(); at=e+1
        if h and h[-1]!=b'missing' and len(h)==3:
            n=int(h[2])
            if n<300000: texts[w]=raw[at:at+n].decode(errors='replace')
            at+=n+1
    del raw
    keys=list(texts); inp=''.join(json.dumps(dict(key=i,path=k[1],code=texts[k]))+'\n' for i,k in enumerate(keys))
    run=subprocess.run([str(B)],input=inp.encode(),capture_output=True,timeout=1200); fun={}
    for l in run.stdout.splitlines():
        x=json.loads(l); fun[keys[x['key']]]=x['functions']
    rows=[];seen=set();rng=random.Random(name)
    for c,f in commits:
        old={};new={}
        for _,_,p in f:
            for side,at in ((old,c+'~1'),(new,c)):
                if (at,p) in fun:
                    L=texts[at,p].split('\n')
                    for n,a,b in fun[at,p]:
                        if n and b-a>=3: side.setdefault((p,n),'\n'.join(L[a-1:b]))
                        elif n and side is new: side.setdefault((p,n),'\n'.join(L[a-1:b]))
        if not old or len(old)>600: continue
        S={k:shingles(v) for k,v in old.items()}; ks=[k for k in old if 25<=S[k][1]<=1500]
        changed={k for k in ks if new.get(k)!=old[k]}
        if not changed: continue
        born={last(k[1]) for k in new if k not in old}
        def calls(code,n): return re.search(r'(?<![\w])'+re.escape(n)+r'\s*[(<!]',code.split('\n',1)[-1] if '\n' in code else code) is not None
        pos,neg=[],[]
        for i,a in enumerate(ks):
            for b in ks[i+1:]:
                if a not in changed and b not in changed: continue
                x,y=S[a][0],S[b][0]
                if min(len(x),len(y))*2<max(len(x),len(y)): continue
                j=len(x&y)/max(1,len(x|y))
                if j<.35: continue
                na,nb=new.get(a),new.get(b); la,lb=last(a[1]),last(b[1])
                lost=lambda o,n: n is not None and len(word.findall(n))<.7*len(word.findall(o))
                merged=False
                if na and nb:
                    if lost(old[a],na) and la!=lb and calls(na,lb) and not calls(old[a],lb): merged=True
                    elif lost(old[b],nb) and la!=lb and calls(nb,la) and not calls(old[b],la): merged=True
                    elif lost(old[a],na) and lost(old[b],nb) and any(calls(na,g) and calls(nb,g) for g in born if len(g)>2): merged=True
                row=dict(repo=name,commit=c,jac=round(j,2),a=dict(path=a[0],name=a[1],code=old[a][:9000]),b=dict(path=b[0],name=b[1],code=old[b][:9000]))
                h=hashlib.md5((old[a]+old[b]).encode()).hexdigest()
                if h in seen: continue
                if merged: seen.add(h); pos.append(row|dict(y=dict(merged=1.)))
                elif na is not None and nb is not None and not lost(old[a],na) and not lost(old[b],nb): neg.append((h,row|dict(y=dict(merged=0.))))
        rng.shuffle(neg); pos=pos[:6]
        for h,r in neg[:2+2*len(pos)]: seen.add(h); rows.append(r)
        rows+=pos
    shutil.rmtree(d,ignore_errors=True)
    return len(commits),rows
if __name__=='__main__':
    out=R/'merged.jsonl'; done=set((R/'merged.done').read_text().split()) if (R/'merged.done').exists() else set()
    for p in sorted(DEV.glob('*/*')):
        if p.name in done: continue
        if len(sys.argv)>1 and p.name!=sys.argv[1]: continue
        try: got=one(p.parent.name,p.name,None)
        except Exception as e: got=None; print(p.name,type(e).__name__,str(e)[:100],flush=True)
        with open(R/'merged.done','a') as o: o.write(p.name+'\n')
        if not got: print(p.name,'not read',flush=True); continue
        n,rows=got
        with open(out,'a') as o: o.writelines(json.dumps(r)+'\n' for r in rows)
        print(p.name,n,'commits',sum(r['y']['merged'] for r in rows),'merged',len(rows),'rows',flush=True)
