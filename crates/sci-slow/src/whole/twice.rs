//! The same thing asked twice in one run, through different functions.
use super::cost::Costs;
use super::facts::{At, HERE};
use super::flow::{Given, Origin};
use super::link::{Edge, F};
use std::collections::HashMap;

/// One function run several times for the same thing by one run of `root`.
#[derive(Clone, Debug)]
pub struct Same {
    pub root: F,
    pub what: F,
    /// Repeated with it, on the same way.
    pub with: Vec<F>,
    pub times: f64,
    /// The calls on the way, from `root` down, for each time.
    pub ways: Vec<Vec<u32>>,
    /// The loop that repeats it, when one does.
    pub over: Option<String>,
    /// That loop is left by a `break` or a `return` of its own.
    pub stops: bool,
}

struct Hit {
    way: Vec<u32>,
    writes: usize,
    times: f64,
    over: Option<String>,
    stops: bool,
}

struct Walk<'a> {
    root: F,
    c: &'a Costs<'a>,
    hits: HashMap<(F, String), Vec<Hit>>,
    left: usize,
    writes: usize,
    fresh: usize,
    least: f64,
}

const DEEP: usize = 6;

/// `left`: the steps that may still be taken, for the whole project.
pub fn same(c: &Costs, root: F, least: f64, left: &mut usize) -> Vec<Same> {
    let most = 30_000.min(*left);
    let mut w = Walk { root, c, hits: HashMap::new(), left: most, writes: 0, fresh: 0, least };
    let env: HashMap<String, String> = c.web.fun(root).takes.iter().map(|p| (p.name.clone(), format!("<{}>", p.name))).collect();
    w.go(root, &env, "", false, false, &mut Vec::new());
    *left -= most - w.left;
    let mut out: Vec<Same> = Vec::new();
    for ((what, _), hits) in w.hits {
        // Each one starts the next: a queue, not a loop.
        if leads(c, what, root) {
            continue;
        }
        let mut best: Vec<&Hit> = Vec::new();
        for h in &hits {
            // Apart from where the ways part, or another function shows it better.
            if best.iter().all(|b| {
                let (ea, eb) = parting(c.web, &b.way, &h.way);
                !same_start(c.web, &b.way, &h.way) && (!c.reads[what] || b.writes == h.writes && !c.changed(what, ea, eb))
            }) {
                best.push(h);
            }
        }
        let looped = best.iter().find(|h| h.times > 1.0);
        let times = best.len() as f64 + looped.map_or(0.0, |h| h.times - 1.0);
        if times >= 2.0 {
            out.push(Same { root, what, with: Vec::new(), times, over: looped.and_then(|h| h.over.clone()), stops: looped.is_some_and(|h| h.stops), ways: best.iter().map(|h| h.way.clone()).collect() });
        }
    }
    out.sort_by(|a, b| (a.what, &a.ways).cmp(&(b.what, &b.ways)));
    out
}

/// Does a run of `from` start `to` again, a few calls further?
fn leads(c: &Costs, from: F, to: F) -> bool {
    let mut seen = vec![from];
    let mut at = 0;
    while at < seen.len() && seen.len() < 60 {
        for i in &c.web.out[seen[at]] {
            let next = c.web.edges[*i as usize].to;
            if next == to {
                return true;
            }
            if !seen.contains(&next) {
                seen.push(next);
            }
        }
        at += 1;
    }
    false
}

/// The edges where two ways part, or the last pair when they do not:
/// what changed between two runs is asked between those calls, not
/// between the calls that start both ways.
fn parting<'a>(web: &'a super::link::Web, a: &[u32], b: &[u32]) -> (&'a Edge, &'a Edge) {
    for (x, y) in a.iter().zip(b.iter()) {
        if x != y {
            return (&web.edges[*x as usize], &web.edges[*y as usize]);
        }
    }
    let (x, y) = (a.last().unwrap_or(&0), b.last().unwrap_or(&0));
    (&web.edges[*x as usize], &web.edges[*y as usize])
}

/// Do the two ways start the same, so that one shows the other? Ways
/// apart from the first edge are apart when the calls where they part
/// are not branches that exclude each other: two calls in the first
/// function are two runs, not one shown twice.
fn same_start(web: &super::link::Web, a: &[u32], b: &[u32]) -> bool {
    for (x, y) in a.iter().zip(b.iter()) {
        if x == y {
            continue;
        }
        let (ea, eb) = (&web.edges[*x as usize], &web.edges[*y as usize]);
        return exclusive(web.at(ea), web.at(eb));
    }
    true
}

