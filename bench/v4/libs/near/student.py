"""The question read by a network small enough for the binary, beside vectors of the functions made once by the teacher.
student.py --name <teacher> --fold k --out <name>"""
import argparse, random, time, os, pickle, numpy as np, torch, torch.nn as nn, torch.nn.functional as F
from data import *
from tok import Tok
p = argparse.ArgumentParser(); p.add_argument('--name', default='T0'); p.add_argument('--fold', type=int, default=0); p.add_argument('--out', default='s'); p.add_argument('--wide', type=int, default=128); p.add_argument('--layers', type=int, default=3); p.add_argument('--span', type=int, default=7); p.add_argument('--heads', type=int, default=4); p.add_argument('--steps', type=int, default=12000); p.add_argument('--b', type=int, default=1024); p.add_argument('--lr', type=float, default=2e-3); p.add_argument('--lre', type=float, default=5e-3); p.add_argument('--label', type=float, default=.5); p.add_argument('--docs', type=int, default=1); p.add_argument('--static', type=int, default=1); p.add_argument('--drop', type=float, default=.1); p.add_argument('--tokdrop', type=float, default=.05); p.add_argument('--pull', type=float, default=2.); p.add_argument('--save', type=int, default=1); p.add_argument('--tau', type=float, default=.05)
a = p.parse_args(); print(a); random.seed(1); np.random.seed(1); torch.manual_seed(1); t0 = time.time()
D = load(); E = D['entries']; k = a.fold; T = f'/v/lr/t/{a.name}'
LANGS = list(SAY); LI = {l: i for i, l in enumerate(LANGS)}
tk = Tok('/v/lr/v31-tokenizer.json')
kd = pickle.load(open(T + '-kd.pkl', 'rb')); KV = torch.tensor(np.load(T + '-kd.npz')['v']).cuda()
dev = [q for q in D['questions'] if not q['test'] and q['links'] and (q['libs'] == 1 << k if k < 3 else q['id'] % 50 == 0)]
random.Random(5).shuffle(dev); dev = dev[:3000]; hold = {q['id'] for q in dev}
train = [q for q in D['questions'] if not q['test'] and q['links'] and q['id'] not in hold and q['id'] % 10 and not (k < 3 and q['mask'] >> k & 1)]
linked = [q for q in D['questions'] if q['links'] or q['test']]; LV = np.load(T + '-linked.npy')[:, :256]; where = {q['id']: i for i, q in enumerate(linked)}
SEEN = np.ones(tk.n, bool); SEEN = np.bincount(tk([t for l, t in kd])[0], minlength=tk.n) >= 3; print(SEEN.sum(), 'pieces kept')
def pack(ts, langs, most=48):
    flat, off = tk(ts); ok = SEEN[flat]; off = np.concatenate([[0], np.cumsum(ok)])[off]; flat = flat[ok]; n = np.minimum(np.diff(off), most); X = np.full((len(ts), most), -1, 'i4')
    for i in range(len(ts)): X[i, :n[i]] = flat[off[i]:off[i] + n[i]]
    return torch.tensor(X).cuda(), torch.tensor([LI[l] for l in langs]).cuda()
KX, KL = pack([t for l, t in kd], [l for l, t in kd]); TX, TL = pack([q['title'] for q in train], [q['lang'] for q in train]); DX, DL = pack([q['title'] for q in dev], [q['lang'] for q in dev])
TV = F.normalize(torch.tensor(LV[[where[q['id']] for q in train]]).float(), dim=1).cuda(); DV = F.normalize(torch.tensor(LV[[where[q['id']] for q in dev]]).float(), dim=1).cuda()
docs = F.normalize(torch.tensor(np.load(T + '-docs.npy')[:, :256]).float(), dim=1).cuda()
ASKED = {i for q in train for f in q['links'] for i in f}
fam = torch.tensor([LI[FAM.get(l, l)] for l in LANGS]).cuda(); spans = {LI[l]: s for l, s in D['span'].items()}
kf = fam[KL].cpu().numpy(); tf = fam[TL].cpu().numpy(); pk = {f: np.where(kf == f)[0] for f in spans}; pt = {f: np.where(tf == f)[0] for f in spans}
good = [sorted(full_labels(D, q)) for q in train]
print(len(kd), 'to copy', len(train), 'to learn', len(dev), 'dev', tk.n, 'pieces', time.time() - t0, flush=True)
def fake(x, bits=4):
    m = (1 << (bits - 1)) - 1; s = x.detach().abs().amax(1, keepdim=True).clamp(min=1e-9) / m; return x + ((x / s).round() * s - x).detach()
