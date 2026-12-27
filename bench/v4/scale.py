"""How sci holds on large repositories: time, memory and what a hook costs.

    scale.py <sci> <dev> <work> [size]... [--quick]

<dev> holds `<language>/<repository>`; the repositories measured are assembled
in <work> as one git tree: `10k`, `100k`, `1m` (the ten languages mixed in equal
parts), `cfamily` (C and C++, 1.1 M lines), one language
(`go`) and `all`. Everything runs on four
CPUs. One JSON line per measure.
"""
import json, os, random, re, resource, shutil, subprocess, sys, time
from pathlib import Path

EXT = {".py", ".pyi", ".ts", ".tsx", ".mts", ".js", ".jsx", ".mjs", ".go", ".rs", ".c", ".h", ".cc",
       ".cpp", ".cxx", ".hpp", ".cs", ".rb", ".php"}
CPUS = "0-3"
SIZES = {"10k": 1_000, "100k": 10_000, "1m": 100_000}


def sources(d):
    return sorted(p for p in d.rglob("*") if p.suffix in EXT and p.is_file() and not p.is_symlink()
                  and ".git" not in p.parts)


def lines(p):
    return p.read_bytes().count(b"\n")


def assemble(dev, out, size):
    if out.exists():
        return
    for lang in sorted(p for p in dev.iterdir() if p.is_dir()):
        if lang.name not in {"cfamily": ("c", "cpp")}.get(size, (size,)) and (size == "cfamily" or (dev / size).is_dir()):
            continue
        left = SIZES.get(size, 1 << 60)
        # The smallest repositories first; the last one is cut to size.
        for repo in sorted(lang.iterdir(), key=lambda r: (sum(p.stat().st_size for p in sources(r)), r.name)):
            for p in sources(repo):
                if left <= 0:
                    break
                to = out / lang.name / p.relative_to(lang)
                to.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(p, to)
                left -= lines(p)
    git = ["git", "-C", str(out), "-c", "user.name=t", "-c", "user.email=t@t"]
    for args in (["init", "-q"], ["add", "-Af"], ["commit", "-qm", "one"]):
        subprocess.run(git + args, check=True, stdout=subprocess.DEVNULL)


def run(sci, root, args, stdin=b""):
    """Seconds, peak MB, exit code and output of one command on four CPUs."""
    start = time.perf_counter()
    p = subprocess.Popen(["taskset", "-c", CPUS, sci, "--repo", str(root), *args], stdin=subprocess.PIPE,
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    p.stdin.write(stdin)
    p.stdin.close()
    out = p.stdout.read()
    err = p.stderr.read()
    _, status, usage = os.wait4(p.pid, 0)
    if status:
        print(err.decode()[-400:], file=sys.stderr)
    return time.perf_counter() - start, usage.ru_maxrss // 1024, status, out


def say(size, what, **values):
    print(json.dumps({"size": size, "what": what, **values}), flush=True)


STARTS = re.compile(r"^\s*(def |func |fn |pub fn |function |export function |public |private |static |async def )")


def calls(root, n, seed=7):
    """Requests and writes made of the project's own names and functions."""
    rng = random.Random(seed)
    files = [p for p in sources(root) if 2_000 < p.stat().st_size < 60_000]
    prompts, writes = [], []
    while len(writes) < n:
        a, b = rng.sample(files, 2)
        text = a.read_text(errors="replace").split("\n")
        starts = [i for i, l in enumerate(text) if STARTS.match(l)]
        same = [p for p in rng.sample(files, min(len(files), 400)) if p.suffix == a.suffix and p != a]
        if not starts or not same:
            continue
        at = rng.choice(starts)
        end = next((s for s in starts if s > at + 4), at + 40)
        piece = "\n".join(text[at:min(end, at + 60)])
        words = [w.lower() for w in re.findall(r"[A-Z]?[a-z]{3,}", piece)][:14]
        prompts.append({"session_id": f"p{len(prompts)}",
                        "prompt": f"In {b.relative_to(root)}, add a function that handles {' '.join(words)}. Keep the "
                                  "style of the file, and cover the new case with a test."})
        to = same[0]
        content = to.read_text(errors="replace") + "\n\n" + piece + "\n"
        writes.append({"session_id": f"w{len(writes)}", "tool_name": "Write",
                       "tool_input": {"file_path": str(to), "content": content}})
    return prompts, writes


def spread(sci, root, inputs):
    took, memory, answered = [], 0, 0
    for call in inputs:
        seconds, mb, status, out = run(sci, root, ["hook"], json.dumps(call).encode())
        assert status == 0
        took.append(seconds * 1e3)
        memory = max(memory, mb)
        answered += bool(out.strip())
    took.sort()
    at = lambda q: round(took[min(len(took) - 1, int(q * len(took)))], 1)
    return {"p50_ms": at(.5), "p95_ms": at(.95), "peak_mb": memory, "answered": answered, "n": len(took)}


def main():
    quick = "--quick" in sys.argv
    sci, dev, work, *sizes = [a for a in sys.argv[1:] if a != "--quick"]
    n = 20 if quick else 60
    for size in sizes or ["10k", "100k", "1m"]:
        root = Path(work) / size
        assemble(Path(dev), root, size)
        cache = root / ".git" / "sci-v4"
        shutil.rmtree(cache, ignore_errors=True)
        seconds, mb, _, out = run(sci, root, ["index", "--json"])
        report = json.loads(out)
        say(size, "index", seconds=round(seconds, 2), peak_mb=mb, **{k: report[k] for k in ("files", "functions", "lines", "bytes")})
        for name, args in (("index again", ["index", "--json"]), ("find", ["find", "merge overlapping ranges", "--json"])):
            seconds, mb, *_ = run(sci, root, args)
            say(size, name, seconds=round(seconds, 3), peak_mb=mb)
        rng = random.Random(1)
        took, peak = [], 0
        for p in rng.sample(sources(root), 10):
            with p.open("a") as f:
                f.write("\n")
            seconds, mb, *_ = run(sci, root, ["index", "--json"])
            took.append(round(seconds, 3))
            peak = max(peak, mb)
        say(size, "index after one change", seconds=sorted(took)[5], worst=max(took), peak_mb=peak)
        prompts, writes = calls(root, n)
        say(size, "hook UserPromptSubmit", **spread(sci, root, prompts))
        say(size, "hook PreToolUse", **spread(sci, root, writes))
        for name, args in (("callers", ["callers", "parse", "--json"]), ("duplicates", ["duplicates", "--json"])):
            seconds, mb, _, out = run(sci, root, args)
            say(size, name, seconds=round(seconds, 2), peak_mb=mb, total=json.loads(out or b"{}").get("total"))


if __name__ == "__main__":
    main()
