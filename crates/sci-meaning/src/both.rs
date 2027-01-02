//! Reads two functions together and says whether one should call the other.
//!
//! A small ModernBERT (7 layers, 256 wide, 16,000 pieces), taught by a larger
//! one: see `bench/v4/both/` and `NOTICE`. Among what both learnt from: votes
//! of DeepSeek V4.1 Flash and of MiniMax M3.1 Flash. Every machine finds the same
//! bits: products are sums of integers, whatever the width of the registers,
//! and the rest uses only what IEEE 754 rounds one way (no `exp` of the system).
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock};

static FILE: &[u8] = include_bytes!("both.bin");

/// Pieces read of both functions; the longer one is cut first.
const READ: usize = 512;
/// Letters read of one function.
const LETTERS: usize = 12_000;
const HEAD: usize = 64;
/// Pieces seen on each side, two layers in three.
const NEAR: usize = 64;
const EVERY: usize = 3;
const START: u16 = 0;
const END: u16 = 1;

/// One of the two functions.
#[derive(Clone, Copy, Debug)]
pub struct Told<'a> {
    pub path: &'a str,
    pub name: &'a str,
    pub code: &'a str,
}

/// Rows of whole numbers, each with its scale.
struct Table {
    cols: usize,
    scales: Vec<f32>,
    rows: Vec<i16>,
}

struct Layer {
    norm: Vec<f32>,
    ask: Table,
    answer: Table,
    norm_wide: Vec<f32>,
    wide: Table,
    back: Table,
}

struct Net {
    width: usize,
    inner: usize,
    bytes: Vec<u16>,
    merges: HashMap<(u16, u16), (u32, u16)>,
    turns: Vec<(f64, f64)>,
    pieces: Table,
    norm: Vec<f32>,
    layers: Vec<Layer>,
    last: Vec<f32>,
    scale: Vec<f32>,
    shift: Vec<f32>,
    out: Vec<f32>,
    bias: f32,
    mean: Vec<f32>,
    spread: Vec<f32>,
}

struct Bytes(&'static [u8]);

impl Bytes {
    fn take(&mut self, n: usize) -> &'static [u8] {
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        head
    }
    fn many<const N: usize, T>(&mut self, n: usize, of: fn([u8; N]) -> T) -> Vec<T> {
        self.take(n * N).chunks_exact(N).map(|b| of(b.try_into().expect("N bytes"))).collect()
    }
    fn floats(&mut self, n: usize) -> Vec<f32> {
        self.many(n, f32::from_le_bytes)
    }
    fn table(&mut self, rows: usize, cols: usize) -> Table {
        Table { cols, scales: self.floats(rows), rows: self.take(rows * cols).iter().map(|b| i16::from(b.cast_signed())).collect() }
    }
}

fn net() -> &'static Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| {
        let mut f = Bytes(FILE);
        assert!(f.take(8) == b"scibot1\0");
        let sizes: Vec<usize> = f.many(7, u32::from_le_bytes).into_iter().map(|n| n as usize).collect();
        let [width, layers, heads, inner, pieces, merges, numbers] = sizes[..] else { unreachable!("7 sizes") };
        assert!(width == heads * HEAD);
        let bytes = f.many(256, u16::from_le_bytes);
        let merges = f.many(merges * 3, u16::from_le_bytes).chunks_exact(3).zip(0..).map(|(m, rank)| ((m[0], m[1]), (rank, m[2]))).collect();
        let turns = f.many(HEAD, f64::from_le_bytes).chunks_exact(2).map(|t| (t[0], t[1])).collect();
        let net = Net {
            width,
            inner,
            bytes,
            merges,
            turns,
            pieces: f.table(pieces, width),
            norm: f.floats(width),
            layers: (0..layers)
                .map(|_| Layer {
                    norm: f.floats(width),
                    ask: f.table(3 * width, width),
                    answer: f.table(width, width),
                    norm_wide: f.floats(width),
                    wide: f.table(2 * inner, width),
                    back: f.table(width, inner),
                })
                .collect(),
            last: f.floats(width),
            scale: f.floats(2 * width),
            shift: f.floats(2 * width),
            out: f.floats(2 * width + numbers + 1),
            bias: f.floats(1)[0],
            mean: f.floats(numbers),
            spread: f.floats(numbers),
        };
        assert!(f.0.is_empty());
        net
    })
}

