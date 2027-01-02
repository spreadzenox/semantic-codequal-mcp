//! What one Swift file says, before any other file is known.
use crate::unit::Name;
use sci_uast::Op;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const NOWHERE: u32 = u32::MAX;

/// A type as written.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Type {
    /// Not written, or not understood.
    No,
    /// `A.B<C>`, seen from scope `.0`; `Self` is a name like the others.
    Named(u32, Arc<[(Name, Arc<[Type]>)]>),
    /// A type parameter, under a name that no other one has, and what follows it:
    /// `T`, `T.Element`.
    Var(Name, Arc<[Name]>),
    Opt(Arc<Type>),
    Tuple(Arc<[(Name, Type)]>),
    Fun(Arc<[Type]>, Arc<Type>),
    /// `A & B`
    And(Arc<[Type]>),
    /// `A.Type`
    Meta(Arc<Type>),
}

/// What the place of a value asks for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Want {
    No,
    Ty(Type),
    /// Argument `.1` of call `.0`.
    Arg(u32, u16),
    /// The same as another value.
    Like(Arc<Ex>),
    /// What function `.0` returns.
    Ret(u32),
    /// An element of a list, the key or the value of a map, part of a tuple.
    Elem(Arc<Want>),
    Key(Arc<Want>),
    Value(Arc<Want>),
    Part(Arc<Want>, u16),
}

/// A value, by how it was obtained.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Ex {
    No,
    /// `return`, `throw`: nothing comes back.
    Never,
    Lit(Op),
    /// A name that no function around declares, seen from scope `.0`.
    Name(u32, Name),
    This(u32),
    Super(u32),
    Var(u32),
    Member(Arc<Ex>, Name),
    /// `.a`
    Dot(Name, Arc<Want>),
    /// Result of call `.0` of this file.
    Site(u32),
    /// A value of this type.
    Made(Type),
    /// A type where a value is expected.
    Static(Type),
    /// `type(of: a)`, `A.self`
    Meta(Arc<Ex>),
    Index(Arc<Ex>, Arc<[Arg]>),
    /// What a loop over it yields.
    Elem(Arc<Ex>),
    /// Part `.1` of a tuple.
    Part(Arc<Ex>, u16),
    /// Value `.2` that case `.1` of an enum holds.
    Case(Arc<Ex>, Name, u16),
    Either(Arc<[Ex]>),
    Binary(Op, Arc<Ex>, Arc<Ex>),
    /// `a..<b`, `a...b`, `a...`; `true` when the end is in it.
    Range(Arc<Ex>, Arc<Ex>, bool),
    Lambda(u32),
    List(Arc<[Ex]>),
    Map(Arc<[(Ex, Ex)]>),
    Tuple(Arc<[(Name, Ex)]>),
    /// `a?.b`: there or not.
    Maybe(Arc<Ex>),
    /// `a!`, `if let b = a`: what is there.
    Some(Arc<Ex>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Place {
    File,
    Class(u32),
    /// A function that declares types.
    Function,
}

/// Where names are looked up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scope {
    pub place: Place,
    pub up: u32,
    /// Classes declared by the function around, in reach.
    pub near: Vec<(Name, u32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Var {
    pub ty: Type,
    pub value: Ex,
    /// Parameter `.1` of lambda `.0`: known by whoever takes the lambda.
    pub param: Option<(u32, u16)>,
    /// `@State var a`: the type that keeps it.
    pub kept: Type,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Func {
    /// Its scope.
    pub scope: u32,
    /// Variables of the parameters.
    pub params: Vec<u32>,
    /// What callers write before each argument; empty for nothing.
    pub keys: Vec<Name>,
    pub ret: Type,
    /// What it returns, when that is not written.
    pub gives: Vec<Ex>,
    pub want: Want,
    /// `init?`
    pub fails: bool,
}

/// `where T.Element == Int`, `T: P`: about type parameter `.name`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bound {
    pub name: Name,
    pub path: Vec<Name>,
    pub same: bool,
    pub ty: Type,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Class {
    pub scope: u32,
    pub bases: Vec<Type>,
    /// The other name of a type, the default of an associated type.
    pub alias: Type,
    /// The type that an extension adds to.
    pub of: Type,
    /// Variables of the properties, in the order of `ClassDecl::fields`.
    pub fields: Vec<u32>,
    /// Those that are of the type itself.
    pub fixed: Vec<bool>,
    /// Those that a value is built from, with their names: not `let a = 1`.
    pub parts: Vec<Name>,
    /// Names that only the `where` of an extension mentions, and those the type gives
    /// them: `T@…`, `T`.
    pub held: Vec<(Name, Name)>,
}

/// What a call is made on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Callee {
    /// `f()`, seen from a scope.
    Name(u32, Name),
    Member(Ex, Name),
    /// `.a()`
    Dot(Name),
    /// A value called: `f()()`, a local variable.
    Value(Ex),
    /// A function declared in a function.
    Local(u32),
    No,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Arg {
    pub name: Option<Name>,
    pub value: Ex,
    /// `f(a) { … }`
    pub trailing: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub callee: Callee,
    pub types: Vec<Type>,
    pub args: Vec<Arg>,
    pub want: Want,
    pub scope: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub module: Name,
    /// Modules, whole or for one of their names.
    pub imports: Vec<Name>,
    pub scopes: Vec<Scope>,
    pub vars: Vec<Var>,
    /// Like `Unit::functions`, `Unit::classes`, `Unit::calls`.
    pub functions: Vec<Func>,
    pub classes: Vec<Class>,
    pub calls: Vec<Call>,
    pub bounds: Vec<Bound>,
    /// Names that only the `where` of a function mentions, and what they are around it.
    pub held: Vec<(Name, Type)>,
    /// Properties outside any class: name, variable.
    pub tops: Vec<(Name, u32)>,
}
