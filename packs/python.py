"""The standard library of Python and common packages, reduced to what the resolver reads.

    python3 packs/python.py [OUT] [--from TYPESHED_DIR]

Fetches typeshed (https://github.com/python/typeshed, Apache-2.0 and MIT, see its LICENSE) at a
fixed revision and writes one `.pyi` per module of `stdlib/` below OUT, by default
target/declarations/python. What goes: comments, docstrings, the branches written for another
platform or for versions before 3.10, decorators that change nothing, tests. What stays: every
name that some supported version or platform declares, its signatures, bases and types.

OUT/packages holds one directory or file per top-level module, for projects that do not have the
package at hand: the `stubs/` of typeshed, then the wheels of PACKAGES from PyPI, checked against
the digest PyPI gives. Of a function without types the body stays, for it says what comes back.
OUT/SOURCES.tsv lists names, versions, licences and addresses.
"""

import ast
import concurrent.futures
import hashlib
import io
import json
import pathlib
import shutil
import sys
import tarfile
import urllib.request
import zipfile

REVISION = "1e06a7e4f6a577f3f233663c3f0baa9a5493602a"
URL = "https://codeload.github.com/python/typeshed/tar.gz/{}"
OLDEST, NEWEST = (3, 10), (3, 13)
QUALIFIERS = {"final", "override", "deprecated", "type_check_only", "runtime_checkable", "disjoint_base"}

# Packages that say their types, all under a licence that lets them be redistributed.
LICENCES = ("MIT", "BSD", "Apache", "HPND", "ISC", "PSF")
PACKAGES = """
numpy==2.5.5 pandas-stubs==3.1.2.261202 django-stubs==6.1.4 django-stubs-ext==6.1.4
djangorestframework-stubs==3.17.0 pytest==9.2.0 pluggy==1.6.0 click==8.3.1 flask==3.1.3 werkzeug==3.1.9
jinja2==3.1.6 markupsafe==3.0.4 itsdangerous==2.2.0 requests==2.34.2 urllib3==2.8.1 httpx==0.29.0
httpcore==1.0.9 pydantic==2.14.4 pydantic-core==2.50.5 pydantic-settings==2.16.4 attrs==26.1.0
sqlalchemy==2.1.10 alembic==1.20.1 fastapi==0.168.5 starlette==1.11.2 uvicorn==0.58.0 anyio==4.16.0
websockets==17.4 aiohttp==3.14.5 yarl==1.25.1 multidict==7.3.0 tornado==6.6.2 redis==7.4.1
beautifulsoup4==4.15.0 rich==15.0.0 typer==0.29.5 prompt_toolkit==3.0.53 pillow==13.0.0 cryptography==51.0.1
tenacity==9.2.1 loguru==0.8.0 structlog==26.1.0 marshmallow==4.4.0 packaging==26.4 platformdirs==4.16.0
filelock==4.7.0 sqlparse==0.6.1 dnspython==2.9.2 lxml-stubs==0.5.1
botocore-stubs==1.43.126 tomlkit==0.15.3
""".split()
# Not for those who call it.
LEFT = {"tensorflow", "win32comext", "win32", "_win32typing.pyi", "Xlib", "pythoncom", "s2clientprotocol", "yt_dlp", "pony", "reportlab"}
INSIDE = {"dialects", "tests", "test", "testing_", "_vendor", "vendor", "conftest", "benchmarks", "docs", "examples"}


def fetch(revision):
    request = urllib.request.Request(URL.format(revision), headers={"User-Agent": "python-urllib"})
    with urllib.request.urlopen(request, timeout=120) as answer:
        archive = tarfile.open(fileobj=io.BytesIO(answer.read()), mode="r:gz")
    files = {}
    for member in archive:
        name = member.name.split("/", 1)[-1]
        if member.isfile() and (name.startswith(("stdlib/", "stubs/")) or name == "LICENSE"):
            files[name] = archive.extractfile(member).read().decode()
    return files, archive.pax_headers.get("comment", revision)


def local(root):
    root = pathlib.Path(root)
    paths = [root / "LICENSE", *sorted((root / "stdlib").rglob("*")), *sorted((root / "stubs").rglob("*"))]
    return {str(p.relative_to(root)): p.read_text() for p in paths if p.is_file()}, REVISION


