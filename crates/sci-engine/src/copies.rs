//! Code the project already holds several times.
use crate::around::{around, one_package};
use crate::either::{one_of_each, Versions};
use crate::block;
use crate::closest::Closest;
use crate::kin::{self, Docs};
use crate::pair::{self, Text};
use crate::reuse::{COPIED, SMALL, WHOLE};
use crate::store::{self, Part};
use crate::theirs::Theirs;
use crate::twins::Groups;
use crate::words;
use crate::{Engine, Functions, State};
use sci_dup::record::{mix, Tag, What};
use sci_dup::worth::{Apart, Worth, FEATURES};
use sci_dup::{diff, Index, Laid, Level, Only, Options, Rank};
use sci_run::{Budget, Verdict};
use sci_uast::{flag, Kind, NodeId, Role};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

#[derive(Clone, Serialize, Deserialize)]
pub struct Place {
    pub path: String,
    pub name: String,
    pub lines: (u32, u32),
    /// Its function in the [`sci_dup::Record`] of the file, and its steps.
    pub unit: u32,
    pub steps: (u32, u32),
}

/// Chance from which a family is told without being asked for. On repositories
/// held out, each family counted for those it was drawn from, 59 in 100 told
/// were worth merging for a strict reader, and 54 in 100 of the copies worth it
/// were told; from 0.4 on, 50 and 61; from 0.3 on, 41 and 77.
pub const LEAST: f32 = 0.5;

/// Parameters of the shared function that may say which statements are done.
pub const OPTIONS: usize = 2;

/// The same code in several places.
#[derive(Serialize, Deserialize)]
pub struct Family {
    pub level: Level,
    pub rank: Rank,
    pub places: Vec<Place>,
    /// Statements of one copy.
    pub statements: u32,
    /// Statements that would go if one copy were kept.
    pub saved: u32,
    /// How often such a family is worth merging.
    pub chance: f32,
    /// The family of the list that has all its places: once
    /// that one is corrected, there is nothing left of this one.
    pub within: Option<usize>,
    /// Places that repeat a part of it only: see [`crate::once`].
    pub also: Vec<Place>,
    /// `duplicates --all` only: every place lies inside the places of a shown
    /// copy, one for one. It stays shown, but that copy saves its statements.
    #[serde(default)]
    pub part: bool,
    /// No family of copies has all its places, nor one of places that do the
    /// same job that is as sure as this one.
    pub told: bool,
    /// Statements that the first places have not alike, when that was counted: without
    /// those where only a value differs, then with them.
    pub differ: Option<(u32, u32)>,
    #[serde(skip)]
    pub verdict: Option<Verdict>,
    #[serde(skip)]
    pub why: Option<sci_dup::Diff>,
    /// What `why` and `verdict` say of the first two places, for each of the next and the first.
    #[serde(skip)]
    pub others: Vec<Proof>,
}

impl Family {
    /// Whether it is told without being asked for.
    pub fn likely(&self) -> bool {
        self.rank.merges() && self.chance >= LEAST
    }
}

/// Numbers of a family: those of its code, then those of [`crate::kin`].
/// Last, whether its files are twins: 1 copied whole, 2 one for each system or ending.
pub const NUMBERS: usize = FEATURES + kin::NAMES.len() + 1;

/// What may be a family, before anyone says what it is worth.
pub struct Candidate {
    pub family: sci_dup::Family,
    pub features: [f32; NUMBERS],
    /// See [`Family::differ`].
    pub differ: Option<(u32, u32)>,
}

/// Every candidate, and the index its places are numbers of.
pub struct Candidates {
    pub index: Index,
    pub list: Vec<Candidate>,
    twins: Groups,
}

impl Candidates {
    /// What a place is called: its function, its class or its file.
    pub fn name(&self, level: Level, m: &sci_dup::Member) -> String {
        let record = &self.index.files[m.file as usize].record;
        if level == Level::Module {
            let path = &self.index.files[m.file as usize].path;
            return path.rsplit('/').next().unwrap_or(path).to_owned();
        }
        let first = record.units.iter().skip(1).find(|u| level == Level::Class && u.steps.0 == m.steps.0);
        first.map_or_else(|| self.index.name(m), |u| record.text(u.holder)).to_owned()
    }

    fn paths<'a>(&'a self, f: &'a sci_dup::Family) -> impl Iterator<Item = &'a str> {
        f.members.iter().map(|m| self.index.files[m.file as usize].path.as_str())
    }

    fn places(&self, f: &sci_dup::Family) -> Vec<Place> {
        let place = |m: &sci_dup::Member| Place {
            path: self.index.files[m.file as usize].path.clone(),
            name: self.name(f.level, m),
            lines: m.lines,
            unit: m.unit,
            steps: m.steps,
        };
        f.members.iter().map(place).collect()
    }
}

/// What `encode` and `decode` keep of the chance: alike, they were worth merging 20 times in 100, 45
/// pairs, where 50 in 100 of the others were.
/// The same for a function that waits and one that does not: neither can call the other. Of those that
/// look alike, 12 in 100 were worth merging, 43 pairs, where 30 in 100 of the others were.
const INVERSE: f32 = 0.4;
/// The same between a file for one system and its twin for another, or a file and what is built from
/// it: of 33 announced in ten histories, two judges found none worth acting on.
const TWINS: f32 = 0.03;

