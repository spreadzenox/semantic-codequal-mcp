#!/usr/bin/env python3
"""THIRD-PARTY.md: what the packs describe, under which licences, with their notices.

    notice.py <stubs dir>

Every builder leaves a SOURCES.tsv (name, version, licence, address of the archive). The archives
are fetched once more for their LICENSE and NOTICE files; nothing in them is run.
"""
import concurrent.futures
import io
import re
import sys
import tarfile
import time
import urllib.request
import zipfile
from pathlib import Path

TITLES = {
    "c": "C and C++", "csharp": "C#", "go": "Go", "java": "Java and Android", "kotlin": "Kotlin", "jvm": "Libraries of Java and Kotlin", "php": "PHP", "php-testing": "PHP: tests", "php-laravel": "PHP: Laravel",
    "python": "Python", "ruby": "Ruby", "rust": "Rust", "swift": "Swift and the frameworks of Apple", "typescript": "TypeScript and JavaScript",
    "standard": "Documentation of the standard libraries",
}
TERMS = re.compile(r"(?i)(licen[cs]e|copying|copyright|notice|unlicense)([-_.](md|txt|rst|mit|apache|bsd|apache-2\.0|[\w-]+))?$")
HEAD = """# Third-party declarations

The binary of `sci` carries the declarations (names, types and signatures, no code) of the standard
libraries and of common packages of the languages it reads, and the first lines of the documentation
of the standard libraries. They were reduced from the releases
below by the scripts of `packs/`, and stay under the licences of their authors. This file is
written by `packs/notice.py`. A release without a licence text of its own is under the text given
here for the others that name the same licence.

## Learned models

The models are ours, under the licence of `sci`; no source code is in them. What they come from:

| Model | From |
|---|---|
| Meaning of words (`crates/sci-meaning`) | starts from [blink-code-16M](https://huggingface.co/minishlab/blink-code-16M) (MIT, Copyright (c) 2024 Thomas van Dongen), taught by [CodeRankEmbed](https://huggingface.co/nomic-ai/CodeRankEmbed) (MIT) on public repositories; sentences and rewritten functions by [granite-4.1-3b](https://huggingface.co/ibm-granite/granite-4.1-3b) (Apache-2.0). Notices: [`crates/sci-meaning/NOTICE`](crates/sci-meaning/NOTICE) |
| Is this pair worth merging, does this function do a part or all of the work (`crates/sci-engine/src/*.model`, `helper.*`) | votes, requests and drafts of open-weight models (DeepSeek, MiniMax, GLM, granite) on the public repositories of `bench/v4/corpus.json`, and what the authors of these repositories call |
| Should this function call the other: both are read (`crates/sci-meaning/src/both.bin`) | starts from [ettin-reranker-17m-v1](https://huggingface.co/cross-encoder/ettin-reranker-17m-v1) (Apache-2.0), itself from [ettin-encoder-17m](https://huggingface.co/jhu-clsp/ettin-encoder-17m) (MIT) and taught by [mxbai-rerank-large-v2](https://huggingface.co/mixedbread-ai/mxbai-rerank-large-v2) (Apache-2.0) on public texts, MS MARCO among them; then taught by a larger one of the same family, on votes and drafts of open-weight models (DeepSeek, MiniMax, GLM, Nemotron, granite) and on copies that later commits merged. Notices: [`crates/sci-meaning/NOTICE`](crates/sci-meaning/NOTICE) |
| Which library function does the work (`crates/sci-libs/src/library.*`) | what authors of public code call, and which functions the answers of [Stack Overflow](https://stackoverflow.com) name (CC BY-SA 4.0). No text of an answer is in the model. 304 other ways to ask for a function were written with Claude; they are searched, not learnt from |
| Which function of a standard library a question asks for (`crates/sci-libs/src/near.bin`, `std/*.near`, `src/asked.*`) | taught by [Qwen3-Embedding-0.6B](https://huggingface.co/Qwen/Qwen3-Embedding-0.6B) (Apache-2.0), itself taught on the questions of [Stack Overflow](https://stackoverflow.com) and the functions their answers name (CC BY-SA, from the copy at [mikex86/stackoverflow-posts](https://huggingface.co/datasets/mikex86/stackoverflow-posts)). No text of a question or of an answer is in the files. Notices: [`crates/sci-libs/NOTICE`](crates/sci-libs/NOTICE) |

No answer of a closed model was used to train.
"""


