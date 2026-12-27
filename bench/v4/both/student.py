"""A small reader taught by the large one: fold by fold, the teacher of fold k never saw fold k. Cut vocabulary, trimmed lines."""
import re, argparse, json, math, pickle, random, time, os
import numpy as np, torch, torch.nn as nn, torch.nn.functional as F
from transformers import AutoConfig, AutoModel
from tokenizers import Tokenizer
P = argparse.ArgumentParser()
P.add_argument("--name"); P.add_argument("--model", default="cross-encoder/ettin-reranker-17m-v1"); P.add_argument("--teacher", default="T"); P.add_argument("--data", default="/v/data2.pkl")
P.add_argument("--weak", type=float, default=2); P.add_argument("--epochs", type=float, default=6); P.add_argument("--lr", type=float, default=3e-4); P.add_argument("--rows", type=int, default=3)
P.add_argument("--len", type=int, default=512); P.add_argument("--bs", type=int, default=64); P.add_argument("--folds", default="012345"); P.add_argument("--fuse", type=int, default=0); P.add_argument("--seed", type=int, default=0); P.add_argument("--gen", type=int, default=15130)
A = P.parse_args(); print(vars(A)); torch.set_float32_matmul_precision("high"); dev = "cuda"
D = pickle.load(open(A.data, "rb")); J = json.load(open("/v/student.json")); tok = Tokenizer.from_str(J["tokenizer"])
HEADS = ["main", "dup", "near", "rewrite", "merged"]; H = len(HEADS)
def lean(s): return "\n".join(x for x in (re.sub(r"[ \t\r\f\v]+", " ", l).strip(" ") for l in s.split("\n")) if x)
bare = lambda repo: re.sub(r"^[a-z#+]+__", "", repo.split("/")[-1]) if "/" in repo else repo
def ids(ps):
    xs = tok.encode_batch([lean(f"{p[s]['path']} {p[s]['name']}\n{p[s]['code']}")[:12000] for p in ps for s in "ab"], add_special_tokens=False)
    return [(np.array(xs[2 * i].ids, np.int32), np.array(xs[2 * i + 1].ids, np.int32)) for i in range(len(ps))]
def join(x, y):
    room = A.len - 3
    if len(x) + len(y) > room:
        half = room // 2
        if min(len(x), len(y)) >= half: x, y = x[:half], y[:room - half]
        elif len(x) < len(y): y = y[:room - len(x)]
        else: x = x[:room - len(y)]
    return np.concatenate([[0], x, [1], y, [1]]).astype(np.int64)
class Reader(nn.Module):
    def __init__(s, nf):
        super().__init__(); c = AutoConfig.from_pretrained(A.model); r = getattr(c, "rope_parameters", None)
        if r: c.global_rope_theta, c.local_rope_theta = r["full_attention"]["rope_theta"], r["sliding_attention"]["rope_theta"]
        s.enc = AutoModel.from_pretrained(A.model, config=c, attn_implementation="sdpa", torch_dtype=torch.float32)
        w = s.enc.get_input_embeddings().weight.data[torch.tensor(J["old"])].clone(); e = nn.Embedding(len(w), w.shape[1]); e.weight.data = w; s.enc.set_input_embeddings(e); s.enc.config.pad_token_id = 2
        d = w.shape[1]; s.out = nn.Linear(2 * d + (nf if A.fuse else 0), H)
        s.norm = nn.LayerNorm(2 * d)
    def forward(s, i, m, x):
        h = s.enc(input_ids=i, attention_mask=m).last_hidden_state.float(); m = m.unsqueeze(-1).float()
        v = s.norm(torch.cat([h[:, 0], (h * m).sum(1) / m.sum(1)], -1)); return s.out(torch.cat([v, x], -1) if A.fuse else v)
def order(n, bs, rng):
    i = list(range(len(n))); rng.shuffle(i); out = []
    for k in range(0, len(i), bs * 64):
        c = sorted(i[k:k + bs * 64], key=lambda j: n[j]); out += [c[j:j + bs] for j in range(0, len(c), bs)]
    rng.shuffle(out); return out
def batch(seq):
    n = max(map(len, seq)); i = np.full((len(seq), n), 2, np.int64); m = np.zeros((len(seq), n), np.int64)
    for k, s in enumerate(seq): i[k, :len(s)] = s; m[k, :len(s)] = 1
    return torch.tensor(i).to(dev), torch.tensor(m).to(dev)
