"""Fit on disjoint calibration components. Only validation/audit may activate a route."""

import hashlib
import math
from copy import deepcopy
from dataclasses import dataclass

from .abi_v2 import dumps, keys, number, require, sha


def nat(x):
    return type(x) is int and x >= 0


def prob(x):
    return number(x) and 0 <= x <= 1


def pos(x):
    return number(x) and x > 0


def beta_inv_upper(k, n, confidence=0.95):
    require(nat(k) and nat(n) and 0 < confidence < 1, "counts")
    if k >= n:
        return 1.0
    if not k:
        return -math.expm1(math.log1p(-confidence) / n)
    # log-sum-exp avoids underflow of the zero-success term.
    coeff = [math.lgamma(n + 1) - math.lgamma(i + 1) - math.lgamma(n - i + 1) for i in range(k + 1)]
    lo, hi = 0.0, 1.0
    for _ in range(64):
        p = (lo + hi) / 2
        if p in (lo, hi):
            break
        a, b = math.log(p), math.log1p(-p)
        terms = [c + i * a + (n - i) * b for i, c in enumerate(coeff)]
        m = max(terms)
        if m + math.log(math.fsum(math.exp(t - m) for t in terms)) > math.log1p(-confidence):
            lo = p
        else:
            hi = p
    return hi


def softplus(x):
    return max(x, 0) + math.log1p(math.exp(-abs(x)))


def sigmoid(x):
    return math.exp(-softplus(-x))


def temperature(samples, *, split="calib_temp"):
    """NLL is convex in inverse temperature. Binary logits or vectors of class logits."""
    require(split == "calib_temp", "split")
    rows = []
    for logits, y in samples:
        if y is None:
            continue
        z = [0.0, logits] if number(logits) else list(logits)
        require(all(map(number, z)) and y in range(len(z)), "logits")
        rows.append(([x - max(z) for x in z], y))
    require(rows, "support")
    lo, hi = 0.01, 100.0
    for _ in range(60):
        mid = (lo + hi) / 2
        grad = 0.0
        for z, y in rows:
            weights = [math.exp(mid * x) for x in z]
            grad += math.sumprod(weights, z) / sum(weights) - z[y]
        if grad > 0:
            hi = mid
        elif grad < 0:
            lo = mid
        else:
            return 1 / mid
    return 1 / mid


def fit_temperatures(samples, *, split):
    def fit(name):
        return temperature(samples[name], split=split)

    return {
        **{k: dict(temperature=fit(k), temperature_f=fit(k + "_f")) for k in ("pair", "span")},
        **{k + "_temperature": [fit(k + str(i)) for i in range(2)] for k in ("class", "flag")},
        "factor_temperature": fit("factor"),
        "action_temperature": fit("action"),
    }


@dataclass(frozen=True)
class Vote:
    C: float = 0.0
    P: float = 0.5
    u: float = 1.0
    labels: frozenset = frozenset((0, 1))
    decision: int | None = None


def aggregate(logits, policy, previous=None, *, comparable=True, coverage=1.0, critical_loss=False):
    """Only R1..Rr are supplied. Empty prefix is R0."""
    if not logits or not comparable or critical_loss or not 0.9 <= coverage <= 1:
        return Vote()
    require(len(logits) <= 3, "level")
    c, u, sign = 0.0, 1.0, 0
    for a, b in logits:
        require(number(a) and number(b), "logits")
        p, f = sigmoid(a / policy["temperature"]), sigmoid(b / policy["temperature_f"])
        s = (p > 0.5) - (p < 0.5)
        if sign * s < 0:
            return Vote()
        sign = sign or s
        c = max(c, abs(2 * p - 1) * (1 - f))
        u = min(u, f)
    if previous:
        c = min(c, previous.C)
    p = (1 + sign * c) / 2
    q = policy["q_r0_r3"][len(logits)]
    labels = frozenset(i for i, r in enumerate((p, 1 - p)) if r <= q)
    if previous:
        labels |= previous.labels
    decision = None
    if (
        len(labels) == 1
        and u <= policy["max_f"]
        and (not previous or previous.decision is not None)
    ) and (0 in labels or p >= policy["tau"]):
        decision = next(iter(labels))
    return Vote(c, p, u, labels, decision)


