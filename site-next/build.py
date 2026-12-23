#!/usr/bin/env python3
"""Build the next version of the site into `site-next/dist`.

    python3 site-next/build.py            # build
    python3 site-next/build.py --check    # build and fail on a figure nobody uses
    python3 site-next/build.py --documents DIR   # write the Markdown documents under DIR

Every figure shown on a page is written `{n:key}` in `pages.py` and comes from
`numbers.json`, where each key carries its French and English form and the report
it was read from. A page that names an unknown key does not build. The engine
explorer of the current site is copied as the "Moteur" page.

The same figures fill the Markdown documents: `site-next/docs/*.md` are the sources of
`README.md`, `README.fr.md`, `docs/DEPTH.md`, `docs/DEPTH.fr.md`, `docs/RESULTS.md` and
of the launch drafts under `launch/`. Edit the source, then build.
"""

from __future__ import annotations

import html
import json
import pathlib
import re
import shutil
import sys

HERE = pathlib.Path(__file__).resolve().parent
LIVE = HERE.parent / "site"
DIST = HERE / "dist"
MARK = (
    '<svg viewBox="0 0 36 36" width="36" height="36" fill="currentColor" aria-hidden="true">'
    '<path d="M1 22l17 9 17-9v5l-17 9L1 27zM1 14l17 9 17-9v5l-17 9L1 19zM1 10l17-9 17 9-17 9z"/></svg>'
)
# Page key -> path per language. The explorer exists in French only.
ROUTES = {
    "home": {"fr": "/", "en": "/en/"},
    "results": {"fr": "/resultats/", "en": "/en/results/"},
    "depth": {"fr": "/profondeur/", "en": "/en/depth/"},
    "install": {"fr": "/installation/", "en": "/en/install/"},
    "engine": {"fr": "/moteur/", "en": "/moteur/"},
}
NAV = {
    "fr": [("results", "Résultats"), ("depth", "Profondeur"), ("engine", "Moteur"), ("install", "Installation")],
    "en": [("results", "Results"), ("depth", "Depth"), ("engine", "Engine (in French)"), ("install", "Install")],
}
FOOT = {"fr": "MIT ou Apache-2.0", "en": "MIT or Apache-2.0"}
OTHER = {"fr": ("en", "English"), "en": ("fr", "Français")}
ROOT = HERE.parent
# Markdown source in `site-next/docs` -> (document, language of its figures).
DOCUMENTS = {
    "README.md": (ROOT / "README.md", "en"),
    "README.fr.md": (ROOT / "README.fr.md", "fr"),
    "DEPTH.md": (ROOT / "docs" / "DEPTH.md", "en"),
    "DEPTH.fr.md": (ROOT / "docs" / "DEPTH.fr.md", "fr"),
    "RESULTS.md": (ROOT / "docs" / "RESULTS.md", "en"),
    "POST.md": (ROOT / "launch" / "post.md", "en"),
    "POST.fr.md": (ROOT / "launch" / "post.fr.md", "fr"),
    "LAUNCH.md": (ROOT / "launch" / "posts.md", "en"),
    "LAUNCH.fr.md": (ROOT / "launch" / "posts.fr.md", "fr"),
}


class Numbers:
    def __init__(self, path: pathlib.Path) -> None:
        self.data = json.loads(path.read_text())
        self.used: set[str] = set()

    def fill(self, text: str, lang: str, page: str, escape: bool = True) -> str:
        def one(match: re.Match[str]) -> str:
            key = match.group(1)
            if key not in self.data:
                raise SystemExit(f"{page} [{lang}]: no figure named {key!r} in numbers.json")
            self.used.add(key)
            value = str(self.data[key][lang])
            return html.escape(value) if escape else value

        return re.sub(r"\{n:([a-z0-9_.]+)\}", one, text)


def layout(lang: str, key: str, page: dict, body: str, version: str) -> str:
    other, label = OTHER[lang]
    links = "".join(
        f'<a href="{ROUTES[name][lang]}"{" aria-current=page" if name == key else ""}>{text}</a>' for name, text in NAV[lang]
    )
    alternate = (
        ""
        if key == "engine"
        else (
            f'<link rel="alternate" hreflang="{other}" href="{ROUTES[key][other]}">'
            f'<link rel="alternate" hreflang="{lang}" href="{ROUTES[key][lang]}">'
        )
    )
    return (
        f'<!doctype html>\n<html lang="{lang}">\n<head>\n<meta charset="utf-8">\n'
        '<meta name="viewport" content="width=device-width,initial-scale=1">\n'
        f'<link rel="icon" href="/mark.svg">\n<title>{html.escape(page["title"])}</title>\n'
        f'<meta name="description" content="{html.escape(page["description"])}">\n{alternate}\n'
        '<link rel="stylesheet" href="/styles.css"><link rel="stylesheet" href="/next.css">\n</head>\n'
        f'<body id="top">\n<header><div class="wrap bar">\n'
        f'<a class="brand" href="{ROUTES["home"][lang]}" aria-label="sci">{MARK}sci <small>v{version}</small></a>\n'
        f"<nav>{links}</nav>\n"
        f'<a class="outline" href="{ROUTES[key][other]}" lang="{other}">{label}</a>\n'
        f'</div></header>\n<main class="wrap">\n{body}\n</main>\n'
        f'<footer><div class="wrap bar"><span>semantic-codequal-mcp · v{version}</span>'
        f'<span>{FOOT[lang]}</span><a href="#top">↑</a></div></footer>\n</body></html>\n'
    )


