#!/usr/bin/env python3
"""Replays the real history of a repository and tells what was written again although it existed, what sci would
have said at that moment, and how often it would have spoken.

    python3 bench/v5/history.py <git folder> --sci <program> --out <folder> [--skip <folder of the repository>]… [--fetch]

The truth comes from the history, not from a model nor from sci: functions added with the body, up to renaming, of one that
was there (`copy`), and functions added that a later commit replaced by, or merged with, one that was there (`repaired`).

The git folder needs no checkout; a clone made with `--filter=blob:none --no-checkout` is enough with `--fetch`, which
brings the sources only. Nothing is ever pushed. An interrupted run goes on when started again. Needs the packages of
`bench/v5/requirements.txt`. What it writes in <folder>:

    summary.json, report.md     the figures
    curve.csv                   duplicates and slow places over the life of the repository
    truth/copies.jsonl, truth/repairs.jsonl       each case, with what sci said
    jury/*.jsonl                pairs to be read, in the form of `bench/v4/jury.py`; what must stay hidden from it is in `key/`
    share/*.jsonl               what other benches can learn from the same history (see `share/README.md`)
"""
import argparse
import hashlib
import json
import pickle
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path

from past import lineage, repo, results
from past.replay import Replay

HERE = Path(__file__).resolve().parent
SHARE = """# What one history teaches other benches

Every place is `{id, path, name, lines}` at the commit of its row (`at`: its number on the main line, from 0; `id`: the function, the same from
its first commit to its last, through moves and renames). `test`: test code. Texts are read with `git show <commit>:<path>`.

- `pairs.jsonl`: every two functions alike (`close`: share of three-token runs in common, 0.5 at least), from `since` to `until`. `together`: commits that
  changed both; `weight`: the same, each counted as one over the functions it touched; `a_alone`, `b_alone`; `caught_up`: one changed, then the other came
  closer again; `merged`: the history ended up with one of them.
- `together.jsonl`: functions of any likeness changed at once by three commits or more that touch 12 functions at most.
- `corrections.jsonl`: small edits of one function, when another held the very lines replaced. `outcome`: `corrected together`, `corrected later`
  (forgotten, then done: `then`), `sibling removed`, `still without it`. `close`: how alike the two functions were; under 0.5 the lines held in
  common are often a mere idiom, the more so when many functions hold them (`held_by`). `subject_says_fix`: the message of the commit speaks of a correction.
- `removed.jsonl`: functions removed; how often their name was still written elsewhere just before (0 in code: nothing used them); `came_back`.
- `unused.jsonl`: every 200 commits, the functions whose name is written nowhere else in the code, and what became of them: `removed`, `removed, then back`,
  `used later`, `still there` (no answer). Reads source files only: a name used from a page or a manifest is not seen.
"""


def read(args, log):
    """The history, read once for each repository and each version of this reader."""
    r = repo.Repo(args.repository, args.skip)
    commits = r.commits(args.last)
    if args.fetch:
        log(f"{r.fetch(commits)} missing blobs fetched")
    code = b"".join((HERE / "past" / f"{m}.py").read_bytes() for m in ("source", "repo", "lineage"))
    mark = hashlib.sha256(json.dumps([commits[-1][0], sorted(args.skip), args.least]).encode() + code).hexdigest()
    kept = args.out / "past.pickle"
    if kept.exists():
        with kept.open("rb") as f:
            if pickle.load(f) == mark:
                past = pickle.load(f)
                past.repo = r
                return past
    past = lineage.Past(r, commits, args.least, log)
    past.repo = None
    with kept.open("wb") as f:
        pickle.dump(mark, f)
        pickle.dump(past, f)
    past.repo = r
    return past


def share(count, total):
    return f"{count}/{total}" + (f" ({100 * count / total:.0f} %)" if total else "")


