"""Feed blinded JSONL to an analyzer on stdin and capture its JSONL stdout.

    python3 run.py -o predictions.jsonl -- my-analyzer --jsonl
    python3 run.py -o dummy.jsonl --dummy
    python3 report.py predictions.jsonl

The analyzer must emit one object per input with id, verdict (regression or
control), findings (list), predicted_bounds[before|after][decimal n][unit]
(nonnegative integer upper bound). Input contract.units defines the closed set.
The dummy predicts control and zero throughout. It should fail the gate.
"""

import argparse
import json
import subprocess
from pathlib import Path

from build_manifest import ROOT


def inputs():
    for line in (ROOT / "manifest.jsonl").read_text().splitlines():
        c = json.loads(line)
        del c["expected_verdict"]
        yield c


def dummy(c):
    spec = c["contract"]
    bounds = {
        side: {str(n): dict.fromkeys(spec["units"], 0) for n in spec["sizes"]}
        for side in ("before", "after")
    }
    return dict(id=c["id"], verdict="control", predicted_bounds=bounds, findings=[])


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("-o", "--output", type=Path, required=True)
    parser.add_argument("--dummy", action="store_true")
    parser.add_argument("--timeout", type=float, default=600)
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    cmd = args.command
    if cmd[:1] == ["--"]:
        cmd = cmd[1:]
    if bool(cmd) == args.dummy:
        parser.error("specify --dummy or -- COMMAND [ARG ...]")
    if args.dummy:
        output = "".join(json.dumps(dummy(c)) + "\n" for c in inputs())
    else:
        data = "".join(json.dumps(c) + "\n" for c in inputs())
        output = subprocess.run(
            cmd, input=data, text=True, stdout=subprocess.PIPE, timeout=args.timeout, check=True
        ).stdout
    args.output.write_text(output)


if __name__ == "__main__":
    main()
