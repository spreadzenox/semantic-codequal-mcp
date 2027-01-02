//! Every declaration of the Swift of a project and of its libraries, by name.
use super::form::*;
use crate::link::Id;
use crate::unit::{Name, Owner, Unit};
use sci_uast::{flag, Op};
use std::collections::{HashMap, HashSet};

/// What every file sees without asking.
pub const STANDARD: [&str; 3] = ["Swift", "_Concurrency", "_StringProcessing"];

#[derive(Clone, Copy)]
pub struct Field {
    pub unit: u32,
    pub var: u32,
    pub fixed: bool,
    /// The declaration or the extension it stands in.
    pub body: Id,
}

#[derive(Default)]
pub struct World {
    /// Types that no other one holds.
    pub types: HashMap<Name, Vec<Id>>,
    pub nested: HashMap<Id, HashMap<Name, Id>>,
    /// The extensions of a type, its own declaration first.
    pub bodies: HashMap<Id, Vec<Id>>,
    /// The type that an extension adds to.
    pub keys: HashMap<Id, Id>,
    pub methods: HashMap<Id, HashMap<Name, Vec<Id>>>,
    pub fields: HashMap<Id, HashMap<Name, Vec<Field>>>,
    /// Functions, and variables, outside any type.
    pub tops: HashMap<Name, Vec<Id>>,
    pub values: HashMap<Name, Vec<(u32, u32)>>,
    /// `T: P`, `T.E == Int`: unit and position.
    pub bounds: HashMap<Name, Vec<(u32, u32)>>,
    /// A name that only the `where` of an extension mentions: that extension, and
    /// the name it has around.
    pub held: HashMap<Name, (Id, Name)>,
    /// The same for a function: unit and position.
    pub lent: HashMap<Name, (u32, u32)>,
    pub modules: HashSet<Name>,
    /// Types that nobody describes and somebody extends.
    strangers: HashMap<Name, Id>,
}

pub fn file(unit: &Unit) -> Option<&File> {
    unit.swift.as_deref()
}

impl World {
    pub fn new(units: &[Unit]) -> Self {
        let mut w = World::default();
        let all = || units.iter().enumerate().filter_map(|(u, unit)| Some((u as u32, unit, file(unit)?)));
        for (u, unit, file) in all() {
            w.modules.insert(file.module.clone());
            w.declared(u, unit, file);
        }
        w.extended(units, &all().map(|(u, ..)| u).collect::<Vec<_>>());
        for (u, unit, file) in all() {
            w.members(u, unit, file);
        }
        w
    }

    fn declared(&mut self, u: u32, unit: &Unit, file: &File) {
        let near: HashSet<u32> = file.scopes.iter().flat_map(|s| s.near.iter().map(|n| n.1)).collect();
        for (i, class) in unit.classes.iter().enumerate() {
            let id = Id { unit: u, item: i as u32 };
            for (own, base) in &file.classes[i].held {
                self.held.insert(own.clone(), (id, base.clone()));
            }
            if class.op == Op::Impl {
                continue;
            }
            self.keys.insert(id, id);
            self.bodies.entry(id).or_default().push(id);
            match class.outer {
                Some(outer) if unit.classes[outer as usize].op != Op::Impl => {
                    self.nested.entry(Id { unit: u, item: outer }).or_default().entry(class.name.clone()).or_insert(id);
                }
                None if !near.contains(&id.item) => self.types.entry(class.name.clone()).or_default().push(id),
                _ => {}
            }
        }
        for (i, bound) in file.bounds.iter().enumerate() {
            self.bounds.entry(bound.name.clone()).or_default().push((u, i as u32));
        }
        for (i, (own, _)) in file.held.iter().enumerate() {
            self.lent.insert(own.clone(), (u, i as u32));
        }
        for (name, var) in &file.tops {
            self.values.entry(name.clone()).or_default().push((u, *var));
        }
    }

    /// Gives each extension its type; one may hold the type that another extends.
    fn extended(&mut self, units: &[Unit], order: &[u32]) {
        let mut left: Vec<Id> = Vec::new();
        for u in order {
            let classes = units[*u as usize].classes.iter().enumerate();
            left.extend(classes.filter(|(_, c)| c.op == Op::Impl).map(|(i, _)| Id { unit: *u, item: i as u32 }));
        }
        loop {
            let before = left.len();
            let mut found = Vec::new();
            left.retain(|id| match self.key_of(units, *id) {
                Some(key) => {
                    found.push((*id, key));
                    false
                }
                None => true,
            });
            for (id, key) in found {
                self.extend(units, id, key);
            }
            if left.is_empty() || left.len() == before {
                break;
            }
        }
        for id in left {
            let name = units[id.unit as usize].classes[id.item as usize].name.clone();
            let key = *self.strangers.entry(name).or_insert(id);
            self.extend(units, id, key);
        }
    }

