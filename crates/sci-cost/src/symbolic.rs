//! Symbolic cost expressions, iteration bounds, complexity classes and bounds.

use sci_ir::SymbolId;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// An explicit opaque cost that prevents a global bounded claim.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpaqueCost {
    pub reason: String,
    pub symbol: Option<SymbolId>,
}

impl OpaqueCost {
    pub fn new(reason: impl Into<String>, symbol: Option<SymbolId>) -> Self {
        Self {
            reason: reason.into(),
            symbol,
        }
    }
}

/// Symbolic iteration bound extracted from a loop header.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BoundExpr {
    Constant(u64),
    Param(String),
    LenOf(String),
    /// Trip count depends on an enclosing loop induction variable.
    Dependent(String),
    /// Generic substituted size variable (e.g. `len(items)` became `items`).
    Expression(String),
    Unknown {
        reason: String,
    },
}

impl BoundExpr {
    pub fn unknown(reason: impl Into<String>) -> Self {
        Self::Unknown {
            reason: reason.into(),
        }
    }

    pub fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown { .. })
    }

    pub fn variable_name(&self) -> Option<&str> {
        match self {
            Self::Constant(_) | Self::Unknown { .. } => None,
            Self::Param(name)
            | Self::LenOf(name)
            | Self::Dependent(name)
            | Self::Expression(name) => Some(name),
        }
    }

    pub fn to_cost(&self) -> SymbolicCost {
        match self {
            Self::Constant(value) => SymbolicCost::Constant(*value),
            Self::Param(name)
            | Self::LenOf(name)
            | Self::Dependent(name)
            | Self::Expression(name) => SymbolicCost::Variable(name.clone()),
            Self::Unknown { reason } => SymbolicCost::Unknown(OpaqueCost::new(reason, None)),
        }
    }

    pub fn from_cost(cost: &SymbolicCost) -> Self {
        match cost {
            SymbolicCost::Constant(value) => Self::Constant(*value),
            SymbolicCost::Variable(name) => Self::Expression(name.clone()),
            SymbolicCost::Unknown(opaque) => Self::Unknown {
                reason: opaque.reason.clone(),
            },
            other => Self::Expression(other.to_string()),
        }
    }

    pub fn substitute(&self, map: &BTreeMap<String, SymbolicCost>) -> Self {
        match self {
            Self::Constant(_) | Self::Unknown { .. } => self.clone(),
            Self::Param(name)
            | Self::LenOf(name)
            | Self::Dependent(name)
            | Self::Expression(name) => map.get(name).map_or_else(|| self.clone(), Self::from_cost),
        }
    }
}

impl fmt::Display for BoundExpr {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Constant(value) => write!(out, "{value}"),
            Self::Param(name) | Self::Dependent(name) | Self::Expression(name) => {
                out.write_str(name)
            }
            Self::LenOf(name) => write!(out, "len({name})"),
            Self::Unknown { reason } => write!(out, "UNKNOWN({reason})"),
        }
    }
}

/// Algebraic symbolic cost. Canonical constructors flatten, sort and fold
/// constants so equal costs compare equal independently of construction order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SymbolicCost {
    Constant(u64),
    Variable(String),
    Log(Box<SymbolicCost>),
    Add(Vec<SymbolicCost>),
    Mul(Vec<SymbolicCost>),
    Max(Vec<SymbolicCost>),
    BoundedSum {
        var: String,
        upper: BoundExpr,
        body: Box<SymbolicCost>,
    },
    Unknown(OpaqueCost),
}

/// Asymptotic class of a symbolic cost upper bound.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ComplexityClass {
    Constant,
    Logarithmic,
    Linear,
    Linearithmic,
    Quadratic,
    Polynomial(u32),
    Multivariate(BTreeMap<String, u32>),
    MultivariateSum(BTreeMap<String, u32>),
    Unknown,
}

