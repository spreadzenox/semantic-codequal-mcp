"""Model factories. Importing the campaign does not import any training framework."""

import copy
import math

from .abi_v2 import require
from .export_onnx_v2 import LAYERS


def fit_gbdt(engine, depth, train, tune, seed=42, classes=2, device="cpu"):
    """``device="cuda"`` moves XGBoost and CatBoost to the GPU, LightGBM stays on CPU."""
    require(depth in (4, 6) and engine in ("lightgbm", "catboost", "xgboost"), "gbdt")
    x, y = train
    opts = dict(max_depth=depth, n_estimators=400, random_state=seed)
    if engine == "lightgbm":
        import lightgbm as lgb

        return lgb.LGBMClassifier(**opts, verbosity=-1, min_child_samples=5).fit(
            x,
            y,
            eval_set=[tune],
            eval_metric="binary_logloss" if classes == 2 else "multi_logloss",
            callbacks=[lgb.early_stopping(20, verbose=False)],
        )
    if engine == "catboost":
        from catboost import CatBoostClassifier

        gpu = dict(task_type="GPU") if device == "cuda" else {}
        return CatBoostClassifier(**opts, **gpu, verbose=False, allow_writing_files=False).fit(
            x, y, eval_set=tune, early_stopping_rounds=20
        )
    from xgboost import XGBClassifier

    return XGBClassifier(
        **opts,
        device=device,
        early_stopping_rounds=20,
        eval_metric="logloss" if classes == 2 else "mlogloss",
    ).fit(x, y, eval_set=[tune], verbose=False)


def out_of_fold(components, fit_predict, folds=5):
    """Callback receives train indices and held-out indices, in original row order."""
    unique = sorted(set(components))
    require(len(unique) >= folds >= 2, "folds")
    fold = {c: i % folds for i, c in enumerate(unique)}
    result = [None] * len(components)
    for j in range(folds):
        train, test = [], []
        for i, c in enumerate(components):
            (test if fold[c] == j else train).append(i)
        for i, p in zip(test, fit_predict(train, test), strict=True):
            result[i] = p
    return result


