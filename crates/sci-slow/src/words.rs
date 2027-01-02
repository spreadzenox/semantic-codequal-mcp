//! How each language writes the data structures a fix needs.
use crate::edit::{fresh, Edits};
use crate::facts::Cx;
use crate::search::{Gives, Search};
use sci_uast::{Kind, Lang, NodeId, Op, Role};

/// The type of the elements of `list`, as written in the file.
pub fn element(cx: &Cx, list: NodeId) -> Option<String> {
    let t = cx.t;
    for d in cx.defs(list) {
        let from = d.ty.or_else(|| {
            let v = d.value?;
            match cx.kind(v) {
                Kind::Composite | Kind::Call => t.child(v, Role::Type).or_else(|| cx.called(v).filter(|c| c.name == "make").and_then(|c| c.args.first().copied())),
                _ => None,
            }
        });
        let Some(ty) = from else { continue };
        let written = cx.text(ty).trim();
        if let Some(e) = written.strip_prefix("[]").or_else(|| written.strip_prefix("...")) {
            return Some(e.to_owned());
        }
        if let Some(e) = written.trim_end_matches('&').trim_end().strip_suffix("[]") {
            return Some(e.trim_start_matches("readonly ").to_owned());
        }
        if t.lang == Lang::Swift && written.starts_with('[') && written.ends_with(']') {
            return Some(written[1..written.len() - 1].to_owned());
        }
        if d.ty.is_none() && matches!(cx.t.lang, Lang::CSharp | Lang::Java | Lang::Kotlin) {
            return Some(written.to_owned());
        }
        if let (Some(a), Some(b)) = (written.find('<'), written.rfind('>')) {
            return Some(written[a + 1..b].to_owned());
        }
    }
    None
}

/// The type of `x.field` when the file declares the struct of `x`.
fn field_type(cx: &Cx, class: &str, field: &str) -> Option<String> {
    let t = cx.t;
    let class = class.trim_start_matches(['*', '&']);
    let c = (0..t.nodes.len() as NodeId).find(|n| cx.kind(*n) == Kind::Class && t.name(*n) == class)?;
    let body = t.child(c, Role::Body)?;
    let f = t.children(body).find(|n| cx.kind(*n) == Kind::Let && t.with_role(*n, Role::Target).any(|x| t.name(x) == field))?;
    Some(cx.text(t.child(f, Role::Type)?).to_owned())
}

/// `Map<String, User>` where the file says the type of the key: Java before 10 has no `var`.
fn mapped(cx: &Cx, s: &Search, many: bool) -> String {
    let written = || {
        let of = element(cx, s.list)?;
        let key = s.key.as_ref()?.1;
        let key = if cx.kind(key) == Kind::Name { of.clone() } else { field_type(cx, &of, cx.t.name(key))? };
        let key = match key.as_str() {
            "int" => "Integer",
            "char" => "Character",
            "long" => "Long",
            "short" | "byte" | "float" | "double" | "boolean" => return None,
            key => key,
        };
        let of = if many { format!("{}<{of}>", jvm(cx, "java.util.List")) } else { of };
        Some(format!("{}<{key}, {of}>", jvm(cx, "java.util.Map")))
    };
    written().unwrap_or_else(|| "var".into())
}

/// What to write to look values up: a line before the loop, and the test.
pub struct Lookup {
    pub build: String,
    pub used: String,
}

fn import(cx: &Cx, edits: &mut Edits, line: &str, known: &str) {
    if cx.src.contains(known) {
        return;
    }
    let t = cx.t;
    let first = t.tops().into_iter().find(|c| cx.kind(*c) == Kind::Import && !cx.text(*c).contains("__future__"));
    match first {
        Some(i) => {
            let start = t.node(i).start as usize;
            let line_start = cx.src[..start].rfind('\n').map_or(0, |i| i + 1);
            edits.span(line_start, line_start, format!("{line}\n"));
        }
        None => {
            let first = t.tops().into_iter().find(|c| !matches!((cx.kind(*c), t.node(*c).op), (Kind::Literal, Op::Str))).unwrap_or(0);
            let at = t.node(first).start as usize;
            edits.span(at, at, format!("{line}\n"));
        }
    }
}