impl ComplexityClass {
    pub fn label(&self) -> String {
        match self {
            Self::Constant => "O(1)".into(),
            Self::Logarithmic => "O(log N)".into(),
            Self::Linear => "O(N)".into(),
            Self::Linearithmic => "O(N log N)".into(),
            Self::Quadratic => "O(N^2)".into(),
            Self::Polynomial(k) => format!("O(N^{k})"),
            Self::Multivariate(exponents) => {
                let letters = ["N", "M", "K", "L", "J", "P", "Q", "R"];
                let mut entries: Vec<(&String, &u32)> =
                    exponents.iter().filter(|(_, power)| **power > 0).collect();
                entries
                    .sort_by(|left, right| right.1.cmp(left.1).then_with(|| left.0.cmp(right.0)));
                let parts: Vec<String> = entries
                    .iter()
                    .enumerate()
                    .map(|(index, (_, power))| {
                        let name = letters
                            .get(index)
                            .map_or_else(|| format!("V{index}"), |name| (*name).to_owned());
                        if **power == 1 {
                            name
                        } else {
                            format!("{name}^{power}")
                        }
                    })
                    .collect();
                if parts.is_empty() {
                    "O(1)".into()
                } else {
                    format!("O({})", parts.join("*"))
                }
            }
            Self::MultivariateSum(exponents) => {
                let letters = ["N", "M", "K", "L", "J", "P", "Q", "R"];
                let mut entries: Vec<(&String, &u32)> =
                    exponents.iter().filter(|(_, power)| **power > 0).collect();
                entries
                    .sort_by(|left, right| right.1.cmp(left.1).then_with(|| left.0.cmp(right.0)));
                let parts: Vec<String> = entries
                    .iter()
                    .enumerate()
                    .map(|(index, (_, power))| {
                        let name = letters
                            .get(index)
                            .map_or_else(|| format!("V{index}"), |name| (*name).to_owned());
                        if **power == 1 {
                            name
                        } else {
                            format!("{name}^{power}")
                        }
                    })
                    .collect();
                if parts.is_empty() {
                    "O(1)".into()
                } else {
                    format!("O({})", parts.join(" + "))
                }
            }
            Self::Unknown => "UNKNOWN".into(),
        }
    }
}

/// Cost unit exposed in `CostBound`.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CostUnit {
    Operations,
    Bytes,
}

impl CostUnit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Operations => "operations",
            Self::Bytes => "bytes",
        }
    }
}

impl fmt::Display for CostUnit {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}

/// Completeness of a cost bound.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CostStatus {
    Bounded,
    Partial,
    Unknown,
}

impl CostStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bounded => "bounded",
            Self::Partial => "partial",
            Self::Unknown => "unknown",
        }
    }
}

/// Lower/upper symbolic envelope for one cost dimension.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CostBound {
    pub lower: Option<SymbolicCost>,
    pub upper: Option<SymbolicCost>,
    pub unit: CostUnit,
    pub variables: Vec<String>,
    pub status: CostStatus,
}

impl CostBound {
    /// Canonical magnitude of the upper bound, see [`SymbolicCost::magnitude_at`].
    pub fn magnitude_at(&self, n: f64, unknown: Option<f64>) -> Option<f64> {
        self.upper.as_ref()?.magnitude_at(n, unknown)
    }

    pub fn bounded(unit: CostUnit, cost: SymbolicCost) -> Self {
        let mut variables = cost.variables();
        variables.sort();
        variables.dedup();
        let status = if cost.is_unknown() {
            CostStatus::Partial
        } else {
            CostStatus::Bounded
        };
        Self {
            lower: None,
            upper: Some(cost),
            unit,
            variables,
            status,
        }
    }

    pub fn with_lower(mut self, lower: SymbolicCost) -> Self {
        self.lower = Some(lower);
        self
    }

