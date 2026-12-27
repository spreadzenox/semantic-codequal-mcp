//! TypeScript, TSX and JavaScript (JSX included) for the universal tree. One
//! walker: the TypeScript grammars extend the JavaScript one.
mod declare;
mod jsx;
mod module;
mod types;
mod walk;

use sci_uast::{ts, Adapter, Cx, Lang, Tree};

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
            let mended = if step < 2 { Some(source.to_owned()) } else { mend(source) };
            let text = if step % 2 == 0 { mended } else { mended.and_then(|m| ampersands(&m, grammar)) };
            let Some(text) = text else { continue };
            let tree = unmask(plain.read(&text));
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

/// Two things the grammar does not know, written in as many bytes: `export type
/// * from`, and a call signature `<T>(…)` that starts a line when the one
/// before does not end with `;`. `None` when there are none.
fn mend(source: &str) -> Option<String> {
    let mut text = source.replace("export type * ", "export      * ").into_bytes();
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

fn unmask(mut tree: Tree) -> Tree {
    for text in &mut tree.strings {
        if text.contains(MASK) {
            *text = text.replace(MASK, "&");
        }
    }
    tree
}
