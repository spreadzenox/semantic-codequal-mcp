"""The recipe of reuse.model, out of fold on rows and rewrites, against the learner of the stack on the same mixture."""
from pathlib import Path
import json,sys,pickle,numpy as np
sys.path.insert(0,str(Path(__file__).resolve().parents[1])); import train_chance as tc; from reader import odds,chance
d=pickle.load(open('rows.pkl','rb')); X,y,f,now=d['X'],d['y'],d['fold'],d['now'].astype(bool); M=np.load('mix.npz'); W=[json.loads(l) for l in open('rwrows.jsonl')]
U=np.array([w['x'][:-1] for w in W],np.float32); A=np.vstack([X,U]); Y=M['Y']; F=M['F']; signs=[tc.SIGNS.get(n,0) for n in d['names'][:-4]]
more=tc.easier(f,X[:,:-4],y,np.ones(len(y)),signs,~now); older=more*M['older']; ok=np.isfinite(A[:,-1]); w=M['w']
s=odds(M['s2']*0+.5)
for k in range(5): m=ok&(F!=k); s[F==k]=odds(tc.Learnt(A[m],Y[m],w[m],signs+[1,1,1,-1],older[m],150).predict(A[F==k]))
np.savez('mix-recipe.npz',**{k:M[k] for k in M.files if k!='s2'},s2=s); print(np.corrcoef(s,M['s2'])[0,1])
