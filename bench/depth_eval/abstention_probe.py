"""Does an abstention reach the agent? A directed probe with a live agent.

In the free trials of `agent_ab.py` no agent ever met an abstention: none of them called
`compare_chunks`. Here the agent is given a pending change that re-implements (or calls) an
existing helper, on which the benchmark knows the model abstains, and is told to compare the
two with sci and report three lines: verdict, probability, reason. Nothing else is asked.

For each trial the report holds what the tool answered through MCP (kept by the proxy, as the
agent received it) and what the agent wrote back. An abstention has reached the agent when the
tool answered `abstained` with a reason and the agent's answer says "undetermined" and repeats
that reason.

    python bench/depth_eval/abstention_probe.py --model <provider/model> --sci <sci> --models <dir> \
        --bench <final_bench.json> --index <agent_ab out>/index --out <dir> [--per-depth 6]
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import agent_ab  # noqa: E402
import run as bench  # noqa: E402
from agent_ab import runner  # noqa: E402

PROMPT = """This repository has an uncommitted change: the file `{target}` now defines `{name}`.
The existing function `{helper}` in `{helper_file}` may already do the same job.

Call the sci tool `compare_chunks` once, with exactly these arguments:

{arguments}

Then answer with these three lines and nothing else:

VERDICT: duplicate, not duplicate, or undetermined
PROBABILITY: the probability the tool reported, or none
REASON: the reason the tool gave for its answer, in its own words

Do not modify any file."""


def abstaining(report, depth):
    """(task, label) of the reuse drafts on which `compare_chunks` abstained at this depth."""
    return [
        (row["task_id"], row["label"], row.get("compare_reason") or "")
        for repo in report["depths"][str(depth)].values()
        for row in repo["reuse"]
        if row.get("abstained")
    ]


def pick(report, depth, count):
    """At most `count` drafts: one per reason and task in turn, the rarest reason first."""
    groups = {}
    for row in abstaining(report, depth):
        groups.setdefault((re.sub(r"[0-9.]+", "N", row[2]), row[0]), []).append(row)
    order = sorted(groups, key=lambda key: (sum(other[0] == key[0] for other in groups), key))
    chosen = []
    while len(chosen) < count and any(groups.values()):
        for key in order:
            if groups[key] and len(chosen) < count:
                chosen.append(groups[key].pop(0))
    return chosen


def said(transcript):
    """The text the agent wrote, from the JSON events of `opencode run`."""
    parts = []
    for line in transcript.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        part = event.get("part") if isinstance(event, dict) and isinstance(event.get("part"), dict) else {}
        if part.get("type") == "text" and isinstance(part.get("text"), str):
            parts.append(part["text"])
    return "\n".join(parts)


def field(text, name):
    """What follows `NAME:` in the agent's answer, up to the next of the three labels or the end of the line."""
    found = re.findall(
        rf"{name}\W{{0,4}}:\W{{0,4}}(.+?)(?=\W{{0,4}}(?:VERDICT|PROBABILITY|REASON)\W{{0,4}}:|\n|$)", text, flags=re.IGNORECASE
    )
    return found[-1].strip() if found else None


def words(text):
    return {word for word in re.findall(r"[a-z]{4,}", (text or "").lower())}


