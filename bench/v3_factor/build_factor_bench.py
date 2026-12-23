#!/usr/bin/env python3
"""Build the frozen V3-2 P58/P59 Python factorizable-duplicates corpus.

Outputs (deterministic gzip bytes):
  candidates.jsonl.gz       >= 320 diverse candidate function pairs with labels
  negative_diffs.jsonl.gz   1,000 clean negative diffs (must cause 0 blocks)
  positive_diffs.jsonl.gz   positive diffs introducing factorizable duplicates
  manifest_sha256.json      SHA-256 seal of the sealed files and corpus counts

Usage:
  python3 build_factor_bench.py
"""
from __future__ import annotations

import ast
import difflib
import gzip
import hashlib
import json
import random
import re
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCHEMA = "sci-v3-factor-bench-v1"
CANDIDATES_PATH = HERE / "candidates.jsonl.gz"
NEGATIVE_DIFFS_PATH = HERE / "negative_diffs.jsonl.gz"
POSITIVE_DIFFS_PATH = HERE / "positive_diffs.jsonl.gz"
SEAL_PATH = HERE / "manifest_sha256.json"
SEAL_VERSION = 1

EXCLUDED_TOKENS = (
    "examples", "samples", "demos", "fixtures", "migrations", "vendor", "generated",
)

PROJECTS = tuple(f"project-{i:02d}" for i in range(1, 13))
COMPONENT_FOR_PROJECT = {p: f"comp-{i:02d}" for i, p in enumerate(PROJECTS, 1)}

MIN_LOGIC_LINES = 8
MIN_BRANCHES = 6


# ---------------------------------------------------------------------------
# Feature counting: distinct logical lines and branch nodes

def _is_docstring(stmt: ast.stmt) -> bool:
    return (
        isinstance(stmt, ast.Expr)
        and isinstance(stmt.value, ast.Constant)
        and isinstance(stmt.value.value, str)
    )


def count_features(source: str) -> dict:
    """Count logical lines and branches of a Python function source.

    Logical lines are distinct physical source lines carrying a logical
    operation.  Function headers, docstrings, imports, pass, global/nonlocal
    declarations, comments and bare delimiters are excluded.

    Branches count once per condition (if/elif/while test node), loop (for/
    while), error handler (except), selection branch (conditional expression)
    and lambda with a non-trivial logical body.  Comprehension loops count as
    loops as well.
    """
    tree = ast.parse(source)
    logic_lines: set[int] = set()
    branches = 0
    for node in ast.walk(tree):
        if isinstance(node, ast.stmt):
            if isinstance(node, (
                ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef,
                ast.Import, ast.ImportFrom, ast.Pass, ast.Global, ast.Nonlocal,
            )):
                pass
            elif isinstance(node, ast.Expr) and _is_docstring(node):
                pass
            else:
                logic_lines.add(node.lineno)
        if isinstance(node, (
            ast.BinOp, ast.BoolOp, ast.Compare, ast.UnaryOp, ast.Call,
            ast.Subscript, ast.Lambda, ast.IfExp, ast.Attribute,
        )):
            logic_lines.add(node.lineno)
        if isinstance(node, ast.If):
            branches += 1
        elif isinstance(node, (ast.For, ast.AsyncFor, ast.While)):
            branches += 1
        elif isinstance(node, ast.ExceptHandler):
            branches += 1
        elif isinstance(node, ast.IfExp):
            branches += 1
        elif isinstance(node, ast.Lambda):
            if not isinstance(node.body, (ast.Constant, ast.Name)):
                branches += 1
        elif isinstance(node, ast.comprehension):
            branches += 1
    return {"logic_lines": len(logic_lines), "branches": branches}


# ---------------------------------------------------------------------------
# Function templates (pure, single terminal return, >=8 logic lines & >=6 branches)

