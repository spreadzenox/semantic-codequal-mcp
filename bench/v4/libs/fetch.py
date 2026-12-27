#!/usr/bin/env python3
"""Real packages of ten languages, unpacked where their package managers put them. Read, never run.

    fetch.py <out> <repositories>...

Takes the direct dependencies of the repositories first, at the version their lock files name when
there is one, then packages people use most, from the official registries only. Nothing is built or
installed: archives are opened, source files are kept. Writes <out>/report.jsonl.
"""
import concurrent.futures as cf
import io
import json
import pathlib
import re
import subprocess
import sys
import tarfile
import tomllib
import urllib.parse
import urllib.request
import zipfile

OUT = pathlib.Path(sys.argv[1]).resolve()
MOST = {"python": 190, "npm": 280, "go": 190, "rust": 200, "ruby": 170, "php": 150, "csharp": 170}
KEEP = re.compile(r"\.(pyi?|[cm]?[jt]sx?|go|rs|rb|rbs|php|xml|dll|h|hh|hpp|hxx|inc|ipp|tcc|gemspec)$|(^|/)(package\.json|go\.mod|Cargo\.toml|composer\.json|METADATA|RECORD|top_level\.txt|LICEN[SC]E[^/]*|COPYING[^/]*)$")


def get(url, limit=150_000_000):
    request = urllib.request.Request(url, headers={"User-Agent": "library-index-bench/1", "Accept": "*/*"})
    for again in (1, 1, 0):
        try:
            with urllib.request.urlopen(request, timeout=90) as answer:
                data = answer.read(limit + 1)
            if len(data) > limit:
                raise ValueError("too large")
            return data
        except (TimeoutError, ConnectionError, urllib.error.URLError) as e:
            if not again or getattr(e, "code", 500) in (404, 410, 403):
                raise


def unpack(data, to, strip=1, kind="tar"):
    """Writes the text files of an archive below `to`, without its first folders."""
    to.mkdir(parents=True, exist_ok=True)
    root = to.resolve()

    def put(name, size, read):
        name = "/".join(name.split("/")[strip:])
        if not name or size > 12_000_000 or not KEEP.search(name) or re.search(r"(^|/)(tests?|testdata|spec|benches|__tests__|fixtures)/", name):
            return
        path = (root / name).resolve()
        if path.is_relative_to(root) and not path.is_dir():
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(read())

    if kind == "zip":
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            for e in z.infolist():
                if not e.is_dir():
                    put(e.filename, e.file_size, lambda e=e: z.read(e))
    else:
        with tarfile.open(fileobj=io.BytesIO(data)) as t:
            for m in t:
                if m.isfile():
                    put(m.name, m.size, lambda m=m: t.extractfile(m).read())


def text(path):
    try:
        return path.read_text(errors="replace")
    except OSError:
        return ""


# --- one package: (name, version or "") -> (version, licence, names of its own dependencies)
def python(name, version):
    about = json.loads(get(f"https://pypi.org/pypi/{name}/{version + '/' if version else ''}json"))
    info = about["info"]
    files = [f for f in about["urls"] if f["packagetype"] == "bdist_wheel"] or [f for f in about["urls"] if f["packagetype"] == "sdist"]
    f = min(files, key=lambda f: f["size"])
    site = OUT / "python/site-packages"
    if f["packagetype"] == "sdist":
        raise ValueError("no wheel")
    unpack(get(f["url"]), site, 0, "zip")
    needs = [re.match(r"[\w.-]+", r).group() for r in info.get("requires_dist") or [] if "extra ==" not in r]
    return info["version"], info.get("license_expression") or (info.get("license") or "?")[:60], needs