impl Candidates {
    /// A file copied whole is told once, as surely as the surest of its functions.
    fn copied(&self, families: &mut Vec<Family>) {
        let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (n, f) in families.iter().enumerate().filter(|(_, f)| f.told && f.rank.merges() && f.level != Level::File) {
            if let Some(group) = self.twins.copy(f.places.iter().map(|p| p.path.as_str())) {
                groups.entry(group).or_default().push(n);
            }
        }
        for held in groups.into_values() {
            // A part of a function was counted with it.
            let whole: Vec<usize> = held.iter().copied().filter(|n| families[*n].level != Level::Block).collect();
            if whole.len() < 2 {
                continue;
            }
            let paths: BTreeSet<&str> = whole.iter().flat_map(|n| &families[*n].places).map(|p| p.path.as_str()).collect();
            let place = |file: &sci_dup::File| Place {
                path: file.path.clone(),
                name: file.path.rsplit('/').next().unwrap_or("").to_owned(),
                lines: file.record.units[0].lines,
                unit: 0,
                steps: file.record.units[0].steps,
            };
            let places = self.index.files.iter().filter(|f| paths.contains(f.path.as_str())).map(place).collect();
            let sum = |of: fn(&Family) -> u32| whole.iter().map(|n| of(&families[*n])).sum();
            let file = Family {
                level: Level::Module,
                rank: whole.iter().map(|n| families[*n].rank).min().unwrap_or(Rank::Code),
                places,
                statements: sum(|f| f.statements),
                saved: sum(|f| f.saved),
                chance: whole.iter().map(|n| families[*n].chance).fold(0.0, f32::max),
                within: None,
                also: Vec::new(),
                part: false,
                told: true,
                verdict: None,
                why: None,
                others: Vec::new(),
                differ: None,
            };
            let at = families.len();
            for n in held {
                families[n].told = false;
                families[n].within.get_or_insert(at);
            }
            families.push(file);
        }
    }
}

/// Whether one of these places holds the other, or a part of it, or has it in a block that goes on after its last line:
/// nothing can be written once for both.
fn within(index: &Index, a: &sci_dup::Member, b: &sci_dup::Member) -> bool {
    let (a, b) = if a.steps <= b.steps { (a, b) } else { (b, a) };
    if a.file != b.file || a.steps.0 == a.steps.1 || b.steps.0 == b.steps.1 {
        return false;
    }
    if a.steps.1 > b.steps.0 {
        return true;
    }
    // Two places of one function whose lines overlap hold the same lines,
    // however the steps between them are cut.
    if a.unit == b.unit && a.lines.0 <= b.lines.1 && b.lines.0 <= a.lines.1 {
        return true;
    }
    let steps = &index.files[a.file as usize].record.steps;
    let mut open = 0i32;
    for (at, step) in steps.iter().enumerate().take(b.steps.0 as usize).skip(a.steps.0 as usize) {
        open += i32::from(step.tag == Tag::Open) - i32::from(step.tag == Tag::Close);
        if at + 1 >= a.steps.1 as usize && open <= 0 {
            return false;
        }
    }
    open > 0
}

/// The line where the class of `place` is named: what stands above it, and
/// its first method below it, are not the class.
fn class_line(text: &Text, place: &Place) -> Option<u32> {
    let name = place.name.rsplit(['.', ':']).next().unwrap_or(&place.name);
    if name.is_empty() {
        return None;
    }
    let at = text.bytes((place.lines.0, place.lines.0))?.0;
    let start = |id: &NodeId| text.tree.node(*id).start as usize;
    let matches: Vec<NodeId> = (0..text.tree.nodes.len() as NodeId)
        .filter(|id| {
            let node = text.tree.node(*id);
            node.kind == Kind::Class && text.tree.name(*id).rsplit(['.', ':']).next() == Some(name)
        })
        .collect();
    // The class around the first method; outside it (`func (t *T) m`), the
    // nearest one of that name above it in this file.
    let class = matches
        .iter()
        .copied()
        .filter(|id| start(id) <= at && at < text.tree.node(*id).end as usize)
        .max_by_key(|id| start(id))
        .or_else(|| matches.iter().copied().filter(|id| start(id) <= at).max_by_key(|id| start(id)))
        .or_else(|| matches.iter().copied().min_by_key(|id| start(id)))?;
    // Attributes and decorators stand above the name: the line wanted has a word that declares, then the name.
    let node = text.tree.node(class);
    let (from, to) = (node.start as usize, (node.end as usize).min(text.source.len()));
    let above = text.source[..from].matches('\n').count() as u32 + 1;
    let declares = |line: &str| {
        let mut words = line.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$'))).filter(|w| !w.is_empty());
        words.by_ref().any(|w| matches!(w, "class" | "struct" | "interface" | "enum" | "trait" | "impl" | "type" | "object" | "record" | "module" | "protocol" | "actor" | "extension" | "union")) && words.any(|w| w == name)
    };
    let down = text.source.get(from..to)?.lines().take(40).position(declares).unwrap_or(0);
    Some(above + down as u32)
}

/// Found by what it does, not by its text.
pub(crate) fn same_job(level: Level) -> bool {
    matches!(level, Level::Job | Level::Class | Level::Module | Level::Block)
}

/// How often it is worth merging. `all`: also what is only told when asked for. It was worth it too
/// rarely to be told by itself: without `all` its numbers are not measured, and it stays under `LEAST`.
fn chance(c: &Candidate, all: bool) -> f32 {
    let level = c.family.level;
    if same_job(level) && !all {
        return (0.4 * (c.family.score - 1.2)).clamp(0.02, LEAST - 0.01);
    }
    let mut numbers = [0.0; NUMBERS + 1];
    numbers[..NUMBERS].copy_from_slice(&c.features);
    numbers[NUMBERS] = c.family.score;
    crate::model::settled(&numbers, same_job(level), level == Level::Block, matches!(level, Level::Class | Level::Module))
}

impl Engine {
    /// All that may be a family, with every number known of it.
    pub fn candidates(&self, state: &State, functions: &Functions) -> Candidates {
        self.found(state, functions, Some(true), true, None)
    }

