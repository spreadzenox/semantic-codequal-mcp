"""``embed-oss``: the pinned ``sci-embeddings/1`` store of a few OSS checkouts (W6C).

    python -m sci_ml_jobs_v2.cli embed-oss --bundle ../models/v2_certified \\
        --repo pallets/click=/path/to/click ... --out /path/store.jsonl \\
        --budget-db /var/tmp/w6c/budget.sqlite --cap-usd 20

Every scope ``sci`` lowers (``function_definition``, ``class_definition``, ``lambda``,
``generator_expression``; tree-sitter-python 0.25, the grammar of the Rust frontend,
when its MIT wheel is importable, plus the ``ast`` spans the validator requests) is
encoded once on one Modal L4 slice by ``campaign_v2.embed_worker`` with the pinned MIT
CodeRankEmbed tokenizer and encoder: texts of at most ``embed_v2.FULL_MAX_TOKENS`` tokens
as one vector, longer texts as 128-token windows with exact UTF-8 ``token_boundaries``
from the tokenizer's ``offset_mapping`` (``EmbeddingStore::windows``). Digests are BLAKE3
of the exact text (``EmbeddingStore::text_digest``). The worker's encoder / tokenizer
SHA-256 must equal ``calibration.json``'s. The slice goes through the same fail-closed
ledger as the campaign (``BudgetRegistry``, one GPU at a time, Spend limit 0 USD).
"""

import argparse
import ast
import json
import math
import subprocess
from collections import defaultdict
from pathlib import Path

from sci_ml_jobs.budget import BudgetRegistry

from . import abi_v2 as abi
from . import campaign_v2 as cv
from . import embed_v2
from . import oss_validate_v2 as oss
from . import prod_adapters as pa

SCOPE_KINDS = ("function_definition", "class_definition", "lambda", "generator_expression")
AST_SCOPES = (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef, ast.Lambda, ast.GeneratorExp)


def python_files(repo):
    repo = Path(repo)
    for path in sorted(repo.rglob("*.py")):
        rel = path.relative_to(repo)
        if ".git" in rel.parts or not path.is_file() or path.is_symlink():
            continue
        yield rel.as_posix(), path.read_bytes()


def tree_sitter_spans(data):
    """Byte spans of the scope nodes, or None when the MIT wheels are not importable."""
    try:
        import tree_sitter  # noqa: PLC0415
        import tree_sitter_python  # noqa: PLC0415
    except ImportError:
        return None
    parser = tree_sitter.Parser(tree_sitter.Language(tree_sitter_python.language()))
    out, stack = [], [parser.parse(data).root_node]
    while stack:
        node = stack.pop()
        if node.type in SCOPE_KINDS:
            out.append((node.start_byte, node.end_byte))
        stack.extend(node.children)
    return out


def ast_spans(data):
    """``ast`` spans of the same scopes (``def`` / ``class`` lines, decorators excluded)."""
    try:
        tree = ast.parse(data)
    except (SyntaxError, ValueError):
        return []
    lines = [0]
    for line in data.splitlines(keepends=True):
        lines.append(lines[-1] + len(line))
    out = []
    for node in ast.walk(tree):
        if isinstance(node, AST_SCOPES):
            out.append(
                (
                    lines[node.lineno - 1] + node.col_offset,
                    lines[node.end_lineno - 1] + node.end_col_offset,
                )
            )
    return out


def scope_texts(repo):
    """{exact text: "path:start:end"} of one checkout, and whether tree-sitter ran."""
    texts, exact = {}, True
    for rel, data in python_files(repo):
        spans = tree_sitter_spans(data)
        exact &= spans is not None
        for start, end in sorted(set((spans or []) + ast_spans(data))):
            try:
                text = data[start:end].decode()
            except UnicodeDecodeError:
                continue
            if text.strip():
                texts.setdefault(text, f"{rel}:{start}:{end}")
    return texts, exact


# ---- one ledgered L4 slice -------------------------------------------------------------


def ledger_gpu(registry, cap, label, timeout, worker, payload, *, invoke=None, volumes=None):
    """``Campaign.gpu`` for a single slice: declared credit, Spend limit 0, no other
    ``sci-`` app, cap minus storage reserve, full-slice settlement, empty volume list."""
    invoke = invoke or cv.invoke_modal
    volumes = volumes or cv.ModalVolumes()
    abi.require(0 < timeout <= cv.SLICE_MAX_S, "slice > 30 min")
    summary = registry.summary()
    abi.require(summary.active_count == 0, "concurrent GPU")
    credits, rate, running, _ = pa.declared_preflight()
    abi.require(credits >= summary.remaining_usd and running == 0, "billing")
    abi.require(
        summary.committed_usd + rate * timeout <= cap - cv.RESERVES["network_storage"], "envelope"
    )
    job = registry.reserve("L4", timeout)
    registry.mark_running(job)
    status = "failed"
    try:
        result = invoke(job, timeout, worker, dict(payload, label=label))
        status = "succeeded"
        return result, job
    finally:
        registry.settle(job, registry.get_reservation(job).reserved_cost_usd, status)
        volumes.purge(job)
        abi.require(not volumes.list(), "modal volume list not empty")


