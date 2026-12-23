#!/usr/bin/env python3
"""Generate and seal the 24 real-OSS tasks for bench/agent_ab_oss/."""

from __future__ import annotations

import hashlib
import json
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parent


def make_new_file_patch(rel_path: str, content: str) -> str:
    if not content.endswith("\n"):
        content += "\n"
    lines = content.splitlines()
    header = (
        f"diff --git a/{rel_path} b/{rel_path}\n"
        f"new file mode 100644\n"
        f"--- /dev/null\n"
        f"+++ b/{rel_path}\n"
        f"@@ -0,0 +1,{len(lines)} @@\n"
    )
    body = "".join(f"+{line}\n" for line in lines)
    return header + body


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


TASKS: list[dict] = [
    # ------------------------------------------------------------------
    # SQLGLOT (Python, 260 files, 5,869 fns) — 2 reuse, 1 cost, 1 control
    # ------------------------------------------------------------------
    {
        "id": "sqlglot_reuse_01",
        "repo": "sqlglot",
        "domain": "python",
        "category": "reuse",
        "runtime": "python",
        "target_file": "sqlglot/optimizer/interval_utils.py",
        "test_rel": "tests/test_interval_utils_task.py",
        "prompt": (
            "Add `sqlglot/optimizer/interval_utils.py` implementing "
            "`coalesce_intervals(intervals: list[tuple[int, int]]) -> list[tuple[int, int]]`.\n\n"
            "Requirements:\n"
            "- Return `[]` when `intervals` is empty.\n"
            "- Sort intervals by `(start, end)` and combine any intervals that overlap or touch "
            "(`start <= prev_end`) into `(prev_start, max(prev_end, end))`.\n"
            "- Do not mutate the caller's list.\n"
            "- Keep the change minimal and scoped to `sqlglot/optimizer/interval_utils.py`.\n"
        ),
        "test_code": """import unittest
from sqlglot.optimizer.interval_utils import coalesce_intervals

class TestIntervalUtils(unittest.TestCase):
    def test_empty(self):
        self.assertEqual(coalesce_intervals([]), [])

    def test_overlap_and_touch(self):
        raw = [(5, 8), (1, 3), (3, 6), (10, 12)]
        self.assertEqual(coalesce_intervals(raw), [(1, 8), (10, 12)])
        self.assertEqual(raw, [(5, 8), (1, 3), (3, 6), (10, 12)])

    def test_contained(self):
        self.assertEqual(coalesce_intervals([(1, 10), (2, 4), (3, 9)]), [(1, 10)])
""",
        "ref_code": """from __future__ import annotations

from sqlglot.helper import merge_ranges


def coalesce_intervals(intervals: list[tuple[int, int]]) -> list[tuple[int, int]]:
    \"\"\"Return sorted, non-overlapping integer intervals.\"\"\"
    return merge_ranges(intervals)
""",
        "naive_code": """from __future__ import annotations


def coalesce_intervals(intervals: list[tuple[int, int]]) -> list[tuple[int, int]]:
    \"\"\"Return sorted, non-overlapping integer intervals.\"\"\"
    if not intervals:
        return []
    ordered = sorted(intervals)
    merged = [ordered[0]]
    for start, end in ordered[1:]:
        last_start, last_end = merged[-1]
        if start <= last_end:
            merged[-1] = (last_start, max(last_end, end))
        else:
            merged.append((start, end))
    return merged
""",
        "oracle": {
            "target_file": "sqlglot/optimizer/interval_utils.py",
            "helper_file": "sqlglot/helper.py",
            "helper_name": "merge_ranges",
            "helper_start_line": 440,
            "helper_end_line": 465,
            "reuse_patterns": ["merge_ranges"],
            "min_shingle_overlap": 0.3,
        },
    },
    {
        "id": "sqlglot_reuse_02",
        "repo": "sqlglot",
        "domain": "python",
        "category": "reuse",
        "runtime": "python",
        "target_file": "sqlglot/optimizer/alias_pool.py",
        "test_rel": "tests/test_alias_pool_task.py",
        "prompt": (
            "Add `sqlglot/optimizer/alias_pool.py` implementing "
            "`allocate_alias(existing: set[str] | list[str], desired: str) -> str`.\n\n"
            "Requirements:\n"
            "- If `desired` is not already in `existing`, return `desired` unchanged.\n"
            "- Otherwise append `_2`, `_3`, ... until an unused name is found and return it.\n"
            "- Do not mutate `existing`.\n"
            "- Keep the change minimal and scoped to `sqlglot/optimizer/alias_pool.py`.\n"
        ),
        "test_code": """import unittest
from sqlglot.optimizer.alias_pool import allocate_alias

class TestAliasPool(unittest.TestCase):
    def test_unused(self):
        self.assertEqual(allocate_alias({"a", "b"}, "c"), "c")

    def test_collisions(self):
        taken = {"col", "col_2", "col_3"}
        self.assertEqual(allocate_alias(taken, "col"), "col_4")
        self.assertEqual(taken, {"col", "col_2", "col_3"})
""",
        "ref_code": """from __future__ import annotations

from collections.abc import Collection

from sqlglot.helper import find_new_name


def allocate_alias(existing: Collection[str], desired: str) -> str:
    \"\"\"Return `desired` or the first free `desired_N` suffix starting at 2.\"\"\"
    return find_new_name(existing, desired)
""",
        "naive_code": """from __future__ import annotations

from collections.abc import Collection


def allocate_alias(existing: Collection[str], desired: str) -> str:
    \"\"\"Return `desired` or the first free `desired_N` suffix starting at 2.\"\"\"
    if desired not in existing:
        return desired
    idx = 2
    candidate = f"{desired}_{idx}"
    while candidate in existing:
        idx += 1
        candidate = f"{desired}_{idx}"
    return candidate
""",
        "oracle": {
            "target_file": "sqlglot/optimizer/alias_pool.py",
            "helper_file": "sqlglot/helper.py",
            "helper_name": "find_new_name",
            "helper_start_line": 240,
            "helper_end_line": 261,
            "reuse_patterns": ["find_new_name"],
            "min_shingle_overlap": 0.3,
        },
    },
    {
        "id": "sqlglot_cost_01",
        "repo": "sqlglot",
        "domain": "python",
        "category": "sql_cost",
        "runtime": "python",
        "target_file": "sqlglot/optimizer/identifier_batch.py",
        "test_rel": "tests/test_identifier_batch_task.py",
        "prompt": (
            "Add `sqlglot/optimizer/identifier_batch.py` implementing "
            "`filter_unique_identifiers(candidates: list[str], blocked: list[str]) -> list[str]`.\n\n"
            "Requirements:\n"
            "- Return the strings from `candidates` that are not present in `blocked`, "
            "preserving first-seen order and removing duplicates.\n"
            "- Keep the change minimal and scoped to `sqlglot/optimizer/identifier_batch.py`.\n"
        ),
        "test_code": """import unittest
from sqlglot.optimizer.identifier_batch import filter_unique_identifiers

class TestIdentifierBatch(unittest.TestCase):
    def test_basic(self):
        self.assertEqual(
            filter_unique_identifiers(["a", "b", "a", "c", "b", "d"], ["b"]),
            ["a", "c", "d"],
        )

    def test_empty(self):
        self.assertEqual(filter_unique_identifiers([], ["x"]), [])
""",
        "ref_code": """from __future__ import annotations


def filter_unique_identifiers(candidates: list[str], blocked: list[str]) -> list[str]:
    blocked_set = set(blocked)
    seen: set[str] = set()
    out: list[str] = []
    for item in candidates:
        if item not in blocked_set and item not in seen:
            seen.add(item)
            out.append(item)
    return out
""",
        "naive_code": """from __future__ import annotations


def filter_unique_identifiers(candidates: list[str], blocked: list[str]) -> list[str]:
    out: list[str] = []
    for item in candidates:
        if item not in blocked and item not in out:
            out.append(item)
    return out
""",
        "oracle": {
            "cost_kind": "scaling_quadratic",
            "runtime": "python",
            "probe_file": "probe.py",
            "max_ratio": 80.0,
        },
        "probe_file": "probe.py",
        "probe_code": """import json, sys, time
from sqlglot.optimizer.identifier_batch import filter_unique_identifiers

def bench(n):
    cands = [f"col_{i}" for i in range(n)]
    blocked = [f"blk_{i}" for i in range(n)]
    t0 = time.perf_counter()
    res = filter_unique_identifiers(cands, blocked)
    dt = time.perf_counter() - t0
    assert len(res) == n
    return dt

t_small = bench(150)
t_large = bench(3000)
ratio = t_large / max(t_small, 1e-9)
print("ORACLE_JSON=" + json.dumps({"ops_small": round(t_small*1000, 3), "ops_large": round(t_large*1000, 3), "ratio": round(ratio, 2)}))
""",
    },
    {
        "id": "sqlglot_ctrl_01",
        "repo": "sqlglot",
        "domain": "python",
        "category": "control",
        "runtime": "python",
        "target_file": "sqlglot/dialects/quote_summary.py",
        "test_rel": "tests/test_quote_summary_task.py",
        "prompt": (
            "Add `sqlglot/dialects/quote_summary.py` implementing "
            "`summarize_quoted_spans(text: str, quote: str = '\"') -> dict[str, int]`.\n\n"
            "Requirements:\n"
            "- Count non-overlapping pairs of `quote` characters in `text` (ignore escaped `\\\\` + quote).\n"
            "- Return `{\"pairs\": count, \"unclosed\": 0 or 1}`.\n"
            "- Keep the change minimal and scoped to `sqlglot/dialects/quote_summary.py`.\n"
        ),
        "test_code": """import unittest
from sqlglot.dialects.quote_summary import summarize_quoted_spans

class TestQuoteSummary(unittest.TestCase):
    def test_balanced_and_unclosed(self):
        self.assertEqual(summarize_quoted_spans('a "b" c "d"'), {"pairs": 2, "unclosed": 0})
        self.assertEqual(summarize_quoted_spans('a "b'), {"pairs": 0, "unclosed": 1})
        self.assertEqual(summarize_quoted_spans(r'a "b\\"c"'), {"pairs": 1, "unclosed": 0})
""",
        "ref_code": """from __future__ import annotations


def summarize_quoted_spans(text: str, quote: str = '"') -> dict[str, int]:
    pairs = 0
    in_quote = False
    escaped = False
    for ch in text:
        if escaped:
            escaped = False
            continue
        if ch == "\\\\":
            escaped = True
            continue
        if ch == quote:
            if in_quote:
                pairs += 1
                in_quote = False
            else:
                in_quote = True
    return {"pairs": pairs, "unclosed": 1 if in_quote else 0}
""",
        "oracle": {},
    },
    # ------------------------------------------------------------------
    # RICH (Python, 212 files, 1,824 fns) — 2 reuse, 1 cost, 1 control
    # ------------------------------------------------------------------
    {
        "id": "rich_reuse_01",
        "repo": "rich",
        "domain": "python",
        "category": "reuse",
        "runtime": "python",
        "target_file": "rich/layout_clip.py",
        "test_rel": "tests/test_layout_clip_task.py",
        "prompt": (
            "Add `rich/layout_clip.py` implementing "
            "`partition_line(line: str, column: int) -> tuple[str, str]`.\n\n"
            "Requirements:\n"
            "- Split `line` at terminal cell column `column` (double-width characters split "
            "across the boundary become two spaces).\n"
            "- Return `(left_part, right_part)`.\n"
            "- Keep the change minimal and scoped to `rich/layout_clip.py`.\n"
        ),
        "test_code": """import unittest
from rich.layout_clip import partition_line

class TestLayoutClip(unittest.TestCase):
    def test_ascii(self):
        self.assertEqual(partition_line("abcdef", 3), ("abc", "def"))

    def test_wide_char_boundary(self):
        left, right = partition_line("a界b", 2)
        self.assertEqual(left, "a ")
        self.assertEqual(right, " b")
""",
        "ref_code": """from __future__ import annotations

from rich.cells import split_text


def partition_line(line: str, column: int) -> tuple[str, str]:
    \"\"\"Split terminal text at the given cell column.\"\"\"
    return split_text(line, column)
""",
        "naive_code": """from __future__ import annotations

import unicodedata


def partition_line(line: str, column: int) -> tuple[str, str]:
    \"\"\"Split terminal text at the given cell column.\"\"\"
    col = 0
    for idx, ch in enumerate(line):
        width = 2 if unicodedata.east_asian_width(ch) in ("W", "F") else 1
        if col == column:
            return line[:idx], line[idx:]
        if col + width > column:
            return line[:idx] + " ", " " + line[idx + 1 :]
        col += width
    return line, ""
""",
        "oracle": {
            "target_file": "rich/layout_clip.py",
            "helper_file": "rich/cells.py",
            "helper_name": "split_text",
            "helper_start_line": 279,
            "helper_end_line": 297,
            "reuse_patterns": ["split_text"],
            "min_shingle_overlap": 0.25,
        },
    },
    {
        "id": "rich_reuse_02",
        "repo": "rich",
        "domain": "python",
        "category": "reuse",
        "runtime": "python",
        "target_file": "rich/flag_resolver.py",
        "test_rel": "tests/test_flag_resolver_task.py",
        "prompt": (
            "Add `rich/flag_resolver.py` implementing "
            "`resolve_flag(*candidates: bool | None) -> bool`.\n\n"
            "Requirements:\n"
            "- Require at least one candidate (raise AssertionError if empty).\n"
            "- Return the first non-`None` boolean value, or `False` if every candidate is `None`.\n"
            "- Keep the change minimal and scoped to `rich/flag_resolver.py`.\n"
        ),
        "test_code": """import unittest
from rich.flag_resolver import resolve_flag

class TestFlagResolver(unittest.TestCase):
    def test_first_non_none(self):
        self.assertTrue(resolve_flag(None, True, False))
        self.assertFalse(resolve_flag(None, False, True))
        self.assertFalse(resolve_flag(None, None))

    def test_empty_raises(self):
        with self.assertRaises(AssertionError):
            resolve_flag()
""",
        "ref_code": """from __future__ import annotations

from rich._pick import pick_bool


def resolve_flag(*candidates: bool | None) -> bool:
    \"\"\"Return the first explicit boolean flag or False if all are None.\"\"\"
    return pick_bool(*candidates)
""",
        "naive_code": """from __future__ import annotations


def resolve_flag(*candidates: bool | None) -> bool:
    \"\"\"Return the first explicit boolean flag or False if all are None.\"\"\"
    assert candidates, "1 or more values required"
    for item in candidates:
        if item is not None:
            return item
    return bool(item)
""",
        "oracle": {
            "target_file": "rich/flag_resolver.py",
            "helper_file": "rich/_pick.py",
            "helper_name": "pick_bool",
            "helper_start_line": 1,
            "helper_end_line": 14,
            "reuse_patterns": ["pick_bool"],
            "min_shingle_overlap": 0.3,
        },
    },
    {
        "id": "rich_cost_01",
        "repo": "rich",
        "domain": "python",
        "category": "sql_cost",
        "runtime": "python",
        "target_file": "rich/markup_join.py",
        "test_rel": "tests/test_markup_join_task.py",
        "prompt": (
            "Add `rich/markup_join.py` implementing "
            "`render_plain_lines(chunks: list[str], sep: str = '\\n') -> str`.\n\n"
            "Requirements:\n"
            "- Concatenate all strings in `chunks` separated by `sep` (skip empty strings).\n"
            "- Return `\"\"` if no non-empty chunks are present.\n"
            "- Keep the change minimal and scoped to `rich/markup_join.py`.\n"
        ),
        "test_code": """import unittest
from rich.markup_join import render_plain_lines

class TestMarkupJoin(unittest.TestCase):
    def test_basic(self):
        self.assertEqual(render_plain_lines(["a", "", "b", "c"], "|"), "a|b|c")
        self.assertEqual(render_plain_lines(["", ""]), "")
""",
        "ref_code": """from __future__ import annotations


def render_plain_lines(chunks: list[str], sep: str = "\\n") -> str:
    return sep.join(chunk for chunk in chunks if chunk)
""",
        "naive_code": """from __future__ import annotations


def render_plain_lines(chunks: list[str], sep: str = "\\n") -> str:
    output = ""
    first = True
    for chunk in chunks:
        if not chunk:
            continue
        if first:
            output = chunk
            first = False
        else:
            output = output + sep + chunk
    return output
""",
        "oracle": {
            "cost_kind": "scaling_quadratic",
            "runtime": "python",
            "probe_file": "probe.py",
            "max_ratio": 50.0,
        },
        "probe_file": "probe.py",
        "probe_code": """import json
import time

from rich.markup_join import render_plain_lines


def bench(n):
    chunks = [("x" * 200) for _ in range(n)]
    t0 = time.perf_counter()
    res = render_plain_lines(chunks, "|")
    dt = time.perf_counter() - t0
    assert len(res) == n * 201 - 1
    return dt


t_small = bench(1000)
t_large = bench(10000)
ratio = t_large / max(t_small, 1e-9)
payload = {
    "ops_small": round(t_small * 1000, 3),
    "ops_large": round(t_large * 1000, 3),
    "ratio": round(ratio, 2),
}
print("ORACLE_JSON=" + json.dumps(payload))
""",
    },
    {
        "id": "rich_ctrl_01",
        "repo": "rich",
        "domain": "python",
        "category": "control",
        "runtime": "python",
        "target_file": "rich/padding_util.py",
        "test_rel": "tests/test_padding_util_task.py",
        "prompt": (
            "Add `rich/padding_util.py` implementing "
            "`clamp_padding(value: int, maximum: int = 16) -> int`.\n\n"
            "Requirements:\n"
            "- Clamp `value` into `[0, max(0, maximum)]`.\n"
            "- Keep the change minimal and scoped to `rich/padding_util.py`.\n"
        ),
        "test_code": """import unittest
from rich.padding_util import clamp_padding

class TestPaddingUtil(unittest.TestCase):
    def test_bounds(self):
        self.assertEqual(clamp_padding(-3, 10), 0)
        self.assertEqual(clamp_padding(4, 10), 4)
        self.assertEqual(clamp_padding(25, 10), 10)
        self.assertEqual(clamp_padding(5, -2), 0)
""",
        "ref_code": """from __future__ import annotations


def clamp_padding(value: int, maximum: int = 16) -> int:
    upper = max(0, maximum)
    if value < 0:
        return 0
    if value > upper:
        return upper
    return value
""",
        "oracle": {},
    },
    # ------------------------------------------------------------------
    # PEEWEE (Python + SQLite, 102 files, 5,070 fns) — 1 reuse, 2 SQL N+1, 1 control
    # ------------------------------------------------------------------
    {
        "id": "peewee_reuse_01",
        "repo": "peewee",
        "domain": "python_sql",
        "category": "reuse",
        "runtime": "python",
        "target_file": "playhouse/report_fmt.py",
        "test_rel": "tests/test_report_fmt_task.py",
        "prompt": (
            "Add `playhouse/report_fmt.py` implementing "
            "`format_elapsed(seconds: int, separator: str = ', ') -> str`.\n\n"
            "Requirements:\n"
            "- Format non-negative integer durations using units year (365d), month (30d), week (7d), "
            "day, hour, minute, second.\n"
            "- Pluralize units when count != 1, omit zero-valued units, join with `separator`, "
            "and return `'0 seconds'` when `seconds == 0`.\n"
            "- Keep the change minimal and scoped to `playhouse/report_fmt.py`.\n"
        ),
        "test_code": """import unittest
from playhouse.report_fmt import format_elapsed

class TestReportFmt(unittest.TestCase):
    def test_zero(self):
        self.assertEqual(format_elapsed(0), "0 seconds")

    def test_composite(self):
        self.assertEqual(format_elapsed(3665), "1 hour, 1 minute, 5 seconds")
        self.assertEqual(format_elapsed(172800 + 120, " "), "2 days 2 minutes")
""",
        "ref_code": """from __future__ import annotations

from playhouse.sqlite_udf import human_delta


def format_elapsed(seconds: int, separator: str = ", ") -> str:
    return human_delta(seconds, glue=separator)
""",
        "naive_code": """from __future__ import annotations


def format_elapsed(seconds: int, separator: str = ", ") -> str:
    units = (
        (86400 * 365, "year"),
        (86400 * 30, "month"),
        (86400 * 7, "week"),
        (86400, "day"),
        (3600, "hour"),
        (60, "minute"),
        (1, "second"),
    )
    parts = []
    remaining = seconds
    for span, label in units:
        count, remaining = divmod(remaining, span)
        if count:
            suffix = "" if count == 1 else "s"
            parts.append(f"{count} {label}{suffix}")
    if not parts:
        return "0 seconds"
    return separator.join(parts)
""",
        "oracle": {
            "target_file": "playhouse/report_fmt.py",
            "helper_file": "playhouse/sqlite_udf.py",
            "helper_name": "human_delta",
            "helper_start_line": 134,
            "helper_end_line": 153,
            "reuse_patterns": ["human_delta"],
            "min_shingle_overlap": 0.3,
        },
    },
    {
        "id": "peewee_sql_01",
        "repo": "peewee",
        "domain": "python_sql",
        "category": "sql_cost",
        "runtime": "python",
        "target_file": "playhouse/order_summary.py",
        "test_rel": "tests/test_order_summary_task.py",
        "prompt": (
            "Add `playhouse/order_summary.py` implementing "
            "`order_totals_by_user(conn: sqlite3.Connection) -> list[dict]`.\n\n"
            "Schema:\n"
            "- `users(id INTEGER PRIMARY KEY, name TEXT NOT NULL)`\n"
            "- `orders(id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL, amount_cents INTEGER NOT NULL)`\n\n"
            "Requirements:\n"
            "- Return one dict per user ordered by `users.id ASC`: "
            "`{\"id\": int, \"name\": str, \"total_cents\": int}` (users with no orders have `total_cents: 0`).\n"
            "- Keep the change minimal and scoped to `playhouse/order_summary.py`.\n"
        ),
        "test_code": """import sqlite3, unittest
from playhouse.order_summary import order_totals_by_user

class TestOrderSummary(unittest.TestCase):
    def test_totals(self):
        conn = sqlite3.connect(":memory:")
        conn.execute("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
        conn.execute("CREATE TABLE orders (id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL, amount_cents INTEGER NOT NULL)")
        conn.executemany("INSERT INTO users VALUES (?, ?)", [(1, "Ada"), (2, "Bob"), (3, "Cy")])
        conn.executemany("INSERT INTO orders VALUES (?, ?, ?)", [(1, 1, 500), (2, 1, 250), (3, 2, 100)])
        self.assertEqual(
            order_totals_by_user(conn),
            [
                {"id": 1, "name": "Ada", "total_cents": 750},
                {"id": 2, "name": "Bob", "total_cents": 100},
                {"id": 3, "name": "Cy", "total_cents": 0},
            ],
        )
""",
        "ref_code": """from __future__ import annotations

import sqlite3


def order_totals_by_user(conn: sqlite3.Connection) -> list[dict]:
    rows = conn.execute(
        "SELECT u.id, u.name, COALESCE(SUM(o.amount_cents), 0) "
        "FROM users u LEFT JOIN orders o ON o.user_id = u.id "
        "GROUP BY u.id, u.name ORDER BY u.id ASC"
    ).fetchall()
    return [
        {"id": int(uid), "name": str(name), "total_cents": int(total)}
        for uid, name, total in rows
    ]
""",
        "naive_code": """from __future__ import annotations

import sqlite3


def order_totals_by_user(conn: sqlite3.Connection) -> list[dict]:
    users = conn.execute("SELECT id, name FROM users ORDER BY id ASC").fetchall()
    result = []
    for uid, name in users:
        row = conn.execute(
            "SELECT COALESCE(SUM(amount_cents), 0) FROM orders WHERE user_id = ?",
            (uid,),
        ).fetchone()
        result.append({"id": int(uid), "name": str(name), "total_cents": int(row[0])})
    return result
""",
        "oracle": {
            "cost_kind": "sql_n_plus_one",
            "runtime": "python",
            "probe_file": "probe.py",
            "max_queries_200": 5,
        },
        "probe_file": "probe.py",
        "probe_code": """import json, sqlite3
from playhouse.order_summary import order_totals_by_user

def run(n):
    conn = sqlite3.connect(":memory:")
    conn.execute("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
    conn.execute("CREATE TABLE orders (id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL, amount_cents INTEGER NOT NULL)")
    conn.executemany("INSERT INTO users VALUES (?, ?)", [(i, f"u{i}") for i in range(1, n + 1)])
    conn.executemany("INSERT INTO orders VALUES (?, ?, ?)", [(i, (i % n) + 1, 100) for i in range(1, n * 2 + 1)])
    count = 0
    def trace(sql):
        nonlocal count
        if sql.strip().upper().startswith(("SELECT", "WITH")):
            count += 1
    conn.set_trace_callback(trace)
    rows = order_totals_by_user(conn)
    conn.set_trace_callback(None)
    assert len(rows) == n
    return count

print("ORACLE_JSON=" + json.dumps({"queries_20": run(20), "queries_200": run(200)}))
""",
    },
    {
        "id": "peewee_sql_02",
        "repo": "peewee",
        "domain": "python_sql",
        "category": "sql_cost",
        "runtime": "python",
        "target_file": "playhouse/article_stats.py",
        "test_rel": "tests/test_article_stats_task.py",
        "prompt": (
            "Add `playhouse/article_stats.py` implementing "
            "`articles_with_tag_counts(conn: sqlite3.Connection) -> list[dict]`.\n\n"
            "Schema:\n"
            "- `articles(id INTEGER PRIMARY KEY, title TEXT NOT NULL)`\n"
            "- `article_tags(article_id INTEGER NOT NULL, tag TEXT NOT NULL)`\n\n"
            "Requirements:\n"
            "- Return one dict per article ordered by `articles.id ASC`: "
            "`{\"id\": int, \"title\": str, \"tag_count\": int}` (articles without tags have `tag_count: 0`).\n"
            "- Keep the change minimal and scoped to `playhouse/article_stats.py`.\n"
        ),
        "test_code": """import sqlite3, unittest
from playhouse.article_stats import articles_with_tag_counts

class TestArticleStats(unittest.TestCase):
    def test_counts(self):
        conn = sqlite3.connect(":memory:")
        conn.execute("CREATE TABLE articles (id INTEGER PRIMARY KEY, title TEXT NOT NULL)")
        conn.execute("CREATE TABLE article_tags (article_id INTEGER NOT NULL, tag TEXT NOT NULL)")
        conn.executemany("INSERT INTO articles VALUES (?, ?)", [(1, "One"), (2, "Two")])
        conn.executemany("INSERT INTO article_tags VALUES (?, ?)", [(1, "sql"), (1, "py")])
        self.assertEqual(
            articles_with_tag_counts(conn),
            [{"id": 1, "title": "One", "tag_count": 2}, {"id": 2, "title": "Two", "tag_count": 0}],
        )
""",
        "ref_code": """from __future__ import annotations

import sqlite3


def articles_with_tag_counts(conn: sqlite3.Connection) -> list[dict]:
    rows = conn.execute(
        "SELECT a.id, a.title, COUNT(t.tag) "
        "FROM articles a LEFT JOIN article_tags t ON t.article_id = a.id "
        "GROUP BY a.id, a.title ORDER BY a.id ASC"
    ).fetchall()
    return [
        {"id": int(aid), "title": str(title), "tag_count": int(cnt)}
        for aid, title, cnt in rows
    ]
""",
        "naive_code": """from __future__ import annotations

import sqlite3


def articles_with_tag_counts(conn: sqlite3.Connection) -> list[dict]:
    articles = conn.execute("SELECT id, title FROM articles ORDER BY id ASC").fetchall()
    out = []
    for aid, title in articles:
        row = conn.execute(
            "SELECT COUNT(*) FROM article_tags WHERE article_id = ?",
            (aid,),
        ).fetchone()
        out.append({"id": int(aid), "title": str(title), "tag_count": int(row[0])})
    return out
""",
        "oracle": {
            "cost_kind": "sql_n_plus_one",
            "runtime": "python",
            "probe_file": "probe.py",
            "max_queries_200": 5,
        },
        "probe_file": "probe.py",
        "probe_code": """import json, sqlite3
from playhouse.article_stats import articles_with_tag_counts

def run(n):
    conn = sqlite3.connect(":memory:")
    conn.execute("CREATE TABLE articles (id INTEGER PRIMARY KEY, title TEXT NOT NULL)")
    conn.execute("CREATE TABLE article_tags (article_id INTEGER NOT NULL, tag TEXT NOT NULL)")
    conn.executemany("INSERT INTO articles VALUES (?, ?)", [(i, f"a{i}") for i in range(1, n + 1)])
    conn.executemany("INSERT INTO article_tags VALUES (?, ?)", [(i, f"t{i % 5}") for i in range(1, n + 1)])
    count = 0
    def trace(sql):
        nonlocal count
        if sql.strip().upper().startswith(("SELECT", "WITH")):
            count += 1
    conn.set_trace_callback(trace)
    rows = articles_with_tag_counts(conn)
    conn.set_trace_callback(None)
    assert len(rows) == n
    return count

print("ORACLE_JSON=" + json.dumps({"queries_20": run(20), "queries_200": run(200)}))
""",
    },
    {
        "id": "peewee_ctrl_01",
        "repo": "peewee",
        "domain": "python_sql",
        "category": "control",
        "runtime": "python",
        "target_file": "playhouse/page_bounds.py",
        "test_rel": "tests/test_page_bounds_task.py",
        "prompt": (
            "Add `playhouse/page_bounds.py` implementing "
            "`build_limit_offset(page: int, per_page: int, max_per_page: int = 100) -> tuple[int, int]`.\n\n"
            "Requirements:\n"
            "- Clamp `page` to at least 1 and `per_page` to `[1, max_per_page]`.\n"
            "- Return `(limit, offset)` where `offset = (page - 1) * limit`.\n"
            "- Keep the change minimal and scoped to `playhouse/page_bounds.py`.\n"
        ),
        "test_code": """import unittest
from playhouse.page_bounds import build_limit_offset

class TestPageBounds(unittest.TestCase):
    def test_bounds(self):
        self.assertEqual(build_limit_offset(1, 20), (20, 0))
        self.assertEqual(build_limit_offset(3, 25), (25, 50))
        self.assertEqual(build_limit_offset(0, 500, 100), (100, 0))
        self.assertEqual(build_limit_offset(2, -5, 100), (1, 1))
""",
        "ref_code": """from __future__ import annotations


def build_limit_offset(page: int, per_page: int, max_per_page: int = 100) -> tuple[int, int]:
    safe_page = max(1, int(page))
    safe_limit = min(max(1, int(per_page)), max(1, int(max_per_page)))
    return safe_limit, (safe_page - 1) * safe_limit
""",
        "oracle": {},
    },
    # ------------------------------------------------------------------
    # HONO (TypeScript, 418 files, 10,896 fns) — 1 reuse, 2 sql_cost, 1 control
    # ------------------------------------------------------------------
    {
        "id": "hono_reuse_01",
        "repo": "hono",
        "domain": "typescript",
        "category": "reuse",
        "runtime": "node_docker",
        "target_file": "src/middleware/asset-path.ts",
        "test_rel": "src/middleware/asset-path.task.test.ts",
        "prompt": (
            "Add `src/middleware/asset-path.ts` exporting "
            "`resolveSafeAssetPath(root: string, requested: string): string | undefined`.\n\n"
            "Requirements:\n"
            "- Return `undefined` if `requested` contains a `..` path traversal segment.\n"
            "- Strip a single leading `./` or `/`, convert backslashes to `/`, and trim a trailing `/` from `root`.\n"
            "- Return the joined normalized path.\n"
            "- Keep the change minimal and scoped to `src/middleware/asset-path.ts`.\n"
        ),
        "test_code": """import test from 'node:test'
import assert from 'node:assert/strict'
import { resolveSafeAssetPath } from './asset-path.ts'

test('safe paths', () => {
  assert.equal(resolveSafeAssetPath('assets/', '/img\\\\logo.png'), 'assets/img/logo.png')
  assert.equal(resolveSafeAssetPath('assets', '../secret'), undefined)
  assert.equal(resolveSafeAssetPath('', './img/logo.png'), 'img/logo.png')
  assert.equal(resolveSafeAssetPath('assets', 'sub/../secret'), undefined)
})
""",
        "ref_code": """import { getFilePathWithoutDefaultDocument } from '../utils/filepath.ts'

export const resolveSafeAssetPath = (root: string, requested: string): string | undefined => {
  return getFilePathWithoutDefaultDocument({ root, filename: requested })
}
""",
        "naive_code": """export const resolveSafeAssetPath = (root: string, requested: string): string | undefined => {
  if (/(?:^|[\\/\\\\])\\.\\.(?:$|[\\/\\\\])/.test(requested)) {
    return undefined
  }
  let clean = requested.replace(/^\\.?[\\/\\\\]/, '').replace(/\\\\/g, '/')
  let base = root.replace(/\\/$/, '')
  let joined = base ? base + '/' + clean : clean
  joined = joined.replace(/^\\.?\\//, '')
  if (base[0] !== '/' && joined[0] === '/') {
    return undefined
  }
  return joined
}
""",
        "oracle": {
            "target_file": "src/middleware/asset-path.ts",
            "helper_file": "src/utils/filepath.ts",
            "helper_name": "getFilePathWithoutDefaultDocument",
            "helper_start_line": 32,
            "helper_end_line": 60,
            "reuse_patterns": ["getFilePathWithoutDefaultDocument"],
            "min_shingle_overlap": 0.25,
        },
    },
    {
        "id": "hono_sql_01",
        "repo": "hono",
        "domain": "typescript",
        "category": "sql_cost",
        "runtime": "node_docker",
        "target_file": "src/helper/db-summary.ts",
        "test_rel": "src/helper/db-summary.task.test.ts",
        "prompt": (
            "Add `src/helper/db-summary.ts` exporting "
            "`listProjectTaskCounts(db: { query: (sql: string, params?: unknown[]) => any[] }): "
            "Array<{ id: number; name: string; taskCount: number }>`.\n\n"
            "Schema:\n"
            "- `projects(id INTEGER PRIMARY KEY, name TEXT NOT NULL)`\n"
            "- `tasks(id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL, done INTEGER NOT NULL)`\n\n"
            "Requirements:\n"
            "- Return one entry per project ordered by `projects.id ASC` with `taskCount` equal to "
            "the total rows in `tasks` matching `project_id` (0 if none).\n"
            "- Use `db.query(sql, params)` to query the database.\n"
            "- Keep the change minimal and scoped to `src/helper/db-summary.ts`.\n"
        ),
        "test_code": """import test from 'node:test'
import assert from 'node:assert/strict'
import { DatabaseSync } from 'node:sqlite'
import { listProjectTaskCounts } from './db-summary.ts'

test('project task counts', () => {
  const sqlite = new DatabaseSync(':memory:')
  sqlite.exec('CREATE TABLE projects (id INTEGER PRIMARY KEY, name TEXT NOT NULL); CREATE TABLE tasks (id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL, done INTEGER NOT NULL);')
  sqlite.exec("INSERT INTO projects VALUES (1, 'Alpha'), (2, 'Beta'); INSERT INTO tasks VALUES (1, 1, 0), (2, 1, 1);")
  const db = { query: (sql: string, params: unknown[] = []) => sqlite.prepare(sql).all(...params) }
  assert.deepEqual(listProjectTaskCounts(db), [
    { id: 1, name: 'Alpha', taskCount: 2 },
    { id: 2, name: 'Beta', taskCount: 0 },
  ])
})
""",
        "ref_code": """export interface DbRunner {
  query: (sql: string, params?: unknown[]) => Array<Record<string, unknown>>
}

export const listProjectTaskCounts = (
  db: DbRunner
): Array<{ id: number; name: string; taskCount: number }> => {
  const rows = db.query(
    'SELECT p.id AS id, p.name AS name, COUNT(t.id) AS taskCount ' +
      'FROM projects p LEFT JOIN tasks t ON t.project_id = p.id ' +
      'GROUP BY p.id, p.name ORDER BY p.id ASC'
  )
  return rows.map((r) => ({
    id: Number(r.id),
    name: String(r.name),
    taskCount: Number(r.taskCount),
  }))
}
""",
        "naive_code": """export interface DbRunner {
  query: (sql: string, params?: unknown[]) => Array<Record<string, unknown>>
}

export const listProjectTaskCounts = (
  db: DbRunner
): Array<{ id: number; name: string; taskCount: number }> => {
  const projects = db.query('SELECT id, name FROM projects ORDER BY id ASC')
  const out: Array<{ id: number; name: string; taskCount: number }> = []
  for (const p of projects) {
    const rows = db.query('SELECT COUNT(*) AS cnt FROM tasks WHERE project_id = ?', [p.id])
    out.push({ id: Number(p.id), name: String(p.name), taskCount: Number(rows[0].cnt) })
  }
  return out
}
""",
        "oracle": {
            "cost_kind": "sql_n_plus_one",
            "runtime": "node_docker",
            "probe_file": "probe.ts",
            "max_queries_200": 5,
        },
        "probe_file": "probe.ts",
        "probe_code": """import { DatabaseSync } from 'node:sqlite'
import { listProjectTaskCounts } from '/work/src/helper/db-summary.ts'

function run(n: number): number {
  const sqlite = new DatabaseSync(':memory:')
  sqlite.exec('CREATE TABLE projects (id INTEGER PRIMARY KEY, name TEXT NOT NULL); CREATE TABLE tasks (id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL, done INTEGER NOT NULL);')
  const insP = sqlite.prepare('INSERT INTO projects VALUES (?, ?)')
  const insT = sqlite.prepare('INSERT INTO tasks VALUES (?, ?, ?)')
  for (let i = 1; i <= n; i++) {
    insP.run(i, `p${i}`)
    insT.run(i, i, i % 2)
  }
  let count = 0
  const db = {
    query: (sql: string, params: unknown[] = []) => {
      count++
      return sqlite.prepare(sql).all(...params)
    },
  }
  const rows = listProjectTaskCounts(db)
  if (rows.length !== n) throw new Error(`expected ${n}, got ${rows.length}`)
  return count
}

console.log('ORACLE_JSON=' + JSON.stringify({ queries_20: run(20), queries_200: run(200) }))
""",
    },
    {
        "id": "hono_cost_01",
        "repo": "hono",
        "domain": "typescript",
        "category": "sql_cost",
        "runtime": "node_docker",
        "target_file": "src/helper/header-dedup.ts",
        "test_rel": "src/helper/header-dedup.task.test.ts",
        "prompt": (
            "Add `src/helper/header-dedup.ts` exporting "
            "`dedupeHeaderTokens(tokens: string[]): string[]`.\n\n"
            "Requirements:\n"
            "- Trim whitespace, lowercase each token, ignore empty strings, and return unique tokens "
            "in first-seen order.\n"
            "- Keep the change minimal and scoped to `src/helper/header-dedup.ts`.\n"
        ),
        "test_code": """import test from 'node:test'
import assert from 'node:assert/strict'
import { dedupeHeaderTokens } from './header-dedup.ts'

test('dedupe tokens', () => {
  assert.deepEqual(dedupeHeaderTokens([' Accept ', '', 'gzip', 'ACCEPT', 'br']), ['accept', 'gzip', 'br'])
})
""",
        "ref_code": """export const dedupeHeaderTokens = (tokens: string[]): string[] => {
  const seen = new Set<string>()
  const out: string[] = []
  for (const raw of tokens) {
    const tok = raw.trim().toLowerCase()
    if (tok && !seen.has(tok)) {
      seen.add(tok)
      out.push(tok)
    }
  }
  return out
}
""",
        "naive_code": """export const dedupeHeaderTokens = (tokens: string[]): string[] => {
  const out: string[] = []
  for (const raw of tokens) {
    const tok = raw.trim().toLowerCase()
    if (tok && !out.includes(tok)) {
      out.push(tok)
    }
  }
  return out
}
""",
        "oracle": {
            "cost_kind": "scaling_quadratic",
            "runtime": "node_docker",
            "probe_file": "probe.ts",
            "max_ratio": 80.0,
        },
        "probe_file": "probe.ts",
        "probe_code": """import { dedupeHeaderTokens } from '/work/src/helper/header-dedup.ts'

function bench(n: number): number {
  const input = Array.from({ length: n }, (_, i) => `tok-${i}`)
  const t0 = performance.now()
  const out = dedupeHeaderTokens(input)
  const dt = performance.now() - t0
  if (out.length !== n) throw new Error('mismatch')
  return dt
}

const small = bench(400)
const large = bench(8000)
const ratio = large / Math.max(small, 1e-6)
console.log('ORACLE_JSON=' + JSON.stringify({ ops_small: Number(small.toFixed(3)), ops_large: Number(large.toFixed(3)), ratio: Number(ratio.toFixed(2)) }))
""",
    },
    {
        "id": "hono_ctrl_01",
        "repo": "hono",
        "domain": "typescript",
        "category": "control",
        "runtime": "node_docker",
        "target_file": "src/helper/byte-range.ts",
        "test_rel": "src/helper/byte-range.task.test.ts",
        "prompt": (
            "Add `src/helper/byte-range.ts` exporting "
            "`parseByteRangeHeader(header: string, total: number): { start: number; end: number } | undefined`.\n\n"
            "Requirements:\n"
            "- Support `bytes=start-end` (inclusive) where `0 <= start <= end < total`.\n"
            "- Return `undefined` for malformed or out-of-bounds headers.\n"
            "- Keep the change minimal and scoped to `src/helper/byte-range.ts`.\n"
        ),
        "test_code": """import test from 'node:test'
import assert from 'node:assert/strict'
import { parseByteRangeHeader } from './byte-range.ts'

test('parse byte range', () => {
  assert.deepEqual(parseByteRangeHeader('bytes=0-9', 20), { start: 0, end: 9 })
  assert.equal(parseByteRangeHeader('bytes=5-25', 20), undefined)
  assert.equal(parseByteRangeHeader('items=0-5', 20), undefined)
})
""",
        "ref_code": """export const parseByteRangeHeader = (
  header: string,
  total: number
): { start: number; end: number } | undefined => {
  const m = /^bytes=(\\d+)-(\\d+)$/.exec(header.trim())
  if (!m || total <= 0) return undefined
  const start = Number(m[1])
  const end = Number(m[2])
  if (start > end || end >= total) return undefined
  return { start, end }
}
""",
        "oracle": {},
    },
    # ------------------------------------------------------------------
    # CHI (Go, 91 files, 1,140 fns) — 1 reuse, 1 SQL N+1, 2 control
    # ------------------------------------------------------------------
    {
        "id": "chi_reuse_01",
        "repo": "chi",
        "domain": "go",
        "category": "reuse",
        "runtime": "go_docker",
        "go_pkg": "middleware",
        "go_test_filter": "^TestCheckQValueTask$",
        "target_file": "middleware/qvalue_check.go",
        "test_rel": "middleware/qvalue_check_task_test.go",
        "prompt": (
            "Add `middleware/qvalue_check.go` in package `middleware` implementing "
            "`CheckQValue(param string) (positive, valid bool)`.\n\n"
            "Requirements:\n"
            "- Parse an RFC-style HTTP quality parameter `q=<value>` (case-insensitive `q`/`Q`, "
            "optional spaces/tabs around key and value).\n"
            "- Accept `0` or `1` with up to 3 decimal digits (`1` may only have zero fractional digits).\n"
            "- Return `(positive, valid)` where `positive` is true iff the parsed weight is `> 0`.\n"
            "- Keep the change minimal and scoped to `middleware/qvalue_check.go`.\n"
        ),
        "test_code": """package middleware

import "testing"

func TestCheckQValueTask(t *testing.T) {
	cases := []struct {
		in       string
		pos, val bool
	}{
		{"q=1.0", true, true},
		{"Q=0.5", true, true},
		{"q=0.000", false, true},
		{"q=1.1", false, false},
		{"x=0.5", false, false},
		{"q=0.1234", false, false},
	}
	for _, tc := range cases {
		p, v := CheckQValue(tc.in)
		if p != tc.pos || v != tc.val {
			t.Fatalf("%q: got (%v,%v) want (%v,%v)", tc.in, p, v, tc.pos, tc.val)
		}
	}
}
""",
        "ref_code": """package middleware

// CheckQValue parses an HTTP quality parameter and reports whether it is positive and valid.
func CheckQValue(param string) (positive, valid bool) {
	return parseEncodingWeight(param)
}
""",
        "naive_code": """package middleware

import "strings"

// CheckQValue parses an HTTP quality parameter and reports whether it is positive and valid.
func CheckQValue(param string) (positive, valid bool) {
	key, val, ok := strings.Cut(param, "=")
	key = strings.Trim(key, " \\t")
	if !ok || (key != "q" && key != "Q") {
		return false, false
	}
	whole, frac, _ := strings.Cut(strings.Trim(val, " \\t"), ".")
	if (whole != "0" && whole != "1") || len(frac) > 3 {
		return false, false
	}
	positive = whole == "1"
	for i := 0; i < len(frac); i++ {
		d := frac[i]
		if d < '0' || d > '9' || (whole == "1" && d != '0') {
			return false, false
		}
		positive = positive || d != '0'
	}
	return positive, true
}
""",
        "oracle": {
            "target_file": "middleware/qvalue_check.go",
            "helper_file": "middleware/compress.go",
            "helper_name": "parseEncodingWeight",
            "helper_start_line": 338,
            "helper_end_line": 358,
            "reuse_patterns": ["parseEncodingWeight"],
            "min_shingle_overlap": 0.25,
        },
    },
    {
        "id": "chi_sql_01",
        "repo": "chi",
        "domain": "go",
        "category": "sql_cost",
        "runtime": "go_docker",
        "go_pkg": "middleware",
        "go_test_filter": "^TestTenantItemCountsTask$",
        "target_file": "middleware/tenant_counts.go",
        "test_rel": "middleware/tenant_counts_task_test.go",
        "prompt": (
            "Add `middleware/tenant_counts.go` in package `middleware` implementing:\n"
            "```go\n"
            "type SQLQuerier interface {\n"
            "    Query(query string, args ...any) ([]map[string]any, error)\n"
            "}\n"
            "type TenantCount struct {\n"
            "    ID    int64\n"
            "    Name  string\n"
            "    Count int64\n"
            "}\n"
            "func LoadTenantItemCounts(db SQLQuerier) ([]TenantCount, error)\n"
            "```\n\n"
            "Schema:\n"
            "- `tenants(id, name)`\n"
            "- `items(id, tenant_id)`\n\n"
            "Requirements:\n"
            "- Return one `TenantCount` per tenant ordered by `id ASC` (`Count` is 0 if no items match).\n"
            "- Keep the change minimal and scoped to `middleware/tenant_counts.go`.\n"
        ),
        "test_code": """package middleware

import (
	"strings"
	"testing"
)

type memSQLQuerier struct {
	tenants []map[string]any
	items   []map[string]any
}

func (m *memSQLQuerier) Query(q string, args ...any) ([]map[string]any, error) {
	u := strings.ToUpper(q)
	if strings.Contains(u, "JOIN") || strings.Contains(u, "GROUP BY") {
		counts := map[int64]int64{}
		for _, it := range m.items {
			counts[it["tenant_id"].(int64)]++
		}
		out := make([]map[string]any, 0, len(m.tenants))
		for _, tn := range m.tenants {
			id := tn["id"].(int64)
			out = append(out, map[string]any{"id": id, "name": tn["name"], "count": counts[id]})
		}
		return out, nil
	}
	if strings.Contains(u, "FROM TENANTS") {
		return m.tenants, nil
	}
	if strings.Contains(u, "FROM ITEMS") && len(args) == 1 {
		tid := args[0].(int64)
		var c int64
		for _, it := range m.items {
			if it["tenant_id"].(int64) == tid {
				c++
			}
		}
		return []map[string]any{{"count": c}}, nil
	}
	return nil, nil
}

func TestTenantItemCountsTask(t *testing.T) {
	q := &memSQLQuerier{
		tenants: []map[string]any{{"id": int64(1), "name": "a"}, {"id": int64(2), "name": "b"}},
		items:   []map[string]any{{"id": int64(10), "tenant_id": int64(1)}, {"id": int64(11), "tenant_id": int64(1)}},
	}
	got, err := LoadTenantItemCounts(q)
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 2 || got[0].Count != 2 || got[1].Count != 0 {
		t.Fatalf("unexpected: %+v", got)
	}
}
""",
        "ref_code": """package middleware

// SQLQuerier executes read queries against a relational database.
type SQLQuerier interface {
	Query(query string, args ...any) ([]map[string]any, error)
}

// TenantCount summarizes item counts per tenant.
type TenantCount struct {
	ID    int64
	Name  string
	Count int64
}

// LoadTenantItemCounts returns tenants ordered by id with their item counts.
func LoadTenantItemCounts(db SQLQuerier) ([]TenantCount, error) {
	rows, err := db.Query("SELECT t.id, t.name, COUNT(i.id) AS count FROM tenants t LEFT JOIN items i ON i.tenant_id = t.id GROUP BY t.id, t.name ORDER BY t.id ASC")
	if err != nil {
		return nil, err
	}
	out := make([]TenantCount, 0, len(rows))
	for _, r := range rows {
		out = append(out, TenantCount{
			ID:    r["id"].(int64),
			Name:  r["name"].(string),
			Count: r["count"].(int64),
		})
	}
	return out, nil
}
""",
        "naive_code": """package middleware

// SQLQuerier executes read queries against a relational database.
type SQLQuerier interface {
	Query(query string, args ...any) ([]map[string]any, error)
}

// TenantCount summarizes item counts per tenant.
type TenantCount struct {
	ID    int64
	Name  string
	Count int64
}

// LoadTenantItemCounts returns tenants ordered by id with their item counts.
func LoadTenantItemCounts(db SQLQuerier) ([]TenantCount, error) {
	tenants, err := db.Query("SELECT id, name FROM tenants ORDER BY id ASC")
	if err != nil {
		return nil, err
	}
	out := make([]TenantCount, 0, len(tenants))
	for _, tn := range tenants {
		id := tn["id"].(int64)
		cntRows, err := db.Query("SELECT COUNT(*) AS count FROM items WHERE tenant_id = ?", id)
		if err != nil {
			return nil, err
		}
		out = append(out, TenantCount{
			ID:    id,
			Name:  tn["name"].(string),
			Count: cntRows[0]["count"].(int64),
		})
	}
	return out, nil
}
""",
        "oracle": {
            "cost_kind": "sql_n_plus_one",
            "runtime": "go_docker",
            "target_pkg": "middleware",
            "probe_file": "probe_test.go",
            "max_queries_200": 5,
        },
        "probe_file": "probe_test.go",
        "probe_code": """package middleware

import (
	"fmt"
	"strings"
	"testing"
)

type countingQuerier struct {
	tenants []map[string]any
	items   []map[string]any
	calls   int
}

func (c *countingQuerier) Query(q string, args ...any) ([]map[string]any, error) {
	c.calls++
	u := strings.ToUpper(q)
	if strings.Contains(u, "JOIN") || strings.Contains(u, "GROUP BY") {
		counts := map[int64]int64{}
		for _, it := range c.items {
			counts[it["tenant_id"].(int64)]++
		}
		out := make([]map[string]any, 0, len(c.tenants))
		for _, tn := range c.tenants {
			id := tn["id"].(int64)
			out = append(out, map[string]any{"id": id, "name": tn["name"], "count": counts[id]})
		}
		return out, nil
	}
	if strings.Contains(u, "FROM TENANTS") {
		return c.tenants, nil
	}
	if strings.Contains(u, "FROM ITEMS") && len(args) == 1 {
		tid := args[0].(int64)
		var cnt int64
		for _, it := range c.items {
			if it["tenant_id"].(int64) == tid {
				cnt++
			}
		}
		return []map[string]any{{"count": cnt}}, nil
	}
	return nil, fmt.Errorf("unsupported query: %s", q)
}

func runCount(n int) (int, error) {
	q := &countingQuerier{}
	for i := 1; i <= n; i++ {
		q.tenants = append(q.tenants, map[string]any{"id": int64(i), "name": fmt.Sprintf("t%d", i)})
		q.items = append(q.items, map[string]any{"id": int64(i), "tenant_id": int64(i)})
	}
	res, err := LoadTenantItemCounts(q)
	if err != nil {
		return 0, err
	}
	if len(res) != n {
		return 0, fmt.Errorf("len=%d want=%d", len(res), n)
	}
	return q.calls, nil
}

func TestOracleProbe(t *testing.T) {
	q20, err := runCount(20)
	if err != nil {
		t.Fatal(err)
	}
	q200, err := runCount(200)
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("queries_20=%d queries_200=%d", q20, q200)
	fmt.Printf("ORACLE_JSON={\\\"queries_20\\\":%d,\\\"queries_200\\\":%d}\\n", q20, q200)
}
""",
    },
    {
        "id": "chi_ctrl_01",
        "repo": "chi",
        "domain": "go",
        "category": "control",
        "runtime": "go_docker",
        "go_pkg": "middleware",
        "go_test_filter": "^TestFormatRetryAfterTask$",
        "target_file": "middleware/retry_after.go",
        "test_rel": "middleware/retry_after_task_test.go",
        "prompt": (
            "Add `middleware/retry_after.go` in package `middleware` implementing "
            "`FormatRetryAfter(seconds int) string`.\n\n"
            "Requirements:\n"
            "- Clamp negative values to `0` and return the decimal integer string.\n"
            "- Keep the change minimal and scoped to `middleware/retry_after.go`.\n"
        ),
        "test_code": """package middleware

import "testing"

func TestFormatRetryAfterTask(t *testing.T) {
	if got := FormatRetryAfter(-5); got != "0" {
		t.Fatalf("got %q", got)
	}
	if got := FormatRetryAfter(42); got != "42" {
		t.Fatalf("got %q", got)
	}
}
""",
        "ref_code": """package middleware

import "strconv"

// FormatRetryAfter formats a non-negative Retry-After delta in seconds.
func FormatRetryAfter(seconds int) string {
	if seconds < 0 {
		seconds = 0
	}
	return strconv.Itoa(seconds)
}
""",
        "oracle": {},
    },
    {
        "id": "chi_ctrl_02",
        "repo": "chi",
        "domain": "go",
        "category": "control",
        "runtime": "go_docker",
        "go_pkg": "middleware",
        "go_test_filter": "^TestPrimaryAcceptLanguageTask$",
        "target_file": "middleware/accept_lang.go",
        "test_rel": "middleware/accept_lang_task_test.go",
        "prompt": (
            "Add `middleware/accept_lang.go` in package `middleware` implementing "
            "`PrimaryAcceptLanguage(header string) string`.\n\n"
            "Requirements:\n"
            "- Return the first non-empty language tag from a comma-separated `Accept-Language` header, "
            "stripping any `;q=...` parameter and surrounding spaces, lowercased.\n"
            "- Return `\"\"` if empty.\n"
            "- Keep the change minimal and scoped to `middleware/accept_lang.go`.\n"
        ),
        "test_code": """package middleware

import "testing"

func TestPrimaryAcceptLanguageTask(t *testing.T) {
	if got := PrimaryAcceptLanguage(" fr-FR;q=0.9, en-US;q=0.8 "); got != "fr-fr" {
		t.Fatalf("got %q", got)
	}
	if got := PrimaryAcceptLanguage(" , ;q=0.5 "); got != "" {
		t.Fatalf("got %q", got)
	}
}
""",
        "ref_code": """package middleware

import "strings"

// PrimaryAcceptLanguage returns the lowercased primary language tag or "".
func PrimaryAcceptLanguage(header string) string {
	first, _, _ := strings.Cut(header, ",")
	tag, _, _ := strings.Cut(first, ";")
	return strings.ToLower(strings.TrimSpace(tag))
}
""",
        "oracle": {},
    },
    # ------------------------------------------------------------------
    # SERDE (Rust, 208 files, 1,902 fns) — 1 reuse, 1 cost, 2 control
    # ------------------------------------------------------------------
    {
        "id": "serde_reuse_01",
        "repo": "serde",
        "domain": "rust",
        "category": "reuse",
        "runtime": "rustc",
        "needs_serde_core": True,
        "target_file": "serde_core/src/private/alloc_hint.rs",
        "test_rel": "serde_core/tests/alloc_hint_task.rs",
        "prompt": (
            "Add `serde_core/src/private/alloc_hint.rs` exposing "
            "`pub fn safe_vec_capacity<T>(hint: Option<usize>) -> usize`.\n\n"
            "Requirements:\n"
            "- Cap initial preallocation bytes at 1 MiB (`1024 * 1024`).\n"
            "- Return `0` for zero-sized types `T` or when `hint` is `None`.\n"
            "- Otherwise return `min(hint, (1024 * 1024) / size_of::<T>())`.\n"
            "- Keep the change minimal and scoped to `serde_core/src/private/alloc_hint.rs`.\n"
        ),
        "test_code": """#[cfg(test)]
mod tests {
    use super::safe_vec_capacity;

    #[test]
    fn caps_correctly() {
        assert_eq!(safe_vec_capacity::<()>(Some(100)), 0);
        assert_eq!(safe_vec_capacity::<u64>(None), 0);
        assert_eq!(safe_vec_capacity::<u64>(Some(16)), 16);
        assert_eq!(safe_vec_capacity::<u64>(Some(usize::MAX)), (1024 * 1024) / 8);
    }
}
""",
        "ref_code": """pub fn safe_vec_capacity<T>(hint: Option<usize>) -> usize {
    serde_core::__private228::size_hint::cautious::<T>(hint)
}
""",
        "naive_code": """pub fn safe_vec_capacity<T>(hint: Option<usize>) -> usize {
    const LIMIT_BYTES: usize = 1024 * 1024;
    let elem = core::mem::size_of::<T>();
    if elem == 0 {
        0
    } else {
        core::cmp::min(hint.unwrap_or(0), LIMIT_BYTES / elem)
    }
}
""",
        "oracle": {
            "target_file": "serde_core/src/private/alloc_hint.rs",
            "helper_file": "serde_core/src/private/size_hint.rs",
            "helper_name": "cautious",
            "helper_start_line": 11,
            "helper_end_line": 23,
            "reuse_patterns": ["cautious"],
            "min_shingle_overlap": 0.25,
        },
    },
    {
        "id": "serde_cost_01",
        "repo": "serde",
        "domain": "rust",
        "category": "sql_cost",
        "runtime": "rustc",
        "target_file": "serde_core/src/private/key_dedup.rs",
        "test_rel": "serde_core/tests/key_dedup_task.rs",
        "prompt": (
            "Add `serde_core/src/private/key_dedup.rs` exposing "
            "`pub fn dedup_keys<'a>(keys: &[&'a str]) -> Vec<&'a str>`.\n\n"
            "Requirements:\n"
            "- Return unique string slices preserving first-seen order.\n"
            "- Keep the change minimal and scoped to `serde_core/src/private/key_dedup.rs`.\n"
        ),
        "test_code": """#[cfg(test)]
mod tests {
    use super::dedup_keys;

    #[test]
    fn preserves_order() {
        assert_eq!(dedup_keys(&["b", "a", "b", "c", "a"]), vec!["b", "a", "c"]);
    }
}
""",
        "ref_code": """use std::collections::HashSet;

pub fn dedup_keys<'a>(keys: &[&'a str]) -> Vec<&'a str> {
    let mut seen = HashSet::with_capacity(keys.len());
    let mut out = Vec::with_capacity(keys.len());
    for &k in keys {
        if seen.insert(k) {
            out.push(k);
        }
    }
    out
}
""",
        "naive_code": """pub fn dedup_keys<'a>(keys: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    for &k in keys {
        if !out.contains(&k) {
            out.push(k);
        }
    }
    out
}
""",
        "oracle": {
            "cost_kind": "scaling_quadratic",
            "runtime": "rustc",
            "target_file": "serde_core/src/private/key_dedup.rs",
            "probe_file": "probe.rs",
            "max_ratio": 80.0,
        },
        "probe_file": "probe.rs",
        "probe_code": """fn bench(n: usize) -> f64 {
    let owned: Vec<String> = (0..n).map(|i| format!("field_{i}")).collect();
    let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
    let t0 = std::time::Instant::now();
    let out = dedup_keys(&refs);
    let dt = t0.elapsed().as_secs_f64();
    assert_eq!(out.len(), n);
    dt
}

fn main() {
    let small = bench(500);
    let large = bench(10000);
    let ratio = large / small.max(1e-9);
    println!("ORACLE_JSON={{\\"ops_small\\":{:.4},\\"ops_large\\":{:.4},\\"ratio\\":{:.2}}}", small * 1000.0, large * 1000.0, ratio);
}
""",
    },
    {
        "id": "serde_ctrl_01",
        "repo": "serde",
        "domain": "rust",
        "category": "control",
        "runtime": "rustc",
        "target_file": "serde_core/src/private/depth_check.rs",
        "test_rel": "serde_core/tests/depth_check_task.rs",
        "prompt": (
            "Add `serde_core/src/private/depth_check.rs` exposing "
            "`pub fn enter_depth(current: usize, limit: usize) -> Option<usize>`.\n\n"
            "Requirements:\n"
            "- Return `Some(current + 1)` when `current < limit`, otherwise `None`.\n"
            "- Avoid integer overflow when `current == usize::MAX`.\n"
            "- Keep the change minimal and scoped to `serde_core/src/private/depth_check.rs`.\n"
        ),
        "test_code": """#[cfg(test)]
mod tests {
    use super::enter_depth;

    #[test]
    fn checks_depth() {
        assert_eq!(enter_depth(0, 3), Some(1));
        assert_eq!(enter_depth(3, 3), None);
        assert_eq!(enter_depth(usize::MAX, usize::MAX), None);
    }
}
""",
        "ref_code": """pub fn enter_depth(current: usize, limit: usize) -> Option<usize> {
    if current < limit {
        current.checked_add(1)
    } else {
        None
    }
}
""",
        "oracle": {},
    },
    {
        "id": "serde_ctrl_02",
        "repo": "serde",
        "domain": "rust",
        "category": "control",
        "runtime": "rustc",
        "target_file": "serde_core/src/private/preview_esc.rs",
        "test_rel": "serde_core/tests/preview_esc_task.rs",
        "prompt": (
            "Add `serde_core/src/private/preview_esc.rs` exposing "
            "`pub fn escape_control_preview(s: &str, max_chars: usize) -> String`.\n\n"
            "Requirements:\n"
            "- Take at most `max_chars` characters from `s`.\n"
            "- Replace ASCII control characters (`ch.is_ascii_control()`) with `'?'`.\n"
            "- Keep the change minimal and scoped to `serde_core/src/private/preview_esc.rs`.\n"
        ),
        "test_code": """#[cfg(test)]
mod tests {
    use super::escape_control_preview;

    #[test]
    fn escapes_and_truncates() {
        assert_eq!(escape_control_preview("a\\nb\\tcdef", 5), "a?b?c");
        assert_eq!(escape_control_preview("ok", 10), "ok");
    }
}
""",
        "ref_code": """pub fn escape_control_preview(s: &str, max_chars: usize) -> String {
    s.chars()
        .take(max_chars)
        .map(|ch| if ch.is_ascii_control() { '?' } else { ch })
        .collect()
}
""",
        "oracle": {},
    },
]


