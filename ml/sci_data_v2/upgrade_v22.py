"""Mise a niveau atomique des datasets v2.2 (W5B).

Deux corrections principales, sans jamais reecrire ni supprimer les blobs OSS
existants (packs Zstd conserves) :

1. ``perf_v2`` : mesure reelle des instructions bytecode ``ops`` (cible
   ``targets[0] = ln(1 + ops)``) et du pic memoire ``tracemalloc`` (cible
   ``targets[1] = ln(1 + peak_extra_bytes)``) pour toutes les fonctions non
   opaques executables des 6 splits, dans des conteneurs Docker durcis par
   lots. Les echecs, timeouts et fonctions opaques restent honnetement a
   ``null`` (aucune imputation synthetique).
2. ``dup_v2`` : enrichissement des pools ``task = "retrieval"`` de chacun des 6
   splits pour porter chaque ``query_id`` a 48 candidats (bornes 40..60), en
   ajoutant des distracteurs realistes (hard negatives, boilerplate OO,
   fonctions OSS/domaines varies preleves dans des composantes du meme split,
   programmes multi-domaines frais) sans fuite d'identite ni changement de
   partition. Les lignes et strates existantes sont conservees.

La publication est transactionnelle : sauvegarde temporaire, ecriture d'un
nouveau pack Zstd dans l'index SQLite, reecriture des shards en staging,
permutation atomique des shards/manifestes, puis retour arriere complet en cas
d'erreur. Aucun commit Git, aucun cargo, aucun job Modal.
"""

from __future__ import annotations

import ast
import contextlib
import hashlib
import json
import math
import os
import shutil
import sqlite3
import statistics
import time
import warnings
from collections import Counter, defaultdict
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

from . import formal_gen as fg
from . import repair_v21 as repair
from .clone_types import classify_clone_type
from .components import SharedComponentRegistry, row_identity_tokens
from .ops_measure import (
    measure_perf_rows,
    perf_row_category,
    summarize_measurements,
)
from .schema import (
    DATASET_DUP,
    DATASET_PERF,
    SCHEMA_DUP_V2,
    SPLITS,
    canonical_json,
    example_content_hash,
    make_span,
    sha256_bytes,
    sha256_text,
)
from .shard_writer import (
    DISK_EXCLUDED_ROOT_FILES,
    _function_roles,
    _ir_content,
    _manifest_digest,
    _row_repo,
    _row_template,
    _write_parquet_shard,
    perf_label,
    production_audit_gate,
    validate_example_for_write,
)

DATA_VERSION = "v2.2"
V22_SEED = 2202
REVISION = f"v22:{V22_SEED}"
SPDX = "MIT"
TARGET_POOL_SIZE = 48
POOL_MIN = 40
POOL_MAX = 60
RETRIEVAL_HARD_NEW = 4
RETRIEVAL_BOILER_NEW = 2
CORPUS_SAMPLE_PER_KIND = 60
FUNC_NAME_RE = __import__("re").compile(r"(?m)^(\s*)(def|class)\s+([A-Za-z_]\w*)")
CACHE_BACKUP_FILES = (
    "manifest.json",
    "component_registry.sqlite",
    "index.sqlite",
)


class UpgradeV22Error(Exception):
    """Echec de la mise a niveau v2.2 (rien n'est publie)."""


def _log(message: str) -> None:
    print(f"[upgrade-v22 {time.strftime('%H:%M:%S')}] {message}", flush=True)


def _rng(*parts: Any) -> Any:
    digest = hashlib.sha256(canonical_json([V22_SEED, *parts]).encode("utf-8")).digest()
    return __import__("random").Random(int.from_bytes(digest[:8], "big"))


def _hash_hex(*parts: Any, n: int = 16) -> str:
    return sha256_text("|".join(str(p) for p in parts))[:n]


def _span_text(blob: bytes, span: Mapping[str, Any]) -> str:
    return blob[int(span["start_byte"]) : int(span["end_byte"])].decode("utf-8", "replace")


def _whole_span(text: str) -> dict[str, int]:
    return make_span(0, len(text.encode("utf-8")))


# --- Collecte du contexte de distracteurs retrieval -----------------------------


def _select_corpus_rows(
    dup_rows: Sequence[Mapping[str, Any]],
) -> dict[str, list[Mapping[str, Any]]]:
    selected: dict[str, list[Mapping[str, Any]]] = {split: [] for split in SPLITS}
    per_split_kind: dict[tuple[str, str], int] = defaultdict(int)
    for row in sorted(dup_rows, key=lambda item: str(item.get("id"))):
        split = str(row.get("split"))
        if split not in SPLITS or row.get("task") == "retrieval":
            continue
        left = row.get("left") if isinstance(row.get("left"), Mapping) else {}
        right = row.get("right") if isinstance(row.get("right"), Mapping) else {}
        if not left or not right:
            continue
        repo = str(left.get("repo") or "")
        kind = "synthetic_domain" if repo.startswith("synthetic/") else "oss"
        key = (split, kind)
        if per_split_kind[key] >= CORPUS_SAMPLE_PER_KIND:
            continue
        per_split_kind[key] += 1
        selected[split].append(row)
    return selected


def _query_left_blobs(dup_rows: Sequence[Mapping[str, Any]]) -> set[str]:
    shas: set[str] = set()
    for row in dup_rows:
        if row.get("task") != "retrieval":
            continue
        left = row.get("left") if isinstance(row.get("left"), Mapping) else {}
        sha = left.get("blob")
        if isinstance(sha, str) and sha:
            shas.add(sha)
    return shas


