//! All that may be written several times, in one list, for an agent that will
//! sort it: copies of code, constants and conditions, lines of pages and
//! scripts, the surest first. A person is told much less: see
//! [`Family::likely`](crate::copies::Family::likely).
use crate::copies::{program, same_job, Family};
use crate::imposed::imposed;
use crate::once::once;
use crate::theirs::Theirs;
use crate::{files, parallel, safely, Engine, Functions, State};
use sci_dup::Rank;
use sci_langs::script;
use sci_rules::{lines, near, values, Finding};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, BTreeSet, HashMap};

/// Lines, or values without a name, written several times where no function is
/// or inside longer ones. No reader has judged them yet: they are told to nobody
/// else.
#[derive(Serialize, Deserialize)]
pub struct Repeated {
    pub what: Said,
    pub places: Vec<(String, (u32, u32))>,
    /// The longest of these lines, or these values, as the first place has them.
    pub says: Vec<String>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Said {
    Lines,
    Values,
}

impl Said {
    pub fn word(self) -> &'static str {
        match self {
            Self::Lines => "lines",
            Self::Values => "values",
        }
    }
}

#[derive(Serialize, Deserialize)]
pub enum Entry {
    Copies(Family),
    Data(Finding),
    Repeated(Repeated),
}

/// Below it, a job that two functions may share is a guess: no line for it.
const GUESS: f32 = 0.05;

impl Entry {
    /// Copies that are worth merging more often than not, by the votes the chance was learnt on.
    pub fn sure(&self) -> bool {
        matches!(self, Entry::Copies(f) if f.likely())
    }

    fn files(&self) -> BTreeSet<&str> {
        match self {
            Entry::Copies(f) => f.places.iter().map(|p| p.path.as_str()).collect(),
            Entry::Data(f) => f.places.iter().map(|p| p.path.as_str()).collect(),
            Entry::Repeated(f) => f.places.iter().map(|p| p.0.as_str()).collect(),
        }
    }
}

