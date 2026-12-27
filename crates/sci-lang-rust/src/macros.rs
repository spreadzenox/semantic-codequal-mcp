//! Macros. The grammar gives the arguments of a macro as loose tokens. They are
//! parsed again as what they look like (expressions, statements, `key: value`…)
//! by a parser that sees only their bytes, at their own offsets, between a few
//! bytes of made-up context: every node keeps its exact position.
use crate::{
    all, arm_body, block, child, dispatch, elements, item, kids, must, need, path, statements, ty,
    visit, Owner, Tail, TRY,
};
use sci_uast::{flag, ts, Cx, Kind, Op, Role};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

struct State {
    parser: ts::Parser,
    /// The file, with the repetition marks of macro bodies blanked:
    /// `$( f($x); )*` reads as `f($x);`.
    code: Vec<u8>,
    /// Several readings are tried on the same tokens, some of them twice.
    seen: HashMap<(usize, usize, &'static str), Option<ts::Tree>>,
    /// Readings that failed.
    misses: usize,
}

/// Failed readings a file may cost before guessing stops: a macro holding a
/// table of a hundred thousand tokens must not take minutes.
const MAX_MISSES: usize = 5_000;

fn tired() -> bool {
    STATE.with_borrow(|state| state.misses > MAX_MISSES)
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        parser: ts::Parser::new(),
        code: Vec::new(),
        seen: HashMap::new(),
        misses: 0,
    });
}

/// `quote!` and its kin, whose tokens are code to come.
fn quotes(name: &str) -> bool {
    name.starts_with("quote") || name.starts_with("parse_quote")
}

/// Must run once per file, before any macro is read.
pub fn prepare(source: &str, root: ts::Node<'_>) {
    let mut code = source.as_bytes().to_vec();
    if source.contains("$(") || source.contains("quote") {
        let mut stack = vec![(root, false, false)];
        while let Some((node, quoted, members)) = stack.pop() {
            let mut cursor = node.walk();
            let parts: Vec<_> = node.children(&mut cursor).collect();
            let quoted = quoted
                || (node.kind() == "macro_invocation"
                    && node.child_by_field_name("macro").is_some_and(|n| {
                        quotes(last_name(source.get(n.byte_range()).unwrap_or("")))
                    }));
            if quoted && node.kind() == "token_tree" {
                for (i, part) in parts.iter().enumerate() {
                    let Some(next) = parts
                        .get(i + 1)
                        .filter(|n| part.kind() == "#" && n.start_byte() == part.end_byte())
                    else {
                        continue;
                    };
                    if matches!(next.kind(), "identifier" | "self" | "crate") {
                        blank(&mut code, part.byte_range());
                    } else if code.get(next.start_byte()) == Some(&b'(') {
                        // `#( … ),*`
                        let star =
                            (i + 2..parts.len().min(i + 4)).find(|j| parts[*j].kind() == "*");
                        if let Some(star) = star {
                            blank(&mut code, part.start_byte()..next.start_byte() + 1);
                            blank(&mut code, next.end_byte() - 1..parts[star].end_byte());
                            let lone = tokens(*next).len() == 2 && star == i + 2;
                            alone(
                                &mut code,
                                next.byte_range(),
                                &parts[star + 1..],
                                lone,
                                members,
                            );
                        }
                    }
                }
            }
            for (i, part) in parts.iter().enumerate() {
                if part.kind() == "token_repetition" {
                    unrepeat(&mut code, *part);
                    // `$($x)*`: `$`, `(`, one token, `)`, `*`.
                    let lone = part.child_count() == 5;
                    alone(&mut code, part.byte_range(), &parts[i + 1..], lone, members);
                }
            }
            if quoted || node.kind().starts_with("token_") {
                separate(&mut code, &parts, members);
            }
            // A macro inside a macro is only tokens: `name`, `!`, `(…)`.
            let mut container = false;
            for (i, part) in parts.iter().enumerate() {
                let inner = i > 1
                    && parts[i - 1].kind() == "!"
                    && quotes(source.get(parts[i - 2].byte_range()).unwrap_or(""));
                stack.push((*part, quoted || inner, container));
                match part.kind() {
                    "impl" | "trait" | "match" => container = true,
                    ";" | "token_tree" if code.get(part.start_byte()) != Some(&b'(') => container = false,
                    _ => {}
                }
            }
        }
    }
    // `self.$field`, `Enum::$name`: the grammar wants an identifier there. Names
    // are read from the file itself, so they stay `$field`.
    for i in 1..code.len() {
        if code[i - 1] == b'$' && (code[i].is_ascii_alphabetic() || code[i] == b'_') {
            code[i - 1] = b'_';
        }
    }
    STATE.with_borrow_mut(|state| {
        state.code = code;
        state.seen.clear();
        state.misses = 0;
        // The grammar is the one the file was just parsed with.
        let _ = state
            .parser
            .set_language(&tree_sitter_rust::LANGUAGE.into());
    });
}

fn blank(code: &mut [u8], range: Range<usize>) {
    code[range].fill(b' ');
}

fn declares(kind: &str) -> bool {
    matches!(
        kind,
        "fn" | "pub"
            | "impl"
            | "struct"
            | "enum"
            | "trait"
            | "mod"
            | "const"
            | "static"
            | "type"
            | "use"
            | "unsafe"
            | "async"
            | "extern"
    )
}

