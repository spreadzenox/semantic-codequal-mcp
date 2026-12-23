use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum Verdict {
    Accepted,
    Conditional(Vec<String>),
    Rejected,
    Unverified,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Cell {
    pub language: String,
    pub runtime: String,
    pub flags: Vec<String>,
    pub law: String,
    pub domain: String,
    pub verdict: Verdict,
    /// Number of probe cases that decided the verdict (0 only when `Unverified`).
    pub cases: u64,
    /// SHA-256 (lowercase hex) of the canonical observations behind the cell.
    pub observations_sha256: String,
    /// First synthetic counterexample, out-of-domain witness or reason.
    pub counterexample: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LawSet {
    pub digest: [u8; 32],
    pub cells: BTreeMap<String, Cell>,
}

/// Authorization requires an exact key and every conditional obligation.
pub fn permits(set: &LawSet, key: &str, proved: &BTreeSet<String>) -> bool {
    match set.cells.get(key).map(|cell| &cell.verdict) {
        Some(Verdict::Accepted) => true,
        Some(Verdict::Conditional(required)) => required.iter().all(|item| proved.contains(item)),
        Some(Verdict::Rejected | Verdict::Unverified) | None => false,
    }
}

/// Cross-language authorization for `family` (a family such as `division` or
/// a finer path such as `division/op/quot`).
///
/// Requires `<lang_a>/<family>`, `<lang_b>/<family>` and the cross cell
/// `cross/<lo>-<hi>/<family>` (profiles in lexicographic order) to permit with
/// every obligation proved. Identical profiles need only their own cell.
pub fn permits_pair(
    set: &LawSet,
    lang_a: &str,
    lang_b: &str,
    family: &str,
    proved: &BTreeSet<String>,
) -> bool {
    let own = |lang: &str| permits(set, &format!("{lang}/{family}"), proved);
    if lang_a == lang_b {
        return own(lang_a);
    }
    let (lo, hi) = if lang_a < lang_b {
        (lang_a, lang_b)
    } else {
        (lang_b, lang_a)
    };
    own(lang_a) && own(lang_b) && permits(set, &format!("cross/{lo}-{hi}/{family}"), proved)
}
