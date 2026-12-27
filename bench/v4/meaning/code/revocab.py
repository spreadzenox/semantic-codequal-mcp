"""Keep the rows of the table that ten languages use; every field cut again into those pieces."""
import json, sys, pickle, re, time, os, numpy as np
from safetensors.numpy import load_file, save_file
from tok import Tok
N = int(sys.argv[1]); name = sys.argv[2]; t0 = time.time()
tk = np.load('/v/tokens.npz'); J = json.load(open('/v/blink/tokenizer.json')); V = J['model']['vocab']; E = load_file('/v/blink/model.safetensors')['embeddings'].astype('f4'); n = len(E)
u = sum(w * np.bincount(tk[k], minlength=n).astype('f8') for k, w in (('x', 1), ('a', 1), ('k', 1), ('d', 4)))
z = np.load('/v/corn.npz'); u += np.bincount(z['a'], minlength=n) * .5 + np.bincount(z['p'], minlength=n) * .15
inv = {i: p for p, i in V.items()}; special = {t['content'] for t in J['added_tokens']}
must = [i for i, p in inv.items() if p in special or len(p.removeprefix('##')) == 1 and (p.isascii())]
order = [i for i in np.argsort(-u) if u[i] > 0]; keep = must + [i for i in order if i not in set(must)]; keep = keep[:N]; print('kept', len(keep), 'singles', len(must), 'least used', u[keep[-1]], 'share of uses kept', u[keep].sum() / u.sum())
new = {inv[i]: j for j, i in enumerate(keep)}; J['model']['vocab'] = new
for t in J['added_tokens']: t['id'] = new[t['content']]
if J.get('post_processor'): J['post_processor'] = None
J['truncation'] = J['padding'] = None; os.makedirs(f'/v/{name}', exist_ok=True); json.dump(J, open(f'/v/{name}/tokenizer.json', 'w')); save_file(dict(embeddings=E[keep]), f'/v/{name}/model.safetensors')
T = Tok(f'/v/{name}/tokenizer.json'); allr = [r for _, _, R in pickle.load(open('/v/repos.pkl', 'rb')) for r in R]; out = {}
base = lambda p: re.sub(r'[^A-Za-z0-9]+', ' ', p.rsplit('.', 1)[0])
for k, f in dict(x=lambda r: r['x'], c=lambda r: r['c'], a=lambda r: r['a'], k=lambda r: r['k'], p=lambda r: ' '.join(base(r['p']).split()[-3:]), n=lambda r: r['n']).items():
    out[k], out[k + '_o'] = T([f(r) for r in allr]); print(k, len(out[k]), f'{time.time()-t0:.0f} s', flush=True)
out['d'], out['d_o'] = T([r['d'] for r in allr if r['d']]); np.savez(f'/v/{name}/tokens.npz', **out)