def _build_corpus_docs(
    root: Path,
    dup_rows: Sequence[Mapping[str, Any]],
) -> tuple[dict[str, list[dict[str, Any]]], dict[str, bytes]]:
    selected = _select_corpus_rows(dup_rows)
    right_shas: set[str] = set()
    for rows in selected.values():
        for row in rows:
            sha = row["right"].get("blob")
            if isinstance(sha, str) and sha:
                right_shas.add(sha)
    all_shas = right_shas | _query_left_blobs(dup_rows)
    _log(f"lecture blobs retrieval: {len(all_shas)} sources (pools + corpus echantillonne)")
    blobs = repair.read_blobs(root, all_shas)
    corpus: dict[str, list[dict[str, Any]]] = {split: [] for split in SPLITS}
    seen_text: dict[str, set[str]] = {split: set() for split in SPLITS}
    for split, rows in selected.items():
        for row in rows:
            right = row["right"]
            blob = blobs.get(str(right.get("blob")))
            if not blob:
                continue
            try:
                text = _span_text(blob, right["region"])
            except (KeyError, TypeError, ValueError):
                continue
            if not text.strip() or not FUNC_NAME_RE.search(text):
                continue
            with warnings.catch_warnings():
                warnings.simplefilter("ignore", SyntaxWarning)
                try:
                    ast.parse(text)
                except SyntaxError:
                    continue
            text_sha = sha256_text(text)
            if text_sha in seen_text[split]:
                continue
            seen_text[split].add(text_sha)
            left = row.get("left") if isinstance(row.get("left"), Mapping) else {}
            repo = str(left.get("repo") or "")
            is_oss = not repo.startswith("synthetic/")
            corpus[split].append(
                {
                    "doc_id": text_sha[:12],
                    "text": text,
                    "kind": "oss" if is_oss else "synthetic_domain",
                    "origin": repo.split("/", 1)[-1] if repo else "unknown",
                    "domain": (
                        repo.split("/")[1]
                        if repo.startswith("synthetic/") and "/" in repo
                        else "oss"
                    ),
                    "component": str(row.get("component") or ""),
                }
            )
    for split in SPLITS:
        oss_n = sum(1 for d in corpus[split] if d["kind"] == "oss")
        log_n = len(corpus[split]) - oss_n
        _log(f"corpus retrieval {split}: oss={oss_n} synthetic_domain={log_n}")
    return corpus, blobs


# --- Construction des lignes distractrices --------------------------------------


def _new_right_side(
    sink: repair.BlobSink,
    *,
    text: str,
    repo: str,
    path: str,
    fn_name: str,
) -> dict[str, Any]:
    content = text.encode("utf-8")
    blob = sha256_bytes(content)
    ir_bytes = _ir_content(text)
    ir = sha256_bytes(ir_bytes)
    sink.blobs[blob] = content
    sink.blobs[ir] = ir_bytes
    span = _whole_span(text)
    return {
        "repo": repo,
        "revision": REVISION,
        "path": path,
        "spdx": SPDX,
        "blob": blob,
        "ir": ir,
        "fn_id": sha256_text(f"{repo}:{path}:{fn_name}:{blob}"),
        "function": dict(span),
        "region": dict(span),
        "segments": [dict(span)],
        "ordinals": [0, 0],
        "scope": "function",
    }


def _distractor_oracle(
    sink: repair.BlobSink,
    *,
    category: str,
    query_text: str,
    right_text: str,
    family: str,
    origin: str,
) -> str:
    relation = "boilerplate" if category == "boilerplate" else "different"
    doc = {
        "kind": "sci_data_v2/oracle/v22_distractor",
        "protocol": "retrieval-corpus-distractor/v22",
        "label": None,
        "relation": relation,
        "proof_level": "P1_HEURISTIC",
        "left_sha256": sha256_text(query_text),
        "right_sha256": sha256_text(right_text),
        "candidate": category,
        "family": family,
        "origin": origin,
        "data_version": DATA_VERSION,
    }
    return sink.add_json(doc)


def _make_retrieval_distractor_row(
    *,
    sink: repair.BlobSink,
    template_row: Mapping[str, Any],
    left_side: Mapping[str, Any],
    query_text: str,
    pool_component: str,
    pool_family: str,
    split: str,
    query_id: str,
    domain: str,
    category: str,
    tag: str,
    right_text: str,
    right_fn_name: str,
    right_origin: str,
    right_repo: str,
    right_path: str,
) -> dict[str, Any]:
    right_side = _new_right_side(
        sink,
        text=right_text,
        repo=right_repo,
        path=right_path,
        fn_name=right_fn_name,
    )
    label = "E" if category == "boilerplate" else "D"
    clone_type = classify_clone_type(query_text, right_text)
    oracle = _distractor_oracle(
        sink,
        category=category,
        query_text=query_text,
        right_text=right_text,
        family=pool_family,
        origin=right_origin,
    )
    row_id = sha256_text(
        canonical_json(
            {
                "v22_retrieval_distractor": tag,
                "split": split,
                "query_id": query_id,
                "right_blob": right_side["blob"],
                "right_region": right_side["region"],
                "label": label,
            }
        )
    )
    return {
        "schema": SCHEMA_DUP_V2,
        "id": row_id,
        "component": pool_component,
        "family": pool_family,
        "chain": sha256_text(f"v22:chain:{pool_family}:{tag}"),
        "split": split,
        "task": "retrieval",
        "query_id": query_id,
        "left": dict(left_side),
        "right": right_side,
        "relation": "inter_file",
        "clone_type": clone_type,
        "label": label,
        "applicable": True,
        "duplicate": False,
        "factorable": False,
        "relevant": False,
        "boilerplate": label == "E",
        "hard_negative": category in {"hard_negative", "boilerplate"},
        "oracle": oracle,
        "gold_pairs": [],
        "bindings": None,
        "reason_codes": [
            f"v22_retrieval/{category}/{tag}",
            f"domain:{domain}",
            f"origin:{right_origin}",
        ],
        "negative_source": f"v22_retrieval_{category}:{tag}",
        "sampling_probability": 1.0,
        "views": repair._views(query_text, right_text, []),
    }


