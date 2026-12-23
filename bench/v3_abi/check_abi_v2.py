"""Replay ABI v2 after building the extract_features and parity_check_v2 release examples."""

import argparse
import ast
import hashlib
import json
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
EXAMPLES = ROOT / "target/release/examples"
BUNDLE = ROOT / "fixtures/ml/v2_valid"
BASELINE = HERE / "abi_v2_baseline.json"
FEATURES = HERE / "abi_v2_features.jsonl"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def canonical(obj):
    return (json.dumps(obj, sort_keys=True, separators=(",", ":"), allow_nan=False) + "\n").encode()


def replay():
    requests = []
    inputs = []
    for path in sorted((ROOT / "fixtures").glob("m1_[45]/*.py")):
        data = path.read_bytes()
        source = data.decode()
        # Function zero is the module. Compare each definition with the first.
        count = sum(isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
                    for node in ast.parse(source).body)
        inputs.append({"path": path.relative_to(ROOT).as_posix(), "sha256": digest(data),
                       "pairs": [[i, 1] for i in range(1, count + 1)]})
        for pair in inputs[-1]["pairs"]:
            requests.append(canonical({"source": source, "functions": pair}))
    raw = subprocess.check_output([EXAMPLES / "extract_features"], input=b"".join(requests))
    rows = [json.loads(line) for line in raw.splitlines()]
    if not requests or len(rows) != len(requests) or any(row["abi"] != 2 for row in rows):
        raise ValueError("unexpected ABI or feature row count")
    features = b"".join(map(canonical, rows))
    parity = json.loads(subprocess.check_output([EXAMPLES / "parity_check_v2", BUNDLE]))
    if parity["abi"] != 2 or not parity["ok"]:
        raise ValueError("ABI v2 model parity failed")
    # The Rust checker enforces FP32 tolerances. Machine-specific peak errors
    # are not part of the frozen feature bytes.
    manifest = {
        "abi": 2,
        "inputs": inputs,
        "features_sha256": digest(features),
        "extract_stdout_sha256": digest(raw),
        "bundle_sha256": {p.name: digest(p.read_bytes()) for p in sorted(BUNDLE.iterdir())
                          if p.is_file()},
        "graph_cases": {k: v["cases"] for k, v in parity["graphs"].items()},
        "sensitivity_checks": parity["sensitivity"]["checked"],
    }
    return features, (json.dumps(manifest, sort_keys=True, indent=2) + "\n").encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--record", action="store_true", help="replace the reference files")
    mode.add_argument("--verify", action="store_true", help="compare against the reference (default)")
    args = parser.parse_args()
    try:
        features, baseline = replay()
        for path, data in [(FEATURES, features), (BASELINE, baseline)]:
            if args.record:
                path.write_bytes(data)
            elif path.read_bytes() != data:
                raise ValueError(f"{path.name} differs from ABI v2 baseline")
        print(f"ABI v2 OK, {len(features.splitlines())} rows, baseline SHA-256 {digest(baseline)}")
        return 0
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        print(error, file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
