//! How Ruby finds a method: one table of constants, classes that add up over
//! files, two tables of methods per class, blocks that change `self`.
use super::*;
use crate::lang::ruby::{camel, singular};

#[path = "write.rs"]
mod write;

const TOP: u32 = u32::MAX;

/// Classes whose `method_missing` takes every name.
const OPEN: &[&str] = &["FactoryBot.DefinitionProxy", "ActiveSupport.OrderedOptions", "Rails.Railtie.Configuration", "AbstractController.Collector"];

/// What stands behind `users(:ben)`.
const FIXTURE: &str = "active_record_fixture_accessor";

/// Names that, called on a model, give an object of the model.
const MODELS: [&str; 13] = [
    "find", "find_by", "find_by!", "first", "last", "take", "new", "create", "create!", "build", "find_or_create_by",
    "find_or_create_by!", "find_or_initialize_by",
];

type Table = HashMap<Id, HashMap<Name, Vec<Id>>>;

#[derive(Default)]
pub(super) struct World {
    /// Every opening of a class -> the first one.
    first: HashMap<Id, Id>,
    openings: HashMap<Id, Vec<Id>>,
    full: HashMap<Id, Name>,
    classes: HashMap<Name, Id>,
    constants: HashMap<Name, Vec<Id>>,
    vars: HashMap<Id, Vec<Name>>,
    objects: Table,
    own: Table,
    fields: HashMap<Id, HashMap<Name, Vec<(Id, u32)>>>,
    /// Who inherits from or mixes in a class, directly.
    below: HashMap<Id, Vec<Id>>,
    /// Classes whose objects answer to a name.
    answering: HashMap<Name, Vec<Id>>,
    /// Same, for the classes themselves.
    answering_own: HashMap<Name, Vec<Id>>,
    /// What is asked of each parameter.
    asked: HashMap<(Id, u16), Vec<Name>>,
    strict: bool,
}

/// Aliases followed for one question. `key?` may be `has_key?` here and the other
/// way round in an heir: every turn asks all the heirs again.
const ALIASES: u32 = 1_000;

type OwnLine = Arc<(Vec<(Id, bool, Arc<[Ty]>)>, bool, Vec<Name>)>;

#[derive(Default)]
pub(super) struct Memo {
    selves: RefCell<HashMap<Id, Option<Ty>>>,
    own: RefCell<HashMap<Id, OwnLine>>,
    /// Who answers to a name, heirs left out: the class, and whether it is the class itself.
    only: RefCell<HashMap<Name, Option<(Id, bool)>>>,
    shaped: RefCell<HashMap<(Id, u16), Option<Id>>>,
    basis: Cell<Basis>,
    /// Expressions already evaluated: a chain shares its links with the next one.
    done: RefCell<HashMap<*const Ex, (Ty, bool, Basis)>>,
    /// By unit: the call each function passes its block on to.
    passed: RefCell<HashMap<u32, HashMap<u32, u32>>>,
    /// Blocks whose `self` is being looked for.
    asking: Cell<u32>,
    /// Times an evaluation ran into itself: what comes out then is not final.
    pub(super) cut: Cell<u32>,
    /// Ancestors as far as they were known in the middle of others, and how many
    /// times some were asked: ten modules that include each other have a million orders.
    partial: RefCell<HashMap<Id, Arc<Line>>>,
    asked: Cell<u32>,
    /// Aliases being followed, and how many were since the first of them.
    aliases: RefCell<Vec<(Id, bool, Name)>>,
    followed: Cell<u32>,
    /// The call being read names its receiver: a top-level `def` is private,
    /// and no call reaches it that way.
    explicit: Cell<bool>,
}

fn is_ruby(unit: &Unit) -> bool {
    unit.lang == Lang::Ruby
}

fn capital(name: &str) -> bool {
    name.starts_with(char::is_uppercase)
}

impl World {
    /// Classes and constants by full name.
    pub(super) fn new(units: &[Unit]) -> Self {
        let mut w = Self::default();
        if !units.iter().any(is_ruby) {
            return w;
        }
        let mut known: HashSet<Name> = HashSet::new();
        let mut full: HashMap<Id, Name> = HashMap::new();
        // `class A::B` inside a module needs to know where `A` is.
        for _ in 0..2 {
            for (u, unit) in units.iter().enumerate().filter(|(_, u)| is_ruby(u)) {
                for (c, class) in unit.classes.iter().enumerate() {
                    if class.name.is_empty() {
                        continue;
                    }
                    let id = |item: u32| Id { unit: u as u32, item };
                    // `A.B` of the source, whole: `.rbs` keeps its last word only.
                    let written = match class.outer.map(|o| &unit.classes[o as usize].path) {
                        Some(outer) if !outer.is_empty() => {
                            class.path.strip_prefix(&**outer).map_or(&*class.path, |p| p.trim_start_matches('.'))
                        }
                        _ => &*class.path,
                    };
                    let head = written.split('.').next().unwrap_or("");
                    let mut out: Name = written.into();
                    let mut outer = class.outer;
                    while let Some(o) = outer {
                        if let Some(above) = full.get(&id(o)) {
                            // `A.class_eval` opens the `A` that is there, `class A` makes one.
                            if (head == written && class.op != Op::Impl) || known.contains(&*format!("{above}.{head}")) {
                                out = format!("{above}.{written}").into();
                                break;
                            }
                        }
                        outer = unit.classes[o as usize].outer;
                    }
                    if class.op != Op::Impl {
                        known.insert(out.clone());
                    }
                    full.insert(id(c as u32), out);
                }
            }
        }
        // Who adds methods to a module of another gem may have taken it for a class.
        let modules: HashSet<Name> = units
            .iter()
            .enumerate()
            .filter(|(_, u)| is_ruby(u) && u.library)
            .flat_map(|(u, unit)| unit.classes.iter().enumerate().map(move |(c, class)| (u, c, class)))
            .filter(|(.., class)| class.op == Op::Namespace)
            .filter_map(|(u, c, _)| full.get(&Id { unit: u as u32, item: c as u32 }).cloned())
            .collect();
        // The library's opening comes first: `String` stays the library's. What
        // only adds to a class (`A.class_eval`) comes last.
        for (library, opened) in [(true, false), (false, false), (true, true), (false, true)] {
            for (u, unit) in units.iter().enumerate().filter(|(_, u)| is_ruby(u) && u.library == library) {
                for (c, class) in unit.classes.iter().enumerate() {
                    let id = Id { unit: u as u32, item: c as u32 };
                    let taken = library && class.op == Op::Struct && full.get(&id).is_some_and(|n| modules.contains(n));
                    if (class.op == Op::Impl || taken) != opened {
                        continue;
                    }
                    let first = match full.get(&id) {
                        Some(name) => *w.classes.entry(name.clone()).or_insert(id),
                        None => id,
                    };
                    w.first.insert(id, first);
                    w.openings.entry(first).or_default().push(id);
                    if !class.vars.is_empty() {
                        w.vars.entry(first).or_insert_with(|| class.vars.clone());
                    }
                    for (f, (name, _)) in class.fields.iter().enumerate() {
                        w.fields.entry(first).or_default().entry(name.clone()).or_default().push((id, f as u32));
                    }
                }
                for (e, (name, _)) in unit.exports.iter().enumerate().filter(|_| !opened) {
                    w.constants.entry(name.clone()).or_default().push(Id { unit: u as u32, item: e as u32 });
                }
            }
        }
        w.full = full;
        w
    }

    fn canon(&self, id: Id) -> Id {
        self.first.get(&id).copied().unwrap_or(id)
    }

    fn named(&self, name: &str) -> Option<Id> {
        self.classes.get(name).copied()
    }
}

/// Methods and descendants, once names can be evaluated.
pub(super) fn furnish(p: &mut Project) {
    if p.ruby.classes.is_empty() {
        return;
    }
    let (mut methods, mut below) = (Vec::new(), Vec::new());
    {
        let eval = Eval::new(p);
        for (u, unit) in p.units.iter().enumerate().filter(|(_, u)| is_ruby(u)) {
            for (f, decl) in unit.functions.iter().enumerate() {
                let class = match &decl.owner {
                    Owner::Class(c) => Some(p.ruby.canon(Id { unit: u as u32, item: *c })),
                    Owner::Named(ex) => eval.class_of(&eval.eval(u as u32, ex)),
                    _ => None,
                };
                if let Some(class) = class {
                    methods.push((class, decl.name.clone(), decl.receiver, Id { unit: u as u32, item: f as u32 }));
                }
            }
            for (c, class) in unit.classes.iter().enumerate() {
                let id = p.ruby.canon(Id { unit: u as u32, item: c as u32 });
                let mixed = class.mixed.iter().filter(|m| m.0 != Mix::Extend).map(|m| &m.1);
                for ex in class.bases.iter().chain(mixed) {
                    if let Some(above) = eval.class_of(&eval.eval(u as u32, ex)) {
                        below.push((above, id));
                    }
                }
            }
        }
    }
    for (class, name, receiver, id) in methods {
        p.owners.insert(id, class);
        let w = &mut p.ruby;
        if receiver != Receiver::Class {
            let all = w.answering.entry(name.clone()).or_default();
            if !all.contains(&class) {
                all.push(class);
            }
            w.objects.entry(class).or_default().entry(name.clone()).or_default().push(id);
        }
        if receiver != Receiver::Object {
            let all = w.answering_own.entry(name.clone()).or_default();
            if !all.contains(&class) {
                all.push(class);
            }
            w.own.entry(class).or_default().entry(name).or_default().push(id);
        }
    }
    // Of two signatures of one method, ours then the one that says something.
    let Project { units, ruby, .. } = p;
    for ids in ruby.objects.values_mut().chain(ruby.own.values_mut()).flat_map(HashMap::values_mut) {
        let says: HashSet<u32> = ids
            .iter()
            .filter(|i| units[i.unit as usize].functions[i.item as usize].ret != Ex::Unknown)
            .map(|i| i.unit)
            .collect();
        ids.sort_by_key(|i| {
            let ours = units[i.unit as usize].path.contains("/zz_");
            (!ours, !says.contains(&i.unit))
        });
    }
    for (u, unit) in units.iter().enumerate().filter(|(_, u)| is_ruby(u) && !u.library) {
        for site in &unit.calls {
            let Ex::Member(of, name) = &site.callee else { continue };
            if let Ex::Param(f, i) = &**of {
                let all = ruby.asked.entry((Id { unit: u as u32, item: *f }, *i)).or_default();
                if !all.contains(name) {
                    all.push(name.clone());
                }
            }
        }
    }
    for (above, id) in below {
        let list = p.ruby.below.entry(above).or_default();
        if above != id && !list.contains(&id) {
            list.push(id);
        }
    }
}

