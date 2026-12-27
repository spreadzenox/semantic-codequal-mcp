"""Questions of the Stack Overflow dump (CC BY-SA) and the functions their answers link to or call. -> /v/lr/so.jsonl.zst, /v/lr/titles.txt.zst"""
import json, os, re, sys, time, glob
from multiprocessing import Pool
import pyarrow.parquet as pq, zstandard, orjson
from so_rules import linked, DOES, NOT_DOES, NAMES, unescape
TAGS = {'python': 'python', 'javascript': 'javascript', 'typescript': 'typescript', 'go': 'go', 'rust': 'rust', 'c': 'c', 'c++': 'cpp', 'c#': 'csharp', 'ruby': 'ruby', 'php': 'php', 'python-3.x': 'python', 'python-2.7': 'python'}
ORDER = ['python', 'javascript', 'typescript', 'go', 'rust', 'c', 'cpp', 'csharp', 'ruby', 'php']
LINK = re.compile(r'\[((?:[^\[\]]|\[[^\]]*\])*)\]\(<?(https?://(?:[^()\s<>]|\([^()\s]*\))+)>?(?:\s+"[^"]*")?\)')
CODE = re.compile(r'```[\w+#-]*\n(.*?)```', re.S)
def lang(tags):
    s = {TAGS.get(t) for t in tags or []}
    return next((l for l in ORDER if l in s), None)
def clean(title, l):
    title = unescape(title)
    return re.sub(rf"\s*[\[(]?\b(?:in|with|using|for|from) (?:{NAMES[l]})(?![\w+#])[\])]?|^(?:{NAMES[l]})\s*[:\-]\s*", "", title, flags=re.I).strip()
def one(path):
    f = pq.ParquetFile(path); q = []
    for g in range(f.num_row_groups):
        t = f.read_row_group(g, columns=['Id', 'PostTypeId', 'AcceptedAnswerId', 'Score', 'Title', 'Tags'])
        for i, p, a, s, ti, tg in zip(*[t[c].to_pylist() for c in t.column_names]):
            if p == 1 and ti and (l := lang(tg)): q.append((i, l, a, s, ti, bool(DOES.match(unescape(ti)) and not NOT_DOES.search(unescape(ti))), tg))
    return q
WANT = {}
def two(path):
    f = pq.ParquetFile(path); out = []; bodies = []
    for g in range(f.num_row_groups):
        t = f.read_row_group(g, columns=['Id', 'PostTypeId', 'ParentId', 'Score', 'Body'])
        for i, p, par, s, b in zip(*[t[c].to_pylist() for c in t.column_names]):
            if p == 2 and par in WANT and b:
                l, acc = WANT[par]
                links = sorted({x for x in (linked(u.replace('\\', ''), re.sub(r'[`*\\]', '', n), l) for n, u in LINK.findall(b)) if x})
                code = CODE.findall(b)
                keep = i == acc or s > 0
                if links or keep and code: out.append((par, i, i == acc, s, links, code[:3] if i == acc or links else [], len(b)))
            elif p == 1 and i in WANT and b:
                code = CODE.findall(b)
                if code: bodies.append((i, max(code, key=len)[:3000]))
    return out, bodies
if __name__ == '__main__':
    from huggingface_hub import snapshot_download
    t = time.time(); d = snapshot_download('mikex86/stackoverflow-posts', repo_type='dataset', local_dir='/tmp/so', allow_patterns=['*.parquet'], max_workers=16)
    files = sorted(glob.glob('/tmp/so/*.parquet')); print(len(files), 'files', time.time() - t, flush=True)
    os.makedirs('/v/lr', exist_ok=True)
    with Pool(8) as p: qs = [x for r in p.imap_unordered(one, files) for x in r]
    print(len(qs), 'questions', sum(x[5] for x in qs), 'ask how', time.time() - t, flush=True)
    with zstandard.open('/v/lr/titles.txt.zst', 'wt') as f:
        for x in qs:
            if x[5] or x[3] > 2: f.write(f'{x[0]}\t{x[1]}\t{int(x[5])}\t{x[3]}\t{clean(x[4], x[1])}\n')
    WANT.update({x[0]: (x[1], x[2]) for x in qs if x[5]})
    ans = {}; code = {}
    with Pool(8) as p:
        for a, b in p.imap_unordered(two, files):
            for x in a: ans.setdefault(x[0], []).append(x[1:])
            code.update(b)
    n = m = 0
    with zstandard.open('/v/lr/so.jsonl.zst', 'wb') as f:
        for i, l, acc, s, ti, ok, tg in qs:
            if not ok or i not in ans: continue
            a = sorted(ans[i], key=lambda a: (-a[1], -a[2])); top = a[:1] + sorted(a[1:], key=lambda a: -a[2])[:2]
            r = dict(id=i, lang=l, score=s, title=clean(ti, l), tags=tg, answers=[dict(ok=x[1], score=x[2], links=x[3], code=x[4], size=x[5]) for x in top], code=code.get(i, '') if any(x[3] for x in top) else '')
            n += 1; m += any(x[3] for x in top); f.write(orjson.dumps(r) + b'\n')
    print(n, 'kept', m, 'with a link', time.time() - t, flush=True)
