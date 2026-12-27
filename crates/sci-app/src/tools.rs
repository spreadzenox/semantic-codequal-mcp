//! The tools: names, schemas and answers.
use crate::{explain, App, Ready, LEAST};
use sci_engine::calls::{Called, Sure};
use sci_engine::copies::Family;
use sci_engine::files::Skipped;
use sci_engine::helpers::{Ask, Helper};
use sci_engine::pair::Text;
use sci_engine::reuse::{Candidate, Written};
use sci_libs::api::written;
use sci_libs::rank::Found;
use sci_mcp::{Failure, ToolInfo};
use sci_run::Verdict;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

/// Chance from which a function that may do a part of the draft is named.
const PART: f32 = 0.2;

/// Chance from which a function of a library is named to who searches, and from
/// which it is told before anything else. The first is low: the order is worth
/// more than the chance, which is learned mostly from standard libraries.
const LIBRARY: (f32, f32) = (0.01, 0.3);
/// Chance from which `check` alerts, unless asked otherwise, and `find` says to
/// reuse. On repositories left out, half of the alerts are right from here, and
/// one in three just below.
const ALERT: f32 = 0.4;
/// Chance from which a function is worth reading before writing another.
const MAYBE: f32 = 0.2;
/// Functions of libraries listed at most.
const LIBRARIES: usize = 5;
/// Time given, once, to packages never read on this machine.
const PATIENCE: Duration = Duration::from_secs(3);

/// Lines of the best match sent along, so that it can be judged at once.
const SHOWN_LINES: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Find,
    Check,
    Duplicates,
    Callers,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Find {
    #[serde(default, alias = "draft")]
    code: Option<String>,
    /// Agents also call it by the names other tools give it.
    #[serde(default, alias = "query", alias = "description", alias = "text", alias = "question")]
    words: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default = "five")]
    limit: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    #[serde(default = "head")]
    base: String,
    #[serde(default = "least")]
    least_chance: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Duplicates {
    #[serde(default)]
    under: Option<String>,
    #[serde(default = "twenty")]
    limit: usize,
    #[serde(default)]
    all: bool,
    least_chance: Option<f32>,
    #[serde(default)]
    correct: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Callers {
    #[serde(alias = "function", alias = "symbol", alias = "query")]
    name: String,
    #[serde(default)]
    path: Option<String>,
}

fn five() -> usize {
    5
}
fn twenty() -> usize {
    20
}
fn head() -> String {
    "HEAD".into()
}
fn least() -> f32 {
    ALERT
}

impl Tool {
    pub const ALL: [Self; 4] = [Self::Find, Self::Check, Self::Duplicates, Self::Callers];

    pub fn name(self) -> &'static str {
        match self {
            Self::Find => "find_existing_implementation",
            Self::Check => "check_diff",
            Self::Duplicates => "find_duplicates",
            Self::Callers => "find_callers",
        }
    }

    /// `find_existing_implementation` or `find-existing-implementation`.
    pub fn parse(name: &str) -> Option<Self> {
        let name = name.replace('-', "_");
        Self::ALL.into_iter().find(|t| t.name() == name)
    }

    pub fn info(self) -> ToolInfo {
        let (description, input) = match self {
            Self::Find => (
                "Before writing a function: does this project already have it? Give a draft in \
                 `code` (with `path`, the file it is meant for) or a sentence in `words`. Returns \
                 the closest functions with the chance that yours should call them, or share one \
                 body with them, instead of being written twice, the evidence, \
                 the source of the best one, and in `parts` the functions that may do a part of it, \
                 in `libraries` those of the standard library and of the installed packages.",
                json!({
                    "code": {"type": "string", "description": "Draft of the function, in any supported language."},
                    "path": {"type": "string", "description": "File the draft is meant for; gives its language. It need not exist."},
                    "words": {"type": "string", "description": "What the function should do, when there is no draft yet."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 20, "default": 5}
                }),
            ),
            Self::Check => (
                "After editing: which functions written since `base` repeat code the project \
                 already has? Each alert names the function to reuse, with its evidence and, when it can \
                 be written, the correction as a diff.",
                json!({
                    "base": {"type": "string", "default": "HEAD", "description": "Commit to compare the working files with."},
                    "least_chance": {"type": "number", "minimum": 0, "maximum": 1, "default": percent(ALERT)}
                }),
            ),
            Self::Duplicates => (
                "What this project holds several times, the surest to be worth merging first: copied \
                 functions and blocks, renamed or slightly changed copies too. Each family lists \
                 its places and what differs.",
                json!({
                    "under": {"type": "string", "description": "Only families with a copy in this folder or file."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 200, "default": 20},
                    "correct": {"type": "boolean", "default": false, "description": "With each family, the change that removes it, as a diff to apply, or why none is proposed."},
                    "all": {"type": "boolean", "default": false, "description": "Also those that are seldom worth merging, generated and vendored files: `left_out` counts them."},
                    "least_chance": {"type": "number", "minimum": 0, "maximum": 1, "description": "Least chance that merging is worth it, instead of the usual one."}
                }),
            ),
            Self::Callers => (
                "Before changing or removing a function, a method or a class: who calls it, and \
                 what does it call? Follows types and imports, so another function of the same \
                 name is not counted.",
                json!({
                    "name": {"type": "string", "description": "`function`, `Class` or `Class.method`."},
                    "path": {"type": "string", "description": "File that defines it, when several have that name."}
                }),
            ),
        };
        ToolInfo {
            name: self.name(),
            description,
            input: json!({"type": "object", "properties": input, "additionalProperties": false}),
            output: json!({"type": "object"}),
        }
    }
}

