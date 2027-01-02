//! What is Ruby's own when a file is read: `a.b` and a bare `a` are calls, a
//! `def` closes the scope, blocks are methods of somebody, macros declare.
use super::*;
use crate::lang::ruby::{camel, singular, uses};

const TOP: u32 = u32::MAX;

#[derive(Default)]
pub(super) struct Extra {
    /// Functions no `def` wrote, and where their result comes from.
    made: HashMap<u32, Made>,
    /// Blocks that are the body of a class: `Class.new { … }`, `describe … do`.
    bodies: HashMap<NodeId, u32>,
    /// `base.class_eval { … }` of a module: its definitions are the module's.
    hooks: HashMap<NodeId, u32>,
    /// Calls whose value is a class: `Struct.new(…)`.
    classes: HashMap<NodeId, u32>,
    /// `include M`: class, rank among its mixins, `M`.
    mixins: Vec<(u32, usize, NodeId)>,
    /// What `described_class` is, by group.
    described: HashMap<u32, NodeId>,
    calls: Vec<NodeId>,
    /// A file that is the body of a Chef resource: the resource, and what runs its actions.
    chef: Option<(u32, u32)>,
    /// Groups that are the block of a word of the project, which may run it on a group of its own.
    given: Vec<(u32, NodeId)>,
    /// Fields whose type a macro says.
    typed: Vec<(u32, Name, Ex)>,
}

#[derive(Clone)]
enum Made {
    /// `attr_reader`
    Field(Name),
    /// `attr_writer`
    Store(Name),
    /// `alias a b`: the same method.
    Alias(Name),
    /// `delegate :a, to: :b`: method `.1` of `.0`.
    On(Ex, Name),
    Is(Ex),
    /// Gives an object of `.0`, and runs its block on it.
    Builds(Ex),
    /// `Struct.new(:a, :b)` takes them in this order.
    Members(Vec<Name>),
}

fn constant(name: &str) -> bool {
    name.starts_with(char::is_uppercase)
}

/// `:string` in a declaration of settings or of attributes.
fn plain(kind: &str) -> Ex {
    let class = match kind {
        "string" | "path" | "text" | "uri" | "encoding" => "String",
        "integer" | "size" | "number" | "big_integer" => "Integer",
        "float" | "time" => "Float",
        "bool" | "boolean" => "TrueClass",
        "array" => "Array",
        "hash" => "Hash",
        "regexp" => "Regexp",
        "enum" => "Symbol",
        "date" => "Date",
        "datetime" => "ActiveSupport.TimeWithZone",
        "decimal" => "BigDecimal",
        _ => return Ex::Unknown,
    };
    object(top(class))
}

pub(super) fn top(name: &str) -> Ex {
    let mut parts = name.split('.');
    let mut ex = Ex::Within(TOP, parts.next().unwrap_or("").into(), true);
    for part in parts {
        ex = Ex::Member(ex.into(), part.into());
    }
    ex
}

fn object(class: Ex) -> Ex {
    Ex::Inst(class.into(), Arc::new([]))
}

fn call(of: Ex, name: &str, args: Vec<Arg>) -> Ex {
    Ex::Call(Ex::Member(of.into(), name.into()).into(), args.into(), false)
}

