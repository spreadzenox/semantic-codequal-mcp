//! The same questions, asked through a library: each becomes the statement
//! that the library would send, and each model the table behind it.
mod asks;
mod models;
mod prisma;

pub use asks::asks;
pub use models::{defines, snake};
pub use prisma::{engine as prisma_engine, read as prisma};

use super::sql::{Block, Cmp, Col, Cond, From, Limit, Side, Statement, Verb};
use crate::facts::Cx;
use sci_uast::{Kind, NodeId, Op, Role};
use serde::Serialize;

/// Who writes the schema: the index is added in its words.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum Maker {
    #[default]
    Sql,
    Django,
    SqlAlchemy,
    Prisma,
    Rails,
    Laravel,
    Ef,
    Gorm,
    TypeOrm,
    Drizzle,
    Mongoose,
}

/// The text of a literal, or the bare word of a symbol or a name.
fn word(cx: &Cx, id: NodeId) -> Option<String> {
    let id = cx.bare(id);
    match cx.kind(id) {
        Kind::Literal if matches!(cx.t.node(id).op, Op::Str | Op::Symbol) => Some(cx.text(id).trim_start_matches(['r', 'u', 'b']).trim_matches(['"', '\'', '`', ':']).to_owned()).filter(|_| !cx.text(id).contains('\n')),
        _ => None,
    }
}

/// `["a", "b"]`, `(a, b)`, `"a"`: names in a list or alone.
fn list(cx: &Cx, id: NodeId) -> Vec<String> {
    let id = cx.bare(id);
    match cx.kind(id) {
        Kind::List | Kind::Tuple | Kind::Set | Kind::Composite => cx.t.children(id).filter_map(|c| word(cx, c).or_else(|| last_name(cx, c))).collect(),
        Kind::Call => cx.called(id).map_or(Vec::new(), |c| c.args.iter().filter_map(|a| word(cx, *a).or_else(|| last_name(cx, *a))).collect()),
        _ => word(cx, id).or_else(|| last_name(cx, id)).into_iter().collect(),
    }
}

/// `users.email`, `o.Email`, `email`.
fn last_name(cx: &Cx, id: NodeId) -> Option<String> {
    let id = cx.bare(id);
    matches!(cx.kind(id), Kind::Name | Kind::Member).then(|| cx.t.name(id).to_owned())
}

/// The named arguments and the entries of maps among `args`.
fn named(cx: &Cx, args: &[NodeId]) -> Vec<(String, NodeId)> {
    let mut out = Vec::new();
    for a in args {
        match cx.kind(*a) {
            Kind::NamedArg => out.extend(cx.t.child(*a, Role::Value).map(|v| (cx.t.name(*a).to_owned(), v))),
            Kind::Entry => out.extend(entry(cx, *a)),
            Kind::Map | Kind::Composite => out.extend(cx.t.children(*a).filter_map(|e| entry(cx, e))),
            _ => {}
        }
    }
    out
}

fn entry(cx: &Cx, e: NodeId) -> Option<(String, NodeId)> {
    if cx.kind(e) != Kind::Entry && cx.kind(e) != Kind::NamedArg {
        return None;
    }
    let name = cx.t.name(e).trim_matches(['"', '\'', ':']).to_owned();
    let key = if name.is_empty() { word(cx, cx.t.child(e, Role::Key)?)? } else { name };
    Some((key, cx.t.child(e, Role::Value)?))
}

fn truth(cx: &Cx, id: NodeId) -> bool {
    matches!(cx.text(id), "True" | "true")
}

/// One step of `Order.where(…).order(…)`, the root first and without arguments.
struct Step<'a> {
    name: &'a str,
    args: Vec<NodeId>,
}

fn steps<'a>(cx: &Cx<'a>, id: NodeId) -> Vec<Step<'a>> {
    let mut out = Vec::new();
    let mut at = cx.bare(id);
    loop {
        match cx.kind(at) {
            Kind::Call => {
                let Some(c) = cx.called(at) else { break };
                out.push(Step { name: c.name, args: c.args });
                match c.recv {
                    Some(r) => at = cx.bare(r),
                    None => break,
                }
            }
            Kind::Member => {
                out.push(Step { name: cx.t.name(at), args: Vec::new() });
                match cx.t.child(at, Role::Object) {
                    Some(o) => at = cx.bare(o),
                    None => break,
                }
            }
            Kind::Index => match cx.t.child(at, Role::Object) {
                Some(o) => {
                    out.push(Step { name: "[]", args: Vec::new() });
                    at = cx.bare(o);
                }
                None => break,
            },
            Kind::Name => {
                out.push(Step { name: cx.t.name(at), args: Vec::new() });
                break;
            }
            Kind::This => {
                out.push(Step { name: "this", args: Vec::new() });
                break;
            }
            _ => break,
        }
    }
    out.reverse();
    out
}

fn col(name: &str) -> Side {
    Side::Col(Col { table: None, name: name.to_owned() })
}

fn test(name: &str, cmp: Cmp) -> Cond {
    Cond::Test { left: col(name), cmp, right: Side::Value(None) }
}

/// The same, with what stands on the other side: a constant is held by many rows.
fn against(cx: &Cx, name: &str, cmp: Cmp, v: NodeId) -> Cond {
    let v = cx.bare(v);
    let name_of = cx.t.name(v);
    let fixed = cx.kind(v) == Kind::Literal || cx.kind(v) == Kind::Name && name_of.len() > 2 && !name_of.chars().any(char::is_lowercase);
    let right = Side::Value(fixed.then(|| cx.text(v).to_owned()));
    Cond::Test { left: col(name), cmp, right }
}

fn made(by: &str, name: &str, cmp: Cmp) -> Cond {
    Cond::Test { left: Side::Made { by: by.into(), text: format!("{by}({name})"), of: vec![Col { table: None, name: name.into() }] }, cmp, right: Side::Value(None) }
}

/// A question to one table, built step by step.
struct Asked {
    verb: Verb,
    block: Block,
}

impl Asked {
    fn of(table: &str) -> Asked {
        Asked { verb: Verb::Select, block: Block { from: vec![From { name: table.into(), alias: table.into(), after: false }], ..Block::default() } }
    }
    fn first(&mut self) {
        self.block.limit = Some(Limit::Rows(1));
    }
    fn some(&mut self) {
        self.block.limit = self.block.limit.or(Some(Limit::Some));
    }
    fn order(&mut self, name: &str, desc: bool) {
        self.block.order.push((col(name), desc));
    }
    /// A condition written in SQL: `"created_at > ?"`.
    fn sql(&mut self, text: &str) {
        let table = self.block.from[0].name.clone();
        let whole = super::sql::read(&format!("SELECT * FROM \"{table}\" WHERE {text}")).0;
        if let Some(b) = whole.into_iter().next().and_then(|s| s.blocks.into_iter().next()) {
            self.block.cond.extend(b.cond);
            self.block.open |= b.open;
        }
    }
    fn done(self) -> Statement {
        let into = if self.verb == Verb::Select { String::new() } else { self.block.from[0].name.clone() };
        let blocks = if matches!(self.verb, Verb::Insert | Verb::Upsert) && self.block.cond.is_empty() { Vec::new() } else { vec![self.block] };
        Statement { verb: self.verb, into, sets: Vec::new(), blocks }
    }
}
