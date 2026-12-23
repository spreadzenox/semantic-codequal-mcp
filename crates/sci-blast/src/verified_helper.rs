//! Policy and proof inputs for extracting a shared helper.

use crate::{Boundary, Location};
use sci_ir::{ModuleIr, Span};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedHelper {
    pub source: String,
    pub calls: [String; 2],
    pub witnesses: [String; 2],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FactorizablePolicy {
    pub min_logic_lines: usize,
    pub min_branches: usize,
    pub excluded_segments: Vec<String>,
}

const EXCLUDED: [&str; 7] = [
    "examples",
    "samples",
    "demos",
    "fixtures",
    "migrations",
    "vendor",
    "generated",
];

impl Default for FactorizablePolicy {
    fn default() -> Self {
        Self {
            min_logic_lines: 8,
            min_branches: 6,
            excluded_segments: EXCLUDED.map(String::from).into(),
        }
    }
}

/// All paired fields use left, right order. Counts alone never certify a helper.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FactorizableCandidate {
    pub left: Location,
    pub right: Location,
    pub logic_lines: [usize; 2],
    pub branches: [usize; 2],
    pub boundaries: [Boundary; 2],
}

/// Apply the default exclusions to a lexically normalized repository path.
pub fn is_excluded_path(path: &str) -> bool {
    let mut segments = Vec::new();
    for segment in path.split(['/', '\\']) {
        match segment {
            "" | "." => continue,
            ".." => {
                segments.pop();
            }
            _ => segments.push(segment),
        }
    }
    segments.iter().any(|segment| {
        EXCLUDED
            .iter()
            .any(|excluded| segment.eq_ignore_ascii_case(excluded))
    })
}

use crate::{factor, ExitKind, Ineligibility, Pair, View};
use sci_frontend_py::PythonFrontend;
use sci_ir::{AliasKind, EffectMask, Knowledge};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use tree_sitter::Node;

fn children(n: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (0..n.child_count()).filter_map(move |i| n.child(i))
}

fn logic(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "binary_operator"
            | "boolean_operator"
            | "unary_operator"
            | "comparison_operator"
            | "not_operator"
            | "conditional_expression"
            | "call"
            | "subscript"
            | "attribute"
            | "named_expression"
            | "list_comprehension"
            | "set_comprehension"
            | "dictionary_comprehension"
            | "generator_expression"
            | "await"
            | "yield"
    )
}

pub fn count_logic_lines_and_branches(source: &str, span: &Span) -> (usize, usize) {
    if crate::source_slice(source, span).is_none() {
        return (0, 0);
    }
    let parsed = PythonFrontend::new().parse("logic.py", source);
    let mut lines = BTreeSet::new();
    let mut branches = 0;
    let mut pending = vec![parsed.tree().root_node()];
    while let Some(n) = pending.pop() {
        let start = n.start_byte() as u64;
        if start >= span.end || n.end_byte() as u64 <= span.start {
            continue;
        }
        match n.kind() {
            "comment"
            | "string"
            | "concatenated_string"
            | "import_statement"
            | "import_from_statement"
            | "future_import_statement"
            | "type"
            | "parameters"
            | "ERROR" => continue,
            "assignment" if n.child_by_field_name("right").is_none() => continue,
            _ => {}
        }
        let branch = matches!(
            n.kind(),
            "if_statement"
                | "elif_clause"
                | "for_statement"
                | "for_in_clause"
                | "while_statement"
                | "try_statement"
                | "except_clause"
                | "except_group_clause"
                | "match_statement"
                | "case_clause"
                | "conditional_expression"
                | "if_clause"
                | "boolean_operator"
        ) || n.kind() == "lambda" && n.child_by_field_name("body").is_some_and(logic);
        let operation = branch
            || logic(n)
            || matches!(
                n.kind(),
                "assignment"
                    | "augmented_assignment"
                    | "return_statement"
                    | "raise_statement"
                    | "assert_statement"
                    | "break_statement"
                    | "continue_statement"
                    | "delete_statement"
                    | "with_statement"
            );
        if operation && start >= span.start {
            lines.insert(n.start_position().row);
            branches += usize::from(branch);
        }
        pending.extend(children(n).filter(Node::is_named));
    }
    (lines.len(), branches)
}

fn text<'a>(n: Node<'_>, src: &'a str) -> &'a str {
    &src[n.byte_range()]
}

