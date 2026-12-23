"""CLI unifiee de l'usine de donnees massive V2 (sci_data_v2)."""

from __future__ import annotations

import argparse
import json
import shutil
import sys
import time
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

from .oss_catalog import (
    ALLOWED_SPDX,
    CatalogError,
    GitHubDiscovery,
    build_curated_catalog,
    catalog_stats,
    load_catalog,
    load_pypi_records,
    merge_catalogs,
    save_catalog,
    select_stratified,
)
from .oss_harvester import HarvestConfig, HarvestError, harvest
from .oss_miner import (
    MinerError,
    mine_catalog_parallel,
)
from .schema import DATASET_DUP, DATASET_PERF, VALIDATION_SUBSPLITS
from .shard_writer import (
    DEFAULT_SHARD_TARGET_BYTES,
    MAX_SHARD_BYTES,
    ProductionAuditGateError,
    build_shards,
)
from .synth_gen import (
    StrictDockerFilter,
    generate_filtered_dup,
    generate_filtered_perf,
    load_llm_batch_jsonl,
    prepare_llm_candidates,
)
from .verify_v2 import verify_manifest

SMOKE_DEFAULT_REPOS: tuple[str, ...] = (
    "pytest-dev/iniconfig",
    "hukkin/tomli",
    "more-itertools/more-itertools",
    "pytoolz/toolz",
)
TARGET_10GO_BYTES = 10 * 1024**3


def _emit(payload: Mapping[str, Any]) -> None:
    print(json.dumps(payload, indent=2, sort_keys=True, ensure_ascii=False))


def _read_jsonl_records(path: str | Path) -> list[dict[str, Any]]:
    source = Path(path)
    if not source.is_file():
        return []
    records: list[dict[str, Any]] = []
    for line in source.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        item = json.loads(line)
        if isinstance(item, dict):
            records.append(item)
    return records


def _write_jsonl_records(records: Sequence[Mapping[str, Any]], path: str | Path) -> Path:
    target = Path(path)
    target.parent.mkdir(parents=True, exist_ok=True)
    with target.open("w", encoding="utf-8", newline="\n") as handle:
        for record in records:
            handle.write(
                json.dumps(record, sort_keys=True, ensure_ascii=False, allow_nan=False) + "\n"
            )
    return target


def cmd_catalog(args: argparse.Namespace) -> int:
    repos = build_curated_catalog()
    extra: list[Any] = []
    if args.pypi_jsonl:
        extra.extend(load_pypi_records(args.pypi_jsonl))
    if args.github_queries:
        queries = [query.strip() for query in args.github_queries.split(";;") if query.strip()]
        discovery = GitHubDiscovery(
            token=args.token,
            state_path=args.state_path,
            max_sleep_s=args.max_sleep_s,
        )
        extra.extend(
            discovery.discover(
                queries,
                max_pages_per_query=args.max_pages,
                per_page=args.per_page,
                max_repos=args.max_repos,
                min_stars=args.min_stars,
            )
        )
    merged = merge_catalogs(repos, extra) if extra else repos
    stats = catalog_stats(merged)
    selected = select_stratified(merged, args.limit, seed=args.seed) if args.limit else merged
    output = None
    if args.output:
        output = str(save_catalog(selected, args.output))
    payload = {
        "catalog_stats": stats,
        "selected_count": len(selected),
        "selected_stats": catalog_stats(selected),
        "output": output,
        "allowed_spdx": list(ALLOWED_SPDX),
    }
    _emit(payload)
    return 0 if stats["all_permissive"] else 1


def cmd_mine_oss(args: argparse.Namespace) -> int:
    catalog = load_catalog(args.catalog) if args.catalog else build_curated_catalog()
    selected = select_stratified(catalog, args.limit, seed=args.seed) if args.limit else catalog
    specs = [repo.to_dict() for repo in selected]
    summary = mine_catalog_parallel(
        specs,
        output_dir=args.output_dir,
        queue_path=args.queue_path,
        work_dir=args.work_dir,
        max_workers=args.max_workers,
        max_data_gb=args.max_data_gb,
        max_files=args.max_files,
        max_functions=args.max_functions,
        max_fragments=args.max_fragments,
        max_dup_pairs=args.max_dup_pairs,
        max_perf_pairs=args.max_perf_pairs,
        max_git_commits=args.max_git_commits,
        max_fragments_per_function=args.max_fragments_per_function,
    )
    _emit(summary)
    return 0 if not summary.get("errors") else 2


