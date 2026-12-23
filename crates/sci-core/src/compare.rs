use crate::contract::Target;
use crate::index::{Corpus, FileRecord, Interval};
use crate::{digest, location, Deadline, Error, Result};
use sci_ir::{FunctionIr, Knowledge, ModuleIr, Span};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct Resolved<'a> {
    pub path: &'a str,
    pub source: &'a str,
    pub module: ModuleIr,
    pub id: u32,
    pub span: Span,
    requested: Span,
    pub snapshot: &'a str,
}

impl Resolved<'_> {
    pub fn location(&self) -> Value {
        location(self.snapshot, self.path, &(&self.requested).into())
    }

    pub fn function(&self) -> &FunctionIr {
        self.module
            .functions
            .iter()
            .find(|f| f.id == self.id)
            .expect("resolved function")
    }
}

pub(crate) fn resolve<'a>(
    corpus: &'a Corpus,
    target: &Target,
    deadline: &Deadline,
) -> Result<Resolved<'a>> {
    deadline.check()?;
    match target {
        Target::Chunk(chunk) => {
            let (path, file) = corpus.files.get_key_value(&chunk.path).ok_or_else(|| {
                Error::invalid(format!("path is absent from snapshot: {}", chunk.path))
            })?;
            let source = file
                .source
                .as_deref()
                .ok_or_else(|| Error::unsupported("source is outside supported Python coverage"))?;
            let start = usize::try_from(chunk.start_byte).ok();
            let end = usize::try_from(chunk.end_byte).ok();
            let Some(source_fragment) = start
                .zip(end)
                .and_then(|(start, end)| source.get(start..end))
            else {
                return Err(Error::invalid("byte span is outside UTF-8 boundaries"));
            };
            let module = file
                .lower(path)
                .ok_or_else(|| Error::unsupported("source lowering was incomplete"))?;
            let requested = Span {
                file: 0,
                start: chunk.start_byte,
                end: chunk.end_byte,
            };
            let trimmed = source_fragment.trim_ascii();
            let start = chunk.start_byte
                + (source_fragment.len() - source_fragment.trim_ascii_start().len()) as u64;
            let significant = Span {
                file: 0,
                start,
                end: start + trimmed.len() as u64,
            };
            let function = module
                .functions
                .iter()
                .filter(|function| function.span.contains(&significant))
                .min_by_key(|function| {
                    (
                        function.span.end - function.span.start,
                        std::cmp::Reverse(function.id),
                    )
                })
                .ok_or_else(|| Error::unsupported("range is outside the recovered IR"))?;
            let id = function.id;
            let span = if function.span.contains(&requested) {
                requested.clone()
            } else {
                significant
            };
            Ok(Resolved {
                path,
                source,
                module,
                id,
                span,
                requested,
                snapshot: &corpus.id,
            })
        }
        Target::Function(reference) => {
            for (path, file) in corpus.files.iter() {
                if let Some(function) = file
                    .functions
                    .iter()
                    .find(|f| f.id == reference.function_id)
                {
                    let source = file.source.as_deref().ok_or_else(|| {
                        Error::unsupported("source is outside supported Python coverage")
                    })?;
                    let module = file
                        .lower(path)
                        .ok_or_else(|| Error::unsupported("source lowering was incomplete"))?;
                    return Ok(Resolved {
                        path,
                        source,
                        module,
                        id: function.local,
                        span: function.span.span(),
                        requested: function.span.span(),
                        snapshot: &corpus.id,
                    });
                }
            }
            Err(Error::invalid(format!(
                "function ID is absent from snapshot: {}",
                reference.function_id
            )))
        }
    }
}

pub(crate) fn blast(
    left: &Resolved<'_>,
    right: &Resolved<'_>,
) -> Result<sci_blast::ChunkComparison> {
    Ok(sci_blast::compare_chunks(
        left.function(),
        &left.span,
        right.function(),
        &right.span,
    )?)
}

pub(crate) fn proof(
    left: &Resolved<'_>,
    right: &Resolved<'_>,
    deadline: &Deadline,
) -> Result<ProofResult> {
    proof_with_domain(left, right, &[], deadline)
}

