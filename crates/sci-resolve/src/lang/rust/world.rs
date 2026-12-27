//! Every crate, module and declaration, and what a path stands for.
use super::expand;
use super::hir::{self, Path, What, NO};
use crate::unit::{Name, Unit};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, OnceLock, RwLock};

/// The hash of rustc: short keys, no attacker.
#[derive(Default)]
pub struct Quick(u64);

impl Hasher for Quick {
    fn finish(&self) -> u64 {
        self.0.rotate_left(26)
    }
    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..part.len()].copy_from_slice(part);
            self.write_u64(u64::from_le_bytes(word));
        }
    }
    fn write_u8(&mut self, n: u8) {
        self.write_u64(u64::from(n));
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.wrapping_add(n)).wrapping_mul(0xf135_7aea_2e62_a9c5);
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
}

pub type Map<K, V> = HashMap<K, V, BuildHasherDefault<Quick>>;
pub type Set<K> = HashSet<K, BuildHasherDefault<Quick>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Space {
    Type,
    Value,
    Macro,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Def {
    Mod(u32),
    Data(u32),
    Variant(u32, u32),
    Trait(u32),
    Alias(u32),
    Fn(u32),
    Const(u32),
    Macro(u32),
    /// `u8`, `str`: a type of the language.
    Plain(&'static str),
    /// By its full name, in a crate that is not described.
    Outside(Name),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    None,
    Trait(u32),
    Impl(u32),
}

pub struct Krate<'p> {
    pub name: Name,
    pub root: u32,
    pub library: bool,
    renamed: Option<&'p hir::Manifest>,
    /// The library of the same package.
    sibling: Option<u32>,
    macros: Map<&'p str, u32>,
}

pub struct Module<'p> {
    pub krate: u32,
    pub parent: u32,
    pub unit: u32,
    pub block: bool,
    name: &'p str,
    items: Map<(&'p str, Space), (Def, bool)>,
    named: Map<&'p str, Vec<&'p hir::Use>>,
    globs: Vec<&'p hir::Use>,
    /// First modules of the files it includes.
    included: Vec<u32>,
    traits: Vec<u32>,
}

pub struct FnDef<'p> {
    /// The macro that wrote it, or `NO`.
    pub by: u32,
    pub unit: u32,
    pub module: u32,
    pub hir: &'p hir::Func,
    pub owner: Owner,
}

pub struct ConstDef<'p> {
    pub unit: u32,
    pub module: u32,
    pub ty: &'p hir::Written,
    pub body: u32,
    pub owner: Owner,
    pub name: &'p str,
}

pub struct DataDef<'p> {
    pub by: u32,
    pub unit: u32,
    pub module: u32,
    pub hir: &'p hir::Data,
}

pub struct TraitDef<'p> {
    pub unit: u32,
    pub module: u32,
    pub hir: &'p hir::Trait,
    pub fns: Vec<u32>,
    pub consts: Vec<u32>,
    /// Number of its first associated type.
    pub assoc: u32,
}

/// `#[derive(Trait)]` on a type.
#[derive(Clone, Copy)]
pub struct Derived<'p> {
    pub data: u32,
    pub path: &'p Path,
    /// What the trait is called where it is declared.
    pub name: &'p str,
    /// What the derive implements besides; empty for the trait itself.
    pub also: &'static str,
}

pub struct ImplDef<'p> {
    pub module: u32,
    pub hir: Option<&'p hir::Impl>,
    pub derived: Option<Derived<'p>>,
    pub fns: Vec<u32>,
    pub consts: Vec<u32>,
}

pub struct AliasDef<'p> {
    pub module: u32,
    pub generics: &'p hir::Generics,
    pub value: &'p hir::Written,
}

pub struct MacroDef<'p> {
    pub unit: u32,
    pub krate: u32,
    pub decl: u32,
    rules: &'p hir::Rules,
}

/// What a call of a macro declares, and where.
pub struct Written {
    module: u32,
    unit: u32,
    by: u32,
    /// The `impl` it completes, or `NO`.
    within: u32,
    items: Vec<hir::Item>,
    uses: Vec<hir::Use>,
    fns: Vec<hir::Func>,
}

type Memo = RwLock<Map<(u32, Name, Space), Option<Def>>>;

pub struct World<'p> {
    pub units: &'p [Unit],
    pub krates: Vec<Krate<'p>>,
    by_name: Map<Name, u32>,
    pub mods: Vec<Module<'p>>,
    /// First module of each unit; `NO` for a file no crate reaches.
    pub first: Vec<u32>,
    pub datas: Vec<DataDef<'p>>,
    pub traits: Vec<TraitDef<'p>>,
    pub impls: Vec<ImplDef<'p>>,
    /// Traits of the project whose name is the only one of its kind.
    own_traits: Map<&'p str, Option<u32>>,
    pub fns: Vec<FnDef<'p>>,
    pub consts: Vec<ConstDef<'p>>,
    pub aliases: Vec<AliasDef<'p>>,
    pub macros: Vec<MacroDef<'p>>,
    /// Trait and position of each associated type.
    pub assocs: Vec<(u32, u32)>,
    prelude: Option<u32>,
    memo: Vec<Memo>,
    scopes: RwLock<Map<u32, Arc<Set<u32>>>>,
}

pub struct Found {
    pub def: Def,
    /// How many segments it took.
    pub used: usize,
}

/// More than any real name asks for: up to there, what was tried is tried again.
const MANY: u32 = 512;

