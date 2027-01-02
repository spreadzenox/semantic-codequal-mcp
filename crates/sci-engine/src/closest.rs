//! For each place of a project, those whose meaning is closest to its own. Every place is
//! laid beside every other: what comes of it is kept, since a file that changes moves few.
use sci_meaning::DIMS;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Neighbours by meaning, before the words are compared.
pub const NEAR: usize = 40;
/// Neighbours by the signs of their numbers alone, before the numbers are compared.
const ROUGH: usize = 400;

/// What a place means, one number a byte, and one over its length.
pub struct Wide(pub Box<[i8; DIMS]>, f32);

/// Whether the processor has what the functions called `_wide` are compiled for.
#[cfg(target_arch = "x86_64")]
fn has_wide() -> bool {
    is_x86_feature_detected!("avx2") && is_x86_feature_detected!("popcnt")
}

pub fn dot(a: &[i8; DIMS], b: &[i8; DIMS]) -> i32 {
    #[cfg(target_arch = "x86_64")]
    if has_wide() {
        // SAFETY: the processor was just asked.
        return unsafe { dot_wide(a, b) };
    }
    dot_plain(a, b)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,popcnt")]
fn dot_wide(a: &[i8; DIMS], b: &[i8; DIMS]) -> i32 {
    dot_plain(a, b)
}

/// Of numbers from -7 to 7: the sum fits in 16 bits, and the compiler does many at once.
#[inline(always)]
fn dot_plain(a: &[i8; DIMS], b: &[i8; DIMS]) -> i32 {
    const { assert!(DIMS * 49 <= i16::MAX as usize) };
    let mut sum = 0i16;
    for i in 0..DIMS {
        sum = sum.wrapping_add(i16::from(a[i]) * i16::from(b[i]));
    }
    i32::from(sum)
}

impl Wide {
    pub fn new(numbers: Box<[i8; DIMS]>) -> Self {
        let own = dot(&numbers, &numbers) as f32;
        Self(numbers, if own > 0.0 { own.sqrt().recip() } else { 0.0 })
    }

    pub fn alike(&self, other: &Self) -> f32 {
        dot(&self.0, &other.0) as f32 * self.1 * other.1
    }
}

/// For each number of a meaning, whether it is above what is usual among these places.
type Signs = [u64; DIMS / 64];

fn signs(known: &[&Wide]) -> Vec<Signs> {
    let mut usual = [0f32; DIMS];
    for wide in known {
        usual.iter_mut().zip(wide.0.iter()).for_each(|(u, x)| *u += f32::from(*x) * wide.1 / known.len() as f32);
    }
    let of = |wide: &&Wide| {
        let mut out = [0; DIMS / 64];
        for (i, x) in wide.0.iter().enumerate() {
            out[i / 64] |= u64::from(f32::from(*x) * wide.1 > usual[i]) << (i % 64);
        }
        out
    };
    known.iter().map(of).collect()
}

/// Signs that differ.
fn differ(own: &Signs, all: &[Signs], out: &mut [u16]) {
    #[cfg(target_arch = "x86_64")]
    if has_wide() {
        // SAFETY: the processor was just asked.
        return unsafe { differ_wide(own, all, out) };
    }
    differ_plain(own, all, out);
}

/// As [`differ_plain`], compiled for the processors of the last ten years.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,popcnt")]
fn differ_wide(own: &Signs, all: &[Signs], out: &mut [u16]) {
    differ_plain(own, all, out);
}

#[inline(always)]
fn differ_plain(own: &Signs, all: &[Signs], out: &mut [u16]) {
    for (other, out) in all.iter().zip(out) {
        *out = own.iter().zip(other).map(|(a, b)| (a ^ b).count_ones()).sum::<u32>() as u16;
    }
}

/// What was found of each place, the last time.
#[derive(Default, Serialize, Deserialize)]
struct Known {
    /// A number for each place and what it means, in the order of the list.
    places: Vec<u64>,
    signs: Vec<Signs>,
    /// The most signs that differ in the first choice, the places with fewer, and with no more.
    chosen: Vec<(u16, u32, u32)>,
    /// The closest, the first ones first.
    near: Vec<Vec<u32>>,
}

/// What was found, by the kind of places.
#[derive(Default, Serialize, Deserialize)]
pub struct Closest(HashMap<String, Known>);

/// A list of places: a number for each and what it means, what it means, and whether two may
/// not be told together.
pub struct List<'a> {
    pub places: Vec<u64>,
    pub wide: Vec<&'a Wide>,
    pub apart: &'a (dyn Fn(usize, usize) -> bool + Sync),
}

