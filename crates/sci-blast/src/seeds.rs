use crate::stream::{key, Operation, View};
use crate::Config;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const POSTINGS_LIMIT: usize = 128;
const INTRA_LIMIT: usize = 32;
const MAX_HITS: usize = 20_000;
pub(crate) const MAX_CHAINS: usize = 64;
pub(crate) const MAX_EXTENSIONS: usize = 16;
const WINDOW_BLOCK: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchStats {
    pub cells: usize,
    pub truncated: bool,
    pub wl_neighbor_overflows: usize,
    pub saturated_keys: usize,
    pub filtered_seeds: usize,
    pub rescued_seeds: usize,
    pub hits: usize,
    pub hits_truncated: bool,
    pub extensions_truncated: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SeedKey {
    Sequence([u8; 32]),
    Strobe([u8; 32]),
    Sync([u8; 32]),
    Motif(usize, [u8; 32]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Posting {
    function: usize,
    ordinal: usize,
    width: usize,
    noisy: bool,
}

type Postings = BTreeMap<SeedKey, Vec<Posting>>;

#[derive(Debug)]
pub(crate) struct Chain {
    pub left: usize,
    pub right: usize,
    pub weight: i64,
    pub anchors: Vec<(usize, usize, usize)>,
}

pub(crate) struct Vote {
    pub left: usize,
    pub right: usize,
    pub pairs: Vec<(usize, usize)>,
}

fn symbol(op: &Operation, base: u16) -> (&str, &[crate::OperandClass], i32, u8) {
    (
        &op.opcode,
        &op.operands,
        i32::from(op.depth) - i32::from(base),
        op.boundaries,
    )
}

pub(crate) fn noise(ops: &[Operation], ordinal: usize) -> bool {
    let neighborhood = &ops[ordinal.saturating_sub(12)..(ordinal + 12).min(ops.len())];
    if neighborhood.len() < 8 {
        return false;
    }
    let mut opcodes = BTreeMap::<_, u32>::new();
    let mut triples = BTreeMap::<_, u32>::new();
    for op in neighborhood {
        *opcodes.entry(&op.opcode).or_default() += 1;
    }
    for triplet in neighborhood.windows(3) {
        let letters = [&triplet[0].opcode, &triplet[1].opcode, &triplet[2].opcode];
        *triples.entry(letters).or_default() += 1;
    }
    let entropy: f64 = opcodes
        .values()
        .map(|&count| {
            let probability = f64::from(count) / neighborhood.len() as f64;
            -probability * probability.log2()
        })
        .sum();
    let dust: u32 = triples.values().map(|&count| count * (count - 1) / 2).sum();
    entropy < 1.5 || dust > 2 * (neighborhood.len() as u32 - 3)
}

fn minimizers(keys: &[[u8; 32]], window: usize) -> Vec<usize> {
    let mut selected = Vec::new();
    let mut queue: VecDeque<usize> = VecDeque::new();
    let window = window.min(keys.len());
    for (index, key) in keys.iter().enumerate() {
        while queue.back().is_some_and(|&other| keys[other] >= *key) {
            queue.pop_back();
        }
        queue.push_back(index);
        let begin = (index + 1).saturating_sub(window);
        while queue.front().is_some_and(|&other| other < begin) {
            queue.pop_front();
        }
        if index + 1 >= window && selected.last() != queue.front() {
            selected.push(queue[0]);
        }
    }
    selected
}

struct Bucket {
    idf: i64,
    cross_function: Vec<Posting>,
    per_function: Vec<Vec<Posting>>,
}

pub(crate) struct Index {
    keys: BTreeMap<SeedKey, Bucket>,
    pub stats: SearchStats,
}

impl Index {
    pub fn new(views: &[View<'_>], config: &Config) -> Self {
        let mut stats = SearchStats::default();
        let (keys, frequencies) = collect(views, config, &mut stats);
        let keys = keys
            .into_iter()
            .map(|(key, postings)| {
                let frequency = frequencies[&key];
                let idf = ((1.0 + ((1 + views.len()) as f64 / (1 + frequency) as f64).ln())
                    * 1000.0)
                    .round() as i64;
                let cross_function = sample(&postings, POSTINGS_LIMIT).collect();
                let groups = postings.chunk_by(|a, b| a.function == b.function);
                stats.saturated_keys += usize::from(
                    postings.len() > POSTINGS_LIMIT
                        || groups.clone().any(|group| group.len() > INTRA_LIMIT + 1),
                );
                // An anchor has access to at most 32 other postings from its
                // function. Store those separately from the corpus-wide sample.
                let per_function = groups
                    .map(|group| sample(group, INTRA_LIMIT + 1).collect())
                    .collect();
                (
                    key,
                    Bucket {
                        idf,
                        cross_function,
                        per_function,
                    },
                )
            })
            .collect();
        Self { keys, stats }
    }
}

fn collect(
    views: &[View<'_>],
    config: &Config,
    stats: &mut SearchStats,
) -> (Postings, BTreeMap<SeedKey, usize>) {
    let mut all = Postings::new();
    let mut masks = config.masks.clone();
    masks.sort_unstable();
    masks.dedup();
    for (function, view) in views.iter().enumerate() {
        let ops = &view.stream.operations;
        let noisy: Vec<_> = (0..ops.len()).map(|i| noise(ops, i)).collect();
        if let Some(profile) = config.v2 {
            for (seed, ordinal, width) in extra_seeds(ops, profile) {
                all.entry(seed).or_default().push(Posting {
                    function,
                    ordinal,
                    width,
                    noisy: noisy[ordinal],
                });
            }
        }
        for mask in &masks {
            let positions: Vec<_> = mask
                .bytes()
                .enumerate()
                .filter_map(|(i, bit)| (bit == b'1').then_some(i))
                .collect();
            let keys: Vec<_> = ops
                .windows(mask.len())
                .map(|slice| {
                    let symbols: Vec<_> = positions
                        .iter()
                        .map(|&i| symbol(&slice[i], slice[0].depth))
                        .collect();
                    key(&("spaced", mask, symbols))
                })
                .collect();
            for ordinal in minimizers(&keys, config.winnowing_window) {
                all.entry(SeedKey::Sequence(keys[ordinal]))
                    .or_default()
                    .push(Posting {
                        function,
                        ordinal,
                        width: mask.len(),
                        noisy: noisy[ordinal],
                    });
            }
        }
        for (ordinal, op) in ops.iter().enumerate() {
            if op.real_span().is_none() {
                continue;
            }
            for (round, motif) in [op.wl1, op.wl2].into_iter().enumerate() {
                if let Some(motif) = motif {
                    all.entry(SeedKey::Motif(round, motif))
                        .or_default()
                        .push(Posting {
                            function,
                            ordinal,
                            width: 1,
                            noisy: noisy[ordinal],
                        });
                }
            }
        }
    }
    let mut df = BTreeMap::new();
    let mut rescue = BTreeMap::<_, (usize, SeedKey, Posting)>::new();
    for (key, postings) in &mut all {
        postings.sort_unstable();
        postings.dedup();
        let frequency = postings.chunk_by(|a, b| a.function == b.function).count();
        df.insert(*key, frequency);
        if views.len() >= 50 && frequency > views.len() / 10 {
            stats.filtered_seeds += postings.len();
            postings.clear();
            continue;
        }
        for &posting in postings.iter().filter(|posting| posting.noisy) {
            let block = (
                posting.function,
                posting.ordinal / WINDOW_BLOCK,
                matches!(key, SeedKey::Motif(..)),
            );
            let candidate = (frequency, *key, posting);
            rescue
                .entry(block)
                .and_modify(|saved| *saved = (*saved).min(candidate))
                .or_insert(candidate);
        }
        let before = postings.len();
        postings.retain(|posting| !posting.noisy);
        stats.filtered_seeds += before - postings.len();
    }
    for (_, key, posting) in rescue.into_values() {
        // A rescued key retains matching endpoints that survived their own
        // block's selection. Repetitive motifs cannot flood the primary path.
        all.entry(key).or_default().push(posting);
        stats.rescued_seeds += 1;
    }
    all.retain(|_, postings| {
        postings.sort_unstable();
        postings.dedup();
        !postings.is_empty()
    });
    (all, df)
}

fn sample(postings: &[Posting], limit: usize) -> impl Iterator<Item = Posting> + '_ {
    let count = postings.len().min(limit);
    (0..count).map(move |i| {
        if count <= 1 {
            postings[0]
        } else {
            postings[i * (postings.len() - 1) / (count - 1)]
        }
    })
}

fn verify_sequence(
    a: &View<'_>,
    left: Posting,
    b: &View<'_>,
    right: Posting,
    hash: [u8; 32],
    config: &Config,
) -> bool {
    if left.width != right.width {
        return false;
    }
    let lhs = &a.stream.operations[left.ordinal..left.ordinal + left.width];
    let rhs = &b.stream.operations[right.ordinal..right.ordinal + right.width];
    config
        .masks
        .iter()
        .filter(|mask| mask.len() == left.width)
        .any(|mask| {
            let positions: Vec<_> = mask
                .bytes()
                .enumerate()
                .filter_map(|(i, bit)| (bit == b'1').then_some(i))
                .collect();
            let symbols: Vec<_> = positions
                .iter()
                .map(|&i| symbol(&lhs[i], lhs[0].depth))
                .collect();
            key(&("spaced", mask, &symbols)) == hash
                && positions
                    .iter()
                    .zip(symbols)
                    .all(|(&i, left)| left == symbol(&rhs[i], rhs[0].depth))
        })
}

type Anchors = BTreeMap<(usize, usize), BTreeMap<(usize, usize), (i64, usize)>>;
type Votes = BTreeMap<(usize, usize, (u32, usize), (u32, usize)), BTreeSet<(usize, usize)>>;

pub(crate) fn candidates(
    views: &[View<'_>],
    index: &Index,
    config: &Config,
    stats: &mut SearchStats,
) -> (Vec<Chain>, Vec<Vote>) {
    let mut anchors = Anchors::new();
    let mut votes = Votes::new();
    let fusion = config
        .v2
        .is_some_and(|p| p.randstrobes || p.open || p.closed);
    let mut ranks = [
        BTreeMap::new(),
        BTreeMap::new(),
        BTreeMap::new(),
        BTreeMap::new(),
    ];
    'keys: for (&key, bucket) in &index.keys {
        let limit = if !matches!(key, SeedKey::Motif(..)) {
            MAX_HITS * 4 / 5
        } else {
            MAX_HITS
        };
        for group in &bucket.per_function {
            for &left in group {
                let same = group.partition_point(|right| right.ordinal <= left.ordinal);
                let reserved = group.len() - same;
                let other = bucket
                    .cross_function
                    .partition_point(|right| right.function <= left.function);
                let right_postings = group[same..].iter().copied().chain(sample(
                    &bucket.cross_function[other..],
                    POSTINGS_LIMIT - reserved,
                ));
                for right in right_postings {
                    if stats.hits == limit {
                        stats.hits_truncated = true;
                        if limit == MAX_HITS {
                            break 'keys;
                        }
                        continue 'keys;
                    }
                    let (a, b) = (&views[left.function], &views[right.function]);
                    let pair = (left.function, right.function);
                    let point = (left.ordinal, right.ordinal);
                    match key {
                        SeedKey::Sequence(hash)
                            if verify_sequence(a, left, b, right, hash, config) =>
                        {
                            let weight = if left.noisy || right.noisy {
                                bucket.idf / 4
                            } else {
                                bucket.idf
                            };
                            let entry = anchors.entry(pair).or_default().entry(point).or_default();
                            *entry = (*entry).max((weight, left.width));
                        }
                        SeedKey::Strobe(_)
                            if same_arm(a, point.0, b, point.1, 4)
                                && same_arm(
                                    a,
                                    point.0 + left.width,
                                    b,
                                    point.1 + right.width,
                                    4,
                                ) =>
                        {
                            let other = (point.0 + left.width, point.1 + right.width);
                            for anchor in [point, other] {
                                if pair.0 != pair.1 || anchor.0 < anchor.1 {
                                    anchors
                                        .entry(pair)
                                        .or_default()
                                        .entry(anchor)
                                        .or_insert((bucket.idf, 4));
                                }
                            }
                        }
                        SeedKey::Sync(_) if same_arm(a, point.0, b, point.1, 9) => {
                            anchors
                                .entry(pair)
                                .or_default()
                                .entry(point)
                                .or_insert((bucket.idf, 9));
                        }
                        SeedKey::Motif(round, _)
                            if a.verified_motif(left.ordinal, b, right.ordinal, round) =>
                        {
                            let left_op = &a.stream.operations[left.ordinal];
                            let right_op = &b.stream.operations[right.ordinal];
                            let blocks = (
                                pair.0,
                                pair.1,
                                (left_op.block, left.ordinal / WINDOW_BLOCK),
                                (right_op.block, right.ordinal / WINDOW_BLOCK),
                            );
                            votes.entry(blocks).or_default().insert(point);
                        }
                        _ => continue,
                    }
                    if fusion {
                        let lane = match key {
                            SeedKey::Sequence(_) => 0,
                            SeedKey::Strobe(_) => 1,
                            SeedKey::Sync(_) => 2,
                            SeedKey::Motif(..) => 3,
                        };
                        *ranks[lane].entry(pair).or_insert(0i64) += bucket.idf;
                    }
                    stats.hits += 1;
                }
            }
        }
    }
    let mut chains = chain(anchors);
    chains.sort_by(|a, b| {
        (Reverse(a.weight), a.left, a.right, &a.anchors).cmp(&(
            Reverse(b.weight),
            b.left,
            b.right,
            &b.anchors,
        ))
    });
    let mut proposals = Vec::new();
    for ((left, right, _, _), points) in votes {
        let mut used_left = BTreeSet::new();
        let mut used_right = BTreeSet::new();
        let pairs: Vec<_> = points
            .into_iter()
            .filter(|&(i, j)| {
                if used_left.contains(&i) || used_right.contains(&j) {
                    return false;
                }
                used_left.insert(i);
                used_right.insert(j);
                true
            })
            .collect();
        if pairs.len() >= 3 {
            proposals.push(Vote { left, right, pairs });
        }
    }
    proposals.sort_by(|a, b| {
        (Reverse(a.pairs.len()), a.left, a.right, &a.pairs).cmp(&(
            Reverse(b.pairs.len()),
            b.left,
            b.right,
            &b.pairs,
        ))
    });
    if fusion {
        let mut scores = BTreeMap::new();
        for lane in ranks {
            let mut list = lane.into_iter().collect::<Vec<_>>();
            list.sort_by_key(|&(pair, score)| (Reverse(score), pair));
            for (i, (pair, _)) in list.into_iter().enumerate() {
                *scores.entry(pair).or_insert(0.0_f64) += 1. / (61 + i) as f64;
            }
        }
        chains.sort_by(|a, b| scores[&(b.left, b.right)].total_cmp(&scores[&(a.left, a.right)]));
        proposals.sort_by(|a, b| scores[&(b.left, b.right)].total_cmp(&scores[&(a.left, a.right)]));
    }
    (chains, proposals)
}

fn chain(anchors: Anchors) -> Vec<Chain> {
    let mut chains = Vec::new();
    for ((left, right), anchors) in anchors {
        let points: Vec<_> = anchors.into_iter().collect();
        let mut lanes = BTreeMap::<i64, Vec<usize>>::new();
        let mut weights = vec![0; points.len()];
        let mut previous = vec![None; points.len()];
        let mut used = vec![false; points.len()];
        for (index, &((i, j), (weight, _))) in points.iter().enumerate() {
            let diagonal = j as i64 - i as i64;
            let mut best = (0, None);
            let mut candidates: Vec<_> = lanes
                .range(diagonal - 4..=diagonal + 4)
                .flat_map(|(_, lane)| lane.iter().rev().take(32).copied())
                .collect();
            candidates.sort_unstable_by_key(|&index| Reverse(index));
            for prior in candidates
                .into_iter()
                .filter(|&k| {
                    let (a, b) = points[k].0;
                    a < i && b < j && i - a <= 64 && j - b <= 64
                })
                .take(32)
            {
                let (a, b) = points[prior].0;
                let drift = (diagonal - (b as i64 - a as i64)).abs();
                let score = weights[prior] - 200 * drift - 20 * (i - a + j - b) as i64;
                if score > best.0 {
                    best = (score, Some(prior));
                }
            }
            weights[index] = best.0 + weight;
            previous[index] = best.1;
            if let Some(prior) = best.1 {
                used[prior] = true;
            }
            lanes.entry(diagonal).or_default().push(index);
        }
        for (last, &used) in used.iter().enumerate() {
            if used {
                continue;
            }
            let mut anchors = Vec::new();
            let mut next = Some(last);
            while let Some(index) = next {
                let ((i, j), (_, width)) = points[index];
                anchors.push((i, j, width));
                next = previous[index];
            }
            // A single verified spaced seed is also useful for short fragments.
            anchors.reverse();
            chains.push(Chain {
                left,
                right,
                weight: weights[last],
                anchors,
            });
        }
    }
    chains
}

/// A strobe's second ordinal is deliberately absent from the key. An
/// insertion between the two arms must not change the matching symbols.
fn extra_seeds(ops: &[Operation], profile: crate::ProfileV2) -> Vec<(SeedKey, usize, usize)> {
    let mut seeds = Vec::new();
    let symbols = |i: usize, n: usize| {
        ops[i..i + n]
            .iter()
            .map(|op| symbol(op, ops[i].depth))
            .collect::<Vec<_>>()
    };
    if profile.randstrobes {
        let hashes: Vec<_> = ops
            .windows(4)
            .enumerate()
            .map(|(i, _)| key(&symbols(i, 4)))
            .collect();
        for (i, a) in hashes.iter().enumerate() {
            if let Some(j) =
                (i + 6..(i + 25).min(hashes.len())).min_by_key(|&j| key(&(a, hashes[j])))
            {
                seeds.push((SeedKey::Strobe(key(&(a, hashes[j]))), i, j - i));
            }
        }
    }
    if profile.open || profile.closed {
        let hashes: Vec<_> = ops
            .windows(3)
            .enumerate()
            .map(|(i, _)| key(&symbols(i, 3)))
            .collect();
        for (i, window) in hashes.windows(7).enumerate() {
            let pos = (0..7).min_by_key(|&k| window[k]).unwrap();
            if (profile.open && pos == 3) || (profile.closed && matches!(pos, 0 | 6)) {
                seeds.push((SeedKey::Sync(key(&symbols(i, 9))), i, 9));
            }
        }
    }
    seeds
}

fn same_arm(a: &View<'_>, i: usize, b: &View<'_>, j: usize, n: usize) -> bool {
    let (a, b) = (&a.stream.operations, &b.stream.operations);
    (0..n).all(|k| symbol(&a[i + k], a[i].depth) == symbol(&b[j + k], b[j].depth))
}
#[cfg(test)]
mod tests {
    use super::minimizers;

    #[test]
    fn winnowing_selects_the_rightmost_minimum_once_per_position() {
        let hashes = [4, 1, 1, 3, 5, 2, 2, 1].map(|value| [value; 32]);
        assert_eq!(minimizers(&hashes, 4), [2, 6, 7]);
        assert_eq!(minimizers(&hashes[..3], 4), [2]);
        assert!(minimizers(&[], 4).is_empty());
    }
}