// ---- Pieces of text

/// Lines trimmed, empty ones left out, one space between words: as in training.
fn lean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split('\n') {
        let mut words = line.split([' ', '\t', '\r', '\u{c}', '\u{b}']).filter(|w| !w.is_empty()).peekable();
        if words.peek().is_some() && !out.is_empty() {
            out.push('\n');
        }
        for (i, word) in words.enumerate() {
            if i > 0 {
                out.push(' ');
            }
            out.push_str(word);
        }
    }
    let end = out.char_indices().nth(LETTERS).map_or(out.len(), |(i, _)| i);
    out.truncate(end);
    out
}

/// The words of GPT-2: letters, numbers or signs, with the space before them.
fn words(text: &str, mut each: impl FnMut(&str)) {
    let kind = |c: char| match c {
        c if c.is_whitespace() => 0,
        c if c.is_alphabetic() => 1,
        c if c.is_numeric() => 2,
        _ => 3,
    };
    let run = |s: &str, k: u8| s.find(|c| kind(c) != k).unwrap_or(s.len());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let short = ["'s", "'t", "'re", "'ve", "'m", "'ll", "'d"].iter().find(|s| rest.starts_with(**s));
        let spaced = rest.strip_prefix(' ').and_then(|r| r.chars().next()).filter(|c| kind(*c) != 0);
        let end = match (short, spaced, kind(first)) {
            (Some(s), ..) => s.len(),
            (_, Some(c), _) => 1 + run(&rest[1..], kind(c)),
            (_, _, 0) => {
                // The last space belongs to the word it precedes.
                let all = run(rest, 0);
                let last = rest[..all].chars().next_back().map_or(0, char::len_utf8);
                if all < rest.len() && all > last { all - last } else { all }
            }
            (_, _, k) => run(rest, k),
        };
        each(&rest[..end]);
        rest = &rest[end..];
    }
}

fn pieces(net: &Net, text: &str) -> Vec<u16> {
    let mut out = Vec::new();
    let mut word: Vec<u16> = Vec::new();
    words(text, |w| {
        word.clear();
        word.extend(w.bytes().map(|b| net.bytes[usize::from(b)]));
        // The merge learnt first, wherever it is, until none is left.
        while let Some((rank, new)) = word.windows(2).filter_map(|p| net.merges.get(&(p[0], p[1]))).min().copied() {
            let (mut to, mut from) = (0, 0);
            while from < word.len() {
                let hit = from + 1 < word.len() && net.merges.get(&(word[from], word[from + 1])).is_some_and(|m| m.0 == rank);
                word[to] = if hit { new } else { word[from] };
                from += 1 + usize::from(hit);
                to += 1;
            }
            word.truncate(to);
        }
        out.extend(&word);
    });
    out
}

fn asked(net: &Net, a: Told, b: Told) -> Vec<u16> {
    let [mut a, mut b] = [a, b].map(|t| pieces(net, &lean(&format!("{} {}\n{}", t.path, t.name, t.code))));
    let room = READ - 3;
    if a.len() + b.len() > room {
        let half = room / 2;
        let (x, y) = if a.len().min(b.len()) >= half {
            (half, room - half)
        } else if a.len() < b.len() {
            (a.len(), room - a.len())
        } else {
            (room - b.len(), b.len())
        };
        a.truncate(x);
        b.truncate(y);
    }
    [&[START][..], &a, &[END], &b, &[END]].concat()
}

// ---- Numbers

/// Added to a small number, it leaves the nearest whole one in the low bits, the even one of two.
const ROUND: f32 = 12_582_912.0;

/// e to the `x`, for `x` at most 0. No branch, no call: several are found at once.
#[inline(always)]
fn exp(x: f32) -> f32 {
    let x = if x > -80.0 { x } else { -80.0 };
    let n = x * std::f32::consts::LOG2_E + ROUND;
    let bits = n.to_bits();
    let n = n - ROUND;
    let r = x - n * 0.693_359_4 + n * 2.121_944_4e-4;
    let p = 1.0 + r * (1.0 + r * (0.5 + r * (0.166_666_67 + r * (0.041_666_65 + r * (0.008_333_33 + r * 0.001_388_9)))));
    p * f32::from_bits((bits << 23).wrapping_add(127 << 23))
}

