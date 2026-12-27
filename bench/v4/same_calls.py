"""Does another build resolve the calls of the 200 repositories in the same way? Call by call.

    python3 same_calls.py <repositories> <resolve_bench before> <resolve_bench after> <work> [--langs rust typescript] [--halves dev sealed]

<repositories> is what `corpus.py fetch` makes. A call is the same when its answer, what it rests on, its targets, the
likely one and the reason of no answer are. Prints and keeps counts only in <work>/same.json; the calls that differ, with
their place, stay in <work>/<half>-<language>.jsonl on this machine: those of the sealed half are not for publication.
A repository already compared is not asked again.
"""
import argparse, collections, json, pathlib, shutil, subprocess, time

HERE = pathlib.Path(__file__).resolve().parent
LANGS = ["python", "typescript", "javascript", "go", "rust", "c", "cpp", "csharp", "ruby", "php"]
SAID = ["answer", "basis", "targets", "likely", "why", "observed", "callee", "name"]


def calls(program, lang, repo, to, most):
    """{place of the call: what is said}, or why there is none; and the seconds."""
    shutil.rmtree(to, ignore_errors=True)
    to.mkdir(parents=True)
    start = time.time()
    try:
        p = subprocess.run([program, "--lang", lang, "--dump", f"{to}/{{}}.jsonl", repo], capture_output=True, timeout=most)
    except subprocess.TimeoutExpired:
        return "never ends", most
    took = round(time.time() - start, 1)
    if p.returncode:
        return "crash" if p.returncode == 101 else f"exit {p.returncode}", took
    found = {}
    for file in to.iterdir():
        for line in file.open():
            row = json.loads(line)
            # Two calls may have one place: a chain written by a macro.
            key, n = (row["path"], *row["bytes"]), 0
            while (*key, n) in found:
                n += 1
            found[(*key, n)] = {k: row.get(k) for k in SAID}
    return found, took


def main():
    a = argparse.ArgumentParser()
    for name in ("repositories", "before", "after", "work"):
        a.add_argument(name, type=lambda p: pathlib.Path(p).resolve())
    a.add_argument("--langs", nargs="+", default=LANGS)
    a.add_argument("--halves", nargs="+", default=["dev", "sealed"])
    a.add_argument("--most", type=int, default=1200)
    args = a.parse_args()
    args.work.mkdir(exist_ok=True)
    corpus, at = json.loads((HERE / "corpus.json").read_text()), args.work / "each.json"
    each = json.loads(at.read_text()) if at.exists() else {}
    for lang in args.langs:
        for half in args.halves:
            for repo in sorted(r["repo"].replace("/", "__") for r in corpus[lang] if r["split"] == half):
                key = f"{half}/{lang}/{repo}"
                if key in each:
                    continue
                old, before = calls(args.before, lang, args.repositories / key, args.work / "dump", args.most)
                new, after = calls(args.after, lang, args.repositories / key, args.work / "dump", args.most)
                row = {"seconds": [before, after], "ended": [x if isinstance(x, str) else "well" for x in (old, new)]}
                if row["ended"] == ["well", "well"]:
                    other = [k for k in old if k in new and old[k] != new[k]]
                    row |= {"calls": len(old), "gone": len(old.keys() - new.keys()), "come": len(new.keys() - old.keys()), "other": len(other),
                            "how": collections.Counter(f"{old[k]['answer']} -> {new[k]['answer']}" for k in other)}
                    with open(args.work / f"{half}-{lang}.jsonl", "a") as f:
                        for k in other[:200]:
                            f.write(json.dumps({"repo": repo, "at": k, "before": old[k], "after": new[k]}) + "\n")
                elif not isinstance(new, str):
                    row["calls"] = len(new)
                each[key] = row
                at.write_text(json.dumps(each))
            rows = [v for k, v in each.items() if k.startswith(f"{half}/{lang}/")]
            both = [r for r in rows if r["ended"] == ["well", "well"]]
            print(lang, half, json.dumps({"repositories": len(rows), "compared": len(both), "calls": sum(r["calls"] for r in both), "other": sum(r["other"] for r in both),
                "gone": sum(r["gone"] for r in both), "come": sum(r["come"] for r in both), "not compared": [r["ended"] for r in rows if r not in both],
                "seconds": [round(sum(r["seconds"][i] for r in both)) for i in (0, 1)]}), flush=True)
    shutil.rmtree(args.work / "dump", ignore_errors=True)
    total = {}
    for key, r in each.items():
        half, lang, _ = key.split("/")
        t = total.setdefault(lang, {}).setdefault(half, collections.Counter())
        t["repositories"] += 1
        for k in ("calls", "other", "gone", "come"):
            t[k] += r.get(k, 0)
        for i, when in enumerate(("before", "after")):
            if r["ended"][i] != "well":
                t[f"{when}: {r['ended'][i]}"] += 1
    (args.work / "same.json").write_text(json.dumps(total, indent=1) + "\n")


if __name__ == "__main__":
    main()
