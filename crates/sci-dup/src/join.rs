//! Every pair of sets at least `t` alike, exactly.
//!
//! Two sets that alike must share one of their rarest elements, so only those
//! are indexed and probed (prefix filtering). Nothing is capped: the work
//! follows the number of real neighbours, and a pair is lost only below `t`.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// Sets as ranks: 0 is the rarest element of the corpus.
pub struct Sets {
    ranks: Vec<u32>,
    start: Vec<usize>,
    distinct: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    pub visits: u64,
    pub verified: u64,
    pub pairs: u64,
}

/// `x / y >= t`, with the same rounding everywhere.
fn enough(shared: usize, a: usize, b: usize, t: f64) -> bool {
    shared as f64 >= t * (a + b - shared) as f64 - 1e-9
}

pub fn jaccard(shared: usize, a: usize, b: usize) -> f32 {
    if a + b == 0 {
        return 0.0;
    }
    (shared as f64 / (a + b - shared) as f64) as f32
}

/// Elements that may be left out of a prefix when `need` must be shared.
fn prefix(len: usize, need: f64) -> usize {
    (len + 1).saturating_sub(((need - 1e-9).ceil() as usize).max(1)).min(len)
}

impl Sets {
    /// `sets` are sorted and without repeats.
    pub fn new(sets: &[Vec<u32>]) -> Self {
        let mut start = vec![0usize];
        start.extend(sets.iter().scan(0, |n, s| {
            *n += s.len();
            Some(*n)
        }));
        // Element and place in one word: one sort instead of a search per
        // element, which missed the cache every time on a large repository.
        let mut all: Vec<u64> = Vec::with_capacity(start[sets.len()]);
        for v in sets.iter().flatten() {
            all.push(u64::from(*v) << 32 | all.len() as u64);
        }
        all.sort_unstable();
        // Runs of one element, `(how many, where)`, rarest first.
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for (i, v) in all.iter().enumerate() {
            if i > 0 && all[i - 1] >> 32 == v >> 32 {
                runs.last_mut().expect("a run is open").0 += 1;
            } else {
                runs.push((1, i as u32));
            }
        }
        runs.sort_unstable();
        let mut ranks = vec![0u32; all.len()];
        for (rank, (n, from)) in runs.iter().enumerate() {
            for v in &all[*from as usize..(from + n) as usize] {
                ranks[*v as u32 as usize] = rank as u32;
            }
        }
        for w in start.windows(2) {
            ranks[w[0]..w[1]].sort_unstable();
        }
        Sets { ranks, start, distinct: runs.len() }
    }

