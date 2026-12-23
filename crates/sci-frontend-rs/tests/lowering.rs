//! Integration tests for Rust lowering to validated semantic IR v2.

use sci_frontend_rs::{lower_rust, RustFrontend};
use sci_ir::*;
use std::collections::BTreeSet;

/// Lower, validate, and check byte-identical canonical JSON across runs.
fn lower(source: &str) -> ModuleIr {
    let module = lower_rust("src/lib.rs", source);
    if let Err(errors) = module.validate() {
        let messages: Vec<_> = errors.iter().map(ToString::to_string).collect();
        panic!("invalid IR:\n{}", messages.join("\n"));
    }
    let again = RustFrontend::new().parse("src/lib.rs", source).lower();
    assert_eq!(
        module.to_canonical_json().unwrap(),
        again.to_canonical_json().unwrap(),
        "canonical JSON must be deterministic"
    );
    assert_eq!(module.schema_version, SCHEMA_VERSION_V2);
    assert_eq!(module.language, Language::Rust);
    module
}

/// The function unit whose span starts where `needle` first occurs.
fn unit<'a>(module: &'a ModuleIr, source: &str, needle: &str) -> &'a FunctionIr {
    let start = source
        .find(needle)
        .unwrap_or_else(|| panic!("{needle} not in source")) as u64;
    module
        .functions
        .iter()
        .find(|f| f.span.start == start && f.id != 0)
        .unwrap_or_else(|| panic!("no unit starts at {needle}"))
}

fn insts(f: &FunctionIr) -> Vec<&Instruction> {
    f.blocks.iter().flat_map(|b| &b.insts).collect()
}

fn ops(f: &FunctionIr, opcode: &str) -> Vec<Instruction> {
    insts(f)
        .into_iter()
        .filter(|i| i.opcode == opcode)
        .cloned()
        .collect()
}

fn has_op(f: &FunctionIr, opcode: &str) -> bool {
    !ops(f, opcode).is_empty()
}

fn exact_targets(f: &FunctionIr) -> Vec<String> {
    f.calls
        .iter()
        .filter_map(|c| match &c.targets {
            Knowledge::Exact(t) => Some(t.iter().map(|t| t.symbol.clone())),
            _ => None,
        })
        .flatten()
        .collect()
}

fn unknown_calls(f: &FunctionIr) -> Vec<&UnknownOrigin> {
    f.calls.iter().filter_map(|c| c.targets.origin()).collect()
}

fn origins(f: &FunctionIr, kind: OriginKind) -> Vec<&UnknownOrigin> {
    f.unknowns.iter().filter(|u| u.kind == kind).collect()
}

fn edges(f: &FunctionIr, kind: FlowKind) -> Vec<&CfgEdge> {
    f.cfg.iter().filter(|e| e.kind == kind).collect()
}

fn inst_of(f: &FunctionIr, value: ValueId) -> Option<&Instruction> {
    insts(f).into_iter().find(|i| i.results.contains(&value))
}

fn returned(f: &FunctionIr) -> Vec<ValueId> {
    ops(f, "rs.return").iter().map(|i| i.args[0]).collect()
}

fn aliased(f: &FunctionIr, a: ValueId, b: ValueId, kind: AliasKind) -> bool {
    f.aliases
        .iter()
        .any(|x| (x.left, x.right) == (a.min(b), a.max(b)) && x.fact.value() == Some(&kind))
}

const CLAP_LIKE: &str = r#"
use std::collections::BTreeMap;
use std::fmt::{self, Display};
use clap::{Arg, ArgAction, Command as Cmd};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ValueKind { Flag, Single, Many }

#[derive(Debug)]
pub struct ArgSpec { name: String, kind: ValueKind, required: bool }

pub struct Parser { specs: Vec<ArgSpec>, values: BTreeMap<String, Vec<String>> }

pub trait Validate {
    fn validate(&self) -> Result<(), String>;
    fn is_valid(&self) -> bool { self.validate().is_ok() }
}

impl ArgSpec {
    pub fn new(name: &str) -> Self {
        ArgSpec { name: name.to_string(), kind: ValueKind::Flag, required: false }
    }
    pub fn kind(mut self, kind: ValueKind) -> Self { self.kind = kind; self }
    pub fn required(mut self, yes: bool) -> Self { self.required = yes; self }
}

impl Validate for ArgSpec {
    fn validate(&self) -> Result<(), String> {
        if self.name.is_empty() { return Err(format!("empty name")); }
        Ok(())
    }
}

impl Display for ArgSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "--{}", self.name) }
}

impl Parser {
    pub fn new() -> Self { Parser { specs: Vec::new(), values: BTreeMap::new() } }

    pub fn arg(mut self, spec: ArgSpec) -> Self { self.specs.push(spec); self }

    pub fn parse(&mut self, argv: &[String]) -> Result<usize, String> {
        let mut index = 0;
        while index < argv.len() {
            let token = &argv[index];
            let Some(name) = token.strip_prefix("--") else {
                return Err(format!("unexpected {token}"));
            };
            let spec = self.specs.iter().find(|s| s.name == name).ok_or("unknown")?;
            match spec.kind {
                ValueKind::Flag => { self.values.entry(name.to_string()).or_default(); }
                ValueKind::Single | ValueKind::Many if index + 1 < argv.len() => {
                    index += 1;
                    self.values.entry(name.to_string()).or_default().push(argv[index].clone());
                }
                _ => return Err(String::from("missing value")),
            }
            index += 1;
        }
        Ok(self.values.len())
    }
}

pub fn build() -> Cmd {
    Cmd::new("demo")
        .arg(Arg::new("verbose").short('v').action(ArgAction::Count))
        .arg(Arg::new("name").required(true))
}

pub fn run(argv: Vec<String>) -> Result<(), String> {
    let spec = ArgSpec::new("verbose").kind(ValueKind::Flag).required(false);
    spec.validate()?;
    let ok = spec.is_valid();
    let mut parser = Parser::new().arg(spec);
    let count = parser.parse(&argv)?;
    let matches = build().get_matches_from(argv);
    match matches.subcommand() {
        Some(("serve", sub)) => println!("serve {:?}", sub),
        Some((other, _)) if other.starts_with('x') => println!("x"),
        _ => {}
    }
    if ok && count > 0 { Ok(()) } else { Err("bad".into()) }
}
"#;

