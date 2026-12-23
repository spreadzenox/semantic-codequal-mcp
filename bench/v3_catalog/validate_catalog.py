#!/usr/bin/env python3
"""Strict standalone validator for the V3 declarative cost catalogs.

Stdlib only: tomllib, re, json, pathlib, hashlib, sys.
Run without arguments to validate all 13 catalogs and write
bench/v3_catalog/catalog_summary.json.  Run with --self-test to execute the
negative validator tests without touching the repository catalogs.
"""

from __future__ import annotations

import hashlib
import json
import re
import sys
import tomllib
from pathlib import Path

CATALOG_DIR = Path(__file__).resolve().parents[2] / "crates" / "sci-cost" / "catalog"
SUMMARY_PATH = Path(__file__).resolve().parent / "catalog_summary.json"

EXPECTED_FILES = [
    "database_sql.toml",
    "ecmascript.toml",
    "go.toml",
    "http.toml",
    "numpy.toml",
    "pandas.toml",
    "polars.toml",
    "prisma.toml",
    "psycopg2.toml",
    "python312.toml",
    "rust.toml",
    "sqlalchemy.toml",
    "typeorm.toml",
]

TOP_LEVEL_KEYS = {"schema", "language", "package", "versions", "entry"}
ENTRY_KEYS = {
    "id",
    "symbol",
    "receiver",
    "bind",
    "source",
    "preconditions",
    "kind",
    "result",
    "retained",
    "cost",
}
COST_KEYS = {
    "cpu_ops",
    "peak_ram_bytes",
    "alloc_volume_bytes",
    "db_roundtrips",
    "http_roundtrips",
    "sql_rows_scanned",
}
KINDS = {"upper", "estimate"}
RESULTS = {"scalar", "materialized", "view", "stream", "plan", "effect"}
FORBIDDEN_TERMS = ("sellia", "bemind", "e8d", "outils_de_test")

IDENT_RE = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")
ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
SEMVER_CMP_RE = re.compile(r"^(>=|<=|>|<)(\d+)\.(\d+)\.(\d+)$")
BIND_RE = re.compile(
    r"^(?:len\(arg\d+\)|rows\(arg\d+\)|cols\(arg\d+\)|width\(arg\d+\)|"
    r"kw\([A-Za-z_][A-Za-z0-9_]*\)|result_rows|payload_bytes|trip_count)$"
)
EXACT_TYPE_RE = re.compile(
    r"^exact_type\((arg\d+|receiver|result),([A-Za-z_][A-Za-z0-9_.]*)\)$"
)
BOUND_PRED_RE = re.compile(
    r"^(le|gt)\(([A-Za-z_][A-Za-z0-9_]*),(-?\d+)\)$"
)
FLAG_RE = re.compile(r"^flag\(([A-Za-z_][A-Za-z0-9_]*),(true|false)\)$")
URL_RE = re.compile(r"^https://[A-Za-z0-9.-]+\.[A-Za-z]{2,}(?::\d+)?/[^\s]*$")
RESERVED_IDENTS = {"max", "log2", "unknown"}


class ValidationError(Exception):
    pass


# ---------------------------------------------------------------------------
# Closed expression grammar: recursive-descent parser
# Grammar:
#   expr    := term (('+' | '-') term)*
#   term    := unary (('*' | '/') unary)*
#   unary   := ('+' | '-') unary | power
#   power   := primary ('^' signed_int)?
#   primary := INT | IDENT | '(' expr ')' | 'max(' expr (',' expr)* ')'
#            | 'log2(' expr ')' | 'unknown'
# Signed integer exponents are a single optional sign followed by digits.
# Floats, unknown symbols, empty max(), trailing tokens and `unknown` inside a
# compound expression are rejected.
# ---------------------------------------------------------------------------


def _tokenize(text: str):
    tokens = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if ch.isspace():
            i += 1
            continue
        if ch.isdigit():
            j = i
            while j < n and text[j].isdigit():
                j += 1
            if j < n and text[j] == ".":
                raise ValidationError(f"floating literal is not allowed in {text!r}")
            if j < n and text[j] in "eE":
                raise ValidationError(f"floating/scientific literal is not allowed in {text!r}")
            if j < n and (text[j].isalpha() or text[j] == "_"):
                raise ValidationError(f"invalid juxtaposition of number and identifier in {text!r}")
            if j - i > 1 and text[i] == "0":
                raise ValidationError(f"leading zero in integer literal in {text!r}")
            tokens.append(("INT", int(text[i:j]), i))
            i = j
            continue
        if ch.isalpha() or ch == "_":
            j = i
            while j < n and (text[j].isalnum() or text[j] == "_"):
                j += 1
            tokens.append(("IDENT", text[i:j], i))
            i = j
            continue
        if ch in "+-*/^(),":
            tokens.append((ch, ch, i))
            i += 1
            continue
        raise ValidationError(f"unexpected character {ch!r} in expression {text!r}")
    tokens.append(("EOF", "", n))
    return tokens


