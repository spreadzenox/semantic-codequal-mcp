//! Declarative v3 catalog: strict schema, closed expression grammar, typed bindings and
//! predicates, conjunctive version ranges and three-state resolution. No code is evaluated.
use super::expr::{self, Domain};
use super::{Bound, Cause, Cost6, Expr, SymbolId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

const EMBEDDED: &[(&str, &str)] = &[
    (
        "database_sql.toml",
        include_str!("../../catalog/database_sql.toml"),
    ),
    (
        "ecmascript.toml",
        include_str!("../../catalog/ecmascript.toml"),
    ),
    ("go.toml", include_str!("../../catalog/go.toml")),
    ("http.toml", include_str!("../../catalog/http.toml")),
    ("numpy.toml", include_str!("../../catalog/numpy.toml")),
    ("pandas.toml", include_str!("../../catalog/pandas.toml")),
    ("polars.toml", include_str!("../../catalog/polars.toml")),
    ("prisma.toml", include_str!("../../catalog/prisma.toml")),
    ("psycopg2.toml", include_str!("../../catalog/psycopg2.toml")),
    (
        "python312.toml",
        include_str!("../../catalog/python312.toml"),
    ),
    ("rust.toml", include_str!("../../catalog/rust.toml")),
    (
        "sqlalchemy.toml",
        include_str!("../../catalog/sqlalchemy.toml"),
    ),
    ("typeorm.toml", include_str!("../../catalog/typeorm.toml")),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogFile {
    pub schema: u16,
    pub language: String,
    pub package: String,
    pub versions: String,
    pub entry: Vec<CatalogEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogEntry {
    pub id: String,
    pub symbol: String,
    pub receiver: String,
    pub bind: BTreeMap<String, String>,
    pub source: String,
    pub preconditions: Vec<String>,
    pub kind: CatalogKind,
    pub result: ResultKind,
    pub retained: String,
    pub cost: CostText6,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostText6 {
    pub cpu_ops: String,
    pub peak_ram_bytes: String,
    pub alloc_volume_bytes: String,
    pub db_roundtrips: String,
    pub http_roundtrips: String,
    pub sql_rows_scanned: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CatalogKind {
    Upper,
    Estimate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResultKind {
    Scalar,
    Materialized,
    View,
    Stream,
    Plan,
    Effect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogV3 {
    pub files: BTreeMap<String, CatalogFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogError(pub String);

impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for CatalogError {}

impl CatalogV3 {
    /// Hash parsed content in filename and entry ID order, independent of TOML formatting.
    pub fn sha256(&self) -> String {
        let mut files = self.files.clone();
        for file in files.values_mut() {
            file.entry.sort_by(|a, b| a.id.cmp(&b.id));
        }
        let bytes = serde_json::to_vec(&files).expect("catalog contains only string keys");
        format!("{:x}", Sha256::digest(bytes))
    }
}

fn parse_embedded() -> Result<CatalogV3, CatalogError> {
    CatalogV3::from_toml_files(EMBEDDED)
}

pub fn load_embedded() -> Result<&'static CatalogV3, &'static CatalogError> {
    static CATALOG: OnceLock<Result<CatalogV3, CatalogError>> = OnceLock::new();
    CATALOG.get_or_init(parse_embedded).as_ref()
}

fn err(context: &str, message: impl std::fmt::Display) -> CatalogError {
    CatalogError(format!("{context}: {message}"))
}

const RESERVED: [&str; 3] = ["max", "log2", "unknown"];

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_dotted(text: &str) -> bool {
    !text.is_empty() && text.split('.').all(is_identifier)
}

// ---------------------------------------------------------------------------
// Versions.

/// Numeric `MAJOR.MINOR.PATCH`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Version(pub u64, pub u64, pub u64);

impl Version {
    pub fn parse(text: &str) -> Result<Version, CatalogError> {
        let parts: Vec<&str> = text.trim().split('.').collect();
        let [a, b, c] = parts.as_slice() else {
            return Err(err(text, "version must be MAJOR.MINOR.PATCH"));
        };
        let num = |p: &str| {
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return Err(err(text, "version parts must be decimal integers"));
            }
            p.parse::<u64>().map_err(|e| err(text, e))
        };
        Ok(Version(num(a)?, num(b)?, num(c)?))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VersionOp {
    Ge,
    Gt,
    Le,
    Lt,
    Eq,
}

/// Conjunction of numeric comparisons such as `>=3.12.0,<3.13.0`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionReq(Vec<(VersionOp, Version)>);

impl VersionReq {
    pub fn parse(text: &str) -> Result<VersionReq, CatalogError> {
        let mut out = Vec::new();
        for part in text.split(',') {
            let part = part.trim();
            let (op, rest) = [
                (">=", VersionOp::Ge),
                ("<=", VersionOp::Le),
                ("==", VersionOp::Eq),
                (">", VersionOp::Gt),
                ("<", VersionOp::Lt),
                ("=", VersionOp::Eq),
            ]
            .iter()
            .find_map(|(p, op)| part.strip_prefix(p).map(|r| (*op, r)))
            .ok_or_else(|| err(text, "each version constraint needs an operator"))?;
            out.push((op, Version::parse(rest)?));
        }
        Ok(VersionReq(out))
    }
    pub fn matches(&self, v: &Version) -> bool {
        self.0.iter().all(|(op, bound)| match op {
            VersionOp::Ge => v >= bound,
            VersionOp::Gt => v > bound,
            VersionOp::Le => v <= bound,
            VersionOp::Lt => v < bound,
            VersionOp::Eq => v == bound,
        })
    }
}

// ---------------------------------------------------------------------------
// Bindings and predicates.

/// Allowed size bindings.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Binding {
    Len(u32),
    Rows(u32),
    Cols(u32),
    Width(u32),
    Kw(String),
    ResultRows,
    PayloadBytes,
    TripCount,
}

fn parse_call(text: &str) -> Option<(&str, Vec<&str>)> {
    let open = text.find('(')?;
    let inner = text.strip_suffix(')')?.get(open + 1..)?;
    let args = if inner.trim().is_empty() {
        Vec::new()
    } else {
        inner.split(',').map(str::trim).collect()
    };
    Some((text[..open].trim(), args))
}

fn parse_arg_slot(text: &str) -> Option<u32> {
    let digits = text.strip_prefix("arg")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

impl Binding {
    pub fn parse(text: &str) -> Result<Binding, CatalogError> {
        let text = text.trim();
        match text {
            "result_rows" => return Ok(Binding::ResultRows),
            "payload_bytes" => return Ok(Binding::PayloadBytes),
            "trip_count" => return Ok(Binding::TripCount),
            _ => {}
        }
        let Some((name, args)) = parse_call(text) else {
            return Err(err(text, "unsupported binding"));
        };
        let [arg] = args.as_slice() else {
            return Err(err(text, "binding takes exactly one argument"));
        };
        if name == "kw" {
            return if is_identifier(arg) {
                Ok(Binding::Kw(arg.to_string()))
            } else {
                Err(err(text, "kw() needs an identifier"))
            };
        }
        let slot = parse_arg_slot(arg).ok_or_else(|| err(text, "expected argN"))?;
        match name {
            "len" => Ok(Binding::Len(slot)),
            "rows" => Ok(Binding::Rows(slot)),
            "cols" => Ok(Binding::Cols(slot)),
            "width" => Ok(Binding::Width(slot)),
            _ => Err(err(text, "unsupported binding")),
        }
    }
}

impl std::fmt::Display for Binding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Binding::Len(n) => write!(f, "len(arg{n})"),
            Binding::Rows(n) => write!(f, "rows(arg{n})"),
            Binding::Cols(n) => write!(f, "cols(arg{n})"),
            Binding::Width(n) => write!(f, "width(arg{n})"),
            Binding::Kw(k) => write!(f, "kw({k})"),
            Binding::ResultRows => f.write_str("result_rows"),
            Binding::PayloadBytes => f.write_str("payload_bytes"),
            Binding::TripCount => f.write_str("trip_count"),
        }
    }
}

/// Allowed typed preconditions.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Predicate {
    TargetExact,
    ExactType { slot: String, ty: String },
    Le { var: String, k: i128 },
    Gt { var: String, k: i128 },
    Flag { name: String, value: bool },
    CachedSmallInt,
    NoRetry,
    PureCallback,
    BoundedPayload,
}

impl Predicate {
    pub fn parse(text: &str, bound: &BTreeSet<String>) -> Result<Predicate, CatalogError> {
        let text = text.trim();
        match text {
            "target_exact" => return Ok(Predicate::TargetExact),
            "cached_small_int" => return Ok(Predicate::CachedSmallInt),
            "no_retry" => return Ok(Predicate::NoRetry),
            "pure_callback" => return Ok(Predicate::PureCallback),
            "bounded_payload" => return Ok(Predicate::BoundedPayload),
            _ => {}
        }
        let Some((name, args)) = parse_call(text) else {
            return Err(err(text, "unsupported precondition"));
        };
        let [a, b] = args.as_slice() else {
            return Err(err(text, "precondition takes two arguments"));
        };
        let int = |s: &str| -> Result<i128, CatalogError> {
            let digits = s.strip_prefix('-').unwrap_or(s);
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(err(text, "expected a decimal integer"));
            }
            s.parse().map_err(|e| err(text, e))
        };
        let var = |s: &str| -> Result<String, CatalogError> {
            if bound.contains(s) {
                Ok(s.to_string())
            } else {
                Err(err(text, format!("unbound variable {s}")))
            }
        };
        match name {
            "exact_type" => {
                if (parse_arg_slot(a).is_none() && *a != "receiver") || !is_dotted(b) {
                    return Err(err(text, "exact_type(argN|receiver, dotted.type)"));
                }
                Ok(Predicate::ExactType {
                    slot: a.to_string(),
                    ty: b.to_string(),
                })
            }
            "le" => Ok(Predicate::Le {
                var: var(a)?,
                k: int(b)?,
            }),
            "gt" => Ok(Predicate::Gt {
                var: var(a)?,
                k: int(b)?,
            }),
            "flag" => {
                let value = match *b {
                    "true" => true,
                    "false" => false,
                    _ => return Err(err(text, "flag value must be true or false")),
                };
                if !is_identifier(a) {
                    return Err(err(text, "flag name must be an identifier"));
                }
                Ok(Predicate::Flag {
                    name: a.to_string(),
                    value,
                })
            }
            _ => Err(err(text, "unsupported precondition")),
        }
    }

    fn nullary_name(&self) -> Option<&'static str> {
        Some(match self {
            Predicate::CachedSmallInt => "cached_small_int",
            Predicate::NoRetry => "no_retry",
            Predicate::PureCallback => "pure_callback",
            Predicate::BoundedPayload => "bounded_payload",
            _ => return None,
        })
    }
}

// ---------------------------------------------------------------------------
// Closed expression grammar.

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Int(i128),
    Ident(String),
    Sym(char),
}

fn tokenize(text: &str) -> Result<Vec<Tok>, CatalogError> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
                return Err(err(text, "malformed number"));
            }
            out.push(Tok::Int(
                text[start..i]
                    .parse()
                    .map_err(|_| err(text, "integer overflow"))?,
            ));
        } else if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push(Tok::Ident(text[start..i].to_string()));
        } else if "+-*/^(),".contains(c) {
            out.push(Tok::Sym(c));
            i += 1;
        } else {
            return Err(err(text, format!("unexpected character {c:?}")));
        }
    }
    Ok(out)
}

