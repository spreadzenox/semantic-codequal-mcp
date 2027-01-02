//! What a question asks for, beside what each function of the standard
//! libraries is for, both as [`WIDE_OUT`] small numbers.
//!
//! The functions were read once, by a large model taught on the questions
//! people asked and the functions their answers name: only its vectors are
//! here. The question is read by a network of 0.3 million weights and a table
//! of pieces, taught to say what the large model would. See `NOTICE`.
use sci_meaning::net::{shares, unit, File, Layer, Linear, Norm};
use sci_uast::Lang;
use std::sync::OnceLock;

/// Numbers of a vector, two a byte.
pub const WIDE_OUT: usize = 256;
pub const BYTES: usize = WIDE_OUT / 2;
const WIDE: usize = 128;
const LAYERS: usize = 3;
const HEADS: usize = 4;
/// Pieces read of a question, as when it was taught.
const QUESTION: usize = 48;
/// In the order of the languages the network was taught. Swift has no trained row.
const LANGS: [Lang; 10] = [Lang::Python, Lang::JavaScript, Lang::TypeScript, Lang::Go, Lang::Rust, Lang::C, Lang::Cpp, Lang::CSharp, Lang::Ruby, Lang::Php];
const NONE: u16 = u16::MAX;

struct Net {
    /// From a piece of `sci-meaning` to a row of this table.
    row: Vec<u16>,
    /// What a number of a row is worth, then how much the row counts alone.
    scales: Vec<f32>,
    gates: Vec<f32>,
    rows: &'static [u8],
    langs: Vec<f32>,
    first: Norm,
    layers: [Layer; LAYERS],
    share: Linear,
    turn: Linear,
    flat: Linear,
}

/// The vectors of a standard library, in the order of its functions.
type Vectors = (Lang, &'static [u8]);
static STANDARD: &[Vectors] = &[
    (Lang::Python, include_bytes!("../std/python.near")),
    (Lang::TypeScript, include_bytes!("../std/typescript.near")),
    (Lang::Go, include_bytes!("../std/go.near")),
    (Lang::Rust, include_bytes!("../std/rust.near")),
    (Lang::C, include_bytes!("../std/c.near")),
    (Lang::CSharp, include_bytes!("../std/csharp.near")),
    (Lang::Ruby, include_bytes!("../std/ruby.near")),
    (Lang::Php, include_bytes!("../std/php.near")),
];

static OTHER: OnceLock<(&'static [u8], Vec<Vectors>)> = OnceLock::new();

/// Reads `near.bin` and the vectors of this directory instead: for the examples
/// that measure what was taught without a part of the libraries. To be called
/// before the first question.
pub fn read_from(dir: &std::path::Path) -> std::io::Result<()> {
    let read = |name: &str| std::fs::read(dir.join(name)).map(|b| &*b.leak());
    let vectors = STANDARD.iter().map(|s| Ok((s.0, read(&format!("{}.near", s.0.word()))?))).collect::<std::io::Result<_>>()?;
    let _ = OTHER.set((read("near.bin")?, vectors));
    Ok(())
}

/// The standard library of a language: the vectors of its functions, one after
/// the other, then a bit for each. Both are empty for the other languages.
fn split(lang: Lang) -> (&'static [u8], &'static [u8]) {
    let list = OTHER.get().map_or(STANDARD, |o| &o.1);
    let file = list.iter().find(|s| s.0 == lang.family()).map_or(&[][..], |s| s.1);
    file.split_at(file.len() * 8 / (8 * BYTES + 1) * BYTES)
}

pub fn vectors(lang: Lang) -> &'static [u8] {
    split(lang).0
}

/// Whether a question the vectors were taught with asks for this function of
/// the standard library. Nobody could ask yet for the youngest ones.
pub fn known(lang: Lang, i: usize) -> bool {
    split(lang).1.get(i / 8).is_some_and(|b| b >> (i % 8) & 1 == 1)
}

fn net() -> &'static Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| {
        let bytes = OTHER.get().map_or(include_bytes!("near.bin").as_slice(), |o| o.0);
        let (count, bytes) = bytes.split_at(4);
        let count = u32::from_le_bytes(count.try_into().expect("4 bytes")) as usize;
        let (row, bytes) = bytes.split_at(2 * sci_meaning::PIECES);
        let row = row.chunks_exact(2).map(|b| u16::from_le_bytes(b.try_into().expect("2 bytes"))).collect();
        let (rows, bytes) = bytes.split_at(count * WIDE / 2);
        let mut f = File(bytes);
        let net = Net {
            row,
            rows,
            scales: f.floats(count),
            gates: f.floats(count),
            langs: f.floats(LANGS.len() * WIDE),
            first: f.norm(WIDE),
            layers: std::array::from_fn(|_| f.layer(WIDE)),
            share: f.linear(HEADS, WIDE),
            turn: f.linear(WIDE_OUT, HEADS * WIDE),
            flat: f.linear(WIDE_OUT, WIDE),
        };
        assert!(f.0.is_empty());
        net
    })
}

