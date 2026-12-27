"""A student and its vectors as the files crates/sci-libs/src/near.rs reads. pack_near.py <x.pt> <tokenizer.json> <data.pkl> <out dir>"""
import json, pickle, sys, os, numpy as np
START, CONTINUE = 0xCBF29CE484222325, 0x9E3779B97F4A7C15
def piece_hash(piece):
    seed, text = (CONTINUE, piece[2:]) if piece.startswith("##") and len(piece) > 2 else (START, piece)
    for byte in text.encode(): seed = ((seed ^ byte) * 0x100000001B3) % (1 << 64)
    return seed
def small4(x):
    m = np.abs(x).max(1, keepdims=True) / 7; m[m == 0] = 1; s = np.round(x / m).astype('i1'); return ((s[:, 0::2] & 15).astype('u1') | ((s[:, 1::2] & 15).astype('u1') << 4)), m[:, 0]
def main(pt, tok, data, out, docs=None):
    import torch
    S = torch.load(pt, map_location='cpu', weights_only=False); n = {k: v.float().numpy() for k, v in S['net'].items()}; os.makedirs(out, exist_ok=True)
    t = json.load(open(tok)); special = {x['content'] for x in t['added_tokens']}; vocab = {p: i for p, i in t['model']['vocab'].items() if p not in special}
    order = sorted((piece_hash(p), i) for p, i in vocab.items()); assert len(order) == 31496
    seen = S.get('seen'); used = [i for _, i in order if seen is None or seen[i]]; at = {i: r for r, i in enumerate(used)}; print(len(used), 'pieces')
    row = np.array([at.get(i, 65535) for _, i in order], '<u2'); packed, scale = small4(n['e'][used])
    f = open(f'{out}/near.bin', 'wb'); w = lambda x: f.write(np.asarray(x, '<f4').tobytes())
    def linear(x, b):
        x = x.reshape(x.shape[0], -1); s = np.maximum(np.abs(x).max(1), 1e-9) / 127; w(s); f.write(np.round(x / s[:, None]).astype('i1').tobytes()); w(b)
    f.write(np.array([len(used)], '<u4').tobytes() + row.tobytes() + packed.tobytes()); w(scale); w(np.exp(n['gate'][used])); w(n['l']); w(n['first.weight']); w(n['first.bias']); i = 0
    while f'layers.{i}.mix.weight' in n:
        for p in ('mix', 'wide', 'back'): linear(n[f'layers.{i}.{p}.weight'], n[f'layers.{i}.{p}.bias'])
        w(n[f'layers.{i}.norm.weight']); w(n[f'layers.{i}.norm.bias']); i += 1
    linear(n['share.weight'], n['share.bias']); linear(n['turn.weight'], n['turn.bias']); linear(n['flat.weight'], np.zeros(256)); f.close(); print(i, 'layers', os.path.getsize(f'{out}/near.bin'))
    D = pickle.load(open(data, 'rb')); d = np.load(docs)[:, :256].astype('f4') if docs else S['docs'].float().numpy(); d /= np.linalg.norm(d, axis=1, keepdims=True); lang = np.array([e['lang'] for e in D['entries']]); v, _ = small4(d)
    # Then a bit for each function: did a question we learnt from name it, or one said in the same words?
    asked = {D['twin'][i] for q in D['questions'] if not q['test'] and q['id'] % 10 for f in q['links'] + q['calls'] for i in f}; known = np.array([t in asked for t in D['twin']]); print(known.sum(), 'of', len(known), 'asked for')
    for l in sorted(set(lang)): open(f'{out}/{l}.near', 'wb').write(v[lang == l].tobytes() + np.packbits(known[lang == l], bitorder='little').tobytes())
if __name__ == '__main__': main(*sys.argv[1:])
