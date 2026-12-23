"""Template families for cross-language negatives and positives.

Every template renders a minimal standalone function named ``f`` in each of
the five languages.  Negative rows pair policy A with policy B; the policies
are designed so their observable outcomes differ for the witness inputs for
every ordered language pair (including JS/TS pairs, which share runtime
semantics but use different idioms).  Positive rows pair two semantically
equivalent implementations and are checked on several inputs.

The Go templates are not executed here (no Go toolchain on the host); their
outcomes come from an explicit Go-semantics reference oracle in this module.
Every Python, JavaScript and TypeScript side is executed for real in the
pinned Docker images and every Rust side is compiled and executed with the
host rustc.
"""
from __future__ import annotations

import json
import math
import struct

LANGS = ("python", "typescript", "javascript", "go", "rust")

NEG_FAMILIES = (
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
    "off_by_one",
    "short_circuit",
    "mutation_order",
    "loop_exit",
    "boundary",
    "precedence",
)

PROBE_FAMILIES = NEG_FAMILIES[:10]
STRUCTURAL_FAMILIES = NEG_FAMILIES[10:]

DIVERGENCE_REASONS = {
    "division": "floor versus truncating division on a negative odd dividend",
    "division_par_zero": "guarded zero-divisor return versus native zero-division error/Infinity/panic",
    "entiers": "exact 64-bit multiplication versus binary64-rounded multiplication above 2^53",
    "flottants": "round-half-to-even versus round-half-away-from-zero on a .5 tie",
    "egalite": "numeric parsing/coercion comparison versus string identity comparison",
    "chaines": "Unicode scalar count versus UTF-8 bytes or UTF-16 code units",
    "nul_et_indefini": "explicit zero default versus null/undefined/None/nil propagation",
    "tri": "ascending versus descending numeric ordering after filtering",
    "exceptions": "guarded return versus raised/thrown/panicked error",
    "alias": "copied mutation versus shared-alias mutation",
    "off_by_one": "exclusive versus inclusive loop bound",
    "short_circuit": "short-circuit boolean OR versus eager non-short-circuit evaluation",
    "mutation_order": "snapshot filtering versus in-place removal with index increment",
    "loop_exit": "early break versus continue/full-scan accumulation",
    "boundary": "inclusive >= versus strict > threshold comparison",
    "precedence": "(x + k) * 2 versus x + k * 2 operator precedence",
}

POS_FAMILIES = (
    "int_add_comm",
    "int_distribute",
    "abs_diff_branch",
    "loop_sum",
    "filter_keep",
    "count_greater",
    "bool_le_equiv",
    "positive_div_floor",
)

NEG_T_COUNT = 625
POS_T_COUNT = 15
PER_DIRECTED_PAIR = len(NEG_FAMILIES) * NEG_T_COUNT  # 10,000
POS_PER_DIRECTED_PAIR = len(POS_FAMILIES) * POS_T_COUNT  # 120


def neg_k(family: str, t: int) -> int:
    if family == "entiers":
        return (1 << 53) + 1 + 2 * t
    if family == "flottants":
        return 2 * t + 2
    if family == "chaines":
        return t + 1
    if family == "division":
        return 2 * t + 3
    return 100 + t


def pos_k(family: str, t: int) -> int:
    return 10 + t


# ---------------------------------------------------------------------------
# Canonical outcome encoding shared by all execution harnesses
# ---------------------------------------------------------------------------

def enc_num_int(v: int) -> str:
    return f"num:{int(v)}"


def enc_num_float(v: float) -> str:
    if math.isnan(v):
        return "nan"
    if math.isinf(v):
        return "inf" if v > 0 else "-inf"
    if v == 0.0:
        if math.copysign(1.0, v) < 0:
            return "num:-0"
        return "num:0"
    if float(v).is_integer() and abs(v) < 2 ** 53:
        return f"num:{int(v)}"
    return f"num:{repr(float(v))}"


def enc_list(vals) -> str:
    return "arr:[" + ",".join(encode_python_value(v) for v in vals) + "]"


def encode_python_value(v) -> str:
    if v is None:
        return "null"
    if isinstance(v, bool):
        return "bool:true" if v else "bool:false"
    if isinstance(v, int):
        return enc_num_int(v)
    if isinstance(v, float):
        return enc_num_float(v)
    if isinstance(v, str):
        return "str:" + v
    if isinstance(v, (list, tuple)):
        return enc_list(v)
    if isinstance(v, dict):
        return "obj:{" + ",".join(f"{k}:{encode_python_value(v[k])}" for k in sorted(v)) + "}"
    return "other:" + repr(v)


# ---------------------------------------------------------------------------
# Negative templates: sources, witness inputs, expected outcomes
# ---------------------------------------------------------------------------

def neg_inputs(family: str, t: int) -> list[list]:
    k = neg_k(family, t)
    if family == "division":
        return [[0]]
    if family == "division_par_zero":
        return [[0]]
    if family == "entiers":
        return [[0]]
    if family == "flottants":
        return [[2.5]]
    if family == "egalite":
        return [["00" + str(k)]]
    if family == "chaines":
        return [["é😀"]]
    if family == "nul_et_indefini":
        return [[-1]]
    if family == "tri":
        return [[[5, 1, 3, 2]]]
    if family == "exceptions":
        return [[-k]]
    if family == "alias":
        return [[[1, 2]]]
    if family == "off_by_one":
        return [[1]]
    if family == "short_circuit":
        return [[0]]
    if family == "mutation_order":
        return [[[1, k, k, 2]]]
    if family == "loop_exit":
        return [[[2, k + 3, 4]]]
    if family == "boundary":
        return [[k]]
    if family == "precedence":
        return [[1]]
    raise KeyError(family)


def neg_source(lang: str, family: str, policy: str, t: int) -> str:
    k = neg_k(family, t)
    A = policy == "A"
    if lang == "python":
        return _neg_python(family, A, k, t)
    if lang == "javascript":
        return _neg_js(family, A, k, t, ts=False)
    if lang == "typescript":
        return _neg_js(family, A, k, t, ts=True)
    if lang == "go":
        return _neg_go(family, A, k, t)
    if lang == "rust":
        return _neg_rust(family, A, k, t)
    raise KeyError(lang)


