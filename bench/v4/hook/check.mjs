// The refusal that shows. Shared by the two clients: opencode.js (plugin) and claude.mjs (PreToolUse).
// Given a write the agent is about to make, returns the text of the refusal, or null.
import { spawnSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, isAbsolute, join, relative, resolve } from "node:path";

const BINARY = process.env.REUSE_BINARY || "/tools/reuse";
const LOG = process.env.REUSE_LOG;
const MAX_LINES = 60;

/** Content of the file once the call is done, or null when the call is not a write we can read. */
export function after(root, tool, input) {
  const file = input.path ?? input.filePath ?? input.file_path;
  if (typeof file !== "string") return null;
  const path = isAbsolute(file) ? file : resolve(root, file);
  const rel = relative(root, path);
  if (rel.startsWith("..")) return null;
  const now = existsSync(path) ? readFileSync(path, "utf8") : "";
  if (typeof input.content === "string") return { rel, text: input.content };
  const edits = input.edits ?? [input];
  let text = now;
  for (const e of edits) {
    const from = e.oldString ?? e.old_string, to = e.newString ?? e.new_string;
    if (typeof from !== "string" || typeof to !== "string") return null;
    if (from === "") { text = to; continue; }
    if (!text.includes(from)) return null; // the client will say so itself
    text = e.replaceAll ?? e.replace_all ? text.split(from).join(to) : text.replace(from, () => to);
  }
  return { rel, text };
}

export function refusal(root, tool, input, memory) {
  const began = Date.now();
  const next = after(root, tool, input);
  if (!next) return null;
  const run = spawnSync(BINARY, ["check", root, next.rel], { input: next.text, encoding: "utf8", timeout: 20000, maxBuffer: 1 << 26 });
  let answer = { new: [], refuse: false };
  try { answer = JSON.parse(run.stdout); } catch { /* never block on our own failure */ }
  const known = existsSync(memory) ? JSON.parse(readFileSync(memory, "utf8")) : [];
  const fresh = answer.new.filter((n) => n.existing.length && !known.includes(`${next.rel}:${n.function}`));
  if (LOG) {
    appendFileSync(LOG, JSON.stringify({ ms: Date.now() - began, tool, file: next.rel, refused: fresh.length > 0, failed: run.status !== 0,
      new: answer.new.map((n) => ({ function: n.function, existing: n.existing.map(({ source, ...x }) => x) })) }) + "\n");
  }
  if (!fresh.length) return null;
  mkdirSync(dirname(memory), { recursive: true });
  writeFileSync(memory, JSON.stringify([...known, ...fresh.map((n) => `${next.rel}:${n.function}`)]));
  const shown = fresh.map((n) => `You are writing \`${n.function}\`. This repository already has:\n\n` + n.existing.map((e) => {
    const lines = e.source.split("\n");
    const cut = lines.length > MAX_LINES ? [...lines.slice(0, MAX_LINES), `… (${lines.length - MAX_LINES} more lines)`] : lines;
    return `${e.file}:${e.line}\n\`\`\`\n${cut.join("\n")}\n\`\`\``;
  }).join("\n\n"));
  return "Write not applied, once: part of this code may already exist.\n\n" + shown.join("\n\n") +
    "\n\nIf one of these does part of the work, import it and call it instead of writing it again. " +
    "If none fits, send the same write again: it will be accepted.";
}
