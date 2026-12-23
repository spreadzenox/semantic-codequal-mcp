//! Shared authorization registry backed by the Docker-verified sci-probes
//! `verdicts.json`, authenticated against its pinned SHA-256 before any cell
//! is interpreted. Authorization alone does not establish a proof.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LawVerdict {
    Accepted,
    Conditional(Vec<String>),
    Rejected,
    Unverified,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LawCell {
    pub language: String,
    pub runtime: String,
    pub flags: Vec<String>,
    pub law: String,
    pub domain: String,
    pub verdict: LawVerdict,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LawSet {
    pub digest: [u8; 32],
    pub cells: BTreeMap<String, LawCell>,
}

impl From<sci_probes::LawSet> for LawSet {
    fn from(set: sci_probes::LawSet) -> Self {
        use sci_probes::Verdict;

        let cells = set
            .cells
            .into_iter()
            .map(|(key, cell)| {
                let verdict = match cell.verdict {
                    Verdict::Accepted => LawVerdict::Accepted,
                    Verdict::Conditional(required) => LawVerdict::Conditional(required),
                    Verdict::Rejected => LawVerdict::Rejected,
                    Verdict::Unverified => LawVerdict::Unverified,
                };
                (
                    key,
                    LawCell {
                        language: cell.language,
                        runtime: cell.runtime,
                        flags: cell.flags,
                        law: cell.law,
                        domain: cell.domain,
                        verdict,
                    },
                )
            })
            .collect();
        Self::from_cells(set.digest, cells)
    }
}

/// Process-wide copy of the authenticated embedded registry. `None` means the
/// pinned bytes failed authentication: every caller then fails closed.
fn embedded_cache() -> Option<&'static LawSet> {
    static CACHE: OnceLock<Option<LawSet>> = OnceLock::new();
    CACHE
        .get_or_init(|| sci_probes::load_embedded().ok().map(Into::into))
        .as_ref()
}

/// The embedded verified registry, or [`LawSet::empty`] when it cannot be
/// authenticated. Used by every entry point without an explicit `LawSet`.
pub(crate) fn embedded_or_empty() -> &'static LawSet {
    static EMPTY: OnceLock<LawSet> = OnceLock::new();
    embedded_cache().unwrap_or_else(|| EMPTY.get_or_init(LawSet::empty))
}

impl LawSet {
    /// Deny all laws until explicit verdicts are supplied.
    pub fn empty() -> Self {
        Self::default()
    }

    /// The Docker-verified registry compiled into `sci-probes`, authenticated
    /// against its pinned SHA-256 (cached after the first successful load).
    pub fn embedded() -> Result<Self, sci_probes::ProbeError> {
        match embedded_cache() {
            Some(set) => Ok(set.clone()),
            None => sci_probes::load_embedded().map(Into::into),
        }
    }

    /// Authenticate `bytes` against `expected` (SHA-256) and parse them as a
    /// canonical probe manifest. Any flipped byte fails with `DigestMismatch`.
    pub fn load_verified(bytes: &[u8], expected: [u8; 32]) -> Result<Self, sci_probes::ProbeError> {
        sci_probes::load_verified(bytes, expected).map(Into::into)
    }

    /// Cross-language authorization of `family` (for example
    /// `entiers/op/add`): `<lang_a>/<family>`, `<lang_b>/<family>` and, for
    /// distinct profiles, `cross/<lo>-<hi>/<family>` must all permit with
    /// every obligation in `proved`. Mirrors `sci_probes::permits_pair`.
    pub fn permits_pair(
        &self,
        lang_a: &str,
        lang_b: &str,
        family: &str,
        proved: &BTreeSet<String>,
    ) -> bool {
        let own = |lang: &str| self.permits(&format!("{lang}/{family}"), proved);
        if lang_a == lang_b {
            return own(lang_a);
        }
        let (lo, hi) = if lang_a < lang_b {
            (lang_a, lang_b)
        } else {
            (lang_b, lang_a)
        };
        own(lang_a) && own(lang_b) && self.permits(&format!("cross/{lo}-{hi}/{family}"), proved)
    }

