#!/usr/bin/env python3
"""What each fact of `sci_fix::place` is worth, learned on functions that projects already share.

    place <repo> > <name>.jsonl            (cargo example of sci-fix, one file a repository)
    python3 -I place_fit.py --learn <files…> --test <files…>

A choice among the files of one function: softmax over the weighted facts, a little weight decay.
Prints the weights, and how often the right file comes first where nothing was learned.
"""
import argparse
import json
from collections import defaultdict

import numpy as np


def read(paths):
    out = []
    for path in paths:
        by = defaultdict(list)
        for line in open(path):
            row = json.loads(line)
            by[row["fn"]].append(row)
        for rows in by.values():
            facts = np.array([r["facts"] for r in rows])
            right = [i for i, r in enumerate(rows) if r["right"]]
            out.append((path, facts, right[0] if right else None, rows))
    return out


def fit(groups, decay=0.02, steps=3000, rate=0.05):
    use = [(p, f, i) for p, f, i, _ in groups if i is not None]
    # A large repository must not decide alone.
    count = defaultdict(int)
    for p, _, _ in use:
        count[p] += 1
    part = np.array([min(1.0, 40 / count[p]) for p, _, _ in use])
    w = np.zeros(use[0][1].shape[1])
    m, v = np.zeros_like(w), np.zeros_like(w)
    for step in range(1, steps + 1):
        g = decay * w
        for (_, facts, i), k in zip(use, part):
            s = facts @ w
            p = np.exp(s - s.max())
            p /= p.sum()
            g += k * (p @ facts - facts[i]) / part.sum()
        m, v = 0.9 * m + 0.1 * g, 0.999 * v + 0.001 * g * g
        w -= rate * (m / (1 - 0.9**step)) / (np.sqrt(v / (1 - 0.999**step)) + 1e-8)
    return w


def score(groups, w):
    out = defaultdict(lambda: [0, 0, 0])
    for path, facts, i, _ in groups:
        order = np.argsort(-(facts @ w), kind="stable")
        rank = list(order).index(i) if i is not None else 99
        for k in (path, "all"):
            out[k][0] += rank == 0
            out[k][1] += rank < 3
            out[k][2] += 1
    return out


def neutral(facts, s, best):
    """The best of the files that all users already take something from, not one of them."""
    all_ = [k for k in range(len(s)) if facts[k][0] >= 1 and not facts[k][5]]
    return max(all_, key=lambda k: s[k]) if all_ else None


def settle(groups, w):
    """The three limits of `place.rs`, by rules set before the measure, on what was learned only."""
    rows = []
    for _, facts, i, _ in groups:
        s = facts @ w
        b = int(np.argmax(s))
        n = neutral(facts, s, b)
        page = facts[b][5] > 0 and facts[b][0] < 1
        rows.append((float(s[b]), b == i, page, float(s[n]) if n is not None else -9.0, n is not None and n == i))
    # The widest margin that is right as often as the best one.
    margins = [0, 0.3, 0.6, 1.0, 1.5, 2.0]
    right = {m: sum(nr if page and ns >= s - m else r for s, r, page, ns, nr in rows) for m in margins}
    margin = max(m for m in margins if right[m] == max(right.values()))
    # Below `least` the best one is right less than one time in three.
    least = 0.0
    for t in np.arange(1, 9, 0.1):
        under = [r for s, r, *_ in rows if s < t]
        if len(under) >= 20 and sum(under) / len(under) < 1 / 3:
            least = round(float(t), 1)
    # A file that all use, against a new one: right at least one time in three from here on.
    low = [(ns, nr) for s, _, _, ns, nr in rows if s < least and ns > -9]
    floor = least
    for t in np.arange(1, least, 0.1):
        over = [r for s, r in low if s >= t]
        if len(over) >= 10 and sum(over) / len(over) >= 1 / 3:
            floor = round(float(t), 1)
            break
    return margin, least, floor, right


def ruled(groups, w, margin):
    ok = 0
    for _, facts, i, _ in groups:
        s = facts @ w
        b = int(np.argmax(s))
        n = neutral(facts, s, b)
        if facts[b][5] > 0 and facts[b][0] < 1 and n is not None and s[n] >= s[b] - margin:
            b = n
        ok += b == i
    return ok


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--learn", nargs="+", required=True)
    p.add_argument("--test", nargs="+", required=True)
    args = p.parse_args()
    learn, test = read(args.learn), read(args.test)
    w = fit(learn)
    print("weights", [round(float(x), 2) for x in w])
    for name, groups in (("learned on", learn), ("test", test)):
        for path, (one, three, n) in score(groups, w).items():
            print(f"{name:10} {path.split('/')[-1]:50} first {one} ({one / n:.0%}), among three {three} ({three / n:.0%}), of {n}")
    margin, least, floor, right = settle(learn, w)
    print("limits", json.dumps({"MARGIN": margin, "LEAST": least, "NEUTRAL": floor}), "right by margin", right)
    print(f"with the margin: learned {ruled(learn, w, margin)} of {len(learn)}, test {ruled(test, w, margin)} of {len(test)}")
    marks = sorted((float((f @ w).max()), int(np.argmax(f @ w) == i)) for _, f, i, _ in learn if len(f))
    for q in range(10):
        part = marks[q * len(marks) // 10 : (q + 1) * len(marks) // 10]
        print(f"best score {part[0][0]:.1f} to {part[-1][0]:.1f}: right {sum(x[1] for x in part)} of {len(part)}")


if __name__ == "__main__":
    main()