def _neg_python(family, A, k, t):
    if family == "division":
        body = (
            f"    a = -(x + {k})\n"
            + ("    return a // 2\n" if A else "    return a // 2 if a >= 0 else -((-a) // 2)\n")
        )
        return "def f(x):\n" + body
    if family == "division_par_zero":
        if A:
            body = f"    a = x + {k}\n    b = x\n    if b == 0:\n        return 0\n    return a // b\n"
        else:
            body = f"    a = x + {k}\n    b = x\n    return a // b\n"
        return "def f(x):\n" + body
    if family == "entiers":
        if A:
            body = (
                f"    v = ((x + {k}) * 3 + 2**63) % 2**64 - 2**63\n"
                "    return v\n"
            )
        else:
            body = f"    return int(float(x + {k}) * 3.0)\n"
        return "def f(x):\n" + body
    if family == "flottants":
        if A:
            body = (
                f"    v = x + {k}\n"
                "    lo = int(v)\n"
                "    d = v - lo\n"
                "    if d < 0.5:\n"
                "        return lo\n"
                "    if d > 0.5:\n"
                "        return lo + 1\n"
                "    return lo if lo % 2 == 0 else lo + 1\n"
            )
        else:
            body = f"    v = x + {k}\n    return int(v + 0.5)\n"
        return "def f(x):\n" + body
    if family == "egalite":
        s = json.dumps(str(k))
        if A:
            body = (
                f"    try:\n"
                f"        n = int(x)\n"
                f"    except Exception:\n"
                f"        n = -1\n"
                f"    return 1 if n == {k} else 0\n"
            )
        else:
            body = f"    s = {s}\n    return 1 if x == s else 0\n"
        return "def f(x):\n" + body
    if family == "chaines":
        if A:
            body = f"    s = x + 'a' * {k}\n    return len(s)\n"
        else:
            body = f"    s = x + 'a' * {k}\n    return len(s.encode('utf-8'))\n"
        return "def f(x):\n" + body
    if family == "nul_et_indefini":
        if A:
            body = f"    if x == {k}:\n        return {k} * 2\n    return 0\n"
        else:
            body = f"    if x == {k}:\n        return {k} * 2\n    return None\n"
        return "def f(x):\n" + body
    if family == "tri":
        if A:
            body = (
                f"    out = []\n"
                f"    for v in x:\n"
                f"        if v != {k}:\n"
                f"            out.append(v)\n"
                f"    out.sort()\n"
                f"    return out\n"
            )
        else:
            body = (
                f"    out = []\n"
                f"    for v in x:\n"
                f"        if v != {k}:\n"
                f"            out.append(v)\n"
                f"    out.sort(reverse=True)\n"
                f"    return out\n"
            )
        return "def f(x):\n" + body
    if family == "exceptions":
        if A:
            body = f"    if x < 0:\n        return 0\n    return x + {k}\n"
        else:
            body = f"    if x < 0:\n        raise ValueError('neg')\n    return x + {k}\n"
        return "def f(x):\n" + body
    if family == "alias":
        if A:
            body = f"    y = list(x)\n    y[0] = y[0] + {k}\n    return x\n"
        else:
            body = f"    y = x\n    y[0] = y[0] + {k}\n    return x\n"
        return "def f(x):\n" + body
    if family == "off_by_one":
        if A:
            body = f"    acc = 0\n    for i in range(0, x + {k}):\n        acc += i\n    return acc\n"
        else:
            body = f"    acc = 0\n    for i in range(0, x + {k} + 1):\n        acc += i\n    return acc\n"
        return "def f(x):\n" + body
    if family == "short_circuit":
        if A:
            body = f"    if x == 0 or ({k} % x) == 0:\n        return 1\n    return 0\n"
        else:
            body = f"    return 1 if ((x == 0) & (({k} % x) == 0)) else 0\n"
        return "def f(x):\n" + body
    if family == "mutation_order":
        if A:
            body = (
                f"    out = []\n"
                f"    for v in x:\n"
                f"        if v != {k}:\n"
                f"            out.append(v)\n"
                f"    return out\n"
            )
        else:
            body = (
                f"    i = 0\n"
                f"    while i < len(x):\n"
                f"        if x[i] == {k}:\n"
                f"            x.pop(i)\n"
                f"        i += 1\n"
                f"    return x\n"
            )
        return "def f(x):\n" + body
    if family == "loop_exit":
        if A:
            body = f"    acc = 0\n    for v in x:\n        if v > {k}:\n            break\n        acc += v\n    return acc\n"
        else:
            body = f"    acc = 0\n    for v in x:\n        if v > {k}:\n            continue\n        acc += v\n    return acc\n"
        return "def f(x):\n" + body
    if family == "boundary":
        body = f"    if x {'>=' if A else '>'} {k}:\n        return 1\n    return 0\n"
        return "def f(x):\n" + body
    if family == "precedence":
        body = f"    return (x + {k}) * 2\n" if A else f"    return x + {k} * 2\n"
        return "def f(x):\n" + body
    raise KeyError(family)


def _ts_sig(family, ts):
    if not ts:
        return "function f(x) {"
    sigs = {
        "division": "function f(x: number): number {",
        "division_par_zero": "function f(x: number): number {",
        "entiers": None,  # policy-dependent
        "flottants": "function f(x: number): number {",
        "egalite": "function f(x: string): number {",
        "chaines": "function f(x: string): number {",
        "nul_et_indefini": "function f(x: number): number | null {",
        "tri": "function f(x: number[]): number[] {",
        "exceptions": "function f(x: number): number {",
        "alias": "function f(x: number[]): number[] {",
        "off_by_one": "function f(x: number): number {",
        "short_circuit": "function f(x: number): number {",
        "mutation_order": "function f(x: number[]): number[] {",
        "loop_exit": "function f(x: number[]): number {",
        "boundary": "function f(x: number): number {",
        "precedence": "function f(x: number): number {",
    }
    return sigs[family]