pub(crate) fn proof_with_domain(
    left: &Resolved<'_>,
    right: &Resolved<'_>,
    domain: &[String],
    deadline: &Deadline,
) -> Result<ProofResult> {
    if left.span != left.function().span || right.span != right.function().span {
        return Ok(ProofResult::Unknown(vec![
            "A proof requires a complete function boundary.".into(),
        ]));
    }
    deadline.check()?;
    if left.module.language != sci_ir::Language::Python
        || right.module.language != sci_ir::Language::Python
    {
        return polyglot_proof(left, right, domain, deadline);
    }
    let l = sci_norm::normalize(&left.module, left.id, left.source)?;
    deadline.check()?;
    let r = sci_norm::normalize(&right.module, right.id, right.source)?;
    let blocked: BTreeSet<_> = l
        .proof_blockers
        .iter()
        .chain(&r.proof_blockers)
        .map(|blocker| format!("{blocker:?}"))
        .collect();
    if domain.is_empty() {
        for (a, b) in l.certificates.iter().zip(&r.certificates) {
            deadline.check()?;
            if a.signature != b.signature {
                continue;
            }
            if sci_norm::verify_equivalence(
                (&left.module, left.id, left.source, a),
                (&right.module, right.id, right.source, b),
            )? {
                let certificate = |cert: &sci_norm::ProofCertificate| {
                    let witnesses: Vec<_> = cert.witnesses.iter().map(|w| {
                        let spans:Vec<_> = w.spans.iter().map(|s|json!({"file":s.file,"start":s.start,"end":s.end})).collect();
                        json!({"rule_id":w.rule_id,"version":w.version,"spans":spans,"facts":w.substituted_facts,"assumptions":w.assumptions})
                    }).collect();
                    json!({"source_ir_digest":cert.source_ir_digest,"witnesses":witnesses})
                };
                return Ok(ProofResult::Equal(json!({
                    "level":format!("{:?}",a.signature.level),"version":a.signature.version,
                    "profile":a.signature.profile,"canonical":a.signature.canonical,
                    "left":certificate(a),"right":certificate(b),
                })));
            }
        }
    }
    if domain.is_empty() || domain.iter().all(|entry| pure_exact_domain(entry)) {
        let now = std::time::Instant::now();
        let remaining = deadline.end().saturating_duration_since(now);
        if remaining.as_millis() > 0 {
            let remaining_ms = u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX);
            let default = sci_norm::EGraphBudget::default();
            let config = sci_norm::ProfileConfig {
                use_egraph: true,
                enable_n4: true,
                budget: sci_norm::EGraphBudget {
                    budget_ms: default.budget_ms.min(remaining_ms),
                    ..default
                },
            };
            if let Ok(result) = sci_norm::check_egraph_equivalence(
                (&left.module, left.id, left.source),
                (&right.module, right.id, right.source),
                config,
            ) {
                if result.verdict == sci_norm::EGraphVerdict::Proved
                    && result.telemetry.witness_verified
                {
                    // The Keep profile enables N4 under the pure exact integer
                    // domain, so the certificate is conditional on that domain.
                    let profile = sci_norm::EGRAPH_N4_PROFILE;
                    let n4_profile = profile == sci_norm::EGRAPH_N4_PROFILE;
                    let level = if n4_profile {
                        "P3_CONDITIONAL"
                    } else {
                        "P4_DEMONSTRATED"
                    };
                    let assumptions: Vec<String> = if n4_profile {
                        vec![sci_norm::PURE_EXACT_INT.to_string()]
                    } else {
                        Vec::new()
                    };
                    let witnesses: Vec<_> = result
                        .witnesses
                        .iter()
                        .map(|witness| {
                            let spans: Vec<_> = witness
                                .spans
                                .iter()
                                .map(|span| {
                                    json!({
                                        "file": span.file,
                                        "start": span.start,
                                        "end": span.end
                                    })
                                })
                                .collect();
                            json!({
                                "rule_id": witness.rule_id,
                                "version": witness.version,
                                "spans": spans,
                                "facts": witness.substituted_facts,
                                "assumptions": witness.assumptions
                            })
                        })
                        .collect();
                    let mut certificate = json!({
                        "profile": profile,
                        "engine": "egraph-v1",
                        "level": if n4_profile { "n3+n4" } else { "n3" },
                        "witnesses": witnesses,
                        "assumptions": assumptions,
                        "telemetry": {
                            "elapsed_us": result.telemetry.elapsed_us,
                            "peak_bytes": result.telemetry.peak_bytes,
                            "enodes_used": result.telemetry.enodes_used,
                            "iters": result.telemetry.iters,
                            "witness_verified": result.telemetry.witness_verified
                        }
                    });
                    certificate["__sci_proof_level"] = json!(level);
                    certificate["__sci_backend"] = json!("egraph");
                    certificate["__sci_assumptions"] = json!(assumptions);
                    return Ok(ProofResult::Equal(certificate));
                }
            }
        }
    }
    deadline.check()?;
    let left_source = left
        .source
        .get(left.span.start as usize..left.span.end as usize)
        .unwrap_or_default();
    let right_source = right
        .source
        .get(right.span.start as usize..right.span.end as usize)
        .unwrap_or_default();
    let remaining = deadline
        .end()
        .saturating_duration_since(std::time::Instant::now());
    let options = sci_verify::Options::default().with_timeout(remaining);
    match sci_verify::verify_equivalence_with_options(left_source, right_source, domain, &options) {
        sci_verify::VerifyOutcome::Equal {
            conditional,
            assumptions,
            cache_key,
            backend,
        } => {
            let level = if conditional {
                "P3_CONDITIONAL"
            } else {
                "P4_DEMONSTRATED"
            };
            let mut certificate = json!({
                "profile": sci_verify::SOLVER_PROFILE,
                "version": sci_verify::VERIFY_VERSION,
                "cache_key": cache_key,
                "conditional": conditional,
            });
            certificate["__sci_proof_level"] = json!(level);
            certificate["__sci_backend"] = json!(backend);
            certificate["__sci_assumptions"] = json!(assumptions);
            Ok(ProofResult::Equal(certificate))
        }
        sci_verify::VerifyOutcome::Different {
            counterexample,
            backend,
            conditional,
            assumptions,
            cache_key: _,
        } => {
            let mut witness = serde_json::to_value(counterexample)?;
            witness["__sci_proof_level"] = json!(if conditional {
                "P3_CONDITIONAL"
            } else {
                "P4_DEMONSTRATED"
            });
            witness["__sci_backend"] = json!(backend);
            witness["__sci_assumptions"] = json!(assumptions);
            Ok(ProofResult::Different(witness))
        }
        sci_verify::VerifyOutcome::Unknown { missing, timed_out } => {
            let mut missing = missing;
            if missing.is_empty() {
                missing.push(if timed_out {
                    "The formal solver reached its wall-clock budget.".into()
                } else {
                    "The formal verifier aborted without a conclusion.".into()
                });
            }
            if blocked.is_empty() {
                Ok(ProofResult::Unknown(missing))
            } else {
                let mut reasons: Vec<String> = blocked.into_iter().collect();
                reasons.extend(missing);
                Ok(ProofResult::Unknown(reasons))
            }
        }
    }
}