fn arguments<T: serde::de::DeserializeOwned>(input: Value) -> Result<T, Failure> {
    serde_json::from_value(input).map_err(|e| Failure::Invocation(e.to_string()))
}

/// A name of file in the language most files here are written in.
fn usual(functions: &sci_engine::Functions) -> String {
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for (path, _) in &functions.files {
        if let Some((_, extension)) = path.rsplit_once('.') {
            *counts.entry(extension).or_default() += 1;
        }
    }
    let most = counts.into_iter().max_by_key(|(_, n)| *n).map_or("", |(extension, _)| extension);
    format!("draft.{most}")
}

pub fn run(app: &App, tool: Tool, input: Value) -> Result<Value, Failure> {
    let failed = |e: std::io::Error| Failure::Tool(e.to_string());
    match tool {
        Tool::Find => {
            let asked: Find = arguments(input)?;
            let limit = asked.limit.clamp(1, 20);
            let (draft, is_code) = match (&asked.code, &asked.words) {
                (Some(code), _) => (code.as_str(), true),
                (None, Some(words)) => (words.as_str(), false),
                _ => return Err(Failure::Invocation("give `code`, a draft, or `words`, a sentence".into())),
            };
            if draft.len() as u64 > sci_engine::files::MAX_BYTES {
                return Err(Failure::Invocation("the draft is larger than any file read here".into()));
            }
            let ready = app.ready(|_, _| {}).map_err(failed)?;
            let path = &match asked.path {
                Some(path) if is_code => path,
                // Without a path, the draft is in the language of the project.
                None if is_code => usual(&ready.functions),
                _ => String::new(),
            };
            if is_code && sci_langs::lang_of(path, draft).is_none() {
                return Err(Failure::Invocation(format!("no supported language for `{path}`: `path` gives that of `code`")));
            }
            let mut found = app.engine().find(&ready.functions, path, draft, limit);
            let text = asked.code.as_ref().and_then(|c| Text::draft(path, c));
            let side = text.as_ref().and_then(Text::longest);
            // Nothing sure, and one says by its name that it does this: first.
            let unsure = found.first().is_some_and(|c| c.likely().is_some_and(|c| c < LEAST));
            let namesake = side.as_ref().filter(|_| unsure).and_then(|s| found.iter().position(|c| explain::namesakes(s.name(), &c.name)));
            if let Some(at) = namesake {
                found[..=at].rotate_right(1);
            }
            let mut list: Vec<Value> = found.iter().map(candidate).collect();
            if let (Some(best), Some(first)) = (found.first(), list.first_mut()) {
                if namesake.is_some() || best.likely().is_none_or(|c| c >= MAYBE) {
                    first["source"] = app.source(best, SHOWN_LINES).into();
                }
            }
            let mut parts = app.engine().parts(&ready.functions, path, draft, limit);
            parts.retain(|h| h.chance >= PART && !found.iter().any(|c| c.path == h.path && c.lines == h.lines));
            let request = asked.words.as_deref().unwrap_or("");
            let here = std::fs::read_to_string(app.engine().root().join(path)).unwrap_or_default();
            let ask = Ask { request, side: side.as_ref(), path };
            let known = app.in_libraries(&ready, &ask, &here, LIBRARY.0, limit.min(LIBRARIES), PATIENCE);
            let mut out = json!({
                "advice": advice(&found, &known, namesake.is_some()),
                "found": list,
                "parts": helpers(&parts),
                "searched": searched(&ready),
            });
            if let (Some(side), Some(held @ 2..)) = (&side, text.as_ref().map(Text::functions)) {
                out["about"] = format!("The draft holds {held} functions. This is about the longest, `{}`: ask for the others one at a time.", side.name()).into();
            }
            if !known.is_empty() {
                out["libraries"] = known.iter().map(library).collect();
            }
            Ok(out)
        }
        Tool::Check => {
            let asked: Check = arguments(input)?;
            // Never an option of git.
            if asked.base.is_empty() || asked.base.starts_with('-') {
                return Err(Failure::Invocation("`base` must name a commit".into()));
            }
            let base = app.engine().since(&asked.base).map_err(failed)?;
            let ready = app.ready(|_, _| {}).map_err(failed)?;
            let checked = app
                .engine()
                .check(&ready.state, &ready.functions, &base, 3)
                .map_err(failed)?;
            let functions = checked.written.len();
            let mut alerts = alerts(&checked.written, asked.least_chance);
            correct(app, &ready, &mut alerts);
            let (tests, code): (Vec<_>, Vec<_>) = alerts.into_iter().partition(|a| a.test);
            let shown = |list: Vec<Alert>| -> Vec<Value> { list.into_iter().map(|a| a.json).collect() };
            let unread: Vec<Value> = checked
                .unread
                .iter()
                .map(|(path, regions)| json!({"path": path, "regions": regions.len()}))
                .collect();
            Ok(json!({
                "alerts": shown(code),
                "tests": shown(tests),
                "checked": {"files": checked.files, "functions": functions},
                "unread": unread,
            }))
        }
        Tool::Callers => {
            let asked: Callers = arguments(input)?;
            let ready = app.ready(|_, _| {}).map_err(failed)?;
            let path = asked.path.as_deref().map(|p| p.trim_start_matches("./"));
            let found = ready.callers(app.engine(), asked.name.trim(), path);
            Ok(json!({
                "found": found.iter().take(20).map(|f| called(app, f)).collect::<Vec<_>>(),
                "total": found.len(),
                "searched": searched(&ready),
            }))
        }
        Tool::Duplicates => {
            let asked: Duplicates = arguments(input)?;
            let ready = app.ready(|_, _| {}).map_err(failed)?;
            let under = asked.under.as_deref().unwrap_or("");
            let mut found: Vec<Family> = app
                .engine()
                .copies(&ready.state, &ready.functions)
                .into_iter()
                .filter(|f| f.within.is_none() && crate::fix::inside(f, under))
                .collect();
            let every = found.len();
            found.retain(|f| match asked.least_chance {
                Some(least) => f.chance >= least && (asked.all || f.rank != sci_dup::Rank::Foreign),
                None => asked.all || f.likely(),
            });
            // The first are read, and the others believed or not after them: the
            // surest first, the most code to remove between equals.
            found.sort_by(|a, b| b.chance.total_cmp(&a.chance));
            let project = asked.correct.then(|| sci_fix::Project::new(app.engine(), &ready.state));
            let (total, saved) = (found.len(), found.iter().map(|f| f.saved).sum::<u32>());
            found.truncate(asked.limit.clamp(1, 200));
            app.engine().prove(&mut found);
            let shown = found.iter().map(|f| {
                let mut out = family(f);
                if let Some(project) = &project {
                    crate::fix::said(project, f, None, &mut out);
                }
                out
            });
            Ok(json!({
                "families": shown.collect::<Vec<_>>(),
                "total": total,
                "left_out": every - total,
                "saved": saved,
                "searched": searched(&ready),
            }))
        }
    }
}