/// Does the call at `site` make a new thing each time, so that keeping
/// one answer for every turn would change what runs?
fn maker(web: &super::link::Web, site: &super::facts::Site, to: F) -> bool {
    if site.name == "new" {
        return true;
    }
    let fun = web.fun(to);
    crate::size::words(&fun.name).first().is_some_and(|w| w == "create" || w == "make") && fun.gives.is_some()
}

/// Only one of the two runs.
pub fn exclusive(a: &At, b: &At) -> bool {
    a.arms.iter().any(|x| b.arms.iter().any(|y| x.at == y.at && x.arm != y.arm) || x.leaves && !b.arms.iter().any(|y| x.at == y.at))
        || b.arms.iter().any(|y| y.leaves && !a.arms.iter().any(|x| x.at == y.at) && b.node < a.node)
}

pub(super) fn writes(name: &str) -> bool {
    let w = crate::size::words(name);
    w.first().is_some_and(|w| matches!(w.as_str(), "save" | "write" | "set" | "put" | "update" | "delete" | "insert" | "create" | "add" | "remove" | "upsert" | "store" | "import" | "sync" | "mark" | "record" | "append" | "refresh" | "clear" | "reset" | "ensure" | "init" | "commit" | "execute" | "send" | "move" | "rename" | "push" | "notify" | "upload" | "submit" | "deliver" | "post" | "publish" | "emit" | "enqueue" | "perform" | "dispatch" | "log" | "notice" | "broadcast" | "schedule"))
}

/// A call by a name that writes, unless it only says: `console.log` changes nothing that is read.
pub(super) fn writes_call(name: &str, recv: &str) -> bool {
    writes(name) && recv != "console" && !recv.ends_with(".console")
}

