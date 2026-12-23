//! Learned duplicate discovery: "these two functions are probably duplicates,
//! with probability p".
//!
//! The deterministic search reports what it can prove or align (exact, renamed
//! and structurally identical code). This stage looks at the pairs it leaves
//! out. Candidate pairs come from cheap leads (shared external vocabulary,
//! same shape and, at depth 2, neighbouring encoder vectors); each is then
//! scored by the calibrated cascade the audit measured (`decide_views`).
//!
//! A reported pair is never a proof and never changes a gate verdict:
//! `p_duplicate` is the calibrated probability, `decided` tells whether the
//! conformal guarantee holds for it, `reason` says why not otherwise.

use super::features::{local_features, Fragment};
use super::{cosine, function_text, route_vectors, unit_vector, Session, Vectors};
use crate::contract::Scope;
use crate::factorizable::is_test_path;
use crate::index::Corpus;
use crate::search::Entry;
use crate::{location, Deadline};
use sci_ir::ModuleIr;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Structural leads kept per function.
const LEADS_PER_FUNCTION: usize = 4;
/// Vector neighbours kept per function at depth 2.
const NEIGHBOURS_PER_FUNCTION: usize = 3;
/// Minimum cosine of a vector lead.
const MIN_NEIGHBOUR_COSINE: f32 = 0.6;
/// A symbol shared by more functions than this is not a lead.
const MAX_SYMBOL_FANOUT: usize = 64;
/// Pairs scored by one request.
const MAX_SCORED: usize = 20_000;
/// Lowered modules kept while scoring.
const MODULE_CAPACITY: usize = 96;
/// Leads scored between two looks at the budget.
const SCORING_CHUNK: usize = 48;
/// Files lowered ahead of the scoring, within the engine's memo of lowered modules.
const LOWERED_AHEAD: usize = 384;
/// Probability from which a pair is reported.
pub const MIN_REPORTED_P: f32 = 0.5;
/// Existing functions named for each function a diff touched.
const NEAREST_PER_FUNCTION: usize = 3;
/// Cosine from which an existing function is named as close to a touched one.
pub const MIN_NEAREST_COSINE: f32 = 0.45;
/// Touched functions looked up at most.
const MAX_NEAREST_QUERIES: usize = 64;
/// Share of the time budget this stage may use.
const BUDGET_FLOOR: f64 = 0.1;

/// Symbol agreement from which two functions name the same things. In the
/// pairs read by hand (`bench/depth_eval/review_labels.json`), 9 of the 10
/// true duplicates of production code sat at or above it.
const SHARED_VOCABULARY: f64 = 0.8;

/// A pair to report and what orders it.
struct Found {
    production: bool,
    decided: bool,
    p: f32,
    agreement: f64,
    operations: usize,
    finding: Value,
}

struct Lead {
    left: usize,
    right: usize,
    score: f64,
    cosine: Option<f32>,
}

fn eligible(entry: &Entry<'_>) -> bool {
    let profile = &entry.function.profile;
    entry.path.ends_with(".py")
        && !profile.boilerplate
        && profile.operations >= sci_blast::MIN_SIGNIFICANT_OPERATIONS
}

fn nested(a: &Entry<'_>, b: &Entry<'_>) -> bool {
    a.path == b.path
        && (a.function.span.contains(&b.function.span)
            || b.function.span.contains(&a.function.span))
}

/// Whole-function clones the deterministic tiers already report.
fn fingerprinted(a: &Entry<'_>, b: &Entry<'_>) -> bool {
    a.function
        .fingerprints
        .as_ref()
        .zip(b.function.fingerprints.as_ref())
        .and_then(|(x, y)| crate::compare::compare_fingerprints(x, y))
        .is_some()
}

