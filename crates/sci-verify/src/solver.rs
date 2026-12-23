//! Bounded refinement backends: the external Z3 process runner and a pure-Rust
//! exact fallback for the linear integer/boolean core.

use crate::expr::{compare, simplify, CmpOp, Expr, Type, Val};
use crate::smt::Param;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const SOLVER_PROFILE: &str = "smt-int-bool-v1";
pub const BACKEND_Z3: &str = "z3";
pub const BACKEND_FALLBACK: &str = "z3-fallback";

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SatResult {
    Sat(BTreeMap<String, Val>),
    Unsat,
    Unknown {
        missing: Vec<String>,
        timed_out: bool,
    },
}

/// Extensible refinement backend. Future engines (for example LLVM/Alive2
/// refinements) implement the same satisfiability contract.
pub trait RefinementBackend: Send + Sync {
    fn backend_id(&self) -> &'static str;
    fn profile(&self) -> &'static str;
    fn version(&self) -> String;
    fn check_sat(&self, formula: &Expr, params: &[Param], deadline: Instant) -> SatResult;
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn search_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&paths) {
        let candidate = directory.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Resolve the Z3 binary in priority order: `SCI_Z3_BIN`, `z3` in `PATH`,
/// then `$HOME/.local/bin/z3`.
pub fn resolve_z3_binary() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("SCI_Z3_BIN") {
        let text = explicit.to_string_lossy();
        if text.is_empty() || matches!(text.as_ref(), "off" | "none" | "false" | "0") {
            return None;
        }
        let path = PathBuf::from(&explicit);
        if is_executable(&path) {
            return Some(path);
        }
        if !text.contains('/') {
            if let Some(found) = search_path(&text) {
                return Some(found);
            }
        }
        return None;
    }
    if let Some(found) = search_path("z3") {
        return Some(found);
    }
    let home = std::env::var_os("HOME")?;
    let candidate = PathBuf::from(home).join(".local/bin/z3");
    is_executable(&candidate).then_some(candidate)
}

