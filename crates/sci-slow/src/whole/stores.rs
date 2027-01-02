//! Files and settings that the program reads and writes whole: who touches
//! which, followed up the calls until the path is known.
use super::facts::{At, HERE};
use super::flow::Target;
use super::link::{Edge, Web, F};
use super::work::Work;
use std::collections::{HashMap, HashSet};

/// One store as a function touches it, by itself or through what it calls.
#[derive(Clone, Debug)]
pub struct Touch {
    pub spot: Target,
    /// The file whose names the path uses; `None` for a constant of the project.
    scope: Option<usize>,
    pub reads: bool,
    pub writes: bool,
    /// Kept by the browser or the phone, not in a file.
    pub page: bool,
    /// Where the path became known: the file, and the place in it.
    pub seat: Option<(usize, At)>,
}

pub struct Stores {
    pub of: Vec<Vec<Touch>>,
    written: HashSet<Key>,
    /// Every known write cuts it to a fixed number first: it does not grow.
    bounded: HashSet<Key>,
    /// Some known write does not: it may grow, whatever the others do.
    unbounded: HashSet<Key>,
    /// Read, given one element more and written again by one function.
    changed: HashSet<Key>,
    /// Constants of several files: `STORAGE_KEY` is another one in each.
    named: HashMap<String, Vec<usize>>,
}

type Key = (String, Option<usize>);

/// Files that hold a handful of values, however long the program runs.
const LITTLE: &[&str] = &["secret", "secrets", "token", "tokens", "key", "credential", "credentials", "config", "configs", "configuration", "setting", "settings", "preference", "preferences", "prefs", "option", "options", "lock", "pid", "version", "theme", "cookie", "cookies", "cursor", "offset", "heartbeat", "timestamp", "stamp", "port", "mode", "locale", "language", "manifest", "env"];

/// Named like a setting: `CONFIG_FILE`, `data / ".secret"`, never `CONFIG_DIR / "jobs.json"`.
/// `STORAGE_KEY` says nothing of what is kept under it.
fn little(text: &str, page: bool) -> bool {
    crate::size::words(last(text)).iter().any(|w| LITTLE.contains(&w.as_str()) && !(page && w == "key"))
}

/// `jobs` of `DATA / "jobs.json"`.
fn last(text: &str) -> &str {
    let last = text.split(['"', '\'', '`']).filter(|s| s.chars().any(char::is_alphabetic) && !s.contains(['(', ')'])).last().unwrap_or(text);
    let name = last.rsplit(['/', '\\']).next().unwrap_or(last);
    name.split('.').find(|s| !s.is_empty()).unwrap_or(name)
}

