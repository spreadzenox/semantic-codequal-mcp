//! Code the project already holds several times.
use crate::block;
use crate::pair::{self, Text};
use crate::reuse::{COPIED, SMALL, WHOLE};
use crate::store::Part;
use crate::words;
use crate::{Engine, Functions, State};
use sci_dup::worth::{Worth, FEATURES};
use sci_dup::{diff, Index, Level, Options, Rank};
use sci_run::{Budget, Verdict};
use sci_uast::NodeId;
use std::collections::HashMap;

pub struct Place {
    pub path: String,
    pub name: String,
    pub lines: (u32, u32),
    /// Its function in the [`sci_dup::Record`] of the file, and its steps.
    pub unit: u32,
    pub steps: (u32, u32),
}

/// Chance from which a family is told without being asked for: more likely worth
/// merging than not. On repositories nobody had looked at, 59 % of these were;
/// between 0.25 and here, 18 %.
pub const LEAST: f32 = 0.5;

/// Parameters of the shared function that may say which statements are done.
pub const OPTIONS: usize = 2;

/// The same code in several places.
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
    /// The family before this one in the list that has all its places: it says
    /// nothing new, but may be easier to correct.
    pub within: Option<usize>,
    pub verdict: Option<Verdict>,
    pub why: Option<sci_dup::Diff>,
}

impl Family {
    /// Whether it is told without being asked for.
    pub fn likely(&self) -> bool {
        self.rank != Rank::Foreign && self.chance >= LEAST
    }
}

/// What may be a family, before anyone says what it is worth.
pub struct Candidate {
    pub family: sci_dup::Family,
    pub features: [f32; FEATURES],
}

/// Every candidate, and the index its places are numbers of.
pub struct Candidates {
    pub index: Index,
    pub list: Vec<Candidate>,
}

