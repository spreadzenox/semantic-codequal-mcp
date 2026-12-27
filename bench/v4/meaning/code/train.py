"""The table (and a reader of the best candidates), taught on four kinds of questions."""
import argparse, pickle, time, os, numpy as np, torch, torch.nn.functional as F
from safetensors.numpy import load_file, save_file
from bags import Bags, flat
from net import Net, pad
from tok import Tok, camel
P = argparse.ArgumentParser()
for k, v in dict(name='n', vocab='v31', start='', epochs=6, lr=2e-3, lre=3e-3, dims=512, bits=4, reader=0, conv=2, rd=128, tau=.06, ttau=.05, kl=1., ce=1., w=1., tw=1.5, sets='0123', weights='1,1,2,2', group=4, seed=0, nq=96, rq=14, cand=40, dlen=224, save=1, twinlabel=.65, langs='', ema=.0, warm=100, doc='k+a+c', drop=0., cross=0., quick=0, extra='', adapter=0, twotables=0, fields=0, layers=0, h=256, ff=512, lrs=3e-2, tokdrop=0., avg=0).items():
    P.add_argument('--' + k, type=type(v), default=v)
a = P.parse_args(); torch.manual_seed(a.seed); np.random.seed(a.seed); t0 = time.time(); say = lambda *x: print(f'{time.time()-t0:.0f}', *x, flush=True); dev = 'cuda'
from ev import Eval
g = lambda x, t='i8': torch.tensor(np.asarray(x).astype(t)).to(dev)
data = pickle.load(open('/v/data.pkl', 'rb')); tk = dict(np.load(f'/v/{a.vocab}/tokens.npz')); T0 = Tok(f'/v/{a.vocab}/tokenizer.json'); G = pickle.load(open('/v/gen.pkl', 'rb'))
raw = {f: flat(tk, f) for f in {'k+x', a.doc, 'x', 'd'}}; raw['gd'] = T0(G['d']); raw['gc'] = T0(G['c']); B = {f: Bags(*v) for f, v in raw.items()}; S = {f: (g(v[0], 'i4'), g(v[1])) for f, v in raw.items()} if a.reader or a.layers else {}
FB = {f: Bags(*flat(tk, f)) for f in 'xcakpn'} if a.fields else {}
TX = torch.tensor(np.load('/v/teach-x.npy')).to(dev); TQ = {'d': torch.tensor(np.load('/v/teach-q.npy')).to(dev), 'x': TX, 'gd': torch.tensor(np.load('/v/teach-gd.npy')).to(dev), 'gc': torch.tensor(np.load('/v/teach-gc.npy')).to(dev)}
E = torch.tensor(load_file(f'/v/{a.vocab}/model.safetensors')['embeddings'].astype('f4')).to(dev)
if a.dims > E.shape[1]: E = E @ torch.linalg.qr(torch.randn(a.dims, E.shape[1], device=dev))[0].T
m = Net(E.clone(), adapter=a.adapter, twotables=a.twotables, fields=a.fields, layers=a.layers, h=a.h, ff=a.ff, drop=a.drop, bits=a.bits, reader=a.reader, conv=a.conv, rd=a.rd, w=a.w, tau=a.tau).to(dev); m.tokdrop = a.tokdrop; NAMES = ('docstrings', 'twins', 'sentences', 'rewrites')
if a.start: x = m.load_state_dict(torch.load(a.start), strict=False); say('from', a.start, x.missing_keys[:3])
wset = [float(x) for x in a.weights.split(',')]; use = [int(c) for c in a.sets]
for d in data:
    n = len(d['dq']); s = d['sets'] = [None] * 4
    s[0] = dict(src='d', q=g(d['dteach']), y=g(d['dq']), lex=d['dlex'], lab=np.ones(n), doc='k+x', kind=0); s[1] = dict(src='x', q=g(d['tq']), y=g(d['tt']), lex=d['tlex'], lab=np.asarray(d['tsim']) > a.twinlabel, doc=a.doc, kind=1)
    e = G['repos'].get(d['name'])
    if e: s[2] = dict(src='gd', q=g(e['gd']), y=g(e['gdt']), lex=e['gdlex'], lab=np.ones(len(e['gd'])), doc=a.doc, kind=0); s[3] = dict(src='gc', q=g(e['gc']), y=g(e['gct']), lex=e['gclex'], lab=np.ones(len(e['gc'])), doc=a.doc, kind=1)
    for z in s:
        if z: z['lex'] = torch.tensor(z['lex']).to(dev); z['lab'] = g(z['lab'], 'f4')
    for k in ('dlex', 'tlex'): del d[k]
