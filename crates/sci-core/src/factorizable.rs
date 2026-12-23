//! Candidate retrieval by CFG shape. Only two independently replayed
//! replacements constitute a finding. No ML inputs are consulted.
use crate::{
    finding_fingerprint, location,
    search::{self, Diff, Entry},
    Corpus, Deadline, Result, Scope,
};
use sci_blast::count_logic_lines_and_branches;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Minimum logic lines and branches on each side (P58/P59 policy).
const MIN_LOGIC_LINES: usize = 8;
const MIN_BRANCHES: usize = 6;
/// Floor for actionable verbatim whole-function clones (independent of P58/P59 gate).
const ACTIONABLE_MIN_LOGIC_LINES: usize = 2;
const ACTIONABLE_MIN_BYTES: u64 = 60;
const ACTIONABLE_METHOD_MIN_LOGIC_LINES: usize = 4;
const ACTIONABLE_METHOD_MIN_BYTES: u64 = 80;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Options {
    pub min_logic_lines: usize,
    pub min_branches: usize,
    pub include_exact_clones: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            min_logic_lines: MIN_LOGIC_LINES,
            min_branches: MIN_BRANCHES,
            include_exact_clones: false,
        }
    }
}

/// Normalized relative path, compared per component in lowercase: examples,
/// samples, demos, fixtures, migrations, generated and vendored trees, build
/// outputs and installed packages never take part in a P58/P59 finding.
pub(crate) fn is_excluded_path(path: &str) -> bool {
    sci_blast::is_excluded_path(path)
        || path.split(['/', '\\']).any(|segment| {
            ["dist", "build", "node_modules", "vendor"]
                .iter()
                .any(|excluded| segment.eq_ignore_ascii_case(excluded))
        })
}

/// CST logic lines and branches of a whole function (Python through the
/// reference counter, other languages from their indexed CST facts).
fn counts(corpus: &Corpus, entry: Entry<'_>) -> Option<(usize, usize)> {
    if entry.path.ends_with(".py") {
        let source = corpus.files[entry.path].source.as_deref()?;
        let span = entry.function.span.span();
        if entry.function.top_level
            && (span.start == 0 || source.as_bytes().get(span.start as usize - 1) == Some(&b'\n'))
        {
            let text = source.get(span.start as usize..span.end as usize)?;
            return Some(count_logic_lines_and_branches(
                text,
                &sci_ir::Span {
                    file: 0,
                    start: 0,
                    end: text.len() as u64,
                },
            ));
        }
        Some(count_logic_lines_and_branches(source, &span))
    } else {
        entry
            .function
            .logic
            .map(|[lines, branches]| (lines, branches))
    }
}

/// Names declared at module scope of `path`; for Go, of its whole package
/// directory. `None` when a glob import leaves the set open.
fn scope_names<'a>(corpus: &'a Corpus, path: &str) -> Option<BTreeSet<&'a str>> {
    let mut names = BTreeSet::new();
    let directory = |p: &str| p.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
    let files: Vec<_> = if path.ends_with(".go") {
        let dir = directory(path);
        corpus
            .files
            .iter()
            .filter(|(p, _)| p.ends_with(".go") && directory(p) == dir)
            .collect()
    } else {
        corpus.files.get_key_value(path).into_iter().collect()
    };
    for (_, file) in files {
        if file.glob_import || !file.parsed {
            return None;
        }
        names.extend(file.declared.iter().map(String::as_str));
    }
    Some(names)
}

