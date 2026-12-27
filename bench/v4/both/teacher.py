"""A reader of two functions, cross-encoder style. Five folds of repositories; writes what it says of each fold never learnt from."""
import re, argparse, json, math, pickle, random, time
import numpy as np, torch, torch.nn as nn, torch.nn.functional as F
from transformers import AutoConfig, AutoModel, AutoTokenizer
P = argparse.ArgumentParser()
P.add_argument("--name"); P.add_argument("--model", default="cross-encoder/ettin-reranker-32m-v1"); P.add_argument("--data", default="/v/data.pkl")
P.add_argument("--tok"); P.add_argument("--pre", type=float, default=1); P.add_argument("--epochs", type=float, default=4); P.add_argument("--lr", type=float, default=4e-5)
P.add_argument("--prelr", type=float, default=5e-5); P.add_argument("--len", type=int, default=768); P.add_argument("--bs", type=int, default=32)
P.add_argument("--sets", default="aux,drafts,gen,merged"); P.add_argument("--view", default="plain", choices=["plain", "diff"])
P.add_argument("--fuse", type=int, default=0); P.add_argument("--folds", default="01234"); P.add_argument("--seeds", type=int, default=1); P.add_argument("--save", type=int, default=0); P.add_argument("--pool", type=int, default=1); P.add_argument("--lean", type=int, default=0); P.add_argument("--gen", type=int, default=10**9)
A = P.parse_args(); print(vars(A))
D = pickle.load(open(A.data, "rb")); tok = AutoTokenizer.from_pretrained(A.tok or A.model); dev = "cuda"
torch.set_float32_matmul_precision("high")
HEADS = ["main", "dup", "near", "rewrite", "merged"]
cls, sep, pad = tok.cls_token_id, tok.sep_token_id, tok.pad_token_id or 0

def lean(s): return "\n".join(x for x in (re.sub(r"[ \t\r\f\v]+", " ", l).strip(" ") for l in s.split("\n")) if x)
bare = lambda repo: re.sub(r"^[a-z#+]+__", "", repo.split("/")[-1]) if "/" in repo else repo
def texts(p, swap):
    a, b = (p["b"], p["a"]) if swap else (p["a"], p["b"])
    head = lambda s: f"{s['path']} {s['name']}\n"
    if A.lean: return lean(head(a) + a["code"]), lean(head(b) + b["code"])
    if A.view == "diff":
        import difflib
        x, y, out = a["code"].split("\n"), b["code"].split("\n"), []
        for l in difflib.ndiff([l.strip() for l in x], [l.strip() for l in y]):
            if l[0] != "?": out.append(l)
        return head(a) + head(b), "\n".join(out)
    return head(a) + a["code"], head(b) + b["code"]
cache = {}
def enc(p, swap):
    k = (id(p), swap)
    if k not in cache:
        x, y = (tok(t[:12000], add_special_tokens=False)["input_ids"] for t in texts(p, swap))
        room = A.len - 3
        if len(x) + len(y) > room:
            s = min(len(x), len(y)); half = room // 2
            if s >= half: x, y = x[:half], y[:room - half]
            elif len(x) < len(y): y = y[:room - len(x)]
            else: x = x[:room - len(y)]
        cache[k] = np.array([cls, *x, sep, *y, sep], np.int32)
    return cache[k]

class Reader(nn.Module):
    def __init__(s, nf):
        super().__init__()
        c = AutoConfig.from_pretrained(A.model); r = getattr(c, "rope_parameters", None)
        if r: c.global_rope_theta, c.local_rope_theta = r["full_attention"]["rope_theta"], r["sliding_attention"]["rope_theta"]
        s.enc = AutoModel.from_pretrained(A.model, config=c, attn_implementation="sdpa", torch_dtype=torch.float32); d = s.enc.config.hidden_size
        s.fuse = nn.Sequential(nn.Linear(nf, 64), nn.GELU(), nn.LayerNorm(64)) if A.fuse else None
        s.mix = nn.Sequential(nn.Dropout(.1), nn.Linear(2 * d + (64 if A.fuse else 0), d), nn.GELU(), nn.LayerNorm(d)); s.out = nn.Linear(d, len(HEADS))
    def forward(s, ids, mask, x):
        h = s.enc(input_ids=ids, attention_mask=mask).last_hidden_state
        m = mask.unsqueeze(-1).to(h.dtype); v = torch.cat([h[:, 0], (h * m).sum(1) / m.sum(1)], -1).float()
        if s.fuse is not None: v = torch.cat([v, s.fuse(x)], -1)
        return s.out(s.mix(v))

def batches(items, bs, rng, train):
    idx = list(range(len(items)))
    if train: rng.shuffle(idx); chunks = [idx[i:i + bs * 32] for i in range(0, len(idx), bs * 32)]
    else: chunks = [idx]
    out = []
    for c in chunks:
        c.sort(key=lambda i: len(items[i][0])); out += [c[i:i + bs] for i in range(0, len(c), bs)]
    if train: rng.shuffle(out)
    return out
def collate(rows):
    n = max(len(r[0]) for r in rows); ids = np.full((len(rows), n), pad, np.int64); m = np.zeros((len(rows), n), np.int64)
    for i, r in enumerate(rows): ids[i, :len(r[0])] = r[0]; m[i, :len(r[0])] = 1
    f = lambda k: torch.tensor(np.stack([r[k] for r in rows]), dtype=torch.float32).to(dev)
    return torch.tensor(ids).to(dev), torch.tensor(m).to(dev), f(1), f(2), f(3)

