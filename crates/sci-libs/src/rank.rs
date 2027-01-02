//! Which library function does this work, or a part of it?
//!
//! Few candidates by name, words, meaning and body, then numbers about each,
//! and trees taught by what authors of real code called.
use crate::api::{full, last, Entry};
use crate::shelf::What;
use crate::{answers, near, Libraries};
use sci_engine::helpers::{called, pieces, spaced, stems, Ask};
use sci_engine::model::Model;
use sci_engine::Functions;
use sci_find::terms::{self, Field, Terms};
use sci_find::way::opposite;
use sci_find::Doc;
use sci_meaning::{Meaning, Query};
use sci_uast::Lang;
use std::collections::{HashMap, HashSet};

pub const NAMES: [&str; 68] = [
    "asked_terms", "asked_meaning", "asked_does", "clause_terms", "clause_meaning",
    "draft_said_terms", "draft_said_meaning", "draft_does_terms", "draft_does_meaning",
    "piece_said_terms", "piece_said_meaning", "piece_does_terms", "piece_does_meaning", "piece_size",
    "held", "held_calls",
    "name_in_request", "name_in_draft", "name_like_request", "name_like_draft", "name_same", "name_like_name", "wished", "name_length",
    "uses", "standard", "method", "raised", "params", "about_length", "body_size",
    "calls_here", "calls_near", "module_here", "module_words", "class_words",
    "draft_size", "request_size", "crowd", "called_already",
    "less_asked_terms", "less_asked_meaning", "less_clause_terms", "less_draft_said_meaning", "less_piece_said_meaning", "less_name_in_request", "less_name_same", "less_held",
    "about_meaning", "title_meaning", "covered", "covers", "holder_like", "less_about_meaning", "less_title_meaning", "less_covered", "less_holder_like",
    "need", "need_draft", "need_place", "need_words", "less_need", "less_need_words",
    // Of a question only: what `crate::near` says.
    "near", "less_near", "near_clause", "less_near_clause", "near_place",
];
/// Those before `near`: all that a draft without a question has.
const PLAIN: usize = 63;
const COMPARED: [(usize, usize); 16] = [(63, 64), (65, 66), (0, 40), (1, 41), (3, 42), (6, 43), (10, 44), (16, 45), (20, 46), (14, 47), (48, 53), (49, 54), (50, 55), (52, 56), (57, 61), (60, 62)];

pub type Features = [f32; NAMES.len()];

/// A library function that may do the work.
#[derive(Clone, Debug)]
pub struct Found {
    pub entry: Entry,
    /// Package and version; nothing for the standard library.
    pub package: Option<(String, String)>,
    pub chance: f32,
}

/// Puts the functions in order: from words alone, and with the vectors.
static ORDER: [Model; 2] = [Model::new(include_bytes!("library.order")), Model::new(include_bytes!("asked.order"))];
/// How often a function with these numbers is the one a person named.
static SPEAK: [Model; 2] = [Model::new(include_bytes!("library.speak")), Model::new(include_bytes!("asked.speak"))];
/// How often a function that gives the same answers does the same work: read by
/// hand on the functions of a hundred projects.
const ANSWERED: f32 = 0.8;

/// Whether it does the opposite of what is asked: `int.to_bytes` has every word
/// of "bytes to integer". So does `bool.to_bytes`, whatever a `bool` is: it gives
/// what one has already.
fn reverse(asked: &str, e: &Entry) -> bool {
    let class = e.name.rsplit_once('.').map_or("", |n| last(n.0));
    let wanted = asked.split_once(" to ").filter(|_| e.last().starts_with("to")).map_or("", |a| a.1);
    let wanted = wanted.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).take(3).collect::<Vec<_>>().join(" ");
    [class, &wanted].iter().any(|from| opposite(asked, &format!("{from} {}", e.last())))
}

