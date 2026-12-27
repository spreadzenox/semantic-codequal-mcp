//! What two copies do not share: the parameters of the function that would
//! replace them, and the statements only one of them has.
use crate::record::{Record, Step, Tag, What, Word};
use serde::Serialize;
use sci_uast::NONE;
use similar::{capture_diff_slices, Algorithm, DiffOp};

pub type Lines = (u32, u32);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Swap {
    /// `None` for a written type.
    pub what: Option<What>,
    pub a: String,
    pub b: String,
    pub times: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Diff {
    /// The parameters or decorators do not line up.
    pub signature: bool,
    pub swaps: Vec<Swap>,
    /// Statements of `a` without a counterpart, and of `b`.
    pub only_a: Vec<Lines>,
    pub only_b: Vec<Lines>,
    /// Statements of one kind at the same place, not of one shape.
    pub changed: Vec<(Lines, Lines)>,
    /// Something differs that is told nowhere above: parameters, or a part of an
    /// expression. Without it, no swap and no statement apart mean the same code.
    pub rest: bool,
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

fn note(out: &mut Diff, what: Option<What>, a: &str, b: &str) {
    if a == b {
        return;
    }
    match out.swaps.iter_mut().find(|s| s.what == what && s.a == a && s.b == b) {
        Some(s) => s.times += 1,
        None => out.swaps.push(Swap { what, a: a.into(), b: b.into(), times: 1 }),
    }
}

fn compare(out: &mut Diff, a: &Side, x: (u32, u32), b: &Side, y: (u32, u32)) {
    for (s, t) in (x.0..x.1).zip(y.0..y.1) {
        // One side may read a local where the other reads a global.
        let what = a.word(s).what.max(b.word(t).what);
        note(out, Some(what), a.atom(s), b.atom(t));
    }
    let (p, q) = (a.types(x), b.types(y));
    if p.len() == q.len() {
        for (s, t) in p.iter().zip(q) {
            note(out, None, a.record.text(s.1), b.record.text(t.1));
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
                Some(k) => out.changed.push((lines(&p[s]), lines(&q[right.remove(k)]))),
                None => out.only_a.push(lines(&p[s])),
            }
        }
        out.only_b.extend(right.into_iter().map(|t| lines(&q[t])));
    }
    out.swaps.sort_by(|a, b| b.times.cmp(&a.times).then_with(|| a.a.cmp(&b.a)));
    out
}