/// Projection 2: a pair with any non-Python side is verified from both IRs
/// by the cross-language verifier under the embedded law set and the uniform
/// [`polyglot_contract`]. Python sources never reach `smt.rs` from here, and
/// no operation is identified by its method name alone.
fn polyglot_proof(
    left: &Resolved<'_>,
    right: &Resolved<'_>,
    domain: &[String],
    deadline: &Deadline,
) -> Result<ProofResult> {
    if !domain.is_empty() {
        return Ok(ProofResult::Unknown(vec![
            "Cross-language proofs use the uniform polyglot contract; a custom domain is unsupported.".into(),
        ]));
    }
    let remaining = deadline
        .end()
        .saturating_duration_since(std::time::Instant::now());
    let options = sci_verify::Options::default().with_timeout(remaining);
    let outcome = sci_verify::verify_polyglot_equivalence(
        (&left.module, left.id, left.source),
        (&right.module, right.id, right.source),
        &options,
        &polyglot_contract(),
    );
    deadline.check()?;
    Ok(match outcome {
        sci_verify::VerifyOutcome::Equal {
            assumptions,
            cache_key,
            backend,
            ..
        } => {
            let mut certificate = json!({
                "profile": "cross-language",
                "version": sci_verify::VERIFY_VERSION,
                "cache_key": cache_key,
                "conditional": true,
                "laws": sci_store::law_digest(),
            });
            certificate["__sci_proof_level"] = json!("P3_CONDITIONAL");
            certificate["__sci_backend"] = json!(backend);
            certificate["__sci_assumptions"] = json!(assumptions);
            ProofResult::Equal(certificate)
        }
        sci_verify::VerifyOutcome::Different {
            counterexample,
            backend,
            assumptions,
            ..
        } => {
            let mut witness = serde_json::to_value(counterexample)?;
            witness["__sci_proof_level"] = json!("P3_CONDITIONAL");
            witness["__sci_backend"] = json!(backend);
            witness["__sci_assumptions"] = json!(assumptions);
            ProofResult::Different(witness)
        }
        sci_verify::VerifyOutcome::Unknown {
            mut missing,
            timed_out,
        } => {
            if missing.is_empty() {
                missing.push(if timed_out {
                    "The formal solver reached its wall-clock budget.".into()
                } else {
                    "The cross-language verifier aborted without a conclusion.".into()
                });
            }
            ProofResult::Unknown(missing)
        }
    })
}

