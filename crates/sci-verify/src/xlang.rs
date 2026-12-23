//! Cross-language IR equivalence over the common safe scalar fragment and
//! bounded single-pass sequence loops.
//!
//! Both functions are lowered to one abstract integer/boolean expression
//! language ([`Expr`], exact mathematical integers, floor division) only for
//! operations whose native semantics provably coincide with that model:
//!
//! 1. A local side-condition, established by interval analysis over the
//!    caller's input contract, makes each native operation exact (no int64
//!    wrap or panic, no loss of IEEE-754 precision, trunc == floor).
//! 2. The Docker-verified probe registry authorizes the operation family for
//!    this pair of profiles through [`LawSet::permits_pair`], with exactly the
//!    obligations the interval analysis proved.
//!
//! Only then may the solver prove `Equal`, and the proof is replayed on both
//! functions with a per-profile native evaluator. Every other operation
//! (floor vs truncating division, wrapping or panicking overflow, strings,
//! null-like values, floats, aliasing, opaque calls, exceptions) yields
//! `Different` when the native evaluators exhibit a divergence on the
//! contract domain, and `Unknown` otherwise. No Python source is ever passed to
//! the Python SMT translator here: Python sides are re-lowered only to recover
//! comparison operators, and every side is interpreted from its IR.
//!
//! Sequence functions (`list[int]`, `number[]`, `[]int`, `&[i64]` /
//! `Vec<i64>` parameters) are summarized from their single natural loop into
//! one of three shapes over a symbolic element `e`:
//!
//! * `Fold { init, term(e) }`: a left sum `init + Σ term(x)` (`FoldAdd`, and
//!   `Count` with `term = p(x) ? 1 : 0`),
//! * `List { pred(e), elem(e) }`: a fresh list of `elem(x)` for every `x`
//!   with `pred(x)`, in order (`Filter`, `Map`).
//!
//! The summarizer only accepts an exact single forward pass over an unmutated
//! input (for-each, or a fresh index from exactly `0` with a strict `< len`
//! test and a `+ 1` step on every path: `for i in range(len(xs))`,
//! `0..xs.len()`, C-style `for`, and the equivalent `while` / Go `for i <
//! len(xs)` loops), a fresh unaliased accumulator, no early exit and no
//! opaque operation. Integer folds additionally need
//! [`CrossLanguageOptions::max_seq_len`]: the accumulator interval
//! `init + n·[min(term), max(term)]` must keep every native addition exact.
//! Equal shapes are compared pointwise by the solver.
//!
//! A remainder whose only uses are `== 0` / `!= 0` is a divisibility test,
//! on which floor modulo and truncated remainder agree for every sign; any
//! other comparison or use of a remainder keeps the non-negative rule. Path
//! conditions (`if x < 0 { return .. }`, `&&` / `||` guards) narrow the
//! intervals of the paths after them.
//!
//! Verification screens a spread prefix of the native witness grid before
//! any symbolic work, decides with the in-process linear core first and runs
//! the external solver only when a proof is still possible.

mod native;
mod symbolic;

use crate::expr::{CmpOp, Expr, Type, Val};
use crate::reduce::Counterexample;
use crate::smt::Param;
use crate::solver::{FallbackSolver, RefinementBackend, SatResult, Z3Backend};
use crate::{Options, VerifyOutcome};
use native::{diverges, native_outcome_json, Native, Outcome};
use sci_ir::{
    BlockId, FlowKind, FnId, FunctionIr, InstId, Instruction, Knowledge, Language, ModuleIr,
};
use sci_ir::{OriginKind, ValueId};
use sci_norm::LawSet;
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;
use symbolic::{model, Ret};

/// `(module, function id, exact source of the module's file)`.
pub type SourceFunction<'a> = (&'a ModuleIr, FnId, &'a str);

const LIMIT_53: i128 = 1 << 53;
/// JavaScript quotients `Math.floor(a / b)` are proved only for operands
/// within 2^52, where the rounded IEEE-754 quotient never crosses an integer.
const LIMIT_52: i128 = 1 << 52;
const INT32_MAX: i128 = (1 << 31) - 1;
/// Physical sequence-length bound (virtual address space) used only for
/// loop indices and counts, which never exceed the sequence length.
const PHYSICAL_LEN: i128 = 1 << 48;
const MAX_PATHS: usize = 256;
const MAX_SAMPLES: usize = 20_000;
const MAX_PARAMS: usize = 6;
/// Longest witness vector replayed natively.
const MAX_WITNESS_LEN: usize = 64;

/// Probe profile (a `verdicts.json` profile name) for a frontend language.
/// Rust maps to `rust-debug` unless `rust_release` (overflow checks off).
pub fn probe_profile(language: Language, rust_release: bool) -> Option<&'static str> {
    Some(match language {
        Language::Python => "python",
        Language::TypeScript => "typescript",
        Language::JavaScript => "javascript",
        Language::Go => "go",
        Language::Rust if rust_release => "rust-release",
        Language::Rust => "rust-debug",
        Language::C | Language::Cpp => return None,
    })
}

/// Input contract shared by both functions of a cross-language pair.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CrossLanguageOptions {
    /// Every integer (or `number`) parameter, and every element of a
    /// sequence parameter, is an integer in `[-input_bound, input_bound]`.
    /// Without it the domain is the intersection of the declared types
    /// (int64 for Go/Rust, safe integers for a `number` paired with an
    /// integer type).
    pub input_bound: Option<u64>,
    /// Every sequence parameter holds at most `max_seq_len` elements.
    /// Without it (the default) integer folds over a sequence are never
    /// proved: an unbounded sum may leave int64 or the 2^53 safe range.
    pub max_seq_len: Option<u64>,
    /// Interpret Rust under the `rust-release` profile (wrapping overflow).
    pub rust_release: bool,
    /// Contract for unannotated parameters of dynamically typed sides
    /// (Python, JavaScript, TypeScript without annotation). When set, such a
    /// parameter receives a value of the sort its counterpart declares at
    /// the same position; when neither side annotates it, both sides must
    /// agree on the sort inferred from use (an integer sequence when the
    /// parameter is iterated, indexed or measured, an integer otherwise).
    /// The assumption is recorded in every certificate. Without it (the
    /// default) unannotated parameters are refused.
    pub dynamic_params: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Sem {
    Python,
    Go,
    RustDebug,
    RustRelease,
    Js,
}

impl Sem {
    fn of(profile: &str) -> Self {
        match profile {
            "python" => Self::Python,
            "go" => Self::Go,
            "rust-release" => Self::RustRelease,
            "rust-debug" => Self::RustDebug,
            _ => Self::Js,
        }
    }

    fn int64(self) -> bool {
        matches!(self, Self::Go | Self::RustDebug | Self::RustRelease)
    }