/// P4 identity certificate for two whole top-level functions of the same
/// language: identical canonical token streams (comments and layout aside,
/// literals and significant indentation kept) and no referenced name that
/// either defining scope binds, so every free name resolves to the same
/// builtin in both files. The helper is the shared definition itself.
fn identical(corpus: &Corpus, pair: [Entry<'_>; 2], counts: [(usize, usize); 2]) -> Option<Value> {
    let languages = pair.map(|e| crate::polyglot::language_of(e.path));
    let language = languages[0]?;
    if languages[1] != Some(language) || !pair.iter().all(|e| e.function.top_level) {
        return None;
    }
    let texts = pair.map(|e| {
        corpus.files[e.path]
            .source
            .as_deref()
            .and_then(|s| s.get(e.function.span.0 as usize..e.function.span.1 as usize))
    });
    let texts = [texts[0]?, texts[1]?];
    let tokens = texts.map(|t| crate::polyglot::canonical_tokens(t, language));
    let (left, right) = (tokens[0].as_ref()?, tokens[1].as_ref()?);
    if left != right || left.len() < 8 {
        return None;
    }
    let referenced = crate::polyglot::referenced_names(left);
    if referenced
        .iter()
        .any(|name| crate::polyglot::module_sensitive(name))
    {
        return None;
    }
    let own = pair[0].function.name.rsplit('.').next().unwrap_or_default();
    let [left_file, right_file] = [&corpus.files[pair[0].path], &corpus.files[pair[1].path]];
    let [left_declared, right_declared] = [
        scope_names(corpus, pair[0].path)?,
        scope_names(corpus, pair[1].path)?,
    ];
    for name in &referenced {
        if *name == own {
            continue;
        }
        let in_left = left_declared.contains(name);
        let in_right = right_declared.contains(name);
        if !in_left && !in_right {
            continue;
        }
        // Allow a module-scope name declared in both files only when both bind
        // it to the exact same import target and neither shadows it locally.
        if in_left && in_right {
            let locally_defined = |file: &crate::index::FileRecord| {
                file.functions
                    .iter()
                    .any(|f| f.top_level && f.name == *name)
            };
            let lb = left_file.import_bindings.get(*name);
            let rb = right_file.import_bindings.get(*name);
            if lb.is_some()
                && lb == rb
                && !locally_defined(left_file)
                && !locally_defined(right_file)
            {
                continue;
            }
        }
        return None;
    }
    let digest = {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(left.join("\u{0}").as_bytes()))
    };
    let locations = pair.map(|e| location(&corpus.id, e.path, &e.function.span));
    let fingerprint = finding_fingerprint(&(
        "identical-definition/1",
        pair.map(|e| &e.function.id),
        &digest,
    ));
    let name = |e: &Entry<'_>| {
        e.function
            .name
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    let language_name = serde_json::to_value(language).unwrap_or(Value::Null);
    let boundaries = pair.map(|e| {
        json!({"kind":"whole-function","path":e.path,"name":name(&e),"top_level":true,
               "exit":"Return","liveness_complete":true,"effects":"identical",
               "free_names":referenced.iter().collect::<Vec<_>>()})
    });
    Some(json!({
        "left":locations[0], "right":locations[1],
        "logic_lines":counts.map(|c|c.0), "branches":counts.map(|c|c.1),
        "lines_saved":counts[0].0.min(counts[1].0),
        "boundaries":boundaries,
        "helper":{"source":texts[0],"calls":[
            format!("{}::{}", pair[0].path, name(&pair[0])),
            format!("{}::{}", pair[1].path, name(&pair[1])),
        ]},
        "proof_level":"P4_DEMONSTRATED",
        "witnesses":[format!("identity:sha256:{digest}:{}", pair[0].path), format!("identity:sha256:{digest}:{}", pair[1].path)],
        "fingerprint":fingerprint[0],
        "certificate":{"kind":"identical-definition","language":language_name,"canonical_sha256":digest},
    }))
}

