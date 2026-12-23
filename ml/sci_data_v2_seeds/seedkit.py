"""Utilitaires déterministes et sans état global pour la banque de seeds V2."""

from __future__ import annotations

import copy
import hashlib
import keyword
from collections.abc import Sequence
from typing import Any


def stable_digest(*parts: object) -> str:
    digest = hashlib.sha256()
    for part in parts:
        digest.update(str(part).encode("utf-8"))
        digest.update(b"\x1f")
    return digest.hexdigest()


def stable_int(*parts: object) -> int:
    return int(stable_digest(*parts)[:16], 16)


class StableRng:
    """Petit PRNG portable, sans dépendance à l'état global de ``random``."""

    def __init__(self, *parts: object) -> None:
        self._key = stable_int(*parts)
        self._counter = 0

    def next_int(self) -> int:
        self._counter += 1
        return int(stable_digest(self._key, self._counter)[:16], 16)

    def randrange(self, lo: int, hi: int) -> int:
        if hi <= lo:
            raise ValueError(f"intervalle vide: {lo}..{hi}")
        return lo + self.next_int() % (hi - lo)

    def choice(self, items: Sequence[Any]) -> Any:
        if not items:
            raise ValueError("séquence vide")
        return items[self.next_int() % len(items)]

    def shuffled(self, items: Sequence[Any]) -> list[Any]:
        result = list(items)
        for index in range(len(result) - 1, 0, -1):
            swap = self.next_int() % (index + 1)
            result[index], result[swap] = result[swap], result[index]
        return result


NAME_BANKS: dict[str, tuple[str, ...]] = {
    "values": ("seq", "vals", "items", "rows", "series", "entries", "samples", "records"),
    "weights": ("weights", "loads", "coefs", "factors", "qties", "multiples"),
    "labels": ("labels", "tags", "codes", "symbols", "keys", "names"),
    "queries": ("queries", "probes", "targets", "requests", "lookups", "bounds"),
    "threshold": ("cut", "limit", "seuil", "bound", "floor_val"),
    "width": ("width", "span", "window", "fenetre", "taille"),
    "total": ("total", "acc", "subtotal", "running", "somme", "agg"),
    "count": ("count", "hits", "kept", "n_seen", "matches", "cardinal"),
    "item": ("item", "entry", "row", "elem", "value", "sample"),
    "weight": ("wgt", "coef", "load", "factor", "qty", "weight"),
    "index": ("idx", "pos", "cursor", "rank_idx", "k_idx"),
    "key": ("key", "group", "bucket_key", "prefix_key", "label_key"),
    "bucket": ("bucket", "slot", "cell", "holder", "group_list"),
    "entries": ("entries", "members", "rows", "values_in_group", "collected"),
    "guard_acc": ("guard", "checksum", "digest_acc", "sentinel", "control"),
    "guard_item": ("sample", "guard_entry", "probe_item", "g_item", "witness_val"),
    "sample": ("slice_vals", "prefix_vals", "extract", "window_vals"),
    "log": ("log", "trace", "audit", "journal", "events_log"),
    "start": ("start", "begin", "left_pos", "origin", "window_start"),
    "acc": ("acc", "window_acc", "partial", "running_sum", "local_total"),
    "q": ("query", "probe", "target_key", "requested", "lookup_val"),
    "val": ("value", "number", "metric", "amount", "reading"),
    "v2": ("candidate", "other", "element", "candidate_val", "checked"),
    "summary": ("summary", "grouped", "totals", "rollup", "aggregate"),
    "prefix": ("prefix", "cumulative", "running_edges", "cumul", "prefix_sums"),
    "pairs": ("eligible", "selected", "filtered", "retained", "chosen_pairs"),
    "counts": ("counts", "ranks", "frequencies", "matches", "prefix_counts"),
    "ordered": ("ordered", "sorted_vals", "ranked_vals", "arranged", "srt"),
    "rows": ("pairs", "tuples", "prepared", "prepared_rows", "dataset"),
}

IDENT_SUFFIXES: tuple[str, ...] = (
    "",
    "_v",
    "_x",
    "_r",
    "_n",
    "_cur",
    "_local",
    "_calc",
    "_2",
    "_b",
)

FRAGMENT_KINDS: tuple[str, ...] = (
    "type1_contiguous_renamed",
    "type2_contiguous_reordered",
    "type3_near_contiguous_inserted_logging",
    "type4_near_contiguous_algebraic_rewrite",
)


def pick_ident(rng: StableRng, role: str, used: set[str]) -> str:
    bank = NAME_BANKS.get(role, (role,))
    base = str(rng.choice(bank))
    suffix = str(rng.choice(IDENT_SUFFIXES))
    candidate = f"{base}{suffix}"
    while candidate in used or keyword.iskeyword(candidate) or candidate == "data":
        candidate = f"{base}_{rng.randrange(10, 999)}"
    used.add(candidate)
    return candidate


def pick_names(
    rng: StableRng, roles: Sequence[str], *, used: set[str] | None = None
) -> dict[str, str]:
    taken = set(used) if used is not None else set()
    names: dict[str, str] = {}
    for role in roles:
        names[role] = pick_ident(rng, role, taken)
    return names


def find_span(code: str, snippet: str, occurrence: int = 0) -> list[int]:
    """Retourne ``[start_byte, end_byte]`` UTF-8 exacts d'un extrait de code."""

    payload = code.encode("utf-8")
    needle = snippet.encode("utf-8")
    if not needle:
        raise ValueError("extrait vide")
    start = 0
    pos = -1
    for _ in range(occurrence + 1):
        pos = payload.find(needle, start)
        if pos < 0:
            raise ValueError(f"extrait introuvable (occurrence {occurrence}): {snippet[:80]!r}")
        start = pos + 1
    return [pos, pos + len(needle)]


def find_all_spans(code: str, snippet: str) -> list[list[int]]:
    payload = code.encode("utf-8")
    needle = snippet.encode("utf-8")
    if not needle:
        return []
    spans: list[list[int]] = []
    start = 0
    while True:
        pos = payload.find(needle, start)
        if pos < 0:
            break
        spans.append([pos, pos + len(needle)])
        start = pos + len(needle)
    return spans


def block_span(compiled: str, marker: str) -> list[int]:
    """Span d'une ligne/structure repérée par un marqueur unique."""

    return find_span(compiled, marker)


def clone_input(value: Any) -> Any:
    return copy.deepcopy(value)


def canonical_record_view(record: dict[str, Any]) -> dict[str, Any]:
    """Vue légère pour vérifier le déterminisme sans recompiler les sources."""

    return {
        "family_id": record["family_id"],
        "domain": record["domain"],
        "template_id": record["template_id"],
        "record_kind": record["record_kind"],
        "polarity": record["polarity"],
        "left_source": record["left_source"],
        "right_source": record["right_source"],
    }