    pub fn unknown(unit: CostUnit, reason: impl Into<String>) -> Self {
        Self {
            lower: None,
            upper: Some(SymbolicCost::unknown(reason, None)),
            unit,
            variables: vec![],
            status: CostStatus::Unknown,
        }
    }

    pub fn unknown_with_symbol(
        unit: CostUnit,
        reason: impl Into<String>,
        symbol: Option<SymbolId>,
    ) -> Self {
        Self {
            lower: None,
            upper: Some(SymbolicCost::unknown(reason, symbol)),
            unit,
            variables: vec![],
            status: CostStatus::Unknown,
        }
    }

    pub fn from_upper(unit: CostUnit, upper: SymbolicCost, forced: Option<CostStatus>) -> Self {
        let mut variables = upper.variables();
        variables.sort();
        variables.dedup();
        let status = match forced {
            Some(status) => status,
            None if upper.is_unknown() => CostStatus::Partial,
            None => CostStatus::Bounded,
        };
        Self {
            lower: None,
            upper: Some(upper),
            unit,
            variables,
            status,
        }
    }

    pub fn with_status(mut self, status: CostStatus) -> Self {
        self.status = status;
        self
    }

    pub fn class_label(&self) -> String {
        self.upper
            .as_ref()
            .map_or_else(|| "UNKNOWN".into(), |cost| cost.class_label())
    }

    pub fn complexity(&self) -> ComplexityClass {
        self.upper
            .as_ref()
            .map_or(ComplexityClass::Unknown, |cost| cost.classify())
    }

    pub fn opaque_symbols(&self) -> Vec<SymbolId> {
        let mut out = Vec::new();
        for cost in self.lower.iter().chain(self.upper.iter()) {
            cost.collect_opaque_symbols(&mut out);
        }
        out.sort();
        out.dedup();
        out
    }

    pub fn unknown_reasons(&self) -> Vec<String> {
        let mut out = Vec::new();
        for cost in self.lower.iter().chain(self.upper.iter()) {
            cost.collect_unknown_reasons(&mut out);
        }
        out.sort();
        out.dedup();
        out
    }

    pub fn max_add(&self, other: &Self) -> Self {
        let left = self.upper.clone().unwrap_or(SymbolicCost::Constant(0));
        let right = other.upper.clone().unwrap_or(SymbolicCost::Constant(0));
        let mut forced = None;
        if self.status != CostStatus::Bounded || other.status != CostStatus::Bounded {
            forced = Some(
                if self.upper.as_ref().is_some_and(SymbolicCost::is_unknown)
                    && other.upper.as_ref().is_some_and(SymbolicCost::is_unknown)
                    && left.is_unknown()
                    && right.is_unknown()
                {
                    CostStatus::Unknown
                } else {
                    CostStatus::Partial
                },
            );
        }
        Self::from_upper(self.unit, SymbolicCost::max(vec![left, right]), forced)
    }
}

/// Optimality gap relative to an equivalent, applicable alternative.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OptimalityGap {
    ProvenGain {
        before: CostBound,
        after: CostBound,
        cpu_ratio: Option<String>,
        ram_ratio: Option<String>,
    },
    NoProvenGain {
        reason: String,
    },
    Unknown {
        reason: String,
        symbol: Option<SymbolId>,
    },
}

impl OptimalityGap {
    pub fn no_proven_gain(reason: impl Into<String>) -> Self {
        Self::NoProvenGain {
            reason: reason.into(),
        }
    }

    pub fn is_no_proven_gain(&self) -> bool {
        matches!(self, Self::NoProvenGain { .. })
    }
}

impl SymbolicCost {
    /// Deterministic magnitude at a canonical size `n`: every free size
    /// variable is `n`, `Log` is natural (`ln(max(x, 1))`), `Max` takes the
    /// largest term and `sum_{v < e} f` is bounded by `e * f[v := e]`.
    /// `Unknown` leaves take `unknown`, or make the whole magnitude `None`.
    /// The result is finite and non-negative, saturating at `f64::MAX`.
    pub fn magnitude_at(&self, n: f64, unknown: Option<f64>) -> Option<f64> {
        let x = self.magnitude_in(n, unknown, &mut Vec::new())?;
        (!x.is_nan()).then(|| x.clamp(0.0, f64::MAX))
    }

