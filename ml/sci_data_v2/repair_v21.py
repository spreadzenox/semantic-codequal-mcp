"""Correction sur place v2.1 de ``data/dup_v2`` et ``data/perf_v2``.

Conserve integralement le socle de blobs OSS (packs Zstd + ``index.sqlite``)
et reecrit atomiquement les shards Parquet, l'index des exemples, le registre
partage de composantes et les manifestes. Corrections :

``dup_v2``
  * labels formels : ``A`` = preuve ``sci`` inconditionnelle (P4), ``B`` =
    preuve conditionnelle (P3, applicable), ``C`` = equivalence seulement
    dynamique (oracle Docker), ``D`` = contre-exemple verifie, ``F`` =
    indetermination (appels dynamiques/opaques, trois nulls) ;
  * ``clone_type`` 1..4 recalcule fidelement (``clone_types``) ;
  * familles multi-domaines pures fonctions + fragments intra/inter-fonction
    (``gold_pairs`` exacts en octets UTF-8), pools ``task="retrieval"`` et cas
    ``F`` dans les 6 partitions ;

``perf_v2``
  * ``classes = [cpu_class, peak_ram_class]`` (derivation statique verifiee
    par mesures Docker ``tracemalloc`` multi-echelles), 7 classes sur les deux
    axes dans chaque partition ;
  * cas opaques dominants ``UNKNOWN`` etendus (>= 400).
"""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import math
import os
import random
import shutil
import sqlite3
import textwrap
import time
from collections import Counter, defaultdict
from collections.abc import Iterable, Mapping, Sequence
from pathlib import Path
from typing import Any

import pyarrow.parquet as pq
import zstandard as zstd

from . import formal_gen as fg
from .clone_types import classify_clone_type
from .components import SharedComponentRegistry, row_identity_tokens, row_key_for
from .perf_classes import (
    CLASS_CODES,
    MEASURE_PROTOCOL,
    MEASURE_PROTOCOL_SHA,
    OPAQUE_TEMPLATES,
    PERF_TEMPLATES,
    measure_jobs,
    render_perf_source,
    verify_measurement,
)
from .schema import (
    DATASET_DUP,
    DATASET_PERF,
    SCHEMA_DUP_V2,
    SCHEMA_PERF_V2,
    SPLITS,
    canonical_json,
    example_content_hash,
    make_measure,
    make_span,
    sha256_bytes,
    sha256_text,
)
from .sci_oracle import SciProver, label_from_proof, oracle_record, prove_with_cache
from .seeds import SEED_STATIC_PEAK_CLASS
from .shard_writer import (
    DISK_EXCLUDED_ROOT_FILES,
    ZSTD_LEVEL,
    _function_roles,
    _ir_content,
    _manifest_digest,
    _row_repo,
    _row_template,
    _sha256_file,
    _write_parquet_shard,
    perf_label,
    production_audit_gate,
    validate_example_for_write,
)

DATA_VERSION = "v2.1"
REPAIR_SEED = 2101
BACKUP_FILES = ("manifest.json", "component_registry.sqlite", "index.sqlite")
REVISION = f"v21:{REPAIR_SEED}"
SPDX = "MIT"

FUNCTION_FAMILIES = {
    "train": 420,
    "tune": 48,
    "calib_temp": 48,
    "calib_conformal": 48,
    "audit": 52,
    "test": 52,
}
FRAGMENT_FAMILIES = {
    "train": 180,
    "tune": 28,
    "calib_temp": 28,
    "calib_conformal": 28,
    "audit": 30,
    "test": 30,
}
RETRIEVAL_POOLS = {
    "train": 120,
    "tune": 36,
    "calib_temp": 32,
    "calib_conformal": 32,
    "audit": 40,
    "test": 40,
}
F_PAIRS = {
    "train": 175,
    "tune": 58,
    "calib_temp": 56,
    "calib_conformal": 56,
    "audit": 58,
    "test": 58,
}
PERF_PER_TEMPLATE = {
    "train": 22,
    "tune": 6,
    "calib_temp": 5,
    "calib_conformal": 5,
    "audit": 7,
    "test": 7,
}
OPAQUE_NEW = {
    "train": 130,
    "tune": 55,
    "calib_temp": 35,
    "calib_conformal": 35,
    "audit": 55,
    "test": 55,
}
SEED_SAMPLES_PER_PATTERN = 8


_CACHE_DIR: Path | None = None


def _cache_load(name: str) -> dict[str, Any]:
    if _CACHE_DIR is None or not (_CACHE_DIR / name).is_file():
        return {}
    return json.loads((_CACHE_DIR / name).read_text(encoding="utf-8"))


def _cache_save(name: str, value: Mapping[str, Any]) -> None:
    if _CACHE_DIR is None:
        return
    _CACHE_DIR.mkdir(parents=True, exist_ok=True)
    tmp = _CACHE_DIR / f"{name}.tmp"
    tmp.write_text(json.dumps(value), encoding="utf-8")
    os.replace(tmp, _CACHE_DIR / name)


def _measure_cached(jobs: Sequence[Mapping[str, Any]], **kwargs: Any) -> dict[str, Any]:
    """``measure_jobs`` memoise sur disque (relance sans re-mesurer)."""
    cache = _cache_load("measurements.json")
    missing = [job for job in jobs if job["id"] not in cache]
    if missing:
        cache.update(measure_jobs(missing, **kwargs))
        _cache_save("measurements.json", cache)
    return {job["id"]: cache[job["id"]] for job in jobs if job["id"] in cache}


def _prove_cached(
    prover: SciProver, pairs: Sequence[tuple[str, str, str]], cache: dict[str, dict[str, Any]]
) -> dict[str, dict[str, Any]]:
    if not cache:
        cache.update(_cache_load("proofs.json"))
    before = len(cache)
    result = prove_with_cache(prover, pairs, cache)
    if len(cache) != before:
        _cache_save("proofs.json", cache)
    return result


class RepairError(Exception):
    """Echec de la correction v2.1 (rien n'est publie)."""


def _log(message: str) -> None:
    print(f"[repair-v21 {time.strftime('%H:%M:%S')}] {message}", flush=True)


def _rng(*parts: Any) -> random.Random:
    digest = hashlib.sha256(canonical_json([REPAIR_SEED, *parts]).encode()).digest()
    return random.Random(int.from_bytes(digest[:8], "big"))


# --- Lecture des donnees existantes -----------------------------------------------


def load_rows(root: Path, dataset: str) -> list[dict[str, Any]]:
    manifest = json.loads((root / dataset / "manifest.json").read_text(encoding="utf-8"))
    rows: list[dict[str, Any]] = []
    for shard in manifest["shards"]:
        table = pq.read_table(root / shard["path"], columns=["payload"])
        rows.extend(json.loads(value) for value in table.column("payload").to_pylist())
    return rows


def read_blobs(root: Path, shas: Iterable[str]) -> dict[str, bytes]:
    """Lit des blobs adresses par SHA-256 dans les packs Zstd (groupes par pack)."""
    wanted = set(shas)
    conn = sqlite3.connect(f"file:{root / 'index.sqlite'}?mode=ro&immutable=1", uri=True)
    by_pack: dict[str, set[str]] = defaultdict(set)
    try:
        items = sorted(wanted)
        for start in range(0, len(items), 500):
            chunk = items[start : start + 500]
            marks = ",".join("?" * len(chunk))
            for sha, pack in conn.execute(
                f"SELECT sha, pack FROM blobs WHERE sha IN ({marks})", chunk
            ):
                by_pack[str(pack)].add(str(sha))
    finally:
        conn.close()
    out: dict[str, bytes] = {}
    for pack, need in sorted(by_pack.items()):
        remaining = set(need)
        with (root / pack).open("rb") as raw, zstd.ZstdDecompressor().stream_reader(raw) as stream:
            reader = io.BufferedReader(stream, buffer_size=1 << 20)
            while remaining:
                header = reader.readline()
                if not header:
                    break
                sha, length = header.decode("ascii").split()
                content = reader.read(int(length))
                if sha in remaining:
                    out[sha] = content
                    remaining.discard(sha)
    return out


def _region_text(blob: bytes, span: Mapping[str, int]) -> str:
    return blob[int(span["start_byte"]) : int(span["end_byte"])].decode("utf-8", "replace")


# --- Construction de cotes/lignes ---------------------------------------------------


class BlobSink:
    def __init__(self) -> None:
        self.blobs: dict[str, bytes] = {}

    def add_text(self, text: str) -> str:
        data = text.encode("utf-8")
        sha = sha256_bytes(data)
        self.blobs[sha] = data
        return sha

    def add_json(self, value: Any) -> str:
        return self.add_text(canonical_json(value))


def make_side(
    sink: BlobSink,
    *,
    repo: str,
    path: str,
    text: str,
    fn_name: str,
    function: tuple[int, int],
    region: tuple[int, int],
    scope: str,
    ordinal: int = 0,
) -> dict[str, Any]:
    blob = sink.add_text(text)
    ir_bytes = _ir_content(text)
    ir = sha256_bytes(ir_bytes)
    sink.blobs[ir] = ir_bytes
    region_span = make_span(*region)
    return {
        "repo": repo,
        "revision": REVISION,
        "path": path,
        "spdx": SPDX,
        "blob": blob,
        "ir": ir,
        "fn_id": sha256_text(f"{repo}:{path}:{fn_name}:{blob}"),
        "function": make_span(*function),
        "region": region_span,
        "segments": [dict(region_span)],
        "ordinals": [ordinal, 0],
        "scope": scope,
    }