/// One list of several, each in its own order, the surest first. What makes one sure in
/// its list says nothing of the others: the first tenth of each comes before the second
/// tenth of any. Then who read two of the same files has less to learn from a third.
fn shared_out(parts: Vec<Vec<Entry>>) -> Vec<Entry> {
    let mut all: Vec<(f64, Entry)> = Vec::new();
    for part in parts {
        let count = part.len() as f64;
        all.extend(part.into_iter().enumerate().map(|(n, entry)| ((n as f64 + 0.5) / count, entry)));
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut numbers: HashMap<BTreeSet<&str>, usize> = HashMap::new();
    let subjects: Vec<usize> = all.iter().map(|(_, entry)| {
        let next = numbers.len();
        *numbers.entry(entry.files()).or_insert(next)
    }).collect();
    let mut taken = vec![0u64; numbers.len()];
    // The square of its number, by the entries of the same files that came before.
    let cost = |n: usize, taken: &[u64]| (n as u64 + 1).pow(2) * (1 + taken[subjects[n]]);
    let mut left: BinaryHeap<Reverse<(u64, usize)>> = (0..all.len()).map(|n| Reverse((cost(n, &taken), n))).collect();
    let mut order = Vec::with_capacity(all.len());
    while let Some(Reverse((was, n))) = left.pop() {
        let now = cost(n, &taken);
        if now > was {
            left.push(Reverse((now, n)));
            continue;
        }
        taken[subjects[n]] += 1;
        order.push(n);
    }
    let mut all: Vec<Option<Entry>> = all.into_iter().map(|(_, entry)| Some(entry)).collect();
    order.into_iter().filter_map(|n| all[n].take()).collect()
}

/// Families of each kind that are put in the list: nobody reads so many, and what
/// they say twice is looked for among all of them.
const MOST: usize = 3_000;

/// The [`MOST`] surest, in the order they come.
fn surest(mut families: Vec<Family>) -> Vec<Family> {
    if families.len() > MOST {
        let mut chances: Vec<f32> = families.iter().map(|f| f.chance).collect();
        chances.sort_unstable_by(|a, b| b.total_cmp(a));
        families.retain(|f| f.chance >= chances[MOST - 1]);
        families.truncate(2 * MOST);
    }
    families
}

/// Those of `sci_rules`' [`lines`], [`values`] and [`near`].
#[derive(Serialize, Deserialize)]
struct Written {
    lines: Vec<Repeated>,
    values: Vec<Repeated>,
    near: Vec<Repeated>,
}

/// Bytes of a page after which only its lines are compared.
const LARGE: usize = 300_000;

/// Whether a file lists the sums of what a build fetches, as `verification-metadata.xml` does: a tool writes it.
fn sums(source: &str) -> bool {
    let sum = |line: &&str| line.len() >= 40 && line.as_bytes().split(|b| !b.is_ascii_hexdigit()).any(|w| w.len() >= 40);
    let count = source.lines().filter(sum).count();
    count >= 8 && 10 * count >= source.lines().count()
}

/// What the list already tells: lines of each file, and which of its entries has them.
#[derive(Default)]
struct Known(HashMap<String, Vec<((u32, u32), usize)>>, usize);

impl Known {
    fn add<'a>(&mut self, places: impl Iterator<Item = (&'a str, (u32, u32))>) {
        for (path, lines) in places {
            self.0.entry(path.to_owned()).or_default().push((lines, self.1));
        }
        self.1 += 1;
    }

    /// Whether one entry has two of these places, each in another of its own: half of their
    /// lines at least with `half`.
    fn tells(&self, r: &Repeated, half: bool) -> bool {
        let mut seen: HashMap<usize, (&str, (u32, u32))> = HashMap::new();
        r.places.iter().any(|(path, (from, to))| {
            let list = self.0.get(path).into_iter().flatten();
            let has = |of: &(u32, u32)| {
                let both = (of.1.min(*to) + 1).saturating_sub(of.0.max(*from));
                if half { 2 * both > to - from + 1 } else { both > 0 }
            };
            list.filter(|(of, _)| has(of)).any(|(of, n)| *seen.entry(*n).or_insert((path, *of)) != (path.as_str(), *of))
        })
    }
}

impl Engine {
    /// The first ones first: see [`shared_out`]. Those of one file and another are not
    /// left out for being unsure: who asks is to judge them.
    ///
    /// The last answer is kept: an agent asks for it several times, page after page.
    pub fn list(&self, state: &State, functions: &Functions) -> Vec<Entry> {
        let theirs = self.theirs(state);
        let others = self.others(&theirs);
        let key = self.key(state, &theirs).zip(others).map(|(code, others)| *blake3::hash(&[code, others].concat()).as_bytes());
        self.once_for("list.bin", key, || self.listed(state, functions, others, &theirs))
    }

    /// This program, and every file that [`Engine::repeated`] or the search of data reads by itself.
    /// `None` when one could change again without its time moving.
    fn others(&self, theirs: &Theirs) -> Option<[u8; 32]> {
        let paths = files::others(self.root(), |path| sci_rules::reads_data(path) || near::reads(path) || sci_langs::unsure(path));
        let mut h = blake3::Hasher::new();
        h.update(&program()?);
        for (path, entry) in paths.iter().zip(parallel(&paths, |path| files::entry(self.root(), path.clone()).ok())) {
            h.update(path.as_bytes()).update(&[0, u8::from(theirs.holds(path))]);
            if let Some(entry) = entry {
                h.update(&files::settled(entry.modified)?.to_le_bytes()).update(&entry.bytes.to_le_bytes());
            }
        }
        Some(*h.finalize().as_bytes())
    }

