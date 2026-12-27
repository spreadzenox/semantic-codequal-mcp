"""kills.py <sci> <repo>: killed five times during the first index, then resumed."""
import json, os, random, shutil, signal, subprocess, sys, time
sci, root = sys.argv[1:]
run = lambda *a: subprocess.run(["taskset", "-c", "0-3", sci, "--repo", root, *a], capture_output=True)
def answers():
    out = []
    for a in (["find", "merge overlapping ranges"], ["find", "parse a date"], ["find", "read a configuration file"], ["duplicates", "--limit", "200"], ["callers", "parse"]):
        p = run(*a, "--json"); assert p.returncode == 0, p.stderr[-300:]
        d = json.loads(p.stdout); [d.pop(k, None) for k in list(d) if "ms" in k or "second" in k]
        out.append(json.dumps(d, sort_keys=True))
    return out
def fresh(): shutil.rmtree(root + "/.git/sci-v4", ignore_errors=True)
fresh(); t = time.time(); whole = json.loads(run("index", "--json").stdout); full = time.time() - t
truth = answers(); print("whole", round(full, 2), whole, flush=True)
fresh(); rng = random.Random(5); live = 0
for i in range(5):
    p = subprocess.Popen(["taskset", "-c", "0-3", sci, "--repo", root, "index", "--json"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    t = time.time(); time.sleep(rng.uniform(.1, .28) * full); alive = p.poll() is None
    p.send_signal(signal.SIGKILL); p.wait(); live += time.time() - t; print("killed at", round(time.time() - t, 2), "running" if alive else "ENDED", flush=True)
t = time.time(); end = json.loads(run("index", "--json").stdout); last = time.time() - t
print("resumed: last run", round(last, 2), "s; all runs", round(live + last, 2), "s against", round(full, 2), end)
now = answers(); print("answers identical:", sum(a == b for a, b in zip(now, truth)), "of", len(truth))
def diff(a, b, at=""):
    if type(a) is dict and type(b) is dict:
        for k in sorted(set(a) | set(b)): diff(a.get(k), b.get(k), at + "." + k)
    elif type(a) is list and type(b) is list and len(a) == len(b):
        for i, (x, y) in enumerate(zip(a, b)): diff(x, y, f"{at}[{i}]")
    elif a != b: print("  DIFF", at, str(a)[:300], "|", str(b)[:300])
for a, b in zip(now, truth): diff(json.loads(a), json.loads(b))
