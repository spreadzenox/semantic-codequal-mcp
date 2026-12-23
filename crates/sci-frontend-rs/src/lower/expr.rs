//! Expression lowering: values, places, borrows, calls and dispatch, macros,
//! closures, `async`/`await` and interior mutability.

use super::flow::strip_parens;
use super::*;
use crate::scope::{token_names, UnitKind};
use crate::types::{segments, Resolved};

/// Iterator adapters and consumers whose receiver chain is kept structured.
const ITERATOR_METHODS: &[&str] = &[
    "iter",
    "into_iter",
    "iter_mut",
    "map",
    "filter",
    "filter_map",
    "flat_map",
    "flatten",
    "fold",
    "any",
    "all",
    "find",
    "find_map",
    "position",
    "collect",
    "enumerate",
    "zip",
    "chain",
    "rev",
    "take",
    "skip",
    "take_while",
    "skip_while",
    "count",
    "sum",
    "product",
    "min",
    "max",
    "min_by_key",
    "max_by_key",
    "for_each",
    "peekable",
    "cloned",
    "copied",
    "last",
    "nth",
    "step_by",
    "inspect",
    "partition",
    "reduce",
    "scan",
    "windows",
    "chunks",
    "keys",
    "values",
    "values_mut",
    "lines",
    "chars",
    "bytes",
    "split",
    "drain",
];

/// Panicking macros: control flow does not continue.
const PANICS: &[&str] = &["panic", "unreachable", "todo", "unimplemented"];

pub(super) enum Place<'tree> {
    Local(String),
    Static(String),
    Field {
        base_node: Node<'tree>,
        base: ValueId,
        name: String,
    },
    Index {
        base_node: Node<'tree>,
        args: Vec<ValueId>,
    },
    Deref {
        node: Node<'tree>,
        reference: ValueId,
    },
    Other(ValueId),
}

enum Callee {
    Local(FnId),
    Construct(Ty),
    External(String),
    Dynamic(String),
}

