//! Existing functions that do a part of what a draft does.
//!
//! A copy is as long as its original; a helper is inside. So the draft is also
//! read piece by piece, and a function is judged by how much of itself is
//! found in the draft, not only by how much of the draft it covers.
use crate::model::{HELPER, HELPER_ORDER};
use crate::pair::Side;
use crate::record::Function;
use crate::{Engine, Functions};
use sci_find::terms::{self, Field, Terms};
use sci_find::Doc;
use sci_meaning::{Meaning, Query};
use sci_uast::{Kind, NodeId, Role, Tree};
use std::collections::{HashMap, HashSet};

/// What a likeness of meaning of 1 is worth here, beside all the terms: as when
/// the models of the helpers were trained.
const MEANING: f32 = 0.7;

pub const NAMES: [&str; 48] = [
    "whole_terms",
    "whole_meaning",
    "whole_rank",
    "piece_terms",
    "piece_meaning",
    "piece_both",
    "piece_size",
    "held",
    "held_words",
    "held_calls",
    "held_shape",
    "held_constants",
    "held_whole",
    "name_words",
    "name_meaning",
    "name_piece",
    "size",
    "draft_size",
    "same_file",
    "same_folder",
    "near_path",
    "params",
    "method",
    "private",
    "riches",
    "same_class",
    "asked_terms",
    "asked_meaning",
    "asked_name",
    "file_uses",
    "folder_calls",
    "class_named",
    "clause_terms",
    "clause_meaning",
    "wished",
    "wished_rare",
    // The same numbers, less the best of the lot.
    "less_whole_terms",
    "less_whole_meaning",
    "less_piece_terms",
    "less_piece_meaning",
    "less_piece_both",
    "less_held",
    "less_name_words",
    "less_name_meaning",
    "less_asked_terms",
    "less_asked_meaning",
    "less_asked_name",
    "less_clause_terms",
];

/// Numbers also given as their distance to the best of the lot.
const COMPARED: [usize; 12] = [0, 1, 3, 4, 5, 7, 13, 14, 26, 27, 28, 32];

pub type Features = [f32; NAMES.len()];

/// What is known of the work: a draft, a request, or both.
#[derive(Clone, Copy, Default)]
pub struct Ask<'a> {
    pub side: Option<&'a Side<'a>>,
    /// What the author was asked, or nothing.
    pub request: &'a str,
    /// File the work is for, or nothing.
    pub path: &'a str,
}

/// Pieces of a draft read apart.
const PIECES: usize = 48;
/// Functions kept for each piece.
const EACH: usize = 6;
const WHOLE: usize = 25;
const REQUEST: usize = 50;
const CLAUSES: usize = 12;

pub struct Piece {
    pub statements: usize,
    pub terms: Terms,
    pub meaning: Query,
}

/// Runs of one to eight statements that follow each other, and every
/// statement that holds others.
pub fn pieces(tree: &Tree, source: &str, function: NodeId) -> Vec<Piece> {
    let mut spans: Vec<(usize, Vec<NodeId>)> = Vec::new();
    for block in tree
        .subtree(function)
        .filter(|n| tree.node(*n).kind == Kind::Block)
    {
        let children: Vec<NodeId> = tree.children(block).collect();
        for size in [1, 2, 3, 5, 8] {
            for run in children.windows(size) {
                let nodes: usize = run.iter().map(|n| tree.node(*n).size as usize).sum();
                if nodes >= 12 {
                    spans.push((nodes, run.to_vec()));
                }
            }
        }
    }
    // The whole of a long draft matters less than its middle-sized parts.
    if spans.len() > PIECES {
        spans.sort_by_key(|s| std::cmp::Reverse(s.0));
        let step = spans.len() as f32 / PIECES as f32;
        spans = (0..PIECES)
            .map(|i| spans[(i as f32 * step) as usize].clone())
            .collect();
    }
    spans
        .into_iter()
        .map(|(_, run)| {
            let mut bag: HashMap<(u32, Field), u16> = HashMap::new();
            for n in &run {
                for (term, field, count) in terms::of(tree, *n, "", source) {
                    let slot = bag.entry((term, field)).or_insert(0);
                    *slot = slot.saturating_add(count);
                }
            }
            let mut terms: Terms = bag.into_iter().map(|((t, f), c)| (t, f, c)).collect();
            terms.sort_unstable();
            let from = tree.node(run[0]).start as usize;
            let to = tree.node(run[run.len() - 1]).end as usize;
            Piece {
                statements: run.len(),
                terms,
                meaning: Meaning::of(source.get(from..to).unwrap_or("")).query(),
            }
        })
        .collect()
}

