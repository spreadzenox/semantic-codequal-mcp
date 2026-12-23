//! Maximal repeats represented as suffix array intervals.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Repeat {
    /// Inclusive lower bound.
    pub sa_lo: usize,
    /// Exclusive upper bound.
    pub sa_hi: usize,
    pub len: usize,
}

/// Stable byte radix sort, assigning ranks starting at one (zero is EOF).
fn dense(tokens: &[u32]) -> Vec<usize> {
    let mut order: Vec<_> = (0..tokens.len()).collect();
    let mut tmp = vec![0; order.len()];
    for shift in [0, 8, 16, 24] {
        let digit = |i: usize| ((tokens[i] >> shift) & 255) as usize;
        let mut offsets = [0; 256];
        for &i in &order {
            offsets[digit(i)] += 1;
        }
        let mut sum = 0;
        for offset in &mut offsets {
            let count = *offset;
            *offset = sum;
            sum += count;
        }
        for &i in &order {
            let next = &mut offsets[digit(i)];
            tmp[*next] = i;
            *next += 1;
        }
        std::mem::swap(&mut order, &mut tmp);
    }
    let mut last = None;
    let mut rank = 0;
    for i in order {
        if last != Some(tokens[i]) {
            rank += 1;
            last = Some(tokens[i]);
        }
        tmp[i] = rank;
    }
    tmp
}

/// Recode the input so even u32::MAX is safe. Each stream ends in a
/// distinct symbol smaller than every ordinary token.
pub fn concat_streams_with_sentinels(streams: &[&[u32]]) -> Vec<u32> {
    let flat: Vec<_> = streams.iter().flat_map(|s| s.iter().copied()).collect();
    let mut ranks = dense(&flat).into_iter();
    let mut result = Vec::with_capacity(flat.len() + streams.len());
    for (i, s) in streams.iter().enumerate() {
        result.extend(
            ranks
                .by_ref()
                .take(s.len())
                .map(|r| u32::try_from(r - 1 + streams.len()).expect("alphabet exceeds u32")),
        );
        result.push(u32::try_from(i).expect("too many streams"));
    }
    result
}

// The last symbol is uniquely smallest. LMS substrings include the
// following LMS position, so comparing adjacent ones costs O(n) in total.
fn sais(s: &[usize]) -> Vec<usize> {
    let n = s.len();
    if n == 1 {
        return vec![0];
    }
    let mut small = vec![true; n];
    for i in (0..n - 1).rev() {
        small[i] = s[i] < s[i + 1] || s[i] == s[i + 1] && small[i + 1];
    }
    let lms = |i: usize| i > 0 && small[i] && !small[i - 1];
    let starts: Vec<_> = (1..n).filter(|&i| lms(i)).collect();
    let mut ends = vec![0; n + 1];
    for &c in s {
        ends[c + 1] += 1;
    }
    for i in 1..=n {
        ends[i] += ends[i - 1];
    }
    let induce = |seeds: &[usize]| {
        let mut sa = vec![n; n];
        let mut tail = ends[1..].to_vec();
        for &i in seeds.iter().rev() {
            tail[s[i]] -= 1;
            sa[tail[s[i]]] = i;
        }
        let mut head = ends.clone();
        for k in 0..n {
            let i = sa[k];
            if i > 0 && i < n && !small[i - 1] {
                let p = &mut head[s[i - 1]];
                sa[*p] = i - 1;
                *p += 1;
            }
        }
        tail.copy_from_slice(&ends[1..]);
        for k in (0..n).rev() {
            let i = sa[k];
            if i > 0 && i < n && small[i - 1] {
                let p = &mut tail[s[i - 1]];
                *p -= 1;
                sa[*p] = i - 1;
            }
        }
        sa
    };
    let sa = induce(&starts);
    let sorted: Vec<_> = sa.into_iter().filter(|&i| lms(i)).collect();
    let mut names = vec![0; n];
    let mut name = 0;
    for w in sorted.windows(2) {
        let (a, b) = (w[0], w[1]);
        for d in 0.. {
            if s[a + d] != s[b + d] || small[a + d] != small[b + d] {
                name += 1;
                break;
            }
            if d > 0 && lms(a + d) {
                break;
            }
        }
        names[b] = name;
    }
    if name + 1 == starts.len() {
        return induce(&sorted);
    }
    let reduced: Vec<_> = starts.iter().map(|&i| names[i]).collect();
    let ordered: Vec<_> = sais(&reduced).into_iter().map(|i| starts[i]).collect();
    induce(&ordered)
}

