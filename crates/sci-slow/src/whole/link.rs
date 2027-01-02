//! The files put together: which function runs which, how often, and why.
use super::facts::{At, File, Fun, Thru, HERE, IMPLIED};
use super::flow::Given;
use super::starts::{Pace, Start, When};
use super::work::Work;
use sci_uast::Lang;
use std::collections::{HashMap, HashSet};

/// A function of the project: its place among those of all files.
pub type F = usize;

#[derive(Clone, Debug)]
pub struct Edge {
    pub from: F,
    pub to: F,
    pub file: u32,
    pub site: u32,
    /// For a call of a parameter: the function that gave the closure.
    pub giver: Option<F>,
}

/// Why a function runs, and how often.
#[derive(Clone, Debug)]
pub struct Beat {
    /// Runs in a second: for ranking.
    pub rate: f64,
    pub when: When,
    pub said: String,
    /// The start is a loop that waits, inside the first function of `path`.
    pub paced: bool,
    /// From the start down to the function.
    pub path: Vec<F>,
    /// Loops on the way, the outermost first: `(function, over, stops)`.
    pub loops: Vec<(F, String, bool)>,
}

pub struct Web {
    pub files: Vec<File>,
    /// Position of the first function of each file.
    first: Vec<F>,
    pub edges: Vec<Edge>,
    /// Edges that leave each function.
    pub out: Vec<Vec<u32>>,
    pub into: Vec<Vec<u32>>,
    pub beats: Vec<Option<Beat>>,
    /// The React compiler keeps what each render computes.
    pub compiled: bool,
}

/// Turns of a loop for ranking: what is unknown is a handful.
pub fn turns(at: &At) -> f64 {
    at.turns.iter().map(|t| if t.over.is_empty() { 1.0 } else { match t.level {
        crate::size::Level::Unknown => 5.0,
        l => l.usual().min(1000.0),
    } }).product::<f64>().min(10_000.0)
}

const LONGEST: usize = 14;
/// A name more functions than this share links to none of them: following it
/// from every call is work that grows with calls times functions.
const SHARED: usize = 32;

/// Is `root` the class in `full`, as a variable for one usually is named?
fn named_class(root: &str, full: &str) -> bool {
    let class = crate::size::words(full.split('.').next().unwrap_or(""));
    let named = crate::size::words(root);
    !class.is_empty() && class.iter().all(|w| named.contains(w))
}

/// `client.listTools()` is asked of a library, whatever class of the project has a method of that name.
fn stranger(recv: &str, full: &str) -> bool {
    let words = crate::size::words(recv.rsplit(['.', '>', ':']).next().unwrap_or(recv));
    let class = crate::size::words(full.split('.').next().unwrap_or(""));
    words.last().is_some_and(|w| matches!(w.as_str(), "client" | "sdk" | "api" | "http" | "socket" | "conn" | "browser" | "page") && !class.contains(w))
}

/// Languages that call one another by name.
fn family(l: Lang) -> Lang {
    match l {
        Lang::JavaScript => Lang::TypeScript,
        Lang::Kotlin => Lang::Java,
        l => l,
    }
}

impl Web {
    pub fn new(files: Vec<File>) -> Web {
        let mut first = Vec::with_capacity(files.len());
        let mut n = 0;
        for f in &files {
            first.push(n);
            n += f.funs.len();
        }
        let mut web = Web { files, first, edges: Vec::new(), out: vec![Vec::new(); n], into: vec![Vec::new(); n], beats: vec![None; n], compiled: false };
        web.link();
        web.judged();
        web.beat();
        web
    }

    pub fn id(&self, file: usize, fun: usize) -> F {
        self.first[file] + fun
    }

    pub fn place(&self, f: F) -> (usize, usize) {
        let file = self.first.partition_point(|x| *x <= f) - 1;
        (file, f - self.first[file])
    }

