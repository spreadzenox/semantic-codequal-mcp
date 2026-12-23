use crate::compare::{blast_ranges, compare_fingerprints, resolve, slice_tokens};
use crate::contract::{FunctionRef, Scope, Target};
use crate::index::{matches_scope, Cache, Corpus, FileRecord, Function, Interval};
use crate::policy::Policy;
use crate::{digest, location, Deadline, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use similar::{ChangeTag, TextDiff};
use std::collections::{BTreeMap, BTreeSet};

const MAX_PAIRS: usize = 20_000;
const MAX_SAME_SHAPE: usize = 16;
const MAX_CROSS_FILE_ALIGNMENTS: usize = 256;
/// External symbols required before an identical vocabulary proposes a
/// cross-file alignment.
const MIN_VOCABULARY_SYMBOLS: usize = 3;
/// Cache domain of per-file local repeats; bump when their filter changes.
const REPEATS_DOMAIN: &str = "sci/repeats/2";
pub(crate) const SUMMARY_LIMIT: usize = 25;
type Token = (String, usize);

#[derive(Clone, Copy)]
pub(crate) struct Entry<'a> {
    pub path: &'a str,
    pub function: &'a Function,
}

pub(crate) fn entries<'a>(corpus: &'a Corpus, scope: &'a Scope) -> Vec<Entry<'a>> {
    corpus
        .scoped(scope)
        .flat_map(|(path, file)| {
            file.functions
                .iter()
                .filter(|f| matches_scope(scope, path, f))
                .map(move |function| Entry { path, function })
        })
        .collect()
}

#[derive(Clone)]
pub(crate) struct Duplicate<'a> {
    left: Entry<'a>,
    right: Entry<'a>,
    ranges: [Interval; 2],
    segments: [Vec<Interval>; 2],
    kind: &'static str,
}

impl Duplicate<'_> {
    pub fn substantial(&self) -> bool {
        self.ranges.iter().all(|span| span.1 - span.0 >= 64)
    }

    fn new<'a>(left: Entry<'a>, right: Entry<'a>, kind: &'static str) -> Duplicate<'a> {
        let spans = [left.function.span.clone(), right.function.span.clone()];
        Duplicate {
            left,
            right,
            kind,
            segments: [vec![spans[0].clone()], vec![spans[1].clone()]],
            ranges: spans,
        }
    }

    fn key(&self) -> (&str, &str, u64, u64, u64, u64) {
        (
            &self.left.function.id,
            &self.right.function.id,
            self.ranges[0].0,
            self.ranges[0].1,
            self.ranges[1].0,
            self.ranges[1].1,
        )
    }

    pub fn entries(&self) -> [Entry<'_>; 2] {
        [self.left, self.right]
    }

    fn tokens(&self, scope: &Scope) -> Vec<(Entry<'_>, usize)> {
        self.entries()
            .into_iter()
            .zip(&self.segments)
            .flat_map(|(entry, segments)| {
                slice_tokens(&entry.function.tokens, segments)
                    .into_iter()
                    .filter(move |&index| in_scope(scope, entry, &entry.function.tokens[index]))
                    .map(move |index| (entry, index))
            })
            .collect()
    }

    fn fingerprint(&self, corpus: &Corpus) -> [String; 2] {
        let pair: Vec<_> = self
            .entries()
            .into_iter()
            .zip(&self.ranges)
            .map(|(entry, span)| {
                corpus.files[entry.path]
                    .source
                    .as_ref()
                    .and_then(|code| code.get(span.0 as usize..span.1 as usize))
            })
            .collect();
        crate::finding_fingerprint(&("duplicate_regression", self.kind, pair))
    }

    fn locations(&self, corpus: &Corpus) -> Vec<Value> {
        self.entries()
            .into_iter()
            .zip(&self.ranges)
            .map(|(entry, span)| location(&corpus.id, entry.path, span))
            .collect()
    }
}

pub(crate) struct Search<'a> {
    pub found: Vec<Duplicate<'a>>,
    pub truncated: bool,
}