fn pure_exact_domain(entry: &str) -> bool {
    let text = entry.trim();
    let text = text.strip_prefix("param ").unwrap_or(text);
    let Some((_, type_name)) = text.split_once(':') else {
        return false;
    };
    matches!(
        type_name.trim(),
        "int" | "bool" | "builtins.int" | "builtins.bool"
    )
}

pub(crate) enum ProofResult {
    Equal(Value),
    Different(Value),
    Unknown(Vec<String>),
}

impl ProofResult {
    pub fn relation(&self) -> &str {
        match self {
            Self::Equal(_) => "equal",
            Self::Different(_) => "different",
            Self::Unknown(_) => "unknown",
        }
    }

    fn metadata(&self) -> &Value {
        match self {
            Self::Equal(value) | Self::Different(value) => value,
            Self::Unknown(_) => &Value::Null,
        }
    }

    pub fn backend(&self) -> Option<&str> {
        match self {
            Self::Unknown(_) => None,
            Self::Equal(_) | Self::Different(_) => self
                .metadata()
                .get("__sci_backend")
                .and_then(Value::as_str)
                .or(Some("deterministic")),
        }
    }

    pub fn assumptions(&self) -> Option<Vec<String>> {
        match self {
            Self::Unknown(_) => None,
            Self::Equal(_) | Self::Different(_) => Some(
                self.metadata()
                    .get("__sci_assumptions")
                    .and_then(Value::as_array)
                    .map(|values| {
                        values
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
            ),
        }
    }

    pub fn proof_level(&self) -> &'static str {
        match self {
            Self::Unknown(_) => "P0_UNKNOWN",
            Self::Equal(_) | Self::Different(_) => match self
                .metadata()
                .get("__sci_proof_level")
                .and_then(Value::as_str)
            {
                Some("P3_CONDITIONAL") => "P3_CONDITIONAL",
                _ => "P4_DEMONSTRATED",
            },
        }
    }
}

pub(crate) fn comparison(
    cmp: &sci_blast::ChunkComparison,
    left: &Resolved<'_>,
    right: &Resolved<'_>,
) -> Value {
    let locations: Vec<_> = cmp
        .aligned_left
        .iter()
        .map(|aligned| location(left.snapshot, left.path, &(&aligned.span).into()))
        .chain(
            cmp.aligned_right
                .iter()
                .map(|aligned| location(right.snapshot, right.path, &(&aligned.span).into())),
        )
        .collect();
    json!({
        "clone_kind": cmp.class.as_ref().map(clone_kind),"aligned_locations":locations,
        "alignment_coverage":cmp.aligned_coverage,
        "structural_score":cmp.alignment.as_ref().map(|_| cmp.aligned_coverage.0.min(cmp.aligned_coverage.1)),
        "partial_boundaries":cmp.partial_left || cmp.partial_right,
        "truncated":cmp.stats.truncated,
    })
}

pub(crate) fn clone_kind(class: &sci_blast::CloneClass) -> &'static str {
    match class {
        sci_blast::CloneClass::N1Exact => "exact",
        sci_blast::CloneClass::N1AlphaRenamed => "renamed",
        _ => "structural",
    }
}

