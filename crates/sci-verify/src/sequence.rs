//! Whole-function verification for the loop-v3 profile. A local lift alone
//! does not certify the surrounding instructions, input or return value.
mod coverage;
pub mod outcome;
mod scalar;

use crate::xlang::CrossLanguageOptions;
use crate::{Options, VerifyOutcome};
use sci_frontend_py::PythonFrontend;
use sci_ir::{FlowKind, FnId, FunctionIr, Instruction, Language, ModuleIr, OriginKind, ValueId};
use sci_norm::{
    analyze_world, equivalent_lifts, laws::loop_v3 as law, lift_function, lift_module_function,
    verify_lift_replay, verify_module_lift_replay, LawSet, Lift, Memory, Seq, TermNode, WorldState,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

pub use crate::xlang::SourceFunction;
pub use coverage::{evaluate_function_coverage, Coverage, CoverageReport, OutcomeShape};
pub use outcome::{
    evaluate_outcomes, replay_outcome_tree, Abstention, OpaqueStep, OutcomeModel, OutcomeTree,
    Propagation, SymExpr,
};

fn instructions(f: &FunctionIr) -> impl Iterator<Item = &Instruction> {
    f.blocks.iter().flat_map(|b| &b.insts)
}

fn admissible(f: &FunctionIr) -> bool {
    f.assumptions.is_empty()
        && f.external_deps.is_empty()
        && f.aliases.iter().all(|a| {
            matches!(a.fact, sci_ir::Knowledge::Exact(sci_ir::AliasKind::Must))
                && instructions(f).any(|i| {
                    i.opcode == "py.bind_local" && i.args == [a.left] && i.results == [a.right]
                })
        })
        && !f
            .unknowns
            .iter()
            .any(|u| matches!(u.kind, OriginKind::PartialParse | OriginKind::Eval))
        && f.cfg.iter().all(|e| match e.kind {
            FlowKind::Exception | FlowKind::Return => e.to.is_none(),
            FlowKind::Normal | FlowKind::True | FlowKind::False => e.to.is_some(),
            _ => false,
        })
}

fn unknown(reason: &str) -> VerifyOutcome {
    crate::unknown(vec![reason.into()], false)
}
fn equal(key: String, backend: &str) -> VerifyOutcome {
    VerifyOutcome::Equal {
        conditional: false,
        assumptions: vec![],
        cache_key: key,
        backend: backend.into(),
    }
}
fn key(a: &FunctionIr, b: &FunctionIr, laws: &LawSet) -> String {
    let mut hash = blake3::Hasher::new_derive_key("sci-verify/loop-v3/1");
    hash.update(&laws.digest);
    hash.update(&serde_json::to_vec(&(a, b)).expect("serializable IR"));
    hash.finalize().to_hex().to_string()
}

// Re-lower from the authenticated source. Only a binary comparison with the
// exact instruction span is refinable (no chains, membership or custom ops).
pub(crate) fn prepare(source: &str, path: &str, original: Option<&ModuleIr>) -> Option<ModuleIr> {
    let parsed = PythonFrontend::new().parse(path, source);
    let root = parsed.tree().root_node();
    if root.has_error() {
        return None;
    }
    if original.is_none() {
        let def = root.named_child(0)?;
        let params = def.child_by_field_name("parameters")?;
        if root.named_child_count() != 1
            || def.kind() != "function_definition"
            || params.named_child_count() != 1
            || params.named_child(0)?.kind() != "identifier"
        {
            return None;
        }
    }
    let mut module = parsed.lower();
    if original.is_some_and(|m| m != &module) || module.validate().is_err() {
        return None;
    }
    for f in &mut module.functions {
        for i in f.blocks.iter_mut().flat_map(|b| &mut b.insts) {
            if i.opcode != "py.comparison_operator" {
                continue;
            }
            let range = i.span.start as usize..i.span.end as usize;
            let n = root.descendant_for_byte_range(range.start, range.end)?;
            if n.byte_range() == range && n.kind() == "comparison_operator" && n.child_count() == 3
            {
                let op = format!("py.operator.{}", n.child(1)?.kind());
                if law::COMPARISONS.contains(&op.as_str())
                    || matches!(op.as_str(), "py.operator.is" | "py.operator.is not")
                {
                    i.opcode = op;
                }
            }
        }
    }
    module.validate().ok()?;
    Some(module)
}

fn checked((m, _, s): SourceFunction<'_>) -> Option<ModuleIr> {
    if m.language != Language::Python {
        return None;
    }
    prepare(s, &m.files.first()?.path, Some(m))
}

fn entry(m: &ModuleIr, id: FnId) -> Option<&FunctionIr> {
    let f = m.functions.iter().find(|f| f.id == id && id != 0)?;
    let parent = m.functions.iter().find(|f| f.id == 0)?;
    if instructions(parent)
        .any(|i| i.opcode == "py.decorator.opaque" || i.opcode == "py.async_function.define")
    {
        return None;
    }
    instructions(parent)
        .any(|i| i.opcode == "py.function.define" && i.span == f.span)
        .then_some(f)
}

struct Side<'a> {
    f: &'a FunctionIr,
    module: Option<&'a ModuleIr>,
}

