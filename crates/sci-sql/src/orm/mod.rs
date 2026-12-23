pub mod prisma;
pub mod sqlalchemy;
pub mod typeorm;

pub use prisma::extract as extract_prisma;
pub use sqlalchemy::extract as extract_sqlalchemy;
pub use typeorm::extract as extract_typeorm;

use crate::{Schema, SqlError, Table, TableId};
use sci_ir::Span;
use std::collections::BTreeMap;
use tree_sitter::{Language, Node, Parser, Tree};

fn parse(text: &str, lang: Language) -> Result<Tree, SqlError> {
    if text.len() > 524288 {
        return Err(SqlError::Budget);
    }
    let mut parser = Parser::new();
    parser
        .set_language(&lang)
        .map_err(|_| SqlError::Unsupported)?;
    let tree = parser.parse(text, None).ok_or(SqlError::Budget)?;
    if tree.root_node().has_error() {
        return Err(SqlError::Parse("invalid ORM source".into()));
    }
    Ok(tree)
}
fn children(n: Node) -> Vec<Node> {
    n.named_children(&mut n.walk())
        .filter(|c| c.kind() != "comment")
        .collect()
}
fn find<'a>(n: Node<'a>, kind: &str) -> Vec<Node<'a>> {
    let mut out = vec![];
    let mut stack = vec![n];
    while let Some(node) = stack.pop() {
        if node.kind() == kind {
            out.push(node)
        } else {
            stack.extend(children(node).into_iter().rev())
        }
    }
    out
}
fn raw<'a>(text: &'a str, n: Node) -> &'a str {
    &text[n.byte_range()]
}
fn literal(text: &str, n: Node) -> Option<String> {
    let s = raw(text, n);
    if n.kind() != "string" || s.contains('\\') || !s.starts_with(['"', '\'']) || s.len() < 2 {
        return None;
    }
    Some(s[1..s.len() - 1].to_owned())
}
fn args(n: Node) -> Vec<Node> {
    n.child_by_field_name("arguments")
        .map(children)
        .unwrap_or_default()
}
fn call<'a>(text: &'a str, n: Node) -> &'a str {
    n.child_by_field_name("function")
        .and_then(|f| raw(text, f).rsplit('.').next())
        .unwrap_or_default()
}
fn option<'a>(text: &str, n: Node<'a>, key: &str) -> Option<Node<'a>> {
    children(n).into_iter().find_map(|p| {
        let k = p
            .child_by_field_name("key")
            .or_else(|| p.child_by_field_name("name"))?;
        if raw(text, k).trim_matches(['\'', '"']) == key {
            p.child_by_field_name("value")
        } else {
            None
        }
    })
}

#[derive(Default)]
struct Model {
    columns: BTreeMap<String, String>,
    keys: Vec<(Vec<String>, bool, bool)>,
    primary: Vec<String>,
    incomplete: bool,
}
impl Model {
    fn column(
        &mut self,
        logical: &str,
        physical: Option<String>,
        pk: bool,
        index: bool,
        unique: bool,
    ) {
        if self
            .columns
            .insert(logical.into(), physical.unwrap_or_else(|| logical.into()))
            .is_some()
        {
            self.incomplete = true
        }
        if pk {
            self.primary.push(logical.into())
        }
        if index || unique {
            self.keys.push((vec![logical.into()], unique, false))
        }
    }
    fn finish(mut self, schema: &mut Schema, id: TableId, span: &Span) {
        if let Some(t) = schema.0.get_mut(&id) {
            t.complete = false;
            return;
        }
        let mut t = Table::new(&id, !self.incomplete && !self.columns.is_empty());
        t.columns.extend(self.columns.values().cloned());
        if t.columns.len() != self.columns.len() {
            t.complete = false
        }
        if !self.primary.is_empty() {
            self.keys.push((self.primary, true, true))
        }
        for (cols, u, p) in self.keys {
            t.add(
                cols.into_iter()
                    .map(|k| self.columns.get(&k).cloned().unwrap_or(k))
                    .collect(),
                u,
                p,
                span.clone(),
            )
        }
        schema.0.insert(id, t);
    }
}