impl<'tree> Builder<'_, 'tree> {
    pub(super) fn lookup_scope(&self) -> Vec<String> {
        let mut scope = self.unit.scope.clone();
        if self.unit.kind == UnitKind::Function {
            scope.push(self.unit.short.clone());
        }
        scope
    }

    pub(super) fn resolve_item(&self, path: &[String]) -> Option<Resolved> {
        let mut path = path.to_vec();
        if path.first().is_some_and(|head| head == "Self") {
            if let Some(Ty::Local(local)) = &self.unit.self_ty {
                let mut rewritten: Vec<String> = local.split("::").map(str::to_owned).collect();
                rewritten.extend(path.drain(1..));
                path = rewritten;
            }
        }
        self.units
            .table
            .resolve(&self.lookup_scope(), &self.unit.module, &path)
    }

    pub(super) fn expression(&mut self, node: Node<'tree>) -> ValueId {
        if self.state.is_none() {
            return self.unit_value;
        }
        if let Some(&value) = self.recovery.get(&node.id()) {
            return value;
        }
        let at = span(node);
        match node.kind() {
            "integer_literal" | "float_literal" | "boolean_literal" | "char_literal"
            | "string_literal" | "raw_string_literal" | "negative_literal" => self.literal(node),
            "identifier" | "self" => self.load_name(node),
            "scoped_identifier" | "generic_function" => self.path_value(node),
            "parenthesized_expression" => match children(node).next() {
                Some(inner) => self.expression(inner),
                None => self.unit_value,
            },
            "unit_expression" => self.unit_value,
            "block" => self.block_value(node),
            "unsafe_block" => {
                self.unsafe_depth += 1;
                self.unsafe_barrier(
                    at,
                    "unsafe block may break aliasing and validity invariants",
                );
                let value = children(node)
                    .next()
                    .map_or(self.unit_value, |block| self.block_value(block));
                self.unsafe_depth -= 1;
                value
            }
            "const_block" => node
                .child_by_field_name("body")
                .map_or(self.unit_value, |block| self.block_value(block)),
            "try_block" => self.try_block(node),
            "if_expression" => self.if_expression(node),
            "match_expression" => self.match_expression(node),
            "loop_expression" => self.loop_expression(node),
            "while_expression" => self.while_expression(node),
            "for_expression" => self.for_expression(node),
            "break_expression" => self.break_expression(node),
            "continue_expression" => self.continue_expression(node),
            "return_expression" => self.return_expression(node),
            "try_expression" => self.try_expression(node),
            "binary_expression" => self.binary(node),
            "unary_expression" => self.unary(node),
            "reference_expression" => self.reference(node),
            "assignment_expression" => {
                let value = node
                    .child_by_field_name("right")
                    .map_or(self.unit_value, |right| {
                        let value = self.expression(right);
                        self.consume(right, value)
                    });
                if let Some(left) = node.child_by_field_name("left") {
                    self.store(left, value, true);
                }
                self.unit_value
            }
            "compound_assignment_expr" => self.compound_assignment(node),
            "field_expression" => self.field(node),
            "index_expression" => self.index(node),
            "call_expression" => self.call(node),
            "macro_invocation" => self.macro_call(node),
            "closure_expression" | "async_block" => self.closure_value(node),
            "await_expression" => self.await_expression(node),
            "struct_expression" => self.struct_expression(node),
            "tuple_expression" | "array_expression" => self.aggregate(node),
            "range_expression" => {
                let args: Vec<_> = children(node).map(|c| self.expression(c)).collect();
                let element = args.first().map_or(Ty::Unknown, |&v| self.ty(v));
                let value = self.pure(at, "rs.range", args);
                self.set_ty(
                    value,
                    Ty::External {
                        path: "std::ops::Range".into(),
                        args: vec![element],
                    },
                    false,
                );
                value
            }
            "type_cast_expression" => {
                let inner = node
                    .child_by_field_name("value")
                    .map_or(self.unit_value, |value| self.expression(value));
                let value = self.pure(at, "rs.cast", vec![inner]);
                if let Some(ty) = node.child_by_field_name("type") {
                    let ty = self.parse_type(ty);
                    let exact = matches!(ty, Ty::Prim(_));
                    self.set_ty(value, ty, exact);
                }
                value
            }
            "let_condition" | "let_chain" => {
                // Only valid in conditions; lower as a boolean test anyway.
                let falses = self.condition(node);
                let result = self.fresh_key("let");
                let truth = self.pure(at.clone(), "rs.bool.true", vec![]);
                self.set_exact(truth, "bool");
                if let Some(state) = self.state.as_mut() {
                    state.env.insert(result.clone(), truth);
                }
                let mut exits: Vec<_> = self.leave(FlowKind::Normal).into_iter().collect();
                self.state = self.merge(falses, &at);
                if self.state.is_some() {
                    let falsity = self.pure(at.clone(), "rs.bool.false", vec![]);
                    self.set_exact(falsity, "bool");
                    self.state_mut().env.insert(result.clone(), falsity);
                    exits.extend(self.leave(FlowKind::Normal));
                }
                self.state = self.merge(exits, &at);
                self.take_result(&result)
            }
            "ERROR" => self.abstract_expr(node, OriginKind::PartialParse),
            _ => self.abstract_expr(node, OriginKind::DynamicCall),
        }
    }

    fn abstract_expr(&mut self, node: Node<'tree>, kind: OriginKind) -> ValueId {
        let args = children(node)
            .filter(|child| crate::lower::flow::is_expression(child.kind()))
            .filter(|child| !crate::scope::unit_boundary(child.kind()))
            .map(|child| self.expression(child))
            .collect();
        self.dynamic_value(
            span(node),
            "rs.expression.opaque",
            args,
            kind,
            &format!("no precise lowering for Rust {}", node.kind()),
        )
    }

    pub(super) fn literal(&mut self, node: Node<'tree>) -> ValueId {
        let spelled = self.text(node).to_owned();
        let at = span(node);
        let numeric = match node.kind() {
            "negative_literal" => children(node).next().map(|inner| inner.kind()),
            kind => Some(kind),
        };
        let (ty, repr) = match numeric.unwrap_or_default() {
            "integer_literal" => {
                let suffix = crate::types::PRIMS
                    .iter()
                    .find(|prim| spelled.ends_with(*prim) && prim.starts_with(['i', 'u']));
                (
                    Ty::Prim(suffix.map_or("{integer}".to_owned(), |s| (*s).to_owned())),
                    spelled.clone(),
                )
            }
            "float_literal" => {
                let suffix = ["f32", "f64"].into_iter().find(|s| spelled.ends_with(s));
                (
                    Ty::Prim(suffix.map_or("{float}".to_owned(), str::to_owned)),
                    spelled.clone(),
                )
            }
            "boolean_literal" => (Ty::Prim("bool".into()), spelled.clone()),
            "char_literal" => (Ty::Prim("char".into()), spelled.clone()),
            _ if spelled.starts_with('b') => (
                Ty::Ref {
                    mutable: false,
                    inner: Box::new(Ty::Array(Box::new(Ty::Prim("u8".into())))),
                },
                spelled.clone(),
            ),
            _ => (
                Ty::Ref {
                    mutable: false,
                    inner: Box::new(Ty::Prim("str".into())),
                },
                spelled.clone(),
            ),
        };
        let value = self.pure(at, "rs.literal", vec![]);
        if value == self.unit_value {
            return value;
        }
        let expression = self.symbolic("literal", vec![], None, Some(repr), None);
        self.ir.values[value as usize].expr = Knowledge::Exact(expression);
        if let Some(decimal) = integer_value(&spelled).filter(|_| ty.is_integer()) {
            self.ir.values[value as usize].range = Knowledge::Exact(ValueRange {
                repr: "int".into(),
                lower: Some(decimal.clone()),
                upper: Some(decimal),
                finite: true,
                may_nan: false,
                may_neg_inf: false,
                may_pos_inf: false,
                may_neg_zero: false,
            });
        }
        self.set_ty(value, ty, true);
        value
    }

    fn named_value(&mut self, at: Span, opcode: &str, name: &str, spec: Spec<'_>) -> Emitted {
        let emitted = self.emit(at, Spec { opcode, ..spec });
        if emitted.origin.is_none() && emitted.inst != InstId::MAX {
            let expr = self.symbolic(opcode, vec![], None, Some(name.to_owned()), None);
            self.ir.values[emitted.value() as usize].expr = Knowledge::Exact(expr);
        }
        emitted
    }

    fn load_name(&mut self, node: Node<'tree>) -> ValueId {
        let name = self.text(node).to_owned();
        if let Some(key) = self.names.get(&name) {
            if let Some(&value) = self.state.as_ref().and_then(|state| state.env.get(key)) {
                return value;
            }
        }
        self.item_value(node, vec![name])
    }

    fn path_value(&mut self, node: Node<'tree>) -> ValueId {
        let path = segments(node, self.source);
        self.item_value(node, path)
    }

    fn item_value(&mut self, node: Node<'tree>, path: Vec<String>) -> ValueId {
        let at = span(node);
        let label = path.join("::");
        match self.resolve_item(&path) {
            Some(Resolved::Fn(id)) => {
                let value = self
                    .named_value(at, "rs.fn_ref", &label, Spec::new("", vec![]))
                    .value();
                self.bindings.insert(value, id);
                value
            }
            Some(Resolved::Const(path, mutable)) => {
                let ty = self
                    .units
                    .table
                    .consts
                    .get(&path)
                    .and_then(|(_, ty)| *ty)
                    .map(|ty| self.parse_type(ty));
                let value = if mutable {
                    self.named_value(
                        at,
                        "rs.static.load",
                        &path,
                        Spec::new("", vec![])
                            .effects(EffectMask::possible(EffectMask::READ))
                            .opaque(
                                OriginKind::DynamicAttribute,
                                format!("static mut {path} may be written concurrently"),
                            ),
                    )
                    .value()
                } else {
                    self.named_value(at, "rs.const.load", &path, Spec::new("", vec![]))
                        .value()
                };
                if let Some(ty) = ty {
                    self.set_ty(value, ty, false);
                }
                value
            }
            Some(Resolved::Variant(owner, variant)) => {
                if self
                    .units
                    .table
                    .variants
                    .get(&owner)
                    .is_some_and(|variants| variants.contains(&variant))
                {
                    let value = self
                        .named_value(at, "rs.variant", &label, Spec::new("", vec![]))
                        .value();
                    self.set_ty(value, Ty::Local(owner), true);
                    return value;
                }
                match self.associated(&owner, &variant) {
                    Callee::Local(id) => {
                        let value = self
                            .named_value(at, "rs.fn_ref", &label, Spec::new("", vec![]))
                            .value();
                        self.bindings.insert(value, id);
                        value
                    }
                    _ => self.dynamic_value(
                        at,
                        "rs.assoc.unresolved",
                        vec![],
                        OriginKind::DynamicAttribute,
                        "associated item is not resolved locally",
                    ),
                }
            }
            Some(Resolved::Type(local)) => {
                let value = self
                    .named_value(at, "rs.struct.unit", &label, Spec::new("", vec![]))
                    .value();
                self.set_ty(value, Ty::Local(local), true);
                value
            }
            Some(Resolved::External(full)) => {
                if matches!(full.as_str(), "std::None") {
                    let value = self
                        .named_value(at, "rs.variant", "None", Spec::new("", vec![]))
                        .value();
                    self.set_ty(
                        value,
                        Ty::External {
                            path: "std::Option".into(),
                            args: vec![],
                        },
                        false,
                    );
                    return value;
                }
                let root = full.split("::").next().unwrap_or_default().to_owned();
                let dep = self.dependency(&root);
                let mut spec = Spec::new("", vec![]).opaque(
                    OriginKind::ExternalModule,
                    format!("item {full} is defined outside this file"),
                );
                spec.deps.push(dep);
                self.named_value(at, "rs.external.item", &full, spec)
                    .value()
            }
            _ => self.dynamic_value(
                at,
                "rs.unresolved",
                vec![],
                OriginKind::DynamicAttribute,
                &format!("name {label} is not bound in this unit"),
            ),
        }
    }

    // ----- operators ------------------------------------------------------------------

    fn binary(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let op = node
            .child_by_field_name("operator")
            .map_or("", |op| op.kind())
            .to_owned();
        let (Some(left), Some(right)) = (
            node.child_by_field_name("left"),
            node.child_by_field_name("right"),
        ) else {
            return self.abstract_expr(node, OriginKind::PartialParse);
        };
        if op == "&&" || op == "||" {
            return self.short_circuit(at, &op, left, right);
        }
        let lhs = self.expression(left);
        let rhs = self.expression(right);
        self.operator(at, &op, lhs, rhs)
    }

    fn operator(&mut self, at: Span, op: &str, lhs: ValueId, rhs: ValueId) -> ValueId {
        if self.state.is_none() {
            return self.unit_value;
        }
        let (name, symbol) = match op {
            "+" => ("add", "add"),
            "-" => ("sub", "sub"),
            "*" => ("mul", "mul"),
            "/" => ("div", "div"),
            "%" => ("rem", "rem"),
            "&" => ("bitand", "bitand"),
            "|" => ("bitor", "bitor"),
            "^" => ("bitxor", "bitxor"),
            "<<" => ("shl", "shl"),
            ">>" => ("shr", "shr"),
            "==" => ("eq", "eq"),
            "!=" => ("ne", "ne"),
            "<" => ("lt", "lt"),
            "<=" => ("le", "le"),
            ">" => ("gt", "gt"),
            ">=" => ("ge", "ge"),
            _ => ("unknown", "rs.op"),
        };
        let comparison = matches!(name, "eq" | "ne" | "lt" | "le" | "gt" | "ge");
        let (lt, rt) = (self.ty(lhs), self.ty(rhs));
        let primitive = |ty: &Ty| matches!(ty.deref(), Ty::Prim(_));
        let builtin = primitive(&lt) || primitive(&rt);
        let opcode = format!("rs.binop.{name}");
        let integer = lt.is_integer() || rt.is_integer();
        let mut spec = Spec::new("", vec![lhs, rhs]);
        if !builtin {
            spec = spec.effects(EffectMask::OPAQUE).opaque(
                OriginKind::DynamicCall,
                "operator may dispatch to a user trait impl",
            );
        } else if integer && matches!(name, "div" | "rem") {
            // Division by zero panics.
            spec = spec.effects(EffectMask::possible(EffectMask::RAISE));
        }
        let emitted = self.emit(
            at,
            Spec {
                opcode: &opcode,
                ..spec
            },
        );
        let value = emitted.value();
        if value == self.unit_value {
            return value;
        }
        if let Some(origin) = emitted.origin.clone() {
            self.ir.calls.push(CallSite {
                inst: emitted.inst,
                targets: Knowledge::Unknown(origin),
            });
        }
        if comparison {
            self.set_exact(value, "bool");
            self.tys.insert(value, Ty::Prim("bool".into()));
        } else if builtin {
            let ty = if primitive(&lt) {
                lt.deref().clone()
            } else {
                rt.deref().clone()
            };
            self.set_ty(value, ty, false);
        }
        if builtin {
            let left = self.value_expr(lhs);
            let right = self.value_expr(rhs);
            let expr = self.symbolic(symbol, vec![left, right], None, None, None);
            self.ir.values[value as usize].expr = Knowledge::Exact(expr);
        }
        value
    }

    fn short_circuit(
        &mut self,
        at: Span,
        op: &str,
        left: Node<'tree>,
        right: Node<'tree>,
    ) -> ValueId {
        let lhs = self.expression(left);
        if self.state.is_none() {
            return self.unit_value;
        }
        let result = self.fresh_key("bool");
        let (yes, no) = self.branch(&at, lhs);
        let (short, long) = if op == "&&" { (no, yes) } else { (yes, no) };
        self.state = self.merge(vec![short], &at);
        let constant = self.pure(
            at.clone(),
            if op == "&&" {
                "rs.bool.false"
            } else {
                "rs.bool.true"
            },
            vec![],
        );
        self.set_exact(constant, "bool");
        self.state_mut().env.insert(result.clone(), constant);
        let mut exits: Vec<_> = self.leave(FlowKind::Normal).into_iter().collect();
        self.state = self.merge(vec![long], &at);
        let rhs = self.expression(right);
        if let Some(state) = self.state.as_mut() {
            state.env.insert(result.clone(), rhs);
        }
        exits.extend(self.leave(FlowKind::Normal));
        self.state = self.merge(exits, &at);
        let value = self.take_result(&result);
        self.tys.insert(value, Ty::Prim("bool".into()));
        value
    }

    fn unary(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let op = node.child(0).map_or("", |op| op.kind()).to_owned();
        let Some(operand) = children(node).next() else {
            return self.abstract_expr(node, OriginKind::PartialParse);
        };
        let value = self.expression(operand);
        if self.state.is_none() {
            return self.unit_value;
        }
        match op.as_str() {
            "*" => self.deref(at, value),
            "!" | "-" => {
                let ty = self.ty(value);
                let builtin = matches!(ty.deref(), Ty::Prim(_));
                let opcode = if op == "!" { "rs.not" } else { "rs.neg" };
                let mut spec = Spec::new(opcode, vec![value]);
                if !builtin {
                    spec = spec.effects(EffectMask::OPAQUE).opaque(
                        OriginKind::DynamicCall,
                        "unary operator may dispatch to a user trait impl",
                    );
                }
                let emitted = self.emit(at, spec);
                let result = emitted.value();
                if let Some(origin) = emitted.origin {
                    self.ir.calls.push(CallSite {
                        inst: emitted.inst,
                        targets: Knowledge::Unknown(origin),
                    });
                } else if result != self.unit_value {
                    let inner = self.value_expr(value);
                    let symbol = if op == "!" && ty.is_bool() {
                        "not"
                    } else if op == "!" {
                        "bitnot"
                    } else {
                        "neg"
                    };
                    let expr = self.symbolic(symbol, vec![inner], None, None, None);
                    self.ir.values[result as usize].expr = Knowledge::Exact(expr);
                    self.set_ty(result, ty.deref().clone(), ty.is_bool());
                }
                result
            }
            _ => value,
        }
    }

    fn deref(&mut self, at: Span, value: ValueId) -> ValueId {
        let ty = self.ty(value);
        let inner = match &ty {
            Ty::Ref { inner, .. } | Ty::Ptr(inner) => (**inner).clone(),
            _ => Ty::Unknown,
        };
        let spec = match ty {
            Ty::Ptr(_) => Spec::new("rs.deref.raw", vec![value])
                .effects(EffectMask::OPAQUE)
                .opaque(
                    OriginKind::DynamicCall,
                    "raw pointer dereference in unsafe code",
                ),
            Ty::Ref { .. } if self.mut_borrows.contains_key(&value) => {
                Spec::new("rs.deref", vec![value])
            }
            _ => Spec::new("rs.deref", vec![value]).effects(EffectMask::possible(EffectMask::READ)),
        };
        let result = self.emit(at, spec).value();
        self.alias(value, result, AliasKind::May);
        self.set_ty(result, inner, false);
        result
    }

    /// The slot that owns a place expression, if any.
    pub(super) fn place_key(&self, node: Node<'_>) -> Option<String> {
        let node = strip_parens(node);
        match node.kind() {
            "identifier" | "self" => self.names.get(self.text(node)).cloned(),
            "field_expression" => node
                .child_by_field_name("value")
                .and_then(|value| self.place_key(value)),
            "index_expression" => children(node).next().and_then(|base| self.place_key(base)),
            _ => None,
        }
    }

    fn reference(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let mutable = children(node).any(|child| child.kind() == "mutable_specifier");
        let Some(inner) = node.child_by_field_name("value") else {
            return self.abstract_expr(node, OriginKind::PartialParse);
        };
        let value = self.expression(inner);
        if self.state.is_none() {
            return self.unit_value;
        }
        let key = self.place_key(inner).or_else(|| {
            // Re-borrowing through an existing `&mut` keeps its provenance.
            self.mut_borrows.get(&value).cloned()
        });
        let key = key.map(|key| {
            // A reborrow of a `&mut` binding refers to what that binding refers to.
            let current = self.state.as_ref().and_then(|s| s.env.get(&key)).copied();
            current
                .and_then(|v| self.mut_borrows.get(&v).cloned())
                .unwrap_or(key)
        });
        self.borrow_value(at, value, key, mutable)
    }

    pub(super) fn borrow_value(
        &mut self,
        at: Span,
        value: ValueId,
        key: Option<String>,
        mutable: bool,
    ) -> ValueId {
        let opcode = if mutable {
            "rs.borrow_mut"
        } else {
            "rs.borrow"
        };
        let borrowed = self.pure(at, opcode, vec![value]);
        if borrowed == self.unit_value {
            return borrowed;
        }
        self.alias(value, borrowed, AliasKind::Must);
        let inner = self.ty(value);
        self.set_ty(
            borrowed,
            Ty::Ref {
                mutable,
                inner: Box::new(inner),
            },
            false,
        );
        if mutable {
            if let Some(key) = key {
                self.mut_borrows.insert(borrowed, key);
            }
        }
        borrowed
    }

    // ----- places: reads and writes ------------------------------------------------------

    fn field(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let base = node
            .child_by_field_name("value")
            .map_or(self.unit_value, |value| self.expression(value));
        if self.state.is_none() {
            return self.unit_value;
        }
        let name = node
            .child_by_field_name("field")
            .map_or(String::new(), |field| self.text(field).to_owned());
        self.field_read(at, base, &name)
    }

    fn field_read(&mut self, at: Span, base: ValueId, name: &str) -> ValueId {
        let base_ty = self.ty(base);
        let indirect = matches!(base_ty, Ty::Ref { .. } | Ty::Ptr(_) | Ty::Unknown);
        let mut spec = Spec::new("rs.field", vec![base]);
        if indirect && !self.mut_borrows.contains_key(&base) {
            spec = spec.effects(EffectMask::possible(EffectMask::READ));
        }
        let value = self.emit(at, spec).value();
        if value == self.unit_value {
            return value;
        }
        let base_expr = self.value_expr(base);
        let name_expr = self.symbolic("literal", vec![], None, Some(name.to_owned()), None);
        let expr = self.symbolic("rs.field", vec![base_expr, name_expr], None, None, None);
        self.ir.values[value as usize].expr = Knowledge::Exact(expr);
        self.alias(base, value, AliasKind::May);
        let field_ty = self.field_type(&base_ty, name);
        self.set_ty(value, field_ty, false);
        value
    }

    fn field_type(&self, base: &Ty, name: &str) -> Ty {
        match base.deref() {
            Ty::Local(path) => {
                let Some(def) = self.units.table.types.get(path) else {
                    return Ty::Unknown;
                };
                def.fields.get(name).map_or(Ty::Unknown, |&ty| {
                    self.units.table.parse_type(
                        ty,
                        &def.module,
                        &def.module,
                        Some(base.deref()),
                        &[],
                    )
                })
            }
            Ty::Tuple(items) => name
                .parse::<usize>()
                .ok()
                .and_then(|index| items.get(index).cloned())
                .unwrap_or(Ty::Unknown),
            _ => Ty::Unknown,
        }
    }

    fn index(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let args: Vec<_> = children(node).map(|child| self.expression(child)).collect();
        if self.state.is_none() || args.is_empty() {
            return self.unit_value;
        }
        self.index_read(at, args)
    }

    fn index_read(&mut self, at: Span, args: Vec<ValueId>) -> ValueId {
        let base_ty = self.ty(args[0]);
        let mut bits = EffectMask::RAISE;
        if matches!(base_ty, Ty::Ref { .. } | Ty::Unknown) {
            bits |= EffectMask::READ;
        }
        let base = args[0];
        let value = self
            .emit(
                at,
                Spec::new("rs.index", args).effects(EffectMask::possible(bits)),
            )
            .value();
        self.alias(base, value, AliasKind::May);
        value
    }

    /// Evaluate a place expression once (its base and indices).
    fn place(&mut self, target: Node<'tree>) -> Place<'tree> {
        let target = strip_parens(target);
        match target.kind() {
            "identifier" | "self" => {
                let name = self.text(target).to_owned();
                match self.names.get(&name) {
                    Some(key) => Place::Local(key.clone()),
                    None => Place::Static(name),
                }
            }
            "field_expression" => {
                let Some(base_node) = target.child_by_field_name("value") else {
                    return Place::Other(self.unit_value);
                };
                let base = self.expression(base_node);
                let name = target
                    .child_by_field_name("field")
                    .map_or(String::new(), |field| self.text(field).to_owned());
                Place::Field {
                    base_node,
                    base,
                    name,
                }
            }
            "index_expression" => {
                let Some(base_node) = children(target).next() else {
                    return Place::Other(self.unit_value);
                };
                let base = self.expression(base_node);
                let mut args = vec![base];
                args.extend(children(target).skip(1).map(|i| self.expression(i)));
                Place::Index { base_node, args }
            }
            "unary_expression" if target.child(0).is_some_and(|op| op.kind() == "*") => {
                let Some(inner) = children(target).next() else {
                    return Place::Other(self.unit_value);
                };
                let reference = self.expression(inner);
                Place::Deref {
                    node: inner,
                    reference,
                }
            }
            _ => Place::Other(self.expression(target)),
        }
    }

    fn read_place(&mut self, at: Span, place: &Place<'tree>, node: Node<'tree>) -> ValueId {
        match place {
            Place::Local(key) => {
                let unit = self.unit_value;
                self.state
                    .as_ref()
                    .and_then(|state| state.env.get(key))
                    .copied()
                    .unwrap_or(unit)
            }
            Place::Static(_) => self.expression(node),
            Place::Field { base, name, .. } => self.field_read(at, *base, name),
            Place::Index { args, .. } => self.index_read(at, args.clone()),
            Place::Deref { reference, .. } => self.deref(at, *reference),
            Place::Other(value) => *value,
        }
    }

    pub(super) fn store(&mut self, target: Node<'tree>, value: ValueId, drop_old: bool) {
        if self.state.is_none() {
            return;
        }
        let place = self.place(target);
        self.assign(span(target), place, value, drop_old);
    }

    fn assign(&mut self, at: Span, place: Place<'tree>, value: ValueId, drop_old: bool) {
        if self.state.is_none() {
            return;
        }
        match place {
            Place::Local(key) => {
                // Assignment (not compound assignment) drops the previous value.
                if drop_old {
                    self.drop_previous(&key, at);
                }
                if let Some(state) = self.state.as_mut() {
                    state.env.insert(key.clone(), value);
                    state.moved.remove(&key);
                }
            }
            Place::Static(name) => {
                let mut spec = Spec::new("rs.static.store", vec![value])
                    .effects(EffectMask::certain(EffectMask::WRITE))
                    .opaque(
                        OriginKind::DynamicAttribute,
                        format!("write to non-local {name}"),
                    )
                    .results(0);
                spec.split = false;
                self.emit(at, spec);
            }
            Place::Field {
                base_node,
                base,
                name,
            } => {
                let label = self.pure(at.clone(), "rs.name", vec![]);
                if label != self.unit_value {
                    let expr = self.symbolic("rs.name", vec![], None, Some(name), None);
                    self.ir.values[label as usize].expr = Knowledge::Exact(expr);
                }
                self.write_place(
                    at,
                    "rs.field.store",
                    base_node,
                    base,
                    vec![base, label, value],
                    EffectMask::NONE,
                );
            }
            Place::Index {
                base_node,
                mut args,
            } => {
                let base = args[0];
                args.push(value);
                self.write_place(
                    at,
                    "rs.index.store",
                    base_node,
                    base,
                    args,
                    EffectMask::possible(EffectMask::RAISE),
                );
            }
            Place::Deref { node, reference } => {
                self.write_place(
                    at,
                    "rs.deref.store",
                    node,
                    reference,
                    vec![reference, value],
                    EffectMask::NONE,
                );
            }
            Place::Other(place) => {
                self.dynamic_value(
                    at,
                    "rs.store.opaque",
                    vec![place, value],
                    OriginKind::DynamicCall,
                    "assignment target is not a simple place",
                );
            }
        }
    }

    fn drop_previous(&mut self, key: &str, at: Span) {
        let moved = self
            .state
            .as_ref()
            .and_then(|state| state.moved.get(key))
            .copied();
        if moved == Some(true) {
            return;
        }
        let Some(slot) = self.slots.get(key) else {
            return;
        };
        if self.units.table.drop_glue(&slot.ty, 0) == Some(None) {
            return;
        }
        // Reuse the scope-exit drop lowering for the overwritten value.
        let scopes = std::mem::take(&mut self.scopes);
        self.scopes = vec![Scope {
            restore: vec![],
            declared: vec![key.to_owned()],
        }];
        self.drop_to_depth(0, at);
        self.scopes = scopes;
    }

    /// Write through a place rooted at `base_node`: owned locals and `&mut`
    /// borrows with known provenance produce a new SSA value for the slot;
    /// anything else writes memory.
    fn write_place(
        &mut self,
        at: Span,
        opcode: &str,
        base_node: Node<'tree>,
        base: ValueId,
        args: Vec<ValueId>,
        extra: EffectMask,
    ) {
        let base_ty = self.ty(base);
        let provenance = self.mut_borrows.get(&base).cloned();
        let owned_key = self.place_key(base_node).filter(|key| {
            let slot_ty = self.slots.get(key).map(|slot| slot.ty.clone());
            !matches!(slot_ty, Some(Ty::Ref { .. } | Ty::Ptr(_)))
        });
        let interior = base_ty.interior().is_some();
        let mut spec = Spec::new(opcode, args).results(0);
        if let (Some(key), false) = (owned_key.clone().or(provenance), interior) {
            let current = self.state.as_ref().and_then(|s| s.env.get(&key)).copied();
            if let Some(current) = current {
                // A local write: the slot's new value is the operation's result.
                spec.results = 1;
                spec.local = Some((current, current));
                spec.effects = EffectMask::certain(EffectMask::WRITE).then(&extra);
                spec.thread_memory = false;
                let emitted = self.emit(at, spec);
                let after = emitted.value();
                if after == self.unit_value {
                    return;
                }
                let ty = self
                    .slots
                    .get(&key)
                    .map_or(Ty::Unknown, |slot| slot.ty.clone());
                self.set_ty(after, ty, false);
                if let Some(state) = self.state.as_mut() {
                    state.env.insert(key.clone(), after);
                    state.moved.remove(&key);
                }
                return;
            }
        }
        spec.effects = EffectMask::certain(EffectMask::WRITE).then(&extra);
        spec.target = Some(base);
        if interior || matches!(base_ty, Ty::Unknown) {
            spec = spec.opaque(
                OriginKind::DynamicAttribute,
                "write through a place with unproven provenance",
            );
        }
        self.emit(at, spec);
    }

    fn compound_assignment(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let (Some(left), Some(right)) = (
            node.child_by_field_name("left"),
            node.child_by_field_name("right"),
        ) else {
            return self.abstract_expr(node, OriginKind::PartialParse);
        };
        let op = node
            .child_by_field_name("operator")
            .map_or("", |op| op.kind())
            .trim_end_matches('=')
            .to_owned();
        let place = self.place(left);
        let current = self.read_place(span(left), &place, left);
        let rhs = self.expression(right);
        let updated = self.operator(at, &op, current, rhs);
        self.assign(span(left), place, updated, false);
        self.unit_value
    }

    // ----- aggregates -------------------------------------------------------------------

    fn struct_expression(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let ty = node
            .child_by_field_name("name")
            .map_or(Ty::Unknown, |name| {
                let path = segments(name, self.source);
                match self.resolve_item(&path) {
                    Some(Resolved::Type(local)) => Ty::Local(local),
                    Some(Resolved::Variant(owner, _)) => Ty::Local(owner),
                    Some(Resolved::External(path)) => Ty::External { path, args: vec![] },
                    _ if path == ["Self"] => self.unit.self_ty.clone().unwrap_or(Ty::Unknown),
                    _ => Ty::Unknown,
                }
            });
        let mut args = vec![];
        for item in node
            .child_by_field_name("body")
            .into_iter()
            .flat_map(children)
        {
            let value = match item.kind() {
                "field_initializer" => item.child_by_field_name("value").map(|value| {
                    let lowered = self.expression(value);
                    self.consume(value, lowered)
                }),
                "shorthand_field_initializer" => children(item)
                    .find(|c| c.kind() == "identifier")
                    .map(|name| {
                        let lowered = self.expression(name);
                        self.consume(name, lowered)
                    }),
                "base_field_initializer" => children(item).next().map(|base| self.expression(base)),
                _ => None,
            };
            args.extend(value);
        }
        let value = self.pure(at, "rs.struct", args.clone());
        for arg in args {
            self.alias(arg, value, AliasKind::May);
        }
        let exact = matches!(ty, Ty::Local(_));
        self.set_ty(value, ty, exact);
        value
    }

    fn aggregate(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let items: Vec<_> = children(node)
            .filter(|child| child.kind() != "attribute_item")
            .collect();
        let mut args = vec![];
        for item in items {
            let value = self.expression(item);
            args.push(self.consume(item, value));
        }
        let tuple = node.kind() == "tuple_expression";
        let value = self.pure(
            at,
            if tuple { "rs.tuple" } else { "rs.array" },
            args.clone(),
        );
        let ty = if tuple {
            Ty::Tuple(args.iter().map(|&arg| self.ty(arg)).collect())
        } else {
            Ty::Array(Box::new(
                args.first().map_or(Ty::Unknown, |&arg| self.ty(arg)),
            ))
        };
        for arg in args {
            self.alias(arg, value, AliasKind::May);
        }
        self.set_ty(value, ty, false);
        value
    }

    // ----- closures and async -----------------------------------------------------------

    fn closure_value(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let Some(unit) = self.units.items.iter().find(|unit| unit.node == node) else {
            return self.abstract_expr(node, OriginKind::PartialParse);
        };
        let (id, is_move, is_async) = (unit.id, unit.is_move, unit.kind == UnitKind::Async);
        let mut args = vec![];
        let mut mutable = vec![];
        for name in crate::scope::free_names(node, self.source) {
            let Some(key) = self.names.get(&name).cloned() else {
                continue;
            };
            let Some(&value) = self.state.as_ref().and_then(|s| s.env.get(&key)) else {
                continue;
            };
            if is_move {
                let ty = self.slots.get(&key).map_or(Ty::Unknown, |s| s.ty.clone());
                if self.units.table.is_copy(&ty) == Some(false) {
                    self.state_mut().moved.insert(key.clone(), true);
                }
            }
            if self.slots.get(&key).is_some_and(|slot| slot.mutable) && !is_move {
                mutable.push(key.clone());
            }
            if let Some(provenance) = self.mut_borrows.get(&value) {
                mutable.push(provenance.clone());
            }
            args.push(value);
        }
        let opcode = if is_async {
            "rs.async.block"
        } else {
            "rs.closure"
        };
        let value = self.pure(at, opcode, args.clone());
        if value == self.unit_value {
            return value;
        }
        let name = self.units.items[id as usize].name.clone();
        let expr = self.symbolic(opcode, vec![], None, Some(name), None);
        self.ir.values[value as usize].expr = Knowledge::Exact(expr);
        for arg in args {
            self.alias(arg, value, AliasKind::May);
        }
        self.bindings.insert(value, id);
        mutable.sort();
        mutable.dedup();
        self.captures.insert(value, mutable);
        value
    }

    fn await_expression(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let future = children(node)
            .next()
            .map_or(self.unit_value, |inner| self.expression(inner));
        if self.state.is_none() {
            return self.unit_value;
        }
        let mut spec = Spec::new("rs.await", vec![future])
            .effects(EffectMask::OPAQUE.then(&EffectMask::certain(EffectMask::SUSPEND)))
            .opaque(
                OriginKind::DynamicCall,
                "await polls a future that may run arbitrary code",
            );
        spec.split = false;
        let emitted = self.emit(at.clone(), spec);
        if let Some(origin) = emitted.origin.clone() {
            self.ir.calls.push(CallSite {
                inst: emitted.inst,
                targets: Knowledge::Unknown(origin),
            });
        }
        let state = self.state.take().expect("reachable suspension");
        self.arc(&state, FlowKind::Exception, None);
        self.arc(&state, FlowKind::Yield, None);
        let resume = self.arc(&state, FlowKind::Resume, None);
        self.state = self.merge(vec![resume], &at);
        emitted.value()
    }

    // ----- calls ------------------------------------------------------------------------

    fn associated(&self, owner: &str, name: &str) -> Callee {
        let methods = self.units.table.methods(owner, name);
        match methods.as_slice() {
            [(id, _)] => Callee::Local(*id),
            [] => Callee::Dynamic(format!(
                "associated function {name} of {owner} is derived or external"
            )),
            _ => Callee::Dynamic(format!(
                "associated function {name} of {owner} is ambiguous"
            )),
        }
    }

    fn call(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let Some(mut function) = node.child_by_field_name("function") else {
            return self.abstract_expr(node, OriginKind::PartialParse);
        };
        if function.kind() == "generic_function" {
            if let Some(inner) = function.child_by_field_name("function") {
                function = inner;
            }
        }
        let arg_nodes: Vec<_> = node
            .child_by_field_name("arguments")
            .into_iter()
            .flat_map(children)
            .filter(|child| child.kind() != "attribute_item")
            .collect();
        if function.kind() == "field_expression" {
            return self.method_call(at, function, &arg_nodes);
        }
        let local_callee = matches!(function.kind(), "identifier" | "self")
            && self.names.contains_key(self.text(function));
        if local_callee || !matches!(function.kind(), "identifier" | "scoped_identifier") {
            let callee = self.expression(function);
            let args = self.arguments(&arg_nodes);
            return self.indirect_call(at, callee, args);
        }
        let path = segments(function, self.source);
        let resolved = self.resolve_item(&path);
        let mut args = self.arguments(&arg_nodes);
        let callee = match resolved {
            Some(Resolved::Fn(id)) => Callee::Local(id),
            Some(Resolved::Type(local)) => Callee::Construct(Ty::Local(local)),
            Some(Resolved::Variant(owner, name)) => {
                if self
                    .units
                    .table
                    .variants
                    .get(&owner)
                    .is_some_and(|variants| variants.contains(&name))
                {
                    Callee::Construct(Ty::Local(owner))
                } else {
                    self.associated(&owner, &name)
                }
            }
            Some(Resolved::External(full)) => {
                let tail = path.last().map(String::as_str).unwrap_or_default();
                if path.len() == 1 && matches!(tail, "Some" | "Ok" | "Err") {
                    let head = if tail == "Some" {
                        "std::Option"
                    } else {
                        "std::Result"
                    };
                    let args_ty = args.first().map(|&a| self.ty(a)).into_iter().collect();
                    Callee::Construct(Ty::External {
                        path: head.into(),
                        args: args_ty,
                    })
                } else {
                    self.trait_static(&path, &args)
                        .unwrap_or(Callee::External(full))
                }
            }
            Some(Resolved::Trait(_)) | Some(Resolved::Module(_)) | Some(Resolved::Const(..)) => {
                Callee::Dynamic(format!("{} is not a callable item", path.join("::")))
            }
            Some(Resolved::Macro(_)) | None => {
                self.trait_static(&path, &args).unwrap_or_else(|| {
                    Callee::Dynamic(format!("callee {} is not resolved", path.join("::")))
                })
            }
        };
        if self.state.is_none() {
            return self.unit_value;
        }
        let refresh = self.refresh_keys(&args);
        match callee {
            Callee::Construct(ty) => {
                let boxed = matches!(&ty, Ty::External { path, .. } if path.ends_with("Box"));
                let mut spec = Spec::new("rs.construct", std::mem::take(&mut args));
                if boxed {
                    spec = spec.allocation();
                }
                let value = self.emit(at, spec).value();
                let exact = matches!(ty, Ty::Local(_));
                self.set_ty(value, ty, exact);
                value
            }
            Callee::Local(id) => self.local_call(at, id, args, refresh, None),
            Callee::External(full) => {
                let root = full.split("::").next().unwrap_or_default().to_owned();
                let dep = self.dependency(&root);
                let mut spec = Spec::new("rs.call", args.clone())
                    .effects(EffectMask::OPAQUE)
                    .opaque(
                        OriginKind::ExternalModule,
                        format!("call to {full} defined outside this file"),
                    );
                spec.deps.push(dep);
                spec.refresh = refresh;
                let emitted = self.emit(at, spec);
                self.unknown_site(&emitted);
                let value = emitted.value();
                if let Some(ty) = constructor_type(&full, &args, self) {
                    self.set_ty(value, ty, false);
                }
                value
            }
            Callee::Dynamic(reason) => {
                let mut spec = Spec::new("rs.call", args)
                    .effects(EffectMask::OPAQUE)
                    .opaque(OriginKind::DynamicCall, reason);
                spec.refresh = refresh;
                let emitted = self.emit(at, spec);
                self.unknown_site(&emitted);
                emitted.value()
            }
        }
    }

    /// `Trait::method(receiver, ...)` and `<T as Trait>::method` calls.
    fn trait_static(&self, path: &[String], args: &[ValueId]) -> Option<Callee> {
        let (name, owner) = path.split_last()?;
        if owner.is_empty() {
            return None;
        }
        let Some(Resolved::Trait(trait_path)) = self.resolve_item(owner) else {
            return None;
        };
        let receiver = args.first().map(|&arg| self.ty(arg))?;
        Some(match receiver.deref() {
            Ty::Local(ty) => {
                let methods: Vec<_> = self
                    .units
                    .table
                    .methods(ty, name)
                    .into_iter()
                    .filter(|(_, tr)| tr.as_deref() == Some(trait_path.as_str()))
                    .collect();
                match methods.as_slice() {
                    [(id, _)] => Callee::Local(*id),
                    _ => {
                        Callee::Dynamic(format!("{trait_path}::{name} has no unique impl for {ty}"))
                    }
                }
            }
            _ => Callee::Dynamic(format!(
                "{trait_path}::{name} dispatches on an unresolved receiver type"
            )),
        })
    }

    fn arguments(&mut self, nodes: &[Node<'tree>]) -> Vec<ValueId> {
        let mut values = vec![];
        for &node in nodes {
            let value = self.expression(node);
            values.push(self.consume(node, value));
        }
        values
    }

    /// Slots an operation may change through `&mut` arguments or captured state.
    fn refresh_keys(&self, args: &[ValueId]) -> Vec<String> {
        let mut keys = vec![];
        for arg in args {
            if let Some(key) = self.mut_borrows.get(arg) {
                keys.push(key.clone());
            }
            if let Some(captured) = self.captures.get(arg) {
                keys.extend(captured.iter().cloned());
            }
        }
        keys.sort();
        keys.dedup();
        keys
    }

    fn unknown_site(&mut self, emitted: &Emitted) {
        if emitted.inst != InstId::MAX {
            self.produced.insert(emitted.values[0]);
        }
        if let Some(origin) = emitted.origin.clone() {
            self.ir.calls.push(CallSite {
                inst: emitted.inst,
                targets: Knowledge::Unknown(origin),
            });
        }
    }

    fn local_call(
        &mut self,
        at: Span,
        id: FnId,
        args: Vec<ValueId>,
        refresh: Vec<String>,
        receiver: Option<ValueId>,
    ) -> ValueId {
        let callee = &self.units.items[id as usize];
        let symbol = callee.name.clone();
        let unsafe_callee = callee.is_unsafe;
        let ret = match callee.kind {
            UnitKind::Function => callee.node.child_by_field_name("return_type").map(|ty| {
                self.units.table.parse_type(
                    ty,
                    &{
                        let mut scope = callee.scope.clone();
                        scope.push(callee.short.clone());
                        scope
                    },
                    &callee.module,
                    callee.self_ty.as_ref(),
                    &callee.generics,
                )
            }),
            _ => None,
        };
        let is_async = callee.is_async;
        let mut spec = Spec::new("rs.call", args).effects(EffectMask::OPAQUE);
        spec.refresh = refresh;
        spec.target = receiver;
        if unsafe_callee && self.unsafe_depth == 0 && !self.unit.is_unsafe {
            spec = spec.opaque(
                OriginKind::DynamicCall,
                "call to unsafe fn outside unsafe context",
            );
        }
        let emitted = self.emit(at, spec);
        if emitted.inst == InstId::MAX {
            return self.unit_value;
        }
        let target = CallTarget {
            symbol,
            function: Some(id),
            external_dep: None,
        };
        let targets = match &emitted.origin {
            Some(origin) => Knowledge::Unknown(origin.clone()),
            None => Knowledge::Exact(vec![target]),
        };
        self.ir.calls.push(CallSite {
            inst: emitted.inst,
            targets,
        });
        let value = emitted.value();
        self.produced.insert(value);
        match ret {
            Some(ty) if !contains_generic(&ty) && !is_async => self.set_ty(value, ty, false),
            None if !is_async => self.set_ty(value, Ty::Unit, false),
            _ => {}
        }
        value
    }

    fn indirect_call(&mut self, at: Span, callee: ValueId, args: Vec<ValueId>) -> ValueId {
        if self.state.is_none() {
            return self.unit_value;
        }
        let mut refresh = self.refresh_keys(&args);
        if let Some(captured) = self.captures.get(&callee) {
            refresh.extend(captured.iter().cloned());
            refresh.sort();
            refresh.dedup();
        }
        let mut all = vec![callee];
        all.extend(args);
        if let Some(&id) = self.bindings.get(&callee) {
            return self.local_call(at, id, all, refresh, None);
        }
        let mut spec = Spec::new("rs.call.indirect", all)
            .effects(EffectMask::OPAQUE)
            .opaque(OriginKind::DynamicCall, "indirect call through a value");
        spec.refresh = refresh;
        let emitted = self.emit(at, spec);
        self.unknown_site(&emitted);
        emitted.value()
    }

    fn method_call(
        &mut self,
        at: Span,
        function: Node<'tree>,
        arg_nodes: &[Node<'tree>],
    ) -> ValueId {
        let Some(receiver_node) = function.child_by_field_name("value") else {
            return self.unit_value;
        };
        let name = function
            .child_by_field_name("field")
            .map_or(String::new(), |field| self.text(field).to_owned());
        let receiver = self.expression(receiver_node);
        let args = self.arguments(arg_nodes);
        if self.state.is_none() {
            return self.unit_value;
        }
        let receiver_ty = self.ty(receiver);
        let base = receiver_ty.deref().clone();
        let mut refresh = self.refresh_keys(&args);
        let receiver_key = self
            .place_key(receiver_node)
            .filter(|key| self.slots.get(key).is_some_and(|slot| slot.mutable))
            .or_else(|| self.mut_borrows.get(&receiver).cloned());
        let mut all = vec![receiver];
        all.extend(args.iter().copied());

        if let Some(cell) = receiver_ty.interior() {
            return self.interior_call(at, cell.to_owned(), &name, all, refresh);
        }
        if matches!(name.as_str(), "unwrap" | "expect") {
            let mut spec = Spec::new("rs.unwrap", all.clone())
                .effects(EffectMask::possible(EffectMask::RAISE));
            spec.refresh = refresh;
            let value = self.emit(at, spec).value();
            if let Ty::External { args, .. } = &base {
                if let Some(inner) = args.first() {
                    self.set_ty(value, inner.clone(), false);
                }
            }
            self.alias(receiver, value, AliasKind::May);
            return value;
        }
        if let Ty::Local(ty) = &base {
            let methods = self.units.table.methods(ty, &name);
            if let [(id, _)] = methods.as_slice() {
                let kind = self.units.items[*id as usize].receiver;
                match kind {
                    Receiver::RefMut => {
                        if let Some(key) = &receiver_key {
                            refresh.push(key.clone());
                        } else if let Some(key) = self.place_key(receiver_node) {
                            // `&mut self` on an owned binding requires it be `mut`; keep sound.
                            refresh.push(key);
                        }
                    }
                    Receiver::Value => {
                        all[0] = self.consume(receiver_node, receiver);
                    }
                    _ => {}
                }
                refresh.sort();
                refresh.dedup();
                let memory_target = matches!(kind, Receiver::RefMut).then_some(receiver);
                return self.local_call(at, *id, all, refresh, memory_target);
            }
            if name == "clone" && self.units.table.is_copy(&base) == Some(true)
                || (name == "clone" && methods.is_empty())
            {
                let value = self
                    .emit(at, Spec::new("rs.clone", all).allocation())
                    .value();
                self.set_ty(value, base.clone(), false);
                return value;
            }
        }
        let (kind, reason) = match &base {
            Ty::Dyn(bounds) => (
                OriginKind::DynamicCall,
                format!("dyn {} dispatch of {name}", bounds.join(" + ")),
            ),
            Ty::Generic {
                name: param,
                bounds,
            } => (
                OriginKind::DynamicCall,
                format!(
                    "method {name} on {param}: {} is open generic dispatch",
                    bounds.join(" + ")
                ),
            ),
            Ty::Local(ty) => (
                OriginKind::DynamicCall,
                format!("method {name} on {ty} is not uniquely implemented in this file"),
            ),
            Ty::External { path, .. } => (
                OriginKind::ExternalModule,
                format!("method {name} on {path} is defined outside this file"),
            ),
            _ => (
                OriginKind::DynamicCall,
                format!("method {name} on a receiver of uninferred type"),
            ),
        };
        if receiver_key.is_some() && !ITERATOR_METHODS.contains(&name.as_str()) {
            // An unknown method on a mutable binding may take `&mut self`.
            refresh.extend(receiver_key.clone());
            refresh.sort();
            refresh.dedup();
        }
        let opcode = if ITERATOR_METHODS.contains(&name.as_str()) {
            format!("rs.iter.{name}")
        } else {
            "rs.call.method".to_owned()
        };
        let mut spec = Spec::new("", all.clone())
            .effects(EffectMask::OPAQUE)
            .opaque(kind, reason);
        if kind == OriginKind::ExternalModule {
            if let Ty::External { path, .. } = &base {
                let root = path.split("::").next().unwrap_or_default().to_owned();
                spec.deps.push(self.dependency(&root));
            }
        }
        spec.refresh = refresh;
        spec.target = Some(receiver);
        let emitted = self.emit(
            at,
            Spec {
                opcode: &opcode,
                ..spec
            },
        );
        self.unknown_site(&emitted);
        let value = emitted.value();
        if value != self.unit_value {
            // Keep the receiver chain explicit: receiver, method name, arguments.
            let mut exprs = vec![self.value_expr(receiver)];
            exprs.push(self.symbolic("literal", vec![], None, Some(name.clone()), None));
            for arg in &args {
                exprs.push(self.value_expr(*arg));
            }
            self.symbolic("rs.method_chain", exprs, None, None, None);
            if ITERATOR_METHODS.contains(&name.as_str()) || name.starts_with("as_") {
                self.alias(receiver, value, AliasKind::May);
            }
            match name.as_str() {
                "any" | "all" | "is_empty" | "contains" | "is_some" | "is_none" | "is_ok"
                | "is_err" | "starts_with" | "ends_with" => {
                    self.tys.insert(value, Ty::Prim("bool".into()));
                }
                "len" | "count" => {
                    self.tys.insert(value, Ty::Prim("usize".into()));
                }
                "to_string" | "to_owned" if matches!(base, Ty::Prim(_)) => {
                    self.tys.insert(
                        value,
                        Ty::External {
                            path: "std::String".into(),
                            args: vec![],
                        },
                    );
                }
                _ => {}
            }
        }
        value
    }

    fn interior_call(
        &mut self,
        at: Span,
        cell: String,
        name: &str,
        args: Vec<ValueId>,
        refresh: Vec<String>,
    ) -> ValueId {
        let receiver = args[0];
        let reads = matches!(
            name,
            "get" | "borrow" | "load" | "read" | "try_borrow" | "try_read" | "get_ref"
        );
        let mut bits = EffectMask::READ;
        if !reads {
            bits |= EffectMask::WRITE;
        }
        if matches!(name, "borrow" | "borrow_mut") {
            // Dynamic borrow checking panics on conflict.
            bits |= EffectMask::RAISE;
        }
        if cell.starts_with("Atomic")
            || matches!(cell.as_str(), "Mutex" | "RwLock" | "OnceLock" | "LazyLock")
        {
            bits |= EffectMask::NONDETERMINISTIC;
        }
        let mut spec = Spec::new("rs.interior.call", args)
            .effects(EffectMask::possible(bits))
            .opaque(
                OriginKind::DynamicCall,
                format!("{cell}::{name} goes through interior mutability"),
            );
        spec.refresh = refresh;
        spec.target = Some(receiver);
        let emitted = self.emit(at, spec);
        self.unknown_site(&emitted);
        let value = emitted.value();
        self.alias(receiver, value, AliasKind::May);
        value
    }

    // ----- macros -----------------------------------------------------------------------

    fn macro_call(&mut self, node: Node<'tree>) -> ValueId {
        let at = span(node);
        let path = node
            .child_by_field_name("macro")
            .map(|name| segments(name, self.source))
            .unwrap_or_default();
        let name = path.last().cloned().unwrap_or_default();
        let mut operands = vec![];
        let mut touched = vec![];
        for tree in children(node).filter(|child| child.kind() == "token_tree") {
            for ident in token_names(tree, self.source) {
                if let Some(key) = self.names.get(&ident).cloned() {
                    if let Some(&value) = self.state.as_ref().and_then(|s| s.env.get(&key)) {
                        operands.push(value);
                        if self.slots.get(&key).is_some_and(|slot| slot.mutable) {
                            touched.push(key.clone());
                        }
                        if let Some(provenance) = self.mut_borrows.get(&value) {
                            touched.push(provenance.clone());
                        }
                    }
                }
            }
        }
        if self.state.is_none() {
            return self.unit_value;
        }
        let local = self.units.table.macros.contains(&name) && path.len() == 1;
        if PANICS.contains(&name.as_str()) && !local {
            self.panic(
                at,
                operands,
                Some((
                    OriginKind::DynamicCall,
                    format!("unexpanded {name}! panics"),
                )),
            );
            return self.unit_value;
        }
        let std_effects = match name.as_str() {
            "assert" | "assert_eq" | "assert_ne" | "debug_assert" | "debug_assert_eq"
            | "debug_assert_ne" => Some(EffectMask::possible(EffectMask::RAISE | EffectMask::READ)),
            "vec" | "format" | "format_args" | "concat" | "stringify" | "include_str" | "env"
            | "line" | "file" | "column" | "matches" | "cfg" => Some(EffectMask::possible(
                EffectMask::ALLOC | EffectMask::READ | EffectMask::RAISE,
            )),
            "print" | "println" | "eprint" | "eprintln" | "dbg" => Some(EffectMask::possible(
                EffectMask::IO | EffectMask::READ | EffectMask::RAISE,
            )),
            "write" | "writeln" => Some(EffectMask::possible(
                EffectMask::IO | EffectMask::READ | EffectMask::WRITE,
            )),
            _ => None,
        };
        let (effects, kind, reason, opcode) = match std_effects.filter(|_| !local) {
            Some(effects) => (
                effects,
                OriginKind::DynamicCall,
                format!("unexpanded standard macro {name}!"),
                "rs.macro.std",
            ),
            None => (
                EffectMask::OPAQUE,
                OriginKind::PartialParse,
                format!(
                    "unexpanded macro {}! has no parsed expansion",
                    path.join("::")
                ),
                "rs.macro.opaque",
            ),
        };
        let writes = effects.may & EffectMask::WRITE != 0;
        let mut spec = Spec::new(opcode, operands.clone())
            .effects(effects)
            .opaque(kind, reason);
        if matches!(name.as_str(), "vec" | "format") && !local {
            spec = spec.allocation();
        }
        if writes {
            touched.sort();
            touched.dedup();
            spec.refresh = touched;
        }
        let emitted = self.emit(at, spec);
        let value = emitted.value();
        if value == self.unit_value {
            return value;
        }
        self.produced.insert(value);
        let ty = match name.as_str() {
            "vec" if !local => Some(Ty::External {
                path: "std::Vec".into(),
                args: vec![],
            }),
            "format" if !local => Some(Ty::External {
                path: "std::String".into(),
                args: vec![],
            }),
            "matches" if !local => Some(Ty::Prim("bool".into())),
            _ => None,
        };
        if let Some(ty) = ty {
            self.tys.insert(value, ty);
        }
        value
    }
}

fn contains_generic(ty: &Ty) -> bool {
    match ty {
        Ty::Generic { .. } | Ty::Unknown => true,
        Ty::Ref { inner, .. } | Ty::Ptr(inner) | Ty::Array(inner) => contains_generic(inner),
        Ty::Tuple(items) => items.iter().any(contains_generic),
        Ty::External { args, .. } => args.iter().any(contains_generic),
        _ => false,
    }
}

/// Static types of common standard-library constructors (`RefCell::new(..)`).
fn constructor_type(full: &str, args: &[ValueId], builder: &Builder<'_, '_>) -> Option<Ty> {
    let (owner, function) = full.rsplit_once("::")?;
    if !matches!(
        function,
        "new" | "from" | "default" | "with_capacity" | "new_cyclic" | "pin"
    ) {
        return None;
    }
    let head = owner.rsplit("::").next()?;
    if !head.starts_with(|c: char| c.is_uppercase()) {
        return None;
    }
    let wraps = matches!(
        head,
        "Rc" | "Arc" | "Box" | "Cell" | "RefCell" | "Mutex" | "RwLock"
    );
    let inner = if wraps {
        args.first()
            .map(|&arg| builder.ty(arg))
            .into_iter()
            .collect()
    } else {
        vec![]
    };
    Some(Ty::External {
        path: owner.to_owned(),
        args: inner,
    })
}

/// Decimal value of an integer literal (underscores, radix prefixes, suffixes).
fn integer_value(spelled: &str) -> Option<String> {
    let (negative, body) = match spelled.strip_prefix('-') {
        Some(rest) => (true, rest.trim()),
        None => (false, spelled),
    };
    let mut digits: String = body.chars().filter(|c| *c != '_').collect();
    for prim in crate::types::PRIMS {
        if prim.starts_with(['i', 'u']) {
            if let Some(stripped) = digits.strip_suffix(prim) {
                digits = stripped.to_owned();
                break;
            }
        }
    }
    let (radix, digits) = match digits.get(..2) {
        Some("0x") => (16, &digits[2..]),
        Some("0o") => (8, &digits[2..]),
        Some("0b") => (2, &digits[2..]),
        _ => (10, digits.as_str()),
    };
    let value = u128::from_str_radix(digits, radix).ok()?;
    Some(if negative && value != 0 {
        format!("-{value}")
    } else {
        value.to_string()
    })
}
