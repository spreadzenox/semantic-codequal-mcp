use crate::{Cell, LawSet, Verdict};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fmt};

const EMBEDDED: &[u8] = include_bytes!("../data/verdicts.json");
const PIN: [u8; 32] = [
    0xba, 0x5b, 0x4d, 0xef, 0x70, 0xb2, 0xe6, 0xb2, 0xd5, 0xc5, 0xec, 0xd0, 0x3c, 0x51, 0xb6, 0x99,
    0x0c, 0xa6, 0x42, 0xf2, 0xf0, 0x7a, 0x40, 0xc5, 0xa7, 0xc8, 0x66, 0xb8, 0x1a, 0xfb, 0x35, 0x1d,
];

#[derive(Debug)]
pub enum ProbeError {
    DigestMismatch,
    Json(serde_json::Error),
    InvalidSchema,
    NonCanonical,
}

impl fmt::Display for ProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DigestMismatch => f.write_str("probe manifest digest mismatch"),
            Self::Json(error) => error.fmt(f),
            Self::InvalidSchema => f.write_str("invalid probe schema or input digest"),
            Self::NonCanonical => f.write_str("noncanonical probe manifest or duplicate keys"),
        }
    }
}

impl std::error::Error for ProbeError {}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    inputs_sha256: String,
    profiles: Vec<String>,
    cells: BTreeMap<String, Cell>,
}

pub fn load_embedded() -> Result<LawSet, ProbeError> {
    load_verified(EMBEDDED, PIN)
}

fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Structural rules beyond serde typing: hex digests, a decisive verdict is
/// backed by at least one case, a conditional verdict names at least one
/// obligation, and each cell's `law` is its own key.
fn valid_cell(key: &str, cell: &Cell) -> bool {
    let decisive = !matches!(cell.verdict, Verdict::Unverified);
    let obligations_ok = match &cell.verdict {
        Verdict::Conditional(required) => {
            !required.is_empty() && required.iter().all(|item| !item.is_empty())
        }
        _ => true,
    };
    is_sha256_hex(&cell.observations_sha256)
        && (!decisive || cell.cases > 0)
        && obligations_ok
        && cell.law == key
        && !cell.language.is_empty()
        && !cell.runtime.is_empty()
}