struct Parser<'a> {
    text: &'a str,
    toks: Vec<Tok>,
    pos: usize,
    bound: &'a BTreeSet<String>,
    domain: &'a Domain,
    depth: usize,
}

impl Parser<'_> {
    fn fail(&self, message: impl std::fmt::Display) -> CatalogError {
        err(self.text, message)
    }
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(&Tok::Sym(c)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, c: char) -> Result<(), CatalogError> {
        if self.eat(c) {
            Ok(())
        } else {
            Err(self.fail(format!("expected {c:?}")))
        }
    }
    fn alg(&self, r: Result<Expr, Cause>, what: &str) -> Result<Expr, CatalogError> {
        r.map_err(|cause| self.fail(format!("{what}: {cause:?}")))
    }

    fn sum(&mut self) -> Result<Expr, CatalogError> {
        self.depth += 1;
        if self.depth > expr::MAX_DEPTH {
            return Err(self.fail("expression nested too deeply"));
        }
        let mut acc = self.product()?;
        loop {
            if self.eat('+') {
                let rhs = self.product()?;
                acc = self.alg(expr::add(&acc, &rhs, self.domain), "addition")?;
            } else if self.eat('-') {
                let rhs = self.product()?;
                acc = self.alg(expr::sub(&acc, &rhs, self.domain), "subtraction")?;
            } else {
                break;
            }
        }
        self.depth -= 1;
        Ok(acc)
    }

    fn product(&mut self) -> Result<Expr, CatalogError> {
        let mut acc = self.power()?;
        loop {
            if self.eat('*') {
                let rhs = self.power()?;
                acc = self.alg(expr::mul(&acc, &rhs, self.domain), "product")?;
            } else if self.eat('/') {
                let rhs = self.power()?;
                acc = self.alg(
                    expr::div_monomial(&acc, &rhs, self.domain),
                    "unjustified division (divisor must be a positive monomial proven by gt(x,k>=0))",
                )?;
            } else {
                break;
            }
        }
        Ok(acc)
    }

    fn power(&mut self) -> Result<Expr, CatalogError> {
        let base = self.primary()?;
        if !self.eat('^') {
            return Ok(base);
        }
        let negative = self.eat('-');
        let Some(Tok::Int(k)) = self.peek().cloned() else {
            return Err(self.fail("exponent must be a signed integer"));
        };
        self.pos += 1;
        let k = i32::try_from(k).map_err(|_| self.fail("exponent too large"))?;
        let k = if negative { -k } else { k };
        self.alg(expr::pow(&base, k, self.domain), "power")
    }

    fn primary(&mut self) -> Result<Expr, CatalogError> {
        match self.peek().cloned() {
            Some(Tok::Int(v)) => {
                self.pos += 1;
                Ok(Expr::int(v))
            }
            Some(Tok::Sym('(')) => {
                self.pos += 1;
                let e = self.sum()?;
                self.expect(')')?;
                Ok(e)
            }
            Some(Tok::Ident(name)) => {
                self.pos += 1;
                match name.as_str() {
                    "max" => {
                        self.expect('(')?;
                        if self.eat(')') {
                            return Err(self.fail("empty max()"));
                        }
                        let mut args = vec![self.sum()?];
                        while self.eat(',') {
                            args.push(self.sum()?);
                        }
                        self.expect(')')?;
                        self.alg(expr::max(args, self.domain), "max")
                    }
                    "log2" => {
                        self.expect('(')?;
                        let arg = self.sum()?;
                        self.expect(')')?;
                        self.alg(
                            expr::log2(&arg, self.domain),
                            "log2 argument must be provably positive",
                        )
                    }
                    "unknown" => Err(self.fail("unknown must stand alone")),
                    var if self.bound.contains(var) => Ok(Expr::size(var)),
                    other => Err(self.fail(format!("unbound symbol {other}"))),
                }
            }
            _ => Err(self.fail("expected a term")),
        }
    }
}