/// `#(#x)*` before something else: attributes before an item, else statements.
fn alone(code: &mut [u8], range: Range<usize>, after: &[ts::Node<'_>], lone: bool, members: bool) {
    let next = after.first().map_or("", ts::Node::kind);
    if !lone || matches!(next, "" | ")" | "]" | "}" | "," | ";" | "." | "?" | "::") {
        return;
    }
    if members || next == "#" || next == "metavariable" || declares(next) {
        blank(code, range);
    } else {
        code[range.end - 1] = b';';
    }
}

/// Fragments that stand alone in code to come. `#attributes #visibility fn …`
/// and `impl #generics Trait for #name #arguments` fit no grammar: they are
/// blanked, the item matters more. Before anything else, `#statement` is closed
/// by a `;` in the blank after it, unless only `members` may stand there.
fn separate(code: &mut [u8], parts: &[ts::Node<'_>], members: bool) {
    let hole = |i: usize| {
        let quoted = i > 0 && parts[i - 1].kind() == "#" && parts[i].kind() == "identifier";
        quoted || matches!(parts[i].kind(), "#" | "metavariable" | "token_repetition")
    };
    let mut before = "{";
    for i in 0..parts.len() {
        let part = parts[i];
        if part.kind() == "#" {
            continue;
        }
        let end = part.end_byte();
        let alone = code.get(end).is_some_and(u8::is_ascii_whitespace);
        if !hole(i) || part.kind() == "token_repetition" {
            before = part.kind();
            continue;
        }
        // `#left #operator #right` must not lose its tail: only what is named as
        // generics may follow another fragment unseen.
        let text = code.get(part.byte_range()).unwrap_or(&[]);
        let generics = |word: &[u8]| text.windows(word.len()).any(|w| w == word);
        let glued = match before {
            "impl" | "identifier" => part.kind() == "identifier",
            "hole" => generics(b"generics") || generics(b"where"),
            _ => false,
        };
        let next = (i + 1..parts.len())
            .find(|j| !hole(*j))
            .map(|j| parts[j].kind());
        let item = next.is_some_and(declares);
        let fresh = matches!(
            before,
            "(" | "{" | ";" | "}" | "token_tree" | "token_repetition"
        );
        if glued || (alone && fresh && (item || members)) {
            blank(code, part.byte_range());
        } else if alone
            && fresh
            && (next == Some("let") || parts.get(i + 1).is_some_and(|_| hole(i + 1)))
        {
            code[end] = b';';
        } else {
            before = "hole";
        }
    }
}

/// `$( … ) sep *`: only the inside stays. `$(,)?` stays a comma.
fn unrepeat(code: &mut [u8], node: ts::Node<'_>) {
    let mut cursor = node.walk();
    let parts: Vec<_> = node.children(&mut cursor).collect();
    let whole = node.byte_range();
    let close = parts.iter().rposition(|n| n.kind() == ")");
    let (Some(open), Some(close)) = (parts.get(1), close) else {
        return;
    };
    let close = parts[close].start_byte();
    blank(code, whole.start..open.end_byte());
    blank(code, close..whole.end);
    if code[open.end_byte()..close].trim_ascii() == b"," {
        blank(code, whole);
    }
}

fn last_name(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path).trim()
}

/// Read `range`, a part of a broken file, on its own.
pub fn parse_apart(range: Range<usize>) -> Option<ts::Tree> {
    STATE.with_borrow_mut(|state| {
        let text = state.code.get(range.clone())?;
        let shown = ts::Range {
            start_byte: range.start,
            end_byte: range.end,
            start_point: ts::Point::new(0, 0),
            end_point: ts::Point::new(u32::MAX as usize, 0),
        };
        state.parser.set_included_ranges(&[shown]).ok()?;
        let mut feed = |at: usize, _: ts::Point| {
            let from = at.checked_sub(range.start).and_then(|at| text.get(at..));
            from.unwrap_or(&[])
        };
        let mut stop = |_: &ts::ParseState| !sci_uast::fuel::burn(1);
        let options = ts::ParseOptions::new().progress_callback(&mut stop);
        let tree = state.parser.parse_with_options(&mut feed, None, Some(options));
        if tree.is_none() {
            state.parser.reset();
        }
        tree
    })
}

/// Parse `range` of the file between `before` and `after`; `None` unless every
/// byte is understood. `before` takes the place of the bytes it covers.
fn parse(range: Range<usize>, before: &'static str, after: &str) -> Option<ts::Tree> {
    let key = (range.start, range.end, before);
    STATE.with_borrow_mut(|state| {
        if let Some(known) = state.seen.get(&key) {
            return known.clone();
        }
        let tree = state.parse(range, before, after);
        state.misses += usize::from(tree.is_none());
        state.seen.insert(key, tree.clone());
        tree
    })
}

impl State {
    fn parse(&mut self, range: Range<usize>, before: &str, after: &str) -> Option<ts::Tree> {
        let base = range.start.checked_sub(before.len())?;
        let inside = self.code.get(range)?;
        let text = [before.as_bytes(), inside, after.as_bytes()].concat();
        let shown = ts::Range {
            start_byte: base,
            end_byte: base + text.len(),
            start_point: ts::Point::new(0, 0),
            end_point: ts::Point::new(u32::MAX as usize, 0),
        };
        self.parser.set_included_ranges(&[shown]).ok()?;
        let mut feed = |at: usize, _: ts::Point| {
            let from = at.checked_sub(base).and_then(|at| text.get(at..));
            from.unwrap_or(&[])
        };
        // Repairing a text that does not fit is slow, and of no use here.
        let mut failed = |state: &ts::ParseState| state.has_error() || !sci_uast::fuel::burn(1);
        let options = ts::ParseOptions::new().progress_callback(&mut failed);
        let tree = self
            .parser
            .parse_with_options(&mut feed, None, Some(options));
        if tree.is_none() {
            self.parser.reset();
        }
        tree.filter(|t| !t.root_node().has_error() && t.root_node().named_child_count() == 1)
    }
}

/// The first node of `kind` on the way down through first children.
fn first<'t>(tree: &'t ts::Tree, kind: &str) -> Option<ts::Node<'t>> {
    let mut node = tree.root_node();
    while node.kind() != kind {
        node = node.named_child(0)?;
    }
    Some(node)
}

