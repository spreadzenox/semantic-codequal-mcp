import json
import os
import sys
import time

sys.path.insert(0, os.getcwd())
from contactbook.indexer import index_by_key


def build_input(n):
    return [{"key": i, "value": i} for i in range(n)]



def main():
    sizes = [int(x) for x in os.environ.get("HIDDEN_SIZES", "64,256,512").split(",") if x.strip()]
    out = {"sizes": []}
    for n in sizes:
        data = build_input(n)
        index_by_key(data)
        best = None
        for _ in range(4):
            start = time.perf_counter()
            result = index_by_key(data)
            elapsed = (time.perf_counter() - start) * 1000.0
            if best is None or elapsed < best:
                best = elapsed
        out["sizes"].append({"n": n, "metrics": {"elapsed_ms": round(best, 6)}})
    print(json.dumps(out))


if __name__ == "__main__":
    main()