    /// `parts`: also what does the same job without the same text, with parts of functions or
    /// not. `numbers`: also every number of these, which their chance is read from. `only`:
    /// families with a place that it accepts.
    fn found(&self, state: &State, functions: &Functions, parts: Option<bool>, numbers: bool, only: Option<Only>) -> Candidates {
        let mut index = Index::default();
        // Of a few families, nothing is kept.
        let program = program().filter(|_| only.is_none());
        let mut laid: Laid = self.known("laid.bin", program).unwrap_or_default();
        let records = crate::parallel(&self.load::<Vec<u8>>(&state.files, Part::Copies), |bytes| sci_dup::Record::decode(bytes.as_ref()?));
        for (file, record) in state.files.iter().zip(records) {
            if let Some(record) = record {
                index.push(&file.path, record);
                laid.files.push(u64::from_le_bytes(file.key[..8].try_into().expect("8 bytes")));
            }
        }
        let outlines = functions.files.iter();
        let langs: HashMap<&str, sci_uast::Lang> = outlines.map(|(path, o)| (path.as_str(), o.lang.family())).collect();
        let langs: Vec<_> = index.files.iter().map(|f| langs.get(f.path.as_str())).collect();
        let mut families = Vec::new();
        let found = index.families_from(&Options::default(), only, program.is_some().then_some(&mut laid)).families;
        self.keep("laid.bin", program, &laid);
        let holds = std::mem::take(&mut laid.files);
        drop(laid);
        for f in found {
            // One function cannot serve two languages.
            let mut groups: Vec<sci_dup::Family> = Vec::new();
            for m in f.members {
                let lang = |m: &sci_dup::Member| langs[m.file as usize];
                match groups.iter_mut().find(|g| lang(&g.members[0]) == lang(&m)) {
                    Some(group) => group.members.push(m),
                    None => groups.push(sci_dup::Family { members: vec![m], ..f }),
                }
            }
            families.extend(groups.into_iter().filter(|g| g.members.len() > 1));
        }
        let (worth, docs, twins) = std::thread::scope(|scope| {
            let worth = scope.spawn(|| Worth::new(&index));
            let twins = scope.spawn(|| functions.groups());
            let docs = Docs::new(functions, self.load(&functions.seen, Part::Terms), &index);
            (worth.join().unwrap_or_else(|e| std::panic::resume_unwind(e)), docs, twins.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
        });
        // How the first two places of each differ is the same as long as their files are.
        let before: HashMap<u64, Apart> = self.known("apart.bin", program).unwrap_or_default();
        let apart = |family: &sci_dup::Family| {
            let place = |h: u64, m: &sci_dup::Member| [m.unit, m.steps.0, m.steps.1].iter().fold(mix(h, holds[m.file as usize]), |h, n| mix(h, (*n).into()));
            let key = family.members[..2].iter().fold(family.level.stretch().into(), place);
            (key, before.get(&key).copied().unwrap_or_else(|| Apart::of(&index, family.level, &family.members)))
        };
        let measure = |family: &sci_dup::Family, near: &[f32], numbers: bool| {
            let apart = numbers.then(|| apart(family));
            let mut features = [0.0; NUMBERS];
            let paths = || family.members.iter().map(|m| index.files[m.file as usize].path.as_str());
            features[NUMBERS - 1] = if twins.count(paths()) < 2 { 2.0 } else { f32::from(u8::from(twins.copy(paths()).is_some())) };
            let (copies, rest) = features[..NUMBERS - 1].split_at_mut(FEATURES);
            if let Some((_, apart)) = &apart {
                copies.copy_from_slice(&worth.measure(family.level, &family.members, apart));
            }
            rest.copy_from_slice(near);
            (features, apart)
        };
        let features = crate::parallel(&families, |f| measure(f, &docs.numbers(f), true));
        let jobs = parts.map(|parts| {
            let mut closest: Closest = self.known("closest.bin", program).unwrap_or_default();
            let jobs = docs.jobs(self.root(), &families, parts, &mut closest);
            self.keep("closest.bin", program, &closest);
            jobs
        });
        let jobs = jobs.unwrap_or_default();
        let mut list: Vec<Candidate> = families.into_iter().zip(&features).map(|(family, (features, apart))| Candidate { family, features: *features, differ: apart.as_ref().map(|(_, a)| a.differ) }).collect();
        let more = crate::parallel(&jobs, |j| measure(&j.family, &j.numbers, numbers));
        list.extend(jobs.into_iter().zip(&more).map(|(j, (features, apart))| Candidate { family: j.family, features: *features, differ: apart.as_ref().map(|(_, a)| a.differ) }));
        let mut all: HashMap<u64, Apart> = features.iter().chain(&more).filter_map(|f| f.1).collect();
        if !numbers {
            // Those of the parts that were not measured this time.
            all.extend(before);
        }
        self.keep("apart.bin", program, &all);
        Candidates { index, list, twins }
    }

    /// Every family of copies, the most code to remove first, without its
    /// evidence: see [`Engine::prove`]. `parts`: with the parts of functions that
    /// do the same job, which are never [`Family::likely`]. The last answer is
    /// kept: nothing is compared again while no file changes.
    pub fn copies(&self, state: &State, functions: &Functions, parts: bool) -> Vec<Family> {
        self.copies_with(state, functions, parts, &self.theirs(state))
    }

    pub(crate) fn copies_with(&self, state: &State, functions: &Functions, parts: bool, theirs: &Theirs) -> Vec<Family> {
        let name = if parts { "copies-all.bin" } else { "copies.bin" };
        self.once_for(name, self.key(state, theirs), || self.compare(state, functions, Some(parts), None, theirs))
    }

    /// What `make` gives, or gave for the same `key`.
    pub(crate) fn once_for<T: Serialize + DeserializeOwned>(&self, name: &str, key: Option<[u8; 32]>, make: impl FnOnce() -> T) -> T {
        self.known(name, key).unwrap_or_else(|| {
            let made = make();
            self.keep(name, key, &made);
            made
        })
    }

    /// What was kept under this name, if it was for the same `key`.
    fn known<T: DeserializeOwned>(&self, name: &str, key: Option<[u8; 32]>) -> Option<T> {
        postcard::from_bytes(store::load(&self.own().join(name))?.strip_prefix(&key?[..])?).ok()
    }

    /// Made again next time if it cannot be written.
    fn keep(&self, name: &str, key: Option<[u8; 32]>, what: &impl Serialize) {
        if let Some(key) = key {
            let _ = store::save(&self.own().join(name), &postcard::to_extend(what, key.to_vec()).expect("plain data"));
        }
    }

    /// All that the families depend on: this program, and what every file holds.
    pub(crate) fn key(&self, state: &State, theirs: &Theirs) -> Option<[u8; 32]> {
        let mut h = blake3::Hasher::new();
        h.update(&program()?);
        for f in state.files.iter().chain(&state.calls_only) {
            h.update(f.path.as_bytes()).update(&[0, u8::from(f.calls_only), u8::from(theirs.holds(&f.path))]).update(&f.key);
        }
        Some(*h.finalize().as_bytes())
    }

    /// Those that share their text: what a correction can be written for, in a third of
    /// the time.
    pub fn same_text(&self, state: &State, functions: &Functions) -> Vec<Family> {
        self.compare(state, functions, None, None, &self.theirs(state))
    }

    /// The same, for those with a place that `only` accepts: seldom more than a tenth of it.
    pub fn copies_of(&self, state: &State, functions: &Functions, only: Only) -> Vec<Family> {
        self.compare(state, functions, None, Some(only), &self.theirs(state))
    }

    fn compare(&self, state: &State, functions: &Functions, parts: Option<bool>, only: Option<Only>, theirs: &Theirs) -> Vec<Family> {
        let all = parts == Some(true);
        let candidates = self.found(state, functions, parts, all, only);
        // Of the copies, those that are ours to write once.
        let ours = |f: &sci_dup::Family| candidates.twins.count(candidates.paths(f).filter(|p| !theirs.holds(p))) as u32;
        let saved = |f: &sci_dup::Family| f.statements * ours(f).saturating_sub(1).max(1);
        let twins = |c: &Candidate| c.features[NUMBERS - 1] == 2.0;
        let chances = crate::parallel(&candidates.list, |c| if twins(c) { chance(c, all).min(TWINS) } else { chance(c, all) });
        let saves = crate::parallel(&candidates.list, |c| saved(&c.family));
        let mut order: Vec<(f32, u32, &sci_dup::Family, Option<(u32, u32)>)> = chances.into_iter().zip(saves).zip(&candidates.list).map(|((chance, saves), c)| (chance, saves, &c.family, c.differ)).collect();
        order.sort_by(|a, b| (b.1 as f32 * b.0).total_cmp(&(a.1 as f32 * a.0)));
        let held = |f: &sci_dup::Family| one_of_each(0..f.members.len(), |a, b| within(&candidates.index, &f.members[a], &f.members[b]));
        let held = crate::parallel(&order, |o| held(o.2));
        let (mut order, held): (Vec<_>, Vec<_>) = order.into_iter().zip(held).filter(|(_, held)| held.len() > 1).unzip();
        let waits = |m: &sci_dup::Member| candidates.index.files[m.file as usize].record.units[m.unit as usize].is(sci_dup::record::trait_::ASYNC);
        let apart = |f: &sci_dup::Family| matches!(&f.members[..], [a, b] if waits(a) != waits(b));
        let mut told = Told::default();
        let mut places = crate::parallel(&order, |o| candidates.places(o.2));
        // A class is named at its declaration, though the copy holds its members.
        let mut texts: HashMap<String, Option<Text>> = HashMap::new();
        for (places, order) in places.iter_mut().zip(&order) {
            if order.2.level != Level::Class {
                continue;
            }
            for place in places.iter_mut() {
                let text = texts.entry(place.path.clone()).or_insert_with(|| Text::open(self.root(), &place.path));
                if let Some(text) = text.as_ref() {
                    if let Some(line) = class_line(text, place).filter(|line| *line > 0 && *line <= place.lines.0) {
                        place.lines.0 = line;
                    }
                }
            }
        }
        let versions = self.either(&candidates, &order.iter().map(|o| o.2).collect::<Vec<_>>());
        for (((places, order), versions), held) in places.iter_mut().zip(&mut order).zip(&versions).zip(&held) {
            let of_builds = |n: &usize| !matches!(versions, Versions::Kept(kept) if !kept.contains(n));
            let kept: Vec<usize> = held.iter().copied().filter(of_builds).collect();
            if kept.len() > 1 && kept.len() < places.len() {
                let mut n = 0..;
                places.retain(|_| kept.contains(&n.next().expect("without end")));
                order.1 = order.1.min(order.2.statements * (places.len() - 1) as u32);
            }
        }
        let tell = |(n, ((chance, saved, f, differ), mut places)): (usize, ((f32, u32, &sci_dup::Family, Option<(u32, u32)>), Vec<Place>))| {
            let foreign = places.iter().filter(|p| !theirs.holds(&p.path)).count() < 2;
            if !foreign {
                places.retain(|p| !theirs.holds(&p.path));
            }
            // As for one function compared with another: see `COPIED`.
            let whole = candidates.twins.count(candidates.paths(f)) > 1 && matches!(f.level, Level::Exact | Level::Renamed) && f.rank == Rank::Code && places.iter().all(|p| p.lines.1 - p.lines.0 + 1 >= WHOLE);
            let chance = if whole && functions.docs.len() < SMALL { chance.max(COPIED.1) } else { chance };
            let inverse = !f.level.stretch() && matches!(&places[..], [a, b] if sci_find::way::inverse(&a.name, &b.name));
            let chance = if inverse || apart(f) { chance * INVERSE } else { chance };
            // Copies are the code itself; two files that do the same job do not
            // say which of their functions are copies.
            // What is not told hides nothing.
            let least = if !same_job(f.level) { 1.0 } else if all { chance } else { 0.0 };
            let (within, told) = told.by(n, &places, chance, least);
            Family {
                level: f.level,
                rank: if foreign { Rank::Foreign } else if matches!(versions[n], Versions::All) { Rank::Either } else { f.rank },
                saved,
                within,
                told,
                also: Vec::new(),
                part: false,
                places,
                statements: f.statements,
                chance,
                verdict: None,
                why: None,
                others: Vec::new(),
                differ,
            }
        };
        let mut out = order.into_iter().zip(places).enumerate().map(tell).collect();
        candidates.copied(&mut out);
        // Millions of small things: nobody waits for them to be given back.
        std::thread::spawn(move || drop(candidates));
        out
    }

    /// Only what the first place of each family and the others do not share: nothing is
    /// executed. For many families, of which few will be shown.
    pub fn differs(&self, families: Vec<&mut Family>) {
        let pairs: Vec<(usize, usize)> = families.iter().enumerate().flat_map(|(i, f)| (1..f.places.len().min(COMPARED)).map(move |n| (i, n))).collect();
        let mut paths: Vec<String> = families.iter().flat_map(|f| f.places.iter().take(COMPARED)).map(|p| p.path.clone()).collect();
        paths.sort_unstable();
        paths.dedup();
        let texts = crate::parallel(&paths, |path| Text::open(self.root(), path));
        let texts: HashMap<String, Option<Text>> = paths.into_iter().zip(texts).collect();
        let found = crate::parallel(&pairs, |(i, n)| {
            let f = &families[*i];
            let side = |p: &'_ Place| texts[p.path.as_str()].as_ref();
            let (a, b) = (side(&f.places[0])?, side(&f.places[*n])?);
            evidence(self.root(), f.level, (a, &f.places[0]), (b, &f.places[*n]), false).0 .0
        });
        let mut found = found.into_iter();
        for f in families {
            f.why = found.next().expect("a family has two places");
            f.verdict = None;
            f.others = found.by_ref().take(f.places.len().min(COMPARED).saturating_sub(2)).map(|d| (d, None)).collect();
            renamed(f, &texts);
        }
    }

    fn hash(&self, path: &str) -> [u8; 32] {
        *blake3::hash(&crate::files::read(&self.root().join(path)).unwrap_or_default()).as_bytes()
    }

    /// Say what the first place of each family and the others do not share, and execute
    /// them side by side. It costs more than finding them all: for the
    /// families that are shown or corrected.
    pub fn prove(&self, families: &mut [Family]) {
        let pairs: Vec<(&Family, usize)> = families.iter().flat_map(|f| (1..f.places.len().min(COMPARED)).map(move |n| (f, n))).collect();
        let mut paths: Vec<&str> = families.iter().flat_map(|f| f.places.iter().take(COMPARED)).map(|p| p.path.as_str()).collect();
        paths.sort_unstable();
        paths.dedup();
        let bytes = crate::parallel(&paths, |path| crate::files::read(&self.root().join(path)).ok());
        let bytes: HashMap<&str, Option<Vec<u8>>> = paths.iter().copied().zip(bytes).collect();
        let hashes: HashMap<&str, blake3::Hash> = bytes.iter().map(|(p, b)| (*p, blake3::hash(b.as_deref().unwrap_or_default()))).collect();
        // What two places say depends on their files, on whether one package holds both, and on this program.
        let program = program();
        let keys: Vec<Option<store::Key>> = pairs.iter().map(|(f, n)| {
            let mut h = blake3::Hasher::new();
            h.update(program.as_ref()?).update(&[f.level as u8]);
            for p in [&f.places[0], &f.places[*n]] {
                h.update(p.path.as_bytes()).update(&[0]).update(hashes[p.path.as_str()].as_bytes());
                for n in [p.lines.0, p.lines.1, p.steps.0, p.steps.1, p.unit] {
                    h.update(&n.to_le_bytes());
                }
            }
            h.update(&[u8::from(one_package(self.root(), &f.places[0].path, &f.places[*n].path))]);
            h.finalize().as_bytes()[..16].try_into().ok()
        }).collect();

        let path = self.own().join("proofs.bin");
        let mut kept: Vec<(store::Key, Kept)> = store::load(&path).and_then(|b| postcard::from_bytes(&b).ok()).unwrap_or_default();
        kept.retain(|(k, p)| !keys.contains(&Some(*k)) || p.1.iter().all(|(path, hash)| self.hash(path) == *hash));
        let known: HashMap<store::Key, &Kept> = kept.iter().map(|(k, p)| (*k, p)).collect();
        let mut proofs: Vec<Option<Kept>> = keys.iter().map(|k| k.and_then(|k| known.get(&k).map(|p| (*p).clone()))).collect();
        let missing: Vec<usize> = (0..pairs.len()).filter(|i| proofs[*i].is_none()).collect();
        if !missing.is_empty() {
            let mut paths: Vec<&str> = missing.iter().flat_map(|i| [&pairs[*i].0.places[0], &pairs[*i].0.places[pairs[*i].1]]).map(|p| p.path.as_str()).collect();
            paths.sort_unstable();
            paths.dedup();
            let texts = crate::parallel(&paths, |path| Text::of(path, bytes[path].as_ref()?));
            let texts: HashMap<&str, Option<Text>> = paths.iter().copied().zip(texts).collect();
            let found = crate::parallel(&missing, |i| {
                let (f, n) = pairs[*i];
                let sides = [&f.places[0], &f.places[n]].map(|p| {
                    let text = texts[p.path.as_str()].as_ref()?;
                    Some((text, p))
                });
                let [Some(a), Some(b)] = sides else { return Kept::default() };
                let (proof, read) = evidence(self.root(), f.level, a, b, true);
                (proof, read.into_iter().map(|p| { let hash = self.hash(&p); (p, hash) }).collect())
            });
            for (i, proof) in missing.iter().zip(found) {
                proofs[*i] = Some(proof);
            }
            let now: HashMap<store::Key, &Kept> = keys.iter().zip(&proofs).filter_map(|(k, p)| Some(((*k)?, p.as_ref()?))).collect();
            let mut list: Vec<(store::Key, &Kept)> = now.iter().map(|(k, p)| (*k, *p)).collect();
            list.sort_unstable_by_key(|(k, _)| *k);
            list.extend(kept.iter().filter(|(k, _)| !now.contains_key(k)).map(|(k, p)| (*k, p)).take(PROOFS));
            // Run again next time if it cannot be written.
            let _ = store::save(&path, &postcard::to_allocvec(&list).expect("plain data"));
        }
        let proofs: Vec<Proof> = proofs.into_iter().map(|p| p.unwrap_or_default().0).collect();
        let wanted = proofs.iter().any(|(why, _)| why.as_ref().is_some_and(|why| property_only(why, true).is_some() || property_only(why, false).is_some()));
        let texts: HashMap<String, Option<Text>> = if wanted {
            let mut paths: Vec<String> = families.iter().flat_map(|f| f.places.iter().take(COMPARED)).map(|p| p.path.clone()).collect();
            paths.sort_unstable();
            paths.dedup();
            let loaded = crate::parallel(&paths, |path| Text::open(self.root(), path));
            paths.into_iter().zip(loaded).collect()
        } else {
            HashMap::new()
        };
        let mut proofs = proofs.into_iter();
        for f in families {
            (f.why, f.verdict) = proofs.next().expect("a family has two places");
            f.others = proofs.by_ref().take(f.places.len().min(COMPARED).saturating_sub(2)).collect();
            if wanted {
                renamed(f, &texts);
            }
        }
    }
}

/// What two places do not share, and whether they do the same.
pub type Proof = (Option<sci_dup::Diff>, Option<Verdict>);
/// The same, with the other files that it depends on, as they were.
type Kept = (Proof, Vec<(String, [u8; 32])>);
/// Places of one family compared with its first.
const COMPARED: usize = 12;
/// Proofs kept beside those just asked for.
const PROOFS: usize = 2_000;

/// What tells this program from another version of it.
pub(crate) fn program() -> Option<[u8; 32]> {
    let program = std::env::current_exe().and_then(std::fs::metadata).ok()?;
    let made = program.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    let mut h = blake3::Hasher::new();
    h.update(&program.len().to_le_bytes()).update(&made.as_nanos().to_le_bytes());
    Some(*h.finalize().as_bytes())
}

/// One place, unless the file changed since it was read.
fn side<'a>(level: Level, (text, p): (&'a Text, &Place)) -> Option<diff::Side<'a>> {
    let unit = text.record.units.get(p.unit as usize)?;
    let known = p.steps.0 <= p.steps.1 && (!level.stretch() || unit.steps.0 <= p.steps.0 && p.steps.1 <= unit.steps.1);
    known.then(|| diff::Side::new(&text.record, p.unit, level.stretch().then_some(p.steps)))
}

