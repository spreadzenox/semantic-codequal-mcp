import { performance } from "node:perf_hooks";
import { pathToFileURL } from "node:url";
import path from "node:path";
import process from "node:process";

const repo = process.cwd();
const mod = await import(pathToFileURL(path.join(repo, "src", "summary.js")).href);

function buildInput(n) {
  return Array.from({ length: n }, (_, i) => ({ id: i, currency: "USD", amountCents: 100 + i, status: "posted" }));

}

const sizes = (process.env.HIDDEN_SIZES || "128,512,2048")
  .split(",")
  .map((value) => Number.parseInt(value, 10))
  .filter((value) => Number.isInteger(value) && value > 0);

const out = { sizes: [] };
for (const n of sizes) {
  const data = buildInput(n);
  mod.summarizeTransactions(data);
  let best = Infinity;
  for (let repeat = 0; repeat < 3; repeat += 1) {
    const start = performance.now();
    const result = mod.summarizeTransactions(data);
    const elapsed = performance.now() - start;
    if (elapsed < best) best = elapsed;
    void result;
  }
  out.sizes.push({ n, metrics: { elapsed_ms: Number(best.toFixed(6)) } });
}
console.log(JSON.stringify(out));
