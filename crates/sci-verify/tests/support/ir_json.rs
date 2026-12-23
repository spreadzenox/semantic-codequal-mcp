//! Test-only reader for canonical IR JSON (`sci_ir` only serializes). The
//! fixtures under `tests/fixtures/xlang` are the canonical output of the real
//! Go, TypeScript and Rust frontends on the sibling source files; every load
//! is checked by re-serializing to the exact same canonical bytes.
#![allow(dead_code)]

use sci_ir::*;
use serde_json::Value as J;
use std::collections::BTreeMap;

fn u(v: &J) -> u32 {
    v.as_u64().and_then(|x| u32::try_from(x).ok()).expect("u32")
}

fn u64_(v: &J) -> u64 {
    v.as_u64().expect("u64")
}

fn s(v: &J) -> String {
    v.as_str().expect("string").to_owned()
}

fn opt_s(v: &J) -> Option<String> {
    v.as_str().map(str::to_owned)
}

fn ids(v: &J) -> Vec<u32> {
    v.as_array().expect("array").iter().map(u).collect()
}

fn span(v: &J) -> Span {
    Span {
        file: u(&v["file"]),
        start: u64_(&v["start"]),
        end: u64_(&v["end"]),
    }
}

fn effects(v: &J) -> EffectMask {
    EffectMask {
        must: u(&v["must"]),
        may: u(&v["may"]),
    }
}

fn types(v: &J) -> TypeSet {
    TypeSet {
        atoms: v["atoms"]
            .as_array()
            .expect("atoms")
            .iter()
            .map(s)
            .collect(),
        open: v["open"].as_bool().expect("open"),
    }
}

fn range(v: &J) -> ValueRange {
    ValueRange {
        repr: s(&v["repr"]),
        lower: opt_s(&v["lower"]),
        upper: opt_s(&v["upper"]),
        finite: v["finite"].as_bool().unwrap(),
        may_nan: v["may_nan"].as_bool().unwrap(),
        may_neg_inf: v["may_neg_inf"].as_bool().unwrap(),
        may_pos_inf: v["may_pos_inf"].as_bool().unwrap(),
        may_neg_zero: v["may_neg_zero"].as_bool().unwrap(),
    }
}

fn origin_kind(v: &J) -> OriginKind {
    match v.as_str().unwrap() {
        "dynamic_call" => OriginKind::DynamicCall,
        "external_module" => OriginKind::ExternalModule,
        "dynamic_attribute" => OriginKind::DynamicAttribute,
        "eval" => OriginKind::Eval,
        "partial_parse" => OriginKind::PartialParse,
        "join" => OriginKind::Join,
        "widening" => OriginKind::Widening,
        other => panic!("origin kind {other}"),
    }
}

fn flow(v: &J) -> FlowKind {
    match v.as_str().unwrap() {
        "normal" => FlowKind::Normal,
        "true" => FlowKind::True,
        "false" => FlowKind::False,
        "exception" => FlowKind::Exception,
        "finally" => FlowKind::Finally,
        "resume" => FlowKind::Resume,
        "return" => FlowKind::Return,
        "raise" => FlowKind::Raise,
        "yield" => FlowKind::Yield,
        other => panic!("flow {other}"),
    }
}

fn dependence(v: &J) -> Dependence {
    match v.as_str().unwrap() {
        "data" => Dependence::Data,
        "control" => Dependence::Control,
        "memory" => Dependence::Memory,
        "effect" => Dependence::Effect,
        "exception" => Dependence::Exception,
        other => panic!("dependence {other}"),
    }
}

fn alias_kind(v: &J) -> AliasKind {
    match v.as_str().unwrap() {
        "must" => AliasKind::Must,
        "may" => AliasKind::May,
        "disjoint" => AliasKind::Disjoint,
        other => panic!("alias {other}"),
    }
}

