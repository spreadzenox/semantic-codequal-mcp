//! What one file brings to the index. Depends on its content and path alone,
//! so it is computed in parallel and kept as long as the file does not change.
use sci_find::terms::{self, Terms};
use sci_meaning::{Meaning, Parts};
use sci_resolve::unit::Unit;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree, NONE};
use serde::{Deserialize, Serialize};

/// Of what is kept: another release reads everything again, and so does a
/// change of the last number, for a record computed differently in between. The
/// records of `sci-dup` have their own number, counted here.
pub const VERSION: u32 =
    ((part(env!("CARGO_PKG_VERSION_MAJOR")) * 100 + part(env!("CARGO_PKG_VERSION_MINOR"))) * 100 + part(env!("CARGO_PKG_VERSION_PATCH"))) * 1000
        + sci_dup::record::VERSION * 50
        + 23;

const fn part(number: &str) -> u32 {
    match u32::from_str_radix(number, 10) {
        Ok(n) => n,
        Err(_) => panic!("a number"),
    }
}

/// Flag of a function of the tests, by its marks or the module it is in: a
/// bit the trees use for something no function has.
pub const TESTED: u16 = flag::VALUED;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Function {
    pub name: String,
    /// The class around it, empty when there is none.
    pub holder: String,
    pub start: u32,
    pub end: u32,
    pub start_line: u32,
    pub end_line: u32,
    /// Line of the name: an annotation above it is not the name, though it
    /// leaves with the function when code is cut or moved by its range.
    pub name_line: u32,
    /// Statements of the body: how much there is to reuse.
    pub statements: u16,
    pub params: u8,
    pub flags: u16,
}

impl Function {
    /// What is read of it in `source`, the text of the file at `path`.
    pub fn parts<'a>(&'a self, path: &'a str, source: &'a str) -> Parts<'a> {
        let (start, end) = (self.start as usize, self.end as usize);
        Parts {
            code: source.get(start..end).unwrap_or(""),
            comment: source.get(..start).map_or("", |s| &s[above(s, start)..]),
            holder: &self.holder,
            path,
            name: &self.name,
        }
    }

    /// The line to name it by.
    pub fn anchor(&self) -> u32 {
        self.name_line
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub lang: Lang,
    pub lines: u32,
    /// Regions the grammar could not read, in bytes.
    pub unread: Vec<(u32, u32)>,
    /// What stopped the reading for want of fuel, empty when nothing did.
    pub limit: String,
    pub functions: Vec<Function>,
    /// What each function says.
    pub terms: Vec<Terms>,
    pub unit: Unit,
    /// [`sci_dup::Record`], encoded.
    pub copies: Vec<u8>,
    /// [`sci_meaning::Meaning`] of each function, one after the other.
    pub meanings: Vec<u8>,
    pub rules: sci_rules::Facts,
}

/// The name people call function `f` by: its own, or that of what holds it, as
/// in `const f = () => …`, `{ f: function () … }` or `const F = memo(() => …)`.
/// Empty when it has none. `parents` as given by [`Tree::parents`].
pub fn name(tree: &Tree, parents: &[NodeId], f: NodeId) -> String {
    named(tree, parents, f).0
}

/// What holds `f`, when the name it goes by is that of what holds it and not
/// of the function itself: `const schema = z.object({…}).refine((data) => …)`
/// names the callback `schema`, but `schema` is the object, not a function to
/// call. `None` when the name is bound to the function itself (`function f`,
/// `const f = (…) => …`, a method, a property whose value is the function) or
/// when a wrapper sci knows gives the function back holds it (`memo`,
/// `useCallback`). `parents` as given by [`Tree::parents`].
pub fn inside(tree: &Tree, parents: &[NodeId], f: NodeId) -> Option<String> {
    let (name, bound) = named(tree, parents, f);
    (!name.is_empty() && !bound).then_some(name)
}