thread_local! {
    static BUSY: RefCell<Vec<(u32, Name, Space)>> = const { RefCell::new(Vec::new()) };
    /// Lookups cut short because they were already being answered.
    static CUT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// What one lookup has tried in vain since it last found something, and how
    /// much it has tried: ten `*` that lead nowhere can be taken in any order.
    static VAIN: RefCell<HashSet<(u32, Name, Space)>> = RefCell::default();
    static TRIED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The `*` of a scope are being followed.
    static ASTRAY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

const PLAIN: [&str; 21] = [
    "str", "bool", "char", "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64",
    "u128", "usize", "f16", "f32", "f64", "f128", "never", "!",
];

/// What a derive implements besides the trait of its name.
const ALSO: [(&str, &[&str]); 10] = [
    ("Error", &["core.fmt.Display"]),
    (
        "Parser",
        &[
            "clap.CommandFactory",
            "clap.FromArgMatches",
            "clap.Args",
            "clap.Subcommand",
        ],
    ),
    ("Args", &["clap.FromArgMatches"]),
    ("Subcommand", &["clap.FromArgMatches"]),
    ("EnumString", &["core.str.FromStr"]),
    ("EnumIter", &["strum.IntoEnumIterator"]),
    ("AsRefStr", &["core.convert.AsRef"]),
    ("Display", &["core.fmt.Display"]),
    ("Deref", &["core.ops.Deref"]),
    ("DerefMut", &["core.ops.DerefMut"]),
];

fn dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |p| p.0)
}

