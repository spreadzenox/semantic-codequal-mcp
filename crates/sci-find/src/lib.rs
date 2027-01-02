//! Is there already a function for this?
//!
//! Every function becomes a bag of [`terms`]: the words of its names and
//! comments, what it calls, its operators, its shape. A draft is a query in
//! the same terms, ranked by BM25 with one weight per field. No model, no
//! vector: building the index reads each function once.
pub mod packed;
pub mod terms;
pub mod way;

use packed::Packed;
use std::collections::HashMap;
use std::sync::Arc;
use terms::{Field, Terms, FIELDS};

#[derive(Clone, Copy, Debug)]
pub struct Weights {
    pub field: [f32; FIELDS],
    pub k1: f32,
    pub b: f32,
}

impl Default for Weights {
    fn default() -> Self {
        Self {
            // Title, Word, Whole, Call, Operator, Shape, Constant
            field: [1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0],
            k1: 1.6,
            b: 0.8,
        }
    }
}

/// Function number inside an [`Index`].
pub type Doc = u32;

/// Postings made earlier, and what became of their documents.
struct Earlier {
    packed: Arc<Packed>,
    /// Today's number of each document; [`GONE`] when it has none.
    now: Vec<Doc>,
    /// Entries of the lists that belong to those gone.
    gone: HashMap<u32, u32>,
}

/// Number of a document that is no longer there.
pub const GONE: Doc = Doc::MAX;

#[derive(Default)]
struct Lists {
    earlier: Option<Earlier>,
    /// Of the documents that `earlier` does not know.
    postings: HashMap<u32, Vec<(Doc, u16)>>,
    lengths: Vec<f32>,
}

/// Cheap to clone: the lists are shared.
#[derive(Clone)]
pub struct Index {
    lists: Arc<Lists>,
    /// Entries, by term, of a document that is not to be counted.
    aside: Option<Arc<HashMap<u32, usize>>>,
    average: f32,
    weights: Weights,
}

impl Lists {
    fn add(&mut self, doc: Doc, terms: &Terms, weights: &Weights) {
        for (term, _, count) in terms {
            self.postings.entry(*term).or_default().push((doc, *count));
        }
        self.lengths[doc as usize] = packed::length(terms, weights);
    }

    fn settle(self, weights: Weights) -> Index {
        let average = self.lengths.iter().sum::<f32>() / self.lengths.len().max(1) as f32;
        Index { lists: Arc::new(self), aside: None, average: average.max(1.0), weights }
    }
}

