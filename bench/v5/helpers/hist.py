"""At each of the last commits of a history: what the search says of the functions it added or changed, and what check says today."""
import gzip,json,os,re,shutil,subprocess,sys,time
from concurrent.futures import ThreadPoolExecutor
A,T,OUT=sys.argv[1:]; LAST=int(os.environ.get('LAST','400')); S=time.time(); os.makedirs(OUT+'/found',exist_ok=True)
def one(a):
    n=a['repo'].replace('/','__'); g=f'{T}/{n}'; t=time.time()
    run=lambda *c,**k: subprocess.run(['git','-C',g,*c],capture_output=True,text=True,errors='replace',timeout=300)
    subprocess.run(['git','clone','-q',f"https://github.com/{a['repo']}",g],capture_output=True,timeout=900,env=dict(os.environ,GIT_TERMINAL_PROMPT='0'))
    all_=run('rev-list','--first-parent','--no-merges',a['commit']).stdout.split(); c=[x for x in all_[:LAST*2]][:LAST][::-1]; k=said=0; bad=[]
    if not c: return n,'no commits'
    with gzip.open(f'{OUT}/found/{n}.jsonl.gz','wt') as o:
        for sha in c:
            if time.time()-S>4.3*3600: bad.append('no time'); break
            if run('checkout','-q','-f',sha).returncode: bad.append('checkout'); continue
            run('clean','-fdq')
            for l in ('CLAUDE.md','.claude','.mcp.json'): shutil.rmtree(f'{g}/{l}',ignore_errors=True)
            d=run('diff','-U0','--no-color','--no-ext-diff','--diff-filter=d','--find-renames',sha+'~1',sha); files=[]
            for l in d.stdout.split('\n'):
                if l.startswith('+++ b/'): files.append([l[6:].rstrip('\t'),[]])
                elif files and (m:=re.match(r'@@ -\S+ \+(\d+)(?:,(\d+))? @@',l)) and m[2]!='0': files[-1][1].append([int(m[1]),int(m[1])+int(m[2] or 1)-1])
            files=[f for f in files if f[1]]
            if not files or len(files)>150: continue
            open(f'{T}/{n}.asks','w').write(json.dumps({'id':sha,'changed':files})+'\n')
            try:
                r=subprocess.run([os.environ['FEW'],g,f'{T}/{n}.cache',f'{T}/{n}.asks'],capture_output=True,text=True,errors='replace',timeout=600)
                if r.returncode: bad.append(r.stderr[-300:])
                rows=[l for l in r.stdout.split('\n') if l.startswith('{') and '"names"' not in l[:12]]; o.write('\n'.join(rows)+'\n' if rows else ''); said+=len(rows)
                q=subprocess.run([os.environ['SCI'],'check','--base',sha+'~1','--json'],cwd=g,capture_output=True,text=True,errors='replace',timeout=600)
                try: v=json.loads(q.stdout)
                except ValueError: v={'failed':q.stderr[-200:]}
                o.write(json.dumps({'commit':sha,'today':[{'path':x.get('path'),'name':x.get('name'),'lines':x.get('lines'),'repeats':x.get('repeats')} for x in v.get('alerts',[])],'checked':v.get('checked'),'failed':v.get('failed')})+'\n'); k+=1
            except subprocess.TimeoutExpired: bad.append('time')
    shutil.rmtree(g,ignore_errors=True); return n,f'{k} commits of {len(all_)}, {said} functions, {bad[:3]}, {time.time()-t:.0f} s'
def safe(a):
    try: return one(a)
    except Exception as e: return a['repo'],'failed '+type(e).__name__+str(e)[:200]
with ThreadPoolExecutor(3) as p:
    for x in p.map(safe,[json.loads(l) for l in open(A)]): print(*x,flush=True)