fn assumption_kind(v: &J) -> AssumptionKind {
    match v.as_str().unwrap() {
        "type" => AssumptionKind::Type,
        "range" => AssumptionKind::Range,
        "dispatch" => AssumptionKind::Dispatch,
        "no_alias" => AssumptionKind::NoAlias,
        "purity" => AssumptionKind::Purity,
        "environment" => AssumptionKind::Environment,
        "bound" => AssumptionKind::Bound,
        other => panic!("assumption {other}"),
    }
}

struct Ctx {
    unknowns: BTreeMap<String, UnknownOrigin>,
    assumptions: BTreeMap<u32, Assumption>,
}

impl Ctx {
    fn knowledge<T>(&self, v: &J, read: impl Fn(&J) -> T) -> Knowledge<T> {
        match v["kind"].as_str().unwrap() {
            "exact" => Knowledge::Exact(read(&v["value"])),
            "approx" => Knowledge::Approx(read(&v["value"])),
            "conditional" => Knowledge::Conditional(
                read(&v["value"]),
                ids(&v["assumptions"])
                    .iter()
                    .map(|id| self.assumptions[id].clone())
                    .collect(),
            ),
            "unknown" => Knowledge::Unknown(self.unknowns[v["origin"].as_str().unwrap()].clone()),
            other => panic!("knowledge {other}"),
        }
    }
}

fn unknown_origin(v: &J) -> UnknownOrigin {
    UnknownOrigin {
        reason: String::new(),
        id: s(&v["id"]),
        kind: origin_kind(&v["kind"]),
        span: span(&v["span"]),
        inst: v["inst"].as_u64().map(|x| x as u32),
        operands: ids(&v["operands"]),
        results: ids(&v["results"]),
        dependencies: ids(&v["dependencies"]),
        effects: effects(&v["effects"]),
        causes: v["causes"].as_array().unwrap().iter().map(s).collect(),
    }
}