fn as_block(range: Range<usize>) -> Option<ts::Tree> {
    parse(range, "{", "\n}")
}

/// Statements, or the signature of a function on its own.
fn as_code(range: Range<usize>, start: ts::Node<'_>) -> Option<ts::Tree> {
    as_block(range.clone()).or_else(|| {
        let declares = matches!(start.kind(), "fn" | "pub" | "unsafe" | "async" | "const");
        declares.then(|| parse(range, "{ ", "\n;}")).flatten()
    })
}

fn as_expression(range: Range<usize>) -> Option<ts::Tree> {
    let tree = as_block(range)?;
    let one = |tree: &ts::Tree| {
        let parts = kids(first(tree, "block")?);
        let [only] = parts.as_slice() else {
            return None;
        };
        let fine = !only.kind().ends_with("_item")
            && !matches!(
                only.kind(),
                "let_declaration" | "use_declaration" | "empty_statement" | "macro_definition"
            );
        // `f(x);` is a statement.
        let dropped = only.kind() == "expression_statement"
            && only
                .child(only.child_count().wrapping_sub(1))
                .map(|n| n.kind())
                == Some(";");
        (fine && !dropped).then_some(())
    };
    one(&tree)?;
    Some(tree)
}

fn as_list(range: Range<usize>) -> Option<ts::Tree> {
    let tree = parse(range, "{[", "\n]}")?;
    first(&tree, "array_expression")?;
    Some(tree)
}

fn as_pattern(range: Range<usize>) -> Option<ts::Tree> {
    let tree = parse(range, "{match 0{", "\n=>0}}")?;
    let found = first_arm(&tree).is_some();
    found.then_some(tree)
}

/// A pattern, and no guard: `step if test` is two things.
fn is_pattern(range: Range<usize>) -> bool {
    let tree = as_pattern(range);
    let pattern = tree.as_ref().and_then(first_arm);
    pattern.is_some_and(|p| kids(p).len() == 1)
}

fn first_arm(tree: &ts::Tree) -> Option<ts::Node<'_>> {
    let block = first(tree, "block")?;
    let mut node = *kids(block).first()?;
    if node.kind() == "expression_statement" {
        node = *kids(node).first()?;
    }
    let arms = kids(node.child_by_field_name("body")?);
    arms.first()?.child_by_field_name("pattern")
}

fn as_type(range: Range<usize>) -> Option<ts::Tree> {
    parse(range, "{let _:", "\n;}")
}

fn first_type(tree: &ts::Tree) -> Option<ts::Node<'_>> {
    kids(first(tree, "block")?)
        .first()?
        .child_by_field_name("type")
}

fn inside(tree: ts::Node<'_>) -> Range<usize> {
    let end = tree.end_byte().saturating_sub(1);
    (tree.start_byte() + 1).min(end)..end
}

/// Tokens of `(…)`, without the delimiters and comments.
fn tokens<'t>(tree: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    let mut cursor = tree.walk();
    let range = inside(tree);
    tree.children(&mut cursor)
        .filter(|n| {
            n.start_byte() >= range.start
                && n.end_byte() <= range.end
                && !n.kind().ends_with("comment")
        })
        .collect()
}

