//! What two copies do not share: the parameters of the function that would
//! replace them, and the statements only one of them has.
use crate::record::{mix, unclosed, Record, Step, Tag, What, Word};
use serde::{Deserialize, Serialize};
use sci_uast::{Kind, Op, Role, NONE};
use similar::{capture_diff_slices, Algorithm, DiffOp};

pub type Lines = (u32, u32);

/// A run of tokens only one side has, inside a statement that differs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extra {
    /// Line of the side that has the run.
    pub line: u32,
    /// The run, as it stands.
    pub text: String,
    /// In the first side, not the other.
    pub first: bool,
    /// Tokens in the run.
    pub tokens: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Swap {
    /// `None` for a written type.
    pub what: Option<What>,
    pub a: String,
    pub b: String,
    pub times: u32,
    /// Lines of the first side: the statements this swap stands in.
    pub lines: Vec<Lines>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diff {
    /// The parameters or decorators do not line up.
    pub signature: bool,
    pub swaps: Vec<Swap>,
    /// What has to be true for no more to differ, said by who reads around them. A verdict keeps its own.
    #[serde(skip)]
    pub granted: Vec<String>,
    /// What their signatures set apart, in words, when no trial says it.
    #[serde(skip)]
    pub note: Vec<String>,
    /// Statements of `a` without a counterpart, and of `b`.
    pub only_a: Vec<Lines>,
    pub only_b: Vec<Lines>,
    /// Statements of one kind at the same place, not of one shape.
    pub changed: Vec<(Lines, Lines)>,
    /// Runs of tokens only one side of a changed statement has.
    pub extra: Vec<Extra>,
    /// Swaps inside a changed statement: pieces of it, not swaps of the rest.
    pub inner: Vec<Swap>,
    /// Something differs that is told nowhere above: parameters, or a part of an
    /// expression. Without it, no swap and no statement apart mean the same code.
    pub rest: bool,
    /// For a stretch: what stands after it in the block that its last statements opened, lines of
    /// `a` and of `b`, 0 for none. That was not compared: the two part there.
    pub beyond: Option<(Lines, Lines)>,
}

impl Diff {
    /// The same code: at most, each side has its own names for its locals.
    pub fn same(&self) -> bool {
        !self.rest
            && self.only_a.is_empty()
            && self.only_b.is_empty()
            && self.changed.is_empty()
            && self.swaps.iter().all(|s| s.what == Some(What::Local))
    }

    /// Statements that one side alone has, or has otherwise, one by one: those written inside another of them
    /// go with it.
    pub fn apart(&self) -> Diff {
        let inside = |x: Lines, of: Lines| x != of && of.0 <= x.0 && x.1 <= of.1;
        let outer = |all: &[Lines]| all.iter().copied().filter(|x| !all.iter().any(|of| inside(*x, *of))).collect::<Vec<_>>();
        let within = |(a, b): (Lines, Lines)| self.changed.iter().any(|(x, y)| (a, b) != (*x, *y) && (inside(a, *x) || a == *x) && (inside(b, *y) || b == *y));
        Diff { only_a: outer(&self.only_a), only_b: outer(&self.only_b), changed: self.changed.iter().copied().filter(|c| !within(*c)).collect(), ..Self::default() }
    }

    /// Statements that one has and the other has not, or not so.
    pub fn lone(&self) -> usize {
        let d = self.apart();
        d.only_a.len() + d.only_b.len() + d.changed.len()
    }

    /// First-place lines where a value alone differs, in no statement already apart.
    pub fn swap_lines(&self) -> Vec<Lines> {
        let n = self.apart();
        let own: Vec<Lines> = n.only_a.iter().chain(n.changed.iter().map(|c| &c.0)).copied().collect();
        let inside = |line: &Lines| own.iter().any(|a| a.0 <= line.0 && line.1 <= a.1);
        let mut out: Vec<Lines> = Vec::new();
        for s in self.swaps.iter().filter(|s| s.what != Some(What::Local)) {
            for line in &s.lines {
                if !inside(line) && !out.contains(line) {
                    out.push(*line);
                }
            }
        }
        out
    }

    /// Statements that are not the same: those apart, and those where only a value is.
    pub fn counted(&self) -> usize {
        self.lone() + self.swap_lines().len()
    }

    /// Each name of `a` stands for one name of `b`: a pure renaming.
    pub fn one_to_one(&self) -> bool {
        self.swaps.iter().all(|s| !self.swaps.iter().any(|o| o.what == s.what && o.a == s.a && o.b != s.b))
    }
}

/// A side: a stretch of the steps and tokens of one record.
pub struct Side<'a> {
    pub record: &'a Record,
    pub tokens: (u32, u32),
    pub steps: (u32, u32),
    /// Texts of the tokens from `base` on.
    atoms: Vec<u32>,
    base: u32,
}