def render_body(template: str, seed: int, tuple_output: bool = False,
                trap: str | None = None) -> str:
    k1 = 2 + seed % 7
    k2 = 3 + (seed * 3) % 5
    k3 = 5 + (seed * 5) % 11
    if template == "A":
        conv = "result, count" if tuple_output else "result"
        body = f"""    total = bias + {k1}
    count = 0
    for item in xs:
        if item < 0:
            total -= item
        elif item > limit:
            total += item - limit
        else:
            val = item * {k2} if item % 2 == 0 else item + {k3}
            total += val
        for offset in (0, 1):
            if offset == 0:
                count += 1
            else:
                count -= 1
    try:
        scaled = total / count if count else total
    except ZeroDivisionError:
        scaled = total
    normalize = (lambda value: value if value >= 0 else -value)
    result = normalize(scaled)
"""
        if trap == "multi_output_return":
            body = body.replace(
                "            total += val\n",
                "            total += val\n        if total < 0:\n            return total\n",
            )
            body += "    return result, count\n"
        else:
            body += f"    return {conv}\n"
    elif template == "B":
        conv = "acc, hits" if tuple_output else "acc"
        body = f"""    acc = floor - {k1}
    hits = 0
    index = 0
    while index < len(rows):
        row = rows[index]
        if row > cap:
            acc += row - cap
            hits += 1
        elif row < floor:
            acc -= floor - row
        else:
            delta = row * {k2}
            acc += delta
        index += 1
    for step in (1, 2):
        if step == 1:
            acc += hits
        else:
            acc -= hits
        try:
            acc = acc // step if step else acc
        except ZeroDivisionError:
            acc = acc + 0
    pick = lambda left, right: left if left > right else right
    acc = pick(acc, floor)
"""
        if trap == "multi_output_return":
            body = body.replace(
                "        if row > cap:\n            acc += row - cap\n            hits += 1\n",
                "        if row > cap:\n            acc += row - cap\n            hits += 1\n            if hits > 99:\n                return hits\n",
            )
            body += "    return acc, hits\n"
        else:
            body += f"    return {conv}\n"
    elif template == "C":
        conv = "result, events" if tuple_output else "result"
        body = f"""    result = threshold * {k1} - scale
    events = 0
    for value in data:
        if value == 0:
            events += 1
            continue
        match_flag = value > threshold if value >= 0 else value < -threshold
        if match_flag:
            result += value * scale
        else:
            result -= value + scale
        while value > threshold:
            value = value // {k2}
            result += 1
            if value == threshold:
                break
    if result < 0:
        result = -result
    try:
        result = result % {k3} if result > {k3} else result
    except ValueError:
        result = 0
    convert = lambda item: item * 2 if item else 0
    result = convert(result)
"""
        if trap == "multi_output_return":
            body = body.replace(
                "    if result < 0:\n        result = -result\n",
                "    if result < 0:\n        return result\n",
            )
            body += "    return result, events\n"
        else:
            body += f"    return {conv}\n"
    elif template == "D":
        conv = "final, count" if tuple_output else "final"
        body = f"""    score = seed * {k1}
    count = 0
    toggle = 0
    for item in items:
        toggle = 1 - toggle
        if toggle == 0:
            score += item
        else:
            score -= item
        if item > bound:
            count += 1
        elif item < -bound:
            count -= 1
        else:
            count += 1 if item else 0
    if count > 0:
        score = score // count if count else score
    try:
        extra = score % {k2}
    except ArithmeticError:
        extra = 0
    choose = lambda a, b: (a + b) if a > b else (a - b)
    final = choose(score, extra)
    if final < bound:
        final = bound - final
"""
        if trap == "multi_output_return":
            body = body.replace(
                "        if item > bound:\n            count += 1\n",
                "        if item > bound:\n            count += 1\n            if count > 999:\n                return count\n",
            )
            body += "    return final, count\n"
        else:
            body += f"    return {conv}\n"
    else:
        raise ValueError(f"unknown template {template}")
    if trap == "mutation":
        body = body.replace(
            "    return ",
            "    params.append(1)\n    return ",
            1,
        )
    elif trap == "aliasing":
        body = body.replace(
            "    return ",
            "    alias = shared\n    alias[0] = 1\n    return ",
            1,
        )
    elif trap == "opaque":
        body = body.replace(
            "    return ",
            "    checked = opaque_hook(1)\n    return ",
            1,
        )
    elif trap == "global":
        body = "    global _shared_cache\n" + body
        body = body.replace(
            "    return ",
            "    _shared_cache = 1\n    return ",
            1,
        )
    return body


TEMPLATE_PARAMS = {
    "A": "xs, limit, bias, params, shared",
    "B": "rows, cap, floor, params, shared",
    "C": "data, threshold, scale, params, shared",
    "D": "items, bound, seed, params, shared",
}


