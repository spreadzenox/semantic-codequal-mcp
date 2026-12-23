# SPDX-License-Identifier: MIT OR Apache-2.0
"""Probe catalog: profiles, cases, law predicates and authorization tables."""

from __future__ import annotations

import itertools
import math
import tomllib
from collections.abc import Callable
from dataclasses import dataclass, field
from fractions import Fraction
from pathlib import Path
from typing import Any

from . import reference as ref
from .canonical import bits_f64, f64_bits, v_bool, v_f64, v_int, v_list, v_str

ROOT = Path(__file__).resolve().parent
CASES_DIR = ROOT / "cases"
HARNESS_DIR = ROOT / "harness"
IMAGES_LOCK = ROOT / "images.lock"

FAMILIES = (
    "division",
    "division_par_zero",
    "entiers",
    "flottants",
    "egalite",
    "chaines",
    "nul_et_indefini",
    "tri",
    "exceptions",
    "alias",
)
SPECIAL_FAMILIES = ("loop_v3", "norm")

# Obligations a case may be tagged with: each names the domain restriction the
# case violates. Conditional verdicts require proofs of these strings.
OBLIGATIONS = frozenset(
    {
        "abs-le-2^53",
        "ascii-only",
        "bmp-only",
        "distinct-sort-keys",
        "exact-quotient",
        "explicit-numeric-comparator",
        "finite",
        "fits-int64",
        "int32-range",
        "no-nan",
        "no-overflow",
        "no-signed-zero",
        "no-ties",
        "non-negative-index",
        "non-negative-operands",
        "nonzero-divisor",
        "same-static-type",
        "shift-lt-width",
        "truthy-present-value",
    }
)

# --------------------------------------------------------------------- loop-v3
# Exact copy of sci_norm::laws::loop_v3::core_requirements() followed by
# loop_v3::COMPARISONS, preserving key strings and obligation order.
_COMMON = ["iterable-unmutated", "single-pass", "exceptions-propagate", "no-suspension"]
PURE_OPCODES = (
    "py.operator.+",
    "py.operator.-",
    "py.operator.*",
    "py.operator.%",
    "py.operator.//",
    "py.operator.&",
    "py.operator.|",
    "py.operator.^",
    "py.operator.~",
    "py.operator.<<",
    "py.operator.>>",
    "py.not_operator",
)
COMPARISONS = (
    "py.operator.<",
    "py.operator.<=",
    "py.operator.>",
    "py.operator.>=",
    "py.operator.==",
    "py.operator.!=",
)
PURE_BUILTINS = ("abs", "bool", "chr", "int", "len", "ord", "str")
SEQUENCE_BUILTINS = ("all", "any", "filter", "list", "map", "sum")


def loop_v3_requirements() -> list[tuple[str, list[str]]]:
    p = "python/loop-v3/"
    rows = [
        (p + "iter/native", [*_COMMON, "loop-target-dead-after-exit"]),
        (
            p + "seq/map",
            [*_COMMON, "fresh-accumulator", "accumulator-unaliased", "one-insert-per-iteration"],
        ),
        (
            p + "seq/filter",
            [
                *_COMMON,
                "fresh-accumulator",
                "accumulator-unaliased",
                "one-insert-per-iteration",
                "test-before-transform",
            ],
        ),
        (
            p + "seq/fold-add",
            [
                *_COMMON,
                "accumulator-unaliased",
                "exact-int-domain",
                "same-start",
                "no-inplace-mutation",
                "no-overflow",
            ],
        ),
        (p + "seq/any", [*_COMMON, "bool-coercion", "short-circuit-step", "empty-false"]),
        (p + "seq/all", [*_COMMON, "bool-coercion", "short-circuit-step", "empty-true"]),
        (p + "callable/lambda", ["closed-callable", "pure-body"]),
        (
            p + "callable/generator-expression",
            ["closed-callable", "pure-body", "single-consumption"],
        ),
        (p + "rewrite/map-identity", []),
        (p + "rewrite/truth-double-negation", []),
    ]
    rows += [
        (p + "builtin/" + n, ["builtins-unshadowed", "single-consumption"])
        for n in SEQUENCE_BUILTINS
    ]
    rows += [(p + "op/" + o, []) for o in PURE_OPCODES]
    rows += [(p + "op/py.call/builtins." + n, []) for n in PURE_BUILTINS]
    rows += [(p + "op/" + o, []) for o in COMPARISONS]
    return rows