    pub fn len(&self) -> usize {
        self.start.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn set(&self, i: u32) -> &[u32] {
        &self.ranks[self.start[i as usize]..self.start[i as usize + 1]]
    }

    /// Shared elements, or `None` as soon as `need` is out of reach.
    fn shared(&self, a: u32, b: u32, need: usize) -> Option<usize> {
        let (a, b) = (self.set(a), self.set(b));
        let (mut i, mut j, mut n) = (0, 0, 0);
        while i < a.len() && j < b.len() {
            if n + (a.len() - i).min(b.len() - j) < need {
                return None;
            }
            match a[i].cmp(&b[j]) {
                std::cmp::Ordering::Equal => (n, i, j) = (n + 1, i + 1, j + 1),
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
            }
        }
        (n >= need).then_some(n)
    }

    pub fn alike(&self, a: u32, b: u32) -> f32 {
        let n = self.shared(a, b, 0).unwrap_or(0);
        jaccard(n, self.set(a).len(), self.set(b).len())
    }

    /// Call `found(state, a, b, similarity)` once for every pair at `t` or
    /// above that `wanted` accepts, with one of `these` at least. One state per thread,
    /// returned at the end.
    pub fn pairs<S: Send>(
        &self,
        t: f64,
        threads: usize,
        these: Option<&[bool]>,
        wanted: impl Fn(u32, u32) -> bool + Sync,
        state: impl Fn() -> S + Sync,
        found: impl Fn(&mut S, u32, u32, f32) + Sync,
    ) -> (Vec<S>, Work) {
        let Some(these) = these else { return self.laid(t, threads, (|_: u32| true, |_: u32| true), wanted, state, found) };
        // The longer of the two is one of them, or only the shorter is.
        let is = |i: u32| these[i as usize];
        let (mut out, mut work) = self.laid(t, threads, (|_: u32| true, is), &wanted, &state, &found);
        let (more, other) = self.laid(t, threads, (is, |i: u32| !is(i)), &wanted, &state, &found);
        out.extend(more);
        work = Work { visits: work.visits + other.visits, verified: work.verified + other.verified, pairs: work.pairs + other.pairs };
        (out, work)
    }

    /// The same for the pairs whose shorter set `sides.0` accepts, and the longer `sides.1`.
    fn laid<S: Send>(
        &self,
        t: f64,
        threads: usize,
        sides: (impl Fn(u32) -> bool, impl Fn(u32) -> bool + Sync),
        wanted: impl Fn(u32, u32) -> bool + Sync,
        state: impl Fn() -> S + Sync,
        found: impl Fn(&mut S, u32, u32, f32) + Sync,
    ) -> (Vec<S>, Work) {
        let (shorter, longer) = sides;
        let mut order: Vec<u32> = (0..self.len() as u32).filter(|i| !self.set(*i).is_empty()).collect();
        order.sort_unstable_by_key(|i| (self.set(*i).len(), *i));
        // Postings of the shorter side: it only ever meets sets as long or longer.
        let short = |i: u32| {
            let s = self.set(i);
            &s[..prefix(s.len(), 2.0 * t / (1.0 + t) * s.len() as f64)]
        };
        let mut head = vec![0usize; self.distinct + 1];
        for i in order.iter().filter(|i| shorter(**i)) {
            short(*i).iter().for_each(|r| head[*r as usize + 1] += 1);
        }
        for r in 0..self.distinct {
            head[r + 1] += head[r];
        }
        let mut fill = head.clone();
        let mut postings = vec![0u32; head[self.distinct]];
        for (place, i) in order.iter().enumerate().filter(|(_, i)| shorter(**i)) {
            for r in short(*i) {
                postings[fill[*r as usize]] = place as u32;
                fill[*r as usize] += 1;
            }
        }
        drop(fill);
        let next = AtomicUsize::new(0);
        let done = Mutex::new((Vec::new(), Work::default()));
        std::thread::scope(|scope| {
            for _ in 0..threads.max(1) {
                scope.spawn(|| {
                    let mut mine = state();
                    let mut work = Work::default();
                    let mut seen = vec![u32::MAX; order.len()];
                    let mut met: Vec<u32> = Vec::new();
                    loop {
                        // From the longest: they cost the most.
                        let from = next.fetch_add(32, Ordering::Relaxed);
                        if from >= order.len() {
                            break;
                        }
                        for k in from..(from + 32).min(order.len()) {
                            let place = order.len() - 1 - k;
                            let a = order[place];
                            if !longer(a) {
                                continue;
                            }
                            let set = self.set(a);
                            let least = t * set.len() as f64 - 1e-9;
                            for r in &set[..prefix(set.len(), t * set.len() as f64)] {
                                let list = &postings[head[*r as usize]..head[*r as usize + 1]];
                                // Places grow with length: skip the too short at once.
                                let first = list
                                    .partition_point(|p| (self.set(order[*p as usize]).len() as f64) < least);
                                for p in &list[first..] {
                                    if *p as usize >= place {
                                        break;
                                    }
                                    work.visits += 1;
                                    if seen[*p as usize] != place as u32 {
                                        seen[*p as usize] = place as u32;
                                        met.push(*p);
                                    }
                                }
                            }
                            for p in met.drain(..) {
                                let b = order[p as usize];
                                if !wanted(a, b) {
                                    continue;
                                }
                                work.verified += 1;
                                let (la, lb) = (set.len(), self.set(b).len());
                                let need = (t / (1.0 + t) * (la + lb) as f64 - 1e-6).ceil() as usize;
                                if let Some(n) = self.shared(a, b, need) {
                                    if enough(n, la, lb, t) {
                                        work.pairs += 1;
                                        found(&mut mine, a.min(b), a.max(b), jaccard(n, la, lb));
                                    }
                                }
                            }
                        }
                    }
                    let mut all = done.lock().unwrap_or_else(|e| e.into_inner());
                    all.0.push(mine);
                    all.1.visits += work.visits;
                    all.1.verified += work.verified;
                    all.1.pairs += work.pairs;
                });
            }
        });
        done.into_inner().unwrap_or_else(|e| e.into_inner())
    }

    /// The same answer by comparing everything with everything: the referee.
    pub fn brute(&self, t: f64) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        for a in 0..self.len() as u32 {
            for b in a + 1..self.len() as u32 {
                let n = self.shared(a, b, 0).unwrap_or(0);
                if n > 0 && enough(n, self.set(a).len(), self.set(b).len(), t) {
                    out.push((a, b));
                }
            }
        }
        out
    }
}
