use crate::align::Pair;
use crate::factor::Boundary;
use sci_ir::{EffectMask, Instruction, ValueId};
use std::collections::BTreeMap;
use std::ops::Range;

const MAX_PARAMETERS: usize = 6;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Argument {
    Value(ValueId),
    Literal { atom: String, text: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter {
    pub left: Argument,
    pub right: Argument,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Term {
    Parameter(usize),
    Local(usize),
    Literal { atom: String, text: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub opcode: String,
    pub operands: Vec<Term>,
}

/// Ordered SSA helper body and the argument substitutions for the two sites.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelperPreview {
    pub parameters: Vec<Parameter>,
    pub body: Vec<Binding>,
    pub output: Option<Term>,
}

#[derive(Default)]
struct Generalizer {
    parameters: Vec<Parameter>,
    holes: BTreeMap<(Argument, Argument), usize>,
    locals: BTreeMap<(ValueId, ValueId), Term>,
    body: Vec<Binding>,
}

impl Generalizer {
    fn hole(&mut self, left: Argument, right: Argument) -> Option<Term> {
        let next = self.parameters.len();
        let &mut index = self
            .holes
            .entry((left.clone(), right.clone()))
            .or_insert(next);
        if index == next {
            if next == MAX_PARAMETERS {
                return None;
            }
            self.parameters.push(Parameter { left, right });
        }
        Some(Term::Parameter(index))
    }

    fn operand(
        &mut self,
        pair: &Pair<'_, '_>,
        a: ValueId,
        b: ValueId,
        left: &Range<usize>,
        right: &Range<usize>,
    ) -> Option<Term> {
        if let Some(term) = self.locals.get(&(a, b)) {
            return Some(term.clone());
        }
        if pair
            .left
            .definitions
            .get(&a)
            .is_some_and(|definition| left.contains(definition))
            || pair
                .right
                .definitions
                .get(&b)
                .is_some_and(|definition| right.contains(definition))
            || pair.left.closed_type(a)? != pair.right.closed_type(b)?
        {
            return None;
        }
        self.hole(Argument::Value(a), Argument::Value(b))
    }
}

fn closed_atom(types: Vec<&str>) -> Option<&str> {
    match types.as_slice() {
        [atom @ ("builtins.int" | "builtins.bool" | "builtins.NoneType" | "int" | "bool")] => {
            Some(atom)
        }
        _ => None,
    }
}

fn supports(inst: &Instruction) -> bool {
    inst.effects == EffectMask::NONE
        && inst.mutations.is_empty()
        && inst.phi_inputs.is_empty()
        && inst.allocation.is_none()
        && inst.results.len() == 1
        && matches!(&inst.raises, sci_ir::Knowledge::Exact(types) if !types.open && types.atoms.is_empty())
}

pub(crate) fn preview(
    pair: &Pair<'_, '_>,
    left: Range<usize>,
    right: Range<usize>,
    a: &Boundary,
    b: &Boundary,
) -> Option<HelperPreview> {
    if left.len() != right.len()
        || a.exits.first()?.guard.is_some()
        || b.exits.first()?.guard.is_some()
    {
        return None;
    }
    let lhs = &pair.left.insts[left.clone()];
    let rhs = &pair.right.insts[right.clone()];
    let (a_block, b_block) = (
        pair.left.stream.operations[left.start].block,
        pair.right.stream.operations[right.start].block,
    );
    if pair.left.stream.operations[left.clone()]
        .iter()
        .any(|op| op.block != a_block)
        || pair.right.stream.operations[right.clone()]
            .iter()
            .any(|op| op.block != b_block)
        || a.exits[0].kind != crate::ExitKind::Normal
        || b.exits[0].kind != crate::ExitKind::Normal
    {
        return None;
    }
    let mut helper = Generalizer::default();
    for (&a, &b) in lhs.iter().zip(rhs) {
        if a.opcode != b.opcode || !supports(a) || !supports(b) || a.args.len() != b.args.len() {
            return None;
        }
        let (av, bv) = (a.results[0], b.results[0]);
        let result = if a.opcode == "py.literal" || a.opcode == "const" {
            let at = closed_atom(pair.left.closed_type(av)?)?;
            let bt = closed_atom(pair.right.closed_type(bv)?)?;
            if at != bt {
                return None;
            }
            let al = pair.left.literal(av)?.literal.as_ref()?;
            let bl = pair.right.literal(bv)?.literal.as_ref()?;
            if al == bl {
                Term::Literal {
                    atom: at.into(),
                    text: al.clone(),
                }
            } else {
                helper.hole(
                    Argument::Literal {
                        atom: at.into(),
                        text: al.clone(),
                    },
                    Argument::Literal {
                        atom: bt.into(),
                        text: bl.clone(),
                    },
                )?
            }
        } else {
            match a.opcode.as_str() {
                "py.bind_local" | "copy" if a.args.len() == 1 => {}
                "py.operator.+" | "py.operator.-" | "py.operator.*" if a.args.len() == 2 => {
                    for (&left, &right) in a.args.iter().zip(&b.args) {
                        if !matches!(
                            closed_atom(pair.left.closed_type(left)?),
                            Some("builtins.int" | "int")
                        ) || pair.left.closed_type(left)? != pair.right.closed_type(right)?
                        {
                            return None;
                        }
                    }
                }
                _ => return None,
            }
            let operands = a
                .args
                .iter()
                .zip(&b.args)
                .map(|(&a, &b)| helper.operand(pair, a, b, &left, &right))
                .collect::<Option<_>>()?;
            let term = Term::Local(helper.body.len());
            helper.body.push(Binding {
                opcode: a.opcode.clone(),
                operands,
            });
            term
        };
        helper.locals.insert((av, bv), result);
    }
    let output = match (
        a.exits[0].live_out.as_slice(),
        b.exits[0].live_out.as_slice(),
    ) {
        ([], []) => None,
        ([a], [b]) => Some(helper.locals.get(&(*a, *b))?.clone()),
        _ => return None,
    };
    Some(HelperPreview {
        parameters: helper.parameters,
        body: helper.body,
        output,
    })
}

/// Narrow the candidate to a single, total, pure exact-int SSA expression.
/// The N3 engine independently substitutes both sides and checks their roots.
pub(crate) fn n3_preview(
    pair: &Pair<'_, '_>,
    left: Range<usize>,
    right: Range<usize>,
    a: &Boundary,
    b: &Boundary,
) -> Option<HelperPreview> {
    use sci_norm::IntRow;
    fn rows(
        v: &crate::stream::View<'_>,
        range: Range<usize>,
        boundary: &Boundary,
    ) -> Option<Vec<IntRow>> {
        let [exit] = boundary.exits.as_slice() else {
            return None;
        };
        let [out] = exit.live_out.as_slice() else {
            return None;
        };
        if exit.kind != crate::ExitKind::Normal || exit.guard.is_some() || range.len() > 64 {
            return None;
        }
        let mut ids = BTreeMap::new();
        let mut rows = Vec::new();
        let block = v.stream.operations.get(range.start)?.block;
        for i in range.clone() {
            let inst = v.insts[i];
            if v.stream.operations[i].block != block || !supports(inst) {
                return None;
            }
            let result = inst.results[0];
            for &id in inst.args.iter().chain([&result]) {
                if !matches!(
                    closed_atom(v.closed_type(id)?),
                    Some("builtins.int" | "int")
                ) {
                    return None;
                }
            }
            for &arg in &inst.args {
                if let std::collections::btree_map::Entry::Vacant(slot) = ids.entry(arg) {
                    if v.definitions.get(&arg).is_some_and(|i| range.contains(i)) {
                        return None;
                    }
                    slot.insert(rows.len());
                    rows.push(IntRow::Input(arg));
                }
            }
            let row = match (inst.opcode.as_str(), inst.args.as_slice()) {
                ("py.literal" | "const", []) => {
                    IntRow::Constant(v.literal(result)?.literal.as_ref()?.parse().ok()?)
                }
                ("copy" | "py.bind_local", [x]) => {
                    ids.insert(result, ids[x]);
                    continue;
                }
                (op @ ("py.operator.+" | "py.operator.-" | "py.operator.*"), [x, y]) => {
                    IntRow::Binary(op.chars().last()?, ids[x], ids[y])
                }
                _ => return None,
            };
            ids.insert(result, rows.len());
            rows.push(row);
        }
        rows.truncate(*ids.get(out)? + 1);
        Some(rows)
    }
    let template =
        sci_norm::anti_unify_int(&rows(pair.left, left, a)?, &rows(pair.right, right, b)?)?;
    let mut helper = Generalizer::default();
    let mut terms: Vec<Term> = Vec::new();
    let arg = |row| match row {
        IntRow::Input(id) => Some(Argument::Value(id)),
        IntRow::Constant(n) => Some(Argument::Literal {
            atom: "builtins.int".into(),
            text: n.to_string(),
        }),
        _ => None,
    };
    for (x, y) in template.0 {
        let term = match (&x, &y) {
            (IntRow::Binary(op, i, j), _) if x == y => {
                let term = Term::Local(helper.body.len());
                helper.body.push(Binding {
                    opcode: format!("py.operator.{op}"),
                    operands: vec![terms.get(*i)?.clone(), terms.get(*j)?.clone()],
                });
                term
            }
            (IntRow::Constant(n), _) if x == y => Term::Literal {
                atom: "builtins.int".into(),
                text: n.to_string(),
            },
            _ => helper.hole(arg(x)?, arg(y)?)?,
        };
        terms.push(term);
    }

    Some(HelperPreview {
        parameters: helper.parameters,
        body: helper.body,
        output: Some(terms.pop()?),
    })
}
