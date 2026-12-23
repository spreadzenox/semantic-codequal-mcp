//! Bounded formal equivalence checking for the pure integer/boolean Python
//! subset, with a Z3 backend, a pure-Rust fallback and counterexample reduction,
//! plus cross-language IR equivalence over the common safe scalar fragment.
//!
//! Every proof path is gated by the Docker-verified `sci-probes` registry
//! ([`LawSet::embedded`] by default, explicit `*_with_laws` variants
//! otherwise), and the registry digest is part of every cache key.

pub mod expr;
pub mod reduce;
pub mod sequence;
pub mod smt;
pub mod solver;
pub mod xlang;

pub use sci_norm::LawSet;

pub use expr::{CmpOp, Expr, Type, Val};
pub use reduce::{reduce_witness, Counterexample, ReduceContext};
pub use sequence::{
    evaluate_function_coverage, evaluate_outcomes, replay_outcome_tree, verify_integer_python,
    verify_ir_equivalence, verify_ir_equivalence_with_laws, verify_module_equivalence,
    verify_polyglot_equivalence, verify_python, Abstention, OpaqueStep, OutcomeModel, OutcomeTree,
    Propagation, SymExpr,
};
pub use smt::{
    build_domain_predicates, operator_laws, parse_domain, parse_signature, translate_function,
    Domain, FunctionModel, Param, MODEL_LAWS,
};
pub use solver::{
    resolve_z3_binary, FallbackSolver, RefinementBackend, SatResult, Z3Backend, BACKEND_FALLBACK,
    BACKEND_Z3, SOLVER_PROFILE,
};
pub use xlang::{
    probe_profile, verify_cross_language_with_laws, CrossLanguageOptions, SourceFunction,
};

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const VERIFY_VERSION: &str = "1";
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
pub const DEFAULT_MEMORY_MB: u32 = 512;

#[derive(Clone, Debug, PartialEq)]
pub enum VerifyOutcome {
    Equal {
        conditional: bool,
        assumptions: Vec<String>,
        cache_key: String,
        backend: String,
    },
    Different {
        counterexample: Counterexample,
        backend: String,
        conditional: bool,
        assumptions: Vec<String>,
        cache_key: String,
    },
    Unknown {
        missing: Vec<String>,
        timed_out: bool,
    },
}

impl VerifyOutcome {
    pub fn cache_key(&self) -> Option<&str> {
        match self {
            Self::Equal { cache_key, .. } | Self::Different { cache_key, .. } => Some(cache_key),
            Self::Unknown { .. } => None,
        }
    }

    pub fn backend(&self) -> Option<&str> {
        match self {
            Self::Equal { backend, .. } | Self::Different { backend, .. } => Some(backend),
            Self::Unknown { .. } => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    pub timeout: Duration,
    pub memory_mb: u32,
    pub force_fallback: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            memory_mb: DEFAULT_MEMORY_MB,
            force_fallback: false,
        }
    }
}

impl Options {
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_memory_mb(mut self, memory_mb: u32) -> Self {
        self.memory_mb = memory_mb;
        self
    }

    pub fn force_fallback(mut self, force: bool) -> Self {
        self.force_fallback = force;
        self
    }
}

/// The embedded verified registry, or an empty one (every gate closed) when
/// the pinned bytes cannot be authenticated.
pub fn embedded_laws() -> &'static LawSet {
    static LAWS: OnceLock<LawSet> = OnceLock::new();
    LAWS.get_or_init(|| LawSet::embedded().unwrap_or_default())
}

/// Python-only source verification guarded by language: any non-Python side
/// is refused before it can reach the Python SMT translator.
pub fn verify_source_equivalence_with_laws(
    left: (&str, sci_ir::Language),
    right: (&str, sci_ir::Language),
    domain: &[String],
    laws: &LawSet,
    options: &Options,
) -> VerifyOutcome {
    if left.1 != sci_ir::Language::Python || right.1 != sci_ir::Language::Python {
        return unknown(
            vec!["the SMT translator accepts Python source only; use verify_ir_equivalence_with_laws".into()],
            false,
        );
    }
    verify_equivalence_with_laws(left.0, right.0, domain, laws, options)
}