fn probe_version(binary: &Path) -> Option<String> {
    let mut child = Command::new(binary)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_millis(200);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let mut stdout = child.stdout.take()?;
                let mut text = String::new();
                stdout.read_to_string(&mut text).ok()?;
                let text = text.trim().to_string();
                return (!text.is_empty()).then_some(text);
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn cached_version(binary: &Path) -> String {
    static VERSIONS: OnceLock<Mutex<BTreeMap<PathBuf, String>>> = OnceLock::new();
    let key = binary.to_path_buf();
    let versions = VERSIONS.get_or_init(|| Mutex::new(BTreeMap::new()));
    if let Ok(map) = versions.lock() {
        if let Some(version) = map.get(&key) {
            return version.clone();
        }
    }
    let version = probe_version(binary).unwrap_or_else(|| "unknown".into());
    if let Ok(mut map) = versions.lock() {
        map.insert(key, version.clone());
    }
    version
}

pub struct Z3Backend {
    binary: PathBuf,
    memory_mb: u32,
    version: String,
}

impl Z3Backend {
    pub fn detect(memory_mb: u32) -> Option<Self> {
        let binary = resolve_z3_binary()?;
        Some(Self::new(binary, memory_mb))
    }

    pub fn new(binary: PathBuf, memory_mb: u32) -> Self {
        let version = cached_version(&binary);
        Self {
            binary,
            memory_mb: memory_mb.max(1),
            version,
        }
    }

    pub fn binary(&self) -> &Path {
        &self.binary
    }

    /// Run one SMT-LIB2 script under the hard wall-clock deadline. On timeout
    /// the child is killed and reaped before returning.
    pub fn run_script(
        &self,
        script: &str,
        deadline: Instant,
    ) -> Result<String, (Vec<String>, bool)> {
        let now = Instant::now();
        if now >= deadline {
            return Err((vec!["solver wall-clock budget exhausted".into()], true));
        }
        let remaining = deadline.saturating_duration_since(now);
        let seconds = remaining.as_secs_f64().ceil().max(1.0) as u64;
        let mut child = Command::new(&self.binary)
            .arg("-smt2")
            .arg("-in")
            .arg(format!("-T:{seconds}"))
            .arg(format!("-memory:{}", self.memory_mb))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| (vec![format!("failed to spawn z3: {error}")], false))?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let input = script.to_string();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
            let _ = stdin.flush();
        });
        let mut stdout = child.stdout.take().expect("piped stdout");
        let reader = std::thread::spawn(move || {
            let mut buffer = String::new();
            let _ = stdout.read_to_string(&mut buffer);
            buffer
        });
        let mut stderr = child.stderr.take().expect("piped stderr");
        let error_reader = std::thread::spawn(move || {
            let mut buffer = String::new();
            let _ = stderr.read_to_string(&mut buffer);
            buffer
        });
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = writer.join();
                        let _ = reader.join();
                        let _ = error_reader.join();
                        return Err((vec!["z3 process killed at wall-clock timeout".into()], true));
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(error) => break Err(error),
            }
        };
        let _ = writer.join();
        let output = reader.join().unwrap_or_default();
        let errors = error_reader.join().unwrap_or_default();
        let _ = errors;
        match status {
            // Z3 exits non-zero when `get-value` follows an `unsat` status;
            // the status line in stdout still decides the query.
            Ok(_) => Ok(output),
            Err(error) => Err((vec![format!("z3 wait failed: {error}")], false)),
        }
    }

    /// Check a single SMT-LIB2 script and return the parsed status/model.
    pub fn check_smt(&self, script: &str, params: &[Param], deadline: Instant) -> SatResult {
        let output = match self.run_script(script, deadline) {
            Ok(output) => output,
            Err((missing, timed_out)) => {
                return SatResult::Unknown { missing, timed_out };
            }
        };
        let mut status = None;
        let mut model_start = 0usize;
        for (index, line) in output.lines().enumerate() {
            let trimmed = line.trim();
            if matches!(trimmed, "sat" | "unsat" | "unknown") {
                status = Some(trimmed.to_string());
                model_start = index + 1;
                break;
            }
            if trimmed.contains("timeout") && !trimmed.starts_with('(') {
                status = Some("timeout".into());
                model_start = index + 1;
                break;
            }
        }
        match status.as_deref() {
            Some("unsat") => SatResult::Unsat,
            Some("sat") => {
                if params.is_empty() {
                    return SatResult::Sat(BTreeMap::new());
                }
                let model_text = output
                    .lines()
                    .skip(model_start)
                    .collect::<Vec<_>>()
                    .join("\n");
                match parse_model(&model_text, params) {
                    Some(model) => SatResult::Sat(model),
                    None => SatResult::Unknown {
                        missing: vec!["failed to parse z3 model values".into()],
                        timed_out: false,
                    },
                }
            }
            Some("timeout") => SatResult::Unknown {
                missing: vec!["z3 reported a solver timeout".into()],
                timed_out: true,
            },
            Some("unknown") => SatResult::Unknown {
                missing: vec!["z3 returned unknown".into()],
                timed_out: Instant::now() >= deadline,
            },
            _ => SatResult::Unknown {
                missing: vec![format!(
                    "unexpected z3 output: {}",
                    output.lines().next().unwrap_or_default()
                )],
                timed_out: false,
            },
        }
    }

    fn build_script(&self, formula: &Expr, params: &[Param]) -> String {
        let mut script = String::new();
        script.push_str("(set-logic ALL)\n(set-option :produce-models true)\n");
        for param in params {
            let sort = match param.ty {
                Type::Int => "Int",
                Type::Bool => "Bool",
            };
            script.push_str(&format!("(declare-const {} {sort})\n", param.name));
        }
        script.push_str(&format!("(assert {})\n(check-sat)\n", formula.to_smt()));
        if !params.is_empty() {
            let names = params
                .iter()
                .map(|param| param.name.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            script.push_str(&format!("(get-value ({names}))\n"));
        }
        script
    }
}

impl RefinementBackend for Z3Backend {
    fn backend_id(&self) -> &'static str {
        BACKEND_Z3
    }

    fn profile(&self) -> &'static str {
        SOLVER_PROFILE
    }

    fn version(&self) -> String {
        self.version.clone()
    }

    fn check_sat(&self, formula: &Expr, params: &[Param], deadline: Instant) -> SatResult {
        let script = self.build_script(formula, params);
        self.check_smt(&script, params, deadline)
    }
}

enum Sexp {
    Atom(String),
    List(Vec<Sexp>),
}

fn parse_sexp(input: &str) -> Option<Sexp> {
    struct Cursor<'a> {
        bytes: &'a [u8],
        position: usize,
    }
    impl Cursor<'_> {
        fn skip(&mut self) {
            while self.position < self.bytes.len()
                && self.bytes[self.position].is_ascii_whitespace()
            {
                self.position += 1;
            }
        }
        fn parse(&mut self) -> Option<Sexp> {
            self.skip();
            let byte = *self.bytes.get(self.position)?;
            if byte == b'(' {
                self.position += 1;
                let mut items = Vec::new();
                loop {
                    self.skip();
                    if *self.bytes.get(self.position)? == b')' {
                        self.position += 1;
                        return Some(Sexp::List(items));
                    }
                    items.push(self.parse()?);
                }
            }
            let start = self.position;
            while self.position < self.bytes.len() {
                let byte = self.bytes[self.position];
                if byte.is_ascii_whitespace() || byte == b'(' || byte == b')' {
                    break;
                }
                self.position += 1;
            }
            if self.position == start {
                return None;
            }
            Some(Sexp::Atom(
                String::from_utf8_lossy(&self.bytes[start..self.position]).into_owned(),
            ))
        }
    }
    let mut cursor = Cursor {
        bytes: input.as_bytes(),
        position: 0,
    };
    let value = cursor.parse()?;
    Some(value)
}