def npm(name, version):
    about = json.loads(get(f"https://registry.npmjs.org/{name.replace('/', '%2f')}/{version or 'latest'}"))
    unpack(get(about["dist"]["tarball"]), OUT / "npm/node_modules" / name)
    typed = "@types/" + name.lstrip("@").replace("/", "__")
    if not name.startswith("@types/") and not about.get("types") and not about.get("typings"):
        try:
            other = json.loads(get(f"https://registry.npmjs.org/{typed.replace('/', '%2f')}/latest"))
            unpack(get(other["dist"]["tarball"]), OUT / "npm/node_modules" / typed)
        except Exception:
            pass
    return about["version"], str(about.get("license"))[:60], list(about.get("dependencies") or {})


def escaped(path):
    return re.sub("[A-Z]", lambda m: "!" + m.group().lower(), path)


def go(name, version):
    if not version:
        version = json.loads(get(f"https://proxy.golang.org/{escaped(name)}/@latest"))["Version"]
    data = get(f"https://proxy.golang.org/{escaped(name)}/@v/{escaped(version)}.zip")
    to = OUT / "go/pkg/mod" / f"{escaped(name)}@{escaped(version)}"
    unpack(data, to, len(f"{name}@{version}".split("/")), "zip")
    return version, "?", [r[0] + "@" + r[1] for r in go_needs(text(to / "go.mod"))]


def go_needs(mod):
    return [m for line in mod.splitlines() if "// indirect" not in line and (m := re.match(r"\s*(?:require\s+)?([\w.-]+\.[\w.-]+/\S+|[\w.-]+\.[a-z]+/\S+)\s+(v\S+)", line)) and (m := m.groups())]


def rust(name, version):
    # The index names every release.
    at = f"{len(name)}/{name}" if len(name) < 3 else f"3/{name[0]}/{name}" if len(name) == 3 else f"{name[:2]}/{name[2:4]}/{name}"
    lines = [json.loads(x) for x in get(f"https://index.crates.io/{at.lower()}").splitlines()]
    fine = [x for x in lines if not x["yanked"] and "-" not in x["vers"]] or lines
    one = next((x for x in lines if x["vers"] == version), None) or max(fine, key=lambda x: [int(n) for n in re.findall(r"\d+", x["vers"])[:3]])
    unpack(get(f"https://static.crates.io/crates/{one['name']}/{one['name']}-{one['vers']}.crate"), OUT / "rust/registry/src/index.crates.io-0" / f"{one['name']}-{one['vers']}")
    return one["vers"], "?", [d.get("package") or d["name"] for d in one["deps"] if d["kind"] == "normal"]


def ruby(name, version):
    about = json.loads(get(f"https://rubygems.org/api/v2/rubygems/{name}/versions/{version}.json" if version else f"https://rubygems.org/api/v1/gems/{name}.json"))
    data = get(f"https://rubygems.org/downloads/{name}-{about['version']}.gem")
    with tarfile.open(fileobj=io.BytesIO(data)) as t:
        inner = t.extractfile("data.tar.gz").read()
    unpack(inner, OUT / "ruby/gems" / f"{name}-{about['version']}", 0)
    return about["version"], str(about.get("licenses")), [d["name"] for d in about["dependencies"]["runtime"]]


def php(name, version):
    name = name.lower()
    every = json.loads(get(f"https://repo.packagist.org/p2/{name}.json"))["packages"][name]
    one = next((v for v in every if v["version"].lstrip("v") == version.lstrip("v")), every[0]) if version else every[0]
    kept = {}
    for v in every:  # each entry only says what changed since the one before
        kept = {k: x for k, x in {**kept, **v}.items() if x != "__unset"}
        if v is one:
            break
    m = re.match(r"https://api\.github\.com/repos/([^/]+/[^/]+)/zipball/(\w+)", kept["dist"]["url"])
    unpack(get(f"https://codeload.github.com/{m[1]}/zip/{m[2]}" if m else kept["dist"]["url"]), OUT / "php/vendor" / name, 1, "zip")
    fact = {"name": name, "version": kept["version"], "autoload": kept.get("autoload", {}), "install-path": f"../{name}"}
    (OUT / "php/facts").mkdir(parents=True, exist_ok=True)
    (OUT / "php/facts" / (name.replace("/", "+") + ".json")).write_text(json.dumps(fact))
    return kept["version"], str(kept.get("license")), [n for n in kept.get("require") or {} if "/" in n]


