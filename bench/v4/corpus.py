#!/usr/bin/env python3
"""Pick and fetch the v4 corpus: 20 repositories per language, half to build on, half sealed.

    corpus.py pick  > corpus.json     draw the list (GitHub search, fixed seed)
    corpus.py fetch <cache dir> [dev] download the pinned commits of corpus.json, or half of them

The builders work on `dev/`. Only the judge reads `sealed/`.
"""
import io
import json
import random
import subprocess
import sys
import tarfile
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

LANGUAGES = {
    "python": "Python",
    "typescript": "TypeScript",
    "javascript": "JavaScript",
    "go": "Go",
    "rust": "Rust",
    "c": "C",
    "cpp": "C++",
    "csharp": "C#",
    "ruby": "Ruby",
    "php": "PHP",
}
LICENSES = ("mit", "apache-2.0", "bsd-3-clause")
PER_LANGUAGE = 20
HERE = Path(__file__).parent


def gh(*args):
    return json.loads(subprocess.run(["gh", *args], check=True, capture_output=True).stdout)


def pick():
    out = {}
    for lang, label in LANGUAGES.items():
        rng = random.Random(f"sci-v4-{lang}")
        found = {}
        for license_ in LICENSES:
            query = f"language:{label} stars:300..30000 license:{license_} size:300..40000 archived:false pushed:>2025-06-01"
            for page in (1, 2):
                rows = gh(
                    "api", "-X", "GET", "search/repositories", "-f", f"q={query}",
                    "-f", "sort=stars", "-F", "per_page=100", "-F", f"page={page}",
                )["items"]
                found.update({r["full_name"]: r for r in rows})
        names = sorted(found)
        rng.shuffle(names)
        kept = []
        for name in names:
            langs = gh("api", f"repos/{name}/languages")
            total, own = sum(langs.values()), langs.get(label, 0)
            if not (200_000 <= own <= 6_000_000 and own >= 0.6 * total):
                continue
            row = found[name]
            sha = gh("api", f"repos/{name}/commits/{row['default_branch']}")["sha"]
            kept.append(
                dict(repo=name, commit=sha, license=row["license"]["spdx_id"], bytes=own,
                     split="dev" if len(kept) % 2 == 0 else "sealed")
            )
            if len(kept) == PER_LANGUAGE:
                break
        out[lang] = kept
        print(lang, len(kept), file=sys.stderr, flush=True)
    json.dump(out, sys.stdout, indent=1)


def fetch_one(cache, lang, row):
    target = cache / row["split"] / lang / row["repo"].replace("/", "__")
    if target.exists():
        return 0
    url = f"https://codeload.github.com/{row['repo']}/tar.gz/{row['commit']}"
    raw = urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "generic"}), timeout=120).read()
    tmp = target.with_suffix(".part")
    size = 0
    with tarfile.open(fileobj=io.BytesIO(raw)) as tar:
        for member in tar:
            rel = Path(*Path(member.name).parts[1:])
            if not member.isfile() or member.size > 1_000_000 or ".." in rel.parts or not rel.name:
                continue
            data = tar.extractfile(member).read()
            if b"\0" in data[:4096]:
                continue
            path = tmp / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
            size += len(data)
    tmp.rename(target)
    return size


def fetch(cache, half=None):
    corpus = json.loads((HERE / "corpus.json").read_text())
    jobs = [(cache, lang, row) for lang, rows in corpus.items() for row in rows if half in (None, row["split"])]
    with ThreadPoolExecutor(8) as pool:
        futures = [(job, pool.submit(fetch_one, *job)) for job in jobs]
        total = 0
        for (_, lang, row), future in futures:
            try:
                total += future.result()
            except Exception as error:  # a repository that vanished is reported, not hidden
                print("FAILED", lang, row["repo"], error)
    print(f"{len(jobs)} repositories, {total / 1e6:.0f} MB new")


if __name__ == "__main__":
    pick() if sys.argv[1] == "pick" else fetch(Path(sys.argv[2]).expanduser(), *sys.argv[3:4])