# --------------------------------------------------------------------- tokens
def parse_token(tok: str) -> tuple[Any, str]:
    """Catalog token -> (Python value for oracles, harness TSV token)."""
    tag, sep, body = tok.partition(":")
    if not sep:
        raise ValueError(f"bad token {tok!r}")
    if tag == "i":
        n = int(body)
        return n, f"i:{n}"
    if tag == "d":
        x = float(body)
        return x, f"f:{f64_bits(x) if not math.isnan(x) else '7ff8000000000000'}"
    if tag == "x":
        return bits_f64(body), f"f:{body}"
    if tag == "s":
        return body, "s:" + body.encode("utf-8").hex()
    if tag == "b":
        if body not in ("true", "false"):
            raise ValueError(tok)
        return body == "true", "b:" + ("1" if body == "true" else "0")
    if tag == "L":
        xs = [int(p) for p in body.split(",")] if body else []
        return xs, "L:" + ",".join(str(x) for x in xs)
    if tag == "D":
        fs = [float(p) for p in body.split(",")] if body else []
        return fs, "F:" + ",".join(f64_bits(x) for x in fs)
    if tag == "S":
        ss = body.split("|") if body else []
        return ss, "S:" + ",".join(s.encode("utf-8").hex() for s in ss)
    if tag == "o":
        if not body or any(c in body for c in "\t\n"):
            raise ValueError(tok)
        return body, body
    raise ValueError(f"bad token {tok!r}")


def expect_value(tok: str) -> dict[str, Any]:
    """Expected outcome for an ``expect`` token (``exc:Name`` or a value token)."""
    if tok.startswith("exc:"):
        return {"kind": "exception", "type": tok[4:]}
    value, _ = parse_token(tok)
    tag = tok.split(":", 1)[0]
    encoded = {
        "i": lambda: v_int(value),
        "d": lambda: v_f64(value),
        "x": lambda: v_f64(value),
        "s": lambda: v_str(value),
        "b": lambda: v_bool(value),
        "L": lambda: v_list(*[v_int(x) for x in value]),
    }[tag]()
    return {"kind": "value", "value": encoded}


# --------------------------------------------------------------------- cases
@dataclass(frozen=True)
class Case:
    family: str
    id: str
    op: str
    tokens: tuple[str, ...]
    tags: tuple[str, ...] = ()
    profiles: tuple[str, ...] = ()
    law: str | None = None
    expect: str | None = None

    @property
    def args(self) -> list[Any]:
        return [parse_token(t)[0] for t in self.tokens]

    @property
    def harness_tokens(self) -> list[str]:
        return [parse_token(t)[1] for t in self.tokens]

    def describe(self) -> str:
        shown = ",".join(self.tokens)
        return f"{self.id} {self.op}({shown})"


@dataclass
class Catalog:
    profiles: dict[str, dict[str, Any]]
    images: dict[str, dict[str, Any]]
    lock: dict[str, Any]
    cases: list[Case]
    domains: dict[str, str]
    special: dict[str, list[str]] = field(default_factory=dict)

    def by_family(self, family: str) -> list[Case]:
        return [c for c in self.cases if c.family == family]


def load_lock(path: Path = IMAGES_LOCK) -> dict[str, Any]:
    with open(path, "rb") as handle:
        lock = tomllib.load(handle)
    if lock.get("schema") != 1:
        raise ValueError("images.lock schema")
    for name, image in lock["images"].items():
        digest = image["digest"]
        if not (
            digest.startswith("sha256:")
            and len(digest) == 71
            and set(digest[7:]) <= set("0123456789abcdef")
        ):
            raise ValueError(f"image {name} is not pinned by digest")
    for name, profile in lock["profiles"].items():
        if profile["image"] not in lock["images"]:
            raise ValueError(f"profile {name} image")
        if profile["model"] not in ref.MODELS:
            raise ValueError(f"profile {name} model")
    return lock


def image_ref(image: dict[str, Any]) -> str:
    repo = image["ref"].rsplit(":", 1)[0]
    return f"{repo}@{image['digest']}"


def profile_flags(lock: dict[str, Any], name: str) -> list[str]:
    profile = lock["profiles"][name]
    image = lock["images"][profile["image"]]
    return [f"image={image_ref(image)}", f"arch={image['arch']}", *profile["flags"]]


