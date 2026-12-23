use sci_frontend_go::{lower_go, GoFrontend, InputEdit, ParsedGo, Point};
use sci_ir::*;

fn lower(path: &str, source: &str) -> ModuleIr {
    let module = lower_go(path, source);
    if let Err(errors) = module.validate() {
        panic!("validation failed for {path}: {errors:#?}");
    }
    let canonical = module.to_canonical_json().unwrap();
    assert_eq!(
        canonical,
        lower_go(path, source).to_canonical_json().unwrap(),
        "canonical JSON must be deterministic"
    );
    assert_eq!(module.schema_version, SCHEMA_VERSION_V2);
    assert_eq!(module.language, Language::Go);
    assert_eq!(module.files[0].id, 0);
    assert_eq!(module.files[0].path, path);
    assert_eq!(
        module.files[0].digest,
        blake3::hash(source.as_bytes()).to_hex().as_str()
    );
    module
}

fn insts(module: &ModuleIr) -> impl Iterator<Item = &Instruction> {
    module
        .functions
        .iter()
        .flat_map(|function| function.blocks.iter().flat_map(|block| &block.insts))
}

fn function_at<'a>(module: &'a ModuleIr, source: &str, needle: &str) -> &'a FunctionIr {
    let pos = source.find(needle).expect("needle in source") as u64;
    let probe = Span {
        file: 0,
        start: pos,
        end: pos,
    };
    module
        .functions
        .iter()
        .filter(|function| {
            function.span.start > 0 && function.span.start <= pos && probe.end <= function.span.end
        })
        .min_by_key(|function| function.span.end - function.span.start)
        .expect("function containing needle")
}

fn targets_of(function: &FunctionIr) -> Vec<Knowledge<Vec<CallTarget>>> {
    function
        .calls
        .iter()
        .map(|call| call.targets.clone())
        .collect()
}

fn exact_targets(function: &FunctionIr) -> Vec<&CallTarget> {
    function
        .calls
        .iter()
        .filter_map(|call| match &call.targets {
            Knowledge::Exact(targets) => Some(targets.iter()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn unknown_origins(function: &FunctionIr) -> Vec<&UnknownOrigin> {
    function
        .calls
        .iter()
        .filter_map(|call| call.targets.origin())
        .collect()
}

#[test]
fn package_imports_and_external_dependencies() {
    let source = r#"package server

import "fmt"
import f "math"
import _ "net/http/pprof"
import . "strings"

func run(x float64) string {
    fmt.Println(f.Abs(x))
    return ToUpper("ok")
}
"#;
    let module = lower("server.go", source);
    let root = &module.functions[0];
    let keys: Vec<_> = root
        .external_deps
        .iter()
        .map(|dep| dep.key.as_str())
        .collect();
    for expected in ["fmt", "math", "net/http/pprof", "strings"] {
        assert!(keys.contains(&expected), "missing dep {expected}: {keys:?}");
    }
    for function in &module.functions {
        assert_eq!(
            function
                .external_deps
                .iter()
                .map(|d| d.key.as_str())
                .collect::<Vec<_>>(),
            keys
        );
    }
    let imports: Vec<_> = root
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .filter(|inst| inst.opcode == "go.import")
        .collect();
    assert_eq!(imports.len(), 4);
    let run = function_at(&module, source, "func run");
    let external: Vec<_> = run
        .calls
        .iter()
        .filter_map(|call| call.targets.origin())
        .collect();
    assert!(!external.is_empty());
    assert!(external
        .iter()
        .all(|origin| origin.kind == OriginKind::ExternalModule));
    assert!(external.iter().any(|origin| origin
        .dependencies
        .iter()
        .any(|id| run.external_deps[*id as usize].key == "fmt")));
    assert!(external.iter().any(|origin| origin
        .dependencies
        .iter()
        .any(|id| run.external_deps[*id as usize].key == "strings")));
}

#[test]
fn versioned_import_uses_package_base_alias() {
    let source = r#"package api

import "github.com/go-chi/chi/v5"

func routes() {
    r := chi.NewRouter()
    _ = r
}
"#;
    let module = lower("api.go", source);
    let routes = function_at(&module, source, "func routes");
    let origin = unknown_origins(routes)
        .into_iter()
        .find(|origin| origin.kind == OriginKind::ExternalModule)
        .expect("chi external call");
    assert!(origin
        .dependencies
        .iter()
        .any(|id| routes.external_deps[*id as usize].key == "github.com/go-chi/chi/v5"));
}

#[test]
fn simple_function_lowering_and_schema_v2() {
    let source = "package math\n\nfunc add(a, b int) int {\n    return a + b\n}\n";
    let module = lower("sum.go", source);
    let add = function_at(&module, source, "func add");
    assert_eq!(add.params.len(), 2);
    for &param in &add.params {
        let value = &add.values[param as usize];
        assert_eq!(value.declared_types, Some(TypeSet::closed(["int"])));
    }
    assert!(add
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| { inst.opcode == "go.return" && inst.args.len() == 1 }));
    assert!(insts(&module).any(|inst| inst.opcode == "go.binary.+"));
}

#[test]
fn receiver_value_copy_vs_pointer_aliasing_and_mutation() {
    let source = r#"package p

type Counter struct { N int }

func (c Counter) Value() int { return c.N }

func (c *Counter) Bump() { c.N = c.N + 1 }

func use() int {
    c := Counter{N: 1}
    c.Bump()
    return c.Value()
}
"#;
    let module = lower("p.go", source);
    let value_fn = function_at(&module, source, "func (c Counter) Value");
    let pointer_fn = function_at(&module, source, "func (c *Counter) Bump");
    assert!(value_fn
        .aliases
        .iter()
        .any(|alias| alias.fact == Knowledge::Exact(AliasKind::Disjoint)));
    assert!(pointer_fn
        .aliases
        .iter()
        .any(|alias| alias.fact == Knowledge::Exact(AliasKind::Must)));
    let set = pointer_fn
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.opcode.starts_with("go.set_field"))
        .expect("field write");
    assert_eq!(set.mutations.len(), 1);
    let pointer_local = pointer_fn.values[pointer_fn.params[0] as usize].id;
    assert!(pointer_fn
        .aliases
        .iter()
        .any(
            |alias| alias.left.min(alias.right) == pointer_local.min(set.mutations[0].target)
                && alias.left.max(alias.right) == pointer_local.max(set.mutations[0].target)
                && alias.fact == Knowledge::Exact(AliasKind::Must)
        ));
    let use_fn = function_at(&module, source, "func use");
    let call_targets: Vec<_> = exact_targets(use_fn)
        .into_iter()
        .map(|target| target.symbol.clone())
        .collect();
    assert!(call_targets.iter().any(|sym| sym == "p.(*Counter).Bump"));
    assert!(call_targets.iter().any(|sym| sym == "p.(Counter).Value"));
    assert!(use_fn
        .aliases
        .iter()
        .any(|alias| alias.fact == Knowledge::Exact(AliasKind::Disjoint)));
    assert!(use_fn
        .aliases
        .iter()
        .any(|alias| alias.fact == Knowledge::Exact(AliasKind::Must)));
    let bump_call = use_fn
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.opcode == "go.call" && !inst.mutations.is_empty())
        .expect("pointer method call mutation");
    assert!(bump_call.mutations.iter().any(|m| m.target != m.before));
}

#[test]
fn embedded_fields_and_promoted_methods() {
    let source = r#"package p

type Base struct { N int }

func (b Base) Hello() int { return b.N }

type Child struct {
    *Base
    Name string
}

func use(c Child) int {
    c.N = 3
    return c.Hello() + c.N
}
"#;
    let module = lower("embedded.go", source);
    let use_fn = function_at(&module, source, "func use");
    let hello_call = exact_targets(use_fn)
        .into_iter()
        .find(|target| target.symbol.contains("Hello"))
        .expect("promoted method target");
    assert_eq!(
        hello_call.function,
        Some(function_at(&module, source, "func (b Base) Hello").id)
    );
    assert!(use_fn
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode.starts_with("go.set_field")));
}

