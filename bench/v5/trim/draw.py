#!/usr/bin/env python3
"""Repositories written by agents whose own tests pass, without network once installed.

    draw.py list <pool.jsonl>... > drawn.json     in the order of a lot, by language
    REPAIR_ENV=<empty folder> draw.py try <drawn.json> <out> <part> <parts>   which of them pass
    draw.py fresh <pool.jsonl> [<salt> <list left out>...] > list.txt     the first 24 of a lot made of their names, 3 a language at most
    draw.py recipes <list.txt> > agents.json
    draw.py keep <drawn.json> <out>... > agents.json     the first of each language that do

Nothing of sci is run here, and what it says plays no part in the choice.
"""
import json, os, pathlib, random, re, subprocess, sys

HERE = pathlib.Path(__file__).parent
WANTED = {"Python": 7, "node": 7, "Rust": 4, "Go": 3}
CARGO = "export CARGO_HOME=/deps/rust CARGO_NET_OFFLINE=true CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0; "
RECIPE = {
    "Python": {
        "lang": "python", "image": "sci-repair-python", "mounts": ["deps/py:/deps/py"], "mem": "6g",
        "fetch": "pip install -q uv; P='uv pip install -q --system --target /deps/py'; $P pytest pytest-asyncio pytest-timeout pytest-mock pytest-cov hypothesis httpx anyio; "
                 "for r in $(find . -maxdepth 2 -name 'requirements*.txt'); do $P -r $r || true; done; "
                 "for e in dev,test dev test tests ''; do [ -f pyproject.toml ] || [ -f setup.py ] || break; $P \".${e:+[$e]}\" && break; done; "
                 "python - <<'Q'\nimport tomllib,subprocess,pathlib\np=pathlib.Path('pyproject.toml')\nd=tomllib.loads(p.read_text()) if p.exists() else {}\nfor g in (d.get('dependency-groups') or {}).values():\n    g=[x for x in g if isinstance(x,str)]\n    if g: subprocess.run(['uv','pip','install','-q','--system','--target','/deps/py',*g])\nQ\n"
                 # The copy of the project itself is not what is tested.
                 "for d in *.py */ src/*; do n=$(basename $d); [ -e /deps/py/$n ] && rm -rf /deps/py/$n; done; true",
        "test": "export PYTHONPATH=.:src:/deps/py PATH=$PATH:/deps/py/bin; python -m pytest -q -p no:cacheprovider --timeout 120",
    },
    "node": {
        "lang": "ts", "image": "node:22-bookworm", "mem": "6g",
        "fetch": "export PUPPETEER_SKIP_DOWNLOAD=1 PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1; if [ -f pnpm-lock.yaml ]; then npm i -g pnpm@10 && pnpm install --frozen-lockfile; elif [ -f yarn.lock ]; then corepack enable && yarn install; elif [ -f bun.lock ] || [ -f bun.lockb ]; then npm i -g bun && bun install && npm i --no-audit --no-fund --prefix node_modules/.tool bun; else npm install --no-audit --no-fund --legacy-peer-deps; fi",
        "test": "export PATH=$PATH:$PWD/node_modules/.tool/node_modules/.bin; npm test",
    },
    "Rust": {"lang": "rust", "image": "sci-repair-rust-desk", "mounts": ["rust:/deps/rust"], "mem": "10g", "fetch": "export CARGO_HOME=/deps/rust; cargo fetch", "test": CARGO + "cargo test --offline --workspace --no-fail-fast"},
    "Go": {"lang": "go", "image": "golang:1.26-bookworm", "mounts": ["go:/deps"], "mem": "6g", "fetch": "export GOMODCACHE=/deps/go/mod GOFLAGS=-modcacherw; go mod download", "test": "go test ./..."},
    "C#": {"lang": "csharp", "image": "mcr.microsoft.com/dotnet/sdk:10.0", "mounts": ["nuget:/deps/nuget"], "mem": "8g", "fetch": "export NUGET_PACKAGES=/deps/nuget DOTNET_NOLOGO=1; dotnet restore", "test": "export NUGET_PACKAGES=/deps/nuget DOTNET_NOLOGO=1 DOTNET_ROLL_FORWARD=Major; dotnet test --no-restore --verbosity normal"},
    "Ruby": {"lang": "ruby", "image": "ruby:3.4", "mounts": ["ruby:/deps/ruby"], "mem": "4g", "fetch": "export BUNDLE_PATH=/deps/ruby/gems; bundle install -j4", "test": "export BUNDLE_PATH=/deps/ruby/gems; if [ -d spec ]; then bundle exec rspec; else bundle exec rake test; fi"},
}
BUILT = {"image": "sci-repair-c", "mem": "8g", "prep": "cmake -S . -B /b -G Ninja -DCMAKE_BUILD_TYPE=Debug > /res/prep.log 2>&1", "test": "cmake --build /b -j2 && ctest --test-dir /b --timeout 240 -j2"}
RECIPE |= {"C": BUILT | {"lang": "c"}, "C++": BUILT | {"lang": "cpp"}}
KIND = {"TypeScript": "node", "JavaScript": "node"}
# Without them there is nothing to try.
NEEDS = {"Python": ("test",), "node": ("package.json", "test"), "Rust": ("Cargo.toml",), "Go": ("go.mod", "_test.go")}