/// Parse a cost expression of the closed grammar. `Ok(None)` is the lone `unknown`.
/// Variables must be bound by the entry; division requires a positive monomial in `domain`.
pub fn parse_cost_expr(
    text: &str,
    bound: &BTreeSet<String>,
    domain: &Domain,
) -> Result<Option<Expr>, CatalogError> {
    if text.trim() == "unknown" {
        return Ok(None);
    }
    let toks = tokenize(text)?;
    if toks.is_empty() {
        return Err(err(text, "empty expression"));
    }
    let mut parser = Parser {
        text,
        toks,
        pos: 0,
        bound,
        domain,
        depth: 0,
    };
    let e = parser.sum()?;
    if parser.pos != parser.toks.len() {
        return Err(parser.fail("trailing tokens"));
    }
    Ok(Some(e))
}

// ---------------------------------------------------------------------------
// Entry validation.

/// Validated view of one entry: bindings, predicates and the positive-variable domain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryRules {
    pub bindings: BTreeMap<String, Binding>,
    pub predicates: Vec<(String, Predicate)>,
    /// Bound variables proven `>= 1` by `gt(x, k)` with `k >= 0`.
    pub domain: Domain,
}

fn validate_source(source: &str) -> bool {
    source.strip_prefix("https://").is_some_and(|rest| {
        let host = rest.split('/').next().unwrap_or("");
        !host.is_empty()
            && host.contains('.')
            && !rest.chars().any(char::is_whitespace)
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c))
    })
}

