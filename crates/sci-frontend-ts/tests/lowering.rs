mod common;

use common::*;
use sci_frontend_ts::TypeScriptFrontend;
use sci_ir::{
    AssumptionKind, Dialect, EffectMask, FlowKind, Input, Knowledge, Lowered, OriginKind,
    SCHEMA_VERSION_V2,
};

#[test]
fn lowers_all_supported_dialects_and_extensions() {
    let cases = [
        (
            Dialect::Ts,
            "main.ts",
            "export const x: number = 1;\n",
            "typescript",
        ),
        (
            Dialect::Ts,
            "main.mts",
            "export const x = 1;\n",
            "typescript",
        ),
        (
            Dialect::Ts,
            "main.cts",
            "export const x = 1;\n",
            "typescript",
        ),
        (
            Dialect::Tsx,
            "main.tsx",
            "export const x = <div />;\n",
            "typescript",
        ),
        (
            Dialect::Js,
            "main.js",
            "export const x = 1;\n",
            "javascript",
        ),
        (
            Dialect::Js,
            "main.mjs",
            "export const x = 1;\n",
            "javascript",
        ),
        (
            Dialect::Js,
            "main.cjs",
            "const x = require('x');\n",
            "javascript",
        ),
        (
            Dialect::Jsx,
            "main.jsx",
            "export const x = <div />;\n",
            "javascript",
        ),
    ];
    for (dialect, path, source, wire_language) in cases {
        assert_eq!(Dialect::from_path(path), Some(dialect), "{path}");
        let module = lower(dialect, path, source);
        assert_eq!(module.schema_version, SCHEMA_VERSION_V2);
        assert_eq!(
            serde_json::to_value(module.language).unwrap(),
            wire_language
        );
        assert_eq!(module.files.len(), 1);
        assert_eq!(module.files[0].id, 0);
        assert_eq!(module.files[0].path, path);
        assert_eq!(
            module.files[0].digest,
            blake3::hash(source.as_bytes()).to_hex().as_str()
        );
        assert!(!module.functions.is_empty());
    }
}

#[test]
fn declaration_files_lower_to_type_only_module_without_bodies() {
    let source = "export interface Model { id: string }\nexport declare function create(id: string): Model;\nexport declare class Repo { find(id: string): Model; }\n";
    for path in ["index.d.ts", "index.d.mts", "index.d.cts"] {
        let lowered = lower_result(Dialect::Ts, path, source);
        let Lowered::Module(module) = lowered else {
            panic!("declaration file {path} should produce a type-only module");
        };
        assert_eq!(module.schema_version, SCHEMA_VERSION_V2);
        assert_eq!(module.files[0].path, path);
        assert!(
            module.functions.is_empty(),
            "declaration files must not index executable bodies"
        );
        module.validate().unwrap();
        assert_eq!(
            module.to_canonical_json().unwrap(),
            module.to_canonical_json().unwrap()
        );
    }
}

#[test]
fn empty_and_whitespace_sources_are_excluded_cleanly() {
    for source in ["", "   \n\t\n"] {
        assert!(lower_excluded(Dialect::Ts, "empty.ts", source)
            .is_some_and(|reason| reason.contains("empty")));
        let parsed = parse(Dialect::Js, "empty.js", source);
        let result = parsed.lower().unwrap();
        assert!(matches!(result, Lowered::Excluded(reason) if reason.contains("empty")));
    }
}

#[test]
fn block_scope_tdz_reports_checked_loads() {
    let source = r#"
export function scope(input: number) {
  let outer = input;
  {
    let inner = inner + 1;
    outer = inner;
  }
  const early = late;
  let late = early;
  return outer + late;
}
"#;
    let module = lower(Dialect::Ts, "scope.ts", source);
    let function = function_covering(&module, source, "function scope");
    let opcodes = opcodes(function);
    assert!(opcodes.iter().any(|op| op == "js.load.tdz"));
    assert!(opcodes.iter().any(|op| op == "js.bind.local"));
    assert!(function.constraints.iter().all(|constraint| {
        function
            .expressions
            .iter()
            .any(|expr| expr.id == constraint.predicate)
    }));
}

#[test]
fn var_declarations_are_hoisted_with_undefined() {
    let source = r#"
export function hoisted() {
  const before = count;
  var count = 2;
  return before;
}
"#;
    let module = lower(Dialect::Ts, "hoist.ts", source);
    let function = function_covering(&module, source, "function hoisted");
    assert!(!has_opcode(function, "js.load.tdz"));
    assert!(function
        .values
        .iter()
        .any(|value| matches!(&value.types, Knowledge::Exact(types)
            if !types.open && types.atoms == vec!["undefined".to_owned()])));
}

#[test]
fn es_imports_exports_and_reexports_are_lowered() {
    let source = r#"
import type { TypeOnly } from "./types-only";
import def, { foo as bar, baz } from "./mod";
import * as ns from "pkg";
const combined = def(bar, baz, ns);
export const value = combined;
export function greet() { return "hi"; }
export default 5;
export { value as renamed } from "./re";
export * from "./star";
"#;
    let module = lower(Dialect::Ts, "modules.ts", source);
    let scope = module_scope(&module);
    let opcodes = opcodes(scope);
    for opcode in ["js.import", "js.export", "js.export.default", "js.reexport"] {
        assert!(opcodes.iter().any(|item| item == opcode), "{opcode}");
    }
    let keys: Vec<_> = scope
        .external_deps
        .iter()
        .map(|dep| dep.key.as_str())
        .collect();
    assert!(keys.contains(&"./mod"));
    assert!(keys.contains(&"pkg"));
    assert!(keys.contains(&"./re"));
    assert!(keys.contains(&"./star"));
    assert!(!keys.contains(&"./types-only"));
}