    fn magnitude_in<'a>(
        &'a self,
        n: f64,
        unknown: Option<f64>,
        bound: &mut Vec<(&'a str, f64)>,
    ) -> Option<f64> {
        let size = |name: &str, bound: &[(&str, f64)]| {
            bound
                .iter()
                .rev()
                .find(|(var, _)| *var == name)
                .map_or(n, |(_, value)| *value)
        };
        Some(
            match self {
                Self::Constant(value) => *value as f64,
                Self::Variable(name) => size(name, bound),
                Self::Log(inner) => inner.magnitude_in(n, unknown, bound)?.max(1.0).ln(),
                Self::Add(terms) => {
                    let mut total = 0.0;
                    for term in terms {
                        total += term.magnitude_in(n, unknown, bound)?;
                    }
                    total
                }
                Self::Mul(factors) => {
                    let mut total = 1.0;
                    for factor in factors {
                        total *= factor.magnitude_in(n, unknown, bound)?;
                    }
                    total
                }
                Self::Max(terms) => {
                    let mut best = 0.0f64;
                    for term in terms {
                        best = best.max(term.magnitude_in(n, unknown, bound)?);
                    }
                    best
                }
                Self::BoundedSum { var, upper, body } => {
                    let trips = match upper {
                        BoundExpr::Constant(value) => *value as f64,
                        BoundExpr::Unknown { .. } => unknown?,
                        other => other.variable_name().map_or(n, |name| size(name, bound)),
                    };
                    bound.push((var.as_str(), trips));
                    let body = body.magnitude_in(n, unknown, bound);
                    bound.pop();
                    trips * body?
                }
                Self::Unknown(_) => unknown?,
            }
            .min(f64::MAX),
        )
    }

    pub fn unknown(reason: impl Into<String>, symbol: Option<SymbolId>) -> Self {
        Self::Unknown(OpaqueCost::new(reason, symbol))
    }

    pub fn constant(value: u64) -> Self {
        Self::Constant(value)
    }

    pub fn variable(name: impl Into<String>) -> Self {
        Self::Variable(name.into())
    }

    pub fn log(inner: Self) -> Self {
        match inner {
            Self::Constant(value) => Self::Constant(if value <= 1 { 0 } else { 1 }),
            other => Self::Log(Box::new(other)),
        }
    }

    pub fn add(items: impl IntoIterator<Item = Self>) -> Self {
        let mut constants = 0u64;
        let mut rest = Vec::new();
        for item in items {
            match item {
                Self::Constant(value) => constants = constants.saturating_add(value),
                Self::Add(inner) => {
                    for part in inner {
                        match part {
                            Self::Constant(value) => constants = constants.saturating_add(value),
                            other => rest.push(other),
                        }
                    }
                }
                other => rest.push(other),
            }
        }
        rest.sort_by_key(Self::canonical_key);
        rest.dedup();
        if constants != 0 {
            rest.push(Self::Constant(constants));
        }
        match rest.len() {
            0 => Self::Constant(0),
            1 => rest.pop().expect("single term"),
            _ => Self::Add(rest),
        }
    }

    pub fn mul(items: impl IntoIterator<Item = Self>) -> Self {
        let mut constant = 1u64;
        let mut rest = Vec::new();
        for item in items {
            match item {
                Self::Constant(value) => constant = constant.saturating_mul(value),
                Self::Mul(inner) => {
                    for part in inner {
                        match part {
                            Self::Constant(value) => constant = constant.saturating_mul(value),
                            other => rest.push(other),
                        }
                    }
                }
                other => rest.push(other),
            }
        }
        if constant == 0 {
            return Self::Constant(0);
        }
        rest.sort_by_key(Self::canonical_key);
        if constant != 1 {
            rest.push(Self::Constant(constant));
            rest.sort_by_key(Self::canonical_key);
        }
        match rest.len() {
            0 => Self::Constant(1),
            1 => rest.pop().expect("single factor"),
            _ => Self::Mul(rest),
        }
    }