impl Side<'_> {
    fn lifts(&self, laws: &LawSet) -> Vec<Lift> {
        match self.module {
            Some(m) => lift_module_function(m, self.f.id, laws),
            None => lift_function(self.f, laws),
        }
    }

    fn replay(&self, l: &Lift, w: &WorldState, laws: &LawSet) -> bool {
        match self.module {
            Some(m) => verify_module_lift_replay(m, self.f.id, l, w, laws),
            None => verify_lift_replay(self.f, l, w, laws),
        }
    }
}

// A list accumulator may be carried through a header phi whose back edge
// feeds itself. Require every incoming value to be the very same object.
fn returned(f: &FunctionIr, l: &Lift) -> bool {
    let mut aliases = BTreeSet::from([l.live_out]);
    loop {
        let n = aliases.len();
        for i in instructions(f) {
            let [result] = i.results.as_slice() else {
                continue;
            };
            let copy = match i.opcode.as_str() {
                "py.load_local_checked" | "py.bind_local" => {
                    i.args.first().is_some_and(|v| aliases.contains(v))
                }
                "phi" => {
                    i.phi_inputs.iter().any(|p| aliases.contains(&p.value))
                        && i.phi_inputs
                            .iter()
                            .all(|p| p.value == *result || aliases.contains(&p.value))
                }
                _ => false,
            };
            if copy {
                aliases.insert(*result);
            }
        }
        if n == aliases.len() {
            break;
        }
    }
    let mut count = 0;
    for i in instructions(f) {
        if i.opcode == "py.return" {
            count += 1;
            if !l.evidence.contains(&i.id) && !i.args.first().is_some_and(|v| aliases.contains(v)) {
                return false;
            }
        }
        if i.opcode == "py.load_local_checked"
            && !l.evidence.contains(&i.id)
            && !i.results.first().is_some_and(|v| aliases.contains(v))
        {
            return false;
        }
    }
    count == 1 || (count == 2 && matches!(l.term, Seq::Any(_) | Seq::All(_)))
}

fn sequence_input(mut s: &Seq) -> ValueId {
    loop {
        s = match s {
            Seq::Input(v) => return *v,
            Seq::Map(_, inner)
            | Seq::Filter(_, inner)
            | Seq::FoldAdd(_, inner)
            | Seq::Any(inner)
            | Seq::All(inner) => inner,
        };
    }
}

// Only total operations may be transported across materialization or a
// short-circuit. In particular a nonliteral divisor cannot be certified.
fn safe_terms(l: &Lift, inputs: &[ValueId]) -> bool {
    let nonzero = |id: u32| matches!(l.arena.nodes.get(id as usize),Some(TermNode::Literal{value,..}) if value.parse::<i128>().is_ok_and(|v|v!=0));
    l.arena.nodes.iter().all(|node| match node {
        TermNode::Bound { index: 0, .. } => true,
        TermNode::Input { value, .. } => inputs.contains(value),
        TermNode::Literal { ty, .. } => {
            !ty.open && matches!(ty.atoms.as_slice(),[t] if t=="builtins.int"||t=="builtins.bool")
        }
        TermNode::PureOp { opcode, args, .. } => match opcode.as_str() {
            "py.operator.%" | "py.operator.//" => matches!(args.as_slice(),[_,id] if nonzero(*id)),
            "py.operator.+"
            | "py.operator.-"
            | "py.operator.*"
            | "py.operator.&"
            | "py.operator.|"
            | "py.operator.^"
            | "py.operator.~"
            | "py.not_operator"
            | "py.call/builtins.abs"
            | "py.call/builtins.bool" => true,
            op => law::COMPARISONS.contains(&op),
        },
        _ => false,
    })
}