#[test]
fn commonjs_require_and_module_exports_are_lowered() {
    let source = r#"
const fs = require("fs");
module.exports = { read: fs.readFile };
"#;
    let module = lower(Dialect::Js, "cjs.js", source);
    let scope = module_scope(&module);
    assert!(has_opcode(scope, "js.require"));
    assert!(has_opcode(scope, "js.export.cjs"));
    assert!(scope.external_deps.iter().any(|dep| dep.key == "fs"));
    assert!(scope
        .unknowns
        .iter()
        .any(|origin| origin.kind == OriginKind::ExternalModule));
    assert!(scope.calls.iter().any(|site| {
        matches!(&site.targets, Knowledge::Unknown(origin) if origin.kind == OriginKind::ExternalModule)
    }));
}

#[test]
fn functions_generators_and_async_lower_with_suspension_edges() {
    let source = r#"
export async function fetchIt(x: number) {
  const y = await Promise.resolve(x);
  return y;
}
export function* gen() {
  yield 1;
  yield* other();
}
export default function plain(a: number) {
  return a + 1;
}
"#;
    let module = lower(Dialect::Ts, "functions.ts", source);
    let opcodes = all_opcodes(&module);
    for opcode in [
        "js.async_function.define",
        "js.function.define",
        "js.generator_function.define",
        "js.await",
        "js.yield",
        "js.yield_from",
    ] {
        assert!(opcodes.iter().any(|item| item == opcode), "{opcode}");
    }
    let fetch = function_covering(&module, source, "fetchIt");
    assert!(has_opcode(fetch, "js.await"));
    assert!(fetch.cfg.iter().any(|edge| edge.kind == FlowKind::Yield));
    assert!(fetch.cfg.iter().any(|edge| edge.kind == FlowKind::Resume));
    let generator = function_covering(&module, source, "function* gen");
    assert!(has_opcode(generator, "js.yield"));
    assert!(has_opcode(generator, "js.yield_from"));
}

#[test]
fn arrow_functions_inherit_lexical_this_receiver() {
    let source = r#"
export class Widget {
  value = 1;
  method() {
    const handler = () => this.value;
    return handler();
  }
}
"#;
    let module = lower(Dialect::Ts, "arrow.ts", source);
    let arrow = function_with_opcode(&module, "js.this.lexical");
    let this_instruction = instructions(arrow)
        .into_iter()
        .find(|instruction| instruction.opcode == "js.this.lexical")
        .unwrap();
    let this_value = &arrow.values[this_instruction.results[0] as usize];
    assert!(this_value
        .types
        .value()
        .is_some_and(|types| types.atoms.iter().any(|atom| atom == "Widget")));
    let method = function_covering(&module, source, "method()");
    assert!(has_opcode(method, "js.this"));
    assert!(module
        .functions
        .iter()
        .any(|function| has_opcode(function, "js.function.define")));
}

#[test]
fn class_methods_constructor_getters_and_setters_are_indexed() {
    let source = r#"
export class Service {
  constructor(private repo: Repo) { this.repo = repo; }
  get name() { return this.repo.name; }
  set name(v) { this.repo.name = v; }
  async run(input: string) { return this.repo.exec(input); }
}
export const direct = new Service(repo);
"#;
    let module = lower(Dialect::Ts, "class.ts", source);
    let this_functions = module
        .functions
        .iter()
        .filter(|function| has_opcode(function, "js.this"))
        .count();
    assert!(
        this_functions >= 4,
        "methods/constructor should be lowered: {this_functions}"
    );
    let scope = module_scope(&module);
    assert!(has_opcode(scope, "js.class.define"));
    assert!(has_opcode(scope, "js.new"));
    assert!(scope.values.iter().any(|value| value
        .types
        .value()
        .is_some_and(|types| types.atoms.iter().any(|atom| atom == "Service"))));
    let new_site = scope
        .calls
        .iter()
        .find(|site| {
            scope
                .blocks
                .iter()
                .flat_map(|block| &block.insts)
                .any(|inst| inst.id == site.inst && inst.opcode == "js.new")
        })
        .expect("new expression call site");
    assert!(matches!(&new_site.targets, Knowledge::Exact(targets)
        if targets.iter().any(|target| target.symbol.contains("Service"))));
}

#[test]
fn default_rest_and_destructured_parameters_are_lowered() {
    let source = r#"
export function params(a = 1, ...rest) {
  return rest.length + a;
}
export const arrow = ({ x, y = 2 }, [z, ...w]) => x + y + z;
export const single = value => value + 1;
"#;
    let module = lower(Dialect::Js, "params.js", source);
    assert!(all_opcodes(&module)
        .iter()
        .any(|op| op == "js.test.undefined"));
    assert!(all_opcodes(&module).iter().any(|op| op == "js.destructure"));
    let function = function_covering(&module, source, "function params");
    assert!(has_opcode(function, "js.test.undefined"));
    assert!(function.params.len() == 2);
    assert!(has_opcode_prefix(function, "js.bind.local"));
    let destructuring = all_instructions(&module)
        .into_iter()
        .filter(|instruction| instruction.opcode == "js.destructure")
        .count();
    assert!(destructuring >= 2);
}

#[test]
fn destructuring_declarations_and_assignment_patterns_are_lowered() {
    let source = r#"
export function destructure(obj, arr) {
  const { a, b: c = 1, ...rest } = obj;
  const [x, ...ys] = arr;
  ({ a } = obj);
  return [a, c, x, rest, ys];
}
"#;
    let module = lower(Dialect::Js, "destructure.js", source);
    let function = function_covering(&module, source, "function destructure");
    let destructures = opcodes(function)
        .into_iter()
        .filter(|opcode| opcode == "js.destructure")
        .count();
    assert!(destructures >= 3, "{destructures}");
    assert!(has_opcode(function, "js.test.undefined"));
    assert!(has_opcode(function, "js.bind.local"));
}

