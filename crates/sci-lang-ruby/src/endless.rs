//! `def ask = raise Missing, "a gem"`: Ruby takes a call without parentheses as the whole body of a method since 3.1, and
//! the grammar does not. It reads it with parentheses: they are put there, and the places are counted back.
use sci_uast::{ts, Tree};

/// Lines that one such call may take.
const LONG: usize = 12;
/// What may come after the call on its line, and is no part of it.
const AFTER: [&str; 5] = [" rescue ", " if ", " unless ", " #", "\t#"];

/// The text with its parentheses, and the places of those that were added; nothing when none is missing.
pub fn closed(source: &str, reads: impl Fn(&str) -> bool) -> Option<(String, Vec<usize>)> {
    let (mut out, mut added, mut done) = (String::new(), Vec::new(), 0);
    for (at, _) in source.match_indices("def ") {
        if at < done || source[..at].ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '@' | '$')) {
            continue;
        }
        let Some((open, end)) = body(&source[at..]).and_then(|open| Some((at + open, at + end(&source[at..], open, &reads)?))) else { continue };
        out += &source[done..open];
        out.push('(');
        out += &source[open + 1..end];
        added.push(out.len());
        out.push(')');
        done = end;
    }
    out += &source[done..];
    (!added.is_empty()).then_some((out, added))
}

/// Where the parenthesis would open, in a text that starts with `def`: after the name of what is called.
fn body(text: &str) -> Option<usize> {
    let line = text.lines().next()?;
    let name = line["def ".len()..].find(|c: char| c == '(' || c.is_whitespace())? + "def ".len();
    let after = if line[name..].starts_with('(') { name + shut(&line[name..])? } else { name };
    let body = line[after..].trim_start().strip_prefix('=')?.strip_prefix([' ', '\t'])?.trim_start();
    let start = line.len() - body.len();
    let called = body.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '&' | '@' | '?' | '!')))?;
    let next = body[called..].strip_prefix(' ')?;
    (called > 0 && !next.starts_with([' ', '=', '.', '|', '<', '>', ')', '#']) && body.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '@' | ':'))).then_some(start + called)
}

/// The end of the parenthesis that opens a text.
fn shut(text: &str) -> Option<usize> {
    let mut depth = 0;
    text.char_indices().find_map(|(at, c)| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        (depth == 0).then_some(at + 1)
    })
}

/// Where the call ends: the first place where the method reads whole.
fn end(text: &str, open: usize, reads: &impl Fn(&str) -> bool) -> Option<usize> {
    let whole = |at: usize| reads(&format!("{}({})\n", &text[..open], &text[open + 1..at]));
    let mut from = open + 1;
    for _ in 0..LONG {
        let line = text[from..].find('\n').map_or(text.len(), |n| from + n);
        let stops = AFTER.iter().flat_map(|w| text[from..line].match_indices(w)).map(|s| from + s.0);
        let mut stops: Vec<usize> = stops.chain([text[..line].trim_end().len()]).filter(|at| *at > open + 1).collect();
        stops.sort_unstable();
        if let Some(at) = stops.into_iter().find(|at| whole(*at)) {
            return Some(at);
        }
        if line == text.len() {
            return None;
        }
        from = line + 1;
    }
    None
}

/// The places of the text as it is written.
pub fn back(tree: &mut Tree, added: &[usize]) {
    let place = |at: &mut u32| *at -= added.partition_point(|a| *a < *at as usize) as u32;
    for node in &mut tree.nodes {
        place(&mut node.start);
        place(&mut node.end);
    }
    for (from, to) in &mut tree.unread {
        place(from);
        place(to);
    }
}

/// Whether the grammar reads a text whole.
pub fn whole(grammar: &ts::Language, text: &str) -> bool {
    let mut parser = ts::Parser::new();
    parser.set_language(grammar).is_ok() && sci_uast::parse(&mut parser, text.as_bytes()).is_some_and(|tree| !tree.root_node().has_error())
}

#[cfg(test)]
mod tests {
    use crate::Ruby;
    use sci_uast::{Adapter, Kind};

    #[test]
    fn a_method_whose_body_is_a_call_without_parentheses() {
        for body in [
            "puts \"x\"", "raise ArgumentError", "raise ArgumentError, \"x\"", "raise Missing, \"x if y\"", "puts \"x\" if on", "load path rescue nil", "log.write name, at: 1 # why",
            "send_to first,\n      last", "render :show, status: :ok", "Money.of 1, 2",
        ] {
            for head in ["def a", "def self.a", "private def a", "def a(x, y = f(1))"] {
                let source = format!("class A\n  {head} = {body}\n\n  def b(x)\n    x + 1\n  end\nend\n");
                let tree = Ruby.read(&source);
                assert!(tree.unread.is_empty(), "{source}");
                tree.check().unwrap_or_else(|f| panic!("{source} {f:?}"));
                let said: Vec<&str> = tree.functions().map(|f| &source[tree.node(f).start as usize..tree.node(f).end as usize]).collect();
                assert!(said[0].starts_with("def ") && !said[0].contains("def b") && said[1].starts_with("def b(x)") && said[1].ends_with("end"), "{said:?}");
                assert!(tree.subtree(0).any(|n| matches!(tree.node(n).kind, Kind::Call | Kind::Throw)), "{source}");
            }
        }
        // At the end of the file, and one after the other.
        for source in ["def a = puts \"x\"", "def a = puts \"x\"\ndef b = puts \"y\"\nputs a\n"] {
            assert!(Ruby.read(source).unread.is_empty(), "{source}");
        }
        let wrong = ["class A\n  def a = raise(\nend\n", "def a = puts \"x\"\ndef b(\n", "def a = puts \"x\n"];
        assert!(wrong.iter().all(|w| !Ruby.read(w).unread.is_empty()));
    }
}