class _Parser:
    def __init__(self, text: str, bound_vars: set):
        self.text = text
        self.tokens = _tokenize(text)
        self.pos = 0
        self.bound_vars = bound_vars

    def peek(self):
        return self.tokens[self.pos]

    def take(self, kind=None, value=None):
        tok = self.tokens[self.pos]
        if kind is not None and tok[0] != kind:
            raise ValidationError(
                f"expected {kind!r} but found {tok[1]!r} in expression {self.text!r}"
            )
        if value is not None and tok[1] != value:
            raise ValidationError(
                f"expected {value!r} but found {tok[1]!r} in expression {self.text!r}"
            )
        self.pos += 1
        return tok

    def parse(self):
        if self.peek()[0] == "EOF":
            raise ValidationError("empty expression is not allowed")
        node = self.parse_expr()
        if self.peek()[0] != "EOF":
            raise ValidationError(
                f"trailing token {self.peek()[1]!r} in expression {self.text!r}"
            )
        if node != ("unknown",) and self._contains_unknown(node):
            raise ValidationError(
                f"'unknown' must stand alone, not inside a compound expression: {self.text!r}"
            )
        return node

    def _contains_unknown(self, node):
        tag = node[0]
        if tag == "unknown":
            return True
        if tag in ("int", "var"):
            return False
        if tag in ("neg", "pow", "log2"):
            return self._contains_unknown(node[1]) if tag != "pow" else self._contains_unknown(node[1])
        if tag == "bin":
            return self._contains_unknown(node[2]) or self._contains_unknown(node[3])
        if tag == "max":
            return any(self._contains_unknown(a) for a in node[1])
        raise AssertionError(tag)

    def parse_expr(self):
        node = self.parse_term()
        while self.peek()[0] in ("+", "-"):
            op = self.take()[0]
            rhs = self.parse_term()
            node = ("bin", op, node, rhs)
        return node

    def parse_term(self):
        node = self.parse_unary()
        while self.peek()[0] in ("*", "/"):
            op = self.take()[0]
            rhs = self.parse_unary()
            if op == "/" and rhs == ("int", 0):
                raise ValidationError(
                    f"literal division by zero in expression {self.text!r}"
                )
            node = ("bin", op, node, rhs)
        return node

    def parse_unary(self):
        if self.peek()[0] in ("+", "-"):
            op = self.take()[0]
            operand = self.parse_unary()
            return ("neg", operand) if op == "-" else operand
        return self.parse_power()

    def parse_power(self):
        base = self.parse_primary()
        if self.peek()[0] == "^":
            self.take("^")
            sign = 1
            if self.peek()[0] in ("+", "-"):
                sign = -1 if self.take()[0] == "-" else 1
            tok = self.take("INT")
            exp = sign * tok[1]
            if self.peek()[0] == "^":
                raise ValidationError(
                    f"chained exponent is not allowed in expression {self.text!r}"
                )
            return ("pow", base, exp)
        return base

    def parse_primary(self):
        tok = self.peek()
        if tok[0] == "INT":
            self.take()
            return ("int", tok[1])
        if tok[0] == "IDENT":
            name = tok[1]
            self.take()
            if name == "max":
                self.take("(")
                if self.peek()[0] == ")":
                    raise ValidationError(f"max() requires at least one argument in {self.text!r}")
                args = [self.parse_expr()]
                while self.peek()[0] == ",":
                    self.take(",")
                    args.append(self.parse_expr())
                self.take(")")
                return ("max", args)
            if name == "log2":
                self.take("(")
                arg = self.parse_expr()
                self.take(")")
                return ("log2", arg)
            if name == "unknown":
                if self.peek()[0] == "(":
                    raise ValidationError(f"'unknown' takes no arguments in {self.text!r}")
                return ("unknown",)
            if self.peek()[0] == "(":
                raise ValidationError(
                    f"call to unknown function {name!r} in expression {self.text!r}"
                )
            if name not in self.bound_vars:
                raise ValidationError(
                    f"unknown symbol {name!r} not declared in bind in expression {self.text!r}"
                )
            return ("var", name)
        if tok[0] == "(":
            self.take("(")
            node = self.parse_expr()
            self.take(")")
            return node
        raise ValidationError(
            f"unexpected token {tok[1]!r} in expression {self.text!r}"
        )