fn parse_smt_value(sexp: &Sexp) -> Option<Val> {
    match sexp {
        Sexp::Atom(atom) => match atom.as_str() {
            "true" => Some(Val::Bool(true)),
            "false" => Some(Val::Bool(false)),
            other => other.parse::<i128>().ok().map(Val::Int),
        },
        Sexp::List(items) => {
            if items.len() == 2 {
                if let (Sexp::Atom(op), value) = (&items[0], &items[1]) {
                    if op == "-" {
                        if let Some(Val::Int(number)) = parse_smt_value(value) {
                            return Some(Val::Int(-number));
                        }
                    }
                }
            }
            None
        }
    }
}

fn parse_model(text: &str, params: &[Param]) -> Option<BTreeMap<String, Val>> {
    let start = text.find('(')?;
    let parsed = parse_sexp(&text[start..])?;
    let Sexp::List(pairs) = parsed else {
        return None;
    };
    let mut model = BTreeMap::new();
    for pair in pairs {
        let Sexp::List(entries) = pair else {
            continue;
        };
        if entries.len() != 2 {
            continue;
        }
        let Sexp::Atom(name) = &entries[0] else {
            continue;
        };
        let value = parse_smt_value(&entries[1])?;
        model.insert(name.clone(), value);
    }
    for param in params {
        if !model.contains_key(&param.name) {
            model.insert(
                param.name.clone(),
                match param.ty {
                    Type::Int => Val::Int(0),
                    Type::Bool => Val::Bool(false),
                },
            );
        }
    }
    Some(model)
}

#[derive(Clone, Debug, Eq, PartialEq, Default)]
struct Lin {
    coeffs: BTreeMap<String, i128>,
    constant: i128,
}

impl Lin {
    fn constant(value: i128) -> Self {
        Self {
            coeffs: BTreeMap::new(),
            constant: value,
        }
    }

    fn var(name: &str) -> Self {
        let mut coeffs = BTreeMap::new();
        coeffs.insert(name.to_string(), 1);
        Self {
            coeffs,
            constant: 0,
        }
    }

    fn add(&self, other: &Lin) -> Option<Self> {
        let mut result = self.clone();
        result.constant = result.constant.checked_add(other.constant)?;
        for (name, coeff) in &other.coeffs {
            let entry = result.coeffs.entry(name.clone()).or_insert(0);
            *entry = entry.checked_add(*coeff)?;
            if *entry == 0 {
                result.coeffs.remove(name);
            }
        }
        Some(result)
    }

    fn scale(&self, factor: i128) -> Option<Self> {
        let mut result = self.clone();
        result.constant = result.constant.checked_mul(factor)?;
        for coeff in result.coeffs.values_mut() {
            *coeff = coeff.checked_mul(factor)?;
        }
        Some(result)
    }

    fn neg(&self) -> Option<Self> {
        self.scale(-1)
    }

    fn eval(&self, env: &BTreeMap<String, Val>) -> Option<i128> {
        let mut total = self.constant;
        for (name, coeff) in &self.coeffs {
            match env.get(name)? {
                Val::Int(value) => total = total.checked_add(coeff.checked_mul(*value)?)?,
                Val::Bool(_) => return None,
            }
        }
        Some(total)
    }
}

fn to_linear(expr: &Expr) -> Option<Lin> {
    match expr {
        Expr::Int(value) => Some(Lin::constant(*value)),
        Expr::Var(name, Type::Int) => Some(Lin::var(name)),
        Expr::Add(values) => {
            let mut result = Lin::constant(0);
            for value in values {
                result = result.add(&to_linear(value)?)?;
            }
            Some(result)
        }
        Expr::Sub(left, right) => to_linear(left)?.add(&to_linear(right)?.neg()?),
        Expr::Mul(left, right) => {
            let a = to_linear(left)?;
            let b = to_linear(right)?;
            if a.coeffs.is_empty() {
                b.scale(a.constant)
            } else if b.coeffs.is_empty() {
                a.scale(b.constant)
            } else {
                None
            }
        }
        Expr::Neg(value) => to_linear(value)?.neg(),
        _ => None,
    }
}

