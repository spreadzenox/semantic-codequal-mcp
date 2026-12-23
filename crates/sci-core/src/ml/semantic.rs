//! Fine, alpha-invariant instruction tokens for ABI v2 features.
//!
//! A token keeps what distinguishes hard negatives (exact operator and
//! comparator, small literal, resolved external call target, arity) and drops
//! every source-level name of a local, parameter, global or user function:
//! renaming identifiers never changes a token. Comparators are read from the
//! syntax tree of the source at the instruction's exact span.
use sci_ir::{FlowKind, FunctionIr, InstId, Instruction, Span, ValueId};
use std::collections::{BTreeMap, BTreeSet};

/// Operators whose two value operands commute (N3 order normalisation).
const COMMUTATIVE: &[&str] = &[
    "py.operator.+",
    "py.operator.*",
    "py.operator.&",
    "py.operator.|",
    "py.operator.^",
];

/// Plumbing opcodes: present in every function, never an anchor.
const PLUMBING: &[&str] = &[
    "mem.state",
    "py.unbound",
    "phi",
    "py.bind_local",
    "py.load_local",
    "py.load_local_checked",
    "py.load_cell",
    "py.store_cell",
    "py.load_global",
    "py.load_global_or_builtin",
    "py.store_global",
    "py.truth",
    "py.branch",
    "py.pass",
];

const OUTPUTS: &[&str] = &["py.return", "py.raise", "py.yield", "py.yield_from"];

/// Per-function token table.
pub struct SemanticIr<'a> {
    pub ir: &'a FunctionIr,
    tokens: BTreeMap<InstId, String>,
    insts: BTreeMap<InstId, &'a Instruction>,
    producer: BTreeMap<ValueId, InstId>,
    params: BTreeMap<ValueId, usize>,
    /// Instructions the bags cover; `None` covers the whole function.
    scope: Option<BTreeSet<InstId>>,
}

/// The fine token of one instruction; see [`SemanticIr`] to tokenize a whole
/// function with one parse of `source`.
pub fn semantic_token(ir: &FunctionIr, inst: &Instruction, source: Option<&str>) -> String {
    let comparators = source.map_or_else(BTreeMap::new, |source| comparators(source, [inst]));
    token(ir, inst, &comparators)
}

impl<'a> SemanticIr<'a> {
    pub fn new(ir: &'a FunctionIr, source: Option<&str>) -> Self {
        let all: Vec<&Instruction> = ir.blocks.iter().flat_map(|b| &b.insts).collect();
        let comparators = source.map_or_else(BTreeMap::new, |source| {
            comparators(
                source,
                all.iter()
                    .copied()
                    .filter(|inst| inst.opcode == "py.comparison_operator"),
            )
        });
        let mut tokens = BTreeMap::new();
        let mut insts = BTreeMap::new();
        let mut producer = BTreeMap::new();
        for inst in &all {
            tokens.insert(inst.id, token(ir, inst, &comparators));
            insts.insert(inst.id, *inst);
            for value in &inst.results {
                producer.insert(*value, inst.id);
            }
        }
        Self {
            ir,
            tokens,
            insts,
            producer,
            params: ir.params.iter().enumerate().map(|(i, v)| (*v, i)).collect(),
            scope: None,
        }
    }

    /// Restrict the bags to the non-empty instructions of a fragment strictly
    /// inside the function; a whole-function fragment keeps every instruction.
    /// Tokens still see origins outside the fragment.
    pub fn scoped(mut self, span: &Span) -> Self {
        if span.contains(&self.ir.span) {
            return self;
        }
        self.scope = Some(
            self.insts
                .values()
                .filter(|i| span.contains(&i.span) && i.span.end > i.span.start)
                .map(|i| i.id)
                .collect(),
        );
        self
    }

    fn in_scope(&self, inst: InstId) -> bool {
        self.scope
            .as_ref()
            .is_none_or(|scope| scope.contains(&inst))
    }

    pub fn token(&self, inst: InstId) -> &str {
        self.tokens.get(&inst).map_or("?", String::as_str)
    }