pub(crate) fn duplicates<'a>(
    cache: &Cache,
    corpus: &'a Corpus,
    scope: &'a Scope,
    intra_only: bool,
    changed: Option<&BTreeSet<String>>,
    deadline: &Deadline,
) -> Result<Search<'a>> {
    let active = |e: Entry<'_>| changed.is_none_or(|ids| ids.contains(&e.function.id));
    if changed.is_some_and(BTreeSet::is_empty) {
        return Ok(Search {
            found: Vec::new(),
            truncated: false,
        });
    }
    let list = entries(corpus, scope);
    if changed.is_some() && !list.iter().any(|&e| active(e)) {
        return Ok(Search {
            found: Vec::new(),
            truncated: false,
        });
    }
    let mut found = Vec::new();
    let mut pairs = BTreeSet::new();
    let mut truncated = false;
    if !intra_only {
        'levels: for level in 0..4 {
            let wanted = changed.map(|_| {
                list.iter()
                    .filter(|&&e| active(e))
                    .filter_map(|e| {
                        e.function
                            .fingerprints
                            .as_ref()
                            .map(|keys| keys[level].as_str())
                    })
                    .collect::<BTreeSet<_>>()
            });
            let mut buckets = BTreeMap::<&str, Vec<usize>>::new();
            for (index, entry) in list.iter().enumerate() {
                if let Some(keys) = entry
                    .function
                    .fingerprints
                    .as_ref()
                    .filter(|_| entry.function.tokens.len() >= 2)
                {
                    if wanted
                        .as_ref()
                        .is_some_and(|w| !w.contains(keys[level].as_str()))
                    {
                        continue;
                    }
                    buckets.entry(&keys[level]).or_default().push(index);
                }
            }
            for bucket in buckets.into_values().filter(|bucket| bucket.len() > 1) {
                deadline.check()?;
                for (offset, &a) in bucket.iter().enumerate() {
                    for &b in &bucket[offset + 1..] {
                        if (active(list[a]) || active(list[b]))
                            && !pairs.contains(&(a, b))
                            && whole_function_reportable(corpus, level, list[a], list[b])
                        {
                            pairs.insert((a, b));
                            let left = list[a];
                            let right = list[b];
                            let kind = ["exact", "renamed", "structural", "structural"][level];
                            found.push(Duplicate::new(left, right, kind));
                            if found.len() >= MAX_PAIRS {
                                truncated = true;
                                break 'levels;
                            }
                        }
                    }
                }
            }
        }
    }
    let (probes, probes_truncated) = if intra_only || found.len() >= MAX_PAIRS {
        (Vec::new(), false)
    } else {
        let (raw_probes, cut) = cross_file_probes(&list, changed, &pairs);
        let filtered: Vec<(usize, usize)> = raw_probes
            .into_iter()
            .filter(|&(a, b)| {
                structural_semantically_compatible(
                    corpus,
                    list[a],
                    list[b],
                    &[list[a].function.span.clone(), list[b].function.span.clone()],
                )
            })
            .collect();
        (filtered, cut)
    };

    // Local BLAST finds repeat blocks that do not share a whole-function hash.
    // A gate uses the same indexed function probes for local and remote
    // pairs. Full within-file fragment discovery remains a scan operation.
    let local: BTreeSet<&str> = corpus
        .scoped(scope)
        .filter(|(_, file)| {
            changed.is_none()
                && !file.functions.is_empty()
                && (file
                    .functions
                    .iter()
                    .any(|f| f.profile.operations >= sci_blast::MIN_SIGNIFICANT_OPERATIONS)
                    || file
                        .functions
                        .iter()
                        .filter(|f| f.span.1 - f.span.0 >= 64)
                        .count()
                        >= 2)
        })
        .map(|(path, _)| path)
        .collect();
    // Local repeats are a pure function of the file source: reuse them.
    let mut repeats = BTreeMap::new();
    let mut keys = BTreeMap::new();
    for &path in &local {
        deadline.check()?;
        let Some(key) = LocalRepeats::key(path, &corpus.files[path]) else {
            continue;
        };
        match cache.repeats(&key)? {
            Some(hit) => {
                repeats.insert(path, hit);
            }
            None => {
                keys.insert(path, key);
            }
        }
    }
    // Lower every other file the search needs once, on the bounded pool.
    let probed: BTreeSet<&str> = probes
        .iter()
        .flat_map(|&(a, b)| [list[a].path, list[b].path])
        .collect();
    let mut jobs: BTreeMap<&str, Lowering<'_>> = BTreeMap::new();
    for path in probed.iter().copied().chain(keys.keys().copied()) {
        jobs.entry(path).or_insert_with(|| Lowering {
            path,
            file: &corpus.files[path],
            blast: keys.contains_key(path),
        });
    }
    let jobs: Vec<Lowering<'_>> = jobs.into_values().collect();
    // Modules are read from the engine's memo, never copied, and only the
    // files of a cross-file probe stay held past their own pass: a lowered
    // module weighs hundreds of times its source.
    let lowered = crate::index::parallel_map(&jobs, deadline, "lowered_files", |job| {
        let module = job.file.lower_shared(job.path);
        let report = match ((*module).as_ref(), job.blast) {
            (Some(module), true) => Some(LocalRepeats::of(blast_ranges(module, deadline)?)),
            (None, true) => Some(LocalRepeats::default()),
            _ => None,
        };
        Ok((probed.contains(job.path).then_some(module), report))
    })?;
    let mut modules = BTreeMap::new();
    for (job, (module, report)) in jobs.iter().zip(lowered) {
        if let Some(module) = module {
            modules.insert(job.path, module);
        }
        if let Some(report) = report {
            if let Some(key) = keys.get(job.path) {
                cache.save_repeats(key, &report, deadline)?;
            }
            repeats.insert(job.path, report);
        }
    }

    if !intra_only {
        truncated |= probes_truncated;
        truncated |= cross_file_alignments(corpus, &list, &probes, &modules, &mut found, deadline)?;
    }

    let mut seen_ranges: BTreeMap<(&str, &str), Vec<[Interval; 2]>> = BTreeMap::new();
    for pair in &found {
        seen_ranges
            .entry((
                pair.left.function.id.as_str(),
                pair.right.function.id.as_str(),
            ))
            .or_default()
            .push(pair.ranges.clone());
    }
    for (path, file) in corpus.scoped(scope) {
        deadline.check()?;
        if found.len() >= MAX_PAIRS {
            break;
        }
        let Some(report) = repeats.remove(path) else {
            continue;
        };
        truncated |= report.truncated;
        for repeat in report.repeats {
            if intra_only && repeat.functions[0] != repeat.functions[1] {
                continue;
            }
            let lookup = |id| {
                file.functions
                    .iter()
                    .find(|f| f.local == id)
                    .filter(|f| matches_scope(scope, path, f))
            };
            let (Some(left), Some(right)) =
                (lookup(repeat.functions[0]), lookup(repeat.functions[1]))
            else {
                continue;
            };
            let Repeat {
                ranges,
                segments,
                kind,
                ..
            } = repeat;
            // A tandem repeat aligned onto itself is not a copy.
            if left.id == right.id && ranges[0].intersects(&ranges[1]) {
                continue;
            }
            let left_entry = Entry {
                path,
                function: left,
            };
            let right_entry = Entry {
                path,
                function: right,
            };
            let kind_str = match kind.as_str() {
                "exact" => "exact",
                "renamed" => "renamed",
                _ => "structural",
            };
            if kind_str == "structural"
                && !structural_semantically_compatible(corpus, left_entry, right_entry, &ranges)
            {
                continue;
            }
            if seen_ranges
                .get(&(left.id.as_str(), right.id.as_str()))
                .is_some_and(|existing| {
                    existing
                        .iter()
                        .any(|r| r[0].contains(&ranges[0]) && r[1].contains(&ranges[1]))
                })
            {
                continue;
            }
            seen_ranges
                .entry((left.id.as_str(), right.id.as_str()))
                .or_default()
                .push(ranges.clone());
            found.push(Duplicate {
                left: left_entry,
                right: right_entry,
                ranges,
                segments,
                kind: kind_str,
            });
            if found.len() >= MAX_PAIRS {
                truncated = true;
                break;
            }
        }
    }
    found.retain(|pair| {
        pair.entries()
            .into_iter()
            .zip(&pair.ranges)
            .all(|(entry, span)| in_scope(scope, entry, span))
    });
    found.sort_unstable_by(|a, b| a.key().cmp(&b.key()));
    found.dedup_by(|a, b| a.key() == b.key());
    deadline.progress("duplicate_pairs", found.len());
    Ok(Search { found, truncated })
}

/// Reportable local Code-BLAST repeats of one file. They depend only on the
/// file path and source, so they are persisted and reused by warm gates and
/// repeated scans instead of re-lowering the file.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct LocalRepeats {
    pub truncated: bool,
    pub repeats: Vec<Repeat>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Repeat {
    pub functions: [u32; 2],
    pub ranges: [Interval; 2],
    pub segments: [Vec<Interval>; 2],
    pub kind: String,
}

impl LocalRepeats {
    fn key(path: &str, file: &FileRecord) -> Option<String> {
        let source = file.source.as_deref()?;
        Some(digest(&(
            REPEATS_DOMAIN,
            sci_blast::BLAST_VERSION,
            path,
            source,
        )))
    }

    fn of(report: sci_blast::SearchResult) -> Self {
        let interval = |spans: &[sci_ir::Span]| spans.iter().map(Interval::from).collect();
        Self {
            truncated: report.stats.truncated,
            repeats: report
                .candidates
                .into_iter()
                .filter(|candidate| candidate.significance.reportable())
                .map(|candidate| Repeat {
                    functions: [candidate.left.function, candidate.right.function],
                    ranges: [
                        (&candidate.left.span).into(),
                        (&candidate.right.span).into(),
                    ],
                    segments: [
                        interval(&candidate.left.segments),
                        interval(&candidate.right.segments),
                    ],
                    kind: crate::compare::clone_kind(&candidate.class).into(),
                })
                .collect(),
        }
    }
}

/// One file to re-lower for the duplicate search, with its local BLAST pass
/// when the file itself is inspected.
struct Lowering<'a> {
    path: &'a str,
    file: &'a FileRecord,
    blast: bool,
}

impl crate::index::JobSize for Lowering<'_> {
    fn job_size(&self) -> usize {
        self.file.source.as_ref().map_or(0, |source| source.len())
    }
}