def _whole(text: str) -> tuple[int, int]:
    return 0, len(text.encode("utf-8"))


def _span_text(text: str, span: tuple[int, int]) -> str:
    return text.encode("utf-8")[span[0] : span[1]].decode("utf-8")


# --- Candidats dup (avant preuve) ---------------------------------------------------


def _fname(domain: str, rng: random.Random, tag: str) -> str:
    stem = rng.choice(fg.DOMAIN_VOCAB[domain]).rstrip("_")
    verb = rng.choice(("compute", "derive", "eval", "score", "resolve", "adjust", "rate"))
    return f"{verb}_{stem}_{tag}"


def _function_candidates(split: str, index: int) -> list[dict[str, Any]]:
    rng = _rng("function", split, index)
    domain = fg.DOMAINS[(index * 7 + SPLITS.index(split)) % len(fg.DOMAINS)]
    prog = fg.random_program(rng, domain)
    fam = sha256_text(f"v21:function:{split}:{index}")[:16]
    repo = f"synthetic/v21/dup/{domain}/fn-{fam}"
    base_name = _fname(domain, rng, "a")
    base = fg.render_program(prog, fg.Style(fname=base_name, names={}))
    variants: list[tuple[str, str, str]] = []
    variants.append(
        (
            "T1:layout",
            "positive",
            fg.render_program(
                prog,
                fg.Style(
                    fname=base_name,
                    names={},
                    comments=True,
                    docstring=True,
                    blank_lines=True,
                    spaced=bool(rng.random() < 0.5),
                ),
            ),
        )
    )
    variants.append(
        (
            "T2:alpha",
            "positive",
            fg.render_program(
                prog,
                fg.Style(
                    fname=_fname(domain, rng, "b"),
                    names=fg.fresh_names(prog, rng),
                    blank_lines=bool(rng.random() < 0.5),
                ),
            ),
        )
    )
    p3 = fg.variant_type3(prog, rng)
    variants.append(
        (
            "T3:statements",
            "positive",
            fg.render_program(
                p3, fg.Style(fname=_fname(domain, rng, "c"), names=fg.fresh_names(p3, rng))
            ),
        )
    )
    variants.append(
        (
            "T4:algorithm",
            "positive",
            fg.render_type4(
                prog, fg.Style(fname=_fname(domain, rng, "d"), names=fg.fresh_names(prog, rng)), rng
            ),
        )
    )
    variants.append(
        (
            "T2:untyped",
            "positive",
            fg.render_program(
                prog,
                fg.Style(
                    fname=_fname(domain, rng, "e"), names=fg.fresh_names(prog, rng), typed=False
                ),
            ),
        )
    )
    m1, k1 = fg.mutate_program(prog, rng)
    variants.append(
        (
            f"neg:{k1}:near",
            "negative",
            fg.render_program(
                m1, fg.Style(fname=_fname(domain, rng, "f"), names=fg.fresh_names(m1, rng))
            ),
        )
    )
    m2, k2 = fg.mutate_program(fg.variant_type3(prog, rng), rng)
    variants.append(
        (
            f"neg:{k2}:statements",
            "negative",
            fg.render_program(
                m2, fg.Style(fname=_fname(domain, rng, "g"), names=fg.fresh_names(m2, rng))
            ),
        )
    )
    m3, k3 = fg.mutate_program(prog, rng)
    variants.append(
        (
            f"neg:{k3}:algorithm",
            "negative",
            fg.render_type4(
                m3, fg.Style(fname=_fname(domain, rng, "h"), names=fg.fresh_names(m3, rng)), rng
            ),
        )
    )
    out = []
    for j, (tag, intent, text) in enumerate(variants):
        out.append(
            {
                "kind": "function",
                "split": split,
                "family": fam,
                "domain": domain,
                "repo": repo,
                "task": "function",
                "relation": "inter_file",
                "intent": intent,
                "tag": tag,
                "left": {
                    "path": f"{domain}/{fam}/base.py",
                    "text": base,
                    "fn": base_name,
                    "function": _whole(base),
                    "region": _whole(base),
                    "scope": "function",
                },
                "right": {
                    "path": f"{domain}/{fam}/variant_{j}.py",
                    "text": text,
                    "fn": text.split("(")[0][4:],
                    "function": _whole(text),
                    "region": _whole(text),
                    "scope": "function",
                },
                "proof": (base, text),
            }
        )
    return out


def _host(
    name: str, params: Sequence[str], pre: list[str], block_lines: list[str], post: list[str]
) -> tuple[list[str], int, int]:
    sig = ", ".join(f"{p}: int" for p in params)
    lines = [f"def {name}({sig}) -> int:"] + pre
    start = len(lines)
    lines += block_lines
    end = len(lines)
    lines += post
    return lines, start, end


def _fragment_candidates(split: str, index: int) -> list[dict[str, Any]]:
    rng = _rng("fragment", split, index)
    domain = fg.DOMAINS[(index * 11 + 3 + SPLITS.index(split)) % len(fg.DOMAINS)]
    fam = sha256_text(f"v21:fragment:{split}:{index}")[:16]
    repo = f"synthetic/v21/dup/{domain}/frag-{fam}"
    block = fg.random_block(rng, ["x0", "x1"], "y")
    taken: set[str] = set()
    p = fg._vocab_names(domain, rng, 3, taken)
    q = fg._vocab_names(domain, rng, 3, taken)
    r = fg._vocab_names(domain, rng, 3, taken)
    variant_mode = rng.choice(("alpha", "dead", "split"))
    n1 = {"x0": p[0], "x1": p[1], "y": f"{p[2]}_adj"}
    n2 = {"x0": q[1], "x1": q[0], "y": f"{q[2]}_adj"}
    n3 = {"x0": r[0], "x1": r[2], "y": f"{r[1]}_adj"}
    b1 = fg.render_block(block, n1, 1)
    b2 = fg.render_block(block, n2, 1, dead=variant_mode == "dead", split=variant_mode == "split")
    mutant = fg.mutate_block(block, rng)
    b3 = fg.render_block(mutant, n3, 1, split=variant_mode == "split")
    h1 = _host(
        _fname(domain, rng, "host1"),
        p,
        [f"    base_0 = {p[2]} * 3 + 1"],
        b1,
        [f"    return {n1['y']} + base_0"],
    )
    h2 = _host(
        _fname(domain, rng, "host2"),
        q,
        [],
        b2,
        [f"    extra = {q[2]} - 4", f"    return {n2['y']} * 2 - extra"],
    )
    h3 = _host(
        _fname(domain, rng, "host3"),
        r,
        [f"    shift = {r[1]} % 5"],
        b3,
        [f"    return {n3['y']} - shift"],
    )
    mod1 = fg.build_host_module(
        [
            (h1[0][0][4:].split("(")[0], h1[0], [("f1", h1[1], h1[2])]),
            (h2[0][0][4:].split("(")[0], h2[0], [("f2", h2[1], h2[2])]),
            (h3[0][0][4:].split("(")[0], h3[0], [("f3", h3[1], h3[2])]),
        ],
        header=f'"""{domain.replace("_", " ")} helpers (inter-function fragments)."""',
    )
    names1 = list(mod1.functions)
    # Intra-fonction : deux occurrences dans la meme fonction (et un mutant).
    s = fg._vocab_names(domain, rng, 4, taken)
    ni_a = {"x0": s[0], "x1": s[1], "y": "first_adj"}
    ni_b = {"x0": s[2], "x1": s[3], "y": "second_adj"}
    ba = fg.render_block(block, ni_a, 1)
    bb = fg.render_block(block, ni_b, 1, dead=variant_mode == "dead", split=variant_mode == "split")
    bm = fg.render_block(mutant, ni_b, 1)
    sig = ", ".join(f"{v}: int" for v in s)
    hi_name = _fname(domain, rng, "pairwise")
    hj_name = _fname(domain, rng, "pairwise_alt")
    hi = [f"def {hi_name}({sig}) -> int:"] + ba + bb + ["    return first_adj + second_adj"]
    hj = [f"def {hj_name}({sig}) -> int:"] + ba + bm + ["    return first_adj - second_adj"]
    mod2 = fg.build_host_module(
        [
            (hi_name, hi, [("ia", 1, 1 + len(ba)), ("ib", 1 + len(ba), 1 + len(ba) + len(bb))]),
            (hj_name, hj, [("ja", 1, 1 + len(ba)), ("jb", 1 + len(ba), 1 + len(ba) + len(bm))]),
        ],
        header=f'"""{domain.replace("_", " ")} intra-function duplicated blocks."""',
    )

    def helper(lines: list[str], names: dict[str, str], tag: str) -> str:
        return fg.helper_source(lines, [names["x0"], names["x1"]], names["y"], f"frag_{tag}")

    path1 = f"{domain}/{fam}/inter_fragments.py"
    path2 = f"{domain}/{fam}/intra_fragments.py"
    out = []
    for tag, intent, rk, (lf, ln), (rf, rn) in (
        ("frag:inter:" + variant_mode, "positive", "inter_fn", ("f1", n1), ("f2", n2)),
        ("frag:inter:negative", "negative", "inter_fn", ("f1", n1), ("f3", n3)),
    ):
        lfn, rfn = names1[int(lf[1]) - 1], names1[int(rf[1]) - 1]
        out.append(
            {
                "kind": "fragment",
                "split": split,
                "family": fam,
                "domain": domain,
                "repo": repo,
                "task": "fragment",
                "relation": rk,
                "intent": intent,
                "tag": tag,
                "left": {
                    "path": path1,
                    "text": mod1.text,
                    "fn": lfn,
                    "function": mod1.functions[lfn],
                    "region": mod1.fragments[lf],
                    "scope": "fragment",
                },
                "right": {
                    "path": path1,
                    "text": mod1.text,
                    "fn": rfn,
                    "function": mod1.functions[rfn],
                    "region": mod1.fragments[rf],
                    "scope": "fragment",
                },
                "proof": (
                    helper(_span_text(mod1.text, mod1.fragments[lf]).split("\n"), ln, "l"),
                    helper(_span_text(mod1.text, mod1.fragments[rf]).split("\n"), rn, "r"),
                ),
            }
        )
    for tag, intent, fn, (la, lnm), (rb, rnm) in (
        ("frag:intra:" + variant_mode, "positive", hi_name, ("ia", ni_a), ("ib", ni_b)),
        ("frag:intra:negative", "negative", hj_name, ("ja", ni_a), ("jb", ni_b)),
    ):
        out.append(
            {
                "kind": "fragment",
                "split": split,
                "family": fam,
                "domain": domain,
                "repo": repo,
                "task": "fragment",
                "relation": "intra_fn",
                "intent": intent,
                "tag": tag,
                "left": {
                    "path": path2,
                    "text": mod2.text,
                    "fn": fn,
                    "function": mod2.functions[fn],
                    "region": mod2.fragments[la],
                    "scope": "fragment",
                },
                "right": {
                    "path": path2,
                    "text": mod2.text,
                    "fn": fn,
                    "function": mod2.functions[fn],
                    "region": mod2.fragments[rb],
                    "scope": "fragment",
                    "ordinal": 1,
                },
                "proof": (
                    helper(_span_text(mod2.text, mod2.fragments[la]).split("\n"), lnm, "l"),
                    helper(_span_text(mod2.text, mod2.fragments[rb]).split("\n"), rnm, "r"),
                ),
            }
        )
    return out