    fn extend(&mut self, units: &[Unit], id: Id, key: Id) {
        self.keys.insert(id, key);
        self.bodies.entry(key).or_default().push(id);
        for (i, class) in units[id.unit as usize].classes.iter().enumerate() {
            if class.outer == Some(id.item) && class.op != Op::Impl {
                self.nested.entry(key).or_default().entry(class.name.clone()).or_insert(Id { unit: id.unit, item: i as u32 });
            }
        }
    }

    fn key_of(&self, units: &[Unit], id: Id) -> Option<Id> {
        self.named(units, id.unit, &file(&units[id.unit as usize])?.classes[id.item as usize].of, 0)
    }

    /// The declaration behind a written name, whatever its arguments.
    fn named(&self, units: &[Unit], u: u32, ty: &Type, depth: u32) -> Option<Id> {
        let Type::Named(scope, parts) = ty else { return None };
        let file = file(&units[u as usize])?;
        let (first, mut rest) = parts.split_first()?;
        let mut at = *scope;
        let mut id = None;
        while let (None, Some(s)) = (id, file.scopes.get(at as usize)) {
            if let Place::Class(c) = s.place {
                let key = self.keys.get(&Id { unit: u, item: c });
                id = key.and_then(|k| self.nested.get(k)?.get(&first.0)).copied();
            }
            at = s.up;
        }
        let mut id = match id.or_else(|| self.top(units, u, &first.0)) {
            Some(id) => id,
            // `Swift.Array`
            None if self.modules.contains(&first.0) && !rest.is_empty() => {
                let next;
                (next, rest) = rest.split_first()?;
                self.within(units, &first.0, &next.0)?
            }
            None => return None,
        };
        let through = |id: Id| -> Option<Id> {
            let class = &units[id.unit as usize].classes[id.item as usize];
            if class.op != Op::Alias || depth > 8 {
                return Some(id);
            }
            self.named(units, id.unit, &self::file(&units[id.unit as usize])?.classes[id.item as usize].alias, depth + 1)
        };
        id = through(id)?;
        for part in rest {
            id = through(*self.nested.get(&id)?.get(&part.0)?)?;
        }
        Some(id)
    }

    /// `A.B`, where `A` is a module.
    pub fn within(&self, units: &[Unit], module: &Name, name: &Name) -> Option<Id> {
        let all = self.types.get(name)?;
        all.iter().find(|id| file(&units[id.unit as usize]).is_some_and(|f| f.module == *module)).copied()
    }

    /// How far a declaration of unit `v` is from unit `u`: the nearer hides the others.
    pub fn distance(units: &[Unit], u: u32, v: u32) -> u32 {
        let (Some(from), Some(to)) = (file(&units[u as usize]), file(&units[v as usize])) else { return 9 };
        let library = |u: u32| units[u as usize].library;
        match () {
            _ if u == v => 0,
            _ if from.module == to.module && library(u) == library(v) => 1,
            _ if from.imports.contains(&to.module) => 2,
            _ if STANDARD.contains(&&*to.module) => 3,
            _ if !library(v) => 4,
            _ => 5,
        }
    }

    pub fn top(&self, units: &[Unit], u: u32, name: &Name) -> Option<Id> {
        let all = self.types.get(name).map_or(&[][..], |v| v);
        let best = all.iter().min_by_key(|id| (Self::distance(units, u, id.unit), **id));
        best.or_else(|| self.strangers.get(name)).copied()
    }

    fn members(&mut self, u: u32, unit: &Unit, file: &File) {
        for (i, class) in file.classes.iter().enumerate() {
            let body = Id { unit: u, item: i as u32 };
            let Some(key) = self.keys.get(&body).copied() else { continue };
            for (at, (name, _)) in unit.classes[i].fields.iter().enumerate() {
                let field = Field { unit: u, var: class.fields[at], fixed: class.fixed[at], body };
                self.fields.entry(key).or_default().entry(name.clone()).or_default().push(field);
            }
        }
        for (i, f) in unit.functions.iter().enumerate() {
            let id = Id { unit: u, item: i as u32 };
            // An operator is found by its sign, wherever it is declared.
            let sign = !f.name.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '$') && !f.name.is_empty();
            match f.owner {
                Owner::Class(c) => {
                    let Some(key) = self.keys.get(&Id { unit: u, item: c }).copied() else { continue };
                    self.methods.entry(key).or_default().entry(f.name.clone()).or_default().push(id);
                    if sign {
                        self.tops.entry(f.name.clone()).or_default().push(id);
                    }
                }
                _ if f.outer.is_none() && !f.name.is_empty() && f.flags & flag::LAMBDA == 0 => {
                    self.tops.entry(f.name.clone()).or_default().push(id);
                }
                _ => {}
            }
        }
    }
}
