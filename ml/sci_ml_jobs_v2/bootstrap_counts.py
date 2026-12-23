"""Resample component counts, preserving the Python RNG and nonlinear scores."""

import random
from functools import lru_cache

from . import ablation_v2 as abl


@lru_cache(maxsize=2)
def frequencies(size, draws, seed):
    import numpy as np

    rng = random.Random(seed)
    return np.array(
        [np.bincount(rng.choices(range(size), k=size), minlength=size) for _ in range(draws)],
        dtype=float,
    )


def counts(rows, key):
    if key in ("macro_f1", "cpu_macro_f1", "peak_macro_f1"):
        result = []
        for axis in ["cpu", "peak"]:
            if key != "macro_f1" and key != axis + "_macro_f1":
                continue
            matrix = abl.macro_f1(r[axis] for r in rows if axis in r)["matrix"]
            for i, row in enumerate(matrix):
                result.extend([row[i], sum(row), sum(col[i] for col in matrix)])
        return result
    if key == "span_f1":
        return [sum(r.get("span_" + k, 0) for r in rows) for k in ("tp", "fp", "fn")]
    if key == "action_f1":
        s = abl.action_scores(
            (r["action_y"], r["action_alert"], r.get("action_valid", True))
            for r in rows
            if "action_y" in r
        )
        return [s["tp"], s["fp"], s["fn"], sum("action_y" in r for r in rows)]
    if key == "strict_f1":
        rows = [r for r in rows if r.get("label", "A") in ("A", "D")]
    if key == "type34_f1":
        rows = [r for r in rows if r.get("clone_type") in (3, 4)]
    y, p = ("factorable", "factor_alert") if key == "factor_f1" else ("y", "alert")
    s = abl.binary((r[y], r[p]) for r in rows if y in r)
    return [s["tp"], s["fp"], s["fn"]]


def samples(groups, key, draws, seed):
    if key not in {
        "macro_f1",
        "cpu_macro_f1",
        "peak_macro_f1",
        "span_f1",
        "action_f1",
        "strict_f1",
        "type34_f1",
        "relaxed_f1",
        "factor_f1",
    }:
        return None
    try:
        import numpy as np
    except ImportError:
        return None
    freq = frequencies(len(groups), draws, seed)

    def evaluate(side):
        data = freq @ np.array([counts([pair[side] for pair in g], key) for g in groups])
        if "macro" in key:
            hit, support, pred = data.reshape(draws, -1, 7, 3).transpose(3, 0, 1, 2)
            axes = (2 * hit / np.maximum(support + pred, 1)).mean(2)
            valid = (support > 0).all(2)
            return np.where(valid, axes, 0).sum(1) / valid.sum(1)
        tp, fp, fn = data.T[:3]
        denom = 2 * tp + fp + fn
        value = 2 * tp / np.maximum(denom, 1)
        if key == "strict_f1":
            value[tp + fn == 0] = np.nan
        if key == "span_f1":
            value[denom == 0] = np.nan
        if key == "action_f1":
            value[data[:, 3] == 0] = np.nan
        return value

    with np.errstate(invalid="ignore"):
        result = evaluate(1) - evaluate(0)
    return [None if np.isnan(v) else float(v) for v in result]
