#!/usr/bin/env python3
"""Wrap a sci binary as an MCP bundle (.mcpb) and write the registry entry.

    release/package_mcpb.py bundle --target x86_64-unknown-linux-gnu --binary target/release/sci --out dist
    release/package_mcpb.py registry --bundles dist --out server.json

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
ROOT = HERE.parent
REPOSITORY = "https://github.com/spreadzenox/semantic-codequal-mcp"
NAME = "semantic-codequal-mcp"
SUMMARY = "Tells coding agents which functions a project already has, before they write them again."
PLATFORMS = {"linux": "linux", "darwin": "darwin", "windows": "win32"}
TOOLS = {
    "find_existing_implementation": "Find the functions the project already has for a draft or a sentence.",
    "check_diff": "List what a change repeats of the code that exists, with the function to reuse.",
    "find_duplicates": "List what the project holds several times, the most code to remove first.",
    "find_callers": "List who calls a function, a method or a class, and what it calls.",
    "audit": "List what is repeated or unused and worth cleaning, ten things at most.",
    "find_slow_code": "List every function that may be slow, one line each, for the agent to open and sort.",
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
        "display_name": "sci: what this project already has",
        "version": version(),
        "description": SUMMARY,
        "long_description": (
            "sci reads a project in thirteen languages and tells the agent what already exists: for a "
            "request, for a draft, for a change. One Rust binary that runs on this machine; no code "
            "is sent anywhere, no model to download."
        ),
        "author": {"name": "spreadzenox", "url": "https://github.com/spreadzenox"},
        "repository": {"type": "git", "url": REPOSITORY},
        "homepage": "https://codequal.jpesquet.tech",
        "documentation": f"{REPOSITORY}/blob/main/README.md",
        "support": f"{REPOSITORY}/issues",
        "license": "MIT OR Apache-2.0",
        "keywords": ["code-quality", "duplicates", "performance", "code-search", "static-analysis"],
        "server": {
            "type": "binary",
            "entry_point": f"server/{binary}",
            "mcp_config": {
                "command": "${__dirname}/server/" + binary,
                "args": ["--repo", "${user_config.repository}", "mcp"],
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
        for name in ("LICENSE-MIT", "LICENSE-APACHE", "THIRD-PARTY.md"):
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
        "title": "sci: what this project already has",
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