    pub fn max(items: impl IntoIterator<Item = Self>) -> Self {
        let mut rest = Vec::new();
        for item in items {
            match item {
                Self::Max(inner) => rest.extend(inner),
                other => rest.push(other),
            }
        }
        rest.sort_by_key(Self::canonical_key);
        rest.dedup();
        if !rest.is_empty() && rest.iter().all(|item| matches!(item, Self::Constant(_))) {
            let value = rest
                .iter()
                .filter_map(|item| match item {
                    Self::Constant(value) => Some(*value),
                    _ => None,
                })
                .max()
                .unwrap_or(0);
            return Self::Constant(value);
        }
        match rest.len() {
            0 => Self::Constant(0),
            1 => rest.pop().expect("single term"),
            _ => Self::Max(rest),
        }
    }

    pub fn scale(self, factor: u64) -> Self {
        Self::mul([Self::Constant(factor), self])
    }

    pub fn sum_over(var: impl Into<String>, bound: &BoundExpr, body: Self) -> Self {
        let var = var.into();
        match bound {
            BoundExpr::Constant(0) => return Self::Constant(0),
            BoundExpr::Unknown { reason } => {
                return Self::unknown(format!("unknown loop bound: {reason}"), None);
            }
            _ => {}
        }
        let body_has_var = body.contains_variable(&var);
        if let BoundExpr::Constant(trips) = bound {
            if !body_has_var {
                return Self::mul([Self::Constant(*trips), body]);
            }
            if *trips <= 16 {
                let terms = (0..*trips).map(|index| {
                    body.clone()
                        .substitute(&BTreeMap::from([(var.clone(), Self::Constant(index))]))
                });
                return Self::add(terms);
            }
        }
        if !body_has_var {
            return Self::mul([body, bound.to_cost()]);
        }
        if body.is_unknown() {
            return body;
        }
        Self::BoundedSum {
            var,
            upper: bound.clone(),
            body: Box::new(body),
        }
    }

    pub fn substitute(&self, map: &BTreeMap<String, SymbolicCost>) -> Self {
        match self {
            Self::Constant(_) => self.clone(),
            Self::Variable(name) => map.get(name).cloned().unwrap_or_else(|| self.clone()),
            Self::Log(inner) => Self::log(inner.substitute(map)),
            Self::Add(terms) => Self::add(
                terms
                    .iter()
                    .map(|term| term.substitute(map))
                    .collect::<Vec<_>>(),
            ),
            Self::Mul(factors) => Self::mul(
                factors
                    .iter()
                    .map(|factor| factor.substitute(map))
                    .collect::<Vec<_>>(),
            ),
            Self::Max(terms) => Self::max(
                terms
                    .iter()
                    .map(|term| term.substitute(map))
                    .collect::<Vec<_>>(),
            ),
            Self::BoundedSum { var, upper, body } => {
                let upper = upper.substitute(map);
                let body = body.substitute(map);
                Self::sum_over(var.clone(), &upper, body)
            }
            Self::Unknown(_) => self.clone(),
        }
    }

    pub fn is_unknown(&self) -> bool {
        match self {
            Self::Unknown(_) => true,
            Self::Constant(_) | Self::Variable(_) => false,
            Self::Log(inner) | Self::BoundedSum { body: inner, .. } => inner.is_unknown(),
            Self::Add(terms) | Self::Mul(terms) | Self::Max(terms) => {
                terms.iter().any(Self::is_unknown)
            }
        }
    }

