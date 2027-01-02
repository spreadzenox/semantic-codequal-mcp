//! What a text is about, as [`DIMS`] small numbers.
//!
//! One vector per word piece, summed: no network, no order. It finds a
//! function by a sentence that shares none of its words, which counting words
//! cannot do. The table starts from `blink-code-16M` of Minish (MIT). It was
//! then taught, whole repositories at a time and beside the score of our terms,
//! to rank functions as CodeRankEmbed does: see `NOTICE`. [`Asked`] then reads
//! the few best again, in order.
pub mod net;
mod both;
mod reader;

pub use both::{both, length, Told};
pub use reader::Asked;
use std::collections::HashMap;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

pub const DIMS: usize = 512;
/// Bytes of a [`Meaning`].
pub const BYTES: usize = DIMS / 2;

/// Bytes read of a text: a longer function has said what it does by then.
const READ: usize = 4000;
/// A longer run of letters is data.
const WORD: usize = 100;

static FILE: &[u8] = include_bytes!("meaning.bin");

/// 4 bits a number; all zeros when nothing was recognised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meaning(pub [u8; BYTES]);

struct Table {
    row: HashMap<u64, u32, std::hash::BuildHasherDefault<Same>>,
    /// What each part of a function weighs, in the order of [`Parts`].
    parts: [f32; PARTS],
    scales: &'static [u8],
    rows: &'static [u8],
}

const PARTS: usize = 5;

/// What is known of a function: each part weighs what learning gave it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Parts<'a> {
    pub code: &'a str,
    /// Comments and attributes above it.
    pub comment: &'a str,
    /// The class that holds it.
    pub holder: &'a str,
    pub path: &'a str,
    pub name: &'a str,
}

/// The keys are hashes already.
#[derive(Default)]
struct Same(u64);
impl std::hash::Hasher for Same {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("only u64 keys")
    }
    fn write_u64(&mut self, x: u64) {
        self.0 = x;
    }
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let word = |at: usize| u32::from_le_bytes(FILE[at..at + 4].try_into().expect("4 bytes"));
        let (count, dims) = (word(8) as usize, word(12) as usize);
        assert!(FILE.starts_with(b"scimean2") && dims == DIMS);
        let parts = std::array::from_fn(|i| f32::from_bits(word(16 + 4 * i)));
        let (hashes, rest) = FILE[16 + 4 * PARTS..].split_at(count * 8);
        let (scales, rows) = rest.split_at(count * 4);
        let row = hashes
            .chunks_exact(8)
            .zip(0..)
            .map(|(h, i)| (u64::from_le_bytes(h.try_into().expect("8 bytes")), i))
            .collect();
        Table {
            row,
            parts,
            scales,
            rows,
        }
    })
}

const START: u64 = 0xCBF2_9CE4_8422_2325;
const CONTINUE: u64 = 0x9E37_79B9_7F4A_7C15;