/// Verify bidirectional refinement equivalence: both `left` and `right` must
/// be defined on the same domain points and return equal values.
pub fn verify_equivalence(
    left_source: &str,
    right_source: &str,
    domain: &[String],
) -> VerifyOutcome {
    verify_equivalence_with_options(left_source, right_source, domain, &Options::default())
}

/// [`verify_equivalence`] with options, under the embedded verified laws.
pub fn verify_equivalence_with_options(
    left_source: &str,
    right_source: &str,
    domain_entries: &[String],
    options: &Options,
) -> VerifyOutcome {
    verify_equivalence_with_laws(
        left_source,
        right_source,
        domain_entries,
        embedded_laws(),
        options,
    )
}

/// Python SMT equivalence where each semantic assumption of the translated
/// model (exact integers, floor division, comparison and boolean operators;
/// see [`smt::operator_laws`]) must be permitted by `laws`. The law digest is
/// part of the cache key.
pub fn verify_equivalence_with_laws(
    left_source: &str,
    right_source: &str,
    domain_entries: &[String],
    laws: &LawSet,
    options: &Options,
) -> VerifyOutcome {
    let started = Instant::now();
    let deadline = started + options.timeout;
    let left_source = normalize_source(left_source);
    let right_source = normalize_source(right_source);
    let domain = match parse_domain(domain_entries) {
        Ok(domain) => domain,
        Err(error) => return unknown(vec![error], false),
    };
    let left_signature = match parse_signature(&left_source) {
        Ok(signature) => signature,
        Err(error) => {
            return unknown(
                vec![format!("left function is not admissible: {error}")],
                false,
            )
        }
    };
    let right_signature = match parse_signature(&right_source) {
        Ok(signature) => signature,
        Err(error) => {
            return unknown(
                vec![format!("right function is not admissible: {error}")],
                false,
            )
        }
    };
    if left_signature.params.len() != right_signature.params.len() {
        return unknown(
            vec!["parameter arity differs between functions".into()],
            false,
        );
    }
    let canonical_names: Vec<String> = left_signature
        .params
        .iter()
        .map(|(name, _)| name.clone())
        .collect();
    let left = match translate_function(&left_source, &domain, None, None) {
        Ok(model) => model,
        Err(error) => {
            return unknown(
                vec![format!("left function is not admissible: {error}")],
                false,
            )
        }
    };
    let known_types: BTreeMap<String, Type> = left
        .params
        .iter()
        .map(|param| (param.name.clone(), param.ty))
        .collect();
    let right = match translate_function(
        &right_source,
        &domain,
        Some(&canonical_names),
        Some(&known_types),
    ) {
        Ok(model) => model,
        Err(error) => {
            return unknown(
                vec![format!("right function is not admissible: {error}")],
                false,
            )
        }
    };
    if left.return_type != right.return_type {
        return unknown(vec!["return types differ between functions".into()], false);
    }
    let unauthorized: Vec<String> = left
        .laws
        .union(&right.laws)
        .filter(|key| !laws.permits(key, &BTreeSet::new()))
        .map(|key| format!("behavioral law not verified: {key}"))
        .collect();
    if !unauthorized.is_empty() {
        return unknown(unauthorized, false);
    }
    let (domain_expr, predicate_assumptions) = match build_domain_predicates(&domain, &left.params)
    {
        Ok((expr, assumptions)) => (expr, assumptions),
        Err(error) => return unknown(vec![error], false),
    };
    let mut assumptions = Vec::new();
    for param in &left.params {
        let left_annotated = left.annotated_params.contains(&param.name);
        let right_annotated = right.annotated_params.contains(&param.name);
        if !left_annotated || !right_annotated {
            assumptions.push(format!("param {}: {}", param.name, param.ty.as_str()));
        }
    }
    for assumption in predicate_assumptions {
        if !assumptions.contains(&assumption) {
            assumptions.push(assumption);
        }
    }
    let left_digest = normalized_ir_digest(&left_source);
    let right_digest = normalized_ir_digest(&right_source);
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
    let backend_id = backend.backend_id().to_string();
    let cache_key = compute_cache_key_with_laws(
        &left_digest,
        &right_digest,
        &domain,
        backend.profile(),
        &backend.version(),
        &laws.digest,
    );
    if Instant::now() >= deadline {
        return unknown(vec!["verification budget exhausted".into()], true);
    }
    if let Some(cached) = cache_get(&cache_key) {
        return cached;
    }
    if !matches!(domain_expr, Expr::Bool(true)) {
        match backend.check_sat(&domain_expr, &left.params, deadline) {
            SatResult::Unsat => {
                return unknown(vec!["domain constraints are unsatisfiable".into()], false)
            }
            SatResult::Unknown { missing, timed_out } => return unknown(missing, timed_out),
            SatResult::Sat(_) => {}
        }
    }
    let ctx = ReduceContext {
        params: &left.params,
        domain: &domain_expr,
        left: &left.ret,
        right: &right.ret,
        left_defined: &left.defined,
        right_defined: &right.defined,
        guard_constants: &collect_guard_constants(&left, &right, &domain),
    };
    let forward = violation(&domain_expr, &left, &right);
    match backend.check_sat(&forward, &left.params, deadline) {
        SatResult::Sat(model) => {
            return divergent_outcome(&model, &ctx, &assumptions, backend_id, cache_key, deadline);
        }
        SatResult::Unknown { missing, timed_out } => return unknown(missing, timed_out),
        SatResult::Unsat => {}
    }
    let backward = violation(&domain_expr, &right, &left);
    match backend.check_sat(&backward, &left.params, deadline) {
        SatResult::Sat(model) => {
            return divergent_outcome(&model, &ctx, &assumptions, backend_id, cache_key, deadline);
        }
        SatResult::Unknown { missing, timed_out } => return unknown(missing, timed_out),
        SatResult::Unsat => {}
    }
    let conditional = !assumptions.is_empty();
    let outcome = VerifyOutcome::Equal {
        conditional,
        assumptions,
        cache_key,
        backend: backend_id,
    };
    cache_put(outcome.cache_key().unwrap().to_string(), outcome.clone());
    outcome
}

