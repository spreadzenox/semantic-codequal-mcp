"""Populate the train/tune graph cache with a streaming Rust IR process."""

import argparse
import json
import subprocess
from contextlib import closing

from . import campaign_v2 as cv
from . import prod_adapters as pa
from . import rust_bridge as rb


def populate(ctx, adapter, binary):
    """``binary`` (graph_stream) is part of the cache key with extract_features: rows
    written by other binaries are never read back. The campaign finds the same key when
    graph_stream sits at ``target/{release,debug}/examples/graph_stream`` or is named by
    ``SCI_GRAPH_STREAM``."""
    adapter.graph_stream = binary
    adapter._sci = None
    cache = adapter.sci(ctx)
    with (
        closing(rb.BlobStore(ctx.root)) as store,
        subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc,
    ):
        seen = set()
        try:
            for task in ("dup", "perf"):
                for split in ("train", "tune"):
                    for batch in ctx.rows(task + "_v2", split):
                        with cache.db:
                            for row in batch:
                                for side in [row["left"], row["right"]] if task == "dup" else [row]:
                                    key = pa.text_key(side)
                                    try:
                                        coords, code, _ = rb._side(store, side)
                                        if task == "perf":
                                            key = ":".join(map(str, coords))
                                        if key in seen:
                                            continue
                                        fn = rb.function_ids(code, [0])[0]
                                        proc.stdin.write(json.dumps([code, fn]).encode() + b"\n")
                                        proc.stdin.flush()
                                        graph = json.loads(proc.stdout.readline())
                                    except rb.BridgeError:
                                        graph = None
                                    seen.add(key)
                                    cache.put("inspect-semantic-ir", key, graph)
                    print(task, split, len(seen), flush=True)
        finally:
            proc.stdin.close()


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("checkpoint")
    p.add_argument("budget")
    p.add_argument("binary")
    args = p.parse_args()
    a = pa.ProdAdapters()
    c = cv.Campaign("../data", args.checkpoint, adapters=a, budget_db=args.budget)
    c.run("inventory")
    populate(cv.Context(c, "train_dup"), a, args.binary)