/// Calls that give back the function they are handed, so the name of what
/// holds the call is the function's own: the same list `sci-slow` knows.
fn gives_back(tree: &Tree, call: NodeId) -> bool {
    let callee = tree.child(call, Role::Callee).map_or("", |c| tree.name(c));
    let last = callee.rsplit(['.', ':']).next().unwrap_or(callee);
    matches!(last, "useCallback" | "memo" | "forwardRef" | "observer" | "debounce" | "throttle" | "asyncHandler" | "catchAsync")
}

/// [`name`], with whether that name is bound to the function itself.
fn named(tree: &Tree, parents: &[NodeId], f: NodeId) -> (String, bool) {
    let own = tree.name(f);
    if !own.is_empty() {
        return (own.to_owned(), true);
    }
    let mut at = f;
    let mut local = None;
    let mut bound = true;
    // Once through a call that wraps it.
    for _ in 0..2 {
        let above = parents[at as usize];
        if above == NONE {
            break;
        }
        let holds = |role| tree.child(above, role).map(|n| tree.name(n));
        let found = match tree.node(above).kind {
            Kind::Let | Kind::Assign if tree.node(at).role == Role::Value => {
                local = Some(above);
                holds(Role::Target)
            }
            // Only the function that is the value itself, not a block in a
            // call that the value makes: `map { … }` is not the key's function.
            Kind::Entry if at == f && tree.node(at).role == Role::Value => Some(tree.name(above))
                .filter(|n| !n.is_empty())
                .or_else(|| holds(Role::Key)),
            // `let names = users.map { … }`: Swift wraps no function to name it, the closure is only given.
            Kind::Call if tree.node(at).role == Role::Arg && tree.lang != Lang::Swift => {
                // Through a call that does not give the function back, the
                // name above is what holds it, not the function itself.
                if !gives_back(tree, above) {
                    bound = false;
                }
                at = above;
                continue;
            }
            _ => None,
        };
        let found = found.unwrap_or("").trim_matches(['"', '\'', '`', ':']);
        // The key of an entry can be any text.
        let word = found
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | '-'));
        if !word {
            return (String::new(), bound);
        }
        // A local that is never called as a function, `let only = arg.map(|s| …)`,
        // is no function of its own: the fragment stands under the function
        // that holds it. One called by its name keeps it.
        if let Some(at) = local.filter(|_| !found.contains('.')) {
            if let Some((within, holder)) = holder_function(tree, parents, at) {
                if !called_in(tree, within, found) {
                    return (holder, false);
                }
            }
        }
        return (found.to_owned(), bound);
    }
    (String::new(), bound)
}

/// The nearest function above `from` that has a name of its own.
fn holder_function(tree: &Tree, parents: &[NodeId], from: NodeId) -> Option<(NodeId, String)> {
    let mut at = parents.get(from as usize).copied()?;
    while at != NONE {
        if tree.node(at).kind == Kind::Function && !tree.name(at).is_empty() {
            return Some((at, tree.name(at).to_owned()));
        }
        at = parents.get(at as usize).copied().filter(|n| *n != NONE)?;
    }
    None
}

/// Whether `name` is called as a function anywhere inside `within`.
fn called_in(tree: &Tree, within: NodeId, name: &str) -> bool {
    tree.subtree(within).any(|n| {
        tree.node(n).kind == Kind::Call
            && tree
                .child(n, Role::Callee)
                .is_some_and(|c| tree.name(c).rsplit(['.', ':']).next() == Some(name))
    })
}

/// The class around function `f`, empty when there is none.
pub fn holder<'a>(tree: &'a Tree, parents: &[NodeId], f: NodeId) -> &'a str {
    let around = std::iter::successors(Some(f), |n| parents.get(*n as usize).copied());
    let mut around = around.skip(1).take_while(|n| *n != NONE);
    around
        .find(|n| tree.node(*n).kind == Kind::Class)
        .map_or("", |n| tree.name(n))
}

