# The universal tree

`sci-uast` is one syntax tree with one vocabulary for every language sci reads. A language is an **adapter**, a crate `crates/sci-lang-<language>` that walks the tree-sitter tree and speaks the words of [`vocab.rs`](../crates/sci-uast/src/vocab.rs). Name resolution, call targets, duplicates, cost, model inputs and execution are written once, on `Tree`.

```text
source -> tree-sitter -> adapter (one per language) -> Tree -> everything else (written once)
```

## Contract of an adapter

1. **It never fails.** No panic, no unbounded recursion (go through `Cx::nested`), no error for a broken file: what the grammar cannot read stays local and the healthy functions around it are kept.
2. **It speaks only the shared words.** The children and roles each `Kind` accepts are documented on the variants and enforced by `Tree::check()`. A language feature with no word is expressed with existing words; if that would lie, it is `Opaque` (named after the grammar node) and its children are still visited.
3. **Same meaning, same tree.** The point of the tree: the same function written in two languages gives nearly the same tree. The normal forms below are mandatory.
4. **Nothing is lost.** Every call, name, literal and operator of the source appears once. Exceptions: comments, punctuation, purely syntactic wrappers.
5. **Deterministic.** Same source, same bytes.

## Normal forms

| Source | Tree |
|---|---|
| `i++`, `++i`, `i += 1` | `Assign +` with the literal `1` |
| `a = b = 0` | nested: the `Value` of `a` is an `Assign` to `b` with the `VALUED` flag. Two `Target`s always mean unpacking |
| `x := 1`, `let x = 1`, `int x = 1`, `$x = 1` (PHP: `Assign`) | `Let` when the syntax declares, `Assign` when it does not |
| `var x` (JavaScript) | `Let` with `STATIC`: it belongs to its function, not to its block |
| `a, b = f()` | one `Let`/`Assign`, two `Target`s, one `Value` |
| `else if`, `elif` | an `If` in the `Else` of the first |
| `c ? a : b`, `a if c else b`, `if` used as a value | `If` with the `VALUED` flag |
| `x if y` (Ruby), `unless`, `until` | the plain form, the condition under `Unary not` |
| `for (x : xs)`, `for x in xs`, `foreach`, `range xs` | `Loop for-each` with `Target` and `Iter`, and first the `Type` when one is written (as on an `Item` or a `Clause`) |
| `for (i = 0; i < n; i++)` | `Loop for-c` with `Init`, `Cond`, `Step` |
| `xs.each { \|x\| … }`, `xs.map(x => …)` | a `Call` whose `Arg` is a lambda `Function` (not a loop: the resolver knows them) |
| a single statement as a body | wrapped in a `Block` |
| parentheses, expression statements | no node |
| a call with a trailing block or closure | the block is the last `Arg`, a lambda `Function` |
| `new T(a)`, `T.new(a)` stays a method call | `Call` with `NEW`, `Callee` = the type as a `Name` or `Member` |
| `a.b`, `a->b`, `A::b` | `Member` named `b`, `Object` = `a`; `OPTIONAL` for `?.` and `&.` |
| `A::b` in Java and Kotlin, where it is the function and not its result | that `Member` with `LAMBDA`; `T::new` is the `Member new` of `T` |
| `obj.m()` | `Call` with `Callee` = that `Member` |
| `this`, `self`, `@x`, `$this` | `This`; an instance variable `@x` is `Member x` of `This` |
| implicit last value (Ruby, Rust, arrow functions) | a `Return` node when the function has a body block and its last statement is an expression used as its value |
| lambda with an expression body | `Body` is a `Block` holding one `Return` |
| `await e`, `e?`, `*p`, `&x`, `!x` | `Unary` with `Await`, `Try`, `Deref`, `Ref`, `Not` |
| interpolated string | `Template`, one `Part` per hole |
| `static`, `private`, `async`, `abstract`… | flags on the declaration |
| receiver parameter (Go, Rust `self`) | the function is a `METHOD`; the receiver is its first `Param`; names that refer to it in Go stay `Name`s |
| the word a caller writes before an argument, when it is not the name of the parameter (Swift `for a: T`, `_ a: T`) | a `Literal Symbol` with the role `Key` in the `Param` |
| `if let a = b`, `guard c else { … }` (Swift) | a `Let` with `VALUED` as the `Cond`; an `If` whose `Cond` is `Unary not` |
| a value of an enumeration that holds others (Swift `case a(Int)`) | a `STATIC` `Function` without a body; one that holds none is a `Let` |
| receiver of an extension method (C# `this T x`, `extension(T x)`) | a `Param` with `METHOD` |
| `impl T { … }`, `extension T { … }`, `namespace N { … }`, `module M` | `Class` with `Op::Impl`, `Op::Namespace` |
| a method defined outside its class (`T::m`, Go methods) | `Function` whose `sym` is `T.m` |
| `#if`, `#ifdef` | `If` with `Op::Preproc`, both branches read |
| `#pragma …`, `#error …` | a `MACRO` `Call` named `#pragma`, `#error`, which calls nobody; `#line` and `#undef` leave nothing |
| types | one `Type` per written type, spelled without spaces (C, C++ and Java keep one between two words); generic arguments as `Child` types; a type with members of its own (`{ a: T, m(): U }`) holds a `Class` without a name |
| `class A<T: B>`, `func F[K comparable]`, `template<class T>` | one `Type` named `T` with the role `TypeParam` on the `Class`, `Function` or impl, its bounds as `Child` types |
| imports, `use`, `#include`, `require` | one `Import` per module; `sym` = `a.b.c` for packages (`::`, `\`, `/` become `.` when they separate packages), the file path as written for relative files; imported names as `ImportName`, the alias in `Target` |

Python's `lambda x: x` follows the same rule as the others: a `Block` holding a `Return`.

## Checks

`cargo run --profile bench-fast -p sci-langs --example uast --no-default-features --features <language> -- check <dir>` reads every file below a directory and reports panics, contract faults, the share of files and bytes read, and the opaque node kinds with an example of each.

An adapter is finished when, on real repositories: no panic, no contract fault, `opaque_nodes` below 0.1 %, files fully read at the ceiling of the grammar (every remaining unread file explained).

Every adapter carries `tests/everything.<ext>`, a file that uses the whole language, whose tree has no `Opaque`; a table of normal forms; the conformance functions of `crates/sci-langs/conformance`; a broken file; extreme nesting.
