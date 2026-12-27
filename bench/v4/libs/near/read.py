"""The evaluation, read once for all: what was shipped, the new order with libraries held out, the new order as shipped. read.py <strict cases> <fold> <full cases>"""
import sys
HELD, FOLD, FULL = sys.argv[1:4]; sys.argv = ['x', HELD, 'all', 'T0']; from final import *
import json; rnd = np.random.RandomState(1); bit = 1 << int(FOLD); links = {}
for l in open('/v/lr/test-links.jsonl'):
    q = json.loads(l); links[q['id']] = sum({1 << fold[D['span'][FAM.get(q['lang'], q['lang'])][0] + i] for a in q['answers'] for _, f in a['links'] for i in f})
def test(name):
    names, T = rows_of(name + '-test'); T = [r for r in T if r['kind'] == 'asked' and r['asks'] and r['mode'] == 'request']
    for r in T: r['libs'] = links.get(r['note']['asked'], 0)
    return names, {r['note']['asked']: r for r in T}
def teach(name): names, R = rows_of(name); return names, [r for r in R if r['asks'] and r['mode'] != 'draft']
no, TO = test('old'); ns, TS = test(HELD); nf, TF = test(FULL); print(len(TO), len(TS), len(TF)); ids = sorted(set(TO) & set(TS) & set(TF))
_, RO = teach('old'); hits, shown = {}, {}
import re
def one(r):
    seen = set()
    for i in np.argsort(-r['s'], kind='stable'):
        k = re.split(r'[.:/#]', r['n'][i])[-1]
        if k in seen: continue
        seen.add(k)
        if r['y'][i]: return True
        if len(seen) == 5: return False
    return False
def run(tag, T, models, ids=ids):
    """models: fold of the question -> model"""
    for i in ids: r = T[i]; m, c = models(r); r['s'] = m.predict(r['x'][:, :c]) if len(r['y']) else np.zeros(0)
    judge(tag, [T[i] for i in ids]); shown[tag] = {i: one(T[i]) for i in ids}; print('   as shown, one function a name:', f'{np.mean(list(shown[tag].values())):.3f}'); hits[tag] = {i: (T[i]['lang'], [bool(best(T[i], n)) for n in (1, 3, 5, 10)], bool(T[i]['y'].any()) , bool(T[i]['note'].get('agreed')), T[i]['libs']) for i in ids}
# as it was measured: five folds of the evaluation itself, by the first label
f5 = lambda r: zlib.crc32(r['repo'].encode()) % 5
other = [r for r in RO if r['kind'] != 'asked']; five = [learn([r for r in TO.values() if f5(r) != f] + [r for r in other if f5(r) != f], 63) for f in range(5)]
run('shipped, as it was measured', TO, lambda r: (five[f5(r)], 63))
other63 = learn(RO, 63); run('shipped numbers, learnt on other questions', TO, lambda r: (other63, 63))
_, RF = teach(FULL); new = learn(RF, len(nf)); run('new, as shipped', TF, lambda r: (new, len(nf)))
held = [i for i in ids if TO[i]['libs'] == bit]; print(len(held), 'questions whose every library is held out')
o0 = learn([r for r in RO if not r['mask'] & bit], 63); run('held out: shipped numbers', TO, lambda r: (o0, 63), held)
_, RS = teach(HELD); s0 = learn([r for r in RS if not r['mask'] & bit], len(ns)); run('held out: new', TS, lambda r: (s0, len(ns)), held)
run('held out: shipped, as it was measured', TO, lambda r: (five[f5(r)], 63), held)
def ci(a, b=None):
    a = np.array(a, float); b = np.zeros_like(a) if b is None else np.array(b, float); d = a - b; m = [d[rnd.randint(0, len(d), len(d))].mean() for _ in range(4000)]; return f'{d.mean():.3f} [{np.percentile(m, 2.5):.3f}, {np.percentile(m, 97.5):.3f}]'
for x, y in (('new, as shipped', 'shipped, as it was measured'), ('new, as shipped', 'shipped numbers, learnt on other questions'), ('held out: new', 'held out: shipped, as it was measured'), ('held out: new', 'held out: shipped numbers')):
    q = list(hits[x]); f = lambda h: [hits[h][i][1][2] for i in q]; print(f'top5 {x}: {ci(f(x))} | {y}: {ci(f(y))} | difference {ci(f(x), f(y))} n={len(q)}')
pickle.dump(hits, open(f'/v/lr/read-{FULL}.pkl', 'wb'))