#[test]
fn spread_arguments_and_object_array_literals_are_lowered() {
    let source = r#"
export function spread(fn, args, xs, obj) {
  fn(...args);
  const arr = [1, ...xs];
  const out = { ...obj, a: 1 };
  return [arr, out];
}
"#;
    let module = lower(Dialect::Ts, "spread.ts", source);
    let function = function_covering(&module, source, "function spread");
    let opcodes = opcodes(function);
    assert!(
        opcodes
            .iter()
            .filter(|op| op.as_str() == "js.spread")
            .count()
            >= 3
    );
    assert!(has_opcode(function, "js.array"));
    assert!(has_opcode(function, "js.object"));
    let allocation = instructions(function)
        .into_iter()
        .find(|instruction| instruction.opcode == "js.object")
        .and_then(|instruction| instruction.allocation.as_ref());
    assert!(allocation.is_some());
    assert!(function.unknowns.iter().any(|origin| {
        origin.kind == OriginKind::DynamicCall && origin.reason.contains("spread")
    }));
}

#[test]
fn control_flow_if_else_and_ternary_build_branches_and_phis() {
    let source = r#"
export function choose(flag, a, b) {
  let result = 0;
  if (flag) {
    result = a;
  } else {
    result = b;
  }
  const other = flag ? a : b;
  return result + other;
}
"#;
    let module = lower(Dialect::Ts, "branch.ts", source);
    let function = function_covering(&module, source, "function choose");
    assert!(function.cfg.iter().any(|edge| edge.kind == FlowKind::True));
    assert!(function.cfg.iter().any(|edge| edge.kind == FlowKind::False));
    assert!(!function.constraints.is_empty());
    assert!(has_opcode(function, "js.truth"));
    assert!(has_opcode(function, "js.branch"));
    assert!(has_opcode(function, "phi"));
}

#[test]
fn switch_cases_fallthrough_and_default_validate() {
    let source = r#"
export function dispatch(kind, a) {
  let out = 0;
  switch (kind) {
    case 1:
      out = a;
    case 2:
      out = out + 1;
      break;
    case 3: {
      out = 2;
      break;
    }
    default:
      out = 3;
  }
  return out;
}
"#;
    let module = lower(Dialect::Ts, "switch.ts", source);
    let function = function_covering(&module, source, "function dispatch");
    assert!(
        instructions(function)
            .into_iter()
            .filter(|instruction| instruction.opcode == "js.binary.===")
            .count()
            >= 3
    );
    assert!(has_opcode(function, "js.branch"));
    assert!(has_opcode(function, "phi"));
    assert!(function.blocks.len() >= 6);
}

#[test]
fn loops_for_of_in_while_do_and_labels_validate() {
    let source = r#"
export function loops(items, obj) {
  let total = 0;
  outer: for (let i = 0; i < items.length; i++) {
    for (const item of items) {
      if (item === 1) continue outer;
      if (item === 2) break outer;
      total += item;
    }
  }
  for (const key in obj) {
    total += 1;
  }
  let n = 0;
  while (n < 3) {
    n++;
  }
  do {
    n--;
  } while (n > 0);
  loop: while (true) {
    break loop;
  }
  return total;
}
"#;
    let module = lower(Dialect::Js, "loops.js", source);
    let function = function_covering(&module, source, "function loops");
    let opcodes = opcodes(function);
    for opcode in [
        "js.for.of",
        "js.for.in",
        "js.iterator.next",
        "js.iterator.value",
        "js.break",
        "js.continue",
        "phi",
    ] {
        assert!(opcodes.iter().any(|item| item == opcode), "{opcode}");
    }
    assert!(function.cfg.iter().any(|edge| edge.kind == FlowKind::True));
    assert!(function.cfg.iter().any(|edge| edge.kind == FlowKind::False));
}

#[test]
fn try_catch_finally_throw_and_return_transfers_validate() {
    let source = r#"
export function guard(fn, value) {
  try {
    if (value < 0) {
      throw new Error("negative");
    }
    return fn(value);
  } catch (error) {
    return error;
  } finally {
    cleanup(value);
  }
}
export function finallyOnly(x) {
  try {
    return x;
  } finally {
    log(x);
  }
}
export function optionalBinding() {
  try {
    throw 1;
  } catch {
    return 2;
  }
}
export function riskyFinally(fn) {
  try {
    return fn();
  } finally {
    cleanup();
  }
}
"#;
    let module = lower(Dialect::Js, "trycatch.js", source);
    let function = function_covering(&module, source, "function guard");
    let opcodes = opcodes(function);
    for opcode in [
        "js.try.enter",
        "js.raise",
        "js.catch",
        "js.return",
        "js.call_opaque",
    ] {
        assert!(opcodes.iter().any(|item| item == opcode), "{opcode}");
    }
    let risky = function_covering(&module, source, "function riskyFinally");
    assert!(has_opcode(risky, "js.exception.current"));
    assert!(has_opcode(risky, "js.raise"));
    assert!(function.cfg.iter().any(|edge| edge.kind == FlowKind::Raise));
    assert!(function
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::Exception));
    assert!(function
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::Finally));
    assert!(function
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::Return));
    let finally_only = function_covering(&module, source, "function finallyOnly");
    assert!(has_opcode(finally_only, "js.return"));
    let optional = function_covering(&module, source, "function optionalBinding");
    assert!(has_opcode(optional, "js.catch"));
}

