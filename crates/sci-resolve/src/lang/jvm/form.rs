//! What one Java or Kotlin file says, before any other file is known.
use crate::unit::Name;
use sci_uast::Op;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const NOWHERE: u32 = u32::MAX;

/// A type as written; whether it may be null is left out.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Type {
    /// Not written, or not understood.
    No,
    /// `a.b.C<D>`, seen from scope `.0`.
    Named(u32, Arc<[(Name, Arc<[Type]>)]>),
    /// A type parameter, under a name that no other one has.
    Var(Name),
    Array(Arc<Type>),
    /// `(A) -> B`; `true` when the first parameter is the receiver: `A.() -> B`.
    Fun(Arc<[Type]>, Arc<Type>, bool),
    /// `A & B`
    And(Arc<[Type]>),
    /// `?`, `*`
    Any,
    /// A class without a name, by its number in this file.
    Own(u32),
}

/// A value, by how it was obtained.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Ex {
    No,
    Lit(Op),
    /// `10L`, `1.5f`: the type of the language with this name.
    Plain(Name),
    /// A name that no function around declares, seen from scope `.0`.
    Name(u32, Name),
    /// The receiver at scope `.0`; `this@a`, `A.this`.
    This(u32, Option<Name>),
    /// `super`, `A.super`
    Super(u32, Option<Name>),
    Var(u32),
    Member(Arc<Ex>, Name),
    /// `A::b`, `::b`
    Ref(Arc<Ex>, Name),
    /// Result of call `.0` of this file.
    Site(u32),
    /// A value of this type; a type where a value is expected.
    Made(Type),
    Static(Type),
    /// `A.class`, `A::class`
    Class(Arc<Ex>, bool),
    Index(Arc<Ex>, Arc<[Ex]>),
    /// What a loop over it yields.
    Elem(Arc<Ex>),
    /// Component `.1` of a destructured value.
    Part(Arc<Ex>, u16),
    Either(Arc<[Ex]>),
    Binary(Op, Arc<Ex>, Arc<Ex>),
    Lambda(u32),
    /// What `by x` gives.
    Held(Arc<Ex>),
    /// What function `.0` of this file returns.
    Returns(u32),
    /// `x` where `x is T` was seen to be true.
    Narrowed(Arc<Ex>, Type),
    List(Arc<[Ex]>),
    /// `return`, `throw`: nothing comes back.
    Never,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Place {
    File,
    Class(u32),
    Function(u32),
}

/// Where names are looked up: a file, a class, a function that has a receiver
/// of its own or could be given one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scope {
    pub place: Place,
    pub up: u32,
    /// No object of the classes around: `static`, a class that is not `inner`.
    pub fixed: bool,
    /// Classes declared by the function around, in reach.
    pub near: Vec<(Name, u32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Var {
    pub ty: Type,
    pub value: Ex,
    /// Parameter `.1` of lambda `.0`: known by whoever takes the lambda.
    pub param: Option<(u32, u16)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Func {
    /// Its own scope.
    pub scope: u32,
    /// Variables of the parameters.
    pub params: Vec<u32>,
    /// `fun A.f()`
    pub receiver: Option<Type>,
    pub ret: Type,
    /// What it returns, when that is not written: `= e`, a lambda.
    pub gives: Vec<Ex>,
    /// What the place of a lambda expects: argument `.1` of call `.0`, or a type.
    pub passed: Option<(u32, u16)>,
    pub wanted: Type,
    /// `val A.x get() = …`: named, never called.
    pub property: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Class {
    pub scope: u32,
    pub bases: Vec<Type>,
    /// The other name of a type.
    pub alias: Type,
    /// The companion of a class: its members are seen as those of the class.
    pub companion: Option<u32>,
    /// `object`: its name is also a value.
    pub single: bool,
    /// Variables of the fields, in the order of `ClassDecl::fields`.
    pub fields: Vec<u32>,
    /// Fields that are the components of a record or a data class, in order.
    pub parts: Vec<u32>,
}

/// What a call is made on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Callee {
    /// `f()`, seen from a scope.
    Name(u32, Name),
    Member(Ex, Name),
    /// `new T()`, and the scope it is seen from.
    New(Type),
    /// `outer.new T()`
    Inner(Ex, Name),
    /// `this(…)`, `super(…)` in a constructor of class `.0`; `true` for `super`.
    Again(u32, bool),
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
    pub spread: bool,
    /// `f(a) { … }`: for the last parameter, whatever is before it.
    pub trailing: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub callee: Callee,
    pub types: Vec<Type>,
    pub args: Vec<Arg>,
    /// What its place asks for: argument `.1` of call `.0`, or a type.
    pub passed: Option<(u32, u16)>,
    pub wanted: Type,
    pub scope: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Import {
    /// `a.b.C` or, with `star`, `a.b`.
    pub path: Name,
    pub name: Name,
    pub star: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub package: Name,
    pub imports: Vec<Import>,
    pub scopes: Vec<Scope>,
    pub vars: Vec<Var>,
    /// Like `Unit::functions`, `Unit::classes`, `Unit::calls`.
    pub functions: Vec<Func>,
    pub classes: Vec<Class>,
    pub calls: Vec<Call>,
    /// Bounds of the type parameters.
    pub bounds: Vec<(Name, Type)>,
    /// Properties outside any class: name, variable, receiver.
    pub tops: Vec<(Name, u32, Option<Type>)>,
}