def parse_expression(text: str, bound_vars: set):
    if not isinstance(text, str):
        raise ValidationError("cost expression must be a string")
    if text.strip() == "":
        raise ValidationError("empty cost expression")
    return _Parser(text, bound_vars).parse()


def validate_versions(text):
    if not isinstance(text, str) or text.strip() == "":
        raise ValidationError("versions must be a non-empty string")
    parts = [part.strip() for part in text.split(",")]
    if any(not p for p in parts):
        raise ValidationError(f"empty comparator in versions interval {text!r}")
    seen = set()
    for part in parts:
        match = SEMVER_CMP_RE.match(part)
        if not match:
            raise ValidationError(
                f"invalid SemVer comparator {part!r} in versions interval {text!r}"
            )
        op = match.group(1)
        triple = tuple(int(x) for x in match.groups()[1:])
        key = (op, triple)
        if key in seen:
            raise ValidationError(f"duplicate SemVer comparator {part!r}")
        seen.add(key)
    # Basic interval feasibility: reject obvious >= high paired with < low.
    lowers = []
    uppers = []
    for op, triple in seen:
        major, minor, patch = triple
        if op == ">=":
            lowers.append(triple)
        elif op == ">":
            lowers.append((major, minor, patch + 1))
        elif op == "<=":
            uppers.append((major, minor, patch + 1))
        elif op == "<":
            uppers.append(triple)
    if lowers and uppers and max(lowers) > min(uppers):
        raise ValidationError(f"empty versions interval {text!r}")
    if lowers and uppers and max(lowers) == min(uppers):
        # >=X,<X is impossible; >X,<X already caught above.
        has_ge = any(op == ">=" for op, *_ in seen)
        has_lt = any(op == "<" for op, *_ in seen)
        if has_ge and has_lt:
            raise ValidationError(f"empty versions interval {text!r}")


def validate_bind(bind):
    if not isinstance(bind, dict):
        raise ValidationError("bind must be an inline table")
    for key, value in bind.items():
        if not isinstance(key, str) or not IDENT_RE.match(key):
            raise ValidationError(f"invalid bind variable name {key!r}")
        if key in RESERVED_IDENTS:
            raise ValidationError(f"reserved word used as bind variable {key!r}")
        if not isinstance(value, str) or not BIND_RE.match(value):
            raise ValidationError(f"invalid binding {key} = {value!r}")
    return set(bind.keys())


def validate_source(source):
    if not isinstance(source, str) or not URL_RE.match(source):
        raise ValidationError(f"source must be a public https:// URL, got {source!r}")
    if source.startswith("https://localhost") or source.startswith("https://127."):
        raise ValidationError(f"source must not point at localhost: {source!r}")


def validate_preconditions(preconditions, bound_vars):
    if not isinstance(preconditions, list) or not preconditions:
        raise ValidationError("preconditions must be a non-empty list")
    for pred in preconditions:
        if not isinstance(pred, str):
            raise ValidationError(f"precondition must be a string, got {pred!r}")
        if pred in ("target_exact", "cached_small_int", "no_retry", "pure_callback", "bounded_payload"):
            continue
        if EXACT_TYPE_RE.match(pred):
            continue
        match = BOUND_PRED_RE.match(pred)
        if match:
            var = match.group(2)
            if var not in bound_vars:
                raise ValidationError(
                    f"bound predicate {pred!r} references undeclared bind variable {var!r}"
                )
            continue
        if FLAG_RE.match(pred):
            continue
        raise ValidationError(f"unknown or malformed precondition predicate {pred!r}")


def validate_expression_fields(retained, cost, bound_vars):
    parse_expression(retained, bound_vars)
    if not isinstance(cost, dict):
        raise ValidationError("cost must be a table/object")
    if set(cost.keys()) != COST_KEYS:
        missing = sorted(COST_KEYS - set(cost.keys()))
        extra = sorted(set(cost.keys()) - COST_KEYS)
        raise ValidationError(f"cost keys mismatch (missing={missing}, extra={extra})")
    for key in sorted(COST_KEYS):
        parse_expression(cost[key], bound_vars)