/// The words of its own name.
pub fn spaced(name: &str) -> String {
    let mut out = String::new();
    terms::words(name.rsplit(['.', ':']).next().unwrap_or(name), |w| {
        out.push_str(w);
        out.push(' ');
    });
    out
}

fn last_part(name: &str) -> &str {
    name.rsplit(['.', ':']).next().unwrap_or(name)
}

pub fn stems(name: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    terms::words(last_part(name), |w| {
        out.insert(terms::stem(w).to_owned());
    });
    out
}

/// Names of the functions called under `node`.
pub fn called(tree: &Tree, node: NodeId) -> HashSet<String> {
    tree.subtree(node)
        .filter(|n| tree.node(*n).kind == Kind::Call)
        .filter_map(|n| tree.child(n, Role::Callee))
        .map(|c| tree.name(c).to_owned())
        .filter(|name| !name.is_empty())
        .collect()
}

/// What is called by the other functions of the file, and of the other files
/// of its folder.
struct Around {
    file: HashSet<u32>,
    folder: HashSet<u32>,
}

impl Around {
    fn of(functions: &Functions, path: &str, name: &str, home: &str) -> Self {
        let mut out = Self {
            file: HashSet::new(),
            folder: HashSet::new(),
        };
        for (number, (other, outline)) in functions.files.iter().enumerate() {
            let place = other.rsplit_once('/').map_or("", |x| x.0);
            if place != home {
                continue;
            }
            let into = if other == path {
                &mut out.file
            } else {
                &mut out.folder
            };
            for (f, terms) in outline.functions.iter().zip(functions.terms_in(number)) {
                if other == path && last_part(&f.name) == last_part(name) {
                    continue;
                }
                let calls = terms.iter().filter(|t| t.1 == Field::Call);
                into.extend(calls.map(|t| t.0));
            }
        }
        out
    }
}

/// An existing function that may do a part of the work.
#[derive(Clone, Debug)]
pub struct Helper {
    pub path: String,
    pub name: String,
    /// What holds it, when its name is that of what holds it and not of the
    /// function itself: it cannot be called by that name.
    pub holder: Option<String>,
    pub lines: (u32, u32),
    /// How often such a function is one that the author would call.
    pub chance: f32,
}

impl Engine {
    /// The functions that may do a part of what is asked, best first.
    pub fn suggest(
        &self,
        functions: &Functions,
        ask: &Ask,
        limit: usize,
        keep: impl Fn(Doc) -> bool + Sync,
    ) -> Vec<Helper> {
        let mut found: Vec<(f32, Doc, Features)> = self
            .helpers(functions, ask, keep)
            .into_iter()
            .map(|(doc, f)| (HELPER_ORDER.score(&f), doc, f))
            .collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut out: Vec<Helper> = vec![];
        for (_, doc, f) in found.into_iter().take(4 * limit) {
            let (path, _, function) = functions.get(doc);
            let chance = HELPER.chance(&f);
            let long = |lines: (u32, u32)| lines.1 - lines.0 + 1;
            let lines = (function.start_line, function.end_line);
            // One function copied in five files is one answer: the chance
            // is shared between the copies.
            if let Some(twin) = out.iter_mut().find(|h| {
                h.name == function.name && 4 * long(h.lines).abs_diff(long(lines)) <= long(lines)
            }) {
                twin.chance = (twin.chance + chance).min(0.95);
            } else if out.len() < limit {
                let holder = {
                    let text = self.text(path);
                    text.as_ref().and_then(|t| t.function(function.start, function.end)).and_then(|s| s.text.inside(s.node))
                };
                out.push(Helper { path: path.to_owned(), name: function.name.clone(), holder, lines, chance });
            }
        }
        out
    }