#[test]
fn logical_short_circuit_nullish_and_ternary_lower_lazily() {
    let source = r#"
export function logic(a, b, c, d) {
  const one = a && b;
  const two = a || b;
  const three = a ?? b;
  const four = (a && b) || (c ?? d);
  const five = one ? two : three;
  return four ?? five;
}
"#;
    let module = lower(Dialect::Js, "logic.js", source);
    let function = function_covering(&module, source, "function logic");
    let nullish = instructions(function)
        .into_iter()
        .filter(|instruction| instruction.opcode == "js.nullish")
        .count();
    assert!(nullish >= 3, "{nullish}");
    assert!(
        instructions(function)
            .into_iter()
            .filter(|instruction| instruction.opcode == "js.branch")
            .count()
            >= 5
    );
    assert!(function.cfg.iter().any(|edge| edge.kind == FlowKind::True));
    assert!(function.cfg.iter().any(|edge| edge.kind == FlowKind::False));
}

#[test]
fn optional_chaining_member_call_and_subscript_are_guarded() {
    let source = r#"
export function optional(obj, arr) {
  const a = obj?.x;
  const b = obj?.method?.(1);
  const c = arr?.[0];
  const d = obj?.deep?.prop;
  return a ?? b ?? c ?? d;
}
"#;
    let module = lower(Dialect::Js, "optional.js", source);
    let function = function_covering(&module, source, "function optional");
    let nullish = instructions(function)
        .into_iter()
        .filter(|instruction| instruction.opcode == "js.nullish")
        .count();
    assert!(nullish >= 4, "{nullish}");
    assert!(has_opcode(function, "js.getattr"));
    assert!(has_opcode(function, "js.subscript"));
    assert!(has_opcode(function, "js.call_opaque"));
    assert!(has_unknown(function, OriginKind::DynamicAttribute));
    assert!(has_unknown(function, OriginKind::DynamicCall));
}

#[test]
fn new_expressions_infer_receiver_types_and_call_targets() {
    let source = r#"
export class Widget {
  run() { return 1; }
}
export const direct = new Widget();
export function build() {
  const w = new Widget();
  w.run();
  return new Widget();
}
"#;
    let module = lower(Dialect::Ts, "new.ts", source);
    let scope = module_scope(&module);
    assert!(has_opcode(scope, "js.new"));
    assert!(scope.values.iter().any(|value| value
        .types
        .value()
        .is_some_and(|types| types.atoms.iter().any(|atom| atom == "Widget"))));
    assert!(scope.calls.iter().any(|site| {
        matches!(&site.targets, Knowledge::Exact(targets)
            if targets.iter().any(|target| target.symbol.contains("Widget")))
    }));
    let build = function_covering(&module, source, "function build");
    assert!(
        instructions(build)
            .into_iter()
            .filter(|instruction| instruction.opcode == "js.new")
            .count()
            >= 2
    );
    assert!(build.values.iter().any(|value| value
        .types
        .value()
        .is_some_and(|types| types.atoms.iter().any(|atom| atom == "Widget"))));
    assert!(has_unknown(build, OriginKind::DynamicCall));
}

#[test]
fn typeof_instanceof_in_and_primitive_operators_are_distinguished() {
    let source = r#"
export function ops(a, x) {
  const t = typeof a;
  const i = a instanceof Date;
  const k = "key" in a;
  const sum = 1 + 2;
  const text = "a" + "b";
  const strict = 1 === 2;
  const loose = 1 == "1";
  const neg = -3;
  return [t, i, k, sum, text, strict, loose, neg];
}
"#;
    let module = lower(Dialect::Js, "ops.js", source);
    let function = function_covering(&module, source, "function ops");
    let opcodes = opcodes(function);
    for opcode in [
        "js.typeof",
        "js.binary.instanceof",
        "js.binary.in",
        "js.binary.+",
        "js.binary.===",
        "js.binary.==",
        "js.unary.-",
    ] {
        assert!(opcodes.iter().any(|item| item == opcode), "{opcode}");
    }
    let typeof_inst = instructions(function)
        .into_iter()
        .find(|instruction| instruction.opcode == "js.typeof")
        .unwrap();
    let typeof_value = &function.values[typeof_inst.results[0] as usize];
    assert!(matches!(&typeof_value.types, Knowledge::Exact(types)
        if !types.open && types.atoms == vec!["string".to_owned()]));
    let sum_inst = instructions(function)
        .into_iter()
        .find(|instruction| instruction.opcode == "js.binary.+")
        .unwrap();
    assert!(
        matches!(&function.values[sum_inst.results[0] as usize].types,
        Knowledge::Exact(types) if !types.open && types.atoms == vec!["number".to_owned()])
    );
    assert!(function.unknowns.iter().any(|origin| {
        origin.kind == OriginKind::DynamicCall && origin.reason.contains("instanceof")
    }));
    assert!(function.unknowns.iter().any(|origin| {
        origin.kind == OriginKind::DynamicCall && origin.reason.contains("proxy")
    }));
}

#[test]
fn template_literals_are_lowered_conservatively() {
    let source = r#"
export function tmpl(name) {
  const plain = `hello`;
  const dynamic = `hello ${name}!`;
  return dynamic + plain;
}
"#;
    let module = lower(Dialect::Js, "template.js", source);
    let function = function_covering(&module, source, "function tmpl");
    assert!(has_opcode(function, "js.template.literal"));
    let template_inst = instructions(function)
        .into_iter()
        .find(|instruction| instruction.opcode == "js.template.literal")
        .unwrap();
    let value = &function.values[template_inst.results[0] as usize];
    assert!(matches!(value.types, Knowledge::Unknown(_)));
    assert!(has_unknown(function, OriginKind::DynamicCall));
    assert!(function.values.iter().any(|value| matches!(&value.types,
        Knowledge::Exact(types) if !types.open && types.atoms == vec!["string".to_owned()])));
}