/// `JOBS` of `store.JOBS`.
fn word(text: &str) -> &str {
    text.rsplit(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or(text)
}

/// No more for one function: past that it is a program, not a store.
const MOST: usize = 24;

impl Touch {
    fn known(&self) -> bool {
        self.spot.params.is_empty()
    }

    /// Milliseconds to read and parse it once it has grown: about a megabyte
    /// for a file, seldom over a few hundred kilobytes in a browser.
    pub fn ms(&self) -> f64 {
        if self.page { 2.0 } else { 10.0 }
    }

    pub fn key(&self) -> Key {
        (self.spot.text.clone(), self.scope)
    }
}

fn add(to: &mut Vec<Touch>, t: Touch) {
    if let Some(x) = to.iter_mut().find(|x| x.spot == t.spot && x.scope == t.scope) {
        x.reads |= t.reads;
        x.writes |= t.writes;
        x.page |= t.page;
    } else if to.len() < MOST {
        to.push(t);
    }
}

impl Stores {
    pub fn new(web: &Web) -> Stores {
        let mut s = Stores { of: vec![Vec::new(); web.beats.len()], written: HashSet::new(), bounded: HashSet::new(), unbounded: HashSet::new(), changed: HashSet::new(), named: HashMap::new() };
        for (i, file) in web.files.iter().enumerate() {
            file.constants.keys().for_each(|c| s.named.entry(c.clone()).or_default().push(i));
        }
        for (i, file) in web.files.iter().enumerate() {
            for c in file.costly.iter().filter(|c| !c.at.rare) {
                let (reads, writes) = (matches!(c.work, Work::ReadFile | Work::Storage), matches!(c.work, Work::WriteFile | Work::Append | Work::StoreWrite));
                let Some(spot) = c.on.as_ref().filter(|t| (reads || writes) && !t.moves) else { continue };
                let page = matches!(c.work, Work::Storage | Work::StoreWrite);
                // One word kept on the device costs nothing to read: a list is parsed.
                let long = !page || file.costly.iter().any(|p| p.work == Work::ParseText && p.at.fun == c.at.fun);
                let t = Touch { spot: spot.clone(), scope: s.scope(web, &spot.text, i), reads: reads && long && !c.at.once && !c.at.term, writes: writes && c.work != Work::Append, page, seat: None };
                if t.known() {
                    if writes {
                        s.written.insert(t.key());
                        if c.bounded {
                            s.bounded.insert(t.key());
                        } else {
                            s.unbounded.insert(t.key());
                        }
                    }
                    if c.work == Work::Append {
                        s.changed.insert(t.key());
                    }
                }
                let seat = t.known().then(|| (i, c.at.clone()));
                add(&mut s.of[web.id(i, c.at.fun)], Touch { seat, ..t });
            }
        }
        for _ in 0..4 {
            for e in &web.edges {
                if web.at(e).rare {
                    continue;
                }
                for t in s.given(web, e) {
                    if t.known() && t.writes {
                        s.written.insert(t.key());
                    }
                    // What the function called keeps, it reads once.
                    if !web.at(e).once && !web.at(e).term && !web.fun(e.to).kept {
                        add(&mut s.of[e.from], t);
                    }
                }
            }
        }
        // The function where the reading and the writing meet, not those that call it.
        let both = |f: F, k: &Key| s.of[f].iter().any(|t| t.reads && t.writes && t.key() == *k);
        let mut changed = HashSet::new();
        for f in (0..s.of.len()).filter(|f| web.fun(*f).adds) {
            for t in s.of[f].iter().filter(|t| t.known() && t.reads && t.writes) {
                if !web.out[f].iter().any(|e| both(web.edges[*e as usize].to, &t.key())) {
                    changed.insert(t.key());
                }
            }
        }
        s.changed.extend(changed);
        s
    }

    /// Where the names of a path have their meaning; `None` for the whole project.
    fn scope(&self, web: &Web, text: &str, file: usize) -> Option<usize> {
        if text.starts_with(['"', '\'', '`']) {
            return None;
        }
        let word = word(text);
        if !super::facts::constant_name(word) && !self.named.contains_key(word) {
            return Some(file);
        }
        let own = self.named.get(word).filter(|own| own.len() > 1)?;
        let from = web.files[file].imports.get(word).and_then(|(module, _)| {
            let tail = module.rsplit(['/', '.', '\\', ':']).find(|x| !matches!(*x, "" | "js" | "ts"))?;
            own.iter().copied().find(|i| web.files[*i].path.rsplit('/').next().is_some_and(|n| n.split('.').next() == Some(tail)))
        });
        Some(from.unwrap_or(file))
    }

    /// What the call `e` touches, with what it gives for the parameters.
    pub fn given(&self, web: &Web, e: &Edge) -> Vec<Touch> {
        let site = &web.files[e.file as usize].sites[e.site as usize];
        let same = site.to.contains(&(HERE, web.fun(e.to).node)) && site.name.is_empty();
        self.of[e.to].iter().filter_map(|t| {
            if t.known() || same {
                return Some(t.clone());
            }
            if site.mention {
                return None;
            }
            let bound = web.bound(e);
            let mut out = Target { text: t.spot.text.clone(), ..Target::default() };
            for p in &t.spot.params {
                let g = bound.iter().find(|b| b.0 == p)?.1;
                if g.spot.moves || g.spot.text.is_empty() {
                    return None;
                }
                out.text = out.text.replace(&format!("<{p}>"), &g.spot.text);
                out.params.extend(g.spot.params.iter().cloned());
            }
            let known = out.params.is_empty();
            Some(Touch { scope: self.scope(web, &out.text, e.file as usize), spot: out, seat: known.then(|| (e.file as usize, web.at(e).clone())), ..t.clone() })
        }).collect()
    }

    /// Every known write cuts it to a fixed number first.
    pub fn is_bounded(&self, web: &Web, file: usize, c: &super::facts::Costly) -> bool {
        let Some(spot) = &c.on else { return false };
        let key = (spot.text.clone(), self.scope(web, &spot.text, file));
        self.bounded.contains(&key) && !self.unbounded.contains(&key)
    }

    /// The program adds to it: seen at work, or said by its name, `orders.json`.
    pub fn grows(&self, web: &Web, t: &Touch) -> bool {
        if !t.known() || !self.written.contains(&t.key()) {
            return false;
        }
        // Cut to a fixed number before each known write: it stays small,
        // however often the program adds to what it writes.
        if self.bounded.contains(&t.key()) && !self.unbounded.contains(&t.key()) {
            return false;
        }
        // `const FILE = "jobs.json"`: the value says more than the name.
        let text = &t.spot.text;
        let own = self.named.get(word(text)).and_then(|all| t.scope.filter(|s| all.contains(s)).or(all.first().copied()));
        let value = own.filter(|_| !text.contains(['"', '\'', '`'])).and_then(|i| web.files[i].constants.get(word(text))).filter(|v| v.contains(['"', '\'', '`']));
        let names = [Some(text), value];
        let data = |s: &String| {
            let name: Vec<String> = crate::size::words(last(s)).into_iter().filter(|w| !matches!(w.as_str(), "file" | "path" | "filename" | "json" | "data")).collect();
            crate::size::by_name(&name.join("_")).level == crate::size::Level::Many
        };
        !names.iter().flatten().any(|s| little(s, t.page)) && (self.changed.contains(&t.key()) || !t.page && names.iter().flatten().any(|s| data(s)))
    }

    /// The functions where a store that grows is read, with the place.
    pub fn read<'a>(&'a self, web: &'a Web) -> impl Iterator<Item = (F, &'a Touch, &'a (usize, At))> + 'a {
        self.of.iter().enumerate().flat_map(move |(f, all)| {
            all.iter().filter(move |t| t.reads && self.grows(web, t)).filter_map(move |t| {
                let seat = t.seat.as_ref()?;
                (web.id(seat.0, seat.1.fun) == f).then_some((f, t, seat))
            })
        })
    }
}
