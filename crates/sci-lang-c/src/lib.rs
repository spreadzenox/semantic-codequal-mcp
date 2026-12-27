//! C and C++ for the universal tree. The text is repaired first (`repair`),
//! then one walk reads the trees of both grammars.
//!
//! Choices the contract leaves open:
//! - an include guard has no node; a `#define` is a `Let` when its value is an
//!   expression, a `Class alias` when it is a type, a `MACRO` function when it
//!   takes parameters or holds statements;
//! - `#if` that cuts a statement: one branch is read, the same way for the same
//!   condition in the whole file;
//! - `typedef` and `using A = B` are a `Class alias`; `struct` before a type is
//!   not part of its name;
//! - `TEST(a, b) { … }` is a function named `TEST(a,b)`, the macro its
//!   `Decorator`; `FOR_EACH(…) { … }` is a `Loop`, another macro with a block a
//!   `With`;
//! - `: a(1), Base(x)` opens the body: `this->a = 1`, then the call of `Base`.
mod branches;
mod declare;
mod repair;
mod tokens;
mod types;
mod walk;

use sci_uast::{ts, Adapter, Builder, Cx, Kind, Lang, Role, Tree};

pub struct C;

impl Adapter for C {
    fn grammar(&self) -> ts::Language {
        repair::grammar(false)
    }

    fn lang(&self) -> Lang {
        Lang::C
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        walk::module(cx, root);
    }

    fn read(&self, source: &str) -> Tree {
        read(self, source, false)
    }
}

pub struct Cpp;

impl Adapter for Cpp {
    fn grammar(&self) -> ts::Language {
        repair::grammar(true)
    }

    fn lang(&self) -> Lang {
        Lang::Cpp
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        walk::module(cx, root);
    }

    fn read(&self, source: &str) -> Tree {
        read(self, source, true)
    }
}

fn read(adapter: &dyn Adapter, source: &str, cpp: bool) -> Tree {
    let mut cx = Cx {
        b: Builder::new(adapter.lang(), source),
        source,
        depth: 0,
    };
    let end = source.len();
    match repair::parse(source, cpp) {
        Some(tree) => {
            adapter.module(&mut cx, tree.root_node());
            for range in repair::errors(&tree) {
                cx.b.unread(range.start.min(end), range.end.min(end));
            }
        }
        None => {
            cx.b.unread(0, end);
            cx.b.open(Kind::Unread, Role::Child, 0, end);
            cx.b.close();
        }
    }
    let mut tree = cx.b.finish();
    // The repaired text may be one byte longer, or cover half a character.
    let whole = |mut at: u32| {
        at = at.min(end as u32);
        while !source.is_char_boundary(at as usize) {
            at -= 1;
        }
        at
    };
    for node in &mut tree.nodes {
        (node.start, node.end) = (whole(node.start), whole(node.end));
    }
    for (from, to) in &mut tree.unread {
        (*from, *to) = (whole(*from), whole(*to));
    }
    tree
}