/// Candidate pairs among `entries`; with `focus`, only pairs with a focused side.
fn leads(
    entries: &[Entry<'_>],
    corpus: &Corpus,
    focus: Option<&dyn Fn(&Entry<'_>) -> bool>,
    vectors: Option<&Vectors>,
    deadline: &Deadline,
) -> Vec<Lead> {
    let focused: Vec<bool> = entries
        .iter()
        .map(|entry| focus.is_none_or(|focus| focus(entry)))
        .collect();
    let vocabulary = crate::search::Vocabulary::new(entries);
    let mut postings: HashMap<&str, Vec<u32>> = HashMap::new();
    let mut shapes: HashMap<&str, Vec<u32>> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let profile = &entry.function.profile;
        let items: BTreeSet<&str> = profile
            .symbols
            .iter()
            .chain(&profile.literals)
            .map(String::as_str)
            .collect();
        for item in items {
            postings.entry(item).or_default().push(index as u32);
        }
        if entry.function.tokens.len() >= 3 {
            shapes
                .entry(entry.function.shape.as_str())
                .or_default()
                .push(index as u32);
        }
    }
    let mut best: BTreeMap<(usize, usize), Lead> = BTreeMap::new();
    let mut keep = |left: usize, right: usize, score: f64, cosine: Option<f32>| {
        let key = (left.min(right), left.max(right));
        let (a, b) = (&entries[key.0], &entries[key.1]);
        if key.0 == key.1 || nested(a, b) || fingerprinted(a, b) {
            return;
        }
        let lead = best.entry(key).or_insert(Lead {
            left: key.0,
            right: key.1,
            score,
            cosine,
        });
        lead.score = lead.score.max(score);
        lead.cosine = lead.cosine.or(cosine);
    };
    for (index, entry) in entries.iter().enumerate() {
        if !focused[index] || deadline.check().is_err() {
            continue;
        }
        let profile = &entry.function.profile;
        let mut shared: HashMap<u32, u16> = HashMap::new();
        let items: BTreeSet<&str> = profile
            .symbols
            .iter()
            .chain(&profile.literals)
            .map(String::as_str)
            .collect();
        for item in items {
            let Some(members) = postings.get(item) else {
                continue;
            };
            if members.len() > MAX_SYMBOL_FANOUT {
                continue;
            }
            for &other in members {
                // An unfocused pair is visited once, from its lower index.
                if other as usize != index && (focus.is_some() || other as usize > index) {
                    *shared.entry(other).or_default() += 1;
                }
            }
        }
        let mut scored: Vec<(f64, usize)> = shared
            .into_iter()
            .filter(|(_, count)| *count >= 2)
            .filter_map(|(other, _)| {
                let score = vocabulary.score(profile, &entries[other as usize].function.profile);
                (score > 0.0).then_some((score, other as usize))
            })
            .collect();
        if let Some(members) = shapes.get(entry.function.shape.as_str()) {
            if members.len() <= MAX_SYMBOL_FANOUT && entry.function.tokens.len() >= 3 {
                scored.extend(
                    members
                        .iter()
                        .map(|other| *other as usize)
                        .filter(|other| *other != index)
                        .map(|other| (0.65, other)),
                );
            }
        }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        for (score, other) in scored.into_iter().take(LEADS_PER_FUNCTION) {
            keep(index, other, score, None);
        }
    }
    if let Some(vectors) = vectors {
        let units: Vec<Option<Vec<f32>>> = entries
            .iter()
            .map(|entry| {
                let text = function_text(
                    corpus.files[entry.path].source.as_deref(),
                    &entry.function.span,
                )?;
                unit_vector(&vectors.cached_head(text)?)
            })
            .collect();
        for index in 0..entries.len() {
            let Some(query) = units[index].as_ref().filter(|_| focused[index]) else {
                continue;
            };
            if deadline.check().is_err() {
                break;
            }
            let mut near: Vec<(f32, usize)> = units
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .filter_map(|(other, unit)| Some((cosine(query, unit.as_ref()?), other)))
                .filter(|(value, _)| *value >= MIN_NEIGHBOUR_COSINE)
                .collect();
            near.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            for (value, other) in near.into_iter().take(NEIGHBOURS_PER_FUNCTION) {
                keep(index, other, 0.5 + 0.4 * f64::from(value), Some(value));
            }
        }
    }
    let mut leads: Vec<Lead> = best.into_values().collect();
    leads.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then((a.left, a.right).cmp(&(b.left, b.right)))
    });
    leads.truncate(MAX_SCORED);
    leads
}

/// Lowered modules of the files being scored, shared with the engine's memo.
struct Modules<'a> {
    corpus: &'a Corpus,
    lowered: BTreeMap<&'a str, std::sync::Arc<Option<ModuleIr>>>,
}

