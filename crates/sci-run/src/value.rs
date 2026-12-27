//! One value model for every language.
use sci_uast::NodeId;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use crate::library::F;
use crate::world::PathId;

/// An interned name.
pub type Name = u32;
/// Index in the heap of one run.
pub type Id = u32;

#[derive(Clone, Debug)]
pub enum V {
    Undef,
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(Rc<str>),
    Bytes(Rc<[u8]>),
    Ref(Id),
    /// A value of the invented world, decided the first time it is used.
    Sym(PathId),
    /// A function or type of the common library.
    Lib(F),
}

impl V {
    pub fn str(s: &str) -> V {
        V::Str(s.into())
    }
    pub fn is_null(&self) -> bool {
        matches!(self, V::Null | V::Undef)
    }
}

#[derive(Clone, Debug)]
pub enum Obj {
    List(Vec<V>),
    Tuple(Vec<V>),
    Set(Vec<V>),
    /// Insertion order, scanned linearly.
    // ponytail: O(n) lookup; every scan is charged to the step budget. Hash the keys if worlds grow.
    Map(Vec<(V, V)>, Option<V>),
    /// Built here: object literals, composites. `class` is what it says it is.
    Object(Option<V>, Vec<(Name, V)>),
    Closure(Closure),
    Bound(V, Name),
    /// `partial(f, a)`, `itemgetter(k)`: a library function with its first arguments.
    Partial(V, Vec<V>, Vec<(Name, V)>),
    Iter(Iter),
    Range(i128, i128, i128),
    Slice(V, V, V),
    Exc(Rc<str>, Vec<V>),
    Frac(i128, i128),
    Regex(Rc<crate::regex::Regex>),
    Match(Rc<str>, Vec<Option<(usize, usize)>>, Rc<[(String, usize)]>),
}

#[derive(Clone, Debug)]
pub struct Closure {
    pub prog: u8,
    pub node: NodeId,
    pub scope: Rc<Scope>,
    pub this: Option<V>,
}

#[derive(Clone, Debug)]
pub enum Iter {
    /// `bool`: cut by the budget, so reading past the end is a limit, not an end.
    Buf(VecDeque<V>, bool),
    Count(i128, i128),
    Repeat(V),
    Cycle(Vec<V>, usize),
    Map(V, Vec<V>),
    Filter(V, V, bool),
    Enumerate(i128, V),
    Zip(Vec<V>),
    Chain(VecDeque<V>),
    TakeWhile(V, V, bool),
    DropWhile(V, V, bool),
    Take(usize, V),
    /// Comprehension: program, node, scope, one iterator and scope per open clause.
    Comp(Box<Comp>),
}

#[derive(Clone, Debug)]
pub struct Comp {
    pub prog: u8,
    pub node: NodeId,
    pub scope: Rc<Scope>,
    pub func: NodeId,
    pub this: Option<V>,
    pub stack: Vec<V>,
    pub started: bool,
}

#[derive(Debug, Default)]
pub struct Scope {
    pub vars: RefCell<Vec<(Name, V)>>,
    pub parent: Option<Rc<Scope>>,
    /// Function scopes own the names assigned in them; block scopes do not.
    pub function: bool,
    /// `global`/`nonlocal` names: assignment goes past this scope.
    pub outer: RefCell<Vec<(Name, bool)>>,
}

impl Scope {
    pub fn new(parent: Option<Rc<Scope>>, function: bool) -> Rc<Scope> {
        Rc::new(Scope { parent, function, ..Scope::default() })
    }
    pub fn get(&self, name: Name) -> Option<V> {
        let mut scope = Some(self);
        while let Some(s) = scope {
            if let Some((_, v)) = s.vars.borrow().iter().find(|(n, _)| *n == name) {
                return Some(v.clone());
            }
            scope = s.parent.as_deref();
        }
        None
    }
    /// Replace `name` where it already lives.
    pub fn set(&self, name: Name, value: &V) -> bool {
        let mut scope = Some(self);
        while let Some(s) = scope {
            if let Some((_, v)) = s.vars.borrow_mut().iter_mut().find(|(n, _)| *n == name) {
                *v = value.clone();
                return true;
            }
            scope = s.parent.as_deref();
        }
        false
    }
    pub fn declare(&self, name: Name, value: V) {
        let mut vars = self.vars.borrow_mut();
        match vars.iter_mut().find(|(n, _)| *n == name) {
            Some((_, v)) => *v = value,
            None => vars.push((name, value)),
        }
    }
}

/// Why an evaluation did not give a value.
#[derive(Clone, Debug)]
pub enum Stop {
    Raise(Raise),
    /// The world learned the type of a value: run again from the start.
    Restart,
    Limit(&'static str),
    Unsupported(String),
    /// `return`, `break` or `continue` found inside an expression.
    Jump(Box<Flow>),
}

#[derive(Clone, Debug)]
pub struct Raise {
    pub ty: Rc<str>,
    pub value: V,
    /// The invented value had the wrong type here: outside the contract of the
    /// function rather than a behaviour of it.
    pub domain: bool,
}

#[derive(Clone, Debug)]
pub enum Flow {
    /// The value of the last expression, for blocks used as values.
    Next(V),
    Break(Name),
    Continue(Name),
    Return(V),
    /// `return` written in a Ruby block: it leaves the method around it.
    Leave(V),
}

pub type Res<T> = Result<T, Stop>;