fn has_nonlinear_use(expr: &Expr) -> bool {
    match expr {
        Expr::Div(..) | Expr::Mod(..) => true,
        Expr::Not(value) | Expr::Neg(value) => has_nonlinear_use(value),
        Expr::And(values) | Expr::Or(values) | Expr::Add(values) => {
            values.iter().any(has_nonlinear_use)
        }
        Expr::Cmp(_, a, b) | Expr::Sub(a, b) | Expr::Mul(a, b) => {
            has_nonlinear_use(a) || has_nonlinear_use(b)
        }
        Expr::Ite(c, a, b) => has_nonlinear_use(c) || has_nonlinear_use(a) || has_nonlinear_use(b),
        Expr::Bool(_) | Expr::Int(_) | Expr::Var(..) => false,
    }
}

fn prepare_value(expr: &Expr) -> Option<Expr> {
    let expr = simplify(expr);
    match expr {
        Expr::Bool(_) | Expr::Int(_) | Expr::Var(..) => Some(expr),
        Expr::Not(value) => Some(Expr::not(prepare(&value)?)),
        Expr::And(values) => {
            let mut result = Vec::new();
            for value in values {
                result.push(prepare(&value)?);
            }
            Some(Expr::and(result))
        }
        Expr::Or(values) => {
            let mut result = Vec::new();
            for value in values {
                result.push(prepare(&value)?);
            }
            Some(Expr::or(result))
        }
        Expr::Cmp(op, left, right) => {
            let left = prepare_value(&left)?;
            let right = prepare_value(&right)?;
            if left.ty() == Type::Bool || right.ty() == Type::Bool {
                if left.ty() != right.ty() {
                    return None;
                }
                return match op {
                    CmpOp::Eq => prepare(&Expr::eq(left, right)),
                    CmpOp::Ne => prepare(&Expr::ne(left, right)),
                    _ => None,
                };
            }
            if let Expr::Ite(cond, then, otherwise) = &left {
                let first = prepare(&Expr::or(vec![
                    Expr::and(vec![
                        (**cond).clone(),
                        Expr::Cmp(op, then.clone(), Box::new(right.clone())),
                    ]),
                    Expr::and(vec![
                        Expr::not((**cond).clone()),
                        Expr::Cmp(op, otherwise.clone(), Box::new(right.clone())),
                    ]),
                ]))?;
                return Some(first);
            }
            if let Expr::Ite(cond, then, otherwise) = &right {
                let first = prepare(&Expr::or(vec![
                    Expr::and(vec![
                        (**cond).clone(),
                        Expr::Cmp(op, Box::new(left.clone()), then.clone()),
                    ]),
                    Expr::and(vec![
                        Expr::not((**cond).clone()),
                        Expr::Cmp(op, Box::new(left.clone()), otherwise.clone()),
                    ]),
                ]))?;
                return Some(first);
            }
            if let (Some(a), Some(b)) = (to_linear(&left), to_linear(&right)) {
                let diff = a.add(&b.neg()?)?;
                if diff.coeffs.is_empty() {
                    return Some(Expr::Bool(compare(op, diff.constant, 0)));
                }
            }
            Some(Expr::Cmp(op, Box::new(left), Box::new(right)))
        }
        Expr::Add(values) => {
            let mut result = Vec::new();
            for value in values {
                result.push(prepare_value(&value)?);
            }
            Some(Expr::add(result))
        }
        Expr::Sub(left, right) => Some(Expr::sub(prepare_value(&left)?, prepare_value(&right)?)),
        Expr::Mul(left, right) => Some(Expr::mul(prepare_value(&left)?, prepare_value(&right)?)),
        Expr::Neg(value) => Some(Expr::neg(prepare_value(&value)?)),
        Expr::Ite(condition, then, otherwise) => {
            let condition = prepare(&condition)?;
            let then = prepare_value(&then)?;
            let otherwise = prepare_value(&otherwise)?;
            if then.ty() == Type::Bool {
                prepare(&Expr::or(vec![
                    Expr::and(vec![condition.clone(), then]),
                    Expr::and(vec![Expr::not(condition), otherwise]),
                ]))
            } else {
                Some(Expr::ite(condition, then, otherwise))
            }
        }
        Expr::Div(..) | Expr::Mod(..) => Some(expr),
    }
}

fn prepare(expr: &Expr) -> Option<Expr> {
    let expr = simplify(expr);
    if matches!(expr, Expr::Bool(_)) {
        return Some(expr);
    }
    if has_nonlinear_use(&expr) {
        return None;
    }
    prepare_value(&expr)
}

fn nnf(expr: &Expr) -> Option<Expr> {
    match expr {
        Expr::Bool(_) | Expr::Cmp(..) => Some(expr.clone()),
        Expr::Var(name, Type::Bool) => Some(Expr::Var(name.clone(), Type::Bool)),
        Expr::And(values) => {
            let mut result = Vec::new();
            for value in values {
                result.push(nnf(value)?);
            }
            Some(Expr::and(result))
        }
        Expr::Or(values) => {
            let mut result = Vec::new();
            for value in values {
                result.push(nnf(value)?);
            }
            Some(Expr::or(result))
        }
        Expr::Not(value) => nnf_neg(value),
        _ => None,
    }
}