def fit(net, items, epochs, lr, rng, tag):
    if not items or epochs <= 0: return
    steps = math.ceil(epochs * len(items) / A.bs); done = 0; t = time.time()
    head = [p for n, p in net.named_parameters() if not n.startswith("enc.")]
    opt = torch.optim.AdamW([dict(params=list(net.enc.parameters()), lr=lr), dict(params=head, lr=lr * 5)], weight_decay=.01, fused=True)
    sch = torch.optim.lr_scheduler.LambdaLR(opt, lambda s: min((s + 1) / (steps * .1 + 1), max(0, (steps - s) / (steps * .9))))
    net.train(); acc = []
    while done < steps:
        cur = [(enc(p, rng.random() < .5), x, y, w) for p, x, y, w in items]
        for b in batches(cur, A.bs, rng, True):
            ids, m, x, y, w = collate([cur[i] for i in b])
            with torch.autocast("cuda", torch.bfloat16): o = net(ids, m, x)
            l = (F.binary_cross_entropy_with_logits(o.float(), y, reduction="none") * w).sum() / w.sum().clamp(min=1)
            l.backward(); nn.utils.clip_grad_norm_(net.parameters(), 1.); opt.step(); sch.step(); opt.zero_grad(set_to_none=True); acc.append(l.item()); done += 1
            if done >= steps: break
    print(f"  {tag}: {len(items)} pairs {steps} steps loss {np.mean(acc[:50]):.3f} -> {np.mean(acc[-50:]):.3f} {time.time()-t:.0f} s", flush=True)
@torch.no_grad()
def say(net, items, ways=(False, True)):
    net.eval(); out = np.zeros((len(items), len(HEADS)), np.float32)
    for swap in ways:
        cur = [(enc(p, swap), x, y, w) for p, x, y, w in items]
        for b in batches(cur, 64, None, False):
            ids, m, x, _, _ = collate([cur[i] for i in b])
            with torch.autocast("cuda", torch.bfloat16): out[b] += net(ids, m, x).float().cpu().numpy() / len(ways)
    return out
def ap(p, y):
    o = np.argsort(-p, kind="stable"); c = np.cumsum(y[o]); return float(np.sum(c / np.arange(1, len(y) + 1) * y[o]) / c[-1])

R = D["rows"]; y = D["y"]; fold = D["fold"]; X = D["X"]; X = np.where(np.isfinite(X), X, 0).astype(np.float32)
mu, sd = X.mean(0), X.std(0) + 1e-6; Xn = np.clip((X - mu) / sd, -5, 5)
nf = Xn.shape[1] + 1
def one(h, v): t, w = np.zeros(len(HEADS), np.float32), np.zeros(len(HEADS), np.float32); t[h] = v; w[h] = 1; return t, w
import os; os.makedirs("/v/out", exist_ok=True)
oof = np.zeros((A.seeds, len(R), len(HEADS)), np.float32)
for k in map(int, A.folds):
    held = {r["repo"] for r, f in zip(R, fold) if f == k}; pre = []
    zero = np.zeros(nf, np.float32)
    for s in A.sets.split(","):
        n = 0
        for e in D.get(s, []):
            if bare(e["repo"]) in held or n >= (A.gen if s == "gen" else 10**9): continue
            t, w = np.zeros(len(HEADS), np.float32), np.zeros(len(HEADS), np.float32)
            for h, v in e["y"].items(): t[HEADS.index(h)] = v; w[HEADS.index(h)] = 1
            pre.append((e, zero, t, w)); n += 1
        print(f"fold {k} {s}: {n}")
    S = D["support"][k]; feats = np.concatenate([Xn, S[:, None]], 1).astype(np.float32)
    rows = [(r, feats[i], *one(0, y[i])) for i, r in enumerate(R)]
    for seed in range(A.seeds):
        torch.manual_seed(seed); rng = random.Random(seed * 10 + k); net = Reader(nf).to(dev)
        fit(net, pre, A.pre, A.prelr, rng, "pre")
        test = [i for i in range(len(R)) if fold[i] == k]
        if A.pre and pre and test: z = say(net, [rows[i] for i in test]); print("  after pre:", {h: round(ap(z[:, j], y[test]), 3) for j, h in enumerate(HEADS)}, flush=True)
        fit(net, [rows[i] for i in range(len(R)) if fold[i] != k], A.epochs, A.lr, rng, "votes")
        if "pool" in D and A.pool:
            PX = np.where(np.isfinite(D["poolX"]), D["poolX"], 0).astype(np.float32)
            PX = np.concatenate([np.clip((PX - mu) / sd, -5, 5), D["poolsupport"][k][:, None]], 1).astype(np.float32); o = np.zeros(len(HEADS), np.float32)
            t = time.time(); np.save(f"/v/out/pool-{A.name}-{k}.npy", say(net, [(p, PX[i], o, o) for i, p in enumerate(D["pool"])], (False,))); print(f"  pool {time.time()-t:.0f} s", flush=True)
        if not test: continue
        z = say(net, [rows[i] for i in test]); oof[seed, test] = z
        print(f"fold {k} seed {seed} AP {ap(z[:, 0], y[test]):.4f}  trees {ap(S[test], y[test]):.4f}", flush=True)
        if A.save: torch.save({n: p.half().cpu() for n, p in net.state_dict().items()}, f"/v/{A.name}-{k}-{seed}.pt")
    cache.clear() if len(cache) > 200000 else None
np.save(f"/v/out/{A.name}-{A.folds}.npy", oof)
done = np.isin(fold, list(map(int, A.folds))); print("ALL", A.name, "AP", round(ap(oof.mean(0)[done, 0], y[done]), 4), "trees", round(ap(D["base"][done], y[done]), 4))
