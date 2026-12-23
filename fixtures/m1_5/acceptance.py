#!/usr/bin/env python3
"""Exercise the same SCI calls through the CLI and the rmcp stdio server."""

import json
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile


FIXTURES = Path(__file__).parent
GIT_ENV = {
    **os.environ,
    "GIT_AUTHOR_NAME": "SCI fixture",
    "GIT_AUTHOR_EMAIL": "fixture@example.test",
    "GIT_COMMITTER_NAME": "SCI fixture",
    "GIT_COMMITTER_EMAIL": "fixture@example.test",
    "GIT_AUTHOR_DATE": "2024-01-01T00:00:00Z",
    "GIT_COMMITTER_DATE": "2024-01-01T00:00:00Z",
}
ORIGINAL = "def fee(value):\n    adjusted = value + 25\n    return adjusted\n"
COPY = "def charge(value):\n    adjusted = value + 25\n    return adjusted\n"
DIFFERENT = "def one():\n    return 1\n\ndef two():\n    return 2\n"


def git(root, *args):
    return subprocess.check_output(
        ["git", "-C", str(root), *args], env=GIT_ENV, stderr=subprocess.PIPE
    ).decode().strip()


def init(root):
    git(root, "init", "-q")
    git(root, "config", "commit.gpgsign", "false")


def cli(binary, root, tool, args, expected=None):
    process = subprocess.run(
        [str(binary), "--repo-root", str(root), tool.replace("_", "-"), "--input", "-", "--json"],
        input=json.dumps({"repo": "app", **args}),
        encoding="utf-8",
        capture_output=True,
        timeout=15,
    )
    if expected is not None:
        assert process.returncode == expected, (tool, process.returncode, process.stderr, process.stdout)
    elif process.returncode not in (0, 1):
        raise AssertionError((tool, process.returncode, process.stderr))
    return json.loads(process.stdout)


