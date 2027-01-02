//! What a file says beside its code, for the function added to it: the types of
//! Python, that nothing but a reader checks, and a line of documentation.
use crate::extract::Run;
use crate::layout::start_of;
use crate::project::{words, Project};
use crate::view::{line_start, slice};
use sci_engine::pair::Text;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, NONE};

const DEPTH: u32 = 5;
/// Used where the file cannot say more.
pub const ANY: &str = "Any";

/// Does the function around say its types?
pub fn typed(text: &Text, function: NodeId) -> bool {
    let tree = &text.tree;
    tree.child(function, Role::Type).is_some() || tree.with_role(function, Role::Param).any(|p| tree.child(p, Role::Type).is_some())
}

/// The type of a variable of Python, where all that is written of it agrees.
pub fn variable(project: &Project, text: &Text, functions: &[NodeId], name: &str) -> Option<String> {
    of(project, text, functions, name, DEPTH)
}

fn of(project: &Project, text: &Text, functions: &[NodeId], name: &str, depth: u32) -> Option<String> {
    let tree = &text.tree;
    let depth = depth.checked_sub(1)?;
    for f in functions {
        let mut found: Vec<String> = Vec::new();
        for id in tree.subtree(*f) {
            let own = |t: NodeId| tree.node(t).kind == Kind::Name && tree.name(t) == name;
            match tree.node(id).kind {
                Kind::Param if tree.name(id) == name => {
                    let ty = slice(text, tree.child(id, Role::Type)?).to_owned();
                    let p = tree.node(id);
                    // `*names: str` holds a tuple, `**more: str` a dictionary.
                    found.push(match p.is(flag::VARIADIC) {
                        false => ty,
                        true if text.source[..p.end as usize][p.start as usize..].starts_with("**") || text.source[..p.start as usize].ends_with("**") => format!("dict[str, {ty}]"),
                        true => format!("tuple[{ty}, ...]"),
                    });
                }
                Kind::Let | Kind::Assign if tree.with_role(id, Role::Target).any(own) => {
                    if let Some(ty) = tree.child(id, Role::Type).map(|t| slice(text, t)) {
                        // `role: Final = …` says that nothing sets it again, not what it is.
                        let bare = ["Final", "ClassVar"].into_iter().find_map(|m| ty.strip_prefix("typing.").unwrap_or(ty).strip_prefix(m));
                        match bare {
                            Some("") => return None,
                            Some(of) if of.starts_with('[') => return Some(of[1..of.len() - 1].to_owned()),
                            _ => return Some(ty.to_owned()),
                        }
                    }
                    if tree.node(id).op == Op::None {
                        let mut from = tree.child(id, Role::Value)?;
                        // `a, b = 1, "x"`: each its own.
                        let targets: Vec<NodeId> = tree.with_role(id, Role::Target).collect();
                        if targets.len() > 1 {
                            let each: Vec<NodeId> = tree.children(from).collect();
                            if tree.node(from).kind != Kind::Tuple || each.len() != targets.len() {
                                return None;
                            }
                            from = each[targets.iter().position(|t| own(*t))?];
                        }
                        found.push(value(project, text, functions, from, depth)?);
                    }
                }
                // Bound by a loop, a `with` or a list: not looked at.
                Kind::Loop | Kind::Item | Kind::Tuple | Kind::Catch if tree.with_role(id, Role::Target).any(own) => return None,
                _ => {}
            }
        }
        if !found.is_empty() {
            found.sort_by_key(|t| (t == "None", t.clone()));
            found.dedup();
            // An empty list says less than a full one.
            if found.len() == 2 && found[1].starts_with(&format!("{}[", found[0])) {
                found.remove(0);
            }
            return match &found[..] {
                [one] if one != "None" => Some(one.clone()),
                [one, none] if none == "None" => Some(if one.contains("None") { one.clone() } else { format!("{one} | None") }),
                _ => None,
            };
        }
    }
    None
}

const TEXT: &[&str] = &["strip", "lstrip", "rstrip", "lower", "upper", "join", "format", "replace", "decode", "hexdigest", "isoformat", "strftime", "title", "removeprefix", "removesuffix", "capitalize", "read_text", "as_posix", "getvalue"];

