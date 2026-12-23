import json
import os
import sys
import time

sys.path.insert(0, os.getcwd())
from shopcart.pricing import apply_discounts


def build_input(n):
    return [{"sku": str(i), "unit_cents": 100, "quantity": 1} for i in range(n)]



def main():
    sizes = [int(x) for x in os.environ.get("HIDDEN_SIZES", "64,256,512").split(",") if x.strip()]
    out = {"sizes": []}
    for n in sizes:
        data = build_input(n)
        apply_discounts(data)
        best = None
        for _ in range(4):
            start = time.perf_counter()
            result = apply_discounts(data)
            elapsed = (time.perf_counter() - start) * 1000.0
            if best is None or elapsed < best:
                best = elapsed
        out["sizes"].append({"n": n, "metrics": {"elapsed_ms": round(best, 6)}})
    print(json.dumps(out))


if __name__ == "__main__":
    main()