struct Region<'a> {
    range: Range<usize>,
    indent: &'a str,
    whole: bool,
    shape: Vec<String>,
    leaves: Vec<Node<'a>>,
}

// Include block structure in the signature. A leaf-only comparison could
// silently move a statement into or out of a conditional.
fn flatten<'a>(n: Node<'a>, shape: &mut Vec<String>, leaves: &mut Vec<Node<'a>>) -> Option<()> {
    if matches!(
        n.kind(),
        "function_definition"
            | "class_definition"
            | "lambda"
            | "global_statement"
            | "nonlocal_statement"
            | "call"
            | "attribute"
            | "subscript"
            | "string"
            | "concatenated_string"
            | "type"
            | "await"
            | "yield"
            | "named_expression"
            | "list"
            | "set"
            | "dictionary"
            | "tuple"
            | "for_statement"
            | "while_statement"
            | "try_statement"
            | "with_statement"
            | "match_statement"
            | "delete_statement"
            | "augmented_assignment"
            | "import_statement"
            | "import_from_statement"
            | "raise_statement"
            | "assert_statement"
            | "break_statement"
            | "continue_statement"
            | "decorator"
    ) {
        return None;
    }
    if n.kind() == "assignment"
        && (n.child_by_field_name("left")?.kind() != "identifier"
            || n.child_by_field_name("right")?.kind() == "assignment")
    {
        return None;
    }
    shape.push(n.kind().to_owned());
    if n.child_count() == 0 {
        leaves.push(n);
    }
    for child in children(n) {
        flatten(child, shape, leaves)?;
    }
    shape.push(String::new());
    Some(())
}

fn region<'a>(root: Node<'a>, src: &'a str, view: &View<'_>, loc: &Location) -> Option<Region<'a>> {
    let span = &view.ir.span;
    let fun = children(root).find(|n| {
        n.kind() == "function_definition"
            && n.start_byte() == span.start as usize
            && n.end_byte() == span.end as usize
    })?;
    if children(fun).any(|n| n.kind() == "async") {
        return None;
    }
    let body = fun.child_by_field_name("body")?;
    let whole = span == &loc.span;
    if whole {
        let last = body.named_child(body.named_child_count().checked_sub(1)?)?;
        if last.kind() != "return_statement" {
            return None;
        }
        let mut todo = vec![body];
        while let Some(node) = todo.pop() {
            if node.kind() == "return_statement" && node != last {
                return None;
            }
            todo.extend(children(node).filter(Node::is_named));
        }
    }
    let range = if whole {
        body.byte_range()
    } else {
        loc.span.start as usize..loc.span.end as usize
    };
    let nodes: Vec<_> = children(body)
        .filter(|n| n.start_byte() >= range.start && n.end_byte() <= range.end)
        .collect();
    if nodes.first()?.start_byte() != range.start || nodes.last()?.end_byte() != range.end {
        return None;
    }
    let indent = src[..range.start].rsplit('\n').next()?;
    if indent.is_empty()
        || !indent.bytes().all(|b| b == b' ')
        || !src[range.end..].split('\n').next()?.trim().is_empty()
    {
        return None;
    }
    let mut shape = Vec::new();
    let mut leaves = Vec::new();
    for n in nodes {
        flatten(n, &mut shape, &mut leaves)?;
    }
    Some(Region {
        range,
        indent,
        whole,
        shape,
        leaves,
    })
}

fn safe(view: &View<'_>, loc: &Location, b: &Boundary) -> bool {
    if !b.liveness_complete
        || b.entries.len() != 1
        || b.exits.len() != 1
        || b.effects != EffectMask::NONE
        || b.aliases.iter().any(|a| {
            !matches!(
                a.fact,
                Knowledge::Exact(AliasKind::Must | AliasKind::Disjoint)
            )
        })
    {
        return false;
    }
    let exit = &b.exits[0];
    if !matches!(exit.kind, ExitKind::Normal | ExitKind::Return)
        || exit.pending_transfer.is_some()
        || exit.guard.is_some()
        || exit.live_out.len() > 2
    {
        return false;
    }
    view.insts[loc.ordinals.clone()].iter().all(|i| {
        i.mutations.is_empty()
            && i.allocation.is_none()
            && i.effects == EffectMask::NONE
            && (matches!(
                i.opcode.as_str(),
                "py.literal"
                    | "py.bind_local"
                    | "py.truth"
                    | "py.branch"
                    | "py.jump"
                    | "py.return"
                    | "py.pass"
                    | "phi"
                    | "py.not_operator"
                    | "py.comparison_operator"
            ) || i.opcode.starts_with("py.operator."))
    })
}

