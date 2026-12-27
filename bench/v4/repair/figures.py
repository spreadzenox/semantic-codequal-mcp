#!/usr/bin/env python3
"""The figures of one series, from what `measure.py` wrote for each repository.

    figures.py <folder of the artifacts> <results.json>

Right / covered, by language and in all, with the range at 95 % when whole
repositories are drawn again, for `--all` and for what is told without it.
"""
import collections, json, pathlib, random, sys

TURNS = 10_000


def counts(fixes):
    c = [f for f in fixes if f["covered"]]
    return {"proposed": len(fixes), "covered": len(c), "right": sum(f["passed"] for f in c), "refused": sum(not f["passed"] for f in c),
            "not covered": len(fixes) - len(c), "not covered and failing": sum(not f["passed"] for f in fixes if not f["covered"])}


def spread(rows):
    """Range at 95 % of the share, whole repositories drawn again."""
    chance, shares = random.Random(5), []
    for _ in range(TURNS):
        some = chance.choices(rows, k=len(rows))
        covered = sum(r["covered"] for r in some)
        if covered:
            shares.append(sum(r["right"] for r in some) / covered)
    shares.sort()
    return [round(shares[int(len(shares) * q)], 3) for q in (0.025, 0.975)] if shares else None


def table(repos, told, how):
    rows = [{"repo": o["repo"], "lang": o["lang"], **counts([f for f in o["fixes"] if told(f)]), "together": o[how], "lines less": o[how + "_lines"], "lines": o["lines"] or 0} for o in repos]
    groups = collections.defaultdict(list)
    for r in rows:
        groups[r["lang"]].append(r)
    out = {}
    for name, some in [*sorted(groups.items()), ("all", rows)]:
        sums = {k: sum(r[k] for r in some) for k in ("proposed", "covered", "right", "refused", "not covered", "not covered and failing", "lines less", "lines")}
        shares = [r["right"] / r["covered"] for r in some if r["covered"]]
        out[name] = {"repositories": len(some), **sums, "together pass": sum(r["together"] is True for r in some), "together fail": sum(r["together"] is False for r in some),
                     "share": round(sums["right"] / sums["covered"], 3) if sums["covered"] else None, "range": spread(some) if name == "all" else None,
                     "mean of repositories": round(sum(shares) / len(shares), 3) if shares else None}
    return out, rows


def main(folder, into):
    files = sorted({*pathlib.Path(folder).glob("*.json"), *pathlib.Path(folder).glob("*/*__*.json")})
    repos = [json.loads(f.read_text()) for f in files]
    result = {}
    for name, told, how in (("sci fix --all", lambda f: True, "every"), ("sci fix", lambda f: f["likely"], "all")):
        result[name], rows = table(repos, told, how)
        print(f"{name}\n{'':12}" + " ".join(f"{k:>10}" for k in ("repos", "proposed", "covered", "right", "refused", "uncovered", "share", "together", "apart", "lines less", "of lines")))
        for lang, t in result[name].items():
            print(f"{lang:12}" + " ".join(f"{str(t[k]):>10}" for k in ("repositories", "proposed", "covered", "right", "refused", "not covered", "share", "together pass", "together fail", "lines less", "lines")), t["range"] or "", f"mean of repositories {t['mean of repositories']}" if lang == "all" else "")
        if how == "every":
            result["repositories"] = rows
    result["passed at the second try"] = {o["repo"]: o["unsteady"] for o in repos if o.get("unsteady")}
    result["refused"] = [{"repo": o["repo"], "n": f["n"], "kind": f["kind"], "why": f["why"], "covered": f["covered"], "likely": f["likely"]} for o in repos for f in o["fixes"] if not f["passed"]]
    pathlib.Path(into).write_text(json.dumps(result, indent=1) + "\n")


if __name__ == "__main__":
    main(*sys.argv[1:])
