# SPDX-License-Identifier: MIT OR Apache-2.0
"""Independent reference oracles: documented semantics of each probe profile.

Each oracle is written from the public language specifications (Python
language/library reference, ECMA-262, the Go specification and package docs,
the Rust reference and std docs). Exact arithmetic uses Python integers and
``fractions.Fraction``; IEEE-754 binary64 results use explicit sign/zero
handling rather than the host's exception-raising float division. Behaviors a
specification leaves open are ``UNSPECIFIED``: any observation matches them,
but they never support a cross-language compatibility claim.

Models: ``py`` (CPython), ``js`` (ECMAScript, shared by JS and TS profiles),
``go``, ``rust-debug`` (overflow checks on) and ``rust-release`` (off).
"""

from __future__ import annotations

import math
from collections.abc import Callable
from fractions import Fraction
from typing import Any

from .canonical import v_bool, v_f64, v_int, v_list, v_str

MODELS = ("py", "js", "go", "rust-debug", "rust-release")
I64_MIN = -(2**63)
I64_MAX = 2**63 - 1
UNSPECIFIED: dict[str, Any] = {"kind": "unspecified"}


def value(v: list[Any], trace: tuple[str, ...] = ()) -> dict[str, Any]:
    return {"kind": "value", "trace": list(trace), "value": v}


def exception(name: str, trace: tuple[str, ...] = ()) -> dict[str, Any]:
    return {"kind": "exception", "trace": list(trace), "type": name}


def panic(prefix: str, trace: tuple[str, ...] = ()) -> dict[str, Any]:
    """A panic whose message starts with ``prefix``."""
    return {"kind": "panic", "message": prefix, "trace": list(trace)}


def unsupported() -> dict[str, Any]:
    return {"kind": "unsupported", "trace": []}


def matches(expected: dict[str, Any], observed: dict[str, Any] | None) -> bool:
    if observed is None:
        return False
    if expected["kind"] == "unspecified":
        return True
    if expected["kind"] != observed["kind"] or expected["trace"] != observed["trace"]:
        return False
    if expected["kind"] == "value":
        return expected["value"] == observed["value"]
    if expected["kind"] == "exception":
        return expected["type"] == observed["type"]
    if expected["kind"] == "panic":
        return observed["message"].startswith(expected["message"])
    return True


# ------------------------------------------------------------ integer helpers
def wrap(n: int, bits: int) -> int:
    n &= (1 << bits) - 1
    return n - (1 << bits) if n >> (bits - 1) else n


def trunc_div(a: int, b: int) -> int:
    q = abs(a) // abs(b)
    return q if (a >= 0) == (b > 0) else -q


def trunc_rem(a: int, b: int) -> int:
    return a - b * trunc_div(a, b)


def is_i64(n: int) -> bool:
    return I64_MIN <= n <= I64_MAX


# ------------------------------------------------------------ IEEE helpers
def neg_zero(x: float) -> bool:
    return x == 0 and math.copysign(1.0, x) < 0


def ieee_div(x: float, y: float) -> float:
    if y == 0:
        if x == 0 or math.isnan(x):
            return math.nan
        negative = (math.copysign(1.0, x) < 0) != (math.copysign(1.0, y) < 0)
        return -math.inf if negative else math.inf
    return x / y


def js_trunc(x: float) -> float:
    if math.isnan(x) or math.isinf(x):
        return x
    r = float(math.trunc(x))
    return -0.0 if r == 0 and math.copysign(1.0, x) < 0 else r


def js_rem(x: float, y: float) -> float:
    if math.isnan(x) or math.isnan(y) or math.isinf(x) or y == 0:
        return math.nan
    if math.isinf(y):
        return x
    return math.fmod(x, y)


def to_int32(x: float) -> int:
    if math.isnan(x) or math.isinf(x):
        return 0
    return wrap(math.trunc(x), 32)


def correctly_rounded(q: Fraction) -> float:
    return float(q)


def round_half_even(x: float) -> int:
    return round(Fraction(x))