def _neg_js(family, A, k, t, ts):
    if family == "entiers":
        if ts:
            ret = "bigint" if A else "number"
            sig = f"function f(x: number): {ret} {{"
        else:
            sig = "function f(x) {"
        if A:
            body = f"  const v = (BigInt(x) + {k}n) * 3n;\n  return BigInt.asIntN(64, v);\n"
        else:
            body = f"  return Math.trunc(Number(x + {k}) * 3.0);\n"
        return sig + "\n" + body + "}\n"
    sig = _ts_sig(family, ts)
    if family == "division":
        if A:
            body = f"  const a = -(x + {k});\n  return Math.floor(a / 2);\n"
        else:
            body = f"  const a = -(x + {k});\n  return Math.trunc(a / 2);\n"
    elif family == "division_par_zero":
        if A:
            body = f"  const a = x + {k};\n  const b = x;\n  if (b === 0) {{\n    return 0;\n  }}\n  return a / b;\n"
        else:
            body = f"  const a = x + {k};\n  const b = x;\n  return a / b;\n"
    elif family == "flottants":
        if A:
            body = (
                f"  const v = x + {k};\n"
                "  const lo = Math.floor(v);\n"
                "  const d = v - lo;\n"
                "  if (d < 0.5) return lo;\n"
                "  if (d > 0.5) return lo + 1;\n"
                "  return lo % 2 === 0 ? lo : lo + 1;\n"
            )
        else:
            body = f"  const v = x + {k};\n  return Math.floor(v + 0.5);\n"
    elif family == "egalite":
        s = json.dumps(str(k))
        if A:
            body = f"  const n = Number(x);\n  return n === {k} ? 1 : 0;\n"
        else:
            body = f"  const s = {s};\n  return x === s ? 1 : 0;\n"
    elif family == "chaines":
        if A:
            body = f"  const s = x + 'a'.repeat({k});\n  return [...s].length;\n"
        else:
            body = f"  const s = x + 'a'.repeat({k});\n  return s.length;\n"
    elif family == "nul_et_indefini":
        if A:
            body = f"  if (x === {k}) {{\n    return {k} * 2;\n  }}\n  return 0;\n"
        else:
            body = f"  if (x === {k}) {{\n    return {k} * 2;\n  }}\n  return null;\n"
    elif family == "tri":
        if A:
            body = (
                f"  const out = [];\n"
                f"  for (const v of x) {{\n"
                f"    if (v !== {k}) out.push(v);\n"
                f"  }}\n"
                f"  out.sort((a, b) => a - b);\n"
                f"  return out;\n"
            )
        else:
            body = (
                f"  const out = [];\n"
                f"  for (const v of x) {{\n"
                f"    if (v !== {k}) out.push(v);\n"
                f"  }}\n"
                f"  out.sort((a, b) => b - a);\n"
                f"  return out;\n"
            )
    elif family == "exceptions":
        if A:
            body = f"  if (x < 0) return 0;\n  return x + {k};\n"
        else:
            body = f"  if (x < 0) throw new Error('neg');\n  return x + {k};\n"
    elif family == "alias":
        if A:
            body = f"  const y = x.slice();\n  y[0] = y[0] + {k};\n  return x;\n"
        else:
            body = f"  const y = x;\n  y[0] = y[0] + {k};\n  return x;\n"
    elif family == "off_by_one":
        if A:
            body = f"  let acc = 0;\n  for (let i = 0; i < x + {k}; i++) acc += i;\n  return acc;\n"
        else:
            body = f"  let acc = 0;\n  for (let i = 0; i <= x + {k}; i++) acc += i;\n  return acc;\n"
    elif family == "short_circuit":
        if A:
            body = f"  if (x === 0 || ({k} % x) === 0) return 1;\n  return 0;\n"
        else:
            body = f"  const r = (x === 0) & (({k} % x) === 0);\n  return r ? 1 : 0;\n"
    elif family == "mutation_order":
        if A:
            body = (
                f"  const out = [];\n"
                f"  for (const v of x) {{\n"
                f"    if (v !== {k}) out.push(v);\n"
                f"  }}\n"
                f"  return out;\n"
            )
        else:
            body = (
                f"  let i = 0;\n"
                f"  while (i < x.length) {{\n"
                f"    if (x[i] === {k}) x.splice(i, 1);\n"
                f"    i++;\n"
                f"  }}\n"
                f"  return x;\n"
            )
    elif family == "loop_exit":
        if A:
            body = f"  let acc = 0;\n  for (const v of x) {{\n    if (v > {k}) break;\n    acc += v;\n  }}\n  return acc;\n"
        else:
            body = f"  let acc = 0;\n  for (const v of x) {{\n    if (v > {k}) continue;\n    acc += v;\n  }}\n  return acc;\n"
    elif family == "boundary":
        body = f"  if (x {">=" if A else ">"} {k}) return 1;\n  return 0;\n"
    elif family == "precedence":
        body = f"  return (x + {k}) * 2;\n" if A else f"  return x + {k} * 2;\n"
    else:
        raise KeyError(family)
    return sig + "\n" + body + "}\n"