def _retrieval_candidates(split: str, index: int) -> list[dict[str, Any]]:
    rng = _rng("retrieval", split, index)
    domain = fg.DOMAINS[(index * 13 + 5 + SPLITS.index(split)) % len(fg.DOMAINS)]
    pool = sha256_text(f"v21:retrieval:{split}:{index}")[:16]
    repo = f"synthetic/v21/dup/{domain}/retrieval-{pool}"
    query_id = sha256_text(f"v21:query:{split}:{index}")
    prog = fg.random_program(rng, domain)
    query = fg.render_program(
        prog, fg.Style(fname=_fname(domain, rng, "query"), names=fg.fresh_names(prog, rng))
    )
    docs: list[tuple[str, str, str]] = []
    p3 = fg.variant_type3(prog, rng)
    docs.append(
        (
            "relevant:T3",
            "positive",
            fg.render_program(
                p3, fg.Style(fname=_fname(domain, rng, "impl"), names=fg.fresh_names(p3, rng))
            ),
        )
    )
    docs.append(
        (
            "relevant:T4",
            "positive",
            fg.render_type4(
                prog,
                fg.Style(fname=_fname(domain, rng, "impl"), names=fg.fresh_names(prog, rng)),
                rng,
            ),
        )
    )
    if index % 3 == 0:
        docs.append(
            (
                "relevant:untyped",
                "positive",
                fg.render_program(
                    prog,
                    fg.Style(
                        fname=_fname(domain, rng, "impl"),
                        names=fg.fresh_names(prog, rng),
                        typed=False,
                    ),
                ),
            )
        )
    for j in range(2):
        mutant, kind = fg.mutate_program(fg.variant_type3(prog, rng) if j else prog, rng)
        docs.append(
            (
                f"hard_negative:{kind}",
                "negative",
                fg.render_program(
                    mutant,
                    fg.Style(fname=_fname(domain, rng, "impl"), names=fg.fresh_names(mutant, rng)),
                ),
            )
        )
    docs.append(("boilerplate", "boilerplate", fg.boilerplate_class(rng, domain, index)))
    attempts = 0
    while sum(1 for d in docs if d[0] == "distractor") < 5 and attempts < 200:
        attempts += 1
        other = fg.random_program(rng, domain)
        if len(other.params) != len(prog.params) or len(other.bool_params) != len(prog.bool_params):
            continue
        docs.append(
            (
                "distractor",
                "negative",
                fg.render_program(
                    other,
                    fg.Style(fname=_fname(domain, rng, "impl"), names=fg.fresh_names(other, rng)),
                ),
            )
        )
    out = []
    qpath = f"queries/{sha256_text(query)[:12]}.py"
    for tag, intent, text in docs:
        doc_id = sha256_text(f"{pool}:{text}")[:12]
        out.append(
            {
                "kind": "retrieval",
                "split": split,
                "family": pool,
                "domain": domain,
                "repo": repo,
                "task": "retrieval",
                "relation": "inter_file",
                "intent": intent,
                "tag": tag,
                "query_id": query_id,
                "left": {
                    "path": qpath,
                    "text": query,
                    "fn": query.split("(")[0][4:],
                    "function": _whole(query),
                    "region": _whole(query),
                    "scope": "function",
                },
                "right": {
                    "path": f"corpus/{doc_id}.py",
                    "text": text,
                    "fn": f"doc_{doc_id}",
                    "function": _whole(text),
                    "region": _whole(text),
                    "scope": "function",
                },
                "proof": None if intent == "boilerplate" else (query, text),
            }
        )
    return out


def _f_candidates(split: str, index: int) -> list[dict[str, Any]]:
    rng = _rng("indeterminate", split, index)
    domain = fg.DOMAINS[(index * 17 + 9 + SPLITS.index(split)) % len(fg.DOMAINS)]
    fam = sha256_text(f"v21:F:{split}:{index}")[:16]
    repo = f"synthetic/v21/dup/{domain}/dynamic-{fam}"
    kind, left, right = fg.dynamic_pair(rng, domain, index)
    if index % 3 == 2:
        # Fragment : corps des deux fonctions dans un meme module.
        mod = fg.build_host_module(
            [
                ("l", left.rstrip("\n").split("\n"), [("l", 1, len(left.rstrip().split("\n")))]),
                ("r", right.rstrip("\n").split("\n"), [("r", 1, len(right.rstrip().split("\n")))]),
            ],
            header=f'"""{domain.replace("_", " ")} dynamic dispatch."""',
        )
        lfn, rfn = left.split("(")[0][4:], right.split("(")[0][4:]
        path = f"{domain}/{fam}/dynamic.py"
        return [
            {
                "kind": "F",
                "split": split,
                "family": fam,
                "domain": domain,
                "repo": repo,
                "task": "fragment",
                "relation": "inter_fn",
                "intent": "undetermined",
                "tag": f"F:{kind}",
                "left": {
                    "path": path,
                    "text": mod.text,
                    "fn": lfn,
                    "function": mod.functions["l"],
                    "region": mod.fragments["l"],
                    "scope": "fragment",
                },
                "right": {
                    "path": path,
                    "text": mod.text,
                    "fn": rfn,
                    "function": mod.functions["r"],
                    "region": mod.fragments["r"],
                    "scope": "fragment",
                },
                "proof": (left, right),
            }
        ]
    return [
        {
            "kind": "F",
            "split": split,
            "family": fam,
            "domain": domain,
            "repo": repo,
            "task": "function",
            "relation": "inter_file",
            "intent": "undetermined",
            "tag": f"F:{kind}",
            "left": {
                "path": f"{domain}/{fam}/left.py",
                "text": left,
                "fn": left.split("(")[0][4:],
                "function": _whole(left),
                "region": _whole(left),
                "scope": "function",
            },
            "right": {
                "path": f"{domain}/{fam}/right.py",
                "text": right,
                "fn": right.split("(")[0][4:],
                "function": _whole(right),
                "region": _whole(right),
                "scope": "function",
            },
            "proof": (left, right),
        }
    ]


def _views(left_text: str, right_text: str, proof_ids: Sequence[str]) -> list[dict[str, Any]]:
    from .fragment_extractor import build_resolution_views

    return build_resolution_views(left_text, right_text, proof_ids=list(proof_ids))


