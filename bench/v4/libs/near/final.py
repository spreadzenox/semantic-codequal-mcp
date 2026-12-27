"""The order learnt again with the new numbers. final.py <cases> <fold or all> [test]
Learns on questions kept apart and on the code of projects, libraries held out; then judged on popular questions (default) or on
the evaluation (cand-<cases>-test). `cut` 63: the numbers shipped before."""
from base import *
import zlib, json
new, k, read = sys.argv[1], sys.argv[2], 'test' in sys.argv
pop = pickle.load(open('/v/lr/popular.pkl', 'rb')); fold = D['fold']; strict = k != 'all'; bit = 1 << int(k) if strict else 0
def rows_of(name): names, rows = cand(f'/v/lr/cand-{name}.pkl.zst'); return names, ready(rows, names)
part = lambda r: zlib.crc32(str(r['note'].get('asked') or r['repo']).encode()) % 5
def best(r, n=5): return r['y'][np.argsort(-r['s'], kind='stable')[:n]].any() if len(r['y']) else False
def judge(tag, rows):
    print(tag, top(rows)); ag = []
    for r in rows:
        if r['note'].get('agreed'):
            keep = {i for i, l in enumerate(r['labels']) if l[0] in r['note']['agreed']}
            if keep: ag.append(dict(r, y=np.array([h in keep for h in r['h']], bool)))
    if ag: print('   two answers agree', top(ag))
    print('   ' + ' | '.join(f"{l} n={len(m)} {np.mean([best(r) for r in m]):.3f}" for l in sorted({r['lang'] for r in rows}) if (m := [r for r in rows if r['lang'] == l])), flush=True)
def score(m, rows, cut):
    for r in rows: r['s'] = m.predict(r['x'][:, :cut]) if len(r['y']) else np.zeros(0)
def learn(rows, cut, **kw): return fit([dict(r, x=r['x'][:, :cut]) for r in rows], **kw)
if __name__ == '__main__':
    names, R = rows_of(new); R = [r for r in R if r['asks'] and r['mode'] != 'draft']; print(len(names), 'numbers', len(R), 'rows', collections.Counter((r['kind'], r['mode'], r['note'].get('asked') in pop) for r in R))
    R = [r for r in R if not r['mask'] & bit or r['libs'] == bit]; tr = [r for r in R if not r['mask'] & bit]
    cuts = [c for c in (63, len(names)) if c <= len(names)]; cuts = sorted(set(cuts))
    if read:
        _, T = rows_of(new + '-test'); links = {}
        for l in open('/v/lr/test-links.jsonl'):
            q = json.loads(l); links[q['id']] = sum({1 << fold[D['span'][FAM.get(q['lang'], q['lang'])][0] + i] for a in q['answers'] for _, f in a['links'] for i in f})
        T = [r for r in T if r['kind'] == 'asked' and r['asks'] and r['mode'] == 'request']
        for r in T: r['libs'] = links.get(r['note']['asked'], 0)
        if strict: T = [r for r in T if r['libs'] == bit]
        out = {}
        for c in cuts:
            m = learn(tr, c); score(m, T, c); judge(f'evaluation, {c} numbers, learnt on {len(tr)}', T); out[c] = {r['note']['asked']: (r['lang'], bool(best(r))) for r in T}
        pickle.dump(out, open(f'/v/lr/read-{new}-{k}.pkl', 'wb'))
    else:
        P = [r for r in R if r['note'].get('asked') in pop and r['mode'] == 'request' and (not strict or r['libs'] == bit)]; A = [r for r in R if r['kind'] == 'asked' and r['note'].get('asked') not in pop and r['mode'] == 'request' and (not strict or r['libs'] == bit)]
        for c in cuts:
            if strict: m = learn(tr, c); score(m, P + A, c)
            else:
                for f in range(5): m = learn([r for r in tr if part(r) != f], c); score(m, [r for r in P + A if part(r) == f], c)
            judge(f'popular questions, {c} numbers, learnt on {len(tr)}', P); judge('others', A)
        gain = sorted(zip(m.feature_importance('gain'), names), reverse=True); print(', '.join(f'{n} {g / sum(x for x, _ in gain):.2f}' for g, n in gain[:14]))