def validate_entry(entry, seen_ids, where):
    if not isinstance(entry, dict):
        raise ValidationError(f"{where}: entry must be a table")
    keys = set(entry.keys())
    if keys != ENTRY_KEYS:
        missing = sorted(ENTRY_KEYS - keys)
        extra = sorted(keys - ENTRY_KEYS)
        raise ValidationError(
            f"{where}: entry keys mismatch (missing={missing}, extra={extra})"
        )
    entry_id = entry["id"]
    if not isinstance(entry_id, str) or not ID_RE.match(entry_id):
        raise ValidationError(f"{where}: invalid entry id {entry_id!r}")
    if entry_id in seen_ids:
        raise ValidationError(f"{where}: duplicate entry id {entry_id!r}")
    seen_ids.add(entry_id)
    if not isinstance(entry["symbol"], str) or not entry["symbol"].strip():
        raise ValidationError(f"{where}: symbol must be a non-empty string")
    if not isinstance(entry["receiver"], str) or not entry["receiver"].strip():
        raise ValidationError(f"{where}: receiver must be a non-empty string")
    bound_vars = validate_bind(entry["bind"])
    validate_source(entry["source"])
    validate_preconditions(entry["preconditions"], bound_vars)
    if entry["kind"] not in KINDS:
        raise ValidationError(f"{where}: invalid kind {entry['kind']!r}")
    if entry["result"] not in RESULTS:
        raise ValidationError(f"{where}: invalid result {entry['result']!r}")
    if not isinstance(entry["retained"], str):
        raise ValidationError(f"{where}: retained must be a string")
    if not isinstance(entry["cost"], dict):
        raise ValidationError(f"{where}: cost must be a table")
    validate_expression_fields(entry["retained"], entry["cost"], bound_vars)


def validate_catalog_data(filename, data, seen_ids, errors):
    start_count = len(errors)
    if not isinstance(data, dict):
        errors.append(f"{filename}: top-level TOML must be a table")
        return
    keys = set(data.keys())
    if keys != TOP_LEVEL_KEYS:
        missing = sorted(TOP_LEVEL_KEYS - keys)
        extra = sorted(keys - TOP_LEVEL_KEYS)
        errors.append(
            f"{filename}: top-level keys mismatch (missing={missing}, extra={extra})"
        )
        return
    if type(data["schema"]) is not int or data["schema"] != 3:
        errors.append(f"{filename}: schema must be integer 3, got {data['schema']!r}")
    for field in ("language", "package"):
        if not isinstance(data[field], str) or not data[field].strip():
            errors.append(f"{filename}: {field} must be a non-empty string")
    try:
        validate_versions(data["versions"])
    except ValidationError as exc:
        errors.append(f"{filename}: {exc}")
    entries = data["entry"]
    if not isinstance(entries, list):
        errors.append(f"{filename}: entry must be an array of tables")
        return
    if not entries:
        errors.append(f"{filename}: entry list must not be empty")
    for index, entry in enumerate(entries):
        entry_id = entry.get("id", f"index#{index}") if isinstance(entry, dict) else f"index#{index}"
        try:
            validate_entry(entry, seen_ids, f"{filename}[{index}] id={entry_id!r}")
        except ValidationError as exc:
            errors.append(str(exc))
    # If a file failed above, report count consistency at the end only.
    return len(errors) == start_count


def scan_clean(filename, raw_text, errors):
    lowered = raw_text.lower()
    for term in FORBIDDEN_TERMS:
        if term in lowered:
            errors.append(f"{filename}: forbidden private term {term!r} detected")
    return not any(term in lowered for term in FORBIDDEN_TERMS)


def canonical_catalog(data_by_file):
    """Canonical JSON matching catalog.rs CatalogV3::sha256 field ordering.

    Files are keyed by filename (BTreeMap order), entries sorted by id, bind
    keys sorted, and struct fields emitted in declaration order with compact
    JSON.  This lets the Python digest and Rust CatalogV3::sha256 agree.
    """
    files = {}
    for filename in sorted(data_by_file):
        data = data_by_file[filename]
        entries = []
        for entry in sorted(data["entry"], key=lambda e: e["id"]):
            entries.append(
                {
                    "id": entry["id"],
                    "symbol": entry["symbol"],
                    "receiver": entry["receiver"],
                    "bind": {key: entry["bind"][key] for key in sorted(entry["bind"])},
                    "source": entry["source"],
                    "preconditions": list(entry["preconditions"]),
                    "kind": entry["kind"],
                    "result": entry["result"],
                    "retained": entry["retained"],
                    "cost": {
                        "cpu_ops": entry["cost"]["cpu_ops"],
                        "peak_ram_bytes": entry["cost"]["peak_ram_bytes"],
                        "alloc_volume_bytes": entry["cost"]["alloc_volume_bytes"],
                        "db_roundtrips": entry["cost"]["db_roundtrips"],
                        "http_roundtrips": entry["cost"]["http_roundtrips"],
                        "sql_rows_scanned": entry["cost"]["sql_rows_scanned"],
                    },
                }
            )
        files[filename] = {
            "schema": data["schema"],
            "language": data["language"],
            "package": data["package"],
            "versions": data["versions"],
            "entry": entries,
        }
    payload = json.dumps(files, ensure_ascii=False, separators=(",", ":"))
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()