def round_half_up(x: float) -> float:
    """ECMAScript Math.round: nearest integer, ties toward +infinity."""
    if math.isnan(x) or math.isinf(x) or x == 0:
        return x
    f = math.floor(x)
    r = f + 1 if Fraction(x) - f >= Fraction(1, 2) else f
    out = float(r)
    return -0.0 if out == 0 and x < 0 else out


def round_half_away(x: float) -> float:
    """Go math.Round and Rust f64::round: ties away from zero, keeps sign."""
    if math.isnan(x) or math.isinf(x) or x == 0:
        return x
    t = math.trunc(x)
    if abs(Fraction(x) - t) >= Fraction(1, 2):
        t += 1 if x > 0 else -1
    out = float(t)
    return math.copysign(0.0, x) if out == 0 else out


# ------------------------------------------------------------ float printing
def shortest_digits(x: float) -> tuple[str, int]:
    """Shortest round-trip digits ``d`` and point position ``n``: x = 0.d * 10**n."""
    text = repr(abs(x))
    mantissa, _, exponent = text.partition("e")
    whole, _, frac = mantissa.partition(".")
    digits = (whole + frac).lstrip("0")
    lead_zeros = len(whole + frac) - len((whole + frac).lstrip("0"))
    n = len(whole) - lead_zeros + (int(exponent) if exponent else 0)
    digits = digits.rstrip("0") or "0"
    return digits, n


def js_number_to_string(x: float) -> str:
    if math.isnan(x):
        return "NaN"
    if x == 0:
        return "0"
    if math.isinf(x):
        return "-Infinity" if x < 0 else "Infinity"
    sign = "-" if x < 0 else ""
    d, n = shortest_digits(x)
    k = len(d)
    if k <= n <= 21:
        body = d + "0" * (n - k)
    elif 0 < n <= 21:
        body = d[:n] + "." + d[n:]
    elif -6 < n <= 0:
        body = "0." + "0" * (-n) + d
    else:
        e = n - 1
        exp = ("+" if e >= 0 else "-") + str(abs(e))
        body = (d if k == 1 else d[0] + "." + d[1:]) + "e" + exp
    return sign + body


def go_sprint_float(x: float) -> str:
    """fmt %v for float64: strconv 'g', shortest digits, %e when exp < -4 or exp >= 6."""
    if math.isnan(x):
        return "NaN"
    if math.isinf(x):
        return "-Inf" if x < 0 else "+Inf"
    sign = "-" if math.copysign(1.0, x) < 0 else ""
    if x == 0:
        return sign + "0"
    d, n = shortest_digits(x)
    e = n - 1
    if e < -4 or e >= 6:
        mant = d if len(d) == 1 else d[0] + "." + d[1:]
        return f"{sign}{mant}e{'+' if e >= 0 else '-'}{abs(e):02d}"
    if n <= 0:
        return sign + "0." + "0" * (-n) + d
    if n >= len(d):
        return sign + d + "0" * (n - len(d))
    return sign + d[:n] + "." + d[n:]


def rust_display_float(x: float) -> str:
    if math.isnan(x):
        return "NaN"
    if math.isinf(x):
        return "-inf" if x < 0 else "inf"
    sign = "-" if math.copysign(1.0, x) < 0 else ""
    if x == 0:
        return sign + "0"
    d, n = shortest_digits(x)
    if n <= 0:
        return sign + "0." + "0" * (-n) + d
    if n >= len(d):
        return sign + d + "0" * (n - len(d))
    return sign + d[:n] + "." + d[n:]


# ------------------------------------------------------------ string helpers
def utf16_units(s: str) -> list[int]:
    raw = s.encode("utf-16-be")
    return [int.from_bytes(raw[i : i + 2], "big") for i in range(0, len(raw), 2)]


def simple_upper(s: str) -> str:
    """Per-code-point simple uppercase (no SpecialCasing expansions)."""
    out = []
    for ch in s:
        up = ch.upper()
        out.append(up if len(up) == 1 else ch)
    return "".join(out)


# ------------------------------------------------------------ number codecs
def num(model: str, n: int | float) -> list[str]:
    if model == "js":
        return v_f64(float(n))
    if isinstance(n, float):
        return v_f64(n)
    return v_int(n)