/// Whole-function hash matches. Exact and alpha-renamed copies are reported
/// at any size unless both are constructor boilerplate; structural matches
/// (equal opcode skeletons) must also pass the size, vocabulary and literal
/// compatibility filters.
fn whole_function_reportable(
    corpus: &Corpus,
    level: usize,
    left: Entry<'_>,
    right: Entry<'_>,
) -> bool {
    let significance =
        sci_blast::Significance::between(&left.function.profile, &right.function.profile);
    if level < 2 {
        !significance.noise.contains(&sci_blast::Noise::Boilerplate)
    } else {
        (significance.reportable() || significance.reportable_as_whole_functions())
            && structural_semantically_compatible(
                corpus,
                left,
                right,
                &[left.function.span.clone(), right.function.span.clone()],
            )
    }
}

fn extract_span_literals(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' || b == b'"' {
            let quote = b;
            let triple = bytes.get(i + 1) == Some(&quote) && bytes.get(i + 2) == Some(&quote);
            i += if triple { 3 } else { 1 };
            let start = i;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if triple
                    && bytes[i] == quote
                    && bytes.get(i + 1) == Some(&quote)
                    && bytes.get(i + 2) == Some(&quote)
                {
                    let val = text.get(start..i).unwrap_or("").trim();
                    if val.len() >= 2 && val.len() <= 64 {
                        out.insert(val.to_owned());
                    }
                    i += 3;
                    break;
                }
                if !triple && bytes[i] == quote {
                    let val = text.get(start..i).unwrap_or("").trim();
                    if val.len() >= 2 && val.len() <= 64 {
                        out.insert(val.to_owned());
                    }
                    i += 1;
                    break;
                }
                if !triple && bytes[i] == b'\n' {
                    break;
                }
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    out
}

fn extract_span_calls(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
            {
                i += 1;
            }
            let ident = &text[start..i];
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if bytes.get(j) == Some(&b'(') {
                let leaf = ident.trim_matches('.');
                if !matches!(
                    leaf,
                    "if" | "for"
                        | "while"
                        | "def"
                        | "class"
                        | "return"
                        | "with"
                        | "except"
                        | "len"
                        | "str"
                        | "int"
                        | "float"
                        | "bool"
                        | "list"
                        | "dict"
                        | "set"
                        | "tuple"
                        | "range"
                        | "isinstance"
                        | "getattr"
                        | "setattr"
                        | "hasattr"
                        | "print"
                        | "super"
                ) && !leaf.is_empty()
                {
                    out.insert(leaf.to_owned());
                }
            }
            continue;
        }
        i += 1;
    }
    out
}

fn is_command_call(sym: &str) -> bool {
    matches!(
        sym,
        "subprocess.run"
            | "subprocess.call"
            | "subprocess.check_output"
            | "subprocess.check_call"
            | "subprocess.Popen"
            | "os.system"
            | "os.popen"
            | "exec.Command"
            | "Command.new"
            | "run"
            | "check_output"
            | "Popen"
    )
}

/// Filter out unrelated structural false positives (e.g. `try/except` blocks
/// calling completely disjoint APIs, or `subprocess.run(['git',...])` vs
/// `subprocess.run(['tar',...])`). Never called on exact or renamed matches.
fn structural_semantically_compatible(
    corpus: &Corpus,
    left: Entry<'_>,
    right: Entry<'_>,
    ranges: &[Interval; 2],
) -> bool {
    let text = |entry: Entry<'_>, span: &Interval| -> &str {
        corpus
            .files
            .get(entry.path)
            .and_then(|f| f.source.as_deref())
            .and_then(|s| s.get(span.0 as usize..span.1 as usize))
            .unwrap_or("")
    };
    let lt = text(left, &ranges[0]);
    let rt = text(right, &ranges[1]);
    let whole = ranges[0] == left.function.span && ranges[1] == right.function.span;
    let (ls, rs): (BTreeSet<String>, BTreeSet<String>) = if whole
        && !left.function.profile.symbols.is_empty()
        && !right.function.profile.symbols.is_empty()
    {
        (
            left.function.profile.symbols.iter().cloned().collect(),
            right.function.profile.symbols.iter().cloned().collect(),
        )
    } else {
        (extract_span_calls(lt), extract_span_calls(rt))
    };
    let shared_syms = ls.intersection(&rs).count();
    if ls.len() >= 2 && rs.len() >= 2 && shared_syms == 0 {
        return false;
    }
    let ll = extract_span_literals(lt);
    let rl = extract_span_literals(rt);
    if !ll.is_empty() && !rl.is_empty() && ll.is_disjoint(&rl) {
        let cmd = ls.iter().any(|s| is_command_call(s)) || rs.iter().any(|s| is_command_call(s));
        let sym_dice = if ls.is_empty() && rs.is_empty() {
            0.0
        } else {
            (2.0 * shared_syms as f64) / (ls.len() + rs.len()) as f64
        };
        if cmd || sym_dice < 0.5 {
            return false;
        }
    }
    true
}