def draw(pools):
    seen, rows = set(), []
    for pool in pools:
        for line in open(pool):
            r = json.loads(line)
            if r["repo"] not in seen and r["signed"] >= 0.5 and r["commits"] >= 100 and 300 <= r["kb"] <= 40000:
                seen.add(r["repo"])
                rows.append({"repo": r["repo"], "commit": r["commit"], "kind": KIND.get(r["lang"], r["lang"])})
    random.Random(11).shuffle(rows)
    return {k: [r for r in rows if r["kind"] == k][:60] for k in WANTED}


def fresh(pool, salt="unused", left_out=(), most=3, wanted=24):
    """The first of a lot that depends on nothing but their names. Read before any copy is made.

    `left_out`: files that name repositories already seen, as owner/repo or owner__repo."""
    import hashlib
    seen = {w.replace("__", "/", 1).lower() for f in left_out for w in re.findall(r"[\w.-]+(?:/|__)[\w.-]+", pathlib.Path(f).read_text())}
    rows, taken = [r for r in map(json.loads, open(pool)) if r["repo"].lower() not in seen], {}
    out = []
    for r in sorted(rows, key=lambda r: hashlib.sha256(f"{salt}:{r['repo']}".encode()).hexdigest()):
        if len(out) < wanted and taken.get(r["lang"], 0) < most:
            taken[r["lang"]] = taken.get(r["lang"], 0) + 1
            out.append(r)
    return out


def one(repo, commit, kind):
    import measure
    at = measure.ENV / "work" / repo.replace("/", "__")
    at.mkdir(parents=True)
    run = lambda *c, **m: subprocess.run([str(x) for x in c], **m)
    run("git", "-C", at, "init", "-q")
    if run("git", "-C", at, "fetch", "-q", "--depth", "1", f"https://github.com/{repo}", commit).returncode or run("git", "-C", at, "checkout", "-q", "FETCH_HEAD").returncode:
        return "no copy"
    names = run("git", "-C", at, "ls-files", capture_output=True, text=True).stdout
    if not all(n in names for n in NEEDS[kind]) or kind != "Python" and not (at / NEEDS[kind][0]).exists():
        return "no tests at its root"
    if kind == "node" and "test" not in json.loads((at / "package.json").read_text()).get("scripts", {}):
        return "no command of tests"
    run("rm", "-rf", at / ".git")
    return measure.first(repo.replace("/", "__"), RECIPE[kind], at)


if __name__ == "__main__":
    if sys.argv[1] == "list":
        print(json.dumps(draw(sys.argv[2:]), indent=0))
    elif sys.argv[1] == "fresh":
        for r in fresh(sys.argv[2], *sys.argv[3:4], left_out=sys.argv[4:]):
            print(r["repo"].replace("/", "__"), r["repo"], r["commit"], r["lang"].replace(" ", ""))
    elif sys.argv[1] == "recipes":
        rows = [line.split() for line in open(sys.argv[2])]
        print(json.dumps({name: RECIPE[KIND.get(lang, lang)] | {"commit": commit} for name, _, commit, lang in rows if KIND.get(lang, lang) in RECIPE}, indent=1))
    elif sys.argv[1] == "keep":
        drawn, passed = json.load(open(sys.argv[2])), {}
        for d in sys.argv[3:]:
            passed |= json.loads((pathlib.Path(d) / "tried.json").read_text())
        out = {}
        for kind, rows in drawn.items():
            good = [r for r in rows if passed.get(r["repo"]) == "passes"][:WANTED[kind]]
            out |= {r["repo"].replace("/", "__"): RECIPE[kind] | {"commit": r["commit"]} for r in good}
        print(json.dumps(out, indent=1))
    else:
        import measure
        drawn, out, part, parts = json.load(open(sys.argv[2])), pathlib.Path(sys.argv[3]), int(sys.argv[4]), int(sys.argv[5])
        tried, counts = {}, dict.fromkeys(WANTED, 0)
        for n in range(60):
            for kind, rows in drawn.items():
                # Each part takes its share of the lot, a little more than what is wanted of it.
                if n >= len(rows) or n % parts != part or counts[kind] * parts >= WANTED[kind] + parts:
                    continue
                r = rows[n]
                try:
                    said = one(r["repo"], r["commit"], kind)
                except Exception as why:
                    said = f"{type(why).__name__}: {str(why)[-200:]}"
                counts[kind] += said == "passes"
                tried[r["repo"]] = said
                print(kind, n, r["repo"], said, flush=True)
                (out / "tried.json").write_text(json.dumps(tried, indent=1))
                measure.clear()