impl Reader<'_> {
    pub(super) fn ruby(&mut self) {
        let tree = self.tree;
        self.unit.uses = uses(&self.unit.path, self.source);
        self.chef();
        for id in 1..tree.nodes.len() as NodeId {
            let up = self.parents[id as usize];
            self.scope[id as usize] = if self.is_scope(up) { up } else { self.scope[up as usize] };
            self.inside[id as usize] = match self.fn_of.get(&up) {
                Some(f) => *f,
                None => self.inside[up as usize],
            };
            match tree.node(id).kind {
                Kind::Function => self.ruby_function(id),
                Kind::Class => self.ruby_class(id),
                Kind::Call => self.ruby_macro(id),
                Kind::Let if tree.node(id).op == Op::Alias => {
                    let word = |role| tree.child(id, role).map(|n| tree.name(n).trim_start_matches(':'));
                    if let (Some(new), Some(old)) = (word(Role::Target), word(Role::Value)) {
                        self.make(id, id, new, Made::Alias(old.into()), false);
                    }
                }
                _ => {}
            }
        }
        for assignments in [false, true] {
            for id in 0..tree.nodes.len() as NodeId {
                if (tree.node(id).kind == Kind::Assign) == assignments {
                    self.ruby_bind(id);
                }
            }
        }
        for list in self.binds.values_mut() {
            list.sort_by_key(|b| (b.from, b.stmt));
        }
        self.ruby_describe();
    }

    /// Local variables do not cross a `def`, a `class` or a `module`.
    pub(super) fn gate(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        self.tree.lang == sci_uast::Lang::Ruby
            && (node.kind == Kind::Class || node.kind == Kind::Function && !node.is(flag::LAMBDA))
    }

    // Where a node stands.

    /// Class whose constants are in reach.
    fn cref(&self, id: NodeId) -> u32 {
        let mut up = self.parents[id as usize];
        while up != NONE {
            if self.tree.node(up).kind == Kind::Class {
                return self.class_of.get(&up).copied().unwrap_or(TOP);
            }
            up = self.parents[up as usize];
        }
        TOP
    }

    /// Class that takes the methods defined here; `None` inside a method.
    fn definee(&self, id: NodeId) -> Option<u32> {
        let mut up = self.parents[id as usize];
        while up != NONE {
            let node = self.tree.node(up);
            if let Some(c) = self.ruby.bodies.get(&up).or(self.ruby.hooks.get(&up)) {
                return Some(*c);
            }
            match node.kind {
                Kind::Class => return self.class_of.get(&up).copied(),
                Kind::Function if !node.is(flag::LAMBDA) => return None,
                _ => up = self.parents[up as usize],
            }
        }
        None
    }

    /// Under a condition, in what a module does to those it is mixed into.
    fn asks_first(&self, id: NodeId) -> bool {
        let (mut up, mut asked) = (self.parents[id as usize], false);
        while up != NONE && self.tree.node(up).kind != Kind::Class {
            if self.ruby.hooks.contains_key(&up) {
                return asked;
            }
            asked |= self.tree.node(up).kind == Kind::If;
            up = self.parents[up as usize];
        }
        false
    }

    /// `base` of `def self.included(base)`: what it is given goes with the module.
    fn hooked(&self, base: NodeId) -> Option<u32> {
        let tree = self.tree;
        let mut up = self.parents[base as usize];
        while tree.node(up).kind != Kind::Function || tree.node(up).is(flag::LAMBDA) {
            up = self.parents[up as usize];
            if up == NONE {
                return None;
            }
        }
        let hook = matches!(&*self.name_of(up), "included" | "extended" | "prepended" | "append_features");
        let given = tree.child(up, Role::Param).is_some_and(|p| tree.name(p) == tree.name(base));
        if !hook || !given {
            return None;
        }
        self.definee(up)
    }

    /// The object that receives a bare call at `id`.
    fn self_at(&self, id: NodeId) -> Ex {
        let mut up = self.parents[id as usize];
        while up != NONE {
            if let Some(c) = self.ruby.bodies.get(&up) {
                return Ex::Class(*c);
            }
            match self.tree.node(up).kind {
                Kind::Class => return self.class_of.get(&up).map_or(Ex::Unknown, |c| Ex::Class(*c)),
                Kind::Function => return self.fn_of.get(&up).map_or(Ex::Unknown, |f| Ex::This(*f)),
                _ => up = self.parents[up as usize],
            }
        }
        let mut parts = self.unit.path.rsplit('/');
        let (file, folder) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let main = match (file, folder) {
            ("Gemfile", _) => "Bundler.Dsl",
            ("Rakefile" | "rakefile", _) => "Rake.DSL",
            _ if file.ends_with(".rake") => "Rake.DSL",
            ("config.ru", _) => "Rack.Builder",
            ("metadata.rb", _) => "Chef.Cookbook.Metadata",
            (_, "recipes") => "Chef.Recipe",
            (_, "attributes") => "Chef.Node",
            _ if self.unit.path.contains("acceptance/") && !file.ends_with("_spec.rb") => "Beaker.TestCase",
            _ => return object(top("Object")),
        };
        Ex::Unwrap(object(top(main)).into())
    }

    fn chef(&mut self) {
        let tree = self.tree;
        let mut parts = self.unit.path.split('/').rev();
        let stem = parts.next().unwrap_or("").trim_end_matches(".rb").to_owned();
        if !parts.any(|p| p == "resources") {
            return;
        }
        let calls: Vec<NodeId> = (1..tree.nodes.len() as NodeId)
            .filter(|n| tree.node(*n).kind == Kind::Call && self.parents[*n as usize] == 0)
            .collect();
        let said = |word: &str| calls.iter().copied().find(|c| self.bare(*c) == Some(word));
        if said("property").or(said("action")).is_none() {
            return;
        }
        let name = said("resource_name").or(said("provides")).and_then(|c| self.rb_word(*self.args(c).first()?));
        let name = name.map_or(stem, str::to_owned);
        let path = format!("Chef.Resource.{}", camel(&name));
        let resource = self.rb_class(0, &path, Op::Struct, TOP);
        let action = self.rb_class(0, &format!("{path}.ActionClass"), Op::Struct, TOP);
        self.unit.classes[resource as usize].bases.push(top("Chef.Resource"));
        self.unit.classes[action as usize].bases.push(top("Chef.Provider"));
        self.ruby.bodies.insert(0, resource);
        self.ruby.chef = Some((resource, action));
        for name in ["new_resource", "current_resource"] {
            self.built(0, name, action, Made::Is(object(Ex::Class(resource))));
        }
    }

    /// A method no `def` wrote.
    fn built(&mut self, node: NodeId, name: &str, class: u32, made: Made) {
        let f = self.push_function(node, name, Owner::Class(class), Receiver::Object);
        self.unit.functions[f as usize].flags = 0;
        self.ruby.made.insert(f, made);
    }

    /// A field of this type, and what reads and writes it.
    fn setting(&mut self, node: NodeId, name: &str, class: u32, ty: Ex) {
        self.built(node, name, class, Made::Field(format!("@{name}").into()));
        self.built(node, &format!("{name}="), class, Made::Store(format!("@{name}").into()));
        self.ruby.typed.push((class, format!("@{name}").into(), ty));
    }

    fn keys(&self, map: NodeId) -> Vec<(NodeId, String)> {
        let tree = self.tree;
        let below: Vec<NodeId> = tree.subtree(map).skip(1).filter(|n| self.parents[*n as usize] == map).collect();
        below
            .into_iter()
            .filter_map(|n| match self.rb_word(n) {
                Some(word) => Some((n, word.to_owned())),
                None if tree.child(n, Role::Value).is_some() && !tree.name(n).is_empty() => Some((n, tree.name(n).trim_matches([':', '"', '\'']).to_owned())),
                None => {
                    let key = tree.child(n, Role::Key)?;
                    Some((n, self.rb_word(key).unwrap_or(tree.name(key)).to_owned()))
                }
            })
            .collect()
    }

    /// Class whose objects hold `@x` written at `id`, and whether it is the class itself.
    fn holder(&self, id: NodeId) -> Option<(u32, bool)> {
        let mut up = self.parents[id as usize];
        let mut block = false;
        while up != NONE {
            if let Some(c) = self.ruby.bodies.get(&up) {
                return Some((*c, !block));
            }
            match self.tree.node(up).kind {
                // A block in a class body nearly always runs on an object: `before { @a = 1 }`.
                Kind::Class => return self.class_of.get(&up).map(|c| (*c, !block)),
                Kind::Function => match self.fn_of.get(&up).map(|f| &self.unit.functions[*f as usize]) {
                    Some(f) if f.owner != Owner::None => {
                        return match f.owner {
                            Owner::Class(c) => Some((c, f.receiver == Receiver::Class)),
                            _ => None,
                        }
                    }
                    _ => block = true,
                },
                _ => {}
            }
            up = self.parents[up as usize];
        }
        None
    }

    fn ivar(&self, id: NodeId) -> bool {
        self.tree.node(id).kind == Kind::Member
            && self.slice(id).strip_prefix('@').is_some_and(|s| s.trim_start_matches('@') == self.tree.name(id).trim_start_matches('@'))
    }

    /// Name of the field `@x` at `id`: the class keeps its own apart.
    fn ivar_name(&self, id: NodeId, class: bool) -> Name {
        let name = self.tree.name(id);
        if name.starts_with("@@") {
            name.into()
        } else if class {
            format!("self.@{name}").into()
        } else {
            format!("@{name}").into()
        }
    }

    pub(super) fn ruby_field(&mut self, target: NodeId, bind: &Bind) {
        if !self.ivar(target) {
            return;
        }
        if let Some((class, own)) = self.holder(target) {
            let value = match (&bind.src, bind.path.is_empty()) {
                (Src::Value(v), true) => *v,
                _ => NONE,
            };
            let name = self.ivar_name(target, own);
            self.field(class, name, None, value);
        }
    }

    // Declarations.

    fn path_in(&self, class: u32, name: &str) -> Name {
        match self.unit.classes.get(class as usize) {
            Some(c) if name.is_empty() => c.path.clone(),
            Some(c) if !c.path.is_empty() => format!("{}.{name}", c.path).into(),
            _ => name.into(),
        }
    }

    fn rb_class(&mut self, node: NodeId, name: &str, op: Op, outer: u32) -> u32 {
        let path = self.path_in(outer, name);
        let outer = (outer != TOP).then_some(outer);
        self.unit.classes.push(ClassDecl::new(name.into(), path, node, (self.tree.node(node).start, self.tree.node(node).end), op, outer));
        self.unit.classes.len() as u32 - 1
    }

    fn ruby_class(&mut self, id: NodeId) {
        let node = self.tree.node(id);
        let outer = self.cref(id);
        let name = self.name_of(id);
        if node.op == Op::Impl {
            // `class << self` where the adapter could not splice it, `class << A`.
            let class = if constant(&name) {
                self.rb_class(id, &name, Op::Impl, outer)
            } else {
                match self.definee(id) {
                    Some(c) if &*name == "self" => c,
                    _ => self.rb_class(id, "", Op::Struct, outer),
                }
            };
            self.class_of.insert(id, class);
            return;
        }
        let class = self.rb_class(id, &name, node.op, outer);
        self.class_of.insert(id, class);
    }

    /// Text of a literal symbol or string.
    fn rb_word(&self, id: NodeId) -> Option<&str> {
        let node = self.tree.node(id);
        if node.kind != Kind::Literal || !matches!(node.op, Op::Symbol | Op::Str) {
            return None;
        }
        let text = self.tree.text(node.sym);
        let text = text.strip_prefix(':').unwrap_or(text);
        Some(text.trim_matches(['"', '\'']))
    }

    fn args(&self, id: NodeId) -> Vec<NodeId> {
        self.tree.with_role(id, Role::Arg).collect()
    }

    fn block_of(&self, call: NodeId) -> Option<NodeId> {
        self.args(call).last().copied().filter(|a| self.is_block(*a))
    }

    /// `{ … }` or `do … end`, not `-> { … }`.
    fn is_block(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        node.kind == Kind::Function && node.is(flag::LAMBDA) && !self.slice(id).starts_with("->")
    }

    fn option(&self, call: NodeId, name: &str) -> Option<NodeId> {
        let args = self.args(call);
        let arg = args.iter().find(|a| self.tree.node(**a).kind == Kind::NamedArg && self.tree.name(**a) == name)?;
        self.tree.child(*arg, Role::Value)
    }

    fn push_function(&mut self, node: NodeId, name: &str, owner: Owner, receiver: Receiver) -> u32 {
        let n = *self.tree.node(node);
        let class = match owner {
            Owner::Class(c) => c,
            _ => TOP,
        };
        let outer = self.inside[node as usize];
        self.unit.functions.push(FnDecl {
            flags: n.flags & !flag::ACCESSOR,
            receiver,
            outer: (outer != NONE).then_some(outer),
            ..FnDecl::new(name.into(), self.path_in(class, name), node, (n.start, n.end), owner)
        });
        self.unit.functions.len() as u32 - 1
    }

    /// A method written by a macro: `node` is what names it.
    fn make(&mut self, at: NodeId, node: NodeId, name: &str, made: Made, class: bool) {
        let Some(owner) = self.definee(at) else { return };
        let receiver = if class { Receiver::Class } else { Receiver::Object };
        let f = self.push_function(node, name, Owner::Class(owner), receiver);
        self.unit.functions[f as usize].flags = if matches!(made, Made::Alias(_)) { ALIAS } else { 0 };
        self.ruby.made.insert(f, made);
    }

    fn ruby_function(&mut self, id: NodeId) {
        let node = *self.tree.node(id);
        let written = self.name_of(id);
        if node.is(flag::LAMBDA) {
            let (name, owner, receiver) = self.named_block(id);
            let f = self.push_function(id, &name, owner, receiver);
            self.fn_of.insert(id, f);
            return;
        }
        let definee = {
            // A `def` inside a method belongs to the class as well.
            let mut at = id;
            loop {
                match self.definee(at) {
                    Some(c) => break Some(c),
                    None => {
                        let f = self.inside[at as usize];
                        if f == NONE {
                            break None;
                        }
                        at = self.unit.functions[f as usize].node;
                    }
                }
            }
        };
        let own = self.slice(id).split('(').next().unwrap_or("").contains("self.");
        let (owner, name) = match (written.rsplit_once('.'), definee) {
            (Some((class, name)), _) if !own && constant(class) => {
                (Owner::Named(self.constant_path(id, class)), name.into())
            }
            (Some((_, name)), _) => (Owner::None, name.into()),
            (None, Some(c)) => (Owner::Class(c), written.clone()),
            (None, None) => (Owner::Named(top("Object")), written.clone()),
        };
        let module = definee.is_some_and(|c| self.unit.classes[c as usize].op == Op::Namespace);
        let receiver = if !node.is(flag::STATIC) {
            Receiver::Object
        } else if module && !own && matches!(owner, Owner::Class(_)) {
            // `module_function`: on the module and on whoever includes it.
            Receiver::None
        } else {
            Receiver::Class
        };
        let name = if node.is(flag::ACCESSOR) && !name.ends_with('=') {
            format!("{name}=").into()
        } else {
            name
        };
        let f = self.push_function(id, &name, owner, receiver);
        self.fn_of.insert(id, f);
    }

    fn constant_path(&self, at: NodeId, path: &str) -> Ex {
        let mut parts = path.split('.');
        let mut ex = Ex::Within(self.cref(at), parts.next().unwrap_or("").into(), true);
        for part in parts {
            ex = Ex::Member(ex.into(), part.into());
        }
        ex
    }

    /// Bare name of the method a call without receiver calls.
    fn bare(&self, call: NodeId) -> Option<&str> {
        let callee = self.tree.child(call, Role::Callee)?;
        let node = self.tree.node(callee);
        (node.kind == Kind::Name).then(|| self.tree.text(node.sym))
    }

    /// A block that is the body of a method: `define_method(:a) { … }`, `let(:a) { … }`.
    fn named_block(&mut self, id: NodeId) -> (Name, Owner, Receiver) {
        let none = ("".into(), Owner::None, Receiver::Object);
        let up = self.parents[id as usize];
        if up == NONE || self.tree.node(up).kind != Kind::Call {
            return none;
        }
        let (Some(word), Some(class)) = (self.bare(up).map(str::to_owned), self.definee(up)) else {
            return none;
        };
        let first = self.args(up).first().and_then(|a| self.rb_word(*a)).map(str::to_owned);
        let (name, receiver) = match (word.as_str(), first) {
            ("define_method" | "let" | "let!" | "subject" | "subject!" | "given" | "given!" | "memoize", Some(name)) => {
                (name, Receiver::Object)
            }
            ("subject" | "subject!", None) => ("subject".to_owned(), Receiver::Object),
            ("define_singleton_method" | "scope", Some(name)) => (name, Receiver::Class),
            ("action", Some(name)) if self.ruby.chef.is_some() => {
                let (_, action) = self.ruby.chef.expect("a resource");
                return (format!("action_{name}").into(), Owner::Class(action), Receiver::Object);
            }
            ("load_current_value", _) if self.ruby.chef.is_some() => (word.clone(), Receiver::Object),
            _ => return none,
        };
        if word.starts_with("subject") && name != "subject" {
            self.make(up, up, "subject", Made::Alias(name.as_str().into()), false);
        }
        (name.as_str().into(), Owner::Class(class), receiver)
    }

    /// Calls that declare: classes, accessors, associations, groups of tests.
    fn ruby_macro(&mut self, id: NodeId) {
        let tree = self.tree;
        let Some(callee) = tree.child(id, Role::Callee) else { return };
        let (node, name) = (*tree.node(callee), tree.name(callee).to_owned());
        let args = self.args(id);
        let block = self.block_of(id);
        let on = tree.child(callee, Role::Object).filter(|_| node.kind == Kind::Member);
        let base = on.map(|o| tree.name(o).to_owned());
        match (base.as_deref(), name.as_str()) {
            (Some("Matchers"), "define" | "define_negated_matcher" | "alias_matcher") => {
                let words: Vec<_> = args.iter().filter_map(|a| self.rb_word(*a).map(str::to_owned)).collect();
                let Some(new) = words.first() else { return };
                let made = match (name.as_str(), words.get(1)) {
                    ("define", _) => Made::Is(object(top("RSpec.Matchers.DSL.Matcher"))),
                    (_, Some(old)) => Made::Alias(old.as_str().into()),
                    _ => return,
                };
                let class = self.rb_class(id, "RSpec.Matchers", Op::Impl, TOP);
                let f = self.push_function(args[0], new, Owner::Class(class), Receiver::Object);
                self.unit.functions[f as usize].flags = if matches!(made, Made::Alias(_)) { ALIAS } else { 0 };
                self.ruby.made.insert(f, made);
                return;
            }
            (Some("Struct" | "Class" | "Module"), "new") | (Some("Data"), "define") => {
                return self.class_made(id, base.as_deref().unwrap_or(""), &args, block);
            }
            (Some(_), "class_eval" | "class_exec" | "module_eval" | "reopen") if block.is_some() => {
                let on = on.expect("a receiver");
                if constant(tree.name(on)) {
                    let path = self.slice(on).trim_start_matches("::").replace("::", ".");
                    let class = self.rb_class(id, &path, Op::Impl, self.cref(id));
                    self.ruby.bodies.insert(block.expect("a block"), class);
                } else if let Some(class) = self.hooked(on) {
                    self.ruby.hooks.insert(block.expect("a block"), class);
                }
                return;
            }
            // `RSpec.configure { |config| config.include Helpers }`
            (Some(holder), "include" | "extend" | "prepend")
                if holder.starts_with('c') && !args.is_empty() && self.configures(id, holder) =>
            {
                let class = self.rb_class(id, "RSpec.Core.ExampleGroup", Op::Impl, TOP);
                let how = if name == "extend" { Mix::Extend } else { Mix::Include };
                let shared = args.into_iter().filter(|a| constant(tree.name(*a)));
                for (rank, arg) in shared.enumerate() {
                    self.unit.classes[class as usize].mixed.push((how, Ex::Unknown));
                    self.ruby.mixins.push((class, rank, arg));
                }
                return;
            }
            (None, _) if block.is_some_and(|b| self.holds_examples(b)) && self.unit.path.contains("spec") => {
                let block = block.expect("a block");
                self.group(id, &name, &args, block);
                self.ruby.given.push((self.ruby.bodies[&block], block));
                return;
            }
            (None | Some("RSpec"), "describe" | "context" | "feature" | "xdescribe" | "fdescribe" | "xcontext" | "fcontext"
                | "shared_examples" | "shared_examples_for" | "shared_context" | "example_group" | "should_context")
                if block.is_some() =>
            {
                return self.group(id, &name, &args, block.expect("a block"));
            }
            (Some(_), _) if name != "each" && !on.is_some_and(|o| tree.node(o).kind == Kind::This) => return,
            _ => {}
        }
        if self.unit.path.ends_with("routes.rb") || self.unit.path.contains("config/routes/") {
            self.route(id, &name, &args);
        }
        if name == "each" {
            if let (Some(on), Some(block)) = (on, block) {
                self.each_defined(id, on, block);
            }
            return;
        }
        if name == "create_table" && (self.unit.path.ends_with("schema.rb") || self.source.contains("ActiveRecord::Schema")) {
            return self.table(id, &args, block);
        }
        if name == "factory" {
            self.factory(id, &args);
        }
        let Some(class) = self.definee(id) else { return };
        let on_class = tree.node(id).is(flag::STATIC);
        let words: Vec<(NodeId, String)> =
            args.iter().filter_map(|a| Some((*a, self.rb_word(*a)?.to_owned()))).collect();
        match name.as_str() {
            // `klass.class_eval { include M unless … }`: `M` waits behind what `klass` has.
            "include" | "prepend" | "extend" if self.asks_first(id) => {}
            // `expect(x).to include("a")` is a matcher.
            "include" if self.parents[id as usize] != NONE && tree.node(self.parents[id as usize]).kind == Kind::Call => {}
            "include" | "prepend" | "extend" => {
                let how = match name.as_str() {
                    _ if on_class => Mix::Extend,
                    "include" => Mix::Include,
                    "prepend" => Mix::Prepend,
                    _ => Mix::Extend,
                };
                for arg in args {
                    // The value waits: nothing is bound yet.
                    let mixed = &mut self.unit.classes[class as usize].mixed;
                    self.ruby.mixins.push((class, mixed.len(), arg));
                    mixed.push((how, Ex::Unknown));
                }
            }
            "include_context" | "include_examples" | "it_behaves_like" | "it_should_behave_like" => {
                if let (Some((_, word)), true) = (words.first(), block.is_none() || name.starts_with("include")) {
                    let shared = top(&format!("Shared {word}"));
                    self.unit.classes[class as usize].mixed.push((Mix::Include, shared));
                }
            }
            "class_methods" if block.is_some() => {
                let made = self.rb_class(id, "ClassMethods", Op::Namespace, class);
                self.ruby.bodies.insert(block.expect("a block"), made);
            }
            "attr_reader" | "attr_writer" | "attr_accessor" | "attr" | "attr_internal" | "attr_accessor_with_default" => {
                for (at, word) in words {
                    let field: Name = format!("{}@{word}", if on_class { "self." } else { "" }).into();
                    if name != "attr_writer" {
                        self.make(id, at, &word, Made::Field(field.clone()), on_class);
                    }
                    if name.contains("writer") || name.contains("accessor") {
                        self.make(id, at, &format!("{word}="), Made::Store(field), on_class);
                    }
                }
            }
            "mattr_accessor" | "mattr_reader" | "mattr_writer" | "cattr_accessor" | "cattr_reader" | "cattr_writer"
            | "class_attribute" | "thread_mattr_accessor" | "thread_cattr_accessor" => {
                let default = self.option(id, "default").map_or(NONE, |d| d);
                for (at, word) in words {
                    let field: Name = format!("@@{word}").into();
                    if default != NONE {
                        self.field(class, field.clone(), None, default);
                    }
                    for on_class in [true, false] {
                        if !name.ends_with("writer") {
                            self.make(id, at, &word, Made::Field(field.clone()), on_class);
                        }
                        if !name.ends_with("reader") {
                            self.make(id, at, &format!("{word}="), Made::Store(field.clone()), on_class);
                        }
                    }
                }
            }
            "alias_method" | "alias_matcher" | "define_negated_matcher" => {
                if let [(at, new), (_, old)] = words.as_slice() {
                    self.make(id, *at, new, Made::Alias(old.as_str().into()), on_class);
                }
            }
            "delegate" => {
                let Some(to) = self.option(id, "to").and_then(|t| self.rb_word(t).map(str::to_owned)) else {
                    return;
                };
                let prefix = self.option(id, "prefix").map(|p| match self.rb_word(p) {
                    Some(word) => word.to_owned(),
                    None => to.clone(),
                });
                let on = self.receiver_named(id, &to);
                for (at, word) in words {
                    let new = prefix.as_ref().map_or(word.clone(), |p| format!("{p}_{word}"));
                    self.make(id, at, &new, Made::On(on.clone(), word.as_str().into()), on_class);
                }
            }
            "def_delegators" | "def_instance_delegators" | "def_delegator" | "def_instance_delegator" => {
                let Some(((_, to), methods)) = words.split_first() else { return };
                let on = self.receiver_named(id, to);
                if name.ends_with('s') {
                    for (at, word) in methods {
                        self.make(id, *at, word, Made::On(on.clone(), word.as_str().into()), on_class);
                    }
                } else if let Some((at, word)) = methods.first() {
                    let new = methods.get(1).map_or(word, |m| &m.1);
                    self.make(id, *at, new, Made::On(on, word.as_str().into()), on_class);
                }
            }
            "has_many" | "has_and_belongs_to_many" | "belongs_to" | "has_one" => {
                let Some((at, word)) = words.first() else { return };
                let many = name.contains("many");
                let said = self.option(id, "class_name");
                let class_name = said.and_then(|c| self.rb_word(c));
                let written = class_name.map(|c| c.trim_start_matches("::").replace("::", "."));
                // Through another table the class may be anything.
                let sure = written.is_some()
                    || said.is_none() && self.option(id, "source").is_none() && self.option(id, "polymorphic").is_none();
                let written = written.unwrap_or_else(|| camel(&if many { singular(word) } else { word.clone() }));
                let of = if sure { object(self.constant_path(id, &written)) } else { Ex::Unknown };
                let ret = if many {
                    Ex::Inst(top("ActiveRecord.Relation").into(), vec![of].into())
                } else {
                    of
                };
                self.make(id, *at, word, Made::Is(ret.clone()), false);
                self.make(id, *at, &format!("{word}="), Made::Is(ret.clone()), false);
                if !many {
                    for start in ["build_", "create_", "reload_"] {
                        self.make(id, *at, &format!("{start}{word}"), Made::Is(ret.clone()), false);
                    }
                    self.make(id, *at, &format!("create_{word}!"), Made::Is(ret), false);
                }
            }
            "action_class" if block.is_some() && self.ruby.chef.is_some() => {
                self.ruby.bodies.insert(block.expect("a block"), self.ruby.chef.expect("a resource").1);
            }
            "property" if self.resource(class) => {
                let Some((at, word)) = words.first() else { return };
                let ty = args.get(1).copied().filter(|t| constant(tree.name(*t)));
                let ty = ty.map_or(Ex::Unknown, |t| object(self.constant_path(id, &self.slice(t).replace("::", "."))));
                self.setting(*at, word, class, ty);
            }
            "provides" | "resource_name" if self.resource(class) => {
                let of = object(Ex::Class(class));
                let home = self.rb_class(id, "Chef.DSL.Resources", Op::Impl, TOP);
                for (at, word) in words {
                    self.built(at, &word, home, Made::Builds(of.clone()));
                }
            }
            // `use '_partial/_common'`: the properties of `resources/_partial/_common.rb`.
            "use" if self.resource(class) => {
                let Some((_, part)) = words.first() else { return };
                let part = format!("Chef.Resource.{}", camel(part.rsplit('/').next().unwrap_or("")));
                self.unit.classes[class as usize].mixed.push((Mix::Include, top(&part)));
            }
            // Fluentd and Logstash: `config_param :path, :string`, `config :path, :validate => :path`.
            "config_param" | "config" => {
                let Some((at, word)) = words.first().cloned() else { return };
                let kind = match words.get(1) {
                    Some((_, kind)) if name == "config_param" => Some(kind.clone()),
                    _ => self.option(id, "validate").and_then(|v| self.rb_word(v)).map(str::to_owned),
                };
                let Some(kind) = kind else { return };
                self.setting(at, &word, class, plain(&kind));
            }
            "attribute" if words.len() > 1 => {
                let (at, word) = words[0].clone();
                self.setting(at, &word, class, plain(&words[1].1));
            }
            "store_accessor" => {
                for (at, word) in words.into_iter().skip(1) {
                    self.setting(at, &word, class, Ex::Unknown);
                }
            }
            "has_one_attached" | "has_many_attached" => {
                let kind = if name.contains("many") { "Many" } else { "One" };
                for (at, word) in words {
                    self.built(at, &word, class, Made::Is(object(top(&format!("ActiveStorage.Attached.{kind}")))));
                }
            }
            "enum" => {
                let renamed = ["prefix", "suffix", "_prefix", "_suffix"].iter().any(|o| self.option(id, o).is_some());
                let values = match args.as_slice() {
                    [_, values, ..] if !words.is_empty() && tree.node(*values).kind != Kind::NamedArg => Some(*values),
                    [first, ..] if tree.node(*first).kind == Kind::NamedArg => tree.child(*first, Role::Value),
                    _ => None,
                };
                let relation = Ex::Inst(top("ActiveRecord.Relation").into(), vec![object(Ex::Class(class))].into());
                for (at, word) in values.filter(|_| !renamed).map(|v| self.keys(v)).unwrap_or_default() {
                    self.built(at, &format!("{word}?"), class, Made::Is(Ex::Lit(Op::Bool)));
                    self.built(at, &format!("{word}!"), class, Made::Is(Ex::Lit(Op::Bool)));
                    for scope in [word.clone(), format!("not_{word}")] {
                        self.make(id, at, &scope, Made::Is(relation.clone()), true);
                    }
                }
            }
            _ => {}
        }
    }

    /// Is `holder` what `RSpec.configure` gives its block?
    fn configures(&self, at: NodeId, holder: &str) -> bool {
        let mut up = self.parents[at as usize];
        while up != NONE {
            if self.is_block(up) && self.tree.child(up, Role::Param).is_some_and(|p| self.tree.name(p) == holder) {
                let call = self.parents[up as usize];
                return call != NONE && self.slice(call).starts_with("RSpec.configure");
            }
            up = self.parents[up as usize];
        }
        false
    }

    /// A block of the project's own words around examples is one more group.
    fn holds_examples(&self, block: NodeId) -> bool {
        let tree = self.tree;
        let call = self.parents[block as usize];
        let known = matches!(self.bare(call), Some("describe" | "context" | "it" | "before" | "after" | "let" | "subject"));
        !known
            && tree.subtree(block).skip(1).any(|n| {
                tree.node(n).kind == Kind::Call
                    && matches!(self.bare(n), Some("it" | "specify" | "let" | "describe" | "context" | "it_behaves_like"))
                    && self.block_around(n) == block
            })
    }

    fn block_around(&self, id: NodeId) -> NodeId {
        let mut up = self.parents[id as usize];
        while up != NONE && self.tree.node(up).kind != Kind::Function {
            up = self.parents[up as usize];
        }
        up
    }

    /// Is this class a Chef resource?
    fn resource(&self, class: u32) -> bool {
        self.ruby.chef.is_some_and(|c| c.0 == class)
            || matches!(self.unit.classes[class as usize].path.strip_prefix("Chef.Resource"), Some(p) if p.is_empty() || p.starts_with('.'))
    }

    /// `resources :users` of `config/routes.rb` writes `users_path`, `edit_user_url`…
    fn route(&mut self, id: NodeId, verb: &str, args: &[NodeId]) {
        let named = |r: &Self, call: NodeId| r.option(call, "as").and_then(|a| r.rb_word(a)).map(str::to_owned);
        let first = |r: &Self, call: NodeId| r.args(call).first().and_then(|a| r.rb_word(*a)).map(str::to_owned);
        let mut around: Vec<String> = Vec::new();
        // The resource right around, in the plural, and which of the two forms is meant.
        let (mut plural, mut on) = (None, self.option(id, "on").and_then(|o| self.rb_word(o)).map(str::to_owned));
        let mut up = self.parents[id as usize];
        let mut inner = String::new();
        while up != NONE {
            if self.tree.node(up).kind == Kind::Call {
                let word = self.bare(up).unwrap_or("").to_owned();
                let part = match word.as_str() {
                    "namespace" => named(self, up).or_else(|| first(self, up)).map(|n| n.replace('/', "_")),
                    "scope" => named(self, up),
                    "resource" => named(self, up).or_else(|| first(self, up)),
                    "resources" => {
                        let many = named(self, up).or_else(|| first(self, up));
                        if plural.is_none() && around.is_empty() {
                            plural.clone_from(&many);
                        }
                        many.map(|m| singular(&m))
                    }
                    "member" | "collection" => {
                        on = on.or(Some(word.clone()));
                        None
                    }
                    _ => None,
                };
                if inner.is_empty() {
                    inner.clone_from(&word);
                }
                around.extend(part.filter(|p| !p.is_empty()));
            }
            up = self.parents[up as usize];
        }
        around.reverse();
        let join = |parts: &[&str]| parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join("_");
        let prefix = around.join("_");
        let mut out: Vec<(NodeId, String)> = Vec::new();
        let written = named(self, id);
        let words: Vec<(NodeId, String)> =
            args.iter().filter_map(|a| Some((*a, self.rb_word(*a)?.to_owned()))).collect();
        match verb {
            "resources" => {
                for (at, word) in words {
                    let many = written.clone().unwrap_or(word);
                    let one = singular(&many);
                    let index = if one == many { format!("{many}_index") } else { many.clone() };
                    out.extend([
                        (at, join(&[&prefix, &index])),
                        (at, join(&[&prefix, &one])),
                        (at, join(&["new", &prefix, &one])),
                        (at, join(&["edit", &prefix, &one])),
                    ]);
                }
            }
            "resource" => {
                for (at, word) in words {
                    let one = written.clone().unwrap_or(word);
                    for start in ["", "new", "edit"] {
                        out.push((at, join(&[start, &prefix, &one])));
                    }
                }
            }
            "root" => out.push((id, join(&[&prefix, "root"]))),
            "direct" => out.extend(words.into_iter().take(1)),
            "get" | "post" | "put" | "patch" | "delete" | "match" | "mount" => {
                let mut words = words;
                if words.is_empty() {
                    // `get "a" => "b#c"`
                    words.extend(args.iter().filter(|a| self.tree.node(**a).kind == Kind::NamedArg).take(1).map(|a| {
                        (*a, self.tree.name(*a).trim_matches(['"', '\'']).to_owned())
                    }));
                }
                for (at, word) in words {
                    let name = written.clone().unwrap_or_else(|| word.trim_matches('/').replace(['/', '-'], "_"));
                    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                        continue;
                    }
                    out.push((at, match on.as_deref() {
                        Some("member") => join(&[&name, &prefix]),
                        // There is only one: what it does is said of it.
                        None if inner == "resource" => join(&[&name, &prefix]),
                        Some("collection") => {
                            let above = &around[..around.len().saturating_sub(1)];
                            join(&[&name, &above.join("_"), plural.as_deref().unwrap_or("")])
                        }
                        _ => join(&[&prefix, &name]),
                    }));
                }
            }
            _ => return,
        }
        if out.is_empty() {
            return;
        }
        let helpers = self.rb_class(id, "ActionDispatch.Routing.Helpers", Op::Namespace, TOP);
        for (at, name) in out {
            for end in ["path", "url"] {
                self.built(at, &format!("{name}_{end}"), helpers, Made::Is(object(top("String"))));
            }
        }
    }

    /// `%i[get post].each { |verb| define_method(verb) { … } }`
    fn each_defined(&mut self, id: NodeId, on: NodeId, block: NodeId) {
        let tree = self.tree;
        let Some(param) = tree.child(block, Role::Param).map(|p| tree.name(p).to_owned()) else { return };
        let Some(class) = self.definee(id) else { return };
        let mut patterns: Vec<(NodeId, String, bool)> = Vec::new();
        for call in tree.subtree(block).skip(1).filter(|n| tree.node(*n).kind == Kind::Call) {
            let Some(callee) = tree.child(call, Role::Callee) else { continue };
            let Some(first) = self.args(call).first().copied() else { continue };
            let text = self.slice(first);
            match tree.name(callee) {
                word @ ("define_method" | "define_singleton_method") => {
                    let text = text.trim_start_matches(':').trim_matches('"').to_owned();
                    let text = if text == param { format!("#{{{param}}}") } else { text };
                    patterns.push((first, text, word == "define_singleton_method"));
                }
                "class_eval" | "module_eval" | "instance_eval" | "eval" => {
                    for part in text.split("def ").skip(1) {
                        let end = part.find(['(', ' ', '\n', ';', '\\']).unwrap_or(part.len());
                        let name = &part[..end];
                        let (name, own) = name.strip_prefix("self.").map_or((name, false), |n| (n, true));
                        patterns.push((first, name.to_owned(), own));
                    }
                }
                _ => {}
            }
        }
        let hole = format!("#{{{param}}}");
        patterns.retain(|p| p.1.contains(&hole) && p.1.matches("#{").count() == p.1.matches(&hole).count());
        if patterns.is_empty() {
            return;
        }
        for (at, word) in self.words_of(on, 0) {
            for (_, pattern, own) in &patterns {
                let f = self.push_function(
                    at,
                    &pattern.replace(&hole, &word),
                    Owner::Class(class),
                    if *own { Receiver::Class } else { Receiver::Object },
                );
                self.unit.functions[f as usize].flags = 0;
                self.ruby.made.insert(f, Made::Is(Ex::Unknown));
            }
        }
    }

    /// The words of a literal list, or of the constant that holds it.
    fn words_of(&self, list: NodeId, depth: u32) -> Vec<(NodeId, String)> {
        let tree = self.tree;
        let node = tree.node(list);
        if depth > 4 {
            return Vec::new();
        }
        match node.kind {
            Kind::Name if constant(tree.name(list)) => {
                let word = tree.name(list);
                let written = (1..tree.nodes.len() as NodeId).find(|n| {
                    tree.node(*n).kind == Kind::Assign
                        && tree.child(*n, Role::Target).is_some_and(|t| tree.node(t).kind == Kind::Name && tree.name(t) == word)
                });
                written
                    .and_then(|a| tree.child(a, Role::Value))
                    .map(|v| self.words_of(v, depth + 1))
                    .unwrap_or_default()
            }
            // `[…].freeze`
            Kind::Call | Kind::Member => {
                let of = if node.kind == Kind::Call { tree.child(list, Role::Callee) } else { Some(list) };
                of.and_then(|c| tree.child(c, Role::Object)).map(|o| self.words_of(o, depth + 1)).unwrap_or_default()
            }
            _ => {
                let mut out = self.keys(list);
                if out.is_empty() {
                    for part in tree.subtree(list).skip(1).filter(|n| self.parents[*n as usize] == list) {
                        out.extend(self.words_of(part, depth + 1));
                    }
                }
                out
            }
        }
    }

    /// `factory :admin, class: "User"`: what `create(:admin)` gives.
    fn factory(&mut self, id: NodeId, args: &[NodeId]) {
        let tree = self.tree;
        let Some(name) = args.first().and_then(|a| self.rb_word(*a)).map(str::to_owned) else { return };
        let written = |r: &Self, call: NodeId| {
            let class = r.option(call, "class")?;
            Some(match r.rb_word(class) {
                Some(word) => word.to_owned(),
                None => r.slice(class).to_owned(),
            })
        };
        let mut class = written(self, id);
        let mut up = self.parents[id as usize];
        // A factory in a factory builds the same class.
        while class.is_none() && up != NONE {
            if tree.node(up).kind == Kind::Call && self.bare(up) == Some("factory") {
                let first = self.args(up).first().and_then(|a| self.rb_word(*a)).map(camel);
                class = written(self, up).or(first);
            }
            up = self.parents[up as usize];
        }
        let class = class.unwrap_or_else(|| camel(&name)).trim_start_matches("::").replace("::", ".");
        if constant(&class) {
            self.unit.exports.push((format!("factory {name}").into(), top(&class)));
        }
    }

    /// `create_table "users"` of `db/schema.rb` declares the attributes of `User`.
    fn table(&mut self, id: NodeId, args: &[NodeId], block: Option<NodeId>) {
        let tree = self.tree;
        let (Some(name), Some(block)) = (args.first().and_then(|a| self.rb_word(*a)), block) else { return };
        let class = self.rb_class(id, &camel(&singular(name)), Op::Impl, TOP);
        let mut columns = vec![(args[0], "id".to_owned(), "Integer")];
        for call in tree.subtree(block).filter(|n| tree.node(*n).kind == Kind::Call) {
            let kind = tree.child(call, Role::Callee).map_or("", |c| tree.name(c));
            let holds = match kind {
                "string" | "text" | "citext" | "uuid" | "inet" => "String",
                "integer" | "bigint" | "smallint" => "Integer",
                "boolean" => "TrueClass",
                "datetime" | "timestamp" | "timestamptz" => "ActiveSupport.TimeWithZone",
                "date" => "Date",
                "float" => "Float",
                "decimal" => "BigDecimal",
                "binary" | "json" | "jsonb" | "hstore" | "virtual" | "enum" | "time" | "daterange" | "tsvector" => "",
                _ => continue,
            };
            for arg in self.args(call) {
                if let Some(word) = self.rb_word(arg) {
                    columns.push((arg, word.to_owned(), holds));
                }
            }
        }
        for (at, word, holds) in columns {
            let held = if holds.is_empty() { Ex::Unknown } else { object(top(holds)) };
            let truth = Ex::Lit(Op::Bool);
            for (name, ret) in [
                (word.clone(), &held),
                (format!("{word}="), &held),
                (format!("{word}_was"), &held),
                (format!("{word}?"), &truth),
                (format!("{word}_changed?"), &truth),
                (format!("saved_change_to_{word}?"), &truth),
            ] {
                let f = self.push_function(at, &name, Owner::Class(class), Receiver::Object);
                self.unit.functions[f as usize].flags = 0;
                self.ruby.made.insert(f, Made::Is(ret.clone()));
            }
        }
    }

    /// `:name`, `:@name`, `:class` as a delegation writes them.
    fn receiver_named(&self, at: NodeId, name: &str) -> Ex {
        let this = Ex::Var("Receiver".into());
        let name = name.trim_start_matches("self.");
        if name.starts_with('@') {
            Ex::Member(this.into(), name.into())
        } else if constant(name) {
            self.constant_path(at, &name.replace("::", "."))
        } else {
            call(this, name, Vec::new())
        }
    }

    fn class_made(&mut self, id: NodeId, what: &str, args: &[NodeId], block: Option<NodeId>) {
        let tree = self.tree;
        let up = self.parents[id as usize];
        let target = (tree.node(up).kind == Kind::Assign && tree.node(id).role == Role::Value)
            .then(|| tree.child(up, Role::Target))
            .flatten()
            .filter(|t| tree.node(*t).kind == Kind::Name && constant(tree.name(*t)));
        let name = target.map_or("", |t| tree.name(t)).to_owned();
        let op = if what == "Module" { Op::Namespace } else { Op::Struct };
        let class = self.rb_class(id, &name, op, self.cref(id));
        self.ruby.classes.insert(id, class);
        if let Some(block) = block {
            self.ruby.bodies.insert(block, class);
        }
        if matches!(what, "Struct" | "Data") {
            let mut members = Vec::new();
            for arg in args {
                let Some(word) = self.rb_word(*arg).map(str::to_owned) else { continue };
                if constant(&word) {
                    continue;
                }
                members.push(Name::from(word.as_str()));
                for (name, made) in [
                    (word.clone(), Made::Field(format!("@{word}").into())),
                    (format!("{word}="), Made::Store(format!("@{word}").into())),
                ] {
                    let f = self.push_function(*arg, &name, Owner::Class(class), Receiver::Object);
                    self.unit.functions[f as usize].flags = 0;
                    self.ruby.made.insert(f, made);
                }
            }
            let f = self.push_function(id, "initialize", Owner::Class(class), Receiver::Object);
            self.unit.functions[f as usize].flags = 0;
            self.ruby.made.insert(f, Made::Members(members));
        }
    }

    /// `describe X do`: a class of tests, its nested groups inherit from it.
    fn group(&mut self, id: NodeId, word: &str, args: &[NodeId], block: NodeId) {
        // `module A describe B do … end end` is only a module around it.
        let outer = self.definee(id).filter(|c| {
            let class = &self.unit.classes[*c as usize];
            class.op != Op::Namespace || class.name.starts_with("Shared ")
        });
        let shared = word.starts_with("shared").then(|| args.first().and_then(|a| self.rb_word(*a))).flatten();
        let name = shared.map(|n| format!("Shared {n}")).unwrap_or_default();
        let class = match shared {
            Some(_) => self.rb_class(id, &name, Op::Namespace, TOP),
            None => self.rb_class(id, "", Op::Struct, TOP),
        };
        self.ruby.bodies.insert(block, class);
        if let Some(outer) = outer {
            self.unit.classes[class as usize].bases.push(Ex::Class(outer));
            if word == "context" && !self.unit.path.contains("spec") {
                let shoulda = Ex::Unwrap(top("Shoulda.Context.Context").into());
                self.unit.classes[class as usize].mixed.push((Mix::Extend, shoulda));
            }
        } else {
            // `rspec-rails` goes by `type: :request`, or by the directory.
            let kind = self.option(id, "type").and_then(|t| self.rb_word(t)).map(str::to_owned).or_else(|| {
                let folder = self.unit.path.rsplit_once("spec/")?.1.split('/').next()?;
                Some(folder.strip_suffix('s').unwrap_or(folder).to_owned())
            });
            if let Some(kind) = kind {
                let kind = if kind == "api" || kind == "integration" { "request".to_owned() } else { kind };
                let group = Ex::Unwrap(top(&format!("RSpec.Rails.{}ExampleGroup", camel(&kind))).into());
                self.unit.classes[class as usize].mixed.push((Mix::Include, group));
            }
            // `controls/` is InSpec, which runs on RSpec.
            let spec = self.unit.path.contains("spec") || self.unit.path.contains("/controls/");
            let base = if spec { top("RSpec.Core.ExampleGroup") } else { Ex::Unwrap(top("Minitest.Spec").into()) };
            self.unit.classes[class as usize].bases.push(base);
        }
        if let Some(first) = args.first().filter(|a| {
            matches!(self.tree.node(**a).kind, Kind::Name | Kind::Member) && constant(self.tree.name(**a))
        }) {
            self.ruby.described.insert(class, *first);
            for on_class in [true, false] {
                let receiver = if on_class { Receiver::Class } else { Receiver::Object };
                let f = self.push_function(*first, "described_class", Owner::Class(class), receiver);
                self.ruby.made.insert(f, Made::Is(Ex::Unknown));
            }
            let f = self.push_function(*first, "subject", Owner::Class(class), Receiver::Object);
            self.ruby.made.insert(f, Made::Is(Ex::Unknown));
        }
    }

    // Names.

    fn ruby_bind(&mut self, id: NodeId) {
        let tree = self.tree;
        let node = *tree.node(id);
        match node.kind {
            Kind::Class | Kind::Import => {}
            Kind::Let if node.op == Op::Alias => {}
            Kind::Catch => {
                let types: Vec<_> = tree.with_role(id, Role::Type).collect();
                let mut classes: Vec<Ex> = types
                    .into_iter()
                    .map(|t| match tree.name(t) {
                        name if constant(name.trim_start_matches("::")) => {
                            object(self.constant_path(t, &name.trim_start_matches("::").replace("::", ".")))
                        }
                        _ => Ex::Unknown,
                    })
                    .collect();
                if classes.is_empty() {
                    classes.push(object(top("StandardError")));
                }
                let bind = Bind { stmt: id, from: id, src: Src::Is(or(classes)), path: vec![] };
                for target in tree.with_role(id, Role::Target) {
                    self.unpack(target, true, bind.clone());
                }
            }
            Kind::Case => {
                // `in { name: }` binds; the values are not followed.
                for pattern in tree.with_role(id, Role::Pattern) {
                    if matches!(tree.node(pattern).kind, Kind::Map | Kind::List | Kind::Composite | Kind::Item | Kind::Name) {
                        let bind = Bind { stmt: id, from: id, src: Src::Is(Ex::Unknown), path: vec![] };
                        self.unpack(pattern, true, bind);
                    }
                }
            }
            _ => self.bind_node(id),
        }
    }

    /// What a bare lower-case name holds, if it is a variable.
    fn rb_local(&mut self, at: NodeId, sym: Sym) -> Option<Ex> {
        if let Some(ex) = self.narrowed(at, sym) {
            return Some(ex);
        }
        let mut scope = self.scope[at as usize];
        let here = self.inside[at as usize];
        loop {
            if let Some(binds) = self.binds.get(&(scope, sym)) {
                let owner = self.fn_of.get(&scope).copied().unwrap_or(self.inside[scope as usize]);
                let reaching = if owner == here { self.reaching(binds, at) } else { binds.clone() };
                if reaching.len() > 12 {
                    return Some(Ex::Unknown);
                }
                let mut parts = Vec::new();
                for bind in &reaching {
                    let ex = self.bound(bind);
                    if !parts.contains(&ex) {
                        parts.push(ex);
                    }
                }
                return Some(or(parts));
            }
            if scope == 0 || self.gate(scope) {
                return None;
            }
            scope = self.scope[scope as usize];
        }
    }

    pub(super) fn ruby_name(&mut self, at: NodeId, sym: Sym) -> Ex {
        let name: Name = self.tree.text(sym).into();
        if constant(&name) {
            return Ex::Within(self.cref(at), name, true);
        }
        if name.starts_with('$') {
            return Ex::Within(TOP, name, true);
        }
        match self.rb_local(at, sym) {
            Some(ex) => ex,
            None if self.is_method_name(&name) => call(self.self_at(at), &name, Vec::new()),
            None => Ex::Unknown,
        }
    }

    fn is_method_name(&self, name: &str) -> bool {
        name.starts_with(|c: char| c.is_alphabetic() || c == '_') && !matches!(name, "__FILE__" | "__LINE__" | "__ENCODING__")
    }

    fn bound_name(&self, at: NodeId, sym: Sym) -> bool {
        let mut scope = self.scope[at as usize];
        loop {
            if self.binds.contains_key(&(scope, sym)) {
                return true;
            }
            if scope == 0 || self.gate(scope) {
                return false;
            }
            scope = self.scope[scope as usize];
        }
    }

    /// `a.b`, `a.b = x` and a bare `a` that no assignment made a variable are
    /// calls, although the tree has no `Call` for them.
    fn silent_call(&self, id: NodeId) -> bool {
        let tree = self.tree;
        let node = tree.node(id);
        let up = tree.node(self.parents[id as usize]);
        if node.role == Role::Callee && up.kind == Kind::Call {
            return false;
        }
        match node.kind {
            Kind::Member => !constant(tree.text(node.sym)) && tree.child(id, Role::Object).is_some() && !self.ivar(id),
            Kind::Name => {
                let name = tree.text(node.sym);
                let written = matches!(node.role, Role::Target | Role::Pattern)
                    || up.kind == Kind::Let
                    || up.kind == Kind::Delete
                    || up.kind == Kind::Unary && up.op == Op::Defined
                    || up.kind == Kind::Param;
                !written && !constant(name) && self.is_method_name(name) && !self.bound_name(id, node.sym)
            }
            _ => false,
        }
    }

    // Values.

    fn ruby_describe(&mut self) {
        let tree = self.tree;
        for id in 1..tree.nodes.len() as NodeId {
            if tree.node(id).kind == Kind::Call || self.silent_call(id) {
                self.call_of.insert(id, self.ruby.calls.len() as u32);
                self.ruby.calls.push(id);
            }
        }
        for f in 0..self.unit.functions.len() {
            let id = self.unit.functions[f].node;
            if let Some(made) = self.ruby.made.get(&(f as u32)).cloned() {
                self.ruby_made(f, made);
                continue;
            }
            let params = self.ruby_params(id);
            let ret = self.ruby_returned(id);
            let up = self.parents[id as usize];
            let passed = self.call_of.get(&up).and_then(|call| {
                let at = tree.with_role(up, Role::Arg).position(|a| a == id)?;
                Some((*call, at as u16))
            });
            let around = self.self_at(id);
            let f = &mut self.unit.functions[f];
            f.params = params;
            f.ret = ret;
            f.passed = passed;
            if f.owner == Owner::None {
                f.owner = Owner::Inside(around);
            }
        }
        for c in 0..self.unit.classes.len() {
            let id = self.unit.classes[c].node;
            let bases: Vec<_> = match tree.node(id).kind {
                Kind::Class if tree.node(id).op != Op::Impl => tree.with_role(id, Role::Base).collect(),
                _ => Vec::new(),
            };
            for base in bases {
                let ex = self.ex(base);
                self.unit.classes[c].bases.push(ex);
            }
            if self.ruby.classes.get(&id) == Some(&(c as u32)) {
                let what = tree.child(id, Role::Callee).and_then(|c| tree.child(c, Role::Object)).map_or("", |o| tree.name(o));
                let first = self.args(id).first().copied().filter(|a| tree.node(*a).kind != Kind::Function);
                let base = match (what, first) {
                    ("Class", Some(base)) => Some(self.ex(base)),
                    ("Struct" | "Data", _) => Some(top(what)),
                    _ => None,
                };
                self.unit.classes[c].bases.extend(base);
            }
        }
        for (class, block) in std::mem::take(&mut self.ruby.given) {
            if let Some(f) = self.fn_of.get(&block) {
                self.unit.classes[class as usize].bases.insert(0, Ex::This(*f));
            }
        }
        for (class, rank, node) in std::mem::take(&mut self.ruby.mixins) {
            let ex = self.ex(node);
            // `include A if defined?(A)`: if it is there.
            let up = self.parents[self.parents[node as usize] as usize];
            let maybe = up != NONE && tree.node(up).kind != Kind::Class && self.slice(up).contains("defined?(");
            let ex = if maybe && self.slice(up).len() < 200 { Ex::Unwrap(ex.into()) } else { ex };
            self.unit.classes[class as usize].mixed[rank].1 = ex;
        }
        for (class, name) in std::mem::take(&mut self.field_order) {
            let (_, values) = self.fields[&(class, name.clone())].clone();
            let mut parts = Vec::new();
            for v in values {
                let ex = if v == NONE { Ex::Unknown } else { self.ex(v) };
                if !parts.contains(&ex) {
                    parts.push(ex);
                }
            }
            self.unit.classes[class as usize].fields.push((name, or(parts)));
        }
        for (class, name, ty) in std::mem::take(&mut self.ruby.typed) {
            let fields = &mut self.unit.classes[class as usize].fields;
            match fields.iter_mut().find(|(n, _)| *n == name) {
                Some((_, ex)) if ty != Ex::Unknown => *ex = ty,
                Some(_) => {}
                None => fields.push((name, ty)),
            }
        }
        // Rails gives every helper to every view.
        if self.unit.path.contains("app/helpers/") {
            let helpers: Vec<Ex> = (0u32..).zip(&self.unit.classes).filter(|(_, c)| c.op == Op::Namespace).map(|(i, _)| Ex::Class(i)).collect();
            let view = self.rb_class(0, "ActionView.Base", Op::Impl, TOP);
            self.unit.classes[view as usize].mixed.extend(helpers.into_iter().map(|h| (Mix::Include, h)));
        }
        self.ruby_exports();
        for id in std::mem::take(&mut self.ruby.calls) {
            let node = tree.node(id);
            let (mut callee, mut args) = self.ruby_parts(id);
            if node.role == Role::Target {
                // `a.b = x` calls `b=`.
                if let Ex::Member(of, name) = &callee {
                    callee = Ex::Member(of.clone(), format!("{name}=").into());
                }
                let up = self.parents[id as usize];
                let value = tree.child(up, Role::Value).filter(|_| tree.with_role(up, Role::Target).count() == 1);
                let value = value.map_or(Ex::Unknown, |v| self.ex(v));
                args = vec![Arg { name: None, value }].into();
            }
            let caller = self.inside[id as usize];
            self.unit.calls.push(CallSite {
                node: id,
                span: (node.start, node.end),
                at: crate::unit::callee_at(tree, id),
                caller: (caller != NONE).then_some(caller),
                callee,
                args,
                new: false,
            });
        }
    }

    fn ruby_made(&mut self, f: usize, made: Made) {
        let this = Ex::This(f as u32);
        let value = |name: &str| ParamDecl::new(name.into());
        let owner = match self.unit.functions[f].owner {
            Owner::Class(c) => c,
            _ => return,
        };
        let ret = match made {
            Made::Field(name) => Ex::Member(this.into(), name),
            Made::Store(name) => {
                self.unit.functions[f].params = vec![ParamDecl { default: Some(Ex::Lit(Op::Undefined)), ..value("value") }];
                let written = Ex::Param(f as u32, 0);
                let known = self.fields.contains_key(&(owner, name.clone()));
                if !known {
                    self.field(owner, name.clone(), None, NONE);
                    self.field_order.pop();
                    self.unit.classes[owner as usize].fields.push((name, written.clone()));
                }
                written
            }
            Made::Alias(name) => Ex::Symbol(name),
            Made::On(of, name) => {
                let args = vec![Arg { name: Some("*".into()), value: Ex::Unknown }];
                call(instead(&of, &this), &name, args)
            }
            Made::Is(ex) => {
                let name = self.unit.functions[f].name.clone();
                match self.ruby.described.get(&owner).copied() {
                    Some(class) if &*name == "described_class" => self.ex(class),
                    Some(class) if &*name == "subject" => call(self.ex(class), "new", Vec::new()),
                    _ => ex,
                }
            }
            Made::Builds(of) => {
                let block = ParamDecl { default: Some(of.clone()), ..value("&?") };
                self.unit.functions[f].params = vec![ParamDecl { default: Some(Ex::Lit(Op::Null)), ..value("name") }, block];
                of
            }
            Made::Members(names) => {
                self.unit.functions[f].params = names
                    .iter()
                    .map(|n| ParamDecl { default: Some(Ex::Lit(Op::Undefined)), ..value(n) })
                    .collect();
                for (i, name) in names.iter().enumerate() {
                    let field: Name = format!("@{name}").into();
                    let held = Ex::Param(f as u32, i as u16);
                    let fields = &mut self.unit.classes[owner as usize].fields;
                    match fields.iter_mut().find(|(n, _)| *n == field) {
                        Some((_, ex)) => *ex = or(vec![held, ex.clone()]),
                        None => fields.push((field, held)),
                    }
                }
                Ex::Unknown
            }
        };
        self.unit.functions[f].ret = ret;
    }

    fn ruby_exports(&mut self) {
        let tree = self.tree;
        for id in 1..tree.nodes.len() as NodeId {
            let node = tree.node(id);
            if node.role != Role::Target || !matches!(node.kind, Kind::Name | Kind::Member) {
                continue;
            }
            let name = tree.text(node.sym);
            let global = name.starts_with('$');
            if !global && !constant(name) || tree.node(self.parents[id as usize]).kind != Kind::Assign {
                continue;
            }
            let up = self.parents[id as usize];
            let single = tree.with_role(up, Role::Target).count() == 1;
            let value = tree.child(up, Role::Value).filter(|v| single && !self.ruby.classes.contains_key(v));
            if single && value.is_none() {
                continue;
            }
            let path = if global {
                name.into()
            } else {
                let written = self.slice(id).trim_start_matches("::").replace("::", ".");
                self.path_in(self.cref(id), &written)
            };
            let ex = value.map_or(Ex::Unknown, |v| self.ex(v));
            self.unit.exports.push((path, ex));
        }
    }

    fn ruby_params(&mut self, id: NodeId) -> Vec<ParamDecl> {
        let tree = self.tree;
        let nodes: Vec<_> = tree.with_role(id, Role::Param).collect();
        let mut out: Vec<ParamDecl> = nodes
            .iter()
            .map(|p| {
                let node = tree.node(*p);
                let text = self.slice(*p).trim_start();
                let name = tree.name(*p);
                let key = !node.is(flag::VARIADIC) && text.strip_prefix(name).is_some_and(|r| r.starts_with(':'));
                let block = node.op == Op::Ref;
                ParamDecl {
                    default: tree.child(*p, Role::Default).map(|d| self.ex(d)),
                    variadic: node.is(flag::VARIADIC),
                    keywords: node.op == Op::MapOf,
                    ..ParamDecl::new(match (key, block) {
                        (true, _) => format!("{name}:").into(),
                        (_, true) => "&?".into(),
                        _ => name.into(),
                    })
                }
            })
            .collect();
        if tree.node(id).is(flag::LAMBDA) {
            return out;
        }
        // What the block of this method receives, and who it runs on.
        let block = nodes.iter().find(|p| tree.node(**p).op == Op::Ref).map(|p| tree.node(*p).sym);
        let mut given: Vec<Vec<Ex>> = Vec::new();
        let (mut this, mut used) = (None, false);
        for at in tree.subtree(id).skip(1) {
            let node = tree.node(at);
            let values: Vec<NodeId> = match node.kind {
                Kind::Yield => tree.with_role(at, Role::Value).collect(),
                Kind::Call => {
                    let Some(callee) = tree.child(at, Role::Callee) else { continue };
                    let object = tree.child(callee, Role::Object);
                    let name = tree.name(callee);
                    let is_block = |n: Option<NodeId>| {
                        n.is_some_and(|n| tree.node(n).kind == Kind::Name && Some(tree.node(n).sym) == block)
                    };
                    let args = self.args(at);
                    let passes = args.last().is_some_and(|a| {
                        tree.node(*a).kind == Kind::Unary && is_block(tree.child(*a, Role::Value))
                    });
                    if tree.node(callee).kind == Kind::Member && name == "call" && is_block(object)
                        || tree.node(callee).kind == Kind::Name && is_block(Some(callee))
                    {
                        args
                    } else if passes && matches!(name, "instance_eval" | "instance_exec" | "class_eval" | "class_exec" | "module_eval") {
                        this = Some(match object {
                            Some(o) => self.ex(o),
                            None => self.self_at(at),
                        });
                        args[..args.len() - 1].to_vec()
                    } else {
                        continue;
                    }
                }
                _ => continue,
            };
            used = true;
            for (i, value) in values.iter().enumerate().take(6) {
                let ex = match tree.node(*value).kind {
                    Kind::Spread | Kind::NamedArg => Ex::Unknown,
                    _ => self.ex(*value),
                };
                if given.len() <= i {
                    given.push(Vec::new());
                }
                if !given[i].contains(&ex) {
                    given[i].push(ex);
                }
            }
        }
        if used {
            let ty = Ex::Callable(given.into_iter().map(or).collect(), Ex::Unknown.into());
            match out.iter_mut().find(|p| &*p.name == "&?") {
                Some(p) => {
                    p.ty = Some(ty);
                    p.default = this;
                }
                None => out.push(ParamDecl { ty: Some(ty), default: this, ..ParamDecl::new("&?".into()) }),
            }
        }
        out
    }

    fn ruby_returned(&mut self, id: NodeId) -> Ex {
        let tree = self.tree;
        let mine = self.fn_of[&id];
        let lambda = tree.node(id).is(flag::LAMBDA);
        let mut out: Vec<Ex> = Vec::new();
        let end = id + tree.node(id).size;
        let mut at = id + 1;
        while at < end {
            let node = tree.node(at);
            let nested = self.inside[at as usize] != mine;
            if node.kind == Kind::Class || node.kind == Kind::Function && !node.is(flag::LAMBDA) {
                at += node.size;
                continue;
            }
            // `return` in a block leaves the method around it.
            let mine = match node.kind {
                Kind::Return => !nested || !lambda && self.slice(at).starts_with("return"),
                Kind::Continue => lambda && !nested,
                _ => false,
            };
            if mine {
                let values: Vec<_> = tree.with_role(at, Role::Value).collect();
                let ex = match values.as_slice() {
                    [] => Ex::Lit(Op::Null),
                    [value] => self.ex(*value),
                    many => Ex::Tuple(many.iter().map(|v| self.ex(*v)).collect()),
                };
                if !out.contains(&ex) {
                    out.push(ex);
                }
            }
            at += 1;
        }
        if out.is_empty() {
            Ex::Lit(Op::Null)
        } else {
            or(out)
        }
    }

    /// Callee and arguments of the call at `id`, written as one or not.
    fn ruby_parts(&mut self, id: NodeId) -> (Ex, Arc<[Arg]>) {
        let tree = self.tree;
        let node = tree.node(id);
        let none: Arc<[Arg]> = Arc::new([]);
        if node.kind == Kind::Name {
            return (Ex::Member(self.self_at(id).into(), self.name_of(id)), none);
        }
        if node.kind == Kind::Member {
            let of = tree.child(id, Role::Object).map_or(Ex::Unknown, |o| self.ex(o));
            return (Ex::Member(of.into(), self.name_of(id)), none);
        }
        let Some(callee) = tree.child(id, Role::Callee) else {
            return (Ex::Unknown, none);
        };
        let what = tree.node(callee);
        let after = self.source.get(what.end as usize..).unwrap_or("");
        let of = match what.kind {
            // `f.(x)`
            _ if after.starts_with(".(") => Ex::Member(self.ex(callee).into(), "call".into()),
            Kind::Name => Ex::Member(self.self_at(id).into(), self.name_of(callee)),
            Kind::Member => {
                let of = tree.child(callee, Role::Object).map_or(Ex::Unknown, |o| self.ex(o));
                Ex::Member(of.into(), self.name_of(callee))
            }
            Kind::Super => {
                let mut f = self.inside[id as usize];
                while f != NONE && matches!(self.unit.functions[f as usize].owner, Owner::None | Owner::Inside(_)) {
                    f = self.inside[self.unit.functions[f as usize].node as usize];
                }
                match self.unit.functions.get(f as usize) {
                    Some(decl) => Ex::Member(Ex::Super(f).into(), decl.name.clone()),
                    None => Ex::Unknown,
                }
            }
            _ => self.ex(callee),
        };
        let nodes = self.args(id);
        let mut args = Vec::new();
        for (i, a) in nodes.iter().enumerate() {
            if i >= MAX_ARGS && i + 1 < nodes.len() {
                continue;
            }
            let node = tree.node(*a);
            let block = self.is_block(*a) || node.kind == Kind::Unary && node.op == Op::Ref;
            args.push(match node.kind {
                Kind::NamedArg => Arg {
                    name: Some(format!("{}:", tree.name(*a)).into()),
                    value: tree.child(*a, Role::Value).map_or(Ex::Unknown, |v| self.ex(v)),
                },
                Kind::Spread => Arg { name: Some("*".into()), value: Ex::Unknown },
                _ => Arg { name: block.then(|| "&".into()), value: self.ex(*a) },
            });
        }
        (of, args.into())
    }

    /// The value at `id` when Ruby has its own reading of it.
    pub(super) fn ruby_value(&mut self, id: NodeId) -> Option<Ex> {
        let tree = self.tree;
        let node = *tree.node(id);
        let kid = |role| tree.child(id, role);
        let positional = |value| Arg { name: None, value };
        Some(match node.kind {
            Kind::This => self.self_at(id),
            Kind::Super => Ex::Unknown,
            Kind::Name => self.ruby_name(id, node.sym),
            Kind::Member if self.ivar(id) => {
                let class = tree.name(id).starts_with("@@");
                let name = self.ivar_name(id, false);
                let this = match (class, self.cref(id)) {
                    (true, c) if c != TOP => Ex::Class(c),
                    _ => self.self_at(id),
                };
                Ex::Member(this.into(), name)
            }
            Kind::Member => {
                let name = self.name_of(id);
                match kid(Role::Object) {
                    None => Ex::Within(TOP, name, true),
                    Some(of) => {
                        let member = Ex::Member(self.ex(of).into(), name.clone());
                        if constant(&name) {
                            member
                        } else {
                            Ex::Call(member.into(), Arc::new([]), false)
                        }
                    }
                }
            }
            Kind::Call => {
                if let Some(c) = self.ruby.classes.get(&id) {
                    return Some(Ex::Class(*c));
                }
                if let (Some("lambda" | "proc"), Some(block)) = (self.bare(id), self.block_of(id)) {
                    return Some(self.ex(block));
                }
                let (callee, args) = self.ruby_parts(id);
                Ex::Call(callee.into(), args, false)
            }
            Kind::Index => {
                let of = kid(Role::Object).map_or(Ex::Unknown, |o| self.ex(o));
                let at: Vec<_> = tree.with_role(id, Role::Index).collect();
                match at.as_slice() {
                    [one] if tree.node(*one).kind == Kind::Literal && tree.node(*one).op == Op::Int => {
                        Ex::Index(of.into(), tree.name(*one).parse().ok())
                    }
                    many => {
                        let args = many.iter().map(|a| positional(self.ex(*a))).collect();
                        call(of, "[]", args)
                    }
                }
            }
            Kind::Binary => match node.op {
                Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod | Op::Pow | Op::BitAnd | Op::BitOr | Op::BitXor | Op::Shl | Op::Shr => {
                    let left = kid(Role::Left).map_or(Ex::Unknown, |s| self.ex(s));
                    let right = kid(Role::Right).map_or(Ex::Unknown, |s| self.ex(s));
                    call(left, node.op.word(), vec![positional(right)])
                }
                Op::Cmp => Ex::Lit(Op::Int),
                Op::Or => {
                    let left = kid(Role::Left).map_or(Ex::Unknown, |s| self.ex(s));
                    let right = kid(Role::Right).map_or(Ex::Unknown, |s| self.ex(s));
                    or(vec![Ex::Unwrap(left.into()), right])
                }
                // `a && b` is `b`, or something false.
                Op::And => {
                    let right = kid(Role::Right).map_or(Ex::Unknown, |s| self.ex(s));
                    or(vec![right, Ex::Lit(Op::Null)])
                }
                _ => return None,
            },
            Kind::Unary if node.op == Op::Neg => kid(Role::Value).map_or(Ex::Unknown, |v| self.ex(v)),
            Kind::Literal if node.op == Op::Symbol => {
                let text = tree.text(node.sym);
                let text = text.strip_prefix(':').unwrap_or(text);
                Ex::Symbol(text.trim_matches(['"', '\'']).into())
            }
            Kind::Template if node.op == Op::Symbol => object(top("Symbol")),
            Kind::Literal | Kind::Template if node.op == Op::Regex => object(top("Regexp")),
            Kind::Range => {
                let ends: Vec<_> = [Role::Lo, Role::Hi].into_iter().filter_map(kid).collect();
                let ends = ends.into_iter().map(|e| self.ex(e)).collect();
                Ex::Inst(top("Range").into(), vec![or(ends)].into())
            }
            Kind::Try => {
                let mut parts: Vec<Ex> = kid(Role::Body).into_iter().map(|b| self.ex(b)).collect();
                for catch in tree.with_role(id, Role::Catch) {
                    if let Some(body) = tree.child(catch, Role::Body) {
                        parts.push(self.ex(body));
                    }
                }
                or(parts)
            }
            Kind::Function if !node.is(flag::LAMBDA) => Ex::Symbol(self.name_of(id)),
            Kind::Class | Kind::Loop | Kind::Import => Ex::Lit(Op::Null),
            Kind::Throw | Kind::Break | Kind::Continue | Kind::Goto => Ex::Lit(Op::Null),
            Kind::List => {
                let kids: Vec<_> = tree.children(id).collect();
                let plain = kids.iter().all(|k| tree.node(*k).kind != Kind::Spread);
                let parts: Vec<Ex> = kids.iter().take(24).map(|k| self.ex(*k)).collect();
                let same = parts.windows(2).all(|w| w[0] == w[1]);
                if plain && !same && kids.len() <= 5 {
                    Ex::Tuple(parts.into())
                } else {
                    Ex::Seq(Op::ListOf, vec![distinct(parts, kids.len() > 24)].into())
                }
            }
            Kind::Map => {
                let (mut keys, mut values) = (Vec::new(), Vec::new());
                let kids: Vec<_> = tree.children(id).collect();
                for kid in kids.iter().take(24) {
                    let node = tree.node(*kid);
                    if node.kind == Kind::Spread {
                        values.push(Ex::Unknown);
                        continue;
                    }
                    keys.push(match tree.child(*kid, Role::Key) {
                        Some(key) => self.ex(key),
                        None => object(top("Symbol")),
                    });
                    values.push(tree.child(*kid, Role::Value).map_or(Ex::Unknown, |v| self.ex(v)));
                }
                for key in &mut keys {
                    if matches!(key, Ex::Symbol(_)) {
                        *key = object(top("Symbol"));
                    }
                }
                let more = kids.len() > 24;
                Ex::Seq(Op::MapOf, vec![distinct(keys, more), distinct(values, more)].into())
            }
            _ => return None,
        })
    }

    // Tests that say what a variable is.

    fn class_named(&mut self, id: NodeId) -> Option<Ex> {
        let node = self.tree.node(id);
        (matches!(node.kind, Kind::Name | Kind::Member) && constant(self.tree.text(node.sym))).then(|| object(self.ex(id)))
    }

    /// `x.is_a?(T)`
    pub(super) fn ruby_test(&mut self, cond: NodeId, sym: Sym) -> Option<Ex> {
        let tree = self.tree;
        let callee = tree.child(cond, Role::Callee)?;
        let of = tree.child(callee, Role::Object)?;
        if !matches!(tree.name(callee), "is_a?" | "kind_of?" | "instance_of?")
            || tree.node(of).kind != Kind::Name
            || tree.node(of).sym != sym
        {
            return None;
        }
        self.class_named(*self.args(cond).first()?)
    }

    /// `case x when T`
    pub(super) fn ruby_case(&mut self, case: NodeId, sym: Sym) -> Option<Ex> {
        let tree = self.tree;
        let subject = tree.child(self.parents[case as usize], Role::Subject)?;
        if tree.node(subject).kind != Kind::Name || tree.node(subject).sym != sym {
            return None;
        }
        let patterns: Vec<_> = tree.with_role(case, Role::Pattern).collect();
        let mut out = Vec::new();
        for pattern in patterns {
            out.push(self.class_named(pattern)?);
        }
        (!out.is_empty()).then(|| or(out))
    }
}

/// `Receiver` replaced by `this`.
fn instead(ex: &Ex, this: &Ex) -> Ex {
    match ex {
        Ex::Var(name) if &**name == "Receiver" => this.clone(),
        Ex::Member(of, name) => Ex::Member(instead(of, this).into(), name.clone()),
        Ex::Call(of, args, new) => Ex::Call(instead(of, this).into(), args.clone(), *new),
        other => other.clone(),
    }
}

fn distinct(parts: Vec<Ex>, more: bool) -> Ex {
    let mut out: Vec<Ex> = Vec::new();
    for part in parts {
        if !out.contains(&part) {
            out.push(part);
        }
    }
    if more {
        out.push(Ex::Unknown);
    }
    or(out)
}