    pub fn is_plumbing(&self, inst: InstId) -> bool {
        self.insts
            .get(&inst)
            .is_none_or(|i| PLUMBING.contains(&i.opcode.as_str()))
    }

    /// Token of the origin of `value`: positional for parameters, never a
    /// name; seen through local bindings and truth tests, and through phis
    /// as the sorted set of their incoming origins.
    pub fn value_token(&self, value: ValueId) -> String {
        let origins = self.origins(value, &mut BTreeSet::new());
        let mut origins: Vec<_> = origins.into_iter().collect();
        origins.truncate(4);
        match origins.as_slice() {
            [] => "free".into(),
            [one] => one.clone(),
            many => format!("phi({})", many.join("|")),
        }
    }

    fn origins(&self, value: ValueId, seen: &mut BTreeSet<ValueId>) -> BTreeSet<String> {
        if !seen.insert(value) || seen.len() > 64 {
            return BTreeSet::new();
        }
        if let Some(index) = self.params.get(&value) {
            return BTreeSet::from([format!("param{index}")]);
        }
        let Some(inst) = self.producer.get(&value).and_then(|id| self.insts.get(id)) else {
            return BTreeSet::from(["free".to_owned()]);
        };
        match inst.opcode.as_str() {
            "phi" => inst
                .phi_inputs
                .iter()
                .flat_map(|input| self.origins(input.value, seen))
                .collect(),
            "py.bind_local" | "py.store_cell" | "py.load_local" | "py.load_local_checked"
                if !inst.args.is_empty() =>
            {
                self.origins(inst.args[0], seen)
            }
            "py.truth" if !inst.args.is_empty() => {
                let inner: Vec<_> = self.origins(inst.args[0], seen).into_iter().collect();
                BTreeSet::from([format!("truth({})", inner.join("|"))])
            }
            _ => BTreeSet::from([self.token(inst.id).to_owned()]),
        }
    }

    /// One-hop Weisfeiler-Lehman label: token and its operand producers.
    pub fn wl_label(&self, inst: &Instruction) -> String {
        let mut operands: Vec<String> = inst.args.iter().map(|v| self.value_token(*v)).collect();
        if COMMUTATIVE.contains(&inst.opcode.as_str()) && operands.len() >= 2 {
            operands[..2].sort();
        }
        format!("{}[{}]", self.token(inst.id), operands.join(","))
    }

    pub fn opcode_bag(&self) -> BTreeMap<String, u32> {
        let mut bag = BTreeMap::new();
        for (inst, token) in &self.tokens {
            if self.in_scope(*inst) {
                *bag.entry(token.clone()).or_default() += 1;
            }
        }
        bag
    }

    /// Edge kind, terminator of the source block (with its condition) and a
    /// summary of where the edge leads.
    pub fn cfg_bag(&self) -> BTreeMap<String, u32> {
        let blocks: BTreeMap<_, _> = self.ir.blocks.iter().map(|b| (b.id, b)).collect();
        let mut normal: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for edge in &self.ir.cfg {
            if let (FlowKind::Normal, Some(to)) = (edge.kind, edge.to) {
                normal.entry(edge.from).or_default().push(to);
            }
        }
        let terminator = |block| {
            blocks
                .get(&block)
                .and_then(|b| b.insts.iter().rev().find(|i| self.in_scope(i.id)))
                .map_or_else(
                    || "empty".to_owned(),
                    |inst| match inst.opcode.as_str() {
                        "py.branch" => format!(
                            "branch({})",
                            inst.args
                                .first()
                                .map_or_else(|| "free".to_owned(), |v| self.value_token(*v))
                        ),
                        _ => self.token(inst.id).to_owned(),
                    },
                )
        };
        // Up to three salient tokens met along single normal successors.
        let target = |start| {
            let mut out = Vec::new();
            let mut seen = BTreeSet::new();
            let mut block = Some(start);
            while let Some(id) = block.filter(|id| seen.insert(*id)) {
                for inst in blocks.get(&id).map_or(&[][..], |b| b.insts.as_slice()) {
                    // The summary never leaves the fragment.
                    if !self.in_scope(inst.id) && !self.is_plumbing(inst.id) {
                        return out.join(";");
                    }
                    if OUTPUTS.contains(&inst.opcode.as_str()) {
                        out.push(self.output_token(inst));
                        return out.join(";");
                    }
                    if !self.is_plumbing(inst.id) {
                        out.push(self.token(inst.id).to_owned());
                        if out.len() == 3 {
                            return out.join(";");
                        }
                    }
                }
                block = match normal.get(&id).map(Vec::as_slice) {
                    Some([next]) => Some(*next),
                    _ => None,
                };
            }
            out.join(";")
        };
        let mut bag = BTreeMap::new();
        let covered = |block| {
            blocks
                .get(&block)
                .is_some_and(|b| b.insts.iter().any(|i| self.in_scope(i.id)))
        };
        // A block whose last instruction lies after the fragment only falls
        // through: its edges belong to the next statement.
        let falls = |block| {
            blocks
                .get(&block)
                .and_then(|b| b.insts.last())
                .is_some_and(|i| !self.in_scope(i.id))
        };
        let mut fell = BTreeSet::new();
        for edge in self.ir.cfg.iter().filter(|edge| covered(edge.from)) {
            let key = if falls(edge.from) {
                if !fell.insert(edge.from) {
                    continue;
                }
                format!("Fall|{}|", terminator(edge.from))
            } else {
                let to = edge.to.map_or_else(|| "exit".to_owned(), target);
                format!("{:?}|{}|{}", edge.kind, terminator(edge.from), to)
            };
            *bag.entry(key).or_default() += 1;
        }
        bag
    }

