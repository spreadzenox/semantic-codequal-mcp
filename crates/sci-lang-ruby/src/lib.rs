//! Ruby for the universal tree.
use sci_uast::{flag, has_token, ts, Adapter, Cx, Kind, Lang, NodeId, Op, Role, Tree};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};

mod endless;
mod literal;
mod pattern;

pub struct Ruby;

impl Adapter for Ruby {
    fn grammar(&self) -> ts::Language {
        tree_sitter_ruby::LANGUAGE.into()
    }

    fn lang(&self) -> Lang {
        Lang::Ruby
    }

    fn read(&self, source: &str) -> Tree {
        let tree = self.read_as(source, source);
        if tree.unread.is_empty() {
            return tree;
        }
        let grammar = self.grammar();
        let Some((text, added)) = endless::closed(source, |part| endless::whole(&grammar, part)) else { return tree };
        // What is missing takes no place.
        let bad = |t: &Tree| (t.coverage().unread_bytes, t.unread.len());
        let mut other = self.read_as(&text, &text);
        if bad(&other) >= bad(&tree) {
            return tree;
        }
        endless::back(&mut other, &added);
        other
    }

    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>) {
        let reader = Reader {
            heredocs: heredocs(cx, root),
            members: Cell::new(0),
            methods: RefCell::default(),
        };
        if root.is_error() {
            reader.visit(cx, root, Role::Child);
        } else {
            reader.statements(cx, &named(root), Use::Statement);
        }
    }
}

/// What becomes of the value of a statement.
#[derive(Clone, Copy, PartialEq)]
enum Use {
    Statement,
    /// The value is the result of the function: `Return`, pushed into branches.
    Tail,
    Value,
}

struct Reader<'t> {
    /// Body of each `<<~TAG`, by the first byte of the tag.
    heredocs: HashMap<usize, ts::Node<'t>>,
    /// Flags of the next `def`: `METHOD` in a class, `PRIVATE` after `private`…
    members: Cell<u16>,
    /// Methods of the class being read, for `private :name` after the fact.
    methods: RefCell<Vec<NodeId>>,
}

/// Bodies come after the line that opens them, in the same order.
fn heredocs<'t>(cx: &Cx<'_>, root: ts::Node<'t>) -> HashMap<usize, ts::Node<'t>> {
    let mut out = HashMap::new();
    let mut waiting: VecDeque<(usize, &str)> = VecDeque::new();
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        match node.kind() {
            "heredoc_beginning" => {
                let tag = cx.text(node).trim_start_matches(['<', '~', '-']);
                waiting.push_back((node.start_byte(), tag.trim_matches(['"', '\'', '`'])));
            }
            "heredoc_body" => {
                let last = node.child((node.child_count().max(1) - 1) as _);
                let tag = last.map_or("", |n| cx.text(n).trim());
                if let Some(at) = waiting.iter().position(|w| w.1 == tag) {
                    let (start, _) = waiting.remove(at).expect("just found");
                    out.insert(start, node);
                }
            }
            _ => {}
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return out;
            }
        }
    }
}

/// A heredoc body may sit anywhere after its tag: it is read with the tag.
fn silent(node: ts::Node<'_>) -> bool {
    matches!(
        node.kind(),
        "comment" | "heredoc_body" | "empty_statement" | "uninterpreted"
    )
}

fn named<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|n| !silent(*n))
        .collect()
}

fn fields<'t>(node: ts::Node<'t>, field: &str) -> Vec<ts::Node<'t>> {
    let mut found = sci_uast::fields(node, field);
    found.retain(|n| !silent(*n));
    found
}

fn get<'t>(node: ts::Node<'t>, field: &str) -> Option<ts::Node<'t>> {
    let first = node.child_by_field_name(field)?;
    if first.is_named() && !silent(first) {
        return Some(first);
    }
    fields(node, field).into_iter().next()
}

fn operator(text: &str) -> Op {
    match text {
        "+" => Op::Add,
        "-" => Op::Sub,
        "*" => Op::Mul,
        "/" => Op::Div,
        "%" => Op::Mod,
        "**" => Op::Pow,
        "<<" => Op::Shl,
        ">>" => Op::Shr,
        "&" => Op::BitAnd,
        "|" => Op::BitOr,
        "^" => Op::BitXor,
        "&&" | "and" => Op::And,
        "||" | "or" => Op::Or,
        "==" => Op::Eq,
        "!=" => Op::Ne,
        "<" => Op::Lt,
        "<=" => Op::Le,
        ">" => Op::Gt,
        ">=" => Op::Ge,
        "<=>" => Op::Cmp,
        // `pattern === x`: does the pattern match?
        "=~" | "===" => Op::Match,
        "!~" => Op::NotMatch,
        _ => Op::None,
    }
}

/// `A::B` is `A.B`.
fn path(text: &str) -> String {
    let spelled: String = text.split_whitespace().collect();
    spelled.trim_start_matches("::").replace("::", ".")
}

fn suffixed(text: &str) -> bool {
    text.ends_with(['?', '!'])
}