/// Authenticate the exact bytes before interpreting any verdicts.
pub fn load_verified(bytes: &[u8], expected: [u8; 32]) -> Result<LawSet, ProbeError> {
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    if digest != expected {
        return Err(ProbeError::DigestMismatch);
    }
    let manifest: Manifest = serde_json::from_slice(bytes).map_err(ProbeError::Json)?;
    if manifest.schema != 1
        || !is_sha256_hex(&manifest.inputs_sha256)
        || !manifest
            .cells
            .iter()
            .all(|(key, cell)| valid_cell(key, cell))
    {
        return Err(ProbeError::InvalidSchema);
    }

    // Typed reserialization collapses duplicate map keys and rejects floats in
    // integer fields, so a byte comparison also rejects duplicates, floats,
    // whitespace and unsorted keys. Sort explicitly even with preserve_order.
    let mut canonical = serde_json::to_value(&manifest).map_err(ProbeError::Json)?;
    canonical.sort_all_objects();
    if serde_json::to_vec(&canonical).map_err(ProbeError::Json)? != bytes {
        return Err(ProbeError::NonCanonical);
    }
    Ok(LawSet {
        digest,
        cells: manifest.cells,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{permits, permits_pair, Verdict};
    use std::collections::BTreeSet;

    const OBS: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
    const PROFILES: [&str; 6] = [
        "go",
        "javascript",
        "python",
        "rust-debug",
        "rust-release",
        "typescript",
    ];
    const FAMILIES: [&str; 10] = [
        "alias",
        "chaines",
        "division",
        "division_par_zero",
        "egalite",
        "entiers",
        "exceptions",
        "flottants",
        "nul_et_indefini",
        "tri",
    ];

    fn load_with_matching_pin(json: &str) -> Result<LawSet, ProbeError> {
        load_verified(json.as_bytes(), Sha256::digest(json.as_bytes()).into())
    }

    fn cell(law: &str, verdict: &str, cases: u64) -> String {
        format!(
            r#"{{"cases":{cases},"counterexample":null,"domain":"int","flags":[],"language":"go","law":"{law}","observations_sha256":"{OBS}","runtime":"test","verdict":{verdict}}}"#
        )
    }

    fn fixture(cells: &str) -> String {
        format!(
            r#"{{"cells":{{{cells}}},"inputs_sha256":"{}","profiles":[],"schema":1}}"#,
            "0".repeat(64)
        )
    }

    fn embedded() -> LawSet {
        load_embedded().unwrap()
    }

    #[test]
    fn embedded_pin_and_tamper_detection() {
        let set = embedded();
        assert_eq!(set.digest, PIN);
        assert!(!set.cells.is_empty());
        for index in [0, EMBEDDED.len() / 2, EMBEDDED.len() - 1] {
            let mut tampered = EMBEDDED.to_vec();
            tampered[index] ^= 1;
            assert!(matches!(
                load_verified(&tampered, PIN),
                Err(ProbeError::DigestMismatch)
            ));
        }
        assert!(matches!(
            load_verified(EMBEDDED, [0; 32]),
            Err(ProbeError::DigestMismatch)
        ));
    }

    #[test]
    fn embedded_manifest_is_float_free_and_canonical() {
        fn walk(value: &serde_json::Value) {
            match value {
                serde_json::Value::Number(n) => assert!(n.is_u64(), "non-integer number {n}"),
                serde_json::Value::Array(items) => items.iter().for_each(walk),
                serde_json::Value::Object(map) => map.values().for_each(walk),
                _ => {}
            }
        }
        let value: serde_json::Value = serde_json::from_slice(EMBEDDED).unwrap();
        walk(&value);
        assert!(EMBEDDED.is_ascii());
        assert!(!EMBEDDED.contains(&b'\n'));
        let profiles = value["profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), PROFILES.len());
        for (descriptor, name) in profiles.iter().zip(PROFILES) {
            let descriptor = descriptor.as_str().unwrap();
            assert!(descriptor.starts_with(&format!("{name}=")), "{descriptor}");
            assert!(descriptor.contains("@sha256:"), "{descriptor}");
        }
    }

    #[test]
    fn rejects_invalid_manifests_even_with_matching_pins() {
        let good_cell = cell("a", r#""Accepted""#, 2);
        let json = fixture(&format!(r#""a":{good_cell}"#));
        load_with_matching_pin(&json).unwrap();
        for bad in [
            json.replace(r#""schema":1"#, r#""schema":2"#),
            json.replace(r#""schema":1"#, r#""schema":1.0"#),
            json.replace(r#""schema":1"#, r#""schema":1,"schema":1"#),
            json.replace(r#""profiles":[],"#, ""),
            json.replace(r#""profiles":[]"#, r#""other":0,"profiles":[]"#),
            json.replace(&"0".repeat(64), "bad"),
            json.replace(&"0".repeat(64), &"A".repeat(64)),
            format!("{json}\n"),
            json.replace(r#""cases":2"#, r#""cases":2.0"#),
            json.replace(r#""cases":2"#, r#""cases":-2"#),
            json.replace(r#""cases":2"#, r#""cases":0"#),
            json.replace(r#""cases":2,"#, ""),
            json.replace(r#""counterexample":null,"#, ""),
            json.replace(OBS, &OBS.to_uppercase()),
            json.replace(OBS, &OBS[1..]),
            json.replace(r#""law":"a""#, r#""law":"b""#),
            json.replace(r#""Accepted""#, r#"{"Conditional":[]}"#),
            json.replace(r#""Accepted""#, r#"{"Conditional":[""]}"#),
            json.replace(r#""cases":2,"counterexample""#, r#""counterexample""#)
                .replace(r#""verdict""#, r#""cases":2,"verdict""#),
            json.replace(",", ", "),
            json.replace(r#""flags":[]"#, r#""extra":1,"flags":[]"#),
            json.replace(r#""flags":[]"#, r#""flags":[],"flags":[]"#),
            json.replace(&good_cell, &format!(r#"{good_cell},"a":{good_cell}"#)),
        ] {
            assert_ne!(bad, json);
            assert!(load_with_matching_pin(&bad).is_err(), "{bad}");
        }
        // Unverified cells may carry zero cases.
        let unverified = fixture(&format!(r#""a":{}"#, cell("a", r#""Unverified""#, 0)));
        load_with_matching_pin(&unverified).unwrap();
    }

    #[test]
    fn checks_cells_and_all_obligations() {
        let json = fixture(&format!(r#""a":{}"#, cell("a", r#""Accepted""#, 1)));
        let mut set = load_with_matching_pin(&json).unwrap();
        let mut proved = BTreeSet::new();
        assert!(!permits(&set, "missing", &proved));
        assert!(permits(&set, "a", &proved));
        set.cells.get_mut("a").unwrap().verdict =
            Verdict::Conditional(vec!["x".into(), "y".into()]);
        proved.insert("x".into());
        assert!(!permits(&set, "a", &proved));
        proved.insert("y".into());
        assert!(permits(&set, "a", &proved));
        for verdict in [Verdict::Rejected, Verdict::Unverified] {
            set.cells.get_mut("a").unwrap().verdict = verdict;
            assert!(!permits(&set, "a", &proved));
        }
    }

    #[test]
    fn pair_requires_both_profiles_and_the_cross_cell() {
        let cells = [
            ("go/f", r#""Accepted""#),
            ("python/f", r#"{"Conditional":["p"]}"#),
            ("cross/go-python/f", r#"{"Conditional":["q"]}"#),
            ("rust-debug/f", r#""Accepted""#),
            ("cross/go-rust-debug/f", r#""Rejected""#),
        ]
        .map(|(key, verdict)| format!(r#""{key}":{}"#, cell(key, verdict, 1)));
        let mut sorted = cells.to_vec();
        sorted.sort();
        let set = load_with_matching_pin(&fixture(&sorted.join(","))).unwrap();
        let none = BTreeSet::new();
        let p: BTreeSet<String> = ["p".to_owned()].into();
        let pq: BTreeSet<String> = ["p".to_owned(), "q".to_owned()].into();
        assert!(!permits_pair(&set, "go", "python", "f", &none));
        assert!(!permits_pair(&set, "python", "go", "f", &p));
        assert!(permits_pair(&set, "python", "go", "f", &pq));
        assert!(permits_pair(&set, "go", "python", "f", &pq));
        assert!(!permits_pair(&set, "go", "rust-debug", "f", &pq));
        assert!(!permits_pair(&set, "go", "javascript", "f", &pq));
        assert!(permits_pair(&set, "go", "go", "f", &none));
        assert!(!permits_pair(&set, "python", "python", "f", &none));
        assert!(!permits_pair(&set, "go", "python", "g", &pq));
    }

    #[test]
    fn embedded_covers_every_profile_family_and_pair() {
        let set = embedded();
        for profile in PROFILES {
            for family in FAMILIES {
                let key = format!("{profile}/{family}");
                let cell = set.cells.get(&key).unwrap_or_else(|| panic!("{key}"));
                assert_ne!(cell.verdict, Verdict::Unverified, "{key}");
                assert!(cell.cases > 0, "{key}");
            }
        }
        for (i, a) in PROFILES.iter().enumerate() {
            for b in &PROFILES[i + 1..] {
                for family in FAMILIES {
                    let key = format!("cross/{a}-{b}/{family}");
                    assert!(set.cells.contains_key(&key), "{key}");
                }
            }
        }
        for (key, cell) in &set.cells {
            assert!(valid_cell(key, cell), "{key}");
            if key.starts_with("cross/") {
                assert_eq!(cell.language, "cross", "{key}");
            }
        }
    }

    #[test]
    fn embedded_probes_refute_incompatible_semantics() {
        let set = embedded();
        let none = BTreeSet::new();
        let rejected = |key: &str| set.cells[key].verdict == Verdict::Rejected;
        // Floor (Python) vs truncation (Go/Rust/JS idiom) quotients.
        assert!(rejected("cross/go-python/division"));
        assert!(rejected("cross/javascript-python/division"));
        assert!(!permits_pair(&set, "python", "go", "division", &none));
        // Exact integers vs wrapping vs panicking overflow.
        assert!(rejected("cross/go-python/entiers"));
        assert!(rejected("cross/rust-debug-rust-release/entiers"));
        // UTF-8 bytes vs UTF-16 units vs code points.
        assert!(rejected("cross/javascript-python/chaines"));
        assert!(rejected("cross/go-python/chaines"));
        // None vs undefined vs nil vs empty Option.
        assert!(rejected("cross/javascript-python/nul_et_indefini"));
        assert!(rejected("cross/go-rust-debug/nul_et_indefini"));
        // Same engine: JavaScript and TypeScript agree on integer division.
        assert!(permits_pair(
            &set,
            "typescript",
            "javascript",
            "division",
            &none
        ));
        // Go and Python integer quotients agree only on a restricted domain.
        let quot = "division/op/quot";
        let Verdict::Conditional(required) = &set.cells["cross/go-python/division/op/quot"].verdict
        else {
            panic!("expected a conditional cross verdict");
        };
        assert!(required.contains(&"non-negative-operands".to_owned()));
        assert!(!permits_pair(&set, "go", "python", quot, &none));
        let proved: BTreeSet<String> = required.iter().cloned().collect();
        assert!(permits_pair(&set, "go", "python", quot, &proved));
        // Rust panics on overflow only with overflow checks.
        let add = "entiers/op/add";
        let Verdict::Conditional(debug) =
            &set.cells["rust-debug/entiers/law/wrapping-int64"].verdict
        else {
            panic!("rust-debug wrapping must be conditional on no overflow");
        };
        assert!(debug.contains(&"no-overflow".to_owned()));
        assert_eq!(
            set.cells["rust-release/entiers/law/wrapping-int64"].verdict,
            Verdict::Accepted
        );
        assert!(!permits_pair(
            &set,
            "rust-debug",
            "rust-release",
            add,
            &none
        ));
    }

    /// Mirror of `sci_norm::laws::loop_v3::core_requirements()` plus
    /// `loop_v3::COMPARISONS`: the embedded registry must hold every key with
    /// exactly these obligations so it can replace `python_loop_v3_core()`.
    fn loop_v3_core() -> Vec<(String, Vec<&'static str>)> {
        let common = [
            "iterable-unmutated",
            "single-pass",
            "exceptions-propagate",
            "no-suspension",
        ];
        let with = |extra: &[&'static str]| common.iter().chain(extra).copied().collect();
        let p = |s: &str| format!("python/loop-v3/{s}");
        let mut rows = vec![
            (p("iter/native"), with(&["loop-target-dead-after-exit"])),
            (
                p("seq/map"),
                with(&[
                    "fresh-accumulator",
                    "accumulator-unaliased",
                    "one-insert-per-iteration",
                ]),
            ),
            (
                p("seq/filter"),
                with(&[
                    "fresh-accumulator",
                    "accumulator-unaliased",
                    "one-insert-per-iteration",
                    "test-before-transform",
                ]),
            ),
            (
                p("seq/fold-add"),
                with(&[
                    "accumulator-unaliased",
                    "exact-int-domain",
                    "same-start",
                    "no-inplace-mutation",
                    "no-overflow",
                ]),
            ),
            (
                p("seq/any"),
                with(&["bool-coercion", "short-circuit-step", "empty-false"]),
            ),
            (
                p("seq/all"),
                with(&["bool-coercion", "short-circuit-step", "empty-true"]),
            ),
            (p("callable/lambda"), vec!["closed-callable", "pure-body"]),
            (
                p("callable/generator-expression"),
                vec!["closed-callable", "pure-body", "single-consumption"],
            ),
            (p("rewrite/map-identity"), vec![]),
            (p("rewrite/truth-double-negation"), vec![]),
        ];
        for name in ["all", "any", "filter", "list", "map", "sum"] {
            rows.push((
                p(&format!("builtin/{name}")),
                vec!["builtins-unshadowed", "single-consumption"],
            ));
        }
        for op in [
            "+", "-", "*", "%", "//", "&", "|", "^", "~", "<<", ">>", "<", "<=", ">", ">=", "==",
            "!=",
        ] {
            rows.push((p(&format!("op/py.operator.{op}")), vec![]));
        }
        rows.push((p("op/py.not_operator"), vec![]));
        for name in ["abs", "bool", "chr", "int", "len", "ord", "str"] {
            rows.push((p(&format!("op/py.call/builtins.{name}")), vec![]));
        }
        rows
    }

    #[test]
    fn embedded_matches_the_python_loop_v3_core_contract() {
        let set = embedded();
        let rows = loop_v3_core();
        assert_eq!(rows.len(), 41);
        let all: BTreeSet<String> = rows
            .iter()
            .flat_map(|(_, obligations)| obligations.iter().map(|o| (*o).to_owned()))
            .collect();
        let none = BTreeSet::new();
        for (key, obligations) in &rows {
            let cell = set.cells.get(key).unwrap_or_else(|| panic!("{key}"));
            assert_eq!(cell.language, "python", "{key}");
            assert!(cell.runtime.starts_with("cpython-3.13"), "{key}");
            let expected = if obligations.is_empty() {
                Verdict::Accepted
            } else {
                Verdict::Conditional(obligations.iter().map(|o| (*o).to_owned()).collect())
            };
            assert_eq!(cell.verdict, expected, "{key}");
            assert!(permits(&set, key, &all), "{key}");
            assert_eq!(permits(&set, key, &none), obligations.is_empty(), "{key}");
        }
        assert!(!permits(
            &set,
            "python/loop-v3/op/py.comparison_operator",
            &all
        ));
    }

    #[test]
    fn embedded_norm_rules_require_their_preconditions() {
        let set = embedded();
        let none = BTreeSet::new();
        let norm: Vec<_> = set
            .cells
            .iter()
            .filter(|(key, _)| key.starts_with("python/norm/"))
            .collect();
        assert!(norm.len() >= 50);
        for (key, cell) in norm {
            let Verdict::Conditional(required) = &cell.verdict else {
                panic!("{key}: {:?}", cell.verdict);
            };
            assert!(!permits(&set, key, &none), "{key}");
            let proved: BTreeSet<String> = required.iter().cloned().collect();
            assert!(permits(&set, key, &proved), "{key}");
            if key.starts_with("python/norm/n4/") {
                assert_eq!(required, &vec!["pure-exact-int".to_owned()], "{key}");
            }
        }
        for key in [
            "python/norm/n3/egraph.add-comm",
            "python/norm/n3/egraph.demorgan-and",
            "python/norm/n4/egraph.distributivity-right",
            "python/norm/n3/discard-dead-primitive",
        ] {
            assert!(set.cells.contains_key(key), "{key}");
        }
    }
}