def quantile(values, alpha):
    n = len(values)
    rank = math.ceil((n + 1) * (1 - alpha))
    require(rank <= n, "conformal support")
    return sorted(values)[rank - 1]


def conformal_pair(rows, *, split="calib_conformal"):
    require(split == "calib_conformal", "split")
    groups = [{} for _ in range(4)]
    for component, level, p_true in rows:
        require(level in range(4) and prob(p_true), "pair")
        g = groups[level]
        g[component] = max(g.get(component, 0), 1 - p_true)
    q = [1.0] * 4
    for i in (3, 2, 1):
        if len(groups[i]) >= 19:
            q[i] = max(quantile(groups[i].values(), 0.05), q[i + 1] if i < 3 else 0)
    return dict(q_r0_r3=q, n_r0_r3=list(map(len, groups)))


def interval(triple, q=0.0):
    m, lower, u = triple
    require(all(number(x) for x in triple) and number(q) and q >= 0, "interval")
    return m - softplus(lower) - q, m + softplus(u) + q


def conformal_cost(rows, *, split="calib_conformal"):
    require(split == "calib_conformal", "split")
    maxima = {}
    seen = [set() for _ in range(5)]
    for component, preds, targets in rows:
        require(len(preds) == len(targets) == 5, "targets")
        for i, y in enumerate(targets):
            if y is None:
                continue
            require(number(y), "target")
            seen[i].add(component)
            lwr, upr = interval(preds[i])
            maxima[component] = max(maxima.get(component, 0), lwr - y, y - upr)
    require(all(seen), "cost support")
    return [quantile(maxima.values(), 0.1)] * 5, list(map(len, seen)), len(maxima)


# Preregistered SOTA-v2 / W5D ambition levels. Since the W6C revision (2026-12-21, before
# the audit split was opened) they are reported as ``preregistered_gates_passed`` and no
# longer decide ``audit_passed``: the served hybrid passes when it beats the deterministic
# baseline (dup B0, perf P0 = sci-cost) on every ``VERSUS`` metric of the audit split.
DUP_MIN = dict(
    strict_f1=0.92,
    strict_precision=0.96,
    strict_recall=0.88,
    type34_f1=0.85,
    span_f1=0.85,
    recall10=0.90,
    factor_f1=0.90,
    coverage_pair=0.95,
    coverage_span=0.95,
)
DUP_MAX = dict(hard_neg_fpr=0.02, boilerplate_fpr=0.03, ece_pair=0.04)
COST_MIN = dict(
    action_f1=0.88,
    action_precision=0.95,
    action_recall=0.82,
    cpu_macro_f1=0.88,
    peak_macro_f1=0.90,
    spearman_ops=0.90,
    spearman_peak=0.90,
    top1=0.85,
    coverage_cost=0.90,
    opaque_abstention=0.95,
    rust_opaque_abstention=1.0,
)
OPTIMAL_FPR_MAX = 0.02
ERROR_KEYS = ["r3_r2", "r2_r1", "r1_r0", "r3_r0"]
# W5D certification: BetaInv(0.95; k + 1, n - k) <= 0.05 on at least 1 100 optimal rows.
N_OPTIMAL_MIN = 1100
# Hybrid-versus-deterministic gates: metric -> [served hybrid, deterministic baseline].
VERSUS = dict(
    dup=("strict_f1", "type34_f1", "span_f1", "recall10"),
    cost=("action_f1", "cpu_macro_f1", "peak_macro_f1", "top1"),
)


def beats(pair):
    """[hybrid, baseline]: two probabilities, the hybrid strictly above the baseline."""
    return type(pair) is list and len(pair) == 2 and all(map(prob, pair)) and pair[0] > pair[1]


def evaluate_audit_and_build_calibration(template, metrics, *, split="audit"):
    require(split == "audit", "split")
    return _evaluate(template, metrics)


def evaluate_frozen_test(template, metrics):
    """Report a verdict without updating the frozen calibration or its audit digest."""
    result = _evaluate(template, metrics)
    return next(iter(result["routes"].values()))["audit_passed"]


