#!/usr/bin/env python3
"""Wrap a sci binary as an MCP bundle (.mcpb) and write the registry entry.

    package_mcpb.py bundle --target x86_64-unknown-linux-gnu --binary target/release/sci --out dist
    package_mcpb.py registry --bundles dist --out server.json

A bundle is a zip holding `manifest.json` (MCPB 0.3) and `server/sci`. The format
has no CPU-architecture key, so there is one bundle per target. `registry` writes
the `server.json` of the official MCP registry with the digest of each bundle. Both
are checked against the schemas in `schemas/` when `jsonschema` is installed.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import re
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
REPOSITORY = "https://github.com/spreadzenox/semantic-codequal-mcp"
NAME = "semantic-codequal-mcp"
SUMMARY = "Local checks for coding agents: code the repository already has, costly loops, N+1 queries."
PLATFORMS = {"linux": "linux", "darwin": "darwin", "windows": "win32"}
TOOLS = {
    "index_repository": "Read the repository once and keep a summary of every function.",
    "update_index": "Bring the index up to date after an edit.",
    "find_existing_implementation": "Find code the repository already has for a draft or a description.",
    "check_diff": "Check a change against the project policy: duplicates, costly loops, N+1 queries.",
    "find_duplicates": "List duplicated ranges within or across functions.",
    "find_factorizable_duplicates": "Find pairs that one verified helper can replace.",
    "compare_chunks": "Compare two ranges of code and give the evidence of a clone.",
    "compare_functions": "Compare the signatures, effects and control flow of two functions.",
    "estimate_resource_cost": "Bound the CPU and peak memory cost of a function.",
    "compare_resource_cost": "Compare the cost of a function before and after a change.",
    "scan_repo": "Inventory the refactoring and cost hotspots of a repository.",
    "prove_equivalence": "Replay the deterministic proof that two functions are equivalent.",
    "inspect_semantic_ir": "Show the instructions and dependencies sci read from a function.",
    "get_duplication_metrics": "Count duplicated and eligible tokens.",
    "get_gate_report": "Read a finished check report by its identifier.",
    "get_analysis_coverage": "Measure how much of the repository sci could parse.",
}


def version() -> str:
    found = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.M)
    if not found:
        raise SystemExit("no workspace version in Cargo.toml")
    return found.group(1)


def check(document: dict, schema: str) -> None:
    try:
        import jsonschema
    except ImportError:
        return
    jsonschema.validate(document, json.loads((HERE / "schemas" / schema).read_text()))


def manifest(target: str) -> dict:
    system = next((value for key, value in PLATFORMS.items() if key in target), None)
    if system is None:
        raise SystemExit(f"no MCPB platform for {target}")
    binary = "sci.exe" if system == "win32" else "sci"
    document = {
        "manifest_version": "0.3",
        "name": NAME,
        "display_name": "sci: code quality checks for coding agents",
        "version": version(),
        "description": SUMMARY,
        "long_description": (
            "sci tells a coding agent what the repository already contains before it writes a "
            "second copy, and what a change will cost before it is merged. It runs on the "
            "machine: one Rust binary, no code sent anywhere. Depth 0 is deterministic; depth 1 "
            "and 2 add small learned models installed with `sci models install`."
        ),
        "author": {"name": "spreadzenox", "url": "https://github.com/spreadzenox"},
        "repository": {"type": "git", "url": REPOSITORY},
        "homepage": "https://codequal.jpesquet.tech",
        "documentation": f"{REPOSITORY}/blob/main/docs/MCP-QUICKSTART.md",
        "support": f"{REPOSITORY}/issues",
        "license": "MIT OR Apache-2.0",
        "keywords": ["code-quality", "duplicates", "performance", "static-analysis", "python"],
        "server": {
            "type": "binary",
            "entry_point": f"server/{binary}",
            "mcp_config": {
                "command": "${__dirname}/server/" + binary,
                "args": ["--repo-root", "${user_config.repository}", "mcp", "serve"],
                "env": {},
            },
        },
        "tools": [{"name": name, "description": text} for name, text in TOOLS.items()],
        "user_config": {
            "repository": {
                "type": "directory",
                "title": "Repository",
                "description": "The Git repository sci analyses.",
                "required": True,
            }
        },
        "compatibility": {"platforms": [system]},
    }
    check(document, "mcpb-manifest-0.3.schema.json")
    return document


def bundle(target: str, binary: pathlib.Path, out: pathlib.Path) -> pathlib.Path:
    document = manifest(target)
    out.mkdir(parents=True, exist_ok=True)
    path = out / f"sci-{target}.mcpb"
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        # Fixed dates keep the bundle, and so its digest, reproducible.
        def add(name: str, data: bytes, mode: int) -> None:
            info = zipfile.ZipInfo(name, date_time=(2026, 1, 1, 0, 0, 0))
            info.external_attr = mode << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, data)

        add("manifest.json", (json.dumps(document, indent=2) + "\n").encode(), 0o644)
        add(document["server"]["entry_point"], binary.read_bytes(), 0o755)
        for name in ("LICENSE-MIT", "LICENSE-APACHE"):
            add(name, (ROOT / name).read_bytes(), 0o644)
    return path


def registry(bundles: pathlib.Path, out: pathlib.Path) -> None:
    release = version()
    packages = [
        {
            "registryType": "mcpb",
            "identifier": f"{REPOSITORY}/releases/download/v{release}/{path.name}",
            "version": release,
            "fileSha256": hashlib.sha256(path.read_bytes()).hexdigest(),
            "transport": {"type": "stdio"},
        }
        for path in sorted(bundles.glob("sci-*.mcpb"))
    ]
    if not packages:
        raise SystemExit(f"no sci-*.mcpb in {bundles}")
    document = {
        "$schema": "https://static.modelcontextprotocol.io/schemas/2025-12-11/server.schema.json",
        "name": f"io.github.spreadzenox/{NAME}",
        "title": "sci: code quality checks for coding agents",
        "description": SUMMARY,
        "version": release,
        "repository": {"url": REPOSITORY, "source": "github"},
        "websiteUrl": "https://codequal.jpesquet.tech",
        "packages": packages,
    }
    check(document, "mcp-server-2025-12-11.schema.json")
    out.write_text(json.dumps(document, indent=2) + "\n")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    one = commands.add_parser("bundle")
    one.add_argument("--target", required=True)
    one.add_argument("--binary", required=True, type=pathlib.Path)
    one.add_argument("--out", required=True, type=pathlib.Path)
    entry = commands.add_parser("registry")
    entry.add_argument("--bundles", required=True, type=pathlib.Path)
    entry.add_argument("--out", required=True, type=pathlib.Path)
    args = parser.parse_args()
    if args.command == "bundle":
        print(bundle(args.target, args.binary, args.out))
    else:
        registry(args.bundles, args.out)


if __name__ == "__main__":
    main()
