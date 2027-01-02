//! Small projects, one trap each: the target of the last call of `main.*`.
use sci_resolve::{read, rules, unit::Unit, Answer, Packages, Project};
use std::collections::HashSet;

/// Just enough of the language for what is asked below.
const LIB: &str = r#"
interface Array<T> { map<U>(f: (value: T, index: number) => U): U[]; push(...items: T[]): number; [Symbol.iterator](): Iterator<T>; }
interface Iterator<T> { next(): T; }
interface String { trim(): string; split(by: string): string[]; }
interface Number { toFixed(digits?: number): string; }
interface Object { toString(): string; }
interface Function { call(self: any, ...args: any[]): any; }
interface Promise<T> { then<R>(f: (value: T) => R | Promise<R>): Promise<R>; }
interface PromiseConstructor { new <T>(run: (done: (value: T) => void) => void): Promise<T>; resolve<T>(value: T): Promise<T>; }
declare var window: typeof globalThis;
declare var Promise: PromiseConstructor;
interface ObjectConstructor { assign<A, B>(a: A, b: B): A & B; }
declare var Object: ObjectConstructor;
type Partial<T> = { [P in keyof T]?: T[P] };
type Pick<T, K extends keyof T> = { [P in K]: T[P] };
type ReturnType<T extends (...args: any) => any> = T extends (...args: any) => infer R ? R : any;
"#;

fn unit(path: &str, source: &str, all: &HashSet<&str>, library: bool) -> Unit {
    if sci_resolve::is_manifest(path.rsplit('/').next().unwrap()) {
        return sci_resolve::manifest(path, source);
    }
    let tree = sci_langs::read(path, source).expect("an adapter");
    let module = (rules::of(tree.lang).module_of)(path, all);
    read(&tree, source, path, &module, library)
}

fn answer(files: &[(&str, &str)], libraries: &[(&str, &str)]) -> (String, Answer) {
    let all: HashSet<&str> = files.iter().map(|f| f.0).collect();
    let mut units: Vec<Unit> = files.iter().map(|(p, s)| unit(p, s, &all, false)).collect();
    units.push(unit("lib/lib.d.ts", LIB, &HashSet::new(), true));
    let pack = libraries.iter().filter(|l| l.0.starts_with("npm/"));
    units.extend(pack.map(|(p, s)| unit(p, s, &HashSet::new(), true)));
    let mut p = Project::new(units);
    let answers = p.resolve_with(&Packages {
        open: &|path| libraries.iter().find(|l| l.0 == path).map(|l| l.1.to_owned()),
        // `linked` is laid out as pnpm does.
        real: &|home| match home.rsplit_once("node_modules/") {
            Some((_, name @ ("linked" | "deep"))) => format!("node_modules/.pnpm/{name}@1/node_modules/{name}"),
            _ => home.to_owned(),
        },
        parse: &|path, source| sci_langs::read(path, source),
        classes: &|_, _| vec![],
    });
    let main = files.iter().position(|f| f.0.contains("main.")).expect("main");
    let calls = &p.units[main].calls;
    let last = (0..calls.len()).max_by_key(|i| (calls[*i].span.1, std::cmp::Reverse(calls[*i].span.0))).expect("a call");
    let answer = answers[main][last].clone();
    (p.name(&answer.target), answer)
}

fn last_call(files: &[(&str, &str)]) -> String {
    answer(files, &[]).0
}

/// Each line stands alone after `head`.
fn each(name: &str, head: &str, lines: &[(&str, &str)]) {
    for (line, expected) in lines {
        assert_eq!(last_call(&[(name, &format!("{head}\n{line}"))]), *expected, "{line}");
    }
}

const TRIM: &str = "lib/lib.String.trim";
const FIXED: &str = "lib/lib.Number.toFixed";

#[test]
fn types_that_are_written() {
    let head = "
        class Shape { area() { return 1 } twin(): this { return this } }
        class Square extends Shape { area() { return 2 } side = 'a' }
        interface Box<T> { value: T; open(): T }
        interface Box<T> { close(): void }
        type Pair = { left: Square, right: Shape };
        declare const box: Box<Square>;
        declare const pair: Pair;
        declare const one: Square | undefined;
        export {}";
    each("main.ts", head, &[
        ("new Square().area()", "main.Square.area"),
        ("new Square().twin().area()", "main.Square.area"),
        ("box.open().area()", "main.Square.area"),
        ("box.close()", "main.Box.close"),
        ("pair.right.area()", "main.Shape.area"),
        ("one?.area()", "main.Square.area"),
        ("one!.side.trim()", TRIM),
        ("(null as any as Partial<Pair>).left.area()", "main.Square.area"),
        ("(null as any as Pick<Pair, 'left'>).left.area()", "main.Square.area"),
        ("let k!: Pair['left']; k.area()", "main.Square.area"),
        ("function f(x: Shape | string) { if (typeof x === 'string') x.trim() }", TRIM),
        ("function f(x: Shape | string) { if (typeof x === 'string') return; x.area() }", "main.Shape.area"),
        ("function f(x: unknown) { if (x instanceof Square) x.area() }", "main.Square.area"),
        ("const k = Symbol(); class K { [k]: { a: string[] } = null as any }; new K()[k].a.push('x')", "lib/lib.Array.push"),
        ("const k = Symbol(); interface K { [k]: string[] }; declare const v: K; v[k].push('x')", "lib/lib.Array.push"),
        ("interface G {\n  <T>(x: T): T[]\n  // Two.\n  <T>(x: T, y: T): T\n}\ndeclare const g: G; g('a', 'b').trim()", TRIM),
        ("function is(x: any): x is Square { return true }; function f(x: Shape | string) { if (is(x)) x.area() }", "main.Square.area"),
    ]);
}