def validate_repository():
    errors = []
    seen_ids = set()
    catalog_files = sorted(CATALOG_DIR.glob("*.toml"))
    names = [path.name for path in catalog_files]
    if names != EXPECTED_FILES:
        errors.append(
            f"catalog file set mismatch: expected {EXPECTED_FILES}, found {names}"
        )
    data_by_file = {}
    for path in catalog_files:
        try:
            raw = path.read_text(encoding="utf-8")
        except OSError as exc:
            errors.append(f"{path.name}: cannot read file: {exc}")
            continue
        scan_clean(path.name, raw, errors)
        try:
            data = tomllib.loads(raw)
        except tomllib.TOMLDecodeError as exc:
            errors.append(f"{path.name}: TOML parse error: {exc}")
            continue
        data_by_file[path.name] = data
        validate_catalog_data(path.name, data, seen_ids, errors)
    if errors:
        return errors, None
    counts = {name: len(data_by_file[name]["entry"]) for name in sorted(data_by_file)}
    total = sum(counts.values())
    digest = canonical_catalog(data_by_file)
    summary = {
        "schema": 1,
        "files": counts,
        "total": total,
        "sha256": digest,
    }
    return [], summary


def _synthetic_valid_file():
    return {
        "schema": 3,
        "language": "python",
        "package": "cpython",
        "versions": ">=3.12.0,<3.13.0",
        "entry": [
            {
                "id": "list.len.cached",
                "symbol": "builtins.len",
                "receiver": "builtins.list",
                "bind": {"n": "len(arg0)"},
                "source": "https://github.com/python/cpython/blob/v3.12.0/Objects/listobject.c",
                "preconditions": [
                    "target_exact",
                    "exact_type(arg0,builtins.list)",
                    "le(n,256)",
                    "cached_small_int",
                ],
                "kind": "upper",
                "result": "scalar",
                "retained": "0",
                "cost": {
                    "cpu_ops": "1",
                    "peak_ram_bytes": "0",
                    "alloc_volume_bytes": "0",
                    "db_roundtrips": "0",
                    "http_roundtrips": "0",
                    "sql_rows_scanned": "0",
                },
            }
        ],
    }


def _mutated(mutator):
    data = json.loads(json.dumps(_synthetic_valid_file()))
    mutator(data)
    return data


def _expect_reject(name, data, errors):
    local_errors = []
    seen = set()
    validate_catalog_data("synthetic.toml", data, seen, local_errors)
    if not local_errors:
        errors.append(f"self-test failed: mutation {name!r} was accepted")


