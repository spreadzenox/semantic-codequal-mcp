//! Bottom-up interprocedural module cost analysis.

use crate::catalog::{CatalogEntry, CostSummary, Precondition, PreconditionKind, SummaryCatalog};
use crate::cost::{
    AmplificationFactor, AmplifiedCost, CallPathFrame, CallPathTrace, IntrinsicCost,
    OpaqueDependency, Recurrence, Shrink, SiteCost,
};
use crate::hotspot::{AmplificationStep, AmplificationStepKind, AntiPattern, OptimizationHotspot};
use crate::loops::{
    call_arguments, call_symbol, definition_map, method_descriptor, value_int_literal, value_name,
    LoopKind, LoopNestTree,
};
use crate::symbolic::{BoundExpr, CostBound, CostStatus, CostUnit, OptimalityGap, SymbolicCost};
use sci_ir::*;
use std::collections::{BTreeMap, BTreeSet};

const CONTAINER_HEADER_BYTES: u64 = 16;
const POINTER_BYTES: u64 = 8;
const MAX_PROPAGATION_STEPS: usize = 256;
const MAX_EXPORTS_PER_FUNCTION: usize = 128;
/// Bytes per element reference of a Python container.
pub const ELEMENT_BYTES: u64 = POINTER_BYTES;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MatrixShape {
    pub rows: String,
    pub cols: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SizeBound {
    pub min: u64,
    pub max: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AnalysisOptions {
    pub shapes: BTreeMap<String, MatrixShape>,
    pub size_bounds: BTreeMap<String, SizeBound>,
}

impl AnalysisOptions {
    pub fn with_shape(
        mut self,
        name: impl Into<String>,
        rows: impl Into<String>,
        cols: impl Into<String>,
    ) -> Self {
        self.shapes.insert(
            name.into(),
            MatrixShape {
                rows: rows.into(),
                cols: cols.into(),
            },
        );
        self
    }

    pub fn with_size_bound(mut self, name: impl Into<String>, min: u64, max: u64) -> Self {
        self.size_bounds.insert(name.into(), SizeBound { min, max });
        self
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FunctionCostSummary {
    pub function: FnId,
    pub name: Option<String>,
    pub span: Span,
    pub loop_tree: LoopNestTree,
    pub cpu: CostBound,
    pub cumulative_alloc_bytes: CostBound,
    pub peak_extra_bytes: CostBound,
    pub input_bytes: Option<CostBound>,
    pub output_bytes: Option<CostBound>,
    pub sites: Vec<SiteCost>,
    pub opaque_symbols: Vec<SymbolId>,
    pub unknown_reasons: Vec<String>,
    pub recursion_cycle: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModuleCostReport {
    pub catalog_version: String,
    pub functions: Vec<FunctionCostSummary>,
    pub hotspots: Vec<OptimizationHotspot>,
    pub call_paths: Vec<CallPathTrace>,
    pub opaque_dependencies: Vec<OpaqueDependency>,
    pub recursion_cycles: Vec<Vec<FnId>>,
}

impl ModuleCostReport {
    pub fn function(&self, id: FnId) -> Option<&FunctionCostSummary> {
        self.functions.iter().find(|summary| summary.function == id)
    }

    pub fn function_by_name(&self, name: &str) -> Option<&FunctionCostSummary> {
        self.functions
            .iter()
            .find(|summary| summary.name.as_deref() == Some(name))
    }

    pub fn hotspots_for_function(&self, id: FnId) -> Vec<&OptimizationHotspot> {
        self.hotspots
            .iter()
            .filter(|hotspot| hotspot.function == id || hotspot.intrinsic_function == id)
            .collect()
    }

    pub fn deterministic_fingerprint(&self) -> String {
        blake3::hash(format!("{self:?}").as_bytes())
            .to_hex()
            .to_string()
    }
}

pub struct ModuleCostAnalyzer<'a> {
    module: &'a ModuleIr,
    sources: BTreeMap<FileId, &'a str>,
    catalog: SummaryCatalog,
    options: AnalysisOptions,
}

impl<'a> ModuleCostAnalyzer<'a> {
    pub fn new(module: &'a ModuleIr) -> Self {
        Self {
            module,
            sources: BTreeMap::new(),
            catalog: SummaryCatalog::new(),
            options: AnalysisOptions::default(),
        }
    }

    pub fn with_source_text(module: &'a ModuleIr, source: &'a str) -> Self {
        Self::new(module).with_source(0, source)
    }

    pub fn with_source(mut self, file: FileId, source: &'a str) -> Self {
        self.sources.insert(file, source);
        self
    }

    pub fn with_catalog(mut self, catalog: SummaryCatalog) -> Self {
        self.catalog = catalog;
        self
    }

    pub fn with_options(mut self, options: AnalysisOptions) -> Self {
        self.options = options;
        self
    }

    pub fn catalog(&self) -> &SummaryCatalog {
        &self.catalog
    }

    pub fn analyze(&self) -> ModuleCostReport {
        let functions: BTreeMap<FnId, &FunctionIr> = self
            .module
            .functions
            .iter()
            .map(|function| (function.id, function))
            .collect();
        let names = collect_function_names(self.module);
        let mut aliases = BTreeMap::new();
        for source in self.sources.values() {
            parse_imports(source, &mut aliases);
        }
        // Also recover import aliases from the module IR when source is absent.
        if let Some(module_fn) = functions.get(&0) {
            extract_ir_import_aliases(module_fn, &mut aliases);
        }

        let call_graph = build_function_call_graph(&functions);
        let sccs = tarjan_scc(&functions, &call_graph);
        let cyclic = cyclic_components(&functions, &call_graph, &sccs);
        let order = component_order(&sccs, &call_graph);

        let mut internal: BTreeMap<FnId, InternalSummary> = BTreeMap::new();
        let mut opaque_dependencies = Vec::new();
        let mut hotspots = Vec::new();
        let mut call_paths = Vec::new();
        let mut recursion_cycles = Vec::new();
        let mut recurrences: BTreeMap<FnId, Recurrence> = BTreeMap::new();

        for component_indices in order {
            let component: Vec<FnId> = {
                let mut ids: Vec<FnId> = sccs[component_indices]
                    .iter()
                    .map(|&index| functions[&index].id)
                    .collect();
                ids.sort_unstable();
                ids
            };
            let is_cyclic = cyclic.iter().any(|cycle| {
                let set: Vec<FnId> = cycle.clone();
                set == component
            });
            if is_cyclic {
                recursion_cycles.push(component.clone());
                for &fn_id in &component {
                    let function = functions[&fn_id];
                    let loop_tree = LoopNestTree::from_function(function);
                    let reason = format!(
                        "recursive call cycle without justified decreasing measure: {:?}",
                        component
                    );
                    let cpu = CostBound::unknown(CostUnit::Operations, reason.clone());
                    let cumulative = CostBound::unknown(CostUnit::Bytes, reason.clone());
                    let peak = CostBound::unknown(CostUnit::Bytes, reason);
                    internal.insert(
                        fn_id,
                        InternalSummary {
                            params: function
                                .params
                                .iter()
                                .filter_map(|param| value_name(function, *param))
                                .collect(),
                            summary: FunctionCostSummary {
                                function: fn_id,
                                name: names.get(&fn_id).cloned(),
                                span: function.span.clone(),
                                loop_tree,
                                cpu,
                                cumulative_alloc_bytes: cumulative,
                                peak_extra_bytes: peak,
                                input_bytes: None,
                                output_bytes: None,
                                sites: vec![],
                                opaque_symbols: vec![],
                                unknown_reasons: vec![format!(
                                    "recursive SCC {:?} has no bounded recurrence",
                                    component
                                )],
                                recursion_cycle: true,
                            },
                            exports: vec![],
                        },
                    );
                }
                // Body sites only, to localise hotspots and feed features:
                // costs, hotspots and dependencies of the cycle stay Unknown.
                for &fn_id in &component {
                    let function = functions[&fn_id];
                    let result = analyze_function(
                        function,
                        &names,
                        &aliases,
                        &self.catalog,
                        &self.options,
                        &self.sources,
                        &internal,
                    );
                    let (recursive_calls, recurrence) = recurrence_of(function, &component);
                    let mut sites = result.summary.summary.sites;
                    for site in &mut sites {
                        if recursive_calls.contains(&site.inst) {
                            site.recurrence = Some(recurrence.clone());
                        }
                    }
                    if let Some(entry) = internal.get_mut(&fn_id) {
                        entry.summary.sites = sites;
                    }
                    recurrences.insert(fn_id, recurrence);
                }
                continue;
            }
            for &fn_id in &component {
                let function = functions[&fn_id];
                let result = analyze_function(
                    function,
                    &names,
                    &aliases,
                    &self.catalog,
                    &self.options,
                    &self.sources,
                    &internal,
                );
                opaque_dependencies.extend(result.opaque_dependencies);
                hotspots.extend(result.hotspots);
                call_paths.extend(result.call_paths);
                let mut summary = result.summary;
                annotate_recursive_calls(function, &mut summary.summary.sites, &recurrences);
                internal.insert(fn_id, summary);
            }
        }

        let mut function_summaries: Vec<FunctionCostSummary> = internal
            .values()
            .map(|value| value.summary.clone())
            .collect();
        function_summaries.sort_by_key(|summary| summary.function);

        hotspots.sort_by(|left, right| {
            (
                left.rule_id.as_str(),
                left.function,
                left.intrinsic_function,
                left.intrinsic_span.file,
                left.intrinsic_span.start,
                left.intrinsic_span.end,
                left.before_class.as_str(),
                left.after_class.as_str(),
                format!("{:?}", left.amplification_path),
            )
                .cmp(&(
                    right.rule_id.as_str(),
                    right.function,
                    right.intrinsic_function,
                    right.intrinsic_span.file,
                    right.intrinsic_span.start,
                    right.intrinsic_span.end,
                    right.before_class.as_str(),
                    right.after_class.as_str(),
                    format!("{:?}", right.amplification_path),
                ))
        });
        hotspots.dedup();

        call_paths.sort_by(|left, right| {
            (
                left.function_path.clone(),
                left.caller_site,
                left.callee,
                left.description.clone(),
            )
                .cmp(&(
                    right.function_path.clone(),
                    right.caller_site,
                    right.callee,
                    right.description.clone(),
                ))
        });
        call_paths.dedup();

        opaque_dependencies.sort_by(|left, right| {
            (left.function, left.inst, left.symbol.clone()).cmp(&(
                right.function,
                right.inst,
                right.symbol.clone(),
            ))
        });
        opaque_dependencies.dedup();
        recursion_cycles.sort();

        ModuleCostReport {
            catalog_version: self.catalog.version().to_owned(),
            functions: function_summaries,
            hotspots,
            call_paths,
            opaque_dependencies,
            recursion_cycles,
        }
    }
}

pub fn analyze_module(module: &ModuleIr) -> ModuleCostReport {
    ModuleCostAnalyzer::new(module).analyze()
}

pub fn analyze_module_with_source(module: &ModuleIr, source: &str) -> ModuleCostReport {
    ModuleCostAnalyzer::with_source_text(module, source).analyze()
}

pub fn build_loop_tree(function: &FunctionIr) -> LoopNestTree {
    LoopNestTree::from_function(function)
}

#[derive(Clone, Debug)]
struct InternalSummary {
    summary: FunctionCostSummary,
    params: Vec<String>,
    exports: Vec<ExportedCandidate>,
}

#[derive(Clone, Debug)]
struct ExportedCandidate {
    kind: AntiPattern,
    intrinsic_function: FnId,
    intrinsic_inst: InstId,
    intrinsic_span: Span,
    target: String,
    catalog_target: Option<String>,
    before_local: IntrinsicCost,
    after_per_iter_local: IntrinsicCost,
    after_once: IntrinsicCost,
    steps: Vec<AmplificationStep>,
    call_frames: Vec<CallPathFrame>,
    function_path: Vec<FnId>,
    has_effective_loop: bool,
    requires_loop: bool,
    preconditions: Vec<Precondition>,
    recommendation: String,
    withheld: bool,
}

#[derive(Clone, Debug)]
struct PendingCandidate {
    kind: AntiPattern,
    intrinsic_inst: InstId,
    intrinsic_span: Span,
    target: String,
    catalog_target: Option<String>,
    before_intrinsic: IntrinsicCost,
    after_per_iter: IntrinsicCost,
    after_once: IntrinsicCost,
    driven_loop: Option<usize>,
    requires_loop: bool,
    preconditions: Vec<Precondition>,
    recommendation: String,
    /// The candidate is followed like any other, so that the sites, the call
    /// paths and what callers inherit stay what they were, but no hotspot is
    /// reported for it: the pattern is there, the fix would gain nothing.
    withheld: bool,
}

struct FunctionAnalysisResult {
    summary: InternalSummary,
    hotspots: Vec<OptimizationHotspot>,
    call_paths: Vec<CallPathTrace>,
    opaque_dependencies: Vec<OpaqueDependency>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum ContainerKind {
    List,
    Tuple,
    Set,
    Dict,
    Deque,
    Str,
    Bytes,
    DataFrame,
    LazyFrame,
    NdArray,
    RegexPattern,
    #[default]
    Unknown,
}

impl ContainerKind {
    fn is_linear_membership(self) -> bool {
        matches!(self, Self::List | Self::Tuple)
    }

    fn is_hash_membership(self) -> bool {
        matches!(self, Self::Set | Self::Dict)
    }
}

#[derive(Clone, Debug, Default)]
struct TypeHints {
    containers: BTreeMap<String, ContainerKind>,
}

impl TypeHints {
    fn get(&self, name: &str) -> ContainerKind {
        self.containers
            .get(name)
            .copied()
            .unwrap_or(ContainerKind::Unknown)
    }

    fn insert(&mut self, name: &str, kind: ContainerKind) {
        if kind != ContainerKind::Unknown {
            self.containers.insert(name.to_owned(), kind);
        }
    }
}

#[derive(Clone, Debug, Default)]
struct CallInfo {
    method: Option<String>,
    receiver: Option<ValueId>,
    receiver_name: Option<String>,
    receiver_kind: ContainerKind,
    module: Option<String>,
    target_symbol: Option<String>,
    internal: Option<FnId>,
    unknown_symbol: Option<SymbolId>,
    unknown_reason: Option<String>,
    label: String,
}

#[derive(Clone, Debug)]
struct SiteDraft {
    inst: InstId,
    block: BlockId,
    opcode: String,
    span: Span,
    intrinsic: IntrinsicCost,
    retained_peak: bool,
    opaque_symbol: Option<SymbolId>,
    catalog_target: Option<String>,
    optimality_gap: OptimalityGap,
}

#[derive(Clone, Debug)]
struct InternalCallDraft {
    inst: InstId,
    span: Span,
    callee: FnId,
    callee_loop_path: Vec<usize>,
    subst: BTreeMap<String, SymbolicCost>,
}

fn collect_function_names(module: &ModuleIr) -> BTreeMap<FnId, String> {
    let mut names = BTreeMap::new();
    for function in &module.functions {
        for expr in &function.expressions {
            if expr.op == "py.function.define" {
                if let Some(literal) = &expr.literal {
                    if let Some((name, id)) = literal.rsplit_once('#') {
                        if let Ok(id) = id.parse::<FnId>() {
                            names.insert(id, name.to_owned());
                        }
                    }
                }
            }
        }
    }
    for function in &module.functions {
        if function.id == 0 {
            names.entry(0).or_insert_with(|| "<module>".into());
        }
    }
    names
}

fn parse_imports(source: &str, aliases: &mut BTreeMap<String, String>) {
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("import ") {
            for part in rest.split(',') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let (module, alias) = part.split_once(" as ").map_or_else(
                    || (part, part.split('.').next().unwrap_or(part)),
                    |(module, alias)| (module.trim(), alias.trim()),
                );
                aliases.insert(alias.to_owned(), module.to_owned());
            }
        } else if let Some(rest) = trimmed.strip_prefix("from ") {
            if let Some((module, items)) = rest.split_once(" import ") {
                let module = module.trim();
                for part in items.split(',') {
                    let part = part.trim();
                    if part.is_empty() || part == "*" {
                        continue;
                    }
                    let (name, alias) = part
                        .split_once(" as ")
                        .map_or_else(|| (part, part), |(name, alias)| (name.trim(), alias.trim()));
                    aliases.insert(alias.to_owned(), format!("{module}.{name}"));
                    if part.contains('.') {
                        aliases.insert(module.to_owned(), module.to_owned());
                    }
                }
            }
        }
    }
}

fn extract_ir_import_aliases(function: &FunctionIr, aliases: &mut BTreeMap<String, String>) {
    let defs = definition_map(function);
    let mut import_modules: BTreeMap<ValueId, String> = BTreeMap::new();
    for inst in function.blocks.iter().flat_map(|block| &block.insts) {
        if inst.opcode == "py.import" {
            if let Some(origin) = function.unknowns.iter().find(|origin| {
                origin.inst == Some(inst.id) && origin.kind == OriginKind::ExternalModule
            }) {
                if let Some(module) = origin
                    .reason
                    .strip_prefix("import ")
                    .and_then(|rest| rest.strip_suffix(" has no snapshot resolution"))
                {
                    if let Some(first) = inst.results.first() {
                        import_modules.insert(*first, module.to_owned());
                    }
                }
            }
        }
    }
    for inst in function.blocks.iter().flat_map(|block| &block.insts) {
        if !matches!(
            inst.opcode.as_str(),
            "py.store_global" | "py.store_cell" | "py.store_class"
        ) {
            continue;
        }
        let Some(import_value) = inst.args.first().copied() else {
            continue;
        };
        let Some(module) = import_modules.get(&import_value).cloned() else {
            continue;
        };
        let Some(result) = inst.results.first().copied() else {
            continue;
        };
        if let Some(name) = value_name(function, result) {
            aliases.insert(name, module);
        }
        let _ = &defs;
    }
}

fn infer_type_hints(function: &FunctionIr, source: Option<&str>) -> TypeHints {
    let mut hints = TypeHints::default();
    for &param in &function.params {
        let Some(name) = value_name(function, param) else {
            continue;
        };
        if let Some(Value {
            declared_types: Some(types),
            ..
        }) = function.values.get(param as usize)
        {
            for atom in &types.atoms {
                let kind = kind_from_type_name(atom);
                if kind != ContainerKind::Unknown {
                    hints.insert(&name, kind);
                }
            }
        }
    }
    let Some(source) = source else {
        return hints;
    };
    let Some(text) = source_slice(source, &function.span) else {
        return hints;
    };
    // Parameter annotations, including quoted forward references.
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("def ") {
            if let Some((_, params)) = rest.split_once('(') {
                if let Some((params, _)) = params.split_once(')') {
                    for raw in params.split(',') {
                        let raw = raw.trim();
                        if let Some((name, annotation)) = raw.split_once(':') {
                            let name = name.trim().trim_start_matches('*');
                            if name
                                .bytes()
                                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                            {
                                let kind = kind_from_type_name(annotation.trim());
                                hints.insert(name, kind);
                            }
                        }
                    }
                }
            }
        }
    }
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            continue;
        }
        // Simple assignment: name = expression (excluding comparisons and augmented ops).
        if let Some((left, right)) = split_plain_assignment(trimmed) {
            let name = left.trim();
            if is_identifier(name) {
                let kind = infer_kind_from_expression(right.trim(), &hints);
                hints.insert(name, kind);
            }
        }
        if let Some((left, _)) = trimmed.split_once("+=") {
            let name = left.trim();
            if is_identifier(name) {
                let kind = infer_kind_from_expression(trimmed, &hints);
                if hints.get(name) == ContainerKind::Unknown {
                    hints.insert(name, kind);
                }
            }
        }
        // A method name alone cannot establish that the receiver is a
        // builtin container. In particular client.add may perform I/O.
        if trimmed.contains(".iterrows(")
            || trimmed.contains(".apply(")
            || trimmed.contains("pd.concat(")
            || trimmed.contains("pandas.concat(")
        {
            if let Some((before, _)) = trimmed.split_once('.') {
                let name = before.trim();
                if is_identifier(name) && hints.get(name) == ContainerKind::Unknown {
                    hints.insert(name, ContainerKind::DataFrame);
                }
            }
        }
    }
    hints
}

