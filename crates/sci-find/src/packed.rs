//! Postings ready to use: built once, kept on disk, read as they are.
use crate::{Doc, Weights};
use crate::terms::Terms;

/// For each term, in order, who says it and how often.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Packed {
    terms: Vec<u32>,
    /// Where the list of each term ends, and how long it is.
    ends: Vec<u32>,
    counts: Vec<u32>,
    lists: Vec<u8>,
    /// Weighted length of each document.
    pub lengths: Vec<f32>,
}

pub(crate) fn length(terms: &Terms, weights: &Weights) -> f32 {
    terms.iter().fold(0.0, |sum, (_, field, count)| sum + weights.field[*field as usize] * f32::from(*count))
}

fn number(out: &mut Vec<u8>, mut x: u32) {
    while x >= 128 {
        out.push(x as u8 | 128);
        x >>= 7;
    }
    out.push(x as u8);
}

/// 0 past the end: a damaged list gives wrong numbers, never a crash.
fn take(from: &mut &[u8]) -> u32 {
    let (mut x, mut shift) = (0u32, 0);
    while let Some((byte, rest)) = from.split_first() {
        *from = rest;
        x |= u32::from(byte & 127).wrapping_shl(shift);
        if byte & 128 == 0 {
            break;
        }
        shift += 7;
    }
    x
}

impl Packed {
    pub fn new(docs: &[&Terms], weights: &Weights) -> Self {
        // One bucket of terms for each thread, sorted apart.
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let slice = (1u64 << 32).div_ceil(threads as u64);
        let parts: Vec<Self> = std::thread::scope(|s| {
            let work = |part: u64| {
                move || {
                    let mut all: Vec<(u64, u16)> = Vec::new();
                    for (doc, terms) in docs.iter().enumerate() {
                        let mine = terms.iter().filter(|t| u64::from(t.0) / slice == part);
                        all.extend(mine.map(|(term, _, n)| (u64::from(*term) << 32 | doc as u64, *n)));
                    }
                    // Stable: one term in two fields of a function stays in order.
                    all.sort_by_key(|x| x.0);
                    let mut out = Self::default();
                    for list in all.chunk_by(|a, b| a.0 >> 32 == b.0 >> 32) {
                        let mut last = 0;
                        for (at, n) in list {
                            let doc = *at as u32;
                            number(&mut out.lists, (doc - last) << 1 | u32::from(*n != 1));
                            if *n != 1 {
                                number(&mut out.lists, u32::from(*n));
                            }
                            last = doc;
                        }
                        out.terms.push((list[0].0 >> 32) as u32);
                        out.ends.push(out.lists.len() as u32);
                        out.counts.push(list.len() as u32);
                    }
                    out
                }
            };
            let workers: Vec<_> = (0..threads as u64).map(|part| s.spawn(work(part))).collect();
            workers.into_iter().map(|w| w.join().expect("plain sorting")).collect()
        });
        let mut out = Self { lengths: docs.iter().map(|terms| length(terms, weights)).collect(), ..Self::default() };
        for part in parts {
            let from = out.lists.len() as u32;
            out.terms.extend(part.terms);
            out.ends.extend(part.ends.iter().map(|end| end + from));
            out.counts.extend(part.counts);
            out.lists.extend(part.lists);
        }
        out
    }

    fn place(&self, term: u32) -> Option<usize> {
        self.terms.binary_search(&term).ok()
    }

    /// How many entries the list of `term` has.
    pub fn count(&self, term: u32) -> usize {
        self.place(term).map_or(0, |i| self.counts[i] as usize)
    }

    pub fn each(&self, term: u32, mut f: impl FnMut(Doc, u16)) {
        let Some(i) = self.place(term) else { return };
        let from = i.checked_sub(1).map_or(0, |i| self.ends[i] as usize);
        let mut list = self.lists.get(from..self.ends[i] as usize).unwrap_or(&[]);
        let mut doc = 0;
        while !list.is_empty() {
            let x = take(&mut list);
            doc += x >> 1;
            f(doc, if x & 1 == 0 { 1 } else { take(&mut list) as u16 });
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let sizes = [self.terms.len(), self.lists.len(), self.lengths.len()];
        let mut out = Vec::with_capacity(24 + sizes[0] * 12 + sizes[1] + sizes[2] * 4);
        sizes.iter().for_each(|n| out.extend((*n as u64).to_le_bytes()));
        for numbers in [&self.terms, &self.ends, &self.counts] {
            numbers.iter().for_each(|x| out.extend(x.to_le_bytes()));
        }
        self.lengths.iter().for_each(|x| out.extend(x.to_le_bytes()));
        out.extend(&self.lists);
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let size = |i: usize| Some(u64::from_le_bytes(bytes.get(i * 8..i * 8 + 8)?.try_into().ok()?) as usize);
        let (terms, lists, docs) = (size(0)?, size(1)?, size(2)?);
        let mut rest = bytes.get(24..)?;
        let mut words = |n: usize| -> Option<Vec<[u8; 4]>> {
            let (now, later) = rest.split_at_checked(n.checked_mul(4)?)?;
            rest = later;
            Some(now.chunks_exact(4).map(|w| w.try_into().expect("4 bytes")).collect())
        };
        let mut numbers = |n| Some(words(n)?.into_iter().map(u32::from_le_bytes).collect::<Vec<u32>>());
        let (a, b, c, d) = (numbers(terms)?, numbers(terms)?, numbers(terms)?, numbers(docs)?);
        let lengths = d.into_iter().map(f32::from_bits).collect();
        (rest.len() == lists).then(|| Self { terms: a, ends: b, counts: c, lengths, lists: rest.to_vec() })
    }
}