    /// The functions that may do a part of what is asked, with what tells
    /// whether they do. In no order.
    pub fn helpers(
        &self,
        functions: &Functions,
        ask: &Ask,
        keep: impl Fn(Doc) -> bool + Sync,
    ) -> Vec<(Doc, Features)> {
        let Ask {
            side,
            request,
            path: here,
        } = *ask;
        let tests = functions.tested();
        let for_tests = sci_dup::is_test(here);
        // Nothing to say of what the draft calls already.
        let calls = side.map_or_else(HashSet::new, |s| called(&s.text.tree, s.node));
        // A neighbour that calls the draft is above it, not below.
        let me = side.map(|s| last_part(&s.name).to_owned());
        let mut callers: HashSet<Doc> = HashSet::new();
        for n in 0..if me.is_some() { 7 } else { 0 } {
            let name = me.as_deref().unwrap_or("");
            functions.index.each(terms::call(name, n), |doc, _| { callers.insert(doc); });
        }
        let near = here.rsplit_once('/').map_or("", |x| x.0);
        let above = |doc: Doc| callers.contains(&doc) && functions.get(doc).0.starts_with(near);
        let keep = |doc: Doc| {
            (for_tests || !tests[doc as usize])
                && functions.get(doc).2.name != "main"
                && !calls.contains(last_part(&functions.get(doc).2.name))
                && !above(doc)
                && keep(doc)
        };
        let code = side.map_or("", |s| {
            let node = s.text.tree.node(s.node);
            &s.text.source[node.start as usize..node.end as usize]
        });
        let meanings = functions.meanings();
        let index = &functions.index;
        let whole = Meaning::of(code).query();
        let scores = |terms: &Terms| -> Vec<f32> {
            let own = index.most(terms).max(f32::MIN_POSITIVE);
            let mut out = index.scores(terms);
            out.iter_mut().for_each(|s| *s = (*s / own).min(1.0));
            out
        };
        let both = |terms: &[f32], meaning: &Query| -> Vec<f32> {
            let pair = terms.iter().zip(meanings);
            pair.map(|(t, m)| t + MEANING * meaning.alike(m).max(0.0))
                .collect()
        };
        let whole_terms = scores(side.map_or(&Terms::new(), |s| &s.terms));
        let ranked = sci_find::best(both(&whole_terms, &whole), WHOLE, |d, s| s > 0.0 && keep(d));
        let mut found: HashMap<Doc, Features> = HashMap::new();
        for (rank, (doc, _)) in ranked.iter().enumerate() {
            found.entry(*doc).or_insert([0.0; NAMES.len()])[2] = 1.0 / (1.0 + rank as f32);
        }
        let asked = terms::of_words(request);
        let asked_terms = scores(&asked);
        let clauses: Vec<(Vec<f32>, Query)> = request
            .split(['.', ';', ',', ':', '(', ')', '\n'])
            .filter(|c| c.split_whitespace().count() >= 3)
            .take(CLAUSES)
            .map(|c| (scores(&terms::of_words(c)), Meaning::of(c).query()))
            .collect();
        for (terms, meaning) in &clauses {
            for (doc, _) in sci_find::best(both(terms, meaning), EACH, |d, s| s > 0.0 && keep(d)) {
                found.entry(doc).or_insert([0.0; NAMES.len()]);
            }
        }
        let asked = Meaning::of(request).query();
        for (doc, _) in sci_find::best(both(&asked_terms, &asked), REQUEST, |d, s| {
            s > 0.0 && keep(d)
        }) {
            found.entry(doc).or_insert([0.0; NAMES.len()]);
        }
        let pieces = side.map_or_else(Vec::new, |s| pieces(&s.text.tree, &s.text.source, s.node));
        let by_piece: Vec<Vec<f32>> = crate::parallel(&pieces, |piece| {
            let terms = scores(&piece.terms);
            let near = sci_find::best(both(&terms, &piece.meaning), EACH, |d, s| s > 0.0 && keep(d));
            (terms, near)
        })
        .into_iter()
        .map(|(terms, near)| {
            for (doc, _) in near {
                found.entry(doc).or_insert([0.0; NAMES.len()]);
            }
            terms
        })
        .collect();
        let mine: HashSet<(u32, Field)> = side
            .iter()
            .flat_map(|s| &s.terms)
            .map(|t| (t.0, t.1))
            .collect();
        let mut words = HashSet::new();
        for token in code.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
            terms::words(token, |w| {
                words.insert(terms::stem(w).to_owned());
            });
        }
        let folder = |p: &str| p.rsplit_once('/').map_or(String::new(), |x| x.0.to_owned());
        let home = folder(here);
        let mine_name = side.map_or("", |s| &s.name);
        // Names the draft calls: when none exists, what it wished for.
        let wishes: Vec<HashSet<String>> = calls
            .iter()
            .map(|name| stems(name))
            .filter(|w| !w.is_empty())
            .collect();
        let mut common: HashMap<String, f32> = HashMap::new();
        for doc in found.keys() {
            for word in stems(&functions.get(*doc).2.name) {
                *common.entry(word).or_insert(0.0) += 1.0;
            }
        }
        let around = Around::of(functions, here, mine_name, &home);
        let statements = side.map_or(1, |s| s.text.tree.subtree(s.node).len()) as f32;
        for (doc, f) in &mut found {
            let (path, _, function) = functions.get(*doc);
            let i = *doc as usize;
            f[0] = whole_terms[i];
            f[1] = whole.alike(&meanings[i]);
            for (piece, terms) in pieces.iter().zip(&by_piece) {
                let meaning = piece.meaning.alike(&meanings[i]);
                f[3] = f[3].max(terms[i]);
                f[4] = f[4].max(meaning);
                let both = terms[i] + MEANING * meaning.max(0.0);
                if both > f[5] {
                    f[5] = both;
                    f[6] = piece.statements as f32;
                }
            }
            // What the function says that the draft says too.
            let (mut all, mut held) = ([0f32; 6], [0f32; 6]);
            for (term, field, _) in functions.terms(*doc) {
                let group = match field {
                    Field::Title => continue,
                    Field::Word => 1,
                    Field::Call => 2,
                    Field::Shape | Field::Operator => 3,
                    Field::Constant => 4,
                    Field::Whole => 5,
                };
                let weight = index.weight(*term);
                let here = mine.contains(&(*term, *field));
                for g in [0, group] {
                    all[g] += weight;
                    held[g] += if here { weight } else { 0.0 };
                }
            }
            for g in 0..6 {
                f[7 + g] = if all[g] > 0.0 { held[g] / all[g] } else { -1.0 };
            }
            let name = spaced(&function.name);
            let (mut known, mut count) = (0, 0);
            for word in name.split_whitespace() {
                count += 1;
                known += i32::from(words.contains(terms::stem(word)));
            }
            f[13] = known as f32 / count.max(1) as f32;
            let name = Meaning::of(&name);
            f[14] = whole.alike(&name);
            f[15] = pieces
                .iter()
                .map(|p| p.meaning.alike(&name))
                .fold(0.0, f32::max);
            f[16] = (f32::from(function.statements) + 1.0).ln();
            f[17] = statements.ln();
            f[18] = f32::from(path == here);
            let theirs = folder(path);
            f[19] = f32::from(theirs == home);
            let same = theirs
                .split('/')
                .zip(home.split('/'))
                .take_while(|(a, b)| a == b)
                .count();
            let deep = theirs.split('/').count().max(home.split('/').count());
            f[20] = same as f32 / deep as f32;
            f[21] = f32::from(function.params);
            f[22] = f32::from(function.name.contains('.'));
            let last = function.name.rsplit('.').next().unwrap_or("");
            f[23] = f32::from(last.starts_with(['_', '#']));
            f[24] = all[0].max(1.0).ln();
            let class = |n: &str| n.rsplit_once('.').map(|x| x.0.to_owned());
            f[25] = f32::from(
                f[18] == 1.0 && class(&function.name).is_some_and(|c| Some(c) == class(mine_name)),
            );
            f[26] = asked_terms[i];
            f[27] = asked.alike(&meanings[i]);
            f[28] = asked.alike(&name);
            let (file, own) = functions.docs[i];
            let theirs = &functions.files[file as usize].1.functions;
            let used = |g: &Function, from: &HashSet<u32>| {
                (0..7).any(|n| from.contains(&terms::call(last_part(&g.name), n)))
            };
            // Itself aside: a file that already calls it has nothing to learn.
            let others = theirs
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != own as usize);
            let uses = others.filter(|(_, g)| used(g, &around.file)).count();
            f[29] = if f[18] == 1.0 {
                -1.0
            } else {
                (uses as f32 + 1.0).ln()
            };
            f[30] = f32::from(used(function, &around.folder));
            let class = function.name.rsplit_once('.').map(|c| last_part(c.0));
            f[31] = class.map_or(-1.0, |c| f32::from(code.contains(c)));
            for (terms, meaning) in &clauses {
                f[32] = f[32].max(terms[i]);
                f[33] = f[33].max(meaning.alike(&meanings[i]));
            }
        }
        for (doc, f) in &mut found {
            let own = stems(&functions.get(*doc).2.name);
            let weigh = |words: &mut dyn Iterator<Item = &String>, rare: bool| -> f32 {
                words
                    .map(|w| {
                        if rare {
                            1.0 / common.get(w).copied().unwrap_or(1.0)
                        } else {
                            1.0
                        }
                    })
                    .sum()
            };
            for (at, rare) in [(34, false), (35, true)] {
                let best = wishes.iter().map(|w| {
                    weigh(&mut w.intersection(&own), rare)
                        / weigh(&mut w.union(&own), rare).max(1e-6)
                });
                f[at] = best.fold(0.0, f32::max);
            }
        }
        for (k, from) in COMPARED.into_iter().enumerate() {
            let best = found.values().map(|f| f[from]).fold(f32::MIN, f32::max);
            for f in found.values_mut() {
                f[36 + k] = f[from] - best;
            }
        }
        found.into_iter().collect()
    }
}
