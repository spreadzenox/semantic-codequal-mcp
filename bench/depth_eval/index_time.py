"""Time a cold depth-2 index of a clone, until it is complete.

    python bench/depth_eval/index_time.py --sci <sci> --models <dir> --source <clone> [--commit <sha>]

Prints the seconds of all the `index_repository` calls it took, the number of calls, the lines
of Python and the seconds per 100,000 lines. Run it on a machine that does nothing else.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from run import index, python_lines  # noqa: E402


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--sci", required=True, type=Path)
    parser.add_argument("--models", required=True, type=Path)
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--commit")
    args = parser.parse_args(argv)
    work = Path(tempfile.mkdtemp(prefix="sci_index_time_"))
    try:
        subprocess.run(["git", "clone", "-q", str(args.source), str(work / "repo")], check=True)
        if args.commit:
            subprocess.run(["git", "-C", str(work / "repo"), "checkout", "-q", args.commit], check=True)
        env = dict(os.environ, SCI_MODEL_DIR=str(args.models))
        for name in ("SCI_DEPTH", "SCI_EMBEDDINGS"):
            env.pop(name, None)
        out = index(args.sci, work / "repo", env, 2)
        lines = python_lines(work / "repo")
        out.update(python_lines=lines, seconds_per_100k_lines=out["seconds"] * 100000 / lines)
        print(json.dumps(out, indent=1))
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
