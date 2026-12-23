//! Strict translator from a pure intraprocedural Python subset to typed
//! integer/boolean expressions and SMT-LIB2.

use crate::expr::{simplify, CmpOp, Expr, Type};
use sci_frontend_py::PythonFrontend;
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

/// Canonical, strictly parsed domain for the proof obligation.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Domain {
    pub types: BTreeMap<String, Type>,
    pub predicates: Vec<DomainPredicate>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DomainPredicate {
    pub lhs: String,
    pub op: CmpOp,
    pub rhs: DomainValue,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DomainValue {
    Int(i128),
    Bool(bool),
    Var(String),
}

impl DomainPredicate {
    pub fn render(&self) -> String {
        let rhs = match &self.rhs {
            DomainValue::Int(value) => value.to_string(),
            DomainValue::Bool(value) => {
                if *value {
                    "true".into()
                } else {
                    "false".into()
                }
            }
            DomainValue::Var(name) => name.clone(),
        };
        format!("{} {} {}", self.lhs, self.op.as_str(), rhs)
    }
}

impl Domain {
    pub fn is_empty(&self) -> bool {
        self.types.is_empty() && self.predicates.is_empty()
    }

    pub fn canonical(&self) -> String {
        let mut parts = Vec::new();
        for (name, ty) in &self.types {
            parts.push(format!("{name}: {}", ty.as_str()));
        }
        let mut predicates: Vec<String> = self
            .predicates
            .iter()
            .map(DomainPredicate::render)
            .collect();
        predicates.sort();
        predicates.dedup();
        parts.extend(predicates);
        parts.join("; ")
    }
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(chars.next(), Some(c) if c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

fn parse_type(text: &str) -> Result<Type, String> {
    match text.trim() {
        "int" | "Int" => Ok(Type::Int),
        "bool" | "Bool" => Ok(Type::Bool),
        other => Err(format!("unsupported scalar annotation type: {other}")),
    }
}

/// Parse every domain entry strictly. Any unknown predicate or syntax error is
/// rejected; an unrecognized predicate is never silently dropped.
pub fn parse_domain(entries: &[String]) -> Result<Domain, String> {
    let mut domain = Domain::default();
    for raw in entries {
        for piece in raw.split(',') {
            let entry = piece.trim();
            if entry.is_empty() {
                continue;
            }
            if entry.starts_with("external(") || entry.contains("external(") {
                return Err(format!("unsupported external domain predicate: {entry}"));
            }
            if let Some((name, ty)) = entry.split_once(':') {
                let name = name.trim();
                if !is_identifier(name) {
                    return Err(format!("invalid domain variable: {name}"));
                }
                let ty = parse_type(ty)?;
                if let Some(previous) = domain.types.insert(name.to_string(), ty) {
                    if previous != ty {
                        return Err(format!("conflicting domain type for {name}"));
                    }
                }
                continue;
            }
            let operators = ["<=", ">=", "==", "!=", "<", ">"];
            let mut parsed = None;
            for token in operators {
                if let Some(index) = entry.find(token) {
                    let lhs = entry[..index].trim();
                    let rhs = entry[index + token.len()..].trim();
                    if lhs.is_empty() || rhs.is_empty() {
                        return Err(format!("malformed domain predicate: {entry}"));
                    }
                    parsed = Some((lhs, token, rhs));
                    break;
                }
            }
            let Some((lhs, token, rhs)) = parsed else {
                return Err(format!("unsupported domain predicate: {entry}"));
            };
            if !is_identifier(lhs) {
                return Err(format!("invalid domain variable: {lhs}"));
            }
            let op = match token {
                "<=" => CmpOp::Le,
                ">=" => CmpOp::Ge,
                "==" => CmpOp::Eq,
                "!=" => CmpOp::Ne,
                "<" => CmpOp::Lt,
                ">" => CmpOp::Gt,
                _ => unreachable!(),
            };
            let value = if rhs == "true" {
                DomainValue::Bool(true)
            } else if rhs == "false" {
                DomainValue::Bool(false)
            } else if is_identifier(rhs) {
                DomainValue::Var(rhs.to_string())
            } else if let Ok(number) = rhs.parse::<i128>() {
                DomainValue::Int(number)
            } else {
                return Err(format!("unsupported domain predicate: {entry}"));
            };
            domain.predicates.push(DomainPredicate {
                lhs: lhs.to_string(),
                op,
                rhs: value,
            });
        }
    }
    Ok(domain)
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub ty: Type,
}

#[derive(Clone, Debug)]
pub struct FunctionModel {
    pub params: Vec<Param>,
    pub return_type: Type,
    pub ret: Expr,
    pub defined: Expr,
    pub guard_constants: Vec<i128>,
    pub annotated_params: BTreeSet<String>,
    /// Verified `python/*` probe cells the SMT model of this function relies
    /// on (see [`MODEL_LAWS`]); the verifier refuses to conclude unless each
    /// one is permitted.
    pub laws: BTreeSet<String>,
}

/// Probe cells assumed by every SMT model: exact integer equality of results.
pub const MODEL_LAWS: [&str; 1] = ["python/egalite/law/exact-int-equality"];

/// Probe cells assumed by one source operator of the translator.
pub fn operator_laws(operator: &str) -> &'static [&'static str] {
    match operator {
        "+" => &[
            "python/entiers/law/exact-add",
            "python/loop-v3/op/py.operator.+",
        ],
        "-" => &[
            "python/entiers/law/exact-add",
            "python/loop-v3/op/py.operator.-",
        ],
        "*" => &[
            "python/entiers/law/exact-mul",
            "python/loop-v3/op/py.operator.*",
        ],
        "neg" => &["python/entiers/law/exact-neg"],
        "//" => &[
            "python/division/law/floor-quotient",
            "python/division_par_zero/law/int-zero-abrupt",
            "python/loop-v3/op/py.operator.//",
        ],
        "%" => &[
            "python/division/law/remainder-floor",
            "python/division_par_zero/law/int-zero-abrupt",
            "python/loop-v3/op/py.operator.%",
        ],
        "not" => &["python/loop-v3/op/py.not_operator"],
        "<" => &["python/loop-v3/op/py.operator.<"],
        "<=" => &["python/loop-v3/op/py.operator.<="],
        ">" => &["python/loop-v3/op/py.operator.>"],
        ">=" => &["python/loop-v3/op/py.operator.>="],
        "==" => &["python/loop-v3/op/py.operator.=="],
        "!=" => &["python/loop-v3/op/py.operator.!="],
        _ => &[],
    }
}

#[derive(Clone, Debug)]
pub struct Signature {
    pub params: Vec<(String, Option<Type>)>,
    pub return_type: Option<Type>,
}

fn node_text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    &source[node.byte_range()]
}

fn parse_tree(source: &str) -> Result<sci_frontend_py::Tree, String> {
    let mut frontend = PythonFrontend::new();
    let parsed = frontend.parse("<verify>", source);
    let tree = parsed.tree().clone();
    let root = tree.root_node();
    if root.has_error() {
        return Err("Python source does not parse cleanly".into());
    }
    Ok(tree)
}

fn function_node<'a>(root: Node<'a>) -> Result<Node<'a>, String> {
    let mut functions = Vec::new();
    let mut cursor = root.walk();
    for child in root.named_children(&mut cursor) {
        match child.kind() {
            "comment" => {}
            "function_definition" => functions.push(child),
            _ => return Err("source must contain only one complete function definition".into()),
        }
    }
    if functions.len() != 1 {
        return Err("source must contain exactly one complete function definition".into());
    }
    Ok(functions[0])
}

