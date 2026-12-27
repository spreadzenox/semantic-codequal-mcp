import type { A, B as C } from "./types";
import { type D, E } from "@scope/pkg/sub";
import fs = require("fs");
import Alias = Name.Space.Inner;
export type { A };
export = fs;
export as namespace Lib;

declare module "ext" { export function f(x: number): string; }
declare module "bare";
declare global { interface Window { app: App; } }
declare const VERSION: string;
declare function ambient(this: Window, x?: number): asserts x is number;
namespace Outer.Inner { export const x = 1; }

const enum Color { Red, Green = 1 << 1, "Dark Blue" = "db" }

export type Id<T = string> = T | number;
type Point = { readonly x: number; y?: number; [key: string]: unknown; move(dx: number): void };
type Fn = (a: string, ...rest: number[]) => a is string;
type Ctor = abstract new (x: number) => object;
type Mapped<T> = { readonly [K in keyof T as `get${K}`]?: T[K] extends infer U extends string ? U : never };
type Tup = [a: string, b?: number, ...rest: boolean[]];
type Misc = typeof import("./x") | typeof x.y | unique symbol | "a b" | -1 | null | this | readonly string[] | (A & B) | import("m").T;

interface Shape<T> extends Base<T>, ns.Other {
  (x: number): string;
  new (x: number): Shape<T>;
  readonly name: string;
  get area(): number;
  method?<U>(u: U): void;
}

@Component({ selector: "x" })
export abstract class Widget<T extends object> extends Base<T, string> implements One, ns.Two<T> {
  @Input() name!: string;
  private readonly count: number = 0;
  declare static y: number;
  accessor z = 1;
  [key: string]: any;
  constructor(private readonly svc: Service, @Inject(TOKEN) public token?: Token) { super(); }
  abstract draw(ctx: Ctx): void;
  over(x: string): void;
  over(x: number): void;
  over(x: any) {}
  @HostListener("click", ["$event"]) protected override async onClick(e: Event): Promise<void> {}
}

function generic<T,>(x: T, { a, b }: P = {}): x is string {
  const m = new Map<string, number[]>();
  const y = x as unknown as T, z = <T>x, w = { a: 1 } as const, v = { b: 2 } satisfies P;
  let definite!: string;
  const inst = make<string>;
  y!.a!.b?.<T>(1);
  call<T>(x!);
  try { f(); } catch (e: unknown) { }
  return true;
}
export default class {}
