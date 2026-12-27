#!/usr/bin/env python3
"""How many real projects call each function of C, C++ and C#, whose packages come without source.

    called.py <dump dir> <calls.json of examples/uses.rs> > calls.json
"""
import json
import sys
from collections import Counter
from pathlib import Path

calls = json.load(open(sys.argv[2]))
for lang, of in (("csharp", ("csharp",)), ("c", ("c", "cpp"))):
    count = Counter()
    for lang_ in of:
        for dump in Path(sys.argv[1]).glob(f"dev-{lang_}-*.jsonl"):
            names = {c["path"] for line in open(dump) for f in json.loads(line)["functions"] for c in f["calls"] if c["kind"] == "library"}
            count.update(names)
            count["packages"] += 1
    calls[lang] = count
json.dump(calls, sys.stdout)