tr = [d for d in data if not d['val'] and d['lang'] not in a.langs.split(',')]; va = [d for d in data if d['val']]; say('ready', len(tr), len(va))
def score(T, d, z, k, C):
    x, y = d['a'], d['b']; ids = z['q'][k]; q, qx, qm = m.question(T, B[z['src']].pick(ids), pad(*S[z['src']], ids, m.qlen) if a.reader or a.layers else None, z['kind'])
    if z['doc'] not in C: C[z['doc']] = m.pool(T, B[z['doc']].range(x, y)) if not a.fields else m.fields(T, [FB[f].range(x, y) if f else None for f in (('x', '', 'k', 'p', 'n') if z['doc'] == 'k+x' else ('c', 'a', 'k', 'p', 'n'))])
    return z['lex'][k].float(), q @ C[z['doc']].T, TQ[z['src']][ids].float() @ TX[x:y].float().T, z['y'][k], qx, qm, z['lab'][k]
def read(T, l, s, qx, qm, top, seq, first):
    ids, mask = pad(*seq, (top + first).view(-1), a.dlen); n = mask.sum(1).view(top.shape).float()
    return m.read(T, qx, qm, ids.view(*top.shape, -1), mask.view(*top.shape, -1), torch.stack([l.gather(1, top), s.gather(1, top), n.clamp(min=1).log() / 5], 2))
rr = lambda z, y: (z > z.gather(1, y[:, None])).sum(1).cpu().numpy()
@torch.no_grad()
def validate(full=False):
    m.eval(); r = validate_(full); m.train(); return r
def validate_(full):
    T = m.table(); R = {}; names = ['terms', 'table', 'first'] + ['read'] * bool(a.reader) + ['teach']
    for d in va:
        for i, z in enumerate(d['sets']):
            if not z or not len(z['q']): continue
            for k in torch.arange(min(len(z['q']), 96), device=dev).split(16 if a.reader else 96):
                l, s, t, y, qx, qm, lab = score(T, d, z, k, {}); f = l + m.w[z['kind']] * s.clamp(min=0); Z = dict(terms=l, table=s, first=f, teach=l + a.tw * t)
                if a.reader:
                    top = f.topk(min(a.cand, f.shape[1]), 1).indices; r, _ = read(T, l, s, qx, qm, top, S[z['doc']], d['a']); Z['read'] = (f - 9).scatter(1, top, f.gather(1, top) + r)
                ok = (lab > 0).cpu().numpy()
                for n, v in Z.items(): R.setdefault((i, n), {}).setdefault(d['lang'], []).append(rr(v, y)[ok])
    out = []
    for i in range(4):
        c = {n: {l: np.concatenate(v) for l, v in R[i, n].items()} for n in names}
        out.append(f'{NAMES[i]} ' + ' '.join(f"{n} {np.mean([np.mean(1/(1+v)) for v in c[n].values() if len(v)]):.4f}/{np.mean([np.mean(v<5) for v in c[n].values() if len(v)]):.3f}" for n in names))
        if full: out += [f"   {l:10} {len(c['first'][l]):5} " + ' '.join(f"{n} {np.mean(c[n][l]<5):.3f}" for n in names) for l in sorted(c['first'])]
    return '\n'.join(out) if full else '\n     ' + '\n     '.join(out)
ev = Eval(); text = [' '.join((['', x[1]]['k' in a.doc], x[0], c)) for x, c in zip(ev.extra, ev.codes)]
if a.fields:
    import re; base_ = lambda p: ' '.join(re.sub(r'[^A-Za-z0-9]+', ' ', p.rsplit('.', 1)[0]).split()[-3:]); VF = [Bags(*T0(x)) for x in (ev.codes, [x[0] for x in ev.extra], [x[1] for x in ev.extra], [base_(f[0]) for f in ev.F], [f[1] for f in ev.F])]
VT = [T0(x) for x in (text, ev.qcode, ev.qwords)]; VB = [Bags(*x) for x in VT]; VS = [(g(i), g(o)) for i, o in VT]
@torch.no_grad()
def questions(name, langs=False, ws=(1.,)):
    m.eval(); questions_(name, langs, ws); m.train()
def questions_(name, langs, ws):
    T = m.table(); C = torch.cat([m.pool(T, VB[0].range(i, min(i + 20000, VB[0].n))) if not a.fields else m.fields(T, [b.range(i, min(i + 20000, VB[0].n)) for b in VF]) for i in range(0, VB[0].n, 20000)]); Q = {}
    for j, kind, key in ((1, 1, 'code'), (2, 0, 'words')): k = torch.arange(VB[j].n, device=dev); Q[key] = m.question(T, VB[j].pick(k), pad(*VS[j], k, m.qlen) if a.reader or a.layers else None, kind) + (kind,)
    for f in ws:
        r, r2 = {}, {}
        for i, it in enumerate(ev.items):
            for key, (V, qx, qm, kind) in Q.items():
                u = it['q']; cos = C[it['a']:it['b']] @ V[u]; l = it['lex'][key].clamp(max=1); z = l + f * m.w[kind] * cos.clamp(min=0); gr = ev.g[it['a']:it['b']]; rk = lambda z: len(gr[z > z[it['ok']].max()].unique()) if len(it['ok']) else 999
                r[i, key] = rk(z)
                if a.reader:
                    top = z.topk(min(a.cand, len(z))).indices[None]; c = read(T, l[None], cos[None], qx[u:u + 1], qm[u:u + 1], top, VS[0], it['a'])[0][0]; z2 = z - 9; z2[top[0]] = z[top[0]] + c; r2[i, key] = rk(z2)
        ev.table(r, f'{name} first x{f}', langs=langs and not a.reader)
        if a.reader: ev.table(r2, f'{name} read x{f}', langs=langs)