def make_function(name: str, template: str, seed: int, tuple_output: bool = False,
                  trap: str | None = None) -> tuple[str, str]:
    params = TEMPLATE_PARAMS[template]
    body = render_body(template, seed, tuple_output=tuple_output, trap=trap)
    src = f"def {name}({params}):\n{body}"
    return src, body


def compact_near_miss_body(seed: int) -> str:
    k = 2 + seed % 5
    return f"""    a = x if x > 0 else -x
    b = y if a > 0 else {k}
    c = (a + b) if a > b else (a - b)
    d = (lambda q: q + 1 if q else 0)(c)
    e = (lambda q: (q if q > 0 else -q) if q else 0)(d)
    return a + b + c + d + e
"""


def near_miss_lines_source(name: str, seed: int) -> tuple[str, str]:
    body = compact_near_miss_body(seed)
    return f"def {name}(x, y):\n{body}", body


def near_miss_branches_body(seed: int) -> str:
    k1 = 2 + seed % 7
    k2 = 3 + seed % 5
    k3 = 5 + seed % 11
    return f"""    a = x + y
    b = a * {k1}
    c = b - z
    d = c // {k2}
    e = d % {k3}
    f = e + a
    g = f * b
    h = g - c
    i = h + d
    j = i ^ e
    k = j + f
    return k + g
"""


def near_miss_branches_source(name: str, seed: int) -> tuple[str, str]:
    body = near_miss_branches_body(seed)
    return f"def {name}(x, y, z):\n{body}", body


# ---------------------------------------------------------------------------
# Candidate generation

def _normal_path(project_idx: int, idx: int) -> str:
    return f"src/package_{project_idx:02d}/module_{idx:04d}.py"


def _excluded_path(token: str, project_idx: int, idx: int) -> str:
    return f"src/package_{project_idx:02d}/{token}/module_{idx:04d}.py"


def build_candidates() -> list[dict]:
    records: list[dict] = []
    plan: list[tuple[str, int, str | None]] = []
    # Exact category counts (367 candidates total).
    category_counts = {
        "factorizable_single": 70,
        "factorizable_tuple_output": 40,
        "near_miss_lines": 50,
        "near_miss_branches": 50,
        "excluded_path": 56,
        "impure_mutation": 15,
        "impure_aliasing": 15,
        "impure_opaque": 15,
        "impure_nonlocal_global": 10,
        "multi_output_return_trap": 46,
    }
    total = sum(category_counts.values())
    if total < 320:
        raise AssertionError(total)
    templates = ("A", "B", "C", "D")
    idx = 0
    for category, count in category_counts.items():
        for k in range(count):
            idx += 1
            project = PROJECTS[idx % len(PROJECTS)]
            component = COMPONENT_FOR_PROJECT[project]
            pair_seed = (idx * 37 + k * 13 + 11) % 100000
            template = templates[(idx + k) % len(templates)]
            left_name = f"compute_{idx:04d}_a"
            right_name = f"compute_{idx:04d}_b"
            trap = None
            tuple_output = False
            expected = False
            reason = ""
            left_path = _normal_path(idx % len(PROJECTS), idx)
            right_path = _normal_path((idx + 3) % len(PROJECTS), idx)
            if category == "factorizable_single":
                left_src, body = make_function(left_name, template, pair_seed)
                right_src, _ = make_function(right_name, template, pair_seed)
                expected = True
                reason = "pure_clone_single_terminal_return_meets_thresholds"
            elif category == "factorizable_tuple_output":
                left_src, _ = make_function(left_name, template, pair_seed, tuple_output=True)
                right_src, _ = make_function(right_name, template, pair_seed, tuple_output=True)
                tuple_output = True
                expected = True
                reason = "pure_clone_single_terminal_tuple_return_meets_thresholds"
            elif category == "near_miss_lines":
                left_src, _ = near_miss_lines_source(left_name, pair_seed)
                right_src, _ = near_miss_lines_source(right_name, pair_seed)
                reason = "fewer_than_8_logic_lines"
            elif category == "near_miss_branches":
                left_src, _ = near_miss_branches_source(left_name, pair_seed)
                right_src, _ = near_miss_branches_source(right_name, pair_seed)
                reason = "fewer_than_6_branches"
            elif category == "excluded_path":
                token = EXCLUDED_TOKENS[k % len(EXCLUDED_TOKENS)]
                left_src, _ = make_function(left_name, template, pair_seed)
                right_src, _ = make_function(right_name, template, pair_seed)
                side_mode = k % 3
                if side_mode == 0:
                    left_path = _excluded_path(token, idx % len(PROJECTS), idx)
                elif side_mode == 1:
                    right_path = _excluded_path(token, (idx + 3) % len(PROJECTS), idx)
                else:
                    left_path = _excluded_path(token, idx % len(PROJECTS), idx)
                    right_path = _excluded_path(token, (idx + 3) % len(PROJECTS), idx)
                reason = f"excluded_path_token:{token}/"
            elif category in ("impure_mutation", "impure_aliasing", "impure_opaque",
                              "impure_nonlocal_global"):
                trap_name = {
                    "impure_mutation": "mutation",
                    "impure_aliasing": "aliasing",
                    "impure_opaque": "opaque",
                    "impure_nonlocal_global": "global",
                }[category]
                trap = trap_name
                left_src, _ = make_function(left_name, template, pair_seed, trap=trap_name)
                right_src, _ = make_function(right_name, template, pair_seed, trap=trap_name)
                reason = f"impure_or_effect_trap:{trap_name}"
            elif category == "multi_output_return_trap":
                trap = "multi_output_return"
                left_src, _ = make_function(left_name, template, pair_seed, trap=trap)
                right_src, _ = make_function(right_name, template, pair_seed, trap=trap)
                reason = "multiple_normal_exits_or_mixed_single_tuple_outputs"
            else:
                raise AssertionError(category)
            lf = count_features(left_src)
            rf = count_features(right_src)
            rec = {
                "id": f"cand-{idx:04d}",
                "component": component,
                "project": project,
                "category": category,
                "expected_factorizable": expected,
                "expected_verdict": "factorizable" if expected else "not_factorizable",
                "reason": reason,
                "trap_kind": trap,
                "template": template,
                "tuple_output": tuple_output,
                "left_path": left_path,
                "right_path": right_path,
                "left_function": left_name,
                "right_function": right_name,
                "left_source": left_src,
                "right_source": right_src,
                "left_features": lf,
                "right_features": rf,
                "left_logic_lines": lf["logic_lines"],
                "left_branches": lf["branches"],
                "right_logic_lines": rf["logic_lines"],
                "right_branches": rf["branches"],
            }
            records.append(rec)
    return records