/// `x` where `x` is large, 0 where it is small: x times the share of a normal law under it.
#[inline(always)]
fn gelu(x: f32) -> f32 {
    let z = x.abs() * std::f32::consts::FRAC_1_SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let rest = 0.5 * t * (0.254_829_6 + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152 + t * 1.061_405_4)))) * exp(-z * z);
    x * if x > 0.0 { 1.0 - rest } else { rest }
}

/// Always in the same order, eight at a time: the sum is the same everywhere.
#[inline(always)]
fn fold(row: &[f32], first: f32, each: impl Fn(f32, f32) -> f32, two: impl Fn(f32, f32) -> f32) -> f32 {
    let (eights, rest) = row.as_chunks::<8>();
    let mut lanes = [first; 8];
    for e in eights {
        for (l, v) in lanes.iter_mut().zip(e) {
            *l = each(*l, *v);
        }
    }
    let all = lanes.into_iter().reduce(two).unwrap_or(first);
    rest.iter().fold(all, |m, v| each(m, *v))
}

fn larger(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

/// Whole numbers from `-most` to `most`, for one row; gives what one is worth.
fn whole(row: &[f32], out: &mut [i16], most: f32) -> f32 {
    let top = fold(row, 1e-9, |m, v| larger(m, v.abs()), larger);
    let by = most / top;
    for (o, v) in out.iter_mut().zip(row) {
        *o = (v * by + ROUND).to_bits() as i16;
    }
    top / most
}

const MOST: f32 = 4095.0;
const ONE: f32 = 32_767.0;

fn sums(a: &[i16], b: &[i16]) -> i32 {
    a.iter().zip(b).map(|(x, y)| i32::from(*x) * i32::from(*y)).sum()
}

/// As [`plain`], 16 products at once, by four rows of `b`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn wide(a: &[i16], b: &[i16], cols: usize, out: &mut [i32]) {
    use std::arch::x86_64::*;
    let rows = b.len() / cols;
    let whole = cols / 16 * 16;
    let fours = b.chunks_exact(4 * cols);
    let rest = fours.remainder();
    for (at_row, y) in fours.enumerate() {
        for (x, out) in a.chunks_exact(cols).zip(out.chunks_exact_mut(rows)) {
            let o = &mut out[4 * at_row..][..4];
            let mut sum = [_mm256_setzero_si256(); 4];
            for at in (0..whole).step_by(16) {
                // SAFETY: `at + 16` is at most `cols`, the length of `x` and of each of the four rows of `y`.
                unsafe {
                    let x = _mm256_loadu_si256(x.as_ptr().add(at).cast());
                    for (k, sum) in sum.iter_mut().enumerate() {
                        let y = _mm256_loadu_si256(y.as_ptr().add(k * cols + at).cast());
                        *sum = _mm256_add_epi32(*sum, _mm256_madd_epi16(x, y));
                    }
                }
            }
            let [p, q, r, s] = sum;
            let all = _mm256_hadd_epi32(_mm256_hadd_epi32(p, q), _mm256_hadd_epi32(r, s));
            let all = _mm_add_epi32(_mm256_castsi256_si128(all), _mm256_extracti128_si256::<1>(all));
            // SAFETY: `o` holds four numbers of 32 bits.
            unsafe { _mm_storeu_si128(o.as_mut_ptr().cast(), all) };
            for (k, o) in o.iter_mut().enumerate().filter(|_| whole < cols) {
                *o += sums(&x[whole..], &y[k * cols + whole..(k + 1) * cols]);
            }
        }
    }
    for (x, out) in a.chunks_exact(cols).zip(out.chunks_exact_mut(rows)) {
        for (y, o) in rest.chunks_exact(cols).zip(&mut out[rows / 4 * 4..]) {
            *o = sums(x, y);
        }
    }
}