#[test]
fn object_and_array_literals_include_allocation_and_method_units() {
    let source = r#"
export function literals(k, p) {
  const o = {
    a: 1,
    [k]: 2,
    ...p,
    m() { return this; },
    get g() { return 1; }
  };
  const arr = [1, ...p];
  return { o, arr };
}
"#;
    let module = lower(Dialect::Js, "literals.js", source);
    let function = function_covering(&module, source, "function literals");
    let object_insts: Vec<_> = instructions(function)
        .into_iter()
        .filter(|instruction| instruction.opcode == "js.object")
        .collect();
    assert!(object_insts.len() >= 2);
    assert!(object_insts
        .iter()
        .all(|instruction| instruction.allocation.is_some()));
    assert!(has_opcode(function, "js.array"));
    assert!(has_opcode(function, "js.spread"));
    let this_functions = module
        .functions
        .iter()
        .filter(|function| has_opcode(function, "js.this"))
        .count();
    assert!(this_functions >= 2);
}

#[test]
fn jsx_elements_and_fragments_emit_unknown_factory_calls() {
    let source = r#"
export function App(props) {
  const element = (
    <div className="x" {...props}>
      hello {props.name}
      <Child />
    </div>
  );
  const fragment = <>text<span /></>;
  return [element, fragment];
}
"#;
    let module = lower(Dialect::Tsx, "app.tsx", source);
    let app = function_covering(&module, source, "function App");
    let jsx_insts: Vec<_> = instructions(app)
        .into_iter()
        .filter(|instruction| instruction.opcode == "js.jsx.element")
        .collect();
    assert!(jsx_insts.len() >= 4, "{}", jsx_insts.len());
    for instruction in &jsx_insts {
        let site = app
            .calls
            .iter()
            .find(|site| site.inst == instruction.id)
            .expect("JSX factory call site");
        assert!(matches!(&site.targets, Knowledge::Unknown(origin)
            if origin.kind == OriginKind::DynamicCall && origin.reason.contains("JSX")));
        assert_eq!(site.targets.origin().unwrap().inst, Some(instruction.id));
    }
    assert!(app
        .unknowns
        .iter()
        .any(|origin| { origin.kind == OriginKind::DynamicCall && origin.reason.contains("JSX") }));
    let jsx_module = lower(Dialect::Jsx, "legacy.jsx", "export const icon = <svg />;\n");
    assert!(all_opcodes(&jsx_module)
        .iter()
        .any(|op| op == "js.jsx.element"));
}

#[test]
fn typescript_annotations_are_declared_and_approximate_not_exact() {
    let source = r#"
export function annotated(x: string | number, y: number): string {
  let z: string = "literal";
  const w: Foo = makeFoo();
  return z;
}
"#;
    let module = lower(Dialect::Ts, "types.ts", source);
    let function = function_covering(&module, source, "function annotated");
    assert_eq!(function.params.len(), 2);
    let x = &function.values[function.params[0] as usize];
    assert!(x
        .declared_types
        .as_ref()
        .is_some_and(|types| { types.atoms == vec!["number".to_owned(), "string".to_owned()] }));
    assert!(!matches!(x.types, Knowledge::Exact(_)));
    let y = &function.values[function.params[1] as usize];
    assert!(y.declared_types.is_some());
    assert!(matches!(
        y.types,
        Knowledge::Approx(_) | Knowledge::Conditional(..)
    ));
    assert!(function.values.iter().any(|value| {
        value
            .declared_types
            .as_ref()
            .is_some_and(|types| types.atoms == vec!["Foo".to_owned()])
            && !matches!(value.types, Knowledge::Exact(_))
    }));
    assert!(function.values.iter().any(|value| {
        value
            .declared_types
            .as_ref()
            .is_some_and(|types| types.atoms == vec!["string".to_owned()])
    }));
}

#[test]
fn typeof_and_instanceof_narrow_unions_and_unknowns() {
    let source = r#"
export function narrowed(x: string | number, v: unknown) {
  let out = 0;
  if (typeof x === "string") {
    out = x;
  } else {
    out = x;
  }
  if (v instanceof Foo) {
    out = v;
  }
  return out;
}
"#;
    let module = lower(Dialect::Ts, "narrow.ts", source);
    let function = function_covering(&module, source, "function narrowed");
    assert!(
        instructions(function)
            .into_iter()
            .filter(|instruction| instruction.opcode == "js.narrow")
            .count()
            >= 2
    );
    let has_atoms = |expected: &[&str]| {
        function.values.iter().any(|value| {
            matches!(&value.types, Knowledge::Approx(types)
                if types.atoms == expected.iter().map(|atom| (*atom).to_owned()).collect::<Vec<_>>())
        })
    };
    assert!(has_atoms(&["string"]));
    assert!(has_atoms(&["number"]));
    assert!(has_atoms(&["Foo"]));
}

#[test]
fn imported_and_literal_receivers_are_tracked_without_claiming_exact_imports() {
    let source = r#"
import { sdk } from "./sdk";
export function use(sdkLocal) {
  const a = sdk.call();
  const b = "hello".toUpperCase();
  const c = (123).toString();
  return [a, b, c];
}
"#;
    let module = lower(Dialect::Ts, "receiver.ts", source);
    let function = function_covering(&module, source, "function use");
    assert!(function.external_deps.iter().any(|dep| dep.key == "./sdk"));
    assert!(function
        .unknowns
        .iter()
        .any(|origin| origin.kind == OriginKind::DynamicCall && !origin.dependencies.is_empty()));
    assert!(function.values.iter().any(|value| matches!(&value.types,
        Knowledge::Exact(types) if !types.open && types.atoms == vec!["string".to_owned()])));
    assert!(function.values.iter().any(|value| matches!(&value.types,
        Knowledge::Exact(types) if !types.open && types.atoms == vec!["number".to_owned()])));
    let has_receiver_target = instructions(function).into_iter().any(|instruction| {
        instruction.opcode == "js.call_opaque"
            && instruction
                .mutations
                .iter()
                .any(|mutation| mutation.target != mutation.before)
    });
    assert!(
        has_receiver_target,
        "member calls should carry their receiver"
    );

    let module_scope = module_scope(&module);
    assert!(module_scope
        .unknowns
        .iter()
        .any(|origin| origin.kind == OriginKind::ExternalModule));
}