/// What compares to give one answer.
const PLAIN: &[&str] = &["str", "bytes", "int", "float", "bool", "None"];

/// The type of an expression of Python.
pub fn value(project: &Project, text: &Text, functions: &[NodeId], id: NodeId, depth: u32) -> Option<String> {
    let tree = &text.tree;
    let depth = depth.checked_sub(1)?;
    let n = tree.node(id);
    let inner = |id: NodeId| value(project, text, functions, id, depth);
    let some = |s: &str| Some(s.to_owned());
    match n.kind {
        Kind::Template => some("str"),
        Kind::Literal => some(match n.op {
            Op::Str => "str",
            Op::Bytes => "bytes",
            Op::Int => "int",
            Op::Float => "float",
            Op::Bool => "bool",
            Op::Null => "None",
            _ => return None,
        }),
        Kind::Name => of(project, text, functions, tree.name(id), depth),
        Kind::List => {
            let items: Vec<_> = tree.children(id).collect();
            match items[..] {
                [] => {
                    let up = text.parents[id as usize];
                    let name = tree.child(up, Role::Target).map(|t| tree.name(t))?;
                    filled(project, text, functions, name, depth).map(|t| format!("list[{t}]")).or(some("list"))
                }
                // `[1, "a"]` is of two.
                [first, ref rest @ ..] => {
                    let ty = inner(first)?;
                    rest.iter().all(|i| inner(*i).as_ref() == Some(&ty)).then(|| format!("list[{ty}]"))
                }
            }
        }
        Kind::Tuple => {
            let mut all: Vec<String> = tree.children(id).map(inner).collect::<Option<_>>()?;
            all.dedup();
            (all.len() == 1).then(|| format!("tuple[{}, ...]", all[0]))
        }
        Kind::Map => some("dict[str, Any]"),
        Kind::Unary if n.op == Op::Not => some("bool"),
        Kind::Unary if n.op == Op::Await => inner(tree.child(id, Role::Value)?),
        Kind::Unary if n.op == Op::Neg => inner(tree.child(id, Role::Value)?),
        // An array of numbers compared, or divided, gives an array.
        Kind::Binary if n.op.compares() => {
            let plain = |r| tree.child(id, r).and_then(inner).is_some_and(|t| PLAIN.contains(&t.as_str()));
            (matches!(n.op, Op::In | Op::NotIn | Op::Is | Op::IsNot) || plain(Role::Left) && plain(Role::Right)).then(|| "bool".into())
        }
        Kind::Binary if matches!(n.op, Op::Div) => {
            let left = inner(tree.child(id, Role::Left)?)?;
            let numbers = || Some(["int", "float"].contains(&&*left) && ["int", "float"].contains(&inner(tree.child(id, Role::Right)?)?.as_str()));
            if left == "Path" { Some(left) } else { numbers()?.then(|| "float".into()) }
        }
        Kind::Binary if matches!(n.op, Op::Add | Op::Sub | Op::Mul | Op::Or) => {
            let (a, b) = (inner(tree.child(id, Role::Left)?)?, inner(tree.child(id, Role::Right)?)?);
            (a == b).then_some(a)
        }
        Kind::Call => {
            let callee = tree.child(id, Role::Callee)?;
            let name = tree.name(callee);
            if tree.node(callee).kind == Kind::Member {
                let object = tree.child(callee, Role::Object)?;
                let whole = slice(text, callee);
                return match whole {
                    "os.environ.copy" => some("dict[str, str]"),
                    "json.loads" | "json.load" => some(ANY),
                    "json.dumps" | "os.path.join" => some("str"),
                    "subprocess.run" => some("subprocess.CompletedProcess[str]").filter(|_| slice(text, id).contains("text=True")),
                    // `frame["name"].str.lower()` is a column.
                    _ if tree.name(object) == "str" || tree.name(object) == "dt" => None,
                    // A date and a path have one too.
                    _ if name == "replace" && (tree.with_role(id, Role::Arg).count() < 2 || slice(text, id).contains('=')) => None,
                    _ if TEXT.contains(&name) => match inner(object) {
                        Some(ty) if ty == "bytes" && !matches!(name, "decode" | "hexdigest") => Some(ty),
                        _ => some("str"),
                    },
                    _ if name == "encode" || name == "digest" || name == "read_bytes" => some("bytes"),
                    _ if name == "copy" => inner(object),
                    _ if matches!(name, "startswith" | "endswith" | "is_file" | "exists" | "is_dir") => some("bool"),
                    // A method of the same class says what it gives.
                    _ if tree.name(object) == "self" => {
                        let class = std::iter::successors(Some(id), |n| Some(text.parents[*n as usize]).filter(|p| *p != NONE)).find(|n| tree.node(*n).kind == Kind::Class)?;
                        let of = tree.functions().find(|f| tree.name(*f) == name && tree.subtree(class).contains(f))?;
                        let ty = slice(text, tree.child(of, Role::Type)?).to_owned();
                        writable(text, &ty).then_some(ty)
                    }
                    _ if matches!(name, "resolve" | "with_suffix" | "with_name" | "expanduser") => inner(object).filter(|t| t == "Path"),
                    _ => None,
                };
            }
            match name {
                "str" | "repr" | "input" => return some("str"),
                "int" | "len" | "ord" => return some("int"),
                "float" => return some("float"),
                "bool" | "isinstance" | "any" | "all" => return some("bool"),
                "dict" => return some("dict"),
                "list" | "sorted" => return some("list"),
                "set" => return some("set"),
                _ => {}
            }
            if name.starts_with(char::is_uppercase) && words(&text.source).any(|w| w == name) {
                return some(name);
            }
            // As the function it calls says.
            let mut known = project.named(name).filter(|(u, f)| u.lang == Lang::Python && f.within.is_none());
            let (unit, f) = known.next().filter(|_| known.next().is_none())?;
            let there = project.text(&unit.path);
            let there = there.as_ref().as_ref()?;
            let ty = slice(there, there.tree.child(f.node, Role::Type)?).to_owned();
            writable(text, &ty).then_some(ty)
        }
        _ => None,
    }
}

