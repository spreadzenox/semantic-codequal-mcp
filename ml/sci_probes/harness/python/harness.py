# SPDX-License-Identifier: MIT OR Apache-2.0
"""CPython behavioral probe harness (independently authored microprograms).

Reads a tab-separated case file (``id<TAB>op<TAB>arg...``) and prints one line
per case: ``id<TAB><outcome JSON>``. Every scalar leaf is a string: integers
are decimal, floats are 16 hex digits of their IEEE-754 bits, strings are the
hex of their UTF-8 bytes. No JSON number is ever emitted.
"""

import json
import math
import os
import struct
import sys

TRACE = []


class Unsupported(Exception):
    pass


def bits(x):
    if math.isnan(x):
        return "7ff8000000000000"
    return struct.pack(">d", x).hex()


def enc(v):
    if v is None:
        return ["none"]
    if isinstance(v, bool):
        return ["bool", "true" if v else "false"]
    if isinstance(v, int):
        return ["int", str(v)]
    if isinstance(v, float):
        return ["f64", bits(v)]
    if isinstance(v, str):
        return ["str", v.encode("utf-8", "surrogatepass").hex()]
    if isinstance(v, (list, tuple)):
        return ["list", *[enc(x) for x in v]]
    raise TypeError("unencodable " + type(v).__name__)


def parse_arg(tok):
    tag, _, body = tok.partition(":")
    if tag == "i":
        return int(body)
    if tag == "f":
        return struct.unpack(">d", bytes.fromhex(body))[0]
    if tag == "s":
        return bytes.fromhex(body).decode("utf-8")
    if tag == "b":
        return body == "1"
    if tag == "L":
        return [int(x) for x in body.split(",")] if body else []
    if tag == "F":
        return [struct.unpack(">d", bytes.fromhex(x))[0] for x in body.split(",")] if body else []
    if tag == "S":
        return [bytes.fromhex(x).decode("utf-8") for x in body.split(",")] if body else []
    raise ValueError("bad token " + tok)


def t(label):
    TRACE.append(label)


# ---------------------------------------------------------------- division
def op_quot(a, b):
    return a // b


def op_slash(a, b):
    return a / b


def op_rem(a, b):
    return a % b


def op_fdiv(x, y):
    return x / y


# ---------------------------------------------------------------- entiers
def op_add(a, b):
    return a + b


def op_mul(a, b):
    return a * b


def op_add32(a, b):
    return a + b


def op_neg(a):
    return -a


def op_parse(s):
    return int(s)


def op_shl(a, n):
    return a << n


def op_shr(a, n):
    return a >> n


# ---------------------------------------------------------------- flottants
def op_fadd(x, y):
    return x + y


def op_fmul(x, y):
    return x * y


def op_round(x):
    return round(x)


def op_ftoi(x):
    return int(x)


def op_fstr(x):
    return str(x)


# ---------------------------------------------------------------- egalite
def op_feq(x, y):
    return x == y


def op_self_eq(x):
    return x == x  # noqa: PLR0124


def op_eq_int_float(a, x):
    return a == x


def op_eq_str_int(s, a):
    return s == a


def op_eq_bool_int(b, a):
    return b == a


def op_big_eq(a, b):
    return a == b


def op_identity_fresh():
    a = [1]
    b = [1]
    return [a == b, a is b]


# ---------------------------------------------------------------- chaines
def op_len(s):
    return len(s)


def op_cp_count(s):
    return len(s)


def op_first_unit(s):
    return ord(s[0])


def op_upper(s):
    return s.upper()


def op_str_eq(a, b):
    return a == b


def op_str_lt(a, b):
    return a < b


def op_slice_prefix(s, n):
    return s[:n]


def op_str_plus_int(s, a):
    return s + a


# ---------------------------------------------------------------- nul_et_indefini
def op_missing_key():
    d = {"a": 1}
    return d["k"]


def op_missing_key_soft():
    d = {"a": 1}
    return d.get("k")


