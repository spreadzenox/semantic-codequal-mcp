//! A pattern compiled at each call of a function that a loop calls.
use crate::edit::{fresh, Edits};
use crate::facts::{Cx, Repeat};
use crate::find::{compiles, Cand, What};
use crate::size::{self, short, Size};
use crate::words;
use sci_uast::{Kind, Lang, NodeId, Op, Role};

/// The loops of this file that call the function `f`, straight or through one
/// more function; with the call itself.
fn callers(cx: &Cx, f: NodeId, depth: u32) -> Vec<(NodeId, Repeat)> {
    let t = cx.t;
    let name = t.name(f);
    let mut out = Vec::new();
    if name.is_empty() || depth > 2 || t.functions().filter(|g| t.name(*g) == name).count() > 1 {
        return out;
    }
    for id in cx.calls_of(name) {
        let named = cx.called(id).is_some_and(|c| {
            c.recv.is_none_or(|r| matches!(cx.text(r), "this" | "self" | "Self" | "cls") || t.lang == Lang::Go && cx.kind(r) == Kind::Name)
        });
        if !named || t.subtree(f).contains(&id) {
            continue;
        }
        match cx.repeats(id).into_iter().next() {
            Some(r) => out.push((id, r)),
            None if cx.home(id) != 0 => out.extend(callers(cx, cx.home(id), depth + 1)),
            None => {}
        }
    }
    out
}

/// The start of the lines of comments and attributes above `at`.
fn above_comments(cx: &Cx, at: NodeId) -> usize {
    let start = cx.t.node(at).start as usize;
    let mut line = cx.src[..start].rfind('\n').map_or(0, |i| i + 1);
    while line > 0 {
        let before = cx.src[..line - 1].rfind('\n').map_or(0, |i| i + 1);
        let text = cx.src[before..line].trim();
        if !["//", "#[", "/*", "*", "@", "["].iter().any(|p| text.starts_with(p)) {
            break;
        }
        line = before;
    }
    line
}

/// Straight in the body of a class, where a constant can be declared.
fn in_class(cx: &Cx, id: NodeId) -> bool {
    let up = |n: NodeId| cx.up.get(n as usize).copied().filter(|p| *p != sci_uast::NONE);
    let class = up(id).filter(|b| cx.kind(*b) == Kind::Block).and_then(up);
    class.is_some_and(|c| cx.kind(c) == Kind::Class && cx.t.node(c).op != Op::Interface)
}

fn upper(name: &str) -> String {
    size::words(name).join("_").to_uppercase()
}

pub fn hoisted(cx: &Cx, id: NodeId) -> Option<Cand> {
    let t = cx.t;
    if !compiles(cx, id) {
        return None;
    }
    let home = cx.home(id);
    if home == 0 || cx.above(id).take_while(|a| *a != home).any(|a| cx.kind(a) == Kind::Function) {
        return None;
    }
    // Written in the source, or a constant of the file.
    let vars = cx.vars(home);
    let c = cx.called(id)?;
    let fixed = c.args.iter().all(|a| {
        t.subtree(*a).all(|n| match cx.kind(n) {
            Kind::Call | Kind::This | Kind::Function => false,
            Kind::Name => vars.get(t.name(n)).is_none_or(|v| v.defs.is_empty()) || t.node(n).role == Role::Object && t.name(n) == "RegexOptions",
            _ => true,
        })
    });
    if !fixed || c.args.is_empty() || matches!(t.name(home), "main" | "init") {
        return None;
    }
    let mut whole = id;
    if t.lang == Lang::Rust {
        let p = cx.up[whole as usize];
        if cx.kind(p) != Kind::Member || !matches!(t.name(p), "unwrap" | "expect") {
            return None;
        }
        whole = cx.up[p as usize];
    }
    if t.lang == Lang::Swift {
        whole = cx.up[whole as usize];
        if !cx.text(whole).starts_with("try!") {
            return None;
        }
    }
    if t.lang == Lang::Go && t.name(t.child(id, Role::Callee)?) == "Compile" {
        return None;
    }
    let (call, turn) = callers(cx, home, 0).into_iter().max_by_key(|(_, r)| size::turns(cx, r).level)?;
    let expr = cx.text(whole);
    // Before the function in Go and Rust, before the method in C#, before the
    // statement of the file in JavaScript.
    let at = match t.lang {
        Lang::JavaScript | Lang::TypeScript => cx.above(id).chain([id]).filter(|a| cx.up.get(*a as usize) == Some(&0)).last()?,
        Lang::Go | Lang::Rust | Lang::CSharp => home,
        // A nested class may hold no constant: the outermost one can.
        Lang::Java => cx.above(id).chain([id]).filter(|a| in_class(cx, *a)).last()?,
        // Straight in the file, or in its package.
        Lang::Kotlin => cx.above(id).find(|a| t.tops().contains(a))?,
        // A type with parameters holds no constant: before the declaration of the file.
        Lang::Swift => cx.above(id).chain([id]).filter(|a| cx.up.get(*a as usize) == Some(&0)).last()?,
        _ => return None,
    };
    // A method in Rust lives in a block where no `static` can stand.
    let at = if t.lang == Lang::Rust { cx.above(home).filter(|a| cx.kind(*a) == Kind::Class).last().unwrap_or(at) } else { at };
    let base = t.name(home);
    let is_re = !matches!(t.lang, Lang::JavaScript | Lang::TypeScript);
    let name = fresh(cx, base, if is_re { "re" } else { "format" });
    let (name, line) = match t.lang {
        Lang::Go => (name.clone(), format!("var {name} = {expr}")),
        Lang::Rust => {
            let name = upper(&name);
            (name.clone(), format!("static {name}: std::sync::LazyLock<{}> = std::sync::LazyLock::new(|| {expr});", if cx.src.contains("regex::bytes") { "regex::bytes::Regex" } else { "regex::Regex" }))
        }
        Lang::Java => {
            let name = upper(&name);
            (name.clone(), format!("private static final {} {name} = {expr};", words::jvm(cx, "java.util.regex.Pattern")))
        }
        Lang::Kotlin => {
            let name = upper(&name);
            (name.clone(), format!("private val {name} = {expr}"))
        }
        Lang::CSharp => {
            let name = crate::capital(&name);
            (name.clone(), format!("private static readonly Regex {name} = {expr};"))
        }
        Lang::Swift => (name.clone(), format!("private let {name} = {expr}")),
        _ => (name.clone(), format!("const {name} = {expr};")),
    };
    let mut edits = Edits::default();
    let start = above_comments(cx, at);
    edits.span(start, start, format!("{}{line}\n\n", cx.indent(at)));
    edits.replace(cx, whole, name);
    let sizes: Vec<Size> = vec![size::turns(cx, &turn)];
    Some(Cand {
        what: What::Compile,
        at: id,
        now: format!(
            "`{}` compiles the same pattern at each call, and {} calls it line {}",
            base,
            turn.over.map_or_else(|| "a loop".into(), |o| if size::number(cx.text(o)) { "a loop".into() } else { format!("the loop over `{}`", short(cx.text(o))) }),
            cx.line(t.node(call).start)
        ),
        then: "compiled once for the whole program".into(),
        turn,
        sizes,
        edits,
        provided: None,
        through: Some(call),
        sized: None,
        minor: None,
    })
}