def _norm_cases(
    data: dict[str, Any], profiles: tuple[str, ...]
) -> tuple[list[Case], dict[str, list[str]]]:
    groups = data["groups"]
    cases: list[Case] = []
    table: dict[str, list[str]] = {}
    for rule in data["rule"]:
        name = rule["rule"]
        level, _, rest = name.partition(".")
        key = f"python/norm/{level}/{rest}"
        obligations = list(rule["obligations"])
        table[key] = obligations
        for where in ("inside", "outside"):
            for group in rule[where]:
                for i, vector in enumerate(groups[group]):
                    cases.append(
                        Case(
                            family="norm",
                            id=f"norm/{name}/{group}-{i}",
                            op="norm_rule",
                            tokens=("o:" + name, *vector),
                            tags=tuple(obligations) if where == "outside" else (),
                            profiles=profiles,
                            law=key,
                        )
                    )
    for raw in data.get("case", []):
        key = raw["law"]
        table.setdefault(key, ["pure-exact-int"])
        cases.append(
            Case(
                family="norm",
                id=f"norm/{raw['id']}",
                op=raw["op"],
                tokens=tuple(raw["args"]),
                tags=tuple(raw.get("tags", ())),
                profiles=profiles,
                law=key,
            )
        )
    return cases, table


def load_catalog(cases_dir: Path = CASES_DIR, lock_path: Path = IMAGES_LOCK) -> Catalog:
    lock = load_lock(lock_path)
    all_profiles = tuple(sorted(lock["profiles"]))
    cases: list[Case] = []
    domains: dict[str, str] = {}
    special: dict[str, list[str]] = {}
    for path in sorted(cases_dir.glob("*.toml")):
        with open(path, "rb") as handle:
            data = tomllib.load(handle)
        family = data["family"]
        if family != path.stem or family not in FAMILIES + SPECIAL_FAMILIES:
            raise ValueError(f"{path.name}: family {family!r}")
        domains[family] = data["domain"]
        profiles = tuple(data.get("profiles", all_profiles))
        if family == "norm":
            extra, table = _norm_cases(data, profiles)
            cases += extra
            special.update(table)
            continue
        for raw in data["case"]:
            unknown = set(raw) - {"id", "op", "args", "tags", "law", "expect"}
            if unknown:
                raise ValueError(f"{path.name}: unknown fields {sorted(unknown)}")
            cases.append(
                Case(
                    family=family,
                    id=f"{family}/{raw['id']}",
                    op=raw["op"],
                    tokens=tuple(raw["args"]),
                    tags=tuple(raw.get("tags", ())),
                    profiles=profiles,
                    law=raw.get("law"),
                    expect=raw.get("expect"),
                )
            )
    special.update(dict(loop_v3_requirements()))
    ids = [c.id for c in cases]
    if len(ids) != len(set(ids)):
        raise ValueError("duplicate case ids")
    for case in cases:
        for token in case.tokens:
            parse_token(token)
        if case.family in FAMILIES and not set(case.tags) <= OBLIGATIONS:
            raise ValueError(f"{case.id}: unknown tags {sorted(set(case.tags) - OBLIGATIONS)}")
        if case.family in SPECIAL_FAMILIES and not set(case.tags) <= set(special.get(case.law, [])):
            raise ValueError(f"{case.id}: tags outside the formal obligations of {case.law}")
        if case.family in SPECIAL_FAMILIES and case.law not in special:
            raise ValueError(f"{case.id}: unknown law {case.law}")
    missing = set(FAMILIES) - {c.family for c in cases}
    if missing:
        raise ValueError(f"families without cases: {sorted(missing)}")
    return Catalog(
        profiles=lock["profiles"],
        images=lock["images"],
        lock=lock,
        cases=sorted(cases, key=lambda c: c.id),
        domains=domains,
        special=special,
    )


def pairs(profiles: list[str] | tuple[str, ...]) -> list[tuple[str, str]]:
    return list(itertools.combinations(sorted(profiles), 2))


def cross_key_name(a: str, b: str) -> str:
    lo, hi = sorted((a, b))
    return f"cross/{lo}-{hi}"


# --------------------------------------------------------------------- cross-language view
def cross_value(v: list[Any]) -> list[Any]:
    """Language-neutral view: exact integers and integral finite doubles coincide."""
    tag = v[0]
    if tag == "list":
        return ["list", *[cross_value(x) for x in v[1:]]]
    if tag == "int":
        return ["num", v[1]]
    if tag == "f64":
        x = bits_f64(v[1])
        if math.isfinite(x) and x == math.floor(x) and not ref.neg_zero(x):
            return ["num", str(int(x))]
    return v