fn span(tokens: &[ts::Node<'_>]) -> Range<usize> {
    match tokens {
        [] => 0..0,
        [first, ..] => first.start_byte()..tokens[tokens.len() - 1].end_byte(),
    }
}

fn formats(name: &str) -> bool {
    matches!(
        name,
        "format"
            | "format_args"
            | "print"
            | "println"
            | "eprint"
            | "eprintln"
            | "write"
            | "writeln"
            | "panic"
            | "todo"
            | "unimplemented"
            | "unreachable"
            | "anyhow"
            | "bail"
            | "ensure"
            | "trace"
            | "debug"
            | "info"
            | "warn"
            | "error"
            | "log"
            | "format_err"
    )
}

/// A macro called in code.
pub fn invocation(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
    let name = node.child_by_field_name("macro");
    let spelled = name.map(|n| cx.spelled(n)).unwrap_or_default();
    let last = last_name(&spelled);
    let Some(tree) = child(node, "token_tree") else {
        return must(cx, node, None, role);
    };
    let known = match last {
        "vec" => as_list(inside(tree)).is_some_and(|parsed| {
            let list = first(&parsed, "array_expression");
            list.map(|l| list_of(cx, l, tree, role)).is_some()
        }),
        "assert" | "debug_assert" | "assert_eq" | "debug_assert_eq" | "assert_ne"
        | "debug_assert_ne" => assertion(cx, node, tree, role, last),
        "matches" => matches(cx, node, tree, role),
        "select" | "select_biased" => select(cx, node, tree, role),
        "try" | "r#try" | TRY => as_expression(inside(tree)).is_some_and(|parsed| {
            let id = cx.open(Kind::Unary, role, node);
            cx.op(id, Op::Try);
            shape_of(cx, &parsed, Role::Value);
            cx.close();
            true
        }),
        // `cfg_if!`, by this name or another.
        _ => cfg_if(cx, tree, role),
    };
    if known {
        return;
    }
    let id = cx.open(Kind::Call, role, node);
    cx.flag(id, flag::MACRO);
    match name {
        Some(name) => path(cx, name, Role::Callee),
        None => must(cx, node, None, Role::Callee),
    }
    if quotes(last) {
        quoted(cx, tree);
    } else if last.contains("json") {
        let toks = tokens(tree);
        segments(cx, &toks, Role::Arg, false);
    } else {
        arguments(cx, tree, Role::Arg, formats(last));
    }
    cx.close();
}

/// `quote_spanned!(span => tokens)`, `quote!(tokens)`.
fn quoted(cx: &mut Cx<'_>, tree: ts::Node<'_>) {
    let toks = tokens(tree);
    let mut rest = toks.as_slice();
    if let Some(at) = toks.iter().position(|t| t.kind() == "=>") {
        if as_expression(span(&toks[..at])).is_some() && at <= 6 {
            shape(cx, &toks[..at], Role::Arg, false);
            rest = &toks[at + 1..];
        }
    }
    if !rest.is_empty() {
        code(cx, tree, rest, Role::Arg);
    }
}

/// Tokens that stand for code: one node, a block whenever they are statements.
fn code(cx: &mut Cx<'_>, at: ts::Node<'_>, toks: &[ts::Node<'_>], role: Role) {
    let range = span(toks);
    if let Some(parsed) = toks
        .first()
        .and_then(|start| as_code(range.clone(), *start))
    {
        cx.b.open(Kind::Block, role, range.start, range.end);
        if let Some(block) = first(&parsed, "block") {
            statements(cx, block, Tail::Drop, Owner::None);
        }
        return cx.close();
    }
    cx.open(Kind::Block, role, at);
    segments(cx, toks, Role::Child, false);
    cx.close();
}

fn list_of(cx: &mut Cx<'_>, list: ts::Node<'_>, at: ts::Node<'_>, role: Role) {
    let Some(length) = list.child_by_field_name("length") else {
        cx.open(Kind::List, role, at);
        elements(cx, list, Role::Child);
        return cx.close();
    };
    let id = cx.open(Kind::Binary, role, at);
    cx.op(id, Op::Mul);
    cx.open(Kind::List, Role::Left, at);
    let values = kids(list).into_iter().filter(|n| n.id() != length.id());
    all(cx, values.collect(), Role::Child);
    cx.close();
    visit(cx, length, Role::Right);
    cx.close();
}

/// `assert_eq!(a, b, "…")` is `assert a == b, "…"`.
fn assertion(
    cx: &mut Cx<'_>,
    node: ts::Node<'_>,
    tree: ts::Node<'_>,
    role: Role,
    name: &str,
) -> bool {
    let Some(parsed) = as_list(inside(tree)) else {
        return false;
    };
    let parts = first(&parsed, "array_expression").map_or_else(Vec::new, kids);
    let compared = !name.ends_with("assert");
    if parts.len() <= usize::from(compared) || parts.iter().any(|p| p.kind() == "attribute_item") {
        return false;
    }
    let id = cx.open(Kind::Assert, role, node);
    // The second is not there in the program that is shipped.
    cx.name(id, if name.starts_with("debug") { "debug_assert" } else { "assert" });
    let mut rest = &parts[1..];
    if compared {
        let id = cx.b.open(
            Kind::Binary,
            Role::Cond,
            parts[0].start_byte(),
            parts[1].end_byte(),
        );
        cx.op(id, if name.ends_with("ne") { Op::Ne } else { Op::Eq });
        visit(cx, parts[0], Role::Left);
        visit(cx, parts[1], Role::Right);
        cx.close();
        rest = &parts[2..];
    } else {
        visit(cx, parts[0], Role::Cond);
    }
    let named = named_arguments(cx, rest);
    for part in rest {
        argument(cx, *part, Role::Value, true, &named);
    }
    cx.close();
    true
}

/// `matches!(e, p if g)` is `let p = e && g`.
fn matches(cx: &mut Cx<'_>, node: ts::Node<'_>, tree: ts::Node<'_>, role: Role) -> bool {
    let toks = tokens(tree);
    for (i, _) in toks.iter().enumerate().filter(|(_, t)| t.kind() == ",") {
        let mut right = &toks[i + 1..];
        if right.last().is_some_and(|t| t.kind() == ",") {
            right = &right[..right.len() - 1];
        }
        let (Some(value), Some(pattern)) =
            (as_expression(span(&toks[..i])), as_pattern(span(right)))
        else {
            continue;
        };
        let Some(pattern) = first_arm(&pattern) else {
            continue;
        };
        let guard = pattern.child_by_field_name("condition");
        let mut role = role;
        if guard.is_some() {
            let id = cx.open(Kind::Binary, role, node);
            cx.op(id, Op::And);
            role = Role::Left;
        }
        let id = cx.open(Kind::Let, role, node);
        cx.flag(id, flag::VALUED);
        must(cx, node, kids(pattern).first().copied(), Role::Target);
        shape_of(cx, &value, Role::Value);
        cx.close();
        if let Some(guard) = guard {
            visit(cx, guard, Role::Right);
            cx.close();
        }
        return true;
    }
    false
}

/// `cfg_if! { if #[cfg(a)] { … } else if #[cfg(b)] { … } else { … } }`.
fn cfg_if(cx: &mut Cx<'_>, tree: ts::Node<'_>, role: Role) -> bool {
    let toks = tokens(tree);
    if !matches!(toks.as_slice(), [word, hash, ..] if word.kind() == "if" && hash.kind() == "#") {
        return false;
    }
    let groups: Vec<_> = toks.iter().filter(|t| t.kind() == "token_tree").collect();
    let square = |t: &ts::Node<'_>| cx.text(*t).starts_with('[');
    let shaped = groups.len() > 1
        && groups.iter().enumerate().all(|(i, g)| {
            square(g) == (i % 2 == 0 && (i + 1 < groups.len() || groups.len() % 2 == 0))
        });
    if !shaped {
        return false;
    }
    let mut opened = 0;
    for pair in groups.chunks(2) {
        let role = if opened == 0 { role } else { Role::Else };
        let [test, body] = pair else {
            code(cx, *pair[0], &tokens(*pair[0]), role);
            break;
        };
        let end = tree.end_byte() - 1;
        let id = cx.b.open(Kind::If, role, test.start_byte(), end);
        cx.op(id, Op::Preproc);
        opened += 1;
        match tokens(**test)
            .into_iter()
            .find(|t| t.kind() == "token_tree")
        {
            Some(cfg) if !tokens(cfg).is_empty() => shape(cx, &tokens(cfg), Role::Cond, false),
            _ => must(cx, **test, None, Role::Cond),
        }
        code(cx, **body, &tokens(**body), Role::Then);
    }
    for _ in 0..opened {
        cx.close();
    }
    true
}

/// `select! { p = future, if guard => handler, else => … }`, as Go's `select`.
fn select(cx: &mut Cx<'_>, node: ts::Node<'_>, tree: ts::Node<'_>, role: Role) -> bool {
    let toks = tokens(tree);
    let mut rest = toks.as_slice();
    if let [word, semicolon, ..] = rest {
        if cx.text(*word) == "biased" && semicolon.kind() == ";" {
            rest = &rest[2..];
        }
    }
    // Read every arm before writing the first.
    struct Arm<'a, 't> {
        head: &'a [ts::Node<'t>],
        guard: &'a [ts::Node<'t>],
        body: &'a [ts::Node<'t>],
    }
    let mut arms = Vec::new();
    while !rest.is_empty() {
        let Some(arrow) = rest.iter().position(|t| t.kind() == "=>") else {
            return false;
        };
        let (mut head, after) = (&rest[..arrow], &rest[arrow + 1..]);
        let braced = after.first().is_some_and(|t| cx.text(*t).starts_with('{'));
        let end = if braced {
            1
        } else {
            let commas = after.iter().enumerate().filter(|(_, t)| t.kind() == ",");
            let ends = commas.map(|(i, _)| i).chain([after.len()]);
            match ends
                .take(8)
                .find(|i| as_expression(span(&after[..*i])).is_some())
            {
                Some(end) => end,
                None => return false,
            }
        };
        let mut guard: &[ts::Node<'_>] = &[];
        let split = head
            .windows(2)
            .position(|w| w[0].kind() == "," && w[1].kind() == "if");
        if let Some(at) = split {
            (head, guard) = (&head[..at], &head[at + 2..]);
        }
        if head.is_empty() || (split.is_some() && guard.is_empty()) {
            return false;
        }
        arms.push(Arm {
            head,
            guard,
            body: &after[..end],
        });
        rest = &after[end..];
        while rest.first().is_some_and(|t| t.kind() == ",") {
            rest = &rest[1..];
        }
    }
    if arms.is_empty() {
        return false;
    }
    cx.open(Kind::Switch, role, node);
    for arm in arms {
        let (from, to) = (span(arm.head).start, span(arm.body).end);
        let id = cx.b.open(Kind::Case, Role::Case, from, to);
        let equals = arm.head.iter().position(|t| t.kind() == "=");
        match equals {
            _ if matches!(cx.text(arm.head[0]), "else" | "default" | "complete") => {
                cx.flag(id, flag::DEFAULT)
            }
            Some(at) if at > 0 && at + 1 < arm.head.len() => {
                let whole = span(arm.head);
                let bound = cx.b.open(Kind::Let, Role::Pattern, whole.start, whole.end);
                cx.flag(bound, flag::VALUED);
                shape_pattern(cx, &arm.head[..at], Role::Target);
                shape(cx, &arm.head[at + 1..], Role::Value, false);
                cx.close();
            }
            _ => shape(cx, arm.head, Role::Pattern, false),
        }
        if !arm.guard.is_empty() {
            shape(cx, arm.guard, Role::Guard, false);
        }
        match as_expression(span(arm.body)) {
            Some(parsed) => {
                let body = first(&parsed, "block").and_then(|b| kids(b).first().copied());
                match body.map(bare) {
                    Some(body) => arm_body(cx, body, Tail::Drop),
                    None => must(cx, node, None, Role::Body),
                }
            }
            None => code(cx, arm.body[0], &tokens(arm.body[0]), Role::Body),
        }
        cx.close();
    }
    cx.close();
    true
}

fn bare(node: ts::Node<'_>) -> ts::Node<'_> {
    if node.kind() == "expression_statement" {
        kids(node).first().copied().unwrap_or(node)
    } else {
        node
    }
}

fn shape_pattern(cx: &mut Cx<'_>, toks: &[ts::Node<'_>], role: Role) {
    let parsed = as_pattern(span(toks));
    let pattern = parsed.as_ref().and_then(first_arm);
    match pattern.and_then(|p| kids(p).first().copied()) {
        Some(pattern) => visit(cx, pattern, role),
        None => shape(cx, toks, role, false),
    }
}

/// What stands between the delimiters of a macro or an attribute, one node of
/// `role` per argument, or one block when it is made of statements.
pub fn arguments(cx: &mut Cx<'_>, tree: ts::Node<'_>, role: Role, format: bool) {
    let range = inside(tree);
    let toks = tokens(tree);
    if toks.is_empty() {
        return;
    }
    let braces = cx.text(tree).starts_with('{');
    if !braces && !hopeless(&toks) {
        if let Some(parsed) = as_list(range.clone()) {
            if let Some(list) = first(&parsed, "array_expression") {
                let parts = kids(list);
                let named = named_arguments(cx, &parts);
                let mut attributes = Vec::new();
                for part in parts {
                    if part.kind() == "attribute_item" {
                        attributes.push(part);
                    } else if attributes.is_empty() {
                        argument(cx, part, role, format, &named);
                    } else {
                        item(cx, part, &attributes, role, Tail::Value, Owner::None);
                        attributes.clear();
                    }
                }
                return;
            }
        }
    }
    if braces || toks.iter().any(|t| t.kind() == ";") {
        if let Some(parsed) = as_block(range) {
            cx.open(Kind::Block, role, tree);
            if let Some(block) = first(&parsed, "block") {
                statements(cx, block, Tail::Drop, Owner::None);
            }
            return cx.close();
        }
    }
    segments(cx, &toks, role, format);
}

fn named_arguments(cx: &Cx<'_>, parts: &[ts::Node<'_>]) -> Vec<String> {
    parts
        .iter()
        .filter(|p| p.kind() == "assignment_expression")
        .filter_map(|p| p.child_by_field_name("left"))
        .map(|n| cx.text(n).to_owned())
        .collect()
}