def fit(net, T, Y, W, X, epochs, lr, rng, tag):
    n = [len(a) + len(b) for a, b in T]; steps = math.ceil(epochs * len(T) / A.bs); done = 0; t = time.time(); acc = []; net.train()
    head = [p for k, p in net.named_parameters() if not k.startswith("enc.")]
    opt = torch.optim.AdamW([dict(params=list(net.enc.parameters()), lr=lr), dict(params=head, lr=lr * 5)], weight_decay=.01, fused=True)
    sch = torch.optim.lr_scheduler.LambdaLR(opt, lambda s: min((s + 1) / (steps * .1 + 1), max(0, (steps - s) / (steps * .9))))
    while done < steps:
        for b in order(n, A.bs, rng):
            i, m = batch([join(*(T[j] if rng.random() < .7 else T[j][::-1])) for j in b]); g = lambda z: torch.tensor(z[b]).to(dev)
            with torch.autocast("cuda", torch.bfloat16): o = net(i, m, g(X))
            w = g(W); l = (F.binary_cross_entropy_with_logits(o.float(), g(Y), reduction="none") * w).sum() / w.sum()
            l.backward(); nn.utils.clip_grad_norm_(net.parameters(), 1.); opt.step(); sch.step(); opt.zero_grad(set_to_none=True); acc.append(l.detach()); done += 1
            if done >= steps: break
    acc = torch.stack(acc).cpu().numpy(); print(f"  {tag}: {len(T)} pairs {steps} steps loss {acc[:50].mean():.3f} -> {acc[-50:].mean():.3f} {time.time()-t:.0f} s", flush=True)
@torch.no_grad()
def say(net, T, X, swap=False):
    net.eval(); out = np.zeros((len(T), H), np.float32); o = sorted(range(len(T)), key=lambda j: len(T[j][0]) + len(T[j][1]))
    for k in range(0, len(o), 128):
        b = o[k:k + 128]; i, m = batch([join(*(T[j][::-1] if swap else T[j])) for j in b])
        out[b] = net(i, m, torch.tensor(X[b]).to(dev)).cpu().numpy()
    return out
def ap(p, y):
    o = np.argsort(-p, kind="stable"); c = np.cumsum(y[o]); return float(np.sum(c / np.arange(1, len(y) + 1) * y[o]) / c[-1])
t = time.time(); R, y, fold = D["rows"], D["y"], D["fold"]; TR, TP = ids(R), ids(D["pool"]); weak = [(e, s) for s in ("aux", "drafts", "merged", "gen") for e in D[s][:A.gen if s == "gen" else None]]; TW = ids([e for e, _ in weak]); print(f"ids {time.time()-t:.0f} s")
fin = lambda x: np.where(np.isfinite(x), x, 0).astype(np.float32)
mu, sd = fin(D["X"]).mean(0), fin(D["X"]).std(0) + 1e-6; nf = D["X"].shape[1] + 1
num = lambda x, s: np.concatenate([np.clip((fin(x) - mu) / sd, -5, 5), np.asarray(s)[:, None]], 1).astype(np.float32)
YW = np.zeros((len(weak), H), np.float32); WW = np.zeros_like(YW)
for i, (e, _) in enumerate(weak):
    for h, v in e["y"].items(): YW[i, HEADS.index(h)] = v; WW[i, HEADS.index(h)] = 1
XW = np.zeros((len(weak), nf), np.float32); sig = lambda z: 1 / (1 + np.exp(-z))
oof = np.zeros((2, len(R), H), np.float32)
for k in map(int, A.folds):
    held = {r["repo"] for r, f in zip(R, fold) if f == k}; torch.manual_seed(k + 10 * A.seed); rng = random.Random(k + 10 * A.seed); net = Reader(nf).to(dev)
    w = [i for i, (e, _) in enumerate(weak) if bare(e["repo"]) not in held]; p = [i for i, e in enumerate(D["pool"]) if e["repo"] not in held]
    r = [i for i in range(len(R)) if fold[i] != k]; test = [i for i in range(len(R)) if fold[i] == k]
    PY = sig(np.load(f"/v/out/pool-{A.teacher}-{k}.npy")).astype(np.float32); PX = num(D["poolX"], D["poolsupport"][k]); RX = num(D["X"], D["support"][k])
    pick = lambda L, i: [L[j] for j in i]; PW = np.tile(np.array([1, .3, .3, .3, .3], np.float32), (len(p), 1))
    if A.weak: fit(net, pick(TW, w) + pick(TP, p), np.concatenate([YW[w], PY[p]]), np.concatenate([WW[w] * .5, PW]), np.concatenate([XW[w], PX[p]]), A.weak, A.lr, rng, "weak + pool")
    RY = np.zeros((len(r), H), np.float32); RY[:, 0] = y[r]; RW = np.zeros_like(RY); RW[:, 0] = 1; n = A.rows
    fit(net, pick(TP, p) + pick(TR, r) * n, np.concatenate([PY[p]] + [RY] * n), np.concatenate([PW] + [RW] * n), np.concatenate([PX[p]] + [RX[r]] * n), A.epochs, A.lr, rng, "pool + votes")
    torch.save({n: q.half().cpu() for n, q in net.state_dict().items()}, f"/v/out/{A.name}-{k}.pt")
    if test:
        for s in (0, 1): oof[s, test] = say(net, pick(TR, test), RX[test], bool(s))
        print(f"fold {k} AP {ap(oof[0, test, 0], y[test]):.4f} both ways {ap(oof[:, test, 0].mean(0), y[test]):.4f} trees {ap(D['support'][k][test], y[test]):.4f}", flush=True)
np.save(f"/v/out/{A.name}-{A.folds}.npy", oof); done = np.isin(fold, list(map(int, A.folds)))
if done.any(): print("ALL", A.name, "AP", round(ap(oof[0][done, 0], y[done]), 4), "both ways", round(ap(oof.mean(0)[done, 0], y[done]), 4), "trees", round(ap(D["base"][done], y[done]), 4))