impl Index {
    pub fn new<'a>(docs: impl IntoIterator<Item = &'a Terms>, weights: Weights) -> Self {
        let mut out = Lists::default();
        for (doc, terms) in docs.into_iter().enumerate() {
            out.lengths.push(0.0);
            out.add(doc as Doc, terms, &weights);
        }
        out.settle(weights)
    }

    /// The same index as [`Self::new`] on `count` documents, from lists made
    /// earlier. `now`: today's number of each document they hold; `gone`: the
    /// terms of those that have none; `new`: the documents they do not hold.
    pub fn over<'a>(
        packed: Arc<Packed>,
        now: Vec<Doc>,
        gone: impl IntoIterator<Item = &'a Terms>,
        new: impl IntoIterator<Item = (Doc, &'a Terms)>,
        count: usize,
        weights: Weights,
    ) -> Self {
        let mut lengths = vec![0.0; count];
        for (doc, length) in now.iter().zip(&packed.lengths).filter(|(doc, _)| **doc != GONE) {
            lengths[*doc as usize] = *length;
        }
        let mut less: HashMap<u32, u32> = HashMap::new();
        for (term, ..) in gone.into_iter().flatten() {
            *less.entry(*term).or_insert(0) += 1;
        }
        let mut out = Lists { earlier: Some(Earlier { packed, now, gone: less }), postings: HashMap::new(), lengths };
        new.into_iter().for_each(|(doc, terms)| out.add(doc, terms, &weights));
        out.settle(weights)
    }

    /// The same as if one of its functions, that says `terms`, were not written yet:
    /// how rare the words of a function are must not hang on whether it is in its file.
    /// It is still listed: `keep` leaves it out.
    pub fn without(&self, terms: &Terms) -> Self {
        let mut aside = HashMap::new();
        terms.iter().for_each(|(term, ..)| *aside.entry(*term).or_insert(0) += 1);
        let (n, own) = (self.len() as f32, packed::length(terms, &self.weights));
        let average = ((self.average * n - own) / (n - 1.0).max(1.0)).max(1.0);
        Self { aside: Some(Arc::new(aside)), average, ..self.clone() }
    }

    /// Functions that say a term: entries in its list.
    pub fn count(&self, term: u32) -> usize {
        let new = self.lists.postings.get(&term).map_or(0, Vec::len);
        let old = self.lists.earlier.as_ref().map_or(0, |e| {
            e.packed.count(term).saturating_sub(e.gone.get(&term).map_or(0, |n| *n as usize))
        });
        let aside = self.aside.as_ref().and_then(|a| a.get(&term)).copied().unwrap_or(0);
        (new + old).saturating_sub(aside)
    }

    /// Every function that says `term`, and how often.
    pub fn each(&self, term: u32, mut f: impl FnMut(Doc, u16)) {
        if let Some(e) = &self.lists.earlier {
            e.packed.each(term, |doc, n| match e.now.get(doc as usize) {
                None | Some(&GONE) => {}
                Some(doc) => f(*doc, n),
            });
        }
        self.lists.postings.get(&term).into_iter().flatten().for_each(|(doc, n)| f(*doc, *n));
    }

    pub fn len(&self) -> usize {
        self.lists.lengths.len() - usize::from(self.aside.is_some())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How much a term says here: the rarer, the more.
    pub fn weight(&self, term: u32) -> f32 {
        self.idf(self.count(term))
    }

    /// Score of a function that would say all of `query`, each term once per
    /// use, at an average length: what the others are measured against.
    pub fn most(&self, query: &Terms) -> f32 {
        let Weights { field, k1, b } = self.weights;
        let length: f32 = query
            .iter()
            .map(|(_, f, n)| field[*f as usize] * f32::from(*n))
            .sum();
        let norm = k1 * (1.0 - b + b * length / self.average);
        query
            .iter()
            .filter(|(term, ..)| self.count(*term) > 0)
            .map(|(term, f, n)| {
                let seen = f32::from(*n);
                let gain = field[*f as usize] * self.weight(*term) * seen.min(3.0).sqrt();
                gain * seen * (k1 + 1.0) / (seen + norm)
            })
            .sum()
    }

    fn idf(&self, seen: usize) -> f32 {
        let (n, seen) = (self.len() as f32, seen as f32);
        (1.0 + (n - seen + 0.5) / (seen + 0.5)).ln()
    }

    /// How close every function is to `query`; 0 for nothing in common.
    pub fn scores(&self, query: &Terms) -> Vec<f32> {
        let Weights { field, k1, b } = self.weights;
        let mut scores = vec![0f32; self.lists.lengths.len()];
        for (term, from, count) in query {
            let known = self.count(*term);
            if known == 0 {
                continue;
            }
            let gain = field[*from as usize] * self.idf(known) * f32::from((*count).min(3)).sqrt();
            self.each(*term, |doc, seen| {
                let seen = f32::from(seen);
                let norm = k1 * (1.0 - b + b * self.lists.lengths[doc as usize] / self.average);
                scores[doc as usize] += gain * seen * (k1 + 1.0) / (seen + norm);
            });
        }
        scores
    }

    /// The `limit` functions closest to `query`, best first; ties in index order.
    pub fn search(
        &self,
        query: &Terms,
        limit: usize,
        keep: impl Fn(Doc) -> bool,
    ) -> Vec<(Doc, f32)> {
        best(self.scores(query), limit, |doc, score| score > 0.0 && keep(doc))
    }
}