def csharp(name, version):
    low = name.lower()
    flat = f"https://api.nuget.org/v3-flatcontainer/{low}"
    known = json.loads(get(f"{flat}/index.json"))["versions"]
    if version not in known:
        version = ([v for v in known if "-" not in v] or known)[-1]
    data = get(f"{flat}/{version}/{low}.{version}.nupkg")
    unpack(data, OUT / "csharp/packages" / low / version, 0, "zip")
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        spec = next(z.read(n).decode("utf-8-sig", "replace") for n in z.namelist() if n.endswith(".nuspec"))
    licence = re.search(r"<license[^>]*>([^<]*)", spec)
    return version, licence[1] if licence else "?", re.findall(r'<dependency id="([^"]+)"', spec)


# --- what the repositories ask for
def direct(repo):
    """(ecosystem, name, version) of each direct dependency written in the repository."""
    out = []
    skip = ("node_modules", "vendor", "testdata", "third_party")
    for path in repo.rglob("*"):
        if not path.is_file() or any(p in skip for p in path.parts):
            continue
        n = path.name
        try:
            if n == "package.json":
                d = json.loads(text(path))
                lock = {}
                if (path.parent / "package-lock.json").exists():
                    got = json.loads(text(path.parent / "package-lock.json"))
                    lock = {k[13:]: v.get("version", "") for k, v in got.get("packages", {}).items() if k.startswith("node_modules/")} or {k: v.get("version", "") for k, v in got.get("dependencies", {}).items()}
                for k in ("dependencies", "devDependencies", "peerDependencies"):
                    out += [("npm", x, lock.get(x, "")) for x, v in (d.get(k) or {}).items() if not str(v).startswith(("workspace", "file", "link", "git"))]
            elif n == "go.mod":
                out += [("go", *r) for r in go_needs(text(path))]
            elif n == "Cargo.toml":
                d = tomllib.loads(text(path))
                lock = {}
                for up in (path.parent, *path.parent.parents):
                    if (up / "Cargo.lock").exists():
                        lock = {p["name"]: p["version"] for p in tomllib.loads(text(up / "Cargo.lock")).get("package", [])}
                        break
                tables = [d, d.get("workspace", {}), *d.get("target", {}).values()]
                for t in tables:
                    for k in ("dependencies", "dev-dependencies"):
                        for x, v in (t.get(k) or {}).items():
                            if not (isinstance(v, dict) and ("path" in v or "git" in v)):
                                x = v.get("package", x) if isinstance(v, dict) else x
                                out.append(("rust", x, lock.get(x, "")))
            elif n == "Gemfile" or n.endswith((".gemspec", ".gemfile")):
                lock = dict(re.findall(r"^    ([\w.-]+) \(([\d.]+)\)", text(path.parent / "Gemfile.lock"), re.M))
                out += [("ruby", x, lock.get(x, "")) for x in re.findall(r"""^\s*(?:gem|\w+\.add_(?:\w+_)?dependency)[ (]+['"]([\w.-]+)['"]""", text(path), re.M)]
            elif n == "composer.json":
                d = json.loads(text(path))
                lock = {}
                if (path.parent / "composer.lock").exists():
                    got = json.loads(text(path.parent / "composer.lock"))
                    lock = {p["name"]: p["version"] for k in ("packages", "packages-dev") for p in got.get(k) or []}
                out += [("php", x, lock.get(x, "")) for k in ("require", "require-dev") for x in d.get(k) or {} if "/" in x]
            elif n.endswith((".csproj", ".props", ".targets", ".fsproj")):
                out += [("csharp", x, v or "") for x, v in re.findall(r"""<Package(?:Reference|Version)[^>]*Include="([\w.-]+)"(?:[^>]*Version="([\d][^"]*)")?""", text(path))]
            elif n == "packages.config":
                out += [("csharp", x, v) for x, v in re.findall(r'<package id="([^"]+)" version="([^"]+)"', text(path))]
            elif n == "pyproject.toml":
                d = tomllib.loads(text(path))
                p = d.get("project", {})
                lines = list(p.get("dependencies", [])) + [x for v in p.get("optional-dependencies", {}).values() for x in v]
                lines += [x for v in d.get("dependency-groups", {}).values() for x in v if isinstance(x, str)]
                lines += [x for x in d.get("tool", {}).get("poetry", {}).get("dependencies", {}) if x != "python"]
                out += [("python", m.group(), "") for x in lines if (m := re.match(r"[A-Za-z][\w.-]*", x))]
            elif re.match(r"requirements.*\.txt$", n) or n == "setup.py" and False:
                out += [("python", m[1], m[2] or "") for x in text(path).splitlines() if (m := re.match(r"([A-Za-z][\w.-]*)(?:\[[^\]]*\])?\s*(?:==\s*([\w.]+))?", x.strip()))]
        except Exception as e:
            print("manifest", path, repr(e)[:80])
    return out