def heard(cases):
    """How many were announced, by each way, with the right partner and with any."""
    out = {"cases": len(cases)}
    for name, ways in (("refused by the hook", {"refused"}), ("alert of check", {"check"}), ("announced (either)", {"refused", "check"}),
                       ("announced or noted", {"refused", "check", "noted"}), ("named when the request came", {"listed"}), ("said before writing", {"listed", "refused"})):
        out[name] = {"right function": sum(any(c["said"].get(w) == "right" for w in ways) for c in cases), "any function": sum(bool(ways & c["said"].keys()) for c in cases)}
    return out


def rate(res, ways, test, population, commits):
    """Announcements for 100 commits, and its standard error: over all commits, or those drawn."""
    drawn = res.sample if res.sample is not None else range(commits)
    counts = [len({(a["path"], a["name"], a["new"]) for a in res.said.get(at, ()) if a["way"] in ways and a["test"] == test and not a["whole"]}) for at in drawn]
    mean = sum(counts) / len(counts)
    share = 100 * (population / commits if res.sample is not None else 1)
    return round(share * mean, 1), round(share * (sum((c - mean) ** 2 for c in counts) / max(1, len(counts) - 1) / len(counts)) ** 0.5, 1)


def tall(case):
    """Three lines or more: under that, sci does not interrupt."""
    return case["new"]["lines"][1] - case["new"]["lines"][0] >= 2


def counts(case):
    """Code that could have called what it repeats, in a language read; a file copied whole is told apart."""
    return case["read"] and not (case["test"] or case["only_in_tests"] or case["with_its_file"])


def figures(res, copies, repairs, rows, population):
    commits = len(rows)
    both = {c["new"]["id"]: c for c in [*copies, *repairs]}
    union = [both[k] for k in sorted(both)]
    out = {"commits": commits, "commits that touch a function": sum(n > 0 for n in res.past.touched), "commits checked": sum(r["check"] is not None for r in rows),
           "languages this sci reads": sorted(res.languages), "functions added": dict(Counter(("test" if x.test else "code") for x in res.lives)),
           "functions added by language": dict(Counter(x.language for x in res.lives if not x.test)),
           "failures": {"check": sum(bool((r["check"] or {}).get("failed")) for r in rows), "hook": sum(bool(h.get("failed")) for r in rows for h in r["hook"]), "hook calls": sum(len(r["hook"]) for r in rows),
                        "hook calls short of time": sum(bool(h.get("late") or h.get("cut")) for r in rows for h in r["hook"])}}
    out["truth"] = {f"{name}, {what}": heard([c for c in cases if keep(c)])
                    for name, cases in (("copies", copies), ("repaired later", repairs), ("both", union))
                    for what, keep in (("code in languages read", counts),
                                       ("code of 3 lines or more", lambda c: counts(c) and tall(c)),
                                       ("code of 1 or 2 lines", lambda c: counts(c) and not tall(c)),
                                       ("code, copied with its whole file", lambda c: not c["test"] and c["read"] and c["with_its_file"]),
                                       ("code, of a function of the tests", lambda c: not c["test"] and c["read"] and c["only_in_tests"]), ("tests in languages read", lambda c: c["test"] and c["read"]),
                                       ("languages not read", lambda c: not c["read"]))
                    if res.sample is None or what.startswith("code")}  # a quick replay asks nothing about the others
    said = [(at, a) for at, s in res.said.items() if res.sample is None or at in res.sample for a in s]
    true = {(c["at"], c["new"]["id"]) for c in union}
    out["announcements"] = {}
    for name, ways, test in (("alerts of check, code", {"check"}, False), ("alerts of check, tests", {"check"}, True), ("refusals of the hook, code", {"refused"}, False),
                             ("refusals of the hook, tests", {"refused"}, True), ("notes, code", {"noted"}, False), ("check or refusal, code", {"check", "refused"}, False)):
        mine = {(at, a["path"], a["name"], a["new"]): a for at, a in said if a["way"] in ways and a["test"] == test and not a["whole"]}
        per = rate(res, ways, test, population, commits)
        out["announcements"][name] = {"number": len(mine), "per 100 commits": per[0], "standard error": per[1], "commits with one": len({k[0] for k in mine}),
                                      "in files copied whole": sum(a["way"] in ways and a["test"] == test and a["whole"] for _, a in said), "proved by the history": sum((k[0], a["new"]) in true for k, a in mine.items())}
    seconds = Counter()
    for r in rows:
        seconds.update(r["seconds"])
    out["seconds of sci"] = {k: round(v) for k, v in seconds.items()}
    return out