fn step(hash: u64, byte: u8) -> u64 {
    (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
}

/// The longest known piece first, again and again; nothing when a part of the
/// word is unknown.
fn pieces(table: &Table, word: &str, ends: &mut Vec<(usize, u64)>, out: &mut Vec<u32>) {
    if word.chars().nth(WORD).is_some() {
        return;
    }
    let kept = out.len();
    let mut from = 0;
    while from < word.len() {
        ends.clear();
        let mut hash = if from == 0 { START } else { CONTINUE };
        for (i, byte) in word.bytes().enumerate().skip(from) {
            hash = step(hash, byte);
            if word.is_char_boundary(i + 1) {
                ends.push((i + 1, hash));
            }
        }
        let known = |(end, hash): &(usize, u64)| table.row.get(hash).map(|row| (*end, *row));
        let Some((end, row)) = ends.iter().rev().find_map(known) else {
            out.truncate(kept);
            return;
        };
        out.push(row);
        from = end;
    }
}

fn rows(text: &str) -> Vec<u32> {
    let table = table();
    let mut end = text.len().min(READ);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let (mut out, mut ends, mut word) = (Vec::new(), Vec::new(), String::new());
    let mut flush = |word: &mut String| {
        if !word.is_empty() {
            pieces(table, word, &mut ends, &mut out);
            word.clear();
        }
    };
    let mut before = ' ';
    let mut chars = text[..end].chars().peekable();
    while let Some(c) = chars.next() {
        // `mergeHTTPRanges` is read as `merge http ranges`.
        if c.is_ascii_uppercase()
            && (before.is_ascii_lowercase()
                || before.is_ascii_digit()
                || (before.is_ascii_uppercase()
                    && chars.peek().is_some_and(char::is_ascii_lowercase)))
        {
            flush(&mut word);
        }
        before = c;
        if c.is_ascii_alphanumeric() {
            word.push(c.to_ascii_lowercase());
        } else if c.is_whitespace() || c == '_' {
            flush(&mut word);
        } else if c.is_control() || c == '\u{FFFD}' {
        } else if c.is_ascii() || !c.is_alphanumeric() || ideograph(c) {
            // Punctuation, and scripts without spaces: one word each.
            flush(&mut word);
            word.push(c);
            flush(&mut word);
        } else {
            // Without its accents.
            let bare = c
                .nfd()
                .filter(|c| !unicode_normalization::char::is_combining_mark(*c));
            word.extend(bare.flat_map(char::to_lowercase));
        }
    }
    flush(&mut word);
    out
}

/// The pieces of a text, as numbers under [`PIECES`]: for a network taught apart
/// that reads the same words.
pub fn pieces_of(text: &str) -> Vec<u32> {
    rows(text)
}

/// Pieces known.
pub const PIECES: usize = 31_496;

fn ideograph(c: char) -> bool {
    matches!(u32::from(c), 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
}

/// Two numbers a byte, the low half first.
#[inline(always)]
fn halves(byte: u8) -> [i8; 2] {
    [((byte << 4) as i8) >> 4, (byte as i8) >> 4]
}

/// Adds `share` times a row to `sum`.
fn unpack(table: &Table, row: usize, share: f32, sum: &mut [f32]) {
    let scale = table.scales[row * 4..row * 4 + 4]
        .try_into()
        .expect("4 bytes");
    let weight = share * f32::from_le_bytes(scale);
    let packed = &table.rows[row * BYTES..(row + 1) * BYTES];
    for (sum, byte) in sum.chunks_exact_mut(2).zip(packed) {
        let [a, b] = halves(*byte);
        sum[0] += weight * f32::from(a);
        sum[1] += weight * f32::from(b);
    }
}

/// Adds the rows of `text` to `sum`, `share` times each.
fn add(table: &Table, text: &str, share: f32, sum: &mut [f32; DIMS]) {
    let mut rows = rows(text);
    rows.sort_unstable();
    for same in rows.chunk_by(|a, b| a == b) {
        // Said ten times is not ten times as much.
        let weight = share * (same.len() as f32).sqrt();
        unpack(table, same[0] as usize, weight, sum);
    }
}

/// The last words of a path, without the extension.
fn place(path: &str) -> String {
    let stem = path.rsplit_once('.').map_or(path, |p| p.0);
    let words = stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty());
    let words: Vec<&str> = words.collect();
    words[words.len().saturating_sub(3)..].join(" ")
}

impl Meaning {
    /// Of a question: a sentence, or code written apart.
    pub fn of(text: &str) -> Self {
        let mut sum = [0f32; DIMS];
        add(table(), text, 1.0, &mut sum);
        Self::small(&sum)
    }

    /// Of a function where it is.
    pub fn of_function(parts: &Parts) -> Self {
        let (table, mut sum) = (table(), [0f32; DIMS]);
        let texts = [
            parts.code,
            parts.comment,
            parts.holder,
            &place(parts.path),
            parts.name,
        ];
        for (text, share) in texts.iter().zip(table.parts) {
            add(table, text, share, &mut sum);
        }
        Self::small(&sum)
    }

    fn small(sum: &[f32; DIMS]) -> Self {
        let most = sum.iter().fold(0f32, |m, x| m.max(x.abs()));
        let mut out = [0; BYTES];
        if most > 0.0 {
            let small = |x: f32| (x / most * 7.0).round() as i8 as u8 & 15;
            for (byte, two) in out.iter_mut().zip(sum.chunks_exact(2)) {
                *byte = small(two[0]) | small(two[1]) << 4;
            }
        }
        Self(out)
    }

    /// Its numbers, from -7 to 7, one a byte: faster to compare many times.
    pub fn wide(&self) -> Box<[i8; DIMS]> {
        let mut numbers = Box::new([0; DIMS]);
        for (two, byte) in numbers.chunks_exact_mut(2).zip(self.0) {
            two.copy_from_slice(&halves(byte));
        }
        numbers
    }

    pub fn query(&self) -> Query {
        let (mut even, mut odd) = ([0; BYTES], [0; BYTES]);
        for ((e, o), byte) in even.iter_mut().zip(&mut odd).zip(self.0) {
            [*e, *o] = halves(byte);
        }
        Query {
            length: (dots(&even, &odd, &self.0).1 as f32).sqrt(),
            even,
            odd,
        }
    }
}

/// A meaning ready to be compared with many.
pub struct Query {
    even: [i8; BYTES],
    odd: [i8; BYTES],
    length: f32,
}

/// The product of two meanings, and of the second with itself. Written for several bytes to be done at once:
/// a sum of 64 of them holds in 16 bits.
#[inline(always)]
fn dots(even: &[i8; BYTES], odd: &[i8; BYTES], other: &[u8; BYTES]) -> (i32, i32) {
    let (mut dot, mut own) = (0, 0);
    for ((even, odd), other) in even.chunks_exact(64).zip(odd.chunks_exact(64)).zip(other.chunks_exact(64)) {
        let (mut d, mut o) = (0i16, 0i16);
        for ((x, y), byte) in even.iter().zip(odd).zip(other) {
            let [a, b] = halves(*byte).map(i16::from);
            d += i16::from(*x) * a + i16::from(*y) * b;
            o += a * a + b * b;
        }
        dot += i32::from(d);
        own += i32::from(o);
    }
    (dot, own)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn wide_dots(even: &[i8; BYTES], odd: &[i8; BYTES], other: &[u8; BYTES]) -> (i32, i32) {
    dots(even, odd, other)
}

fn fast_dots(even: &[i8; BYTES], odd: &[i8; BYTES], other: &[u8; BYTES]) -> (i32, i32) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the processor was just asked.
        return unsafe { wide_dots(even, odd, other) };
    }
    dots(even, odd, other)
}

