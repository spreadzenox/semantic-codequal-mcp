// SPDX-License-Identifier: MIT OR Apache-2.0
// TypeScript (Node type stripping) behavioral probe harness (independently authored microprograms).
// Input: TSV lines `id<TAB>op<TAB>arg...`; output: `id<TAB><outcome JSON>`.
// Every scalar leaf is a string (floats as IEEE-754 bit hex, strings as UTF-8 hex).
import * as fs from "node:fs";

type Enc = unknown[];
type Outcome = { kind: string; value?: Enc; type?: string; trace?: string[] };

let TRACE: string[] = [];

class Unsupported extends Error {}

class Raw {
  value: Enc;
  constructor(value: Enc) {
    this.value = value;
  }
}

function bits(x: number): string {
  if (Number.isNaN(x)) return "7ff8000000000000";
  const view = new DataView(new ArrayBuffer(8));
  view.setFloat64(0, x);
  return view.getBigUint64(0).toString(16).padStart(16, "0");
}

function enc(v: unknown): Enc {
  if (v === null) return ["null"];
  if (v === undefined) return ["undefined"];
  if (typeof v === "boolean") return ["bool", v ? "true" : "false"];
  if (typeof v === "number") return ["f64", bits(v)];
  if (typeof v === "bigint") return ["bigint", v.toString()];
  if (typeof v === "string") return ["str", Buffer.from(v, "utf8").toString("hex")];
  if (Array.isArray(v)) return ["list", ...v.map(enc)];
  throw new TypeError("unencodable " + typeof v);
}

function fromBits(hex: string): number {
  const view = new DataView(new ArrayBuffer(8));
  view.setBigUint64(0, BigInt("0x" + hex));
  return view.getFloat64(0);
}

function parseArg(tok: string): unknown {
  const i = tok.indexOf(":");
  const tag = tok.slice(0, i);
  const body = tok.slice(i + 1);
  switch (tag) {
    case "i":
      return Number(body);
    case "f":
      return fromBits(body);
    case "s":
      return Buffer.from(body, "hex").toString("utf8");
    case "b":
      return body === "1";
    case "L":
      return body === "" ? [] : body.split(",").map(Number);
    case "F":
      return body === "" ? [] : body.split(",").map(fromBits);
    case "S":
      return body === "" ? [] : body.split(",").map((h) => Buffer.from(h, "hex").toString("utf8"));
    default:
      throw new Error("bad token " + tok);
  }
}

const t = (label: string): number => TRACE.push(label);