    pub fn fun(&self, f: F) -> &Fun {
        let (file, fun) = self.place(f);
        &self.files[file].funs[fun]
    }

    pub fn path(&self, f: F) -> &str {
        &self.files[self.place(f).0].path
    }

    /// The name to show: a lambda goes by the function around it.
    pub fn name(&self, f: F) -> String {
        let fun = self.fun(f);
        if !fun.full.is_empty() && !fun.lambda {
            return fun.full.clone();
        }
        let (file, _) = self.place(f);
        let around = self.files[file].sites.iter().find(|s| s.to.contains(&(HERE, fun.node))).map(|s| self.id(file, s.at.fun));
        match around {
            Some(a) if a != f && fun.lambda => self.name(a),
            _ => String::new(),
        }
    }

    pub fn at(&self, e: &Edge) -> &At {
        &self.files[e.file as usize].sites[e.site as usize].at
    }

    /// Did the nearest giver of this parameter call in `beat`'s chain give
    /// it a closure other than the one `edge` runs? Only then is the chain
    /// demonstrably false for this closure.
    fn gave_another(&self, beat: &Beat, edge: &Edge) -> bool {
        for &giver in beat.path.iter().rev() {
            let mut gave = false;
            for i in &self.out[edge.from] {
                let e = &self.edges[*i as usize];
                if e.giver == Some(giver) && e.file == edge.file && e.site == edge.site {
                    if e.to == edge.to {
                        return false;
                    }
                    gave = true;
                }
            }
            if gave {
                return true;
            }
        }
        false
    }

