#!/usr/bin/env python3
"""Run the action's "Check the change" step on a local clone, as a runner would.

    python3 action/check_local.py --sci <sci binary> --repo <clone> --base <commit> [--depth 1] [--fail-on FAIL]

The step is read from `action.yml`, so what is tested is what ships. The install
steps are not run: they need a published release. Prints the job summary, the
outputs and the exit status of the step.
"""

from __future__ import annotations

import argparse
import os
import pathlib
import re
import subprocess
import tempfile
import textwrap

ROOT = pathlib.Path(__file__).resolve().parent.parent


def step(name):
    """The `run` script of one step of action.yml."""
    text = (ROOT / "action.yml").read_text()
    found = re.search(rf"- name: {re.escape(name)}\n(?:.*\n)*?      run: \|\n((?:        .*\n|\n)+)", text)
    if not found:
        raise SystemExit(f"no step named {name!r} in action.yml")
    return textwrap.dedent(found.group(1))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--sci", required=True, type=pathlib.Path)
    parser.add_argument("--repo", required=True, type=pathlib.Path)
    parser.add_argument("--base", required=True)
    parser.add_argument("--depth", default="0")
    parser.add_argument("--fail-on", default="FAIL")
    parser.add_argument("--models", type=pathlib.Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as temp:
        temp = pathlib.Path(temp)
        (temp / "bin").mkdir()
        (temp / "bin" / "sci").symlink_to(args.sci.resolve())
        summary, outputs = temp / "summary.md", temp / "outputs"
        env = dict(
            os.environ,
            PATH=f"{temp / 'bin'}:{os.environ['PATH']}",
            RUNNER_TEMP=str(temp),
            GITHUB_STEP_SUMMARY=str(summary),
            GITHUB_OUTPUT=str(outputs),
            GITHUB_ACTION_PATH=str(ROOT),
            SCI_BASE=args.base,
            SCI_DEPTH_INPUT=args.depth,
            SCI_FAIL_ON=args.fail_on,
        )
        env.pop("SCI_DEPTH", None)
        if args.models:
            env["SCI_MODEL_DIR"] = str(args.models)
        done = subprocess.run(["bash", "-c", step("Check the change")], cwd=args.repo, env=env, text=True, capture_output=True)
        print(summary.read_text() if summary.exists() else "(no summary)")
        print("--- outputs")
        print(outputs.read_text() if outputs.exists() else "(none)")
        print(f"--- exit {done.returncode}")
        if done.stderr.strip():
            print(done.stderr.strip())
        raise SystemExit(done.returncode)


if __name__ == "__main__":
    main()