def _dup_row_from_candidate(
    cand: Mapping[str, Any], proof: Mapping[str, Any] | None, sink: BlobSink
) -> dict[str, Any] | None:
    """Assemble une ligne ``dup_v2/1`` si la preuve confirme l'intention."""
    intent = cand["intent"]
    formal = label_from_proof(proof) if proof is not None else None
    if intent == "positive" and formal not in {"A", "B"}:
        return None
    if intent == "negative" and formal != "D":
        return None
    if intent == "undetermined" and formal != "F":
        return None
    label = "E" if intent == "boilerplate" else str(formal)
    sides = {}
    for key in ("left", "right"):
        spec = cand[key]
        sides[key] = make_side(
            sink,
            repo=cand["repo"],
            path=spec["path"],
            text=spec["text"],
            fn_name=spec["fn"],
            function=tuple(spec["function"]),
            region=tuple(spec["region"]),
            scope=spec["scope"],
            ordinal=int(spec.get("ordinal", 0)),
        )
    left_region = _span_text(cand["left"]["text"], tuple(cand["left"]["region"]))
    right_region = _span_text(cand["right"]["text"], tuple(cand["right"]["region"]))
    clone_type = classify_clone_type(left_region, right_region)
    proof_ids = [str(proof["proof_artifact"])] if proof and proof.get("proof_artifact") else []
    oracle_doc = oracle_record(
        proof or {"relation": "boilerplate", "proof_level": "P1_HEURISTIC"},
        left_source=cand["proof"][0] if cand.get("proof") else left_region,
        right_source=cand["proof"][1] if cand.get("proof") else right_region,
        extra={
            "candidate": cand["tag"],
            "family": cand["family"],
            "intent": intent,
            "proof_objects": list(cand["proof"]) if cand.get("proof") else None,
            "data_version": DATA_VERSION,
        },
    )
    oracle = sink.add_json(oracle_doc)
    positive = label in {"A", "B"}
    negative = label in {"D", "E"}
    relevant: bool | None = positive if label != "F" else None
    row = {
        "schema": SCHEMA_DUP_V2,
        "id": sha256_text(
            canonical_json(
                {
                    "v21": cand["tag"],
                    "family": cand["family"],
                    "left": sides["left"]["blob"],
                    "right": sides["right"]["blob"],
                    "lr": sides["left"]["region"],
                    "rr": sides["right"]["region"],
                    "label": label,
                }
            )
        ),
        "component": "",
        "family": sha256_text(f"v21:{cand['kind']}:{cand['family']}"),
        "chain": sha256_text(f"v21:chain:{cand['family']}:{cand['tag']}"),
        "split": cand["split"],
        "task": cand["task"],
        "query_id": cand.get("query_id"),
        "left": sides["left"],
        "right": sides["right"],
        "relation": cand["relation"],
        "clone_type": clone_type,
        "label": label,
        "applicable": True,
        "duplicate": True if positive else (False if negative else None),
        "factorable": True if positive else (False if negative else None),
        "relevant": relevant,
        "boilerplate": label == "E",
        "hard_negative": label == "E" or (label == "D" and cand["tag"] != "distractor"),
        "oracle": oracle,
        "gold_pairs": [[dict(sides["left"]["region"]), dict(sides["right"]["region"])]]
        if positive
        else [],
        "bindings": None,
        "reason_codes": [
            f"v21_formal/{cand['kind']}/{cand['tag']}",
            f"sci:{(proof or {}).get('proof_level', 'none')}",
            f"domain:{cand['domain']}",
        ],
        "negative_source": (f"v21_{cand['tag']}" if negative else None),
        "sampling_probability": 1.0,
        "views": _views(left_region, right_region, proof_ids if label in {"A", "B", "D"} else []),
    }
    return row


# --- Correction des lignes dup existantes ------------------------------------------


def relabel_existing_dup(
    rows: list[dict[str, Any]],
    texts: Mapping[str, bytes],
    prover: SciProver,
    cache: dict[str, dict[str, Any]],
    sink: BlobSink,
) -> dict[str, Any]:
    stats: Counter[str] = Counter()
    pairs: list[tuple[str, str, str]] = []
    regions: dict[str, tuple[str, str]] = {}
    for row in rows:
        left = texts.get(row["left"]["blob"], b"")
        right = texts.get(row["right"]["blob"], b"")
        lt = textwrap.dedent(_region_text(left, row["left"]["region"]))
        rt = textwrap.dedent(_region_text(right, row["right"]["region"]))
        regions[row["id"]] = (lt, rt)
        old = row.get("clone_type")
        row["clone_type"] = classify_clone_type(lt, rt)
        stats[f"clone_type:{old}->{row['clone_type']}"] += 1
        if row["task"] == "function" and row["label"] in {"A", "B", "C", "D"}:
            pairs.append((row["id"], lt, rt))
    _log(f"preuves sci sur {len(pairs)} paires fonction existantes")
    proofs = _prove_cached(prover, pairs, cache)
    for row in rows:
        old_label = row["label"]
        proof = proofs.get(row["id"])
        formal = label_from_proof(proof) if proof else None
        lt, rt = regions[row["id"]]
        new_label = old_label
        if formal in {"A", "B"}:
            new_label = formal
        elif formal == "D" and old_label in {"A", "B", "C", "D"}:
            new_label = "D"
        elif old_label == "B":
            # Ancien B sans preuve conditionnelle verifiee : equivalence
            # seulement dynamique (oracle Docker) => C.
            new_label = "C"
        stats[f"label:{old_label}->{new_label}"] += 1
        if new_label == old_label and formal is None:
            continue
        row["label"] = new_label
        if new_label in {"A", "B", "C"}:
            row["duplicate"] = True
            row["relevant"] = True
            row["applicable"] = True
            if row.get("factorable") is None:
                row["factorable"] = True
            row["hard_negative"] = False
            row["negative_source"] = None
            if not row.get("gold_pairs"):
                row["gold_pairs"] = [[dict(row["left"]["region"]), dict(row["right"]["region"])]]
        else:
            row["duplicate"] = False
            row["factorable"] = False
            row["relevant"] = False
            row["hard_negative"] = True
            row["negative_source"] = row.get("negative_source") or "sci_counterexample"
            row["gold_pairs"] = []
        artifact = (proof or {}).get("proof_artifact")
        if artifact and new_label in {"A", "B", "D"}:
            for view in row["views"]:
                view["proof_ids"] = [str(artifact)] if view["r"] > 0 else []
            codes = [c for c in row["reason_codes"] if not str(c).startswith("sci:")]
            row["reason_codes"] = codes + [f"sci:{proof['proof_level']}"]
        doc = oracle_record(
            proof or {"relation": "unknown"},
            left_source=lt,
            right_source=rt,
            extra={
                "previous_oracle": row["oracle"],
                "previous_label": old_label,
                "data_version": DATA_VERSION,
            },
        )
        row["oracle"] = sink.add_json(doc)
    return dict(sorted(stats.items()))


# --- perf_v2 -----------------------------------------------------------------------


def _hotspot_span(text: str, marker: str) -> tuple[int, int]:
    lines = text.split("\n")
    offsets = [0]
    for line in lines:
        offsets.append(offsets[-1] + len((line + "\n").encode("utf-8")))
    for index, line in enumerate(lines):
        if marker in line:
            indent = len(line) - len(line.lstrip(" "))
            end_line = index
            if line.rstrip().endswith(":"):
                for j in range(index + 1, len(lines)):
                    nxt = lines[j]
                    if nxt.strip() and len(nxt) - len(nxt.lstrip(" ")) <= indent:
                        break
                    if nxt.strip():
                        end_line = j
            start = offsets[index] + len(line[:indent].encode("utf-8"))
            end = offsets[end_line] + len(lines[end_line].encode("utf-8"))
            return start, end
    return 0, len(text.encode("utf-8"))


def _perf_sample(
    *,
    sink: BlobSink,
    repo: str,
    path: str,
    text: str,
    split: str,
    template: str,
    sizes: Sequence[int],
    measure: Mapping[str, Any] | None,
    classes: list[int | None],
    opaque: tuple[bool, bool],
    hotspot: tuple[str, tuple[int, int]],
    oracle_doc: Mapping[str, Any],
    seed: int,
) -> dict[str, Any]:
    from .fragment_extractor import build_resolution_views

    blob = sink.add_text(text)
    ir_bytes = _ir_content(text)
    ir = sha256_bytes(ir_bytes)
    sink.blobs[ir] = ir_bytes
    scenario = sha256_text(
        canonical_json(
            {
                "template": template,
                "sizes": list(sizes),
                "seed": seed,
                "distribution": "uniform[0,997]",
                "v": DATA_VERSION,
            }
        )
    )
    environment = sha256_text(canonical_json({"protocol": MEASURE_PROTOCOL, "python": "3.13"}))
    is_opaque = any(opaque)
    if measure is not None and not is_opaque:
        baseline = make_measure(
            cpu_ns=[int(v) for v in measure["cpu_ns"]],
            wall_ns=[int(v) for v in measure["wall_ns"]],
            peak_extra_bytes=[int(v) for v in measure["peak"]],
            allocated_bytes=None,
            ops=None,
            censored=False,
            protocol=MEASURE_PROTOCOL_SHA,
        )
        targets: list[float | None] = [
            None,
            math.log1p(float(measure["peak"][-1])),
            None,
            None,
            None,
        ]
    else:
        baseline = make_measure(
            cpu_ns=[0],
            wall_ns=[0],
            peak_extra_bytes=[0],
            allocated_bytes=None,
            ops=None,
            censored=True,
            protocol=MEASURE_PROTOCOL_SHA,
        )
        targets = [None, None, None, None, None]
    kind, (h0, h1) = hotspot
    views_objects = build_resolution_views(text, text)
    sample = {
        "schema": SCHEMA_PERF_V2,
        "id": sha256_text(canonical_json({"v21": template, "repo": repo, "blob": blob})),
        "component": "",
        "repo": repo,
        "revision": REVISION,
        "path": path,
        "spdx": SPDX,
        "blob": blob,
        "fn_id": sha256_text(f"{repo}:{path}:solve:{blob}"),
        "region": make_span(*_whole(text)),
        "ir": ir,
        "split": split,
        "scenario": scenario,
        "environment": environment,
        "n": int(max(sizes)) if sizes else None,
        "m": None,
        "k": None,
        "graph": sha256_text(canonical_json({"template": template, "sites": [kind]})),
        "site_rows": sha256_text(canonical_json({"sites": [[h0, h1, kind]]})),
        "context": sha256_text(
            canonical_json({"n": max(sizes) if sizes else None, "template": template})
        ),
        "static_report": sink.add_json(
            {"template": template, "classes": classes, "opaque": list(opaque)}
        ),
        "baseline": baseline,
        "alternatives": [],
        "reference": None,
        "opaque": [bool(opaque[0]), bool(opaque[1])],
        "classes": [None, None] if is_opaque else list(classes),
        "targets": targets,
        "optimal": None,
        "actionable": None,
        "uncertain": bool(is_opaque),
        "hotspot_ids": [f"{kind}:{h0}-{h1}"],
        "oracle": sink.add_json(oracle_doc),
        "views": [sha256_text(canonical_json(view)) for view in views_objects],
    }
    return sample