    /// Lowercase hex of [`LawSet::digest`], for cache keys and certificates.
    pub fn digest_hex(&self) -> String {
        self.digest.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The caller is responsible for authenticating the cells and digest.
    pub fn from_cells(digest: [u8; 32], cells: BTreeMap<String, LawCell>) -> Self {
        Self { digest, cells }
    }

    /// Require an exact cell key and proofs of all its obligations.
    pub fn permits(&self, key: &str, proved: &BTreeSet<String>) -> bool {
        match self.cells.get(key).map(|cell| &cell.verdict) {
            Some(LawVerdict::Accepted) => true,
            Some(LawVerdict::Conditional(required)) => required
                .iter()
                .all(|obligation| proved.contains(obligation)),
            Some(LawVerdict::Rejected | LawVerdict::Unverified) | None => false,
        }
    }
}

/// Exact law keys and proof obligations checked by the `loop-v3` lifter.
///
/// Idiom laws are `Conditional`: the lifter establishes each obligation on the
/// original CFG before asking [`LawSet::permits`]. Operation, builtin-callback
/// and rewrite laws are plain assumptions about CPython on native builtin
/// values (no dunder overloads, no rebinding of `builtins`); V3-3 `sci-probes`
/// replaces them with Docker-verified verdicts under the same keys.
pub mod loop_v3 {
    /// Native finite iteration of an iterable that the region never mutates.
    pub const ITER_NATIVE: &str = "python/loop-v3/iter/native";
    /// Fresh empty list plus exactly one `append` (or list-comprehension
    /// insert, or `yield` in a generator body) per iteration: `MAP(f, X)`.
    pub const SEQ_MAP: &str = "python/loop-v3/seq/map";
    /// Guarded insertion: `FILTER(p, X)` or `MAP(f, FILTER(p, X))`.
    pub const SEQ_FILTER: &str = "python/loop-v3/seq/filter";
    /// `a = z; a += f(x)`: left `FOLD_ADD(z, MAP(f, X))` over exact integers.
    pub const SEQ_FOLD_ADD: &str = "python/loop-v3/seq/fold-add";
    /// `if p(x): return True` then `return False`: `ANY(MAP(p, X))`.
    pub const SEQ_ANY: &str = "python/loop-v3/seq/any";
    /// `if not p(x): return False` then `return True`: `ALL(MAP(p, X))`.
    pub const SEQ_ALL: &str = "python/loop-v3/seq/all";
    /// Builtin consumers and producers: `list`, `map`, `filter`, `sum`, `any`, `all`.
    pub const BUILTIN_PREFIX: &str = "python/loop-v3/builtin/";
    /// A closed one-parameter lambda inlined as a callback.
    pub const CALLABLE_LAMBDA: &str = "python/loop-v3/callable/lambda";
    /// A generator expression consumed exactly once by a builtin.
    pub const CALLABLE_GENERATOR: &str = "python/loop-v3/callable/generator-expression";
    /// Pure operations inside terms: `python/loop-v3/op/<opcode>`.
    pub const OP_PREFIX: &str = "python/loop-v3/op/";
    /// `MAP(x -> x, S)` is `S` wherever a consumer reads `S` element-wise.
    pub const REWRITE_MAP_IDENTITY: &str = "python/loop-v3/rewrite/map-identity";
    /// `not not p` and `bool(p)` coincide with `p` under a truth test.
    pub const REWRITE_TRUTH_DOUBLE_NEGATION: &str = "python/loop-v3/rewrite/truth-double-negation";

    /// Opcodes whose `OP_PREFIX` law the lifter may check.
    pub const PURE_OPCODES: [&str; 12] = [
        "py.operator.+",
        "py.operator.-",
        "py.operator.*",
        "py.operator.%",
        "py.operator.//",
        "py.operator.&",
        "py.operator.|",
        "py.operator.^",
        "py.operator.~",
        "py.operator.<<",
        "py.operator.>>",
        "py.not_operator",
    ];
    /// Binary operators recovered from source. An unspecialized
    /// py.comparison_operator carries too little information to authorize.
    pub const COMPARISONS: [&str; 6] = [
        "py.operator.<",
        "py.operator.<=",
        "py.operator.>",
        "py.operator.>=",
        "py.operator.==",
        "py.operator.!=",
    ];
    /// Additional input contract for a single sequence of exact integers.
    pub const INTEGER_ELEMENTS: &str = "python/loop-v3/domain/integer-elements";

    /// Builtin callbacks: their law key is `OP_PREFIX` + `py.call/builtins.<name>`.
    pub const PURE_BUILTINS: [&str; 7] = ["abs", "bool", "chr", "int", "len", "ord", "str"];
    /// Builtins recognised as sequence producers or consumers.
    pub const SEQUENCE_BUILTINS: [&str; 6] = ["all", "any", "filter", "list", "map", "sum"];

