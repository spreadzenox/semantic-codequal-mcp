//! What one run of each function costs, with the size of what it is given
//! followed from the callers down.
use super::facts::{Ask, At};
use super::flow::{Given, Like};
use super::link::{Edge, Web, F};
use super::starts::When;
use super::stores::Stores;
use super::twice::writes_call;
use super::work::Work;
use crate::base::{Base, Engine};
use crate::size::Level;
use sci_uast::NodeId;
use std::collections::{HashMap, HashSet};

const KEEPS: &str = "gives the rows that the app keeps";

/// Milliseconds of one turn that does nothing special.
const TURN: f64 = 0.0003;

/// `load(None)` leaves the function to its default.
pub fn nothing(text: &str) -> bool {
    matches!(text, "None" | "null" | "undefined" | "nil")
}

/// Turns of a loop, on the low side: a name alone does not make thousands.
pub fn count(l: Level) -> f64 {
    match l {
        Level::Fixed => 3.0,
        Level::Few => 4.0,
        Level::Unknown => 5.0,
        Level::Many => 40.0,
        Level::Data => 2000.0,
    }
}

/// `listEntries`, `loadAllNotes`: gives back rows, not one or their number.
fn lists(name: &str) -> bool {
    let w = crate::size::words(name);
    let (Some(first), Some(last)) = (w.first(), w.last()) else { return false };
    let one = w.iter().any(|w| matches!(w.as_str(), "count" | "latest" | "last" | "first" | "one" | "has" | "is" | "delete" | "update"));
    !one && matches!(first.as_str(), "list" | "get" | "read" | "load" | "fetch" | "all" | "query" | "find" | "use") && last.ends_with('s') || !one && w.iter().any(|w| w == "all" || w == "list")
}

pub struct Costs<'a> {
    pub web: &'a Web,
    calls: HashMap<(u32, NodeId), Vec<u32>>,
    /// What a parameter is given, when that is more than its name says.
    sizes: HashMap<(F, String), (Level, String)>,
    gives: Vec<(Level, String)>,
    pub ms: Vec<f64>,
    /// Its answer depends on what is stored somewhere.
    pub reads: Vec<bool>,
    /// It changes what is stored: two runs are two acts.
    pub acts: Vec<bool>,
    /// It starts another program, which may change anything.
    starts: Vec<bool>,
    /// Where each function changes what is stored, or starts a program, by itself.
    changes: Vec<Vec<NodeId>>,
    told_all: HashSet<(F, String)>,
}

impl<'a> Costs<'a> {
    pub fn new(web: &'a Web, base: &Base, stores: &Stores) -> Costs<'a> {
        let n = web.beats.len();
        let mut calls: HashMap<(u32, NodeId), Vec<u32>> = HashMap::new();
        for (i, e) in web.edges.iter().enumerate() {
            let s = &web.files[e.file as usize].sites[e.site as usize];
            if !s.mention {
                calls.entry((e.file, s.at.node)).or_default().push(i as u32);
            }
        }
        let gives = (0..n).map(|f| web.fun(f).gives.as_ref().map_or((Level::Unknown, String::new()), |g| (g.0, g.1.clone()))).collect();
        let mut c = Costs { web, calls, sizes: HashMap::new(), gives, ms: vec![0.0; n], reads: vec![false; n], acts: vec![false; n], starts: vec![false; n], changes: vec![Vec::new(); n], told_all: HashSet::new() };
        c.rows();
        for _ in 0..4 {
            c.answers();
            c.params();
        }
        c.add(base, stores);
        c
    }

    /// Whether what `what` reads may have changed between these two calls of one function.
    pub fn changed(&self, what: F, a: &Edge, b: &Edge) -> bool {
        let (x, y) = (self.web.at(a).node, self.web.at(b).node);
        let between = |n: NodeId| x.min(y) < n && n < x.max(y);
        let (file, fun) = self.web.place(a.from);
        self.changes[a.from].iter().any(|n| between(*n))
            || self.web.files[file].sites.iter().any(|s| s.at.fun == fun && !s.mention && writes_call(&s.name, &s.recv) && between(s.at.node))
            || self.web.out[a.from].iter().map(|e| &self.web.edges[*e as usize]).any(|e| {
                let s = &self.web.files[e.file as usize].sites[e.site as usize];
                e.to != what && (self.acts[e.to] || self.starts[e.to] || writes_call(&s.name, &s.recv)) && between(self.web.at(e).node)
            })
    }

    /// Functions that give back what the device keeps.
    fn rows(&mut self) {
        let mut holds = vec![false; self.gives.len()];
        for (i, file) in self.web.files.iter().enumerate() {
            file.costly.iter().filter(|c| c.work == Work::Rows).for_each(|c| holds[self.web.id(i, c.at.fun)] = true);
        }
        for _ in 0..3 {
            for e in &self.web.edges {
                holds[e.from] |= holds[e.to];
            }
        }
        for f in 0..holds.len() {
            if holds[f] && lists(&self.web.fun(f).name) {
                self.gives[f] = (Level::Data, format!("`{}` {KEEPS}", self.web.name(f)));
            }
        }
    }

    /// `{ limit: 30 }`: no more than that, whatever the store holds.
    fn most(&self, e: &Edge) -> Option<u32> {
        let given = &self.web.files[e.file as usize].sites[e.site as usize].given;
        given.iter().filter(|g| matches!(g.key.as_deref(), Some("limit" | "take" | "max" | "first" | "count" | "size"))).find_map(|g| g.text.parse().ok()).filter(|n| *n <= 500)
    }

    /// Reads the rows kept on the device, as many as there are.
    pub fn device(&self, e: &Edge) -> bool {
        let site = &self.web.files[e.file as usize].sites[e.site as usize];
        let limit = site.given.iter().find(|g| g.key.as_deref() == Some("limit"));
        // The last month is no more next year.
        let window = site.given.iter().any(|g| matches!(g.key.as_deref(), Some("since" | "from" | "after" | "start" | "range" | "day" | "date")));
        !window && !site.mention && self.device_below(e.to) && limit.map_or(site.args == 0, |g| g.text == "Infinity" || g.text.replace('_', "").parse::<f64>().is_ok_and(|n| n >= 5000.0))
    }

    /// Gives back rows that the device keeps, by its own hand.
    pub fn device_below(&self, f: F) -> bool {
        self.gives[f].1.ends_with(KEEPS)
    }

    pub fn bound<'b>(&'b self, e: &Edge) -> Vec<(&'b str, &'b Given)> {
        self.web.bound(e)
    }