/// The text of a string without holes or escapes.
fn plain<'a>(cx: &Cx<'a>, node: ts::Node<'_>) -> Option<&'a str> {
    match named(node).as_slice() {
        [only] if node.kind() == "string" && only.kind() == "string_content" => {
            Some(cx.text(*only))
        }
        _ => None,
    }
}

/// The key of a pair that names a keyword argument or a symbol: `a:`, `:a =>`.
fn key<'a>(cx: &Cx<'a>, pair: ts::Node<'_>) -> Option<&'a str> {
    let key = get(pair, "key")?;
    match key.kind() {
        "hash_key_symbol" => Some(cx.text(key)),
        "simple_symbol" => cx.text(key).strip_prefix(':'),
        "string" if has_token(pair, ":") => plain(cx, key),
        _ => None,
    }
}

/// `require "a/b"`: the module it loads.
fn required(cx: &Cx<'_>, call: ts::Node<'_>) -> Option<String> {
    if call.kind() != "call" || get(call, "receiver").is_some() || get(call, "block").is_some() {
        return None;
    }
    let method = cx.text(get(call, "method")?);
    if !matches!(method, "require" | "require_relative") {
        return None;
    }
    let arguments = named(get(call, "arguments")?);
    let [only] = arguments.as_slice() else {
        return None;
    };
    let file = plain(cx, *only)?;
    Some(if file.starts_with(['.', '/']) {
        file.to_owned()
    } else if method == "require_relative" {
        format!("./{file}")
    } else {
        file.trim_end_matches(".rb").replace('/', ".")
    })
}

/// `raise X`, bare or not. `fail` is too common a name to read it bare.
fn raises(cx: &Cx<'_>, node: ts::Node<'_>) -> bool {
    match node.kind() {
        "identifier" => cx.text(node) == "raise",
        "call" if get(node, "receiver").is_none() && get(node, "block").is_none() => {
            get(node, "arguments").is_some()
                && get(node, "method").is_some_and(|m| matches!(cx.text(m), "raise" | "fail"))
        }
        _ => false,
    }
}

/// Does the last statement of a function give its value as a whole? If not, it
/// has none (loops, jumps, definitions) or hands the question to its branches.
fn returned(cx: &Cx<'_>, node: ts::Node<'_>) -> bool {
    match node.kind() {
        "if" | "unless" | "elsif" | "if_modifier" | "unless_modifier" | "rescue_modifier"
        | "case" | "case_match" | "begin" | "return" | "break" | "next" | "redo" | "retry"
        | "while" | "until" | "while_modifier" | "until_modifier" | "for" | "assignment"
        | "match_pattern" | "method" | "singleton_method" | "class" | "module" | "alias"
        | "undef" | "begin_block" | "end_block" | "ERROR" => false,
        "parenthesized_statements" => named(node).len() != 1,
        // `@x ||= f` is written last for its value, `n += 1` for its effect.
        "operator_assignment" => has_token(node, "||="),
        "identifier" | "call" => !raises(cx, node) && required(cx, node).is_none(),
        _ => true,
    }
}