/// The function a place is. One that ends before the lines do, such as the
/// first of two given to a call, says nothing of the rest.
fn whole((text, p): (&Text, &Place)) -> Option<NodeId> {
    let last = text.bytes((p.lines.1, p.lines.1))?.0;
    text.at_line(p.lines.0).filter(|f| text.tree.node(*f).end as usize > last)
}

/// What a page holds outside its scripts, trimmed, line by line. The lines
/// of a script are in `source` as written, so they never stand here.
fn outside_same(a: &Text, b: &Text) -> bool {
    fn outside(t: &Text) -> impl Iterator<Item = &str> {
        t.whole.lines().zip(t.source.lines()).filter(|(o, s)| !o.trim().is_empty() && s.trim().is_empty()).map(|(o, _)| o.trim())
    }
    outside(a).eq(outside(b))
}

/// What two places do not share, and with `run` whether they do the same.
fn evidence(root: &Path, level: Level, a: (&Text, &Place), b: (&Text, &Place), run: bool) -> (Proof, Vec<String>) {
    let (Some(x), Some(y)) = (side(level, a), side(level, b)) else { return Default::default() };
    // A class is told from the line that names it, and compared from its first member.
    let own = [a, b].map(|(text, p)| {
        let first = text.record.steps.get(p.steps.0 as usize).map_or(p.lines.0, |s| s.line);
        Place { lines: (if level == Level::Class { first.clamp(p.lines.0, p.lines.1) } else { p.lines.0 }, p.lines.1), ..p.clone() }
    });
    let (a, b) = ((a.0, &own[0]), (b.0, &own[1]));
    let says = || match level {
        // Whole files: what a page holds outside its scripts is part of the
        // file, even though the tree reads the scripts alone.
        Level::File => words::Stretch::lines(a.0, a.1.lines).zip(words::Stretch::lines(b.0, b.1.lines)).is_some_and(|(x, y)| words::same(&x, &y)) && outside_same(a.0, b.0),
        Level::Region | Level::Block | Level::Class | Level::Module => words::Stretch::lines(a.0, a.1.lines).zip(words::Stretch::lines(b.0, b.1.lines)).is_some_and(|(x, y)| words::same(&x, &y)),
        _ => a.0.at_line(a.1.lines.0).zip(b.0.at_line(b.1.lines.0)).is_some_and(|(m, n)| words::same(&words::Stretch::function(a.0, m), &words::Stretch::function(b.0, n))),
    };
    let mut why = pair::told(diff::diff(&x, &y), says);
    let budget = Budget { options: OPTIONS, values: true, ..Budget::default() };
    let verdict = match level {
        _ if !run => None,
        Level::File | Level::Class | Level::Module => None,
        Level::Region | Level::Block => pair::pages((a.0, a.1.lines), (b.0, b.1.lines))
            .or_else(|| {
            let [x, y] = block::both(a, b)?;
            Some(pair::written(sci_run::compare((&x.0, x.1), (&y.0, y.1), &budget), says))
        }),
        _ => match (whole(a), whole(b)) {
            (Some(m), Some(n)) => Some(pair::execute(&a.0.side(m), &b.0.side(n), &budget)),
            _ => None,
        },
    };
    let wide = matches!(level, Level::File | Level::Class | Level::Module);
    let nodes = |(text, p): (&Text, &Place)| match level {
        // What differs among all that they hold is told; what they read beside it, when nothing does.
        _ if wide => text.bytes(p.lines).filter(|_| why.same()).map(|(from, to)| {
            let inside = |f: &NodeId| (from..to).contains(&(text.tree.node(*f).start as usize));
            text.tree.functions().filter(inside).collect()
        }),
        Level::Region | Level::Block => text.statements(p.lines),
        _ => whole((text, p)).map(|f| vec![f]),
    };
    let (Some(m), Some(n)) = (nodes(a), nodes(b)) else { return ((Some(why), verdict), Vec::new()) };
    let mut around = around(root, (a.0, &m), (b.0, &n));
    around.tell(&mut why);
    let read = std::mem::take(&mut around.read);
    let mut verdict = verdict.map(|v| around.judge(v));
    if let ([m], [n]) = (m.as_slice(), n.as_slice()) {
        signature(&mut why, &mut verdict, (a.0, *m), (b.0, *n));
    }
    ((Some(why), verdict), read)
}