def cmd_generate_synth(args: argparse.Namespace) -> int:
    output_dir = Path(args.output_dir)
    output_dir.mkdir(parents=True, exist_ok=True)
    started = time.perf_counter()
    engine = StrictDockerFilter(
        tmp_root=args.tmp_root,
        cache_path=args.cache_path,
        workers=args.workers,
    )
    dup_accepted: list[dict[str, Any]] = []
    perf_accepted: list[dict[str, Any]] = []
    dup_info: dict[str, Any] = {}
    perf_info: dict[str, Any] = {}
    llm_summary: dict[str, Any] | None = None
    try:
        if args.llm_batch:
            llm_records = load_llm_batch_jsonl(args.llm_batch)
            llm_dup, llm_perf = prepare_llm_candidates(
                llm_records, default_kind=args.batch_kind, seed=args.seed
            )
            if llm_dup:
                accepted, report = engine.filter_dup_candidates(
                    llm_dup, batch_size=args.dup_batch_size
                )
                dup_accepted.extend(accepted)
                dup_info["llm_report"] = report.to_dict()
            if llm_perf:
                accepted, report = engine.filter_perf_candidates(
                    llm_perf, batch_size=args.perf_batch_size
                )
                perf_accepted.extend(accepted)
                perf_info["llm_report"] = report.to_dict()
            llm_summary = {
                "records": len(llm_records),
                "dup_candidates": len(llm_dup),
                "perf_candidates": len(llm_perf),
            }
        if args.dup_count > 0:
            remaining = max(0, args.dup_count - len(dup_accepted))
            if remaining:
                accepted, info = generate_filtered_dup(
                    remaining,
                    engine=engine,
                    seed=args.seed,
                    batch_size=args.dup_batch_size,
                    max_candidates=args.max_candidates,
                )
                dup_accepted.extend(accepted)
                dup_info["synth"] = info
        if args.perf_count > 0:
            remaining = max(0, args.perf_count - len(perf_accepted))
            if remaining:
                accepted, info = generate_filtered_perf(
                    remaining,
                    engine=engine,
                    seed=args.seed,
                    batch_size=args.perf_batch_size,
                    max_candidates=args.max_candidates,
                )
                perf_accepted.extend(accepted)
                perf_info["synth"] = info
    finally:
        engine.close()
    dup_path = _write_jsonl_records(dup_accepted, output_dir / "dup_examples.jsonl")
    perf_path = _write_jsonl_records(perf_accepted, output_dir / "perf_examples.jsonl")
    payload = {
        "output_dir": str(output_dir),
        "dup_examples": len(dup_accepted),
        "perf_examples": len(perf_accepted),
        "dup_jsonl": str(dup_path),
        "perf_jsonl": str(perf_path),
        "dup_info": dup_info,
        "perf_info": perf_info,
        "llm": llm_summary,
        "isolation": engine.isolation,
        "duration_s": round(time.perf_counter() - started, 4),
    }
    _emit(payload)
    return (
        0 if dup_accepted or perf_accepted or (args.dup_count == 0 and args.perf_count == 0) else 2
    )