fn verify_boundaries(views: &[View<'_>; 2], c: &FactorizableCandidate, same: bool) -> Option<()> {
    let [a, b] = views;
    let fragment = |i: usize| {
        let l = [&c.left, &c.right][i];
        factor::Fragment {
            span: &l.span,
            range: l.ordinals.clone(),
            safe_boundary: crate::boundary(&views[i], &l.span, &l.ordinals).0,
        }
    };
    if c.left.ordinals.len() != c.right.ordinals.len() {
        return None;
    }
    let points: Vec<_> = c
        .left
        .ordinals
        .clone()
        .zip(c.right.ordinals.clone())
        .collect();
    if points
        .iter()
        .any(|&(i, j)| a.insts[i].opcode != b.insts[j].opcode)
    {
        return None;
    }
    let f = factor::evaluate(
        &Pair {
            left: a,
            right: b,
            intra: same && a.ir.id == b.ir.id,
        },
        fragment(0),
        fragment(1),
        None,
        &points,
        same,
        false,
    );
    if [f.left, f.right] != c.boundaries
        || !safe(a, &c.left, &c.boundaries[0])
        || !safe(b, &c.right, &c.boundaries[1])
    {
        return None;
    }
    // The older preview disallows terminal returns and tuple outputs.
    // These are the only two exclusions discharged by explicit replay.
    if f.reasons.iter().any(|r| {
        !matches!(
            r,
            Ineligibility::NonLocalExit | Ineligibility::TooManyOutputs
        )
    }) {
        return None;
    }
    let [x, y] = &c.boundaries;
    if x.exits[0].kind != y.exits[0].kind {
        return None;
    }
    Some(())
}

// A live value must name a unique binding, including at a phi join.
fn binding(view: &View<'_>, id: u32, src: &str) -> Option<String> {
    let mut pending = vec![id];
    let mut names = BTreeSet::new();
    let mut visited = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }
        let inst = view.insts[*view.definitions.get(&id)?];
        match inst.opcode.as_str() {
            "py.bind_local" => {
                names.insert(crate::source_slice(src, &inst.span)?.to_string());
            }
            "phi" => pending.extend(inst.phi_inputs.iter().map(|p| p.value)),
            _ => return None,
        }
    }
    if names.len() != 1 {
        return None;
    }
    names.pop_first()
}

fn fresh(src: [&str; 2], prefix: &str) -> String {
    (1..)
        .map(|i| format!("{prefix}_{i}"))
        .find(|s| src.iter().all(|v| !v.contains(s)))
        .unwrap()
}

#[derive(Default)]
struct Plan {
    params: Vec<String>,
    args: [Vec<String>; 2],
    outputs: [Vec<String>; 2],
    rename: BTreeMap<String, String>,
    body: String,
}