impl Walk<'_> {
    /// What `to` reads from the function around it, as an argument: whether it changes here, and its mark.
    fn cap_of(&self, to: F, env: &HashMap<String, String>, loose: bool) -> (bool, String) {
        let web = self.c.web;
        let this = env.get("this").map_or("this", String::as_str);
        let mut moved = false;
        let mut key = String::new();
        for cap in &web.fun(to).caps {
            match cap {
                Origin::Param(n) => match env.get(n) {
                    Some(s) if !s.contains('?') => key += s,
                    _ => moved = true,
                },
                Origin::Own => {
                    if this.contains('?') {
                        moved = true;
                    } else {
                        key += this;
                    }
                }
                Origin::Moves => moved = true,
                Origin::Here(n) => {
                    if loose {
                        moved = true;
                    } else {
                        key += n;
                    }
                }
            }
            key.push(',');
        }
        (moved, key)
    }

    /// What of `to`'s inputs moves here: its parameters as given below
    /// it, and what it holds from around it.
    fn varying(&self, to: F, env: &HashMap<String, String>, below: Option<&HashMap<String, String>>, loose: bool) -> Vec<Origin> {
        let web = self.c.web;
        let mut out: Vec<Origin> = Vec::new();
        let mut put = |o: &Origin| {
            if !out.contains(o) {
                out.push(o.clone());
            }
        };
        if let Some(below) = below {
            for p in &web.fun(to).takes {
                if below.get(&p.name).is_some_and(|s| s.contains('?')) {
                    put(&Origin::Param(p.name.clone()));
                }
            }
            if below.get("this").is_some_and(|s| s.contains('?')) {
                put(&Origin::Own);
            }
        }
        let this = env.get("this").map_or("this", String::as_str);
        for cap in &web.fun(to).caps {
            let moves = match cap {
                Origin::Param(n) => env.get(n).map_or(true, |s| s.contains('?')),
                Origin::Here(_) => loose,
                Origin::Moves => true,
                Origin::Own => this.contains('?'),
            };
            if moves {
                put(cap);
            }
        }
        out
    }

    /// Does `to` hand any of `varying` to a call of its own? What it
    /// never hands on may change without changing what it runs below it.
    fn hands_on(&self, to: F, varying: &[Origin]) -> bool {
        if varying.is_empty() {
            return false;
        }
        let web = self.c.web;
        let (file, fun) = web.place(to);
        let names: Vec<&str> = varying.iter().filter_map(|o| match o {
            Origin::Param(n) | Origin::Here(n) => Some(n.as_str()),
            _ => None,
        }).collect();
        web.files[file].sites.iter().filter(|s| s.at.fun == fun).any(|s| {
            // A local of `to` may hold what moves: `let source = part.source`.
            s.given.iter().any(|g| g.names.iter().any(|o| varying.contains(o) || matches!(o, Origin::Here(_))))
                || (varying.contains(&Origin::Own) && matches!(s.recv.as_str(), "" | "self" | "this") && !s.mention)
                || (!names.is_empty() && crate::size::words(&s.recv).iter().any(|w| names.contains(&w.as_str())))
        })
    }

    /// `loose`: what `f` is given changes from run to run, and its variables with it.
    /// `stated`: a function on the way reads a state set for each turn.
    fn go(&mut self, f: F, env: &HashMap<String, String>, run: &str, loose: bool, stated: bool, way: &mut Vec<u32>) {
        let web = self.c.web;
        for i in &web.out[f] {
            let e: &Edge = &web.edges[*i as usize];
            let at = web.at(e);
            // Of a table of functions, one is picked.
            if e.to == self.root || web.fun(e.to).constant || at.once || at.rare || at.pace.is_some() || self.c.apart(e.to) || web.fun(e.to).kept || way.len() >= DEEP || self.left == 0 || way.iter().any(|w| web.edges[*w as usize].to == e.to) || at.unless.iter().any(|p| env.get(p).is_some_and(|s| s != "=default")) {
                continue;
            }
            self.left -= 1;
            let site = &web.files[e.file as usize].sites[e.site as usize];
            way.push(*i);
            if site.to.contains(&(HERE, web.fun(e.to).node)) && site.name.is_empty() {
                // In Swift what a closure holds is another thing at each turn of the loop around it.
                let turns = web.files[e.file as usize].lang == sci_uast::Lang::Swift && at.turns.iter().any(|t| !t.over.is_empty());
                let (cap_moved, _) = self.cap_of(e.to, env, loose);
                let next_state = stated || web.fun(e.to).state;
                let unless = at.unless.iter().any(|p| !env.contains_key(p));
                // Behind a test of one value of what moves: some runs only,
                // and so is everything below this call.
                let picked = at.pick.as_ref().is_some_and(|p| env.get(p).is_some_and(|s| s.contains('?')));
                let incoming = loose || unless || turns || cap_moved;
                let next_loose = unless || picked || incoming && self.hands_on(e.to, &self.varying(e.to, env, None, loose));
                self.go(e.to, env, run, next_loose, next_state, way);
                way.pop();
                continue;
            }
            if site.mention || site.thru.is_some() {
                // What it is given there is not known; an element of a
                // collection is run in turn, not one of them again.
                way.pop();
                continue;
            }
            // A call of a parameter runs what its caller gave it, taken for
            // that caller on its own: only a giver on this way, who gave
            // this closure at this call, stands in it. One run of the
            // dispatcher is not the sum of its callers.
            if e.giver.is_some() {
                let mut chain: Vec<F> = vec![self.root];
                chain.extend(way[..way.len() - 1].iter().map(|w| web.edges[*w as usize].to));
                let mut follow = false;
                for h in chain.iter().rev() {
                    let (mut gave_this, mut gave_other) = (false, false);
                    for j in &web.out[f] {
                        let e2 = &web.edges[*j as usize];
                        if e2.giver == Some(*h) && e2.file == e.file && e2.site == e.site {
                            if e2.to == e.to {
                                gave_this = true;
                            } else {
                                gave_other = true;
                            }
                        }
                    }
                    if gave_this {
                        follow = true;
                        break;
                    }
                    if gave_other {
                        break;
                    }
                }
                if !follow {
                    // The one closure at this call, whoever gave it.
                    follow = web.out[f].iter().map(|j| &web.edges[*j as usize]).filter(|e2| e2.giver.is_some() && e2.file == e.file && e2.site == e.site).all(|e2| e2.to == e.to);
                }
                if !follow {
                    way.pop();
                    continue;
                }
            }
            if writes_call(&site.name, &site.recv) {
                self.writes += 1;
            }
            let mut moved = false;
            let this = env.get("this").map_or("this", String::as_str);
            let own = |o: &Origin| *o == Origin::Own || matches!(o, Origin::Param(n) if matches!(n.as_str(), "self" | "cls" | "this"));
            let mut says = |g: &super::flow::Given, fresh: &mut usize| {
                let mut out = String::new();
                let mut holes = g.names.iter();
                let mut put = |o: Option<&Origin>, out: &mut String| match o {
                    Some(Origin::Here(n)) if !loose => *out += &format!("{n}@{run}"),
                    Some(o) if own(o) && !this.contains('?') => *out += this,
                    Some(Origin::Param(n)) if env.get(n).is_some_and(|s| !s.contains('?')) => *out += &env[n],
                    _ => {
                        *fresh += 1;
                        moved = true;
                        *out += &format!("?{fresh}");
                    }
                };
                for c in g.text.chars() {
                    if c == '\u{1}' { put(holes.next(), &mut out) } else { out.push(c) }
                }
                for more in holes {
                    put(Some(more), &mut out);
                }
                // `rows || []` is `rows`, for who counts what is asked.
                for end in [" || []", " ?? []", " or []", " || {}", " ?? {}", " or {}"] {
                    if out.ends_with(end) {
                        out.truncate(out.len() - end.len());
                    }
                }
                if out.contains('?') && out.len() > 200 {
                    out = format!("?{fresh}");
                }
                out
            };
            let mut args: Vec<String> = site.given.iter().map(|g| format!("{}={}", g.key.as_deref().unwrap_or(""), says(g, &mut self.fresh))).collect();
            // The object is an argument too: a fresh one is not the same work.
            if let Some(i) = site.given.iter().position(|g| g.at == super::flow::OBJECT) {
                let sym = args[i].split_once('=').map_or("", |x| x.1).to_owned();
                if !same_object(&site.given[i], &sym) {
                    self.fresh += 1;
                    moved = true;
                    args[i] = format!("=?{}", self.fresh);
                }
            }
            let mut below: HashMap<String, String> = web.fun(e.to).takes.iter().map(|p| {
                // Taken apart from something that moves, or left to its default.
                let part = site.given.iter().any(|g| g.key.is_none() && g.at == p.at && !g.text.starts_with('{') && !super::cost::nothing(&g.text));
                (p.name.clone(), if p.at == super::flow::REST || part { "?".into() } else { "=default".into() })
            }).collect();
            below.extend(self.c.bound(e).into_iter().map(|(n, g)| {
                let at = site.given.iter().position(|x| std::ptr::eq(x, g)).unwrap_or(0);
                let sym = args[at].split_once('=').map_or("", |x| x.1);
                let sym = if !sym.starts_with('?') && (g.names.iter().any(|n| *n == Origin::Moves) || sym.contains('?')) { format!("?{sym}") } else { sym.to_owned() };
                (n.to_owned(), sym)
            }));
            // The object it belongs to: the one it is called on, or the same as here.
            let on = site.given.iter().position(|g| g.at == super::flow::OBJECT).map(|i| args[i].split_once('=').map_or("", |x| x.1).to_owned());
            below.insert("this".into(), on.unwrap_or_else(|| this.to_owned()));
            // `reload()` for `self.reload()`: the object is not written, and may be another each time.
            let file = &web.files[e.file as usize];
            let (from_full, to_full) = (&web.fun(e.from).full, &web.fun(e.to).full);
            let same_class = from_full.contains('.') && to_full.contains('.') && from_full.split('.').next() == to_full.split('.').next();
            if site.recv.is_empty() && site.given.iter().all(|g| g.at != super::flow::OBJECT) && same_class && !web.fun(e.to).statik {
                moved |= this.contains('?');
                args.push(format!("this={this}"));
            }
            // What a closure reads from around it is an argument too.
            let (cap_moved, cap_key) = self.cap_of(e.to, env, loose);
            moved |= cap_moved;
            let key = if web.fun(e.to).caps.is_empty() { args.join(",") } else { format!("{},|{cap_key}", args.join(",")) };
            let mut again = false;
            // What stands above this call already moves, or the call is
            // reached only when a local is missing: what it runs does not
            // have the same arguments at each run of the root. A local
            // missed here is never handed on past this call.
            let unless = at.unless.iter().any(|p| !env.contains_key(p));
            // Behind a test of one value of what moves: some runs only,
            // and so is everything below this call.
            let picked = at.pick.as_ref().is_some_and(|p| env.get(p).is_some_and(|s| s.contains('?')));
            let tainted = loose || unless;
            // A hook is called wherever it is needed; two acts are no waste.
            let hook = web.fun(e.to).name.strip_prefix("use").is_some_and(|r| r.starts_with(char::is_uppercase));
            let idle = site.given.iter().all(|g| g.at == super::flow::OBJECT) && !self.c.reads[e.to];
            if !tainted && !moved && !stated && !web.fun(e.to).state && !hook && !idle && !web.fun(e.to).step && !self.c.acts[e.to] && !writes(&web.fun(e.to).name) && !maker(web, site, e.to) && self.c.ms[e.to] >= self.least {
                // The loop in the first function: another function shows the others better.
                let first = &web.edges[way[0] as usize];
                let at = web.at(first);
                let (times, _) = self.c.turns(first.from, at);
                // Swift walks a list of cases, each with its own work: `switch effect { case .hide: … }`.
                let chosen = file.lang == sci_uast::Lang::Swift
                    && way.iter().enumerate().any(|(i, w)| {
                        let at = web.at(&web.edges[*w as usize]);
                        i > 0 && at.tested || at.arms.iter().any(|a| i > 0 || at.turns.iter().any(|t| t.node < a.at))
                    });
                // After the first call the loop is left: it runs once, not per turn.
                let turn = at.turns.iter().find(|t| !at.leaves && !t.over.is_empty() && !chosen && !counted(file.lang, &t.over) && !self.tries(first, t));
                let over = turn.map(|t| t.over.clone());
                let stops = turn.is_some_and(|t| t.stops);
                let hits = self.hits.entry((e.to, key.clone())).or_default();
                again = !hits.is_empty();
                // Behind a test of one value of what the loop gives, some turns only.
                let guarded = over.is_some() && web.at(e).pick.as_ref().is_some_and(|p| env.get(p).is_some_and(|s| s.contains('?')));
                if guarded {
                    again = true;
                } else if hits.len() < 12 && !(over.is_some() && at.part) {
                    hits.push(Hit { way: way.clone(), writes: self.writes, times: if over.is_some() { times } else { 1.0 }, over, stops });
                }
            }
            if !again {
                let run = format!("{:x}", short(&format!("{run}/{}/{key}", e.to)));
                let next_state = stated || web.fun(e.to).state;
                let incoming = tainted || moved;
                let next_loose = unless || picked || incoming && self.hands_on(e.to, &self.varying(e.to, env, Some(&below), loose));
                self.go(e.to, &below, &run, next_loose, next_state, way);
            }
            way.pop();
        }
    }
}