def fetch(url):
    for left in (2, 1, 0):
        try:
            request = urllib.request.Request(url, headers={"User-Agent": "declaration-pack-builder/1"})
            with urllib.request.urlopen(request, timeout=300) as answer:
                return answer.read()
        except OSError:
            if not left:
                raise
            time.sleep(3)


def inside(data):
    """`(path, read)` of the files of an archive, whatever its kind."""
    if data[:2] == b"PK":
        archive = zipfile.ZipFile(io.BytesIO(data))
        return [(name, lambda name=name: archive.read(name)) for name in archive.namelist()]
    archive = tarfile.open(fileobj=io.BytesIO(data))
    files = [(m.name, lambda m=m: archive.extractfile(m).read()) for m in archive if m.isfile()]
    gem = next((read for name, read in files if name == "data.tar.gz"), None)
    return inside(gem()) if gem else files


def notices(row):
    """The licence files next to the code, the shallowest ones, and what a .nuspec says."""
    *_, name, version, _, url = row
    # One file of a repository, not an archive: its licence is one of those given here.
    if url.endswith("?format=TEXT"):
        return []
    # The licence itself, not an archive.
    if url.startswith("https://raw.githubusercontent.com/"):
        return [fetch(url).decode("utf-8", "replace").strip()]
    try:
        files = inside(fetch(url))
    except (OSError, tarfile.TarError, zipfile.BadZipFile) as error:
        sys.exit(f"{name} {version}: {error}")
    found = [(path, read) for path, read in files if TERMS.fullmatch(path.rsplit("/", 1)[-1])]
    if name == "libc++":
        found = [f for f in found if f[0].endswith("/libcxx/LICENSE.TXT")]
    low = min((path.count("/") for path, _ in found), default=0)
    # A wheel keeps them in `licenses/`, below its metadata.
    low = 9 if url.endswith(".whl") else low
    texts = [read().decode("utf-8", "replace") for path, read in found if path.count("/") <= low]
    for path, read in files:
        if path.endswith(".nuspec") and "/" not in path:
            spec = read().decode("utf-8-sig", "replace")
            said = [re.search(rf"<{tag}>([^<]+)<", spec) for tag in ("copyright", "authors")]
            texts.append("\n".join(s[1].strip() if "opyright" in s[1] else f"Copyright {s[1].strip()}" for s in said[:1] or said[1:] if s))
    return [text.replace("\r\n", "\n").strip() for text in texts]


HOLDER = re.compile(r"(?im)^[ \t>*#/]*((?:portions |all )?(?:copyright\b|©|\(c\) ).*)$")


def main():
    stubs = Path(sys.argv[1])
    tables = [(title, [line.split("\t")[-4:] for line in (stubs / name / "SOURCES.tsv").read_text().splitlines()])
              for name, title in TITLES.items()]
    # .NET 8 next to .NET 10.
    rows = list(dict.fromkeys(tuple(row) for _, table in tables for row in table))
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        told = dict(zip(rows, pool.map(notices, rows)))
    out, bodies = [HEAD], {}
    for title, table in tables:
        out.append(f"\n## {title}\n\n| Name | Version | Licence | Copyright |\n|---|---|---|---|\n")
        for row in dict.fromkeys(map(tuple, table)):
            name, version, licence, url = row
            holders = []
            for text in told[row]:
                head = text if len(text) < 60000 else ""
                own = [h.strip(" *#/>|") for h in HOLDER.findall(head)]
                # The words of the licences themselves speak of copyright too.
                own = [h for h in own if re.search(r"\d{4}|©|copyright \(c\)", h, re.I) and not re.search(r"\[yyyy\]|\{yyyy\}|<year>|YEAR", h)]
                holders += own
                body = "\n".join(line for line in text.split("\n") if line.strip(" *#/>") not in own).strip()
                key = re.sub(r"\W+", " ", body).lower().strip()
                if len(key) > 80:
                    bodies.setdefault(key, (body, []))[1].append(name)
            said = "; ".join(dict.fromkeys(h.replace("|", "/") for h in holders))[:600] or f"the authors of {name}"
            out.append(f"| [{name}]({url}) | {version} | {licence} | {said} |\n")
    out.append("\n## Licences and notices\n")
    for body, names in sorted(bodies.values(), key=lambda b: -len(b[1])):
        out.append(f"\n### {', '.join(dict.fromkeys(names))}\n\n```text\n{body}\n```\n")
    sys.stdout.write("".join(out))


if __name__ == "__main__":
    main()