impl<'a> Modules<'a> {
    fn get(&mut self, path: &'a str) -> Option<&ModuleIr> {
        if !self.lowered.contains_key(path) {
            if self.lowered.len() >= MODULE_CAPACITY {
                self.lowered.clear();
            }
            let module = self.corpus.files.get(path)?.lower_shared(path);
            self.lowered.insert(path, module);
        }
        self.lowered.get(path)?.as_ref().as_ref()
    }
}

/// Lower the files the leads name, best leads first, on the analysis workers:
/// scoring then reads the modules from the engine's memo. Half of the budget
/// stays for the scoring itself.
fn lower_ahead(corpus: &Corpus, entries: &[Entry<'_>], leads: &[Lead], deadline: &Deadline) {
    let mut seen = BTreeSet::new();
    // No further than the memo can hold: a module lowered ahead and then
    // dropped for the next one is lowered twice.
    let budget = crate::index::lowered_source_bytes();
    let mut held = 0usize;
    let paths: Vec<&str> = leads
        .iter()
        .flat_map(|lead| [entries[lead.left].path, entries[lead.right].path])
        .filter(|path| seen.insert(*path))
        .take(LOWERED_AHEAD)
        .take_while(|path| {
            held += corpus
                .files
                .get(*path)
                .and_then(|file| file.source.as_ref())
                .map_or(0, |source| source.len());
            held <= budget
        })
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let run = || {
        while deadline.remaining_fraction() > 0.5 {
            let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(path) = paths.get(index) else {
                break;
            };
            if let Some(file) = corpus.files.get(*path) {
                let _ = file.lower_shared(path);
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..crate::index::analysis_workers(paths.len()) {
            scope.spawn(run);
        }
        run();
    });
}

/// Score the leads on the analysis workers. An answer is `None` when the
/// budget ended before its lead, `Some(None)` when the pair cannot be scored.
fn score_all<'a>(
    session: &Session,
    vectors: Option<&Vectors>,
    corpus: &'a Corpus,
    entries: &[Entry<'a>],
    leads: &[&Lead],
    deadline: &Deadline,
) -> Vec<Option<Option<sci_ml::ViewsDecision>>> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<Option<sci_ml::ViewsDecision>>>> =
        leads.iter().map(|_| std::sync::Mutex::new(None)).collect();
    let run = || {
        let mut modules = Modules {
            corpus,
            lowered: BTreeMap::new(),
        };
        while deadline.remaining_fraction() >= BUDGET_FLOOR {
            let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(lead) = leads.get(index) else {
                break;
            };
            let answer = score(
                session,
                vectors,
                &mut modules,
                &entries[lead.left],
                &entries[lead.right],
            );
            *slots[index].lock().unwrap() = Some(answer);
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..crate::index::analysis_workers(leads.len()) {
            scope.spawn(run);
        }
        run();
    });
    slots
        .into_iter()
        .map(|slot| slot.into_inner().unwrap())
        .collect()
}

/// The cascade verdict on two whole functions.
fn score<'a>(
    session: &Session,
    vectors: Option<&Vectors>,
    modules: &mut Modules<'a>,
    left: &Entry<'a>,
    right: &Entry<'a>,
) -> Option<sci_ml::ViewsDecision> {
    let bundle = session.runtime().bundle.as_ref()?;
    let corpus = modules.corpus;
    let sources = [left, right].map(|entry| corpus.files[entry.path].source.as_deref());
    let (left_source, right_source) = (sources[0]?, sources[1]?);
    // Two lookups: the borrow of one module ends before the other starts.
    let left_ir = modules
        .get(left.path)?
        .functions
        .iter()
        .find(|f| f.id == left.function.local)?
        .clone();
    let right_ir = modules
        .get(right.path)?
        .functions
        .iter()
        .find(|f| f.id == right.function.local)?
        .clone();
    let spans = [left.function.span.span(), right.function.span.span()];
    let comparison = sci_blast::compare_chunks(&left_ir, &spans[0], &right_ir, &spans[1]).ok()?;
    // The exact vectors were fetched under the deadline by the caller.
    let project = |source: &str, span: &sci_ir::Span| match vectors {
        Some(vectors) => {
            let text = source.get(span.start as usize..span.end as usize)?;
            let projected: Vec<[f32; 128]> = vectors
                .cached(text)?
                .iter()
                .filter_map(|vector| bundle.project(vector))
                .collect();
            (!projected.is_empty()).then_some(projected)
        }
        None => Some(Vec::new()),
    };
    let x = project(left_source, &spans[0])?;
    let y = project(right_source, &spans[1])?;
    let raw = local_features(
        Fragment {
            ir: &left_ir,
            source: left_source,
            span: &spans[0],
            projections: &x,
        },
        Fragment {
            ir: &right_ir,
            source: right_source,
            span: &spans[1],
            projections: &y,
        },
        &comparison,
    );
    bundle
        .decide_views(&raw.pair.to_pair_view(), &raw.span, &raw.valid)
        .ok()
}

