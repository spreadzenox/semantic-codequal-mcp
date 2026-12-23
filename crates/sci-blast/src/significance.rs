//! Deterministic relevance filter for repository-wide duplicate reports.
//!
//! An alignment between two fragments only proves that their opcode
//! skeletons agree. Repository scans (`find_duplicates`, `scan_repo`) must not
//! report a pair when the matched code is too small to be worth factoring,
//! calls different library symbols, or is trivial object-initialization
//! boilerplate. Explicit comparisons (`compare_chunks`) report the same
//! diagnosis but are never filtered.

use crate::stream::{family, OpcodeFamily};
use sci_ir::{ExprId, FunctionIr, Instruction, SymbolicExpr, ValueId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Minimum number of executable operations (calls, attribute accesses,
/// arithmetic, comparisons, branches, iterations, stores, transfers) on each
/// side of a reportable repository finding. Constants, local bindings, name
/// loads, phis and memory tokens do not count.
pub const MIN_SIGNIFICANT_OPERATIONS: usize = 8;

/// Minimum weighted Dice agreement between the external symbols and constants
/// of both sides. Symbols weigh [`SYMBOL_WEIGHT`], constants [`LITERAL_WEIGHT`]:
/// two fragments that call different library APIs are not duplicates even
/// when their opcode skeletons align.
pub const MIN_SYMBOL_AGREEMENT: f64 = 0.6;
/// Agreement above which a pair of *whole* small functions is a copied
/// helper and stays reportable despite [`Noise::MicroFragment`].
pub const MIN_COPY_AGREEMENT: f64 = 0.9;
pub const SYMBOL_WEIGHT: f64 = 1.0;
pub const LITERAL_WEIGHT: f64 = 0.5;

/// Calls and attribute names that make up trivial constructor boilerplate.
const BOILERPLATE_LOADS: [&str; 1] = ["super"];
const BOILERPLATE_ATTRIBUTES: [&str; 1] = ["__init__"];

/// Why a structurally aligned pair is not reported by repository scans.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Noise {
    /// At least one side has fewer than [`MIN_SIGNIFICANT_OPERATIONS`].
    MicroFragment,
    /// Both sides only chain `super().__init__(...)` and `self.attr = value`.
    Boilerplate,
    /// The external symbols and constants agree below [`MIN_SYMBOL_AGREEMENT`].
    DivergentSymbols,
}

/// Executable size, external vocabulary and boilerplate status of a fragment.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct Profile {
    /// Executable operations, see [`MIN_SIGNIFICANT_OPERATIONS`].
    pub operations: usize,
    /// Sorted multiset of global, builtin, cell and attribute names.
    pub symbols: Vec<String>,
    /// Sorted multiset of the constants that the fragment consumes.
    pub literals: Vec<String>,
    /// Whether the fragment is trivial `super().__init__` / attribute storage.
    pub boilerplate: bool,
}

impl Profile {
    /// Profile every instruction of one function.
    pub fn of_function(ir: &FunctionIr) -> Self {
        Self::of_instructions(ir, ir.blocks.iter().flat_map(|block| &block.insts))
    }

    /// Profile a selection of instructions of `ir`.
    pub fn of_instructions<'a>(
        ir: &'a FunctionIr,
        insts: impl IntoIterator<Item = &'a Instruction>,
    ) -> Self {
        let names = Names::new(ir);
        let insts: Vec<_> = insts.into_iter().collect();
        let mut profile = Self::default();
        let mut boilerplate = true;
        let mut anchored = false;
        for inst in &insts {
            let opcode = inst.opcode.as_str();
            let class = family(opcode);
            let named = inst.results.first().and_then(|value| names.literal(*value));
            if let Some(expr) = named {
                let text = expr.literal.as_deref().unwrap_or_default();
                if is_symbol(&expr.op) {
                    profile.symbols.push(text.to_owned());
                    if expr.op != "py.name" && !BOILERPLATE_LOADS.contains(&text) {
                        boilerplate = false;
                    }
                } else if class == OpcodeFamily::Literal
                    && inst.results.iter().any(|value| names.used(*value))
                {
                    profile.literals.push(text.to_owned());
                }
            }
            if !significant(inst) {
                continue;
            }
            profile.operations += 1;
            boilerplate &= match class {
                OpcodeFamily::Call => {
                    anchored = true;
                    true
                }
                OpcodeFamily::Transfer => opcode == "py.return",
                OpcodeFamily::Allocate => inst.args.is_empty(),
                OpcodeFamily::Store if opcode.contains("attr") => {
                    anchored = true;
                    true
                }
                _ if opcode.contains("getattr") || opcode == "py.attribute" => inst
                    .args
                    .iter()
                    .filter_map(|value| names.literal(*value))
                    .filter(|expr| expr.op == "py.name")
                    .all(|expr| {
                        expr.literal
                            .as_deref()
                            .is_some_and(|name| BOILERPLATE_ATTRIBUTES.contains(&name))
                    }),
                OpcodeFamily::Other if opcode.contains("setattr") => {
                    anchored = true;
                    true
                }
                _ => false,
            };
        }
        profile.boilerplate = boilerplate && anchored;
        profile.symbols.sort_unstable();
        profile.literals.sort_unstable();
        profile
    }
}