def engine(version: str) -> None:
    """The explorer of the current site, under the new header links."""
    target = DIST / "moteur"
    target.mkdir(parents=True)
    page = (LIVE / "index.html").read_text()
    for name in ("styles.css", "app.js", "data.js", "mark.svg"):
        page = page.replace(f'"/{name}"', f'"/moteur/{name}"' if name.endswith(".js") else f'"/{name}"')
    page = page.replace('<a class="brand" href="#haut"', '<a class="brand" href="/"')
    page = page.replace("</nav>", '<a href="/">Accueil</a><a href="/resultats/">Résultats v' + version + "</a></nav>", 1)
    (target / "index.html").write_text(page)
    for name in ("app.js", "data.js"):
        shutil.copy(LIVE / name, target / name)


def documents(numbers: Numbers, root: pathlib.Path) -> int:
    """Fill the figures of the Markdown documents under `root`. Returns how many were written."""
    written = 0
    for name, (target, lang) in DOCUMENTS.items():
        source = HERE / "docs" / name
        if not source.exists():
            # The launch drafts are not part of the published repository.
            continue
        written += 1
        text = numbers.fill(source.read_text(), lang, f"docs/{name}", escape=False)
        if "§§" in text:
            raise SystemExit(f"docs/{name}: a section is still to write (§§)")
        target = root / target.relative_to(ROOT)
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)
    return written


def main() -> None:
    sys.path.insert(0, str(HERE))
    import pages

    numbers = Numbers(HERE / "numbers.json")
    version = numbers.data["version"]["en"]
    if not LIVE.exists():
        # The pages reuse the style sheet and the engine page of the site that is online, which the
        # repository does not hold: without them, only the Markdown documents are written.
        root = pathlib.Path(sys.argv[sys.argv.index("--documents") + 1]) if "--documents" in sys.argv else ROOT
        print(f"no {LIVE.name}/ directory: wrote {documents(numbers, root)} documents and no page")
        return
    if DIST.exists():
        shutil.rmtree(DIST)
    DIST.mkdir()
    shutil.copy(LIVE / "styles.css", DIST / "styles.css")
    shutil.copy(LIVE / "mark.svg", DIST / "mark.svg")
    shutil.copy(HERE / "next.css", DIST / "next.css")
    # `--before-release`: the release files are not online yet. The Install pages say so and the
    # installer they name stops with that message instead of failing on a download.
    waiting = "--before-release" in sys.argv
    if waiting:
        (DIST / "install.sh").write_text(
            "#!/bin/sh\n"
            f"# sci {version} is not published yet: this script will install it once the release files are online.\n"
            f'echo "sci {version} is not published yet: nothing was installed." >&2\n'
            "exit 1\n"
        )
    else:
        # The one-line installer the Install page names.
        shutil.copy(HERE.parent / "install.sh", DIST / "install.sh")
    for key, page in pages.PAGES.items():
        for lang in ("fr", "en"):
            note = pages.BEFORE_RELEASE[lang] if waiting else pages.AFTER_RELEASE[lang]
            source = page[lang]["body"].replace("{release:note}", note)
            body = numbers.fill(source, lang, key)
            for name, routes in ROUTES.items():
                body = body.replace(f"{{to:{name}}}", routes[lang])
            target = DIST / ROUTES[key][lang].strip("/") / "index.html"
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(layout(lang, key, page[lang], body, version))
    engine(version)
    # `--documents DIR` writes the Markdown documents under DIR instead of the repository.
    root = pathlib.Path(sys.argv[sys.argv.index("--documents") + 1]) if "--documents" in sys.argv else ROOT
    written = documents(numbers, root)
    unused = sorted(set(numbers.data) - numbers.used - {"version"})
    pages_built = sum(1 for _ in DIST.rglob("*.html"))
    print(f"built {pages_built} pages and {written} documents, {len(numbers.used)} figures used")
    if unused:
        print("figures nobody uses:", ", ".join(unused))
        if "--check" in sys.argv:
            raise SystemExit(1)


if __name__ == "__main__":
    main()
