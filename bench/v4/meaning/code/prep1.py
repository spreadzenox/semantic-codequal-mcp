"""corpus.tar of <lang>__<repo>.zst -> arrays: functions kept, texts for the teacher."""
import tarfile, io, json, re, hashlib, collections, pickle, random, sys, numpy as np, zstandard, orjson
from concurrent.futures import ProcessPoolExecutor
norm = lambda t: hashlib.blake2b(re.sub(r'\s+', '', t).encode(), digest_size=8).digest()
import gzip
def rows(b): return [orjson.loads(l) for l in (gzip.decompress(b) if b[:2] == b'\x1f\x8b' else zstandard.ZstdDecompressor().stream_reader(io.BytesIO(b)).read()).split(b'\n') if l]
CAP = int(sys.argv[1]) if len(sys.argv) > 1 else 800
FILLER = re.compile(r'\b(todo|fixme|copyright|license|eslint|noqa|nolint|generated|deprecated|see also|hack|xxx)\b', re.I)
def good(d):
    w = re.findall(r'[A-Za-z]{2,}', d)
    return 4 <= len(w) <= 70 and sum(c.isascii() for c in d) > .95 * len(d) and not FILLER.search(d) and 'http' not in d and sum(c.isalpha() or c == ' ' for c in d) > .8 * len(d)
def one(a):
    name, b = a
    try: R = rows(b)
    except Exception as e: return name, []
    lang = name.split('__')[0]; out = []
    for r in R:
        x = r.get('x') or r['c']
        if len(x) < 40: x = r['c']
        q = r.get('d', '')
        out.append(dict(p=r['p'], n=r['n'], k=r['k'], c=r['c'], a=r['a'], x=x, h=norm(r['c']), hx=norm(x), t=np.array(r['t'], dtype=np.int64).reshape(-1, 3), s=np.array(r.get('s') or r['t'], dtype=np.int64).reshape(-1, 3),
                        d=q if q and good(q) and len(x) >= 60 else None, w=np.array(r['w'], dtype=np.int64).reshape(-1, 3) if q else None))
    return name, out
if __name__ == '__main__':
    dev = set()
    for l in io.TextIOWrapper(zstandard.ZstdDecompressor().stream_reader(open('/v/eval/dump.jsonl.zst', 'rb')), 'utf8'):
        d = json.loads(l)
        if 'code' in d and isinstance(d['code'], str) and len(d['code']) > 80: dev.add(norm(d['code']))
    for m in (T := tarfile.open('/v/devx.tar')):
        if m.name.endswith('.zst'):
            for r in rows(T.extractfile(m).read()): dev.update(norm(r[k]) for k in ('c', 'x') if len(r.get(k, '')) > 80)
    files = {}
    for f in ('/v/corpus.tar', '/v/corpus2.tar'):
        for m in (T := tarfile.open(f)):
            if m.isfile(): files[m.name.split('/')[-1].rsplit('.', 1)[0]] = T.extractfile(m).read()
    files = list(files.items())
    files.sort(); seen = set(); repos = []; n = collections.Counter(); lic = []; drop = collections.Counter()
    with ProcessPoolExecutor(8) as ex:
        for name, R in ex.map(one, files, chunksize=8):
            lang = name.split('__')[0]; keep = []; hits = sum(r['h'] in dev or r['hx'] in dev for r in R)
            if hits > .1 * max(len(R), 1) and hits > 5: drop['shares code with dev'] += 1; continue
            for r in R:
                if r['h'] in dev or r['hx'] in dev or (r['h'] in seen and len(r['c']) > 80): drop['copy'] += 1; continue
                seen.add(r['h']); keep.append(r)
            if len(keep) < 60: drop['small'] += 1; continue
            if len(keep) > CAP:
                i = random.Random(name).randrange(len(keep) - CAP); keep = keep[i:i + CAP]
            repos.append((name, lang, keep)); n[lang] += len(keep); n[lang + ' doc'] += sum(r['d'] is not None for r in keep); n[lang + ' repos'] += 1
    for k in sorted(n): print(k, n[k])
    print(drop)
    pickle.dump(repos, open('/v/repos.pkl', 'wb'), protocol=5)
    X = [r['x'] for _, _, R in repos for r in R]; Q = [r['d'] for _, _, R in repos for r in R if r['d']]
    pickle.dump((X, Q), open('/v/texts.pkl', 'wb')); print(len(X), 'codes', len(Q), 'sentences', sum(map(len, X)) / 1e6, 'MB')
    for _, l, R in random.Random(1).sample(repos, 12): print(l, '|', next((r['d'] for r in R if r['d']), None))
