//! Functions and classes of the project that do the same job, however they are written.
//!
//! [`crate::copies`] finds code that looks alike. Here every function is asked what `find` is
//! asked of a draft: which others are closest, by the words they use and by what they mean. A
//! class is the sum of its methods. Those that are all close to each other make a family.
use crate::closest::{dot, Closest, List, Wide};
use crate::{parts, Functions};
use sci_dup::record::trait_;
use sci_dup::{Index, Level, Member, Rank};
use sci_find::terms::Terms;
use sci_find::Doc;
use sci_meaning::{Meaning, DIMS};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Neighbours kept for each function.
const KEPT: usize = 8;
/// A shorter function is only found when it is a copy.
const LINES: u32 = 4;
const STATEMENTS: u32 = 2;
/// Least [`Kin::score`] of two members of a family.
const LEAST: f32 = 1.2;
/// The same, of two that have a name nobody else has: `RateLimiter` twice is worth a look.
const NAMESAKES: f32 = 0.4;
/// Places of one name, at most, for it to say something.
const RARE: usize = 4;
/// The same, of two parts of functions: there are many more of them.
const PARTS: f32 = 1.6;
/// Parts and functions compared at once, at most: the longest functions first.
const PARTED: usize = 40_000;
/// Functions of a file for it to be compared as a whole.
const OPERATIONS: usize = 3;
/// What a likeness of meaning of 1 is worth, beside the 1 of functions that use the same words.
const MEANING: f32 = 1.5;

/// Least share of the score of the pair that brings two groups together, for each other pair.
const EVEN: f32 = 0.85;
/// The same, of the closest pair of each group.
const LOOSE: f32 = 0.7;

pub const NAMES: [&str; 6] = ["words", "meaning", "rank_near", "rank_far", "ahead", "said"];
/// Of a family nobody looked for by its meaning.
pub const NOTHING: [f32; NAMES.len()] = [-1.0; NAMES.len()];

/// Two places close to each other.
#[derive(Clone, Copy, Debug)]
struct Kin {
    a: usize,
    b: usize,
    /// Likeness of their words and of their meaning, from 0 to 1.
    words: f32,
    meaning: f32,
    /// How many are closer to the one, and to the other; `KEPT` when it is not among them.
    ranks: (u32, u32),
}

impl Kin {
    fn score(&self) -> f32 {
        score(self.words, self.meaning)
    }
}

fn score(words: f32, meaning: f32) -> f32 {
    words + MEANING * meaning
}

/// The words of a function, each with its weight; the squares sum to 1.
type Words = Vec<(u32, f32)>;

/// Of these functions together.
fn words(functions: &Functions, terms: &[Option<Vec<Terms>>], docs: &[Doc]) -> Words {
    let said = |doc: &Doc| {
        let (file, function) = functions.docs[*doc as usize];
        terms[file as usize].as_ref()?.get(function as usize)
    };
    let field = sci_find::Weights::default().field;
    let mut out: Words = Vec::new();
    let mut all: Vec<_> = docs.iter().filter_map(said).flatten().collect();
    all.sort_unstable();
    for (term, from, count) in all {
        let weight = field[*from as usize] * functions.index.weight(*term) * f32::from((*count).min(3)).sqrt();
        match out.last_mut().filter(|last| last.0 == *term) {
            Some(last) => last.1 += weight,
            None => out.push((*term, weight)),
        }
    }
    unit(&mut out);
    out
}

/// Makes the squares sum to 1.
fn unit(words: &mut Words) {
    let length = words.iter().map(|w| w.1 * w.1).sum::<f32>().sqrt().max(f32::MIN_POSITIVE);
    words.iter_mut().for_each(|w| w.1 /= length);
}

fn shared(a: &Words, b: &Words) -> f32 {
    let (mut i, mut j, mut sum) = (0, 0, 0.0);
    while let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
        match x.0.cmp(&y.0) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                sum += x.1 * y.1;
                (i, j) = (i + 1, j + 1);
            }
        }
    }
    sum
}

