//! What does the same and that a reader would still send back.
use crate::extract::{parts, Run};
use crate::view::{line_end, slice};
use sci_engine::pair::Text;
use sci_uast::{Kind, Lang, NodeId, Op, Role, NONE};

/// `writer.WriteEndArray()` in the new function, `writer.WriteStartArray()` left
/// where it was: neither of them is whole.
pub fn half(r: &Run, function: NodeId) -> Option<String> {
    const PAIRS: [[&str; 2]; 7] = [["start", "end"], ["begin", "end"], ["push", "pop"], ["enter", "leave"], ["enter", "exit"], ["lock", "unlock"], ["save", "restore"]];
    let tree = &r.text.tree;
    let (from, to) = r.range();
    // Each call: where, on what, the words of its name.
    let calls: Vec<(NodeId, String, Vec<String>)> = tree.subtree(function).filter(|n| tree.node(*n).kind == Kind::Call).filter_map(|n| {
        let callee = tree.child(n, Role::Callee)?;
        let on = tree.child(callee, Role::Object).map_or("", |o| slice(r.text, o));
        Some((n, on.to_owned(), parts(tree.name(callee))))
    }).collect();
    let within = |n: NodeId| n >= from && n < to;
    let other = |words: &[String], side: usize| PAIRS.iter().filter(|p| words.iter().any(|w| w == p[side]) && (p[0] != "push" || words.len() > 1)).map(|p| {
        words.iter().map(|w| if w == p[side] { p[1 - side].to_owned() } else { w.clone() }).collect::<Vec<_>>()
    }).collect::<Vec<_>>();
    calls.iter().filter(|c| within(c.0)).find_map(|(at, on, words)| {
        let find = |side: usize, near: &dyn Fn(NodeId) -> bool| {
            let with = other(words, side);
            calls.iter().find(|c| near(c.0) && c.1 == *on && with.contains(&c.2)).map(|c| slice(r.text, c.0))
        };
        let said = |s: &str| s.split('(').next().unwrap_or("").to_owned();
        let ends = find(1, &|n| n < from).filter(|_| find(1, &|n| within(n) && n < *at).is_none());
        let starts = || find(0, &|n| n >= to).filter(|_| find(0, &|n| within(n) && n > *at).is_none());
        ends.map(|s| format!("it ends what `{}` starts outside of it", said(s))).or_else(|| starts().map(|s| format!("it starts what `{}` ends outside of it", said(s))))
    })
}

/// `useMemo(() => …, [a, b])`: a function of the component would have to be in that list.
pub fn listed(r: &Run, host: NodeId) -> bool {
    let tree = &r.text.tree;
    let up = |n: NodeId| std::iter::successors(Some(n), |n| Some(r.text.parents[*n as usize]).filter(|p| *p != NONE));
    matches!(tree.lang, Lang::JavaScript | Lang::TypeScript) && up(host).any(|n| tree.node(n).kind == Kind::Function) && r.around().into_iter().filter(|n| *n > host).any(|f| {
        let call = r.text.parents[f as usize];
        tree.node(f).kind == Kind::Function && tree.node(call).kind == Kind::Call && tree.with_role(call, Role::Arg).count() > 1
            && tree.child(call, Role::Callee).is_some_and(|c| matches!(tree.name(c), "useMemo" | "useCallback" | "useEffect" | "useLayoutEffect"))
    })
}

/// Only checks: the one that fails would no longer say where.
pub fn asserts(r: &Run) -> bool {
    let tree = &r.text.tree;
    let checks = |n: NodeId| tree.node(n).kind == Kind::Assert || tree.node(n).kind == Kind::Call && tree.child(n, Role::Callee).is_some_and(|c| tree.name(c).to_lowercase().ends_with("assert"));
    !sci_dup::is_test(&r.text.path) && r.nodes.iter().all(|n| checks(*n) || tree.children(*n).count() == 1 && tree.children(*n).all(checks))
}

/// The same line, that ends with another comment there: `// stops at "done"`, `// stops at "fi"`.
pub fn apart(r: &Run, others: &[&Run]) -> Option<String> {
    let mark = if matches!(r.text.tree.lang, Lang::Python | Lang::Ruby) { " # " } else { " // " };
    let said = |r: &Run| -> Vec<(String, String)> {
        let (a, b) = r.span();
        r.text.source[a..line_end(&r.text.source, b)].lines().filter_map(|l| l.split_once(mark)).filter(|(code, _)| !code.trim().is_empty())
            .map(|(code, note)| (code.split(['=', '(']).next_back().unwrap_or("").split_whitespace().collect(), note.trim().to_owned())).collect()
    };
    let own = said(r);
    others.iter().find_map(|o| {
        let theirs = said(o);
        own.iter().find(|(code, note)| theirs.iter().any(|t| t.0 == *code) && !theirs.iter().any(|t| t.1 == *note)).map(|c| c.1.clone())
    })
}

/// A key whose type is one of what it is looked up in: `item[key]`.
pub fn key(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    let number = parts(name).last().is_some_and(|w| w.len() == 1 || matches!(&**w, "idx" | "index" | "pos" | "at" | "row" | "col"));
    !number && r.all().any(|n| tree.node(n).kind == Kind::Name && tree.name(n) == name && tree.node(n).role == Role::Index
        && tree.child(r.text.parents[n as usize], Role::Object).is_some_and(|o| tree.node(o).kind != Kind::Literal))
}

/// `inline` where the functions of a header are written so: `static` would give each file its own.
pub fn headed<'a>(text: &Text, owner: NodeId, shape: &'a str) -> std::borrow::Cow<'a, str> {
    let header = text.path.rsplit('.').next().is_some_and(|e| e.starts_with('h'));
    let word = ["static inline ", "inline "].into_iter().find(|w| slice(text, owner).starts_with(w));
    match word.filter(|_| header && matches!(text.tree.lang, Lang::C | Lang::Cpp)) {
        Some(word) => shape.replacen("static ", word, 1).into(),
        None => shape.into(),
    }
}

/// `for (row in rows) …`, and `row` read after it.
pub fn turning(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    r.all().any(|n| tree.node(n).kind == Kind::Loop && tree.with_role(n, Role::Target).any(|t| tree.subtree(t).any(|x| tree.node(x).kind == Kind::Name && tree.name(x) == name)))
}

/// Set in some cases, and never read by these statements.
pub fn passed(r: &Run, name: &str) -> bool {
    let tree = &r.text.tree;
    r.all().filter(|n| tree.node(*n).kind == Kind::Name && tree.name(*n) == name).all(|n| {
        let set = r.text.parents[n as usize];
        tree.node(n).role == Role::Target && tree.node(set).kind == Kind::Assign && tree.node(set).op == Op::None
    })
}
