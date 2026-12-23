from __future__ import annotations

import json
import subprocess
import urllib.parse
from pathlib import Path
from typing import Any

import pytest

from sci_data_v2.oss_catalog import (
    ALLOWED_SPDX,
    CatalogError,
    GitHubDiscovery,
    RateLimitError,
    audit_license_dir_extended,
    build_curated_catalog,
    catalog_stats,
    classify_domains,
    detect_spdx_extended,
    load_catalog,
    merge_catalogs,
    parse_pypi_record,
    save_catalog,
    select_stratified,
    stratum_for_stars,
    verify_license_at_commit,
)


def _gh_item(
    full_name: str,
    stars: int,
    spdx: str | None,
    topics: list[str] | None = None,
) -> dict[str, Any]:
    return {
        "id": abs(hash(full_name)) % 100000,
        "full_name": full_name,
        "name": full_name.split("/")[-1],
        "clone_url": f"https://github.com/{full_name}.git",
        "stargazers_count": stars,
        "description": "example repository",
        "topics": topics or ["cli"],
        "default_branch": "main",
        "license": {"spdx_id": spdx} if spdx else None,
    }


class FakeTransport:
    def __init__(self, handler: Any) -> None:
        self.handler = handler
        self.calls: list[tuple[str, dict[str, str]]] = []

    def __call__(self, url: str, headers: dict[str, str]) -> tuple[int, dict[str, str], bytes]:
        self.calls.append((url, dict(headers)))
        return self.handler(url, headers)


def test_curated_catalog_stratification_domains_and_selection() -> None:
    catalog = build_curated_catalog()
    stats = catalog_stats(catalog)
    assert stats["total"] >= 50
    assert stats["all_permissive"] is True
    assert stats["domain_count"] >= 15
    assert stats["domains_ok"] is True
    assert stats["long_tail_share_ok"] is True
    assert stats["by_stratum"]["long_tail"] >= 1
    assert stats["by_stratum"]["mid_tier"] >= 1
    assert stats["by_stratum"]["major"] >= 1
    assert set(repo.spdx for repo in catalog) <= set(ALLOWED_SPDX)
    assert isinstance(ALLOWED_SPDX, tuple)
    assert {
        "MIT",
        "Apache-2.0",
        "BSD-2-Clause",
        "BSD-3-Clause",
        "ISC",
        "PSF-2.0",
        "0BSD",
        "Unlicense",
    } == set(ALLOWED_SPDX)
    selected = select_stratified(catalog, 24, seed=7)
    assert len(selected) == 24
    selected_stats = catalog_stats(selected)
    assert selected_stats["long_tail_share"] >= 0.50
    assert selected == select_stratified(catalog, 24, seed=7)
    different = select_stratified(catalog, 24, seed=8)
    assert [repo.slug for repo in selected] != [repo.slug for repo in different]
    # Bornes de strates explicites.
    assert stratum_for_stars(5) == "long_tail"
    assert stratum_for_stars(500) == "long_tail"
    assert stratum_for_stars(501) == "mid_tier"
    assert stratum_for_stars(5000) == "mid_tier"
    assert stratum_for_stars(5001) == "major"
    assert stratum_for_stars(None) == "long_tail"
    with pytest.raises(CatalogError):
        stratum_for_stars(-1)
    with pytest.raises(CatalogError):
        select_stratified(catalog, -1)