# ---------------------------------------------------------------------------
# Unified diff helpers and diff corpora

def unified_diff(path: str, before: str, after: str) -> str:
    out = list(difflib.unified_diff(
        before.splitlines(keepends=True),
        after.splitlines(keepends=True),
        fromfile=f"a/{path}",
        tofile=f"b/{path}",
        n=3,
        lineterm="\n",
    ))
    if not out:
        raise ValueError(f"empty diff for {path}")
    return "".join(out)


def _append_function(base: str, fn_src: str) -> str:
    sep = "" if base.endswith("\n\n") else ("\n" if base.endswith("\n") else "\n\n")
    return base + sep + fn_src


def build_negative_diffs() -> list[dict]:
    records: list[dict] = []
    categories = (
        "comment_docstring_edit", "whitespace_formatting", "rename_local_single",
        "small_helper_below_threshold", "bug_fix_operator", "excluded_path_clone",
        "test_file_small_change", "imports_only", "delete_dead_code",
        "threshold_boundary_near_miss",
    )
    templates = ("A", "B", "C", "D")
    idx = 0
    for category in categories:
        for k in range(100):
            idx += 1
            project = PROJECTS[idx % len(PROJECTS)]
            component = COMPONENT_FOR_PROJECT[project]
            path = _normal_path(idx % len(PROJECTS), idx)
            seed = (idx * 53 + k * 7 + 3) % 100000
            template = templates[idx % len(templates)]
            base_name = f"process_{idx:04d}"
            base_src, base_body = make_function(base_name, template, seed)
            before = base_src
            after = base_src
            clean_reason = category
            if category == "comment_docstring_edit":
                before = f"# module {idx}\n" + base_src
                after = (f"# module {idx}\n# reviewed: no duplicate added\n" + base_src
                         + "\n# end of module\n")
            elif category == "whitespace_formatting":
                before = base_src
                lines = base_src.splitlines()
                spaced = []
                for ln in lines:
                    if " = " in ln and "==" not in ln:
                        ln = ln.replace(" = ", "  =  ")
                    spaced.append(ln)
                after = "\n\n" + "\n".join(spaced) + "\n\n"
            elif category == "rename_local_single":
                before = base_src
                renames = {
                    "A": ("total", "aggregate"),
                    "B": ("acc", "accumulator"),
                    "C": ("result", "outcome"),
                    "D": ("score", "points"),
                }
                old_name, new_name = renames[template]
                after = base_src.replace(old_name, new_name)
            elif category == "small_helper_below_threshold":
                helper = (
                    f"def clamp_{idx:04d}(value, low, high):\n"
                    f"    if value < low:\n        return low\n"
                    f"    if value > high:\n        return high\n"
                    f"    return value\n"
                )
                before = base_src
                after = _append_function(base_src, helper)
            elif category == "bug_fix_operator":
                before = base_src
                if "total = bias +" in base_src:
                    after = base_src.replace("total = bias +", "total = bias -", 1)
                elif "acc = floor -" in base_src:
                    after = base_src.replace("acc = floor -", "acc = floor +", 1)
                elif "result = threshold *" in base_src:
                    after = base_src.replace("result = threshold *", "result = threshold +", 1)
                else:
                    after = base_src.replace("score = seed *", "score = seed +", 1)
            elif category == "excluded_path_clone":
                token = EXCLUDED_TOKENS[k % len(EXCLUDED_TOKENS)]
                path = _excluded_path(token, idx % len(PROJECTS), idx)
                clone_name = f"process_{idx:04d}_copy"
                clone_src, _ = make_function(clone_name, template, seed)
                before = base_src
                after = _append_function(base_src, clone_src)
                clean_reason = f"excluded_path_token:{token}/"
            elif category == "test_file_small_change":
                path = f"tests/test_checks_{idx % 25:02d}.py"
                before = f"def check_{idx:04d}(value):\n    return value > 0\n"
                after = f"def check_{idx:04d}(value):\n    return value >= 0\n"
            elif category == "imports_only":
                before = base_src
                after = "import math\nfrom pathlib import Path\n" + base_src + \
                    f"\n__all__ = ['{base_name}']\n"
            elif category == "delete_dead_code":
                dead = (
                    f"def dead_{idx:04d}(x):\n"
                    f"    y = x + {idx % 7 + 1}\n"
                    f"    return y * 2\n"
                )
                before = _append_function(dead, base_src)
                after = base_src
            elif category == "threshold_boundary_near_miss":
                nm_name = f"compact_{idx:04d}"
                nm_src, _ = near_miss_lines_source(nm_name, seed)
                nm_clone, _ = near_miss_lines_source(nm_name + "_copy", seed)
                before = nm_src
                after = _append_function(nm_src, nm_clone)
                clean_reason = "below_threshold_duplicate_fewer_than_8_logic_lines"
            before_parsed = ast.parse(before)
            after_parsed = ast.parse(after)
            if before_parsed is None or after_parsed is None:
                raise AssertionError("unreachable")
            records.append({
                "id": f"negdiff-{idx:04d}",
                "kind": "negative",
                "component": component,
                "project": project,
                "path": path,
                "category": category,
                "clean_reason": clean_reason,
                "expected_blocked": False,
                "before_source": before,
                "after_source": after,
                "diff": unified_diff(path, before, after),
                "before_sha256": hashlib.sha256(before.encode()).hexdigest(),
                "after_sha256": hashlib.sha256(after.encode()).hexdigest(),
            })
    return records


