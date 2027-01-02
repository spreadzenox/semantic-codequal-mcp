//! One duplicate for one piece of code.
use crate::copies::{Family, Place};
use sci_dup::{Level, Rank};
use std::collections::{BTreeMap, BTreeSet, HashMap};

fn shared(a: &Place, b: &Place) -> u32 {
    if a.path != b.path {
        return 0;
    }
    (a.lines.1.min(b.lines.1) + 1).saturating_sub(a.lines.0.max(b.lines.0))
}

fn lines(p: &Place) -> u32 {
    p.lines.1 - p.lines.0 + 1
}

/// Half of `p` at least is in `of`.
fn holds(of: &Place, p: &Place) -> bool {
    2 * shared(of, p) > lines(p)
}

/// The same lines, but for a few at the ends.
fn one(a: &Place, b: &Place) -> bool {
    5 * shared(a, b) >= 3 * lines(a).max(lines(b))
}

/// Files, classes and functions of the same job are alike as a whole: a piece
/// of code found elsewhere is not one more of them.
fn code(level: Level) -> bool {
    !matches!(level, Level::File | Level::Class | Level::Module | Level::Job)
}

/// Whether two places of `f` would be known by a small part of them only.
fn hides(by: &Family, f: &Family) -> bool {
    let told = |p: &Place| by.places.iter().chain(&by.also).filter(|q| shared(q, p) > 0).fold(None, |known, q| Some(known == Some(true) || holds(q, p)));
    f.places.iter().filter(|p| told(p) == Some(false)).count() > 1
}

/// Whether what `f` tells is for the most part told by `by`.
fn covers(by: &Family, f: &Family) -> bool {
    if hides(by, f) {
        return false;
    }
    let at: Vec<Vec<usize>> = f.places.iter().map(|p| (0..by.places.len()).filter(|i| holds(&by.places[*i], p)).collect()).collect();
    let held = at.iter().filter(|a| !a.is_empty()).count();
    let apart = held < 2 || at.iter().flatten().any(|i| at.iter().any(|a| !a.is_empty() && !a.contains(i)));
    // Several places inside one: that one repeats itself, which is another story.
    if !apart {
        return false;
    }
    if f.places.iter().any(|p| by.places.iter().any(|q| one(p, q))) {
        return true;
    }
    // Two files or classes do not say which of their functions are copies.
    if matches!(by.level, Level::Class | Level::Module) {
        return false;
    }
    if !(code(by.level) && code(f.level)) {
        return held == f.places.len();
    }
    2 * held >= f.places.len() && held > 0
}

/// `into` also tells what `f` did.
fn join(into: &mut Family, f: Family) {
    let alike = 2 * f.statements >= into.statements;
    for p in f.places.into_iter().chain(f.also) {
        if into.places.iter().chain(&into.also).any(|q| shared(q, &p) > 0) {
            continue;
        }
        // A place that repeats a part of it saves that part.
        into.saved += f.statements.min(into.statements);
        if alike {
            // Not all are identical if one is not.
            if (Level::Exact..=Level::Shape).contains(&into.level) {
                into.level = into.level.max(f.level.min(Level::Gapped));
            }
            into.places.push(p)
        } else {
            into.also.push(p)
        }
    }
}

/// So many families of the same files are said by the files.
const MANY: usize = 3;

/// Files or classes of which three families or more make the most are told
/// themselves, and not each of these: one move corrects them all. The chance is
/// then the mean of theirs.
pub fn pairs(mut families: Vec<Family>) -> Vec<Family> {
    let mut held: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (n, f) in families.iter().enumerate().filter(|(_, f)| f.told && f.likely()) {
        if let Some(by) = f.within.filter(|by| matches!(families[*by].level, Level::File | Level::Class | Level::Module) && families[*by].places.len() == f.places.len()) {
            held.entry(by).or_default().push(n);
        }
    }
    for (by, list) in held.into_iter().filter(|(_, l)| l.len() >= MANY) {
        let whole = &families[by].places[0];
        let mut inside: Vec<(u32, u32)> = list.iter().flat_map(|n| &families[*n].places).filter(|p| holds(whole, p)).map(|p| p.lines).collect();
        inside.sort_unstable();
        let (mut said, mut end) = (0, 0);
        for (a, b) in inside {
            said += (b + 1).saturating_sub(a.max(end + 1));
            end = end.max(b);
        }
        if 2 * said >= lines(whole) {
            let mean = list.iter().map(|n| families[*n].chance).sum::<f32>() / list.len() as f32;
            list.iter().for_each(|n| families[*n].told = false);
            families[by].told = true;
            families[by].chance = families[by].chance.max(mean);
        }
    }
    families
}