impl CatalogEntry {
    pub fn rules(&self) -> Result<EntryRules, CatalogError> {
        let ctx = format!("entry {}", self.id);
        if self.id.trim().is_empty() || self.symbol.trim().is_empty() || self.receiver.is_empty() {
            return Err(err(&ctx, "id, symbol and receiver must be non-empty"));
        }
        if !validate_source(&self.source) {
            return Err(err(&ctx, "source must be an https:// URL with a host"));
        }
        if self.preconditions.is_empty() {
            return Err(err(&ctx, "preconditions must not be empty"));
        }
        let mut bindings = BTreeMap::new();
        for (var, text) in &self.bind {
            if !is_identifier(var) || RESERVED.contains(&var.as_str()) {
                return Err(err(&ctx, format!("invalid bound variable {var}")));
            }
            bindings.insert(var.clone(), Binding::parse(text).map_err(|e| err(&ctx, e))?);
        }
        let names: BTreeSet<String> = bindings.keys().cloned().collect();
        let mut predicates = Vec::new();
        let mut positive = BTreeSet::new();
        for text in &self.preconditions {
            let p = Predicate::parse(text, &names).map_err(|e| err(&ctx, e))?;
            if let Predicate::Gt { var, k } = &p {
                if *k >= 0 {
                    positive.insert(var.clone());
                }
            }
            predicates.push((text.trim().to_string(), p));
        }
        let domain = Domain { positive };
        for (unit, text) in self
            .cost
            .fields()
            .into_iter()
            .chain([("retained", &self.retained)])
        {
            parse_cost_expr(text, &names, &domain)
                .map_err(|e| err(&ctx, format!("{unit}: {e}")))?;
        }
        Ok(EntryRules {
            bindings,
            predicates,
            domain,
        })
    }
}