/// Callers named for one function; the count tells the rest.
const CALLERS: usize = 60;

fn called(app: &App, found: &Called) -> Value {
    let mut lines = Lines::new(app);
    let callers: Vec<Value> = found
        .callers
        .iter()
        .take(CALLERS)
        .map(|c| {
            let mut out = json!({"path": c.path, "line": lines.of(&c.path, c.at), "in": c.name});
            if c.sure == Sure::Likely {
                out["sure"] = false.into();
            }
            out
        })
        .collect();
    json!({
        "path": found.path,
        "name": found.name,
        "line": lines.of(&found.path, found.at),
        "count": found.callers.len(),
        "callers": callers,
        "calls": found.calls,
    })
}

/// Line of a byte, each file read once.
struct Lines<'a> {
    app: &'a App,
    texts: HashMap<String, Vec<u8>>,
}

impl<'a> Lines<'a> {
    fn new(app: &'a App) -> Self {
        Self { app, texts: HashMap::new() }
    }

    fn of(&mut self, path: &str, at: u32) -> usize {
        let root = self.app.engine().root();
        let text = self
            .texts
            .entry(path.to_owned())
            .or_insert_with(|| sci_engine::files::read(&root.join(path)).unwrap_or_default());
        let before = &text[..text.len().min(at as usize)];
        before.iter().filter(|b| **b == b'\n').count() + 1
    }
}

