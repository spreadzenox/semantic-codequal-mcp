// opencode 2.x plugin for the product's hook: hands each write to `sci hook` in Claude Code's format
// and turns its refusal into the plugin's. Claude Code needs no adapter: its PreToolUse hook is `sci hook`.
import { spawnSync } from "node:child_process";
import { appendFileSync } from "node:fs";

const BINARY = process.env.SCI_BINARY || "/tools/sci";
const LOG = process.env.REUSE_LOG;

export default {
  id: "sci-before-writing",
  setup: async (ctx) => {
    await ctx.tool.hook("execute.before", async (call) => {
      if (!["edit", "write", "multiedit"].includes(call.tool)) return;
      const root = process.cwd(), began = Date.now();
      const run = spawnSync(BINARY, ["hook", "--repo", root], {
        input: JSON.stringify({ session_id: call.sessionID, cwd: root, hook_event_name: "PreToolUse", tool_name: call.tool, tool_input: call.input }),
        encoding: "utf8", timeout: 60000, maxBuffer: 1 << 26,
      });
      let text = "";
      try { text = JSON.parse(run.stdout).hookSpecificOutput.permissionDecisionReason; } catch { /* nothing to say, or our own failure: the write goes on */ }
      if (LOG) {
        const parts = text.split(/^You are writing `/m).slice(1).map((p) => ({
          function: p.slice(0, p.indexOf("`")),
          existing: [...p.matchAll(/^(\S[^\n]*?):(\d+) `([^`\n]+)` \((\d+) % likely/gm)].map((m) => ({ file: m[1], line: +m[2], name: m[3], sure: +m[4] / 100 })),
        }));
        appendFileSync(LOG, JSON.stringify({ ms: Date.now() - began, tool: call.tool, file: call.input.path ?? call.input.filePath ?? call.input.file_path,
          refused: Boolean(text), failed: run.status !== 0, new: parts }) + "\n");
      }
      if (text) throw new Error(text);
    });
  },
};