impl Project {
    /// Without what rests on names alone.
    pub fn ruby_strict(&mut self) {
        self.ruby.strict = true;
    }

    /// Ancestors of a class, and those nobody describes.
    pub fn ruby_ancestors(&self, class: &str) -> String {
        let eval = Eval::new(self);
        let Some(id) = self.ruby.named(class) else { return "no such class".into() };
        let name = |c: &Id| self.ruby.full.get(c).map_or("(anonymous)", |n| &**n).to_owned();
        let line = eval.line(id);
        let own = eval.rb_own_line(id);
        let places: Vec<_> = self.ruby.openings[&id].iter().map(|c| &self.units[c.unit as usize].path).collect();
        format!(
            "{places:?}\n  {} | missing {:?} unknown {}\n  class: {} | missing {:?} unknown {}",
            line.classes.iter().map(|c| name(&c.0)).collect::<Vec<_>>().join(" < "),
            line.outside,
            line.unknown,
            own.0.iter().map(|c| name(&c.0)).collect::<Vec<_>>().join(" < "),
            own.2,
            own.1
        )
    }
}

/// What an object is asked about itself: a class that answers otherwise is posing as another.
const STEADY: [&str; 20] = [
    "class",
    "define_singleton_method",
    "extend",
    "instance_of?",
    "instance_variable_defined?",
    "instance_variable_get",
    "instance_variable_set",
    "instance_variables",
    "is_a?",
    "kind_of?",
    "method",
    "methods",
    "nil?",
    "object_id",
    "public_send",
    "respond_to?",
    "send",
    "singleton_class",
    "tap",
    "then",
];

/// What a conversion gives whatever it is asked to.
fn conversion(name: &str) -> Option<&'static str> {
    Some(match name {
        "to_s" | "inspect" | "to_str" | "to_json" | "to_yaml" | "to_sentence" | "humanize" => "String",
        "to_sym" => "Symbol",
        "to_i" | "to_int" | "length" | "size" => "Integer",
        "to_f" => "Float",
        "to_a" | "to_ary" => "Array",
        "to_h" | "to_hash" => "Hash",
        _ if name.ends_with('?') => "TrueClass",
        _ => return None,
    })
}