impl Reader<'_> {
    fn visit(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
        self.read(cx, node, role, Use::Value);
    }

    fn read(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, used: Use) {
        cx.nested(role, node, |cx| {
            if used == Use::Tail && returned(cx, node) {
                cx.open(Kind::Return, role, node);
                self.dispatch(cx, node, Role::Value, Use::Value);
                cx.close();
            } else {
                self.dispatch(cx, node, role, used);
            }
        });
    }

    /// A child the contract requires: a broken file may lack it.
    fn field(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, name: &str, role: Role) {
        match get(node, name) {
            Some(child) => self.visit(cx, child, role),
            None => {
                cx.b.open(Kind::Unread, role, node.end_byte(), node.end_byte());
                cx.close();
            }
        }
    }

    fn node(
        &self,
        cx: &mut Cx<'_>,
        kind: Kind,
        node: ts::Node<'_>,
        role: Role,
        each: Role,
    ) -> NodeId {
        let id = cx.open(kind, role, node);
        for child in named(node) {
            self.visit(cx, child, each);
        }
        cx.close();
        id
    }

    fn statements(&self, cx: &mut Cx<'_>, nodes: &[ts::Node<'_>], used: Use) {
        for (i, node) in nodes.iter().enumerate() {
            let last = i + 1 == nodes.len();
            self.visibility(cx, *node);
            self.read(
                cx,
                *node,
                Role::Child,
                if last { used } else { Use::Statement },
            );
        }
    }

    /// A bare `private` changes the methods that follow.
    fn visibility(&self, cx: &Cx<'_>, node: ts::Node<'_>) {
        if node.kind() == "identifier" {
            let flags = self.members.get();
            self.members.set(match cx.text(node) {
                "private" | "protected" => flags | flag::PRIVATE,
                "public" => flags & !flag::PRIVATE,
                "module_function" => flags | flag::STATIC,
                _ => flags,
            });
        }
    }

    /// `nodes` in a `Block`; empty at the end of `at` when there are none.
    fn block(
        &self,
        cx: &mut Cx<'_>,
        nodes: &[ts::Node<'_>],
        at: ts::Node<'_>,
        role: Role,
        used: Use,
    ) {
        let start = nodes.first().map_or(at.end_byte(), |n| n.start_byte());
        let end = nodes.last().map_or(start, |n| n.end_byte());
        let id = cx.b.open(Kind::Block, role, start, end);
        if used == Use::Value {
            cx.flag(id, flag::VALUED);
        }
        self.statements(cx, nodes, used);
        cx.close();
    }

    /// One arm of a conditional: the bare expression when its value is used.
    fn branch(
        &self,
        cx: &mut Cx<'_>,
        body: Option<ts::Node<'_>>,
        at: ts::Node<'_>,
        role: Role,
        used: Use,
    ) {
        match (body.map(named).unwrap_or_default().as_slice(), used) {
            ([only], Use::Value) => self.visit(cx, *only, role),
            (nodes, _) => self.block(cx, nodes, body.unwrap_or(at), role, used),
        }
    }

    /// The body of a definition or a block, with its own `rescue` clauses.
    fn body(&self, cx: &mut Cx<'_>, body: Option<ts::Node<'_>>, at: ts::Node<'_>, used: Use) {
        // An error next to the body still holds healthy definitions.
        let mut cursor = at.walk();
        let stray: Vec<_> = at
            .named_children(&mut cursor)
            .filter(|n| n.is_error())
            .collect();
        let start = body.map_or(at.end_byte(), |b| b.start_byte());
        let end = body.map_or(start, |b| b.end_byte());
        cx.b.open(Kind::Block, Role::Body, start, end);
        self.statements(cx, &stray, Use::Statement);
        match body {
            Some(body) if clauses(body) => self.attempt(cx, body, Role::Child, used),
            Some(body) if matches!(body.kind(), "body_statement" | "block_body") => {
                self.statements(cx, &named(body), used)
            }
            Some(body) => self.read(cx, body, Role::Child, used),
            None => {}
        }
        cx.close();
    }

    /// Statements followed by `rescue`, `else`, `ensure`.
    fn attempt(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, used: Use) {
        let id = cx.open(Kind::Try, role, node);
        if used == Use::Value {
            cx.flag(id, flag::VALUED);
        }
        let (parts, body): (Vec<_>, Vec<_>) = named(node)
            .into_iter()
            .partition(|n| matches!(n.kind(), "rescue" | "else" | "ensure"));
        let otherwise = parts.iter().any(|n| n.kind() == "else");
        let main = if otherwise { Use::Statement } else { used };
        self.block(cx, &body, node, Role::Body, main);
        for part in parts {
            match part.kind() {
                "else" => self.block(cx, &named(part), part, Role::Else, used),
                "ensure" => self.block(cx, &named(part), part, Role::Finally, Use::Statement),
                _ => {
                    cx.open(Kind::Catch, Role::Catch, part);
                    for list in fields(part, "exceptions") {
                        for class in named(list) {
                            self.caught(cx, class);
                        }
                    }
                    for variable in fields(part, "variable") {
                        for target in named(variable) {
                            self.visit(cx, target, Role::Target);
                        }
                    }
                    let body = get(part, "body");
                    let nodes = body.map(named).unwrap_or_default();
                    self.block(cx, &nodes, body.unwrap_or(part), Role::Body, used);
                    cx.close();
                }
            }
        }
        cx.close();
    }

    fn caught(&self, cx: &mut Cx<'_>, node: ts::Node<'_>) {
        let id = cx.open(Kind::Type, Role::Type, node);
        let text = cx.spelled(node);
        cx.name(id, &text);
        // `rescue *ERRORS`, `rescue errors_of(x)`: computed, not a type name.
        if !matches!(node.kind(), "constant" | "scope_resolution") {
            self.visit(cx, node, Role::Child);
        }
        cx.close();
    }

    fn condition(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, negated: bool, role: Role) {
        if !negated {
            return self.field(cx, node, "condition", role);
        }
        let id = cx.open(Kind::Unary, role, get(node, "condition").unwrap_or(node));
        cx.op(id, Op::Not);
        self.field(cx, node, "condition", Role::Value);
        cx.close();
    }

    /// Call arguments, or the elements of a literal when `keywords` is false.
    /// Pairs without braces are one `Map`, except `name: value` in a call.
    fn arguments(&self, cx: &mut Cx<'_>, nodes: &[ts::Node<'_>], role: Role, keywords: bool) {
        let entry = |cx: &Cx<'_>, node: ts::Node<'_>| match node.kind() {
            "pair" => !keywords || key(cx, node).is_none(),
            "hash_splat_argument" => !keywords,
            _ => false,
        };
        let mut rest = nodes;
        while let Some(first) = rest.first() {
            let run = rest.iter().take_while(|n| entry(cx, **n)).count();
            if run > 0 {
                let end = rest[run - 1].end_byte();
                cx.b.open(Kind::Map, role, first.start_byte(), end);
                for pair in &rest[..run] {
                    self.visit(cx, *pair, Role::Child);
                }
                cx.close();
            } else if first.kind() == "pair" {
                self.pair(cx, *first, role, Kind::NamedArg);
            } else {
                self.visit(cx, *first, role);
            }
            rest = &rest[run.max(1)..];
        }
    }

    fn pair(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, kind: Kind) {
        let id = cx.open(kind, role, node);
        match key(cx, node) {
            Some(text) => cx.name(id, text),
            None => self.field(cx, node, "key", Role::Key),
        }
        match (get(node, "value"), get(node, "key")) {
            // `f(x:)` is `f(x: x)`.
            (None, Some(name)) => {
                let text = cx.text(name);
                cx.leaf(Kind::Name, Role::Value, name, text);
            }
            _ => self.field(cx, node, "value", Role::Value),
        }
        cx.close();
    }

    /// `return a, b` returns one tuple.
    fn jump(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, kind: Kind) {
        cx.open(kind, role, node);
        let list = named(node).into_iter().find(|n| !n.is_error());
        let values = list.map(named).unwrap_or_default();
        if let (Some(list), true) = (list, values.len() > 1) {
            cx.open(Kind::Tuple, Role::Value, list);
            self.arguments(cx, &values, Role::Child, false);
            cx.close();
        } else {
            self.arguments(cx, &values, Role::Value, false);
        }
        cx.close();
    }

    /// `*`, `&`, `...` alone forward the parameter of the same spelling.
    fn prefixed(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, kind: Kind, op: Op) {
        let id = cx.open(kind, role, node);
        cx.op(id, op);
        match named(node).first() {
            Some(value) => self.visit(cx, *value, Role::Value),
            None => {
                // A bare comma stands for the rest of an array pattern.
                let text = cx.text(node).replace(',', "*");
                cx.leaf(Kind::Name, Role::Value, node, &text);
            }
        }
        cx.close();
    }

    fn targets(&self, cx: &mut Cx<'_>, node: ts::Node<'_>) {
        let list = named(node);
        if node.kind() == "left_assignment_list" && list.len() > 1 {
            for target in list {
                self.visit(cx, target, Role::Target);
            }
        } else {
            self.visit(cx, node, Role::Target);
        }
    }

    fn call(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
        let (receiver, method) = (get(node, "receiver"), get(node, "method"));
        let (arguments, block) = (get(node, "arguments"), get(node, "block"));
        if let Some(module) = required(cx, node) {
            let id = cx.open(Kind::Import, role, node);
            cx.name(id, &module);
            return cx.close();
        }
        if raises(cx, node) {
            cx.open(Kind::Throw, role, node);
            let values = arguments.map(named).unwrap_or_default();
            self.arguments(cx, &values, Role::Value, true);
            return cx.close();
        }
        let text = method.map_or("", |m| cx.text(m));
        // `a.b` may be an attribute as well as a call: the resolver decides.
        // `a.b?` and `A.new` can only be calls.
        let called = arguments.is_some()
            || block.is_some()
            || receiver.is_none()
            || suffixed(text)
            || text == "new";
        if called {
            let id = cx.open(Kind::Call, role, node);
            // `attr_reader :a` in `class << self` declares on the class.
            if receiver.is_none() && self.members.get() & flag::STATIC != 0 {
                cx.flag(id, flag::STATIC);
            }
        }
        let place = if called { Role::Callee } else { role };
        match (receiver, method) {
            (Some(receiver), Some(method)) => {
                let (start, end) = (receiver.start_byte(), method.end_byte());
                let id = cx.b.open(Kind::Member, place, start, end);
                cx.name(id, text);
                if has_token(node, "&.") {
                    cx.flag(id, flag::OPTIONAL);
                }
                self.visit(cx, receiver, Role::Object);
                cx.close();
            }
            // `f.(x)`
            (Some(receiver), None) => self.visit(cx, receiver, place),
            (None, Some(method)) => match method.kind() {
                "super" => {
                    cx.open(Kind::Super, place, method);
                    cx.close();
                }
                "identifier" | "constant" => {
                    cx.leaf(Kind::Name, place, method, text);
                }
                _ => self.visit(cx, method, place),
            },
            (None, None) => self.field(cx, node, "method", place),
        }
        if !called {
            return;
        }
        if arguments.is_none() && text == "super" && receiver.is_none() {
            forwarded(cx, node);
        }
        let list = arguments.map(named).unwrap_or_default();
        self.arguments(cx, &list, Role::Arg, true);
        if let Some(block) = block {
            self.visit(cx, block, Role::Arg);
        }
        cx.close();
        if receiver.is_none() {
            self.declared(cx, text, &list);
        }
    }

    /// `private :a, :b` after the methods it names, `private def a`.
    fn declared(&self, cx: &mut Cx<'_>, method: &str, arguments: &[ts::Node<'_>]) {
        let (only, flags) = match method {
            "private" | "protected" => (0, flag::PRIVATE),
            "private_class_method" => (flag::STATIC, flag::PRIVATE),
            "module_function" => (0, flag::STATIC),
            _ => return,
        };
        for argument in arguments {
            let name = match argument.kind() {
                "simple_symbol" => &cx.text(*argument)[1..],
                "string" => plain(cx, *argument).unwrap_or(""),
                "method" | "singleton_method" => get(*argument, "name").map_or("", |n| cx.text(n)),
                _ => continue,
            };
            let sym = cx.b.sym(name);
            for id in self.methods.borrow().iter() {
                let found = cx.b.edit(*id);
                if found.sym == sym && found.flags & flag::STATIC == only {
                    found.flags |= flags;
                }
            }
        }
    }

    /// A class, module or `class << x` body: its `def`s are methods.
    fn members(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, flags: u16, splice: bool) {
        let outer = self.members.replace(flag::METHOD | flags);
        let methods = self.methods.take();
        let body = get(node, "body");
        if splice {
            let nodes = body.map(named).unwrap_or_default();
            self.statements(cx, &nodes, Use::Statement);
        } else {
            self.body(cx, body, node, Use::Statement);
        }
        self.methods.replace(methods);
        self.members.set(outer);
    }

    fn method(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
        let id = cx.open(Kind::Function, role, node);
        let name = get(node, "name").map_or("", |n| cx.text(n));
        let mut flags = self.members.get();
        let mut full = name.trim_start_matches(':').to_owned();
        if let Some(object) = get(node, "object") {
            // A bare `private` does not reach `def self.x`.
            flags = flags & !flag::PRIVATE | flag::STATIC | flag::METHOD;
            if object.kind() != "self" {
                full = format!("{}.{full}", path(cx.text(object)));
            }
        } else if name == "initialize" && flags & flag::METHOD != 0 {
            flags |= flag::CONSTRUCTOR;
        }
        let setter = get(node, "name").is_some_and(|n| n.kind() == "setter");
        if setter {
            flags |= flag::ACCESSOR;
        }
        cx.name(id, &full);
        cx.flag(id, flags);
        self.methods.borrow_mut().push(id);
        let outer = self.members.replace(0);
        if let Some(list) = get(node, "parameters") {
            self.parameters(cx, list);
        }
        // Nobody reads the value of a constructor or of a setter.
        let mute = setter || flags & flag::CONSTRUCTOR != 0;
        let used = if mute { Use::Statement } else { Use::Tail };
        self.body(cx, get(node, "body"), node, used);
        self.members.set(outer);
        cx.close();
    }

    /// `{ |x| … }`, `do |x| … end`, `->(x) { … }`.
    fn lambda(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) {
        let id = cx.open(Kind::Function, role, node);
        cx.flag(id, flag::LAMBDA);
        let inner = match get(node, "body") {
            Some(body) if node.kind() == "lambda" => body,
            _ => node,
        };
        let list = get(node, "parameters").or_else(|| get(inner, "parameters"));
        let body = get(inner, "body");
        let mut locals = Vec::new();
        if let Some(list) = list {
            self.parameters(cx, list);
            locals = fields(list, "locals");
        } else if let Some(body) = body {
            for name in implicit(cx, body) {
                let at = inner.start_byte();
                cx.b.leaf(Kind::Param, Role::Param, at, at, &name);
            }
        }
        // `|x; y|`: `y` is a fresh local.
        if locals.is_empty() {
            self.body(cx, body, inner, Use::Tail);
        } else {
            cx.open(Kind::Block, Role::Body, inner);
            for local in locals {
                cx.open(Kind::Let, Role::Child, local);
                self.visit(cx, local, Role::Target);
                cx.close();
            }
            match body {
                Some(body) if clauses(body) => self.attempt(cx, body, Role::Child, Use::Tail),
                Some(body) => self.statements(cx, &named(body), Use::Tail),
                None => {}
            }
            cx.close();
        }
        cx.close();
    }

    fn parameters(&self, cx: &mut Cx<'_>, list: ts::Node<'_>) {
        let locals = fields(list, "locals");
        for node in named(list).into_iter().filter(|n| !locals.contains(n)) {
            if node.is_error() {
                continue;
            }
            let id = cx.open(Kind::Param, Role::Param, node);
            match node.kind() {
                "destructured_parameter" => self.visit(cx, node, Role::Pattern),
                _ => {
                    let text = cx.text(get(node, "name").unwrap_or(node));
                    cx.name(id, text);
                }
            }
            match node.kind() {
                "splat_parameter" | "forward_parameter" => cx.flag(id, flag::VARIADIC),
                "hash_splat_parameter" => {
                    cx.flag(id, flag::VARIADIC);
                    cx.op(id, Op::MapOf);
                }
                "block_parameter" => cx.op(id, Op::Ref),
                _ => {}
            }
            if let Some(value) = get(node, "value") {
                self.visit(cx, value, Role::Default);
            }
            cx.close();
        }
    }

    fn dispatch(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role, used: Use) {
        let valued = |cx: &mut Cx<'_>, id: NodeId| {
            if used == Use::Value {
                cx.flag(id, flag::VALUED);
            }
        };
        match node.kind() {
            // Transparent wrappers.
            "parenthesized_statements" => match named(node).as_slice() {
                [only] => self.read(cx, *only, role, used),
                nodes => self.block(cx, nodes, node, role, used),
            },
            "begin" if clauses(node) => self.attempt(cx, node, role, used),
            "begin" => self.branch(cx, Some(node), node, role, used),
            "pattern" | "parenthesized_pattern" => match named(node).as_slice() {
                [only] => self.visit(cx, *only, role),
                _ => {
                    self.node(cx, Kind::Tuple, node, role, Role::Child);
                }
            },

            // Declarations.
            "method" | "singleton_method" => self.method(cx, node, role),
            "class" | "module" => {
                let id = cx.open(Kind::Class, role, node);
                let name = get(node, "name").map_or("", |n| cx.text(n));
                cx.name(id, &path(name));
                let class = node.kind() == "class";
                cx.op(id, if class { Op::Struct } else { Op::Namespace });
                for base in fields(node, "superclass").into_iter().flat_map(named) {
                    self.visit(cx, base, Role::Base);
                }
                self.members(cx, node, 0, false);
                cx.close();
            }
            "singleton_class" => {
                let own = get(node, "value").is_some_and(|v| v.kind() == "self");
                let within = self.members.get() & flag::METHOD != 0;
                if own && within && used == Use::Statement {
                    // Same meaning as `def self.x` in the class around it.
                    return self.members(cx, node, flag::STATIC, true);
                }
                let id = cx.open(Kind::Class, role, node);
                let name = get(node, "value").map_or("", |n| cx.text(n));
                cx.name(id, &path(name));
                cx.op(id, Op::Impl);
                valued(cx, id);
                self.field(cx, node, "value", Role::Base);
                self.members(cx, node, flag::STATIC, false);
                cx.close();
            }
            "lambda" | "block" | "do_block" => self.lambda(cx, node, role),
            "alias" => {
                let id = cx.open(Kind::Let, role, node);
                cx.op(id, Op::Alias);
                self.field(cx, node, "name", Role::Target);
                self.field(cx, node, "alias", Role::Value);
                cx.close();
            }
            "undef" => {
                self.node(cx, Kind::Delete, node, role, Role::Value);
            }
            "begin_block" => self.block(cx, &named(node), node, role, Use::Statement),
            "end_block" => {
                cx.open(Kind::Defer, role, node);
                self.block(cx, &named(node), node, Role::Value, Use::Statement);
                cx.close();
            }

            // Assignments.
            "assignment" => {
                let id = cx.open(Kind::Assign, role, node);
                valued(cx, id);
                match get(node, "left") {
                    Some(left) => self.targets(cx, left),
                    None => self.field(cx, node, "left", Role::Target),
                }
                match get(node, "right") {
                    // `a = *b` builds an array, like `a = *b, c`.
                    Some(splat) if splat.kind() == "splat_argument" => {
                        cx.open(Kind::Tuple, Role::Value, splat);
                        self.visit(cx, splat, Role::Child);
                        cx.close();
                    }
                    _ => self.field(cx, node, "right", Role::Value),
                }
                cx.close();
            }
            "operator_assignment" => {
                let id = cx.open(Kind::Assign, role, node);
                let op = node.child_by_field_name("operator");
                let op = op.map_or("", |o| cx.text(o)).trim_end_matches('=');
                cx.op(id, operator(op));
                valued(cx, id);
                self.field(cx, node, "left", Role::Target);
                self.field(cx, node, "right", Role::Value);
                cx.close();
            }
            // `config => { name: }`
            "match_pattern" => {
                let id = cx.open(Kind::Assign, role, node);
                valued(cx, id);
                self.field(cx, node, "pattern", Role::Target);
                self.field(cx, node, "value", Role::Value);
                cx.close();
            }
            "left_assignment_list"
            | "destructured_left_assignment"
            | "right_assignment_list"
            | "destructured_parameter" => {
                self.node(cx, Kind::Tuple, node, role, Role::Child);
            }

            // Control.
            "if" | "unless" | "elsif" => {
                let id = cx.open(Kind::If, role, node);
                valued(cx, id);
                self.condition(cx, node, node.kind() == "unless", Role::Cond);
                self.branch(cx, get(node, "consequence"), node, Role::Then, used);
                match get(node, "alternative") {
                    Some(next) if next.kind() == "elsif" => self.read(cx, next, Role::Else, used),
                    Some(next) => self.branch(cx, Some(next), next, Role::Else, used),
                    None => {}
                }
                cx.close();
            }
            "if_modifier" | "unless_modifier" => {
                let id = cx.open(Kind::If, role, node);
                valued(cx, id);
                self.condition(cx, node, node.kind() == "unless_modifier", Role::Cond);
                match get(node, "body") {
                    Some(body) if used == Use::Value => self.visit(cx, body, Role::Then),
                    body => self.block(cx, body.as_slice(), node, Role::Then, used),
                }
                cx.close();
            }
            "conditional" => {
                let id = cx.open(Kind::If, role, node);
                cx.flag(id, flag::VALUED);
                self.field(cx, node, "condition", Role::Cond);
                self.field(cx, node, "consequence", Role::Then);
                self.field(cx, node, "alternative", Role::Else);
                cx.close();
            }
            "while" | "until" | "while_modifier" | "until_modifier" => {
                let id = cx.open(Kind::Loop, role, node);
                let body = get(node, "body");
                // `begin … end while x` runs once before the test.
                let after = body.is_some_and(|b| b.kind() == "begin");
                cx.op(id, if after { Op::DoWhile } else { Op::While });
                self.condition(cx, node, node.kind().starts_with("until"), Role::Cond);
                match body {
                    Some(body) if body.kind() == "do" || after && !clauses(body) => {
                        self.block(cx, &named(body), body, Role::Body, Use::Statement)
                    }
                    body => self.block(cx, body.as_slice(), node, Role::Body, Use::Statement),
                }
                cx.close();
            }
            "for" => {
                let id = cx.open(Kind::Loop, role, node);
                cx.op(id, Op::ForEach);
                if let Some(left) = get(node, "pattern") {
                    self.targets(cx, left);
                }
                for iter in fields(node, "value").into_iter().flat_map(named) {
                    self.visit(cx, iter, Role::Iter);
                }
                let body = get(node, "body");
                let nodes = body.map(named).unwrap_or_default();
                self.block(cx, &nodes, node, Role::Body, Use::Statement);
                cx.close();
            }
            "break" => self.jump(cx, node, role, Kind::Break),
            "next" => self.jump(cx, node, role, Kind::Continue),
            "return" => self.jump(cx, node, role, Kind::Return),
            // Back to the start of the `begin` or of the turn.
            "redo" | "retry" => {
                cx.leaf(Kind::Goto, role, node, node.kind());
            }
            "yield" => {
                cx.open(Kind::Yield, role, node);
                let values: Vec<_> = named(node).into_iter().flat_map(named).collect();
                self.arguments(cx, &values, Role::Value, true);
                cx.close();
            }
            "rescue_modifier" => {
                let id = cx.open(Kind::Try, role, node);
                valued(cx, id);
                let part = |name| get(node, name);
                self.block(cx, part("body").as_slice(), node, Role::Body, used);
                let handler = part("handler");
                cx.open(Kind::Catch, Role::Catch, handler.unwrap_or(node));
                self.block(cx, handler.as_slice(), node, Role::Body, used);
                cx.close();
                cx.close();
            }
            "case" | "case_match" => self.switch(cx, node, role, used),

            // Names and access.
            "identifier" if raises(cx, node) => {
                cx.open(Kind::Throw, role, node);
                cx.close();
            }
            "identifier" | "constant" | "global_variable" | "operator" | "setter" | "line"
            | "file" | "encoding" => {
                let text = cx.text(node);
                cx.leaf(Kind::Name, role, node, text);
            }
            "self" => {
                cx.open(Kind::This, role, node);
                cx.close();
            }
            // Bare, it passes on the arguments of the method.
            "super" => {
                cx.open(Kind::Call, role, node);
                cx.open(Kind::Super, Role::Callee, node);
                cx.close();
                forwarded(cx, node);
                cx.close();
            }
            "instance_variable" | "class_variable" => {
                let id = cx.open(Kind::Member, role, node);
                let text = cx.text(node);
                let class = text.starts_with("@@");
                cx.name(id, if class { text } else { &text[1..] });
                let (start, sigil) = (node.start_byte(), if class { 2 } else { 1 });
                cx.b.open(Kind::This, Role::Object, start, start + sigil);
                cx.close();
                cx.close();
            }
            "scope_resolution" => {
                let id = cx.open(Kind::Member, role, node);
                let name = get(node, "name").map_or("", |n| cx.text(n));
                cx.name(id, name);
                if let Some(scope) = get(node, "scope") {
                    self.visit(cx, scope, Role::Object);
                }
                cx.close();
            }
            "element_reference" => {
                let object = get(node, "object");
                let block = get(node, "block");
                let mut list = named(node);
                list.retain(|n| Some(*n) != object && Some(*n) != block);
                if let Some(block) = block {
                    // `x[1] { … }`
                    cx.open(Kind::Call, role, node);
                    let id = cx.open(Kind::Member, Role::Callee, object.unwrap_or(node));
                    cx.name(id, "[]");
                    self.field(cx, node, "object", Role::Object);
                    cx.close();
                    self.arguments(cx, &list, Role::Arg, true);
                    self.visit(cx, block, Role::Arg);
                } else {
                    cx.open(Kind::Index, role, node);
                    self.field(cx, node, "object", Role::Object);
                    self.arguments(cx, &list, Role::Index, false);
                }
                cx.close();
            }

            // Calls.
            "call" => self.call(cx, node, role),
            "splat_argument" | "splat_parameter" | "rest_assignment" | "forward_argument" => {
                self.prefixed(cx, node, role, Kind::Spread, Op::None)
            }
            // No other key: `**nil`.
            "hash_splat_nil" => {
                let id = cx.open(Kind::Spread, role, node);
                cx.op(id, Op::MapOf);
                let (start, end) = (node.end_byte() - "nil".len(), node.end_byte());
                let id = cx.b.leaf(Kind::Literal, Role::Value, start, end, "nil");
                cx.op(id, Op::Null);
                cx.close();
            }
            "hash_splat_argument" | "hash_splat_parameter" => {
                self.prefixed(cx, node, role, Kind::Spread, Op::MapOf)
            }
            "block_argument" => self.prefixed(cx, node, role, Kind::Unary, Op::Ref),

            // Operators.
            "binary" => {
                let id = cx.open(Kind::Binary, role, node);
                let op = node.child_by_field_name("operator");
                let op = operator(op.map_or("", |o| cx.text(o)));
                cx.op(id, op);
                self.field(cx, node, "left", Role::Left);
                self.field(cx, node, "right", Role::Right);
                cx.close();
            }
            "unary" => {
                let id = cx.open(Kind::Unary, role, node);
                let op = node.child_by_field_name("operator");
                let op = match op.map_or("", |o| cx.text(o)) {
                    "-" => Op::Neg,
                    "+" => Op::Pos,
                    "~" => Op::BitNot,
                    "defined?" => Op::Defined,
                    _ => Op::Not,
                };
                cx.op(id, op);
                self.field(cx, node, "operand", Role::Value);
                cx.close();
            }
            "range" => {
                let id = cx.open(Kind::Range, role, node);
                if !has_token(node, "...") {
                    cx.flag(id, flag::INCLUSIVE);
                }
                for (name, role) in [("begin", Role::Lo), ("end", Role::Hi)] {
                    if let Some(bound) = get(node, name) {
                        self.visit(cx, bound, role);
                    }
                }
                cx.close();
            }

            _ if self.literal(cx, node, role) || self.pattern(cx, node, role) => {}
            _ => cx.opaque(role, node, |cx| {
                for child in named(node) {
                    self.fragment(cx, child);
                }
            }),
        }
    }

    /// A piece of a construct the grammar lost: its statements still count.
    fn fragment(&self, cx: &mut Cx<'_>, node: ts::Node<'_>) {
        match node.kind() {
            "body_statement" | "block_body" | "then" | "do" | "else" | "elsif" | "ensure"
            | "rescue" | "when" | "in" | "in_clause" | "superclass" | "exceptions"
            | "exception_variable" | "argument_list" | "method_parameters" | "block_parameters"
            | "lambda_parameters" | "interpolation" | "if_guard" | "unless_guard" => {
                cx.nested(Role::Child, node, |cx| {
                    for child in named(node) {
                        self.fragment(cx, child);
                    }
                })
            }
            "string_content" | "escape_sequence" | "heredoc_content" | "heredoc_end" => {}
            "optional_parameter" | "keyword_parameter" | "block_parameter" => {
                if let Some(name) = get(node, "name") {
                    self.visit(cx, name, Role::Child);
                }
                if let Some(value) = get(node, "value") {
                    self.visit(cx, value, Role::Child);
                }
            }
            _ => self.visit(cx, node, Role::Child),
        }
    }
}

