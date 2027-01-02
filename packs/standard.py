#!/usr/bin/env python3
"""What the standard libraries say of themselves, gathered for `standard.rs` to pack.

    packs/standard.py <stubs directory> <out directory>

Declarations come from the packs of `packs/*.py`. This adds what those leave out:
  python   the documentation of the interpreter that runs this (PSF licence)
  ruby     core and stdlib signatures with their comments, ruby/rbs v4.4.0 (BSD-2-Clause or Ruby)
  csharp   the documentation of Microsoft.NETCore.App.Ref 10.0.0 (MIT)
  java     the documentation of the library of Android 6, which is that of Apache Harmony (Apache-2.0)
           and of JSR-166 (public domain); packs/standard/java.txt for what came later
  c, cpp   packs/standard/*.txt, written for this
Kotlin says it in the sources that packs/kotlin.py fetched.
"""
import importlib
import inspect
import io
import json
import re
import sys
import tarfile
import urllib.request
import warnings
import zipfile
from pathlib import Path

STUBS, OUT = Path(sys.argv[1]), Path(sys.argv[2])
HERE = Path(__file__).parent
RBS = "https://codeload.github.com/ruby/rbs/tar.gz/refs/tags/v4.4.0"
NET = "https://api.nuget.org/v3-flatcontainer/microsoft.netcore.app.ref/10.0.0/microsoft.netcore.app.ref.10.0.0.nupkg"

ANDROID = "android-6.0.1_r81"
LIBCORE = f"https://android.googlesource.com/platform/libcore/+archive/refs/tags/{ANDROID}/luni/src/main/java/java.tar.gz"


def get(url):
    return urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "declaration-pack-builder/1"}), timeout=120).read()


def python():
    """{"itertools.pairwise": {about, signature, from, own}}; `own`: called by that name, though it may be declared elsewhere."""
    warnings.simplefilter("ignore")
    out = {}
    skip = {"antigravity", "this", "idlelib", "turtledemo", "test", "lib2to3", "tkinter", "turtle"}
    names = [n for n in sys.stdlib_module_names if n.split(".")[0] not in skip and not n.startswith("_")]
    names += ["os.path", "collections.abc", "concurrent.futures", "importlib.metadata", "importlib.resources", "urllib.parse", "urllib.request", "email.utils", "xml.etree.ElementTree",
              "logging.handlers", "unittest.mock", "http.client", "http.server", "http.cookies", "html.parser", "json.decoder", "json.encoder", "multiprocessing.pool", "xml.sax.saxutils", "wsgiref.util", "email.message", "email.header"]

    def say(name, module, value, own):
        if not (doc := inspect.getdoc(value)):
            return
        try:
            signature = str(inspect.signature(value))
        except Exception:
            signature = "(…)"
        out[name] = {"about": doc[:900], "signature": re.sub(r"^\((self|cls)(, |/|(?=\)))(/, )?", "(", signature)[:180], "from": module, "own": own}

    for name in names:
        try:
            module = importlib.import_module(name)
        except BaseException:
            continue
        for key, value in list(vars(module).items()):
            if key.startswith("_"):
                continue
            if inspect.isclass(value):
                for k in dir(value):
                    if not k.startswith("_") and callable(getattr(value, k, None)):
                        say(f"{name}.{key}.{k}", name, getattr(value, k), name == "builtins" and not issubclass(value, BaseException))
            if callable(value):
                shown = key in module.__all__ if hasattr(module, "__all__") else getattr(value, "__module__", None) in (name, f"_{name}", "builtins")
                say(f"{name}.{key}", name, value, shown and not (inspect.isclass(value) and issubclass(value, BaseException)) and name != "typing")
    return out