    fn listed(&self, state: &State, functions: &Functions, others: Option<[u8; 32]>, theirs: &Theirs) -> Vec<Entry> {
        let (families, (data, written)) = std::thread::scope(|scope| {
            let rest = scope.spawn(|| (sci_rules::find(&self.facts_with(state, theirs)), self.once_for("written.bin", others, || self.repeated(theirs))));
            (self.copies_with(state, functions, true, theirs), rest.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
        });
        // Two functions of the same job do not say which of their lines are copies.
        let loose: Vec<bool> = families.iter().map(|f| same_job(f.level)).collect();
        let own = |f: &Family| f.told || !same_job(f.level) && f.within.is_some_and(|n| loose[n]);
        let (jobs, copies): (Vec<Family>, Vec<Family>) = families.into_iter().filter(|f| f.rank != Rank::Foreign && own(f) && !(same_job(f.level) && f.chance < GUESS)).partition(|f| same_job(f.level));
        let source = |path: &str| files::text(&self.root().join(path)).ok();
        let asked = |f: &Family| !imposed(f.level, f.statements, &f.places, source);
        let (copies, jobs): (Vec<Family>, Vec<Family>) = (copies.into_iter().filter(asked).collect(), jobs.into_iter().filter(asked).collect());
        let (copies, jobs) = (surest(copies), surest(jobs));
        let mut families = once(copies);
        families.extend(once(jobs));
        let Written { mut lines, mut values, mut near } = written;
        let mut known = Known::default();
        for f in &families {
            known.add(f.places.iter().chain(&f.also).map(|p| (p.path.as_str(), p.lines)));
        }
        lines.retain(|r| !known.tells(r, true));
        // Lines that say it all are not told again for the values they hold.
        data.iter().for_each(|f| known.add(f.places.iter().map(|p| (p.path.as_str(), p.lines))));
        let add = |all: &[Repeated], known: &mut Known| all.iter().for_each(|r| known.add(r.places.iter().map(|(path, lines)| (path.as_str(), *lines))));
        add(&lines, &mut known);
        values.retain(|r| !known.tells(r, false));
        // The last ones say only what is left.
        add(&values, &mut known);
        near.retain(|r| !known.tells(r, true));
        near.truncate(near::TOLD);
        families.sort_by(|a, b| b.chance.total_cmp(&a.chance));
        let parts = [families.into_iter().map(Entry::Copies).collect(), data.into_iter().map(Entry::Data).collect()];
        shared_out(parts.into_iter().chain([lines, values, near].map(|part| part.into_iter().map(Entry::Repeated).collect())).collect())
    }

    fn repeated(&self, theirs: &Theirs) -> Written {
        let paths = files::others(self.root(), |path| (near::reads(path) || sci_langs::unsure(path)) && !theirs.holds(path));
        let source = |path: &str| {
            let full = self.root().join(path);
            let short = std::fs::symlink_metadata(&full).is_ok_and(|m| m.is_file() && m.len() <= lines::longest(path));
            files::text(&full).ok().filter(|source| short && !files::generated(source) && !sums(source))
        };
        let read = |path: &String| {
            let read = || {
                let source = source(path)?;
                // A script goes by what its first line says.
                let told = script::told(path, &source);
                let lines = if lines::reads(&told) { lines::read(&told, &source) } else { lines::Text::default() };
                // Of a very large page, only the lines written again as they are.
                if source.len() > LARGE || !near::reads(&told) {
                    return Some((told.into_owned(), (lines, (Vec::new(), near::Words::new()))));
                }
                let values = if sci_langs::may_read(&told) { values::read(&source) } else { Vec::new() };
                Some((told.into_owned(), (lines, (values, near::read(&source)))))
            };
            safely(read).flatten().unwrap_or_else(|| (path.clone(), Default::default()))
        };
        type Read = (String, (lines::Text, (Vec<values::Value>, near::Words)));
        let (told, read): (Vec<String>, Vec<_>) = parallel(&paths, read).into_iter().map(|r: Read| r).unzip();
        let (texts, as_words): (Vec<lines::Text>, Vec<_>) = read.into_iter().unzip();
        let (values, words): (Vec<Vec<values::Value>>, Vec<near::Words>) = as_words.into_iter().unzip();
        let words: Vec<(&str, near::Words)> = told.iter().map(String::as_str).zip(words).collect();
        let texts: Vec<(&str, lines::Text)> = told.iter().map(String::as_str).zip(texts).collect();
        let named = |places: Vec<(usize, (u32, u32))>| places.into_iter().map(|(file, lines)| (paths[file].clone(), lines)).collect();
        let longest = |(file, (from, to)): (usize, (u32, u32))| {
            let first = source(&paths[file]).unwrap_or_default();
            first.lines().take(to as usize).skip(from as usize - 1).max_by_key(|l| l.trim().len()).unwrap_or("").trim().to_owned()
        };
        // The first place of each is read again, for what it says.
        let lines = lines::find(&texts);
        let lines_say = parallel(&lines, |g| vec![longest(g.places[0])]);
        let lines = lines.into_iter().zip(lines_say).map(|(g, says)| Repeated { what: Said::Lines, says, places: named(g.places) });
        // Most of the first ones may be told by the list already.
        let near: Vec<_> = near::find(&words).into_iter().take(MOST).collect();
        let near_say = parallel(&near, |g| vec![longest(g.places[0])]);
        let near = near.into_iter().zip(near_say).map(|(g, says)| Repeated { what: Said::Lines, says, places: named(g.places) });
        let values = values::find(&values);
        let values_say = parallel(&values, |g| {
            let (file, lines) = g.places[0];
            values::texts(&source(&paths[file]).unwrap_or_default(), lines, &g.values)
        });
        let values = values.into_iter().zip(values_say).map(|(g, says)| Repeated { what: Said::Values, says, places: named(g.places) });
        Written { lines: lines.collect(), values: values.collect(), near: near.collect() }
    }
}

#[cfg(test)]
mod tests {
    fn lines(path: &str, count: u32) -> Vec<super::Entry> {
        let one = |n| super::Entry::Repeated(super::Repeated { what: super::Said::Lines, places: vec![(path.to_owned(), (n, n)), ("b".to_owned(), (n, n))], says: Vec::new() });
        (1..=count).map(one).collect()
    }

