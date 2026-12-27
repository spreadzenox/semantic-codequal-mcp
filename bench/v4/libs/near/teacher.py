"""Fine-tunes an embedding model to put the right library function first. teacher.py --fold k (3: every library)"""
import argparse, random, time, os, numpy as np, torch, torch.nn.functional as F
from transformers import AutoModel, AutoTokenizer
from data import *
p = argparse.ArgumentParser(); p.add_argument('--fold', type=int, default=0); p.add_argument('--model', default='Qwen/Qwen3-Embedding-0.6B'); p.add_argument('--steps', type=int, default=2500); p.add_argument('--b', type=int, default=160); p.add_argument('--lr', type=float, default=3e-5); p.add_argument('--zero', type=int, default=0); p.add_argument('--titles', type=int, default=0); p.add_argument('--callw', type=float, default=.3); p.add_argument('--name', default=''); p.add_argument('--callshare', type=float, default=.35); p.add_argument('--tau', type=float, default=.04); p.add_argument('--mine', type=int, default=0); p.add_argument('--minutes', type=float, default=60)
a = p.parse_args(); print(a); random.seed(1); np.random.seed(1); torch.manual_seed(1); t0 = time.time()
D = load(); E = D['entries']; name = a.name or f'T{a.fold}'
tok = AutoTokenizer.from_pretrained(a.model, padding_side='left'); net = AutoModel.from_pretrained(a.model, torch_dtype=torch.bfloat16 if a.zero else torch.float32, attn_implementation='sdpa').cuda()
Q = lambda q: f"Instruct: Given a question about {SAY[q['lang']]}, find the library function that does it\nQuery:{q['title']}"
DOCS = [doc(e)[:320] for e in E]; EOS = tok.convert_tokens_to_ids('<|endoftext|>')
def batch(ts, most):
    x = tok(ts, truncation=True, max_length=most - 1, add_special_tokens=False)['input_ids']; x = [i + [EOS] for i in x]; L = max(map(len, x))
    ids = torch.full((len(x), L), EOS); m = torch.zeros(len(x), L, dtype=torch.long)
    for i, r in enumerate(x): ids[i, L - len(r):] = torch.tensor(r); m[i, L - len(r):] = 1
    return ids.cuda(non_blocking=True), m.cuda(non_blocking=True)
def emb(ts, most):
    i, m = batch(ts, most)
    with torch.autocast('cuda', torch.bfloat16): return net(input_ids=i, attention_mask=m).last_hidden_state[:, -1].float()
@torch.inference_mode()
def many(ts, most, n=384, dims=1024):
    net.eval(); o = np.argsort([-len(t) for t in ts]); out = torch.zeros(len(ts), dims, dtype=torch.float16)
    for i in range(0, len(ts), n):
        j = o[i:i + n]; out[j] = F.normalize(emb([ts[k] for k in j], most)[:, :dims], dim=1).half().cpu()
    net.train(); return out
def scorer(docs, dims=1024):
    d = F.normalize(docs[:, :dims].float().cuda(), dim=1)
    def f(qs, span):
        q = F.normalize(many([Q(x) for x in qs], 64)[:, :dims].float().cuda(), dim=1); return (q @ d[span[0]:span[1]].T).cpu().numpy()
    return f
k = a.fold; OUT = np.array(D['fold']) == k; print(OUT.sum(), 'functions held out: never a wrong answer to learn from')
dev = [q for q in D['questions'] if not q['test'] and q['links'] and (q['libs'] == 1 << k if k < 3 else q['id'] % 50 == 0)]
random.Random(5).shuffle(dev); dev = dev[:3000]; hold = {q['id'] for q in dev}
train = [q for q in D['questions'] if not q['test'] and q['id'] not in hold and not (k < 3 and q['mask'] >> k & 1)]
# kept apart, to teach the ranker on what no table has learnt
train = [q for q in train if q['id'] % 10]
link = [q for q in train if q['links']]; call = [q for q in train if not q['links'] and q['score'] >= 0]
print(len(link), 'linked', len(call), 'called', len(dev), 'dev', time.time() - t0, flush=True)
docs = many(DOCS, 128); print('docs', time.time() - t0, flush=True); 
if a.zero: report(D, dev, scorer(docs)); raise SystemExit
def pools(): 
    out = {}
    for kind, qs in (('link', link), ('call', call)):
        by = {}
        for q in qs: by.setdefault(FAM.get(q['lang'], q['lang']), []).append(q)
        for l, some in by.items():
            random.shuffle(some); out[kind, l] = [0, some]
    return out
P = pools(); langs = [l for kd, l in P if kd == 'link']; w = np.array([len(P['link', l][1]) ** .75 for l in langs]); w /= w.sum()
def take(kind, l, n):
    s = P.get((kind, l))
    if not s: return []
    out = [s[1][(s[0] + i) % len(s[1])] for i in range(min(n, len(s[1])))]; s[0] += n; return out