impl Candidates {
    fn places(&self, f: &sci_dup::Family) -> Vec<Place> {
        let place = |m: &sci_dup::Member| Place {
            path: self.index.files[m.file as usize].path.clone(),
            name: self.index.name(m).to_owned(),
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

impl Engine {
    pub fn candidates(&self, state: &State, functions: &Functions) -> Candidates {
        let mut index = Index::default();
        for (file, bytes) in state.files.iter().zip(self.load::<Vec<u8>>(&state.files, Part::Copies)) {
            if let Some(record) = bytes.and_then(|b| sci_dup::Record::decode(&b)) {
                index.push(&file.path, record);
            }
        }
        let outlines = functions.files.iter();
        let langs: HashMap<&str, sci_uast::Lang> = outlines.map(|(path, o)| (path.as_str(), o.lang.family())).collect();
        let langs: Vec<_> = index.files.iter().map(|f| langs.get(f.path.as_str())).collect();
        let mut families = Vec::new();
        for f in index.families(&Options::default()).families {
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
        let worth = Worth::new(&index);
        let features = crate::parallel(&families, |f| worth.measure(f.level, &f.members));
        let list = families.into_iter().zip(features).map(|(family, features)| Candidate { family, features }).collect();
        Candidates { index, list }
    }

    /// Every family of copies, the most code to remove first, without its
    /// evidence: see [`Engine::prove`].
    pub fn copies(&self, state: &State, functions: &Functions) -> Vec<Family> {
        let candidates = self.candidates(state, functions);
        let saved = |f: &sci_dup::Family| f.statements * (f.members.len() as u32 - 1);
        let mut order: Vec<(f32, &sci_dup::Family)> =
            candidates.list.iter().map(|c| (crate::model::WORTH.chance(&c.features), &c.family)).collect();
        order.sort_by(|a, b| (saved(b.1) as f32 * b.0).total_cmp(&(saved(a.1) as f32 * a.0)));
        let waits = |m: &sci_dup::Member| candidates.index.files[m.file as usize].record.units[m.unit as usize].is(sci_dup::record::trait_::ASYNC);
        let apart = |f: &sci_dup::Family| matches!(&f.members[..], [a, b] if waits(a) != waits(b));
        let mut told = Told::default();
        let tell = |(n, (chance, f)): (usize, (f32, &sci_dup::Family))| {
            let places = candidates.places(f);
            // As for one function compared with another: see `COPIED`.
            let whole = matches!(f.level, Level::Exact | Level::Renamed) && f.rank == Rank::Code && places.iter().all(|p| p.lines.1 - p.lines.0 + 1 >= WHOLE);
            let chance = if whole && functions.docs.len() < SMALL { chance.max(COPIED.1) } else { chance };
            let inverse = f.level != Level::Region && matches!(&places[..], [a, b] if sci_find::way::inverse(&a.name, &b.name));
            let chance = if inverse || apart(f) { chance * INVERSE } else { chance };
            Family {
                level: f.level,
                rank: f.rank,
                saved: saved(f),
                within: told.by(n, &places),
                places,
                statements: f.statements,
                chance,
                verdict: None,
                why: None,
            }
        };
        order.into_iter().enumerate().map(tell).collect()
    }

    /// Say what the first two places of each family do not share, and execute
    /// them side by side. It costs more than finding them all: for the
    /// families that are shown or corrected.
    pub fn prove(&self, families: &mut [Family]) {
        let mut paths: Vec<&str> = families.iter().flat_map(|f| &f.places[..2]).map(|p| p.path.as_str()).collect();
        paths.sort_unstable();
        paths.dedup();
        let texts = crate::parallel(&paths, |path| Text::open(self.root(), path));
        let texts: HashMap<&str, Option<Text>> = paths.iter().copied().zip(texts).collect();
        let proofs = crate::parallel(families, |f| {
            let sides = [&f.places[0], &f.places[1]].map(|p| {
                let text = texts[p.path.as_str()].as_ref()?;
                Some((text, p))
            });
            let [Some(a), Some(b)] = sides else { return (None, None) };
            evidence(f.level, a, b)
        });
        for (f, (why, verdict)) in families.iter_mut().zip(proofs) {
            (f.why, f.verdict) = (why, verdict);
        }
    }
}

/// One place, unless the file changed since it was read.
fn side<'a>(level: Level, (text, p): (&'a Text, &Place)) -> Option<diff::Side<'a>> {
    let known = (p.unit as usize) < text.record.units.len() && p.steps.1 as usize <= text.record.steps.len();
    known.then(|| diff::Side::new(&text.record, p.unit, (level == Level::Region).then_some(p.steps)))
}

/// The function a place is. One that ends before the lines do, such as the
/// first of two given to a call, says nothing of the rest.
fn whole((text, p): (&Text, &Place)) -> Option<NodeId> {
    let last = text.bytes((p.lines.1, p.lines.1))?.0;
    text.at_line(p.lines.0).filter(|f| text.tree.node(*f).end as usize > last)
}

/// What two places do not share, and whether they do the same.
fn evidence(level: Level, a: (&Text, &Place), b: (&Text, &Place)) -> (Option<sci_dup::Diff>, Option<Verdict>) {
    let (Some(x), Some(y)) = (side(level, a), side(level, b)) else { return (None, None) };
    let says = || match level {
        Level::Region => words::Stretch::lines(a.0, a.1.lines).zip(words::Stretch::lines(b.0, b.1.lines)).is_some_and(|(x, y)| words::same(&x, &y)),
        _ => a.0.at_line(a.1.lines.0).zip(b.0.at_line(b.1.lines.0)).is_some_and(|(m, n)| words::same(&words::Stretch::function(a.0, m), &words::Stretch::function(b.0, n))),
    };
    let why = pair::told(diff::diff(&x, &y), says);
    let budget = Budget { options: OPTIONS, values: true, ..Budget::default() };
    let verdict = match level {
        Level::File => None,
        Level::Region => pair::pages((a.0, a.1.lines), (b.0, b.1.lines))
            .or_else(|| {
            let [x, y] = block::both(a, b)?;
            Some(pair::written(sci_run::compare((&x.0, x.1), (&y.0, y.1), &budget), says))
        }),
        _ => match (whole(a), whole(b)) {
            (Some(m), Some(n)) => Some(pair::execute(&a.0.side(m), &b.0.side(n), &budget)),
            _ => None,
        },
    };
    (Some(why), verdict)
}

/// Places of the families already told, by file, and the number of each.
#[derive(Default)]
struct Told(HashMap<String, Vec<((u32, u32), usize)>>);

impl Told {
    /// A family told before that has every one of these places, half of its
    /// lines at least, in places of its own. Remembers them, as those of the
    /// `n`th family, if there is none.
    fn by(&mut self, n: usize, places: &[Place]) -> Option<usize> {
        let holds = |of: (u32, u32), p: (u32, u32)| 2 * (of.1.min(p.1) + 1).saturating_sub(of.0.max(p.0)) > p.1 - p.0;
        let near = |p: &Place| {
            let list = self.0.get(&p.path).into_iter().flatten();
            list.filter(|(of, _)| holds(*of, p.lines)).map(|(of, f)| (*f, (p.path.clone(), *of))).collect::<Vec<_>>()
        };
        let each: Vec<Vec<_>> = places.iter().map(near).collect();
        let by = each[0].iter().find(|(f, first)| {
            each.iter().all(|e| e.iter().any(|(g, _)| g == f))
                // Two places inside one: it repeats itself.
                && each[1..].iter().flatten().any(|(g, other)| g == f && other != first)
        });
        let by = by.map(|(f, _)| *f);
        if by.is_none() {
            for p in places {
                self.0.entry(p.path.clone()).or_default().push((p.lines, n));
            }
        }
        by
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proof(source: &str, lines: [(u32, u32); 2]) -> Option<Verdict> {
        let text = Text::read("a.js", source.into()).expect("javascript");
        let place = |lines: (u32, u32)| Place { path: "a.js".into(), name: String::new(), lines, unit: text.record.units.iter().position(|u| u.lines.0 == lines.0).expect("a unit") as u32, steps: (0, 0) };
        let [a, b] = lines.map(place);
        evidence(Level::Gapped, (&text, &a), (&text, &b)).1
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
