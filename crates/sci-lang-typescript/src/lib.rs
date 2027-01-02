//! TypeScript, TSX and JavaScript (JSX included) for the universal tree. One
//! walker: the TypeScript grammars extend the JavaScript one.
mod declare;
mod jsx;
mod module;
mod newer;
mod types;
mod walk;

use sci_uast::{ts, Adapter, Cx, Lang, Tree};
use std::ops::Range;

pub struct TypeScript;

impl Adapter for TypeScript {
    fn grammar(&self) -> ts::Language {
        tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()
    }

    fn lang(&self) -> Lang {
        Lang::TypeScript
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        module::module(cx, root);
    }

    fn read(&self, source: &str) -> Tree {
        best(source, Lang::TypeScript, &[self.grammar()])
    }
}

pub struct Tsx;

impl Adapter for Tsx {
    fn grammar(&self) -> ts::Language {
        tree_sitter_typescript::LANGUAGE_TSX.into()
    }

    fn lang(&self) -> Lang {
        Lang::TypeScript
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        module::module(cx, root);
    }

    fn read(&self, source: &str) -> Tree {
        best(source, Lang::TypeScript, &[self.grammar()])
    }
}

pub struct JavaScript;

impl Adapter for JavaScript {
    fn grammar(&self) -> ts::Language {
        tree_sitter_javascript::LANGUAGE.into()
    }

    fn lang(&self) -> Lang {
        Lang::JavaScript
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        module::module(cx, root);
    }

    fn read(&self, source: &str) -> Tree {
        // Flow annotations: the TSX grammar reads most of them.
        best(source, Lang::JavaScript, &[self.grammar(), Tsx.grammar()])
    }
}

/// One grammar, read without a second try.
struct Plain(ts::Language, Lang);

impl Adapter for Plain {
    fn grammar(&self) -> ts::Language {
        self.0.clone()
    }

    fn lang(&self) -> Lang {
        self.1
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        module::module(cx, root);
    }
}

/// The first reading without a hole, or the one that loses the least.
fn best(source: &str, lang: Lang, grammars: &[ts::Language]) -> Tree {
    let lost = |t: &Tree| (t.coverage().unread_bytes, t.unread.len());
    let mut best = None;
    for grammar in grammars {
        let plain = Plain(grammar.clone(), lang);
        for step in 0..4 {
            let mended = if step < 2 { Some(source.to_owned()) } else { mended(source, grammar) };
            let text = if step % 2 == 0 { mended } else { mended.and_then(|m| ampersands(&m, grammar)) };
            let Some(text) = text else { continue };
            let tree = unmask(plain.read(&text), source);
            if tree.unread.is_empty() {
                return tree;
            }
            if best.as_ref().is_none_or(|b| lost(&tree) < lost(b)) {
                best = Some(tree);
            }
        }
    }
    best.unwrap_or_else(|| Plain(grammars[0].clone(), lang).read(source))
}

/// All that is written otherwise for the grammar; `None` when nothing is.
fn mended(source: &str, grammar: &ts::Language) -> Option<String> {
    let first = mend(source);
    newer::hidden(first.as_deref().unwrap_or(source), grammar).or(first)
}

/// Things the grammar does not know, written in as many bytes: `export type
/// * from`, `typeof import('x')` given to a call (`actual<typeof import('x')>()`)
/// and `import('x').Name` for a type with others in it, which become names, a call signature `<T>(…)` that starts a line when the
/// one before does not end with `;`, and `abstract`, `accessor` and `using` as
/// names, which become `_`s. `None` when there are none.
fn mend(source: &str) -> Option<String> {
    let mut text = source.replace("export type * ", "export      * ").into_bytes();
    for range in reserved(source) {
        text[range].fill(b'_');
    }
    for (range, name) in imports(source) {
        text[range].copy_from_slice(name.as_bytes());
    }
    let mut end = None;
    let mut at = 0;
    for line in source.split_inclusive('\n') {
        let code = line.trim();
        if let (true, Some(end)) = (code.starts_with('<'), end) {
            text[end] = b';';
        }
        if !(code.is_empty() || code.starts_with("//") || code.starts_with("/*") || code.starts_with('*')) {
            let goes_on = code.ends_with([',', '(', '|', '&', '=', ':', '?', '{', ';', '<']) || code.ends_with("=>") || code.contains("//");
            end = (line.ends_with('\n') && !goes_on).then_some(at + line.len() - 1);
        }
        at += line.len();
    }
    (text != source.as_bytes()).then(|| String::from_utf8(text).ok()).flatten()
}

