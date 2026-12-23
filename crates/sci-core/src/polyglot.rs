//! Polyglot (IR v2) indexing support: frontend dispatch with function naming
//! from the concrete syntax tree, CST logic-line and branch counts for
//! P58/P59, the language-agnostic structural signature of Projection 1, and a
//! comment-insensitive canonical token stream for identity certificates.
//!
//! Python keeps its v1 reference path in `index.rs`; this module serves the
//! TypeScript/JavaScript, Go and Rust frontends and the language-agnostic
//! projections shared by every language.
use sci_frontend_go::GoFrontend;
use sci_frontend_rs::RustFrontend;
use sci_frontend_ts::TypeScriptFrontend;
use sci_ir::{Dialect, FlowKind, FunctionIr, Input, Language, Lowered, ModuleIr};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Per-function facts recovered from the concrete syntax tree.
#[derive(Clone, Debug, Default)]
pub(crate) struct Named {
    pub name: String,
    pub syntax: Option<crate::polyglot_shape::Shape>,
    pub logic_lines: usize,
    pub branches: usize,
    /// Declared at module (file) scope, outside any class, impl or function.
    pub top_level: bool,
}

/// Result of lowering one non-Python file.
pub(crate) struct Lowering {
    pub module: Option<ModuleIr>,
    pub excluded: Option<String>,
    pub parsed: bool,
    /// IR function id -> CST facts.
    pub functions: BTreeMap<u32, Named>,
    pub imports: BTreeSet<String>,
    pub import_bindings: BTreeMap<String, crate::index::ImportBinding>,
    pub declared: BTreeSet<String>,
    pub glob_import: bool,
    pub io: BTreeMap<u32, crate::index::IoSummary>,
}

/// Language of a repository-relative path, if a frontend lowers it.
pub(crate) fn language_of(path: &str) -> Option<Language> {
    Dialect::from_path(path).map(Dialect::language)
}

pub(crate) fn extension(language: &str) -> Option<&'static str> {
    Some(match language {
        "python" => "py",
        "typescript" => "ts",
        "tsx" => "tsx",
        "javascript" => "js",
        "jsx" => "jsx",
        "go" => "go",
        "rust" => "rs",
        _ => return None,
    })
}

/// Language-specific tree-sitter node kinds.
struct Kinds {
    functions: &'static [&'static str],
    containers: &'static [&'static str],
    skip: &'static [&'static str],
    branches: &'static [&'static str],
    operations: &'static [&'static str],
    boolean: &'static [&'static str],
    imports: &'static [&'static str],
}

const TS: Kinds = Kinds {
    functions: &[
        "function_declaration",
        "generator_function_declaration",
        "function_expression",
        "function",
        "generator_function",
        "arrow_function",
        "method_definition",
    ],
    containers: &["class_declaration", "class", "abstract_class_declaration"],
    skip: &[
        "comment",
        "string",
        "template_string",
        "regex",
        "import_statement",
        "type_annotation",
        "type_arguments",
        "type_parameters",
        "interface_declaration",
        "type_alias_declaration",
        "formal_parameters",
        "ERROR",
    ],
    branches: &[
        "if_statement",
        "for_statement",
        "for_in_statement",
        "while_statement",
        "do_statement",
        "catch_clause",
        "switch_case",
        "switch_default",
        "ternary_expression",
    ],
    operations: &[
        "expression_statement",
        "return_statement",
        "throw_statement",
        "break_statement",
        "continue_statement",
        "call_expression",
        "new_expression",
        "binary_expression",
        "unary_expression",
        "update_expression",
        "assignment_expression",
        "augmented_assignment_expression",
        "member_expression",
        "subscript_expression",
        "await_expression",
        "yield_expression",
        "variable_declarator",
    ],
    boolean: &["&&", "||", "??"],
    imports: &["import_statement"],
};

const GO: Kinds = Kinds {
    functions: &["function_declaration", "method_declaration", "func_literal"],
    containers: &[],
    skip: &[
        "comment",
        "interpreted_string_literal",
        "raw_string_literal",
        "import_declaration",
        "parameter_list",
        "type_identifier",
        "ERROR",
    ],
    branches: &[
        "if_statement",
        "for_statement",
        "expression_case",
        "default_case",
        "type_case",
        "communication_case",
    ],
    operations: &[
        "assignment_statement",
        "short_var_declaration",
        "inc_statement",
        "dec_statement",
        "return_statement",
        "call_expression",
        "binary_expression",
        "unary_expression",
        "index_expression",
        "selector_expression",
        "go_statement",
        "defer_statement",
        "send_statement",
        "break_statement",
        "continue_statement",
        "var_spec",
    ],
    boolean: &["&&", "||"],
    imports: &["import_spec"],
};

const RS: Kinds = Kinds {
    functions: &["function_item", "closure_expression"],
    containers: &["impl_item", "trait_item", "mod_item"],
    skip: &[
        "line_comment",
        "block_comment",
        "string_literal",
        "raw_string_literal",
        "char_literal",
        "use_declaration",
        "attribute_item",
        "inner_attribute_item",
        "parameters",
        "type_arguments",
        "type_parameters",
        "ERROR",
    ],
    branches: &[
        "if_expression",
        "for_expression",
        "while_expression",
        "loop_expression",
        "match_arm",
        "try_expression",
    ],
    operations: &[
        "let_declaration",
        "assignment_expression",
        "compound_assignment_expr",
        "return_expression",
        "call_expression",
        "binary_expression",
        "unary_expression",
        "index_expression",
        "field_expression",
        "macro_invocation",
        "break_expression",
        "continue_expression",
        "try_expression",
        "reference_expression",
    ],
    boolean: &["&&", "||"],
    imports: &["use_declaration"],
};

/// Depth-first walk over every node of `$tree` (no recursion, so the
/// tree-sitter node type never needs to be named in this crate).
macro_rules! walk {
    ($tree:expr, |$node:ident| $body:block) => {{
        let mut stack = vec![$tree.root_node()];
        while let Some($node) = stack.pop() {
            // `continue` in the body skips the subtree.
            $body
            for index in (0..$node.child_count()).rev() {
                if let Some(child) = $node.child(index) {
                    stack.push(child);
                }
            }
        }
    }};
}

fn text_of(source: &str, start: usize, end: usize) -> &str {
    source.get(start..end).unwrap_or_default()
}

/// Strip generic arguments, pointers and references from a receiver type.
fn base_type(text: &str) -> String {
    let text = text.trim().trim_start_matches(['*', '&']);
    let text = text.strip_prefix("mut ").unwrap_or(text).trim();
    let cut = text.find(['<', '[', '(', ' ']).unwrap_or(text.len());
    text[..cut].rsplit("::").next().unwrap_or("").to_owned()
}

