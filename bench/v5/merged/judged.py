"""judged.py <lists> <rank's folder> <model>: the families already judged, in the first ones of the list today and with an order learnt from commits. RULE.md, last part."""
import collections
import glob
import json
import re
import sys

import lightgbm as lgb
import numpy as np

from count import holds
import fit


def votes(rank):
    """repository -> [(places, share of useful)]"""
    members, out = {}, collections.defaultdict(list)
    for f in ("key", "key2", "key3", "key-jvm"):
        for x in json.load(open(f"{rank}/label/{f}.json")):
            members[x["id"]] = [dict(path=p, first=a, last=b) for p, a, b in x["members"]]
    lost = 0
    for l in open(f"{rank}/label/settle-rows.jsonl"):
        x = json.loads(l)
        if x["id"] in members and x["said"]:
            out[x["repo"]].append((members[x["id"]], np.mean([v[2] == "useful" for v in x["said"]]), "open"))
        else:
            lost += 1
    said = collections.defaultdict(list)
    for f in glob.glob(f"{rank}/blind/answers/*.txt"):
        for l in open(f):
            m = re.match(r"(\w{10}): *(\w+)", l)
            if m:
                said[m[1]].append(m[2] == "useful")
    for x in json.load(open(f"{rank}/label/key-blind.json")):
        if said[x["id"]]:
            out[x["repo"]].append(([dict(path=p["path"], first=p["lines"][0], last=p["lines"][1]) for p in x["places"]], np.mean(said[x["id"]]), "blind"))
    print("votes without places:", lost)
    return out


def main():
    lists, rank, model = sys.argv[1:4]
    # "whole": nothing learnt, whole functions first and today's order in both.
    if model != "whole":
        model = lgb.Booster(model_file=model)
        known = json.load(open(sys.argv[3] + ".json"))
        fit.KINDS.update(known["kinds"]), fit.RANKS.update(known["ranks"]), fit.LANGUAGES.update(known["languages"])
    judged, rows = votes(rank), []
    for r in fit.rows(lists):
        if not r.get("list") or r["repo"] not in judged:
            continue
        new = np.array(sorted(range(len(r["list"])), key=lambda i: str(r["list"][i]["kind"]) not in fit.WHOLE)) if model == "whole" else np.argsort(-model.predict(fit.numbers(r["list"])[:, known["columns"]]), kind="stable")
        place = np.empty(len(new), int)
        place[new] = np.arange(len(new))
        for fams, share, who in judged[r["repo"]]:
            paths = {p["path"] for p in fams}
            hits = [i for i, e in enumerate(r["list"]) if sum(p[0] in paths for p in e["places"] + e["also"]) > 1 and holds([(p[0], p[2], p[3]) for p in e["places"] + e["also"]], fams, True) >= 2]
            if hits:
                # Two entries may tell it: the one that is most like it.
                size = lambda i: abs(np.mean([p[3] - p[2] + 1 for p in r["list"][i]["places"]]) - np.mean([p["last"] - p["first"] + 1 for p in fams])) + abs(len(r["list"][i]["places"]) - len(fams))
                i = min(hits, key=size)
                rows.append((r["repo"], who, i, int(place[i]), share, str(r["list"][i]["kind"]), len(new)))
            else:
                rows.append((r["repo"], who, None, None, share, "", len(new)))
    print(len(rows), "judged families of", len({r[0] for r in rows}), "repositories; found in the list", sum(r[2] is not None for r in rows))
    kinds = collections.defaultdict(list)
    for r in rows:
        if r[2] is not None:
            kinds[r[1], "whole functions" if r[5] in fit.WHOLE else "parts, lines, files", "first 50" if r[2] < 50 else "later"].append(r[4] >= .5)
    for k, v in sorted(kinds.items()):
        print("  ", *k, f"{100 * np.mean(v):.0f} % useful of {len(v)}")
    for who in ("blind", "open", "both"):
        for k in (10, 20, 50):
            cells = []
            for side, at in (("today", 2), ("new", 3)):
                by = collections.defaultdict(dict)
                for r in rows:
                    if r[at] is not None and r[at] < k and (who == "both" or r[1] == who):
                        by[r[0]][r[at]] = r[4] >= .5
                n = sum(len(v) for v in by.values())
                full = sum(min(k, m) for m in {r[0]: r[6] for r in rows if who == "both" or r[1] == who}.values())
                cells.append(f"{side} {100 * np.mean([np.mean(list(v.values())) for v in by.values()]) if by else 0:5.1f} % useful of {n:4} judged ({100 * n / max(1, full):3.0f} % of the first {k}), {sum(sum(v.values()) for v in by.values()):3} useful")
            print(f"{who:6} first {k:2}: " + " | ".join(cells))


if __name__ == "__main__":
    main()
