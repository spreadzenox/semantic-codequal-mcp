//! A small backtracking matcher with the semantics of Python's `re` for the
//! expressions code usually writes. What it cannot read it refuses, and the
//! caller treats the expression as an unknown function.
use std::rc::Rc;

#[derive(Debug, Clone)]
enum Node {
    Char(char),
    Any,
    Class(Vec<Item>, bool),
    Start,
    End,
    Word(bool),
    Group(Box<Node>, Option<usize>),
    Look(Box<Node>, bool),
    Seq(Vec<Node>),
    Alt(Vec<Node>),
    Repeat(Box<Node>, usize, usize, bool),
}

#[derive(Debug, Clone)]
enum Item {
    Range(char, char),
    /// `\d`, `\w`, `\s`, and their negations.
    Set(char),
}

#[derive(Debug)]
pub struct Regex {
    pub source: String,
    root: Node,
    groups: usize,
    pub names: Rc<[(String, usize)]>,
    fold: bool,
    dot_all: bool,
    lines: bool,
}

type Spans = Vec<Option<(usize, usize)>>;

struct Parser<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    groups: usize,
    names: Vec<(String, usize)>,
    depth: usize,
}

fn in_set(set: char, c: char) -> bool {
    let is = match set.to_ascii_lowercase() {
        'd' => c.is_numeric(),
        'w' => c.is_alphanumeric() || c == '_',
        _ => c.is_whitespace(),
    };
    is != set.is_ascii_uppercase()
}

impl Parser<'_> {
    fn alternatives(&mut self) -> Option<Node> {
        self.depth += 1;
        if self.depth > 40 {
            return None;
        }
        let mut all = vec![self.sequence()?];
        while self.chars.peek() == Some(&'|') {
            self.chars.next();
            all.push(self.sequence()?);
        }
        self.depth -= 1;
        Some(if all.len() == 1 { all.remove(0) } else { Node::Alt(all) })
    }

    fn sequence(&mut self) -> Option<Node> {
        let mut out = Vec::new();
        while let Some(c) = self.chars.peek().copied() {
            if matches!(c, '|' | ')') {
                break;
            }
            let atom = self.atom()?;
            out.push(self.repeated(atom)?);
        }
        Some(Node::Seq(out))
    }

    fn repeated(&mut self, atom: Node) -> Option<Node> {
        let (lo, hi) = match self.chars.peek() {
            Some('*') => (0, usize::MAX),
            Some('+') => (1, usize::MAX),
            Some('?') => (0, 1),
            Some('{') => {
                let ahead: String = self.chars.clone().skip(1).take_while(|c| *c != '}').collect();
                let (lo, hi) = ahead.split_once(',').unwrap_or((&ahead, &ahead));
                let lo = if lo.is_empty() { 0 } else { lo.parse().ok()? };
                let hi = if hi.is_empty() { usize::MAX } else { hi.parse().ok()? };
                self.chars.by_ref().find(|c| *c == '}');
                return self.lazily(atom, lo, hi);
            }
            _ => return Some(atom),
        };
        self.chars.next();
        self.lazily(atom, lo, hi)
    }

    fn lazily(&mut self, atom: Node, lo: usize, hi: usize) -> Option<Node> {
        let greedy = self.chars.peek() != Some(&'?');
        if !greedy {
            self.chars.next();
        }
        if matches!(self.chars.peek(), Some('*' | '+' | '?')) || lo > hi || lo > 1000 {
            return None;
        }
        Some(Node::Repeat(Box::new(atom), lo, hi, greedy))
    }

    fn atom(&mut self) -> Option<Node> {
        Some(match self.chars.next()? {
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '[' => self.class()?,
            '(' => self.group()?,
            '\\' => match self.chars.next()? {
                c @ ('d' | 'w' | 's' | 'D' | 'W' | 'S') => Node::Class(vec![Item::Set(c)], false),
                'b' => Node::Word(true),
                'B' => Node::Word(false),
                'A' => Node::Start,
                c if c.is_ascii_alphanumeric() => Node::Char(self.escaped(c)?),
                c => Node::Char(c),
            },
            '*' | '+' | '?' => return None,
            c => Node::Char(c),
        })
    }

    fn escaped(&mut self, c: char) -> Option<char> {
        Some(match c {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'f' => '\x0c',
            'v' => '\x0b',
            'x' | 'u' => {
                let n = if c == 'x' { 2 } else { 4 };
                let hex: String = self.chars.by_ref().take(n).collect();
                char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?
            }
            _ => return None,
        })
    }

    fn class(&mut self) -> Option<Node> {
        let negated = self.chars.peek() == Some(&'^');
        if negated {
            self.chars.next();
        }
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let c = self.chars.next()?;
            if c == ']' && !first {
                return Some(Node::Class(items, negated));
            }
            first = false;
            let lo = match c {
                '\\' => match self.chars.next()? {
                    c @ ('d' | 'w' | 's' | 'D' | 'W' | 'S') => {
                        items.push(Item::Set(c));
                        continue;
                    }
                    'b' => '\x08',
                    c if c.is_ascii_alphanumeric() => self.escaped(c)?,
                    c => c,
                },
                c => c,
            };
            let mut ahead = self.chars.clone();
            if ahead.next() == Some('-') && ahead.next().is_some_and(|c| c != ']') {
                self.chars.next();
                let hi = match self.chars.next()? {
                    '\\' => match self.chars.next()? {
                        c if c.is_ascii_alphanumeric() => self.escaped(c)?,
                        c => c,
                    },
                    c => c,
                };
                items.push(Item::Range(lo, hi));
            } else {
                items.push(Item::Range(lo, lo));
            }
        }
    }

    fn group(&mut self) -> Option<Node> {
        let mut index = None;
        let mut look = None;
        if self.chars.peek() == Some(&'?') {
            self.chars.next();
            match self.chars.next()? {
                ':' => {}
                '=' => look = Some(true),
                '!' => look = Some(false),
                'P' | '<' if self.chars.peek().is_some_and(|c| *c == '<' || c.is_alphabetic()) => {
                    if self.chars.peek() == Some(&'<') {
                        self.chars.next();
                    }
                    let name: String = self.chars.by_ref().take_while(|c| *c != '>').collect();
                    self.groups += 1;
                    index = Some(self.groups);
                    self.names.push((name, self.groups));
                }
                _ => return None,
            }
        } else {
            self.groups += 1;
            index = Some(self.groups);
        }
        let inner = self.alternatives()?;
        if self.chars.next() != Some(')') {
            return None;
        }
        Some(match look {
            Some(want) => Node::Look(Box::new(inner), want),
            None => Node::Group(Box::new(inner), index),
        })
    }
}