/// Cross-file pairs worth a bounded alignment, in deterministic order, and
/// whether the probe budget cut the list short.
fn cross_file_probes(
    entries: &[Entry<'_>],
    changed: Option<&BTreeSet<String>>,
    normalized_matches: &BTreeSet<(usize, usize)>,
) -> (Vec<(usize, usize)>, bool) {
    // Candidate pairs share an opcode skeleton, or the exact same external
    // vocabulary (a copied helper whose calls resolve differently, e.g. a
    // local function re-imported by another module).
    let mut shapes = BTreeMap::<&str, Vec<usize>>::new();
    let mut vocabularies = BTreeMap::<&[String], Vec<usize>>::new();
    if let Some(ids) = changed {
        for entry in entries.iter().filter(|e| ids.contains(&e.function.id)) {
            shapes.entry(&entry.function.shape).or_default();
            vocabularies
                .entry(&entry.function.profile.symbols)
                .or_default();
        }
    }
    for (index, entry) in entries.iter().enumerate() {
        if entry.function.fingerprints.is_some() && entry.function.tokens.len() >= 5 {
            if changed.is_none() || shapes.contains_key(entry.function.shape.as_str()) {
                shapes.entry(&entry.function.shape).or_default().push(index);
            }
            if entry.function.profile.symbols.len() >= MIN_VOCABULARY_SYMBOLS
                && (changed.is_none()
                    || vocabularies.contains_key(entry.function.profile.symbols.as_slice()))
            {
                vocabularies
                    .entry(&entry.function.profile.symbols)
                    .or_default()
                    .push(index);
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut probes = Vec::new();
    // Discard ubiquitous shapes before spending the bounded alignment budget.
    for bucket in shapes
        .values()
        .chain(vocabularies.values())
        .filter(|bucket| (2..=MAX_SAME_SHAPE).contains(&bucket.len()))
    {
        for (offset, &a) in bucket.iter().enumerate() {
            for &b in &bucket[offset + 1..] {
                let [left, right] = [entries[a], entries[b]];
                if !seen.insert((a, b))
                    || (changed.is_none() && left.path == right.path)
                    || normalized_matches.contains(&(a, b))
                    || changed.is_some_and(|paths| {
                        !paths.contains(&left.function.id) && !paths.contains(&right.function.id)
                    })
                    || !could_report(left, right)
                {
                    continue;
                }
                if probes.len() == MAX_CROSS_FILE_ALIGNMENTS {
                    return (probes, true);
                }
                probes.push((a, b));
            }
        }
    }
    (probes, false)
}

/// An alignment covers a subset of both functions: below the size floor it
/// can only be reported as a whole-function copy, which the stored profiles
/// already decide without re-lowering either file.
fn could_report(left: Entry<'_>, right: Entry<'_>) -> bool {
    let [left, right] = [&left.function.profile, &right.function.profile];
    left.operations.min(right.operations) >= sci_blast::MIN_SIGNIFICANT_OPERATIONS
        || sci_blast::Significance::between(left, right).reportable_as_whole_functions()
}

impl crate::index::JobSize for &(usize, usize) {
    fn job_size(&self) -> usize {
        1
    }
}

fn cross_file_alignments<'a>(
    corpus: &Corpus,
    entries: &[Entry<'a>],
    probes: &[(usize, usize)],
    modules: &BTreeMap<&str, std::sync::Arc<Option<sci_ir::ModuleIr>>>,
    found: &mut Vec<Duplicate<'a>>,
    deadline: &Deadline,
) -> Result<bool> {
    let probe_refs: Vec<(usize, usize)> = probes
        .iter()
        .copied()
        .filter(|&(a, b)| {
            structural_semantically_compatible(
                corpus,
                entries[a],
                entries[b],
                &[
                    entries[a].function.span.clone(),
                    entries[b].function.span.clone(),
                ],
            )
        })
        .collect();
    let results = crate::index::parallel_map(
        &probe_refs.iter().collect::<Vec<_>>(),
        deadline,
        "cross_file_alignments",
        |&&(a, b)| {
            let [left, right] = [entries[a], entries[b]];
            let function = |entry: Entry<'_>| {
                (*modules[entry.path]).as_ref().and_then(|module| {
                    module
                        .functions
                        .iter()
                        .find(|f| f.id == entry.function.local)
                })
            };
            let (Some(fa), Some(fb)) = (function(left), function(right)) else {
                return Ok((false, None));
            };
            let comparison = sci_blast::compare_chunks(fa, &fa.span, fb, &fb.span)?;
            let cut = comparison.stats.truncated;
            if comparison
                .significance
                .as_ref()
                .is_some_and(|significance| {
                    let whole = significance.operations
                        == (
                            left.function.profile.operations,
                            right.function.profile.operations,
                        );
                    !(significance.reportable()
                        || whole && significance.reportable_as_whole_functions())
                })
            {
                return Ok((cut, None));
            }
            let operations = comparison
                .significance
                .as_ref()
                .map_or((0, 0), |significance| significance.operations);
            let covered = |bytes: f64, aligned: usize, total: usize| {
                bytes.max(if total == 0 {
                    0.0
                } else {
                    aligned as f64 / total as f64
                })
            };
            let coverage = covered(
                comparison.aligned_coverage.0,
                operations.0,
                left.function.profile.operations,
            )
            .min(covered(
                comparison.aligned_coverage.1,
                operations.1,
                right.function.profile.operations,
            ));
            let (Some(aa), Some(bb)) = (comparison.aligned_left, comparison.aligned_right) else {
                return Ok((cut, None));
            };
            if coverage < 0.6
                || comparison.alignment.is_none_or(|alignment| {
                    alignment
                        .path
                        .iter()
                        .filter(|run| run.step == sci_blast::Step::Pair)
                        .map(|run| run.len)
                        .sum::<usize>()
                        < 5
                })
            {
                return Ok((cut, None));
            }
            let ranges = [(&aa.span).into(), (&bb.span).into()];
            if !structural_semantically_compatible(corpus, left, right, &ranges) {
                return Ok((cut, None));
            }
            Ok((
                cut,
                Some(Duplicate {
                    left,
                    right,
                    ranges,
                    segments: [
                        aa.segments.iter().map(Interval::from).collect(),
                        bb.segments.iter().map(Interval::from).collect(),
                    ],
                    kind: "structural",
                }),
            ))
        },
    )?;
    let mut truncated = false;
    for (cut, dup) in results {
        truncated |= cut;
        if let Some(dup) = dup {
            if found.len() >= MAX_PAIRS {
                return Ok(true);
            }
            found.push(dup);
        }
    }
    Ok(truncated)
}

fn in_scope(scope: &Scope, entry: Entry<'_>, span: &Interval) -> bool {
    match &scope.target {
        Some(Target::Chunk(chunk)) => {
            chunk.path == entry.path && span.intersects(&Interval(chunk.start_byte, chunk.end_byte))
        }
        _ => true,
    }
}

pub(crate) struct Diff {
    pub changed: BTreeMap<String, Vec<Interval>>,
    renames: BTreeMap<String, String>,
    equal_lines: BTreeMap<String, Vec<(Interval, u64)>>,
}

impl Diff {
    pub fn new(
        base: &Corpus,
        head: &Corpus,
        changes: &[sci_store::Change],
        deadline: &Deadline,
    ) -> Result<Self> {
        let renames = changes
            .iter()
            .filter_map(|change| match change {
                sci_store::Change::Renamed { old, new } => Some((new.clone(), old.clone())),
                _ => None,
            })
            .collect::<BTreeMap<_, _>>();
        let mut changed = BTreeMap::new();
        let mut equal_lines = BTreeMap::new();
        for (path, file) in head.files.iter() {
            deadline.check()?;
            let old_path = renames.get(path).unwrap_or(path);
            let before = base.files.get(old_path).and_then(|f| f.source.as_deref());
            let after = file.source.as_deref();
            if before == after {
                continue;
            }
            let ranges = match (before, after) {
                (Some(before), Some(after)) => {
                    let diff = TextDiff::configure()
                        .deadline(deadline.end())
                        .diff_lines(before, after);
                    let mut old_byte = 0;
                    let mut new_byte = 0;
                    let mut changed = Vec::new();
                    let mut equal = Vec::new();
                    for line in diff.iter_all_changes() {
                        let length = line.value().len() as u64;
                        match line.tag() {
                            ChangeTag::Delete => old_byte += length,
                            ChangeTag::Insert => {
                                changed.push(Interval(new_byte, new_byte + length));
                                new_byte += length;
                            }
                            ChangeTag::Equal => {
                                equal.push((Interval(new_byte, new_byte + length), old_byte));
                                old_byte += length;
                                new_byte += length;
                            }
                        }
                    }
                    equal_lines.insert(path.clone(), equal);
                    changed
                }
                (_, Some(after)) => vec![Interval(0, after.len() as u64)],
                _ => Vec::new(),
            };
            changed.insert(path.clone(), ranges);
        }
        deadline.check()?;
        Ok(Self {
            changed,
            renames,
            equal_lines,
        })
    }

    pub(crate) fn touched(&self, path: &str, span: &Interval) -> bool {
        self.changed
            .get(path)
            .is_some_and(|ranges| ranges.iter().any(|range| range.intersects(span)))
    }

    pub(crate) fn cost_changes(
        &self,
        base: &Corpus,
        path: &str,
        file: &FileRecord,
        scope: &Scope,
    ) -> Vec<crate::index::CostFinding> {
        let previous_path = self.renames.get(path).map_or(path, String::as_str);
        let Some(old) = base.files.get(previous_path) else {
            return Vec::new();
        };
        let mut results = Vec::new();
        for function in &file.functions {
            if !matches_scope(scope, path, function) || !self.touched(path, &function.span) {
                continue;
            }
            let id = self.previous_id(&function.id);
            let Some((before, after)) = old
                .functions
                .iter()
                .find(|f| f.id == id)
                .and_then(|f| f.costs.as_ref())
                .zip(function.costs.as_ref())
            else {
                continue;
            };
            for ((before, after), rule) in before
                .iter()
                .zip(after)
                .zip(["cpu_bound_increase", "peak_memory_bound_increase"])
            {
                if after.regressed_from(before) {
                    results.push(crate::index::CostFinding {
                        rule: rule.into(),
                        name: function.name.clone(),
                        span: function.span.clone(),
                        before: before.label.clone(),
                        after: after.label.clone(),
                        assumptions: Vec::new(),
                        demonstrated: false,
                        severity: 0.7,
                        chain: Vec::new(),
                        recommendation: None,
                        label: None,
                    });
                }
            }
        }
        results
    }

    pub(crate) fn previous_id(&self, id: &str) -> String {
        id.rsplit_once("::")
            .and_then(|(path, symbol)| self.renames.get(path).map(|old| format!("{old}::{symbol}")))
            .unwrap_or_else(|| id.into())
    }

    fn maps_into(&self, path: &str, head: &Interval, base: &Interval) -> bool {
        let overlap = |a: &Interval, b: &Interval| a.1.min(b.1).saturating_sub(a.0.max(b.0));
        if !self.changed.contains_key(path) {
            return overlap(head, base) * 2 >= head.1 - head.0;
        }
        let mut bytes = 0;
        for (new, old) in self.equal_lines.get(path).into_iter().flatten() {
            if new.intersects(head) {
                let start = old + head.0.max(new.0) - new.0;
                let length = overlap(new, head);
                bytes += overlap(&Interval(start, start + length), base);
            }
        }
        bytes * 2 >= head.1 - head.0
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Class {
    Historical,
    Regression,
    Unclassified,
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Self::Historical => "historical",
            Self::Regression => "regression",
            Self::Unclassified => "unclassified",
        }
    }
}

pub(crate) fn classify<'a>(
    head: &'a Search<'a>,
    base: Option<(&Search<'_>, &Diff)>,
) -> Vec<(&'a Duplicate<'a>, Class)> {
    let Some((base, diff)) = base else {
        return head
            .found
            .iter()
            .map(|pair| (pair, Class::Historical))
            .collect();
    };
    let mut historical = BTreeMap::<_, Vec<_>>::new();
    for pair in &base.found {
        let a = &pair.left.function.id;
        let b = &pair.right.function.id;
        historical
            .entry((a.min(b).as_str(), a.max(b).as_str()))
            .or_default()
            .push(pair);
    }
    head.found
        .iter()
        .map(|pair| {
            let [a, b] = pair
                .entries()
                .map(|entry| diff.previous_id(&entry.function.id));
            let touched = pair
                .entries()
                .into_iter()
                .zip(&pair.ranges)
                .any(|(entry, span)| diff.touched(entry.path, span));
            let old = historical.get(&(a.as_str().min(&b), a.as_str().max(&b)));
            let matching = old
                .into_iter()
                .flatten()
                .filter(|previous| {
                    let (left, right) = if previous.left.function.id == a {
                        (0, 1)
                    } else {
                        (1, 0)
                    };
                    diff.maps_into(pair.left.path, &pair.ranges[0], &previous.ranges[left])
                        && diff.maps_into(pair.right.path, &pair.ranges[1], &previous.ranges[right])
                        && (!touched || pair.total_tokens() <= previous.total_tokens())
                })
                .take(2)
                .count();
            let class = match matching {
                1 => Class::Historical,
                0 if !base.truncated && touched => Class::Regression,
                _ => Class::Unclassified,
            };
            (pair, class)
        })
        .collect()
}

impl Duplicate<'_> {
    fn total_tokens(&self) -> usize {
        self.entries()
            .into_iter()
            .zip(&self.segments)
            .map(|(entry, segments)| slice_tokens(&entry.function.tokens, segments).len())
            .sum()
    }

    /// Compute `(similarity_pct, factorizability_score, lines_saved)` for
    /// impact ranking and reporting.
    pub(crate) fn metrics(&self, corpus: &Corpus) -> (f64, f64, usize) {
        let slice_text = |entry: Entry<'_>, span: &Interval| -> &str {
            corpus
                .files
                .get(entry.path)
                .and_then(|f| f.source.as_deref())
                .and_then(|s| s.get(span.0 as usize..span.1 as usize))
                .unwrap_or("")
        };
        let logic_lines = |text: &str| -> usize {
            text.lines()
                .map(str::trim)
                .filter(|line| {
                    !line.is_empty() && !line.starts_with('#') && !line.starts_with("//")
                })
                .count()
        };
        let lt = slice_text(self.left, &self.ranges[0]);
        let rt = slice_text(self.right, &self.ranges[1]);
        let lines_saved = logic_lines(lt).min(logic_lines(rt));
        let token_dice = {
            let l_set: BTreeSet<&str> = lt.split_whitespace().collect();
            let r_set: BTreeSet<&str> = rt.split_whitespace().collect();
            if l_set.is_empty() && r_set.is_empty() {
                1.0
            } else {
                (2.0 * l_set.intersection(&r_set).count() as f64)
                    / (l_set.len() + r_set.len()) as f64
            }
        };
        let whole =
            self.ranges[0] == self.left.function.span && self.ranges[1] == self.right.function.span;
        let sim_pct = match self.kind {
            "exact" if whole => 100.0,
            "exact" => ((token_dice * 100.0).max(96.0)).clamp(0.0, 100.0),
            "renamed" => (95.0 + 4.0 * token_dice).clamp(95.0, 99.0),
            _ => {
                let ls = extract_span_calls(lt);
                let rs = extract_span_calls(rt);
                let sym_dice = if ls.is_empty() && rs.is_empty() {
                    token_dice
                } else {
                    (2.0 * ls.intersection(&rs).count() as f64) / (ls.len() + rs.len()) as f64
                };
                ((0.55 * token_dice + 0.45 * sym_dice) * 100.0).clamp(0.0, 94.0)
            }
        };
        let similarity_pct = (sim_pct * 100.0).round() / 100.0;
        let size_factor = (lines_saved as f64 / 6.0).min(1.0);
        let base_score = match self.kind {
            "exact" => 0.72 + 0.25 * size_factor,
            "renamed" => 0.64 + 0.26 * size_factor,
            _ => (0.35 + 0.35 * (similarity_pct / 100.0)) * (0.5 + 0.5 * size_factor),
        };
        let factorizability_score = (base_score.clamp(0.0, 1.0) * 1000.0).round() / 1000.0;
        (similarity_pct, factorizability_score, lines_saved)
    }

    pub(crate) fn tier(&self) -> u8 {
        match self.kind {
            "exact" => 3,
            "renamed" => 2,
            _ => 1,
        }
    }

    pub(crate) fn cheap_rank_key(&self, corpus: &Corpus) -> (u8, usize, u64) {
        let lines = |entry: Entry<'_>, span: &Interval| -> usize {
            corpus
                .files
                .get(entry.path)
                .and_then(|f| f.source.as_deref())
                .and_then(|s| s.get(span.0 as usize..span.1 as usize))
                .map_or(0, |t| {
                    t.bytes().filter(|&b| b == b'\n').count() + usize::from(!t.is_empty())
                })
        };
        let min_lines = lines(self.left, &self.ranges[0]).min(lines(self.right, &self.ranges[1]));
        let min_bytes =
            (self.ranges[0].1 - self.ranges[0].0).min(self.ranges[1].1 - self.ranges[1].0);
        (self.tier(), min_lines, min_bytes)
    }
}