    pub const OB_ITERABLE_UNMUTATED: &str = "iterable-unmutated";
    pub const OB_SINGLE_PASS: &str = "single-pass";
    pub const OB_EXCEPTIONS_PROPAGATE: &str = "exceptions-propagate";
    pub const OB_NO_SUSPENSION: &str = "no-suspension";
    pub const OB_TARGET_DEAD: &str = "loop-target-dead-after-exit";
    pub const OB_FRESH_ACCUMULATOR: &str = "fresh-accumulator";
    pub const OB_ACCUMULATOR_UNALIASED: &str = "accumulator-unaliased";
    pub const OB_ONE_INSERT: &str = "one-insert-per-iteration";
    pub const OB_TEST_BEFORE_TRANSFORM: &str = "test-before-transform";
    pub const OB_EXACT_INT: &str = "exact-int-domain";
    pub const OB_SAME_START: &str = "same-start";
    pub const OB_NO_INPLACE: &str = "no-inplace-mutation";
    pub const OB_NO_OVERFLOW: &str = "no-overflow";
    pub const OB_BOOL_COERCION: &str = "bool-coercion";
    pub const OB_SHORT_CIRCUIT: &str = "short-circuit-step";
    pub const OB_EMPTY_FALSE: &str = "empty-false";
    pub const OB_EMPTY_TRUE: &str = "empty-true";
    pub const OB_BUILTINS_UNSHADOWED: &str = "builtins-unshadowed";
    pub const OB_SINGLE_CONSUMPTION: &str = "single-consumption";
    pub const OB_CLOSED_CALLABLE: &str = "closed-callable";
    pub const OB_PURE_BODY: &str = "pure-body";

    /// Builtin law key for `name`.
    pub fn builtin(name: &str) -> String {
        format!("{BUILTIN_PREFIX}{name}")
    }

    /// Operation law key for `opcode`.
    pub fn op(opcode: &str) -> String {
        format!("{OP_PREFIX}{opcode}")
    }

    /// Every key with the obligations the core registry demands for it.
    pub fn core_requirements() -> Vec<(String, Vec<&'static str>)> {
        let common = [
            OB_ITERABLE_UNMUTATED,
            OB_SINGLE_PASS,
            OB_EXCEPTIONS_PROPAGATE,
            OB_NO_SUSPENSION,
        ];
        let with = |extra: &[&'static str]| -> Vec<&'static str> {
            common.iter().chain(extra).copied().collect()
        };
        let mut rows = vec![
            (ITER_NATIVE.to_owned(), with(&[OB_TARGET_DEAD])),
            (
                SEQ_MAP.to_owned(),
                with(&[
                    OB_FRESH_ACCUMULATOR,
                    OB_ACCUMULATOR_UNALIASED,
                    OB_ONE_INSERT,
                ]),
            ),
            (
                SEQ_FILTER.to_owned(),
                with(&[
                    OB_FRESH_ACCUMULATOR,
                    OB_ACCUMULATOR_UNALIASED,
                    OB_ONE_INSERT,
                    OB_TEST_BEFORE_TRANSFORM,
                ]),
            ),
            (
                SEQ_FOLD_ADD.to_owned(),
                with(&[
                    OB_ACCUMULATOR_UNALIASED,
                    OB_EXACT_INT,
                    OB_SAME_START,
                    OB_NO_INPLACE,
                    OB_NO_OVERFLOW,
                ]),
            ),
            (
                SEQ_ANY.to_owned(),
                with(&[OB_BOOL_COERCION, OB_SHORT_CIRCUIT, OB_EMPTY_FALSE]),
            ),
            (
                SEQ_ALL.to_owned(),
                with(&[OB_BOOL_COERCION, OB_SHORT_CIRCUIT, OB_EMPTY_TRUE]),
            ),
            (
                CALLABLE_LAMBDA.to_owned(),
                vec![OB_CLOSED_CALLABLE, OB_PURE_BODY],
            ),
            (
                CALLABLE_GENERATOR.to_owned(),
                vec![OB_CLOSED_CALLABLE, OB_PURE_BODY, OB_SINGLE_CONSUMPTION],
            ),
            (REWRITE_MAP_IDENTITY.to_owned(), vec![]),
            (REWRITE_TRUTH_DOUBLE_NEGATION.to_owned(), vec![]),
        ];
        for name in SEQUENCE_BUILTINS {
            rows.push((
                builtin(name),
                vec![OB_BUILTINS_UNSHADOWED, OB_SINGLE_CONSUMPTION],
            ));
        }
        for opcode in PURE_OPCODES {
            rows.push((op(opcode), vec![]));
        }
        for name in PURE_BUILTINS {
            rows.push((op(&format!("py.call/builtins.{name}")), vec![]));
        }
        rows
    }
}

impl LawSet {
    /// Specialize a profile for a caller supplying an exact integer element
    /// contract. The caller must check that every binder ranges over that input.
    /// No operation or rewrite is enabled by this specialization.
    pub fn with_integer_elements(&self) -> Self {
        let mut profile = self.clone();
        let key = loop_v3::INTEGER_ELEMENTS;
        if !profile.cells.contains_key(key) {
            profile.cells.insert(
                key.into(),
                LawCell {
                    language: "python".into(),
                    runtime: "caller-contract".into(),
                    flags: vec![],
                    law: key.into(),
                    domain: "exact-int-elements".into(),
                    verdict: LawVerdict::Accepted,
                },
            );
            let mut hash = blake3::Hasher::new_derive_key(key);
            hash.update(&self.digest);
            profile.digest = *hash.finalize().as_bytes();
        }
        profile
    }