#[test]
fn what_generics_carry() {
    let head = "
        class A { run() { return 'x' } }
        function same<T>(x: T): T { return x }
        function first<T>(xs: T[]): T { return xs[0] }
        function make<T>(c: new () => T): T { return new c() }
        function pick(x: string): string; function pick(x: number): number; function pick(x: any): any { return x }
        async function later() { return new A() }
        export {}";
    each("main.ts", head, &[
        ("same(new A()).run()", "main.A.run"),
        ("first([new A()]).run()", "main.A.run"),
        ("make(A).run().trim()", TRIM),
        ("pick(1).toFixed()", FIXED),
        ("pick('a').trim()", TRIM),
        ("[new A()].map(a => a.run()).map(s => s.trim())", "lib/lib.Array.map"),
        ("[new A()].map(function (a) { return a.run().trim() })[0].split", "lib/lib.Array.map"),
        ("for (const a of [new A()]) a.run()", "main.A.run"),
        ("async function g() { (await later()).run() }", "main.A.run"),
        ("later().then(a => a.run()).then(s => { s.trim() })", "lib/lib.Promise.then"),
        ("let r!: ReturnType<typeof later>; r.then(a => a)", "lib/lib.Promise.then"),
        // The object type is read apart from the `infer` it holds.
        ("type In<T> = T extends { a: infer U } ? U : never; let v!: In<{ a: A }>; v.run()", "main.A.run"),
        // An alias written with itself.
        ("type Chain<F> = F & { [k in 'only' | 'skip']: Chain<F> }; let c!: Chain<{ (): A }>; c.only.skip().run()", "main.A.run"),
        // A mapped type only has the names it maps.
        ("type M = { [k in 'a']: A } & { b: string }; let m!: M; m.b.trim()", TRIM),
    ]);
}

#[test]
fn who_a_callback_is_given() {
    let head = "
        class A { run() {} }
        function on(f: (a: A) => void) {}
        const wrap = (body) => (ctx) => body({ ...ctx, a: new A(), n: 1 });
        export {}";
    each("main.ts", head, &[
        ("on(a => a.run())", "main.on"),
        ("on(function (a) { a.run() }); on(a => { a.run() })", "main.on"),
        ("function g() { const f: (a: A) => void = a => { a.run() }; f(new A()) }", "main.g.f"),
    ]);
    for (body, expected) in [("on(a => { a.run() })", "main.A.run"), ("wrap(({ a, n }) => { a.run() })", "main.A.run")] {
        // The call inside comes last once the outer one is a statement of its own.
        let source = format!("{head}\n{body}");
        let tree_order = answer_at(&[("main.ts", &source)], "a.run()");
        assert_eq!(tree_order, expected, "{body}");
    }
}

/// The target of the call written `text`.
fn answer_at(files: &[(&str, &str)], text: &str) -> String {
    let all: HashSet<&str> = files.iter().map(|f| f.0).collect();
    let mut units: Vec<Unit> = files.iter().map(|(p, s)| unit(p, s, &all, false)).collect();
    units.push(unit("lib/lib.d.ts", LIB, &HashSet::new(), true));
    let mut p = Project::new(units);
    let answers = p.resolve();
    let source = files[0].1;
    let at = p.units[0].calls.iter().position(|c| &source[c.span.0 as usize..c.span.1 as usize] == text).expect("the call");
    p.name(&answers[0][at].target)
}

#[test]
fn constants_that_hold_functions() {
    let head = "interface F { (a: string): string; (a: number): number } export {}";
    each("main.ts", head, &[
        ("const f: F = (a: any): any => a; f(1)", "main.f"),
        ("const f = ((a: any): any => a) as F; f(1)", "main.f"),
        ("const f: F = ((a: any): any => a) as F; f(1)", "main.f"),
        ("const f: F = ((a: any): any => a) as F; f(1).toFixed()", FIXED),
        // Nobody says which function it is.
        ("function g(f: () => void) { f() }", "? Value"),
        ("function g(o: { done: () => void }) { o.done() }", "? Value"),
        ("function g(x) { x.run() }", "? Parameter"),
    ]);
}

