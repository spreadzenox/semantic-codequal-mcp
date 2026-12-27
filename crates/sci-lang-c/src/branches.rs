//! `#if` groups that cut a statement: one branch is kept.
//!
//! The grammar reads an `#if` whose branches hold whole statements. The others
//! are resolved here: their directives are blanked, and so are the branches
//! left out. A condition is answered the same way everywhere in a file, so
//! that the two halves of a construct stay together.
use crate::tokens::{Inside, Is, Page};
use std::collections::HashMap;
use std::ops::Range;

#[derive(Default)]
pub struct Truth(HashMap<String, bool>);

impl Truth {
    pub fn new(cpp: bool) -> Self {
        let known = [
            ("0", false),
            ("1", true),
            ("__cplusplus", cpp),
            ("__OBJC__", false),
        ];
        let others = [("_MSC_VER", false), ("_WIN32", false), ("__GNUC__", true)];
        let all = known.into_iter().chain(others);
        Self(all.map(|(k, v)| (k.to_owned(), v)).collect())
    }

    /// Is the branch taken? An unknown condition holds from now on.
    fn ask(&mut self, line: &str) -> bool {
        let (key, holds) = condition(line);
        *self.0.entry(key).or_insert(holds) == holds
    }
}

/// `#ifndef X`, `#if !defined(X)` → (`X`, false).
fn condition(line: &str) -> (String, bool) {
    let line = line.trim_start_matches('#').trim_start();
    let end = line
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(line.len());
    let (word, rest) = line.split_at(end);
    let mut text: String = rest
        .split("//")
        .next()
        .unwrap_or("")
        .split("/*")
        .next()
        .unwrap_or("")
        .split_whitespace()
        .collect();
    let mut holds = !word.ends_with("ndef");
    if let Some(inner) = text
        .strip_prefix('!')
        .filter(|t| !t.contains("&&") && !t.contains("||"))
    {
        text = inner.to_owned();
        holds = !holds;
    }
    if let Some(name) = text.strip_prefix("defined") {
        let name = name.trim_matches(['(', ')']);
        if name.bytes().all(crate::tokens::wordy) {
            text = name.to_owned();
        }
    }
    (text, holds)
}

struct Branch {
    line: usize,
    first: Option<usize>,
    last: Option<usize>,
    /// Ends in the bracket where it began.
    even: bool,
    open: Vec<usize>,
    prev: Prev,
}

/// The token before, and whether a statement may begin after it.
#[derive(Clone, Copy)]
struct Prev {
    token: Option<usize>,
    free: bool,
}

struct Group {
    open: Vec<usize>,
    prev: Prev,
    branches: Vec<Branch>,
    low: usize,
    first: Option<usize>,
}

/// The name of the directive on a line: `ifdef`, `else`.
pub fn directive(line: &[u8]) -> &[u8] {
    let start = line
        .iter()
        .position(u8::is_ascii_alphanumeric)
        .unwrap_or(line.len());
    let rest = &line[start..];
    let end = rest
        .iter()
        .position(|b| !crate::tokens::wordy(*b))
        .unwrap_or(rest.len());
    &rest[..end]
}

