"""The questions written by the open model, joined to their repositories: terms, teacher, scores."""
import pickle, json, sys, time, numpy as np, torch, torch.nn.functional as F
import prep2lib as L
G = json.load(open('/v/gen.json')); O = [json.loads(l) for l in open('/v/gen-terms.jsonl')]; assert len(G) == len(O)
repos = pickle.load(open('/v/repos.pkl', 'rb')); start = np.cumsum([0] + [len(R) for _, _, R in repos]); t0 = time.time()
D = [g['d'] for g in G]; C = [o.get('x') for o in O]; ci = [i for i, c in enumerate(C) if c and len(c) > 60]
sys.argv = ['teach']; import teachlib
TD = teachlib.run(['Represent this query for searching relevant code: ' + s[:1600] for s in D], 200); TC = teachlib.run([C[i][:1600] for i in ci], 320); np.save('/v/teach-gd.npy', TD); np.save('/v/teach-gc.npy', TC); print('teacher', f'{time.time()-t0:.0f} s', flush=True)
arr = lambda t: np.array(t, 'i8').reshape(-1, 3); by = {}
for j, g in enumerate(G): by.setdefault(int(np.searchsorted(start, g['i'], 'right') - 1), [[], []])[0].append(j)
for k, j in enumerate(ci): by.setdefault(int(np.searchsorted(start, G[j]['i'], 'right') - 1), [[], []])[1].append(k)
out = {}
for r, (gd, gc) in by.items():
    R = repos[r][2]; docs = [x['t'] for x in R]
    out[repos[r][0]] = dict(gd=np.array(gd, 'i8'), gdt=np.array([G[j]['i'] - start[r] for j in gd], 'i8'), gdlex=L.lex(docs, [arr(O[j]['w']) for j in gd]), gc=np.array(gc, 'i8'), gct=np.array([G[ci[k]]['i'] - start[r] for k in gc], 'i8'), gclex=L.lex(docs, [arr(O[ci[k]]['s']) for k in gc]) if gc else np.zeros((0, len(R)), 'f2'))
pickle.dump(dict(repos=out, d=D, c=[C[i] for i in ci]), open('/v/gen.pkl', 'wb'), protocol=5); print('repositories', len(out), 'sentences', len(D), 'codes', len(ci), f'{time.time()-t0:.0f} s')