    /// How large something is, once what others know is added.
    pub fn size(&self, f: F, level: Level, why: &str, like: &Like) -> (Level, String) {
        self.size_in(f, level, why, like, 0)
    }

    fn size_in(&self, f: F, level: Level, why: &str, like: &Like, depth: u32) -> (Level, String) {
        // A bar of progress does not make thousands.
        let level = if why.starts_with("the code already") { level.min(Level::Many) } else { level };
        let own = (level, why.to_owned());
        if matches!(level, Level::Fixed | Level::Few | Level::Data) || depth > 4 {
            return own;
        }
        let more = match like {
            Like::Nothing => None,
            Like::Param(p) => self.around(f).into_iter().find_map(|g| self.sizes.get(&(g, p.clone())).cloned()),
            Like::Call(node) => self.calls.get(&(self.web.place(f).0 as u32, *node)).into_iter().flatten().map(|e| &self.web.edges[*e as usize]).map(|e| {
                if let Some(n) = self.most(e) {
                    return (if n < 50 { Level::Few } else { Level::Many }, format!("at most {n} are read"));
                }
                match self.web.fun(e.to).gives.as_ref().map(|g| &g.2).filter(|_| self.gives[e.to].0 < Level::Data) {
                    // It gives back about what it was given.
                    Some(Like::Param(p)) => self.bound(e).into_iter().find(|(n, _)| n == p).map_or_else(|| self.gives[e.to].clone(), |(_, g)| self.size_in(e.from, g.level, &g.why, &g.like, depth + 1)),
                    _ => self.gives[e.to].clone(),
                }
            }).max_by_key(|s| s.0),
        };
        more.filter(|m| m.0 > level).unwrap_or(own)
    }

    /// A lambda sees what the functions around it are given.
    fn around(&self, f: F) -> Vec<F> {
        let mut out = vec![f];
        let mut at = f;
        while let Some(up) = self.web.fun(at).inside {
            at = self.web.id(self.web.place(f).0, up);
            out.push(at);
        }
        out
    }

    /// For whoever checks the estimate: milliseconds, long parameters, answer.
    pub fn told(&self, f: F) -> (f64, Vec<(String, Level)>, Level) {
        let given = self.web.fun(f).takes.iter().filter_map(|p| Some((p.name.clone(), self.sizes.get(&(f, p.name.clone()))?.0))).collect();
        (self.ms[f], given, self.gives[f].0)
    }

    fn answers(&mut self) {
        for f in 0..self.gives.len() {
            if self.gives[f].0 == Level::Data {
                continue;
            }
            if let Some((level, why, like)) = self.web.fun(f).gives.clone() {
                self.gives[f] = self.size(f, level, &why, &like);
            }
        }
    }

    fn params(&mut self) {
        let mut more: Vec<((F, String), (Level, String))> = Vec::new();
        for e in &self.web.edges {
            if self.web.files[e.file as usize].sites[e.site as usize].mention {
                continue;
            }
            for (name, g) in self.bound(e) {
                let s = self.size(e.from, g.level, &g.why, &g.like);
                if s.0 >= Level::Many {
                    more.push(((e.to, name.to_owned()), s));
                }
            }
        }
        for (k, s) in more {
            let old = self.sizes.entry(k).or_insert_with(|| s.clone());
            if old.0 < s.0 {
                *old = s;
            }
        }
    }