def run_self_tests():
    errors = []
    # Baseline must validate cleanly.
    baseline = _synthetic_valid_file()
    baseline_errors = []
    validate_catalog_data("synthetic.toml", baseline, set(), baseline_errors)
    if baseline_errors:
        errors.append(f"self-test baseline rejected: {baseline_errors}")
    # Cleanliness baseline.
    clean_errors = []
    scan_clean("synthetic.toml", "clean public catalog", clean_errors)
    if clean_errors:
        errors.append(f"self-test clean scan rejected: {clean_errors}")

    # Floating literal in cpu_ops.
    _expect_reject(
        "float expression",
        _mutated(lambda d: d["entry"][0]["cost"].__setitem__("cpu_ops", "1.5")),
        errors,
    )
    # Unknown symbol.
    _expect_reject(
        "unknown symbol",
        _mutated(lambda d: d["entry"][0]["cost"].__setitem__("cpu_ops", "n + x")),
        errors,
    )
    # Extra key on an entry.
    _expect_reject(
        "extra entry key",
        _mutated(lambda d: d["entry"][0].__setitem__("extra", "1")),
        errors,
    )
    # Extra key at top level.
    _expect_reject(
        "extra top-level key",
        _mutated(lambda d: d.__setitem__("unexpected", True)),
        errors,
    )
    # Empty max().
    _expect_reject(
        "empty max",
        _mutated(lambda d: d["entry"][0]["cost"].__setitem__("cpu_ops", "max()")),
        errors,
    )
    # Bad predicate.
    _expect_reject(
        "bad predicate",
        _mutated(
            lambda d: d["entry"][0].__setitem__("preconditions", ["target_exact", "made_up_predicate"])
        ),
        errors,
    )
    # Bound predicate referencing undeclared variable.
    _expect_reject(
        "bound predicate bad var",
        _mutated(
            lambda d: d["entry"][0].__setitem__("preconditions", ["target_exact", "le(m,3)"])
        ),
        errors,
    )
    # Duplicate IDs across two entries.
    def _dup_ids(d):
        second = json.loads(json.dumps(d["entry"][0]))
        d["entry"].append(second)
    _expect_reject("duplicate id", _mutated(_dup_ids), errors)
    # Missing entry key.
    _expect_reject(
        "missing entry key",
        _mutated(lambda d: d["entry"][0].pop("retained")),
        errors,
    )
    # Missing cost key.
    _expect_reject(
        "missing cost key",
        _mutated(lambda d: d["entry"][0]["cost"].pop("cpu_ops")),
        errors,
    )
    # `unknown` mixed into compound expression.
    _expect_reject(
        "unknown mixed",
        _mutated(lambda d: d["entry"][0]["cost"].__setitem__("cpu_ops", "n + unknown")),
        errors,
    )
    # Invalid syntax.
    _expect_reject(
        "invalid syntax",
        _mutated(lambda d: d["entry"][0]["cost"].__setitem__("cpu_ops", "n +")),
        errors,
    )
    # Empty preconditions.
    _expect_reject(
        "empty preconditions",
        _mutated(lambda d: d["entry"][0].__setitem__("preconditions", [])),
        errors,
    )
    # Invalid versions interval.
    _expect_reject(
        "bad versions",
        _mutated(lambda d: d.__setitem__("versions", ">=3.12")),
        errors,
    )
    _expect_reject(
        "empty versions interval",
        _mutated(lambda d: d.__setitem__("versions", ">=2.0.0,<1.0.0")),
        errors,
    )
    # Non-https source.
    _expect_reject(
        "http source",
        _mutated(lambda d: d["entry"][0].__setitem__("source", "http://example.com/docs")),
        errors,
    )
    # Forbidden private term in cleanliness scan.
    for term in FORBIDDEN_TERMS:
        detected = []
        scan_clean("synthetic.toml", f"prefix {term.upper()} suffix", detected)
        if not detected:
            errors.append(f"self-test failed: forbidden term {term!r} was not rejected")
    # Bind value outside allowed list.
    _expect_reject(
        "bad bind",
        _mutated(lambda d: d["entry"][0]["bind"].__setitem__("x", "magic(arg0)")),
        errors,
    )
    # Valid single unknown expression must be accepted and canonical hash stable.
    good_unknown = _mutated(
        lambda d: d["entry"][0]["cost"].__setitem__("peak_ram_bytes", "unknown")
    )
    unknown_errors = []
    validate_catalog_data("synthetic.toml", good_unknown, set(), unknown_errors)
    if unknown_errors:
        errors.append(f"self-test rejected standalone unknown: {unknown_errors}")
    hash_a = canonical_catalog({"a.toml": baseline})
    hash_b = canonical_catalog({"a.toml": json.loads(json.dumps(baseline))})
    if hash_a != hash_b or len(hash_a) != 64:
        errors.append("self-test failed: canonical hash is not stable or not sha256")
    return errors


def main(argv):
    self_test = "--self-test" in argv
    if self_test:
        errors = run_self_tests()
        if errors:
            for err in errors:
                print(f"SELF-TEST FAIL: {err}")
            print(f"self-test: {len(errors)} failure(s)")
            return 1
        print("self-test: all negative checks rejected and baseline accepted")
        return 0
    errors, summary = validate_repository()
    if errors:
        for err in errors:
            print(f"ERROR: {err}")
        print(f"validation failed with {len(errors)} error(s)")
        return 1
    SUMMARY_PATH.write_text(json.dumps(summary, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print("validation passed with 0 errors")
    for name, count in summary["files"].items():
        print(f"  {name}: {count}")
    print(f"  total: {summary['total']}")
    print(f"  sha256: {summary['sha256']}")
    print(f"  summary: {SUMMARY_PATH}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