#[test]
fn type_aliases_and_defined_type_methods() {
    let source = r#"package p

type MyInt int

func (m MyInt) Double() MyInt { return m + m }

type Alias = MyInt

func use(x Alias) MyInt {
    return x.Double()
}
"#;
    let module = lower("alias.go", source);
    let use_fn = function_at(&module, source, "func use");
    let target = exact_targets(use_fn)
        .into_iter()
        .find(|target| target.symbol.ends_with(".Double"))
        .expect("alias method lookup");
    assert_eq!(
        target.function,
        Some(function_at(&module, source, "func (m MyInt) Double").id)
    );
}

#[test]
fn closed_local_interface_resolves_exact_for_known_concrete_origin() {
    let source = r#"package p

type Speaker interface { Speak() string }
type Dog struct { Name string }

func (d Dog) Speak() string { return d.Name }

func make_and_speak() string {
    var s Speaker = Dog{Name: "rex"}
    return s.Speak()
}
"#;
    let module = lower("closed.go", source);
    let caller = function_at(&module, source, "func make_and_speak");
    let target = exact_targets(caller)
        .into_iter()
        .find(|target| target.symbol.contains("Speak"))
        .expect("closed interface exact target");
    assert_eq!(
        target.function,
        Some(function_at(&module, source, "func (d Dog) Speak").id)
    );
    assert!(unknown_origins(caller).is_empty());
}

#[test]
fn open_interface_dispatch_is_unknown_dynamic_call_with_conservative_effects() {
    let source = r#"package p

type Logger interface { Log(string) }
type Console struct {}
type File struct {}

func (c Console) Log(s string) {}
func (f File) Log(s string) {}

func dispatch(l Logger) { l.Log("x") }

func external(r io.Reader) {
    _ = r.Read(nil)
}
"#;
    let module = lower("open.go", source);
    let dispatch = function_at(&module, source, "func dispatch");
    let origins = unknown_origins(dispatch);
    let origin = origins
        .iter()
        .find(|origin| origin.kind == OriginKind::DynamicCall)
        .expect("open interface dynamic call");
    assert_eq!(origin.effects.may, EffectMask::ALL);
    assert_eq!(origin.effects.must, 0);
    assert!(dispatch
        .calls
        .iter()
        .any(|call| matches!(&call.targets, Knowledge::Unknown(found) if found.id == origin.id)));
    let external = function_at(&module, source, "func external");
    let ext_origins = unknown_origins(external);
    assert!(ext_origins
        .iter()
        .any(|origin| origin.kind == OriginKind::DynamicCall
            && origin.effects.may == EffectMask::ALL));
}

