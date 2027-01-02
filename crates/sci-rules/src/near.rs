//! Short pieces of two files that say the same rare things, whatever is around
//! them and whatever language each is written in: a policy in a page and in the
//! settings of its host, a limit of a program and of its web page, a query built
//! again in another class. Lines, copies and values miss them, being too few or
//! too different; here the names, texts and numbers both have are weighed by how
//! rare the project makes them.
use crate::{lines, plain, project, Lines};
use std::collections::{BTreeSet, HashMap};

/// Lines of a piece.
const LONG: u32 = 4;
/// Places of a word after which it joins nothing, and after which it weighs nothing.
const OFTEN: (usize, f32) = (14, 300.0);
/// What two pieces must share, in two kinds of files and in one, and the part of
/// all they say that it must be.
const LEAST: (f32, f32) = (6.0, 12.0);
const LIKE: f32 = 0.35;
/// Letters of a line, on average, after which a file was written by a tool.
const WIDE: usize = 250;
/// Words two files have in common that are looked at from each of them.
const AHEAD: usize = 400;
/// Common words held at once, pieces kept, and places of one of them.
const MOST: (usize, usize, usize) = (4_000_000, 20_000, 20);
/// Pieces told: fifteen a project brought all but one of what forty did.
pub const TOLD: usize = 20;

/// The names, texts and numbers of a file, each with its line, in their order.
pub type Words = Vec<(u32, u32)>;

/// The same words in several places, the number of a file and lines of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub places: Vec<(usize, Lines)>,
}

const DATA: &[&str] = &["json", "yml", "yaml", "toml", "conf", "properties"];

fn ends(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map_or("", |(_, e)| e)
}

/// Files that say the same things the same way are of one kind.
fn kind(path: &str) -> &str {
    match ends(path) {
        "h" | "hh" | "hpp" | "c" | "cc" | "cxx" | "cpp" | "ixx" | "cppm" | "ccm" | "cxxm" | "mxx" | "c++m" => "cpp",
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" => "tsx",
        "scss" | "sass" | "less" => "css",
        "htm" => "html",
        "kts" => "kt",
        "bash" | "zsh" => "sh",
        e if DATA.contains(&e) => "data",
        e => e,
    }
}

/// Whether this file is worth comparing: settings too, unlike [`lines::reads`].
pub fn reads(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    let settings = || DATA.contains(&ends(path)) && !project::aside(path) && !file.contains("lock");
    lines::reads(path) || settings()
}

fn word(text: &[u8]) -> u32 {
    plain::number_from(text.iter().filter(|b| **b != b'_').map(u8::to_ascii_lowercase))
}

/// Names of three letters at least, texts of three to sixty with the names inside
/// them, numbers but 0, 1 and 2.
fn of(line: &str, mut say: impl FnMut(u32)) {
    // What it looks for is in ASCII: a letter of another alphabet is a sign between two names.
    let bytes = line.as_bytes();
    let letter = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let end = |from: usize, more: &dyn Fn(u8) -> bool| bytes[from..].iter().position(|b| !more(*b)).map_or(bytes.len(), |n| from + n);
    let (mut at, mut before) = (0, b' ');
    while let Some(c) = bytes.get(at).copied() {
        let mut next = at + 1;
        if c == b'"' || c == b'\'' {
            let mut escaped = false;
            let close = bytes[next..].iter().position(|d| {
                let end = *d == c && !escaped;
                escaped = *d == b'\\' && !escaped;
                end
            });
            if let Some(text) = close.map(|n| &line[next..next + n]).filter(|t| t.len() <= 240 && (3..=60).contains(&t.chars().count())) {
                // Not the word of the same letters.
                say(plain::number_from(std::iter::once(b'"').chain(text.bytes())));
                text.as_bytes().split(|b| !letter(*b)).filter(|w| w.len() > 3 && !w[0].is_ascii_digit()).for_each(|w| say(word(w)));
                next += text.len() + 1;
            }
        } else if letter(c) && !letter(before) {
            if c.is_ascii_digit() {
                next = end(at, &|b| letter(b) || b == b'.');
                let number = line[at..next].trim_end_matches('.');
                if before != b'.' && number.bytes().all(|b| b.is_ascii_digit() || b == b'.') && !["0", "1", "2"].contains(&number) {
                    say(plain::number_of(number));
                }
            } else {
                next = end(at, &letter);
                if next - at > 2 {
                    say(word(&bytes[at..next]));
                }
            }
        }
        at = next;
        before = bytes[at - 1];
    }
}

