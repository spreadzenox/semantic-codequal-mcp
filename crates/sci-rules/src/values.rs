//! Values written in several places without a name: three texts and numbers met
//! together. `constants` starts from the names; here nobody gave one.
use crate::{plain, Lines};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// Lines between the first and the last of values met together.
const NEAR: u32 = 6;
/// Of them, how many; and how many when none of the places is one line.
const TOGETHER: (usize, usize) = (3, 4);
/// Places of a value after which it is a word of the project.
const OFTEN: usize = 12;
/// Pairs of places looked at, and answers, after which a project has said enough.
const MOST: (usize, usize) = (4_000_000, 1_000);

/// A text or a number of a file, as it is written.
#[derive(Clone, Copy, Debug)]
pub struct Value {
    line: u32,
    number: u32,
}

/// The same values in several places, the number of a file and lines of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub places: Vec<(usize, Lines)>,
    /// What [`texts`] gives back.
    pub values: Vec<u32>,
}

/// Numbers that everybody writes.
const PLAIN: &[&str] = &["10", "100", "1000", "16", "32", "64", "255", "256", "1024", "60", "24", "200", "400", "404", "500", "0.5"];

/// Texts between quotes, and numbers, of a line.
fn of(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut chars = line.char_indices().peekable();
    let mut before = ' ';
    while let Some((at, c)) = chars.next() {
        if matches!(c, '"' | '\'' | '`') {
            let mut escaped = false;
            let end = line[at + 1..].char_indices().find(|(_, d)| {
                let end = *d == c && !escaped;
                escaped = *d == '\\' && !escaped;
                end
            });
            if let Some((end, _)) = end {
                out.push(&line[at + 1..at + 1 + end]);
                while chars.next_if(|(i, _)| *i <= at + 1 + end).is_some() {}
            }
        } else if c.is_ascii_digit() && !before.is_alphanumeric() && !matches!(before, '_' | '.') {
            let end = line[at..].find(|d: char| !d.is_ascii_digit() && d != '.').map_or(line.len(), |n| at + n);
            let number = line[at..end].trim_end_matches('.');
            if !line[end..].starts_with(|d: char| d.is_alphanumeric() || d == '_') && number.parse::<f64>().is_ok_and(|n| n >= 3.0 || n.fract() != 0.0) && !PLAIN.contains(&number) {
                out.push(number);
            }
            while chars.next_if(|(i, _)| *i < end).is_some() {}
        }
        before = c;
    }
    out.retain(|t| (2..=120).contains(&t.len()));
    out
}

/// The values of a file of code.
pub fn read(source: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for (n, line) in source.lines().enumerate().filter(|(_, l)| !crate::lines::told_anyway(l.trim())) {
        out.extend(of(line).into_iter().map(|t| Value { line: n as u32 + 1, number: plain::number_of(t) }));
    }
    out
}

/// What some values of these lines are.
pub fn texts(source: &str, (from, to): Lines, values: &[u32]) -> Vec<String> {
    let mut seen = HashSet::new();
    let lines = source.lines().take(to as usize).skip(from as usize - 1);
    lines.flat_map(of).filter(|t| values.contains(&plain::number_of(t)) && seen.insert(*t)).map(str::to_owned).collect()
}

/// What these files say several times, those with most values first.
pub fn find(files: &[Vec<Value>]) -> Vec<Group> {
    let mut held: Vec<(u32, u32, u32)> = files.iter().enumerate().flat_map(|(n, f)| f.iter().map(move |v| (v.number, n as u32, v.line))).collect();
    held.sort_unstable();
    held.dedup();
    let mut out = Vec::new();
    // Of two files, the lines where both have a value.
    let mut both: BTreeMap<(u32, u32), Vec<(u32, u32, u32)>> = BTreeMap::new();
    let mut pairs = 0;
    for at in held.chunk_by(|a, b| a.0 == b.0).filter(|at| at.len() > 1) {
        let apart = at.chunk_by(|a, b| a.1 == b.1).count();
        if apart > 1 && at.len() <= OFTEN && pairs < MOST.0 {
            pairs += at.len() * at.len() / 2;
            for (n, b) in at.iter().enumerate() {
                at[..n].iter().filter(|a| a.1 != b.1).for_each(|a| both.entry((a.1, b.1)).or_default().push((a.2, b.2, a.0)));
            }
        }
    }
    for ((a, b), mut met) in both {
        met.sort_unstable();
        let mut used = vec![false; met.len()];
        for i in 0..met.len() {
            if used[i] {
                continue;
            }
            let near = |m: &(u32, u32, u32)| m.0 <= met[i].0 + NEAR && m.1.abs_diff(met[i].1) <= NEAR;
            let group: Vec<usize> = (i..met.len()).take_while(|j| met[*j].0 <= met[i].0 + NEAR).filter(|j| !used[*j] && near(&met[*j])).collect();
            let values: BTreeSet<u32> = group.iter().map(|j| met[*j].2).collect();
            let span = |side: fn(&(u32, u32, u32)) -> u32| {
                let lines = || group.iter().map(|j| side(&met[*j]));
                (lines().min().unwrap_or(1), lines().max().unwrap_or(1))
            };
            let (x, y) = (span(|m| m.0), span(|m| m.1));
            let few = if x.0 == x.1 || y.0 == y.1 { TOGETHER.0 } else { TOGETHER.1 };
            if values.len() < few {
                continue;
            }
            group.iter().for_each(|j| used[*j] = true);
            out.push(Group { places: vec![(a as usize, x), (b as usize, y)], values: values.into_iter().collect() });
        }
    }
    out.sort_by_key(|g| std::cmp::Reverse(g.values.len()));
    out.truncate(MOST.1);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(files: &[&str]) -> Vec<(Vec<(usize, Lines)>, Vec<String>)> {
        let read: Vec<Vec<Value>> = files.iter().map(|f| read(f)).collect();
        find(&read).into_iter().map(|g| (g.places.clone(), texts(files[g.places[0].0], g.places[0].1, &g.values))).collect()
    }

    #[test]
    fn words_of_everybody_are_no_answer_alone() {
        let one = "let shown = format(day, \"MMM d, yyyy\");\n";
        assert!(found(&[one, "x()\ncard(format(due, 'MMM d, yyyy'))\n"]).is_empty());
    }

    #[test]
    fn a_box_typed_again_is_known_by_its_numbers() {
        let rule = "const BOUNDS = { minLat: 29, maxLat: 34, minLng: 34, maxLng: 36 };\n";
        let again = "function inside(l) {\n  return l.lat >= 29 && l.lat <= 34 && l.lng >= 34 && l.lng <= 36;\n}\n";
        assert_eq!(found(&[rule, again]), [(vec![(0, (1, 1)), (1, (2, 2))], vec!["29".to_owned(), "34".to_owned(), "36".to_owned()])]);
        assert!(found(&[rule, "a(29, 34)\n"]).is_empty());
    }

    #[test]
    fn texts_on_lines_of_their_own_must_be_more() {
        let kinds = "if (a) return 'fuel';\nif (b) return 'shop';\nif (c) return 'city';\nreturn 'none';\n";
        assert_eq!(found(&[kinds, "const KINDS = ['fuel', 'city', 'shop'];\n"]).len(), 1);
        let names = "fuel('fuel')\nshop('shop')\ncity('city')\n";
        assert!(found(&[kinds, names]).is_empty());
    }
}