/// `abstract` or `accessor` naming a property or method, and `using` as a name
/// (not `using x = …`, which declares): the grammar takes them for a modifier
/// or a declaration there.
fn reserved(source: &str) -> Vec<Range<usize>> {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut out = Vec::new();
    for name in ["abstract", "accessor", "using"] {
        for (at, _) in source.match_indices(name) {
            if source[..at].chars().next_back().is_some_and(word) || source[at + name.len()..].chars().next().is_some_and(word) {
                continue;
            }
            let prev = source[..at].trim_end().chars().next_back();
            let rest = source[at + name.len()..].trim_start();
            let taken = if name == "using" {
                let dots = source[..at].trim_end().chars().rev().take_while(|c| *c == '.').count();
                let first = rest.chars().next().filter(|c| c.is_alphabetic() || *c == '_' || *c == '$');
                let ident = first.map_or(0, |_| rest.find(|c: char| !word(c)).unwrap_or(rest.len()));
                let after = rest[ident..].trim_start();
                let declares = ident > 0 && (after.starts_with('=') && !after.starts_with("==") || after.starts_with(':'));
                dots > 2 || dots == 0 && !declares
            } else {
                let named = match rest.chars().next() {
                    Some(':') => !rest.starts_with("::"),
                    Some('?') => rest[1..].trim_start().starts_with(':'),
                    Some('(') => true,
                    Some('=') => !rest.starts_with("=="),
                    Some('!') => true,
                    _ => false,
                };
                named && !matches!(prev, Some('.' | '?'))
            };
            if taken {
                out.push(at..at + name.len());
            }
        }
    }
    out
}

/// Each `typeof import('x')`, or `import('x')` before the name of a type with
/// arguments on it, and a name of as many bytes for it.
fn imports(source: &str) -> Vec<(Range<usize>, String)> {
    const HEAD: &str = "import(";
    let end = |at: usize| {
        let inside = source[at + HEAD.len()..].trim_start();
        let quote = inside.chars().next().filter(|c| matches!(c, '\'' | '"' | '`'))?;
        let (path, after) = inside[1..].split_once(quote)?;
        let after = after.trim_start();
        let start = source[..at].strip_suffix("typeof ").map_or(at, str::len);
        let named = || {
            let mut rest = after[1..].trim_start();
            let (mut first, mut any) = (true, false);
            while let Some(t) = rest.strip_prefix('.') {
                let end = t.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).unwrap_or(t.len());
                if end == 0 {
                    break;
                }
                if first && t[..end].starts_with(|c: char| c.is_ascii_uppercase()) {
                    return true;
                }
                first = false;
                any = true;
                rest = t[end..].trim_start();
            }
            any && rest.starts_with(['<', '['])
        };
        (after.starts_with(')') && !path.contains('\n') && (start < at || named())).then(|| start..source.len() - after.len() + 1)
    };
    let found = source.match_indices(HEAD).filter_map(|(at, _)| end(at)).enumerate();
    found.map(|(i, range)| (range.clone(), format!("{:_<1$}", format!("__import_{i}_"), range.len()))).filter(|(range, name)| name.len() == range.len()).collect()
}

const MASK: &str = "\u{1}";

/// The grammars refuse `&` alone in a JSX text or attribute (`Q & A`,
/// `"?a=1&b=2"`). `source` with these replaced by one byte that they accept;
/// `None` when there are none.
fn ampersands(source: &str, grammar: &ts::Language) -> Option<String> {
    if !source.contains('&') || source.contains(MASK) {
        return None;
    }
    // Where the texts are is known once every suspect is out of the way.
    let bytes = source.as_bytes();
    let near = |i: usize| bytes.get(i).is_some_and(|b| *b == b'&');
    let suspects: Vec<usize> = (0..bytes.len())
        .filter(|&i| near(i) && !near(i + 1) && (i == 0 || !near(i - 1)))
        .filter(|&i| bytes.get(i + 1) != Some(&b'='))
        .collect();
    let mut guess = bytes.to_vec();
    suspects.iter().for_each(|&i| guess[i] = b'_');
    let mut parser = ts::Parser::new();
    parser.set_language(grammar).ok()?;
    let tree = sci_uast::parse(&mut parser, &guess)?;
    let mut masked = bytes.to_vec();
    let mut found = false;
    for i in suspects {
        let entity = source[i + 1..]
            .split_once(';')
            .is_some_and(|(name, _)| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '#'));
        let inside = tree.root_node().descendant_for_byte_range(i, i + 1);
        let text = inside.is_some_and(|n| {
            n.kind() == "jsx_text"
                || (n.kind() == "string_fragment"
                    && n.parent()
                        .and_then(|s| s.parent())
                        .is_some_and(|a| a.kind() == "jsx_attribute"))
        });
        if text && !entity {
            masked[i] = MASK.as_bytes()[0];
            found = true;
        }
    }
    found.then(|| String::from_utf8(masked).ok()).flatten()
}

fn unmask(mut tree: Tree, source: &str) -> Tree {
    let hidden = imports(source);
    for text in &mut tree.strings {
        for (range, name) in hidden.iter().filter(|_| text.contains("__import_")).filter(|(_, name)| text.contains(&**name)).collect::<Vec<_>>() {
            *text = text.replace(&**name, &source[range.clone()]).into();
        }
        if text.contains(MASK) {
            *text = text.replace(MASK, "&");
        }
        if let Some(shown) = newer::shown(text) {
            *text = shown.into();
        }
    }
    tree
}