fn nnf_neg(expr: &Expr) -> Option<Expr> {
    match expr {
        Expr::Bool(flag) => Some(Expr::Bool(!flag)),
        Expr::Not(value) => nnf(value),
        Expr::And(values) => {
            let mut result = Vec::new();
            for value in values {
                result.push(nnf_neg(value)?);
            }
            Some(Expr::or(result))
        }
        Expr::Or(values) => {
            let mut result = Vec::new();
            for value in values {
                result.push(nnf_neg(value)?);
            }
            Some(Expr::and(result))
        }
        Expr::Cmp(op, left, right) => Some(Expr::Cmp(op.invert(), left.clone(), right.clone())),
        _ => None,
    }
}

fn substitute_bool(expr: &Expr, assignment: &BTreeMap<String, bool>) -> Expr {
    match expr {
        Expr::Var(name, Type::Bool) => match assignment.get(name) {
            Some(flag) => Expr::Bool(*flag),
            None => expr.clone(),
        },
        Expr::Bool(_) | Expr::Int(_) | Expr::Var(..) => expr.clone(),
        Expr::Not(value) => Expr::Not(Box::new(substitute_bool(value, assignment))),
        Expr::And(values) => Expr::And(
            values
                .iter()
                .map(|value| substitute_bool(value, assignment))
                .collect(),
        ),
        Expr::Or(values) => Expr::Or(
            values
                .iter()
                .map(|value| substitute_bool(value, assignment))
                .collect(),
        ),
        Expr::Cmp(op, left, right) => Expr::Cmp(
            *op,
            Box::new(substitute_bool(left, assignment)),
            Box::new(substitute_bool(right, assignment)),
        ),
        Expr::Add(values) => Expr::Add(
            values
                .iter()
                .map(|value| substitute_bool(value, assignment))
                .collect(),
        ),
        Expr::Sub(left, right) => Expr::Sub(
            Box::new(substitute_bool(left, assignment)),
            Box::new(substitute_bool(right, assignment)),
        ),
        Expr::Mul(left, right) => Expr::Mul(
            Box::new(substitute_bool(left, assignment)),
            Box::new(substitute_bool(right, assignment)),
        ),
        Expr::Neg(value) => Expr::Neg(Box::new(substitute_bool(value, assignment))),
        Expr::Div(left, right) => Expr::Div(
            Box::new(substitute_bool(left, assignment)),
            Box::new(substitute_bool(right, assignment)),
        ),
        Expr::Mod(left, right) => Expr::Mod(
            Box::new(substitute_bool(left, assignment)),
            Box::new(substitute_bool(right, assignment)),
        ),
        Expr::Ite(condition, then, otherwise) => Expr::Ite(
            Box::new(substitute_bool(condition, assignment)),
            Box::new(substitute_bool(then, assignment)),
            Box::new(substitute_bool(otherwise, assignment)),
        ),
    }
}

const MAX_CLAUSES: usize = 512;
const MAX_CONSTRAINTS: usize = 512;

fn dnf(expr: &Expr) -> Option<Vec<Vec<Lin>>> {
    match expr {
        Expr::Bool(true) => Some(vec![vec![]]),
        Expr::Bool(false) => Some(vec![]),
        Expr::Cmp(op, left, right) => {
            let left = to_linear(left)?;
            let right = to_linear(right)?;
            let diff = left.add(&right.neg()?)?;
            let neg = diff.neg()?;
            let plus = |lin: &Lin, offset: i128| -> Option<Lin> {
                let mut value = lin.clone();
                value.constant = value.constant.checked_add(offset)?;
                Some(value)
            };
            let clauses = match op {
                CmpOp::Lt => vec![vec![plus(&diff, 1)?]],
                CmpOp::Le => vec![vec![diff]],
                CmpOp::Gt => vec![vec![plus(&neg, 1)?]],
                CmpOp::Ge => vec![vec![neg]],
                CmpOp::Eq => vec![vec![diff, neg]],
                CmpOp::Ne => vec![vec![plus(&diff, 1)?], vec![plus(&neg, 1)?]],
            };
            Some(clauses)
        }
        Expr::And(values) => {
            let mut clauses = vec![vec![]];
            for value in values {
                let next = dnf(value)?;
                let mut combined = Vec::new();
                for first in &clauses {
                    for second in &next {
                        if combined.len() >= MAX_CLAUSES
                            || first.len() + second.len() > MAX_CONSTRAINTS
                        {
                            return None;
                        }
                        let mut clause = first.clone();
                        clause.extend(second.clone());
                        combined.push(clause);
                    }
                }
                clauses = combined;
            }
            Some(clauses)
        }
        Expr::Or(values) => {
            let mut clauses = Vec::new();
            for value in values {
                clauses.extend(dnf(value)?);
                if clauses.len() > MAX_CLAUSES {
                    return None;
                }
            }
            Some(clauses)
        }
        _ => None,
    }
}