fn kind_from_type_name(name: &str) -> ContainerKind {
    let lowered = name.to_ascii_lowercase();
    if lowered.contains("dataframe") {
        ContainerKind::DataFrame
    } else if lowered.contains("lazyframe") {
        ContainerKind::LazyFrame
    } else if lowered.contains("ndarray") || lowered.contains("np.") {
        ContainerKind::NdArray
    } else {
        // Match the declared outer type, not a substring (Dataset, Blacklist)
        // or a type parameter (Client[str]).
        let outer = lowered
            .trim_matches(['\'', '"'])
            .split(['[', '='])
            .next()
            .unwrap_or("")
            .trim();
        match outer
            .strip_prefix("builtins.")
            .or_else(|| outer.strip_prefix("typing."))
            .unwrap_or(outer)
        {
            "deque" | "collections.deque" => ContainerKind::Deque,
            "list" => ContainerKind::List,
            "tuple" => ContainerKind::Tuple,
            "set" | "frozenset" => ContainerKind::Set,
            "dict" => ContainerKind::Dict,
            "str" => ContainerKind::Str,
            "bytes" => ContainerKind::Bytes,
            _ => ContainerKind::Unknown,
        }
    }
}

fn infer_kind_from_expression(expression: &str, hints: &TypeHints) -> ContainerKind {
    let trimmed = expression.trim();
    if trimmed.starts_with("b\"") || trimmed.starts_with("b'") {
        return ContainerKind::Bytes;
    }
    if trimmed.starts_with('"')
        || trimmed.starts_with('\'')
        || trimmed.starts_with("f\"")
        || trimmed.starts_with("f'")
    {
        return ContainerKind::Str;
    }
    if trimmed.starts_with('[') {
        return ContainerKind::List;
    }
    if trimmed.starts_with('{') {
        if trimmed.starts_with("{}") || trimmed.contains(':') {
            return ContainerKind::Dict;
        }
        return ContainerKind::Set;
    }
    if trimmed.starts_with('(') && trimmed.contains(',') {
        return ContainerKind::Tuple;
    }
    if trimmed.starts_with("set(") || trimmed.starts_with("frozenset(") {
        return ContainerKind::Set;
    }
    if trimmed.starts_with("list(") {
        return ContainerKind::List;
    }
    if trimmed.starts_with("tuple(") {
        return ContainerKind::Tuple;
    }
    if trimmed.starts_with("dict(") {
        return ContainerKind::Dict;
    }
    if trimmed.starts_with("str(") || trimmed.starts_with("f\"") {
        return ContainerKind::Str;
    }
    if trimmed.starts_with("bytes(") {
        return ContainerKind::Bytes;
    }
    if trimmed.contains("DataFrame(")
        || trimmed.contains("read_csv(")
        || trimmed.contains("read_parquet(")
    {
        return ContainerKind::DataFrame;
    }
    if trimmed.contains(".collect(") {
        return ContainerKind::DataFrame;
    }
    if trimmed.contains(".lazy(") || trimmed.starts_with("pl.") || trimmed.starts_with("polars.") {
        return ContainerKind::LazyFrame;
    }
    if trimmed.starts_with("np.") || trimmed.starts_with("numpy.") {
        return ContainerKind::NdArray;
    }
    if trimmed.contains("re.compile(") || trimmed.starts_with("re.compile") {
        return ContainerKind::RegexPattern;
    }
    if is_identifier(trimmed) {
        return hints.get(trimmed);
    }
    ContainerKind::Unknown
}

fn split_plain_assignment(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    let mut index = 0;
    let mut bracket_depth = 0i32;
    let mut quote: Option<u8> = None;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(active) = quote {
            if byte == active && (index == 0 || bytes[index - 1] != b'\\') {
                quote = None;
            }
            index += 1;
            continue;
        }
        match byte {
            b'"' | b'\'' => quote = Some(byte),
            b'(' | b'[' | b'{' => bracket_depth += 1,
            b')' | b']' | b'}' => bracket_depth -= 1,
            b'=' if bracket_depth == 0 => {
                let previous = index.checked_sub(1).map(|position| bytes[position]);
                let next = bytes.get(index + 1).copied();
                let is_operator = matches!(
                    previous,
                    Some(
                        b'=' | b'!'
                            | b'<'
                            | b'>'
                            | b'+'
                            | b'-'
                            | b'*'
                            | b'/'
                            | b'%'
                            | b'&'
                            | b'|'
                            | b'^'
                            | b':'
                    )
                ) || next == Some(b'=');
                if !is_operator {
                    return Some((&line[..index], &line[index + 1..]));
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_alphabetic() || first == '_')
        && chars.all(|character| character.is_alphanumeric() || character == '_')
}

fn source_slice<'a>(source: &'a str, span: &Span) -> Option<&'a str> {
    let start = usize::try_from(span.start).ok()?;
    let end = usize::try_from(span.end).ok()?;
    source.get(start..end)
}

fn normalize_module(module: &str) -> String {
    let lowered = module.to_ascii_lowercase();
    match lowered.as_str() {
        "np" => "numpy".into(),
        "pd" => "pandas".into(),
        "pl" => "polars".into(),
        _ => lowered,
    }
}

fn module_from_label(label: &str) -> Option<String> {
    let lowered = label.to_ascii_lowercase();
    for (prefix, module) in [
        ("numpy.", "numpy"),
        ("np.", "numpy"),
        ("pandas.", "pandas"),
        ("pd.", "pandas"),
        ("polars.", "polars"),
        ("pl.", "polars"),
        ("re.", "re"),
        ("json.", "json"),
    ] {
        if lowered.starts_with(prefix) {
            return Some(module.into());
        }
    }
    None
}

fn build_function_call_graph(functions: &BTreeMap<FnId, &FunctionIr>) -> BTreeMap<FnId, Vec<FnId>> {
    let mut graph = BTreeMap::new();
    for (&id, function) in functions {
        let mut callees = Vec::new();
        for site in &function.calls {
            if let Some(targets) = site.targets.value() {
                for target in targets {
                    if let Some(callee) = target.function {
                        if functions.contains_key(&callee) {
                            callees.push(callee);
                        }
                    }
                }
            }
        }
        callees.sort_unstable();
        callees.dedup();
        graph.insert(id, callees);
    }
    graph
}

fn tarjan_scc(
    functions: &BTreeMap<FnId, &FunctionIr>,
    graph: &BTreeMap<FnId, Vec<FnId>>,
) -> Vec<Vec<FnId>> {
    struct State<'a> {
        graph: &'a BTreeMap<FnId, Vec<FnId>>,
        index: usize,
        indices: BTreeMap<FnId, usize>,
        lowlink: BTreeMap<FnId, usize>,
        stack: Vec<FnId>,
        on_stack: BTreeSet<FnId>,
        components: Vec<Vec<FnId>>,
    }
    impl State<'_> {
        fn visit(&mut self, node: FnId) {
            let index = self.index;
            self.index += 1;
            self.indices.insert(node, index);
            self.lowlink.insert(node, index);
            self.stack.push(node);
            self.on_stack.insert(node);
            if let Some(next) = self.graph.get(&node) {
                for &target in next {
                    if !self.indices.contains_key(&target) {
                        self.visit(target);
                        let low = self.lowlink[&node].min(self.lowlink[&target]);
                        self.lowlink.insert(node, low);
                    } else if self.on_stack.contains(&target) {
                        let low = self.lowlink[&node].min(self.indices[&target]);
                        self.lowlink.insert(node, low);
                    }
                }
            }
            if self.lowlink[&node] == self.indices[&node] {
                let mut component = Vec::new();
                while let Some(member) = self.stack.pop() {
                    self.on_stack.remove(&member);
                    component.push(member);
                    if member == node {
                        break;
                    }
                }
                component.sort_unstable();
                self.components.push(component);
            }
        }
    }
    let mut state = State {
        graph,
        index: 0,
        indices: BTreeMap::new(),
        lowlink: BTreeMap::new(),
        stack: Vec::new(),
        on_stack: BTreeSet::new(),
        components: Vec::new(),
    };
    for &id in functions.keys() {
        if !state.indices.contains_key(&id) {
            state.visit(id);
        }
    }
    state.components.sort();
    state.components
}

fn cyclic_components(
    functions: &BTreeMap<FnId, &FunctionIr>,
    graph: &BTreeMap<FnId, Vec<FnId>>,
    sccs: &[Vec<FnId>],
) -> Vec<Vec<FnId>> {
    let _ = functions;
    let mut cycles = Vec::new();
    for component in sccs {
        let cyclic = component.len() > 1
            || component
                .iter()
                .any(|id| graph.get(id).is_some_and(|next| next.contains(id)));
        if cyclic {
            cycles.push(component.clone());
        }
    }
    cycles
}

fn component_order(sccs: &[Vec<FnId>], graph: &BTreeMap<FnId, Vec<FnId>>) -> Vec<usize> {
    let mut component_of = BTreeMap::new();
    for (index, component) in sccs.iter().enumerate() {
        for &id in component {
            component_of.insert(id, index);
        }
    }
    let mut dependencies: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); sccs.len()];
    for (from, callees) in graph {
        let Some(&from_component) = component_of.get(from) else {
            continue;
        };
        for callee in callees {
            if let Some(&to_component) = component_of.get(callee) {
                if from_component != to_component {
                    dependencies[from_component].insert(to_component);
                }
            }
        }
    }
    fn visit(
        index: usize,
        dependencies: &[BTreeSet<usize>],
        visited: &mut BTreeSet<usize>,
        order: &mut Vec<usize>,
    ) {
        if !visited.insert(index) {
            return;
        }
        for &dependency in &dependencies[index] {
            visit(dependency, dependencies, visited, order);
        }
        order.push(index);
    }
    let mut visited = BTreeSet::new();
    let mut order = Vec::new();
    for index in 0..sccs.len() {
        visit(index, &dependencies, &mut visited, &mut order);
    }
    order
}

struct AnalyzerContext<'a> {
    function: &'a FunctionIr,
    defs: BTreeMap<ValueId, &'a Instruction>,
    source: Option<&'a str>,
    hints: TypeHints,
    tree: LoopNestTree,
    retained_values: BTreeSet<ValueId>,
    driven_loops: BTreeMap<ValueId, usize>,
    used_as_callee: BTreeSet<ValueId>,
    block_of: BTreeMap<InstId, BlockId>,
    names: &'a BTreeMap<FnId, String>,
    aliases: &'a BTreeMap<String, String>,
    catalog: &'a SummaryCatalog,
    options: &'a AnalysisOptions,
    internal: &'a BTreeMap<FnId, InternalSummary>,
}