def popular():
    out = []
    say = lambda eco, names: out.extend((eco, n, "") for n in names)
    tries = {
        "python": lambda: say("python", [r["project"] for r in json.loads(get("https://hugovk.github.io/top-pypi-packages/top-pypi-packages-30-days.min.json"))["rows"][:260]]),
        "npm": lambda: [say("npm", [o["package"]["name"] for o in json.loads(get(f"https://registry.npmjs.org/-/v1/search?text=keywords:{k}&popularity=1.0&quality=0&maintenance=0&size=40"))["objects"]]) for k in ("util", "string", "array", "date", "async", "parser", "http", "react", "file", "math", "validation", "stream", "color", "cli")],
        "rust": lambda: [say("rust", [c["name"] for c in json.loads(get(f"https://crates.io/api/v1/crates?sort=recent-downloads&per_page=100&page={p}"))["crates"]]) for p in (1, 2, 3)],
        "php": lambda: [say("php", [p["name"] for p in json.loads(get(f"https://packagist.org/explore/popular.json?per_page=100&page={p}"))["packages"]]) for p in (1, 2)],
        "csharp": lambda: say("csharp", [p["id"] for p in json.loads(get("https://azuresearch-usnc.nuget.org/query?take=250&prerelease=false"))["data"]]),
    }
    for eco, f in tries.items():
        try:
            f()
        except Exception as e:
            print("popular", eco, repr(e)[:120])
    return out


def debian():
    """Headers of the C and C++ libraries that Debian packages."""
    names = """zlib1g libbz2 liblzma libzstd liblz4 libssl libcurl4-openssl libsqlite3 libpng libjpeg62-turbo libtiff libwebp libgif libfreetype libfontconfig1
    libxml2 libxslt1 libexpat1 libyaml libjansson libcjson libjson-c libmicrohttpd libevent libev libuv1 libpcre2 libonig libreadline libncurses libedit libglib2.0
    libgmp libmpfr libmpc libgsl libfftw3 libblas liblapack libusb-1.0-0 libudev libhidapi libpcap libnl-3 libmnl libnghttp2 libssh2-1 libssh libgit2 libarchive
    libsodium libgcrypt20 libgnutls28 libmbedtls libffi libunistring libidn2 libicu libcairo2 libpango1.0 libsdl2 libasound2 libpulse libsndfile1 libogg libvorbis
    libopus libflac libmp3lame libcap libseccomp libsystemd libdbus-1 libpq libmariadb libhiredis librdkafka libzmq3 libprotobuf-c libcunit1 check
    libfmt libspdlog libeigen3 nlohmann-json3 rapidjson libyaml-cpp libtinyxml2 libpugixml libboost1.83 libabsl libgtest libgmock libgoogle-glog libgflags libgoogle-perftools
    libprotobuf libgrpc++ libre2 libsnappy libleveldb librocksdb libtbb libcereal libmsgpack-cxx libcli11 libcxxopts libjsoncpp libopencv-core libpoco libzip libdouble-conversion
    librange-v3 libctre libasio libwebsocketpp libsfml libglm libglfw3 libgeos++ libgdal libcgal libarmadillo libmuparser libsoci libpqxx libmysql++ catch2 doctest""".split()
    out = OUT / "c"
    out.mkdir(parents=True, exist_ok=True)
    subprocess.run("apt-get update -q >/dev/null 2>&1", shell=True)
    rows = []
    for n in names:
        for full in (n + "-dev", n):
            done = subprocess.run(["apt-get", "download", "-q", full], cwd=out, capture_output=True, text=True)
            debs = list(out.glob("*.deb"))
            if done.returncode == 0 and debs:
                subprocess.run(["dpkg-deb", "-x", debs[0], out / "tmp"], check=True)
                version = debs[0].name.split("_")[1]
                (out / "lists").mkdir(exist_ok=True)
                names_ = [str(p.relative_to(out / "tmp/usr/include")) for p in (out / "tmp/usr/include").rglob("*") if p.is_file()] if (out / "tmp/usr/include").exists() else []
                (out / "lists" / f"{full}:amd64.list").write_text("".join(f"/usr/include/{x}\n" for x in names_))
                subprocess.run(f"mkdir -p root/usr && cp -r tmp/usr/include root/usr/ 2>/dev/null; rm -rf tmp *.deb", shell=True, cwd=out)
                rows.append(("c", full, version, "debian", bool(names_), "" if names_ else "no header"))
                break
        else:
            rows.append(("c", n, "", "", False, done.stderr.strip()[-80:]))
    return rows