/// `for (_, wait) in retries`: asks again because the answer may have changed.
const TRIES: &[&str] = &["retry", "retries", "attempt", "attempts", "tries", "backoff", "backoffs", "delays"];

impl Walk<'_> {
    /// A loop that tries again, or that waits between two turns.
    fn tries(&self, e: &Edge, t: &super::facts::Turn) -> bool {
        let file = &self.c.web.files[e.file as usize];
        let waits = |n: &str| matches!(n, "delay" | "sleep" | "Sleep" | "wait" | "waitFor" | "setTimeout" | "usleep" | "Delay");
        crate::size::words(&t.over).iter().any(|w| TRIES.contains(&w.as_str())) || file.sites.iter().any(|s| waits(&s.name) && s.at.turns.iter().any(|x| x.node == t.node))
    }
}

/// Is `sym` the same object each time? A name, a field of one, or a step
/// from one: not a fresh call, a construction, or a value that moves.
fn same_object(g: &Given, sym: &str) -> bool {
    if sym.is_empty() || sym.contains('?') {
        return false;
    }
    let head = sym.split('(').next().unwrap_or(sym);
    if sym.contains('(') && !head.contains('.') && !head.contains('[') {
        return false;
    }
    if g.text.trim_start().starts_with("new ") {
        return false;
    }
    // An operation on the receiver gives another receiver each time.
    !g.text.contains(['+', '*', '/', '%', '=', '!', '&', '|', ',', ';'])
}

/// `for _ in 0..<limit { addNext() }`: started that many times on purpose.
fn counted(lang: sci_uast::Lang, over: &str) -> bool {
    lang == sci_uast::Lang::Swift && (over.contains("..<") || over.contains("..."))
}

/// FNV: the same on every machine.
fn short(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}
