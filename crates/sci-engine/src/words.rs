//! The last word on "the same code": the text itself, token by token. The tree
//! leaves out what an adapter does not know how to say.
use crate::pair::Text;
use sci_dup::record::for_builds;
use sci_uast::{Kind, Lang, NodeId, Op, Role, Tree};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// A stretch of a file, and the names of its own.
pub struct Stretch<'a> {
    text: &'a Text,
    range: Range<usize>,
    locals: HashSet<&'a str>,
    /// How the function calls itself, and whether it does: another one may have its name.
    own: &'a str,
    again: bool,
}

fn bound<'a>(tree: &'a Tree, within: NodeId, out: &mut HashSet<&'a str>) {
    for id in tree.subtree(within).skip(1) {
        let node = tree.node(id);
        if matches!(node.kind, Kind::Param | Kind::Function) {
            out.insert(tree.name(id));
        } else if node.role == Role::Target {
            out.extend(tree.subtree(id).filter(|n| tree.node(*n).kind == Kind::Name && (*n == id || !matches!(node.kind, Kind::Member | Kind::Index))).map(|n| tree.name(n)));
        }
    }
    tree.held(within).into_iter().for_each(|name| {
        out.remove(name);
    });
}

/// The names a function, or a statement, binds for itself.
pub fn locals(tree: &Tree, within: NodeId) -> HashSet<&str> {
    let mut out = HashSet::new();
    bound(tree, within, &mut out);
    out
}

impl<'a> Stretch<'a> {
    pub fn node(text: &'a Text, id: NodeId) -> Self {
        let node = text.tree.node(id);
        Self { text, range: node.start as usize..node.end as usize, locals: HashSet::new(), own: "", again: false }
    }

    pub fn function(text: &'a Text, f: NodeId) -> Self {
        let node = text.tree.node(f);
        let mut locals = HashSet::new();
        bound(&text.tree, f, &mut locals);
        Self { text, range: node.start as usize..node.end as usize, locals, own: text.tree.name(f), again: !text.overloaded(f) }
    }

    pub fn lines(text: &'a Text, lines: (u32, u32)) -> Option<Self> {
        let (from, to) = text.bytes(lines)?;
        let mut locals = HashSet::new();
        for f in text.tree.functions() {
            let node = text.tree.node(f);
            if (node.start as usize) < to && node.end as usize > from {
                bound(&text.tree, f, &mut locals);
            }
        }
        Some(Self { text, range: from..to, locals, own: "", again: false })
    }

    /// Its tokens, without comments and documentation. A token says whether it
    /// names something of its own: after a dot, it does not.
    pub fn tokens(&self) -> Vec<&'a str> {
        let (source, lang) = (self.text.source.as_str(), self.text.tree.lang);
        let tree = &self.text.tree;
        let documents: HashMap<usize, usize> = (0..tree.nodes.len() as NodeId)
            .filter(|b| lang != Lang::Swift && tree.node(*b).kind == Kind::Block)
            .flat_map(|b| tree.children(b))
            .map(|n| tree.node(n))
            .filter(|n| n.kind == Kind::Literal && n.op == Op::Str)
            // Nor what says in which builds a function is.
            .chain(tree.functions().flat_map(|f| tree.with_role(f, Role::Decorator)).filter(|d| for_builds(tree, *d)).map(|d| tree.node(d)))
            .map(|n| (n.start as usize, n.end as usize))
            .collect();
        let (mut out, mut at) = (Vec::new(), self.range.start);
        while at < self.range.end {
            let rest = &source[at..];
            let first = rest.chars().next().unwrap_or(' ');
            let end = |mark: &str| rest.find(mark).unwrap_or(rest.len());
            let hash = matches!(lang, Lang::Python | Lang::Ruby) || lang == Lang::Php && !rest.starts_with("#[");
            let slash = !matches!(lang, Lang::Python | Lang::Ruby);
            let length = if let Some(end) = documents.get(&at) {
                at = (*end).max(at + 1);
                continue;
            } else if first == '#' && hash || rest.starts_with("//") && slash {
                at += end("\n");
                continue;
            } else if rest.starts_with("/*") && slash {
                at += (end("*/") + 2).min(rest.len());
                continue;
            } else if first.is_whitespace() {
                at += first.len_utf8();
                continue;
            } else if first.is_alphanumeric() || first == '_' {
                rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len())
            } else {
                quoted(rest, lang).unwrap_or(first.len_utf8())
            };
            out.push(&rest[..length]);
            at += length;
        }
        // Marks that end a statement or a list, written or not.
        let closes = |t: Option<&&str>| t.is_none_or(|t| matches!(*t, ")" | "]" | "}"));
        let kept = out.iter().enumerate().filter(|(i, t)| **t != ";" && !(**t == "," && closes(out.get(i + 1))));
        kept.map(|(_, t)| *t).collect()
    }
}