    /// The pure-Python `loop-v3` laws, taken from the Docker-verified
    /// embedded registry (CPython 3.13 on native builtin values). Every key of
    /// [`loop_v3::core_requirements`] and [`loop_v3::COMPARISONS`] is present
    /// there with exactly the obligations the lifter proves on the CFG. Fails
    /// closed to [`LawSet::empty`] if the pinned registry cannot be
    /// authenticated. The digest is the registry's SHA-256, so any change to
    /// `verdicts.json` changes every proof key derived from it.
    pub fn python_loop_v3_core() -> Self {
        Self::embedded().unwrap_or_default()
    }
}

/// Probe keys gating the `sci-norm` N3/N4 rewrite and e-graph rules.
///
/// Every `python/norm/*` cell of `verdicts.json` is `Conditional` on purity
/// obligations. A rule may fire only if its cell permits under the
/// obligations its own matcher establishes (exact `builtins.int`/`bool`
/// operands, no effects, an exactly empty raise set).
pub mod norm {
    use super::LawSet;
    use std::collections::BTreeSet;

    pub const OB_PURE_EXACT_INT: &str = "pure-exact-int";
    pub const OB_PURE_EXACT_BOOL: &str = "pure-exact-bool";
    pub const OB_PURE_EXACT_OPERANDS: &str = "pure-exact-operands";
    pub const OB_NO_RAISES: &str = "no-raises";

    /// Constant folding; also the base cell for the CFG-only N3 rules
    /// (`remove-infeasible-branch`, `forward-reachable-phi`,
    /// `bypass-empty-block`, `join-linear-block`) that have no dedicated
    /// probe cell, and for the e-graph's `n3.egraph.fold-const`.
    pub const FOLD_PRIMITIVE: &str = "python/norm/n3/fold-primitive";
    pub const PROPAGATE_INTERVAL: &str = "python/norm/n3/propagate-integer-interval";
    pub const COMMUTE: &str = "python/norm/n3/commute-integer-operands";
    pub const DISCARD: &str = "python/norm/n3/discard-dead-primitive";

    /// Probe key for a rewrite or e-graph rule id (`n3.fold-primitive`,
    /// `n3.egraph.add-comm`, `n4.egraph.sub-self`, ...). `None` for rules that
    /// are not N3/N4 (such as `n2.order-independent`).
    pub fn law_key(rule_id: &str) -> Option<String> {
        Some(match rule_id {
            "n3.fold-primitive"
            | "n3.egraph.fold-const"
            | "n3.remove-infeasible-branch"
            | "n3.forward-reachable-phi"
            | "n3.bypass-empty-block"
            | "n3.join-linear-block" => FOLD_PRIMITIVE.to_owned(),
            "n3.propagate-integer-interval" => PROPAGATE_INTERVAL.to_owned(),
            "n3.commute-integer-operands" => COMMUTE.to_owned(),
            "n3.discard-dead-primitive" => DISCARD.to_owned(),
            _ => {
                if let Some(rest) = rule_id.strip_prefix("n3.egraph.") {
                    format!("python/norm/n3/egraph.{rest}")
                } else {
                    let rest = rule_id.strip_prefix("n4.egraph.")?;
                    format!("python/norm/n4/egraph.{rest}")
                }
            }
        })
    }