def _evaluate(template, metrics):
    obj = deepcopy(template)
    (route,) = obj["routes"].values()
    n, k = metrics.get("n_optimal", 0), metrics.get("fp_optimal", 0)
    require(nat(n) and nat(k) and k <= n, "counts")
    upper = beta_inv_upper(k, n)
    support = metrics.get("support", {})

    def supported(key):
        return nat(support.get(key)) and support[key] > 0

    def check(bounds, minimum=True):
        return all(
            supported(key)
            and prob(metrics.get(key))
            and (metrics[key] >= val if minimum else metrics[key] <= val)
            for key, val in bounds.items()
        )

    errors = [metrics.get(key) for key in ERROR_KEYS]
    safe = all(nat(e) and e == 0 for e in errors) and all(map(supported, ERROR_KEYS))
    common = metrics.get("exchangeable") is True and metrics.get("drift_free") is True
    quantile_support = all(min(route[t]["n_r0_r3"][1:]) >= 19 for t in ("pair", "span"))
    nc = metrics.get("n_calib_cost_components", 0)
    cost_support = nat(nc) and nc >= 9 and all(0 < x <= nc for x in route["n_cost"])
    preregistered = (
        common
        and safe
        and check(DUP_MIN)
        and check(DUP_MAX, False)
        and quantile_support
        and check(COST_MIN)
        and n >= N_OPTIMAL_MIN
        and k / n <= OPTIMAL_FPR_MAX
        and upper <= 0.05
        and cost_support
    )
    baseline = metrics.get("baseline", {})

    def versus(task):
        # An unsupported or undefined metric is recorded as a tie, which never passes.
        return {
            key: [float(metrics[key]), float(baseline[key])]
            if supported(key) and prob(metrics.get(key)) and prob(baseline.get(key))
            else [0.0, 0.0]
            for key in VERSUS[task]
        }

    table = {task: versus(task) for task in VERSUS}
    dup = quantile_support and all(map(beats, table["dup"].values()))
    cost = cost_support and all(map(beats, table["cost"].values()))
    route["audit"] = dict(
        report_sha256=hashlib.sha256(dumps(metrics)).hexdigest(),
        n_optimal=n,
        fp_optimal=k,
        beta_upper=upper,
        n_calib_cost_components=nc if nat(nc) else 0,
        new_high_confidence_errors=sum(e for e in errors if nat(e)),
        dup_gates_passed=dup,
        cost_gates_passed=cost,
        preregistered_gates_passed=preregistered,
        versus_baseline=table,
        **{
            k: metrics.get(k) if prob(metrics.get(k)) else 0.0
            for k in ("coverage_pair", "coverage_span", "coverage_cost", "ece_pair")
        },
    )
    route["audit_passed"] = dup and cost
    validate_calibration(obj, active=False)
    return obj


