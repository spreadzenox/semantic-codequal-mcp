//! What a language took after its grammar was written. A text that reads once this is taken out is not broken: it is
//! the grammar that is behind.
use sci_uast::Lang;
use std::ops::Range;

/// `text`, byte for byte as long, as its language was written before; `None` when nothing of it is newer. A part that
/// is not newer may go too: this is only asked whether it reads.
pub(super) fn older(lang: Lang, text: &str) -> Option<String> {
    let tokens = tokens(text);
    let word = |i: usize| tokens.get(i).map_or("", |t| &text[t.clone()]);
    let before = |i: usize, n: usize| i.checked_sub(n).map_or("", word);
    let name = |i: usize| word(i).starts_with(|c: char| c.is_alphabetic() || c == '_');
    // From an opening mark to the one that closes it.
    let closed = |open: usize| -> Option<usize> {
        let mut depth = 0i32;
        (open..tokens.len()).find(|i| {
            depth += i32::from(["(", "[", "{"].contains(&word(*i))) - i32::from([")", "]", "}"].contains(&word(*i)));
            depth <= 0
        })
    };
    let mut out = text.as_bytes().to_vec();
    let mut put = |place: Range<usize>, by: &str| {
        let kept = by.bytes().chain(std::iter::repeat(b' '));
        out[place].iter_mut().zip(kept).filter(|(old, _)| **old != b'\n').for_each(|(old, new)| *old = new);
    };
    let span = |from: usize, to: usize| tokens[from].start..tokens[to].end;
    for i in 0..tokens.len() {
        let (this, next) = (word(i), word(i + 1));
        let all = match lang {
            Lang::TypeScript | Lang::JavaScript => {
                let accessor = this == "accessor" && (name(i + 1) || ["#", "["].contains(&next));
                let import = before(i, 1) == "import" && (this == "defer" && next == "*" || this == "source" && name(i + 1) && word(i + 2) == "from");
                // `for (using x of list)`, and `any` for the name of a parameter.
                let held = this == "using" && name(i + 1) && (before(i, 1) == "(" || before(i, 1) == "await" && before(i, 2) == "(");
                let named = this == "any" && before(i, 1) == "(" && next == ")" && word(i + 2) == "=" && word(i + 3) == ">";
                if held || named {
                    put(span(i, i), if held { "const" } else { "a" });
                }
                let awaited = this == "await" && next == "using" && before(i, 1) == "(";
                let kind = this == "with" && next == "{" && ["\"", "'"].contains(&before(i, 1));
                let class = this == "abstract" && next == "class";
                if kind { closed(i + 1) } else { (accessor || import || awaited || class).then_some(i) }
            }
            Lang::Rust => match this {
                "async" if next.starts_with("Fn") => Some(i),
                "gen" if next == "fn" => Some(i),
                "auto" if next == "trait" => Some(i),
                "default" if ["impl", "fn", "async", "unsafe"].contains(&next) => Some(i),
                "const" if [":", "+", "impl", "~"].contains(&before(i, 1)) && (name(i + 1) || next == ":") || next == "impl" && this == "const" => Some(i),
                "~" | "-" if next == "const" || before(i, 1) == "<" => Some(i),
                "." if before(i, 1) == "." && next == "}" && word(i + 2) == "=" && word(i + 3) != "=" => {
                    put(span(i - 1, i), "");
                    None
                }
                "'" if before(i, 1) == "dyn" && word(i + 2) == "+" => Some(i + 2),
                _ => None,
            },
            Lang::C | Lang::Cpp => match this {
                "_Thread_local" | "thread_local" | "constinit" => Some(i),
                "_Atomic" if next == "(" => closed(i + 1).inspect(|end| put(span(*end, *end), "")).map(|_| i + 1),
                "export" | "module" if this == "module" || next == "module" => (i..tokens.len().min(i + 12)).find(|j| word(*j) == ";"),
                "[" if next == "[" => closed(i),
                "." if next == "." && word(i + 2) == "." && (word(i + 3) == "[" || before(i, 1) == "[") => if word(i + 3) == "[" { closed(i + 3) } else { Some(i + 2) },
                ":" if next == "}" => {
                    put(span(i, i), ";");
                    None
                }
                ":" if word(i + 2) == "=" && next.starts_with(|c: char| c.is_ascii_digit()) => Some(i + 1),
                "#" if next == "embed" => (i..tokens.len()).take_while(|j| !text[tokens[i].start..tokens[*j].start].contains('\n')).last(),
                "consteval" if ["if", "!"].contains(&before(i, 1)) => {
                    put(span(i, i), "(1)");
                    None
                }
                _ => None,
            },
            Lang::Java => match this {
                "module" if before(i, 1) == "import" => Some(i),
                "super" | "this" if next == "(" && [";", "}"].contains(&before(i, 1)) => {
                    put(span(i, i), "own_");
                    None
                }
                _ => None,
            },
            Lang::Python => {
                if ["class", "def", "type"].contains(&before(i, 2)) && this == "[" {
                    let end = closed(i).unwrap_or(i);
                    let mut at = i + 1;
                    while at < end {
                        if word(at) == "=" {
                            let from = at;
                            while at < end && word(at) != "," {
                                at = if ["(", "[", "{"].contains(&word(at)) { closed(at).unwrap_or(end) } else { at } + 1;
                            }
                            put(span(from, at.min(end) - 1), "");
                        }
                        at += 1;
                    }
                }
                (this == "lazy" && ["import", "from"].contains(&next)).then_some(i)
            }
            Lang::Swift => match this {
                "(" if closed(i).is_some_and(|end| end > i + 1 && word(end + 1) == "." && word(end + 2) == "self" && (i..end).any(|j| word(j) == "-" && word(j + 1) == ">")) => {
                    let end = closed(i).unwrap_or(i);
                    put(span(i + 1, end - 1), "a");
                    None
                }
                "@" if word(i + 2) == "(" => closed(i + 2),
                "." if before(i, 1) == "\\" && next == "!" => {
                    put(span(i + 1, i + 1), "a");
                    None
                }
                "isolated" if next == "deinit" => Some(i),
                "nonisolated" if [":", ","].contains(&before(i, 1)) => Some(i),
                "_read" | "_modify" | "unsafeAddress" | "unsafeMutableAddress" if next == "{" => {
                    put(span(i, i), if this == "_read" { "get" } else { "set" });
                    None
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(last) = all.filter(|last| *last < tokens.len()) {
            put(span(i, last), "");
        }
    }
    String::from_utf8(out).ok().filter(|o| o != text)
}

/// Words, and every other mark by itself.
fn tokens(text: &str) -> Vec<Range<usize>> {
    let (mut out, mut at) = (Vec::new(), 0);
    let word = |c: char| c.is_alphanumeric() || c == '_';
    while let Some(c) = text[at..].chars().next() {
        let len = if word(c) { text[at..].find(|c| !word(c)).unwrap_or(text.len() - at) } else { c.len_utf8() };
        if !c.is_whitespace() {
            out.push(at..at + len);
        }
        at += len;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_newer_than_the_grammar_goes_and_nothing_moves() {
        for (path, old, text) in [
            ("a.ts", "let a = 1;", "class C { static accessor v = 1; abstract accessor w: number }"),
            ("a.ts", "let a = 1;", "import defer * as ns from './a';"),
            ("a.ts", "let a = 1;", "for (using x of list) { f(x); }\nasync function g() { for (await using y of list) { f(y); } }"),
            ("a.ts", "let a = 1;", "export { default as z } from './z' with { type: 'json' };"),
            ("a.ts", "let a = 1;", "export default abstract class { abstract f(): void }"),
            ("a.ts", "let a = 1;", "const v = <(any) => void> f();"),
            ("a.rs", "fn a() {}", "fn run(f: impl async Fn() -> u8) {}"),
            ("a.rs", "fn a() {}", "fn run<F>(f: F) where F: async FnMut(u8) {}"),
            ("a.rs", "fn a() {}", "fn f() -> Box<dyn '_ + Iterator<Item = &'_ str>> { x }"),
            ("a.rs", "fn a() {}", "fn f() { g::<-1>(); }\nimpl const A for B {}\nfn h<T: const A>() {}"),
            ("a.cpp", "int a;", "export module a.b;\nconstexpr int f() { if consteval { return 1; } return 2; }"),
            ("a.c", "int a;", "_Atomic(int) b;\n_Thread_local int c;"),
            ("a.c", "int a;", "int f(void) { goto L; L: }\nchar b[] = {\n#embed \"a.bin\"\n};"),
            ("a.cpp", "int a;", "struct A { int y : 3 = 2; };"),
            ("a.rs", "fn a() {}", "fn f() { A { x, .. } = d; }"),
            ("a.swift", "let a = 1", "@_lifetime(borrow self) func f() {}\nlet c = f(\\.!, (@convention(c) (Int?) -> Int?).self)"),
            ("a.java", "class A {}", "import module java.base; class A { A() { check(); super(1); } }"),
            ("a.py", "a = 1", "class A[T: int = str]: pass\ntype B[T = int, *Ts = *tuple[int, str]] = list[T]"),
        ] {
            let lang = sci_langs::lang_of(path, text).unwrap();
            assert!(super::super::unread(path, text).is_some_and(|u| !u.is_empty()), "the grammar reads it now: {text}");
            assert_eq!(older(lang, text).map(|o| o.len()), Some(text.len()));
            assert_eq!(super::super::broken(path, old, text), None, "{text}");
            assert!(super::super::broken(path, old, &format!("{text}\n)")).is_some(), "{text}");
        }
        assert_eq!(older(Lang::Rust, "async fn f() { let a = -b; }"), None);
    }
}
