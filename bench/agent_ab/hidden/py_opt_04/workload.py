import json
import os
import sys
import time

sys.path.insert(0, os.getcwd())
from opsmetrics.categories import count_by_category


def build_input(n):
    return [{"category": i} for i in range(n)]



def main():
    sizes = [int(x) for x in os.environ.get("HIDDEN_SIZES", "64,256,512").split(",") if x.strip()]
    out = {"sizes": []}
    for n in sizes:
        data = build_input(n)
        count_by_category(data)
        best = None
        for _ in range(4):
            start = time.perf_counter()
            result = count_by_category(data)
            elapsed = (time.perf_counter() - start) * 1000.0
            if best is None or elapsed < best:
                best = elapsed
        out["sizes"].append({"n": n, "metrics": {"elapsed_ms": round(best, 6)}})
    print(json.dumps(out))


if __name__ == "__main__":
    main()