/// A function: its score, its number, what is known of it, its chance.
type Judged = (f32, Doc, Entry, f32);
/// How much the chance of a function without a vector counts beside the others:
/// from here on, those of packages are found as often as before there were any.
const PLAIN_COUNTS: f32 = 1.4;
/// In a list this long, two functions judged without their vectors have a place
/// whatever the others are: the first of all when it is of a package or its chance
/// reaches `FIRST`, and the first of those no question we learnt from asks for,
/// `itertools.batched` for one, when its chance reaches `YOUNG`.
const LONG: usize = 5;
const FIRST: f32 = 0.1;
const YOUNG: f32 = 0.15;

const PIECES: usize = 14;
const CLAUSES: usize = 8;

impl Libraries {
    /// The library functions that do what is asked, best first, at most
    /// `limit`. `lang`: the language of the work when there is no draft.
    pub fn suggest(&self, ask: &Ask, lang: Option<Lang>, project: Option<&Functions>, here: &str, limit: usize) -> Vec<Found> {
        let lang = ask.side.map(|s| s.text.tree.lang).or(lang);
        let known = ask.side.map_or_else(Vec::new, answers::answered);
        let calls = ask.side.map_or_else(HashSet::new, |s| called(&s.text.tree, s.node));
        let (held, shelves) = self.shelves(lang);
        // What the draft calls already is not news.
        let found = self.candidates(ask, lang, project, here).into_iter().filter(|(_, e, _)| !calls.contains(e.last()));
        // Two lists, each with the trees that know it, merged by chance.
        let (mut near, mut plain) = (Vec::new(), Vec::new());
        for (doc, e, f) in found {
            let judge = |which: usize, n: usize| (ORDER[which].score(&f[..n]), doc, e.clone(), SPEAK[which].chance(&f[..n]));
            plain.push(judge(0, PLAIN));
            if f[PLAIN] > -1.0 {
                near.push(judge(1, NAMES.len()));
            }
        }
        let order = |a: &Judged, b: &Judged| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1));
        near.sort_by(order);
        plain.sort_by(order);
        let has_vector: HashSet<Doc> = near.iter().map(|f| f.1).collect();
        // What the words alone put first, and the first of those too young to
        // have been asked for.
        let first = plain.first().filter(|f| f.3 >= FIRST || !has_vector.contains(&f.1));
        let young = plain.iter().find(|f| has_vector.contains(&f.1) && {
            let (shelf, i) = shelves.place(f.1);
            !near::known(held[shelf].lang, i)
        });
        let young = young.filter(|f| f.3 >= YOUNG && limit >= LONG);
        // Its vector says nothing: whoever taught it had not heard of it.
        near.retain(|f| young.is_none_or(|y| y.1 != f.1));
        let kept: Vec<Judged> = young.into_iter().chain(first).cloned().collect();
        plain.retain(|f| !has_vector.contains(&f.1));
        let mut found: Vec<Judged> = Vec::new();
        for name in known.into_iter().filter(|n| !calls.contains(last(n))) {
            if let Some(doc) = shelves.named(name) {
                near.retain(|f| f.1 != doc);
                plain.retain(|f| f.1 != doc);
                found.push((f32::MAX, doc, shelves.entry(doc), ANSWERED));
            }
        }
        found.sort_by(order);
        let (mut near, mut plain) = (near.into_iter().peekable(), plain.into_iter().peekable());
        while let Some(next) = match (near.peek(), plain.peek()) {
            (Some(n), Some(p)) if n.3 < PLAIN_COUNTS * p.3 => plain.next(),
            (Some(_), _) => near.next(),
            _ => plain.next(),
        } {
            found.push(next);
        }
        // `Collection.map` and `CollectionChain.map` of one package are said once.
        let same = |a: &Judged, b: &Judged| shelves.place(a.1).0 == shelves.place(b.1).0 && a.2.last() == b.2.last();
        let mut out: Vec<Judged> = Vec::new();
        for f in found {
            if out.len() < limit && !out.iter().any(|o| same(o, &f)) {
                out.push(f);
            }
        }
        if limit >= LONG {
            let mut missing: Vec<Judged> = Vec::new();
            for f in kept {
                if !out.iter().chain(&missing).any(|o| same(o, &f)) {
                    missing.push(f);
                }
            }
            out.truncate(limit - missing.len());
            out.extend(missing);
        }
        // Chosen by their order, shown by their chance.
        out.sort_by(|a, b| b.3.total_cmp(&a.3));
        let package = |doc: Doc| held[shelves.place(doc).0].package.as_ref().map(|p| (p.name.clone(), p.version.clone()));
        out.into_iter().map(|(_, doc, entry, chance)| Found { package: package(doc), entry, chance }).collect()
    }

    /// The functions that may do what is asked, with what tells whether they
    /// do. In no order. `project`: the functions of the project, whose calls
    /// tell which libraries it is used to; `here`: text of the file the work is for.
    pub fn candidates(&self, ask: &Ask, lang: Option<Lang>, project: Option<&Functions>, here: &str) -> Vec<(Doc, Entry, Features)> {
        let (held, shelves) = self.shelves(lang);
        if shelves.is_empty() {
            return Vec::new();
        }
        // Asked in words alone: only a language with a quarter at least of the
        // lines of the first one proposes its library, not that of a script beside. Kotlin entries stand
        // in the Java shelf: they need Kotlin lines of their own.
        let (families, kotlin, total): (HashMap<Lang, u64>, u64, u64) = match project {
            Some(p) => p
                .files
                .iter()
                .fold((HashMap::new(), 0, 0), |(mut families, mut kotlin, mut total), (_, outline)| {
                    let lines = u64::from(outline.lines);
                    *families.entry(outline.lang.family()).or_default() += lines;
                    if outline.lang == Lang::Kotlin {
                        kotlin += lines;
                    }
                    total += lines;
                    (families, kotlin, total)
                }),
            None => (HashMap::new(), 0, 0),
        };
        let most = families.values().copied().max().unwrap_or(0);
        let kotlin_shown = match lang {
            Some(Lang::Kotlin) => true,
            Some(_) => false,
            None => project.is_none() || total == 0 || kotlin * 4 >= most,
        };
        // A file of C has the headers of C, and nothing of C++.
        let plain = ask.path.ends_with(".c") || ask.side.is_some_and(|s| s.text.tree.lang == Lang::C && !ask.path.ends_with(".h"));
        let mut found: HashMap<Doc, Entry> = HashMap::new();
        // `Int8Array.at` and `Int16Array.at`: said in the same words, one answer.
        let mut twins: HashMap<(String, String), Doc> = HashMap::new();
        let mut take = |scores: &[f32], n: usize| {
            let mut left = n;
            for (doc, _) in sci_find::best(scores.to_vec(), 3 * n, |_, s| s > 0.05) {
                if left == 0 {
                    break;
                }
                let e = found.get(&doc).cloned().unwrap_or_else(|| shelves.entry(doc));
                let gone = lang.is_some_and(|l| l == Lang::Python) && !crate::age::has(self.python, &e.from) && held[shelves.place(doc).0].package.is_none();
                let foreign = e.from.starts_with("kotlin") && !kotlin_shown;
                let minor = lang.is_none() && project.is_some() && total > 0 && families.get(&held[shelves.place(doc).0].lang.family()).copied().unwrap_or(0) * 4 < most;
                if foreign || minor || plain && !e.from.ends_with(".h>") || gone || e.is_option() || reverse(ask.request, &e) {
                    continue;
                }
                let twin = *twins.entry((e.last().to_owned(), if e.about.is_empty() { full(&e) } else { e.about.clone() })).or_insert(doc);
                if twin == doc {
                    left -= 1;
                    found.insert(doc, e);
                } else if found.get(&twin).is_some_and(|t| (e.uses, t.name.len()) > (t.uses, e.name.len())) {
                    found.remove(&twin);
                    twins.insert((e.last().to_owned(), e.about.clone()), doc);
                    found.insert(doc, e);
                }
            }
        };
        let both = |a: &[f32], b: &[f32]| -> Vec<f32> { a.iter().zip(b).map(|(a, b)| a + 0.7 * b.max(0.0)).collect() };
        let none = Terms::new();
        let asked = Meaning::of(ask.request).query();
        let asked_terms = shelves.scores(What::Said, &terms::of_words(ask.request));
        let asked_meaning = shelves.alike(What::Said, &asked);
        take(&both(&asked_terms, &asked_meaning), 60);
        take(&asked_meaning, 30);
        let clauses: Vec<(Vec<f32>, Query)> = ask
            .request
            .split(['.', ';', ',', ':', '(', ')', '\n'])
            .filter(|c| c.split_whitespace().count() >= 2)
            .take(CLAUSES)
            .map(|c| (shelves.scores(What::Said, &terms::of_words(c)), Meaning::of(c).query()))
            .collect();
        for (scores, _) in &clauses {
            take(scores, 12);
        }
        let asks: Vec<&Query> = std::iter::once(&asked).chain(clauses.iter().map(|c| &c.1)).collect();
        let needs = if ask.request.is_empty() { Default::default() } else { shelves.needs(&asks) };
        let mut needed = vec![0.0; shelves.len()];
        needs.iter().for_each(|(doc, n)| needed[*doc as usize] = n.0);
        take(&needed, 15);
        // The standard libraries come first on the shelves, one a language.
        let near_of = |text: &str| -> Vec<f32> {
            let mut out = vec![-1.0; shelves.len()];
            for (place, held) in held.iter().enumerate().filter(|h| h.1.package.is_none()) {
                let Some(asked) = near::asked(text, lang.unwrap_or(held.lang)) else { continue };
                let first = shelves.first(place);
                out[first..].iter_mut().zip(near::alike(&asked, near::vectors(held.lang))).for_each(|(o, s)| *o = s);
            }
            out
        };
        let near_asked = near_of(ask.request);
        let mut near_clause = near_asked.clone();
        if clauses.len() > 1 {
            for clause in ask.request.split(['.', ';', ',', ':', '(', ')', '\n']).filter(|c| c.split_whitespace().count() >= 2).take(CLAUSES) {
                near_clause.iter_mut().zip(near_of(clause)).for_each(|(n, s)| *n = n.max(s));
            }
            take(&near_clause, 20);
        }
        take(&near_asked, 40);
        let near_place: HashMap<Doc, usize> = sci_find::best(near_asked.clone(), 200, |_, s| s > -1.0).into_iter().enumerate().map(|(i, d)| (d.0, i)).collect();
        let code = ask.side.map_or("", |s| {
            let node = s.text.tree.node(s.node);
            s.text.source.get(node.start as usize..node.end as usize).unwrap_or("")
        });
        let draft = Meaning::of(code).query();
        let draft_name = ask.side.map_or("", |s| last(&s.name));
        let draft_words = if code.is_empty() { none.clone() } else { terms::of_words(code) };
        let draft_said = shelves.scores(What::Said, &draft_words);
        let draft_meaning = shelves.alike(What::Said, &draft);
        let draft_does = shelves.scores(What::Does, ask.side.map_or(&none, |s| &s.terms));
        let titled = shelves.scores(What::Said, &terms::of_words(draft_name));
        let name_like = Meaning::of(&spaced(draft_name)).query();
        let draft_needs = if code.is_empty() { Default::default() } else { shelves.needs(&[&draft, &name_like]) };
        if !code.is_empty() {
            take(&both(&draft_said, &draft_meaning), 30);
            take(&draft_does, 20);
            take(&titled, 20);
            needed.fill(0.0);
            draft_needs.iter().for_each(|(doc, n)| needed[*doc as usize] = n.0);
            take(&needed, 10);
        }
        let mut parts = ask.side.map_or_else(Vec::new, |s| pieces(&s.text.tree, &s.text.source, s.node));
        // The largest are the draft over again.
        parts.sort_by_key(|p| std::cmp::Reverse(p.terms.len()));
        let step = parts.len().div_ceil(PIECES).max(1);
        let parts: Vec<_> = parts.into_iter().step_by(step).collect();
        let by_piece: Vec<Vec<f32>> = parts.iter().map(|p| shelves.scores(What::Does, &p.terms)).collect();
        for scores in &by_piece {
            take(scores, 4);
        }
        let mine: HashSet<(u32, Field)> = ask.side.iter().flat_map(|s| &s.terms).map(|t| (t.0, t.1)).collect();
        let calls = ask.side.map_or_else(HashSet::new, |s| called(&s.text.tree, s.node));
        let wishes: Vec<HashSet<String>> = calls.iter().map(|c| stems(c)).filter(|w| !w.is_empty()).collect();
        let words = |text: &str| -> HashSet<String> { text.split(|c: char| !(c.is_alphanumeric() || c == '_')).flat_map(stems).collect() };
        let (in_code, in_request, own_name) = (words(code), words(ask.request), stems(draft_name));
        let share = |part: &HashSet<String>, of: &HashSet<String>| part.intersection(of).count() as f32 / part.len().max(1) as f32;
        let same = |a: &HashSet<String>, b: &HashSet<String>| a.intersection(b).count() as f32 / a.union(b).count().max(1) as f32;
        let folder = |p: &str| p.rsplit_once('/').map_or("", |x| x.0).to_owned();
        let home = folder(ask.path);
        let near: HashSet<u32> = project.map_or_else(HashSet::new, |f| {
            let close = f.files.iter().enumerate().filter(|(_, (p, _))| p == ask.path || !home.is_empty() && folder(p) == home);
            close.flat_map(|(i, _)| f.terms_in(i)).flatten().filter(|t| t.1 == Field::Call).map(|t| t.0).collect()
        });
        let wanted: Vec<(u32, f32)> = terms::of_words(ask.request).iter().filter(|t| t.1 != Field::Title).map(|t| (t.0, shelves.weight(What::Said, t.0))).collect();
        let wanted_all = wanted.iter().map(|w| w.1).sum::<f32>().max(1.0);
        let crowd = found.len() as f32;
        let mut out: Vec<(Doc, Entry, Features)> = Vec::with_capacity(found.len());
        for (doc, e) in found {
            let i = doc as usize;
            let said = shelves.meaning(What::Said, doc).unwrap_or(Meaning([0; sci_meaning::BYTES]));
            let does = shelves.meaning(What::Does, doc);
            let does_like = |q: &Query| does.as_ref().map_or(0.0, |m| q.alike(m));
            let own = stems(e.last());
            let name = Meaning::of(&spaced(e.last()));
            let mut f = [0.0; NAMES.len()];
            f[0] = asked_terms[i];
            f[1] = asked_meaning[i];
            f[2] = does_like(&asked);
            for (scores, meaning) in &clauses {
                f[3] = f[3].max(scores[i]);
                f[4] = f[4].max(meaning.alike(&said));
            }
            f[5] = draft_said[i];
            f[6] = draft_meaning[i];
            f[7] = draft_does[i];
            f[8] = does_like(&draft);
            for (p, scores) in parts.iter().zip(&by_piece) {
                f[9] = f[9].max(scores[i]);
                f[10] = f[10].max(p.meaning.alike(&said));
                let like = does_like(&p.meaning);
                f[11] = f[11].max(scores[i] + 0.7 * like);
                if like > f[12] {
                    f[12] = like;
                    f[13] = p.statements as f32;
                }
            }
            let (mut all, mut both_say, mut calls_all, mut calls_both) = (0f32, 0f32, 0f32, 0f32);
            for (term, field, _) in e.does.iter().filter(|t| t.1 != Field::Title) {
                let weight = shelves.weight(What::Does, *term);
                let here = if mine.contains(&(*term, *field)) { weight } else { 0.0 };
                all += weight;
                both_say += here;
                if *field == Field::Call {
                    calls_all += weight;
                    calls_both += here;
                }
            }
            f[14] = if all > 0.0 { both_say / all } else { -1.0 };
            f[15] = if calls_all > 0.0 { calls_both / calls_all } else { -1.0 };
            f[16] = share(&own, &in_request);
            f[17] = share(&own, &in_code);
            f[18] = asked.alike(&name);
            f[19] = draft.alike(&name);
            f[20] = same(&own, &own_name);
            f[21] = name_like.alike(&name);
            f[22] = wishes.iter().map(|w| same(w, &own)).fold(0.0, f32::max);
            f[23] = own.len() as f32;
            f[24] = f32::from(e.uses);
            let holder = held[shelves.place(doc).0];
            f[25] = f32::from(holder.package.is_none());
            f[26] = f32::from(e.name.contains('.'));
            f[27] = f32::from(e.raised);
            f[28] = if e.signature.contains("()") { 0.0 } else { e.signature.matches(',').count() as f32 + 1.0 };
            f[29] = (e.about.len() as f32 + 1.0).ln();
            f[30] = (e.does.len() as f32 + 1.0).ln();
            let arities = || (0..7).map(|n| terms::call(e.last(), n));
            f[31] = project.map_or(0.0, |p| (arities().map(|t| p.index.count(t)).sum::<usize>() as f32 + 1.0).ln());
            f[32] = f32::from(arities().any(|t| near.contains(&t)));
            let module = last(e.from.trim_matches(['<', '>']).trim_end_matches(".h"));
            f[33] = f32::from(!module.is_empty() && here.contains(module));
            f[34] = share(&stems(module), if ask.side.is_some() { &in_code } else { &in_request });
            f[35] = e.name.rsplit_once('.').map_or(-1.0, |c| share(&stems(c.0), if ask.side.is_some() { &in_code } else { &in_request }));
            f[36] = (code.len() as f32 + 1.0).ln();
            f[37] = (ask.request.len() as f32 + 1.0).ln();
            f[38] = crowd;
            // What it is for is in its first sentence, its limits are after.
            let title = e.about.split_once(". ").map_or(e.about.as_str(), |x| x.0);
            f[48] = asked.alike(&Meaning::of(&e.about));
            f[49] = asked.alike(&Meaning::of(&format!("{} {title}", spaced(e.last()))));
            let told: HashSet<u32> = terms::of_words(&format!("{} {}", e.name, e.about)).iter().map(|t| t.0).collect();
            f[50] = wanted.iter().filter(|w| told.contains(&w.0)).map(|w| w.1).sum::<f32>() / wanted_all;
            f[51] = share(&words(title), &in_request);
            f[52] = asked.alike(&Meaning::of(&spaced(e.name.rsplit_once('.').map_or(module, |c| last(c.0)))));
            let near = needs.get(&doc).or(draft_needs.get(&doc));
            f[57] = needs.get(&doc).map_or(0.0, |n| n.0);
            f[58] = draft_needs.get(&doc).map_or(0.0, |n| n.0);
            f[59] = near.map_or(-1.0, |n| f32::from(n.1));
            for phrase in e.asked.iter().flat_map(|a| a.1.split("; ")) {
                let told: HashSet<u32> = terms::of_words(phrase).iter().map(|t| t.0).collect();
                let all: f32 = told.iter().map(|t| shelves.weight(What::Said, *t)).sum();
                let both: f32 = wanted.iter().filter(|w| told.contains(&w.0)).map(|w| w.1).sum();
                f[60] = f[60].max(2.0 * both / (all + wanted_all));
            }
            f[63] = near_asked[i];
            f[65] = near_clause[i];
            f[67] = near_place.get(&doc).map_or(6.0, |p| (*p as f32 + 1.0).ln());
            f[39] = f32::from(calls.contains(e.last()));
            out.push((doc, e, f));
        }
        for (from, to) in COMPARED {
            let best = out.iter().map(|o| o.2[from]).fold(f32::MIN, f32::max);
            out.iter_mut().for_each(|o| o.2[to] = o.2[from] - best);
        }
        out.sort_by_key(|o| o.0);
        out
    }
}