/// What the lines of one file say.
pub fn read(source: &str) -> Words {
    let mut out = Words::new();
    if source.len() > WIDE * source.lines().count() {
        return out;
    }
    for (n, line) in source.lines().enumerate().filter(|(_, l)| !lines::told_anyway(l.trim()) && !l.trim_start().starts_with("<!--")) {
        let from = out.len();
        of(line, |w| out.push((n as u32 + 1, w)));
        out[from..].sort_unstable();
    }
    out.dedup();
    out
}

/// Two places that share `.0`, weighed by how much of them it is.
type Piece = (f32, (u32, Lines), (u32, Lines));
/// A word of two files: them, the line of each, the word.
type Common = (u32, u32, u32, u32, u32);

struct All<'a> {
    files: &'a [(&'a str, Words)],
    /// How rare each word of several places is.
    rare: HashMap<u32, f32>,
}

impl All<'_> {
    /// Rare for one place alone too.
    fn weight(&self, word: u32) -> f32 {
        self.rare.get(&word).copied().unwrap_or_else(|| OFTEN.1.ln())
    }

    fn said(&self, file: u32, (from, to): Lines) -> BTreeSet<u32> {
        let words = &self.files[file as usize].1;
        let first = words.partition_point(|(line, _)| *line < from);
        words[first..].iter().take_while(|(line, _)| *line <= to).map(|(_, w)| *w).collect()
    }

    /// Pieces of two files, from the words both have.
    fn pieces(&self, common: &[Common], out: &mut Vec<Piece>) {
        let (f, g) = (common[0].0, common[0].1);
        let (a, b) = (kind(self.files[f as usize].0), kind(self.files[g as usize].0));
        if a == "data" && b == "data" {
            return;
        }
        let least = if a == b { LEAST.1 } else { LEAST.0 };
        let mut starts: Vec<(f32, Vec<usize>)> = Vec::new();
        for (i, first) in common.iter().enumerate() {
            let near: Vec<usize> = (i..common.len().min(i + AHEAD)).take_while(|j| common[*j].2 < first.2 + LONG).filter(|j| common[*j].3.abs_diff(first.3) < LONG).collect();
            // In order: a sum must not follow the order of a set.
            let words: BTreeSet<u32> = near.iter().map(|j| common[*j].4).collect();
            let shared: f32 = words.iter().map(|w| self.weight(*w)).sum();
            if words.len() > 1 && shared >= LEAST.0 {
                starts.push((shared, near));
            }
        }
        starts.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let mut used = vec![false; common.len()];
        for (_, near) in starts {
            if near.iter().any(|j| used[*j]) {
                continue;
            }
            near.iter().for_each(|j| used[*j] = true);
            let span = |side: fn(&Common) -> u32| {
                let lines = || near.iter().map(|j| side(&common[*j]));
                (lines().min().unwrap_or(1), lines().max().unwrap_or(1))
            };
            let (x, y) = (span(|c| c.2), span(|c| c.3));
            let (one, two) = (self.said(f, x), self.said(g, y));
            let weigh = |words: &mut dyn Iterator<Item = &u32>| words.map(|w| self.weight(*w)).sum::<f32>();
            let (both, all) = (weigh(&mut one.intersection(&two)), weigh(&mut one.union(&two)));
            let score = both * both / all;
            if both >= LIKE * all && score >= least {
                out.push((score, (f, x), (g, y)));
            }
        }
    }
}

/// Which turn a file is looked at in.
fn turn(file: u32, turns: usize) -> usize {
    file as usize % turns
}