/// `x = 1` names an argument; `"{x}"` reads `x`.
fn argument(cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, format: bool, named: &[String]) {
    match node.kind() {
        "assignment_expression"
            if node.child_by_field_name("left").is_some_and(|n| {
                matches!(
                    n.kind(),
                    "identifier" | "field_expression" | "scoped_identifier"
                )
            }) =>
        {
            let id = cx.open(Kind::NamedArg, role, node);
            let left = node.child_by_field_name("left");
            let text = left.map(|n| cx.spelled(n)).unwrap_or_default();
            cx.name(id, &text);
            need(cx, node, "right", Role::Value);
            cx.close();
        }
        "string_literal" | "raw_string_literal" if format => {
            let text = cx.text(node);
            let mut holes = holes(text);
            holes.retain(|h| !named.iter().any(|n| n == &text[h.clone()]));
            if holes.is_empty() {
                return visit(cx, node, role);
            }
            let id = cx.open(Kind::Template, role, node);
            cx.name(id, text);
            for hole in holes {
                let at = node.start_byte();
                let (from, to) = (at + hole.start, at + hole.end);
                cx.b.leaf(Kind::Name, Role::Part, from, to, &text[hole]);
            }
            cx.close();
        }
        _ => visit(cx, node, role),
    }
}

/// Names a format string captures: `{x}`, `{x:?}`, `{:>width$}`.
fn holes(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80;
    let (mut out, mut i) = (Vec::new(), 0);
    while i < bytes.len() {
        if bytes[i] != b'{' {
            i += 1;
            continue;
        }
        if bytes.get(i + 1) == Some(&b'{') {
            i += 2;
            continue;
        }
        let Some(end) = bytes[i..].iter().position(|b| *b == b'}').map(|e| i + e) else {
            break;
        };
        let mut at = i + 1;
        while at < end {
            let from = at;
            while at < end && word(bytes[at]) {
                at += 1;
            }
            let whole = from == i + 1 && matches!(bytes[at], b'}' | b':' | b' ');
            let counted = bytes[at] == b'$';
            if at > from && !bytes[from].is_ascii_digit() && (whole || counted) {
                out.push(from..at);
            }
            at = at.max(from) + 1;
        }
        i = end + 1;
    }
    out
}