def cross_outcome(o: dict[str, Any]) -> list[Any]:
    if o["kind"] == "value":
        return ["value", cross_value(o["value"]), o["trace"]]
    if o["kind"] == "unsupported":
        return ["unsupported"]
    return [o["kind"], o["trace"]]


# --------------------------------------------------------------------- law predicates
def numeric(o: dict[str, Any]) -> int | float | None:
    if o["kind"] != "value" or o["value"][0] not in ("int", "f64"):
        return None
    v = o["value"]
    return int(v[1]) if v[0] == "int" else bits_f64(v[1])


def numbers(v: list[Any]) -> list[int | float] | None:
    if v[0] != "list":
        return None
    out = []
    for item in v[1:]:
        if item[0] == "int":
            out.append(int(item[1]))
        elif item[0] == "f64":
            out.append(bits_f64(item[1]))
        else:
            return None
    return out


def abrupt(o: dict[str, Any]) -> bool:
    return o["kind"] in ("exception", "panic")


def eq_num(n: int | float | None, exact: int | Fraction) -> bool:
    if n is None or (isinstance(n, float) and not math.isfinite(n)):
        return False
    return Fraction(n) == exact


def floor_q(a: int, b: int) -> int:
    return a // b


Predicate = Callable[[Case, dict[str, Any]], bool | None]


@dataclass(frozen=True)
class Law:
    family: str
    name: str
    ops: tuple[str, ...]
    predicate: Predicate


def _value_bool(o: dict[str, Any]) -> bool | None:
    if o["kind"] == "value" and o["value"][0] == "bool":
        return o["value"][1] == "true"
    return None


def _fstr_roundtrip(c: Case, o: dict[str, Any]) -> bool | None:
    if o["kind"] != "value" or o["value"][0] != "str":
        return False
    text = bytes.fromhex(o["value"][1]).decode("utf-8", "replace")
    specials = {
        "NaN": math.nan,
        "nan": math.nan,
        "inf": math.inf,
        "Infinity": math.inf,
        "+Inf": math.inf,
        "-inf": -math.inf,
        "-Infinity": -math.inf,
        "-Inf": -math.inf,
    }
    try:
        back = specials[text] if text in specials else float(text)
    except ValueError:
        return False
    return f64_bits(back) == f64_bits(c.args[0])


def _sorted_floats(c: Case, o: dict[str, Any]) -> bool | None:
    if o["kind"] != "value":
        return False
    xs = numbers(o["value"])
    if xs is None or sorted(map(f64_bits, xs)) != sorted(map(f64_bits, c.args[0])):
        return False
    flags = [math.isnan(x) for x in xs]
    contiguous = flags == sorted(flags) or flags == sorted(flags, reverse=True)
    rest = [x for x in xs if not math.isnan(x)]
    return contiguous and rest == sorted(rest)


def _absent_marker(o: dict[str, Any]) -> bool:
    return abrupt(o) or (
        o["kind"] == "value" and o["value"][0] in ("none", "null", "undefined", "option-none")
    )


def _when(cond: Callable[[Case], bool], pred: Predicate) -> Predicate:
    return lambda c, o: pred(c, o) if cond(c) else None


def _supported(pred: Predicate) -> Predicate:
    return lambda c, o: None if o["kind"] == "unsupported" else pred(c, o)