/// What these functions mean together.
fn meaning(functions: &Functions, docs: &[Doc]) -> Wide {
    let mut numbers = Box::new([0i8; DIMS]);
    if let [doc] = docs {
        numbers = functions.meanings()[*doc as usize].wide();
    } else {
        let mut sum = [0f32; DIMS];
        for doc in docs {
            let one = functions.meanings()[*doc as usize].wide();
            // A long method says more of its class than a short one.
            let share = f32::from(functions.get(*doc).2.statements).sqrt() / (dot(&one, &one) as f32).sqrt().max(1.0);
            sum.iter_mut().zip(one.iter()).for_each(|(s, x)| *s += share * f32::from(*x));
        }
        let most = sum.iter().fold(f32::MIN_POSITIVE, |m, x| m.max(x.abs()));
        numbers.iter_mut().zip(sum).for_each(|(n, x)| *n = (x / most * 7.0).round() as i8);
    }
    Wide::new(numbers)
}

/// The document of each function of the index of copies.
pub struct Docs<'a> {
    functions: &'a Functions,
    index: &'a Index,
    /// What each function says, by file.
    terms: Vec<Option<Vec<Terms>>>,
    of: Vec<Vec<Option<Doc>>>,
}

/// A function or a class that may be written elsewhere too.
struct Item {
    member: Member,
    name: String,
    /// The functions it is made of, or the one it is a part of.
    docs: Vec<Doc>,
    rank: Rank,
    statements: u32,
    /// Steps of the function, for a part of one.
    whole: (u32, u32),
}

/// Places of the families already found, by file, each with the number of its family.
#[derive(Default)]
struct Held(HashMap<u32, Vec<((u32, u32), usize)>>, usize);

impl Held {
    fn add(&mut self, members: &[Member]) {
        for m in members {
            self.0.entry(m.file).or_default().push((m.lines, self.1));
        }
        self.1 += 1;
    }

    /// A family has both, half of their lines at least, in two places of its own.
    fn has(&self, a: &Member, b: &Member) -> bool {
        let near = |m: &Member| {
            let half = m.lines.1 - m.lines.0;
            let list = self.0.get(&m.file).into_iter().flatten();
            let list = list.filter(move |(of, _)| 2 * (of.1.min(m.lines.1) + 1).saturating_sub(of.0.max(m.lines.0)) > half);
            list.map(|(of, family)| (*family, (m.file, *of))).collect::<Vec<_>>()
        };
        let other = near(b);
        near(a).iter().any(|(f, place)| other.iter().any(|(g, of)| f == g && place != of))
    }
}

/// Places that do the same job, and what was measured of them.
pub struct Job {
    pub family: sci_dup::Family,
    pub numbers: [f32; NAMES.len()],
}

impl<'a> Docs<'a> {
    pub fn new(functions: &'a Functions, terms: Vec<Option<Vec<Terms>>>, index: &'a Index) -> Self {
        let mut first: HashMap<&str, HashMap<u32, Vec<Doc>>> = HashMap::new();
        for doc in 0..functions.docs.len() as Doc {
            let (path, _, f) = functions.get(doc);
            first.entry(path).or_default().entry(f.start_line).or_default().push(doc);
        }
        let of = |file: &sci_dup::File| {
            let starts = first.get(file.path.as_str());
            let unit = |u: &sci_dup::Unit| {
                let near = starts?.get(&u.lines.0)?.iter().filter(|_| !u.is(trait_::MODULE));
                near.copied().min_by_key(|doc| functions.get(*doc).2.end_line.abs_diff(u.lines.1))
            };
            file.record.units.iter().map(unit).collect()
        };
        Self { functions, index, terms, of: index.files.iter().map(of).collect() }
    }

    /// What is known of a family of copies: how alike its first two functions are.
    pub fn numbers(&self, family: &sci_dup::Family) -> [f32; NAMES.len()] {
        let mut out = NOTHING;
        if family.level.stretch() || family.level == Level::File {
            return out;
        }
        let doc = |m: &Member| self.of[m.file as usize][m.unit as usize];
        if let (Some(a), Some(b)) = (doc(&family.members[0]), doc(&family.members[1])) {
            out[0] = shared(&words(self.functions, &self.terms, &[a]), &words(self.functions, &self.terms, &[b]));
            out[1] = meaning(self.functions, &[a]).alike(&meaning(self.functions, &[b]));
            out[5] = self.said(&[&[a], &[b]]);
        }
        out
    }