    /// Obligations established by a rule's matcher before it may fire.
    /// Python `bool` is a subclass of `int`, so an exact bool constant is an
    /// exact integer for the purposes of `pure-exact-int`.
    pub fn established(rule_id: &str) -> BTreeSet<String> {
        let list: &[&str] = match rule_id {
            "n3.propagate-integer-interval" | "n3.commute-integer-operands" => {
                &[OB_PURE_EXACT_INT, OB_NO_RAISES]
            }
            "n3.fold-primitive"
            | "n3.discard-dead-primitive"
            | "n3.remove-infeasible-branch"
            | "n3.forward-reachable-phi"
            | "n3.bypass-empty-block"
            | "n3.join-linear-block" => &[OB_PURE_EXACT_INT, OB_PURE_EXACT_BOOL, OB_NO_RAISES],
            // The e-graph admits only pure, exactly typed int/bool terms
            // without effects or raises.
            _ if rule_id.starts_with("n3.egraph.") || rule_id.starts_with("n4.egraph.") => &[
                OB_PURE_EXACT_INT,
                OB_PURE_EXACT_BOOL,
                OB_PURE_EXACT_OPERANDS,
                OB_NO_RAISES,
            ],
            _ => &[],
        };
        list.iter().map(|item| (*item).to_owned()).collect()
    }

    /// Whether `laws` authorizes the rule under the obligations its matcher
    /// establishes. Unknown rule ids are never authorized.
    pub fn permits_rule(laws: &LawSet, rule_id: &str) -> bool {
        law_key(rule_id).is_some_and(|key| laws.permits(&key, &established(rule_id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_registry_denies_all() {
        let laws = LawSet::empty();
        assert!(laws.cells.is_empty());
        for key in ["", "map", "python/3.12/division"] {
            assert!(!laws.permits(key, &BTreeSet::from([key.into()])));
        }
    }

    #[test]
    fn only_explicit_verdicts_with_complete_proofs_permit() {
        let cells = [
            ("add", LawVerdict::Accepted),
            (
                "div",
                LawVerdict::Conditional(vec!["exact".into(), "nonzero".into()]),
            ),
            ("sort", LawVerdict::Rejected),
            ("alias", LawVerdict::Unverified),
        ]
        .into_iter()
        .map(|(law, verdict)| {
            (
                law.to_owned(),
                LawCell {
                    language: "python".into(),
                    runtime: "3.12".into(),
                    flags: vec![],
                    law: law.into(),
                    domain: "int".into(),
                    verdict,
                },
            )
        })
        .collect();
        let laws = LawSet::from_cells([1; 32], cells);
        let mut proved = BTreeSet::new();
        assert!(laws.permits("add", &proved));
        assert!(!laws.permits("div", &proved));
        proved.insert("exact".into());
        assert!(!laws.permits("div", &proved));
        proved.insert("nonzero".into());
        assert!(laws.permits("div", &proved));
        for key in ["sort", "alias", "unknown", "ADD"] {
            assert!(!laws.permits(key, &proved));
        }
    }

    #[test]
    fn loop_v3_core_is_explicit_and_conditional() {
        let core = LawSet::python_loop_v3_core();
        assert_ne!(core.digest, [0; 32]);
        assert_eq!(core, LawSet::python_loop_v3_core());
        let none = BTreeSet::new();
        assert!(!core.permits(loop_v3::SEQ_MAP, &none));
        assert!(!core.permits(loop_v3::SEQ_FOLD_ADD, &none));
        assert!(core.permits(&loop_v3::op("py.operator.+"), &none));
        assert!(!core.permits(&loop_v3::op("py.comparison_operator"), &none));
        let all: BTreeSet<String> = loop_v3::core_requirements()
            .into_iter()
            .flat_map(|(_, obligations)| obligations)
            .map(str::to_owned)
            .collect();
        for (key, _) in loop_v3::core_requirements() {
            assert!(core.permits(&key, &all), "{key}");
            assert!(!LawSet::empty().permits(&key, &all), "{key}");
        }
    }
}
