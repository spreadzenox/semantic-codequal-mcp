//! Bounded, deterministic e-graph with replayable proof forests for pure IR
//! expressions at N3 and explicit-assumption N4.

use crate::laws::norm::permits_rule;
use crate::{Error, LawSet, Level, RewriteWitness, SourceSpan, N3_VERSION};
use sci_ir::*;
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

pub const EGRAPH_N3_PROFILE: &str = "python-observable-ir-v1+egraph-n3-v1";
pub const EGRAPH_N4_PROFILE: &str = "python-observable-ir-v1+egraph-n3n4-v1";
pub const PURE_EXACT_INT: &str = "pure exact int";
const EGRAPH_RULE_VERSION: u32 = 1;
const HARD_MAX_ENODES: usize = 4096;
const HARD_MAX_ITERS: usize = 8;
const HARD_MAX_BYTES: usize = 16 * 1024 * 1024;
const HARD_MAX_MS: u64 = 60;
const MAX_MATCH_SUBSTITUTIONS: usize = 65536;
const MAX_APPLICATIONS_PER_ITER: usize = 2048;
const MAX_PATHS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EGraphBudget {
    pub max_enodes: usize,
    pub max_iters: usize,
    pub max_bytes: usize,
    pub budget_ms: u64,
}

impl Default for EGraphBudget {
    fn default() -> Self {
        Self {
            max_enodes: 2048,
            max_iters: 6,
            max_bytes: 8 * 1024 * 1024,
            budget_ms: 60,
        }
    }
}