    /// Functions that say the name of the one most spoken of.
    fn said(&self, places: &[&[Doc]]) -> f32 {
        let name = |doc: &Doc| {
            let name = &self.functions.get(*doc).2.name;
            let whole = sci_find::terms::of_words(name.rsplit(['.', ':']).next().unwrap_or(name));
            let whole = whole.iter().filter(|t| t.1 == sci_find::terms::Field::Whole);
            whole.map(|t| self.functions.index.count(t.0)).max().unwrap_or(0)
        };
        let most = places.iter().filter_map(|docs| docs.iter().map(name).max()).max();
        (1.0 + most.unwrap_or(0) as f32).ln()
    }

    /// Every family of functions, classes, files, then parts of functions, that do the same job;
    /// the parts if asked for, and only where neither `copies` nor whole functions say it already.
    pub fn jobs(&self, root: &Path, copies: &[sci_dup::Family], parts: bool, closest: &mut Closest) -> Vec<Job> {
        let mut held = Held::default();
        copies.iter().for_each(|f| held.add(&f.members));
        let tested = self.functions.tested();
        let (mut functions, mut classes, mut modules) = (Vec::new(), Vec::new(), Vec::new());
        for (f, file) in self.index.files.iter().enumerate() {
            let path = sci_dup::path_traits(&file.path);
            if path & (trait_::GENERATED | trait_::TEST) != 0 {
                continue;
            }
            let units = &file.record.units;
            let holder = |i: usize| file.record.text(units[i].holder);
            // The methods written one after the other in a class.
            let mut run: Vec<usize> = Vec::new();
            let (mut all, before) = (Vec::new(), classes.len());
            for (i, u) in units.iter().enumerate() {
                let Some(doc) = self.of[f][i].filter(|doc| !u.is(trait_::GENERATED | trait_::TEST) && !tested[*doc as usize]) else { continue };
                let rank = if u.is(trait_::TRIVIAL | trait_::ASSIGNS | trait_::TABLE) { Rank::Boilerplate } else { Rank::Code };
                if u.lines.1 - u.lines.0 + 1 >= LINES && u.statements >= STATEMENTS {
                    let member = Member { file: f as u32, unit: i as u32, lines: u.lines, steps: u.steps, copies: 1, alike: 1.0 };
                    functions.push(Item { member, name: file.record.text(u.name).to_owned(), docs: vec![doc], rank, statements: u.statements, whole: u.steps });
                }
                if u.parent != 0 {
                    continue;
                }
                all.push(i);
                if run.first().is_some_and(|first| holder(*first) != holder(i)) {
                    classes.extend(self.class(f, &std::mem::take(&mut run)));
                }
                if !holder(i).is_empty() {
                    run.push(i);
                }
            }
            classes.extend(self.class(f, &run));
            // A file that is one class is told as that class.
            let one = classes.len() == before + 1 && classes[before].docs.len() == all.len();
            if let Some(whole) = self.class(f, &all).filter(|_| !one && all.len() >= OPERATIONS) {
                let name = file.path.rsplit('/').next().unwrap_or("").to_owned();
                modules.push(Item { name, ..whole });
            }
        }
        let blocks = if parts { self.blocks(&functions) } else { Vec::new() };
        let mut out = Vec::new();
        for (level, mut items) in [(Level::Job, functions), (Level::Class, classes), (Level::Module, modules), (Level::Block, blocks)] {
            let lang = |i: &Item| self.functions.get(i.docs[0]).1.lang.family();
            items.sort_by_key(|i| (lang(i), i.member.file, i.member.lines, i.member.unit, i.member.steps));
            for group in items.chunk_by(|a, b| lang(a) == lang(b)) {
                let near = if level == Level::Block { self.read_parts(root, group) } else { self.read(group) };
                out.extend(self.families(level, group, &near, &mut held, closest));
            }
            if level == Level::Job {
                out.iter().filter(|j: &&Job| j.family.score >= PARTS).for_each(|j| held.add(&j.family.members));
            }
        }
        out
    }

