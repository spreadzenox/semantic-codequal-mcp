//! From one tree to one [`Unit`].
mod csharp;

use crate::doc::{self, Doc};
use crate::lang::{self, php};
use crate::rules::{Bare, Each, Rules};
use crate::unit::*;
use crate::written::Written;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Sym, Tree, NONE};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[path = "lang/script/read.rs"]
mod script;
use crate::lang::script::types as script_types;

#[path = "lang/ruby/read.rs"]
mod ruby;

/// Past this many parts an expression says nothing useful any more.
const MAX_PARTS: u32 = 120;
const MAX_NESTING: u32 = 64;
const MAX_ARGS: usize = 12;
/// Set on the symbol of a variable where the language spells it `$x`.
const VARIABLE: Sym = 1 << 31;

#[derive(Clone, Debug)]
enum Step {
    At(u16),
    Field(Name),
    Elem,
    Key,
    /// What the key gives.
    Value,
    Enter,
}

#[derive(Clone, Debug)]
enum Src {
    Value(NodeId),
    /// Put into the list the name holds, this many levels deep.
    Added(NodeId, u32),
    Written(Vec<NodeId>),
    /// Another name for this written type.
    Alias(NodeId),
    Is(Ex),
}

#[derive(Clone, Debug)]
struct Bind {
    /// Statement that binds, and first node where the binding holds.
    stmt: NodeId,
    from: NodeId,
    src: Src,
    path: Vec<Step>,
}

struct Reader<'a> {
    tree: &'a Tree,
    source: &'a str,
    rules: Rules,
    parents: Vec<NodeId>,
    /// Innermost scope around each node, itself excluded.
    scope: Vec<NodeId>,
    /// Innermost function around each node, itself excluded; `NONE` at top level.
    inside: Vec<u32>,
    class_of: HashMap<NodeId, u32>,
    fn_of: HashMap<NodeId, u32>,
    binds: HashMap<(NodeId, Sym), Vec<Bind>>,
    /// Names declared `global`, or `nonlocal` (true).
    globals: HashMap<(NodeId, Sym), bool>,
    fields: HashMap<(u32, Name), (Option<Ex>, Vec<NodeId>)>,
    field_order: Vec<(u32, Name)>,
    memo: HashMap<NodeId, (Ex, u32)>,
    busy: HashSet<NodeId>,
    call_of: HashMap<NodeId, u32>,
    /// Go: types without a name, by where they start.
    unnamed: HashMap<u32, u32>,
    /// Go: what `pkg.Name` is written with, and imports none of it fits.
    qualifiers: HashSet<&'a str>,
    unused: Vec<(NodeId, Name)>,
    /// Go: block, types and values of the last constant that had some.
    constant: (NodeId, Vec<NodeId>, Vec<NodeId>),
    go: bool,
    /// In a branch that never runs.
    dead: Vec<bool>,
    /// Some member is tested by `isinstance` in this file.
    tests: bool,
    docs: HashMap<NodeId, Doc>,
    /// Types a comment gives to the variables of the statement below it.
    said: HashMap<(NodeId, Sym), Written>,
    /// `$this->x[] = …`: what goes into a field that is a list.
    added: HashMap<(u32, Name), Vec<(NodeId, u32)>>,
    /// `save as _save` in the `use` of a trait: class, new name, old one.
    renamed: Vec<(u32, Name, NodeId)>,
    /// Statements of each block that prove something about what follows.
    guards: HashMap<NodeId, Arc<[NodeId]>>,
    unit: Unit,
    nesting: u32,
    script: script::Extra,
    ruby: ruby::Extra,
}

pub fn read(tree: &Tree, source: &str, path: &str, module: &str, library: bool) -> Unit {
    sci_uast::fuel::start(source.len());
    if matches!(tree.lang, Lang::C | Lang::Cpp) {
        return crate::lang::c::read::read(tree, source, path, module, library);
    }
    if tree.lang == Lang::Swift {
        return crate::lang::swift::read::read(tree, source, path, library);
    }
    if matches!(tree.lang, Lang::Java | Lang::Kotlin) {
        return crate::lang::jvm::read::read(tree, source, path, library);
    }
    let mut r = Reader {
        tree,
        source,
        rules: crate::rules::of(tree.lang),
        parents: tree.parents(),
        scope: vec![0; tree.nodes.len()],
        inside: vec![NONE; tree.nodes.len()],
        class_of: HashMap::new(),
        fn_of: HashMap::new(),
        binds: HashMap::new(),
        globals: HashMap::new(),
        fields: HashMap::new(),
        field_order: Vec::new(),
        memo: HashMap::new(),
        busy: HashSet::new(),
        call_of: HashMap::new(),
        unnamed: HashMap::new(),
        qualifiers: HashSet::new(),
        unused: Vec::new(),
        constant: (NONE, Vec::new(), Vec::new()),
        go: tree.lang == Lang::Go,
        dead: vec![false; tree.nodes.len()],
        tests: tree.lang == Lang::Python && tree.strings.iter().any(|s| s == "isinstance"),
        docs: HashMap::new(),
        said: HashMap::new(),
        added: HashMap::new(),
        renamed: Vec::new(),
        guards: HashMap::new(),
        nesting: 0,
        script: script::Extra::default(),
        ruby: ruby::Extra::default(),
        unit: Unit::new(tree.lang, path, module, library),
    };
    if is_script(tree.lang) {
        r.script();
        return r.unit;
    }
    if tree.lang == Lang::Ruby {
        r.ruby();
        return r.unit;
    }
    if r.go {
        r.qualifiers = crate::lang::go::qualifiers(source);
        r.unit.spare = !crate::lang::go::built(path, source);
        r.unit.apart = path.ends_with("_test.go") && tree.name(0).ends_with("_test");
    }
    if tree.lang == Lang::Python {
        r.bury();
    }
    r.declare();
    if tree.lang == Lang::Rust {
        r.rust();
        return r.unit;
    }
    r.bind_all();
    r.describe();
    r.unit
}

fn is_script(lang: Lang) -> bool {
    matches!(lang, Lang::TypeScript | Lang::JavaScript)
}

pub(crate) fn or(mut parts: Vec<Ex>) -> Ex {
    parts.dedup();
    if parts.len() == 1 {
        parts.remove(0)
    } else if parts.is_empty()
        // Overloads are many: `numpy.dot` has twenty.
        || parts.len() > 16 && !parts.iter().all(|p| matches!(p, Ex::Function(_)))
    {
        Ex::Unknown
    } else {
        Ex::Or(parts.into())
    }
}

/// The base as the comment spells it, type arguments included.
fn said_base(doc: &Doc, code: Written) -> Option<Written> {
    let last = |w: &Written| match w {
        Written::Named(n, _) => n.rsplit(['.', '\\']).next().map(str::to_owned),
        _ => None,
    };
    match (doc.bases.iter().find(|d| last(d) == last(&code))?, code) {
        (Written::Named(_, args), Written::Named(name, _)) => Some(Written::Named(name, args.clone())),
        _ => None,
    }
}

/// The written type, or the comment when it says more. A class named by the code
/// stands: comments grow old.
fn better(code: Option<Written>, said: Option<Written>) -> Written {
    match (code, said) {
        (None, Some(said)) | (Some(_), Some(said @ Written::Depends(..))) => said,
        (Some(code), Some(said)) => {
            let last = |n: &str| n.rsplit(['.', '\\']).next().map(str::to_owned);
            let same = match (&code, &said) {
                (Written::Named(a, none), Written::Named(b, args)) => {
                    none.is_empty() && !args.is_empty() && last(a) == last(b)
                }
                // `MockObject&T` where the code says `MockObject`.
                (Written::Named(a, _), Written::Or(parts)) => {
                    parts.iter().any(|p| matches!(p, Written::Named(b, _) if last(a) == last(b)))
                }
                _ => false,
            };
            if said != Written::Unknown && (same || php::vague(&code)) {
                said
            } else {
                code
            }
        }
        (code, None) => code.unwrap_or(Written::Unknown),
    }
}

