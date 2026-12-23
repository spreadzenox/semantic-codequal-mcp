"""Metrics operate on all labelled cases, including abstentions and generation misses."""

import json
import math
import random
from collections import defaultdict
from pathlib import Path
from statistics import correlation, fmean

from .abi_v2 import require

SEEDS = (42, 43, 44)


def scores(tp, fp, fn):
    return dict(
        tp=tp,
        fp=fp,
        fn=fn,
        precision=tp / (tp + fp or 1),
        recall=tp / (tp + fn or 1),
        f1=2 * tp / (2 * tp + fp + fn or 1),
    )


def binary(rows):
    tp = fp = fn = 0
    for y, p in rows:
        if y is None:
            continue
        tp += bool(y and p)
        fp += bool(not y and p)
        fn += bool(y and not p)
    return scores(tp, fp, fn)


def mean(xs):
    xs = list(xs)
    return fmean(xs) if xs else None


def pairwise(rows):
    rows = list(rows)

    def label(r):
        return r["label"] if r["label"] != "B" or r["applicable"] else "F"

    def metric(labels, types=None):
        return binary(
            (label(r) in "ABC", r["alert"])
            for r in rows
            if label(r) in labels and (types is None or r.get("clone_type", r.get("type")) in types)
        )

    def fpr(key):
        return mean(bool(r["alert"]) for r in rows if label(r) in "DE" and r[key])

    return dict(
        strict=metric("AD"),
        relaxed=metric("ABCDE"),
        type34=metric("AD", (3, 4)),
        type3=metric("AD", (3,)),
        type4=metric("AD", (4,)),
        hard_neg_fpr=fpr("hard_negative"),
        boilerplate_fpr=fpr("boilerplate"),
        factor=binary((r["factorable"], r["factor_alert"]) for r in rows),
        duplicate=binary((r["duplicate"], r["alert"]) for r in rows),
    )


def action_scores(rows):
    tp = fp = fn = 0
    for y, alert, valid in rows:
        hit = bool(y and alert and valid)
        tp += hit
        fp += bool(alert and not hit)
        fn += bool(y and not hit)
    return scores(tp, fp, fn)


def iou(a, b):
    require(a[0] < a[1] and b[0] < b[1], "span")
    overlap = max(0, min(a[1], b[1]) - max(a[0], b[0]))
    return overlap / (a[1] - a[0] + b[1] - b[0] - overlap)


def assignment(weights):
    """Hungarian algorithm, zero-weight padding permits unmatched occurrences."""
    n = len(weights)
    u, v, p, way = ([0] * (n + 1) for _ in range(4))
    for i in range(1, n + 1):
        p[0] = i
        j = 0
        dist = [math.inf] * (n + 1)
        used = set()
        while p[j]:
            used.add(j)
            row = p[j]
            for k in range(1, n + 1):
                if k in used:
                    continue
                cost = -weights[row - 1][k - 1] - u[row] - v[k]
                if cost < dist[k]:
                    dist[k], way[k] = cost, j
            delta, next_j = min((dist[k], k) for k in range(1, n + 1) if k not in used)
            for k in range(n + 1):
                if k in used:
                    u[p[k]] += delta
                    v[k] -= delta
                else:
                    dist[k] -= delta
            j = next_j
        while j:
            p[j] = p[way[j]]
            j = way[j]
    return [(p[j] - 1, j - 1) for j in range(1, n + 1) if weights[p[j] - 1][j - 1] > 0]


def span_f1(predicted, gold, intra=False):
    """One canonical function pair. Each occurrence is ((l0,l1),(r0,r1))."""
    n = max(len(predicted), len(gold))
    w = [[0.0] * n for _ in range(n)]
    exact = set()
    for i, (a, b) in enumerate(predicted):
        for j, (c, d) in enumerate(gold):
            for x, y in [(c, d), (d, c)] if intra else [(c, d)]:
                left, right = iou(a, x), iou(b, y)
                if min(left, right) >= 0.70:
                    w[i][j] = max(w[i][j], 2 * n + 1 + left + right)
                    if left == right == 1:
                        exact.add((i, j))
    matches = assignment(w)
    tp = len(matches)
    return dict(
        **scores(tp, len(predicted) - tp, len(gold) - tp),
        exact=len(exact.intersection(matches)),
        matches=matches,
    )


def recall_at_10(queries):
    values = []
    excluded = 0
    for ranking, gold in queries:
        gold = set(gold)
        if gold:
            values.append(len(gold.intersection(ranking[:10])) / len(gold))
        else:
            excluded += 1
    return dict(recall10=mean(values), excluded=excluded, support=len(values))


def macro_f1(rows):
    matrix = [[0] * 8 for _ in range(7)]
    for y, p in rows:
        if y is not None:
            require(y in range(7) and (p is None or p in range(7)), "class")
            matrix[y][7 if p is None else p] += 1
    support = list(map(sum, matrix))
    values = [
        2 * r[i] / (support[i] + sum(col[i] for col in matrix) or 1) for i, r in enumerate(matrix)
    ]
    return dict(macro_f1=fmean(values) if all(support) else None, support=support, matrix=matrix)


