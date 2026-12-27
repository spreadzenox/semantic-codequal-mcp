"""The 700 questions, in numpy/torch: fusion of the terms with any vectors. HALF: repositories split in two."""
import json, io, os, re, zlib, numpy as np, torch
import zstandard
D = '/v/eval/'
last = lambda s: s.rsplit('.', 1)[-1]
dev = 'cuda' if torch.cuda.is_available() else 'cpu'
class Eval:
    def __init__(s):
        s.F = []; Q = []; s.first = {}
        for l in io.TextIOWrapper(zstandard.ZstdDecompressor().stream_reader(open(D + 'dump.jsonl.zst', 'rb')), 'utf8'):
            d = json.loads(l)
            if 'question' in d: Q.append(d)
            else:
                s.first.setdefault(d['repo'], len(s.F)); s.F.append((d['path'], last(d['name']), d['code'], d['repo']))
        s.end = {f[3]: i + 1 for i, f in enumerate(s.F)}
        s.qs = json.load(open(D + 'qs.json')); s.Q = Q
        s.items = []; gid = {}; s.g = torch.tensor([gid.setdefault(re.sub(r'\s+', '', f[2]), len(gid)) for f in s.F], device=dev)
        s.extra = None
        if os.path.exists('/v/devx.tar'):
            import tarfile; at = {}
            T = tarfile.open('/v/devx.tar')
            for m in T:
                if not m.name.endswith('.zst'): continue
                l, r = m.name.split('/')[-1][:-4].split('__', 1)
                for x in zstandard.ZstdDecompressor().stream_reader(io.BytesIO(T.extractfile(m).read())).read().split(b'\n'):
                    if x: x = json.loads(x); at[l + '/' + r, x['p'], last(x['n']), x['c'][:400]] = (x['a'], x['k'], x['n'])
            s.extra = [at.get((f[3], f[0], f[1], f[2][:400])) for f in s.F]; print('without context', sum(x is None for x in s.extra)); s.extra = [x or ('', '', f[1]) for x, f in zip(s.extra, s.F)]
        for d in Q:
            q = s.qs[d['question']]; a, b = s.first[d['repo']], s.end[d['repo']]
            ok = [j - a for j in range(a, b) if s.F[j][0] == q['file'] and s.F[j][1] == last(q['name'])]
            lex = {}
            for k in ('code', 'words'):
                v = np.zeros(b - a, 'f4')
                for j, x in d[k]: v[j] = x
                lex[k] = torch.tensor(v, device=dev)
            s.items.append(dict(q=d['question'], a=a, b=b, ok=torch.tensor(ok, device=dev, dtype=torch.long), lex=lex, lang=q['bench'].split('-')[0],
                                size='short' if q['bench'].endswith('short') else 'long', half=zlib.crc32(d['repo'].encode()) & 1))
        s.codes = [f[2] for f in s.F]; s.qcode = [q['code'][:4000] for q in s.qs]; s.qwords = [q['description'] for q in s.qs]
    def ranks(s, C, A, B, w, wq=None):
        """rank of the original (exact copies count once) for every (question, kind); C, A, B: normalised vectors (torch)"""
        out = {}
        for i, it in enumerate(s.items):
            for kind, V in (('code', A), ('words', B)):
                cos = C[it['a']:it['b']] @ V[it['q']]
                sc = it['lex'][kind].clamp(max=1) + w * cos.clamp(min=0) if w < 50 else cos
                best = s.g[it['a']:it['b']][sc > sc[it['ok']].max()] if len(it['ok']) else None; out[i, kind] = len(best.unique()) if best is not None else 999
        return out
    def table(s, r, name='', langs=False):
        cols = [('code', 'long'), ('code', 'short'), ('words', 'long'), ('words', 'short')]
        def f(pred, n):
            return [sum(r[i, k] < n for i, it in enumerate(s.items) if it['size'] == z and pred(it)) for k, z in cols]
        al = f(lambda i: 1, 5)
        h = [f(lambda i: i['half'] == x, 5) for x in (0, 1)]
        mrr = [np.mean([1 / (1 + r[i, k]) for i, it in enumerate(s.items) if it['size'] == z]) for k, z in cols]
        print(f"{name:34} top5 {al} sum {sum(al)} | halves {sum(h[0])} {sum(h[1])} {h} | top1 {f(lambda i:1,1)} | mrr {np.mean(mrr):.4f}", flush=True)
        if langs:
            for l in sorted({i['lang'] for i in s.items}): print(f"   {l:12}", f(lambda i: i['lang'] == l, 5))
        return al
    def full(s, C, A, B, name, ws=(.4, .7, 1, 1.4, 2, 99)):
        C, A, B = [torch.as_tensor(np.asarray(x), device=dev).float() for x in (C, A, B)]
        for w in ws: s.table(s.ranks(C, A, B, w), f"{name} w={w}")
