"""Product validation of the certified v2 bundle on five OSS Python repositories.

Each repository is shallow-cloned (or copied from a local path in tests) into a
temporary directory under ``/tmp`` purged in ``finally``. The release ``sci`` binary
runs with ``SCI_MODEL_DIR=<bundle>``: every ML-enriched answer must report
``ml_available == true`` (no silent fallback). Measured: cold indexing, warm
``check_diff`` p95, ``find_duplicates`` (verified intra-function duplicates and noise),
a positive ``find_existing_implementation``, ``estimate_resource_cost`` and
``scan_repo`` hotspots, then final workspace checks and ``docs/VALIDATION-REPORT-V2.md``.
"""

import argparse
import ast
import hashlib
import json
import math
import os
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
REPOS = (
    "pallets/click",
    "pallets/itsdangerous",
    "pallets/flask",
    "encode/httpx",
    "Textualize/rich",
)
TMP_PREFIX = "sci-oss-v2-"
CHECK_DIFF_RUNS = 20
CHECK_DIFF_P95_MS = 500
NOISE_MAX = 0.10
TINY_BYTES = 64
ML_TOOLS = ("scan-repo", "estimate-resource-cost")


class ValidationError(RuntimeError):
    pass


def require(ok, message):
    if not ok:
        raise ValidationError(message)


def p95(values):
    values = sorted(values)
    return values[math.ceil(0.95 * len(values)) - 1]


def git(repo, *args, timeout=300):
    return subprocess.run(
        ["git", "-C", repo, *args], check=True, capture_output=True, text=True, timeout=timeout
    ).stdout


class Sci:
    """The release binary, the bundle in its environment, every ML status recorded."""

    def __init__(self, binary, bundle, timeout=900, *, embeddings=None):
        """``bundle=None`` is the deterministic-only run: no ``SCI_MODEL_DIR``, ML
        statuses are recorded as reported and never required."""
        self.binary = str(binary)
        self.strict = bundle is not None
        self.env = {
            k: v for k, v in os.environ.items() if k not in ("SCI_MODEL_DIR", "SCI_EMBEDDINGS")
        }
        self.full = self.strict and embeddings is not None
        if self.full:
            self.env["SCI_EMBEDDINGS"] = str(embeddings)
        if self.strict:
            self.env["SCI_MODEL_DIR"] = str(bundle)
        self.timeout = timeout
        self.statuses = []

    def __call__(self, repo, tool, request):
        start = time.perf_counter()
        out = subprocess.run(
            [self.binary, "--repo-root", repo, tool, "--input", "-", "--json"],
            input=json.dumps(request),
            capture_output=True,
            text=True,
            env=self.env,
            timeout=self.timeout,
        )
        elapsed = (time.perf_counter() - start) * 1000
        require(out.returncode in (0, 1), f"{tool} rc={out.returncode}: {out.stderr.strip()}")
        response = json.loads(out.stdout)
        data = response.get("data") or {}
        ml = data.get("ml")
        if self.full and tool == "find-existing-implementation":
            g3 = data.get("g3") or {}
            ok = g3.get("available") is True and g3.get("indexed_vectors", 0) > 0
            self.statuses.append((tool, ok, g3.get("reason")))
            require(ok, f"silent fallback in {tool} g3: {g3.get('reason')}")
        if self.full and tool == "compare-chunks":
            require(ml is not None, "compare-chunks has no ML status")
            for key in ("span_rank", "p_clone", "confidence"):
                score = ml.get(key)
                require(
                    type(score) in (float, int) and math.isfinite(score) and 0 <= score <= 1,
                    f"compare-chunks missing or invalid {key}",
                )
        require(
            not self.strict or tool not in ML_TOOLS or ml is not None, f"{tool} has no ML status"
        )
        if ml is None and tool in ML_TOOLS:
            self.statuses.append((tool, False, "no ML status in the answer"))
        if ml is not None:
            self.statuses.append((tool, ml.get("ml_available") is True, ml.get("reason")))
            require(
                not self.strict or ml.get("ml_available") is True,
                f"silent fallback in {tool}: {ml.get('reason')}",
            )
        return response, elapsed