#[test]
fn simple_functions_validate_with_file_metadata() {
    let source = "pub fn sum(a: i32, b: i32) -> i32 { a + b }\nfn main() {}\n";
    let module = lower(source);
    assert_eq!(module.files.len(), 1);
    assert_eq!(module.files[0].path, "src/lib.rs");
    assert_eq!(
        module.files[0].digest,
        blake3::hash(source.as_bytes()).to_hex().as_str()
    );
    assert_eq!(module.functions.len(), 3, "module unit plus two functions");
    let sum = unit(&module, source, "pub fn sum");
    assert_eq!(sum.params.len(), 2);
    let add = &ops(sum, "rs.binop.add")[0];
    assert_eq!(add.args, sum.params);
    assert_eq!(returned(sum), add.results);
    let declared = sum.values[sum.params[0] as usize].declared_types.clone();
    assert_eq!(declared, Some(TypeSet::closed(["i32"])));
}

#[test]
fn canonical_json_is_byte_identical_across_frontends() {
    let first = RustFrontend::new()
        .parse("src/lib.rs", CLAP_LIKE)
        .lower()
        .to_canonical_json()
        .unwrap();
    for _ in 0..3 {
        let mut frontend = RustFrontend::new();
        let again = frontend.parse("src/lib.rs", CLAP_LIKE).lower();
        again.validate().unwrap();
        assert_eq!(again.to_canonical_json().unwrap(), first);
    }
}

#[test]
fn reparse_is_equivalent_to_fresh_parse() {
    let mut frontend = RustFrontend::new();
    let mut parsed = frontend.parse("src/lib.rs", CLAP_LIKE);
    let before = parsed.lower();
    frontend.reparse(&mut parsed, CLAP_LIKE);
    assert_eq!(parsed.lower(), before, "a no-op reparse keeps the IR");
    let edited = CLAP_LIKE.replace("index += 1;\n        }", "index += 2;\n        }");
    assert_ne!(edited, CLAP_LIKE);
    frontend.reparse(&mut parsed, edited.clone());
    assert_eq!(parsed.source(), edited);
    let fresh = RustFrontend::new().parse("src/lib.rs", edited.clone());
    assert_eq!(
        parsed.tree().root_node().to_sexp(),
        fresh.tree().root_node().to_sexp()
    );
    let reparsed = parsed.lower();
    reparsed.validate().unwrap();
    assert_eq!(
        reparsed.to_canonical_json().unwrap(),
        fresh.lower().to_canonical_json().unwrap()
    );
    // Edits spanning multi-byte characters keep UTF-8 boundaries.
    let unicode = "fn é() -> &'static str { \"héllo\" }";
    let mut parsed = frontend.parse("src/u.rs", unicode);
    let changed = unicode.replace("héllo", "hèllo wörld");
    frontend.reparse(&mut parsed, changed.clone());
    let fresh = RustFrontend::new().parse("src/u.rs", changed);
    assert_eq!(parsed.lower(), fresh.lower());
}

#[test]
fn frontend_trait_validates_paths_and_dialects() {
    let mut frontend = RustFrontend::new();
    let ok = frontend
        .lower(Input {
            path: "src/main.rs",
            source: "fn main() { let x = 1; }",
            dialect: Dialect::Rs,
        })
        .unwrap();
    assert!(matches!(ok, Lowered::Module(_)));
    assert!(frontend
        .lower(Input {
            path: "../escape.rs",
            source: "fn main() {}",
            dialect: Dialect::Rs,
        })
        .is_err());
    let other = frontend
        .lower(Input {
            path: "a.go",
            source: "package a",
            dialect: Dialect::Go,
        })
        .unwrap();
    assert!(matches!(other, Lowered::Excluded(_)));
}

#[test]
fn use_trees_nested_aliased_and_glob() {
    let source = r#"
use std::collections::{HashMap, BTreeMap as Map, hash_map::{self, Entry}};
use crate::util::*;
use self::util::helper as h;
use serde::{Deserialize, Serialize};
mod util { pub fn helper() -> u8 { 1 } pub fn other() -> u8 { 2 } }
fn f() -> u8 { other() + h() }
"#;
    let module = lower(source);
    let root = &module.functions[0];
    let labels: BTreeSet<String> = root
        .unknowns
        .iter()
        .filter(|u| u.kind == OriginKind::ExternalModule)
        .map(|u| u.reason.clone())
        .collect();
    for expected in [
        "use std::collections::HashMap resolves outside this file",
        "use std::collections::BTreeMap as Map resolves outside this file",
        "use std::collections::hash_map resolves outside this file",
        "use std::collections::hash_map::Entry resolves outside this file",
        "use serde::Deserialize resolves outside this file",
    ] {
        assert!(labels.contains(expected), "missing {expected}: {labels:?}");
    }
    let keys: BTreeSet<_> = root.external_deps.iter().map(|d| d.key.as_str()).collect();
    assert_eq!(keys, BTreeSet::from(["serde", "std"]));
    assert_eq!(
        ops(root, "rs.use").len(),
        2,
        "glob and alias of local items"
    );
    let f = unit(&module, source, "fn f()");
    let targets = exact_targets(f);
    assert!(
        targets.contains(&"crate::util::other".to_owned()),
        "{targets:?}"
    );
    assert!(
        targets.contains(&"crate::util::helper".to_owned()),
        "{targets:?}"
    );
}

#[test]
fn inline_and_declared_modules() {
    let source = r#"
mod outer {
    pub mod inner { pub fn deep() -> i32 { super::up() } }
    pub fn up() -> i32 { 1 }
}
mod elsewhere;
fn call() -> i32 { outer::inner::deep() + crate::outer::up() + elsewhere::thing() }
"#;
    let module = lower(source);
    let root = &module.functions[0];
    let external = origins(root, OriginKind::ExternalModule);
    assert_eq!(external.len(), 1);
    assert!(external[0].reason.contains("module elsewhere"));
    let deep = unit(&module, source, "pub fn deep");
    assert_eq!(exact_targets(deep), ["crate::outer::up"]);
    let call = unit(&module, source, "fn call");
    let targets = exact_targets(call);
    assert_eq!(targets, ["crate::outer::inner::deep", "crate::outer::up"]);
    // A path into a module declared in another file stays unknown.
    assert_eq!(unknown_calls(call).len(), 1);
}