impl Reader<'_> {
    fn rust(&mut self) {
        let tree = self.tree;
        self.unit.uses = lang::rust::read::outside(self.source);
        for id in lang::rust::read::calls(tree) {
            let (node, caller) = (tree.node(id), self.inside[id as usize]);
            // The checker reads the call; its name is for whoever has no answer.
            let callee = match tree.child(id, Role::Callee) {
                Some(c) if tree.node(c).kind == Kind::Member => {
                    Ex::Member(Ex::Unknown.into(), self.name_of(c))
                }
                _ => Ex::Unknown,
            };
            self.unit.calls.push(CallSite {
                node: id,
                span: (node.start, node.end),
                at: crate::unit::callee_at(tree, id),
                caller: (caller != NONE).then_some(caller),
                callee,
                args: Arc::new([]),
                new: false,
            });
        }
        for index in 0..self.unit.functions.len() {
            let params = tree.with_role(self.unit.functions[index].node, Role::Param);
            self.unit.functions[index].params = params
                .map(|p| ParamDecl {
                    variadic: tree.node(p).is(flag::VARIADIC),
                    ..ParamDecl::new(self.name_of(p))
                })
                .collect();
        }
        // `impl fmt::Debug for a::B` is about `B`.
        let short = |path: &mut Name| {
            if path.contains("::") {
                let parts = path.split('.').map(|p| p.rsplit("::").next().unwrap_or(p));
                *path = parts.collect::<Vec<_>>().join(".").into();
            }
        };
        for class in &mut self.unit.classes {
            short(&mut class.name);
            short(&mut class.path);
        }
        for function in &mut self.unit.functions {
            short(&mut function.path);
        }
        // `impl $Name { fn m }` of a macro: `$Name` is no owner to show. The
        // method was made by the macro; its path drops the metavariable segment.
        let mut made: Vec<usize> = Vec::new();
        for (i, function) in self.unit.functions.iter().enumerate() {
            if let Owner::Class(c) = &function.owner {
                if self.unit.classes.get(*c as usize).is_some_and(|class| class.name.contains('$')) {
                    made.push(i);
                }
            }
        }
        for i in made {
            let function = &mut self.unit.functions[i];
            function.flags |= flag::MACRO;
            let parts: Vec<&str> = function.path.split('.').collect();
            if parts.len() > 1 {
                let kept: Vec<&str> = parts.iter().enumerate().filter(|(at, part)| *at == parts.len() - 1 || !part.contains('$')).map(|(_, part)| *part).collect();
                function.path = kept.join(".").into();
            }
        }
        let rust = crate::lang::rust::read::read(tree, self.source, &self.fn_of, &self.class_of);
        self.unit.rust = Some(Box::new(rust));
    }

    fn sym(&self, text: &str) -> Name {
        text.into()
    }

    fn name_of(&self, id: NodeId) -> Name {
        self.tree.name(id).into()
    }

    /// Symbol of a name, marked when it is that of a variable.
    fn key(&self, id: NodeId) -> Sym {
        let node = self.tree.node(id);
        let marked = self.rules.sigil
            && node.sym != NONE
            && (node.kind == Kind::Param || self.source.as_bytes().get(node.start as usize) == Some(&b'$'));
        node.sym | if marked { VARIABLE } else { 0 }
    }

    fn spelled(&self, sym: Sym) -> Name {
        if sym & VARIABLE != 0 && sym != NONE {
            format!("${}", self.tree.text(sym & !VARIABLE)).into()
        } else {
            self.tree.text(sym).into()
        }
    }

    /// Name of the field or method a `Member` stands for.
    fn member_name(&self, id: NodeId) -> Name {
        if !self.rules.sigil {
            return self.name_of(id);
        }
        let after = self.source.get(self.tree.node(id).end as usize..).unwrap_or("");
        php::member(self.slice(id), self.tree.name(id), after).into()
    }

    fn slice(&self, id: NodeId) -> &str {
        let n = self.tree.node(id);
        self.source
            .get(n.start as usize..n.end as usize)
            .unwrap_or("")
    }

    fn is_scope(&self, id: NodeId) -> bool {
        match self.tree.node(id).kind {
            Kind::Module | Kind::Function | Kind::Class | Kind::Comp => true,
            // `if (!Try(out var x)) return;` leaves `x` to what follows.
            Kind::If if self.sharp() => false,
            // `namespace a { … }` declares for everybody.
            Kind::Block if id != 0 && self.namespace(self.parents[id as usize]) => false,
            Kind::Block
            | Kind::Loop
            | Kind::If
            | Kind::Case
            | Kind::Catch
            | Kind::With
            | Kind::Switch => self.rules.block_scope,
            _ => false,
        }
    }

    fn namespace(&self, id: NodeId) -> bool {
        self.tree.node(id).kind == Kind::Class && self.tree.node(id).op == Op::Namespace
    }

    /// Mark the branches written for another platform or an old version.
    fn bury(&mut self) {
        let tree = self.tree;
        for id in 1..tree.nodes.len() as NodeId {
            let up = self.parents[id as usize];
            self.dead[id as usize] |= self.dead[up as usize];
            if tree.node(id).kind == Kind::If {
                let truth = tree.child(id, Role::Cond).and_then(|c| lang::python::truth(tree, c));
                let never = match truth {
                    Some(true) => tree.child(id, Role::Else),
                    Some(false) => tree.child(id, Role::Then),
                    None => None,
                };
                if let Some(never) = never {
                    self.dead[never as usize] = true;
                }
            }
        }
    }

    /// The parameters of a function; `*` and `/` alone only mark a limit.
    fn params(&self, id: NodeId) -> Vec<NodeId> {
        let real = |p: &NodeId| !matches!(self.tree.name(*p), "*" | "/");
        self.tree.with_role(id, Role::Param).filter(real).collect()
    }

    fn overload(&self, id: NodeId) -> bool {
        self.tree
            .with_role(id, Role::Decorator)
            .any(|d| self.tree.name(d).rsplit('.').next() == Some("overload"))
    }

    /// First pass: scopes, functions and classes.
    fn declare(&mut self) {
        let tree = self.tree;
        for id in 1..tree.nodes.len() as NodeId {
            let up = self.parents[id as usize];
            self.scope[id as usize] = if self.is_scope(up) {
                up
            } else {
                self.scope[up as usize]
            };
            self.inside[id as usize] = match self.fn_of.get(&up) {
                Some(f) => *f,
                None => self.inside[up as usize],
            };
            match tree.node(id).kind {
                Kind::Function => self.declare_function(id),
                Kind::Call if tree.lang == Lang::Python => {
                    let Some(name) = lang::python::makes_class(tree, id) else { continue };
                    let outer = self.enclosing_class(id);
                    let path = self.path_of(id, &name);
                    self.class_of.insert(id, self.unit.classes.len() as u32);
                    let name = name.as_str().into();
                    self.unit.classes.push(ClassDecl::new(name, path, id, (tree.node(id).start, tree.node(id).end), Op::Struct, outer));
                }
                Kind::Class => {
                    let outer = self.enclosing_class(id);
                    let name = self.name_of(id);
                    let path = self.path_of(id, &name);
                    let (partial, value) = if self.sharp() {
                        self.sharp_header(id)
                    } else {
                        (false, false)
                    };
                    self.class_of.insert(id, self.unit.classes.len() as u32);
                    let class = ClassDecl::new(name, path, id, (tree.node(id).start, tree.node(id).end), tree.node(id).op, outer);
                    self.unit.classes.push(ClassDecl { partial, value, ..class });
                }
                Kind::Type if self.go => self.declare_unnamed(id),
                _ => {}
            }
        }
    }

    /// `struct { … }` and `interface { … }` where a type is expected.
    fn declare_unnamed(&mut self, id: NodeId) {
        let name = self.tree.name(id).trim_start_matches(['*', '~']);
        let op = if name.starts_with("struct{") {
            Op::Struct
        } else if name.starts_with("interface{") && name != "interface{}" {
            Op::Interface
        } else {
            return;
        };
        let word = if op == Op::Struct { "struct" } else { "interface" };
        let Some(at) = self.slice(id).find(word) else {
            return;
        };
        let index = self.unit.classes.len() as u32;
        let start = self.tree.node(id).start + at as u32;
        self.unnamed.insert(start, index);
        self.class_of.insert(id, index);
        let path = self.path_of(id, "");
        self.unit.classes.push(ClassDecl::new("".into(), path, id, (self.tree.node(id).start, self.tree.node(id).end), op, None));
    }

    /// Class whose body holds `id` directly, functions in between excluded.
    fn enclosing_class(&self, id: NodeId) -> Option<u32> {
        let mut up = self.parents[id as usize];
        while up != NONE {
            match self.tree.node(up).kind {
                Kind::Class => return self.class_of.get(&up).copied(),
                Kind::Type if self.class_of.contains_key(&up) => {
                    return self.class_of.get(&up).copied()
                }
                Kind::Function => return None,
                _ => up = self.parents[up as usize],
            }
        }
        None
    }

    fn path_of(&self, id: NodeId, name: &str) -> Name {
        let mut up = self.parents[id as usize];
        while up != NONE {
            let outer = match self.tree.node(up).kind {
                Kind::Class => self
                    .class_of
                    .get(&up)
                    .map(|c| &self.unit.classes[*c as usize].path),
                Kind::Function => self
                    .fn_of
                    .get(&up)
                    .map(|f| &self.unit.functions[*f as usize].path),
                _ => None,
            };
            if let Some(outer) = outer {
                return if name.is_empty() {
                    outer.clone()
                } else if outer.is_empty() {
                    name.into()
                } else {
                    format!("{outer}.{name}").into()
                };
            }
            up = self.parents[up as usize];
        }
        name.into()
    }

    /// The name given to a lambda by the let or assign that holds it, outside any function:
    /// `var probe = func() bool { … }`, `f = lambda …`, a field taken as a function.
    fn held_name(&self, id: NodeId) -> Name {
        let tree = self.tree;
        let mut at = id;
        while tree.node(at).role == Role::Value {
            let up = self.parents[at as usize];
            if up == NONE {
                return "".into();
            }
            match tree.node(up).kind {
                Kind::Cast => at = up,
                Kind::Let | Kind::Assign => {
                    let targets: Vec<NodeId> = tree.with_role(up, Role::Target).collect();
                    let values: Vec<NodeId> = tree.with_role(up, Role::Value).collect();
                    return values
                        .iter()
                        .position(|v| *v == at)
                        .and_then(|i| targets.get(i))
                        .filter(|t| matches!(tree.node(**t).kind, Kind::Name | Kind::Member))
                        .map_or("".into(), |t| self.name_of(*t));
                }
                _ => return "".into(),
            }
        }
        "".into()
    }

    /// One of the definitions of this name, one per build.
    fn variant(&self, id: NodeId) -> bool {
        self.go && crate::lang::go::constrained(&*self.unit.path, self.source) || variant(self.tree, &self.parents, id)
    }

    fn declare_function(&mut self, id: NodeId) {
        let node = *self.tree.node(id);
        let written = self.name_of(id);
        let written = if written.is_empty() && node.is(flag::LAMBDA) && self.inside[id as usize] == NONE {
            let held = self.held_name(id);
            if held.is_empty() { written } else { held }
        } else {
            written
        };
        let index = self.unit.functions.len() as u32;
        let class = self.enclosing_class(id).filter(|c| {
            self.unit.classes[*c as usize].op != Op::Namespace && !node.is(flag::LAMBDA)
        });
        let (owner, name) = match (class, written.rsplit_once('.')) {
            (Some(c), _) if self.sharp() => (Owner::Class(c), self.sharp_name(id, &written)),
            (Some(c), _) => (Owner::Class(c), written.clone()),
            (None, Some((class, name))) => (Owner::Named(Ex::Name(class.into())), name.into()),
            _ => (Owner::None, written.clone()),
        };
        let decorated = |word: &str| {
            self.tree
                .with_role(id, Role::Decorator)
                .any(|d| self.tree.name(d) == word)
        };
        let receiver = if owner == Owner::None || decorated("staticmethod") {
            Receiver::None
        } else if node.is(flag::STATIC)
            || matches!(
                &*name,
                "__new__" | "__init_subclass__" | "__class_getitem__"
            ) && self.rules.self_param
        {
            if self.rules.self_param {
                Receiver::Class
            } else {
                Receiver::None
            }
        } else {
            Receiver::Object
        };
        let lambda = node.is(flag::LAMBDA) && written.is_empty();
        let path = self.path_of(id, if lambda && self.tree.lang == Lang::Python { "<lambda>" } else { &written });
        self.fn_of.insert(id, index);
        let outer = self.inside[id as usize];
        self.unit.functions.push(FnDecl {
            receiver,
            outer: (outer != NONE).then_some(outer),
            within: self.enclosing_class(id),
            overrides: self.sharp() && self.sharp_overrides(id),
            priority: if self.sharp() { self.sharp_priority(id) } else { 0 },
            fixture: self
                .tree
                .with_role(id, Role::Decorator)
                .any(|d| self.tree.name(d).ends_with("fixture")),
            overload: self.overload(id),
            variant: self.variant(id),
            hidden: self.dead[id as usize]
                || self.tree.with_role(id, Role::Decorator).any(|d| {
                    let name = self.tree.name(d);
                    name.ends_with(".setter") || name.ends_with(".deleter")
                }),
            flags: node.flags,
            ..FnDecl::new(name, path, id, (node.start, node.end), owner)
        });
    }

    /// Is `name` a type parameter in reach of `at`?
    fn type_param(&self, at: NodeId, name: &str) -> bool {
        let mut up = at;
        while up != NONE {
            if matches!(self.tree.node(up).kind, Kind::Function | Kind::Class | Kind::Let)
                && (self.tree.with_role(up, Role::TypeParam).any(|t| self.tree.name(t) == name)
                    || self.docs.get(&up).is_some_and(|d| d.vars.iter().any(|v| v == name)))
            {
                return true;
            }
            up = self.parents[up as usize];
        }
        false
    }

    /// The variable `name` stands for around `at`, if it is a type parameter.
    /// Those of Go have a name of their own in the whole project: a method
    /// gives the parameters of its type other names than the type does.
    fn type_var(&self, at: NodeId, name: &str) -> Option<Name> {
        if !self.go {
            return self.type_param(at, name).then(|| name.into());
        }
        let tree = self.tree;
        let mut up = at;
        while up != NONE {
            let kind = tree.node(up).kind;
            if matches!(kind, Kind::Function | Kind::Class) {
                let own = tree
                    .with_role(up, Role::TypeParam)
                    .position(|t| tree.name(t) == name);
                if let Some(i) = own {
                    return Some(self.var_name(up, i, name));
                }
            }
            if kind == Kind::Function && tree.name(up).contains('.') {
                let receiver = tree
                    .child(up, Role::Param)
                    .and_then(|p| tree.child(p, Role::Type));
                if let Some(receiver) = receiver.filter(|r| tree.name(*r).contains('[')) {
                    if let Written::Named(class, args) = (self.rules.written)(self.slice(receiver)) {
                        let it = Written::Named(name.to_owned(), vec![]);
                        if let Some(i) = args.iter().position(|a| *a == it) {
                            return Some(format!("{}.{class}.{i}", self.package()).into());
                        }
                    }
                }
            }
            up = self.parents[up as usize];
        }
        None
    }

    fn var_name(&self, owner: NodeId, i: usize, name: &str) -> Name {
        let package = self.package();
        match self.fn_of.get(&owner) {
            Some(f) => format!("{package}.{}.{name}", self.unit.functions[*f as usize].path).into(),
            None => {
                let class = self.class_of[&owner] as usize;
                format!("{package}.{}.{i}", self.unit.classes[class].path).into()
            }
        }
    }

    /// The files of one Go package share it, and nobody else.
    fn package(&self) -> String {
        let dir = self.unit.path.rsplit_once('/').map_or("", |(d, _)| d);
        let library = if self.unit.library { "library " } else { "" };
        format!("{library}{dir}:{}", self.tree.name(0))
    }

    // Second pass: what each name is bound to.

    /// Scope a plain assignment writes to.
    fn function_scope(&self, id: NodeId) -> NodeId {
        let mut s = self.scope[id as usize];
        while !matches!(
            self.tree.node(s).kind,
            Kind::Module | Kind::Function | Kind::Class
        ) {
            s = self.scope[s as usize];
        }
        s
    }

    /// Where a declaration, or a variable of the top level, is known: past the
    /// functions around the first, past the namespace around the second.
    fn top(&self, mut scope: NodeId, variable: bool) -> NodeId {
        while scope != 0 && (variable || !self.namespace(scope)) {
            scope = self.scope[scope as usize];
        }
        scope
    }

    fn bind(&mut self, scope: NodeId, sym: Sym, bind: Bind) {
        if sym != NONE {
            self.binds.entry((scope, sym)).or_default().push(bind);
        }
    }

    /// Bind every name of the pattern `target`.
    fn unpack(&mut self, target: NodeId, declares: bool, bind: Bind) {
        let tree = self.tree;
        let node = tree.node(target);
        match node.kind {
            Kind::Name => {
                let mut scope = if self.rules.block_scope
                    || tree.node(self.scope[target as usize]).kind == Kind::Comp
                        && tree.node(bind.stmt).kind == Kind::Clause
                {
                    self.scope[target as usize]
                } else {
                    self.function_scope(target)
                };
                let sym = self.key(target);
                if sym & VARIABLE != 0 && self.namespace(scope) {
                    scope = self.top(scope, true);
                }
                // A loop or catch variable belongs to its own construct.
                if self.is_scope(bind.stmt) && self.rules.block_scope {
                    scope = bind.stmt;
                }
                // Where writing to a name makes it local, whatever is outside.
                if !declares && !self.rules.sigil && tree.lang != Lang::Python {
                    let mut s = scope;
                    while s != 0 && !self.gate(s) && !self.binds.contains_key(&(s, sym)) {
                        s = self.scope[s as usize];
                    }
                    if self.binds.contains_key(&(s, sym)) || !self.rules.assign_declares {
                        scope = s;
                    }
                }
                match self.globals.get(&(scope, sym)) {
                    Some(false) => scope = 0,
                    Some(true) => {
                        let mut s = self.scope[scope as usize];
                        while s != 0 && !self.binds.contains_key(&(s, sym)) {
                            s = self.scope[s as usize];
                        }
                        scope = s;
                    }
                    None => {}
                }
                let mut bind = bind;
                if let Some(written) = self.said.remove(&(bind.stmt, sym)) {
                    bind.src = Src::Is(self.typed(bind.stmt, &written));
                    bind.path.clear();
                }
                self.bind(scope, sym, bind);
            }
            Kind::Tuple | Kind::List => {
                let kids: Vec<_> = tree.children(target).collect();
                for (i, kid) in kids.into_iter().enumerate() {
                    let mut inner = bind.clone();
                    inner.path.push(Step::At(i as u16));
                    self.unpack(kid, declares, inner);
                }
            }
            Kind::Map | Kind::Composite => {
                let kids: Vec<_> = tree.children(target).collect();
                for kid in kids {
                    let mut inner = bind.clone();
                    let key = tree
                        .child(kid, Role::Key)
                        .map_or(NONE, |k| tree.node(k).sym);
                    let sym = if tree.node(kid).sym != NONE {
                        tree.node(kid).sym
                    } else {
                        key
                    };
                    if sym != NONE {
                        inner
                            .path
                            .push(Step::Field(tree.text(sym).trim_matches(['"', '\'']).into()));
                    } else {
                        inner.src = Src::Is(Ex::Unknown);
                    }
                    let value = tree.child(kid, Role::Value).unwrap_or(kid);
                    if value != target {
                        self.unpack(value, declares, inner);
                    }
                }
            }
            Kind::Spread | Kind::Item | Kind::Unary | Kind::Param | Kind::Entry => {
                let kids: Vec<_> = tree.children(target).collect();
                for kid in kids {
                    if matches!(
                        tree.node(kid).kind,
                        Kind::Name | Kind::Tuple | Kind::List | Kind::Map
                    ) {
                        let mut inner = bind.clone();
                        if node.kind == Kind::Spread {
                            inner.src = Src::Is(Ex::Unknown);
                        }
                        self.unpack(kid, declares, inner);
                    }
                }
            }
            Kind::Index if self.rules.sigil => {
                let (mut object, mut depth) = (target, 0);
                while let (Kind::Index, Some(inner)) = (tree.node(object).kind, tree.child(object, Role::Object)) {
                    (object, depth) = (inner, depth + 1);
                }
                let Src::Value(value) = bind.src else { return };
                if !bind.path.is_empty() || depth > 4 {
                    return;
                }
                let this = tree.child(object, Role::Object).is_some_and(|o| self.is_this(o));
                match (tree.node(object).kind, self.owner_class(target)) {
                    (Kind::Name, _) => {
                        let bind = Bind { src: Src::Added(value, depth), ..bind };
                        self.unpack(object, declares, bind);
                    }
                    (Kind::Member, Some(class)) if this => {
                        let key = (class, self.member_name(object));
                        self.added.entry(key).or_default().push((value, depth));
                    }
                    _ => {}
                }
            }
            Kind::Member if tree.lang == sci_uast::Lang::Ruby => self.ruby_field(target, &bind),
            Kind::Member => {
                let receiver = tree
                    .child(target, Role::Object)
                    .is_some_and(|o| self.is_this(o));
                let owner = self.owner_class(target);
                let made = tree.child(target, Role::Object).is_some_and(|o| self.is_new(o));
                if let (true, Some(class)) = (receiver || made, owner) {
                    let value = match (&bind.src, bind.path.is_empty()) {
                        (Src::Value(v), true) => *v,
                        _ => NONE,
                    };
                    let written = match &bind.src {
                        Src::Written(types) if bind.path.is_empty() => Some(types.clone()),
                        _ => None,
                    };
                    let name = self.member_name(target);
                    self.field(class, name, written, value);
                }
            }
            _ => {}
        }
    }

    fn field(&mut self, class: u32, name: Name, written: Option<Vec<NodeId>>, value: NodeId) {
        let key = (class, name);
        if !self.fields.contains_key(&key) {
            self.field_order.push(key.clone());
        }
        let ty = written.and_then(|w| w.first().map(|t| self.type_at(*t)));
        let slot = self.fields.entry(key).or_default();
        if slot.0.is_none() {
            slot.0 = ty;
        }
        slot.1.push(value);
    }

    fn field_is(&mut self, class: u32, name: Name, ex: Ex) {
        let key = (class, name);
        if !self.fields.contains_key(&key) {
            self.field_order.push(key.clone());
        }
        self.fields.entry(key).or_default().0.get_or_insert(ex);
    }

    /// A field whose type is in its comment, or that is a case of its enum.
    fn declared(&mut self, id: NodeId, class: u32, name: &Name, written: Option<NodeId>) {
        let slice = self.slice(id);
        let case = slice.get(..5).is_some_and(|s| s.trim_end().eq_ignore_ascii_case("case"));
        if self.unit.classes[class as usize].op == Op::Enum && case {
            let this = Ex::Inst(Ex::Class(class).into(), Arc::new([]));
            return self.field_is(class, name.clone(), this);
        }
        let said = self.doc(id).and_then(|d| {
            let named = |v: &&(Option<String>, Written)| match &v.0 {
                Some(n) => name.strip_prefix('$') == Some(n),
                None => true,
            };
            d.values.iter().find(named).map(|v| v.1.clone())
        });
        if let Some(said) = said {
            let code = written.map(|w| (self.rules.written)(self.slice(w)));
            let ex = self.typed(id, &better(code, Some(said)));
            self.field_is(class, name.clone(), ex);
        }
    }

    fn promoted(&self, param: NodeId) -> bool {
        let text = self.slice(param);
        php::promoted(text.split('$').next().unwrap_or(""))
    }

    fn doc(&self, id: NodeId) -> Option<Doc> {
        let read = self.rules.doc?;
        doc::above(self.source, self.tree.node(id).start).map(read)
    }

    /// Comments of functions and classes, and those that type a variable.
    fn read_docs(&mut self) {
        let Some(read) = self.rules.doc else { return };
        let tree = self.tree;
        for id in 1..tree.nodes.len() as NodeId {
            let node = tree.node(id);
            if matches!(node.kind, Kind::Function | Kind::Class) && node.op != Op::Namespace {
                if let Some(doc) = self.doc(id) {
                    self.docs.insert(id, doc);
                }
            }
        }
        let mut starts: Vec<(u32, NodeId)> = Vec::new();
        for (at, _) in self.source.match_indices("@var ") {
            let Some(open) = self.source[..at].rfind("/**") else { continue };
            let Some(len) = self.source[open..].find("*/").filter(|len| open + len > at) else { continue };
            let end = (open + len + 2) as u32;
            let values = read(&self.source[open..end as usize]).values;
            if values.iter().all(|v| v.0.is_none()) && self.source[end as usize..].trim_start().starts_with("return") {
                continue;
            }
            if starts.is_empty() {
                starts = (1..tree.nodes.len() as NodeId).map(|n| (tree.node(n).start, n)).collect();
                starts.sort_unstable();
            }
            let Some((_, below)) = starts.get(starts.partition_point(|s| s.0 < end)) else { continue };
            let class = tree.node(self.scope[*below as usize]).kind == Kind::Class
                && !self.namespace(self.scope[*below as usize]);
            if class {
                continue;
            }
            for (name, written) in values {
                let sym = match name {
                    Some(name) => tree.strings.iter().position(|s| *s == name).map(|s| s as Sym | VARIABLE),
                    // `/** @var Foo */ $x = …;`
                    None => tree
                        .child(*below, Role::Target)
                        .filter(|t| tree.node(*below).kind == Kind::Assign && tree.node(*t).kind == Kind::Name)
                        .map(|t| self.key(t)),
                };
                if let Some(sym) = sym {
                    self.said.insert((*below, sym), written);
                }
            }
        }
    }

    fn is_this(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        match node.kind {
            Kind::This => true,
            // Go may bind the name of the receiver again: `lookup` decides.
            Kind::Name if self.rules.self_param && !self.rules.fixed_types => {
                let f = self.method_around(id);
                f.is_some_and(|f| {
                    self.unit.functions[f as usize].receiver != Receiver::None
                        && self
                            .tree
                            .child(self.unit.functions[f as usize].node, Role::Param)
                            .is_some_and(|p| self.tree.node(p).sym == node.sym)
                })
            }
            _ => false,
        }
    }

    /// `obj` of `obj = super().__new__(cls)`, inside `__new__`: the object being made.
    fn is_new(&self, id: NodeId) -> bool {
        let tree = self.tree;
        let node = tree.node(id);
        let f = self.inside[id as usize];
        if tree.lang != Lang::Python
            || node.kind != Kind::Name
            || f == NONE
            || &*self.unit.functions[f as usize].name != "__new__"
        {
            return false;
        }
        let scope = self.unit.functions[f as usize].node;
        self.binds.get(&(scope, node.sym)).is_some_and(|binds| {
            binds.iter().any(|b| match b.src {
                Src::Value(v) => {
                    tree.node(v).kind == Kind::Call
                        && tree.child(v, Role::Callee).is_some_and(|c| tree.name(c) == "__new__")
                }
                _ => false,
            })
        })
    }

    /// Innermost method around `id`, through closures.
    fn method_around(&self, id: NodeId) -> Option<u32> {
        let mut f = self.inside[id as usize];
        while f != NONE {
            let decl = &self.unit.functions[f as usize];
            if decl.owner != Owner::None {
                return Some(f);
            }
            f = self.inside[decl.node as usize];
        }
        None
    }

    fn owner_class(&self, id: NodeId) -> Option<u32> {
        match self.unit.functions[self.method_around(id)? as usize].owner {
            Owner::Class(c) => Some(c),
            _ => None,
        }
    }

    fn bind_all(&mut self) {
        let tree = self.tree;
        for id in 0..tree.nodes.len() as NodeId {
            if tree.node(id).kind == Kind::ScopeDecl && tree.node(id).op != Op::Using {
                let scope = self.function_scope(id);
                let near = self.slice(id).starts_with("nonlocal");
                for name in tree.children(id) {
                    self.globals.insert((scope, self.key(name)), near);
                }
            }
        }
        self.read_docs();
        // Declarations first: an assignment must find the name it writes to.
        for declarations in [true, false] {
            for id in 0..tree.nodes.len() as NodeId {
                if (tree.node(id).kind == Kind::Assign) != declarations {
                    self.bind_node(id);
                }
            }
        }
        self.name_unused();
        for ((stmt, sym), written) in std::mem::take(&mut self.said) {
            // Nothing below binds it: the comment itself does.
            let src = Src::Is(self.typed(stmt, &written));
            let bind = Bind { stmt, from: stmt, src, path: vec![] };
            let scope = self.function_scope(stmt);
            let scope = if self.namespace(scope) { 0 } else { scope };
            self.bind(scope, sym, bind);
        }
        let dead = &self.dead;
        for list in self.binds.values_mut() {
            if list.iter().any(|b| !dead[b.stmt as usize]) {
                list.retain(|b| !dead[b.stmt as usize]);
            }
            list.sort_by_key(|b| (b.from, b.stmt));
        }
    }

    /// Go refuses an import nobody uses: what is left on both sides goes together.
    fn name_unused(&mut self) {
        let unused = std::mem::take(&mut self.unused);
        if unused.is_empty() {
            return;
        }
        let bound: HashSet<&str> = self.binds.keys().map(|k| self.tree.text(k.1)).collect();
        let mut left: Vec<&str> = self
            .qualifiers
            .iter()
            .filter(|q| !bound.contains(**q))
            .copied()
            .collect();
        left.sort_unstable();
        let flat = |s: &str| s.replace(['-', '_', '.'], "").to_lowercase();
        for (id, module) in &unused {
            let path = flat(module);
            let near = left.iter().rev().find(|q| path.contains(&flat(q)));
            let name = match (near, left.as_slice()) {
                (Some(q), _) => (*q).to_owned(),
                (None, [one]) if unused.len() == 1 => (*one).to_owned(),
                _ => {
                    let names = crate::lang::go::package_names(module);
                    names.into_iter().next().unwrap_or_default()
                }
            };
            left.retain(|q| **q != name);
            self.bind_import(*id, &name, Ex::Import(module.clone(), None));
        }
    }

    fn bind_node(&mut self, id: NodeId) {
        let tree = self.tree;
        let node = *tree.node(id);
        let after = id + node.size;
        let of = |role| tree.with_role(id, role).collect::<Vec<_>>();
        match node.kind {
            Kind::Assign if self.sharp() => {}
            Kind::Import if self.sharp() => self.sharp_import(id),
            Kind::Function => {
                let index = self.fn_of[&id];
                let owned = self.unit.functions[index as usize].owner != Owner::None;
                if !owned && node.sym != NONE {
                    let ex = Ex::Function(index);
                    let scope = self.scope[id as usize];
                    self.bind(
                        if self.rules.sigil { self.top(scope, false) } else { scope },
                        node.sym,
                        Bind {
                            stmt: id,
                            from: id,
                            src: Src::Is(ex),
                            path: vec![],
                        },
                    );
                }
                for (i, param) in self.params(id).into_iter().enumerate() {
                    let src = Src::Is(Ex::Param(index, i as u16));
                    let bind = Bind {
                        stmt: param,
                        from: id,
                        src,
                        path: vec![],
                    };
                    self.bind(id, self.key(param), bind.clone());
                    if self.rules.sigil && node.is(flag::CONSTRUCTOR) && self.promoted(param) {
                        if let Some(class) = self.enclosing_class(id) {
                            let name = self.spelled(self.key(param));
                            self.field_is(class, name, Ex::Param(index, i as u16));
                        }
                    }
                    if let Some(pattern) = tree.child(param, Role::Pattern) {
                        self.unpack(pattern, true, bind);
                    }
                }
            }
            Kind::Class => {
                let ex = Ex::Class(self.class_of[&id]);
                let space = self.rules.sigil && node.op == Op::Namespace;
                let scope = self.scope[id as usize];
                let named = tree.child(id, Role::Type).filter(|t| {
                    let head = node.start as usize..tree.node(*t).start as usize;
                    // `type A = B`, not `type A B`.
                    self.go && self.source.get(head).is_some_and(|h| h.contains('='))
                });
                if let Some(named) = named {
                    let bind = Bind {
                        stmt: id,
                        from: id,
                        src: Src::Alias(named),
                        path: vec![],
                    };
                    self.bind(scope, node.sym, bind);
                } else if node.op != Op::Impl && node.sym != NONE && !space {
                    self.bind(
                        if self.rules.sigil { self.top(scope, false) } else { scope },
                        node.sym,
                        Bind {
                            stmt: id,
                            from: id,
                            src: Src::Is(ex),
                            path: vec![],
                        },
                    );
                }
            }
            Kind::Let | Kind::Assign => {
                if self.rules.fixed_types && node.kind == Kind::Assign {
                    return;
                }
                let (targets, mut values) = (of(Role::Target), of(Role::Value));
                let mut written = of(Role::Type);
                if self.go {
                    let up = self.parents[id as usize];
                    let owner = self.class_of.get(&up).copied();
                    if let Some(class) = owner.or(self.enclosing_class(id)) {
                        for target in targets {
                            let name = self.name_of(target);
                            self.field(class, name, Some(written.clone()), NONE);
                        }
                        return;
                    }
                    if node.is(flag::VALUED) {
                        if !values.is_empty() {
                            self.constant = (up, written.clone(), values.clone());
                        } else if self.constant.0 == up {
                            // `B` after `A Kind = iota` repeats it.
                            written.clone_from(&self.constant.1);
                            values.clone_from(&self.constant.2);
                        }
                    }
                    if let (2, [value]) = (targets.len(), values.as_slice()) {
                        // `v, ok := m[k]`, `x.(T)`, `<-c`
                        let v = tree.node(*value);
                        if matches!(v.kind, Kind::Index | Kind::Cast) || v.op == Op::Receive {
                            for (i, target) in targets.into_iter().enumerate() {
                                let src = if i == 0 {
                                    Src::Value(*value)
                                } else {
                                    Src::Is(Ex::Lit(Op::Bool))
                                };
                                let bind = Bind {
                                    stmt: id,
                                    from: after,
                                    src,
                                    path: vec![],
                                };
                                self.unpack(target, true, bind);
                            }
                            return;
                        }
                    }
                }
                let class = (tree.node(self.function_scope(id)).kind == Kind::Class)
                    .then(|| self.class_of.get(&self.function_scope(id)).copied())
                    .flatten()
                    .filter(|c| self.unit.classes[*c as usize].op != Op::Namespace);
                for (i, target) in targets.iter().enumerate() {
                    let mut path = Vec::new();
                    let alias = tree.lang == Lang::Python
                        && (written.is_empty() && node.kind == Kind::Let
                            || written
                                .first()
                                .is_some_and(|t| tree.name(*t).ends_with("TypeAlias")));
                    let src = if alias && values.len() == 1 {
                        // `X: TypeAlias = …`, `type X = …`: the value is a type.
                        Src::Written(values.clone())
                    } else if !written.is_empty() {
                        Src::Written(written.clone())
                    } else if node.kind == Kind::Assign
                        && !matches!(node.op, Op::None | Op::Nullish | Op::Or)
                    {
                        // `a += b` keeps the type of `a`.
                        continue;
                    } else if values.len() == targets.len() {
                        Src::Value(values[i])
                    } else if let [value] = values.as_slice() {
                        path.push(Step::At(i as u16));
                        Src::Value(*value)
                    } else if self.sharp() {
                        // `out var x`: the place knows.
                        Src::Value(id)
                    } else {
                        Src::Is(Ex::Unknown)
                    };
                    let bind = Bind {
                        stmt: id,
                        from: after,
                        src,
                        path,
                    };
                    if let (Some(class), Kind::Name) = (class, tree.node(*target).kind) {
                        let value = if bind.path.is_empty() {
                            values.get(i).copied().unwrap_or(NONE)
                        } else {
                            NONE
                        };
                        let types = (!written.is_empty()).then(|| written.clone());
                        let name = self.spelled(self.key(*target));
                        if self.rules.sigil && !name.starts_with('$') && !node.is(flag::VALUED) {
                            if let Some(old) = values.first() {
                                self.renamed.push((class, name, *old));
                            }
                            continue;
                        }
                        if self.rules.sigil {
                            self.declared(id, class, &name, written.first().copied());
                        }
                        self.field(class, name, types, value);
                    }
                    self.unpack(*target, node.kind == Kind::Let, bind);
                }
            }
            Kind::Loop | Kind::Clause => {
                let Some(iter) = tree.child(id, Role::Iter) else {
                    return;
                };
                let targets = of(Role::Target);
                let count = targets.len();
                for (i, target) in targets.into_iter().enumerate() {
                    let path = match (self.rules.each, count, i) {
                        (Each::Unpack, 1, _) | (Each::KeyValue, 1, _) => vec![Step::Elem],
                        (Each::Unpack, _, i) => vec![Step::Elem, Step::At(i as u16)],
                        (_, _, 0) => vec![Step::Key],
                        (Each::IndexFirst, ..) => vec![Step::Value],
                        _ => vec![Step::Elem],
                    };
                    let from = if node.kind == Kind::Loop {
                        iter + tree.node(iter).size
                    } else {
                        id
                    };
                    let written = of(Role::Type);
                    let (src, path) = if written.is_empty() {
                        (Src::Value(iter), path)
                    } else {
                        (Src::Written(written), Vec::new())
                    };
                    let bind = Bind {
                        stmt: id,
                        from,
                        src,
                        path,
                    };
                    self.unpack(target, true, bind);
                }
            }
            Kind::Case if self.go => {
                // `switch v := x.(type)`: a case for one type gives `v` that type.
                let up = self.parents[id as usize];
                let subject = tree
                    .child(up, Role::Subject)
                    .filter(|s| tree.node(*s).kind == Kind::Let);
                let target = subject.and_then(|s| tree.child(s, Role::Target));
                if let (Some(target), [only]) = (target, of(Role::Pattern).as_slice()) {
                    let bind = Bind {
                        stmt: id,
                        from: id,
                        src: Src::Written(vec![*only]),
                        path: vec![],
                    };
                    self.bind(id, tree.node(target).sym, bind);
                }
            }
            Kind::Item => {
                if let (Some(value), Some(target)) =
                    (tree.child(id, Role::Value), tree.child(id, Role::Target))
                {
                    let path = if self.rules.enters && node.role == Role::Item {
                        vec![Step::Enter]
                    } else {
                        vec![]
                    };
                    let bind = Bind {
                        stmt: id,
                        from: after,
                        src: match tree.child(id, Role::Type) {
                            Some(ty) => Src::Written(vec![ty]),
                            None => Src::Value(value),
                        },
                        path,
                    };
                    self.unpack(target, true, bind);
                }
            }
            Kind::Catch => {
                let bind = Bind {
                    stmt: id,
                    from: id,
                    src: Src::Written(of(Role::Type)),
                    path: vec![],
                };
                for target in of(Role::Target) {
                    self.unpack(target, true, bind.clone());
                }
            }
            Kind::Import => self.import(id),
            _ => {}
        }
    }

    fn bind_import(&mut self, id: NodeId, name: &str, ex: Ex) {
        let scope = self.function_scope(id);
        if let Some(sym) = self.tree.strings.iter().position(|s| s == name) {
            let bind = Bind {
                stmt: id,
                from: id,
                src: Src::Is(ex),
                path: vec![],
            };
            self.bind(scope, sym as Sym, bind);
        } else if scope == 0 {
            self.unit.exports.push((name.into(), ex));
        }
    }

    fn import(&mut self, id: NodeId) {
        let tree = self.tree;
        let module = self.name_of(id);
        if self.rules.sigil && php::includes(self.slice(id)) {
            return;
        }
        let names: Vec<_> = tree
            .children(id)
            .filter(|c| tree.node(*c).kind == Kind::ImportName)
            .collect();
        self.unit.uses.push(module.clone());
        let add = |r: &mut Self, name: &str, ex: Ex| r.bind_import(id, name, ex);
        if names.is_empty() {
            match self.rules.bare_import {
                Bare::First => {
                    let first: Name = module.split('.').next().unwrap_or("").into();
                    add(self, &first.clone(), Ex::Import(first, None));
                }
                Bare::Last if self.go => {
                    let names = crate::lang::go::package_names(&module);
                    match names.iter().find(|n| self.qualifiers.contains(n.as_str())) {
                        Some(name) => add(self, name, Ex::Import(module.clone(), None)),
                        None => self.unused.push((id, module.clone())),
                    }
                }
                // `use Foo;` names a class of the global namespace.
                Bare::Last if self.rules.sigil => {
                    let last = module.rsplit(['.', '/']).next().unwrap_or("").to_owned();
                    add(self, &last, Ex::Import("".into(), Some(module.clone())));
                }
                Bare::Last => {
                    let last = module.rsplit(['.', '/']).next().unwrap_or("").to_owned();
                    add(self, &last, Ex::Import(module.clone(), None));
                }
                Bare::Star => self.unit.stars.push(module.clone()),
                Bare::Nothing => {}
            }
        }
        for name in names {
            let what = self.name_of(name);
            let alias = tree.child(name, Role::Target).map(|t| self.name_of(t));
            match (&*what, alias) {
                ("*", None) if self.dead[id as usize] => {}
                ("*", None) => self.unit.stars.push(module.clone()),
                ("", Some(alias)) if self.rules.sigil => {
                    add(self, &alias, Ex::Import("".into(), Some(module.clone())))
                }
                ("" | "*", Some(alias)) => add(self, &alias, Ex::Import(module.clone(), None)),
                (_, alias) => {
                    let local = alias.unwrap_or_else(|| what.clone());
                    add(self, &local, Ex::Import(module.clone(), Some(what)));
                }
            }
        }
    }

    // Third pass: turn it all into expressions.

    fn describe(&mut self) {
        let tree = self.tree;
        for id in 0..tree.nodes.len() as NodeId {
            if self.is_site(id) {
                self.call_of.insert(id, self.call_of.len() as u32);
            }
        }
        let functions: Vec<_> = self.unit.functions.iter().map(|f| f.node).collect();
        for (index, id) in functions.into_iter().enumerate() {
            let params = self.params(id);
            let star = tree
                .with_role(id, Role::Param)
                .find(|p| tree.name(*p) == "*" || tree.node(*p).is(flag::VARIADIC));
            let mut doc = self.docs.get(&id).cloned().unwrap_or_default();
            let params = params
                .into_iter()
                .map(|p| ParamDecl {
                    named: star.is_some_and(|s| p > s) && !tree.node(p).is(flag::VARIADIC),
                    name: self.name_of(p),
                    ty: match doc.params.iter().position(|d| d.0 == tree.name(p)) {
                        Some(said) => {
                            let said = doc.params.swap_remove(said).1;
                            let code = tree.child(p, Role::Type).map(|t| (self.rules.written)(self.slice(t)));
                            Some(self.typed(id, &better(code, Some(said)))).filter(|t| *t != Ex::Unknown)
                        }
                        None => tree.child(p, Role::Type).map(|t| self.type_at(t)),
                    },
                    default: tree.child(p, Role::Default).map(|d| self.ex(d)),
                    variadic: tree.node(p).is(flag::VARIADIC),
                    keywords: tree.node(p).op == Op::MapOf,
                    receiver: tree.node(p).is(flag::METHOD),
                })
                .collect();
            let written = tree.child(id, Role::Type);
            let ret = match written {
                Some(t) if self.go => {
                    let ret = self.type_at(t);
                    self.sharpened(id, ret)
                }
                None if self.go => Ex::Lit(Op::Null),
                _ if self.rules.doc.is_some() => {
                    let code = written.map(|t| (self.rules.written)(self.slice(t)));
                    // `array` alone says less than what the body returns.
                    let open = !tree.node(id).is(flag::DECLARATION)
                        && code.as_ref().is_some_and(php::vague);
                    match better(code, doc.ret.take()) {
                        Written::Unknown => self.returned(id),
                        w if open && php::vague(&w) => match self.returned(id) {
                            Ex::Unknown | Ex::Lit(Op::Null) => self.typed(id, &w),
                            found => found,
                        },
                        w => self.typed(id, &w),
                    }
                }
                Some(t) => self.type_at(t),
                None => self.returned(id),
            };
            if let Owner::Named(Ex::Name(class)) = self.unit.functions[index].owner.clone() {
                self.unit.functions[index].owner = Owner::Named(self.dotted(id, &class));
            }
            let up = self.parents[id as usize];
            let passed = self.call_of.get(&up).and_then(|call| {
                let at = tree.with_role(up, Role::Arg).position(|a| a == id)?;
                Some((*call, at as u16))
            });
            let decorators: Vec<_> = tree.with_role(id, Role::Decorator).collect();
            let decorators = decorators
                .into_iter()
                .rev()
                .filter(|d| !lang::python::qualifies(tree.name(*d)))
                .map(|d| {
                    let args = tree.child(d, Role::Arg).is_some()
                        || self.slice(d).trim_end().ends_with(')');
                    let (callee, given) = self.call_parts(d);
                    if args {
                        Ex::Call(callee.into(), given, false)
                    } else {
                        callee
                    }
                })
                .collect();
            let from_params = written.is_none() && mentions(&ret, &|e| matches!(e, Ex::Param(f, _) if *f as usize == index));
            let from_this = written.is_none() && mentions(&ret, &|e| matches!(e, Ex::This(f) | Ex::Super(f) | Ex::Above(f, _) | Ex::Param(f, 0) if *f as usize == index));
            if self.sharp() {
                let vars = self.sharp_vars(id);
                self.unit.functions[index].vars = vars;
                if tree.node(id).is(flag::LAMBDA) {
                    self.unit.functions[index].wanted = self.wanted(id);
                }
            }
            let f = &mut self.unit.functions[index];
            f.decorators = decorators;
            f.from_params = from_params;
            f.from_this = from_this;
            f.params = params;
            f.annotated = written.is_some();
            f.ret = ret;
            f.passed = passed;
        }
        let classes: Vec<_> = self.unit.classes.iter().map(|c| c.node).collect();
        for (index, id) in classes.into_iter().enumerate() {
            if tree.node(id).kind == Kind::Call {
                let builtin = |n: &str| Ex::Import("builtins".into(), Some(n.into()));
                self.unit.classes[index].bases = vec![builtin("tuple")];
                for (name, ty) in lang::python::made_fields(tree, id) {
                    let ty = ty.map_or(Ex::Unknown, |t| self.type_at(t));
                    self.unit.classes[index].fields.push((name.as_str().into(), ty));
                }
                continue;
            }
            // The members of a type without a name are its children.
            let role = if tree.node(id).kind == Kind::Type {
                Role::Child
            } else {
                Role::Base
            };
            let bases: Vec<_> = tree
                .with_role(id, role)
                .filter(|b| role == Role::Base || tree.node(*b).kind == Kind::Type)
                .collect();
            let meta = bases.iter().find(|b| tree.name(**b) == "metaclass" && tree.node(**b).kind == Kind::NamedArg);
            if let Some(class) = meta.and_then(|m| tree.child(*m, Role::Value)) {
                self.unit.classes[index].meta = Some(self.type_at(class));
            }
            let doc = self.docs.get(&id).cloned().unwrap_or_default();
            self.unit.classes[index].promised = self.promised(id, &bases);
            let body = tree.child(id, Role::Body).map_or(NONE, |b| tree.node(b).start);
            let (used, bases): (Vec<_>, Vec<_>) = bases.into_iter().partition(|b| self.rules.sigil && tree.node(*b).start > body);
            let used: Vec<_> = used.into_iter().map(|b| (Mix::Include, self.type_at(b))).collect();
            self.unit.classes[index].mixed = used;
            let mut bases: Vec<Ex> = bases
                .into_iter()
                .filter(|b| tree.node(*b).kind != Kind::NamedArg)
                .filter(|b| tree.lang != Lang::Python || tree.name(*b) != "object")
                .map(|b| {
                    let ex = match tree.node(b).kind {
                        // `class A(namedtuple("A", "x y"))`, `class A(with_metaclass(M, B))`.
                        Kind::Call => self.ex(b),
                        _ => match said_base(&doc, (self.rules.written)(self.slice(b))) {
                            Some(said) => self.typed(b, &said),
                            None => self.type_at(b),
                        },
                    };
                    if self.go && tree.node(id).op == Op::Struct || role == Role::Child {
                        // An embedded type is a field that bears its name.
                        let name = tree.name(b).split(['[', '`']).next().unwrap_or("");
                        let name = name.rsplit(['.', '*']).next().unwrap_or("");
                        self.unit.classes[index].fields.push((name.into(), ex.clone()));
                    }
                    ex
                })
                .collect();
            if tree.lang == sci_uast::Lang::Php && tree.node(id).op == Op::Enum {
                let backed = tree.child(id, Role::Type).is_some();
                let class = if backed { "BackedEnum" } else { "UnitEnum" };
                bases.push(Ex::Import("".into(), Some(class.into())));
                self.unit.classes[index].promised = 0;
            }
            // Before the interfaces, which have mixins of their own.
            let at = bases.len() - (self.unit.classes[index].promised as usize).min(bases.len());
            let mixins: Vec<Ex> = doc.mixins.iter().map(|m| self.typed(id, m)).collect();
            bases.splice(at..at, mixins);
            self.unit.classes[index].bases = bases;
            let vars = tree.with_role(id, Role::TypeParam).map(|t| self.name_of(t));
            self.unit.classes[index].vars = if self.sharp() {
                self.sharp_vars(id)
            } else if self.go {
                vars.enumerate().map(|(i, n)| self.var_name(id, i, &n)).collect()
            } else {
                vars.chain(doc.vars.iter().map(|v| v.as_str().into())).collect()
            };
            if let Some(named) = tree.child(id, Role::Type).filter(|_| self.go) {
                let ex = self.type_at(named);
                self.unit.classes[index].fields.push(("=".into(), ex));
            }
            if self.sharp() {
                self.unit.classes[index].ways = self.sharp_ways(id);
                if tree.node(id).op == Op::Impl {
                    let name = self.name_of(id);
                    self.unit.classes[index].bases = vec![self.sharp_type(id, &name)];
                }
                let fields = self.sharp_primary(id);
                self.unit.classes[index].fields.extend(fields);
            }
            for (name, written) in &doc.fields {
                let ex = self.typed(id, written);
                self.field_is(index as u32, format!("${name}").into(), ex);
            }
        }
        if self.go {
            self.bounds();
            self.facts();
        }
        for (class, name) in std::mem::take(&mut self.field_order) {
            let (ty, values) = self.fields[&(class, name.clone())].clone();
            let sigil = self.rules.sigil;
            let added = self.added.remove(&(class, name.clone())).unwrap_or_default();
            // `array` says less than what is put into it.
            let open = sigil && ty.as_ref().is_some_and(|t| matches!(t, Ex::Seq(_, a) if a.is_empty()) || *t == Ex::Unknown);
            let ty = ty.or_else(|| {
                // A member of an enumeration is one of its values.
                (self.sharp() && self.unit.classes[class as usize].op == Op::Enum)
                    .then(|| Ex::Inst(Ex::Class(class).into(), Arc::new([])))
            });
            let ex = match ty {
                Some(ty) if !open => ty,
                ty => {
                    let mut parts: Vec<Ex> = Vec::new();
                    // `private $x;` gives no value.
                    for v in values.iter().filter(|v| **v != NONE || !sigil) {
                        let ex = if *v == NONE { Ex::Unknown } else { self.ex(*v) };
                        parts.push(ex);
                    }
                    for (v, depth) in added {
                        let ex = self.listed(v, depth);
                        if !parts.contains(&ex) {
                            parts.push(ex);
                        }
                    }
                    parts.extend(ty.filter(|_| parts.is_empty()));
                    or(parts)
                }
            };
            self.unit.classes[class as usize].fields.push((name, ex));
        }
        for (class, name, old) in std::mem::take(&mut self.renamed) {
            let ex = match tree.node(old).kind {
                Kind::Name => {
                    let decl = &self.unit.classes[class as usize];
                    let traits = or(decl.mixed.iter().map(|m| m.1.clone()).collect());
                    Ex::Member(traits.into(), self.name_of(old))
                }
                _ => self.ex(old),
            };
            self.unit.classes[class as usize].fields.push((name, ex));
        }
        for (index, class) in self.unit.classes.iter().map(|c| c.node).collect::<Vec<_>>().into_iter().enumerate() {
            for m in self.docs.get(&class).map_or(vec![], |d| d.methods.clone()) {
                self.said_method(index as u32, class, &m);
            }
        }
        if !self.sharp() {
            self.exports();
        }
        for id in 0..tree.nodes.len() as NodeId {
            if !self.is_site(id) {
                continue;
            }
            let node = tree.node(id);
            let (callee, args) = self.call_parts(id);
            let caller = self.inside[id as usize];
            self.unit.calls.push(CallSite {
                node: id,
                span: (node.start, node.end),
                at: crate::unit::callee_at(tree, id),
                caller: (caller != NONE).then_some(caller),
                callee,
                args,
                new: node.is(flag::NEW),
            });
        }
    }

    fn bounds(&mut self) {
        let tree = self.tree;
        for id in 0..tree.nodes.len() as NodeId {
            if tree.node(id).role != Role::TypeParam {
                continue;
            }
            let owner = self.parents[id as usize];
            let i = tree.with_role(owner, Role::TypeParam).position(|t| t == id);
            let name = self.var_name(owner, i.unwrap_or(0), tree.name(id));
            let ex = match tree.child(id, Role::Child) {
                Some(t) if !matches!(tree.name(t), "any" | "comparable" | "interface{}") => {
                    self.type_at(t)
                }
                _ => Ex::Unknown,
            };
            if let Some(f) = self.fn_of.get(&owner) {
                self.unit.functions[*f as usize].vars.push(name.clone());
            }
            self.unit.bounds.push(Bound { name, ex, default: Ex::Unknown });
        }
    }

    /// `return f()`, `var x T = f()`, `x.y = f()`, `T{y: f()}`, `_, err := f()`.
    fn facts(&mut self) {
        let tree = self.tree;
        let mut solid = HashSet::new();
        for id in 0..tree.nodes.len() as NodeId {
            let node = *tree.node(id);
            let of = |role| tree.with_role(id, role).collect::<Vec<_>>();
            match node.kind {
                Kind::Return => {
                    let f = self.inside[id as usize];
                    let values = of(Role::Value);
                    if f == NONE || values.is_empty() {
                        continue;
                    }
                    let ret = self.unit.functions[f as usize].ret.clone();
                    match (&ret, values.as_slice()) {
                        (Ex::Tuple(types), [one]) => {
                            for (i, ty) in types.iter().enumerate() {
                                self.fact(*one, Some(i as u16), ty.clone());
                            }
                        }
                        (Ex::Tuple(types), many) if types.len() == many.len() => {
                            for (value, ty) in many.iter().zip(types.iter()) {
                                self.fact(*value, None, ty.clone());
                            }
                        }
                        (_, [one]) => self.fact(*one, None, ret.clone()),
                        _ => {}
                    }
                }
                Kind::Let | Kind::Assign => {
                    let (targets, values) = (of(Role::Target), of(Role::Value));
                    let written = tree.child(id, Role::Type);
                    if node.op != Op::None || written.is_none() && values.len() > targets.len() {
                        continue;
                    }
                    for (i, target) in targets.iter().enumerate() {
                        let (value, part) = match values.as_slice() {
                            [one] if targets.len() > 1 => (*one, Some(i as u16)),
                            many if i < many.len() => (many[i], None),
                            _ => break,
                        };
                        if !self.tells(value) {
                            continue;
                        }
                        let last = i > 0 && i + 1 == targets.len();
                        let ty = match written {
                            Some(t) => self.type_at(t),
                            None if last && tree.name(*target) == "err" => {
                                Ex::Inst(Ex::Name("error".into()).into(), Arc::new([]))
                            }
                            None if node.kind == Kind::Let || tree.name(*target) == "_" => continue,
                            None => self.ex(*target),
                        };
                        self.fact(value, part, ty);
                    }
                }
                // Nobody points to an interface.
                Kind::Type => {
                    let name = tree.name(id);
                    let simple = |c: char| c.is_alphanumeric() || "._*".contains(c);
                    if name.starts_with('*')
                        && name.contains('.')
                        && name.chars().all(simple)
                        && solid.insert(node.sym)
                    {
                        let ty = self.type_at(id);
                        self.unit.facts.push((Ex::Unknown, ty));
                    }
                }
                Kind::Composite => {
                    let Some(ty) = tree.child(id, Role::Type) else {
                        continue;
                    };
                    let name = tree.name(ty);
                    let named = name.contains('.') && !name.contains(['[', ' ', '{']);
                    let first = named && solid.insert(tree.node(ty).sym);
                    let ty = self.type_at(ty);
                    if first {
                        self.unit.facts.push((Ex::Unknown, ty.clone()));
                    }
                    for part in of(Role::Child) {
                        let keyed = tree.node(part).kind == Kind::Entry;
                        let value = if keyed {
                            tree.child(part, Role::Value)
                        } else {
                            Some(part)
                        };
                        if let Some(value) = value {
                            let ty = if keyed && tree.node(part).sym != NONE {
                                Ex::Member(ty.clone().into(), self.name_of(part))
                            } else {
                                Ex::Index(ty.clone().into(), None)
                            };
                            self.fact(value, None, ty);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Could the value come out of a library?
    fn tells(&self, value: NodeId) -> bool {
        let node = self.tree.node(value);
        match node.kind {
            Kind::Call | Kind::Name | Kind::Member => true,
            Kind::Unary => self.tree.child(value, Role::Value).is_some_and(|v| self.tells(v)),
            _ => false,
        }
    }

    fn fact(&mut self, value: NodeId, part: Option<u16>, ty: Ex) {
        if ty == Ex::Unknown || !self.tells(value) {
            return;
        }
        let mut value = self.ex(value);
        if let Some(i) = part {
            value = Ex::Index(value.into(), Some(i));
        }
        let mut root = &value;
        while let Ex::Index(of, _) = root {
            root = of;
        }
        if matches!(root, Ex::Call(..) | Ex::Member(..)) && !matches!(ty, Ex::Call(..)) {
            self.unit.facts.push((value, ty));
        }
    }

    /// A written `func()` says less than the one function that is always given.
    fn sharpened(&mut self, id: NodeId, ret: Ex) -> Ex {
        let parts: Vec<Ex> = match &ret {
            Ex::Tuple(parts) => parts.to_vec(),
            Ex::Callable(..) => vec![ret.clone()],
            _ => return ret,
        };
        if !parts.iter().any(|p| matches!(p, Ex::Callable(..))) {
            return ret;
        }
        let tree = self.tree;
        let mine = self.fn_of[&id];
        let mut given: Vec<Option<Ex>> = vec![None; parts.len()];
        for at in id + 1..id + tree.node(id).size {
            if tree.node(at).kind != Kind::Return || self.inside[at as usize] != mine {
                continue;
            }
            let values: Vec<_> = tree.with_role(at, Role::Value).collect();
            if values.len() != parts.len() {
                return ret;
            }
            for (i, value) in values.into_iter().enumerate() {
                if matches!(parts[i], Ex::Callable(..)) {
                    let ex = self.ex(value);
                    if ex != Ex::Lit(Op::Null) {
                        let same = given[i].as_ref().is_none_or(|g| *g == ex);
                        given[i] = Some(if same { ex } else { Ex::Unknown });
                    }
                }
            }
        }
        let mut parts = parts;
        for (part, given) in parts.iter_mut().zip(given) {
            if let Some(f @ Ex::Function(_)) = given {
                *part = f;
            }
        }
        match ret {
            Ex::Tuple(_) => Ex::Tuple(parts.into()),
            _ => parts.remove(0),
        }
    }

    /// Bases after the word that opens the list of interfaces.
    fn promised(&self, id: NodeId, bases: &[NodeId]) -> u16 {
        let word = self.rules.implements;
        let tree = self.tree;
        let body = tree.child(id, Role::Body).map_or(tree.node(id).end, |b| tree.node(b).start);
        let start = bases.first().map_or(body, |b| tree.node(*b).start.min(body));
        let start = start.min(tree.node(id).start);
        let head = self.source.get(start as usize..body as usize).unwrap_or("");
        let Some(at) = head.rfind(word).filter(|_| !word.is_empty()) else { return 0 };
        let at = start + at as u32;
        bases.iter().filter(|b| (at..body).contains(&tree.node(**b).start)).count() as u16
    }

    /// A method that only the comment of its class declares.
    fn said_method(&mut self, class: u32, id: NodeId, m: &doc::Method) {
        let path = format!("{}.{}", self.unit.classes[class as usize].path, m.name).into();
        let node = self.tree.node(id);
        let mut f = FnDecl::new(m.name.as_str().into(), path, id, (node.start, node.end), Owner::Class(class));
        f.flags = flag::METHOD | flag::DECLARATION | if m.of_class { flag::STATIC } else { 0 };
        f.receiver = if m.of_class { Receiver::None } else { Receiver::Object };
        for (name, ty, optional) in &m.params {
            let mut param = ParamDecl::new(name.as_str().into());
            param.ty = ty.as_ref().map(|t| self.typed(id, t));
            param.default = optional.then_some(Ex::Unknown);
            f.params.push(param);
        }
        f.ret = m.ret.as_ref().map_or(Ex::Unknown, |t| self.typed(id, t));
        f.annotated = true;
        self.unit.functions.push(f);
    }

    fn exports(&mut self) {
        let mut found = Vec::new();
        for (scope, sym) in self.binds.keys() {
            let prefix = if *scope == 0 {
                String::new()
            } else if self.namespace(*scope) {
                format!("{}.", self.unit.classes[self.class_of[scope] as usize].path)
            } else {
                continue;
            };
            found.push((*scope, *sym, prefix));
        }
        found.sort_unstable();
        for (scope, sym, prefix) in found {
            let mut binds = self.binds[&(scope, sym)].clone();
            if tree_end_matters(self.tree.lang) {
                binds = self.reaching(&binds, self.tree.nodes.len() as NodeId);
                binds.reverse();
            }
            let ex = or(binds.iter().map(|b| self.bound(b)).collect());
            let name = format!("{prefix}{}", self.spelled(sym));
            self.unit.exports.push((name.into(), ex));
        }
    }

    fn returned(&mut self, id: NodeId) -> Ex {
        let tree = self.tree;
        let mine = self.fn_of[&id];
        let (mut returns, mut yields) = (Vec::new(), Vec::new());
        let mut at = id + 1;
        let end = id + tree.node(id).size;
        let mut known = true;
        while at < end {
            let node = tree.node(at);
            if node.kind == Kind::Function {
                at += node.size;
                continue;
            }
            if self.inside[at as usize] == mine {
                match node.kind {
                    Kind::Return => {
                        let values: Vec<_> = tree.with_role(at, Role::Value).collect();
                        returns.push(match values.as_slice() {
                            [] if self.sharp() => Ex::Lit(Op::Void),
                            [] => Ex::Lit(Op::Null),
                            [value] => self.ex(*value),
                            many => Ex::Tuple(many.iter().map(|v| self.ex(*v)).collect()),
                        });
                    }
                    Kind::Yield => yields.push(
                        tree.child(at, Role::Value)
                            .map_or(Ex::Lit(Op::Null), |v| self.ex(v)),
                    ),
                    Kind::YieldFrom => known = false,
                    _ => {}
                }
            }
            at += 1;
        }
        if tree.node(id).is(flag::DECLARATION) {
            Ex::Unknown
        } else if !yields.is_empty() || !known {
            let item = if known { or(yields) } else { Ex::Unknown };
            Ex::Seq(Op::Generator, vec![item].into())
        } else if returns.is_empty() && self.sharp() && self.sharp_throws(id) {
            Ex::Lit(Op::None)
        } else if returns.is_empty() {
            Ex::Lit(if self.sharp() { Op::Void } else { Op::Null })
        } else {
            let mut seen: Vec<Ex> = Vec::new();
            for r in returns {
                if !seen.contains(&r) {
                    seen.push(r);
                }
            }
            or(seen)
        }
    }

    fn call_parts(&mut self, id: NodeId) -> (Ex, Arc<[Arg]>) {
        let tree = self.tree;
        let (callee, most) = if self.sharp() {
            (self.sharp_call(id), 8 * MAX_ARGS)
        } else {
            let callee = tree.child(id, Role::Callee);
            (callee.map_or(Ex::Unknown, |c| self.ex(c)), MAX_ARGS)
        };
        let types: Vec<_> = tree.with_role(id, Role::Type).collect();
        let callee = if self.go && !types.is_empty() && !tree.node(id).is(flag::NEW) {
            // `f[int](x)`
            let types = types.into_iter().map(|t| self.type_at(t)).collect();
            Ex::Inst(callee.into(), types)
        } else {
            callee
        };
        let args: Vec<_> = tree.with_role(id, Role::Arg).take(most).collect();
        let first_arg = args.first().copied();
        let args: Arc<[Arg]> = args
            .into_iter()
            .map(|a| {
                let node = tree.node(a);
                match node.kind {
                    Kind::NamedArg => Arg {
                        name: Some(self.name_of(a)),
                        value: match tree.child(a, Role::Value) {
                            // `TypeVar("Q", default=Set[M])` holds a type.
                            Some(v) if callee.ends_in("TypeVar") => self.type_at(v),
                            Some(v) => self.given(v),
                            None => Ex::Unknown,
                        },
                    },
                    Kind::Spread => Arg {
                        name: Some("*".into()),
                        value: Ex::Unknown,
                    },
                    _ => Arg {
                        name: None,
                        value: self.given(a),
                    },
                }
            })
            .collect();
        let mut args: Vec<Arg> = args.to_vec();
        // `call_user_func('A\\B::m', …)`, `call_user_func([$t, 'm'], …)`: the
        // callable stands by its value, which a plain string otherwise drops.
        if tree.lang == Lang::Php {
            let last = match &callee {
                Ex::Name(name) | Ex::Member(_, name) | Ex::Import(_, Some(name)) => Some(name.trim_start_matches('\\')),
                _ => None,
            };
            let callable = last.is_some_and(|name| name.eq_ignore_ascii_case("call_user_func") || name.eq_ignore_ascii_case("call_user_func_array"));
            if callable {
                if let (Some(first), Some(arg)) = (first_arg, args.first_mut()) {
                    let exact = |at: NodeId| Ex::Exact(Op::Str, php::literal(tree.name(at)).into());
                    let second = |value: &Ex| match value {
                        Ex::Tuple(parts) | Ex::Seq(_, parts) if parts.len() >= 2 => parts.get(1).cloned(),
                        Ex::Inst(class, parts) if class.ends_in("array") => parts.get(1).cloned(),
                        _ => None,
                    };
                    let first = if tree.node(first).kind == Kind::NamedArg {
                        tree.child(first, Role::Value).unwrap_or(first)
                    } else {
                        first
                    };
                    let node = tree.node(first);
                    let named = match node.kind {
                        Kind::Literal if node.op == Op::Str => Some(exact(first)),
                        Kind::List => {
                            let kids: Vec<NodeId> = tree.children(first).map(|c| tree.child(c, Role::Value).unwrap_or(c)).collect();
                            kids.get(1).filter(|at| tree.node(**at).kind == Kind::Literal && tree.node(**at).op == Op::Str).map(|at| exact(*at))
                        }
                        Kind::Call => {
                            let kids: Vec<NodeId> = tree.with_role(first, Role::Arg).collect();
                            kids.get(1).filter(|at| tree.node(**at).kind == Kind::Literal && tree.node(**at).op == Op::Str).map(|at| exact(*at))
                        }
                        _ => None,
                    };
                    if let Some(named) = named {
                        match node.kind {
                            Kind::Literal => arg.value = named,
                            _ => match (&arg.value, second(&arg.value)) {
                                (Ex::Tuple(parts), Some(_)) => {
                                    let mut parts: Vec<Ex> = parts.to_vec();
                                    parts[1] = named;
                                    arg.value = Ex::Tuple(parts.into());
                                }
                                (Ex::Seq(op, parts), Some(_)) => {
                                    let mut parts: Vec<Ex> = parts.to_vec();
                                    parts[1] = named;
                                    arg.value = Ex::Seq(*op, parts.into());
                                }
                                (Ex::Inst(class, parts), Some(_)) => {
                                    let mut parts: Vec<Ex> = parts.to_vec();
                                    parts[1] = named;
                                    arg.value = Ex::Inst(class.clone(), parts.into());
                                }
                                _ => {}
                            },
                        }
                    }
                }
            }
        }
        (callee, args.into())
    }

    fn given(&mut self, id: NodeId) -> Ex {
        let node = self.tree.node(id);
        let text = self.tree.name(id);
        if self.tree.lang == Lang::Python
            && node.kind == Kind::Literal
            && matches!(node.op, Op::Str | Op::Bool)
            && text.len() < 80
        {
            let text = match text.find(['"', '\'']) {
                Some(quote) if node.op == Op::Str => &text[quote..],
                _ => text,
            };
            return Ex::Exact(node.op, text.trim_matches(['"', '\'']).into());
        }
        self.ex(id)
    }

    fn listed(&mut self, value: NodeId, depth: u32) -> Ex {
        let ex = self.ex(value);
        (0..depth).fold(ex, |ex, _| Ex::Seq(Op::ListOf, vec![ex].into()))
    }

    fn bound(&mut self, bind: &Bind) -> Ex {
        let mut ex = match &bind.src {
            Src::Is(ex) => ex.clone(),
            Src::Alias(named) => match (self.rules.written)(self.slice(*named)) {
                Written::Named(name, args) if args.is_empty() && name.starts_with(char::is_alphabetic) && !name.contains('@') => {
                    self.dotted(*named, &name)
                }
                _ => self.type_at(*named),
            },
            Src::Value(node) => self.ex(*node),
            Src::Added(node, depth) => self.listed(*node, *depth),
            Src::Written(types) => {
                let types = types.clone();
                or(types.into_iter().map(|t| self.type_at(t)).collect())
            }
        };
        if matches!(bind.src, Src::Written(_))
            && bind.path.len() == 1
            && matches!(bind.path[0], Step::At(_))
        {
            return ex;
        }
        for step in &bind.path {
            // A literal tuple is unpacked here: `a, b = 1, x`.
            ex = match (step, &ex) {
                (Step::At(i), Ex::Tuple(parts)) if (*i as usize) < parts.len() => {
                    parts[*i as usize].clone()
                }
                (_, Ex::Unknown) => return Ex::Unknown,
                (Step::At(i), _) => Ex::Index(ex.into(), Some(*i)),
                (Step::Field(_), _) if self.rules.sigil => Ex::Index(ex.into(), None),
                (Step::Field(name), _) => Ex::Member(ex.into(), name.clone()),
                (Step::Elem, _) => Ex::Elem(ex.into()),
                (Step::Key, _) => Ex::Key(ex.into()),
                (Step::Value, _) => Ex::Index(ex.into(), None),
                (Step::Enter, _) => Ex::Enter(ex.into()),
            };
        }
        ex
    }

    /// What the name `sym` means at node `at`.
    fn lookup(&mut self, at: NodeId, sym: Sym) -> Ex {
        if self.tree.lang == Lang::Ruby {
            return self.ruby_name(at, sym);
        }
        if !self.rules.guards && !self.rules.fixed_types {
            if let Some(ex) = self.narrowed(at, sym) {
                return ex;
            }
        }
        let tree = self.tree;
        let mut scope = self.scope[at as usize];
        let here = self.inside[at as usize];
        if self.rules.sigil && sym & VARIABLE == 0 {
            return Ex::Name(self.spelled(sym));
        }
        let mut shared = !self.rules.sigil || here == NONE;
        loop {
            shared |= self.globals.contains_key(&(scope, sym));
            if self.rules.sigil && self.namespace(scope) {
                scope = self.scope[scope as usize];
                continue;
            }
            let kind = tree.node(scope).kind;
            if self.sharp() {
                // Members and types are looked up from their class, by `link`.
                if kind == Kind::Class {
                    scope = self.scope[scope as usize];
                    continue;
                }
                if scope == 0 {
                    let found = self
                        .binds
                        .get(&(0, sym))
                        .filter(|b| tree.node(b[0].stmt).kind != Kind::Class && self.sharp_top(at))
                        .cloned();
                    return match found {
                        Some(binds) => self.bound(&binds[0]),
                        None => self.sharp_free(at, tree.text(sym)),
                    };
                }
            }
            let top = scope == 0 || self.namespace(scope);
            // From a function, a top-level name holds its final value: `link` knows it.
            if top && (here != NONE || self.binds.get(&(scope, sym)).is_none_or(|b| b.len() < 2)) {
                break;
            }
            // Methods do not see the names of their class body.
            let hidden =
                kind == Kind::Class && self.inside[at as usize] != self.inside[scope as usize];
            if self.go && scope != 0 {
                let declared = self.binds.get(&(scope, sym));
                let declared = declared.and_then(|b| b.iter().find(|b| b.from <= at));
                if let Some(bind) = declared.cloned() {
                    let ex = self.bound(&bind);
                    if matches!(ex, Ex::Callable(..)) {
                        if let Some(f) = self.only_function(scope, sym, &bind) {
                            return f;
                        }
                    }
                    if matches!(ex, Ex::Function(_)) && self.written_again(scope, sym) {
                        return Ex::Unknown;
                    }
                    return ex;
                }
            } else if !hidden {
                if let Some(binds) = self.binds.get(&(scope, sym)) {
                    let local = self
                        .fn_of
                        .get(&scope)
                        .copied()
                        .unwrap_or(self.inside[scope as usize])
                        == here;
                    let reaching = if local {
                        self.reaching(binds, at)
                    } else {
                        binds.clone()
                    };
                    if reaching.len() > 12
                        && !reaching.iter().all(|b| matches!(b.src, Src::Is(Ex::Function(_))))
                    {
                        return Ex::Unknown;
                    }
                    let mut parts = Vec::new();
                    for bind in &reaching {
                        let ex = self.bound(bind);
                        if !parts.contains(&ex) {
                            parts.push(ex);
                        }
                    }
                    return or(parts);
                }
            }
            scope = self.scope[scope as usize];
        }
        if !shared {
            // A variable of the top level is not seen from a function.
            return Ex::Unknown;
        }
        let name = self.spelled(sym);
        match self.method_around(at) {
            Some(f) if self.rules.implicit_this => Ex::Implicit(f, name),
            _ => Ex::Name(name),
        }
    }

    /// `var walk func(…)`, then `walk = func(…) { … walk(…) … }` and nothing else.
    fn only_function(&self, scope: NodeId, sym: Sym, bind: &Bind) -> Option<Ex> {
        let tree = self.tree;
        if tree.node(bind.stmt).kind != Kind::Let || tree.child(bind.stmt, Role::Value).is_some() {
            return None;
        }
        let mut found = None;
        for at in bind.from..scope + tree.node(scope).size {
            let node = tree.node(at);
            if node.kind != Kind::Name || node.sym != sym {
                continue;
            }
            let up = self.parents[at as usize];
            let above = tree.node(up);
            // Its address is taken: anybody may write to it.
            if above.kind == Kind::Unary && above.op == Op::Ref {
                return None;
            }
            if node.role == Role::Target {
                let value = tree.child(up, Role::Value)?;
                let single = tree.with_role(up, Role::Target).count() == 1;
                if above.kind != Kind::Assign || !single || found.is_some() {
                    return None;
                }
                found = Some(*self.fn_of.get(&value)?);
            }
        }
        found.map(Ex::Function)
    }

    /// `f := func() {}`, then `f = other`.
    fn written_again(&self, scope: NodeId, sym: Sym) -> bool {
        let tree = self.tree;
        (scope..scope + tree.node(scope).size).any(|at| {
            let node = tree.node(at);
            node.kind == Kind::Name
                && node.sym == sym
                && node.role == Role::Target
                && tree.node(self.parents[at as usize]).kind == Kind::Assign
        })
    }

    /// Bindings that may hold at `at`: walk back to one that always runs before.
    fn reaching(&self, binds: &[Bind], at: NodeId) -> Vec<Bind> {
        sci_uast::fuel::burn(binds.len() as u64 / 8);
        let mut out = Vec::new();
        let mut stop = None;
        for bind in binds.iter().rev().filter(|b| b.from <= at) {
            // The signatures written above a function belong to it.
            if stop.is_some() {
                if !self.overload(bind.stmt) {
                    break;
                }
                out.push(bind.clone());
                continue;
            }
            out.push(bind.clone());
            if !matches!(bind.src, Src::Added(..))
                && self.always_before(bind.stmt, at)
                && !self.overload(bind.stmt)
            {
                stop = Some(bind.stmt);
                if self.tree.node(bind.stmt).kind != Kind::Function {
                    break;
                }
            }
        }
        // Around a loop, what comes later has already run once. `at` may be the end.
        let mut up = self.parents.get(at as usize).copied().unwrap_or(NONE);
        while up != NONE && self.tree.node(up).kind != Kind::Function {
            let node = self.tree.node(up);
            let inside = |id: NodeId| id >= up && id < up + node.size;
            if node.kind == Kind::Loop && !stop.is_some_and(|s| s != up && inside(s)) {
                out.extend(
                    binds
                        .iter()
                        .filter(|b| b.from > at && inside(b.stmt))
                        .cloned(),
                );
            }
            up = self.parents[up as usize];
        }
        if out.is_empty() {
            binds.to_vec()
        } else {
            out
        }
    }

    fn always_before(&self, stmt: NodeId, at: NodeId) -> bool {
        let holds = |id: NodeId| at >= id && at < id + self.tree.node(id).size;
        if holds(stmt) {
            return true;
        }
        let mut up = self.parents[stmt as usize];
        loop {
            if up == NONE || holds(up) {
                return true;
            }
            let (node, above) = (self.tree.node(up), self.parents[up as usize]);
            // A `with` body, a `try` body or an expression runs with its parent.
            let runs = match node.kind {
                Kind::Block => {
                    node.role == Role::Body
                        && above != NONE
                        && matches!(self.tree.node(above).kind, Kind::With | Kind::Try)
                        || node.role == Role::Child
                }
                Kind::If => stmt < up + 1 + self.tree.node(up + 1).size,
                Kind::Loop
                | Kind::Function
                | Kind::Case
                | Kind::Catch
                | Kind::Comp
                | Kind::Switch => false,
                _ => true,
            };
            if !runs {
                return false;
            }
            up = above;
        }
    }

    /// What the tests passed on the way to `at` say of the expression there.
    fn guarded(&mut self, at: NodeId) -> Option<Ex> {
        let tree = self.tree;
        let subject = self.slice(at).to_owned();
        if !subject.starts_with('$') || subject.len() > 80 || !self.source.contains("instanceof") && !self.source.contains("sInstanceOf(") {
            return None;
        }
        let (mut child, mut up) = (at, self.parents[at as usize]);
        while up != NONE {
            let node = tree.node(up);
            let role = tree.node(child).role;
            let one = |role| tree.child(up, role);
            let fact = match node.kind {
                Kind::If if role == Role::Then => one(Role::Cond).map(|c| (c, true)),
                Kind::If if role == Role::Else => one(Role::Cond).map(|c| (c, false)),
                Kind::Loop if role == Role::Body => one(Role::Cond).map(|c| (c, true)),
                Kind::Binary if node.op == Op::And && role == Role::Right => one(Role::Left).map(|c| (c, true)),
                Kind::Binary if node.op == Op::Or && role == Role::Right => one(Role::Left).map(|c| (c, false)),
                // `match (true) { $x instanceof Foo => … }`
                Kind::Case if role == Role::Body && tree.with_role(up, Role::Pattern).count() == 1 => {
                    one(Role::Pattern).map(|c| (c, true))
                }
                Kind::Function => {
                    let own = tree.with_role(up, Role::Param).any(|p| subject[1..].starts_with(tree.name(p)));
                    if !node.is(flag::LAMBDA) || own {
                        return None;
                    }
                    None
                }
                Kind::Class if node.op != Op::Namespace => return None,
                _ => None,
            };
            if let Some(ex) = fact.and_then(|(cond, truth)| self.proved(cond, truth, &subject)) {
                return (!self.written_between(up, at, &subject)).then_some(ex);
            }
            if node.kind == Kind::Block {
                let guards = self.guards_of(up);
                for guard in guards.iter().rev().filter(|g| **g < child) {
                    let ex = if tree.node(*guard).kind == Kind::If {
                        let cond = tree.child(*guard, Role::Cond)?;
                        let then = tree.child(*guard, Role::Then).is_some_and(|b| self.leaves(b));
                        self.proved(cond, !then, &subject)
                    } else {
                        self.asserted(*guard, &subject)
                    };
                    if let Some(ex) = ex {
                        return (!self.written_between(*guard, at, &subject)).then_some(ex);
                    }
                }
            }
            child = up;
            up = self.parents[up as usize];
        }
        None
    }

    fn guards_of(&mut self, block: NodeId) -> Arc<[NodeId]> {
        if let Some(found) = self.guards.get(&block) {
            return found.clone();
        }
        let tree = self.tree;
        let found: Arc<[NodeId]> = tree
            .children(block)
            .filter(|s| match tree.node(*s).kind {
                Kind::If => {
                    let out = |role| tree.child(*s, role).map(|b| self.leaves(b));
                    let slice = tree.child(*s, Role::Cond).map_or("", |c| self.slice(c));
                    slice.contains("instanceof") && (out(Role::Then) == Some(true) || out(Role::Else) == Some(true))
                }
                Kind::Call => tree.child(*s, Role::Callee).is_some_and(|c| {
                    matches!(tree.name(c), "assert" | "assertInstanceOf" | "isInstanceOf")
                }),
                _ => false,
            })
            .collect();
        self.guards.insert(block, found.clone());
        found
    }

    /// Does what follows `block` never run after it?
    fn leaves(&self, block: NodeId) -> bool {
        let tree = self.tree;
        match tree.children(block).last().map(|l| (l, tree.node(l).kind)) {
            Some((_, Kind::Return | Kind::Throw | Kind::Continue | Kind::Break)) => true,
            Some((l, Kind::Call)) => tree.child(l, Role::Callee).is_some_and(|c| matches!(tree.name(c), "exit" | "die")),
            _ => false,
        }
    }

    /// `assert($x instanceof T)`, `assertInstanceOf(T::class, $x)`, `isInstanceOf($x, T::class)`
    fn asserted(&mut self, call: NodeId, subject: &str) -> Option<Ex> {
        let tree = self.tree;
        let args: Vec<_> = tree.with_role(call, Role::Arg).collect();
        let (class, value) = match (tree.name(tree.child(call, Role::Callee)?), args.as_slice()) {
            ("assert", [cond, ..]) => return self.proved(*cond, true, subject),
            ("assertInstanceOf", [class, value, ..]) | ("isInstanceOf", [value, class, ..]) => (*class, *value),
            _ => return None,
        };
        (self.slice(value) == subject && tree.name(class) == "class")
            .then(|| tree.child(class, Role::Object).map(|c| self.class_written(c)))?
    }

    /// The class `subject` has when `cond` is `truth`.
    fn proved(&mut self, cond: NodeId, truth: bool, subject: &str) -> Option<Ex> {
        let tree = self.tree;
        let node = tree.node(cond);
        let (left, right) = (tree.child(cond, Role::Left), tree.child(cond, Role::Right));
        match (node.kind, node.op) {
            (Kind::Unary, Op::Not) => self.proved(tree.child(cond, Role::Value)?, !truth, subject),
            (Kind::Binary, Op::And | Op::Or) if (node.op == Op::And) == truth => {
                self.proved(left?, truth, subject).or_else(|| self.proved(right?, truth, subject))
            }
            (Kind::Binary, Op::And | Op::Or) => {
                let (a, b) = (self.proved(left?, truth, subject)?, self.proved(right?, truth, subject)?);
                Some(if a == b { a } else { or(vec![a, b]) })
            }
            (Kind::Binary, Op::InstanceOf) if truth => {
                let mut left = left?;
                if tree.node(left).kind == Kind::Assign {
                    left = tree.child(left, Role::Target)?;
                }
                (self.slice(left) == subject && !self.slice(right?).starts_with('$')).then(|| self.class_written(right.unwrap_or(0)))
            }
            _ => None,
        }
    }

    /// Is `subject`, or the variable it starts from, written after `from` starts and before `at`?
    fn written_between(&self, from: NodeId, at: NodeId, subject: &str) -> bool {
        let tree = self.tree;
        let after = match tree.node(from).kind {
            // The condition itself may assign.
            Kind::If => tree.child(from, Role::Cond).map_or(from, |c| c + tree.node(c).size),
            _ => from + 1,
        };
        (after..at).any(|n| {
            tree.node(n).role == Role::Target
                && matches!(tree.node(n).kind, Kind::Name | Kind::Member)
                && subject
                    .strip_prefix(self.slice(n))
                    .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        })
    }

    /// `isinstance(x, T)` or `x instanceof T` guarding `at`.
    fn narrowed(&mut self, at: NodeId, sym: Sym) -> Option<Ex> {
        let tree = self.tree;
        let (mut child, mut up) = (at, self.parents[at as usize]);
        while up != NONE && tree.node(up).kind != Kind::Function {
            let node = tree.node(up);
            let role = tree.node(child).role;
            if tree.lang == sci_uast::Lang::Ruby && node.kind == Kind::Case {
                if let Some(ty) = self.ruby_case(up, sym) {
                    return Some(ty);
                }
            }
            let guard = match node.kind {
                Kind::If if role == Role::Then => tree.child(up, Role::Cond),
                Kind::Binary if node.op == Op::And && role == Role::Right => {
                    tree.child(up, Role::Left)
                }
                _ => None,
            };
            if let Some(ty) = guard.and_then(|g| self.instance_test(g, at, sym)) {
                // Written again since the test: the test says nothing.
                let rebound = tree.subtree(child).take_while(|n| *n < at).any(|n| {
                    tree.node(n).role == Role::Target
                        && if sym == NONE {
                            self.slice(at).starts_with(self.slice(n))
                        } else {
                            tree.node(n).kind == Kind::Name && self.key(n) == sym
                        }
                });
                return if rebound { None } else { Some(ty) };
            }
            child = up;
            up = self.parents[up as usize];
        }
        None
    }

    /// `sym` is `NONE` when `at` is a member: then the same text is meant.
    fn instance_test(&mut self, cond: NodeId, at: NodeId, sym: Sym) -> Option<Ex> {
        let tree = self.tree;
        let node = tree.node(cond);
        let text = if sym == NONE { self.slice(at).to_owned() } else { String::new() };
        let is_name = |id: Option<NodeId>| {
            id.is_some_and(|i| match tree.node(i).kind {
                Kind::Name => self.key(i) == sym,
                Kind::Member => sym == NONE && i != at && self.slice(i) == text,
                _ => false,
            })
        };
        if tree.lang == sci_uast::Lang::Ruby && node.op != Op::And {
            return self.ruby_test(cond, sym);
        }
        match (node.kind, node.op) {
            (Kind::Binary, Op::And) => {
                let (left, right) = (
                    tree.child(cond, Role::Left)?,
                    tree.child(cond, Role::Right)?,
                );
                self.instance_test(left, at, sym)
                    .or_else(|| self.instance_test(right, at, sym))
            }
            (Kind::Binary, Op::InstanceOf) if is_name(tree.child(cond, Role::Left)) => {
                let class = tree.child(cond, Role::Right);
                class.map(|t| self.class_written(t))
            }
            (Kind::Call, _)
                if tree
                    .child(cond, Role::Callee)
                    .is_some_and(|c| tree.name(c) == "isinstance") =>
            {
                let args: Vec<_> = tree.with_role(cond, Role::Arg).collect();
                let mine = args.len() == 2 && is_name(args.first().copied());
                mine.then(|| self.class_written(args[1]))
            }
            _ => None,
        }
    }

    /// A class given as a value: `(A, B)`, `a.B`.
    fn class_written(&mut self, id: NodeId) -> Ex {
        if self.tree.node(id).kind == Kind::Tuple {
            let kids: Vec<_> = self.tree.children(id).collect();
            or(kids.into_iter().map(|k| self.class_written(k)).collect())
        } else {
            self.type_at(id)
        }
    }

    fn type_at(&mut self, id: NodeId) -> Ex {
        if self.sharp() {
            return self.sharp_type(id, self.slice(id));
        }
        // `Foo Foo;`: the type is looked up among names, and finds itself.
        if self.nesting >= MAX_NESTING || !sci_uast::fuel::burn(1) || !self.busy.insert(id) {
            return Ex::Unknown;
        }
        self.nesting += 1;
        let written = (self.rules.written)(self.slice(id));
        let ex = self.typed(id, &written);
        self.nesting -= 1;
        self.busy.remove(&id);
        ex
    }

    /// A signature does not see the parameters it declares.
    fn outside(&self, at: NodeId) -> NodeId {
        let (mut from, mut child) = (at, at);
        loop {
            let up = self.parents[child as usize];
            if up == NONE {
                return from;
            }
            if self.tree.node(up).kind == Kind::Function
                && self.tree.node(child).role != Role::Body
            {
                from = up;
            }
            child = up;
        }
    }

    /// The class or module a dotted name stands for.
    fn dotted(&mut self, at: NodeId, name: &str) -> Ex {
        let at = if self.go { self.outside(at) } else { at };
        let absolute = name.strip_prefix('\\');
        let mut parts = absolute.unwrap_or(name).split('.');
        let first = parts.next().unwrap_or("");
        if absolute.is_some() || self.rules.sigil {
            let mut ex = match absolute {
                Some(_) => Ex::Import("".into(), Some(first.into())),
                None => Ex::Name(first.into()),
            };
            for part in parts {
                ex = Ex::Member(ex.into(), part.into());
            }
            return ex;
        }
        let mut ex = match self.tree.strings.iter().position(|s| s == first) {
            Some(sym) => {
                // An annotation never names a parameter.
                let mut from = at;
                while self.tree.node(from).role == Role::Param
                    || self.tree.node(self.parents[from as usize].min(from)).role == Role::Param
                    || self.tree.node(from).role == Role::Type
                        && self.parents[from as usize] != NONE
                        && self.tree.node(self.parents[from as usize]).kind == Kind::Function
                {
                    from = self.parents[from as usize];
                    if from == NONE || from == 0 {
                        break;
                    }
                }
                self.lookup(if from == NONE { 0 } else { from }, sym as Sym)
            }
            None => match self.method_around(at) {
                Some(f) if self.rules.implicit_this => Ex::Implicit(f, first.into()),
                _ => Ex::Name(first.into()),
            },
        };
        for part in parts {
            ex = Ex::Member(ex.into(), part.into());
        }
        ex
    }

    /// Does `name` keep the meaning `typing` or the builtins give it?
    fn typing(&mut self, at: NodeId, name: &str) -> bool {
        const HOMES: [&str; 5] = ["typing", "typing_extensions", "collections", "collections.abc", "builtins"];
        if HOMES.contains(&&*self.unit.module) {
            return true;
        }
        let first = name.split('.').next().unwrap_or("");
        let Some(sym) = self.tree.strings.iter().position(|s| s == first) else {
            return !name.contains('.');
        };
        let found = match self.dotted(at, first) {
            Ex::Name(_) => match self.binds.get(&(0, sym as Sym)).map(Vec::as_slice) {
                None => return !name.contains('.'),
                Some(binds) => match &binds[binds.len() - 1].src {
                    Src::Is(ex) => ex.clone(),
                    _ => return false,
                },
            },
            ex => ex,
        };
        matches!(&found, Ex::Import(module, _) if HOMES.contains(&&**module))
    }

    fn typed(&mut self, at: NodeId, written: &Written) -> Ex {
        match written {
            Written::Unknown => Ex::Unknown,
            Written::Null => Ex::Lit(Op::Null),
            Written::Text(_) => Ex::Unknown,
            Written::Or(parts) => {
                // typeshed writes `str | Any` for "a string, or `None` when you know better".
                let vague = |p: &Written| {
                    matches!(p, Written::Named(n, _) if matches!(&**n, "Any" | "MaybeNone" | "Incomplete"))
                };
                let library = self.unit.library && self.tree.lang == Lang::Python;
                let some = parts.iter().any(|p| !vague(p));
                let real = parts.iter().filter(|p| !(library && some && vague(p)));
                or(real.map(|p| self.typed(at, p)).collect())
            }
            Written::Tuple(parts) => Ex::Tuple(parts.iter().map(|p| self.typed(at, p)).collect()),
            Written::Depends(param, when, both) => Ex::Depends(
                param.as_str().into(),
                *when,
                Arc::new([self.typed(at, &both[0]), self.typed(at, &both[1])]),
            ),
            Written::Function(params, ret) => Ex::Callable(
                params.iter().map(|p| self.typed(at, p)).collect(),
                self.typed(at, ret).into(),
            ),
            Written::Named(name, args) => {
                if args.is_empty() {
                    if let Some(var) = self.type_var(at, name) {
                        return Ex::Var(var);
                    }
                }
                if let Some(offset) = name.strip_prefix("struct@") {
                    let start = offset.parse::<u32>().unwrap_or(0) + self.tree.node(at).start;
                    let class = self.unnamed.get(&start);
                    return class.map_or(Ex::Unknown, |c| {
                        Ex::Inst(Ex::Class(*c).into(), Arc::new([]))
                    });
                }
                let last = name.rsplit('.').next().unwrap_or(name);
                if self.tree.lang == Lang::Python && self.typing(at, name) {
                    match (last, args.as_slice()) {
                        ("Optional", [one]) => {
                            return or(vec![self.typed(at, one), Ex::Lit(Op::Null)])
                        }
                        ("Union", many) => {
                            return or(many.iter().map(|p| self.typed(at, p)).collect())
                        }
                        (
                            "Annotated" | "Final" | "ClassVar" | "Required" | "NotRequired"
                            | "ReadOnly",
                            [one, ..],
                        ) => return self.typed(at, one),
                        ("Type" | "type", [Written::Named(class, args)]) => {
                            if self.typing(at, class) && class.ends_with("Any") {
                                return Ex::Unknown;
                            }
                            if self.type_param(at, class) {
                                return Ex::Member(Arc::new(Ex::Var(class.as_str().into())), "__class__".into());
                            }
                            if class.ends_with("Self") && self.typing(at, class) {
                                return Ex::Member(Arc::new(Ex::Var("Self".into())), "__class__".into());
                            }
                            let _ = args;
                            return Ex::Member(
                                Arc::new(self.typed(at, &Written::Named(class.clone(), vec![]))),
                                "__class__".into(),
                            );
                        }
                        ("Type" | "type", [Written::Or(many)]) => {
                            let one = |p: &Written| Written::Named("type".into(), vec![p.clone()]);
                            return or(many.iter().map(|p| self.typed(at, &one(p))).collect());
                        }
                        ("Any" | "object", []) => return Ex::Unknown,
                        ("Final" | "ClassVar", []) => return Ex::Unknown,
                        ("Literal", many) => {
                            let values: Arc<[Name]> = many
                                .iter()
                                .filter_map(|w| match w {
                                    Written::Named(n, _) | Written::Text(n) => Some(n.as_str().into()),
                                    _ => None,
                                })
                                .collect();
                            let op = match values.first().map(|v| &**v) {
                                Some("True" | "False") => Op::Bool,
                                Some(v) if v.starts_with(|c: char| c.is_ascii_digit()) => Op::Int,
                                Some(v) if v.contains('.') => return Ex::Unknown,
                                Some(_) if self.slice(at).contains(['"', '\'']) => Op::Str,
                                _ => return Ex::Unknown,
                            };
                            return Ex::OneOf(op, values);
                        }
                        ("Self", []) => return Ex::Var("Self".into()),
                        ("LiteralString" | "Text", []) => return Ex::Lit(Op::Str),
                        ("List" | "list", _) => {
                            return Ex::Seq(
                                Op::ListOf,
                                args.iter().map(|a| self.typed(at, a)).collect(),
                            )
                        }
                        ("Set" | "FrozenSet" | "set" | "frozenset", _)
                            if !name.contains("sets") =>
                        {
                            return Ex::Seq(
                                Op::SetOf,
                                args.iter().map(|a| self.typed(at, a)).collect(),
                            )
                        }
                        ("Dict" | "dict", _) => {
                            return Ex::Seq(
                                Op::MapOf,
                                args.iter().map(|a| self.typed(at, a)).collect(),
                            )
                        }
                        ("DefaultDict" | "OrderedDict" | "Counter" | "ChainMap" | "Deque", _)
                            if name.starts_with("typing.") || name == last =>
                        {
                            let class = match last {
                                "DefaultDict" => "defaultdict",
                                "Deque" => "deque",
                                other => other,
                            };
                            let class = Ex::Import("collections".into(), Some(class.into()));
                            return Ex::Inst(
                                class.into(),
                                args.iter().map(|a| self.typed(at, a)).collect(),
                            );
                        }
                        ("Tuple" | "tuple", many) if !many.is_empty() => {
                            return if many.last() == Some(&Written::Unknown) && many.len() == 2 {
                                // `tuple[int, ...]`
                                Ex::Seq(Op::ListOf, vec![self.typed(at, &many[0])].into())
                            } else {
                                Ex::Tuple(many.iter().map(|p| self.typed(at, p)).collect())
                            };
                        }
                        ("Callable", [params, ret]) => {
                            let params = match params {
                                Written::Tuple(p) => p.clone(),
                                Written::Named(n, p) if n == "[]" => p.clone(),
                                _ => vec![],
                            };
                            return Ex::Callable(
                                params.iter().map(|p| self.typed(at, p)).collect(),
                                self.typed(at, ret).into(),
                            );
                        }
                        _ => {}
                    }
                }
                if self.tree.lang == sci_uast::Lang::Php {
                    if let Some(ex) = self.php_word(at, name, args) {
                        return ex;
                    }
                }
                let args: Arc<[Ex]> = args.iter().map(|a| self.typed(at, a)).collect();
                match name.as_str() {
                    "[]" => Ex::Seq(Op::ListOf, args),
                    "map" if args.len() == 2 => Ex::Seq(Op::MapOf, args),
                    "chan" if self.go => Ex::Seq(Op::Generator, args),
                    _ => Ex::Inst(self.dotted(at, name).into(), args),
                }
            }
        }
    }

    fn php_word(&mut self, at: NodeId, name: &str, args: &[Written]) -> Option<Ex> {
        let of = |r: &mut Self| args.iter().map(|a| r.typed(at, a)).collect::<Arc<[Ex]>>();
        Some(match php::word(name, args.len())? {
            php::Word::Literal(op) => Ex::Lit(op),
            php::Word::List => Ex::Seq(Op::ListOf, of(self)),
            php::Word::Map => Ex::Seq(Op::MapOf, of(self)),
            php::Word::Any => Ex::Unknown,
            php::Word::Receiver => Ex::Var("Self".into()),
            php::Word::This => {
                let of = of(self);
                let class = match self.tree.node(at).kind {
                    Kind::Class => self.class_of.get(&at).copied(),
                    _ => self.class_around(at),
                };
                match class {
                    // In a trait it is the class that uses it.
                    Some(c) if self.unit.classes[c as usize].op != Op::Trait => {
                        // The same type arguments as the object at hand.
                        let own = self.docs.get(&self.unit.classes[c as usize].node);
                        let own = own.map_or(vec![], |d| d.vars.iter().map(|v| Ex::Var(v.as_str().into())).collect());
                        Ex::Inst(Ex::Class(c).into(), if of.is_empty() { own.into() } else { of })
                    }
                    _ => Ex::Var("Self".into()),
                }
            }
            // `new $class` builds one: a function that returns it.
            php::Word::ClassName => Ex::Callable(Arc::new([]), of(self)[0].clone().into()),
        })
    }

    fn class_around(&self, id: NodeId) -> Option<u32> {
        let mut up = self.parents[id as usize];
        while up != NONE {
            if let Some(class) = self.class_of.get(&up).filter(|_| !self.namespace(up)) {
                return Some(*class);
            }
            up = self.parents[up as usize];
        }
        None
    }

    /// The expression at `id`, local names replaced by what they hold.
    fn ex(&mut self, id: NodeId) -> Ex {
        if let Some((ex, _)) = self.memo.get(&id) {
            return ex.clone();
        }
        if self.nesting >= MAX_NESTING || !self.busy.insert(id) {
            return Ex::Unknown;
        }
        self.nesting += 1;
        let ex = stacker::maybe_grow(64 * 1024, 1024 * 1024, || self.build(id));
        self.nesting -= 1;
        self.busy.remove(&id);
        let most = if is_script(self.tree.lang) { script::MAX_PARTS } else { MAX_PARTS };
        let size = parts(&ex, most);
        let ex = if size > most { Ex::Unknown } else { ex };
        self.memo.insert(id, (ex.clone(), size));
        ex
    }

    fn build(&mut self, id: NodeId) -> Ex {
        let tree = self.tree;
        let node = *tree.node(id);
        if is_script(tree.lang) {
            if let Some(ex) = self.script_value(id) {
                return ex;
            }
        }
        if tree.lang == Lang::Ruby {
            if let Some(ex) = self.ruby_value(id) {
                return ex;
            }
        }
        if self.sharp() {
            if let Some(ex) = self.sharp_ex(id) {
                return ex;
            }
        }
        if self.tests && node.kind == Kind::Member {
            if let Some(tested) = self.narrowed(id, NONE) {
                return tested;
            }
        }
        match node.kind {
            Kind::Name if self.is_this(id) => match self.method_around(id) {
                // `self` may be assigned again; nobody does.
                Some(f) => Ex::This(f),
                None => Ex::Unknown,
            },
            Kind::Name if self.rules.sigil && self.slice(id).starts_with('\\') => {
                Ex::Import("".into(), Some(self.name_of(id)))
            }
            Kind::Name | Kind::Member | Kind::Index if self.rules.guards && node.role != Role::Target => {
                match self.guarded(id) {
                    Some(ex) => ex,
                    None => self.plain(id),
                }
            }
            _ => self.plain(id),
        }
    }

    fn plain(&mut self, id: NodeId) -> Ex {
        let tree = self.tree;
        let node = *tree.node(id);
        let kid = |role| tree.child(id, role);
        let kids = || tree.children(id).collect::<Vec<_>>();
        match node.kind {
            Kind::Name => self.lookup(id, self.key(id)),
            Kind::This => match self.method_around(id) {
                Some(f) => Ex::This(f),
                // `self::X` in the value of a field.
                None if node.is(flag::STATIC) => self.class_around(id).map_or(Ex::Unknown, Ex::Class),
                None => Ex::Unknown,
            },
            Kind::Super => self.method_around(id).map_or(Ex::Unknown, Ex::Super),
            // `'App\Shapes\Circle'`: the name of a class.
            Kind::Literal if self.rules.sigil && node.op == Op::Str && php::class_text(tree.name(id)).is_some() => {
                let class = php::class_text(tree.name(id)).unwrap_or_default();
                Ex::Import("".into(), Some(class.into()))
            }
            Kind::Literal => Ex::Lit(node.op),
            Kind::Template => Ex::Lit(Op::Str),
            Kind::Function => Ex::Function(self.fn_of[&id]),
            Kind::Class => Ex::Class(self.class_of[&id]),
            Kind::Member => match kid(Role::Object) {
                Some(object) => {
                    let object = self.ex(object);
                    if object == Ex::Unknown {
                        // Keep the name: a unique method name is still a hint.
                        Ex::Member(Ex::Unknown.into(), self.member_name(id))
                    } else {
                        Ex::Member(object.into(), self.member_name(id))
                    }
                }
                None => Ex::Name(self.sym(tree.name(id))),
            },
            Kind::Call => {
                if let Some(callee) = kid(Role::Callee) {
                    if tree.node(callee).kind == Kind::Name && tree.lang == Lang::Python {
                        let args: Vec<_> = tree.with_role(id, Role::Arg).collect();
                        match (tree.name(callee), args.as_slice()) {
                            ("super", args) => {
                                let Some(f) = self.method_around(id) else {
                                    return Ex::Unknown;
                                };
                                let own = match self.unit.functions[f as usize].owner {
                                    Owner::Class(c) => Some(Ex::Class(c)),
                                    _ => None,
                                };
                                let named = args.first().map(|c| (self.ex(*c), tree.name(*c)));
                                return match (named, own) {
                                    (Some((ex, name)), Some(Ex::Class(c)))
                                        if Ex::Class(c) != ex
                                            && *self.unit.classes[c as usize].name != *name =>
                                    {
                                        Ex::Above(f, ex.into())
                                    }
                                    _ => Ex::Super(f),
                                };
                            }
                            ("type", [one]) if tree.node(*one).kind != Kind::Spread => {
                                let one = self.ex(*one);
                                return Ex::Member(one.into(), "__class__".into());
                            }
                            ("cast", [ty, _]) => return self.type_at(*ty),
                            // `enumerate(xs)` hands over pairs of an int and an element of `xs`.
                            ("enumerate", [one, ..]) if tree.node(*one).kind != Kind::Spread => {
                                let of = self.ex(*one);
                                return Ex::Seq(Op::Generator, vec![Ex::Tuple(vec![Ex::Lit(Op::Int), Ex::Elem(of.into())].into())].into());
                            }
                            ("getattr", [of, name, rest @ ..])
                                if tree.node(*name).kind == Kind::Literal =>
                            {
                                let field = tree.name(*name).trim_matches(['"', '\'']).into();
                                let member = Ex::Member(self.ex(*of).into(), field);
                                return match rest {
                                    [other] => or(vec![member, self.ex(*other)]),
                                    _ => member,
                                };
                            }
                            _ => {}
                        }
                    }
                    if self.rules.sigil && tree.name(callee) == "clone" && tree.node(callee).kind == Kind::Name {
                        return kid(Role::Arg).map_or(Ex::Unknown, |a| self.ex(a));
                    }
                }
                if let Some(class) = self.class_of.get(&id) {
                    return Ex::Class(*class);
                }
                let (callee, args) = self.call_parts(id);
                if tree.lang == Lang::Python && callee.ends_in("import_module") {
                    if let [Arg { value: Ex::Exact(Op::Str, name), .. }] = &args[..] {
                        return Ex::Import(name.clone(), None);
                    }
                }
                if self.go {
                    let first = tree.child(id, Role::Arg);
                    match (&callee, first) {
                        (Ex::Name(name), Some(first)) if &**name == "make" => {
                            return if tree.node(first).kind == Kind::Type {
                                self.type_at(first)
                            } else {
                                Ex::Inst(self.ex(first).into(), Arc::new([]))
                            };
                        }
                        _ => {}
                    }
                    if node.is(flag::NEW) {
                        let types: Vec<_> = tree.with_role(id, Role::Type).collect();
                        let types = types.into_iter().map(|t| self.type_at(t)).collect();
                        return match tree.child(id, Role::Callee) {
                            Some(t) if tree.node(t).kind == Kind::Type => self.type_at(t),
                            _ => Ex::Inst(callee.into(), types),
                        };
                    }
                }
                Ex::Call(callee.into(), args, node.is(flag::NEW))
            }
            Kind::Index => {
                let object = kid(Role::Object).map_or(Ex::Unknown, |o| self.ex(o));
                let index = kid(Role::Index);
                match index.map(|i| tree.node(i)) {
                    Some(i) if i.kind == Kind::Slice && tree.lang == Lang::Python => {
                        match object {
                            Ex::Unknown => object,
                            of => Ex::Index(of.into(), Some(SLICE)),
                        }
                    }
                    Some(i) if i.kind == Kind::Slice || i.kind == Kind::Range => object,
                    Some(i) if i.kind == Kind::Literal && i.op == Op::Int => {
                        Ex::Index(object.into(), tree.text(i.sym).parse().ok())
                    }
                    _ => Ex::Index(object.into(), None),
                }
            }
            Kind::Slice => kid(Role::Object).map_or(Ex::Unknown, |o| self.ex(o)),
            Kind::Binary if tree.lang == Lang::Python && lang::python::method(node.op).is_some() => {
                let left = kid(Role::Left).map_or(Ex::Unknown, |s| self.ex(s));
                let right = kid(Role::Right).map_or(Ex::Unknown, |s| self.ex(s));
                Ex::Op(node.op, left.into(), right.into())
            }
            Kind::Binary => {
                use Op::*;
                let side =
                    |r: &mut Self, role| tree.child(id, role).map_or(Ex::Unknown, |s| r.ex(s));
                match node.op {
                    Eq | Ne | Lt | Le | Gt | Ge | Is | IsNot | In | NotIn | Match | NotMatch
                    | InstanceOf | Xor => Ex::Lit(Bool),
                    And | Or if self.rules.fixed_types => Ex::Lit(Bool),
                    And | Or | Nullish => {
                        let left = side(self, Role::Left);
                        let right = side(self, Role::Right);
                        // `x = x or []`: an unknown left side teaches nothing.
                        if left == right {
                            left
                        } else {
                            or(vec![Ex::Unwrap(left.into()), right])
                        }
                    }
                    Concat => Ex::Lit(Str),
                    Add | Sub | Mul | IntDiv | Mod | Pow | BitAnd | BitOr | BitXor | Div => {
                        let left = side(self, Role::Left);
                        let right = side(self, Role::Right);
                        match (&left, &right) {
                            (Ex::Lit(Int), Ex::Lit(_)) if node.op != Mul => right,
                            (Ex::Lit(Int | Float), other) if !matches!(other, Ex::Lit(_)) => {
                                other.clone()
                            }
                            _ => left,
                        }
                    }
                    _ => side(self, Role::Left),
                }
            }
            Kind::Unary => {
                let value = kid(Role::Value).map_or(Ex::Unknown, |v| self.ex(v));
                match node.op {
                    Op::Not | Op::Defined => Ex::Lit(Op::Bool),
                    Op::TypeOf => Ex::Lit(Op::Str),
                    Op::SizeOf => Ex::Lit(Op::Int),
                    Op::Await => Ex::Await(value.into()),
                    Op::Try | Op::NonNull => Ex::Unwrap(value.into()),
                    Op::Receive => Ex::Elem(value.into()),
                    _ => value,
                }
            }
            Kind::If => {
                let sides: Vec<_> = [Role::Then, Role::Else]
                    .into_iter()
                    .filter_map(kid)
                    .collect();
                or(sides.into_iter().map(|s| self.ex(s)).collect())
            }
            Kind::Switch => {
                let arms: Vec<_> = tree
                    .with_role(id, Role::Case)
                    .filter_map(|c| tree.child(c, Role::Body))
                    .collect();
                or(arms.into_iter().map(|a| self.ex(a)).collect())
            }
            // The value of a block is its last expression.
            Kind::Block => kids()
                .last()
                .map_or(Ex::Lit(Op::Null), |last| self.ex(*last)),
            Kind::Assign | Kind::Let | Kind::Item | Kind::NamedArg | Kind::Entry | Kind::Return => {
                kid(Role::Value).map_or(Ex::Unknown, |v| self.ex(v))
            }
            // `[$a, $b]`: few enough to be a tuple.
            Kind::List
                if self.rules.sigil
                    && (2..=6).contains(&kids().len())
                    && kids().iter().all(|k| tree.node(*k).kind != Kind::Spread) =>
            {
                Ex::Tuple(kids().into_iter().map(|k| self.ex(k)).collect())
            }
            Kind::List | Kind::Set => {
                let op = if node.kind == Kind::List {
                    Op::ListOf
                } else {
                    Op::SetOf
                };
                if self.rules.sigil && kids().is_empty() {
                    return Ex::Seq(op, Arc::new([]));
                }
                Ex::Seq(op, vec![self.common(&kids())].into())
            }
            Kind::Map => {
                let entries = kids();
                let keys: Vec<_> = entries
                    .iter()
                    .filter_map(|e| tree.child(*e, Role::Key))
                    .collect();
                let values: Vec<_> = entries
                    .iter()
                    .filter_map(|e| tree.child(*e, Role::Value))
                    .collect();
                Ex::Seq(
                    Op::MapOf,
                    vec![self.common(&keys), self.common(&values)].into(),
                )
            }
            Kind::Tuple => Ex::Tuple(kids().into_iter().map(|k| self.ex(k)).collect()),
            Kind::Comp => {
                let value = kid(Role::Value).map_or(Ex::Unknown, |v| self.ex(v));
                let key = kid(Role::Key).map(|k| self.ex(k));
                Ex::Seq(node.op, key.into_iter().chain([value]).collect())
            }
            Kind::Range => Ex::Seq(Op::ListOf, vec![Ex::Lit(Op::Int)].into()),
            Kind::Cast | Kind::Composite => match kid(Role::Type) {
                Some(ty) => self.type_at(ty),
                None => Ex::Unknown,
            },
            Kind::Type => self.type_at(id),
            Kind::Spread => Ex::Unknown,
            // It gives no value: the other side does.
            Kind::Throw if self.rules.sigil => Ex::Lit(Op::Null),
            _ => Ex::Unknown,
        }
    }

    /// The one type of all of `nodes`, looking at the first few.
    fn common(&mut self, nodes: &[NodeId]) -> Ex {
        let mut out: Vec<Ex> = Vec::new();
        for node in nodes.iter().take(16) {
            let ex = match self.tree.node(*node).kind {
                // `[*a, *b]`
                Kind::Spread => match self.tree.child(*node, Role::Value) {
                    Some(value) => Ex::Elem(self.ex(value).into()),
                    None => Ex::Unknown,
                },
                _ => self.ex(*node),
            };
            if !out.contains(&ex) {
                out.push(ex);
            }
        }
        or(out)
    }
}

/// In a script, the last assignment is the one the rest of the project sees.
fn tree_end_matters(lang: Lang) -> bool {
    lang == Lang::Python
}

fn mentions(ex: &Ex, is: &dyn Fn(&Ex) -> bool) -> bool {
    is(ex) || {
        let mut found = false;
        each_part(ex, &mut |part| found = found || mentions(part, is));
        found
    }
}

/// Size of an expression, counted up to `limit`.
fn parts(ex: &Ex, limit: u32) -> u32 {
    let mut stack = vec![ex];
    let mut n = 0;
    while let Some(ex) = stack.pop() {
        n += 1;
        if n > limit {
            return n;
        }
        each_part(ex, &mut |part| stack.push(part));
    }
    n
}

fn each_part<'e>(ex: &'e Ex, f: &mut dyn FnMut(&'e Ex)) {
    match ex {
        Ex::Member(a, _)
        | Ex::Index(a, _)
        | Ex::Above(_, a)
        | Ex::Elem(a)
        | Ex::Key(a)
        | Ex::Enter(a)
        | Ex::Await(a)
        | Ex::Unwrap(a) => f(a),
        Ex::Call(a, args, _) => {
            f(a);
            args.iter().for_each(|a| f(&a.value));
        }
        Ex::Seq(_, many) | Ex::Tuple(many) | Ex::Or(many) | Ex::And(many) | Ex::Rel(_, many) => {
            many.iter().for_each(f)
        }
        Ex::Op(_, a, b) => {
            f(a);
            f(b);
        }
        Ex::Inst(a, many) | Ex::Given(a, many) | Ex::Callable(many, a) => {
            f(a);
            many.iter().for_each(f);
        }
        Ex::Depends(_, _, both) => both.iter().for_each(f),
        Ex::Record(many) => many.iter().for_each(|m| f(&m.1)),
        _ => {}
    }
}