def test_github_discovery_filters_strata_paginates_resumes_and_etag() -> None:
    items_page1 = [
        _gh_item("gpl/repo", 200, "GPL-3.0-only"),
        _gh_item("mit/low", 120, "MIT", ["cli", "etl"]),
    ]
    items_page2 = [
        _gh_item("apache/mid", 2000, "Apache-2.0", ["http", "async"]),
    ]
    urls: list[str] = []

    def handler(url: str, headers: dict[str, str]) -> tuple[int, dict[str, str], bytes]:
        urls.append(url)
        page = urllib.parse.parse_qs(urllib.parse.urlsplit(url).query).get("page", ["1"])[0]
        if page == "2":
            payload = {"items": items_page2}
            return 200, {"ETag": '"etag-2"'}, json.dumps(payload).encode()
        payload = {"items": items_page1}
        return 200, {"ETag": '"etag-1"'}, json.dumps(payload).encode()

    state_path = Path("/tmp/sci_v2_catalog_state_test.json")
    state_path.unlink(missing_ok=True)
    transport = FakeTransport(handler)
    discovery = GitHubDiscovery(
        transport=transport,
        state_path=state_path,
        token="tok-123",
    )
    first = discovery.discover(["language:Python stars:5..500"], max_pages_per_query=1, per_page=2)
    assert [repo.slug for repo in first] == ["mit/low"]
    assert first[0].stratum == "long_tail"
    assert first[0].domains == ("cli_tooling", "data_pipeline")
    assert transport.calls[0][1]["Authorization"] == "Bearer tok-123"
    assert "q=language%3APython" in transport.calls[0][0]
    assert state_path.is_file()
    state = json.loads(state_path.read_text(encoding="utf-8"))
    assert state["next_url"] and state["next_url"].endswith("page=2")
    assert state["etags"]

    transport2 = FakeTransport(handler)
    resumed = GitHubDiscovery(transport=transport2, state_path=state_path)
    second = resumed.discover(["language:Python stars:5..500"], max_pages_per_query=2, per_page=2)
    assert [repo.slug for repo in second] == ["apache/mid"]
    assert second[0].stratum == "mid_tier"
    assert "page=2" in transport2.calls[0][0]
    state_after = json.loads(state_path.read_text(encoding="utf-8"))
    assert state_after["next_url"] is None

    # Relance complete -> ETag envoye, 304 -> aucun doublon.
    seen_headers: list[dict[str, str]] = []

    def handler_304(url: str, headers: dict[str, str]) -> tuple[int, dict[str, str], bytes]:
        seen_headers.append(dict(headers))
        return 304, {"ETag": '"etag-1"'}, b""

    third = GitHubDiscovery(transport=FakeTransport(handler_304), state_path=state_path)
    assert third.discover(["language:Python stars:5..500"], per_page=2) == []
    assert any("If-None-Match" in headers for headers in seen_headers)
    state_path.unlink(missing_ok=True)


def test_github_rate_limit_backoff_and_rejection() -> None:
    calls = {"n": 0}

    def handler(url: str, headers: dict[str, str]) -> tuple[int, dict[str, str], bytes]:
        calls["n"] += 1
        if calls["n"] == 1:
            return (
                403,
                {"Retry-After": "2", "X-RateLimit-Remaining": "0"},
                b"rate limited",
            )
        payload = {"items": [_gh_item("mit/ok", 50, "MIT")]}
        return 200, {"ETag": '"e"'}, json.dumps(payload).encode()

    sleeps: list[float] = []
    discovery = GitHubDiscovery(
        transport=FakeTransport(handler),
        sleep_fn=sleeps.append,
        now_fn=lambda: 1000.0,
    )
    repos = discovery.discover(["q"], max_pages_per_query=1, per_page=10)
    assert [repo.slug for repo in repos] == ["mit/ok"]
    assert sleeps and abs(sleeps[0] - 2.0) < 1e-9
    assert discovery.state.requests_made == 2
    assert discovery.state.rate_limit_remaining == 0

    def always_403(url: str, headers: dict[str, str]) -> tuple[int, dict[str, str], bytes]:
        return 403, {"Retry-After": "60"}, b"no"

    limited = GitHubDiscovery(
        transport=FakeTransport(always_403),
        sleep_fn=lambda _value: None,
        max_sleep_s=1.0,
    )
    with pytest.raises(RateLimitError):
        limited.discover(["q"], max_pages_per_query=1, per_page=10)


