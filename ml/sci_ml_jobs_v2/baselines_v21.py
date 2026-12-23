"""Replay v1 decisions on the frozen v2.1 tune pairs, retaining abstentions."""

import json
import subprocess
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory

from sci_bench.runner import SourceSpec, _extract_b3_result, evaluate_b1_b2

from . import rust_bridge as rb


def compare(pair):
    targets = {}
    example = {"example_id": pair["id"], "track": "duplication"}
    with TemporaryDirectory() as repo:
        for side in ("left", "right"):
            code, lo, hi = pair[side]
            path = side + ".py"
            (Path(repo) / path).write_bytes(code)
            targets[side] = dict(path=path, start_byte=lo, end_byte=hi)
            example[side + "_source"] = code[lo:hi].decode()
            example[side + "_function_source"] = code.decode()
        scores = evaluate_b1_b2([example])[pair["id"]]
        subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
        subprocess.run(["git", "add", "left.py", "right.py"], cwd=repo, check=True)
        result = subprocess.run(
            [
                rb.find_binary(rb.SCI),
                "--repo-root",
                repo,
                "compare-chunks",
                "--input",
                "-",
                "--json",
            ],
            input=json.dumps(dict(repo=".", **targets, timeout_ms=3000)).encode(),
            capture_output=True,
            timeout=30,
        )
        specs = [SourceSpec(**t) for t in targets.values()]
        scores["B3"] = _extract_b3_result(
            dict(
                ok=result.returncode == 0,
                payload=json.loads(result.stdout) if result.returncode == 0 else None,
            ),
            *specs,
        )
        return pair["id"], scores


def evaluate(root):
    with closing(rb.BlobStore(root)) as store, ThreadPoolExecutor(2) as pool:
        for batch in rb.iter_rows(root, "dup_v2", "tune"):
            pairs = []
            for row in batch:
                pair = {"id": row["id"]}
                for side in ("left", "right"):
                    s = row[side]
                    region = s["region"]
                    pair[side] = (store.get(s["blob"]), region["start_byte"], region["end_byte"])
                pairs.append(pair)
            yield from pool.map(compare, pairs)


if __name__ == "__main__":
    for record in evaluate(Path("../data")):
        print(json.dumps(record), flush=True)