impl<'a> Side<'a> {
    pub fn new(record: &'a Record, unit: u32, steps: Option<(u32, u32)>) -> Self {
        let u = &record.units[unit as usize];
        let start = |s: u32| record.steps.get(s as usize).map_or(u.tokens.1, |s| s.token.min(u.tokens.1));
        let (tokens, steps, atom) = match steps {
            None => (u.tokens, u.steps, u.atom),
            Some(s) => ((start(s.0), start(s.1)), s, record.steps.get(s.0 as usize).map_or(u.atom, |s| s.atom)),
        };
        Side { record, tokens, steps, atoms: record.atoms_of(tokens, atom), base: tokens.0 }
    }

    pub fn list(&self) -> &'a [Step] {
        &self.record.steps[self.steps.0 as usize..self.steps.1 as usize]
    }

    /// The statements after a stretch, in a block that began inside.
    fn beyond(&self) -> Lines {
        let mut depth = unclosed(self.list()).len();
        let (mut first, mut last) = (0, 0);
        for s in &self.record.steps[self.steps.1 as usize..] {
            match s.tag {
                _ if depth == 0 => break,
                Tag::Open => depth += 1,
                Tag::Close => depth -= 1,
                Tag::Break => {}
                _ => {
                    first = if first == 0 { s.line } else { first };
                    last = last.max(s.end_line);
                }
            }
        }
        (first, last)
    }

    /// Lines of the steps a token range falls in.
    fn step_lines(&self, x: (u32, u32)) -> Vec<Lines> {
        let steps = self.list();
        if steps.is_empty() || x.0 >= x.1 {
            return Vec::new();
        }
        let start = steps.partition_point(|s| s.token <= x.0).saturating_sub(1);
        let mut out: Vec<Lines> = Vec::new();
        for i in start..steps.len() {
            if steps[i].token >= x.1 {
                break;
            }
            if self.span(i).1 > x.0 {
                let lines = (steps[i].line, steps[i].end_line);
                if !out.contains(&lines) {
                    out.push(lines);
                }
            }
        }
        out
    }

    /// Line of the step a token falls in.
    fn token_line(&self, t: u32) -> u32 {
        let steps = self.list();
        let i = steps.partition_point(|s| s.token <= t).saturating_sub(1);
        steps.get(i).map_or(0, |s| s.line)
    }

    /// Tokens of the `i`th step.
    fn span(&self, i: usize) -> (u32, u32) {
        let steps = self.list();
        (steps[i].token, steps.get(i + 1).map_or(self.tokens.1, |s| s.token))
    }

    pub fn word(&self, t: u32) -> Word {
        self.record.words[self.record.tokens[t as usize] as usize]
    }

    pub fn atom(&self, t: u32) -> &'a str {
        match self.atoms[(t - self.base) as usize] {
            NONE => "",
            text => self.record.text(text),
        }
    }

    fn types(&self, (from, to): (u32, u32)) -> &'a [(u32, u32)] {
        let all = &self.record.types;
        &all[all.partition_point(|t| t.0 < from)..all.partition_point(|t| t.0 < to)]
    }
}

fn same_shape(a: &Side, x: (u32, u32), b: &Side, y: (u32, u32)) -> bool {
    x.1 - x.0 == y.1 - y.0
        && (x.0..x.1).zip(y.0..y.1).all(|(s, t)| a.word(s).shape == b.word(t).shape)
}

fn note(swaps: &mut Vec<Swap>, what: Option<What>, a: &str, b: &str, lines: &[Lines]) {
    if a == b {
        return;
    }
    match swaps.iter_mut().find(|s| s.what == what && s.a == a && s.b == b) {
        Some(s) => {
            s.times += 1;
            for line in lines {
                if !s.lines.contains(line) {
                    s.lines.push(*line);
                }
            }
        }
        None => swaps.push(Swap { what, a: a.into(), b: b.into(), times: 1, lines: lines.to_vec() }),
    }
}