/// Length of the string that starts here.
fn quoted(rest: &str, lang: Lang) -> Option<usize> {
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\'' | '`'))?;
    // `'a` is a lifetime.
    if quote == '\'' && lang == Lang::Rust && !rest[1..].starts_with('\\') && rest.chars().nth(2) != Some('\'') {
        return None;
    }
    let mark = if lang == Lang::Python && (rest.starts_with("\"\"\"") || rest.starts_with("'''")) { &rest[..3] } else { &rest[..1] };
    let mut at = mark.len();
    while at < rest.len() {
        if rest[at..].starts_with(mark) {
            return Some(at + mark.len());
        }
        let next = rest[at..].chars().next().map_or(1, char::len_utf8);
        at += next;
        if &rest[at - next..at] == "\\" {
            at += rest[at..].chars().next().map_or(0, char::len_utf8);
        }
    }
    Some(rest.len())
}

fn word(t: &str) -> bool {
    t.starts_with(|c: char| c.is_alphabetic() || c == '_')
}

/// Who may call a function is no part of what it does: the one that is shared says it, its copy seldom does.
const OPEN: [&str; 7] = ["export", "default", "pub", "public", "private", "protected", "internal"];

/// Do both say the same, each local standing for one local?
pub fn same(a: &Stretch, b: &Stretch) -> bool {
    let (x, y) = (a.tokens(), b.tokens());
    let (mut to, mut from) = (HashMap::new(), HashMap::new());
    let mut stand = |s: &str, t: &str| -> bool {
        let (s, t) = (s.to_owned(), t.to_owned());
        to.entry(s.clone()).or_insert_with(|| t.clone()) == &t && from.entry(t).or_insert_with(|| s.clone()) == &s
    };
    let own = !a.own.is_empty() && !b.own.is_empty();
    // `A::f` and `B::f` are told by their place.
    let named = |l: &[&str], own: &str| l.iter().position(|t| *t == own).unwrap_or(0);
    let (mut i, mut j) = (0, 0);
    if own {
        let (p, q) = (named(&x, a.own.rsplit(['.', ':']).next().unwrap_or("")), named(&y, b.own.rsplit(['.', ':']).next().unwrap_or("")));
        let head = |l: &[&str], at: usize| -> Vec<String> {
            let mut head: Vec<String> = l[..at].iter().map(|t| (*t).to_owned()).collect();
            while head.len() >= 3 && head[head.len() - 1] == ":" && head[head.len() - 2] == ":" {
                head.truncate(head.len() - 3);
            }
            // `func (a *A)`: what the class is for the others; a copy or a pointer is a part of it.
            if head.len() > 2 && head[0] == "func" && head[1] == "(" {
                head.retain(|t| !t.starts_with(|c: char| c.is_alphanumeric() || c == '_'));
            }
            let part = head.first().is_some_and(|t| t == "pub") && head.get(1).is_some_and(|t| t == "(");
            let open = if part { head.iter().position(|t| t == ")").map_or(1, |n| n + 1) } else { head.iter().take_while(|t| OPEN.contains(&t.as_str())).count() };
            head.split_off(open)
        };
        if head(&x, p) != head(&y, q) {
            return false;
        }
        (i, j) = ((p + 1).min(x.len()), (q + 1).min(y.len()));
        if p == 0 && q == 0 && (x.first() != Some(&a.own) || y.first() != Some(&b.own)) {
            (i, j) = (0, 0);
        }
    }
    if x.len() - i != y.len() - j {
        return false;
    }
    (0..x.len() - i).all(|n| {
        let (s, t) = (x[i + n], y[j + n]);
        let member = n > 0 && (matches!(x[i + n - 1], "." | "?.") || i + n > 1 && matches!((x[i + n - 2], x[i + n - 1]), ("-", ">") | (":", ":")));
        // `f(rows=lines)`, `{rows: lines}`: the first says how the other calls it.
        let next = |k: usize| x.get(i + n + k).copied().unwrap_or("");
        let label = next(1) == "=" && next(2) != "=" || next(1) == ":" && next(2) != ":";
        if label && s == t {
            return true;
        }
        if word(s) && word(t) && !member {
            return match (a.locals.contains(s), b.locals.contains(t)) {
                (true, true) => stand(s, t),
                (false, false) => s == t || own && a.again && b.again && s == a.own && t == b.own,
                _ => false,
            };
        }
        s == t || strings(s, t, a, b, &mut stand)
    })
}

