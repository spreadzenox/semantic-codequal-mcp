//! Work done over and over by a page or by one run of the program: computed
//! again at each render, asked twice, gone through once per element.
use super::alerts::{list, All, Alert, Place};
use super::cost::Costs;
use super::facts::At;
use super::link::{Beat, F, Web};
use super::starts::When;
use super::stores::Stores;
use super::twice;
use super::work::Work;
use crate::base::sql::Verb;
use crate::gain::told;
use crate::size::{short, Level};
use sci_uast::NodeId;
use std::collections::{BTreeMap, HashSet};

/// Milliseconds under which nobody would care, for one run.
const FELT: f64 = 3.0;

impl All<'_> {
    pub(super) fn page(&self, c: &Costs, stores: &Stores) -> Vec<Alert> {
        let mut out = self.renders(c);
        out.extend(self.parses(stores));
        out.extend(self.layouts());
        out.extend(self.asked_twice(c));
        out.extend(self.scans(c));
        out.extend(self.all_rows());
        out.extend(self.heard(c));
        out
    }

    /// Runs as part of a render: a component, or a hook it calls.
    fn drawn(&self, f: F) -> bool {
        let own = |f: F| self.web.fun(f).starts.iter().any(|s| s.when == When::Render);
        let hook = self.web.fun(f).name.strip_prefix("use").is_some_and(|r| r.starts_with(char::is_uppercase));
        own(f) || hook && self.web.beats[f].as_ref().is_some_and(|b| b.when == When::Render)
    }

    fn renders(&self, c: &Costs) -> Vec<Alert> {
        let mut out = Vec::new();
        for f in 0..self.web.beats.len() {
            let (i, j) = self.web.place(f);
            if self.web.compiled || !self.drawn(f) || !self.visible(i) {
                continue;
            }
            let file = &self.web.files[i];
            // The dearest of what it computes by itself or asks for.
            let mut best: Option<(f64, u32, String, String)> = None;
            let mut keep = |ms: f64, line: u32, what: String, why: String| {
                if ms >= FELT && best.as_ref().is_none_or(|b| b.0 < ms) {
                    best = Some((ms, line, what, why));
                }
            };
            for r in file.rounds.iter().filter(|r| r.at.fun == j && !r.at.once && !r.at.rare) {
                let (n, why) = c.turns(f, &r.at);
                // Elements drawn are the work itself; two loops one in the other are not.
                let long = r.at.turns.iter().any(|t| c.size(f, t.level, &t.why, &t.like).0 == Level::Data);
                if long && (r.at.turns.iter().filter(|t| !t.over.is_empty()).count() > 1 || r.picks) {
                    let over = r.at.turns.iter().filter(|t| !t.over.is_empty()).map(|t| t.over.clone()).collect::<Vec<_>>();
                    keep(n * 0.0003, r.at.line, format!("goes through {}", list(&over)), why);
                }
            }
            for e in self.web.out[f].iter().map(|e| &self.web.edges[*e as usize]) {
                let (at, site) = (self.web.at(e), &file.sites[e.site as usize]);
                // What it is given is known to be long, not only named so.
                let long = c.bound(e).into_iter().any(|(_, g)| c.size(f, g.level, &g.why, &g.like).0 == Level::Data);
                if !long || at.once || at.rare || site.mention || c.apart(e.to) || self.drawn(e.to) || self.web.fun(e.to).kept {
                    continue;
                }
                let (n, why) = c.turns(f, at);
                let given = c.bound(e).into_iter().map(|(_, g)| c.size(f, g.level, &g.why, &g.like)).max_by_key(|s| s.0).map(|s| s.1).filter(|w| !w.is_empty());
                keep(n * c.ms[e.to], at.line, format!("calls `{}`", self.name(e.to)), given.unwrap_or(why));
            }
            let Some((ms, line, what, why)) = best else { continue };
            out.push(Alert {
                kind: "render",
                places: vec![Place { path: file.path.clone(), line, function: self.name(f) }],
                what: format!("`{}` {what} again at each render, also when nothing it depends on changed", self.name(f)),
                when: self.when(self.web.beats[f].as_ref()),
                grows: why,
                gain: format!("about {} → nothing when the data did not change", told(ms)),
                fix: "Put it in `useMemo` with the data as its dependencies, or compute it where the data is loaded.".into(),
                weight: ms * self.web.beats[f].as_ref().map_or(0.1, |b| b.rate.min(5.0)),
            });
        }
        out
    }

    /// A stored text parsed at each render or each frame.
    fn parses(&self, stores: &Stores) -> Vec<Alert> {
        let mut out: Vec<Alert> = Vec::new();
        for (i, file) in self.web.files.iter().enumerate().filter(|(i, _)| self.visible(*i)) {
            // Cut to a fixed number before it is written: parsing it is no alert.
            for s in file.costly.iter().filter(|c| c.work == Work::Storage && !c.at.once && !c.at.rare && !stores.is_bounded(self.web, i, c)) {
                let parsed = file.costly.iter().any(|p| p.work == Work::ParseText && p.at.fun == s.at.fun);
                let Some(b) = self.web.runs(i, &s.at).filter(|b| parsed && matches!(b.when, When::Render | When::Frame | When::FrameOnce | When::FrameWhile | When::Input)) else { continue };
                // One text for the page is nothing: once per element drawn is not.
                let many = b.loops.len();
                if many == 0 {
                    continue;
                }
                out.push(Alert {
                    kind: "storage",
                    places: vec![self.place(i, &s.at)],
                    what: format!("The stored text is read and parsed again: `{}`", s.text),
                    when: self.when(Some(&b)),
                    grows: "the length of the stored text".into(),
                    gain: "about 0.1 to 5 ms → nothing each time".into(),
                    fix: "Read it once, keep the parsed value, and change it when it is written.".into(),
                    weight: b.rate.min(100.0) * 0.5,
                });
            }
        }
        out
    }

    /// The page measured while it moves.
    fn layouts(&self) -> Vec<Alert> {
        // What a `ResizeObserver` already runs: taken again only on a size change.
        let mut ro_calls = HashSet::new();
        for (i, file) in self.web.files.iter().enumerate() {
            for s in &file.sites {
                if s.name == "ResizeObserver" && !s.mention {
                    ro_calls.insert((i as u32, s.at.node));
                }
            }
        }
        let mut ro: HashSet<F> = HashSet::new();
        for (i, file) in self.web.files.iter().enumerate() {
            for (j, fun) in file.funs.iter().enumerate() {
                if fun.ro {
                    ro.insert(self.web.id(i, j));
                }
            }
        }
        for e in &self.web.edges {
            let s = &self.web.files[e.file as usize].sites[e.site as usize];
            if s.into.as_ref().is_some_and(|x| ro_calls.contains(&(e.file, x.call))) {
                ro.insert(e.to);
            }
        }
        // Once at each `resize` is the remedy itself.
        let hot = |said: &str| {
            let s = said.to_ascii_lowercase();
            ["scroll", "move", "wheel", "drag"].iter().any(|w| s.contains(w)) && !s.contains("end") && !s.contains("start")
        };
        let mut out: BTreeMap<(F, String), (F, Alert)> = BTreeMap::new();
        for (i, file) in self.web.files.iter().enumerate().filter(|(i, _)| self.visible(*i)) {
            for s in file.costly.iter().filter(|c| c.work == Work::Layout && !c.at.once && !c.at.rare) {
                let Some(b) = self.web.runs(i, &s.at).filter(|b| !self.settled(b)) else { continue };
                let f = self.web.id(i, s.at.fun);
                let looped = b.loops.len() > 0;
                // One read on a hot event costs nothing when nothing changed before it in this turn.
                let input = b.when == When::Input && (looped || hot(&b.said) && page_changed(self.web, &b, f, &s.at));
                // A style read in a handler that runs once per event is not work repeated.
                if s.style && b.when == When::Input {
                    continue;
                }
                if !matches!(b.when, When::Frame | When::FrameOnce | When::FrameWhile) && !input {
                    continue;
                }
                // Told only for a frame loop that stops by itself, and already
                // run by a `ResizeObserver`: the read is told there, not here.
                if matches!(b.when, When::FrameWhile)
                    && (ro.contains(&f) || b.path.iter().any(|g| ro.contains(g)) || self.web.into[f].iter().any(|e| ro.contains(&self.web.edges[*e as usize].from)))
                {
                    continue;
                }
                let recv = s.text.rsplit_once('.').map_or(s.text.as_str(), |x| x.0).to_owned();
                out.entry((b.path[0], recv)).or_insert_with(|| (f, Alert {
                    kind: "layout",
                    places: vec![self.place(i, &s.at)],
                    what: if s.style { format!("`{}` makes the browser work out the styles, not the layout", s.text) } else { format!("`{}` makes the browser finish its layout", s.text) },
                    when: self.when(Some(&b)),
                    grows: "the number of elements in the page".into(),
                    gain: "about 0.1 to 2 ms of the 16 ms of a frame → nothing".into(),
                    fix: if s.style {
                        "Read it once before the loop.".into()
                    } else if s.pos {
                        "Measure once, keep the position, and measure again from a `ResizeObserver`, on `resize` and on `scroll`.".into()
                    } else {
                        "Measure once, keep the size, and measure again from a `ResizeObserver` or on `resize`.".into()
                    },
                    weight: b.rate.min(60.0) * if looped { 1.0 } else { 0.2 },
                }));
            }
        }
        // A function that measures several things is one place to change: the dearest is told.
        let mut all: Vec<_> = out.into_iter().map(|((start, _), (f, a))| ((start, f), a)).collect();
        all.sort_by(|a, b| b.1.weight.total_cmp(&a.1.weight));
        let mut told: Vec<((F, F), Alert)> = Vec::new();
        for (key, a) in all {
            match told.iter_mut().find(|t| t.0 == key) {
                // A position asks more care than a size.
                Some((_, first)) if a.fix.contains("position") => first.fix = a.fix,
                Some(_) => {}
                None => told.push((key, a)),
            }
        }
        told.into_iter().map(|(_, a)| a).collect()
    }

    fn asked_twice(&self, c: &Costs) -> Vec<Alert> {
        let mut best: BTreeMap<F, (f64, twice::Same)> = BTreeMap::new();
        // The dearest first: on a large project the last ones are left out, the same on every machine.
        let mut roots: Vec<(f64, F, &Beat)> = (0..self.web.beats.len()).filter_map(|f| {
            let (i, j) = self.web.place(f);
            let b = self.web.beats[f].as_ref().filter(|b| b.when != When::Once && j != 0 && !self.web.fun(f).constant && c.ms[f] >= 5.0 && self.visible(i))?;
            Some((b.rate.min(20.0) * c.ms[f], f, b))
        }).collect();
        roots.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut left = 3_000_000;
        for (_, f, b) in roots {
            for s in twice::same(c, f, 1.0, &mut left) {
                // On a device nobody feels 20 ms more after a tap; each frame or row does.
                let felt = self.web.files[self.web.place(f).0].lang == sci_uast::Lang::Swift && matches!(b.when, When::Act | When::Open | When::Message);
                if (s.times - 1.0) * c.ms[s.what] < if felt { 100.0 } else { 5.0 } {
                    continue;
                }
                let w = b.rate.min(20.0) * (s.times - 1.0) * c.ms[s.what];
                if best.get(&s.what).is_none_or(|x| x.0 < w) {
                    best.insert(s.what, (w, s));
                }
            }
        }
        let mut all: Vec<(f64, twice::Same)> = best.into_values().collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.what.cmp(&b.1.what)));
        // What it runs in turn is the same waste.
        let mut kept: Vec<(f64, twice::Same)> = Vec::new();
        for (w, s) in all {
            let within = |a: F, b: F| self.below(a, 5).contains(&b);
            if kept.iter().any(|(_, k)| k.root == s.root && k.with.iter().chain([&k.what]).any(|x| within(*x, s.what) || within(s.what, *x))) {
                continue;
            }
            let starts = |s: &twice::Same| s.ways.iter().map(|w| w[0]).collect::<Vec<_>>();
            match kept.iter_mut().find(|(_, k)| k.root == s.root && starts(k) == starts(&s)) {
                Some((sum, k)) => {
                    *sum += w;
                    k.with.push(s.what);
                }
                None => kept.push((w, s)),
            }
        }
        kept.into_iter().map(|(weight, s)| self.told_twice(c, weight, s)).collect()
    }

    fn told_twice(&self, c: &Costs, weight: f64, s: twice::Same) -> Alert {
        let root = self.name(s.root);
        let whats: Vec<String> = [s.what].iter().chain(&s.with).map(|f| self.name(*f)).collect();
        let mut places = vec![];
        let mut ways: Vec<String> = Vec::new();
        for w in &s.ways {
            let edges: Vec<_> = w.iter().map(|e| &self.web.edges[*e as usize]).collect();
            if let Some(first) = edges.first() {
                places.push(self.place(first.file as usize, self.web.at(first)));
            }
            if let Some(last) = edges.last().filter(|_| edges.len() > 1) {
                places.push(self.place(last.file as usize, self.web.at(last)));
            }
            let mut names: Vec<String> = edges.iter().map(|e| self.name(e.to)).filter(|n| !n.is_empty()).collect();
            names.dedup();
            names.pop();
            ways.push(if names.is_empty() { "directly".into() } else { format!("through `{}`", names.join("` → `")) });
        }
        places.truncate(6);
        ways.dedup();
        let (i, _) = self.web.place(s.what);
        places.push(Place { path: self.web.files[i].path.clone(), line: self.web.fun(s.what).line, function: whats[0].clone() });
        let ms: f64 = [s.what].iter().chain(&s.with).map(|f| c.ms[*f]).sum();
        let what = list(&whats);
        let how = match &s.over {
            Some(o) if crate::size::number(o) => "at each turn of a loop".to_owned(),
            Some(o) if s.stops => format!("for each of `{}` until one stops it", short(super::facts::over_base(o))),
            Some(o) => format!("for each of `{}`", short(o)),
            None => { let said = format!("{:.0}", s.times); if said == "1" { format!("1 time ({})", ways.join(", ")) } else { format!("{said} times ({})", ways.join(", ")) } }
        };
        Alert {
            kind: "again",
            places,
            what: format!("One run of `{root}` runs {what} {how}, each time with the same arguments"),
            when: self.when(self.web.beats[s.root].as_ref()),
            grows: String::new(),
            gain: format!("{}about {} → {} each time", if s.over.is_some() { if format!("{:.0}", s.times) == "1" { "for 1 element, ".to_owned() } else { format!("for {:.0} elements, ", s.times) } } else { String::new() }, told(s.times * ms), told(ms)),
            fix: format!("Call {what} once in `{root}` and pass the result down."),
            weight,
        }
    }

    /// For each element, a function that goes through a whole other list.
    fn scans(&self, c: &Costs) -> Vec<Alert> {
        let mut out: Vec<Alert> = Vec::new();
        for (k, e) in self.web.edges.iter().enumerate() {
            let (file, _) = self.web.place(e.from);
            let (at, site) = (self.web.at(e), &self.web.files[file].sites[e.site as usize]);
            if site.mention || at.once || at.rare || !self.visible(file) || at.turns.iter().all(|t| t.over.is_empty()) {
                continue;
            }
            let Some(b) = self.web.runs(file, at).filter(|b| b.when != When::Once) else { continue };
            let (n, _) = c.turns(e.from, at);
            for (name, g) in c.bound(e) {
                if g.names.contains(&super::flow::Origin::Moves) {
                    continue;
                }
                let (level, why) = c.size(e.from, g.level, &g.why, &g.like);
                let (ti, tj) = self.web.place(e.to);
                let picked = self.web.files[ti].rounds.iter().find(|r| r.picks && r.at.fun == tj && r.at.turns.iter().any(|t| t.like == super::flow::Like::Param(name.to_owned())));
                let Some(r) = picked.filter(|_| level >= Level::Many) else { continue };
                let ms = n * super::cost::count(level) * 0.0003;
                // Once at the opening of a page, 20 ms are not seen.
                if ms < if matches!(b.when, When::Open | When::Act) { 100.0 } else { 20.0 } {
                    continue;
                }
                let turn = at.turns.iter().find(|t| !t.over.is_empty());
                let over = turn.map_or("", |t| &t.over);
                let each_of = if crate::size::number(over) { "At each turn of the loop".to_owned() } else if turn.is_some_and(|t| t.stops) { format!("For each of `{}` until one stops it", super::facts::over_base(over)) } else { format!("For each of `{over}`") };
                out.push(Alert {
                    kind: "scan",
                    places: vec![self.place(file, at), self.place(ti, &r.at)],
                    what: format!("{each_of}, `{}` goes through the whole of `{}` again", self.name(e.to), short(&g.text.replace('\u{1}', name))),
                    when: self.when(Some(&Beat { loops: Vec::new(), ..b.clone() })),
                    grows: why,
                    gain: format!("about {} → {} each time", told(ms), told(ms / super::cost::count(level).min(100.0))),
                    fix: "Sort or group the list once before the loop (a map by key, or by day), then look up.".into(),
                    weight: b.rate.min(5.0) / n.max(1.0) * ms,
                });
                break;
            }
            let _ = k;
        }
        out
    }

    /// One event of the program that makes many places read the store again.
    fn heard(&self, c: &Costs) -> Vec<Alert> {
        let mut by: BTreeMap<String, Vec<F>> = BTreeMap::new();
        for f in 0..self.web.beats.len() {
            for s in self.web.fun(f).starts.iter().filter(|s| s.when == When::Message && s.said.contains(['-', ':', '_', '.'])) {
                by.entry(s.said.clone()).or_default().push(f);
            }
        }
        let mut out = Vec::new();
        for (event, listeners) in by {
            // `(file, line)` of each read that nothing keeps small.
            let mut reads: BTreeMap<(usize, u32), F> = BTreeMap::new();
            for f in &listeners {
                for g in self.below(*f, 5) {
                    for e in self.web.out[g].iter().map(|e| &self.web.edges[*e as usize]) {
                        let (file, _) = self.web.place(e.from);
                        if self.visible(file) && !self.web.at(e).once && c.device(e) && !c.device_below(e.from) {
                            reads.entry((file, self.web.at(e).line)).or_insert(e.from);
                        }
                    }
                }
            }
            if reads.len() < 4 {
                continue;
            }
            let n = reads.len();
            out.push(Alert {
                kind: "all-rows",
                places: reads.iter().take(8).map(|((file, line), f)| Place { path: self.web.files[*file].path.clone(), line: *line, function: self.name(*f) }).collect(),
                what: format!("One {event} makes {n} place{} read the kept rows again, each without a small limit", if n == 1 { "" } else { "s" }),
                when: format!("at each {event}, for {} listener{}", listeners.len(), if listeners.len() == 1 { "" } else { "s" }),
                grows: "everything that the app has kept since it was installed".into(),
                gain: format!("for 10,000 rows, about {} → the rows that changed", told(n as f64 * 100.0)),
                fix: format!("Say in {event} what changed and let each place skip what is not its own, or share one read kept until the next write."),
                weight: 10.0,
            });
        }
        out
    }

    /// Every row of something that grows, each time.
    fn all_rows(&self) -> Vec<Alert> {
        let mut out: Vec<Alert> = Vec::new();
        let felt = |b: &Beat| matches!(b.when, When::Request | When::Render | When::Input | When::Frame | When::FrameOnce | When::FrameWhile | When::Message) || matches!(b.when, When::Timer(s) if s <= 3600.0);
        // Those that must read all of it.
        let meant = |n: &str| crate::size::words(n).iter().any(|w| matches!(w.as_str(), "export" | "backup" | "dump" | "sitemap" | "migrate" | "reindex" | "rebuild" | "import" | "restore" | "report" | "all" | "clean" | "cleanup" | "prune" | "purge" | "count" | "stats"));
        for (i, file) in self.web.files.iter().enumerate().filter(|(i, f)| self.visible(*i) && !crate::size::aside(&f.path)) {
            for a in file.asks.iter().filter(|a| a.said.verb == Verb::Select) {
                let Some(b) = self.web.runs(i, &a.at).filter(felt) else { continue };
                let [block] = &a.said.blocks[..] else { continue };
                let plain = block.from.len() == 1 && block.cond.is_empty() && block.limit.is_none() && !block.open && !block.totals && block.group.is_empty();
                let Some((t, g)) = block.from.first().and_then(|f| self.base.table(&f.name)).and_then(|t| Some((t, self.growth.get(&t.name.to_ascii_lowercase())?))) else { continue };
                if !plain || g.rows < 100_000.0 || g.why.is_empty() || b.path.iter().any(|f| meant(&self.web.fun(*f).name)) {
                    continue;
                }
                let ms = g.rows * 0.002;
                out.push(Alert {
                    kind: "all-rows",
                    places: vec![self.place(i, &a.at), Place { path: t.path.clone(), line: t.line, function: t.name.clone() }],
                    what: format!("Every row of `{}` is read: `{}`", t.name, short(&a.text)),
                    when: self.when(Some(&b)),
                    grows: g.why.clone(),
                    gain: format!("with {} rows, about {} → what one page needs", super::alerts::round(g.rows), told(ms)),
                    fix: rows_fix(a),
                    weight: b.rate * ms * 0.5,
                });
            }
            for s in file.costly.iter().filter(|s| s.work == Work::Rows && s.text.ends_with("()") && !s.at.once) {
                let f = self.web.id(i, s.at.fun);
                let Some(b) = self.web.runs(i, &s.at).filter(|b| felt(b) || b.when == When::Open) else { continue };
                // One branch of a reader that takes filters is not what every caller asks.
                if s.at.tested || !self.web.fun(f).takes.is_empty() && s.at.arms.len() > 0 {
                    continue;
                }
                out.push(Alert {
                    kind: "all-rows",
                    places: vec![self.place(i, &s.at)],
                    what: format!("The whole store is read: `{}`", s.text),
                    when: self.when(Some(&b)),
                    grows: "everything that the app has kept since it was installed".into(),
                    gain: "for 10,000 rows, about 100 ms and their memory → what is needed".into(),
                    fix: "Read a range of an index, or keep the result until the store changes.".into(),
                    weight: b.rate * 50.0,
                });
            }
        }
        out
    }
}

/// What to ask instead of every row: a `LIMIT` does not help rows that are all needed.
pub(super) fn rows_fix(a: &super::facts::Ask) -> String {
    if a.all && a.star {
        String::new()
    } else if a.all {
        "Ask only for the columns and rows that are used.".into()
    } else {
        "Ask only for what is shown: a `WHERE`, a `LIMIT` with the last key seen, and the columns that are used.".into()
    }
}

/// Did this turn change the page before the read at `at` in `read`?
fn page_changed(web: &Web, b: &Beat, read: F, at: &At) -> bool {
    let before = |f: F, node: NodeId| {
        web.fun(f).writes.iter().any(|n| *n < node)
            || web.out[f].iter().map(|e| &web.edges[*e as usize]).any(|e| web.at(e).node < node && !web.fun(e.to).writes.is_empty())
    };
    if before(read, at.node) {
        return true;
    }
    b.path.windows(2).any(|pair| {
        let (from, to) = (pair[0], pair[1]);
        web.out[from].iter().map(|e| &web.edges[*e as usize]).filter(|e| e.to == to).any(|e| before(from, web.at(e).node))
    })
}
