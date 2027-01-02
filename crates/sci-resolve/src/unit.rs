//! What one file declares and calls, resolved as far as the file alone allows.
//!
//! A `Unit` needs no other file: it can be computed in parallel and kept until
//! its source changes. Everything that depends on the rest of the project is
//! left as an expression, [`Ex`], that `link` evaluates.
use crate::written::When;
use sci_uast::{Kind, Lang, NodeId, Op, Role, Tree, NONE};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub type Name = Arc<str>;

/// `x[a:b]` as an index; no literal index is this large.
pub const SLICE: u16 = u16::MAX;

/// A value, described by how it was obtained. Local variables are gone:
/// replaced by what was assigned to them.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Ex {
    Unknown,
    /// A name this file does not bind: same package, star import or builtin.
    Name(Name),
    /// Member `name` of class of function `.0`, or else the free name.
    Implicit(u32, Name),
    /// A literal of this class.
    Lit(Op),
    /// A literal known by its value: overloads choose on it, a key names a member.
    Exact(Op, Name),
    /// A written type made of literals.
    OneOf(Op, Arc<[Name]>),
    /// `a + b`
    Op(Op, Arc<Ex>, Arc<Ex>),
    /// The receiver inside function `.0`.
    This(u32),
    Super(u32),
    /// The same, above a class named explicitly: `super(C, self)`.
    Above(u32, Arc<Ex>),
    /// Parameter `.1` of function `.0`.
    Param(u32, u16),
    /// Function or class of this file.
    Function(u32),
    Class(u32),
    /// A module, or one of its members.
    Import(Name, Option<Name>),
    Member(Arc<Ex>, Name),
    /// Result of a call; `true` when written `new T()`.
    Call(Arc<Ex>, Arc<[Arg]>, bool),
    Index(Arc<Ex>, Option<u16>),
    /// What a loop over it yields.
    Elem(Arc<Ex>),
    /// The key or the index a loop over it yields.
    Key(Arc<Ex>),
    /// What `with` binds.
    Enter(Arc<Ex>),
    Await(Arc<Ex>),
    /// Without its `null`, or the success of a `Result`.
    Unwrap(Arc<Ex>),
    /// List, set, generator (one element type) or map (key, value).
    Seq(Op, Arc<[Ex]>),
    Tuple(Arc<[Ex]>),
    Or(Arc<[Ex]>),
    /// An instance of a written type, with its arguments.
    Inst(Arc<Ex>, Arc<[Ex]>),
    /// A type parameter.
    Var(Name),
    /// A written function type.
    Callable(Arc<[Ex]>, Arc<Ex>),
    /// Variable `.0` of this file, see [`Script::locals`].
    Local(u32),
    /// All of these at once: `A & B`.
    And(Arc<[Ex]>),
    /// `f<T>`: type arguments written at a use.
    Given(Arc<Ex>, Arc<[Ex]>),
    /// What call `.0` of this file expects as argument `.1`.
    Want(u32, u16),
    /// Computed from others.
    Rel(Rel, Arc<[Ex]>),
    /// A return type that depends on the argument for a parameter.
    Depends(Name, When, Arc<[Ex; 2]>),
    /// A name seen from inside class `.0` (`u32::MAX`: from none); `true` when
    /// it can only be a type, a constant, a namespace.
    Within(u32, Name, bool),
    /// Result of call site `.0` of this file.
    Site(u32),
    /// A tuple or an anonymous object: names may be empty.
    Record(Arc<[(Name, Ex)]>),
    /// `:name`, which may name a method.
    Symbol(Name),
}

/// Relations between types, and what a test tells about a value.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Rel {
    /// `keyof T`
    Keyof,
    /// `T[K]`, `x[k]`
    At,
    /// The type of a value.
    TypeOf,
    /// `{ [K in Keys]: T }`: variable, keys, body.
    Mapped,
    /// `A extends B ? C : D`
    Cond,
    /// `x is T`: a boolean that says so.
    Guard,
    /// `...T` in a list.
    Rest,
    /// Of `.0`, what passes (or fails) a test against `.1`.
    Only(Test, bool),
    /// `.1` seen from namespace `.0` outwards.
    Within,
    /// A constant with a type and the function it holds.
    Held,
    /// The class of a constructor type: `new () => T`.
    Builds,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Test {
    /// `x instanceof T`
    Instance,
    /// `typeof x === "t"`
    Kind,
    /// `x.f === "t"`
    Field(Name),
    /// `"f" in x`
    Has,
    /// `isT(x)`, given as argument `.0`.
    Call(u16),
}