/// Sort duplicate pairs by impact: exactness tier -> lines saved -> similarity -> bytes.
/// Uses O(1)/zero-alloc cheap keys first when the candidate list is large.
pub(crate) fn sort_by_impact(found: &mut [Duplicate<'_>], corpus: &Corpus) {
    let mut keys: Vec<(usize, (u8, usize, u64))> = found
        .iter()
        .enumerate()
        .map(|(idx, dup)| (idx, dup.cheap_rank_key(corpus)))
        .collect();
    keys.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| found[a.0].key().cmp(&found[b.0].key()))
    });
    let snapshot: Vec<Duplicate<'_>> = found.to_vec();
    for (slot, (orig_idx, _)) in found.iter_mut().zip(keys) {
        *slot = snapshot[orig_idx].clone();
    }
    // Refine the top slice with exact `lines_saved` and `similarity_pct`.
    let head_len = found.len().min(256);
    let mut head_keys: Vec<(usize, u8, usize, u32, u64)> = found[..head_len]
        .iter()
        .enumerate()
        .map(|(idx, dup)| {
            let (sim, _, saved) = dup.metrics(corpus);
            let min_bytes =
                (dup.ranges[0].1 - dup.ranges[0].0).min(dup.ranges[1].1 - dup.ranges[1].0);
            (idx, dup.tier(), saved, (sim * 100.0) as u32, min_bytes)
        })
        .collect();
    head_keys.sort_by(|a, b| {
        (b.1, b.2, b.3, b.4)
            .cmp(&(a.1, a.2, a.3, a.4))
            .then_with(|| found[a.0].key().cmp(&found[b.0].key()))
    });
    let head_snap: Vec<Duplicate<'_>> = found[..head_len].to_vec();
    for (slot, (orig_idx, _, _, _, _)) in found[..head_len].iter_mut().zip(head_keys) {
        *slot = head_snap[orig_idx].clone();
    }
}