fn typed_parameter(node: Node<'_>, source: &str) -> Result<(String, Option<Type>), String> {
    match node.kind() {
        "identifier" => Ok((node_text(node, source).to_string(), None)),
        "typed_parameter" => {
            let name_node = node
                .named_child(0)
                .ok_or_else(|| "missing typed parameter name".to_string())?;
            if name_node.kind() != "identifier" {
                return Err("unsupported parameter shape".into());
            }
            let name = node_text(name_node, source).to_string();
            let ty_node = node
                .child_by_field_name("type")
                .or_else(|| node.named_child(1))
                .ok_or_else(|| "missing parameter annotation".to_string())?;
            let ty = parse_type(node_text(ty_node, source))?;
            Ok((name, Some(ty)))
        }
        "default_parameter" | "typed_default_parameter" => {
            Err("default parameter values are outside the pure subset".into())
        }
        other => Err(format!("unsupported parameter kind: {other}")),
    }
}

fn parse_signature_from(node: Node<'_>, source: &str) -> Result<Signature, String> {
    if !node_text(node, source).starts_with("def ") {
        return Err("function boundary must start with a plain def".into());
    }
    let parameters = node
        .child_by_field_name("parameters")
        .ok_or_else(|| "missing parameter list".to_string())?;
    let mut params = Vec::new();
    let mut cursor = parameters.walk();
    for child in parameters.named_children(&mut cursor) {
        if child.kind() == "comment" {
            continue;
        }
        params.push(typed_parameter(child, source)?);
    }
    let return_type = match node.child_by_field_name("return_type") {
        Some(annotation) => Some(parse_type(node_text(annotation, source))?),
        None => None,
    };
    Ok(Signature {
        params,
        return_type,
    })
}

pub fn parse_signature(source: &str) -> Result<Signature, String> {
    let tree = parse_tree(source)?;
    let root = tree.root_node();
    let function = function_node(root)?;
    parse_signature_from(function, source)
}

#[derive(Clone, Debug)]
struct ParamState {
    name: String,
    ty: Option<Type>,
}

#[derive(Clone)]
struct Flow {
    env: BTreeMap<String, Expr>,
    path_cond: Expr,
    pending: Vec<(Expr, Expr)>,
    falls: bool,
}

pub struct Translator<'a> {
    source: &'a str,
    params: Vec<ParamState>,
    param_index: BTreeMap<String, usize>,
    aliases: BTreeMap<String, String>,
    known_types: BTreeMap<String, Type>,
    expected_return: Option<Type>,
    guard_constants: BTreeSet<i128>,
    annotated_params: BTreeSet<String>,
    laws: BTreeSet<String>,
}

impl<'a> Translator<'a> {
    fn require(&mut self, operator: &str) {
        self.laws
            .extend(operator_laws(operator).iter().map(|key| (*key).to_owned()));
    }