def build_store(texts, result, encoder_sha256):
    """sci-embeddings/1 vectors and token boundaries from one embed_worker result."""
    vectors = {}
    for _, _, key, _, vector in result["windows"]:
        if vector is not None:
            vectors.setdefault(key, embed_v2.half_vector(vector))
    by_text = defaultdict(list)
    for text_id, i, key, _, _ in result["windows"]:
        by_text[text_id].append((i, key))
    boundaries = result.get("boundaries") or {}
    whole, windowed, bounds, missing = {}, {}, {}, []
    for text_id, text in enumerate(texts):
        keys = [k for _, k in sorted(by_text.get(text_id, []))]
        b = boundaries.get(text_id, boundaries.get(str(text_id)))
        if len(keys) == 1 and b is None:
            whole[text] = vectors[keys[0]]
        elif keys and b is not None:
            parts = embed_v2.window_texts(text, b)
            abi.require(len(parts) == len(keys), "window count")
            bounds[text] = b
            for part, key in zip(parts, keys, strict=True):
                windowed.setdefault(part, vectors[key])
        else:
            missing.append(text_id)
    # Whole texts first: their own vector wins over an identical window substring.
    store = dict(whole)
    for part, vector in windowed.items():
        store.setdefault(part, vector)
    return store, bounds, missing


def resolvable(store_path, texts):
    """Texts the Rust ``EmbeddingStore::windows`` rule resolves from the written store."""
    lines = Path(store_path).read_text().splitlines()
    header = json.loads(lines[0])
    digests = {json.loads(line)["digest"] for line in lines[1:]}
    bounds = header.get("token_boundaries", {})
    ok = 0
    for text in texts:
        d = embed_v2.blake3_hex(text)
        if d in digests:
            ok += 1
        elif d in bounds:
            parts = embed_v2.window_texts(text, bounds[d])
            ok += all(embed_v2.blake3_hex(p) in digests for p in parts)
    return ok


def embed_oss_store(repos, bundle, out, budget_db, cap_usd, *, invoke=None, volumes=None):
    calibration = abi.loads((Path(bundle) / "calibration.json").read_bytes())
    abi.require("full-fp32" in calibration["routes"], "bundle route is not full-fp32")
    texts, sources, exact = {}, {}, True
    for name, path in repos.items():
        found, ok = scope_texts(path)
        exact &= ok
        funcs = oss.functions(path)
        query, target = oss.pick(funcs)
        for f in (query, target):
            found.setdefault(f[4], f"{f[0]}:{f[1]}:{f[2]}")
        sources[name] = len(found)
        for text, where in found.items():
            texts.setdefault(text, f"{name}/{where}")
    ordered = sorted(texts)
    encoder = pa.encoder_config()
    tokens = sum(len(t.encode()) for t in ordered) * cv.WINDOW_TOKENS_PER_BYTE
    timeout = min(
        cv.SLICE_MAX_S, math.ceil(1.25 * cv.EMBED_SLOWDOWN * tokens / cv.P10["tokens"]) + 240
    )
    registry = BudgetRegistry(
        budget_db, budget_cap_usd=cap_usd, margin_ratio=0, max_timeout_s=cv.SLICE_MAX_S
    )
    payload = dict(encoder, texts=list(enumerate(ordered)), offsets=True)
    result, job = ledger_gpu(
        registry,
        cap_usd,
        "embed-oss",
        timeout,
        cv.embed_worker,
        payload,
        invoke=invoke,
        volumes=volumes,
    )
    for key in ("encoder_sha256", "tokenizer_sha256"):
        abi.require(result[key] == calibration[key], f"{key} differs from calibration.json")
    store, bounds, missing = build_store(ordered, result, result["encoder_sha256"])
    written = embed_v2.write_store(out, result["encoder_sha256"], store, bounds)
    return dict(
        written,
        job=job,
        timeout_s=timeout,
        texts=len(ordered),
        per_repo=sources,
        tree_sitter=exact,
        missing=len(missing),
        resolvable=resolvable(out, ordered),
        worker_seconds=result.get("seconds"),
        cosine_min=result.get("cosine_min"),
        max_tokens=result.get("max_tokens"),
        encoder_sha256=result["encoder_sha256"],
        tokenizer_sha256=result["tokenizer_sha256"],
        ledger=registry.summary().to_dict(),
    )


def main(argv=None):
    p = argparse.ArgumentParser(prog="sci_ml_jobs_v2.cli embed-oss")
    p.add_argument("--bundle", required=True)
    p.add_argument("--repo", action="append", required=True, metavar="OWNER/REPO=PATH")
    p.add_argument("--out", required=True)
    p.add_argument("--budget-db", required=True)
    p.add_argument("--cap-usd", type=float, default=20.0)
    args = p.parse_args(argv)
    repos = dict(item.split("=", 1) for item in args.repo)
    for path in repos.values():
        subprocess.run(["git", "-C", path, "rev-parse", "HEAD"], check=True, capture_output=True)
    report = embed_oss_store(repos, args.bundle, args.out, args.budget_db, args.cap_usd)
    print(json.dumps(report, allow_nan=False))
    return 0 if not report["missing"] and report["resolvable"] == report["texts"] else 1
