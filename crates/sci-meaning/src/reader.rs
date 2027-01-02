//! A second look at the few functions found first: their words in order, each
//! beside the words of the question. 0.2 million weights, taught with the table.
use crate::net::{exp, gelu, product, shares, sum, unit, File, Layer, Linear, Norm};
use crate::{rows, table, unpack, Parts, Table, DIMS};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};

const WIDE: usize = 128;
const LAYERS: usize = 2;
/// Pieces read of a question and of a function, as when it was taught.
const QUESTION: usize = 160;
const FUNCTION: usize = 160;
const KERNELS: usize = 24;
const HIDDEN: usize = 48;

static FILE: &[u8] = include_bytes!("reader.bin");

struct Net {
    /// Mean length of a row of the table.
    length: f32,
    /// Added to the pieces of a sentence, of code.
    kinds: [Vec<f32>; 2],
    narrow: Linear,
    first: Norm,
    layers: [Layer; LAYERS],
    ask: Linear,
    weigh_ask: Linear,
    weigh: Linear,
    gist_ask: Linear,
    gist: Linear,
    share_ask: Linear,
    share: Linear,
    kernels: Linear,
    hidden: Linear,
    out: Linear,
}

fn net() -> &'static Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| {
        let mut f = File(FILE);
        let net = Net {
            length: f.floats(1)[0],
            kinds: [f.floats(DIMS), f.floats(DIMS)],
            narrow: f.linear(WIDE, DIMS),
            first: f.norm(WIDE),
            layers: std::array::from_fn(|_| f.layer(WIDE)),
            ask: f.linear(WIDE, WIDE),
            weigh_ask: f.linear(1, WIDE),
            weigh: f.linear(1, WIDE),
            gist_ask: f.linear(WIDE, WIDE),
            gist: f.linear(WIDE, WIDE),
            share_ask: f.linear(1, WIDE),
            share: f.linear(1, WIDE),
            kernels: f.linear(KERNELS, 3),
            hidden: f.linear(HIDDEN, KERNELS + 4),
            out: f.linear(1, HIDDEN),
        };
        assert!(f.0.is_empty());
        net
    })
}

/// One vector for the whole text.
fn gist(pieces: &[f32], turn: &Linear, share: &Linear) -> Vec<f32> {
    let mut out = vec![0.0; WIDE];
    for (row, share) in turn
        .of(pieces)
        .chunks_exact(WIDE)
        .zip(shares(share.of(pieces)))
    {
        out.iter_mut().zip(row).for_each(|(o, v)| *o += v * share);
    }
    unit(&mut out);
    out
}

/// Pieces as the network takes them, `kind` added.
fn narrow(net: &Net, table: &Table, rows: &[u32], kind: Option<&[f32]>) -> Vec<f32> {
    let mut x = vec![0.0; rows.len() * DIMS];
    for (out, row) in x.chunks_exact_mut(DIMS).zip(rows) {
        unpack(table, *row as usize, 1.0 / net.length, out);
        if let Some(kind) = kind {
            out.iter_mut().zip(kind).for_each(|(o, k)| *o += k);
        }
    }
    net.narrow.of(&x)
}

/// Each piece with what its neighbours make of it.
fn read(net: &Net, mut x: Vec<f32>) -> Vec<f32> {
    net.first.apply(&mut x);
    net.layers.iter().for_each(|l| l.apply(&mut x));
    x
}

/// A function as it is read beside any question.
struct Candidate {
    read: Vec<f32>,
    /// Of what each piece is worth, the logarithm.
    worth: Vec<f32>,
    gist: Vec<f32>,
}

/// Functions kept once read, of 80 KB at most: those a change resembles are the same from one question to the next.
const KEPT: usize = 400;

/// By their pieces, that say all there is to read.
fn candidates() -> MutexGuard<'static, HashMap<Vec<u32>, Arc<Candidate>>> {
    static KNOWN: LazyLock<Mutex<HashMap<Vec<u32>, Arc<Candidate>>>> = LazyLock::new(Mutex::default);
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// A question, read once for all its candidates.
pub struct Asked {
    pieces: Vec<f32>,
    shares: Vec<f32>,
    gist: Vec<f32>,
    /// Pieces of the candidates read so far: they share many.
    known: HashMap<u32, Vec<f32>>,
}