/// Each row of `a` by each of `b`. 384 products of 8 by 13 bits hold in 32.
fn plain(a: &[i16], b: &[i16], cols: usize, out: &mut [i32]) {
    let rows = b.len() / cols;
    for (x, out) in a.chunks_exact(cols).zip(out.chunks_exact_mut(rows)) {
        for (y, o) in b.chunks_exact(cols).zip(out) {
            *o = sums(x, y);
        }
    }
}

fn product(a: &[i16], b: &[i16], cols: usize, out: &mut [i32]) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the processor was just asked.
        return unsafe { wide(a, b, cols, out) };
    }
    plain(a, b, cols, out);
}

/// Pieces that go through a table together: they fit beside a few of its rows, close to the processor.
const BLOCK: usize = 16;

impl Table {
    fn of(&self, x: &[f32], out: &mut [f32]) {
        let rows = self.scales.len();
        let (mut q, mut sum) = (vec![0i16; BLOCK * self.cols], vec![0i32; BLOCK * rows]);
        for (x, out) in x.chunks(BLOCK * self.cols).zip(out.chunks_mut(BLOCK * rows)) {
            let mut by = [0f32; BLOCK];
            for ((x, q), by) in x.chunks_exact(self.cols).zip(q.chunks_exact_mut(self.cols)).zip(&mut by) {
                *by = whole(x, q, MOST);
            }
            product(&q[..x.len()], &self.rows, self.cols, &mut sum[..out.len()]);
            for ((out, sum), by) in out.chunks_exact_mut(rows).zip(sum.chunks_exact(rows)).zip(by) {
                for ((o, s), scale) in out.iter_mut().zip(sum).zip(&self.scales) {
                    *o = *s as f32 * (scale * by);
                }
            }
        }
    }
}

fn norm(x: &mut [f32], scale: &[f32], shift: Option<&[f32]>) {
    let n = scale.len() as f32;
    for row in x.chunks_exact_mut(scale.len()) {
        let sum = |a, b| a + b;
        let mean = fold(row, 0.0, sum, sum) / n;
        let spread = fold(row, 0.0, |a, v| a + (v - mean) * (v - mean), sum) / n;
        let by = 1.0 / (spread + 1e-5).sqrt();
        for (v, s) in row.iter_mut().zip(scale) {
            *v = (*v - mean) * by * s;
        }
        for (v, s) in row.iter_mut().zip(shift.unwrap_or_default()) {
            *v += s;
        }
    }
}

/// Sine and cosine of each place, for each pair of numbers of a head.
fn places(net: &Net, n: usize) -> Vec<(f32, f32)> {
    let mut at = vec![(0.0f64, 1.0f64); net.turns.len()];
    let mut out = Vec::with_capacity(n * at.len());
    for _ in 0..n {
        out.extend(at.iter().map(|(s, c)| (*s as f32, *c as f32)));
        for ((s, c), (ds, dc)) in at.iter_mut().zip(&net.turns) {
            (*s, *c) = (*s * dc + *c * ds, *c * dc - *s * ds);
        }
    }
    out
}

/// Room for one pair, used again by each layer.
struct Desk {
    all: Vec<f32>,
    turned: Vec<f32>,
    out: Vec<f32>,
    q: Vec<i16>,
    k: Vec<i16>,
    v: Vec<i16>,
}

