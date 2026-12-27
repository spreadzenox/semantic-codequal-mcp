"""What must hold when things go wrong, on the real binary.

    robust.py <sci> <repository> [kills]

Kills the index at random moments and compares what the next one gives with an
index nobody disturbed; then two processes at once, two working trees, a full
disk, a directory nobody may write, a stopped writer, damaged files, odd files.
The repository is copied, never touched. Exits 1 when something does not hold.
"""
import json, os, random, shutil, signal, subprocess, sys, tempfile, time
from pathlib import Path

sci, source = sys.argv[1], Path(sys.argv[2]).resolve()
kills = int(sys.argv[3]) if len(sys.argv) > 3 else 50
work = Path(tempfile.mkdtemp(prefix="sci-robust-"))
root = work / "repo"
rng = random.Random(3)
failures = 0


def check(what, good, more=""):
    global failures
    failures += not good
    print("ok  " if good else "BAD ", what, more, flush=True)


def git(*args, at=root):
    subprocess.run(["git", "-C", str(at), "-c", "user.name=t", "-c", "user.email=t@t", *args], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def call(*args, at=root, stdin=b"", limit=600, **more):
    return subprocess.run([sci, "--repo", str(at), *args], input=stdin, capture_output=True, timeout=limit, **more)


def index(at=root):
    out = call("index", "--json", at=at)
    return json.loads(out.stdout) if out.returncode == 0 else {"error": out.stderr.decode()[-300:]}


def cache(at=root):
    common = subprocess.check_output(["git", "-C", str(at), "rev-parse", "--git-common-dir"], text=True).strip()
    return (Path(at) / common / "sci-v4").resolve()


QUESTIONS = [["find", "--limit", "20", "read a configuration file"], ["find", "--limit", "20", "merge two sorted lists"],
             ["callers", "parse"], ["duplicates", "--limit", "50"]]


def answers(at=root):
    return [call(*q, "--json", at=at).stdout for q in QUESTIONS]


def fresh():
    shutil.rmtree(cache(), ignore_errors=True)


root.mkdir()
listing = subprocess.check_output(["git", "-C", str(source), "ls-files", "-z"]).split(b"\0")
for name in filter(None, listing):
    a, b = source / os.fsdecode(name), root / os.fsdecode(name)
    if a.is_file() and not a.is_symlink():
        b.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(a, b)
git("init", "-q"), git("add", "-Af"), git("commit", "-qm", "one")

start = time.time()
whole = index()
took = time.time() - start
truth = answers()
print(f"{whole['files']} files, {whole['lines']} lines, {took:.1f} s undisturbed", flush=True)

# 1. Killed at random moments, each time further on; then finished.
survived = again = rounds = 0
fresh()
for i in range(kills):
    p = subprocess.Popen([sci, "--repo", str(root), "index"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(rng.uniform(0.002, took * 0.6))
    p.send_signal(signal.SIGKILL)
    p.wait()
    if i % 5 == 4:
        done = index()
        rounds += 1
        survived += whole["files"] - done["read"] if "read" in done else 0
        again += answers() == truth and done["functions"] == whole["functions"]
        fresh()
check(f"{kills} kills, answers the same after each of {rounds} recoveries", again == rounds,
      f"{again}/{rounds}; {survived / max(rounds, 1) / whole['files']:.0%} of the work kept on average")
left = [p.name for p in cache().rglob("*.tmp")] if cache().exists() else []
check("no more than a few files left half written", len(left) < 5, str(left))

# 2. Two processes at once, then questions during an index.
fresh()
pair = [subprocess.Popen([sci, "--repo", str(root), "index", "--json"], stdout=subprocess.PIPE) for _ in range(2)]
time.sleep(took * 0.2)
hook = json.dumps({"session_id": "a", "prompt": "add a function that reads a configuration file and merges it"}).encode()
start = time.time()
during = call("hook", stdin=hook)
waited = time.time() - start
both = [json.loads(p.communicate()[0]) for p in pair]
check("two processes at once give the same", all(b["functions"] == whole["functions"] for b in both) and answers() == truth)
check("a hook during the index answers", during.returncode == 0 and waited < 3, f"{waited:.2f} s, {len(during.stdout)} bytes")

# 3. A second working tree shares the work of the first.
git("worktree", "add", "-q", str(work / "second"))
second = index(work / "second")
check("a second working tree reads nothing again", second["read"] == 0 and second["functions"] == whole["functions"],
      f"{second['seconds']:.2f} s, {second['read']} read")
changed = next(p for p in sorted((work / "second").rglob("*.py")) if p.stat().st_size > 200)
changed.write_text(changed.read_text() + "\n\ndef only_in_the_second_tree(a, b):\n    return a * b + 1\n")
pair = [subprocess.Popen([sci, "--repo", str(at), "find", "only in the second tree", "--json"], stdout=subprocess.PIPE)
        for at in (root, work / "second")]
one, two = [p.communicate()[0] for p in pair]
check("each tree sees its own files", b"only_in_the_second_tree" in two and b"only_in_the_second_tree" not in one)
check("and the first is as before", answers() == truth)

# 4. A writer stopped in the middle does not stop the others for long.
fresh()
p = subprocess.Popen([sci, "--repo", str(root), "index"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
time.sleep(took * 0.3)
p.send_signal(signal.SIGSTOP)
start = time.time()
out = call("hook", stdin=hook)
check("a stopped process holds nobody", out.returncode == 0 and time.time() - start < 10, f"{time.time() - start:.1f} s")
p.send_signal(signal.SIGCONT)
p.wait()
check("and ends well", answers() == truth)

# 5. Damage: one bit, a cut, zeros, in each file of the index.
bad = 0
for i in range(24):
    files = [f for f in cache().rglob("*.bin")]
    f = files[i % len(files)]
    data = bytearray(f.read_bytes())
    at = rng.randrange(len(data))
    if i % 3 == 0:
        data[at] ^= 1 << rng.randrange(8)
    elif i % 3 == 1:
        data = data[:at]
    else:
        data[at:at + 5000] = bytes(len(data[at:at + 5000]))
    f.write_bytes(data)
    if answers() != truth:
        bad += 1
        print("    differs after damage", i, f.name, at)
check("24 damaged indexes, same answers", bad == 0, f"{bad} differ")

# 6. No room, no right to write.
mount = work / "small"
mount.mkdir()
if os.getuid() == 0 and subprocess.run(["mount", "-t", "tmpfs", "-o", "size=1m", "tmpfs", str(mount)], capture_output=True).returncode == 0:
    fresh()
    cache().symlink_to(mount)
    check("a full disk: same answers", answers() == truth)
    out = call("hook", stdin=hook)
    check("a full disk: the hook ends well", out.returncode == 0)
    cache().unlink()
    subprocess.run(["umount", "-l", str(mount)])
else:
    print("--   full disk: not tried, it needs the right to mount")
fresh()
limited = ["bash", "-c", 'trap "" XFSZ; ulimit -f 200; exec "$0" "$@"', sci, "--repo", str(root)]
out = subprocess.run([*limited, *QUESTIONS[0], "--json"], capture_output=True, timeout=600)
check("files limited to 200 kB: same answers", out.stdout == truth[0], out.stderr.decode()[-200:])
fresh()
cache().parent.joinpath("sci-v4").write_text("in the way")
env = {**os.environ, "XDG_CACHE_HOME": "/proc/nowhere"}
out = call(*QUESTIONS[0], "--json", env=env)
check("nowhere to write: same answers", out.stdout == truth[0], out.stderr.decode()[-200:])
out = call("hook", stdin=hook, env=env)
check("nowhere to write: the hook ends well", out.returncode == 0)
cache().parent.joinpath("sci-v4").unlink()

# 7. Files that are not files, and too much of one.
odd = root / "odd"
odd.mkdir()
os.mkfifo(odd / "pipe.py")
(odd / "loop.py").symlink_to("loop.py")
(odd / "up").symlink_to("..")
(odd / "zero.py").symlink_to("/dev/zero")
(odd / "large.py").write_bytes(b"x = 1\n" * 9_000_000)
(odd / "bom.py").write_bytes(b"\xef\xbb\xbfdef with_a_mark(a):\r\n    return a + 1\r\n")
(odd / "latin.py").write_bytes(b"def caf\xe9(a):\n    return a * 2\n\ndef after_latin(b):\n    return b - 1\n")
(odd / os.fsdecode(b"na\xffme.py")).write_text("def hidden(a):\n    return a\n")
(odd / "empty.py").write_text("")
(odd / "locked.py").write_text("def locked(a):\n    return a\n")
(odd / "locked.py").chmod(0)
start = time.time()
seen = index()
check("odd files are named, not waited for", seen.get("files") == whole["files"] + 3 + (os.getuid() == 0) and time.time() - start < took + 5,
      json.dumps(seen.get("skipped", seen)))
names = call("find", "--limit", "20", "with a mark after latin", "--json").stdout
check("a mark, other line ends and bad bytes are read", b"with_a_mark" in names and b"after_latin" in names)
for target in ("odd/pipe.py", "odd/zero.py", "odd/large.py"):
    write = {"session_id": "z", "tool_input": {"file_path": str(root / target), "old_string": "a", "new_string": "b"}}
    out = call("hook", stdin=json.dumps(write).encode(), limit=20)
    check(f"a hook on {target}", out.returncode == 0)
shutil.rmtree(odd)

# 8. What clients could send.
deep = b"[" * 100_000
calls = [b"", b"null", b"[]", b"{", b"\xff\xfe\x00", deep, b'{"prompt": 3}', b'{"tool_input": null}', b'{"prompt": "' + b"word " * 2_000_000 + b'"}',
         json.dumps({"session_id": "../../../x" * 50, "prompt": "add a function that reads files"}).encode(),
         json.dumps({"tool_input": {"file_path": "/etc/passwd", "content": "x"}}).encode(),
         json.dumps({"tool_input": {"file_path": "a.py", "content": "def f():\n  x\n" * 1_000_000}}).encode(),
         json.dumps({"tool_input": {"file_path": "a.py", "content": "(" * 200_000}}).encode(),
         json.dumps({"tool_input": {"command": "*** Begin Patch\n*** Update File: \n@@\n-\n+\n*** End Patch"}}).encode()]
ends = [call("hook", stdin=c, limit=30) for c in calls]
check(f"{len(calls)} odd hook calls end well", all(e.returncode == 0 for e in ends), str([e.returncode for e in ends]))
check("no folder: the hook ends well", call("hook", at=work / "nowhere", stdin=hook).returncode == 0)
lines = [{"jsonrpc": "2.0", "id": 1, "method": "initialize",
          "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}},
         {"jsonrpc": "2.0", "method": "notifications/initialized"}]
tools = [("find_existing_implementation", {"code": "(" * 100_000, "path": "a.ts"}), ("find_existing_implementation", {"words": "\0" * 1000}),
         ("find_existing_implementation", {"code": "x", "path": "../../etc/passwd"}), ("find_callers", {"name": ""}),
         ("find_callers", {"name": "." * 10_000}), ("check_diff", {"base": "--output=x"}), ("find_duplicates", {"limit": -1}), ("nothing", {}),
         ("find_existing_implementation", {"words": "read a configuration file"})]
lines += [{"jsonrpc": "2.0", "id": i + 2, "method": "tools/call", "params": {"name": n, "arguments": a}} for i, (n, a) in enumerate(tools)]
server = subprocess.Popen([sci, "--repo", str(root), "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
replies = []
for line in lines:
    server.stdin.write(json.dumps(line).encode() + b"\n")
    server.stdin.flush()
    if "id" in line:
        replies.append(json.loads(server.stdout.readline()))
server.stdin.close()
check("the server answers after each odd call", server.wait(20) == 0 and len(replies) == len(tools) + 1 and "configuration" in json.dumps(replies[-1]).lower()
      or "found" in json.dumps(replies[-1]), f"{len(replies)} replies")

# 9. No git.
for d in [d for d in root.rglob(".*") if d.is_dir() and d.name != ".git" and ".git" not in d.parts]:
    shutil.rmtree(d, ignore_errors=True)  # Not entered without git, and said to be.
whole = index()
shutil.rmtree(root / ".git")
env = {**os.environ, "XDG_CACHE_HOME": str(work / "cache")}
out = call("index", "--json", env=env)
check("without git", json.loads(out.stdout)["functions"] == whole["functions"])

shutil.rmtree(work, ignore_errors=True)
print(f"{failures} failures")
sys.exit(failures > 0)