#[test]
fn modules() {
    let lib = ("src/lib/index.ts", "export * from './more'; export { A as default } from './more'; export const make = () => new B(); import { B } from './more'");
    let more = ("src/lib/more.ts", "export class A { run() {} } export class B { go() {} }");
    for (main, expected) in [
        ("import { A } from './lib'; new A().run()", "src/lib/more.A.run"),
        ("import A from './lib'; new A().run()", "src/lib/more.A.run"),
        ("import * as l from './lib/index.js'; l.make().go()", "src/lib/more.B.go"),
        ("import type { B } from '@/lib'; let b!: B; b.go()", "src/lib/more.B.go"),
        ("import { A } from '@me/lib'; new A().run()", "src/lib/more.A.run"),
        ("import { A } from '@me/lib/more'; new A().run()", "src/lib/more.A.run"),
        ("const f = async () => { const { A } = await import('./lib'); new A().run() }", "src/lib/more.A.run"),
        ("import x from 'unknown'; x.y()", "unknown.default.y"),
        ("import { from_ } from './from-lib'; from_()", "src/from-lib.from_"),
        ("import x from './icon.svg'; x()", "? Name"),
    ] {
        let files = [
            ("src/main.ts", main),
            lib,
            more,
            ("src/from-lib.ts", "export function from_() {}"),
            ("tsconfig.json", "{ \"compilerOptions\": { \"paths\": { \"@/*\": [\"./src/*\"] } } }"),
            ("src/lib/package.json", "{ \"name\": \"@me/lib\", \"exports\": { \".\": \"./dist/index.js\", \"./more\": \"./dist/more.js\" } }"),
        ];
        assert_eq!(last_call(&files), expected, "{main}");
    }
}

#[test]
fn javascript_before_classes() {
    let tool = ("tool.js", "function Tool(name) { this.name = 'x' }\nTool.prototype.run = function () { return this.name };\nTool.make = function () { return new Tool('a') };\nmodule.exports = Tool;\nmodule.exports.help = function () { return 'h' };");
    let parts = ("parts.js", "module.exports = { start() { this.stop() }, stop() { this.own() } }");
    for (main, expected) in [
        ("const Tool = require('./tool'); new Tool('a').run().trim()", TRIM),
        ("var Tool = require('./tool'); Tool.make().run()", "tool.Tool.run"),
        ("require('./tool').help()", "tool.help"),
        ("function A() { this.x = 1 }\nA.prototype = Object.create(require('./tool').prototype);\nnew A().run()", "tool.Tool.run"),
        ("var Tool = require('./tool');\nfunction A() { this.x = 1 }\nutil.inherits(A, Tool);\nnew A().run()", "tool.Tool.run"),
        ("class A { own() {} }\nObject.assign(A.prototype, require('./parts'));\nnew A().stop()", "parts.exports.stop"),
        ("var api = { a: function () { return 'x' }, b() { return this.a().trim() } };\napi.b()", "main.api.b"),
        ("window.make = function () { return 'x' };\nwindow.make()", "main.make"),
        ("/** @param {string} s */\nfunction f(s) { s.trim() }", TRIM),
        ("/** @type {Map<string, import('./tool')>} */ var t;\nfunction g() { return 'x' }\ng().trim()", TRIM),
        ("/** @typedef {{ a: string, go(n: number): string }} In\n * @typedef {import('./tool')} Tool */\n/** @param {In} i */\nfunction f(i) { i.go(1).trim() }", TRIM),
        ("/** @typedef {Object} In\n * @property {string[]} [list] - all */\n/** @param {In} i */\nfunction f(i) { i.list.map(g) }", "lib/lib.Array.map"),
        ("/** @param {Object} o\n * @param {string} o.name */\nfunction f(o) { o.name.trim() }", TRIM),
        // Every caller is seen, and says the same.
        ("function f(s) { s.trim() }\nf('a')", "main.f"),
    ] {
        assert_eq!(last_call(&[("main.js", main), tool, parts]), expected, "{main}");
    }
    let mixed = [("parts.js", parts.1), ("main.js", "class A { own() {} }\nObject.assign(A.prototype, require('./parts'))")];
    assert_eq!(answer_at(&mixed, "this.own()"), "main.A.own");
    let told = [("main.js", "/** @callback Then\n * @param {string} s\n * @returns {void} */\n/** @param {Then} t */\nfunction f(t) {}\nf(s => s.trim())")];
    assert_eq!(answer_at(&told, "s.trim()"), TRIM);
}