pub fn need_deque(cx: &Cx, edits: &mut Edits) -> &'static str {
    if cx.src.contains("import collections") && !cx.src.contains("deque") {
        return "collections.deque";
    }
    import(cx, edits, "from collections import deque", "import deque");
    "deque"
}

/// `java.util.Set` as this file can write it: short where it is imported.
pub fn jvm<'a>(cx: &Cx, full: &'a str) -> &'a str {
    let Some((package, name)) = full.rsplit_once('.') else { return full };
    let known = cx.t.subtree(0).filter(|n| cx.kind(*n) == Kind::Import).any(|n| {
        let line = cx.text(n).trim_start_matches("import").trim().trim_end_matches(';').trim_end();
        line == full || line.strip_suffix(".*") == Some(package)
    });
    if known { name } else { full }
}

/// The elements of a list or of an array of Java, one after the other.
fn stream(cx: &Cx, list: NodeId) -> String {
    let text = cx.text(list);
    let array = cx.defs(list).iter().any(|d| d.ty.is_some_and(|ty| cx.text(ty).trim_end().ends_with(['[', ']'])));
    if array { format!("{}.stream({text})", jvm(cx, "java.util.Arrays")) } else { format!("{text}.stream()") }
}

/// `{ it.id }` or `{ user -> user.id }`.
fn block(elem: &str, value: &str) -> String {
    if elem == "it" { format!("{{ {value} }}") } else { format!("{{ {elem} -> {value} }}") }
}

/// Adds `"strings"` to the imports of a Go file.
pub fn need_go(cx: &Cx, edits: &mut Edits, package: &str) -> Option<()> {
    let quoted = format!("\"{package}\"");
    if cx.src.contains(&quoted) {
        return Some(());
    }
    if let Some(i) = cx.src.find("import (") {
        edits.span(i + 8, i + 8, format!("\n\t{quoted}"));
        return Some(());
    }
    let i = cx.src.find("\nimport \"")?;
    edits.span(i + 1, i + 1, format!("import {quoted}\n"));
    Some(())
}

/// `{ $0.id }` or `{ user in user.id }`.
fn swift_block(elem: &str, value: &str) -> String {
    if elem == "$0" { format!("{{ {value} }}") } else { format!("{{ {elem} in {value} }}") }
}