def functions(repo):
    """(path, start, end, node, source) of every parseable Python function, sorted."""
    out = []
    for path in sorted(Path(repo).rglob("*.py")):
        rel = path.relative_to(repo).as_posix()
        if any(p.startswith(".") for p in Path(rel).parts):
            continue
        data = path.read_bytes()
        try:
            tree = ast.parse(data)
        except (SyntaxError, ValueError):
            continue
        lines = [0]
        for line in data.splitlines(keepends=True):
            lines.append(lines[-1] + len(line))
        for node in ast.walk(tree):
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                start = lines[node.lineno - 1] + node.col_offset
                end = lines[node.end_lineno - 1] + node.end_col_offset
                out.append((rel, start, end, node, data[start:end].decode()))
    return out


def nested_loop(node):
    loops = (ast.For, ast.AsyncFor, ast.While, ast.comprehension)
    return any(
        isinstance(n, loops) and any(isinstance(m, loops) for m in ast.walk(n) if m is not n)
        for n in ast.walk(node)
    )


def pick(funcs):
    """Deterministic probes: a mid-sized query function and a nested-loop cost target."""
    query = [f for f in funcs if len(f[3].body) >= 6 and 300 <= f[2] - f[1] <= 4000]
    loops = [f for f in funcs if nested_loop(f[3])]
    require(query, "no query function")
    return query[0], (
        loops
        or [f for f in funcs if any(isinstance(n, (ast.For, ast.While)) for n in ast.walk(f[3]))]
        or query
    )[0]


def enclosing(funcs, path, start, end):
    return [f for f in funcs if f[0] == path and f[1] <= start and end <= f[2]]


def same_function(funcs, locations):
    """Both ranges lie inside one function and do not overlap each other."""
    if len(locations) < 2:
        return False
    (a, b) = locations[:2]
    if a["path"] != b["path"] or not (
        a["end_byte"] <= b["start_byte"] or b["end_byte"] <= a["start_byte"]
    ):
        return False

    def inner(loc):
        found = enclosing(funcs, loc["path"], loc["start_byte"], loc["end_byte"])
        return {(f[1], f[2]) for f in found}

    return bool(inner(a) & inner(b))


def validate_repo(sci, name, repo, runs=CHECK_DIFF_RUNS):
    funcs = functions(repo)
    head = git(repo, "rev-parse", "HEAD").strip()
    result = dict(repo=name, revision=head, functions=len(funcs))
    index, ms = sci(repo, "index-repository", {"repo": ".", "head": "HEAD"})
    result.update(
        index_cold_ms=ms,
        indexed_functions=index["data"].get("indexed_functions"),
        index_complete=index["data"].get("complete") is True,
    )

    dups, _ = sci(repo, "find-duplicates", {"repo": ".", "limit": 50})
    findings = dups["data"]["findings"]
    tiny = [
        f
        for f in findings
        if any(loc["end_byte"] - loc["start_byte"] < TINY_BYTES for loc in f["locations"])
    ]
    intra, _ = sci(repo, "find-duplicates", {"repo": ".", "limit": 50, "intra_function_only": True})
    verified = [f for f in intra["data"]["findings"] if same_function(funcs, f["locations"])]
    result.update(
        duplicate_findings=len(findings),
        noise_rate=len(tiny) / len(findings) if findings else 0.0,
        intra_findings=len(intra["data"]["findings"]),
        intra_verified=len(verified),
    )

    query, target = pick(funcs)
    found, _ = sci(
        repo,
        "find-existing-implementation",
        {"repo": ".", "limit": 10, "query": {"language": "python", "source": query[4]}},
    )
    rank = next(
        (
            i + 1
            for i, c in enumerate(found.get("similar_candidates", []))
            if c["location"]["path"] == query[0]
            and c["location"]["start_byte"] < query[2]
            and query[1] < c["location"]["end_byte"]
        ),
        None,
    )
    result.update(find_existing_rank=rank, find_existing_query=f"{query[0]}:{query[1]}")

    if sci.full:
        sci(
            repo,
            "compare-chunks",
            {
                "repo": ".",
                "left": {"path": query[0], "start_byte": query[1], "end_byte": query[2]},
                "right": {"path": target[0], "start_byte": target[1], "end_byte": target[2]},
            },
        )

    cost, _ = sci(
        repo,
        "estimate-resource-cost",
        {
            "repo": ".",
            "target": {"path": target[0], "start_byte": target[1], "end_byte": target[2]},
        },
    )
    scan, _ = sci(repo, "scan-repo", {"repo": "."})
    hotspots = [
        f
        for f in scan["data"].get("historical_debt", [])
        if f.get("rule_id") == "resource_regression"
    ]
    actionable = [f for f in hotspots if (f.get("cost_class") or {}).get("alternative")]
    result.update(
        cost_target=f"{target[0]}:{target[1]}",
        cost_hotspots=len(cost["data"].get("hotspots", [])),
        scan_hotspots=len(hotspots),
        scan_actionable=len(actionable),
    )

    # Warm check_diff on a worktree edit duplicating the query function, then restore.
    path = Path(repo) / query[0]
    original = path.read_bytes()
    copy = query[4].replace(f"def {query[3].name}(", f"def {query[3].name}_sci_v2_copy(", 1)
    times = []
    ml_blocks = 0
    try:
        path.write_bytes(original + b"\n\n" + copy.encode() + b"\n")
        for i in range(runs + 1):
            diff, ms = sci(repo, "check-diff", {"repo": ".", "base": "HEAD", "head": "WORKTREE"})
            if i:
                times.append(ms)
            else:
                ml_blocks = ml_only_blocks(diff)
    finally:
        path.write_bytes(original)
        git(repo, "checkout", "--", query[0])
    status = git(repo, "status", "--porcelain", "--untracked-files=all")
    result.update(
        check_diff_p95_ms=p95(times),
        check_diff_runs=len(times),
        check_diff_ml_only_blocks=ml_blocks,
        workspace_clean=not [s for s in status.splitlines() if not s.startswith("!!")],
        workspace_status=status.strip(),
    )
    return result


