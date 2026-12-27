#!/usr/bin/env python3
"""Candidates of the fifth series, drawn by lot: nothing of sci is run here.

    choose.py <out.json> <file of names already used, owner/name per line>...

Per language: what GitHub finds (LICENCES, stars, still alive), shuffled with a
fixed seed, then kept when the tree of its files fits the rule of README.md.
"""
import json, os, pathlib, random, re, subprocess, sys, time

HERE = pathlib.Path(__file__).parent
LICENCES = ("mit", "apache-2.0", "bsd-3-clause")
# Name on GitHub, files of the language, files of tests.
LANGS = {
    "python": ("Python", r"\.py$", r"(^|/)(test_[^/]*|[^/]*_test)\.py$"),
    "ts": ("TypeScript", r"\.(ts|tsx|mts|cts)$", r"\.(test|spec)\.[mc]?[jt]sx?$|(^|/)(tests?|__tests__)/.*\.[mc]?[jt]sx?$"),
    "js": ("JavaScript", r"\.(js|jsx|mjs|cjs)$", r"\.(test|spec)\.[mc]?jsx?$|(^|/)(tests?|__tests__)/.*\.[mc]?jsx?$"),
    "go": ("Go", r"\.go$", r"_test\.go$"),
    "rust": ("Rust", r"\.rs$", r"(^|/)tests?(/.*)?\.rs$|(^|/)tests/.*\.rs$"),
    "c": ("C", r"\.[ch]$", r"(^|/)(tests?|unit|unittests?|t)/.*\.(c|cc|cpp|py|sh)$|(^|/)test[^/]*\.c$"),
    "cpp": ("C++", r"\.(cc|cpp|cxx|h|hpp|hxx|inl|ipp)$", r"(^|/)(tests?|unit|unittests?)/.*\.(cc|cpp|cxx)$|[_-]?(test|tests|unittest)\.(cc|cpp|cxx)$"),
    "csharp": ("C#", r"\.cs$", r"Tests?\.cs$|(^|/)[^/]*Tests?/.*\.cs$"),
    "ruby": ("Ruby", r"\.rb$", r"_(spec|test)\.rb$|(^|/)test_[^/]*\.rb$"),
    "php": ("PHP", r"\.php$", r"Test\.php$|\.phpt$|(^|/)tests/.*\.php$"),
}
# Not the project's own code, or not written by hand.
APART = re.compile(r"(^|/)(vendor|third[_-]?party|3rdparty|external|extern|deps|node_modules|dist|build|generated)/|\.min\.js$|\.pb\.|\.generated\.|\.g\.cs$|\.d\.ts$", re.I)
LEAST_TESTS, BYTES, KEPT = 8, (160_000, 3_200_000), 40  # About 5,000 to 100,000 lines of 32 bytes.


def api(path):
    for wait in (5, 30, 60, 0):
        got = subprocess.run(["gh", "api", path], capture_output=True, text=True)
        if got.returncode == 0:
            return json.loads(got.stdout)
        if "404" in got.stderr or "409" in got.stderr:
            return None
        time.sleep(wait)
    raise SystemExit(got.stderr)


def main(out, *used):
    used = {n.strip().lower() for f in used for n in open(f) if "/" in n}
    owners = {n.split("/")[0] for n in used}
    known = {}
    for lang, (name, code, tests) in LANGS.items():
        if lang not in os.environ.get("ONLY", " ".join(LANGS)).split():
            continue
        found = {}
        for licence in LICENCES:
            for page in range(1, 11):
                q = f"language:{name.replace('+', '%2B').replace('#', '%23')}+license:{licence}+stars:500..30000+archived:false+pushed:>2026-06-01"
                items = api(f"search/repositories?q={q}&sort=stars&per_page=100&page={page}")["items"]
                found.update({i["full_name"]: i for i in items})
                time.sleep(2.1)
                if len(items) < 100:
                    break
        order = sorted(found)
        random.Random(5).shuffle(order)
        kept, left = [], {"owner already used": 0, "size": 0, "few tests": 0}
        for repo in order:
            i = found[repo]
            if repo.split("/")[0].lower() in owners:
                left["owner already used"] += 1
                continue
            head = api(f"repos/{repo}/commits/{i['default_branch']}")
            tree = head and api(f"repos/{repo}/git/trees/{head['sha']}?recursive=1")
            if not tree:
                continue
            files = [(t["path"], t.get("size", 0)) for t in tree["tree"] if t["type"] == "blob" and not APART.search(t["path"])]
            size = sum(s for p, s in files if re.search(code, p))
            several = sum(bool(re.search(tests, p)) for p, _ in files)
            if not BYTES[0] <= size <= BYTES[1]:
                left["size"] += 1
            elif several < LEAST_TESTS:
                left["few tests"] += 1
            else:
                kept.append({"repo": repo, "commit": head["sha"], "stars": i["stargazers_count"], "licence": i["license"]["spdx_id"], "bytes": size, "tests": several,
                             "about": i["description"], "top": sorted(p for p, _ in files if "/" not in p)})
                if len(kept) == KEPT:
                    break
        known[lang] = {"found": len(order), "left": left, "kept": kept}
        print(lang, len(order), left, len(kept), flush=True)
        pathlib.Path(out).write_text(json.dumps(known, indent=1))


if __name__ == "__main__":
    main(*sys.argv[1:])