impl CostText6 {
    pub fn fields(&self) -> [(&'static str, &String); 6] {
        [
            ("cpu_ops", &self.cpu_ops),
            ("peak_ram_bytes", &self.peak_ram_bytes),
            ("alloc_volume_bytes", &self.alloc_volume_bytes),
            ("db_roundtrips", &self.db_roundtrips),
            ("http_roundtrips", &self.http_roundtrips),
            ("sql_rows_scanned", &self.sql_rows_scanned),
        ]
    }
}

// ---------------------------------------------------------------------------
// Resolution.

/// Three-state truth of a precondition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tri {
    True,
    False,
    Unknown,
}

/// What the analysis knows at one call site.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CallFact {
    /// Imported, qualified target symbol.
    pub symbol: String,
    /// Exact receiver type; `None` for a free call (`receiver = "-"`).
    pub receiver: Option<String>,
    /// Resolved package versions, keyed by catalog `package`.
    pub versions: BTreeMap<String, Version>,
    pub target_exact: bool,
    /// Exact types of slots (`arg0`, `receiver`).
    pub slot_types: BTreeMap<String, String>,
    /// Size expressions keyed by canonical binding text (`len(arg0)`, `result_rows`).
    pub bindings: BTreeMap<String, Expr>,
    pub flags: BTreeMap<String, bool>,
    /// Nullary predicates proven true / proven false.
    pub proven: BTreeSet<String>,
    pub refuted: BTreeSet<String>,
    /// Sign facts on the caller's size symbols.
    pub domain: Domain,
}

struct Candidate<'a> {
    entry: &'a CatalogEntry,
    rules: EntryRules,
    unknown: Vec<String>,
}

fn eval_predicate(p: &Predicate, rules: &EntryRules, fact: &CallFact) -> Tri {
    let value_of = |var: &str| -> Option<Expr> {
        let binding = rules.bindings.get(var)?;
        fact.bindings.get(&binding.to_string()).cloned()
    };
    let compare = |var: &str, k: i128, le: bool| -> Tri {
        let Some(v) = value_of(var) else {
            return Tri::Unknown;
        };
        if let Some(c) = v.as_constant() {
            let ord = c.numeric_cmp(super::Rat::from_int(k));
            let holds = if le {
                ord != std::cmp::Ordering::Greater
            } else {
                ord == std::cmp::Ordering::Greater
            };
            return if holds { Tri::True } else { Tri::False };
        }
        if !le && k < 0 {
            return Tri::True; // sizes are non-negative
        }
        if !le && k == 0 && expr::is_provably_positive(&v, &fact.domain) {
            return Tri::True;
        }
        Tri::Unknown
    };
    match p {
        Predicate::TargetExact => {
            if fact.target_exact {
                Tri::True
            } else {
                Tri::Unknown
            }
        }
        Predicate::ExactType { slot, ty } => match fact.slot_types.get(slot) {
            Some(t) if t == ty => Tri::True,
            Some(_) => Tri::False,
            None => Tri::Unknown,
        },
        Predicate::Le { var, k } => compare(var, *k, true),
        Predicate::Gt { var, k } => compare(var, *k, false),
        Predicate::Flag { name, value } => match fact.flags.get(name) {
            Some(v) if v == value => Tri::True,
            Some(_) => Tri::False,
            None => Tri::Unknown,
        },
        other => {
            let name = other.nullary_name().expect("nullary");
            if fact.proven.contains(name) {
                Tri::True
            } else if fact.refuted.contains(name) {
                Tri::False
            } else {
                Tri::Unknown
            }
        }
    }
}