def _neg_go(family, A, k, t):
    if family == "division":
        sig = "func f(x int64) int64 {"
        if A:
            body = (
                f"\ta := -(x + int64({k}))\n"
                "\tq := a / 2\n"
                "\tif a < 0 && a%2 != 0 {\n"
                "\t\tq--\n"
                "\t}\n"
                "\treturn q\n"
            )
        else:
            body = f"\ta := -(x + int64({k}))\n\treturn a / 2\n"
    elif family == "division_par_zero":
        sig = "func f(x int64) int64 {"
        if A:
            body = f"\ta := x + int64({k})\n\tb := x\n\tif b == 0 {{\n\t\treturn 0\n\t}}\n\treturn a / b\n"
        else:
            body = f"\ta := x + int64({k})\n\tb := x\n\treturn a / b\n"
    elif family == "entiers":
        sig = "func f(x int64) int64 {"
        if A:
            body = f"\treturn (x + int64({k})) * 3\n"
        else:
            body = f"\treturn int64(float64(x+int64({k})) * 3.0)\n"
    elif family == "flottants":
        sig = "func f(x float64) int64 {"
        if A:
            body = (
                f"\tv := x + float64({k})\n"
                "\tlo := int64(v)\n"
                "\td := v - float64(lo)\n"
                "\tif d < 0.5 {\n"
                "\t\treturn lo\n"
                "\t}\n"
                "\tif d > 0.5 {\n"
                "\t\treturn lo + 1\n"
                "\t}\n"
                "\tif lo%2 == 0 {\n"
                "\t\treturn lo\n"
                "\t}\n"
                "\treturn lo + 1\n"
            )
        else:
            body = f"\tv := x + float64({k})\n\treturn int64(v + 0.5)\n"
    elif family == "egalite":
        sig = "func f(x string) int {"
        if A:
            body = (
                "\tn := 0\n"
                "\tok := len(x) > 0\n"
                "\tfor i := 0; i < len(x); i++ {\n"
                "\t\tc := x[i]\n"
                "\t\tif c < '0' || c > '9' {\n"
                "\t\t\tok = false\n"
                "\t\t\tbreak\n"
                "\t\t}\n"
                "\t\tn = n*10 + int(c-'0')\n"
                "\t}\n"
                f"\tif ok && n == {k} {{\n\t\treturn 1\n\t}}\n\treturn 0\n"
            )
        else:
            s = json.dumps(str(k))
            body = f"\ts := {s}\n\tif x == s {{\n\t\treturn 1\n\t}}\n\treturn 0\n"
    elif family == "chaines":
        sig = "func f(x string) int {"
        if A:
            body = (
                f"\ts := x\n"
                f"\tfor i := 0; i < {k}; i++ {{\n\t\ts += \"a\"\n\t}}\n"
                "\tn := 0\n"
                "\tfor range s {\n\t\tn++\n\t}\n"
                "\treturn n\n"
            )
        else:
            body = (
                f"\ts := x\n"
                f"\tfor i := 0; i < {k}; i++ {{\n\t\ts += \"a\"\n\t}}\n"
                "\treturn len(s)\n"
            )
    elif family == "nul_et_indefini":
        sig = "func f(x int64) interface{} {"
        if A:
            body = f"\tif x == int64({k}) {{\n\t\treturn int64({k}) * 2\n\t}}\n\treturn int64(0)\n"
        else:
            body = f"\tif x == int64({k}) {{\n\t\treturn int64({k}) * 2\n\t}}\n\treturn nil\n"
    elif family == "tri":
        sig = "func f(x []int64) []int64 {"
        body = (
            "\tout := []int64{}\n"
            "\tfor _, v := range x {\n"
            f"\t\tif v != int64({k}) {{\n\t\t\tout = append(out, v)\n\t\t}}\n"
            "\t}\n"
            "\tfor i := 0; i < len(out); i++ {\n"
            "\t\tfor j := i + 1; j < len(out); j++ {\n"
            + (f"\t\t\tif out[j] < out[i] {{\n" if A else f"\t\t\tif out[j] > out[i] {{\n")
            + "\t\t\t\tout[i], out[j] = out[j], out[i]\n\t\t\t}\n"
            "\t\t}\n"
            "\t}\n"
            "\treturn out\n"
        )
    elif family == "exceptions":
        sig = "func f(x int64) int64 {"
        if A:
            body = f"\tif x < 0 {{\n\t\treturn 0\n\t}}\n\treturn x + int64({k})\n"
        else:
            body = f"\tif x < 0 {{\n\t\tpanic(\"neg\")\n\t}}\n\treturn x + int64({k})\n"
    elif family == "alias":
        sig = "func f(x []int64) []int64 {"
        if A:
            body = f"\ty := append([]int64{{}}, x...)\n\ty[0] = y[0] + int64({k})\n\treturn x\n"
        else:
            body = f"\ty := x\n\ty[0] = y[0] + int64({k})\n\treturn x\n"
    elif family == "off_by_one":
        sig = "func f(x int64) int64 {"
        if A:
            body = f"\tacc := int64(0)\n\tfor i := int64(0); i < x+int64({k}); i++ {{\n\t\tacc += i\n\t}}\n\treturn acc\n"
        else:
            body = f"\tacc := int64(0)\n\tfor i := int64(0); i <= x+int64({k}); i++ {{\n\t\tacc += i\n\t}}\n\treturn acc\n"
    elif family == "short_circuit":
        sig = "func f(x int64) int64 {"
        if A:
            body = f"\tif x == 0 || int64({k})%x == 0 {{\n\t\treturn 1\n\t}}\n\treturn 0\n"
        else:
            body = f"\tif (x == 0) == (int64({k})%x == 0) {{\n\t\treturn 1\n\t}}\n\treturn 0\n"
    elif family == "mutation_order":
        sig = "func f(x []int64) []int64 {"
        if A:
            body = (
                "\tout := []int64{}\n"
                "\tfor _, v := range x {\n"
                f"\t\tif v != int64({k}) {{\n\t\t\tout = append(out, v)\n\t\t}}\n"
                "\t}\n"
                "\treturn out\n"
            )
        else:
            body = (
                "\ty := x\n"
                "\ti := 0\n"
                "\tfor i < len(y) {\n"
                f"\t\tif y[i] == int64({k}) {{\n\t\t\ty = append(y[:i], y[i+1:]...)\n\t\t}}\n"
                "\t\ti++\n"
                "\t}\n"
                "\treturn y\n"
            )
    elif family == "loop_exit":
        sig = "func f(x []int64) int64 {"
        body = (
            "\tacc := int64(0)\n"
            "\tfor _, v := range x {\n"
            + (f"\t\tif v > int64({k}) {{\n\t\t\tbreak\n\t\t}}\n" if A
               else f"\t\tif v > int64({k}) {{\n\t\t\tcontinue\n\t\t}}\n")
            + "\t\tacc += v\n"
            "\t}\n"
            "\treturn acc\n"
        )
    elif family == "boundary":
        sig = "func f(x int64) int64 {"
        body = f"\tif x {'>=' if A else '>'} int64({k}) {{\n\t\treturn 1\n\t}}\n\treturn 0\n"
    elif family == "precedence":
        sig = "func f(x int64) int64 {"
        body = f"\treturn (x + int64({k})) * 2\n" if A else f"\treturn x + int64({k})*2\n"
    else:
        raise KeyError(family)
    return sig + "\n" + body + "}\n"


