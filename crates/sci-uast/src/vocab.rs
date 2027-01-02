//! The shared vocabulary. A language adapter may only speak these words.
//!
//! The children each kind expects are listed on the variant as `Role`s:
//! `?` optional, `*` repeated. `Tree::check` enforces the required ones.
use serde::{Deserialize, Serialize};

macro_rules! words {
    ($(#[$m:meta])* $name:ident { $($(#[$v:meta])* $variant:ident => $word:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
        #[repr(u8)]
        pub enum $name { $($(#[$v])* $variant),+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];
            pub fn word(self) -> &'static str {
                match self { $(Self::$variant => $word),+ }
            }
        }
    };
}

words! { Lang {
    Python => "python", TypeScript => "typescript", JavaScript => "javascript", Go => "go",
    Rust => "rust", C => "c", Cpp => "cpp", CSharp => "csharp", Ruby => "ruby", Php => "php", Java => "java", Kotlin => "kotlin", Swift => "swift",
} }

words! { Kind {
    /// Root. Child*
    Module => "module",
    /// `sym` = name (none for a lambda). Decorator* TypeParam* Param* Type? Body?
    Function => "function",
    /// `sym` = name, `op` = flavour. Decorator* TypeParam* Base* Body?
    Class => "class",
    /// `sym` = name. Key? (Swift: the word callers write) Type? Default?
    Param => "param",
    /// `sym` = module path as written, normalised to `a.b.c` or a file path. Child* (ImportName)
    Import => "import",
    /// `sym` = imported name, or `*`. Target? (Name: the local alias)
    ImportName => "import-name",

    /// Child*
    Block => "block",
    /// Declaration. Target+ TypeParam* (of an alias) Type? Value*
    Let => "let",
    /// `op` = `None` or the operator of `a op= b`; `i++` is `i += 1`. Target+ Value+
    Assign => "assign",
    /// Statement or conditional expression. Cond Then Else?
    If => "if",
    /// `op` = flavour. Init* Cond? Step* Type? Target* Iter? Body Else?
    Loop => "loop",
    /// Subject? Case*
    Switch => "switch",
    /// `DEFAULT` for the default arm. Pattern* Guard? Body
    Case => "case",
    /// Body Catch* Else? Finally?
    Try => "try",
    /// Type* Target? Guard? Body
    Catch => "catch",
    /// A scoped resource, lock or region; `op` = flavour. Item* Body
    With => "with",
    /// Value? of a With item and the name it binds. Type? Value Target?
    Item => "item",
    /// Value*
    Return => "return",
    /// `sym` = label
    Break => "break",
    /// `sym` = label
    Continue => "continue",
    /// Value*
    Throw => "throw",
    /// Value*
    Yield => "yield",
    /// Value
    YieldFrom => "yield-from",
    /// Run Value when the scope ends. Value
    Defer => "defer",
    /// Run Value concurrently. Value
    Spawn => "spawn",
    /// `sym` = label
    Goto => "goto",
    /// `sym` = name. Body?
    Label => "label",
    /// Cond Value?
    Assert => "assert",
    /// Value+
    Delete => "delete",
    /// Python `global`/`nonlocal`, PHP `global`. Child* (Name)
    ScopeDecl => "scope-decl",

    /// `sym` = identifier
    Name => "name",
    /// The receiver: `self`, `this`, `@`.
    This => "this",
    /// The parent class: `super`, `base`, `parent`.
    Super => "super",
    /// `op` = literal class, `sym` = text as written
    Literal => "literal",
    /// Interpolated string. Part*
    Template => "template",
    /// Callee Arg*; `NEW`, `MACRO`, `OPTIONAL` flags
    Call => "call",
    /// `sym` = parameter name. Value
    NamedArg => "named-arg",
    /// `sym` = member name. Object?
    Member => "member",
    /// Object Index*
    Index => "index",
    /// Lo? Hi? Step?
    Slice => "slice",
    /// Left Right
    Binary => "binary",
    /// Value
    Unary => "unary",
    /// Child*
    List => "list",
    /// Child*
    Tuple => "tuple",
    /// Child*
    Set => "set",
    /// Child* (Entry or Spread)
    Map => "map",
    /// `sym` = key when it is a plain word. Key? Value
    Entry => "entry",
    /// `Point{x: 1}`, object initialisers. Type? Child* (Entry or values)
    Composite => "composite",
    /// Comprehension or query; `op` = List/Set/Map/Generator. Value Key? Child* (Clause)
    Comp => "comp",
    /// `for t in iter if guard`. Type? Target* Iter? Guard*
    Clause => "clause",
    /// `*a`, `**a`, `...a`; `op` = `None` or Map. Value
    Spread => "spread",
    /// Type Value
    Cast => "cast",
    /// Lo? Hi?; `INCLUSIVE`
    Range => "range",
    /// `sym` = the type as written, without spaces. Child* (type arguments).
    /// As a TypeParam: `sym` = its bare name, Child* = its bounds.
    Type => "type",
    /// `sym` = name as written. Callee Arg*
    Decorator => "decorator",

    /// Understood by the grammar, not by the adapter. `sym` = grammar node kind.
    Opaque => "opaque",
    /// Not understood by the grammar.
    Unread => "unread",
} }

words! { Role {
    Child => "", Decorator => "decorator", TypeParam => "type-param", Param => "param", Type => "type", Body => "body",
    Base => "base", Default => "default", Target => "target", Value => "value", Cond => "cond",
    Then => "then", Else => "else", Init => "init", Step => "step", Iter => "iter",
    Subject => "subject", Case => "case", Pattern => "pattern", Guard => "guard",
    Catch => "catch", Finally => "finally", Item => "item", Part => "part", Callee => "callee",
    Arg => "arg", Object => "object", Index => "index", Lo => "lo", Hi => "hi", Left => "left",
    Right => "right", Key => "key",
} }

words! { Op {
    None => "",
    // arithmetic and bits
    Add => "+", Sub => "-", Mul => "*", Div => "/", IntDiv => "//", Mod => "%", Pow => "**",
    MatMul => "@", Shl => "<<", Shr => ">>", UShr => ">>>", BitAnd => "&", BitOr => "|",
    BitXor => "^", BitNot => "~", AndNot => "&^", Concat => "concat",
    // comparison
    Eq => "==", Ne => "!=", Lt => "<", Le => "<=", Gt => ">", Ge => ">=", Is => "is",
    IsNot => "is-not", In => "in", NotIn => "not-in", Cmp => "<=>", Match => "=~", NotMatch => "!~",
    /// `x instanceof T`, `x is T`, `x.(T)` in a test
    InstanceOf => "instance-of",
    // logic
    And => "and", Or => "or", Nullish => "??", Not => "not", Xor => "xor",
    // unary
    Neg => "neg", Pos => "pos", Await => "await", Ref => "ref", RefMut => "ref-mut", Deref => "deref",
    /// Rust `e?`, C# `e!`, TS `e!`
    Try => "try", NonNull => "non-null", TypeOf => "typeof", SizeOf => "sizeof", Void => "void",
    /// `<-ch`
    Receive => "receive", Send => "send", Pipe => "pipe", Comma => "comma", Defined => "defined",
    // loops
    While => "while", DoWhile => "do-while", ForEach => "for-each", ForC => "for-c",
    Infinite => "infinite",
    // containers
    ListOf => "list", SetOf => "set", MapOf => "map", Generator => "generator",
    // literals
    Int => "int", Float => "float", Str => "str", Char => "char", Bytes => "bytes", Bool => "bool",
    Null => "null", Regex => "regex", Symbol => "symbol", Undefined => "undefined",
    // classes and namespaces
    Struct => "struct", Interface => "interface", Enum => "enum", Union => "union",
    Trait => "trait", Impl => "impl", Namespace => "namespace", Alias => "alias", Record => "record",
    // regions
    Lock => "lock", Unsafe => "unsafe", Using => "using", Async => "async",
    /// Conditional compilation
    Preproc => "preproc",
} }

/// What `Node::flags` may hold.
pub mod flag {
    pub const ASYNC: u16 = 1;
    pub const GENERATOR: u16 = 1 << 1;
    pub const STATIC: u16 = 1 << 2;
    pub const METHOD: u16 = 1 << 3;
    pub const CONSTRUCTOR: u16 = 1 << 4;
    /// On a Member: the function itself, `A::b` in Java and Kotlin.
    pub const LAMBDA: u16 = 1 << 5;
    pub const ACCESSOR: u16 = 1 << 6;
    /// No body: abstract, prototype, trait or interface member.
    pub const DECLARATION: u16 = 1 << 7;
    pub const VARIADIC: u16 = 1 << 8;
    /// `f?.()`, `a?.b`, `&.`
    pub const OPTIONAL: u16 = 1 << 9;
    pub const NEW: u16 = 1 << 10;
    pub const MACRO: u16 = 1 << 11;
    /// Default arm of a switch; `export default`.
    pub const DEFAULT: u16 = 1 << 12;
    pub const INCLUSIVE: u16 = 1 << 13;
    /// Not visible outside its class or file.
    pub const PRIVATE: u16 = 1 << 14;
    /// Conditional or block used for its value; `const`/`final` on a Let.
    pub const VALUED: u16 = 1 << 15;
    /// On a Function, where `NEW` has no meaning: it can throw, by Swift's
    /// `throws` or `rethrows`.
    pub const THROW: u16 = NEW;
    /// On a Literal, where no other flag has a meaning: it is not in the
    /// source, a tool added it.
    pub const ADDED: u16 = 1;
    /// On a Param: the class holds it too, under this name.
    pub const HELD: u16 = STATIC;
}

impl Op {
    /// Does it answer yes or no about two values?
    pub fn compares(self) -> bool {
        matches!(self, Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::Is | Op::IsNot | Op::In | Op::NotIn)
    }
}

impl Lang {
    /// Languages whose functions can call each other as they are.
    pub fn family(self) -> Lang {
        match self {
            Lang::JavaScript => Lang::TypeScript,
            Lang::Cpp => Lang::C,
            Lang::Kotlin => Lang::Java,
            other => other,
        }
    }
}