/// Location of a function, with the 1-based lines an agent opens.
fn place(corpus: &Corpus, entry: &Entry<'_>) -> Value {
    let span = &entry.function.span;
    let mut place = location(&corpus.id, entry.path, span);
    if let Some(source) = corpus.files[entry.path].source.as_deref() {
        let line = |byte: u64| {
            let end = (byte as usize).min(source.len());
            source.as_bytes()[..end]
                .iter()
                .filter(|b| **b == b'\n')
                .count()
                + 1
        };
        place["start_line"] = json!(line(span.0));
        place["end_line"] = json!(line(span.1.saturating_sub(1)));
    }
    place
}

/// The cascade gave a probability: an unknown vote (views that cannot be
/// compared, a contradiction between views) carries none.
fn known(pair: &sci_ml::HeadDecision) -> bool {
    pair.decision.is_some() || pair.confidence > 0.0
}

/// `name` occurs in `text` as a whole identifier.
fn mentions(text: &str, name: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    !name.is_empty()
        && text.match_indices(name).any(|(at, _)| {
            !text[..at].chars().next_back().is_some_and(word)
                && !text[at + name.len()..].chars().next().is_some_and(word)
        })
}

/// For each function the diff touched, the existing functions whose head
/// vector is closest, and whether the touched function already uses them. A
/// close function the new code does not call is the usual trace of a second
/// implementation; the cascade's probability is given when it sees a copy.
fn nearest<'a>(
    python: &[Entry<'a>],
    corpus: &'a Corpus,
    focus: &dyn Fn(&Entry<'_>) -> bool,
    vectors: &Vectors,
    session: &Session,
    modules: &mut Modules<'a>,
    deadline: &Deadline,
) -> Value {
    let text = |entry: &Entry<'a>| {
        function_text(
            corpus.files[entry.path].source.as_deref(),
            &entry.function.span,
        )
    };
    let touched: Vec<bool> = python.iter().map(focus).collect();
    let units: Vec<Option<Vec<f32>>> = python
        .iter()
        .map(|entry| unit_vector(&vectors.cached_head(text(entry)?)?))
        .collect();
    let indexed = units.iter().filter(|unit| unit.is_some()).count();
    let mut report = Vec::new();
    let mut review = 0usize;
    for (index, entry) in python.iter().enumerate() {
        if !touched[index] || entry.function.profile.boilerplate {
            continue;
        }
        if report.len() == MAX_NEAREST_QUERIES || deadline.remaining_fraction() < BUDGET_FLOOR {
            break;
        }
        let (Some(query), Some(source)) = (units[index].as_ref(), text(entry)) else {
            continue;
        };
        let mut near: Vec<(f32, usize)> = units
            .iter()
            .enumerate()
            .filter(|(other, _)| !touched[*other] && !nested(entry, &python[*other]))
            .filter_map(|(other, unit)| Some((cosine(query, unit.as_ref()?), other)))
            .filter(|(value, _)| *value >= MIN_NEAREST_COSINE)
            .collect();
        near.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        near.truncate(NEAREST_PER_FUNCTION);
        if near.is_empty() {
            continue;
        }
        let mut uses_one = false;
        let nearest: Vec<Value> = near
            .into_iter()
            .map(|(value, other)| {
                let existing = &python[other];
                let called = mentions(source, &existing.function.name);
                uses_one |= called;
                let mut item = json!({
                    "location": place(corpus, existing),
                    "name": existing.function.name,
                    "function_id": existing.function.id,
                    "cosine": (f64::from(value) * 1000.0).round() / 1000.0,
                    "called": called,
                });
                // The cascade reads exact vectors: those of short functions are
                // the cached head vectors, a long function is not encoded here.
                let decision = (deadline.remaining_fraction() >= BUDGET_FLOOR)
                    .then(|| score(session, Some(vectors), modules, entry, existing))
                    .flatten();
                // The cascade recognises copies, not a second writing of the
                // same purpose: a low probability beside a close vector would
                // read as an all-clear it is not, so only a copy is reported.
                if let Some(pair) = decision.as_ref().map(|decision| &decision.pair) {
                    if known(pair) && pair.p >= 0.5 {
                        item["p_duplicate"] = json!(pair.p);
                        item["is_duplicate"] = json!(pair.decision);
                    }
                }
                item
            })
            .collect();
        review += usize::from(!uses_one);
        report.push(json!({
            "function": place(corpus, entry),
            "name": entry.function.name,
            "uses_one": uses_one,
            "nearest": nearest,
        }));
    }
    json!({
        "functions": report,
        "review": review,
        "indexed_vectors": indexed,
        "candidates": python.len(),
        "complete": indexed == python.len(),
        "min_cosine": MIN_NEAREST_COSINE,
        "evidence": "G3_VECTOR",
        "proof_level": "P1_HEURISTIC",
        "reading": "`nearest` lists the existing functions closest to each changed function. `review` counts the changed functions that use none of them (`uses_one: false`): open their nearest functions before keeping a second implementation. `p_duplicate` is present only when the copy detector also sees a copy; its absence clears nothing, a rewrite of the same purpose is not a copy.",
    })
}