/// Two strings that say the same, the names in their holes apart: `f"{x}"`.
fn strings(s: &str, t: &str, a: &Stretch, b: &Stretch, stand: &mut impl FnMut(&str, &str) -> bool) -> bool {
    let quotes = ['"', '\'', '`'];
    if s.len() < 2 || t.len() < 2 || !s.starts_with(quotes) || !t.starts_with(quotes) {
        return false;
    }
    let free = matches!(a.text.tree.lang, Lang::Python | Lang::JavaScript | Lang::TypeScript);
    let (p, q) = (&s[..1], &t[..1]);
    if p != q && !(free && p != "`" && q != "`") {
        return false;
    }
    let split = |s: &str| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for c in s.chars() {
            let part = c.is_alphanumeric() || c == '_';
            match out.last_mut().filter(|w| part && w.ends_with(|d: char| d.is_alphanumeric() || d == '_')) {
                Some(w) => w.push(c),
                None => out.push(c.into()),
            }
        }
        out
    };
    let (x, y) = (split(&s[1..s.len() - 1]), split(&t[1..t.len() - 1]));
    let mut depth = 0;
    x.len() == y.len()
        && (0..x.len()).all(|i| {
            let (u, v) = (x[i].as_str(), y[i].as_str());
            depth += i32::from(u == "{") - i32::from(u == "}");
            let hole = depth > 0 || i > 0 && x[i - 1] == "$";
            u == v && !(hole && a.locals.contains(u) && !stand(u, v)) || hole && a.locals.contains(u) && b.locals.contains(v) && stand(u, v)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(file: &str, a: &str, b: &str) -> bool {
        let texts = [a, b].map(|s| Text::read(file, s.into()).expect("known language"));
        let sides = texts.each_ref().map(|t| Stretch::function(t, t.longest().expect("a function").node));
        same(&sides[0], &sides[1])
    }

    #[test]
    fn only_locals_may_have_another_name() {
        let one = "def f(rows):\n    # all of them\n    n = 0\n    for r in rows:\n        n += r.size\n    return f\"{n} in {rows}\"\n";
        assert!(told("a.py", one, one));
        assert!(told("a.py", one, "def g(lines):\n    \"\"\"Other words.\"\"\"\n    k = 0\n    for l in lines:\n        k += l.size\n    return f'{k} in {lines}'\n"));
        for (from, to) in [("r.size", "r.length"), ("n = 0", "n = 1"), ("{n} in", "{n} of"), ("{rows}", "{r}"), ("+= r", "-= r"), ("n += r.size", "n += r.size + r.size")] {
            assert!(!told("a.py", one, &one.replace(from, to)), "{from} {to}");
        }
    }

    #[test]
    fn what_a_class_holds_keeps_its_name() {
        let php = "<?php\nfunction f($a) {\n    $f = new class {\n        public function read(int $n) {\n            return $n + 1;\n        }\n    };\n    return $f;\n}\n";
        assert!(told("a.php", php, &php.replace("$n", "$m")));
        assert!(!told("a.php", php, &php.replace("read", "__invoke")));
        let js = "function f(a) {\n  return { read(n) { return n + a; }, size: 1 };\n}\n";
        assert!(told("a.js", js, &js.replace("n)", "m)").replace("n +", "m +")));
        assert!(!told("a.js", js, &js.replace("read", "write")));
    }

    #[test]
    fn who_may_call_it_is_no_part_of_the_code() {
        let one = "async function f(a) {\n  await g(a);\n  return a + 1;\n}\n";
        assert!(told("a.js", one, &format!("export {one}")) && told("a.js", &format!("export default {one}"), one));
        assert!(!told("a.js", one, &format!("export {}", one.replace("async ", ""))));
        let one = "fn f(a: u32) -> u32 {\n    g(a);\n    a + 1\n}\n";
        assert!(told("a.rs", one, &format!("pub {one}")) && told("a.rs", one, &format!("pub(in crate::x) {one}")));
        assert!(!told("a.rs", one, &format!("pub const {one}")));
        let one = "class A {\n    private int f(int a) {\n        g(a);\n        return a + 1;\n    }\n}\n";
        assert!(told("A.java", one, &one.replace("private", "public")) && !told("A.java", one, &one.replace("private", "private static")));
    }

    #[test]
    fn types_and_marks_count() {
        let one = "void f(struct q *q, int n) {\n    int8_t *t = (int8_t*)q->qp;\n    *t++ = n;\n}\n";
        assert!(told("a.c", one, &one.replace(" t ", " u ").replace("*t", "*u")));
        assert!(!told("a.c", one, &one.replace("int8_t", "int16_t")));
        assert!(!told("a.rs", "fn f(a: u32) -> bool {\n    (0..a).contains(&3)\n}\n", "fn f(a: u32) -> bool {\n    (0..=a).contains(&3)\n}\n"));
        assert!(told("a.cpp", "int A::f(int x) {\n    return x + 1;\n}\n", "int B::f(int y) {\n    return y + 1;\n}\n"));
    }
}
