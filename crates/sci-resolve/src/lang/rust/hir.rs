//! What one Rust file declares and does, types and paths kept as written.
//!
//! Local variables are numbered, everything else is a [`Path`] that `world`
//! looks up. No other file is needed to build it.
use crate::unit::Name;
use serde::{Deserialize, Serialize};

pub type ExprId = u32;
pub type PatId = u32;
pub const NO: u32 = u32::MAX;

/// A type as written; lifetimes are gone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Written {
    /// `_`, or something this parser does not read.
    Any,
    Never,
    Path(Box<Path>),
    Ref(bool, Box<Written>),
    Ptr(bool, Box<Written>),
    Slice(Box<Written>),
    Array(Box<Written>),
    Tuple(Vec<Written>),
    Fn(Vec<Written>, Box<Written>),
    Dyn(Vec<Path>),
    Impl(Vec<Path>),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Path {
    /// `::a::b`
    pub global: bool,
    /// `<T as Trait>::…`: the trait is the first segments of `segs`, up to `.1`.
    pub of: Option<Box<(Written, u16)>>,
    pub segs: Vec<Seg>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Seg {
    pub name: Name,
    pub args: Vec<Written>,
    /// `Item = T`; `Item: Bound` is an `Impl`.
    pub binds: Vec<(Name, Written)>,
    /// `Fn(A, B)`: `args` is one tuple.
    pub call: bool,
}

impl Path {
    pub fn name(name: &str) -> Self {
        Self {
            segs: vec![Seg {
                name: name.into(),
                ..Seg::default()
            }],
            ..Self::default()
        }
    }

    pub fn dotted(text: &str) -> Self {
        Self {
            segs: text
                .split('.')
                .map(|s| Seg {
                    name: s.into(),
                    ..Seg::default()
                })
                .collect(),
            ..Self::default()
        }
    }

    pub fn last(&self) -> &str {
        self.segs.last().map_or("", |s| &s.name)
    }

    /// The only segment, when nothing else is written.
    pub fn single(&self) -> Option<&Name> {
        match self.segs.as_slice() {
            [one] if !self.global && self.of.is_none() => Some(&one.name),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Generics {
    pub params: Vec<Generic>,
    /// `T: A + B`, wherever it is written.
    pub bounds: Vec<(Written, Vec<Path>)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Generic {
    pub name: Name,
    pub constant: bool,
    /// Without `?Sized`: no `dyn`, no `str`, no slice.
    pub sized: bool,
    pub default: Option<Written>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Func {
    pub name: Name,
    /// Index in `Unit::functions`.
    pub decl: u32,
    pub generics: Generics,
    /// The receiver included.
    pub params: Vec<Written>,
    pub method: bool,
    pub ret: Written,
    pub is_async: bool,
    pub body: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Variant {
    pub name: Name,
    /// Index in `Unit::classes`; `NO` for one without data.
    pub decl: u32,
    pub fields: Vec<(Name, Written)>,
    pub tuple: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Data {
    pub name: Name,
    pub decl: u32,
    pub generics: Generics,
    pub is_enum: bool,
    /// A struct is one variant that carries its name.
    pub variants: Vec<Variant>,
    pub derives: Vec<Path>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assoc {
    pub name: Name,
    pub bounds: Vec<Path>,
    pub value: Option<Written>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trait {
    pub decl: u32,
    pub generics: Generics,
    pub supers: Vec<Path>,
    pub types: Vec<Assoc>,
    /// Constants: name, type, body.
    pub consts: Vec<(Name, Written, u32)>,
    pub fns: Vec<Func>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Impl {
    pub decl: u32,
    pub generics: Generics,
    pub of: Option<Path>,
    pub target: Written,
    pub types: Vec<Assoc>,
    pub consts: Vec<(Name, Written, u32)>,
    pub fns: Vec<Func>,
    pub calls: Vec<Invoke>,
}

/// `m! { … }` where declarations stand: the text inside.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Invoke {
    pub path: Path,
    pub text: Name,
}

/// The text of a `macro_rules!`, its place in the file, and the functions and
/// types written in it: start, end, index in the `Unit`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rules {
    pub text: Name,
    pub at: u32,
    pub fns: Vec<(u32, u32, u32)>,
    pub classes: Vec<(u32, u32, u32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum What {
    Fn(Func),
    Data(Data),
    Trait(Trait),
    Impl(Impl),
    Alias(Generics, Written),
    /// `const` and `static`: type and body.
    Const(Written, u32),
    /// Index in `Unit::functions`.
    Macro(u32, Rules),
    /// A module with a body: index in `Rusty::mods`.
    Mod(u32),
    /// `mod x;` and its `#[path]`.
    File(Option<Name>),
    /// `include!("path")`: its items are ours.
    Include(Name),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub name: Name,
    pub public: bool,
    /// Compiled on Linux, as far as its `cfg` says.
    pub live: bool,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Use {
    pub path: Path,
    /// The name it binds; `*` for all, `_` for none, `#` for all macros.
    pub name: Name,
    pub public: bool,
    pub live: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mod {
    pub name: Name,
    /// `NO` for the file itself.
    pub parent: u32,
    /// A block that declares something: it sees what is around it.
    pub block: bool,
    pub items: Vec<Item>,
    pub uses: Vec<Use>,
    pub calls: Vec<Invoke>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lit {
    Str,
    ByteStr,
    CStr,
    Char,
    Byte,
    Bool,
    /// The suffix, if one is written.
    Int(Option<super::hir::Num>),
    Float(Option<super::hir::Num>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Num {
    I8,
    I16,
    I32,
    I64,
    I128,
    Isize,
    U8,
    U16,
    U32,
    U64,
    U128,
    Usize,
    F16,
    F32,
    F64,
    F128,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Expr {
    /// Nothing is known of its value; what is inside still runs.
    Opaque(Vec<ExprId>),
    Lit(Lit),
    Local(u32),
    Path(Path),
    /// `f(…)`: site, callee, arguments.
    Call(u32, ExprId, Vec<ExprId>),
    /// `x.f::<T>(…)`: site, receiver, name, type arguments, arguments.
    Method(u32, ExprId, Name, Vec<Written>, Vec<ExprId>),
    /// `f!(…)`: site, macro, arguments.
    Macro(u32, Path, Vec<ExprId>),
    Field(ExprId, Name),
    Index(ExprId, ExprId),
    Ref(bool, ExprId),
    Deref(ExprId),
    Not(ExprId),
    Neg(ExprId),
    Try(ExprId),
    Await(ExprId),
    /// Left, right.
    Compare(ExprId, ExprId),
    Logic(ExprId, ExprId),
    /// `a + b`: trait of the operator.
    Op(BinOp, ExprId, ExprId),
    Assign(ExprId, ExprId),
    AssignOp(BinOp, ExprId, ExprId),
    Block {
        /// Index in `Rusty::mods`, when it declares something.
        module: u32,
        stmts: Vec<Stmt>,
        tail: Option<ExprId>,
        label: Option<Name>,
    },
    Async(ExprId),
    If(ExprId, ExprId, Option<ExprId>),
    /// `if let`, `let … else`, `matches!`.
    Let(PatId, ExprId),
    Match(ExprId, Vec<Arm>),
    /// `loop`; a value may leave through `break`.
    Loop(ExprId, Option<Name>),
    While(ExprId, ExprId, Option<Name>),
    For(PatId, ExprId, ExprId, Option<Name>),
    Break(Option<Name>, Option<ExprId>),
    Return(Option<ExprId>),
    /// `continue`, `panic`-like jumps.
    Never,
    Closure {
        /// Index in `Unit::functions`.
        decl: u32,
        params: Vec<(PatId, Written)>,
        ret: Written,
        body: ExprId,
        is_async: bool,
    },
    Tuple(Vec<ExprId>),
    Array(Vec<ExprId>),
    /// `vec![…]`
    Vec(Vec<ExprId>),
    /// `[x; n]`, `vec![x; n]`
    Repeat(bool, ExprId, ExprId),
    Struct(Path, Vec<(Name, ExprId)>, Option<ExprId>),
    Range(bool, Option<ExprId>, Option<ExprId>),
    Cast(ExprId, Written),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Stmt {
    /// `let P: T = e`
    Let(PatId, Option<Written>, Option<ExprId>),
    Expr(ExprId),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Arm {
    pub pat: PatId,
    pub guard: Option<ExprId>,
    pub body: ExprId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Pat {
    Any,
    /// Local, `ref`, what follows `@`.
    Bind(u32, bool, Option<PatId>),
    Path(Path),
    /// Elements before and after `..`; the second list counts from the end.
    Tuple(Vec<PatId>, Option<Vec<PatId>>),
    TupleStruct(Path, Vec<PatId>, Option<Vec<PatId>>),
    Struct(Path, Vec<(Name, PatId)>),
    Ref(PatId),
    /// Elements; `true` for the one bound to `..`.
    Slice(Vec<(PatId, bool)>),
    Value(ExprId),
    Or(Vec<PatId>),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Body {
    /// Module it is written in.
    pub module: u32,
    pub exprs: Vec<Expr>,
    pub pats: Vec<Pat>,
    pub locals: u32,
    /// One per parameter, the receiver included.
    pub params: Vec<PatId>,
    pub root: ExprId,
}

/// `Cargo.toml`, as far as names go.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub package: Name,
    pub lib_name: Option<Name>,
    pub lib_path: Option<Name>,
    /// Entry files of binaries, tests, examples written with a `path`.
    pub roots: Vec<Name>,
    /// Name in the code -> name of the package.
    pub renamed: Vec<(Name, Name)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rusty {
    pub mods: Vec<Mod>,
    pub bodies: Vec<Body>,
    pub manifest: Option<Manifest>,
}
