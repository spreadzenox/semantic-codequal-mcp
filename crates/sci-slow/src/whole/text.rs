//! The text that an expression builds, with holes where the program decides.
use crate::base::sql::HOLE;
use crate::facts::{Cx, How};
use sci_uast::{Kind, Lang, NodeId, Op, Role};

/// The text of `id`, when most of it is written in the source.
pub fn of(cx: &Cx, id: NodeId) -> Option<String> {
    text(cx, id, 0)
}

fn text(cx: &Cx, id: NodeId, depth: u32) -> Option<String> {
    if depth > 12 {
        return None;
    }
    let id = cx.bare(id);
    let t = cx.t;
    let n = t.node(id);
    let hole = || Some(HOLE.to_string());
    match n.kind {
        // The text of a heredoc is in the symbol, not at the place of the node.
        Kind::Literal if n.op == Op::Str => Some(unquoted(if t.lang == Lang::Ruby { t.name(id) } else { cx.text(id) }, t.lang, &[])),
        Kind::Literal => Some(cx.text(id).to_owned()),
        Kind::Template => {
            let whole = if t.lang == Lang::Ruby { t.name(id) } else { cx.text(id) };
            let start = n.start as usize;
            let mut holes: Vec<(usize, usize, String)> = Vec::new();
            for p in t.with_role(id, Role::Part) {
                let q = t.node(p);
                let (a, b) = (q.start as usize, q.end as usize);
                // Constants are written in; the rest is a hole.
                let inner = constant(cx, p, depth + 1).unwrap_or_else(|| HOLE.to_string());
                if a >= start && b <= n.end as usize {
                    holes.push((a - start, b - start, inner));
                } else {
                    // Out of its node: the holes of a heredoc are found by their text.
                    let from = holes.last().map_or(0, |h| h.1);
                    if let Some(i) = whole.get(from..).and_then(|w| w.find(cx.text(p))) {
                        holes.push((from + i, from + i + cx.text(p).len(), inner));
                    }
                }
            }
            Some(unquoted(whole, t.lang, &holes))
        }
        Kind::Binary if matches!(n.op, Op::Add | Op::Concat) => {
            let (l, r) = (t.child(id, Role::Left)?, t.child(id, Role::Right)?);
            let (a, b) = (text(cx, l, depth + 1), text(cx, r, depth + 1));
            if a.is_none() && b.is_none() {
                return None;
            }
            Some(a.unwrap_or_else(|| HOLE.into()) + &b.unwrap_or_else(|| HOLE.into()))
        }
        // `"… %s" % x`
        Kind::Binary if n.op == Op::Mod => text(cx, t.child(id, Role::Left)?, depth + 1),
        Kind::Call => {
            let c = cx.called(id)?;
            match c.name {
                "format" => Some(text(cx, c.recv?, depth + 1)?.split('{').enumerate().map(|(i, p)| if i == 0 { p.to_owned() } else { format!("{HOLE}{}", p.split_once('}').map_or(p, |x| x.1)) }).collect()),
                "strip" | "dedent" | "trim" | "squish" | "strip_heredoc" | "freeze" | "trim_end" | "to_string" | "lstrip" | "rstrip" | "to_owned" | "into" => text(cx, c.recv.filter(|r| cx.kind(*r) != Kind::Name || c.args.is_empty()).or(c.args.first().copied())?, depth + 1),
                "text" | "Sprintf" | "sprintf" | "raw" | "sql" | "literal_column" | "concat" | "concat!" | "format!" | "SQL" | "unsafe" => text(cx, *c.args.first()?, depth + 1),
                "join" => {
                    let list = c.args.first().copied().filter(|a| matches!(cx.kind(*a), Kind::List | Kind::Tuple)).or(c.recv.filter(|r| cx.kind(*r) == Kind::List))?;
                    Some(t.children(list).map(|e| text(cx, e, depth + 1).unwrap_or_else(|| HOLE.into())).collect::<Vec<_>>().join(" "))
                }
                _ => None,
            }
        }
        // `"a" if x else "b"`: the first says enough of both.
        Kind::If => {
            let of = |r| t.child(id, r).and_then(|c| text(cx, c, depth + 1));
            of(Role::Then).filter(|s| !s.trim().is_empty()).or_else(|| of(Role::Else))
        }
        Kind::Name | Kind::Member => constant(cx, id, depth + 1).or_else(hole),
        _ => None,
    }
}

