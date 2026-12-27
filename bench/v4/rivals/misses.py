"""misses.py <sci> <raw> <trees>: useful families that sci does not report, and what stops it.

For each family judged worth merging and not reported at the default setting, asks sci again
with everything switched on, and says at which door it was stopped. For those who build sci.
"""

import collections
import json
import subprocess
import sys
from pathlib import Path

import evaluate as E

sci, raw_dir, trees = Path(sys.argv[1]).resolve(), Path(sys.argv[2]), Path(sys.argv[3])
raw = E.Raw(raw_dir, trees)
settings = json.loads(E.SETTINGS.read_text())["chosen"]
doors = collections.Counter()
for tree, rows in sorted(E.judgments().items()):
    for row in rows:
        a, b = row["places"]
        if row["judge"] != "first" or row["verdict"] != "merge" or raw.says("sci", "default", tree, a, b):
            continue
        asked = json.dumps(dict(under=a[0], limit=200, all=True, least_chance=0))
        out = subprocess.run([sci, "--repo", trees / tree.replace("__", "/", 2), "find_duplicates", "--input", "-"], input=asked, capture_output=True, text=True)
        door, near = "never proposed", None
        for f in json.loads(out.stdout)["families"]:
            finding = dict(members=[[p["path"], *p["lines"]] for p in f["places"]])
            if E.covers(finding, a, b):
                door = f"rank {f['rank']}" if f["rank"] != "code" else f"chance under the bar" if f["chance"] < 0.5 else "reported now"
                near = f"{f['kind']} chance {f['chance']} {f['rank']} saved {f['saved']}: {f.get('why', '')[:80]}"
                break
            touched = [m for m in finding["members"] if E.common(m, a) > 0 or E.common(m, b) > 0]
            if len(touched) > 1 and near is None:
                door, near = "only a part of it", f"{f['kind']} chance {f['chance']} {f['rank']} {touched[:2]}"
        doors[door] += 1
        by = [t for t, s in settings.items() if t != "sci" and raw.says(t, s, tree, a, b)]
        print(f"{door} | {tree} | {a[0]}:{a[1]}-{a[2]} = {b[0]}:{b[1]}-{b[2]} | {row['why']} | {near} | found by {', '.join(by)}", flush=True)
print(doors)