/// What is appended to a list.
fn filled(project: &Project, text: &Text, functions: &[NodeId], name: &str, depth: u32) -> Option<String> {
    let tree = &text.tree;
    let item = functions.iter().flat_map(|f| tree.subtree(*f)).find_map(|id| {
        let callee = tree.child(id, Role::Callee).filter(|_| tree.node(id).kind == Kind::Call)?;
        let own = tree.name(callee) == "append" && tree.child(callee, Role::Object).is_some_and(|o| tree.name(o) == name);
        own.then(|| tree.child(id, Role::Arg)).flatten()
    })?;
    value(project, text, functions, item, depth)
}

/// Can the file write this type with what it imports, and `Any`?
pub fn writable(text: &Text, ty: &str) -> bool {
    const OWN: &[&str] = &["str", "int", "float", "bool", "bytes", "None", "list", "dict", "tuple", "set", "object", ANY];
    let bound = |w: &str| text.tree.children(0).filter(|c| matches!(text.tree.node(*c).kind, Kind::Import | Kind::Class | Kind::Let | Kind::Assign)).any(|c| words(slice(text, c)).any(|k| k == w));
    // `argparse.Namespace`: the module is enough.
    ty.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')).filter_map(|p| words(p).next()).all(|w| OWN.contains(&w) || bound(w))
}

/// Does the file say what most of its functions of that kind are?
pub fn documents(text: &Text, private: bool) -> bool {
    let tree = &text.tree;
    let (mut with, mut all) = (0, 0);
    for f in tree.functions().filter(|f| !tree.name(*f).is_empty() && !tree.node(*f).is(flag::LAMBDA)) {
        let own = if tree.lang == Lang::Python { tree.name(f).starts_with('_') } else { !slice(text, f).starts_with("export") && !text.source[..tree.node(f).start as usize].trim_end().ends_with("export") };
        if own != private {
            continue;
        }
        all += 1;
        let start = tree.node(f).start as usize;
        let above = text.source[..line_start(&text.source, start)].trim_end();
        with += usize::from(match tree.lang {
            Lang::Python => tree.child(f, Role::Body).and_then(|b| tree.children(b).next()).is_some_and(|d| tree.node(d).kind == Kind::Literal && tree.node(d).op == Op::Str),
            _ => above.ends_with("*/"),
        });
    }
    all > 1 && with * 5 >= all * 3
}