def _transform_doc_name(text: str, new_name: str) -> str | None:
    match = FUNC_NAME_RE.search(text)
    if not match:
        return None
    transformed = FUNC_NAME_RE.sub(
        lambda m: f"{m.group(1)}{m.group(2)} {new_name}",
        text,
        count=1,
    )
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", SyntaxWarning)
        try:
            ast.parse(transformed)
        except SyntaxError:
            return None
    return transformed


def _pool_index_map() -> dict[tuple[str, str], int]:
    mapping: dict[tuple[str, str], int] = {}
    for split in SPLITS:
        count = int(repair.RETRIEVAL_POOLS[split])
        for index in range(count):
            mapping[(split, sha256_text(f"v21:query:{split}:{index}"))] = index
    return mapping


def _emit_distractor(
    context: Mapping[str, Any],
    *,
    category: str,
    tag: str,
    right_text: str,
    right_fn_name: str,
    right_origin: str,
    right_repo: str,
    right_path: str,
) -> None:
    generated_texts: set[str] = context["generated_texts"]
    split = str(context["split"])
    query_id = str(context["query_id"])
    if right_text in generated_texts:
        raise UpgradeV22Error(f"distracteur duplique dans {split}/{query_id[:8]}")
    generated_texts.add(right_text)
    row = _make_retrieval_distractor_row(
        sink=context["sink"],
        template_row=context["template_row"],
        left_side=context["left_side"],
        query_text=context["query_text"],
        pool_component=context["pool_component"],
        pool_family=context["pool_family"],
        split=split,
        query_id=query_id,
        domain=context["domain"],
        category=category,
        tag=tag,
        right_text=right_text,
        right_fn_name=right_fn_name,
        right_origin=right_origin,
        right_repo=right_repo,
        right_path=right_path,
    )
    context["new_rows"].append(row)
    stats: Counter[str] = context["stats"]
    stats[f"category:{category}"] += 1
    stats[f"split:{split}:category:{category}"] += 1


