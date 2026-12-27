"""Draw the fresh repositories: one per language, seen by none of sci's models.

The pair model learned from the `dev` repositories and the word table from repositories of
300 stars and more. These come from 150 to 299 stars, a range no query of ours ever used,
with a fixed seed: nobody chose them.

    python pick.py > fresh.json
"""

import json
import random
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from corpus import LANGUAGES, LICENSES, gh  # noqa: E402

known = {row["repo"].lower() for rows in json.loads((HERE.parent / "corpus.json").read_text()).values() for row in rows}
seen = {name.lower() for name in Path(sys.argv[1]).read_text().split()} if len(sys.argv) > 1 else set()
out = {}
for lang, label in LANGUAGES.items():
    found = {}
    for license_ in LICENSES:
        query = f"language:{label} stars:150..299 license:{license_} size:300..20000 archived:false pushed:>2026-01-01"
        rows = gh("api", "-X", "GET", "search/repositories", "-f", f"q={query}", "-F", "per_page=100")["items"]
        found.update({row["full_name"]: row for row in rows})
    names = sorted(found)
    random.Random(f"rivals-{lang}").shuffle(names)
    for name in names:
        if name.lower() in known or name.split("/")[1].lower() in seen:
            continue
        langs = gh("api", f"repos/{name}/languages")
        own = langs.get(label, 0)
        if not (200_000 <= own <= 1_500_000 and own >= 0.6 * sum(langs.values())):
            continue
        row = found[name]
        sha = gh("api", f"repos/{name}/commits/{row['default_branch']}")["sha"]
        out[lang] = dict(repo=name, commit=sha, license=row["license"]["spdx_id"], bytes=own)
        print(lang, name, own, file=sys.stderr, flush=True)
        break
json.dump(out, sys.stdout, indent=1)
