use crate::contract::Scope;
use crate::policy::Policy;
use crate::snapshot::{regular_cache_path, Frozen, Manifest, INDEX, WORKTREE};
use crate::{digest, Deadline, Error, Result};
use rusqlite::{params, Connection, OptionalExtension};
use sci_ir::{FactCounts, ModuleIr, OriginKind, ResolutionMetrics};
use sci_store::{ArtifactContext, DepEdge, DepKind, SnapshotInput, Store, UnitNode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Interval(pub u64, pub u64);

impl Interval {
    pub fn intersects(&self, other: &Self) -> bool {
        self.0 < other.1 && other.0 < self.1
    }
    pub fn contains(&self, other: &Self) -> bool {
        self.0 <= other.0 && other.1 <= self.1
    }
    pub fn span(&self) -> sci_ir::Span {
        sci_ir::Span {
            file: 0,
            start: self.0,
            end: self.1,
        }
    }
}

impl From<&sci_ir::Span> for Interval {
    fn from(span: &sci_ir::Span) -> Self {
        Self(span.start, span.end)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct Function {
    pub id: String,
    pub local: u32,
    pub name: String,
    pub span: Interval,
    pub tokens: Vec<Interval>,
    pub fingerprints: Option<[String; 4]>,
    pub shape: String,
    pub resolution: Resolution,
    #[serde(default)]
    pub costs: Option<[BoundSummary; 2]>,
    /// Executable size and external vocabulary used to filter noisy
    /// duplicate reports and to rank reimplementations.
    #[serde(default)]
    pub profile: sci_blast::Profile,
    /// Language-agnostic structural signature (Projection 1).
    #[serde(default)]
    pub signature: Option<crate::polyglot::Signature>,
    /// CST logic lines and branches. Python stores conservative upper
    /// bounds here and uses the reference counter before certification.
    #[serde(default)]
    pub logic: Option<[usize; 2]>,
    /// Declared at file scope (no class, impl or enclosing function).
    #[serde(default)]
    pub top_level: bool,
    /// Direct and loop-scoped I/O facts used for repo-wide N+1 detection.
    #[serde(default)]
    pub io: IoSummary,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct ImportBinding {
    pub module: String,
    pub symbol: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum IoKind {
    Db,
    Http,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct IoSite {
    pub span: Interval,
    pub kind: IoKind,
    pub in_loop: bool,
    pub loop_depth: u8,
    pub demonstrated: bool,
    pub invariant: bool,
    pub unpaginated: bool,
    pub label: String,
    #[serde(default)]
    pub sql_finding: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct LoopCall {
    pub callee: String,
    pub span: Interval,
    pub loop_depth: u8,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct IoSummary {
    #[serde(default)]
    pub direct: Vec<IoSite>,
    #[serde(default)]
    pub loop_calls: Vec<LoopCall>,
    #[serde(default)]
    pub calls: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct BoundSummary {
    pub(crate) label: String,
    constant: Option<u64>,
    rank: Option<u32>,
    variables: Vec<String>,
}

impl BoundSummary {
    fn new(bound: &sci_cost::CostBound) -> Self {
        use sci_cost::ComplexityClass::*;
        let rank = if bound.status == sci_cost::CostStatus::Bounded {
            match bound.complexity() {
                Constant => Some(0),
                Logarithmic => Some(1),
                Linear => Some(2),
                Linearithmic => Some(3),
                Quadratic => Some(4),
                Polynomial(order) => Some(order.saturating_mul(2)),
                _ => None,
            }
        } else {
            None
        };
        Self {
            label: bound.class_label(),
            constant: bound
                .upper
                .as_ref()
                .and_then(sci_cost::SymbolicCost::constant_value),
            rank,
            variables: bound.variables.clone(),
        }
    }

    pub fn regressed_from(&self, before: &Self) -> bool {
        match (before.rank, self.rank) {
            (Some(0), Some(0)) => before
                .constant
                .zip(self.constant)
                .is_some_and(|(a, b)| b > a),
            (Some(a), Some(b)) => b > a && (a == 0 || before.variables == self.variables),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub(crate) struct Counts {
    exact: u64,
    approx: u64,
    conditional: u64,
    unknown: u64,
    eligible: u64,
}

pub(crate) type Resolution = BTreeMap<String, Counts>;

pub(crate) fn resolution(metrics: ResolutionMetrics) -> Resolution {
    [
        ("dispatch", metrics.dispatch),
        ("types", metrics.types),
        ("ranges", metrics.ranges),
        ("aliases", metrics.aliases),
        ("effects", metrics.effects),
        ("exceptions", metrics.exceptions),
        ("syntax", metrics.syntax),
    ]
    .into_iter()
    .map(
        |(
            key,
            FactCounts {
                exact,
                approx,
                conditional,
                unknown,
                applicable,
                ..
            },
        )| {
            (
                key.into(),
                Counts {
                    exact,
                    approx,
                    conditional,
                    unknown,
                    eligible: applicable,
                },
            )
        },
    )
    .collect()
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct FileRecord {
    pub source: Option<String>,
    pub length: u64,
    pub parsed: bool,
    pub functions: Vec<Function>,
    pub imports: BTreeSet<String>,
    pub resolution: Resolution,
    pub hotspots: Vec<CostFinding>,
    /// Reason a frontend excluded the file (minified, bundled, vendored or
    /// generated source); its bodies are never indexed.
    #[serde(default)]
    pub excluded: Option<String>,
    /// Names declared at module scope (imports, definitions, assignments).
    #[serde(default)]
    pub declared: BTreeSet<String>,
    /// A glob import leaves the module-scope name set open.
    #[serde(default)]
    pub glob_import: bool,
    /// Exact local-name -> `(module, symbol)` import bindings.
    #[serde(default)]
    pub import_bindings: BTreeMap<String, ImportBinding>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct CostFinding {
    pub rule: String,
    pub name: String,
    pub span: Interval,
    pub before: String,
    pub after: String,
    pub assumptions: Vec<String>,
    #[serde(default)]
    pub demonstrated: bool,
    #[serde(default)]
    pub severity: f64,
    #[serde(default)]
    pub chain: Vec<String>,
    #[serde(default)]
    pub recommendation: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
}

impl FileRecord {
    pub fn analyze(path: &str, bytes: &[u8], deadline: &Deadline) -> Result<Self> {
        Self::inspect(path, bytes, true, deadline)
    }

    fn inspect(path: &str, bytes: &[u8], details: bool, deadline: &Deadline) -> Result<Self> {
        deadline.check()?;
        let mut output = Self {
            source: None,
            length: bytes.len() as u64,
            parsed: false,
            functions: Vec::new(),
            imports: BTreeSet::new(),
            resolution: Resolution::new(),
            hotspots: Vec::new(),
            excluded: None,
            declared: BTreeSet::new(),
            glob_import: false,
            import_bindings: BTreeMap::new(),
        };
        let Ok(source) = std::str::from_utf8(bytes) else {
            return Ok(output);
        };
        if crate::polyglot::language_of(path).is_none() {
            return Ok(output);
        }
        if !path.ends_with(".py") {
            return Self::inspect_polyglot(output, path, source, details, deadline);
        }
        output.source = Some(source.into());
        let parsed = sci_frontend_py::PythonFrontend::new().parse(path, source);
        output.parsed = !parsed.tree().root_node().has_error();
        let module = parsed.lower();
        // Validates the module once; every function below reuses it.
        let Ok(normalizer) = sci_norm::ModuleNormalizer::new(&module, source) else {
            output.parsed = false;
            return Ok(output);
        };
        output.resolution = resolution(ResolutionMetrics::for_module(&module));
        if details {
            (output.declared, output.glob_import) =
                crate::polyglot::declarations(parsed.tree(), source, sci_ir::Language::Python);
            output.import_bindings = crate::polyglot::extract_import_bindings(
                parsed.tree(),
                source,
                sci_ir::Language::Python,
            );
        }
        let mut shapes = if details {
            crate::polyglot_shape::shapes(parsed.tree(), source)
        } else {
            BTreeMap::new()
        };
        let mut cursor = parsed.tree().walk();
        // Count possible Python branch sites once. The reference counter
        // still checks every candidate at or above the policy floor.
        let mut branch_sites = Vec::new();
        let mut names = BTreeMap::new();
        // start byte -> (method with a receiver, declared at module scope)
        let mut placement = BTreeMap::new();
        loop {
            let node = cursor.node();
            match node.kind() {
                "if_statement"
                | "elif_clause"
                | "for_statement"
                | "for_in_clause"
                | "while_statement"
                | "try_statement"
                | "except_clause"
                | "except_group_clause"
                | "match_statement"
                | "case_clause"
                | "conditional_expression"
                | "if_clause"
                | "boolean_operator"
                | "lambda" => branch_sites.push(node.start_byte() as u64),
                "function_definition" => {
                    let mut owner = node.parent();
                    while let Some(p) =
                        owner.filter(|p| matches!(p.kind(), "decorated_definition" | "block"))
                    {
                        owner = p.parent();
                    }
                    let owner = owner.map(|p| p.kind());
                    let receiver = owner == Some("class_definition")
                        && node
                            .child_by_field_name("parameters")
                            .and_then(|p| p.named_child(0))
                            .is_some_and(|p| matches!(&source[p.byte_range()], "self" | "cls"));
                    placement.insert(
                        node.start_byte() as u64,
                        (receiver, owner == Some("module")),
                    );
                    let mut pieces = Vec::new();
                    let mut ancestor = Some(node);
                    while let Some(parent) = ancestor {
                        if matches!(parent.kind(), "function_definition" | "class_definition") {
                            if let Some(name) = parent.child_by_field_name("name") {
                                pieces.push(&source[name.byte_range()]);
                            }
                        }
                        ancestor = parent.parent();
                    }
                    pieces.reverse();
                    names.insert(node.start_byte() as u64, pieces.join("."));
                }
                "import_statement" | "import_from_statement" => {
                    let mut child_cursor = node.walk();
                    for child in node.named_children(&mut child_cursor) {
                        let name = match child.kind() {
                            "aliased_import" => child.child_by_field_name("name"),
                            "dotted_name" | "relative_import" => Some(child),
                            _ => None,
                        };
                        if let Some(name) = name {
                            output.imports.insert(source[name.byte_range()].into());
                        }
                        if node.kind() == "import_from_statement" {
                            break;
                        }
                    }
                }
                _ => {}
            }
            if cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    break;
                }
            }
            if cursor.node() == parsed.tree().root_node() {
                break;
            }
        }
        let mut occurrences = BTreeMap::<String, usize>::new();
        for function in &module.functions {
            deadline.check()?;
            let Some(name) = names.get(&function.span.start) else {
                continue;
            };
            if function.id == 0 {
                continue;
            }
            let count = occurrences.entry(name.clone()).or_default();
            let id = format!("{path}::{name}#{count}");
            *count += 1;
            let reliable = !function
                .unknowns
                .iter()
                .any(|unknown| unknown.kind == OriginKind::PartialParse);
            let instructions = || function.blocks.iter().flat_map(|block| &block.insts);
            let tokens = instructions()
                .filter(|op| details && op.span.start < op.span.end)
                .map(|op| Interval::from(&op.span))
                .collect::<Vec<_>>();
            let shape = if details {
                digest(
                    &function
                        .blocks
                        .iter()
                        .map(|block| {
                            block
                                .insts
                                .iter()
                                .map(|inst| inst.opcode.as_str())
                                .collect::<Vec<_>>()
                        })
                        .collect::<Vec<_>>(),
                )
            } else {
                String::new()
            };
            let fingerprints = (details && reliable)
                .then(|| normalizer.fingerprints(function.id).ok())
                .flatten()
                .map(|norm| {
                    [
                        norm.lexical_pre_alpha,
                        norm.alpha,
                        norm.structural,
                        norm.normalized,
                    ]
                });
            let (receiver, top_level) = placement
                .get(&function.span.start)
                .copied()
                .unwrap_or((false, false));
            output.functions.push(Function {
                id,
                local: function.id,
                name: name.clone(),
                span: (&function.span).into(),
                tokens,
                fingerprints,
                shape,
                resolution: resolution(ResolutionMetrics::for_function(function)),
                costs: None,
                profile: if details {
                    sci_blast::Profile::of_function(function)
                } else {
                    sci_blast::Profile::default()
                },
                signature: details.then(|| crate::polyglot::Signature {
                    syntax: shapes.remove(&(function.span.start as usize)),
                    ..crate::polyglot::Signature::of(function, receiver)
                }),
                logic: Some([
                    usize::MAX,
                    branch_sites.partition_point(|&b| b < function.span.end)
                        - branch_sites.partition_point(|&b| b < function.span.start),
                ]),
                top_level,
                io: IoSummary::default(),
            });
        }
        if !details {
            return Ok(output);
        }
        deadline.check()?;
        let fn_spans: Vec<(u32, Interval, String)> = output
            .functions
            .iter()
            .map(|f| (f.local, f.span.clone(), f.name.clone()))
            .collect();
        let mut io_map = crate::cost_v3::extract_io_summaries(
            path,
            source,
            sci_ir::Language::Python,
            parsed.tree(),
            &fn_spans,
            &output.imports,
        );
        for function in &mut output.functions {
            if let Some(io) = io_map.remove(&function.local) {
                function.io = io;
            }
        }
        let cost = sci_cost::analyze_module_with_source(&module, source);
        for function in &mut output.functions {
            function.costs = cost.function(function.local).map(|report| {
                [
                    BoundSummary::new(&report.cpu),
                    BoundSummary::new(&report.peak_extra_bytes),
                ]
            });
        }
        for hotspot in cost.hotspots {
            let name = cost
                .functions
                .iter()
                .find(|f| f.function == hotspot.function)
                .and_then(|f| f.name.clone())
                .unwrap_or_default();
            output.hotspots.push(CostFinding {
                rule: hotspot.rule_id,
                name,
                span: (&hotspot.intrinsic_span).into(),
                before: hotspot.before_class,
                after: hotspot.after_class,
                assumptions: hotspot
                    .preconditions
                    .iter()
                    .map(|p| p.detail.clone())
                    .collect(),
                demonstrated: false,
                severity: 0.5,
                chain: Vec::new(),
                recommendation: (!hotspot.recommendation.is_empty())
                    .then_some(hotspot.recommendation),
                label: None,
            });
        }
        Ok(output)
    }

    /// A diff may append an independent top-level Python function. Check
    /// the complete module and its IR IDs, but normalize and cost just the
    /// addition. Never persist this gate-only overlay or use it for coverage.
    fn with_python_append(&self, path: &str, bytes: &[u8], deadline: &Deadline) -> Option<Self> {
        if !path.ends_with(".py") || !self.parsed || self.glob_import {
            return None;
        }
        let old = self.source.as_deref()?;
        let source = std::str::from_utf8(bytes).ok()?;
        let suffix = source.strip_prefix(old)?;
        if !old.ends_with('\n') || !suffix.trim_start_matches(['\n', '\r']).starts_with("def ") {
            return None;
        }
        let mut addition = Self::analyze(path, suffix.as_bytes(), deadline).ok()?;
        if !addition.parsed || addition.functions.len() != 1 || !addition.imports.is_empty() {
            return None;
        }
        let mut f = addition.functions.pop()?;
        if !f.top_level
            || old.contains(&f.name)
            || !suffix.get(f.span.1 as usize..)?.trim().is_empty()
        {
            return None;
        }
        let tokens = crate::polyglot::canonical_tokens(suffix, sci_ir::Language::Python)?;
        if crate::polyglot::referenced_names(&tokens)
            .iter()
            .any(|name| self.declared.contains(*name) || crate::polyglot::module_sensitive(name))
        {
            return None;
        }
        let parsed = sci_frontend_py::PythonFrontend::new().parse(path, source);
        let root = parsed.tree().root_node();
        let last = root.named_child(root.named_child_count().checked_sub(1)?)?;
        let offset = old.len() as u64;
        if root.has_error()
            || last.kind() != "function_definition"
            || last.start_byte() as u64 != offset + f.span.0
            || last.end_byte() as u64 != offset + f.span.1
        {
            return None;
        }
        // Require simple parameters without executable annotations or
        // defaults. All pre-existing definitions retain their local IDs.
        let params = last.child_by_field_name("parameters")?;
        if params
            .named_children(&mut params.walk())
            .any(|p| p.kind() != "identifier")
        {
            return None;
        }
        let module = parsed.lower();
        module.validate().ok()?;
        if self.functions.iter().any(|g| {
            module
                .functions
                .get(g.local as usize)
                .is_none_or(|ir| ir.id != g.local || ir.span != g.span.span())
        }) {
            return None;
        }
        let rebase = |s: &mut Interval| {
            s.0 += offset;
            s.1 += offset;
        };
        rebase(&mut f.span);
        f.tokens.iter_mut().for_each(rebase);
        for site in &mut f.io.direct {
            rebase(&mut site.span);
        }
        for call in &mut f.io.loop_calls {
            rebase(&mut call.span);
        }
        f.local = module
            .functions
            .iter()
            .find(|ir| ir.id != 0 && ir.span == f.span.span())?
            .id;
        let mut out = self.clone();
        out.source = Some(source.to_owned());
        out.length = bytes.len() as u64;
        out.declared.insert(f.name.clone());
        out.functions.push(f);
        for mut h in addition.hotspots {
            rebase(&mut h.span);
            out.hotspots.push(h);
        }
        Some(out)
    }

    /// Rebase an indexed record after inserting a standalone comment. A
    /// textual marker alone is insufficient (e.g. inside a multiline string).
    /// Both trees must have the same syntax, with every non-comment node
    /// covering exactly its previous range translated by the insertion.
    fn with_comment(&self, path: &str, bytes: &[u8]) -> Option<Self> {
        let old = self.source.as_deref()?;
        let source = std::str::from_utf8(bytes).ok()?;
        let extra = source.len().checked_sub(old.len())?;
        if !self.parsed || extra == 0 {
            return None;
        }
        let common = source
            .bytes()
            .zip(old.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let start = bytes[..common]
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |i| i + 1);
        let line = source.get(start..start + extra)?;
        if !line.ends_with('\n')
            || line.lines().count() != 1
            || source[start + extra..] != old[start..]
        {
            return None;
        }
        let dialect = sci_ir::Dialect::from_path(path)?;
        let marker = if dialect == sci_ir::Dialect::Py {
            "#"
        } else {
            "//"
        };
        if !line.trim_start().starts_with(marker) {
            return None;
        }
        let parse = |text: &str| -> Option<sci_frontend_ts::Tree> {
            use sci_ir::Dialect::*;
            Some(match dialect {
                Py => sci_frontend_py::PythonFrontend::new()
                    .parse(path, text)
                    .tree()
                    .clone(),
                Go => sci_frontend_go::GoFrontend::new()
                    .parse(path, text)
                    .tree()
                    .clone(),
                Rs => sci_frontend_rs::RustFrontend::new()
                    .parse(path, text)
                    .tree()
                    .clone(),
                _ => {
                    if sci_frontend_ts::classify_exclusion(path, text).is_some() {
                        return None;
                    }
                    sci_frontend_ts::TypeScriptFrontend::new()
                        .parse(sci_ir::Input {
                            path,
                            source: text,
                            dialect,
                        })?
                        .tree()
                        .clone()
                }
            })
        };
        let before = parse(old)?;
        let after = parse(source)?;
        if after.root_node().has_error() {
            return None;
        }
        let shift = |i: usize| i + usize::from(i >= start) * extra;
        let mut pending = vec![(before.root_node(), after.root_node())];
        let mut inserted = false;
        while let Some((a, b)) = pending.pop() {
            if a.kind_id() != b.kind_id() {
                return None;
            }
            if a.child_count() == 0
                && (shift(a.start_byte()) != b.start_byte()
                    || a.end_byte() + usize::from(a.end_byte() > start) * extra != b.end_byte())
            {
                return None;
            }
            let mut j = 0;
            for child in b.children(&mut b.walk()) {
                if matches!(child.kind(), "comment" | "line_comment")
                    && child.start_byte() >= start
                    && child.end_byte() <= start + extra
                {
                    inserted = true;
                    continue;
                }
                pending.push((a.child(j)?, child));
                j += 1;
            }
            if j != a.child_count() {
                return None;
            }
        }
        if !inserted {
            return None;
        }
        let rebase = |s: &mut Interval| {
            s.0 = shift(s.0 as usize) as u64;
            if s.1 > start as u64 {
                s.1 += extra as u64;
            }
        };
        let mut out = self.clone();
        out.length = bytes.len() as u64;
        out.source = Some(source.to_owned());
        for f in &mut out.functions {
            rebase(&mut f.span);
            f.tokens.iter_mut().for_each(rebase);
            for site in &mut f.io.direct {
                rebase(&mut site.span);
            }
            for call in &mut f.io.loop_calls {
                rebase(&mut call.span);
            }
        }
        for h in &mut out.hotspots {
            rebase(&mut h.span);
        }
        Some(out)
    }

    pub fn lower(&self, path: &str) -> Option<ModuleIr> {
        (*self.lower_shared(path)).clone()
    }

    /// The lowered module as the engine's memo holds it: no copy is made, so
    /// a caller that only reads many modules does not double their memory.
    pub(crate) fn lower_shared(&self, path: &str) -> std::sync::Arc<Option<ModuleIr>> {
        let Some(source) = self.source.as_deref() else {
            return std::sync::Arc::new(None);
        };
        // Lowering is a pure function of (path, source): a long-lived engine
        // reuses the modules of unchanged files across head and base
        // searches and across successive diffs.
        let key = (
            path.to_owned(),
            sci_store::content_digest(source.as_bytes()),
        );
        if let Some(module) = lowered_memo_get(&key) {
            return module;
        }
        let module = if path.ends_with(".py") {
            let module = sci_frontend_py::lower_python(path, source);
            module.validate().ok().map(|()| module)
        } else {
            crate::polyglot::lower(path, source).module
        };
        let shared = std::sync::Arc::new(module);
        lowered_memo_put(key, source.len(), &shared);
        shared
    }

    /// Index a TypeScript/JavaScript, Go or Rust file from its IR v2 module.
    /// Excluded files (minified, bundled, vendored, generated) keep only
    /// their exclusion reason; `.d.ts` declarations index no body.
    fn inspect_polyglot(
        mut output: Self,
        path: &str,
        source: &str,
        details: bool,
        deadline: &Deadline,
    ) -> Result<Self> {
        let lowered = crate::polyglot::lower(path, source);
        if let Some(reason) = lowered.excluded {
            output.parsed = true;
            output.excluded = Some(reason);
            return Ok(output);
        }
        output.source = Some(source.into());
        output.parsed = lowered.parsed;
        output.imports = lowered.imports;
        output.import_bindings = lowered.import_bindings;
        output.declared = lowered.declared;
        output.glob_import = lowered.glob_import;
        let Some(module) = lowered.module else {
            output.parsed = false;
            return Ok(output);
        };
        let language = crate::polyglot::language_of(path);
        output.resolution = resolution(ResolutionMetrics::for_module(&module));
        let mut occurrences = BTreeMap::<String, usize>::new();
        let go = path.ends_with(".go");
        let mut io_map = lowered.io;
        for function in &module.functions {
            deadline.check()?;
            if function.id == 0 {
                continue;
            }
            let Some(named) = lowered.functions.get(&function.id) else {
                continue;
            };
            let name = &named.name;
            let count = occurrences.entry(name.clone()).or_default();
            let id = format!("{path}::{name}#{count}");
            *count += 1;
            let tokens = function
                .blocks
                .iter()
                .flat_map(|block| &block.insts)
                .filter(|op| details && op.span.start < op.span.end)
                .map(|op| Interval::from(&op.span))
                .collect::<Vec<_>>();
            let shape = if details {
                digest(
                    &function
                        .blocks
                        .iter()
                        .map(|block| {
                            block
                                .insts
                                .iter()
                                .map(|inst| inst.opcode.as_str())
                                .collect::<Vec<_>>()
                        })
                        .collect::<Vec<_>>(),
                )
            } else {
                String::new()
            };
            // Rust `self` and Go method receivers are not call arguments.
            let receiver = function
                .blocks
                .iter()
                .flat_map(|b| &b.insts)
                .any(|i| i.opcode == "rs.param.self")
                || (go && name.contains('.') && !named.top_level && !name.starts_with('<'));
            let span = Interval::from(&function.span);
            let fingerprints = (details && lowered.parsed)
                .then(|| {
                    language.and_then(|lang| {
                        crate::polyglot::polyglot_fingerprints(
                            source, &span, lang, &shape, function,
                        )
                    })
                })
                .flatten();
            output.functions.push(Function {
                id,
                local: function.id,
                name: name.clone(),
                span,
                tokens,
                fingerprints,
                shape,
                resolution: resolution(ResolutionMetrics::for_function(function)),
                costs: None,
                profile: if details {
                    sci_blast::Profile::of_function(function)
                } else {
                    sci_blast::Profile::default()
                },
                signature: details.then(|| crate::polyglot::Signature {
                    syntax: named.syntax.clone(),
                    ..crate::polyglot::Signature::of(function, receiver)
                }),
                logic: Some([named.logic_lines, named.branches]),
                top_level: named.top_level,
                io: io_map.remove(&function.id).unwrap_or_default(),
            });
        }
        Ok(output)
    }
}

pub(crate) struct Corpus {
    pub id: String,
    pub manifest: Manifest,
    pub files: Arc<BTreeMap<String, Arc<FileRecord>>>,
    pub cached: bool,
    artifacts: BTreeMap<String, String>,
}

impl std::ops::Deref for Corpus {
    type Target = Manifest;
    fn deref(&self) -> &Manifest {
        &self.manifest
    }
}

impl Corpus {
    pub fn scoped<'a>(
        &'a self,
        scope: &'a Scope,
    ) -> impl Iterator<Item = (&'a str, &'a FileRecord)> + 'a {
        self.files
            .iter()
            .filter(|(path, _)| scope.selects(path))
            .map(|(path, file)| (path.as_str(), file.as_ref()))
    }

    pub fn out_of_coverage(&self, scope: &Scope) -> bool {
        self.scoped(scope).any(|(_, file)| !file.parsed)
    }

    pub fn coverage(&self, scope: &Scope) -> Value {
        let mut resolution = Resolution::new();
        let mut unsupported = Vec::new();
        let mut eligible = 0;
        let mut parsed = 0;
        let mut function_count = 0;
        for (path, file) in self.scoped(scope) {
            if matches!(&scope.target,Some(crate::contract::Target::Chunk(chunk)) if chunk.path != path)
                || matches!(&scope.target,Some(crate::contract::Target::Function(reference)) if !file.functions.iter().any(|f|f.id == reference.function_id))
            {
                continue;
            }
            if file.excluded.is_some() {
                continue;
            }
            eligible += 1;
            parsed += usize::from(file.parsed);
            if !file.parsed {
                unsupported.push(crate::location(&self.id, path, &Interval(0, file.length)));
            }
            let functions = file
                .functions
                .iter()
                .filter(|f| matches_scope(scope, path, f));
            function_count += functions.clone().count();
            let counts: Vec<_> = if scope.target.is_some() {
                functions.map(|f| &f.resolution).collect()
            } else {
                vec![&file.resolution]
            };
            for counts in counts {
                for (dimension, counts) in counts {
                    let total = resolution.entry(dimension.clone()).or_default();
                    total.exact += counts.exact;
                    total.approx += counts.approx;
                    total.conditional += counts.conditional;
                    total.unknown += counts.unknown;
                    total.eligible += counts.eligible;
                }
            }
        }
        json!({"eligible_files":eligible,"parsed_files":parsed,"unsupported_files":unsupported,"function_count":function_count,"resolution":resolution})
    }
}

pub(crate) fn matches_scope(scope: &Scope, path: &str, function: &Function) -> bool {
    match &scope.target {
        None => true,
        Some(crate::contract::Target::Chunk(chunk)) => {
            chunk.path == path
                && function
                    .span
                    .intersects(&Interval(chunk.start_byte, chunk.end_byte))
        }
        Some(crate::contract::Target::Function(reference)) => function.id == reference.function_id,
    }
}

pub(crate) struct Cache {
    store: Store,
    meta: Connection,
}

pub(crate) struct Publication {
    pub id: String,
    pub data: Value,
    pub reused: bool,
}

impl Cache {
    pub fn open(dir: &Path) -> Result<Self> {
        for name in [
            "index.sqlite-wal",
            "index.sqlite-shm",
            "metadata.sqlite-wal",
            "metadata.sqlite-shm",
            "metadata.sqlite-journal",
        ] {
            regular_cache_path(dir, name)?;
        }
        let store = Store::open(regular_cache_path(dir, "index.sqlite")?)?;
        let meta = Connection::open(regular_cache_path(dir, "metadata.sqlite")?)?;
        meta.busy_timeout(std::time::Duration::from_millis(100))?;
        meta.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS tags (tag TEXT PRIMARY KEY, snapshot TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS reports (id TEXT PRIMARY KEY, body BLOB NOT NULL);
            CREATE TABLE IF NOT EXISTS coverage (id TEXT PRIMARY KEY, body BLOB NOT NULL);
            CREATE TABLE IF NOT EXISTS repeats (key TEXT PRIMARY KEY, body BLOB NOT NULL);
            CREATE TABLE IF NOT EXISTS latest (format TEXT PRIMARY KEY, snapshot TEXT NOT NULL);
        ",
        )?;
        Ok(Self { store, meta })
    }

    /// Whether a snapshot is published under `tag`, without reading it.
    pub fn has_tag(&self, tag: &str) -> Result<bool> {
        Ok(self
            .meta
            .query_row("SELECT 1 FROM tags WHERE tag=?1", [tag], |_| Ok(()))
            .optional()?
            .is_some())
    }

    pub fn tagged(&self, tag: &str, deadline: &Deadline) -> Result<Option<Corpus>> {
        let id: Option<String> = self
            .meta
            .query_row("SELECT snapshot FROM tags WHERE tag=?1", [tag], |row| {
                row.get(0)
            })
            .optional()?;
        match id {
            Some(id) => self.read(&id, deadline),
            None => Ok(None),
        }
    }

    /// The whole-repository index published last, whatever its revision and
    /// file selection. A file record depends only on the path and the bytes
    /// of its file, so a call whose exact snapshot is not indexed (a new
    /// commit, a policy edited since) reuses from it every file whose hash
    /// did not change, and analyses only the others.
    pub fn latest(&self, deadline: &Deadline) -> Result<Option<Corpus>> {
        let id: Option<String> = self
            .meta
            .query_row(
                "SELECT snapshot FROM latest WHERE format=?1",
                [Self::format()],
                |row| row.get(0),
            )
            .optional()?;
        match id {
            Some(id) => self.read(&id, deadline),
            None => Ok(None),
        }
    }

    /// What a stored file record depends on besides its file: the index
    /// format and the cost catalog. Part of every tag.
    fn format() -> String {
        digest(&(INDEX_FORMAT, sci_cost::COST_CATALOG_VERSION))
    }

    pub fn read(&self, id: &str, deadline: &Deadline) -> Result<Option<Corpus>> {
        deadline.check()?;
        if let Some(corpus) = memo_get(id) {
            // Content-addressed: a snapshot ID names immutable file records.
            if self.store.contains_snapshot(id)? {
                return Ok(Some(corpus));
            }
        }
        let Some(snapshot) = self.store.snapshot(id)? else {
            return Ok(None);
        };
        let mut files = BTreeMap::new();
        for path in snapshot.input.files.keys() {
            deadline.check()?;
            let key = snapshot
                .artifacts
                .get(path)
                .ok_or_else(|| Error::infra("missing file index"))?;
            let bytes = self
                .store
                .artifact(key)?
                .ok_or_else(|| Error::infra("missing index artifact"))?;
            files.insert(path.clone(), Arc::new(serde_json::from_slice(&bytes)?));
        }
        let corpus = Corpus {
            id: snapshot.id,
            manifest: Manifest {
                revision: snapshot.input.revision,
                hashes: snapshot.input.files,
            },
            files: std::sync::Arc::new(files),
            cached: true,
            artifacts: snapshot.artifacts,
        };
        memo_put(&corpus);
        Ok(Some(corpus))
    }

    pub fn tag(frozen: &Frozen, policy: &Policy) -> String {
        if matches!(frozen.revision.as_str(), WORKTREE | INDEX) {
            digest(&(
                INDEX_FORMAT,
                sci_cost::COST_CATALOG_VERSION,
                &policy.selection_digest,
                &frozen.key,
            ))
        } else {
            Self::revision_tag(&frozen.revision, policy)
        }
    }

    pub fn revision_tag(revision: &str, policy: &Policy) -> String {
        digest(&(
            INDEX_FORMAT,
            sci_cost::COST_CATALOG_VERSION,
            &policy.selection_digest,
            revision,
        ))
    }

    pub fn report(&self, id: &str) -> Result<Option<Value>> {
        let data: Option<Vec<u8>> = self
            .meta
            .query_row("SELECT body FROM reports WHERE id=?1", [id], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(data
            .map(|bytes| serde_json::from_slice(&bytes))
            .transpose()?)
    }

    pub fn coverage(&self, id: &str) -> Result<Option<Value>> {
        let body: Option<Vec<u8>> = self
            .meta
            .query_row("SELECT body FROM coverage WHERE id=?1", [id], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(body
            .map(|bytes| serde_json::from_slice(&bytes))
            .transpose()?)
    }

    pub fn repeats(&self, key: &str) -> Result<Option<crate::search::LocalRepeats>> {
        let body: Option<Vec<u8>> = self
            .meta
            .query_row("SELECT body FROM repeats WHERE key=?1", [key], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(body
            .map(|bytes| serde_json::from_slice(&bytes))
            .transpose()?)
    }

    pub fn save_repeats(
        &self,
        key: &str,
        repeats: &crate::search::LocalRepeats,
        deadline: &Deadline,
    ) -> Result<()> {
        deadline.check()?;
        self.meta.execute(
            "INSERT OR IGNORE INTO repeats VALUES (?1,?2)",
            params![key, serde_json::to_vec(repeats)?],
        )?;
        Ok(())
    }

    pub fn save_report(&self, id: &str, data: &Value, deadline: &Deadline) -> Result<()> {
        deadline.check()?;
        self.meta.execute(
            "INSERT OR IGNORE INTO reports VALUES (?1,?2)",
            params![id, serde_json::to_vec(data)?],
        )?;
        Ok(())
    }

    pub fn analyze_with_base(
        &self,
        frozen: &Frozen,
        policy: &Policy,
        base: Option<&Corpus>,
        gate: bool,
        deadline: &Deadline,
    ) -> Result<Corpus> {
        if let Some(indexed) = self.tagged(&Self::tag(frozen, policy), deadline)? {
            if indexed.hashes == frozen.hashes {
                return Ok(indexed);
            }
        }
        Self::inspect_files(frozen, true, base, gate, deadline)
    }

    pub fn analyze_files(frozen: &Frozen, details: bool, deadline: &Deadline) -> Result<Corpus> {
        Self::inspect_files(frozen, details, None, false, deadline)
    }

    fn inspect_files(
        frozen: &Frozen,
        details: bool,
        base: Option<&Corpus>,
        gate: bool,
        deadline: &Deadline,
    ) -> Result<Corpus> {
        let jobs: Vec<_> = frozen.files.iter().collect();
        let files = parallel_map(&jobs, deadline, "analyzed_files", |(path, bytes)| {
            if let Some(file) = base
                .filter(|prior| prior.hashes.get(*path) == frozen.hashes.get(*path))
                .and_then(|prior| prior.files.get(*path))
            {
                return Ok(file.clone());
            }
            if let Some(record) = base
                .filter(|_| gate)
                .and_then(|prior| prior.files.get(*path))
                .and_then(|file| {
                    file.with_comment(path, bytes)
                        .or_else(|| file.with_python_append(path, bytes, deadline))
                })
            {
                return Ok(Arc::new(record));
            }
            FileRecord::inspect(path, bytes, details, deadline).map(Arc::new)
        })?
        .into_iter()
        .zip(&jobs)
        .map(|(file, (path, _))| ((*path).clone(), file))
        .collect();
        Ok(Corpus {
            id: frozen.key.clone(),
            manifest: frozen.manifest.clone(),
            files: std::sync::Arc::new(files),
            cached: false,
            artifacts: BTreeMap::new(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn publish(
        &mut self,
        frozen: &Frozen,
        policy: &Policy,
        previous: Option<&Corpus>,
        donor: Option<&Corpus>,
        changes: &[sci_store::Change],
        scope: &Scope,
        deadline: &Deadline,
    ) -> Result<Publication> {
        let mut input = SnapshotInput {
            revision: frozen.revision.clone(),
            files: frozen.hashes.clone(),
            ..SnapshotInput::default()
        };
        let mut files = BTreeMap::new();
        // `previous` is the snapshot this one updates; `donor` only lends
        // the records of files it holds with the same hash.
        let reused = |path: &String| {
            previous
                .or(donor)
                .filter(|prior| prior.hashes.get(path) == frozen.hashes.get(path))
                .and_then(|prior| prior.files.get(path))
        };
        let jobs: Vec<_> = frozen
            .files
            .iter()
            .filter(|(path, _)| reused(path).is_none())
            .collect();
        let reanalyzed = jobs.len();
        let mut analyzed: BTreeMap<_, _> =
            parallel_map(&jobs, deadline, "analyzed_files", |(path, bytes)| {
                FileRecord::analyze(path, bytes, deadline)
            })?
            .into_iter()
            .zip(&jobs)
            .map(|(record, (path, _))| (*path, record))
            .collect();
        for path in frozen.files.keys() {
            deadline.check()?;
            let record = match analyzed.remove(path) {
                Some(record) => Arc::new(record),
                None => reused(path)
                    .ok_or_else(|| Error::infra("missing reusable file index"))?
                    .clone(),
            };
            input.units.insert(
                path.clone(),
                UnitNode {
                    path: path.clone(),
                    code_digest: frozen.hashes[path].clone(),
                    interface_digest: digest(
                        &record
                            .functions
                            .iter()
                            .map(|f| (&f.id, &f.fingerprints))
                            .collect::<Vec<_>>(),
                    ),
                    summary_digest: digest(&record.hotspots),
                },
            );
            files.insert(path.clone(), record);
            deadline.progress("processed_files", files.len());
        }
        if let Some(target) = scope.target.as_ref() {
            match target {
                crate::contract::Target::Function(reference)
                    if files.values().any(|file| {
                        file.functions
                            .iter()
                            .any(|function| function.id == reference.function_id)
                    }) => {}
                crate::contract::Target::Chunk(chunk)
                    if files
                        .get(&chunk.path)
                        .and_then(|file| file.source.as_ref())
                        .is_some_and(|source| {
                            source
                                .get(chunk.start_byte as usize..chunk.end_byte as usize)
                                .is_some()
                        }) => {}
                _ => return Err(Error::invalid("index scope target is absent or invalid")),
            }
        }

        for (path, record) in &files {
            for name in &record.imports {
                for module in module_paths(path, name) {
                    if files.contains_key(&module) {
                        input.edges.insert(DepEdge {
                            source: path.clone(),
                            target: module,
                            kind: DepKind::Import,
                        });
                    }
                }
            }
        }

        let mut context = ArtifactContext::normalization(
            policy.selection_digest.clone(),
            "py1;typescript,javascript,go,rust=2".into(),
            sci_norm::PROOF_PROFILE.into(),
        );
        context.domain = "sci/index/file/8".into();
        context.params =
            json!({"blast":sci_blast::BLAST_VERSION,"cost":sci_cost::COST_CATALOG_VERSION});
        let mut publish = |input| {
            self.store.update_with_check(
                input,
                &context,
                changes,
                |path, _, _| {
                    deadline.store_check()?;
                    Ok(serde_json::to_vec(files[path].as_ref())?)
                },
                || deadline.store_check(),
            )
        };
        let build = match publish(input.clone()) {
            Err(sci_store::Error::Conflict) => publish(input)?,
            result => result?,
        };
        deadline.check()?;
        let id = build.snapshot.id;
        let indexed_functions: usize = files.values().map(|f| f.functions.len()).sum();
        let skipped_files: Vec<_> = files
            .iter()
            .filter(|(_, f)| !f.parsed && f.excluded.is_none())
            .map(|(path, f)| crate::location(&id, path, &Interval(0, f.length)))
            .collect();
        let changed_paths: BTreeSet<_> = changes
            .iter()
            .flat_map(sci_store::Change::paths)
            .map(str::to_owned)
            .collect();
        let invalidated_paths: BTreeSet<_> = previous
            .into_iter()
            .flat_map(|previous| {
                previous
                    .artifacts
                    .keys()
                    .chain(build.snapshot.artifacts.keys())
                    .filter(|path| {
                        previous.artifacts.get(*path) != build.snapshot.artifacts.get(*path)
                    })
                    .cloned()
            })
            .chain(changed_paths.iter().cloned())
            .collect();
        let reindexed_functions: usize = invalidated_paths
            .iter()
            .filter_map(|path| files.get(path))
            .map(|f| f.functions.len())
            .sum();
        let data = if previous.is_some() {
            json!({"changed_paths":changed_paths,"invalidated_paths":invalidated_paths,"reindexed_functions":reindexed_functions,"complete":true})
        } else {
            // Files a frontend excluded (minified, bundled, generated) are
            // recorded with their reason, never silently dropped.
            let excluded: Vec<_> = files
                .iter()
                .filter_map(|(path, f)| Some(json!({"path":path,"reason":f.excluded.as_deref()?})))
                .collect();
            let indexed_files = files
                .values()
                .filter(|f| f.parsed && f.excluded.is_none())
                .count();
            let mut data = json!({"indexed_functions":indexed_functions,"indexed_files":indexed_files,
                "skipped_files":skipped_files,"complete":true});
            if !excluded.is_empty() {
                data["excluded_files"] = json!(excluded);
            }
            data
        };
        let corpus = Corpus {
            id: id.clone(),
            manifest: frozen.manifest.clone(),
            files: std::sync::Arc::new(files),
            cached: true,
            artifacts: build.snapshot.artifacts,
        };
        memo_put(&corpus);
        let coverage = corpus.coverage(&Scope::default());
        let tx = self.meta.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO coverage VALUES (?1,?2)",
            params![id, serde_json::to_vec(&coverage)?],
        )?;
        if scope.paths.is_none() && scope.target.is_none() {
            tx.execute(
                "INSERT OR REPLACE INTO tags VALUES (?1,?2)",
                params![Self::tag(frozen, policy), id],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO latest VALUES (?1,?2)",
                params![Self::format(), id],
            )?;
        }
        deadline.check()?;
        tx.commit()?;
        Ok(Publication {
            id,
            data,
            reused: reanalyzed != corpus.files.len(),
        })
    }
}

/// Version of the stored file records: part of every tag, so an index written
/// by another format is never read back.
const INDEX_FORMAT: &str = "sci/index/7";

/// In-process memo of published corpora by content-addressed snapshot ID,
/// so warm interactive calls skip re-decoding every file record.
const MEMO_CAPACITY: usize = 4;

/// Lowered modules kept by a long-lived engine, keyed by path and content
/// digest (least recently used first).
const LOWERED_CAPACITY: usize = 512;
/// Source bytes those modules may stand for. A lowered module weighs a few
/// hundred times its source, so the count alone would let a repository of
/// large files hold several gigabytes.
const LOWERED_SOURCE_BYTES: usize = 8 << 20;

/// The budget in source bytes: `SCI_MODULE_CACHE_MB` megabytes when set (a
/// smaller value trades repeated lowering for memory), else the default.
pub(crate) fn lowered_source_bytes() -> usize {
    static BYTES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *BYTES.get_or_init(|| {
        std::env::var("SCI_MODULE_CACHE_MB")
            .ok()
            .and_then(|value| value.trim().parse::<usize>().ok())
            .map_or(LOWERED_SOURCE_BYTES, |megabytes| {
                megabytes.saturating_mul(1 << 20)
            })
    })
}

struct Lowered {
    key: (String, String),
    source_bytes: usize,
    module: std::sync::Arc<Option<ModuleIr>>,
}

fn lowered_memo() -> &'static std::sync::Mutex<Vec<Lowered>> {
    static MEMO: std::sync::OnceLock<std::sync::Mutex<Vec<Lowered>>> = std::sync::OnceLock::new();
    MEMO.get_or_init(Default::default)
}

fn lowered_memo_get(key: &(String, String)) -> Option<std::sync::Arc<Option<ModuleIr>>> {
    let mut memo = lowered_memo().lock().ok()?;
    let index = memo.iter().rposition(|entry| entry.key == *key)?;
    let entry = memo.remove(index);
    let shared = entry.module.clone();
    memo.push(entry);
    Some(shared)
}

fn lowered_memo_put(
    key: (String, String),
    source_bytes: usize,
    module: &std::sync::Arc<Option<ModuleIr>>,
) {
    if let Ok(mut memo) = lowered_memo().lock() {
        memo.retain(|entry| entry.key != key);
        memo.push(Lowered {
            key,
            source_bytes,
            module: module.clone(),
        });
        // The newest module always stays, whatever its size.
        let mut held: usize = memo.iter().map(|entry| entry.source_bytes).sum();
        let budget = lowered_source_bytes();
        while memo.len() > 1 && (memo.len() > LOWERED_CAPACITY || held > budget) {
            held -= memo.remove(0).source_bytes;
        }
    }
}

type Memo = Vec<(
    String,
    Manifest,
    Arc<BTreeMap<String, Arc<FileRecord>>>,
    BTreeMap<String, String>,
)>;

fn memo() -> &'static std::sync::Mutex<Memo> {
    static MEMO: std::sync::OnceLock<std::sync::Mutex<Memo>> = std::sync::OnceLock::new();
    MEMO.get_or_init(Default::default)
}

fn memo_get(id: &str) -> Option<Corpus> {
    let mut memo = memo().lock().ok()?;
    let index = memo.iter().position(|entry| entry.0 == id)?;
    let entry = memo.remove(index);
    let corpus = Corpus {
        id: entry.0.clone(),
        manifest: entry.1.clone(),
        files: entry.2.clone(),
        cached: true,
        artifacts: entry.3.clone(),
    };
    memo.push(entry);
    Some(corpus)
}

fn memo_put(corpus: &Corpus) {
    if let Ok(mut memo) = memo().lock() {
        memo.retain(|entry| entry.0 != corpus.id);
        memo.push((
            corpus.id.clone(),
            corpus.manifest.clone(),
            corpus.files.clone(),
            corpus.artifacts.clone(),
        ));
        while memo.len() > MEMO_CAPACITY {
            memo.remove(0);
        }
    }
}

/// Upper bound on concurrent per-file analysis workers. The analysis is CPU
/// bound; one core stays available for the transport and SQLite writer.
pub(crate) const MAX_ANALYSIS_WORKERS: usize = 3;

pub(crate) fn analysis_workers(jobs: usize) -> usize {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    cores
        .saturating_sub(1)
        .clamp(1, MAX_ANALYSIS_WORKERS)
        .min(jobs.max(1))
}

/// Apply `work` to every job on a bounded pool, largest jobs first, and return
/// the results in job order. The first error (or deadline) stops all workers.
pub(crate) fn parallel_map<T, R, F>(
    jobs: &[T],
    deadline: &Deadline,
    progress: &str,
    work: F,
) -> Result<Vec<R>>
where
    T: Sync + JobSize,
    R: Send,
    F: Fn(&T) -> Result<R> + Sync,
{
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(jobs[index].job_size()));
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let slots: Vec<std::sync::Mutex<Option<Result<R>>>> =
        jobs.iter().map(|_| std::sync::Mutex::new(None)).collect();
    let run = || loop {
        if failed.load(Ordering::Acquire) {
            break;
        }
        let Some(&index) = order.get(next.fetch_add(1, Ordering::AcqRel)) else {
            break;
        };
        let result = deadline.check().and_then(|()| work(&jobs[index]));
        if result.is_err() {
            failed.store(true, Ordering::Release);
        }
        *slots[index].lock().unwrap() = Some(result);
        deadline.progress(progress, done.fetch_add(1, Ordering::AcqRel) + 1);
    };
    let workers = analysis_workers(jobs.len());
    std::thread::scope(|scope| {
        for _ in 1..workers {
            scope.spawn(run);
        }
        run();
    });
    let mut results = Vec::with_capacity(jobs.len());
    for slot in slots {
        match slot.into_inner().unwrap() {
            Some(result) => results.push(result?),
            None => {
                deadline.check()?;
                return Err(Error::infra("file analysis worker stopped"));
            }
        }
    }
    Ok(results)
}

/// Relative cost estimate used to schedule the largest analyses first.
pub(crate) trait JobSize {
    fn job_size(&self) -> usize;
}

impl<P, B: AsRef<[u8]>> JobSize for (P, B) {
    fn job_size(&self) -> usize {
        self.1.as_ref().len()
    }
}

pub(crate) fn module_paths(file: &str, name: &str) -> Vec<String> {
    let relative = name.bytes().take_while(|byte| *byte == b'.').count();
    let dotted = &name[relative..];
    let mut prefix = Path::new(file).parent().unwrap_or_else(|| Path::new(""));
    for _ in 1..relative {
        prefix = prefix.parent().unwrap_or_else(|| Path::new(""));
    }
    let component = dotted.replace('.', "/");
    let path = if relative == 0 {
        component
    } else {
        prefix.join(component).to_string_lossy().into_owned()
    };
    let path = path.trim_end_matches('/');
    let package = if path.is_empty() {
        "__init__.py".into()
    } else {
        format!("{path}/__init__.py")
    };
    vec![format!("{path}.py"), package]
}

// Kept separate from v2 artifact IDs so opting in never invalidates ML inputs.
pub(crate) fn cost_v3_key(
    snapshot: &str,
    path: &str,
    id: u32,
    report: &sci_cost::v3::ReportV3,
) -> String {
    digest(&(
        "sci-core/cost_v3/1",
        snapshot,
        path,
        id,
        &report.version,
        &report.catalog_sha256,
    ))
}

#[cfg(test)]
mod incremental_tests {
    use super::*;
    use std::{
        sync::Mutex,
        time::{Duration, Instant},
    };

    fn deadline() -> Deadline {
        let start = Instant::now();
        Deadline {
            start,
            cancelled: Default::default(),
            today: crate::policy::today(),
            git_child: Mutex::new(None),
            partial: Mutex::new(crate::Partial {
                end: start + Duration::from_secs(10),
                snapshot: None,
                blocks_unknown: false,
                advice: None,
                data: Default::default(),
            }),
        }
    }

    /// A call that runs out of time before it has a snapshot says what would
    /// make the next one succeed; one that had a snapshot, or read nothing,
    /// says nothing.
    #[test]
    fn a_timeout_while_reading_the_repository_says_to_index_it() {
        let advice = |deadline: &Deadline| {
            deadline.timeout_response(crate::Tool::CheckDiff).json["recommendation"].clone()
        };
        let unindexed = deadline();
        unindexed.reading(false);
        unindexed.reading(true);
        assert_eq!(advice(&unindexed), crate::NO_INDEX);
        let outdated = deadline();
        outdated.reading(true);
        assert_eq!(advice(&outdated), crate::OLD_INDEX);
        let ready = deadline();
        ready.reading(true);
        ready.snapshot("snapshot");
        assert!(advice(&ready).is_null());
        assert!(advice(&deadline()).is_null());
    }

    fn inspect(text: &str) -> FileRecord {
        FileRecord::analyze("source.py", text.as_bytes(), &deadline()).unwrap()
    }
    #[test]
    fn append_reuses_only_independent_functions() {
        let old = "def prior(x):\n    return x + 1\n";
        let base = inspect(old);
        let append = |suffix: &str| {
            base.with_python_append(
                "source.py",
                format!("{old}{suffix}").as_bytes(),
                &deadline(),
            )
        };
        let independent = "\ndef double(y):\n    return y * 2\n";
        let full = inspect(&format!("{old}{independent}"));
        let overlay = append(independent).unwrap();
        assert_eq!(overlay.functions, full.functions);
        assert!(append("def other(y): return prior(y)\n").is_none());
        assert!(append("def prior(y): return y\n").is_none());
        assert!(append("def called(y=prior(1)): return y\n").is_none());
    }

    #[test]
    fn comment_reuse_rebases_functions_and_tokens_but_rejects_literal_changes() {
        let old = "def f(x):\n    return x + 1\n\ndef g(y):\n    return y * 2\n";
        let new = old.replace("    return x", "    # note\n    return x");
        let reused = inspect(old)
            .with_comment("source.py", new.as_bytes())
            .unwrap();
        let fresh = inspect(&new);
        for (f, g) in reused.functions.iter().zip(&fresh.functions) {
            assert_eq!(f.span, g.span);
            assert_eq!(f.tokens, g.tokens);
            assert_eq!(f.signature, g.signature);
        }
        let literal = "def f():\n    return \"\"\"a\nb\"\"\"\n";
        let changed = literal.replace("\nb", "\n# inside literal\nb");
        assert!(inspect(literal)
            .with_comment("source.py", changed.as_bytes())
            .is_none());
    }
}