pub(crate) fn inspect(
    target: &Resolved<'_>,
    normalization: Option<&str>,
    deadline: &Deadline,
) -> Result<Value> {
    let function = target.function();
    let mut nodes = Vec::new();
    let mut included = BTreeSet::new();
    for inst in function
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter(|inst| target.span.intersects(&inst.span))
    {
        deadline.check()?;
        let (state, values, assumptions) = match &inst.raises {
            Knowledge::Exact(value) => ("Exact", value.atoms.clone(), Vec::new()),
            Knowledge::Approx(value) => ("Approx", value.atoms.clone(), Vec::new()),
            Knowledge::Conditional(value, ids) => (
                "Conditional",
                value.atoms.clone(),
                ids.iter()
                    .map(|id| format!("assumption {}", id.id))
                    .collect(),
            ),
            Knowledge::Unknown(_) => ("Unknown", Vec::new(), Vec::new()),
        };
        included.insert(inst.id);
        nodes.push(json!({"id":inst.id.to_string(),"kind":inst.opcode,"location":location(target.snapshot,target.path,&(&inst.span).into()),
            "facts":{"exceptions":{"state":state,"values":values,"assumptions":assumptions}}}));
    }
    let edges: Vec<_> = function
        .pdg
        .iter()
        .filter(|edge| included.contains(&edge.from) && included.contains(&edge.to))
        .map(|edge| json!({"from":edge.from.to_string(),"to":edge.to.to_string(),"kind":edge.kind}))
        .collect();
    let unresolved: Vec<_> = function
        .unknowns
        .iter()
        .filter(|why| target.span.intersects(&why.span))
        .map(|why| location(target.snapshot, target.path, &(&why.span).into()))
        .collect();
    let mut data = json!({"ir_version":sci_ir::SCHEMA_VERSION.to_string(),"nodes":nodes,"edges":edges,"unresolved":unresolved,
        "coverage":crate::index::resolution(sci_ir::ResolutionMetrics::for_fragment(function,&target.span))});
    if let Some(level) = normalization {
        let norm = sci_norm::normalize(&target.module, target.id, target.source)?;
        let fingerprint = match level {
            "N1" => norm.fingerprints.alpha,
            "N2" => norm.fingerprints.structural,
            _ => norm.fingerprints.normalized,
        };
        data["normalization"] =
            json!({"level":level,"fingerprint":fingerprint,"whole_function":true});
    }
    Ok(data)
}

pub(crate) fn summarize_cost(cost: &sci_cost::CostBound) -> Value {
    json!({
        "lower":cost.lower.as_ref().filter(|cost|!cost.is_unknown()).map(ToString::to_string),
        "upper":cost.upper.as_ref().filter(|cost|!cost.is_unknown()).map(ToString::to_string),
        "unit":cost.unit.as_str(),"variables":cost.variables,"status":cost.status.as_str(),
    })
}

pub(crate) fn cost_report(
    target: &Resolved<'_>,
    bounds: &BTreeMap<String, crate::contract::SizeBound>,
) -> sci_cost::ModuleCostReport {
    let options = bounds.iter().fold(
        sci_cost::AnalysisOptions::default(),
        |options, (name, bound)| options.with_size_bound(name, bound.min, bound.max),
    );
    sci_cost::ModuleCostAnalyzer::with_source_text(&target.module, target.source)
        .with_options(options)
        .analyze()
}

pub(crate) fn cost_delta(left: &sci_cost::CostBound, right: &sci_cost::CostBound) -> &'static str {
    use sci_cost::CostStatus;
    if left.status != CostStatus::Bounded || right.status != CostStatus::Bounded {
        return "unknown";
    }
    let a = left.upper.as_ref();
    let b = right.upper.as_ref();
    if a == b {
        return "unchanged";
    }
    let constants = |value: Option<&sci_cost::SymbolicCost>| {
        value.and_then(sci_cost::SymbolicCost::constant_value)
    };
    match constants(a).zip(constants(b)) {
        Some((a, b)) if a < b => "regressed",
        Some((a, b)) if a > b => "improved",
        _ => "unknown",
    }
}