/// What two of these files at least say, the surest first.
pub fn find(files: &[(&str, Words)]) -> Vec<Group> {
    let mut held: Vec<(u32, u32, u32)> = files.iter().enumerate().flat_map(|(n, (_, words))| words.iter().map(move |(line, w)| (*w, n as u32, *line))).collect();
    held.sort_unstable();
    let several = || held.chunk_by(|a, b| a.0 == b.0).filter(|at| at.len() > 1);
    let rare = several().map(|at| (at[0].0, (OFTEN.1 / at.len() as f32).ln().max(0.1))).collect();
    let all = All { files, rare };
    let joins = || several().filter(|at| at.len() <= OFTEN.0);
    // A large project has too many to hold them all at once.
    let turns = joins().map(|at| at.len() * (at.len() - 1) / 2).sum::<usize>() / MOST.0 + 1;
    let mut pieces = Vec::new();
    for now in 0..turns {
        let mut common: Vec<Common> = Vec::new();
        for at in joins() {
            for (n, a) in at.iter().enumerate().filter(|(_, a)| turn(a.1, turns) == now) {
                common.extend(at[n + 1..].iter().filter(|b| b.1 != a.1).map(|b| (a.1, b.1, a.2, b.2, a.0)));
            }
        }
        common.sort_unstable();
        common.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)).for_each(|c| all.pieces(c, &mut pieces));
    }
    pieces.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| (a.1, a.2).cmp(&(b.1, b.2))));
    pieces.truncate(MOST.1);
    gathered(pieces)
}

/// Pieces that have a place in common are one.
fn gathered(pieces: Vec<Piece>) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    let mut at: HashMap<u32, Vec<(Lines, usize)>> = HashMap::new();
    for (_, one, two) in pieces {
        let known = |(file, lines): (u32, Lines)| at.get(&file).into_iter().flatten().filter(|(of, _)| of.0 <= lines.1 && lines.0 <= of.1).map(|(_, n)| *n).min();
        let (a, b) = (known(one), known(two));
        let n = a.into_iter().chain(b).min().unwrap_or(out.len());
        if n == out.len() {
            out.push(Group { places: Vec::new() });
        }
        for (place, group) in [(one, a), (two, b)] {
            if group != Some(n) && out[n].places.len() < MOST.2 {
                out[n].places.push((place.0 as usize, place.1));
                at.entry(place.0).or_default().push((place.1, n));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(files: &[(&str, &str)]) -> Vec<Vec<(usize, Lines)>> {
        let read: Vec<(&str, Words)> = files.iter().map(|(path, source)| (*path, read(source))).collect();
        find(&read).into_iter().map(|g| g.places).collect()
    }

    #[test]
    fn a_limit_kept_in_two_languages_is_one() {
        let c = "int a;\nif (minutes > 720 || !strcmp(zone, \"Europe/Paris\")) return clamp_minutes(720);\n";
        let js = "go();\n\nif (value.minutes > 720 || zone == 'Europe/Paris') value = clampMinutes(720);\n";
        assert_eq!(found(&[("main.c", c), ("web/config.js", js)]), [[(0, (2, 2)), (1, (3, 3))]]);
        // In one kind of files, more has to be the same.
        assert_eq!(found(&[("a.py", "go(shelf, 720)\n"), ("b.js", "go(shelf, 720)\n")]).len(), 1);
        assert!(found(&[("a.js", "go(shelf, 720)\n"), ("b.js", "go(shelf, 720)\n")]).is_empty());
    }

    #[test]
    fn what_is_around_counts_and_so_do_other_places() {
        let line = "headers.append(\"Content-Security-Policy\", policy_for(tenant, report_only))\n";
        let three = found(&[("a.py", line), ("b.py", line), ("c.py", line)]);
        assert_eq!(three, [[(0, (1, 1)), (1, (1, 1)), (2, (1, 1))]]);
        let far = "headers.append(alpha, beta, gamma, delta, epsilon, zeta, eta1, theta)\nb1c(\"Content-Security-Policy\")\n";
        assert!(found(&[("a.py", line), ("b.py", far)]).is_empty());
        // Two files of settings say the same things by nature.
        assert!(found(&[("a.json", line), ("b.yml", line)]).is_empty());
    }

    #[test]
    fn a_file_written_by_a_tool_says_nothing() {
        assert!(read(&"word ".repeat(100)).is_empty());
        assert_eq!(read("maxItems = 12 + 1 + ab;\n// other\n").len(), 2);
        assert_eq!(read("é 'não' x.5 max_items").len(), 2);
    }
}