    /// `producer -> consumer:operand`, commutative operands unordered.
    pub fn dfg_bag(&self) -> BTreeMap<String, u32> {
        let mut bag = BTreeMap::new();
        for edge in &self.ir.dfg {
            let Some(user) = self.insts.get(&edge.user).filter(|u| self.in_scope(u.id)) else {
                continue;
            };
            let operand = if COMMUTATIVE.contains(&user.opcode.as_str()) && edge.operand < 2 {
                "c".to_owned()
            } else {
                edge.operand.to_string()
            };
            // Values flowing in from outside a fragment (including the
            // memory state threaded by the previous statement) are opaque.
            let outer = self
                .producer
                .get(&edge.value)
                .is_some_and(|inst| !self.in_scope(*inst));
            let producer = if outer {
                "outer".to_owned()
            } else {
                self.value_token(edge.value)
            };
            *bag.entry(format!("{}->{}:{}", producer, self.token(user.id), operand))
                .or_default() += 1;
        }
        bag
    }

    pub fn output_bag(&self) -> BTreeMap<String, u32> {
        let mut bag = BTreeMap::new();
        for inst in self.insts.values() {
            if OUTPUTS.contains(&inst.opcode.as_str()) && self.in_scope(inst.id) {
                *bag.entry(self.output_token(inst)).or_default() += 1;
            }
        }
        bag
    }

    /// Token compared on aligned positions: exits carry their returned or
    /// raised origin, so a changed result is a substitution.
    pub fn aligned_token(&self, inst: &Instruction) -> String {
        if OUTPUTS.contains(&inst.opcode.as_str()) {
            self.output_token(inst)
        } else {
            self.token(inst.id).to_owned()
        }
    }

    /// Exit token with the producer of the returned/raised value.
    pub fn output_token(&self, inst: &Instruction) -> String {
        let value = inst
            .args
            .first()
            .map_or_else(|| "none".to_owned(), |v| self.value_token(*v));
        format!("{}<-{}", self.token(inst.id), value)
    }
}

/// Opcode family: `py.operator.+` and `py.operator.-` share `py.operator`.
pub fn family(opcode: &str) -> &str {
    let mut dots = opcode.match_indices('.').map(|(i, _)| i);
    match (dots.next(), dots.next()) {
        (Some(_), Some(second)) => &opcode[..second],
        _ => opcode,
    }
}