/// Cosine from which the nearest existing function of a changed function is
/// worth a sentence in `recommendation`. On the drafts of `bench/depth_eval`,
/// 0.5 names the helper for 30 of the 45 drafts that rewrite one and speaks
/// for 8 of the 87 drafts that have nothing to find; 0.45 gives 37 and 15,
/// 0.55 gives 25 and 1. Below it the lead stays in `data.ml.nearest_existing`.
/// Those counts were taken with head views of 256 tokens. With the 128 of
/// today's default the head of a long helper sits further from a draft, and
/// the sentence names the helper less often (`docs/RESULTS.md` has the count);
/// the threshold was kept, a lower one speaks as often for drafts that already
/// call their helper.
pub const RECOMMEND_COSINE: f64 = 0.5;

/// One sentence for the reader who stops at `recommendation`: the best
/// learned lead of a change. It is advisory: the verdict and the gate report
/// do not move, and a recommendation the engine wrote stays.
pub(crate) fn recommend(out: &mut Value) {
    if !out["recommendation"].is_null() {
        return;
    }
    let at = |place: &Value| {
        format!(
            "{}:{}",
            place["path"].as_str().unwrap_or("?"),
            place["start_line"].as_u64().unwrap_or(0)
        )
    };
    let ml = &out["data"]["ml"];
    let duplicate = ml["probable_duplicates"]
        .as_array()
        .and_then(|pairs| pairs.first())
        // The list opens with the decided pairs; an undecided one is not a sentence.
        .filter(|pair| pair["is_duplicate"] == true)
        .map(|pair| {
            format!(
                "Probable duplicate (learned, p = {:.2}): `{}` at {} and `{}` at {}. Open both: if they do the same job, keep one. Advisory, the verdict does not depend on it.",
                pair["p_duplicate"].as_f64().unwrap_or(0.0),
                pair["names"][0].as_str().unwrap_or("?"),
                at(&pair["left"]),
                pair["names"][1].as_str().unwrap_or("?"),
                at(&pair["right"]),
            )
        });
    let near = || {
        ml["nearest_existing"]["functions"]
            .as_array()?
            .iter()
            .filter(|function| function["uses_one"] == false)
            .filter_map(|function| {
                let first = function["nearest"].as_array()?.first()?;
                let cosine = first["cosine"].as_f64()?;
                (cosine >= RECOMMEND_COSINE).then_some((cosine, function, first))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(cosine, function, first)| {
                format!(
                    "`{}` at {} is close to the existing `{}` at {} (cosine {cosine:.2}) and calls none of its nearest functions. Open it before keeping a second implementation. Advisory, the verdict does not depend on it.",
                    function["name"].as_str().unwrap_or("?"),
                    at(&function["function"]),
                    first["name"].as_str().unwrap_or("?"),
                    at(&first["location"]),
                )
            })
    };
    // Nothing to report and an encoder that was not ready: silence here
    // would read as an all-clear the check did not give.
    let loading = || {
        (ml["depth"]["note"] == super::device::STILL_LOADING).then(|| {
            "The code encoder is still loading: the changed functions were not compared with the existing ones by meaning. Call check_diff again in a few seconds. Advisory, the verdict does not depend on it.".to_owned()
        })
    };
    if let Some(text) = duplicate.or_else(near).or_else(loading) {
        out["recommendation"] = json!(text);
    }
}

/// Add `data.ml.probable_duplicates` to `out`. With `focus`, only pairs with
/// at least one focused function (the functions a diff touched) are scored.
pub(crate) fn enrich(
    out: &mut Value,
    corpus: &Corpus,
    scope: &Scope,
    focus: Option<&dyn Fn(&Entry<'_>) -> bool>,
    limit: usize,
    deadline: &Deadline,
    session: &Session,
) {
    let runtime = session.runtime();
    let Some(bundle) = &runtime.bundle else {
        return;
    };
    if bundle.abi() != 2 || !bundle.certified() {
        return;
    }
    let vectors = match route_vectors(runtime) {
        Ok(vectors) => vectors,
        Err(reason) => {
            out["data"]["ml"]["probable_duplicates_reason"] = json!(reason);
            return;
        }
    };
    let python: Vec<Entry<'_>> = crate::search::entries(corpus, scope)
        .into_iter()
        .filter(|entry| entry.path.ends_with(".py"))
        .collect();
    let entries: Vec<Entry<'_>> = python.iter().copied().filter(eligible).collect();
    if let Some(vectors) = vectors {
        let text = |entry: &Entry<'_>| {
            function_text(
                corpus.files[entry.path].source.as_deref(),
                &entry.function.span,
            )
        };
        // The functions of the diff first: they are the queries.
        if let Some(focus) = focus {
            let touched: Vec<&str> = python
                .iter()
                .filter(|entry| focus(entry))
                .filter_map(text)
                .collect();
            vectors.prefetch(&touched, true, &|| deadline.remaining_fraction() > 0.2);
        }
        let texts: Vec<&str> = python.iter().filter_map(text).collect();
        vectors.prefetch(&texts, true, &|| deadline.remaining_fraction() > 0.5);
        // An encoder that is still loading: the answer below reads the
        // vectors already stored and says what it lacked.
        if let Some(reason) = vectors.failure() {
            out["data"]["ml"]["depth"]["note"] = json!(reason);
        }
    }
    let leads = leads(&entries, corpus, focus, vectors, deadline);
    lower_ahead(corpus, &entries, &leads, deadline);
    let mut modules = Modules {
        corpus,
        lowered: BTreeMap::new(),
    };
    let mut found = Vec::new();
    let mut scored = 0usize;
    let mut complete = true;
    let mut decisions: Vec<(&Lead, sci_ml::ViewsDecision)> = Vec::new();
    // With vectors, the pairs whose two functions are already encoded come
    // first: they cost no encoding, so a budget that ends early has read the
    // most pairs. The others follow, best lead first, and the cache keeps
    // what they encode for the next call.
    let texts_of = |lead: &Lead| -> Vec<&str> {
        [lead.left, lead.right]
            .iter()
            .filter_map(|side| {
                let entry = &entries[*side];
                function_text(
                    corpus.files[entry.path].source.as_deref(),
                    &entry.function.span,
                )
            })
            .collect()
    };
    let (encoded, pending): (Vec<&Lead>, Vec<&Lead>) = leads.iter().partition(|lead| {
        vectors.is_none_or(|vectors| {
            texts_of(lead)
                .iter()
                .all(|text| vectors.cached(text).is_some())
        })
    });
    let ordered: Vec<&Lead> = encoded.into_iter().chain(pending).collect();
    for chunk in ordered.chunks(SCORING_CHUNK) {
        if deadline.remaining_fraction() < BUDGET_FLOOR {
            complete = false;
            break;
        }
        let mut ready: Vec<&Lead> = Vec::with_capacity(chunk.len());
        for &lead in chunk {
            if let Some(vectors) = vectors {
                // The learned heads read the exact vectors of the two functions.
                let texts = texts_of(lead);
                vectors.prefetch(&texts, false, &|| {
                    deadline.remaining_fraction() > BUDGET_FLOOR
                });
                if texts.iter().any(|text| vectors.cached(text).is_none()) {
                    complete = false;
                    continue;
                }
            }
            ready.push(lead);
        }
        let answers = score_all(session, vectors, corpus, &entries, &ready, deadline);
        for (lead, answer) in ready.into_iter().zip(answers) {
            match answer {
                Some(Some(decision)) => decisions.push((lead, decision)),
                Some(None) => {}
                None => complete = false,
            }
        }
    }
    for (lead, decision) in &decisions {
        let (left, right) = (&entries[lead.left], &entries[lead.right]);
        scored += 1;
        let pair = &decision.pair;
        if !known(pair) || (pair.p < MIN_REPORTED_P && pair.decision != Some(true)) {
            continue;
        }
        let significance =
            sci_blast::Significance::between(&left.function.profile, &right.function.profile);
        let production = !is_test_path(left.path) && !is_test_path(right.path);
        let mut finding = json!({
            "left": place(corpus, left),
            "right": place(corpus, right),
            "names": [left.function.name, right.function.name],
            "function_ids": [left.function.id, right.function.id],
            "p_duplicate": pair.p,
            "decided": pair.decision.is_some(),
            "is_duplicate": pair.decision,
            "reason": pair.reason,
            "p_factorizable": decision.p_factorizable,
            "scope": if production { "production" } else { "test" },
            "operations": [significance.operations.0, significance.operations.1],
            "symbol_agreement": significance.symbol_agreement,
            "evidence": "ML_CALIBRATED",
            "proof_level": "P1_HEURISTIC",
        });
        if let Some(value) = lead.cosine {
            finding["cosine"] = json!(value);
        }
        found.push(Found {
            production,
            decided: pair.decision == Some(true),
            // The model is sure of most pairs it reports: beyond two decimals
            // its probability orders nothing, the shared vocabulary does.
            p: (pair.p * 100.0).round() / 100.0,
            agreement: significance.symbol_agreement.unwrap_or(0.0),
            operations: significance.operations.0.min(significance.operations.1),
            finding,
        });
    }
    // Production code first, then the surest pairs. Among those, the pairs
    // that name the same things, largest first: a long function written
    // twice is worth more of the reader's time than two one-line twins.
    found.sort_by(|a, b| {
        (b.production, b.decided)
            .cmp(&(a.production, a.decided))
            .then(b.p.total_cmp(&a.p))
            .then((b.agreement >= SHARED_VOCABULARY).cmp(&(a.agreement >= SHARED_VOCABULARY)))
            .then(b.operations.cmp(&a.operations))
            .then(b.agreement.total_cmp(&a.agreement))
    });
    let total = found.len();
    let decided = found.iter().filter(|pair| pair.decided).count();
    let production = found.iter().filter(|pair| pair.production).count();
    let nearest = match (vectors, focus) {
        (Some(vectors), Some(focus)) => Some(nearest(
            &python,
            corpus,
            focus,
            vectors,
            session,
            &mut modules,
            deadline,
        )),
        _ => None,
    };
    let ml = &mut out["data"]["ml"];
    if let Some(nearest) = nearest {
        ml["nearest_existing"] = nearest;
    }
    ml["probable_duplicates"] = found
        .into_iter()
        .take(limit)
        .map(|pair| pair.finding)
        .collect();
    ml["probable_duplicates_summary"] = json!({
        "functions": entries.len(),
        "candidate_pairs": leads.len(),
        "scored_pairs": scored,
        "reported": total,
        "production": production,
        "test": total - production,
        "decided": decided,
        "complete": complete,
        "truncated": total > limit,
        "min_p": MIN_REPORTED_P,
        "reading": "Pairs of whole functions the learned model scores as clones: a lead to open, never a proof. `p_duplicate` was calibrated on benchmark clone pairs; on real repositories read by hand, most reported pairs are near-duplicates (twin methods, thin wrappers, two cases of one test) and some only share an idiom. Production code comes first, tests are counted apart. Within each, the pairs whose two functions name the same things (`symbol_agreement` of 0.8 or more) come first: read by hand, those were duplicates or close variants more than nine times in ten, the others less than one time in two.",
    });
}

#[cfg(test)]
mod tests {
    use super::{mentions, recommend};
    use serde_json::json;

    #[test]
    fn the_recommendation_names_the_best_learned_lead_and_never_overwrites() {
        let place = |path: &str, line: u64| json!({"path": path, "start_line": line});
        let pair = json!({
            "names": ["pick_bool", "resolve_flag"],
            "left": place("rich/_pick.py", 1),
            "right": place("rich/flag_resolver.py", 4),
            "p_duplicate": 0.996,
            "is_duplicate": true,
        });
        let nearest = |cosine: f64, uses_one: bool| {
            json!({"functions": [{
                "name": "partition_line",
                "function": place("rich/layout_clip.py", 6),
                "uses_one": uses_one,
                "nearest": [{"name": "split_text", "location": place("rich/cells.py", 279), "cosine": cosine}],
            }]})
        };

        let mut out =
            json!({"recommendation": null, "data": {"ml": {"probable_duplicates": [pair]}}});
        recommend(&mut out);
        let text = out["recommendation"].as_str().unwrap();
        assert!(text.starts_with("Probable duplicate (learned, p = 1.00): `pick_bool` at rich/_pick.py:1 and `resolve_flag` at rich/flag_resolver.py:4."));

        let mut out = json!({"recommendation": null, "data": {"ml": {
            "probable_duplicates": [], "nearest_existing": nearest(0.83, false)}}});
        recommend(&mut out);
        let text = out["recommendation"].as_str().unwrap();
        assert!(text.starts_with("`partition_line` at rich/layout_clip.py:6 is close to the existing `split_text` at rich/cells.py:279 (cosine 0.83)"));

        // A distant neighbour, or a changed function that already calls one, says nothing.
        for quiet in [nearest(0.47, false), nearest(0.9, true)] {
            let mut out =
                json!({"recommendation": null, "data": {"ml": {"nearest_existing": quiet}}});
            recommend(&mut out);
            assert!(out["recommendation"].is_null());
        }

        // A recommendation of the deterministic engine stays.
        let mut out = json!({"recommendation": "Index the requested revision.", "data": {"ml": {
            "probable_duplicates": [json!({"names": ["a", "b"], "p_duplicate": 0.9, "is_duplicate": true})]}}});
        recommend(&mut out);
        assert_eq!(out["recommendation"], "Index the requested revision.");

        // A pair the model did not decide is listed, not recommended.
        let mut out = json!({"recommendation": null, "data": {"ml": {
            "probable_duplicates": [json!({"names": ["a", "b"], "p_duplicate": 0.6, "is_duplicate": null})]}}});
        recommend(&mut out);
        assert!(out["recommendation"].is_null());
    }

    #[test]
    fn an_encoder_that_is_still_loading_is_said_when_there_is_nothing_else_to_say() {
        let loading = json!({"requested": 2, "effective": 2, "note": crate::ml::STILL_LOADING});
        let mut out = json!({"recommendation": null, "data": {"ml": {
            "depth": loading, "probable_duplicates": []}}});
        recommend(&mut out);
        let said = out["recommendation"].as_str().unwrap();
        assert!(said.starts_with("The code encoder is still loading"));
        assert!(said.contains("Call check_diff again"));

        // A lead found without the encoder is worth more than the notice.
        let mut out = json!({"recommendation": null, "data": {"ml": {
            "depth": loading,
            "probable_duplicates": [json!({"names": ["a", "b"], "p_duplicate": 0.9, "is_duplicate": true,
                "left": {"path": "a.py", "start_line": 1}, "right": {"path": "b.py", "start_line": 1}})]}}});
        recommend(&mut out);
        assert!(out["recommendation"]
            .as_str()
            .unwrap()
            .starts_with("Probable duplicate"));

        // Any other note (a depth that is not installed) stays where it is.
        let mut out = json!({"recommendation": null, "data": {"ml": {
            "depth": {"requested": 2, "effective": 1, "note": "depth 2 needs the `full` bundle"},
            "probable_duplicates": []}}});
        recommend(&mut out);
        assert!(out["recommendation"].is_null());
    }

    #[test]
    fn a_name_is_mentioned_only_as_a_whole_identifier() {
        assert!(mentions("return split_text(line, width)", "split_text"));
        assert!(mentions("cells.split_text (line)", "split_text"));
        assert!(mentions("split_text", "split_text"));
        assert!(!mentions("return _split_text(line)", "split_text"));
        assert!(!mentions("return split_text_at(line)", "split_text"));
        assert!(!mentions("return résplit(line)", "split"));
        assert!(!mentions("anything", ""));
    }
}
