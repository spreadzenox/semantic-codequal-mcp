//! What one file brings to the index. Depends on its content and path alone,
//! so it is computed in parallel and kept as long as the file does not change.
use sci_find::terms::{self, Terms};
use sci_meaning::{Meaning, Parts};
use sci_resolve::unit::Unit;
use sci_uast::{flag, Kind, Lang, NodeId, Role, Tree, NONE};
use serde::{Deserialize, Serialize};

/// Of what is kept: another release reads everything again, and so does a
/// change of the last number, for a record computed differently in between. The
/// records of `sci-dup` have their own number, counted here.
pub const VERSION: u32 =
    ((part(env!("CARGO_PKG_VERSION_MAJOR")) * 100 + part(env!("CARGO_PKG_VERSION_MINOR"))) * 100 + part(env!("CARGO_PKG_VERSION_PATCH"))) * 1000
        + sci_dup::record::VERSION * 50
        + 12;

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
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub lang: Lang,
    pub lines: u32,
    /// Regions the grammar could not read, in bytes.
    pub unread: Vec<(u32, u32)>,
    pub functions: Vec<Function>,
    /// What each function says.
    pub terms: Vec<Terms>,
    pub unit: Unit,
    /// [`sci_dup::Record`], encoded.
    pub copies: Vec<u8>,
    /// [`sci_meaning::Meaning`] of each function, one after the other.
    pub meanings: Vec<u8>,
}

/// The name people call function `f` by: its own, or that of what holds it, as
/// in `const f = () => …`, `{ f: function () … }` or `const F = memo(() => …)`.
/// Empty when it has none. `parents` as given by [`Tree::parents`].
pub fn name(tree: &Tree, parents: &[NodeId], f: NodeId) -> String {
    let own = tree.name(f);
    if !own.is_empty() {
        return own.to_owned();
    }
    let mut at = f;
    // Once through a call that wraps it.
    for _ in 0..2 {
        let above = parents[at as usize];
        if above == NONE {
            break;
        }
        let holds = |role| tree.child(above, role).map(|n| tree.name(n));
        let found = match tree.node(above).kind {
            Kind::Let | Kind::Assign if tree.node(at).role == Role::Value => holds(Role::Target),
            Kind::Entry if tree.node(at).role == Role::Value => Some(tree.name(above))
                .filter(|n| !n.is_empty())
                .or_else(|| holds(Role::Key)),
            Kind::Call if tree.node(at).role == Role::Arg => {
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
        return if word {
            found.to_owned()
        } else {
            String::new()
        };
    }
    String::new()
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

/// Only what a file calls and defines.
pub fn unit(path: &str, source: &str) -> Option<Unit> {
    Some(sci_resolve::read(&sci_langs::read(path, source)?, source, path, "", false))
}

/// Times a text may be read again for the functions it holds.
const NESTED: usize = 8;

pub fn compute(path: &str, source: &str, module: &str) -> Option<Record> {
    let mut tree = sci_langs::read(path, source)?;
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
    let (functions, terms): (Vec<Function>, Vec<Terms>) = tree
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
            let tested = around
                .take_while(|n| (*n as usize) < parents.len())
                .any(|n| match tree.node(n).kind {
                    Kind::Function => sci_dup::record::marked_test(&tree, n),
                    Kind::Class => matches!(tree.name(n), "test" | "tests" | "Tests"),
                    _ => false,
                });
            let terms = terms::of(&tree, f, &name, source);
            let function = Function {
                name,
                holder: holder(&tree, &parents, f).to_owned(),
                start: node.start,
                end: node.end,
                start_line: line(node.start),
                end_line: line(node.end.saturating_sub(1)),
                statements: statements.min(u16::MAX as usize) as u16,
                params: tree.with_role(f, Role::Param).count().min(255) as u8,
                flags: node.flags & !TESTED | if tested { TESTED } else { 0 },
            };
            (function, terms)
        })
        .unzip();
    tree.unread.extend(unread);
    let meanings = functions
        .iter()
        .flat_map(|f| Meaning::of_function(&f.parts(path, source)).0)
        .collect();
    Some(Record {
        lang: tree.lang,
        lines: starts.len() as u32,
        unread: tree.unread.clone(),
        functions,
        terms,
        meanings,
        copies: sci_dup::Record::of(&tree, source).encode(),
        unit: sci_resolve::read(&tree, source, path, module, false),
    })
}