fn covers(f: &FunctionIr, l: &Lift, w: &WorldState, laws: &LawSet) -> bool {
    admissible(f)
        && f.params.contains(&sequence_input(&l.term))
        && safe_terms(l, &f.params)
        && (!matches!(l.term, Seq::FoldAdd(..))
            || laws.permits(&law::op("py.operator.+"), &BTreeSet::new()))
        && equivalent_lifts(l, l, laws)
        && w.opaque_events
            .iter()
            .all(|e| matches!(e,Memory::Opaque{site,..} if l.evidence.contains(site)))
        && instructions(f).all(|i| {
            l.evidence.contains(&i.id)
                || matches!(
                    i.opcode.as_str(),
                    "mem.state"
                        | "py.unbound"
                        | "py.name"
                        | "py.literal"
                        | "py.none"
                        | "py.pass"
                        | "py.bind_local"
                        | "py.load_local_checked"
                        | "phi"
                        | "py.return"
                        | "py.continue"
                )
        })
        && returned(f, l)
}

fn whole(side: &Side<'_>, laws: &LawSet) -> Option<Lift> {
    let mut lifts = side.lifts(laws);
    if lifts.len() != 1 {
        return None;
    }
    let l = lifts.pop()?;
    // Coverage may represent all formal inputs symbolically. For a pair,
    // positional alignment would be lost by alpha-canonicalizing several
    // independent inputs. Refuse free captures in that proof path.
    if side.f.params.as_slice() != [sequence_input(&l.term)] || !safe_terms(&l, &[]) {
        return None;
    }
    let w = analyze_world(side.f);
    (covers(side.f, &l, &w, laws) && side.replay(&l, &w, laws)).then_some(l)
}

/// Induction on the shared input prefix. The invariant is equality of the
/// ordered output prefix, running integer sum, or undecided boolean state.
/// The empty case fixes the initial accumulator and exhaustion result.
/// Equality of ordered map/filter terms under a fresh binder proves the
/// step for an arbitrary next item, including identical skip and stop tests.
/// The replayed CFGs establish that these are the only updates and exits.
fn induction(a: &Lift, b: &Lift, laws: &LawSet, deadline: Instant) -> bool {
    let base = match (&a.term, &b.term) {
        (Seq::FoldAdd(x, _), Seq::FoldAdd(y, _)) => {
            a.arena.nodes[*x as usize] == b.arena.nodes[*y as usize]
        }
        (Seq::Any(_), Seq::Any(_)) | (Seq::All(_), Seq::All(_)) => true,
        (Seq::Map(..) | Seq::Filter(..), Seq::Map(..) | Seq::Filter(..)) => true,
        _ => false,
    };
    base && (equivalent_lifts(a, b, laws)
        || (laws.permits(law::INTEGER_ELEMENTS, &BTreeSet::new())
            && laws.permits(&law::op("py.operator.=="), &BTreeSet::new())
            && scalar::same_steps(a, b, deadline)))
}

fn verify(
    a: Side<'_>,
    b: Side<'_>,
    laws: &LawSet,
    options: &Options,
    integer: bool,
) -> VerifyOutcome {
    let deadline = Instant::now() + options.timeout;
    if laws.cells.is_empty() || !admissible(a.f) || !admissible(b.f) {
        return unknown("open binding, effect or law");
    }
    if a.module.is_some()
        && !instructions(a.f).any(|i| matches!(i.opcode.as_str(), "py.iter" | "py.call"))
    {
        return scalar::verify(a.f, b.f, laws, options, deadline, integer);
    }
    let specialized;
    let profile = if integer {
        specialized = laws.with_integer_elements();
        &specialized
    } else {
        laws
    };
    if let Some(x) = whole(&a, profile) {
        if let Some(y) = whole(&b, profile) {
            if induction(&x, &y, profile, deadline) && Instant::now() < deadline {
                return equal(key(a.f, b.f, profile), "loop-v3/induction");
            }
        }
    }
    unknown("unproved sequence or surrounding effects")
}

/// Python IR only: every opcode belongs to the Python lowering.
fn python_ir(f: &FunctionIr) -> bool {
    instructions(f)
        .all(|i| i.opcode.starts_with("py.") || matches!(i.opcode.as_str(), "mem.state" | "phi"))
}

/// Verify already validated, Python-lowered functions. FunctionIr has no
/// language or source field: IR from another frontend (any non-`py.` opcode)
/// is refused. Never invoke a source translator here. Use
/// [`verify_ir_equivalence_with_laws`] for language-aware (cross-language)
/// verification of whole modules.
pub fn verify_ir_equivalence(
    left: &FunctionIr,
    right: &FunctionIr,
    laws: &LawSet,
    options: &Options,
) -> VerifyOutcome {
    if !python_ir(left) || !python_ir(right) {
        return unknown("non-Python IR; use verify_ir_equivalence_with_laws");
    }
    verify(
        Side {
            f: left,
            module: None,
        },
        Side {
            f: right,
            module: None,
        },
        laws,
        options,
        false,
    )
}