fn function(v: &J) -> FunctionIr {
    let assumptions: Vec<Assumption> = v["assumptions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| Assumption {
            id: u(&a["id"]),
            kind: assumption_kind(&a["kind"]),
            predicate: u(&a["predicate"]),
            span: span(&a["span"]),
        })
        .collect();
    let unknowns: Vec<UnknownOrigin> = v["unknowns"]
        .as_array()
        .unwrap()
        .iter()
        .map(unknown_origin)
        .collect();
    let ctx = Ctx {
        unknowns: unknowns.iter().map(|o| (o.id.clone(), o.clone())).collect(),
        assumptions: assumptions.iter().map(|a| (a.id, a.clone())).collect(),
    };
    let array = |key: &str| v[key].as_array().unwrap_or_else(|| panic!("{key}"));
    FunctionIr {
        id: u(&v["id"]),
        span: span(&v["span"]),
        entry: u(&v["entry"]),
        params: ids(&v["params"]),
        values: array("values")
            .iter()
            .map(|x| Value {
                id: u(&x["id"]),
                declared_types: (!x["declared_types"].is_null())
                    .then(|| types(&x["declared_types"])),
                types: ctx.knowledge(&x["types"], types),
                range: ctx.knowledge(&x["range"], range),
                expr: ctx.knowledge(&x["expr"], u),
            })
            .collect(),
        blocks: array("blocks")
            .iter()
            .map(|b| Block {
                id: u(&b["id"]),
                insts: b["insts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|i| Instruction {
                        id: u(&i["id"]),
                        opcode: s(&i["opcode"]),
                        args: ids(&i["args"]),
                        results: ids(&i["results"]),
                        phi_inputs: i["phi_inputs"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|p| PhiInput {
                                cfg_edge: u(&p["cfg_edge"]),
                                value: u(&p["value"]),
                            })
                            .collect(),
                        effects: effects(&i["effects"]),
                        mutations: i["mutations"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|m| Mutation {
                                target: u(&m["target"]),
                                before: u(&m["before"]),
                                after: u(&m["after"]),
                                guard: m["guard"].as_u64().map(|x| x as u32),
                            })
                            .collect(),
                        raises: ctx.knowledge(&i["raises"], types),
                        allocation: (!i["allocation"].is_null()).then(|| {
                            let a = &i["allocation"];
                            Allocation {
                                object: u(&a["object"]),
                                size_bytes: ctx.knowledge(&a["size_bytes"], u),
                                escapes: ctx.knowledge(&a["escapes"], |x| x.as_bool().unwrap()),
                            }
                        }),
                        span: span(&i["span"]),
                    })
                    .collect(),
            })
            .collect(),
        cfg: array("cfg")
            .iter()
            .map(|e| CfgEdge {
                id: u(&e["id"]),
                from: u(&e["from"]),
                to: e["to"].as_u64().map(|x| x as u32),
                kind: flow(&e["kind"]),
                guard: e["guard"].as_u64().map(|x| x as u32),
            })
            .collect(),
        dfg: array("dfg")
            .iter()
            .map(|e| DfgEdge {
                value: u(&e["value"]),
                user: u(&e["user"]),
                operand: u(&e["operand"]),
                via: e["via"].as_u64().map(|x| x as u32),
            })
            .collect(),
        pdg: array("pdg")
            .iter()
            .map(|e| PdgEdge {
                from: u(&e["from"]),
                to: u(&e["to"]),
                kind: dependence(&e["kind"]),
            })
            .collect(),
        expressions: array("expressions")
            .iter()
            .map(|e| SymbolicExpr {
                id: u(&e["id"]),
                op: s(&e["op"]),
                args: ids(&e["args"]),
                value: e["value"].as_u64().map(|x| x as u32),
                literal: opt_s(&e["literal"]),
                symbol: opt_s(&e["symbol"]),
            })
            .collect(),
        constraints: array("constraints")
            .iter()
            .map(|c| Constraint {
                id: u(&c["id"]),
                predicate: u(&c["predicate"]),
            })
            .collect(),
        aliases: array("aliases")
            .iter()
            .map(|a| Alias {
                left: u(&a["left"]),
                right: u(&a["right"]),
                fact: ctx.knowledge(&a["fact"], alias_kind),
            })
            .collect(),
        assumptions,
        unknowns,
        calls: array("calls")
            .iter()
            .map(|c| CallSite {
                inst: u(&c["inst"]),
                targets: ctx.knowledge(&c["targets"], |t| {
                    t.as_array()
                        .unwrap()
                        .iter()
                        .map(|t| CallTarget {
                            symbol: s(&t["symbol"]),
                            function: t["function"].as_u64().map(|x| x as u32),
                            external_dep: t["external_dep"].as_u64().map(|x| x as u32),
                        })
                        .collect()
                }),
            })
            .collect(),
        external_deps: array("external_deps")
            .iter()
            .map(|d| ExternalDep {
                id: u(&d["id"]),
                key: s(&d["key"]),
                digest: opt_s(&d["digest"]),
            })
            .collect(),
    }
}

/// Parse canonical IR JSON; panics unless it re-serializes to the same bytes
/// and validates.
pub fn module(text: &str) -> ModuleIr {
    let v: J = serde_json::from_str(text).expect("IR JSON");
    let language = match v["language"].as_str().unwrap() {
        "python" => Language::Python,
        "typescript" => Language::TypeScript,
        "javascript" => Language::JavaScript,
        "go" => Language::Go,
        "rust" => Language::Rust,
        "c" => Language::C,
        "cpp" => Language::Cpp,
        other => panic!("language {other}"),
    };
    let module = ModuleIr {
        schema_version: u(&v["schema_version"]),
        language,
        files: v["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| SourceFile {
                id: u(&f["id"]),
                path: s(&f["path"]),
                digest: s(&f["digest"]),
            })
            .collect(),
        functions: v["functions"]
            .as_array()
            .unwrap()
            .iter()
            .map(function)
            .collect(),
    };
    assert_eq!(module.to_canonical_json().unwrap(), text.trim_end());
    module.validate().expect("fixture IR validates");
    module
}