    pub fn is_constant(&self) -> bool {
        matches!(self, Self::Constant(_))
    }

    pub fn is_zero(&self) -> bool {
        matches!(self, Self::Constant(0))
    }

    pub fn constant_value(&self) -> Option<u64> {
        match self {
            Self::Constant(value) => Some(*value),
            _ => None,
        }
    }

    pub fn contains_variable(&self, name: &str) -> bool {
        match self {
            Self::Constant(_) | Self::Unknown(_) => false,
            Self::Variable(variable) => variable == name,
            Self::Log(inner) => inner.contains_variable(name),
            Self::BoundedSum { var, upper, body } => {
                var == name || upper.variable_name() == Some(name) || body.contains_variable(name)
            }
            Self::Add(terms) | Self::Mul(terms) | Self::Max(terms) => {
                terms.iter().any(|term| term.contains_variable(name))
            }
        }
    }

    pub fn variables(&self) -> Vec<String> {
        let mut set = BTreeSet::new();
        self.collect_variables(&mut set);
        set.into_iter().collect()
    }

    fn collect_variables(&self, out: &mut BTreeSet<String>) {
        match self {
            Self::Constant(_) | Self::Unknown(_) => {}
            Self::Variable(name) => {
                out.insert(name.clone());
            }
            Self::Log(inner) => inner.collect_variables(out),
            Self::Add(terms) | Self::Mul(terms) | Self::Max(terms) => {
                for term in terms {
                    term.collect_variables(out);
                }
            }
            Self::BoundedSum { var, upper, body } => {
                body.collect_variables(out);
                if let Some(name) = upper.variable_name() {
                    out.insert(name.to_owned());
                } else {
                    out.insert(var.clone());
                }
            }
        }
    }

    pub fn collect_opaque_symbols(&self, out: &mut Vec<SymbolId>) {
        match self {
            Self::Unknown(opaque) => {
                if let Some(symbol) = &opaque.symbol {
                    out.push(symbol.clone());
                }
            }
            Self::Log(inner) | Self::BoundedSum { body: inner, .. } => {
                inner.collect_opaque_symbols(out);
            }
            Self::Add(terms) | Self::Mul(terms) | Self::Max(terms) => {
                for term in terms {
                    term.collect_opaque_symbols(out);
                }
            }
            Self::Constant(_) | Self::Variable(_) => {}
        }
    }

    pub fn collect_unknown_reasons(&self, out: &mut Vec<String>) {
        match self {
            Self::Unknown(opaque) => out.push(opaque.reason.clone()),
            Self::Log(inner) | Self::BoundedSum { body: inner, .. } => {
                inner.collect_unknown_reasons(out);
            }
            Self::Add(terms) | Self::Mul(terms) | Self::Max(terms) => {
                for term in terms {
                    term.collect_unknown_reasons(out);
                }
            }
            Self::Constant(_) | Self::Variable(_) => {}
        }
    }

    pub fn opaque_symbols(&self) -> Vec<SymbolId> {
        let mut out = Vec::new();
        self.collect_opaque_symbols(&mut out);
        out.sort();
        out.dedup();
        out
    }

