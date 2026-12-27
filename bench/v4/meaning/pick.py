"""Repositories to learn from: permissive, ten languages, none of the measured or sealed ones."""
import json,subprocess,random,sys,time
C=json.load(open('../corpus.json'))
ban={r['repo'].lower() for v in C.values() for r in v}; banname={b.split('/')[1] for b in ban}
L={"python":"Python","typescript":"TypeScript","javascript":"JavaScript","go":"Go","rust":"Rust","c":"C","cpp":"C++","csharp":"C#","ruby":"Ruby","php":"PHP"}
out={}
for k,label in L.items():
    found={}
    for lic in ("mit","apache-2.0","bsd-3-clause"):
        for stars in ("300..1500","1500..40000"):
            q=f"language:{label} stars:{stars} license:{lic} size:300..25000"
            for page in (1,2):
                for t in range(4):
                    r=subprocess.run(["gh","api","-X","GET","search/repositories","-f",f"q={q}","-F","per_page=100","-F",f"page={page}"],capture_output=True)
                    if r.returncode==0: break
                    time.sleep(20)
                for x in json.loads(r.stdout)["items"]:
                    n=x["full_name"].lower()
                    if n in ban or n.split('/')[1] in banname: continue
                    found[x["full_name"]]=dict(repo=x["full_name"],branch=x["default_branch"],license=x["license"]["spdx_id"],size=x["size"],lang=k)
                time.sleep(2.2)
    names=sorted(found); random.Random(k).shuffle(names); out[k]=[found[n] for n in names]
    print(k,len(names),flush=True)
json.dump(out,open('repos.json','w'),indent=0)