def op_null_eq():
    return None == None  # noqa: E711


def op_wrapped_null_is_null():
    x = None
    y = x
    return y is None


def op_null_plus_one():
    x = None
    return x + 1


def op_undefined_plus_one():
    raise Unsupported


def op_null_truthy():
    return bool(None)


def op_or_default(x):
    return x or 5


def op_absent_default():
    x = None
    return x if x is not None else 5


def op_unbound_read():
    def f():
        x = 1
        del x
        return x  # noqa: F821

    return f()


# ---------------------------------------------------------------- tri
def op_sort_ints(xs):
    return sorted(xs)


def op_sort_stable(keys):
    return sorted(range(len(keys)), key=lambda i: keys[i])


def op_sort_inplace(xs):
    a = list(xs)
    r = a.sort()
    return [r, a]


def op_sort_copy(xs):
    a = list(xs)
    b = sorted(a)
    return [b, a]


def op_sort_floats(xs):
    return sorted(xs)


def op_sort_strings(xs):
    return sorted(xs)


# ---------------------------------------------------------------- exceptions
def op_finally_on_error():
    try:
        t("body")
        raise ValueError("boom")
    finally:
        t("cleanup")


def op_cleanup_lifo():
    try:
        try:
            t("body")
        finally:
            t("c2")
    finally:
        t("c1")
    return 0


def op_finally_override():
    try:
        t("body")
        return 1
    finally:
        t("cleanup")
        return 2  # noqa: B012, SIM107


def op_index_oob(i):
    xs = [1, 2, 3]
    return xs[i]


def op_parse_error(s):
    return int(s)


def op_arg_order():
    def a():
        t("a")
        return 1

    def b():
        t("b")
        raise ValueError("b")

    def c():
        t("c")
        return 3

    def f(x, y, z):
        t("f")
        return x

    return f(a(), b(), c())


def op_error_in_cleanup():
    try:
        t("body")
        raise ValueError("first")
    finally:
        t("cleanup")
        raise KeyError("second")


def op_catch_resume():
    try:
        t("body")
        raise ValueError("boom")
    except ValueError:
        t("handler")
    return 1


# ---------------------------------------------------------------- alias
def op_assign_mutate():
    a = [1, 2, 3]
    b = a
    b[0] = 9
    return [a, b]


def op_slice_mutate():
    a = [1, 2, 3]
    b = a[0:2]
    b[0] = 9
    return [a, b]


def op_shallow_copy_nested():
    a = [[1], [2]]
    b = list(a)
    b[0][0] = 9
    return a


def op_append_alias():
    a = [0, 0, 0]
    b = a[:1] + [7]
    return [a, b]


def op_default_arg():
    def f(x=[]):  # noqa: B006
        x.append(1)
        return x

    f()
    return list(f())


def op_loop_closures():
    fs = [lambda: i for i in range(3)]  # noqa: B023
    return [f() for f in fs]


# ---------------------------------------------------------------- python loop-v3
def traced(name, fn):
    def wrapper(x):
        t(name + ":" + repr(x))
        return fn(x)

    return wrapper


def pair(left, right):
    """Run both closures on a fresh trace; return both full outcomes."""
    out = []
    for fn in (left, right):
        TRACE.clear()
        try:
            v = fn()
            out.append(["list", ["str", b"value".hex()], enc(v), enc(list(TRACE))])
        except Exception as e:  # noqa: BLE001
            name = type(e).__name__
            out.append(["list", ["str", b"exception".hex()], enc(name), enc(list(TRACE))])
    TRACE.clear()
    return out


class Raw:
    """Wrapper marking an already-encoded value."""

    def __init__(self, value):
        self.value = value


def lv3_iter_native(xs, mutate):
    def loop():
        seen = []
        data = list(xs)
        for x in data:
            t("visit:" + repr(x))
            seen.append(x)
            if mutate and len(data) < 6:
                data.append(x)
        return seen

    def spec():
        return [traced("visit", lambda x: x)(x) for x in list(xs)]

    return Raw(["list", *pair(loop, spec)])


