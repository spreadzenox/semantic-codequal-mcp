"""Copy the reports of a measurement campaign into `docs/research/data/v3.2`.

    python bench/depth_eval/publish.py --from ~/.cache/sci-depth-eval [--prefix final_]

The reports are copied as they are, except that the paths of the machine that produced
them are shortened (`~`), that the account prefix of a model name is dropped, and that
each one records the SHA-256 of the binary measured (kept from the earlier publication
when the binary was rebuilt since).
The pairs read by hand are not copied (they quote the code of the repositories): only
their score is, and the labels stay in `review_labels.json`.
"""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
TARGET = HERE.parents[1] / "docs" / "research" / "data" / "v3.2"
# Report of the campaign -> published name.
REPORTS = {
    "bench.json": "depth_bench.json",
    "blind.json": "blind.json",
    "latency.json": "latency.json",
    "memory.json": "memory.json",
    "review_d1_score.json": "review_depth1.json",
    "review_d2_score.json": "review_depth2.json",
    "agent_ab.json": "agent_ab.json",
    "abstention.json": "agent_abstention.json",
}


def shorten(value, home):
    if isinstance(value, dict):
        # `provider/model`: the provider is the account the model was called through.
        return {
            key: item.rsplit("/", 1)[-1] if key == "model" and isinstance(item, str) else shorten(item, home)
            for key, item in value.items()
        }
    if isinstance(value, list):
        return [shorten(item, home) for item in value]
    if isinstance(value, str):
        return value.replace(home, "~")
    return value


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--from", dest="source", required=True, type=Path)
    parser.add_argument("--prefix", default="final_")
    parser.add_argument("--to", type=Path, default=TARGET)
    parser.add_argument("--only", nargs="*", help="publish these reports only, by their campaign name (bench.json, ...)")
    args = parser.parse_args(argv)

    home = str(Path.home())
    args.to.mkdir(parents=True, exist_ok=True)
    for name, published in REPORTS.items():
        if args.only and name not in args.only:
            continue
        source = args.source / (args.prefix + name)
        if not source.exists():
            print("missing", source.name)
            continue
        report = json.loads(source.read_text())
        binary = report.get("sci") if isinstance(report, dict) else None
        if binary and Path(binary).is_file():
            if Path(binary).stat().st_mtime <= source.stat().st_mtime:
                report["sci_sha256"] = hashlib.sha256(Path(binary).read_bytes()).hexdigest()
            elif (args.to / published).is_file():
                # The binary was rebuilt after this report was written: the file at that
                # path is no longer the one measured. Keep the digest recorded before.
                recorded = json.loads((args.to / published).read_text()).get("sci_sha256")
                if recorded:
                    report["sci_sha256"] = recorded
        text = json.dumps(shorten(report, home), indent=1, sort_keys=True) + "\n"
        if home in text:
            raise SystemExit(f"{source.name}: a local path is left")
        (args.to / published).write_text(text)
        print(published, len(text))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