/// What their signatures set apart, when the only differences are calls the
/// trial could not run in either function: said in words, and no claim of
/// the trial stands.
fn signature(why: &mut sci_dup::Diff, verdict: &mut Option<Verdict>, a: (&Text, NodeId), b: (&Text, NodeId)) {
    // A body of one line is told as one statement apart when it calls something else.
    if why.only_a.len() > 1 || why.only_b.len() > 1 || !why.changed.is_empty() {
        return;
    }
    let callees = |(text, f): (&Text, NodeId)| {
        text.tree
            .subtree(f)
            .filter(|n| text.tree.node(*n).kind == Kind::Call)
            .filter_map(|c| text.tree.child(c, Role::Callee))
            .map(|c| text.tree.name(c).rsplit('.').next().unwrap_or("").to_owned())
            .collect::<Vec<_>>()
    };
    let known = |(text, _): (&Text, NodeId), name: &str| {
        text.tree.functions().any(|g| text.tree.name(g).rsplit('.').next() == Some(name) && text.tree.child(g, Role::Body).is_some())
    };
    let (ca, cb) = (callees(a), callees(b));
    if ca.len() != cb.len() {
        return;
    }
    let mut unknown = false;
    for (x, y) in ca.iter().zip(&cb) {
        if x != y {
            if known(a, x) || known(b, y) {
                return;
            }
            unknown = true;
        }
    }
    if !unknown {
        return;
    }
    let returns = |(text, f): (&Text, NodeId)| text.tree.child(f, Role::Type).map(|t| text.tree.name(t).trim().to_owned()).filter(|t| !t.is_empty());
    let mut note = Vec::new();
    if let (Some(x), Some(y)) = (returns(a), returns(b)) {
        if x != y {
            note.push(format!("they return {x} and {y}"));
        }
    }
    let (athrow, bthrow) = (a.0.tree.node(a.1).is(flag::THROW), b.0.tree.node(b.1).is(flag::THROW));
    if athrow != bthrow {
        note.push(if bthrow { "the second can throw".into() } else { "the first can throw".into() });
    }
    let (aasync, basync) = (a.0.tree.node(a.1).is(flag::ASYNC), b.0.tree.node(b.1).is(flag::ASYNC));
    if aasync != basync {
        note.push(if basync { "the second is async".into() } else { "the first is async".into() });
    }
    if note.is_empty() {
        return;
    }
    why.note = note;
    if matches!(verdict, Some(Verdict::Equal { worlds: 1.., .. } | Verdict::Mergeable { worlds: 1.., .. })) {
        *verdict = Some(Verdict::Hollow { worlds: 0, coverage: sci_run::Coverage::default() });
    }
}

