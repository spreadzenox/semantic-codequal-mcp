"""Candidates of the shipped search for questions kept apart -> /v/lr/cand-<name>.pkl. rankcases.py <name> <directory of vectors> [cases file]"""
import subprocess, os, sys, json, re, glob, pickle, time, collections, io
import numpy as np, zstandard, orjson
from so_rules import *
name = sys.argv[1]; t0 = time.time(); H = os.environ['SCI_WORK']; W = '/tmp/w'
sh = lambda c: subprocess.run(c, shell=True, check=True)
sh(f"apt-get install -y -q zstd > /dev/null 2>&1; mkdir -p {W}/bin {H} && tar xf /v/lr/pack.tar -C {W}/bin && for p in dev libs-installed libs-eval; do zstd -dc /data/$p.tar.zst | tar x -C {H} --exclude='sealed*' --exclude='*/sealed*'; done; ls {H}"); print(time.time() - t0, flush=True)
if len(sys.argv) > 3: cases = sys.argv[3]
else:
    ENDS = {"python": "py", "javascript": "js", "typescript": "ts", "go": "go", "rust": "rs", "c": "c", "cpp": "cpp", "csharp": "cs", "ruby": "rb", "php": "php"}
    s = open(f'{W}/bin/cases.py').read(); ns = {}; exec("import re\n" + s[s.index('AROUND = {'):s.index('DOES = re.compile')], ns); AROUND, DEFINES = ns['AROUND'], ns['DEFINES']
    D = pickle.load(open('/v/lr/data2.pkl', 'rb')); want = {q['id'] for q in D['questions'] if not q['test'] and q['links'] and q['id'] % 10 == 0} | pickle.load(open('/v/lr/popular.pkl', 'rb')); print(len(want), 'questions')
    projects = collections.defaultdict(list)
    for f in sorted(glob.glob(f'{H}/bench/dump/dev-*.jsonl')):
        _, lang, repo = os.path.basename(f)[:-6].split('-', 2); projects[lang].append(repo)
    os.makedirs(f'{W}/no', exist_ok=True); cases = f'{W}/cases.jsonl'
    sh(f"cd {W} && python bin/cases.py {H}/dev {H}/bench/dump {H}/helpers/drafts.jsonl no > {cases}")
    with open(cases, 'a') as out:
        for l in io.BufferedReader(zstandard.open('/v/lr/so.jsonl.zst', 'rb'), 1 << 20):
            i = int(re.match(rb'\{"id":(\d+)', l)[1])
            if i not in want: continue
            q = orjson.loads(l); lang = q['lang']; found = [set(a['links']) for a in q['answers']]; labels = set().union(*found)
            if not 0 < len(labels) < 7: continue
            code = q['code'] if 2 <= q['code'].strip().count('\n') + 1 <= 40 else ''
            if code and not (lang in DEFINES and re.search(DEFINES[lang], code, re.M)):
                head, margin, tail = AROUND[lang]; code = head + '\n'.join(margin + x for x in code.rstrip().splitlines()) + tail
            if lang == 'php' and code and '<?' not in code: code = '<?php\n' + code
            out.write(json.dumps(dict(kind='asked', lang=lang, repo=min(labels), file=f'x.{ENDS[lang]}', function='', statements=0, request=q['title'], code=code, labels=sorted(labels), common=[], agreed=[x for x in labels if sum(x in f for f in found) > 1], id=i, project=projects[lang][i % len(projects[lang])])) + '\n')
sh(f'wc -l {cases}'); print(time.time() - t0, flush=True)
p = subprocess.Popen([f'{W}/bin/eval' + ('-old' if name.startswith('old') else ''), f'{H}/dev', f'{H}/installed', cases, '/nowhere'], stdout=subprocess.PIPE, stderr=open(f'{W}/err', 'w'), env={**os.environ, 'AT_ONCE': '8', 'NEAR': sys.argv[2]})
rows = []; names = None
for l in p.stdout:
    r = orjson.loads(l)
    if 'names' in r: names = r['names']; continue
    f = r.pop('found'); r['n'] = [x['n'] for x in f]; r['r'] = [x['r'] for x in f]; r['c'] = np.array([x['c'] for x in f], bool); r['x'] = np.array([x['f'] for x in f], 'f4').reshape(-1, len(names)); rows.append(r)
print(p.wait(), len(rows), time.time() - t0); print(open(f'{W}/err').read()[-600:])

with zstandard.open(f'/v/lr/cand-{name}.pkl.zst', 'wb') as f: pickle.dump((names, rows), f, protocol=5)
print(collections.Counter((r['kind'], r['mode']) for r in rows), os.path.getsize(f'/v/lr/cand-{name}.pkl.zst') / 1e6)
