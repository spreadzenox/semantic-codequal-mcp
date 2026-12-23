use crate::stream::{OpcodeFamily, View};
use std::ops::Range;

pub const GAP_OPEN: i32 = 5;
pub const GAP_EXTEND: i32 = 1;
pub const X_DROP: i32 = 12;
const NEG: i32 = i32::MIN / 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Pair,
    LeftOnly,
    RightOnly,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Run {
    pub step: Step,
    pub len: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Alignment {
    pub left: Range<usize>,
    pub right: Range<usize>,
    pub score: i32,
    pub path: Vec<Run>,
    pub truncated: bool,
}

impl Alignment {
    pub(crate) fn transpose(mut self) -> Self {
        std::mem::swap(&mut self.left, &mut self.right);
        for run in &mut self.path {
            run.step = match run.step {
                Step::LeftOnly => Step::RightOnly,
                Step::RightOnly => Step::LeftOnly,
                Step::Pair => Step::Pair,
            };
        }
        self
    }

    pub(crate) fn covers_anchor(&self, anchors: &[(usize, usize, usize)]) -> bool {
        let (mut i, mut j) = (self.left.start, self.right.start);
        for run in &self.path {
            if run.step == Step::Pair
                && anchors
                    .iter()
                    .any(|&(a, b, _)| a >= i && b >= j && a - i == b - j && a - i < run.len)
            {
                return true;
            }
            if run.step != Step::RightOnly {
                i += run.len;
            }
            if run.step != Step::LeftOnly {
                j += run.len;
            }
        }
        false
    }
}

pub fn substitution_v1(a: (&str, OpcodeFamily), b: (&str, OpcodeFamily)) -> i32 {
    if a.0 == b.0 {
        3
    } else if a.1 == b.1 {
        1
    } else {
        -3
    }
}

pub(crate) struct Pair<'a, 'ir> {
    pub left: &'a View<'ir>,
    pub right: &'a View<'ir>,
    pub intra: bool,
}

impl Pair<'_, '_> {
    fn allowed(&self, i: usize, j: usize) -> bool {
        !self.intra || i < j
    }

    fn score(&self, i: usize, j: usize) -> i32 {
        let a = &self.left.stream.operations[i];
        let b = &self.right.stream.operations[j];
        substitution_v1((&a.opcode, a.family), (&b.opcode, b.family))
            - i32::from(a.boundaries != b.boundaries)
            + i32::from(self.left.verified_motif(i, self.right, j, 0))
    }

    pub fn seeded(
        &self,
        anchors: &[(usize, usize, usize)],
        adaptive: bool,
        budget: &mut Budget,
    ) -> Option<Alignment> {
        let middle = anchors.len() / 2;
        let mut diagonals: Vec<_> = anchors
            .iter()
            .map(|&(i, j, _)| j as i64 - i as i64)
            .collect();
        diagonals.sort_unstable();
        let diagonal = diagonals[middle];
        let (i, j, len) = anchors[middle];
        let (start_i, start_j) = self.x_drop(i, j, false);
        let (end_i, end_j) = self.x_drop(i + len, j + len, true);
        let envelope = Rect {
            left: start_i.min(anchors[0].0)..end_i.max(anchors.last()?.0 + anchors.last()?.2),
            right: start_j.min(anchors[0].1)..end_j.max(anchors.last()?.1 + anchors.last()?.2),
        };
        let mut best = None;
        for band in [8, 16, 32, 64].into_iter().skip(usize::from(!adaptive)) {
            let rect = envelope.padded(band * 2, self.left.insts.len(), self.right.insts.len());
            let (current, edge) = smith_waterman(
                self,
                &rect,
                Some((diagonal, band, adaptive.then_some(i + len))),
                budget,
            );
            keep_best(
                &mut best,
                current.filter(|alignment| alignment.covers_anchor(anchors)),
            );
            if !edge || budget.truncated {
                break;
            }
        }
        if let Some(alignment) = &mut best {
            alignment.truncated |= budget.truncated;
        }
        best
    }

    pub fn compare(&self, rect: &Rect, budget: &mut Budget) -> Option<Alignment> {
        if rect.left.is_empty() || rect.right.is_empty() {
            return None;
        }
        if rect.left.len().saturating_mul(rect.right.len()) <= budget.remaining() {
            return smith_waterman(self, rect, None, budget).0;
        }
        let mut best = None;
        // A small explicit budget still yields a deterministic partial result.
        for i in (rect.left.clone()).step_by(192) {
            for j in (rect.right.start.max(if self.intra { i + 1 } else { 0 })..rect.right.end)
                .step_by(192)
            {
                let tile = Rect {
                    left: i..(i + 256).min(rect.left.end),
                    right: j..(j + 256).min(rect.right.end),
                };
                keep_best(&mut best, smith_waterman(self, &tile, None, budget).0);
                if budget.truncated {
                    if let Some(alignment) = &mut best {
                        alignment.truncated = true;
                    }
                    return best;
                }
            }
        }
        best
    }

    fn x_drop(&self, mut i: usize, mut j: usize, forward: bool) -> (usize, usize) {
        let mut best = (0, i, j);
        let mut score = 0i64;
        loop {
            let (a, b) = if forward {
                (i, j)
            } else {
                if i == 0 || j == 0 {
                    break;
                }
                (i - 1, j - 1)
            };
            if a >= self.left.insts.len() || b >= self.right.insts.len() || !self.allowed(a, b) {
                break;
            }
            score += i64::from(self.score(a, b));
            (i, j) = if forward { (a + 1, b + 1) } else { (a, b) };
            if score >= best.0 {
                best = (score, i, j);
            }
            if best.0 - score > i64::from(X_DROP) {
                break;
            }
        }
        (best.1, best.2)
    }
}

fn keep_best(best: &mut Option<Alignment>, current: Option<Alignment>) {
    if let Some(current) = current {
        if best.as_ref().is_none_or(|best| current.score > best.score) {
            *best = Some(current);
        }
    }
}

#[derive(Clone)]
pub(crate) struct Rect {
    pub left: Range<usize>,
    pub right: Range<usize>,
}

impl Rect {
    fn padded(&self, pad: usize, left: usize, right: usize) -> Self {
        Self {
            left: self.left.start.saturating_sub(pad)..self.left.end.saturating_add(pad).min(left),
            right: self.right.start.saturating_sub(pad)
                ..self.right.end.saturating_add(pad).min(right),
        }
    }
}

pub(crate) struct Budget {
    pub limit: usize,
    pub used: usize,
    pub truncated: bool,
}

impl Budget {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            used: 0,
            truncated: false,
        }
    }

    fn remaining(&self) -> usize {
        self.limit - self.used
    }

    fn charge(&mut self) -> bool {
        if self.used == self.limit {
            self.truncated = true;
            false
        } else {
            self.used += 1;
            true
        }
    }
}