fn certify(corpus: &Corpus, pair: [Entry<'_>; 2], opts: Options) -> Option<Value> {
    if pair.iter().any(|e| {
        is_excluded_path(e.path)
            || !corpus.files[e.path].parsed
            || corpus.files[e.path].excluded.is_some()
    }) {
        return None;
    }
    let counts = [counts(corpus, pair[0])?, counts(corpus, pair[1])?];
    if opts.include_exact_clones && counts.iter().all(|&(l, _)| l >= ACTIONABLE_MIN_LOGIC_LINES) {
        if let Some(proof) = identical(corpus, pair, counts) {
            return Some(proof);
        }
    }
    if counts
        .iter()
        .any(|&(l, b)| l < opts.min_logic_lines || b < opts.min_branches)
    {
        return None;
    }
    let python = pair.iter().all(|e| e.path.ends_with(".py"));
    if !python {
        return identical(corpus, pair, counts);
    }
    if pair[0].path != pair[1].path {
        if let Some(proof) = identical(corpus, pair, counts) {
            return Some(proof);
        }
    }
    let [a, b] = pair.map(|e| corpus.files[e.path].source.as_deref());
    let sources = [a?, b?];
    let spans = pair.map(|e| e.function.span.span());
    let paths = pair.map(|e| e.path);
    let Some((helper, boundaries)) =
        crate::compare::verified_pair(paths, sources, spans.each_ref(), counts)
    else {
        return identical(corpus, pair, counts);
    };
    let locations = pair.map(|e| location(&corpus.id, e.path, &e.function.span));
    let fingerprint = finding_fingerprint(&(
        "verified-helper/1",
        pair.map(|e| &e.function.id),
        &helper.witnesses,
    ));
    let boundaries = boundaries.map(|boundary| {
        let exceptions: Vec<_> = boundary
            .exits
            .iter()
            .filter(|exit| exit.kind == sci_blast::ExitKind::Raise)
            .map(|exit| json!({"edge":exit.edge,"live_out":exit.live_out}))
            .collect();
        json!({
            "entries":boundary.entries, "effects":boundary.effects, "aliases":boundary.aliases,
            "exception_exits":exceptions, "live_in":boundary.live_in,
            "live_out":boundary.exits[0].live_out, "exit":format!("{:?}",boundary.exits[0].kind),
            "liveness_complete":boundary.liveness_complete
        })
    });
    Some(json!({
        "left":locations[0], "right":locations[1],
        "logic_lines":counts.map(|c|c.0), "branches":counts.map(|c|c.1),
        "lines_saved":counts[0].0.min(counts[1].0),
        "boundaries":boundaries, "helper":{"source":helper.source,"calls":helper.calls},
        "proof_level":"P4_DEMONSTRATED", "witnesses":helper.witnesses, "fingerprint":fingerprint[0]
    }))
}

/// Find verbatim multi-line exact whole-function clones (`>= 2` logic lines /
/// `>= 60` bytes for top-level P4-certified definitions, or `>= 4` logic lines
/// / `>= 80` bytes for identical class methods as P1 actionable suggestions)
/// across all supported languages, sorted by `lines_saved` descending.
pub(crate) fn actionable_clones(
    corpus: &Corpus,
    scope: &Scope,
    limit: usize,
    deadline: &Deadline,
) -> Result<Vec<Value>> {
    let mut found = Vec::new();
    let mut buckets = BTreeMap::<(&str, &str), Vec<Entry<'_>>>::new();
    let mut seen_fp = BTreeSet::new();
    for right in search::entries(corpus, scope) {
        deadline.check()?;
        let bytes = right.function.span.1 - right.function.span.0;
        let min_bytes = if right.function.top_level {
            ACTIONABLE_MIN_BYTES
        } else {
            ACTIONABLE_METHOD_MIN_BYTES
        };
        if bytes < min_bytes
            || is_excluded_path(right.path)
            || !corpus.files[right.path].parsed
            || corpus.files[right.path].excluded.is_some()
        {
            continue;
        }
        let Some(ref fps) = right.function.fingerprints else {
            continue;
        };
        let lang = right.path.rsplit('.').next().unwrap_or("");
        let group = buckets.entry((lang, fps[0].as_str())).or_default();
        for &left in group.iter() {
            deadline.check()?;
            if left.function.id == right.function.id {
                continue;
            }
            let Some(c0) = counts(corpus, left) else {
                continue;
            };
            let Some(c1) = counts(corpus, right) else {
                continue;
            };
            let finding = if left.function.top_level && right.function.top_level {
                if c0.0 < ACTIONABLE_MIN_LOGIC_LINES || c1.0 < ACTIONABLE_MIN_LOGIC_LINES {
                    continue;
                }
                identical(corpus, [left, right], [c0, c1])
            } else {
                if c0.0 < ACTIONABLE_METHOD_MIN_LOGIC_LINES
                    || c1.0 < ACTIONABLE_METHOD_MIN_LOGIC_LINES
                {
                    continue;
                }
                exact_method(corpus, [left, right], [c0, c1])
            };
            if let Some(finding) = finding {
                let fp = finding["fingerprint"].as_str().unwrap_or("").to_owned();
                if seen_fp.insert(fp) {
                    let non_test = !is_test_path(left.path) && !is_test_path(right.path);
                    let is_p4 = finding["proof_level"] == "P4_DEMONSTRATED";
                    let saved = finding["lines_saved"].as_u64().unwrap_or(0);
                    let min_bytes = (left.function.span.1 - left.function.span.0)
                        .min(right.function.span.1 - right.function.span.0);
                    found.push(((non_test, is_p4, saved, min_bytes), finding));
                }
            }
        }
        group.push(right);
    }
    found.sort_by_key(|a| std::cmp::Reverse(a.0));
    Ok(found.into_iter().take(limit).map(|(_, v)| v).collect())
}

pub(crate) fn is_test_path(path: &str) -> bool {
    let mut parts = path.split(['/', '\\']).peekable();
    while let Some(seg) = parts.next() {
        let lower = seg.to_ascii_lowercase();
        if matches!(lower.as_str(), "tests" | "test" | "__tests__") {
            return true;
        }
        if parts.peek().is_none()
            && (lower.starts_with("test_")
                || lower.ends_with("_test.py")
                || lower.ends_with("_test.go")
                || lower.ends_with(".test.ts")
                || lower.ends_with(".spec.ts")
                || lower.ends_with(".test.js")
                || lower.ends_with(".spec.js"))
        {
            return true;
        }
    }
    false
}

fn exact_method(
    corpus: &Corpus,
    pair: [Entry<'_>; 2],
    counts: [(usize, usize); 2],
) -> Option<Value> {
    let language = crate::polyglot::language_of(pair[0].path)?;
    if crate::polyglot::language_of(pair[1].path) != Some(language) || pair[0].path == pair[1].path
    {
        return None;
    }
    let texts = pair.map(|e| {
        corpus.files[e.path]
            .source
            .as_deref()
            .and_then(|s| s.get(e.function.span.0 as usize..e.function.span.1 as usize))
    });
    let texts = [texts[0]?, texts[1]?];
    let tokens = texts.map(|t| crate::polyglot::canonical_tokens(t, language));
    let (left, right) = (tokens[0].as_ref()?, tokens[1].as_ref()?);
    if left != right || left.len() < 8 {
        return None;
    }
    let digest = {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(left.join("\u{0}").as_bytes()))
    };
    let locations = pair.map(|e| location(&corpus.id, e.path, &e.function.span));
    let fingerprint =
        finding_fingerprint(&("exact-method/1", pair.map(|e| &e.function.id), &digest));
    let name = |e: &Entry<'_>| {
        e.function
            .name
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    let language_name = serde_json::to_value(language).unwrap_or(Value::Null);
    let boundaries = pair.map(
        |e| json!({"kind":"exact_method","path":e.path,"name":e.function.name,"top_level":false}),
    );
    Some(json!({
        "left": locations[0],
        "right": locations[1],
        "logic_lines": counts.map(|c| c.0),
        "branches": counts.map(|c| c.1),
        "lines_saved": counts[0].0.min(counts[1].0),
        "boundaries": boundaries,
        "helper": {
            "source": texts[0],
            "calls": [
                format!("{}::{}", pair[0].path, name(&pair[0])),
                format!("{}::{}", pair[1].path, name(&pair[1])),
            ]
        },
        "proof_level": "P1_HEURISTIC",
        "kind": "exact_method",
        "witnesses": [
            format!("exact-tokens:sha256:{digest}:{}", pair[0].path),
            format!("exact-tokens:sha256:{digest}:{}", pair[1].path),
        ],
        "fingerprint": fingerprint[0],
        "certificate": {
            "kind": "exact_method",
            "language": language_name,
            "canonical_sha256": digest,
        },
    }))
}

pub(crate) fn find_with_options(
    corpus: &Corpus,
    scope: &Scope,
    base: Option<(&Corpus, &Diff)>,
    limit: usize,
    opts: Options,
    deadline: &Deadline,
) -> Result<Vec<Value>> {
    let min_lines = if opts.include_exact_clones {
        opts.min_logic_lines.min(ACTIONABLE_MIN_LOGIC_LINES)
    } else {
        opts.min_logic_lines
    };
    let min_branches = if opts.include_exact_clones {
        0
    } else {
        opts.min_branches
    };
    let mut found = Vec::new();
    let mut buckets = BTreeMap::<_, Vec<Entry<'_>>>::new();
    // A side whose base file exists but was not parsed has no trustworthy
    // base state: abstain rather than call its duplicate new.
    let unparsed_base = |path: &str| {
        base.is_some_and(|(before, _)| before.files.get(path).is_some_and(|f| !f.parsed))
    };
    let active = base.map(|(_, diff)| {
        corpus
            .scoped(scope)
            .filter(|(path, _)| diff.changed.contains_key(*path))
            .flat_map(|(path, file)| {
                file.functions
                    .iter()
                    .map(move |function| Entry { path, function })
            })
            .filter(|e| {
                e.function
                    .logic
                    .is_none_or(|[l, b]| l >= min_lines && b >= min_branches)
            })
            .filter(|e| diff.touched(e.path, &e.function.span))
            .map(|e| &e.function.shape)
            .collect::<BTreeSet<_>>()
    });
    if active.as_ref().is_some_and(BTreeSet::is_empty) {
        return Ok(found);
    }
    for right in search::entries(corpus, scope) {
        if right
            .function
            .logic
            .is_some_and(|[l, b]| l < min_lines || b < min_branches)
        {
            continue;
        }
        if active
            .as_ref()
            .is_some_and(|set| !set.contains(&right.function.shape))
        {
            continue;
        }
        deadline.check()?;
        if is_excluded_path(right.path)
            || !corpus.files[right.path].parsed
            || corpus.files[right.path].excluded.is_some()
            || unparsed_base(right.path)
        {
            continue;
        }
        let group = buckets.entry(&right.function.shape).or_default();
        for &left in group.iter() {
            deadline.check()?;
            let pair = [left, right];
            if let Some((_, diff)) = base {
                if !pair.iter().any(|e| diff.touched(e.path, &e.function.span)) {
                    continue;
                }
            }
            if let Some(finding) = certify(corpus, pair, opts) {
                if let Some((before, diff)) = base {
                    // Only a certified pair needs a baseline lookup.
                    let previous = pair.map(|e| {
                        let id = diff.previous_id(&e.function.id);
                        let (path, _) = id.rsplit_once("::")?;
                        let (path, file) = before.files.get_key_value(path)?;
                        let function = file
                            .functions
                            .iter()
                            .find(|f| f.id == id && crate::index::matches_scope(scope, path, f))?;
                        Some(Entry { path, function })
                    });
                    if let [Some(a), Some(b)] = previous {
                        if certify(before, [a, b], opts).is_some() {
                            continue;
                        }
                    }
                }
                found.push(finding);
                if found.len() == limit {
                    return Ok(found);
                }
            }
        }
        group.push(right);
    }
    Ok(found)
}