#[test]
fn init_functions_are_lowered_and_not_call_targets() {
    let source = r#"package p

func init() { setup() }
func init() { setup() }

func setup() {}

func f() { setup() }
"#;
    let module = lower("init.go", source);
    let inits: Vec<_> = module
        .functions
        .iter()
        .filter(|function| {
            let text = &source[function.span.start as usize..function.span.end as usize];
            text.starts_with("func init(")
        })
        .collect();
    assert_eq!(inits.len(), 2);
    for init in &inits {
        assert!(exact_targets(init)
            .iter()
            .any(|target| target.symbol == "p.setup"));
    }
    let setup_id = function_at(&module, source, "func setup").id;
    let f = function_at(&module, source, "func f");
    assert!(exact_targets(f)
        .iter()
        .any(|target| target.function == Some(setup_id)));
    assert!(exact_targets(f)
        .iter()
        .all(|target| target.function != Some(inits[0].id) || target.symbol != "p.init"));
}

#[test]
fn closures_track_captured_variables_conservatively() {
    let source = r#"package p

func counter() int {
    count := 0
    inc := func() { count++ }
    inc()
    return count
}
"#;
    let module = lower("closure.go", source);
    let outer = function_at(&module, source, "func counter");
    let closure = function_at(&module, source, "func()");
    assert_ne!(outer.id, closure.id);
    assert!(outer
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.closure" && inst.allocation.is_some()));
    assert!(outer
        .aliases
        .iter()
        .any(|alias| alias.fact == Knowledge::Exact(AliasKind::May)));
    assert!(closure
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.capture" && inst.effects.may & EffectMask::READ != 0));
    assert!(
        closure
            .blocks
            .iter()
            .flat_map(|b| &b.insts)
            .any(|inst| inst.opcode == "go.capture.store"
                && inst.effects.may & EffectMask::WRITE != 0)
    );
    assert!(exact_targets(outer)
        .iter()
        .any(|target| target.function == Some(closure.id)));
}

#[test]
fn nested_closures_capture_from_grandparent() {
    let source = r#"package p

func outer() func() func() int {
    total := 1
    return func() func() int {
        return func() int {
            total += 2
            return total
        }
    }
}
"#;
    let module = lower("nested.go", source);
    assert!(module.functions.len() >= 4);
    let deepest = function_at(&module, source, "total += 2");
    assert!(deepest
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.capture.store"));
}

#[test]
fn simultaneous_swap_and_multi_return_projection() {
    let source = r#"package p

func pair() (int, error) { return 1, nil }

func swap(a, b int) (int, int) {
    a, b = b, a
    return a, b
}

func collect() (int, error) {
    v, err := pair()
    return v, err
}
"#;
    let module = lower("assign.go", source);
    let swap = function_at(&module, source, "func swap");
    let binds: Vec<_> = swap
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter(|inst| inst.opcode == "go.bind")
        .collect();
    assert_eq!(binds.len(), 2);
    assert_ne!(binds[0].args[0], binds[1].args[0]);
    assert_eq!(binds[0].args[0], swap.params[1]);
    assert_eq!(binds[1].args[0], swap.params[0]);
    let collect = function_at(&module, source, "func collect");
    let call = collect
        .calls
        .iter()
        .find(|call| matches!(&call.targets, Knowledge::Exact(t) if t[0].symbol == "p.pair"))
        .expect("pair call");
    let call_inst = collect
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.id == call.inst)
        .unwrap();
    let projections: Vec<_> = collect
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter(|inst| inst.opcode.starts_with("go.tuple.get"))
        .collect();
    assert_eq!(projections.len(), 2);
    assert!(projections
        .iter()
        .all(|inst| inst.args.contains(&call_inst.results[0])));
}

#[test]
fn named_results_are_exposed_by_naked_return() {
    let source = r#"package p

func compute() (x int, err error) {
    x = 42
    return
}
"#;
    let module = lower("named.go", source);
    let compute = function_at(&module, source, "func compute");
    let ret = compute
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.opcode == "go.return")
        .expect("return");
    assert_eq!(ret.args.len(), 2);
    let ret_inst = compute
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.id == ret.id)
        .unwrap();
    let x_value = ret_inst.args[0];
    let bind = compute
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.opcode == "go.bind" && inst.results.contains(&x_value))
        .expect("x assignment bound before naked return");
    let literal = compute
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.results.contains(&bind.args[0]))
        .unwrap();
    assert_eq!(literal.opcode, "go.literal");
}

#[test]
fn error_return_idiom_has_branch_and_two_returns() {
    let source = r#"package p

func load() (int, error) { return 1, nil }

func handle() (int, error) {
    v, err := load()
    if err != nil {
        return 0, err
    }
    return v, nil
}
"#;
    let module = lower("err.go", source);
    let handle = function_at(&module, source, "func handle");
    assert!(handle
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::True && edge.guard.is_some()));
    assert!(handle
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::False && edge.guard.is_some()));
    let returns: Vec<_> = handle
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter(|inst| inst.opcode == "go.return")
        .collect();
    assert_eq!(returns.len(), 2);
    assert!(returns.iter().all(|inst| inst.args.len() == 2));
    assert!(insts(&module).any(|inst| inst.opcode.starts_with("go.binary.!=")));
}

#[test]
fn defer_runs_in_lifo_order_on_normal_return() {
    let source = r#"package p

func a() {}
func b() {}

func work() int {
    defer a()
    defer b()
    return 7
}
"#;
    let module = lower("defer.go", source);
    let work = function_at(&module, source, "func work");
    assert!(work
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode.starts_with("go.defer.push 0")));
    assert!(work
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode.starts_with("go.defer.push 1")));
    assert!(work.cfg.iter().any(|edge| edge.kind == FlowKind::Finally));
    let deferred_symbols: Vec<_> = work
        .calls
        .iter()
        .filter_map(|call| match &call.targets {
            Knowledge::Exact(targets) => targets.first().map(|target| target.symbol.clone()),
            _ => None,
        })
        .filter(|symbol| symbol == "p.a" || symbol == "p.b")
        .collect();
    assert_eq!(deferred_symbols.first().map(String::as_str), Some("p.b"));
    assert_eq!(deferred_symbols.last().map(String::as_str), Some("p.a"));
    assert!(work
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode.starts_with("go.defer.call")));
}