def _neg_rust(family, A, k, t):
    if family == "division":
        sig = "fn f(x: i64) -> i64 {"
        if A:
            body = f"    let a = -(x + {k});\n    a.div_euclid(2)\n"
        else:
            body = f"    let a = -(x + {k});\n    a / 2\n"
    elif family == "division_par_zero":
        sig = "fn f(x: i64) -> i64 {"
        if A:
            body = f"    let a = x + {k};\n    let b = x;\n    if b == 0 {{\n        return 0;\n    }}\n    a / b\n"
        else:
            body = f"    let a = x + {k};\n    let b = x;\n    a / b\n"
    elif family == "entiers":
        sig = "fn f(x: i64) -> i64 {"
        if A:
            body = f"    (x + {k}) * 3\n"
        else:
            body = f"    ((x + {k}) as f64 * 3.0) as i64\n"
    elif family == "flottants":
        sig = "fn f(x: f64) -> i64 {"
        if A:
            body = (
                f"    let v = x + {k}.0_f64;\n"
                "    let lo = v as i64;\n"
                "    let d = v - lo as f64;\n"
                "    if d < 0.5 {\n        return lo;\n    }\n"
                "    if d > 0.5 {\n        return lo + 1;\n    }\n"
                "    if lo % 2 == 0 {\n        lo\n    } else {\n        lo + 1\n    }\n"
            )
        else:
            body = f"    let v = x + {k}.0_f64;\n    (v + 0.5) as i64\n"
    elif family == "egalite":
        sig = "fn f(x: &str) -> i64 {"
        if A:
            body = f"    let n: i64 = x.parse::<i64>().unwrap_or(-1);\n    if n == {k} {{\n        1\n    }} else {{\n        0\n    }}\n"
        else:
            s = json.dumps(str(k))
            body = f"    let s = {s};\n    if x == s {{\n        1\n    }} else {{\n        0\n    }}\n"
    elif family == "chaines":
        sig = "fn f(x: &str) -> i64 {"
        if A:
            body = (
                "    let mut s = String::from(x);\n"
                f"    for _ in 0..{k} {{\n        s.push('a');\n    }}\n"
                "    s.chars().count() as i64\n"
            )
        else:
            body = (
                "    let mut s = String::from(x);\n"
                f"    for _ in 0..{k} {{\n        s.push('a');\n    }}\n"
                "    s.len() as i64\n"
            )
    elif family == "nul_et_indefini":
        sig = "fn f(x: i64) -> Option<i64> {"
        if A:
            body = f"    if x == {k} {{\n        Some({k} * 2)\n    }} else {{\n        Some(0)\n    }}\n"
        else:
            body = f"    if x == {k} {{\n        Some({k} * 2)\n    }} else {{\n        None\n    }}\n"
    elif family == "tri":
        sig = "fn f(x: Vec<i64>) -> Vec<i64> {"
        if A:
            body = (
                "    let mut out: Vec<i64> = Vec::new();\n"
                "    for &v in x.iter() {\n"
                f"        if v != {k} {{\n            out.push(v);\n        }}\n"
                "    }\n"
                "    out.sort();\n"
                "    out\n"
            )
        else:
            body = (
                "    let mut out: Vec<i64> = Vec::new();\n"
                "    for &v in x.iter() {\n"
                f"        if v != {k} {{\n            out.push(v);\n        }}\n"
                "    }\n"
                "    out.sort();\n"
                "    out.reverse();\n"
                "    out\n"
            )
    elif family == "exceptions":
        sig = "fn f(x: i64) -> i64 {"
        if A:
            body = f"    if x < 0 {{\n        return 0;\n    }}\n    x + {k}\n"
        else:
            body = f"    if x < 0 {{\n        panic!(\"neg\");\n    }}\n    x + {k}\n"
    elif family == "alias":
        sig = "fn f(x: Vec<i64>) -> Vec<i64> {"
        if A:
            body = f"    let mut y = x.clone();\n    y[0] += {k};\n    x\n"
        else:
            body = (
                "    let shared = std::rc::Rc::new(std::cell::RefCell::new(x));\n"
                "    let alias = shared.clone();\n"
                f"    alias.borrow_mut()[0] += {k};\n"
                "    let out = shared.borrow().clone();\n"
                "    out\n"
            )
    elif family == "off_by_one":
        sig = "fn f(x: i64) -> i64 {"
        if A:
            body = f"    let mut acc: i64 = 0;\n    for i in 0..(x + {k}) {{\n        acc += i;\n    }}\n    acc\n"
        else:
            body = f"    let mut acc: i64 = 0;\n    for i in 0..=(x + {k}) {{\n        acc += i;\n    }}\n    acc\n"
    elif family == "short_circuit":
        sig = "fn f(x: i64) -> i64 {"
        if A:
            body = f"    if x == 0 || ({k} % x) == 0 {{\n        1\n    }} else {{\n        0\n    }}\n"
        else:
            body = f"    if (x == 0) & (({k} % x) == 0) {{\n        1\n    }} else {{\n        0\n    }}\n"
    elif family == "mutation_order":
        sig = "fn f(x: Vec<i64>) -> Vec<i64> {"
        if A:
            body = (
                "    let mut out: Vec<i64> = Vec::new();\n"
                "    for &v in x.iter() {\n"
                f"        if v != {k} {{\n            out.push(v);\n        }}\n"
                "    }\n"
                "    out\n"
            )
        else:
            body = (
                "    let mut y = x;\n"
                "    let mut i: usize = 0;\n"
                "    while i < y.len() {\n"
                f"        if y[i] == {k} {{\n            y.remove(i);\n        }}\n"
                "        i += 1;\n"
                "    }\n"
                "    y\n"
            )
    elif family == "loop_exit":
        sig = "fn f(x: Vec<i64>) -> i64 {"
        body = (
            "    let mut acc: i64 = 0;\n"
            "    for &v in x.iter() {\n"
            f"        if v > {k} {{\n            {'break' if A else 'continue'};\n        }}\n"
            "        acc += v;\n"
            "    }\n"
            "    acc\n"
        )
    elif family == "boundary":
        sig = "fn f(x: i64) -> i64 {"
        body = f"    if x {'>=' if A else '>'} {k} {{\n        1\n    }} else {{\n        0\n    }}\n"
    elif family == "precedence":
        sig = "fn f(x: i64) -> i64 {"
        body = f"    (x + {k}) * 2\n" if A else f"    x + {k} * 2\n"
    else:
        raise KeyError(family)
    return sig + "\n" + body + "}\n"