def ml_only_blocks(response):
    """FAIL gates of check_diff that carry a model field. Gates come from deterministic
    cost regressions; a gate holding an ``ml`` entry would be a block the model made."""
    gates = (response.get("data") or {}).get("gates") or []
    return sum(
        1
        for gate in gates
        if isinstance(gate, dict)
        and gate.get("verdict") == "FAIL"
        and any(str(k).startswith("ml") for k in gate)
    )


def checkout(name, dest, local=None):
    if local:
        shutil.copytree(local, dest, symlinks=True)
    else:
        subprocess.run(
            ["git", "clone", "-q", "--depth", "1", f"https://github.com/{name}.git", str(dest)],
            check=True,
            timeout=900,
        )
    return dest


def gates(results, statuses, expected):
    return dict(
        repos_validated=len(results) == expected,
        ml_available=bool(statuses) and all(ok for _, ok, _ in statuses),
        index_complete=all(r["index_complete"] for r in results),
        click_under_5s=all(
            r["index_cold_ms"] < 5000 for r in results if r["repo"] == "pallets/click"
        ),
        check_diff_p95=all(r["check_diff_p95_ms"] < CHECK_DIFF_P95_MS for r in results),
        intra_function_duplicates=sum(r["intra_verified"] for r in results) > 0,
        noise=all(r["noise_rate"] <= NOISE_MAX for r in results),
        find_existing_positive=all(r["find_existing_rank"] is not None for r in results),
        actionable_hotspots=sum(r["scan_actionable"] + r["cost_hotspots"] for r in results) > 0,
        workspace_clean=all(r["workspace_clean"] for r in results),
        no_ml_only_block=all(r.get("check_diff_ml_only_blocks", 0) == 0 for r in results),
    )


def render(report):
    yes = {True: "oui", False: "**non**"}
    lines = [
        "# Rapport de validation v2 — cinq dépôts OSS",
        "",
        f"- Binaire : `{report['sci']}`",
        f"- Bundle : `{report['bundle']}` (manifeste `{report['manifest_sha256']}`)"
        if report["bundle"]
        else "- Bundle : aucun — exécution déterministe seule (`SCI_MODEL_DIR` non défini)",
        f"- Date UTC : {report['created_at_utc']}",
        f"- Verdict : **{'VALIDÉ' if report['passed'] else 'ÉCHEC'}**",
        "",
        "| Dépôt | Révision | Fonctions indexées | Index froid ms | check_diff p95 ms | "
        "Doublons | Bruit | Intra vérifiés | find_existing rang | Hotspots coût | "
        "Hotspots scan (actionnables) | Workspace propre |",
        "|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|",
    ]
    for r in report["repos"]:
        lines.append(
            f"| {r['repo']} | `{r['revision'][:12]}` | {r['indexed_functions']} | "
            f"{r['index_cold_ms']:.0f} | {r['check_diff_p95_ms']:.1f} | "
            f"{r['duplicate_findings']} | {r['noise_rate']:.1%} | {r['intra_verified']}"
            f"/{r['intra_findings']} | {r['find_existing_rank'] or '—'} | {r['cost_hotspots']} | "
            f"{r['scan_hotspots']} ({r['scan_actionable']}) | {yes[r['workspace_clean']]} |"
        )
    lines += ["", "## Critères", "", "| Critère | Résultat |", "|---|---|"]
    lines += [f"| `{k}` | {yes[v]} |" for k, v in report["gates"].items()]
    lines += [
        "",
        "## Contrôles finaux",
        "",
        f"- Réponses avec statut ML : {len(report['ml_statuses'])}, toutes "
        f"`ml_available = true` : {yes[report['gates']['ml_available']]}.",
        f"- Répertoire temporaire `/tmp/{TMP_PREFIX}*` restant : {report['tmp_left']}.",
        f"- Seuils : check_diff p95 < {CHECK_DIFF_P95_MS} ms, bruit ≤ {NOISE_MAX:.0%} "
        f"(fragments < {TINY_BYTES} octets), {CHECK_DIFF_RUNS} mesures chaudes après une "
        "exécution d'échauffement.",
    ]
    if report["errors"]:
        lines += ["", "## Erreurs", ""] + [f"- {name} : {e}" for name, e in report["errors"]]
    return "\n".join(lines) + "\n"