fn far(a: &Signs, b: &Signs) -> u16 {
    a.iter().zip(b).map(|(a, b)| (a ^ b).count_ones()).sum::<u32>() as u16
}

type One = ((u16, u32, u32), Vec<u32>);

impl List<'_> {
    /// Those of `these` that may be told with `i`, the closest first.
    fn best(&self, i: usize, these: impl Iterator<Item = usize>) -> Vec<u32> {
        let mut near: Vec<(usize, f32)> = these.filter(|j| *j != i && !(self.apart)(i, *j)).map(|j| (j, self.wide[i].alike(self.wide[j]))).filter(|n| n.1 > 0.0).collect();
        near.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        near.truncate(NEAR);
        near.into_iter().map(|n| n.0 as u32).collect()
    }

    /// Among the `ROUGH` places whose signs are closest to those of `i`, and those as close as the last.
    fn one(&self, signs: &[Signs], i: usize) -> One {
        let mut far = vec![0u16; signs.len()];
        differ(&signs[i], signs, &mut far);
        let mut count = [0u32; DIMS + 1];
        far.iter().for_each(|f| count[usize::from(*f)] += 1);
        let (mut last, mut below, mut within) = (0, 0, count[0]);
        while within as usize <= ROUGH && last < DIMS {
            last += 1;
            (below, within) = (within, within + count[last]);
        }
        ((last as u16, below, within), self.best(i, (0..signs.len()).filter(|j| usize::from(far[*j]) <= last)))
    }

    fn all(&self, before: Option<&Known>) -> Known {
        let signs = signs(&self.wide);
        let numbers: Vec<usize> = (0..signs.len()).collect();
        let done = match before.and_then(|k| Moved::new(k, &self.places, &signs)) {
            Some(moved) => crate::parallel(&numbers, |i| moved.one(self, &signs, *i).unwrap_or_else(|| self.one(&signs, *i))),
            None => crate::parallel(&numbers, |i| self.one(&signs, *i)),
        };
        let (chosen, near) = done.into_iter().unzip();
        Known { places: self.places.clone(), signs, chosen, near }
    }
}

const GONE: u32 = u32::MAX;

/// What changed since the last time.
struct Moved<'a> {
    known: &'a Known,
    /// Where each place was, and where it is.
    was: Vec<u32>,
    now: Vec<u32>,
    /// Places whose signs are not what they were, new and gone ones too: where they were and are.
    other: Vec<(u32, u32)>,
}

impl<'a> Moved<'a> {
    /// `None` when so much changed that all is to be found again.
    fn new(known: &'a Known, places: &[u64], signs: &[Signs]) -> Option<Self> {
        let mut at: HashMap<u64, Vec<u32>> = HashMap::new();
        known.places.iter().enumerate().rev().for_each(|(n, p)| at.entry(*p).or_default().push(n as u32));
        // Both lists are in the same order: so are those of one number.
        let was: Vec<u32> = places.iter().map(|p| at.get_mut(p).and_then(Vec::pop).unwrap_or(GONE)).collect();
        let mut now = vec![GONE; known.places.len()];
        was.iter().enumerate().filter(|(_, o)| **o != GONE).for_each(|(n, o)| now[*o as usize] = n as u32);
        let moved = was.iter().enumerate().map(|(n, o)| (*o, n as u32)).filter(|(o, n)| *o == GONE || known.signs[*o as usize] != signs[*n as usize]);
        let gone = now.iter().enumerate().filter(|(_, n)| **n == GONE).map(|(o, _)| (o as u32, GONE));
        let other: Vec<(u32, u32)> = moved.chain(gone).collect();
        (other.len() * 2 < places.len()).then_some(Self { known, was, now, other })
    }