fn analyze_function(
    function: &FunctionIr,
    names: &BTreeMap<FnId, String>,
    aliases: &BTreeMap<String, String>,
    catalog: &SummaryCatalog,
    options: &AnalysisOptions,
    sources: &BTreeMap<FileId, &str>,
    internal: &BTreeMap<FnId, InternalSummary>,
) -> FunctionAnalysisResult {
    let source = sources.get(&function.span.file).copied();
    let tree = LoopNestTree::from_function(function);
    let defs = definition_map(function);
    let hints = infer_type_hints(function, source);
    let block_of = collect_block_of(function);
    let driven_loops = collect_driven_loops(function, &defs, &tree);
    let retained_values = collect_retained_values(function, &defs, &hints);
    let mut used_as_callee = BTreeSet::new();
    for block in &function.blocks {
        for inst in &block.insts {
            if matches!(inst.opcode.as_str(), "py.call" | "py.call_opaque") {
                if let Some(callee) = inst.args.first().copied() {
                    used_as_callee.insert(callee);
                }
            }
        }
    }
    let context = AnalyzerContext {
        function,
        defs,
        source,
        hints,
        tree: tree.clone(),
        retained_values,
        driven_loops,
        used_as_callee,
        block_of,
        names,
        aliases,
        catalog,
        options,
        internal,
    };

    let mut site_drafts: Vec<SiteDraft> = Vec::new();
    let mut pending_candidates: Vec<PendingCandidate> = Vec::new();
    let mut opaque_dependencies: Vec<OpaqueDependency> = Vec::new();
    let mut call_paths: Vec<CallPathTrace> = Vec::new();
    let mut internal_call_drafts: Vec<InternalCallDraft> = Vec::new();
    let mut hotspots: Vec<OptimizationHotspot> = Vec::new();
    let mut has_opaque_call = false;
    let mut has_unknown_loop = tree.has_unknown_bounds();

    let mut ordered_instructions: Vec<(BlockId, &Instruction)> = Vec::new();
    for block in &function.blocks {
        for inst in &block.insts {
            ordered_instructions.push((block.id, inst));
        }
    }
    ordered_instructions.sort_by_key(|(block, inst)| (*block, inst.id));

    for (block, inst) in ordered_instructions {
        let loop_path = tree.enclosing_regions(block);
        let block_bounds: Vec<BoundExpr> = loop_path
            .iter()
            .map(|id| tree.regions[*id].bound.clone())
            .collect();
        if loop_path
            .iter()
            .any(|id| tree.regions[*id].bound.is_unknown())
        {
            has_unknown_loop = true;
        }
        let Some(outcome) = classify_instruction(
            &context,
            inst,
            block,
            &loop_path,
            &block_bounds,
            &mut pending_candidates,
            &mut opaque_dependencies,
            &mut internal_call_drafts,
            &mut has_opaque_call,
        ) else {
            continue;
        };
        site_drafts.push(outcome);
    }

    // Finalize site costs with loop amplification.
    let named = named_values(function);
    let mut sites: Vec<SiteCost> = Vec::new();
    for draft in site_drafts {
        let copies = site_copies(&draft);
        let may_alias = function
            .blocks
            .iter()
            .flat_map(|block| &block.insts)
            .find(|inst| inst.id == draft.inst)
            .is_some_and(|inst| site_may_alias(function, inst, &named));
        let block = draft.block;
        let path = tree.enclosing_regions(block);
        let mut factors = Vec::new();
        let amplified = amplify_intrinsic(
            function,
            &draft.intrinsic,
            &path,
            &tree,
            &context.options.size_bounds,
            draft.retained_peak,
            &mut factors,
        );
        let loop_bounds = path
            .iter()
            .map(|id| tree.regions[*id].bound.clone())
            .collect();
        sites.push(SiteCost {
            function: function.id,
            inst: draft.inst,
            opcode: draft.opcode,
            span: draft.span,
            intrinsic: draft.intrinsic,
            amplified: AmplifiedCost {
                cpu: amplified.cpu.clone(),
                cumulative_alloc_bytes: amplified.cumulative_alloc_bytes.clone(),
                peak_extra_bytes: amplified.peak_extra_bytes.clone(),
                input_bytes: amplified.input_bytes.clone(),
                output_bytes: amplified.output_bytes.clone(),
            },
            loop_path: path,
            loop_bounds,
            factors,
            call_path: Vec::new(),
            retained_peak: draft.retained_peak,
            opaque_symbol: draft.opaque_symbol,
            catalog_target: draft.catalog_target,
            optimality_gap: draft.optimality_gap,
            recurrence: None,
            copies,
            may_alias,
        });
    }

    // Create local exported candidates and local hotspots.
    let mut exports: Vec<ExportedCandidate> = Vec::new();
    let mut site_gap_updates: BTreeMap<InstId, OptimalityGap> = BTreeMap::new();
    for pending in pending_candidates {
        let block = context
            .block_of
            .get(&pending.intrinsic_inst)
            .copied()
            .unwrap_or(function.entry);
        let path = tree.enclosing_regions(block);
        let mut ignored_factors = Vec::new();
        let before_local = amplify_intrinsic(
            function,
            &pending.before_intrinsic,
            &path,
            &tree,
            &context.options.size_bounds,
            false,
            &mut ignored_factors,
        );
        let after_per_iter_local = amplify_intrinsic(
            function,
            &pending.after_per_iter,
            &path,
            &tree,
            &context.options.size_bounds,
            false,
            &mut ignored_factors,
        );
        let mut steps = loop_steps(function, &path, &tree);
        if let Some(region_id) = pending.driven_loop {
            let region = &tree.regions[region_id];
            steps.push(AmplificationStep {
                kind: AmplificationStepKind::Loop,
                function: function.id,
                site: None,
                span: region.span.clone(),
                description: format!(
                    "driven loop at header {} (bound {})",
                    region.header, region.bound
                ),
                bound: Some(region.bound.clone()),
            });
        }
        steps.push(AmplificationStep {
            kind: AmplificationStepKind::Intrinsic,
            function: function.id,
            site: Some(pending.intrinsic_inst),
            span: pending.intrinsic_span.clone(),
            description: format!("intrinsic site: {}", pending.target),
            bound: None,
        });
        let has_loop = !path.is_empty() || pending.driven_loop.is_some();
        let exported = ExportedCandidate {
            kind: pending.kind,
            intrinsic_function: function.id,
            intrinsic_inst: pending.intrinsic_inst,
            intrinsic_span: pending.intrinsic_span.clone(),
            target: pending.target.clone(),
            catalog_target: pending.catalog_target.clone(),
            before_local: before_local.clone(),
            after_per_iter_local: after_per_iter_local.clone(),
            after_once: pending.after_once.clone(),
            steps: steps.clone(),
            call_frames: Vec::new(),
            function_path: vec![function.id],
            has_effective_loop: has_loop,
            requires_loop: pending.requires_loop,
            preconditions: pending.preconditions.clone(),
            recommendation: pending.recommendation.clone(),
            withheld: pending.withheld,
        };
        if !pending.requires_loop || has_loop {
            let after = add_intrinsic(&after_per_iter_local, &pending.after_once);
            let hotspot = build_hotspot(
                function.id,
                &exported,
                &before_local,
                &after,
                function.span.clone(),
            );
            let gap = hotspot.optimality_gap.clone();
            site_gap_updates.insert(pending.intrinsic_inst, gap);
            if !pending.withheld {
                hotspots.push(hotspot);
            }
        } else {
            site_gap_updates.insert(
                pending.intrinsic_inst,
                OptimalityGap::no_proven_gain(
                    "pattern is not amplified by a loop in this function; propagation may amplify it",
                ),
            );
        }
        exports.push(exported);
    }
    for site in &mut sites {
        if let Some(gap) = site_gap_updates.get(&site.inst) {
            site.optimality_gap = gap.clone();
        }
    }

    // Propagate candidates coming from callees through this function's call sites.
    // Direct internal call drafts were already captured with loop path.
    for draft in &internal_call_drafts {
        let Some(callee_summary) = internal.get(&draft.callee) else {
            continue;
        };
        let loop_path = draft.callee_loop_path.clone();
        let mut call_loop_factors = Vec::new();
        // Factors are computed from the caller loop path at the call site.
        for region_id in &loop_path {
            let region = &tree.regions[*region_id];
            let factor = if region.bound.is_unknown() {
                SymbolicCost::unknown(
                    format!("unknown loop bound at header {}", region.header),
                    None,
                )
            } else {
                region.bound.to_cost()
            };
            call_loop_factors.push(AmplificationFactor::loop_factor(
                function.id,
                region.span.clone(),
                region.bound.clone(),
                factor,
                format!("caller loop at header {}", region.header),
            ));
        }
        for candidate in &callee_summary.exports {
            let mut subst_before = candidate.before_local.clone();
            substitute_intrinsic(&mut subst_before, &draft.subst);
            let mut subst_after_per_iter = candidate.after_per_iter_local.clone();
            substitute_intrinsic(&mut subst_after_per_iter, &draft.subst);
            let mut subst_after_once = candidate.after_once.clone();
            substitute_intrinsic(&mut subst_after_once, &draft.subst);

            let mut ignored = Vec::new();
            let before = amplify_intrinsic(
                function,
                &subst_before,
                &loop_path,
                &tree,
                &context.options.size_bounds,
                false,
                &mut ignored,
            );
            let after_per_iter = amplify_intrinsic(
                function,
                &subst_after_per_iter,
                &loop_path,
                &tree,
                &context.options.size_bounds,
                false,
                &mut ignored,
            );
            let mut steps = loop_steps(function, &loop_path, &tree);
            steps.push(AmplificationStep {
                kind: AmplificationStepKind::Call,
                function: function.id,
                site: Some(draft.inst),
                span: draft.span.clone(),
                description: format!(
                    "call to {}#{} at bytes {}..{}",
                    names
                        .get(&draft.callee)
                        .map_or("<function>", String::as_str),
                    draft.callee,
                    draft.span.start,
                    draft.span.end
                ),
                bound: None,
            });
            steps.extend(candidate.steps.clone());
            let mut frames = vec![CallPathFrame {
                function: function.id,
                inst: draft.inst,
                span: draft.span.clone(),
            }];
            frames.extend(candidate.call_frames.clone());
            let mut function_path = vec![function.id];
            function_path.extend(candidate.function_path.clone());
            let has_loop = !loop_path.is_empty() || candidate.has_effective_loop;
            let exported = ExportedCandidate {
                kind: candidate.kind,
                intrinsic_function: candidate.intrinsic_function,
                intrinsic_inst: candidate.intrinsic_inst,
                intrinsic_span: candidate.intrinsic_span.clone(),
                target: candidate.target.clone(),
                catalog_target: candidate.catalog_target.clone(),
                before_local: before.clone(),
                after_per_iter_local: after_per_iter.clone(),
                after_once: subst_after_once.clone(),
                steps: steps.clone(),
                call_frames: frames.clone(),
                function_path: function_path.clone(),
                has_effective_loop: has_loop,
                requires_loop: candidate.requires_loop,
                preconditions: candidate.preconditions.clone(),
                recommendation: candidate.recommendation.clone(),
                withheld: candidate.withheld,
            };
            if !loop_path.is_empty() {
                let after = add_intrinsic(&after_per_iter, &subst_after_once);
                let hotspot =
                    build_hotspot(function.id, &exported, &before, &after, draft.span.clone());
                if !candidate.withheld {
                    hotspots.push(hotspot);
                }
                let trace = CallPathTrace {
                    caller: function.id,
                    callee: candidate.intrinsic_function,
                    caller_site: draft.inst,
                    caller_span: draft.span.clone(),
                    function_path: function_path.clone(),
                    steps: frames.clone(),
                    loop_factors: call_loop_factors.clone(),
                    amplified_cpu: before.cpu.clone(),
                    amplified_cumulative_alloc_bytes: before.cumulative_alloc_bytes.clone(),
                    amplified_peak_extra_bytes: before.peak_extra_bytes.clone(),
                    description: format!(
                        "transitive amplification of {:?} along {:?}",
                        candidate.kind, function_path
                    ),
                };
                call_paths.push(trace);
            }
            if exported.steps.len() <= MAX_PROPAGATION_STEPS
                && exports.len() < MAX_EXPORTS_PER_FUNCTION
            {
                exports.push(exported);
            }
        }
    }

    // Deduplicate exports deterministically.
    exports.sort_by_key(|candidate| {
        format!(
            "{}:{}:{}:{:?}:{}:{}",
            candidate.kind.as_str(),
            candidate.intrinsic_function,
            candidate.intrinsic_inst,
            candidate.function_path,
            candidate.before_local.cpu,
            candidate.steps.len()
        )
    });
    exports.truncate(MAX_EXPORTS_PER_FUNCTION);
    exports.dedup_by(|left, right| {
        left.kind == right.kind
            && left.intrinsic_function == right.intrinsic_function
            && left.intrinsic_inst == right.intrinsic_inst
            && left.function_path == right.function_path
            && left.steps.len() == right.steps.len()
    });

    // Aggregate function totals.
    let mut cpu_total = Vec::new();
    let mut cumulative_terms = Vec::new();
    let mut retained_terms = Vec::new();
    let mut transient_peaks = Vec::new();
    let mut opaque_symbols = Vec::new();
    let mut unknown_reasons = Vec::new();
    let mut input_terms = Vec::new();
    let mut input_exists = false;
    let mut has_opaque_memory = false;

    for site in &sites {
        cpu_total.push(site.amplified.cpu.clone());
        cumulative_terms.push(site.amplified.cumulative_alloc_bytes.clone());
        if site.retained_peak {
            if !site.amplified.peak_extra_bytes.is_zero() {
                retained_terms.push(site.amplified.peak_extra_bytes.clone());
            }
        } else if !site.intrinsic.peak_extra_bytes.is_zero() {
            transient_peaks.push(site.intrinsic.peak_extra_bytes.clone());
        }
        if let Some(symbol) = &site.opaque_symbol {
            opaque_symbols.push(symbol.clone());
        }
        site.amplified
            .cpu
            .collect_unknown_reasons(&mut unknown_reasons);
        site.amplified
            .cumulative_alloc_bytes
            .collect_unknown_reasons(&mut unknown_reasons);
        if site.intrinsic.cpu.is_unknown()
            || site.intrinsic.cumulative_alloc_bytes.is_unknown()
            || site.intrinsic.peak_extra_bytes.is_unknown()
        {
            has_opaque_memory = true;
        }
    }

    // Input bytes: collection parameters use 8*N, scalar parameters 8 bytes.
    let mut collection_params = BTreeSet::new();
    for region in &tree.regions {
        if let BoundExpr::LenOf(name) = &region.bound {
            collection_params.insert(name.clone());
        }
    }
    if !function.params.is_empty() {
        input_exists = true;
        for &param in &function.params {
            let Some(name) = value_name(function, param) else {
                continue;
            };
            let hint = context.hints.get(&name);
            if matches!(
                hint,
                ContainerKind::List
                    | ContainerKind::Tuple
                    | ContainerKind::Set
                    | ContainerKind::Dict
                    | ContainerKind::Str
                    | ContainerKind::Bytes
                    | ContainerKind::DataFrame
                    | ContainerKind::LazyFrame
                    | ContainerKind::NdArray
            ) || collection_params.contains(&name)
            {
                input_terms.push(SymbolicCost::mul([
                    SymbolicCost::Constant(ELEMENT_BYTES),
                    SymbolicCost::Variable(name),
                ]));
            } else {
                input_terms.push(SymbolicCost::Constant(ELEMENT_BYTES));
            }
        }
    }

    let cpu_cost = SymbolicCost::add(cpu_total);
    let cumulative_cost = SymbolicCost::add(cumulative_terms);
    let retained_sum = SymbolicCost::add(retained_terms);
    let peak_max = if transient_peaks.is_empty() {
        SymbolicCost::Constant(0)
    } else {
        SymbolicCost::max(transient_peaks)
    };
    let peak_cost = SymbolicCost::add([retained_sum, peak_max]);

    let has_recursion_call = internal_call_drafts.iter().any(|draft| {
        internal
            .get(&draft.callee)
            .is_some_and(|summary| summary.summary.recursion_cycle)
    });
    let forced_status = if has_unknown_loop || has_recursion_call {
        Some(CostStatus::Unknown)
    } else if has_opaque_call
        || has_opaque_memory
        || cpu_cost.is_unknown()
        || cumulative_cost.is_unknown()
        || peak_cost.is_unknown()
    {
        Some(CostStatus::Partial)
    } else {
        Some(CostStatus::Bounded)
    };
    let cpu_bound = CostBound::from_upper(CostUnit::Operations, cpu_cost, forced_status);
    let cumulative_bound = CostBound::from_upper(CostUnit::Bytes, cumulative_cost, forced_status);
    let peak_bound = CostBound::from_upper(CostUnit::Bytes, peak_cost, forced_status);
    let input_bound = if input_exists {
        Some(CostBound::bounded(
            CostUnit::Bytes,
            SymbolicCost::add(input_terms),
        ))
    } else {
        None
    };
    let output_bound = compute_output_bound(&context, &sites, &peak_bound, &tree);

    opaque_symbols.sort();
    opaque_symbols.dedup();
    unknown_reasons.sort();
    unknown_reasons.dedup();

    // Build direct call path traces for internal calls.
    for draft in &internal_call_drafts {
        let Some(callee_summary) = internal.get(&draft.callee) else {
            continue;
        };
        let site = sites.iter().find(|site| site.inst == draft.inst);
        let (amplified_cpu, amplified_alloc, amplified_peak, factors) = match site {
            Some(site) => (
                site.amplified.cpu.clone(),
                site.amplified.cumulative_alloc_bytes.clone(),
                site.amplified.peak_extra_bytes.clone(),
                site.factors.clone(),
            ),
            None => (
                SymbolicCost::Constant(0),
                SymbolicCost::Constant(0),
                SymbolicCost::Constant(0),
                Vec::new(),
            ),
        };
        let callee_name = names
            .get(&draft.callee)
            .map_or("<function>", String::as_str);
        call_paths.push(CallPathTrace {
            caller: function.id,
            callee: draft.callee,
            caller_site: draft.inst,
            caller_span: draft.span.clone(),
            function_path: vec![function.id, draft.callee],
            steps: vec![CallPathFrame {
                function: function.id,
                inst: draft.inst,
                span: draft.span.clone(),
            }],
            loop_factors: factors,
            amplified_cpu,
            amplified_cumulative_alloc_bytes: amplified_alloc,
            amplified_peak_extra_bytes: amplified_peak,
            description: format!(
                "call from {}#{} to {}#{} amplified across {} loop frame(s)",
                names.get(&function.id).map_or("<function>", String::as_str),
                function.id,
                callee_name,
                draft.callee,
                draft.callee_loop_path.len()
            ),
        });
        let _ = callee_summary;
    }

    FunctionAnalysisResult {
        summary: InternalSummary {
            params: function
                .params
                .iter()
                .filter_map(|param| value_name(function, *param))
                .collect(),
            summary: FunctionCostSummary {
                function: function.id,
                name: names.get(&function.id).cloned(),
                span: function.span.clone(),
                loop_tree: tree,
                cpu: cpu_bound,
                cumulative_alloc_bytes: cumulative_bound,
                peak_extra_bytes: peak_bound,
                input_bytes: input_bound,
                output_bytes: output_bound,
                sites,
                opaque_symbols,
                unknown_reasons,
                recursion_cycle: false,
            },
            exports,
        },
        hotspots,
        call_paths,
        opaque_dependencies,
    }
}

fn collect_block_of(function: &FunctionIr) -> BTreeMap<InstId, BlockId> {
    let mut map = BTreeMap::new();
    for block in &function.blocks {
        for inst in &block.insts {
            map.insert(inst.id, block.id);
        }
    }
    map
}

fn collect_driven_loops(
    function: &FunctionIr,
    defs: &BTreeMap<ValueId, &Instruction>,
    tree: &LoopNestTree,
) -> BTreeMap<ValueId, usize> {
    let mut map: BTreeMap<ValueId, usize> = BTreeMap::new();
    for region in &tree.regions {
        let Some(header) = function
            .blocks
            .iter()
            .find(|block| block.id == region.header)
        else {
            continue;
        };
        let Some(next) = header
            .insts
            .iter()
            .find(|inst| matches!(inst.opcode.as_str(), "py.iter.next" | "py.async_iter.next"))
        else {
            continue;
        };
        let Some(iterator_value) = next.args.first().copied() else {
            continue;
        };
        let Some(iter_inst) = defs.get(&iterator_value).copied() else {
            continue;
        };
        if iter_inst.opcode == "py.iter" {
            if let Some(iterable) = iter_inst.args.first().copied() {
                map.entry(iterable).or_insert(region.id);
            }
        }
    }
    map
}