/// Places named in one family; the count tells the rest.
const PLACES: usize = 12;

fn family(f: &Family) -> Value {
    let places: Vec<Value> = f
        .places
        .iter()
        .take(PLACES)
        .map(|p| json!({"path": p.path, "name": p.name, "lines": [p.lines.0, p.lines.1]}))
        .collect();
    let mut out = json!({
        "kind": f.level,
        "rank": f.rank,
        "count": f.places.len(),
        "statements": f.statements,
        "saved": f.saved,
        "chance": percent(f.chance),
        "places": places,
    });
    if let Some(why) = &f.why {
        out["why"] = explain::evidence(why, f.verdict.as_ref()).into();
    }
    out
}

struct Alert {
    /// Lines that would go, weighted by the chance.
    saved: f32,
    /// Every copy is test code.
    test: bool,
    json: Value,
}

/// One alert per family of copies, the most code to remove first.
fn alerts(written: &[Written], least: f32) -> Vec<Alert> {
    type Place<'a> = (&'a str, &'a str, u32);
    let mut families: Vec<(Vec<Place>, usize, f32)> = Vec::new();
    for (i, w) in written.iter().enumerate() {
        let Some(best) = w.candidates.first() else { continue };
        let chance = best.told.unwrap_or(0.0);
        if chance < least {
            continue;
        }
        let new: Place = (&w.path, &w.name, w.lines.0);
        let old: Place = (&best.path, &best.name, best.lines.0);
        // A copy may join two families seen apart until now.
        let (mut joined, apart): (Vec<_>, Vec<_>) = families
            .into_iter()
            .partition(|(places, ..)| places.contains(&new) || places.contains(&old));
        families = apart;
        let mut family = (vec![new, old], i, chance);
        for (places, first, other) in joined.drain(..) {
            family.0.extend(places);
            if other > family.2 || other == family.2 && first < family.1 {
                (family.1, family.2) = (first, other);
            }
        }
        family.0.sort_unstable();
        family.0.dedup();
        families.push(family);
    }
    let mut out: Vec<Alert> = families
        .into_iter()
        .map(|(places, i, chance)| {
            let w = &written[i];
            let best = &w.candidates[0];
            let shown: [Place; 2] = [
                (&w.path, &w.name, w.lines.0),
                (&best.path, &best.name, best.lines.0),
            ];
            let also: Vec<Value> = places
                .iter()
                .filter(|p| !shown.contains(p))
                .map(|p| json!({"path": p.0, "name": p.1, "line": p.2}))
                .collect();
            let lines = (w.lines.1 - w.lines.0).min(best.lines.1 - best.lines.0) as f32 + 1.0;
            let mut json = json!({
                "path": w.path,
                "name": w.name,
                "lines": [w.lines.0, w.lines.1],
                "new": w.new,
                "repeats": candidate(best),
                "fix": fix(best),
            });
            if !also.is_empty() {
                json["also"] = also.into();
            }
            Alert {
                saved: lines * chance * (places.len() - 1) as f32,
                test: places.iter().all(|p| sci_dup::is_test(p.0)),
                json,
            }
        })
        .collect();
    out.sort_by(|a, b| b.saved.total_cmp(&a.saved));
    out
}

/// Alerts given with their correction.
const CORRECTED: usize = 5;
/// Families of a project larger than this take longer than a check should.
const LARGE: usize = 100_000;

fn correct(app: &App, ready: &Ready, alerts: &mut [Alert]) {
    if alerts.is_empty() || ready.functions.docs.len() > LARGE {
        return;
    }
    let families = app.engine().copies(&ready.state, &ready.functions);
    let project = sci_fix::Project::new(app.engine(), &ready.state);
    for alert in alerts.iter_mut().take(CORRECTED) {
        let holds = |f: &Family, of: &Value| {
            f.places.iter().any(|p| of["path"] == *p.path && of["lines"][0].as_u64() <= Some(p.lines.0.into()) && of["lines"][1].as_u64() >= Some(p.lines.1.into()))
        };
        if let Some(family) = families.iter().find(|f| holds(f, &alert.json) && holds(f, &alert.json["repeats"])) {
            let written = (alert.json["path"].clone(), alert.json["name"].clone());
            crate::fix::said(&project, family, written.0.as_str().zip(written.1.as_str()), &mut alert.json);
        }
    }
}