def validate_calibration(obj, *, active=True):
    fixed = dict(abi=2, opset=17, blast_version=2, alpha_pair=0.05, alpha_cost=0.1)
    keys(
        obj,
        [
            *fixed,
            *[
                "normalizer_version",
                "cost_catalog",
                "encoder_sha256",
                "tokenizer_sha256",
                "features_sha256",
                "split_sha256",
                "routes",
            ],
        ],
    )
    require(dumps({k: obj[k] for k in fixed}) == dumps(fixed), "versions")
    for k in ("normalizer_version", "cost_catalog"):
        require(isinstance(obj[k], str) and obj[k].strip(), k)
    sha(obj["features_sha256"])
    sha(obj["split_sha256"])
    require(type(obj["routes"]) is dict and len(obj["routes"]) == 1, "route")
    ((name, r),) = obj["routes"].items()
    require(name in ("structural-fp32", "full-fp32"), "profile")
    for key in ("encoder_sha256", "tokenizer_sha256"):
        if name == "full-fp32":
            sha(obj[key])
        else:
            require(obj[key] is None, key)
    keys(
        r,
        [
            "pair",
            "span",
            "factor_temperature",
            "factor_tau",
            "class_temperature",
            "flag_temperature",
            "action_temperature",
            "action_tau",
            "max_optimal",
            "max_uncertain",
            "q_cost",
            "n_cost",
            "audit",
            "audit_passed",
        ],
    )

    def array(a, n, pred):
        return type(a) is list and len(a) == n and all(map(pred, a))

    for key in ("pair", "span"):
        b = r[key]
        keys(b, ["temperature", "temperature_f", "tau", "max_f", "q_r0_r3", "n_r0_r3"])
        q = b["q_r0_r3"]
        require(
            pos(b["temperature"])
            and pos(b["temperature_f"])
            and prob(b["tau"])
            and prob(b["max_f"])
            and array(q, 4, prob)
            and q[0] == 1
            and q == sorted(q, reverse=True)
            and array(b["n_r0_r3"], 4, nat),
            key,
        )
    require(
        all(prob(r[k]) for k in ("factor_tau", "action_tau", "max_optimal", "max_uncertain"))
        and pos(r["factor_temperature"])
        and pos(r["action_temperature"])
        and array(r["class_temperature"], 2, pos)
        and array(r["flag_temperature"], 2, pos)
        and array(r["q_cost"], 5, lambda x: number(x) and x >= 0)
        and len(set(r["q_cost"])) == 1
        and array(r["n_cost"], 5, lambda x: nat(x) and x > 0),
        "route",
    )
    a = r["audit"]
    counts = ["n_optimal", "fp_optimal", "n_calib_cost_components", "new_high_confidence_errors"]
    rates = ["beta_upper", "coverage_pair", "coverage_span", "coverage_cost", "ece_pair"]
    gates = ["dup_gates_passed", "cost_gates_passed"]
    flags = [*gates, "preregistered_gates_passed"]
    keys(a, [*counts, *rates, *flags, "report_sha256", "versus_baseline"])
    sha(a["report_sha256"])
    require(
        all(nat(a[k]) for k in counts)
        and all(prob(a[k]) for k in rates)
        and all(type(a[k]) is bool for k in flags)
        and type(r["audit_passed"]) is bool,
        "audit",
    )
    table = a["versus_baseline"]
    keys(table, list(VERSUS))
    for task, names in VERSUS.items():
        keys(table[task], list(names))
        require(
            all(
                type(v) is list and len(v) == 2 and all(map(prob, v))
                for v in table[task].values()
            ),
            "versus_baseline",
        )
    n, k = a["n_optimal"], a["fp_optimal"]
    bound = beta_inv_upper(k, n)
    require(k <= n and abs(a["beta_upper"] - bound) <= 1e-6, "beta")
    if active or r["audit_passed"]:
        # The served hybrid must beat the deterministic baseline on every metric. The
        # remaining conditions are the minimum supports of the conformal quantiles.
        require(
            r["audit_passed"]
            and all(a[g] for g in gates)
            and all(beats(v) for task in VERSUS for v in table[task].values())
            and a["n_calib_cost_components"] >= max(9, *r["n_cost"])
            and all(min(r[t]["n_r0_r3"][1:]) >= 19 for t in ("pair", "span")),
            "audit failed",
        )


def action_allowed(route, flags, action_logit, quantiles, *, applicable, opaque, previous=None):
    """Static proof and both simultaneous lower bounds must concern the same alternative."""
    require(len(flags) == 2 and len(quantiles) == 5, "cost")
    require(all(map(number, [*flags, action_logit])), "logits")
    bounds = [interval(triple, q) for triple, q in zip(quantiles, route["q_cost"], strict=True)]
    if previous is not None:
        bounds = [(min(a, c), max(b, d)) for (a, b), (c, d) in zip(bounds, previous, strict=True)]
    cpu, ram = bounds[3][0], bounds[4][0]
    optimal, uncertain = [
        sigmoid(z / t) for z, t in zip(flags, route["flag_temperature"], strict=True)
    ]
    allowed = (
        applicable is True
        and opaque is False
        and sigmoid(action_logit / route["action_temperature"]) >= route["action_tau"]
        and optimal < route["max_optimal"]
        and uncertain <= route["max_uncertain"]
        and min(cpu, ram) >= 0
        and (cpu >= math.log(2) or ram >= -math.log(0.7))
    )
    return allowed, bounds