#[test]
fn defer_runs_on_panic_exit_path() {
    let source = r#"package p

func cleanup() {}

func crash() {
    defer cleanup()
    panic("boom")
}
"#;
    let module = lower("panic.go", source);
    let crash = function_at(&module, source, "func crash");
    let panic_inst = crash
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.opcode == "go.panic")
        .expect("panic instruction");
    assert!(panic_inst.effects.must & EffectMask::RAISE != 0);
    let panic_block = crash
        .blocks
        .iter()
        .find(|block| block.insts.iter().any(|inst| inst.id == panic_inst.id))
        .unwrap();
    assert!(crash
        .cfg
        .iter()
        .any(|edge| edge.from == panic_block.id && edge.kind == FlowKind::Exception));
    assert!(crash.cfg.iter().any(|edge| edge.kind == FlowKind::Raise));
    assert!(crash.cfg.iter().any(|edge| edge.kind == FlowKind::Finally));
    assert!(exact_targets(crash)
        .iter()
        .any(|target| target.symbol == "p.cleanup"));
    assert!(
        unknown_origins(crash)
            .iter()
            .all(|origin| origin.kind != OriginKind::DynamicCall
                || !origin.reason.contains("cleanup"))
    );
}

#[test]
fn defer_inside_loop_marks_dynamic_stack_conservatively() {
    let source = r#"package p

func cleanup() {}

func loop() {
    for i := 0; i < 3; i++ {
        defer cleanup()
    }
}
"#;
    let module = lower("deferloop.go", source);
    let loop_fn = function_at(&module, source, "func loop");
    let drain = loop_fn
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.opcode == "go.defer.drain")
        .expect("dynamic defer drain");
    assert!(drain.effects.may & EffectMask::NONDETERMINISTIC != 0);
    assert!(loop_fn
        .unknowns
        .iter()
        .any(|origin| origin.kind == OriginKind::DynamicCall
            && origin.reason.contains("defer inside a loop")));
    assert!(loop_fn
        .cfg
        .iter()
        .any(|edge| edge.to.is_some_and(|to| to < edge.from)));
}

#[test]
fn panic_and_recover_are_modeled_with_flow_edges() {
    let source = r#"package p

func guard() {
    defer func() {
        if r := recover(); r != nil {
            _ = r
        }
    }()
    panic("bad")
}
"#;
    let module = lower("recover.go", source);
    let guard = function_at(&module, source, "func guard");
    let closure = function_at(&module, source, "func()");
    assert!(closure
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode.contains("recover")));
    assert!(guard
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.panic"));
    assert!(guard
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::Exception));
    assert!(guard.cfg.iter().any(|edge| edge.kind == FlowKind::Raise));
    assert!(guard.cfg.iter().any(|edge| edge.kind == FlowKind::Finally));
    assert!(guard
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode.starts_with("go.defer.call")));
}

#[test]
fn range_slice_is_ordered_while_range_map_has_nondeterministic_barrier() {
    let source = r#"package p

func walk(xs []int, m map[string]int, s string, n int, ch chan int) {
    for _, v := range xs { _ = v }
    for k := range m { _ = k }
    for i := range s { _ = i }
    for j := range n { _ = j }
    for v := range ch { _ = v }
}
"#;
    let module = lower("range.go", source);
    let walk = function_at(&module, source, "func walk");
    let slice = walk
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.opcode == "go.range.slice")
        .expect("slice range");
    assert_eq!(slice.effects.may & EffectMask::NONDETERMINISTIC, 0);
    let map_inst = walk
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.opcode == "go.range.map")
        .expect("map range");
    assert!(map_inst.effects.may & EffectMask::NONDETERMINISTIC != 0);
    assert!(map_inst.effects.may & EffectMask::WRITE != 0);
    assert!(insts(&module).any(|inst| inst.opcode == "go.range.string"));
    assert!(insts(&module).any(|inst| inst.opcode == "go.range.int"));
    let channel = walk
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.opcode == "go.range.channel")
        .expect("channel range");
    assert!(channel.effects.may & EffectMask::SUSPEND != 0);
    assert!(channel.effects.may & EffectMask::NONDETERMINISTIC != 0);
    assert!(
        walk.blocks
            .iter()
            .flat_map(|b| &b.insts)
            .filter(|inst| inst.opcode == "phi" && inst.phi_inputs.len() >= 2)
            .count()
            >= 4
    );
}

#[test]
fn select_has_nondeterministic_barrier_and_lowered_default_body() {
    let source = r#"package p

func choose(ch chan int, out chan int) int {
    x := 0
    select {
    case out <- 1:
        x = 1
    case v := <-ch:
        x = v
    default:
        x = 2
    }
    return x
}
"#;
    let module = lower("select.go", source);
    let choose = function_at(&module, source, "func choose");
    let select_inst = choose
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.opcode == "go.select")
        .expect("go.select");
    assert!(select_inst.effects.may & EffectMask::NONDETERMINISTIC != 0);
    assert!(select_inst.effects.may & EffectMask::SUSPEND != 0);
    assert!(select_inst.effects.may & EffectMask::READ != 0);
    assert!(select_inst.effects.may & EffectMask::WRITE != 0);
    let select_block = choose
        .blocks
        .iter()
        .find(|block| block.insts.iter().any(|inst| inst.id == select_inst.id))
        .unwrap();
    let outgoing: Vec<_> = choose
        .cfg
        .iter()
        .filter(|edge| edge.from == select_block.id && edge.to.is_some())
        .collect();
    assert_eq!(outgoing.len(), 3, "send, receive and default cases");
    assert!(
        choose
            .blocks
            .iter()
            .flat_map(|b| &b.insts)
            .filter(|inst| inst.opcode == "go.bind")
            .count()
            >= 4
    );
    assert!(choose
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode.starts_with("go.send")));
    assert!(choose
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.receive"));
}

