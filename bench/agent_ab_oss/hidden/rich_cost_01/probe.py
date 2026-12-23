import json
import time

from rich.markup_join import render_plain_lines


def bench(n):
    chunks = [("x" * 200) for _ in range(n)]
    t0 = time.perf_counter()
    res = render_plain_lines(chunks, "|")
    dt = time.perf_counter() - t0
    assert len(res) == n * 201 - 1
    return dt


t_small = bench(1000)
t_large = bench(10000)
ratio = t_large / max(t_small, 1e-9)
payload = {
    "ops_small": round(t_small * 1000, 3),
    "ops_large": round(t_large * 1000, 3),
    "ratio": round(ratio, 2),
}
print("ORACLE_JSON=" + json.dumps(payload))
