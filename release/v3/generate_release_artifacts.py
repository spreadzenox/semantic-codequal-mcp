#!/usr/bin/env python3
"""Generate SPDX 2.3 SBOM and THIRD_PARTY_NOTICES.md from locked Cargo metadata."""

from __future__ import annotations

import datetime as dt
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT_DIR = Path(__file__).resolve().parent

ALLOWED_DUAL_TOKENS = (
    "MIT",
    "APACHE-2.0",
    "BSD",
    "ISC",
    "MPL-2.0",
    "ZLIB",
    "UNLICENSE",
    "CC0-1.0",
    "BSL-1.0",
    "UNICODE-3.0",
    "UNICODE-DFS-2016",
    "0BSD",
)


def parse_cargo_lock_checksums(lock_path: Path) -> dict[tuple[str, str], str]:
    checksums: dict[tuple[str, str], str] = {}
    text = lock_path.read_text(encoding="utf-8")
    for block in text.split("[[package]]")[1:]:
        name_m = re.search(r'^name = "([^"]+)"', block, re.M)
        ver_m = re.search(r'^version = "([^"]+)"', block, re.M)
        sum_m = re.search(r'^checksum = "([0-9a-f]{64})"', block, re.M)
        if name_m and ver_m and sum_m:
            checksums[(name_m.group(1), ver_m.group(1))] = sum_m.group(1)
    return checksums


def is_gpl_only(license_expr: str) -> bool:
    upper = license_expr.upper()
    if "GPL" not in upper and "AGPL" not in upper:
        return False
    if "LGPL" in upper:
        return False
    return not any(token in upper for token in ALLOWED_DUAL_TOKENS)


def spdx_id(name: str, version: str) -> str:
    cleaned = re.sub(r"[^A-Za-z0-9.-]+", "-", f"{name}-{version}")
    return f"SPDXRef-Package-{cleaned}"