# ---------------------------------------------------------------------------
# Positive templates
# ---------------------------------------------------------------------------

def pos_inputs(family: str, t: int) -> list[list]:
    k = pos_k(family, t)
    if family == "int_add_comm":
        return [[0], [3], [k + 7]]
    if family == "int_distribute":
        return [[0], [4], [k + 3]]
    if family == "abs_diff_branch":
        return [[0], [k], [k + 9]]
    if family == "loop_sum":
        return [[[1, 2, 3]], [[0, 5, 9]], [[]]]
    if family == "filter_keep":
        return [[[1, 2, 3, 4, 5, 6]], [[0, 3, 6, 9]], [[]]]
    if family == "count_greater":
        return [[[1, 2, 10]], [[k, k + 1, k + 2]], [[]]]
    if family == "bool_le_equiv":
        return [[0], [k], [k + 1]]
    if family == "positive_div_floor":
        return [[-5], [-2], [-1], [0], [1], [k], [k + 2]]
    raise KeyError(family)


def pos_source(lang: str, family: str, variant: str, t: int) -> str:
    k = pos_k(family, t)
    A = variant == "A"
    if lang == "python":
        return _pos_python(family, A, k)
    if lang == "javascript":
        return _pos_js(family, A, k, ts=False)
    if lang == "typescript":
        return _pos_js(family, A, k, ts=True)
    if lang == "go":
        return _pos_go(family, A, k)
    if lang == "rust":
        return _pos_rust(family, A, k)
    raise KeyError(lang)


def _pos_python(family, A, k):
    if family == "int_add_comm":
        return f"def f(x):\n    return {'x + ' + str(k) if A else str(k) + ' + x'}\n"
    if family == "int_distribute":
        return f"def f(x):\n    return {'(x + 1) * ' + str(k) if A else 'x * ' + str(k) + ' + ' + str(k)}\n"
    if family == "abs_diff_branch":
        if A:
            return f"def f(x):\n    if x >= {k}:\n        return x - {k}\n    return {k} - x\n"
        return f"def f(x):\n    if x < {k}:\n        return {k} - x\n    return x - {k}\n"
    if family == "loop_sum":
        if A:
            return f"def f(x):\n    acc = 0\n    for v in x:\n        acc += v * {k} + 1\n    return acc\n"
        return f"def f(x):\n    acc = 0\n    i = 0\n    while i < len(x):\n        acc += x[i] * {k} + 1\n        i += 1\n    return acc\n"
    if family == "filter_keep":
        if A:
            return f"def f(x):\n    out = []\n    for v in x:\n        if (v + {k}) % 3 == 0:\n            out.append(v)\n    return out\n"
        return f"def f(x):\n    out = []\n    i = 0\n    while i < len(x):\n        if (x[i] + {k}) % 3 == 0:\n            out.append(x[i])\n        i += 1\n    return out\n"
    if family == "count_greater":
        if A:
            return f"def f(x):\n    count = 0\n    for v in x:\n        if v > {k}:\n            count += 1\n    return count\n"
        return f"def f(x):\n    count = 0\n    i = 0\n    while i < len(x):\n        if x[i] > {k}:\n            count += 1\n        i += 1\n    return count\n"
    if family == "bool_le_equiv":
        if A:
            return f"def f(x):\n    if x <= {k}:\n        return 1\n    return 0\n"
        return f"def f(x):\n    if not (x > {k}):\n        return 1\n    return 0\n"
    if family == "positive_div_floor":
        if A:
            return (f"def f(x):\n    if x < 0:\n        return 0\n"
                    f"    return (x + {k}) // 3\n")
        return (f"def f(x):\n    if x < 0:\n        return 0\n"
                f"    acc = x // 3 + {k} // 3\n"
                f"    if x % 3 + {k} % 3 >= 3:\n        acc += 1\n    return acc\n")
    raise KeyError(family)


def _pos_js(family, A, k, ts):
    def sig(param="x", ret="number", arr=False):
        if not ts:
            return f"function f({param}) {{"
        p = "x: number[]" if arr else ("x: number" if param == "x" else f"{param}: number")
        return f"function f({p}): {ret} {{"
    if family == "int_add_comm":
        return sig() + f"\n  return {'x + ' + str(k) if A else str(k) + ' + x'};\n}}\n"
    if family == "int_distribute":
        return sig() + f"\n  return {'(x + 1) * ' + str(k) if A else 'x * ' + str(k) + ' + ' + str(k)};\n}}\n"
    if family == "abs_diff_branch":
        if A:
            body = f"  if (x >= {k}) {{\n    return x - {k};\n  }}\n  return {k} - x;\n"
        else:
            body = f"  if (x < {k}) {{\n    return {k} - x;\n  }}\n  return x - {k};\n"
        return sig() + "\n" + body + "}\n"
    if family == "loop_sum":
        if A:
            body = f"  let acc = 0;\n  for (const v of x) {{\n    acc += v * {k} + 1;\n  }}\n  return acc;\n"
        else:
            body = f"  let acc = 0;\n  let i = 0;\n  while (i < x.length) {{\n    acc += x[i] * {k} + 1;\n    i += 1;\n  }}\n  return acc;\n"
        return sig(arr=True) + "\n" + body + "}\n"
    if family == "filter_keep":
        if A:
            body = f"  const out = [];\n  for (const v of x) {{\n    if ((v + {k}) % 3 === 0) {{\n      out.push(v);\n    }}\n  }}\n  return out;\n"
        else:
            body = f"  const out = [];\n  let i = 0;\n  while (i < x.length) {{\n    if ((x[i] + {k}) % 3 === 0) {{\n      out.push(x[i]);\n    }}\n    i += 1;\n  }}\n  return out;\n"
        return sig(ret="number[]", arr=True) + "\n" + body + "}\n"
    if family == "count_greater":
        if A:
            body = f"  let count = 0;\n  for (const v of x) {{\n    if (v > {k}) {{\n      count += 1;\n    }}\n  }}\n  return count;\n"
        else:
            body = f"  let count = 0;\n  let i = 0;\n  while (i < x.length) {{\n    if (x[i] > {k}) {{\n      count += 1;\n    }}\n    i += 1;\n  }}\n  return count;\n"
        return sig(arr=True) + "\n" + body + "}\n"
    if family == "bool_le_equiv":
        if A:
            body = f"  if (x <= {k}) {{\n    return 1;\n  }}\n  return 0;\n"
        else:
            body = f"  if (!(x > {k})) {{\n    return 1;\n  }}\n  return 0;\n"
        return sig() + "\n" + body + "}\n"
    if family == "positive_div_floor":
        if A:
            body = (f"  if (x < 0) {{\n    return 0;\n  }}\n"
                    f"  return Math.floor((x + {k}) / 3);\n")
        else:
            body = (f"  if (x < 0) {{\n    return 0;\n  }}\n"
                    f"  let acc = Math.floor(x / 3) + Math.floor({k} / 3);\n"
                    f"  if ((x % 3) + ({k} % 3) >= 3) {{\n    acc += 1;\n  }}\n"
                    f"  return acc;\n")
        return sig() + "\n" + body + "}\n"
    raise KeyError(family)