impl Eval<'_> {
    fn rb(&self) -> &World {
        &self.p.ruby
    }

    fn rb_library(&self, id: Id) -> bool {
        self.p.units[id.unit as usize].library
    }

    /// An object of the class of this name.
    fn rb_native(&self, name: &str) -> Ty {
        match (name, self.rb().named(name)) {
            ("Array", Some(_)) => Ty::Seq(Op::ListOf, Arc::new([Ty::Unknown(Why::Expression)])),
            ("Hash", Some(_)) => {
                Ty::Seq(Op::MapOf, Arc::new([Ty::Unknown(Why::Expression), Ty::Unknown(Why::Expression)]))
            }
            (_, Some(id)) => Ty::Obj(id, Arc::new([])),
            _ => Ty::LibObj(name.into()),
        }
    }

    /// The class behind a value, its type arguments, and whether the value is the class itself.
    fn rb_shape(&self, of: &Ty) -> Option<(Id, Arc<[Ty]>, bool)> {
        let native = |name: &str, args: Arc<[Ty]>| self.rb().named(name).map(|id| (id, args, false));
        match of {
            Ty::Obj(id, args) => Some((*id, args.clone(), false)),
            Ty::Class(id) => Some((*id, Arc::new([]), true)),
            Ty::Seq(Op::MapOf, args) => native("Hash", args.clone()),
            Ty::Seq(Op::SetOf, args) => native("Set", args.clone()),
            Ty::Seq(_, args) => native("Array", args.clone()),
            Ty::Tuple(parts) => native("Array", vec![join(parts.to_vec())].into()),
            Ty::Fn(..) | Ty::Callable(..) => native("Proc", Arc::new([])),
            Ty::Null => native("NilClass", Arc::new([])),
            _ => None,
        }
    }

    // Constants.

    fn rb_exact(&self, u: u32, full: &str) -> Option<Ty> {
        if let Some(id) = self.rb().named(full) {
            return Some(Ty::Class(id));
        }
        let found = self.rb().constants.get(full)?;
        // A test file sees its own first.
        let near: Vec<Id> = found.iter().copied().filter(|e| e.unit == u).collect();
        let found = if near.is_empty() { found.clone() } else { near };
        Some(join(found.iter().map(|e| self.export_at(*e)).collect()))
    }

    fn rb_constant(&self, u: u32, from: u32, name: &str) -> Ty {
        let unit = &self.p.units[u as usize];
        let mut scope = (from != TOP).then_some(from);
        while let Some(c) = scope {
            if let Some(full) = self.rb().full.get(&Id { unit: u, item: c }) {
                if let Some(ty) = self.rb_exact(u, &format!("{full}.{name}")) {
                    return ty;
                }
            }
            scope = unit.classes[c as usize].outer;
        }
        if from != TOP {
            // A base is looked up while its class is being lined up: no way around.
            let id = self.rb().canon(Id { unit: u, item: from });
            if self.lining.borrow().contains(&id) {
                self.cut();
            } else {
                if let Some(ty) = self.rb_inherited(u, id, name) {
                    return ty;
                }
            }
        }
        match self.rb_exact(u, name) {
            Some(ty) => ty,
            None if capital(name) => Ty::Lib(name.into()),
            None => Ty::Unknown(Why::Name),
        }
    }

    fn rb_inherited(&self, u: u32, id: Id, name: &str) -> Option<Ty> {
        for (class, _) in &self.line(id).classes {
            if let Some(full) = self.rb().full.get(class).filter(|f| &***f != "Object") {
                if let Some(ty) = self.rb_exact(u, &format!("{full}.{name}")) {
                    return Some(ty);
                }
            }
        }
        None
    }

    fn rb_nested(&self, u: u32, of: &Ty, name: &str) -> Ty {
        match of {
            Ty::Class(id) => {
                let full = self.rb().full.get(id).cloned().unwrap_or_default();
                // Before its ancestors: they may be what is being looked up.
                if let Some(ty) = self.rb_exact(u, &format!("{full}.{name}")) {
                    return ty;
                }
                if let Some(ty) = self.rb_inherited(u, *id, name) {
                    return ty;
                }
                let known = self.rb().openings.get(id).is_some_and(|o| o.iter().all(|c| !self.rb_library(*c)));
                if known && self.line(*id).outside.is_empty() {
                    Ty::Unknown(Why::Name)
                } else {
                    Ty::Lib(format!("{full}.{name}").into())
                }
            }
            Ty::Lib(n) => {
                let full = format!("{n}.{name}");
                self.rb_exact(u, &full).unwrap_or_else(|| Ty::Lib(full.into()))
            }
            Ty::Unknown(why) => Ty::Unknown(*why),
            _ => Ty::Unknown(Why::Name),
        }
    }

    // Ancestors.

    pub(super) fn rb_vars(&self, id: Id) -> Vec<Name> {
        self.rb().vars.get(&id).cloned().unwrap_or_default()
    }

    pub(super) fn rb_line(&self, id: Id) -> Arc<Line> {
        if let Some(line) = self.lines.borrow().get(&id) {
            return line.clone();
        }
        if self.lining.borrow().is_empty() {
            self.ruby.partial.borrow_mut().clear();
            self.ruby.asked.set(0);
        }
        self.ruby.asked.set(self.ruby.asked.get() + 1);
        // Real classes stay far below: for them nothing partial is kept.
        if self.ruby.asked.get() > 512 {
            if let Some(line) = self.ruby.partial.borrow().get(&id) {
                self.cut();
                return line.clone();
            }
        }
        if !self.lining.borrow_mut().insert(id) {
            self.cut();
            return Arc::default();
        }
        let cut = self.ruby.cut.get();
        let own: Arc<[Ty]> = self.vars(id).into_iter().map(Ty::Var).collect();
        let mut line = Line::default();
        let openings = self.rb().openings.get(&id).cloned().unwrap_or_else(|| vec![id]);
        let above = |line: &mut Line, u: u32, ex: &Ex| -> bool {
            let (b, args) = match self.eval(u, ex) {
                Ty::Class(b) => (b, Arc::new([]) as Arc<[Ty]>),
                Ty::Obj(b, args) => (b, args),
                // Mixed in by a gem if it is there.
                Ty::Lib(_) if matches!(ex, Ex::Unwrap(_)) => return true,
                Ty::Lib(name) | Ty::LibObj(name) => {
                    line.outside.push(name);
                    return true;
                }
                // `class Options < Hash[Symbol, untyped]`
                ty => match self.rb_shape(&ty) {
                    Some((b, args, false)) => (b, args),
                    _ => {
                        line.unknown = true;
                        return true;
                    }
                },
            };
            if b == id {
                return false;
            }
            let theirs = self.rb_line(b);
            let names = self.vars(b);
            for (class, their) in &theirs.classes {
                if !line.classes.iter().any(|(c, _)| c == class) {
                    let args = if args.is_empty() {
                        their.clone()
                    } else {
                        their.iter().map(|t| subst(t, &names, &args)).collect()
                    };
                    line.classes.push((*class, args));
                }
            }
            line.outside.extend(theirs.outside.iter().cloned());
            line.unknown |= theirs.unknown;
            true
        };
        // A module nobody can read may have anything: only a base answers for what is missing.
        let mix = |line: &mut Line, u: u32, ex: &Ex| {
            let before = line.outside.len();
            above(line, u, ex);
            line.unknown |= line.outside.len() > before;
        };
        for part in openings.iter().rev() {
            for (how, ex) in self.p.class(*part).mixed.iter().rev() {
                if *how == Mix::Prepend {
                    mix(&mut line, part.unit, ex);
                }
            }
        }
        line.classes.push((id, own));
        for part in openings.iter().rev() {
            for (how, ex) in self.p.class(*part).mixed.iter().rev() {
                if *how == Mix::Include {
                    mix(&mut line, part.unit, ex);
                }
            }
        }
        let mut based = false;
        for part in &openings {
            for base in &self.p.class(*part).bases {
                let given = matches!(base, Ex::This(_));
                if !based && (!given || matches!(self.eval(part.unit, base), Ty::Class(c) if c != id)) {
                    based = above(&mut line, part.unit, base);
                }
            }
        }
        let name = self.rb().full.get(&id).map_or("", |n| &**n);
        if !based && self.p.class(id).op == Op::Struct && !matches!(name, "BasicObject" | "Object") {
            above(&mut line, id.unit, &Ex::Within(TOP, "Object".into(), true));
        }
        self.lining.borrow_mut().remove(&id);
        let line = Arc::new(line);
        // Asked from the middle of its own ancestors, an answer is partial.
        if self.rb_final(cut) {
            self.lines.borrow_mut().insert(id, line.clone());
        } else {
            self.ruby.partial.borrow_mut().insert(id, line.clone());
        }
        line
    }

    /// Where the methods of the class itself come from: `true` for `def self.x`.
    fn rb_own_line(&self, id: Id) -> OwnLine {
        if let Some(line) = self.ruby.own.borrow().get(&id) {
            return line.clone();
        }
        let cut = self.ruby.cut.get();
        let line = self.line(id);
        let (mut out, mut unknown, outside) = (Vec::new(), line.unknown, line.outside.clone());
        let none: Arc<[Ty]> = Arc::new([]);
        let mut first = true;
        for (class, args) in &line.classes {
            let module = self.p.class(*class).op != Op::Struct;
            let openings = self.rb().openings.get(class).cloned().unwrap_or_default();
            if first || !module {
                for part in openings.iter().rev() {
                    for (_, ex) in self.p.class(*part).mixed.iter().rev().filter(|m| m.0 == Mix::Extend) {
                        match self.eval(part.unit, ex) {
                            Ty::Class(m) => {
                                out.extend(self.line(m).classes.iter().map(|(c, a)| (*c, false, a.clone())))
                            }
                            Ty::Obj(m, args) => {
                                let names = self.vars(m);
                                out.extend(self.line(m).classes.iter().map(|(c, a)| {
                                    (*c, false, a.iter().map(|t| subst(t, &names, &args)).collect())
                                }));
                            }
                            Ty::Lib(_) if matches!(ex, Ex::Unwrap(_)) => {}
                            _ => unknown = true,
                        }
                    }
                }
                let at = out.iter().position(|(c, own, _)| *own && c == class).unwrap_or(out.len());
                if at == out.len() {
                    // `def self.x` wins over what the same class extends.
                    let start = out.iter().rposition(|(_, own, _)| *own).map_or(0, |i| i + 1);
                    out.insert(start, (*class, true, none.clone()));
                }
            } else {
                // `included` hands over a module of this name, by convention.
                let name = self.rb().full.get(class).map(|n| format!("{n}.ClassMethods"));
                if let Some(m) = name.and_then(|n| self.rb().named(&n)) {
                    out.extend(self.line(m).classes.iter().map(|(c, _)| (*c, false, args.clone())));
                }
            }
            first = false;
        }
        let meta = if self.p.class(id).op == Op::Struct { "Class" } else { "Module" };
        if let Some(meta) = self.rb().named(meta) {
            out.extend(self.line(meta).classes.iter().map(|(c, a)| (*c, false, a.clone())));
        }
        let line: OwnLine = Arc::new((out, unknown, outside));
        if self.rb_final(cut) {
            self.ruby.own.borrow_mut().insert(id, line.clone());
        }
        line
    }

    // Methods.

    /// One name, one class: overloads of a library, or the definition nearest to `u`.
    fn rb_defined(&self, u: u32, ids: &[Id], receiver: &Ty) -> Ty {
        let receiver = Some(Arc::new(receiver.clone()));
        let own: Vec<Id> = ids.iter().copied().filter(|i| !self.rb_library(*i)).collect();
        if own.is_empty() {
            return Ty::Fn(ids.into(), receiver);
        }
        let near: Vec<Id> = own.iter().copied().filter(|i| i.unit == u).collect();
        let list = if near.is_empty() { own } else { near };
        let unit = list[0].unit;
        if list.iter().all(|i| i.unit == unit) {
            // The last definition wins.
            return Ty::Fn(Arc::new([list[list.len() - 1]]), receiver);
        }
        join(list.into_iter().map(|i| Ty::Fn(Arc::new([i]), receiver.clone())).collect())
    }

    /// Whether this alias is worth following: not from itself, nor for ever.
    fn rb_follows(&self, class: Id, own: bool, name: &str) -> bool {
        let mut all = self.ruby.aliases.borrow_mut();
        let count = if all.is_empty() { 0 } else { self.ruby.followed.get() + 1 };
        self.ruby.followed.set(count);
        if count > ALIASES || all.iter().any(|(c, o, n)| *c == class && *o == own && **n == *name) {
            return false;
        }
        all.push((class, own, name.into()));
        true
    }

    /// A `def` at the top of a file: a private method of `Object`, which a
    /// bare or `self` call reaches and no explicit receiver does.
    fn rb_top(&self, id: Id) -> bool {
        matches!(&self.p.function(id).owner, Owner::Named(ex) if *ex == Ex::Within(TOP, "Object".into(), true))
    }

    /// Run `ask` knowing whether its receiver was written out.
    fn rb_explicit<T>(&self, on: bool, ask: impl FnOnce() -> T) -> T {
        let was = self.ruby.explicit.replace(on);
        let out = ask();
        self.ruby.explicit.set(was);
        out
    }

    /// Whether `of` was written in the source, rather than put there for a
    /// bare call: the reader builds a bare call (and a written `self`, the
    /// same way) on the function or class around it, or on the object at
    /// the top of a file.
    fn rb_written(of: &Ex) -> bool {
        !matches!(of, Ex::This(_) | Ex::Class(_) | Ex::Inst(..) | Ex::Unwrap(_))
    }

    fn rb_in(&self, u: u32, class: Id, own: bool, name: &str, receiver: &Ty) -> Option<Ty> {
        let table = if own { &self.rb().own } else { &self.rb().objects };
        let ids = table.get(&class)?.get(name)?;
        let ids: Vec<Id> = if self.ruby.explicit.get() {
            ids.iter().copied().filter(|i| !self.rb_top(*i)).collect()
        } else {
            ids.clone()
        };
        if ids.is_empty() {
            return None;
        }
        let found = self.rb_defined(u, &ids, receiver);
        if let Ty::Fn(ids, _) = &found {
            let decl = self.p.function(ids[0]);
            if decl.flags & ALIAS != 0 {
                if let Ex::Symbol(old) = &decl.ret {
                    if **old != *name && self.depth.get() < MAX_DEPTH && self.rb_follows(class, own, name) {
                        self.depth.set(self.depth.get() + 1);
                        let ty = self.rb_member(u, receiver, old);
                        self.depth.set(self.depth.get() - 1);
                        self.ruby.aliases.borrow_mut().pop();
                        if matches!(ty, Ty::Fn(..)) {
                            return Some(ty);
                        }
                    }
                }
            }
        }
        Some(found)
    }

    /// `name` on the objects of `id`, past class `after` when given (`super`).
    fn rb_object(&self, u: u32, id: Id, name: &str, receiver: &Ty, after: Option<Id>) -> Ty {
        let line = self.line(id);
        let skip = after.and_then(|a| line.classes.iter().position(|(c, _)| *c == a)).map_or(0, |i| i + 1);
        for (class, _) in line.classes.iter().skip(skip) {
            if let Some(found) = self.rb_in(u, *class, false, name, receiver) {
                return found;
            }
        }
        if let Some(module) = after.filter(|a| self.p.class(*a).op == Op::Namespace) {
            return self.rb_below(u, module, name, receiver, Some(module));
        }
        // A relation hands over to its model.
        if self.rb().full.get(&id).is_some_and(|n| &**n == "ActiveRecord.Relation") {
            if let Ty::Obj(_, args) = receiver {
                if let Some(Ty::Obj(model, _)) = args.first() {
                    return self.rb_member(u, &Ty::Class(*model), name);
                }
            }
        }
        match line.outside.as_slice() {
            // Not all is known above: the one who has it, if there is only one.
            _ if line.unknown || line.outside.len() > 1 => {
                if self.p.class(id).op == Op::Namespace && !self.rb_library(id) {
                    let below = self.rb_below(u, id, name, receiver, None);
                    if !matches!(below, Ty::Unknown(_)) {
                        return below;
                    }
                }
                self.rb_only(u, name).unwrap_or(Ty::Unknown(Why::Mixed))
            }
            [one] => {
                let object = self.rb().named("Object").map(|o| self.line(o));
                let known = object.and_then(|o| o.classes.iter().find_map(|(c, _)| self.rb_in(u, *c, false, name, receiver)));
                known.unwrap_or_else(|| Ty::Lib(format!("{one}.{name}").into()))
            }
            [] => {
                let object = self.rb().named("Object");
                if let Some(ty) = object
                    .filter(|_| self.p.class(id).op != Op::Struct)
                    .and_then(|o| self.line(o).classes.iter().find_map(|(c, _)| self.rb_in(u, *c, false, name, receiver)))
                {
                    return ty;
                }
                let home = self.rb().named("ActiveRecord.TestFixtures").filter(|h| line.classes.iter().any(|(c, _)| c == h));
                if let Some(home) = home.filter(|_| self.rb_fixture(name).is_some()) {
                    if let Some(ty) = self.rb_in(u, home, false, FIXTURE, receiver) {
                        return ty;
                    }
                }
                // `factory(:user) { mail { … } }`, `config.assets.debug`: any name is an attribute.
                let open = OPEN.iter().filter_map(|n| self.rb().named(n)).find(|o| line.classes.iter().any(|(c, _)| c == o));
                if let Some(ty) = open.and_then(|o| self.rb_in(u, o, false, "method_missing", receiver)) {
                    return ty;
                }
                // `be_empty` asks `empty?`; another `have_…` may be of a library nobody sees here.
                if name.starts_with("be_") || name == "have_key" {
                    let matchers = self.rb().named("RSpec.Matchers").filter(|m| line.classes.iter().any(|(c, _)| c == m));
                    if let Some(ty) = matchers.and_then(|m| self.rb_in(u, m, false, "method_missing", receiver)) {
                        return ty;
                    }
                }
                if after.is_some() {
                    return Ty::Unknown(Why::Member);
                }
                if self.rb_library(id) {
                    // Declared as a base of the library, in fact the heir written here.
                    let root = self.rb().full.get(&id).is_some_and(|n| matches!(&**n, "Object" | "BasicObject" | "Kernel"));
                    if !root && !self.rb().strict {
                        let below = self.rb_below(u, id, name, receiver, None);
                        if matches!(&below, Ty::Fn(ids, _) if !self.rb_library(ids[0])) {
                            self.rb_rests_on(Basis::Named);
                            return below;
                        }
                    }
                    return Ty::Unknown(Why::Member);
                }
                match self.rb_below(u, id, name, receiver, None) {
                    // A module runs in classes nobody sees here.
                    Ty::Unknown(why) if self.p.class(id).op == Op::Namespace => {
                        self.rb_only(u, name).unwrap_or(Ty::Unknown(why))
                    }
                    ty => ty,
                }
            }
            _ => Ty::Unknown(Why::Mixed),
        }
    }

    /// A method the class does not have but calls: its heirs define it.
    fn rb_below(&self, u: u32, id: Id, name: &str, receiver: &Ty, after: Option<Id>) -> Ty {
        let mut out: Vec<Ty> = Vec::new();
        let mut stack = vec![id];
        let mut seen = HashSet::new();
        while let Some(at) = stack.pop() {
            if !seen.insert(at) || seen.len() > 200 {
                continue;
            }
            for heir in self.rb().below.get(&at).into_iter().flatten() {
                let line = self.line(*heir);
                let skip = after.and_then(|a| line.classes.iter().position(|(c, _)| *c == a)).map_or(0, |i| i + 1);
                let found = line.classes.iter().skip(skip).find_map(|(c, _)| self.rb_in(u, *c, false, name, receiver));
                match found {
                    Some(ty) if !out.contains(&ty) => out.push(ty),
                    Some(_) => {}
                    None => stack.push(*heir),
                }
            }
        }
        if out.is_empty() {
            Ty::Unknown(Why::Member)
        } else {
            join(out)
        }
    }

    /// A model: under `ActiveRecord::Base` or `ApplicationRecord`, here or above it.
    fn rb_model(&self, id: Id) -> bool {
        let line = self.line(id);
        let base = |n: &Name| matches!(&**n, "ActiveRecord.Base" | "ApplicationRecord");
        line.classes.iter().any(|(c, _)| self.rb().full.get(c).is_some_and(base))
            || line.outside.iter().any(base)
            || line.promised.iter().any(base)
    }

    /// The project itself answers `name` on the class, not a library above it.
    fn rb_defined_on(&self, u: u32, id: Id, name: &str) -> bool {
        matches!(self.rb_member(u, &Ty::Class(id), name), Ty::Fn(ids, _) if ids.iter().any(|f| !self.rb_library(*f)))
    }

    /// The model of a relation whose class is not there: `ActiveRecord.Relation[Model]`.
    fn rb_relation_model(&self, of: &Ty) -> Option<Id> {
        let Ty::LibObj(name) = of else { return None };
        self.rb().named(name.strip_prefix("ActiveRecord.Relation[")?.strip_suffix(']')?)
    }

    fn rb_class(&self, u: u32, id: Id, name: &str, receiver: &Ty, after: Option<Id>) -> Ty {
        let line = self.rb_own_line(id);
        let skip = after.and_then(|a| line.0.iter().position(|(c, _, _)| *c == a)).map_or(0, |i| i + 1);
        for (class, own, _) in line.0.iter().skip(skip) {
            if let Some(found) = self.rb_in(u, *class, *own, name, receiver) {
                if name == "new" {
                    let ours = matches!(&found, Ty::Fn(ids, _) if !self.rb_library(ids[0]));
                    if !ours && (*class != id || !*own) {
                        return Ty::Class(id);
                    }
                }
                // A library says nothing of what a finder gives: the model itself.
                if MODELS.contains(&name)
                    && self.rb_model(id)
                    && matches!(&found, Ty::Fn(ids, _) if ids.iter().all(|f| self.rb_library(*f)) && matches!(self.returned(ids[0]), Ty::Unknown(_)))
                {
                    return Ty::Class(id);
                }
                return found;
            }
        }
        match line.2.as_slice() {
            _ if name == "new" => Ty::Class(id),
            _ if MODELS.contains(&name) && self.rb_model(id) => Ty::Class(id),
            _ if line.1 => Ty::Unknown(Why::Mixed),
            [one] => Ty::Lib(format!("{one}.{name}").into()),
            [] => Ty::Unknown(Why::Member),
            _ => Ty::Unknown(Why::Mixed),
        }
    }

    /// A receiver nobody knows is still an object: what every object has and
    /// hardly anybody redefines.
    fn rb_any(&self, u: u32, name: &str, why: Why) -> Ty {
        let Some(object) = self.rb().named("Object") else { return Ty::Unknown(why) };
        let line = self.line(object);
        let none = Vec::new();
        let all = self.rb().answering.get(name).unwrap_or(&none);
        let Some((root, _)) = line.classes.iter().find(|(c, _)| all.contains(c)) else {
            return self.rb_only(u, name).unwrap_or(Ty::Unknown(why));
        };
        let mut others = all.iter().filter(|c| !line.classes.iter().any(|(o, _)| o == *c));
        if (others.clone().count() > 2 && !STEADY.contains(&name)) || others.any(|c| !self.rb_library(*c)) {
            return Ty::Unknown(why);
        }
        self.rb_in(0, *root, false, name, &Ty::Unknown(why)).unwrap_or(Ty::Unknown(why))
    }

    /// A class and what comes under it.
    fn rb_under(&self, roots: &[Id]) -> HashSet<Id> {
        let mut out = HashSet::new();
        let mut stack = roots.to_vec();
        while let Some(at) = stack.pop() {
            if out.insert(at) {
                stack.extend(self.rb().below.get(&at).into_iter().flatten());
            }
        }
        out
    }

    /// The only class of the set the others come from.
    fn rb_root(&self, all: &HashSet<Id>) -> Option<Id> {
        let mut roots = all.iter().filter(|c| {
            !self.line(**c).classes.iter().any(|(a, _)| a != *c && all.contains(a))
        });
        let one = *roots.next()?;
        roots.next().is_none().then_some(one)
    }

    /// Code of the project does not reach what its tests define.
    fn rb_reaches(&self, u: u32, class: Id) -> bool {
        let test = |u: u32| {
            let path = &self.p.units[u as usize].path;
            path.split('/').any(|p| matches!(p, "test" | "tests" | "spec" | "specs" | "features"))
        };
        self.rb_library(class) || test(u) || !test(class.unit)
    }

    /// One family of classes answers to this name: that is who is asked.
    fn rb_only(&self, u: u32, name: &str) -> Option<Ty> {
        if self.rb().strict || !name.starts_with(|c: char| c.is_ascii_lowercase()) {
            return None;
        }
        let known = self.ruby.only.borrow().get(name).copied();
        let one = known.unwrap_or_else(|| {
            let of = |table: &HashMap<Name, Vec<Id>>| table.get(name).cloned().unwrap_or_default();
            let (objects, own) = (of(&self.rb().answering), of(&self.rb().answering_own));
            let one = match (objects.as_slice(), own.as_slice()) {
                ([], []) => None,
                (all, []) => self.rb_root(&all.iter().copied().collect()).map(|c| (c, false)),
                ([], all) => self.rb_root(&all.iter().copied().collect()).map(|c| (c, true)),
                // `module_function` and `extend self` fill both tables.
                ([a], [b]) if a == b => Some((*a, true)),
                _ => None,
            };
            self.ruby.only.borrow_mut().insert(name.into(), one);
            one
        });
        let (class, own) = one.filter(|(c, _)| self.rb_reaches(u, *c))?;
        let receiver = match (own, self.rb().full.get(&class)) {
            (true, _) => Ty::Class(class),
            (_, Some(n)) if matches!(&**n, "Array" | "Hash") => self.rb_native(n),
            _ => Ty::Obj(class, Arc::new([])),
        };
        let found = self.rb_in(u, class, own, name, &receiver)?;
        self.rb_rests_on(Basis::Named);
        Some(found)
    }

    /// The class that answers to everything asked of a parameter.
    fn rb_shaped(&self, u: u32, key: (Id, u16)) -> Option<Ty> {
        if self.rb().strict {
            return None;
        }
        let known = self.ruby.shaped.borrow().get(&key).copied();
        let one = known.unwrap_or_else(|| {
            let one = self.rb_answers_all(self.rb().asked.get(&key).map_or(&[], |a| a));
            self.ruby.shaped.borrow_mut().insert(key, one);
            one
        });
        let class = one.filter(|c| self.rb_reaches(u, *c))?;
        self.rb_rests_on(Basis::Named);
        Some(match self.rb().full.get(&class) {
            Some(n) if matches!(&**n, "Array" | "Hash") => self.rb_native(n),
            _ => Ty::Obj(class, Arc::new([])),
        })
    }

    fn rb_answers_all(&self, names: &[Name]) -> Option<Id> {
        let object = self.line(self.rb().named("Object")?);
        let mut left: Option<HashSet<Id>> = None;
        let mut count = 0;
        for name in names {
            let own = self.rb().answering_own.get(name).is_some_and(|c| !c.is_empty());
            let Some(all) = self.rb().answering.get(name) else { return None };
            if object.classes.iter().any(|(c, _)| all.contains(c)) {
                continue;
            }
            // A class could be the one asked.
            if own {
                return None;
            }
            count += 1;
            let under = self.rb_under(all);
            left = Some(match left {
                None => under,
                Some(l) => l.intersection(&under).copied().collect(),
            });
        }
        left.filter(|_| count > 1).and_then(|l| self.rb_root(&l))
    }

    fn rb_member(&self, u: u32, of: &Ty, name: &str) -> Ty {
        if capital(name) && matches!(of, Ty::Class(_) | Ty::Lib(_)) {
            let nested = self.rb_nested(u, of, name);
            if !matches!(nested, Ty::Unknown(_)) {
                return nested;
            }
        }
        if name.contains('@') {
            return self.rb_ivar(u, of, name);
        }
        match of {
            Ty::Or(parts) => {
                let real: Vec<&Ty> = parts.iter().filter(|t| **t != Ty::Null).collect();
                join(real.into_iter().map(|t| self.rb_member(u, t, name)).collect())
            }
            Ty::Lib(n) | Ty::LibObj(n) => Ty::Lib(format!("{n}.{name}").into()),
            Ty::Unknown(why) => self.rb_any(u, name, *why),
            Ty::Var(_) => self.rb_any(u, name, Why::Parameter),
            _ => match self.rb_shape(of) {
                Some((id, _, true)) => self.rb_class(u, id, name, of, None),
                Some((id, _, false)) => self.rb_object(u, id, name, of, None),
                None => Ty::Unknown(Why::Value),
            },
        }
    }

    fn rb_ivar(&self, u: u32, of: &Ty, name: &str) -> Ty {
        let (id, own) = match of {
            Ty::Obj(id, _) => (*id, false),
            Ty::Class(id) => (*id, true),
            Ty::Unknown(why) => return Ty::Unknown(*why),
            _ => return Ty::Unknown(Why::Expression),
        };
        let class_own = format!("self.{name}");
        let bare = name.trim_start_matches("self.");
        let tries: &[&str] = if own { &[&class_own, bare] } else { &[bare] };
        for name in tries {
            for (class, _) in &self.line(id).classes {
                let Some(found) = self.rb().fields.get(class).and_then(|f| f.get(*name)) else { continue };
                // Test classes of one name in two files do not share their fields.
                let near: Vec<_> = found.iter().filter(|(c, _)| c.unit == u).collect();
                let found = if near.is_empty() { found.iter().collect() } else { near };
                return join(found.into_iter().map(|(c, f)| self.field(*c, *f)).collect());
            }
        }
        Ty::Unknown(Why::Expression)
    }

    fn rb_super(&self, u: u32, f: u32, name: &str) -> Ty {
        let id = Id { unit: u, item: f };
        let Some(owner) = self.p.owners.get(&id).copied() else { return Ty::Unknown(Why::Expression) };
        let this = self.rb_this(u, f);
        match self.p.function(id).receiver {
            Receiver::Object => self.rb_object(u, owner, name, &this, Some(owner)),
            _ => self.rb_class(u, owner, name, &this, Some(owner)),
        }
    }

    // Blocks.

    /// Nothing ran into itself since `cut`, or whoever asks is not part of the circle.
    fn rb_final(&self, cut: u32) -> bool {
        self.ruby.cut.get() == cut || (self.ruby.asking.get() == 0 && self.lining.borrow().is_empty())
    }

    fn rb_this(&self, u: u32, f: u32) -> Ty {
        let id = Id { unit: u, item: f };
        let decl = self.p.function(id);
        let around = match &decl.owner {
            Owner::Inside(around) => around,
            _ => {
                return match (self.p.owners.get(&id).copied(), decl.receiver) {
                    (Some(c), Receiver::Object) => Ty::Obj(c, self.vars(c).into_iter().map(Ty::Var).collect()),
                    (Some(c), _) => Ty::Class(c),
                    _ => Ty::Unknown(Why::Expression),
                }
            }
        };
        if let Some(found) = self.ruby.selves.borrow().get(&id) {
            return found.clone().unwrap_or_else(|| {
                self.cut()
            });
        }
        self.ruby.selves.borrow_mut().insert(id, None);
        let cut = self.ruby.cut.get();
        self.ruby.asking.set(self.ruby.asking.get() + 1);
        let ty = self.rb_block_self(id).unwrap_or_else(|| self.eval(u, around));
        self.ruby.asking.set(self.ruby.asking.get() - 1);
        if self.rb_final(cut) {
            self.ruby.selves.borrow_mut().insert(id, Some(ty.clone()));
        } else {
            self.ruby.selves.borrow_mut().remove(&id);
        }
        ty
    }

    /// The call a block is given to: its function, receiver and arguments.
    fn rb_given_to(&self, block: Id) -> Option<(Id, Option<Arc<Ty>>, &CallSite)> {
        let (call, _) = self.p.function(block).passed?;
        let site = self.p.units[block.unit as usize].calls.get(call as usize)?;
        match self.eval(block.unit, &site.callee) {
            Ty::Fn(ids, receiver) => Some((self.rb_pick(block.unit, &ids, &site.args), receiver, site)),
            ty @ Ty::Class(c) => match self.rb_object(block.unit, c, "initialize", &Ty::Obj(c, Arc::new([])), None) {
                Ty::Fn(ids, _) => {
                    let object = match self.rb_called(block.unit, &ty, &[]) {
                        Ty::Unknown(_) => Ty::Obj(c, Arc::new([])),
                        other => other,
                    };
                    Some((self.rb_pick(block.unit, &ids, &site.args), Some(Arc::new(object)), site))
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn rb_block_self(&self, block: Id) -> Option<Ty> {
        let (mut f, mut receiver, _) = self.rb_given_to(block)?;
        for _ in 0..6 {
            let param = self.p.function(f).params.iter().find(|p| p.name.starts_with('&'))?;
            if let Some(this) = &param.default {
                return Some(self.rb_bound(&self.eval(f.unit, this), f, receiver.as_deref()));
            }
            (f, receiver, _) = self.rb_passed_on(f)?;
        }
        None
    }

    /// The model whose fixtures `users(:ben)` reads.
    fn rb_fixture(&self, table: &str) -> Option<Id> {
        let one = singular(table);
        let model = self.rb().named(&camel(&one)).filter(|_| one != table)?;
        let base = self.rb().named("ActiveRecord.Base")?;
        self.line(model).classes.iter().any(|(c, _)| *c == base).then_some(model)
    }

    /// What `f` overrides: it keeps the promises `f` does not repeat.
    fn rb_overridden(&self, f: Id, receiver: Option<&Ty>) -> Option<Id> {
        let receiver = receiver?;
        let owner = self.p.owners.get(&f)?;
        let name = &self.p.function(f).name;
        let (id, _, own) = self.rb_shape(receiver)?;
        let above = |table: &HashMap<Id, HashMap<Name, Vec<Id>>>, class: &Id| table.get(class)?.get(name)?.first().copied();
        let found = if own {
            let line = self.rb_own_line(id);
            let at = line.0.iter().rposition(|(c, _, _)| c == owner)?;
            line.0[at + 1..].iter().find_map(|(c, own, _)| above(if *own { &self.rb().own } else { &self.rb().objects }, c))
        } else {
            let line = self.line(id);
            let at = line.classes.iter().rposition(|(c, _)| c == owner)?;
            line.classes[at + 1..].iter().find_map(|(c, _)| above(&self.rb().objects, c))
        };
        found.filter(|f| self.rb_library(*f) && self.p.function(*f).flags & ALIAS == 0)
    }

    /// `self`, `instance` and the parameters of the class, for this receiver.
    fn rb_bound(&self, ty: &Ty, f: Id, receiver: Option<&Ty>) -> Ty {
        let Some(receiver) = receiver else { return ty.clone() };
        let mut ty = ty.clone();
        if let (Some((id, args, own)), Some(owner)) = (self.rb_shape(receiver), self.p.owners.get(&f)) {
            let names = self.vars(*owner);
            if !names.is_empty() {
                let their = if own {
                    self.rb_own_line(id).0.iter().find(|(c, o, _)| c == owner && !*o).map(|(_, _, a)| a.clone())
                } else {
                    self.line(id).classes.iter().find(|(c, _)| c == owner).map(|(_, a)| a.clone())
                };
                if let Some(their) = their.filter(|t| !t.is_empty()) {
                    ty = subst(&ty, &names, &their);
                }
                let mine = self.vars(id);
                let unknown = Ty::Unknown(Why::Expression);
                let args: Vec<Ty> = (0..mine.len()).map(|i| args.get(i).cloned().unwrap_or(unknown.clone())).collect();
                if !own {
                    ty = subst(&ty, &mine, &args);
                }
            }
        }
        let (instance, class) = match self.rb_shape(receiver) {
            Some((id, _, true)) => (Ty::Obj(id, Arc::new([])), Ty::Class(id)),
            Some((id, _, false)) => (receiver.clone(), Ty::Class(id)),
            None => (Ty::Unknown(Why::Expression), Ty::Unknown(Why::Expression)),
        };
        subst(
            &ty,
            &["Self".into(), "Instance".into(), "Class".into()],
            &[receiver.clone(), instance, class],
        )
    }

    /// Which parameter each argument fills.
    fn rb_filled(&self, f: Id, args: &[Arg]) -> Vec<(usize, usize)> {
        let params = &self.p.function(f).params;
        let place = |p: &ParamDecl| !p.name.ends_with(':') && !p.name.starts_with('&') && !p.keywords;
        let keyed = params.iter().any(|p| p.name.ends_with(':') || p.keywords);
        let count = args.iter().filter(|a| a.name.is_none()).count()
            + usize::from(!keyed && args.iter().any(|a| a.name.as_ref().is_some_and(|n| n.ends_with(':'))));
        let required = params.iter().filter(|p| place(p) && p.default.is_none() && !p.variadic).count();
        let mut spare = count.saturating_sub(required);
        let mut out = Vec::new();
        let mut slots = Vec::new();
        for (i, p) in params.iter().enumerate().filter(|(_, p)| place(p)) {
            if p.variadic {
                break;
            }
            if p.default.is_some() {
                if spare == 0 {
                    continue;
                }
                spare -= 1;
            }
            slots.push(i);
        }
        let mut at = 0;
        let mut splat = false;
        for (i, arg) in args.iter().enumerate() {
            match arg.name.as_deref() {
                None if !splat => {
                    if let Some(slot) = slots.get(at) {
                        out.push((i, *slot));
                    }
                    at += 1;
                }
                Some("*") => splat = true,
                Some("&") => {
                    if let Some(b) = params.iter().position(|p| p.name.starts_with('&')) {
                        out.push((i, b));
                    }
                }
                Some(name) => {
                    if let Some(k) = params.iter().position(|p| *p.name == *name) {
                        out.push((i, k));
                    }
                }
                None => {}
            }
        }
        out
    }

    /// Can a value of type `have` never be a `want`?
    fn rb_clash(&self, want: &Ty, have: &Ty) -> bool {
        match (want, have) {
            (Ty::Or(parts), have) => parts.iter().all(|p| self.rb_clash(p, have)),
            (want, Ty::Or(parts)) => parts.iter().all(|p| self.rb_clash(want, p)),
            (Ty::Null, Ty::Null) => false,
            (Ty::Unknown(_) | Ty::Var(_) | Ty::Lib(_) | Ty::LibObj(_) | Ty::Callable(..), _) => false,
            (_, Ty::Unknown(_) | Ty::Var(_) | Ty::Lib(_) | Ty::LibObj(_)) => false,
            _ => match (self.rb_shape(want), self.rb_shape(have)) {
                (Some((a, _, false)), Some((b, _, false))) => {
                    // `true` and `false` are one type here.
                    a != b
                        && !self.line(b).classes.iter().any(|(c, _)| *c == a)
                        && !self.line(a).classes.iter().any(|(c, _)| *c == b)
                }
                (Some((_, _, a)), Some((_, _, b))) => a != b,
                _ => false,
            },
        }
    }

    fn rb_pick(&self, u: u32, ids: &[Id], args: &[Arg]) -> Id {
        if ids.len() == 1 {
            return ids[0];
        }
        let block = args.iter().any(|a| a.name.as_deref() == Some("&"));
        let splat = args.iter().any(|a| a.name.as_deref() == Some("*"));
        let mut best = (0, ids[0]);
        for id in ids {
            let params = &self.p.function(*id).params;
            let takes = params.iter().find(|p| p.name.starts_with('&'));
            let mut score = 1;
            score += match (block, takes.map(|p| &*p.name)) {
                (true, Some(_)) | (false, None | Some("&?")) => 8,
                _ => 0,
            };
            let place = |p: &&ParamDecl| !p.name.ends_with(':') && !p.name.starts_with('&') && !p.keywords;
            let keyed = params.iter().any(|p| p.name.ends_with(':') || p.keywords);
            let words = args.iter().any(|a| a.name.as_ref().is_some_and(|n| n.ends_with(':')));
            let count = args.iter().filter(|a| a.name.is_none()).count() + usize::from(words && !keyed);
            let least = params.iter().filter(place).filter(|p| p.default.is_none() && !p.variadic).count();
            let most = if params.iter().any(|p| p.variadic) { usize::MAX } else { params.iter().filter(place).count() };
            if splat || (least..=most).contains(&count) {
                score += 4;
                let clash = self.rb_filled(*id, args).into_iter().any(|(a, p)| {
                    args[a].name.is_none()
                        && params[p].ty.as_ref().is_some_and(|ty| self.rb_clash(&self.eval(id.unit, ty), &self.eval(u, &args[a].value)))
                });
                score += u32::from(!clash) * 2;
            }
            if score > best.0 {
                best = (score, *id);
            }
        }
        best.1
    }

    /// Type variables of `ty` that the arguments settle.
    fn rb_settled(&self, u: u32, ty: Ty, f: Id, receiver: Option<&Ty>, args: &[Arg], block: bool) -> Ty {
        let mut free = Vec::new();
        collect_vars(&ty, &mut free);
        if free.is_empty() {
            return ty;
        }
        let mut found: Vec<Option<Ty>> = vec![None; free.len()];
        let params = &self.p.function(f).params;
        for (a, p) in self.rb_filled(f, args) {
            let Some(want) = &params[p].ty else { continue };
            let is_block = params[p].name.starts_with('&');
            if is_block && !block {
                continue;
            }
            let want = self.rb_bound(&self.eval(f.unit, want), f, receiver);
            let mut inside = Vec::new();
            collect_vars(&want, &mut inside);
            if !inside.iter().any(|v| free.contains(v)) {
                continue;
            }
            match (&args[a].value, &want) {
                // `map(&:name)`
                (Ex::Symbol(name), Ty::Callable(given, ret)) if is_block => {
                    if let Some(first) = given.first() {
                        let known: Vec<Ty> = found.iter().map(|t| t.clone().unwrap_or(Ty::Unknown(Why::Parameter))).collect();
                        let first = subst(first, &free, &known);
                        let ty = self.rb_send(u, &first, name, &[]);
                        self.unify(u, ret, &ty, &free, &mut found);
                    }
                }
                (value, _) => self.unify(u, &want, &self.eval(u, value), &free, &mut found),
            }
        }
        let found: Vec<Ty> = found.into_iter().map(|t| t.unwrap_or(Ty::Unknown(Why::Parameter))).collect();
        subst(&ty, &free, &found)
    }

    // Results.

    /// The value of `of.name(args)`.
    fn rb_send(&self, u: u32, of: &Ty, name: &str, args: &[Arg]) -> Ty {
        // `Model.where(…)` is a relation of the model, even when nothing describes it.
        if name == "where" {
            if let Ty::Class(id) = of {
                if self.rb_model(*id) && !self.rb_defined_on(u, *id, name) {
                    return match self.rb().named("ActiveRecord.Relation") {
                        Some(rel) => Ty::Obj(rel, vec![Ty::Obj(*id, Arc::new([]))].into()),
                        None => match self.rb().full.get(id) {
                            Some(full) => Ty::LibObj(format!("ActiveRecord.Relation[{full}]").into()),
                            None => Ty::Unknown(Why::Member),
                        },
                    };
                }
            }
            if let Ty::Obj(id, args) = of {
                if self.rb().full.get(id).is_some_and(|n| &**n == "ActiveRecord.Relation") {
                    if let Some(Ty::Obj(model, _)) = args.first() {
                        if self.rb_model(*model) && !self.rb_defined_on(u, *model, name) {
                            return of.clone();
                        }
                    }
                }
            }
        }
        if let Some(model) = self.rb_relation_model(of) {
            if self.rb_model(model) {
                if name == "where" && !self.rb_defined_on(u, model, name) {
                    return of.clone();
                }
                if MODELS.contains(&name) {
                    return if self.rb_defined_on(u, model, name) {
                        self.rb_send(u, &Ty::Class(model), name, args)
                    } else {
                        Ty::Obj(model, Arc::new([]))
                    };
                }
            }
        }
        let member = self.rb_member(u, of, name);
        if matches!(&member, Ty::Fn(ids, _) if *self.p.function(ids[0]).name == *FIXTURE) {
            if let Some(model) = self.rb_fixture(name) {
                let one = Ty::Obj(model, Arc::new([]));
                return if args.len() == 1 { one } else { Ty::Seq(Op::ListOf, vec![one].into()) };
            }
        }
        let ty = self.rb_called(u, &member, args);
        match ty {
            Ty::Unknown(_) | Ty::Or(_) if ty_unknown(&ty) => match conversion(name) {
                Some(class) => self.rb_native(class),
                None => ty,
            },
            ty => ty,
        }
    }

    fn rb_built(&self, u: u32, id: Id, args: &[Arg]) -> Ty {
        let name = self.rb().full.get(&id).map_or("", |n| &**n);
        match name {
            "Array" => {
                // `Array.new(3) { … }`, `Array.new(3, x)`
                let item = args.iter().rev().find(|a| a.name.as_deref() == Some("&")).map(|b| self.rb_result(u, &self.eval(u, &b.value)));
                let item = item.or_else(|| args.get(1).map(|a| self.eval(u, &a.value)));
                return Ty::Seq(Op::ListOf, vec![item.unwrap_or(Ty::Unknown(Why::Expression))].into());
            }
            "Hash" => return self.rb_native("Hash"),
            _ => {}
        }
        let vars = self.vars(id);
        if vars.is_empty() {
            return Ty::Obj(id, Arc::new([]));
        }
        let own: Arc<[Ty]> = vars.iter().cloned().map(Ty::Var).collect();
        let ty = Ty::Obj(id, own);
        match self.rb_object(u, id, "initialize", &ty, None) {
            Ty::Fn(ids, _) => {
                let f = self.rb_pick(u, &ids, args);
                self.rb_settled(u, ty, f, None, args, true)
            }
            _ => Ty::Obj(id, Arc::new([])),
        }
    }

    /// What a function held as a value gives.
    fn rb_result(&self, u: u32, held: &Ty) -> Ty {
        match held {
            Ty::Fn(ids, None) => self.returned(ids[0]),
            Ty::Fn(..) => self.rb_called(u, held, &[]),
            Ty::Callable(_, ret) => (**ret).clone(),
            _ => Ty::Unknown(Why::Value),
        }
    }

    fn rb_called(&self, u: u32, callee: &Ty, args: &[Arg]) -> Ty {
        match callee {
            Ty::Class(id) => self.rb_built(u, *id, args),
            Ty::Fn(ids, receiver) => {
                let f = self.rb_pick(u, ids, args);
                let decl = self.p.function(f);
                let receiver = receiver.as_deref();
                if self.rb_library(f) {
                    if let Some(ty) = self.rb_known(u, &decl.name, receiver, args) {
                        return ty;
                    }
                }
                let ty = self.returned(f);
                let ty = match (&ty, receiver) {
                    // A reader the library does not type, of a field the project writes.
                    (Ty::Unknown(_), Some(of @ Ty::Obj(..))) if self.rb_library(f) && decl.params.is_empty() => {
                        match self.rb_ivar(u, of, &format!("@{}", decl.name)) {
                            Ty::Unknown(_) => ty,
                            held => held,
                        }
                    }
                    // A reader of the module or the base, of a field the class asked writes itself.
                    (_, Some(of @ Ty::Obj(..))) if !self.rb_library(f) => match &decl.ret {
                        Ex::Member(this, field) if matches!(**this, Ex::This(_)) && field.starts_with('@') => {
                            match self.rb_ivar(u, of, field) {
                                Ty::Unknown(_) | Ty::Null => ty,
                                held => held,
                            }
                        }
                        _ => ty,
                    },
                    _ => ty,
                };
                if matches!(ty, Ty::Unknown(_)) {
                    if let Some(above) = self.rb_overridden(f, receiver) {
                        let held = Ty::Fn(Arc::new([above]), receiver.cloned().map(Arc::new));
                        return self.rb_called(u, &held, args);
                    }
                }
                let ty = self.rb_bound(&ty, f, receiver);
                // `new` and `self` give the class that was asked, not the one that wrote it.
                if let (Some(receiver), Some(owner)) = (receiver, self.p.owners.get(&f)) {
                    if let (Ty::Obj(c, _), Some((asked, args, own))) = (&ty, self.rb_shape(receiver)) {
                        if c == owner && asked != *owner && gives_self(&decl.ret) {
                            return if own { Ty::Obj(asked, Arc::new([])) } else { Ty::Obj(asked, args) };
                        }
                    }
                    if matches!((&ty, &decl.ret), (Ty::Class(_), Ex::This(_))) {
                        return receiver.clone();
                    }
                }
                self.rb_settled(u, ty, f, receiver, args, true)
            }
            Ty::Lib(name) => {
                // `Foo.new` of an unknown library is still a `Foo`.
                match name.strip_suffix(".new") {
                    Some(class) => Ty::LibObj(class.into()),
                    None => Ty::Unknown(Why::LibraryResult),
                }
            }
            Ty::Or(parts) => join(parts.iter().filter(|t| **t != Ty::Null).map(|t| self.rb_called(u, t, args)).collect()),
            Ty::Unknown(why) => Ty::Unknown(*why),
            _ => Ty::Unknown(Why::Value),
        }
    }

    /// Library methods whose result no signature can say.
    fn rb_known(&self, u: u32, name: &str, receiver: Option<&Ty>, args: &[Arg]) -> Option<Ty> {
        let receiver = receiver?;
        match name {
            "class" => match self.rb_shape(receiver) {
                Some((id, _, false)) => Some(Ty::Class(id)),
                _ => None,
            },
            "send" | "public_send" | "__send__" | "try" | "try!" => match &args.first()?.value {
                Ex::Symbol(method) => Some(self.rb_send(u, receiver, method, &args[1..])),
                _ => Some(Ty::Unknown(Why::Value)),
            },
            "method" => match (&args.first()?.value, receiver) {
                (Ex::Symbol(method), _) => match self.rb_member(u, receiver, method) {
                    f @ Ty::Fn(..) => Some(f),
                    _ => None,
                },
                _ => None,
            },
            "call" | "()" | "yield" | "===" | "[]" if matches!(receiver, Ty::Fn(..) | Ty::Callable(..)) => {
                Some(self.rb_result(u, receiver))
            }
            "lambda" | "proc" => args.last().map(|a| self.eval(u, &a.value)),
            "create" | "build" | "build_stubbed" | "create_list" | "build_list" | "create_pair" => {
                let Ex::Symbol(factory) = &args.first()?.value else { return None };
                let of = match self.rb_exact(u, &format!("factory {factory}"))? {
                    Ty::Class(id) => Ty::Obj(id, Arc::new([])),
                    _ => return None,
                };
                let many = name.ends_with("list") || name.ends_with("pair");
                Some(if many { Ty::Seq(Op::ListOf, vec![of].into()) } else { of })
            }
            "allocate" => match receiver {
                Ty::Class(id) => Some(Ty::Obj(*id, Arc::new([]))),
                _ => None,
            },
            _ => None,
        }
    }

    fn rb_param(&self, id: Id, i: u16) -> Ty {
        let decl = self.p.function(id);
        let Some(param) = decl.params.get(i as usize) else { return Ty::Unknown(Why::Parameter) };
        if param.keywords {
            return Ty::Seq(Op::MapOf, vec![self.rb_native("Symbol"), Ty::Unknown(Why::Parameter)].into());
        }
        if param.variadic {
            return Ty::Seq(Op::ListOf, vec![Ty::Unknown(Why::Parameter)].into());
        }
        if let Some(ty) = &param.ty {
            return self.eval(id.unit, ty);
        }
        if param.name.starts_with('&') {
            return Ty::Callable(Arc::new([]), Arc::new(Ty::Unknown(Why::Parameter)));
        }
        if matches!(decl.owner, Owner::Inside(_)) {
            return self.rb_block_param(id, i).unwrap_or(Ty::Unknown(Why::Parameter));
        }
        let default = param.default.as_ref().map(|d| self.eval(id.unit, d));
        if let Some(seen) = self.p.observed.get(&(id, i)) {
            if !matches!(seen, Ty::Unknown(_)) {
                self.guess.set(true);
                return match default {
                    Some(d) if !matches!(d, Ty::Null | Ty::Unknown(_)) => join(vec![seen.clone(), d]),
                    _ => seen.clone(),
                };
            }
        }
        match default {
            Some(ty @ (Ty::Obj(..) | Ty::LibObj(_) | Ty::Seq(..) | Ty::Class(_))) => {
                self.guess.set(true);
                ty
            }
            // Nobody was seen writing this field.
            _ if param.default == Some(Ex::Lit(Op::Undefined)) => Ty::Null,
            _ => Ty::Unknown(Why::Parameter),
        }
    }

    fn rb_block_param(&self, block: Id, i: u16) -> Option<Ty> {
        let (f, receiver, site) = self.rb_given_to(block)?;
        self.rb_handed_by(block, i, f, receiver.as_deref(), (block.unit, site), 0)
    }

    /// Parameter `i` of the block given to `f`: as `f` says, or who it passes the
    /// block on to, or what it overrides.
    fn rb_handed_by(&self, block: Id, i: u16, f: Id, receiver: Option<&Ty>, site: (u32, &CallSite), deep: u8) -> Option<Ty> {
        if let known @ Some(Ty::Obj(..) | Ty::Class(_) | Ty::Seq(..) | Ty::Tuple(_) | Ty::Or(_) | Ty::LibObj(_) | Ty::Fn(..)) =
            self.rb_handed(block, i, f, receiver, site)
        {
            return known;
        }
        if deep > 5 {
            return None;
        }
        if let Some((g, receiver, site)) = self.rb_passed_on(f) {
            if let Some(ty) = self.rb_handed_by(block, i, g, receiver.as_deref(), (f.unit, site), deep + 1) {
                return Some(ty);
            }
        }
        self.rb_handed_by(block, i, self.rb_overridden(f, receiver)?, receiver, site, deep + 1)
    }

    /// `def a(&b) = c(&b)`: the call that gets the block of `f`.
    fn rb_passed_on(&self, f: Id) -> Option<(Id, Option<Arc<Ty>>, &CallSite)> {
        let unit = &self.p.units[f.unit as usize];
        let known = self.ruby.passed.borrow().get(&f.unit).map(|m| m.get(&f.item).copied());
        let call = known.unwrap_or_else(|| {
            let mut all = HashMap::new();
            for (c, site) in unit.calls.iter().enumerate() {
                for arg in site.args.iter().filter(|a| a.name.as_deref() == Some("&")) {
                    if let Ex::Param(g, i) = &arg.value {
                        if unit.functions[*g as usize].params.get(*i as usize).is_some_and(|p| p.name.starts_with('&')) {
                            all.entry(*g).or_insert(c as u32);
                        }
                    }
                }
            }
            let call = all.get(&f.item).copied();
            self.ruby.passed.borrow_mut().insert(f.unit, all);
            call
        })?;
        let site = &unit.calls[call as usize];
        match self.eval(f.unit, &site.callee) {
            Ty::Fn(ids, receiver) => Some((self.rb_pick(f.unit, &ids, &site.args), receiver, site)),
            _ => None,
        }
    }

    /// Parameter `i` of the block when `f` calls it.
    fn rb_handed(&self, block: Id, i: u16, f: Id, receiver: Option<&Ty>, (u, site): (u32, &CallSite)) -> Option<Ty> {
        let want = self.p.function(f).params.iter().find(|p| p.name.starts_with('&'))?;
        let ty = self.eval(f.unit, want.ty.as_ref()?);
        let ty = self.rb_bound(&ty, f, receiver);
        let Ty::Callable(given, _) = &ty else { return None };
        let params = &self.p.function(block).params;
        let count = params.iter().filter(|p| !p.name.starts_with('&') && !p.name.ends_with(':')).count();
        let out = match given.as_ref() {
            // One pair for two parameters is unpacked.
            [Ty::Tuple(parts)] if count > 1 => parts.get(i as usize).cloned(),
            [Ty::Seq(Op::ListOf, item)] if count > 1 => item.first().cloned(),
            many => many.get(i as usize).cloned(),
        }?;
        Some(self.rb_settled(u, out, f, receiver, &site.args, false))
    }

    /// What an expression is worth does not depend on who asks: a bare call in it has no receiver,
    /// even when it is read on the way to a method that was called on one.
    pub(super) fn rb_value(&self, u: u32, ex: &Ex) -> Option<Ty> {
        let was = self.ruby.explicit.replace(false);
        let out = self.rb_worth(u, ex);
        self.ruby.explicit.set(was);
        out
    }

    fn rb_worth(&self, u: u32, ex: &Ex) -> Option<Ty> {
        // Only links that live as long as the project: those made on the way are never these.
        if !matches!(ex, Ex::Member(..) | Ex::Call(..)) {
            return self.rb_fresh(u, ex);
        }
        let key: *const Ex = ex;
        if let Some((ty, guess, basis)) = self.ruby.done.borrow().get(&key) {
            self.guess.set(self.guess.get() | guess);
            self.rb_rests_on(*basis);
            return Some(ty.clone());
        }
        let (guess, basis, cut) = (self.guess.replace(false), self.ruby.basis.replace(Basis::Written), self.ruby.cut.get());
        let ty = self.rb_fresh(u, ex)?;
        if self.ruby.cut.get() == cut {
            let found = (ty.clone(), self.guess.get(), self.ruby.basis.get());
            self.ruby.done.borrow_mut().insert(key, found);
        }
        self.guess.set(self.guess.get() | guess);
        self.rb_rests_on(basis);
        Some(ty)
    }

    fn rb_rests_on(&self, basis: Basis) {
        self.ruby.basis.set(self.ruby.basis.get().max(basis));
    }

    /// Who gets `name`. A bare `should` is of the example, whatever block it is in.
    fn rb_receiver(&self, u: u32, of: &Ex, name: &str) -> Ty {
        match self.eval(u, of) {
            Ty::Unknown(why) if matches!(of, Ex::This(_)) && matches!(name, "should" | "should_not") => {
                let group = self.rb().named("RSpec.Core.ExampleGroup");
                group.map_or(Ty::Unknown(why), |g| Ty::Obj(g, Arc::new([])))
            }
            ty => ty,
        }
    }

    fn rb_fresh(&self, u: u32, ex: &Ex) -> Option<Ty> {
        Some(match ex {
            Ex::Lit(op) => match op {
                Op::Null | Op::Undefined => Ty::Null,
                Op::Int => self.rb_native("Integer"),
                Op::Float => self.rb_native("Float"),
                Op::Bool => self.rb_native("TrueClass"),
                Op::Symbol => self.rb_native("Symbol"),
                Op::Regex => self.rb_native("Regexp"),
                _ => self.rb_native("String"),
            },
            // Who runs this file, if that library is there.
            Ex::Unwrap(who) if matches!(**who, Ex::Inst(..)) => match self.eval(u, who) {
                Ty::Lib(_) | Ty::LibObj(_) => self.rb_native("Object"),
                ty => ty,
            },
            Ex::Symbol(_) => self.rb_native("Symbol"),
            Ex::Class(c) => Ty::Class(self.rb().canon(Id { unit: u, item: *c })),
            Ex::This(f) => self.rb_this(u, *f),
            Ex::Param(f, i) => {
                let id = Id { unit: u, item: *f };
                match self.rb_param(id, *i) {
                    Ty::Unknown(why) => self.rb_shaped(u, (id, *i)).unwrap_or(Ty::Unknown(why)),
                    ty => ty,
                }
            }
            Ex::Within(from, name, _) => self.rb_constant(u, *from, name),
            Ex::Member(of, name) => match &**of {
                Ex::Super(f) => self.rb_super(u, *f, name),
                of => {
                    let receiver = self.rb_receiver(u, of, name);
                    match (self.rb_explicit(Self::rb_written(of), || self.rb_member(u, &receiver, name)), of) {
                    // A block in the body of a class of a gem we do not have: it may run on anything.
                    (Ty::Lib(n), Ex::This(f))
                        if !n.starts_with("RSpec.")
                            && matches!(self.p.function(Id { unit: u, item: *f }).owner, Owner::Inside(_)) =>
                    {
                        Ty::Unknown(Why::Mixed)
                    }
                    (ty, _) => ty,
                    }
                }
            },
            Ex::Call(callee, args, _) => match &**callee {
                Ex::Member(of, name) if !matches!(**of, Ex::Super(_)) => {
                    let receiver = self.rb_receiver(u, of, name);
                    self.rb_explicit(Self::rb_written(of), || self.rb_send(u, &receiver, name, args))
                }
                _ => {
                    let callee = self.eval(u, callee);
                    self.rb_called(u, &callee, args)
                }
            },
            Ex::Index(of, at) => {
                let of = self.eval(u, of);
                self.rb_indexed(u, &of, *at)
            }
            _ => return None,
        })
    }

    fn rb_indexed(&self, u: u32, of: &Ty, at: Option<u16>) -> Ty {
        match of {
            Ty::Tuple(_) | Ty::Seq(..) => self.indexed(u, of, at),
            Ty::Or(parts) => {
                join(parts.iter().filter(|t| **t != Ty::Null).map(|t| self.rb_indexed(u, t, at)).collect())
            }
            _ => self.rb_send(u, of, "[]", &[Arg { name: None, value: Ex::Lit(Op::Int) }]),
        }
    }

    // Answers.

    fn rb_target(&self, u: u32, ty: &Ty, args: &[Arg]) -> Target {
        match ty {
            Ty::Fn(ids, _) => Target::Function(self.rb_pick(u, ids, args)),
            Ty::Class(id) => {
                if let Ty::Fn(ids, _) = self.rb_object(u, *id, "initialize", ty, None) {
                    let f = self.rb_pick(u, &ids, args);
                    // Nobody wrote the constructor of a `Struct`.
                    let written = self.p.function(f).node != self.p.class(*id).node;
                    if written && (!self.rb_library(f) || self.rb_library(*id)) {
                        return Target::Function(f);
                    }
                }
                Target::Class(*id)
            }
            Ty::Lib(name) => Target::Library(name.clone()),
            Ty::Or(parts) => {
                let mut out = Vec::new();
                for part in parts.iter().filter(|t| **t != Ty::Null) {
                    match self.rb_target(u, part, args) {
                        Target::OneOf(more) => out.extend(more),
                        Target::Unknown(_) => return Target::Unknown(Why::Mixed),
                        one if !out.contains(&one) => out.push(one),
                        _ => {}
                    }
                }
                match out.len() {
                    0 => Target::Unknown(Why::Expression),
                    1 => out.remove(0),
                    _ => Target::OneOf(out),
                }
            }
            Ty::Unknown(why) => Target::Unknown(*why),
            _ => Target::Unknown(Why::Value),
        }
    }

    /// `send(:m)`, `obj.try(:m)`, `method(:m).call`: the symbol names the
    /// method called, unsure, since it is written rather than said.
    /// The number is how many leading arguments name it instead of filling it.
    fn rb_via(&self, u: u32, site: &CallSite) -> Option<(Target, usize)> {
        let named = |args: &[Arg]| match args.first().map(|a| &a.value) {
            Some(Ex::Symbol(method)) => Some(method.clone()),
            _ => None,
        };
        let (receiver, method, skip) = match &site.callee {
            Ex::Member(of, name) if matches!(&**name, "send" | "public_send" | "__send__" | "try" | "try!") => (self.rb_receiver(u, of, name), named(&site.args)?, 1),
            Ex::Member(of, name) if &**name == "call" => {
                let Ex::Call(inner, args, _) = &**of else { return None };
                let Ex::Member(recv, what) = &**inner else { return None };
                if &**what != "method" {
                    return None;
                }
                (self.rb_receiver(u, recv, what), named(args)?, 0)
            }
            _ => return None,
        };
        let ty = self.rb_member(u, &receiver, &method);
        let target = self.rb_target(u, &ty, &site.args[skip..]);
        let ours = |t: &Target| match t {
            Target::Function(f) => !self.rb_library(*f),
            Target::OneOf(many) => many.iter().any(|t| matches!(t, Target::Function(f) if !self.rb_library(*f))),
            _ => false,
        };
        if ours(&target) {
            return Some((target, skip));
        }
        match receiver {
            Ty::Unknown(_) => self.p.only_named(&method).filter(|f| !self.rb_library(*f)).map(|f| (Target::Function(f), skip)),
            _ => None,
        }
    }

    pub(super) fn rb_answer(&self, u: u32, site: &CallSite, seen: &mut Vec<(Id, u16, Ty)>) -> Answer {
        self.guess.set(false);
        self.ruby.basis.set(Basis::Written);
        let ty = self.eval(u, &site.callee);
        let mut target = self.rb_target(u, &ty, &site.args);
        let mut skip = 0;
        if let Some((found, n)) = self.rb_via(u, site) {
            target = found;
            skip = n;
            self.guess.set(true);
        }
        let basis = self.ruby.basis.get();
        let observed = self.guess.get();
        let functions: Vec<Id> = match &target {
            Target::Function(f) => vec![*f],
            Target::Class(c) => match self.rb_object(u, *c, "initialize", &ty, None) {
                Ty::Fn(ids, _) => vec![ids[0]],
                _ => vec![],
            },
            _ => vec![],
        };
        for f in functions.into_iter().filter(|f| !self.rb_library(*f)) {
            let params = &self.p.function(f).params;
            for (a, p) in self.rb_filled(f, &site.args[skip..]) {
                if params[p].ty.is_none() && !params[p].variadic && !params[p].name.starts_with('&') {
                    seen.push((f, p as u16, self.eval(u, &site.args[a + skip].value)));
                }
            }
        }
        let likely = match (&target, &site.callee) {
            (Target::Unknown(_), Ex::Member(_, name)) => self.p.only_named(name),
            _ => None,
        };
        Answer { observed, likely, basis, ..Answer::from(target) }
    }
}

fn ty_unknown(ty: &Ty) -> bool {
    match ty {
        Ty::Unknown(_) => true,
        Ty::Or(parts) => parts.iter().any(ty_unknown),
        _ => false,
    }
}

/// `self`, `new(…)`, `self.class.new(…)`
fn gives_self(ret: &Ex) -> bool {
    match ret {
        Ex::This(_) => true,
        Ex::Call(callee, _, _) => match &**callee {
            Ex::Member(of, name) => match (&**of, &**name) {
                (Ex::This(_), "new" | "class" | "allocate") => true,
                (of @ Ex::Call(..), "new") => gives_self(of),
                (of, "tap" | "freeze" | "dup" | "clone") => gives_self(of),
                _ => false,
            },
            _ => false,
        },
        _ => false,
    }
}
