//! The signatures of a gem nobody described, written from its sources: names,
//! parameters, what blocks receive, and the results we are sure of.
use super::*;
use std::fmt::Write;

impl Project {
    /// `.rbs` for the Ruby units that are not a library's.
    pub fn rbs(&self) -> String {
        let eval = Eval::new(self);
        let mut out = String::new();
        let mut order: Vec<Id> = Vec::new();
        for (u, unit) in self.units.iter().enumerate().filter(|(_, u)| u.lang == Lang::Ruby && !u.library) {
            for c in 0..unit.classes.len() {
                let id = self.ruby.canon(Id { unit: u as u32, item: c as u32 });
                if !order.contains(&id) && self.ruby.full.contains_key(&id) {
                    order.push(id);
                }
            }
            for f in 0..unit.functions.len() {
                if let Some(owner) = self.owners.get(&Id { unit: u as u32, item: f as u32 }) {
                    if !order.contains(owner) && self.ruby.full.contains_key(owner) {
                        order.push(*owner);
                    }
                }
            }
        }
        for id in order {
            eval.write_class(id, &mut out);
        }
        // `Output = Compat::Output`
        for (u, unit) in self.units.iter().enumerate().filter(|(_, u)| u.lang == Lang::Ruby && !u.library) {
            for (name, value) in unit.exports.iter().filter(|(n, _)| capital(n) && !self.ruby.classes.contains_key(n)) {
                let Ty::Class(id) = eval.eval(u as u32, value) else { continue };
                if let Some(full) = self.ruby.full.get(&id).filter(|f| *f != name) {
                    let word = if self.class(id).op == Op::Namespace { "module" } else { "class" };
                    let _ = writeln!(out, "{word} {} = {}", spelled(name), spelled(full));
                }
            }
        }
        out
    }
}

fn spelled(name: &str) -> String {
    format!("::{}", name.replace('.', "::"))
}