fn helpers(list: &[Helper]) -> Vec<Value> {
    list.iter()
        .map(|h| json!({"path": h.path, "name": h.name, "lines": [h.lines.0, h.lines.1], "chance": percent(h.chance)}))
        .collect()
}

fn library(f: &Found) -> Value {
    let e = &f.entry;
    let mut out = json!({"name": written(e), "signature": e.signature, "about": e.about, "chance": percent(f.chance)});
    if let Some((name, version)) = &f.package {
        out["package"] = format!("{name} {version}").into();
    }
    out
}

/// Places told where the same code is.
const COPIES: usize = 3;

fn candidate(c: &Candidate) -> Value {
    let mut out = json!({
        "path": c.path,
        "name": c.name,
        "lines": [c.lines.0, c.lines.1],
    });
    match (c.told, &c.compared) {
        (Some(chance), Some(compared)) => {
            out["chance"] = percent(chance);
            out["why"] = explain::evidence(&compared.diff, compared.verdict.as_ref()).into();
        }
        _ => out["close"] = percent(c.close),
    }
    if !c.copies.is_empty() {
        let places = c.copies.iter().take(COPIES).map(|(path, line)| format!("{path}:{line}"));
        out["same_code_in"] = places.collect::<Vec<_>>().into();
    }
    out
}

/// Two digits: more would claim more than was measured.
fn percent(x: f32) -> Value {
    json!((f64::from(x) * 100.0).round() / 100.0)
}

fn advice(found: &[Candidate], known: &[Found], namesake: bool) -> String {
    let library = known.iter().find(|f| f.chance >= LIBRARY.1);
    match found.first() {
        Some(best) if namesake => {
            format!("`{}` in {} has nearly the same name: read it before writing. If it does not fit, write yours.", best.name, best.path)
        }
        best if library.is_some() && best.is_none_or(|b| b.likely().is_some_and(|c| c < LEAST)) => {
            let name = library.map_or_else(String::new, |f| written(&f.entry));
            format!("Not in this project, but `{name}` may do it: read what it does before writing.")
        }
        None => "Nothing close: write it.".into(),
        Some(best) => match best.told {
            None => format!("The closest is `{}` in {}: read it before writing. If it does something else, write yours.", best.name, best.path),
            Some(chance) if chance >= ALERT => fix(best),
            // Seldom the one to call in the end, but close enough to be read.
            Some(chance) if chance >= MAYBE || best.likely() >= Some(LEAST) => format!("`{}` in {} may serve: read it before writing.", best.name, best.path),
            // When it existed all the same, it was the closest four times in ten.
            Some(_) => format!("Nothing here surely does this job. The closest is `{}` in {}: if it does not fit, write yours.", best.name, best.path),
        },
    }
}

fn fix(best: &Candidate) -> String {
    let verdict = best.compared.as_ref().and_then(|c| c.verdict.as_ref());
    match verdict {
        Some(Verdict::Equal { .. } | Verdict::Same) => {
            format!("Call {} from {} instead.", best.name, best.path)
        }
        Some(Verdict::Mergeable { .. }) => format!(
            "Give {} in {} the parameters that differ, and call it.",
            best.name, best.path
        ),
        _ if best.rewritten() => format!("Read {} in {}: written otherwise, it may do this job. Call it, or extend it.", best.name, best.path),
        _ => format!(
            "Reuse {} from {}: extend it, or move the common part into one helper.",
            best.name, best.path
        ),
    }
}

fn searched(ready: &Ready) -> Value {
    let mut out = json!({"files": ready.state.files.len(), "functions": ready.functions.docs.len()});
    // What the answer does not know.
    if !ready.state.late.is_empty() {
        out["not_read_yet"] = ready.state.late.len().into();
    }
    let holes: Vec<&String> = ready
        .state
        .skipped
        .iter()
        .filter(|(why, _)| matches!(why, Skipped::TooLarge | Skipped::Unreadable | Skipped::Failed))
        .flat_map(|(_, list)| list)
        .collect();
    if !holes.is_empty() {
        out["unreadable"] = json!({"count": holes.len(), "first": holes.iter().take(5).collect::<Vec<_>>()});
    }
    out
}
