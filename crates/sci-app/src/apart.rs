//! What two copies do not have in common, as lines of code: what an agent that keeps one of them must not lose.
//!
//! Of 17 merges made on the words "a parameter for what differs", two readers found the same 5 that changed what one
//! side did: a guard dropped, an answer on an error lost. Neither the lines that differ nor their number had been told.
use similar::{capture_diff_slices, Algorithm, DiffOp};
use std::collections::HashMap;

/// Characters of a line that are told.
const WIDE: usize = 110;

/// Lines in a row that are worth a mention as what two copies share.
const ROW: usize = 4;

/// One of the copies: its name and its lines, with their numbers.
pub struct Copy<'a> {
    pub name: &'a str,
    pub code: Vec<(u32, &'a str)>,
}

impl<'a> Copy<'a> {
    /// The function on these lines of a file.
    pub fn of(name: &'a str, text: &'a str, (from, to): (u32, u32)) -> Self {
        Self { name, code: (1..).zip(text.lines()).take(to as usize).skip(from.max(1) as usize - 1).collect() }
    }
}

type Lines = (u32, u32);

#[derive(Default)]
pub struct Apart {
    /// The lines only `a` has (`- `) and only `b` has (`+ `), in their order.
    pub lines: Vec<String>,
    /// Where they are the same for some lines in a row, of `a` and of `b`: the longest first.
    pub same: Vec<(Lines, Lines)>,
}

/// What two copies do not share. Not told: comments, indentation, empty lines, what holds only brackets, and the names in
/// `renamed` (of `a`, of `b`), which the caller says or which are each side's own.
pub fn apart(a: &Copy, b: &Copy, renamed: &[(&str, &str)]) -> Apart {
    let mut names: HashMap<&str, &str> = HashMap::new();
    for (from, to) in renamed.iter().copied().chain([(last(a.name), last(b.name))]) {
        names.entry(from).or_insert(to);
    }
    let (left, right) = (code(a), code(b));
    let keys: Vec<String> = left.iter().map(|l| key(l.1, &names)).collect();
    let others: Vec<String> = right.iter().map(|l| key(l.1, &HashMap::new())).collect();
    let mut out = Apart::default();
    for op in capture_diff_slices(Algorithm::Patience, &keys, &others) {
        let (old, new) = (&left[op.old_range()], &right[op.new_range()]);
        if let DiffOp::Equal { len, .. } = op {
            if len >= ROW {
                out.same.push(((old[0].0, old[len - 1].0), (new[0].0, new[len - 1].0)));
            }
            continue;
        }
        let from = |i: usize| if old.len() == new.len() { shared(old[i].1, new[i].1) } else { 0 };
        for (sign, side) in [("-", old), ("+", new)] {
            out.lines.extend(side.iter().enumerate().filter(|(_, l)| l.1.contains(char::is_alphanumeric)).map(|(i, l)| format!("{sign} {}", cut(l.1, from(i)))));
        }
    }
    out.same.sort_by_key(|(l, _)| std::cmp::Reverse(l.1 - l.0));
    out
}

/// The names that stand for one another all along, each for one of the other side: `(of a, of b)`.
pub fn renamed<'a>(swaps: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<(&'a str, &'a str)> {
    let name = |n: &str| n.contains(char::is_alphabetic) && n.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$');
    let all: Vec<(&str, &str)> = swaps.filter(|(a, b)| name(a) && name(b)).collect();
    let mut out: Vec<(&str, &str)> = Vec::new();
    for &(a, b) in &all {
        if !out.contains(&(a, b)) && all.iter().all(|o| (o.0 == a) == (o.1 == b)) {
            out.push((a, b));
        }
    }
    out
}

fn last(name: &str) -> &str {
    name.rsplit(['.', ':']).next().unwrap_or(name)
}

fn code<'a>(copy: &Copy<'a>) -> Vec<(u32, &'a str)> {
    let comment = |l: &str| ["//", "# ", "/*", "* ", "*/"].iter().any(|c| l.starts_with(c));
    copy.code.iter().map(|l| (l.0, l.1.trim())).filter(|l| !l.1.is_empty() && !comment(l.1)).collect()
}