def report(out, name, summary, sci):
    s, lines = summary, []
    say = lines.append
    say(f"# History of {name}, replayed with `{sci}`\n")
    say(f"{s['commits']} commits of the main line, {s['commits that touch a function']} touch a function, sci was asked about {s['commits checked']} that add or change one it reads. Functions added: {s['functions added']}.")
    say(f"Read by this sci: {', '.join(s['languages this sci reads'])}. Failures: {s['failures']}.\n")
    say("## Written again although it existed: was it said at the time?\n")
    say("| Truth | Cases | Refused by the hook | Alert of `check` | Either | Either, or a note |\n|---|---|---|---|---|---|")
    for k, v in s["truth"].items():
        if v["cases"]:
            cell = [f"{share(v[w]['right function'], v['cases'])}, any {v[w]['any function']}" for w in ("refused by the hook", "alert of check", "announced (either)", "announced or noted")]
            say(f"| {k} | {v['cases']} | " + " | ".join(cell) + " |")
    say("\nFirst figure: naming the right function; `any`: naming any function for that one.\n\n## How often it speaks\n")
    say("| | Number | For 100 commits | Commits with one | Proved by the history alone | Besides, in files copied whole |\n|---|---|---|---|---|---|")
    for k, v in s["announcements"].items():
        say(f"| {k} | {v['number']} | {v['per 100 commits']} ± {v['standard error']} | {v['commits with one']} | {v['proved by the history']} | {v['in files copied whole']} |")
    say("\nWhat the history proves is a floor, not a precision: the others are for the jury (`jury/`).\n")
    if s["ration"]:
        say("## One message for ten commits\n\n" + ", ".join(f"{k}: {v}" for k, v in s["ration"].items()) + ".\n")
    say("## For the jury and the other benches\n")
    for k, v in s["files"].items():
        say(f"- `{k}`: {v}")
    say(f"\nSeconds of sci: {s['seconds of sci']}.")
    (out / "report.md").write_text("\n".join(lines) + "\n")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("repository", type=Path)
    p.add_argument("--sci", required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--name", help="name of the repository in the files written; that of the folder otherwise")
    p.add_argument("--skip", action="append", default=[], help="a folder never read, wherever it is")
    p.add_argument("--last", help="stop at this commit")
    p.add_argument("--fetch", action="store_true")
    p.add_argument("--every", type=int, default=25, help="commits between two points of the curve")
    p.add_argument("--quick", type=int, metavar="N", help="ask sci only about the commits that write again what exists, and N others drawn at random; code only, no ration")
    p.add_argument("--as-installed", action="store_true", help="leave the hook its 500 ms, and count the calls that did not have the time; the figures then depend on the machine")
    p.add_argument("--least", type=int, default=20, help="tokens of the smallest body that counts")
    p.add_argument("--seed", default="sci-v5-history")
    args = p.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    start = time.monotonic()
    log = lambda text: print(f"{time.monotonic() - start:6.0f} s  {text}", file=sys.stderr, flush=True)
    past = read(args, log)
    log(f"{len(past.lives)} functions followed over {len(past.commits)} commits")
    out = args.out / hashlib.sha256(Path(args.sci).read_bytes()).hexdigest()[:12]  # another program starts again on the same reading
    out.mkdir(exist_ok=True)
    languages = results.reads(str(Path(args.sci).resolve()), out)
    where = [set() for _ in past.commits]
    for life in past.lives:
        before = None
        for at, f in life.versions:
            if f.body is not before and lineage.source.language(f.path) in languages:
                where[at].add(f.path)
            before = f.body
    sample = asked = population = None
    if args.quick:
        out = out.with_name(f"{out.name}-quick{args.quick}")
        sample, proved, population = results.drawn(past, where, args.seed, args.quick, languages)
        asked = sample | proved
        log(f"{len(asked)} commits asked about: {len(proved)} write again what exists, {len(sample)} drawn from {population}")
    if args.as_installed:
        out = out.with_name(f"{out.name}-as-installed")
    Replay(past.repo, args.sci, out, args.as_installed).run(past.commits, where, args.every, log, asked)
    rows = [json.loads(line) for line in (out / "raw.jsonl").open()]
    name = args.name or args.repository.resolve().name
    res = results.Results(past, rows, name, args.seed, languages, sample)
    copies, repairs = res.truth()
    summary = figures(res, copies, repairs, rows, population)
    results.dump(out / "truth/copies.jsonl", copies)
    results.dump(out / "truth/repairs.jsonl", repairs)
    files = summary["files"] = {}

    def give(path, content, about):
        content = list(content)
        results.dump(out / path, content)
        files[path] = f"{len(content)} {about}"

    for label, ways, count in (("announced", {"check", "refused"}, 100), ("noted", {"noted"}, 50)):
        pairs, key, pool = res.draw(ways, count, label)
        give(f"jury/{label}.jsonl", pairs, f"announcements in code drawn from {pool}")
        results.dump(out / f"key/{label}.jsonl", key)
    give("jury/copies.jsonl", [res.pair(c["at"], res.side(c["at"], c["new"]["id"], {}), res.side(c["at"], c["existing"]["id"], {})) for c in copies
                               if counts(c)], "copies in code: worth a call?")
    give("jury/repairs.jsonl", [res.pair(r["at"], res.side(r["at"], r["new"]["id"], {}), res.side(r["at"], r["existing"]["id"], {})) for r in repairs if not r["test"]],
         "repairs read in the history: were they the same job?")
    cards, pairs, key, pool = res.neighbours(150)
    results.dump(out / "key/others.jsonl", key)
    give("jury/others.jsonl", cards, f"functions added that the history does not call copies, drawn from {pool}, with the nearest that existed")
    give("jury/others-pairs.jsonl", pairs, "pairs of the same, for `jury.py --ask reuse`")
    summary["ration"] = {}
    if not args.quick:
        messages, pairs, summary["ration"] = res.ration(copies, repairs)
        give("jury/ration.jsonl", pairs, "messages said when one is allowed for ten commits")
        results.dump(out / "key/ration.jsonl", messages)
    give("share/pairs.jsonl", res.follow_pairs(), "pairs of functions alike, followed")
    give("share/together.jsonl", res.changed_together(), "pairs changed at once three times or more")
    corrections = list(res.corrections())
    give("share/corrections.jsonl", corrections, f"small edits whose lines another function held: {dict(Counter(c['outcome'] for c in corrections if not c['test']))} in code")
    removals = list(res.removals())
    give("share/removed.jsonl", removals, f"functions removed, {sum(bool(r['came_back']) for r in removals)} came back")
    unused = list(res.never_called())
    give("share/unused.jsonl", unused, f"functions listed as unused: {dict(Counter(u['outcome'] for u in unused))}")
    (out / "share/README.md").write_text(SHARE)
    res.curve(out / "curve.csv")
    (out / "summary.json").write_text(json.dumps(summary, indent=1, ensure_ascii=False) + "\n")
    report(out, name, summary, subprocess.run([args.sci, "--version"], capture_output=True, text=True).stdout.strip())
    log(f"written in {out}")


if __name__ == "__main__":
    main()