/// The names of the values that differ, when nothing but values with no
/// lines of their own differ: no statement apart, no swap in the lines.
fn property_only(why: &sci_dup::Diff, first: bool) -> Option<Vec<String>> {
    if !why.only_a.is_empty() || !why.only_b.is_empty() || !why.changed.is_empty() || why.rest {
        return None;
    }
    let swaps: Vec<&sci_dup::diff::Swap> = why.swaps.iter().filter(|s| s.what != Some(What::Local)).collect();
    if swaps.is_empty() || swaps.iter().any(|s| !s.lines.is_empty()) {
        return None;
    }
    swaps.iter().map(|s| if first { &s.a } else { &s.b }.split_once(" = ").map(|(n, _)| n.to_owned())).collect()
}

/// The class a place is named for, when every differing value is a property
/// default of that class, outside the lines that are copied.
fn class_of(text: &Text, place: &Place, wanted: &[String]) -> Option<(String, (u32, u32))> {
    let line_of = |byte: u32| text.source.as_bytes()[..(byte as usize).min(text.source.len())].iter().filter(|b| **b == b'\n').count() as u32 + 1;
    let mut found = None;
    for name in wanted {
        let mut hit = None;
        for class in text.tree.subtree(0).filter(|n| text.tree.node(*n).kind == Kind::Class) {
            let members: Vec<NodeId> = match text.tree.child(class, Role::Body) {
                Some(body) => text.tree.children(body).collect(),
                None => text.tree.children(class).collect(),
            };
            for member in members {
                if text.tree.node(member).kind != Kind::Let {
                    continue;
                }
                if text.tree.with_role(member, Role::Target).any(|t| text.tree.name(t) == name.as_str()) {
                    hit = Some((class, member));
                }
            }
        }
        let (class, member) = hit?;
        let at = text.tree.node(member);
        if line_of(at.start) >= place.lines.0 && line_of(at.end.saturating_sub(1)) <= place.lines.1 {
            return None;
        }
        let node = text.tree.node(class);
        let lines = (line_of(node.start), line_of(node.end.saturating_sub(1)));
        if place.lines.0 < lines.0 || place.lines.1 > lines.1 {
            return None;
        }
        let named = (text.tree.name(class).to_owned(), lines);
        if found.as_ref().is_some_and(|f| *f != named) {
            return None;
        }
        found = Some(named);
    }
    found
}