impl CatalogV3 {
    /// Parse and strictly validate in-memory TOML files (name, content).
    pub fn from_toml_files(files: &[(&str, &str)]) -> Result<CatalogV3, CatalogError> {
        let mut out = BTreeMap::new();
        let mut ids = BTreeSet::new();
        for &(name, text) in files {
            let file: CatalogFile = toml::from_str(text).map_err(|e| err(name, e))?;
            if file.schema != 3 {
                return Err(err(name, "expected schema 3"));
            }
            if file.language.trim().is_empty() || file.package.trim().is_empty() {
                return Err(err(name, "language and package must be non-empty"));
            }
            VersionReq::parse(&file.versions).map_err(|e| err(name, e))?;
            for entry in &file.entry {
                if !ids.insert(entry.id.clone()) {
                    return Err(err(name, format!("duplicate ID {}", entry.id)));
                }
                entry.rules().map_err(|e| err(name, e))?;
            }
            if out.insert(name.to_owned(), file).is_some() {
                return Err(err(name, "duplicate file name"));
            }
        }
        Ok(CatalogV3 { files: out })
    }

    /// Resolve a call to `(cost, retained bytes)`.
    ///
    /// A false precondition discards an entry; unknown ones make it conditional. Two fully
    /// applicable entries, or one applicable entry next to a conditional one, are a
    /// conflict. Several conditional entries combine by unit-wise maximum under a
    /// `one_of(...)` condition. No applicable entry gives `Ok(None)` (unknown cost).
    pub fn resolve(&self, fact: &CallFact) -> Result<Option<(Cost6, Bound)>, CatalogError> {
        let mut applicable = Vec::new();
        let mut conditional = Vec::new();
        for (name, file) in &self.files {
            let req = VersionReq::parse(&file.versions).map_err(|e| err(name, e))?;
            for entry in &file.entry {
                let receiver_ok = match (&fact.receiver, entry.receiver.as_str()) {
                    (None, "-") => true,
                    (Some(r), e) => r == e,
                    _ => false,
                };
                if entry.symbol != fact.symbol || !receiver_ok {
                    continue;
                }
                let rules = entry.rules().map_err(|e| err(name, e))?;
                let mut unknown = Vec::new();
                match fact.versions.get(&file.package) {
                    Some(v) if !req.matches(v) => continue,
                    Some(_) => {}
                    None => unknown.push(format!("version({} {})", file.package, file.versions)),
                }
                let mut refuted = false;
                for (text, p) in &rules.predicates {
                    match eval_predicate(p, &rules, fact) {
                        Tri::True => {}
                        Tri::False => refuted = true,
                        Tri::Unknown => unknown.push(text.clone()),
                    }
                }
                if refuted {
                    continue;
                }
                let candidate = Candidate {
                    entry,
                    rules,
                    unknown,
                };
                if candidate.unknown.is_empty() {
                    applicable.push(candidate);
                } else {
                    conditional.push(candidate);
                }
            }
        }
        let ids = |c: &[Candidate<'_>]| {
            c.iter()
                .map(|c| c.entry.id.as_str())
                .collect::<Vec<_>>()
                .join(",")
        };
        if applicable.len() > 1 || (applicable.len() == 1 && !conditional.is_empty()) {
            return Err(CatalogError(format!(
                "conflicting catalog rules for {}: {} {}",
                fact.symbol,
                ids(&applicable),
                ids(&conditional)
            )));
        }
        if let Some(candidate) = applicable.pop() {
            return Ok(Some(self.instantiate(&candidate, fact)?));
        }
        let mut result: Option<(Cost6, Bound)> = None;
        let one_of = format!("one_of({})", ids(&conditional));
        let several = conditional.len() > 1;
        for candidate in &conditional {
            let (mut cost, mut retained) = self.instantiate(candidate, fact)?;
            for text in &candidate.unknown {
                cost = cost.with_condition(text);
                retained = retained.with_condition(text.clone());
            }
            if several {
                cost = cost.with_condition(&one_of);
                retained = retained.with_condition(one_of.clone());
            }
            result = Some(match result {
                None => (cost, retained),
                Some((c, r)) => (
                    Cost6::branch_max_in(&c, &cost, &fact.domain),
                    r.max(&retained, &fact.domain),
                ),
            });
        }
        Ok(result)
    }