    /// Functions and what each says, from the index.
    fn read(&self, items: &[Item]) -> Vec<(Words, Wide)> {
        crate::parallel(items, |i| (words(self.functions, &self.terms, &i.docs), meaning(self.functions, &i.docs)))
    }

    /// Whole functions, and parts of the long ones.
    fn blocks(&self, functions: &[Item]) -> Vec<Item> {
        let mut order: Vec<&Item> = functions.iter().collect();
        order.sort_by_key(|i| (std::cmp::Reverse(i.statements), i.member.file, i.member.unit));
        let mut out = Vec::new();
        for item in order {
            if out.len() >= PARTED {
                break;
            }
            let record = &self.index.files[item.member.file as usize].record;
            let whole = Item { member: item.member.clone(), name: String::new(), docs: item.docs.clone(), rank: item.rank, statements: item.statements, whole: item.whole };
            let unit = &record.units[item.member.unit as usize];
            for (from, to) in parts::of(record, unit) {
                let steps = &record.steps[from as usize..to as usize];
                let told = || steps.iter().filter(|s| s.tag.statement());
                let (first, last) = (told().map(|s| s.line).min(), told().map(|s| s.end_line).max());
                let Some(lines) = first.zip(last) else { continue };
                let member = Member { lines, steps: (from, to), ..item.member.clone() };
                out.push(Item { member, statements: told().count() as u32, name: String::new(), docs: item.docs.clone(), rank: item.rank, whole: item.whole });
            }
            out.push(whole);
        }
        out
    }

    /// The same for parts of functions, from the records and the text: the index knows whole ones.
    fn read_parts(&self, root: &Path, items: &[Item]) -> Vec<(Words, Wide)> {
        let files: Vec<&[Item]> = items.chunk_by(|a, b| a.member.file == b.member.file).collect();
        let bags: Vec<Vec<(parts::Bag, Meaning)>> = crate::parallel(&files, |items| {
            let file = &self.index.files[items[0].member.file as usize];
            let bytes = crate::files::read(&root.join(&file.path)).unwrap_or_default();
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<&str> = text.lines().collect();
            let said = parts::Said::new(&file.record);
            let one = |i: &Item| {
                let code = lines.get(i.member.lines.0 as usize - 1..(i.member.lines.1 as usize).min(lines.len())).unwrap_or(&[]).join("\n");
                (said.bag(&i.member), Meaning::of(&code))
            };
            items.iter().map(one).collect()
        });
        let mut known: HashMap<u32, u32> = HashMap::new();
        for (word, _) in bags.iter().flatten().flat_map(|(bag, _)| bag) {
            *known.entry(*word).or_default() += 1;
        }
        let all = items.len() as f32;
        let weigh = |(bag, meaning): &(parts::Bag, Meaning)| {
            let mut said: Words = bag.iter().map(|(w, n)| (*w, (n.min(3.0)).sqrt() * (1.0 + all / known[w] as f32).ln())).collect();
            unit(&mut said);
            (said, Wide::new(meaning.wide()))
        };
        bags.iter().flatten().map(weigh).collect()
    }

    fn class(&self, file: usize, methods: &[usize]) -> Option<Item> {
        let units = &self.index.files[file].record.units;
        let (first, last) = (&units[*methods.first()?], &units[*methods.last()?]);
        let statements = methods.iter().map(|m| units[*m].statements).sum();
        let member = Member { file: file as u32, unit: 0, lines: (first.lines.0, last.lines.1), steps: (first.steps.0, last.steps.1), copies: 1, alike: 1.0 };
        let docs: Vec<Doc> = methods.iter().filter_map(|m| self.of[file][*m]).collect();
        (methods.len() > 1 && statements >= 2 * STATEMENTS).then_some(Item { member, name: self.index.files[file].record.text(first.holder).to_owned(), docs, rank: Rank::Code, statements, whole: (0, 0) })
    }