def validate(
    sci_binary,
    bundle,
    report_path,
    *,
    embeddings=None,
    repos=REPOS,
    local=None,
    runs=CHECK_DIFF_RUNS,
    tmp_root="/tmp",
):
    sci_binary = Path(sci_binary)
    require(sci_binary.is_file() and os.access(sci_binary, os.X_OK), "sci binary")
    manifest = None
    if bundle is not None:
        bundle = Path(bundle)
        manifest = bundle / "manifest.json"
        require(manifest.is_file(), "bundle manifest")
    sci = Sci(sci_binary, bundle, embeddings=embeddings)
    results, errors = [], []
    work = Path(tempfile.mkdtemp(prefix=TMP_PREFIX, dir=tmp_root))
    try:
        for name in repos:
            dest = work / name.replace("/", "__")
            try:
                checkout(name, dest, (local or {}).get(name))
                results.append(validate_repo(sci, name, str(dest), runs))
            except (ValidationError, subprocess.SubprocessError, OSError, KeyError) as exc:
                errors.append((name, str(exc)))
    finally:
        shutil.rmtree(work, ignore_errors=True)
    g = gates(results, sci.statuses, len(repos))
    report = dict(
        sci=str(sci_binary),
        bundle=str(bundle) if bundle is not None else None,
        manifest_sha256=hashlib.sha256(manifest.read_bytes()).hexdigest() if manifest else None,
        created_at_utc=time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        repos=results,
        errors=errors,
        gates=g,
        ml_statuses=sci.statuses,
        tmp_left=int(work.exists()),
        passed=not errors and len(results) == len(repos) and all(g.values()) and not work.exists(),
    )
    report_path = Path(report_path)
    report_path.parent.mkdir(parents=True, exist_ok=True)
    tmp = report_path.with_name(report_path.name + ".tmp")
    tmp.write_text(render(report))
    os.replace(tmp, report_path)
    return report


def main(argv=None):
    p = argparse.ArgumentParser(prog="sci_ml_jobs_v2.cli oss-validate")
    p.add_argument("--sci", "--sci-binary", default=str(ROOT / "target/release/sci"))
    p.add_argument("--embeddings", type=Path, help="pinned sci-embeddings/1 JSONL store")
    p.add_argument("--model-dir", "--bundle", default=str(ROOT / "models/v2_certified"))
    p.add_argument("--report", default=str(ROOT / "docs/VALIDATION-REPORT-V2.md"))
    p.add_argument("--local", action="append", default=[], metavar="OWNER/REPO=PATH")
    p.add_argument("--runs", type=int, default=CHECK_DIFF_RUNS)
    p.add_argument(
        "--deterministic-only",
        action="store_true",
        help="no bundle: measure the deterministic product, ml_available reported as is",
    )
    args = p.parse_args(argv)
    local = dict(item.split("=", 1) for item in args.local)
    bundle = None if args.deterministic_only else args.model_dir
    report = validate(
        args.sci, bundle, args.report, embeddings=args.embeddings, local=local, runs=args.runs
    )
    print(
        json.dumps(
            dict(passed=report["passed"], gates=report["gates"], errors=report["errors"]),
            allow_nan=False,
        )
    )
    return 0 if report["passed"] else 1
