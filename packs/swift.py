#!/usr/bin/env python3
"""Declarations of Swift: its library, Foundation, the test libraries, Apple's frameworks.

    swift.py OUT --declare PATH [--from DIRECTORY]

Fetches the pinned revisions below (only the folders named), and keeps what they
declare for others: `cargo run -p sci-lang-swift --example declare` does the reduction.
Nothing of what is fetched is run. `--from` keeps the clones between two runs.
"""
import argparse
import re
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import apple

GITHUB = "https://github.com/"
# Folder of the clone: repository, revision, licence, folders wanted.
SOURCES = {
    "stdlib": ("swiftlang/swift", "6228f6664b2322eb531f7f50b416650618600585", "Apache-2.0", ["stdlib/public"]),
    "corefoundation": ("swiftlang/swift-corelibs-foundation", "a8b50edda6d730571f491f5889bace2c6d4fece4", "Apache-2.0", ["Sources"]),
    "foundation": ("swiftlang/swift-foundation", "d113ddb6afeda3ca33ee8ad4a113ecd2b9c51371", "Apache-2.0", ["Sources"]),
    "xctest": ("swiftlang/swift-corelibs-xctest", "4361bfb6eeb33dfbc5281df88d61edb40dfc945b", "Apache-2.0", ["Sources"]),
    "testing": ("swiftlang/swift-testing", "8e93ce7dc02e5aa29b096706569bdf3f6a54a4df", "Apache-2.0", ["Sources"]),
    "spm": ("swiftlang/swift-package-manager", "899df27cf122f654fb6114632d8b48500afcb72c", "Apache-2.0", ["Sources/Runtimes/PackageDescription"]),
    "dispatch": ("apple/swift-corelibs-libdispatch", "0c24308df108631e981a640ac47c4dd563689320", "Apache-2.0", ["src/swift"]),
    "combine": ("OpenCombine/OpenCombine", "1c6f02c7ed8140c0ba7a783aaddb6e0685a0037b", "MIT", ["Sources"]),
    "swiftui": ("OpenSwiftUIProject/OpenSwiftUI", "2dd4001af4f06f603495866b1bd52f851904becc", "MIT", ["Sources"]),
    "macios": ("dotnet/macios", "0ce48694987fcd2d21d3f4562c42b0fe988b29cd", "MIT", ["src"]),
}
# Module: where its files are. Those of `STANDARD` are read for every project.
STANDARD = {
    "Swift": ["stdlib/stdlib/public/core"],
    "_Concurrency": ["stdlib/stdlib/public/Concurrency"],
}
MODULES = {
    "Foundation": ["foundation/Sources/FoundationEssentials", "foundation/Sources/FoundationInternationalization", "corefoundation/Sources/Foundation", "corefoundation/Sources/FoundationNetworking", "corefoundation/Sources/FoundationXML"],
    "XCTest": ["xctest/Sources/XCTest/Public"],
    "Testing": ["testing/Sources/Testing"],
    "PackageDescription": ["spm/Sources/Runtimes/PackageDescription"],
    "Dispatch": ["dispatch/src/swift"],
    "Combine": ["combine/Sources/OpenCombine", "combine/Sources/OpenCombineFoundation"],
    "SwiftUI": ["swiftui/Sources/OpenSwiftUICore", "swiftui/Sources/OpenSwiftUI"],
    "Observation": ["stdlib/stdlib/public/Observation/Sources/Observation"],
    "Synchronization": ["stdlib/stdlib/public/Synchronization"],
}
# Written by hand from the documentation: C, and what no binding says.
OWN = ["ObjectiveC", "UIKit", "AppKit", "CoreGraphics", "Security", "os", "Darwin", "Foundation", "SwiftUI", "QuartzCore", "LocalAuthentication", "AVFoundation"]
SKIP = re.compile(r"(?:Private|Tests?/|SIMD|/libcurl/|Internal|/ABI/|Support/|Unavailable|Embedded|Windows|WASI|StaticPrint)")
# What importing a module hands on.
NEEDS = {
    "Foundation": "ObjectiveC Dispatch CoreGraphics Darwin", "XCTest": "Foundation", "Testing": "Foundation", "Combine": "Foundation",
    "Dispatch": "ObjectiveC", "CoreGraphics": "Foundation", "Glibc": "Darwin", "Musl": "Darwin", "OSLog": "os", "os": "ObjectiveC",
    "UIKit": "Foundation CoreGraphics QuartzCore CoreImage UserNotifications", "AppKit": "Foundation CoreGraphics QuartzCore CoreImage",
    "Cocoa": "AppKit Foundation", "SwiftUI": "Foundation CoreGraphics Combine UIKit AppKit UniformTypeIdentifiers", "WatchKit": "UIKit", "Security": "Foundation",
    "FoundationNetworking": "Foundation", "FoundationXML": "Foundation", "FoundationEssentials": "Foundation",
}
INTEGERS = ["Int", "UInt", "Int8", "UInt8", "Int16", "UInt16", "Int32", "UInt32", "Int64", "UInt64"]
LOOPS = {
    "IntegerTypes.swift.gyb": [
        {"Self": i, "OtherSelf": f"U{i}", "Unsigned": "Signed", "U": "U", "'A ' if signed else 'An un'": "A "} for i in INTEGERS if i[0] == "I"
    ]
    + [{"Self": i, "OtherSelf": i[1:], "Unsigned": "Unsigned", "U": "", "'A ' if signed else 'An un'": "An un"} for i in INTEGERS if i[0] == "U"],
    "UnsafeBufferPointer.swift.gyb": [{"Self": f"Unsafe{m}BufferPointer", "Mutable": m} for m in ("", "Mutable")],
    "UnsafeRawBufferPointer.swift.gyb": [{"Self": f"Unsafe{m}RawBufferPointer", "Mutable": m} for m in ("", "Mutable")],
}