fn halves(byte: u8) -> [i8; 2] {
    [((byte << 4) as i8) >> 4, (byte as i8) >> 4]
}

/// What a question asks for; nothing when no word of it is known.
pub fn asked(text: &str, lang: Lang) -> Option<Vec<f32>> {
    let net = net();
    let place = LANGS.iter().position(|l| *l == lang)?;
    let rows = sci_meaning::pieces_of(text).into_iter().take(QUESTION).map(|p| net.row[p as usize]).filter(|r| *r != NONE);
    let rows: Vec<usize> = rows.map(usize::from).collect();
    if rows.is_empty() {
        return None;
    }
    let mut read = Vec::with_capacity(rows.len() * WIDE);
    let mut alone = vec![0f32; WIDE];
    for row in &rows {
        let packed = &net.rows[row * WIDE / 2..(row + 1) * WIDE / 2];
        read.extend(packed.iter().flat_map(|b| halves(*b)).map(|x| f32::from(x) * net.scales[*row]));
        let piece = &read[read.len() - WIDE..];
        alone.iter_mut().zip(piece).for_each(|(a, x)| *a += x * net.gates[*row]);
    }
    let few = 1.0 / (rows.len() as f32).sqrt();
    alone.iter_mut().for_each(|x| *x *= few);
    for piece in read.chunks_exact_mut(WIDE) {
        piece.iter_mut().zip(&net.langs[place * WIDE..]).for_each(|(x, l)| *x += l);
    }
    net.first.apply(&mut read);
    net.layers.iter().for_each(|l| l.apply(&mut read));
    let each = net.share.of(&read);
    let mut heads = Vec::with_capacity(HEADS * WIDE);
    for head in 0..HEADS {
        let share = shares(each.iter().skip(head).step_by(HEADS).copied().collect());
        let mut sum = vec![0f32; WIDE];
        for (piece, share) in read.chunks_exact(WIDE).zip(share) {
            sum.iter_mut().zip(piece).for_each(|(s, x)| *s += x * share);
        }
        heads.extend(sum);
    }
    let mut out = net.turn.of(&heads);
    out.iter_mut().zip(net.flat.of(&alone)).for_each(|(o, x)| *o += x);
    unit(&mut out);
    Some(out)
}

/// How close each function is to what is asked, from -1 to 1. `vectors`: of the
/// functions, one after the other.
pub fn alike(asked: &[f32], vectors: &[u8]) -> Vec<f32> {
    // Whole numbers: the same sum in any order.
    let small: Vec<i32> = asked.iter().map(|x| (x * 4096.0).round() as i32).collect();
    let own = small.iter().map(|x| (*x as f32) * (*x as f32)).sum::<f32>().sqrt().max(1.0);
    let of = |vector: &[u8]| {
        let (mut dot, mut length) = (0i32, 0i32);
        for (two, byte) in small.chunks_exact(2).zip(vector) {
            let [a, b] = halves(*byte).map(i32::from);
            dot += two[0] * a + two[1] * b;
            length += a * a + b * b;
        }
        dot as f32 / (own * (length as f32).sqrt().max(1.0))
    };
    vectors.chunks_exact(BYTES).map(of).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `packs/build.sh` makes the functions, `bench/v4/libs/near` the vectors:
    /// the second is to be run again after the first.
    #[test]
    fn each_function_has_its_vector() {
        for (lang, pack) in crate::STANDARD {
            let functions = crate::unpack(pack).unwrap();
            if matches!(*lang, Lang::Java | Lang::Swift) {
                continue; // The network was not taught these: their functions are found by their words.
            }
            assert_eq!((vectors(*lang).len(), split(*lang).1.len()), (functions.len() * BYTES, functions.len().div_ceil(8)), "{lang:?}");
        }
        let python = crate::unpack(crate::STANDARD[0].1).unwrap();
        let known_ = |name: &str| known(Lang::Python, python.iter().position(|e| crate::api::full(e) == name).unwrap());
        assert!(known_("itertools.islice") && !known_("itertools.batched"));
    }

    #[test]
    fn the_nearest_function_is_the_one_asked_for() {
        let python = crate::unpack(crate::STANDARD[0].1).unwrap();
        for (question, right) in [("split a string on a separator", "str.split"), ("parse command line arguments", "ArgumentParser.parse_args"), ("run a shell command and read its output", "check_output"), ("make every combination of a list", "combinations")] {
            let near = alike(&asked(question, Lang::Python).unwrap(), vectors(Lang::Python));
            let mut order: Vec<usize> = (0..near.len()).collect();
            order.sort_by(|a, b| near[*b].total_cmp(&near[*a]));
            assert!(order[..5].iter().any(|i| python[*i].name == right), "{question}: {:?}", order[..5].iter().map(|i| &python[*i].name).collect::<Vec<_>>());
        }
        assert!(asked("", Lang::Python).is_none());
    }
}