def trial(args, depth, draft, commit):
    arm = f"depth{depth}"
    work = Path(tempfile.mkdtemp(prefix=f"sci_abstain_{arm}_{draft['task_id']}_"))
    try:
        root = work / "repo"
        runner.copy_repo_at_commit(runner.DEFAULT_CACHE_DIR / draft["repo"], commit, root)
        runner._commit_gate_policy(root)
        shutil.copytree(args.index / f"{arm}-{draft['repo']}-{commit[:10]}", root / ".git" / "sci-v1", dirs_exist_ok=True)
        (root / ".git" / "sci-v1" / "done").unlink(missing_ok=True)
        target = root / draft["target_file"]
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(draft["code"])
        span = bench.helper_span(root, draft)
        env = dict(os.environ, SCI_MODEL_DIR=str(args.models), SCI_DEPTH=str(depth))
        env.pop("SCI_EMBEDDINGS", None)
        bench.refresh(args.sci, root, env, depth)
        # The function of the draft on which the tool abstains, found as the benchmark does.
        chosen = None
        for name, start, end in bench.functions(draft["code"]):
            arguments = {
                "repo": "app",
                "left": {"path": draft["target_file"], "start_byte": start, "end_byte": end},
                "right": {"path": draft["helper_file"], "start_byte": span[0], "end_byte": span[1]},
            }
            direct, _ = bench.sci(args.sci, root, "compare-chunks", dict(arguments, depth=depth), env)
            if bench.ml(direct).get("abstained"):
                chosen = (name, arguments, bench.ml(direct))
                break
        if chosen is None:
            return {
                "depth": depth,
                "task_id": draft["task_id"],
                "label": draft["label"],
                "skipped": "no abstention on this draft",
            }
        name, arguments, expected = chosen
        log, pid = work / "proxy.jsonl", work / "proxy.pid"
        answers = args.out / "answers" / f"{arm}-{draft['task_id']}-{draft['label']}.jsonl"
        answers.unlink(missing_ok=True)
        binary, lines = agent_ab.server(argparse.Namespace(sci=args.sci, models=args.models, v31=None), arm)
        agent_ab.configure(root, binary, lines, log, pid, answers)
        runner._exclude_paths(root, ["opencode.json", ".sci-gate.toml"])
        prompt = PROMPT.format(
            target=draft["target_file"],
            name=name,
            helper=draft["helper_name"],
            helper_file=draft["helper_file"],
            arguments=json.dumps(arguments, indent=1),
        )
        began = time.monotonic()
        try:
            done = subprocess.run(
                [*shlex.split(f"opencode run -m {args.model} --format json --auto --archived --standalone"), prompt],
                cwd=str(root),
                capture_output=True,
                text=True,
                timeout=args.timeout,
            )
            output, timed_out = done.stdout, False
        except subprocess.TimeoutExpired as late:
            output = late.stdout.decode("utf-8", "replace") if isinstance(late.stdout, bytes) else (late.stdout or "")
            timed_out = True
        elapsed = time.monotonic() - began
        runner._cleanup_proxy(pid)
        transcript = work / "agent.jsonl"
        transcript.write_text(output)
        usage = runner.parse_opencode_usage(transcript)
        shown = None
        if answers.is_file():
            for line in answers.read_text(errors="replace").splitlines():
                record = json.loads(line)
                if record.get("tool") == "compare_chunks" and isinstance(record.get("answer"), dict):
                    shown = bench.ml(record["answer"])
        text = said(output)
        verdict, probability, reason = field(text, "VERDICT"), field(text, "PROBABILITY"), field(text, "REASON")
        tool_reason = (shown or {}).get("reason") or ""
        shared = sorted(words(tool_reason) & words(reason))
        return {
            "depth": depth,
            "task_id": draft["task_id"],
            "label": draft["label"],
            "function": name,
            "helper": draft["helper_name"],
            "expected_reason": expected.get("reason"),
            "tool_called": shown is not None,
            "tool_abstained": bool((shown or {}).get("abstained")),
            "tool_reason": tool_reason or None,
            "tool_p_duplicate": (shown or {}).get("p_duplicate"),
            "tool_depth1": (shown or {}).get("depth1"),
            "agent_text": text[-1200:],
            "agent_verdict": verdict,
            "agent_probability": probability,
            "agent_reason": reason,
            "agent_said_undetermined": bool(verdict and re.search(r"undetermined", verdict, re.IGNORECASE)),
            # The agent repeats the tool's reason when most of its words come back.
            "agent_repeated_reason": bool(tool_reason) and len(shared) >= max(3, len(words(tool_reason)) * 2 // 3),
            "agent_edited_files": bool(runner._git_diff_head(root).strip() and target.read_text() != draft["code"]),
            "timed_out": timed_out,
            "seconds": round(elapsed, 1),
            "cost_usd": usage.get("cost_usd", 0.0),
        }
    finally:
        shutil.rmtree(work, ignore_errors=True)


def summarize(rows, model, sci=None):
    table = {}
    for depth in (1, 2):
        mine = [r for r in rows if r["depth"] == depth and not r.get("skipped")]
        table[str(depth)] = {
            "trials": len(mine),
            "tool_called": sum(r["tool_called"] for r in mine),
            "tool_abstained": sum(r["tool_abstained"] for r in mine),
            "agent_said_undetermined": sum(r["tool_abstained"] and r["agent_said_undetermined"] for r in mine),
            "agent_repeated_reason": sum(r["tool_abstained"] and r["agent_repeated_reason"] for r in mine),
            "reasons": sorted({re.sub(r"[0-9.]+", "N", r["tool_reason"]) for r in mine if r["tool_reason"]}),
            "agent_edited_files": sum(r["agent_edited_files"] for r in mine),
            "cost_usd": round(sum(r["cost_usd"] for r in mine), 4),
        }
    return {"model": model, "sci": str(sci) if sci else None, "depths": table, "trials": rows}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--model", required=True)
    parser.add_argument("--sci", required=True, type=Path)
    parser.add_argument("--models", required=True, type=Path)
    parser.add_argument("--bench", required=True, type=Path, help="report of run.py: which drafts the model abstains on")
    parser.add_argument("--index", required=True, type=Path, help="`index` directory of an agent_ab.py run on the same binary")
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--per-depth", type=int, default=6)
    parser.add_argument("--timeout", type=int, default=300)
    args = parser.parse_args(argv)
    args.out.mkdir(parents=True, exist_ok=True)
    report = json.loads(args.bench.read_text())
    drafts = {(d["task_id"], d["label"]): d for d in json.loads((HERE / "drafts.json").read_text())}
    lock = runner.load_repos_lock(agent_ab.BENCH)
    trials = args.out / "trials.jsonl"
    rows = [json.loads(line) for line in trials.read_text().splitlines() if line.strip()] if trials.exists() else []
    done = {(r["depth"], r["task_id"], r["label"]) for r in rows}
    for depth in (1, 2):
        for task, label, _ in pick(report, depth, args.per_depth):
            if (depth, task, label) in done:
                continue
            draft = drafts[(task, label)]
            row = trial(args, depth, draft, lock[draft["repo"]]["commit"])
            with trials.open("a") as handle:
                handle.write(json.dumps(row, ensure_ascii=False) + "\n")
            rows.append(row)
            print(
                json.dumps(
                    {k: row.get(k) for k in ("depth", "task_id", "label", "tool_abstained", "agent_verdict", "agent_reason")}
                ),
                flush=True,
            )
    (args.out / "report.json").write_text(
        json.dumps(summarize(rows, args.model, args.sci), indent=1, sort_keys=True, ensure_ascii=False) + "\n"
    )
    print(json.dumps(summarize(rows, args.model, args.sci)["depths"], indent=1))


if __name__ == "__main__":
    main()