/// The value of a name that the file gives once, as a text.
fn constant(cx: &Cx, id: NodeId, depth: u32) -> Option<String> {
    let id = cx.bare(id);
    if cx.kind(id) == Kind::Literal {
        return text(cx, id, depth);
    }
    if !matches!(cx.kind(id), Kind::Name) || depth > 8 {
        return None;
    }
    let defs = cx.defs(id);
    let [d] = defs[..] else { return None };
    let v = d.value.filter(|_| d.how == How::Set)?;
    // Only what is written out: a computed list of marks is a hole.
    matches!(cx.kind(cx.bare(v)), Kind::Literal | Kind::Template | Kind::Binary).then(|| text(cx, v, depth)).flatten()
}

/// Without its quotes and prefixes, pieces put together, escapes made plain.
/// `holes` are places of `s`, in order, with what stands there.
fn unquoted(s: &str, lang: Lang, holes: &[(usize, usize, String)]) -> String {
    let mut out = String::new();
    let b: Vec<(usize, char)> = s.char_indices().collect();
    let at = |i: usize| b.get(i).map_or('\0', |c| c.1);
    let mut i = 0;
    let mut quote: Option<(char, usize, bool)> = None;
    // A heredoc has no quotes: its first line names its end.
    if s.starts_with("<<") {
        while i < b.len() && at(i) != '\n' {
            i += 1;
        }
        quote = Some(('\0', 1, false));
    }
    while i < b.len() {
        let (place, c) = b[i];
        if let Some((_, end, inner)) = holes.iter().find(|h| h.0 == place && h.1 > h.0) {
            // `{x}`, `${x}`, `#{x}`: the marks around go too.
            while out.ends_with(['{', '$', '#']) {
                out.pop();
            }
            out.push_str(inner);
            while i < b.len() && b[i].0 < *end {
                i += 1;
            }
            // `:>10`, `!r`, `}`
            let from = i;
            while i < b.len() && at(i) != '}' && i < from + 12 {
                i += 1;
            }
            i = if at(i) == '}' && (at(from) == '}' || matches!(at(from), ':' | '!' | ' ' | '=')) { i + 1 } else { from };
            continue;
        }
        match quote {
            None => {
                if matches!(c, '"' | '\'' | '`') {
                    let three = at(i + 1) == c && at(i + 2) == c && lang == Lang::Python;
                    let raw = i > 0 && matches!(at(i - 1), 'r' | 'R' | '@') || c == '`' && lang == Lang::Go;
                    quote = Some((c, if three { 3 } else { 1 }, raw));
                    i += if three { 3 } else { 1 };
                } else {
                    i += 1;
                }
            }
            Some((q, n, raw)) => {
                if c == q && (0..n).all(|k| at(i + k) == q) {
                    quote = None;
                    i += n;
                } else if c == '\\' && !raw {
                    match at(i + 1) {
                        'n' | 't' | 'r' => out.push(' '),
                        '\n' => {}
                        other => out.push(other),
                    }
                    i += 2;
                } else if matches!((c, at(i + 1)), ('{', '{') | ('}', '}')) && lang == Lang::Python && !holes.is_empty() {
                    out.push(c);
                    i += 2;
                } else {
                    out.push(c);
                    i += 1;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(path: &str, src: &str) -> String {
        let t = sci_langs::read(path, src).unwrap();
        let cx = Cx::new(&t, src);
        let v = (0..t.nodes.len() as NodeId).find(|n| t.node(*n).role == Role::Value).unwrap();
        of(&cx, v).unwrap().replace(HOLE, "@")
    }

    #[test]
    fn pieces_and_holes() {
        assert_eq!(first("a.py", "q = ('SELECT a'\n  f' FROM {t} WHERE x IN ({\",\".join(m)})' \" LIMIT 1\")\n"), "SELECT a FROM @ WHERE x IN (@) LIMIT 1");
        assert_eq!(first("a.py", "q = 'SELECT a FROM ' + t + ' WHERE b=?'\n"), "SELECT a FROM @ WHERE b=?");
        assert_eq!(first("a.ts", "const q = `SELECT a FROM t WHERE b = ${b} AND c = 1`\n"), "SELECT a FROM t WHERE b = @ AND c = 1");
        assert_eq!(first("a.rb", "q = \"SELECT a FROM t WHERE b = #{b}\"\n"), "SELECT a FROM t WHERE b = @");
        assert_eq!(first("a.go", "package a\nvar q = `SELECT a\nFROM t`\n"), "SELECT a\nFROM t");
    }

    #[test]
    fn a_heredoc_keeps_its_text() {
        let t = first("a.rb", "q = <<~SQL\n  SELECT a FROM t WHERE b = #{b.id} AND c\nSQL\n");
        assert!(t.contains("SELECT a FROM t WHERE b = @ AND c"), "{t}");
    }
}