def wheel(requirement):
    """The Python files of a release, and where they come from."""
    name, _, version = requirement.partition("==")

    def get(url):
        request = urllib.request.Request(url, headers={"User-Agent": "python-urllib"})
        with urllib.request.urlopen(request, timeout=120) as answer:
            return answer.read()

    about = json.loads(get(f"https://pypi.org/pypi/{name}/{version + '/' if version else ''}json"))
    info = about["info"]
    tags = [c.rsplit(" :: ", 1)[-1] for c in info["classifiers"] if c.startswith("License :: OSI")]
    licence = info.get("license_expression") or "; ".join(tags) or (info.get("license") or "?").splitlines()[0]
    if not any(word in licence for word in LICENCES):
        raise ValueError(f"{requirement}: licence {licence}")
    best = min((f for f in about["urls"] if f["packagetype"] == "bdist_wheel"), key=lambda f: f["size"])
    data = get(best["url"])
    if hashlib.sha256(data).hexdigest() != best["digests"]["sha256"]:
        raise ValueError(f"{requirement}: wrong digest")
    archive = zipfile.ZipFile(io.BytesIO(data))
    names = [n for n in archive.namelist() if n.endswith((".py", ".pyi")) and not INSIDE & set(n.replace(".", "/").split("/"))]
    files = {n: archive.read(n).decode("utf-8", "replace") for n in names if n.endswith(".pyi") or n + "i" not in names}
    return files, (info["name"], info["version"], licence, best["url"])


def small(text):
    tree = ast.parse(text)
    tree.body = reduce(tree.body)
    return ast.unparse(Undocumented().visit(tree)) + "\n"


def packages(files, out):
    """Everything but the standard library, each module below its own top-level name."""
    rows = []
    shutil.rmtree(out / "packages", ignore_errors=True)

    def write(path, text):
        top, _, rest = path.partition("/")
        path = "/".join(filter(None, [top.removesuffix("-stubs"), rest]))
        try:
            text = small(text)
        except SyntaxError as error:
            return print(path, error)
        target = out / "packages" / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)

    for name, text in files.items():
        parts = name.split("/")
        if parts[0] == "stubs" and name.endswith(".pyi") and not parts[2].startswith("@") and parts[2] not in LEFT:
            write("/".join(parts[2:]), text)
    with concurrent.futures.ThreadPoolExecutor(6) as pool:
        for asked, done in [(p, pool.submit(wheel, p)) for p in PACKAGES]:
            try:
                found, row = done.result()
            except (OSError, ValueError) as error:
                print(asked, "left out:", error)
                continue
            rows.append(row)
            for path, text in found.items():
                if "/" in path or path.endswith(".pyi"):
                    write(path, text)
    return rows


def modules(versions):
    """Modules that a supported version has, from the VERSIONS file."""
    out = {}
    for line in versions.splitlines():
        line = line.split("#")[0].strip()
        if line:
            name, span = line.split(":")
            low, _, high = span.strip().partition("-")
            number = lambda v: tuple(map(int, v.split(".")))
            out[name] = number(low) <= NEWEST and (not high or number(high) >= OLDEST)
    return out


def wanted(name, known):
    while name:
        if name in known:
            return known[name]
        name = name.rpartition(".")[0]
    return False


def truth(test):
    """Whether a condition holds on NEWEST under Linux; None when it is about something else."""
    match test:
        case ast.UnaryOp(op=ast.Not(), operand=inner):
            value = truth(inner)
            return None if value is None else not value
        case ast.BoolOp(op=op, values=values):
            found = [truth(v) for v in values]
            settles = isinstance(op, ast.Or)
            return settles if settles in found else (None if None in found else not settles)
        case ast.Name(id="TYPE_CHECKING") | ast.Attribute(attr="TYPE_CHECKING"):
            return True
        case ast.Compare(left=left, ops=[op], comparators=[right]):
            text = ast.unparse(left)
            if not isinstance(right, (ast.Constant, ast.Tuple)):
                return None
            if text not in ("sys.version_info", "sys.platform"):
                return None
            have, asked = (NEWEST if text == "sys.version_info" else "linux"), ast.literal_eval(right)
            tests = {ast.GtE: "__ge__", ast.Lt: "__lt__", ast.Eq: "__eq__", ast.NotEq: "__ne__", ast.Gt: "__gt__", ast.LtE: "__le__"}
            return getattr(have, tests[type(op)])(asked) if type(op) in tests else None
    return None