def test_pypi_ingestion_extended_spdx_and_domain_classification() -> None:
    good = parse_pypi_record(
        {
            "info": {
                "name": "demo",
                "license": "MIT",
                "project_urls": {"Home": "https://github.com/acme/demo"},
                "summary": "SQL ETL toolkit",
                "classifiers": ["License :: OSI Approved :: MIT License"],
                "topics": ["etl", "sql"],
            }
        }
    )
    assert good is not None
    assert good.slug == "acme/demo"
    assert good.spdx == "MIT"
    assert good.source == "pypi"
    assert "data_pipeline" in good.domains
    rejected = parse_pypi_record(
        {
            "info": {
                "name": "bad",
                "license": "GPL-3.0-only",
                "project_urls": {"Home": "https://github.com/acme/bad"},
            }
        }
    )
    assert rejected is None
    assert parse_pypi_record({"info": {"name": "x", "license": "MIT"}}) is None
    isc = (
        "ISC License\n"
        "Permission to use, copy, modify, and/or distribute this software for any purpose "
        "with or without fee is hereby granted.\n"
    )
    assert detect_spdx_extended(isc) == "ISC"
    psf = "Python Software Foundation License\nPSF LICENSE AGREEMENT\n"
    assert detect_spdx_extended(psf) == "PSF-2.0"
    bsdtwo = "BSD 2-Clause License\nRedistribution and use in source and binary forms..."
    assert detect_spdx_extended(bsdtwo) == "BSD-2-Clause"
    assert detect_spdx_extended("All rights reserved") is None
    assert classify_domains(["finance", "trading"], "quant lib", "x") == ("finance",)
    assert classify_domains([], "", "plain") == ("devtools",)


def test_extended_license_audit_and_commit_verification(tmp_path: Path) -> None:
    repo = tmp_path / "repo"
    repo.mkdir()
    isc_dir = tmp_path / "isc"
    isc_dir.mkdir()
    (isc_dir / "LICENSE").write_text(
        "ISC License\nPermission to use, copy, modify, and/or distribute this software "
        "for any purpose with or without fee is hereby granted.\n",
        encoding="utf-8",
    )
    audit = audit_license_dir_extended(isc_dir, repo="isc")
    assert audit.spdx == "ISC"
    assert audit.quarantined is False
    gpl_dir = tmp_path / "gpl"
    gpl_dir.mkdir()
    (gpl_dir / "LICENSE").write_text("GNU GENERAL PUBLIC LICENSE\nVersion 3\n", encoding="utf-8")
    gpl_audit = audit_license_dir_extended(gpl_dir, repo="gpl")
    assert gpl_audit.quarantined is True
    assert gpl_audit.spdx == "GPL-3.0-only"
    assert audit_license_dir_extended(tmp_path / "missing", repo="m").quarantined is True

    # Depot git local: verifie la licence exacte au commit (sans checkout).
    git_repo = tmp_path / "gitrepo"
    git_repo.mkdir()
    subprocess.run(["git", "init", "-q"], cwd=git_repo, check=True)
    subprocess.run(["git", "config", "user.email", "a@b.c"], cwd=git_repo, check=True)
    subprocess.run(["git", "config", "user.name", "tester"], cwd=git_repo, check=True)
    (git_repo / "LICENSE").write_text(
        "MIT License\nPermission is hereby granted, free of charge, to any person obtaining "
        "a copy of this software.\nTHE SOFTWARE IS PROVIDED AS IS.\n",
        encoding="utf-8",
    )
    (git_repo / "mod.py").write_text("def f(x):\n    return x + 1\n", encoding="utf-8")
    subprocess.run(["git", "add", "."], cwd=git_repo, check=True)
    subprocess.run(["git", "commit", "-qm", "init"], cwd=git_repo, check=True)
    head = subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=git_repo, check=True, capture_output=True, text=True
    ).stdout.strip()
    verified = verify_license_at_commit(git_repo, head, repo="local/repo")
    assert verified.spdx == "MIT"
    assert verified.quarantined is False
    bad_commit = verify_license_at_commit(git_repo, "not-a-sha", repo="local/repo")
    assert bad_commit.quarantined is True
    missing_commit = verify_license_at_commit(git_repo, "0" * 40, repo="local/repo")
    assert missing_commit.quarantined is True


def test_catalog_save_merge_and_load(tmp_path: Path) -> None:
    catalog = build_curated_catalog()
    target = tmp_path / "catalog.json"
    save_catalog(catalog[:5], target)
    loaded = load_catalog(target)
    assert [repo.slug for repo in loaded] == [repo.slug for repo in catalog[:5]]
    merged = merge_catalogs(catalog[:2], [loaded[0]])
    assert len(merged) == 2
    assert catalog_stats([])["long_tail_share_ok"] is False
