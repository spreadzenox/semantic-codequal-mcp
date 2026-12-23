use crate::{Error, Result};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::Deserialize;
use std::collections::BTreeSet;

pub const POLICY_FILE: &str = ".sci-gate.toml";
pub const MAX_TIMEOUT_MS: u64 = 10_000;
/// Default budget of repository-wide work (`index_repository`,
/// `find_duplicates`, `scan_repo`). Interactive tools, including `check_diff`
/// and `update_index`, keep the strict `fast_timeout_ms` / `formal_timeout_ms`
/// budgets.
pub const DEFAULT_INDEX_TIMEOUT_MS: u64 = 60_000;
/// Upper bound accepted for `index_timeout_ms` and for an explicit
/// `timeout_ms` passed to a repository-wide tool.
pub const MAX_INDEX_TIMEOUT_MS: u64 = 600_000;
/// Every extension a frontend lowers: Python (IR v1 reference path) and the
/// TypeScript/JavaScript, Go and Rust frontends (IR v2). Minified, bundled
/// and vendored TS/JS files are excluded by the frontend and recorded.
pub const DEFAULT_INCLUDE: [&str; 11] = [
    "**/*.py", "**/*.ts", "**/*.mts", "**/*.cts", "**/*.tsx", "**/*.js", "**/*.mjs", "**/*.cjs",
    "**/*.jsx", "**/*.go", "**/*.rs",
];

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Mode {
    #[default]
    Advisory,
    Enforce,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Unknown {
    #[default]
    Warn,
    Block,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Proof {
    #[serde(rename = "P0_UNKNOWN")]
    Unknown,
    #[serde(rename = "P1_HEURISTIC")]
    Heuristic,
    #[serde(rename = "P2_TESTED")]
    Tested,
    #[serde(rename = "P3_CONDITIONAL")]
    Conditional,
    #[default]
    #[serde(rename = "P4_DEMONSTRATED")]
    Demonstrated,
}

fn default_min_logic_lines() -> usize {
    8
}

fn default_min_branches() -> usize {
    6
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Rule {
    pub enabled: bool,
    pub min_proof_level: Proof,
    pub min_factorizability: f64,
    pub changed_only: bool,
    #[serde(default = "default_min_logic_lines")]
    pub min_logic_lines: usize,
    #[serde(default = "default_min_branches")]
    pub min_branches: usize,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            enabled: true,
            min_proof_level: Proof::Demonstrated,
            min_factorizability: 0.85,
            changed_only: true,
            min_logic_lines: default_min_logic_lines(),
            min_branches: default_min_branches(),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Rules {
    pub duplicate_regression: Rule,
    pub resource_regression: Rule,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Exemption {
    id: String,
    rule: String,
    fingerprint: String,
    path: String,
    owner: String,
    reason: String,
    expires: toml::value::Datetime,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Config {
    version: u32,
    mode: Mode,
    unknown: Unknown,
    include: Vec<String>,
    exclude: Vec<String>,
    pub fast_timeout_ms: u64,
    pub formal_timeout_ms: u64,
    pub index_timeout_ms: u64,
    /// Deepest analysis level a request may use in this repository (0, 1 or
    /// 2): a ceiling on the `depth` argument and on `SCI_DEPTH`.
    pub max_depth: u8,
    pub rules: Rules,
    exemptions: Vec<Exemption>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            mode: Mode::Advisory,
            unknown: Unknown::Warn,
            include: DEFAULT_INCLUDE.iter().map(|g| (*g).into()).collect(),
            exclude: vec![
                "vendor/**".into(),
                "**/.venv/**".into(),
                "**/node_modules/**".into(),
            ],
            fast_timeout_ms: 3000,
            formal_timeout_ms: 10000,
            index_timeout_ms: DEFAULT_INDEX_TIMEOUT_MS,
            max_depth: crate::contract::MAX_DEPTH,
            rules: Rules::default(),
            exemptions: Vec::new(),
        }
    }
}

pub(crate) struct Policy {
    pub config: Config,
    pub digest: String,
    pub selection_digest: String,
    pub head_digest: Option<String>,
    include: GlobSet,
    exclude: GlobSet,
}

impl Policy {
    pub fn load(bytes: Option<&[u8]>) -> Result<Self> {
        let config: Config = bytes
            .map(|bytes| {
                let text = std::str::from_utf8(bytes)
                    .map_err(|_| Error::invalid("policy must be UTF-8"))?;
                toml::from_str(text)
                    .map_err(|error| Error::invalid(format!("invalid repository policy: {error}")))
            })
            .transpose()?
            .unwrap_or_default();
        if config.version != 1
            || !(1..=MAX_TIMEOUT_MS).contains(&config.fast_timeout_ms)
            || !(1..=MAX_TIMEOUT_MS).contains(&config.formal_timeout_ms)
            || !(1..=MAX_INDEX_TIMEOUT_MS).contains(&config.index_timeout_ms)
            || config.max_depth > crate::contract::MAX_DEPTH
            || !(0.0..=1.0).contains(&config.rules.duplicate_regression.min_factorizability)
            || config.rules.duplicate_regression.min_logic_lines < 3
        {
            return Err(Error::invalid(
                "invalid policy version, budget, or factorization threshold",
            ));
        }
        let mut ids = BTreeSet::new();
        for entry in &config.exemptions {
            crate::snapshot::validate_path(&entry.path)?;
            if entry.id.is_empty()
                || !ids.insert(&entry.id)
                || !matches!(
                    entry.rule.as_str(),
                    "duplicate_regression" | "resource_regression"
                )
                || entry.owner.trim().is_empty()
                || entry.reason.trim().is_empty()
                || entry
                    .expires
                    .date
                    .is_none_or(|date| !valid_date(date.year, date.month, date.day))
                || entry.expires.time.is_some()
                || entry.expires.offset.is_some()
                || !entry
                    .fingerprint
                    .split_once(':')
                    .is_some_and(|(algorithm, hex)| {
                        matches!(algorithm, "blake3" | "sha256")
                            && hex.len() == 64
                            && hex
                                .bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    })
            {
                return Err(Error::invalid(format!("invalid exemption {:?}", entry.id)));
            }
        }
        let include = globs(&config.include)?;
        let exclude = globs(&config.exclude)?;
        let selection_digest = crate::digest(&(&config.include, &config.exclude));
        Ok(Self {
            config,
            include,
            exclude,
            selection_digest,
            head_digest: None,
            digest: sci_store::content_digest(bytes.unwrap_or(b"sci/default-policy/1")),
        })
    }

    pub fn selects(&self, path: &str) -> bool {
        self.include.is_match(path) && !self.exclude.is_match(path)
    }

    pub fn blocking(&self, verdict: &str) -> bool {
        self.config.mode == Mode::Enforce
            && (verdict == "FAIL"
                || verdict == "UNKNOWN" && matches!(self.config.unknown, Unknown::Block))
    }

    pub fn exempt(&self, rule: &str, fingerprint: &str, path: &str, today: &str) -> Option<&str> {
        self.config
            .exemptions
            .iter()
            .find(|entry| {
                entry.rule == rule
                    && entry.fingerprint == fingerprint
                    && crate::snapshot::under(path, &entry.path)
                    && entry.expires.to_string().as_str() >= today
            })
            .map(|entry| entry.id.as_str())
    }
}

fn globs(patterns: &[String]) -> Result<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        crate::snapshot::validate_path(pattern)?;
        let glob = GlobBuilder::new(pattern)
            .literal_separator(true)
            .backslash_escape(false)
            .build()
            .map_err(|error| Error::invalid(error.to_string()))?;
        builder.add(glob);
    }
    builder
        .build()
        .map_err(|error| Error::invalid(error.to_string()))
}

fn valid_date(year: u16, month: u8, day: u8) -> bool {
    let days = match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };
    (1..=days).contains(&day)
}

pub(crate) fn today() -> String {
    // Convert days since the Unix epoch to a proleptic Gregorian UTC date.
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        / 86400
        + 719468;
    let era = days.div_euclid(146097);
    let day = days.rem_euclid(146097);
    let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let ordinal = day - (365 * year + year / 4 - year / 100);
    let month = (5 * ordinal + 2) / 153;
    let day = ordinal - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}