def ruby():
    """One entry per method, with the comment above it."""
    out = []
    with tarfile.open(fileobj=io.BytesIO(get(RBS))) as t:
        for m in t:
            parts = m.name.split("/")
            if not m.isfile() or not m.name.endswith(".rbs") or parts[1] not in ("core", "stdlib") or "rbs/unnamed" in m.name:
                continue
            source = "" if parts[1] == "core" else parts[2]
            if source in ("rdoc", "ripper", "did_you_mean", "kconv", "nkf", "rubygems") or parts[1] == "core" and re.search(r"/(rbs|rubygems)/", m.name):
                continue
            comment, nest = [], []
            for line in t.extractfile(m).read().decode().splitlines():
                bare = line.strip()
                if bare.startswith("#"):
                    comment.append(bare[1:])
                    continue
                if o := re.match(r"\s*(?:class|module|interface)\s+([\w:]+)", line):
                    if not re.search(r"\bend\s*$", line):
                        nest.append((len(line) - len(line.lstrip()), o[1]))
                elif re.match(r"\s*end\b", line):
                    if nest and nest[-1][0] == len(line) - len(line.lstrip()):
                        nest.pop()
                elif d := re.match(r"\s*def\s+(self\??\.)?([\w]+[?!=]?)\s*:\s*(.*)", line):
                    name = ".".join([n for _, n in nest] + [d[2]]).replace("::", ".")
                    if d[2] not in ("initialize", "inspect", "hash", "initialize_copy") and not name.startswith("_"):
                        text = re.sub(r"<!--.*?-->", "", "\n".join(comment), flags=re.S)
                        text = re.sub(r"</?\w+>|`|\[([^\]]*)\]\([^)]*\)", r"\1", text)
                        out.append(dict(name=name, **{"from": source or name.split(".")[0]}, signature=(d[1] or "").rstrip(".").replace("self", "self.") + d[2] + d[3], about=text))
                elif a := re.match(r"\s*alias\s+(?:self\.)?([\w?!]+)\s+(?:self\.)?([\w?!]+)", line):
                    name = ".".join([n for _, n in nest] + [a[1]]).replace("::", ".")
                    out.append(dict(name=name, **{"from": source or name.split(".")[0]}, signature=f"{a[1]}: alias of {a[2]}", about=f"Same as {a[2]}."))
                if bare:
                    comment = []
    return out


def words(path, entries=()):
    """`packs/standard/*.txt`, with the signatures declared in the headers."""
    known = {e["name"]: e["signature"] for e in entries}
    out, header = [], ""
    for line in path.read_text().splitlines():
        if line.startswith("<"):
            header = line
        elif line and not line.startswith("#"):
            name, about = line.split(": ", 1)
            out.append(dict(name=name, **{"from": header}, signature=known.get(name, ""), about=about))
    return out


def java():
    """The sources that are documented, by their package."""
    with tarfile.open(fileobj=io.BytesIO(get(LIBCORE))) as t:
        for m in t:
            if not m.name.endswith(".java") or not re.match(r"(io|lang|math|net|nio|text|util)/", m.name) or re.search(r"util/(jar|logging|prefs|zip)/|ICU", m.name):
                continue
            text = t.extractfile(m).read().decode()
            if "Apache" in text[:1200] or "publicdomain" in text[:1200]:
                to = OUT / "java" / m.name
                to.parent.mkdir(parents=True, exist_ok=True)
                to.write_text(text)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    save = lambda name, what: (OUT / name).write_text(json.dumps(what))
    save("python.json", python())
    save("ruby.json", ruby())
    save("c.json", words(HERE / "standard/c.txt"))
    save("cpp.json", words(HERE / "standard/cpp.txt"))
    save("java.json", words(HERE / "standard/java.txt"))
    java()
    python = ".".join(map(str, sys.version_info[:3]))
    (OUT / "SOURCES.tsv").write_text("".join("\t".join(row) + "\n" for row in (
        ("Python (documentation)", python, "PSF-2.0", f"https://www.python.org/ftp/python/{python}/Python-{python}.tgz"),
        ("ruby/rbs", "4.4.0", "BSD-2-Clause OR Ruby", RBS),
        ("Microsoft.NETCore.App.Ref", "10.0.0", "MIT", NET),
        ("Android (libcore)", ANDROID, "Apache-2.0", LIBCORE),
    )))
    (OUT / "csharp").mkdir(exist_ok=True)
    with zipfile.ZipFile(io.BytesIO(get(NET))) as z:
        for n in z.namelist():
            if n.endswith(".xml") and n.startswith("ref/"):
                (OUT / "csharp" / n.rsplit("/", 1)[1]).write_bytes(z.read(n))


main()
