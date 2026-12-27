"""The shipped numbers, taught on questions kept apart, libraries held out."""
import zstandard, pickle, sys, zlib, numpy as np, subprocess, io, lightgbm as lgb, collections, os
from data import *
def cand(path):
    names, rows = pickle.load(zstandard.open(path, 'rb')); return names, [r for r in rows if r['mode'] != 'draft']
SHARED = dict(learning_rate=0.05, num_leaves=15, min_data_in_leaf=60, feature_fraction=0.5, bagging_fraction=0.7, bagging_freq=1, lambda_l2=10, verbose=-1, num_threads=8, seed=1); ORDER = dict(SHARED, objective='lambdarank', lambdarank_truncation_level=8)
D = load(); by = {q['id']: q for q in D['questions']}
def ready(rows, names):
    c = names.index('called_already'); out = []
    for r in rows:
        done = {i for i, l in enumerate(r['labels']) if l[1]}; keep = np.array([not r['c'][i] and not r['x'][i, c] and not (r['r'][i] in done) for i in range(len(r['n']))], bool)
        r['x'] = r['x'][keep]; r['y'] = np.array([x is not None for x in r['r']], bool)[keep]; r['h'] = [x for x, g in zip(r['r'], keep) if g]; r['n'] = [x for x, g in zip(r['n'], keep) if g]; r['asks'] = any(not l[1] for l in r['labels'])
        q = by.get(r['note'].get('asked')); r['mask'], r['libs'] = (q['mask'], q['libs']) if q else (0, 0); out.append(r)
    return out
def fit(tr, rounds=220, **kw):
    tr = [r for r in tr if r['y'].any()]; return lgb.train(dict(ORDER, **kw), lgb.Dataset(np.concatenate([r['x'] for r in tr]), np.concatenate([r['y'] for r in tr]).astype(int), group=[len(r['y']) for r in tr]), rounds)
def top(rows, ns=(1, 3, 5, 10, 50)):
    out = collections.Counter()
    for r in rows:
        y = r['y'][np.argsort(-r['s'], kind='stable')] if len(r['y']) else np.zeros(1, bool)
        for n in ns: out[n] += y[:n].any()
        out['lot'] += y.any()
    return f"n={len(rows)} " + ' '.join(f'top{n} {out[n] / max(len(rows), 1):.3f}' for n in ns) + f" lot {out['lot'] / max(len(rows), 1):.3f}"
if __name__ == '__main__':
    names, rows = cand('/v/lr/cand-dev.pkl.zst'); rows = [r for r in ready(rows, names) if r['asks']]; print(len(rows), 'rows')
    asked = lambda r: r['kind'] == 'asked'
    for k in (0, 1, 2):
        dev = [r for r in rows if asked(r) and r['libs'] == 1 << k]; tr = [r for r in rows if not (r['mask'] >> k & 1)]; print(k, len(tr), len(dev))
        m = fit(tr)
        for r in dev: r['s'] = m.predict(r['x']) if len(r['y']) else np.zeros(0)
        q = [r for r in dev if r['mode'] == 'request']; print('request', top(q)); print('both', top([r for r in dev if r['mode'] == 'both']))
        for l in sorted({r['lang'] for r in q}): print('  ', l, top([r for r in q if r['lang'] == l]))
        print('agreed', top([r for r in q if r['note'].get('agreed')]))
        gone = [r for r in q if not r['labels']]; print('nothing indexed', len(gone))