/// Start of the comment lines right above `start`; attributes may stand between.
pub fn above(source: &str, start: usize) -> usize {
    let mut from = source[..start].rfind('\n').map_or(0, |n| n + 1);
    let mut kept = start;
    while from > 0 {
        let line_start = source[..from - 1].rfind('\n').map_or(0, |n| n + 1);
        let line = source[line_start..from - 1].trim();
        let marks = ["//", "#", "*", "/*", "--", "@", "["];
        let comment = marks.iter().any(|m| line.starts_with(m)) || line.ends_with("*/");
        if !comment || line.starts_with("#include") || line.starts_with("#define") {
            break;
        }
        kept = line_start;
        from = line_start;
    }
    kept
}

/// Line of the name of function `f`, past its decorators: what is between
/// them and the name (a receiver, a type) is skipped with them.
fn name_line(tree: &Tree, source: &str, f: NodeId, line: impl Fn(u32) -> u32) -> u32 {
    let node = tree.node(f);
    let own = tree.name(f);
    if own.is_empty() {
        return line(node.start);
    }
    let skip: Vec<(usize, usize)> = tree
        .children(f)
        .filter(|c| matches!(tree.node(*c).role, Role::Decorator | Role::Param | Role::Type))
        .map(|c| (tree.node(c).start as usize, tree.node(c).end as usize))
        .collect();
    let text = &source[node.start as usize..node.end as usize];
    let mut i = 0;
    while i < text.len() {
        let at = node.start as usize + i;
        if let Some(&(_, to)) = skip.iter().find(|&&(from, to)| at >= from && at < to) {
            i = to - node.start as usize;
            continue;
        }
        let c = text[i..].chars().next().unwrap();
        if matches!(c, '`' | '"' | '\'') {
            match text[i + 1..].find(c) {
                Some(end) => {
                    let inner = &text[i + 1..i + 1 + end];
                    if inner == own || format!("`{inner}`") == own {
                        return line(node.start + i as u32);
                    }
                    i += end + 2;
                }
                None => i += c.len_utf8(),
            }
        } else if c.is_alphanumeric() || matches!(c, '_' | '$') {
            let from = i;
            i += c.len_utf8();
            while i < text.len() {
                let d = text[i..].chars().next().unwrap();
                if !(d.is_alphanumeric() || matches!(d, '_' | '$')) {
                    break;
                }
                i += d.len_utf8();
            }
            if &text[from..i] == own {
                return line(node.start + from as u32);
            }
        } else {
            i += c.len_utf8();
        }
    }
    line(node.start)
}

/// `#[cfg(test)]` on `id`: it exists only in test builds. `cfg(not(test))`
/// and `cfg(any(test, …))` exist in production builds too.
fn cfg_test(tree: &Tree, source: &str, id: NodeId) -> bool {
    tree.with_role(id, Role::Decorator).any(|d| {
        let node = tree.node(d);
        let text = source.get(node.start as usize..node.end as usize).unwrap_or("");
        let squashed: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        squashed.contains("cfg(test)") || squashed.contains("cfg(all(test,") || squashed.contains("cfg(all(test)")
    })
}

/// A `#if DEBUG` region around `id`, where test helpers stand in C and Swift.
fn debug_region(tree: &Tree, source: &str, id: NodeId) -> bool {
    let node = tree.node(id);
    if node.kind != Kind::If || node.op != Op::Preproc {
        return false;
    }
    let to = tree.child(id, Role::Then).map_or(node.end, |n| tree.node(n).start);
    let head = source.get(node.start as usize..to as usize).unwrap_or("");
    head.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == "DEBUG")
}

/// Only what a file calls and defines.
pub fn unit(path: &str, source: &str) -> Option<Unit> {
    Some(sci_resolve::read(&sci_langs::read(path, source)?, source, path, "", false))
}

/// Times a text may be read again for the functions it holds.
const NESTED: usize = 8;