fn compare(out: &mut Diff, a: &Side, x: (u32, u32), b: &Side, y: (u32, u32)) {
    let lines = a.step_lines(x);
    for (s, t) in (x.0..x.1).zip(y.0..y.1) {
        // One side may read a local where the other reads a global.
        let what = a.word(s).what.max(b.word(t).what);
        note(&mut out.swaps, Some(what), a.atom(s), b.atom(t), &lines);
    }
    let (p, q) = (a.types(x), b.types(y));
    if p.len() == q.len() {
        for (s, t) in p.iter().zip(q) {
            note(&mut out.swaps, None, a.record.text(s.1), b.record.text(t.1), &lines);
        }
    }
}

/// A run of atoms as it stands: no space before closers, after openers or dots.
fn joined(s: &Side, range: std::ops::Range<u32>) -> String {
    let mut out = String::new();
    let mut prev: Option<String> = None;
    for t in range {
        let atom = s.atom(t);
        if let Some(p) = &prev {
            let wordy = |x: &str| x.chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '"' || c == '\'');
            let space = !matches!(atom, "." | "," | ";" | ")" | "]") && !matches!(p.as_str(), "." | "(" | "[") && !(matches!(atom, "(" | "[") && wordy(p));
            if space {
                out.push(' ');
            }
        }
        out.push_str(atom);
        prev = Some(atom.to_owned());
    }
    out
}

/// The shape of a token, as the record folds it: kind, role and operator.
fn folded(kind: Kind, role: Role, op: Op) -> u32 {
    let h = mix(kind as u64 + 1, (role as u64) << 8 | op as u64);
    (h ^ (h >> 32)) as u32
}

/// The operator of a binary token of a condition, read back from its shape:
/// a binary token itself has no atom, so its operator stands only there.
fn binary_op(s: &Side, t: u32) -> Option<&'static str> {
    let shape = s.word(t).shape;
    for (op, text) in [(Op::Or, "||"), (Op::And, "&&"), (Op::Eq, "=="), (Op::Ne, "!="), (Op::Lt, "<"), (Op::Le, "<="), (Op::Gt, ">"), (Op::Ge, ">="), (Op::Is, "is"), (Op::IsNot, "is not"), (Op::In, "in"), (Op::NotIn, "not in"), (Op::Nullish, "??")] {
        if Role::ALL.iter().any(|r| folded(Kind::Binary, *r, op) == shape) {
            return Some(text);
        }
    }
    None
}

/// Whether a token is a leaf with a text of its own: a name or a literal.
fn leaf(s: &Side, t: u32) -> bool {
    let shape = s.word(t).shape;
    let plain = |kind: Kind| Role::ALL.iter().any(|r| folded(kind, *r, Op::None) == shape);
    plain(Kind::Name) || plain(Kind::This) || Role::ALL.iter().any(|r| Op::ALL.iter().any(|o| folded(Kind::Literal, *r, *o) == shape))
}

/// A run that is a condition clause, as it stands: `pageable == null ||`.
/// The tokens are in preorder, operators before their operands, and a run
/// may stop where the common rest of the condition begins.
fn clause(s: &Side, range: &std::ops::Range<u32>) -> Option<String> {
    if range.len() > 64 {
        return None;
    }
    fn go(s: &Side, toks: &[u32], i: &mut usize) -> Option<String> {
        let t = *toks.get(*i)?;
        if let Some(op) = binary_op(s, t) {
            *i += 1;
            let left = go(s, toks, i)?;
            if *i == toks.len() {
                return Some(format!("{left} {op}"));
            }
            let Some(right) = go(s, toks, i) else {
                // The common rest begins here; the clause ends at the operator.
                *i = toks.len();
                return Some(format!("{left} {op}"));
            };
            return Some(format!("{left} {op} {right}"));
        }
        if !leaf(s, t) {
            return None;
        }
        *i += 1;
        let a = s.atom(t);
        (!a.is_empty()).then(|| a.to_owned())
    }
    let toks: Vec<u32> = range.clone().collect();
    let mut at = 0;
    let out = go(s, &toks, &mut at)?;
    (at == toks.len()).then_some(out)
}