fn ceil_div(numerator: i128, denominator: i128) -> i128 {
    debug_assert!(denominator > 0);
    -((-numerator).div_euclid(denominator))
}

fn gcd(left: i128, right: i128) -> i128 {
    let mut a = left.unsigned_abs();
    let mut b = right.unsigned_abs();
    while b != 0 {
        let remainder = a % b;
        a = b;
        b = remainder;
    }
    i128::try_from(a).unwrap_or(i128::MAX)
}

enum Normalized {
    AlwaysTrue,
    Infeasible,
    Constraint(Lin),
}

fn normalize_constraint(mut lin: Lin) -> Normalized {
    lin.coeffs.retain(|_, coeff| *coeff != 0);
    if lin.coeffs.is_empty() {
        return if lin.constant <= 0 {
            Normalized::AlwaysTrue
        } else {
            Normalized::Infeasible
        };
    }
    let mut divisor = 0i128;
    for coeff in lin.coeffs.values() {
        divisor = gcd(divisor, *coeff);
    }
    if divisor > 1 {
        for coeff in lin.coeffs.values_mut() {
            *coeff /= divisor;
        }
        lin.constant = ceil_div(lin.constant, divisor);
    }
    Normalized::Constraint(lin)
}

fn normalize_all(constraints: &[Lin]) -> Option<Vec<Lin>> {
    let mut normalized = Vec::new();
    for constraint in constraints {
        match normalize_constraint(constraint.clone()) {
            Normalized::AlwaysTrue => {}
            Normalized::Infeasible => return None,
            Normalized::Constraint(lin) => normalized.push(lin),
        }
    }
    Some(normalized)
}

fn real_feasible(constraints: &[Lin]) -> Option<bool> {
    let mut current = constraints.to_vec();
    loop {
        let mut active = Vec::new();
        for constraint in current {
            if constraint.coeffs.is_empty() {
                if constraint.constant > 0 {
                    return Some(false);
                }
            } else {
                active.push(constraint);
            }
        }
        if active.is_empty() {
            return Some(true);
        }
        active.sort_by_key(|a| (a.coeffs.clone(), a.constant));
        active.dedup();
        let variables: BTreeSet<String> = active
            .iter()
            .flat_map(|constraint| constraint.coeffs.keys().cloned())
            .collect();
        let variable = variables
            .iter()
            .min_by_key(|name| {
                let mut positive = 0usize;
                let mut negative = 0usize;
                for constraint in &active {
                    match constraint.coeffs.get(*name).copied().unwrap_or(0) {
                        value if value > 0 => positive += 1,
                        value if value < 0 => negative += 1,
                        _ => {}
                    }
                }
                (positive * negative, (*name).clone())
            })?
            .clone();
        let mut positive = Vec::new();
        let mut negative = Vec::new();
        let mut rest = Vec::new();
        for constraint in active {
            match constraint.coeffs.get(&variable).copied().unwrap_or(0) {
                value if value > 0 => positive.push((value, constraint)),
                value if value < 0 => negative.push((value, constraint)),
                _ => rest.push(constraint),
            }
        }
        let mut next = rest;
        for (ap, lp) in &positive {
            for (an, ln) in &negative {
                let factor_p = an.checked_neg()?;
                let factor_n = *ap;
                let left = lp.scale(factor_p)?;
                let right = ln.scale(factor_n)?;
                let mut combined = left.add(&right)?;
                combined.coeffs.retain(|_, coeff| *coeff != 0);
                match normalize_constraint(combined) {
                    Normalized::AlwaysTrue => {}
                    Normalized::Infeasible => return Some(false),
                    Normalized::Constraint(lin) => next.push(lin),
                }
                if next.len() > MAX_CONSTRAINTS {
                    return None;
                }
            }
        }
        current = next;
    }
}

enum ClauseOutcome {
    Sat(BTreeMap<String, Val>),
    Unsat,
    Unknown,
}

fn satisfy_constraints(constraints: &[Lin], env: &BTreeMap<String, Val>) -> bool {
    constraints
        .iter()
        .all(|constraint| constraint.eval(env).is_some_and(|value| value <= 0))
}