def build_positive_diffs() -> list[dict]:
    records: list[dict] = []
    kinds = ("add_clone_same_file", "two_new_clones_in_one_diff", "modify_function_to_clone")
    templates = ("A", "B", "C", "D")
    idx = 0
    for kind in kinds:
        for k in range(40):
            idx += 1
            project = PROJECTS[idx % len(PROJECTS)]
            component = COMPONENT_FOR_PROJECT[project]
            path = _normal_path(idx % len(PROJECTS), 5000 + idx)
            seed = (idx * 41 + k * 19 + 5) % 100000
            template = templates[idx % len(templates)]
            base_name = f"process_{idx:04d}"
            base_src, base_body = make_function(base_name, template, seed)
            if kind == "add_clone_same_file":
                clone_name = f"process_{idx:04d}_copy"
                clone_src = f"def {clone_name}({TEMPLATE_PARAMS[template]}):\n{base_body}"
                before = base_src
                after = _append_function(base_src, clone_src)
            elif kind == "two_new_clones_in_one_diff":
                left_name = f"process_{idx:04d}_left"
                right_name = f"process_{idx:04d}_right"
                left_src = f"def {left_name}({TEMPLATE_PARAMS[template]}):\n{base_body}"
                right_src = f"def {right_name}({TEMPLATE_PARAMS[template]}):\n{base_body}"
                before = f"# module with no duplicate yet {idx}\n"
                after = left_src + "\n" + right_src
            else:  # modify_function_to_clone
                variant_name = f"variant_{idx:04d}"
                # A truly different body before the diff.
                variant_body = near_miss_branches_body(seed + 1)
                before = _append_function(
                    base_src,
                    f"def {variant_name}(x, y, z):\n{variant_body}",
                )
                clone_src = f"def {variant_name}({TEMPLATE_PARAMS[template]}):\n{base_body}"
                after = _append_function(base_src, clone_src)
            ast.parse(before)
            ast.parse(after)
            records.append({
                "id": f"posdiff-{idx:04d}",
                "kind": "positive",
                "component": component,
                "project": project,
                "path": path,
                "category": "positive_diff",
                "positive_kind": kind,
                "expected_blocked": True,
                "before_source": before,
                "after_source": after,
                "diff": unified_diff(path, before, after),
                "before_sha256": hashlib.sha256(before.encode()).hexdigest(),
                "after_sha256": hashlib.sha256(after.encode()).hexdigest(),
            })
    return records