/// The files and first lines of a family, in order: what two families of the
/// same places share, though one ends further down.
fn starts(f: &Family) -> Vec<(String, u32)> {
    let mut starts: Vec<_> = f.places.iter().map(|p| (p.path.clone(), p.lines.0)).collect();
    starts.sort_unstable();
    starts
}

fn in_order(f: &Family) -> Vec<&Place> {
    let mut places: Vec<&Place> = f.places.iter().collect();
    places.sort_by(|a, b| (&a.path, a.lines).cmp(&(&b.path, b.lines)));
    places
}

/// Whether every place of `f` lies inside the corresponding place of `of`, one for one.
fn inside(of: &[&Place], f: &[&Place]) -> bool {
    !of.is_empty()
        && of.len() == f.len()
        && of.iter().zip(f).all(|(o, p)| o.path == p.path && o.lines.0 <= p.lines.0 && p.lines.1 <= o.lines.1)
}

/// `duplicates --all`: everything stays shown, but the same places once, at
/// the longer of the families that have them, and a family whose places
/// all lie inside another shown family's marked as a part of it, so what
/// either saves is counted once.
pub fn all(families: Vec<Family>) -> Vec<Family> {
    let mut kept: Vec<Family> = Vec::new();
    let mut known: HashMap<Vec<(String, u32)>, Vec<usize>> = HashMap::new();
    for mut f in families {
        f.part = false;
        let key = starts(&f);
        // Much the same lines: a file is not the function that opens it.
        let same = |i: &usize| {
            let (a, b) = (in_order(&kept[*i]), in_order(&f));
            a.iter().zip(&b).all(|(x, y)| one(x, y))
        };
        match known.get(&key).filter(|_| !key.is_empty()).and_then(|k| k.iter().copied().find(same)) {
            Some(i) => {
                let k = &mut kept[i];
                // The longer one, when one ends further down; the surer of the same lines.
                let ends = |f: &Family| f.places.iter().map(|p| u64::from(p.lines.1)).sum::<u64>();
                let longer = if ends(&f) == ends(k) { std::cmp::Ordering::Equal } else { f.statements.cmp(&k.statements) };
                let order = longer.then_with(|| f.chance.total_cmp(&k.chance));
                let stronger = order == std::cmp::Ordering::Greater
                    || order == std::cmp::Ordering::Equal && (f.level < k.level || f.level == k.level && f.saved > k.saved);
                if stronger {
                    *k = f;
                }
            }
            None => {
                known.entry(key).or_default().push(kept.len());
                kept.push(f);
            }
        }
    }
    let parts: Vec<bool> = {
        let sorted: Vec<Vec<&Place>> = kept
            .iter()
            .map(|f| {
                let mut places: Vec<_> = f.places.iter().collect();
                places.sort_by(|a, b| a.path.cmp(&b.path).then(a.lines.cmp(&b.lines)));
                places
            })
            .collect();
        (0..kept.len()).map(|i| (0..kept.len()).any(|j| j != i && inside(&sorted[j], &sorted[i]))).collect()
    };
    for (f, part) in kept.iter_mut().zip(parts) {
        f.part = part;
    }
    kept
}

