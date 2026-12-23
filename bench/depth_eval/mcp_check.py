"""What an agent reads: call the MCP server over stdio and print the learned fields.

    python bench/depth_eval/mcp_check.py --sci <sci> --models <dir> --repo <git repo> \
        --left path.py:START:END --right other.py:START:END [--depth 2]

Starts `sci mcp serve`, runs `initialize`, lists the tools (checks that every analysis
tool documents `depth`), then calls `compare_chunks` on the two byte ranges and prints
the text block and the structured content the client receives. Exit code 1 when the
calibrated probability, the abstention reason or the depth are missing from what the
agent reads.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys

DEPTH_TOOLS = {
    "compare_chunks",
    "scan_repo",
    "check_diff",
    "find_duplicates",
    "find_existing_implementation",
    "estimate_resource_cost",
    "index_repository",
    "update_index",
}


class Server:
    def __init__(self, sci, repo, env):
        self.process = subprocess.Popen(
            [sci, "--repo-root", repo, "mcp", "serve"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            env=env,
            text=True,
        )
        self.next = 0

    def request(self, method, params=None):
        self.next += 1
        message = {"jsonrpc": "2.0", "id": self.next, "method": method, "params": params or {}}
        self.process.stdin.write(json.dumps(message) + "\n")
        self.process.stdin.flush()
        while True:
            line = self.process.stdout.readline()
            if not line:
                raise SystemExit("the server closed its output")
            reply = json.loads(line)
            if reply.get("id") == self.next:
                return reply

    def notify(self, method):
        self.process.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method}) + "\n")
        self.process.stdin.flush()

    def close(self):
        self.process.stdin.close()
        self.process.wait(timeout=30)


def span(text):
    path, start, end = text.rsplit(":", 2)
    return {"path": path, "start_byte": int(start), "end_byte": int(end)}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--sci", required=True)
    parser.add_argument("--models", required=True)
    parser.add_argument("--repo", required=True)
    parser.add_argument("--left", required=True, type=span)
    parser.add_argument("--right", required=True, type=span)
    parser.add_argument("--depth", type=int, default=2)
    args = parser.parse_args(argv)
    env = dict(os.environ, SCI_MODEL_DIR=args.models)
    env.pop("SCI_EMBEDDINGS", None)
    server = Server(args.sci, args.repo, env)
    hello = server.request(
        "initialize",
        {"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "mcp_check", "version": "1"}},
    )
    server.notify("notifications/initialized")
    tools = {tool["name"]: tool for tool in server.request("tools/list")["result"]["tools"]}
    undocumented = sorted(name for name in DEPTH_TOOLS if "depth" not in tools[name]["inputSchema"].get("properties", {}))
    reply = server.request(
        "tools/call",
        {
            "name": "compare_chunks",
            "arguments": {"repo": ".", "left": args.left, "right": args.right, "depth": args.depth},
        },
    )
    server.close()
    result = reply.get("result") or {}
    text = "".join(block.get("text", "") for block in result.get("content") or [])
    read = json.loads(text) if text.strip().startswith("{") else {}
    learned = (read.get("data") or {}).get("ml") or {}
    structured = ((result.get("structuredContent") or {}).get("data") or {}).get("ml") or {}
    summary = {
        "protocol": (hello.get("result") or {}).get("protocolVersion"),
        "tools": len(tools),
        "depth_undocumented": undocumented,
        "depth_description": tools["compare_chunks"]["inputSchema"]["properties"].get("depth", {}).get("description"),
        "verdict": read.get("verdict"),
        "text_block": {
            key: learned.get(key)
            for key in ("depth", "p_duplicate", "is_duplicate", "abstained", "reason", "p_factorizable", "model_name")
        },
        "structured_content_matches": structured == learned if structured else None,
    }
    print(json.dumps(summary, indent=1))
    missing = [key for key in ("depth", "p_duplicate", "abstained") if key not in learned]
    if "reason" not in learned:
        missing.append("reason")
    if missing or undocumented:
        print("missing from what the agent reads:", missing, undocumented, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