// deno-lint-ignore no-explicit-any
const OPS: Record<string, (...args: any[]) => unknown> = {
  // division
  quot: (a, b) => Math.trunc(a / b),
  slash: (a, b) => a / b,
  rem: (a, b) => a % b,
  fdiv: (x, y) => x / y,
  // entiers
  add: (a, b) => a + b,
  mul: (a, b) => a * b,
  add32: (a, b) => (a + b) | 0,
  neg: (a) => -a,
  parse: (s) => Number(s),
  shl: (a, n) => a << n,
  shr: (a, n) => a >> n,
  // flottants
  fadd: (x, y) => x + y,
  fmul: (x, y) => x * y,
  round: (x) => Math.round(x),
  ftoi: (x) => Math.trunc(x),
  fstr: (x) => String(x),
  // egalite
  feq: (x, y) => x === y,
  self_eq: (x) => x === x,
  eq_int_float: (a, x) => a == x,
  eq_str_int: (s, a) => s == a,
  eq_bool_int: (b, a) => b == a,
  big_eq: (a, b) => a === b,
  identity_fresh: () => {
    const a = [1];
    const b = [1];
    return [a == b, a === b];
  },
  // chaines
  len: (s) => s.length,
  cp_count: (s) => [...s].length,
  first_unit: (s) => s.charCodeAt(0),
  upper: (s) => s.toUpperCase(),
  str_eq: (a, b) => a === b,
  str_lt: (a, b) => a < b,
  slice_prefix: (s, n) => s.slice(0, n),
  str_plus_int: (s, a) => s + a,
  // nul_et_indefini
  missing_key: () => {
    const d: Record<string, number> = { a: 1 };
    return d["k"];
  },
  missing_key_soft: () => {
    const d: Record<string, number> = { a: 1 };
    return d["k"];
  },
  null_eq: () => null == undefined,
  wrapped_null_is_null: () => {
    const x: null = null;
    const y: null = x;
    return y === null;
  },
  null_plus_one: () => {
    const x: any = null;
    return x + 1;
  },
  undefined_plus_one: () => {
    const x: any = undefined;
    return x + 1;
  },
  null_truthy: () => !!null,
  or_default: (x) => x || 5,
  absent_default: () => {
    const x: number | null = null;
    return x ?? 5;
  },
  unbound_read: () => {
    const read = () => x;
    const value = read();
    let x = 1;
    return value + x;
  },
  // tri
  sort_ints: (xs) => xs.slice().sort(),
  sort_stable: (keys: number[]) => keys.map((_, i) => i).sort((a, b) => keys[a] - keys[b]),
  sort_inplace: (xs) => {
    const a = xs.slice();
    const r = a.sort((p, q) => p - q);
    return new Raw(["list", r === a ? ["receiver"] : enc(r), enc(a)]);
  },
  sort_copy: (xs) => {
    const a = xs.slice();
    const b = a.toSorted((p, q) => p - q);
    return [b, a];
  },
  sort_floats: (xs) => xs.slice().sort((a, b) => a - b),
  sort_strings: (xs) => xs.slice().sort(),
  // exceptions
  finally_on_error: () => {
    try {
      t("body");
      throw new Error("boom");
    } finally {
      t("cleanup");
    }
  },
  cleanup_lifo: () => {
    try {
      try {
        t("body");
      } finally {
        t("c2");
      }
    } finally {
      t("c1");
    }
    return 0;
  },
  finally_override: () => {
    try {
      t("body");
      return 1;
    } finally {
      t("cleanup");
      // eslint-disable-next-line no-unsafe-finally
      return 2;
    }
  },
  index_oob: (i) => [1, 2, 3][i],
  parse_error: (s) => Number(s),
  arg_order: () => {
    const a = () => (t("a"), 1);
    const b = () => {
      t("b");
      throw new Error("b");
    };
    const c = () => (t("c"), 3);
    const f = (x) => (t("f"), x);
    return f(a(), b(), c());
  },
  error_in_cleanup: () => {
    try {
      t("body");
      throw new Error("first");
    } finally {
      t("cleanup");
      // eslint-disable-next-line no-unsafe-finally
      throw new TypeError("second");
    }
  },
  catch_resume: () => {
    try {
      t("body");
      throw new Error("boom");
    } catch {
      t("handler");
    }
    return 1;
  },
  // alias
  assign_mutate: () => {
    const a = [1, 2, 3];
    const b = a;
    b[0] = 9;
    return [a, b];
  },
  slice_mutate: () => {
    const a = [1, 2, 3];
    const b = a.slice(0, 2);
    b[0] = 9;
    return [a, b];
  },
  shallow_copy_nested: () => {
    const a = [[1], [2]];
    const b = [...a];
    b[0][0] = 9;
    return a;
  },
  append_alias: () => {
    const a = [0, 0, 0];
    const b = a.slice(0, 1).concat([7]);
    return [a, b];
  },
  default_arg: () => {
    const f = (x: number[] = []): number[] => {
      x.push(1);
      return x;
    };
    f();
    return f();
  },
  loop_closures: () => {
    const fs: Array<() => number> = [];
    for (let i = 0; i < 3; i++) fs.push(() => i);
    return fs.map((f) => f());
  },
};

function errorName(e: unknown): string {
  if (e !== null && typeof e === "object" && e.constructor) return e.constructor.name;
  return typeof e;
}

function runCase(op: string, args: unknown[]): Outcome {
  TRACE = [];
  let out: Outcome;
  try {
    const fn = OPS[op];
    if (fn === undefined) throw new Unsupported();
    const value = fn(...args);
    out = { kind: "value", value: value instanceof Raw ? value.value : enc(value) };
  } catch (e) {
    out = e instanceof Unsupported ? { kind: "unsupported" } : { kind: "exception", type: errorName(e) };
  }
  out.trace = TRACE.slice();
  return out;
}

function canonical(v: unknown): string {
  if (Array.isArray(v)) return "[" + v.map(canonical).join(",") + "]";
  if (v !== null && typeof v === "object") {
    return "{" + Object.keys(v).sort().map((k) => JSON.stringify(k) + ":" + canonical((v as Record<string, unknown>)[k])).join(",") + "}";
  }
  return JSON.stringify(v);
}

function main(): void {
  const meta = { runtime: "node-" + process.versions.node, word_bits: "64", machine: process.arch };
  const lines = ["#meta\t" + canonical(meta)];
  const text = fs.readFileSync(process.argv[2], "ascii");
  for (const raw of text.split("\n")) {
    if (raw === "") continue;
    const [id, op, ...tokens] = raw.split("\t");
    const out = runCase(op, tokens.map(parseArg));
    lines.push(id + "\t" + canonical(out));
  }
  process.stdout.write(lines.join("\n") + "\n");
}

main();
