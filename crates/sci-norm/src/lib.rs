//! Versioned Python search fingerprints and independently replayable IR proofs.

mod canonical;
mod egraph;
pub mod laws;
mod lexical;
pub mod lift;
mod rewrite;
mod wire;
pub mod world;

use sci_ir::{FnId, FunctionIr, ModuleIr, OriginKind};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

pub use egraph::{
    anti_unify_int, check_egraph_equivalence, check_egraph_equivalence_with_laws,
    normalize_with_laws, normalize_with_profile, Assumptions, EGraphBudget, EGraphEquivalence,
    EGraphTelemetry, EGraphVerdict, IntRow, IntTemplate, ProfileConfig, EGRAPH_N3_PROFILE,
    EGRAPH_N4_PROFILE, PURE_EXACT_INT,
};
pub use laws::{LawCell, LawSet, LawVerdict};
pub use lift::{
    canonical_seq_digest, equivalent_lifts, lift, lift_function, lift_module_function,
    verify_lift_replay, verify_module_lift_replay, ConstraintId, Lift, Seq, TermArena, TermId,
    TermNode, LOOP_V3_PROFILE,
};
/// Authentication and parsing errors of the probe registry.
pub use sci_probes::ProbeError;
pub use world::{
    analyze_world, has_observable_opaque_dependency, is_pure_region, may_reorder_across,
    opaque_sites_reaching, reads_same_version, value_depends_on_opaque, Memory, WorldState,
};

pub const N1_VERSION: u32 = 1;
pub const N2_VERSION: u32 = 1;
pub const N3_VERSION: u32 = 1;
pub const NORM_VERSION: u32 = 1;

/// Models IR values and their aliases, effects and control transfers. Python
/// frame, code-object and temporary identity inspection require a richer model.
pub const PROOF_PROFILE: &str = "python-observable-ir-v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Level {
    N1,
    N2,
    N3,
}