impl Layer {
    /// What each piece takes from the others, added to `x`.
    fn look(&self, x: &mut [f32], net: &Net, turns: &[(f32, f32)], at: usize, desk: &mut Desk) {
        let (width, near) = (net.width, if at.is_multiple_of(EVERY) { READ } else { NEAR });
        let n = x.len() / width;
        let half = HEAD / 2;
        let Desk { all, turned, out, q, k, v } = desk;
        out.copy_from_slice(x);
        // The pieces come already evened.
        if at > 0 {
            norm(out, &self.norm, None);
        }
        self.ask.of(out, all);
        let [mut qs, mut ks] = [0; 2].map(|_| vec![0f32; n]);
        let (mut sum, mut share, mut part) = (vec![0i32; n], vec![0f32; n], vec![0i16; n]);
        for head in 0..width / HEAD {
            let mut row = [0f32; HEAD];
            for i in 0..n {
                let from = |part: usize| &all[(i * 3 + part) * width + head * HEAD..][..HEAD];
                for (part, to, scale) in [(0, &mut *q, &mut qs), (1, &mut *k, &mut ks)] {
                    let (a, b) = from(part).split_at(half);
                    let (x, y) = row.split_at_mut(half);
                    for (((a, b), (x, y)), (s, c)) in a.iter().zip(b).zip(x.iter_mut().zip(y)).zip(&turns[i * half..]) {
                        (*x, *y) = (a * c - b * s, b * c + a * s);
                    }
                    scale[i] = whole(&row, &mut to[i * HEAD..][..HEAD], MOST);
                }
                for (j, v) in from(2).iter().enumerate() {
                    turned[j * n + i] = *v;
                }
            }
            let worth = whole(turned, v, MOST);
            for i in 0..n {
                let (lo, hi) = (i.saturating_sub(near), n.min(i.saturating_add(near).saturating_add(1)));
                product(&q[i * HEAD..][..HEAD], &k[lo * HEAD..hi * HEAD], HEAD, &mut sum[lo..hi]);
                let by = qs[i] / 8.0;
                let share = &mut share[lo..hi];
                for ((s, sum), k) in share.iter_mut().zip(&sum[lo..hi]).zip(&ks[lo..hi]) {
                    *s = *sum as f32 * (by * k);
                }
                let top = fold(share, f32::MIN, larger, larger);
                share.iter_mut().for_each(|s| *s = exp(*s - top));
                let total = fold(share, 0.0, |a, b| a + b, |a, b| a + b);
                // All shares make `ONE`: their sum by values of 13 bits holds in 32.
                let one = ONE / total;
                for (p, s) in part[lo..hi].iter_mut().zip(share) {
                    *p = (*s * one + ROUND).to_bits() as i16;
                }
                let to = &mut out[i * width + head * HEAD..][..HEAD];
                let mut sums = [0i32; HEAD];
                part[..lo].fill(0);
                part[hi..].fill(0);
                product(&part, v, n, &mut sums);
                for (o, s) in to.iter_mut().zip(sums) {
                    *o = s as f32 * (worth / ONE);
                }
            }
        }
        let all = &mut all[..n * width];
        self.answer.of(out, all);
        x.iter_mut().zip(all).for_each(|(x, y)| *x += *y);
    }

    /// What each piece becomes by itself.
    fn think(&self, x: &mut [f32], net: &Net) {
        let (mut wide, mut gated) = (vec![0f32; BLOCK * 2 * net.inner], vec![0f32; BLOCK * net.inner]);
        let mut y = vec![0f32; BLOCK * net.width];
        for x in x.chunks_mut(BLOCK * net.width) {
            let n = x.len() / net.width;
            let (y, wide, gated) = (&mut y[..x.len()], &mut wide[..n * 2 * net.inner], &mut gated[..n * net.inner]);
            y.copy_from_slice(x);
            norm(y, &self.norm_wide, None);
            self.wide.of(y, wide);
            for (row, out) in wide.chunks_exact(2 * net.inner).zip(gated.chunks_exact_mut(net.inner)) {
                let (value, gate) = row.split_at(net.inner);
                for ((o, v), g) in out.iter_mut().zip(value).zip(gate) {
                    *o = gelu(*v) * g;
                }
            }
            self.back.of(gated, y);
            x.iter_mut().zip(y).for_each(|(x, y)| *x += *y);
        }
    }
}

/// Pairs kept once read, of 4 KB each: after one more edit most of a change is read again as it was.
const KEPT: usize = 1000;