fn plan(
    views: &[View<'_>; 2],
    regions: &[Region<'_>; 2],
    src: [&str; 2],
    c: &FactorizableCandidate,
) -> Option<Plan> {
    let [a, b] = regions;
    if a.whole != b.whole || a.shape != b.shape {
        return None;
    }
    let mut p = Plan {
        body: src[0][a.range.clone()].to_owned(),
        ..Plan::default()
    };
    let names = |i: usize, ids: &[u32]| {
        ids.iter()
            .map(|&v| binding(&views[i], v, src[i]))
            .collect::<Option<Vec<_>>>()
    };
    let mut inputs = [BTreeSet::new(), BTreeSet::new()];
    let terminal = c.boundaries[0].exits[0].kind == ExitKind::Return;
    for i in 0..2 {
        let bd = &c.boundaries[i];
        inputs[i].extend(names(i, &bd.live_in)?);
        if inputs[i].len() != bd.live_in.len() {
            return None;
        }
        if !terminal {
            p.outputs[i] = names(i, &bd.exits[0].live_out)?;
            if p.outputs[i].is_empty()
                || p.outputs[i].iter().collect::<BTreeSet<_>>().len() != p.outputs[i].len()
            {
                return None;
            }
        }
    }
    let mut edits = Vec::new();
    let mut reverse = BTreeMap::new();
    let mut serial = 0;
    let mut holes = BTreeMap::new();
    for (&l, &r) in a.leaves.iter().zip(&b.leaves) {
        let (x, y) = (text(l, src[0]), text(r, src[1]));
        if !a.whole && x != y {
            return None;
        }
        if l.kind() == "identifier" {
            if p.rename.insert(x.into(), y.into()).is_some_and(|s| s != y)
                || reverse.insert(y, x).is_some_and(|s| s != x)
            {
                return None;
            }
            if inputs[0].remove(x) {
                if !inputs[1].remove(y) {
                    return None;
                }
                p.params.push(x.into());
                p.args[0].push(x.into());
                p.args[1].push(y.into());
            }
        } else if x != y {
            // Only atomic immutable constants may move to the caller.
            if !matches!(l.kind(), "integer" | "float") {
                return None;
            }
            let name = holes.entry((x, y)).or_insert_with(|| {
                let name = loop {
                    serial += 1;
                    let name = format!("constant_{serial}");
                    if !src.iter().any(|s| s.contains(&name)) {
                        break name;
                    }
                };
                p.params.push(name.clone());
                p.args[0].push(x.into());
                p.args[1].push(y.into());
                name
            });
            edits.push((
                l.start_byte() - a.range.start..l.end_byte() - a.range.start,
                name.clone(),
            ));
        }
    }
    if inputs.iter().any(|s| !s.is_empty())
        || p.outputs[0]
            .iter()
            .map(|x| p.rename.get(x))
            .ne(p.outputs[1].iter().map(Some))
    {
        return None;
    }
    for (range, name) in edits.into_iter().rev() {
        p.body.replace_range(range, &name);
    }
    Some(p)
}

// Parse the emitted call, including the tuple assignment (if present),
// and substitute its actual arguments into the parsed helper. Reuse
// caller trivia only after checking every CST node and block boundary.
fn replay(
    i: usize,
    path: &str,
    src: &str,
    region: &Region<'_>,
    p: &Plan,
    helper: &str,
    statement: (Node<'_>, &str),
) -> Option<String> {
    let mut parser = PythonFrontend::new();
    let parsed = parser.parse(path, helper);
    let fun = parsed.tree().root_node().named_child(0)?;
    let params = fun.child_by_field_name("parameters")?;
    let formals: Vec<_> = children(params)
        .filter(Node::is_named)
        .map(|n| text(n, helper))
        .collect();
    if formals != p.params {
        return None;
    }
    let body = fun.child_by_field_name("body")?;
    let mut nodes: Vec<_> = children(body).collect();
    let (stmt, caller) = statement;
    let call = text(stmt, caller);
    let invocation = if p.outputs[i].is_empty() {
        if stmt.kind() != "return_statement" {
            return None;
        }
        stmt.named_child(0)?
    } else {
        let ret = nodes.pop()?;
        if ret.kind() != "return_statement"
            || text(ret, helper) != format!("return {}", p.outputs[0].join(", "))
        {
            return None;
        }
        let assign = stmt.named_child(0)?;
        if text(assign.child_by_field_name("left")?, caller) != p.outputs[i].join(", ") {
            return None;
        }
        assign.child_by_field_name("right")?
    };
    if invocation.kind() != "call"
        || text(invocation.child_by_field_name("function")?, caller)
            != text(fun.child_by_field_name("name")?, helper)
    {
        return None;
    }
    let args: Vec<_> = children(invocation.child_by_field_name("arguments")?)
        .filter(Node::is_named)
        .map(|n| text(n, caller))
        .collect();
    if args.len() != formals.len() {
        return None;
    }
    let substitutions: BTreeMap<_, _> = formals.into_iter().zip(args).collect();
    let mut shape = Vec::new();
    let mut leaves = Vec::new();
    for n in nodes {
        flatten(n, &mut shape, &mut leaves)?;
    }
    if leaves.len() != region.leaves.len() {
        return None;
    }
    let mut restored = String::new();
    let mut cursor = 0;
    for (orig, n) in region.leaves.iter().zip(leaves) {
        let token = text(n, helper);
        let value = if n.kind() == "identifier" {
            if let Some(value) = substitutions.get(token) {
                *value
            } else if i == 1 {
                p.rename.get(token)?.as_str()
            } else {
                token
            }
        } else {
            token
        };
        if value != text(*orig, src) {
            return None;
        }
        restored.push_str(&src[cursor..orig.start_byte()]);
        restored.push_str(value);
        cursor = orig.end_byte();
    }
    restored.push_str(&src[cursor..]);
    let normalize = |s: &mut Vec<String>| {
        for k in s {
            if matches!(k.as_str(), "integer" | "float") {
                *k = "identifier".into();
            }
        }
    };
    let mut original_shape = region.shape.clone();
    normalize(&mut original_shape);
    normalize(&mut shape);
    if shape != original_shape {
        return None;
    }
    let inlined = parser.parse(path, restored);
    let original = parser.parse(path, src).lower();
    if inlined.tree().root_node().has_error() || inlined.lower() != original {
        return None;
    }
    let proof = serde_json::to_vec(&(
        "verified-helper/1",
        original,
        region.range.clone(),
        helper,
        call,
    ))
    .ok()?;
    Some(blake3::hash(&proof).to_hex().to_string())
}

fn excluded(path: &str, policy: &FactorizablePolicy) -> bool {
    let mut parts = Vec::new();
    for s in path.split(['/', '\\']) {
        match s {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return true;
                }
            }
            _ => parts.push(s),
        }
    }
    is_excluded_path(path)
        || parts.iter().any(|s| {
            policy
                .excluded_segments
                .iter()
                .any(|x| s.eq_ignore_ascii_case(x))
        })
}

/// Sources are full file contents for the left and right locations respectively.
/// Require independent, unconditional witnesses for both replacements.
pub fn synthesize_verified_helper(
    module: &ModuleIr,
    sources: [&str; 2],
    candidate: &FactorizableCandidate,
    policy: &FactorizablePolicy,
) -> Option<VerifiedHelper> {
    synthesize_pair([module; 2], sources, candidate, policy)
}

/// File and function IDs are local to each original module. Never renumber IR.
pub fn synthesize_pair(
    modules: [&ModuleIr; 2],
    sources: [&str; 2],
    candidate: &FactorizableCandidate,
    policy: &FactorizablePolicy,
) -> Option<VerifiedHelper> {
    let loc = [&candidate.left, &candidate.right];
    let paths = modules.map(|m| m.files.first().map(|f| &f.path));
    let same = paths[0] == paths[1];
    if same && (sources[0] != sources[1] || crate::overlaps(&loc[0].span, &loc[1].span)) {
        return None;
    }
    let mut parser = PythonFrontend::new();
    let mut parsed = Vec::new();
    let mut paths = Vec::new();
    let mut all_views = Vec::new();
    for i in 0..2 {
        let module = modules[i];
        module.validate().ok()?;
        if module.language != sci_ir::Language::Python || module.files.len() != 1 {
            return None;
        }
        let l = loc[i];
        let src = sources[i];
        let file = module.files.iter().find(|f| f.id == l.span.file)?;
        if excluded(&file.path, policy)
            || file.digest != blake3::hash(src.as_bytes()).to_hex().as_str()
        {
            return None;
        }
        let ir = module
            .functions
            .iter()
            .find(|f| f.id == l.function && f.span.contains(&l.span))?;
        let tree = parser.parse(&file.path, src);
        if tree.tree().root_node().has_error() {
            return None;
        }
        let lowered = tree.lower();
        // Require an exact frontend snapshot. Remapped IDs would need
        // an independent provenance mapping before certification.
        let original = lowered
            .functions
            .iter()
            .find(|f| f.id != 0 && f.span.start == ir.span.start && f.span.end == ir.span.end)?;
        if original != ir {
            return None;
        }
        let view = View::new(ir);
        if l.ordinals != crate::selection(&view, &l.span) || l.ordinals.is_empty() {
            return None;
        }
        let (lines, branches) = count_logic_lines_and_branches(src, &l.span);
        if lines < policy.min_logic_lines.max(8)
            || branches < policy.min_branches.max(6)
            || candidate.logic_lines[i] != lines
            || candidate.branches[i] != branches
        {
            return None;
        }
        all_views.push(view);
        parsed.push(tree);
        paths.push(file.path.as_str());
    }
    let views: [View<'_>; 2] = all_views.try_into().ok()?;
    verify_boundaries(&views, candidate, same)?;
    let get = |i: usize| region(parsed[i].tree().root_node(), sources[i], &views[i], loc[i]);
    let regions = [get(0)?, get(1)?];
    let p = plan(&views, &regions, sources, candidate)?;
    let name = fresh(sources, "shared");
    let indent = regions[0].indent;
    let mut source = format!("def {name}({}):\n{indent}{}\n", p.params.join(", "), p.body);
    if !p.outputs[0].is_empty() {
        source.push_str(&format!("{indent}return {}\n", p.outputs[0].join(", ")));
    }
    let calls = std::array::from_fn(|i| {
        let prefix = if p.outputs[i].is_empty() {
            "return ".to_string()
        } else {
            format!("{} = ", p.outputs[i].join(", "))
        };
        format!("{prefix}{name}({})", p.args[i].join(", "))
    });
    // Insert before either caller. Appending at EOF could leave a
    // top-level call between the definitions unable to resolve the name.
    let definition = format!("{source}\n");
    let mut witnesses = Vec::new();
    for i in 0..2 {
        let mut modified = sources[i].to_owned();
        let mut edits = vec![i];
        if same {
            edits.push(1 - i);
        }
        let at = edits
            .iter()
            .map(|&j| views[j].ir.span.start as usize)
            .min()?;
        edits.sort_by_key(|&j| std::cmp::Reverse(regions[j].range.start));
        for j in edits {
            modified.replace_range(regions[j].range.clone(), &calls[j]);
        }
        modified.insert_str(at, &definition);
        let rewritten = parser.parse(paths[i], modified);
        let root = rewritten.tree().root_node();
        if root.has_error() {
            return None;
        }
        rewritten.lower().validate().ok()?;
        let mut start = regions[i].range.start + definition.len();
        if same && regions[1 - i].range.start < regions[i].range.start {
            start = start - regions[1 - i].range.len() + calls[1 - i].len();
        }
        let stmt = root.named_descendant_for_byte_range(start, start + calls[i].len())?;
        if text(stmt, rewritten.source()) != calls[i] {
            return None;
        }
        let stmt = if stmt.kind() == "assignment" {
            stmt.parent()?
        } else {
            stmt
        };
        witnesses.push(replay(
            i,
            paths[i],
            sources[i],
            &regions[i],
            &p,
            &source,
            (stmt, rewritten.source()),
        )?);
    }
    Some(VerifiedHelper {
        source,
        calls,
        witnesses: witnesses.try_into().ok()?,
    })
}
/// Whole-function extraction never splices a loop or exception edge. Validate
/// the closed local grammar separately from the fragment verifier. In
/// particular a local lambda is acceptable only as a direct, immutable callee.
fn closed_body<'a>(body: Node<'a>, src: &'a str, params: &[&'a str]) -> Option<Vec<usize>> {
    let mut locals = BTreeSet::new();
    let mut scalars = BTreeSet::new();
    let mut lambdas = BTreeMap::new();
    let mut inputs = Vec::new();
    let mut stack = vec![body];
    let last = body.named_child(body.named_child_count().checked_sub(1)?)?;
    if last.kind() != "return_statement" {
        return None;
    }
    while let Some(n) = stack.pop() {
        match n.kind() {
            "block"
            | "expression_statement"
            | "if_statement"
            | "elif_clause"
            | "else_clause"
            | "try_statement"
            | "except_clause"
            | "conditional_expression"
            | "parenthesized_expression"
            | "comparison_operator"
            | "binary_operator"
            | "unary_operator"
            | "boolean_operator"
            | "not_operator"
            | "integer"
            | "true"
            | "false"
            | "argument_list" => (),
            "return_statement" if n == last => (),
            "tuple" | "expression_list" if n.parent()? == last && n.named_child_count() == 2 => (),
            "assignment" | "for_statement" | "augmented_assignment" => {
                let lhs = n.child_by_field_name("left")?;
                let name = text(lhs, src);
                if lhs.kind() != "identifier"
                    || params.contains(&name)
                    || lambdas.contains_key(name)
                {
                    return None;
                }
                let mut rhs = n.child_by_field_name("right")?;
                while rhs.kind() == "parenthesized_expression" {
                    rhs = rhs.named_child(0)?;
                }
                match n.kind() {
                    "for_statement" => {
                        if n.child_by_field_name("alternative").is_some() {
                            return None;
                        }
                        scalars.remove(name);
                    }
                    "augmented_assignment" if !scalars.contains(name) => return None,
                    "augmented_assignment" => (),
                    _ if rhs.kind() == "lambda" => {
                        if locals.contains(name) || n.parent()?.parent()? != body {
                            return None;
                        }
                        let args = rhs.child_by_field_name("parameters")?;
                        let mut names = BTreeSet::new();
                        for a in children(args).filter(Node::is_named) {
                            if a.kind() != "identifier" || !names.insert(text(a, src)) {
                                return None;
                            }
                        }
                        let mut nodes = vec![rhs.child_by_field_name("body")?];
                        while let Some(x) = nodes.pop() {
                            match x.kind() {
                                "identifier" if names.contains(text(x, src)) => (),
                                "conditional_expression"
                                | "comparison_operator"
                                | "binary_operator"
                                | "unary_operator"
                                | "parenthesized_expression"
                                | "integer" => (),
                                _ => return None,
                            }
                            nodes.extend(children(x).filter(Node::is_named));
                        }
                        lambdas.insert(name, names.len());
                        continue;
                    }
                    _ if matches!(rhs.kind(), "binary_operator" | "integer" | "unary_operator") => {
                        scalars.insert(name);
                    }
                    _ => {
                        scalars.remove(name);
                    }
                }
                locals.insert(name);
                if let Some(b) = n.child_by_field_name("body") {
                    stack.push(b);
                }
                stack.push(rhs);
                continue;
            }
            "call" => {
                let callee = n.child_by_field_name("function")?;
                let args = n.child_by_field_name("arguments")?;
                if callee.kind() != "identifier"
                    || *lambdas.get(text(callee, src))? != args.named_child_count()
                {
                    return None;
                }
                stack.push(args);
                continue;
            }
            "identifier" => {
                let name = text(n, src);
                if let Some(idx) = params.iter().position(|&s| s == name) {
                    if !inputs.contains(&idx) {
                        inputs.push(idx);
                    }
                } else if !locals.contains(name)
                    && !(n.parent()?.kind() == "except_clause"
                        && matches!(name, "ArithmeticError" | "ZeroDivisionError" | "ValueError"))
                {
                    return None;
                }
            }
            _ => return None,
        }
        stack.extend(
            (0..n.named_child_count())
                .rev()
                .filter_map(|i| n.named_child(i)),
        );
    }
    Some(inputs)
}