/// What only TypeScript and JavaScript say.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Script {
    pub locals: Vec<Ex>,
    /// One per function.
    pub functions: Vec<ScriptFn>,
    /// One per class.
    pub classes: Vec<ScriptClass>,
    /// Its top-level names are seen from every file.
    pub global: bool,
    /// Classes that take their methods from object literals.
    pub mixed: Vec<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScriptFn {
    /// `this: T`
    pub this: Option<Ex>,
    /// Used for something else than being called: some callers are not seen.
    pub escapes: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScriptClass {
    /// `type A = …`
    pub alias: Option<Ex>,
    /// The function that is also this class.
    pub made_by: Option<u32>,
}

impl Ex {
    /// Is this `name`, `….name` or an imported `name`?
    pub fn ends_in(&self, name: &str) -> bool {
        matches!(self, Ex::Name(n) | Ex::Member(_, n) | Ex::Import(_, Some(n)) if **n == *name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Arg {
    pub name: Option<Name>,
    pub value: Ex,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamDecl {
    pub name: Name,
    pub ty: Option<Ex>,
    pub default: Option<Ex>,
    pub variadic: bool,
    /// `**kwargs`: takes the named arguments.
    pub keywords: bool,
    /// After a bare `*`: never filled by position.
    pub named: bool,
    /// What an extension method is called on: `this T x`.
    pub receiver: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Owner {
    /// Not a method.
    None,
    Class(u32),
    /// `T` of `impl T`, `func (T) m`, `T::m`.
    Named(Ex),
    /// A closure, and the receiver around it.
    Inside(Ex),
}

/// Flag of a function that is another name of the method its `ret` spells.
pub const ALIAS: u16 = sci_uast::flag::MACRO;

/// On a C or C++ function: a weak definition, replaced by a strong one of the
/// same name. `VALUED` is never read on a function declaration.
pub const WEAK: u16 = sci_uast::flag::VALUED;

/// How a class takes the methods of another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mix {
    Include,
    Prepend,
    /// On the class itself, not on its objects.
    Extend,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FnDecl {
    pub name: Name,
    /// `Class.method` inside the file.
    pub path: Name,
    pub node: NodeId,
    pub span: (u32, u32),
    pub flags: u16,
    pub owner: Owner,
    /// How the receiver is passed: a value, the class, or nothing.
    pub receiver: Receiver,
    pub params: Vec<ParamDecl>,
    /// Written, or deduced from the returned values.
    pub ret: Ex,
    pub annotated: bool,
    /// Lambda passed as argument `.1` of call `.0`.
    pub passed: Option<(u32, u16)>,
    pub outer: Option<u32>,
    /// Class whose body holds this function outside any method, lambdas included.
    pub within: Option<u32>,
    /// Its own type parameters.
    pub vars: Vec<Name>,
    /// Says that it replaces the method of a base class.
    pub overrides: bool,
    /// Goes before (or after) the overloads that would do as well.
    pub priority: i8,
    /// Type that the place of a lambda asks for.
    pub wanted: Option<Ex>,
    /// Called by the test runner, by name.
    pub fixture: bool,
    /// Innermost first; those that only qualify the function are left out.
    pub decorators: Vec<Ex>,
    /// One of the signatures of a function defined elsewhere.
    pub overload: bool,
    /// Not what its name gives: the setter of a property, a branch written for
    /// another platform or an old version.
    pub hidden: bool,
    /// The returned value depends on the parameters, on the receiver.
    pub from_params: bool,
    pub from_this: bool,
    /// In a branch of one build (`#if`, Rust `#[cfg]`): one of the definitions of this name.
    pub variant: bool,
}

/// In a branch of a `#if`, or under Rust `#[cfg(...)]` on it or on what holds
/// it: one of the definitions of this name, and the build chooses which stands.
pub fn variant(tree: &Tree, parents: &[NodeId], id: NodeId) -> bool {
    if tree.lang == Lang::Rust {
        let mut at = id;
        while at != NONE {
            if tree.with_role(at, Role::Decorator).any(|d| tree.name(d) == "cfg") {
                return true;
            }
            at = parents[at as usize];
        }
    }
    let mut below = id;
    let mut up = parents[below as usize];
    while up != NONE {
        let node = tree.node(up);
        if node.kind == Kind::If && node.op == Op::Preproc && (tree.child(up, Role::Then) == Some(below) || tree.child(up, Role::Else) == Some(below)) {
            return true;
        }
        below = up;
        up = parents[up as usize];
    }
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Receiver {
    None,
    Object,
    Class,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Way {
    None,
    In,
    Out,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClassDecl {
    pub name: Name,
    pub path: Name,
    pub node: NodeId,
    /// Where it is written, as a function span is.
    pub span: (u32, u32),
    pub op: Op,
    pub bases: Vec<Ex>,
    /// `metaclass=M`.
    pub meta: Option<Ex>,
    /// How many of the last bases only promise methods.
    pub promised: u16,
    pub vars: Vec<Name>,
    /// Of each type parameter: `Out` gives, `In` takes, `None` both.
    pub ways: Vec<Way>,
    /// Fields and what they hold. An alias holds the type it names as `=`.
    pub fields: Vec<(Name, Ex)>,
    /// Modules and traits mixed in, in order.
    pub mixed: Vec<(Mix, Ex)>,
    pub outer: Option<u32>,
    /// Other parts of the same class may stand elsewhere.
    pub partial: bool,
    /// Copied, never null: `struct`, `enum`.
    pub value: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CallSite {
    pub node: NodeId,
    pub span: (u32, u32),
    /// Byte of the name called: a chained call is at its name, not its receiver.
    pub at: u32,
    /// Function it is written in.
    pub caller: Option<u32>,
    pub callee: Ex,
    pub args: Arc<[Arg]>,
    pub new: bool,
}

/// Byte where the name called at `id` is written. A chained call starts at
/// its receiver, but the call is at the name it calls.
pub fn callee_at(tree: &Tree, id: NodeId) -> u32 {
    let node = tree.node(id);
    let Some(callee) = tree.child(id, Role::Callee) else { return node.start };
    let at = tree.node(callee);
    let name = tree.name(callee);
    let last = name.rsplit(['.', ':']).next().unwrap_or(name);
    match at.kind {
        Kind::Name => at.start,
        Kind::Member | Kind::Type => at.end.saturating_sub(last.len() as u32),
        _ => node.start,
    }
}

/// A type parameter, under a name that no other one has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bound {
    pub name: Name,
    /// `Ex::Unknown` when it takes any type.
    pub ex: Ex,
    /// What it is when nobody says.
    pub default: Ex,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unit {
    pub lang: Lang,
    pub path: Name,
    /// Qualified name of the module; files may share one.
    pub module: Name,
    pub library: bool,
    /// Says how a project names its modules, holds no code.
    pub manifest: bool,
    pub functions: Vec<FnDecl>,
    pub classes: Vec<ClassDecl>,
    /// Top-level names, imported ones included.
    pub exports: Vec<(Name, Ex)>,
    pub stars: Vec<Name>,
    /// Every module and package it names, as written: its libraries are chosen by them.
    pub uses: Vec<Name>,
    /// The type parameters, in order.
    pub bounds: Vec<Bound>,
    /// Calls and members, and the type the file says each must have: what the
    /// users of a library tell about it. `Ex::Unknown` has every type that is
    /// surely not an interface.
    pub facts: Vec<(Ex, Ex)>,
    /// Left out of the usual build: its names come after those of the others.
    pub spare: bool,
    /// Go: `package a_test`, in the directory of `package a`.
    pub apart: bool,
    pub calls: Vec<CallSite>,
    pub script: Option<Box<Script>>,
    /// Rust, whose types are inferred by `lang::rust`.
    pub rust: Option<Box<crate::lang::rust::hir::Rusty>>,
    /// What only C and C++ say.
    pub c: Option<Box<crate::lang::c::form::File>>,
    /// What only Swift says.
    pub swift: Option<Box<crate::lang::swift::form::File>>,
    /// What only Java and Kotlin say.
    pub jvm: Option<Box<crate::lang::jvm::form::File>>,
}

impl Unit {
    /// Is the word `word` in what this file gives the macro `name`: `wire_enum! { enum Color { … } }`?
    pub fn gives_macro(&self, name: &str, word: &str) -> bool {
        let words = |text: &str| text.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == word);
        self.rust.as_ref().is_some_and(|r| r.mods.iter().flat_map(|m| &m.calls).any(|c| c.path.last() == name && words(&c.text)))
    }

    /// The namespaces it declares something in.
    pub fn namespaces(&self) -> impl Iterator<Item = &str> {
        self.classes.iter().filter(|c| c.op == Op::Namespace).map(|c| &*c.path)
    }

    pub fn new(lang: Lang, path: &str, module: &str, library: bool) -> Self {
        Self {
            lang,
            path: path.into(),
            module: module.into(),
            library,
            manifest: false,
            functions: Vec::new(),
            classes: Vec::new(),
            exports: Vec::new(),
            stars: Vec::new(),
            uses: Vec::new(),
            bounds: Vec::new(),
            facts: Vec::new(),
            spare: false,
            apart: false,
            calls: Vec::new(),
            script: None,
            rust: None,
            c: None,
            swift: None,
            jvm: None,
        }
    }
}

impl ClassDecl {
    pub fn new(name: Name, path: Name, node: NodeId, span: (u32, u32), op: Op, outer: Option<u32>) -> Self {
        Self {
            name,
            path,
            node,
            span,
            op,
            bases: Vec::new(),
            meta: None,
            mixed: Vec::new(),
            promised: 0,
            vars: Vec::new(),
            ways: Vec::new(),
            fields: Vec::new(),
            outer,
            partial: false,
            value: false,
        }
    }
}

impl FnDecl {
    pub fn new(name: Name, path: Name, node: NodeId, span: (u32, u32), owner: Owner) -> Self {
        Self {
            name,
            path,
            node,
            span,
            flags: 0,
            owner,
            receiver: Receiver::None,
            params: Vec::new(),
            ret: Ex::Unknown,
            annotated: false,
            passed: None,
            outer: None,
            within: None,
            vars: Vec::new(),
            overrides: false,
            priority: 0,
            wanted: None,
            fixture: false,
            decorators: Vec::new(),
            overload: false,
            hidden: false,
            from_params: false,
            from_this: false,
            variant: false,
        }
    }
}

impl ParamDecl {
    pub fn new(name: Name) -> Self {
        Self {
            name,
            ty: None,
            default: None,
            variadic: false,
            keywords: false,
            named: false,
            receiver: false,
        }
    }
}
