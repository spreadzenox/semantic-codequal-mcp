"""Check analyzer JSONL against every sealed before/after size and unit."""

import argparse
import json
import math
import sys
from collections import Counter, defaultdict
from pathlib import Path

from oracle import verify


def wilson(successes, n):
    if not n:
        return None
    z = 1.959963984540054
    p = successes / n
    center = p + z * z / (2 * n)
    radius = z * math.sqrt((p * (1 - p) + z * z / (4 * n)) / n)
    return [
        0.0 if successes == 0 else max(0, (center - radius) / (1 + z * z / n)),
        1.0 if successes == n else min(1, (center + radius) / (1 + z * z / n)),
    ]


def matrix(count):
    result = {k: count[k] for k in ("tp", "tn", "fp", "fn", "invalid")}
    for label, hits, total in [
        ("recall", count["tp"], count["positives"]),
        ("false_alert_rate", count["fp"], count["negatives"]),
    ]:
        result[label] = hits / total if total else None
        result[label + "_ci95"] = wilson(hits, total)
    return result


def evaluate(cases, results, predictions):
    ids = {c["id"] for c in cases}
    seen = {}
    errors = []
    for p in predictions:
        if not isinstance(p, dict) or type(p.get("id")) is not str or p["id"] not in ids:
            errors.append("unknown prediction")
        elif p["id"] in seen:
            errors.append("duplicate " + p["id"])
        else:
            seen[p["id"]] = p
    strata = defaultdict(Counter)
    families = defaultdict(Counter)
    units = defaultdict(lambda: dict(checked=0, under=0, missing=0))
    total = Counter()
    examples = {}
    for c in cases:
        key = c["id"]
        p = seen.get(key, {})
        verdict = p.get("verdict")
        positive = c["expected_verdict"] == "regression"
        if verdict not in ("regression", "control") or not isinstance(p.get("findings"), list):
            kind = "invalid"
        else:
            alert = verdict == "regression"
            kind = ("tp" if alert else "fn") if positive else ("fp" if alert else "tn")
        family = c["stratum"] + "/" + c["family"]
        for target in (total, strata[c["stratum"]], families[family]):
            target[kind] += 1
            target["positives" if positive else "negatives"] += 1
        if kind in ("fp", "fn", "invalid"):
            examples.setdefault((family, kind), dict(id=key, family=family, reason=kind))
        for cell in results[key]["cells"]:
            for unit in c["contract"]["units"]:
                counts = units[unit]
                counts["checked"] += 1
                observed = max(s[unit] for s in cell["samples"])
                try:
                    bound = p["predicted_bounds"][cell["side"]][str(cell["n"])][unit]
                except (KeyError, TypeError):
                    bound = None
                if type(bound) is not int or bound < 0:
                    reason = "missing"
                elif observed > bound:
                    reason = "under"
                else:
                    continue
                counts[reason] += 1
                # Retain the smallest witnessed input for each family and unit.
                slot = (family, unit, reason)
                if slot not in examples or examples[slot]["n"] > cell["n"]:
                    examples[slot] = dict(
                        id=key,
                        family=family,
                        reason=reason,
                        unit=unit,
                        side=cell["side"],
                        n=cell["n"],
                        observed=observed,
                        predicted=bound,
                    )
    under = sum(v["under"] for v in units.values())
    missing = sum(v["missing"] for v in units.values())
    passed = (
        not errors
        and not total["invalid"]
        and not missing
        and not under
        and total["positives"] == total["negatives"] == 500
        and total["tp"] >= 475
        and total["fp"] <= 5
    )
    return dict(
        gate="PASS" if passed else "FAIL",
        overall=matrix(total),
        underestimations=under,
        missing_bounds=missing,
        errors=errors,
        strata={k: matrix(v) for k, v in strata.items()},
        families={k: matrix(v) for k, v in families.items()},
        units=dict(units),
        counterexamples=list(examples.values()),
    )


def unique(items):
    obj = dict(items)
    if len(obj) != len(items):
        raise ValueError("duplicate JSON key")
    return obj


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("predictions", type=Path)
    args = parser.parse_args()
    try:
        cases, results = verify()
        with args.predictions.open() as stream:
            report = evaluate(
                cases, results, (json.loads(line, object_pairs_hook=unique) for line in stream)
            )
    except (OSError, ValueError, KeyError, TypeError) as exc:
        print(f"FAIL {exc}", file=sys.stderr)
        return 1
    print(json.dumps(report, indent=2, sort_keys=True))
    return int(report["gate"] != "PASS")


if __name__ == "__main__":
    sys.exit(main())