pub(crate) struct Finding<'a> {
    pub id: &'a str,
    pub rule: &'a str,
    pub verdict: &'a str,
    pub proof: &'a str,
    pub reason: &'a str,
    pub locations: Vec<Value>,
    pub assumptions: Vec<String>,
    pub class: Class,
}

impl Finding<'_> {
    pub fn json(self) -> Value {
        json!({"id":self.id,"rule_id":self.rule,"verdict":self.verdict,"proof_level":self.proof,"reason":self.reason,
            "locations":self.locations,"assumptions":self.assumptions,"classification":self.class.name()})
    }
}

pub(crate) fn duplicate_finding(
    pair: &Duplicate<'_>,
    corpus: &Corpus,
    class: Class,
    policy: &Policy,
    gate: bool,
    deadline: &Deadline,
) -> Result<(Value, Option<String>)> {
    let fingerprint = pair.fingerprint(corpus);
    let rule = &policy.config.rules.duplicate_regression;
    let mut proof = "P1_HEURISTIC";
    let (similarity_pct, computed_factor, lines_saved) = pair.metrics(corpus);
    let mut factor = Some(computed_factor);

    if class == Class::Regression && gate && rule.enabled {
        let [a, b] = pair.entries();
        let a = resolve(
            corpus,
            &Target::Function(FunctionRef {
                function_id: a.function.id.clone(),
            }),
            deadline,
        )?;
        let b = resolve(
            corpus,
            &Target::Function(FunctionRef {
                function_id: b.function.id.clone(),
            }),
            deadline,
        )?;
        let cmp = crate::compare::blast(&a, &b)?;
        if let Some(metrics) = cmp.factorization {
            factor = metrics.factorizability_score;
        }
        if pair.ranges[0] == Interval::from(&a.span)
            && pair.ranges[1] == Interval::from(&b.span)
            && matches!(
                crate::compare::proof(&a, &b, deadline)?,
                crate::compare::ProofResult::Equal(_)
            )
        {
            proof = "P4_DEMONSTRATED";
        }
    }
    let exempt = (class == Class::Regression && gate && rule.enabled)
        .then(|| {
            pair.entries()
                .iter()
                .find_map(|entry| {
                    fingerprint.iter().find_map(|f| {
                        policy.exempt("duplicate_regression", f, entry.path, deadline.today())
                    })
                })
                .map(str::to_owned)
        })
        .flatten();
    let verdict = if exempt.is_some() || class == Class::Historical || !rule.enabled {
        "PASS"
    } else {
        "WARN"
    };
    let mut finding = Finding {
        id: &digest(&("duplicate", pair.key(), &fingerprint)),
        rule: "duplicate_regression",
        verdict,
        proof,
        reason: pair.kind,
        locations: pair.locations(corpus),
        assumptions: Vec::new(),
        class,
    }
    .json();
    finding["fingerprint"] = json!(fingerprint[0]);
    finding["similarity_pct"] = json!(similarity_pct);
    finding["lines_saved"] = json!(lines_saved);
    if let Some(score) = factor {
        finding["factorizability_score"] = json!(score);
    }
    Ok((finding, exempt))
}

pub(crate) fn hotspot(finding: &Value, score: f64) -> Value {
    let mut obj = json!({
        "finding_id": finding["id"],
        "classification": finding["classification"],
        "score": score.clamp(0.0, 1.0),
        "location": finding["locations"][0],
    });
    if let Some(rule) = finding.get("rule_id") {
        obj["rule_id"] = rule.clone();
    }
    if let Some(reason) = finding.get("reason") {
        obj["reason"] = reason.clone();
    }
    if let Some(saved) = finding.get("lines_saved") {
        obj["lines_saved"] = saved.clone();
    }
    if let Some(cost_class) = finding.get("cost_class") {
        obj["cost_class"] = cost_class.clone();
    }
    if let Some(rec) = finding.get("recommendation") {
        obj["recommendation"] = rec.clone();
    }
    obj
}

