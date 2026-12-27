#!/usr/bin/env node
"use strict";
import def, { a, b as c, default as d, "x-y" as e } from "./mod.js";
import * as ns from "lodash/fp";
import data from "./data.json" with { type: "json" };
import "side-effect";
export { a, c as renamed, d as default };
export { f as g, h } from "./other.js";
export * from "./all.js";
export * as everything from "./all.js";
export const one = 1, two = 2;
const fs = require("fs"), { join, resolve: res } = require("path");
const { deep: { er } = {}, ...others } = require("./deep");
var old;

@decorated
@pkg.registered("name", { flag: true })
export class Shape extends mixin(Base) {
  static #count = 0;
  "quoted name" = 1;
  [computed()] = 2;
  side;
  static {
    Shape.#count++;
  }
  constructor(a, b = 1, { c, d: [e2] = [] }, ...rest) {
    super(a);
    this.a = this.#secret(b);
  }
  @logged get area() { return this.side ** 2; }
  set area(v) {}
  static async *load(path) { yield* other(); yield; yield 1; }
  #secret(x) { return #count in x; }
  async [Symbol.iterator]() {}
  "quoted-method"() {}
}

export default function* named() {}

function flow(xs, y) {
  debugger;
  let total = 0, i, j;
  outer: for (i = 0, j = 10; i < j; i++, --j) {
    if (xs[i] == null || !y) continue outer;
    else if (i >= 3 && i !== 4) break outer;
    else total += (-i * j) / 2 % 3 << 1 | ~i & 5 ^ 6 >> 1 >>> 0;
  }
  for (;;) break;
  for (const [k, v] of Object.entries(xs)) console.log(k, v);
  for (const k in xs) if (k in y) delete y[k];
  for (total of xs);
  while (i--) total ??= 1;
  do { total ||= 2; } while (total < 3);
  switch (typeof y) {
    case "a":
    case "b": {
      total = 1;
      break;
    }
    case "c":
      total = 2;
    default:
      void 0;
  }
  try { risky(); } catch ({ message }) { throw new Error(message); } finally { close(); }
  try { risky(); } catch { }
  with (Math) { x = cos(PI); }
  a = b = 0;
  [i, j] = [j, i];
  ({ i, j: total, k: xs[0], z = 3, ...y } = y);
  const holes = [, 1, , 2, ...xs];
  const o = { a, b: 1, "c d": 2, 3: 4, [k()]: 5, m() {}, get p() { return 1; }, async *q() {}, ...y };
  const t = `plain`, u = `x ${a + 1} y ${`in ${b}`}`, w = tag`z ${c}`;
  const n = [1, 0x1f, 1.5, 1e3, 10n, 0b11, .5];
  const re = /a[/]b/gi, nul = null, und = undefined, yes = true;
  const lam = x => x + 1, lam2 = async (x, y = 2) => { await x; }, fe = function inner() {};
  const Anon = class extends Base {};
  y?.a?.[0]?.(1);
  new Foo;
  new ns.Foo(1, ...xs);
  import("./lazy.js").then((m) => m.default);
  import(name);
  import.meta.url, new.target;
  total instanceof Foo ? a : b, c;
  return i, j;
}

async function more() {
  using file = open(1);
  await using db = connect();
  for await (const chunk of stream) use(chunk);
}

const view = (
  <>
    <Foo.Bar a="x &amp; y" b={1} {...props} disabled data-id='3' xlink:href={<i />}>
      Tom &amp; Jerry {name} {/* note */} {...kids}
      <input disabled />
      <svg:rect />
    </Foo.Bar>
  </>
);