/// Lower one non-Python file and recover per-function CST facts.
pub(crate) fn lower(path: &str, source: &str) -> Lowering {
    let mut out = Lowering {
        module: None,
        excluded: None,
        parsed: false,
        functions: BTreeMap::new(),
        imports: BTreeSet::new(),
        import_bindings: BTreeMap::new(),
        declared: BTreeSet::new(),
        glob_import: false,
        io: BTreeMap::new(),
    };
    let Some(dialect) = Dialect::from_path(path) else {
        out.excluded = Some("unsupported extension".into());
        return out;
    };
    let input = Input {
        path,
        source,
        dialect,
    };
    macro_rules! finish {
        ($tree:expr, $module:expr, $kinds:expr, $language:expr) => {{
            let tree = $tree;
            out.parsed = !tree.root_node().has_error();
            (out.declared, out.glob_import) = declarations(&tree, source, $language);
            out.import_bindings = extract_import_bindings(&tree, source, $language);
            if let Some(module) = $module {
                facts(&tree, source, &module, $kinds, $language, &mut out);
                let fn_spans: Vec<(u32, crate::index::Interval, String)> = module
                    .functions
                    .iter()
                    .filter(|f| f.id != 0)
                    .filter_map(|f| {
                        let named = out.functions.get(&f.id)?;
                        Some((
                            f.id,
                            crate::index::Interval::from(&f.span),
                            named.name.clone(),
                        ))
                    })
                    .collect();
                out.io = crate::cost_v3::extract_io_summaries(
                    path,
                    source,
                    $language,
                    &tree,
                    &fn_spans,
                    &out.imports,
                );
                out.module = Some(module);
            }
        }};
    }
    match dialect {
        Dialect::Py => out.excluded = Some("python uses the v1 reference path".into()),
        Dialect::Ts | Dialect::Tsx | Dialect::Js | Dialect::Jsx => {
            if let Some(info) = sci_frontend_ts::classify_exclusion(path, source) {
                out.excluded = Some(info.reason);
                return out;
            }
            let Some(parsed) = TypeScriptFrontend::new().parse(input) else {
                return out;
            };
            let module = match parsed.lower() {
                Ok(Lowered::Module(module)) => Some(module),
                Ok(Lowered::Excluded(reason)) => {
                    out.excluded = Some(reason);
                    return out;
                }
                Err(_) => None,
            };
            finish!(parsed.tree().clone(), module, &TS, Language::TypeScript);
        }
        Dialect::Go => {
            let parsed = GoFrontend::new().parse(path, source);
            let module = parsed.lower();
            let module = module.validate().is_ok().then_some(module);
            finish!(parsed.tree().clone(), module, &GO, Language::Go);
        }
        Dialect::Rs => {
            let parsed = RustFrontend::new().parse(path, source);
            let module = parsed.lower();
            let module = module.validate().is_ok().then_some(module);
            finish!(parsed.tree().clone(), module, &RS, Language::Rust);
        }
    }
    if out.module.is_none() && out.excluded.is_none() {
        out.parsed = false;
    }
    out
}

fn facts(
    tree: &sci_frontend_ts::Tree,
    source: &str,
    module: &ModuleIr,
    kinds: &Kinds,
    language: Language,
    out: &mut Lowering,
) {
    let mut shapes = crate::polyglot_shape::shapes(tree, source);
    // (start, end) -> (name, top level)
    let mut named: BTreeMap<(usize, usize), (String, bool)> = BTreeMap::new();
    // (start byte, row, branch)
    let mut marks: Vec<(usize, usize, bool)> = Vec::new();
    walk!(tree, |node| {
        let kind = node.kind();
        if kinds.imports.contains(&kind) {
            let text = text_of(source, node.start_byte(), node.end_byte());
            out.imports
                .insert(text.split_whitespace().collect::<Vec<_>>().join(" "));
        }
        if kinds.skip.contains(&kind) {
            continue;
        }
        if kinds.functions.contains(&kind) {
            let field = |name: &str| {
                node.child_by_field_name(name)
                    .map(|n| text_of(source, n.start_byte(), n.end_byte()).to_owned())
            };
            let mut name = match (language, kind) {
                (Language::TypeScript, "arrow_function" | "function_expression" | "function") => {
                    let mut parent = node.parent();
                    while let Some(p) = parent.filter(|p| {
                        matches!(
                            p.kind(),
                            "parenthesized_expression"
                                | "as_expression"
                                | "satisfies_expression"
                                | "call_expression"
                        )
                    }) {
                        parent = p.parent();
                    }
                    parent
                        .and_then(|p| match p.kind() {
                            "variable_declarator"
                            | "public_field_definition"
                            | "field_definition" => p
                                .child_by_field_name("name")
                                .or_else(|| p.child_by_field_name("property")),
                            "pair" => p.child_by_field_name("key"),
                            "assignment_expression" => p.child_by_field_name("left"),
                            _ => None,
                        })
                        .map(|n| {
                            let text = text_of(source, n.start_byte(), n.end_byte());
                            text.rsplit('.').next().unwrap_or(text).to_owned()
                        })
                        .or_else(|| field("name"))
                        .unwrap_or_else(|| "<anonymous>".into())
                }
                (Language::Go, "method_declaration") => {
                    let receiver = node
                        .child_by_field_name("receiver")
                        .map(|r| {
                            let text = text_of(source, r.start_byte(), r.end_byte());
                            let inner = text.trim_matches(['(', ')']).trim();
                            base_type(inner.rsplit(' ').next().unwrap_or(inner))
                        })
                        .unwrap_or_default();
                    let method = field("name").unwrap_or_default();
                    if receiver.is_empty() {
                        method
                    } else {
                        format!("{receiver}.{method}")
                    }
                }
                (Language::Rust, "closure_expression") | (Language::Go, "func_literal") => {
                    "<closure>".into()
                }
                _ => field("name").unwrap_or_else(|| "<anonymous>".into()),
            };
            // Qualify by enclosing containers and functions.
            let mut top_level = true;
            let mut prefix = Vec::new();
            let mut ancestor = node.parent();
            while let Some(parent) = ancestor {
                let pk = parent.kind();
                if kinds.containers.contains(&pk) {
                    top_level = false;
                    let label = match pk {
                        "impl_item" => parent
                            .child_by_field_name("type")
                            .map(|n| base_type(text_of(source, n.start_byte(), n.end_byte()))),
                        _ => parent
                            .child_by_field_name("name")
                            .map(|n| text_of(source, n.start_byte(), n.end_byte()).to_owned()),
                    };
                    if let Some(label) = label.filter(|l| !l.is_empty()) {
                        prefix.push(label);
                    }
                } else if kinds.functions.contains(&pk) {
                    top_level = false;
                    if let Some((outer, _)) = named.get(&(parent.start_byte(), parent.end_byte())) {
                        prefix.push(outer.rsplit('.').next().unwrap_or(outer).to_owned());
                    }
                } else if matches!(
                    pk,
                    "statement_block" | "class_body" | "block" | "declaration_list"
                ) && !parent.parent().is_some_and(|g| {
                    matches!(
                        g.kind(),
                        "program" | "source_file" | "export_statement" | "module" | "namespace"
                    ) || kinds.containers.contains(&g.kind())
                        || kinds.functions.contains(&g.kind())
                }) {
                    top_level = false;
                }
                ancestor = parent.parent();
            }
            if language == Language::Go && kind == "method_declaration" {
                top_level = false;
            }
            prefix.reverse();
            if !prefix.is_empty() && !name.contains('.') {
                name = format!("{}.{name}", prefix.join("."));
            }
            named.insert((node.start_byte(), node.end_byte()), (name, top_level));
        }
        let branch = kinds.branches.contains(&kind)
            || (kind == "binary_expression"
                && node
                    .child_by_field_name("operator")
                    .is_some_and(|op| kinds.boolean.contains(&op.kind())))
            || (kind == "arrow_function"
                && node
                    .child_by_field_name("body")
                    .is_some_and(|b| b.kind() != "statement_block" && b.named_child_count() > 0));
        if branch || kinds.operations.contains(&kind) {
            marks.push((node.start_byte(), node.start_position().row, branch));
        }
    });
    marks.sort_unstable();
    // start -> [(end, (name, top level))]
    type ByStart<'n> = BTreeMap<usize, Vec<(usize, &'n (String, bool))>>;
    let by_start: ByStart<'_> = named.iter().fold(BTreeMap::new(), |mut map, ((s, e), v)| {
        map.entry(*s).or_default().push((*e, v));
        map
    });
    for function in &module.functions {
        if function.id == 0 {
            continue;
        }
        let (start, end) = (function.span.start as usize, function.span.end as usize);
        let found = named.get(&(start, end)).or_else(|| {
            by_start
                .get(&start)
                .and_then(|list| list.first().map(|(_, v)| *v))
                .or_else(|| {
                    named
                        .iter()
                        .filter(|((s, e), _)| *s <= start && end <= *e)
                        .min_by_key(|((s, e), _)| e - s)
                        .map(|(_, v)| v)
                })
        });
        let (name, top_level) = found
            .cloned()
            .unwrap_or_else(|| (format!("<anonymous>@{start}"), false));
        let lo = marks.partition_point(|m| m.0 < start);
        let hi = marks.partition_point(|m| m.0 < end);
        let rows: BTreeSet<usize> = marks[lo..hi].iter().map(|m| m.1).collect();
        let branches = marks[lo..hi].iter().filter(|m| m.2).count();
        out.functions.insert(
            function.id,
            Named {
                syntax: shapes.remove(&start),
                name,
                logic_lines: rows.len(),
                branches,
                top_level,
            },
        );
    }
}

