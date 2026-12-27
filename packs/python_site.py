"""Packages from PyPI, unpacked to be read and never run.

    python3 packs/python_site.py OUT REQUIREMENT...

For each `name` or `name==version`, takes the smallest wheel of the release (the Python files are
the same for every platform), checks its SHA-256 and writes its `.pyi` and `.py` files, its
metadata and its licences below OUT/<name>-<version>. Nothing is installed, built or imported.
Each package keeps its own licence: this fetches them for one user, it is not for redistribution.
"""

import hashlib
import io
import json
import pathlib
import re
import sys
import urllib.request
import zipfile

LIMIT = 200_000_000


def get(url, limit):
    request = urllib.request.Request(url, headers={"User-Agent": "python-urllib"})
    with urllib.request.urlopen(request, timeout=120) as answer:
        data = answer.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"{url}: larger than {limit} bytes")
    return data


def fetch(requirement, out):
    name, _, version = requirement.partition("==")
    release = f"{name}/{version}" if version else name
    about = json.loads(get(f"https://pypi.org/pypi/{release}/json", 50_000_000))
    wheels = [f for f in about["urls"] if f["packagetype"] == "bdist_wheel"]
    if not wheels:
        return f"{requirement}: no wheel"
    wheel = min(wheels, key=lambda f: f["size"])
    if wheel["size"] > LIMIT:
        return f"{requirement}: {wheel['size'] / 1e6:.0f} MB, left out"
    data = get(wheel["url"], LIMIT)
    if hashlib.sha256(data).hexdigest() != wheel["digests"]["sha256"]:
        raise ValueError(f"{wheel['filename']}: wrong digest")
    info = about["info"]
    root = (out / f"{info['name'].lower()}-{info['version']}").resolve()
    lines = 0
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        for entry in archive.infolist():
            path = entry.filename
            about_it = ".dist-info/" in path and re.search(r"METADATA|top_level|LICEN[SC]E|COPYING|NOTICE", path)
            if entry.is_dir() or not (path.endswith((".py", ".pyi")) or about_it):
                continue
            target = (root / path).resolve()
            if not target.is_relative_to(root) or entry.file_size > 20_000_000:
                continue
            text = archive.read(entry)
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(text)
            lines += 0 if about_it else text.count(b"\n")
    licence = info.get("license_expression") or (info.get("license") or "?").splitlines()[0][:60]
    return f"{info['name']} {info['version']}: {licence}, {lines} lines, {wheel['url']}"


def main():
    out = pathlib.Path(sys.argv[1]).expanduser()
    for requirement in sys.argv[2:]:
        print(fetch(requirement, out), flush=True)


if __name__ == "__main__":
    main()