/// The comment that stands just above the statements, alone above them.
pub fn remark(r: &Run, start: usize) -> Option<(usize, String)> {
    let source = &r.text.source;
    let mark = if r.text.tree.lang == Lang::Python { "#" } else { "//" };
    let first = line_start(source, start);
    let own = start_of(source, start);
    let mut at = first;
    let mut lines = Vec::new();
    while at > 0 {
        let up = line_start(source, at - 1);
        let line = source[up..at].trim_end();
        let block = mark == "//" && lines.is_empty() && line.strip_prefix(own).is_some_and(|l| l.starts_with("/*") && l.find("*/") == Some(l.len() - 2));
        if block {
            let said = line.trim_start().trim_start_matches(['/', '*']).trim_end_matches(['/', '*']).trim();
            return Some((up, said.to_owned()));
        }
        let Some(said) = line.strip_prefix(own).and_then(|l| l.strip_prefix(mark)) else { break };
        lines.insert(0, said.trim().to_owned());
        at = up;
    }
    let banner = lines.iter().any(|l| l.contains("──") || l.contains("---") || l.contains("===") || l.is_empty() || l.contains("noqa") || l.contains("eslint"));
    (!lines.is_empty() && lines.len() < 4 && !banner).then(|| (at, lines.join("\n")))
}

/// The type of values that are all written as such.
pub fn literal(values: &[String]) -> Option<&'static str> {
    let of = |v: &String| {
        let bare = v.trim_start_matches(['f', 'r']);
        if bare.starts_with(['"', '\'']) { return Some("str"); }
        if v == "True" || v == "False" { return Some("bool"); }
        if v.parse::<i64>().is_ok() { return Some("int"); }
        v.parse::<f64>().is_ok().then_some("float")
    };
    let first = of(values.first()?)?;
    values.iter().all(|v| of(v) == Some(first)).then_some(first)
}

/// `Dict[str, int]` in a file of Python that never writes `dict[…]`.
pub fn older(source: &str, head: String) -> String {
    let taken: String = source.split("from typing import").skip(1).map(|s| if s.trim_start().starts_with('(') { s.split(')').next() } else { s.lines().next() }.unwrap_or("")).collect::<Vec<_>>().join(",");
    [("dict[", "Dict"), ("list[", "List"), ("tuple[", "Tuple"), ("set[", "Set")].iter().fold(head, |head, (new, old)| {
        let whole = |s: &str| s.match_indices(new).any(|(i, _)| !s[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_'));
        if !words(&taken).any(|w| w == *old) || whole(source) { return head; }
        let mut out = String::new();
        let mut last = 0;
        for (i, m) in head.match_indices(new).filter(|(i, _)| !head[..*i].ends_with(|c: char| c.is_alphanumeric() || c == '_')) {
            out += &head[last..i];
            out += old;
            out.push('[');
            last = i + m.len();
        }
        out + &head[last..]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A type that is wrong is worse than none: none is asked.
    #[test]
    fn a_type_is_said_only_when_it_is_the_only_one() {
        let dir = tempfile::tempdir().unwrap();
        let said = |code: &str| {
            let source = format!("def f(rows, limit: int, raw: bytes, name: str):\n    out = {code}\n    return out\n");
            std::fs::write(dir.path().join("a.py"), &source).unwrap();
            let cache = tempfile::tempdir().unwrap();
            let engine = sci_engine::Engine::open(dir.path(), Some(cache.path())).unwrap();
            let state = engine.refresh(|_, _| {}).unwrap();
            let project = Project::new(&engine, &state);
            let text = Text::read("a.py", source).unwrap();
            let function = text.tree.functions().next().unwrap();
            variable(&project, &text, &[function], "out")
        };
        for (code, ty) in [("limit > 3", "bool"), ("limit / 2", "float"), ("name.strip()", "str"), ("raw.strip()", "bytes"), ("name in rows", "bool"), ("[1, 2]", "list[int]"), ("name.replace('a', 'b')", "str")] {
            assert_eq!(said(code).as_deref(), Some(ty), "{code}");
        }
        for code in ["rows > 3", "rows / 2", "rows.str.lower()", "rows.replace(tzinfo=None)", "[1, 'a']", "[1, limit / 2]"] {
            assert_eq!(said(code), None, "{code}");
        }
    }
}