impl EGraphBudget {
    fn bounded(self) -> Self {
        Self {
            max_enodes: self.max_enodes.min(HARD_MAX_ENODES),
            max_iters: self.max_iters.min(HARD_MAX_ITERS),
            max_bytes: self.max_bytes.min(HARD_MAX_BYTES),
            budget_ms: self.budget_ms.min(HARD_MAX_MS),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProfileConfig {
    pub use_egraph: bool,
    pub enable_n4: bool,
    pub budget: EGraphBudget,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Ord, PartialOrd)]
pub struct Assumptions {
    pub labels: BTreeSet<String>,
}

impl Assumptions {
    pub fn insert(&mut self, label: impl Into<String>) {
        self.labels.insert(label.into());
    }

    pub fn contains(&self, label: &str) -> bool {
        self.labels.contains(label)
    }

    pub fn is_empty(&self) -> bool {
        self.labels.is_empty()
    }

    pub fn len(&self) -> usize {
        self.labels.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = &String> {
        self.labels.iter()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EGraphVerdict {
    Proved,
    Indeterminate,
    BudgetExhausted,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EGraphTelemetry {
    pub elapsed_us: u64,
    pub peak_bytes: u64,
    pub enodes_used: usize,
    pub iters: usize,
    pub witness_verified: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EGraphEquivalence {
    pub verdict: EGraphVerdict,
    pub witnesses: Vec<RewriteWitness>,
    pub assumptions: Assumptions,
    pub telemetry: EGraphTelemetry,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Sort {
    Bool,
    Int,
}

impl Sort {
    fn name(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Int => "int",
        }
    }

    fn from_atoms(types: &Knowledge<TypeSet>) -> Option<Self> {
        let Knowledge::Exact(types) = types else {
            return None;
        };
        if types.open || types.atoms.len() != 1 {
            return None;
        }
        match types.atoms[0].as_str() {
            "builtins.int" => Some(Self::Int),
            "builtins.bool" => Some(Self::Bool),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Op {
    ConstInt(String),
    ConstBool(bool),
    Var(u32, Sort),
    Add,
    Sub,
    Mul,
    Not,
    And,
    Or,
    Eq,
    Ne,
    Ite,
}

impl Op {
    fn name(&self) -> &'static str {
        match self {
            Self::ConstInt(_) => "int",
            Self::ConstBool(_) => "bool",
            Self::Var(..) => "var",
            Self::Add => "add",
            Self::Sub => "sub",
            Self::Mul => "mul",
            Self::Not => "not",
            Self::And => "and",
            Self::Or => "or",
            Self::Eq => "eq",
            Self::Ne => "ne",
            Self::Ite => "ite",
        }
    }
}

fn op_sort(op: &Op, children: &[Sort]) -> Option<Sort> {
    let arity = match op {
        Op::ConstInt(_) => 0,
        Op::ConstBool(_) => 0,
        Op::Var(_, _) => 0,
        Op::Not => 1,
        Op::Add | Op::Sub | Op::Mul | Op::And | Op::Or | Op::Eq | Op::Ne => 2,
        Op::Ite => 3,
    };
    if children.len() != arity {
        return None;
    }
    match op {
        Op::ConstInt(_) => Some(Sort::Int),
        Op::ConstBool(_) => Some(Sort::Bool),
        Op::Var(_, sort) => Some(*sort),
        Op::Add | Op::Sub | Op::Mul => {
            (children.iter().all(|sort| *sort == Sort::Int)).then_some(Sort::Int)
        }
        Op::Not => (children == [Sort::Bool]).then_some(Sort::Bool),
        Op::And | Op::Or => (children.iter().all(|sort| *sort == Sort::Bool)).then_some(Sort::Bool),
        Op::Eq | Op::Ne => (children[0] == children[1]).then_some(Sort::Bool),
        Op::Ite => (children[0] == Sort::Bool && children[1] == children[2]).then_some(children[1]),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TermExpr {
    op: Op,
    children: Vec<TermExpr>,
    sort: Sort,
}

impl TermExpr {
    fn make(op: Op, children: Vec<TermExpr>) -> Option<Self> {
        let sorts: Vec<_> = children.iter().map(|child| child.sort).collect();
        let sort = op_sort(&op, &sorts)?;
        Some(Self { op, children, sort })
    }

    fn int(value: &str) -> Self {
        Self {
            op: Op::ConstInt(value.to_owned()),
            children: Vec::new(),
            sort: Sort::Int,
        }
    }

    fn boolean(value: bool) -> Self {
        Self {
            op: Op::ConstBool(value),
            children: Vec::new(),
            sort: Sort::Bool,
        }
    }

    fn json(&self) -> Json {
        if self.children.is_empty() {
            return match &self.op {
                Op::ConstInt(value) => json!(["int", value]),
                Op::ConstBool(value) => json!(["bool", value]),
                Op::Var(index, sort) => json!(["var", index, sort.name()]),
                other => json!([other.name()]),
            };
        }
        let mut array = Vec::with_capacity(self.children.len() + 1);
        array.push(json!(self.op.name()));
        array.extend(self.children.iter().map(Self::json));
        Json::Array(array)
    }

    fn from_json(value: &Json) -> Option<Self> {
        let array = value.as_array()?;
        let tag = array.first()?.as_str()?;
        match tag {
            "int" => {
                if array.len() != 2 {
                    return None;
                }
                let text = array[1].as_str()?;
                canonical_int(text)?;
                Some(Self::int(text))
            }
            "bool" => {
                if array.len() != 2 {
                    return None;
                }
                Some(Self::boolean(array[1].as_bool()?))
            }
            "var" => {
                if array.len() != 3 {
                    return None;
                }
                let index = u32::try_from(array[1].as_u64()?).ok()?;
                let sort = match array[2].as_str()? {
                    "int" => Sort::Int,
                    "bool" => Sort::Bool,
                    _ => return None,
                };
                Self::make(Op::Var(index, sort), Vec::new())
            }
            name => {
                let op = match name {
                    "add" => Op::Add,
                    "sub" => Op::Sub,
                    "mul" => Op::Mul,
                    "not" => Op::Not,
                    "and" => Op::And,
                    "or" => Op::Or,
                    "eq" => Op::Eq,
                    "ne" => Op::Ne,
                    "ite" => Op::Ite,
                    _ => return None,
                };
                let children = array[1..]
                    .iter()
                    .map(Self::from_json)
                    .collect::<Option<Vec<_>>>()?;
                Self::make(op, children)
            }
        }
    }

    fn canonical_string(&self) -> String {
        crate::encode(&self.json())
    }
}

#[derive(Default)]
struct Tracker {
    bytes: usize,
    peak: usize,
    max_bytes: usize,
    exhausted: bool,
}

impl Tracker {
    fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            ..Self::default()
        }
    }

    fn charge(&mut self, bytes: usize) -> bool {
        if self.exhausted {
            return false;
        }
        let Some(next) = self.bytes.checked_add(bytes) else {
            self.exhausted = true;
            return false;
        };
        if next > self.max_bytes {
            self.exhausted = true;
            return false;
        }
        self.bytes = next;
        self.peak = self.peak.max(next);
        true
    }
}

#[derive(Debug)]
struct BudgetExhausted;

type EResult<T> = Result<T, BudgetExhausted>;

type TermId = usize;
type NodeId = usize;
type ClassId = usize;

#[derive(Clone, Debug)]
struct TermNode {
    op: Op,
    children: Vec<TermId>,
    sort: Sort,
    size: u32,
    depth: u32,
}

struct TermArena {
    nodes: Vec<TermNode>,
    intern: BTreeMap<(Op, Vec<TermId>), TermId>,
}

impl TermArena {
    fn new() -> Self {
        Self {
            nodes: Vec::new(),
            intern: BTreeMap::new(),
        }
    }

    fn intern(
        &mut self,
        op: Op,
        children: Vec<TermId>,
        tracker: &mut Tracker,
    ) -> EResult<(TermId, bool)> {
        let child_sorts: Vec<_> = children.iter().map(|id| self.nodes[*id].sort).collect();
        let sort = op_sort(&op, &child_sorts).ok_or(BudgetExhausted)?;
        let size = 1u32
            .checked_add(
                children
                    .iter()
                    .map(|id| self.nodes[*id].size)
                    .try_fold(0u32, u32::checked_add)
                    .ok_or(BudgetExhausted)?,
            )
            .ok_or(BudgetExhausted)?;
        let depth = 1u32
            .checked_add(
                children
                    .iter()
                    .map(|id| self.nodes[*id].depth)
                    .max()
                    .unwrap_or(0),
            )
            .ok_or(BudgetExhausted)?;
        let key = (op.clone(), children.clone());
        if let Some(&id) = self.intern.get(&key) {
            return Ok((id, false));
        }
        let bytes = std::mem::size_of::<TermNode>()
            + children.len() * std::mem::size_of::<TermId>()
            + std::mem::size_of::<(Op, Vec<TermId>, TermId)>()
            + 48;
        if !tracker.charge(bytes) {
            return Err(BudgetExhausted);
        }
        let id = self.nodes.len();
        self.nodes.push(TermNode {
            op,
            children,
            sort,
            size,
            depth,
        });
        self.intern.insert(key, id);
        Ok((id, true))
    }

    fn expr(&self, root: TermId) -> TermExpr {
        fn build(arena: &TermArena, id: TermId, memo: &mut BTreeMap<TermId, TermExpr>) -> TermExpr {
            if let Some(term) = memo.get(&id) {
                return term.clone();
            }
            let node = &arena.nodes[id];
            let children = node
                .children
                .iter()
                .map(|child| build(arena, *child, memo))
                .collect();
            let term = TermExpr {
                op: node.op.clone(),
                children,
                sort: node.sort,
            };
            memo.insert(id, term.clone());
            term
        }
        build(self, root, &mut BTreeMap::new())
    }

    fn canonical_string(&self, root: TermId) -> String {
        self.expr(root).canonical_string()
    }

    fn size_depth(&self, root: TermId) -> (u32, u32) {
        let node = &self.nodes[root];
        (node.size, node.depth)
    }
}

#[derive(Clone, Debug)]
struct ENode {
    op: Op,
    children: Vec<ClassId>,
    class: ClassId,
}

#[derive(Clone, Debug)]
enum ProofJust {
    Rewrite {
        rule_id: &'static str,
        assumptions: Vec<String>,
        guards: BTreeMap<String, Json>,
    },
    Congruence {
        child_pairs: Vec<(TermId, TermId)>,
    },
}

#[derive(Clone, Debug)]
struct ProofEdge {
    a: TermId,
    b: TermId,
    just: ProofJust,
}

/// Oriented proof forest: every union records the theory rule, its guards
/// and assumptions; congruence merges record the child equalities.
type ProofForest = Vec<ProofEdge>;

#[derive(Clone, Debug)]
enum Pattern {
    Var(&'static str, Option<Sort>),
    ConstInt(&'static str),
    ConstBool(bool),
    Node(Op, Vec<Pattern>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RuleLevel {
    N3,
    N4,
}

struct Rule {
    id: &'static str,
    level: RuleLevel,
    lhs: Pattern,
    rhs: Pattern,
}

fn pvar(name: &'static str) -> Pattern {
    Pattern::Var(name, None)
}

fn pvar_sort(name: &'static str, sort: Sort) -> Pattern {
    Pattern::Var(name, Some(sort))
}

fn pnode(op: Op, args: Vec<Pattern>) -> Pattern {
    Pattern::Node(op, args)
}

fn p0() -> Pattern {
    Pattern::ConstInt("0")
}

fn p1() -> Pattern {
    Pattern::ConstInt("1")
}

fn p2() -> Pattern {
    Pattern::ConstInt("2")
}

fn ptrue() -> Pattern {
    Pattern::ConstBool(true)
}

fn pfalse() -> Pattern {
    Pattern::ConstBool(false)
}

fn rules() -> Vec<Rule> {
    let mut list = Vec::new();
    let mut n3 = |id, lhs, rhs| {
        list.push(Rule {
            id,
            level: RuleLevel::N3,
            lhs,
            rhs,
        });
    };
    n3(
        "n3.egraph.add-comm",
        pnode(Op::Add, vec![pvar("x"), pvar("y")]),
        pnode(Op::Add, vec![pvar("y"), pvar("x")]),
    );
    n3(
        "n3.egraph.add-assoc-right",
        pnode(
            Op::Add,
            vec![pnode(Op::Add, vec![pvar("x"), pvar("y")]), pvar("z")],
        ),
        pnode(
            Op::Add,
            vec![pvar("x"), pnode(Op::Add, vec![pvar("y"), pvar("z")])],
        ),
    );
    n3(
        "n3.egraph.add-assoc-left",
        pnode(
            Op::Add,
            vec![pvar("x"), pnode(Op::Add, vec![pvar("y"), pvar("z")])],
        ),
        pnode(
            Op::Add,
            vec![pnode(Op::Add, vec![pvar("x"), pvar("y")]), pvar("z")],
        ),
    );
    n3(
        "n3.egraph.add-zero-right",
        pnode(Op::Add, vec![pvar("x"), p0()]),
        pvar("x"),
    );
    n3(
        "n3.egraph.add-zero-left",
        pnode(Op::Add, vec![p0(), pvar("x")]),
        pvar("x"),
    );
    n3(
        "n3.egraph.sub-zero",
        pnode(Op::Sub, vec![pvar("x"), p0()]),
        pvar("x"),
    );
    n3(
        "n3.egraph.mul-comm",
        pnode(Op::Mul, vec![pvar("x"), pvar("y")]),
        pnode(Op::Mul, vec![pvar("y"), pvar("x")]),
    );
    n3(
        "n3.egraph.mul-assoc-right",
        pnode(
            Op::Mul,
            vec![pnode(Op::Mul, vec![pvar("x"), pvar("y")]), pvar("z")],
        ),
        pnode(
            Op::Mul,
            vec![pvar("x"), pnode(Op::Mul, vec![pvar("y"), pvar("z")])],
        ),
    );
    n3(
        "n3.egraph.mul-assoc-left",
        pnode(
            Op::Mul,
            vec![pvar("x"), pnode(Op::Mul, vec![pvar("y"), pvar("z")])],
        ),
        pnode(
            Op::Mul,
            vec![pnode(Op::Mul, vec![pvar("x"), pvar("y")]), pvar("z")],
        ),
    );
    n3(
        "n3.egraph.mul-one-right",
        pnode(Op::Mul, vec![pvar("x"), p1()]),
        pvar("x"),
    );
    n3(
        "n3.egraph.mul-one-left",
        pnode(Op::Mul, vec![p1(), pvar("x")]),
        pvar("x"),
    );
    n3(
        "n3.egraph.mul-zero-right",
        pnode(Op::Mul, vec![pvar("x"), p0()]),
        p0(),
    );
    n3(
        "n3.egraph.mul-zero-left",
        pnode(Op::Mul, vec![p0(), pvar("x")]),
        p0(),
    );
    n3(
        "n3.egraph.not-not",
        pnode(
            Op::Not,
            vec![pnode(Op::Not, vec![pvar_sort("x", Sort::Bool)])],
        ),
        pvar_sort("x", Sort::Bool),
    );
    n3(
        "n3.egraph.demorgan-and",
        pnode(
            Op::Not,
            vec![pnode(
                Op::And,
                vec![pvar_sort("x", Sort::Bool), pvar_sort("y", Sort::Bool)],
            )],
        ),
        pnode(
            Op::Or,
            vec![
                pnode(Op::Not, vec![pvar_sort("x", Sort::Bool)]),
                pnode(Op::Not, vec![pvar_sort("y", Sort::Bool)]),
            ],
        ),
    );
    n3(
        "n3.egraph.demorgan-and-rev",
        pnode(
            Op::Or,
            vec![
                pnode(Op::Not, vec![pvar_sort("x", Sort::Bool)]),
                pnode(Op::Not, vec![pvar_sort("y", Sort::Bool)]),
            ],
        ),
        pnode(
            Op::Not,
            vec![pnode(
                Op::And,
                vec![pvar_sort("x", Sort::Bool), pvar_sort("y", Sort::Bool)],
            )],
        ),
    );
    n3(
        "n3.egraph.demorgan-or",
        pnode(
            Op::Not,
            vec![pnode(
                Op::Or,
                vec![pvar_sort("x", Sort::Bool), pvar_sort("y", Sort::Bool)],
            )],
        ),
        pnode(
            Op::And,
            vec![
                pnode(Op::Not, vec![pvar_sort("x", Sort::Bool)]),
                pnode(Op::Not, vec![pvar_sort("y", Sort::Bool)]),
            ],
        ),
    );
    n3(
        "n3.egraph.demorgan-or-rev",
        pnode(
            Op::And,
            vec![
                pnode(Op::Not, vec![pvar_sort("x", Sort::Bool)]),
                pnode(Op::Not, vec![pvar_sort("y", Sort::Bool)]),
            ],
        ),
        pnode(
            Op::Not,
            vec![pnode(
                Op::Or,
                vec![pvar_sort("x", Sort::Bool), pvar_sort("y", Sort::Bool)],
            )],
        ),
    );
    n3(
        "n3.egraph.and-comm",
        pnode(
            Op::And,
            vec![pvar_sort("x", Sort::Bool), pvar_sort("y", Sort::Bool)],
        ),
        pnode(
            Op::And,
            vec![pvar_sort("y", Sort::Bool), pvar_sort("x", Sort::Bool)],
        ),
    );
    n3(
        "n3.egraph.and-assoc-right",
        pnode(
            Op::And,
            vec![
                pnode(
                    Op::And,
                    vec![pvar_sort("x", Sort::Bool), pvar_sort("y", Sort::Bool)],
                ),
                pvar_sort("z", Sort::Bool),
            ],
        ),
        pnode(
            Op::And,
            vec![
                pvar_sort("x", Sort::Bool),
                pnode(
                    Op::And,
                    vec![pvar_sort("y", Sort::Bool), pvar_sort("z", Sort::Bool)],
                ),
            ],
        ),
    );
    n3(
        "n3.egraph.and-assoc-left",
        pnode(
            Op::And,
            vec![
                pvar_sort("x", Sort::Bool),
                pnode(
                    Op::And,
                    vec![pvar_sort("y", Sort::Bool), pvar_sort("z", Sort::Bool)],
                ),
            ],
        ),
        pnode(
            Op::And,
            vec![
                pnode(
                    Op::And,
                    vec![pvar_sort("x", Sort::Bool), pvar_sort("y", Sort::Bool)],
                ),
                pvar_sort("z", Sort::Bool),
            ],
        ),
    );
    n3(
        "n3.egraph.or-comm",
        pnode(
            Op::Or,
            vec![pvar_sort("x", Sort::Bool), pvar_sort("y", Sort::Bool)],
        ),
        pnode(
            Op::Or,
            vec![pvar_sort("y", Sort::Bool), pvar_sort("x", Sort::Bool)],
        ),
    );
    n3(
        "n3.egraph.or-assoc-right",
        pnode(
            Op::Or,
            vec![
                pnode(
                    Op::Or,
                    vec![pvar_sort("x", Sort::Bool), pvar_sort("y", Sort::Bool)],
                ),
                pvar_sort("z", Sort::Bool),
            ],
        ),
        pnode(
            Op::Or,
            vec![
                pvar_sort("x", Sort::Bool),
                pnode(
                    Op::Or,
                    vec![pvar_sort("y", Sort::Bool), pvar_sort("z", Sort::Bool)],
                ),
            ],
        ),
    );
    n3(
        "n3.egraph.or-assoc-left",
        pnode(
            Op::Or,
            vec![
                pvar_sort("x", Sort::Bool),
                pnode(
                    Op::Or,
                    vec![pvar_sort("y", Sort::Bool), pvar_sort("z", Sort::Bool)],
                ),
            ],
        ),
        pnode(
            Op::Or,
            vec![
                pnode(
                    Op::Or,
                    vec![pvar_sort("x", Sort::Bool), pvar_sort("y", Sort::Bool)],
                ),
                pvar_sort("z", Sort::Bool),
            ],
        ),
    );
    n3(
        "n3.egraph.and-true",
        pnode(Op::And, vec![pvar_sort("x", Sort::Bool), ptrue()]),
        pvar_sort("x", Sort::Bool),
    );
    n3(
        "n3.egraph.and-false",
        pnode(Op::And, vec![pvar_sort("x", Sort::Bool), pfalse()]),
        pfalse(),
    );
    n3(
        "n3.egraph.or-false",
        pnode(Op::Or, vec![pvar_sort("x", Sort::Bool), pfalse()]),
        pvar_sort("x", Sort::Bool),
    );
    n3(
        "n3.egraph.or-true",
        pnode(Op::Or, vec![pvar_sort("x", Sort::Bool), ptrue()]),
        ptrue(),
    );
    n3(
        "n3.egraph.eq-comm",
        pnode(Op::Eq, vec![pvar("x"), pvar("y")]),
        pnode(Op::Eq, vec![pvar("y"), pvar("x")]),
    );
    n3(
        "n3.egraph.ne-comm",
        pnode(Op::Ne, vec![pvar("x"), pvar("y")]),
        pnode(Op::Ne, vec![pvar("y"), pvar("x")]),
    );
    n3(
        "n3.egraph.eq-assoc-right",
        pnode(
            Op::Eq,
            vec![
                pnode(
                    Op::Eq,
                    vec![pvar_sort("x", Sort::Bool), pvar_sort("y", Sort::Bool)],
                ),
                pvar_sort("z", Sort::Bool),
            ],
        ),
        pnode(
            Op::Eq,
            vec![
                pvar_sort("x", Sort::Bool),
                pnode(
                    Op::Eq,
                    vec![pvar_sort("y", Sort::Bool), pvar_sort("z", Sort::Bool)],
                ),
            ],
        ),
    );
    n3(
        "n3.egraph.eq-assoc-left",
        pnode(
            Op::Eq,
            vec![
                pvar_sort("x", Sort::Bool),
                pnode(
                    Op::Eq,
                    vec![pvar_sort("y", Sort::Bool), pvar_sort("z", Sort::Bool)],
                ),
            ],
        ),
        pnode(
            Op::Eq,
            vec![
                pnode(
                    Op::Eq,
                    vec![pvar_sort("x", Sort::Bool), pvar_sort("y", Sort::Bool)],
                ),
                pvar_sort("z", Sort::Bool),
            ],
        ),
    );
    n3(
        "n3.egraph.ne-assoc-right",
        pnode(
            Op::Ne,
            vec![
                pnode(
                    Op::Ne,
                    vec![pvar_sort("x", Sort::Bool), pvar_sort("y", Sort::Bool)],
                ),
                pvar_sort("z", Sort::Bool),
            ],
        ),
        pnode(
            Op::Ne,
            vec![
                pvar_sort("x", Sort::Bool),
                pnode(
                    Op::Ne,
                    vec![pvar_sort("y", Sort::Bool), pvar_sort("z", Sort::Bool)],
                ),
            ],
        ),
    );
    n3(
        "n3.egraph.ne-assoc-left",
        pnode(
            Op::Ne,
            vec![
                pvar_sort("x", Sort::Bool),
                pnode(
                    Op::Ne,
                    vec![pvar_sort("y", Sort::Bool), pvar_sort("z", Sort::Bool)],
                ),
            ],
        ),
        pnode(
            Op::Ne,
            vec![
                pnode(
                    Op::Ne,
                    vec![pvar_sort("x", Sort::Bool), pvar_sort("y", Sort::Bool)],
                ),
                pvar_sort("z", Sort::Bool),
            ],
        ),
    );
    n3(
        "n3.egraph.ite-branch-inversion",
        pnode(
            Op::Ite,
            vec![
                pnode(Op::Not, vec![pvar_sort("c", Sort::Bool)]),
                pvar("a"),
                pvar("b"),
            ],
        ),
        pnode(
            Op::Ite,
            vec![pvar_sort("c", Sort::Bool), pvar("b"), pvar("a")],
        ),
    );
    n3(
        "n3.egraph.ite-bool-and",
        pnode(
            Op::Ite,
            vec![
                pvar_sort("c", Sort::Bool),
                pvar_sort("b", Sort::Bool),
                pvar_sort("c", Sort::Bool),
            ],
        ),
        pnode(
            Op::And,
            vec![pvar_sort("c", Sort::Bool), pvar_sort("b", Sort::Bool)],
        ),
    );
    n3(
        "n3.egraph.ite-bool-or",
        pnode(
            Op::Ite,
            vec![
                pvar_sort("c", Sort::Bool),
                pvar_sort("c", Sort::Bool),
                pvar_sort("b", Sort::Bool),
            ],
        ),
        pnode(
            Op::Or,
            vec![pvar_sort("c", Sort::Bool), pvar_sort("b", Sort::Bool)],
        ),
    );
    n3(
        "n3.egraph.ite-true",
        pnode(Op::Ite, vec![ptrue(), pvar("a"), pvar("b")]),
        pvar("a"),
    );
    n3(
        "n3.egraph.ite-false",
        pnode(Op::Ite, vec![pfalse(), pvar("a"), pvar("b")]),
        pvar("b"),
    );
    let mut n4 = |id, lhs, rhs| {
        list.push(Rule {
            id,
            level: RuleLevel::N4,
            lhs,
            rhs,
        });
    };
    n4(
        "n4.egraph.distributivity-right",
        pnode(
            Op::Mul,
            vec![pnode(Op::Add, vec![pvar("a"), pvar("b")]), pvar("c")],
        ),
        pnode(
            Op::Add,
            vec![
                pnode(Op::Mul, vec![pvar("a"), pvar("c")]),
                pnode(Op::Mul, vec![pvar("b"), pvar("c")]),
            ],
        ),
    );
    n4(
        "n4.egraph.distributivity-left",
        pnode(
            Op::Mul,
            vec![pvar("c"), pnode(Op::Add, vec![pvar("a"), pvar("b")])],
        ),
        pnode(
            Op::Add,
            vec![
                pnode(Op::Mul, vec![pvar("c"), pvar("a")]),
                pnode(Op::Mul, vec![pvar("c"), pvar("b")]),
            ],
        ),
    );
    n4(
        "n4.egraph.factorization-right",
        pnode(
            Op::Add,
            vec![
                pnode(Op::Mul, vec![pvar("a"), pvar("c")]),
                pnode(Op::Mul, vec![pvar("b"), pvar("c")]),
            ],
        ),
        pnode(
            Op::Mul,
            vec![pnode(Op::Add, vec![pvar("a"), pvar("b")]), pvar("c")],
        ),
    );
    n4(
        "n4.egraph.factorization-left",
        pnode(
            Op::Add,
            vec![
                pnode(Op::Mul, vec![pvar("c"), pvar("a")]),
                pnode(Op::Mul, vec![pvar("c"), pvar("b")]),
            ],
        ),
        pnode(
            Op::Mul,
            vec![pvar("c"), pnode(Op::Add, vec![pvar("a"), pvar("b")])],
        ),
    );
    n4(
        "n4.egraph.factorization-mixed",
        pnode(
            Op::Add,
            vec![
                pnode(Op::Mul, vec![pvar("a"), pvar("c")]),
                pnode(Op::Mul, vec![pvar("c"), pvar("b")]),
            ],
        ),
        pnode(
            Op::Mul,
            vec![pnode(Op::Add, vec![pvar("a"), pvar("b")]), pvar("c")],
        ),
    );
    n4(
        "n4.egraph.mul-two-right",
        pnode(Op::Mul, vec![pvar("x"), p2()]),
        pnode(Op::Add, vec![pvar("x"), pvar("x")]),
    );
    n4(
        "n4.egraph.mul-two-left",
        pnode(Op::Mul, vec![p2(), pvar("x")]),
        pnode(Op::Add, vec![pvar("x"), pvar("x")]),
    );
    n4(
        "n4.egraph.add-self",
        pnode(Op::Add, vec![pvar("x"), pvar("x")]),
        pnode(Op::Mul, vec![pvar("x"), p2()]),
    );
    n4(
        "n4.egraph.sub-self",
        pnode(Op::Sub, vec![pvar("x"), pvar("x")]),
        p0(),
    );
    list
}

#[derive(Clone)]
struct MatchState {
    examined: usize,
    limit_hit: bool,
    timed_out: bool,
    deadline: Instant,
}

impl MatchState {
    fn new(deadline: Instant) -> Self {
        Self {
            examined: 0,
            limit_hit: false,
            timed_out: false,
            deadline,
        }
    }

    fn tick(&mut self) -> bool {
        self.examined += 1;
        if self.examined >= MAX_MATCH_SUBSTITUTIONS {
            self.limit_hit = true;
            return false;
        }
        if self.examined.is_multiple_of(64) && Instant::now() > self.deadline {
            self.timed_out = true;
            return false;
        }
        true
    }
}

struct EGraph {
    parent: Vec<ClassId>,
    members: Vec<BTreeSet<NodeId>>,
    class_sort: Vec<Sort>,
    class_term: Vec<Option<TermId>>,
    nodes: Vec<ENode>,
    node_term: Vec<Option<TermId>>,
    hashcons: BTreeMap<(Op, Vec<ClassId>), NodeId>,
    arena: TermArena,
    term_class: Vec<Option<ClassId>>,
    proof_forest: ProofForest,
    tracker: Tracker,
    budget: EGraphBudget,
    deadline: Instant,
    /// Rule ids (including `n3.egraph.fold-const`) the verified laws permit.
    allowed: BTreeSet<&'static str>,
}

/// E-graph rule ids authorized by `laws` (see `laws::norm::law_key`).
fn allowed_rules(laws: &LawSet) -> BTreeSet<&'static str> {
    rules()
        .iter()
        .map(|rule| rule.id)
        .chain([FOLD_CONST])
        .filter(|id| permits_rule(laws, id))
        .collect()
}

const FOLD_CONST: &str = "n3.egraph.fold-const";

impl EGraph {
    fn new(budget: EGraphBudget, deadline: Instant, laws: &LawSet) -> Self {
        Self {
            parent: Vec::new(),
            members: Vec::new(),
            class_sort: Vec::new(),
            class_term: Vec::new(),
            nodes: Vec::new(),
            node_term: Vec::new(),
            hashcons: BTreeMap::new(),
            arena: TermArena::new(),
            term_class: Vec::new(),
            proof_forest: ProofForest::new(),
            tracker: Tracker::new(budget.max_bytes),
            budget,
            deadline,
            allowed: allowed_rules(laws),
        }
    }

    fn find(&self, mut class: ClassId) -> ClassId {
        while self.parent[class] != class {
            class = self.parent[class];
        }
        class
    }

    fn charge(&mut self, bytes: usize) -> EResult<()> {
        if self.tracker.charge(bytes) {
            Ok(())
        } else {
            Err(BudgetExhausted)
        }
    }

    fn check_time(&mut self) -> EResult<()> {
        if Instant::now() > self.deadline {
            self.tracker.exhausted = true;
            Err(BudgetExhausted)
        } else {
            Ok(())
        }
    }

    fn add_proof_edge(&mut self, a: TermId, b: TermId, just: ProofJust) -> EResult<()> {
        let bytes = std::mem::size_of::<ProofEdge>()
            + match &just {
                ProofJust::Rewrite {
                    assumptions,
                    guards,
                    ..
                } => assumptions.iter().map(String::len).sum::<usize>() + guards.len() * 64 + 64,
                ProofJust::Congruence { child_pairs } => child_pairs.len() * 24 + 32,
            };
        self.charge(bytes)?;
        self.proof_forest.push(ProofEdge { a, b, just });
        Ok(())
    }

    fn union_roots(&mut self, left: ClassId, right: ClassId) -> EResult<ClassId> {
        let r1 = self.find(left);
        let r2 = self.find(right);
        if r1 == r2 {
            return Ok(r1);
        }
        if self.class_sort[r1] != self.class_sort[r2] {
            return Err(BudgetExhausted);
        }
        let (keep, drop) = if r1 < r2 { (r1, r2) } else { (r2, r1) };
        let keep_members = std::mem::take(&mut self.members[keep]);
        let drop_members = std::mem::take(&mut self.members[drop]);
        let count = drop_members.len();
        self.charge(count * std::mem::size_of::<NodeId>() + 16)?;
        let mut merged = keep_members;
        merged.extend(drop_members);
        self.members[keep] = merged;
        self.parent[drop] = keep;
        let keep_term = self.class_term[keep].or(self.class_term[drop]);
        self.class_term[keep] = keep_term;
        self.class_term[drop] = None;
        Ok(keep)
    }

    fn register_term(&mut self, term: TermId, node_id: NodeId, class: ClassId) -> EResult<ClassId> {
        let root = self.find(class);
        if let Some(Some(old)) = self.term_class.get(term).copied() {
            let old_root = self.find(old);
            if old_root != root {
                // The same concrete term was interned for a newly congruent node.
                let keep = self.union_roots(old_root, root)?;
                if self.class_term[keep].is_none() {
                    self.class_term[keep] = Some(term);
                }
                self.term_class[term] = Some(keep);
            } else {
                self.term_class[term] = Some(root);
            }
        } else {
            if self.term_class.len() <= term {
                self.term_class.resize(term + 1, None);
            }
            self.term_class[term] = Some(root);
        }
        let root = self.find(root);
        if self.node_term[node_id].is_none() {
            self.node_term[node_id] = Some(term);
        }
        match self.class_term[root] {
            None => {
                self.class_term[root] = Some(term);
                Ok(root)
            }
            Some(existing) if existing == term => Ok(root),
            Some(_) => {
                let other = self.node_term[node_id].unwrap_or(term);
                if other != term {
                    let left_children = self.arena.nodes[term].children.clone();
                    let right_children = self.arena.nodes[other].children.clone();
                    if left_children.len() != right_children.len() {
                        return Err(BudgetExhausted);
                    }
                    let pairs: Vec<_> = left_children.into_iter().zip(right_children).collect();
                    self.add_proof_edge(term, other, ProofJust::Congruence { child_pairs: pairs })?;
                }
                Ok(root)
            }
        }
    }

    fn intern_op(
        &mut self,
        op: Op,
        child_pairs: Vec<(ClassId, TermId)>,
    ) -> EResult<(ClassId, TermId)> {
        let child_classes: Vec<ClassId> = child_pairs
            .iter()
            .map(|(class, _)| self.find(*class))
            .collect();
        let child_terms: Vec<TermId> = child_pairs.iter().map(|(_, term)| *term).collect();
        let child_sorts: Vec<_> = child_classes
            .iter()
            .map(|class| self.class_sort[*class])
            .collect();
        let sort = op_sort(&op, &child_sorts).ok_or(BudgetExhausted)?;
        let (term, is_new_term) = self
            .arena
            .intern(op.clone(), child_terms, &mut self.tracker)?;
        if is_new_term {
            self.term_class.push(None);
        }
        let key = (op.clone(), child_classes.clone());
        if let Some(&node_id) = self.hashcons.get(&key) {
            let class = self.find(self.nodes[node_id].class);
            let class = self.register_term(term, node_id, class)?;
            return Ok((class, term));
        }
        if self.nodes.len() >= self.budget.max_enodes {
            self.tracker.exhausted = true;
            return Err(BudgetExhausted);
        }
        self.charge(std::mem::size_of::<ENode>() + child_classes.len() * 8 + 128)?;
        let class = self.parent.len();
        let node_id = self.nodes.len();
        self.parent.push(class);
        self.members.push(BTreeSet::from([node_id]));
        self.class_sort.push(sort);
        self.class_term.push(None);
        self.nodes.push(ENode {
            op,
            children: child_classes.clone(),
            class,
        });
        self.node_term.push(None);
        self.hashcons.insert(key, node_id);
        let class = self.register_term(term, node_id, class)?;
        Ok((class, term))
    }

    fn add_const_int(&mut self, value: &str) -> EResult<(ClassId, TermId)> {
        self.intern_op(Op::ConstInt(value.to_owned()), Vec::new())
    }

    fn add_const_bool(&mut self, value: bool) -> EResult<(ClassId, TermId)> {
        self.intern_op(Op::ConstBool(value), Vec::new())
    }

    fn rebuild(&mut self) -> EResult<bool> {
        let mut any = false;
        loop {
            self.check_time()?;
            let mut hashcons: BTreeMap<(Op, Vec<ClassId>), NodeId> = BTreeMap::new();
            let mut changed = false;
            let mut merges = Vec::new();
            for node_id in 0..self.nodes.len() {
                let op = self.nodes[node_id].op.clone();
                let children: Vec<ClassId> = self.nodes[node_id]
                    .children
                    .iter()
                    .map(|child| self.find(*child))
                    .collect();
                let key = (op, children);
                if let Some(&other) = hashcons.get(&key) {
                    let c1 = self.find(self.nodes[node_id].class);
                    let c2 = self.find(self.nodes[other].class);
                    if c1 != c2 {
                        merges.push((node_id, other, c1, c2));
                        changed = true;
                    }
                } else {
                    hashcons.insert(key, node_id);
                }
            }
            self.charge(hashcons.len() * 96)?;
            self.hashcons = hashcons;
            for (node_id, other, c1, c2) in merges {
                let t1 = self.node_term[node_id].ok_or(BudgetExhausted)?;
                let t2 = self.node_term[other].ok_or(BudgetExhausted)?;
                let left_children = self.arena.nodes[t1].children.clone();
                let right_children = self.arena.nodes[t2].children.clone();
                if left_children.len() != right_children.len() {
                    return Err(BudgetExhausted);
                }
                let pairs: Vec<_> = left_children.into_iter().zip(right_children).collect();
                self.add_proof_edge(t1, t2, ProofJust::Congruence { child_pairs: pairs })?;
                let r1 = self.find(c1);
                let r2 = self.find(c2);
                if r1 != r2 {
                    let keep = self.union_roots(r1, r2)?;
                    if self.class_term[keep].is_none() {
                        self.class_term[keep] = self.class_term[r1].or(self.class_term[r2]);
                    }
                    any = true;
                }
            }
            if !changed {
                break;
            }
        }
        Ok(any)
    }

    fn match_pattern(
        &self,
        pattern: &Pattern,
        class: ClassId,
        subst: &BTreeMap<&'static str, ClassId>,
        out: &mut Vec<BTreeMap<&'static str, ClassId>>,
        state: &mut MatchState,
    ) {
        if state.timed_out || state.limit_hit || out.len() >= MAX_MATCH_SUBSTITUTIONS {
            return;
        }
        if !state.tick() {
            return;
        }
        let root = self.find(class);
        match pattern {
            Pattern::Var(name, sort) => {
                if let Some(sort) = sort {
                    if self.class_sort[root] != *sort {
                        return;
                    }
                }
                if let Some(&bound) = subst.get(name) {
                    if self.find(bound) == root {
                        out.push(subst.clone());
                    }
                } else {
                    let mut next = subst.clone();
                    next.insert(name, root);
                    out.push(next);
                }
            }
            Pattern::ConstInt(value) => {
                let wanted = Op::ConstInt((*value).to_owned());
                if self.members[root]
                    .iter()
                    .any(|node| self.nodes[*node].op == wanted)
                {
                    out.push(subst.clone());
                }
            }
            Pattern::ConstBool(value) => {
                let wanted = Op::ConstBool(*value);
                if self.members[root]
                    .iter()
                    .any(|node| self.nodes[*node].op == wanted)
                {
                    out.push(subst.clone());
                }
            }
            Pattern::Node(op, children) => {
                for &node_id in &self.members[root] {
                    if state.timed_out || state.limit_hit {
                        return;
                    }
                    let node = &self.nodes[node_id];
                    if &node.op != op || node.children.len() != children.len() {
                        continue;
                    }
                    if node.children.iter().any(|child| self.find(*child) == root) {
                        // Cyclic e-nodes created by contraction rules (for
                        // example 0 merged with a*0) would otherwise let AC
                        // rules grow an infinite family of nested terms.
                        continue;
                    }
                    let mut partial = vec![subst.clone()];
                    let mut failed = false;
                    for (child_pattern, child_class) in children.iter().zip(&node.children) {
                        let mut next = Vec::new();
                        for binding in &partial {
                            self.match_pattern(
                                child_pattern,
                                *child_class,
                                binding,
                                &mut next,
                                state,
                            );
                            if next.len() >= MAX_MATCH_SUBSTITUTIONS || state.timed_out {
                                state.limit_hit = true;
                                break;
                            }
                        }
                        if next.is_empty() {
                            failed = true;
                            break;
                        }
                        partial = next;
                    }
                    if failed {
                        continue;
                    }
                    for binding in partial {
                        if out.len() >= MAX_MATCH_SUBSTITUTIONS {
                            state.limit_hit = true;
                            return;
                        }
                        out.push(binding);
                    }
                }
            }
        }
    }

    fn instantiate(
        &mut self,
        pattern: &Pattern,
        subst: &BTreeMap<&'static str, ClassId>,
    ) -> EResult<(ClassId, TermId)> {
        match pattern {
            Pattern::Var(name, _) => {
                let class = self.find(*subst.get(name).ok_or(BudgetExhausted)?);
                let term = self.class_term[class].ok_or(BudgetExhausted)?;
                Ok((class, term))
            }
            Pattern::ConstInt(value) => self.add_const_int(value),
            Pattern::ConstBool(value) => self.add_const_bool(*value),
            Pattern::Node(op, children) => {
                let mut pairs = Vec::with_capacity(children.len());
                for child in children {
                    pairs.push(self.intern_instantiated(child, subst)?);
                }
                self.intern_op(op.clone(), pairs)
            }
        }
    }

    fn intern_instantiated(
        &mut self,
        pattern: &Pattern,
        subst: &BTreeMap<&'static str, ClassId>,
    ) -> EResult<(ClassId, TermId)> {
        self.instantiate(pattern, subst)
    }

    fn const_of_class(&self, class: ClassId) -> Option<Op> {
        let root = self.find(class);
        self.members[root]
            .iter()
            .find_map(|node| match &self.nodes[*node].op {
                op @ (Op::ConstInt(_) | Op::ConstBool(_)) => Some(op.clone()),
                _ => None,
            })
    }

    fn eval_const_op(&self, op: &Op, values: &[Op]) -> Option<Op> {
        match (op, values) {
            (Op::Not, [Op::ConstBool(value)]) => Some(Op::ConstBool(!*value)),
            (Op::And, [Op::ConstBool(a), Op::ConstBool(b)]) => Some(Op::ConstBool(*a && *b)),
            (Op::Or, [Op::ConstBool(a), Op::ConstBool(b)]) => Some(Op::ConstBool(*a || *b)),
            (Op::Eq, [Op::ConstBool(a), Op::ConstBool(b)]) => Some(Op::ConstBool(a == b)),
            (Op::Ne, [Op::ConstBool(a), Op::ConstBool(b)]) => Some(Op::ConstBool(a != b)),
            (Op::Eq, [Op::ConstInt(a), Op::ConstInt(b)]) => {
                Some(Op::ConstBool(canonical_int(a)? == canonical_int(b)?))
            }
            (Op::Ne, [Op::ConstInt(a), Op::ConstInt(b)]) => {
                Some(Op::ConstBool(canonical_int(a)? != canonical_int(b)?))
            }
            (Op::Add, [Op::ConstInt(a), Op::ConstInt(b)]) => {
                let result = canonical_int(a)?.checked_add(canonical_int(b)?)?;
                Some(Op::ConstInt(result.to_string()))
            }
            (Op::Sub, [Op::ConstInt(a), Op::ConstInt(b)]) => {
                let result = canonical_int(a)?.checked_sub(canonical_int(b)?)?;
                Some(Op::ConstInt(result.to_string()))
            }
            (Op::Mul, [Op::ConstInt(a), Op::ConstInt(b)]) => {
                let result = canonical_int(a)?.checked_mul(canonical_int(b)?)?;
                Some(Op::ConstInt(result.to_string()))
            }
            _ => None,
        }
    }

    fn insert_term_expr(&mut self, term: &TermExpr) -> EResult<(ClassId, TermId)> {
        let mut pairs = Vec::with_capacity(term.children.len());
        for child in &term.children {
            pairs.push(self.insert_term_expr(child)?);
        }
        self.intern_op(term.op.clone(), pairs)
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_rewrite(
        &mut self,
        root_class: ClassId,
        lhs_pattern: &Pattern,
        rhs_pattern: &Pattern,
        subst: &BTreeMap<&'static str, ClassId>,
        rule_id: &'static str,
        assumptions: Vec<String>,
        guards: BTreeMap<String, Json>,
        target: Option<(ClassId, ClassId)>,
    ) -> EResult<(bool, bool)> {
        self.check_time()?;
        let (_, lhs_term) = self.instantiate(lhs_pattern, subst)?;
        let (rhs_class, rhs_term) = self.instantiate(rhs_pattern, subst)?;
        let root = self.find(root_class);
        let target_rhs = self.find(rhs_class);
        if root == target_rhs {
            return Ok((false, false));
        }
        self.add_proof_edge(
            lhs_term,
            rhs_term,
            ProofJust::Rewrite {
                rule_id,
                assumptions,
                guards,
            },
        )?;
        self.union_roots(root, target_rhs)?;
        let reached = target
            .is_some_and(|(left_root, right_root)| self.find(left_root) == self.find(right_root));
        Ok((true, reached))
    }

    fn apply_fold(&mut self, op: &Op, child_consts: Vec<Op>, result: &Op) -> EResult<()> {
        let mut pairs = Vec::with_capacity(child_consts.len());
        for value in &child_consts {
            let (class, term) = match value {
                Op::ConstInt(text) => self.add_const_int(text)?,
                Op::ConstBool(flag) => self.add_const_bool(*flag)?,
                _ => return Err(BudgetExhausted),
            };
            pairs.push((class, term));
        }
        let (lhs_class, lhs_term) = self.intern_op(op.clone(), pairs)?;
        let (rhs_class, rhs_term) = match result {
            Op::ConstInt(text) => self.add_const_int(text)?,
            Op::ConstBool(flag) => self.add_const_bool(*flag)?,
            _ => return Err(BudgetExhausted),
        };
        let root = self.find(lhs_class);
        let target = self.find(rhs_class);
        if root == target {
            return Ok(());
        }
        let mut guards = BTreeMap::new();
        guards.insert("folded".into(), json!(result.name()));
        self.add_proof_edge(
            lhs_term,
            rhs_term,
            ProofJust::Rewrite {
                rule_id: FOLD_CONST,
                assumptions: Vec::new(),
                guards,
            },
        )?;
        self.union_roots(root, target)?;
        Ok(())
    }

    fn saturate(
        &mut self,
        enable_n4: bool,
        target: Option<(ClassId, ClassId)>,
    ) -> EResult<(usize, bool)> {
        let all_rules = rules();
        let active_rules: Vec<_> = all_rules
            .into_iter()
            .filter(|rule| rule.level == RuleLevel::N3 || enable_n4)
            .filter(|rule| self.allowed.contains(rule.id))
            .collect();
        let fold_allowed = self.allowed.contains(FOLD_CONST);
        let mut iters = 0usize;
        let mut saturated = false;
        for iteration in 1..=self.budget.max_iters {
            self.check_time()?;
            iters = iteration;
            if let Some((left, right)) = target {
                if self.find(left) == self.find(right) {
                    saturated = true;
                    break;
                }
            }
            let mut applications: Vec<(usize, ClassId, BTreeMap<&'static str, ClassId>)> =
                Vec::new();
            let mut match_state = MatchState::new(self.deadline);
            let roots: Vec<ClassId> = (0..self.parent.len())
                .filter(|class| self.find(*class) == *class && !self.members[*class].is_empty())
                .collect();
            for (rule_index, rule) in active_rules.iter().enumerate() {
                for &root in &roots {
                    if match_state.timed_out || match_state.limit_hit {
                        break;
                    }
                    let mut substitutions = Vec::new();
                    let empty = BTreeMap::new();
                    self.match_pattern(
                        &rule.lhs,
                        root,
                        &empty,
                        &mut substitutions,
                        &mut match_state,
                    );
                    substitutions.sort();
                    substitutions.dedup();
                    for subst in substitutions {
                        if applications.len() >= MAX_APPLICATIONS_PER_ITER {
                            match_state.limit_hit = true;
                            break;
                        }
                        applications.push((rule_index, root, subst));
                    }
                }
                if match_state.timed_out || match_state.limit_hit {
                    break;
                }
            }
            if match_state.timed_out {
                self.tracker.exhausted = true;
                return Err(BudgetExhausted);
            }
            let mut changed = false;
            for (rule_index, root, subst) in applications {
                if self.check_time().is_err() {
                    return Err(BudgetExhausted);
                }
                let rule = &active_rules[rule_index];
                let assumptions = if rule.level == RuleLevel::N4 {
                    vec![PURE_EXACT_INT.to_owned()]
                } else {
                    Vec::new()
                };
                let mut guards = BTreeMap::new();
                guards.insert("purity".into(), json!("exact_pure_ir_non_float"));
                guards.insert("no_effects".into(), json!(true));
                guards.insert("no_raises".into(), json!(true));
                let (did_change, target_reached) = self.apply_rewrite(
                    root,
                    &rule.lhs,
                    &rule.rhs,
                    &subst,
                    rule.id,
                    assumptions,
                    guards,
                    target,
                )?;
                changed |= did_change;
                if target_reached {
                    saturated = true;
                    return Ok((iters, saturated));
                }
            }
            // Constant folding over pure exact int/bool e-nodes.
            let mut folds = Vec::new();
            let fold_roots: Vec<ClassId> = (0..self.parent.len())
                .filter(|class| {
                    fold_allowed && self.find(*class) == *class && !self.members[*class].is_empty()
                })
                .collect();
            for root in fold_roots {
                for &node_id in &self.members[root] {
                    let op = self.nodes[node_id].op.clone();
                    if !matches!(
                        op,
                        Op::Add | Op::Sub | Op::Mul | Op::Not | Op::And | Op::Or | Op::Eq | Op::Ne
                    ) {
                        continue;
                    }
                    let children = self.nodes[node_id].children.clone();
                    let mut consts = Vec::with_capacity(children.len());
                    let mut all = true;
                    for child in children {
                        if let Some(value) = self.const_of_class(child) {
                            consts.push(value);
                        } else {
                            all = false;
                            break;
                        }
                    }
                    if !all {
                        continue;
                    }
                    if self.const_of_class(root).is_some() {
                        continue;
                    }
                    if let Some(result) = self.eval_const_op(&op, &consts) {
                        folds.push((op, consts, result));
                    }
                }
            }
            for (op, consts, result) in folds {
                self.apply_fold(&op, consts, &result)?;
                changed = true;
            }
            let rebuilt = self.rebuild()?;
            changed |= rebuilt;
            if let Some((left, right)) = target {
                if self.find(left) == self.find(right) {
                    saturated = true;
                    break;
                }
            }
            if !changed {
                saturated = true;
                break;
            }
            if match_state.limit_hit {
                break;
            }
        }
        Ok((iters, saturated))
    }

    fn find_proof_path(&self, start: TermId, end: TermId) -> Option<Vec<(TermId, TermId, usize)>> {
        if start == end {
            return Some(Vec::new());
        }
        let mut adjacency: BTreeMap<TermId, Vec<(TermId, usize)>> = BTreeMap::new();
        for (index, edge) in self.proof_forest.iter().enumerate() {
            adjacency.entry(edge.a).or_default().push((edge.b, index));
            adjacency.entry(edge.b).or_default().push((edge.a, index));
        }
        for neighbors in adjacency.values_mut() {
            neighbors.sort_unstable();
            neighbors.dedup_by_key(|(_, index)| *index);
        }
        let mut previous: BTreeMap<TermId, (TermId, usize)> = BTreeMap::new();
        let mut queue = VecDeque::from([start]);
        let mut seen = BTreeSet::from([start]);
        while let Some(current) = queue.pop_front() {
            for &(next, edge_index) in adjacency.get(&current).into_iter().flatten() {
                if !seen.insert(next) {
                    continue;
                }
                previous.insert(next, (current, edge_index));
                if next == end {
                    let mut path = Vec::new();
                    let mut node = end;
                    while node != start {
                        let (prev, edge) = previous[&node];
                        path.push((prev, node, edge));
                        node = prev;
                    }
                    path.reverse();
                    return Some(path);
                }
                queue.push_back(next);
            }
        }
        None
    }

    fn expand_proof_path(
        &self,
        start: TermId,
        end: TermId,
        context: &mut Vec<usize>,
        out: &mut Vec<WitnessStep>,
        depth: usize,
    ) -> Option<()> {
        if depth > 128 || out.len() > 8192 {
            return None;
        }
        let path = self.find_proof_path(start, end)?;
        for (from, to, edge_index) in path {
            let edge = &self.proof_forest[edge_index];
            match &edge.just {
                ProofJust::Rewrite {
                    rule_id,
                    assumptions,
                    guards,
                } => {
                    let connects =
                        (edge.a == from && edge.b == to) || (edge.a == to && edge.b == from);
                    if !connects {
                        return None;
                    }
                    let (lhs, rhs) = (from, to);
                    out.push(WitnessStep {
                        rule_id,
                        lhs: self.arena.expr(lhs),
                        rhs: self.arena.expr(rhs),
                        position: context.clone(),
                        assumptions: assumptions.clone(),
                        guards: guards.clone(),
                    });
                }
                ProofJust::Congruence { child_pairs } => {
                    let forward = edge.a == from && edge.b == to;
                    let backward = edge.a == to && edge.b == from;
                    if !forward && !backward {
                        return None;
                    }
                    for (index, &(a, b)) in child_pairs.iter().enumerate() {
                        let (a, b) = if forward { (a, b) } else { (b, a) };
                        if a == b {
                            continue;
                        }
                        context.push(index);
                        self.expand_proof_path(a, b, context, out, depth + 1)?;
                        context.pop();
                    }
                }
            }
        }
        Some(())
    }

    fn witnesses_to(
        &self,
        start: TermId,
        end: TermId,
        span: &Span,
    ) -> Option<(Vec<RewriteWitness>, Vec<WitnessStep>)> {
        let mut context = Vec::new();
        let mut steps = Vec::new();
        self.expand_proof_path(start, end, &mut context, &mut steps, 0)?;
        let source_span = SourceSpan::from(span);
        let witnesses = steps
            .iter()
            .map(|step| {
                let mut facts = BTreeMap::new();
                facts.insert("lhs".to_owned(), step.lhs.json());
                facts.insert("rhs".to_owned(), step.rhs.json());
                facts.insert("position".to_owned(), json!(step.position));
                let mut guards = serde_json::Map::new();
                for (key, value) in &step.guards {
                    guards.insert(key.clone(), value.clone());
                }
                facts.insert("guards".to_owned(), Json::Object(guards));
                facts.insert("sort".to_owned(), json!(step.lhs.sort.name()));
                RewriteWitness {
                    rule_id: step.rule_id.to_owned(),
                    version: EGRAPH_RULE_VERSION,
                    spans: vec![source_span.clone()],
                    substituted_facts: facts,
                    assumptions: step.assumptions.clone(),
                }
            })
            .collect();
        Some((witnesses, steps))
    }

    fn canonical_term(&self, root_class: ClassId) -> Option<TermId> {
        let root = self.find(root_class);
        let mut best: Option<(u32, u32, String, TermId)> = None;
        for (term_id, mapped) in self.term_class.iter().enumerate() {
            let Some(mapped) = mapped else {
                continue;
            };
            if self.find(*mapped) != root {
                continue;
            }
            let (size, depth) = self.arena.size_depth(term_id);
            let key = self.arena.canonical_string(term_id);
            let candidate = (size, depth, key, term_id);
            if best.as_ref().is_none_or(|current| {
                (candidate.0, candidate.1, &candidate.2) < (current.0, current.1, &current.2)
            }) {
                best = Some(candidate);
            }
        }
        best.map(|(_, _, _, term)| term)
    }
}

struct WitnessStep {
    rule_id: &'static str,
    lhs: TermExpr,
    rhs: TermExpr,
    position: Vec<usize>,
    assumptions: Vec<String>,
    guards: BTreeMap<String, Json>,
}

fn canonical_int(text: &str) -> Option<i128> {
    let compact = text.replace('_', "");
    let (radix, digits) = match compact.as_bytes() {
        [b'0', b'x' | b'X', ..] => (16, &compact[2..]),
        [b'0', b'o' | b'O', ..] => (8, &compact[2..]),
        [b'0', b'b' | b'B', ..] => (2, &compact[2..]),
        _ => (10, compact.as_str()),
    };
    i128::from_str_radix(digits, radix).ok()
}

fn sort_key(sort: Sort) -> &'static str {
    match sort {
        Sort::Bool => "bool",
        Sort::Int => "int",
    }
}

fn int_const(term: &TermExpr) -> Option<i128> {
    match &term.op {
        Op::ConstInt(text) => canonical_int(text),
        _ => None,
    }
}

fn bool_const(term: &TermExpr) -> Option<bool> {
    match &term.op {
        Op::ConstBool(value) => Some(*value),
        _ => None,
    }
}

fn same_terms(a: &[TermExpr], b: &[TermExpr]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(left, right)| left == right)
}

fn match_add_comm(lhs: &TermExpr, rhs: &TermExpr) -> bool {
    lhs.sort == Sort::Int
        && lhs.op == Op::Add
        && rhs.op == Op::Add
        && lhs.children.len() == 2
        && same_terms(
            &lhs.children,
            &[rhs.children[1].clone(), rhs.children[0].clone()],
        )
}

fn match_assoc(lhs: &TermExpr, rhs: &TermExpr, op: &Op, sort: Sort) -> bool {
    if lhs.sort != sort || rhs.sort != sort || &lhs.op != op || &rhs.op != op {
        return false;
    }
    if lhs.children.len() != 2 || rhs.children.len() != 2 {
        return false;
    }
    if lhs.children[0].op == *op
        && lhs.children[0].children.len() == 2
        && rhs.children[1].op == *op
        && rhs.children[1].children.len() == 2
    {
        return lhs.children[0].children[0] == rhs.children[0]
            && lhs.children[0].children[1] == rhs.children[1].children[0]
            && lhs.children[1] == rhs.children[1].children[1];
    }
    false
}

fn match_assoc_any(lhs: &TermExpr, rhs: &TermExpr, op: &Op, sort: Sort) -> bool {
    match_assoc(lhs, rhs, op, sort) || match_assoc(rhs, lhs, op, sort)
}

fn is_unary_not(term: &TermExpr) -> Option<&TermExpr> {
    if term.op == Op::Not && term.children.len() == 1 {
        Some(&term.children[0])
    } else {
        None
    }
}

fn validate_rule_step(
    rule_id: &str,
    lhs: &TermExpr,
    rhs: &TermExpr,
    assumptions: &[String],
    enable_n4: bool,
) -> bool {
    let n4 = rule_id.starts_with("n4.egraph.");
    if n4 && (!enable_n4 || !assumptions.iter().any(|item| item == PURE_EXACT_INT)) {
        return false;
    }
    if !n4 && assumptions.iter().any(|item| item == PURE_EXACT_INT) && !rule_id.starts_with("n4.") {
        // N3 rules carry no numerical assumption; reject a forged N4 context on N3.
        return false;
    }
    let matches = |left: &TermExpr, right: &TermExpr| -> bool {
        match rule_id {
            "n3.egraph.add-comm" => match_add_comm(left, right),
            "n3.egraph.add-assoc-right" | "n3.egraph.add-assoc-left" => {
                match_assoc_any(left, right, &Op::Add, Sort::Int)
            }
            "n3.egraph.add-zero-right" => {
                left.op == Op::Add
                    && left.children.len() == 2
                    && left.children[0] == *right
                    && left.children[1] == TermExpr::int("0")
                    && left.sort == Sort::Int
            }
            "n3.egraph.add-zero-left" => {
                left.op == Op::Add
                    && left.children.len() == 2
                    && left.children[1] == *right
                    && left.children[0] == TermExpr::int("0")
                    && left.sort == Sort::Int
            }
            "n3.egraph.sub-zero" => {
                left.op == Op::Sub
                    && left.children.len() == 2
                    && left.children[0] == *right
                    && left.children[1] == TermExpr::int("0")
                    && left.sort == Sort::Int
            }
            "n3.egraph.mul-comm" => {
                left.sort == Sort::Int
                    && left.op == Op::Mul
                    && right.op == Op::Mul
                    && left.children.len() == 2
                    && left.children[0] == right.children[1]
                    && left.children[1] == right.children[0]
            }
            "n3.egraph.mul-assoc-right" | "n3.egraph.mul-assoc-left" => {
                match_assoc_any(left, right, &Op::Mul, Sort::Int)
            }
            "n3.egraph.mul-one-right" => {
                left.op == Op::Mul
                    && left.children.len() == 2
                    && left.children[0] == *right
                    && left.children[1] == TermExpr::int("1")
                    && left.sort == Sort::Int
            }
            "n3.egraph.mul-one-left" => {
                left.op == Op::Mul
                    && left.children.len() == 2
                    && left.children[1] == *right
                    && left.children[0] == TermExpr::int("1")
                    && left.sort == Sort::Int
            }
            "n3.egraph.mul-zero-right" => {
                left.op == Op::Mul
                    && left.children.len() == 2
                    && left.children[1] == TermExpr::int("0")
                    && *right == TermExpr::int("0")
                    && left.sort == Sort::Int
            }
            "n3.egraph.mul-zero-left" => {
                left.op == Op::Mul
                    && left.children.len() == 2
                    && left.children[0] == TermExpr::int("0")
                    && *right == TermExpr::int("0")
                    && left.sort == Sort::Int
            }
            "n3.egraph.not-not" => is_unary_not(left)
                .and_then(is_unary_not)
                .is_some_and(|inner| inner == right && left.sort == Sort::Bool),
            "n3.egraph.demorgan-and" => {
                left.op == Op::Not
                    && left.children.len() == 1
                    && left.children[0].op == Op::And
                    && left.children[0].children.len() == 2
                    && right.op == Op::Or
                    && right.children.len() == 2
                    && right
                        .children
                        .iter()
                        .all(|child| child.op == Op::Not && child.children.len() == 1)
                    && left.children[0].children[0] == right.children[0].children[0]
                    && left.children[0].children[1] == right.children[1].children[0]
                    && left.sort == Sort::Bool
            }
            "n3.egraph.demorgan-and-rev" => {
                right.op == Op::Not
                    && right.children.len() == 1
                    && right.children[0].op == Op::And
                    && right.children[0].children.len() == 2
                    && left.op == Op::Or
                    && left.children.len() == 2
                    && left
                        .children
                        .iter()
                        .all(|child| child.op == Op::Not && child.children.len() == 1)
                    && right.children[0].children[0] == left.children[0].children[0]
                    && right.children[0].children[1] == left.children[1].children[0]
                    && left.sort == Sort::Bool
            }
            "n3.egraph.demorgan-or" => {
                left.op == Op::Not
                    && left.children.len() == 1
                    && left.children[0].op == Op::Or
                    && left.children[0].children.len() == 2
                    && right.op == Op::And
                    && right.children.len() == 2
                    && right
                        .children
                        .iter()
                        .all(|child| child.op == Op::Not && child.children.len() == 1)
                    && left.children[0].children[0] == right.children[0].children[0]
                    && left.children[0].children[1] == right.children[1].children[0]
                    && left.sort == Sort::Bool
            }
            "n3.egraph.demorgan-or-rev" => {
                right.op == Op::Not
                    && right.children.len() == 1
                    && right.children[0].op == Op::Or
                    && right.children[0].children.len() == 2
                    && left.op == Op::And
                    && left.children.len() == 2
                    && left
                        .children
                        .iter()
                        .all(|child| child.op == Op::Not && child.children.len() == 1)
                    && right.children[0].children[0] == left.children[0].children[0]
                    && right.children[0].children[1] == left.children[1].children[0]
                    && left.sort == Sort::Bool
            }
            "n3.egraph.and-comm" => {
                left.op == Op::And
                    && right.op == Op::And
                    && left.children.len() == 2
                    && left.children[0] == right.children[1]
                    && left.children[1] == right.children[0]
                    && left.sort == Sort::Bool
            }
            "n3.egraph.and-assoc-right" | "n3.egraph.and-assoc-left" => {
                match_assoc_any(left, right, &Op::And, Sort::Bool)
            }
            "n3.egraph.or-comm" => {
                left.op == Op::Or
                    && right.op == Op::Or
                    && left.children.len() == 2
                    && left.children[0] == right.children[1]
                    && left.children[1] == right.children[0]
                    && left.sort == Sort::Bool
            }
            "n3.egraph.or-assoc-right" | "n3.egraph.or-assoc-left" => {
                match_assoc_any(left, right, &Op::Or, Sort::Bool)
            }
            "n3.egraph.and-true" => {
                left.op == Op::And
                    && left.children.len() == 2
                    && left.children[0] == *right
                    && left.children[1] == TermExpr::boolean(true)
                    && left.sort == Sort::Bool
            }
            "n3.egraph.and-false" => {
                left.op == Op::And
                    && left.children.len() == 2
                    && left.children[1] == TermExpr::boolean(false)
                    && *right == TermExpr::boolean(false)
                    && left.sort == Sort::Bool
            }
            "n3.egraph.or-false" => {
                left.op == Op::Or
                    && left.children.len() == 2
                    && left.children[0] == *right
                    && left.children[1] == TermExpr::boolean(false)
                    && left.sort == Sort::Bool
            }
            "n3.egraph.or-true" => {
                left.op == Op::Or
                    && left.children.len() == 2
                    && left.children[1] == TermExpr::boolean(true)
                    && *right == TermExpr::boolean(true)
                    && left.sort == Sort::Bool
            }
            "n3.egraph.eq-comm" => {
                left.op == Op::Eq
                    && right.op == Op::Eq
                    && left.children.len() == 2
                    && left.children[0] == right.children[1]
                    && left.children[1] == right.children[0]
                    && left.sort == Sort::Bool
            }
            "n3.egraph.ne-comm" => {
                left.op == Op::Ne
                    && right.op == Op::Ne
                    && left.children.len() == 2
                    && left.children[0] == right.children[1]
                    && left.children[1] == right.children[0]
                    && left.sort == Sort::Bool
            }
            "n3.egraph.eq-assoc-right" | "n3.egraph.eq-assoc-left" => {
                match_assoc_any(left, right, &Op::Eq, Sort::Bool)
            }
            "n3.egraph.ne-assoc-right" | "n3.egraph.ne-assoc-left" => {
                match_assoc_any(left, right, &Op::Ne, Sort::Bool)
            }
            "n3.egraph.ite-branch-inversion" => {
                if left.op != Op::Ite
                    || right.op != Op::Ite
                    || left.children.len() != 3
                    || right.children.len() != 3
                {
                    return false;
                }
                let Some(cond) = is_unary_not(&left.children[0]) else {
                    return false;
                };
                cond.sort == Sort::Bool
                    && right.children[0] == *cond
                    && right.children[1] == left.children[2]
                    && right.children[2] == left.children[1]
            }
            "n3.egraph.ite-bool-and" => {
                left.op == Op::Ite
                    && left.children.len() == 3
                    && left.sort == Sort::Bool
                    && left.children[0] == left.children[2]
                    && right.op == Op::And
                    && right.children.len() == 2
                    && right.children[0] == left.children[0]
                    && right.children[1] == left.children[1]
            }
            "n3.egraph.ite-bool-or" => {
                left.op == Op::Ite
                    && left.children.len() == 3
                    && left.sort == Sort::Bool
                    && left.children[0] == left.children[1]
                    && right.op == Op::Or
                    && right.children.len() == 2
                    && right.children[0] == left.children[0]
                    && right.children[1] == left.children[2]
            }
            "n3.egraph.ite-true" => {
                left.op == Op::Ite
                    && left.children.len() == 3
                    && left.children[0] == TermExpr::boolean(true)
                    && left.children[1] == *right
            }
            "n3.egraph.ite-false" => {
                left.op == Op::Ite
                    && left.children.len() == 3
                    && left.children[0] == TermExpr::boolean(false)
                    && left.children[2] == *right
            }
            "n3.egraph.fold-const" => match (&left.op, right) {
                (Op::Add | Op::Sub | Op::Mul, _) => {
                    left.sort == Sort::Int
                        && left.children.len() == 2
                        && int_const(&left.children[0]).is_some()
                        && int_const(&left.children[1]).is_some()
                        && int_const(right).is_some()
                }
                (Op::Not, _) => {
                    left.sort == Sort::Bool
                        && left.children.len() == 1
                        && bool_const(&left.children[0]).is_some()
                        && bool_const(right).is_some()
                }
                (Op::And | Op::Or | Op::Eq | Op::Ne, _) => {
                    left.children.len() == 2
                        && right.sort == Sort::Bool
                        && ((left
                            .children
                            .iter()
                            .all(|child| bool_const(child).is_some())
                            && bool_const(right).is_some())
                            || (left.op == Op::Eq || left.op == Op::Ne)
                                && left.children.iter().all(|child| int_const(child).is_some())
                                && bool_const(right).is_some())
                }
                _ => false,
            },
            "n4.egraph.distributivity-right" => {
                left.sort == Sort::Int
                    && left.op == Op::Mul
                    && left.children.len() == 2
                    && left.children[0].op == Op::Add
                    && left.children[0].children.len() == 2
                    && right.op == Op::Add
                    && right.children.len() == 2
                    && right.children[0].op == Op::Mul
                    && right.children[1].op == Op::Mul
                    && right.children[0].children[0] == left.children[0].children[0]
                    && right.children[0].children[1] == left.children[1]
                    && right.children[1].children[0] == left.children[0].children[1]
                    && right.children[1].children[1] == left.children[1]
                    && right.sort == Sort::Int
            }
            "n4.egraph.distributivity-left" => {
                left.sort == Sort::Int
                    && left.op == Op::Mul
                    && left.children.len() == 2
                    && left.children[1].op == Op::Add
                    && left.children[1].children.len() == 2
                    && right.op == Op::Add
                    && right.children.len() == 2
                    && right.children[0].op == Op::Mul
                    && right.children[1].op == Op::Mul
                    && right.children[0].children[0] == left.children[0]
                    && right.children[0].children[1] == left.children[1].children[0]
                    && right.children[1].children[0] == left.children[0]
                    && right.children[1].children[1] == left.children[1].children[1]
                    && right.sort == Sort::Int
            }
            "n4.egraph.factorization-right" => {
                left.sort == Sort::Int
                    && left.op == Op::Add
                    && left.children.len() == 2
                    && left.children[0].op == Op::Mul
                    && left.children[1].op == Op::Mul
                    && right.op == Op::Mul
                    && right.children.len() == 2
                    && right.children[0].op == Op::Add
                    && right.children[0].children.len() == 2
                    && right.children[0].children[0] == left.children[0].children[0]
                    && right.children[0].children[1] == left.children[1].children[0]
                    && right.children[1] == left.children[0].children[1]
                    && right.children[1] == left.children[1].children[1]
            }
            "n4.egraph.factorization-left" => {
                left.sort == Sort::Int
                    && left.op == Op::Add
                    && left.children.len() == 2
                    && left.children[0].op == Op::Mul
                    && left.children[1].op == Op::Mul
                    && right.op == Op::Mul
                    && right.children.len() == 2
                    && right.children[0] == left.children[0].children[0]
                    && right.children[0] == left.children[1].children[0]
                    && right.children[1].op == Op::Add
                    && right.children[1].children.len() == 2
                    && right.children[1].children[0] == left.children[0].children[1]
                    && right.children[1].children[1] == left.children[1].children[1]
            }
            "n4.egraph.factorization-mixed" => {
                left.sort == Sort::Int
                    && left.op == Op::Add
                    && left.children.len() == 2
                    && left.children[0].op == Op::Mul
                    && left.children[1].op == Op::Mul
                    && right.op == Op::Mul
                    && right.children.len() == 2
                    && right.children[0].op == Op::Add
                    && right.children[0].children.len() == 2
                    && right.children[0].children[0] == left.children[0].children[0]
                    && right.children[0].children[1] == left.children[1].children[1]
                    && right.children[1] == left.children[0].children[1]
                    && right.children[1] == left.children[1].children[0]
            }
            "n4.egraph.mul-two-right" => {
                left.sort == Sort::Int
                    && left.op == Op::Mul
                    && left.children.len() == 2
                    && left.children[1] == TermExpr::int("2")
                    && right.op == Op::Add
                    && right.children.len() == 2
                    && right.children[0] == left.children[0]
                    && right.children[1] == left.children[0]
            }
            "n4.egraph.mul-two-left" => {
                left.sort == Sort::Int
                    && left.op == Op::Mul
                    && left.children.len() == 2
                    && left.children[0] == TermExpr::int("2")
                    && right.op == Op::Add
                    && right.children.len() == 2
                    && right.children[0] == left.children[1]
                    && right.children[1] == left.children[1]
            }
            "n4.egraph.add-self" => {
                left.sort == Sort::Int
                    && left.op == Op::Add
                    && left.children.len() == 2
                    && left.children[0] == left.children[1]
                    && right.op == Op::Mul
                    && right.children.len() == 2
                    && right.children[0] == left.children[0]
                    && right.children[1] == TermExpr::int("2")
            }
            "n4.egraph.sub-self" => {
                left.sort == Sort::Int
                    && left.op == Op::Sub
                    && left.children.len() == 2
                    && left.children[0] == left.children[1]
                    && *right == TermExpr::int("0")
            }
            _ => false,
        }
    };
    matches(lhs, rhs) || matches(rhs, lhs)
}

fn substitute_at(root: &TermExpr, position: &[usize], replacement: &TermExpr) -> Option<TermExpr> {
    if position.is_empty() {
        return Some(replacement.clone());
    }
    let index = position[0];
    let mut children = root.children.clone();
    let child = children.get(index)?;
    let updated = substitute_at(child, &position[1..], replacement)?;
    children[index] = updated;
    TermExpr::make(root.op.clone(), children)
}

fn term_at<'a>(root: &'a TermExpr, position: &[usize]) -> Option<&'a TermExpr> {
    let mut current = root;
    for index in position {
        current = current.children.get(*index)?;
    }
    Some(current)
}

fn validate_term_witnesses(
    start: &TermExpr,
    end: &TermExpr,
    witnesses: &[RewriteWitness],
    enable_n4: bool,
) -> bool {
    let mut current = start.clone();
    for witness in witnesses {
        if witness.version != EGRAPH_RULE_VERSION {
            return false;
        }
        let Some(Json::Array(position_values)) = witness.substituted_facts.get("position") else {
            return false;
        };
        let position = position_values
            .iter()
            .map(|value| value.as_u64().and_then(|value| usize::try_from(value).ok()))
            .collect::<Option<Vec<_>>>();
        let Some(position) = position else {
            return false;
        };
        let Some(lhs) = witness
            .substituted_facts
            .get("lhs")
            .and_then(TermExpr::from_json)
        else {
            return false;
        };
        let Some(rhs) = witness
            .substituted_facts
            .get("rhs")
            .and_then(TermExpr::from_json)
        else {
            return false;
        };
        if term_at(&current, &position) != Some(&lhs) {
            return false;
        }
        if !validate_rule_step(
            &witness.rule_id,
            &lhs,
            &rhs,
            &witness.assumptions,
            enable_n4,
        ) {
            return false;
        }
        let Some(updated) = substitute_at(&current, &position, &rhs) else {
            return false;
        };
        current = updated;
    }
    current == *end
}

fn validate_fold_computation(lhs: &TermExpr, rhs: &TermExpr) -> bool {
    let Some(result) = (match (&lhs.op, &rhs.op) {
        (Op::Add | Op::Sub | Op::Mul, Op::ConstInt(value)) => {
            canonical_int(value).map(|value| Op::ConstInt(value.to_string()))
        }
        (Op::Not | Op::And | Op::Or | Op::Eq | Op::Ne, Op::ConstBool(value)) => {
            Some(Op::ConstBool(*value))
        }
        _ => None,
    }) else {
        return false;
    };
    let values: Vec<Option<Op>> = lhs
        .children
        .iter()
        .map(|child| match &child.op {
            Op::ConstInt(text) => canonical_int(text).map(|value| Op::ConstInt(value.to_string())),
            Op::ConstBool(value) => Some(Op::ConstBool(*value)),
            _ => None,
        })
        .collect();
    if values.iter().any(Option::is_none) {
        return false;
    }
    let values: Vec<Op> = values.into_iter().flatten().collect();
    let computed = match (&lhs.op, values.as_slice()) {
        (Op::Add, [Op::ConstInt(a), Op::ConstInt(b)]) => canonical_int(a).and_then(|a| {
            canonical_int(b)
                .and_then(|b| a.checked_add(b))
                .map(|value| Op::ConstInt(value.to_string()))
        }),
        (Op::Sub, [Op::ConstInt(a), Op::ConstInt(b)]) => canonical_int(a).and_then(|a| {
            canonical_int(b)
                .and_then(|b| a.checked_sub(b))
                .map(|value| Op::ConstInt(value.to_string()))
        }),
        (Op::Mul, [Op::ConstInt(a), Op::ConstInt(b)]) => canonical_int(a).and_then(|a| {
            canonical_int(b)
                .and_then(|b| a.checked_mul(b))
                .map(|value| Op::ConstInt(value.to_string()))
        }),
        (Op::Not, [Op::ConstBool(a)]) => Some(Op::ConstBool(!*a)),
        (Op::And, [Op::ConstBool(a), Op::ConstBool(b)]) => Some(Op::ConstBool(*a && *b)),
        (Op::Or, [Op::ConstBool(a), Op::ConstBool(b)]) => Some(Op::ConstBool(*a || *b)),
        (Op::Eq, [Op::ConstBool(a), Op::ConstBool(b)]) => Some(Op::ConstBool(a == b)),
        (Op::Eq, [Op::ConstInt(a), Op::ConstInt(b)]) => {
            canonical_int(a).and_then(|a| canonical_int(b).map(|b| Op::ConstBool(a == b)))
        }
        (Op::Ne, [Op::ConstBool(a), Op::ConstBool(b)]) => Some(Op::ConstBool(a != b)),
        (Op::Ne, [Op::ConstInt(a), Op::ConstInt(b)]) => {
            canonical_int(a).and_then(|a| canonical_int(b).map(|b| Op::ConstBool(a != b)))
        }
        _ => None,
    };
    computed == Some(result)
}

fn validate_term_witnesses_strict(
    start: &TermExpr,
    end: &TermExpr,
    witnesses: &[RewriteWitness],
    enable_n4: bool,
    laws: &LawSet,
) -> bool {
    witnesses
        .iter()
        .all(|witness| permits_rule(laws, &witness.rule_id))
        && validate_term_witnesses(start, end, witnesses, enable_n4)
        && witnesses.iter().all(|witness| {
            if witness.rule_id == FOLD_CONST {
                let lhs = witness
                    .substituted_facts
                    .get("lhs")
                    .and_then(TermExpr::from_json);
                let rhs = witness
                    .substituted_facts
                    .get("rhs")
                    .and_then(TermExpr::from_json);
                lhs.zip(rhs).is_some_and(|(lhs, rhs)| {
                    validate_fold_computation(&lhs, &rhs) || validate_fold_computation(&rhs, &lhs)
                })
            } else {
                true
            }
        })
}

struct ExtractedTerm {
    term: TermExpr,
    param_sorts: Vec<Sort>,
}

fn function_param_sorts(function: &FunctionIr) -> Option<Vec<Sort>> {
    let values: BTreeMap<_, _> = function
        .values
        .iter()
        .map(|value| (value.id, value))
        .collect();
    function
        .params
        .iter()
        .map(|param| Sort::from_atoms(&values.get(param)?.types))
        .collect()
}

fn literal_term(function: &FunctionIr, value: &Value) -> Option<TermExpr> {
    let Knowledge::Exact(expr_id) = value.expr else {
        return None;
    };
    let expr = function
        .expressions
        .iter()
        .find(|expr| expr.id == expr_id)?;
    if expr.op != "literal" {
        return None;
    }
    let text = expr.literal.as_deref()?;
    match &value.types {
        Knowledge::Exact(types)
            if !types.open && types.atoms.len() == 1 && types.atoms[0] == "builtins.int" =>
        {
            let parsed = canonical_int(text)?;
            Some(TermExpr::int(&parsed.to_string()))
        }
        Knowledge::Exact(types)
            if !types.open && types.atoms.len() == 1 && types.atoms[0] == "builtins.bool" =>
        {
            let flag = match text {
                "true" | "True" => true,
                "false" | "False" => false,
                _ => return None,
            };
            Some(TermExpr::boolean(flag))
        }
        _ => None,
    }
}

fn function_is_pure_exact(function: &FunctionIr) -> bool {
    if !function.calls.is_empty()
        || !function.assumptions.is_empty()
        || !function.aliases.iter().all(|alias| {
            matches!(
                alias.fact,
                Knowledge::Exact(AliasKind::Must | AliasKind::Disjoint)
            )
        })
    {
        return false;
    }
    if function
        .unknowns
        .iter()
        .any(|origin| !matches!(origin.kind, OriginKind::Widening | OriginKind::Join))
    {
        return false;
    }
    let values: BTreeMap<_, _> = function
        .values
        .iter()
        .map(|value| (value.id, value))
        .collect();
    for block in &function.blocks {
        for inst in &block.insts {
            if inst.effects.must | inst.effects.may != 0
                || !inst.mutations.is_empty()
                || inst.allocation.is_some()
                || !matches!(&inst.raises, Knowledge::Exact(types) if !types.open && types.atoms.is_empty())
            {
                return false;
            }
            let supported = matches!(
                inst.opcode.as_str(),
                "mem.state"
                    | "py.unbound"
                    | "py.literal"
                    | "py.bind_local"
                    | "py.pass"
                    | "py.branch"
                    | "py.return"
                    | "phi"
                    | "py.truth"
                    | "py.not_operator"
                    | "py.operator.+"
                    | "py.operator.-"
                    | "py.operator.*"
                    | "py.operator.=="
                    | "py.operator.!="
            );
            if !supported {
                return false;
            }
            let needs_exact_sort = matches!(
                inst.opcode.as_str(),
                "py.literal"
                    | "py.bind_local"
                    | "phi"
                    | "py.truth"
                    | "py.not_operator"
                    | "py.operator.+"
                    | "py.operator.-"
                    | "py.operator.*"
                    | "py.operator.=="
                    | "py.operator.!="
            );
            if needs_exact_sort {
                for result in &inst.results {
                    let Some(value) = values.get(result) else {
                        return false;
                    };
                    if Sort::from_atoms(&value.types).is_none() {
                        return false;
                    }
                }
            }
        }
    }
    true
}

fn extract_function_term(function: &FunctionIr) -> Option<ExtractedTerm> {
    if !function_is_pure_exact(function) {
        return None;
    }
    let param_sorts = function_param_sorts(function)?;
    let values: BTreeMap<_, _> = function
        .values
        .iter()
        .map(|value| (value.id, value))
        .collect();
    let blocks: BTreeMap<_, _> = function
        .blocks
        .iter()
        .map(|block| (block.id, block))
        .collect();
    let insts: BTreeMap<_, _> = function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .map(|inst| (inst.id, inst))
        .collect();
    let cfg: BTreeMap<_, _> = function.cfg.iter().map(|edge| (edge.id, edge)).collect();
    let mut initial = BTreeMap::new();
    for (index, param) in function.params.iter().enumerate() {
        let sort = *param_sorts.get(index)?;
        let term = TermExpr::make(Op::Var(index as u32, sort), Vec::new())?;
        initial.insert(*param, term);
    }
    let mut paths_left = MAX_PATHS;
    let mut stack = BTreeSet::new();
    let outcome = walk_from(
        function,
        function.entry,
        None,
        &initial,
        &blocks,
        &insts,
        &values,
        &cfg,
        &mut stack,
        &mut paths_left,
    )?;
    let term = resolve_outcome(
        function,
        outcome,
        &blocks,
        &insts,
        &values,
        &cfg,
        &mut stack,
        &mut paths_left,
    )?;
    Some(ExtractedTerm { term, param_sorts })
}

enum Outcome {
    Return(TermExpr),
    Join {
        block: BlockId,
        edge: Id,
        env: BTreeMap<ValueId, TermExpr>,
    },
}

#[allow(clippy::too_many_arguments)]
fn walk_from(
    function: &FunctionIr,
    block_id: BlockId,
    incoming_edge: Option<Id>,
    env: &BTreeMap<ValueId, TermExpr>,
    blocks: &BTreeMap<BlockId, &Block>,
    insts: &BTreeMap<InstId, &Instruction>,
    values: &BTreeMap<ValueId, &Value>,
    cfg: &BTreeMap<Id, &CfgEdge>,
    stack: &mut BTreeSet<BlockId>,
    paths_left: &mut usize,
) -> Option<Outcome> {
    if *paths_left == 0 || !stack.insert(block_id) {
        return None;
    }
    let block = blocks.get(&block_id)?;
    if let Some(edge) = incoming_edge {
        if block.insts.iter().any(|inst| inst.opcode == "phi") {
            stack.remove(&block_id);
            return Some(Outcome::Join {
                block: block_id,
                edge,
                env: env.clone(),
            });
        }
    }
    let outcome = walk_body(
        function, block_id, env, blocks, insts, values, cfg, stack, paths_left,
    );
    stack.remove(&block_id);
    outcome
}

#[allow(clippy::too_many_arguments)]
fn walk_merged(
    function: &FunctionIr,
    block_id: BlockId,
    env: &BTreeMap<ValueId, TermExpr>,
    blocks: &BTreeMap<BlockId, &Block>,
    insts: &BTreeMap<InstId, &Instruction>,
    values: &BTreeMap<ValueId, &Value>,
    cfg: &BTreeMap<Id, &CfgEdge>,
    stack: &mut BTreeSet<BlockId>,
    paths_left: &mut usize,
) -> Option<Outcome> {
    if *paths_left == 0 || !stack.insert(block_id) {
        return None;
    }
    let outcome = walk_body(
        function, block_id, env, blocks, insts, values, cfg, stack, paths_left,
    );
    stack.remove(&block_id);
    outcome
}

#[allow(clippy::too_many_arguments)]
fn walk_body(
    function: &FunctionIr,
    block_id: BlockId,
    env: &BTreeMap<ValueId, TermExpr>,
    blocks: &BTreeMap<BlockId, &Block>,
    insts: &BTreeMap<InstId, &Instruction>,
    values: &BTreeMap<ValueId, &Value>,
    cfg: &BTreeMap<Id, &CfgEdge>,
    stack: &mut BTreeSet<BlockId>,
    paths_left: &mut usize,
) -> Option<Outcome> {
    let block = blocks.get(&block_id)?;
    let mut env = env.clone();
    for inst in &block.insts {
        match inst.opcode.as_str() {
            "phi" => {}
            "mem.state" | "py.unbound" | "py.pass" => {}
            "py.literal" => {
                let result = *inst.results.first()?;
                let value = values.get(&result)?;
                let term = literal_term(function, value)?;
                env.insert(result, term);
            }
            "py.bind_local" => {
                let arg = *inst.args.first()?;
                let term = env.get(&arg)?.clone();
                env.insert(inst.results[0], term);
            }
            "py.operator.+" | "py.operator.-" | "py.operator.*" | "py.operator.=="
            | "py.operator.!=" => {
                if inst.args.len() != 2 || inst.results.len() != 1 {
                    return None;
                }
                let left = env.get(&inst.args[0])?.clone();
                let right = env.get(&inst.args[1])?.clone();
                let op = match inst.opcode.as_str() {
                    "py.operator.+" => Op::Add,
                    "py.operator.-" => Op::Sub,
                    "py.operator.*" => Op::Mul,
                    "py.operator.==" => {
                        if left.sort != right.sort {
                            return None;
                        }
                        Op::Eq
                    }
                    _ => {
                        if left.sort != right.sort {
                            return None;
                        }
                        Op::Ne
                    }
                };
                let term = TermExpr::make(op, vec![left, right])?;
                if term.sort != Sort::from_atoms(&values.get(&inst.results[0])?.types)? {
                    return None;
                }
                env.insert(inst.results[0], term);
            }
            "py.not_operator" => {
                if inst.args.len() != 1 || inst.results.len() != 1 {
                    return None;
                }
                let arg = env.get(&inst.args[0])?.clone();
                let term = TermExpr::make(Op::Not, vec![arg])?;
                env.insert(inst.results[0], term);
            }
            "py.truth" => {
                if inst.args.len() != 1 || inst.results.len() != 1 {
                    return None;
                }
                let arg = env.get(&inst.args[0])?.clone();
                if arg.sort != Sort::Bool {
                    return None;
                }
                env.insert(inst.results[0], arg);
            }
            "py.branch" => {
                if !inst.results.is_empty() {
                    return None;
                }
            }
            "py.return" => {
                let value = inst.args.first()?;
                let term = env.get(value)?.clone();
                *paths_left = paths_left.checked_sub(1)?;
                return Some(Outcome::Return(term));
            }
            _ => return None,
        }
    }
    let outgoing: Vec<_> = cfg
        .values()
        .filter(|edge| edge.from == block_id)
        .copied()
        .collect();
    match outgoing.as_slice() {
        [edge] if edge.kind == FlowKind::Normal => {
            let next = edge.to?;
            walk_from(
                function,
                next,
                Some(edge.id),
                &env,
                blocks,
                insts,
                values,
                cfg,
                stack,
                paths_left,
            )
        }
        _ => {
            let branch = block
                .insts
                .last()
                .filter(|inst| inst.opcode == "py.branch")?;
            let condition_value = *branch.args.first()?;
            let condition = env.get(&condition_value)?.clone();
            if condition.sort != Sort::Bool {
                return None;
            }
            if outgoing.len() != 2 {
                return None;
            }
            let true_edge = outgoing
                .iter()
                .find(|edge| edge.kind == FlowKind::True && edge.to.is_some())?;
            let false_edge = outgoing
                .iter()
                .find(|edge| edge.kind == FlowKind::False && edge.to.is_some())?;
            for edge in [true_edge, false_edge] {
                let guard = edge.guard?;
                let constraint = function
                    .constraints
                    .iter()
                    .find(|constraint| constraint.id == guard)?;
                let predicate = function
                    .expressions
                    .iter()
                    .find(|expr| expr.id == constraint.predicate)?;
                let expected_op = if edge.kind == FlowKind::True {
                    "py.truth"
                } else {
                    "py.falsy"
                };
                if predicate.op != expected_op || predicate.args.len() != 1 {
                    return None;
                }
                let arg = function
                    .expressions
                    .iter()
                    .find(|expr| expr.id == predicate.args[0])?;
                if arg.op != "value" || arg.value != Some(condition_value) {
                    return None;
                }
            }
            let true_outcome = walk_from(
                function,
                true_edge.to?,
                Some(true_edge.id),
                &env,
                blocks,
                insts,
                values,
                cfg,
                stack,
                paths_left,
            )?;
            let false_outcome = walk_from(
                function,
                false_edge.to?,
                Some(false_edge.id),
                &env,
                blocks,
                insts,
                values,
                cfg,
                stack,
                paths_left,
            )?;
            match (true_outcome, false_outcome) {
                (Outcome::Return(left), Outcome::Return(right)) => Some(Outcome::Return(
                    TermExpr::make(Op::Ite, vec![condition, left, right])?,
                )),
                (
                    Outcome::Join {
                        block: left_block,
                        edge: left_edge,
                        env: left_env,
                    },
                    Outcome::Join {
                        block: right_block,
                        edge: right_edge,
                        env: right_env,
                    },
                ) if left_block == right_block => {
                    let merged = merge_join(
                        left_block, left_edge, &left_env, right_edge, &right_env, &condition,
                        blocks,
                    )?;
                    walk_merged(
                        function, left_block, &merged, blocks, insts, values, cfg, stack,
                        paths_left,
                    )
                }
                (left_outcome, right_outcome) => {
                    let left = resolve_outcome(
                        function,
                        left_outcome,
                        blocks,
                        insts,
                        values,
                        cfg,
                        stack,
                        paths_left,
                    )?;
                    let right = resolve_outcome(
                        function,
                        right_outcome,
                        blocks,
                        insts,
                        values,
                        cfg,
                        stack,
                        paths_left,
                    )?;
                    Some(Outcome::Return(TermExpr::make(
                        Op::Ite,
                        vec![condition, left, right],
                    )?))
                }
            }
        }
    }
}

fn merge_join(
    block_id: BlockId,
    left_edge: Id,
    left_env: &BTreeMap<ValueId, TermExpr>,
    right_edge: Id,
    right_env: &BTreeMap<ValueId, TermExpr>,
    condition: &TermExpr,
    blocks: &BTreeMap<BlockId, &Block>,
) -> Option<BTreeMap<ValueId, TermExpr>> {
    let block = blocks.get(&block_id)?;
    let mut merged = BTreeMap::new();
    for (value, term) in left_env {
        if right_env.get(value) == Some(term) {
            merged.insert(*value, term.clone());
        }
    }
    for inst in &block.insts {
        if inst.opcode != "phi" {
            continue;
        }
        let result = *inst.results.first()?;
        let left_value = inst
            .phi_inputs
            .iter()
            .find(|input| input.cfg_edge == left_edge)?
            .value;
        let right_value = inst
            .phi_inputs
            .iter()
            .find(|input| input.cfg_edge == right_edge)?
            .value;
        let left_term = left_env.get(&left_value)?;
        let right_term = right_env.get(&right_value)?;
        let term = if left_term == right_term {
            left_term.clone()
        } else {
            TermExpr::make(
                Op::Ite,
                vec![condition.clone(), left_term.clone(), right_term.clone()],
            )?
        };
        merged.insert(result, term);
    }
    Some(merged)
}

#[allow(clippy::too_many_arguments)]
fn resolve_outcome(
    function: &FunctionIr,
    outcome: Outcome,
    blocks: &BTreeMap<BlockId, &Block>,
    insts: &BTreeMap<InstId, &Instruction>,
    values: &BTreeMap<ValueId, &Value>,
    cfg: &BTreeMap<Id, &CfgEdge>,
    stack: &mut BTreeSet<BlockId>,
    paths_left: &mut usize,
) -> Option<TermExpr> {
    match outcome {
        Outcome::Return(term) => Some(term),
        Outcome::Join { block, edge, env } => {
            let block_ref = blocks.get(&block)?;
            let mut merged = BTreeMap::new();
            // Preserve values common to all phi inputs by resolving the single
            // incoming edge for each phi.
            let mut phi_env = BTreeMap::new();
            for inst in &block_ref.insts {
                if inst.opcode != "phi" {
                    continue;
                }
                let result = *inst.results.first()?;
                let input = inst
                    .phi_inputs
                    .iter()
                    .find(|input| input.cfg_edge == edge)?;
                let term = env.get(&input.value)?.clone();
                phi_env.insert(result, term);
            }
            for block_inst in &block_ref.insts {
                for arg in &block_inst.args {
                    if let Some(term) = env.get(arg) {
                        merged.insert(*arg, term.clone());
                    }
                }
            }
            merged.extend(phi_env);
            let next = walk_merged(
                function, block, &merged, blocks, insts, values, cfg, stack, paths_left,
            )?;
            resolve_outcome(
                function, next, blocks, insts, values, cfg, stack, paths_left,
            )
        }
    }
}

fn admissible_function(
    module: &ModuleIr,
    _id: FnId,
    source: &str,
    function: &FunctionIr,
) -> Result<bool, Error> {
    let text = crate::fragment(function, source).ok_or(Error::SourceMismatch)?;
    let lexical = String::from_utf8(crate::lexical::python(text)).expect("UTF-8 JSON");
    let header = crate::lexical::header(&lexical);
    Ok(crate::blockers(module, function, text, &header).is_empty())
}

fn resolved_pure_functions(
    left: (&ModuleIr, FnId, &str),
    right: (&ModuleIr, FnId, &str),
) -> Result<Option<(ExtractedTerm, ExtractedTerm)>, Error> {
    let left_fn = crate::input(left.0, left.1, left.2)?;
    let right_fn = crate::input(right.0, right.1, right.2)?;
    if !admissible_function(left.0, left.1, left.2, left_fn)?
        || !admissible_function(right.0, right.1, right.2, right_fn)?
    {
        return Ok(None);
    }
    let Some(left_term) = extract_function_term(left_fn) else {
        return Ok(None);
    };
    let Some(right_term) = extract_function_term(right_fn) else {
        return Ok(None);
    };
    if left_term.param_sorts != right_term.param_sorts {
        return Ok(None);
    }
    Ok(Some((left_term, right_term)))
}

fn make_zero_telemetry(elapsed: Duration) -> EGraphTelemetry {
    EGraphTelemetry {
        elapsed_us: u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX),
        peak_bytes: 0,
        enodes_used: 0,
        iters: 0,
        witness_verified: false,
    }
}

/// E-graph equivalence under the embedded Docker-verified laws (no rule fires
/// if the pinned registry cannot be authenticated).
pub fn check_egraph_equivalence(
    left: (&ModuleIr, FnId, &str),
    right: (&ModuleIr, FnId, &str),
    config: ProfileConfig,
) -> Result<EGraphEquivalence, Error> {
    check_egraph_equivalence_with_laws(left, right, config, crate::laws::embedded_or_empty())
}

/// E-graph equivalence where every rule (and constant folding) must be
/// authorized by its `python/norm/*` cell in `laws`, both when saturating and
/// when replaying the witnesses.
pub fn check_egraph_equivalence_with_laws(
    left: (&ModuleIr, FnId, &str),
    right: (&ModuleIr, FnId, &str),
    config: ProfileConfig,
    laws: &LawSet,
) -> Result<EGraphEquivalence, Error> {
    let started = Instant::now();
    if !config.use_egraph {
        return Ok(EGraphEquivalence {
            verdict: EGraphVerdict::Indeterminate,
            witnesses: Vec::new(),
            assumptions: Assumptions::default(),
            telemetry: make_zero_telemetry(started.elapsed()),
        });
    }
    let budget = config.budget.bounded();
    let deadline = started + Duration::from_millis(budget.budget_ms);
    let Some((left_term, right_term)) = resolved_pure_functions(left, right)? else {
        return Ok(EGraphEquivalence {
            verdict: EGraphVerdict::Indeterminate,
            witnesses: Vec::new(),
            assumptions: Assumptions::default(),
            telemetry: make_zero_telemetry(started.elapsed()),
        });
    };
    let mut egraph = EGraph::new(budget, deadline, laws);
    let mut exhausted = false;
    let init = (|| {
        let (left_class, left_id) = egraph.insert_term_expr(&left_term.term)?;
        let (right_class, right_id) = egraph.insert_term_expr(&right_term.term)?;
        Ok::<_, BudgetExhausted>((left_class, left_id, right_class, right_id))
    })();
    let (left_class, left_id, right_class, right_id) = match init {
        Ok(values) => values,
        Err(BudgetExhausted) => {
            return Ok(EGraphEquivalence {
                verdict: EGraphVerdict::BudgetExhausted,
                witnesses: Vec::new(),
                assumptions: Assumptions::default(),
                telemetry: EGraphTelemetry {
                    elapsed_us: u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
                    peak_bytes: egraph.tracker.peak as u64,
                    enodes_used: egraph.nodes.len(),
                    iters: 0,
                    witness_verified: false,
                },
            });
        }
    };
    let mut iters = 0usize;
    let mut target_reached = egraph.find(left_class) == egraph.find(right_class);
    if !target_reached {
        match egraph.saturate(config.enable_n4, Some((left_class, right_class))) {
            Ok((used, saturated)) => {
                iters = used;
                exhausted |= !saturated;
                target_reached = egraph.find(left_class) == egraph.find(right_class);
            }
            Err(BudgetExhausted) => {
                exhausted = true;
            }
        }
    }
    if !target_reached {
        return Ok(EGraphEquivalence {
            verdict: if exhausted {
                EGraphVerdict::BudgetExhausted
            } else {
                EGraphVerdict::Indeterminate
            },
            witnesses: Vec::new(),
            assumptions: Assumptions::default(),
            telemetry: EGraphTelemetry {
                elapsed_us: u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
                peak_bytes: egraph.tracker.peak as u64,
                enodes_used: egraph.nodes.len(),
                iters,
                witness_verified: false,
            },
        });
    }
    let function = crate::input(left.0, left.1, left.2)?;
    let (witnesses, steps) = match egraph.witnesses_to(left_id, right_id, &function.span) {
        Some(result) => result,
        None => {
            return Ok(EGraphEquivalence {
                verdict: EGraphVerdict::Indeterminate,
                witnesses: Vec::new(),
                assumptions: Assumptions::default(),
                telemetry: EGraphTelemetry {
                    elapsed_us: u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
                    peak_bytes: egraph.tracker.peak as u64,
                    enodes_used: egraph.nodes.len(),
                    iters,
                    witness_verified: false,
                },
            });
        }
    };
    let verified = validate_term_witnesses_strict(
        &left_term.term,
        &right_term.term,
        &witnesses,
        config.enable_n4,
        laws,
    );
    let mut assumptions = Assumptions::default();
    for step in &steps {
        for assumption in &step.assumptions {
            assumptions.insert(assumption.clone());
        }
    }
    let elapsed = started.elapsed();
    let within_budget = elapsed <= Duration::from_millis(budget.budget_ms);
    let verdict = if verified && within_budget && !exhausted {
        EGraphVerdict::Proved
    } else if exhausted || !within_budget {
        EGraphVerdict::BudgetExhausted
    } else {
        EGraphVerdict::Indeterminate
    };
    Ok(EGraphEquivalence {
        verdict,
        witnesses,
        assumptions,
        telemetry: EGraphTelemetry {
            elapsed_us: u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX),
            peak_bytes: egraph.tracker.peak as u64,
            enodes_used: egraph.nodes.len(),
            iters,
            witness_verified: verified,
        },
    })
}

/// Normalize under the embedded Docker-verified laws.
pub fn normalize_with_profile(
    module: &ModuleIr,
    id: FnId,
    source: &str,
    profile: ProfileConfig,
) -> Result<crate::NormalizedFunction, Error> {
    normalize_with_laws(
        module,
        id,
        source,
        profile,
        crate::laws::embedded_or_empty(),
    )
}

/// Normalize with `profile` where every N3 rewrite, e-graph rule and N4 rule
/// must be authorized by `laws`. [`LawSet::empty`] applies no N3/N4 rewrite.
pub fn normalize_with_laws(
    module: &ModuleIr,
    id: FnId,
    source: &str,
    profile: ProfileConfig,
    laws: &LawSet,
) -> Result<crate::NormalizedFunction, Error> {
    let mut base = crate::ModuleNormalizer::with_laws(module, source, laws)?.normalize(id)?;
    if !profile.use_egraph {
        return Ok(base);
    }
    if !base.proof_blockers.is_empty() {
        return Ok(base);
    }
    let function = crate::input(module, id, source)?;
    let text = crate::fragment(function, source).ok_or(Error::SourceMismatch)?;
    let lexical = String::from_utf8(crate::lexical::python(text)).expect("UTF-8 JSON");
    let header = crate::lexical::header(&lexical);
    let Some(extracted) = extract_function_term(function) else {
        return Ok(base);
    };
    let budget = profile.budget.bounded();
    let started = Instant::now();
    let deadline = started + Duration::from_millis(budget.budget_ms);
    let mut egraph = EGraph::new(budget, deadline, laws);
    let init = egraph.insert_term_expr(&extracted.term);
    let Ok((root_class, root_id)) = init else {
        return Ok(base);
    };
    match egraph.saturate(profile.enable_n4, None) {
        Ok((_iters, _saturated)) => {}
        Err(BudgetExhausted) => return Ok(base),
    }
    let Some(canonical_id) = egraph.canonical_term(root_class) else {
        return Ok(base);
    };
    let Some((witnesses, _steps)) = egraph.witnesses_to(root_id, canonical_id, &function.span)
    else {
        return Ok(base);
    };
    let canonical_term = egraph.arena.expr(canonical_id);
    if !validate_term_witnesses_strict(
        &extracted.term,
        &canonical_term,
        &witnesses,
        profile.enable_n4,
        laws,
    ) {
        return Ok(base);
    }
    let profile_name = if profile.enable_n4 {
        EGRAPH_N4_PROFILE
    } else {
        EGRAPH_N3_PROFILE
    };
    let canonical = crate::encode(&json!({
        "engine": "egraph-v1",
        "level": if profile.enable_n4 { "n3+n4" } else { "n3" },
        "interface": header,
        "parameter_sorts": extracted.param_sorts.iter().map(|sort| sort_key(*sort)).collect::<Vec<_>>(),
        "assumptions": if profile.enable_n4 { vec![PURE_EXACT_INT] } else { Vec::<&str>::new() },
        "term": canonical_term.json(),
    }));
    let n3_index = base
        .certificates
        .iter()
        .position(|certificate| certificate.signature.level == Level::N3);
    let Some(n3_index) = n3_index else {
        return Ok(base);
    };
    let source_ir_digest = base.certificates[n3_index].source_ir_digest.clone();
    base.certificates[n3_index] = crate::ProofCertificate {
        signature: crate::ProofSignature {
            level: Level::N3,
            version: N3_VERSION,
            profile: profile_name.to_owned(),
            canonical: canonical.clone(),
        },
        source_ir_digest,
        witnesses,
    };
    base.fingerprints.normalized = crate::hash(
        "sci/search",
        N3_VERSION,
        &crate::encode(&(Level::N3, &canonical)),
    );
    // The structural and lexical fingerprints stay those of the checked N2/L0
    // graph; only the N3 normalized fingerprint and proof are egraph-backed.
    Ok(base)
}

pub fn is_egraph_profile(profile: &str) -> Option<bool> {
    match profile {
        EGRAPH_N3_PROFILE => Some(false),
        EGRAPH_N4_PROFILE => Some(true),
        _ => None,
    }
}

pub fn verify_egraph_certificate(
    function: &FunctionIr,
    header: &Json,
    profile: &str,
    canonical: &str,
    witnesses: &[RewriteWitness],
    laws: &LawSet,
) -> Result<(), Error> {
    let enable_n4 = is_egraph_profile(profile).ok_or(Error::InvalidCertificate)?;
    let extracted = extract_function_term(function).ok_or(Error::InvalidCertificate)?;
    let record: Json = serde_json::from_str(canonical).map_err(|_| Error::InvalidCertificate)?;
    if record.get("engine").and_then(Json::as_str) != Some("egraph-v1")
        || record.get("level").and_then(Json::as_str)
            != Some(if enable_n4 { "n3+n4" } else { "n3" })
        || record.get("interface") != Some(header)
        || record.get("parameter_sorts")
            != Some(&Json::Array(
                extracted
                    .param_sorts
                    .iter()
                    .map(|sort| json!(sort_key(*sort)))
                    .collect(),
            ))
    {
        return Err(Error::InvalidCertificate);
    }
    let term_json = record.get("term").ok_or(Error::InvalidCertificate)?;
    let canonical_term = TermExpr::from_json(term_json).ok_or(Error::InvalidCertificate)?;
    validate_term_witnesses_strict(&extracted.term, &canonical_term, witnesses, enable_n4, laws)
        .then_some(())
        .ok_or(Error::InvalidCertificate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validator_rejects_forged_witnesses() {
        let laws = LawSet::embedded().unwrap();
        let x = TermExpr::make(Op::Var(0, Sort::Int), Vec::new()).unwrap();
        let zero = TermExpr::int("0");
        let lhs = TermExpr::make(Op::Add, vec![x.clone(), zero.clone()]).unwrap();
        let step = RewriteWitness {
            rule_id: "n3.egraph.add-zero-right".into(),
            version: EGRAPH_RULE_VERSION,
            spans: Vec::new(),
            substituted_facts: BTreeMap::from([
                ("lhs".into(), lhs.json()),
                ("rhs".into(), x.json()),
                ("position".into(), json!([])),
            ]),
            assumptions: Vec::new(),
        };
        assert!(validate_term_witnesses_strict(
            &lhs,
            &x,
            std::slice::from_ref(&step),
            false,
            &laws
        ));
        let mut forged = step;
        forged.rule_id = "n3.egraph.mul-zero-right".into();
        assert!(!validate_term_witnesses_strict(
            &lhs,
            &x,
            &[forged],
            false,
            &laws
        ));
        let mut n4 = RewriteWitness {
            rule_id: "n4.egraph.sub-self".into(),
            version: EGRAPH_RULE_VERSION,
            spans: Vec::new(),
            substituted_facts: BTreeMap::from([
                (
                    "lhs".into(),
                    TermExpr::make(Op::Sub, vec![x.clone(), x.clone()])
                        .unwrap()
                        .json(),
                ),
                ("rhs".into(), zero.json()),
                ("position".into(), json!([])),
            ]),
            assumptions: vec![PURE_EXACT_INT.into()],
        };
        let sub = TermExpr::make(Op::Sub, vec![x.clone(), x.clone()]).unwrap();
        assert!(!validate_term_witnesses_strict(
            &sub,
            &zero,
            &[n4.clone()],
            false,
            &laws
        ));
        assert!(validate_term_witnesses_strict(
            &sub,
            &zero,
            &[n4.clone()],
            true,
            &laws
        ));
        n4.assumptions.clear();
        assert!(!validate_term_witnesses_strict(
            &sub,
            &zero,
            &[n4],
            true,
            &laws
        ));
        // The same valid step does not replay without its verified law.
        let valid = [step_add_zero_right(&lhs, &x)];
        assert!(validate_term_witnesses_strict(
            &lhs, &x, &valid, false, &laws
        ));
        assert!(!validate_term_witnesses_strict(
            &lhs,
            &x,
            &valid,
            false,
            &LawSet::empty()
        ));
        let mut rejected = laws.clone();
        rejected
            .cells
            .get_mut("python/norm/n3/egraph.add-zero-right")
            .unwrap()
            .verdict = crate::LawVerdict::Rejected;
        assert!(!validate_term_witnesses_strict(
            &lhs, &x, &valid, false, &rejected
        ));
        assert!(allowed_rules(&LawSet::empty()).is_empty());
        let all = allowed_rules(&laws);
        assert_eq!(all.len(), rules().len() + 1);
        assert!(!allowed_rules(&rejected).contains("n3.egraph.add-zero-right"));
        assert_eq!(allowed_rules(&rejected).len(), all.len() - 1);
    }

    fn step_add_zero_right(lhs: &TermExpr, x: &TermExpr) -> RewriteWitness {
        RewriteWitness {
            rule_id: "n3.egraph.add-zero-right".into(),
            version: EGRAPH_RULE_VERSION,
            spans: Vec::new(),
            substituted_facts: BTreeMap::from([
                ("lhs".into(), lhs.json()),
                ("rhs".into(), x.json()),
                ("position".into(), json!([])),
            ]),
            assumptions: Vec::new(),
        }
    }
}

/// Topologically ordered, pure exact integer expression. Operands refer to
/// earlier rows. A paired leaf represents the two substitutions for a hole.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum IntRow {
    Input(u32),
    Constant(i128),
    Binary(char, usize, usize),
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IntTemplate(pub Vec<(IntRow, IntRow)>);

fn insert_rows(graph: &mut EGraph, rows: &[IntRow]) -> Option<ClassId> {
    let mut ids = Vec::new();
    for row in rows {
        let (op, children) = match *row {
            IntRow::Input(id) => (Op::Var(id, Sort::Int), vec![]),
            IntRow::Constant(n) => (Op::ConstInt(n.to_string()), vec![]),
            IntRow::Binary(c, a, b) => (
                match c {
                    '+' => Op::Add,
                    '-' => Op::Sub,
                    '*' => Op::Mul,
                    _ => return None,
                },
                vec![*ids.get(a)?, *ids.get(b)?],
            ),
        };
        ids.push(graph.intern_op(op, children).ok()?);
    }
    Some(ids.last()?.0)
}

fn row_for(op: &Op, children: &[usize]) -> Option<IntRow> {
    Some(match op {
        Op::Var(n, Sort::Int) => IntRow::Input(*n),
        Op::ConstInt(n) => IntRow::Constant(n.parse().ok()?),
        Op::Add | Op::Sub | Op::Mul => IntRow::Binary(
            match op {
                Op::Add => '+',
                Op::Sub => '-',
                _ => '*',
            },
            children[0],
            children[1],
        ),
        _ => return None,
    })
}

#[derive(Default)]
struct Unifier {
    memo: BTreeMap<(ClassId, ClassId), Option<usize>>,
    body: Vec<(IntRow, IntRow)>,
}
impl Unifier {
    fn visit(&mut self, g: &EGraph, a: ClassId, b: ClassId, depth: usize) -> Option<usize> {
        let pair = (g.find(a), g.find(b));
        if let Some(result) = self.memo.get(&pair) {
            return *result;
        }
        if depth >= 64 || self.memo.len() >= 4096 {
            return None;
        }
        self.memo.insert(pair, None);
        let variants = g.members[pair.0].iter().flat_map(|x| {
            g.members[pair.1]
                .iter()
                .map(move |y| (&g.nodes[*x], &g.nodes[*y]))
        });
        for (x, y) in variants.take(8) {
            if x.op != y.op && !(x.children.is_empty() && y.children.is_empty()) {
                continue;
            }
            let Some(children) = x
                .children
                .iter()
                .zip(&y.children)
                .map(|(&l, &r)| self.visit(g, l, r, depth + 1))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            let Some(rows) = row_for(&x.op, &children).zip(row_for(&y.op, &children)) else {
                continue;
            };
            let index = self.body.len();
            self.body.push(rows);
            self.memo.insert(pair, Some(index));
            return Some(index);
        }
        None
    }
}

/// Saturate both roots with N3 rules only. Never promote a proof from a
/// failed or incomplete replay. Unreachable variants are removed from the DAG.
pub fn anti_unify_int(left: &[IntRow], right: &[IntRow]) -> Option<IntTemplate> {
    if left.len() > 128 || right.len() > 128 {
        return None;
    }
    // Authenticate (or reuse) the registry before the time budget starts.
    let laws = crate::laws::embedded_or_empty();
    let mut graph = EGraph::new(
        EGraphBudget::default(),
        Instant::now() + Duration::from_millis(HARD_MAX_MS),
        laws,
    );
    let a = insert_rows(&mut graph, left)?;
    let b = insert_rows(&mut graph, right)?;
    graph.saturate(false, None).ok()?;
    let mut u = Unifier::default();
    let root = u.visit(&graph, a, b, 0)?;
    let mut live = BTreeSet::from([root]);
    for i in (0..=root).rev() {
        if live.contains(&i) {
            if let IntRow::Binary(_, a, b) = u.body[i].0 {
                live.extend([a, b]);
            }
        }
    }
    let indices: BTreeMap<_, _> = live.iter().enumerate().map(|(i, &old)| (old, i)).collect();
    let mut body = Vec::new();
    for i in live {
        let mut rows = u.body[i].clone();
        for row in [&mut rows.0, &mut rows.1] {
            if let IntRow::Binary(_, a, b) = row {
                *a = indices[a];
                *b = indices[b];
            }
        }
        body.push(rows);
    }
    for (root, side) in [(a, false), (b, true)] {
        let rows: Vec<_> = body
            .iter()
            .map(|(l, r)| if side { r.clone() } else { l.clone() })
            .collect();
        let replay = insert_rows(&mut graph, &rows)?;
        if graph.find(root) != graph.find(replay) {
            return None;
        }
    }
    Some(IntTemplate(body))
}

#[test]
fn repeated_substitution_is_shared() {
    use IntRow::*;
    let a = [Input(1), Constant(7), Binary('+', 0, 1), Binary('*', 2, 2)];
    let b = [Input(2), Constant(8), Binary('+', 0, 1), Binary('*', 2, 2)];
    let t = anti_unify_int(&a, &b).unwrap();
    assert_eq!(t.0.len(), 4);
    assert_eq!(t.0[1], (Constant(7), Constant(8)));
    assert!(anti_unify_int(&a, &[Binary('+', 0, 0)]).is_none());
}