impl Query {
    /// From -1 to 1; 0 when either says nothing.
    pub fn alike(&self, other: &Meaning) -> f32 {
        let (dot, own) = fast_dots(&self.even, &self.odd, &other.0);
        if dot == 0 {
            return 0.0;
        }
        dot as f32 / (self.length * (own as f32).sqrt())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sentence_is_closer_to_the_code_that_does_it() {
        let query = Meaning::of("read a json file").query();
        let right =
            Meaning::of("def load(path):\n    with open(path) as f:\n        return json.load(f)");
        let wrong = Meaning::of("def area(w, h):\n    return w * h");
        assert!(query.alike(&right) > query.alike(&wrong) + 0.1);
        assert!((right.query().alike(&right) - 1.0).abs() < 1e-5);
        assert_eq!(query.alike(&Meaning::of("")), 0.0);
    }

    #[test]
    fn wide_registers_find_the_same_likeness() {
        let mut state = 7u32;
        let mut any = || {
            Meaning(std::array::from_fn(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (state >> 16) as u8
            }))
        };
        for (a, b) in [(any(), any()), (any(), Meaning([0x88; BYTES])), (Meaning([0x88; BYTES]), Meaning([0x88; BYTES]))] {
            let slow: i32 = a.wide().iter().zip(b.wide().iter()).map(|(x, y)| i32::from(*x) * i32::from(*y)).sum();
            let own: i32 = b.wide().iter().map(|x| i32::from(*x) * i32::from(*x)).sum();
            let q = a.query();
            assert_eq!(fast_dots(&q.even, &q.odd, &b.0), (slow, own));
            assert_eq!(dots(&q.even, &q.odd, &b.0), (slow, own));
        }
    }

    #[test]
    fn any_text_is_read() {
        for text in [
            "é\u{301}\u{0}日本語 naïve",
            "\u{FFFD}",
            &"a".repeat(9000),
            &"é".repeat(3000),
        ] {
            Meaning::of(text);
        }
        assert_eq!(rows("naïve Straße"), rows("naive straße"));
        assert_eq!(
            rows("mergeHTTPRanges2D_of"),
            rows("merge http ranges2 d of")
        );
    }
}
