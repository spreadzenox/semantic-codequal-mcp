# Adding a language

A language is mostly one adapter: a crate that turns the tree of its [tree-sitter](https://tree-sitter.github.io) grammar into the tree every other part reads. Search, copies, chances, execution, cost and corrections then work without a line of their own. Go is the shortest complete example: 1,250 lines.

Read [UAST.md](UAST.md) first: the vocabulary, the contract of an adapter, and the normal forms that make the same function give the same tree in every language.

## The steps

1. **The word.** Add the language to `Lang` in `crates/sci-uast/src/vocab.rs`.
2. **The adapter.** `crates/sci-lang-<language>`: walk the grammar's tree, speak the shared words. Register it in `crates/sci-langs` (feature, extensions).
3. **The conformance file.** `crates/sci-langs/conformance/conformance.<ext>`: the same functions as the other files, in your language. The test compares the shapes; a gap is a bug of the adapter, or a normal form to write down in `UAST.md`.
4. **Names and calls.** One constant in `crates/sci-resolve/src/rules.rs`, data only: scopes, imports, constructors, the classes of literals. What no rule can say (a header, a prelude, a macro) goes in `crates/sci-resolve/src/lang/`.
5. **Execution.** One constant in `crates/sci-run/src/rules.rs`: what division, truth, slices and equality do. The behaviour is checked against the real language, never guessed.
6. **Libraries.** `packs/<language>.py` reduces the official declarations of the standard library, and of common packages, to a pack. `crates/sci-libs/src/installed.rs` says where installed packages are. Libraries that are only installed compiled need a reader that writes their declarations back as source: `crates/sci-jar` is the one of Java and Kotlin.
7. **Corrections.** One row in `crates/sci-fix/src/lang.rs`: how a call, an import and the first line of a function are written.

The learned models need nothing: they read numbers measured on the tree. A language they never saw gets nearly the accuracy of the others (0.863 against 0.869 in average precision).

## Finished means measured

On ten real repositories or more:

| What | How | Expected |
|---|---|---|
| Reading | `cargo run -p sci-langs --example uast -- check <dir>` | no panic, no contract fault, opaque nodes below 0.1 %, every unread file explained |
| Broken input | `cargo run -p sci-engine --example fuzz` | no panic, no endless parse |
| Calls | `cargo run -p sci-engine --example resolve_bench` | exact target known for 70 % of calls or more, checked against a compiler, a type checker or a trace |
| Search | `cargo run -p sci-engine --example search_bench` | the original in the first five answers for 80 % of functions written again |
| Execution | `cargo run -p sci-run --example replay` | the interpreter agrees with the real language on every probe |

## Rules of the house

- Never fail on a file: what the grammar cannot read stays local and is reported.
- Never guess: a target that is not known is unknown, or marked likely.
- Written once: if the same idea exists for another language, it moves to the shared crate.