    fn shared(parts: Vec<Vec<super::Entry>>) -> Vec<String> {
        let said = |e: super::Entry| match e {
            super::Entry::Repeated(r) => format!("{}{}", r.places[0].0, r.places[0].1 .0),
            _ => String::new(),
        };
        super::shared_out(parts).into_iter().map(said).collect()
    }

    #[test]
    fn each_searcher_has_its_share_and_the_same_files_come_again_later() {
        // Four of one and two of the other: the halves of each go together.
        assert_eq!(shared(vec![lines("x", 4), lines("y", 2)]), ["x1", "y1", "x2", "x3", "y2", "x4"]);
        // The second of the same files gives way to what is just after it.
        let two = |n: usize, path: &str| lines(path, 9).swap_remove(n);
        assert_eq!(shared(vec![vec![two(0, "x"), two(1, "x"), two(2, "x"), two(0, "z")]]), ["x1", "x2", "z1", "x3"]);
        assert!(shared(vec![Vec::new()]).is_empty());
    }

    #[test]
    fn a_list_of_sums_is_written_by_a_tool() {
        let part = |n: u32| format!("<component name=\"a{n}\">\n<artifact>\n<sha256 value=\"{n:064x}\"/>\n</artifact>\n</component>\n");
        assert!(super::sums(&(0..12).map(part).collect::<String>()));
        assert!(!super::sums(&(0..3).map(part).collect::<String>()));
        assert!(!super::sums(&"color: #ffffff;\n".repeat(40)));
    }
}