def main() -> int:
    meta = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--locked", "--format-version", "1"],
            cwd=ROOT,
        )
    )
    lock_sums = parse_cargo_lock_checksums(ROOT / "Cargo.lock")
    packages = sorted(meta["packages"], key=lambda p: (p["name"].lower(), p["version"]))
    missing: list[str] = []
    gpl_only: list[tuple[str, str]] = []
    spdx_packages: list[dict] = []
    relationships: list[dict] = []
    notice_rows: list[tuple[str, str, str, str, str]] = []

    workspace_members = set(meta.get("workspace_members", []))
    root_ids = []
    for pkg in packages:
        name = pkg["name"]
        version = pkg["version"]
        source = pkg.get("source")
        lic = (pkg.get("license") or "").strip()
        lic_file = pkg.get("license_file")
        if source is not None:
            if not lic and not lic_file:
                missing.append(f"{name} {version}")
            if lic and is_gpl_only(lic):
                gpl_only.append((f"{name} {version}", lic))
        declared = lic if lic else ("NOASSERTION" if not lic_file else f"LicenseRef-{name}-file")
        repo_url = pkg.get("repository") or pkg.get("homepage") or "NOASSERTION"
        download = (
            f"https://crates.io/api/v1/crates/{name}/{version}/download"
            if source and "crates.io" in source
            else "NOASSERTION"
        )
        checksum = lock_sums.get((name, version))
        entry = {
            "SPDXID": spdx_id(name, version),
            "name": name,
            "versionInfo": version,
            "downloadLocation": download,
            "filesAnalyzed": False,
            "licenseConcluded": declared,
            "licenseDeclared": declared,
            "copyrightText": "NOASSERTION",
            "supplier": (
                "Organization: Semantic Code Intelligence Contributors"
                if source is None
                else "NOASSERTION"
            ),
            "externalRefs": [
                {
                    "referenceCategory": "PACKAGE-MANAGER",
                    "referenceType": "purl",
                    "referenceLocator": f"pkg:cargo/{name}@{version}",
                }
            ],
        }
        if checksum:
            entry["checksums"] = [{"algorithm": "SHA256", "checksumValue": checksum}]
        if repo_url != "NOASSERTION":
            entry["homepage"] = repo_url
        spdx_packages.append(entry)
        notice_rows.append(
            (name, version, declared, "workspace" if source is None else "crates.io", repo_url)
        )
        if pkg["id"] in workspace_members:
            root_ids.append(entry["SPDXID"])
            relationships.append(
                {
                    "spdxElementId": "SPDXRef-DOCUMENT",
                    "relationshipType": "DESCRIBES",
                    "relatedSpdxElement": entry["SPDXID"],
                }
            )

    if missing or gpl_only:
        print(f"ERROR: missing={missing} gpl_only={gpl_only}", file=sys.stderr)
        return 1

    # Add resolve dependency edges where available.
    id_to_spdx = {pkg["id"]: spdx_id(pkg["name"], pkg["version"]) for pkg in packages}
    resolve_nodes = (meta.get("resolve") or {}).get("nodes") or []
    for node in resolve_nodes:
        parent = id_to_spdx.get(node.get("id"))
        if not parent:
            continue
        for dep in node.get("dependencies", []):
            child = id_to_spdx.get(dep)
            if child:
                relationships.append(
                    {
                        "spdxElementId": parent,
                        "relationshipType": "DEPENDS_ON",
                        "relatedSpdxElement": child,
                    }
                )

    lock_digest = hashlib.sha256((ROOT / "Cargo.lock").read_bytes()).hexdigest()
    now_iso = dt.datetime.now(dt.UTC).strftime("%Y-%m-%dT%H:%M:%SZ")
    sbom = {
        "spdxVersion": "SPDX-2.3",
        "dataLicense": "CC0-1.0",
        "SPDXID": "SPDXRef-DOCUMENT",
        "name": "semantic-code-intel-3.0.0",
        "documentNamespace": f"https://semantic-code-intel.local/spdx/v3.0.0/{lock_digest}",
        "creationInfo": {
            "created": now_iso,
            "creators": ["Tool: release/v3/generate_release_artifacts.py"],
            "licenseListVersion": "3.26",
        },
        "comment": (
            f"Generated from Cargo.lock SHA-256 {lock_digest} "
            f"(packages={len(packages)}, missing=0, gpl_only=0)."
        ),
        "packages": spdx_packages,
        "relationships": relationships,
    }
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    sbom_path = OUT_DIR / "SPDX-SBOM.json"
    sbom_path.write_text(json.dumps(sbom, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    # Group license counts for summary.
    lic_counts: dict[str, int] = {}
    for _, _, declared, _, _ in notice_rows:
        lic_counts[declared] = lic_counts.get(declared, 0) + 1
    lines = [
        "# Third-Party Notices — Semantic Code Intelligence v3.0.0",
        "",
        "Project license: `MIT OR Apache-2.0`.",
        "",
        (
            f"Generated from `Cargo.lock` (SHA-256 `{lock_digest}`) "
            "via `release/v3/generate_release_artifacts.py`."
        ),
        "",
        f"- Total resolved packages (including workspace crates): **{len(packages)}**",
        "- Packages missing license metadata: **0**",
        "- GPL/AGPL-only packages: **0**",
        (
            "- Embedded Tree-sitter grammars: Python (MIT), TypeScript/TSX (MIT), "
            "JavaScript/JSX (MIT), Go (MIT), Rust (MIT)"
        ),
        "- Embedded SQL parser: `sqlparser` (Apache-2.0)",
        "",
        "## License expression summary",
        "",
        "| License | Count |",
        "|---|---:|",
    ]
    for lic, count in sorted(lic_counts.items(), key=lambda item: (-item[1], item[0])):
        lines.append(f"| `{lic}` | {count} |")
    lines.extend(
        [
            "",
            "## Full resolved package inventory",
            "",
            "| Crate | Version | License | Origin | Source |",
            "|---|---|---|---|---|",
        ]
    )
    for name, version, declared, origin, repo_url in notice_rows:
        src_cell = f"`{repo_url}`" if repo_url != "NOASSERTION" else "—"
        lines.append(f"| `{name}` | `{version}` | `{declared}` | {origin} | {src_cell} |")
    lines.append("")
    notices_path = OUT_DIR / "THIRD_PARTY_NOTICES.md"
    notices_path.write_text("\n".join(lines), encoding="utf-8")

    print(
        f"Generated {sbom_path.name} and {notices_path.name}: "
        f"packages={len(packages)} missing=0 gpl_only=0 workspace_members={len(root_ids)} "
        f"relationships={len(relationships)}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