fn token(
    ir: &FunctionIr,
    inst: &Instruction,
    comparators: &BTreeMap<(u64, u64), String>,
) -> String {
    let opcode = inst.opcode.as_str();
    let literal = || {
        inst.results
            .first()
            .and_then(|v| ir.values.get(*v as usize))
            .and_then(|v| v.expr.value())
            .and_then(|e| ir.expressions.get(*e as usize))
            .and_then(|e| e.literal.as_deref())
    };
    match opcode {
        "py.literal" => literal().map_or_else(|| "lit:?".to_owned(), small_literal),
        "py.comparison_operator" => format!(
            "cmp:{}",
            comparators
                .get(&(inst.span.start, inst.span.end))
                .map_or("?", String::as_str)
        ),
        "py.load_builtin" => format!("builtin:{}", literal().unwrap_or("?")),
        "py.name" => match literal() {
            Some(name) if name.len() <= 24 => format!("name:{name}"),
            _ => "name:?".into(),
        },
        "py.slice" => format!("slice:{}", literal().unwrap_or("?")),
        "py.call" | "py.call_opaque" => {
            let target = ir
                .calls
                .iter()
                .find(|call| call.inst == inst.id)
                .and_then(|call| call.targets.value())
                .map_or_else(
                    || "?".to_owned(),
                    |targets| {
                        let mut names: Vec<String> = targets
                            .iter()
                            .map(|t| match t.function {
                                Some(id) if id == ir.id => "self".to_owned(),
                                Some(_) => "local".to_owned(),
                                None => t.symbol.clone(),
                            })
                            .collect();
                        names.sort();
                        names.dedup();
                        names.join("|")
                    },
                );
            // Callee and memory state are not arguments.
            format!("call:{target}/{}", inst.args.len().saturating_sub(2))
        }
        _ if opcode.starts_with("py.operator.")
            || opcode.starts_with("py.literal.")
            || opcode == "py.not_operator" =>
        {
            // Operands only: the trailing argument threads the memory state.
            format!("{opcode}/{}", inst.args.len().saturating_sub(1))
        }
        _ => opcode.to_owned(),
    }
}

/// Exact small literals; long numbers and strings keep only their kind.
fn small_literal(text: &str) -> String {
    match text {
        "true" | "false" | "True" | "False" => format!("lit:bool:{}", text.to_ascii_lowercase()),
        "None" | "none" => "lit:none".into(),
        _ if text.starts_with(|c: char| c.is_ascii_digit() || c == '.') => {
            if text.len() <= 8 {
                format!("lit:num:{}", text.to_ascii_lowercase())
            } else {
                "lit:num".into()
            }
        }
        _ if text.contains(['"', '\'']) => {
            if text.chars().count() <= 14 && !text.chars().any(char::is_control) {
                format!("lit:str:{text}")
            } else {
                "lit:str".into()
            }
        }
        _ if text.len() <= 8 => format!("lit:{text}"),
        _ => "lit:?".into(),
    }
}

/// Comparator chains (`<`, `<=`, `not in`, ...) of comparison instructions,
/// keyed by their exact byte span, from one parse of `source`.
fn comparators<'i>(
    source: &str,
    insts: impl IntoIterator<Item = &'i Instruction>,
) -> BTreeMap<(u64, u64), String> {
    let spans: BTreeSet<(u64, u64)> = insts
        .into_iter()
        .map(|inst| (inst.span.start, inst.span.end))
        .filter(|(start, end)| start < end && *end as usize <= source.len())
        .collect();
    let mut out = BTreeMap::new();
    if spans.is_empty() {
        return out;
    }
    let parsed = sci_frontend_py::PythonFrontend::new().parse("input.py", source);
    let root = parsed.tree().root_node();
    for (start, end) in spans {
        let mut node = root.descendant_for_byte_range(start as usize, end as usize);
        while let Some(current) = node {
            let exact = current.start_byte() as u64 == start && current.end_byte() as u64 == end;
            if exact && current.kind() == "comparison_operator" {
                let mut cursor = current.walk();
                let ops: Vec<&str> = current
                    .children(&mut cursor)
                    .filter(|child| !child.is_named())
                    .map(|child| child.kind())
                    .collect();
                if !ops.is_empty() {
                    out.insert((start, end), ops.join(","));
                }
                break;
            }
            if (current.start_byte() as u64) < start || current.end_byte() as u64 > end {
                break;
            }
            node = current.parent();
        }
    }
    out
}
