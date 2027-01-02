#!/usr/bin/env python3
"""note.py '<finding as JSON>': adds a finding, with the hour, to the file named by $NOTES (or findings.jsonl beside this script)."""
import json
import os
import sys
import time
from pathlib import Path

KINDS = ("repeated", "slow", "unused")
try:
    f = json.loads(sys.argv[1])
    assert f["kind"] in KINDS, f"kind is one of {KINDS}"
    assert f["places"] and all(isinstance(p["path"], str) and len(p["lines"]) == 2 and all(isinstance(n, int) for n in p["lines"]) for p in f["places"]), 'places: [{"path": "a/b.py", "lines": [10, 20]}]'
    assert f["cause"].strip() and f["change"].strip(), "cause and change are one sentence each"
except (IndexError, KeyError, TypeError, ValueError, AssertionError) as why:
    sys.exit(f"not noted: {type(why).__name__} {why}")
out = Path(os.environ.get("NOTES") or Path(__file__).with_name("findings.jsonl"))
with out.open("a") as file:
    file.write(json.dumps({"at": time.time(), **{k: f[k] for k in ("kind", "places", "cause", "change")}}, ensure_ascii=False) + "\n")
print("noted")
