"""Do two builds of `sci` give the same answers, calls aside?

    python3 same_answers.py <repositories> <sci before> <sci after> <work> [--each 2]

<repositories> holds dev/ and sealed/ (`corpus.py fetch`). In each language and half, <--each> repositories: the smallest, the
next ones evenly in size. Asked of a copy: index, duplicates (all), slow (all), four requests in words, then for
four files spread over the project: the file as a draft, and written under another name through the hook; at the end
`check` on four files copied. Exit code and answer are compared whole, times aside. Prints counts only; what differs
stays in <work>/apart.jsonl, not for publication where the half is sealed.
"""
import argparse, collections, json, os, pathlib, re, shutil, subprocess, tempfile

LANGS = ["python", "typescript", "javascript", "go", "rust", "c", "cpp", "csharp", "ruby", "php"]
ENDS = {".py", ".js", ".ts", ".tsx", ".go", ".rs", ".c", ".h", ".cc", ".cpp", ".hpp", ".cs", ".rb", ".php"}
WORDS = ["read a file line by line", "split a list into chunks", "format a date", "parse the configuration"]


def timeless(x):
    if isinstance(x, dict):
        return {k: timeless(v) for k, v in x.items() if k not in ("ms", "took", "seconds")}
    return [timeless(v) for v in x] if isinstance(x, list) else x


def answers(sci, repo, scratch):
    # The path of the copy is the same for both builds, so that nothing depends on it.
    root, cache = scratch / "project", scratch / "cache"
    for d in (root, cache):
        shutil.rmtree(d, ignore_errors=True)
    shutil.copytree(repo, root, symlinks=True)
    shutil.rmtree(root / ".git", ignore_errors=True)
    env = {**os.environ, "HOME": str(scratch), "XDG_CACHE_HOME": str(cache)}

    def ask(what, *args, stdin=None):
        p = subprocess.run([str(sci), "--repo", str(root), *map(str, args)], input=stdin, capture_output=True, text=True, errors="replace", env=env, timeout=900)
        try:
            text = timeless(json.loads(p.stdout))
        except ValueError:
            text = p.stdout
        said.append((what, p.returncode, text))

    said = []
    files = [f for f in sorted(root.rglob("*")) if f.is_file() and not f.is_symlink() and f.suffix in ENDS and 400 < f.stat().st_size < 60_000]
    files = files[:: max(1, len(files) // 4)][:4]
    ask("index", "index", "--json")
    ask("duplicates", "duplicates", "--json", "--all")
    ask("slow", "slow", "--json", "--all")
    for words in WORDS:
        ask("find, words", "find", words, "--json")
    for f in files:
        name = f.relative_to(root)
        ask("find, a draft", "find", "--code", f, "--path", name, "--json")
        call = {"session_id": str(name), "cwd": str(root), "tool_name": "Write", "tool_input": {"file_path": str(f.with_name(f"new_{f.name}")), "content": f.read_text(errors="replace")}}
        ask("hook", "hook", stdin=json.dumps(call))
    git = ["git", "-C", str(root), "-c", "user.name=t", "-c", "user.email=t@t"]
    for args in (["init", "-q"], ["add", "-Af"], ["commit", "-qm", "one"]):
        subprocess.run([*git, *args], check=True, capture_output=True)
    for f in files:
        f.with_name(f"again_{f.name}").write_bytes(f.read_bytes())
    ask("check", "check", "--json")
    return said


def main():
    p = argparse.ArgumentParser()
    for name in ("repositories", "before", "after", "work"):
        p.add_argument(name, type=lambda s: pathlib.Path(s).resolve())
    p.add_argument("--each", type=int, default=2)
    args = p.parse_args()
    args.work.mkdir(exist_ok=True)
    total, repositories = collections.defaultdict(collections.Counter), 0
    with open(args.work / "apart.jsonl", "w") as apart:
        for lang in LANGS:
            for half in ("dev", "sealed"):
                size = lambda r: sum(f.stat().st_size for f in r.rglob("*") if f.is_file() and f.suffix in ENDS)
                repos = sorted((args.repositories / half / lang).iterdir(), key=size)
                here = collections.Counter()
                for repo in repos[: 2 * args.each : 2]:
                    repositories += 1
                    with tempfile.TemporaryDirectory(dir=args.work) as d:
                        old, new = (answers(sci, repo, pathlib.Path(d)) for sci in (args.before, args.after))
                    for (what, *a), (_, *b) in zip(old, new, strict=True):
                        same = a == b
                        total[what]["same" if same else "other"] += 1
                        here["same" if same else "other"] += 1
                        if not same:
                            apart.write(json.dumps({"half": half, "lang": lang, "repo": repo.name, "what": what, "before": a, "after": b}) + "\n")
                print(lang, half, dict(here), flush=True)
    (args.work / "answers.json").write_text(json.dumps({"repositories": repositories, "answers": total}, indent=1) + "\n")
    print(repositories, {k: dict(v) for k, v in total.items()})


main()