    fn rust(self) -> bool {
        matches!(self, Self::RustDebug | Self::RustRelease)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Bin {
    Add,
    Sub,
    Mul,
    Quot,
    Slash,
    Rem,
    BitOr,
    Cmp(CmpOp),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Un {
    Neg,
    Not,
    Truth,
}

/// A recognized library callable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Builtin {
    Abs,
    Len,
    Range,
    MathFloor,
    MathTrunc,
    MathAbs,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Kind {
    Nop,
    Copy,
    Literal,
    BoolLiteral(bool),
    Unary(Un),
    Binary(Bin),
    Branch,
    Return,
    Phi,
    /// Go zero value (`var x T`): typed by the binding that consumes it.
    Zero,
    /// Start iterating `args[0]`; `results[0]` is the iterator.
    IterStart,
    /// Rust `xs.iter()`: a borrowed view of the same sequence.
    View,
    /// Advance an iterator (per-language result layout).
    IterNext,
    /// JS `iterator.available` / Go `range.ok`.
    IterAvailable,
    /// JS `iterator.value` / Go `range.value`.
    IterValue,
    /// Go `range.key`.
    IterKey,
    /// A fresh empty list / slice / vector.
    NewList,
    /// Python comprehension insertion `[list, value, mem]`.
    Insert,
    /// Go `append(slice, value)`.
    GoAppend,
    /// Go `len(x)`.
    Len,
    /// `xs[i]`.
    Index,
    /// Rust `a..b`.
    RsRange,
    /// Attribute read `[object, name, mem]`.
    Attr,
    /// Python builtin load.
    LoadBuiltin(Builtin),
    /// JS `Math` global.
    Global,
    /// Call `[callable, args.., mem]`.
    Call,
    /// Rust method call recognized from the authenticated source.
    Method(&'static str),
    Unsupported(String),
}

fn cmp_of(token: &str) -> Option<CmpOp> {
    Some(match token {
        "<" | "lt" => CmpOp::Lt,
        "<=" | "le" => CmpOp::Le,
        ">" | "gt" => CmpOp::Gt,
        ">=" | "ge" => CmpOp::Ge,
        "==" | "===" | "eq" => CmpOp::Eq,
        "!=" | "!==" | "ne" => CmpOp::Ne,
        _ => return None,
    })
}

/// Map one instruction to the common fragment. Value operands come first;
/// an effectful operation threads one memory state (last arg, last result).
fn classify(side: &Side, inst: &Instruction) -> Kind {
    let op = inst.opcode.as_str();
    let unsupported = || Kind::Unsupported(op.to_owned());
    if op == "phi" {
        return Kind::Phi;
    }
    if op == "mem.state" {
        return Kind::Nop;
    }
    let operands = value_args(inst).len();
    let binary = |token: &str, quot: Bin| -> Kind {
        match token {
            "+" | "add" => Kind::Binary(Bin::Add),
            "-" | "sub" => Kind::Binary(Bin::Sub),
            "*" | "mul" => Kind::Binary(Bin::Mul),
            "//" | "div" => Kind::Binary(quot),
            "%" | "rem" => Kind::Binary(Bin::Rem),
            other => cmp_of(other).map_or_else(unsupported, |c| Kind::Binary(Bin::Cmp(c))),
        }
    };
    let text = side.span_text(inst).map(squeeze);
    match side.language {
        Language::Python => match op {
            "py.unbound" | "py.pass" | "py.name" | "py.continue" | "py.break" => Kind::Nop,
            "py.bind_local" | "py.load_local_checked" => Kind::Copy,
            "py.literal" => Kind::Literal,
            "py.branch" => Kind::Branch,
            "py.return" => Kind::Return,
            "py.truth" => Kind::Unary(Un::Truth),
            "py.not_operator" => Kind::Unary(Un::Not),
            "py.operator.-" if operands == 1 => Kind::Unary(Un::Neg),
            "py.inplace.+=" if operands == 2 => Kind::Binary(Bin::Add),
            "py.inplace.-=" if operands == 2 => Kind::Binary(Bin::Sub),
            "py.inplace.*=" if operands == 2 => Kind::Binary(Bin::Mul),
            "py.literal.list" if inst.args.is_empty() => Kind::NewList,
            "py.comprehension" if inst.args.is_empty() => Kind::NewList,
            "py.comprehension.insert" => Kind::Insert,
            "py.iter" => Kind::IterStart,
            "py.iter.next" => Kind::IterNext,
            "py.subscript" => Kind::Index,
            "py.getattr_opaque" => Kind::Attr,
            "py.call" | "py.call_opaque" => Kind::Call,
            "py.load_builtin" => match inst
                .results
                .first()
                .and_then(|r| side.symbol(*r))
                .map(|(op, name)| (op.as_str(), name.as_str()))
            {
                Some(("py.load_builtin", "abs")) => Kind::LoadBuiltin(Builtin::Abs),
                Some(("py.load_builtin", "len")) => Kind::LoadBuiltin(Builtin::Len),
                Some(("py.load_builtin", "range")) => Kind::LoadBuiltin(Builtin::Range),
                _ => unsupported(),
            },
            _ => match op.strip_prefix("py.operator.") {
                Some(token) if operands == 2 => binary(token, Bin::Quot),
                _ => unsupported(),
            },
        },
        Language::Go => match op {
            "go.mem" | "go.defer.empty" | "go.unbound" | "go.continue" | "go.break" => Kind::Nop,
            "go.zero" => Kind::Zero,
            "go.bind" => Kind::Copy,
            "go.literal" => Kind::Literal,
            "go.branch" => Kind::Branch,
            "go.return" => Kind::Return,
            "go.truth" => Kind::Unary(Un::Truth),
            "go.unary.-" => Kind::Unary(Un::Neg),
            "go.unary.!" => Kind::Unary(Un::Not),
            "go.range.slice" => Kind::IterStart,
            "go.range.next" => Kind::IterNext,
            "go.range.ok" => Kind::IterAvailable,
            "go.range.value" => Kind::IterValue,
            "go.range.key" => Kind::IterKey,
            "go.builtin.len" => Kind::Len,
            // `int64(e)` / `int(e)` on an integer operand is the identity on
            // the 64-bit `go` profile (Go rejects non-integer constants and
            // mismatched operand types at compile time).
            "go.builtin.int64" | "go.builtin.int" if operands == 1 && scalar_effects(inst) => {
                Kind::Copy
            }
            "go.builtin.append" if inst.args.len() == 2 => Kind::GoAppend,
            "go.index.get" => Kind::Index,
            "go.composite"
                if inst.args.is_empty()
                    && matches!(text.as_deref(), Some("[]int{}" | "[]int64{}")) =>
            {
                Kind::NewList
            }
            "go.builtin.make"
                if inst.args.len() == 1
                    && matches!(text.as_deref(), Some("make([]int,0)" | "make([]int64,0)")) =>
            {
                Kind::NewList
            }
            // Go `/` on integers truncates: the `quot` probe family.
            "go.binary./" if operands == 2 => Kind::Binary(Bin::Quot),
            _ => match op.strip_prefix("go.binary.") {
                Some(token) if operands == 2 && token != "//" => binary(token, Bin::Quot),
                _ => unsupported(),
            },
        },
        Language::TypeScript | Language::JavaScript => match op {
            "js.unbound" | "js.this" | "js.this.lexical" | "js.continue" | "js.break" => Kind::Nop,
            "js.bind.local" => Kind::Copy,
            "js.literal" => Kind::Literal,
            "js.branch" => Kind::Branch,
            "js.return" => Kind::Return,
            "js.truth" => Kind::Unary(Un::Truth),
            "js.unary.-" => Kind::Unary(Un::Neg),
            "js.unary.!" => Kind::Unary(Un::Not),
            // JavaScript `/` is IEEE-754 division: the `slash` family.
            "js.binary./" if operands == 2 => Kind::Binary(Bin::Slash),
            "js.binary.|" if operands == 2 => Kind::Binary(Bin::BitOr),
            "js.for.of" if side.js_iteration_safe => Kind::IterStart,
            "js.iterator.next" => Kind::IterNext,
            "js.iterator.available" => Kind::IterAvailable,
            "js.iterator.value" => Kind::IterValue,
            "js.array" if inst.args.is_empty() && side.js_iteration_safe => Kind::NewList,
            "js.getattr" => Kind::Attr,
            "js.subscript" => Kind::Index,
            "js.load.global" if text.as_deref() == Some("Math") && side.math_safe => Kind::Global,
            "js.call_opaque" => Kind::Call,
            _ => match op.strip_prefix("js.binary.") {
                Some(token) if operands == 2 && token != "//" && token != "div" => {
                    binary(token, Bin::Slash)
                }
                _ => unsupported(),
            },
        },
        Language::Rust => match op {
            "rs.unit" | "rs.continue" | "rs.break" | "rs.drop" => Kind::Nop,
            "rs.literal" => Kind::Literal,
            "rs.bool.true" => Kind::BoolLiteral(true),
            "rs.bool.false" => Kind::BoolLiteral(false),
            "rs.branch" => Kind::Branch,
            "rs.return" => Kind::Return,
            "rs.truth" => Kind::Unary(Un::Truth),
            "rs.neg" => Kind::Unary(Un::Neg),
            "rs.not" => Kind::Unary(Un::Not),
            "rs.pattern.bind" | "rs.move" | "rs.borrow" | "rs.deref" => Kind::Copy,
            "rs.iter.into_iter" | "rs.range.into_iter" => Kind::IterStart,
            "rs.iter.iter" => Kind::View,
            "rs.iter.next" => Kind::IterNext,
            "rs.index" => Kind::Index,
            "rs.range" if inst.args.len() == 2 => Kind::RsRange,
            "rs.macro.std" if side.rust_std_safe && text.as_deref() == Some("vec![]") => {
                Kind::NewList
            }
            "rs.call"
                if side.rust_std_safe
                    && inst.args.len() == 1
                    && matches!(text.as_deref(), Some("Vec::new()" | "Vec::<i64>::new()")) =>
            {
                Kind::NewList
            }
            "rs.call.method" if side.rust_std_safe => match text.as_deref().and_then(method_name) {
                Some("push") if inst.args.len() == 3 && inst.results.len() == 3 => {
                    Kind::Method("push")
                }
                Some("len") if inst.args.len() == 2 => Kind::Method("len"),
                Some("abs") if inst.args.len() == 2 => Kind::Method("abs"),
                _ => unsupported(),
            },
            _ => match op.strip_prefix("rs.binop.") {
                Some(token) if operands == 2 && !matches!(token, "//" | "%" | "/") => {
                    binary(token, Bin::Quot)
                }
                _ => unsupported(),
            },
        },
        Language::C | Language::Cpp => unsupported(),
    }
}

/// Source text without whitespace.
fn squeeze(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Name of the outermost method of a squeezed call `recv.name(args)`.
fn method_name(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.last() != Some(&b')') {
        return None;
    }
    let mut depth = 0usize;
    let mut open = None;
    for (index, byte) in bytes.iter().enumerate().rev() {
        match byte {
            b')' => depth += 1,
            b'(' => {
                depth -= 1;
                if depth == 0 {
                    open = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let before = &text[..open?];
    let start = before
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .map_or(0, |i| i + 1);
    let name = &before[start..];
    (start > 0 && before.as_bytes()[start - 1] == b'.' && !name.is_empty()).then_some(name)
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

/// Every `Math` identifier is a plain `Math.<name>` read: never declared,
/// shadowed, reassigned or patched in this file.
fn math_is_pristine(source: &str) -> bool {
    let bytes = source.as_bytes();
    let mut from = 0;
    while let Some(found) = source[from..].find("Math") {
        let at = from + found;
        from = at + 4;
        if at > 0 && (is_ident_byte(bytes[at - 1]) || bytes[at - 1] == b'.') {
            continue;
        }
        if bytes.get(at + 4).copied().is_some_and(is_ident_byte) {
            continue;
        }
        let mut cursor = at + 4;
        while bytes.get(cursor).is_some_and(|b| b.is_ascii_whitespace()) {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'.') {
            return false;
        }
        cursor += 1;
        while bytes.get(cursor).is_some_and(|b| b.is_ascii_whitespace()) {
            cursor += 1;
        }
        while bytes.get(cursor).copied().is_some_and(is_ident_byte) {
            cursor += 1;
        }
        while bytes.get(cursor).is_some_and(|b| b.is_ascii_whitespace()) {
            cursor += 1;
        }
        if bytes.get(cursor) == Some(&b'=') && bytes.get(cursor + 1) != Some(&b'=') {
            return false;
        }
    }
    true
}

/// No user code can redirect native array iteration or `push`.
fn js_iteration_is_pristine(source: &str) -> bool {
    [
        "prototype",
        "__proto__",
        "Symbol",
        "defineProperty",
        "setPrototypeOf",
        "Proxy",
    ]
    .iter()
    .all(|word| !source.contains(word))
}

/// `Vec`, `vec!` and the inherent `push` / `len` / `abs` methods are std's:
/// no user type, alias, trait or impl can shadow them in this file.
fn rust_std_is_pristine(source: &str) -> bool {
    let squeezed = squeeze(source);
    ![
        "traitVec",
        "structVec",
        "enumVec",
        "typeVec",
        "unionVec",
        "modVec",
        "asVec",
    ]
    .iter()
    .any(|word| squeezed.contains(word))
        && !source.contains("macro_rules")
        && !source
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|word| matches!(word, "trait" | "impl" | "Deref"))
        && source
            .lines()
            .filter(|line| line.trim_start().starts_with("use "))
            .all(|line| !line.contains("Vec") && !line.contains("vec"))
}

/// No allocation, and at most the conservative "may dispatch" update of the
/// threaded memory state (`state -> state'`), which a native int/bool
/// operand under the contract never performs.
fn scalar_effects(inst: &Instruction) -> bool {
    inst.allocation.is_none()
        && inst.mutations.iter().all(|m| {
            inst.results.len() == 2
                && m.guard.is_none()
                && m.before == m.target
                && inst.args.last() == Some(&m.target)
                && inst.results.get(1) == Some(&m.after)
        })
}

fn value_args(inst: &Instruction) -> &[ValueId] {
    if inst.results.len() == 2 && !inst.args.is_empty() {
        &inst.args[..inst.args.len() - 1]
    } else {
        &inst.args
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Sort {
    Int,
    Bool,
    /// A finite sequence of integers.
    Seq,
}

/// One side, interpreted from its (validated) IR.
struct Side {
    language: Language,
    profile: &'static str,
    sem: Sem,
    function: FunctionIr,
    sorts: Vec<Sort>,
    /// `true` when the declared parameter (or element) type is IEEE-754
    /// `number`.
    numbers: Vec<bool>,
    /// `true` for an unannotated parameter whose sort comes from the
    /// `dynamic_params` contract.
    dynamic: Vec<bool>,
    source: String,
    /// Literal-carrying expression of a value: `(op, literal)`.
    symbols: BTreeMap<ValueId, (String, String)>,
    /// Single declared type atom of a value.
    declared: BTreeMap<ValueId, String>,
    math_safe: bool,
    js_iteration_safe: bool,
    rust_std_safe: bool,
    /// [`classify`] of every instruction, computed once per side: native
    /// replay steps through the same instructions on every witness point.
    kinds: std::collections::HashMap<InstId, Kind>,
}

impl Side {
    fn kind(&self, inst: &Instruction) -> Kind {
        match self.kinds.get(&inst.id) {
            Some(kind) => kind.clone(),
            None => classify(self, inst),
        }
    }

    fn span_text(&self, inst: &Instruction) -> Option<&str> {
        if inst.span.file != 0 {
            return None;
        }
        self.source
            .get(inst.span.start as usize..inst.span.end as usize)
    }

    fn symbol(&self, value: ValueId) -> Option<&(String, String)> {
        self.symbols.get(&value)
    }
}

fn param_sort(language: Language, f: &FunctionIr, param: ValueId) -> Option<(Sort, bool)> {
    let value = f.values.iter().find(|v| v.id == param)?;
    let types = value.declared_types.as_ref()?;
    let [atom] = types.atoms.as_slice() else {
        return None;
    };
    if types.open {
        return None;
    }
    let atom = squeeze(atom);
    Some(match (language, atom.as_str()) {
        (Language::Python, "int") => (Sort::Int, false),
        (Language::Python, "bool") => (Sort::Bool, false),
        (Language::Python, "list[int]" | "List[int]") => (Sort::Seq, false),
        (Language::Go, "int" | "int64") => (Sort::Int, false),
        (Language::Go, "bool") => (Sort::Bool, false),
        (Language::Go, "[]int" | "[]int64") => (Sort::Seq, false),
        (Language::Rust, "i64" | "isize") => (Sort::Int, false),
        (Language::Rust, "bool") => (Sort::Bool, false),
        (
            Language::Rust,
            "&[i64]" | "Vec<i64>" | "std::Vec<i64>" | "&Vec<i64>" | "&std::Vec<i64>",
        ) => (Sort::Seq, false),
        (Language::TypeScript | Language::JavaScript, "number") => (Sort::Int, true),
        (Language::TypeScript | Language::JavaScript, "boolean") => (Sort::Bool, false),
        (
            Language::TypeScript | Language::JavaScript,
            "number[]" | "Array<number>" | "readonlynumber[]" | "ReadonlyArray<number>",
        ) => (Sort::Seq, true),
        _ => return None,
    })
}

/// Sort of an unannotated parameter from its use: an integer sequence when
/// it (or a plain copy of it) is iterated, indexed or measured, otherwise an
/// integer.
fn inferred_sort(side: &Side, index: usize) -> Sort {
    let Some(param) = side.function.params.get(index) else {
        return Sort::Int;
    };
    let insts: Vec<&Instruction> = side.function.blocks.iter().flat_map(|b| &b.insts).collect();
    let mut aliases = BTreeSet::from([*param]);
    loop {
        let before = aliases.len();
        for inst in &insts {
            if matches!(classify(side, inst), Kind::Copy | Kind::Phi)
                && inst
                    .args
                    .iter()
                    .chain(inst.phi_inputs.iter().map(|p| &p.value))
                    .any(|a| aliases.contains(a))
            {
                if let Some(result) = inst.results.first() {
                    aliases.insert(*result);
                }
            }
        }
        if aliases.len() == before {
            break;
        }
    }
    // Callables bound to the `len` builtin (Python).
    let len_callables: BTreeSet<ValueId> = insts
        .iter()
        .filter(|inst| matches!(classify(side, inst), Kind::LoadBuiltin(Builtin::Len)))
        .filter_map(|inst| inst.results.first().copied())
        .collect();
    let as_sequence = insts.iter().any(|inst| {
        let first = inst.args.first().is_some_and(|a| aliases.contains(a));
        match classify(side, inst) {
            Kind::IterStart | Kind::View | Kind::Index | Kind::Len => first,
            Kind::Method("len") => first,
            Kind::Attr => {
                first
                    && side
                        .span_text(inst)
                        .is_some_and(|t| squeeze(t).ends_with(".length"))
            }
            Kind::Call => {
                inst.args.first().is_some_and(|c| len_callables.contains(c))
                    && inst.args.get(1).is_some_and(|a| aliases.contains(a))
            }
            _ => false,
        }
    });
    if as_sequence {
        Sort::Seq
    } else {
        Sort::Int
    }
}

/// Give every `dynamic_params` parameter its contract sort: the sort the
/// counterpart declares, or the sort both sides infer from use.
fn resolve_dynamic(left: &mut Side, right: &mut Side) -> Result<(), String> {
    if left.sorts.len() != right.sorts.len() {
        return Ok(());
    }
    for index in 0..left.sorts.len() {
        let sort = match (left.dynamic[index], right.dynamic[index]) {
            (false, false) => continue,
            (true, false) => right.sorts[index],
            (false, true) => left.sorts[index],
            (true, true) => {
                let (a, b) = (inferred_sort(left, index), inferred_sort(right, index));
                if a != b {
                    return Err("unannotated parameters are used with different sorts".into());
                }
                a
            }
        };
        for side in [&mut *left, &mut *right] {
            if side.dynamic[index] {
                side.sorts[index] = sort;
            }
        }
    }
    Ok(())
}

fn load(input: SourceFunction<'_>, contract: &CrossLanguageOptions) -> Result<Side, String> {
    let rust_release = contract.rust_release;
    let (module, id, source) = input;
    let profile = probe_profile(module.language, rust_release)
        .ok_or_else(|| "language has no behavioral probe profile".to_owned())?;
    module
        .validate()
        .map_err(|_| "invalid IR module".to_owned())?;
    let digest = blake3::hash(source.as_bytes()).to_hex().to_string();
    if module.files.len() != 1 || module.files[0].digest != digest {
        return Err("source does not match the module".into());
    }
    let owned;
    let module = if module.language == Language::Python {
        // Recover comparison operators from the authenticated source.
        owned = crate::sequence::prepare(source, &module.files[0].path, Some(module))
            .ok_or_else(|| "invalid Python module or source mismatch".to_owned())?;
        &owned
    } else {
        module
    };
    let function = module
        .functions
        .iter()
        .find(|f| f.id == id && id != 0)
        .ok_or_else(|| "unsupported entry".to_owned())?
        .clone();
    if !function.assumptions.is_empty() {
        return Err("open assumptions".into());
    }
    // Only std may be referenced (Rust `Vec`), and only by calls that the
    // interpreters recognize from the authenticated source; any other call
    // into it is an unsupported operation.
    let std_only = module.language == Language::Rust
        && function
            .external_deps
            .iter()
            .all(|dep| dep.key == "std" && dep.digest.is_none());
    if !function.external_deps.is_empty() && !std_only {
        return Err("external dependencies".into());
    }
    if function.unknowns.iter().any(|u| match u.kind {
        OriginKind::Widening | OriginKind::Join | OriginKind::DynamicCall => false,
        // Attribute reads and std calls are interpreted only when recognized.
        OriginKind::DynamicAttribute => u.inst.is_none(),
        OriginKind::ExternalModule => !std_only || u.inst.is_none(),
        _ => true,
    }) {
        return Err("partial parse, reflection or dynamic attribute".into());
    }
    let mut sorts = Vec::new();
    let mut numbers = Vec::new();
    let mut dynamic = Vec::new();
    for param in &function.params {
        let unannotated = contract.dynamic_params
            && matches!(
                module.language,
                Language::Python | Language::JavaScript | Language::TypeScript
            )
            && function
                .values
                .iter()
                .find(|v| v.id == *param)
                .is_some_and(|v| v.declared_types.is_none());
        let (sort, number) = match param_sort(module.language, &function, *param) {
            Some(found) => found,
            // Resolved by `resolve_dynamic` once both sides are loaded.
            None if unannotated => (
                Sort::Int,
                matches!(module.language, Language::JavaScript | Language::TypeScript),
            ),
            None => {
                return Err("parameter type outside the common int/bool/sequence fragment".into())
            }
        };
        sorts.push(sort);
        numbers.push(number);
        dynamic.push(unannotated && param_sort(module.language, &function, *param).is_none());
    }
    let expressions: BTreeMap<_, _> = function.expressions.iter().map(|e| (e.id, e)).collect();
    let symbols = function
        .values
        .iter()
        .filter_map(|value| {
            let Knowledge::Exact(id) = value.expr else {
                return None;
            };
            let expr = expressions.get(&id)?;
            Some((value.id, (expr.op.clone(), expr.literal.clone()?)))
        })
        .collect();
    let declared = function
        .values
        .iter()
        .filter_map(|value| {
            let types = value.declared_types.as_ref()?;
            match types.atoms.as_slice() {
                [atom] if !types.open => Some((value.id, squeeze(atom))),
                _ => None,
            }
        })
        .collect();
    let is_js = matches!(module.language, Language::TypeScript | Language::JavaScript);
    let mut side = Side {
        language: module.language,
        profile,
        sem: Sem::of(profile),
        function,
        sorts,
        numbers,
        dynamic,
        source: source.to_owned(),
        symbols,
        declared,
        math_safe: is_js && math_is_pristine(source),
        js_iteration_safe: is_js && js_iteration_is_pristine(source),
        rust_std_safe: module.language == Language::Rust && rust_std_is_pristine(source),
        kinds: std::collections::HashMap::new(),
    };
    let kinds = side
        .function
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .map(|inst| (inst.id, classify(&side, inst)))
        .collect();
    side.kinds = kinds;
    Ok(side)
}

// ---------------------------------------------------------------------------
// Control flow shared by the symbolic and the native interpreters.

enum Next {
    Branch {
        cond: ValueId,
        yes: (u32, BlockId),
        no: (u32, BlockId),
    },
    Goto(u32, BlockId),
    Return(ValueId),
}

struct Cfg<'a> {
    side: &'a Side,
    blocks: BTreeMap<BlockId, &'a sci_ir::Block>,
    literals: BTreeMap<ValueId, String>,
    /// Targets of back edges (natural loop headers).
    headers: BTreeSet<BlockId>,
}

impl<'a> Cfg<'a> {
    fn new(side: &'a Side) -> Self {
        let f = &side.function;
        let literals = side
            .symbols
            .iter()
            .filter(|(_, (op, _))| op == "literal")
            .map(|(value, (_, text))| (*value, text.clone()))
            .collect();
        let mut cfg = Self {
            side,
            blocks: f.blocks.iter().map(|b| (b.id, b)).collect(),
            literals,
            headers: BTreeSet::new(),
        };
        cfg.headers = cfg.back_edge_targets();
        cfg
    }

    fn successors(&self, block: BlockId) -> Vec<BlockId> {
        self.side
            .function
            .cfg
            .iter()
            .filter(|e| {
                e.from == block
                    && matches!(e.kind, FlowKind::Normal | FlowKind::True | FlowKind::False)
            })
            .filter_map(|e| e.to)
            .collect()
    }

    fn back_edge_targets(&self) -> BTreeSet<BlockId> {
        // Iterative DFS: an edge into a block on the stack closes a loop.
        let mut headers = BTreeSet::new();
        let mut state: BTreeMap<BlockId, u8> = BTreeMap::new();
        let mut stack = vec![(self.side.function.entry, 0usize)];
        state.insert(self.side.function.entry, 1);
        while let Some((block, index)) = stack.pop() {
            let next = self.successors(block);
            if let Some(to) = next.get(index).copied() {
                stack.push((block, index + 1));
                match state.get(&to) {
                    Some(1) => {
                        headers.insert(to);
                    }
                    Some(_) => {}
                    None => {
                        state.insert(to, 1);
                        stack.push((to, 0));
                    }
                }
            } else {
                state.insert(block, 2);
            }
        }
        headers
    }

    /// Successor of `block` after its instructions ran.
    fn next(&self, block: BlockId) -> Result<Next, String> {
        let insts = &self.blocks.get(&block).ok_or("missing block")?.insts;
        let edges: Vec<_> = self
            .side
            .function
            .cfg
            .iter()
            .filter(|e| e.from == block)
            .collect();
        if let Some(last) = insts.last() {
            match self.side.kind(last) {
                Kind::Return => {
                    let [value] = last.args.as_slice() else {
                        return Err("return without exactly one value".into());
                    };
                    return Ok(Next::Return(*value));
                }
                Kind::Branch => {
                    let [cond] = last.args.as_slice() else {
                        return Err("malformed branch".into());
                    };
                    let pick = |kind| {
                        let mut found = edges.iter().filter(|e| e.kind == kind);
                        match (found.next(), found.next()) {
                            (Some(e), None) => e.to.map(|to| (e.id, to)),
                            _ => None,
                        }
                    };
                    let (Some(yes), Some(no)) = (pick(FlowKind::True), pick(FlowKind::False))
                    else {
                        return Err("malformed branch edges".into());
                    };
                    if edges.iter().any(|e| {
                        !matches!(
                            e.kind,
                            FlowKind::True | FlowKind::False | FlowKind::Exception
                        )
                    }) {
                        return Err("unexpected control transfer".into());
                    }
                    return Ok(Next::Branch {
                        cond: *cond,
                        yes,
                        no,
                    });
                }
                _ => {}
            }
        }
        let mut normal = edges.iter().filter(|e| e.kind == FlowKind::Normal);
        match (normal.next(), normal.next()) {
            (Some(edge), None)
                if edges
                    .iter()
                    .all(|e| matches!(e.kind, FlowKind::Normal | FlowKind::Exception)) =>
            {
                Ok(Next::Goto(edge.id, edge.to.ok_or("dangling edge")?))
            }
            _ => Err("unsupported control transfer".into()),
        }
    }
}

// ---------------------------------------------------------------------------
// Exactness side-conditions and law demands.

type Interval = Option<(i128, i128)>;

#[derive(Clone, Debug)]
struct Sym {
    expr: Expr,
    sort: Sort,
    range: Interval,
}

/// One probe-family authorization a proof depends on: a cross-profile
/// family (`permits_pair`) or, when `local`, a cell of this side's own
/// profile only (`<profile>/<family>`).
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Demand {
    family: &'static str,
    proved: BTreeSet<String>,
    local: Option<&'static str>,
}

impl Demand {
    fn pair(family: &'static str, proved: BTreeSet<String>) -> Self {
        Self {
            family,
            proved,
            local: None,
        }
    }
}

fn within(range: Interval, lo: i128, hi: i128) -> bool {
    range.is_some_and(|(a, b)| lo <= a && b <= hi)
}

fn interval(op: Bin, a: Interval, b: Interval) -> Interval {
    let ((a0, a1), (b0, b1)) = (a?, b?);
    match op {
        Bin::Add => Some((a0.checked_add(b0)?, a1.checked_add(b1)?)),
        Bin::Sub => Some((a0.checked_sub(b1)?, a1.checked_sub(b0)?)),
        Bin::Mul => {
            let mut all = [
                a0.checked_mul(b0)?,
                a0.checked_mul(b1)?,
                a1.checked_mul(b0)?,
                a1.checked_mul(b1)?,
            ];
            all.sort_unstable();
            Some((all[0], all[3]))
        }
        // Only used with non-negative dividends and positive divisors.
        Bin::Quot if a0 >= 0 && b0 > 0 => Some((a0 / b1, a1 / b0)),
        Bin::Rem if a0 >= 0 && b0 > 0 => Some((0, a1.min(b1 - 1))),
        _ => None,
    }
}

fn union(a: Interval, b: Interval) -> Interval {
    let ((a0, a1), (b0, b1)) = (a?, b?);
    Some((a0.min(b0), a1.max(b1)))
}

fn negate(range: Interval) -> Interval {
    let (lo, hi) = range?;
    Some((hi.checked_neg()?, lo.checked_neg()?))
}

const I64: (i128, i128) = (i64::MIN as i128, i64::MAX as i128);

/// Obligations established for one operation instance.
fn obligations(op: Bin, a: Interval, b: Interval, r: Interval) -> BTreeSet<String> {
    let mut proved = BTreeSet::new();
    // A comparison yields a boolean: only its operands are numeric.
    let numeric: &[Interval] = if matches!(op, Bin::Cmp(_)) {
        &[a, b]
    } else {
        &[a, b, r]
    };
    if numeric.iter().all(|x| within(*x, -LIMIT_53, LIMIT_53)) {
        proved.insert("abs-le-2^53".to_owned());
    }
    if numeric.iter().all(|x| within(*x, I64.0, I64.1)) {
        proved.insert("no-overflow".to_owned());
    }
    if a.is_some_and(|(lo, _)| lo >= 0) && b.is_some_and(|(lo, _)| lo >= 0) {
        proved.insert("non-negative-operands".to_owned());
    }
    if b.is_some_and(|(lo, hi)| lo > 0 || hi < 0) {
        proved.insert("nonzero-divisor".to_owned());
    }
    if matches!(op, Bin::Cmp(_)) {
        proved.insert("explicit-numeric-comparator".to_owned());
    }
    proved
}

fn native_range(sem: Sem, x: Interval) -> bool {
    match sem {
        Sem::Python => true,
        Sem::Js => within(x, -LIMIT_53, LIMIT_53),
        _ => within(x, I64.0, I64.1),
    }
}

/// Does the native operation coincide with the exact model on these ranges?
fn exact(sem: Sem, op: Bin, a: Interval, b: Interval, r: Interval) -> bool {
    match op {
        Bin::Add | Bin::Sub | Bin::Mul => {
            native_range(sem, a) && native_range(sem, b) && native_range(sem, r)
        }
        Bin::Quot | Bin::Rem => {
            let positive = b.is_some_and(|(lo, _)| lo > 0);
            let divisor_ok = b.is_some_and(|(lo, hi)| lo > 0 || hi < 0);
            match sem {
                Sem::Python => divisor_ok,
                // JavaScript has no integer quotient operator: only
                // `Math.floor` / `Math.trunc` / `| 0` of a slash, checked by
                // `js_quotient_exact`.
                Sem::Js if op == Bin::Quot => false,
                _ => {
                    positive
                        && a.is_some_and(|(lo, _)| lo >= 0)
                        && native_range(sem, a)
                        && native_range(sem, b)
                }
            }
        }
        Bin::Slash | Bin::BitOr => false,
        Bin::Cmp(_) => native_range(sem, a) && native_range(sem, b),
    }
}

/// `Math.floor(a / b)`, `Math.trunc(a / b)` and `(a / b) | 0` coincide with
/// the exact quotient for `0 <= a <= 2^52` and `1 <= b <= 2^52` (the rounded
/// IEEE-754 quotient never reaches the next integer); `| 0` additionally
/// needs the quotient to be a non-negative int32.
fn js_quotient_exact(a: Interval, b: Interval, int32: bool) -> bool {
    within(a, 0, LIMIT_52)
        && within(b, 1, LIMIT_52)
        && (!int32 || within(interval(Bin::Quot, a, b), 0, INT32_MAX))
}

fn families(op: Bin) -> &'static [&'static str] {
    match op {
        Bin::Add => &["entiers/op/add"],
        Bin::Sub => &["entiers/op/add", "entiers/op/neg"],
        Bin::Mul => &["entiers/op/mul"],
        Bin::Quot => &["division/op/quot"],
        Bin::Slash => &["division/op/slash"],
        Bin::Rem => &["division/op/rem"],
        Bin::BitOr => &["entiers/op/add32"],
        Bin::Cmp(CmpOp::Eq | CmpOp::Ne) => &["egalite/op/big_eq"],
        Bin::Cmp(_) => &["tri/op/sort_ints", "egalite/op/big_eq"],
    }
}

fn sem_name(sem: Sem) -> &'static str {
    match sem {
        Sem::Python => "python",
        Sem::Go => "go",
        Sem::RustDebug => "rust-debug",
        Sem::RustRelease => "rust-release",
        Sem::Js => "javascript",
    }
}

fn parse_int(text: &str, sem: Sem) -> Option<i128> {
    let mut text = text.replace('_', "");
    if sem.int64() {
        for suffix in ["i64", "isize", "usize"] {
            if let Some(stripped) = text.strip_suffix(suffix) {
                text = stripped.to_owned();
            }
        }
    }
    let (radix, digits) = match text.as_bytes() {
        [b'0', b'x' | b'X', ..] => (16, &text[2..]),
        [b'0', b'o' | b'O', ..] => (8, &text[2..]),
        [b'0', b'b' | b'B', ..] => (2, &text[2..]),
        _ => (10, text.as_str()),
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    // A leading zero is an octal literal in sloppy JavaScript.
    if radix == 10 && sem == Sem::Js && digits.len() > 1 && digits.starts_with('0') {
        return None;
    }
    let value = i128::from_str_radix(digits, radix).ok()?;
    match sem {
        Sem::Python => Some(value),
        Sem::Js => (value <= LIMIT_53).then_some(value),
        _ => (value <= I64.1).then_some(value),
    }
}

// ---------------------------------------------------------------------------
// Witness points.

/// One input value of a witness point.
#[derive(Clone, Debug, PartialEq)]
enum WVal {
    Int(i128),
    Bool(bool),
    Seq(Vec<i128>),
}

impl WVal {
    fn to_json(&self) -> Json {
        match self {
            Self::Int(v) => Val::Int(*v).to_json(),
            Self::Bool(v) => json!(v),
            Self::Seq(items) => Json::Array(items.iter().map(|v| Val::Int(*v).to_json()).collect()),
        }
    }
}

fn candidates(bound: Interval) -> Vec<i128> {
    let (lo, hi) = bound.unwrap_or(I64);
    let mut values: Vec<i128> = vec![
        0,
        1,
        -1,
        2,
        -2,
        3,
        -3,
        7,
        -7,
        10,
        -10,
        lo,
        hi,
        lo.saturating_add(1),
        hi.saturating_sub(1),
        1 << 31,
        -(1 << 31) - 1,
        LIMIT_53,
        LIMIT_53 + 1,
        -LIMIT_53 - 1,
        I64.0,
        I64.1,
    ];
    values.retain(|v| lo <= *v && *v <= hi);
    values.sort_unstable();
    values.dedup();
    values
}

/// Witness vectors: empty, singletons, negative / positive / mixed vectors
/// and runs of the extreme elements up to the length bound.
fn seq_candidates(bound: Interval, max_len: Option<u64>) -> Vec<Vec<i128>> {
    let (lo, hi) = bound.unwrap_or(I64);
    let cap = max_len.map_or(MAX_WITNESS_LEN, |n| (n as usize).min(MAX_WITNESS_LEN));
    let inside = |v: &i128| lo <= *v && *v <= hi;
    let mut vectors: Vec<Vec<i128>> = vec![Vec::new()];
    for value in candidates(bound) {
        vectors.push(vec![value]);
    }
    for shape in [
        vec![-3, 0, 7, -1, 2],
        vec![1, 2, 3, 4],
        vec![-1, -2, -3, -4],
        vec![5, -5, 5, -5, 0],
        vec![0, 0],
        vec![10, -7, 3, 2, -10, 1],
        vec![1, 1],
        vec![-1, 1],
        vec![2, 4, 6, 8, 10, 12, 14],
    ] {
        vectors.push(shape.into_iter().filter(inside).collect());
    }
    for extreme in [hi, lo, hi.saturating_sub(1), LIMIT_53, -LIMIT_53] {
        if inside(&extreme) {
            vectors.push(vec![extreme; 2]);
            vectors.push(vec![extreme; cap]);
            vectors.push(vec![extreme, 1]);
        }
    }
    vectors.push(vec![hi, lo]);
    vectors.push(
        (0..cap as i128)
            .map(|i| if i % 2 == 0 { hi } else { -1 })
            .collect(),
    );
    vectors.push((0..cap as i128).filter(inside).collect());
    for vector in &mut vectors {
        vector.truncate(cap);
    }
    let mut unique = Vec::new();
    for vector in vectors {
        if !unique.contains(&vector) {
            unique.push(vector);
        }
    }
    unique
}

/// Deterministic sample grid over the contract domain (at most
/// `MAX_SAMPLES` points): booleans, small values, the bounds and the int32,
/// 2^53 and int64 edges that separate the probe profiles, and witness
/// vectors for sequence parameters.
fn sample_points(sorts: &[Sort], bounds: &[Interval], max_len: Option<u64>) -> Vec<Vec<WVal>> {
    let axes: Vec<Vec<WVal>> = sorts
        .iter()
        .zip(bounds)
        .map(|(sort, bound)| match sort {
            Sort::Bool => vec![WVal::Bool(false), WVal::Bool(true)],
            Sort::Int => candidates(*bound).into_iter().map(WVal::Int).collect(),
            Sort::Seq => seq_candidates(*bound, max_len)
                .into_iter()
                .map(WVal::Seq)
                .collect(),
        })
        .collect();
    if axes.iter().any(Vec::is_empty) {
        return Vec::new();
    }
    let total: usize = axes.iter().map(Vec::len).product();
    (0..total.min(MAX_SAMPLES))
        .map(|index| {
            let mut rest = index;
            axes.iter()
                .map(|axis| {
                    let value = axis[rest % axis.len()].clone();
                    rest /= axis.len();
                    value
                })
                .collect()
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Driver.

fn unknown(missing: Vec<String>) -> VerifyOutcome {
    VerifyOutcome::Unknown {
        missing,
        timed_out: false,
    }
}

fn cache_key(
    left: &Side,
    right: &Side,
    laws: &LawSet,
    bounds: &[Interval],
    contract: &CrossLanguageOptions,
    backend: &str,
) -> String {
    let mut hash = blake3::Hasher::new_derive_key("sci-verify/cross-language/v2");
    hash.update(&laws.digest);
    for part in [
        left.profile.to_owned(),
        right.profile.to_owned(),
        serde_json::to_string(&left.function).expect("serializable IR"),
        serde_json::to_string(&right.function).expect("serializable IR"),
        left.source.clone(),
        right.source.clone(),
        format!("{bounds:?}"),
        format!("{:?}", contract.max_seq_len),
        format!("dynamic_params={}", contract.dynamic_params),
        backend.to_owned(),
        crate::VERIFY_VERSION.to_owned(),
    ] {
        hash.update(&(part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    hash.finalize().to_hex().to_string()
}

/// Domain of each aligned parameter (of each element, for a sequence): the
/// input contract intersected with the native ranges of both declared types.
fn domain(
    left: &Side,
    right: &Side,
    contract: &CrossLanguageOptions,
) -> Result<Vec<Interval>, String> {
    let mut bounds = Vec::new();
    for (index, sort) in left.sorts.iter().enumerate() {
        if *sort == Sort::Bool {
            bounds.push(None);
            continue;
        }
        let mut range: Interval = contract.input_bound.map(|b| (-(b as i128), b as i128));
        let both_numbers = left.numbers[index] && right.numbers[index];
        if both_numbers && range.is_none() {
            return Err("IEEE-754 parameters need an integer input contract".into());
        }
        for side in [left, right] {
            let native = match side.sem {
                Sem::Python => None,
                Sem::Js => Some((-LIMIT_53, LIMIT_53)),
                _ => Some(I64),
            };
            range = match (range, native) {
                (Some((a, b)), Some((c, d))) => Some((a.max(c), b.min(d))),
                (Some(r), None) | (None, Some(r)) => Some(r),
                (None, None) => None,
            };
        }
        bounds.push(range);
    }
    Ok(bounds)
}

struct Divergence {
    point: Vec<WVal>,
    left: Outcome,
    right: Outcome,
}

/// Points screened natively before any symbolic work.
const PRESCREEN: usize = 128;
/// Refutation gives up (`Unknown`) after this many consecutive inconclusive
/// points: one side is outside the natively interpreted fragment there.
const MAX_INCONCLUSIVE_RUN: usize = 256;

/// The witness grid in screening order: a prefix of `PRESCREEN` points
/// spread over the whole grid first, then every remaining point.
fn screening_order(points: Vec<Vec<WVal>>) -> Vec<Vec<WVal>> {
    let n = points.len();
    if n <= 2 * PRESCREEN {
        return points;
    }
    let half = PRESCREEN / 2;
    let mut first: Vec<usize> = (0..half).collect();
    first.extend((0..half).map(|k| half + k * (n - half) / half));
    first.dedup();
    let mut taken = vec![false; n];
    let mut slots: Vec<Option<Vec<WVal>>> = points.into_iter().map(Some).collect();
    let mut ordered = Vec::with_capacity(n);
    for index in first {
        taken[index] = true;
        ordered.extend(slots[index].take());
    }
    for (index, slot) in slots.iter_mut().enumerate() {
        if !taken[index] {
            ordered.extend(slot.take());
        }
    }
    ordered
}

/// Native runs of both sides over the witness grid, shared by the
/// pre-screen, the refutation and the replay of an `Equal` proof.
struct Screen<'a> {
    left: Native<'a>,
    right: Native<'a>,
    points: Vec<Vec<WVal>>,
    /// Points `..agreed` already ran with both sides completing and agreeing.
    agreed: usize,
    /// Every screened point so far agreed (a proof may still replay).
    replayable: bool,
    /// Next point the refutation has not run.
    cursor: usize,
}

impl<'a> Screen<'a> {
    fn new(left: &'a Side, right: &'a Side, points: Vec<Vec<WVal>>) -> Self {
        Self {
            left: Native::new(left),
            right: Native::new(right),
            replayable: !points.is_empty(),
            points: screening_order(points),
            agreed: 0,
            cursor: 0,
        }
    }

    fn run(&self, point: &[WVal]) -> (Outcome, Outcome, Option<bool>) {
        let x = self.left.run(point);
        let y = self.right.run(point);
        let verdict = diverges(&x, &y);
        (x, y, verdict)
    }

    /// Run the grid from the cursor up to `limit` points: a divergence, or
    /// `None` when none was found (deadline, end, or a long inconclusive run).
    fn refute(&mut self, limit: usize, deadline: Instant) -> Option<Divergence> {
        let end = limit.min(self.points.len());
        let mut inconclusive = 0;
        while self.cursor < end {
            if Instant::now() >= deadline {
                return None;
            }
            let index = self.cursor;
            self.cursor += 1;
            let (x, y, verdict) = self.run(&self.points[index]);
            match verdict {
                Some(true) => {
                    self.replayable = false;
                    return Some(Divergence {
                        point: self.points[index].clone(),
                        left: x,
                        right: y,
                    });
                }
                Some(false) => {
                    inconclusive = 0;
                    if self.replayable && self.agreed == index {
                        self.agreed = index + 1;
                    }
                }
                None => {
                    self.replayable = false;
                    inconclusive += 1;
                    if inconclusive >= MAX_INCONCLUSIVE_RUN {
                        self.cursor = self.points.len();
                        return None;
                    }
                }
            }
        }
        None
    }

    /// Refute at one extra (solver) point.
    fn refute_at(&self, point: Vec<WVal>) -> Option<Divergence> {
        let (x, y, verdict) = self.run(&point);
        (verdict == Some(true)).then_some(Divergence {
            point,
            left: x,
            right: y,
        })
    }

    /// Same-sample agreement check that replays an `Equal` proof natively:
    /// both sides must complete and agree on every witness point, including
    /// the empty, singleton and negative / positive / mixed witness vectors.
    /// Points already screened in agreement are not run twice.
    fn replay(&self, deadline: Instant) -> bool {
        self.replayable
            && self.points[self.agreed..].iter().all(|point| {
                let (_, _, verdict) = self.run(point);
                Instant::now() < deadline && verdict == Some(false)
            })
    }
}

fn counterexample(point: &[WVal], x: &Outcome, y: &Outcome) -> Counterexample {
    Counterexample {
        inputs: point
            .iter()
            .enumerate()
            .map(|(i, v)| (format!("p{i}"), v.to_json()))
            .collect(),
        left: native_outcome_json(x),
        right: native_outcome_json(y),
        reduced: false,
        minimal_proved: false,
    }
}

fn assumptions(
    left: &Side,
    right: &Side,
    bounds: &[Interval],
    contract: &CrossLanguageOptions,
) -> Vec<String> {
    let mut list = vec![format!(
        "profiles {} / {}: native int/bool operands, no operator overloading",
        left.profile, right.profile
    )];
    for (index, (sort, bound)) in left.sorts.iter().zip(bounds).enumerate() {
        if left.dynamic.get(index) == Some(&true) || right.dynamic.get(index) == Some(&true) {
            list.push(format!(
                "param p{index}: unannotated, receives the contract sort {sort:?} (dynamic_params)"
            ));
        }
        list.push(match (sort, bound) {
            (Sort::Bool, _) => format!("param p{index}: bool"),
            (Sort::Int, Some((lo, hi))) => format!("param p{index}: integer in [{lo}, {hi}]"),
            (Sort::Int, None) => format!("param p{index}: integer"),
            (Sort::Seq, Some((lo, hi))) => {
                format!("param p{index}: finite unaliased sequence of integers in [{lo}, {hi}]")
            }
            (Sort::Seq, None) => {
                format!("param p{index}: finite unaliased sequence of integers")
            }
        });
    }
    if left.sorts.contains(&Sort::Seq) {
        list.push(match contract.max_seq_len {
            Some(n) => format!("every sequence holds at most {n} elements"),
            None => "every sequence holds fewer than 2^48 elements".to_owned(),
        });
    }
    list
}

/// Replace every floor quotient (remainder) by a positive constant with a
/// fresh integer `q` and the defining linear constraints
/// `c·q <= a < c·q + c`: equisatisfiable, and in the linear core.
fn linearize(expr: &Expr, fresh: &mut Vec<(String, Expr)>) -> Expr {
    let mut go = |e: &Expr| linearize(e, fresh);
    match expr {
        Expr::Bool(_) | Expr::Int(_) | Expr::Var(..) => expr.clone(),
        Expr::Not(x) => Expr::Not(Box::new(go(x))),
        Expr::Neg(x) => Expr::Neg(Box::new(go(x))),
        Expr::And(xs) => Expr::And(xs.iter().map(go).collect()),
        Expr::Or(xs) => Expr::Or(xs.iter().map(go).collect()),
        Expr::Add(xs) => Expr::Add(xs.iter().map(go).collect()),
        Expr::Cmp(op, a, b) => Expr::Cmp(*op, Box::new(go(a)), Box::new(go(b))),
        Expr::Sub(a, b) => Expr::Sub(Box::new(go(a)), Box::new(go(b))),
        Expr::Mul(a, b) => Expr::Mul(Box::new(go(a)), Box::new(go(b))),
        Expr::Ite(c, a, b) => Expr::Ite(Box::new(go(c)), Box::new(go(a)), Box::new(go(b))),
        Expr::Div(a, b) | Expr::Mod(a, b) => {
            let (a, b) = (go(a), go(b));
            let Expr::Int(c) = b else {
                return match expr {
                    Expr::Div(..) => Expr::Div(Box::new(a), Box::new(b)),
                    _ => Expr::Mod(Box::new(a), Box::new(b)),
                };
            };
            if c <= 0 {
                return match expr {
                    Expr::Div(..) => Expr::Div(Box::new(a), Box::new(Expr::Int(c))),
                    _ => Expr::Mod(Box::new(a), Box::new(Expr::Int(c))),
                };
            }
            let defining = |name: &str| {
                let scaled = Expr::mul(Expr::Int(c), Expr::Var(name.to_owned(), Type::Int));
                Expr::and(vec![
                    Expr::cmp(CmpOp::Le, scaled.clone(), a.clone()),
                    Expr::cmp(CmpOp::Lt, a.clone(), Expr::add(vec![scaled, Expr::Int(c)])),
                ])
            };
            // The same `a div c` (or `a mod c`) shares one quotient, so the
            // linear core sees identical terms on both sides.
            let shared = fresh
                .iter()
                .find(|(name, def)| *def == defining(name))
                .map(|(name, _)| name.clone());
            let name = match shared {
                Some(name) => name,
                None => {
                    let name = format!("q{}", fresh.len());
                    let def = defining(&name);
                    fresh.push((name.clone(), def));
                    name
                }
            };
            let q = Expr::Var(name, Type::Int);
            let scaled = Expr::mul(Expr::Int(c), q.clone());
            match expr {
                Expr::Div(..) => q,
                _ => Expr::sub(a, scaled),
            }
        }
    }
}

/// Push every `ite` out of arithmetic (`f(ite(c, a, b)) = ite(c, f(a),
/// f(b))`) so comparisons see conditional operands only at their top, the
/// shape the linear fallback solver case-splits on.
fn hoist(expr: &Expr) -> Expr {
    fn lift(node: Expr) -> Expr {
        let split = |build: &dyn Fn(Expr) -> Expr, inner: &Expr| -> Option<Expr> {
            match inner {
                Expr::Ite(c, a, b) => Some(Expr::Ite(
                    c.clone(),
                    Box::new(lift(build((**a).clone()))),
                    Box::new(lift(build((**b).clone()))),
                )),
                _ => None,
            }
        };
        let binary = |make: fn(Box<Expr>, Box<Expr>) -> Expr, a: &Expr, b: &Expr| {
            split(&|x| make(Box::new(x), Box::new(b.clone())), a)
                .or_else(|| split(&|y| make(Box::new(a.clone()), Box::new(y)), b))
        };
        let lifted = match &node {
            Expr::Neg(x) => split(&|x| Expr::Neg(Box::new(x)), x),
            Expr::Add(xs) => xs.iter().enumerate().find_map(|(i, x)| {
                split(
                    &|y| {
                        let mut ys = xs.clone();
                        ys[i] = y;
                        Expr::Add(ys)
                    },
                    x,
                )
            }),
            Expr::Sub(a, b) => binary(Expr::Sub, a, b),
            Expr::Mul(a, b) => binary(Expr::Mul, a, b),
            Expr::Div(a, b) => binary(Expr::Div, a, b),
            Expr::Mod(a, b) => binary(Expr::Mod, a, b),
            _ => None,
        };
        lifted.unwrap_or(node)
    }
    let go = |e: &Expr| hoist(e);
    let node = match expr {
        Expr::Bool(_) | Expr::Int(_) | Expr::Var(..) => return expr.clone(),
        Expr::Not(x) => Expr::Not(Box::new(go(x))),
        Expr::Neg(x) => Expr::Neg(Box::new(go(x))),
        Expr::And(xs) => Expr::And(xs.iter().map(go).collect()),
        Expr::Or(xs) => Expr::Or(xs.iter().map(go).collect()),
        Expr::Add(xs) => Expr::Add(xs.iter().map(go).collect()),
        Expr::Cmp(op, a, b) => Expr::Cmp(*op, Box::new(go(a)), Box::new(go(b))),
        Expr::Sub(a, b) => Expr::Sub(Box::new(go(a)), Box::new(go(b))),
        Expr::Mul(a, b) => Expr::Mul(Box::new(go(a)), Box::new(go(b))),
        Expr::Div(a, b) => Expr::Div(Box::new(go(a)), Box::new(go(b))),
        Expr::Mod(a, b) => Expr::Mod(Box::new(go(a)), Box::new(go(b))),
        Expr::Ite(c, a, b) => Expr::Ite(Box::new(go(c)), Box::new(go(a)), Box::new(go(b))),
    };
    lift(node)
}

/// The formula whose satisfiability witnesses a difference between the two
/// summarized functions, or `None` for incomparable shapes.
fn difference(a: &Ret, b: &Ret) -> Option<Expr> {
    let defined = |xs: &[&Expr]| Expr::and(xs.iter().map(|x| x.defined()).collect());
    match (a, b) {
        (Ret::Scalar(x, s), Ret::Scalar(y, t)) if s == t => Some(Expr::and(vec![
            defined(&[x, y]),
            Expr::not(Expr::eq(x.clone(), y.clone())),
        ])),
        (Ret::Fold(x), Ret::Fold(y)) if x.seq == y.seq => Some(Expr::and(vec![
            defined(&[&x.init, &y.init, &x.term, &y.term]),
            Expr::or(vec![
                Expr::not(Expr::eq(x.init.clone(), y.init.clone())),
                Expr::not(Expr::eq(x.term.clone(), y.term.clone())),
            ]),
        ])),
        (Ret::List(x), Ret::List(y)) if x.seq == y.seq => Some(Expr::and(vec![
            defined(&[&x.pred, &y.pred, &x.elem, &y.elem]),
            Expr::or(vec![
                Expr::not(Expr::eq(x.pred.clone(), y.pred.clone())),
                Expr::and(vec![
                    x.pred.clone(),
                    Expr::not(Expr::eq(x.elem.clone(), y.elem.clone())),
                ]),
            ]),
        ])),
        _ => None,
    }
}

/// Verify two functions of any supported languages (Python, TypeScript,
/// JavaScript, Go, Rust) over their common safe int/bool/sequence fragment.
/// Never returns `Equal` unless every operation is exact on the contract
/// domain, authorized by `laws` for this pair of probe profiles, and the
/// proof replays natively on every witness point.
pub fn verify_cross_language_with_laws(
    left: SourceFunction<'_>,
    right: SourceFunction<'_>,
    laws: &LawSet,
    options: &Options,
    contract: &CrossLanguageOptions,
) -> VerifyOutcome {
    let deadline = Instant::now() + options.timeout;
    if laws.cells.is_empty() {
        return unknown(vec!["no verified behavioral laws".into()]);
    }
    // Cheap pre-check before re-lowering and validating either side: the
    // aligned parameters of the two entries must agree in number.
    let arity = |(module, id, _): SourceFunction<'_>| {
        module
            .functions
            .iter()
            .find(|f| f.id == id && id != 0)
            .map(|f| f.params.len())
    };
    if let (Some(a), Some(b)) = (arity(left), arity(right)) {
        if a != b {
            return unknown(vec!["parameter arity or sorts differ".into()]);
        }
    }
    let (mut left, mut right) = match (load(left, contract), load(right, contract)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) => return unknown(vec![format!("left function is not admissible: {e}")]),
        (_, Err(e)) => return unknown(vec![format!("right function is not admissible: {e}")]),
    };
    if let Err(e) = resolve_dynamic(&mut left, &mut right) {
        return unknown(vec![e]);
    }
    if left.sorts != right.sorts || left.sorts.len() > MAX_PARAMS {
        return unknown(vec!["parameter arity or sorts differ".into()]);
    }
    let bounds = match domain(&left, &right, contract) {
        Ok(bounds) => bounds,
        Err(e) => return unknown(vec![e]),
    };
    let max_len = contract.max_seq_len;
    let force_fallback = options.force_fallback
        || std::env::var("SCI_VERIFY_FORCE_FALLBACK")
            .map(|value| !value.is_empty() && value != "0" && value != "false")
            .unwrap_or(false);
    let z3 = if force_fallback {
        None
    } else {
        Z3Backend::detect(options.memory_mb)
    };
    let fallback = FallbackSolver::new();
    let backend: &dyn RefinementBackend = match &z3 {
        Some(backend) => backend,
        None => &fallback,
    };
    let key = cache_key(
        &left,
        &right,
        laws,
        &bounds,
        contract,
        &format!("{}/{}", backend.profile(), backend.version()),
    );
    let assumed = assumptions(&left, &right, &bounds, contract);
    if let Some(cached) = crate::cache_get(&key) {
        return cached;
    }
    let different = |found: Divergence, backend: &str| {
        let outcome = VerifyOutcome::Different {
            counterexample: counterexample(&found.point, &found.left, &found.right),
            backend: backend.into(),
            conditional: true,
            assumptions: assumed.clone(),
            cache_key: key.clone(),
        };
        crate::cache_put(key.clone(), outcome.clone());
        outcome
    };
    // Fast pre-screen: a spread prefix of the witness grid runs natively
    // before any symbolic work, so most different pairs never reach the
    // models or the solver.
    let mut screen = Screen::new(&left, &right, sample_points(&left.sorts, &bounds, max_len));
    if let Some(found) = screen.refute(PRESCREEN, deadline) {
        return different(found, "cross-language/native-replay");
    }
    let mut missing = Vec::new();
    let mut solver_point = None;
    if !screen.replayable {
        // An inconclusive native run on the grid fails every replay: no
        // proof is possible, only a refutation.
        missing.push("native replay is inconclusive on the witness grid".into());
    } else {
        let models = (
            model(&left, &bounds, max_len),
            model(&right, &bounds, max_len),
        );
        match &models {
            (Ok(a), Ok(b)) => match difference(&a.ret, &b.ret) {
                None => missing.push("functions return different shapes".into()),
                Some(differ) => {
                    missing.extend(a.inexact.iter().chain(&b.inexact).cloned());
                    for (demand, side) in a
                        .demands
                        .iter()
                        .map(|d| (d, &left))
                        .chain(b.demands.iter().map(|d| (d, &right)))
                    {
                        let granted = match demand.local {
                            Some(cell) => {
                                laws.permits(&format!("{}/{}", side.profile, cell), &demand.proved)
                            }
                            None => laws.permits_pair(
                                left.profile,
                                right.profile,
                                demand.family,
                                &demand.proved,
                            ),
                        };
                        if !granted {
                            missing.push(format!(
                                "law {}/{} {} not authorized under {:?}",
                                left.profile,
                                right.profile,
                                demand.local.unwrap_or(demand.family),
                                demand.proved
                            ));
                        }
                    }
                    let mut params: Vec<Param> = Vec::new();
                    let mut constraints = Vec::new();
                    for (index, (sort, bound)) in left.sorts.iter().zip(&bounds).enumerate() {
                        let name = match sort {
                            Sort::Seq => format!("e{index}"),
                            _ => format!("p{index}"),
                        };
                        let ty = if *sort == Sort::Bool {
                            Type::Bool
                        } else {
                            Type::Int
                        };
                        if let (Some((lo, hi)), Type::Int) = (bound, ty) {
                            let var = Expr::Var(name.clone(), Type::Int);
                            constraints.push(Expr::cmp(CmpOp::Ge, var.clone(), Expr::Int(*lo)));
                            constraints.push(Expr::cmp(CmpOp::Le, var, Expr::Int(*hi)));
                        }
                        params.push(Param { name, ty });
                    }
                    let mut fresh = Vec::new();
                    constraints.push(linearize(&hoist(&differ), &mut fresh));
                    for (name, defining) in fresh {
                        constraints.push(defining);
                        params.push(Param {
                            name,
                            ty: Type::Int,
                        });
                    }
                    // The in-process linear core decides first; the external
                    // solver process runs only when a proof is still
                    // possible (every authorization granted) and the core
                    // did not establish one. Without every authorization the
                    // solver only searches a refuting point.
                    let formula = Expr::and(constraints);
                    let mut prover: &dyn RefinementBackend = &fallback;
                    let mut verdict = fallback.check_sat(&formula, &params, deadline);
                    if missing.is_empty() && !matches!(verdict, SatResult::Unsat) {
                        if let Some(z3) = &z3 {
                            prover = z3;
                            verdict = z3.check_sat(&formula, &params, deadline);
                        }
                    }
                    match verdict {
                        SatResult::Unsat if missing.is_empty() => {
                            if screen.replay(deadline) {
                                let outcome = VerifyOutcome::Equal {
                                    conditional: true,
                                    assumptions: assumed.clone(),
                                    cache_key: key.clone(),
                                    backend: format!("cross-language/{}", prover.backend_id()),
                                };
                                crate::cache_put(key.clone(), outcome.clone());
                                return outcome;
                            }
                            missing.push("native replay disagreed with the exact model".into());
                        }
                        SatResult::Unsat => {}
                        SatResult::Sat(model) if !left.sorts.contains(&Sort::Seq) => {
                            solver_point = Some(
                                params
                                    .iter()
                                    .take(left.sorts.len())
                                    .map(|p| match (p.ty, model.get(&p.name)) {
                                        (_, Some(Val::Int(v))) => WVal::Int(*v),
                                        (_, Some(Val::Bool(v))) => WVal::Bool(*v),
                                        (Type::Int, None) => WVal::Int(0),
                                        (Type::Bool, None) => WVal::Bool(false),
                                    })
                                    .collect(),
                            );
                        }
                        SatResult::Sat(_) => {}
                        SatResult::Unknown {
                            missing: reasons, ..
                        } => missing.extend(reasons),
                    }
                }
            },
            (Err(e), _) => missing.push(format!("left: {e}")),
            (_, Err(e)) => missing.push(format!("right: {e}")),
        }
    }
    let found = solver_point
        .and_then(|point| screen.refute_at(point))
        .or_else(|| screen.refute(usize::MAX, deadline));
    if let Some(found) = found {
        return different(found, "cross-language/native-replay");
    }
    if missing.is_empty() {
        missing.push("no proof and no native divergence on the sampled domain".into());
    }
    let timed_out = Instant::now() >= deadline;
    VerifyOutcome::Unknown { missing, timed_out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn method_names_come_from_the_outermost_call() {
        assert_eq!(method_name("out.push(x)"), Some("push"));
        assert_eq!(method_name("(a-b).abs()"), Some("abs"));
        assert_eq!(method_name("xs.len()"), Some("len"));
        assert_eq!(method_name("f(x.abs())"), None);
        assert_eq!(method_name("xs.iter().sum::<i64>()"), None);
        assert_eq!(method_name("push(x)"), None);
    }

    #[test]
    fn math_must_be_pristine() {
        assert!(math_is_pristine(
            "return Math.floor(a / b) + Math . trunc(a);"
        ));
        assert!(math_is_pristine("if (Math.abs(a) == 3) {}"));
        assert!(!math_is_pristine("const Math = { floor: (x) => x };"));
        assert!(!math_is_pristine("Math.floor = (x) => 0;"));
        assert!(!math_is_pristine(
            "function f(Math) { return Math.floor(1); }"
        ));
        assert!(math_is_pristine("const MathX = 1; myMath.floor(2);"));
    }

    #[test]
    fn rust_std_must_be_pristine() {
        assert!(rust_std_is_pristine(
            "pub fn f(xs: &[i64]) -> Vec<i64> { Vec::new() }"
        ));
        assert!(!rust_std_is_pristine("struct Vec; pub fn f() {}"));
        assert!(!rust_std_is_pristine("trait P { fn push(self, x: i64); }"));
        assert!(!rust_std_is_pristine("use my::Vec;\npub fn f() {}"));
    }

    #[test]
    fn constant_divisions_are_linearized() {
        let a = Expr::Var("a".into(), Type::Int);
        let mut fresh = Vec::new();
        let out = linearize(
            &Expr::Div(Box::new(a.clone()), Box::new(Expr::Int(2))),
            &mut fresh,
        );
        assert_eq!(out, Expr::Var("q0".into(), Type::Int));
        assert_eq!(fresh.len(), 1);
        let kept = linearize(&Expr::Div(Box::new(a.clone()), Box::new(a)), &mut fresh);
        assert!(matches!(kept, Expr::Div(..)));
    }

    #[test]
    fn repeated_constant_divisions_share_one_quotient() {
        let a = Expr::Var("a".into(), Type::Int);
        let modulo = Expr::Mod(Box::new(a.clone()), Box::new(Expr::Int(3)));
        let quotient = Expr::Div(Box::new(a.clone()), Box::new(Expr::Int(3)));
        let other = Expr::Div(Box::new(a), Box::new(Expr::Int(5)));
        let mut fresh = Vec::new();
        let first = linearize(&modulo, &mut fresh);
        assert_eq!(linearize(&modulo, &mut fresh), first);
        assert_eq!(
            linearize(&quotient, &mut fresh),
            Expr::Var("q0".into(), Type::Int)
        );
        assert_eq!(fresh.len(), 1);
        assert_eq!(
            linearize(&other, &mut fresh),
            Expr::Var("q1".into(), Type::Int)
        );
        assert_eq!(fresh.len(), 2);
    }

    #[test]
    fn screening_order_is_a_spread_permutation_of_the_grid() {
        let grid: Vec<Vec<WVal>> = (0..1000).map(|i| vec![WVal::Int(i)]).collect();
        let ordered = screening_order(grid.clone());
        assert_eq!(ordered.len(), grid.len());
        let mut seen: Vec<i128> = ordered
            .iter()
            .map(|p| match p[0] {
                WVal::Int(i) => i,
                _ => unreachable!(),
            })
            .collect();
        // The pre-screen prefix reaches the end of the grid.
        assert!(seen[..PRESCREEN].iter().any(|i| *i > 900));
        assert_eq!(
            seen[..PRESCREEN / 2],
            (0..PRESCREEN as i128 / 2).collect::<Vec<_>>()[..]
        );
        seen.sort_unstable();
        assert_eq!(seen, (0..1000).collect::<Vec<_>>());
        // Small grids keep their order.
        let small: Vec<Vec<WVal>> = (0..10).map(|i| vec![WVal::Int(i)]).collect();
        assert_eq!(screening_order(small.clone()), small);
    }

    #[test]
    fn javascript_quotients_need_small_non_negative_operands() {
        assert!(js_quotient_exact(Some((0, 1000)), Some((1, 7)), true));
        assert!(!js_quotient_exact(Some((-1, 1000)), Some((1, 7)), false));
        assert!(!js_quotient_exact(Some((0, 1000)), Some((0, 7)), false));
        assert!(!js_quotient_exact(Some((0, LIMIT_53)), Some((1, 7)), false));
        assert!(!js_quotient_exact(Some((0, 1 << 40)), Some((1, 2)), true));
        assert!(js_quotient_exact(Some((0, 1 << 40)), Some((1, 2)), false));
    }

    #[test]
    fn witness_vectors_respect_the_contract() {
        let vectors = seq_candidates(Some((-5, 5)), Some(3));
        assert!(vectors.contains(&Vec::new()));
        assert!(vectors.contains(&vec![5]));
        assert!(vectors.contains(&vec![5, 5, 5]));
        assert!(vectors.iter().all(|v| v.len() <= 3));
        assert!(vectors.iter().flatten().all(|x| (-5..=5).contains(x)));
        assert!(vectors
            .iter()
            .any(|v| v.iter().any(|x| *x < 0) && v.iter().any(|x| *x > 0)));
    }
}