#[test]
fn goroutines_channels_and_sync_calls_emit_conservative_barriers() {
    let source = r#"package p

import (
    "sync"
    "sync/atomic"
)

func worker(n int) {}

func concurrent(ch chan int) int {
    go worker(1)
    ch <- 2
    v := <-ch
    close(ch)
    var mu sync.Mutex
    mu.Lock()
    mu.Unlock()
    var wg sync.WaitGroup
    wg.Add(1)
    wg.Done()
    counter := 0
    atomic.AddInt64(&counter, 1)
    _ = v
    return v
}
"#;
    let module = lower("conc.go", source);
    let fn_ = function_at(&module, source, "func concurrent");
    let spawn = fn_
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.opcode == "go.spawn")
        .expect("go.spawn");
    assert!(spawn.effects.may & EffectMask::NONDETERMINISTIC != 0);
    assert!(spawn.effects.may & EffectMask::READ != 0);
    assert!(spawn.effects.may & EffectMask::WRITE != 0);
    assert!(exact_targets(fn_)
        .iter()
        .any(|target| target.symbol == "p.worker"));
    for opcode in ["go.send", "go.receive", "go.builtin.close"] {
        let inst = fn_
            .blocks
            .iter()
            .flat_map(|b| &b.insts)
            .find(|inst| inst.opcode == opcode)
            .unwrap_or_else(|| panic!("missing {opcode}"));
        assert!(inst.effects.may & EffectMask::SUSPEND != 0, "{opcode}");
        assert!(
            inst.effects.may & EffectMask::NONDETERMINISTIC != 0,
            "{opcode}"
        );
        assert!(inst.effects.may & EffectMask::READ != 0, "{opcode}");
        assert!(inst.effects.may & EffectMask::WRITE != 0, "{opcode}");
    }
    let mutex_call = fn_
        .calls
        .iter()
        .filter_map(|call| {
            let inst = fn_
                .blocks
                .iter()
                .flat_map(|b| &b.insts)
                .find(|inst| inst.id == call.inst)?;
            if inst.effects.may == EffectMask::ALL {
                Some(inst)
            } else {
                None
            }
        })
        .next()
        .expect("conservative sync/atomic call");
    assert!(mutex_call.effects.may & EffectMask::SUSPEND != 0);
}