pub(crate) fn snippet_file(
    source: &str,
    language: &str,
    deadline: &Deadline,
) -> Result<FileRecord> {
    match language {
        "python" => python_snippet(source, deadline),
        "go" => {
            // Drafts may omit the package clause; supply a neutral one.
            let declared = source
                .lines()
                .any(|line| line.trim_start().starts_with("package "));
            let text = if declared {
                source.to_owned()
            } else {
                format!("package snippet\n\n{source}")
            };
            let file = FileRecord::analyze("snippet.go", text.as_bytes(), deadline)?;
            if !file.functions.is_empty() {
                return Ok(file);
            }
            let wrapped = format!("package snippet\n\nfunc sciSnippet() {{\n{source}\n}}\n");
            FileRecord::analyze("snippet.go", wrapped.as_bytes(), deadline)
        }
        "rust" => {
            let file = FileRecord::analyze("snippet.rs", source.as_bytes(), deadline)?;
            if !file.functions.is_empty() {
                return Ok(file);
            }
            let wrapped = format!("fn sci_snippet() {{\n{source}\n}}\n");
            FileRecord::analyze("snippet.rs", wrapped.as_bytes(), deadline)
        }
        "typescript" | "tsx" | "javascript" | "jsx" => {
            // Dialect inference: JSX syntax that the plain grammar rejects
            // selects the JSX dialect of the same language.
            let (plain, jsx) = if matches!(language, "typescript" | "tsx") {
                ("snippet.ts", "snippet.tsx")
            } else {
                ("snippet.js", "snippet.jsx")
            };
            let first = if matches!(language, "tsx" | "jsx") {
                jsx
            } else {
                plain
            };
            let mut file = FileRecord::analyze(first, source.as_bytes(), deadline)?;
            if !file.parsed && first == plain {
                let retry = FileRecord::analyze(jsx, source.as_bytes(), deadline)?;
                if retry.parsed {
                    file = retry;
                }
            }
            if !file.functions.is_empty() {
                return Ok(file);
            }
            let wrapped = format!("function sciSnippet() {{\n{source}\n}}\n");
            FileRecord::analyze(first, wrapped.as_bytes(), deadline)
        }
        other => Err(Error::invalid(format!(
            "unsupported draft language {other}"
        ))),
    }
}

fn python_snippet(source: &str, deadline: &Deadline) -> Result<FileRecord> {
    let file = FileRecord::analyze("snippet.py", source.as_bytes(), deadline)?;
    if !file.functions.is_empty() {
        return Ok(file);
    }
    let indent = source
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0);
    let mut wrapper = String::from("def __sci_snippet__():\n");
    for line in source.lines() {
        wrapper.push_str("    ");
        wrapper.push_str(line.get(indent..).unwrap_or_default());
        wrapper.push('\n');
    }
    FileRecord::analyze("snippet.py", wrapper.as_bytes(), deadline)
}

/// Snippet language of a repository path (`python` for `.py`, ...).
pub(crate) fn path_language(path: &str) -> &'static str {
    match sci_ir::Dialect::from_path(path) {
        Some(sci_ir::Dialect::Py) | None => "python",
        Some(sci_ir::Dialect::Ts) => "typescript",
        Some(sci_ir::Dialect::Tsx) => "tsx",
        Some(sci_ir::Dialect::Js) => "javascript",
        Some(sci_ir::Dialect::Jsx) => "jsx",
        Some(sci_ir::Dialect::Go) => "go",
        Some(sci_ir::Dialect::Rs) => "rust",
    }
}

pub(crate) fn blast_ranges(
    module: &ModuleIr,
    deadline: &Deadline,
) -> Result<sci_blast::SearchResult> {
    deadline.check()?;
    let index = sci_blast::BlastIndex::new(module, sci_blast::Config::default())?;
    deadline.check()?;
    Ok(index.search())
}

pub(crate) fn compare_fingerprints(
    left: &[String; 4],
    right: &[String; 4],
) -> Option<&'static str> {
    if left[0] == right[0] {
        Some("exact")
    } else if left[1] == right[1] {
        Some("renamed")
    } else if left[2] == right[2] || left[3] == right[3] {
        Some("structural")
    } else {
        None
    }
}

pub(crate) fn slice_tokens(tokens: &[Interval], segments: &[Interval]) -> Vec<usize> {
    tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| segments.iter().any(|span| span.contains(token)))
        .map(|(index, _)| index)
        .collect()
}