    fn instantiate(
        &self,
        candidate: &Candidate<'_>,
        fact: &CallFact,
    ) -> Result<(Cost6, Bound), CatalogError> {
        let entry = candidate.entry;
        let rules = &candidate.rules;
        let names: BTreeSet<String> = rules.bindings.keys().cloned().collect();
        let mut map: BTreeMap<SymbolId, Expr> = BTreeMap::new();
        let mut missing: BTreeMap<String, String> = BTreeMap::new();
        let mut domain = fact.domain.clone();
        for (var, binding) in &rules.bindings {
            let key = binding.to_string();
            match fact.bindings.get(&key) {
                Some(e) => {
                    // gt(x, k >= 0) holds or is assumed under a condition: x is positive.
                    if rules.domain.is_positive(var) {
                        if let Some(sym) = single_symbol(e) {
                            domain.positive.insert(sym);
                        }
                    }
                    map.insert(var.clone(), e.clone());
                }
                None => {
                    missing.insert(var.clone(), key);
                }
            }
        }
        let unit = |text: &str| -> Result<Bound, CatalogError> {
            let Some(e) = parse_cost_expr(text, &names, &rules.domain)? else {
                return Ok(Bound::Unknown(Cause::Unsupported));
            };
            if let Some(var) = e.symbols().iter().find(|s| missing.contains_key(*s)) {
                return Ok(Bound::Unknown(Cause::Unresolved(missing[var].clone())));
            }
            let bound = match expr::subst(&e, &map, &domain) {
                Ok(v) => Bound::Upper(v),
                Err(cause) => Bound::Unknown(cause),
            };
            Ok(match entry.kind {
                CatalogKind::Upper => bound,
                CatalogKind::Estimate => bound.with_condition(format!("estimate:{}", entry.id)),
            })
        };
        let c = &entry.cost;
        let cost = Cost6 {
            cpu_ops: unit(&c.cpu_ops)?,
            peak_ram_bytes: unit(&c.peak_ram_bytes)?,
            alloc_volume_bytes: unit(&c.alloc_volume_bytes)?,
            db_roundtrips: unit(&c.db_roundtrips)?,
            http_roundtrips: unit(&c.http_roundtrips)?,
            sql_rows_scanned: unit(&c.sql_rows_scanned)?,
        };
        Ok((cost, unit(&entry.retained)?))
    }

    /// Look up an entry by ID.
    pub fn entry(&self, id: &str) -> Option<(&CatalogFile, &CatalogEntry)> {
        self.files
            .values()
            .find_map(|f| f.entry.iter().find(|e| e.id == id).map(|e| (f, e)))
    }

    /// Result kind of the entries for a symbol, when they all agree.
    pub fn result_kind(&self, symbol: &str) -> Option<ResultKind> {
        let mut kinds = self
            .files
            .values()
            .flat_map(|f| &f.entry)
            .filter(|e| e.symbol == symbol)
            .map(|e| e.result);
        let first = kinds.next()?;
        kinds.all(|k| k == first).then_some(first)
    }
}

fn single_symbol(e: &Expr) -> Option<SymbolId> {
    let syms = e.symbols();
    let (mono, c) = e.0.iter().next()?;
    if e.0.len() != 1 || !c.is_positive() || mono.0.len() != 1 || syms.len() != 1 {
        return None;
    }
    match mono.0.iter().next()? {
        (super::Atom::Size(s), k) if *k > 0 => Some(s.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_catalog() {
        let catalog = load_embedded().unwrap();
        assert_eq!(catalog.files.len(), 13);
        assert!(catalog.files.values().all(|f| f.schema == 3));
        assert_eq!(catalog.sha256().len(), 64);
        assert!(std::ptr::eq(catalog, load_embedded().unwrap()));
        assert!(
            toml::from_str::<CatalogFile>(&format!("{}\nunexpected = true", EMBEDDED[0].1))
                .is_err()
        );
    }
}