def main():
    repos = [pathlib.Path(p) for p in sys.argv[2:]]
    asked = {}
    wanted = {}
    for repo in repos:
        for eco, name, version in direct(repo):
            wanted.setdefault((eco, name), version)
            asked.setdefault(str(repo), []).append((eco, name))
    print(len(wanted), "direct dependencies of", len(repos), "repositories")
    for eco, name, version in popular():
        wanted.setdefault((eco, name), version)
    fetchers = {"python": python, "npm": npm, "go": go, "rust": rust, "ruby": ruby, "php": php, "csharp": csharp}
    count, tried, rows = {k: 0 for k in MOST}, set(), []
    mine = {x for v in asked.values() for x in map(tuple, v)}
    queue = [(e, n, v) for (e, n), v in wanted.items()]
    with cf.ThreadPoolExecutor(40) as pool:
        while queue:
            now, later = [], []
            for e, n, v in queue:
                if (e, n) not in tried and (count[e] < MOST[e] or (e, n) in mine):
                    tried.add((e, n))
                    count[e] += 1
                    now.append((e, n, v))
            jobs = {pool.submit(fetchers[e], n, v): (e, n, v) for e, n, v in now}
            for job in cf.as_completed(jobs):
                e, n, v = jobs[job]
                try:
                    version, licence, needs = job.result()
                    rows.append((e, n, version, licence, True, ""))
                    later += [(e, *x.split("@v")[:1], "v" + x.split("@v")[1]) if e == "go" else (e, x, "") for x in needs]
                except Exception as error:
                    rows.append((e, n, v, "", False, repr(error)[:120]))
                    count[e] -= 1
            queue = later
    installed = [json.loads(p.read_text()) for p in sorted((OUT / "php/facts").glob("*.json"))]
    (OUT / "php/vendor/composer").mkdir(exist_ok=True)
    (OUT / "php/vendor/composer/installed.json").write_text(json.dumps({"packages": installed}))
    rows += debian()
    with open(OUT / "report.jsonl", "w") as f:
        for e, n, v, licence, ok, why in rows:
            f.write(json.dumps({"ecosystem": e, "name": n, "version": v, "licence": licence, "ok": ok, "why": why, "direct": (e, n) in mine}) + "\n")
    for e in [*MOST, "c"]:
        mineish = [r for r in rows if r[0] == e]
        print(e, sum(r[4] for r in mineish), "of", len(mineish), [(r[1], r[5]) for r in mineish if not r[4]][:12])


main()