/// A place whose differences are all property defaults is the class's place.
fn renamed(f: &mut Family, texts: &HashMap<String, Option<Text>>) {
    let mut names = Vec::with_capacity(f.places.len());
    for (i, place) in f.places.iter().enumerate() {
        // `why` is of the first two, `others` of each of the next.
        let (why, first) = if i < 2 { (f.why.as_ref(), i == 0) } else { (f.others.get(i - 2).and_then(|(d, _)| d.as_ref()), false) };
        let text = texts.get(&place.path).and_then(Option::as_ref);
        let found = why.and_then(|why| property_only(why, first)).zip(text).and_then(|(wanted, text)| class_of(text, place, &wanted));
        names.push(found);
    }
    for (place, name) in f.places.iter_mut().zip(names) {
        if let Some((name, lines)) = name {
            place.name = name;
            place.lines = lines;
        }
    }
}

/// Places of the families told so far, by file, each with the number of its
/// family; then how sure another must be, more than that, to be told inside.
#[derive(Default)]
struct Told {
    /// A number for each path.
    paths: HashMap<String, usize>,
    /// Of each file, the lines of the families told, and which one.
    lines: Vec<Vec<((u32, u32), usize)>>,
    /// What each family asks of those that it holds.
    least: Vec<f32>,
}