def lv3_seq_map(xs, aliased):
    f = traced("f", lambda x: x * 2 + 1)

    def loop():
        acc = [] if not aliased else SHARED
        for x in xs:
            acc.append(f(x))
        return list(acc)

    def spec():
        return list(map(f, xs))

    SHARED.clear()
    SHARED.append(0)
    return Raw(["list", *pair(loop, spec)])


SHARED = []


def lv3_seq_filter(xs, transform_first):
    p = traced("p", lambda x: x % 2 == 0)
    f = traced("f", lambda x: x * 10)

    def loop():
        acc = []
        for x in xs:
            if transform_first:
                y = f(x)
                if p(x):
                    acc.append(y)
            elif p(x):
                acc.append(f(x))
        return acc

    def spec():
        return list(map(f, filter(p, xs)))

    return Raw(["list", *pair(loop, spec)])


def lv3_seq_fold_add(xs):
    f = traced("f", lambda x: x)

    def loop():
        a = 0
        for x in xs:
            a += f(x)
        return a

    def spec():
        return sum(map(f, xs), 0)

    return Raw(["list", *pair(loop, spec)])


def lv3_seq_any(xs, truthy_values):
    p = traced("p", (lambda x: x) if truthy_values else (lambda x: x > 2))

    def loop():
        for x in xs:  # noqa: SIM110 - the explicit loop is the probed idiom
            if p(x):
                return True
        return False

    def spec():
        return any(map(p, xs))

    return Raw(["list", *pair(loop, spec)])


def lv3_seq_all(xs, truthy_values):
    p = traced("p", (lambda x: x) if truthy_values else (lambda x: x > 0))

    def loop():
        for x in xs:  # noqa: SIM110 - the explicit loop is the probed idiom
            if not p(x):
                return False
        return True

    def spec():
        return all(map(p, xs))

    return Raw(["list", *pair(loop, spec)])


def lv3_builtin(name, xs, consume_twice):
    f = traced("f", lambda x: x + 1)
    p = traced("p", lambda x: x > 1)

    def loop():
        if name == "list":
            out = []
            for x in iter(xs):
                out.append(x)
            return out
        if name == "map":
            return [f(x) for x in xs]
        if name == "filter":
            return [x for x in xs if p(x)]
        if name == "sum":
            a = 0
            for x in xs:
                a += x
            return a
        if name == "any":
            return any(p(x) for x in xs)
        if name == "all":
            return all(p(x) for x in xs)
        raise AssertionError(name)

    def spec():
        builtin = {
            "list": lambda it: list(it),
            "map": lambda it: list(map(f, it)),
            "filter": lambda it: list(filter(p, it)),
            "sum": lambda it: sum(it),
            "any": lambda it: any(map(p, it)),
            "all": lambda it: all(map(p, it)),
        }[name]
        it = iter(xs)
        first = builtin(it)
        if consume_twice:
            return builtin(it)
        return first

    return Raw(["list", *pair(loop, spec)])


def lv3_callable_lambda(x, free):
    k = [1]

    def loop():
        g = (lambda y: y + k[0]) if free else (lambda y: y + 1)
        if free:
            k[0] = 100
        return g(x)

    def spec():
        return x + 1

    return Raw(["list", *pair(loop, spec)])


def lv3_callable_generator(xs, consume_twice):
    def loop():
        g = (traced("g", lambda y: y * 3)(x) for x in xs)
        first = sum(g)
        return sum(g) if consume_twice else first

    def spec():
        a = 0
        for x in xs:
            a += traced("g", lambda y: y * 3)(x)
        return a

    return Raw(["list", *pair(loop, spec)])


def lv3_rewrite_map_identity(xs):
    def loop():
        return list(map(lambda x: x, xs))

    def spec():
        return list(xs)

    return Raw(["list", *pair(loop, spec)])


