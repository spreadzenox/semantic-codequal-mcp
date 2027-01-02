//! The parts of a long function that could be functions of their own.
use sci_dup::record::{Step, Tag, What};
use sci_dup::{Member, Record, Unit};
use sci_find::terms;
use std::collections::HashMap;

/// Statements of a part, at least, and those from which it is cut in turn.
const LEAST: u32 = 5;
const LONG: u32 = 12;

/// Steps `(from, to)` of each part: a loop or a branch with all it holds, and runs of statements side
/// by side, each starting in the middle of the one before.
pub fn of(record: &Record, unit: &Unit) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    if unit.statements >= LEAST + 2 {
        cut(&record.steps, unit.steps, &mut out);
    }
    out.sort_unstable();
    out.dedup();
    let count = |(from, to): (u32, u32)| statements(&record.steps[from as usize..to as usize]);
    // Nearly all of the function: that is the function.
    out.retain(|p| 5 * count(*p) <= 4 * unit.statements);
    out
}

fn statements(steps: &[Step]) -> u32 {
    steps.iter().filter(|s| s.tag.statement()).count() as u32
}

fn cut(steps: &[Step], (from, to): (u32, u32), out: &mut Vec<(u32, u32)>) {
    // Each statement of this block with what it holds.
    let mut list: Vec<(u32, u32, u32)> = Vec::new();
    let mut depth = 0;
    for i in from..to {
        let step = &steps[i as usize];
        if step.tag.statement() && depth == 0 {
            list.push((i, i + 1, 0));
        }
        match step.tag {
            Tag::Open => depth += 1,
            Tag::Close => depth -= 1,
            // A function or a class inside: no part goes over it.
            Tag::Break if depth == 0 => list.push((i, i, 0)),
            _ => {}
        }
        if let Some(last) = list.last_mut().filter(|_| step.tag != Tag::Break) {
            (last.1, last.2) = (if last.0 == last.1 { last.1 } else { i + 1 }, last.2 + u32::from(step.tag.statement()));
        }
    }
    let mut at = 0;
    while at < list.len() {
        let (mut end, mut size) = (at, 0);
        while end < list.len() && size < LEAST && list[end].0 < list[end].1 {
            size += list[end].2;
            end += 1;
        }
        if size >= LEAST {
            out.push((list[at].0, list[end - 1].1));
        }
        at += ((end - at) / 2).max(1);
    }
    for (first, last, size) in list {
        if size >= LONG {
            // What is inside, without its head.
            if let Some(open) = (first..last).find(|i| steps[*i as usize].tag == Tag::Open) {
                cut(steps, (open + 1, last), out);
            }
        }
    }
}

/// Words, with how often each is said, in the order of their numbers.
pub type Bag = Vec<(u32, f32)>;

/// The words of each text of a file.
pub struct Said<'a> {
    record: &'a Record,
    words: Vec<Vec<u32>>,
}

impl<'a> Said<'a> {
    pub fn new(record: &'a Record) -> Self {
        let number = |word: &str| word.bytes().fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
        let words = record.strings.iter().map(|text| {
            let mut out = Vec::new();
            terms::words(text, |w| {
                if w.len() > 1 {
                    out.push(number(terms::stem(w)));
                }
            });
            out.truncate(40);
            out
        });
        Self { record, words: words.collect() }
    }

    pub fn bag(&self, m: &Member) -> Bag {
        let record = self.record;
        let unit = &record.units[m.unit as usize];
        let Some(first) = record.steps.get(m.steps.0 as usize) else { return Vec::new() };
        let (whole, end) = (m.steps == unit.steps, record.steps.get(m.steps.1 as usize).map_or(unit.tokens.1, |s| s.token.min(unit.tokens.1)));
        let (tokens, atom) = if whole { (unit.tokens, unit.atom) } else { ((first.token, end.max(first.token)), first.atom) };
        let mut out: HashMap<u32, f32> = HashMap::new();
        for (text, token) in record.atoms_of(tokens, atom).into_iter().zip(tokens.0..) {
            let word = record.words[record.tokens[token as usize] as usize];
            if word.what == What::Nothing {
                continue;
            }
            // A name from elsewhere says more of the job than a local one.
            let share = if word.what == What::Local { 0.5 } else { 1.0 };
            self.words.get(text as usize).into_iter().flatten().for_each(|w| *out.entry(*w).or_default() += share);
        }
        let mut out: Bag = out.into_iter().collect();
        out.sort_unstable_by_key(|w| w.0);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_function_has_parts() {
        let body: String = (0..14).map(|i| format!("    a{i} = f{i}(x)\n")).collect();
        let inner: String = (0..12).map(|i| format!("        g{i}(y)\n")).collect();
        let source = format!("def long(x):\n{body}    for y in x:\n{inner}    return a1\n\ndef short(x):\n    return x + 1\n");
        let tree = sci_langs::read("a.py", &source).expect("python");
        let record = Record::of(&tree, &source);
        let lines = |unit: &Unit| {
            let line = |(from, to): &(u32, u32)| {
                let told = || record.steps[*from as usize..*to as usize].iter().filter(|s| s.tag.statement());
                (told().map(|s| s.line).min().unwrap(), told().map(|s| s.end_line).max().unwrap())
            };
            of(&record, unit).iter().map(line).collect::<Vec<_>>()
        };
        let found = lines(&record.units[1]);
        assert!(found.contains(&(2, 6)) && found.contains(&(4, 8)), "{found:?}");
        // The loop, and what it holds.
        assert!(found.iter().any(|l| *l == (16, 28)) && found.contains(&(17, 21)), "{found:?}");
        assert!(lines(&record.units[2]).is_empty());
    }
}