# ---------------------------------------------------------------------------
# Sealing and I/O

def _write_jsonl_gz(path: Path, records: list[dict]) -> bytes:
    payload = "".join(
        json.dumps(r, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n"
        for r in records
    ).encode("utf-8")
    compressed = gzip.compress(payload, compresslevel=9, mtime=0)
    path.write_bytes(compressed)
    return compressed


def load_jsonl(path: Path) -> list[dict]:
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8") as fh:
        return [json.loads(line) for line in fh if line.strip()]


def build() -> dict:
    candidates = build_candidates()
    negative_diffs = build_negative_diffs()
    positive_diffs = build_positive_diffs()

    cand_bytes = _write_jsonl_gz(CANDIDATES_PATH, candidates)
    neg_bytes = _write_jsonl_gz(NEGATIVE_DIFFS_PATH, negative_diffs)
    pos_bytes = _write_jsonl_gz(POSITIVE_DIFFS_PATH, positive_diffs)

    from collections import Counter
    category_counts = dict(sorted(Counter(c["category"] for c in candidates).items()))
    split_note = "single frozen benchmark corpus; no tuning split"
    files = {
        CANDIDATES_PATH.name: {
            "sha256": hashlib.sha256(cand_bytes).hexdigest(),
            "bytes": len(cand_bytes),
            "records": len(candidates),
        },
        NEGATIVE_DIFFS_PATH.name: {
            "sha256": hashlib.sha256(neg_bytes).hexdigest(),
            "bytes": len(neg_bytes),
            "records": len(negative_diffs),
        },
        POSITIVE_DIFFS_PATH.name: {
            "sha256": hashlib.sha256(pos_bytes).hexdigest(),
            "bytes": len(pos_bytes),
            "records": len(positive_diffs),
        },
    }
    seal = {
        "schema": SCHEMA,
        "seal_version": SEAL_VERSION,
        "files": files,
        "counts": {
            "candidates": len(candidates),
            "factorizable_candidates": sum(c["expected_factorizable"] for c in candidates),
            "negative_diffs": len(negative_diffs),
            "positive_diffs": len(positive_diffs),
            "categories": category_counts,
            "excluded_tokens": list(EXCLUDED_TOKENS),
            "projects": list(PROJECTS),
        },
        "candidates_sha256": files[CANDIDATES_PATH.name]["sha256"],
        "negative_diffs_sha256": files[NEGATIVE_DIFFS_PATH.name]["sha256"],
        "positive_diffs_sha256": files[POSITIVE_DIFFS_PATH.name]["sha256"],
        "note": split_note,
    }
    SEAL_PATH.write_text(json.dumps(seal, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return seal


def main() -> int:
    seal = build()
    print(json.dumps({
        "seal": str(SEAL_PATH),
        "files": seal["files"],
        "counts": seal["counts"],
    }, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