    /// The parameters of the function called, each with what it is given.
    pub fn bound<'b>(&'b self, e: &Edge) -> Vec<(&'b str, &'b Given)> {
        let given = &self.files[e.file as usize].sites[e.site as usize].given;
        let takes = &self.fun(e.to).takes;
        // A plain function that takes `self` first is called with it among
        // its arguments: what follows stands one place later.
        let plain_self = self.fun(e.to).params.first().is_some_and(|p| matches!(p.as_str(), "self" | "cls" | "this"))
            && given.iter().all(|g| g.at != super::flow::OBJECT);
        let at = |p: &super::facts::Takes| if plain_self && p.at != super::flow::REST { p.at + 1 } else { p.at };
        takes.iter().filter_map(|p| {
            let shared = takes.iter().filter(|t| t.at == p.at).count() > 1;
            let g = given.iter().find(|g| g.key.as_deref() == Some(&p.key)).or_else(|| given.iter().find(|g| g.key.is_none() && g.at == at(p) && !shared))?;
            (!super::cost::nothing(&g.text)).then_some((p.name.as_str(), g))
        }).collect()
    }

    fn link(&mut self) {
        let mut nodes: HashMap<(u32, u32), F> = HashMap::new();
        let mut names: HashMap<&str, Vec<F>> = HashMap::new();
        for (i, file) in self.files.iter().enumerate() {
            for (j, f) in file.funs.iter().enumerate() {
                nodes.insert((i as u32, f.node), self.first[i] + j);
                if !f.name.is_empty() {
                    names.entry(&f.name).or_default().push(self.first[i] + j);
                }
            }
        }
        names.retain(|_, same| same.len() <= SHARED);
        // `shop.web.server`, `./server`, `@/lib/server`: files whose path ends so.
        let stem = |p: &str| {
            let p = p.rsplit_once('.').filter(|x| !x.1.contains('/')).map_or(p, |x| x.0);
            p.trim_end_matches("/__init__").trim_end_matches("/index").trim_end_matches("/mod").replace('/', ".")
        };
        let stems: Vec<String> = self.files.iter().map(|f| stem(&f.path)).collect();
        let (mut edges, mut started): (Vec<Edge>, Vec<(F, Start)>) = Default::default();
        // What each call runs, and the functions handed to calls.
        let mut runs: HashMap<(usize, u32), Vec<F>> = HashMap::new();
        let mut handed: Vec<(usize, usize, F)> = Vec::new();
        // The elements of a named collection, and the sites that run them.
        let mut elems_const: HashMap<F, Vec<F>> = HashMap::new();
        let mut elems_local: HashMap<(usize, usize, String), Vec<F>> = HashMap::new();
        let mut pending: Vec<(F, usize, usize)> = Vec::new();
        for (i, file) in self.files.iter().enumerate() {
            for (k, s) in file.sites.iter().enumerate() {
                let from = self.first[i] + s.at.fun;
                let mut to: Vec<F> = s.to.iter().filter_map(|(f, n)| nodes.get(&(if *f == HERE { i as u32 } else { *f }, *n)).copied()).collect();
                if to.is_empty() && !s.name.is_empty() && s.recv != IMPLIED {
                    let all: Vec<F> = names.get(s.name.as_str()).map_or(&[][..], Vec::as_slice).iter().copied().filter(|f| family(self.files[self.place(*f).0].lang) == family(file.lang)).collect();
                    let here: Vec<F> = all.iter().copied().filter(|f| self.place(*f).0 == i && (*f != from || s.start.is_some())).collect();
                    let own = s.recv.is_empty() || matches!(s.recv.as_str(), "self" | "this");
                    // A name in scope: the one written in this function, then
                    // in the ones around it, then the module. Another
                    // function's closure of the same name is not this one.
                    let scoped: Vec<F> = if own {
                        let from_local = self.place(from).1;
                        let mut chain: Vec<usize> = Vec::new();
                        let mut at = Some(from_local);
                        while let Some(x) = at {
                            if chain.contains(&x) || chain.len() >= 6 {
                                break;
                            }
                            chain.push(x);
                            at = self.files[i].funs[x].inside;
                        }
                        let mut pick: Vec<F> = Vec::new();
                        for want in &chain {
                            pick = all.iter().copied().filter(|f| self.place(*f).0 == i && self.fun(*f).inside == Some(*want) && (*f != from || s.start.is_some())).collect();
                            if !pick.is_empty() {
                                break;
                            }
                        }
                        pick
                    } else {
                        Vec::new()
                    };
                    let here = if scoped.len() == 1 { scoped } else { here };
                    let root = s.recv.split('.').next().unwrap_or("");
                    let import = file.imports.get(if own { s.name.as_str() } else { root });
                    let there = |module: &str, name: &str, told_again: bool| -> Vec<F> {
                        let tail = module.rsplit(['/', '.', '\\', ':']).find(|x| !x.is_empty()).unwrap_or(module);
                        let all: Vec<F> = names.get(name).map_or(&[][..], Vec::as_slice).iter().copied().filter(|f| family(self.files[self.place(*f).0].lang) == family(file.lang)).collect();
                        let near: Vec<F> = all.iter().copied().filter(|f| stems[self.place(*f).0].rsplit('.').next() == Some(tail)).collect();
                        // Told again by the front of a package. A receiver that
                        // is an imported type, or a value of a library, is not
                        // the one method of that name elsewhere.
                        if told_again && near.is_empty() && all.len() == 1 { all.to_vec() } else { near }
                    };
                    to = match import {
                        _ if own && here.len() == 1 => here,
                        Some((module, name)) if own => there(module, name, true),
                        Some((module, name)) => {
                            let inside = there(module, &s.name, false);
                            if inside.is_empty() { there(&format!("{module}.{name}"), &s.name, false) } else { inside }
                        }
                        // A method that only one class has.
                        None if !own && !s.mention && all.len() == 1 && (crate::size::words(&s.name).len() > 1 || named_class(root, &self.fun(all[0]).full)) && self.fun(all[0]).full != s.name && !stranger(&s.recv, &self.fun(all[0]).full) => all.to_vec(),
                        // Handed over under its own name, `save({ readAll })`, or from `import(…).then((m) => m.start())`.
                        None if (own || matches!(root, "m" | "mod" | "module")) && !s.mention && all.len() == 1 && crate::size::words(&s.name).len() > 1 => all.to_vec(),
                        None => Vec::new(),
                    };
                    if to.len() > 3 {
                        to.clear();
                    }
                }
                if !s.mention {
                    runs.insert((i, s.at.node), to.clone());
                }
                if !s.mention && matches!(s.thru, Some(Thru::Const(_)) | Some(Thru::Local(_)) | Some(Thru::Sub(_))) {
                    pending.push((from, i, k));
                }
                for t in to {
                    match &s.thru {
                        Some(Thru::Const(_)) if self.fun(from).constant => {
                            let v = elems_const.entry(from).or_default();
                            if !v.contains(&t) {
                                v.push(t);
                            }
                        }
                        Some(Thru::Local(n)) => {
                            // Standing in a local collection runs none of them:
                            // only going through it and calling each one does.
                            let v = elems_local.entry((i, s.at.fun, n.clone())).or_default();
                            if !v.contains(&t) {
                                v.push(t);
                            }
                            continue;
                        }
                        _ => {}
                    }
                    if s.into.is_some() && s.start.is_none() {
                        handed.push((i, k, t));
                    }
                    if s.into.as_ref().is_some_and(|x| x.only) {
                        continue;
                    }
                    if let Some(start) = &s.start {
                        started.push((t, start.clone()));
                    } else if !s.mention && self.fun(t).lambda && !self.fun(t).starts.is_empty() {
                        // `{ onclick: run(() => show(id)) }`: `fn(e)` inside `run` calls it, but on that event, not where `run` is called.
                    } else if t != from {
                        edges.push(Edge { from, to: t, file: i as u32, site: k as u32, giver: None });
                    }
                }
            }
        }
        let elements = |i: usize, fun_local: usize, thru: &Thru| -> Vec<F> {
            let local = |name: &str| -> Vec<F> {
                let mut out: Vec<F> = Vec::new();
                let (mut cur, mut seen) = (Some(fun_local), Vec::new());
                while let Some(c) = cur {
                    if seen.contains(&c) {
                        break;
                    }
                    seen.push(c);
                    if let Some(v) = elems_local.get(&(i, c, name.to_owned())) {
                        for t in v {
                            if !out.contains(t) {
                                out.push(*t);
                            }
                        }
                    }
                    cur = self.files[i].funs.get(c).and_then(|f| f.inside);
                }
                out
            };
            match thru {
                Thru::Param(_) => Vec::new(),
                Thru::Local(name) => local(name),
                Thru::Const(name) | Thru::Sub(name) => {
                    if let Some(c) = self.files[i].funs.iter().position(|f| f.constant && &f.name == name) {
                        return elems_const.get(&(self.first[i] + c)).cloned().unwrap_or_default();
                    }
                    if let Some((module, orig)) = self.files[i].imports.get(name.as_str()) {
                        let tail = module.rsplit(['/', '.', '\\', ':']).find(|x| !x.is_empty()).unwrap_or(module);
                        let cand: Vec<F> = names.get(orig.as_str()).map_or(&[][..], Vec::as_slice).iter().copied().filter(|f| self.fun(*f).constant && family(self.files[self.place(*f).0].lang) == family(self.files[i].lang)).collect();
                        let near: Vec<F> = cand.iter().copied().filter(|f| stems[self.place(*f).0].rsplit('.').next() == Some(tail)).collect();
                        if near.len() == 1 {
                            return elems_const.get(&near[0]).cloned().unwrap_or_default();
                        }
                        if cand.len() == 1 {
                            return elems_const.get(&cand[0]).cloned().unwrap_or_default();
                        }
                    }
                    local(name)
                }
            }
        };
        for (from, i, k) in pending {
            let s = &self.files[i].sites[k];
            let Some(thru) = &s.thru else { continue };
            for t in elements(i, s.at.fun, thru) {
                if t != from {
                    edges.push(Edge { from, to: t, file: i as u32, site: k as u32, giver: None });
                }
            }
        }
        self.handed(&runs, &handed, &elems_const, &mut edges, &mut started);
        // One invocation site, one edge to each function it runs: a call
        // written once is not several runs, however the closure was given.
        let mut seen: HashMap<(F, F, u32, u32), usize> = HashMap::new();
        let mut kept: Vec<Edge> = Vec::with_capacity(edges.len());
        for e in edges {
            match seen.get(&(e.from, e.to, e.file, e.site)) {
                Some(&at) => {
                    if kept[at].giver.is_none() && e.giver.is_some() {
                        kept[at] = e;
                    }
                }
                None => {
                    seen.insert((e.from, e.to, e.file, e.site), kept.len());
                    kept.push(e);
                }
            }
        }
        let edges = kept;
        for (i, e) in edges.iter().enumerate() {
            self.out[e.from].push(i as u32);
            self.into[e.to].push(i as u32);
        }
        self.edges = edges;
        for (f, s) in started {
            let (file, fun) = self.place(f);
            self.files[file].funs[fun].starts.push(s);
        }
    }

    /// `createLoop({ render: draw })`: `draw` runs where `createLoop` calls
    /// `render`, or as often as what it gives `render` to.
    fn handed(&self, runs: &HashMap<(usize, u32), Vec<F>>, handed: &[(usize, usize, F)], elems: &HashMap<F, Vec<F>>, edges: &mut Vec<Edge>, started: &mut Vec<(F, Start)>) {
        for (i, k, given) in handed {
            let Some(into) = &self.files[*i].sites[*k].into else { continue };
            let giver = self.id(*i, self.files[*i].sites[*k].at.fun);
            for g in runs.get(&(*i, into.call)).into_iter().flatten() {
                let taken = self.fun(*g).takes.iter().find(|p| p.at == into.at && into.key.as_ref().is_none_or(|k| *k == p.key) || into.key.as_deref() == Some(&p.key));
                let Some(name) = taken.map(|p| p.name.as_str()) else { continue };
                let (file, fun) = self.place(*g);
                let within = |mut f: usize| (0..6).any(|_| f == fun || self.files[file].funs[f].inside.is_some_and(|up| { f = up; f == fun }));
                for (n, s) in self.files[file].sites.iter().enumerate().filter(|(_, s)| s.name == name && matches!(s.recv.as_str(), "" | "this" | "self") && within(s.at.fun)) {
                    let from = self.first[file] + s.at.fun;
                    match &s.start {
                        Some(start) => started.push((*given, start.clone())),
                        None if !s.mention && from != *given => edges.push(Edge { from, to: *given, file: file as u32, site: n as u32, giver: Some(giver) }),
                        None => {}
                    }
                }
                // A collection given for a parameter, gone through and called
                // there: its elements run at those calls.
                for (n, s) in self.files[file].sites.iter().enumerate().filter(|(_, s)| !s.mention && matches!(&s.thru, Some(Thru::Param(p)) if p.as_str() == name) && within(s.at.fun)) {
                    let from = self.first[file] + s.at.fun;
                    for t in elems.get(given).into_iter().flatten() {
                        if from != *t {
                            edges.push(Edge { from, to: *t, file: file as u32, site: n as u32, giver: Some(giver) });
                        }
                    }
                }
            }
        }
    }

    /// A folder walk by name alone, whose function the project defines, is judged by its body.
    fn judged(&mut self) {
        const LIBRARY: &[&str] = &["os", "fs", "filepath", "glob", "Dir", "Directory", "Files", "File", "Path", "FileManager", "io", "ioutil", "promises", "fsp", "path"];
        let mut nodes: HashMap<(u32, u32), F> = HashMap::new();
        for (i, file) in self.files.iter().enumerate() {
            for (j, f) in file.funs.iter().enumerate() {
                nodes.insert((i as u32, f.node), self.first[i] + j);
            }
        }
        let mut gone: HashSet<(usize, u32)> = HashSet::new();
        for (i, file) in self.files.iter().enumerate() {
            for w in &file.costly {
                if !matches!(w.work, Work::WalkFiles | Work::ListFiles) {
                    continue;
                }
                let Some(s) = file.sites.iter().find(|s| !s.mention && s.at.node == w.at.node) else { continue };
                if s.recv.split(['.', ':', '\\', '/']).any(|p| LIBRARY.contains(&p)) {
                    continue;
                }
                if s.to.iter().any(|(f, n)| nodes.contains_key(&(if *f == HERE { i as u32 } else { *f }, *n))) {
                    gone.insert((i, w.at.node));
                }
            }
        }
        if !gone.is_empty() {
            for (i, file) in self.files.iter_mut().enumerate() {
                file.costly.retain(|w| !gone.contains(&(i, w.at.node)));
            }
        }
    }

    fn beat(&mut self) {
        let n = self.beats.len();
        let mut now: Vec<F> = Vec::new();
        for f in 0..n {
            let fun = self.fun(f);
            let best = fun.starts.iter().max_by(|a, b| a.when.rate().total_cmp(&b.when.rate()));
            let top = self.place(f).1 == 0;
            let (when, said) = match best {
                Some(s) => (s.when, s.said.clone()),
                None if top => (When::Once, String::new()),
                None => continue,
            };
            self.beats[f] = Some(Beat { rate: when.rate(), when, said, paced: false, path: vec![f], loops: Vec::new() });
            now.push(f);
        }
        // Loops that wait are starts of their own.
        for e in 0..self.edges.len() {
            let edge = self.edges[e].clone();
            let at = self.at(&edge);
            if let Some(pace) = at.pace.filter(|_| !at.once) {
                let own = At { turns: Vec::new(), ..at.clone() };
                let sub = matches!(self.files[edge.file as usize].sites[edge.site as usize].thru, Some(Thru::Sub(_)));
                let beat = self.paced(edge.from, pace, if self.fun(edge.to).constant || sub { &own } else { at });
                self.raise(edge.to, beat, &mut now);
            }
        }
        // What each function gives to others to run: a function keeps one beat, and it may be that of another giver.
        let mut gives: HashMap<F, Vec<usize>> = HashMap::new();
        for (e, edge) in self.edges.iter().enumerate() {
            if let Some(giver) = edge.giver {
                gives.entry(giver).or_default().push(e);
            }
        }
        for _ in 0..LONGEST {
            for f in std::mem::take(&mut now) {
                let Some(beat) = self.beats[f].clone() else { continue };
                for e in self.out[f].clone() {
                    let edge = self.edges[e as usize].clone();
                    let at = self.at(&edge).clone();
                    // The value of a constant is computed when the file is loaded.
                    let made = self.fun(f).constant && !self.files[edge.file as usize].sites[edge.site as usize].mention;
                    if made || at.pace.is_some() || beat.path.contains(&edge.to) || beat.path.len() >= LONGEST {
                        continue;
                    }
                    // A call of a parameter runs a closure somebody gave it.
                    // It stands in this chain unless the chain itself gave
                    // this same call another closure: the nearest giver of
                    // this call in the chain gave a different one. A giver
                    // at the module, anywhere before in the chain, or not
                    // seen in it at all (a loop that runs for everybody)
                    // leaves it standing.
                    if edge.giver.is_some() && self.gave_another(&beat, &edge) {
                        continue;
                    }
                    if edge.giver.is_some() && beat.path.len() > 1 {
                        let prev = beat.path[beat.path.len() - 2];
                        let called = self.out[prev].iter().any(|i| {
                            let ce = &self.edges[*i as usize];
                            ce.to == f && !self.files[ce.file as usize].sites[ce.site as usize].mention
                        });
                        if !called {
                            continue;
                        }
                    }
                    // `PROJECTORS[name](…)` for each name runs each of them once.
                    let sub = matches!(self.files[edge.file as usize].sites[edge.site as usize].thru, Some(Thru::Sub(_)));
                    let next = if self.fun(edge.to).constant || sub { beat.clone() } else { self.under(&beat, edge.from, &at) };
                    self.raise(edge.to, next, &mut now);
                }
                for e in gives.get(&f).into_iter().flatten() {
                    let edge = self.edges[*e].clone();
                    let (at, called) = (self.at(&edge).clone(), self.out[f].iter().map(|c| self.edges[*c as usize].clone()).find(|c| c.to == edge.from));
                    let Some(call) = called.filter(|_| at.pace.is_none() && !beat.path.contains(&edge.from) && !beat.path.contains(&edge.to) && beat.path.len() + 1 < LONGEST) else { continue };
                    if self.at(&call).pace.is_some() || self.beats[edge.from].as_ref().is_none_or(|b| !self.gave_another(b, &edge)) {
                        continue;
                    }
                    let mut through = self.under(&beat, f, self.at(&call));
                    through.path.push(edge.from);
                    let next = self.under(&through, edge.from, &at);
                    self.raise(edge.to, next, &mut now);
                }
            }
            if now.is_empty() {
                break;
            }
        }
    }

    fn paced(&self, from: F, pace: Pace, at: &At) -> Beat {
        let (when, said) = match pace {
            Pace::Timer(s) => (When::Timer(s), String::new()),
            Pace::Event => (When::Message, "event".to_owned()),
        };
        let base = Beat { rate: when.rate(), when, said, paced: true, path: vec![from], loops: Vec::new() };
        self.under(&base, from, at)
    }

    /// The beat of what stands at `at`, in a function that runs at `beat`.
    fn under(&self, beat: &Beat, from: F, at: &At) -> Beat {
        let mut b = beat.clone();
        // Under an answer let go by age the work runs again then: no loop
        // and no pace of the way here stands, only the age.
        if self.fun(from).aged {
            b.loops.clear();
            b.when = When::Message;
            b.said = "each time its age is over".to_owned();
            b.rate = When::Message.rate();
            b.paced = false;
        } else if self.fun(from).fixed_key {
            // Under an answer kept for one key the work runs once, however often
            // the way here repeats: no loop and no pace of it stands.
            b.loops.clear();
            if matches!(b.when, When::Timer(_)) {
                b.when = When::Once;
                b.rate = When::Once.rate();
                b.paced = false;
            }
        } else {
            b.loops.extend(at.turns.iter().rev().filter(|t| !t.over.is_empty()).map(|t| (from, t.over.clone(), t.stops)));
        }
        b.rate *= turns(at) * if at.once { 0.001 } else if at.rare { 0.01 } else { 1.0 };
        // An effect runs when the component is shown.
        if at.once && b.when == When::Render {
            b.when = When::Open;
            b.rate = b.when.rate();
        }
        b
    }

    fn raise(&mut self, to: F, mut beat: Beat, now: &mut Vec<F>) {
        beat.path.push(to);
        // One function in ten calls is not worth another path.
        if self.beats[to].as_ref().is_none_or(|b| b.rate * 1.01 < beat.rate) {
            self.beats[to] = Some(beat);
            now.push(to);
        }
    }

    /// How often what stands at `at` runs; `None` when nobody is seen calling.
    pub fn runs(&self, file: usize, at: &At) -> Option<Beat> {
        let f = self.id(file, at.fun);
        match at.pace {
            Some(p) => Some(self.paced(f, p, at)),
            None => self.beats[f].as_ref().map(|b| self.under(b, f, at)),
        }
    }
}