class Stdio:
    def __init__(self, binary, root):
        self.process = subprocess.Popen(
            [str(binary), "--repo-root", str(root), "mcp", "serve"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            encoding="utf-8",
        )
        self.next_id = 1
        self.request("initialize", {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": {"name": "sci-acceptance", "version": "1"},
        })
        self.send({"method": "notifications/initialized"})
        listing = self.request("tools/list", {})["tools"]
        assert len(listing) == 16
        self.schemas = {tool["name"]: tool for tool in listing}
        for tool in listing:
            assert tool["inputSchema"]["type"] == "object"
            assert tool["outputSchema"]["properties"]["tool"]["const"] == tool["name"]

    def send(self, body):
        self.process.stdin.write(json.dumps({"jsonrpc": "2.0", **body}) + "\n")
        self.process.stdin.flush()

    def request(self, method, params):
        request_id = self.next_id
        self.next_id += 1
        self.send({"id": request_id, "method": method, "params": params})
        assert select.select([self.process.stdout], [], [], 15)[0], (method, "no MCP response")
        line = self.process.stdout.readline()
        assert line, (method, self.process.poll())
        reply = json.loads(line)
        assert reply["id"] == request_id, reply
        return reply.get("result", reply)

    def call(self, tool, args):
        result = self.request("tools/call", {"name": tool, "arguments": {"repo": "app", **args}})
        assert not result.get("isError"), result
        assert "structuredContent" in result, result
        return result["structuredContent"]

    def close(self):
        self.process.stdin.close()
        self.process.wait(timeout=5)
        assert self.process.returncode == 0, self.process.stderr.read()


def scenario(binary, transport):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        init(root)
        (root / ".sci-gate.toml").write_bytes((FIXTURES / "policy.toml").read_bytes())
        (root / "fees.py").write_text(ORIGINAL)
        (root / "constants.py").write_text(DIFFERENT)
        (root / "billing.py").write_text("from fees import fee\n\ndef total(amount):\n    return fee(amount)\n")
        git(root, "add", ".")
        git(root, "commit", "-qm", "base")
        base = git(root, "rev-parse", "HEAD")
        stdio = Stdio(binary, root) if transport == "mcp" else None
        transcript = []

        def call(tool, **args):
            result = stdio.call(tool, args) if stdio else cli(binary, root, tool, args)
            assert result["schema_version"] == "1.0", result
            assert result["tool"] == tool, result
            result.pop("execution_time_ms")
            transcript.append(result)
            return result

        try:
            indexed = call("index_repository", head=base)
            assert indexed["data"]["indexed_functions"] == 4, indexed
            base_id = indexed["snapshot_id"]
            draft = COPY.replace("charge", "draft_only")
            found = call("find_existing_implementation", snapshot_id=base_id,
                         query={"source": draft, "language": "python"}, limit=3)
            assert found["similar_candidates"][0]["location"]["path"] == "fees.py", found
            cache = root / ".git" / "sci-v1"
            for file in cache.iterdir():
                assert b"draft_only" not in file.read_bytes(), file

            # Arbitrary byte slices resolve even when there is no index hit for the fragment.
            one = {"path": "fees.py", "start_byte": 0, "end_byte": len(ORIGINAL.rstrip())}
            two = {"path": "fees.py", "start_byte": ORIGINAL.index("adjusted"), "end_byte": len(ORIGINAL.rstrip())}
            comparison = call("compare_chunks", snapshot_id=base_id, left=one, right=two)
            assert set(("similarity_pct", "is_duplicate", "factorizability_score")) <= comparison.keys()
            assert comparison["locations"][1]["start_byte"] == two["start_byte"], comparison

            (root / "charge.py").write_text(COPY.replace("25", "26"))
            (root / "fees.py").write_text("# Public fee calculation\n" + ORIGINAL.replace("25", "26"))
            # Changing the exported fee invalidates its importer through the graph.
            updated = call("update_index", base=base, head="WORKTREE")
            assert updated["data"]["complete"], updated
            assert set(updated["data"]["changed_paths"]) == {"charge.py", "fees.py"}, updated
            assert "billing.py" in updated["data"]["invalidated_paths"], updated
            head_id = updated["snapshot_id"]
            policy_path = root / ".sci-gate.toml"
            policy_path.write_text(policy_path.read_text().replace('mode = "enforce"', 'mode = "advisory"'))
            gate = call("check_diff", base=base, head="WORKTREE")
            assert gate["data"]["report_id"], gate
            assert gate["data"]["policy_changed"], gate
            report = call("get_gate_report", report_id=gate["data"]["report_id"])
            assert report["data"]["gates"] == gate["data"]["gates"], report
            coverage = call("get_analysis_coverage", snapshot_id=head_id)
            assert coverage["data"]["function_count"] == 5, coverage

            functions = [{"function_id": name} for name in ("constants.py::one#0", "constants.py::two#0")]
            relation = call("compare_functions", snapshot_id=head_id, left=functions[0], right=functions[1])
            assert relation["data"]["relation"] == "different", relation
            proof = call("prove_equivalence", snapshot_id=head_id, left=functions[0], right=functions[0])
            assert proof["proof_level"] == "P4_DEMONSTRATED", proof
            assert proof["data"]["certificate"]["profile"], proof
            partial = call("prove_equivalence", snapshot_id=head_id, left=functions[0], right=functions[1], domain=["external(x)"])
            assert partial["verdict"] == "UNKNOWN" and partial["data"]["backend"] is None, partial
            ir = call("inspect_semantic_ir", snapshot_id=head_id, target=functions[0], normalization="N2")
            assert ir["data"]["nodes"], ir
            cost = call("estimate_resource_cost", snapshot_id=head_id, target=functions[0])
            assert cost["data"]["cpu"]["unit"] == "operations", cost
            call("compare_resource_cost", snapshot_id=head_id, left=functions[0], right=functions[1])
            call("find_duplicates", snapshot_id=head_id)
            verified = call("find_factorizable_duplicates", snapshot_id=head_id, limit=3)
            assert verified["data"] == {"findings": [], "truncated": False}, verified
            scan = call("scan_repo", snapshot_id=head_id)
            assert "refactoring_hotspots" in scan and "optimization_hotspots" in scan, scan
            metrics = call("get_duplication_metrics", base=base, head="WORKTREE")
            assert metrics["data"]["totals"]["eligible_functions"] == 5, metrics
            assert metrics["data"]["totals"]["duplicated_tokens"] <= metrics["data"]["totals"]["eligible_tokens"], metrics

            if stdio:
                malformed = stdio.request("tools/call", {"name": "compare_chunks", "arguments": {"repo": "app", "left": {"path": "../other.py", "start_byte": 0, "end_byte": 4}, "right": one}})
                assert malformed["error"]["code"] == -32602, malformed
            else:
                malformed = subprocess.run([str(binary), "--repo-root", str(root), "compare-chunks", "--input", "-", "--json"],
                                           input='{"repo":"app"}', text=True, capture_output=True)
                assert malformed.returncode == 2 and not malformed.stdout, malformed
        finally:
            if stdio:
                stdio.close()
        return transcript


def timeout_scenario(binary):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        init(root)
        (root / ".sci-gate.toml").write_bytes((FIXTURES / "policy.toml").read_bytes())
        for i in range(120):
            (root / f"module_{i}.py").write_text("".join(
                f"def bill_{j}(values):\n    total = 0\n    for value in values:\n        total += value + {i * 50 + j}\n    return total\n\n"
                for j in range(12)
            ))
        git(root, "add", ".")
        git(root, "commit", "-qm", "base")
        args = {"head": "HEAD", "timeout_ms": 180}
        value = cli(binary, root, "index_repository", args, expected=1)
        assert value["verdict"] == "UNKNOWN" and value["reason"]["code"] == "TIMEOUT", value
        assert value["data"]["complete"] is False, value
        assert value["data"].get("processed_files", 0) + value["data"].get("captured_files", 0) > 0, value
        assert value["execution_time_ms"] < 280, value
        stdio = Stdio(binary, root)
        try:
            result = stdio.call("index_repository", args)
            assert result["reason"]["code"] == "TIMEOUT", result
            assert result["data"]["complete"] is False, result
            assert result["data"].get("processed_files", 0) + result["data"].get("captured_files", 0) > 0, result
        finally:
            stdio.close()
        missing = cli(binary, root, "update_index", {"base": "HEAD", "head": "WORKTREE"}, expected=1)
        assert missing["reason"]["code"] == "STALE_INDEX", missing


if __name__ == "__main__":
    executable = Path(sys.argv[1]).resolve()
    cli_first = scenario(executable, "cli")
    mcp_first = scenario(executable, "mcp")
    assert cli_first == mcp_first, [(a["tool"], a, b) for a, b in zip(cli_first, mcp_first) if a != b]
    assert cli_first == scenario(executable, "cli"), "CLI output changed on replay"
    assert mcp_first == scenario(executable, "mcp"), "MCP output changed on replay"
    timeout_scenario(executable)
    print(f"{len(cli_first)} responses matched across CLI/MCP and two independent replays; timeout and validation passed")