pub(crate) fn cost_finding(
    hit: &crate::index::CostFinding,
    path: &str,
    corpus: &Corpus,
    class: Class,
    rule: &crate::policy::Rule,
    gate: bool,
) -> Value {
    let p4_blocking = gate
        && rule.enabled
        && class == Class::Regression
        && hit.demonstrated
        && matches!(
            hit.rule.as_str(),
            "cost.n_plus_one_db" | "cost.repeated_invariant_io"
        )
        && crate::policy::Proof::Demonstrated >= rule.min_proof_level;
    let verdict = if p4_blocking {
        "FAIL"
    } else if rule.enabled && class != Class::Historical {
        "WARN"
    } else {
        "PASS"
    };
    let proof = if p4_blocking {
        "P4_DEMONSTRATED"
    } else {
        "P1_HEURISTIC"
    };
    let mut finding = Finding {
        id: &digest(&(path, &hit.rule, &hit.name, hit.span.0, hit.span.1)),
        rule: "resource_regression",
        verdict,
        proof,
        reason: &hit.rule,
        locations: vec![location(&corpus.id, path, &hit.span)],
        assumptions: hit.assumptions.clone(),
        class,
    }
    .json();
    finding["cost_class"] = json!({"observed":hit.before,"alternative":hit.after});
    if hit.severity > 0.0 {
        finding["severity"] = json!(hit.severity);
    }
    if !hit.chain.is_empty() {
        finding["call_chain"] = json!(hit.chain);
    }
    if let Some(rec) = &hit.recommendation {
        finding["recommendation"] = json!(rec);
    }
    finding
}

pub(crate) fn cost_class(
    hit: &crate::index::CostFinding,
    path: &str,
    base: Option<(&Corpus, &Diff)>,
) -> Class {
    let Some((base, diff)) = base else {
        return Class::Historical;
    };
    let previous = diff.renames.get(path).map_or(path, String::as_str);
    if base.files.get(previous).is_some_and(|file| {
        file.hotspots
            .iter()
            .any(|old| old.rule == hit.rule && old.name == hit.name && old.before == hit.before)
    }) {
        Class::Historical
    } else if diff.touched(path, &hit.span)
        && !base.files.get(previous).is_some_and(|file| !file.parsed)
    {
        Class::Regression
    } else {
        Class::Unclassified
    }
}