fn join(dir: &str, name: &str) -> String {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for p in name.split('/') {
        match p {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".rs").unwrap_or(name)
}

/// `serde_json-1.0.1` is a directory of the registry.
fn unversioned(name: &str) -> &str {
    let mut upto = name.len();
    for (at, _) in name.match_indices('-') {
        if name[at + 1..].starts_with(|c: char| c.is_ascii_digit()) && name[at..].contains('.') {
            upto = at;
            break;
        }
    }
    &name[..upto]
}

/// Is this file the root of a crate, by the layout Cargo knows?
fn is_root(path: &str) -> bool {
    let (dir, name) = (dir(path), stem(path));
    let within = dir.rsplit('/').next().unwrap_or("");
    let above = self::dir(dir).rsplit('/').next().unwrap_or("");
    matches!(name, "lib" | "main" | "build")
        || matches!(within, "tests" | "examples" | "benches" | "bin")
            && !self::dir(dir).contains("/src/")
        || name == "main" && matches!(above, "bin" | "examples" | "tests" | "benches")
}

impl<'p> World<'p> {
    pub fn new(units: &'p [Unit], later: &'p OnceLock<Vec<Written>>) -> Self {
        let mut w = Self {
            units,
            krates: Vec::new(),
            by_name: Map::default(),
            mods: Vec::new(),
            first: vec![NO; units.len()],
            datas: Vec::new(),
            traits: Vec::new(),
            impls: Vec::new(),
            own_traits: Map::default(),
            fns: Vec::new(),
            consts: Vec::new(),
            aliases: Vec::new(),
            macros: Vec::new(),
            assocs: Vec::new(),
            prelude: None,
            memo: (0..64).map(|_| RwLock::default()).collect(),
            scopes: RwLock::default(),
        };
        w.gather();
        w.prelude = w
            .by_name
            .get("std")
            .and_then(|k| w.inside(w.krates[*k as usize].root, "prelude"))
            .and_then(|m| w.inside(m, "rust_2024"));
        let written = w.written();
        w.memo = (0..64).map(|_| RwLock::default()).collect();
        for x in later.get_or_init(|| written) {
            for item in &x.items {
                w.declare(x.unit, x.module, item, x.by);
            }
            for u in &x.uses {
                let module = &mut w.mods[x.module as usize];
                if &*u.name == "*" {
                    module.globs.push(u);
                } else {
                    module.named.entry(&u.name).or_default().push(u);
                }
            }
            for f in &x.fns {
                let id = w.function(x.unit, x.module, f, Owner::Impl(x.within), x.by);
                w.impls[x.within as usize].fns.push(id);
            }
        }
        w.derive();
        w
    }

    fn derive(&mut self) {
        for (id, d) in self.datas.iter().enumerate() {
            for path in &d.hir.derives {
                // `use thiserror::Error as ThisError;`
                let named = &self.mods[d.module as usize].named;
                let name = match (path.segs.as_slice(), named.get(path.last())) {
                    ([_], Some(uses)) => uses[0].path.last(),
                    _ => path.last(),
                };
                let more = ALSO.iter().find(|a| a.0 == name);
                for also in [""].iter().chain(more.map_or(&[][..], |m| m.1)) {
                    self.impls.push(ImplDef {
                        module: d.module,
                        hir: None,
                        derived: Some(Derived {
                            data: id as u32,
                            path,
                            name,
                            also,
                        }),
                        fns: Vec::new(),
                        consts: Vec::new(),
                    });
                }
            }
        }
    }

    /// The trait a derive of the project is for, by its name alone.
    pub fn own_trait(&self, module: u32, path: &Path, name: &str) -> Option<u32> {
        let id = (*self.own_traits.get(name)?)?;
        let found = [Space::Macro, Space::Type]
            .into_iter()
            .find_map(|s| self.path(module, path, s, false));
        let ours = match found.map(|f| f.def) {
            Some(Def::Outside(n)) => {
                let k = n.split('.').next().and_then(|k| self.by_name.get(k));
                k.is_some_and(|k| !self.krates[*k as usize].library)
            }
            _ => true,
        };
        ours.then_some(id)
    }

    /// What the macros of the project declare where they are called.
    fn written(&self) -> Vec<Written> {
        let mut out = Vec::new();
        let mut calls: Vec<(u32, u32, &hir::Invoke)> = Vec::new();
        for (m, module) in self.mods.iter().enumerate() {
            if self.krates[module.krate as usize].library {
                continue;
            }
            let first = self.first[module.unit as usize];
            let rust = self.units[module.unit as usize].rust.as_ref();
            let hir = rust.and_then(|r| r.mods.get(m - first as usize));
            calls.extend(
                hir.into_iter()
                    .flat_map(|h| &h.calls)
                    .map(|c| (m as u32, NO, c)),
            );
        }
        for (i, def) in self.impls.iter().enumerate() {
            if let Some(hir) = def.hir {
                calls.extend(hir.calls.iter().map(|c| (def.module, i as u32, c)));
            }
        }
        for (module, within, call) in calls {
            let mut left = expand::LONG;
            let given = expand::lex(&call.text, NO);
            self.follow(module, within, &call.path, given, 0, &mut left, &mut out);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn follow(
        &self,
        module: u32,
        within: u32,
        path: &Path,
        given: Vec<expand::Token>,
        deep: u32,
        left: &mut usize,
        out: &mut Vec<Written>,
    ) {
        // `paste!` writes what it is given, for the macro around it.
        let Some(Def::Macro(id)) = self.path(module, path, Space::Macro, false).map(|f| f.def)
        else {
            return;
        };
        let def = &self.macros[id as usize];
        let Some(mut toks) = expand::expand(def.rules, &given) else {
            return;
        };
        if deep > expand::DEEP || toks.len() > *left {
            return;
        }
        *left -= toks.len();
        let here = self.mods[module as usize].krate;
        expand::root(
            &mut toks,
            if def.krate == here {
                "crate"
            } else {
                &self.krates[def.krate as usize].name
            },
        );
        let mut more = vec![toks];
        while let Some(toks) = more.pop() {
            let (mut made, mut fns, calls) = if within == NO {
                let mut made = expand::items(&toks, def.rules);
                let calls = std::mem::take(&mut made.calls);
                (made, Vec::new(), calls)
            } else {
                let mut m = expand::members(&toks, def.rules);
                let calls = std::mem::take(&mut m.calls);
                (expand::Made::default(), m.fns, calls)
            };
            if !made.items.is_empty() || !made.uses.is_empty() || !fns.is_empty() {
                out.push(Written {
                    module,
                    unit: def.unit,
                    by: id,
                    within,
                    items: std::mem::take(&mut made.items),
                    uses: std::mem::take(&mut made.uses),
                    fns: std::mem::take(&mut fns),
                });
            }
            for (path, given) in calls {
                if path.last() == "paste" {
                    more.push(expand::paste(&given));
                } else {
                    self.follow(module, within, &path, given, deep + 1, left, out);
                }
            }
        }
    }

    fn inside(&self, module: u32, name: &str) -> Option<u32> {
        match self.mods[module as usize].items.get(&(name, Space::Type)) {
            Some((Def::Mod(m), _)) => Some(*m),
            _ => None,
        }
    }

    fn gather(&mut self) {
        let units = self.units;
        let mut files: [HashMap<&'p str, u32>; 2] = Default::default();
        let mut manifests: HashMap<(bool, &'p str), &'p hir::Manifest> = HashMap::new();
        for (u, unit) in units.iter().enumerate() {
            let Some(rust) = &unit.rust else {
                continue;
            };
            match &rust.manifest {
                Some(m) => {
                    manifests.insert((unit.library, dir(&unit.path)), m);
                }
                None => {
                    files[usize::from(unit.library)].insert(&unit.path, u as u32);
                }
            }
        }
        // The package a file belongs to.
        let package = |library: bool, path: &'p str| {
            let mut d = dir(path);
            loop {
                if let Some(m) = manifests.get(&(library, d)) {
                    if !m.package.is_empty() {
                        return Some((d, *m));
                    }
                }
                if d.is_empty() {
                    return None;
                }
                d = dir(d);
            }
        };
        let crate_name = |library: bool, path: &'p str| -> Name {
            let own = package(library, path);
            let d = dir(path);
            let name = match own {
                Some((_, m)) => m.lib_name.as_deref().unwrap_or(&m.package),
                None => {
                    let d = d.strip_suffix("src").unwrap_or(d).trim_end_matches('/');
                    unversioned(d.rsplit('/').next().unwrap_or(""))
                }
            };
            if name.is_empty() {
                "crate".into()
            } else {
                name.replace('-', "_").into()
            }
        };
        // Libraries first come from the names the project uses.
        let mut roots: HashMap<Name, &'p str> = HashMap::new();
        for path in files[1].keys() {
            if stem(path) == "lib" {
                roots.entry(crate_name(true, path)).or_insert(path);
            }
        }
        let mut wanted: Vec<Name> = vec!["std".into()];
        let mut seen: HashSet<Name> = HashSet::new();
        for unit in units.iter().filter(|u| !u.library) {
            if unit.rust.is_some() {
                wanted.extend(unit.uses.iter().cloned());
            }
        }
        wanted.sort_unstable();
        let mut below: HashMap<&str, Vec<u32>> = HashMap::new();
        for (path, u) in &files[1] {
            let mut d = dir(path);
            loop {
                below.entry(d).or_default().push(*u);
                if d.is_empty() {
                    break;
                }
                d = dir(d);
            }
        }
        // A crate of the project hides the published one.
        let mine: HashSet<Name> = files[0]
            .keys()
            .filter(|p| stem(p) == "lib")
            .map(|p| crate_name(false, p))
            .collect();
        while let Some(name) = wanted.pop() {
            if mine.contains(&name) {
                continue;
            }
            let Some((name, path)) = roots.get_key_value(&name) else {
                continue;
            };
            if !seen.insert(name.clone()) {
                continue;
            }
            let k = self.krate(name.clone(), files[1][path], true, None, &files[1]);
            self.by_name.insert(name.clone(), k);
            for u in below.get(dir(path)).into_iter().flatten() {
                wanted.extend(units[*u as usize].uses.iter().filter(|o| !seen.contains(*o)).cloned());
            }
        }
        // The project: libraries, then what uses them, then what is left over.
        let mut own: Vec<&'p str> = files[0].keys().copied().collect();
        own.sort_unstable();
        let mut listed: HashSet<String> = HashSet::new();
        let mut libs: HashSet<String> = HashSet::new();
        for ((library, d), m) in &manifests {
            if !library {
                listed.extend(m.roots.iter().map(|r| join(d, r)));
                libs.extend(m.lib_path.iter().map(|r| join(d, r)));
            }
        }
        let mut siblings: HashMap<&str, u32> = HashMap::new();
        for round in 0..3 {
            for path in &own {
                let u = files[0][path];
                let lib = stem(path) == "lib" || libs.contains(*path);
                // `tests/all/build.rs` is a module of `tests/all/main.rs`.
                let inner = stem(path) == "build"
                    && ["main", "mod", "lib"]
                        .iter()
                        .any(|r| files[0].contains_key(&*join(dir(path), &format!("{r}.rs"))));
                let root = is_root(path) && !inner || listed.contains(*path);
                if self.first[u as usize] != NO || round == 0 && !lib || round == 1 && !root {
                    continue;
                }
                let own = package(false, path);
                let name = if lib {
                    crate_name(false, path)
                } else {
                    stem(path).into()
                };
                let base = own.map_or_else(|| dir(path).trim_end_matches("src"), |o| o.0);
                let k = self.krate(name.clone(), u, false, own.map(|o| o.1), &files[0]);
                if round == 0 {
                    siblings.insert(base, k);
                    self.by_name.insert(name, k);
                } else {
                    let mut d = base;
                    self.krates[k as usize].sibling = loop {
                        if let Some(s) = siblings.get(d) {
                            break Some(*s);
                        }
                        if d.is_empty() || own.is_some() {
                            break None;
                        }
                        d = dir(d);
                    };
                }
            }
        }
    }

    fn krate(
        &mut self,
        name: Name,
        unit: u32,
        library: bool,
        manifest: Option<&'p hir::Manifest>,
        files: &HashMap<&'p str, u32>,
    ) -> u32 {
        let id = self.krates.len() as u32;
        self.krates.push(Krate {
            name,
            root: self.mods.len() as u32,
            library,
            renamed: manifest,
            sibling: None,
            macros: Map::default(),
        });
        self.file(id, NO, unit, true, files);
        id
    }

    fn file(
        &mut self,
        krate: u32,
        parent: u32,
        unit: u32,
        root: bool,
        files: &HashMap<&'p str, u32>,
    ) {
        if self.first[unit as usize] != NO {
            return;
        }
        let base = self.mods.len() as u32;
        self.first[unit as usize] = base;
        let units = self.units;
        let file = &units[unit as usize];
        let rust = file.rust.as_ref().expect("a Rust unit");
        let here = dir(&file.path);
        let below = if root || matches!(stem(&file.path), "mod" | "lib" | "main") {
            here.to_owned()
        } else {
            join(here, stem(&file.path))
        };
        for m in &rust.mods {
            self.mods.push(Module {
                krate,
                parent: if m.parent == NO {
                    parent
                } else {
                    base + m.parent
                },
                unit,
                block: m.block,
                name: &m.name,
                items: Map::default(),
                named: Map::default(),
                globs: Vec::new(),
                included: Vec::new(),
                traits: Vec::new(),
            });
        }
        let mut later = Vec::new();
        for (i, m) in rust.mods.iter().enumerate() {
            let at = base + i as u32;
            for u in &m.uses {
                let module = &mut self.mods[at as usize];
                if &*u.name == "*" {
                    module.globs.push(u);
                } else {
                    let list = module.named.entry(&u.name).or_default();
                    if u.live {
                        list.insert(0, u);
                    } else {
                        list.push(u);
                    }
                }
            }
            for item in &m.items {
                let name: &'p str = &item.name;
                match &item.what {
                    What::Mod(inner) => {
                        self.put(at, item, Space::Type, Def::Mod(base + inner));
                    }
                    What::Include(path) => {
                        if let Some(u) = files.get(join(here, path).as_str()) {
                            if self.first[*u as usize] == NO {
                                later.push((at, *u, "", item.live));
                            }
                        }
                    }
                    What::File(path) => {
                        // Inline modules around it are directories.
                        let mut around = Vec::new();
                        let mut m = i as u32;
                        while m != 0 {
                            let module = &rust.mods[m as usize];
                            if !module.block {
                                around.push(&*module.name);
                            }
                            m = module.parent;
                        }
                        around.reverse();
                        let within = around.join("/");
                        let tries = match path {
                            Some(p) if around.is_empty() => vec![join(here, p)],
                            Some(p) => vec![join(&join(&below, &within), p)],
                            None => {
                                let d = join(&below, &within);
                                vec![
                                    join(&d, &format!("{name}.rs")),
                                    join(&d, &format!("{name}/mod.rs")),
                                ]
                            }
                        };
                        let found = tries.iter().find_map(|t| files.get(t.as_str()));
                        if let Some(u) = found {
                            let known = self.first[*u as usize];
                            if known != NO {
                                self.put(at, item, Space::Type, Def::Mod(known));
                            } else {
                                later.push((at, *u, name, item.live));
                            }
                        }
                    }
                    _ => self.declare(unit, at, item, NO),
                }
            }
        }
        for (at, u, name, live) in later {
            let id = self.mods.len() as u32;
            if self.first[u as usize] == NO {
                self.file(krate, at, u, false, files);
                if name.is_empty() {
                    self.mods[id as usize].block = true;
                    self.mods[at as usize].included.push(id);
                    continue;
                }
                let items = &mut self.mods[at as usize].items;
                let slot = items.entry((name, Space::Type));
                let slot = slot.or_insert((Def::Mod(id), live));
                if live && !slot.1 {
                    *slot = (Def::Mod(id), live);
                }
            }
        }
    }

    fn put(&mut self, at: u32, item: &'p hir::Item, space: Space, def: Def) {
        let items = &mut self.mods[at as usize].items;
        match items.get(&(&*item.name, space)) {
            Some((_, true)) => {}
            Some(_) if !item.live => {}
            _ => {
                items.insert((&item.name, space), (def, item.live));
            }
        }
    }

    /// Everything but a module. `by`: the macro that wrote it.
    fn declare(&mut self, unit: u32, at: u32, item: &'p hir::Item, by: u32) {
        let name: &'p str = &item.name;
        let krate = self.mods[at as usize].krate;
        match &item.what {
            What::Fn(f) => {
                let id = self.function(unit, at, f, Owner::None, by);
                self.put(at, item, Space::Value, Def::Fn(id));
            }
            What::Data(d) => {
                let id = self.datas.len() as u32;
                self.datas.push(DataDef {
                    unit,
                    module: at,
                    hir: d,
                    by,
                });
                self.put(at, item, Space::Type, Def::Data(id));
                if !d.is_enum && (d.variants[0].tuple || d.variants[0].fields.is_empty()) {
                    self.put(at, item, Space::Value, Def::Variant(id, 0));
                }
            }
            What::Trait(t) => {
                let id = self.traits.len() as u32;
                let owner = Owner::Trait(id);
                let fns = t.fns.iter().map(|f| self.function(unit, at, f, owner, by));
                let fns = fns.collect();
                let consts = t.consts.iter().map(|c| self.constant(unit, at, c, owner));
                let consts = consts.collect();
                let assoc = self.assocs.len() as u32;
                self.assocs
                    .extend((0..t.types.len() as u32).map(|i| (id, i)));
                self.traits.push(TraitDef {
                    unit,
                    module: at,
                    hir: t,
                    fns,
                    consts,
                    assoc,
                });
                self.mods[at as usize].traits.push(id);
                self.put(at, item, Space::Type, Def::Trait(id));
                if !self.krates[krate as usize].library {
                    let only = self.own_traits.entry(name).or_insert(Some(id));
                    *only = only.filter(|t| *t == id);
                }
            }
            What::Impl(i) => {
                let owner = Owner::Impl(self.impls.len() as u32);
                let fns = i.fns.iter().map(|f| self.function(unit, at, f, owner, by));
                let fns = fns.collect();
                let consts = i.consts.iter().map(|c| self.constant(unit, at, c, owner));
                let consts = consts.collect();
                self.impls.push(ImplDef {
                    module: at,
                    hir: Some(i),
                    derived: None,
                    fns,
                    consts,
                });
            }
            What::Alias(generics, value) => {
                let id = self.aliases.len() as u32;
                self.aliases.push(AliasDef {
                    module: at,
                    generics,
                    value,
                });
                self.put(at, item, Space::Type, Def::Alias(id));
            }
            What::Const(ty, body) => {
                let id = self.consts.len() as u32;
                self.consts.push(ConstDef {
                    unit,
                    module: at,
                    ty,
                    body: *body,
                    owner: Owner::None,
                    name,
                });
                self.put(at, item, Space::Value, Def::Const(id));
            }
            What::Macro(decl, rules) => {
                let id = self.macros.len() as u32;
                self.macros.push(MacroDef {
                    unit,
                    krate,
                    decl: *decl,
                    rules,
                });
                self.put(at, item, Space::Macro, Def::Macro(id));
                self.krates[krate as usize].macros.entry(name).or_insert(id);
            }
            What::Mod(_) | What::File(_) | What::Include(_) => {}
        }
    }

    fn function(
        &mut self,
        unit: u32,
        module: u32,
        hir: &'p hir::Func,
        owner: Owner,
        by: u32,
    ) -> u32 {
        self.fns.push(FnDef {
            by,
            unit,
            module,
            hir,
            owner,
        });
        self.fns.len() as u32 - 1
    }

    fn constant(
        &mut self,
        unit: u32,
        module: u32,
        c: &'p (Name, hir::Written, u32),
        owner: Owner,
    ) -> u32 {
        self.consts.push(ConstDef {
            unit,
            module,
            ty: &c.1,
            body: c.2,
            owner,
            name: &c.0,
        });
        self.consts.len() as u32 - 1
    }

    // Names.

    fn slot(&self, module: u32, name: &str) -> &Memo {
        let n = module as usize * 31 + name.len() + name.bytes().map(usize::from).sum::<usize>();
        &self.memo[n % 64]
    }

    /// `name` as a member of `module`: declared, imported by name, or by `*`.
    pub fn member(&self, module: u32, name: &str, space: Space) -> Option<Def> {
        let m = &self.mods[module as usize];
        let own = m.items.get(&(name, space));
        if let Some((def, true)) = own {
            return Some(def.clone());
        }
        // `#[macro_export]` puts it at the root.
        if space == Space::Macro && m.parent == NO && own.is_none() {
            if let Some(id) = self.krates[m.krate as usize].macros.get(name) {
                return Some(Def::Macro(*id));
            }
        }
        if !m.named.contains_key(name) && m.globs.is_empty() && m.included.is_empty() {
            return own.map(|o| o.0.clone());
        }
        let key = (module, Name::from(name), space);
        let slot = self.slot(module, name);
        if let Some(found) = slot.read().expect("no panic").get(&key) {
            return found.clone();
        }
        let again = BUSY.with_borrow(|b| b.contains(&key));
        let vain = || TRIED.get() > MANY && VAIN.with_borrow(|v| v.contains(&key));
        if again || BUSY.with_borrow(Vec::len) > 80 || vain() {
            CUT.set(CUT.get() + 1);
            return None;
        }
        let outermost = BUSY.with_borrow_mut(|b| {
            b.push(key.clone());
            b.len() == 1
        });
        TRIED.set(TRIED.get() + 1);
        let before = CUT.replace(0);
        let mut found = None;
        for u in m.named.get(name).into_iter().flatten() {
            // A trait, and the derive of its name that nobody describes.
            match self.import(module, u, space) {
                None => {}
                Some(Def::Outside(n)) => {
                    found.get_or_insert(Def::Outside(n));
                }
                known => {
                    found = known;
                    break;
                }
            }
        }
        if found.is_none() {
            found = own.map(|o| o.0.clone());
        }
        if found.is_none() {
            found = m.included.iter().find_map(|i| self.member(*i, name, space));
        }
        if found.is_none() {
            for u in &m.globs {
                let from = self.path(module, &u.path, Space::Type, true);
                found = match from.filter(|f| f.used == u.path.segs.len()).map(|f| f.def) {
                    Some(Def::Mod(from)) if from != module => {
                        // `use a::B;` keeps `B` for the module and what is in it.
                        let m = &self.mods[from as usize];
                        let kept = !m.items.contains_key(&(name, space))
                            && m.named
                                .get(name)
                                .is_some_and(|u| !u.iter().any(|u| u.public));
                        if kept && !self.within(module, from) {
                            None
                        } else {
                            self.member(from, name, space)
                        }
                    }
                    Some(Def::Data(d)) => self.variant(d, name),
                    _ => None,
                };
                if found.is_some() {
                    break;
                }
            }
        }
        let cut = CUT.get();
        BUSY.with_borrow_mut(|b| b.pop());
        if outermost {
            TRIED.set(0);
        }
        VAIN.with_borrow_mut(|v| match outermost || found.is_some() {
            true => v.clear(),
            false => drop(cut > 0 && v.insert(key.clone())),
        });
        if cut == 0 || outermost || found.is_some() {
            slot.write().expect("no panic").insert(key, found.clone());
        }
        CUT.set(before + cut);
        found
    }

    fn import(&self, module: u32, u: &hir::Use, space: Space) -> Option<Def> {
        let found = self.path(module, &u.path, space, true)?;
        (found.used == u.path.segs.len()).then_some(found.def)
    }

    pub fn variant(&self, data: u32, name: &str) -> Option<Def> {
        let hir = self.datas[data as usize].hir;
        if !hir.is_enum {
            return None;
        }
        let at = hir.variants.iter().position(|v| *v.name == *name)?;
        Some(Def::Variant(data, at as u32))
    }

    /// The crate `name` seen from crate `from`.
    fn other(&self, from: u32, name: &str) -> Option<u32> {
        let k = &self.krates[from as usize];
        if let Some(m) = k.renamed {
            if let Some((_, real)) = m.renamed.iter().find(|r| *r.0 == *name) {
                if let Some(k) = self.by_name.get(&*real.replace('-', "_")) {
                    return Some(*k);
                }
            }
        }
        if let Some(s) = k.sibling {
            if *self.krates[s as usize].name == *name {
                return Some(s);
            }
        }
        self.by_name.get(name).copied()
    }

    /// The nearest module that is not a block.
    pub fn plain(&self, mut module: u32) -> u32 {
        while self.mods[module as usize].block {
            module = self.mods[module as usize].parent;
        }
        module
    }

    /// `name` seen from inside `module`.
    pub fn lexical(&self, module: u32, name: &str, space: Space) -> Option<Def> {
        let mut m = module;
        loop {
            if let Some(def) = self.member(m, name, space) {
                return Some(def);
            }
            if !self.mods[m as usize].block {
                break;
            }
            m = self.mods[m as usize].parent;
        }
        let krate = self.mods[module as usize].krate;
        if space == Space::Macro {
            if let Some(id) = self.krates[krate as usize].macros.get(name) {
                return Some(Def::Macro(*id));
            }
            let root = self.krates[krate as usize].root;
            for u in self.mods[root as usize]
                .named
                .get("#")
                .into_iter()
                .flatten()
            {
                if let Some(Def::Mod(m)) = self.import(root, u, Space::Type) {
                    if let Some(def) = self.member(m, name, space) {
                        return Some(def);
                    }
                }
            }
            if let Some(def) = self.member(root, name, space) {
                return Some(def);
            }
        }
        if space == Space::Type {
            if let Some(k) = self.other(krate, name) {
                return Some(Def::Mod(self.krates[k as usize].root));
            }
        }
        if let Some(def) = self.prelude.and_then(|p| self.member(p, name, space)) {
            return Some(def);
        }
        if space == Space::Macro {
            let std = *self.by_name.get("std")?;
            return self.member(self.krates[std as usize].root, name, space);
        }
        if space == Space::Type {
            return PLAIN.iter().find(|p| **p == name).map(|p| Def::Plain(p));
        }
        None
    }

    /// What `path` stands for, and how many segments say so: the rest is
    /// looked up on a type.
    pub fn path(&self, module: u32, path: &Path, space: Space, import: bool) -> Option<Found> {
        let found = self.walked(module, path, space, import);
        if space != Space::Macro || matches!(&found, Some(f) if !matches!(f.def, Def::Outside(_))) {
            return found;
        }
        // `pub(crate) use name;` lends a module to a macro known by its text.
        let own = &self.krates[self.mods[module as usize].krate as usize].macros;
        let last = path.segs.last()?;
        match own.get(&*last.name) {
            Some(id) => Some(Found {
                def: Def::Macro(*id),
                used: path.segs.len(),
            }),
            None => found,
        }
    }

    fn walked(&self, module: u32, path: &Path, space: Space, import: bool) -> Option<Found> {
        let segs = &path.segs;
        if path.of.is_some() {
            return None;
        }
        let first = segs.first()?;
        let krate = self.mods[module as usize].krate;
        let root = self.krates[krate as usize].root;
        let last = segs.len() - 1;
        let space_at = |i: usize| if i == last { space } else { Space::Type };
        let mut at = 1;
        let mut def = match &*first.name {
            "crate" | "$crate" => Def::Mod(root),
            "self" => Def::Mod(self.plain(module)),
            "super" => {
                let mut m = self.plain(module);
                m = self.up(m)?;
                while at < segs.len() && &*segs[at].name == "super" {
                    m = self.up(m)?;
                    at += 1;
                }
                Def::Mod(m)
            }
            name if path.global => match self.other(krate, name) {
                Some(k) => Def::Mod(self.krates[k as usize].root),
                None => match self.member(root, name, space_at(0)) {
                    Some(def) => def,
                    None => return self.outside(segs, space),
                },
            },
            name => {
                // An import never finds itself.
                let found = if import && last > 0 && !self.mods[module as usize].block {
                    self.member(module, name, Space::Type)
                        .or_else(|| self.lexical(module, name, Space::Type))
                } else {
                    self.lexical(module, name, space_at(0))
                };
                match found {
                    Some(def) => def,
                    None => match self.astray(module, name) {
                        Some(def) => def,
                        None if (last > 0 || import && space == Space::Type)
                            && !name.starts_with(char::is_uppercase) =>
                        {
                            return self.outside(segs, space)
                        }
                        None => return None,
                    },
                }
            }
        };
        while at < segs.len() {
            let name = &*segs[at].name;
            let next = match &def {
                Def::Mod(m) => match self.member(*m, name, space_at(at)) {
                    Some(d) => d,
                    None if self.krates[self.mods[*m as usize].krate as usize].library => {
                        // `use anyhow::anyhow` is a macro, not a module.
                        let spaces = [Space::Type, Space::Value, Space::Macro];
                        if at == last && spaces.iter().any(|s| self.member(*m, name, *s).is_some())
                        {
                            return None;
                        }
                        // A library described in part.
                        let mut full = self.module_name(*m);
                        for s in &segs[at..] {
                            full.push('.');
                            full.push_str(&s.name);
                        }
                        return Some(Found {
                            def: Def::Outside(full.into()),
                            used: segs.len(),
                        });
                    }
                    None => self.astray(*m, name)?,
                },
                Def::Data(d) => match self.variant(*d, name) {
                    Some(d) => d,
                    None => break,
                },
                Def::Alias(a) if at == last => {
                    // `use Enum as E` through `type E = Enum`.
                    match self.behind(*a).and_then(|d| self.variant(d, name)) {
                        Some(d) => d,
                        None => break,
                    }
                }
                Def::Outside(n) => {
                    let mut full = n.to_string();
                    for s in &segs[at..] {
                        full.push('.');
                        full.push_str(&s.name);
                    }
                    return Some(Found {
                        def: Def::Outside(full.into()),
                        used: segs.len(),
                    });
                }
                _ => break,
            };
            def = next;
            at += 1;
        }
        Some(Found { def, used: at })
    }

    /// A name nobody declares, where one `*` alone comes from a crate that is
    /// not described, or one alone from any crate: that crate declares it.
    /// (rustdoc keeps quiet about a prelude that is `#[doc(hidden)]`.)
    fn astray(&self, module: u32, name: &str) -> Option<Def> {
        if name.starts_with('$') || ASTRAY.replace(true) {
            return None;
        }
        let (mut from, mut seen) = ([Vec::new(), Vec::new()], Set::default());
        let mut m = module;
        loop {
            self.strangers(m, &mut from, &mut seen);
            if !self.mods[m as usize].block {
                break;
            }
            m = self.mods[m as usize].parent;
        }
        ASTRAY.set(false);
        let [unheard, described] = &from;
        match if unheard.is_empty() {
            described
        } else {
            unheard
        }
        .as_slice()
        {
            [one] => Some(Def::Outside(format!("{one}.{name}").into())),
            _ => None,
        }
    }

    fn strangers(&self, module: u32, out: &mut [Vec<Name>; 2], seen: &mut Set<u32>) {
        if !seen.insert(module) {
            return;
        }
        let m = &self.mods[module as usize];
        for i in &m.included {
            self.strangers(*i, out, seen);
        }
        for u in &m.globs {
            match self.path(module, &u.path, Space::Type, true).map(|f| f.def) {
                Some(Def::Outside(n)) if !out[0].contains(&n) => out[0].push(n),
                Some(Def::Mod(from))
                    if !self.krates[self.mods[from as usize].krate as usize].library =>
                {
                    self.strangers(from, out, seen);
                }
                Some(Def::Mod(from)) if seen.insert(from) => {
                    out[1].push(self.module_name(from).into())
                }
                _ => {}
            }
        }
    }

    fn behind(&self, alias: u32) -> Option<u32> {
        let a = &self.aliases[alias as usize];
        let hir::Written::Path(p) = a.value else {
            return None;
        };
        let f = self.path(a.module, p, Space::Type, false)?;
        match f.def {
            Def::Data(d) if f.used == p.segs.len() => Some(d),
            _ => None,
        }
    }

    fn up(&self, module: u32) -> Option<u32> {
        let parent = self.mods[module as usize].parent;
        (parent != NO).then(|| self.plain(parent))
    }

    fn outside(&self, segs: &[hir::Seg], _: Space) -> Option<Found> {
        let names: Vec<&str> = segs.iter().map(|s| &*s.name).collect();
        if names.iter().any(|n| n.starts_with('$')) {
            return None;
        }
        Some(Found {
            def: Def::Outside(names.join(".").into()),
            used: segs.len(),
        })
    }

    pub fn module_name(&self, module: u32) -> String {
        let m = &self.mods[module as usize];
        if m.parent == NO {
            return self.krates[m.krate as usize].name.to_string();
        }
        let up = self.module_name(m.parent);
        if m.block {
            return up;
        }
        format!("{up}.{}", m.name_in(self))
    }

    // Traits in scope.

    /// Every trait `module` hands to who writes `use module::*`, or sees itself.
    fn within(&self, mut module: u32, outer: u32) -> bool {
        while module != outer && module != NO {
            module = self.mods[module as usize].parent;
        }
        module == outer
    }

    /// The traits `module` hands to `to`.
    fn hands(&self, module: u32, to: u32, out: &mut Set<u32>, seen: &mut Set<u32>) {
        if !seen.insert(module) {
            return;
        }
        let m = &self.mods[module as usize];
        out.extend(m.traits.iter().copied());
        let all = self.within(to, module);
        for i in &m.included {
            self.hands(*i, to, out, seen);
        }
        for uses in m.named.values() {
            for u in uses.iter().filter(|u| all || u.public) {
                if let Some(Def::Trait(t)) = self.import(module, u, Space::Type) {
                    out.insert(t);
                }
            }
        }
        for u in m.globs.iter().filter(|u| all || u.public) {
            if let Some(Found {
                def: Def::Mod(from),
                ..
            }) = self.path(module, &u.path, Space::Type, true)
            {
                self.hands(from, to, out, seen);
            }
        }
    }

    pub fn traits_in(&self, module: u32) -> Arc<Set<u32>> {
        if let Some(found) = self.scopes.read().expect("no panic").get(&module) {
            return found.clone();
        }
        let mut out = Set::default();
        let mut m = module;
        loop {
            self.hands(m, m, &mut out, &mut Set::default());
            if !self.mods[m as usize].block {
                break;
            }
            m = self.mods[m as usize].parent;
        }
        if let Some(p) = self.prelude {
            self.hands(p, module, &mut out, &mut Set::default());
        }
        let out = Arc::new(out);
        self.scopes
            .write()
            .expect("no panic")
            .insert(module, out.clone());
        out
    }

    /// A declaration of the standard library by its path.
    pub fn known(&self, path: &str) -> Option<Def> {
        let mut parts = path.split('.');
        let k = *self.by_name.get(parts.next()?)?;
        let mut def = Def::Mod(self.krates[k as usize].root);
        for p in parts {
            let Def::Mod(m) = def else {
                return None;
            };
            def = [Space::Type, Space::Value, Space::Macro]
                .into_iter()
                .find_map(|s| self.member(m, p, s))?;
        }
        Some(def)
    }
}

impl Module<'_> {
    fn name_in(&self, w: &World<'_>) -> String {
        // The first module of a file has no name of its own.
        if self.name.is_empty() {
            let path = &w.units[self.unit as usize].path;
            match stem(path) {
                "mod" => dir(path).rsplit('/').next().unwrap_or("").to_owned(),
                s => s.to_owned(),
            }
        } else {
            self.name.to_owned()
        }
    }
}
