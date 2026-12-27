"""Questions with the numbers of the functions they ask for -> up/data.pkl. prep.py [test ids file]"""
import math, json, pickle, re, subprocess, sys, zlib, io, os
from collections import Counter, defaultdict
os.chdir('/v/lr'); import zstandard; lines = lambda p: io.BufferedReader(zstandard.open(p, 'rb'), 1 << 20)
K = 3
FAM = {'javascript': 'typescript', 'cpp': 'c'}
E, first = [], {}
for l in open('entries.jsonl'):
    e = json.loads(l); first.setdefault(e['lang'], len(E)); E.append(e)
last = lambda n: re.split(r'[.:/#]', n)[-1]
def library(e):
    if e['lang'] == 'php' and '.' not in e['name']:
        n = e['name'].lower(); return 'php:' + (n.split('_')[0] if '_' in n else n[:3])
    n = e['full']; return e['lang'] + ':' + (n.rsplit('.', 1)[0] if '.' in n else e['from'])
lib = [library(e) for e in E]; fold = [zlib.crc32(l.encode()) % K for l in lib]
words = lambda t: frozenset(re.findall(r'\w+', t.lower())) - {'a', 'the', 'to', 'how', 'in', 'of', 'do', 'i', 'is', 'an', 'and', 'can', 'for', 'what', 'way', 'with', 'from', 'there'}
info = {}  # tags
top = defaultdict(list)
SUB = {'python': 'list string dictionary datetime file', 'javascript': 'arrays string object date node.js', 'go': 'string slice', 'rust': 'string vector iterator', 'c': 'string arrays file', 'c++': 'string stl vector algorithm c++11', 'c#': 'linq string collections file datetime', 'ruby': 'arrays string hash', 'php': 'arrays string date', 'typescript': ''}
Q = []

for l in lines('labels.jsonl.zst'):
    q = json.loads(l); at = first[FAM.get(q['lang'], q['lang'])]
    links, calls, miss, seen = {}, {}, 0, Counter()
    for a in q['answers']:
        for n, f in a['links']:
            if f: links[n] = [at + i for i in f]; seen[n] += 1
            else: miss += 1
    a = q['answers'][0]
    if a['named'] <= 6 and a['size'] < 2500:
        for n, m, f in a['calls']: calls[n] = [at + i for i in f] if m <= 12 else None
    Q.append(dict(id=q['id'], lang=q['lang'], score=q['score'], title=q['title'], links=links, agreed=[n for n in links if seen[n] > 1], calls=calls, miss=miss))
print(len(Q), 'questions', sum(bool(q['links']) for q in Q), 'linked', sum(bool(q['calls']) for q in Q), 'with calls')
# What every program calls tells nothing.
often = defaultdict(Counter); n = Counter()
for q in Q:
    n[q['lang']] += 1; often[q['lang']].update(q['calls'].keys())
for q in Q: q['calls'] = {c: f for c, f in q['calls'].items() if f and often[q['lang']][c] < n[q['lang']] / 60}
# Never learnt from: the questions of the evaluation, and those that say the same.
never = [l.rstrip('\n').split('\t') for l in open('never.tsv')]
if True:

    for l in lines('so.jsonl.zst'):
        m = re.match(rb'\{"id":(\d+),"lang":"[^"]*","score":(-?\d+)', l); t = re.search(rb'"tags":(\[[^\]]*\])', l)
        s = int(m[2])
        if s < 3: continue
        for t in json.loads(t[1]): top[t].append((s, int(m[1])))
        tags = set(json.loads(re.search(rb'"tags":(\[[^\]]*\])', l)[1]))
        for t, sub in SUB.items():
            if t in tags:
                for x in sub.split():
                    if x in tags: top[t, x].append((s, int(m[1])))
    ids = {i for t in SUB for _, i in sorted(top[t], reverse=True)[:2000]} | {i for t, sub in SUB.items() for x in sub.split() for _, i in sorted(top[t, x], reverse=True)[:300]}
ids |= {int(i) for i, l, t in never}; pickle.dump(ids, open('never.pkl', 'wb'))
test = [q for q in Q if q['id'] in ids]
have = {q['id'] for q in test}; test += [dict(id=int(i), lang=l, title=t, links={}) for i, l, t in never if l and int(i) not in have]
index = defaultdict(list); print(len(test), 'of the evaluation', flush=True)
for q in test:
    q['w'] = words(q['title'])
    for w in q['w']: index[FAM.get(q['lang'], q['lang']), w].append(q)
near = 0
for q in Q:
    q['test'] = q['id'] in ids
    if q['test']: continue
    if not q['links'] and not q['calls']: continue
    fam = FAM.get(q['lang'], q['lang']); w = words(q['title']); best = 0
    rare = sorted(w, key=lambda x: len(index.get((fam, x), ())))[:len(w) - math.ceil(.6 * len(w)) + 1]
    by = {id(t): t for x in rare for t in index.get((fam, x), ())}
    if by: best = max(len(w & t['w']) / len(w | t['w']) for t in by.values())
    q['near'] = best >= .6; near += q['near']
print(len(test), 'of the evaluation', near, 'say nearly the same: left out')
names = [set() for _ in range(K)]
for q in test:
    for f in q['links'].values():
        for i in f: names[fold[i]].add((E[i]['lang'], last(E[i]['name']).lower()))
out = []
for q in Q:
    if q.get('near') or not q['links'] and not q['calls']: continue
    mask, libs = 0, 0
    for f in list(q['links'].values()) + list(q['calls'].values()):
        for i in f:
            mask |= 1 << fold[i]
            for k in range(K):
                if (E[i]['lang'], last(E[i]['name']).lower()) in names[k]: mask |= 1 << k
    for f in q['links'].values():
        for i in f: libs |= 1 << fold[i]
    out.append(dict(id=q['id'], lang=q['lang'], title=q['title'], score=q['score'], links=list(q['links'].values()), agreed=[q['links'][a] for a in q['agreed']], calls=list(q['calls'].values()), mask=mask, libs=libs, test=q['test'], miss=q['miss']))
real = {int(i) for i, l, t in never}; print('real evaluation: linked in the dump', sum(q['id'] in real and bool(q['links']) for q in out), 'learnable by mistake', sum(q['id'] in real and not q['test'] for q in out)); print(len(out), 'kept;', 'learnable per fold', [sum(not q['test'] and not q['mask'] >> k & 1 for q in out) for k in range(K)], 'linked', [sum(not q['test'] and bool(q['links']) and not q['mask'] >> k & 1 for q in out) for k in range(K)], 'dev', [sum(not q['test'] and q['libs'] == 1 << k for q in out) for k in range(K)], 'test linked', sum(q['test'] and bool(q['links']) for q in out))
print(Counter(q['lang'] for q in out if q['links']))
key = {}
twin = [key.setdefault((e['lang'], last(e['name']).lower(), e['about'] or e['full']), i) for i, e in enumerate(E)]

pickle.dump(dict(entries=[dict(lang=e['lang'], full=e['full'], name=e['name'], signature=e['signature'], about=e['about'], asked=e['asked'], uses=e['uses'], **{'from': e['from']}) for e in E], fold=fold, lib=lib, twin=twin, questions=out), open('data2.pkl', 'wb'))
