# SPDX-License-Identifier: MIT OR Apache-2.0
"""Canonical, float-free encodings shared by the probe runner and its tests.

Observations and manifests are JSON whose scalar leaves are strings (plus the
integer ``cases`` count in manifests). Canonical bytes are compact, key-sorted,
ASCII-only UTF-8 JSON, byte-identical to ``serde_json`` re-serialization after
``sort_all_objects``.
"""

from __future__ import annotations

import hashlib
import json
import math
import struct
from typing import Any

HEX = frozenset("0123456789abcdef")


class CanonicalError(ValueError):
    """Raised for floats, duplicate keys or malformed canonical documents."""


def dumps(obj: Any) -> bytes:
    """Compact sorted ASCII JSON; refuses floats anywhere in ``obj``."""
    reject_floats(obj)
    return json.dumps(
        obj, sort_keys=True, separators=(",", ":"), ensure_ascii=True, allow_nan=False
    ).encode("ascii")


def reject_floats(obj: Any) -> None:
    if isinstance(obj, float):
        raise CanonicalError("JSON floats are forbidden")
    if isinstance(obj, dict):
        for key, value in obj.items():
            if not isinstance(key, str):
                raise CanonicalError("non-string key")
            reject_floats(value)
    elif isinstance(obj, (list, tuple)):
        for item in obj:
            reject_floats(item)


def _no_duplicates(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    out: dict[str, Any] = {}
    for key, value in pairs:
        if key in out:
            raise CanonicalError(f"duplicate key {key!r}")
        out[key] = value
    return out


def _no_float(text: str) -> Any:
    raise CanonicalError(f"JSON float {text!r} is forbidden")


def loads_strict(data: bytes | str) -> Any:
    """Parse JSON rejecting duplicate keys, floats, NaN and infinities."""
    if isinstance(data, bytes):
        data = data.decode("utf-8")
    return json.loads(
        data,
        object_pairs_hook=_no_duplicates,
        parse_float=_no_float,
        parse_constant=_no_float,
    )


def is_canonical(data: bytes) -> bool:
    try:
        return dumps(loads_strict(data)) == data
    except (CanonicalError, ValueError, UnicodeDecodeError):
        return False


def sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def is_sha256_hex(text: str) -> bool:
    return isinstance(text, str) and len(text) == 64 and set(text) <= HEX


# --------------------------------------------------------------- value codec
def f64_bits(x: float) -> str:
    """IEEE-754 bits as 16 lowercase hex digits; every NaN maps to 7ff8...0."""
    if math.isnan(x):
        return "7ff8000000000000"
    return struct.pack(">d", x).hex()


def bits_f64(text: str) -> float:
    if len(text) != 16 or not set(text) <= HEX:
        raise CanonicalError(f"bad float bits {text!r}")
    return struct.unpack(">d", bytes.fromhex(text))[0]


def v_int(n: int) -> list[str]:
    return ["int", str(n)]


def v_f64(x: float) -> list[str]:
    return ["f64", f64_bits(x)]


def v_bool(b: bool) -> list[str]:
    return ["bool", "true" if b else "false"]


def v_str(s: str | bytes) -> list[str]:
    raw = s if isinstance(s, bytes) else s.encode("utf-8")
    return ["str", raw.hex()]


def v_list(*items: list[Any]) -> list[Any]:
    return ["list", *items]


VALUE_TAGS = {
    "int": 1,
    "f64": 1,
    "bool": 1,
    "str": 1,
    "bigint": 1,
    "err": 1,
    "none": 0,
    "null": 0,
    "undefined": 0,
    "nil": 0,
    "option-none": 0,
    "unit": 0,
    "receiver": 0,
}


def validate_value(v: Any) -> None:
    """Tagged value: ``[tag, leaf...]`` with string leaves or nested lists."""
    if not isinstance(v, list) or not v or not isinstance(v[0], str):
        raise CanonicalError(f"bad value {v!r}")
    tag = v[0]
    if tag == "list":
        for item in v[1:]:
            validate_value(item)
        return
    if tag not in VALUE_TAGS or len(v) != 1 + VALUE_TAGS[tag]:
        raise CanonicalError(f"bad value {v!r}")
    for leaf in v[1:]:
        if not isinstance(leaf, str) or not leaf.isascii():
            raise CanonicalError(f"bad leaf {v!r}")
    if tag == "int" and not _is_decimal(v[1]):
        raise CanonicalError(f"bad int {v!r}")
    if tag == "f64":
        bits_f64(v[1])
    if tag == "str" and (len(v[1]) % 2 or not set(v[1]) <= HEX):
        raise CanonicalError(f"bad str {v!r}")
    if tag == "bool" and v[1] not in ("true", "false"):
        raise CanonicalError(f"bad bool {v!r}")


def _is_decimal(text: str) -> bool:
    body = text[1:] if text.startswith("-") else text
    return body.isdigit() and body.isascii() and (body == "0" or not body.startswith("0"))


OUTCOME_KEYS = {
    "value": {"kind", "trace", "value"},
    "exception": {"kind", "trace", "type"},
    "panic": {"kind", "message", "trace"},
    "unsupported": {"kind", "trace"},
}


def validate_outcome(o: Any) -> None:
    if not isinstance(o, dict) or o.get("kind") not in OUTCOME_KEYS:
        raise CanonicalError(f"bad outcome {o!r}")
    if set(o) != OUTCOME_KEYS[o["kind"]]:
        raise CanonicalError(f"bad outcome keys {sorted(o)}")
    trace = o["trace"]
    if not isinstance(trace, list) or not all(isinstance(x, str) and x.isascii() for x in trace):
        raise CanonicalError("bad trace")
    if o["kind"] == "value":
        validate_value(o["value"])
    for key in ("type", "message"):
        if key in o and not (isinstance(o[key], str) and o[key].isascii()):
            raise CanonicalError(f"bad {key}")


def value_number(v: list[Any]) -> int | float | None:
    """Exact numeric reading of an int or f64 value, else ``None``."""
    if v[0] == "int":
        return int(v[1])
    if v[0] == "f64":
        return bits_f64(v[1])
    return None


def short(v: Any) -> str:
    """Readable ASCII rendering of a tagged value for counterexamples."""
    if not isinstance(v, list):
        return str(v)
    tag = v[0]
    if tag == "list":
        return "[" + ",".join(short(x) for x in v[1:]) + "]"
    if tag == "f64":
        x = bits_f64(v[1])
        text = "nan" if math.isnan(x) else repr(x)
        return f"f64:{text}"
    if tag == "str":
        raw = bytes.fromhex(v[1])
        try:
            text = raw.decode("utf-8")
            return "str:" + text.encode("ascii", "backslashreplace").decode("ascii")
        except UnicodeDecodeError:
            return "bytes:" + v[1]
    if len(v) == 1:
        return tag
    return f"{tag}:{v[1]}"


def short_outcome(o: dict[str, Any] | None) -> str:
    if o is None:
        return "missing"
    kind = o["kind"]
    trace = ("{" + ",".join(o["trace"]) + "}") if o.get("trace") else ""
    if kind == "value":
        return short(o["value"]) + trace
    if kind == "exception":
        return f"exception:{o['type']}{trace}"
    if kind == "panic":
        return f"panic:{o['message']}{trace}"
    if kind == "unspecified":
        return "unspecified"
    return kind


def ascii_printable(text: str) -> str:
    out = text.encode("ascii", "backslashreplace").decode("ascii")
    return "".join(ch if " " <= ch <= "~" else f"\\x{ord(ch):02x}" for ch in out)