def spearman(rows):
    data = [(a, b) for a, b in rows if a is not None and b is not None]
    if len(data) < 2:
        return None
    x, y = zip(*data, strict=True)
    if min(len(set(x)), len(set(y))) < 2:
        return None
    return correlation(x, y, method="ranked")


def top1(rows):
    return mean(pred in gold if pred is not None else False for pred, gold in rows if gold)


def ece(rows):
    bins = [[] for _ in range(10)]
    for p, y in rows:
        require(0 <= p <= 1 and y in (0, 1), "ece")
        bins[min(9, int(10 * p))].append(p - y)
    n = sum(map(len, bins))
    return sum(abs(math.fsum(b)) for b in bins) / n if n else None


def bootstrap(rows, metric=fmean, n_boot=2000, seed=42, margin=0.0):
    """Rows (component, baseline, candidate). Recompute nonlinear metrics on paired draws."""
    groups = defaultdict(list)
    for component, a, b in rows:
        groups[component].append((a, b))
    require(len(groups) >= 2 and n_boot > 0, "components")
    groups = list(groups.values())

    def gain(draw):
        a, b = zip(*(pair for g in draw for pair in g), strict=True)
        result = metric(b) - metric(a)
        require(math.isfinite(result), "gain")
        return result

    rng = random.Random(seed)
    draws = sorted(gain(rng.choices(groups, k=len(groups))) for _ in range(n_boot))
    return dict(
        gain=gain(groups),
        lower=draws[math.ceil(0.025 * n_boot) - 1],
        upper=draws[math.ceil(0.975 * n_boot) - 1],
        p=(1 + sum(d <= -margin for d in draws)) / (n_boot + 1),
        components=len(groups),
    )


def holm(pvalues):
    result = {}
    m = len(pvalues)
    adjusted = 0.0
    for i, (k, p) in enumerate(sorted(pvalues.items(), key=lambda x: x[1])):
        require(0 <= p <= 1, "p")
        adjusted = max(adjusted, min(1.0, (m - i) * p))
        result[k] = adjusted
    return result


# Gains for error/latency metrics are reductions, expressed relatively for FPR and p95.
PRIMARY = {
    "generation": {"recall34": 0.02, "p95_reduction": 0.25},
    "gbdt": {"strict_f1": 0.01, "boilerplate_reduction": 0.25},
    "biencoder": {"recall10": 0.02, "span_f1": 0.02},
    "pdg": {"type34_f1": 0.02},
    "fusion": {"ece_reduction": 0.01},
    "P1": {"macro_f1": 0.02, "action_f1": 0.02},
    "P2": {"top1": 0.02, "macro_f1": 0.02},
    "P3": {"action_f1": 0.02},
    "P4": {"recall": 0.02},
}
STUDENT = {
    "student_dup": ("strict_f1", "relaxed_f1", "type34_f1", "span_f1", "factor_f1", "recall10"),
    "student_perf": ("cpu_macro_f1", "peak_macro_f1", "action_f1", "top1"),
}


def keep_drop(trials):
    """Apply Holm jointly across preregistered primary endpoints.

    A student is tried against the deterministic baseline (margin 0) and kept when it
    beats it on every endpoint: any gain of the served hybrid is kept (W6C revision).
    Its non-inferiority to the teacher is reported, it no longer decides."""
    adjusted = holm(
        {(name, key): s["p"] for name, t in trials.items() for key, s in t["stats"].items()}
    )
    decisions = {}
    for name, t in trials.items():
        family = t["family"]
        stats = t["stats"]
        safe = all(t.get(k) is True for k in ("safe", "budget_ok", "pre_selection"))

        def passes(key, *, trial=name, results=stats):
            return key in results and adjusted[trial, key] <= 0.05

        if family in STUDENT:
            ok = all(passes(k) and stats[k]["lower"] > 0 for k in STUDENT[family])
            if family == "student_dup":
                ok = ok and t.get("heads_p95_ms", math.inf) <= 60
        elif family == "P0":
            ok = True
        else:
            constraints = dict(
                p95_reduction=t.get("recall_delta", -1) >= -0.005,
                boilerplate_reduction=abs(t.get("recall_delta", -1)) <= 0.01,
                ece_reduction=t.get("f1_delta", -1) >= -0.005,
                recall=t.get("fixed_precision") is True,
            )
            ok = any(
                passes(k)
                and stats[k]["lower"] > 0
                and stats[k]["gain"] >= threshold - 1e-12
                and constraints.get(k, True)
                for k, threshold in PRIMARY[family].items()
            )
            if family == "P3":
                ok = ok and t.get("precision", 0) >= 0.95 and t.get("optimal_fpr", 1) <= 0.02
        decisions[name] = "Keep" if safe and ok else "Drop"
    return decisions


def report(root, metrics, trials):
    root = Path(root)
    root.mkdir(parents=True, exist_ok=True)
    result = dict(metrics=metrics, trials=trials, decisions=keep_drop(trials))
    (root / "report.json").write_text(json.dumps(result, allow_nan=False, indent=2))
    lines = ["# Ablation", "", "| Trial | Decision |", "|---|---|"]
    lines.extend(f"| {k} | {v} |" for k, v in result["decisions"].items())
    lines.extend(["", "## Metrics", "", "~~~json", json.dumps(metrics, indent=2), "~~~"])
    (root / "report.md").write_text("\n".join(lines) + "\n")
    return result