/// Arguments that are not all expressions, read one by one. A comma may also
/// belong to a piece (`|a, b| c`): try longer pieces before giving up.
fn segments(cx: &mut Cx<'_>, toks: &[ts::Node<'_>], role: Role, format: bool) {
    let mut start = 0;
    while start < toks.len() {
        if matches!(toks[start].kind(), "," | ";") {
            start += 1;
            continue;
        }
        let ends: Vec<_> = (start..toks.len())
            .filter(|i| matches!(toks[*i].kind(), "," | ";"))
            .chain([toks.len()])
            .take(if tired() { 1 } else { 6 })
            .collect();
        // `Map<K, V>`: the comma after an open `<` comes second.
        let open = |end: usize| {
            let count = |sign| toks[start..end].iter().filter(|t| t.kind() == sign).count();
            count("<") > count(">")
        };
        let reads = |end: &usize| readable(&toks[start..*end], 0);
        let mut closed = ends.iter().copied().filter(|end| !open(*end));
        let end = closed
            .find(reads)
            .or_else(|| ends.iter().copied().filter(|end| open(*end)).find(reads))
            .unwrap_or(ends[0]);
        pieces(cx, &toks[start..end], role, format);
        start = end + 1;
    }
}

/// `add F64(1.0)`, `step if test`: arguments with nothing between them.
fn pieces(cx: &mut Cx<'_>, toks: &[ts::Node<'_>], role: Role, format: bool) {
    match split(toks) {
        Some(found) => {
            for piece in found {
                shape(cx, piece, role, format);
            }
        }
        None => shape(cx, toks, role, format),
    }
}

/// Readable pieces side by side, the longest first. More than one stray sign is
/// a language of its own, and a single piece is no split.
fn split<'a, 't>(toks: &'a [ts::Node<'t>]) -> Option<Vec<&'a [ts::Node<'t>]>> {
    if toks.len() == 1 || tired() || readable(toks, 0) {
        return None;
    }
    let mut found: Vec<&[ts::Node<'_>]> = Vec::new();
    let (mut start, mut signs) = (0, 0);
    while start < toks.len() {
        let end = (start + 1..=toks.len())
            .filter(|end| *end == toks.len() || seam(toks[end - 1], toks[*end]))
            .rev()
            .take(12)
            .find(|end| readable(&toks[start..*end], 3));
        signs += usize::from(end.is_none());
        if signs > 1 || found.len() > 12 {
            return None;
        }
        let end = end.unwrap_or(start + 1);
        found.push(&toks[start..end]);
        start = end;
    }
    Some(found)
}

/// May one piece end with `a` and the next start with `b`?
fn seam(a: ts::Node<'_>, b: ts::Node<'_>) -> bool {
    let word = |n: ts::Node<'_>| n.kind() == "=>" || n.kind().starts_with(char::is_alphabetic);
    let group = |n: ts::Node<'_>| n.kind() == "token_tree";
    let plain = |n: ts::Node<'_>| word(n) || n.kind() == "_";
    plain(a) && plain(b) && (!group(b) || a.kind() != "identifier")
}

fn sign(tok: ts::Node<'_>) -> bool {
    !tok.is_named() && !matches!(tok.kind(), "$" | "#")
}

/// `key: value`, `key = value`, `key => value`: where the key ends.
fn keyed(toks: &[ts::Node<'_>]) -> Option<usize> {
    toks.iter()
        .position(|t| matches!(t.kind(), "=>" | "=" | ":"))
        .filter(|at| *at > 0 && at + 1 < toks.len())
}

/// `%x` and `?x` say how `tracing` prints `x`, `@"…"` is a snapshot of `insta`.
fn unmarked<'a, 't>(toks: &'a [ts::Node<'t>]) -> &'a [ts::Node<'t>] {
    match toks {
        [mark, rest @ ..] if matches!(mark.kind(), "%" | "?" | "@") && !rest.is_empty() => rest,
        _ => toks,
    }
}