def lv3_rewrite_truth(v):
    def loop():
        return [not not v, bool(v), bool(not not v), 1 if v else 0]  # noqa: SIM208

    def spec():
        return [bool(v), bool(v), bool(v), 1 if bool(v) else 0]

    return Raw(["list", *pair(loop, spec)])


def snapshot(v):
    return repr(v)


PURE_OPS = {
    "py.operator.+": lambda a, b: a + b,
    "py.operator.-": lambda a, b: a - b,
    "py.operator.*": lambda a, b: a * b,
    "py.operator.%": lambda a, b: a % b,
    "py.operator.//": lambda a, b: a // b,
    "py.operator.&": lambda a, b: a & b,
    "py.operator.|": lambda a, b: a | b,
    "py.operator.^": lambda a, b: a ^ b,
    "py.operator.~": lambda a: ~a,
    "py.operator.<<": lambda a, b: a << b,
    "py.operator.>>": lambda a, b: a >> b,
    "py.not_operator": lambda a: not a,
    "py.operator.<": lambda a, b: a < b,
    "py.operator.<=": lambda a, b: a <= b,
    "py.operator.>": lambda a, b: a > b,
    "py.operator.>=": lambda a, b: a >= b,
    "py.operator.==": lambda a, b: a == b,
    "py.operator.!=": lambda a, b: a != b,
    "py.call/builtins.abs": abs,
    "py.call/builtins.bool": bool,
    "py.call/builtins.chr": chr,
    "py.call/builtins.int": int,
    "py.call/builtins.len": len,
    "py.call/builtins.ord": ord,
    "py.call/builtins.str": str,
}


def lv3_op(opcode, *args):
    """Evaluate twice; report value, determinism and operand preservation."""
    fn = PURE_OPS[opcode]
    before = [snapshot(a) for a in args]
    results = []
    for _ in range(2):
        try:
            results.append(["value", enc(fn(*args))])
        except Exception as e:  # noqa: BLE001
            results.append(["exception", enc(type(e).__name__)])
    after = [snapshot(a) for a in args]
    first = results[0]
    kind = ["str", first[0].encode().hex()]
    return Raw(["list", kind, first[1], enc(results[0] == results[1]), enc(before == after)])