/// Identity specialization for terminal Python functions, including tuple
/// returns. Both wrappers forward the exact return object. No unpack/repack,
/// loop transformation or exception hoisting is involved.
pub fn verify_identical_functions(
    paths: [&str; 2],
    sources: [&str; 2],
    spans: [&Span; 2],
) -> Option<(VerifiedHelper, [Boundary; 2])> {
    if paths[0] == paths[1] && (sources[0] != sources[1] || crate::overlaps(spans[0], spans[1])) {
        return None;
    }
    let name = fresh(sources, "shared");
    let mut parser = PythonFrontend::new();
    let mut proofs = Vec::new();
    let mut boundaries = Vec::new();
    let mut helpers = Vec::new();
    let mut calls = Vec::new();
    for i in 0..2 {
        let (src, path, span) = (sources[i], paths[i], spans[i]);
        let (lines, branches) = count_logic_lines_and_branches(src, span);
        if excluded(path, &FactorizablePolicy::default()) || lines < 8 || branches < 6 {
            return None;
        }
        let parsed = parser.parse(path, src);
        let root = parsed.tree().root_node();
        if root.has_error() {
            return None;
        }
        // Exception classes may only resolve through the standard builtins.
        if children(root)
            .filter(Node::is_named)
            .any(|n| match n.kind() {
                "comment" => false,
                "function_definition" => n.child_by_field_name("name").is_none_or(|v| {
                    matches!(
                        text(v, src),
                        "ArithmeticError" | "ValueError" | "ZeroDivisionError"
                    )
                }),
                _ => true,
            })
        {
            return None;
        }
        let original = parsed.lower();
        original.validate().ok()?;
        let ir = original
            .functions
            .iter()
            .find(|f| f.id != 0 && f.span == *span)?;
        let fun = children(root).find(|n| {
            n.kind() == "function_definition"
                && n.start_byte() == span.start as usize
                && n.end_byte() == span.end as usize
        })?;
        if children(fun).any(|n| n.kind() == "async") {
            return None;
        }
        let mut params = Vec::new();
        for p in children(fun.child_by_field_name("parameters")?).filter(Node::is_named) {
            if p.kind() != "identifier" || params.contains(&text(p, src)) {
                return None;
            }
            params.push(text(p, src));
        }
        if params.len() != ir.params.len() {
            return None;
        }
        let body = fun.child_by_field_name("body")?;
        let indices = closed_body(body, src, &params)?;
        if ir
            .unknowns
            .iter()
            .any(|u| u.kind == sci_ir::OriginKind::PartialParse)
        {
            return None;
        }
        let arguments = indices
            .iter()
            .map(|&j| params[j])
            .collect::<Vec<_>>()
            .join(", ");
        let indent = src[..body.start_byte()].rsplit('\n').next()?;
        if indent.is_empty() || !indent.bytes().all(|b| b == b' ') {
            return None;
        }
        let helper = format!("def {name}({arguments}):\n{indent}{}\n", text(body, src));
        let call = format!("return {name}({arguments})");
        let mut rewritten = src.to_owned();
        rewritten.replace_range(body.byte_range(), &call);
        rewritten.insert_str(fun.start_byte(), &helper);
        let wrapper = parser.parse(path, &rewritten);
        let root = wrapper.tree().root_node();
        if root.has_error() {
            return None;
        }
        wrapper.lower().validate().ok()?;
        let def = children(root).find(|n| n.start_byte() == fun.start_byte())?;
        let replacement = def.next_named_sibling()?.child_by_field_name("body")?;
        let actual = replacement.named_child(0)?.named_child(0)?;
        if text(replacement, &rewritten) != call
            || text(actual.child_by_field_name("function")?, &rewritten) != name
            || text(actual.child_by_field_name("arguments")?, &rewritten)
                != text(def.child_by_field_name("parameters")?, &rewritten)
        {
            return None;
        }
        let mut restored = rewritten.clone();
        restored.replace_range(
            replacement.byte_range(),
            text(def.child_by_field_name("body")?, &rewritten),
        );
        restored.replace_range(fun.start_byte()..fun.start_byte() + helper.len(), "");
        if restored != src || parser.parse(path, restored).lower() != original {
            return None;
        }
        // A structural identity preserves all exceptional transfers, including
        // dynamic dispatch. Keep those edges and conservative effect masks in
        // the evidence. Only a single normal terminal return is permissible.
        let view = View::new(ir);
        let ordinals = crate::selection(&view, span);
        let fragment = || factor::Fragment {
            span,
            range: ordinals.clone(),
            safe_boundary: crate::boundary(&view, span, &ordinals).0,
        };
        let points: Vec<_> = ordinals.clone().map(|j| (j, j)).collect();
        let mut boundary = factor::evaluate(
            &Pair {
                left: &view,
                right: &view,
                intra: false,
            },
            fragment(),
            fragment(),
            None,
            &points,
            false,
            false,
        )
        .left;
        if !fragment().safe_boundary
            || !boundary.liveness_complete
            || boundary.entries.len() != 1
            || boundary.aliases.iter().any(|a| {
                !matches!(
                    a.fact,
                    Knowledge::Exact(AliasKind::Must | AliasKind::Disjoint)
                )
            })
            || boundary.exits.iter().any(|e| {
                !matches!(e.kind, ExitKind::Return | ExitKind::Raise)
                    || e.pending_transfer.is_some()
            })
            || boundary
                .exits
                .iter()
                .filter(|e| e.kind == ExitKind::Return)
                .count()
                != 1
            || indices
                .iter()
                .any(|&j| !boundary.live_in.contains(&ir.params[j]))
        {
            return None;
        }
        boundary.exits.sort_by_key(|e| e.kind != ExitKind::Return);
        if boundary.exits[0].live_out.len() != 1 || boundary.exits[0].guard.is_some() {
            return None;
        }
        boundaries.push(boundary);
        let proof =
            serde_json::to_vec(&("whole-helper/1", &original, span, &helper, &call)).ok()?;
        proofs.push(blake3::hash(&proof).to_hex().to_string());
        helpers.push(helper);
        calls.push(call);
    }
    if helpers[0] != helpers[1] || boundaries[0] != boundaries[1] {
        return None;
    }
    Some((
        VerifiedHelper {
            source: helpers.pop()?,
            calls: calls.try_into().ok()?,
            witnesses: proofs.try_into().ok()?,
        },
        boundaries.try_into().ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusions_match_normalized_whole_segments() {
        for path in [
            "examples/a.py",
            "src/FIXTURES/b.py",
            "db/migrations/001.py",
            r"src\.\VENDOR\lib.py",
            "./generated//mod.py",
            "samples/a.py",
            "src/../demos/doc.py",
        ] {
            assert!(is_excluded_path(path), "{path}");
        }
        for path in [
            "src/core/engine.py",
            "src/examples_lib/fixtures.py",
            "vendor/../src/a.py",
        ] {
            assert!(!is_excluded_path(path), "{path}");
        }
    }
}