    fn families(&self, level: Level, items: &[Item], near: &[(Words, Wide)], held: &mut Held, closest: &mut Closest) -> Vec<Job> {
        let kind = format!("{level:?} {:?}", self.functions.get(items[0].docs[0]).1.lang.family());
        let (mut list, best) = close(level, items, near, &self.index.files, kind, closest);
        list.sort_by(|a, b| b.score().total_cmp(&a.score()).then((a.a, a.b).cmp(&(b.a, b.b))));
        if level == Level::Block {
            // The next statements of the same two places say nothing new.
            list.retain(|k| {
                let pair = [items[k.a].member.clone(), items[k.b].member.clone()];
                let new = !held.has(&pair[0], &pair[1]);
                if new {
                    held.add(&pair);
                }
                new
            });
        }
        let of: HashMap<(usize, usize), &Kin> = list.iter().map(|k| ((k.a, k.b), k)).collect();
        let kin = |i: usize, j: usize| of.get(&(i.min(j), i.max(j))).copied();
        // The closest first; two groups are one when each is close to each.
        let order: Vec<&Kin> = list.iter().collect();
        let mut group: Vec<usize> = (0..items.len()).collect();
        let mut members: Vec<Vec<usize>> = group.iter().map(|i| vec![*i]).collect();
        let mut first: HashMap<usize, &Kin> = HashMap::new();
        let mut left = Vec::new();
        for k in order {
            let (i, j) = (group[k.a], group[k.b]);
            if i == j {
                continue;
            }
            // A family is no looser than the pair it started from, nor than what brings two together.
            let least = [i, j].iter().filter_map(|g| first.get(g)).fold(k.score() * EVEN, |least, k| least.max(k.score() * LOOSE));
            if k.score() >= least && members[i].iter().all(|x| members[j].iter().all(|y| kin(*x, *y).is_some_and(|k| k.score() >= least))) {
                let moved = std::mem::take(&mut members[j]);
                moved.iter().for_each(|m| group[*m] = i);
                members[i].extend(moved);
                let known = first.remove(&j);
                first.entry(i).or_insert(known.unwrap_or(k));
            } else if k.ranks.0.min(k.ranks.1) == 0 || k.score() < LEAST {
                // The closest of one of them, or its namesake, which has a family of its own already.
                left.push((vec![k.a, k.b], k));
            }
        }
        let groups = first.into_iter().map(|(i, k)| (std::mem::take(&mut members[i]), k));
        let mut groups: Vec<(Vec<usize>, &Kin)> = groups.chain(left).collect();
        groups.sort_by_key(|(_, k)| (k.a, k.b));
        groups.into_iter().map(|(members, k)| self.job(level, items, members, k, &best, &kin)).collect()
    }

    fn job<'k>(&self, level: Level, items: &[Item], mut members: Vec<usize>, k: &Kin, best: &[[f32; 2]], kin: &dyn Fn(usize, usize) -> Option<&'k Kin>) -> Job {
        // The two closest are compared; the others follow.
        members.sort_by_key(|m| (*m != k.a, *m != k.b, *m));
        let ahead = |i: usize| k.score() - if best[i][0] > k.score() { best[i][0] } else { best[i][1] };
        let docs: Vec<&[Doc]> = members.iter().map(|m| &items[*m].docs[..]).collect();
        let numbers = [
            k.words,
            k.meaning,
            k.ranks.0.min(k.ranks.1) as f32,
            k.ranks.0.max(k.ranks.1) as f32,
            ahead(k.a).max(ahead(k.b)),
            self.said(&docs),
        ];
        let place = |m: &usize| {
            let alike = if *m == k.a { 1.0 } else { kin(k.a, *m).map_or(0.0, |k| k.score() / (1.0 + MEANING)) };
            Member { alike, ..items[*m].member.clone() }
        };
        let mut ranks: Vec<Rank> = members.iter().map(|m| items[*m].rank).collect();
        ranks.sort_unstable();
        let count = members.len() as u64;
        let family = sci_dup::Family {
            level,
            rank: ranks[1],
            statements: members.iter().map(|m| items[*m].statements).min().unwrap_or(0),
            members: members.iter().map(place).collect(),
            pairs: count * (count - 1) / 2,
            score: k.score(),
        };
        Job { family, numbers }
    }

}