    fn new(
        source: &'a str,
        signature: &Signature,
        domain: &Domain,
        canonical_names: Option<&[String]>,
        known_types: Option<&BTreeMap<String, Type>>,
    ) -> Result<Self, String> {
        let names: Vec<String> = match canonical_names {
            Some(names) => {
                if names.len() != signature.params.len() {
                    return Err("parameter count differs between functions".into());
                }
                names.to_vec()
            }
            None => signature
                .params
                .iter()
                .map(|(name, _)| name.clone())
                .collect(),
        };
        let mut unique = BTreeSet::new();
        for name in &names {
            if !unique.insert(name.clone()) {
                return Err(format!("duplicate parameter name: {name}"));
            }
        }
        let mut aliases = BTreeMap::new();
        let mut params = Vec::new();
        let mut param_index = BTreeMap::new();
        let mut annotated_params = BTreeSet::new();
        for (index, (source_name, annotation)) in signature.params.iter().enumerate() {
            let canonical = names[index].clone();
            if !is_identifier(&canonical) {
                return Err(format!("invalid parameter name: {canonical}"));
            }
            aliases.insert(source_name.clone(), canonical.clone());
            let domain_type = domain.types.get(&canonical).copied();
            if let (Some(a), Some(d)) = (*annotation, domain_type) {
                if a != d {
                    return Err(format!(
                        "annotation and domain disagree for parameter {canonical}"
                    ));
                }
            }
            let declared = annotation.or(domain_type);
            if annotation.is_some() {
                annotated_params.insert(canonical.clone());
            }
            param_index.insert(canonical.clone(), index);
            params.push(ParamState {
                name: canonical,
                ty: declared,
            });
        }
        for name in domain.types.keys() {
            if !param_index.contains_key(name) {
                return Err(format!("domain references unknown parameter: {name}"));
            }
        }
        let mut translator = Self {
            source,
            params,
            param_index,
            aliases,
            known_types: known_types.cloned().unwrap_or_default(),
            expected_return: signature.return_type,
            guard_constants: BTreeSet::new(),
            laws: MODEL_LAWS.iter().map(|key| (*key).to_owned()).collect(),
            annotated_params,
        };
        // Domain type declarations and predicates constrain parameter types.
        for predicate in &domain.predicates {
            translator.apply_domain_predicate_types(predicate)?;
        }
        // Known types from the opposite side pre-populate only when compatible.
        let known: Vec<(String, Type)> = translator
            .known_types
            .iter()
            .map(|(name, ty)| (name.clone(), *ty))
            .collect();
        for (name, ty) in known {
            if translator.param_index.contains_key(&name) {
                translator.require_type(&name, ty)?;
            }
        }
        Ok(translator)
    }

    fn require_type(&mut self, name: &str, ty: Type) -> Result<(), String> {
        let Some(&index) = self.param_index.get(name) else {
            return Ok(());
        };
        let state = &mut self.params[index];
        if let Some(existing) = state.ty {
            if existing != ty {
                return Err(format!(
                    "ambiguous or conflicting type for parameter {name}: {} vs {}",
                    existing.as_str(),
                    ty.as_str()
                ));
            }
        } else {
            state.ty = Some(ty);
        }
        Ok(())
    }