fn solve_one_variable(constraints: &[Lin], variable: &str) -> Option<i128> {
    let mut lower: Option<i128> = None;
    let mut upper: Option<i128> = None;
    let mut zero = BTreeMap::new();
    zero.insert(variable.to_string(), Val::Int(0));
    for constraint in constraints {
        let coeff = constraint.coeffs.get(variable).copied().unwrap_or(0);
        if coeff == 0 {
            if constraint.constant > 0 {
                return None;
            }
            continue;
        }
        if coeff > 0 {
            let value = constraint.constant.checked_neg()?.div_euclid(coeff);
            upper = Some(upper.map_or(value, |current| current.min(value)));
        } else {
            let positive = checked_neg_i128(coeff)?;
            let value = ceil_div(constraint.constant, positive);
            lower = Some(lower.map_or(value, |current| current.max(value)));
        }
    }
    let candidate = match (lower, upper) {
        (Some(lo), Some(hi)) => {
            if lo > hi {
                return None;
            }
            if lo <= 0 && 0 <= hi {
                0
            } else if hi < 0 {
                hi
            } else {
                lo
            }
        }
        (Some(lo), None) => {
            if lo <= 0 {
                0
            } else {
                lo
            }
        }
        (None, Some(hi)) => {
            if hi >= 0 {
                0
            } else {
                hi
            }
        }
        (None, None) => 0,
    };
    let mut env = zero;
    env.insert(variable.to_string(), Val::Int(candidate));
    satisfy_constraints(constraints, &env).then_some(candidate)
}

fn checked_neg_i128(value: i128) -> Option<i128> {
    value.checked_neg()
}

fn candidate_values(constraints: &[Lin]) -> Vec<i128> {
    let mut seeds = BTreeSet::new();
    for seed in [0i128, 1, -1] {
        seeds.insert(seed);
    }
    for constraint in constraints {
        for value in constraint
            .coeffs
            .values()
            .copied()
            .chain(std::iter::once(constraint.constant))
        {
            let abs = value.saturating_abs();
            if abs > 1_000_000_000 {
                continue;
            }
            for candidate in [value, -value, value - 1, value + 1, -value - 1, -value + 1] {
                seeds.insert(candidate);
            }
        }
    }
    let mut ordered: Vec<i128> = seeds.into_iter().collect();
    ordered.sort_by_key(|value| (value.saturating_abs(), *value));
    ordered.truncate(32);
    ordered
}

fn solve_clause(constraints: &[Lin], params: &[Param]) -> ClauseOutcome {
    let Some(normalized) = normalize_all(constraints) else {
        return ClauseOutcome::Unsat;
    };
    let int_names: Vec<String> = params
        .iter()
        .filter(|param| param.ty == Type::Int)
        .map(|param| param.name.clone())
        .collect();
    let mut variables = BTreeSet::new();
    for constraint in &normalized {
        for name in constraint.coeffs.keys() {
            if !int_names.contains(name) {
                return ClauseOutcome::Unknown;
            }
            variables.insert(name.clone());
        }
    }
    let default_model = |assignments: &BTreeMap<String, Val>| {
        let mut model = BTreeMap::new();
        for param in params {
            if let Some(value) = assignments.get(&param.name) {
                model.insert(param.name.clone(), *value);
            } else {
                model.insert(
                    param.name.clone(),
                    match param.ty {
                        Type::Int => Val::Int(0),
                        Type::Bool => Val::Bool(false),
                    },
                );
            }
        }
        model
    };
    if variables.is_empty() {
        return if satisfy_constraints(&normalized, &BTreeMap::new()) {
            ClauseOutcome::Sat(default_model(&BTreeMap::new()))
        } else {
            ClauseOutcome::Unsat
        };
    }
    if variables.len() == 1 {
        let variable = variables.iter().next().unwrap();
        return match solve_one_variable(&normalized, variable) {
            Some(value) => {
                let mut assignments = BTreeMap::new();
                assignments.insert(variable.clone(), Val::Int(value));
                ClauseOutcome::Sat(default_model(&assignments))
            }
            None => ClauseOutcome::Unsat,
        };
    }
    match real_feasible(&normalized) {
        Some(false) => return ClauseOutcome::Unsat,
        None => return ClauseOutcome::Unknown,
        Some(true) => {}
    }
    if variables.len() > 4 {
        return ClauseOutcome::Unknown;
    }
    let values = candidate_values(&normalized);
    let vars: Vec<String> = variables.into_iter().collect();
    let mut chosen = BTreeMap::new();
    let mut combos = 0usize;
    let found = search_assignment(&vars, 0, &values, &normalized, &mut chosen, &mut combos);
    match found {
        Some(()) => {
            let mut assignments = BTreeMap::new();
            for (name, value) in &chosen {
                assignments.insert(name.clone(), *value);
            }
            ClauseOutcome::Sat(default_model(&assignments))
        }
        None => ClauseOutcome::Unknown,
    }
}

