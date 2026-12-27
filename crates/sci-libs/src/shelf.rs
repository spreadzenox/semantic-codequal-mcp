//! The functions of one package, ready to be searched as they lie on disk:
//! nothing is built when a project opens the forty packages it uses.
use crate::api::{full, last, Entry};
use sci_find::terms::{self, Field, Terms};
use sci_find::{Doc, Weights};
use sci_meaning::{Meaning, BYTES};
use std::collections::BTreeMap;

const MAGIC: &[u8; 8] = b"scilib\0\x04";

/// Which text of a function is searched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// Its name, its signature and its documentation.
    Said = 0,
    /// Its body, for packages that come with their source.
    Does = 1,
}

/// Numbers of four bytes, one after the other.
#[derive(Clone, Copy, Default)]
struct Row {
    at: usize,
    len: usize,
}

#[derive(Default, Clone, Copy)]
struct Words {
    lengths: Row,
    terms: Row,
    starts: Row,
    /// Function in the high 24 bits, count in the others.
    seen: Row,
    /// Row of the meaning of each function, 0 for none.
    rows: Row,
    meanings: usize,
}

/// The file, read as it is asked for, or bytes not written yet.
pub enum Bytes {
    File(memmap2::Mmap),
    Own(Vec<u8>),
}

impl std::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Self::File(m) => m,
            Self::Own(v) => v,
        }
    }
}

pub struct Shelf {
    bytes: Bytes,
    len: usize,
    total: [f32; 2],
    words: [Words; 2],
    /// Function in the high 24 bits, its place among those that answer in the
    /// others, for each way to ask; then the meanings of those.
    needs: Row,
    needed: usize,
    offsets: Row,
    text: usize,
}

fn terms_said(e: &Entry) -> Terms {
    // The name counts as a title, and as words like the rest.
    let mut bag: BTreeMap<(u32, Field), u16> = BTreeMap::new();
    let all = terms::of_words(&e.said());
    let own = terms::of_words(e.last());
    for (term, field, n) in all.into_iter().filter(|t| t.1 != Field::Title).chain(own.into_iter().filter(|t| t.1 == Field::Title)) {
        *bag.entry((term, field)).or_insert(0) += n;
    }
    bag.into_iter().map(|((t, f), n)| (t, f, n)).collect()
}

pub fn build(entries: &[Entry]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let put = |out: &mut Vec<u8>, row: &[u32]| {
        out.extend((row.len() as u32).to_le_bytes());
        row.iter().for_each(|x| out.extend(x.to_le_bytes()));
    };
    out.extend((entries.len() as u32).to_le_bytes());
    for what in [What::Said, What::Does] {
        let mut postings: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        let (mut lengths, mut rows, mut meanings) = (Vec::new(), Vec::new(), Vec::new());
        for (doc, e) in entries.iter().enumerate() {
            let terms = if what == What::Said { terms_said(e) } else { e.does.clone() };
            lengths.push(terms.iter().map(|t| u32::from(t.2)).sum());
            for (term, _, n) in &terms {
                postings.entry(*term).or_default().push((doc as u32) << 8 | u32::from((*n).min(255)));
            }
            let meaning = if what == What::Said { Some(Meaning::of(&e.said()).0.to_vec()) } else { e.does_meaning.clone() };
            rows.push(meaning.map_or(0, |m| {
                meanings.extend(m);
                (meanings.len() / BYTES) as u32
            }));
        }
        let mut starts = vec![0];
        starts.extend(postings.values().scan(0, |at, v| {
            *at += v.len() as u32;
            Some(*at)
        }));
        out.extend(lengths.iter().sum::<u32>().to_le_bytes());
        put(&mut out, &lengths);
        put(&mut out, &postings.keys().copied().collect::<Vec<_>>());
        put(&mut out, &starts);
        put(&mut out, &postings.into_values().flatten().collect::<Vec<_>>());
        put(&mut out, &rows);
        out.extend((meanings.len() as u32).to_le_bytes());
        out.extend(meanings);
    }
    let (mut needs, mut needed) = (Vec::new(), Vec::new());
    for (doc, e) in entries.iter().enumerate() {
        for (place, phrases) in &e.asked {
            for phrase in phrases.split("; ") {
                needs.push((doc as u32) << 8 | u32::from(*place));
                needed.extend(Meaning::of(phrase).0);
            }
        }
    }
    put(&mut out, &needs);
    out.extend(needed);
    let (mut offsets, mut text) = (vec![0], Vec::new());
    for e in entries {
        text.extend(postcard::to_stdvec(&Entry { does_meaning: None, ..e.clone() }).expect("plain data"));
        offsets.push(text.len() as u32);
    }
    put(&mut out, &offsets);
    out.extend(text);
    out
}

