import json,glob,re,collections
K={(k:=json.loads(l))['id']:k for l in open('read/key.jsonl')}; V=collections.defaultdict(dict)
for f in glob.glob('read/answers/*.txt'):
    j=f.rsplit('-',1)[1][:-4]
    for l in open(f):
        m=re.match(r'\W*([0-9a-f]{10})\W+(\w+)',l)
        if m and m[1] in K: V[m[1]][j]=m[2].lower()
if __name__=='__main__':
    C=collections.defaultdict(collections.Counter)
    for i,v in V.items():
        for j,w in v.items(): k=K[i]; C[j,k['kind'],'' if k['chance'] is None else int(k['chance']*10)][w]+=1
    for k in sorted(C,key=str): print(k,dict(C[k]))