#[test]
fn built_files_come_from_sources() {
    let files = [("test/main.js", "require('../dist/tool').run()"), ("lib/tool.js", "exports.run = function () {}")];
    assert_eq!(last_call(&files), "lib/tool.run");
    let files = [
        ("test/main.js", "require('../').run()"),
        ("lib/index.js", "exports.run = function () {}"),
        ("package.json", "{ \"name\": \"tool\", \"main\": \"dist/index.js\" }"),
    ];
    assert_eq!(last_call(&files), "lib/index.run");
}

#[test]
fn packages_and_their_global_names() {
    let pack = [
        ("npm/jest/package.json", "{ \"name\": \"@types/jest\", \"types\": \"index.d.ts\" }"),
        ("npm/jest/index.d.ts", "declare var it: jest.It;\ndeclare namespace jest { interface It { (name: string, body: (done: Done) => void): void; only: It } interface Done { fail(): void } }"),
        ("npm/mocha/package.json", "{ \"name\": \"@types/mocha\" }"),
        ("npm/mocha/index.d.ts", "declare function it(name: string): void;"),
    ];
    let with = |main: &str, needs: &str| answer(&[("main.js", main), ("package.json", needs)], &pack).0;
    assert_eq!(with("it('a')", "{ \"devDependencies\": { \"mocha\": \"1\" } }"), "npm/mocha/index.it");
    assert_eq!(with("it.only('a')", "{ \"devDependencies\": { \"jest\": \"1\" } }"), "npm/jest/index.jest.It.()");
    // Nothing says where it comes from.
    assert_eq!(with("it('a')", "{}"), "? Name");

    let installed = [
        ("node_modules/tool/package.json", "{ \"name\": \"tool\", \"types\": \"types/index.d.ts\" }"),
        ("node_modules/tool/types/index.d.ts", "export * from './deep'; import { Other } from 'other'; export function other(): Other;"),
        ("node_modules/tool/types/deep.d.ts", "export class Tool { run(): string }"),
        ("node_modules/linked/package.json", "{ \"name\": \"linked\", \"types\": \"index.d.ts\" }"),
        ("node_modules/.pnpm/linked@1/node_modules/linked/index.d.ts", "import { Deep } from 'deep'; export function linked(): Deep;"),
        ("node_modules/.pnpm/linked@1/node_modules/deep/package.json", "{ \"name\": \"deep\", \"types\": \"a.d.ts\" }"),
        ("node_modules/.pnpm/deep@1/node_modules/deep/a.d.ts", "export class Deep { go(): void }"),
        ("node_modules/@types/other/package.json", "{ \"name\": \"@types/other\" }"),
        ("node_modules/@types/other/index.d.ts", "declare namespace other { class Other { go(): void } }\nexport = other;"),
    ];
    let with = |main: &str| answer(&[("src/main.ts", main)], &installed).0;
    assert_eq!(with("import { Tool } from 'tool'; new Tool().run()"), "node_modules/tool/types/deep.Tool.run");
    assert_eq!(with("import { other } from 'tool'; other().go()"), "node_modules/@types/other/index.other.Other.go");
    assert_eq!(with("import { linked } from 'linked'; linked().go()"), "node_modules/.pnpm/deep@1/node_modules/deep/a.Deep.go");
}

#[test]
fn what_is_only_observed_says_so() {
    let (name, answer) = answer(&[("main.ts", "class A { run() {} }\nexport function f(a) { a.run() }\nf(new A())")], &[]);
    assert_eq!(name, "main.f");
    assert!(!answer.observed);
}

#[test]
fn definitions_that_need_themselves_end() {
    for main in [
        "const f = () => f(); f().x()",
        "class A extends A {} new A().x()",
        "type T = T[]; let t!: T; t.x()",
        "type T<A> = { a: T<T<A>> }; let t!: T<string>; t.a.a.a.x()",
        "let x = x.y; x.z()",
        "import { a } from './main'; export { a }; a()",
        "interface I<T> extends I<I<T>> {} let i!: I<string>; i.x()",
        "type D<T> = T extends (infer U)[] ? D<U> : T; let d!: D<D<string[]>[]>; d.x()",
    ] {
        last_call(&[("main.ts", main)]);
    }
}

/// `super` names a class here and a function in the other languages.
#[test]
fn a_class_above_what_super_answers() {
    let main = "class A { make() { return A } run() {} }\nclass B extends A { build() { return class extends super.make() {} } }\nnew B().run()";
    assert_eq!(last_call(&[("main.ts", main)]), "main.A.run");
}

#[test]
fn an_empty_comment_says_nothing() {
    let call = last_call(&[("main.ts", "/**/\nfunction load(a) { return a; }\n/**/ const save = (a) => a;\nload(1);\n")]);
    assert_eq!(call, "main.load");
}