impl Told {
    /// The first family that has every one of these places, half of its lines
    /// at least, in places of its own; and whether this one, the `n`th, is to
    /// be told: it is surer than what each of those that have it asks, `least`
    /// for this one. Remembers it then.
    fn by(&mut self, n: usize, places: &[Place], sure: f32, least: f32) -> (Option<usize>, bool) {
        let holds = |of: (u32, u32), p: (u32, u32)| 2 * (of.1.min(p.1) + 1).saturating_sub(of.0.max(p.0)) > p.1 - p.0;
        let files: Vec<usize> = places.iter().map(|p| self.paths.get(&p.path).copied().unwrap_or_else(|| {
            self.lines.push(Vec::new());
            self.paths.insert(p.path.clone(), self.lines.len() - 1);
            self.lines.len() - 1
        })).collect();
        let near = |(p, file): (&Place, &usize)| self.lines[*file].iter().filter(|(of, _)| holds(*of, p.lines)).map(|(of, f)| (*f, (*file, *of))).collect::<Vec<_>>();
        let each: Vec<Vec<_>> = places.iter().zip(&files).map(near).collect();
        let by = each[0].iter().filter(|(f, first)| {
            each.iter().all(|e| e.iter().any(|(g, _)| g == f))
                // Two places inside one: it repeats itself.
                && each[1..].iter().flatten().any(|(g, other)| g == f && other != first)
        });
        let by: Vec<usize> = by.map(|(f, _)| *f).collect();
        let told = by.iter().all(|f| self.least[*f] < sure);
        self.least.push(least);
        if told {
            places.iter().zip(files).for_each(|(p, file)| self.lines[file].push((p.lines, n)));
        }
        (by.first().copied(), told)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proof(source: &str, lines: [(u32, u32); 2]) -> Option<Verdict> {
        let text = Text::read("a.js", source.into()).expect("javascript");
        let place = |lines: (u32, u32)| Place { path: "a.js".into(), name: String::new(), lines, unit: text.record.units.iter().position(|u| u.lines.0 == lines.0).expect("a unit") as u32, steps: (0, 0) };
        let [a, b] = lines.map(place);
        evidence(Path::new("/nowhere"), Level::Gapped, (&text, &a), (&text, &b), true).0 .1
    }

    #[test]
    fn signatures_under_unknown_calls_are_said_in_words() {
        let said = |second: &str| {
            let source = format!("func first(m: Monitor) async -> Int? {{\n    return await m.recommendedContextLength()\n}}\n{second}\nprotocol Monitor {{\n    func recommendedContextLength() async -> Int?\n    func availableMemory() async throws -> UInt64?\n    func totalMemory() async -> UInt64?\n}}\n");
            let text = Text::read("a.swift", source.into()).expect("swift");
            let place = |lines: (u32, u32)| Place { path: "a.swift".into(), name: String::new(), lines, unit: text.record.units.iter().position(|u| u.lines.0 == lines.0).expect("a unit") as u32, steps: (0, 0) };
            let (a, b) = (place((1, 3)), place((4, 6)));
            evidence(Path::new("/nowhere"), Level::Gapped, (&text, &a), (&text, &b), true).0
        };
        let (why, verdict) = said("func second(m: Monitor) async -> UInt64? {\n    return await m.totalMemory()\n}");
        let why = why.expect("a diff");
        assert_eq!(why.note, ["they return Int? and UInt64?"], "{why:?}");
        assert!(matches!(verdict, Some(Verdict::Hollow { worlds: 0, .. })), "{verdict:?}");
        // The same return type and effects: nothing is set apart.
        let (why, verdict) = said("func second(m: Monitor) async -> Int? {\n    return await m.totalMemory()\n}");
        let why = why.expect("a diff");
        assert!(why.note.is_empty(), "{why:?}");
        assert!(!matches!(verdict, Some(Verdict::Hollow { worlds: 0, .. })), "{verdict:?}");
    }

    #[test]
    fn what_is_around_the_function_is_not_passed_over() {
        let one = |to: &str, name: &str| format!("{to}(function ({name}, n) {{\n  let sum = 0;\n  for (const x of {name}) {{\n    if (x > n) sum += x * 2;\n  }}\n  return sum;\n}});\n");
        let said = |to: &str| proof(&(one("each", "xs") + &one(to, "ys")), [(1, 7), (8, 14)]);
        assert!(matches!(said("each"), Some(Verdict::Same | Verdict::Equal { .. })), "{:?}", said("each"));
        assert!(matches!(said("once"), Some(Verdict::Equal { assuming, .. }) if assuming.join("").contains("the calls they are given to")), "{:?}", said("once"));
        // The lines hold more than the function that starts them.
        assert!(proof(&(one("each", "xs") + &one("each", "ys")), [(1, 8), (8, 14)]).is_none());
    }
}