impl Asked {
    /// `None` when nothing was recognised.
    pub fn new(text: &str, is_code: bool) -> Option<Self> {
        let (net, mut rows) = (net(), rows(text));
        rows.truncate(QUESTION);
        if rows.is_empty() {
            return None;
        }
        let kind = &net.kinds[usize::from(is_code)];
        let read = read(net, narrow(net, table(), &rows, Some(kind)));
        let mut pieces = net.ask.of(&read);
        pieces.chunks_exact_mut(WIDE).for_each(unit);
        Some(Self {
            pieces,
            shares: shares(net.weigh_ask.of(&read)),
            gist: gist(&read, &net.gist_ask, &net.share_ask),
            known: HashMap::new(),
        })
    }

    /// What to add to the first score of a function that says `terms` of the
    /// question's terms (from 0 to 1) and is `alike` in meaning.
    pub fn correction(&mut self, function: &Parts, terms: f32, alike: f32) -> f32 {
        let net = net();
        let mut all = Vec::new();
        for text in [function.holder, function.comment, function.code] {
            if all.len() < FUNCTION {
                all.extend(rows(text));
            }
        }
        all.truncate(FUNCTION);
        if all.is_empty() {
            return 0.0;
        }
        let known = candidates().get(&all).cloned();
        let candidate = known.unwrap_or_else(|| {
            let read = Arc::new(self.candidate(net, &all));
            let mut kept = candidates();
            if kept.len() >= KEPT {
                kept.clear();
            }
            kept.insert(all.clone(), read.clone());
            read
        });
        let Candidate { read, worth, gist } = &*candidate;
        let n = all.len();
        let mut same = vec![0.0; self.shares.len() * n];
        product(&self.pieces, read, WIDE, &mut same);
        let mut seen = Vec::with_capacity(self.shares.len() * 3);
        let mut each = vec![0.0; n];
        for row in same.chunks_exact(n) {
            seen.push(
                row.iter()
                    .zip(worth)
                    .fold(f32::MIN, |m, (s, w)| m.max(s + w * 0.02)),
            );
            for sharp in [20.0, 5.0] {
                // A likeness is at most 1, a logarithm of a share at most 0.
                for ((e, s), w) in each.iter_mut().zip(row).zip(worth) {
                    *e = exp((s - 1.0) * sharp + w);
                }
                seen.push(1.0 + sum(&each).max(f32::MIN_POSITIVE).ln() / sharp);
            }
        }
        let mut known = [0.0; KERNELS + 4];
        for (row, share) in net
            .kernels
            .of(&seen)
            .chunks_exact(KERNELS)
            .zip(&self.shares)
        {
            known
                .iter_mut()
                .zip(row)
                .for_each(|(k, v)| *k += gelu(*v) * share);
        }
        let gists = self.gist.iter().zip(gist).map(|(a, b)| a * b).sum();
        known[KERNELS..].copy_from_slice(&[terms, alike, (n as f32).ln() / 5.0, gists]);
        let mut hidden = net.hidden.of(&known);
        hidden.iter_mut().for_each(|x| *x = gelu(*x));
        net.out.of(&hidden)[0]
    }

    /// What is read of a function, whatever the question.
    fn candidate(&mut self, net: &Net, all: &[u32]) -> Candidate {
        let mut new: Vec<u32> = all
            .iter()
            .copied()
            .filter(|r| !self.known.contains_key(r))
            .collect();
        new.sort_unstable();
        new.dedup();
        let narrowed = narrow(net, table(), &new, None);
        self.known.extend(
            new.iter()
                .copied()
                .zip(narrowed.chunks_exact(WIDE).map(<[f32]>::to_vec)),
        );
        let mut read = read(
            net,
            all.iter().flat_map(|r| &self.known[r]).copied().collect(),
        );
        let worth: Vec<f32> = net
            .weigh
            .of(&read)
            .iter()
            .map(|x| -exp(-x).ln_1p())
            .collect();
        let gist = gist(&read, &net.gist, &net.share);
        read.chunks_exact_mut(WIDE).for_each(unit);
        Candidate { read, worth, gist }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_right_candidate_gains_more() {
        let mut asked = Asked::new("read a json file and return what it holds", false).unwrap();
        let mut of = |code| {
            asked.correction(
                &Parts {
                    code,
                    ..Parts::default()
                },
                0.3,
                0.3,
            )
        };
        let right = of("def load(path):\n    with open(path) as f:\n        return json.load(f)");
        assert!(right > of("def area(w, h):\n    return w * h"));
        assert_eq!(of(""), 0.0);
        assert!(Asked::new(" ", true).is_none());
    }
}