fn modules(
    left: (&ModuleIr, FnId),
    right: (&ModuleIr, FnId),
    laws: &LawSet,
    options: &Options,
    integer: bool,
) -> VerifyOutcome {
    let (Some(a), Some(b)) = (entry(left.0, left.1), entry(right.0, right.1)) else {
        return unknown("unsupported entry");
    };
    verify(
        Side {
            f: a,
            module: Some(left.0),
        },
        Side {
            f: b,
            module: Some(right.0),
        },
        laws,
        options,
        integer,
    )
}

/// Source-assisted replay, without inferring an exact integer input contract.
pub fn verify_module_equivalence(
    left: SourceFunction<'_>,
    right: SourceFunction<'_>,
    laws: &LawSet,
    options: &Options,
) -> VerifyOutcome {
    let (Some(a), Some(b)) = (checked(left), checked(right)) else {
        return unknown("invalid Python module or source mismatch");
    };
    // The existing e-graph is an independent proof path for closed
    // scalar leaves. Do not discharge any of its conditional rewrites.
    if let (Some(x), Some(y)) = (entry(&a, left.1), entry(&b, right.1)) {
        let eligible = |f: &FunctionIr| {
            admissible(f)
                && analyze_world(f).opaque_events.is_empty()
                && instructions(f).all(|i| {
                    matches!(
                        i.opcode.as_str(),
                        "mem.state" | "py.unbound" | "py.literal" | "py.bind_local" | "py.return"
                    ) || laws.permits(&law::op(&i.opcode), &BTreeSet::new())
                })
        };
        if !options.timeout.is_zero()
            && laws.permits(&law::op("py.operator.=="), &BTreeSet::new())
            && eligible(x)
            && eligible(y)
        {
            let config = sci_norm::ProfileConfig {
                use_egraph: true,
                ..Default::default()
            };
            if sci_norm::check_egraph_equivalence_with_laws(left, right, config, laws).is_ok_and(
                |r| {
                    r.verdict == sci_norm::EGraphVerdict::Proved
                        && r.telemetry.witness_verified
                        && r.assumptions.is_empty()
                },
            ) {
                return equal(key(x, y, laws), "loop-v3/egraph");
            }
        }
    }
    modules((&a, left.1), (&b, right.1), laws, options, false)
}

/// No external scalar or element type information. Integer witnesses can
/// refute equality, but a proof over just integers cannot establish it.
pub fn verify_python(left: &str, right: &str, laws: &LawSet, options: &Options) -> VerifyOutcome {
    python_pair(left, right, laws, options, false)
}

/// Typed entry point for plain unary Python functions over exact integers
/// (scalar fragment) or finite native lists of exact integers (sequence
/// fragment), with standard builtins. Do not use for unrestricted Python.
pub fn verify_integer_python(
    left: &str,
    right: &str,
    laws: &LawSet,
    options: &Options,
) -> VerifyOutcome {
    python_pair(left, right, laws, options, true)
}

fn python_pair(
    left: &str,
    right: &str,
    laws: &LawSet,
    options: &Options,
    integer: bool,
) -> VerifyOutcome {
    let (Some(a), Some(b)) = (
        prepare(left, "left.py", None),
        prepare(right, "right.py", None),
    ) else {
        return unknown("invalid source");
    };
    modules((&a, 1), (&b, 1), laws, options, integer)
}

/// Language-aware equivalence of two lowered functions under `laws`. A
/// Python pair first tries the source-assisted loop-v3/e-graph proofs; any
/// other pair (or an undecided Python pair) is verified over the common safe
/// scalar fragment by [`crate::xlang`], where each operation must be exact on
/// the contract domain and authorized by `laws.permits_pair` for the two probe
/// profiles. Non-Python source never reaches the Python SMT translator.
pub fn verify_ir_equivalence_with_laws(
    left: SourceFunction<'_>,
    right: SourceFunction<'_>,
    laws: &LawSet,
    options: &Options,
    contract: &CrossLanguageOptions,
) -> VerifyOutcome {
    if left.0.language == Language::Python && right.0.language == Language::Python {
        let outcome = verify_module_equivalence(left, right, laws, options);
        if !matches!(outcome, VerifyOutcome::Unknown { .. }) {
            return outcome;
        }
    }
    crate::xlang::verify_cross_language_with_laws(left, right, laws, options, contract)
}

/// [`verify_ir_equivalence_with_laws`] under the embedded verified laws.
pub fn verify_polyglot_equivalence(
    left: SourceFunction<'_>,
    right: SourceFunction<'_>,
    options: &Options,
    contract: &CrossLanguageOptions,
) -> VerifyOutcome {
    verify_ir_equivalence_with_laws(left, right, crate::embedded_laws(), options, contract)
}