/// No expression, type or pattern looks like this. Failing to parse costs far
/// more than parsing, and data macros fail thousands of times.
fn hopeless(toks: &[ts::Node<'_>]) -> bool {
    let atom = |n: &ts::Node<'_>| {
        n.kind().ends_with("_literal") || matches!(n.kind(), "identifier" | "metavariable")
    };
    let soft = |n: &ts::Node<'_>| {
        STATE.with_borrow(|state| {
            matches!(
                state.code.get(n.byte_range()),
                Some(b"dyn" | b"raw" | b"union" | b"auto" | b"default" | b"safe" | b"gen")
            )
        })
    };
    matches!(toks, [only] if sign(*only) && only.kind() != "_")
        || toks.get(1).is_some_and(|t| t.kind() == ":")
        || toks.iter().any(|t| t.kind() == "=>")
        || toks.windows(2).any(|pair| {
            let item = pair[0].kind() == "fn" && atom(&pair[1]);
            item || (atom(&pair[0])
                && (atom(&pair[1]) || pair[1].kind() == "fn")
                && !soft(&pair[0]))
        })
}

/// Items and `let` start with a word of the language, an attribute, or a group.
fn statement_like(toks: &[ts::Node<'_>]) -> bool {
    toks.len() > 1 && !toks[0].kind().ends_with("_literal") && keyed(toks) != Some(1)
}

fn readable(toks: &[ts::Node<'_>], depth: usize) -> bool {
    let toks = unmarked(toks);
    let range = span(toks);
    let hopeless = hopeless(toks);
    matches!(toks, [only] if only.kind() == "token_tree")
        || (!hopeless && as_expression(range.clone()).is_some())
        || keyed(toks).is_some_and(|at| {
            depth < 3 && readable(&toks[..at], depth + 1) && readable(&toks[at + 1..], depth + 1)
        })
        || (!hopeless && (as_type(range.clone()).is_some() || is_pattern(range.clone())))
        || (statement_like(toks) && as_code(range, toks[0]).is_some())
}

/// The one expression a tree of [`as_expression`] holds.
fn shape_of(cx: &mut Cx<'_>, parsed: &ts::Tree, role: Role) {
    let found = first(parsed, "block").and_then(|b| kids(b).first().copied());
    if let Some(node) = found.map(bare) {
        cx.nested(role, node, |cx| dispatch(cx, node, role, true));
    }
}

/// One node of `role` for `toks`, whatever they are.
fn shape(cx: &mut Cx<'_>, toks: &[ts::Node<'_>], role: Role, format: bool) {
    let Some(first_token) = toks.first() else {
        return;
    };
    cx.nested(role, *first_token, |cx| {
        shape_now(cx, unmarked(toks), role, format)
    });
}

fn shape_now(cx: &mut Cx<'_>, toks: &[ts::Node<'_>], role: Role, format: bool) {
    let range = span(toks);
    // A group first: `{"a": 1}` and `{}` are data here.
    if let [only] = toks {
        if only.kind() == "token_tree" {
            return group(cx, *only, role);
        }
    }
    let hopeless = hopeless(toks);
    if let Some(parsed) = (!hopeless).then(|| as_expression(range.clone())).flatten() {
        let found = first(&parsed, "block").and_then(|b| kids(b).first().copied());
        if let Some(node) = found.map(bare) {
            return argument(cx, node, role, format, &[]);
        }
    }
    if let Some(at) = keyed(toks) {
        let (key, value) = (&toks[..at], &toks[at + 1..]);
        let plain = key
            .iter()
            .all(|t| t.kind() != "token_tree" && !t.kind().ends_with("literal") && t.kind() != "$");
        if readable(value, 1) && (plain || readable(key, 1)) {
            let named = plain && toks[at].kind() != "=>";
            let kind = if named { Kind::NamedArg } else { Kind::Entry };
            let id = cx.b.open(kind, role, range.start, range.end);
            if named {
                let text = cx.source.get(span(key)).unwrap_or("");
                cx.name(id, &text.split_whitespace().collect::<String>());
            } else {
                shape(cx, key, Role::Key, false);
            }
            shape(cx, value, Role::Value, format);
            return cx.close();
        }
    }
    if let Some(parsed) = (!hopeless).then(|| as_type(range.clone())).flatten() {
        if let Some(found) = first_type(&parsed) {
            return ty(cx, found, role);
        }
    }
    if let Some(parsed) = (!hopeless).then(|| as_pattern(range.clone())).flatten() {
        if let Some(found) = first_arm(&parsed).filter(|p| kids(*p).len() == 1) {
            return visit(cx, kids(found)[0], role);
        }
    }
    if let Some(parsed) = statement_like(toks)
        .then(|| as_code(range.clone(), toks[0]))
        .flatten()
    {
        if let Some(found) = first(&parsed, "block") {
            cx.b.open(Kind::Block, role, range.start, range.end);
            statements(cx, found, Tail::Drop, Owner::None);
            return cx.close();
        }
    }
    match toks {
        // `.0`, `.source`: a field of the value the macro is about.
        [dot, name] if dot.kind() == "." => {
            let id = cx.b.open(Kind::Member, role, range.start, range.end);
            let text = cx.text(*name);
            cx.name(id, text);
            cx.close();
        }
        [only] if matches!(only.kind(), "crate" | "super" | "self") => path(cx, *only, role),
        // An operator given as an argument.
        [only] if sign(*only) => {
            cx.literal(role, *only, Op::Symbol);
        }
        // `x = in(reg) y`: the pieces are one value.
        _ => match split(toks) {
            Some(found) => {
                cx.b.open(Kind::Tuple, role, range.start, range.end);
                for piece in found {
                    shape(cx, piece, Role::Child, format);
                }
                cx.close();
            }
            None => soup(cx, toks, role),
        },
    }
}