/// The `limit` best scores among those kept, best first; ties in index order.
pub fn best(
    scores: Vec<f32>,
    limit: usize,
    keep: impl Fn(Doc, f32) -> bool,
) -> Vec<(Doc, f32)> {
    let mut out: Vec<(Doc, f32)> = scores
        .into_iter()
        .enumerate()
        .map(|(doc, score)| (doc as Doc, score))
        .filter(|(doc, score)| keep(*doc, *score))
        .collect();
    let order = |a: &(Doc, f32), b: &(Doc, f32)| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0));
    if out.len() > limit {
        out.select_nth_unstable_by(limit, order);
        out.truncate(limit);
    }
    out.sort_unstable_by(order);
    out
}

/// Field names, for reports and tuning.
pub const FIELD_NAMES: [(Field, &str); FIELDS] = [
    (Field::Title, "title"),
    (Field::Word, "word"),
    (Field::Whole, "whole"),
    (Field::Call, "call"),
    (Field::Operator, "operator"),
    (Field::Shape, "shape"),
    (Field::Constant, "constant"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_index_made_from_an_earlier_one_answers_the_same() {
        // A small generator: terms from a skewed vocabulary, some in two fields.
        let mut seed = 7u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % n
        };
        let mut docs: Vec<Terms> = (0..300)
            .map(|_| {
                let mut out: Terms = (0..5 + next(60))
                    .map(|_| {
                        let term = (next(40) * next(40)).wrapping_mul(0x9e37_79b9);
                        (term, if next(4) == 0 { Field::Title } else { Field::Word }, 1 + next(5) as u16)
                    })
                    .collect();
                out.sort_unstable();
                out.dedup_by_key(|t| (t.0, t.1));
                out
            })
            .collect();
        let weights = Weights::default();
        let packed = Packed::new(&docs.iter().collect::<Vec<_>>(), &weights);
        assert_eq!(Packed::decode(&packed.encode()).as_ref(), Some(&packed));
        assert_eq!(Packed::decode(&packed.encode()[..90]), None);
        // Three documents change, two go, one comes in the middle.
        let before = docs.clone();
        let mut now: Vec<Doc> = (0..300).collect();
        let (mut gone, mut new) = (Vec::new(), Vec::new());
        for i in [3, 150, 299] {
            docs[i] = docs[i + 1 - 2].iter().map(|t| (t.0 ^ 1, t.1, t.2)).collect();
            docs[i].sort_unstable();
            gone.push(&before[i]);
            now[i] = GONE;
            new.push(i);
        }
        for i in [200, 10] {
            docs.remove(i);
            gone.push(&before[i]);
            now[i] = GONE;
            now[i + 1..].iter_mut().filter(|d| **d != GONE).for_each(|d| *d -= 1);
            new.iter_mut().filter(|n| **n > i).for_each(|n| *n -= 1);
        }
        docs.insert(77, before[42].clone());
        now.iter_mut().filter(|d| **d != GONE && **d >= 77).for_each(|d| *d += 1);
        new.iter_mut().filter(|n| **n >= 77).for_each(|n| *n += 1);
        new.push(77);
        let fresh = new.iter().map(|i| (*i as Doc, &docs[*i]));
        let over = Index::over(packed.into(), now, gone, fresh, docs.len(), weights);
        let whole = Index::new(&docs, weights);
        for query in &docs {
            assert_eq!(over.scores(query), whole.scores(query));
            assert_eq!(over.most(query), whole.most(query));
        }
        let (last, others) = docs.split_last().unwrap();
        let (seen, never) = (over.without(last), Index::new(others, weights));
        for query in &docs {
            assert!((seen.most(query) - never.most(query)).abs() < 1e-3);
            let scores = seen.scores(query);
            assert!(scores.iter().zip(never.scores(query)).all(|(a, b)| (a - b).abs() < 1e-3));
        }
    }
}
