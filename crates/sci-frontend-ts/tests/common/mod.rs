#![allow(dead_code)]

use sci_frontend_ts::{ParsedTypeScript, TypeScriptFrontend};
use sci_ir::{
    Dialect, Frontend, FunctionIr, Input, Instruction, Lowered, ModuleIr, OriginKind, Span,
    SCHEMA_VERSION_V2,
};

pub fn lower(dialect: Dialect, path: &str, source: &str) -> ModuleIr {
    let mut frontend = TypeScriptFrontend::new();
    let lowered = frontend
        .lower(Input {
            dialect,
            path,
            source,
        })
        .expect("frontend lowering must not return validation errors");
    let Lowered::Module(module) = lowered else {
        panic!("unexpected exclusion for {path}");
    };
    module
        .validate()
        .expect("lowered module must satisfy IR v2 invariants");
    let canonical = module.to_canonical_json().expect("canonical JSON");
    assert_eq!(
        canonical,
        module.to_canonical_json().expect("canonical JSON"),
        "canonical JSON must be stable"
    );
    module
}

pub fn lower_result(dialect: Dialect, path: &str, source: &str) -> Lowered {
    let mut frontend = TypeScriptFrontend::new();
    frontend
        .lower(Input {
            dialect,
            path,
            source,
        })
        .expect("frontend lowering must not return validation errors")
}

pub fn lower_excluded(dialect: Dialect, path: &str, source: &str) -> Option<String> {
    match lower_result(dialect, path, source) {
        Lowered::Module(module) => {
            module.validate().expect("valid module");
            None
        }
        Lowered::Excluded(reason) => Some(reason),
    }
}

pub fn parse(dialect: Dialect, path: &str, source: &str) -> ParsedTypeScript {
    let mut frontend = TypeScriptFrontend::new();
    frontend
        .parse(Input {
            dialect,
            path,
            source,
        })
        .expect("supported dialect parses")
}

pub fn instructions(function: &FunctionIr) -> Vec<&Instruction> {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .collect()
}

pub fn opcodes(function: &FunctionIr) -> Vec<String> {
    instructions(function)
        .into_iter()
        .map(|instruction| instruction.opcode.clone())
        .collect()
}

pub fn all_instructions(module: &ModuleIr) -> Vec<&Instruction> {
    module.functions.iter().flat_map(instructions).collect()
}

pub fn all_opcodes(module: &ModuleIr) -> Vec<String> {
    all_instructions(module)
        .into_iter()
        .map(|instruction| instruction.opcode.clone())
        .collect()
}

pub fn has_opcode(function: &FunctionIr, opcode: &str) -> bool {
    opcodes(function).iter().any(|item| item == opcode)
}

pub fn has_opcode_prefix(function: &FunctionIr, prefix: &str) -> bool {
    opcodes(function)
        .iter()
        .any(|item| item.starts_with(prefix))
}

pub fn module_scope(module: &ModuleIr) -> &FunctionIr {
    assert_eq!(module.functions.first().expect("module function").id, 0);
    &module.functions[0]
}

pub fn function_covering<'a>(module: &'a ModuleIr, source: &str, needle: &str) -> &'a FunctionIr {
    let start = source
        .find(needle)
        .unwrap_or_else(|| panic!("source does not contain {needle}"));
    let end = start + needle.len();
    module
        .functions
        .iter()
        .filter(|function| {
            (function.span.start as usize) <= start && (function.span.end as usize) >= end
        })
        .min_by_key(|function| function.span.end - function.span.start)
        .unwrap_or_else(|| panic!("no function covers {needle}"))
}

pub fn function_with_opcode<'a>(module: &'a ModuleIr, opcode: &str) -> &'a FunctionIr {
    module
        .functions
        .iter()
        .find(|function| has_opcode(function, opcode))
        .unwrap_or_else(|| panic!("no function with opcode {opcode}"))
}

pub fn unknown_kinds(function: &FunctionIr) -> Vec<OriginKind> {
    function.unknowns.iter().map(|origin| origin.kind).collect()
}

pub fn has_unknown(function: &FunctionIr, kind: OriginKind) -> bool {
    function.unknowns.iter().any(|origin| origin.kind == kind)
}

pub fn valid_span(source: &str, span: &Span) -> bool {
    span.start <= span.end
        && (span.end as usize) <= source.len()
        && source.is_char_boundary(span.start as usize)
        && source.is_char_boundary(span.end as usize)
}

pub fn is_valid(module: &ModuleIr) -> bool {
    module.schema_version == SCHEMA_VERSION_V2 && module.validate().is_ok()
}