impl Level {
    fn version(self) -> u32 {
        match self {
            Self::N1 => N1_VERSION,
            Self::N2 => N2_VERSION,
            Self::N3 => N3_VERSION,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchFingerprints {
    pub lexical_pre_alpha: String,
    pub alpha: String,
    pub structural: String,
    pub normalized: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceSpan {
    pub file: u32,
    pub start: u64,
    pub end: u64,
}

impl From<&sci_ir::Span> for SourceSpan {
    fn from(span: &sci_ir::Span) -> Self {
        Self {
            file: span.file,
            start: span.start,
            end: span.end,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RewriteWitness {
    pub rule_id: String,
    pub version: u32,
    pub spans: Vec<SourceSpan>,
    pub substituted_facts: BTreeMap<String, Value>,
    pub assumptions: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProofSignature {
    pub level: Level,
    pub version: u32,
    pub profile: String,
    pub canonical: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProofCertificate {
    pub signature: ProofSignature,
    pub source_ir_digest: String,
    pub witnesses: Vec<RewriteWitness>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ProofBlocker {
    Reflection,
    PartialParse,
    OpenBinding,
    OpenAssumptions,
    UnsupportedOperation,
    UnsupportedScope,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NormalizedFunction {
    pub fingerprints: SearchFingerprints,
    pub proof_blockers: Vec<ProofBlocker>,
    pub certificates: Vec<ProofCertificate>,
}

#[derive(Debug)]
pub enum Error {
    InvalidIr(Vec<sci_ir::ValidationError>),
    MissingFunction(FnId),
    SourceMismatch,
    UnsupportedLanguage,
    Inadmissible(Vec<ProofBlocker>),
    InvalidWitness(usize),
    InvalidCertificate,
}

impl std::fmt::Display for Error {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{self:?}")
    }
}

impl std::error::Error for Error {}

fn encode(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("serializable normalization record")
}

fn hash(domain: &str, version: u32, text: &str) -> String {
    let bytes = encode(&(domain, version, text));
    blake3::hash(bytes.as_bytes()).to_hex().to_string()
}

fn input<'a>(module: &'a ModuleIr, id: FnId, source: &str) -> Result<&'a FunctionIr, Error> {
    ModuleNormalizer::new(module, source)?.function(id)
}

/// Validates one module and its source once, then normalizes any number of its
/// functions. Per-function results are identical to [`normalize`], but the
/// module-wide validation, source digest and proof input digest are computed
/// at most once instead of once per function.
///
/// N3 rewrites are gated by a verified [`LawSet`]: the embedded Docker-verified
/// registry for [`ModuleNormalizer::new`], an explicit one for
/// [`ModuleNormalizer::with_laws`]. The law digest is bound into every proof
/// certificate, so a certificate never replays under different verdicts.
pub struct ModuleNormalizer<'m, 's> {
    module: &'m ModuleIr,
    source: &'s str,
    source_digest: String,
    proof_input: std::sync::OnceLock<String>,
    gate: rewrite::Gate,
    laws_digest: [u8; 32],
}

impl<'m, 's> ModuleNormalizer<'m, 's> {
    /// Normalize under the embedded verified laws (all N3 rewrites disabled
    /// if the pinned registry cannot be authenticated).
    pub fn new(module: &'m ModuleIr, source: &'s str) -> Result<Self, Error> {
        Self::with_laws(module, source, laws::embedded_or_empty())
    }

    /// Normalize under `laws`: an N3 rule fires only if its `python/norm/*`
    /// cell permits. [`LawSet::empty`] leaves N3 equal to N2.
    pub fn with_laws(module: &'m ModuleIr, source: &'s str, laws: &LawSet) -> Result<Self, Error> {
        if module.language != sci_ir::Language::Python {
            return Err(Error::UnsupportedLanguage);
        }
        module.validate().map_err(Error::InvalidIr)?;
        Ok(Self {
            module,
            source,
            source_digest: blake3::hash(source.as_bytes()).to_hex().to_string(),
            proof_input: std::sync::OnceLock::new(),
            gate: rewrite::Gate::new(laws),
            laws_digest: laws.digest,
        })
    }

    fn function(&self, id: FnId) -> Result<&'m FunctionIr, Error> {
        let function = self
            .module
            .functions
            .iter()
            .find(|f| f.id == id)
            .ok_or(Error::MissingFunction(id))?;
        let file = self
            .module
            .files
            .iter()
            .find(|file| file.id == function.span.file)
            .ok_or(Error::SourceMismatch)?;
        if file.digest != self.source_digest || fragment(function, self.source).is_none() {
            return Err(Error::SourceMismatch);
        }
        Ok(function)
    }

    /// Search fingerprints and proof certificates for one function.
    pub fn normalize(&self, id: FnId) -> Result<NormalizedFunction, Error> {
        self.run(id, true)
    }

    /// Search fingerprints only: the proof certificates (and the module-wide
    /// proof input digest they embed) are not materialized.
    pub fn fingerprints(&self, id: FnId) -> Result<SearchFingerprints, Error> {
        self.run(id, false)
            .map(|normalized| normalized.fingerprints)
    }

    fn run(&self, id: FnId, certify: bool) -> Result<NormalizedFunction, Error> {
        let (module, source) = (self.module, self.source);
        let function = self.function(id)?;
        let text = fragment(function, source).ok_or(Error::SourceMismatch)?;
        let lexical = String::from_utf8(lexical::python(text)).expect("UTF-8 JSON");
        let header = lexical::header(&lexical);
        let proof_blockers = blockers(module, function, text, &header);
        let alpha = !proof_blockers.contains(&ProofBlocker::UnsupportedScope)
            && !proof_blockers.contains(&ProofBlocker::Reflection)
            && !proof_blockers.contains(&ProofBlocker::PartialParse);
        let mut state = rewrite::State::new(function, self.gate);
        let mut witnesses = Vec::new();
        let mut certificates = Vec::new();
        let mut hashes = Vec::new();
        let mut previous: Option<String> = None;
        let input_digest = (certify && proof_blockers.is_empty()).then(|| {
            self.proof_input
                .get_or_init(|| source_ir_digest(module, &self.laws_digest))
        });
        for level in [Level::N1, Level::N2, Level::N3] {
            let applied = witnesses.len();
            rewrite::generate(&mut state, level, &mut witnesses);
            // Rewrites are the only way the state changes: when a level applies
            // no step, its canonical bytes equal the previous level's bytes.
            let canonical = match previous.take() {
                Some(previous) if witnesses.len() == applied => previous,
                _ => canonical::signature(&state, &header, alpha),
            };
            previous = Some(canonical.clone());
            hashes.push(hash(
                "sci/search",
                level.version(),
                &encode(&(level, &canonical)),
            ));
            if let Some(source_ir_digest) = input_digest {
                certificates.push(ProofCertificate {
                    signature: signature(level, canonical),
                    source_ir_digest: source_ir_digest.clone(),
                    witnesses: witnesses.clone(),
                });
            }
        }
        Ok(NormalizedFunction {
            fingerprints: SearchFingerprints {
                lexical_pre_alpha: hash("sci/search/lexical-pre-alpha", N1_VERSION, &lexical),
                alpha: hashes.remove(0),
                structural: hashes.remove(0),
                normalized: hashes.remove(0),
            },
            proof_blockers,
            certificates,
        })
    }
}

fn fragment<'a>(function: &FunctionIr, source: &'a str) -> Option<&'a str> {
    source.get(usize::try_from(function.span.start).ok()?..usize::try_from(function.span.end).ok()?)
}

fn blockers(
    module: &ModuleIr,
    function: &FunctionIr,
    text: &str,
    header: &Value,
) -> Vec<ProofBlocker> {
    use ProofBlocker::*;
    let mut list = Vec::new();
    if function
        .unknowns
        .iter()
        .any(|origin| origin.kind == OriginKind::PartialParse)
    {
        list.push(PartialParse);
    }
    let reflective = [
        "eval",
        "exec",
        "locals",
        "globals",
        "vars",
        "dir",
        "__import__",
        "__dict__",
        "__code__",
        "__name__",
        "__qualname__",
        "getattr",
        "setattr",
    ];
    if function
        .unknowns
        .iter()
        .any(|origin| origin.kind == OriginKind::Eval)
        || function.expressions.iter().any(|expr| {
            expr.op != "literal"
                && expr
                    .literal
                    .as_deref()
                    .is_some_and(|name| reflective.contains(&name))
        })
    {
        list.push(Reflection);
    }
    if function
        .external_deps
        .iter()
        .any(|dep| dep.digest.is_none())
        || function
            .blocks
            .iter()
            .flat_map(|block| &block.insts)
            .any(|inst| {
                inst.opcode.starts_with("py.load_")
                    || matches!(inst.opcode.as_str(), "py.call" | "py.import")
            })
    {
        list.push(OpenBinding);
    }
    if !function.assumptions.is_empty() {
        list.push(OpenAssumptions);
    }
    if function.id == 0
        || module
            .functions
            .iter()
            .any(|other| other.id != function.id && function.span.contains(&other.span))
        || !text.starts_with("def ")
    {
        list.push(UnsupportedScope);
    }
    let open_signature = header
        .get(0)
        .and_then(Value::as_array)
        .is_some_and(|tokens| {
            tokens
                .iter()
                .take(tokens.len().saturating_sub(1))
                .any(|token| {
                    token[0] == "punctuation"
                        && matches!(token[1].as_str(), Some("=" | ":" | "->" | "["))
                })
        });
    let decorated = module
        .functions
        .iter()
        .filter(|other| other.id != function.id && other.span.contains(&function.span))
        .any(|parent| {
            let instructions = || parent.blocks.iter().flat_map(|block| &block.insts);
            let definition = instructions()
                .find(|inst| inst.opcode == "py.function.define" && inst.span == function.span);
            definition.is_some_and(|definition| {
                instructions().any(|inst| {
                    inst.opcode == "py.decorator.opaque"
                        && inst.args.get(1) == definition.results.first()
                })
            })
        });
    if open_signature || decorated {
        list.push(OpenBinding);
    }
    if function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .any(|inst| !canonical::supported(inst))
        || function
            .unknowns
            .iter()
            .any(|origin| !matches!(origin.kind, OriginKind::Widening | OriginKind::Join))
    {
        list.push(UnsupportedOperation);
    }
    list.sort_unstable();
    list.dedup();
    list
}

/// Proof input digest: the canonical IR bound to the law registry digest, so
/// a certificate made under one `verdicts.json` never replays under another.
fn source_ir_digest(module: &ModuleIr, laws_digest: &[u8; 32]) -> String {
    let laws: String = laws_digest.iter().map(|b| format!("{b:02x}")).collect();
    hash(
        "sci/proof/input",
        NORM_VERSION,
        &encode(&(module.to_canonical_json().expect("serializable IR"), laws)),
    )
}

fn signature(level: Level, canonical: String) -> ProofSignature {
    ProofSignature {
        level,
        version: level.version(),
        profile: PROOF_PROFILE.into(),
        canonical,
    }
}

/// Normalize under the embedded Docker-verified laws.
pub fn normalize(module: &ModuleIr, id: FnId, source: &str) -> Result<NormalizedFunction, Error> {
    ModuleNormalizer::new(module, source)?.normalize(id)
}

/// Check each supplied step against the current IR state, then compare the
/// replayed canonical bytes. The emitter is never invoked by this verifier.
/// Uses the embedded verified laws.
pub fn verify_witnesses(
    module: &ModuleIr,
    id: FnId,
    source: &str,
    certificate: &ProofCertificate,
) -> Result<ProofSignature, Error> {
    verify_witnesses_with_laws(module, id, source, certificate, laws::embedded_or_empty())
}

/// [`verify_witnesses`] under explicit laws: a witness of a rule `laws` does
/// not authorize, or a certificate bound to another law digest, is rejected.
pub fn verify_witnesses_with_laws(
    module: &ModuleIr,
    id: FnId,
    source: &str,
    certificate: &ProofCertificate,
    laws: &LawSet,
) -> Result<ProofSignature, Error> {
    let function = input(module, id, source)?;
    let text = fragment(function, source).ok_or(Error::SourceMismatch)?;
    let lexical = String::from_utf8(lexical::python(text)).expect("UTF-8 JSON");
    let header = lexical::header(&lexical);
    let reasons = blockers(module, function, text, &header);
    if !reasons.is_empty() {
        return Err(Error::Inadmissible(reasons));
    }
    if certificate.source_ir_digest != source_ir_digest(module, &laws.digest)
        || certificate.signature.version != certificate.signature.level.version()
    {
        return Err(Error::InvalidCertificate);
    }
    if egraph::is_egraph_profile(&certificate.signature.profile).is_some() {
        if certificate.signature.level != Level::N3 {
            return Err(Error::InvalidCertificate);
        }
        egraph::verify_egraph_certificate(
            function,
            &header,
            &certificate.signature.profile,
            &certificate.signature.canonical,
            &certificate.witnesses,
            laws,
        )?;
        return Ok(certificate.signature.clone());
    }
    if certificate.signature.profile != PROOF_PROFILE {
        return Err(Error::InvalidCertificate);
    }
    let mut state = rewrite::State::new(function, rewrite::Gate::new(laws));
    rewrite::replay(
        &mut state,
        certificate.signature.level,
        &certificate.witnesses,
    )?;
    let canonical = canonical::signature(&state, &header, true);
    if canonical != certificate.signature.canonical {
        return Err(Error::InvalidCertificate);
    }
    Ok(certificate.signature.clone())
}

/// Compare checked canonical bytes after independently replaying both inputs.
pub fn verify_equivalence(
    left: (&ModuleIr, FnId, &str, &ProofCertificate),
    right: (&ModuleIr, FnId, &str, &ProofCertificate),
) -> Result<bool, Error> {
    verify_equivalence_with_laws(left, right, laws::embedded_or_empty())
}

/// [`verify_equivalence`] under explicit laws.
pub fn verify_equivalence_with_laws(
    left: (&ModuleIr, FnId, &str, &ProofCertificate),
    right: (&ModuleIr, FnId, &str, &ProofCertificate),
    laws: &LawSet,
) -> Result<bool, Error> {
    Ok(
        verify_witnesses_with_laws(left.0, left.1, left.2, left.3, laws)?
            == verify_witnesses_with_laws(right.0, right.1, right.2, right.3, laws)?,
    )
}