/// `[…]`, `(…)`, `{…}` as data.
fn group(cx: &mut Cx<'_>, tree: ts::Node<'_>, role: Role) {
    let toks = tokens(tree);
    let kind = match cx.text(tree).as_bytes().first() {
        Some(b'[') => Kind::List,
        Some(b'(') => Kind::Tuple,
        _ if toks.is_empty() || keyed(&toks).is_some_and(|at| at < 6) => Kind::Map,
        _ => return code(cx, tree, &toks, role),
    };
    if kind == Kind::Map && !toks.is_empty() {
        if let Some(parsed) = as_block(inside(tree)) {
            if let Some(found) = first(&parsed, "block") {
                return block(cx, found, role, Tail::Drop);
            }
        }
    }
    cx.open(kind, role, tree);
    segments(cx, &toks, Role::Child, false);
    cx.close();
}

/// A language of its own: names, literals and calls are kept, no more.
fn soup(cx: &mut Cx<'_>, toks: &[ts::Node<'_>], role: Role) {
    let range = span(toks);
    let id = cx.b.open(Kind::Opaque, role, range.start, range.end);
    cx.name(id, "token_tree");
    let mut skip = false;
    for (i, tok) in toks.iter().enumerate() {
        if std::mem::take(&mut skip) {
            continue;
        }
        match tok.kind() {
            "token_tree" => cx.nested(Role::Child, *tok, |cx| {
                arguments(cx, *tok, Role::Child, false)
            }),
            "identifier" | "metavariable" | "self" | "crate" | "super" => {
                let called = toks.get(i + 1).filter(|n| {
                    n.kind() == "token_tree"
                        && cx.text(**n).starts_with('(')
                        && (i == 0 || toks[i - 1].kind() != "fn")
                });
                match called {
                    Some(list) => {
                        cx.b.open(Kind::Call, Role::Child, tok.start_byte(), list.end_byte());
                        path(cx, *tok, Role::Callee);
                        cx.nested(Role::Arg, *list, |cx| {
                            arguments(cx, *list, Role::Arg, false)
                        });
                        cx.close();
                        skip = true;
                    }
                    None => path(cx, *tok, Role::Child),
                }
            }
            kind if kind.ends_with("_literal") => visit(cx, *tok, Role::Child),
            _ => {}
        }
    }
    cx.close();
}

/// `macro_rules!`: a function of its fragments, or a switch over its rules.
pub fn definition(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let rules: Vec<_> = kids(node)
        .into_iter()
        .filter(|n| n.kind() == "macro_rule")
        .collect();
    let body = |cx: &mut Cx<'_>, rule: ts::Node<'_>| match rule.child_by_field_name("right") {
        Some(right) => {
            let toks = tokens(right);
            cx.nested(Role::Body, right, |cx| {
                if toks.is_empty() {
                    cx.open(Kind::Block, Role::Body, right);
                    cx.close();
                } else {
                    code(cx, right, &toks, Role::Body);
                }
            });
        }
        None => must(cx, rule, None, Role::Body),
    };
    if let [rule] = rules.as_slice() {
        fragments(cx, *rule, Role::Param);
        return body(cx, *rule);
    }
    cx.open(Kind::Block, Role::Body, node);
    cx.open(Kind::Switch, Role::Child, node);
    for rule in rules {
        cx.open(Kind::Case, Role::Case, rule);
        fragments(cx, rule, Role::Pattern);
        body(cx, rule);
        cx.close();
    }
    cx.close();
    cx.close();
}

/// `$x:expr` of the left side of a rule, in order.
fn fragments(cx: &mut Cx<'_>, rule: ts::Node<'_>, role: Role) {
    let mut stack: Vec<_> = rule
        .child_by_field_name("left")
        .map(|n| (n, false))
        .into_iter()
        .collect();
    while let Some((node, repeated)) = stack.pop() {
        if node.kind() != "token_binding_pattern" {
            let repeated = repeated || node.kind() == "token_repetition_pattern";
            stack.extend(kids(node).into_iter().rev().map(|n| (n, repeated)));
            if role == Role::Pattern && node.kind() == "identifier" {
                path(cx, node, role);
            }
            continue;
        }
        let name = node.child_by_field_name("name").map_or("", |n| cx.text(n));
        if role == Role::Pattern {
            cx.leaf(Kind::Name, role, node, name);
            continue;
        }
        let id = cx.open(Kind::Param, role, node);
        cx.name(id, name);
        if repeated {
            cx.flag(id, flag::VARIADIC);
        }
        if let Some(fragment) = node.child_by_field_name("type") {
            let text = cx.text(fragment);
            cx.leaf(Kind::Type, Role::Type, fragment, text);
        }
        cx.close();
    }
}