def windows(tokens, width):
    require(width in (128, 256), "width")
    ranges = []
    for start in range(0, len(tokens), 3 * width // 4):
        end = min(start + width, len(tokens))
        ranges.append((start, end))
        if end == len(tokens):
            break
    count = [0] * len(tokens)
    for start, end in ranges:
        for i in range(start, end):
            count[i] += 1
    return [(tokens[a:b], sum(1 / n for n in count[a:b])) for a, b in ranges]


def frozen_encoder(checkpoint, revision, trust_remote_code=False):
    """Pinned permissive 768D encoder. Remote code only ever runs at a pinned revision."""
    from huggingface_hub import model_info
    from transformers import AutoConfig, AutoModel, AutoTokenizer

    require(len(revision) == 40 and all(c in "0123456789abcdef" for c in revision), "revision")
    info = model_info(checkpoint, revision=revision)
    require(info.sha == revision and info.card_data.license in ("mit", "apache-2.0"), "license")
    opts = dict(revision=revision, trust_remote_code=trust_remote_code)
    config = AutoConfig.from_pretrained(checkpoint, **opts)
    width = getattr(config, "hidden_size", None) or getattr(config, "n_embd", None)
    require(width == 768, "embedding")
    if checkpoint == "nomic-ai/CodeRankEmbed":
        # Nomic's custom from_pretrained drops revision when resolving weights.
        # Use the exact native state dict, with strict key and shape matching.
        from huggingface_hub import hf_hub_download
        from safetensors.torch import load_file

        weights = hf_hub_download(checkpoint, "model.safetensors", revision=revision)
        model = AutoModel.from_config(
            config,
            add_pooling_layer=False,
            trust_remote_code=trust_remote_code,
            code_revision=revision,
        )
        model.load_state_dict(load_file(weights), strict=True)
    else:
        model = AutoModel.from_pretrained(checkpoint, use_safetensors=True, **opts)
    return AutoTokenizer.from_pretrained(checkpoint, **opts), model.eval().requires_grad_(False)


def colbert(project, left, right, mass_a, mass_b):
    import torch
    from torch.nn.functional import normalize

    def encode(x):
        return normalize(project(normalize(x.float(), dim=-1)).float(), dim=-1)

    a, b = encode(left), encode(right)

    def directed(x, y, mass):
        scores = torch.cat(
            [torch.stack([(u @ v.T).amax(1) for v in y.split(32)]).amax(0) for u in x.split(32)]
        ).clamp_min(0)
        return (scores * mass).sum() / mass.sum()

    x, y = directed(a, b, mass_a), directed(b, a, mass_b)
    return x, y, 2 * x * y / (x + y).clamp_min(1e-12)


def graph_encoder(input_dim, *, perf=False, graphormer=False):
    import torch
    from torch import nn

    relations = (
        ("loop", "call", "allocation", "alias", "effect")
        if perf
        else ("cfg", "dfg", "pdg", "effect")
    )

    class Graph(nn.Module):
        def __init__(self):
            super().__init__()
            self.project = nn.Linear(input_dim, 128)
            self.layers = nn.ModuleList(
                nn.ModuleDict({r: nn.Linear(128, 128, bias=False) for r in relations})
                for _ in range(3)
            )
            if graphormer:
                self.bias = nn.Embedding(130, 1)
                self.attn = nn.TransformerEncoderLayer(128, 8, 512, batch_first=True)

        def forward(self, nodes, edges, distance=None, lengths=None):
            if graphormer:
                require(0 < (max(lengths) if lengths else len(nodes)) <= 128, "Graphormer nodes")
            x = self.project(nodes)
            for layer in self.layers:
                for reverse in (False, True) if perf else (False,):
                    agg = torch.zeros_like(x)
                    for r, index in edges.items():
                        src, dst = index.flip(0) if reverse else index
                        agg.index_add_(0, dst, layer[r](x[src]))
                    x = (x + agg).relu()
            if graphormer and lengths:
                # A separate directed attention mask per graph and head. No
                # cross-graph attention or contribution from padding.
                padded = nn.utils.rnn.pad_sequence(x.split(lengths), batch_first=True)
                valid = (
                    torch.arange(padded.size(1), device=x.device)[None, :]
                    < torch.tensor(lengths, device=x.device)[:, None]
                )
                bias = self.bias(distance).squeeze(-1).masked_fill(~valid[:, None, :], -torch.inf)
                return self.attn(padded, src_mask=bias.repeat_interleave(8, dim=0))[valid]
            if graphormer:
                require(
                    distance is not None and distance.shape == (len(x), len(x)),
                    "directed distances",
                )
                x = self.attn(x, src_mask=self.bias(distance.clamp(0, 129)).squeeze(-1))
            return x

    return Graph()


def fusion(width, outputs):
    import torch
    from torch import nn

    class Fusion(nn.Module):
        def __init__(self):
            super().__init__()
            self.net = nn.Sequential(nn.Linear(width * 2, 128), nn.ReLU(), nn.Linear(128, outputs))

        def forward(self, features, mask):
            return self.net(torch.cat([features * mask, mask], dim=-1))

    return Fusion()


def static_cost(proofs):
    """P0 only reports gains with a static proof and no opaque dominant."""
    return {key: proofs.get(key) for key in ("cpu", "peak", "hotspot")} | dict(
        action=proofs.get("gain") if proofs.get("applicable") and not proofs.get("opaque") else None
    )


def student(dropout=0.15):
    import torch
    from torch import nn

    class CostNet(nn.ModuleDict):
        def __init__(self):
            super().__init__({k: nn.Linear(i, o) for k, (i, o) in LAYERS.items()})

        def forward(self, name, **x):
            def cat(*xs):
                return torch.cat(xs, dim=-1)

            def trunk(a):
                return self[name + "2"](self[name + "1"](a).relu()).relu()

            if name == "project":
                return self["project"](x["embedding"])
            valid = x["valid"]
            if name == "site":
                h = self["site"](cat(x["site"] * valid, valid)).relu()
                return h, self["hotspot"](h)
            if name == "cost":
                a = cat(x["pooled"], x["context"] * valid)
                h = trunk(a)
                return (
                    self["classes"](h).reshape(-1, 2, 7),
                    self["quantiles"](h).reshape(-1, 5, 3),
                    self["cost_flags"](a),
                    self["action"](h),
                )
            mods = x["modalities"]
            if self.training and dropout:
                keep = torch.rand_like(mods) >= dropout
                mods = mods * keep
                index = (
                    [0] * 256
                    + [1] * 8
                    + [2] * 16
                    + [3] * 6
                    + [4] * 3
                    + [5] * 3
                    + [6] * 3
                    + [5] * 3
                    + [7] * 6
                )
                index += ([3] * 4 + [6] * 4 + [7] * 4) * 2
                valid = valid * keep[:, index]
            a = cat(x["x"] * valid, valid, mods)
            if name == "span":
                a = cat(a, x["span"] * x["span_valid"], x["span_valid"])
            return self[name + "3"](trunk(a))

        def export_weights(self):
            return {
                k.replace(".", "_"): v.detach().float().cpu().flatten().tolist()
                for k, v in self.state_dict().items()
            }

    return CostNet()


def masked_mean(loss, mask, weight=None):
    w = mask.to(loss.dtype)
    if weight is not None:
        while weight.ndim < w.ndim:
            weight = weight.unsqueeze(-1)
        w = w * weight
    return (loss * w).sum() / w.sum().clamp_min(1e-12)


def binary_loss(logits, labels, teacher=None, weight=None, T=2.0):
    import torch
    from torch.nn import functional as F

    valid = labels.isfinite()
    loss = F.binary_cross_entropy_with_logits(logits, labels.nan_to_num(), reduction="none")
    if teacher is not None:

        def dist(z):
            return torch.stack([torch.zeros_like(z), z / T], -1)

        kl = F.kl_div(
            dist(logits).log_softmax(-1), dist(teacher.detach()).softmax(-1), reduction="none"
        ).sum(-1)
        loss = loss + 0.5 * T * T * kl
    return masked_mean(loss, valid, weight)


# ---- auxiliary objectives (W5C) ------------------------------------------------------

HOTSPOT_WEIGHT = 3.0  # listwise softmax + margin (W6C: 2.0 -> 3.0)
HOTSPOT_MARGIN = 1.5  # gold site over the best other site (W6C: 1.0 -> 1.5)
# CQR pinball levels per target: ln(1+ops), ln(1+peak), ln(1+volume) at 2.5 / 50 / 97.5 %
# so that their simultaneous exceedances stay rare and q_cost stays tight; the two gains
# g_cpu, g_ram (served action gate on their lower bounds) at 5 / 50 / 95 %, weight 2.
QUANTILE_LEVELS = ((0.025, 0.5, 0.975),) * 3 + ((0.05, 0.5, 0.95),) * 2
QUANTILE_WEIGHTS = (1.0, 1.0, 1.0, 2.0, 2.0)
RANK_WEIGHTS = (1.0, 1.0, 0.25, 0.25, 0.25)  # ln(1+ops), ln(1+peak_extra_bytes), others
OPTIMAL_ACTION_WEIGHT = 5.0  # an action alert on an optimal function is the costly error
OPTIMAL_FLAG_WEIGHT = 3.0


def confidence(logits):
    """``|2p - 1| (1 - u)`` of [..., (clone, indeterminate)] logits."""
    import torch

    p, u = torch.sigmoid(logits[..., 0]), torch.sigmoid(logits[..., 1])
    return (2 * p - 1).abs() * (1 - u)


def monotone_penalty(richer, poorer, weight=None):
    """Removing facts (R3 -> R2, R2 -> R1) must never raise the confidence.

    ``richer`` and ``poorer`` are logits of the same pairs under the view with more and
    with fewer facts; only an increase is penalized, a drop is free."""
    import torch

    gap = torch.relu(confidence(poorer) - confidence(richer))
    return masked_mean(gap, torch.ones_like(gap, dtype=torch.bool), weight)


def soft_rank(x, tau=0.1):
    """Differentiable 1-based ranks from all pairs of the batch."""
    import torch

    return torch.sigmoid((x[:, None] - x[None, :]) / tau).sum(1) + 0.5


def hard_rank(x):
    """1-based ranks, ties averaged (Spearman's convention)."""
    below = (x[:, None] > x[None, :]).sum(1)
    ties = (x[:, None] == x[None, :]).sum(1)
    return (below + 0.5 * (ties - 1) + 1).to(x.dtype)


def spearman_loss(pred, target, tau=0.1):
    """``1 - rho`` between soft ranks of the predictions and ranks of the finite targets.

    Zero (with a graph) when fewer than 3 targets or no spread: nothing to order."""
    keep = target.isfinite() & pred.isfinite()
    zero = (pred * 0).sum()
    if int(keep.sum()) < 3:
        return zero
    p, t = pred[keep], target[keep]
    rt = hard_rank(t)
    rt = rt - rt.mean()
    if float(rt.abs().sum()) == 0:
        return zero
    rp = soft_rank(p, tau)
    rp = rp - rp.mean()
    return 1 - (rp * rt).sum() / (rp.norm() * rt.norm()).clamp_min(1e-12)


def hotspot_loss(scores, mask, weight=None, margin=HOTSPOT_MARGIN):
    """Listwise softmax over the sites of each function plus a gold-vs-best-other margin.

    ``scores`` [rows, sites] (-inf padding), ``mask`` gold sites; rows without gold are
    ignored."""
    import torch

    valid = mask.any(-1)
    if not bool(valid.any()):
        return scores.new_zeros(())
    z, m = scores[valid], mask[valid]
    nll = z.logsumexp(-1) - z.masked_fill(~m, -torch.inf).logsumexp(-1)
    pos = z.masked_fill(~m, -torch.inf).amax(-1)
    others = ~m & z.isfinite()
    has = others.any(-1)
    neg = z.masked_fill(~others, -torch.inf).amax(-1).masked_fill(~has, 0.0)
    hinge = torch.relu(margin - (pos - neg)) * has
    w = None if weight is None else weight[valid]
    return masked_mean(nll + hinge, torch.ones_like(nll, dtype=torch.bool), w)


def class_kl(classes, teacher, T=2.0):
    """Per-row KL(teacher || student) at temperature T, summed over the 2 axes."""
    from torch.nn import functional as F

    return (
        T
        * T
        * F.kl_div(
            (classes / T).log_softmax(-1), (teacher.detach() / T).softmax(-1), reduction="none"
        )
        .sum(-1)
        .sum(-1)
    )


def cost_loss(outputs, labels, teacher=None, weight=None, T=2.0, rank=True):
    import torch
    from torch.nn import functional as F

    classes, q, flags, action = outputs
    y = labels["classes"]
    ce = F.cross_entropy(classes.transpose(1, 2), y, ignore_index=-1, reduction="none")
    if teacher is not None:
        ce = ce + 0.5 * T * T * F.kl_div(
            (classes / T).log_softmax(-1), (teacher.detach() / T).softmax(-1), reduction="none"
        ).sum(-1)
    loss = sum(masked_mean(ce[:, i], y[:, i] >= 0, weight) for i in range(2))
    m, lwr, upr = q.unbind(-1)
    bounds = torch.stack([m - F.softplus(lwr), m, m + F.softplus(upr)], -1)
    target = labels["targets"]
    error = target.nan_to_num().unsqueeze(-1) - bounds
    k = target.shape[1]
    levels = q.new_tensor(QUANTILE_LEVELS[:k])
    pinball = torch.maximum(levels * error, (levels - 1) * error).mean(-1)
    pinball = pinball * q.new_tensor(QUANTILE_WEIGHTS[:k])
    loss += masked_mean(pinball, target.isfinite(), weight)
    if rank:
        for k, w in enumerate(RANK_WEIGHTS[: target.shape[1]]):
            loss += w * spearman_loss(m[:, k], target[:, k])
    optimal = labels["flags"][:, 0].nan_to_num() > 0.5
    flag_w = (1 + (OPTIMAL_FLAG_WEIGHT - 1) * optimal.to(flags.dtype)).unsqueeze(-1)
    action_w = 1 + (OPTIMAL_ACTION_WEIGHT - 1) * optimal.to(flags.dtype)
    if weight is not None:
        flag_w, action_w = flag_w * weight.unsqueeze(-1), action_w * weight
    loss += binary_loss(flags[:, 0], labels["flags"][:, 0], weight=flag_w.squeeze(-1))
    loss += binary_loss(flags[:, 1], labels["flags"][:, 1], weight=weight)
    loss += 2 * binary_loss(action, labels["action"], weight=action_w.unsqueeze(-1))
    if "hotspots" in labels:
        scores, mask, *row_w = labels["hotspots"]
        w = row_w[0] if row_w else None
        if weight is not None:
            w = weight if w is None else w * weight
        loss += HOTSPOT_WEIGHT * hotspot_loss(scores, mask, w)
    return loss


# ---- optimisation schedule (W5C) ------------------------------------------------------

# Epoch budgets per family. W4B capped every family at 12 epochs at a constant learning
# rate and under-fitted the students; all families now warm up linearly, then follow
# CosineAnnealingLR, with gradient clipping and early stopping on the inner validation.
SCHEDULES = dict(
    # W6C tune iteration 1: patience 15 stopped seed 44 at epoch 57 (strict F1 0.927).
    student_dup=dict(epochs=200, lr=1e-3, patience=40),
    # W5D tune iteration: patience 15 stopped seed 42 at epoch 34, before the rare
    # peak RAM class was learned (macro-F1 0.868 vs 0.936 for seed 43 at epoch 89).
    # W6C: 150 epochs, patience 40 so every seed learns the rare O(n^3) peak class.
    student_perf=dict(epochs=150, lr=2e-3, patience=40, batch=128),
    P3=dict(epochs=120, lr=2e-3, patience=15, batch=128),
    biencoder=dict(epochs=50, lr=3e-4, patience=12),
    pdg=dict(epochs=50, lr=3e-4, patience=12),
    P2=dict(epochs=60, lr=3e-4, patience=12),
    fusion=dict(epochs=60, lr=1e-3, patience=12),
)
DEFAULT_SCHEDULE = dict(
    epochs=60,
    lr=3e-4,
    patience=12,
    warmup=5,
    weight_decay=1e-4,
    clip=1.0,
    eta_min=0.01,  # fraction of lr reached at the end of the cosine
    batch=None,
)
NO_DECAY = ("cost_flags",)  # keeps the 512 pooled flag sensitivities alive


def schedule(family=None, **overrides):
    s = dict(DEFAULT_SCHEDULE, **SCHEDULES.get(family, {}))
    s.update({k: v for k, v in overrides.items() if v is not None})
    require(
        s["epochs"] > s["warmup"] >= 0 and s["patience"] >= 1 and s["lr"] > 0 and s["clip"] > 0,
        "schedule",
    )
    return s


def lr_at(epoch, s):
    """Closed form of the learning rate used during ``epoch`` (0-based)."""
    lr, warmup = s["lr"], s["warmup"]
    if epoch < warmup:
        return lr * (epoch + 1) / (warmup + 1)
    eta = lr * s["eta_min"]
    t, span = epoch - warmup, s["epochs"] - warmup
    return eta + (lr - eta) * (1 + math.cos(math.pi * min(t, span) / span)) / 2


def fit_epochs(modules, step, validate, *, deadline=None, family=None, **overrides):
    """AdamW + linear warmup + CosineAnnealingLR + gradient clipping + early stopping.

    ``step()`` yields batch losses, ``validate()`` returns the inner validation loss.
    Patience only counts after the warmup. Before each epoch the loop checks that the
    slowest epoch so far still fits before ``deadline``: the slice never overruns."""
    import time

    import torch

    s = schedule(family, **overrides)
    named = [(n, p) for m in modules for n, p in m.named_parameters() if p.requires_grad]
    params = [p for _, p in named]
    decay = [p for n, p in named if p.ndim >= 2 and not n.startswith(NO_DECAY)]
    rest = [p for n, p in named if not (p.ndim >= 2 and not n.startswith(NO_DECAY))]
    groups = [dict(params=decay, weight_decay=s["weight_decay"])]
    if rest:
        groups.append(dict(params=rest, weight_decay=0.0))
    opt = torch.optim.AdamW(groups, lr=s["lr"])
    cosine = None
    best, best_epoch, stale, state, done = math.inf, None, 0, None, 0
    lrs, durations, truncated = [], [], False

    def late(extra=0.0):
        return deadline is not None and time.monotonic() + extra > deadline

    for epoch in range(s["epochs"]):
        if durations and late(max(durations)):
            truncated = True
            break
        if epoch < s["warmup"]:
            for g in opt.param_groups:
                g["lr"] = lr_at(epoch, s)
        elif cosine is None:
            for g in opt.param_groups:
                g["lr"] = s["lr"]
            cosine = torch.optim.lr_scheduler.CosineAnnealingLR(
                opt, T_max=s["epochs"] - s["warmup"], eta_min=s["lr"] * s["eta_min"]
            )
        lrs.append(opt.param_groups[0]["lr"])
        begin = time.monotonic()
        for m in modules:
            m.train()
        for loss in step():
            if not loss.requires_grad:
                continue  # batch without any label
            opt.zero_grad(set_to_none=True)
            require(bool(torch.isfinite(loss)), "loss")
            loss.backward()
            torch.nn.utils.clip_grad_norm_(params, s["clip"])
            opt.step()
            if late():
                truncated = True
                break
        for m in modules:
            m.eval()
        with torch.no_grad():
            score = float(validate())
        require(math.isfinite(score), "validation loss")
        if cosine is not None:
            cosine.step()
        done += 1
        durations.append(time.monotonic() - begin)
        if score < best:
            best, best_epoch, stale = score, epoch, 0
            state = [copy.deepcopy(m.state_dict()) for m in modules]
        elif epoch >= s["warmup"]:
            stale += 1
        if stale >= s["patience"] or truncated:
            break
    require(state is not None, "training")
    for m, saved in zip(modules, state, strict=True):
        m.load_state_dict(saved)
    return dict(
        epochs=done,
        best_epoch=best_epoch,
        validation=best,
        truncated=truncated,
        schedule="warmup-cosine",
        max_epochs=s["epochs"],
        patience=s["patience"],
        lr=lrs,
    )


def train(model, batches, objective, validate, epochs=None, *, family=None, deadline=None):
    """Single-model wrapper of ``fit_epochs`` (Wave 3 Modal worker)."""
    fit_epochs(
        [model],
        lambda: (objective(model, batch) for batch in batches()),
        lambda: validate(model),
        deadline=deadline,
        family=family,
        epochs=epochs,
    )
    return model


def embed_windows(checkpoint, revision, texts, width, device="cuda"):
    """Frozen bi-encoder, no padded token contributes to a window embedding."""
    import torch
    from torch.nn.functional import normalize

    tokenizer, model = frozen_encoder(checkpoint, revision)
    model = model.to(device)
    with torch.inference_mode():
        for digest, text in texts:
            tokens = tokenizer.encode(text, add_special_tokens=False)
            pieces = windows(tokens, width)
            size = 8192 // width
            for start in range(0, len(pieces), size):
                batch = pieces[start : start + size]
                inputs = tokenizer.pad(
                    [dict(input_ids=ids) for ids, _ in batch], padding=True, return_tensors="pt"
                ).to(device)
                mask = inputs["attention_mask"].unsqueeze(-1)
                output = model(**inputs).last_hidden_state.float()
                pooled = (output * mask).sum(1) / mask.sum(1)
                require(
                    torch.isfinite(pooled).all().item()
                    and (pooled.norm(dim=-1) > 1e-12).all().item(),
                    "invalid window",
                )
                vectors = normalize(pooled, dim=-1).half().cpu()
                for i, ((_, mass), vector) in enumerate(zip(batch, vectors, strict=True)):
                    yield digest, start + i, mass, vector


def distill_batch(model, batch):
    """One joint batch, with NaN for missing labels and no gradients through teacher logits."""
    import torch

    loss = []
    for key in ("pair", "span"):
        if key in batch:
            data = batch[key]
            logits = model(key, **data["inputs"])
            loss.append(
                binary_loss(logits, data["labels"], data.get("teacher"), data.get("weight"))
            )
    if "project" in batch:
        data = batch["project"]
        projected = model("project", embedding=data["embedding"])
        loss.append(
            (1 - torch.nn.functional.cosine_similarity(projected, data["teacher"].detach())).mean()
        )
    if "cost" in batch:
        data = batch["cost"]
        contexts = data["context"]
        pooled = []
        hotspots = []
        for sites, valid, chunks in zip(data["sites"], data["valid"], data["chunks"], strict=True):
            h, logit = model("site", site=sites, valid=valid)
            target = contexts.new_zeros(128)
            summary = torch.cat([h.mean(0), h.amax(0)]) if len(h) else target
            vectors = model("project", embedding=chunks)
            mean = torch.nn.functional.normalize(vectors, dim=-1).mean(0) if len(chunks) else target
            pooled.append(torch.cat([summary, mean]))
            hotspots.append(logit.flatten())
        result = model(
            "cost", pooled=torch.stack(pooled), context=contexts, valid=data["context_valid"]
        )
        labels = dict(data["labels"])
        if "gold" in data:
            scores = torch.nn.utils.rnn.pad_sequence(
                hotspots, batch_first=True, padding_value=-torch.inf
            )
            masks = torch.nn.utils.rnn.pad_sequence(
                data["gold"], batch_first=True, padding_value=False
            )
            labels["hotspots"] = (scores, masks)
        loss.append(cost_loss(result, labels, data.get("teacher"), data.get("weight")))
    require(loss, "empty batch")
    return sum(loss)


def gbdt_sweep(train, tune, classes=2, seeds=(42, 43, 44)):
    """Yield one fitted teacher at a time to bound memory."""
    for seed in seeds:
        for backend in ("lightgbm", "xgboost", "catboost"):
            for depth in (4, 6):
                yield backend, depth, seed, fit_gbdt(backend, depth, train, tune, seed, classes)
