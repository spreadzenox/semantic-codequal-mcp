//! A file that exists again cut in parts, or inside a larger one: a bundle put
//! together by hand, a module that was split and left behind. Function by
//! function it is a list of copies, some sure and most not; it is one fact.
use super::twins::{lines, telling, Twins, SHORT, TWIN};
use super::{built, Ground, Item, Kind, Place};
use sci_engine::twins::{named, Twin};
use std::collections::{HashMap, HashSet};

/// Families with places in more files are idioms, and say nothing of two of them.
const FILES: usize = 12;
/// Places that two files share in families of copies, to be laid side by side.
const PLACES: usize = 3;
/// Part of a file that must exist again. Files written after one model share six lines in ten.
const MOST: f32 = 0.75;
/// Part of the lines found once in both files that come in the same order.
const ORDER: f32 = 0.8;
/// Lines that a line found again may be away from one that is in order.
const NEAR: usize = 3;
/// How often it is worth one correction: once in six answers of two readers on three.
const CHANCE: f32 = 0.2;

struct Cut {
    whole: String,
    parts: Vec<String>,
    found: u32,
    all: u32,
}

/// The longest run of numbers that grow, one position for each.
fn growing(numbers: &[usize]) -> Vec<usize> {
    let (mut ends, mut before): (Vec<usize>, Vec<Option<usize>>) = (Vec::new(), Vec::new());
    for (i, n) in numbers.iter().enumerate() {
        let at = ends.partition_point(|e| numbers[*e] < *n);
        before.push(at.checked_sub(1).map(|b| ends[b]));
        if at == ends.len() { ends.push(i) } else { ends[at] = i }
    }
    let mut out: Vec<usize> = std::iter::successors(ends.last().copied(), |i| before[*i]).collect();
    out.reverse();
    out
}

/// The lines of a file that say something, and where each that stands once is.
struct Lines<'a>(Vec<&'a str>, HashMap<&'a str, Option<usize>>);

impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Self {
        let (all, mut at) = (telling(text), HashMap::new());
        for (i, line) in all.iter().enumerate() {
            at.entry(*line).and_modify(|n| *n = None).or_insert(Some(i));
        }
        Self(all, at)
    }
}

/// The lines of `a`, by their number among those that say something, that `b` has in the same order.
fn shared(a: &Lines, b: &Lines) -> Vec<usize> {
    let mut pairs: Vec<(usize, usize)> = a.1.iter().filter_map(|(l, i)| Some(((*i)?, (*b.1.get(l)?)?))).collect();
    pairs.sort_unstable();
    let order = growing(&pairs.iter().map(|p| p.1).collect::<Vec<_>>());
    if (order.len() as f32) < ORDER * pairs.len() as f32 {
        return Vec::new();
    }
    let near: HashSet<usize> = order.iter().flat_map(|n| pairs[*n].0.saturating_sub(NEAR)..=pairs[*n].0 + NEAR).collect();
    (0..a.0.len()).filter(|i| near.contains(i) && b.1.contains_key(a.0[*i])).collect()
}

/// `whole` laid beside the files that have copies in common with it.
fn cut(whole: &str, others: &[&str], texts: &HashMap<&str, Lines>) -> Option<Cut> {
    let own = &texts[whole];
    // Two files of one size are written after one model, or are twins: a part is
    // made of the whole, and what holds the whole is much larger.
    let part = |other: &str| {
        let (lines, all) = (&texts[other], own.0.len() as f32);
        let found = shared(own, lines);
        let lines = &lines.0;
        let holds = found.len() as f32 >= MOST * all && lines.len() as f32 >= 2.0 * all;
        (holds || found.len() as f32 >= MOST * lines.len() as f32 && lines.len() as f32 <= MOST * all).then_some(found)
    };
    let mut found: Vec<(&str, Vec<usize>)> = others.iter().filter_map(|o| Some((*o, part(o)?))).collect();
    found.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(b.0)));
    let (mut told, mut parts) = (HashSet::new(), Vec::new());
    for (other, lines) in found {
        let new: Vec<usize> = lines.into_iter().filter(|l| !told.contains(l)).collect();
        if new.len() >= SHORT as usize {
            parts.push((new[0], other.to_owned()));
            told.extend(new);
        }
    }
    parts.sort_unstable();
    let enough = told.len() >= 2 * SHORT as usize && told.len() as f32 >= MOST * own.0.len() as f32;
    enough.then(|| Cut { whole: whole.to_owned(), parts: parts.into_iter().map(|p| p.1).collect(), found: told.len() as u32, all: own.0.len() as u32 })
}