    pub fn classify(&self) -> ComplexityClass {
        let mut terms = Vec::new();
        if self.to_terms(&mut terms).is_err() {
            return ComplexityClass::Unknown;
        }
        if terms.is_empty() {
            return ComplexityClass::Constant;
        }
        let max_degree = terms
            .iter()
            .map(|term| term.monomial.values().sum::<u32>())
            .max()
            .unwrap_or(0);
        let max_terms: Vec<&ClassTerm> = terms
            .iter()
            .filter(|term| term.monomial.values().sum::<u32>() == max_degree)
            .collect();
        if max_degree == 0 {
            let logs: BTreeSet<_> = max_terms
                .iter()
                .flat_map(|term| term.logs.keys().cloned())
                .collect();
            if logs.is_empty() {
                return ComplexityClass::Constant;
            }
            return ComplexityClass::Logarithmic;
        }
        let mut variables = BTreeSet::new();
        for term in &max_terms {
            variables.extend(term.monomial.keys().cloned());
            variables.extend(term.logs.keys().cloned());
        }
        if variables.len() == 1 {
            let variable = variables.iter().next().expect("one variable");
            let mut best_degree = 0;
            let mut has_log = false;
            for term in &max_terms {
                let degree = term.monomial.get(variable).copied().unwrap_or(0)
                    + term.logs.get(variable).copied().unwrap_or(0);
                let mono_degree = term.monomial.values().sum::<u32>();
                if mono_degree > best_degree {
                    best_degree = mono_degree;
                }
                if term.logs.contains_key(variable) {
                    has_log = true;
                }
                let _ = degree;
            }
            if has_log {
                if best_degree == 0 {
                    return ComplexityClass::Logarithmic;
                }
                if best_degree == 1 {
                    return ComplexityClass::Linearithmic;
                }
            }
            return match best_degree {
                1 => ComplexityClass::Linear,
                2 => ComplexityClass::Quadratic,
                other => ComplexityClass::Polynomial(other),
            };
        }
        let additive = max_terms
            .iter()
            .all(|term| term.monomial.len() <= 1 && term.logs.is_empty());
        let mut exponents = BTreeMap::new();
        for term in &max_terms {
            for (name, power) in term.monomial.iter().chain(term.logs.iter()) {
                let slot = exponents.entry(name.clone()).or_insert(0u32);
                *slot = (*slot).max(*power);
            }
        }
        if additive {
            ComplexityClass::MultivariateSum(exponents)
        } else {
            ComplexityClass::Multivariate(exponents)
        }
    }

    pub fn class_label(&self) -> String {
        self.classify().label()
    }

    fn to_terms(&self, out: &mut Vec<ClassTerm>) -> Result<(), OpaqueCost> {
        match self {
            Self::Constant(value) => {
                if *value != 0 {
                    out.push(ClassTerm::constant());
                }
                Ok(())
            }
            Self::Variable(name) => {
                let mut monomial = BTreeMap::new();
                monomial.insert(name.clone(), 1);
                out.push(ClassTerm {
                    monomial,
                    logs: BTreeMap::new(),
                });
                Ok(())
            }
            Self::Log(inner) => {
                if let Self::Variable(name) = inner.as_ref() {
                    let mut logs = BTreeMap::new();
                    logs.insert(name.clone(), 1);
                    out.push(ClassTerm {
                        monomial: BTreeMap::new(),
                        logs,
                    });
                    return Ok(());
                }
                let mut inner_terms = Vec::new();
                inner.to_terms(&mut inner_terms)?;
                let degree: u32 = inner_terms
                    .iter()
                    .map(|term| term.monomial.values().sum::<u32>())
                    .max()
                    .unwrap_or(0);
                if degree <= 1 {
                    out.push(ClassTerm {
                        monomial: BTreeMap::new(),
                        logs: BTreeMap::from([(inner.to_string(), 1)]),
                    });
                    return Ok(());
                }
                // log(N^k) is logarithmic; represent by a single log marker on
                // the first variable to preserve O(log N) classification.
                let name = inner
                    .variables()
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| "log".into());
                out.push(ClassTerm {
                    monomial: BTreeMap::new(),
                    logs: BTreeMap::from([(name, 1)]),
                });
                Ok(())
            }
            Self::Add(terms) => {
                for term in terms {
                    term.to_terms(out)?;
                }
                Ok(())
            }
            Self::Mul(factors) => {
                let mut product = vec![ClassTerm::constant()];
                for factor in factors {
                    let mut one = Vec::new();
                    factor.to_terms(&mut one)?;
                    let mut next = Vec::new();
                    for left in &product {
                        for right in &one {
                            next.push(left.multiply(right));
                        }
                    }
                    if next.len() > 64 {
                        next.truncate(64);
                    }
                    product = next;
                }
                out.extend(product);
                Ok(())
            }
            Self::Max(terms) => {
                let mut all = Vec::new();
                for term in terms {
                    term.to_terms(&mut all)?;
                }
                if let Some(best) = all.into_iter().max_by_key(|term| term.rank_key()) {
                    out.push(best);
                }
                Ok(())
            }
            Self::BoundedSum { var, upper, body } => {
                if let BoundExpr::Unknown { reason } = upper {
                    return Err(OpaqueCost::new(
                        format!("unknown loop bound: {reason}"),
                        None,
                    ));
                }
                let mut body_terms = Vec::new();
                body.to_terms(&mut body_terms)?;
                if let BoundExpr::Constant(_) = upper {
                    out.extend(body_terms);
                    return Ok(());
                }
                let upper_var = upper.variable_name().unwrap_or(var.as_str());
                for mut term in body_terms {
                    let exponent = term.monomial.remove(var).unwrap_or(0);
                    let added = exponent + 1;
                    *term.monomial.entry(upper_var.to_owned()).or_insert(0) += added;
                    out.push(term);
                }
                Ok(())
            }
            Self::Unknown(opaque) => Err(opaque.clone()),
        }
    }

    pub fn canonical_key(&self) -> String {
        self.to_string()
    }
}

