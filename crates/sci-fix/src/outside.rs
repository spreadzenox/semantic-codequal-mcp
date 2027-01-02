//! Variables that the code around a function sees too: what is written in them must come back.
use crate::extract::Run;
use crate::project::words;
use crate::view::slice;
use sci_engine::pair::Text;
use sci_uast::{Kind, Lang, NodeId, Op, Role, NONE};

/// Why what is written in a variable outlives the function that names it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Seen {
    /// `ref int n`, `int &n`, `&$n`: it is the variable of somebody else.
    Lent,
    /// `static $n`, `global n`: it is there again at the next call.
    Kept,
}

pub fn seen(text: &Text, function: NodeId, name: &str) -> Option<Seen> {
    let (tree, lang) = (&text.tree, text.tree.lang);
    if !matches!(lang, Lang::CSharp | Lang::C | Lang::Cpp | Lang::Php | Lang::Python) {
        return None;
    }
    let bare = name.trim_start_matches('$');
    let body = slice(text, function);
    let kept = |line: &str| {
        let mut all = words(line);
        let first = all.next();
        let says = match lang {
            Lang::Python => matches!(first, Some("global" | "nonlocal")),
            Lang::Php => matches!(first, Some("global" | "static")),
            _ => first == Some("static"),
        };
        says && all.any(|w| w.trim_start_matches('$') == bare)
    };
    if lang != Lang::CSharp && body.split([';', '{', '}', '\n']).skip(1).any(kept) {
        return Some(Seen::Kept);
    }
    let lent = |head: &str| match lang {
        Lang::CSharp => words(head).any(|w| matches!(w, "ref" | "out")) && !words(head).any(|w| w == "readonly"),
        Lang::Cpp => head.trim_end().ends_with('&') && !words(head).any(|w| w == "const"),
        Lang::Php => head.trim_end_matches('$').trim_end().ends_with('&'),
        _ => false,
    };
    tree.subtree(function).any(|id| {
        let (n, up) = (tree.node(id), text.parents[id as usize]);
        let start = n.start as usize;
        match n.kind {
            Kind::Param if tree.name(id).trim_start_matches('$') == bare => {
                let whole = slice(text, id);
                let before = text.source[..start].rsplit(['(', ',']).next().unwrap_or("");
                let end = whole.match_indices(bare).map(|m| m.0).find(|i| !whole[i + bare.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_')).unwrap_or(0);
                lent(&format!("{before}{}", &whole[..end]))
            }
            // `foreach ($rows as &$n)`
            Kind::Name if lang == Lang::Php && tree.name(id).trim_start_matches('$') == bare && ["as &", "=> &"].iter().any(|m| text.source[..start].trim_end_matches('$').ends_with(m)) => true,
            Kind::Name if n.role == Role::Target && tree.name(id).trim_start_matches('$') == bare && up != NONE => {
                // `Parse(text, out int n)`: the variable is its own.
                let given = tree.node(up).op == Op::RefMut || text.parents[up as usize] != NONE && tree.node(text.parents[up as usize]).op == Op::RefMut;
                let alias = lang == Lang::Php && tree.child(up, Role::Value).is_some_and(|v| slice(text, v).starts_with('&') || text.source[..tree.node(v).start as usize].trim_end().ends_with('&'));
                let head = text.source[..start].rsplit([';', '{', '}', '(', '\n']).next().unwrap_or("");
                !given && (alias || tree.node(up).kind != Kind::Assign && lent(head) || lang == Lang::Php && lent(head))
            }
            _ => false,
        }
    }).then_some(Seen::Lent)
}

/// A header that nothing says to be C++.
pub fn of_c(text: &Text) -> bool {
    matches!(text.tree.lang, Lang::C | Lang::Cpp) && text.path.ends_with(".h")
        && !["class ", "namespace ", "template", "::", "nullptr", "constexpr", "virtual "].iter().any(|w| text.source.contains(w))
}

/// May the run write in this variable, or have it written by what it calls?
pub fn written(r: &Run, name: &str) -> bool {
    let (tree, lang) = (&r.text.tree, r.text.tree.lang);
    r.all().filter(|id| tree.node(*id).kind == Kind::Name && tree.name(*id) == name).any(|id| {
        let up = r.text.parents[id as usize];
        let (n, above) = (tree.node(id), tree.node(up));
        // `$rows[] = …`, `row.total = …`: of a copy, nobody would see it.
        let mut at = id;
        while tree.node(at).role == Role::Object && r.text.parents[at as usize] != NONE && matches!(tree.node(r.text.parents[at as usize]).kind, Kind::Index | Kind::Member) {
            at = r.text.parents[at as usize];
        }
        n.role == Role::Target && above.kind != Kind::Let
            || above.op == Op::RefMut
            || matches!(lang, Lang::Php | Lang::CSharp) && at != id && (tree.node(at).role == Role::Target || lang == Lang::CSharp && tree.node(at).role == Role::Callee)
            // Nothing says at the call that the function takes a reference.
            || matches!(lang, Lang::Cpp | Lang::Php) && n.role == Role::Arg && above.kind == Kind::Call
    })
}

/// Is what it holds changed, or may it be: `n.total += 1`, `n.Add(1)`?
pub fn inside(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    r.all().filter(|id| tree.node(*id).kind == Kind::Name && tree.name(*id) == name && tree.node(*id).role == Role::Object).any(|id| {
        let mut at = id;
        while tree.node(at).role == Role::Object && r.text.parents[at as usize] != NONE {
            at = r.text.parents[at as usize];
        }
        matches!(tree.node(at).role, Role::Target | Role::Callee)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_variable_of_somebody_else_is_told_from_its_own() {
        let of = |path: &str, source: &str| {
            let text = Text::read(path, source.into()).unwrap();
            let f = text.tree.functions().next().unwrap();
            seen(&text, f, "n")
        };
        let cs = |head: &str, body: &str| of("a.cs", &format!("class A {{ void F({head}) {{ {body} }} }}"));
        assert_eq!(cs("ref int n", "n++;"), Some(Seen::Lent));
        assert_eq!(cs("Map<int, int> m, out int n", "n = 1;"), Some(Seen::Lent));
        assert_eq!(cs("ref int m, int n", "n++;"), None);
        assert_eq!(cs("", "ref int n = ref Of(1); n++;"), Some(Seen::Lent));
        assert_eq!(cs("string s", "Parse(s, out int n); n++;"), None);
        assert_eq!(cs("", "int n = 0; Count(ref n);"), None);
        let cpp = |head: &str, body: &str| of("a.cpp", &format!("void f({head}) {{ {body} }}\n"));
        assert_eq!(cpp("int &n", "n++;"), Some(Seen::Lent));
        assert_eq!(cpp("int a, int& n", "n++;"), Some(Seen::Lent));
        assert_eq!(cpp("const int &n", "g(n);"), None);
        assert_eq!(cpp("int *n", "(*n)++;"), None);
        assert_eq!(cpp("", "auto &n = of(1); n++;"), Some(Seen::Lent));
        assert_eq!(cpp("", "static int n = 0; n++;"), Some(Seen::Kept));
        assert_eq!(cpp("int a", "int n = a & 1; n++;"), None);
        let php = |head: &str, body: &str| of("a.php", &format!("<?php\nfunction f({head}) {{ {body} }}\n"));
        assert_eq!(php("int &$n", "$n++;"), Some(Seen::Lent));
        assert_eq!(php("int $n", "$n++;"), None);
        assert_eq!(php("$all", "$n = &$all[1]; $n++;"), Some(Seen::Lent));
        assert_eq!(php("$all", "foreach ($all as &$n) { $n++; }"), Some(Seen::Lent));
        assert_eq!(php("", "static $n = 0; $n++;"), Some(Seen::Kept));
        assert_eq!(php("", "global $m, $n; $n++;"), Some(Seen::Kept));
        assert_eq!(of("a.py", "def f():\n    global n\n    n += 1\n"), Some(Seen::Kept));
        assert_eq!(of("a.py", "def f(n):\n    n += 1\n"), None);
    }
}