#[test]
fn expression_tagless_switch_fallthrough_and_default() {
    let source = r#"package p

func classify(x int) int {
    switch x {
    case 1, 2:
        x = 10
        fallthrough
    case 3:
        x = 20
    default:
        x = 30
    }
    switch {
    case x > 100:
        x = 40
    case x > 10:
        x = 50
    default:
        x = 60
    }
    return x
}
"#;
    let module = lower("switch.go", source);
    let classify = function_at(&module, source, "func classify");
    assert!(classify
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.fallthrough"));
    assert!(classify
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.binary.=="));
    assert!(classify
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.binary.>"));
    let bind_count = classify
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter(|inst| inst.opcode == "go.bind")
        .count();
    assert!(bind_count >= 6);
}

#[test]
fn type_switch_and_type_assertion_lowering() {
    let source = r#"package p

func kind(x any) int {
    switch v := x.(type) {
    case int:
        return v
    case string, []byte:
        _ = v
        return 1
    default:
        return 0
    }
}

func check(x any) (string, bool) {
    s, ok := x.(string)
    return s, ok
}
"#;
    let module = lower("typeswitch.go", source);
    let kind = function_at(&module, source, "func kind");
    assert!(kind
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode.starts_with("go.type.case")));
    assert!(kind
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.type.case.bind"));
    let check = function_at(&module, source, "func check");
    assert!(check
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode.starts_with("go.type.assert")));
    assert!(check
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.type.assert.ok"));
}

#[test]
fn labeled_break_continue_and_forward_goto() {
    let source = r#"package p

func search(n int) int {
    found := -1
outer:
    for i := 0; i < n; i++ {
    inner:
        for j := 0; j < n; j++ {
            if i*j == 6 {
                found = i
                break outer
            }
            if j == 1 {
                continue inner
            }
        }
        continue outer
    }
    if found < 0 {
        goto done
    }
    found++
done:
    return found
}

func spin() {
    i := 0
again:
    i++
    if i < 3 {
        goto again
    }
    _ = i
}
"#;
    let module = lower("labels.go", source);
    let search = function_at(&module, source, "func search");
    assert!(search
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.goto"));
    assert!(search
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.break"));
    assert!(search
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.continue"));
    assert!(search
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::Normal && edge.to.is_some_and(|to| to < edge.from)));
    let spin = function_at(&module, source, "func spin");
    assert!(spin
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.goto"));
    assert!(spin
        .cfg
        .iter()
        .any(|edge| edge.to.is_some_and(|to| to < edge.from)));
}

#[test]
fn builtins_and_allocations_are_lowered() {
    let source = r#"package p

type Node struct { V int }

func builtins(xs []int) []int {
    s := make([]int, 0, 4)
    p := new(Node)
    m := make(map[string]int)
    ch := make(chan int, 1)
    s = append(s, xs...)
    _ = len(s)
    _ = cap(s)
    _ = copy(s, xs)
    delete(m, "a")
    clear(m)
    _ = min(1, 2)
    _ = max(3, 4)
    _ = complex(1, 2)
    _ = real(complex(1, 2))
    _ = imag(complex(1, 2))
    close(ch)
    print(s)
    println(p)
    return s
}
"#;
    let module = lower("builtins.go", source);
    let fn_ = function_at(&module, source, "func builtins");
    let opcodes: Vec<_> = fn_
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .map(|inst| inst.opcode.as_str())
        .collect();
    for name in [
        "make", "new", "append", "len", "cap", "copy", "delete", "clear", "min", "max", "complex",
        "real", "imag", "close", "print", "println",
    ] {
        assert!(
            opcodes.iter().any(|opcode| opcode.contains(name)),
            "missing builtin {name}: {opcodes:?}"
        );
    }
    for inst in fn_.blocks.iter().flat_map(|b| &b.insts) {
        if inst.opcode.contains("make")
            || inst.opcode.contains("new")
            || inst.opcode.contains("append")
        {
            assert!(
                inst.allocation.is_some(),
                "allocation metadata on {}",
                inst.opcode
            );
            assert!(inst.effects.may & EffectMask::ALLOC != 0);
        }
    }
}

#[test]
fn composite_literals_and_keyed_elements_allocate() {
    let source = r#"package p

type Point struct { X int; Y int }

func make_points() []Point {
    p := Point{X: 1, Y: 2}
    pts := []Point{{X: 3, Y: 4}, p}
    m := map[string]int{"a": 1, "b": 2}
    _ = m
    return pts
}
"#;
    let module = lower("composite.go", source);
    let fn_ = function_at(&module, source, "func make_points");
    let allocs = fn_
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter(|inst| inst.allocation.is_some())
        .count();
    assert!(allocs >= 3);
}

#[test]
fn variadic_and_grouped_parameters() {
    let source = r#"package p

func sum(nums ...int) int {
    total := 0
    for _, n := range nums { total += n }
    return total
}

func grouped(a, b int, s string) int {
    _ = s
    return a + b
}
"#;
    let module = lower("params.go", source);
    let sum = function_at(&module, source, "func sum");
    assert_eq!(sum.params.len(), 1);
    assert_eq!(
        sum.values[sum.params[0] as usize].declared_types,
        Some(TypeSet::closed(["...int"]))
    );
    let grouped = function_at(&module, source, "func grouped");
    assert_eq!(grouped.params.len(), 3);
}

#[test]
fn partial_parse_recovers_and_lowers_valid_siblings() {
    let source = r#"package broken

func good_one(x int) int {
    return x + 1
}

func damaged( {
    return
}

func good_two() int {
    return 2
}
"#;
    let module = lower("broken.go", source);
    assert!(module
        .functions
        .iter()
        .flat_map(|function| &function.unknowns)
        .any(|origin| origin.kind == OriginKind::PartialParse
            && (origin.reason.contains("ERROR") || origin.reason.contains("MISSING"))
            && origin.span.end <= source.len() as u64));
    let good_one = function_at(&module, source, "func good_one");
    let good_two = function_at(&module, source, "func good_two");
    assert!(good_one
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.return"));
    assert!(good_two
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.return"));
    assert!(good_one
        .unknowns
        .iter()
        .all(|origin| origin.kind != OriginKind::PartialParse));
    assert!(good_two
        .unknowns
        .iter()
        .all(|origin| origin.kind != OriginKind::PartialParse));
    let metrics = ResolutionMetrics::for_module(&module);
    assert!(metrics.partial_parse_regions > 0);
    assert!(metrics.syntax.unknown > 0);
}

#[test]
fn syntax_error_with_missing_token_marks_partial_parse() {
    let source = "package p\n\nfunc broken(x int) int {\n    return x +\n}\n";
    let module = lower("missing.go", source);
    let origins: Vec<_> = module
        .functions
        .iter()
        .flat_map(|function| &function.unknowns)
        .filter(|origin| origin.kind == OriginKind::PartialParse)
        .collect();
    assert!(!origins.is_empty());
    assert!(origins
        .iter()
        .all(|origin| origin.span.end <= source.len() as u64));
    let metrics = ResolutionMetrics::for_module(&module);
    assert!(metrics.partial_parse_regions > 0);
}

#[test]
fn incremental_reparse_matches_fresh_lowering_with_unicode() {
    let mut frontend = GoFrontend::new();
    let original = "package p\n\nfunc valeur(élément int) int {\n    return élément + 1\n}\n";
    let mut parsed: ParsedGo = frontend.parse("unicode.go", original);
    let first = parsed.lower();
    first.validate().unwrap();
    let edited = "package p\n\nfunc valeur(éléphant int) int {\n    return éléphant + 2\n}\n";
    frontend.reparse(&mut parsed, edited);
    assert!(!parsed.tree().root_node().has_error());
    assert_eq!(parsed.source(), edited);
    let incremental = parsed.lower();
    incremental.validate().unwrap();
    let fresh = lower_go("unicode.go", edited);
    assert_eq!(
        incremental.to_canonical_json().unwrap(),
        fresh.to_canonical_json().unwrap()
    );
    let second_edit = "package p\n\n// 日本語コメント\nfunc valeur(éléphant int) int {\n    return éléphant + 3\n}\n";
    frontend.reparse(&mut parsed, second_edit);
    assert_eq!(
        parsed.lower().to_canonical_json().unwrap(),
        lower_go("unicode.go", second_edit)
            .to_canonical_json()
            .unwrap()
    );
}

#[test]
fn reparse_noop_and_input_edit_roundtrip() {
    let mut frontend = GoFrontend::new();
    let source = "package p\nfunc f() int { return 1 }\n";
    let mut parsed = frontend.parse("same.go", source);
    let tree_before = parsed.lower().to_canonical_json().unwrap();
    frontend.reparse(&mut parsed, source);
    assert_eq!(tree_before, parsed.lower().to_canonical_json().unwrap());
    let mut edited_tree = parsed.tree().clone();
    edited_tree.edit(&InputEdit {
        start_byte: 0,
        old_end_byte: 0,
        new_end_byte: 0,
        start_position: Point::new(0, 0),
        old_end_position: Point::new(0, 0),
        new_end_position: Point::new(0, 0),
    });
    assert_eq!(edited_tree.root_node().kind(), "source_file");
}

#[test]
fn spans_are_utf8_byte_half_open_and_func_spans_contain_instructions() {
    let source = "package p\n\n// héllo 世界\nfunc saluer(nom string) string {\n    return \"héllo \" + nom\n}\n";
    let module = lower("utf8.go", source);
    let start = source.find("func saluer").unwrap() as u64;
    let end = source[start as usize..].find('}').unwrap() as u64 + start + 1;
    let function = function_at(&module, source, "func saluer");
    assert_eq!(
        function.span,
        Span {
            file: 0,
            start,
            end
        }
    );
    assert_eq!(
        &source[function.span.start as usize..function.span.end as usize],
        &source[start as usize..end as usize]
    );
    for inst in module
        .functions
        .iter()
        .flat_map(|f| f.blocks.iter().flat_map(|b| &b.insts))
    {
        assert_eq!(inst.span.file, 0);
        assert!(inst.span.start <= inst.span.end);
        assert!(inst.span.end <= source.len() as u64);
        assert!(source.is_char_boundary(inst.span.start as usize));
        assert!(source.is_char_boundary(inst.span.end as usize));
    }
}

#[test]
fn frontend_trait_excludes_non_go_and_validates_go() {
    let mut frontend = GoFrontend::new();
    let excluded = frontend
        .lower(Input {
            dialect: Dialect::Py,
            path: "x.py",
            source: "def f(): pass\n",
        })
        .unwrap();
    assert!(matches!(excluded, Lowered::Excluded(_)));
    let lowered = frontend
        .lower(Input {
            dialect: Dialect::Go,
            path: "main.go",
            source: "package main\nfunc main() {}\n",
        })
        .unwrap();
    let Lowered::Module(module) = lowered else {
        panic!("Go input must lower");
    };
    assert_eq!(module.schema_version, SCHEMA_VERSION_V2);
    assert_eq!(module.language, Language::Go);
}

#[test]
fn chi_style_router_middleware_and_handler_lowering() {
    let source = r#"package api

import (
    "net/http"
    "github.com/go-chi/chi/v5"
)

type HandlerFunc func(http.ResponseWriter, *http.Request)

type AuthMiddleware struct {
    Next http.Handler
    Realm string
}

func (m AuthMiddleware) ServeHTTP(w http.ResponseWriter, r *http.Request) {
    if r.Header.Get("Authorization") == "" {
        http.Error(w, "unauthorized", http.StatusUnauthorized)
        return
    }
    m.Next.ServeHTTP(w, r)
}

func Routes() http.Handler {
    r := chi.NewRouter()
    r.Use(func(next http.Handler) http.Handler {
        return http.HandlerFunc(func(w http.ResponseWriter, req *http.Request) {
            next.ServeHTTP(w, req)
        })
    })
    r.Get("/health", func(w http.ResponseWriter, r *http.Request) {
        w.WriteHeader(http.StatusOK)
    })
    r.Route("/api", func(sub chi.Router) {
        sub.Get("/items", listItems)
    })
    return r
}

func listItems(w http.ResponseWriter, r *http.Request) {
    w.Header().Set("Content-Type", "application/json")
    w.Write([]byte("[]"))
}
"#;
    let module = lower("api/routes.go", source);
    let routes = function_at(&module, source, "func Routes");
    assert!(
        routes
            .blocks
            .iter()
            .flat_map(|b| &b.insts)
            .filter(|inst| inst.opcode == "go.closure")
            .count()
            >= 3
    );
    assert!(routes
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.call.external"));
    assert!(routes
        .calls
        .iter()
        .filter_map(|call| call.targets.origin())
        .any(|origin| origin.kind == OriginKind::ExternalModule));
    let list = function_at(&module, source, "func listItems");
    assert!(!list.calls.is_empty());
    assert!(unknown_origins(list)
        .iter()
        .all(|origin| origin.kind == OriginKind::DynamicCall
            || origin.kind == OriginKind::ExternalModule));
    let middleware = function_at(&module, source, "func (m AuthMiddleware) ServeHTTP");
    assert!(middleware
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::True));
    assert!(middleware
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.call.dynamic"));
    let list_closure = function_at(&module, source, "listItems)");
    assert_ne!(list_closure.id, routes.id);
    assert!(list_closure
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.func"));
}

#[test]
fn call_sites_cover_direct_builtin_and_external_calls() {
    let source = r#"package p

import "fmt"

func callee(x int) int { return x + 1 }

func caller(xs []int) int {
    fmt.Println("hi")
    return callee(len(xs))
}
"#;
    let module = lower("calls.go", source);
    let callee = function_at(&module, source, "func callee");
    let caller = function_at(&module, source, "func caller");
    let targets = targets_of(caller);
    assert!(targets.iter().any(|target| matches!(target, Knowledge::Exact(items) if items[0].function == Some(callee.id) && items[0].symbol == "p.callee")));
    assert!(targets.iter().any(
        |target| matches!(target, Knowledge::Exact(items) if items[0].symbol == "go.builtin.len")
    ));
    assert!(targets.iter().any(|target| matches!(target, Knowledge::Unknown(origin) if origin.kind == OriginKind::ExternalModule)));
    assert_eq!(
        ResolutionMetrics::for_function(caller).dispatch.evaluated,
        caller.calls.len() as u64
    );
}

#[test]
fn blank_identifier_assignments_and_multiple_receives() {
    let source = r#"package p

func pair() (int, int) { return 1, 2 }

func blanks() int {
    a, _ := pair()
    _ = a
    _, b := pair()
    x := 0
    x, _ = b, 7
    return x
}
"#;
    let module = lower("blank.go", source);
    let fn_ = function_at(&module, source, "func blanks");
    assert_eq!(
        fn_.calls
            .iter()
            .filter(|call| matches!(&call.targets, Knowledge::Exact(t) if t[0].symbol == "p.pair"))
            .count(),
        2
    );
    let ret = fn_
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .find(|inst| inst.opcode == "go.return")
        .unwrap();
    assert_eq!(ret.args.len(), 1);
}

#[test]
fn infinite_for_and_select_empty_validate() {
    let source = r#"package p

func spin() {
    for {
        break
    }
}

func forever() {
    select {}
}
"#;
    let module = lower("spin.go", source);
    let spin = function_at(&module, source, "func spin");
    assert!(spin
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.break"));
    let forever = function_at(&module, source, "func forever");
    assert!(forever
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .any(|inst| inst.opcode == "go.select.empty"));
}

#[test]
fn canonical_ids_are_contiguous_and_stable() {
    let source = r#"package p

type T struct { X int }
func (t T) M() int { return t.X }
func a(x int) int {
    y := x * 2
    if y > 0 { return y }
    return -y
}
func b() { defer a(1) }
"#;
    let module = lower("ids.go", source);
    for (index, function) in module.functions.iter().enumerate() {
        assert_eq!(function.id, index as FnId);
        for (value_index, value) in function.values.iter().enumerate() {
            assert_eq!(value.id, value_index as ValueId);
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for inst in insts(&module) {
        // Instruction IDs are per-function; uniqueness is checked within each function.
        let _ = seen.insert(inst.id);
    }
    for function in &module.functions {
        let mut inst_ids = std::collections::BTreeSet::new();
        for inst in function.blocks.iter().flat_map(|b| &b.insts) {
            assert!(inst_ids.insert(inst.id));
        }
        let mut cfg_ids = std::collections::BTreeSet::new();
        for edge in &function.cfg {
            assert!(cfg_ids.insert(edge.id));
        }
    }
    let parsed = GoFrontend::new().parse("ids.go", source);
    assert_eq!(
        parsed.lower().to_canonical_json().unwrap(),
        lower_go("ids.go", source).to_canonical_json().unwrap()
    );
}

#[test]
fn truncating_source_at_boundaries_still_validates() {
    let source = include_str!("../../sci-frontend-go/src/lib.rs");
    let go_source = r#"package p

import "fmt"

func f(xs []int) int {
    total := 0
    for _, v := range xs {
        total += v
    }
    defer fmt.Println(total)
    return total
}
"#;
    let _ = source;
    let mut frontend = GoFrontend::new();
    let mut parsed = frontend.parse("trunc.go", go_source);
    for end in (0..=go_source.len()).step_by(11) {
        if !go_source.is_char_boundary(end) {
            continue;
        }
        frontend.reparse(&mut parsed, &go_source[..end]);
        let module = parsed.lower();
        if let Err(errors) = module.validate() {
            panic!("byte {end}: {errors:#?}");
        }
        assert_eq!(
            module.to_canonical_json().unwrap(),
            lower_go("trunc.go", &go_source[..end])
                .to_canonical_json()
                .unwrap()
        );
    }
}

#[test]
fn if_and_switch_init_statements_scope_cleanly() {
    let source = r#"package p

func lookup(m map[string]int, k string) int {
    v := 0
    if found, ok := m[k]; ok {
        v = found
    }
    switch n := len(k); n {
    case 0:
        return -1
    default:
        return v + n
    }
}

func indexed_swap(a []int) {
    i, j := 0, 1
    a[i], a[j] = a[j], a[i]
}
"#;
    let module = lower("init.go", source);
    let lookup = function_at(&module, source, "func lookup");
    assert!(lookup.cfg.iter().any(|edge| edge.kind == FlowKind::True));
    assert!(lookup.cfg.iter().any(|edge| edge.kind == FlowKind::False));
    let returns = lookup
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter(|inst| inst.opcode == "go.return")
        .count();
    assert!(returns >= 2);
    let swap = function_at(&module, source, "func indexed_swap");
    let reads: Vec<_> = swap
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter(|inst| inst.opcode == "go.index.get")
        .collect();
    let writes: Vec<_> = swap
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter(|inst| inst.opcode == "go.set_index")
        .collect();
    assert_eq!(reads.len(), 2);
    assert_eq!(writes.len(), 2);
    for write in writes {
        assert!(reads.iter().all(|read| read.id < write.id));
        assert_eq!(write.mutations.len(), 1);
    }
}