    fn apply_domain_predicate_types(&mut self, predicate: &DomainPredicate) -> Result<(), String> {
        if !self.param_index.contains_key(&predicate.lhs) {
            return Err(format!(
                "domain predicate references unknown parameter: {}",
                predicate.lhs
            ));
        }
        let rhs_index = match &predicate.rhs {
            DomainValue::Var(name) => {
                if !self.param_index.contains_key(name) {
                    return Err(format!(
                        "domain predicate references unknown parameter: {name}"
                    ));
                }
                Some(*self.param_index.get(name).unwrap())
            }
            _ => None,
        };
        let relational = matches!(predicate.op, CmpOp::Lt | CmpOp::Le | CmpOp::Gt | CmpOp::Ge);
        match &predicate.rhs {
            DomainValue::Int(_) => {
                self.require_type(&predicate.lhs, Type::Int)?;
            }
            DomainValue::Bool(_) => {
                if relational {
                    return Err("relational domain predicate on boolean value".into());
                }
                self.require_type(&predicate.lhs, Type::Bool)?;
            }
            DomainValue::Var(name) => {
                let lhs_ty = self.params[*self.param_index.get(&predicate.lhs).unwrap()].ty;
                let rhs_ty = self.params[rhs_index.unwrap()].ty;
                if relational {
                    self.require_type(&predicate.lhs, Type::Int)?;
                    self.require_type(name, Type::Int)?;
                } else {
                    match (lhs_ty, rhs_ty) {
                        (Some(a), Some(b)) if a != b => {
                            return Err(format!(
                                "domain predicate compares {} and {} with different types",
                                predicate.lhs, name
                            ));
                        }
                        (Some(a), None) => self.require_type(name, a)?,
                        (None, Some(b)) => self.require_type(&predicate.lhs, b)?,
                        (None, None) => {
                            self.require_type(&predicate.lhs, Type::Int)?;
                            self.require_type(name, Type::Int)?;
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }

    fn param_var(&mut self, canonical: &str, expected: Option<Type>) -> Result<Expr, String> {
        if let Some(ty) = expected {
            self.require_type(canonical, ty)?;
        }
        let index = *self
            .param_index
            .get(canonical)
            .ok_or_else(|| format!("unknown identifier: {canonical}"))?;
        if self.params[index].ty.is_none() {
            // An unconstrained scalar parameter defaults to an explicit integer
            // assumption listed in the proof assumptions.
            self.params[index].ty = Some(Type::Int);
        }
        let ty = self.params[index].ty.unwrap();
        Ok(Expr::Var(canonical.to_string(), ty))
    }

    fn resolve_name(&self, name: &str) -> String {
        self.aliases
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_string())
    }

    fn peek_type(&self, node: Node<'_>, env: &BTreeMap<String, Expr>) -> Option<Type> {
        match node.kind() {
            "integer" => Some(Type::Int),
            "true" | "false" => Some(Type::Bool),
            "identifier" => {
                let name = node_text(node, self.source);
                let canonical = self.resolve_name(name);
                if let Some(expr) = env.get(&canonical) {
                    Some(expr.ty())
                } else if let Ok(index) = self.param_index.get(&canonical).ok_or(()) {
                    self.params[*index].ty
                } else {
                    env.get(name).map(Expr::ty)
                }
            }
            "parenthesized_expression" => node
                .named_child(0)
                .and_then(|child| self.peek_type(child, env)),
            "binary_operator" => Some(Type::Int),
            "unary_operator" => Some(Type::Int),
            "not_operator" | "boolean_operator" | "comparison_operator" => Some(Type::Bool),
            "conditional_expression" => node
                .named_child(0)
                .and_then(|child| self.peek_type(child, env)),
            _ => None,
        }
    }

    fn parse_int_literal(&self, node: Node<'_>) -> Result<i128, String> {
        let raw = node_text(node, self.source).replace('_', "");
        raw.parse::<i128>()
            .map_err(|_| format!("unsupported integer literal: {raw}"))
    }

    fn record_guard_constants(&mut self, node: Node<'_>) {
        if node.kind() == "integer" {
            if let Ok(value) = node_text(node, self.source)
                .replace('_', "")
                .parse::<i128>()
            {
                self.guard_constants.insert(value);
            }
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.record_guard_constants(child);
        }
    }

    fn translate_expr(
        &mut self,
        node: Node<'_>,
        env: &BTreeMap<String, Expr>,
        expected: Option<Type>,
    ) -> Result<Expr, String> {
        let expr = match node.kind() {
            "integer" => Expr::Int(self.parse_int_literal(node)?),
            "true" => Expr::Bool(true),
            "false" => Expr::Bool(false),
            "identifier" => {
                let raw = node_text(node, self.source);
                let canonical = self.resolve_name(raw);
                if let Some(value) = env.get(&canonical) {
                    value.clone()
                } else if self.param_index.contains_key(&canonical) {
                    self.param_var(&canonical, expected)?
                } else if let Some(value) = env.get(raw) {
                    value.clone()
                } else {
                    return Err(format!("unknown identifier: {raw}"));
                }
            }
            "parenthesized_expression" => {
                let child = node
                    .named_child(0)
                    .ok_or_else(|| "empty parenthesized expression".to_string())?;
                self.translate_expr(child, env, expected)?
            }
            "binary_operator" => {
                let left_node = node
                    .child_by_field_name("left")
                    .ok_or_else(|| "binary operator missing left operand".to_string())?;
                let right_node = node
                    .child_by_field_name("right")
                    .ok_or_else(|| "binary operator missing right operand".to_string())?;
                let operator = node
                    .child_by_field_name("operator")
                    .map(|op| node_text(op, self.source))
                    .unwrap_or_default();
                let left = self.translate_expr(left_node, env, Some(Type::Int))?;
                let right = self.translate_expr(right_node, env, Some(Type::Int))?;
                self.require(operator);
                match operator {
                    "+" => Expr::add(vec![left, right]),
                    "-" => Expr::sub(left, right),
                    "*" => Expr::mul(left, right),
                    "//" => simplify(&Expr::Div(Box::new(left), Box::new(right))),
                    "%" => simplify(&Expr::Mod(Box::new(left), Box::new(right))),
                    "/" | "**" | "@" | "<<" | ">>" | "&" | "|" | "^" => {
                        return Err(format!("unsupported arithmetic operator: {operator}"));
                    }
                    other => return Err(format!("unsupported binary operator: {other}")),
                }
            }
            "unary_operator" => {
                let argument_node = node
                    .child_by_field_name("argument")
                    .ok_or_else(|| "unary operator missing argument".to_string())?;
                let operator = node
                    .child_by_field_name("operator")
                    .map(|op| node_text(op, self.source))
                    .unwrap_or_default();
                let argument = self.translate_expr(argument_node, env, Some(Type::Int))?;
                if operator == "-" {
                    self.require("neg");
                }
                match operator {
                    "-" => Expr::neg(argument),
                    "+" => argument,
                    "~" => return Err("unsupported bitwise operator: ~".into()),
                    other => return Err(format!("unsupported unary operator: {other}")),
                }
            }
            "not_operator" => {
                let argument_node = node
                    .child_by_field_name("argument")
                    .ok_or_else(|| "not operator missing argument".to_string())?;
                let argument = self.translate_expr(argument_node, env, Some(Type::Bool))?;
                self.require("not");
                Expr::not(argument)
            }
            "boolean_operator" => {
                let left_node = node
                    .child_by_field_name("left")
                    .ok_or_else(|| "boolean operator missing left operand".to_string())?;
                let right_node = node
                    .child_by_field_name("right")
                    .ok_or_else(|| "boolean operator missing right operand".to_string())?;
                let operator = node
                    .child_by_field_name("operator")
                    .map(|op| node_text(op, self.source))
                    .unwrap_or_default();
                let left = self.translate_expr(left_node, env, Some(Type::Bool))?;
                let right = self.translate_expr(right_node, env, Some(Type::Bool))?;
                match operator {
                    "and" => Expr::and(vec![left, right]),
                    "or" => Expr::or(vec![left, right]),
                    other => return Err(format!("unsupported boolean operator: {other}")),
                }
            }
            "comparison_operator" => self.translate_comparison(node, env)?,
            "conditional_expression" => {
                let consequence = node
                    .named_child(0)
                    .ok_or_else(|| "conditional expression missing consequence".to_string())?;
                let condition = node
                    .named_child(1)
                    .ok_or_else(|| "conditional expression missing condition".to_string())?;
                let alternative = node
                    .named_child(2)
                    .ok_or_else(|| "conditional expression missing alternative".to_string())?;
                let condition = self.translate_expr(condition, env, Some(Type::Bool))?;
                let branch_hint = expected.or_else(|| {
                    self.peek_type(consequence, env)
                        .or_else(|| self.peek_type(alternative, env))
                });
                let then = self.translate_expr(consequence, env, branch_hint)?;
                let otherwise = self.translate_expr(alternative, env, Some(then.ty()))?;
                if then.ty() != otherwise.ty() {
                    return Err("conditional expression branches have different types".into());
                }
                Expr::ite(condition, then, otherwise)
            }
            "call" => return Err("opaque or dynamic call is not supported".into()),
            "attribute" => return Err("attribute access and aliasing are not supported".into()),
            "subscript" => return Err("subscript access is not supported".into()),
            "float"
            | "string"
            | "concatenated_string"
            | "list"
            | "tuple"
            | "dictionary"
            | "set"
            | "list_comprehension"
            | "dictionary_comprehension"
            | "set_comprehension"
            | "generator_expression"
            | "lambda"
            | "named_expression"
            | "await"
            | "yield"
            | "slice"
            | "ellipsis" => {
                return Err(format!("unsupported expression kind: {}", node.kind()));
            }
            other => return Err(format!("unsupported expression kind: {other}")),
        };
        if let Some(wanted) = expected {
            if expr.ty() != wanted {
                return Err(format!(
                    "type mismatch: expected {}, found {}",
                    wanted.as_str(),
                    expr.ty().as_str()
                ));
            }
        }
        Ok(expr)
    }

    fn translate_comparison(
        &mut self,
        node: Node<'_>,
        env: &BTreeMap<String, Expr>,
    ) -> Result<Expr, String> {
        self.record_guard_constants(node);
        let mut operands: Vec<Node<'_>> = Vec::new();
        let mut operators: Vec<CmpOp> = Vec::new();
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.is_named() {
                operands.push(child);
            } else {
                let token = node_text(child, self.source);
                let op = match token {
                    "<" => CmpOp::Lt,
                    "<=" => CmpOp::Le,
                    ">" => CmpOp::Gt,
                    ">=" => CmpOp::Ge,
                    "==" => CmpOp::Eq,
                    "!=" => CmpOp::Ne,
                    "<>" => CmpOp::Ne,
                    "<in" | "<is" | "in" | "is" | "not" => {
                        return Err(format!("unsupported comparison operator: {token}"))
                    }
                    _ => continue,
                };
                operators.push(op);
            }
        }
        if operands.len() < 2 || operators.len() + 1 != operands.len() {
            return Err("malformed or unsupported comparison chain".into());
        }
        let mut results = Vec::new();
        for (index, op) in operators.iter().enumerate() {
            let left_node = operands[index];
            let right_node = operands[index + 1];
            let relational = matches!(op, CmpOp::Lt | CmpOp::Le | CmpOp::Gt | CmpOp::Ge);
            let operand_type = if relational {
                Type::Int
            } else {
                let left_hint = self.peek_type(left_node, env);
                let right_hint = self.peek_type(right_node, env);
                match (left_hint, right_hint) {
                    (Some(a), Some(b)) if a != b => {
                        return Err(format!(
                            "comparison operands have different types: {} and {}",
                            a.as_str(),
                            b.as_str()
                        ));
                    }
                    (Some(a), _) => a,
                    (_, Some(b)) => b,
                    (None, None) => Type::Int,
                }
            };
            let left = self.translate_expr(left_node, env, Some(operand_type))?;
            let right = self.translate_expr(right_node, env, Some(operand_type))?;
            if relational {
                if left.ty() != Type::Int || right.ty() != Type::Int {
                    return Err("relational comparison requires integers".into());
                }
            } else if left.ty() != right.ty() {
                return Err("equality operands have different types".into());
            }
            self.require(op.as_str());
            results.push(Expr::cmp(*op, left, right));
        }
        Ok(Expr::and(results))
    }

    fn assign_target(
        &mut self,
        left: Node<'_>,
        value: Expr,
        env: &mut BTreeMap<String, Expr>,
    ) -> Result<(), String> {
        if left.kind() != "identifier" {
            return Err("only scalar local assignments are supported".into());
        }
        let raw = node_text(left, self.source);
        let canonical = self.resolve_name(raw);
        if self.param_index.contains_key(&canonical) {
            if let Some(previous) = env.get(&canonical) {
                if previous.ty() != value.ty() {
                    return Err(format!("reassignment changes type of {canonical}"));
                }
            }
            let ty = self.params[*self.param_index.get(&canonical).unwrap()]
                .ty
                .unwrap_or(value.ty());
            if ty != value.ty() {
                return Err(format!(
                    "assignment type conflicts with parameter {canonical}"
                ));
            }
            env.insert(canonical, value);
        } else {
            if let Some(previous) = env.get(raw) {
                if previous.ty() != value.ty() {
                    return Err(format!("reassignment changes type of {raw}"));
                }
            }
            env.insert(raw.to_string(), value);
        }
        Ok(())
    }

    fn translate_assignment(&mut self, node: Node<'_>, flow: &mut Flow) -> Result<(), String> {
        let left = node
            .child_by_field_name("left")
            .ok_or_else(|| "assignment missing target".to_string())?;
        let right = node
            .child_by_field_name("right")
            .ok_or_else(|| "assignment missing value".to_string())?;
        let annotation = match node.child_by_field_name("type") {
            Some(ty_node) => {
                let ty = parse_type(node_text(ty_node, self.source))?;
                if let Some(existing) = flow.env.get(node_text(left, self.source)) {
                    if existing.ty() != ty {
                        return Err("annotated assignment type mismatch".into());
                    }
                }
                Some(ty)
            }
            None => None,
        };
        let value = self.translate_expr(right, &flow.env, annotation)?;
        self.assign_target(left, value, &mut flow.env)
    }

    fn translate_augmented(&mut self, node: Node<'_>, flow: &mut Flow) -> Result<(), String> {
        let left = node
            .child_by_field_name("left")
            .ok_or_else(|| "augmented assignment missing target".to_string())?;
        let right = node
            .child_by_field_name("right")
            .ok_or_else(|| "augmented assignment missing value".to_string())?;
        let operator = node
            .child_by_field_name("operator")
            .map(|op| node_text(op, self.source))
            .unwrap_or_default();
        let current = self.translate_expr(left, &flow.env, Some(Type::Int))?;
        let value = self.translate_expr(right, &flow.env, Some(Type::Int))?;
        let result = match operator {
            "+=" => Expr::add(vec![current, value]),
            "-=" => Expr::sub(current, value),
            "*=" => Expr::mul(current, value),
            "//=" => simplify(&Expr::Div(Box::new(current), Box::new(value))),
            "%=" => simplify(&Expr::Mod(Box::new(current), Box::new(value))),
            other => return Err(format!("unsupported augmented assignment: {other}")),
        };
        self.assign_target(left, result, &mut flow.env)
    }

    fn block_statements<'b>(&self, node: Node<'b>) -> Result<Vec<Node<'b>>, String> {
        if node.kind() == "block" {
            let mut cursor = node.walk();
            Ok(node
                .named_children(&mut cursor)
                .filter(|child| child.kind() != "comment")
                .collect())
        } else {
            Ok(vec![node])
        }
    }

    fn exec_block(&mut self, node: Node<'_>, mut flow: Flow) -> Result<Flow, String> {
        for statement in self.block_statements(node)? {
            if !flow.falls {
                break;
            }
            self.exec_statement(statement, &mut flow)?;
        }
        Ok(flow)
    }

    fn exec_statement(&mut self, statement: Node<'_>, flow: &mut Flow) -> Result<(), String> {
        match statement.kind() {
            "expression_statement" => {
                let Some(child) = statement.named_child(0) else {
                    return Err("empty expression statement".into());
                };
                match child.kind() {
                    "assignment" => self.translate_assignment(child, flow),
                    "augmented_assignment" => self.translate_augmented(child, flow),
                    "string" | "concatenated_string" => Ok(()),
                    "yield" => Err("yield is outside the pure subset".into()),
                    _ => {
                        let _ = self.translate_expr(child, &flow.env, None)?;
                        Ok(())
                    }
                }
            }
            "assignment" => self.translate_assignment(statement, flow),
            "augmented_assignment" => self.translate_augmented(statement, flow),
            "return_statement" => {
                let value_node = statement
                    .named_child(0)
                    .ok_or_else(|| "bare return is outside the scalar subset".to_string())?;
                if matches!(value_node.kind(), "expression_list" | "pattern_list") {
                    return Err("tuple returns are not scalar".into());
                }
                let value = self.translate_expr(value_node, &flow.env, self.expected_return)?;
                if let Some(expected) = self.expected_return {
                    if value.ty() != expected {
                        return Err("return annotation does not match returned value".into());
                    }
                }
                if let Some((_, previous)) = flow.pending.last() {
                    if previous.ty() != value.ty() {
                        return Err("returns have inconsistent scalar types".into());
                    }
                }
                flow.pending.push((flow.path_cond.clone(), value));
                flow.falls = false;
                Ok(())
            }
            "if_statement" => self.exec_if_statement(statement, flow),
            "pass_statement" => Ok(()),
            "for_statement" | "while_statement" => {
                Err("unbounded or loop control flow is not supported".into())
            }
            "try_statement" | "raise_statement" => {
                Err("exception flow is unresolved and not supported".into())
            }
            "with_statement" | "delete_statement" | "assert_statement" => {
                Err("side effects and assertions are not supported".into())
            }
            "break_statement" | "continue_statement" | "global_statement"
            | "nonlocal_statement" => {
                Err("unresolved control flow or scope is not supported".into())
            }
            "import_statement" | "import_from_statement" | "future_import_statement" => {
                Err("imports inside proof candidates are not supported".into())
            }
            "function_definition" | "class_definition" | "decorated_definition" => {
                Err("nested definitions are not supported".into())
            }
            "match_statement" => Err("match statements are not supported".into()),
            other => Err(format!("unsupported statement kind: {other}")),
        }
    }

    fn merge_envs(
        &self,
        envs: &[&BTreeMap<String, Expr>],
        conditions: &[Expr],
    ) -> Result<BTreeMap<String, Expr>, String> {
        if envs.len() == 1 {
            return Ok(envs[0].clone());
        }
        let mut keys = BTreeSet::new();
        for env in envs {
            keys.extend(env.keys().cloned());
        }
        let mut merged = BTreeMap::new();
        for key in keys {
            let mut values = Vec::new();
            for env in envs {
                if let Some(value) = env.get(&key) {
                    values.push(Some(value.clone()));
                } else if self.param_index.contains_key(&key) {
                    let index = *self.param_index.get(&key).unwrap();
                    let ty = self.params[index].ty.unwrap_or(Type::Int);
                    values.push(Some(Expr::Var(key.clone(), ty)));
                } else {
                    values.push(None);
                }
            }
            if values.iter().any(Option::is_none) {
                return Err(format!(
                    "local variable {key} is conditionally bound across branches"
                ));
            }
            let concrete: Vec<Expr> = values.into_iter().map(Option::unwrap).collect();
            let ty = concrete[0].ty();
            if concrete.iter().any(|value| value.ty() != ty) {
                return Err(format!("variable {key} changes type across branches"));
            }
            let mut acc = concrete.last().unwrap().clone();
            for index in (0..concrete.len() - 1).rev() {
                acc = Expr::ite(conditions[index].clone(), concrete[index].clone(), acc);
            }
            merged.insert(key, acc);
        }
        Ok(merged)
    }

    fn exec_if_statement(&mut self, statement: Node<'_>, flow: &mut Flow) -> Result<(), String> {
        let base_env = flow.env.clone();
        let base_path = flow.path_cond.clone();
        let base_pending = flow.pending.clone();
        let condition_node = statement
            .child_by_field_name("condition")
            .ok_or_else(|| "if statement missing condition".to_string())?;
        let consequence = statement
            .child_by_field_name("consequence")
            .ok_or_else(|| "if statement missing consequence".to_string())?;
        let mut clauses: Vec<(Option<Node<'_>>, Node<'_>)> =
            vec![(Some(condition_node), consequence)];
        let mut cursor = statement.walk();
        for child in statement.named_children(&mut cursor) {
            match child.kind() {
                "elif_clause" => {
                    let cond = child
                        .child_by_field_name("condition")
                        .ok_or_else(|| "elif clause missing condition".to_string())?;
                    let body = child
                        .child_by_field_name("consequence")
                        .ok_or_else(|| "elif clause missing body".to_string())?;
                    clauses.push((Some(cond), body));
                }
                "else_clause" => {
                    let body = child
                        .child_by_field_name("body")
                        .ok_or_else(|| "else clause missing body".to_string())?;
                    clauses.push((None, body));
                }
                _ => {}
            }
        }
        let mut remaining = base_path.clone();
        let mut flows = Vec::new();
        let mut has_else = false;
        for (condition, body) in clauses {
            let path_cond = match condition {
                Some(node) => {
                    let cond = self.translate_expr(node, &base_env, Some(Type::Bool))?;
                    let path = Expr::and(vec![remaining.clone(), cond.clone()]);
                    remaining = Expr::and(vec![remaining, Expr::not(cond)]);
                    path
                }
                None => {
                    has_else = true;
                    remaining.clone()
                }
            };
            let start = Flow {
                env: base_env.clone(),
                path_cond,
                pending: Vec::new(),
                falls: true,
            };
            let executed = self.exec_block(body, start)?;
            flows.push(executed);
        }
        if !has_else {
            flows.push(Flow {
                env: base_env.clone(),
                path_cond: remaining,
                pending: Vec::new(),
                falls: true,
            });
        }
        let mut combined_pending = base_pending;
        for branch_flow in &flows {
            combined_pending.extend(branch_flow.pending.clone());
        }
        let falling: Vec<&Flow> = flows.iter().filter(|branch| branch.falls).collect();
        if falling.is_empty() {
            flow.env = base_env;
            flow.path_cond = Expr::Bool(false);
            flow.pending = combined_pending;
            flow.falls = false;
            return Ok(());
        }
        let env_refs: Vec<&BTreeMap<String, Expr>> =
            falling.iter().map(|branch| &branch.env).collect();
        let cond_refs: Vec<Expr> = falling
            .iter()
            .map(|branch| branch.path_cond.clone())
            .collect();
        let merged = self.merge_envs(&env_refs, &cond_refs)?;
        flow.env = merged;
        flow.path_cond = Expr::or(cond_refs);
        flow.pending = combined_pending;
        flow.falls = true;
        Ok(())
    }

    fn translate_block(&mut self, function: Node<'_>) -> Result<(Expr, Type), String> {
        let body = function
            .child_by_field_name("body")
            .ok_or_else(|| "function missing body".to_string())?;
        let start = Flow {
            env: BTreeMap::new(),
            path_cond: Expr::Bool(true),
            pending: Vec::new(),
            falls: true,
        };
        let flow = self.exec_block(body, start)?;
        if flow.falls {
            return Err("incomplete function boundary: a path falls off the end".into());
        }
        let mut pending = flow.pending;
        if pending.is_empty() {
            return Err("function has no scalar return".into());
        }
        let ty = pending[0].1.ty();
        if pending.iter().any(|(_, value)| value.ty() != ty) {
            return Err("returns have inconsistent scalar types".into());
        }
        let mut merged = pending.pop().unwrap().1;
        while let Some((guard, value)) = pending.pop() {
            merged = Expr::ite(guard, value, merged);
        }
        let simplified = simplify(&merged);
        Ok((simplified, ty))
    }

    fn finalize(
        mut self,
        tree: &sci_frontend_py::Tree,
        source: &str,
    ) -> Result<FunctionModel, String> {
        let root = tree.root_node();
        let function = function_node(root)?;
        if !source[function.byte_range()].starts_with("def ") {
            return Err("function boundary must start with a plain def".into());
        }
        let (ret, return_type) = self.translate_block(function)?;
        if let Some(expected) = self.expected_return {
            if expected != return_type {
                return Err("return annotation does not match inferred return type".into());
            }
        }
        let mut params = Vec::new();
        for state in &mut self.params {
            let ty = state.ty.unwrap_or_else(|| {
                state.ty = Some(Type::Int);
                Type::Int
            });
            params.push(Param {
                name: state.name.clone(),
                ty,
            });
        }
        let defined = ret.defined();
        Ok(FunctionModel {
            params,
            return_type,
            ret,
            defined,
            guard_constants: self.guard_constants.into_iter().collect(),
            annotated_params: self.annotated_params,
            laws: self.laws,
        })
    }
}

/// Translate one complete Python function into typed terms. `canonical_names`
/// optionally alpha-renames parameters positionally (used for alpha-equivalence).
pub fn translate_function(
    source: &str,
    domain: &Domain,
    canonical_names: Option<&[String]>,
    known_types: Option<&BTreeMap<String, Type>>,
) -> Result<FunctionModel, String> {
    let signature = parse_signature(source)?;
    let tree = parse_tree(source)?;
    let translator = Translator::new(source, &signature, domain, canonical_names, known_types)?;
    translator.finalize(&tree, source)
}

/// Build the typed domain predicate expression and its canonical assumption strings.
pub fn build_domain_predicates(
    domain: &Domain,
    params: &[Param],
) -> Result<(Expr, Vec<String>), String> {
    let by_name: BTreeMap<&str, Type> = params.iter().map(|p| (p.name.as_str(), p.ty)).collect();
    let mut exprs = Vec::new();
    let mut assumptions = Vec::new();
    for predicate in &domain.predicates {
        let lhs_ty = *by_name
            .get(predicate.lhs.as_str())
            .ok_or_else(|| format!("domain references unknown parameter: {}", predicate.lhs))?;
        let lhs = Expr::Var(predicate.lhs.clone(), lhs_ty);
        let rhs = match &predicate.rhs {
            DomainValue::Int(value) => {
                if lhs_ty != Type::Int {
                    return Err("domain integer comparison on boolean parameter".into());
                }
                Expr::Int(*value)
            }
            DomainValue::Bool(value) => {
                if lhs_ty != Type::Bool {
                    return Err("domain boolean comparison on integer parameter".into());
                }
                Expr::Bool(*value)
            }
            DomainValue::Var(name) => {
                let rhs_ty = *by_name
                    .get(name.as_str())
                    .ok_or_else(|| format!("domain references unknown parameter: {name}"))?;
                if rhs_ty != lhs_ty {
                    return Err("domain comparison mixes int and bool parameters".into());
                }
                Expr::Var(name.clone(), rhs_ty)
            }
        };
        let relational = matches!(predicate.op, CmpOp::Lt | CmpOp::Le | CmpOp::Gt | CmpOp::Ge);
        if relational && lhs_ty != Type::Int {
            return Err("relational domain predicate requires integers".into());
        }
        exprs.push(Expr::cmp(predicate.op, lhs, rhs));
        assumptions.push(predicate.render());
    }
    let combined = if exprs.is_empty() {
        Expr::Bool(true)
    } else {
        Expr::and(exprs)
    };
    Ok((combined, assumptions))
}
