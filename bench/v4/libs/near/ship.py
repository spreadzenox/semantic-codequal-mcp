"""The trees that are shipped, learnt on every question kept apart -> /v/lr/asked.order, asked.speak. ship.py <cases>
And how true the chances are, five folds."""
import sys; NAME = sys.argv[1]; sys.argv = ['x', NAME, 'all']
from final import *; from train_pair import packed
SPEAK = dict(SHARED, objective='binary')
names, R = rows_of(NAME); R = [r for r in R if r['mode'] != 'draft' and len(r['y'])]
def speak(rows): return lgb.train(SPEAK, lgb.Dataset(np.concatenate([r['x'] for r in rows]), np.concatenate([r['y'] for r in rows]).astype(int)), 220)
fold5 = [part(r) for r in R]; asks = [r for r in R if r['asks']]
for f in range(5):
    m, o = speak([r for r, p in zip(R, fold5) if p != f]), learn([r for r, p in zip(R, fold5) if p != f and r['asks']], 99)
    for r, p in zip(R, fold5):
        if p == f: r['p'] = m.predict(r['x']); r['s'] = o.predict(r['x'])
for tag, some in (('popular', [r for r in R if r['note'].get('asked') in pop]), ('other questions', [r for r in R if r['kind'] == 'asked' and r['note'].get('asked') not in pop]), ('code', [r for r in R if r['kind'] != 'asked'])):
    p, y = np.concatenate([r['p'] for r in some]), np.concatenate([r['y'] for r in some]); print(tag, 'announced -> true:', '  '.join(f'{p[m].mean():.2f} -> {y[m].mean():.2f} ({m.sum()})' for a in np.arange(0, 1, .1) if (m := (p >= a) & (p < a + .1)).sum() > 15))
    for t in (.2, .3):
        said = [r for r in some if r['p'].max() >= t]; print('   from', t, 'speaks', f'{len(said) / len(some):.3f}', 'a right one among the three first', f"{np.mean([(r['y'] & (r['p'] >= t))[np.argsort(-r['s'], kind='stable')[:3]].any() for r in said]):.3f}")
    # shown by the chance or by the order: which is first?
    print('   first by order', np.mean([r['y'][np.argmax(r['s'])] for r in some if r['asks']]), 'by chance among the five', np.mean([r['y'][(t := np.argsort(-r['s'], kind='stable')[:5])[np.argmax(r['p'][t])]] for r in some if r['asks']]), 'five by chance alone', np.mean([r['y'][np.argsort(-r['p'], kind='stable')[:5]].any() for r in some if r['asks']]), 'by order', np.mean([best(r) for r in some if r['asks']]))
judge('popular', [r for r in asks if r['note'].get('asked') in pop and r['mode'] == 'request'])
open('/v/lr/asked.order', 'wb').write(packed(learn(asks, 99), len(names))); open('/v/lr/asked.speak', 'wb').write(packed(speak(R), len(names)))