/// Language-agnostic structural signature (Projection 1). Every field is a
/// count over IR v1/v2 opcode families and control flow; no identifier,
/// literal text or language name enters it.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub(crate) struct Signature {
    #[serde(default)]
    pub syntax: Option<crate::polyglot_shape::Shape>,
    pub arity: u16,
    pub blocks: u16,
    pub branches: u16,
    pub loops: u16,
    pub returns: u16,
    pub raises: u16,
    pub handlers: u16,
    pub calls: u16,
    pub arith: u16,
    pub compare: u16,
    pub boolean: u16,
    pub subscripts: u16,
    pub members: u16,
    pub literals: u16,
    pub collections: u16,
    pub iterations: u16,
    pub instructions: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Branch,
    Return,
    Raise,
    Call,
    Arith,
    Compare,
    Boolean,
    Subscript,
    Member,
    Literal,
    Collection,
    Iteration,
    Other,
    Ignored,
}

/// Opcode family from the operation part of `lang.operation[.detail]`.
fn family(opcode: &str) -> Family {
    let op = opcode.split_once('.').map_or(opcode, |(_, rest)| rest);
    let token = op.rsplit('.').next().unwrap_or(op);
    if matches!(
        op,
        "unbound" | "mem" | "mem.state" | "name" | "pass" | "unit" | "drop" | "syntax.unknown"
    ) || op.starts_with("param")
        || op.starts_with("bind")
        || op.starts_with("load_local")
        || op == "phi"
        || opcode == "phi"
        || opcode == "mem.state"
    {
        return Family::Ignored;
    }
    if op == "branch" || op.ends_with(".branch") {
        return Family::Branch;
    }
    if op == "return" {
        return Family::Return;
    }
    if matches!(op, "raise" | "panic" | "throw" | "unwind") || op.starts_with("raise") {
        return Family::Raise;
    }
    if op.starts_with("iter") || op.starts_with("range") || op.starts_with("for.") {
        return Family::Iteration;
    }
    if op.starts_with("call") || op.starts_with("builtin") || op.starts_with("macro") {
        return Family::Call;
    }
    if op.starts_with("literal.")
        || matches!(
            op,
            "array" | "object" | "composite" | "comprehension" | "dict" | "list"
        )
        || op.starts_with("composite")
    {
        return Family::Collection;
    }
    if op.starts_with("literal") || op.starts_with("bool.") {
        return Family::Literal;
    }
    if op.starts_with("subscript") || op.starts_with("index") {
        return Family::Subscript;
    }
    if op.starts_with("getattr")
        || op.starts_with("setattr")
        || op.starts_with("selector")
        || op.starts_with("field")
        || op.starts_with("member")
    {
        return Family::Member;
    }
    if matches!(
        token,
        "<" | "<="
            | ">"
            | ">="
            | "=="
            | "!="
            | "==="
            | "!=="
            | "lt"
            | "le"
            | "gt"
            | "ge"
            | "eq"
            | "ne"
            | "in"
            | "is"
    ) {
        return Family::Compare;
    }
    if matches!(
        token,
        "&&" | "||" | "and" | "or" | "not" | "!" | "not_operator" | "truth"
    ) {
        return Family::Boolean;
    }
    if matches!(
        token,
        "+" | "-"
            | "*"
            | "/"
            | "//"
            | "%"
            | "**"
            | "<<"
            | ">>"
            | "&"
            | "|"
            | "^"
            | "+="
            | "-="
            | "*="
            | "/="
            | "%="
            | "neg"
            | "add"
            | "sub"
            | "mul"
            | "div"
            | "rem"
    ) {
        return Family::Arith;
    }
    Family::Other
}