/// Relevance diagnosis of one aligned pair.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Significance {
    /// Executable operations on the left and right side.
    pub operations: (usize, usize),
    /// Weighted Dice agreement of symbols and constants, `None` when neither
    /// side names an external symbol or consumes a constant.
    pub symbol_agreement: Option<f64>,
    /// Reasons that exclude the pair from repository reports.
    pub noise: Vec<Noise>,
}

impl Significance {
    pub fn between(left: &Profile, right: &Profile) -> Self {
        let symbol_agreement = agreement(left, right);
        let mut noise = Vec::new();
        if left.operations.min(right.operations) < MIN_SIGNIFICANT_OPERATIONS {
            noise.push(Noise::MicroFragment);
        }
        if left.boilerplate && right.boilerplate {
            noise.push(Noise::Boilerplate);
        }
        if symbol_agreement.is_some_and(|score| score < MIN_SYMBOL_AGREEMENT) {
            noise.push(Noise::DivergentSymbols);
        }
        Self {
            operations: (left.operations, right.operations),
            symbol_agreement,
            noise,
        }
    }

    /// Whether repository scans should report the pair of fragments.
    pub fn reportable(&self) -> bool {
        self.noise.is_empty()
    }

    /// Whether repository scans should report the pair when both sides are
    /// entire functions: a small helper copied with the same vocabulary
    /// (agreement >= [`MIN_COPY_AGREEMENT`]) is a duplicate at any size.
    pub fn reportable_as_whole_functions(&self) -> bool {
        self.noise.iter().all(|noise| {
            *noise == Noise::MicroFragment
                && self
                    .symbol_agreement
                    .is_none_or(|agreement| agreement >= MIN_COPY_AGREEMENT)
        })
    }
}

/// Weighted multiset Dice coefficient over symbols and constants.
pub fn agreement(left: &Profile, right: &Profile) -> Option<f64> {
    weighted_dice(
        [
            (&left.symbols, &right.symbols, SYMBOL_WEIGHT),
            (&left.literals, &right.literals, LITERAL_WEIGHT),
        ],
        |_| 1.0,
    )
}

/// Weighted multiset Dice coefficient. `weight` scales each item, for instance
/// by its inverse document frequency in a corpus.
pub fn weighted_dice<'a, const N: usize>(
    sets: [(&'a [String], &'a [String], f64); N],
    weight: impl Fn(&str) -> f64,
) -> Option<f64> {
    let mut common = 0.0;
    let mut total = 0.0;
    for (left, right, scale) in sets {
        let count = |items: &'a [String]| {
            let mut counts = BTreeMap::<&str, usize>::new();
            for item in items {
                *counts.entry(item).or_default() += 1;
            }
            counts
        };
        let (a, b) = (count(left), count(right));
        for (item, &n) in &a {
            let w = scale * weight(item);
            total += w * n as f64;
            common += w * n.min(b.get(item).copied().unwrap_or(0)) as f64;
        }
        for (item, &n) in &b {
            total += scale * weight(item) * n as f64;
        }
    }
    (total > 0.0).then(|| 2.0 * common / total)
}

/// Operations that execute program logic. Synthetic instructions without a
/// source span (implicit returns, joins) never count.
fn significant(inst: &Instruction) -> bool {
    inst.span.start < inst.span.end
        && inst.opcode != "py.pass"
        && !matches!(
            family(&inst.opcode),
            OpcodeFamily::Literal
                | OpcodeFamily::Bind
                | OpcodeFamily::Load
                | OpcodeFamily::Phi
                | OpcodeFamily::Memory
        )
}

/// Name-bearing expressions emitted for global, builtin, cell and attribute
/// names. Local variables are SSA values without a name instruction, so a
/// consistent renaming never changes a profile.
fn is_symbol(op: &str) -> bool {
    op == "py.name" || (op.starts_with("py.load_") && op != "py.load_local_checked")
}

struct Names<'a> {
    values: BTreeMap<ValueId, ExprId>,
    expressions: BTreeMap<ExprId, &'a SymbolicExpr>,
    uses: BTreeSet<ValueId>,
}

impl<'a> Names<'a> {
    fn new(ir: &'a FunctionIr) -> Self {
        Self {
            values: ir
                .values
                .iter()
                .filter_map(|value| match value.expr {
                    sci_ir::Knowledge::Exact(id) => Some((value.id, id)),
                    _ => None,
                })
                .collect(),
            expressions: ir.expressions.iter().map(|expr| (expr.id, expr)).collect(),
            uses: ir
                .blocks
                .iter()
                .flat_map(|block| &block.insts)
                .flat_map(|inst| {
                    inst.args
                        .iter()
                        .chain(inst.phi_inputs.iter().map(|phi| &phi.value))
                })
                .copied()
                .collect(),
        }
    }

    fn literal(&self, value: ValueId) -> Option<&'a SymbolicExpr> {
        self.expressions
            .get(self.values.get(&value)?)
            .copied()
            .filter(|expr| expr.args.is_empty() && expr.literal.is_some())
    }

    fn used(&self, value: ValueId) -> bool {
        self.uses.contains(&value)
    }
}