/// The same families, those that overlap told as one. The first of the list
/// are kept, unless a later one holds them. What a family says of its chance
/// was learnt on families of its size: it stays that of the one that leads.
pub fn once(families: Vec<Family>) -> Vec<Family> {
    let mut kept: Vec<Option<Family>> = Vec::new();
    // Those that have a place in a file: the others share nothing with it.
    let mut there: HashMap<String, BTreeSet<usize>> = HashMap::new();
    // Versions that a build chooses from do not hide what is copied from them elsewhere.
    let one = |a: &Family, b: &Family| (a.rank == Rank::Either) == (b.rank == Rank::Either);
    for mut f in families {
        let mut at = None;
        loop {
            let near: BTreeSet<usize> = f.places.iter().filter_map(|p| there.get(&p.path)).flatten().copied().collect();
            let Some(i) = near.into_iter().find(|i| kept[*i].as_ref().is_some_and(|k| one(k, &f) && (covers(k, &f) || covers(&f, k)))) else { break };
            let mut k = kept[i].take().expect("just seen");
            if covers(&k, &f) {
                join(&mut k, f);
                f = k;
            } else {
                join(&mut f, k);
            }
            at = Some(at.map_or(i, |a: usize| a.min(i)));
        }
        let i = at.unwrap_or(kept.len());
        for p in &f.places {
            there.entry(p.path.clone()).or_default().insert(i);
        }
        match at {
            Some(_) => kept[i] = Some(f),
            None => kept.push(Some(f)),
        }
    }
    kept.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn family(level: Level, statements: u32, chance: f32, places: &[(&str, u32, u32)]) -> Family {
        let place = |(path, a, b): &(&str, u32, u32)| Place { path: (*path).into(), name: String::new(), lines: (*a, *b), unit: 0, steps: (0, 0) };
        Family { level, rank: Rank::Code, places: places.iter().map(place).collect(), statements, saved: statements * (places.len() as u32 - 1), chance, within: None, told: true, also: vec![], part: false, verdict: None, why: None, others: vec![], differ: None }
    }

    fn at(places: &[Place]) -> Vec<(&str, u32)> {
        places.iter().map(|p| (p.path.as_str(), p.lines.0)).collect()
    }

    #[test]
    fn two_families_with_one_place_in_common_are_one() {
        let out = once(vec![
            family(Level::Region, 10, 0.6, &[("a", 1, 12), ("a", 31, 42), ("a", 61, 72)]),
            family(Level::Region, 10, 0.57, &[("a", 91, 102), ("a", 31, 42), ("a", 121, 132)]),
        ]);
        assert_eq!(out.len(), 1);
        assert_eq!(at(&out[0].places), [("a", 1), ("a", 31), ("a", 61), ("a", 91), ("a", 121)]);
        assert_eq!((out[0].saved, out[0].chance), (40, 0.6));
    }

    #[test]
    fn a_part_found_elsewhere_too_goes_with_the_whole() {
        let out = once(vec![
            family(Level::Region, 16, 0.78, &[("a", 1, 29), ("a", 41, 69)]),
            family(Level::Region, 4, 0.88, &[("a", 8, 19), ("a", 48, 59), ("b", 1, 12)]),
        ]);
        assert_eq!((out.len(), at(&out[0].places), at(&out[0].also)), (1, vec![("a", 1), ("a", 41)], vec![("b", 1)]));
        assert_eq!((out[0].saved, out[0].chance), (20, 0.78));
    }

    #[test]
    fn versions_of_one_function_do_not_hide_a_copy_elsewhere() {
        let versions = Family { rank: Rank::Either, ..family(Level::Exact, 16, 0.9, &[("a", 1, 29), ("a", 41, 69)]) };
        let out = once(vec![versions, family(Level::Region, 4, 0.6, &[("a", 8, 19), ("a", 48, 59), ("b", 1, 12)])]);
        assert_eq!(out.iter().map(|f| (f.rank, f.places.len())).collect::<Vec<_>>(), [(Rank::Either, 2), (Rank::Code, 3)]);
    }

    #[test]
    fn a_whole_told_after_its_part_takes_its_place() {
        let out = once(vec![
            family(Level::Region, 5, 0.9, &[("a", 8, 19), ("a", 48, 59), ("b", 1, 12)]),
            family(Level::Gapped, 8, 0.5, &[("a", 1, 29), ("a", 41, 69)]),
        ]);
        assert_eq!((out.len(), out[0].level, at(&out[0].places)), (1, Level::Gapped, vec![("a", 1), ("a", 41), ("b", 1)]));
    }

    #[test]
    fn two_files_alike_are_told_and_not_each_of_their_functions() {
        let functions = |n: u32, long: u32| {
            let one = (0..n).map(|i| Family { within: Some(0), ..family(Level::Renamed, 2, 0.6, &[("a", 10 * i + 1, 10 * i + long), ("b", 10 * i + 1, 10 * i + long)]) });
            let files = Family { told: false, ..family(Level::Module, 30, 0.2, &[("a", 1, 100), ("b", 1, 100)]) };
            let out = pairs([files].into_iter().chain(one).collect());
            out.into_iter().filter(|f| f.told).map(|f| (f.level, (100.0 * f.chance).round())).collect::<Vec<_>>()
        };
        assert_eq!(functions(2, 8).len(), 2);
        assert_eq!(functions(9, 8), [(Level::Module, 60.0)]);
        // They are a small part of the files.
        assert_eq!(functions(9, 3).len(), 9);
    }

    #[test]
    fn a_copy_that_is_not_identical_is_not_told_so() {
        let out = once(vec![family(Level::Exact, 10, 0.8, &[("a", 1, 12), ("b", 1, 12)]), family(Level::Region, 9, 0.6, &[("b", 2, 12), ("c", 1, 11)])]);
        assert_eq!((out.len(), out[0].level, out[0].places.len()), (1, Level::Gapped, 3));
    }

    #[test]
    fn a_small_piece_does_not_hide_a_longer_one() {
        // The opening of four functions, two of which are alike to the end.
        let out = once(vec![
            family(Level::Gapped, 9, 0.7, &[("a", 1, 40), ("b", 1, 40)]),
            family(Level::Region, 3, 0.8, &[("a", 5, 10), ("c", 2, 7)]),
            family(Level::Region, 3, 0.8, &[("b", 5, 10), ("d", 2, 7)]),
            family(Level::Gapped, 7, 0.6, &[("c", 1, 23), ("d", 1, 23)]),
        ]);
        assert_eq!(out.iter().map(|f| at(&f.places)).collect::<Vec<_>>(), [[("a", 1), ("b", 1)], [("c", 1), ("d", 1)]]);
    }

    #[test]
    fn all_shows_a_part_once_and_marks_it() {
        // The same pair at two strengths, the classes around them, and a copy elsewhere.
        let weak = family(Level::Gapped, 3, 0.32, &[("a", 13, 35), ("b", 14, 36)]);
        let strong = family(Level::Job, 3, 0.49, &[("a", 13, 35), ("b", 14, 36)]);
        let classes = family(Level::Class, 6, 0.49, &[("a", 5, 45), ("b", 5, 45)]);
        let inside = family(Level::Exact, 2, 0.32, &[("a", 36, 41), ("b", 37, 42)]);
        let elsewhere = family(Level::Exact, 2, 0.6, &[("c", 1, 12), ("d", 1, 12)]);
        let out = all(vec![weak, classes, strong, inside, elsewhere]);
        // The weaker telling of the same places is gone; the parts stay, marked.
        assert_eq!(
            out.iter().map(|f| (f.level, f.part)).collect::<Vec<_>>(),
            [(Level::Job, true), (Level::Class, false), (Level::Exact, true), (Level::Exact, false)]
        );
        // What is saved counts the class and the copy elsewhere, each once.
        assert_eq!(out.iter().filter(|f| !f.part).map(|f| f.saved).sum::<u32>(), 8);
        // Not inside anything shown: told as itself, as much as before.
        let alone = all(vec![family(Level::Exact, 2, 0.6, &[("c", 1, 12), ("d", 1, 12)]), family(Level::Exact, 2, 0.6, &[("e", 1, 12), ("f", 1, 12)])]);
        assert_eq!(alone.iter().map(|f| f.part).collect::<Vec<_>>(), [false, false]);
        assert_eq!(alone.iter().map(|f| f.saved).sum::<u32>(), 4);
    }

    #[test]
    fn the_same_places_at_two_sizes_are_told_once_the_longer() {
        let short = family(Level::Gapped, 12, 0.8, &[("v.hpp", 1402, 1480), ("v.hpp", 2920, 2998)]);
        let long = family(Level::Gapped, 20, 0.6, &[("v.hpp", 1402, 1505), ("v.hpp", 2920, 3023)]);
        let out = all(vec![short, long]);
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].statements, out[0].places[0].lines, out[0].part), (20, (1402, 1505), false));
        // A part inside a longer one that starts elsewhere stays, marked.
        let helper = family(Level::Exact, 5, 0.9, &[("s.py", 2, 6), ("s.py", 12, 16)]);
        let whole = family(Level::Class, 9, 0.7, &[("s.py", 2, 10), ("s.py", 12, 20)]);
        let out = all(vec![helper, whole]);
        assert_eq!(out.iter().map(|f| f.part).collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn other_pieces_stay_apart() {
        // A long function that repeats itself, and has a copy.
        let itself = vec![family(Level::Gapped, 30, 0.6, &[("a", 1, 60), ("b", 1, 60)]), family(Level::Region, 5, 0.6, &[("a", 3, 12), ("a", 23, 32)])];
        assert_eq!(once(itself).len(), 2);
        // One of five places is in a longer duplicate.
        let common = vec![
            family(Level::Gapped, 30, 0.6, &[("a", 1, 60), ("b", 1, 60)]),
            family(Level::Region, 5, 0.6, &[("a", 3, 12), ("c", 1, 10), ("d", 1, 10), ("e", 1, 10), ("f", 1, 10)]),
        ];
        assert_eq!(once(common).len(), 2);
        // Two files, and a function of one of them found in a third.
        let files = vec![family(Level::File, 90, 0.6, &[("a", 1, 200), ("b", 1, 200)]), family(Level::Exact, 9, 0.6, &[("a", 5, 20), ("c", 5, 20)])];
        assert_eq!(once(files).len(), 2);
    }
}
