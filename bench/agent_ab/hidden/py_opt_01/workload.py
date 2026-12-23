import json
import os
import sys
import time

sys.path.insert(0, os.getcwd())
from streamkit.sequences import unique_preserve_order


def build_input(n):
    return list(range(n))



def main():
    sizes = [int(x) for x in os.environ.get("HIDDEN_SIZES", "128,512,1024").split(",") if x.strip()]
    out = {"sizes": []}
    for n in sizes:
        data = build_input(n)
        unique_preserve_order(data)
        best = None
        for _ in range(4):
            start = time.perf_counter()
            result = unique_preserve_order(data)
            elapsed = (time.perf_counter() - start) * 1000.0
            if best is None or elapsed < best:
                best = elapsed
        out["sizes"].append({"n": n, "metrics": {"elapsed_ms": round(best, 6)}})
    print(json.dumps(out))


if __name__ == "__main__":
    main()