/// From the copies found, sure or not. What the parts repeat of the whole is
/// then said by this alone.
pub fn cuts(g: &Ground, items: &[Item], twins: &mut Twins) -> Vec<Item> {
    let root = g.app.engine().root();
    let mut shared: HashMap<(&str, &str), (usize, u32)> = HashMap::new();
    for item in items.iter().filter(|i| i.kind == Kind::Copy) {
        let files: HashSet<&str> = item.places.iter().map(|p| p.path.as_str()).collect();
        if files.len() > FILES {
            continue;
        }
        for p in &item.places {
            for other in files.iter().filter(|f| **f != p.path) {
                let of = shared.entry((&p.path, other)).or_default();
                *of = (of.0 + 1, of.1 + lines(p));
            }
        }
    }
    let apart = |a: &str, b: &str| twins.one(a) != twins.one(b) && !matches!(named(a, b), Some(Twin::System | Twin::Ending));
    let mut near: HashMap<&str, Vec<&str>> = HashMap::new();
    for ((a, b), (count, lines)) in shared {
        if (count >= PLACES || lines >= SHORT) && !sci_dup::is_test(a) && !sci_dup::is_test(b) && apart(a, b) {
            near.entry(a).or_default().push(b);
        }
    }
    let mut paths: Vec<&str> = near.iter().flat_map(|(a, b)| b.iter().chain([a])).copied().collect();
    paths.sort_unstable();
    paths.dedup();
    let read: Vec<Option<String>> = sci_engine::parallel(&paths, |p| (!built(root, p)).then(|| String::from_utf8_lossy(&std::fs::read(root.join(p)).unwrap_or_default()).into_owned()));
    let texts: HashMap<&str, Lines> = paths.iter().zip(&read).filter_map(|(p, text)| Some((*p, Lines::new(text.as_ref()?)))).collect();
    near.retain(|a, others| {
        others.retain(|o| texts.contains_key(o));
        texts.contains_key(a) && !others.is_empty()
    });
    let near: Vec<(&str, Vec<&str>)> = near.into_iter().collect();
    let mut found: Vec<Cut> = sci_engine::parallel(&near, |(a, others)| cut(a, others, &texts)).into_iter().flatten().collect();
    // A part exists again inside the whole: the whole says it.
    found.sort_by(|a, b| b.parts.len().cmp(&a.parts.len()).then(b.found.cmp(&a.found)).then_with(|| a.whole.cmp(&b.whole)));
    let mut kept: Vec<Cut> = Vec::new();
    for c in found {
        let holds = |k: &Cut, p: &String| k.whole == *p || k.parts.contains(p);
        if !kept.iter().any(|k| holds(k, &c.whole) && c.parts.iter().all(|p| holds(k, p))) {
            kept.push(c);
        }
    }
    kept.into_iter().filter(|c| c.parts.iter().chain([&c.whole]).any(|p| g.inside(p))).map(|c| {
        twins.join(&c.whole, &c.parts);
        let (whole, one) = (&c.whole, c.parts.len() == 1);
        let how = if one { "inside another file".to_owned() } else { format!("cut in {} files", c.parts.len()) };
        let most = if c.found as f32 >= 0.95 * c.all as f32 { "" } else { "most of " };
        let place = |path: &String| Place { path: path.clone(), lines: (0, 0), name: String::new() };
        Item {
            kind: Kind::Twin,
            places: [whole].into_iter().chain(&c.parts).map(place).collect(),
            chance: CHANCE,
            lines: c.found,
            why: format!("{most}`{whole}` exists again, {how}: {} of its {} lines that say something, in the same order", c.found, c.all),
            gain: None,
            next: if one { "keep one of the two, and use it from the other".into() } else { "have the whole made from its parts, or keep only one of the two".into() },
            also: Vec::new(),
            ids: Vec::new(),
            held: TWIN,
            unread: false,
        }
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(from: usize, to: usize) -> String {
        (from..to).map(|i| format!("function step{i}(rows) {{\n  const out = [];\n  out.push(rows[{i}] * {i});\n  return out;\n}}\n")).collect()
    }

    fn of(files: &[(&'static str, String)]) -> Option<(Vec<String>, u32)> {
        let texts: HashMap<&str, Lines> = files.iter().map(|(p, t)| (*p, Lines::new(t))).collect();
        let others: Vec<&str> = files[1..].iter().map(|f| f.0).collect();
        cut(files[0].0, &others, &texts).map(|c| (c.parts, c.found))
    }

    #[test]
    fn a_file_cut_in_parts_is_put_together_again() {
        let cut = of(&[("all.js", part(0, 40)), ("b.js", part(20, 40)), ("a.js", part(0, 20)), ("c.js", part(90, 99))]);
        assert_eq!(cut, Some((vec!["a.js".to_owned(), "b.js".to_owned()], 160)));
    }

    #[test]
    fn a_file_inside_a_larger_one_is_found_and_not_the_other_way() {
        assert!(of(&[("a.js", part(0, 20)), ("all.js", part(0, 90))]).is_some());
        assert!(of(&[("all.js", part(0, 90)), ("a.js", part(0, 20))]).is_none());
    }

    #[test]
    fn two_files_of_one_size_are_no_part_of_each_other() {
        assert!(of(&[("a.js", part(0, 40)), ("b.js", part(0, 38) + &part(90, 95))]).is_none());
    }

    #[test]
    fn the_same_lines_in_another_order_are_no_copy() {
        let mixed: String = (0..40).map(|i| part(i * 17 % 40, i * 17 % 40 + 1)).collect();
        assert!(of(&[("a.js", part(0, 40)), ("b.js", mixed)]).is_none());
    }

    #[test]
    fn numbers_that_grow() {
        assert_eq!(growing(&[3, 1, 2, 9, 4, 5]), [1, 2, 4, 5]);
        assert!(growing(&[]).is_empty());
    }
}