#[derive(Default)]
struct Row<T> {
    start: usize,
    cells: Vec<T>,
}

impl<T> Row<T> {
    fn get(&self, j: usize) -> Option<&T> {
        self.cells.get(j.checked_sub(self.start)?)
    }
}

#[derive(Clone, Copy)]
struct Scores {
    local: i32,
    vertical: i32,
}

impl Default for Scores {
    fn default() -> Self {
        Self {
            local: 0,
            vertical: NEG,
        }
    }
}

fn smith_waterman(
    pair: &Pair<'_, '_>,
    rect: &Rect,
    band: Option<(i64, usize, Option<usize>)>,
    budget: &mut Budget,
) -> (Option<Alignment>, bool) {
    let mut trace: Vec<Row<u8>> = Vec::new();
    let mut prev = Row::<Scores>::default();
    let mut best = (0, 0, 0);
    for i in rect.left.clone() {
        let (mut begin, mut end) = (rect.right.start, rect.right.end);
        if let Some((diagonal, width, _)) = band {
            let center = i as i64 + diagonal;
            begin = begin.max((center - width as i64).max(0) as usize);
            end = end.min((center + width as i64 + 1).max(0) as usize);
        }
        if pair.intra {
            begin = begin.max(i + 1);
        }
        let mut row = Row {
            start: begin,
            cells: Vec::new(),
        };
        let mut directions = Row {
            start: begin,
            cells: Vec::new(),
        };
        let mut horizontal = NEG;
        for j in begin..end {
            if !budget.charge() {
                break;
            }
            let up = prev.get(j).copied().unwrap_or_default();
            let diagonal = j
                .checked_sub(1)
                .and_then(|j| prev.get(j))
                .map_or(0, |cell| cell.local);
            let vertical_extend = up.vertical - GAP_EXTEND >= up.local - GAP_OPEN;
            let vertical = (up.vertical - GAP_EXTEND).max(up.local - GAP_OPEN);
            let left_local = row.cells.last().map_or(0, |cell: &Scores| cell.local);
            let horizontal_extend = horizontal - GAP_EXTEND >= left_local - GAP_OPEN;
            horizontal = (horizontal - GAP_EXTEND).max(left_local - GAP_OPEN);
            let matched = diagonal.saturating_add(pair.score(i, j));
            let local = 0.max(matched).max(vertical).max(horizontal);
            let predecessor = if local == 0 {
                0
            } else if local == matched {
                1
            } else if local == vertical {
                2
            } else {
                3
            };
            directions.cells.push(
                predecessor | (u8::from(vertical_extend) << 2) | (u8::from(horizontal_extend) << 3),
            );
            row.cells.push(Scores { local, vertical });
            if local > best.0 {
                best = (local, i + 1, j + 1);
            }
        }
        trace.push(directions);
        if band.is_some_and(|(_, _, anchor)| anchor.is_some_and(|end| i >= end))
            && row.cells.iter().map(|cell| cell.local).max().unwrap_or(0) < best.0 - X_DROP
        {
            break;
        }
        prev = row;
        if budget.truncated {
            break;
        }
    }
    if best.0 == 0 {
        return (None, false);
    }
    let (mut i, mut j) = (best.1, best.2);
    let mut state = 0;
    let mut edge = false;
    let mut path: Vec<Run> = Vec::new();
    while i > rect.left.start && j > rect.right.start {
        let row = &trace[i - 1 - rect.left.start];
        let Some(&direction) = row.get(j - 1) else {
            break;
        };
        let step = if state == 0 { direction & 3 } else { state };
        if step == 0 {
            break;
        }
        if let Some((diagonal, width, _)) = band {
            edge |= (j as i64 - i as i64 - diagonal).unsigned_abs() == width as u64;
            edge |= (i == rect.left.start + 1 && rect.left.start != 0)
                || (j == rect.right.start + 1 && rect.right.start != 0)
                || (i == rect.left.end && rect.left.end != pair.left.insts.len())
                || (j == rect.right.end && rect.right.end != pair.right.insts.len());
        }
        let operation = match step {
            1 => {
                i -= 1;
                j -= 1;
                state = 0;
                Step::Pair
            }
            2 => {
                i -= 1;
                state = if direction & 4 != 0 { 2 } else { 0 };
                Step::LeftOnly
            }
            _ => {
                j -= 1;
                state = if direction & 8 != 0 { 3 } else { 0 };
                Step::RightOnly
            }
        };
        match path.last_mut() {
            Some(last) if last.step == operation => last.len += 1,
            _ => path.push(Run {
                step: operation,
                len: 1,
            }),
        }
    }
    path.reverse();
    (
        Some(Alignment {
            left: i..best.1,
            right: j..best.2,
            score: best.0,
            path,
            truncated: budget.truncated,
        }),
        edge,
    )
}
