//! Standalone Bio-BLAST search configuration and two-hit candidates.

use crate::FunctionStream;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BioConfig {
    pub masks: Vec<Vec<u8>>,
    pub distance: u32,
    pub inverse_q16: u32,
    pub min_repeat: u32,
}

impl Default for BioConfig {
    fn default() -> Self {
        Self {
            masks: vec![
                vec![1, 2],
                vec![2, 1],
                vec![1, 0, 2, 1],
                vec![1, 2, 0, 2, 1],
            ],
            distance: 24,
            inverse_q16: 32768,
            min_repeat: 8,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hit {
    pub left: u32,
    pub right: u32,
    pub i: u32,
    pub j: u32,
    pub weight: u32,
}

/// Distinct starts on one diagonal of the same pair of streams.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BioHitPair {
    pub first: Hit,
    pub second: Hit,
}

use crate::{
    stream::project_span, substitution_v1, Location, Operation, SearchStats, GAP_EXTEND, GAP_OPEN,
    X_DROP,
};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BioSearchOptions {
    pub use_weighted_seeds: bool,
    pub use_two_hit: bool,
    pub use_nul_inverse: bool,
    pub use_maximal_repeats: bool,
    pub inverse_lambda_q16: u32,
    pub cell_budget: usize,
    pub frequent_list_cap: usize,
}
impl Default for BioSearchOptions {
    fn default() -> Self {
        Self::from(&BioConfig::default())
    }
}
impl From<&BioConfig> for BioSearchOptions {
    fn from(c: &BioConfig) -> Self {
        Self {
            use_weighted_seeds: true,
            use_two_hit: true,
            use_nul_inverse: true,
            use_maximal_repeats: true,
            inverse_lambda_q16: c.inverse_q16,
            cell_budget: crate::DEFAULT_CELL_BUDGET,
            frequent_list_cap: 128,
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BioMatch {
    pub left: Location,
    pub right: Location,
    pub raw_score: i32,
    /// None means the reverse pass exhausted its budget.
    pub corrected_score_q16: Option<i64>,
    pub truncated: bool,
}

#[derive(Default, Debug, Clone, Eq, PartialEq)]
pub struct BioSearchResult {
    pub matches: Vec<BioMatch>,
    pub stats: SearchStats,
}

// Normalize W/count to [1,2) in Q63, then extract fractional bits
// by repeated squaring. All intermediate products fit in u128.
fn weight(w: usize, count: usize) -> u32 {
    let integer = (w / count).ilog2();
    let mut x = ((w as u128) << (63 - integer)) / count as u128;
    let mut bits = integer << 16;
    for bit in (0..16).rev() {
        x = (x * x) >> 63;
        if x >= 1 << 64 {
            x >>= 1;
            bits |= 1 << bit;
        }
    }
    bits
}

fn diagonal(h: &Hit) -> (u32, u32, i64) {
    (h.left, h.right, i64::from(h.i) - i64::from(h.j))
}

fn merge(hits: &mut Vec<Hit>) {
    hits.sort_unstable_by_key(|h| (diagonal(h), h.i));
    hits.dedup_by(|b, a| {
        if diagonal(a) == diagonal(b) && a.i == b.i {
            a.weight = a.weight.saturating_add(b.weight);
            true
        } else {
            false
        }
    });
}

fn pairs(hits: &[Hit], distance: u32) -> impl Iterator<Item = BioHitPair> + '_ {
    hits.windows(2).filter_map(move |w| {
        let (first, second) = (w[0], w[1]);
        (diagonal(&first) == diagonal(&second) && (1..=distance).contains(&(second.i - first.i)))
            .then_some(BioHitPair { first, second })
    })
}

const HIT_CAP: usize = 200_000;
fn seed_hits(
    streams: &[&FunctionStream],
    config: &BioConfig,
    opt: &BioSearchOptions,
    stats: &mut SearchStats,
) -> Vec<Hit> {
    let mut order: Vec<_> = (0..streams.len()).collect();
    order.sort_by_key(|&i| stream_key(streams[i]));
    // Compare full token keys. Absolute CFG depth is contextual: identical
    // code can occur after different numbers of branches or exception edges.
    let mut dict = BTreeMap::new();
    let tokens: Vec<Vec<u32>> = streams
        .iter()
        .map(|s| {
            s.operations
                .iter()
                .map(|op| {
                    let next = dict.len() as u32;
                    *dict
                        .entry((
                            &op.opcode,
                            op.operands.iter().map(|&v| v as u8).collect::<Vec<_>>(),
                            op.boundaries,
                        ))
                        .or_insert(next)
                })
                .collect()
        })
        .collect();
    let mut hits = Vec::new();
    for mask in config.masks.iter().collect::<BTreeSet<_>>() {
        if mask.iter().any(|&v| v > 2) || !mask.iter().any(|&v| v != 0) {
            continue;
        }
        let mut postings = BTreeMap::<Vec<(u32, i32)>, (usize, Vec<(u32, u32)>)>::new();
        let mut w = 0;
        for &id in &order {
            for (p, window) in streams[id].operations.windows(mask.len()).enumerate() {
                w += 1;
                let key = mask
                    .iter()
                    .enumerate()
                    .filter_map(|(k, &m)| match m {
                        1 => Some((
                            tokens[id][p + k],
                            i32::from(window[k].depth) - i32::from(window[0].depth),
                        )),
                        2 => Some((window[k].family as u32, 0)),
                        _ => None,
                    })
                    .collect();
                let (count, list) = postings.entry(key).or_default();
                *count += 1;
                if list.len() < opt.frequent_list_cap {
                    list.push((id as u32, p as u32));
                } else {
                    stats.saturated_keys += usize::from(*count == opt.frequent_list_cap + 1);
                    stats.filtered_seeds += 1;
                    stats.hits_truncated = true;
                }
            }
        }
        for (count, list) in postings.into_values() {
            let weight = if opt.use_weighted_seeds {
                weight(w, count)
            } else {
                1 << 16
            };
            'outer: for (k, &(left, i)) in list.iter().enumerate() {
                for &(right, j) in &list[k + 1..] {
                    if hits.len() == HIT_CAP {
                        stats.hits_truncated = true;
                        break 'outer;
                    }
                    hits.push(Hit {
                        left,
                        right,
                        i,
                        j,
                        weight,
                    });
                }
            }
        }
    }
    if opt.use_maximal_repeats {
        let slices: Vec<_> = order.iter().map(|&i| tokens[i].as_slice()).collect();
        let origins: Vec<_> = order
            .iter()
            .flat_map(|&id| (0..=tokens[id].len()).map(move |p| (id as u32, p as u32)))
            .collect();
        let flat = crate::concat_streams_with_sentinels(&slices);
        let repeats =
            crate::expand_repeat_pairs(&flat, config.min_repeat as usize, HIT_CAP - hits.len());
        stats.hits_truncated |= repeats.truncated;
        for (a, b, len) in repeats.pairs {
            let (left, i) = origins[a];
            let (right, j) = origins[b];
            // Two actual starts from a verified exact run, never two
            // votes from different masks at a single start.
            for d in 0..len.min(2) as u32 {
                if hits.len() == HIT_CAP {
                    stats.hits_truncated = true;
                    break;
                }
                hits.push(Hit {
                    left,
                    right,
                    i: i + d,
                    j: j + d,
                    weight: (len as u32).saturating_mul(65536),
                });
            }
        }
    }
    merge(&mut hits);
    stats.hits = hits.len();
    hits
}

fn stream_key(s: &FunctionStream) -> (sci_ir::FileId, sci_ir::FnId) {
    (s.operations.first().map_or(0, |o| o.span.file), s.function)
}

/// Hit left/right fields index the input streams in snapshot order.
pub fn bio_search_skeleton(streams: &[&FunctionStream], config: &BioConfig) -> Vec<BioHitPair> {
    let hits = seed_hits(
        streams,
        config,
        &BioSearchOptions::from(config),
        &mut SearchStats::default(),
    );
    pairs(&hits, config.distance).collect()
}

fn score(a: &Operation, b: &Operation) -> i32 {
    substitution_v1((&a.opcode, a.family), (&b.opcode, b.family))
}

fn charge(stats: &mut SearchStats, limit: usize) -> Option<()> {
    if stats.cells >= limit {
        stats.truncated = true;
        return None;
    }
    stats.cells += 1;
    Some(())
}

fn envelope(
    a: &[Operation],
    b: &[Operation],
    anchor: (usize, usize),
    stats: &mut SearchStats,
    limit: usize,
) -> Option<(Range<usize>, Range<usize>)> {
    let (i, j) = anchor;
    let mut left = i..i + 1;
    let mut right = j..j + 1;
    for forward in [false, true] {
        let mut total = 0;
        let mut peak = 0;
        let steps = if forward {
            (a.len() - i - 1).min(b.len() - j - 1)
        } else {
            i.min(j)
        };
        for d in 1..=steps {
            charge(stats, limit)?;
            let (x, y) = if forward {
                (i + d, j + d)
            } else {
                (i - d, j - d)
            };
            total += score(&a[x], &b[y]);
            if total > peak {
                peak = total;
                if forward {
                    left.end = x + 1;
                    right.end = y + 1;
                } else {
                    left.start = x;
                    right.start = y;
                }
            }
            if peak - total > X_DROP {
                break;
            }
        }
    }
    let pad = |r: Range<usize>, n: usize| r.start.saturating_sub(16)..(r.end + 16).min(n);
    Some((pad(left, a.len()), pad(right, b.len())))
}

#[derive(Default, Clone, Copy)]
struct Cell {
    score: i32,
    start: (usize, usize),
    anchored: bool,
}
impl Cell {
    fn add(mut self, x: i32) -> Self {
        self.score += x;
        self
    }
    fn best(self, other: Self) -> Self {
        if (self.score, self.anchored) >= (other.score, other.anchored) {
            self
        } else {
            other
        }
    }
}

// Carry the traceback origin through the affine recurrences. Forward
// rows are banded around the seed. The reverse control uses full rows.
fn local(
    a: &[Operation],
    b: &[Operation],
    anchor: Option<(usize, usize)>,
    stats: &mut SearchStats,
    limit: usize,
) -> Option<(Range<usize>, Range<usize>, i32)> {
    let mut previous = Vec::<(Cell, Cell)>::new();
    let mut base = 0;
    let mut result = (0..0, 0..0, 0);
    for (i, x) in a.iter().enumerate() {
        let cols = anchor.map_or(0..b.len(), |(p, q)| {
            let center = i as i64 + q as i64 - p as i64;
            (center - 16).max(0) as usize..b.len().min((center + 17).max(0) as usize)
        });
        let above = |j: usize| {
            previous
                .get(j.wrapping_sub(base))
                .copied()
                .unwrap_or_default()
        };
        let mut row = Vec::new();
        let (mut last, mut horizontal) = (Cell::default(), Cell::default());
        for j in cols.clone() {
            charge(stats, limit)?;
            let y = if anchor.is_some() {
                &b[j]
            } else {
                &b[b.len() - 1 - j]
            };
            let (up, gap) = above(j);
            let vertical = up.add(-GAP_OPEN).best(gap.add(-GAP_EXTEND));
            horizontal = last.add(-GAP_OPEN).best(horizontal.add(-GAP_EXTEND));
            let mut diag = above(j.wrapping_sub(1)).0;
            if diag.score == 0 {
                diag = Cell {
                    start: (i, j),
                    ..Cell::default()
                };
            }
            diag.anchored |= anchor == Some((i, j));
            last = diag
                .add(score(x, y))
                .best(horizontal)
                .best(vertical)
                .best(Cell::default());
            if (anchor.is_none() || last.anchored) && last.score > result.2 {
                result = (last.start.0..i + 1, last.start.1..j + 1, last.score);
            }
            row.push((last, vertical));
        }
        base = cols.start;
        previous = row;
    }
    Some(result)
}

fn location(s: &FunctionStream, ordinals: Range<usize>) -> Option<Location> {
    let span = project_span(&s.operations, ordinals.clone())?;
    Some(Location {
        function: s.function,
        segments: vec![span.clone()],
        span,
        ordinals,
    })
}

pub fn bio_search(
    streams: &[&FunctionStream],
    config: &BioConfig,
    opt: &BioSearchOptions,
) -> BioSearchResult {
    let mut result = BioSearchResult::default();
    let stats = &mut result.stats;
    let hits = seed_hits(streams, config, opt, stats);
    let mut anchors = if opt.use_two_hit {
        pairs(&hits, config.distance)
            .map(|p| Hit {
                weight: p.first.weight.saturating_add(p.second.weight),
                ..p.first
            })
            .collect()
    } else {
        hits
    };
    anchors.sort_by_key(|h| {
        (
            Reverse(h.weight),
            stream_key(streams[h.left as usize]),
            h.i,
            stream_key(streams[h.right as usize]),
            h.j,
        )
    });
    let mut seen = BTreeSet::new();
    let mut exact = BTreeSet::new();
    let limit = opt.cell_budget;
    for h in anchors {
        let (i, j) = (h.i as usize, h.j as usize);
        if exact.contains(&(diagonal(&h), i)) {
            continue;
        }
        let (left, right) = (streams[h.left as usize], streams[h.right as usize]);
        let (a, b) = (&left.operations, &right.operations);
        let Some((mut x, mut y)) = envelope(a, b, (i, j), stats, limit) else {
            break;
        };
        // A self match cannot consume one occurrence twice. Split the
        // padded envelope in the gap between the copies, keeping the seed
        // on opposite sides even for a run longer than its period.
        if h.left == h.right && x.end > y.start {
            let split = (y.start + (x.end - y.start) / 2).clamp(i + 1, j);
            x.end = split;
            y.start = split;
        }
        let Some((u, v, raw_score)) = local(
            &a[x.clone()],
            &b[y.clone()],
            Some((i - x.start, j - y.start)),
            stats,
            limit,
        ) else {
            break;
        };
        if raw_score == 0 {
            continue;
        }
        let u = x.start + u.start..x.start + u.end;
        let v = y.start + v.start..y.start + v.end;
        if h.left == h.right && u.end > v.start
            || !seen.insert((h.left, h.right, u.start, u.end, v.start, v.end))
        {
            continue;
        }
        // Every pair on a full-score path is already covered by this
        // ungapped optimum. Avoid charging the same extension per mask.
        if u.len() == v.len() && raw_score as usize == 3 * u.len() {
            exact.extend(u.clone().map(|pos| (diagonal(&h), pos)));
        }
        let (Some(left), Some(right)) = (location(left, u.clone()), location(right, v.clone()))
        else {
            continue;
        };
        let lambda = if opt.use_nul_inverse {
            opt.inverse_lambda_q16.min(65536)
        } else {
            0
        };
        let inverse = if lambda == 0 {
            Some(0)
        } else {
            local(&a[u], &b[v], None, stats, limit).map(|t| t.2)
        };
        result.matches.push(BioMatch {
            left,
            right,
            raw_score,
            corrected_score_q16: inverse
                .map(|s| (i64::from(raw_score) << 16) - i64::from(lambda) * i64::from(s)),
            truncated: stats.truncated || stats.hits_truncated,
        });
        if stats.truncated {
            break;
        }
    }
    stats.extensions_truncated = stats.truncated;
    stats.truncated |= stats.hits_truncated;
    result.matches.sort_by_key(|m| {
        let key = |l: &Location| (l.span.file, l.function, l.ordinals.start);
        (
            Reverse(m.corrected_score_q16),
            Reverse(m.raw_score),
            key(&m.left),
            key(&m.right),
        )
    });
    result
}
impl From<&sci_ir::FunctionIr> for FunctionStream {
    fn from(ir: &sci_ir::FunctionIr) -> Self {
        crate::View::new(ir).stream
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_search_parameters() {
        let config = BioConfig::default();
        assert_eq!(
            config.masks,
            [
                vec![1, 2],
                vec![2, 1],
                vec![1, 0, 2, 1],
                vec![1, 2, 0, 2, 1]
            ]
        );
        assert_eq!(config.distance, 24);
        assert_eq!(config.inverse_q16, 1 << 15);
        assert_eq!(config.min_repeat, 8);
    }

    #[test]
    fn spacing() {
        for (di, dj, expected) in [(0, 0, 0), (1, 1, 1), (24, 24, 1), (25, 25, 0), (2, 1, 0)] {
            let h = Hit {
                left: 0,
                right: 1,
                i: 3,
                j: 9,
                weight: 1,
            };
            let mut hits = vec![
                Hit {
                    i: h.i + di,
                    j: h.j + dj,
                    ..h
                },
                h,
                h,
            ];
            merge(&mut hits);
            assert_eq!(pairs(&hits, 24).count(), expected);
        }
    }

    #[test]
    fn entropy() {
        assert_eq!(weight(1, 1), 0);
        assert_eq!(weight(1024, 2), 9 << 16);
        assert_eq!(weight(3, 2), 38336);
    }

    fn stream(n: usize) -> FunctionStream {
        let m = sci_frontend_py::lower_python("test.py", "def f():\n    x=1\n    return x\n");
        let mut s = crate::View::new(&m.functions[1]).stream;
        let op = s
            .operations
            .iter()
            .find(|o| o.real_span().is_some())
            .unwrap()
            .clone();
        s.operations = vec![op; n];
        s
    }

    #[test]
    fn palindrome_and_budget() {
        for n in [2, 3, 7] {
            let a = stream(n);
            let mut b = a.clone();
            b.function += 1;
            for lambda in [0, 32768, 65536] {
                let opt = BioSearchOptions {
                    use_two_hit: false,
                    inverse_lambda_q16: lambda,
                    ..Default::default()
                };
                let res = bio_search(&[&a, &b], &BioConfig::default(), &opt);
                let m = &res.matches[0];
                assert_eq!(m.raw_score, 3 * n as i32);
                assert_eq!(
                    m.corrected_score_q16,
                    Some(3 * n as i64 * i64::from(65536 - lambda))
                );
            }
        }
        let a = stream(2);
        let mut b = a.clone();
        b.function += 1;
        let opt = BioSearchOptions {
            use_two_hit: false,
            cell_budget: 5,
            ..Default::default()
        };
        let r = bio_search(&[&a, &b], &BioConfig::default(), &opt);
        assert!(r.stats.truncated);
        assert_eq!(r.stats.cells, 5);
        assert!(r.matches[0].truncated);
        assert_eq!(r.matches[0].corrected_score_q16, None);
    }

    #[test]
    fn cap_and_repeat_lane() {
        let a = stream(12);
        let mut b = a.clone();
        b.function += 1;
        let mut opt = BioSearchOptions {
            frequent_list_cap: 1,
            use_maximal_repeats: false,
            ..Default::default()
        };
        let res = bio_search(&[&a, &b], &BioConfig::default(), &opt);
        assert!(res.stats.hits_truncated);
        assert!(res.matches.is_empty());
        opt.use_maximal_repeats = true;
        let r = bio_search(&[&a, &b], &BioConfig::default(), &opt);
        assert!(!r.matches.is_empty());
        assert_eq!(r, bio_search(&[&a, &b], &BioConfig::default(), &opt));
    }
    #[test]
    fn exact_family_and_ignored_slots() {
        let a = stream(4);
        let mut b = a.clone();
        b.function += 1;
        b.operations[1].opcode = "ignored".into();
        b.operations[1].family = crate::OpcodeFamily::Other;
        b.operations[2].opcode = "same-family".into();
        let config = BioConfig {
            masks: vec![vec![1, 0, 2, 1]],
            ..Default::default()
        };
        let opt = BioSearchOptions {
            use_maximal_repeats: false,
            ..Default::default()
        };
        let get =
            |b: &FunctionStream| seed_hits(&[b, &a], &config, &opt, &mut SearchStats::default());
        assert_eq!(
            get(&b),
            [Hit {
                left: 1,
                right: 0,
                i: 0,
                j: 0,
                weight: 0
            }]
        );
        b.operations[0].opcode = "wrong".into();
        assert!(get(&b).is_empty());
    }

    #[test]
    fn direct_and_reverse_use_identical_gaps() {
        let mut a = stream(8);
        for (i, op) in a.operations.iter_mut().enumerate() {
            op.opcode = i.to_string();
        }
        let mut b = a.operations.clone();
        let mut gap = b[3].clone();
        gap.opcode = "insertion".into();
        b.splice(4..4, [gap.clone(), gap]);
        let mut stats = SearchStats::default();
        let direct = local(&a.operations, &b, Some((1, 1)), &mut stats, 1000).unwrap();
        b.reverse();
        let reverse = local(&a.operations, &b, None, &mut stats, 1000).unwrap();
        assert_eq!(direct, reverse);
        assert_eq!(direct, (0..8, 0..10, 24 - GAP_OPEN - GAP_EXTEND));
    }
}