def build_retrieval_enrichment(
    dup_rows: Sequence[Mapping[str, Any]],
    blob_map: Mapping[str, bytes],
    corpus_docs: Mapping[str, Sequence[Mapping[str, Any]]],
    *,
    target_size: int = TARGET_POOL_SIZE,
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """Construit les nouveaux distracteurs retrieval (48 candidats/requete)."""
    sink = repair.BlobSink()
    pools: dict[tuple[str, str], list[Mapping[str, Any]]] = defaultdict(list)
    for row in dup_rows:
        if row.get("task") == "retrieval" and isinstance(row.get("query_id"), str):
            pools[(str(row.get("split")), str(row["query_id"]))].append(row)
    index_map = _pool_index_map()
    new_rows: list[dict[str, Any]] = []
    stats: Counter[str] = Counter()
    pool_min = target_size
    pool_max = target_size
    pool_seq: dict[str, int] = defaultdict(int)
    for (split, query_id), pool in sorted(pools.items()):
        existing_count = len(pool)
        stats["pools"] += 1
        stats[f"split:{split}:pools"] += 1
        components = {str(r.get("component") or "") for r in pool}
        families = {str(r.get("family") or "") for r in pool}
        if len(components) != 1 or len(families) != 1:
            raise UpgradeV22Error(
                f"pool retrieval {split}/{query_id[:8]} multi-composantes: {len(components)}"
            )
        pool_component = next(iter(components))
        pool_family = next(iter(families))
        if not pool_component or not pool_family:
            raise UpgradeV22Error(f"pool retrieval sans composante/famille: {query_id[:8]}")
        new_count = int(target_size) - existing_count
        if new_count <= 0:
            continue
        if not (POOL_MIN <= target_size <= POOL_MAX):
            raise UpgradeV22Error(f"taille de pool hors bornes: {target_size}")
        left_side = dict(pool[0]["left"])
        query_blob = blob_map.get(str(left_side.get("blob")))
        if query_blob is None:
            raise UpgradeV22Error(f"blob requete introuvable: {query_id[:8]}")
        query_text = _span_text(query_blob, left_side["region"])
        domain = "unknown"
        for code in pool[0].get("reason_codes") or []:
            if str(code).startswith("domain:"):
                domain = str(code).split(":", 1)[1]
                break
        pool_index = index_map.get((split, query_id))
        if pool_index is None:
            raise UpgradeV22Error(f"query_id v21 inconnu: {split}/{query_id[:8]}")
        base_rng = repair._rng("retrieval", split, pool_index)
        regen_domain = fg.DOMAINS[
            (pool_index * 13 + 5 + SPLITS.index(split)) % len(fg.DOMAINS)
        ]
        base_prog = fg.random_program(base_rng, regen_domain)
        hard_count = min(RETRIEVAL_HARD_NEW, max(0, new_count - 6))
        boiler_count = min(RETRIEVAL_BOILER_NEW, max(0, new_count - hard_count))
        remaining = new_count - hard_count - boiler_count
        corpus_count = remaining // 2
        diverse_count = remaining - corpus_count
        docs = [
            doc
            for doc in corpus_docs.get(split, [])
            if str(doc.get("component") or "") != pool_component
        ]
        oss_docs = [doc for doc in docs if doc.get("kind") == "oss"]
        domain_docs = [doc for doc in docs if doc.get("kind") != "oss"]
        # Selection deterministe et distincte par pool.
        doc_rng = repair._rng("v22-doc-select", split, pool_index, pool_seq[split])
        pool_seq[split] += 1
        shuffled_oss = list(oss_docs)
        doc_rng.shuffle(shuffled_oss)
        shuffled_domain = list(domain_docs)
        doc_rng.shuffle(shuffled_domain)
        mixed_corpus: list[Mapping[str, Any]] = []
        oi = di = 0
        while len(mixed_corpus) < max(corpus_count, 1) * 3:
            if oi < len(shuffled_oss):
                mixed_corpus.append(shuffled_oss[oi])
                oi += 1
            if di < len(shuffled_domain):
                mixed_corpus.append(shuffled_domain[di])
                di += 1
            if oi >= len(shuffled_oss) and di >= len(shuffled_domain):
                break
        if not mixed_corpus:
            mixed_corpus = docs[:]
        if not mixed_corpus:
            raise UpgradeV22Error(f"aucun corpus distractor disponible pour {split}")

        generated_texts: set[str] = set()
        emit_context = {
            "sink": sink,
            "template_row": pool[0],
            "left_side": left_side,
            "query_text": query_text,
            "pool_component": pool_component,
            "pool_family": pool_family,
            "split": split,
            "query_id": query_id,
            "domain": domain,
            "generated_texts": generated_texts,
            "new_rows": new_rows,
            "stats": stats,
        }

        # 1) Nouveaux hard negatives : mutants quasi-clones de la requete.
        for j in range(hard_count):
            rng = repair._rng("v22-hard", split, pool_index, j)
            uid = _hash_hex("v22-hard", split, pool_index, j, query_id)
            fname = f"hard_{uid[:12]}"
            chosen: tuple[str, str] | None = None
            for attempt in range(6):
                base = fg.variant_type3(base_prog, rng)
                mutant, kind = fg.mutate_program(base, rng)
                names = fg.fresh_names(mutant, rng)
                style = fg.Style(fname=fname, names=names, typed=(attempt % 2 == 0))
                base_text = fg.render_program(base_prog, style)
                mut_text = fg.render_program(mutant, style)
                if mut_text != base_text and mut_text not in generated_texts:
                    chosen = (mut_text, kind)
                    break
            if chosen is None:
                raise UpgradeV22Error(f"mutant hard negative impossible {split}/{query_id[:8]}")
            right_text, kind = chosen
            _emit_distractor(
                emit_context,
                category="hard_negative",
                tag=f"hard_negative:{kind}:{j}",
                right_text=right_text,
                right_fn_name=fname,
                right_origin=f"mutant:{kind}",
                right_repo=f"synthetic/v22/{split}/retrieval/hard/{uid}",
                right_path=f"corpus/{uid}.py",
            )
        # 2) Boilerplate OO (label E, hard_negative=True, boilerplate=True).
        for j in range(boiler_count):
            rng = repair._rng("v22-boiler", split, pool_index, j)
            uid = _hash_hex("v22-boiler", split, pool_index, j, query_id)
            other_domain = fg.DOMAINS[
                (pool_index * 7 + j * 11 + SPLITS.index(split) + 3) % len(fg.DOMAINS)
            ]
            class_index = int(uid[:8], 16) % 10_000_000
            right_text = fg.boilerplate_class(rng, other_domain, class_index)
            if right_text in generated_texts:
                right_text = right_text.replace(
                    f"Record{class_index}", f"Record{class_index}_{j}", 1
                )
            _emit_distractor(
                emit_context,
                category="boilerplate",
                tag=f"boilerplate:{other_domain}:{j}",
                right_text=right_text,
                right_fn_name=f"boilerplate_{uid[:12]}",
                right_origin=f"boilerplate_oo:{other_domain}",
                right_repo=f"synthetic/v22/{split}/retrieval/boilerplate/{uid}",
                right_path=f"corpus/{uid}.py",
            )
        # 3) Corpus du meme split (OSS + domaines varies), noms d'identite frais.
        corpus_cursor = 0
        for j in range(corpus_count):
            uid = _hash_hex("v22-corpus", split, pool_index, j, query_id)
            right_text = None
            doc = None
            transform = None
            for _ in range(len(mixed_corpus) * 2 + 4):
                doc = mixed_corpus[(corpus_cursor + j) % len(mixed_corpus)]
                corpus_cursor += 1
                fname = f"distractor_{uid[:14]}"
                transformed = _transform_doc_name(str(doc["text"]), fname)
                if transformed is not None and transformed not in generated_texts:
                    right_text = transformed
                    transform = fname
                    break
            if right_text is None or doc is None or transform is None:
                raise UpgradeV22Error(f"corpus distracteur invalide {split}/{query_id[:8]}")
            kind = str(doc.get("kind") or "oss")
            origin = f"{kind}:{doc.get('origin')}:component:{str(doc.get('component'))[:12]}"
            _emit_distractor(
                emit_context,
                category="corpus",
                tag=f"corpus:{kind}:{doc['doc_id']}:{j}",
                right_text=right_text,
                right_fn_name=transform,
                right_origin=origin,
                right_repo=f"synthetic/v22/{split}/retrieval/{kind}/{uid}",
                right_path=f"corpus/{uid}.py",
            )
        # 4) Programmes multi-domaines frais (environnements varies).
        for j in range(diverse_count):
            rng = repair._rng("v22-diverse", split, pool_index, j)
            uid = _hash_hex("v22-diverse", split, pool_index, j, query_id)
            other_domain = fg.DOMAINS[
                (pool_index * 5 + j * 13 + SPLITS.index(split) * 3 + 7) % len(fg.DOMAINS)
            ]
            prog = fg.random_program(rng, other_domain)
            if prog.domain == domain:
                other_domain = fg.DOMAINS[(fg.DOMAINS.index(domain) + 1 + j) % len(fg.DOMAINS)]
                prog = fg.random_program(rng, other_domain)
            fname = f"domain_{uid[:12]}"
            right_text = fg.render_program(
                prog,
                fg.Style(
                    fname=fname,
                    names=fg.fresh_names(prog, rng),
                    typed=(j % 2 == 0),
                ),
            )
            if right_text in generated_texts:
                right_text = right_text.replace(fname, f"{fname}_{j}", 1)
            _emit_distractor(
                emit_context,
                category="diverse",
                tag=f"diverse:{other_domain}:{j}",
                right_text=right_text,
                right_fn_name=fname,
                right_origin=f"domain:{other_domain}",
                right_repo=f"synthetic/v22/{split}/retrieval/domain/{other_domain}/{uid}",
                right_path=f"corpus/{uid}.py",
            )
    if new_rows:
        by_pool_after: dict[tuple[str, str], int] = Counter()
        for (split, query_id), pool in pools.items():
            by_pool_after[(split, query_id)] = len(pool)
        for row in new_rows:
            by_pool_after[(str(row["split"]), str(row["query_id"]))] += 1
        sizes = list(by_pool_after.values())
        pool_min = min(sizes)
        pool_max = max(sizes)
        if any(not (POOL_MIN <= size <= POOL_MAX) for size in sizes):
            raise UpgradeV22Error(f"pool retrieval hors bornes: min={pool_min} max={pool_max}")
    stats["new_rows"] = len(new_rows)
    summary = {
        "target_size": target_size,
        "pool_min": pool_min,
        "pool_max": pool_max,
        "new_rows": len(new_rows),
        "stats": dict(sorted(stats.items())),
    }
    return new_rows, {"summary": summary, "blobs": sink.blobs}


# --- Application des mesures perf aux lignes -----------------------------------


def apply_perf_measurements(
    perf_rows: Sequence[dict[str, Any]],
    results: Mapping[str, Mapping[str, Any]],
) -> dict[str, Any]:
    """Ecrit targets[0..1], baseline.ops et n reels ; laisse null sur echec/timeout."""
    stats: Counter[str] = Counter()
    for row in perf_rows:
        row_id = str(row.get("id"))
        category = perf_row_category(row)
        if category == "opaque":
            # Cas opaques conserves tels quels : masquage honnete.
            stats["opaque_kept"] += 1
            continue
        item = results.get(row_id)
        ok = (
            isinstance(item, Mapping)
            and item.get("status") == "ok"
            and isinstance(item.get("ops"), int)
            and int(item["ops"]) > 0
            and isinstance(item.get("peak"), int)
            and int(item["peak"]) >= 0
        )
        if not ok:
            row["targets"][0] = None
            row["targets"][1] = None
            row["baseline"]["ops"] = None
            if isinstance(item, Mapping) and isinstance(item.get("n"), int):
                row["n"] = int(item["n"])
            status = str(item.get("status") if isinstance(item, Mapping) else "missing")
            stats[f"masked:{status}"] += 1
            continuation = item.get("error") if isinstance(item, Mapping) else None
            if continuation:
                stats[f"error_class:{str(continuation).split(':', 1)[0]}"] += 1
            continue
        ops = int(item["ops"])
        peak = max(0, int(item["peak"]))
        row["targets"][0] = float(math.log1p(float(ops)))
        row["targets"][1] = float(math.log1p(float(peak)))
        row["baseline"]["ops"] = int(ops)
        if isinstance(item.get("n"), int):
            row["n"] = int(item["n"])
        stats["measured"] += 1
        stats[f"measured:{category}"] += 1
    return dict(sorted(stats.items()))


def validate_v22_targets(perf_rows: Sequence[Mapping[str, Any]]) -> dict[str, Any]:
    """Verifie les seuils bloquants W5B sur les targets reelles."""
    non_opaque = [r for r in perf_rows if not any(r.get("opaque") or [])]
    both = [
        r
        for r in non_opaque
        if r["targets"][0] is not None and r["targets"][1] is not None
    ]
    ratio = len(both) / len(non_opaque) if non_opaque else 0.0
    by_split: dict[str, dict[str, Any]] = {}
    for split in SPLITS:
        split_rows = [r for r in non_opaque if r.get("split") == split]
        split_both = [
            r
            for r in split_rows
            if r["targets"][0] is not None and r["targets"][1] is not None
        ]
        t0 = [float(r["targets"][0]) for r in split_both]
        t1 = [float(r["targets"][1]) for r in split_both]
        by_split[split] = {
            "non_opaque": len(split_rows),
            "measured_both": len(split_both),
            "target0_distinct": len({round(v, 12) for v in t0}),
            "target0_pstdev": statistics.pstdev(t0) if len(t0) > 1 else 0.0,
            "target1_distinct": len({round(v, 12) for v in t1}),
            "target1_pstdev": statistics.pstdev(t1) if len(t1) > 1 else 0.0,
        }
    failures: list[str] = []
    if ratio < 0.5:
        failures.append(f"non_opaque_measured_ratio={ratio:.4f} < 0.50")
    for split in ("tune", "audit", "test"):
        if by_split[split]["measured_both"] < 400:
            failures.append(
                f"{split}: measured_both={by_split[split]['measured_both']} < 400"
            )
    tune = by_split["tune"]
    if tune["target0_distinct"] < 100:
        failures.append(f"tune: target0_distinct={tune['target0_distinct']} < 100")
    if tune["target0_pstdev"] <= 1.0:
        failures.append(f"tune: target0_pstdev={tune['target0_pstdev']:.4f} <= 1.0")
    return {
        "non_opaque": len(non_opaque),
        "measured_both": len(both),
        "ratio": round(ratio, 6),
        "by_split": by_split,
        "failures": failures,
        "ok": not failures,
    }


# --- Ecriture des shards et manifestes v2.2 ------------------------------------


def _write_dataset_shards_v22(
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
        per_split[str(row["split"])].append(row)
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
            source_id, stratum = keep_meta.get(str(row["id"]), ("", ""))
            conn.execute(
                """INSERT INTO examples (example_id, dataset, split, label, optimal, actionable,
                uncertain, canonical_repo, component, problem_family, template, source_id, stratum,
                shard_path, line_no, content_hash)
                VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)""",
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
                    source_id,
                    stratum,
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
            "example_count) VALUES (?, ?, ?, ?, ?, ?, ?)",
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


def _dataset_manifest_v22(
    conn: sqlite3.Connection,
    dataset: str,
    rows: Sequence[Mapping[str, Any]],
    shards: list[dict[str, Any]],
    by_split: Counter[str],
    by_label: Counter[str],
    previous: Mapping[str, Any],
    extra: Mapping[str, Any],
) -> dict[str, Any]:
    logical, blob_count = conn.execute(
        "SELECT COALESCE(SUM(b.logical_bytes), 0), COUNT(*) FROM dataset_blobs d "
        "JOIN blobs b ON b.sha = d.sha WHERE d.dataset = ?",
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
            "v22_upgrade": dict(extra),
            "created_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        }
    )
    manifest["manifest_sha256"] = _manifest_digest(manifest)
    return manifest


def _disk_bytes(root: Path) -> int:
    excluded = {root / name for name in DISK_EXCLUDED_ROOT_FILES}
    total = 0
    for dirpath, dirs, files in os.walk(root):
        if Path(dirpath) == root:
            dirs[:] = [d for d in dirs if d not in {".v22_backup", ".v22_staging"}]
        for name in files:
            path = Path(dirpath) / name
            if path in excluded or path.is_symlink():
                continue
            with contextlib.suppress(OSError):
                total += path.stat().st_size
    return total


def _leakage_precheck(
    dup_rows: Sequence[Mapping[str, Any]], perf_rows: Sequence[Mapping[str, Any]]
) -> list[str]:
    token_splits: dict[str, set[str]] = defaultdict(set)
    repo_splits: dict[str, set[str]] = defaultdict(set)
    for dataset, rows in ((DATASET_DUP, dup_rows), (DATASET_PERF, perf_rows)):
        for row in rows:
            split = str(row.get("split"))
            for token in row_identity_tokens(row, dataset):
                token_splits[token].add(split)
            repo_splits[_row_repo(row, dataset)].add(split)
    bad = [t for t, s in token_splits.items() if len(s) > 1]
    bad += [f"repo:{r}" for r, s in repo_splits.items() if len(s) > 1]
    return bad


def run_upgrade(
    data_dir: str | Path,
    *,
    report_path: str | Path | None = None,
    ops_cache_path: str | Path | None = None,
    tmp_root: str | Path | None = None,
    parallel: int = 2,
    batch_size: int = 60,
    target_pool_size: int = TARGET_POOL_SIZE,
) -> dict[str, Any]:
    """Execute la reconstruction v2.2 complete et atomique de ``data/``."""
    root = Path(data_dir)
    started = time.time()
    top_manifest = json.loads((root / "manifest.json").read_text(encoding="utf-8"))
    if top_manifest.get("data_version") == DATA_VERSION:
        raise UpgradeV22Error("donnees deja en v2.2")
    _log("chargement des lignes v2.1")
    dup_rows = repair.load_rows(root, DATASET_DUP)
    perf_rows = repair.load_rows(root, DATASET_PERF)
    _log(f"lignes chargees dup={len(dup_rows)} perf={len(perf_rows)}")

    # 1. Contexte retrieval + construction des distracteurs (en memoire).
    corpus_docs, blob_map = _build_corpus_docs(root, dup_rows)
    _log("construction des distracteurs retrieval")
    new_dup, retrieval_info = build_retrieval_enrichment(
        dup_rows,
        blob_map,
        corpus_docs,
        target_size=target_pool_size,
    )
    sink_dup: repair.BlobSink = repair.BlobSink()
    sink_dup.blobs.update(retrieval_info["blobs"])
    _log(
        f"retrieval: {retrieval_info['summary']['new_rows']} lignes ajoutees, "
        f"pool[{retrieval_info['summary']['pool_min']}..{retrieval_info['summary']['pool_max']}]"
    )

    # 2. Mesure reelle ops + pic memoire de toutes les fonctions non opaques.
    non_opaque_rows = [row for row in perf_rows if perf_row_category(row) != "opaque"]
    perf_blob_shas = {str(row["blob"]) for row in non_opaque_rows if row.get("blob")}
    _log(f"lecture sources perf: {len(non_opaque_rows)} fonctions non opaques")
    perf_blobs = repair.read_blobs(root, perf_blob_shas)
    perf_sources: dict[str, str] = {}
    for row in non_opaque_rows:
        raw = perf_blobs.get(str(row.get("blob")))
        if raw is not None:
            perf_sources[str(row["id"])] = raw.decode("utf-8", "replace")
    del perf_blobs
    _log(
        f"mesure Docker durcie de {len(non_opaque_rows)} fonctions "
        f"({len(perf_sources)} sources resolues, parallel={parallel})"
    )
    results = measure_perf_rows(
        perf_rows,
        perf_sources,
        parallel=parallel,
        batch_size=batch_size,
        tmp_root=tmp_root,
        cache_path=ops_cache_path,
    )
    del perf_sources
    measure_stats = apply_perf_measurements(perf_rows, results)
    measurement_summary = summarize_measurements(perf_rows, results)
    target_check = validate_v22_targets(perf_rows)
    _log(
        "mesures: "
        f"measured={measure_stats.get('measured', 0)} "
        f"ratio={target_check['ratio']} failures={target_check['failures']}"
    )
    if not target_check["ok"]:
        raise UpgradeV22Error(f"seuils v2.2 non atteints: {target_check['failures']}")

    # 3. Deduplication / validation / fuites avant publication.
    all_dup = [*dup_rows, *new_dup]
    all_perf = list(perf_rows)
    seen_ids = Counter(str(r["id"]) for r in all_dup)
    seen_content = Counter(example_content_hash(r) for r in all_dup)
    if max(seen_ids.values(), default=0) > 1 or max(seen_content.values(), default=0) > 1:
        raise UpgradeV22Error("doublons id/contenu dup_v2 apres enrichissement")
    seen_ids_p = Counter(str(r["id"]) for r in all_perf)
    seen_content_p = Counter(example_content_hash(r) for r in all_perf)
    if max(seen_ids_p.values(), default=0) > 1 or max(seen_content_p.values(), default=0) > 1:
        raise UpgradeV22Error("doublons id/contenu perf_v2 apres mesure")
    invalid: list[tuple[str, list[str]]] = []
    for row in all_dup:
        errors = validate_example_for_write(row, DATASET_DUP)
        if errors:
            invalid.append((str(row["id"]), errors))
    for row in all_perf:
        errors = validate_example_for_write(row, DATASET_PERF)
        if errors:
            invalid.append((str(row["id"]), errors))
    if invalid:
        raise UpgradeV22Error(f"lignes invalides apres v2.2: {invalid[:3]}")
    leaks = _leakage_precheck(all_dup, all_perf)
    if leaks:
        raise UpgradeV22Error(f"fuites inter-splits: {leaks[:5]}")
    _log("validation schema + fuites OK")

    # 4. Sauvegarde, registre, nouveau pack, index et shards (transaction).
    backup = root / ".v22_backup"
    if backup.exists():
        shutil.rmtree(backup)
    backup.mkdir()
    for name in ("dup_v2", "perf_v2"):
        shutil.copytree(root / name, backup / name)
    for name in CACHE_BACKUP_FILES:
        shutil.copy2(root / name, backup / name)
    staging = root / ".v22_staging"
    if staging.exists():
        shutil.rmtree(staging)
    new_pack_path: Path | None = None
    pack_entry: dict[str, Any] | None = None
    registry_stats: dict[str, Any] = {}
    try:
        registry = SharedComponentRegistry(root / "component_registry.sqlite")
        try:
            tokens_by_component: dict[str, set[str]] = defaultdict(set)
            components_seen: set[str] = set()
            for row in new_dup:
                comp = str(row.get("component") or "")
                if not comp:
                    raise UpgradeV22Error("distracteur retrieval sans composante")
                components_seen.add(comp)
                tokens_by_component[comp].update(row_identity_tokens(row, DATASET_DUP))
            for comp in sorted(components_seen):
                split = registry.split_for_component(comp)
                expected_splits = {str(r["split"]) for r in new_dup if r["component"] == comp}
                if split is None or expected_splits != {split}:
                    raise UpgradeV22Error(
                        f"composante {comp[:12]} absente ou split divergent: {expected_splits}"
                    )
                inserted = registry.register_component_tokens(comp, tokens_by_component[comp])
                if inserted < 0:
                    raise UpgradeV22Error("compteur de jetons invalide")
            registry_stats = registry.stats()
        finally:
            registry.close()
        _log(
            f"registre: {len(new_dup)} lignes rattachees a "
            f"{len({r['component'] for r in new_dup})} composantes"
        )
        conn = sqlite3.connect(root / "index.sqlite", timeout=120)
        try:
            conn.execute("BEGIN")
            pack_index = int(conn.execute("SELECT COUNT(*) FROM blob_packs").fetchone()[0])
            pack_entry = repair._write_pack(root, conn, sink_dup.blobs, pack_index)
            if pack_entry is not None:
                new_pack_path = root / pack_entry["path"]
                conn.executemany(
                    "INSERT OR IGNORE INTO dataset_blobs(dataset, sha) VALUES (?, ?)",
                    [(DATASET_DUP, sha) for sha in sink_dup.blobs],
                )
            extra_dup = {
                "retrieval_enrichment": retrieval_info["summary"],
                "measured_targets": target_check,
                "seed": V22_SEED,
            }
            extra_perf = {
                "ops_measurement": {
                    "statuses": measurement_summary["statuses"],
                    "categories": measurement_summary["categories"],
                    "apply": measure_stats,
                    "protocol": (
                        "sys.monitoring INSTRUCTION + tracemalloc / "
                        "docker python:3.13-alpine"
                    ),
                },
                "targets": target_check,
                "seed": V22_SEED,
            }
            manifests: dict[str, dict[str, Any]] = {}
            for dataset, rows, extra in (
                (DATASET_DUP, all_dup, extra_dup),
                (DATASET_PERF, all_perf, extra_perf),
            ):
                previous = json.loads(
                    (root / dataset / "manifest.json").read_text(encoding="utf-8")
                )
                shards, by_split, by_label = _write_dataset_shards_v22(
                    root, dataset, rows, conn, staging
                )
                manifests[dataset] = _dataset_manifest_v22(
                    conn,
                    dataset,
                    rows,
                    shards,
                    by_split,
                    by_label,
                    previous,
                    extra,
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
        # Permutation atomique des repertoires de shards.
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
        # 5. Manifeste racine v2.2.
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
                "v22_upgrade": {
                    "duration_s": round(time.time() - started, 1),
                    "seed": V22_SEED,
                    "new_dup_rows": len(new_dup),
                    "perf_measured": int(measure_stats.get("measured", 0)),
                    "targets_ratio": target_check["ratio"],
                },
                "created_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            }
        )
        shutil.rmtree(backup, ignore_errors=True)
        disk = _disk_bytes(root)
        top["disk_bytes"] = disk
        top["total_disk_bytes"] = disk
        top["disk_to_logical_ratio"] = round(disk / sum(logical_map.values()), 6)
        top["manifest_sha256"] = _manifest_digest(top)
        tmp = root / "manifest.json.tmp"
        tmp.write_text(
            json.dumps(top, sort_keys=True, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
        )
        os.replace(tmp, root / "manifest.json")
    except BaseException:
        _log("echec: retour arriere complet (shards, manifestes, registre, index)")
        if backup.exists():
            for name in ("dup_v2", "perf_v2"):
                if (backup / name).exists():
                    shutil.rmtree(root / name, ignore_errors=True)
                    shutil.copytree(backup / name, root / name)
            for name in CACHE_BACKUP_FILES:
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
            with contextlib.suppress(Exception):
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
        "retrieval": retrieval_info["summary"],
        "perf_measure": measure_stats,
        "ops_measurement": measurement_summary,
        "targets": target_check,
        "pack": pack_entry,
        "disk_bytes": disk,
        "duration_s": round(time.time() - started, 1),
    }
    if report_path is not None:
        report_file = Path(report_path)
        report_file.parent.mkdir(parents=True, exist_ok=True)
        report_file.write_text(
            json.dumps(summary, indent=2, sort_keys=True, default=str) + "\n", encoding="utf-8"
        )
        # Si le rapport est ecrit sous data/ (hors fichiers racine exclus), il
        # fait partie du disque compte par verify : on stabilise le manifeste
        # racine et le rapport apres son ecriture.
        excluded_reports = {root / name for name in DISK_EXCLUDED_ROOT_FILES}
        try:
            resolved_report = report_file.resolve()
            resolved_root = root.resolve()
            resolved_report.relative_to(resolved_root)
            inside_root = True
        except ValueError:
            inside_root = False
        if inside_root and resolved_report not in {p.resolve() for p in excluded_reports}:
            for _ in range(4):
                after_disk = _disk_bytes(root)
                if after_disk == disk:
                    break
                disk = after_disk
                top["disk_bytes"] = disk
                top["total_disk_bytes"] = disk
                top["disk_to_logical_ratio"] = round(disk / sum(logical_map.values()), 6)
                top["manifest_sha256"] = _manifest_digest(top)
                tmp = root / "manifest.json.tmp"
                tmp.write_text(
                    json.dumps(top, sort_keys=True, indent=2, ensure_ascii=False) + "\n",
                    encoding="utf-8",
                )
                os.replace(tmp, root / "manifest.json")
                summary["disk_bytes"] = disk
                report_file.write_text(
                    json.dumps(summary, indent=2, sort_keys=True, default=str) + "\n",
                    encoding="utf-8",
                )
    return summary


__all__ = [
    "DATA_VERSION",
    "REVISION",
    "TARGET_POOL_SIZE",
    "UpgradeV22Error",
    "apply_perf_measurements",
    "build_retrieval_enrichment",
    "run_upgrade",
    "validate_v22_targets",
]
