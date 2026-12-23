//! Interprocedural six-unit cost propagation and N-hop I/O pattern detection.
//!
//! Every call site is summarized by its targets, formal size bindings, guard, loop
//! multiplicity, SSA dependencies and DB/HTTP effect. Strongly connected components
//! (Tarjan) are condensed; summaries then flow bottom-up on the reverse DAG with size
//! substitution and chained provenance, without any depth limit. The v2 analysis is not
//! touched: this module only reads IR and loop trees.
//!
//! ## Fact vocabulary
//!
//! * `Facts::targets[site]`: `fn:<module>#<id>` names an analyzed function (any module);
//!   any other string is a qualified external symbol resolved through [`CatalogV3`].
//!   Several targets are exclusive alternatives and merge by unit-wise maximum.
//! * `Facts::sizes[site]`: at a call, callee size symbols (`len(p)`, `val(p)`, ...) or
//!   catalog bindings (`len(arg0)`, `result_rows`, ...) mapped to caller expressions; at
//!   any instruction of a loop header, `trip_count`; at a recursive call,
//!   `recursion_activations`; at an allocating instruction, `alloc_bytes`.
//! * `Facts::domains[site]`: positive size symbols, merged per function.
//! * `Facts::sources[site]`: tags, see [`tags`].
use super::catalog::{CallFact, Version};
use super::expr::{self, Domain};
use super::{Bound, CatalogV3, Cause, Cost6, Expr, ResultKind, SymbolId};
use crate::loops::{call_arguments, value_int_literal, value_name, LoopNestTree};
use sci_ir::{
    BlockId, EffectMask, FlowKind, FnId, FunctionIr, InstId, Instruction, Knowledge, ModuleIr,
    ValueId,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SiteKey {
    pub module: String,
    pub function: FnId,
    pub inst: InstId,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Finding {
    pub kind: String,
    pub path: Vec<SiteKey>,
    pub evidence: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Facts {
    pub sizes: BTreeMap<SiteKey, BTreeMap<SymbolId, Expr>>,
    pub targets: BTreeMap<SiteKey, Vec<String>>,
    pub domains: BTreeMap<SiteKey, Domain>,
    pub sources: BTreeMap<SiteKey, Vec<String>>,
}

/// Tags accepted in [`Facts::sources`].
pub mod tags {
    /// The site performs one database round trip per execution.
    pub const DB: &str = "db";
    /// The site performs one HTTP round trip per execution.
    pub const HTTP: &str = "http";
    /// The read returns several rows (a plural result).
    pub const PLURAL: &str = "plural";
    /// Bounded consumption: any of these neutralizes `unpaginated_loop_read`.
    pub const LIMIT: &str = "limit";
    pub const UNIQUE: &str = "unique";
    pub const PAGINATED: &str = "paginated";
    pub const BOUNDED: &str = "bounded";
    /// Neutralizers of repeated I/O.
    pub const BATCHED: &str = "batched";
    pub const CACHED: &str = "cached";
    pub const GUARDED: &str = "guarded";
    /// The resolved target is exact (catalog `target_exact`).
    pub const TARGET_EXACT: &str = "target_exact";
    /// Prefixed catalog facts: `receiver=<type>`, `version=<package>@<x.y.z>`,
    /// `type:<slot>=<type>`, `flag:<name>=<bool>`, `proven:<pred>`, `refuted:<pred>`.
    pub const RECEIVER_PREFIX: &str = "receiver=";
    pub const VERSION_PREFIX: &str = "version=";
    pub const TYPE_PREFIX: &str = "type:";
    pub const FLAG_PREFIX: &str = "flag:";
    pub const PROVEN_PREFIX: &str = "proven:";
    pub const REFUTED_PREFIX: &str = "refuted:";
}

/// Finding kinds.
pub mod kinds {
    pub const N_PLUS_ONE_DB: &str = "n_plus_one_db";
    pub const N_PLUS_ONE_HTTP: &str = "n_plus_one_http";
    pub const REPEATED_INVARIANT_IO: &str = "repeated_invariant_io";
    pub const UNPAGINATED_LOOP_READ: &str = "unpaginated_loop_read";
}

pub trait ExternalCosts {
    fn lookup(&self, site: &SiteKey) -> Option<Cost6>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoExternalCosts;

impl ExternalCosts for NoExternalCosts {
    fn lookup(&self, _site: &SiteKey) -> Option<Cost6> {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportV3 {
    pub version: String,
    pub catalog_sha256: String,
    pub sites: BTreeMap<SiteKey, Cost6>,
    pub totals: BTreeMap<(String, FnId), Cost6>,
    pub findings: Vec<Finding>,
}

/// Maximum number of effect traces kept per function (extra traces are dropped, which
/// can only suppress findings).
pub const MAX_TRACES: usize = 1024;
const SIZE_FUNCTIONS: [&str; 5] = ["len", "val", "rows", "cols", "width"];

type FnKey = (String, FnId);

/// Reference to an analyzed function in `Facts::targets`.
pub fn function_target(module: &str, function: FnId) -> String {
    format!("fn:{module}#{function}")
}

fn parse_function_target(text: &str) -> Option<FnKey> {
    let rest = text.strip_prefix("fn:")?;
    let (module, id) = rest.rsplit_once('#')?;
    Some((module.to_string(), id.parse().ok()?))
}

// ---------------------------------------------------------------------------
// Per-function IR facts.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Effect {
    Db,
    Http,
}

struct Site<'a> {
    key: SiteKey,
    inst: &'a Instruction,
    block: BlockId,
    internal: Vec<FnKey>,
    external: Vec<String>,
    tags: BTreeSet<String>,
    ext_cost: Option<Cost6>,
    ir_exact: bool,
}

struct FnInfo<'a> {
    key: FnKey,
    f: &'a FunctionIr,
    block_of: BTreeMap<InstId, BlockId>,
    defs: BTreeMap<ValueId, (BlockId, &'a Instruction)>,
    tree: LoopNestTree,
    dom: BTreeMap<BlockId, BTreeSet<BlockId>>,
    exits: Vec<BlockId>,
    param_names: Vec<Option<String>>,
    param_taint: Vec<BTreeSet<ValueId>>,
    domain: Domain,
    sites: Vec<Site<'a>>,
}

fn is_call(inst: &Instruction) -> bool {
    inst.opcode.ends_with("call") || inst.opcode.ends_with("call_opaque")
}

/// Value operands: memory state (last argument of memory-touching instructions) excluded.
fn value_operands(inst: &Instruction) -> Vec<ValueId> {
    if inst.opcode == "phi" {
        return inst.phi_inputs.iter().map(|p| p.value).collect();
    }
    let memory = inst.effects.may & (EffectMask::READ | EffectMask::WRITE) != 0;
    let end = if memory {
        inst.args.len().saturating_sub(1)
    } else {
        inst.args.len()
    };
    inst.args[..end].to_vec()
}

fn forward_taint(f: &FunctionIr, seeds: BTreeSet<ValueId>) -> BTreeSet<ValueId> {
    let mut tainted = seeds;
    loop {
        let before = tainted.len();
        for inst in f.blocks.iter().flat_map(|b| &b.insts) {
            if inst.results.iter().all(|r| tainted.contains(r)) {
                continue;
            }
            if value_operands(inst).iter().any(|v| tainted.contains(v)) {
                tainted.extend(inst.results.iter().copied());
            }
        }
        if tainted.len() == before {
            return tainted;
        }
    }
}

fn dominators(f: &FunctionIr) -> BTreeMap<BlockId, BTreeSet<BlockId>> {
    let blocks: BTreeSet<BlockId> = f.blocks.iter().map(|b| b.id).collect();
    let mut preds: BTreeMap<BlockId, Vec<BlockId>> = BTreeMap::new();
    let mut succs: BTreeMap<BlockId, Vec<BlockId>> = BTreeMap::new();
    for e in &f.cfg {
        if let Some(to) =
            e.to.filter(|t| blocks.contains(t) && blocks.contains(&e.from))
        {
            preds.entry(to).or_default().push(e.from);
            succs.entry(e.from).or_default().push(to);
        }
    }
    let mut reachable = BTreeSet::from([f.entry]);
    let mut stack = vec![f.entry];
    while let Some(b) = stack.pop() {
        for s in succs.get(&b).into_iter().flatten() {
            if reachable.insert(*s) {
                stack.push(*s);
            }
        }
    }
    let mut dom: BTreeMap<BlockId, BTreeSet<BlockId>> = reachable
        .iter()
        .map(|b| {
            (
                *b,
                if *b == f.entry {
                    BTreeSet::from([*b])
                } else {
                    reachable.clone()
                },
            )
        })
        .collect();
    loop {
        let mut changed = false;
        for b in &reachable {
            if *b == f.entry {
                continue;
            }
            let mut new: Option<BTreeSet<BlockId>> = None;
            for p in preds.get(b).into_iter().flatten() {
                if let Some(pd) = dom.get(p) {
                    new = Some(match new {
                        None => pd.clone(),
                        Some(acc) => acc.intersection(pd).copied().collect(),
                    });
                }
            }
            let mut new = new.unwrap_or_default();
            new.insert(*b);
            if dom[b] != new {
                dom.insert(*b, new);
                changed = true;
            }
        }
        if !changed {
            return dom;
        }
    }
}

impl<'a> FnInfo<'a> {
    fn new(module: &str, f: &'a FunctionIr, facts: &Facts, external: &dyn ExternalCosts) -> Self {
        let key = (module.to_string(), f.id);
        let mut block_of = BTreeMap::new();
        let mut defs = BTreeMap::new();
        for b in &f.blocks {
            for inst in &b.insts {
                block_of.insert(inst.id, b.id);
                for r in &inst.results {
                    defs.insert(*r, (b.id, inst));
                }
            }
        }
        let dom = dominators(f);
        let mut exits: Vec<BlockId> = f
            .cfg
            .iter()
            .filter(|e| e.kind == FlowKind::Return && dom.contains_key(&e.from))
            .map(|e| e.from)
            .collect();
        exits.sort_unstable();
        exits.dedup();
        let param_names = f.params.iter().map(|p| value_name(f, *p)).collect();
        let param_taint = f
            .params
            .iter()
            .map(|p| forward_taint(f, BTreeSet::from([*p])))
            .collect();
        let mut domain = Domain::default();
        for (_, d) in facts.domains.range(site_range(module, f.id)) {
            domain = domain.union(d);
        }
        let mut info = FnInfo {
            key,
            f,
            block_of,
            defs,
            tree: crate::build_loop_tree(f),
            dom,
            exits,
            param_names,
            param_taint,
            domain,
            sites: Vec::new(),
        };
        info.sites = info.collect_sites(facts, external);
        info
    }

    fn site_key(&self, inst: InstId) -> SiteKey {
        SiteKey {
            module: self.key.0.clone(),
            function: self.key.1,
            inst,
        }
    }

    fn collect_sites(&self, facts: &Facts, external: &dyn ExternalCosts) -> Vec<Site<'a>> {
        let f = self.f;
        let mut out = Vec::new();
        for b in &f.blocks {
            for inst in &b.insts {
                let key = self.site_key(inst.id);
                let ir_site = f.calls.iter().find(|c| c.inst == inst.id);
                let tags: BTreeSet<String> = facts
                    .sources
                    .get(&key)
                    .into_iter()
                    .flatten()
                    .cloned()
                    .collect();
                let ext_cost = external.lookup(&key);
                let fact_targets = facts.targets.get(&key);
                let io_tag = tags.contains(tags::DB) || tags.contains(tags::HTTP);
                if !is_call(inst)
                    && ir_site.is_none()
                    && ext_cost.is_none()
                    && fact_targets.is_none()
                    && !io_tag
                {
                    continue;
                }
                let mut internal = Vec::new();
                let mut externals = Vec::new();
                let mut ir_exact = false;
                if let Some(targets) = fact_targets {
                    for t in targets {
                        match parse_function_target(t) {
                            Some(k) => internal.push(k),
                            None => externals.push(t.clone()),
                        }
                    }
                } else if let Some(site) = ir_site {
                    let (list, exact) = match &site.targets {
                        Knowledge::Exact(t) => (Some(t), true),
                        Knowledge::Approx(t) | Knowledge::Conditional(t, _) => (Some(t), false),
                        Knowledge::Unknown(_) => (None, false),
                    };
                    ir_exact = exact && list.is_some_and(|l| l.len() == 1);
                    for t in list.into_iter().flatten() {
                        match t.function {
                            Some(id) => internal.push((self.key.0.clone(), id)),
                            None => externals.push(t.symbol.clone()),
                        }
                    }
                }
                internal.sort();
                internal.dedup();
                externals.sort();
                externals.dedup();
                out.push(Site {
                    key,
                    inst,
                    block: b.id,
                    internal,
                    external: externals,
                    tags,
                    ext_cost,
                    ir_exact,
                });
            }
        }
        out
    }

    fn is_param(&self, name: &str) -> bool {
        self.param_names.iter().flatten().any(|p| p == name)
    }

    /// Symbol for `func(name)` in this function's scope: formal if `name` is a parameter,
    /// otherwise a module/function-qualified local symbol.
    fn scoped_symbol(&self, func: &str, name: &str) -> SymbolId {
        if self.is_param(name) {
            format!("{func}({name})")
        } else {
            format!("{}#{}:{func}({name})", self.key.0, self.key.1)
        }
    }

    fn formal_symbols(&self) -> BTreeSet<SymbolId> {
        self.param_names
            .iter()
            .flatten()
            .flat_map(|p| SIZE_FUNCTIONS.iter().map(move |f| format!("{f}({p})")))
            .collect()
    }

    fn dominates(&self, a: BlockId, b: BlockId) -> bool {
        self.dom.get(&b).is_some_and(|d| d.contains(&a))
    }

    /// The block runs on every normal completion of the function.
    fn must_execute(&self, block: BlockId) -> bool {
        !self.exits.is_empty() && self.exits.iter().all(|e| self.dominates(block, *e))
    }

    fn latches(&self, region: usize) -> Vec<BlockId> {
        let r = &self.tree.regions[region];
        let mut out: Vec<BlockId> = self
            .f
            .cfg
            .iter()
            .filter(|e| r.back_edges.contains(&e.id))
            .map(|e| e.from)
            .collect();
        if out.is_empty() {
            // Irreducible region: every predecessor of the header inside the region.
            out = self
                .f
                .cfg
                .iter()
                .filter(|e| e.to == Some(r.header) && r.blocks.contains(&e.from))
                .map(|e| e.from)
                .collect();
        }
        out
    }

    /// The block runs on every iteration of the region.
    fn every_iteration(&self, block: BlockId, region: usize) -> bool {
        let latches = self.latches(region);
        !latches.is_empty() && latches.iter().all(|l| self.dominates(block, *l))
    }

    fn header_insts(&self, region: usize) -> impl Iterator<Item = &'a Instruction> + '_ {
        let header = self.tree.regions[region].header;
        self.f
            .blocks
            .iter()
            .filter(move |b| b.id == header)
            .flat_map(|b| &b.insts)
    }

    fn variant_values(&self, region: usize) -> BTreeSet<ValueId> {
        let blocks: BTreeSet<BlockId> = self.tree.regions[region].blocks.iter().copied().collect();
        let mut seeds = BTreeSet::new();
        for b in self.f.blocks.iter().filter(|b| blocks.contains(&b.id)) {
            for inst in &b.insts {
                if inst.opcode.ends_with("iter.next") {
                    seeds.extend(inst.results.iter().copied());
                } else if inst.opcode == "phi" {
                    let own: BTreeSet<ValueId> = inst.results.iter().copied().collect();
                    let carried = inst.phi_inputs.iter().any(|p| {
                        !own.contains(&p.value)
                            && self
                                .defs
                                .get(&p.value)
                                .is_some_and(|(blk, _)| blocks.contains(blk))
                    });
                    if carried {
                        seeds.extend(inst.results.iter().copied());
                    }
                }
            }
        }
        forward_taint(self.f, seeds)
    }

    /// Value consumed by the iteration protocol of the region, if any.
    fn iterated_value(&self, region: usize) -> Option<ValueId> {
        self.header_insts(region)
            .find(|i| i.opcode.ends_with("iter.next"))
            .and_then(|i| i.args.first().copied())
    }

    fn param_deps(&self, values: &BTreeSet<ValueId>) -> BTreeSet<usize> {
        self.param_taint
            .iter()
            .enumerate()
            .filter(|(_, t)| values.iter().any(|v| t.contains(v)))
            .map(|(i, _)| i)
            .collect()
    }

    fn trip_count(&self, region: usize, facts: &Facts) -> Bound {
        for inst in self.header_insts(region) {
            if let Some(e) = facts
                .sizes
                .get(&self.site_key(inst.id))
                .and_then(|m| m.get("trip_count"))
            {
                return Bound::Upper(e.clone());
            }
        }
        use crate::symbolic::BoundExpr;
        match &self.tree.regions[region].bound {
            BoundExpr::Constant(k) => Bound::int(*k as i128),
            BoundExpr::LenOf(name) => Bound::Upper(Expr::size(self.scoped_symbol("len", name))),
            BoundExpr::Param(name) => Bound::Upper(Expr::size(self.scoped_symbol("val", name))),
            _ => Bound::Unknown(Cause::Unsupported),
        }
    }

    fn site_index(&self, inst: InstId) -> Option<usize> {
        self.sites.iter().position(|s| s.inst.id == inst)
    }
}

fn site_range(module: &str, function: FnId) -> std::ops::RangeInclusive<SiteKey> {
    SiteKey {
        module: module.to_string(),
        function,
        inst: 0,
    }..=SiteKey {
        module: module.to_string(),
        function,
        inst: InstId::MAX,
    }
}

// ---------------------------------------------------------------------------
// Summaries.

#[derive(Debug, Clone)]
struct Trace {
    effect: Effect,
    /// Sites from the root site (in the summarized function) down to the terminal.
    path: Vec<SiteKey>,
    /// Values at the root site the terminal effect depends on (`None`: unknown).
    root_values: Option<BTreeSet<ValueId>>,
    /// Root site runs on every normal completion of its function.
    root_must_execute: bool,
    /// Some hop strictly below the root may be skipped.
    guarded_below: bool,
    /// Every hop has a single exact internal target.
    exact: bool,
    neutralizers: BTreeSet<String>,
    plural: bool,
    bounded: bool,
}

#[derive(Debug, Clone)]
struct Summary {
    cost: Cost6,
    traces: Vec<Trace>,
    returns_db: bool,
    formals: BTreeSet<SymbolId>,
    params: Vec<Option<String>>,
}

struct Analysis<'a, 'f> {
    facts: &'a Facts,
    catalog: &'a CatalogV3,
    infos: BTreeMap<FnKey, FnInfo<'f>>,
    summaries: BTreeMap<FnKey, Summary>,
    sites: BTreeMap<SiteKey, Cost6>,
    findings: BTreeMap<(String, Vec<SiteKey>), Vec<String>>,
}

fn leaf_io_cost(tags: &BTreeSet<String>, reason: &str) -> Option<Cost6> {
    let db = tags.contains(tags::DB);
    let http = tags.contains(tags::HTTP);
    if !db && !http {
        return None;
    }
    let unknown = Bound::Unknown(Cause::Unresolved(reason.to_string()));
    Some(Cost6 {
        cpu_ops: unknown.clone(),
        peak_ram_bytes: unknown.clone(),
        alloc_volume_bytes: unknown.clone(),
        db_roundtrips: Bound::int(db as i128),
        http_roundtrips: Bound::int(http as i128),
        sql_rows_scanned: if db { unknown } else { Bound::zero() },
    })
}

fn proven_positive(bound: &Bound, domain: &Domain) -> bool {
    matches!(bound, Bound::Upper(e) if expr::is_provably_positive(e, domain))
}

impl<'f> Analysis<'_, 'f> {
    fn call_fact(&self, info: &FnInfo<'f>, site: &Site<'f>, symbol: &str) -> CallFact {
        let mut fact = CallFact {
            symbol: symbol.to_string(),
            target_exact: site.tags.contains(tags::TARGET_EXACT) || site.ir_exact,
            domain: info.domain.clone(),
            bindings: self.facts.sizes.get(&site.key).cloned().unwrap_or_default(),
            ..CallFact::default()
        };
        for tag in &site.tags {
            if let Some(r) = tag.strip_prefix(tags::RECEIVER_PREFIX) {
                fact.receiver = Some(r.to_string());
            } else if let Some(v) = tag.strip_prefix(tags::VERSION_PREFIX) {
                if let Some((pkg, ver)) = v.split_once('@') {
                    if let Ok(ver) = Version::parse(ver) {
                        fact.versions.insert(pkg.to_string(), ver);
                    }
                }
            } else if let Some(t) = tag.strip_prefix(tags::TYPE_PREFIX) {
                if let Some((slot, ty)) = t.split_once('=') {
                    fact.slot_types.insert(slot.to_string(), ty.to_string());
                }
            } else if let Some(t) = tag.strip_prefix(tags::FLAG_PREFIX) {
                if let Some((name, v)) = t.split_once('=') {
                    if let Ok(v) = v.parse() {
                        fact.flags.insert(name.to_string(), v);
                    }
                }
            } else if let Some(p) = tag.strip_prefix(tags::PROVEN_PREFIX) {
                fact.proven.insert(p.to_string());
            } else if let Some(p) = tag.strip_prefix(tags::REFUTED_PREFIX) {
                fact.refuted.insert(p.to_string());
            }
        }
        fact
    }

    /// Substitute a callee summary at a call site.
    fn instantiate(&self, info: &FnInfo<'f>, site: &Site<'f>, callee: &Summary) -> Cost6 {
        let mut map: BTreeMap<SymbolId, Expr> = BTreeMap::new();
        let actuals = call_arguments(site.inst);
        for (j, name) in callee.params.iter().enumerate() {
            let (Some(name), Some(actual)) = (name, actuals.get(j)) else {
                continue;
            };
            for func in SIZE_FUNCTIONS {
                let formal = format!("{func}({name})");
                if !callee.formals.contains(&formal) {
                    continue;
                }
                let value = if func == "val" {
                    value_int_literal(info.f, *actual).map(|k| Expr::int(k.max(0) as i128))
                } else {
                    None
                };
                let value = value.or_else(|| {
                    let literal_len = info.defs.get(actual).and_then(|(_, def)| {
                        (func == "len" && def.opcode.starts_with("py.literal."))
                            .then(|| Expr::int(def.args.len() as i128))
                    });
                    literal_len.or_else(|| {
                        value_name(info.f, *actual)
                            .filter(|n| !n.starts_with('"'))
                            .map(|n| Expr::size(info.scoped_symbol(func, &n)))
                    })
                });
                if let Some(v) = value {
                    map.insert(formal, v);
                }
            }
        }
        if let Some(explicit) = self.facts.sizes.get(&site.key) {
            for (k, v) in explicit {
                map.insert(k.clone(), v.clone());
            }
        }
        callee.cost.map(|_, b| {
            let b = b.map_expr(|e| expr::subst(e, &map, &info.domain));
            if let Some(e) = b.expr() {
                if let Some(free) = e.symbols().intersection(&callee.formals).next() {
                    return Bound::Unknown(Cause::Unresolved(free.clone()));
                }
            }
            b
        })
    }

    /// Cost of one execution of a site, and the bytes it retains when known.
    fn site_cost(
        &self,
        info: &FnInfo<'f>,
        site: &Site<'f>,
        scc: &BTreeSet<FnKey>,
    ) -> (Cost6, Option<Bound>) {
        let dom = &info.domain;
        if let Some(cost) = &site.ext_cost {
            return (cost.clone(), None);
        }
        let mut alternatives: Vec<(Cost6, Option<Bound>)> = Vec::new();
        for target in &site.internal {
            let call = Cost6 {
                cpu_ops: Bound::int(1),
                ..Cost6::zero()
            };
            if scc.contains(target) {
                // Accounted for by the recursion multiplier of the component.
                alternatives.push((call, Some(Bound::zero())));
                continue;
            }
            let cost = match self.summaries.get(target) {
                Some(summary) => self.instantiate(info, site, summary),
                None => Cost6::unknown(Cause::Unresolved(function_target(&target.0, target.1))),
            };
            alternatives.push((call.add_in(&cost, dom), None));
        }
        for symbol in &site.external {
            let fact = self.call_fact(info, site, symbol);
            let resolved = match self.catalog.resolve(&fact) {
                Ok(Some((cost, retained))) => (cost, Some(retained)),
                Ok(None) => (
                    leaf_io_cost(&site.tags, symbol)
                        .unwrap_or_else(|| Cost6::unknown(Cause::Unresolved(symbol.clone()))),
                    None,
                ),
                Err(_) => (Cost6::unknown(Cause::Unsupported), None),
            };
            alternatives.push(resolved);
        }
        if alternatives.is_empty() {
            let reason = format!("opaque call {}", site.inst.opcode);
            let cost = leaf_io_cost(&site.tags, &reason)
                .unwrap_or_else(|| Cost6::unknown(Cause::Unresolved(reason)));
            return (cost, None);
        }
        let mut iter = alternatives.into_iter();
        let (mut cost, mut retained) = iter.next().expect("non-empty");
        for (c, r) in iter {
            cost = Cost6::branch_max_in(&cost, &c, dom);
            retained = match (retained, r) {
                (Some(a), Some(b)) => Some(a.max(&b, dom)),
                _ => None,
            };
        }
        (cost, retained)
    }

    fn inst_cost(&self, info: &FnInfo<'f>, inst: &Instruction) -> (Cost6, Option<Bound>) {
        if matches!(inst.opcode.as_str(), "phi" | "mem.state") {
            return (Cost6::zero(), Some(Bound::zero()));
        }
        let mut cost = Cost6 {
            cpu_ops: Bound::int(1),
            ..Cost6::zero()
        };
        let mut retained = Some(Bound::zero());
        if inst.allocation.is_some() {
            let bytes = self
                .facts
                .sizes
                .get(&info.site_key(inst.id))
                .and_then(|m| m.get("alloc_bytes"))
                .map(|e| Bound::Upper(e.clone()))
                .unwrap_or(Bound::Unknown(Cause::Unsupported));
            cost.peak_ram_bytes = bytes.clone();
            cost.alloc_volume_bytes = bytes;
            retained = None;
        }
        (cost, retained)
    }

    /// Body cost of a function: loops via the loop tree, everything else in sequence.
    fn body_cost(
        &mut self,
        info: &FnInfo<'f>,
        scc: &BTreeSet<FnKey>,
    ) -> (Cost6, BTreeMap<InstId, Cost6>) {
        let mut per_inst: BTreeMap<InstId, (Cost6, Option<Bound>)> = BTreeMap::new();
        let mut site_costs = BTreeMap::new();
        for b in &info.f.blocks {
            for inst in &b.insts {
                let entry = match info.site_index(inst.id) {
                    Some(i) => {
                        let (c, r) = self.site_cost(info, &info.sites[i], scc);
                        site_costs.insert(inst.id, c.clone());
                        (c, r)
                    }
                    None => self.inst_cost(info, inst),
                };
                per_inst.insert(inst.id, entry);
            }
        }
        let tree = &info.tree;
        let innermost: BTreeMap<InstId, Option<usize>> = info
            .block_of
            .iter()
            .map(|(i, b)| (*i, tree.innermost_region(*b)))
            .collect();
        let dom = &info.domain;
        // Regions sorted deepest first so children are ready before parents.
        let mut order: Vec<usize> = (0..tree.regions.len()).collect();
        order.sort_by_key(|r| std::cmp::Reverse(tree.regions[*r].depth));
        let mut region_cost: BTreeMap<usize, (Cost6, Option<Bound>)> = BTreeMap::new();
        let sum = |items: Vec<(Cost6, Option<Bound>)>| -> (Cost6, Option<Bound>) {
            let mut acc = (Cost6::zero(), Some(Bound::zero()));
            for (c, r) in items {
                let live = acc.0.peak_ram_bytes.clone();
                acc.0 = Cost6::seq_in(&acc.0, &c, &live, dom);
                acc.1 = match (acc.1, r) {
                    (Some(a), Some(b)) => Some(a.add(&b, dom)),
                    _ => None,
                };
            }
            acc
        };
        for r in order {
            let mut items: Vec<(Cost6, Option<Bound>)> = per_inst
                .iter()
                .filter(|(i, _)| innermost[*i] == Some(r))
                .map(|(_, v)| v.clone())
                .collect();
            items.extend(
                tree.regions
                    .iter()
                    .filter(|c| c.parent == Some(r))
                    .map(|c| region_cost[&c.id].clone()),
            );
            let (body, retained) = sum(items);
            let n = info.trip_count(r, self.facts);
            let cost = Cost6::loop_bound_in(&n, &body, retained.as_ref(), dom);
            let retained_total = retained.map(|b| n.mul(&b, dom));
            region_cost.insert(r, (cost, retained_total));
        }
        let mut items: Vec<(Cost6, Option<Bound>)> = per_inst
            .iter()
            .filter(|(i, _)| innermost[*i].is_none())
            .map(|(_, v)| v.clone())
            .collect();
        items.extend(tree.roots.iter().map(|r| region_cost[r].clone()));
        (sum(items).0, site_costs)
    }

    fn classify_terminal(&self, info: &FnInfo<'f>, site: &Site<'f>) -> Vec<Effect> {
        let mut out = BTreeSet::new();
        if site.tags.contains(tags::DB) {
            out.insert(Effect::Db);
        }
        if site.tags.contains(tags::HTTP) {
            out.insert(Effect::Http);
        }
        // Leaf costs (external or catalog) prove the effect when its count is positive.
        if site.internal.is_empty() {
            let leaf = site.ext_cost.clone().or_else(|| {
                (site.external.len() == 1)
                    .then(|| {
                        let fact = self.call_fact(info, site, &site.external[0]);
                        self.catalog.resolve(&fact).ok().flatten().map(|(c, _)| c)
                    })
                    .flatten()
            });
            if let Some(cost) = leaf {
                if proven_positive(&cost.db_roundtrips, &info.domain) {
                    out.insert(Effect::Db);
                }
                if proven_positive(&cost.http_roundtrips, &info.domain) {
                    out.insert(Effect::Http);
                }
            }
        }
        out.into_iter().collect()
    }

    fn terminal_props(&self, site: &Site<'f>) -> (bool, bool) {
        let plural = site.tags.contains(tags::PLURAL)
            || site.external.iter().any(|s| {
                matches!(
                    self.catalog.result_kind(s),
                    Some(ResultKind::Materialized | ResultKind::Stream)
                )
            });
        let constant_rows = site.ext_cost.as_ref().is_some_and(
            |c| matches!(&c.sql_rows_scanned, Bound::Upper(e) if e.as_constant().is_some()),
        );
        let bounded = constant_rows
            || [tags::LIMIT, tags::UNIQUE, tags::PAGINATED, tags::BOUNDED]
                .iter()
                .any(|t| site.tags.contains(*t));
        (plural, bounded)
    }

    fn neutralizers(site: &Site<'f>) -> BTreeSet<String> {
        [tags::BATCHED, tags::CACHED, tags::GUARDED]
            .iter()
            .filter(|t| site.tags.contains(**t))
            .map(|t| {
                format!(
                    "{t}@{}#{}:{}",
                    site.key.module, site.key.function, site.key.inst
                )
            })
            .collect()
    }

    fn traces(&self, info: &FnInfo<'f>, scc: &BTreeSet<FnKey>) -> (Vec<Trace>, bool) {
        let mut traces = Vec::new();
        let mut db_seeds = BTreeSet::new();
        for site in &info.sites {
            let must = info.must_execute(site.block);
            let operands: BTreeSet<ValueId> = value_operands(site.inst).into_iter().collect();
            let effects = self.classify_terminal(info, site);
            if effects.contains(&Effect::Db) {
                db_seeds.extend(site.inst.results.iter().copied());
            }
            let (plural, bounded) = self.terminal_props(site);
            for effect in effects {
                traces.push(Trace {
                    effect,
                    path: vec![site.key.clone()],
                    root_values: Some(operands.clone()),
                    root_must_execute: must,
                    guarded_below: false,
                    exact: true,
                    neutralizers: Self::neutralizers(site),
                    plural,
                    bounded,
                });
            }
            if site.ext_cost.is_some() {
                continue;
            }
            let single = site.internal.len() == 1 && site.external.is_empty();
            let actuals = call_arguments(site.inst);
            for target in site.internal.iter().filter(|t| !scc.contains(*t)) {
                let Some(callee) = self.summaries.get(target) else {
                    continue;
                };
                if callee.returns_db {
                    db_seeds.extend(site.inst.results.iter().copied());
                }
                let callee_info = &self.infos[target];
                for t in &callee.traces {
                    if traces.len() >= MAX_TRACES {
                        break;
                    }
                    let root_values = t.root_values.as_ref().map(|vals| {
                        callee_info
                            .param_deps(vals)
                            .into_iter()
                            .filter_map(|j| actuals.get(j).copied())
                            .collect::<BTreeSet<_>>()
                    });
                    let mut path = vec![site.key.clone()];
                    path.extend(t.path.iter().cloned());
                    let mut neutralizers = t.neutralizers.clone();
                    neutralizers.extend(Self::neutralizers(site));
                    traces.push(Trace {
                        effect: t.effect,
                        path,
                        root_values,
                        root_must_execute: must,
                        guarded_below: t.guarded_below || !t.root_must_execute,
                        exact: t.exact && single,
                        neutralizers,
                        plural: t.plural,
                        bounded: t.bounded,
                    });
                }
            }
        }
        let db_taint = forward_taint(info.f, db_seeds);
        let returns_db = info.f.blocks.iter().flat_map(|b| &b.insts).any(|i| {
            i.opcode.ends_with("return") && value_operands(i).iter().any(|v| db_taint.contains(v))
        });
        (traces, returns_db)
    }

    fn detect(&mut self, info: &FnInfo<'f>, traces: &[Trace]) {
        let tree = &info.tree;
        for t in traces {
            let root = &t.path[0];
            let Some(&block) = info.block_of.get(&root.inst) else {
                continue;
            };
            // Innermost loop first.
            let mut regions = tree.enclosing_regions(block);
            regions.reverse();
            for r in regions {
                if !t.exact
                    || t.guarded_below
                    || !t.neutralizers.is_empty()
                    || !info.every_iteration(block, r)
                {
                    continue;
                }
                let n = info.trip_count(r, self.facts);
                if n.expr().is_some_and(|e| e.as_constant().is_some()) {
                    continue; // a constant trip count is not a scaling pattern
                }
                let variant = info.variant_values(r);
                let dependent = t
                    .root_values
                    .as_ref()
                    .map(|vals| vals.iter().any(|v| variant.contains(v)));
                let header = tree.regions[r].header;
                let factor = match &n {
                    Bound::Unknown(c) => format!("trip_count=unknown({c:?})"),
                    b => format!("trip_count={}", b.expr().expect("known")),
                };
                let mut evidence = vec![
                    format!("loop={}#{}:block{}", info.key.0, info.key.1, header),
                    factor,
                    format!("hops={}", t.path.len() - 1),
                    format!(
                        "terminal={}#{}:{}",
                        t.path.last().expect("non-empty").module,
                        t.path.last().expect("non-empty").function,
                        t.path.last().expect("non-empty").inst
                    ),
                    format!(
                        "effect={}",
                        match t.effect {
                            Effect::Db => "db",
                            Effect::Http => "http",
                        }
                    ),
                ];
                match dependent {
                    Some(true) => {
                        let kind = match t.effect {
                            Effect::Db => kinds::N_PLUS_ONE_DB,
                            Effect::Http => kinds::N_PLUS_ONE_HTTP,
                        };
                        let mut ev = evidence.clone();
                        ev.push("dependency=ssa(loop-variant argument)".into());
                        if t.effect == Effect::Db {
                            ev.push(self.one_plus_n(info, r));
                        }
                        self.emit(kind, &t.path, ev);
                    }
                    Some(false) => {
                        let mut ev = evidence.clone();
                        ev.push("dependency=none(loop-invariant arguments)".into());
                        self.emit(kinds::REPEATED_INVARIANT_IO, &t.path, ev);
                    }
                    None => {}
                }
                if t.effect == Effect::Db && t.plural && !t.bounded {
                    evidence.push("read=plural without limit/unique/pagination/bound".into());
                    self.emit(kinds::UNPAGINATED_LOOP_READ, &t.path, evidence);
                }
            }
        }
    }

    fn one_plus_n(&self, info: &FnInfo<'f>, region: usize) -> String {
        let Some(iterated) = info.iterated_value(region) else {
            return "pattern=n".into();
        };
        for site in &info.sites {
            let from_db = self.classify_terminal(info, site).contains(&Effect::Db)
                || site
                    .internal
                    .iter()
                    .any(|t| self.summaries.get(t).is_some_and(|s| s.returns_db));
            if !from_db {
                continue;
            }
            let taint = forward_taint(info.f, site.inst.results.iter().copied().collect());
            if taint.contains(&iterated) {
                return format!(
                    "pattern=1+n(outer list loaded by db at {}#{}:{})",
                    site.key.module, site.key.function, site.key.inst
                );
            }
        }
        "pattern=n".into()
    }

    fn emit(&mut self, kind: &str, path: &[SiteKey], evidence: Vec<String>) {
        // A longer path ending with an already reported path of the same kind is the
        // same pattern seen from a caller.
        let equivalent = self.findings.keys().any(|(k, p)| {
            k == kind && p.len() <= path.len() && path[path.len() - p.len()..] == p[..]
        });
        if !equivalent {
            self.findings
                .insert((kind.to_string(), path.to_vec()), evidence);
        }
    }
}

/// Tarjan's strongly connected components, iterative; components come out callees first.
fn tarjan(nodes: &[FnKey], edges: &BTreeMap<FnKey, BTreeSet<FnKey>>) -> Vec<Vec<FnKey>> {
    let index_of: BTreeMap<&FnKey, usize> = nodes.iter().enumerate().map(|(i, k)| (k, i)).collect();
    let succ: Vec<Vec<usize>> = nodes
        .iter()
        .map(|k| {
            edges
                .get(k)
                .into_iter()
                .flatten()
                .filter_map(|t| index_of.get(t).copied())
                .collect()
        })
        .collect();
    let n = nodes.len();
    let mut index = vec![usize::MAX; n];
    let mut low = vec![0; n];
    let mut on_stack = vec![false; n];
    let mut stack = Vec::new();
    let mut next = 0;
    let mut out = Vec::new();
    for start in 0..n {
        if index[start] != usize::MAX {
            continue;
        }
        let mut work: Vec<(usize, usize)> = vec![(start, 0)];
        index[start] = next;
        low[start] = next;
        next += 1;
        stack.push(start);
        on_stack[start] = true;
        while let Some(&mut (v, ref mut i)) = work.last_mut() {
            if *i < succ[v].len() {
                let w = succ[v][*i];
                *i += 1;
                if index[w] == usize::MAX {
                    index[w] = next;
                    low[w] = next;
                    next += 1;
                    stack.push(w);
                    on_stack[w] = true;
                    work.push((w, 0));
                } else if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
            } else {
                work.pop();
                if let Some(&(parent, _)) = work.last() {
                    low[parent] = low[parent].min(low[v]);
                }
                if low[v] == index[v] {
                    let mut component = Vec::new();
                    loop {
                        let w = stack.pop().expect("tarjan stack");
                        on_stack[w] = false;
                        component.push(nodes[w].clone());
                        if w == v {
                            break;
                        }
                    }
                    component.sort();
                    out.push(component);
                }
            }
        }
    }
    out
}

pub fn analyze_v3(
    modules: &[ModuleIr],
    facts: &Facts,
    catalog: &CatalogV3,
    external: &dyn ExternalCosts,
) -> ReportV3 {
    let mut infos = BTreeMap::new();
    for module in modules {
        for function in &module.functions {
            let Some(file) = module.files.iter().find(|f| f.id == function.span.file) else {
                continue;
            };
            let info = FnInfo::new(&file.path, function, facts, external);
            infos.insert(info.key.clone(), info);
        }
    }
    let nodes: Vec<FnKey> = infos.keys().cloned().collect();
    let edges: BTreeMap<FnKey, BTreeSet<FnKey>> = infos
        .iter()
        .map(|(k, info)| {
            (
                k.clone(),
                info.sites
                    .iter()
                    .flat_map(|s| s.internal.iter().cloned())
                    .collect(),
            )
        })
        .collect();
    let components = tarjan(&nodes, &edges);
    let mut analysis = Analysis {
        facts,
        catalog,
        infos,
        summaries: BTreeMap::new(),
        sites: BTreeMap::new(),
        findings: BTreeMap::new(),
    };
    for component in components {
        let scc: BTreeSet<FnKey> = component.iter().cloned().collect();
        let recursive = component.len() > 1
            || component
                .iter()
                .any(|k| edges.get(k).is_some_and(|e| e.contains(k)));
        let mut bodies = Vec::new();
        for key in &component {
            let info = analysis.infos.remove(key).expect("analyzed function");
            let (cost, site_costs) = analysis.body_cost(&info, &scc);
            let (traces, returns_db) = analysis.traces(&info, &scc);
            analysis.detect(&info, &traces);
            for (inst, c) in site_costs {
                analysis.sites.insert(info.site_key(inst), c);
            }
            bodies.push((key.clone(), cost, traces, returns_db, info.formal_symbols()));
            analysis.infos.insert(key.clone(), info);
        }
        let multiplier = if recursive {
            let activations = component.iter().find_map(|k| {
                let info = &analysis.infos[k];
                info.sites
                    .iter()
                    .filter(|s| s.internal.iter().any(|t| scc.contains(t)))
                    .find_map(|s| {
                        facts
                            .sizes
                            .get(&s.key)
                            .and_then(|m| m.get("recursion_activations"))
                    })
                    .cloned()
            });
            Some(match activations {
                Some(e) => Bound::Upper(e),
                None => Bound::Unknown(Cause::Unsupported),
            })
        } else {
            None
        };
        let combined = multiplier.as_ref().map(|m| {
            let domain = component
                .iter()
                .fold(Domain::default(), |d, k| d.union(&analysis.infos[k].domain));
            let total = bodies
                .iter()
                .fold(Cost6::zero(), |acc, b| acc.add_in(&b.1, &domain));
            total.scale_in(m, &domain)
        });
        for (key, cost, traces, returns_db, formals) in bodies {
            let info = &analysis.infos[&key];
            let summary = Summary {
                cost: combined.clone().unwrap_or(cost),
                traces,
                returns_db,
                formals,
                params: info.param_names.clone(),
            };
            analysis.summaries.insert(key, summary);
        }
    }
    let totals = analysis
        .summaries
        .iter()
        .map(|(k, s)| (k.clone(), s.cost.clone()))
        .collect();
    let mut findings: Vec<Finding> = analysis
        .findings
        .into_iter()
        .map(|((kind, path), evidence)| Finding {
            kind,
            path,
            evidence,
        })
        .collect();
    findings.sort();
    ReportV3 {
        version: "3".into(),
        catalog_sha256: catalog.sha256(),
        sites: analysis.sites,
        totals,
        findings,
    }
}
