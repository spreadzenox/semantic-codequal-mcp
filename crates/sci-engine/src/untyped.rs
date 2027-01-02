//! What a piece of TypeScript does, without what only its compiler reads: a file and the JavaScript built from it
//! say the same, and so do two that name the type of a parameter otherwise.
use crate::pair::Text;
use crate::words;
use sci_uast::vocab::flag;
use sci_uast::{Kind, NodeId, Op, Role};
use std::collections::{HashMap, HashSet};

/// A node that does something: how deep it is, what it is, and what it says.
#[derive(PartialEq)]
struct Step {
    deep: usize,
    is: (Kind, Role, Op, u16),
    says: String,
    own: bool,
}

/// Do both do the same, each local standing for one local? The name of a function or a class is told by its place.
pub fn same(a: (&Text, NodeId), b: (&Text, NodeId)) -> bool {
    let (x, y) = (steps(a), steps(b));
    let (mut to, mut from) = (HashMap::new(), HashMap::new());
    x.len() == y.len()
        && x.iter().zip(&y).enumerate().all(|(i, (s, t))| {
            let named = i == 0 && matches!(s.is.0, Kind::Function | Kind::Class);
            // What stands at the top has the role it had there.
            let alike = s.deep == t.deep && (s.is == t.is || i == 0 && (s.is.0, s.is.2, s.is.3) == (t.is.0, t.is.2, t.is.3)) && s.own == t.own;
            alike && (named || if s.own { *to.entry(&s.says).or_insert(&t.says) == &t.says && *from.entry(&t.says).or_insert(&s.says) == &s.says } else { s.says == t.says })
        })
}

fn steps((text, top): (&Text, NodeId)) -> Vec<Step> {
    let tree = &text.tree;
    let locals: HashSet<&str> = words::locals(tree, top);
    let mut out = Vec::new();
    let mut todo = vec![(top, tree.node(top).role, 0)];
    while let Some((id, role, deep)) = todo.pop() {
        let n = tree.node(id);
        let kids: Vec<NodeId> = tree.children(id).filter(|k| tree.node(*k).kind != Kind::Type).collect();
        let typed = || tree.children(id).any(|k| tree.node(k).kind == Kind::Type);
        // `x as T`, `x!`, `Base<T>`: what is inside. An overload has no body.
        let through = n.kind == Kind::Cast || n.kind == Kind::Unary && n.op == Op::NonNull || n.kind == Kind::Index && typed();
        if let ([inner], true) = (&kids[..], through) {
            todo.push((*inner, role, deep));
            continue;
        }
        if n.kind == Kind::Function && n.is(flag::DECLARATION) && id != top {
            continue;
        }
        let hidden = match n.kind {
            Kind::Param => flag::HELD,
            // `const` or `var`.
            Kind::Let => flag::VALUED,
            Kind::Function | Kind::Class => flag::DEFAULT,
            _ => 0,
        } | flag::PRIVATE;
        let raw = text.source.get(n.start as usize..n.end as usize).unwrap_or("");
        let (op, says) = match (n.kind, n.op) {
            (Kind::Literal, Op::Int | Op::Float) => (Op::Int, number(raw)),
            (Kind::Literal, Op::Str) => (Op::Str, plain(raw)),
            (Kind::Template, op) => (op, plain(&outside(raw))),
            (Kind::Opaque, op) => (op, raw.split_whitespace().collect()),
            (_, op) => (op, tree.name(id).to_owned()),
        };
        let own = matches!(n.kind, Kind::Name | Kind::Param | Kind::Function) && locals.contains(tree.name(id));
        out.push(Step { deep, is: (n.kind, role, op, n.flags & !hidden), says, own });
        todo.extend(kids.into_iter().rev().map(|k| (k, tree.node(k).role, deep + 1)));
    }
    out
}

/// `1_000` and `1e3` are one number.
fn number(raw: &str) -> String {
    let bare = raw.replace('_', "");
    let radix = [("0x", 16), ("0o", 8), ("0b", 2)].into_iter().find_map(|(mark, r)| u64::from_str_radix(bare.to_lowercase().strip_prefix(mark)?, r).ok());
    radix.map(|n| n.to_string()).or_else(|| bare.parse::<f64>().ok().map(|n| n.to_string())).unwrap_or(bare)
}

/// The letters of a string, however they and its quotes are written.
fn plain(raw: &str) -> String {
    let inner = raw.strip_prefix(['"', '\'', '`']).and_then(|r| r.strip_suffix(['"', '\'', '`'])).unwrap_or(raw);
    let mut out = String::new();
    let mut rest = inner.chars();
    while let Some(c) = rest.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let code = |digits: &str| u32::from_str_radix(digits, 16).ok().and_then(char::from_u32);
        let next = rest.next().unwrap_or('\\');
        let after = rest.as_str();
        let (letter, used) = match next {
            'n' => (Some('\n'), 0),
            't' => (Some('\t'), 0),
            'r' => (Some('\r'), 0),
            '0' if !after.starts_with(|c: char| c.is_ascii_digit()) => (Some('\0'), 0),
            'x' => (after.get(..2).and_then(code), 2),
            'u' if after.starts_with('{') => after.find('}').map_or((None, 0), |end| (code(&after[1..end]), end + 1)),
            'u' => (after.get(..4).and_then(code), 4),
            // What stands for itself; the others are left as they are written.
            '\\' | '"' | '\'' | '`' | '$' | '/' => (Some(next), 0),
            _ => (None, 0),
        };
        match letter {
            Some(letter) => {
                out.push(letter);
                rest = after[used..].chars();
            }
            None => out.extend(['\\', next]),
        }
    }
    out
}

/// A template without what its holes hold: that is read apart.
fn outside(raw: &str) -> String {
    let (mut out, mut depth, mut before) = (String::new(), 0, ' ');
    for c in raw.chars() {
        depth += i32::from(c == '{' && (depth > 0 || before == '$'));
        if depth == 0 {
            out.push(c);
        }
        depth -= i32::from(c == '}' && depth > 0);
        before = c;
    }
    out
}