pub(crate) fn proof_details(output: &mut Value, result: &ProofResult, include_artifact: bool) {
    match result {
        ProofResult::Equal(certificate) => {
            let mut clean = certificate.clone();
            if let Some(object) = clean.as_object_mut() {
                object.retain(|key, _| !key.starts_with("__sci_"));
            }
            output["proof_level"] = json!(result.proof_level());
            output["data"]["proof_artifact"] = json!(digest(&clean));
            output["data"]["proof_profile"] = clean["profile"].clone();
            output["data"]["backend"] = json!(result.backend());
            if include_artifact {
                output["data"]["certificate"] = clean;
            }
        }
        ProofResult::Different(witness) => {
            output["proof_level"] = json!(result.proof_level());
            output["data"]["backend"] = json!(result.backend());
            let mut clean = witness.clone();
            if let Some(object) = clean.as_object_mut() {
                object.retain(|key, _| !key.starts_with("__sci_"));
            }
            let artifact = digest(&clean);
            clean["artifact_id"] = json!(artifact);
            if include_artifact {
                output["data"]["proof_artifact"] = json!(artifact);
            }
            output["counterexamples"] = json!([clean]);
        }
        ProofResult::Unknown(missing) => {
            output["data"]["missing_coverage"] = json!(missing);
            output["data"]["backend"] = Value::Null;
        }
    }
}

pub(crate) fn snapshot_cost(target: &Resolved<'_>) -> (Value, Option<sci_cost::v3::Cost6>) {
    use crate::cost_v3::{schema, units, Definition, Inputs};
    let Ok(catalog) = sci_cost::v3::load_embedded() else {
        return (json!({"error":"catalog unavailable"}), None);
    };
    if !target.path.ends_with(".py") {
        let model = if target.path.ends_with(".prisma") {
            schema(&[(Definition::Prisma, target.source)]).unwrap_or_default()
        } else {
            schema(&[(Definition::TypeOrm, target.source)]).unwrap_or_default()
        };
        let _ = model;
        return (
            json!({
                "snapshot_id": target.snapshot,
                "version": sci_cost::COST_CATALOG_VERSION,
                "catalog_sha256": catalog.sha256(),
                "note": "Detailed six-unit symbolic analysis is Python-only; use scan_repo/check_diff for polyglot SQL/HTTP N+1 findings.",
                "total": Value::Null,
                "sites": [],
                "findings": [],
                "module_sql": [],
            }),
            None,
        );
    }
    let model = schema(&[(Definition::SqlAlchemy, target.source)]).unwrap_or_default();
    let inputs = Inputs::python(
        &target.module,
        target.source,
        &model,
        sci_sql::Dialect::Generic,
    );
    let report = inputs.analyze(&target.module, catalog);
    let key = crate::index::cost_v3_key(target.snapshot, target.path, target.id, &report);
    let total = report.totals.get(&(target.path.to_owned(), target.id));
    let sites = report
        .sites
        .iter()
        .filter(|(k, _)| k.function == target.id)
        .map(|(k, c)| json!({"site":k,"units":units(c)}))
        .collect::<Vec<_>>();
    let findings = report
        .findings
        .iter()
        .filter(|f| f.path.first().is_some_and(|k| k.function == target.id))
        .collect::<Vec<_>>();
    (
        json!({"snapshot_id":target.snapshot,"key":key,"version":report.version,"catalog_sha256":report.catalog_sha256,
        "total":total.map(units),"sites":sites,"findings":findings,"module_sql":inputs.diagnostics}),
        total.cloned(),
    )
}

pub(crate) fn compare_v3(left: &Resolved<'_>, right: &Resolved<'_>) -> Value {
    let (a, l) = snapshot_cost(left);
    let (b, r) = snapshot_cost(right);
    let comparison = l
        .zip(r)
        .map(|(l, r)| sci_cost::v3::CostComparison6::compare(&l, &r, &Default::default()));
    json!({"left":a,"right":b,"comparison":comparison})
}