#[test]
fn proxy_eval_function_getters_and_dynamic_members_stay_unknown() {
    let source = r#"
export function dangerous(o, k) {
  const proxy = new Proxy(o, {});
  const direct = eval("1 + 1");
  const built = Function("a", "return a");
  const value = o[k];
  o[k] = value;
  o.other = value;
  const prop = o.value;
  return [proxy, direct, built, prop];
}
"#;
    let module = lower(Dialect::Js, "danger.js", source);
    let function = function_covering(&module, source, "function dangerous");
    let opcodes = opcodes(function);
    for opcode in [
        "js.new.proxy",
        "js.call.eval",
        "js.call.function_ctor",
        "js.subscript",
        "js.getattr",
        "js.setattr",
        "js.setitem",
    ] {
        assert!(opcodes.iter().any(|item| item == opcode), "{opcode}");
    }
    for kind in [
        OriginKind::Eval,
        OriginKind::DynamicCall,
        OriginKind::DynamicAttribute,
    ] {
        let origins: Vec<_> = function
            .unknowns
            .iter()
            .filter(|origin| origin.kind == kind)
            .collect();
        assert!(!origins.is_empty(), "{kind:?}");
        assert!(origins
            .iter()
            .all(|origin| origin.effects.may == EffectMask::ALL));
    }
    assert!(has_opcode(function, "js.return"));
    assert!(has_opcode(function, "js.array"));
}

#[test]
fn unresolved_imports_dynamic_imports_and_open_dispatch_emit_unknowns() {
    let source = r#"
import { ext } from "./external";
export function run() {
  return ext.doThing();
}
export function dynamic() {
  return import("./lazy");
}
export function free() {
  return mysterious();
}
"#;
    let module = lower(Dialect::Ts, "external.ts", source);
    let scope = module_scope(&module);
    assert!(scope
        .external_deps
        .iter()
        .any(|dep| dep.key == "./external"));
    assert!(scope
        .unknowns
        .iter()
        .any(|origin| origin.kind == OriginKind::ExternalModule));
    let run = function_covering(&module, source, "function run");
    assert!(run.external_deps.iter().any(|dep| dep.key == "./external"));
    assert!(has_unknown(run, OriginKind::DynamicCall));
    assert!(run.unknowns.iter().any(|origin| {
        origin.kind == OriginKind::DynamicCall && !origin.dependencies.is_empty()
    }));
    assert!(run.calls.iter().any(|site| {
        matches!(&site.targets, Knowledge::Unknown(origin)
            if origin.inst == Some(site.inst) && origin.kind == OriginKind::DynamicCall)
    }));
    let dynamic = function_covering(&module, source, "function dynamic");
    assert!(has_opcode(dynamic, "js.dynamic_import"));
    assert!(dynamic.external_deps.iter().any(|dep| dep.key == "./lazy"));
    assert!(has_unknown(dynamic, OriginKind::ExternalModule));
    let free = function_covering(&module, source, "function free");
    assert!(has_unknown(free, OriginKind::DynamicAttribute));
    assert!(has_unknown(free, OriginKind::DynamicCall));
}

#[test]
fn partial_parse_recovery_keeps_valid_sibling_functions() {
    let source = r#"
export function before(a: number) { return a + 1; }
export function broken(a: number) { const x = ; return a; }
export function after(b: number) { return b * 2; }
"#;
    let module = lower(Dialect::Ts, "broken.ts", source);
    assert!(module.functions.len() >= 4);
    let before = function_covering(&module, source, "function before");
    let after = function_covering(&module, source, "function after");
    assert!(has_opcode(before, "js.return"));
    assert!(has_opcode(after, "js.return"));
    assert!(before
        .unknowns
        .iter()
        .all(|origin| origin.kind != OriginKind::PartialParse));
    assert!(after
        .unknowns
        .iter()
        .all(|origin| origin.kind != OriginKind::PartialParse));
    let broken = function_covering(&module, source, "function broken");
    let partial: Vec<_> = module
        .functions
        .iter()
        .flat_map(|function| function.unknowns.iter())
        .filter(|origin| origin.kind == OriginKind::PartialParse)
        .collect();
    assert!(!partial.is_empty());
    assert!(partial
        .iter()
        .any(|origin| origin.reason.contains("Tree-sitter")));
    assert!(has_opcode(broken, "js.syntax.unknown"));
    for origin in partial {
        assert!(valid_span(source, &origin.span));
        assert!(origin.effects.may & EffectMask::ALL == EffectMask::ALL);
    }
}

