"""L4-only training and raw-output parity probes."""

import math
import time
from collections import defaultdict

from . import abi_v2 as abi
from . import export_onnx_v2 as ex
from . import models_v2 as models
from .rust_bridge import opcode_tokens, relation

MODEL = "BAAI/bge-base-en-v1.5"
REV = "a5beb1e3e68b9ab74eb54cfd186867f64f240e1a"


def clock():
    import torch

    torch.cuda.synchronize()
    return time.perf_counter()


def embed(data, stats, rates):
    import torch
    import torch.nn.functional as F

    tokenizer, encoder = models.frozen_encoder(MODEL, REV)
    encoder.cuda()
    texts = data["oss"] + [code for k in ("dup", "perf") for r in data[k] for code in r["code"]]
    groups = [models.windows(tokenizer.encode(t, add_special_tokens=False), 128) for t in texts]
    pieces = [p for group in groups for p, _ in group]
    batches = [
        tokenizer.pad(
            [dict(input_ids=p) for p in pieces[i : i + 16]], padding=True, return_tensors="pt"
        ).to("cuda")
        for i in range(0, len(pieces), 16)
    ]

    def forward(batch):
        mask = batch.attention_mask.unsqueeze(-1)
        h = encoder(**batch).last_hidden_state.float()
        return F.normalize((h * mask).sum(1) / mask.sum(1))

    with torch.no_grad():
        fp32 = torch.cat([forward(b) for b in batches])
        encoder.half()
        outputs = []
        for batch in batches:
            start = clock()
            outputs.append(forward(batch).half().float())
            rates["tokens"].append(batch.attention_mask.sum().item() / (clock() - start))
        fp16 = torch.cat(outputs)
        abi.require(torch.isfinite(fp16).all() and torch.isfinite(fp32).all(), "nonfinite")

        def pool(x):
            return torch.stack([v.mean(0) for v in x.split(list(map(len, groups)))][:128])

        cosine = F.cosine_similarity(pool(fp32), pool(fp16))
        stats.update(
            cosine=cosine.min().item(),
            windows=len(pieces),
            chunks=len(groups),
            tokens=sum(map(len, pieces)),
            embed_peak=torch.cuda.max_memory_reserved(),
        )
        abi.require(stats["cosine"] >= 0.999, "FP16")
        cache = {}
        for text, group, x in zip(texts, groups, fp16.split(list(map(len, groups))), strict=True):
            cache[text] = (x, torch.tensor([m for _, m in group], device="cuda"))
        return cache