def cost(z, teach, y, lab):
    z = F.log_softmax(z / m.lt.exp(), 1); p = F.softmax(teach, 1); return (p * (p.clamp(min=1e-9).log() - z)).sum(1).mean(), (-z.gather(1, y[:, None])[:, 0] * lab).sum() / lab.sum().clamp(min=1)
if __name__ == '__main__':
    if not a.quick: say('start', validate()); questions('start')
    net = [p for n, p in m.named_parameters() if n not in ('e', 'w', 'lt', 'e2', 'ad', 'alpha')]; slow = [p for p in (m.ad,) if p is not None]; tab = [p for p in (m.e2,) if p is not None]; sc = [p for p in (m.alpha,) if p is not None]; steps = a.epochs * (len(tr) // a.group); i = 0; tot = np.zeros((4, 4))
    opt = torch.optim.AdamW([dict(params=[m.e] + tab, lr=a.lre, weight_decay=0), dict(params=slow, lr=a.lre * .3, weight_decay=0), dict(params=sc, lr=a.lrs, weight_decay=0), dict(params=net, lr=a.lr, weight_decay=.01), dict(params=[m.w, m.lt], lr=1e-3, weight_decay=0)], betas=(.9, .99)); sched = torch.optim.lr_scheduler.LambdaLR(opt, lambda i: min(1, (i + 1) / a.warm) * (.5 * (1 + np.cos(np.pi * i / steps)) * .98 + .02)); avg = m.e.detach().clone() if a.ema else None
    for ep in range(a.epochs):
        t1 = time.time(); order = np.random.permutation(len(tr))
        for u in range(0, len(order) - a.group + 1, a.group):
            T = m.table().detach().requires_grad_(); opt.zero_grad()
            for j in order[u:u + a.group]:
                d = tr[j]; C = {}; part = 0
                for i_, z in enumerate(d['sets']):
                    if i_ not in use or not z or not len(z['q']): continue
                    l, s, t, y, qx, qm, lab = score(T, d, z, torch.randperm(len(z['q']), device=dev)[:a.nq], C); teach = (l + a.tw * t) / a.ttau; first = l + m.w[z['kind']] * s
                    kl, ce = cost(first, teach, y, lab); f = wset[i_] * min(1, len(y) / 24); p = a.kl * kl + a.ce * ce; tot[i_] += [kl.item(), ce.item(), 0, 1]
                    if a.reader:
                        first, teach, l, s, t, y, lab, qx, qm = [x[:a.rq] for x in (first, teach, l, s, t, y, lab, qx, qm)]
                        with torch.no_grad(): top = (first + 9 * F.one_hot(y, first.shape[1])).topk(min(a.cand, first.shape[1]), 1).indices
                        with torch.autocast('cuda', dtype=torch.bfloat16): r, like = read(T, l, s, qx, qm, top, S[z['doc']], d['a'])
                        kl2, ce2 = cost(first.gather(1, top) + r, teach.gather(1, top), torch.zeros_like(y), lab); kl3 = F.kl_div(F.log_softmax(like / .05, 1), F.softmax(t.gather(1, top) / .05, 1), reduction='batchmean'); p = p * .5 + a.kl * kl2 + a.ce * ce2 + .3 * kl3; tot[i_, 2] += ce2.item()
                    part = part + f * p
                if torch.is_tensor(part): (part / a.group).backward()
            m.e.grad = T.grad; torch.nn.utils.clip_grad_norm_(net, 1.) if net else None; opt.step(); sched.step(); i += 1
        if ep % max(1, a.epochs // 4) == 0 or ep == a.epochs - 1: say(f'epoch {ep} {time.time()-t1:.0f} s', (tot[:, :3] / np.maximum(tot[:, 3:], 1)).round(2).tolist(), f'w {[round(x,2) for x in m.w.tolist()]} tau {m.lt.exp().item():.3f}', validate() if not a.quick or ep == a.epochs - 1 else ''); tot[:] = 0
    if a.fields: print('fields', m.alpha.tolist())
    print(validate(True)); questions(a.name, True, (.7, 1., 1.4))
    if a.save: os.makedirs('/v/out', exist_ok=True); torch.save(m.state_dict(), f'/v/out/{a.name}.pt'); save_file(dict(embeddings=m.e.detach().cpu().numpy()), f'/v/out/{a.name}.safetensors')
    print('gpu peak GB', torch.cuda.max_memory_allocated() / 2**30)
