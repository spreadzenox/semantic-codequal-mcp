"""Token ids of every field, queries with the scores of the terms, twins found by the teacher."""
import pickle, re, zlib, time, sys, numpy as np, torch, collections
import scipy.sparse as sp
from tok import Tok, camel
t0 = time.time(); say = lambda *a: print(f'{time.time()-t0:.0f}', *a, flush=True)
repos = pickle.load(open('/v/repos.pkl', 'rb')); part = len(sys.argv) > 1; TX = np.load('/v/teach-x.part.npy' if part else '/v/teach-x.npy', mmap_mode='r'); suf = '-part' if part else ''
if part:
    k = np.cumsum([len(R) for _, _, R in repos]); repos = repos[:int((k <= len(TX)).sum())]; say('read', TX.shape)
N = sum(len(R) for _, _, R in repos); start = np.cumsum([0] + [len(R) for _, _, R in repos])
rid = np.repeat(np.arange(len(repos)), np.diff(start)); langs = sorted({l for _, l, _ in repos}); FAM = {'typescript': 'js', 'javascript': 'js', 'c': 'c', 'cpp': 'c'}
fam = np.array([FAM.get(l, l) for _, l, _ in repos])[rid]
allr = [r for _, _, R in repos for r in R]; size = np.array([len(r['x']) for r in allr])
# twins
twin = {}  # repo -> (query function, target function)
for f in sorted(set(fam)):
    ids = np.where((fam == f) & (size >= 80))[0]; M = torch.tensor(np.asarray(TX[ids])).cuda().float(); R = torch.tensor(rid[ids]).cuda()
    best, at = [], []
    for a in range(0, len(ids), 4096):
        s = M[a:a + 4096] @ M.T; s[R[a:a + 4096, None] == R[None]] = -1; s[s > .985] = -1
        v, j = s.max(1); best.append(v.cpu().numpy()); at.append(ids[j.cpu().numpy()])
    best, at = np.concatenate(best), np.concatenate(at)
    for r in np.unique(rid[ids]):
        k = np.where(rid[ids] == r)[0]; k = k[np.argsort(-best[k])]; k = k[best[k] > .45]; seen = set(); keep = []
        for x in k:
            if at[x] not in seen: seen.add(at[x]); keep.append((at[x], ids[x], best[x]))
        rng = np.random.RandomState(r); keep = [keep[i] for i in rng.permutation(len(keep))[:250]]
        twin[r] = np.array(keep, "f8").reshape(-1, 3)
    say(f, len(ids), 'median best', np.percentile(best, [10, 50, 90]).round(3))
# terms
def matrix(ts):
    vocab = {}; row, col, val = [], [], []
    for i, t in enumerate(ts):
        for k, c in zip(t[:, 0].tolist(), t[:, 2].tolist()): row.append(i); col.append(vocab.setdefault(k, len(vocab))); val.append(c)
    return vocab, sp.csr_matrix((np.array(val, 'f4'), (row, col)), shape=(len(ts), max(len(vocab), 1)))
def lex(docs, queries, k1=1.6, b=.8):
    vocab, D = matrix(docs); n = len(docs); L = np.array([t[:, 2].sum() for t in docs], 'f4'); avg = max(L.mean(), 1); df = np.bincount(D.indices, minlength=D.shape[1])
    idf = np.log(1 + (n - df + .5) / (df + .5)).astype('f4'); nr = k1 * (1 - b + b * L / avg)
    D.data = D.data * (k1 + 1) / (D.data + np.repeat(nr, np.diff(D.indptr)))
    out = np.zeros((len(queries), n), 'f4')
    for i, q in enumerate(queries):
        m = np.array([(vocab[t], c) for t, c in zip(q[:, 0].tolist(), q[:, 2].tolist()) if t in vocab], 'f4').reshape(-1, 2)
        if not len(m): continue
        j = m[:, 0].astype(int); g = idf[j] * np.sqrt(np.minimum(m[:, 1], 3)); norm = k1 * (1 - b + b * q[:, 2].sum() / avg)
        most = (g * m[:, 1] * (k1 + 1) / (m[:, 1] + norm)).sum()
        v = np.zeros(D.shape[1], 'f4'); np.add.at(v, j, g); out[i] = np.minimum(D @ v / max(most, 1e-9), 1)
    return out.astype('f2')
data = []; qn = 0
for r, (name, lang, R) in enumerate(repos):
    dq = np.array([i for i, x in enumerate(R) if x['d']], 'i8')
    if len(dq) > 400: dq = np.sort(np.random.RandomState(r).permutation(dq)[:400])
    full = np.array([i for i, x in enumerate(R) if x['d']], 'i8'); teach = qn + np.searchsorted(full, dq); qn += len(full)
    tw = twin.get(r, np.zeros((0, 3)))
    data.append(dict(name=name, lang=lang, a=int(start[r]), b=int(start[r + 1]), val=zlib.crc32(name.encode()) % 10 == 0, dq=dq, dteach=teach, dlex=lex([x['s'] for x in R], [R[i]['w'] for i in dq]) if len(dq) else np.zeros((0, len(R)), 'f2'),
                     tsim=tw[:, 2], tq=tw[:, 0].astype("i8"), tt=tw[:, 1].astype("i8") - start[r], tlex=lex([x['t'] for x in R], [allr[i]['s'] for i in tw[:, 0].astype(int)]) if len(tw) else np.zeros((0, len(R)), 'f2')))
    if r % 200 == 0: say(r, name)
pickle.dump(data, open(f'/v/data{suf}.pkl', 'wb'), protocol=5)
T = Tok(); tk = {}
base = lambda p: re.sub(r'[^A-Za-z0-9]+', ' ', p.rsplit('.', 1)[0])
for k, f in dict(x=lambda r: r['x'], c=lambda r: r['c'], a=lambda r: r['a'], k=lambda r: r['k'] + ' ' + ' '.join(base(r['p']).split()[-3:]), n=lambda r: r['n']).items():
    tk[k] = T([f(r) for r in allr]); say(k, len(tk[k][0]))
tk['d'] = T([r['d'] for r in allr if r['d']]); np.savez(f'/v/tokens{suf}.npz', **{k + s: v for k, p in tk.items() for s, v in zip(('', '_o'), p)})
say('queries', sum(len(d['dq']) for d in data), 'twins', sum(len(d['tq']) for d in data), 'val repos', sum(d['val'] for d in data))
for name in ('x', 'd'):
    u = np.bincount(tk[name][0], minlength=T.n); print(name, 'rows used', (u > 0).sum(), '>=5', (u >= 5).sum(), '>=20', (u >= 20).sum(), 'of', T.n)