/// The line as it is compared: single spaces, and the names of the other side.
fn key(line: &str, names: &HashMap<&str, &str>) -> String {
    let mut out = String::new();
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut rest = line;
    while let Some(first) = rest.chars().next() {
        let long = rest.find(|c| word(c) != word(first)).unwrap_or(rest.len());
        let (part, after) = rest.split_at(long);
        match word(first) {
            true => out.push_str(names.get(part).unwrap_or(&part)),
            false => part.split_inclusive(char::is_whitespace).for_each(|p| {
                out.push_str(p.trim_end());
                if p.ends_with(char::is_whitespace) && !out.ends_with(' ') { out.push(' ') }
            }),
        }
        rest = after;
    }
    out
}

/// Characters that two lines share at their start, to the last space.
fn shared(a: &str, b: &str) -> usize {
    let same = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    a.chars().take(same).collect::<Vec<_>>().iter().rposition(|c| *c == ' ').map_or(0, |at| at + 1)
}

/// A long line begins where it starts to differ, or the two would read the same.
fn cut(line: &str, from: usize) -> String {
    let all = line.chars().count();
    if all <= WIDE {
        return line.to_owned();
    }
    let from = if from > WIDE / 2 { from } else { 0 };
    let head = if from > 0 { "…" } else { "" };
    let rest: String = line.chars().skip(from).collect();
    format!("{head}{}", sci_uast::cut(&rest, WIDE + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(a: (&str, &str), b: (&str, &str), renamed: &[(&str, &str)]) -> Vec<String> {
        apart(&Copy::of(a.0, a.1, (1, 99)), &Copy::of(b.0, b.1, (1, 99)), renamed).lines
    }

    #[test]
    fn only_what_one_side_has_is_told() {
        let sync = "function watchSync(id) {\n  const run = open(id)\n  // retries by itself\n  if (event.type === 'album') show(event)\n  finish()\n}";
        let job = "function watchJob(id) {\n    const job = open(id)\n\n    if (event.type === 'track') show(event)\n    if (kind === 'print') loadDedup()\n    finish()\n}";
        let all = ["- if (event.type === 'album') show(event)", "+ if (event.type === 'track') show(event)", "+ if (kind === 'print') loadDedup()"];
        assert_eq!(told(("watchSync", sync), ("watchJob", job), &[("run", "job")]), all);
        assert!(told(("watchSync", sync), ("watchSync", sync), &[]).is_empty());
        // Not told that `run` is only a name of its own: it is shown.
        assert_eq!(told(("watchSync", sync), ("watchJob", job), &[]).len(), 5);
    }

    #[test]
    fn a_name_that_stands_for_one_other_is_a_renaming() {
        let all = [("_sync", "_job"), ("open", "start"), ("open", "begin"), ("'a'", "'b'"), ("_sync", "_job"), ("x", "y"), ("z", "y")];
        assert_eq!(renamed(all.into_iter()), [("_sync", "_job")]);
    }

    #[test]
    fn what_is_the_same_for_long_is_placed() {
        let (one, two) = ("fn a() {\n one();\n b();\n c();\n d();\n}", "fn a() {\n // Other.\n two();\n three();\n b();\n c();\n d();\n}");
        assert_eq!(apart(&Copy::of("a", one, (1, 9)), &Copy::of("a", two, (1, 9)), &[]).same, [((3, 6), (5, 8))]);
    }

    #[test]
    fn another_order_is_told() {
        assert_eq!(told(("a", "clear()\nopen()"), ("b", "open()\nclear()"), &[]), ["+ open()", "- open()"]);
    }

    #[test]
    fn a_long_line_begins_where_it_differs() {
        let line = |end: &str| format!("say({} {end})", "word ".repeat(40));
        let all = told(("a", &line("one")), ("b", &line("two")), &[]);
        assert_eq!(all, ["- …one)", "+ …two)"]);
    }
}