LAWS: tuple[Law, ...] = tuple(
    Law(f, n, ops, _supported(p))
    for f, n, ops, p in [
        (
            "division",
            "floor-quotient",
            ("quot",),
            lambda c, o: eq_num(numeric(o), floor_q(*c.args)),
        ),
        (
            "division",
            "trunc-quotient",
            ("quot",),
            lambda c, o: eq_num(numeric(o), ref.trunc_div(*c.args)),
        ),
        (
            "division",
            "true-division",
            ("slash",),
            lambda c, o: (
                o["kind"] == "value" and o["value"] == v_f64(float(Fraction(c.args[0], c.args[1])))
            ),
        ),
        (
            "division",
            "remainder-floor",
            ("rem",),
            lambda c, o: eq_num(numeric(o), c.args[0] - c.args[1] * floor_q(*c.args)),
        ),
        (
            "division",
            "remainder-trunc",
            ("rem",),
            lambda c, o: eq_num(numeric(o), ref.trunc_rem(*c.args)),
        ),
        (
            "division_par_zero",
            "int-zero-abrupt",
            ("quot", "rem", "slash"),
            _when(lambda c: c.args[1] == 0, lambda c, o: abrupt(o)),
        ),
        (
            "division_par_zero",
            "float-zero-ieee",
            ("fdiv",),
            _when(
                lambda c: c.args[1] == 0,
                lambda c, o: o["kind"] == "value" and o["value"] == v_f64(ref.ieee_div(*c.args)),
            ),
        ),
        (
            "entiers",
            "exact-add",
            ("add", "add32"),
            lambda c, o: eq_num(numeric(o), c.args[0] + c.args[1]),
        ),
        ("entiers", "exact-mul", ("mul",), lambda c, o: eq_num(numeric(o), c.args[0] * c.args[1])),
        ("entiers", "exact-neg", ("neg",), lambda c, o: eq_num(numeric(o), -c.args[0])),
        (
            "entiers",
            "wrapping-int64",
            ("add", "mul", "neg"),
            lambda c, o: eq_num(
                numeric(o),
                ref.wrap(
                    {"add": lambda a, b: a + b, "mul": lambda a, b: a * b, "neg": lambda a: -a}[
                        c.op
                    ](*c.args),
                    64,
                ),
            ),
        ),
        (
            "entiers",
            "shift-arithmetic",
            ("shl", "shr"),
            lambda c, o: eq_num(
                numeric(o),
                c.args[0] * 2 ** c.args[1] if c.op == "shl" else c.args[0] >> c.args[1],
            ),
        ),
        ("entiers", "parse-exact", ("parse",), lambda c, o: eq_num(numeric(o), int(c.args[0]))),
        (
            "flottants",
            "ieee-add-mul",
            ("fadd", "fmul"),
            lambda c, o: (
                o["kind"] == "value"
                and o["value"]
                == v_f64(c.args[0] + c.args[1] if c.op == "fadd" else c.args[0] * c.args[1])
            ),
        ),
        (
            "flottants",
            "round-half-even",
            ("round",),
            lambda c, o: eq_num(numeric(o), ref.round_half_even(c.args[0])),
        ),
        (
            "flottants",
            "round-half-away",
            ("round",),
            lambda c, o: eq_num(numeric(o), Fraction(ref.round_half_away(c.args[0]))),
        ),
        (
            "flottants",
            "float-to-int-trunc",
            ("ftoi",),
            lambda c, o: math.isfinite(c.args[0]) and eq_num(numeric(o), math.trunc(c.args[0])),
        ),
        ("flottants", "shortest-roundtrip", ("fstr",), _fstr_roundtrip),
        (
            "egalite",
            "nan-unequal",
            ("feq", "self_eq"),
            _when(
                lambda c: any(isinstance(a, float) and math.isnan(a) for a in c.args),
                lambda c, o: _value_bool(o) is False,
            ),
        ),
        (
            "egalite",
            "signed-zero-equal",
            ("feq",),
            _when(lambda c: c.args[0] == 0 and c.args[1] == 0, lambda c, o: _value_bool(o) is True),
        ),
        ("egalite", "reflexive-equality", ("self_eq",), lambda c, o: _value_bool(o) is True),
        (
            "egalite",
            "no-implicit-coercion",
            ("eq_int_float", "eq_str_int", "eq_bool_int"),
            lambda c, o: _value_bool(o) is False,
        ),
        (
            "egalite",
            "exact-int-equality",
            ("big_eq",),
            lambda c, o: _value_bool(o) is (c.args[0] == c.args[1]),
        ),
        (
            "chaines",
            "length-code-points",
            ("len",),
            lambda c, o: eq_num(numeric(o), len(c.args[0])),
        ),
        (
            "chaines",
            "length-utf8-bytes",
            ("len",),
            lambda c, o: eq_num(numeric(o), len(c.args[0].encode("utf-8"))),
        ),
        (
            "chaines",
            "length-utf16-units",
            ("len",),
            lambda c, o: eq_num(numeric(o), len(ref.utf16_units(c.args[0]))),
        ),
        (
            "chaines",
            "code-point-order",
            ("str_lt",),
            lambda c, o: _value_bool(o) is (c.args[0] < c.args[1]),
        ),
        (
            "chaines",
            "no-implicit-normalization",
            ("str_eq",),
            lambda c, o: _value_bool(o) is (c.args[0] == c.args[1]),
        ),
        (
            "chaines",
            "full-case-mapping",
            ("upper",),
            lambda c, o: o["kind"] == "value" and o["value"] == v_str(c.args[0].upper()),
        ),
        (
            "nul_et_indefini",
            "missing-key-explicit",
            ("missing_key",),
            lambda c, o: _absent_marker(o),
        ),
        ("nul_et_indefini", "null-arith-abrupt", ("null_plus_one",), lambda c, o: abrupt(o)),
        (
            "nul_et_indefini",
            "wrapped-null-transparent",
            ("wrapped_null_is_null",),
            lambda c, o: _value_bool(o) is True,
        ),
        (
            "tri",
            "numeric-default-sort",
            ("sort_ints",),
            lambda c, o: o["kind"] == "value" and numbers(o["value"]) == sorted(c.args[0]),
        ),
        (
            "tri",
            "stable-sort",
            ("sort_stable",),
            lambda c, o: (
                o["kind"] == "value"
                and numbers(o["value"]) == sorted(range(len(c.args[0])), key=lambda i: c.args[0][i])
            ),
        ),
        (
            "tri",
            "copy-preserves-input",
            ("sort_copy",),
            lambda c, o: (
                o["kind"] == "value"
                and numbers(o["value"][2]) == list(c.args[0])
                and numbers(o["value"][1]) == sorted(c.args[0])
            ),
        ),
        ("tri", "nan-total-order", ("sort_floats",), _sorted_floats),
        (
            "exceptions",
            "cleanup-on-abrupt",
            ("finally_on_error", "error_in_cleanup"),
            lambda c, o: abrupt(o) and o["trace"][-1:] == ["cleanup"],
        ),
        (
            "exceptions",
            "cleanup-lifo",
            ("cleanup_lifo",),
            lambda c, o: o["trace"] == ["body", "c2", "c1"],
        ),
        (
            "exceptions",
            "left-to-right-arguments",
            ("arg_order",),
            lambda c, o: abrupt(o) and o["trace"] == ["a", "b"],
        ),
        (
            "exceptions",
            "out-of-bounds-abrupt",
            ("index_oob",),
            _when(lambda c: not 0 <= c.args[0] < 3, lambda c, o: abrupt(o)),
        ),
        (
            "exceptions",
            "parse-failure-signalled",
            ("parse_error",),
            _when(
                lambda c: not c.args[0].lstrip("-").isdigit(),
                lambda c, o: abrupt(o) or (o["kind"] == "value" and o["value"][0] == "err"),
            ),
        ),
        (
            "alias",
            "assignment-aliases",
            ("assign_mutate",),
            lambda c, o: o["kind"] == "value" and numbers(o["value"][1]) == [9, 2, 3],
        ),
        (
            "alias",
            "slice-copies",
            ("slice_mutate",),
            lambda c, o: o["kind"] == "value" and numbers(o["value"][1]) == [1, 2, 3],
        ),
        (
            "alias",
            "shallow-copy",
            ("shallow_copy_nested",),
            lambda c, o: o["kind"] == "value" and numbers(o["value"][1]) == [9],
        ),
        (
            "alias",
            "per-iteration-capture",
            ("loop_closures",),
            lambda c, o: o["kind"] == "value" and numbers(o["value"]) == [0, 1, 2],
        ),
    ]
)


# --------------------------------------------------------------------- special predicates
def special_predicate(case: Case, o: dict[str, Any]) -> bool:
    """Pass/fail of a python loop-v3 or norm probe (never ``None``)."""
    if o["kind"] != "value":
        return False
    v = o["value"]
    if case.op == "lv3_op":
        if v[0] != "list" or len(v) != 5:
            return False
        _, kind, result, deterministic, preserved = v
        if deterministic != v_bool(True) or preserved != v_bool(True):
            return False
        want = expect_value(case.expect or "")
        got_kind = bytes.fromhex(kind[1]).decode("ascii")
        if want["kind"] == "exception":
            return got_kind == "exception" and result == v_str(want["type"])
        return got_kind == "value" and result == want["value"]
    if case.op == "norm_fold":
        x, y = case.args
        if not all(isinstance(a, int) for a in (x, y)):
            return False
        return v == ref.fold_primitive(x, y)
    if case.op == "norm_interval":
        return v == ref.interval(*case.args)
    # paired forms: ["list", left_outcome, right_outcome]
    return v[0] == "list" and len(v) == 3 and v[1] == v[2]