#[test]
fn associated_functions_and_inherent_methods_resolve_exactly() {
    let source = r#"
#[derive(Clone, Copy)]
struct Point { x: i32, y: i32 }
impl Point {
    fn new(x: i32, y: i32) -> Self { Self { x, y } }
    fn norm(&self) -> i32 { self.x * self.x + self.y * self.y }
    fn scale(&mut self, k: i32) { self.x *= k; self.y *= k; }
    fn into_pair(self) -> (i32, i32) { (self.x, self.y) }
}
fn use_point() -> i32 {
    let mut p = Point::new(1, 2);
    p.scale(3);
    let n = p.norm();
    let (a, b) = p.into_pair();
    n + a + b
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn use_point");
    assert_eq!(
        exact_targets(f),
        [
            "crate::Point::new",
            "crate::Point::scale",
            "crate::Point::norm",
            "crate::Point::into_pair"
        ]
    );
    // `&mut self` refreshes the receiver binding with a mutation edge.
    let scale = ops(f, "rs.call")
        .into_iter()
        .find(|i| i.mutations.iter().any(|m| m.target == i.args[0]))
        .expect("receiver mutation");
    assert!(scale.effects.may & EffectMask::WRITE != 0);
    let new_ = unit(&module, source, "fn new");
    let built = &ops(new_, "rs.struct")[0];
    assert_eq!(
        new_.values[built.results[0] as usize].types,
        Knowledge::Exact(TypeSet::closed(["crate::Point"]))
    );
    let norm = unit(&module, source, "fn norm");
    assert_eq!(ops(norm, "rs.field").len(), 4);
    assert!(norm.values[norm.params[0] as usize]
        .declared_types
        .as_ref()
        .is_some_and(|t| t.atoms == ["&crate::Point"]));
}

#[test]
fn trait_impls_and_default_methods_resolve_for_concrete_types() {
    let source = r#"
trait Shape { fn area(&self) -> f64; fn describe(&self) -> f64 { self.area() * 2.0 } }
struct Square(f64);
struct Circle { r: f64 }
impl Shape for Square { fn area(&self) -> f64 { self.0 * self.0 } }
impl Shape for Circle { fn area(&self) -> f64 { 3.0 * self.r * self.r } }
fn total() -> f64 {
    let s = Square(2.0);
    let c = Circle { r: 1.0 };
    s.area() + c.describe() + Shape::area(&c)
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn total");
    assert_eq!(
        exact_targets(f),
        [
            "<crate::Square as crate::Shape>::area",
            "crate::Shape::describe",
            "<crate::Circle as crate::Shape>::area"
        ]
    );
    // Inside the default method `Self` is an open generic: no exact target.
    let describe = unit(&module, source, "fn describe");
    assert!(exact_targets(describe).is_empty());
    let unknown = unknown_calls(describe);
    assert!(unknown.iter().any(|o| o.kind == OriginKind::DynamicCall));
}

#[test]
fn dyn_trait_and_open_generics_are_unknown_dynamic_calls() {
    let source = r#"
trait Speak { fn speak(&self) -> u8; }
struct Dog;
impl Speak for Dog { fn speak(&self) -> u8 { 1 } }
fn by_dyn(x: &dyn Speak) -> u8 { x.speak() }
fn by_box(x: Box<dyn Speak>) -> u8 { x.speak() }
fn by_generic<T: Speak>(x: &T) -> u8 { x.speak() }
fn by_where<T>(x: T) -> u8 where T: Speak + Clone { x.speak() }
fn by_impl(x: impl Speak) -> u8 { x.speak() }
fn closed() -> u8 { Dog.speak() }
"#;
    let module = lower(source);
    for needle in ["fn by_dyn", "fn by_generic", "fn by_where", "fn by_impl"] {
        let f = unit(&module, source, needle);
        assert!(exact_targets(f).is_empty(), "{needle}");
        let calls: Vec<_> = unknown_calls(f)
            .into_iter()
            .filter(|o| o.reason.contains("speak"))
            .collect();
        assert_eq!(calls.len(), 1, "{needle}");
        assert_eq!(calls[0].kind, OriginKind::DynamicCall, "{needle}");
        assert!(
            calls[0].reason.contains("dyn") || calls[0].reason.contains("generic"),
            "{needle}: {}",
            calls[0].reason
        );
    }
    let boxed = unit(&module, source, "fn by_box");
    assert!(exact_targets(boxed).is_empty());
    let closed = unit(&module, source, "fn closed");
    assert_eq!(
        exact_targets(closed),
        ["<crate::Dog as crate::Speak>::speak"]
    );
}

#[test]
fn ambiguous_trait_methods_are_not_exact() {
    let source = r#"
trait A { fn name(&self) -> u8; }
trait B { fn name(&self) -> u8; }
struct S;
impl A for S { fn name(&self) -> u8 { 1 } }
impl B for S { fn name(&self) -> u8 { 2 } }
fn pick(s: S) -> u8 { s.name() + A::name(&s) }
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn pick");
    assert_eq!(exact_targets(f), ["<crate::S as crate::A>::name"]);
    let unknown = unknown_calls(f);
    assert!(unknown[0].reason.contains("not uniquely implemented"));
}

#[test]
fn external_crate_calls_are_external_module_unknowns() {
    let module = lower(CLAP_LIKE);
    let build = unit(&module, CLAP_LIKE, "pub fn build");
    let calls = unknown_calls(build);
    assert!(!calls.is_empty());
    assert!(calls
        .iter()
        .all(|o| matches!(o.kind, OriginKind::ExternalModule | OriginKind::DynamicCall)));
    assert!(
        calls
            .iter()
            .filter(|o| o.kind == OriginKind::ExternalModule)
            .count()
            >= 4
    );
    let keys: Vec<_> = build.external_deps.iter().map(|d| d.key.as_str()).collect();
    assert_eq!(keys, ["clap"]);
    assert!(calls
        .iter()
        .filter(|o| o.kind == OriginKind::ExternalModule)
        .all(|o| o.dependencies == [0]));
    assert!(calls
        .iter()
        .any(|o| o.reason == "call to clap::Command::new defined outside this file"));
    // Builder chains keep receivers: each `.arg(..)` consumes the previous result.
    let chain: Vec<_> = ops(build, "rs.call.method");
    let mut produced = BTreeSet::new();
    for inst in insts(build) {
        if inst.opcode == "rs.call" || inst.opcode == "rs.call.method" {
            produced.insert(inst.results[0]);
        }
    }
    assert!(chain.iter().all(|i| produced.contains(&i.args[0])));
}

#[test]
fn clap_style_parser_lowers_with_mixed_resolution() {
    let module = lower(CLAP_LIKE);
    let run = unit(&module, CLAP_LIKE, "pub fn run");
    let targets = exact_targets(run);
    for expected in [
        "crate::ArgSpec::new",
        "crate::ArgSpec::kind",
        "crate::ArgSpec::required",
        "<crate::ArgSpec as crate::Validate>::validate",
        "crate::Validate::is_valid",
        "crate::Parser::new",
        "crate::Parser::arg",
        "crate::Parser::parse",
        "crate::build",
    ] {
        assert!(
            targets.contains(&expected.to_owned()),
            "{expected}: {targets:?}"
        );
    }
    // `?` exits through explicit return edges; the match has guarded arms.
    assert!(edges(run, FlowKind::Return).len() >= 3);
    assert!(has_op(run, "rs.try.from_residual"));
    let parse = unit(&module, CLAP_LIKE, "pub fn parse");
    assert!(has_op(parse, "rs.pattern.test"));
    assert!(!edges(parse, FlowKind::True).is_empty());
    let display = unit(&module, CLAP_LIKE, "fn fmt");
    assert!(has_op(display, "rs.macro.std"));
}

#[test]
fn shadowing_creates_fresh_bindings() {
    let source = "fn f(x: i32) -> i32 { let x = x + 1; let x = x * 2; { let x = 0; } x }";
    let module = lower(source);
    let f = unit(&module, source, "fn f");
    let mul = &ops(f, "rs.binop.mul")[0];
    let add = &ops(f, "rs.binop.add")[0];
    assert_eq!(add.args[0], f.params[0]);
    assert_eq!(mul.args[0], add.results[0]);
    assert_eq!(
        returned(f),
        mul.results,
        "inner block shadowing does not leak"
    );
}

#[test]
fn let_else_diverges_on_mismatch() {
    let source = r#"
fn first(v: Option<u32>) -> u32 {
    let Some(x) = v else { return 0; };
    x + 1
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn first");
    let test = &ops(f, "rs.pattern.test")[0];
    assert_eq!(test.args, [f.params[0]]);
    assert_eq!(edges(f, FlowKind::Return).len(), 2);
    let payload = &ops(f, "rs.pattern.payload")[0];
    assert_eq!(
        f.values[payload.results[0] as usize].types,
        Knowledge::Approx(TypeSet::closed(["u32"]))
    );
    // The false edge leads to the early return block.
    let false_edge = edges(f, FlowKind::False)[0];
    let block = &f.blocks[false_edge.to.unwrap() as usize];
    assert!(block.insts.iter().any(|i| i.opcode == "rs.return"));
}

#[test]
fn if_let_and_else_if_join_with_phis() {
    let source = r#"
fn pick(v: Option<i32>, flag: bool) -> i32 {
    let r = if let Some(x) = v { x } else if flag { 1 } else { 2 };
    r
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn pick");
    let ret = returned(f)[0];
    let phi = inst_of(f, ret).unwrap();
    assert_eq!(phi.opcode, "phi");
    assert_eq!(phi.phi_inputs.len(), 2);
    let incoming: BTreeSet<_> = f
        .cfg
        .iter()
        .filter(|e| {
            e.to.is_some_and(|to| f.blocks[to as usize].insts.contains(phi))
        })
        .map(|e| e.id)
        .collect();
    let keyed: BTreeSet<_> = phi.phi_inputs.iter().map(|p| p.cfg_edge).collect();
    assert_eq!(incoming, keyed, "phi inputs keyed by incoming CFG edges");
    // Branch guards are boolean predicates on exact-bool values.
    for edge in edges(f, FlowKind::True)
        .into_iter()
        .chain(edges(f, FlowKind::False))
    {
        assert!(edge.guard.is_some());
    }
}

#[test]
fn match_arms_bindings_and_guards() {
    let source = r#"
enum Token { Num(i64), Word(String), End }
fn score(t: Token, limit: i64) -> i64 {
    match t {
        Token::Num(n) if n > limit => limit,
        Token::Num(n) => n,
        Token::Word(w) if w.is_empty() => 0,
        Token::Word(_) => 1,
        Token::End => -1,
    }
}
fn lit(n: u8) -> &'static str { match n { 0 => "zero", 1 | 2 => "small", _ => "big" } }
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn score");
    // The last arm is exhaustive: four pattern tests, two guards.
    assert_eq!(ops(f, "rs.pattern.test").len(), 4);
    let branches = ops(f, "rs.branch").len();
    assert_eq!(branches, 6);
    let phi = inst_of(f, returned(f)[0]).unwrap();
    assert_eq!(phi.opcode, "phi");
    assert_eq!(phi.phi_inputs.len(), 5);
    let lit = unit(&module, source, "fn lit");
    let eq = &ops(lit, "rs.pattern.eq")[0];
    assert_eq!(
        lit.values[eq.results[0] as usize].types,
        Knowledge::Exact(TypeSet::closed(["bool"]))
    );
}

#[test]
fn labeled_loop_with_value_break() {
    let source = r#"
fn find(grid: &[Vec<i32>], target: i32) -> i32 {
    let found = 'outer: loop {
        for row in grid {
            for cell in row {
                let value = *cell;
                if value == target { break 'outer value; }
                if value < 0 { continue 'outer; }
            }
        }
        break 0;
    };
    found
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn find");
    let breaks = ops(f, "rs.break");
    assert_eq!(breaks.len(), 2);
    let phi = inst_of(f, returned(f)[0]).unwrap();
    assert_eq!(phi.opcode, "phi");
    let inputs: BTreeSet<_> = phi.phi_inputs.iter().map(|p| p.value).collect();
    let broken: BTreeSet<_> = breaks.iter().map(|b| b.args[0]).collect();
    assert_eq!(inputs, broken, "loop value comes from both breaks");
    assert_eq!(ops(f, "rs.continue").len(), 1);
}

#[test]
fn while_and_while_let_loops_have_back_edges() {
    let source = r#"
fn drain(mut stack: Vec<u32>) -> u32 {
    let mut total = 0;
    while let Some(top) = stack.pop() { total += top; }
    let mut n = 10;
    while n > 0 { n -= 1; }
    total + n
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn drain");
    let headers: BTreeSet<_> = insts(f)
        .into_iter()
        .filter(|i| i.opcode == "phi")
        .filter_map(|phi| {
            f.blocks
                .iter()
                .find(|b| b.insts.iter().any(|x| x.id == phi.id))
                .map(|b| b.id)
        })
        .collect();
    let back_edges = f
        .cfg
        .iter()
        .filter(|e| e.to.is_some_and(|to| headers.contains(&to) && e.from > to))
        .count();
    assert!(back_edges >= 2, "loop headers receive back edges");
    // `stack.pop()` may mutate the mutable binding: a fresh SSA value per iteration.
    let pop = ops(f, "rs.call.method")
        .into_iter()
        .find(|i| i.mutations.iter().any(|m| m.target == i.args[0]))
        .expect("receiver refresh");
    assert!(pop.results.len() >= 2);
}

#[test]
fn for_loops_over_ranges_and_collections() {
    let source = r#"
fn sums(v: Vec<i32>) -> i32 {
    let mut a = 0;
    for i in 0..10 { a += i; }
    for x in &v { a += *x; }
    a
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn sums");
    let next = ops(f, "rs.iter.next");
    assert_eq!(next.len(), 2);
    let range = &next[0];
    assert_eq!(
        range.effects.may & !EffectMask::WRITE,
        0,
        "range steps are local"
    );
    assert_eq!(range.mutations[0].target, range.args[0]);
    let dynamic = &next[1];
    assert!(dynamic.effects.may & EffectMask::RAISE != 0);
    assert!(unknown_calls(f)
        .iter()
        .any(|o| o.reason.contains("Iterator::next")));
    assert!(has_op(f, "rs.range.into_iter"));
    assert!(has_op(f, "rs.iter.into_iter"));
}

#[test]
fn iterator_chains_and_closures_are_structured() {
    let source = r#"
fn stats(v: &Vec<i32>) -> (Vec<i32>, i32, bool, Option<usize>) {
    let evens: Vec<i32> = v.iter().map(|x| x * 2).filter(|x| *x > 2).collect();
    let sum = v.iter().fold(0, |acc, x| acc + x);
    let ok = v.iter().any(|&x| x > 3) && v.iter().all(|x| *x < 100);
    let pos = v.iter().enumerate().zip(v.iter()).filter_map(|((i, a), b)| (a == b).then_some(i)).flat_map(|i| Some(i)).find(|i| *i > 0);
    (evens, sum, ok, pos)
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn stats");
    let chain: Vec<_> = insts(f)
        .into_iter()
        .filter(|i| i.opcode.starts_with("rs.iter."))
        .collect();
    let names: Vec<_> = chain.iter().map(|i| i.opcode.as_str()).collect();
    for expected in [
        "rs.iter.iter",
        "rs.iter.map",
        "rs.iter.filter",
        "rs.iter.collect",
        "rs.iter.fold",
        "rs.iter.any",
        "rs.iter.all",
        "rs.iter.enumerate",
        "rs.iter.zip",
        "rs.iter.filter_map",
        "rs.iter.flat_map",
        "rs.iter.find",
    ] {
        assert!(names.contains(&expected), "{expected}: {names:?}");
    }
    // Receiver chaining: map's receiver is iter's result, collect's is filter's.
    let map = chain.iter().find(|i| i.opcode == "rs.iter.map").unwrap();
    let iter = inst_of(f, map.args[0]).unwrap();
    assert_eq!(iter.opcode, "rs.iter.iter");
    let collect = chain
        .iter()
        .find(|i| i.opcode == "rs.iter.collect")
        .unwrap();
    assert_eq!(
        inst_of(f, collect.args[0]).unwrap().opcode,
        "rs.iter.filter"
    );
    // Closures are separate units bound to `rs.closure` values passed as arguments.
    let closures = ops(f, "rs.closure");
    assert_eq!(closures.len(), 8);
    assert!(map.args.contains(&closures[0].results[0]));
    let fold_closure = unit(&module, source, "|acc, x| acc + x");
    assert_eq!(fold_closure.params.len(), 2);
    assert!(has_op(fold_closure, "rs.binop.add"));
}

#[test]
fn try_operator_has_explicit_early_exit() {
    let source = r#"
fn read(path: &str) -> Result<usize, std::io::Error> {
    let text = std::fs::read_to_string(path)?;
    let n = text.trim().parse::<usize>().map_err(|e| std::io::Error::other(e))?;
    Ok(n)
}
fn opt(v: &[u8]) -> Option<u8> { let x = v.first()?; Some(*x + 1) }
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn read");
    let branches = ops(f, "rs.try.branch");
    assert_eq!(branches.len(), 2);
    for branch in &branches {
        assert_eq!(branch.results.len(), 3);
        assert_eq!(
            f.values[branch.results[0] as usize].types,
            Knowledge::Exact(TypeSet::closed(["bool"]))
        );
    }
    let residuals = ops(f, "rs.try.from_residual");
    assert_eq!(residuals.len(), 2);
    for residual in residuals {
        let block = f
            .blocks
            .iter()
            .find(|b| b.insts.iter().any(|i| i.id == residual.id))
            .unwrap();
        let exit = f.cfg.iter().find(|e| e.from == block.id).unwrap();
        assert_eq!(exit.kind, FlowKind::Return);
        assert_eq!(exit.to, None);
    }
    assert_eq!(edges(f, FlowKind::Return).len(), 3);
    let o = unit(&module, source, "fn opt");
    assert_eq!(edges(o, FlowKind::Return).len(), 2);
}

#[test]
fn borrows_alias_and_mutable_borrows_mutate() {
    let source = r#"
fn bump(x: &mut i32) { *x += 1; }
fn borrows() -> i32 {
    let mut a = 1;
    let r = &a;
    let copy = *r;
    bump(&mut a);
    let m = &mut a;
    *m = 10;
    a + copy
}
fn through_param(out: &mut Vec<i32>) { out.push(1); *out = Vec::new(); }
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn borrows");
    let shared = &ops(f, "rs.borrow")[0];
    assert!(aliased(
        f,
        shared.args[0],
        shared.results[0],
        AliasKind::Must
    ));
    let muts = ops(f, "rs.borrow_mut");
    assert_eq!(muts.len(), 2);
    // `bump(&mut a)` refreshes `a`; `*m = 10` is a local write to `a`.
    let call = &ops(f, "rs.call")[0];
    assert!(call.mutations.iter().any(|m| m.target == muts[0].args[0]));
    let store = &ops(f, "rs.deref.store")[0];
    assert_eq!(store.mutations.len(), 1);
    let written = store.results[0];
    let add = &ops(f, "rs.binop.add")[0];
    assert_eq!(
        add.args[0], written,
        "reads of `a` observe the write through `m`"
    );
    assert_eq!(exact_targets(f), ["crate::bump"]);
    // Writes through an unknown `&mut` parameter mutate memory.
    let p = unit(&module, source, "fn through_param");
    let store = &ops(p, "rs.deref.store")[0];
    assert_eq!(store.mutations[0].target, p.params[0]);
    assert!(store.effects.must & EffectMask::WRITE != 0);
}

#[test]
fn moves_of_non_copy_values() {
    let source = r#"
#[derive(Clone, Copy)]
struct Small(u8);
struct Big { data: Vec<u8> }
fn take(b: Big) -> usize { b.data.len() }
fn moves() -> usize {
    let s = Small(1);
    let t = s;
    let big = Big { data: vec![1, 2] };
    let other = big;
    take(other) + t.0 as usize + s.0 as usize
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn moves");
    let moves = ops(f, "rs.move");
    assert_eq!(moves.len(), 2, "big and other move; Copy values do not");
    for m in &moves {
        assert!(aliased(f, m.args[0], m.results[0], AliasKind::Must));
    }
    // Moved values are not dropped at scope exit.
    assert!(!has_op(f, "rs.drop"));
    assert_eq!(exact_targets(f), ["crate::take"]);
}

#[test]
fn field_projections_and_local_field_writes() {
    let source = r#"
struct P { x: i32, y: i32 }
fn fields() -> i32 {
    let mut p = P { x: 1, y: 2 };
    let a = p.x;
    p.y = a + 5;
    let t = (1, 2);
    p.y + t.1
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn fields");
    let reads = ops(f, "rs.field");
    assert_eq!(reads.len(), 3);
    for read in &reads {
        assert!(aliased(f, read.args[0], read.results[0], AliasKind::May));
        assert_eq!(
            read.effects,
            EffectMask::NONE,
            "owned locals are not memory"
        );
    }
    let store = &ops(f, "rs.field.store")[0];
    assert_eq!(store.mutations.len(), 1);
    let mutation = &store.mutations[0];
    assert_eq!(mutation.after, store.results[0]);
    assert_eq!(
        reads[1].args[0], store.results[0],
        "later reads see the write"
    );
    let expr = f.values[reads[0].results[0] as usize].expr.value().unwrap();
    assert_eq!(f.expressions[*expr as usize].op, "rs.field");
}

#[test]
fn interior_mutability_is_conservative() {
    let source = r#"
use std::cell::{Cell, RefCell};
use std::sync::{Mutex, RwLock, OnceLock, atomic::{AtomicUsize, Ordering}};
use std::rc::Rc;
struct State { hits: Cell<u32>, log: RefCell<Vec<String>>, total: AtomicUsize, guard: Mutex<u8>, table: RwLock<u8>, once: OnceLock<u8> }
impl State {
    fn touch(&self) -> u32 {
        self.hits.set(self.hits.get() + 1);
        self.log.borrow_mut().push(String::new());
        *self.log.borrow_mut() = Vec::new();
        self.total.fetch_add(1, Ordering::SeqCst);
        *self.guard.lock().unwrap() += 1;
        let _r = self.table.read().unwrap();
        self.once.get_or_init(|| 1);
        self.hits.get()
    }
}
fn shared() -> usize { let c = Rc::new(RefCell::new(0)); *c.borrow_mut() += 1; let n = *c.borrow(); n }
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn touch");
    let interior = ops(f, "rs.interior.call");
    assert_eq!(interior.len(), 9);
    for inst in &interior {
        assert_eq!(inst.effects.must, 0, "interior effects are only possible");
        assert!(inst.effects.may & EffectMask::READ != 0);
        let origin = f.unknowns.iter().find(|u| u.inst == Some(inst.id)).unwrap();
        assert_eq!(origin.kind, OriginKind::DynamicCall);
    }
    let writers = interior
        .iter()
        .filter(|i| i.effects.may & EffectMask::WRITE != 0)
        .count();
    assert_eq!(
        writers, 6,
        "set, borrow_mut x2, fetch_add, lock, get_or_init"
    );
    assert!(interior
        .iter()
        .filter(|i| i.effects.may & EffectMask::WRITE != 0)
        .all(|i| i.mutations.iter().any(|m| m.target == i.args[0])));
    assert!(f
        .unknowns
        .iter()
        .any(|u| u.reason == "AtomicUsize::fetch_add goes through interior mutability"));
    // Writes through the returned guard are memory writes with unknown provenance.
    assert!(has_op(f, "rs.deref.store"));
    let s = unit(&module, source, "fn shared");
    assert_eq!(ops(s, "rs.interior.call").len(), 2);
}

#[test]
fn unsafe_blocks_and_fns_are_opaque() {
    let source = r#"
unsafe fn raw(p: *const i32) -> i32 { *p }
fn caller(x: i32) -> i32 {
    let p = &x as *const i32;
    let v = unsafe { raw(p) };
    let w = unsafe { *p };
    v + w
}
"#;
    let module = lower(source);
    let raw = unit(&module, source, "unsafe fn raw");
    let entry = &raw.blocks[0].insts;
    assert!(entry.iter().any(|i| i.opcode == "rs.unsafe.barrier"));
    assert!(has_op(raw, "rs.deref.raw"));
    let caller = unit(&module, source, "fn caller");
    let barriers = ops(caller, "rs.unsafe.barrier");
    assert_eq!(barriers.len(), 2);
    for barrier in barriers {
        assert_eq!(barrier.effects.must, 0);
        assert!(barrier.effects.may & EffectMask::WRITE != 0);
    }
    assert!(origins(caller, OriginKind::DynamicCall)
        .iter()
        .any(|o| o.reason.contains("raw pointer")));
    assert_eq!(exact_targets(caller), ["crate::raw"]);
}

#[test]
fn macros_are_never_dropped() {
    let source = r#"
macro_rules! bump { ($x:ident) => { $x += 1 }; }
fn macros(name: &str) -> String {
    let mut n = 0;
    let v = vec![1, 2, 3];
    println!("{name} {}", v.len());
    bump!(n);
    let s = format!("{n}-{name}");
    assert_eq!(n, 1);
    let ok = matches!(v.first(), Some(1));
    other::thing!(s);
    s
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn macros");
    let std_macros = ops(f, "rs.macro.std");
    assert_eq!(
        std_macros.len(),
        5,
        "vec, println, format, assert_eq, matches"
    );
    let opaque = ops(f, "rs.macro.opaque");
    assert_eq!(opaque.len(), 2, "local and external custom macros");
    for inst in &opaque {
        let origin = f.unknowns.iter().find(|u| u.inst == Some(inst.id)).unwrap();
        assert_eq!(origin.kind, OriginKind::PartialParse);
        assert_eq!(inst.effects, EffectMask::OPAQUE);
    }
    // `bump!(n)` may rewrite the mutable binding `n`.
    let bump = &opaque[0];
    assert!(!bump.mutations.is_empty());
    let format = std_macros
        .iter()
        .find(|i| {
            f.unknowns
                .iter()
                .any(|u| u.inst == Some(i.id) && u.reason.contains("format"))
        })
        .unwrap();
    assert!(
        format.args.contains(&f.params[0]),
        "inline format args are operands"
    );
    assert!(format.allocation.is_some());
    assert!(
        format.args.contains(&bump.results[1]),
        "format sees the rewritten n"
    );
}

#[test]
fn panics_raise_and_unwrap_may_panic() {
    let source = r#"
fn check(v: Option<u8>, r: Result<u8, String>, k: u8) -> u8 {
    if k == 0 { panic!("zero"); }
    if k == 1 { unreachable!() }
    if k == 2 { todo!() }
    if k == 3 { unimplemented!("later") }
    v.unwrap() + r.expect("ok")
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn check");
    let panics = ops(f, "rs.panic");
    assert_eq!(panics.len(), 4);
    for p in &panics {
        assert_eq!(p.effects.must, EffectMask::RAISE | EffectMask::DIVERGE);
    }
    let panic_blocks: BTreeSet<_> = f
        .blocks
        .iter()
        .filter(|b| b.insts.iter().any(|i| i.opcode == "rs.panic"))
        .map(|b| b.id)
        .collect();
    let unwind = f
        .blocks
        .iter()
        .find(|b| b.insts.iter().any(|i| i.opcode == "rs.unwind"))
        .expect("unwind block");
    let raises: Vec<_> = edges(f, FlowKind::Raise)
        .into_iter()
        .filter(|e| panic_blocks.contains(&e.from))
        .collect();
    assert_eq!(raises.len(), 4);
    assert!(raises.iter().all(|e| e.to == Some(unwind.id)));
    let unwraps = ops(f, "rs.unwrap");
    assert_eq!(unwraps.len(), 2);
    for u in unwraps {
        assert_eq!(u.effects.may, EffectMask::RAISE);
        let block = f
            .blocks
            .iter()
            .find(|b| b.insts.last().is_some_and(|i| i.id == u.id))
            .expect("unwrap ends its block");
        assert!(f.cfg.iter().any(|e| e.from == block.id
            && e.kind == FlowKind::Exception
            && e.to == Some(unwind.id)));
        assert!(f
            .pdg
            .iter()
            .any(|e| e.from == u.id && e.kind == Dependence::Exception));
    }
}

#[test]
fn drop_impls_run_at_scope_exit_and_early_exit() {
    let source = r#"
struct Guard { id: u32 }
impl Drop for Guard { fn drop(&mut self) {} }
fn scoped(early: bool) -> u32 {
    let g = Guard { id: 1 };
    if early { return 0; }
    let h = Guard { id: 2 };
    let moved = h;
    std::mem::forget(moved);
    g.id
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn scoped");
    let drops = ops(f, "rs.drop");
    // `g` drops on the early return and on the normal exit; `h` moved away.
    assert_eq!(drops.len(), 2);
    for drop in &drops {
        let site = f.calls.iter().find(|c| c.inst == drop.id).unwrap();
        assert_eq!(
            site.targets,
            Knowledge::Exact(vec![CallTarget {
                symbol: "<crate::Guard as std::Drop>::drop".into(),
                function: Some(1),
                external_dep: None,
            }])
        );
        assert_eq!(drop.effects, EffectMask::OPAQUE);
    }
}

#[test]
fn async_await_is_a_suspension_barrier() {
    let source = r#"
async fn fetch(n: u32) -> u32 { n }
async fn run() -> u32 {
    let a = fetch(1).await;
    let later = async move { a + 1 };
    later.await
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "async fn run");
    let awaits = ops(f, "rs.await");
    assert_eq!(awaits.len(), 2);
    for a in &awaits {
        assert!(a.effects.must & EffectMask::SUSPEND != 0);
    }
    assert_eq!(edges(f, FlowKind::Yield).len(), 2);
    assert_eq!(edges(f, FlowKind::Resume).len(), 2);
    assert!(f.pdg.iter().any(|e| e.kind == Dependence::Control));
    let block = unit(&module, source, "async move");
    assert_eq!(block.params.len(), 1, "captures `a`");
    assert!(has_op(block, "rs.async.start"));
    assert!(has_op(f, "rs.async.block"));
}

#[test]
fn closures_capture_move_and_call_exactly() {
    let source = r#"
fn closures() -> usize {
    let base = 10;
    let mut count = 0;
    let add = |x: usize| x + base;
    let mut inc = || count += 1;
    inc();
    let names = vec![String::new()];
    let owned = move || names.len();
    add(1) + owned() + count
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn closures");
    let closures = ops(f, "rs.closure");
    assert_eq!(closures.len(), 3);
    let add = unit(&module, source, "|x: usize| x + base");
    assert_eq!(add.params.len(), 2, "parameter plus captured base");
    let targets = exact_targets(f);
    assert_eq!(targets.len(), 3, "{targets:?}");
    assert!(targets.iter().all(|t| t.contains("{closure#")));
    // Calling the FnMut closure refreshes the captured `count`.
    let inc_call = ops(f, "rs.call")
        .into_iter()
        .find(|i| {
            !i.mutations.is_empty()
                && i.mutations
                    .iter()
                    .any(|m| m.target != *i.args.last().unwrap())
        })
        .expect("capture refresh");
    assert!(inc_call.results.len() >= 2);
    // The move closure takes `names`: no drop of it in the parent.
    assert!(!ops(f, "rs.drop")
        .iter()
        .any(|d| d.args[0] == closures[2].args[0]));
}

#[test]
fn partial_parse_keeps_valid_siblings_clean() {
    let source = r#"
fn good(a: i32) -> i32 { a + 1 }
fn broken(x: i32) -> i32 { let y = foo(x,, 1); y.; y }
fn also_good() -> i32 { good(2) }
"#;
    let parsed = RustFrontend::new().parse("src/lib.rs", source);
    assert!(parsed.has_error());
    let module = lower(source);
    let good = unit(&module, source, "fn good");
    let also = unit(&module, source, "fn also_good");
    let broken = unit(&module, source, "fn broken");
    assert!(origins(good, OriginKind::PartialParse).is_empty());
    assert!(origins(also, OriginKind::PartialParse).is_empty());
    assert_eq!(exact_targets(also), ["crate::good"]);
    let partial = origins(broken, OriginKind::PartialParse);
    assert!(!partial.is_empty());
    assert!(partial.len() >= 2);
    for origin in partial {
        assert!(broken.span.contains(&origin.span));
        assert_eq!(origin.effects, EffectMask::OPAQUE);
    }
    // Recovery that swallows items still yields module-level partial-parse facts.
    let swallowed = "fn ok() {}\nfn bad(x: i32) -> i32 { let y = x + ; y * }\nfn after() {}\n";
    let module = lower(swallowed);
    assert!(!origins(&module.functions[0], OriginKind::PartialParse).is_empty());
    assert!(origins(unit(&module, swallowed, "fn ok"), OriginKind::PartialParse).is_empty());
}

#[test]
fn stable_ids_and_utf8_spans() {
    let source =
        "fn grüße(n: u8) -> &'static str { if n > 0 { \"día\" } else { \"night\" } }\nfn z() {}\n";
    let module = lower(source);
    assert_eq!(
        module.functions.iter().map(|f| f.id).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    for f in &module.functions {
        let ids: Vec<_> = insts(f).iter().map(|i| i.id).collect();
        let unique: BTreeSet<_> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len());
        assert_eq!(*unique.last().unwrap() as usize, ids.len() - 1, "dense ids");
        for (index, value) in f.values.iter().enumerate() {
            assert_eq!(value.id as usize, index);
        }
        for i in insts(f) {
            assert!(i.span.start <= i.span.end && i.span.end as usize <= source.len());
            assert!(source.is_char_boundary(i.span.start as usize));
            assert!(source.is_char_boundary(i.span.end as usize));
        }
    }
    let f = unit(&module, source, "fn grüße");
    let lit = ops(f, "rs.literal")
        .into_iter()
        .find(|i| source[i.span.start as usize..i.span.end as usize].contains("día"))
        .unwrap();
    assert_eq!(
        &source[lit.span.start as usize..lit.span.end as usize],
        "\"día\""
    );
}

#[test]
fn dfg_and_pdg_cover_every_dependence_kind() {
    let module = lower(CLAP_LIKE);
    let mut kinds = BTreeSet::new();
    for f in &module.functions {
        let operands: usize = insts(f)
            .iter()
            .map(|i| i.args.len() + i.phi_inputs.len())
            .sum();
        assert_eq!(f.dfg.len(), operands, "one DFG edge per operand");
        kinds.extend(f.pdg.iter().map(|e| e.kind));
    }
    assert_eq!(
        kinds,
        BTreeSet::from([
            Dependence::Data,
            Dependence::Control,
            Dependence::Memory,
            Dependence::Effect,
            Dependence::Exception,
        ])
    );
}

#[test]
fn statics_consts_and_module_items() {
    let source = r#"
static mut COUNTER: u32 = 0;
const LIMIT: usize = 4;
static NAMES: [&str; 2] = ["a", "b"];
struct Unit;
fn tick() -> u32 { unsafe { COUNTER += 1; COUNTER } }
fn limit() -> usize { LIMIT * 2 }
"#;
    let module = lower(source);
    let root = &module.functions[0];
    assert_eq!(ops(root, "rs.static.init").len(), 2);
    assert_eq!(ops(root, "rs.const.init").len(), 1);
    assert!(has_op(root, "rs.item.struct"));
    let tick = unit(&module, source, "fn tick");
    assert_eq!(ops(tick, "rs.static.load").len(), 2);
    let store = &ops(tick, "rs.static.store")[0];
    assert!(store.effects.must & EffectMask::WRITE != 0);
    let limit = unit(&module, source, "fn limit");
    let load = &ops(limit, "rs.const.load")[0];
    assert_eq!(load.effects, EffectMask::NONE);
}

#[test]
fn compound_assignment_evaluates_place_once() {
    let source = r#"
use std::cell::RefCell;
fn once(c: &RefCell<Vec<i32>>, i: usize) { c.borrow_mut()[i] += 1; *c.borrow_mut() = vec![]; }
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn once");
    assert_eq!(ops(f, "rs.interior.call").len(), 2);
    assert_eq!(ops(f, "rs.index").len(), 1);
    assert_eq!(ops(f, "rs.index.store").len(), 1);
}

#[test]
fn nested_functions_and_trait_static_calls() {
    let source = r#"
trait Named { fn name() -> &'static str; }
struct A;
impl Named for A { fn name() -> &'static str { "a" } }
fn outer() -> usize {
    fn inner(x: usize) -> usize { x + 1 }
    inner(A::name().len()) + <A as Named>::name().len()
}
"#;
    let module = lower(source);
    let f = unit(&module, source, "fn outer");
    let targets = exact_targets(f);
    assert!(
        targets.contains(&"crate::outer::inner".to_owned()),
        "{targets:?}"
    );
    assert!(
        targets.contains(&"<crate::A as crate::Named>::name".to_owned()),
        "{targets:?}"
    );
}

#[test]
fn unknown_origins_are_unique_registered_and_well_formed() {
    let module = lower(CLAP_LIKE);
    let mut seen = BTreeSet::new();
    for f in &module.functions {
        for origin in &f.unknowns {
            assert!(seen.insert(origin.id.clone()), "duplicate origin id");
            assert!(origin.effects.is_valid());
            if let Some(inst) = origin.inst {
                let inst = insts(f).into_iter().find(|i| i.id == inst).unwrap();
                assert!(inst.span.contains(&origin.span));
            }
        }
        for site in &f.calls {
            if let Some(origin) = site.targets.origin() {
                assert_eq!(origin.inst, Some(site.inst));
            }
        }
    }
}

#[test]
fn associated_types_and_cyclic_aliases_terminate() {
    let source = r#"
pub struct IntoIter<T> { items: Vec<T> }
impl<T> Iterator for IntoIter<T> {
    type Item = T;
    fn next(&mut self) -> Option<T> { self.items.pop() }
}
impl<T> IntoIterator for Wrapper<T> {
    type Item = T;
    type IntoIter = IntoIter<T>;
    fn into_iter(self) -> IntoIter<T> { IntoIter { items: self.0 } }
}
pub struct Wrapper<T>(Vec<T>);
type Loop = Loop;
fn spin(x: Loop) -> Loop { x }
fn walk(w: Wrapper<u8>) -> Option<u8> { let mut it = w.into_iter(); it.next() }
"#;
    let module = lower(source);
    let walk = unit(&module, source, "fn walk");
    assert_eq!(
        exact_targets(walk),
        [
            "<crate::Wrapper as std::IntoIterator>::into_iter",
            "<crate::IntoIter as std::Iterator>::next"
        ]
    );
}

#[test]
fn primitive_named_macros_keep_original_spans_and_opaque_effects() {
    let source = r##"fn snapshots() {
    let msg = str![[r#"héllo"#]];
    let count = u32!(42);
    let flag = bool![true, false];
}"##;
    let mut frontend = RustFrontend::new();
    let mut parsed = frontend.parse("src/lib.rs", source);
    assert!(!parsed.has_error());
    assert_eq!(parsed.source(), source);
    let module = lower(source);
    let f = unit(&module, source, "fn snapshots");
    let macros = ops(f, "rs.macro.opaque");
    assert_eq!(macros.len(), 3);
    for (inst, name) in macros.iter().zip(["str", "u32", "bool"]) {
        assert_eq!(inst.effects, EffectMask::OPAQUE);
        assert!(source[inst.span.start as usize..inst.span.end as usize]
            .starts_with(&format!("{name}!")));
        assert!(origins(f, OriginKind::PartialParse)
            .iter()
            .any(|o| o.inst == Some(inst.id) && o.reason.contains(&format!("{name}!"))));
    }
    assert!(!has_op(f, "rs.syntax.unknown"));
    let broken = format!("{source}\nfn broken() {{ let missing = ; }}");
    frontend.reparse(&mut parsed, &broken);
    assert!(parsed.has_error());
    assert_eq!(parsed.lower(), lower(&broken));
    frontend.reparse(&mut parsed, source);
    assert!(!parsed.has_error());
    assert_eq!(parsed.lower(), module);
}
