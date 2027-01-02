#!/usr/bin/env python3
"""One table for several histories, from what `history.py` and `batches.py score` wrote.

    python3 bench/v5/across.py <replay folder>…

Announcements are named "at the time" when the hook refused or `check` alerted with the right function. The interval of a total draws whole
repositories again, not cases: those of one repository are alike.
"""
import json
import random
import sys
from pathlib import Path

PARTS = (("copies of 3 lines or more", "copies, code of 3 lines or more"), ("copies of 1 or 2 lines", "copies, code of 1 or 2 lines"), ("repaired later", "repaired later, code in languages read"))


def interval(pairs, draws=4000):
    """95 % of the shares found when repositories are drawn again, with a fixed seed."""
    rng, found = random.Random(5), []
    for _ in range(draws):
        some = [rng.choice(pairs) for _ in pairs]
        total = sum(t for _, t in some)
        if total:
            found.append(sum(n for n, _ in some) / total)
    found.sort()
    return found[int(0.025 * len(found))], found[int(0.975 * len(found)) - 1]


def main():
    folders = [Path(a) for a in sys.argv[1:]]
    if not folders:
        sys.exit(__doc__)
    titles = [t for t, _ in PARTS]
    print("| Repository | Commits | " + " | ".join(titles) + " | Alerts and refusals for 100 commits | Notes | Judged reuse by all |")
    print("|---" * (len(titles) + 6) + "|")
    sums = [[] for _ in PARTS]
    judged = []
    for folder in folders:
        s = json.loads((folder / "summary.json").read_text())
        cells = []
        for kept, (_, key) in zip(sums, PARTS):
            v = s["truth"].get(key, {"cases": 0})
            named = v["announced (either)"]["right function"] if v["cases"] else 0
            kept.append((named, v["cases"]))
            cells.append(f"{named}/{v['cases']}")
        a, n = s["announcements"]["check or refusal, code"], s["announcements"]["notes of the hook, code"]
        verdicts = folder / "verdicts.json"
        said = json.loads(verdicts.read_text()).get("announced") if verdicts.exists() else None
        if said:
            judged.append((said["every judge"], said["read by all"]))
        print(f"| {folder.parent.name} | {s['commits']} | " + " | ".join(cells) + f" | {a['per 100 commits']} ± {a['standard error']} | {n['per 100 commits']} | "
              + (f"{said['every judge']}/{said['read by all']}" if said else "") + " |")
    for title, rows in [*zip(titles, sums), ("announcements judged reuse by every judge", judged)]:
        rows = [r for r in rows if r[1]]
        if rows:
            low, high = interval(rows)
            named, total = sum(n for n, _ in rows), sum(t for _, t in rows)
            print(f"\n{title}: {named}/{total} = {100 * named / total:.0f} %, {100 * low:.0f} to {100 * high:.0f} % over {len(rows)} repositories")


if __name__ == "__main__":
    main()