/// The pieces of a changed statement: aligned tokens that differ, and runs
/// of tokens only one side has.
fn pieces(out: &mut Diff, a: &Side, x: (u32, u32), b: &Side, y: (u32, u32)) {
    let lines = a.step_lines(x);
    let shapes = |s: &Side, r: (u32, u32)| (r.0..r.1).map(|t| s.word(t).shape).collect::<Vec<_>>();
    let (sa, sb) = (shapes(a, x), shapes(b, y));
    for op in capture_diff_slices(Algorithm::Myers, &sa, &sb) {
        let (_, i, j) = op.as_tag_tuple();
        let paired = i.len().min(j.len());
        for (s, t) in i.clone().zip(j.clone()).take(paired) {
            let (s, t) = (x.0 + s as u32, y.0 + t as u32);
            let what = a.word(s).what.max(b.word(t).what);
            note(&mut out.inner, Some(what), a.atom(s), b.atom(t), &lines);
        }
        if i.len() > paired {
            let range = x.0 + (i.start + paired) as u32..x.0 + i.end as u32;
            out.extra.push(Extra { line: a.token_line(range.start), text: clause(a, &range).unwrap_or_else(|| joined(a, range.clone())), first: true, tokens: range.len() as u32 });
        }
        if j.len() > paired {
            let range = y.0 + (j.start + paired) as u32..y.0 + j.end as u32;
            out.extra.push(Extra { line: b.token_line(range.start), text: clause(b, &range).unwrap_or_else(|| joined(b, range.clone())), first: false, tokens: range.len() as u32 });
        }
    }
    let (p, q) = (a.types(x), b.types(y));
    if p.len() == q.len() {
        for (s, t) in p.iter().zip(q) {
            note(&mut out.inner, None, a.record.text(s.1), b.record.text(t.1), &lines);
        }
    }
}

pub fn diff(a: &Side, b: &Side) -> Diff {
    let mut out = Diff::default();
    let (p, q) = (a.list(), b.list());
    let head = |s: &Side, l: &[Step]| (s.tokens.0, l.first().map_or(s.tokens.1, |f| f.token));
    let (x, y) = (head(a, p), head(b, q));
    if same_shape(a, x, b, y) {
        compare(&mut out, a, x, b, y);
    } else {
        out.signature = true;
        out.rest = true;
    }
    let syms = |l: &[Step]| l.iter().map(|s| s.sym).collect::<Vec<_>>();
    for op in capture_diff_slices(Algorithm::Myers, &syms(p), &syms(q)) {
        let (_, i, j) = op.as_tag_tuple();
        if matches!(op, DiffOp::Equal { .. }) {
            i.zip(j).for_each(|(s, t)| compare(&mut out, a, a.span(s), b, b.span(t)));
            continue;
        }
        // Same skeleton, other names: pair them in order before giving up.
        let (mut left, mut right) = (Vec::new(), Vec::new());
        let mut from = j.start;
        for s in i {
            match (from..j.end).find(|t| p[s].tag == q[*t].tag && same_shape(a, a.span(s), b, b.span(*t))) {
                Some(t) => {
                    compare(&mut out, a, a.span(s), b, b.span(t));
                    right.extend(from..t);
                    from = t + 1;
                }
                None => left.push(s),
            }
        }
        right.extend(from..j.end);
        let all = left.len() + right.len();
        left.retain(|s| p[*s].tag.statement());
        right.retain(|t| q[*t].tag.statement());
        out.rest |= left.len() + right.len() < all;
        let kind = |s: &Side, i: usize| {
            let (t, end) = s.span(i);
            (t < end).then(|| s.word(t).shape)
        };
        let lines = |s: &Step| (s.line, s.end_line);
        for s in left {
            let twin = right.iter().position(|t| p[s].tag != Tag::Break && kind(a, s) == kind(b, *t));
            match twin {
                Some(k) => {
                    let t = right.remove(k);
                    out.changed.push((lines(&p[s]), lines(&q[t])));
                    pieces(&mut out, a, a.span(s), b, b.span(t));
                }
                None => out.only_a.push(lines(&p[s])),
            }
        }
        out.only_b.extend(right.into_iter().map(|t| lines(&q[t])));
    }
    out.beyond = Some((a.beyond(), b.beyond())).filter(|x| *x != Default::default());
    out.swaps.sort_by(|a, b| b.times.cmp(&a.times).then_with(|| a.a.cmp(&b.a)));
    out.inner.sort_by(|a, b| b.times.cmp(&a.times).then_with(|| a.a.cmp(&b.a)));
    out
}