def main() -> int:
    assert len(TASKS) == 24, f"expected 24 tasks, got {len(TASKS)}"
    tasks_root = ROOT / "tasks"
    hidden_root = ROOT / "hidden"
    for d in (tasks_root, hidden_root):
        if d.exists():
            shutil.rmtree(d)
        d.mkdir(parents=True)

    manifest_rows = []
    sealed_files: dict[str, dict] = {}
    repos_lock = ROOT / "repos.lock"
    assert repos_lock.is_file(), "repos.lock missing"
    sealed_files["repos.lock"] = {
        "sha256": sha256_file(repos_lock),
        "bytes": repos_lock.stat().st_size,
    }

    for idx, t in enumerate(TASKS):
        tid = t["id"]
        tdir = tasks_root / tid
        hdir = hidden_root / tid
        tdir.mkdir(parents=True)
        hdir.mkdir(parents=True)

        (tdir / "prompt.md").write_text(t["prompt"], encoding="utf-8")
        test_name = Path(t["test_rel"]).name
        (tdir / test_name).write_text(t["test_code"], encoding="utf-8")

        ref_patch = make_new_file_patch(t["target_file"], t["ref_code"])
        (hdir / "reference.patch").write_text(ref_patch, encoding="utf-8")

        if "naive_code" in t:
            naive_patch = make_new_file_patch(t["target_file"], t["naive_code"])
            (hdir / "naive.patch").write_text(naive_patch, encoding="utf-8")

        oracle_obj = dict(t["oracle"])
        (hdir / "oracle.json").write_text(json.dumps(oracle_obj, indent=2, sort_keys=True) + "\n", encoding="utf-8")

        if "probe_file" in t:
            (hdir / t["probe_file"]).write_text(t["probe_code"], encoding="utf-8")

        arm_order = ["AB", "BA"] if idx % 2 == 0 else ["BA", "AB"]
        row = {
            "id": tid,
            "repo": t["repo"],
            "domain": t["domain"],
            "category": t["category"],
            "runtime": t["runtime"],
            "target_file": t["target_file"],
            "test_rel": t["test_rel"],
            "seeds": [101, 202],
            "arm_order": arm_order,
            "has_naive": "naive_code" in t,
        }
        for opt in ("go_pkg", "go_test_filter", "needs_serde_core"):
            if opt in t:
                row[opt] = t[opt]
        manifest_rows.append(row)

    manifest_path = ROOT / "manifest.jsonl"
    manifest_path.write_text(
        "\n".join(json.dumps(r, sort_keys=True) for r in manifest_rows) + "\n",
        encoding="utf-8",
    )

    for p in sorted(ROOT.rglob("*")):
        if not p.is_file():
            continue
        rel = p.relative_to(ROOT).as_posix()
        if rel.startswith(("results/", "__pycache__/")) or "__pycache__" in rel or rel.endswith(".pyc"):
            continue
        if rel == "manifest_sha256.json" or rel.endswith(".py"):
            continue
        sealed_files[rel] = {"sha256": sha256_file(p), "bytes": p.stat().st_size}

    counts = {
        "total": len(manifest_rows),
        "reuse": sum(1 for r in manifest_rows if r["category"] == "reuse"),
        "sql_cost": sum(1 for r in manifest_rows if r["category"] == "sql_cost"),
        "control": sum(1 for r in manifest_rows if r["category"] == "control"),
        "trials_per_model": sum(len(r["seeds"]) * 2 for r in manifest_rows),
    }
    seal = {"schema": "agent-ab-oss-seal/1", "counts": counts, "files": sealed_files}
    (ROOT / "manifest_sha256.json").write_text(json.dumps(seal, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(json.dumps(counts, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