#[derive(Clone, Debug)]
struct ClassTerm {
    monomial: BTreeMap<String, u32>,
    logs: BTreeMap<String, u32>,
}

impl ClassTerm {
    fn constant() -> Self {
        Self {
            monomial: BTreeMap::new(),
            logs: BTreeMap::new(),
        }
    }

    fn multiply(&self, other: &Self) -> Self {
        let mut monomial = self.monomial.clone();
        for (name, power) in &other.monomial {
            *monomial.entry(name.clone()).or_insert(0) += power;
        }
        let mut logs = self.logs.clone();
        for (name, power) in &other.logs {
            *logs.entry(name.clone()).or_insert(0) += power;
        }
        Self { monomial, logs }
    }

    fn rank_key(&self) -> (u32, usize, usize, Vec<(String, u32)>) {
        (
            self.monomial.values().sum(),
            self.monomial.len(),
            self.logs.values().map(|value| *value as usize).sum(),
            self.monomial
                .iter()
                .map(|(name, power)| (name.clone(), *power))
                .collect(),
        )
    }
}

impl fmt::Display for SymbolicCost {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Constant(value) => write!(out, "{value}"),
            Self::Variable(name) => out.write_str(name),
            Self::Log(inner) => write!(out, "log({inner})"),
            Self::Add(terms) => {
                let parts: Vec<String> = terms
                    .iter()
                    .map(|term| match term {
                        Self::Add(_) => format!("({term})"),
                        _ => term.to_string(),
                    })
                    .collect();
                write!(out, "{}", parts.join(" + "))
            }
            Self::Mul(factors) => {
                let parts: Vec<String> = factors
                    .iter()
                    .map(|factor| match factor {
                        Self::Add(_) | Self::BoundedSum { .. } | Self::Max(_) => {
                            format!("({factor})")
                        }
                        _ => factor.to_string(),
                    })
                    .collect();
                write!(out, "{}", parts.join(" * "))
            }
            Self::Max(terms) => {
                let parts: Vec<String> = terms.iter().map(ToString::to_string).collect();
                write!(out, "max({})", parts.join(", "))
            }
            Self::BoundedSum { var, upper, body } => {
                write!(out, "sum_{{{var} < {upper}}} ({body})")
            }
            Self::Unknown(opaque) => match &opaque.symbol {
                Some(symbol) => write!(out, "UNKNOWN({}, symbol {symbol})", opaque.reason),
                None => write!(out, "UNKNOWN({})", opaque.reason),
            },
        }
    }
}