pub(crate) fn verified_pair(
    paths: [&str; 2],
    sources: [&str; 2],
    spans: [&Span; 2],
    counts: [(usize, usize); 2],
) -> Option<(sci_blast::VerifiedHelper, [sci_blast::Boundary; 2])> {
    use sci_blast::{verified_helper, FactorizableCandidate, FactorizablePolicy, Location};
    if let Some(result) = verified_helper::verify_identical_functions(paths, sources, spans) {
        return Some(result);
    }
    let modules = [0, 1].map(|i| sci_frontend_py::lower_python(paths[i], sources[i]));
    let [a, b] = [0, 1].map(|i| {
        modules[i]
            .functions
            .iter()
            .find(|f| f.id != 0 && f.span == *spans[i])
    });
    let (a, b) = (a?, b?);
    let f = sci_blast::compare_chunks(a, spans[0], b, spans[1])
        .ok()?
        .factorization?;
    let loc = |ir: &FunctionIr| {
        let insts = sci_blast::ordered_instructions(ir);
        let mut indices = insts
            .iter()
            .enumerate()
            .filter(|(_, x)| {
                x.opcode != "phi" && x.span.start < x.span.end && ir.span.contains(&x.span)
            })
            .map(|(i, _)| i);
        let first = indices.next()?;
        Some(Location {
            function: ir.id,
            span: ir.span.clone(),
            ordinals: first..indices.next_back().unwrap_or(first) + 1,
            segments: vec![],
        })
    };
    let c = FactorizableCandidate {
        left: loc(a)?,
        right: loc(b)?,
        logic_lines: counts.map(|x| x.0),
        branches: counts.map(|x| x.1),
        boundaries: [f.left, f.right],
    };
    let helper = verified_helper::synthesize_pair(
        modules.each_ref(),
        sources,
        &c,
        &FactorizablePolicy::default(),
    )?;
    Some((helper, c.boundaries))
}

/// Input bound of the uniform cross-language proof contract: every integer
/// parameter and every sequence element lies in `[-2^31, 2^31]`. The same
/// contract is applied to every pair; it is recorded in each certificate.
pub const POLYGLOT_INPUT_BOUND: u64 = 1 << 31;
/// Sequence length bound of the uniform cross-language proof contract.
pub const POLYGLOT_MAX_SEQ_LEN: u64 = 1 << 16;

/// The uniform input contract used by every cross-language proof.
pub fn polyglot_contract() -> sci_verify::CrossLanguageOptions {
    sci_verify::CrossLanguageOptions {
        input_bound: Some(POLYGLOT_INPUT_BOUND),
        max_seq_len: Some(POLYGLOT_MAX_SEQ_LEN),
        rust_release: false,
        dynamic_params: true,
    }
}

/// Lower one source file with the frontend selected by its path and return
/// the module with the entry function: the first outermost function.
pub fn lower_entry(path: &str, source: &str) -> std::result::Result<(ModuleIr, u32), String> {
    let module = match crate::frontends::lower_path(path, source) {
        Ok(sci_ir::Lowered::Module(module)) => module,
        Ok(sci_ir::Lowered::Excluded(reason)) => return Err(format!("excluded: {reason}")),
        Err(_) => return Err("invalid IR module".into()),
    };
    let id = module
        .functions
        .iter()
        .filter(|f| f.id != 0)
        .filter(|f| {
            !module
                .functions
                .iter()
                .any(|g| g.id != 0 && g.id != f.id && g.span.contains(&f.span))
        })
        .min_by_key(|f| (f.span.start, f.id))
        .map(|f| f.id)
        .ok_or_else(|| "no function".to_string())?;
    Ok((module, id))
}

/// Sound cross-language equivalence of the entry functions of two source
/// files (`path` selects the frontend: `.py`, `.ts`, `.js`, `.go`, `.rs`, ...).
/// Python and non-Python sides alike are verified from their IR by
/// `sci_verify::verify_polyglot_equivalence` under the embedded law set; no
/// non-Python source ever reaches the Python SMT translator.
pub fn verify_polyglot_sources(
    left: (&str, &str),
    right: (&str, &str),
    contract: &sci_verify::CrossLanguageOptions,
    timeout: std::time::Duration,
) -> sci_verify::VerifyOutcome {
    let unknown = |reason: String| sci_verify::VerifyOutcome::Unknown {
        missing: vec![reason],
        timed_out: false,
    };
    let (lm, lid) = match lower_entry(left.0, left.1) {
        Ok(found) => found,
        Err(e) => return unknown(format!("left: {e}")),
    };
    let (rm, rid) = match lower_entry(right.0, right.1) {
        Ok(found) => found,
        Err(e) => return unknown(format!("right: {e}")),
    };
    let options = sci_verify::Options::default().with_timeout(timeout);
    sci_verify::verify_polyglot_equivalence(
        (&lm, lid, left.1),
        (&rm, rid, right.1),
        &options,
        contract,
    )
}