/// Pairs close to each other, and the two best scores of each place.
fn close(level: Level, items: &[Item], known: &[(Words, Wide)], paths: &[sci_dup::File], kind: String, closest: &mut Closest) -> (Vec<Kin>, Vec<[f32; 2]>) {
    let least = if level == Level::Block { PARTS } else { LEAST };
    let whole = |i: usize| level == Level::Block && items[i].member.steps == items[i].whole;
    let apart = |i: usize, j: usize| {
        let (x, y) = (&items[i].member, &items[j].member);
        // Two whole functions were compared before.
        x.file == y.file && x.lines.0 <= y.lines.1 && y.lines.0 <= x.lines.1 || whole(i) && whole(j)
    };
    let place = |(i, (_, wide)): (&Item, &(Words, Wide))| {
        let of = [i.member.unit, i.member.lines.0, i.member.lines.1, i.member.steps.0, i.member.steps.1, i.whole.0, i.whole.1];
        let mut h = blake3::Hasher::new();
        of.iter().for_each(|n| _ = h.update(&n.to_le_bytes()));
        h.update(paths[i.member.file as usize].path.as_bytes()).update(&wide.0.map(|x| x as u8));
        u64::from_le_bytes(h.finalize().as_bytes()[..8].try_into().expect("8 bytes"))
    };
    let list = List { places: items.iter().zip(known).map(place).collect(), wide: known.iter().map(|k| &k.1).collect(), apart: &apart };
    let near = closest.of(kind, &list);
    let numbers: Vec<usize> = (0..items.len()).collect();
    let near: Vec<Vec<(usize, f32, f32)>> = crate::parallel(&numbers, |i| {
        let own = &known[*i];
        let mut near: Vec<_> = near[*i].iter().map(|j| *j as usize).map(|j| (j, shared(&own.0, &known[j].0), own.1.alike(&known[j].1))).collect();
        near.sort_by(|a, b| score(b.1, b.2).total_cmp(&score(a.1, a.2)).then(a.0.cmp(&b.0)));
        near.truncate(KEPT);
        near.shrink_to_fit();
        near
    });
    let mut named: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, item) in items.iter().enumerate().filter(|(_, i)| i.name.len() > 2) {
        named.entry(&item.name).or_default().push(i);
    }
    let mut named: Vec<Vec<usize>> = named.into_values().filter(|g| (2..=RARE).contains(&g.len())).collect();
    named.sort_unstable();
    let best = near.iter().map(|n| [0, 1].map(|i| n.get(i).map_or(0.0, |n| score(n.1, n.2)))).collect();
    let rank = |i: usize, j: usize| near[i].iter().position(|n| n.0 == j).unwrap_or(KEPT) as u32;
    let mut out = Vec::new();
    let mut told = HashSet::new();
    for (i, list) in near.iter().enumerate() {
        for (j, words, meaning) in list {
            let (a, b) = (i.min(*j), i.max(*j));
            if score(*words, *meaning) >= least && told.insert((a, b)) {
                out.push(Kin { a, b, words: *words, meaning: *meaning, ranks: (rank(a, b), rank(b, a)) });
            }
        }
    }
    let twins = named.iter().flat_map(|g| g.iter().enumerate().flat_map(|(n, i)| g[n + 1..].iter().map(move |j| (*i, *j))));
    for (a, b) in twins.filter(|(a, b)| !apart(*a, *b) && !told.contains(&(*a, *b))) {
        let (words, meaning) = (shared(&known[a].0, &known[b].0), known[a].1.alike(&known[b].1));
        if score(words, meaning) >= NAMESAKES {
            out.push(Kin { a, b, words, meaning, ranks: (rank(a, b), rank(b, a)) });
        }
    }
    (out, best)
}