pub(crate) fn metrics(
    corpus: &Corpus,
    scope: &Scope,
    findings: &[(&Duplicate<'_>, Class)],
    diff: Option<&Diff>,
) -> Value {
    let functions = entries(corpus, scope);
    let mut eligible_tokens = 0;
    let mut parse_skips = 0;
    let mut changed = BTreeSet::<Token>::new();
    for entry in &functions {
        if entry.function.fingerprints.is_none() {
            parse_skips += 1;
            continue;
        }
        for (index, token) in entry.function.tokens.iter().enumerate() {
            if !in_scope(scope, *entry, token) {
                continue;
            }
            eligible_tokens += 1;
            if diff.is_some_and(|diff| diff.touched(entry.path, token)) {
                changed.insert((entry.function.id.clone(), index));
            }
        }
    }
    let mut duplicated = BTreeSet::new();
    let mut intra = BTreeSet::new();
    let mut historical = BTreeSet::new();
    let mut regression = BTreeSet::new();
    let mut unclassified = BTreeSet::new();
    let mut unchanged_occurrences = 0;
    for (pair, class) in findings {
        let mut unmodified = false;
        for (entry, index) in pair.tokens(scope) {
            if entry.function.fingerprints.is_none() {
                continue;
            }
            let token = (entry.function.id.clone(), index);
            duplicated.insert(token.clone());
            if pair.left.function.id == pair.right.function.id {
                intra.insert(token.clone());
            }
            match class {
                Class::Historical => {
                    historical.insert(token);
                }
                Class::Regression if changed.contains(&token) => {
                    regression.insert(token);
                }
                Class::Regression => {
                    unmodified = true;
                }
                Class::Unclassified => {
                    unclassified.insert(token);
                }
            }
        }
        unchanged_occurrences += usize::from(unmodified);
    }
    let analyzed = functions.len() - parse_skips;
    let function_count = |tokens: &BTreeSet<Token>| {
        tokens
            .iter()
            .map(|(id, _)| id)
            .collect::<BTreeSet<_>>()
            .len()
    };
    let ratio = |num: usize, denom: usize| (denom > 0).then(|| num as f64 / denom as f64);
    let dup_functions = function_count(&duplicated);
    let intra_functions = function_count(&intra);
    json!({
        "totals":{"eligible_functions":functions.len(),"analyzed_functions":analyzed,"eligible_tokens":eligible_tokens,
            "parse_skips":parse_skips,"excluded_tokens":0,"duplicated_tokens":duplicated.len(),"intra_duplicated_tokens":intra.len(),
            "functions_with_duplicate":dup_functions,"intra_duplicate_functions":intra_functions,"unique_pairs":findings.len(),
            "duplicated_token_ratio":ratio(duplicated.len(),eligible_tokens),
            "function_duplicate_ratio":ratio(dup_functions,analyzed),"intra_function_duplicate_ratio":ratio(intra_functions,analyzed),
            "function_coverage":ratio(analyzed,functions.len()),
        },
        "historical":{"duplicated_tokens":historical.len(),"eligible_tokens":eligible_tokens,"duplicated_token_ratio":ratio(historical.len(),eligible_tokens)},
        "diff":diff.map(|_|json!({"regression_changed_tokens":regression.len(),"eligible_changed_tokens":changed.len(),
            "regression_changed_token_ratio":ratio(regression.len(),changed.len()),"regression_pairs_with_unchanged_tokens":unchanged_occurrences})),
        "unclassified_tokens":unclassified.len(),
    })
}

/// Minimum structural similarity for a cross-language candidate.
const MIN_STRUCTURAL: f64 = 0.05;
/// Candidates reranked from the inverted signature buckets before widening.
const STRUCTURAL_POOL: usize = 64;

/// Candidates for a query. Python queries against Python candidates keep the
/// v1 tiers in Python-only scopes. Mixed scopes and any pair
/// involving another language is ranked by the language-agnostic structural
/// signature only (no name, string content or language feature), so a draft
/// never prefers candidates of its own language.
pub(crate) fn lookup<'a>(
    query: &FileRecord,
    language: &str,
    corpus: &'a Corpus,
    scope: &'a Scope,
    skip: Option<&str>,
    deadline: &Deadline,
) -> Result<Vec<(Entry<'a>, f64)>> {
    let mut results = Vec::new();
    let candidates = entries(corpus, scope);
    let python_query = language == "python" && candidates.iter().all(|e| e.path.ends_with(".py"));
    let python_candidates: Vec<_> = candidates
        .iter()
        .copied()
        .filter(|entry| entry.path.ends_with(".py"))
        .collect();
    if python_query {
        let vocabulary = Vocabulary::new(&python_candidates);
        for entry in python_candidates {
            deadline.check()?;
            if skip == Some(&entry.function.id) {
                continue;
            }
            let score = query
                .functions
                .iter()
                .map(|f| {
                    match f
                        .fingerprints
                        .as_ref()
                        .zip(entry.function.fingerprints.as_ref())
                        .and_then(|(a, b)| compare_fingerprints(a, b))
                    {
                        Some("exact") => 1.0_f64,
                        Some("renamed") => 0.96,
                        Some(_) => 0.9,
                        None if f.shape == entry.function.shape && f.tokens.len() >= 3 => 0.65,
                        None => 0.0,
                    }
                    .max(vocabulary.score(&f.profile, &entry.function.profile))
                })
                .fold(0.0, f64::max);
            if score > 0.0 {
                results.push((entry, score));
            }
        }
    }
    // Structural projection over every pair that is not Python-to-Python.
    let structural: Vec<_> = candidates
        .iter()
        .copied()
        .filter(|entry| !(python_query && entry.path.ends_with(".py")))
        .filter(|entry| skip != Some(entry.function.id.as_str()))
        .filter(|entry| entry.function.signature.is_some())
        .collect();
    if !structural.is_empty() {
        let mut buckets = BTreeMap::<(u16, u16), Vec<usize>>::new();
        for (index, entry) in structural.iter().enumerate() {
            let signature = entry.function.signature.as_ref().expect("filtered");
            buckets.entry(signature.bucket()).or_default().push(index);
        }
        let mut best = BTreeMap::<usize, f64>::new();
        for signature in query
            .functions
            .iter()
            .filter(|f| {
                !query
                    .functions
                    .iter()
                    .any(|outer| outer.span != f.span && outer.span.contains(&f.span))
            })
            .filter_map(|f| f.signature.as_ref())
        {
            deadline.check()?;
            let (loops, band) = signature.bucket();
            // Inverted lookup in the neighbouring loop/branch bands first,
            // widened to every bucket when the pool is too small.
            let mut pool: Vec<usize> = buckets
                .iter()
                .filter(|((l, b), _)| l.abs_diff(loops) <= 1 && b.abs_diff(band) <= 1)
                .flat_map(|(_, members)| members.iter().copied())
                .collect();
            if pool.len() < STRUCTURAL_POOL || structural.len() < 16000 {
                pool = (0..structural.len()).collect();
            }
            for index in pool {
                let candidate = structural[index]
                    .function
                    .signature
                    .as_ref()
                    .expect("filtered");
                let score = signature.similarity(candidate);
                let slot = best.entry(index).or_insert(score);
                *slot = slot.max(score);
            }
        }
        for (index, similarity) in best {
            if similarity >= MIN_STRUCTURAL {
                // Below every fingerprint tier: a structural match is a lead.
                let score = (0.6 * similarity * 1_000_000.0).round() / 1_000_000.0;
                results.push((structural[index], score));
            }
        }
    }
    rank(&mut results);
    Ok(results)
}

/// Stable order for ties. Never compare identifiers or paths in the reranker.
pub(crate) fn rank(results: &mut [(Entry<'_>, f64)]) {
    results.sort_by(|(_, a_score), (_, b_score)| b_score.total_cmp(a_score));
}

/// Minimum IDF-weighted agreement of external symbols and constants for a
/// reimplementation candidate that shares no normalized fingerprint.
const MIN_VOCABULARY_AGREEMENT: f64 = 0.5;
/// Distinct shared symbols required before vocabulary alone ranks a candidate.
const MIN_SHARED_SYMBOLS: usize = 2;

/// Inverse document frequencies of the external symbols of a corpus. Rare
/// library calls (`urlsafe_b64encode`) weigh more than ubiquitous ones
/// (`isinstance`, `len`), so a draft that reimplements a helper with different
/// glue code still ranks the helper that calls the same library API.
pub(crate) struct Vocabulary<'a> {
    documents: usize,
    frequency: BTreeMap<&'a str, usize>,
}

impl<'a> Vocabulary<'a> {
    pub(crate) fn new(entries: &[Entry<'a>]) -> Self {
        let mut frequency = BTreeMap::new();
        for entry in entries {
            let profile = &entry.function.profile;
            for item in profile
                .symbols
                .iter()
                .chain(&profile.literals)
                .map(String::as_str)
                .collect::<BTreeSet<_>>()
            {
                *frequency.entry(item).or_default() += 1;
            }
        }
        Self {
            documents: entries.len(),
            frequency,
        }
    }

    fn weight(&self, item: &str) -> f64 {
        let frequency = self.frequency.get(item).copied().unwrap_or(0);
        1.0 + ((self.documents + 1) as f64 / (frequency + 1) as f64).ln()
    }

    /// Score in `[0.6, 0.8]` when the vocabularies agree, else `0`. It ranks
    /// below every normalized fingerprint match and is only a heuristic.
    pub(crate) fn score(&self, query: &sci_blast::Profile, candidate: &sci_blast::Profile) -> f64 {
        let shared = query
            .symbols
            .iter()
            .filter(|symbol| candidate.symbols.binary_search(symbol).is_ok())
            .collect::<BTreeSet<_>>()
            .len();
        if shared < MIN_SHARED_SYMBOLS {
            return 0.0;
        }
        let agreement = sci_blast::weighted_dice(
            [
                (&query.symbols, &candidate.symbols, sci_blast::SYMBOL_WEIGHT),
                (
                    &query.literals,
                    &candidate.literals,
                    sci_blast::LITERAL_WEIGHT,
                ),
            ],
            |item| self.weight(item),
        )
        .unwrap_or(0.0);
        if agreement < MIN_VOCABULARY_AGREEMENT {
            return 0.0;
        }
        ((0.4 + 0.4 * agreement) * 1000.0).round() / 1000.0
    }
}

/// Reorder only the intra-function slots of the explicit duplicate search.
/// No cached finding, gate, proof or eligibility flag depends on this order.
#[cfg(feature = "ml")]
pub(crate) fn rerank_local(
    found: &mut [Duplicate<'_>],
    corpus: &Corpus,
    deadline: &Deadline,
    session: &crate::ml::Session,
) -> Option<()> {
    let indices: Vec<_> = found
        .iter()
        .enumerate()
        .filter_map(|(i, d)| (d.left.function.id == d.right.function.id).then_some(i))
        .take(32)
        .collect();
    if indices.len() < 2 {
        return None;
    }
    let runtime = session.runtime();
    let bundle = runtime.bundle.as_ref()?;
    let calibration = bundle.calibration_v2()?;
    if !calibration.route().audit_passed {
        return None;
    }
    let store = crate::ml::route_vectors(runtime).ok()?;
    let mut ranked = Vec::new();
    let mut modules = BTreeMap::new();
    for &i in &indices {
        deadline.check().ok()?;
        let d = &found[i];
        let path = d.left.path;
        let file = corpus.files.get(path)?;
        let source = file.source.as_deref()?;
        let module = (**modules
            .entry(path)
            .or_insert_with(|| file.lower_shared(path)))
        .as_ref()?;
        let ir = module
            .functions
            .iter()
            .find(|f| f.id == d.left.function.local)?;
        let [a, b] = d.ranges.each_ref().map(Interval::span);
        let cmp = sci_blast::compare_chunks(ir, &a, ir, &b).ok()?;
        let project = |range: &Interval| -> Option<Vec<[f32; 128]>> {
            let Some(store) = store else {
                return Some(Vec::new());
            };
            let vectors = crate::ml::project_source_windows(source, &range.span(), bundle, store);
            (!vectors.is_empty()).then_some(vectors)
        };
        let (x, y) = (project(&d.ranges[0])?, project(&d.ranges[1])?);
        use crate::ml::features::{local_features, Fragment};
        let raw = local_features(
            Fragment {
                ir,
                source,
                span: &a,
                projections: &x,
            },
            Fragment {
                ir,
                source,
                span: &b,
                projections: &y,
            },
            &cmp,
        );
        let prediction = bundle
            .predict_span_checked(&raw.pair.to_pair_view(), &raw.span, &raw.valid)
            .ok()?;
        ranked.push((
            prediction.p_local * (1. - prediction.p_indeterminate),
            d.clone(),
        ));
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (i, (_, d)) in indices.into_iter().zip(ranked) {
        found[i] = d;
    }
    Some(())
}