def _pos_go(family, A, k):
    if family == "int_add_comm":
        expr = f"x + int64({k})" if A else f"int64({k}) + x"
        return "func f(x int64) int64 {\n" + f"\treturn {expr}\n" + "}\n"
    if family == "int_distribute":
        if A:
            return f"func f(x int64) int64 {{\n\treturn (x + 1) * int64({k})\n}}\n"
        return f"func f(x int64) int64 {{\n\treturn x*int64({k}) + int64({k})\n}}\n"
    if family == "abs_diff_branch":
        if A:
            return f"func f(x int64) int64 {{\n\tif x >= int64({k}) {{\n\t\treturn x - int64({k})\n\t}}\n\treturn int64({k}) - x\n}}\n"
        return f"func f(x int64) int64 {{\n\tif x < int64({k}) {{\n\t\treturn int64({k}) - x\n\t}}\n\treturn x - int64({k})\n}}\n"
    if family == "loop_sum":
        if A:
            return f"func f(x []int64) int64 {{\n\tacc := int64(0)\n\tfor _, v := range x {{\n\t\tacc += v*int64({k}) + 1\n\t}}\n\treturn acc\n}}\n"
        return f"func f(x []int64) int64 {{\n\tacc := int64(0)\n\ti := 0\n\tfor i < len(x) {{\n\t\tacc += x[i]*int64({k}) + 1\n\t\ti++\n\t}}\n\treturn acc\n}}\n"
    if family == "filter_keep":
        if A:
            return f"func f(x []int64) []int64 {{\n\tout := []int64{{}}\n\tfor _, v := range x {{\n\t\tif (v+int64({k}))%3 == 0 {{\n\t\t\tout = append(out, v)\n\t\t}}\n\t}}\n\treturn out\n}}\n"
        return f"func f(x []int64) []int64 {{\n\tout := []int64{{}}\n\ti := 0\n\tfor i < len(x) {{\n\t\tif (x[i]+int64({k}))%3 == 0 {{\n\t\t\tout = append(out, x[i])\n\t\t}}\n\t\ti++\n\t}}\n\treturn out\n}}\n"
    if family == "count_greater":
        if A:
            return f"func f(x []int64) int64 {{\n\tcount := int64(0)\n\tfor _, v := range x {{\n\t\tif v > int64({k}) {{\n\t\t\tcount++\n\t\t}}\n\t}}\n\treturn count\n}}\n"
        return f"func f(x []int64) int64 {{\n\tcount := int64(0)\n\ti := 0\n\tfor i < len(x) {{\n\t\tif x[i] > int64({k}) {{\n\t\t\tcount++\n\t\t}}\n\t\ti++\n\t}}\n\treturn count\n}}\n"
    if family == "bool_le_equiv":
        if A:
            return f"func f(x int64) int64 {{\n\tif x <= int64({k}) {{\n\t\treturn 1\n\t}}\n\treturn 0\n}}\n"
        return f"func f(x int64) int64 {{\n\tif !(x > int64({k})) {{\n\t\treturn 1\n\t}}\n\treturn 0\n}}\n"
    if family == "positive_div_floor":
        if A:
            return (f"func f(x int64) int64 {{\n\tif x < 0 {{\n\t\treturn 0\n\t}}\n"
                    f"\treturn (x + int64({k})) / 3\n}}\n")
        return (f"func f(x int64) int64 {{\n\tif x < 0 {{\n\t\treturn 0\n\t}}\n"
                f"\tacc := x/3 + int64({k})/3\n\tif x%3+int64({k})%3 >= 3 {{\n\t\tacc++\n\t}}\n"
                f"\treturn acc\n}}\n")
    raise KeyError(family)


