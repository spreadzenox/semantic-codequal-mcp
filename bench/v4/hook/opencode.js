// opencode 2.x plugin: put this directory's two files in .opencode/plugins/ (or ~/.config/opencode/plugins/).
import { join } from "node:path";
import { tmpdir } from "node:os";
import { refusal } from "./lib/check.mjs";

export default {
  id: "reuse-before-writing",
  setup: async (ctx) => {
    await ctx.tool.hook("execute.before", async (call) => {
      if (!["edit", "write", "multiedit"].includes(call.tool)) return;
      const text = refusal(process.cwd(), call.tool, call.input, join(tmpdir(), `reuse-${call.sessionID}.json`));
      if (text) throw new Error(text);
    });
  },
};