#[test]
fn module_validation_ids_spans_and_canonical_json_are_stable() {
    let source = r#"
import { z } from "zod";
export const schema = z.object({ name: z.string() });
export class Builder {
  value = 1;
  withValue(next: number) {
    this.value = next;
    return this;
  }
  async build() {
    for (const item of await load()) {
      if (item?.skip ?? false) continue;
      this.value += 1;
    }
    return { schema, value: this.value };
  }
}
"#;
    let first = lower(Dialect::Ts, "stable.ts", source);
    let second = lower(Dialect::Ts, "stable.ts", source);
    assert_eq!(first, second);
    assert_eq!(
        first.to_canonical_json().unwrap(),
        second.to_canonical_json().unwrap()
    );
    assert_eq!(first.schema_version, SCHEMA_VERSION_V2);
    for (index, function) in first.functions.iter().enumerate() {
        assert_eq!(function.id, index as u32);
        assert!(valid_span(source, &function.span));
        for (block_index, block) in function.blocks.iter().enumerate() {
            assert_eq!(block.id, block_index as u32);
        }
        for (value_index, value) in function.values.iter().enumerate() {
            assert_eq!(value.id, value_index as u32);
        }
        for origin in &function.unknowns {
            assert!(valid_span(source, &origin.span));
        }
        let mut inst_ids: Vec<_> = function
            .blocks
            .iter()
            .flat_map(|block| &block.insts)
            .map(|instruction| instruction.id)
            .collect();
        inst_ids.sort_unstable();
        assert_eq!(
            inst_ids,
            (0..inst_ids.len() as u32).collect::<Vec<_>>(),
            "instruction IDs must be dense and stable"
        );
        for instruction in function.blocks.iter().flat_map(|block| &block.insts) {
            assert!(valid_span(source, &instruction.span));
        }
    }
}

#[test]
fn spans_cover_unicode_source_as_utf8_byte_ranges() {
    let source = "// héllo 🚀\nexport function 関数(引数: string) {\n  const 値 = 引数 + \"終わり 🚀\";\n  return 値;\n}\n";
    let module = lower(Dialect::Ts, "unicode.ts", source);
    let function = function_covering(&module, source, "関数");
    assert!(valid_span(source, &function.span));
    assert!(source[function.span.start as usize..function.span.end as usize].contains("関数"));
    for instruction in module
        .functions
        .iter()
        .flat_map(|function| function.blocks.iter())
        .flat_map(|block| &block.insts)
    {
        assert!(valid_span(source, &instruction.span));
        let slice = &source[instruction.span.start as usize..instruction.span.end as usize];
        let _ = slice;
    }
}

#[test]
fn same_grammar_reparse_matches_fresh_parse() {
    let mut frontend = TypeScriptFrontend::new();
    let initial = "export function one(a: number) { return a + 1; }\n";
    let mut parsed = frontend
        .parse(Input {
            dialect: Dialect::Ts,
            path: "reparse.ts",
            source: initial,
        })
        .unwrap();
    let edited = "export function one(a: number) { return a + 2; }\nexport function two(b: number) { return b * 3; }\n";
    assert!(frontend.reparse(
        &mut parsed,
        Input {
            dialect: Dialect::Ts,
            path: "reparse.ts",
            source: edited,
        }
    ));
    assert_eq!(parsed.source(), edited);
    assert_eq!(parsed.path(), "reparse.ts");
    let Lowered::Module(reparsed) = parsed.lower().unwrap() else {
        panic!("reparsed module excluded");
    };
    reparsed.validate().unwrap();
    let fresh = lower(Dialect::Ts, "reparse.ts", edited);
    assert_eq!(
        reparsed.to_canonical_json().unwrap(),
        fresh.to_canonical_json().unwrap()
    );

    assert!(frontend.reparse(
        &mut parsed,
        Input {
            dialect: Dialect::Tsx,
            path: "reparse.tsx",
            source: "export const view = <div>{two}</div>;\n",
        }
    ));
    let Lowered::Module(cross) = parsed.lower().unwrap() else {
        panic!("cross-grammar reparse excluded");
    };
    cross.validate().unwrap();
    assert_eq!(cross.language, sci_ir::Language::TypeScript);
    let fresh_tsx = lower(
        Dialect::Tsx,
        "reparse.tsx",
        "export const view = <div>{two}</div>;\n",
    );
    assert_eq!(
        cross.to_canonical_json().unwrap(),
        fresh_tsx.to_canonical_json().unwrap()
    );

    assert!(frontend.reparse(
        &mut parsed,
        Input {
            dialect: Dialect::Jsx,
            path: "reparse.jsx",
            source: "export const view = <span />;\n",
        }
    ));
    let Lowered::Module(jsx) = parsed.lower().unwrap() else {
        panic!("jsx reparse excluded");
    };
    assert_eq!(jsx.language, sci_ir::Language::JavaScript);
    jsx.validate().unwrap();
}

#[test]
fn reparse_rejects_unsupported_dialects_and_keeps_snapshot() {
    let mut frontend = TypeScriptFrontend::new();
    let mut parsed = frontend
        .parse(Input {
            dialect: Dialect::Js,
            path: "keep.js",
            source: "export const value = 1;\n",
        })
        .unwrap();
    let before = parsed.source().to_owned();
    assert!(!frontend.reparse(
        &mut parsed,
        Input {
            dialect: Dialect::Py,
            path: "keep.py",
            source: "print(1)\n",
        }
    ));
    assert_eq!(parsed.source(), before);
    assert_eq!(parsed.path(), "keep.js");
    assert!(frontend
        .parse(Input {
            dialect: Dialect::Py,
            path: "nope.py",
            source: "print(1)\n",
        })
        .is_none());
}

#[test]
fn recursion_uses_dispatch_assumptions_and_named_function_expressions_resolve() {
    let source = r#"
export function fact(n: number): number {
  return n <= 1 ? 1 : n * fact(n - 1);
}
export const selfFn = function self(x: number) {
  return self(x);
};
"#;
    let module = lower(Dialect::Ts, "recursion.ts", source);
    let fact = function_covering(&module, source, "function fact");
    assert!(fact
        .assumptions
        .iter()
        .any(|assumption| assumption.kind == AssumptionKind::Dispatch));
    assert!(fact.calls.iter().any(|site| {
        matches!(&site.targets, Knowledge::Conditional(targets, assumptions)
            if !assumptions.is_empty()
                && targets.iter().any(|target| target.function == Some(fact.id)))
    }));
    let self_fn = function_covering(&module, source, "function self");
    assert!(self_fn.calls.iter().any(|site| {
        matches!(&site.targets, Knowledge::Exact(targets)
            if targets.iter().any(|target| target.function == Some(self_fn.id)))
    }));
}