def cmd_build_shards(args: argparse.Namespace) -> int:
    dup_examples: list[dict[str, Any]] = []
    perf_examples: list[dict[str, Any]] = []
    for path in args.dup_jsonl or []:
        dup_examples.extend(_read_jsonl_records(path))
    for path in args.perf_jsonl or []:
        perf_examples.extend(_read_jsonl_records(path))
    shard_target = int(args.shard_target_mb * 1024 * 1024)
    if shard_target <= 0 or shard_target > MAX_SHARD_BYTES:
        print("shard-target-mb doit etre dans (0, 128]", file=sys.stderr)
        return 2
    try:
        manifest = build_shards(
            dup_examples=dup_examples,
            perf_examples=perf_examples,
            output_dir=args.output_dir,
            seed=args.seed,
            shard_target_bytes=shard_target,
            require_production_audit=args.production,
        )
    except ProductionAuditGateError as exc:
        _emit({"error": str(exc), "gate": exc.gate})
        return 2
    except Exception as exc:
        _emit({"error": f"{type(exc).__name__}: {exc}"})
        return 2
    report = verify_manifest(args.output_dir, production=args.production)
    report_path = Path(args.output_dir) / "verify_report.json"
    report_path.write_text(
        json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    _emit({"manifest": manifest, "verify": report})
    return 0 if report["ok"] else 2


def cmd_verify(args: argparse.Namespace) -> int:
    try:
        report = verify_manifest(
            args.output_dir,
            production=args.production,
            raise_on_production_gate=False,
        )
    except ProductionAuditGateError as exc:
        _emit({"error": str(exc), "gate": exc.gate})
        return 2
    if args.report:
        target = Path(args.report)
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(
            json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )
    _emit(report)
    return 0 if report["ok"] else 1


def cmd_repair_v21(args: argparse.Namespace) -> int:
    from .repair_v21 import RepairError, run_repair

    try:
        summary = run_repair(
            args.output_dir,
            workers=args.workers,
            docker_parallel=args.docker_parallel,
            report_path=args.report,
            limit_scale=args.scale,
            cache_dir=args.cache_dir,
        )
    except RepairError as exc:
        _emit({"error": str(exc)})
        return 2
    keys = ("data_version", "dup_rows", "perf_rows", "new_dup_rows", "new_perf_rows")
    _emit({key: summary[key] for key in (*keys, "disk_bytes", "duration_s")})
    return 0


def cmd_upgrade_v22(args: argparse.Namespace) -> int:
    from .upgrade_v22 import UpgradeV22Error, run_upgrade

    try:
        summary = run_upgrade(
            args.output_dir,
            report_path=args.report,
            ops_cache_path=args.ops_cache,
            tmp_root=args.tmp_root,
            parallel=args.parallel,
            batch_size=args.batch_size,
            target_pool_size=args.pool_size,
        )
    except UpgradeV22Error as exc:
        _emit({"error": str(exc)})
        return 2
    keys = ("data_version", "dup_rows", "perf_rows", "new_dup_rows", "disk_bytes", "duration_s")
    _emit({key: summary[key] for key in keys})
    return 0


def cmd_upgrade_v23(args: argparse.Namespace) -> int:
    from .upgrade_v23 import UpgradeV23Error, run_upgrade

    try:
        summary = run_upgrade(
            args.output_dir,
            report_path=args.report,
            cache_dir=args.cache_dir,
            tmp_root=args.tmp_root,
            parallel=args.parallel,
            batch_size=args.batch_size,
        )
    except UpgradeV23Error as exc:
        _emit({"error": str(exc)})
        return 2
    keys = (
        "data_version",
        "perf_rows",
        "measured_pairs",
        "actionable_total",
        "disk_bytes",
        "duration_s",
    )
    _emit({key: summary.get(key) for key in keys})
    return 0


def cmd_smoke_test(args: argparse.Namespace) -> int:
    root = Path(args.root)
    if root.exists():
        shutil.rmtree(root)
    root.mkdir(parents=True, exist_ok=True)
    run_dir = root / "run"
    oss_dir = run_dir / "oss"
    shards_dir = root / "shards"
    started = time.perf_counter()
    phase_times: dict[str, float] = {}
    catalog = build_curated_catalog()
    by_slug = {repo.slug: repo for repo in catalog}
    if args.repos:
        selected_slugs = [slug.strip() for slug in args.repos.split(",") if slug.strip()]
    else:
        selected_slugs = list(SMOKE_DEFAULT_REPOS)
    selected = [by_slug[slug] for slug in selected_slugs if slug in by_slug]
    if not selected:
        print("aucun depot OSS valide dans le catalogue cure", file=sys.stderr)
        return 2
    phase_start = time.perf_counter()
    mining_summary = mine_catalog_parallel(
        [repo.to_dict() for repo in selected],
        output_dir=oss_dir,
        max_workers=args.workers,
        max_data_gb=30.0,
        max_files=args.max_files,
        max_functions=args.max_functions,
        max_fragments=args.max_fragments,
        max_dup_pairs=args.oss_dup_pairs,
        max_perf_pairs=args.oss_perf_pairs,
        max_git_commits=args.max_git_commits,
        max_fragments_per_function=args.max_fragments_per_function,
    )
    phase_times["mining_s"] = round(time.perf_counter() - phase_start, 4)
    oss_dup_candidates = _read_jsonl_records(oss_dir / "dup_candidates.jsonl")
    oss_perf_candidates = _read_jsonl_records(oss_dir / "perf_candidates.jsonl")
    engine = StrictDockerFilter(
        tmp_root=root / "oracle_tmp",
        cache_path=root / "oracle_cache.sqlite3",
        workers=args.workers,
    )
    accepted_oss_dup: list[dict[str, Any]] = []
    accepted_oss_perf: list[dict[str, Any]] = []
    oss_dup_report: dict[str, Any] | None = None
    oss_perf_report: dict[str, Any] | None = None
    dup_synth_accepted: list[dict[str, Any]] = []
    perf_synth_accepted: list[dict[str, Any]] = []
    dup_synth_info: dict[str, Any] = {}
    perf_synth_info: dict[str, Any] = {}
    try:
        phase_start = time.perf_counter()
        if oss_dup_candidates:
            accepted_oss_dup, report = engine.filter_dup_candidates(
                oss_dup_candidates[: args.oss_dup_pairs * len(selected)],
                batch_size=args.dup_batch_size,
            )
            oss_dup_report = report.to_dict()
        phase_times["oss_dup_filter_s"] = round(time.perf_counter() - phase_start, 4)
        phase_start = time.perf_counter()
        if oss_perf_candidates:
            accepted_oss_perf, report = engine.filter_perf_candidates(
                oss_perf_candidates[: args.oss_perf_pairs * len(selected)],
                batch_size=args.perf_batch_size,
            )
            oss_perf_report = report.to_dict()
        phase_times["oss_perf_filter_s"] = round(time.perf_counter() - phase_start, 4)
        accepted_oss_dup = accepted_oss_dup[: args.dup_count // 5]
        accepted_oss_perf = accepted_oss_perf[: args.perf_count // 5]
        phase_start = time.perf_counter()
        dup_remaining = max(0, args.dup_count - len(accepted_oss_dup))
        if dup_remaining:
            dup_synth_accepted, dup_synth_info = generate_filtered_dup(
                dup_remaining,
                engine=engine,
                seed=args.seed,
                batch_size=args.dup_batch_size,
                start_family=len(selected) * 1000,
            )
        phase_times["dup_synth_filter_s"] = round(time.perf_counter() - phase_start, 4)
        phase_start = time.perf_counter()
        perf_remaining = max(0, args.perf_count - len(accepted_oss_perf))
        if perf_remaining:
            perf_synth_accepted, perf_synth_info = generate_filtered_perf(
                perf_remaining,
                engine=engine,
                seed=args.seed,
                batch_size=args.perf_batch_size,
            )
        phase_times["perf_synth_filter_s"] = round(time.perf_counter() - phase_start, 4)
    finally:
        engine.close()
    dup_examples = [*accepted_oss_dup, *dup_synth_accepted][: args.dup_count]
    perf_examples = [*accepted_oss_perf, *perf_synth_accepted][: args.perf_count]
    dup_jsonl = _write_jsonl_records(dup_examples, run_dir / "dup_examples.jsonl")
    perf_jsonl = _write_jsonl_records(perf_examples, run_dir / "perf_examples.jsonl")
    phase_start = time.perf_counter()
    build_shards(
        dup_examples=dup_examples,
        perf_examples=perf_examples,
        output_dir=shards_dir,
        seed=args.seed,
        require_production_audit=False,
    )
    verify_report = verify_manifest(shards_dir, production=False)
    phase_times["build_verify_s"] = round(time.perf_counter() - phase_start, 4)
    elapsed = time.perf_counter() - started
    dup_used = sum(1 for ex in dup_examples if str(ex.get("source")) == "oss")
    perf_used = sum(1 for ex in perf_examples if str(ex.get("source")) == "oss")
    total_examples = len(dup_examples) + len(perf_examples)
    total_raw = int(verify_report.get("total_raw_bytes", 0))
    total_disk = int(verify_report.get("total_disk_bytes", 0))
    examples_per_minute = total_examples / (elapsed / 60.0) if elapsed > 0 else 0.0
    raw_mb_per_hour = (total_raw / 1e6) / (elapsed / 3600.0) if elapsed > 0 else 0.0
    disk_mb_per_hour = (total_disk / 1e6) / (elapsed / 3600.0) if elapsed > 0 else 0.0
    extrapolation = {
        "target_2x10go_bytes": 2 * TARGET_10GO_BYTES,
        "hours_by_disk_rate_per_dataset": (
            (TARGET_10GO_BYTES / (total_disk / elapsed) / 3600.0)
            if elapsed > 0 and total_disk > 0
            else None
        ),
        "hours_by_disk_rate_total_2x": (
            (2 * TARGET_10GO_BYTES / (total_disk / elapsed) / 3600.0)
            if elapsed > 0 and total_disk > 0
            else None
        ),
        "hours_by_raw_rate_total_2x": (
            (2 * TARGET_10GO_BYTES / (total_raw / elapsed) / 3600.0)
            if elapsed > 0 and total_raw > 0
            else None
        ),
    }
    clones_left = [
        str(path)
        for path in (oss_dir).rglob("clone-*")
        if path.is_dir() or path.name.startswith("clone-")
    ]
    git_dirs_left = [str(path) for path in root.rglob(".git") if path.exists()]
    oss_stats = {
        slug: data.get("stats", {}) for slug, data in (mining_summary.get("repos") or {}).items()
    }
    payload = {
        "smoke_root": str(root),
        "elapsed_s": round(elapsed, 4),
        "phase_times_s": phase_times,
        "dup_examples": len(dup_examples),
        "perf_examples": len(perf_examples),
        "total_examples": total_examples,
        "dup_examples_from_oss": dup_used,
        "perf_examples_from_oss": perf_used,
        "oss_repos": selected_slugs,
        "oss_mining": {
            "counts": mining_summary.get("counts"),
            "disk_gb": mining_summary.get("disk_gb"),
            "repos": oss_stats,
            "clones_left": clones_left,
            "git_dirs_left": git_dirs_left,
        },
        "oss_dup_candidates": len(oss_dup_candidates),
        "oss_dup_accepted": len(accepted_oss_dup),
        "oss_dup_filter": oss_dup_report,
        "oss_perf_candidates": len(oss_perf_candidates),
        "oss_perf_accepted": len(accepted_oss_perf),
        "oss_perf_filter": oss_perf_report,
        "dup_synth": {
            "candidates_generated": dup_synth_info.get("candidates_generated"),
            "reports": dup_synth_info.get("reports"),
        },
        "perf_synth": {
            "candidates_generated": perf_synth_info.get("candidates_generated"),
            "reports": perf_synth_info.get("reports"),
        },
        "verify": verify_report,
        "throughput": {
            "examples_per_minute": round(examples_per_minute, 3),
            "raw_mb_per_hour": round(raw_mb_per_hour, 3),
            "disk_mb_per_hour": round(disk_mb_per_hour, 3),
            "disk_ratio": round(total_disk / total_raw, 5) if total_raw else None,
            "extrapolation": extrapolation,
        },
        "inputs": {"dup_jsonl": str(dup_jsonl), "perf_jsonl": str(perf_jsonl)},
        "shards_dir": str(shards_dir),
        "validation_subsplits": list(VALIDATION_SUBSPLITS),
        "datasets": [DATASET_DUP, DATASET_PERF],
    }
    if args.report:
        report_path = Path(args.report)
        report_path.parent.mkdir(parents=True, exist_ok=True)
        report_path.write_text(
            json.dumps(payload, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )
    _emit(payload)
    success = bool(
        verify_report["ok"]
        and verify_report["zero_leakage_ok"]
        and verify_report["quarantined"] == 0
        and verify_report["f_labeled_negative"] == 0
        and not clones_left
        and not git_dirs_left
    )
    if not args.keep:
        shutil.rmtree(root, ignore_errors=True)
    return 0 if success else 2


def cmd_harvest(args: argparse.Namespace) -> int:
    try:
        payload = harvest(
            HarvestConfig(
                output_dir=args.output_dir,
                target_logical_gb=args.target_logical_gb,
                dataset=args.dataset,
                max_disk_gb=args.max_disk_gb,
                workers=args.workers,
                resume=args.resume,
                smoke=args.smoke,
                max_seconds=args.max_seconds,
                seed=args.seed,
                queue_path=args.queue_path,
                tasks_per_container=args.tasks_per_container,
                repos_limit=args.repos_limit,
                include_simple_index=args.include_simple_index,
                max_archive_mb=args.max_archive_mb,
                shard_target_mb=args.shard_target_mb,
                max_dup_per_repo=args.max_dup_per_repo,
                max_negatives_per_repo=args.max_negatives_per_repo,
                paired_every=args.paired_every,
                git_repos_limit=args.git_repos_limit,
                use_docker=not args.no_docker,
                sci_binary=args.sci_binary,
                seed_count_per_domain=args.seed_count_per_domain,
            )
        )
    except HarvestError as exc:
        _emit({"error": str(exc)})
        return 2
    if args.report:
        report_path = Path(args.report)
        report_path.parent.mkdir(parents=True, exist_ok=True)
        report_path.write_text(
            json.dumps(payload, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )
    output_payload = dict(payload)
    # Resume compact pour stdout si le rapport detaille est ecrit sur disque.
    if args.report:
        output_payload = {
            key: value
            for key, value in payload.items()
            if key not in {"manifest", "verify", "verify_production"}
        }
        output_payload["verify_ok"] = payload.get("verify", {}).get("ok")
        output_payload["verify_zero_leakage"] = payload.get("verify", {}).get("verify_zero_leakage")
        output_payload["production_ready"] = payload.get("verify_production", {}).get(
            "production_ready"
        )
    _emit(output_payload)
    report = payload.get("verify") or {}
    success = bool(
        report.get("ok")
        and report.get("verify_zero_leakage")
        and report.get("quarantined") == 0
        and report.get("f_labeled_negative") == 0
    )
    return 0 if success else 2


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="sci-data-v2",
        description="Usine de donnees massive v2: catalog, mine-oss, generate-synth, "
        "build-shards, verify, smoke-test",
    )
    sub = parser.add_subparsers(dest="command", required=True)

    catalog = sub.add_parser("catalog", help="construit un catalogue OSS stratifie permissif")
    catalog.add_argument("--output", default=None)
    catalog.add_argument("--pypi-jsonl", default=None)
    catalog.add_argument("--github-queries", default=None, help="requetes separees par ;;")
    catalog.add_argument("--token", default=None)
    catalog.add_argument("--state-path", default=None)
    catalog.add_argument("--max-pages", type=int, default=5)
    catalog.add_argument("--per-page", type=int, default=100)
    catalog.add_argument("--max-repos", type=int, default=2000)
    catalog.add_argument("--min-stars", type=int, default=5)
    catalog.add_argument("--max-sleep-s", type=float, default=3600.0)
    catalog.add_argument("--limit", type=int, default=0)
    catalog.add_argument("--seed", type=int, default=42)
    catalog.set_defaults(func=cmd_catalog)

    mine = sub.add_parser("mine-oss", help="collecte OSS streaming + purge .git")
    mine.add_argument("--output-dir", required=True)
    mine.add_argument("--catalog", default=None)
    mine.add_argument("--queue-path", default=None)
    mine.add_argument("--work-dir", default=None)
    mine.add_argument("--limit", type=int, default=0)
    mine.add_argument("--seed", type=int, default=42)
    mine.add_argument("--max-workers", type=int, default=2)
    mine.add_argument("--max-data-gb", type=float, default=30.0)
    mine.add_argument("--max-files", type=int, default=200)
    mine.add_argument("--max-functions", type=int, default=300)
    mine.add_argument("--max-fragments", type=int, default=300)
    mine.add_argument("--max-dup-pairs", type=int, default=120)
    mine.add_argument("--max-perf-pairs", type=int, default=80)
    mine.add_argument("--max-git-commits", type=int, default=12)
    mine.add_argument("--max-fragments-per-function", type=int, default=48)
    mine.set_defaults(func=cmd_mine_oss)

    synth = sub.add_parser("generate-synth", help="generation + filtre Docker strict")
    synth.add_argument("--output-dir", required=True)
    synth.add_argument("--dup-count", type=int, default=200)
    synth.add_argument("--perf-count", type=int, default=200)
    synth.add_argument("--seed", type=int, default=0)
    synth.add_argument("--workers", type=int, default=2)
    synth.add_argument("--dup-batch-size", type=int, default=28)
    synth.add_argument("--perf-batch-size", type=int, default=24)
    synth.add_argument("--max-candidates", type=int, default=None)
    synth.add_argument("--tmp-root", default=None)
    synth.add_argument("--cache-path", default=None)
    synth.add_argument("--llm-batch", default=None)
    synth.add_argument("--batch-kind", choices=["dup", "perf"], default="dup")
    synth.set_defaults(func=cmd_generate_synth)

    shards = sub.add_parser("build-shards", help="ecrit shards zstd + manifeste + verify")
    shards.add_argument("--output-dir", required=True)
    shards.add_argument("--dup-jsonl", action="append", default=[])
    shards.add_argument("--perf-jsonl", action="append", default=[])
    shards.add_argument("--seed", type=int, default=42)
    shards.add_argument(
        "--shard-target-mb",
        type=float,
        default=DEFAULT_SHARD_TARGET_BYTES / (1024 * 1024),
    )
    shards.add_argument("--production", action="store_true")
    shards.set_defaults(func=cmd_build_shards)

    verify = sub.add_parser("verify", help="verifie manifeste, SHA-256, fuites et labels")
    verify.add_argument("--output-dir", "--root", dest="output_dir", required=True)
    verify.add_argument("--production", action="store_true")
    verify.add_argument("--report", default=None)
    verify.set_defaults(func=cmd_verify)

    repair = sub.add_parser(
        "repair-v21",
        help="correction v2.1 sur place (labels formels sci, Type-1..4, retrieval, F, "
        "classes [cpu, pic], opaques) en conservant les blobs OSS",
    )
    repair.add_argument("--output-dir", required=True)
    repair.add_argument("--workers", type=int, default=4, help="preuves sci en parallele")
    repair.add_argument("--docker-parallel", type=int, default=3)
    repair.add_argument("--scale", type=float, default=1.0, help="facteur des quotas generes")
    repair.add_argument("--report", default=None, help="resume JSON (hors data/)")
    repair.add_argument("--cache-dir", default=None, help="cache preuves/mesures (hors data/)")
    repair.set_defaults(func=cmd_repair_v21)

    upgrade = sub.add_parser(
        "upgrade-v22",
        help="mise a niveau v2.2 atomique (mesure reelle ops/peak perf_v2 + pools "
        "retrieval 40..60 candidats/requete)",
    )
    upgrade.add_argument("--output-dir", "--root", dest="output_dir", required=True)
    upgrade.add_argument("--report", default=None)
    upgrade.add_argument("--ops-cache", default=None)
    upgrade.add_argument("--tmp-root", default=None)
    upgrade.add_argument("--parallel", type=int, default=2)
    upgrade.add_argument("--batch-size", type=int, default=60)
    upgrade.add_argument("--pool-size", type=int, default=48)
    upgrade.set_defaults(func=cmd_upgrade_v22)

    upgrade_v23 = sub.add_parser(
        "upgrade-v23",
        help="mise a niveau v2.3 atomique (mesures appariees AB/BA g_cpu/g_ram + Pareto)",
    )
    upgrade_v23.add_argument("--output-dir", "--root", dest="output_dir", required=True)
    upgrade_v23.add_argument("--report", default=None)
    upgrade_v23.add_argument("--cache-dir", default="/tmp/sci_v23_cache")
    upgrade_v23.add_argument("--tmp-root", default=None)
    upgrade_v23.add_argument("--parallel", type=int, default=2)
    upgrade_v23.add_argument("--batch-size", type=int, default=100)
    upgrade_v23.set_defaults(func=cmd_upgrade_v23)

    harvest_parser = sub.add_parser(
        "harvest",
        help="moisson OSS PyPI/GitHub massive + oracle Docker par lots + shards Parquet",
    )
    harvest_parser.add_argument("--output-dir", default="data")
    harvest_parser.add_argument("--target-logical-gb", type=float, default=10.0)
    harvest_parser.add_argument(
        "--dataset", choices=["dup", "perf", "both", "dup_v2", "perf_v2"], default="both"
    )
    harvest_parser.add_argument("--max-disk-gb", type=float, default=26.0)
    harvest_parser.add_argument("--workers", type=int, default=2)
    harvest_parser.add_argument("--resume", action="store_true")
    harvest_parser.add_argument("--smoke", action="store_true")
    harvest_parser.add_argument("--max-seconds", type=float, default=None)
    harvest_parser.add_argument("--seed", type=int, default=42)
    harvest_parser.add_argument("--queue-path", default=None)
    harvest_parser.add_argument("--tasks-per-container", type=int, default=400)
    harvest_parser.add_argument("--repos-limit", type=int, default=0)
    harvest_parser.add_argument(
        "--include-simple-index",
        action=argparse.BooleanOptionalAction,
        default=True,
    )
    harvest_parser.add_argument("--max-archive-mb", type=float, default=25.0)
    harvest_parser.add_argument("--shard-target-mb", type=float, default=64.0)
    harvest_parser.add_argument("--max-dup-per-repo", type=int, default=1)
    harvest_parser.add_argument("--max-negatives-per-repo", type=int, default=1)
    harvest_parser.add_argument("--paired-every", type=int, default=20)
    harvest_parser.add_argument("--git-repos-limit", type=int, default=0)
    harvest_parser.add_argument("--no-docker", action="store_true")
    harvest_parser.add_argument("--sci-binary", default=None)
    harvest_parser.add_argument("--seed-count-per-domain", type=int, default=None)
    harvest_parser.add_argument("--report", default=None)
    harvest_parser.set_defaults(func=cmd_harvest)

    smoke = sub.add_parser("smoke-test", help="bout-en-bout reel + mesure de débit")
    smoke.add_argument("--root", default="/tmp/sci_v2_smoke")
    smoke.add_argument("--dup-count", type=int, default=200)
    smoke.add_argument("--perf-count", type=int, default=200)
    smoke.add_argument("--seed", type=int, default=0)
    smoke.add_argument("--workers", type=int, default=2)
    smoke.add_argument("--repos", default=None)
    smoke.add_argument("--max-files", type=int, default=25)
    smoke.add_argument("--max-functions", type=int, default=70)
    smoke.add_argument("--max-fragments", type=int, default=70)
    smoke.add_argument("--max-fragments-per-function", type=int, default=24)
    smoke.add_argument("--oss-dup-pairs", type=int, default=12)
    smoke.add_argument("--oss-perf-pairs", type=int, default=4)
    smoke.add_argument("--max-git-commits", type=int, default=4)
    smoke.add_argument("--dup-batch-size", type=int, default=28)
    smoke.add_argument("--perf-batch-size", type=int, default=24)
    smoke.add_argument("--keep", action="store_true")
    smoke.add_argument("--report", default=None)
    smoke.set_defaults(func=cmd_smoke_test)
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        return int(args.func(args))
    except CatalogError as exc:
        print(json.dumps({"error": f"CatalogError: {exc}"}), file=sys.stderr)
        return 2
    except MinerError as exc:
        print(json.dumps({"error": f"MinerError: {exc}"}), file=sys.stderr)
        return 2
    except HarvestError as exc:
        print(json.dumps({"error": f"HarvestError: {exc}"}), file=sys.stderr)
        return 2
    except KeyboardInterrupt:
        return 130


if __name__ == "__main__":
    raise SystemExit(main())