HARD = {}
def mine(docs=None):
    docs = many(DOCS, 112) if docs is None else docs; g = docs.cuda().float(); g[torch.tensor(OUT).cuda()] = 0
    qs = [q for kd in ('link', 'call') for l in langs if (kd, l) in P for q in take_ahead(kd, l)]
    v = many([Q(q) for q in qs], 64)
    by = {}
    for i, q in enumerate(qs): by.setdefault(FAM.get(q['lang'], q['lang']), []).append(i)
    for l, ii in by.items():
        s0, s1 = D['span'][l]
        for j in range(0, len(ii), 2048):
            kk = ii[j:j + 2048]; S = v[kk].cuda().float() @ g[s0:s1].T; top = S.topk(min(40, s1 - s0), 1)
            for r, i in enumerate(kk):
                bad = full_labels(D, qs[i]); best = max(float(S[r, x - s0]) for x in bad)
                HARD[qs[i]['id']] = [s0 + int(x) for x, s in zip(top.indices[r].tolist(), top.values[r].tolist()) if s0 + x not in bad and not OUT[s0 + x] and s < best + .05][:20]
    return docs
MINE = a.mine or a.steps
def take_ahead(kd, l):
    s = P[kd, l]; n = int(MINE * a.b * 1.15 * w[langs.index(l)] * (a.callshare if kd == 'call' else 1 - a.callshare)) + a.b
    return [s[1][(s[0] + i) % len(s[1])] for i in range(min(n, len(s[1])))]
net.gradient_checkpointing_disable(); opt = torch.optim.AdamW(net.parameters(), lr=a.lr, weight_decay=.01, fused=True)
import os; torch.set_float32_matmul_precision('high'); mine(docs); print('mined', len(HARD), time.time() - t0, flush=True); tot = n = 0; ema = None
for step in range(a.steps):
    if step and step % MINE == 0:
        docs = mine(); print(step, 'mined', time.time() - t0, flush=True); report(D, dev[:1500], scorer(docs))
    if (time.time() - t0) / 60 > a.minutes: print('time is out', step); break
    for g in opt.param_groups: g['lr'] = a.lr * min(1, (step + 1) / 100, 1.02 - step / a.steps)
    l = np.random.choice(langs, p=w); nc = int(a.b * a.callshare); qs = take('link', l, a.b - nc) + take('call', l, nc)
    col, at = [], {}
    def put(i):
        if i not in at and not OUT[i]: at[i] = len(col); col.append(i)
    good = [full_labels(D, q) for q in qs]
    for q, g in zip(qs, good):
        for f in random.sample(q['links'] or q['calls'], min(2, len(q['links'] or q['calls']))): put(random.choice(f))
        h = HARD.get(q['id'], []); 
        for i in random.sample(h, min(2, len(h))): put(i)
    y = torch.tensor([[i in g for i in col] for g in good], device='cuda'); weight = torch.tensor([1. if q['links'] else a.callw for q in qs], device='cuda')
    parts = []
    for ts, most, n_ in (([Q(q) for q in qs], 64, 80), ([DOCS[i] for i in col], 112, 80)):
        o = sorted(range(len(ts)), key=lambda i: len(ts[i])); parts += [([ts[i] for i in o[j:j + n_]], most, o[j:j + n_], most == 64) for j in range(0, len(ts), n_)]
    qe, de = torch.zeros(len(qs), 1024, device='cuda'), torch.zeros(len(col), 1024, device='cuda')
    with torch.no_grad():
        for ts, most, o, isq in parts: (qe if isq else de)[o] = emb(ts, most)
    qe.requires_grad_(); de.requires_grad_(); loss = 0
    for d in (1024, 256):
        S = F.normalize(qe[:, :d], dim=1) @ F.normalize(de[:, :d], dim=1).T / a.tau
        lp = torch.logsumexp(S.masked_fill(~y, -1e4), 1) - torch.logsumexp(S, 1); loss = loss - (lp * weight).sum() / weight.sum()
    loss.backward()
    for ts, most, o, isq in parts: emb(ts, most).backward((qe if isq else de).grad[o])
    torch.nn.utils.clip_grad_norm_(net.parameters(), 1.); opt.step(); opt.zero_grad(set_to_none=True); tot += loss.item() / 2; n += 1
    if step % 200 == 199: print(step + 1, f'loss {tot / n:.3f}', f'{time.time() - t0:.0f} s', flush=True); tot = n = 0
new = {n: x.detach().clone() for n, x in net.state_dict().items()}; first = AutoModel.from_pretrained(a.model, torch_dtype=torch.float32).state_dict(); best = (0, 0)
for part in (1., .7, .4):
    net.load_state_dict({n: part * x + (1 - part) * first[n].cuda() if x.is_floating_point() else x for n, x in new.items()}); docs = many(DOCS, 112); print('part of what was learnt', part); h = report(D, dev, scorer(docs)); h2 = report(D, dev, scorer(docs, 256), show=False); s = np.mean([v <= 5 for v in h.values()]); print('  256 numbers top5', np.mean([v <= 5 for v in h2.values()]), flush=True)
    if s > best[0]: best = (s, part)
part = best[1]; net.load_state_dict({n: part * x + (1 - part) * first[n].cuda() if x.is_floating_point() else x for n, x in new.items()}); docs = many(DOCS, 112); print('kept', part)
os.makedirs('/v/lr/t', exist_ok=True)
net.half().save_pretrained(f'/v/lr/t/{name}'); tok.save_pretrained(f'/v/lr/t/{name}'); np.save(f'/v/lr/t/{name}-docs.npy', docs.numpy())
vals = [q for q in D['questions'] if q['links'] or q['test']]; np.save(f'/v/lr/t/{name}-linked.npy', many([Q(q) for q in vals], 64, 1024).numpy()[:, :512]); print('saved', time.time() - t0)
