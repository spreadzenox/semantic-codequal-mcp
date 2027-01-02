"""unused_java.py: Java repositories nobody has read, to judge `sci unused` once its faults are mended.

Rules, written on 2026-12-28 before the search and before the commit that is judged was frozen:
- Query: language:"Java", created from 2026-01-01 to 2026-12-01 by windows of two months, pushed after 2026-06-28 (six
  months), size:300..80000 (kB), fork:false, archived:false, in the bands of stars of agents.py, five pages at most each.
- Licence: one of LICENCES below, which all allow to read and to copy.
- Written by agents, as agents.py says it for the pool: at least 60 % of the last 100 commits, merges and bots left out,
  are signed by a coding agent, over at least 40 commits.
- Refused: what the pool, the corpus, the tasks or an audit holds, and what fresh.py refuses (the sealed lists). The
  number refused is said, never a name. One repository for each owner.
- Order: that of a hash of the name (`java-unused:` before it), never that of stars.
- Taken: the first 20 in this order. If they give fewer than 40 answers, the next ones in the same order until there are
  40; no repository is left out for what its answers are. A repository that cannot be cloned or read in 15 minutes falls.
- Answers: those shown by default in files of Java, 3 at most from one repository, in the order of the hash of their place.
- The code of sci is frozen before the draw. Nothing of the repositories is executed. The answers are read by somebody who
  did not mend the faults. Java speaks if at least 36 of the 40 are right; else it ships silent, with both figures.

Result of this first draw, 2026-12-28 (sci at 0e597d0, 23 repositories): 30 right of 40 for the first reader. Java ships silent.
The 10 wrong ones are all in 4 repositories, mods of Minecraft; the 28 answers of the 12 others, some of them mods too, are right.

Second draw, rules written on 2026-12-29 before the list and before any copy was made; the program is frozen at the commit that
holds this text, where Java speaks (its parent keeps it silent). Nothing of sci is mended between the list and the answers.
- Repositories: the lines of pool3.jsonl whose language is Java, less those that any list of the teams names (of the draws of
  unused code, of audits, of fixes, of the first draw here: 16 of 33). The other 17 in the order of sha256("java-unused2:" + name);
  the first 14. If they give fewer than 40 removals, the next ones one by one until there are 40. One without removals, that
  cannot be copied or read stays in the count and is said.
- Removals: what `sci unused --patch` takes out of files of Java, asked as trim/ask.py does it: 12 a repository at most, in the
  order of its hash, all of them read. Small ones (a constant, an accessor) are in it, unlike in the first draw.
- Bar: at least 90 % "should go" for Claude Sonnet, then for Codex if Sonnet's passes. "Cannot tell" counts against sci. The mean by
  repository is told beside it and decides nothing. Under the bar for either, Java ships silent, and both draws are told.
- The 37 repositories of the first list that were not taken are left for another day.

  python3 unused_java.py search <folder of sci-v5> > java.txt      name__of__folder owner/name commit, in the order
"""
import hashlib, json, re, subprocess, sys, time
from pathlib import Path

from agents import BANDS, BOT, SIGN, gh

LICENCES = {"mit", "apache-2.0", "bsd-2-clause", "bsd-3-clause", "0bsd", "isc", "gpl-2.0", "gpl-3.0", "agpl-3.0", "lgpl-2.1", "lgpl-3.0", "mpl-2.0", "epl-2.0", "unlicense", "cc0-1.0", "bsl-1.0", "zlib"}
WINDOWS = [("2026-01-01", "2026-02-28"), ("2026-03-01", "2026-04-30"), ("2026-05-01", "2026-06-30"), ("2026-07-01", "2026-08-31"), ("2026-09-01", "2026-10-31"), ("2026-11-01", "2026-12-01")]


def order(name):
    return hashlib.sha256(("java-unused:" + name).encode()).hexdigest()


def candidates():
    names = set()
    for band in BANDS:
        for since, until in WINDOWS:
            q = f'language:"Java" stars:{band} created:{since}..{until} pushed:>2026-06-28 size:300..80000 fork:false archived:false'
            for page in range(1, 6):
                d = gh("-X", "GET", "search/repositories", "-f", "q=" + q, "-f", "sort=updated", "-f", "per_page=100", "-f", f"page={page}")
                time.sleep(2.2)
                items = (d or {}).get("items", [])
                names |= {r["full_name"] for r in items if (r.get("license") or {}).get("key") in LICENCES}
                if len(items) < 100:
                    break
    return names


def signed(names):
    """`(name, commit)` of those written by agents."""
    for i in range(0, len(names), 15):
        part = names[i:i + 15]
        q = "query{" + " ".join(
            f'r{k}:repository(owner:"{n.split("/")[0]}",name:"{n.split("/")[1]}"){{defaultBranchRef{{target{{... on Commit{{oid history(first:100){{nodes{{message author{{name}} parents{{totalCount}}}}}}}}}}}}}}'
            for k, n in enumerate(part)) + "}"
        d = gh("graphql", "-f", "query=" + q)
        for k, n in enumerate(part):
            try:
                t = d["data"][f"r{k}"]["defaultBranchRef"]["target"]
            except (TypeError, KeyError):
                continue
            c = [x for x in t["history"]["nodes"] if x["parents"]["totalCount"] < 2 and not BOT.search((x["author"] or {}).get("name") or "")]
            if len(c) >= 40 and sum(bool(SIGN.search(x["message"])) for x in c) >= .6 * len(c):
                yield n, t["oid"]


def main(home, most=60):
    here = Path(__file__).parent
    lists = [home / "pool.jsonl", home / "audited.json", here / "corpus.json", here / "tasks/chosen.json", here / "../v4/corpus.json"]
    held = {n.lower() for f in lists for n in re.findall(r"[\w.-]+/[\w.-]+", f.read_text().replace("__", "/"))}
    found = sorted(candidates(), key=order)
    left = [n for n in found if n.lower() not in held]
    said = subprocess.run([sys.executable, str(home / "hostile/fresh.py"), *left], capture_output=True, text=True).stdout
    fresh = {line.rsplit(" ", 1)[0] for line in said.splitlines() if line.endswith(" yes")}
    kept = [n for n in left if n in fresh]
    print(f"{len(found)} found, {len(found) - len(left)} held by a list, {len(left) - len(kept)} refused by fresh.py", file=sys.stderr)
    owners, drawn = set(), 0
    for name, commit in signed(kept):
        owner = name.split("/")[0]
        if owner in owners:
            continue
        owners.add(owner)
        print(name.replace("/", "__"), name, commit, flush=True)
        drawn += 1
        if drawn == most:
            break
    print(drawn, "drawn", file=sys.stderr)


if __name__ == "__main__":
    main(Path(sys.argv[2]).expanduser())
