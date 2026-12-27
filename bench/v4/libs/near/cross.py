"""A big reader of question and function over the first 50 of a teacher: how high can the order go? cross.py --name T0 --fold 0"""
import argparse, random, time, numpy as np, torch, torch.nn.functional as F
from transformers import AutoModelForSequenceClassification, AutoTokenizer, AutoModel
from data import *
p = argparse.ArgumentParser(); p.add_argument('--name', default='T0'); p.add_argument('--fold', type=int, default=0); p.add_argument('--model', default='Alibaba-NLP/gte-reranker-modernbert-base'); p.add_argument('--steps', type=int, default=1500); p.add_argument('--b', type=int, default=24); p.add_argument('--neg', type=int, default=11); p.add_argument('--lr', type=float, default=3e-5)
a = p.parse_args(); print(a); random.seed(1); torch.manual_seed(1); t0 = time.time(); D = load(); E = D['entries']; k = a.fold; T = f'/v/lr/t/{a.name}'
docs = F.normalize(torch.tensor(np.load(T + '-docs.npy')).float(), dim=1)[:, :512]; docs = F.normalize(docs, dim=1).cuda(); LV = torch.tensor(np.load(T + '-linked.npy')).float(); LV = F.normalize(LV, dim=1).cuda()
linked = [q for q in D['questions'] if q['links'] or q['test']]; where = {q['id']: i for i, q in enumerate(linked)}
dev = [q for q in D['questions'] if not q['test'] and q['links'] and q['libs'] == 1 << k]; random.Random(5).shuffle(dev); dev = dev[:1000]; hold = {q['id'] for q in dev}
train = [q for q in D['questions'] if not q['test'] and q['links'] and q['id'] not in hold and not (q['mask'] >> k & 1) and q['id'] % 10]
def first(q, n):
    s0, s1 = D['span'][FAM.get(q['lang'], q['lang'])]; s = docs[s0:s1] @ LV[where[q['id']]]; t = s.topk(min(n * 2, s1 - s0)); out, seen = [], set()
    for i, v in zip(t.indices.tolist(), t.values.tolist()):
        w = D['twin'][s0 + i]
        if w not in seen: seen.add(w); out.append((s0 + i, v))
    return out[:n]
tok = AutoTokenizer.from_pretrained(a.model); net = AutoModelForSequenceClassification.from_pretrained(a.model, num_labels=1, torch_dtype=torch.float32, trust_remote_code=True).cuda()
DOCS = [doc(e)[:420] for e in E]
def score(pairs):
    x = tok([f"{SAY[q['lang']]}: {q['title']}" for q, i in pairs], [DOCS[i] for q, i in pairs], truncation=True, max_length=128, padding=True, return_tensors='pt').to('cuda')
    with torch.autocast('cuda', torch.bfloat16): return net(**x).logits[:, 0].float()
opt = torch.optim.AdamW(net.parameters(), lr=a.lr, weight_decay=.01, fused=True); tot = n = 0; w = {}
for q in train: w[q['lang']] = w.get(q['lang'], 0) + 1
W = [w[q['lang']] ** -.3 for q in train]
for step in range(a.steps):
    for g in opt.param_groups: g['lr'] = a.lr * min(1, (step + 1) / 100, 1.02 - step / a.steps)
    pairs = []; size = []
    for q in random.choices(train, W, k=a.b):
        good = full_labels(D, q); c = [i for i, v in first(q, 40) if i not in good and D['fold'][i] != k]; c = random.sample(c, min(a.neg, len(c))); pairs += [(q, random.choice(random.choice(q['links'])))] + [(q, i) for i in c]; size.append(1 + len(c))
    s = score(pairs); loss = sum(F.cross_entropy(x[None], torch.zeros(1, dtype=torch.long, device='cuda')) for x in s.split(size)) / len(size)
    loss.backward(); torch.nn.utils.clip_grad_norm_(net.parameters(), 1.); opt.step(); opt.zero_grad(); tot += loss.item(); n += 1
    if step % 250 == 249: print(step + 1, f'{tot / n:.3f}', f'{time.time() - t0:.0f} s', flush=True); tot = n = 0
net.eval()
with torch.inference_mode():
    R = {}
    for q in dev:
        c = first(q, 50); s = torch.cat([score([(q, i) for i, v in c[j:j + 50]]) for j in range(0, len(c), 50)]).tolist(); R[q['id']] = [(i, v, x) for (i, v), x in zip(c, s)]
for tag, key in (('the teacher alone', lambda r: r[1]), ('the reader', lambda r: r[2]), ('both', lambda r: r[2] + 12 * r[1])):
    def m(qs, span):
        S = np.full((len(qs), span[1] - span[0]), -1e9, 'f4')
        for j, q in enumerate(qs):
            for r in R[q['id']]: S[j, r[0] - span[0]] = key(r)
        return S
    print(tag); report(D, dev, m)
print(time.time() - t0)