fn gists() -> MutexGuard<'static, HashMap<Vec<u16>, Vec<f32>>> {
    static KNOWN: LazyLock<Mutex<HashMap<Vec<u16>, Vec<f32>>>> = LazyLock::new(Mutex::default);
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// What is read of two functions side by side, before any number.
fn gist(net: &Net, ids: &[u16]) -> Vec<f32> {
    let (n, width) = (ids.len(), net.width);
    let mut x = Vec::with_capacity(n * width);
    for id in ids {
        let (row, scale) = (&net.pieces.rows[usize::from(*id) * width..][..width], net.pieces.scales[usize::from(*id)]);
        x.extend(row.iter().map(|v| f32::from(*v) * scale));
    }
    norm(&mut x, &net.norm, None);
    let turns = places(net, n);
    let [q, k, v] = [0; 3].map(|_| vec![0; n * HEAD]);
    let mut desk = Desk { all: vec![0.0; 3 * n * width], turned: vec![0.0; n * HEAD], out: vec![0.0; n * width], q, k, v };
    for (at, layer) in net.layers.iter().enumerate() {
        layer.look(&mut x, net, &turns, at, &mut desk);
        layer.think(&mut x, net);
    }
    norm(&mut x, &net.last, None);
    let mut gist = x[..width].to_vec();
    gist.extend((0..width).map(|i| x.chunks_exact(width).map(|r| r[i]).sum::<f32>() / n as f32));
    norm(&mut gist, &net.scale, Some(&net.shift));
    gist
}

/// Whether `new` should call `old` or both share one body, in log odds: above 0, rather yes.
/// `numbers` are those the trees read of the pair; `trees`, what they say of it, from 0 to 1.
pub fn both(new: Told, old: Told, numbers: &[f32], trees: f32) -> f32 {
    let net = net();
    let ids = asked(net, new, old);
    let known = gists().get(&ids).cloned();
    let mut gist = known.unwrap_or_else(|| {
        let read = gist(net, &ids);
        let mut kept = gists();
        if kept.len() >= KEPT {
            kept.clear();
        }
        kept.insert(ids, read.clone());
        read
    });
    assert!(numbers.len() == net.mean.len());
    let known = numbers.iter().zip(&net.mean).zip(&net.spread).map(|((v, mean), spread)| ((if v.is_finite() { *v } else { 0.0 } - mean) / spread).clamp(-5.0, 5.0));
    gist.extend(known);
    gist.push(trees);
    assert!(gist.len() == net.out.len());
    gist.iter().zip(&net.out).map(|(v, w)| v * w).sum::<f32>() + net.bias
}

/// The pieces read of two functions.
pub fn length(new: Told, old: Told) -> usize {
    asked(net(), new, old).len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADD: Told = Told { path: "a/sum.py", name: "add_all", code: "def add_all(xs):\n    total = 0\n    for x in xs:\n        total += x\n    return total\n" };
    const SUM: Told = Told { path: "b/maths.py", name: "sum_of", code: "def sum_of(values):\n    acc = 0\n    for v in values:\n        acc += v\n    return acc\n" };
    const OPEN: Told = Told { path: "b/files.py", name: "read_text", code: "def read_text(path):\n    with open(path, encoding='utf-8') as f:\n        return f.read()\n" };

    #[test]
    fn words_are_cut_as_in_training() {
        let mut seen = Vec::new();
        words("def it's(x1,  y):\n\n é = 10%", |w| seen.push(w.to_owned()));
        assert_eq!(seen, ["def", " it", "'s", "(", "x", "1", ",", " ", " y", "):", "\n\n", " é", " =", " 10", "%"]);
        assert_eq!(lean("  a \t b\n\n   \n\tc "), "a b\nc");
    }

    #[test]
    fn wide_registers_change_nothing() {
        let row = |n: usize, by: i64, most: i64| -> Vec<i16> { (0..n as i64).map(|i| ((i * by) % (2 * most + 1) - most) as i16).collect() };
        for cols in [64, 77, 256, 384] {
            let (a, b) = (row(3 * cols, 7919, 4095), row(9 * cols, 104_729, 127));
            let [mut one, mut two] = [0; 2].map(|_| vec![0; 27]);
            product(&a, &b, cols, &mut one);
            plain(&a, &b, cols, &mut two);
            assert_eq!(one, two);
        }
    }

    /// Every machine finds these bits, whatever its processor.
    #[test]
    fn the_answer_is_the_same_everywhere() {
        let numbers = &net().mean;
        let said = [both(ADD, SUM, numbers, 0.5), both(ADD, OPEN, numbers, 0.5)];
        assert!(said[0] > said[1], "{said:?}");
        assert_eq!(said.map(f32::to_bits), [3231670092, 3236057672]);
    }
}