#[test]
fn function_declaration_hoisting_resolves_module_call_targets() {
    let source = r#"
export const result = later();
export function later() { return 1; }
"#;
    let module = lower(Dialect::Ts, "hoist-call.ts", source);
    let later = function_covering(&module, source, "function later");
    let scope = module_scope(&module);
    assert!(scope.calls.iter().any(|site| {
        matches!(&site.targets, Knowledge::Exact(targets)
            if targets.iter().any(|target| target.function == Some(later.id)))
    }));
}

#[test]
fn async_iteration_and_await_lower_with_resume_edges() {
    let source = r#"
export async function consume(xs: AsyncIterable<number>) {
  let total = 0;
  for await (const item of xs) {
    total += await item;
  }
  return total;
}
"#;
    let module = lower(Dialect::Ts, "async.ts", source);
    let function = function_covering(&module, source, "function consume");
    assert!(has_opcode(function, "js.await"));
    assert!(has_opcode(function, "js.for.of"));
    assert!(function.cfg.iter().any(|edge| edge.kind == FlowKind::Yield));
    assert!(function
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::Resume));
    assert!(function.unknowns.iter().any(|origin| {
        origin.kind == OriginKind::DynamicCall && origin.reason.contains("iterator")
    }));
}

#[test]
fn try_finally_transfers_return_and_break_through_cleanup() {
    let source = r#"
export function transfers(xs) {
  let total = 0;
  outer: for (const x of xs) {
    try {
      if (x < 0) break outer;
      if (x === 0) continue outer;
      total += x;
    } finally {
      record(x);
    }
  }
  return total;
}
"#;
    let module = lower(Dialect::Js, "finally-transfers.js", source);
    let function = function_covering(&module, source, "function transfers");
    assert!(has_opcode(function, "js.break"));
    assert!(has_opcode(function, "js.continue"));
    assert!(has_opcode(function, "js.return"));
    assert!(function
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::Finally));
    assert!(function
        .cfg
        .iter()
        .any(|edge| edge.kind == FlowKind::Return));
    let finally_edges = function
        .cfg
        .iter()
        .filter(|edge| edge.kind == FlowKind::Finally)
        .count();
    assert!(finally_edges >= 3, "{finally_edges}");
}

#[test]
fn captured_functions_use_reference_spans_and_guarded_targets() {
    let source = r#"
const lib: typeof import("lib") = await import(import.meta.resolve("lib"));
function helper(x: number) { return x; }
function outer() {
    function inner() { return helper(1); }
    return () => inner();
}
class Caller { run() { return helper(2); } }
"#;
    let module = lower(Dialect::Ts, "captured.ts", source);
    let scope = module_scope(&module);
    assert!(has_opcode(scope, "js.dynamic_import"));
    assert!(has_unknown(scope, OriginKind::ExternalModule));
    for (caller, target) in [
        ("function inner", "helper"),
        ("() => inner", "inner"),
        ("run()", "helper"),
    ] {
        let f = function_covering(&module, source, caller);
        let callee = function_covering(&module, source, &format!("function {target}"));
        let definitions: Vec<_> = instructions(f)
            .into_iter()
            .filter(|i| i.opcode == "js.function.define")
            .collect();
        assert_eq!(definitions.len(), 1);
        let span = &definitions[0].span;
        assert_eq!(&source[span.start as usize..span.end as usize], target);
        assert!(f.calls.iter().any(|site| matches!(&site.targets,
            Knowledge::Conditional(targets, assumptions) if !assumptions.is_empty() && targets.iter().any(|t| t.function==Some(callee.id)))));
    }
    assert_eq!(
        module.to_canonical_json().unwrap(),
        lower(Dialect::Ts, "captured.ts", source)
            .to_canonical_json()
            .unwrap()
    );
}

#[test]
fn generic_overloads_variance_and_type_star_exports_are_type_only() {
    for source in [
        "interface Box<out Output = unknown, in T = never> { get(x: T): Output }",
        "interface Overloads {\n  <T>(x: T): T\n  // next\n  <U>(): U\n}",
        "type Hook = {\n  <T>(x: T): [T]\n  <T = undefined>(): [T]\n}",
        "export type * from './types'",
    ] {
        let source = format!("{source}\nfunction run() {{ return dynamic(); }}");
        let mut parsed = parse(Dialect::Ts, "types.ts", &source);
        assert!(!parsed.tree().root_node().has_error(), "{source}");
        let module = lower(Dialect::Ts, "types.ts", &source);
        let scope = module_scope(&module);
        assert!(!has_unknown(scope, OriginKind::PartialParse));
        assert!(scope.external_deps.is_empty());
        assert!(!has_opcode(scope, "js.reexport"));
        assert!(has_unknown(
            function_covering(&module, &source, "function run"),
            OriginKind::DynamicCall
        ));
        let edited = format!("{source}\nconst broken = ;");
        let input = Input {
            dialect: Dialect::Ts,
            path: "types.ts",
            source: &edited,
        };
        assert!(TypeScriptFrontend::new().reparse(&mut parsed, input));
        assert!(parsed.tree().root_node().has_error());
        let fresh = lower(Dialect::Ts, "types.ts", &edited);
        assert!(has_unknown(module_scope(&fresh), OriginKind::PartialParse));
        assert_eq!(parsed.lower().unwrap(), Lowered::Module(fresh));
    }
}
