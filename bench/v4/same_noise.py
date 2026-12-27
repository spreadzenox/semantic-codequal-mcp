"""Where two builds resolved some calls otherwise (`same_calls.py`): is it the build, or does the first one vary by itself?

    python3 same_noise.py <repositories> <resolve_bench before> <resolve_bench after> <work of same_calls.py> [--times 10]

Each repository with a difference is resolved <--times> times by each build. A call counts for the build only if none of the
answers of the second was ever given by the first (the order of several targets aside). Prints counts; the calls that count stay in <work>/really.jsonl.
"""
import argparse, collections, json, pathlib

import same_calls


def main():
    a = argparse.ArgumentParser()
    for name in ("repositories", "before", "after", "work"):
        a.add_argument(name, type=lambda p: pathlib.Path(p).resolve())
    a.add_argument("--times", type=int, default=10)
    args = a.parse_args()
    each, total = json.loads((args.work / "each.json").read_text()), {}
    flat = lambda said: json.dumps({**said, "targets": sorted(said["targets"], key=json.dumps)}, sort_keys=True)
    with open(args.work / "really.jsonl", "w") as out:
        for key, r in each.items():
            if not (r.get("other") or r.get("gone") or r.get("come")):
                continue
            half, lang, repo = key.split("/")
            given = []
            for program in (args.before, args.after):
                said = collections.defaultdict(set)
                for _ in range(args.times):
                    found, _took = same_calls.calls(program, lang, args.repositories / key, args.work / "dump", 1200)
                    for place, what in found.items():
                        said[place].add(flat(what))
                given.append(said)
            old, new = given
            really = [p for p in old.keys() | new.keys() if not old[p] & new[p]]
            t = total.setdefault(f"{lang} {half}", collections.Counter())
            t += collections.Counter({"repositories": 1, "calls": len(old), "differ in one run": r["other"] + r["gone"] + r["come"],
                                      "v4.0.0 varies by itself": sum(len(v) > 1 for v in old.values()), "after varies by itself": sum(len(v) > 1 for v in new.values()),
                                      "said by the second build only": sum(bool(new[p] - old[p]) for p in new), "never the same": len(really)})
            total[f"{lang} {half}"] = t
            for p in really:
                out.write(json.dumps({"at": key, "place": p, "before": sorted(old[p]), "after": sorted(new[p])}) + "\n")
            print(lang, half, dict(t), flush=True)
    (args.work / "noise.json").write_text(json.dumps(total, indent=1) + "\n")


main()