fn saturate(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

impl Signature {
    /// Signature of one IR function; `receiver` drops a leading receiver
    /// parameter (`self`, `cls`, a Go receiver) from the arity.
    pub fn of(function: &FunctionIr, receiver: bool) -> Self {
        let mut s = Self {
            arity: saturate(function.params.len().saturating_sub(usize::from(receiver))),
            blocks: saturate(function.blocks.len()),
            ..Self::default()
        };
        let mut count = |family: Family| match family {
            Family::Branch => s.branches += 1,
            Family::Return => s.returns += 1,
            Family::Raise => s.raises += 1,
            Family::Call => s.calls += 1,
            Family::Arith => s.arith += 1,
            Family::Compare => s.compare += 1,
            Family::Boolean => s.boolean += 1,
            Family::Subscript => s.subscripts += 1,
            Family::Member => s.members += 1,
            Family::Literal => s.literals += 1,
            Family::Collection => s.collections += 1,
            Family::Iteration => s.iterations += 1,
            Family::Other | Family::Ignored => {}
        };
        let mut instructions = 0usize;
        for inst in function.blocks.iter().flat_map(|b| &b.insts) {
            let fam = family(&inst.opcode);
            if fam != Family::Ignored {
                instructions += 1;
            }
            count(fam);
        }
        s.instructions = saturate(instructions);
        s.handlers = saturate(
            function
                .cfg
                .iter()
                .filter(|e| e.kind == FlowKind::Exception)
                .filter_map(|e| e.to)
                .collect::<BTreeSet<_>>()
                .len(),
        );
        s.loops = saturate(back_edges(function));
        s
    }

    fn features(&self) -> [f64; 16] {
        [
            self.arity,
            self.blocks,
            self.branches,
            self.loops,
            self.returns,
            self.raises,
            self.handlers,
            self.calls,
            self.arith,
            self.compare,
            self.boolean,
            self.subscripts,
            self.members,
            self.literals,
            self.collections,
            self.instructions,
        ]
        .map(|v| f64::from(v).ln_1p())
    }

    /// Coarse inverted-index bucket: loop and branch bands.
    pub fn bucket(&self) -> (u16, u16) {
        if let Some(s) = &self.syntax {
            return s.bucket();
        }
        (
            self.loops.min(3),
            (self.branches.min(16) + 1).ilog2() as u16,
        )
    }

    /// Structural similarity in `(0, 1]`; 1 for identical signatures.
    pub fn similarity(&self, other: &Self) -> f64 {
        if let (Some(a), Some(b)) = (&self.syntax, &other.syntax) {
            return a.score(b);
        }
        const WEIGHTS: [f64; 16] = [
            1.5, 0.6, 1.4, 1.6, 0.6, 0.8, 1.0, 0.7, 0.6, 0.7, 0.5, 0.5, 0.4, 0.3, 0.5, 0.8,
        ];
        let (a, b) = (self.features(), other.features());
        let distance: f64 = (0..16).map(|i| WEIGHTS[i] * (a[i] - b[i]).abs()).sum();
        1.0 / (1.0 + distance)
    }
}

/// Number of CFG edges into a block that is an ancestor on the DFS stack.
fn back_edges(function: &FunctionIr) -> usize {
    let mut successors: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for edge in &function.cfg {
        if let Some(to) = edge.to {
            successors.entry(edge.from).or_default().push(to);
        }
    }
    let mut state: BTreeMap<u32, u8> = BTreeMap::new();
    let mut stack = vec![(function.entry, 0usize)];
    state.insert(function.entry, 1);
    let mut count = 0;
    while let Some((block, index)) = stack.pop() {
        let next = successors.get(&block).and_then(|s| s.get(index)).copied();
        if let Some(to) = next {
            stack.push((block, index + 1));
            match state.get(&to) {
                Some(1) => count += 1,
                Some(_) => {}
                None => {
                    state.insert(to, 1);
                    stack.push((to, 0));
                }
            }
        } else {
            state.insert(block, 2);
        }
    }
    count
}

/// Comment- and layout-insensitive token stream of `text` in `language`.
/// Literals keep their exact text; Python keeps relative indentation (it is
/// significant). Returns `None` for an unterminated literal or comment.
pub(crate) fn canonical_tokens(text: &str, language: Language) -> Option<Vec<String>> {
    let python = language == Language::Python;
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    // `line_start`: at the start of a physical line outside brackets (only
    // tracked for Python); `code_on_line`: that logical line carries code.
    let mut line_start = true;
    let mut code_on_line = false;
    let mut depth = 0i32;
    let mut base_indent: Option<usize> = None;
    while i < bytes.len() {
        let c = bytes[i];
        if python && line_start {
            // Indentation of a logical line that carries code.
            let mut j = i;
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            if j < bytes.len() && !matches!(bytes[j], b'\n' | b'\r' | b'#') {
                let width = bytes[i..j]
                    .iter()
                    .map(|b| if *b == b'\t' { 8 } else { 1 })
                    .sum::<usize>();
                let base = *base_indent.get_or_insert(width);
                tokens.push(format!("\u{1}indent:{}", width.saturating_sub(base)));
                code_on_line = true;
            }
            line_start = false;
            i = j;
            continue;
        }
        match c {
            b'\n' => {
                if python && depth <= 0 {
                    if code_on_line {
                        tokens.push("\u{1}nl".into());
                    }
                    code_on_line = false;
                    line_start = true;
                }
                i += 1;
            }
            b' ' | b'\t' | b'\r' => i += 1,
            b'\\' if python && bytes.get(i + 1) == Some(&b'\n') => i += 2,
            b'#' if python => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if !python && bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if !python && bytes.get(i + 1) == Some(&b'*') => {
                let end = text[i + 2..].find("*/")?;
                i += 2 + end + 2;
            }
            b'"' | b'\'' | b'`' => {
                let start = i;
                // Rust lifetimes and char literals: `'a` without a closing quote.
                if c == b'\'' && language == Language::Rust {
                    let rest = &text[i + 1..];
                    let close = rest.char_indices().take(12).find(|(_, ch)| *ch == '\'');
                    match close {
                        Some((offset, _)) if !rest[..offset].contains(char::is_whitespace) => {
                            i += 1 + offset + 1;
                        }
                        _ => {
                            i += 1;
                            while i < bytes.len()
                                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                            {
                                i += 1;
                            }
                        }
                    }
                    tokens.push(text[start..i].to_owned());
                    continue;
                }
                let triple = python && bytes.get(i + 1) == Some(&c) && bytes.get(i + 2) == Some(&c);
                if triple {
                    let quote = &text[i..i + 3];
                    let end = text[i + 3..].find(quote)?;
                    i += 3 + end + 3;
                } else {
                    i += 1;
                    loop {
                        let b = *bytes.get(i)?;
                        if b == b'\\' {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        if b == c {
                            break;
                        }
                        if b == b'\n' && c != b'`' {
                            return None;
                        }
                    }
                }
                tokens.push(text[start..i].to_owned());
            }
            _ if c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80 => {
                let start = i;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric()
                        || bytes[i] == b'_'
                        || bytes[i] == b'$'
                        || bytes[i] >= 0x80)
                {
                    i += 1;
                }
                // Python string prefixes (r"", b'', f"") join their literal.
                if python
                    && i < bytes.len()
                    && matches!(bytes[i], b'"' | b'\'')
                    && i - start <= 2
                    && text[start..i]
                        .chars()
                        .all(|ch| matches!(ch.to_ascii_lowercase(), 'r' | 'b' | 'u' | 'f'))
                {
                    tokens.push(format!("\u{1}prefix:{}", &text[start..i]));
                    continue;
                }
                tokens.push(text[start..i].to_owned());
            }
            _ => {
                if matches!(c, b'(' | b'[' | b'{') {
                    depth += 1;
                } else if matches!(c, b')' | b']' | b'}') {
                    depth -= 1;
                }
                tokens.push((c as char).to_string());
                i += 1;
            }
        }
    }
    Some(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_counts_for_every_frontend() {
        let ts = "export function top(a: number): number {\n  if (a > 1 && a < 9) {\n    return a;\n  }\n  return 0;\n}\nclass K {\n  m(x) { return x + 1; }\n}\nconst arrow = (v) => v * 2;\n";
        let lowered = lower("src/a.ts", ts);
        assert!(lowered.parsed && lowered.excluded.is_none());
        let names: Vec<_> = lowered.functions.values().map(|f| f.name.clone()).collect();
        assert!(names.contains(&"top".to_string()), "{names:?}");
        assert!(names.contains(&"K.m".to_string()), "{names:?}");
        assert!(names.contains(&"arrow".to_string()), "{names:?}");
        let top = lowered
            .functions
            .values()
            .find(|f| f.name == "top")
            .unwrap();
        assert!(top.top_level);
        assert_eq!(top.branches, 2);
        let go = "package p\n\nfunc (s *Store) Get(k int) int {\n\tif k > 0 {\n\t\treturn k\n\t}\n\treturn 0\n}\n\nfunc Free(a int) int { return a }\n";
        let lowered = lower("p/a.go", go);
        let names: BTreeSet<_> = lowered.functions.values().map(|f| f.name.clone()).collect();
        assert!(
            names.contains("Store.Get") && names.contains("Free"),
            "{names:?}"
        );
        let rs = "struct S;\nimpl S {\n    fn get(&self, k: i64) -> i64 { if k > 0 { k } else { 0 } }\n}\nfn free(a: i64) -> i64 { a }\n";
        let lowered = lower("src/lib.rs", rs);
        let names: BTreeSet<_> = lowered.functions.values().map(|f| f.name.clone()).collect();
        assert!(
            names.contains("S.get") && names.contains("free"),
            "{names:?}"
        );
        assert!(lower("dist/app.js", "function f() {}").excluded.is_some());
        assert!(lower("x.min.js", "function f() {}").excluded.is_some());
        let declarations = lower(
            "types/a.d.ts",
            "export declare function f(a: number): number;\n",
        );
        assert!(declarations.excluded.is_none());
        assert!(declarations.functions.is_empty());
    }

    #[test]
    fn canonical_tokens_ignore_comments_and_layout() {
        let a = "def f(x):\n    # note\n    return x + 1  # tail\n";
        let b = "def f(x):\n# inserted\n    return x+1\n";
        assert_eq!(
            canonical_tokens(a, Language::Python),
            canonical_tokens(b, Language::Python)
        );
        let c = "def f(x):\n    return x + 2\n";
        assert_ne!(
            canonical_tokens(a, Language::Python),
            canonical_tokens(c, Language::Python)
        );
        let d = "function f(x) {\n  // c\n  return x /* y */ + 1;\n}";
        let e = "function f(x) { return x + 1; }";
        assert_eq!(
            canonical_tokens(d, Language::JavaScript),
            canonical_tokens(e, Language::JavaScript)
        );
        assert_ne!(
            canonical_tokens("let s = \"a b\";", Language::JavaScript),
            canonical_tokens("let s = \"ab\";", Language::JavaScript)
        );
        assert!(canonical_tokens("fn f<'a>(x: &'a str) -> char { 'c' }", Language::Rust).is_some());
    }

    #[test]
    fn signatures_ignore_identifiers_and_language() {
        let py = sci_frontend_py::lower_python(
            "a.py",
            "def f(xs, k):\n    n = 0\n    for x in xs:\n        if x > k:\n            n += 1\n    return n\n",
        );
        let go = lower(
            "a.go",
            "package p\n\nfunc g(ys []int64, lim int64) int64 {\n\tc := int64(0)\n\tfor _, y := range ys {\n\t\tif y > lim {\n\t\t\tc++\n\t\t}\n\t}\n\treturn c\n}\n",
        );
        let go = go.module.unwrap();
        let a = Signature::of(py.functions.iter().find(|f| f.id != 0).unwrap(), false);
        let b = Signature::of(go.functions.iter().find(|f| f.id != 0).unwrap(), false);
        assert_eq!(a.arity, 2);
        assert_eq!(b.arity, 2);
        assert_eq!(a.loops, 1);
        assert_eq!(b.loops, 1);
        assert!(a.similarity(&b) > 0.1);
        assert!((a.similarity(&a) - 1.0).abs() < 1e-12);
    }
}

/// Names a file declares at module (file/package) scope, and whether it has
/// a glob import (`from m import *`, `use m::*`, `import . "m"`) that makes
/// that set open. Over-approximates: every identifier of an import or of a
/// declared name pattern counts. Function, class and impl bodies are skipped.
pub(crate) fn declarations(
    tree: &sci_frontend_ts::Tree,
    source: &str,
    language: Language,
) -> (BTreeSet<String>, bool) {
    let mut names = BTreeSet::new();
    let mut glob = false;
    let identifier = |kind: &str| {
        matches!(
            kind,
            "identifier"
                | "type_identifier"
                | "property_identifier"
                | "shorthand_property_identifier_pattern"
                | "shorthand_property_identifier"
                | "field_identifier"
                | "package_identifier"
        )
    };
    // Kinds whose `name` field declares a module-scope name.
    let named: &[&str] = match language {
        Language::Python => &[
            "function_definition",
            "class_definition",
            "type_alias_statement",
        ],
        Language::TypeScript | Language::JavaScript => &[
            "function_declaration",
            "generator_function_declaration",
            "class_declaration",
            "abstract_class_declaration",
            "interface_declaration",
            "type_alias_declaration",
            "enum_declaration",
            "internal_module",
            "module",
            "variable_declarator",
            "function_signature",
        ],
        Language::Go => &["function_declaration", "type_spec", "type_alias"],
        Language::Rust => &[
            "function_item",
            "function_signature_item",
            "struct_item",
            "enum_item",
            "union_item",
            "type_item",
            "const_item",
            "static_item",
            "trait_item",
            "mod_item",
            "macro_definition",
            "extern_crate_declaration",
        ],
        _ => &[],
    };
    // Kinds whose every identifier is declared (imports, binding patterns).
    let whole: &[&str] = match language {
        Language::Python => &[
            "import_statement",
            "import_from_statement",
            "future_import_statement",
            "global_statement",
        ],
        Language::TypeScript | Language::JavaScript => {
            &["import_statement", "import_alias", "ambient_declaration"]
        }
        Language::Go => &["import_spec"],
        Language::Rust => &["foreign_mod_item"],
        _ => &[],
    };
    // Bodies whose contents are not module scope.
    let bodies: &[&str] = &[
        "block",
        "statement_block",
        "class_body",
        "declaration_list",
        "field_declaration_list",
        "enum_variant_list",
        "interface_body",
        "object_type",
        "function_definition",
        "class_definition",
        "impl_item",
        "method_declaration",
        "formal_parameters",
        "parameters",
        "parameter_list",
        "arrow_function",
        "function_expression",
        "closure_expression",
        "lambda",
        "call_expression",
        "call",
        "arguments",
        "argument_list",
    ];
    let mut pending: Vec<_> = vec![tree.root_node()];
    let mut seeds = Vec::new();
    while let Some(node) = pending.pop() {
        let kind = node.kind();
        let text = text_of(source, node.start_byte(), node.end_byte());
        if whole.contains(&kind) {
            if text.contains('*') && kind != "ambient_declaration" || text.contains("import .") {
                glob |= matches!(language, Language::Python | Language::Rust)
                    || (language == Language::Go && text.trim_start().starts_with('.'));
            }
            seeds.push(node);
            continue;
        }
        if language == Language::Go && kind == "import_spec" {
            seeds.push(node);
            continue;
        }
        if language == Language::Rust && kind == "use_declaration" {
            // A `use` tree binds the last segment of each path or its alias
            // (`use a::b::{c, d as e}` binds `c` and `e`, not `a`); a glob
            // opens the scope; any other form keeps every identifier.
            let mut uses: Vec<_> = node.child_by_field_name("argument").into_iter().collect();
            while let Some(clause) = uses.pop() {
                let field = |name: &str| clause.child_by_field_name(name);
                match clause.kind() {
                    "identifier" => seeds.push(clause),
                    "scoped_identifier" => match field("name") {
                        Some(name)
                            if text_of(source, name.start_byte(), name.end_byte()) != "self" =>
                        {
                            seeds.push(name)
                        }
                        _ => seeds.push(clause),
                    },
                    "use_as_clause" => seeds.push(field("alias").unwrap_or(clause)),
                    "use_list" => uses.extend(
                        (0..clause.named_child_count()).filter_map(|i| clause.named_child(i)),
                    ),
                    "scoped_use_list" => {
                        let list = field("list");
                        // `path::{self, ..}` also binds the path's last segment.
                        let binds_path = list.is_some_and(|list| {
                            (0..list.named_child_count())
                                .filter_map(|i| list.named_child(i))
                                .any(|item| item.kind() == "self")
                        });
                        uses.extend(field("path").filter(|_| binds_path).into_iter().chain(list));
                    }
                    "use_wildcard" => glob = true,
                    "self" | "crate" | "super" => {}
                    _ => seeds.push(clause),
                }
            }
            continue;
        }
        if language == Language::Go && matches!(kind, "var_spec" | "const_spec") {
            // Only the `name` fields bind; types and initializers do not.
            let mut cursor = node.walk();
            seeds.extend(node.children_by_field_name("name", &mut cursor));
            continue;
        }
        if named.contains(&kind) {
            if let Some(name) = node.child_by_field_name("name") {
                seeds.push(name);
            }
            if kind == "variable_declarator" {
                continue;
            }
        }
        if language == Language::Python
            && matches!(
                kind,
                "assignment" | "augmented_assignment" | "for_statement"
            )
        {
            if let Some(left) = node.child_by_field_name("left") {
                seeds.push(left);
            }
        }
        if language == Language::Python && kind == "as_pattern_target" {
            seeds.push(node);
        }
        if matches!(language, Language::TypeScript | Language::JavaScript)
            && kind == "assignment_expression"
        {
            if let Some(left) = node.child_by_field_name("left") {
                seeds.push(left);
            }
        }
        if node.parent().is_some() && bodies.contains(&kind) {
            continue;
        }
        for index in (0..node.child_count()).rev() {
            if let Some(child) = node.child(index) {
                pending.push(child);
            }
        }
    }
    for seed in seeds {
        let mut stack = vec![seed];
        while let Some(node) = stack.pop() {
            let text = text_of(source, node.start_byte(), node.end_byte());
            // Anonymous leaves are keywords and punctuation, never names.
            if identifier(node.kind())
                || (node.is_named() && node.child_count() == 0 && is_identifier(text))
            {
                names.insert(text.to_owned());
            }
            if language == Language::Go && node.kind() == "interpreted_string_literal" {
                // `import "a/b/pkg"` binds the last path segment (or more).
                let path = text.trim_matches('"');
                for segment in path.split('/') {
                    names.insert(segment.to_owned());
                    names.insert(segment.replace(['-', '.'], "_"));
                }
            }
            for index in (0..node.child_count()).rev() {
                if let Some(child) = node.child(index) {
                    stack.push(child);
                }
            }
        }
    }
    if language == Language::Go {
        // The blank identifier never binds a name.
        names.remove("_");
    }
    (names, glob)
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

/// Language-agnostic 4-tier fingerprints for JS/TS/Go/Rust functions so
/// `get_duplication_metrics` and `find_duplicates` cover every parsed function
/// without dropping polyglot code into `parse_skips`.
pub(crate) fn polyglot_fingerprints(
    source: &str,
    span: &crate::index::Interval,
    language: Language,
    shape: &str,
    function: &FunctionIr,
) -> Option<[String; 4]> {
    let text = source.get(span.0 as usize..span.1 as usize)?;
    let tokens = canonical_tokens(text, language)?;
    let tag = match language {
        Language::TypeScript => "ts",
        Language::JavaScript => "js",
        Language::Go => "go",
        Language::Rust => "rs",
        Language::Python => "py",
        Language::C | Language::Cpp => return None,
    };
    let tier0 = format!("{tag}:0:{}", crate::digest(&tokens));
    let mut alpha = BTreeMap::<&str, String>::new();
    let mut next_id = 0usize;
    let renamed: Vec<String> = tokens
        .iter()
        .map(|tok| {
            if is_identifier(tok) && !is_language_keyword(tok, language) {
                if let Some(mapped) = alpha.get(tok.as_str()) {
                    mapped.clone()
                } else {
                    let mapped = format!("${next_id}");
                    next_id += 1;
                    alpha.insert(tok.as_str(), mapped.clone());
                    mapped
                }
            } else {
                tok.clone()
            }
        })
        .collect();
    let tier1 = format!("{tag}:1:{}", crate::digest(&renamed));
    let tier2 = format!("{tag}:2:{shape}");
    let families: Vec<u8> = function
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter_map(|inst| match family(&inst.opcode) {
            Family::Ignored => None,
            Family::Branch => Some(1),
            Family::Return => Some(2),
            Family::Raise => Some(3),
            Family::Call => Some(4),
            Family::Arith => Some(5),
            Family::Compare => Some(6),
            Family::Boolean => Some(7),
            Family::Subscript => Some(8),
            Family::Member => Some(9),
            Family::Literal => Some(10),
            Family::Collection => Some(11),
            Family::Iteration => Some(12),
            Family::Other => Some(13),
        })
        .collect();
    let tier3 = format!(
        "{tag}:3:{}",
        crate::digest(&(families, function.cfg.len() as u32))
    );
    Some([tier0, tier1, tier2, tier3])
}

fn is_language_keyword(token: &str, language: Language) -> bool {
    match language {
        Language::Python => matches!(
            token,
            "False"
                | "None"
                | "True"
                | "and"
                | "as"
                | "assert"
                | "async"
                | "await"
                | "break"
                | "class"
                | "continue"
                | "def"
                | "del"
                | "elif"
                | "else"
                | "except"
                | "finally"
                | "for"
                | "from"
                | "global"
                | "if"
                | "import"
                | "in"
                | "is"
                | "lambda"
                | "nonlocal"
                | "not"
                | "or"
                | "pass"
                | "raise"
                | "return"
                | "try"
                | "while"
                | "with"
                | "yield"
        ),
        Language::TypeScript | Language::JavaScript => matches!(
            token,
            "async"
                | "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "default"
                | "delete"
                | "do"
                | "else"
                | "enum"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "function"
                | "if"
                | "implements"
                | "import"
                | "in"
                | "instanceof"
                | "interface"
                | "let"
                | "new"
                | "null"
                | "of"
                | "return"
                | "static"
                | "super"
                | "switch"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "type"
                | "typeof"
                | "undefined"
                | "var"
                | "void"
                | "while"
                | "yield"
        ),
        Language::Go => matches!(
            token,
            "break"
                | "case"
                | "chan"
                | "const"
                | "continue"
                | "default"
                | "defer"
                | "else"
                | "fallthrough"
                | "for"
                | "func"
                | "go"
                | "goto"
                | "if"
                | "import"
                | "interface"
                | "map"
                | "package"
                | "range"
                | "return"
                | "select"
                | "struct"
                | "switch"
                | "type"
                | "var"
                | "true"
                | "false"
                | "nil"
        ),
        Language::Rust => matches!(
            token,
            "as" | "async"
                | "await"
                | "break"
                | "const"
                | "continue"
                | "crate"
                | "else"
                | "enum"
                | "extern"
                | "false"
                | "fn"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "pub"
                | "ref"
                | "return"
                | "self"
                | "Self"
                | "static"
                | "struct"
                | "super"
                | "trait"
                | "true"
                | "type"
                | "unsafe"
                | "use"
                | "where"
                | "while"
        ),
        Language::C | Language::Cpp => false,
    }
}

/// Extract exact local-name -> `(module, symbol)` bindings from module-level
/// imports so exact-clone certification and interprocedural I/O resolution
/// distinguish identical imports from conflicting local definitions.
pub(crate) fn extract_import_bindings(
    tree: &sci_frontend_ts::Tree,
    source: &str,
    language: Language,
) -> BTreeMap<String, crate::index::ImportBinding> {
    let mut bindings = BTreeMap::new();
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        let kind = node.kind();
        if matches!(
            kind,
            "function_definition"
                | "class_definition"
                | "function_declaration"
                | "method_definition"
                | "method_declaration"
                | "function_item"
                | "impl_item"
        ) {
            continue;
        }
        match (language, kind) {
            (Language::Python, "import_statement") => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    match child.kind() {
                        "aliased_import" => {
                            if let (Some(name), Some(alias)) = (
                                child.child_by_field_name("name"),
                                child.child_by_field_name("alias"),
                            ) {
                                let module = text_of(source, name.start_byte(), name.end_byte())
                                    .trim()
                                    .to_owned();
                                let local = text_of(source, alias.start_byte(), alias.end_byte())
                                    .trim()
                                    .to_owned();
                                bindings.insert(
                                    local,
                                    crate::index::ImportBinding {
                                        module,
                                        symbol: "*".into(),
                                    },
                                );
                            }
                        }
                        "dotted_name" => {
                            let module = text_of(source, child.start_byte(), child.end_byte())
                                .trim()
                                .to_owned();
                            let local = module.split('.').next().unwrap_or(&module).to_owned();
                            bindings.insert(
                                local,
                                crate::index::ImportBinding {
                                    module,
                                    symbol: "*".into(),
                                },
                            );
                        }
                        _ => {}
                    }
                }
                continue;
            }
            (Language::Python, "import_from_statement") => {
                let Some(mod_node) = node.child_by_field_name("module_name") else {
                    continue;
                };
                let module = text_of(source, mod_node.start_byte(), mod_node.end_byte())
                    .trim()
                    .to_owned();
                let mut cursor = node.walk();
                for child in node.children_by_field_name("name", &mut cursor) {
                    match child.kind() {
                        "aliased_import" => {
                            if let (Some(name), Some(alias)) = (
                                child.child_by_field_name("name"),
                                child.child_by_field_name("alias"),
                            ) {
                                let sym = text_of(source, name.start_byte(), name.end_byte())
                                    .trim()
                                    .to_owned();
                                let local = text_of(source, alias.start_byte(), alias.end_byte())
                                    .trim()
                                    .to_owned();
                                bindings.insert(
                                    local,
                                    crate::index::ImportBinding {
                                        module: module.clone(),
                                        symbol: sym,
                                    },
                                );
                            }
                        }
                        "dotted_name" => {
                            let sym = text_of(source, child.start_byte(), child.end_byte())
                                .trim()
                                .to_owned();
                            bindings.insert(
                                sym.clone(),
                                crate::index::ImportBinding {
                                    module: module.clone(),
                                    symbol: sym,
                                },
                            );
                        }
                        _ => {}
                    }
                }
                continue;
            }
            (Language::TypeScript | Language::JavaScript, "import_statement") => {
                let Some(src_node) = node.child_by_field_name("source") else {
                    continue;
                };
                let module = text_of(source, src_node.start_byte(), src_node.end_byte())
                    .trim()
                    .trim_matches(['"', '\''])
                    .to_owned();
                let mut inner = vec![node];
                while let Some(cur) = inner.pop() {
                    match cur.kind() {
                        "import_specifier" => {
                            let name = cur.child_by_field_name("name");
                            let alias = cur.child_by_field_name("alias");
                            if let Some(n) = name {
                                let sym = text_of(source, n.start_byte(), n.end_byte())
                                    .trim()
                                    .to_owned();
                                let local = alias
                                    .map(|a| {
                                        text_of(source, a.start_byte(), a.end_byte())
                                            .trim()
                                            .to_owned()
                                    })
                                    .unwrap_or_else(|| sym.clone());
                                bindings.insert(
                                    local,
                                    crate::index::ImportBinding {
                                        module: module.clone(),
                                        symbol: sym,
                                    },
                                );
                            }
                        }
                        "namespace_import" => {
                            if let Some(id) = cur.named_child(0) {
                                let local = text_of(source, id.start_byte(), id.end_byte())
                                    .trim()
                                    .to_owned();
                                bindings.insert(
                                    local,
                                    crate::index::ImportBinding {
                                        module: module.clone(),
                                        symbol: "*".into(),
                                    },
                                );
                            }
                        }
                        "import_clause" => {
                            for i in 0..cur.named_child_count() {
                                if let Some(ch) = cur.named_child(i) {
                                    if ch.kind() == "identifier" {
                                        let local = text_of(source, ch.start_byte(), ch.end_byte())
                                            .trim()
                                            .to_owned();
                                        bindings.insert(
                                            local,
                                            crate::index::ImportBinding {
                                                module: module.clone(),
                                                symbol: "default".into(),
                                            },
                                        );
                                    } else {
                                        inner.push(ch);
                                    }
                                }
                            }
                        }
                        _ => {
                            for i in 0..cur.named_child_count() {
                                if let Some(ch) = cur.named_child(i) {
                                    if ch.kind() != "string" {
                                        inner.push(ch);
                                    }
                                }
                            }
                        }
                    }
                }
                continue;
            }
            (Language::Go, "import_spec") => {
                let Some(path_node) = node.child_by_field_name("path") else {
                    continue;
                };
                let module = text_of(source, path_node.start_byte(), path_node.end_byte())
                    .trim()
                    .trim_matches(['"', '`'])
                    .to_owned();
                let local = node
                    .child_by_field_name("name")
                    .map(|n| {
                        text_of(source, n.start_byte(), n.end_byte())
                            .trim()
                            .to_owned()
                    })
                    .unwrap_or_else(|| {
                        module
                            .rsplit('/')
                            .next()
                            .unwrap_or(&module)
                            .replace(['-', '.'], "_")
                    });
                if local != "_" && local != "." {
                    bindings.insert(
                        local,
                        crate::index::ImportBinding {
                            module,
                            symbol: "*".into(),
                        },
                    );
                }
                continue;
            }
            (Language::Rust, "use_declaration") => {
                let mut uses = Vec::new();
                if let Some(arg) = node.child_by_field_name("argument") {
                    uses.push((arg, String::new()));
                }
                while let Some((cur, prefix)) = uses.pop() {
                    match cur.kind() {
                        "identifier" => {
                            let sym = text_of(source, cur.start_byte(), cur.end_byte())
                                .trim()
                                .to_owned();
                            if sym != "self" {
                                bindings.insert(
                                    sym.clone(),
                                    crate::index::ImportBinding {
                                        module: prefix,
                                        symbol: sym,
                                    },
                                );
                            }
                        }
                        "scoped_identifier" => {
                            let path_part = cur
                                .child_by_field_name("path")
                                .map(|n| text_of(source, n.start_byte(), n.end_byte()).trim())
                                .unwrap_or("");
                            let name_part = cur
                                .child_by_field_name("name")
                                .map(|n| text_of(source, n.start_byte(), n.end_byte()).trim())
                                .unwrap_or("");
                            let module = if prefix.is_empty() {
                                path_part.to_owned()
                            } else if path_part.is_empty() {
                                prefix
                            } else {
                                format!("{prefix}::{path_part}")
                            };
                            if name_part == "self" {
                                let local =
                                    module.rsplit("::").next().unwrap_or(&module).to_owned();
                                bindings.insert(
                                    local,
                                    crate::index::ImportBinding {
                                        module,
                                        symbol: "*".into(),
                                    },
                                );
                            } else if !name_part.is_empty() {
                                bindings.insert(
                                    name_part.to_owned(),
                                    crate::index::ImportBinding {
                                        module,
                                        symbol: name_part.to_owned(),
                                    },
                                );
                            }
                        }
                        "use_as_clause" => {
                            if let (Some(p), Some(a)) = (
                                cur.child_by_field_name("path"),
                                cur.child_by_field_name("alias"),
                            ) {
                                let full = text_of(source, p.start_byte(), p.end_byte()).trim();
                                let local = text_of(source, a.start_byte(), a.end_byte())
                                    .trim()
                                    .to_owned();
                                let (mod_part, sym) = full.rsplit_once("::").unwrap_or(("", full));
                                let module = if prefix.is_empty() {
                                    mod_part.to_owned()
                                } else if mod_part.is_empty() {
                                    prefix
                                } else {
                                    format!("{prefix}::{mod_part}")
                                };
                                bindings.insert(
                                    local,
                                    crate::index::ImportBinding {
                                        module,
                                        symbol: sym.to_owned(),
                                    },
                                );
                            }
                        }
                        "scoped_use_list" => {
                            let path_part = cur
                                .child_by_field_name("path")
                                .map(|n| text_of(source, n.start_byte(), n.end_byte()).trim())
                                .unwrap_or("");
                            let new_prefix = if prefix.is_empty() {
                                path_part.to_owned()
                            } else if path_part.is_empty() {
                                prefix
                            } else {
                                format!("{prefix}::{path_part}")
                            };
                            if let Some(list) = cur.child_by_field_name("list") {
                                for i in 0..list.named_child_count() {
                                    if let Some(item) = list.named_child(i) {
                                        if item.kind() == "self" {
                                            let local = new_prefix
                                                .rsplit("::")
                                                .next()
                                                .unwrap_or(&new_prefix)
                                                .to_owned();
                                            bindings.insert(
                                                local,
                                                crate::index::ImportBinding {
                                                    module: new_prefix.clone(),
                                                    symbol: "*".into(),
                                                },
                                            );
                                        } else {
                                            uses.push((item, new_prefix.clone()));
                                        }
                                    }
                                }
                            }
                        }
                        "use_list" => {
                            for i in 0..cur.named_child_count() {
                                if let Some(item) = cur.named_child(i) {
                                    uses.push((item, prefix.clone()));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                continue;
            }
            _ => {}
        }
        for i in (0..node.child_count()).rev() {
            if let Some(child) = node.child(i) {
                stack.push(child);
            }
        }
    }
    bindings
}

/// Identifiers of a function text in name position (not a member after `.`
/// or `?.`, not a path segment after `::`), from canonical tokens.
pub(crate) fn referenced_names(tokens: &[String]) -> BTreeSet<&str> {
    let mut out = BTreeSet::new();
    for (index, token) in tokens.iter().enumerate() {
        if !is_identifier(token) {
            continue;
        }
        let previous = index.checked_sub(1).map(|i| tokens[i].as_str());
        let before = index.checked_sub(2).map(|i| tokens[i].as_str());
        let member = previous == Some(".") || (previous == Some(":") && before == Some(":"));
        if !member {
            out.insert(token.as_str());
        }
    }
    out
}

/// Tokens whose meaning depends on the defining module or on reflection, so
/// two textually identical definitions may behave differently.
pub(crate) fn module_sensitive(token: &str) -> bool {
    matches!(
        token,
        "global"
            | "nonlocal"
            | "globals"
            | "locals"
            | "vars"
            | "eval"
            | "exec"
            | "__import__"
            | "__name__"
            | "__file__"
            | "__module__"
            | "__qualname__"
            | "__spec__"
            | "__package__"
            | "__dirname"
            | "__filename"
            | "require"
            | "module"
            | "exports"
            | "import"
            | "file"
            | "line"
            | "column"
            | "module_path"
            | "include"
            | "include_str"
            | "include_bytes"
            | "Caller"
            | "super"
            | "crate"
            | "self"
            | "Self"
    )
}

#[cfg(test)]
mod declaration_tests {
    use super::*;

    fn declared(path: &str, source: &str) -> (BTreeSet<String>, bool) {
        let lowered = lower(path, source);
        (lowered.declared, lowered.glob_import)
    }

    #[test]
    fn rust_use_trees_bind_last_segments_and_aliases() {
        let (names, glob) = declared(
            "a.rs",
            "use std::collections::HashMap;\nuse std::{env, ffi::OsString as Os};\nuse crate::io::{self, Read};\nfn f() {}\n",
        );
        assert!(!glob);
        for name in ["HashMap", "env", "Os", "io", "Read", "f"] {
            assert!(names.contains(name), "{name} in {names:?}");
        }
        for name in [
            "std",
            "collections",
            "ffi",
            "OsString",
            "crate",
            "as",
            "use",
        ] {
            assert!(!names.contains(name), "{name} in {names:?}");
        }
        assert!(declared("b.rs", "use std::io::*;\n").1);
    }

    #[test]
    fn go_specs_bind_only_their_names() {
        let (names, _) = declared(
            "a.go",
            "package p\n\nimport (\n\t\"strings\"\n\tfm \"fmt\"\n)\n\nvar _ = strings.ToUpper\nvar table = map[string]func() int{}\nconst limit, other = 1, 2\n\nfunc run() {}\n",
        );
        for name in ["strings", "fm", "table", "limit", "other", "run"] {
            assert!(names.contains(name), "{name} in {names:?}");
        }
        for name in ["_", "map", "func", "int", "ToUpper", "string"] {
            assert!(!names.contains(name), "{name} in {names:?}");
        }
    }
}
