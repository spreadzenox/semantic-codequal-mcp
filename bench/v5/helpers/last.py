"""The last sheets: the hundred closed answers and all that would speak by itself in the ten confirm histories, mixed. Sheets a1, a2: both readers; b1…: the first alone."""
import collections,glob,gzip,hashlib,json,random,re
from pathlib import Path
H=lambda s:hashlib.sha256(s.encode()).hexdigest(); src=Path('sheets.py').read_text(); ns={}
exec(src[src.index('ASK="""'):src.index('random.Random(7)')],ns); ASK,show=ns['ASK'],ns['show']
C=[json.loads(l) for l in open('closed/items.jsonl')]; seen={}; n=0
for f in sorted(glob.glob('conf/*.gz')):
    for l in gzip.open(f,'rt'):
        d=json.loads(l)
        if not d.get('sure') or d['found'][0]['fresh']: continue
        x=d['found'][0]; k=(f,d['path'],d['name'],x['path'],x['name']); n+=1
        if k in seen: seen[k]['times']+=1; seen[k]['commits'].append(d['id']); continue
        seen[k]=dict(id=H('sheet:'+' '.join(k))[:10],kind='confirm',repo=Path(f).name[:-9],commits=[d['id']],times=1,lang=d['path'].rsplit('.',1)[-1],path=d['path'],name=d['name'] or '(no name)',first=d['at'][0],code=d['code'],lines=x['lines'],chance=x['chance'],helper=dict(path=x['path'],name=x['name'],code=x['code']))
A=sorted(seen.values(),key=lambda k:H('judge:'+k['id'])); print(n,'said,',len(A),'once each'); assert len(A)<=60
for i,a in enumerate(A): a['second']=i<30
cut=[a for a in A if a['lines'][1]>a['first']+len(a['code'].split('\n'))-1]; print('marked lines beyond what was kept of the function:',len(cut))
O=Path('last'); (O/'answers').mkdir(parents=True,exist_ok=True); rng=random.Random(31); key=open(O/'key.jsonl','w')
for t,I,n in (('a',[i for i in C+A if i['second']],2),('b',[i for i in C+A if not i['second']],3)):
    rng.shuffle(I)
    for s in range(n):
        p=I[s::n]; name=f'last-{t}{s+1}'; (O/f'{name}.txt').write_text(ASK.format(n=len(p),out=f'{O.resolve()}/answers/{name}-JUDGE.txt')+'\n'+''.join(map(show,p))); print(name,len(p),(O/f'{name}.txt').stat().st_size)
        for i in p: key.write(json.dumps({k:v for k,v in i.items() if k!='code'}|{'sheet':name})+'\n')
(O/'sheets.sha256').write_text(''.join(f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n" for p in sorted(O.glob('last-*.txt'))))