fn search_assignment(
    variables: &[String],
    index: usize,
    values: &[i128],
    constraints: &[Lin],
    chosen: &mut BTreeMap<String, Val>,
    combos: &mut usize,
) -> Option<()> {
    if *combos > 20_000 {
        return None;
    }
    if index == variables.len() {
        *combos += 1;
        return satisfy_constraints(constraints, chosen).then_some(());
    }
    let name = &variables[index];
    for value in values {
        chosen.insert(name.clone(), Val::Int(*value));
        if search_assignment(variables, index + 1, values, constraints, chosen, combos).is_some() {
            return Some(());
        }
    }
    chosen.remove(name);
    None
}

fn enumerate_booleans(
    names: &[String],
    index: usize,
    assignment: &mut BTreeMap<String, bool>,
    out: &mut Vec<BTreeMap<String, bool>>,
) {
    if index == names.len() {
        out.push(assignment.clone());
        return;
    }
    assignment.insert(names[index].clone(), false);
    enumerate_booleans(names, index + 1, assignment, out);
    assignment.insert(names[index].clone(), true);
    enumerate_booleans(names, index + 1, assignment, out);
    assignment.remove(&names[index]);
}

pub struct FallbackSolver;

impl FallbackSolver {
    pub fn new() -> Self {
        Self
    }
}

impl Default for FallbackSolver {
    fn default() -> Self {
        Self::new()
    }
}

impl RefinementBackend for FallbackSolver {
    fn backend_id(&self) -> &'static str {
        BACKEND_FALLBACK
    }

    fn profile(&self) -> &'static str {
        SOLVER_PROFILE
    }

    fn version(&self) -> String {
        "fallback-1".into()
    }

    fn check_sat(&self, formula: &Expr, params: &[Param], deadline: Instant) -> SatResult {
        if Instant::now() >= deadline {
            return SatResult::Unknown {
                missing: vec!["fallback solver budget exhausted".into()],
                timed_out: true,
            };
        }
        let Some(prepared) = prepare(formula) else {
            return SatResult::Unknown {
                missing: vec![
                    "fallback solver only supports the linear integer/boolean core".into(),
                ],
                timed_out: false,
            };
        };
        let bool_names: Vec<String> = params
            .iter()
            .filter(|param| param.ty == Type::Bool)
            .map(|param| param.name.clone())
            .collect();
        if bool_names.len() > 12 {
            return SatResult::Unknown {
                missing: vec!["too many boolean variables for the fallback solver".into()],
                timed_out: false,
            };
        }
        let mut assignments = Vec::new();
        let mut current = BTreeMap::new();
        enumerate_booleans(&bool_names, 0, &mut current, &mut assignments);
        let mut unsupported = false;
        for assignment in assignments {
            if Instant::now() >= deadline {
                return SatResult::Unknown {
                    missing: vec!["fallback solver budget exhausted".into()],
                    timed_out: true,
                };
            }
            let substituted = simplify(&substitute_bool(&prepared, &assignment));
            match substituted {
                Expr::Bool(false) => continue,
                Expr::Bool(true) => {
                    let mut model = BTreeMap::new();
                    for param in params {
                        model.insert(
                            param.name.clone(),
                            match param.ty {
                                Type::Int => Val::Int(0),
                                Type::Bool => {
                                    Val::Bool(*assignment.get(&param.name).unwrap_or(&false))
                                }
                            },
                        );
                    }
                    return SatResult::Sat(model);
                }
                other => {
                    let Some(positive) = nnf(&other) else {
                        unsupported = true;
                        continue;
                    };
                    let Some(clauses) = dnf(&positive) else {
                        unsupported = true;
                        continue;
                    };
                    let mut unknown = false;
                    for clause in clauses {
                        match solve_clause(&clause, params) {
                            ClauseOutcome::Sat(mut model) => {
                                for param in params {
                                    if param.ty == Type::Bool {
                                        model.insert(
                                            param.name.clone(),
                                            Val::Bool(
                                                *assignment.get(&param.name).unwrap_or(&false),
                                            ),
                                        );
                                    }
                                }
                                return SatResult::Sat(model);
                            }
                            ClauseOutcome::Unsat => {}
                            ClauseOutcome::Unknown => {
                                unknown = true;
                            }
                        }
                    }
                    if unknown {
                        unsupported = true;
                    }
                }
            }
        }
        if unsupported {
            SatResult::Unknown {
                missing: vec!["fallback solver fragment is outside the exact linear core".into()],
                timed_out: false,
            }
        } else {
            SatResult::Unsat
        }
    }
}

/// Human-readable sorted summary of a model witness.
pub fn model_to_json(model: &BTreeMap<String, Val>) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for (name, value) in model {
        map.insert(name.clone(), value.to_json());
    }
    serde_json::Value::Object(map)
}