class Layer(nn.Module):
    def __init__(s, h, span):
        super().__init__(); s.mix = nn.Conv1d(h, h, span, padding=span // 2, groups=h); s.wide = nn.Linear(h, 2 * h); s.back = nn.Linear(h, h); s.norm = nn.LayerNorm(h); s.p = a.drop
    def forward(s, x, m): return s.norm(x + F.dropout(s.back(F.glu(s.wide(s.mix((x * m).transpose(1, 2)).transpose(1, 2)))), s.p, s.training))
class Net(nn.Module):
    def __init__(s):
        super().__init__(); h = a.wide; s.e = nn.Parameter(torch.randn(tk.n, h) * .1); s.l = nn.Parameter(torch.zeros(len(LANGS), h)); s.first = nn.LayerNorm(h); s.layers = nn.ModuleList(Layer(h, a.span) for _ in range(a.layers)); s.share = nn.Linear(h, a.heads); s.turn = nn.Linear(a.heads * h, 256); s.flat = nn.Linear(h, 256, bias=False)
        s.gate = nn.Parameter(torch.zeros(tk.n))
    def forward(s, x, l):
        m = (x >= 0)
        if s.training and a.tokdrop: m = m & ((torch.rand_like(x, dtype=torch.float) > a.tokdrop) | (m.sum(1, keepdim=True) < 4))
        x = x.clamp(min=0); e = F.embedding(x, fake(s.e)); m = m[..., None].float(); h = s.first(e + s.l[l][:, None]) * m
        for y in s.layers: h = y(h, m) * m
        w = s.share(h).masked_fill(m == 0, -1e4).softmax(1); g = torch.einsum('blk,blh->bkh', w, h).flatten(1); out = s.turn(g)
        if a.static: out = out + s.flat((e * m * s.gate[x][..., None].exp()).sum(1) / m.sum(1).clamp(min=1).sqrt())
        return F.normalize(out, dim=1)
net = Net().cuda(); print(sum(x.numel() for x in net.parameters()) / 1e6, 'M numbers,', sum(x.numel() for n, x in net.named_parameters() if n not in ('e',)) / 1e6, 'outside of the table')
OUT = torch.tensor(np.array(D['fold']) == k).cuda(); W = nn.Parameter(docs.clone()); groups = [dict(params=[net.e, net.gate], lr=a.lre, base=a.lre, weight_decay=0), dict(params=[x for n, x in net.named_parameters() if n not in ('e', 'gate')], lr=a.lr, base=a.lr, weight_decay=.01)]
if a.docs: groups.append(dict(params=[W], lr=3e-4, base=3e-4, weight_decay=0))
opt = torch.optim.AdamW(groups, fused=True)
@torch.inference_mode()
def show(tag, docs, V=None):
    net.eval(); d = fake(F.normalize(docs, dim=1)); d = F.normalize(d, dim=1); v = V if V is not None else torch.cat([net(DX[i:i + 512], DL[i:i + 512]) for i in range(0, len(dev), 512)]); net.train()
    at = {q['id']: i for i, q in enumerate(dev)}; print(tag); rare = [q for q in dev if not any(i in ASKED for f in q['links'] for i in f)]; f_ = lambda qs, s: (v[[at[q['id']] for q in qs]] @ d[s[0]:s[1]].T).cpu().numpy(); h = report(D, rare, f_, show=False) if rare else {}; print('  answers nobody asked for in what was learnt', len(rare), 'top5 %.3f' % np.mean([x <= 5 for x in h.values()]) if h else ''); return report(D, dev, lambda qs, s: (v[[at[q['id']] for q in qs]] @ d[s[0]:s[1]].T).cpu().numpy())
show('teacher', docs, DV); fams = list(spans); w = np.array([len(pt[f]) ** .5 for f in fams]); w /= w.sum(); tot = np.zeros(3); n = 0
for step in range(a.steps):
    r = min(1, (step + 1) / 300) * (.5 + .5 * np.cos(np.pi * step / a.steps)) + .01
    for g in opt.param_groups: g['lr'] = g['base'] * r
    f = np.random.choice(fams, p=w); s0, s1 = spans[f]; loss = 0; n += 1
    d = F.normalize(W[s0:s1], dim=1); dt = docs[s0:s1]
    i = np.random.choice(pk[f], a.b); v = net(KX[i], KL[i]); t = F.normalize(KV[i].float(), dim=1)
    near = 1 - (v * t).sum(1).mean(); lt = (t @ dt.T / a.tau); kl = F.kl_div((v @ dt.T / a.tau).log_softmax(1), lt.log_softmax(1), log_target=True, reduction='batchmean'); loss = 4 * near + kl
    if a.label:
        i = np.random.choice(pt[f], min(a.b // 2, len(pt[f]))); v = net(TX[i], TL[i]); S = (v @ d.T / a.tau).masked_fill(OUT[s0:s1][None], -1e4); y = torch.zeros_like(S, dtype=torch.bool)
        rr = np.concatenate([np.full(len(good[j]), r_) for r_, j in enumerate(i)]); cc = np.concatenate([[x for x in good[j]] for j in i]) - s0; y[torch.tensor(rr), torch.tensor(cc)] = True
        ce = -(torch.logsumexp(S.masked_fill(~y, -1e4), 1) - torch.logsumexp(S, 1)).mean(); loss = loss + a.label * ce; t = TV[i]; loss = loss + 2 * (1 - (v * t).sum(1).mean()); tot[2] += ce.item()
        if a.docs: loss = loss + a.pull * (1 - (d * dt).sum(1)).sum() / 50
    loss.backward(); torch.nn.utils.clip_grad_norm_(net.parameters(), 1.); opt.step(); opt.zero_grad(set_to_none=True); tot[0] += near.item(); tot[1] += kl.item()
    if step % 2000 == 1999: print(step + 1, 'far %.3f kl %.3f ce %.3f' % tuple(tot / n), f'{time.time() - t0:.0f} s', 'docs moved %.3f' % (1 - (F.normalize(W, dim=1) * docs).sum(1)).mean().item(), flush=True); tot[:] = n = 0
show('student', W); show('student, vectors of the teacher', docs)
if a.save: os.makedirs('/v/lr/s', exist_ok=True); torch.save(dict(net=net.state_dict(), seen=SEEN, docs=W.detach().half().cpu(), args=vars(a)), f'/v/lr/s/{a.out}.pt')