def ints(model: str, xs: list[int]) -> list[Any]:
    return v_list(*[num(model, x) for x in xs])


# ------------------------------------------------------------ oracles
def _division(model: str, op: str, a: int, b: int) -> dict[str, Any]:
    if model == "py":
        if b == 0:
            return exception("ZeroDivisionError")
        if op == "quot":
            return value(v_int(a // b))
        if op == "rem":
            return value(v_int(a % b))
        return value(v_f64(correctly_rounded(Fraction(a, b))))
    if model == "js":
        x, y = float(a), float(b)
        if op == "quot":
            return value(v_f64(js_trunc(ieee_div(x, y))))
        if op == "rem":
            return value(v_f64(js_rem(x, y)))
        return value(v_f64(ieee_div(x, y)))
    if b == 0:
        if model == "go":
            return panic("runtime error: integer divide by zero")
        if op == "rem":
            return panic("attempt to calculate the remainder with a divisor of zero")
        return panic("attempt to divide by zero")
    if a == I64_MIN and b == -1:
        if model == "go":
            return value(v_int(I64_MIN if op != "rem" else 0))
        if op == "rem":
            return panic("attempt to calculate the remainder with overflow")
        return panic("attempt to divide with overflow")
    if op == "rem":
        return value(v_int(trunc_rem(a, b)))
    return value(v_int(trunc_div(a, b)))


def _overflow(model: str, exact: int, bits: int, verb: str) -> dict[str, Any]:
    """Fixed-width result: Go wraps, Rust debug panics, Rust release wraps."""
    lo, hi = -(2 ** (bits - 1)), 2 ** (bits - 1) - 1
    if lo <= exact <= hi:
        return value(v_int(exact))
    if model == "rust-debug":
        return panic(f"attempt to {verb} with overflow")
    return value(v_int(wrap(exact, bits)))


def _entiers(model: str, op: str, args: list[Any]) -> dict[str, Any]:
    if op == "parse":
        s = args[0]
        if model == "py":
            try:
                return value(v_int(int(s)))
            except ValueError:
                return exception("ValueError")
        if model == "js":
            try:
                return value(v_f64(float(int(s))))
            except ValueError:
                return value(v_f64(math.nan))
        try:
            n = int(s)
        except ValueError:
            return value(["err", "syntax"])
        return value(v_int(n)) if is_i64(n) else value(["err", "range"])
    if op == "neg":
        (a,) = args
        if model == "py":
            return value(v_int(-a))
        if model == "js":
            return value(v_f64(-float(a)))
        return _overflow(model, -a, 64, "negate")
    a, b = args
    if op in ("add", "mul"):
        exact = a + b if op == "add" else a * b
        if model == "py":
            return value(v_int(exact))
        if model == "js":
            x = float(a) + float(b) if op == "add" else float(a) * float(b)
            return value(v_f64(x))
        return _overflow(model, exact, 64, "add" if op == "add" else "multiply")
    if op == "add32":
        if model == "py":
            return value(v_int(a + b))
        if model == "js":
            return value(v_f64(float(to_int32(float(a) + float(b)))))
        return _overflow(model, wrap(a, 32) + wrap(b, 32), 32, "add")
    if op == "shl":
        if model == "py":
            return value(v_int(a << b))
        if model == "js":
            return value(v_f64(float(wrap(to_int32(float(a)) << (b & 31), 32))))
        if model == "go":
            return value(v_int(0 if b >= 64 else wrap(a << b, 64)))
        if model == "rust-debug" and b >= 64:
            return panic("attempt to shift left with overflow")
        return value(v_int(wrap(a << (b & 63), 64)))
    if op == "shr":
        if model == "py":
            return value(v_int(a >> b))
        if model == "js":
            return value(v_f64(float(to_int32(float(a)) >> (b & 31))))
        if model == "go":
            return value(v_int(a >> min(b, 63)))
        if model == "rust-debug" and b >= 64:
            return panic("attempt to shift right with overflow")
        return value(v_int(a >> (b & 63)))
    raise KeyError(op)


def _flottants(model: str, op: str, args: list[Any]) -> dict[str, Any]:
    if op == "fdiv":
        x, y = args
        if model == "py" and y == 0:
            return exception("ZeroDivisionError")
        return value(v_f64(ieee_div(x, y)))
    if op == "fadd":
        return value(v_f64(args[0] + args[1]))
    if op == "fmul":
        return value(v_f64(args[0] * args[1]))
    (x,) = args
    if op == "round":
        if model == "py":
            if math.isnan(x):
                return exception("ValueError")
            if math.isinf(x):
                return exception("OverflowError")
            return value(v_int(round_half_even(x)))
        if model == "js":
            return value(v_f64(round_half_up(x)))
        return value(v_f64(round_half_away(x)))
    if op == "ftoi":
        finite = not (math.isnan(x) or math.isinf(x))
        if model == "py":
            if math.isnan(x):
                return exception("ValueError")
            if math.isinf(x):
                return exception("OverflowError")
            return value(v_int(math.trunc(x)))
        if model == "js":
            return value(v_f64(js_trunc(x)))
        if model == "go":
            if not finite or not is_i64(math.trunc(x)):
                return UNSPECIFIED  # spec: implementation-dependent value
            return value(v_int(math.trunc(x)))
        if math.isnan(x):
            return value(v_int(0))
        if math.isinf(x):
            return value(v_int(I64_MAX if x > 0 else I64_MIN))
        return value(v_int(min(max(math.trunc(x), I64_MIN), I64_MAX)))
    if op == "fstr":
        if model == "py":
            return value(v_str(repr(x)))
        if model == "js":
            return value(v_str(js_number_to_string(x)))
        if model == "go":
            return value(v_str(go_sprint_float(x)))
        return value(v_str(rust_display_float(x)))
    raise KeyError(op)


def _egalite(model: str, op: str, args: list[Any]) -> dict[str, Any]:
    static = model not in ("py", "js")
    if op == "feq":
        return value(v_bool(args[0] == args[1]))
    if op == "self_eq":
        return value(v_bool(not math.isnan(args[0])))
    if op == "big_eq":
        a, b = args
        return value(v_bool(float(a) == float(b) if model == "js" else a == b))
    if op == "identity_fresh":
        return value(v_list(v_bool(model != "js"), v_bool(False)))
    if static:
        return unsupported()
    if op == "eq_int_float":
        a, x = args
        exact = math.isfinite(x) and Fraction(x) == a
        return value(v_bool(exact if model == "py" else float(a) == x))
    if op == "eq_str_int":
        s, a = args
        if model == "py":
            return value(v_bool(False))
        text = s.strip()
        number = 0.0 if text == "" else float(int(text)) if text.lstrip("-").isdigit() else None
        return value(v_bool(number is not None and number == float(a)))
    if op == "eq_bool_int":
        b, a = args
        return value(v_bool(int(b) == a))
    raise KeyError(op)


def _chaines(model: str, op: str, args: list[Any]) -> dict[str, Any]:
    s = args[0]
    utf8 = s.encode("utf-8")
    if op == "len":
        n = {"py": len(s), "js": len(utf16_units(s))}.get(model, len(utf8))
        return value(num(model, n))
    if op == "cp_count":
        return value(num(model, len(s)))
    if op == "first_unit":
        n = {"py": ord(s[0]), "js": utf16_units(s)[0]}.get(model, utf8[0])
        return value(num(model, n))
    if op == "upper":
        return value(v_str(simple_upper(s) if model == "go" else s.upper()))
    if op == "str_eq":
        return value(v_bool(s == args[1]))
    if op == "str_lt":
        if model == "js":
            return value(v_bool(utf16_units(s) < utf16_units(args[1])))
        return value(v_bool(s < args[1]))
    if op == "slice_prefix":
        n = args[1]
        if model == "py":
            return value(v_str(s[:n]))
        if model == "js":
            units = utf16_units(s)[:n]
            raw = b"".join(u.to_bytes(2, "big") for u in units)
            return value(v_str(raw.decode("utf-16-be")))
        if model == "go":
            return value(v_str(utf8[:n]))
        try:
            utf8[:n].decode("utf-8")
        except UnicodeDecodeError:
            return panic(f"byte index {n} is not a char boundary")
        return value(v_str(utf8[:n]))
    if op == "str_plus_int":
        if model == "py":
            return exception("TypeError")
        if model == "js":
            return value(v_str(s + js_number_to_string(float(args[1]))))
        return unsupported()
    raise KeyError(op)


def _nul(model: str, op: str, args: list[Any]) -> dict[str, Any]:
    py, js, go = model == "py", model == "js", model == "go"
    rust = model.startswith("rust")
    if op == "missing_key":
        if py:
            return exception("KeyError")
        if js:
            return value(["undefined"])
        return value(v_int(0)) if go else value(["option-none"])
    if op == "missing_key_soft":
        if py:
            return value(["none"])
        if js:
            return value(["undefined"])
        return value(v_list(v_int(0), v_bool(False))) if go else value(["option-none"])
    if op == "null_eq":
        return value(v_bool(True))
    if op == "wrapped_null_is_null":
        return value(v_bool(py or js))
    if op == "null_plus_one":
        if py:
            return exception("TypeError")
        if js:
            return value(v_f64(1.0))
        if go:
            return panic("runtime error: invalid memory address or nil pointer dereference")
        return panic("called `Option::unwrap()` on a `None` value")
    if op == "undefined_plus_one":
        return value(v_f64(math.nan)) if js else unsupported()
    if op == "null_truthy":
        return value(v_bool(False)) if (py or js) else unsupported()
    if op == "or_default":
        if not (py or js):
            return unsupported()
        x = args[0]
        return value(num(model, x or 5))
    if op == "absent_default":
        return value(num(model, 5)) if (py or js or rust) else unsupported()
    if op == "unbound_read":
        if py:
            return exception("UnboundLocalError")
        if js:
            return exception("ReferenceError")
        return unsupported()
    raise KeyError(op)


def _js_sort_key(x: int) -> list[int]:
    return utf16_units(js_number_to_string(float(x)))


def _tri(model: str, op: str, args: list[Any]) -> dict[str, Any]:
    xs = args[0]
    if op == "sort_ints":
        out = sorted(xs, key=_js_sort_key) if model == "js" else sorted(xs)
        return value(ints(model, out))
    if op == "sort_stable":
        order = sorted(range(len(xs)), key=lambda i: xs[i])
        if model == "go" and len(set(xs)) != len(xs):
            return UNSPECIFIED  # sort.Slice: "The sort is not guaranteed to be stable."
        return value(ints(model, order))
    if op == "sort_inplace":
        first = {"py": ["none"], "js": ["receiver"]}.get(model, ["unit"])
        return value(v_list(first, ints(model, sorted(xs))))
    if op == "sort_copy":
        return value(v_list(ints(model, sorted(xs)), ints(model, xs)))
    if op == "sort_floats":
        nans = [x for x in xs if math.isnan(x)]
        rest = sorted(x for x in xs if not math.isnan(x))
        if nans and model in ("py", "js"):
            return UNSPECIFIED  # inconsistent comparator: implementation-defined order
        ordered = nans + rest if model == "go" else rest + nans
        return value(v_list(*[v_f64(x) for x in ordered]))
    if op == "sort_strings":
        key = utf16_units if model == "js" else None
        return value(v_list(*[v_str(s) for s in sorted(xs, key=key)]))
    raise KeyError(op)


def _exceptions(model: str, op: str, args: list[Any]) -> dict[str, Any]:
    py, js, go = model == "py", model == "js", model == "go"

    def abrupt(py_type: str, js_type: str, message: str, trace: tuple[str, ...]):
        if py:
            return exception(py_type, trace)
        if js:
            return exception(js_type, trace)
        return panic(message, trace)

    if op == "finally_on_error":
        return abrupt("ValueError", "Error", "boom", ("body", "cleanup"))
    if op == "cleanup_lifo":
        return value(num(model, 0), ("body", "c2", "c1"))
    if op == "finally_override":
        return (
            unsupported() if model.startswith("rust") else value(num(model, 2), ("body", "cleanup"))
        )
    if op == "index_oob":
        i = args[0]
        data = [1, 2, 3]
        if py:
            return value(v_int(data[i])) if -3 <= i < 3 else exception("IndexError")
        if js:
            return value(v_f64(float(data[i]))) if 0 <= i < 3 else value(["undefined"])
        if 0 <= i < 3:
            return value(v_int(data[i]))
        if go:
            tail = " with length 3" if i >= 0 else ""
            return panic(f"runtime error: index out of range [{i}]{tail}")
        return panic(f"index out of bounds: the len is 3 but the index is {i % 2**64}")
    if op == "parse_error":
        s = args[0]
        if s.lstrip("-").isdigit():
            return value(num(model, int(s)))
        if py:
            return exception("ValueError")
        return value(v_f64(math.nan)) if js else value(["err", "syntax"])
    if op == "arg_order":
        return abrupt("ValueError", "Error", "b", ("a", "b"))
    if op == "error_in_cleanup":
        if model.startswith("rust"):
            return unsupported()  # a panic while unwinding aborts the process
        return abrupt("KeyError", "TypeError", "second", ("body", "cleanup"))
    if op == "catch_resume":
        return value(num(model, 1), ("body", "handler"))
    raise KeyError(op)


def _alias(model: str, op: str, args: list[Any]) -> dict[str, Any]:
    py, js, go = model == "py", model == "js", model == "go"
    rust = model.startswith("rust")

    def rows(*lists: list[int]) -> list[Any]:
        return v_list(*[ints(model, xs) for xs in lists])

    if op == "assign_mutate":
        return value(rows([9, 2, 3], [9, 2, 3]))
    if op == "slice_mutate":
        return value(rows([1, 2, 3] if (py or js) else [9, 2, 3], [9, 2]))
    if op == "shallow_copy_nested":
        return value(rows([1] if rust else [9], [2]))
    if op == "append_alias":
        return value(rows([0, 7, 0] if go else [0, 0, 0], [0, 7]))
    if op == "default_arg":
        if py:
            return value(ints(model, [1, 1]))
        return value(ints(model, [1])) if js else unsupported()
    if op == "loop_closures":
        return value(ints(model, [2, 2, 2] if py else [0, 1, 2]))
    raise KeyError(op)


FAMILY_ORACLES: dict[str, Callable[[str, str, list[Any]], dict[str, Any]]] = {
    "division": lambda m, op, a: _division(m, op, a[0], a[1]),
    "division_par_zero": lambda m, op, a: (
        _flottants(m, op, a) if op == "fdiv" else _division(m, op, a[0], a[1])
    ),
    "entiers": _entiers,
    "flottants": _flottants,
    "egalite": _egalite,
    "chaines": _chaines,
    "nul_et_indefini": _nul,
    "tri": _tri,
    "exceptions": _exceptions,
    "alias": _alias,
}


def expected(family: str, model: str, op: str, args: list[Any]) -> dict[str, Any]:
    if model not in MODELS:
        raise KeyError(model)
    return FAMILY_ORACLES[family](model, op, args)


# ------------------------------------------------------------ norm oracles
def fold_primitive(x: int, y: int) -> list[Any]:
    """Exact-integer oracle for ``norm_fold`` (CPython bool results)."""
    return v_list(v_int(x + y), v_int(x - y), v_int(x * y), v_bool(x + y == 0), v_bool(x * y != 0))


def interval(lo1: int, hi1: int, lo2: int, hi2: int) -> list[Any]:
    """rewrite.rs interval arithmetic for +, - and *."""
    corners = [lo1 * lo2, lo1 * hi2, hi1 * lo2, hi1 * hi2]
    bounds = [(lo1 + lo2, hi1 + hi2), (lo1 - hi2, hi1 - lo2), (min(corners), max(corners))]
    return v_list(*[v_list(v_int(a), v_int(b)) for a, b in bounds])