pub fn lookup(cx: &Cx, s: &Search, edits: &mut Edits) -> Option<Lookup> {
    let _ = &edits;
    let list = cx.text(s.list).trim_start_matches('&').to_owned();
    let what = cx.text(s.what);
    let base = cx.place(s.list).unwrap_or_else(|| "values".into());
    let not = if s.negated { "!" } else { "" };
    let out = |build: String, used: String| Some(Lookup { build, used });
    let key = s.key.as_ref().map(|(e, k)| (e.as_str(), cx.text(*k)));
    let by = |k: &str| {
        let w = crate::size::words(k.rsplit(['.', '>', ':']).next().unwrap_or("key"));
        format!("by_{}", w.join("_"))
    };
    let named = |cx: &Cx, k: &str| {
        let suffix = by(k);
        if matches!(cx.t.lang, Lang::Python | Lang::Ruby | Lang::Rust | Lang::C | Lang::Cpp) {
            fresh(cx, &base, &suffix)
        } else {
            let camel: String = suffix.split('_').enumerate().map(|(i, w)| if i == 0 { w.to_owned() } else { crate::capital(w) }).collect();
            fresh(cx, &base, &camel)
        }
    };
    if s.gives == Gives::Position {
        return None;
    }
    if s.gives == Gives::Found {
        let n = match key {
            Some((_, k)) => fresh(cx, &base, &(crate::size::words(k.rsplit(['.', '>', ':']).next().unwrap_or("key")).join("_") + "s")),
            None => fresh(cx, &base, "set"),
        };
        let bare = key.filter(|(e, k)| e != k);
        return match cx.t.lang {
            Lang::Python => {
                let made = bare.map_or(format!("set({list})"), |(e, k)| format!("{{{k} for {e} in {list}}}"));
                out(format!("{n} = {made}"), format!("{what} {}in {n}", if s.negated { "not " } else { "" }))
            }
            Lang::JavaScript | Lang::TypeScript => {
                let made = bare.map_or(list.clone(), |(e, k)| format!("{list}.map({e} => {k})"));
                out(format!("const {n} = new Set({made});"), format!("{not}{n}.has({what})"))
            }
            Lang::Swift => {
                let made = bare.map_or(list.clone(), |(e, k)| format!("{list}.map {}", swift_block(e, k)));
                out(format!("let {n} = Set({made})"), format!("{not}{n}.contains({what})"))
            }
            Lang::CSharp => {
                let made = bare.map_or(list.clone(), |(e, k)| format!("{list}.Select({e} => {k})"));
                out(format!("var {n} = {made}.ToHashSet();"), format!("{not}{n}.Contains({what})"))
            }
            Lang::Java => {
                let made = match bare {
                    Some((e, k)) => format!("{}.map({e} -> {k}).collect({}.toSet())", stream(cx, s.list), jvm(cx, "java.util.stream.Collectors")),
                    None => format!("new {}<>({list})", jvm(cx, "java.util.HashSet")),
                };
                let ty = element(cx, s.list).filter(|_| bare.is_none()).map_or("var".to_owned(), |e| format!("{}<{e}>", jvm(cx, "java.util.Set")));
                out(format!("{ty} {n} = {made};"), format!("{not}{n}.contains({what})"))
            }
            Lang::Kotlin => {
                let made = bare.map_or(list.clone(), |(e, k)| format!("{list}.map {}", block(e, k)));
                let used = if cx.kind(s.whole) == Kind::Binary { format!("{what} {not}in {n}") } else { format!("{not}{n}.contains({what})") };
                out(format!("val {n} = {made}.toHashSet()"), used)
            }
            Lang::Ruby => {
                let made = bare.map_or(list.clone(), |(e, k)| format!("{list}.map {{ |{e}| {k} }}"));
                out(format!("{n} = {made}.to_set"), format!("{not}{n}.include?({what})"))
            }
            Lang::Php => out(format!("{n} = array_flip({list});"), format!("{not}isset({n}[{what}])")),
            Lang::Rust => {
                let made = bare.map_or("cloned()".to_owned(), |(e, k)| format!("map(|{e}| {k}.clone())"));
                out(
                    format!("let {n}: std::collections::HashSet<_> = {list}.iter().{made}.collect();"),
                    format!("{not}{n}.contains({})", if what.starts_with('&') || cx.text(cx.up[s.what as usize]).starts_with('&') { format!("&{}", what.trim_start_matches('&')) } else if bare.is_some() { format!("&{what}") } else { what.to_owned() }),
                )
            }
            Lang::Go => {
                let e = element(cx, s.list)?;
                out(format!("{n} := make(map[{e}]bool, len({list}))\nfor _, v := range {list} {{\n\t{n}[v] = true\n}}"), format!("{not}{n}[{what}]"))
            }
            Lang::Cpp => {
                let e = element(cx, s.list)?;
                out(format!("const std::unordered_set<{e}> {n}({list}.begin(), {list}.end());"), format!("{n}.count({what}) {} 0", if s.negated { "==" } else { "!=" }))
            }
            Lang::C => None,
        };
    }
    let (e, k) = key?;
    let n = named(cx, k);
    match (cx.t.lang, s.gives) {
        // The first one wins, as in the search.
        (Lang::Python, Gives::Item) => out(format!("{n} = {{{k}: {e} for {e} in reversed({list})}}"), format!("{n}.get({what})")),
        (Lang::Python, Gives::Items) => out(format!("{n} = {{}}\nfor {e} in {list}:\n    {n}.setdefault({k}, []).append({e})"), format!("{n}.get({what}, [])")),
        (Lang::JavaScript | Lang::TypeScript, Gives::Item) => {
            out(format!("const {n} = new Map({list}.map({e} => [{k}, {e}]{}).reverse());", if cx.t.lang == Lang::TypeScript { " as const" } else { "" }), format!("{n}.get({what})"))
        }
        (Lang::JavaScript | Lang::TypeScript, _) => {
            let ty = if cx.t.lang == Lang::TypeScript { "<any, any[]>" } else { "" };
            out(
                format!("const {n} = new Map{ty}();\nfor (const {e} of {list}) {{\n  if (!{n}.has({k})) {n}.set({k}, []);\n  {n}.get({k}).push({e});\n}}"),
                format!("({n}.get({what}) ?? [])"),
            )
        }
        (Lang::Ruby, Gives::Item) => out(format!("{n} = {list}.reverse.to_h {{ |{e}| [{k}, {e}] }}"), format!("{n}[{what}]")),
        (Lang::Ruby, _) => out(format!("{n} = {list}.group_by {{ |{e}| {k} }}"), format!("{n}.fetch({what}, [])")),
        (Lang::Swift, Gives::Item) => out(format!("let {n} = Dictionary(grouping: {list}) {}", swift_block(e, k)), format!("{n}[{what}]?.first")),
        (Lang::Swift, Gives::Items) => out(format!("let {n} = Dictionary(grouping: {list}) {}", swift_block(e, k)), format!("({n}[{what}] ?? [])")),
        (Lang::CSharp, Gives::Item) => out(format!("var {n} = {list}.DistinctBy({e} => {k}).ToDictionary({e} => {k});"), format!("{n}.GetValueOrDefault({what})")),
        (Lang::CSharp, _) => out(format!("var {n} = {list}.ToLookup({e} => {k});"), format!("{n}[{what}]")),
        (Lang::Java, Gives::Item) => {
            let collectors = jvm(cx, "java.util.stream.Collectors");
            out(format!("{} {n} = {}.collect({collectors}.toMap({e} -> {k}, {e} -> {e}, (first, next) -> first));", mapped(cx, s, false), stream(cx, s.list)), format!("{n}.get({what})"))
        }
        (Lang::Java, _) => {
            let collectors = jvm(cx, "java.util.stream.Collectors");
            let none = format!("{}.emptyList()", jvm(cx, "java.util.Collections"));
            let used = format!("{n}.getOrDefault({what}, {none})");
            out(format!("{} {n} = {}.collect({collectors}.groupingBy({e} -> {k}));", mapped(cx, s, true), stream(cx, s.list)), used)
        }
        // The first one wins, as in the search.
        (Lang::Kotlin, Gives::Item) => out(format!("val {n} = {list}.reversed().associateBy {}", block(e, k)), format!("{n}[{what}]")),
        (Lang::Kotlin, _) => out(format!("val {n} = {list}.groupBy {}", block(e, k)), format!("{n}[{what}].orEmpty()")),
        (Lang::Rust, Gives::Item) => out(
            format!("let {n}: std::collections::HashMap<_, _> = {list}.iter().rev().map(|{e}| (&{k}, {e})).collect();"),
            format!("{n}.get(&{}).copied()", what.trim_start_matches('&')),
        ),
        (Lang::Php, _) => out(format!("{n} = [];\nforeach ({list} as ${e}) {{\n    {n}[{k}][] = ${e};\n}}"), format!("({n}[{what}] ?? [])")),
        (Lang::Go, _) => {
            let of = element(cx, s.list)?;
            let id = s.key.as_ref()?.1;
            let ty = if cx.kind(id) == Kind::Name { of.clone() } else { field_type(cx, &of, cx.t.name(id))? };
            out(format!("{n} := make(map[{ty}][]{of})\nfor _, {e} := range {list} {{\n\t{n}[{k}] = append({n}[{k}], {e})\n}}"), format!("{n}[{what}]"))
        }
        _ => None,
    }
}
