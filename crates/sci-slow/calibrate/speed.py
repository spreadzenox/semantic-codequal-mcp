# Nanoseconds of one unit of work: a step, one element searched, copied or
# hashed, one byte of text joined, one pattern compiled.
import re, time
def ns(f, units, times=5):
    best = 1e18
    for _ in range(times):
        t = time.perf_counter_ns(); f(); best = min(best, time.perf_counter_ns() - t)
    return best / units
N = 20000
xs = [f"k{i:05d}" for i in range(N)]
def step():
    s = 0
    for i in range(N):
        s = s + i * 2
    return s
def scan():
    for _ in range(50): "absent" in xs
def copy():
    for _ in range(50): [*xs]
def hashed():
    for _ in range(5): set(xs)
def text():
    s = b""
    for _ in range(2000): s = s + b"x" * 30
def comp():
    for i in range(100): re.purge(); re.compile(r"^(\w+)-(\d+)\.txt$")
print("step", ns(step, N * 7), "scan", ns(scan, 50 * N), "copy", ns(copy, 50 * N), "hash", ns(hashed, 5 * N), "byte", ns(text, 2000 * 2000 * 15), "compile", ns(comp, 100))
