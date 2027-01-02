"""The shares to tell, second approach: both draws together; each kind, and inside it the size of the project's list, drawn to the kind by 30 answers."""
import io,contextlib
with contextlib.redirect_stdout(io.StringIO()): exec(open('sank.py').read())
B3=((0,15),(15,50),(50,1e9)); PULL=30
R={h:[(x[0],x[2] or None,(x[4]+x[5])/2) for x in new[h]] for h in new}
for h in('long','short'): R[h]+=[(x[0],x[2],(x[4]+x[5])/2) for x in old[h]]
for h,n in(('copy','audit, copy'),('unused','audit, unused'),('guard','guard'),('check','reuse')): R[h]+=[(r,None,sum(v.values())/2) for r,v in D[n] if len(v)==2]
for h in R:
    m=sum(v for *_,v in R[h])/len(R[h]); g=[[v for _,t,v in R[h] if t and a<=t<b] for a,b in B3]; s=[(sum(x)+PULL*m)/(len(x)+PULL) for x in g]
    print(f"{h:8} {m:.1%} of {len(R[h])} | "+' '.join(f'{x:.1%} ({sum(v)/max(1,len(v)):.0%} of {len(v)})' for x,v in zip(s,g)))
key=json.load(open(B/'trim/batches4/key.json')); 
def rj(f): t=open(f).read(); return {x['n']:x['stay']=='no' for x in json.loads(t[t.index('['):t.rindex(']')+1])}
o=[(rj(B/f"trim/batches4/{k['batch']}.json")[k['n']]+rj(B/f"trim/batches4/answers/{k['batch']}-codex.txt")[k['n']])/2 for k in key]; r=[v for *_,v in R['removal']]; print('removal both draws',f'{(sum(o)+sum(r))/(len(o)+len(r)):.1%}',len(o),len(r))
