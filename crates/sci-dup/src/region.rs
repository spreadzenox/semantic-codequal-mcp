//! Every run of statements that appears twice, from one sorted list of all
//! the places where a run may start (suffix array). Linear in the repository:
//! no pair is ever chosen, so none is forgotten.

/// A maximal repeat: `len` symbols at each of `at`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repeat {
    pub len: usize,
    pub at: Vec<u32>,
}

/// Suffix array by doubling, sorting again only what is still tied.
fn suffixes(text: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let n = text.len();
    let mut sa: Vec<u32> = (0..n as u32).collect();
    sa.sort_unstable_by_key(|i| text[*i as usize]);
    // Rank of a suffix: last place of its group.
    let mut rank = vec![0u32; n];
    let mut tied: Vec<(usize, usize)> = Vec::new();
    let mut from = 0;
    while from < n {
        let mut to = from + 1;
        while to < n && text[sa[to] as usize] == text[sa[from] as usize] {
            to += 1;
        }
        for s in &sa[from..to] {
            rank[*s as usize] = to as u32 - 1;
        }
        if to - from > 1 {
            tied.push((from, to));
        }
        from = to;
    }
    let mut step = 1;
    let mut keyed: Vec<(u32, u32)> = Vec::new();
    while !tied.is_empty() && step < n {
        let mut next = Vec::new();
        for (from, to) in tied {
            keyed.clear();
            keyed.extend(sa[from..to].iter().map(|s| {
                // Past the end sorts first.
                let key = rank.get(*s as usize + step).map_or(0, |r| r + 1);
                (key, *s)
            }));
            keyed.sort_unstable();
            for (slot, (_, s)) in sa[from..to].iter_mut().zip(&keyed) {
                *slot = *s;
            }
            let mut a = 0;
            while a < keyed.len() {
                let mut b = a + 1;
                while b < keyed.len() && keyed[b].0 == keyed[a].0 {
                    b += 1;
                }
                for (_, s) in &keyed[a..b] {
                    rank[*s as usize] = (from + b) as u32 - 1;
                }
                if b - a > 1 {
                    next.push((from + a, from + b));
                }
                a = b;
            }
        }
        tied = next;
        step *= 2;
    }
    (sa, rank)
}

/// Suffixes in order, and what each shares with the one just before (Kasai).
pub type Ordered = (Vec<u32>, Vec<u32>);

pub fn ordered(text: &[u32]) -> Ordered {
    let n = text.len();
    let (sa, rank) = suffixes(text);
    let mut lcp = vec![0u32; n + 1];
    let mut h = 0usize;
    for i in 0..n {
        let r = rank[i] as usize;
        if r == 0 {
            h = 0;
            continue;
        }
        let j = sa[r - 1] as usize;
        while i + h < n && j + h < n && text[i + h] == text[j + h] {
            h += 1;
        }
        lcp[r] = h as u32;
        h = h.saturating_sub(1);
    }
    (sa, lcp)
}

/// Each place with the `count` places that go on like it for the longest, and
/// for how long: `each(i, j, length)`, `i < j`.
pub fn neighbours((sa, lcp): &Ordered, count: usize, mut each: impl FnMut(u32, u32, u32)) {
    for (r, i) in sa.iter().enumerate() {
        let mut shared = u32::MAX;
        for (j, l) in sa.iter().zip(lcp).skip(r + 1).take(count) {
            shared = shared.min(*l);
            if shared == 0 {
                break;
            }
            each(*i.min(j), *i.max(j), shared);
        }
    }
}

/// Repeats of at least `least` symbols that cannot grow on either side.
pub fn repeats(text: &[u32], (sa, lcp): &Ordered, least: usize, mut each: impl FnMut(Repeat)) {
    let n = text.len();
    if n < 2 {
        return;
    }
    let mut stack: Vec<(usize, usize)> = Vec::new(); // (length, first place)
    for i in 1..=n {
        let here = lcp[i] as usize;
        let mut from = i - 1;
        while let Some((len, first)) = stack.last().copied() {
            if len <= here {
                break;
            }
            stack.pop();
            from = first;
            let at = &sa[first..i];
            let before = |s: u32| (s > 0).then(|| text[s as usize - 1]);
            let grows = before(at[0]).is_some() && at.iter().all(|s| before(*s) == before(at[0]));
            if !grows {
                let mut at = at.to_vec();
                at.sort_unstable();
                each(Repeat { len, at });
            }
        }
        if here >= least && stack.last().is_none_or(|(len, _)| *len < here) {
            stack.push((here, from));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_a_naive_search_finds() {
        // A small alphabet makes many nested and overlapping repeats.
        let mut x = 12345u32;
        for size in [2usize, 7, 60, 200] {
            let text: Vec<u32> = (0..size)
                .map(|_| {
                    x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    (x >> 16) % 3
                })
                .collect();
            let mut naive = std::collections::BTreeMap::new();
            for a in 0..size {
                for b in a + 1..size {
                    if a > 0 && text[a - 1] == text[b - 1] {
                        continue;
                    }
                    let len = (0..size - b).take_while(|k| text[a + k] == text[b + k]).count();
                    if len >= 3 {
                        naive.insert(text[a..a + len].to_vec(), ());
                    }
                }
            }
            let mut found = std::collections::BTreeMap::new();
            repeats(&text, &ordered(&text), 3, |r| {
                let word = text[r.at[0] as usize..r.at[0] as usize + r.len].to_vec();
                let all: Vec<u32> = (0..=(size - r.len) as u32)
                    .filter(|s| text[*s as usize..*s as usize + r.len] == word[..])
                    .collect();
                assert_eq!(r.at, all);
                assert!(found.insert(word, ()).is_none(), "reported twice");
            });
            assert_eq!(found, naive);
        }
    }
}