def graph(parts, perf):
    import numpy as np
    import torch
    from scipy.sparse.csgraph import shortest_path

    edges = defaultdict(list)
    kinds = []
    for nodes, links in parts:
        selected = nodes[: 128 // len(parts)]
        ids = {key: len(kinds) + i for i, (key, _) in enumerate(selected)}
        kinds.extend(op for _, op in selected)
        for a, b, rel in links:
            if a not in ids or b not in ids:
                continue
            if perf:
                # Exact opcode segments: "py.literal" contains the substring "iter".
                key = relation(kinds[ids[b]], rel)
            else:
                key = {"control": "cfg", "data": "dfg", "effect": "effect"}.get(rel, "pdg")
            edges[key].append((ids[a], ids[b]))
    adj = np.zeros((len(kinds), len(kinds)))
    for pairs in edges.values():
        for a, b in pairs:
            adj[a, b] = 1
    dist = shortest_path(adj, directed=True, unweighted=True).clip(max=129)
    x = [
        [
            float(s in opcode_tokens(op))
            for s in (
                "call",
                "iter",
                "literal",
                "bind",
                "load",
                "phi",
                "branch",
                "operator",
                "comprehension",
                "return",
                "subscript",
                "mem",
            )
        ]
        for op in kinds
    ]
    return (
        torch.tensor(x, device="cuda"),
        {k: torch.tensor(v, device="cuda").T for k, v in edges.items()},
        torch.tensor(dist, dtype=torch.long, device="cuda"),
    )


def fit(rows, perf, schema, cache, student, rates, stats):
    import numpy as np
    import torch
    from torch import nn
    from torch.nn import functional as F

    def tensor(x):
        return torch.as_tensor(x, dtype=torch.float32, device="cuda")

    def norm(k, x):
        return tuple(map(tensor, abi.normalize(schema, k, x)))

    task = "perf" if perf else "dup"
    torch.cuda.reset_peak_memory_stats()
    start = clock()
    for r in rows:
        f = r["features"]
        r["g"] = graph(r["graph"], perf)
        r["emb"] = [cache[t] for t in r["code"]]
        if perf:
            r["ctx"] = norm("context", f["context"])
            sites = [norm("site", v) for v in f["site"]]
            r["sites"] = (
                [torch.stack(z) for z in zip(*sites, strict=True)]
                if sites
                else [tensor([]).reshape(0, 32) for _ in range(2)]
            )
            r["flat"] = torch.cat([r["ctx"][0], r["sites"][0].mean(0).nan_to_num()])
        else:
            r["pair"] = norm("pair", f["pair"])
            r["span"] = norm("span", f["span"])
            r["flat"] = r["pair"][0][264:]
    x = torch.stack([r["flat"] for r in rows]).cpu().numpy()
    y = np.array([r["label"] for r in rows])
    teachers = []
    for backend in ("lightgbm", "xgboost", "catboost"):
        tree = models.fit_gbdt(backend, 4, (x[:-12], y[:-12]), (x[-12:], y[-12:]))
        teachers.append(tree.predict_proba(x)[:, 1])
    trees = tensor(np.stack(teachers, axis=1))
    stats[task + "_setup"] = clock() - start
    net = nn.ModuleDict(
        dict(gnn=models.graph_encoder(12, perf=perf), mix=models.fusion(131 if perf else 262, 1))
    )
    if not perf:
        net["attention"] = models.graph_encoder(12, graphormer=True)
        net["project"] = nn.Linear(768, 128)
    net.cuda()
    opt = torch.optim.AdamW([*net.parameters(), *student.parameters()], lr=0.0003)
    for i in range(0, len(rows) - 12, 4):
        batch = rows[i : i + 4]
        start = clock()
        opt.zero_grad(set_to_none=True)
        feats = []
        for j, r in enumerate(batch):
            g = r["g"]
            parts = [net["gnn"](*g).mean(0), trees[i + j]]
            if not perf:
                (a, u), (b, v) = r["emb"]
                sims = models.colbert(net["project"], a, b, u, v)
                parts.extend([net["attention"](*g).mean(0), torch.stack(sims)])
            feats.append(torch.cat(parts))
        z = torch.stack(feats)
        logits = net["mix"](z, torch.ones_like(z))
        labels = tensor(y[i : i + 4]).reshape(-1, 1)
        loss = models.binary_loss(logits, labels)
        if perf:
            pooled = []
            for r in batch:
                h, hot = student("site", site=r["sites"][0], valid=r["sites"][1])
                summary = torch.cat([h.mean(0), h.amax(0)]) if len(h) else tensor([0] * 128)
                if len(h):
                    loss = loss + 0.1 * models.binary_loss(
                        hot.amax().reshape(1), tensor([r["label"]])
                    )
                proj = student("project", embedding=r["emb"][0][0])
                pooled.append(torch.cat([summary, F.normalize(proj, dim=-1).mean(0)]))
            outputs = student(
                "cost",
                pooled=torch.stack(pooled),
                context=torch.stack([r["ctx"][0] for r in batch]),
                valid=torch.stack([r["ctx"][1] for r in batch]),
            )
            classes, q, flags, action = outputs
            loss = loss + models.binary_loss(
                flags, torch.cat([1 - labels, torch.zeros_like(labels)], 1)
            )
            loss = loss + models.binary_loss(action, labels, logits)
            loss = loss + F.cross_entropy(classes[:, 0], tensor([r["cpu"] for r in batch]).long())
        else:
            x, valid = [torch.stack([r["pair"][k] for r in batch]) for k in range(2)]
            span, mask = [torch.stack([r["span"][k] for r in batch]) for k in range(2)]
            common = dict(
                x=x, valid=valid, modalities=tensor([r["features"]["modalities"] for r in batch])
            )
            emb = torch.cat([e for r in batch for e, _ in r["emb"]])
            d = dict(project=dict(embedding=emb, teacher=net["project"](emb)))
            for key, inputs, n in [
                ("pair", common, 2),
                ("span", dict(**common, span=span, span_valid=mask), 3),
            ]:
                d[key] = dict(
                    inputs=inputs, labels=labels.expand(-1, n), teacher=logits.expand(-1, n)
                )
            loss = loss + models.distill_batch(student, d)
        abi.require(loss.isfinite().item(), "loss")
        loss.backward()
        opt.step()
        elapsed = clock() - start
        rates["samples" if perf else "pairs"].append(len(batch) / elapsed)
        if not perf:
            rates["nodes"].append(sum(len(r["g"][0]) for r in batch) / elapsed)
    stats[task + "_peak"] = torch.cuda.max_memory_reserved()


def worker(payload):
    import numpy as np
    import torch

    begin = time.perf_counter()
    torch.manual_seed(42)
    torch.set_num_threads(2)
    stats = dict(gpu=torch.cuda.get_device_name())
    abi.require("L4" in stats["gpu"], "GPU")
    rates = defaultdict(list)
    data = abi.loads(payload)
    cache = embed(data, stats, rates)
    torch.cuda.empty_cache()
    student = models.student().cuda()
    for key in ("dup", "perf"):
        fit(data[key], key == "perf", data["schema"], cache, student, rates, stats)
    weights = student.eval().cpu().export_weights()
    graphs = ex.build_graphs(weights)
    refs = {}
    with torch.no_grad():
        for name in ex.INPUTS:
            rows = list(ex.vectors(name, 200))
            x = {k: np.asarray([r[k] for r in rows], dtype=np.float32) for k in rows[0]}
            result = student(name, **{k: torch.from_numpy(v) for k, v in x.items()})
            outputs = result if isinstance(result, tuple) else (result,)
            y = [v.numpy().reshape(200, -1) for v in outputs]
            ref = ex.reference(name, weights, x)
            errors = []
            for v, w in zip(y, ref.values(), strict=True):
                np.testing.assert_allclose(v, w, atol=1e-5, rtol=1e-4)
                errors.append(float(np.max(np.abs(v - w))))
            stats[name + "_numpy"] = max(errors)
            refs[name] = [
                [[v[i].tolist() for v in x.values()], [v[i].tolist() for v in y]]
                for i in range(200)
            ]
    stats.update(
        seconds=clock() - begin,
        p10={k: sorted(v)[math.ceil(len(v) * 0.1) - 1] for k, v in rates.items()},
    )
    return graphs, abi.dumps(refs), weights["cost_flags_weight"], stats
