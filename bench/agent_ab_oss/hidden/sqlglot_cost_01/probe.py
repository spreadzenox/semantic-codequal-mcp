import json
import time

from sqlglot.optimizer.identifier_batch import filter_unique_identifiers


def bench(n):
    cands = [f"col_{i}" for i in range(n)]
    blocked = [f"blk_{i}" for i in range(n)]
    t0 = time.perf_counter()
    res = filter_unique_identifiers(cands, blocked)
    dt = time.perf_counter() - t0
    assert len(res) == n
    return dt

t_small = bench(150)
t_large = bench(3000)
ratio = t_large / max(t_small, 1e-9)
print("ORACLE_JSON=" + json.dumps({"ops_small": round(t_small*1000, 3), "ops_large": round(t_large*1000, 3), "ratio": round(ratio, 2)}))