impl Shelf {
    /// `None` for a file cut short or written by another version.
    pub fn open(path: &std::path::Path) -> Option<Self> {
        let file = std::fs::File::open(path).ok()?;
        // SAFETY: these files are written apart and renamed, never changed.
        let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
        Self::over(Bytes::File(map))
    }

    pub fn of(bytes: Vec<u8>) -> Option<Self> {
        Self::over(Bytes::Own(bytes))
    }

    fn over(bytes: Bytes) -> Option<Self> {
        let number = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize);
        if !bytes.starts_with(MAGIC) {
            return None;
        }
        let len = number(8)?;
        let mut at = 12;
        let row = |at: &mut usize| -> Option<Row> {
            let row = Row { at: *at + 4, len: number(*at)? };
            *at = row.at + 4 * row.len;
            (*at <= bytes.len()).then_some(row)
        };
        let (mut words, mut total) = ([Words::default(); 2], [0.0; 2]);
        for (w, total) in words.iter_mut().zip(&mut total) {
            *total = number(at)? as f32;
            at += 4;
            *w = Words { lengths: row(&mut at)?, terms: row(&mut at)?, starts: row(&mut at)?, seen: row(&mut at)?, rows: row(&mut at)?, meanings: at + 4 };
            at = w.meanings + number(at)?;
            if w.lengths.len != len || w.rows.len != len || w.starts.len != w.terms.len + 1 {
                return None;
            }
        }
        let needs = row(&mut at)?;
        let needed = at;
        at += needs.len * BYTES;
        let offsets = row(&mut at)?;
        if offsets.len != len + 1 {
            return None;
        }
        Some(Self { bytes, len, total, words, needs, needed, offsets, text: at })
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn bytes(&self) -> usize {
        self.bytes.len()
    }

    fn row(&self, row: Row) -> impl ExactSizeIterator<Item = u32> + '_ {
        self.bytes[row.at..row.at + 4 * row.len].chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")))
    }

    fn at(&self, row: Row, i: usize) -> u32 {
        let at = row.at + 4 * i;
        self.bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().expect("4 bytes")))
    }

    pub fn entry(&self, i: usize) -> Entry {
        let (from, to) = (self.at(self.offsets, i) as usize, self.at(self.offsets, i + 1) as usize);
        let bytes = self.bytes.get(self.text + from..self.text + to).unwrap_or(&[]);
        postcard::from_bytes(bytes).unwrap_or_default()
    }

    pub fn meaning(&self, what: What, i: usize) -> Option<Meaning> {
        let w = self.words[what as usize];
        let row = (self.at(w.rows, i) as usize).checked_sub(1)?;
        let at = w.meanings + row * BYTES;
        Some(Meaning(self.bytes.get(at..at + BYTES)?.try_into().ok()?))
    }

    /// How close the nearest way to ask for a function is, and the place of the
    /// function among those that answer it.
    fn needs(&self, asked: &[&sci_meaning::Query]) -> BTreeMap<usize, (f32, u8)> {
        let mut out = BTreeMap::new();
        for (i, need) in self.row(self.needs).enumerate() {
            let at = self.needed + i * BYTES;
            let Some(m) = self.bytes.get(at..at + BYTES).and_then(|b| b.try_into().ok()).map(Meaning) else { break };
            let close = asked.iter().map(|q| q.alike(&m)).fold(0.0, f32::max);
            let best = out.entry((need >> 8) as usize).or_insert((0.0, 0));
            if close > best.0 {
                *best = (close, need as u8);
            }
        }
        out
    }

    /// The functions that say `term`, with how often.
    fn seen(&self, what: What, term: u32) -> impl ExactSizeIterator<Item = (usize, f32)> + '_ {
        let w = self.words[what as usize];
        let (mut lo, mut hi) = (0, w.terms.len);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.at(w.terms, mid) < term { lo = mid + 1 } else { hi = mid }
        }
        let known = lo < w.terms.len && self.at(w.terms, lo) == term;
        let (from, to) = if known { (self.at(w.starts, lo) as usize, self.at(w.starts, lo + 1) as usize) } else { (0, 0) };
        let to = to.clamp(from.min(w.seen.len), w.seen.len);
        self.row(Row { at: w.seen.at + 4 * from.min(to), len: to - from.min(to) }).map(|x| ((x >> 8) as usize, (x & 255) as f32))
    }
}