def fetch(name, into):
    """The folders wanted of one repository, at one revision."""
    repository, revision, _, folders = SOURCES[name]
    where = into / name
    if where.exists():
        return
    run = lambda *words: subprocess.run(["git", *words], check=True, stdout=subprocess.DEVNULL)
    run("init", "-q", str(where))
    inside = ["-C", str(where)]
    run(*inside, "remote", "add", "origin", f"{GITHUB}{repository}")
    run(*inside, "sparse-checkout", "set", *folders)
    run(*inside, "fetch", "-q", "--depth", "1", "--filter=blob:none", "origin", revision)
    run(*inside, "checkout", "-q", "FETCH_HEAD")


def expanded(path):
    """A template without its Python: the first branch of each choice, once per type it is for."""
    text = re.sub(r"(?m)^%\{(?:.|\n)*?^\}%?$|^%\{(?:.|\n)*?\n%\}$", "", path.read_text(encoding="utf-8"))
    kept, open_ = [], []
    for line in text.split("\n"):
        word = re.match(r"\s*%\s*(if|for|else|elif|end)\b", line)
        if not line.lstrip().startswith("%"):
            if all(open_):
                kept.append(line)
        elif word and word[1] in ("if", "for"):
            open_.append(True)
        elif word and word[1] == "end" and open_:
            open_.pop()
        elif word and open_:
            open_[-1] = False
    text = "\n".join(kept)
    out = []
    for names in LOOPS[path.name]:
        known = {"x.operator": "+", "FloatType": "Double", **names, "Mutable.lower()": names.get("Mutable", "").lower()}
        out.append(re.sub(r"\$\{([^}]*)\}", lambda m: known.get(m[1].strip(), "_x"), text))
    return "\n".join(out)


def files(roots, sources, work):
    for root in roots:
        for path in sorted((sources / root).rglob("*.swift*")):
            inside = path.relative_to(sources).as_posix()
            if not path.is_file() or SKIP.search(inside[len(root) :]):
                continue
            if path.suffix == ".gyb":
                if path.name not in LOOPS:
                    continue
                made = work / path.stem
                made.write_text(expanded(path), encoding="utf-8")
                path = made
            yield path


def reduced(declare, paths, out):
    done = subprocess.run([declare, *map(str, paths)], check=True, stdout=subprocess.PIPE, text=True).stdout
    # The names that the open copies of Apple's libraries take.
    done = done.replace("OpenSwiftUI", "SwiftUI").replace("OpenCombine", "Combine")
    done = done.replace("public typealias NSRange = _NSRange\n", "")
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(done, encoding="utf-8")
    return len(done)


def told_once(own, path):
    """Without, in `path`, the types and functions that Apple declares in the module `own`."""
    names = "|".join(re.findall(r"(?m)^public (?:class|protocol|struct|enum|func) (\w+)", own.read_text(encoding="utf-8")))
    text = path.read_text(encoding="utf-8")
    text = re.sub(rf"(?m)^(?:///.*\n)?public (?:class|protocol|struct|enum) (?:{names})\b[^\n]*\n(?:(?!}}$).*\n)*}}\n", "", text)
    text = re.sub(rf"(?m)^(?:///.*\n)?public func (?:{names})\b.*\n", "", text)
    path.write_text(text, encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--declare", required=True)
    parser.add_argument("--from", dest="sources", type=Path)
    args = parser.parse_args()
    sources = args.sources or args.out / "sources"
    sources.mkdir(parents=True, exist_ok=True)
    for name in SOURCES:
        fetch(name, sources)
    work = args.out / "work"
    for old in ("std", "frameworks", "work"):
        shutil.rmtree(args.out / old, ignore_errors=True)
    work.mkdir(parents=True)
    for kind, modules in (("std", STANDARD), ("frameworks", MODULES)):
        for module, roots in modules.items():
            size = reduced(args.declare, list(files(roots, sources, work)), args.out / kind / module / f"{module}.swift")
            print(f"{module}: {size // 1024} KB")
    frameworks = args.out / "frameworks"
    told_once(Path(__file__).parent / "swift" / "ObjectiveC.swift", frameworks / "Foundation" / "Foundation.swift")
    apple.main(sources / "macios" / "src", frameworks)
    for module in OWN:
        (frameworks / module).mkdir(exist_ok=True)
        shutil.copy(Path(__file__).parent / "swift" / f"{module}.swift", frameworks / module / f"{module}C.swift")
    there = sorted(p.name for p in frameworks.iterdir() if p.is_dir())
    # Apple's frameworks speak the words of Foundation.
    lines = {**{name: "Foundation CoreGraphics" for name in there if name not in MODULES and name not in ("ObjectiveC", "Darwin")}, **NEEDS}
    (frameworks / "DEPS").write_text("".join(f"{name}: {needs}\n" for name, needs in sorted(lines.items())), encoding="utf-8")
    # Of whole repositories, too heavy to be fetched again: the licence alone.
    raw = "https://raw.githubusercontent.com/"
    rows = []
    for name, (repository, revision, licence, _) in SOURCES.items():
        text = next(p.name for p in sorted((sources / name).iterdir()) if p.name.startswith("LICENSE"))
        rows.append(f"{repository}\t{revision[:12]}\t{licence}\t{raw}{repository}/{revision}/{text}\n")
    (args.out / "SOURCES.tsv").write_text("".join(rows), encoding="utf-8")
    shutil.rmtree(work)


if __name__ == "__main__":
    main()