pub fn compute(path: &str, source: &str, module: &str) -> Option<Record> {
    let source = &*sci_langs::code(path, source);
    let mut tree = sci_langs::read(path, source)?;
    let limit = tree.limit.clone();
    // A reader of its own: what makes it fall costs the rest nothing.
    let rules = crate::safely(|| sci_rules::of(path, &tree, source)).unwrap_or_default();
    let mut starts = vec![0u32];
    starts.extend(
        source
            .bytes()
            .enumerate()
            .filter(|(_, b)| *b == b'\n')
            .map(|(i, _)| i as u32 + 1),
    );
    let line = |at: u32| starts.partition_point(|s| *s <= at) as u32;
    let parents = tree.parents();
    // What a function says is read again for each one around it: hundreds of them,
    // one in the other, are a text that lost its closing brackets.
    let (mut room, mut unread) = (NESTED * source.len(), Vec::new());
    let mut triples = tree
        .functions()
        .filter(|f| tree.child(*f, Role::Body).is_some())
        .map(|f| (f, name(&tree, &parents, f)))
        .filter(|(_, name)| !name.is_empty())
        .filter(|(f, _)| {
            let node = tree.node(*f);
            let left = room.checked_sub((node.end - node.start) as usize);
            room = left.unwrap_or(0);
            unread.extend(left.is_none().then_some((node.start, node.end)));
            left.is_some()
        })
        .map(|(f, name)| {
            let node = tree.node(f);
            let statements = tree
                .subtree(f)
                .filter(|n| {
                    matches!(
                        tree.node(*n).kind,
                        Kind::Let
                            | Kind::Assign
                            | Kind::If
                            | Kind::Loop
                            | Kind::Switch
                            | Kind::Try
                            | Kind::Return
                            | Kind::Throw
                            | Kind::Yield
                            | Kind::With
                            | Kind::Call
                    )
                })
                .count();
            let around = std::iter::successors(Some(f), |n| parents.get(*n as usize).copied());
            let tested = around.take_while(|n| (*n as usize) < parents.len()).any(|n| {
                sci_dup::record::marked_test(&tree, n)
                    || tree.node(n).kind == Kind::Class && matches!(tree.name(n), "test" | "tests" | "Tests")
                    || cfg_test(&tree, source, n)
                    || debug_region(&tree, source, n)
            });
            let terms = terms::of(&tree, f, &name, source);
            // The meaning hears the words of the object as the terms do.
            let held_name = holder(&tree, &parents, f).to_owned();
            let (held, object) = terms::object_words(&tree, f);
            let above = source.get(..node.start as usize).map_or("", |s| &s[above(s, node.start as usize)..]);
            let comment = if held.is_empty() && object.is_empty() {
                above.to_owned()
            } else {
                format!("{above} {held} {}", object.join(" ")).trim().to_owned()
            };
            let code = source.get(node.start as usize..node.end as usize).unwrap_or("");
            let meaning = Meaning::of_function(&Parts { code, comment: &comment, holder: &held_name, path, name: &name }).0;
            // A fragment named for the function that holds it is named at that declaration.
            let anchor = if tree.name(f).is_empty() {
                holder_function(&tree, &parents, f)
                    .filter(|(_, held)| held == &name)
                    .map_or_else(|| name_line(&tree, source, f, &line), |(at, _)| name_line(&tree, source, at, &line))
            } else {
                name_line(&tree, source, f, &line)
            };
            let function = Function {
                name,
                holder: held_name,
                start: node.start,
                end: node.end,
                start_line: line(node.start),
                end_line: line(node.end.saturating_sub(1)),
                name_line: anchor,
                statements: statements.min(u16::MAX as usize) as u16,
                params: tree.with_role(f, Role::Param).count().min(255) as u8,
                flags: node.flags & !TESTED | if tested { TESTED } else { 0 },
            };
            (function, terms, meaning)
        })
        .collect::<Vec<_>>();
    let unit = sci_resolve::read(&tree, source, path, module, false);
    // Methods made by a call in the file are in the index of the callers:
    // read the same declarations here, so that the search finds them too.
    let mut made = Vec::new();
    for decl in &unit.functions {
        let name = decl.name.to_string();
        if name.is_empty() || decl.node as usize >= tree.nodes.len() || triples.iter().any(|(f, _, _)| f.start == decl.span.0 && f.end == decl.span.1) {
            continue;
        }
        let mut at = decl.node;
        let mut callee = "";
        for _ in 0..4 {
            at = parents.get(at as usize).copied().unwrap_or(NONE);
            if at == NONE {
                break;
            }
            if tree.node(at).kind == Kind::Call {
                callee = tree.child(at, Role::Callee).map_or("", |c| tree.name(c).rsplit(['.', ':']).next().unwrap_or(tree.name(c)));
                break;
            }
        }
        let block = tree.node(decl.node).kind == Kind::Function;
        if !(block && matches!(callee, "define_method" | "scope") || !block && (callee == "delegate" || callee.contains("attr"))) {
            continue;
        }
        let held_name = match &decl.owner {
            sci_resolve::unit::Owner::Class(c) => unit.classes.get(*c as usize).map_or_else(String::new, |cl| cl.name.to_string()),
            _ => holder(&tree, &parents, decl.node).to_owned(),
        };
        let around = std::iter::successors(Some(decl.node), |n| parents.get(*n as usize).copied());
        let tested = around.take_while(|n| (*n as usize) < parents.len()).any(|n| {
            sci_dup::record::marked_test(&tree, n)
                || tree.node(n).kind == Kind::Class && matches!(tree.name(n), "test" | "tests" | "Tests")
                || cfg_test(&tree, source, n)
                || debug_region(&tree, source, n)
        });
        let statements = if block {
            tree.subtree(decl.node)
                .filter(|n| {
                    matches!(
                        tree.node(*n).kind,
                        Kind::Let | Kind::Assign | Kind::If | Kind::Loop | Kind::Switch | Kind::Try | Kind::Return | Kind::Throw | Kind::Yield | Kind::With | Kind::Call
                    )
                })
                .count()
        } else {
            0
        };
        let function = Function {
            holder: held_name.clone(),
            start: decl.span.0,
            end: decl.span.1,
            start_line: line(decl.span.0),
            end_line: line(decl.span.1.saturating_sub(1)),
            name_line: if block { name_line(&tree, source, decl.node, &line) } else { line(decl.span.0) },
            statements: statements.min(u16::MAX as usize) as u16,
            params: if block { tree.with_role(decl.node, Role::Param).count().min(255) as u8 } else { 0 },
            flags: if tested { TESTED } else { 0 },
            name,
        };
        let words = if block {
            terms::of(&tree, decl.node, &function.name, source)
        } else {
            terms::of_words(&format!("{} {held_name}", function.name))
        };
        let above = source.get(..decl.span.0 as usize).map_or("", |s| &s[above(s, decl.span.0 as usize)..]);
        let code = source.get(decl.span.0 as usize..decl.span.1 as usize).unwrap_or("");
        let meaning = Meaning::of_function(&Parts { code, comment: above, holder: &held_name, path, name: &function.name }).0;
        made.push((function, words, meaning));
    }
    triples.extend(made);
    tree.unread.extend(unread);
    let mut meanings: Vec<u8> = Vec::new();
    let (mut functions, mut terms) = (Vec::new(), Vec::new());
    for (function, words, meaning) in triples {
        functions.push(function);
        terms.push(words);
        meanings.extend(meaning);
    }
    Some(Record {
        lang: tree.lang,
        // As `wc -l`, plus one for a last line without its newline: `starts`
        // holds one start past the end when the text ends with a newline.
        lines: (starts.len() - if source.is_empty() || source.ends_with('\n') { 1 } else { 0 }) as u32,
        unread: tree.unread.clone(),
        limit,
        functions,
        terms,
        meanings,
        rules,
        copies: sci_dup::Record::of(&tree, source).encode(),
        unit,
    })
}