/// Several packages searched as one: a rare word is rare in all of them.
pub struct Shelves<'a> {
    pub list: Vec<&'a Shelf>,
    /// Number of the first function of each.
    first: Vec<usize>,
    len: usize,
    average: [f32; 2],
}

impl<'a> Shelves<'a> {
    pub fn new(list: Vec<&'a Shelf>) -> Self {
        let mut len = 0;
        let first = list
            .iter()
            .map(|s| {
                len += s.len();
                len - s.len()
            })
            .collect();
        let average = [0, 1].map(|w| (list.iter().map(|s| s.total[w]).sum::<f32>() / len.max(1) as f32).max(1.0));
        Self { list, first, len, average }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Package and number inside it.
    pub fn place(&self, doc: Doc) -> (usize, usize) {
        let shelf = self.first.partition_point(|f| *f <= doc as usize).saturating_sub(1);
        // Empty packages start where the next one does.
        (shelf, doc as usize - self.first[shelf])
    }

    /// Number of the first function of a package.
    pub fn first(&self, shelf: usize) -> usize {
        self.first[shelf]
    }

    pub fn entry(&self, doc: Doc) -> Entry {
        let (shelf, i) = self.place(doc);
        self.list[shelf].entry(i)
    }

    pub fn meaning(&self, what: What, doc: Doc) -> Option<Meaning> {
        let (shelf, i) = self.place(doc);
        self.list[shelf].meaning(what, i)
    }

    /// The function people write `slices.Contains`, whatever its full path.
    pub fn named(&self, name: &str) -> Option<Doc> {
        let own = terms::of_words(last(name));
        let near = sci_find::best(self.scores(What::Said, &own), 200, |_, s| s > 0.0);
        let is = |e: &Entry| {
            let from = last(e.from.trim_matches(['<', '>']).trim_end_matches(".h")).to_owned();
            [full(e), format!("{from}.{}", e.name)].iter().any(|f| f.strip_suffix(name).is_some_and(|rest| rest.is_empty() || rest.ends_with('.')))
        };
        near.into_iter().map(|d| d.0).filter(|d| is(&self.entry(*d))).min_by_key(|d| full(&self.entry(*d)).len())
    }

    fn idf(&self, seen: usize) -> f32 {
        let (n, seen) = (self.len as f32, seen as f32);
        (1.0 + (n - seen + 0.5) / (seen + 0.5)).ln()
    }

    pub fn weight(&self, what: What, term: u32) -> f32 {
        self.idf(self.list.iter().map(|s| s.seen(what, term).len()).sum())
    }

    /// How much of `query` each function says, from 0 to 1.
    pub fn scores(&self, what: What, query: &Terms) -> Vec<f32> {
        let Weights { k1, b, .. } = Weights::default();
        let average = self.average[what as usize];
        let mut out = vec![0f32; self.len];
        let length: f32 = query.iter().map(|t| f32::from(t.2)).sum();
        let own = k1 * (1.0 - b + b * length / average);
        let mut most = f32::MIN_POSITIVE;
        for (term, _, n) in query {
            let known: Vec<_> = self.list.iter().map(|s| s.seen(what, *term)).collect();
            let count: usize = known.iter().map(ExactSizeIterator::len).sum();
            if count == 0 {
                continue;
            }
            let gain = self.idf(count) * f32::from((*n).min(3)).sqrt();
            most += gain * f32::from(*n) * (k1 + 1.0) / (f32::from(*n) + own);
            for ((shelf, first), seen) in self.list.iter().zip(&self.first).zip(known) {
                let lengths = shelf.words[what as usize].lengths;
                for (doc, n) in seen {
                    let norm = k1 * (1.0 - b + b * shelf.at(lengths, doc) as f32 / average);
                    if let Some(slot) = out.get_mut(first + doc) {
                        *slot += gain * n * (k1 + 1.0) / (n + norm);
                    }
                }
            }
        }
        out.iter_mut().for_each(|s| *s = (*s / most).min(1.0));
        out
    }

    /// How close each function is to what people ask when they need it.
    pub fn needs(&self, asked: &[&sci_meaning::Query]) -> BTreeMap<Doc, (f32, u8)> {
        let all = self.list.iter().zip(&self.first);
        all.flat_map(|(s, first)| s.needs(asked).into_iter().map(move |(i, n)| ((first + i) as Doc, n))).filter(|n| (n.0 as usize) < self.len).collect()
    }

    /// How close each function is to a text, from -1 to 1. Shared between the
    /// cores: a large project has 70,000 library functions.
    pub fn alike(&self, what: What, text: &sci_meaning::Query) -> Vec<f32> {
        let mut out = vec![0.0; self.len];
        let cores = std::thread::available_parallelism().map_or(1, usize::from).min(8);
        let share = self.len.div_ceil(cores).max(4096);
        std::thread::scope(|s| {
            for (n, part) in out.chunks_mut(share).enumerate() {
                s.spawn(move || {
                    for (i, close) in part.iter_mut().enumerate() {
                        *close = self.meaning(what, (n * share + i) as Doc).map_or(0.0, |m| text.alike(&m));
                    }
                });
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, about: &str) -> Entry {
        Entry { name: name.into(), from: "m".into(), about: about.into(), ..Entry::default() }
    }

    #[test]
    fn what_is_written_is_found_again() {
        let a = Shelf::of(build(&[entry("pairwise", "Successive overlapping pairs."), entry("chain", "One iterable after the other.")])).unwrap();
        let empty = Shelf::of(build(&[])).unwrap();
        let b = Shelf::of(build(&[entry("dedent", "Remove common leading whitespace.")])).unwrap();
        let all = Shelves::new(vec![&a, &empty, &b]);
        assert_eq!((all.named("m.dedent"), all.named("dedent"), all.named("other.dedent")), (Some(2), Some(2), None));
        assert_eq!((all.len(), all.entry(2).name.as_str(), all.place(2)), (3, "dedent", (2, 0)));
        let scores = all.scores(What::Said, &terms::of_words("remove the leading whitespace"));
        assert!(scores[2] > 0.5 && scores[0] == 0.0, "{scores:?}");
        assert!(all.needs(&[&Meaning::of("window").query()]).is_empty());
        assert!(all.meaning(What::Does, 0).is_none() && all.meaning(What::Said, 0).is_some());
    }

    #[test]
    fn a_function_is_found_by_the_nearest_way_to_ask_for_it() {
        let mut e = entry("chunk", "Slices of the sequence.");
        e.asked = vec![(1, "split a list into batches; group items by size".into()), (0, "tile a matrix".into())];
        let shelf = Shelf::of(build(&[entry("chain", ""), e])).unwrap();
        let all = Shelves::new(vec![&shelf]);
        let near = all.needs(&[&Meaning::of("split a list into batches").query()]);
        assert!(near.len() == 1 && near[&1].0 > 0.95 && near[&1].1 == 1, "{near:?}");
    }

    #[test]
    fn a_damaged_file_is_refused_or_harmless() {
        let pairwise = Entry { asked: vec![(0, "each with the next; sliding window".into())], ..entry("pairwise", "Successive pairs.") };
        let good = build(&[pairwise, entry("chain", "")]);
        for cut in 0..good.len() {
            assert!(Shelf::of(good[..cut].to_vec()).is_none_or(|s| s.entry(0) == Entry::default() || s.len() == 2));
        }
        for i in 8..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 0xff;
            if let Some(s) = Shelf::of(bad) {
                let all = Shelves::new(vec![&s]);
                all.scores(What::Said, &terms::of_words("pairwise pairs chain"));
                all.needs(&[&Meaning::of("pairs").query()]);
                (0..s.len().min(5)).for_each(|i| drop((s.entry(i), s.meaning(What::Said, i))));
            }
        }
    }
}