def names(statement):
    match statement:
        case ast.FunctionDef(name=n) | ast.AsyncFunctionDef(name=n) | ast.ClassDef(name=n):
            return {n}
        case ast.AnnAssign(target=ast.Name(id=n)):
            return {n}
        case ast.Assign(targets=targets):
            return {t.id for t in targets if isinstance(t, ast.Name)}
        case ast.Import(names=many) | ast.ImportFrom(names=many):
            return {(a.asname or a.name).split(".")[0] for a in many}
    return set()


def flat(body):
    """The statements of the branch that runs, then what only the others declare."""
    live, other = [], []
    for s in body:
        if isinstance(s, ast.If):
            holds = truth(s.test)
            here, there = (s.orelse, s.body) if holds is False else (s.body, s.orelse)
            for part, target in ((here, live), (there, other if holds is not None else live)):
                kept, aside = flat(part)
                target += kept
                other += aside
        else:
            live.append(s)
    return live, other


KEPT = (ast.AugAssign, ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef, ast.Assign, ast.AnnAssign, ast.Import, ast.ImportFrom,
        ast.TypeAlias)


class Undocumented(ast.NodeTransformer):
    """`Annotated[int, Doc("…")]` is `int`."""

    def visit_Subscript(self, node):
        self.generic_visit(node)
        inner = node.slice.elts if isinstance(node.slice, ast.Tuple) else []
        return inner[0] if inner and ast.unparse(node.value).split(".")[-1] == "Annotated" else node


def told(function):
    """What the body adds to the signature: attributes, and the type of what comes back."""
    rest = function.body[1:] if ast.get_docstring(function) is not None else function.body
    if function.name in ("__init__", "__post_init__"):
        own = [s for s in ast.walk(function) if isinstance(s, (ast.Assign, ast.AnnAssign))]
        own = [s for s in own if ast.unparse(s.targets[0] if isinstance(s, ast.Assign) else s.target).startswith("self.")]
        rest = own if len(own) < 40 else []
    elif function.returns or not any(isinstance(s, (ast.Return, ast.Yield)) and s.value for s in ast.walk(function)):
        rest = []
    return rest or [ast.Expr(ast.Constant(...))]


def reduce(body):
    live, other = flat(body)
    declared = set().union(*map(names, live)) if live else set()
    out = []
    for s in live + [s for s in other if names(s) and not names(s) & declared]:
        if isinstance(s, ast.Try):
            out += reduce(s.body)
            continue
        if not isinstance(s, KEPT):
            continue
        if isinstance(s, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            s.decorator_list = [
                d for d in s.decorator_list if ast.unparse(d).split("(")[0].split(".")[-1] not in QUALIFIERS
            ]
        if isinstance(s, ast.ClassDef):
            s.body = reduce(s.body)
        elif isinstance(s, (ast.FunctionDef, ast.AsyncFunctionDef)):
            s.body = told(s)
            for default in (s.args.defaults, s.args.kw_defaults):
                default[:] = [d and ast.Constant(...) for d in default]
        out.append(s)
    return out or [ast.Expr(ast.Constant(...))]


def main():
    args = sys.argv[1:]
    source = None
    if "--from" in args:
        at = args.index("--from")
        source = args[at + 1]
        del args[at : at + 2]
    out = pathlib.Path(args[0] if args else "target/declarations/python").expanduser()
    files, revision = local(source) if source else fetch(REVISION)
    known = modules(files["stdlib/VERSIONS"])
    shutil.rmtree(out / "stdlib", ignore_errors=True)
    before = after = count = 0
    for name, text in files.items():
        path = name.removeprefix("stdlib/")
        if path == name or not path.endswith(".pyi") or path.startswith("@"):
            continue
        module = path.removesuffix(".pyi").removesuffix("/__init__").replace("/", ".")
        if not wanted(module, known):
            continue
        reduced = small(text)
        target = out / "stdlib" / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(reduced)
        before, after, count = before + len(text), after + len(reduced), count + 1
    rows = [("typeshed", revision, "Apache-2.0", URL.format(revision)), *packages(files, out)]
    (out / "SOURCES.tsv").write_text("".join("\t".join(row) + "\n" for row in rows))
    print(f"{count} modules, {before / 1e6:.2f} MB -> {after / 1e6:.2f} MB, typeshed {revision}")


if __name__ == "__main__":
    main()