    /// What [`List::one`] says, from what it said; `None` when that is not enough.
    fn one(&self, list: &List, signs: &[Signs], i: usize) -> Option<One> {
        let old = *self.was.get(i).filter(|o| **o != GONE)? as usize;
        let own = Some(&self.known.signs[old]).filter(|own| **own == signs[i])?;
        let (last, mut below, mut within) = self.known.chosen[old];
        let before = &self.known.near[old];
        let (mut left, mut came) = (Vec::new(), Vec::new());
        for (o, n) in &self.other {
            let then = (*o != GONE).then(|| far(own, &self.known.signs[*o as usize]));
            let since = (*n != GONE).then(|| far(own, &signs[*n as usize]));
            below = below + u32::from(since.is_some_and(|d| d < last)) - u32::from(then.is_some_and(|d| d < last));
            let (was, is) = (then.is_some_and(|d| d <= last), since.is_some_and(|d| d <= last));
            within = within + u32::from(is) - u32::from(was);
            match (was, is) {
                (true, false) => left.push(*o),
                (false, true) => came.push(*n as usize),
                _ => {}
            }
        }
        if below as usize > ROUGH || within as usize <= ROUGH && usize::from(last) < DIMS {
            return None;
        }
        // One of a full list left: who comes after the last is not known.
        if left.iter().any(|o| before.contains(o)) && before.len() == NEAR {
            return None;
        }
        let kept = before.iter().filter(|o| !left.contains(o)).map(|o| self.now[*o as usize]);
        let near = if came.is_empty() { kept.collect() } else { list.best(i, kept.map(|n| n as usize).chain(came)) };
        Some(((last, below, within), near))
    }
}

impl Closest {
    /// For each place of a list, the [`NEAR`] closest.
    pub fn of(&mut self, kind: String, list: &List) -> &[Vec<u32>] {
        let known = list.all(self.0.get(&kind));
        &self.0.entry(kind).insert_entry(known).into_mut().near
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_registers_count_the_same() {
        let all: Vec<Signs> = (1..40u64).map(|n| std::array::from_fn(|i| (n * 7919 + i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15))).collect();
        let [mut one, mut two] = [0; 2].map(|_| vec![0; all.len()]);
        differ(&all[3], &all, &mut one);
        differ_plain(&all[3], &all, &mut two);
        assert_eq!(one, two);
        let [a, b] = [7usize, 5].map(|by| std::array::from_fn(|i| (i * by % 15) as i8 - 7));
        assert_eq!(dot(&a, &b), dot_plain(&a, &b));
        assert_eq!((one[3], one.iter().filter(|n| **n > 0).count()), (0, all.len() - 1));
    }

    #[test]
    fn what_changed_gives_what_all_of_it_gives() {
        let mut x = 7u64;
        let mut next = |below: u64| {
            x = x.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
            (x >> 33) % below
        };
        // Some themes, and places near each of them.
        let themes: Vec<Vec<i8>> = (0..12).map(|_| (0..DIMS).map(|_| next(15) as i8 - 7).collect()).collect();
        let mut place = |n: u64| {
            let theme = &themes[next(12) as usize];
            let numbers: Vec<i8> = theme.iter().map(|t| if next(3) == 0 { next(15) as i8 - 7 } else { *t }).collect();
            (n, Wide::new(numbers.try_into().expect("as many")))
        };
        let mut all: Vec<(u64, Wide)> = (0..2000).map(|n| place(10 * n)).collect();
        let apart = |i: usize, j: usize| i / 2 == j / 2;
        let find = |all: &[(u64, Wide)], closest: &mut Closest| {
            closest.of("x".to_owned(), &List { places: all.iter().map(|p| p.0).collect(), wide: all.iter().map(|p| &p.1).collect(), apart: &|i, j| apart(all[i].0 as usize, all[j].0 as usize) }).to_vec()
        };
        let mut kept = Closest::default();
        find(&all, &mut kept);
        for turn in 0..6u64 {
            all.remove((turn * 71) as usize);
            all[(turn * 13) as usize] = place(all[(turn * 13) as usize].0 + 1);
            all.insert((turn * 31 + 1) as usize, place(all[(turn * 31) as usize].0 + 3));
            let known = &kept.0["x"];
            let now = signs(&all.iter().map(|p| &p.1).collect::<Vec<_>>());
            assert!(Moved::new(known, &all.iter().map(|p| p.0).collect::<Vec<_>>(), &now).is_some());
            assert_eq!(find(&all, &mut kept), find(&all, &mut Closest::default()));
        }
    }
}