fn divergent_outcome(
    model: &BTreeMap<String, Val>,
    ctx: &ReduceContext<'_>,
    assumptions: &[String],
    backend: String,
    cache_key: String,
    deadline: Instant,
) -> VerifyOutcome {
    let mut env = BTreeMap::new();
    for param in ctx.params {
        let value = model.get(&param.name).copied().unwrap_or(match param.ty {
            Type::Int => Val::Int(0),
            Type::Bool => Val::Bool(false),
        });
        env.insert(param.name.clone(), value);
    }
    if ctx.divergent(&env).is_none() {
        return unknown(
            vec!["solver model failed concrete validation on the source functions".into()],
            false,
        );
    }
    let counterexample = reduce_witness(&env, ctx, deadline);
    let conditional = !assumptions.is_empty();
    let outcome = VerifyOutcome::Different {
        counterexample,
        backend,
        conditional,
        assumptions: assumptions.to_vec(),
        cache_key,
    };
    if let Some(key) = outcome.cache_key() {
        cache_put(key.to_string(), outcome.clone());
    }
    outcome
}

fn violation(domain: &Expr, from: &FunctionModel, to: &FunctionModel) -> Expr {
    let equal = Expr::eq(from.ret.clone(), to.ret.clone());
    let mismatch = Expr::or(vec![Expr::not(to.defined.clone()), Expr::not(equal)]);
    Expr::and(vec![domain.clone(), from.defined.clone(), mismatch])
}

fn unknown(missing: Vec<String>, timed_out: bool) -> VerifyOutcome {
    VerifyOutcome::Unknown { missing, timed_out }
}