/// The ranges to blank so that every group left holds whole statements.
/// `bold` also resolves the groups around `hot` tokens.
pub fn resolve(
    page: &Page,
    text: &[u8],
    truth: &mut Truth,
    hot: &[bool],
    bold: bool,
) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut prev = Prev {
        token: None,
        free: true,
    };
    for (i, token) in page.tokens.iter().enumerate() {
        if token.is != Is::Directive {
            step(page, text, i, &mut open, &mut prev, &mut groups);
            continue;
        }
        let word = directive(page.of(text, i));
        match word {
            b"if" | b"ifdef" | b"ifndef" => groups.push(Group {
                open: open.clone(),
                prev,
                branches: vec![Branch {
                    line: i,
                    first: None,
                    last: None,
                    even: true,
                    open: Vec::new(),
                    prev,
                }],
                low: open.len(),
                first: None,
            }),
            b"else" | b"elif" | b"elifdef" | b"elifndef" | b"endif" => {
                let Some(group) = groups.last_mut() else {
                    // Closes nothing.
                    out.push(token.start..token.end);
                    continue;
                };
                let done = group.branches.last_mut().expect("one branch at least");
                done.first = group.first.take();
                done.last = prev.token.filter(|p| *p > done.line);
                done.even = open == group.open && group.low >= group.open.len();
                done.open = std::mem::replace(&mut open, group.open.clone());
                done.prev = prev;
                prev = group.prev;
                group.low = open.len();
                if word != b"endif" {
                    group.branches.push(Branch {
                        line: i,
                        first: None,
                        last: None,
                        even: true,
                        open: Vec::new(),
                        prev,
                    });
                    continue;
                }
                let group = groups.pop().expect("just seen");
                let next = (i + 1..page.tokens.len()).find(|n| page.tokens[*n].is != Is::Directive);
                let warm = bold && (group.branches[0].line..=i).any(|k| hot[k]);
                let kept = match cut(page, text, &group, next, i) {
                    Cut::No if !warm => None,
                    Cut::Join => Some(Vec::from_iter(0..group.branches.len())),
                    _ => Some(choose(page, text, &group, truth).into_iter().collect()),
                };
                let first = group.branches.iter().find_map(|b| b.first);
                if let (Some(outer), Some(first)) = (groups.last_mut(), first) {
                    outer.first.get_or_insert(first);
                }
                let Some(kept) = kept else {
                    prev = Prev {
                        token: Some(i),
                        free: true,
                    };
                    continue;
                };
                for (at, branch) in group.branches.iter().enumerate() {
                    let start = page.tokens[branch.line];
                    let end = group.branches.get(at + 1).map_or(i, |b| b.line);
                    let until = if kept.contains(&at) {
                        start.end
                    } else {
                        page.tokens[end].start
                    };
                    out.push(start.start..until);
                }
                out.push(token.start..token.end);
                if let Some(last) = kept.last() {
                    let branch = &group.branches[*last];
                    open.clone_from(&branch.open);
                    prev = branch.prev;
                    if let Some(outer) = groups.last_mut() {
                        outer.low = outer.low.min(open.len());
                    }
                }
            }
            _ => {}
        }
    }
    // An `#if` never closed.
    for group in groups {
        for branch in group.branches {
            let line = page.tokens[branch.line];
            out.push(line.start..line.end);
        }
    }
    out
}

fn step(
    page: &Page,
    text: &[u8],
    i: usize,
    open: &mut Vec<usize>,
    prev: &mut Prev,
    groups: &mut [Group],
) {
    if let Some(group) = groups.last_mut() {
        group.first.get_or_insert(i);
    }
    let word = page.of(text, i);
    let mut free = matches!(word, b";" | b"{" | b"}" | b":");
    match word {
        b"(" | b"[" | b"{" => open.push(i),
        b")" | b"]" | b"}" => {
            let from = open.pop();
            if let Some(group) = groups.last_mut() {
                group.low = group.low.min(open.len());
            }
            let head = page.head[i];
            free = match (word, from) {
                (b"}", Some(from)) => {
                    matches!(page.inside.get(from + 1), Some(Inside::Code | Inside::File))
                        || from + 1 == i
                }
                // `MACRO(…)` alone is a statement.
                (b")", Some(from)) => {
                    from == head + 1
                        && page.is(head, Is::Word)
                        && !matches!(
                            page.of(text, head),
                            b"if" | b"while" | b"for" | b"switch" | b"catch" | b"return"
                        )
                }
                _ => false,
            };
        }
        _ if page.is(i, Is::Word) => free = page.head[i] == i && shouts(word),
        _ => {}
    }
    *prev = Prev {
        token: Some(i),
        free,
    };
}