    /// The turns around a place, and why there are so many.
    pub fn turns(&self, f: F, at: &At) -> (f64, String) {
        let (mut n, mut top) = (1.0f64, (Level::Fixed, String::new()));
        for t in at.turns.iter().filter(|t| !t.over.is_empty()) {
            let s = self.size(f, t.level, &t.why, &t.like);
            n *= count(s.0);
            if s.0 > top.0 {
                top = s;
            }
        }
        (n.min(1e7), top.1)
    }

    /// A function that a frame, a click or a page runs by itself.
    pub fn apart(&self, f: F) -> bool {
        self.web.fun(f).starts.iter().any(|s| s.when != When::Once)
    }

    /// Every caller gives what this work would replace.
    pub fn spared(&self, f: F, at: &At) -> bool {
        at.unless.iter().any(|p| self.told_all.contains(&(f, p.clone())))
    }

    /// The parameters that all the callers give.
    fn always(&self) -> HashSet<(F, String)> {
        let mut out = HashSet::new();
        for f in 0..self.gives.len() {
            let calls: Vec<Vec<&str>> = self.web.into[f].iter().map(|e| self.bound(&self.web.edges[*e as usize]).into_iter().map(|b| b.0).collect()).collect();
            if !calls.is_empty() {
                out.extend(self.web.fun(f).takes.iter().filter(|p| calls.iter().all(|c| c.contains(&p.name.as_str()))).map(|p| (f, p.name.clone())));
            }
        }
        out
    }

    fn add(&mut self, base: &Base, stores: &Stores) {
        self.told_all = self.always();
        let n = self.ms.len();
        let ask = if base.engine == Engine::Sqlite { 0.2 } else { 1.0 };
        let mut own = vec![0.0f64; n];
        for (i, file) in self.web.files.iter().enumerate() {
            for r in &file.rounds {
                let f = self.web.id(i, r.at.fun);
                own[f] += self.turns(f, &r.at).0 * TURN;
            }
            for c in file.costly.iter().filter(|c| !c.at.once && !c.at.rare) {
                let f = self.web.id(i, c.at.fun);
                let http_write = c.work == Work::Http && ["post", "Post", "put", "patch", "delete", "POST", "PUT", "PATCH", "DELETE"].iter().any(|w| c.text.contains(w));
                if matches!(c.work, Work::Spawn | Work::WriteFile | Work::Append | Work::StoreWrite) || http_write {
                    self.changes[f].push(c.at.node);
                    self.starts[f] |= c.work == Work::Spawn;
                }
                if self.spared(f, &c.at) {
                    continue;
                }
                own[f] += self.turns(f, &c.at).0.min(200.0) * c.work.cost();
                self.reads[f] |= !matches!(c.work, Work::ParseText | Work::ParseYaml | Work::Copy);
                self.acts[f] |= matches!(c.work, Work::WriteFile | Work::Append | Work::StoreWrite);
                self.acts[f] |= http_write;
            }
            // `cache.delete(key)` looks like a library of databases: only the tables of the project count.
            let known = |a: &Ask| !a.orm || std::iter::once(&a.said.into).chain(a.said.blocks.iter().flat_map(|b| &b.from).map(|f| &f.name)).any(|n| base.table(n).is_some());
            for a in file.asks.iter().filter(|a| !a.at.once && known(a)) {
                let f = self.web.id(i, a.at.fun);
                own[f] += self.turns(f, &a.at).0.min(200.0) * ask;
                self.reads[f] = true;
                self.acts[f] |= a.said.verb != crate::base::sql::Verb::Select;
                if a.said.verb != crate::base::sql::Verb::Select {
                    self.changes[f].push(a.at.node);
                }
            }
        }
        for (f, t, (_, at)) in stores.read(self.web) {
            own[f] += self.turns(f, at).0.min(200.0) * t.ms();
            self.reads[f] = true;
        }
        self.ms = own.clone();
        let edges: Vec<(F, F, f64)> = self.web.edges.iter().filter_map(|e| {
            let at = self.web.at(e);
            (!at.once && !at.rare && !self.spared(e.from, at) && at.pace.is_none() && !self.apart(e.to)).then(|| (e.from, e.to, self.turns(e.from, at).0.min(5000.0) * if self.web.fun(e.to).kept { 0.01 } else { 1.0 }))
        }).collect();
        for _ in 0..6 {
            let mut next = own.clone();
            for (from, to, times) in &edges {
                next[*from] = (next[*from] + times * self.ms[*to]).min(20_000.0);
                self.reads[*from] = self.reads[*from] || self.reads[*to];
                self.acts[*from] = self.acts[*from] || self.acts[*to];
                self.starts[*from] = self.starts[*from] || self.starts[*to];
            }
            self.ms = next;
        }
    }
}
