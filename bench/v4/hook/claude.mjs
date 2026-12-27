#!/usr/bin/env node
// Claude Code hook. In .claude/settings.json:
//   {"hooks": {"PreToolUse": [{"matcher": "Edit|Write|MultiEdit", "hooks": [{"type": "command", "command": "node <path>/claude.mjs"}]}]}}
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { refusal } from "./check.mjs";

const call = JSON.parse(readFileSync(0, "utf8"));
const text = refusal(call.cwd, call.tool_name, call.tool_input, join(tmpdir(), `reuse-${call.session_id}.json`));
if (text) {
  console.log(JSON.stringify({ hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: text } }));
}