fn collect_retained_values(
    function: &FunctionIr,
    defs: &BTreeMap<ValueId, &Instruction>,
    hints: &TypeHints,
) -> BTreeSet<ValueId> {
    let mut allocated: BTreeSet<ValueId> = BTreeSet::new();
    for block in &function.blocks {
        for inst in &block.insts {
            if inst.allocation.is_some() {
                for &result in &inst.results {
                    allocated.insert(result);
                }
            }
            if matches!(
                inst.opcode.as_str(),
                "py.literal.list"
                    | "py.literal.tuple"
                    | "py.literal.set"
                    | "py.literal.dict"
                    | "py.comprehension"
            ) {
                for &result in &inst.results {
                    allocated.insert(result);
                }
            }
        }
    }
    let mut retained = BTreeSet::new();
    for block in &function.blocks {
        for inst in &block.insts {
            if inst.opcode == "py.call_opaque" {
                if let Some(method) = method_descriptor(function, inst, defs) {
                    if matches!(method.as_str(), "append" | "extend" | "add" | "insert") {
                        for &arg in call_arguments(inst) {
                            if allocated.contains(&arg) {
                                retained.insert(arg);
                            }
                            if let Some(def) = defs.get(&arg) {
                                if matches!(
                                    def.opcode.as_str(),
                                    "py.literal.list" | "py.literal.tuple" | "py.literal.set"
                                ) {
                                    for &result in &def.results {
                                        retained.insert(result);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if inst.opcode == "py.setitem" {
                if let Some(&value) = inst.args.get(2) {
                    if allocated.contains(&value) {
                        retained.insert(value);
                    }
                }
            }
            if inst.opcode == "py.setattr" {
                if let Some(&value) = inst.args.get(2) {
                    if allocated.contains(&value) {
                        retained.insert(value);
                    }
                }
            }
        }
    }
    let _ = hints;
    retained
}

fn loop_steps(
    function: &FunctionIr,
    path: &[usize],
    tree: &LoopNestTree,
) -> Vec<AmplificationStep> {
    let _ = function;
    path.iter()
        .map(|region_id| {
            let region = &tree.regions[*region_id];
            AmplificationStep {
                kind: AmplificationStepKind::Loop,
                function: tree.function,
                site: None,
                span: region.span.clone(),
                description: format!(
                    "loop at header {} (bound {}, kind {:?})",
                    region.header, region.bound, region.kind
                ),
                bound: Some(region.bound.clone()),
            }
        })
        .collect()
}

fn amplify_intrinsic(
    function: &FunctionIr,
    intrinsic: &IntrinsicCost,
    path: &[usize],
    tree: &LoopNestTree,
    size_bounds: &BTreeMap<String, SizeBound>,
    retained_peak: bool,
    factors: &mut Vec<AmplificationFactor>,
) -> IntrinsicCost {
    let amplify_cost = |cost: &SymbolicCost, factors: &mut Vec<AmplificationFactor>| {
        amplify_cost_with_path(function, cost, path, tree, size_bounds, factors)
    };
    let cpu = amplify_cost(&intrinsic.cpu, factors);
    let cumulative = amplify_cost(&intrinsic.cumulative_alloc_bytes, factors);
    let peak = if retained_peak {
        amplify_cost(&intrinsic.peak_extra_bytes, factors)
    } else {
        intrinsic.peak_extra_bytes.clone()
    };
    IntrinsicCost {
        cpu,
        cumulative_alloc_bytes: cumulative,
        peak_extra_bytes: peak,
        input_bytes: intrinsic.input_bytes.clone(),
        output_bytes: intrinsic.output_bytes.clone(),
    }
}

fn amplify_cost_with_path(
    function: &FunctionIr,
    cost: &SymbolicCost,
    path: &[usize],
    tree: &LoopNestTree,
    size_bounds: &BTreeMap<String, SizeBound>,
    factors: &mut Vec<AmplificationFactor>,
) -> SymbolicCost {
    let mut result = cost.clone();
    for region_id in path.iter().rev() {
        let region = &tree.regions[*region_id];
        if region.kind == LoopKind::Irreducible {
            result = SymbolicCost::unknown(
                format!("irreducible loop at header {}", region.header),
                None,
            );
            factors.push(AmplificationFactor::loop_factor(
                function.id,
                region.span.clone(),
                region.bound.clone(),
                SymbolicCost::unknown("irreducible loop", None),
                format!("irreducible loop at header {}", region.header),
            ));
            continue;
        }
        let bound = effective_bound(&region.bound, size_bounds);
        let var = region
            .induction_var
            .clone()
            .unwrap_or_else(|| format!("i{}", region.header));
        if bound.is_unknown() {
            result = SymbolicCost::unknown(
                format!("unknown loop bound at header {}: {}", region.header, bound),
                None,
            );
        } else {
            result = SymbolicCost::sum_over(var, &bound, result);
        }
        let factor = if bound.is_unknown() {
            SymbolicCost::unknown("unknown loop bound", None)
        } else {
            bound.to_cost()
        };
        factors.push(AmplificationFactor::loop_factor(
            function.id,
            region.span.clone(),
            bound,
            factor,
            format!("loop at header {}", region.header),
        ));
    }
    result
}

fn effective_bound(bound: &BoundExpr, size_bounds: &BTreeMap<String, SizeBound>) -> BoundExpr {
    match bound {
        BoundExpr::Param(name) | BoundExpr::LenOf(name) => size_bounds
            .get(name)
            .map_or_else(|| bound.clone(), |range| BoundExpr::Constant(range.max)),
        other => other.clone(),
    }
}

fn substitute_intrinsic(cost: &mut IntrinsicCost, subst: &BTreeMap<String, SymbolicCost>) {
    cost.cpu = cost.cpu.substitute(subst);
    cost.cumulative_alloc_bytes = cost.cumulative_alloc_bytes.substitute(subst);
    cost.peak_extra_bytes = cost.peak_extra_bytes.substitute(subst);
    if let Some(input) = &cost.input_bytes {
        cost.input_bytes = Some(input.substitute(subst));
    }
    if let Some(output) = &cost.output_bytes {
        cost.output_bytes = Some(output.substitute(subst));
    }
}

fn add_intrinsic(left: &IntrinsicCost, right: &IntrinsicCost) -> IntrinsicCost {
    IntrinsicCost {
        cpu: SymbolicCost::add([left.cpu.clone(), right.cpu.clone()]),
        cumulative_alloc_bytes: SymbolicCost::add([
            left.cumulative_alloc_bytes.clone(),
            right.cumulative_alloc_bytes.clone(),
        ]),
        peak_extra_bytes: SymbolicCost::max([
            left.peak_extra_bytes.clone(),
            right.peak_extra_bytes.clone(),
        ]),
        input_bytes: left.input_bytes.clone(),
        output_bytes: left
            .output_bytes
            .clone()
            .or_else(|| right.output_bytes.clone()),
    }
}

fn build_hotspot(
    emitted_function: FnId,
    candidate: &ExportedCandidate,
    before: &IntrinsicCost,
    after: &IntrinsicCost,
    emission_span: Span,
) -> OptimizationHotspot {
    let before_cpu = CostBound::bounded(CostUnit::Operations, before.cpu.clone());
    let after_cpu = CostBound::bounded(CostUnit::Operations, after.cpu.clone());
    let before_ram = CostBound::bounded(CostUnit::Bytes, before.cumulative_alloc_bytes.clone());
    let after_ram = CostBound::bounded(CostUnit::Bytes, after.cumulative_alloc_bytes.clone());
    let gap = OptimalityGap::ProvenGain {
        before: before_cpu.clone(),
        after: after_cpu.clone(),
        cpu_ratio: ratio_label(&before.cpu, &after.cpu),
        ram_ratio: ratio_label(
            &before.cumulative_alloc_bytes,
            &after.cumulative_alloc_bytes,
        ),
    };
    let before_class = before.cpu.class_label();
    let after_class = after.cpu.class_label();
    let mut path = candidate.steps.clone();
    if path.is_empty() {
        path.push(AmplificationStep {
            kind: AmplificationStepKind::Intrinsic,
            function: candidate.intrinsic_function,
            site: Some(candidate.intrinsic_inst),
            span: candidate.intrinsic_span.clone(),
            description: format!("intrinsic site at {:?}", emission_span),
            bound: None,
        });
    }
    OptimizationHotspot {
        kind: candidate.kind,
        rule_id: candidate.kind.rule_id().to_owned(),
        function: emitted_function,
        intrinsic_function: candidate.intrinsic_function,
        intrinsic_inst: candidate.intrinsic_inst,
        intrinsic_span: candidate.intrinsic_span.clone(),
        amplification_path: path,
        before_class,
        after_class,
        before_cpu,
        after_cpu,
        before_ram_cumulative: before_ram,
        after_ram_cumulative: after_ram,
        optimality_gap: gap,
        preconditions: candidate.preconditions.clone(),
        recommendation: candidate.recommendation.clone(),
        target: candidate.target.clone(),
    }
}

fn ratio_label(before: &SymbolicCost, after: &SymbolicCost) -> Option<String> {
    let before_class = before.class_label();
    let after_class = after.class_label();
    if before_class == after_class {
        Some("constant-factor gain within the same asymptotic class".into())
    } else {
        Some(format!("{before_class} -> {after_class}"))
    }
}

fn compute_output_bound(
    context: &AnalyzerContext<'_>,
    sites: &[SiteCost],
    peak_bound: &CostBound,
    _tree: &LoopNestTree,
) -> Option<CostBound> {
    let mut return_values = Vec::new();
    for block in &context.function.blocks {
        for inst in &block.insts {
            if inst.opcode == "py.return" {
                if let Some(&value) = inst.args.first() {
                    return_values.push(value);
                }
            }
        }
    }
    let value = return_values.last().copied()?;
    if let Some(def) = context.defs.get(&value) {
        if matches!(
            def.opcode.as_str(),
            "py.literal.list"
                | "py.literal.tuple"
                | "py.literal.set"
                | "py.literal.dict"
                | "py.comprehension"
        ) {
            let result = def.results.first().copied();
            if let Some(site) = result.and_then(|_result| {
                sites
                    .iter()
                    .find(|site| site.inst == def.id && site.intrinsic.output_bytes.is_some())
                    .or_else(|| sites.iter().find(|site| site.inst == def.id))
            }) {
                if let Some(output) = &site.amplified.output_bytes {
                    return Some(CostBound::bounded(CostUnit::Bytes, output.clone()));
                }
                return Some(CostBound::bounded(
                    CostUnit::Bytes,
                    site.amplified.cumulative_alloc_bytes.clone(),
                ));
            }
            let _ = result;
        }
        if let Some(site) = sites.iter().find(|site| site.inst == def.id) {
            if let Some(output) = &site.amplified.output_bytes {
                return Some(CostBound::bounded(CostUnit::Bytes, output.clone()));
            }
        }
    }
    if let Some(name) = value_name(context.function, value) {
        let hint = context.hints.get(&name);
        if matches!(
            hint,
            ContainerKind::List
                | ContainerKind::Tuple
                | ContainerKind::Set
                | ContainerKind::Dict
                | ContainerKind::DataFrame
                | ContainerKind::LazyFrame
                | ContainerKind::NdArray
        ) {
            return Some(CostBound::bounded(
                CostUnit::Bytes,
                peak_bound
                    .upper
                    .clone()
                    .unwrap_or(SymbolicCost::Constant(0)),
            ));
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn classify_instruction<'a>(
    context: &AnalyzerContext<'a>,
    inst: &'a Instruction,
    block: BlockId,
    loop_path: &[usize],
    _loop_bounds: &[BoundExpr],
    pending_candidates: &mut Vec<PendingCandidate>,
    opaque_dependencies: &mut Vec<OpaqueDependency>,
    internal_call_drafts: &mut Vec<InternalCallDraft>,
    has_opaque_call: &mut bool,
) -> Option<SiteDraft> {
    let opcode = inst.opcode.as_str();
    let slice = context
        .source
        .and_then(|source| source_slice(source, &inst.span))
        .unwrap_or("");
    if context
        .used_as_callee
        .contains(&inst.results.first().copied().unwrap_or(u32::MAX))
    {
        return None;
    }
    match opcode {
        "py.truth" | "py.iter" => Some(SiteDraft {
            inst: inst.id,
            block,
            opcode: inst.opcode.clone(),
            span: inst.span.clone(),
            intrinsic: IntrinsicCost::new(
                SymbolicCost::Constant(1),
                SymbolicCost::Constant(0),
                SymbolicCost::Constant(0),
            ),
            retained_peak: false,
            opaque_symbol: None,
            catalog_target: None,
            optimality_gap: OptimalityGap::no_proven_gain("control or iteration step"),
        }),
        "mem.state"
        | "py.unbound"
        | "phi"
        | "py.branch"
        | "py.load_builtin"
        | "py.load_global"
        | "py.load_global_or_builtin"
        | "py.load_local_checked"
        | "py.load_cell"
        | "py.load_namespace_fallback"
        | "py.load_unbound_cell"
        | "py.name"
        | "py.bind_local"
        | "py.store_global"
        | "py.store_cell"
        | "py.store_class"
        | "py.literal"
        | "py.none"
        | "py.pass"
        | "py.global"
        | "py.nonlocal"
        | "py.argument.keyword"
        | "py.return"
        | "py.function.define"
        | "py.async_function.define"
        | "py.class.define"
        | "py.import"
        | "py.yield"
        | "py.yield_from"
        | "py.await"
        | "py.raise"
        | "py.delete_name"
        | "py.exception.current"
        | "py.exception.clear_binding"
        | "py.return.pending"
        | "py.break"
        | "py.continue"
        | "py.break.pending"
        | "py.continue.pending"
        | "py.invalid_loop_transfer"
        | "py.default.positional"
        | "py.default.keyword_only"
        | "py.default.positional_only" => None,
        "py.iter.next" | "py.async_iter.next" => Some(SiteDraft {
            inst: inst.id,
            block,
            opcode: inst.opcode.clone(),
            span: inst.span.clone(),
            intrinsic: IntrinsicCost::new(
                SymbolicCost::Constant(1),
                SymbolicCost::Constant(0),
                SymbolicCost::Constant(0),
            ),
            retained_peak: false,
            opaque_symbol: None,
            catalog_target: None,
            optimality_gap: OptimalityGap::no_proven_gain("loop iteration step"),
        }),
        "py.literal.list" | "py.literal.tuple" | "py.literal.set" | "py.literal.dict" => {
            let elements = inst.args.len() as u64;
            let bytes_per = if matches!(opcode, "py.literal.dict" | "py.literal.set") {
                16
            } else {
                ELEMENT_BYTES
            };
            let size = SymbolicCost::Constant(
                CONTAINER_HEADER_BYTES.saturating_add(bytes_per.saturating_mul(elements)),
            );
            let retained = inst
                .results
                .first()
                .is_some_and(|result| context.retained_values.contains(result));
            let mut intrinsic =
                IntrinsicCost::new(SymbolicCost::Constant(1), size.clone(), size.clone());
            intrinsic.output_bytes = Some(size);
            Some(SiteDraft {
                inst: inst.id,
                block,
                opcode: inst.opcode.clone(),
                span: inst.span.clone(),
                intrinsic,
                retained_peak: retained,
                opaque_symbol: None,
                catalog_target: None,
                optimality_gap: OptimalityGap::no_proven_gain("container literal allocation"),
            })
        }
        "py.comprehension" => {
            let size = SymbolicCost::Constant(CONTAINER_HEADER_BYTES);
            let retained = inst
                .results
                .first()
                .is_some_and(|result| context.retained_values.contains(result));
            Some(SiteDraft {
                inst: inst.id,
                block,
                opcode: inst.opcode.clone(),
                span: inst.span.clone(),
                intrinsic: IntrinsicCost::new(
                    SymbolicCost::Constant(1),
                    size.clone(),
                    size.clone(),
                ),
                retained_peak: retained,
                opaque_symbol: None,
                catalog_target: None,
                optimality_gap: OptimalityGap::no_proven_gain("comprehension container allocation"),
            })
        }
        "py.comprehension.insert" => {
            let bytes = SymbolicCost::Constant(ELEMENT_BYTES);
            Some(SiteDraft {
                inst: inst.id,
                block,
                opcode: inst.opcode.clone(),
                span: inst.span.clone(),
                intrinsic: IntrinsicCost::new(SymbolicCost::Constant(1), bytes.clone(), bytes),
                retained_peak: true,
                opaque_symbol: None,
                catalog_target: None,
                optimality_gap: OptimalityGap::no_proven_gain("retained container insertion"),
            })
        }
        "py.call" => classify_call(
            context,
            inst,
            block,
            loop_path,
            slice,
            pending_candidates,
            opaque_dependencies,
            internal_call_drafts,
            has_opaque_call,
        ),
        "py.call_opaque" => classify_opaque_call(
            context,
            inst,
            block,
            loop_path,
            slice,
            pending_candidates,
            opaque_dependencies,
            has_opaque_call,
        ),
        "py.comparison_operator" => {
            if is_membership_operator(slice) {
                classify_membership(context, inst, block, loop_path, slice, pending_candidates)
            } else {
                Some(primitive_site(
                    inst,
                    block,
                    SymbolicCost::Constant(1),
                    OptimalityGap::no_proven_gain("comparison operation"),
                ))
            }
        }
        "py.binary_operator"
        | "py.unary_operator"
        | "py.boolean_operator"
        | "py.not_operator"
        | "py.operator.@"
        | "py.operator.*"
        | "py.operator.+" => {
            if slice.contains('@') || opcode == "py.operator.@" {
                Some(numpy_matmul_site(context, inst, block))
            } else if slice.contains('+')
                && !loop_path.is_empty()
                && is_string_concat_accumulation(context, inst, slice)
            {
                classify_string_concat(context, inst, block, loop_path, pending_candidates)
            } else {
                Some(primitive_site(
                    inst,
                    block,
                    SymbolicCost::Constant(1),
                    OptimalityGap::no_proven_gain("primitive operator"),
                ))
            }
        }
        "py.inplace.+" | "py.inplace.+=" | "py.inplace.++" => {
            classify_inplace(context, inst, block, loop_path, slice, pending_candidates)
        }
        "py.getattr_opaque"
            if context
                .function
                .calls
                .iter()
                .any(|call| call.inst == inst.id) =>
        {
            classify_opaque_call(
                context,
                inst,
                block,
                loop_path,
                slice,
                pending_candidates,
                opaque_dependencies,
                has_opaque_call,
            )
        }
        "py.getattr_opaque" => {
            if let Some(&callee) = inst.results.first() {
                if context.used_as_callee.contains(&callee) {
                    return None;
                }
            }
            Some(primitive_site(
                inst,
                block,
                SymbolicCost::Constant(1),
                OptimalityGap::no_proven_gain("attribute access"),
            ))
        }
        "py.subscript" => {
            // The operands are the receiver, the index and the memory state.
            // More index operands mean one index per axis (`grid[:, k]`): a
            // list takes no such index, and an array answers it with a view.
            // And the colon must be this subscript's own, not the one of a
            // slice inside its index (`points[order[k : k + 64]]`).
            let own_slice = inst
                .args
                .get(1)
                .and_then(|index| context.defs.get(index))
                .is_some_and(|def| def.opcode == "py.slice");
            if slice.contains(':') && inst.args.len() <= 3 && own_slice {
                classify_slice_copy(context, inst, block, loop_path, slice, pending_candidates)
            } else {
                Some(primitive_site(
                    inst,
                    block,
                    SymbolicCost::Constant(1),
                    OptimalityGap::no_proven_gain("subscript access"),
                ))
            }
        }
        "py.setitem" | "py.setattr" => Some(primitive_site(
            inst,
            block,
            SymbolicCost::Constant(1),
            OptimalityGap::no_proven_gain("mutation operation"),
        )),
        "py.expression.opaque" => {
            let symbol = opaque_symbol_for_inst(context, inst);
            *has_opaque_call = true;
            opaque_dependencies.push(OpaqueDependency {
                function: context.function.id,
                inst: inst.id,
                span: inst.span.clone(),
                symbol: symbol.clone().unwrap_or_default(),
                reason: "opaque Python expression".into(),
                target: Some(inst.opcode.clone()),
                affects_cpu: true,
                affects_memory: true,
            });
            Some(opaque_site(inst, block, "opaque Python expression", symbol))
        }
        _ => {
            if opcode.starts_with("py.inplace.") {
                classify_inplace(context, inst, block, loop_path, slice, pending_candidates)
            } else if opcode.starts_with("py.operator.") || opcode == "py.slice" {
                Some(primitive_site(
                    inst,
                    block,
                    SymbolicCost::Constant(1),
                    OptimalityGap::no_proven_gain("primitive Python operator"),
                ))
            } else {
                Some(primitive_site(
                    inst,
                    block,
                    SymbolicCost::Constant(1),
                    OptimalityGap::no_proven_gain("primitive operation"),
                ))
            }
        }
    }
}

/// Values bound to a source-level name: parameters and local, cell or
/// global bindings. Two of them in one alias fact share an object.
fn named_values(function: &FunctionIr) -> BTreeSet<ValueId> {
    let mut named: BTreeSet<ValueId> = function.params.iter().copied().collect();
    for inst in function.blocks.iter().flat_map(|block| &block.insts) {
        if matches!(
            inst.opcode.as_str(),
            "py.bind_local" | "py.store_cell" | "py.store_global" | "py.store_class"
        ) {
            named.extend(inst.results.iter().copied());
        }
    }
    named
}

/// An operand of `inst` may be the same object as another named value.
/// Plain bindings of temporaries are not aliasing: both sides must be named.
fn site_may_alias(function: &FunctionIr, inst: &Instruction, named: &BTreeSet<ValueId>) -> bool {
    let operands: BTreeSet<ValueId> = inst.args.iter().copied().collect();
    function.aliases.iter().any(|alias| {
        let possible = !matches!(alias.fact, Knowledge::Exact(AliasKind::Disjoint));
        let touches = operands.contains(&alias.left) || operands.contains(&alias.right);
        possible
            && touches
            && alias.left != alias.right
            && named.contains(&alias.left)
            && named.contains(&alias.right)
    })
}

/// The site allocates a copy of existing data or a temporary container.
fn site_copies(draft: &SiteDraft) -> bool {
    let alloc = &draft.intrinsic.cumulative_alloc_bytes;
    if alloc.is_zero() || alloc.is_unknown() {
        return false;
    }
    let opcode = draft.opcode.as_str();
    matches!(
        opcode,
        "py.subscript"
            | "py.operator.+"
            | "py.operator.*"
            | "py.inplace.+="
            | "py.inplace.*="
            | "py.comprehension"
            | "py.comprehension.insert"
    ) || opcode.starts_with("py.literal.")
        || draft.catalog_target.as_deref().is_some_and(|target| {
            matches!(
                target,
                "builtins.list"
                    | "builtins.tuple"
                    | "builtins.set"
                    | "builtins.frozenset"
                    | "builtins.dict"
                    | "builtins.sorted"
                    | "builtins.bytes"
                    | "builtins.bytearray"
                    | "copy.copy"
                    | "copy.deepcopy"
            ) || target.ends_with(".copy")
                || target.ends_with("__add__")
                || target.ends_with("__iadd__")
                || target.ends_with("__getitem__")
        })
}

/// Calls of `function` into its recursive `component`, and their shape.
fn recurrence_of(function: &FunctionIr, component: &[FnId]) -> (BTreeSet<InstId>, Recurrence) {
    let calls: BTreeSet<InstId> = function
        .calls
        .iter()
        .filter(|call| {
            call.targets.value().is_some_and(|targets| {
                targets
                    .iter()
                    .any(|target| target.function.is_some_and(|id| component.contains(&id)))
            })
        })
        .map(|call| call.inst)
        .collect();
    let defs = definition_map(function);
    let params: BTreeSet<ValueId> = function.params.iter().copied().collect();
    let guarded = function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .any(|inst| inst.opcode == "py.branch");
    let literal = |value: ValueId| value_int_literal(function, value).filter(|c| *c > 0);
    let shrink_of = |value: ValueId| -> Option<Shrink> {
        let def = defs.get(&value)?;
        let operand = |index: usize| def.args.get(index).copied();
        let from_param = operand(0).is_some_and(|first| params.contains(&first));
        if !from_param {
            return None;
        }
        let constant = operand(1).and_then(literal);
        match def.opcode.as_str() {
            "py.operator.-" => constant.map(|c| Shrink::Subtract(c as u64)),
            "py.operator.//" => constant
                .filter(|c| *c >= 2)
                .map(|c| Shrink::Divide(c as u64)),
            "py.operator.>>" => constant
                .filter(|c| *c < 63)
                .map(|c| Shrink::Divide(1u64 << c)),
            "py.subscript" => {
                let slice = defs.get(&operand(1)?)?;
                let lower = slice.args.first().copied().and_then(literal)?;
                (slice.opcode == "py.slice"
                    && value_name(function, slice.results.first().copied()?).as_deref()
                        == Some("x:"))
                .then_some(Shrink::Subtract(lower as u64))
            }
            _ => None,
        }
    };
    let mut shrink: Option<Shrink> = None;
    let mut bounded = guarded && !calls.is_empty();
    for inst in function.blocks.iter().flat_map(|block| &block.insts) {
        if !calls.contains(&inst.id) {
            continue;
        }
        // The slowest shrink of the arguments drives the measure of this call.
        let best = call_arguments(inst)
            .iter()
            .filter_map(|value| shrink_of(*value))
            .max_by_key(|shrink| slowness(*shrink));
        match best {
            Some(found) => {
                shrink = Some(match shrink {
                    Some(current) if slowness(current) >= slowness(found) => current,
                    _ => found,
                });
            }
            None => bounded = false,
        }
    }
    let recurrence = Recurrence {
        branches: u32::try_from(calls.len()).unwrap_or(u32::MAX),
        shrink: shrink.filter(|_| bounded),
    };
    (calls, recurrence)
}

/// A call whose only target is a recursive function carries its recurrence.
fn annotate_recursive_calls(
    function: &FunctionIr,
    sites: &mut [SiteCost],
    recurrences: &BTreeMap<FnId, Recurrence>,
) {
    if recurrences.is_empty() {
        return;
    }
    for call in &function.calls {
        let Some([target]) = call.targets.value().map(Vec::as_slice) else {
            continue;
        };
        let Some(recurrence) = target.function.and_then(|id| recurrences.get(&id)) else {
            continue;
        };
        for site in sites.iter_mut().filter(|site| site.inst == call.inst) {
            site.recurrence = Some(recurrence.clone());
        }
    }
}

/// Order shrinks by how slowly they reduce the measure: any subtraction is
/// slower than any division, smaller steps are slower.
fn slowness(shrink: Shrink) -> (u8, std::cmp::Reverse<u64>) {
    match shrink {
        Shrink::Subtract(c) => (1, std::cmp::Reverse(c)),
        Shrink::Divide(c) => (0, std::cmp::Reverse(c)),
    }
}

fn primitive_site(
    inst: &Instruction,
    block: BlockId,
    cpu: SymbolicCost,
    gap: OptimalityGap,
) -> SiteDraft {
    SiteDraft {
        inst: inst.id,
        block,
        opcode: inst.opcode.clone(),
        span: inst.span.clone(),
        intrinsic: IntrinsicCost::new(cpu, SymbolicCost::Constant(0), SymbolicCost::Constant(0)),
        retained_peak: false,
        opaque_symbol: None,
        catalog_target: None,
        optimality_gap: gap,
    }
}

fn opaque_site(
    inst: &Instruction,
    block: BlockId,
    reason: &str,
    symbol: Option<SymbolId>,
) -> SiteDraft {
    let unknown = SymbolicCost::unknown(reason.to_owned(), symbol.clone());
    let mut intrinsic = IntrinsicCost::new(unknown.clone(), unknown.clone(), unknown.clone());
    intrinsic.input_bytes = None;
    intrinsic.output_bytes = None;
    SiteDraft {
        inst: inst.id,
        block,
        opcode: inst.opcode.clone(),
        span: inst.span.clone(),
        intrinsic,
        retained_peak: false,
        opaque_symbol: symbol.clone(),
        catalog_target: None,
        optimality_gap: OptimalityGap::Unknown {
            reason: reason.to_owned(),
            symbol,
        },
    }
}

fn is_membership_operator(slice: &str) -> bool {
    for token in [" in ", "not in "] {
        if slice.contains(token) {
            return true;
        }
    }
    let trimmed = slice.trim();
    if trimmed.starts_with("not in ") || trimmed.starts_with("in ") {
        return true;
    }
    // Handles parenthesized/newline forms conservatively.
    slice.split_whitespace().any(|word| word == "in") && !slice.contains(" is ")
}

fn is_string_concat_accumulation(
    context: &AnalyzerContext<'_>,
    inst: &Instruction,
    slice: &str,
) -> bool {
    let is_inplace = inst.opcode.starts_with("py.inplace.");
    if !is_inplace && !slice.contains('+') {
        return false;
    }
    let Some(&left) = inst.args.first() else {
        return false;
    };
    let left_name = value_name(context.function, left);
    // A plain `x = a + b` in a loop is only an accumulator when it writes
    // back to `a` (`s = s + chunk`); otherwise it is a one-shot temporary.
    if !is_inplace {
        let Some(name) = left_name.as_deref() else {
            return false;
        };
        if !writes_back_to_name(context, inst, name) {
            return false;
        }
    }
    let left_hint = left_name
        .as_deref()
        .map(|name| context.hints.get(name))
        .unwrap_or(ContainerKind::Unknown);
    if matches!(left_hint, ContainerKind::Str | ContainerKind::Bytes) {
        return true;
    }
    if value_is_string_like(context, left, 0) {
        return true;
    }
    inst.args
        .iter()
        .skip(1)
        .any(|&arg| value_is_string_like(context, arg, 0))
}

fn writes_back_to_name(context: &AnalyzerContext<'_>, inst: &Instruction, name: &str) -> bool {
    let Some(&result) = inst.results.first() else {
        return false;
    };
    for block in &context.function.blocks {
        for candidate in &block.insts {
            if !candidate.args.contains(&result) {
                continue;
            }
            if !matches!(
                candidate.opcode.as_str(),
                "py.bind_local" | "py.store_local" | "py.store_cell" | "py.store_global"
            ) {
                continue;
            }
            let Some(output) = candidate.results.first() else {
                continue;
            };
            if value_name(context.function, *output).as_deref() == Some(name) {
                return true;
            }
            if context
                .source
                .and_then(|source| source_slice(source, &candidate.span))
                .is_some_and(|text| text.trim() == name)
            {
                return true;
            }
        }
    }
    false
}

fn value_is_string_like(context: &AnalyzerContext<'_>, value: ValueId, depth: usize) -> bool {
    if depth > 6 {
        return false;
    }
    if let Some(name) = value_name(context.function, value) {
        if matches!(
            context.hints.get(&name),
            ContainerKind::Str | ContainerKind::Bytes
        ) {
            return true;
        }
    }
    let Some(def) = context.defs.get(&value).copied() else {
        return false;
    };
    let slice = context
        .source
        .and_then(|source| source_slice(source, &def.span))
        .unwrap_or("");
    match def.opcode.as_str() {
        "py.string" | "py.interpolation" | "py.literal.string" => true,
        "py.literal" => looks_like_string_literal(slice),
        "py.call" => match call_symbol(context.function, def).as_deref() {
            Some("builtins.str" | "builtins.bytes" | "builtins.format" | "builtins.chr") => true,
            Some("builtins.oct" | "builtins.hex" | "builtins.bin") => true,
            _ => {
                // A method call such as `"{}".format(...)` or `str.join(...)`
                // produces a string even when its receiver is not a local hint.
                let trimmed = slice.trim_end();
                trimmed.ends_with(')')
                    && (slice.contains(".join(")
                        || slice.contains(".format(")
                        || slice.contains(".encode(")
                        || slice.contains(".decode(")
                        || slice.contains(".lstrip(")
                        || slice.contains(".rstrip(")
                        || slice.contains(".strip("))
            }
        },
        "py.operator.+" => def
            .args
            .iter()
            .any(|&arg| value_is_string_like(context, arg, depth + 1)),
        "py.load_local_checked" | "py.load_local" | "py.load_global" => {
            let name = value_name(context.function, value);
            name.as_deref().is_some_and(|name| {
                matches!(
                    context.hints.get(name),
                    ContainerKind::Str | ContainerKind::Bytes
                )
            })
        }
        _ => looks_like_string_literal(slice),
    }
}

fn looks_like_string_literal(text: &str) -> bool {
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return false;
    }
    let bytes = trimmed.as_bytes();
    let mut index = 0;
    while index < 2 && index < bytes.len() {
        match bytes[index].to_ascii_lowercase() {
            b'r' | b'b' | b'f' | b'u' => index += 1,
            _ => break,
        }
    }
    matches!(bytes.get(index), Some(b'"' | b'\''))
}

#[allow(clippy::too_many_arguments)]
fn classify_call<'a>(
    context: &AnalyzerContext<'a>,
    inst: &'a Instruction,
    block: BlockId,
    loop_path: &[usize],
    slice: &str,
    pending_candidates: &mut Vec<PendingCandidate>,
    opaque_dependencies: &mut Vec<OpaqueDependency>,
    internal_call_drafts: &mut Vec<InternalCallDraft>,
    has_opaque_call: &mut bool,
) -> Option<SiteDraft> {
    let info = describe_call(context, inst, slice);
    if let Some(callee) = info.internal {
        return classify_internal_call(
            context,
            inst,
            block,
            loop_path,
            callee,
            internal_call_drafts,
        );
    }
    if let Some(symbol) = &info.target_symbol {
        match symbol.as_str() {
            "builtins.range" => {
                return Some(primitive_site(
                    inst,
                    block,
                    SymbolicCost::Constant(1),
                    OptimalityGap::no_proven_gain("range construction"),
                ));
            }
            "builtins.len" => {
                return Some(primitive_site(
                    inst,
                    block,
                    SymbolicCost::Constant(1),
                    OptimalityGap::no_proven_gain("len lookup is O(1)"),
                ));
            }
            "builtins.sorted" => {
                let size_var = call_arguments(inst)
                    .first()
                    .and_then(|value| value_name(context.function, *value))
                    .unwrap_or_else(|| "N".into());
                if let Some(entry) = context.catalog.lookup("builtins.sorted") {
                    let mut summary = entry.summary.clone();
                    summary.cpu = SymbolicCost::mul([
                        SymbolicCost::Variable(size_var.clone()),
                        SymbolicCost::log(SymbolicCost::Variable(size_var.clone())),
                    ]);
                    summary.cumulative_alloc_bytes = SymbolicCost::add([
                        SymbolicCost::Constant(CONTAINER_HEADER_BYTES),
                        SymbolicCost::mul([
                            SymbolicCost::Constant(ELEMENT_BYTES),
                            SymbolicCost::Variable(size_var.clone()),
                        ]),
                    ]);
                    summary.peak_extra_bytes = summary.cumulative_alloc_bytes.clone();
                    summary.input_bytes = Some(SymbolicCost::mul([
                        SymbolicCost::Constant(ELEMENT_BYTES),
                        SymbolicCost::Variable(size_var),
                    ]));
                    summary.output_bytes = Some(summary.cumulative_alloc_bytes.clone());
                    return Some(catalog_site(inst, block, entry, summary));
                }
            }
            "builtins.list" | "builtins.tuple" | "builtins.set" | "builtins.dict" => {
                return classify_materialization(
                    context,
                    inst,
                    block,
                    loop_path,
                    slice,
                    pending_candidates,
                );
            }
            _ => {}
        }
    }
    if let Some(target) = info.catalog_target_or_label(context) {
        if let Some(site) = classify_catalog_call(
            context,
            inst,
            block,
            loop_path,
            slice,
            &info,
            target,
            pending_candidates,
        ) {
            return Some(site);
        }
    }
    if let Some(entry) = context.catalog.lookup(&info.label) {
        return Some(catalog_site(inst, block, entry, entry.summary.clone()));
    }
    // Unresolved py.call with unknown targets is opaque.
    let symbol = opaque_symbol_for_inst(context, inst);
    let reason = info
        .unknown_reason
        .clone()
        .unwrap_or_else(|| format!("unresolved call to {}", info.label));
    let symbol = info.unknown_symbol.clone().or(symbol);
    *has_opaque_call = true;
    opaque_dependencies.push(OpaqueDependency {
        function: context.function.id,
        inst: inst.id,
        span: inst.span.clone(),
        symbol: symbol.clone().unwrap_or_default(),
        reason: reason.clone(),
        target: Some(info.label.clone()),
        affects_cpu: true,
        affects_memory: true,
    });
    Some(opaque_site(inst, block, &reason, symbol))
}

#[allow(clippy::too_many_arguments)]
fn classify_opaque_call<'a>(
    context: &AnalyzerContext<'a>,
    inst: &'a Instruction,
    block: BlockId,
    loop_path: &[usize],
    slice: &str,
    pending_candidates: &mut Vec<PendingCandidate>,
    opaque_dependencies: &mut Vec<OpaqueDependency>,
    has_opaque_call: &mut bool,
) -> Option<SiteDraft> {
    let info = describe_call(context, inst, slice);
    if let Some(method) = &info.method {
        if method == "append" && info.receiver_kind == ContainerKind::List {
            let bytes = SymbolicCost::Constant(ELEMENT_BYTES);
            let mut intrinsic = IntrinsicCost::new(SymbolicCost::Constant(1), bytes.clone(), bytes);
            intrinsic.output_bytes = None;
            return Some(SiteDraft {
                inst: inst.id,
                block,
                opcode: inst.opcode.clone(),
                span: inst.span.clone(),
                intrinsic,
                retained_peak: true,
                opaque_symbol: None,
                catalog_target: Some("list.append".into()),
                optimality_gap: OptimalityGap::no_proven_gain("amortized O(1) append"),
            });
        }
    }
    // Explicit codecs and error handlers can invoke user-registered code.
    // Only the no-argument method on a known string uses the UTF-8 contract.
    let default_encoding = info.receiver_kind == ContainerKind::Str
        && info.receiver.is_some()
        && call_arguments(inst).is_empty();
    if info.method.as_deref() != Some("encode") || default_encoding {
        if let Some(target) = info.catalog_target_or_label(context) {
            if let Some(site) = classify_catalog_call(
                context,
                inst,
                block,
                loop_path,
                slice,
                &info,
                target,
                pending_candidates,
            ) {
                return Some(site);
            }
        }
        if let Some(entry) = context.catalog.lookup(&info.label) {
            return Some(catalog_site(inst, block, entry, entry.summary.clone()));
        }
    }
    let symbol = info
        .unknown_symbol
        .clone()
        .or_else(|| opaque_symbol_for_inst(context, inst));
    let reason = info
        .unknown_reason
        .clone()
        .unwrap_or_else(|| format!("opaque call to {}", info.label));
    *has_opaque_call = true;
    opaque_dependencies.push(OpaqueDependency {
        function: context.function.id,
        inst: inst.id,
        span: inst.span.clone(),
        symbol: symbol.clone().unwrap_or_default(),
        reason: reason.clone(),
        target: Some(info.label.clone()),
        affects_cpu: true,
        affects_memory: true,
    });
    Some(opaque_site(inst, block, &reason, symbol))
}

impl CallInfo {
    fn catalog_target_or_label(&self, context: &AnalyzerContext<'_>) -> Option<String> {
        if let Some(symbol) = &self.target_symbol {
            if context.catalog.lookup(symbol).is_some() {
                return Some(symbol.clone());
            }
        }
        if let Some(method) = &self.method {
            if let Some(entry) = context.catalog.lookup_method(
                method,
                self.module.as_deref(),
                container_type_name(self.receiver_kind),
            ) {
                return Some(entry.target.clone());
            }
            if let Some(module) = &self.module {
                let full = format!("{module}.{method}");
                if let Some(entry) = context.catalog.lookup(&full) {
                    return Some(entry.target.clone());
                }
            }
        }
        None
    }
}

fn container_type_name(kind: ContainerKind) -> Option<&'static str> {
    match kind {
        ContainerKind::DataFrame => Some("dataframe"),
        ContainerKind::LazyFrame => Some("lazyframe"),
        ContainerKind::List => Some("list"),
        ContainerKind::Tuple => Some("tuple"),
        ContainerKind::Set => Some("set"),
        ContainerKind::Dict => Some("dict"),
        ContainerKind::Deque => Some("collections.deque"),
        ContainerKind::Str => Some("str"),
        ContainerKind::Bytes => Some("bytes"),
        ContainerKind::NdArray => Some("ndarray"),
        ContainerKind::RegexPattern => Some("regex"),
        ContainerKind::Unknown => None,
    }
}

fn catalog_site(
    inst: &Instruction,
    block: BlockId,
    entry: &CatalogEntry,
    summary: CostSummary,
) -> SiteDraft {
    let mut intrinsic = IntrinsicCost::new(
        summary.cpu,
        summary.cumulative_alloc_bytes,
        summary.peak_extra_bytes,
    );
    intrinsic.input_bytes = summary.input_bytes;
    intrinsic.output_bytes = summary.output_bytes;
    SiteDraft {
        inst: inst.id,
        block,
        opcode: inst.opcode.clone(),
        span: inst.span.clone(),
        intrinsic,
        retained_peak: false,
        opaque_symbol: None,
        catalog_target: Some(entry.target.clone()),
        optimality_gap: entry.optimality_gap.clone(),
    }
}

fn call_depends_on_loop_var(
    context: &AnalyzerContext<'_>,
    inst: &Instruction,
    loop_path: &[usize],
) -> bool {
    let loop_vars: BTreeSet<String> = loop_path
        .iter()
        .filter_map(|id| context.tree.regions[*id].induction_var.clone())
        .collect();
    if loop_vars.is_empty() {
        return false;
    }
    call_arguments(inst)
        .iter()
        .any(|value| value_depends_on_names(context, *value, &loop_vars, 0))
}

fn value_depends_on_names(
    context: &AnalyzerContext<'_>,
    value: ValueId,
    names: &BTreeSet<String>,
    depth: usize,
) -> bool {
    if depth > 12 {
        return false;
    }
    if let Some(name) = value_name_deep(context, value) {
        if names.contains(&name) {
            return true;
        }
    }
    let Some(def) = context.defs.get(&value).copied() else {
        return false;
    };
    def.args
        .iter()
        .chain(def.phi_inputs.iter().map(|input| &input.value))
        .any(|arg| value_depends_on_names(context, *arg, names, depth + 1))
}

#[allow(clippy::too_many_arguments)]
fn classify_catalog_call(
    context: &AnalyzerContext<'_>,
    inst: &Instruction,
    block: BlockId,
    loop_path: &[usize],
    slice: &str,
    info: &CallInfo,
    target: String,
    pending_candidates: &mut Vec<PendingCandidate>,
) -> Option<SiteDraft> {
    let entry = context.catalog.lookup(&target)?;
    match target.as_str() {
        "list.__contains__" | "tuple.__contains__" => {
            classify_membership(context, inst, block, loop_path, slice, pending_candidates)
        }
        "set.__contains__" | "dict.__contains__" => {
            Some(catalog_site(inst, block, entry, entry.summary.clone()))
        }
        "re.compile" => {
            let inside_loop =
                !loop_path.is_empty() && !call_depends_on_loop_var(context, inst, loop_path);
            if inside_loop {
                let intrinsic = IntrinsicCost::new(
                    SymbolicCost::Constant(100),
                    SymbolicCost::Constant(128),
                    SymbolicCost::Constant(128),
                );
                pending_candidates.push(PendingCandidate {
            withheld: false,
                    kind: AntiPattern::LoopInvariantRegexCompile,
                    intrinsic_inst: inst.id,
                    intrinsic_span: inst.span.clone(),
                    target: entry.target.clone(),
                    catalog_target: Some(entry.target.clone()),
                    before_intrinsic: intrinsic,
                    after_per_iter: IntrinsicCost::new(
                        SymbolicCost::Constant(1),
                        SymbolicCost::Constant(0),
                        SymbolicCost::Constant(0),
                    ),
                    after_once: IntrinsicCost::new(
                        SymbolicCost::Constant(100),
                        SymbolicCost::Constant(128),
                        SymbolicCost::Constant(128),
                    ),
                    driven_loop: None,
                    requires_loop: true,
                    preconditions: regex_preconditions(),
                    recommendation: "Hoist re.compile(pattern, flags) outside the loop and reuse the compiled pattern.".into(),
                });
                Some(catalog_site(inst, block, entry, entry.summary.clone()))
            } else {
                Some(catalog_site(inst, block, entry, entry.summary.clone()))
            }
        }
        "str.join" => Some(catalog_site(inst, block, entry, entry.summary.clone())),
        "numpy.matmul" | "operator.matmul" => Some(numpy_matmul_site(context, inst, block)),
        "numpy.sum" | "numpy.mean" => {
            let size = call_arguments(inst)
                .first()
                .and_then(|value| value_name(context.function, *value))
                .unwrap_or_else(|| "M".into());
            let mut summary = entry.summary.clone();
            summary.cpu = SymbolicCost::Variable(size);
            Some(catalog_site(inst, block, entry, summary))
        }
        "pandas.DataFrame.iterrows" => {
            classify_rowwise(context, inst, block, loop_path, entry, pending_candidates)
        }
        "pandas.DataFrame.apply" => {
            let compact: String = slice
                .chars()
                .filter(|character| !character.is_whitespace())
                .collect();
            if compact.contains("axis=1") {
                classify_rowwise(context, inst, block, loop_path, entry, pending_candidates)
            } else {
                Some(catalog_site(inst, block, entry, entry.summary.clone()))
            }
        }
        "pandas.concat" => {
            classify_concat(context, inst, block, loop_path, entry, pending_candidates)
        }
        "pandas.DataFrame.copy" => {
            classify_loop_copy(context, inst, block, loop_path, entry, pending_candidates)
        }
        "polars.LazyFrame.collect" => {
            if !loop_path.is_empty() {
                let size = info.receiver_name.clone().unwrap_or_else(|| "M".into());
                let size_cost = SymbolicCost::Variable(size);
                let intrinsic = IntrinsicCost::new(
                    size_cost.clone(),
                    SymbolicCost::mul([SymbolicCost::Constant(ELEMENT_BYTES), size_cost.clone()]),
                    SymbolicCost::mul([SymbolicCost::Constant(ELEMENT_BYTES), size_cost.clone()]),
                );
                pending_candidates.push(PendingCandidate {
            withheld: false,
                    kind: AntiPattern::PrematureCollect,
                    intrinsic_inst: inst.id,
                    intrinsic_span: inst.span.clone(),
                    target: entry.target.clone(),
                    catalog_target: Some(entry.target.clone()),
                    before_intrinsic: intrinsic,
                    after_per_iter: IntrinsicCost::new(
                        SymbolicCost::Constant(1),
                        SymbolicCost::Constant(0),
                        SymbolicCost::Constant(0),
                    ),
                    after_once: IntrinsicCost::new(
                        size_cost.clone(),
                        SymbolicCost::mul([
                            SymbolicCost::Constant(ELEMENT_BYTES),
                            size_cost.clone(),
                        ]),
                        SymbolicCost::mul([
                            SymbolicCost::Constant(ELEMENT_BYTES),
                            size_cost,
                        ]),
                    ),
                    driven_loop: None,
                    requires_loop: true,
                    preconditions: collect_preconditions(),
                    recommendation: "Build the lazy plan once and call collect() once outside the loop (or batch execution) instead of materializing on each iteration.".into(),
                });
                Some(catalog_site(inst, block, entry, entry.summary.clone()))
            } else {
                Some(catalog_site(inst, block, entry, entry.summary.clone()))
            }
        }
        "polars.LazyFrame.lazy" | "polars.plan" | "polars.scan" => {
            Some(catalog_site(inst, block, entry, entry.summary.clone()))
        }
        "builtins.list" | "builtins.tuple" | "builtins.set" | "builtins.dict" => {
            classify_materialization(context, inst, block, loop_path, slice, pending_candidates)
        }
        _ => Some(catalog_site(inst, block, entry, entry.summary.clone())),
    }
}

fn classify_membership(
    context: &AnalyzerContext<'_>,
    inst: &Instruction,
    block: BlockId,
    loop_path: &[usize],
    _slice: &str,
    pending_candidates: &mut Vec<PendingCandidate>,
) -> Option<SiteDraft> {
    let container = inst
        .args
        .get(1)
        .copied()
        .or_else(|| inst.args.first().copied());
    let container_name = container.and_then(|value| value_name(context.function, value));
    let kind = container
        .map(|value| infer_value_kind(context, value))
        .unwrap_or(ContainerKind::Unknown);
    let size_name = container_name.clone().unwrap_or_else(|| "M".into());
    if kind.is_hash_membership() {
        if let Some(entry) = context.catalog.lookup("set.__contains__") {
            return Some(catalog_site(inst, block, entry, entry.summary.clone()));
        }
    }
    if kind.is_linear_membership() {
        let entry = context.catalog.lookup("list.__contains__")?;
        let mut summary = entry.summary.clone();
        summary.cpu = SymbolicCost::Variable(size_name.clone());
        let mut draft = catalog_site(inst, block, entry, summary);
        draft.catalog_target = Some(entry.target.clone());
        let size_cost = SymbolicCost::Variable(size_name.clone());
        let set_once = IntrinsicCost {
            cpu: SymbolicCost::add([SymbolicCost::Constant(1), size_cost.clone()]),
            cumulative_alloc_bytes: SymbolicCost::add([
                SymbolicCost::Constant(CONTAINER_HEADER_BYTES),
                SymbolicCost::mul([SymbolicCost::Constant(ELEMENT_BYTES), size_cost.clone()]),
            ]),
            peak_extra_bytes: SymbolicCost::add([
                SymbolicCost::Constant(CONTAINER_HEADER_BYTES),
                SymbolicCost::mul([SymbolicCost::Constant(ELEMENT_BYTES), size_cost]),
            ]),
            input_bytes: None,
            output_bytes: None,
        };
        pending_candidates.push(PendingCandidate {
            // `kind in ("a", "b")`: the display is written at the test, its
            // size is fixed by the source and a set would save nothing.
            withheld: container.is_some_and(|value| is_display_in_place(context, value)),
            kind: AntiPattern::NestedLinearMembership,
            intrinsic_inst: inst.id,
            intrinsic_span: inst.span.clone(),
            target: entry.target.clone(),
            catalog_target: Some(entry.target.clone()),
            before_intrinsic: IntrinsicCost::new(
                SymbolicCost::Variable(size_name),
                SymbolicCost::Constant(0),
                SymbolicCost::Constant(0),
            ),
            after_per_iter: IntrinsicCost::new(
                SymbolicCost::Constant(1),
                SymbolicCost::Constant(0),
                SymbolicCost::Constant(0),
            ),
            after_once: set_once,
            driven_loop: None,
            requires_loop: true,
            preconditions: membership_preconditions(),
            recommendation: "Build a set once outside the loop and test membership against it for expected O(1) lookups; verify elements are hashable and the container is not mutated.".into(),
        });
        let _ = loop_path;
        return Some(draft);
    }
    // Unknown container type: abstain from an optimality claim and mark the
    // membership cost unresolved rather than guessing set versus list.
    let unknown = SymbolicCost::unknown(
        "membership receiver type is unresolved (set/dict versus list/tuple)",
        None,
    );
    let mut intrinsic = IntrinsicCost::new(
        unknown.clone(),
        SymbolicCost::Constant(0),
        SymbolicCost::Constant(0),
    );
    intrinsic.cumulative_alloc_bytes = SymbolicCost::Constant(0);
    Some(SiteDraft {
        inst: inst.id,
        block,
        opcode: inst.opcode.clone(),
        span: inst.span.clone(),
        intrinsic,
        retained_peak: false,
        opaque_symbol: None,
        catalog_target: None,
        optimality_gap: OptimalityGap::Unknown {
            reason: "membership receiver type is unresolved".into(),
            symbol: None,
        },
    })
}

fn classify_rowwise(
    context: &AnalyzerContext<'_>,
    inst: &Instruction,
    block: BlockId,
    loop_path: &[usize],
    entry: &CatalogEntry,
    pending_candidates: &mut Vec<PendingCandidate>,
) -> Option<SiteDraft> {
    let info = describe_call(context, inst, "");
    let receiver_name = info
        .receiver_name
        .clone()
        .or_else(|| {
            info.receiver
                .and_then(|value| value_name_deep(context, value))
        })
        .unwrap_or_else(|| "M".into());
    let driven_loop = inst
        .results
        .first()
        .and_then(|result| context.driven_loops.get(result).copied());
    let in_loop = !loop_path.is_empty() || driven_loop.is_some();
    let size_cost = SymbolicCost::Variable(receiver_name.clone());
    let per_row = if entry.target == "pandas.DataFrame.apply" {
        50u64
    } else {
        100u64
    };
    let before = IntrinsicCost::new(
        SymbolicCost::mul([SymbolicCost::Constant(per_row), size_cost.clone()]),
        SymbolicCost::Constant(CONTAINER_HEADER_BYTES),
        SymbolicCost::Variable(receiver_name.clone()),
    );
    let after = IntrinsicCost::new(
        size_cost,
        SymbolicCost::Constant(0),
        SymbolicCost::Constant(0),
    );
    if in_loop {
        pending_candidates.push(PendingCandidate {
            withheld: false,
            kind: AntiPattern::RowwiseIterrows,
            intrinsic_inst: inst.id,
            intrinsic_span: inst.span.clone(),
            target: entry.target.clone(),
            catalog_target: Some(entry.target.clone()),
            before_intrinsic: before.clone(),
            after_per_iter: after,
            after_once: IntrinsicCost::new(
                SymbolicCost::Constant(0),
                SymbolicCost::Constant(0),
                SymbolicCost::Constant(0),
            ),
            driven_loop,
            requires_loop: true,
            preconditions: rowwise_preconditions(),
            recommendation: "Replace row-wise iterrows/apply(axis=1) traversal with vectorized column operations; verify the row function is pure and dtypes support vectorization.".into(),
        });
        let mut site = catalog_site(inst, block, entry, entry.summary.clone());
        site.intrinsic = before.clone();
        Some(site)
    } else {
        Some(catalog_site(inst, block, entry, entry.summary.clone()))
    }
}

fn classify_concat(
    context: &AnalyzerContext<'_>,
    inst: &Instruction,
    block: BlockId,
    loop_path: &[usize],
    entry: &CatalogEntry,
    pending_candidates: &mut Vec<PendingCandidate>,
) -> Option<SiteDraft> {
    if loop_path.is_empty() {
        return Some(catalog_site(inst, block, entry, entry.summary.clone()));
    }
    let frame_name = concat_frame_name(context, inst).unwrap_or_else(|| "M".into());
    let frame_cost = SymbolicCost::Variable(frame_name);
    let inner_region = loop_path.last().map(|id| &context.tree.regions[*id]);
    let loop_var = inner_region
        .and_then(|region| region.induction_var.clone())
        .unwrap_or_else(|| "i".into());
    let accumulated = SymbolicCost::mul([frame_cost.clone(), SymbolicCost::Variable(loop_var)]);
    let bound_cost = inner_region
        .map(|region| region.bound.to_cost())
        .unwrap_or_else(|| SymbolicCost::Variable("N".into()));
    let before = IntrinsicCost::new(
        accumulated.clone(),
        accumulated.clone(),
        SymbolicCost::mul([frame_cost.clone(), bound_cost]),
    );
    let after_per_iter = IntrinsicCost::new(
        SymbolicCost::Constant(1),
        SymbolicCost::Constant(ELEMENT_BYTES),
        SymbolicCost::Constant(ELEMENT_BYTES),
    );
    let mut ignored = Vec::new();
    let visits = amplify_cost_with_path(
        context.function,
        &SymbolicCost::Constant(1),
        loop_path,
        &context.tree,
        &context.options.size_bounds,
        &mut ignored,
    );
    let once_cpu = SymbolicCost::add([
        visits.clone(),
        SymbolicCost::mul([frame_cost.clone(), visits.clone()]),
    ]);
    let once_alloc = SymbolicCost::mul([
        SymbolicCost::Constant(ELEMENT_BYTES),
        frame_cost.clone(),
        visits,
    ]);
    pending_candidates.push(PendingCandidate {
            withheld: false,
        kind: AntiPattern::RepeatedDfConcat,
        intrinsic_inst: inst.id,
        intrinsic_span: inst.span.clone(),
        target: entry.target.clone(),
        catalog_target: Some(entry.target.clone()),
        before_intrinsic: before.clone(),
        after_per_iter,
        after_once: IntrinsicCost::new(once_cpu, once_alloc.clone(), once_alloc),
        driven_loop: None,
        requires_loop: true,
        preconditions: concat_preconditions(),
        recommendation: "Collect the per-iteration frames in a list and call pd.concat once after the loop, preserving index order and dtypes; avoid retaining all intermediate copies.".into(),
    });
    let mut site = catalog_site(inst, block, entry, entry.summary.clone());
    site.intrinsic = before;
    Some(site)
}

fn concat_frame_name(context: &AnalyzerContext<'_>, inst: &Instruction) -> Option<String> {
    let args = call_arguments(inst);
    let first = args.first().copied()?;
    if let Some(def) = context.defs.get(&first) {
        if def.opcode == "py.literal.list" {
            let names: Vec<String> = def
                .args
                .iter()
                .filter_map(|value| value_name_deep(context, *value))
                .collect();
            if let Some(name) = names.iter().find(|name| {
                !matches!(
                    name.as_str(),
                    "acc" | "result" | "out" | "frames" | "parts" | "chunks"
                )
            }) {
                return Some(name.clone());
            }
            return names.last().cloned();
        }
    }
    value_name_deep(context, first)
}

fn classify_loop_copy(
    context: &AnalyzerContext<'_>,
    inst: &Instruction,
    block: BlockId,
    loop_path: &[usize],
    entry: &CatalogEntry,
    pending_candidates: &mut Vec<PendingCandidate>,
) -> Option<SiteDraft> {
    if loop_path.is_empty() {
        return Some(catalog_site(inst, block, entry, entry.summary.clone()));
    }
    let info = describe_call(context, inst, "");
    let receiver_name = info
        .receiver_name
        .clone()
        .or_else(|| {
            info.receiver
                .and_then(|value| value_name_deep(context, value))
        })
        .unwrap_or_else(|| "M".into());
    let size_cost = SymbolicCost::Variable(receiver_name);
    let copy_cost = SymbolicCost::mul([SymbolicCost::Constant(ELEMENT_BYTES), size_cost.clone()]);
    let before_intrinsic =
        IntrinsicCost::new(copy_cost.clone(), copy_cost.clone(), copy_cost.clone());
    pending_candidates.push(PendingCandidate {
            withheld: false,
        kind: AntiPattern::AvoidableLoopCopy,
        intrinsic_inst: inst.id,
        intrinsic_span: inst.span.clone(),
        target: entry.target.clone(),
        catalog_target: Some(entry.target.clone()),
        before_intrinsic: before_intrinsic.clone(),
        after_per_iter: IntrinsicCost::new(
            SymbolicCost::Constant(1),
            SymbolicCost::Constant(0),
            SymbolicCost::Constant(0),
        ),
        after_once: IntrinsicCost::new(
            SymbolicCost::Constant(0),
            SymbolicCost::Constant(0),
            SymbolicCost::Constant(0),
        ),
        driven_loop: None,
        requires_loop: true,
        preconditions: copy_preconditions(),
        recommendation: "Reuse the original frame/view when independent mutation is not required instead of copying on every iteration.".into(),
    });
    let mut site = catalog_site(inst, block, entry, entry.summary.clone());
    site.intrinsic = before_intrinsic;
    Some(site)
}

fn classify_materialization(
    context: &AnalyzerContext<'_>,
    inst: &Instruction,
    block: BlockId,
    loop_path: &[usize],
    slice: &str,
    pending_candidates: &mut Vec<PendingCandidate>,
) -> Option<SiteDraft> {
    let args = call_arguments(inst);
    let source_value = args.first().copied();
    let source_name = source_value.and_then(|value| value_name(context.function, value));
    let target = if inst.opcode == "py.call" {
        call_symbol(context.function, inst).unwrap_or_else(|| "builtins.list".into())
    } else {
        "builtins.list".into()
    };
    let entry = context
        .catalog
        .lookup(&target)
        .or_else(|| context.catalog.lookup("builtins.list"))?;
    if args.is_empty() {
        let size = SymbolicCost::Constant(CONTAINER_HEADER_BYTES);
        let mut intrinsic =
            IntrinsicCost::new(SymbolicCost::Constant(1), size.clone(), size.clone());
        intrinsic.output_bytes = Some(size);
        return Some(SiteDraft {
            inst: inst.id,
            block,
            opcode: inst.opcode.clone(),
            span: inst.span.clone(),
            intrinsic,
            retained_peak: false,
            opaque_symbol: None,
            catalog_target: Some(entry.target.clone()),
            optimality_gap: entry.optimality_gap.clone(),
        });
    }
    // A list retains each product tuple, so the iterator must emit a
    // separate tuple of K slots for every one of the M results. M is the
    // product of the pool lengths raised to repeat (2^K for bitstrings).
    let product = target == "builtins.list"
        && source_value
            .and_then(|id| context.defs.get(&id))
            .is_some_and(|producer| {
                producer.opcode == "py.call_opaque"
                    && describe_call(context, producer, "").label == "itertools.product"
            });
    let count = SymbolicCost::Variable(if product {
        "product_count".into()
    } else {
        source_name.unwrap_or_else(|| "M".into())
    });
    let (m, headers) = if product {
        let slots = SymbolicCost::add([
            SymbolicCost::Constant(1),
            SymbolicCost::Variable("product_arity".into()),
        ]);
        (
            SymbolicCost::mul([count.clone(), slots]),
            SymbolicCost::mul([count, SymbolicCost::Constant(CONTAINER_HEADER_BYTES)]),
        )
    } else {
        (count, SymbolicCost::Constant(0))
    };
    let allocated = SymbolicCost::add([
        SymbolicCost::Constant(CONTAINER_HEADER_BYTES),
        headers,
        SymbolicCost::mul([SymbolicCost::Constant(ELEMENT_BYTES), m.clone()]),
    ]);
    let intrinsic = IntrinsicCost {
        cpu: SymbolicCost::add([SymbolicCost::Constant(1), m.clone()]),
        cumulative_alloc_bytes: allocated.clone(),
        peak_extra_bytes: allocated.clone(),
        input_bytes: Some(SymbolicCost::mul([
            SymbolicCost::Constant(ELEMENT_BYTES),
            m.clone(),
        ])),
        output_bytes: Some(allocated.clone()),
    };
    let mut draft = SiteDraft {
        inst: inst.id,
        block,
        opcode: inst.opcode.clone(),
        span: inst.span.clone(),
        intrinsic,
        retained_peak: false,
        opaque_symbol: None,
        catalog_target: Some(entry.target.clone()),
        optimality_gap: entry.optimality_gap.clone(),
    };
    let _ = slice;
    // `list(row.split(","))` or `tuple(f(x) for x in row)` builds a value the
    // iteration needs: nothing is copied twice. Only a container that is the
    // same on every iteration can be materialized once outside the loop.
    // A container carried from one iteration to the next and copied again
    // (`acc = list(acc) + [x]`) is the quadratic case: it stays reported.
    let fresh_each_iteration =
        source_value.is_some_and(|value| produced_in_loop(context, value, loop_path, false));
    if !loop_path.is_empty() {
        pending_candidates.push(PendingCandidate {
            withheld: fresh_each_iteration,
            kind: AntiPattern::AvoidableLoopCopy,
            intrinsic_inst: inst.id,
            intrinsic_span: inst.span.clone(),
            target: entry.target.clone(),
            catalog_target: Some(entry.target.clone()),
            before_intrinsic: IntrinsicCost::new(
                SymbolicCost::add([SymbolicCost::Constant(1), m.clone()]),
                add(allocated.clone()),
                add(allocated),
            ),
            after_per_iter: IntrinsicCost::new(
                SymbolicCost::Constant(1),
                SymbolicCost::Constant(0),
                SymbolicCost::Constant(0),
            ),
            after_once: IntrinsicCost::new(
                SymbolicCost::Constant(0),
                SymbolicCost::Constant(0),
                SymbolicCost::Constant(0),
            ),
            driven_loop: None,
            requires_loop: true,
            preconditions: copy_preconditions(),
            recommendation: "Avoid materializing list/tuple/set copies on each iteration; reuse the container or iterate a view if mutation isolation is not required.".into(),
        });
    }
    draft.optimality_gap = entry.optimality_gap.clone();
    Some(draft)
}

fn add(cost: SymbolicCost) -> SymbolicCost {
    cost
}

fn classify_slice_copy(
    context: &AnalyzerContext<'_>,
    inst: &Instruction,
    block: BlockId,
    loop_path: &[usize],
    slice: &str,
    pending_candidates: &mut Vec<PendingCandidate>,
) -> Option<SiteDraft> {
    let entry = context.catalog.lookup("list.__getitem__")?;
    if loop_path.is_empty() {
        return Some(catalog_site(inst, block, entry, entry.summary.clone()));
    }
    let receiver = inst.args.first().copied();
    let name = receiver
        .and_then(|value| value_name_deep(context, value))
        .unwrap_or_else(|| "M".into());
    let size = SymbolicCost::Variable(name);
    let copy = SymbolicCost::add([
        SymbolicCost::Constant(CONTAINER_HEADER_BYTES),
        SymbolicCost::mul([SymbolicCost::Constant(ELEMENT_BYTES), size.clone()]),
    ]);
    let before_intrinsic = IntrinsicCost::new(
        SymbolicCost::add([SymbolicCost::Constant(1), size]),
        copy.clone(),
        copy.clone(),
    );
    // Keep `site.intrinsic` unchanged for ABI v2 stability; only suppress the
    // `AvoidableLoopCopy` hotspot on loop-variant values (e.g. `for token in
    // query.split(): span = token[len('x:'):]; span[:-1]`) and constant-width
    // slices (e.g. `text[:8]`, `s[-4:]`).
    // Nor is `text[position:start]` a repeated copy when a bound moves with
    // the iteration: each pass cuts a different piece.
    let moving_bound = inst
        .args
        .get(1)
        .and_then(|value| context.defs.get(value))
        .filter(|def| def.opcode == "py.slice")
        .is_some_and(|def| {
            def.args
                .iter()
                .any(|&bound| produced_in_loop(context, bound, loop_path, true))
        });
    let suppress_hotspot = is_constant_small_slice(slice)
        || receiver.is_some_and(|value| is_loop_variant_receiver(context, value, loop_path));
    if !suppress_hotspot {
        pending_candidates.push(PendingCandidate {
            withheld: moving_bound,
            kind: AntiPattern::AvoidableLoopCopy,
            intrinsic_inst: inst.id,
            intrinsic_span: inst.span.clone(),
            target: "list.__getitem__".into(),
            catalog_target: Some("list.__getitem__".into()),
            before_intrinsic: before_intrinsic.clone(),
            after_per_iter: IntrinsicCost::new(
                SymbolicCost::Constant(1),
                SymbolicCost::Constant(0),
                SymbolicCost::Constant(0),
            ),
            after_once: IntrinsicCost::new(
                SymbolicCost::Constant(0),
                SymbolicCost::Constant(0),
                SymbolicCost::Constant(0),
            ),
            driven_loop: None,
            requires_loop: true,
            preconditions: copy_preconditions(),
            recommendation: "Avoid slicing a full copy on each iteration; reuse the source or use a read-only view when equivalence holds.".into(),
        });
    }
    let mut site = catalog_site(inst, block, entry, entry.summary.clone());
    site.intrinsic = before_intrinsic;
    Some(site)
}

/// A tuple or list display written where it is used, as in `x in (1, 2)`.
/// A display bound to a name goes through a binding and is not matched: a
/// named list can grow.
fn is_display_in_place(context: &AnalyzerContext<'_>, value: ValueId) -> bool {
    context
        .defs
        .get(&value)
        .is_some_and(|def| matches!(def.opcode.as_str(), "py.literal.tuple" | "py.literal.list"))
}

/// True when `value` is made anew by the innermost enclosing loop: it comes
/// from the iteration variable or from a call, a subscript or an attribute
/// read in the loop body. With `carried`, a value rebound in the body and
/// read on the next iteration counts too. False for literals, for names bound
/// before the loop and never rebound in it, and for operators over those.
/// `d.keys()`, `d.values()` and `d.items()` follow `d`.
fn produced_in_loop(
    context: &AnalyzerContext<'_>,
    value: ValueId,
    loop_path: &[usize],
    carried: bool,
) -> bool {
    let Some(region) = loop_path
        .iter()
        .filter_map(|&index| context.tree.regions.get(index))
        .min_by_key(|region| region.blocks.len())
    else {
        return false;
    };
    let in_loop = |inst: &Instruction| {
        context
            .block_of
            .get(&inst.id)
            .is_some_and(|block| region.blocks.contains(block))
    };
    let mut work = vec![value];
    let mut visited = BTreeSet::new();
    while let Some(current) = work.pop() {
        if !visited.insert(current) || visited.len() > 256 {
            continue;
        }
        let Some(def) = context.defs.get(&current).copied() else {
            continue;
        };
        if !in_loop(def) {
            continue;
        }
        match def.opcode.as_str() {
            // A phi at the loop header joins the value from before the loop
            // with the one the previous iteration left.
            "phi" if !carried && context.block_of.get(&def.id) == Some(&region.header) => {}
            "phi" => work.extend(def.phi_inputs.iter().map(|input| input.value)),
            "py.bind_local" | "py.load_local_checked" | "py.unpack" => {
                work.extend(def.args.first().copied());
            }
            "py.slice" | "py.literal.tuple" | "py.literal.list" => {
                work.extend(def.args.iter().copied());
            }
            "py.literal" | "py.none" | "py.name" | "py.load_builtin" => {}
            // The last operand of an operator is the memory state.
            opcode if opcode.starts_with("py.operator.") => {
                work.extend(def.args.iter().rev().skip(1).copied());
            }
            "py.call" | "py.call_opaque" => {
                let info = describe_call(context, def, "");
                let view = matches!(info.method.as_deref(), Some("keys" | "values" | "items"))
                    && call_arguments(def).is_empty();
                match (view, info.receiver) {
                    (true, Some(receiver)) => work.push(receiver),
                    _ => return true,
                }
            }
            _ => return true,
        }
    }
    false
}

fn is_constant_small_slice(slice: &str) -> bool {
    let bytes = slice.as_bytes();
    let Some(end) = bytes.iter().rposition(|&b| b == b']') else {
        return false;
    };
    let mut depth = 0usize;
    let mut start = None;
    for i in (0..=end).rev() {
        match bytes[i] {
            b']' => depth += 1,
            b'[' => {
                depth -= 1;
                if depth == 0 {
                    start = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(start) = start else {
        return false;
    };
    let inner = slice[start + 1..end].trim();
    if !inner.contains(':') {
        return false;
    }
    // Split on top-level colons only.
    let mut parts = Vec::new();
    let mut cur_start = 0usize;
    let mut nest = 0usize;
    for (i, ch) in inner.char_indices() {
        match ch {
            '(' | '[' | '{' => nest += 1,
            ')' | ']' | '}' => nest = nest.saturating_sub(1),
            ':' if nest == 0 => {
                parts.push(inner[cur_start..i].trim());
                cur_start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(inner[cur_start..].trim());
    if parts.len() < 2 || parts.len() > 3 {
        return false;
    }
    let step_unit = parts
        .get(2)
        .is_none_or(|s| s.is_empty() || matches!(*s, "1" | "-1"));
    if !step_unit {
        return false;
    }
    let parse_small = |s: &str| -> Option<i64> {
        let v = s.parse::<i64>().ok()?;
        (v.abs() <= 64).then_some(v)
    };
    let left = parts[0];
    let right = parts[1];
    match (left.is_empty(), right.is_empty()) {
        // `s[:k]` with `0 <= k <= 64` (note `s[:-1]` is O(len(s)), not bounded).
        (true, false) => parse_small(right).is_some_and(|r| r >= 0),
        // `s[-k:]` with `1 <= k <= 64` copies at most k elements.
        (false, true) => parse_small(left).is_some_and(|l| l < 0),
        // `s[a:b]` where both bounds are small non-negative or small negative constants.
        (false, false) => match (parse_small(left), parse_small(right)) {
            (Some(a), Some(b)) => (a >= 0 && b >= 0) || (a < 0 && b <= 0),
            _ => false,
        },
        (true, true) => false,
    }
}

fn is_loop_variant_receiver(
    context: &AnalyzerContext<'_>,
    value: ValueId,
    loop_path: &[usize],
) -> bool {
    let mut loop_blocks = BTreeSet::new();
    let mut induction_vars = BTreeSet::new();
    let innermost_blocks: BTreeSet<BlockId> = loop_path
        .iter()
        .filter_map(|&index| context.tree.regions.get(index))
        .min_by_key(|region| region.blocks.len())
        .map(|region| region.blocks.iter().copied().collect())
        .unwrap_or_default();
    for &idx in loop_path {
        if let Some(region) = context.tree.regions.get(idx) {
            loop_blocks.extend(region.blocks.iter().copied());
            if let Some(var) = &region.induction_var {
                induction_vars.insert(var.as_str());
            }
        }
    }
    let param_ids: BTreeSet<ValueId> = context.function.params.iter().copied().collect();
    let params: BTreeSet<String> = context
        .function
        .params
        .iter()
        .filter_map(|&p| value_name(context.function, p))
        .collect();
    if let Some(name) = value_name_deep(context, value) {
        if induction_vars.contains(name.as_str()) {
            return true;
        }
        if !params.contains(name.as_str()) {
            for block in &context.function.blocks {
                if !loop_blocks.contains(&block.id) {
                    continue;
                }
                for inst in &block.insts {
                    if inst.opcode == "py.iter.next"
                        && inst
                            .results
                            .iter()
                            .any(|&r| value_name(context.function, r).as_deref() == Some(&name))
                    {
                        return true;
                    }
                }
            }
        }
    }
    // Check SSA definition chain: if the value (or an ancestor up to 6 hops)
    // is defined inside an enclosing loop body (e.g. loop induction var or
    // derived `span = token[len('x:'):]`), it is loop-local, not a repeated
    // copy of an invariant outer container.
    let mut work = vec![(value, 0usize)];
    let mut visited = BTreeSet::new();
    while let Some((current, depth)) = work.pop() {
        if depth > 6 || !visited.insert(current) {
            continue;
        }
        if param_ids.contains(&current) {
            continue;
        }
        let Some(def) = context.defs.get(&current).copied() else {
            continue;
        };
        if let Some(name) = value_name(context.function, current) {
            if params.contains(name.as_str()) {
                continue;
            }
            if induction_vars.contains(name.as_str()) {
                return true;
            }
        }
        if context
            .block_of
            .get(&def.id)
            .is_some_and(|blk| loop_blocks.contains(blk))
            && matches!(
                def.opcode.as_str(),
                "py.for.next"
                    | "py.iter.next"
                    | "py.subscript"
                    | "py.call"
                    | "py.call_opaque"
                    | "py.bind"
                    | "py.load_local"
                    | "py.getattr_opaque"
            )
        {
            if def.opcode == "py.load_local" {
                if let Some(name) = value_name(context.function, current) {
                    if !params.contains(name.as_str()) && induction_vars.contains(name.as_str()) {
                        return true;
                    }
                }
            } else {
                // Ensure a plain loop-body copy `items = items[:]` isn't misread
                // as loop-variant if it simply loads an outer parameter.
                let from_param_only = def.opcode == "py.bind"
                    && def.args.first().is_some_and(|&arg| {
                        value_name(context.function, arg)
                            .is_some_and(|n| params.contains(n.as_str()))
                    });
                if !from_param_only {
                    return true;
                }
            }
        }
        // A list filled or written out inside the innermost loop is a new one
        // at each pass. Made in an outer loop, it is the same list at every
        // pass of the inner one, and its slice there is a repeated copy.
        if matches!(def.opcode.as_str(), "py.comprehension" | "py.literal.list")
            && context
                .block_of
                .get(&def.id)
                .is_some_and(|blk| innermost_blocks.contains(blk))
        {
            return true;
        }
        for &arg in def.args.iter().take(1) {
            work.push((arg, depth + 1));
        }
        for phi in &def.phi_inputs {
            work.push((phi.value, depth + 1));
        }
    }
    false
}

fn classify_inplace(
    context: &AnalyzerContext<'_>,
    inst: &Instruction,
    block: BlockId,
    loop_path: &[usize],
    slice: &str,
    pending_candidates: &mut Vec<PendingCandidate>,
) -> Option<SiteDraft> {
    let is_add = inst.opcode.contains("+=") || slice.contains("+=");
    let left = inst.args.first().copied();
    let left_name = left.and_then(|value| value_name(context.function, value));
    let kind = left_name
        .as_deref()
        .map(|name| context.hints.get(name))
        .unwrap_or(ContainerKind::Unknown);
    let string_like = is_add
        && !left.is_some_and(|value| starts_as_bytearray(context, value))
        && (matches!(kind, ContainerKind::Str | ContainerKind::Bytes)
            || is_string_concat_accumulation(context, inst, slice));
    if string_like && !loop_path.is_empty() {
        return classify_string_concat(context, inst, block, loop_path, pending_candidates);
    }
    if let Some(entry) = context.catalog.lookup("str.__iadd__") {
        if string_like {
            return Some(catalog_site(inst, block, entry, entry.summary.clone()));
        }
    }
    Some(primitive_site(
        inst,
        block,
        SymbolicCost::Constant(1),
        OptimalityGap::no_proven_gain("in-place numeric/container operation"),
    ))
}

/// True when the variable a `+=` extends was created as a `bytearray`: it
/// grows in place, in amortized constant time per byte, unlike `str` and
/// `bytes` which are copied whole at each concatenation.
fn starts_as_bytearray(context: &AnalyzerContext<'_>, value: ValueId) -> bool {
    let mut work = vec![value];
    let mut visited = BTreeSet::new();
    while let Some(current) = work.pop() {
        if !visited.insert(current) || visited.len() > 64 {
            continue;
        }
        let Some(def) = context.defs.get(&current).copied() else {
            continue;
        };
        match def.opcode.as_str() {
            "phi" => work.extend(def.phi_inputs.iter().map(|input| input.value)),
            "py.bind_local" | "py.load_local_checked" => work.extend(def.args.first().copied()),
            opcode if opcode.starts_with("py.inplace.") => work.extend(def.args.first().copied()),
            "py.call" | "py.call_opaque" => {
                let callee = def
                    .args
                    .first()
                    .and_then(|&callee| value_name(context.function, callee));
                if callee.as_deref() == Some("bytearray")
                    || call_symbol(context.function, def).as_deref() == Some("builtins.bytearray")
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// True when the string a concatenation extends was started inside the same
/// iteration (`line = f"{row}"` then `line += " ok"`): it never grows from one
/// pass to the next, so the loop does not make it quadratic.
///
/// A string that accumulates is built from what this same concatenation left
/// at the previous pass. The walk goes back from the left operand, through
/// the phis of the loop, and keeps the alert when it comes back to this
/// instruction. While it follows the variable itself (bindings, branches,
/// earlier `+=`), a value read from memory (an attribute, an item, a global)
/// also keeps the alert, since memory carries a string around the loop
/// without a phi. Past the expression that made the string, it only looks
/// for the way back (`out = out.strip() + part`).
fn restarts_each_iteration(
    context: &AnalyzerContext<'_>,
    inst: &Instruction,
    loop_path: &[usize],
) -> bool {
    let Some(region) = loop_path
        .iter()
        .filter_map(|&index| context.tree.regions.get(index))
        .min_by_key(|region| region.blocks.len())
    else {
        return false;
    };
    let Some(&left) = inst.args.first() else {
        return false;
    };
    // `true` while the value is the variable itself, `false` for a part of
    // the expression that made it.
    let mut work = vec![(left, true)];
    let mut visited = BTreeSet::new();
    while let Some((current, variable)) = work.pop() {
        if !visited.insert((current, variable)) {
            continue;
        }
        if visited.len() > 256 {
            return false;
        }
        // A value from before the loop is the same at every pass.
        let Some(def) = context.defs.get(&current).copied() else {
            continue;
        };
        let Some(block) = context.block_of.get(&def.id) else {
            return false;
        };
        if !region.blocks.contains(block) {
            continue;
        }
        if def.id == inst.id {
            return false;
        }
        // The last operand of an operator, a string or a call is the memory state.
        let parts = def.args.iter().rev().skip(1).rev().copied();
        match def.opcode.as_str() {
            "phi" => work.extend(def.phi_inputs.iter().map(|input| (input.value, variable))),
            "py.bind_local" | "py.load_local_checked" => {
                work.extend(def.args.first().map(|&value| (value, variable)));
            }
            opcode if opcode.starts_with("py.inplace.") => {
                work.extend(
                    parts
                        .enumerate()
                        .map(|(at, value)| (value, variable && at == 0)),
                );
            }
            opcode if opcode.starts_with("py.operator.") => {
                work.extend(parts.map(|value| (value, false)));
            }
            "py.string" | "py.interpolation" => work.extend(parts.map(|value| (value, false))),
            "py.call" | "py.call_opaque" => {
                work.extend(
                    describe_call(context, def, "")
                        .receiver
                        .map(|value| (value, false)),
                );
                work.extend(call_arguments(def).iter().map(|&value| (value, false)));
            }
            "py.literal" | "py.none" => {}
            _ if variable => return false,
            _ => {}
        }
    }
    true
}

fn classify_string_concat(
    context: &AnalyzerContext<'_>,
    inst: &Instruction,
    block: BlockId,
    loop_path: &[usize],
    pending_candidates: &mut Vec<PendingCandidate>,
) -> Option<SiteDraft> {
    let entry = context.catalog.lookup("str.__iadd__")?;
    if loop_path.is_empty() || restarts_each_iteration(context, inst, loop_path) {
        return Some(catalog_site(inst, block, entry, entry.summary.clone()));
    }
    let innermost = loop_path.last().map(|id| &context.tree.regions[*id]);
    let loop_var = innermost
        .and_then(|region| region.induction_var.clone())
        .unwrap_or_else(|| "i".into());
    let bound_cost = innermost
        .map(|region| region.bound.to_cost())
        .unwrap_or_else(|| SymbolicCost::Variable("L".into()));
    let per_visit = SymbolicCost::Variable(loop_var);
    let before = IntrinsicCost::new(per_visit.clone(), per_visit, bound_cost.clone());
    let after_per_iter = IntrinsicCost::new(
        SymbolicCost::Constant(1),
        SymbolicCost::Constant(ELEMENT_BYTES),
        SymbolicCost::Constant(0),
    );
    let mut ignored = Vec::new();
    let total_visits = amplify_cost_with_path(
        context.function,
        &SymbolicCost::Constant(1),
        loop_path,
        &context.tree,
        &context.options.size_bounds,
        &mut ignored,
    );
    let join_cost = SymbolicCost::add([
        total_visits.clone(),
        SymbolicCost::mul([SymbolicCost::Constant(ELEMENT_BYTES), total_visits.clone()]),
    ]);
    pending_candidates.push(PendingCandidate {
            withheld: false,
        kind: AntiPattern::StringConcatInLoop,
        intrinsic_inst: inst.id,
        intrinsic_span: inst.span.clone(),
        target: entry.target.clone(),
        catalog_target: Some(entry.target.clone()),
        before_intrinsic: before.clone(),
        after_per_iter,
        after_once: IntrinsicCost::new(
            join_cost.clone(),
            join_cost.clone(),
            join_cost,
        ),
        driven_loop: None,
        requires_loop: true,
        preconditions: string_concat_preconditions(),
        recommendation: "Accumulate string pieces in a list and use ''.join(parts) once after the loop; verify accumulation is not observable between iterations.".into(),
    });
    let mut site = catalog_site(inst, block, entry, entry.summary.clone());
    site.intrinsic = before;
    Some(site)
}

fn classify_internal_call(
    context: &AnalyzerContext<'_>,
    inst: &Instruction,
    block: BlockId,
    loop_path: &[usize],
    callee_id: FnId,
    internal_call_drafts: &mut Vec<InternalCallDraft>,
) -> Option<SiteDraft> {
    let callee = context.internal.get(&callee_id);
    let callee_name = context
        .names
        .get(&callee_id)
        .map_or("<function>", String::as_str)
        .to_owned();
    let actuals = call_arguments(inst);
    let mut subst = BTreeMap::new();
    if let Some(callee_summary) = context.internal.get(&callee_id) {
        for (index, param_name) in callee_summary.params.iter().enumerate() {
            let actual = actuals.get(index).copied();
            let cost = actual.map_or_else(
                || SymbolicCost::Variable(format!("arg{index}")),
                |value| actual_size_cost(context, value),
            );
            subst.insert(param_name.clone(), cost);
        }
    }
    let (cpu, cumulative, peak, input, output) = match callee {
        Some(callee_summary) => {
            let summary = &callee_summary.summary;
            let cpu = summary
                .cpu
                .upper
                .clone()
                .unwrap_or(SymbolicCost::Constant(0))
                .substitute(&subst);
            let cumulative = summary
                .cumulative_alloc_bytes
                .upper
                .clone()
                .unwrap_or(SymbolicCost::Constant(0))
                .substitute(&subst);
            let peak = summary
                .peak_extra_bytes
                .upper
                .clone()
                .unwrap_or(SymbolicCost::Constant(0))
                .substitute(&subst);
            let input = summary
                .input_bytes
                .as_ref()
                .and_then(|bound| bound.upper.clone())
                .map(|cost| cost.substitute(&subst));
            let output = summary
                .output_bytes
                .as_ref()
                .and_then(|bound| bound.upper.clone())
                .map(|cost| cost.substitute(&subst));
            (cpu, cumulative, peak, input, output)
        }
        None => (
            SymbolicCost::unknown(format!("callee function {callee_id} has no summary"), None),
            SymbolicCost::unknown(format!("callee function {callee_id} has no summary"), None),
            SymbolicCost::unknown(format!("callee function {callee_id} has no summary"), None),
            None,
            None,
        ),
    };
    let intrinsic = IntrinsicCost {
        cpu,
        cumulative_alloc_bytes: cumulative,
        peak_extra_bytes: peak,
        input_bytes: input,
        output_bytes: output,
    };
    let recursive = callee
        .map(|callee_summary| callee_summary.summary.recursion_cycle)
        .unwrap_or(false);
    let gap = if recursive {
        OptimalityGap::Unknown {
            reason: format!("call to recursive function {callee_name}"),
            symbol: None,
        }
    } else {
        OptimalityGap::no_proven_gain("call site delegates to substituted callee summary")
    };
    internal_call_drafts.push(InternalCallDraft {
        inst: inst.id,
        span: inst.span.clone(),
        callee: callee_id,
        callee_loop_path: loop_path.to_vec(),
        subst,
    });
    Some(SiteDraft {
        inst: inst.id,
        block,
        opcode: inst.opcode.clone(),
        span: inst.span.clone(),
        intrinsic,
        retained_peak: false,
        opaque_symbol: None,
        catalog_target: None,
        optimality_gap: gap,
    })
}

fn value_name_deep(context: &AnalyzerContext<'_>, value: ValueId) -> Option<String> {
    let mut current = value;
    for _ in 0..16 {
        if let Some(name) = value_name(context.function, current) {
            return Some(name);
        }
        let Some(def) = context.defs.get(&current).copied() else {
            break;
        };
        if let Some(first) = def.args.first().copied() {
            current = first;
        } else if let Some(first) = def.phi_inputs.first() {
            current = first.value;
        } else {
            break;
        }
    }
    None
}

fn actual_size_cost(context: &AnalyzerContext<'_>, value: ValueId) -> SymbolicCost {
    if let Some(constant) = crate::loops::value_int_literal(context.function, value) {
        return SymbolicCost::Constant(constant.max(0) as u64);
    }
    if let Some(def) = context.defs.get(&value) {
        if def.opcode == "py.call" {
            if let Some(symbol) = call_symbol(context.function, def) {
                if symbol == "builtins.len" {
                    if let Some(arg) = call_arguments(def).first().copied() {
                        if let Some(name) = value_name(context.function, arg) {
                            return SymbolicCost::Variable(name);
                        }
                    }
                }
            }
        }
        if matches!(def.opcode.as_str(), "py.literal.list" | "py.literal.tuple") {
            return SymbolicCost::Constant(def.args.len() as u64);
        }
    }
    value_name_deep(context, value)
        .map(SymbolicCost::Variable)
        .unwrap_or_else(|| SymbolicCost::Variable(format!("arg{value}")))
}

fn describe_call(context: &AnalyzerContext<'_>, inst: &Instruction, slice: &str) -> CallInfo {
    let mut info = CallInfo {
        receiver_kind: ContainerKind::Unknown,
        label: inst.opcode.clone(),
        ..CallInfo::default()
    };
    if let Some(site) = context
        .function
        .calls
        .iter()
        .find(|site| site.inst == inst.id)
    {
        match &site.targets {
            Knowledge::Exact(targets)
            | Knowledge::Approx(targets)
            | Knowledge::Conditional(targets, _) => {
                if targets.len() == 1 {
                    let target = &targets[0];
                    info.internal = target.function;
                    info.target_symbol = Some(target.symbol.clone());
                    info.label = target.symbol.clone();
                } else if targets.len() > 1 {
                    info.unknown_reason = Some("ambiguous polymorphic call targets".into());
                    info.label = "polymorphic call".into();
                    if let Knowledge::Unknown(origin) = &site.targets {
                        info.unknown_symbol = Some(origin.id.clone());
                    }
                }
            }
            Knowledge::Unknown(origin) => {
                info.unknown_symbol = Some(origin.id.clone());
                info.unknown_reason = Some(origin.reason.clone());
                info.label = format!("opaque: {}", origin.reason);
                if let Some(key) = origin
                    .reason
                    .strip_prefix("external callable ")
                    .and_then(|rest| rest.strip_suffix(" has no snapshot resolution"))
                {
                    info.label = key.to_owned();
                    if let Some((module, method)) = key.rsplit_once('.') {
                        info.module = Some(module.to_owned());
                        info.method = Some(method.to_owned());
                    } else {
                        info.method = Some(key.to_owned());
                    }
                }
            }
        }
    }
    let callee = inst.args.first().copied();
    if let Some(callee) = callee {
        if let Some(callee_inst) = context.defs.get(&callee).copied() {
            if callee_inst.opcode == "py.getattr_opaque" {
                if let Some(name_value) = callee_inst.args.get(1).copied() {
                    if let Some(method) = value_name(context.function, name_value) {
                        if info.method.is_none() {
                            info.method = Some(method.clone());
                        }
                        info.receiver = callee_inst.args.first().copied();
                        info.receiver_name = info
                            .receiver
                            .and_then(|receiver| value_name_deep(context, receiver));
                        if let Some(receiver_name) = &info.receiver_name {
                            if let Some(module) = context.aliases.get(receiver_name) {
                                let base = module.split('.').next().unwrap_or(module);
                                info.module = Some(normalize_module(base));
                            } else if let Some(module) = module_from_label(receiver_name) {
                                info.module = Some(module);
                            }
                        }
                        if info.receiver_kind == ContainerKind::Unknown {
                            if let Some(receiver) = info.receiver {
                                info.receiver_kind = infer_value_kind(context, receiver);
                            }
                        }
                    }
                }
            } else if matches!(
                callee_inst.opcode.as_str(),
                "py.load_builtin" | "py.load_global" | "py.load_global_or_builtin"
            ) {
                if let Some(name) = value_name(context.function, callee) {
                    info.method = Some(name.clone());
                    if info.target_symbol.is_none() && info.module.is_none() {
                        info.label = context.aliases.get(&name).cloned().unwrap_or(name);
                    }
                }
            }
        } else if let Some(name) = value_name(context.function, callee) {
            info.method = Some(name.clone());
            info.label = name;
        }
    }
    if info.module.is_none() && !slice.is_empty() {
        info.module = module_from_label(slice);
        if info.module.is_none() {
            for (alias, module) in context.aliases {
                if slice.starts_with(&format!("{alias}.")) {
                    info.module =
                        Some(normalize_module(module.split('.').next().unwrap_or(module)));
                    break;
                }
            }
        }
    }
    if info.receiver_kind == ContainerKind::Unknown {
        if let Some(receiver) = info.receiver {
            info.receiver_kind = infer_value_kind(context, receiver);
        } else if let Some(receiver_name) = &info.receiver_name {
            info.receiver_kind = context.hints.get(receiver_name);
        }
    }
    if let Some(module) = &info.module {
        if let Some(method) = &info.method {
            if info.target_symbol.is_none() {
                info.label = format!("{module}.{method}");
            }
            if info.receiver_kind == ContainerKind::Unknown {
                info.receiver_kind = match module.as_str() {
                    "pandas" => ContainerKind::DataFrame,
                    "polars" => ContainerKind::LazyFrame,
                    _ => ContainerKind::Unknown,
                };
            }
        }
    }
    if let Some(method) = &info.method {
        if info.receiver.is_none()
            && (info.label == inst.opcode || info.label.starts_with("opaque:"))
        {
            info.label = method.clone();
        }
    }
    info
}

fn infer_value_kind(context: &AnalyzerContext<'_>, value: ValueId) -> ContainerKind {
    infer_value_kind_at(context, value, 0)
}

fn infer_value_kind_at(
    context: &AnalyzerContext<'_>,
    value: ValueId,
    depth: usize,
) -> ContainerKind {
    if depth >= 12 {
        return ContainerKind::Unknown;
    }
    if let Some(name) = value_name(context.function, value) {
        let kind = context.hints.get(&name);
        if kind != ContainerKind::Unknown {
            return kind;
        }
    }
    if let Some(def) = context.defs.get(&value).copied() {
        match def.opcode.as_str() {
            "py.literal" => {
                if let Knowledge::Exact(types) = &context.function.values[value as usize].types {
                    if types.atoms.len() == 1 {
                        return kind_from_type_name(&types.atoms[0]);
                    }
                }
            }
            "py.literal.list" => return ContainerKind::List,
            "py.literal.tuple" => return ContainerKind::Tuple,
            "py.literal.set" => return ContainerKind::Set,
            "py.literal.dict" => return ContainerKind::Dict,
            "py.call" => {
                if let Some(symbol) = call_symbol(context.function, def) {
                    return match symbol.as_str() {
                        "builtins.list" => ContainerKind::List,
                        "builtins.tuple" => ContainerKind::Tuple,
                        "builtins.set" => ContainerKind::Set,
                        "builtins.dict" => ContainerKind::Dict,
                        "builtins.sorted" => ContainerKind::List,
                        "builtins.str" => ContainerKind::Str,
                        _ => ContainerKind::Unknown,
                    };
                }
            }
            "py.bind_local" | "py.load_local_checked" => {
                if let Some(&source) = def.args.first() {
                    return infer_value_kind_at(context, source, depth + 1);
                }
            }
            "py.unpack" => {
                // In a fixed literal unpack the result position identifies the
                // actual constructor. Starred targets do not have this property.
                let Some(tuple) = def.args.first().and_then(|id| context.defs.get(id)) else {
                    return ContainerKind::Unknown;
                };
                if matches!(
                    tuple.opcode.as_str(),
                    "py.literal.tuple" | "py.literal.list"
                ) && tuple.args.len() + 1 == def.results.len() // final result is the memory token
                    && context
                        .source
                        .and_then(|s| source_slice(s, &def.span))
                        .is_some_and(|s| !s.contains('*'))
                {
                    if let Some((_, &item)) = def
                        .results
                        .iter()
                        .zip(&tuple.args)
                        .find(|(v, _)| **v == value)
                    {
                        return infer_value_kind_at(context, item, depth + 1);
                    }
                }
            }
            "phi" => {
                if let Some(first) = def.phi_inputs.first() {
                    return infer_value_kind_at(context, first.value, depth + 1);
                }
            }
            _ => {}
        }
    }
    ContainerKind::Unknown
}

fn opaque_symbol_for_inst(context: &AnalyzerContext<'_>, inst: &Instruction) -> Option<SymbolId> {
    if let Some(site) = context
        .function
        .calls
        .iter()
        .find(|site| site.inst == inst.id)
    {
        if let Knowledge::Unknown(origin) = &site.targets {
            return Some(origin.id.clone());
        }
    }
    context
        .function
        .unknowns
        .iter()
        .find(|origin| {
            origin.inst == Some(inst.id)
                && matches!(
                    origin.kind,
                    OriginKind::DynamicCall
                        | OriginKind::Eval
                        | OriginKind::DynamicAttribute
                        | OriginKind::ExternalModule
                        | OriginKind::PartialParse
                )
        })
        .map(|origin| origin.id.clone())
}

fn numpy_matmul_site(
    context: &AnalyzerContext<'_>,
    inst: &Instruction,
    block: BlockId,
) -> SiteDraft {
    let entry = context
        .catalog
        .lookup("numpy.matmul")
        .expect("catalog contains numpy.matmul");
    let args = call_arguments(inst);
    let shape = |index: usize| {
        args.get(index)
            .and_then(|value| value_name(context.function, *value))
            .and_then(|name| context.options.shapes.get(&name).cloned())
    };
    let (left, right) = (shape(0), shape(1));
    let (m, k, n) = match (&left, &right) {
        (Some(left), Some(right)) => (
            SymbolicCost::Variable(left.rows.clone()),
            SymbolicCost::Variable(left.cols.clone()),
            SymbolicCost::Variable(right.cols.clone()),
        ),
        _ => (
            SymbolicCost::Variable("M".into()),
            SymbolicCost::Variable("K".into()),
            SymbolicCost::Variable("N".into()),
        ),
    };
    let mut summary = entry.summary.clone();
    summary.cpu = SymbolicCost::mul([SymbolicCost::Constant(2), m.clone(), k, n.clone()]);
    let output = SymbolicCost::mul([SymbolicCost::Constant(ELEMENT_BYTES), m.clone(), n]);
    summary.cumulative_alloc_bytes = output.clone();
    summary.peak_extra_bytes = output.clone();
    summary.output_bytes = Some(output);
    let mut site = catalog_site(inst, block, entry, summary);
    // Matmul is explicitly optimal in its class: never emit an anti-pattern
    // hotspot and never mark it as an avoidable defect.
    site.optimality_gap = entry.optimality_gap.clone();
    site
}

fn membership_preconditions() -> Vec<Precondition> {
    vec![
        Precondition::new(
            PreconditionKind::ResolvedTarget,
            "membership operator target and container type are resolved",
        ),
        Precondition::new(
            PreconditionKind::Types,
            "container is a list or tuple and elements are hashable",
        ),
        Precondition::new(
            PreconditionKind::HashableEquality,
            "element hash/equality semantics match set membership",
        ),
        Precondition::new(
            PreconditionKind::StableContainer,
            "container contents are stable across loop iterations",
        ),
        Precondition::new(
            PreconditionKind::NoSharedMutation,
            "no shared mutation or observable insertion order depends on the container",
        ),
    ]
}

fn regex_preconditions() -> Vec<Precondition> {
    vec![
        Precondition::new(
            PreconditionKind::ResolvedTarget,
            "call resolves to re.compile with constant flags",
        ),
        Precondition::new(
            PreconditionKind::LoopInvariance,
            "pattern and flags are invariant across loop iterations",
        ),
        Precondition::new(
            PreconditionKind::Purity,
            "compilation has no observable side effects (no user hooks)",
        ),
    ]
}

fn string_concat_preconditions() -> Vec<Precondition> {
    vec![
        Precondition::new(
            PreconditionKind::Types,
            "accumulator and appended operands are str or bytes",
        ),
        Precondition::new(
            PreconditionKind::NoSharedMutation,
            "accumulator is local and intermediate strings are not observed",
        ),
        Precondition::new(
            PreconditionKind::PreserveOrder,
            "parts are joined in the exact same observable order",
        ),
    ]
}

fn concat_preconditions() -> Vec<Precondition> {
    vec![
        Precondition::new(
            PreconditionKind::Types,
            "all inputs are pandas DataFrames/Series",
        ),
        Precondition::new(
            PreconditionKind::IndexOrderDtype,
            "final index, column order and dtypes are identical after a single concat",
        ),
        Precondition::new(
            PreconditionKind::NoSharedMutation,
            "no per-iteration concatenated frame is observed or mutated",
        ),
        Precondition::new(
            PreconditionKind::MutabilityAliasing,
            "list retention of chunks has acceptable peak memory",
        ),
    ]
}

fn collect_preconditions() -> Vec<Precondition> {
    vec![
        Precondition::new(
            PreconditionKind::ResolvedTarget,
            "collect target and lazy plan are resolved",
        ),
        Precondition::new(
            PreconditionKind::LazyEagerPlan,
            "plan is invariant across iterations and can be collected once",
        ),
        Precondition::new(
            PreconditionKind::Purity,
            "plan execution has no per-iteration side effects or source changes",
        ),
        Precondition::new(
            PreconditionKind::ShapeDims,
            "result cardinality/size is known or parametric",
        ),
    ]
}

fn rowwise_preconditions() -> Vec<Precondition> {
    vec![
        Precondition::new(
            PreconditionKind::Types,
            "receiver is a pandas DataFrame with known or parametric row count",
        ),
        Precondition::new(
            PreconditionKind::Purity,
            "row-wise function is pure and independent of row order",
        ),
        Precondition::new(
            PreconditionKind::NoSharedMutation,
            "row body does not mutate shared state or rely on per-row side effects",
        ),
        Precondition::new(
            PreconditionKind::DenseVectorized,
            "dtypes support an equivalent vectorized kernel",
        ),
    ]
}

fn copy_preconditions() -> Vec<Precondition> {
    vec![
        Precondition::new(
            PreconditionKind::Types,
            "source object and slice/copy shape are resolved",
        ),
        Precondition::new(
            PreconditionKind::NoSharedMutation,
            "copies are not mutated independently and shared mutation is absent",
        ),
        Precondition::new(
            PreconditionKind::NoObservableAlias,
            "copy identity and lifetime are not observable",
        ),
        Precondition::new(
            PreconditionKind::MutabilityAliasing,
            "reusing a view preserves aliasing preconditions",
        ),
    ]
}