/// What remains to match after a node.
type Next<'k> = &'k mut dyn FnMut(usize, &mut Spans, &mut u32) -> bool;

impl Regex {
    pub fn new(source: &str, flags: &str) -> Option<Regex> {
        let (mut on, mut body) = (flags.to_owned(), source);
        if let Some((inline, rest)) = source.strip_prefix("(?").and_then(|r| r.split_once(')')) {
            if !inline.is_empty() && inline.chars().all(|c| "ims".contains(c)) {
                on.push_str(inline);
                body = rest;
            }
        }
        let mut p = Parser { chars: body.chars().peekable(), groups: 0, names: Vec::new(), depth: 0 };
        let root = p.alternatives()?;
        if p.chars.next().is_some() {
            return None;
        }
        Some(Regex {
            source: format!("{on}/{body}"),
            root,
            groups: p.groups,
            names: p.names.into(),
            fold: on.contains('i'),
            dot_all: on.contains('s'),
            lines: on.contains('m'),
        })
    }

    /// Leftmost match from `from`. `fuel` reaches zero when the search is too long.
    pub fn find(&self, s: &[char], from: usize, anchored: bool, full: bool, fuel: &mut u32) -> Option<Spans> {
        for start in from..=s.len() {
            let mut spans: Spans = vec![None; self.groups + 1];
            let mut end = 0;
            let hit = self.at(&self.root, s, start, &mut spans, fuel, 0, &mut |i, _, _| {
                end = i;
                !full || i == s.len()
            });
            if hit {
                spans[0] = Some((start, end));
                return Some(spans);
            }
            if anchored || *fuel == 0 {
                return None;
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn at(&self, node: &Node, s: &[char], i: usize, spans: &mut Spans, fuel: &mut u32, depth: usize, next: Next<'_>) -> bool {
        *fuel = fuel.saturating_sub(1);
        // Each character of a repetition is a frame.
        if *fuel == 0 || depth > 1500 {
            *fuel = 0;
            return false;
        }
        let one = |ok: bool, spans: &mut Spans, fuel: &mut u32, next: Next<'_>| ok && next(i + 1, spans, fuel);
        match node {
            Node::Char(c) => {
                let ok = s.get(i).is_some_and(|d| d == c || self.fold && d.to_lowercase().eq(c.to_lowercase()));
                one(ok, spans, fuel, next)
            }
            Node::Any => one(s.get(i).is_some_and(|c| self.dot_all || *c != '\n'), spans, fuel, next),
            Node::Class(items, negated) => {
                let test = |c: char| {
                    items.iter().any(|item| match item {
                        Item::Range(a, b) => (*a..=*b).contains(&c),
                        Item::Set(set) => in_set(*set, c),
                    })
                };
                let ok = s.get(i).is_some_and(|c| {
                    let hit = test(*c) || self.fold && (c.to_lowercase().any(test) || c.to_uppercase().any(test));
                    hit != *negated
                });
                one(ok, spans, fuel, next)
            }
            Node::Start => (i == 0 || self.lines && s[i - 1] == '\n') && next(i, spans, fuel),
            Node::End => {
                let last = i == s.len() || i + 1 == s.len() && s[i] == '\n';
                (last || self.lines && s[i] == '\n') && next(i, spans, fuel)
            }
            Node::Word(want) => {
                let word = |k: Option<&char>| k.is_some_and(|c| in_set('w', *c));
                let edge = word(i.checked_sub(1).and_then(|k| s.get(k))) != word(s.get(i));
                edge == *want && next(i, spans, fuel)
            }
            Node::Look(inner, want) => {
                let mut inside = spans.clone();
                let hit = self.at(inner, s, i, &mut inside, fuel, depth + 1, &mut |_, _, _| true);
                hit == *want && next(i, spans, fuel)
            }
            Node::Group(inner, index) => {
                let Some(index) = *index else { return self.at(inner, s, i, spans, fuel, depth + 1, next) };
                let old = spans[index];
                let hit = self.at(inner, s, i, spans, fuel, depth + 1, &mut |j, spans, fuel| {
                    let before = spans[index].replace((i, j));
                    if next(j, spans, fuel) {
                        return true;
                    }
                    spans[index] = before;
                    false
                });
                if !hit {
                    spans[index] = old;
                }
                hit
            }
            Node::Seq(nodes) => self.sequence(nodes, s, i, spans, fuel, depth, next),
            Node::Alt(nodes) => nodes.iter().any(|n| self.at(n, s, i, spans, fuel, depth + 1, next)),
            Node::Repeat(inner, lo, hi, greedy) => self.repeat(inner, (*lo, *hi, *greedy), s, i, spans, fuel, depth, next),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn sequence(&self, nodes: &[Node], s: &[char], i: usize, spans: &mut Spans, fuel: &mut u32, depth: usize, next: Next<'_>) -> bool {
        match nodes.split_first() {
            None => next(i, spans, fuel),
            Some((first, rest)) => self.at(first, s, i, spans, fuel, depth + 1, &mut |j, spans, fuel| {
                self.sequence(rest, s, j, spans, fuel, depth + 1, next)
            }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn repeat(&self, inner: &Node, (lo, hi, greedy): (usize, usize, bool), s: &[char], i: usize, spans: &mut Spans, fuel: &mut u32, depth: usize, next: Next<'_>) -> bool {
        if lo == 0 && !greedy && next(i, spans, fuel) {
            return true;
        }
        if hi > 0 {
            let more = self.at(inner, s, i, spans, fuel, depth + 1, &mut |j, spans, fuel| {
                // An empty turn would repeat for ever.
                if j == i && lo == 0 {
                    return false;
                }
                let left = if hi == usize::MAX { hi } else { hi - 1 };
                self.repeat(inner, (lo.saturating_sub(1), left, greedy), s, j, spans, fuel, depth + 2, next)
            });
            if more {
                return true;
            }
        }
        lo == 0 && greedy && next(i, spans, fuel)
    }

    /// A few strings the expression accepts, to reach both sides of its tests.
    pub fn samples(&self) -> Vec<String> {
        let one = |k: usize| {
            let mut s = String::new();
            sample(&self.root, k, &mut s);
            s
        };
        let (a, b, c) = (one(0), one(1), one(2));
        vec![format!("a{b} b"), format!("{a}{c}"), a, b, c]
    }
}

fn sample(node: &Node, k: usize, out: &mut String) {
    if out.len() > 40 {
        return;
    }
    match node {
        Node::Char(c) => out.push(*c),
        Node::Any => out.push(['a', 'b', '1'][k % 3]),
        Node::Class(items, false) => match &items[k % items.len()] {
            Item::Range(a, b) => out.push(char::from_u32(*a as u32 + (k as u32).min(*b as u32 - *a as u32)).unwrap_or(*a)),
            Item::Set('d') => out.push(['1', '0', '7'][k % 3]),
            Item::Set('s') => out.push(' '),
            Item::Set(_) => out.push('a'),
        },
        Node::Class(items, true) => {
            let free = "ab1 -_".chars().find(|c| {
                !items.iter().any(|i| match i {
                    Item::Range(a, b) => (*a..=*b).contains(c),
                    Item::Set(s) => in_set(*s, *c),
                })
            });
            out.extend(free);
        }
        Node::Group(inner, _) => sample(inner, k, out),
        Node::Seq(nodes) => nodes.iter().for_each(|n| sample(n, k, out)),
        Node::Alt(nodes) => sample(&nodes[k % nodes.len()], k, out),
        Node::Repeat(inner, lo, hi, _) => (0..(*lo + k).min(*hi)).for_each(|_| sample(inner, k, out)),
        Node::Start | Node::End | Node::Word(_) | Node::Look(..) => {}
    }
}