NORM_RULES = {
    "n3.egraph.add-comm": (lambda x, y, z: x + y, lambda x, y, z: y + x),
    "n3.egraph.add-assoc-right": (lambda x, y, z: (x + y) + z, lambda x, y, z: x + (y + z)),
    "n3.egraph.add-assoc-left": (lambda x, y, z: x + (y + z), lambda x, y, z: (x + y) + z),
    "n3.egraph.add-zero-right": (lambda x, y, z: x + 0, lambda x, y, z: x),
    "n3.egraph.add-zero-left": (lambda x, y, z: 0 + x, lambda x, y, z: x),
    "n3.egraph.sub-zero": (lambda x, y, z: x - 0, lambda x, y, z: x),
    "n3.egraph.mul-comm": (lambda x, y, z: x * y, lambda x, y, z: y * x),
    "n3.egraph.mul-assoc-right": (lambda x, y, z: (x * y) * z, lambda x, y, z: x * (y * z)),
    "n3.egraph.mul-assoc-left": (lambda x, y, z: x * (y * z), lambda x, y, z: (x * y) * z),
    "n3.egraph.mul-one-right": (lambda x, y, z: x * 1, lambda x, y, z: x),
    "n3.egraph.mul-one-left": (lambda x, y, z: 1 * x, lambda x, y, z: x),
    "n3.egraph.mul-zero-right": (lambda x, y, z: x * 0, lambda x, y, z: 0),
    "n3.egraph.mul-zero-left": (lambda x, y, z: 0 * x, lambda x, y, z: 0),
    "n3.egraph.not-not": (lambda x, y, z: not (not x), lambda x, y, z: x),  # noqa: SIM208
    "n3.egraph.demorgan-and": (
        lambda x, y, z: not (x and y),
        lambda x, y, z: (not x) or (not y),
    ),
    "n3.egraph.demorgan-and-rev": (
        lambda x, y, z: (not x) or (not y),
        lambda x, y, z: not (x and y),
    ),
    "n3.egraph.demorgan-or": (
        lambda x, y, z: not (x or y),
        lambda x, y, z: (not x) and (not y),
    ),
    "n3.egraph.demorgan-or-rev": (
        lambda x, y, z: (not x) and (not y),
        lambda x, y, z: not (x or y),
    ),
    "n3.egraph.and-comm": (lambda x, y, z: x and y, lambda x, y, z: y and x),
    "n3.egraph.and-assoc-right": (
        lambda x, y, z: (x and y) and z,
        lambda x, y, z: x and (y and z),
    ),
    "n3.egraph.and-assoc-left": (
        lambda x, y, z: x and (y and z),
        lambda x, y, z: (x and y) and z,
    ),
    "n3.egraph.or-comm": (lambda x, y, z: x or y, lambda x, y, z: y or x),
    "n3.egraph.or-assoc-right": (
        lambda x, y, z: (x or y) or z,
        lambda x, y, z: x or (y or z),
    ),
    "n3.egraph.or-assoc-left": (
        lambda x, y, z: x or (y or z),
        lambda x, y, z: (x or y) or z,
    ),
    "n3.egraph.and-true": (lambda x, y, z: x and True, lambda x, y, z: x),
    "n3.egraph.and-false": (lambda x, y, z: x and False, lambda x, y, z: False),
    "n3.egraph.or-false": (lambda x, y, z: x or False, lambda x, y, z: x),
    "n3.egraph.or-true": (lambda x, y, z: x or True, lambda x, y, z: True),
    "n3.egraph.eq-comm": (lambda x, y, z: x == y, lambda x, y, z: y == x),
    "n3.egraph.ne-comm": (lambda x, y, z: x != y, lambda x, y, z: y != x),
    "n3.egraph.eq-assoc-right": (
        lambda x, y, z: (x == y) == z,
        lambda x, y, z: x == (y == z),
    ),
    "n3.egraph.eq-assoc-left": (
        lambda x, y, z: x == (y == z),
        lambda x, y, z: (x == y) == z,
    ),
    "n3.egraph.ne-assoc-right": (
        lambda x, y, z: (x != y) != z,
        lambda x, y, z: x != (y != z),
    ),
    "n3.egraph.ne-assoc-left": (
        lambda x, y, z: x != (y != z),
        lambda x, y, z: (x != y) != z,
    ),
    "n3.egraph.ite-branch-inversion": (
        lambda x, y, z: y if not x else z,
        lambda x, y, z: z if x else y,
    ),
    "n3.egraph.ite-bool-and": (lambda x, y, z: y if x else x, lambda x, y, z: x and y),
    "n3.egraph.ite-bool-or": (lambda x, y, z: x if x else y, lambda x, y, z: x or y),
    "n3.egraph.ite-true": (lambda x, y, z: y if True else z, lambda x, y, z: y),
    "n3.egraph.ite-false": (lambda x, y, z: y if False else z, lambda x, y, z: z),
    "n4.egraph.distributivity-right": (
        lambda x, y, z: (x + y) * z,
        lambda x, y, z: x * z + y * z,
    ),
    "n4.egraph.distributivity-left": (
        lambda x, y, z: z * (x + y),
        lambda x, y, z: z * x + z * y,
    ),
    "n4.egraph.factorization-right": (
        lambda x, y, z: x * z + y * z,
        lambda x, y, z: (x + y) * z,
    ),
    "n4.egraph.factorization-left": (
        lambda x, y, z: z * x + z * y,
        lambda x, y, z: z * (x + y),
    ),
    "n4.egraph.factorization-mixed": (
        lambda x, y, z: x * z + z * y,
        lambda x, y, z: (x + y) * z,
    ),
    "n4.egraph.mul-two-right": (lambda x, y, z: x * 2, lambda x, y, z: x + x),
    "n4.egraph.mul-two-left": (lambda x, y, z: 2 * x, lambda x, y, z: x + x),
    "n4.egraph.add-self": (lambda x, y, z: x + x, lambda x, y, z: x * 2),
    "n4.egraph.sub-self": (lambda x, y, z: x - x, lambda x, y, z: 0),
    "n3.commute-integer-operands": (lambda x, y, z: [x + y, x * y], lambda x, y, z: [y + x, y * x]),
    "n3.discard-dead-primitive": (lambda x, y, z: (x // y, None)[1], lambda x, y, z: None),
}


def norm_fold(x, y):
    """Values the folder would replace by constants (exact ints and bools)."""
    return [x + y, x - y, x * y, not (x + y), bool(x * y)]


def norm_interval(lo1, hi1, lo2, hi2):
    """Observed extrema of +, -, * over every grid point of two intervals."""
    xs = sorted({lo1, hi1, *range(lo1, min(hi1, lo1 + 6) + 1)})
    ys = sorted({lo2, hi2, *range(lo2, min(hi2, lo2 + 6) + 1)})
    out = []
    for fn in (lambda a, b: a + b, lambda a, b: a - b, lambda a, b: a * b):
        values = [fn(a, b) for a in xs for b in ys]
        out.append([min(values), max(values)])
    return out


def norm_rule(rule, x, y, z):
    lhs, rhs = NORM_RULES[rule]
    return Raw(["list", *pair(lambda: lhs(x, y, z), lambda: rhs(x, y, z))])


OPS = {name[3:]: fn for name, fn in list(globals().items()) if name.startswith("op_")}
OPS.update(
    {
        "lv3_iter_native": lv3_iter_native,
        "lv3_seq_map": lv3_seq_map,
        "lv3_seq_filter": lv3_seq_filter,
        "lv3_seq_fold_add": lv3_seq_fold_add,
        "lv3_seq_any": lv3_seq_any,
        "lv3_seq_all": lv3_seq_all,
        "lv3_builtin": lv3_builtin,
        "lv3_callable_lambda": lv3_callable_lambda,
        "lv3_callable_generator": lv3_callable_generator,
        "lv3_rewrite_map_identity": lv3_rewrite_map_identity,
        "lv3_rewrite_truth": lv3_rewrite_truth,
        "lv3_op": lv3_op,
        "norm_rule": norm_rule,
        "norm_fold": norm_fold,
        "norm_interval": norm_interval,
    }
)


def run_case(op, args):
    TRACE.clear()
    try:
        value = OPS[op](*args)
        encoded = value.value if isinstance(value, Raw) else enc(value)
        out = {"kind": "value", "value": encoded}
    except Unsupported:
        out = {"kind": "unsupported"}
    except Exception as e:  # noqa: BLE001
        out = {"kind": "exception", "type": type(e).__name__}
    out["trace"] = list(TRACE)
    return out


def main():
    meta = {
        "runtime": "cpython-" + ".".join(str(p) for p in sys.version_info[:3]),
        "word_bits": str(struct.calcsize("P") * 8),
        "machine": os.uname().machine,
    }
    lines = ["#meta\t" + json.dumps(meta, sort_keys=True, separators=(",", ":"))]
    with open(sys.argv[1], encoding="ascii") as handle:
        for raw in handle:
            fields = raw.rstrip("\n").split("\t")
            if not fields[0]:
                continue
            case_id, op, *tokens = fields
            if op.startswith("lv3_op") or op == "norm_rule" or op == "lv3_builtin":
                args = [tokens[0], *[parse_arg(tok) for tok in tokens[1:]]]
            else:
                args = [parse_arg(tok) for tok in tokens]
            out = run_case(op, args)
            line = json.dumps(out, sort_keys=True, separators=(",", ":"), ensure_ascii=True)
            lines.append(case_id + "\t" + line)
    sys.stdout.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