impl Eval<'_> {
    fn write_class(&self, id: Id, all: &mut String) {
        let full = &self.rb().full[&id];
        let mut text = String::new();
        let out = &mut text;
        if full.starts_with("Shared ") {
            return;
        }
        let class = self.p.class(id);
        let openings = &self.rb().openings[&id];
        let ours: Vec<Id> = openings.iter().copied().filter(|o| !self.rb_library(*o)).collect();
        let _ = write!(out, "{} {}", if class.op == Op::Namespace { "module" } else { "class" }, spelled(full));
        let new = ours.len() == openings.len();
        let base = ours.iter().filter(|_| new).flat_map(|o| self.p.class(*o).bases.iter().map(|b| (o.unit, b))).next();
        if let Some((u, base)) = base {
            match self.eval(u, base) {
                Ty::Class(b) | Ty::Obj(b, _) => {
                    if let Some(name) = self.rb().full.get(&b) {
                        let _ = write!(out, " < {}", spelled(name));
                    }
                }
                Ty::Lib(name) | Ty::LibObj(name) => {
                    let _ = write!(out, " < {}", spelled(&name));
                }
                _ => {}
            }
        }
        out.push('\n');
        let head = out.len();
        for part in &ours {
            for (how, ex) in &self.p.class(*part).mixed {
                let word = match how {
                    Mix::Include => "include",
                    Mix::Extend => "extend",
                    Mix::Prepend => "prepend",
                };
                if let Ty::Class(m) | Ty::Obj(m, _) = self.eval(part.unit, ex) {
                    if let Some(name) = self.rb().full.get(&m) {
                        let _ = writeln!(out, "  {word} {}", spelled(name));
                    }
                }
            }
        }
        for (table, prefix) in [(&self.rb().own, "self."), (&self.rb().objects, "")] {
            let Some(methods) = table.get(&id) else { continue };
            let mut methods: Vec<_> = methods.iter().collect();
            methods.sort();
            for (name, ids) in methods {
                // Already described: what people wrote is better.
                if let Some(f) = ids.last().filter(|_| !ids.iter().any(|f| self.rb_library(*f))) {
                    self.write_method(*f, prefix, name, out);
                }
            }
        }
        out.push_str("end\n\n");
        if text.len() > head + 5 || new {
            all.push_str(&text);
        }
    }

    fn write_method(&self, f: Id, prefix: &str, name: &str, out: &mut String) {
        let decl = self.p.function(f);
        if decl.flags & ALIAS != 0 {
            if let Ex::Symbol(old) = &decl.ret {
                let _ = writeln!(out, "  alias {prefix}{name} {prefix}{old}");
            }
            return;
        }
        let mut params = Vec::new();
        let mut block = String::new();
        for p in &decl.params {
            let optional = if p.default.is_some() { "?" } else { "" };
            if p.name.starts_with('&') {
                self.guess.set(false);
                let given = match p.ty.as_ref().map(|t| self.eval(f.unit, t)) {
                    Some(Ty::Callable(given, _)) => given.iter().map(|t| self.write_type(t)).collect::<Vec<_>>(),
                    _ => Vec::new(),
                };
                let this = match &p.default {
                    Some(Ex::This(g)) if *g == f.item => " [self: self]".to_owned(),
                    Some(ex) => match self.write_type(&self.eval(f.unit, ex)) {
                        ty if ty == "untyped" => String::new(),
                        ty => format!(" [self: {ty}]"),
                    },
                    None => String::new(),
                };
                let given = if self.guess.get() { vec!["untyped".to_owned(); given.len()] } else { given };
                block = format!(" ?{{ ({}){this} -> untyped }}", given.join(", "));
            } else if p.keywords {
                params.push("**untyped".to_owned());
            } else if p.variadic {
                params.push("*untyped".to_owned());
            } else if p.name.ends_with(':') {
                params.push(format!("{optional}{} untyped", p.name));
            } else {
                params.push(format!("{optional}untyped"));
            }
        }
        self.guess.set(false);
        // A setting nobody has set yet.
        let set = Name::from(format!("{name}="));
        let unset = self.p.owners.get(&f).is_some_and(|o| {
            [&self.rb().own, &self.rb().objects].iter().any(|t| t.get(o).is_some_and(|m| m.contains_key(&set)))
        });
        let ret = match &decl.ret {
            Ex::This(g) if *g == f.item => "self".to_owned(),
            ex if gives_self(ex) => "instance".to_owned(),
            _ => self.write_type(&self.returned(f)),
        };
        let ret = if self.guess.get() || name == "initialize" || (unset && ret == "nil") { "untyped" } else { &ret };
        let _ = writeln!(out, "  def {prefix}{name}: ({}){block} -> {ret}", params.join(", "));
    }

    fn write_type(&self, ty: &Ty) -> String {
        let list = |args: &[Ty]| args.iter().map(|t| self.write_type(t)).collect::<Vec<_>>();
        match ty {
            Ty::Null => "nil".into(),
            Ty::Class(id) => match self.rb().full.get(id) {
                Some(name) => format!("singleton({})", spelled(name)),
                None => "untyped".into(),
            },
            Ty::Obj(id, args) => match self.rb().full.get(id) {
                Some(name) if &**name == "TrueClass" => "bool".into(),
                Some(name) if self.vars(*id).is_empty() => spelled(name),
                Some(name) if args.len() == self.vars(*id).len() => format!("{}[{}]", spelled(name), list(args).join(", ")),
                Some(name) => format!("{}[{}]", spelled(name), vec!["untyped"; self.vars(*id).len()].join(", ")),
                None => "untyped".into(),
            },
            Ty::Seq(Op::MapOf, args) if args.len() == 2 => format!("::Hash[{}]", list(args).join(", ")),
            Ty::Seq(Op::ListOf, args) if args.len() == 1 => format!("::Array[{}]", list(args).join(", ")),
            Ty::Tuple(parts) => format!("[{}]", list(parts).join(", ")),
            Ty::Or(parts) if !ty_unknown(ty) => {
                let parts = list(parts);
                if parts.iter().any(|p| p == "untyped") {
                    "untyped".into()
                } else {
                    format!("({})", parts.join(" | "))
                }
            }
            Ty::Fn(_, None) | Ty::Callable(..) => "::Proc".into(),
            _ => "untyped".into(),
        }
    }
}