/// `super` alone: `super(...)`.
fn forwarded(cx: &mut Cx<'_>, node: ts::Node<'_>) {
    let at = node.start_byte() + "super".len();
    cx.b.open(Kind::Spread, Role::Arg, at, at);
    cx.b.leaf(Kind::Name, Role::Value, at, at, "...");
    cx.close();
}

fn clauses(node: ts::Node<'_>) -> bool {
    matches!(node.kind(), "body_statement" | "begin")
        && named(node)
            .iter()
            .any(|n| matches!(n.kind(), "rescue" | "else" | "ensure"))
}

/// Parameters a block uses without naming them: `_1`, `_2`, `it`.
fn implicit(cx: &Cx<'_>, body: ts::Node<'_>) -> Vec<String> {
    let (mut count, mut it) = (0, false);
    let mut cursor = body.walk();
    'walk: loop {
        let node = cursor.node();
        if node.kind() == "identifier" && cursor.field_name() != Some("method") {
            match cx.text(node).as_bytes() {
                b"it" => it = true,
                [b'_', n @ b'1'..=b'9'] => count = count.max(n - b'0'),
                _ => {}
            }
        }
        // Another block has its own.
        let inner = matches!(node.kind(), "block" | "do_block" | "lambda" | "method");
        if !inner && cursor.goto_first_child() {
            continue;
        }
        while cursor.node() == body || !cursor.goto_next_sibling() {
            if cursor.node() == body || !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    match (count, it) {
        (0, true) => vec!["it".to_owned()],
        _ => (1..=count).map(|n| format!("_{n}")).collect(),
    }
}