fn normalize_source(source: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let start = lines
        .iter()
        .position(|line| !line.trim().is_empty())
        .unwrap_or(lines.len());
    let end = lines
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(start, |index| index + 1);
    let selected = &lines[start..end];
    if selected.is_empty() {
        return String::new();
    }
    let indent = selected
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0);
    let owned: Vec<String> = selected
        .iter()
        .map(|line| {
            if line.len() >= indent {
                line[indent..].to_string()
            } else {
                String::new()
            }
        })
        .collect();
    let mut normalized = owned.join("\n");
    normalized.push('\n');
    normalized
}

fn collect_guard_constants(
    left: &FunctionModel,
    right: &FunctionModel,
    domain: &Domain,
) -> Vec<i128> {
    let mut values: BTreeSet<i128> = BTreeSet::new();
    values.extend(left.guard_constants.iter().copied());
    values.extend(right.guard_constants.iter().copied());
    for predicate in &domain.predicates {
        if let smt::DomainValue::Int(value) = &predicate.rhs {
            values.insert(*value);
        }
    }
    values.into_iter().collect()
}

/// BLAKE3 content address over normalized IR digests, canonical domain,
/// sci-verify version, solver profile, solver binary version and the digest
/// of the embedded verified law registry.
pub fn compute_cache_key(
    left_digest: &str,
    right_digest: &str,
    domain: &Domain,
    solver_profile: &str,
    solver_version: &str,
) -> String {
    compute_cache_key_with_laws(
        left_digest,
        right_digest,
        domain,
        solver_profile,
        solver_version,
        &embedded_laws().digest,
    )
}

/// [`compute_cache_key`] bound to an explicit law digest: any change to
/// `verdicts.json` (hence to its SHA-256) yields a different key, so cached
/// proofs are never reused across registries.
pub fn compute_cache_key_with_laws(
    left_digest: &str,
    right_digest: &str,
    domain: &Domain,
    solver_profile: &str,
    solver_version: &str,
    laws_digest: &[u8; 32],
) -> String {
    let laws: String = laws_digest.iter().map(|b| format!("{b:02x}")).collect();
    let mut hasher = blake3::Hasher::new_derive_key("sci-verify/cache-key/v2");
    for part in [
        "sci-verify",
        VERIFY_VERSION,
        left_digest,
        right_digest,
        &domain.canonical(),
        solver_profile,
        solver_version,
        &laws,
    ] {
        hasher.update(&(part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    hasher.finalize().to_hex().to_string()
}

/// Digest of the canonical lowered IR plus its normalized fingerprint.
pub fn normalized_ir_digest(source: &str) -> String {
    let normalized = normalize_source(source);
    let module = sci_frontend_py::lower_python("<verify>", &normalized);
    let canonical = sci_ir::to_canonical_json(&module).unwrap_or_else(|_| normalized.clone());
    let fingerprint = module
        .functions
        .first()
        .and_then(|function| {
            sci_norm::normalize(&module, function.id, &normalized)
                .ok()
                .map(|norm| norm.fingerprints.normalized)
        })
        .unwrap_or_default();
    let mut hasher = blake3::Hasher::new_derive_key("sci-verify/normalized-ir/v1");
    for part in [canonical.as_str(), fingerprint.as_str()] {
        hasher.update(&(part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    hasher.finalize().to_hex().to_string()
}

fn cache_slot() -> &'static Mutex<BTreeMap<String, VerifyOutcome>> {
    static CACHE: OnceLock<Mutex<BTreeMap<String, VerifyOutcome>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn cache_get(key: &str) -> Option<VerifyOutcome> {
    cache_slot().lock().ok()?.get(key).cloned()
}

fn cache_put(key: String, outcome: VerifyOutcome) {
    if let Ok(mut map) = cache_slot().lock() {
        if map.len() >= 256 {
            if let Some(first) = map.keys().next().cloned() {
                map.remove(&first);
            }
        }
        map.insert(key, outcome);
    }
}

/// Clear the in-process proof result cache (useful for tests).
pub fn clear_cache() {
    if let Ok(mut map) = cache_slot().lock() {
        map.clear();
    }
}