pub fn suffix_array(tokens: &[u32]) -> Vec<usize> {
    let mut s = dense(tokens);
    s.push(0);
    sais(&s)[1..].to_vec()
}

struct Index {
    sa: Vec<usize>,
    lcp: Vec<usize>,
    changes: Vec<usize>,
}

impl Index {
    fn new(tokens: &[u32]) -> Self {
        let sa = suffix_array(tokens);
        let n = sa.len();
        let mut rank = vec![0; n];
        let mut changes = vec![0; n];
        let prev = |i: usize| i.checked_sub(1).map(|p| tokens[p]);
        for (r, &i) in sa.iter().enumerate() {
            rank[i] = r;
            if r > 0 {
                changes[r] = changes[r - 1] + usize::from(prev(i) != prev(sa[r - 1]));
            }
        }
        let mut lcp = vec![0; n + 1];
        let mut h = 0;
        for (i, r) in rank.into_iter().enumerate() {
            if r == 0 {
                h = 0;
                continue;
            }
            let j = sa[r - 1];
            while i + h < n && j + h < n && tokens[i + h] == tokens[j + h] {
                h += 1;
            }
            lcp[r] = h;
            h = h.saturating_sub(1);
        }
        Self { sa, lcp, changes }
    }

    // Binary merges expose disjoint cross products. Only the last merge
    // of an equal-height run represents the full LCP interval.
    fn visit(&self, min_len: usize, mut emit: impl FnMut(Repeat, usize, bool) -> bool) {
        let mut stack = Vec::<(usize, usize)>::new();
        for hi in 1..self.lcp.len() {
            let mut lo = hi - 1;
            while let Some(&(start, mid)) = stack.last() {
                let len = self.lcp[mid];
                if len > 0 && len >= self.lcp[hi] {
                    stack.pop();
                    lo = start;
                    if len >= min_len
                        && self.changes[lo] != self.changes[hi - 1]
                        && !emit(
                            Repeat {
                                sa_lo: lo,
                                sa_hi: hi,
                                len,
                            },
                            mid,
                            len > self.lcp[hi],
                        )
                    {
                        return;
                    }
                } else {
                    break;
                }
            }
            if self.lcp[hi] > 0 {
                stack.push((lo, hi));
            }
        }
    }
}

pub fn maximal_repeats(tokens: &[u32], min_len: usize) -> Vec<Repeat> {
    let mut out = Vec::new();
    Index::new(tokens).visit(min_len, |r, _, full| {
        if full {
            out.push(r);
        }
        true
    });
    out
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RepeatPairs {
    /// Ordered token offsets (left < right) and maximal common length.
    pub pairs: Vec<(usize, usize, usize)>,
    pub truncated: bool,
}

/// Emit only pairs with distinct left and right contexts. A suffix pair
/// belongs to exactly one binary merge (its LCA). If one child has just
/// one predecessor, iterate that child outside. Thus every outer iteration
/// emits at least one pair, and skipping equal BWT runs costs O(1).
pub fn expand_repeat_pairs(tokens: &[u32], min_len: usize, max_pairs: usize) -> RepeatPairs {
    let idx = Index::new(tokens);
    let mut out = RepeatPairs::default();
    let mut next = vec![tokens.len(); tokens.len()];
    for i in (1..tokens.len()).rev() {
        next[i - 1] = if idx.changes[i] == idx.changes[i - 1] {
            next[i]
        } else {
            i
        };
    }
    let prev = |i: usize| i.checked_sub(1).map(|p| tokens[p]);
    idx.visit(min_len, |r, mid, _| {
        let mut a = r.sa_lo..mid;
        let mut b = mid..r.sa_hi;
        if next[b.start] >= b.end {
            std::mem::swap(&mut a, &mut b);
        }
        for i in a {
            let x = idx.sa[i];
            let mut j = b.start;
            while j < b.end {
                let y = idx.sa[j];
                if prev(x) == prev(y) {
                    j = next[j];
                    continue;
                }
                if out.pairs.len() == max_pairs {
                    out.truncated = true;
                    return false;
                }
                out.pairs.push((x.min(y), x.max(y), r.len));
                j += 1;
            }
        }
        true
    });
    out
}