def build_perf_rows(
    sink: BlobSink, *, parallel: int, prover: SciProver
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    jobs: list[dict[str, Any]] = []
    specs: dict[str, dict[str, Any]] = {}
    for template in PERF_TEMPLATES:
        for split in SPLITS:
            for index in range(PERF_PER_TEMPLATE[split]):
                rng = _rng("perf", template.key, split, index)
                domain = fg.DOMAINS[rng.randrange(len(fg.DOMAINS))]
                taken: set[str] = set()
                key, a, b = fg._vocab_names(domain, rng, 3, taken)
                names = {"k": key, "a": a, "b": b, "c": rng.randint(2, 9), "m": rng.randint(5, 13)}
                text = render_perf_source(
                    template.body,
                    names=names,
                    doc=(
                        f"{domain.replace('_', ' ')}: {template.key.replace('_', ' ')} "
                        f"({split}-{index})"
                    ),
                )
                job_id = sha256_text(f"{template.key}:{split}:{index}:{text}")[:24]
                jobs.append(
                    {
                        "id": job_id,
                        "source": text,
                        "sizes": list(template.sizes),
                        "input": {
                            "keys": {key: template.input_kind},
                            "seed": rng.randint(1, 10**6),
                        },
                        "timeout": 90,
                    }
                )
                specs[job_id] = {
                    "template": template,
                    "split": split,
                    "domain": domain,
                    "text": text,
                    "names": names,
                    "index": index,
                }
    _log(f"mesures Docker perf: {len(jobs)} jobs")
    measured = _measure_cached(jobs, batch_size=24, parallel=parallel)
    rows: list[dict[str, Any]] = []
    stats: Counter[str] = Counter()
    for job in jobs:
        spec = specs[job["id"]]
        template = spec["template"]
        result = measured.get(job["id"])
        if not result or "error" in result:
            stats["measure_failed"] += 1
            continue
        verdict = verify_measurement(result, template.cpu, template.ram)
        classes = verdict["classes"]
        stats[f"cpu_verified:{verdict['cpu']['verified']}"] += 1
        stats[f"ram_verified:{verdict['peak_ram']['verified']}"] += 1
        if classes[0] is None and classes[1] is None:
            stats["dropped_unverified"] += 1
            continue
        repo = f"synthetic/v21/perf/{spec['domain']}/{template.key}-{job['id'][:12]}"
        marker = template.hotspot.format(**spec["names"])
        rows.append(
            _perf_sample(
                sink=sink,
                repo=repo,
                path=f"{spec['domain']}/{template.key}.py",
                text=spec["text"],
                split=spec["split"],
                template=template.key,
                sizes=template.sizes,
                measure=result,
                classes=classes,
                opaque=(False, False),
                hotspot=(template.key, _hotspot_span(spec["text"], marker)),
                oracle_doc={
                    "kind": "sci_data_v2/perf_oracle/v21",
                    "template": template.key,
                    "static_classes": [template.cpu, template.ram],
                    "measurement": result,
                    "verification": verdict,
                    "protocol": MEASURE_PROTOCOL,
                },
                seed=job["input"]["seed"],
            )
        )
    # Opaques dominants.
    opaque_specs = []
    for split in SPLITS:
        for index in range(OPAQUE_NEW[split]):
            rng = _rng("opaque", split, index)
            key_t, opaque, body = OPAQUE_TEMPLATES[
                (index + SPLITS.index(split)) % len(OPAQUE_TEMPLATES)
            ]
            domain = fg.DOMAINS[rng.randrange(len(fg.DOMAINS))]
            taken = set()
            key, a, b = fg._vocab_names(domain, rng, 3, taken)
            text = render_perf_source(
                body,
                names={"k": key, "a": a, "b": b},
                doc=f"{domain.replace('_', ' ')}: {key_t} ({split}-{index})",
            )
            opaque_specs.append((split, index, key_t, opaque, domain, text, b))
    cost = prover.estimate_many([(f"{s}:{i}", t) for s, i, _k, _o, _d, t, _b in opaque_specs])
    for split, index, key_t, opaque, domain, text, bname in opaque_specs:
        answer = cost.get(f"{split}:{index}") or {}
        statuses = [answer.get("cpu_status"), answer.get("ram_status")]
        # Axe opaque confirme : sci ne borne pas cet axe (partial/unknown).
        confirmed = not answer.get("error") and all(
            statuses[axis] != "bounded" for axis in (0, 1) if opaque[axis]
        )
        if not confirmed:
            stats["opaque_not_confirmed"] += 1
            continue
        repo = f"synthetic/v21/perf/{domain}/{key_t}-{sha256_text(text)[:12]}"
        lines = text.split("\n")
        marker = next((ln.strip() for ln in lines if f"{bname} = " in ln), lines[-2].strip())
        rows.append(
            _perf_sample(
                sink=sink,
                repo=repo,
                path=f"{domain}/{key_t}.py",
                text=text,
                split=split,
                template=key_t,
                sizes=[],
                measure=None,
                classes=[None, None],
                opaque=opaque,
                hotspot=("opaque_call", _hotspot_span(text, marker)),
                oracle_doc={
                    "kind": "sci_data_v2/perf_oracle/v21",
                    "template": key_t,
                    "opaque": list(opaque),
                    "sci_estimate_resource_cost": answer,
                },
                seed=index,
            )
        )
        stats["opaque_rows"] += 1
    return rows, dict(sorted(stats.items()))


def verify_seed_classes(parallel: int) -> tuple[dict[str, list[int | None]], dict[str, Any]]:
    """Verifie par pattern W2B les classes [cpu, pic] du code de base."""
    import sci_data_v2_seeds as seeds_api

    by_pattern: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for record in seeds_api.iter_perf_records(seed=42, count_per_domain=250):
        by_pattern[record["pattern"]].append(record)
    jobs = []
    meta: dict[str, tuple[str, int | None, int | None]] = {}
    for pattern, records in sorted(by_pattern.items()):
        rng = _rng("seed-verify", pattern)
        sample = rng.sample(records, min(SEED_SAMPLES_PER_PATTERN, len(records)))
        cpu_static = CLASS_CODES.get(str(sample[0]["suboptimal_class"]))
        ram_static = CLASS_CODES.get(SEED_STATIC_PEAK_CLASS[pattern])
        for record in sample:
            sizes = [int(spec["size"]) for spec in record["input_specs"]]
            inputs = {
                str(spec["size"]): seeds_api.make_inputs(
                    record["domain"], int(spec["size"]), int(spec["seed"])
                )
                for spec in record["input_specs"]
            }
            job_id = sha256_text(record["template_id"])[:24]
            jobs.append(
                {
                    "id": job_id,
                    "source": record["reference_source"],
                    "sizes": sizes,
                    "inputs": inputs,
                    "timeout": 120,
                }
            )
            meta[job_id] = (pattern, cpu_static, ram_static)
    _log(f"verification Docker des patterns W2B: {len(jobs)} jobs")
    measured = _measure_cached(jobs, batch_size=6, parallel=parallel)
    votes: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for job in jobs:
        pattern, cpu_static, ram_static = meta[job["id"]]
        result = measured.get(job["id"])
        if not result or "error" in result:
            votes[pattern].append({"error": True})
            continue
        votes[pattern].append(verify_measurement(result, cpu_static, ram_static))
    classes: dict[str, list[int | None]] = {}
    report: dict[str, Any] = {}
    for pattern, items in sorted(votes.items()):
        _p, cpu_static, ram_static = next(v for v in meta.values() if v[0] == pattern)
        ok_items = [item for item in items if "error" not in item]
        cpu_ok = sum(1 for item in ok_items if item["cpu"]["verified"])
        ram_ok = sum(1 for item in ok_items if item["peak_ram"]["verified"])
        need = max(1, math.ceil(0.75 * len(items)))
        classes[pattern] = [
            cpu_static if cpu_ok >= need else None,
            ram_static if ram_ok >= need else None,
        ]
        report[pattern] = {
            "static": [cpu_static, ram_static],
            "samples": len(items),
            "cpu_verified": cpu_ok,
            "ram_verified": ram_ok,
            "cpu_empirical": Counter(item["cpu"]["empirical"] for item in ok_items).most_common(3),
            "ram_empirical": Counter(
                item["peak_ram"]["empirical"] for item in ok_items
            ).most_common(3),
            "retained": classes[pattern],
        }
    return classes, report


def fix_seed_perf_classes(
    rows: list[dict[str, Any]], classes_by_pattern: Mapping[str, list[int | None]]
) -> dict[str, int]:
    import sci_data_v2_seeds as seeds_api

    pattern_of: dict[str, str] = {}
    for record in seeds_api.iter_perf_records(seed=42, count_per_domain=250):
        pattern_of[f"seeds:python:42:{record['template_id']}"] = record["pattern"]
    stats: Counter[str] = Counter()
    for row in rows:
        if not str(row.get("repo", "")).startswith("synthetic/seeds/"):
            continue
        pattern = pattern_of.get(str(row.get("revision")))
        if pattern is None:
            stats["unmatched"] += 1
            continue
        if any(row.get("opaque") or []):
            continue
        new = list(classes_by_pattern.get(pattern, [None, None]))
        stats[f"{row['classes']}->{new}"] += 1
        row["classes"] = new
    return dict(stats)


# --- Ecriture atomique ---------------------------------------------------------------


def _leakage_precheck(
    dup_rows: Sequence[Mapping[str, Any]], perf_rows: Sequence[Mapping[str, Any]]
) -> list[str]:
    token_splits: dict[str, set[str]] = defaultdict(set)
    repo_splits: dict[str, set[str]] = defaultdict(set)
    for dataset, rows in ((DATASET_DUP, dup_rows), (DATASET_PERF, perf_rows)):
        for row in rows:
            for token in row_identity_tokens(row, dataset):
                token_splits[token].add(row["split"])
            repo_splits[_row_repo(row, dataset)].add(row["split"])
    bad = [t for t, s in token_splits.items() if len(s) > 1]
    bad += [f"repo:{r}" for r, s in repo_splits.items() if len(s) > 1]
    return bad


def _row_group(row: Mapping[str, Any], dataset: str) -> str:
    if dataset == DATASET_DUP:
        return f"dup:{row.get('query_id') or row.get('family')}"
    return f"perf:{row.get('repo')}"


def _drop_cross_split_groups(
    root: Path,
    dup_rows: Sequence[Mapping[str, Any]],
    perf_rows: Sequence[Mapping[str, Any]],
    new_dup: list[dict[str, Any]],
    new_perf: list[dict[str, Any]],
) -> tuple[list[dict[str, Any]], list[dict[str, Any]], dict[str, int]]:
    """Ecarte toute famille/pool generee dont un jeton d'identite appartient deja
    a un autre split (donnees existantes, registre ou famille deja retenue)."""
    token_split: dict[str, str] = {}
    for dataset, rows in ((DATASET_DUP, dup_rows), (DATASET_PERF, perf_rows)):
        for row in rows:
            for token in row_identity_tokens(row, dataset):
                token_split.setdefault(token, str(row["split"]))
    registry_path = root / "component_registry.sqlite"
    conn = sqlite3.connect(f"file:{registry_path}?mode=ro", uri=True)
    try:
        registry_tokens = conn.execute(
            "SELECT t.token, c.split FROM component_tokens t JOIN components c "
            "ON c.component = t.component"
        ).fetchall()
    finally:
        conn.close()
    for token, split in registry_tokens:
        token_split.setdefault(str(token), str(split))
    groups: dict[tuple[str, str], list[tuple[str, dict[str, Any]]]] = defaultdict(list)
    for dataset, rows in ((DATASET_DUP, new_dup), (DATASET_PERF, new_perf)):
        for row in rows:
            groups[(dataset, _row_group(row, dataset))].append((dataset, row))
    dropped: set[tuple[str, str]] = set()
    for key in sorted(groups):
        members = groups[key]
        splits = {str(row["split"]) for _d, row in members}
        tokens = {t for dataset, row in members for t in row_identity_tokens(row, dataset)}
        clash = len(splits) != 1 or any(
            token_split.get(token, next(iter(splits))) != next(iter(splits)) for token in tokens
        )
        if clash:
            dropped.add(key)
            continue
        for token in tokens:
            token_split.setdefault(token, next(iter(splits)))
    kept_dup = [r for r in new_dup if (DATASET_DUP, _row_group(r, DATASET_DUP)) not in dropped]
    kept_perf = [
        r for r in new_perf if (DATASET_PERF, _row_group(r, DATASET_PERF)) not in dropped
    ]
    stats = {
        "cross_split_groups_dropped": len(dropped),
        "cross_split_rows_dropped": len(new_dup) + len(new_perf) - len(kept_dup) - len(kept_perf),
    }
    return kept_dup, kept_perf, stats


def _write_pack(
    root: Path, conn: sqlite3.Connection, blobs: Mapping[str, bytes], pack_index: int
) -> dict[str, Any] | None:
    known = set()
    items = sorted(blobs)
    for start in range(0, len(items), 500):
        chunk = items[start : start + 500]
        marks = ",".join("?" * len(chunk))
        known.update(
            r[0] for r in conn.execute(f"SELECT sha FROM blobs WHERE sha IN ({marks})", chunk)
        )
    fresh = [sha for sha in items if sha not in known]
    if not fresh:
        return None
    relative = f"blobs/packs/pack-{pack_index:05d}.zst"
    path = root / relative
    if path.exists():
        raise RepairError(f"pack deja present: {relative}")
    tmp = path.with_suffix(".zst.tmp-v21")
    logical = 0
    with (
        tmp.open("wb") as raw,
        zstd.ZstdCompressor(level=ZSTD_LEVEL).stream_writer(raw, closefd=False) as stream,
    ):
        for sha in fresh:
            content = blobs[sha]
            stream.write(f"{sha} {len(content)}\n".encode("ascii"))
            stream.write(content)
            logical += len(content)
    os.replace(tmp, path)
    entry = {
        "path": relative,
        "sha256": _sha256_file(path),
        "disk_bytes": path.stat().st_size,
        "logical_bytes": logical,
        "blob_count": len(fresh),
    }
    conn.execute(
        "INSERT INTO blob_packs(path, sha256, disk_bytes, logical_bytes, blob_count) "
        "VALUES (?, ?, ?, ?, ?)",
        (relative, entry["sha256"], entry["disk_bytes"], logical, len(fresh)),
    )
    conn.executemany(
        "INSERT INTO blobs(sha, pack, logical_bytes) VALUES (?, ?, ?)",
        [(sha, relative, len(blobs[sha])) for sha in fresh],
    )
    return entry


def _disk_bytes(root: Path) -> int:
    """Disque reel (comme ``verify``), hors sauvegarde/staging transitoires."""
    excluded = {root / name for name in DISK_EXCLUDED_ROOT_FILES}
    total = 0
    for dirpath, dirs, files in os.walk(root):
        if Path(dirpath) == root:
            dirs[:] = [d for d in dirs if d not in {".v21_backup", ".v21_staging"}]
        for name in files:
            path = Path(dirpath) / name
            if path in excluded or path.is_symlink():
                continue
            with contextlib.suppress(OSError):
                total += path.stat().st_size
    return total


def _write_dataset_shards(
    root: Path,
    dataset: str,
    rows: Sequence[dict[str, Any]],
    conn: sqlite3.Connection,
    staging: Path,
) -> tuple[list[dict[str, Any]], Counter[str], Counter[str]]:
    by_split: Counter[str] = Counter()
    by_label: Counter[str] = Counter()
    shards: list[dict[str, Any]] = []
    keep_meta = {
        str(eid): (sid, stratum)
        for eid, sid, stratum in conn.execute(
            "SELECT example_id, source_id, stratum FROM examples WHERE dataset=?", (dataset,)
        )
    }
    conn.execute("DELETE FROM examples WHERE dataset=?", (dataset,))
    conn.execute("DELETE FROM functions WHERE dataset=?", (dataset,))
    conn.execute("DELETE FROM shards WHERE dataset=?", (dataset,))
    per_split: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for row in rows:
        per_split[row["split"]].append(row)
    for split in SPLITS:
        entries = sorted(per_split.get(split, []), key=lambda r: str(r["id"]))
        if not entries:
            continue
        rel = f"{dataset}/{split}/shard-00000.parquet"
        target = staging / dataset / split / "shard-00000.parquet"
        raw_bytes, disk_bytes, sha = _write_parquet_shard(
            entries, dataset=dataset, path=target, split=split
        )
        for line_no, row in enumerate(entries, start=1):
            label = str(row["label"]) if dataset == DATASET_DUP else perf_label(row)
            by_split[split] += 1
            by_label[label] += 1
            conn.execute(
                """INSERT INTO examples (example_id, dataset, split, label, optimal, actionable,
                uncertain,
                canonical_repo, component, problem_family, template, source_id, stratum, shard_path,
                line_no, content_hash) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)""",
                (
                    str(row["id"]),
                    dataset,
                    split,
                    label,
                    1 if row.get("optimal") is True else 0,
                    1 if row.get("actionable") is True else 0,
                    1 if row.get("uncertain") is True else 0,
                    _row_repo(row, dataset),
                    str(row.get("component") or ""),
                    str(row.get("family") or row.get("scenario") or ""),
                    _row_template(row),
                    *keep_meta.get(str(row["id"]), ("", "")),
                    rel,
                    line_no,
                    example_content_hash(row),
                ),
            )
            for role, value in _function_roles(row, dataset):
                conn.execute(
                    "INSERT OR IGNORE INTO functions "
                    "(dataset, function_hash, first_example_id, role) "
                    "VALUES (?, ?, ?, ?)",
                    (dataset, sha256_text(value), str(row["id"]), role),
                )
        conn.execute(
            "INSERT INTO shards (dataset, split, shard_path, sha256, raw_bytes, disk_bytes, "
            "example_count) "
            "VALUES (?, ?, ?, ?, ?, ?, ?)",
            (dataset, split, rel, sha, raw_bytes, disk_bytes, len(entries)),
        )
        shards.append(
            {
                "path": rel,
                "split": split,
                "sha256": sha,
                "raw_bytes": raw_bytes,
                "disk_bytes": disk_bytes,
                "example_count": len(entries),
                "compression": "zstd",
            }
        )
    return shards, by_split, by_label


def _dataset_manifest(
    conn: sqlite3.Connection,
    dataset: str,
    rows: Sequence[dict[str, Any]],
    shards: list[dict[str, Any]],
    by_split: Counter[str],
    by_label: Counter[str],
    previous: Mapping[str, Any],
    extra: Mapping[str, Any],
) -> dict[str, Any]:
    logical, blob_count = conn.execute(
        "SELECT COALESCE(SUM(b.logical_bytes), 0), COUNT(*) FROM dataset_blobs d "
        "JOIN blobs b ON b.sha = d.sha "
        "WHERE d.dataset = ?",
        (dataset,),
    ).fetchone()
    digest = hashlib.sha256()
    first = True
    for (sha,) in conn.execute(
        "SELECT sha FROM dataset_blobs WHERE dataset=? ORDER BY sha", (dataset,)
    ):
        digest.update((sha if first else "\n" + sha).encode("ascii"))
        first = False
    unique_functions = conn.execute(
        "SELECT COUNT(*) FROM functions WHERE dataset=?", (dataset,)
    ).fetchone()[0]
    total_raw = sum(int(s["raw_bytes"]) for s in shards)
    total_disk = sum(int(s["disk_bytes"]) for s in shards)
    manifest = {k: v for k, v in previous.items() if k != "manifest_sha256"}
    counts = dict(manifest.get("counts") or {})
    counts.update(
        {
            "by_split": {split: int(by_split.get(split, 0)) for split in SPLITS},
            "by_label": dict(sorted(by_label.items())),
            "unique_functions": int(unique_functions),
        }
    )
    if "distinct_repos" in counts:
        counts["distinct_repos"] = len({_row_repo(row, dataset) for row in rows})
    manifest.update(
        {
            "data_version": DATA_VERSION,
            "max_shard_raw_bytes": max(int(s["raw_bytes"]) for s in shards),
            "max_shard_disk_bytes": max(int(s["disk_bytes"]) for s in shards),
            "total_examples": len(rows),
            "logical_dedup_bytes": int(logical),
            "total_raw_bytes": total_raw,
            "total_shard_disk_bytes": total_disk,
            "total_disk_bytes": total_disk,
            "shards": shards,
            "blob_count": int(blob_count),
            "logical_blobs_digest": digest.hexdigest(),
            "counts": counts,
            "dedup": {
                "kept_examples": len(rows),
                "dropped_duplicate_id": 0,
                "dropped_duplicate_content": 0,
                "input_examples": len(rows),
            },
            "leakage": {"ok": True, "quarantined": 0, "shared_component_registry": True},
            "v21_repair": dict(extra),
            "created_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        }
    )
    manifest["manifest_sha256"] = _manifest_digest(manifest)
    return manifest


def _dedup_new(
    rows: list[dict[str, Any]], seen_ids: set[str], seen_content: set[str]
) -> list[dict[str, Any]]:
    kept = []
    for row in rows:
        content = example_content_hash(row)
        if row["id"] in seen_ids or content in seen_content:
            continue
        seen_ids.add(row["id"])
        seen_content.add(content)
        kept.append(row)
    return kept


def run_repair(
    data_dir: str | Path,
    *,
    workers: int = 4,
    docker_parallel: int = 3,
    report_path: str | Path | None = None,
    limit_scale: float = 1.0,
    cache_dir: str | Path | None = None,
) -> dict[str, Any]:
    """Execute la correction v2.1 complete (atomique, avec retour arriere)."""
    root = Path(data_dir)
    started = time.time()
    top_manifest = json.loads((root / "manifest.json").read_text(encoding="utf-8"))
    if top_manifest.get("data_version") == DATA_VERSION:
        raise RepairError("donnees deja en v2.1")
    prover = SciProver(workers=workers)
    global _CACHE_DIR
    _CACHE_DIR = Path(cache_dir) if cache_dir is not None else None
    cache: dict[str, dict[str, Any]] = {}
    sink_dup = BlobSink()
    sink_perf = BlobSink()

    def scaled(plan: Mapping[str, int]) -> dict[str, int]:
        return {k: max(1, int(round(v * limit_scale))) for k, v in plan.items()}

    # 1. Lignes existantes.
    dup_rows = load_rows(root, DATASET_DUP)
    perf_rows = load_rows(root, DATASET_PERF)
    _log(f"lignes existantes dup={len(dup_rows)} perf={len(perf_rows)}")
    need = {row[s]["blob"] for row in dup_rows for s in ("left", "right")}
    texts = read_blobs(root, need)
    _log(f"sources lues {len(texts)}/{len(need)}")
    relabel_stats = relabel_existing_dup(dup_rows, texts, prover, cache, sink_dup)
    del texts

    # 2. Candidats dup nouveaux + preuves.
    candidates: list[dict[str, Any]] = []
    for split in SPLITS:
        for index in range(scaled(FUNCTION_FAMILIES)[split]):
            candidates.extend(_function_candidates(split, index))
        for index in range(scaled(FRAGMENT_FAMILIES)[split]):
            candidates.extend(_fragment_candidates(split, index))
        for index in range(scaled(RETRIEVAL_POOLS)[split]):
            candidates.extend(_retrieval_candidates(split, index))
        for index in range(scaled(F_PAIRS)[split]):
            candidates.extend(_f_candidates(split, index))
    pairs = [
        (str(i), c["proof"][0], c["proof"][1]) for i, c in enumerate(candidates) if c.get("proof")
    ]
    _log(f"preuves sci sur {len(pairs)} paires nouvelles ({len(candidates)} candidats)")
    proofs = _prove_cached(prover, pairs, cache)
    new_dup: list[dict[str, Any]] = []
    gen_stats: Counter[str] = Counter()
    for i, cand in enumerate(candidates):
        row = _dup_row_from_candidate(cand, proofs.get(str(i)), sink_dup)
        gen_stats[f"{cand['kind']}:{cand['intent']}:{'kept' if row else 'dropped'}"] += 1
        if row is not None:
            new_dup.append(row)
    # Pools retrieval : >= 1 pertinent et >= 1 distracteur, sinon retires.
    pools: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for row in new_dup:
        if row["task"] == "retrieval":
            pools[row["query_id"]].append(row)
    bad_pools = {
        q
        for q, items in pools.items()
        if not any(r["relevant"] for r in items) or all(r["relevant"] for r in items)
    }
    new_dup = [r for r in new_dup if r["task"] != "retrieval" or r["query_id"] not in bad_pools]
    gen_stats["retrieval_pools_dropped"] = len(bad_pools)

    # 3. perf.
    seed_classes, seed_report = verify_seed_classes(docker_parallel)
    seed_fix_stats = fix_seed_perf_classes(perf_rows, seed_classes)
    new_perf, perf_stats = build_perf_rows(sink_perf, parallel=docker_parallel, prover=prover)

    # 4. Deduplication et registre.
    seen_ids = {r["id"] for r in dup_rows}
    seen_content = {example_content_hash(r) for r in dup_rows}
    new_dup = _dedup_new(new_dup, seen_ids, seen_content)
    seen_ids_p = {r["id"] for r in perf_rows}
    seen_content_p = {example_content_hash(r) for r in perf_rows}
    new_perf = _dedup_new(new_perf, seen_ids_p, seen_content_p)
    new_dup, new_perf, conflict_stats = _drop_cross_split_groups(
        root, dup_rows, perf_rows, new_dup, new_perf
    )
    gen_stats.update(conflict_stats)
    backup = root / ".v21_backup"
    if backup.exists():
        shutil.rmtree(backup)
    backup.mkdir()
    for name in ("dup_v2", "perf_v2"):
        shutil.copytree(root / name, backup / name)
    for name in BACKUP_FILES:
        shutil.copy2(root / name, backup / name)
    staging = root / ".v21_staging"
    if staging.exists():
        shutil.rmtree(staging)
    new_pack_path: Path | None = None
    try:
        registry = SharedComponentRegistry(root / "component_registry.sqlite")
        try:
            assignment = registry.register_pinned(
                {DATASET_DUP: new_dup, DATASET_PERF: new_perf},
                {
                    DATASET_DUP: [r["split"] for r in new_dup],
                    DATASET_PERF: [r["split"] for r in new_perf],
                },
            )
            if not assignment.ok:
                raise RepairError(f"quarantaine registre: {assignment.quarantined[:5]}")
            for dataset, rows in ((DATASET_DUP, new_dup), (DATASET_PERF, new_perf)):
                for index, row in enumerate(rows):
                    row["component"] = assignment.components[row_key_for(dataset, index, row)]
            registry_stats = registry.stats()
        finally:
            registry.close()
        all_dup = dup_rows + new_dup
        all_perf = perf_rows + new_perf
        invalid = [(r["id"], validate_example_for_write(r, DATASET_DUP)) for r in all_dup]
        invalid = [item for item in invalid if item[1]]
        invalid += [
            (r["id"], e) for r in all_perf if (e := validate_example_for_write(r, DATASET_PERF))
        ]
        if invalid:
            raise RepairError(f"lignes invalides: {invalid[:3]}")
        for dataset, rows in ((DATASET_DUP, all_dup), (DATASET_PERF, all_perf)):
            hashes = Counter(example_content_hash(r) for r in rows)
            ids = Counter(r["id"] for r in rows)
            if max(hashes.values()) > 1 or max(ids.values()) > 1:
                raise RepairError(f"{dataset}: doublons id/contenu apres correction")
        leaks = _leakage_precheck(all_dup, all_perf)
        if leaks:
            raise RepairError(f"fuites inter-splits: {leaks[:5]}")
        # 5. Pack + index (transaction unique) + shards en staging.
        conn = sqlite3.connect(root / "index.sqlite", timeout=60)
        try:
            conn.execute("BEGIN")
            pack_index = int(conn.execute("SELECT COUNT(*) FROM blob_packs").fetchone()[0])
            all_blobs = {**sink_dup.blobs, **sink_perf.blobs}
            pack_entry = _write_pack(root, conn, all_blobs, pack_index)
            if pack_entry is not None:
                new_pack_path = root / pack_entry["path"]
            for dataset, sink in ((DATASET_DUP, sink_dup), (DATASET_PERF, sink_perf)):
                conn.executemany(
                    "INSERT OR IGNORE INTO dataset_blobs(dataset, sha) VALUES (?, ?)",
                    [(dataset, sha) for sha in sink.blobs],
                )
            manifests = {}
            extra = {
                DATASET_DUP: {
                    "relabel": relabel_stats,
                    "generation": dict(sorted(gen_stats.items())),
                    "new_rows": len(new_dup),
                    "sci_calls": prover.calls,
                },
                DATASET_PERF: {
                    "seed_class_verification": seed_report,
                    "seed_class_fix": seed_fix_stats,
                    "generation": perf_stats,
                    "new_rows": len(new_perf),
                },
            }
            for dataset, rows in ((DATASET_DUP, all_dup), (DATASET_PERF, all_perf)):
                previous = json.loads(
                    (root / dataset / "manifest.json").read_text(encoding="utf-8")
                )
                shards, by_split, by_label = _write_dataset_shards(
                    root, dataset, rows, conn, staging
                )
                manifests[dataset] = _dataset_manifest(
                    conn, dataset, rows, shards, by_split, by_label, previous, extra[dataset]
                )
                conn.execute(
                    "INSERT OR REPLACE INTO dataset_meta (dataset, manifest_json) VALUES (?, ?)",
                    (dataset, canonical_json(manifests[dataset])),
                )
            gate = production_audit_gate(conn)
            conn.commit()
        except BaseException:
            conn.rollback()
            raise
        finally:
            conn.close()
        with contextlib.closing(sqlite3.connect(root / "index.sqlite")) as checkpoint:
            checkpoint.execute("PRAGMA wal_checkpoint(TRUNCATE)")
        # 6. Permutation atomique des repertoires de shards.
        for dataset in (DATASET_DUP, DATASET_PERF):
            for split in SPLITS:
                src = staging / dataset / split / "shard-00000.parquet"
                dst = root / dataset / split / "shard-00000.parquet"
                dst.parent.mkdir(parents=True, exist_ok=True)
                os.replace(src, dst)
            path = root / dataset / "manifest.json"
            tmp = path.with_suffix(".json.tmp")
            tmp.write_text(
                json.dumps(manifests[dataset], sort_keys=True, indent=2, ensure_ascii=False) + "\n",
                encoding="utf-8",
            )
            os.replace(tmp, path)
        shutil.rmtree(staging, ignore_errors=True)
        # 7. Manifeste racine.
        logical_map = {
            d: int(manifests[d]["logical_dedup_bytes"]) for d in (DATASET_DUP, DATASET_PERF)
        }
        gate["logical_dedup_bytes"] = logical_map
        gate["required_logical_bytes"] = top_manifest.get("production_audit_gate", {}).get(
            "required_logical_bytes", 10_000_000_000
        )
        gate["logical_bytes_ok"] = all(
            v >= gate["required_logical_bytes"] for v in logical_map.values()
        )
        gate["ok"] = bool(gate["ok"] and gate["logical_bytes_ok"])
        packs = list(top_manifest.get("blob_packs") or [])
        if pack_entry is not None:
            packs.append(pack_entry)
        top = dict(top_manifest)
        top.pop("manifest_sha256", None)
        top.update(
            {
                "data_version": DATA_VERSION,
                "datasets": {
                    d: {
                        "manifest_sha256": m["manifest_sha256"],
                        "schema": m["schema"],
                        "total_examples": m["total_examples"],
                        "logical_dedup_bytes": m["logical_dedup_bytes"],
                        "total_raw_bytes": m["total_raw_bytes"],
                        "total_disk_bytes": m["total_disk_bytes"],
                    }
                    for d, m in manifests.items()
                },
                "logical_dedup_bytes": logical_map,
                "logical_dedup_bytes_total": sum(logical_map.values()),
                "blob_packs": packs,
                "blob_pack_count": len(packs),
                "blobs_written": int(top_manifest.get("blobs_written", 0))
                + (pack_entry or {}).get("blob_count", 0),
                "blobs_by_dataset": {d: int(manifests[d]["blob_count"]) for d in manifests},
                "shared_component_registry": registry_stats,
                "production_audit_gate": gate,
                "production_ready": bool(gate["ok"]),
                "total_examples": sum(m["total_examples"] for m in manifests.values()),
                "total_raw_bytes": sum(m["total_raw_bytes"] for m in manifests.values()),
                "v21_repair": {
                    "duration_s": round(time.time() - started, 1),
                    "seed": REPAIR_SEED,
                    "new_dup_rows": len(new_dup),
                    "new_perf_rows": len(new_perf),
                },
                "created_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            }
        )
        for name in ("component_registry.sqlite-wal",):
            wal = root / name
            if wal.exists() and wal.stat().st_size:
                with contextlib.closing(sqlite3.connect(root / "component_registry.sqlite")) as reg:
                    reg.execute("PRAGMA wal_checkpoint(TRUNCATE)")
        disk = _disk_bytes(root)
        top["disk_bytes"] = disk
        top["total_disk_bytes"] = disk
        top["disk_to_logical_ratio"] = round(disk / sum(logical_map.values()), 6)
        top["manifest_sha256"] = _manifest_digest(top)
        tmp = root / "manifest.json.tmp"
        tmp.write_text(
            json.dumps(top, sort_keys=True, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
        )
        # Le .tmp n'est pas compte : il remplace le manifeste exclu.
        os.replace(tmp, root / "manifest.json")
        shutil.rmtree(backup, ignore_errors=True)
    except BaseException:
        _log("echec : retour arriere des shards, manifestes et registre")
        if backup.exists():
            for name in ("dup_v2", "perf_v2"):
                if (backup / name).exists():
                    shutil.rmtree(root / name, ignore_errors=True)
                    shutil.copytree(backup / name, root / name)
            for name in BACKUP_FILES:
                if (backup / name).exists():
                    shutil.copy2(backup / name, root / name)
            for name in (
                "component_registry.sqlite-wal",
                "component_registry.sqlite-shm",
                "index.sqlite-wal",
                "index.sqlite-shm",
            ):
                with contextlib.suppress(OSError):
                    (root / name).unlink()
            shutil.rmtree(backup, ignore_errors=True)
        shutil.rmtree(staging, ignore_errors=True)
        if new_pack_path is not None and new_pack_path.exists():
            # L'index a ete annule par rollback : le pack orphelin est retire.
            conn_check = sqlite3.connect(root / "index.sqlite")
            try:
                rel = str(new_pack_path.relative_to(root))
                if not conn_check.execute(
                    "SELECT 1 FROM blob_packs WHERE path=?", (rel,)
                ).fetchone():
                    new_pack_path.unlink()
            finally:
                conn_check.close()
        raise
    summary = {
        "data_version": DATA_VERSION,
        "dup_rows": len(all_dup),
        "perf_rows": len(all_perf),
        "new_dup_rows": len(new_dup),
        "new_perf_rows": len(new_perf),
        "relabel": relabel_stats,
        "generation": dict(sorted(gen_stats.items())),
        "seed_class_verification": seed_report,
        "seed_class_fix": seed_fix_stats,
        "perf_generation": perf_stats,
        "pack": pack_entry,
        "disk_bytes": disk,
        "sci_calls": prover.calls,
        "duration_s": round(time.time() - started, 1),
    }
    if report_path is not None:
        Path(report_path).write_text(
            json.dumps(summary, indent=2, sort_keys=True, default=str) + "\n", encoding="utf-8"
        )
    return summary


__all__ = [
    "DATA_VERSION",
    "RepairError",
    "build_perf_rows",
    "load_rows",
    "read_blobs",
    "relabel_existing_dup",
    "run_repair",
    "verify_seed_classes",
]