def _pos_rust(family, A, k):
    if family == "int_add_comm":
        return "fn f(x: i64) -> i64 {\n" + f"    {'x + ' + str(k) if A else str(k) + ' + x'}\n" + "}\n"
    if family == "int_distribute":
        return "fn f(x: i64) -> i64 {\n" + f"    {'(x + 1) * ' + str(k) if A else 'x * ' + str(k) + ' + ' + str(k)}\n" + "}\n"
    if family == "abs_diff_branch":
        if A:
            return f"fn f(x: i64) -> i64 {{\n    if x >= {k} {{\n        x - {k}\n    }} else {{\n        {k} - x\n    }}\n}}\n"
        return f"fn f(x: i64) -> i64 {{\n    if x < {k} {{\n        {k} - x\n    }} else {{\n        x - {k}\n    }}\n}}\n"
    if family == "loop_sum":
        if A:
            return f"fn f(x: Vec<i64>) -> i64 {{\n    let mut acc: i64 = 0;\n    for v in x.iter() {{\n        acc += *v * {k} + 1;\n    }}\n    acc\n}}\n"
        return f"fn f(x: Vec<i64>) -> i64 {{\n    let mut acc: i64 = 0;\n    let mut i: usize = 0;\n    while i < x.len() {{\n        acc += x[i] * {k} + 1;\n        i += 1;\n    }}\n    acc\n}}\n"
    if family == "filter_keep":
        if A:
            return f"fn f(x: Vec<i64>) -> Vec<i64> {{\n    let mut out: Vec<i64> = Vec::new();\n    for v in x.iter() {{\n        if (*v + {k}) % 3 == 0 {{\n            out.push(*v);\n        }}\n    }}\n    out\n}}\n"
        return f"fn f(x: Vec<i64>) -> Vec<i64> {{\n    let mut out: Vec<i64> = Vec::new();\n    let mut i: usize = 0;\n    while i < x.len() {{\n        if (x[i] + {k}) % 3 == 0 {{\n            out.push(x[i]);\n        }}\n        i += 1;\n    }}\n    out\n}}\n"
    if family == "count_greater":
        if A:
            return f"fn f(x: Vec<i64>) -> i64 {{\n    let mut count: i64 = 0;\n    for v in x.iter() {{\n        if *v > {k} {{\n            count += 1;\n        }}\n    }}\n    count\n}}\n"
        return f"fn f(x: Vec<i64>) -> i64 {{\n    let mut count: i64 = 0;\n    let mut i: usize = 0;\n    while i < x.len() {{\n        if x[i] > {k} {{\n            count += 1;\n        }}\n        i += 1;\n    }}\n    count\n}}\n"
    if family == "bool_le_equiv":
        if A:
            return f"fn f(x: i64) -> i64 {{\n    if x <= {k} {{\n        1\n    }} else {{\n        0\n    }}\n}}\n"
        return f"fn f(x: i64) -> i64 {{\n    if !(x > {k}) {{\n        1\n    }} else {{\n        0\n    }}\n}}\n"
    if family == "positive_div_floor":
        if A:
            return (f"fn f(x: i64) -> i64 {{\n    if x < 0 {{\n        return 0;\n    }}\n"
                    f"    (x + {k}) / 3\n}}\n")
        return (f"fn f(x: i64) -> i64 {{\n    if x < 0 {{\n        return 0;\n    }}\n"
                f"    let mut acc: i64 = x / 3 + {k} / 3;\n    if x % 3 + {k} % 3 >= 3 {{\n"
                f"        acc += 1;\n    }}\n    acc\n}}\n")
    raise KeyError(family)


# ---------------------------------------------------------------------------
# Expected outcomes (used to check execution transcripts) and Go oracle
# ---------------------------------------------------------------------------

def trunc_div(a: int, b: int) -> int:
    q = abs(a) // abs(b)
    return q if (a >= 0) == (b >= 0) else -q


def expected_neg_outcome(lang: str, family: str, policy: str, t: int) -> str:
    """Canonical outcome for the single witness input, including Go oracle."""
    k = neg_k(family, t)
    A = policy == "A"
    if family == "division":
        a = -k
        return enc_num_int(a // 2 if A else trunc_div(a, 2))
    if family == "division_par_zero":
        if A:
            return "num:0"
        if lang in ("javascript", "typescript"):
            return "inf"
        if lang == "go":
            return "err:panic"
        if lang == "rust":
            return "err:panic"
        return "err:ZeroDivisionError"
    if family == "entiers":
        if A:
            return enc_num_int(k * 3)
        return enc_num_int(int(float(k) * 3.0))
    if family == "flottants":
        v = k + 2.5
        if A:
            lo = int(v)
            d = v - lo
            if d < 0.5:
                res = lo
            elif d > 0.5:
                res = lo + 1
            else:
                res = lo if lo % 2 == 0 else lo + 1
            return enc_num_int(res)
        return enc_num_int(int(v + 0.5))
    if family == "egalite":
        return "num:1" if A else "num:0"
    if family == "chaines":
        if A:
            return enc_num_int(k + 2)
        return enc_num_int(k + (3 if lang in ("javascript", "typescript") else 6))
    if family == "nul_et_indefini":
        if A:
            return "num:0"
        if lang == "javascript":
            return "null"  # JS template returns null
        return "null"
    if family == "tri":
        return enc_list([1, 2, 3, 5] if A else [5, 3, 2, 1])
    if family == "exceptions":
        if A:
            return "num:0"
        if lang in ("python",):
            return "err:ValueError"
        if lang in ("javascript", "typescript"):
            return "err:Error"
        return "err:panic"
    if family == "alias":
        return enc_list([1, 2] if A else [1 + k, 2])
    if family == "off_by_one":
        n = 1 + k
        return enc_num_int(sum(range(0, n)) if A else sum(range(0, n + 1)))
    if family == "short_circuit":
        if A:
            return "num:1"
        if lang in ("javascript", "typescript"):
            return "num:0"
        return "err:panic" if lang in ("go", "rust") else "err:ZeroDivisionError"
    if family == "mutation_order":
        return enc_list([1, 2] if A else [1, k, 2])
    if family == "loop_exit":
        return "num:2" if A else "num:6"
    if family == "boundary":
        return "num:1" if A else "num:0"
    if family == "precedence":
        return enc_num_int((1 + k) * 2 if A else 1 + k * 2)
    raise KeyError(family)


def expected_pos_outcomes(family: str, t: int) -> list[str]:
    k = pos_k(family, t)
    inputs = pos_inputs(family, t)
    out = []
    for args in inputs:
        x = args[0]
        if family == "int_add_comm":
            v = x + k
        elif family == "int_distribute":
            v = (x + 1) * k
        elif family == "abs_diff_branch":
            v = abs(x - k)
        elif family == "loop_sum":
            v = sum(vv * k + 1 for vv in x)
        elif family == "filter_keep":
            out.append(enc_list([vv for vv in x if (vv + k) % 3 == 0]))
            continue
        elif family == "count_greater":
            v = sum(1 for vv in x if vv > k)
        elif family == "bool_le_equiv":
            v = 1 if x <= k else 0
        elif family == "positive_div_floor":
            v = 0 if x < 0 else (x + k) // 3
        else:
            raise KeyError(family)
        out.append(enc_num_int(v))
    return out


def neg_template_id(family: str) -> str:
    return f"neg_{family}_A_vs_B"


def pos_template_id(family: str) -> str:
    return f"pos_{family}_equiv"