/// `Q_OBJECT`: no lower case letter.
pub fn shouts(word: &[u8]) -> bool {
    word.len() > 1
        && word.iter().any(u8::is_ascii_uppercase)
        && !word.iter().any(u8::is_ascii_lowercase)
}

enum Cut {
    No,
    /// Keep every branch.
    Join,
    Choose,
}

fn cut(page: &Page, text: &[u8], group: &Group, next: Option<usize>, end: usize) -> Cut {
    let full = || group.branches.iter().filter(|b| b.first.is_some());
    if full().any(|b| !b.even) {
        return Cut::Choose;
    }
    let inside = page.inside[end];
    let around = group
        .open
        .last()
        .map_or(b"" as &[u8], |o| page.of(text, *o));
    let commas = full().all(|b| b.last.is_some_and(|l| page.of(text, l) == b","));
    match inside {
        Inside::Enum if commas && around == b"{" => return Cut::No,
        Inside::Values if commas && around == b"{" => return Cut::Join,
        Inside::Enum | Inside::Values if around == b"{" => return Cut::Choose,
        _ if matches!(around, b"(" | b"[") => return Cut::Choose,
        _ => {}
    }
    if full().next().is_none() {
        let goes_on = next.is_some_and(|n| matches!(page.of(text, n), b"else" | b"catch"));
        return if group.prev.free && !goes_on {
            Cut::No
        } else {
            Cut::Choose
        };
    }
    if !group.prev.free {
        return Cut::Choose;
    }
    let next = next.map_or(b"" as &[u8], |n| page.of(text, n));
    for branch in full() {
        let (Some(first), Some(last)) = (branch.first, branch.last) else {
            continue;
        };
        let head = page.of(text, first);
        let starts = match page.tokens[first].is {
            Is::Punct => matches!(
                head,
                b"{" | b"(" | b"*" | b"~" | b"[" | b";" | b"++" | b"--" | b"::" | b"}"
            ),
            Is::Word => !matches!(head, b"else" | b"catch"),
            _ => false,
        };
        let continues = matches!(
            next,
            b"{" | b"," | b"=" | b"." | b"->" | b"else" | b")" | b"[" | b"?" | b":"
        );
        let closes = match page.of(text, last) {
            b";" | b":" => true,
            b"}" => branch.prev.free && next != b"else",
            _ => branch.prev.free && !continues && next != b";",
        };
        if !starts || !closes {
            return Cut::Choose;
        }
    }
    Cut::No
}

fn choose(page: &Page, text: &[u8], group: &Group, truth: &mut Truth) -> Option<usize> {
    for (at, branch) in group.branches.iter().enumerate() {
        let line = page.of(text, branch.line);
        if directive(line) == b"else" {
            return Some(at);
        }
        let line = String::from_utf8_lossy(line);
        let line = line
            .trim_start_matches('#')
            .trim_start()
            .trim_start_matches("el");
        if truth.ask(line) {
            return Some(at);
        }
    }
    None
}

/// The branches of the groups with a constant condition around `hot` tokens:
/// `#if 0` often holds prose.
pub fn dead(page: &Page, text: &[u8], hot: &[bool]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut open: Vec<(usize, bool)> = Vec::new();
    for (i, token) in page.tokens.iter().enumerate() {
        if token.is != Is::Directive {
            continue;
        }
        let line = page.of(text, i);
        let word = directive(line);
        if word.starts_with(b"if") {
            let zero = condition(&String::from_utf8_lossy(line)) == ("0".to_owned(), true);
            open.push((i, zero));
        } else if matches!(word, b"else" | b"elif" | b"endif") {
            let Some((start, zero)) = open.pop() else {
                continue;
            };
            if zero && (start..=i).any(|k| hot[k]) {
                out.push(page.tokens[start].end..token.start);
            }
            if word != b"endif" {
                open.push((i, false));
            }
        }
    }
    out.retain(|r| r.start < r.end);
    out
}
