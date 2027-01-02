//! The tools: names, schemas and answers.
use crate::{explain, App, Ready, LEAST};
use sci_dup::Level;
use sci_engine::calls::{Called, Caller, Loose, Sure};
use sci_engine::copies::{Family, Place};
use sci_engine::once;
use sci_engine::files::Skipped;
use sci_engine::helpers::{Ask, Helper};
use sci_engine::pair::Text;
use crate::measured::{self, Share, Size};
use sci_engine::reuse::{asks_for_tests, Candidate, Written};
use sci_libs::api::{shown_signature, written};
use sci_libs::rank::Found;
use sci_mcp::{Failure, ToolInfo};
use sci_run::Verdict;
use sci_uast::{flag, Kind, Lang, NodeId, Role, Tree};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Chance from which a function that may do a part of the draft is named.
const PART: f32 = 0.2;
/// The same for one that does some lines of the draft, by [`sci_engine::lines`], and how many.
const DOES: (f32, usize) = (0.1, 3);

/// Chance from which a function of a library is shown, and from which it is
/// told before anything else.
const LIBRARY: (f32, f32) = (0.2, 0.3);
/// Chance from which `check` alerts, unless asked otherwise, and `find` says to
/// reuse. On repositories left out, half of the alerts are right from here, and
/// one in three just below.
pub const ALERT: f32 = 0.4;
/// How close to a sentence the best function must be to be told as an answer. In the search sets
/// of `bench/v4`, 89 % of the sentences for a function that is there reach 0.4, and 7 % of those
/// for one that was taken out. But functions that only share a word with what was asked also
/// reach 0.4, so an answer is told only from here; below it the best is named as the closest.
const CLOSE: f32 = 0.6;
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
    Audit,
    Slow,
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
    /// The file `code` was read from, when a command read it there: that file is no answer to itself.
    #[serde(default)]
    from: Option<String>,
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
    #[serde(default)]
    list: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Duplicates {
    #[serde(default)]
    under: Option<String>,
    limit: Option<usize>,
    #[serde(default)]
    all: bool,
    least_chance: Option<f32>,
    #[serde(default)]
    correct: bool,
    name: Option<String>,
    #[serde(default)]
    list: bool,
    #[serde(default)]
    skip: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Callers {
    #[serde(alias = "function", alias = "symbol", alias = "query")]
    name: String,
    #[serde(default)]
    path: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Audit {
    #[serde(default)]
    under: Option<String>,
    #[serde(default = "ten")]
    limit: usize,
    #[serde(default)]
    all: bool,
    #[serde(default)]
    wide: bool,
    #[serde(default)]
    decided: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Slow {
    #[serde(default, alias = "path")]
    under: Option<String>,
    limit: Option<usize>,
    #[serde(default)]
    skip: usize,
}

fn ten() -> usize {
    crate::audit::SHOWN
}
fn five() -> usize {
    5
}
fn head() -> String {
    "HEAD".into()
}
pub(crate) fn least() -> f32 {
    ALERT
}

impl Tool {
    pub const ALL: [Self; 6] = [Self::Find, Self::Check, Self::Duplicates, Self::Callers, Self::Audit, Self::Slow];

    pub fn name(self) -> &'static str {
        match self {
            Self::Find => "find_existing_implementation",
            Self::Check => "check_diff",
            Self::Duplicates => "find_duplicates",
            Self::Callers => "find_callers",
            Self::Audit => "audit",
            Self::Slow => "find_slow_code",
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
                 be written, the correction as a diff. `small`: what repeats too little to be worth a change by itself. \
                 `broken`: files that could be read whole and no longer can. `names`: names used since `base` and nothing declares any more. Before you end, ask once more with `list`: \
                 what else in this change may be written twice, for you to open and judge.",
                json!({
                    "base": {"type": "string", "default": "HEAD", "description": "Commit to compare the working files with."},
                    "list": {"type": "boolean", "default": false, "description": "Instead of the alerts, 18 lines at most: what touches the lines of the change and may be written elsewhere too, parts of long functions, constants and pages included, and the functions that the new ones may have to call; the surest, not judged."},
                    "least_chance": {"type": "number", "minimum": 0, "maximum": 1, "default": percent(ALERT), "description": "How sure to be before an alert, on the scale that puts them in order. The `chance` of an alert is another figure: how many of 100 readers found right."}
                }),
            ),
            Self::Duplicates => (
                "What this project holds several times, the surest to be worth merging first: copied \
                 functions and blocks, renamed or slightly changed copies too. Each family lists \
                 its places and what differs. With `all`, `data` lists the constants, tables, patterns, \
                 queries, settings and conditions written in several places, and where they have already \
                 parted; `read` is how many readings found answers of that kind useful. To clean a whole \
                 project, ask for `list`: all that may be repeated, one line each, \
                 for you to open and judge.",
                json!({
                    "under": {"type": "string", "description": "Only families with a copy in this folder or file, relative or absolute. Without it, the folder this server was started in; `..` widens it."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 400, "description": "20 families unless said, 200 at most; 300 lines with `list`, 400 at most."},
                    "list": {"type": "boolean", "default": false, "description": "The 300 surest things that may be repeated, one line each, by file, templates and scripts too: about 15,000 tokens. Nothing is left out for being unsure; `next` is the `skip` of what follows."},
                    "skip": {"type": "integer", "minimum": 0, "default": 0, "description": "With `list`: those already read."},
                    "correct": {"type": "boolean", "default": false, "description": "With each family, the change that removes it, as a diff to apply, or why none is proposed."},
                    "name": {"type": "string", "description": "`<id>=<name>`, or `<id>=<name>(value as better: Type) -> Type in <file> // What it does.` with what `choose` asks for: the correction that asked, written with them."},
                    "all": {"type": "boolean", "default": false, "description": "Also those that are seldom worth merging: `left_out` counts them. Files that a tool wrote and the code of others are never compared: `not_compared` counts them."},
                    "least_chance": {"type": "number", "minimum": 0, "maximum": 1, "description": "Only the kinds of which readers found at least this share worth merging, instead of the usual ones: the `chance` of each."}
                }),
            ),
            Self::Callers => (
                "Before changing or removing a function, a method or a class: who calls it, and \
                 what does it call? Follows types and imports, so another function of the same \
                 name is not counted. `not_linked` lists the calls by that name whose target is not known.",
                json!({
                    "name": {"type": "string", "description": "`function`, `Class` or `Class.method`."},
                    "path": {"type": "string", "description": "File that defines it, when several have that name."}
                }),
            ),
            Self::Audit => (
                "What is repeated or unused in this project and worth cleaning, the most to win first: \
                 at most ten problems, each with its places, why, the lines won and the next step. A \
                 short or empty list is an answer. Open each place first. About one line in four is not \
                 worth a change: tell the user only those you would change yourself, each with one line of \
                 reason. `find_duplicates` with `correct` writes the corrections it can.",
                json!({
                    "under": {"type": "string", "description": "Only this folder or file."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 100, "default": 10},
                    "all": {"type": "boolean", "default": false, "description": "Also what is less sure, and the sources that are not in the list yet."},
                    "wide": {"type": "boolean", "default": false, "description": "For an agent that sorts it: also what half of its readers or more called useful, after the rest, but no copy under eight statements."},
                    "decided": {"type": "array", "items": {"type": "string"}, "description": "`to_read` cards already decided, by their `key`: they are not sent again."}
                }),
            ),
            Self::Slow => (
                "When asked to make a project faster: every function that may be slow, one line each, \
                 with what starts it and what costs, and how to sort them. Read in the source, nothing is \
                 measured: most are not worth a change, open the code before you tell the user of one.",
                json!({
                    "under": {"type": "string", "description": "Only this folder or file."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 300, "default": 300, "description": "300 lines take up to 18,000 tokens."},
                    "skip": {"type": "integer", "minimum": 0, "default": 0, "description": "Those already read: `next` of the last answer."}
                }),
            ),
        };
        let mut schema = json!({"type": "object", "properties": input, "additionalProperties": false});
        if self == Self::Callers {
            schema["required"] = json!(["name"]);
        }
        ToolInfo {
            name: self.name(),
            description,
            input: schema,
            output: json!({"type": "object"}),
        }
    }
}

fn arguments<T: serde::de::DeserializeOwned>(input: Value) -> Result<T, Failure> {
    serde_json::from_value(input).map_err(|e| Failure::Invocation(e.to_string()))
}

/// A `limit` outside what its schema and the command line allow.
fn bounded(limit: usize, most: usize) -> Result<usize, Failure> {
    if (1..=most).contains(&limit) {
        Ok(limit)
    } else {
        Err(Failure::Invocation(format!("`limit` takes a number from 1 to {most}, not {limit}")))
    }
}

/// A `least_chance` outside 0 to 1.
fn chance(least: f32) -> Result<f32, Failure> {
    if (0.0..=1.0).contains(&least) {
        Ok(least)
    } else {
        Err(Failure::Invocation(format!("`least_chance` takes a number from 0 to 1, not {least}")))
    }
}

/// A name of file in the language most files here are written in.
fn usual(functions: &sci_engine::Functions) -> String {
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    // A page is drafted as the code it holds.
    for (path, _) in functions.files.iter().filter(|(path, _)| !path.ends_with(".html") && !path.ends_with(".htm")) {
        if let Some((_, extension)) = path.rsplit_once('.') {
            *counts.entry(extension).or_default() += 1;
        }
    }
    let most = counts.into_iter().max_by_key(|(_, n)| *n).map_or("", |(extension, _)| extension);
    format!("draft.{most}")
}

/// The families that have something to tell of `under`, before what is likely is chosen.
fn tellable(app: &App, ready: &Ready, mut found: Vec<Family>, under: &str, all: bool) -> Vec<Family> {
    let theirs = app.engine().theirs(&ready.state);
    if !all {
        found = once::pairs(found);
    }
    // Asked for all, no copy is left out for a family that is less sure, nor for
    // two files or classes, that do not say which of their functions are copies.
    let sure: Vec<f32> = found.iter().map(|f| if matches!(f.level, Level::Class | Level::Module) { 0.0 } else { f.chance }).collect();
    found.retain(|f| (f.told || all && f.within.is_some_and(|n| sure[n] < f.chance)) && crate::fix::inside(f, under));
    found.retain(|f| f.places.iter().filter(|p| !theirs.holds(&p.path)).count() > 1);
    found
}

/// The families as `sci duplicates` and `sci clean` tell them: those that overlap are one.
pub(crate) fn told(app: &App, ready: &Ready, under: &str) -> Vec<Family> {
    let mut found = tellable(app, ready, app.engine().copies(&ready.state, &ready.functions, false), under, false);
    found.retain(Family::likely);
    once::once(found)
}

pub fn run(app: &App, tool: Tool, input: Value) -> Result<Value, Failure> {
    let failed = |e: std::io::Error| Failure::Tool(e.to_string());
    match tool {
        Tool::Find => {
            let asked: Find = arguments(input)?;
            let limit = bounded(asked.limit, 20)?;
            let (draft, is_code) = match (&asked.code, &asked.words) {
                (Some(code), _) => (code.as_str(), true),
                (None, Some(words)) => (words.as_str(), false),
                _ => return Err(Failure::Invocation("give `code`, a draft, or `words`, a sentence".into())),
            };
            if draft.len() as u64 > sci_engine::files::MAX_BYTES {
                let what = if is_code { "the draft" } else { "the sentence" };
                return Err(Failure::Invocation(format!("{what} is larger than any file read here")));
            }
            let ready = app.ready_in_part().map_err(failed)?;
            let path = &match &asked.path {
                // Of another project, it still says the language.
                Some(path) if is_code => app.named(path).unwrap_or_else(|_| path.clone()),
                // Without a path, the draft is in the language of the project.
                None if is_code => usual(&ready.functions),
                _ => String::new(),
            };
            if is_code && sci_langs::lang_of(path, &sci_langs::page::draft(path, draft)).is_none() {
                return Err(Failure::Invocation(format!("no supported language for `{path}`: `path` gives that of `code`")));
            }
            let from = asked.from.as_deref().filter(|_| is_code).and_then(|p| app.named(p).ok());
            let for_tests = if is_code { sci_dup::is_test(path) } else { asks_for_tests(draft) };
            let mut found = app.engine().find_from(&ready.functions, path, draft, limit, from.as_deref());
            let text = asked.code.as_ref().and_then(|c| Text::draft(path, c));
            let side = text.as_ref().and_then(Text::longest);
            // Nothing sure, and one says by its name that it does this: first.
            let unsure = found.first().is_some_and(|c| c.likely().is_some_and(|c| c < LEAST));
            let namesake = side.as_ref().filter(|_| unsure).and_then(|s| found.iter().position(|c| explain::namesakes(s.name(), &c.name) && (for_tests || !c.tests_only)));
            if let Some(at) = namesake {
                found[..=at].rotate_right(1);
            }
            let told = found.first().is_some_and(sure) && found.first().is_none_or(|c| for_tests || !c.tests_only);
            // Nothing surely does the job: one that only refuses goes last.
            if !told && !found.iter().any(|c| c.proven) {
                found.sort_by_key(|c| c.refuses);
            }
            let mut list: Vec<Value> = found.iter().map(candidate).collect();
            if let (Some(best), Some(first)) = (found.first().filter(|c| (told || c.proven) && (for_tests || !c.tests_only)), list.first_mut()) {
                first["source"] = app.source(best, SHOWN_LINES).into();
            }
            // Of what is no answer, the names are enough.
            for other in list.iter_mut().filter(|_| !told).filter_map(Value::as_object_mut) {
                other.remove("why");
                other.remove("example");
            }
            let drafted = app.engine().drafted(&ready.functions, path, draft).filter(|_| is_code);
            let itself = |path: &str, line: u32| drafted.as_ref().is_some_and(|d| d.0 == path && d.1 == line);
            let mut parts = app.engine().parts(&ready.functions, path, draft, limit);
            parts.retain(|h| !itself(&h.path, h.lines.0) && from.as_deref().is_none_or(|o| o != h.path));
            parts.retain(|h| h.chance >= PART && !found.iter().any(|c| c.path == h.path && c.lines == h.lines));
            let does: Vec<Value> = side.as_ref().map(|s| sci_engine::lines::Lines::new(app.engine(), &ready.functions).told(s, None)).unwrap_or_default().into_iter()
                .filter(|d| d.chance >= DOES.0)
                .map(|d| (ready.functions.get(d.doc), d.lines))
                .filter(|((path, _, f), _)| !itself(path, f.start_line) && from.as_deref().is_none_or(|o| o != *path))
                .filter(|((path, _, f), _)| !told || !found.iter().any(|c| c.path == *path && c.lines == (f.start_line, f.end_line)))
                .take(DOES.1)
                .map(|((path, _, f), of)| json!({"path": path, "name": f.name, "lines": [f.start_line, f.end_line], "of": [of.0, of.1]}))
                .collect();
            parts.retain(|h| !does.iter().any(|d| d["path"] == *h.path && d["lines"][0] == h.lines.0));
            let request = asked.words.as_deref().unwrap_or("");
            let here = sci_engine::files::text(&app.engine().root().join(path)).unwrap_or_default();
            let ask = Ask { request, side: side.as_ref(), path };
            let known = app.in_libraries(&ready, &ask, &here, LIBRARY.0, limit.min(LIBRARIES), PATIENCE);
            // Without a file, who asks is taken to write in another one.
            let draft_head = side.as_ref().and_then(|s| s.text.source.get(s.text.tree.node(s.node).start as usize..)).map_or_else(String::new, |s| s.chars().take(400).collect());
            let kept = found.first().and_then(|b| app.away(path, &b.path, &b.name, b.lines, &draft_head));
            let looks = text.as_ref().and_then(|t| class_like(app, &ready, t));
            let mut out = json!({
                "advice": looks.clone().unwrap_or_else(|| advice(&found, &known, namesake.is_some(), kept, for_tests)),
                "sure": told,
                "found": list,
                "does": does,
                "parts": helpers(&parts),
                "searched": searched(&ready),
            });
            if let (Some(side), Some(held @ 2..)) = (&side, text.as_ref().map(Text::functions)) {
                out["about"] = format!("The draft holds {held} functions. This is about the longest, `{}`: ask for the others one at a time.", side.name()).into();
            }
            if let Some(text) = text.as_ref().filter(|t| looks.is_none() && (side.is_none() || !t.tree.unread.is_empty())) {
                let line = |at: u32| text.source.as_bytes()[..at as usize].iter().filter(|b| **b == b'\n').count() + 1;
                let holes: Vec<String> = text.tree.unread.iter().take(3).map(|(at, _)| line(*at).to_string()).collect();
                let cut = if !text.tree.limit.is_empty() {
                    format!(" It is too long to be read whole (limit: {}).", text.tree.limit)
                } else if holes.is_empty() {
                    String::new()
                } else {
                    format!(" It cannot be read at line {}.", holes.join(", "))
                };
                out["draft"] = match side {
                    Some(_) => cut.trim_start().into(),
                    None => format!("No function can be read in this draft.{cut} Only its words were searched.").into(),
                };
            }
            if let Some(looks) = looks {
                out["looks_like"] = looks.into();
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
            let least = chance(asked.least_chance)?;
            let base = app.engine().since(&asked.base).map_err(failed)?;
            let ready = app.ready(|_, _| {}).map_err(failed)?;
            if asked.list {
                let mut out = crate::list::of_change(app, &ready, &base).map_err(failed)?;
                put_names(&mut out, &names_of(app, &base));
                out["searched"] = searched(&ready);
                return Ok(out);
            }
            app.checked(&ready, &base, least).map_err(failed)
        }
        Tool::Audit => {
            let asked: Audit = arguments(input)?;
            let (under, limit) = (asked.under.as_deref(), bounded(asked.limit, 100)?);
            crate::audit::audit(app, &crate::audit::Asked { under, limit, all: asked.all, wide: asked.wide, cards: Some(&asked.decided) }).map_err(failed)
        }
        Tool::Callers => {
            let asked: Callers = arguments(input)?;
            let ready = app.ready(|_, _| {}).map_err(failed)?;
            let path = asked.path.as_deref().map(|p| app.place(&ready.state, p)).transpose().map_err(Failure::Tool)?;
            let path = path.as_deref();
            let (found, loose) = ready.callers(app.engine(), asked.name.trim(), path);
            let root = app.engine().root().to_owned();
            // Lines already told as calls are not told again as namings.
            let mut listed_lines = Lines::new(app);
            let mut listed: HashSet<(String, u32)> = HashSet::new();
            for f in &found {
                for c in f.callers.iter().chain(f.through.iter().flat_map(|t| &t.callers)) {
                    listed.insert((c.path.clone(), listed_lines.of(&c.path, c.at) as u32));
                }
            }
            let mut listed_key: Vec<(String, u32)> = listed.iter().cloned().collect();
            listed_key.sort();
            let mut named: HashMap<(String, String, Vec<(String, u32)>, bool), sci_dead::NamedList> = HashMap::new();
            let mut templates: HashMap<(String, Lang), Vec<(String, u32)>> = HashMap::new();
            let mut found_json: Vec<Value> = found
                .iter()
                .take(20)
                .map(|f| {
                    let lang = ready.functions.files.iter().find(|(path, _)| path == &f.path).map(|(_, outline)| outline.lang);
                    called(app, f, loose.len(), &root, &listed, &listed_key, &mut named, &mut templates, lang)
                })
                .collect();
            // A place that may mean several of these definitions is told once,
            // at the end, not under each of them.
            let mut counts: HashMap<(String, u32), usize> = HashMap::new();
            let mut sure: HashSet<(String, u32)> = HashSet::new();
            for f in &found_json {
                if let Some(places) = f["named"].as_array() {
                    for p in places {
                        let key = (p["path"].as_str().unwrap_or("").to_owned(), p["line"].as_u64().unwrap_or(0) as u32);
                        *counts.entry(key.clone()).or_default() += 1;
                        if p["sure"] != false {
                            sure.insert(key);
                        }
                    }
                }
            }
            let mut shared: Vec<Value> = Vec::new();
            let mut shared_more = 0u64;
            let mut shared_docs = 0u64;
            for f in &mut found_json {
                let Some(places) = f["named"].as_array().cloned() else { continue };
                let mut moved = false;
                let mut kept: Vec<Value> = Vec::new();
                for p in places {
                    let key = (p["path"].as_str().unwrap_or("").to_owned(), p["line"].as_u64().unwrap_or(0) as u32);
                    if p["sure"] == false && counts.get(&key).copied().unwrap_or(0) >= 2 && !sure.contains(&key) {
                        if !shared.iter().any(|s| s["path"] == p["path"] && s["line"] == p["line"]) {
                            shared.push(p);
                        }
                        moved = true;
                    } else {
                        kept.push(p);
                    }
                }
                if moved {
                    shared_more += f["named_more"].as_u64().unwrap_or(0);
                    shared_docs += f["named_documents"].as_u64().unwrap_or(0);
                    if kept.is_empty() {
                        if let Some(obj) = f.as_object_mut() {
                            obj.remove("named");
                        }
                    } else {
                        f["named"] = kept.into();
                    }
                }
            }
            let mut out = json!({
                "found": found_json,
                "total": found.len(),
                "searched": searched(&ready),
            });
            if !shared.is_empty() {
                out["named"] = shared.into();
                if shared_more > 0 {
                    out["named_more"] = shared_more.into();
                }
                if shared_docs > 0 {
                    out["named_documents"] = shared_docs.into();
                }
            }
            if !loose.is_empty() && !found.is_empty() {
                out["not_linked"] = not_linked(app, &loose);
            }
            // No definition was read: where its name is written, and what
            // was left out on purpose around those places, instead of a bare 0.
            if found.is_empty() {
                let word = asked.name.trim().rsplit(['.', ':', '#', '\\', '/', '>']).next().unwrap_or("").trim_end_matches(['!', '?']);
                let mut extra: Vec<String> = Vec::new();
                for why in [Skipped::Vendored, Skipped::Generated] {
                    if let Some(list) = ready.state.skipped.get(&why) {
                        extra.extend(list.iter().cloned());
                    }
                }
                let named = sci_dead::named(&root, word, "", "", (0, 0), &HashSet::new(), false, &extra).unwrap_or_default();
                // `other.Manager.List`: the short name is there, in another folder or module.
                let asked_name = asked.name.trim();
                let segments: Vec<&str> = asked_name.split(['.', '/', '\\', ':', '#']).filter(|s| !s.is_empty()).collect();
                let mut elsewhere = None;
                if segments.len() > 1 {
                    for k in 1..segments.len() {
                        let short = segments[k..].join(".");
                        let (hit_found, _) = ready.callers(app.engine(), &short, path);
                        if let Some(first) = hit_found.first() {
                            let mut words: HashSet<&str> = HashSet::new();
                            let mut parts: Vec<&str> = first.path.split('/').collect();
                            if let Some(file) = parts.pop() {
                                words.insert(file.split('.').next().unwrap_or(file));
                            }
                            words.extend(parts);
                            if !segments[..k].iter().any(|w| *w == "crate" || words.contains(w)) {
                                elsewhere = Some((segments[..k].join("."), short, first.path.clone(), listed_lines.of(&first.path, first.at)));
                            }
                            break;
                        }
                    }
                }
                let component = (segments.len() == 1).then(|| component_uses(&ready, &root, word, &mut listed_lines)).flatten().filter(|(comp, _, _)| path.is_none_or(|p| sci_engine::files::below(comp, p)));
                let none: Vec<String> = Vec::new();
                let generated = ready.state.skipped.get(&Skipped::Generated).unwrap_or(&none);
                let mut why: Vec<Value> = Vec::new();
                for path in named.places.iter().map(|p| &p.path) {
                    if let Some(folder) = sci_engine::files::vendored_folder(path) {
                        let item = json!({"folder": folder, "what": Skipped::Vendored.word()});
                        if !why.contains(&item) {
                            why.push(item);
                        }
                    } else if generated.contains(path) {
                        let folder = path.rsplit_once('/').map_or(path.as_str(), |(d, _)| d);
                        let item = json!({"folder": folder, "what": Skipped::Generated.word()});
                        if !why.contains(&item) {
                            why.push(item);
                        }
                    }
                    if let Some(lang) = sci_langs::script::other(path) {
                        let item = json!({"lang": lang});
                        if !why.contains(&item) {
                            why.push(item);
                        }
                    }
                }
                if let Some((front, short, at_path, at_line)) = elsewhere {
                    out["elsewhere"] = json!({"name": short, "in": front, "path": at_path, "line": at_line});
                } else if let Some((comp, uses, more)) = &component {
                    out["component"] = json!({"path": comp});
                    out["uses"] = uses.clone().into();
                    if *more > 0 {
                        out["uses_more"] = (*more).into();
                    }
                    out["written_in"] = named.places.iter().map(|p| json!({"path": p.path, "line": p.line})).collect::<Vec<_>>().into();
                    out["written_more"] = named.more.into();
                    out["left_out_why"] = why.into();
                } else if !named.declared.is_empty() || !named.places.is_empty() {
                    if let Some((path, line)) = named.declared.first() {
                        out["declared"] = json!({"path": path, "line": line});
                        let written: Vec<Value> = named.places.iter().filter(|p| !named.declared.contains(&(p.path.clone(), p.line))).map(|p| json!({"path": p.path, "line": p.line})).collect();
                        out["written_in"] = written.into();
                    } else {
                        out["no_definition"] = asked.name.trim().into();
                        out["written_in"] = named.places.iter().map(|p| json!({"path": p.path, "line": p.line})).collect::<Vec<_>>().into();
                    }
                    out["written_more"] = named.more.into();
                    out["left_out_why"] = why.into();
                }
            }
            Ok(out)
        }
        Tool::Slow => {
            let asked: Slow = arguments(input)?;
            let limit = match asked.limit {
                Some(limit) => bounded(limit, crate::slow_list::MOST)?,
                None => crate::slow_list::MOST,
            };
            crate::slow_list::slow_list(app, asked.under.as_deref(), None, asked.skip, limit).map_err(failed)
        }
        Tool::Duplicates => {
            let asked: Duplicates = arguments(input)?;
            if let Some(least) = asked.least_chance {
                chance(least)?;
            }
            let ready = app.ready(|_, _| {}).map_err(failed)?;
            let under = app.scope(&ready.state, asked.under.as_deref());
            // The list also reads pages and scripts.
            let under = &match (&under, &asked.under) {
                (Err(_), Some(written)) if asked.list => app.named(written).ok().filter(|path| crate::list::reads(app, path)).map_or(under, Ok),
                _ => under,
            }
            .map_err(Failure::Tool)?;
            if asked.list {
                let limit = match asked.limit {
                    Some(limit) => bounded(limit, crate::list::MOST)?,
                    None => crate::list::USUAL,
                };
                let mut out = crate::list::list(app, &ready, under, asked.skip, limit);
                out["searched"] = searched(&ready);
                if let Some(note) = app.narrowed(under, asked.under.as_deref()) {
                    out["note"] = note.into();
                }
                return Ok(out);
            }
            let limit = match asked.limit {
                Some(limit) => bounded(limit, 200)?,
                None => 20,
            };
            // One list, made once for every way of asking: the families asked for
            // with `--all`, the same places told once and a part marked. What is
            // shown without `--all` is filtered from it last, so the counts add
            // up and a family keeps its figure in both.
            let found = app.engine().copies(&ready.state, &ready.functions, true);
            let size = Size::of(&found);
            let mut found = tellable(app, &ready, found, under, true);
            found = once::all(found);
            // Two names for opposite operations say that the places do opposite
            // work: nothing is told of them, unless the code is the same.
            found.retain(|f| {
                matches!(f.level, Level::Exact | Level::Renamed)
                    || !(f.places.len() > 1 && sci_find::way::opposites(&f.places[0].name, &f.places[1].name))
            });
            // A few statements that all differ are alike in their shape alone.
            let few = |f: &Family| f.statements <= 3 && matches!(f.level, Level::Shape | Level::Gapped);
            found.retain(|f| !few(f) || explain::shares(f));
            // Asked for all: a pair where most statements differ is not told.
            if asked.all {
                found.retain(explain::alike);
            }
            // One unit for every footer: what no other family holds.
            let every = holders(&found).iter().filter(|h| h.is_none()).count();
            let chosen = match asked.name.as_deref().map(|n| n.split_once('=')) {
                Some(None) => return Err(Failure::Invocation("name is <id>=<name>, with the id given in `choose`".into())),
                Some(chosen) => chosen,
                None => None,
            };
            let project = (asked.correct || chosen.is_some()).then(|| sci_fix::Project::new(app.engine(), &ready.state));
            if let (Some((id, _)), Some(project)) = (chosen, &project) {
                // Told together with others, it has another id than alone: both are good.
                if !found.iter().any(|f| project.id(f) == id) {
                    found.retain(Family::likely);
                    found = once::once(found);
                }
                found.retain(|f| project.id(f) == id);
                if found.is_empty() {
                    return Err(Failure::Tool(format!("no family has the id {id}: its code has changed, ask again")));
                }
            }
            // A part is told with the family that holds it, not by itself: held
            // is set where a likely holder stands, and a likely part with none
            // standing is itself the finding. A file, class or module does not
            // say which of its functions are copies, so it holds no part.
            let signatures: Vec<Vec<(String, u32, u32)>> = found
                .iter()
                .map(|f| {
                    let mut places: Vec<_> = f.places.iter().map(|p| (p.path.clone(), p.lines.0, p.lines.1)).collect();
                    places.sort();
                    places
                })
                .collect();
            let held: Vec<bool> = found
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    f.part
                        && found.iter().enumerate().any(|(j, g)| {
                            !g.part && !matches!(g.level, Level::Class | Level::Module) && g.likely() && signatures[j].len() == signatures[i].len() && signatures[j].iter().zip(&signatures[i]).all(|(a, b)| a.0 == b.0 && a.1 <= b.1 && b.2 <= a.2)
                        })
                })
                .collect();
            let mut at = 0;
            found.retain(|f| match asked.least_chance {
                Some(least) => measured::family(f, size).map_or(f.chance, |r| f32::from(r.worth) / 100.0) >= least && (asked.all || f.rank.merges()),
                None if chosen.is_some() => true,
                None => {
                    let keep = asked.all || (f.likely() && !held[at]);
                    at += 1;
                    keep
                }
            });
            // The first are read, and the others believed or not after them: the
            // surest first, the most code to remove between equals.
            found.sort_by(|a, b| b.chance.total_cmp(&a.chance));
            // A part names the entry that holds it, wherever it stands.
            let mut part_ofs: Vec<Option<(String, (u32, u32), String)>> = holders(&found)
                .into_iter()
                .map(|held| {
                    let p = found[held?].places.first()?;
                    // The top of a file holds it, and has no name: its file name is not one.
                    Some((p.path.clone(), p.lines, if p.path.rsplit('/').next() == Some(p.name.as_str()) { String::new() } else { p.name.clone() }))
                })
                .collect();
            // A part shown by `--all` saves nothing of its own: what holds it
            // saves the same statements. One that nothing shown holds is the finding.
            let counted = || found.iter().zip(&part_ofs).filter(|(_, held)| held.is_none()).map(|(f, _)| f.saved);
            let (total, saved) = (counted().count(), counted().sum::<u32>());
            let left_out = every.saturating_sub(total);
            found.truncate(limit);
            part_ofs.truncate(limit);
            app.engine().prove(&mut found);
            let mut marks = explain::Marks::new(app.engine().root());
            let shown = found.iter().zip(&part_ofs).map(|(f, part_of)| {
                let mut out = family(f, size, part_of.as_ref(), &mut marks);
                if let Some(project) = &project {
                    crate::fix::said(project, f, None, chosen.map(|c| c.1), &mut out);
                    if let Some((_, name)) = chosen {
                        crate::fix::compiled(app, project, f, name, &mut out);
                    }
                }
                out
            });
            let shown: Vec<Value> = shown.collect();
            let data = crate::rules::data(app, &ready.state, &found, under, asked.least_chance, asked.all);
            let (data_total, data_left) = (data.total, data.left_out);
            let mut out = json!({
                "families": shown,
                "data": data.told.iter().take(limit).map(crate::rules::said).collect::<Vec<_>>(),
                "data_total": data_total,
                "data_left_out": data_left,
                "total": total,
                "left_out": left_out,
                "saved": saved,
                "searched": searched(&ready),
            });
            if let Some(note) = app.narrowed(under, asked.under.as_deref()) {
                out["note"] = note.into();
            }
            let aside = ready.state.skipped.iter().filter(|(why, _)| matches!(why, Skipped::Vendored | Skipped::Generated));
            let aside = aside.map(|(why, list)| (why.word().to_owned(), list.iter().filter(|p| sci_engine::files::below(p, under)).count().into()));
            let mut aside: serde_json::Map<String, Value> = aside.filter(|(_, n)| *n != 0).collect();
            let theirs = app.engine().theirs(&ready.state);
            let held = ready.state.files.iter().filter(|f| sci_engine::files::below(&f.path, under) && theirs.holds(&f.path)).count() as u64;
            if held > 0 {
                let word = Skipped::Vendored.word();
                let known = aside.get(word).and_then(Value::as_u64).unwrap_or(0);
                aside.insert(word.into(), (known + held).into());
            }
            if !aside.is_empty() {
                out["not_compared"] = aside.into();
            }
            Ok(out)
        }
    }
}

/// Callers named for one function; the count tells the rest.
const CALLERS: usize = 60;

/// Calls by the name asked for, that may go to any function of that name.
fn not_linked(app: &App, loose: &[Loose]) -> Value {
    let mut lines = Lines::new(app);
    let calls: Vec<Value> = loose.iter().take(CALLERS).map(|c| json!({"path": c.path, "line": lines.of(&c.path, c.at), "in": c.name})).collect();
    json!({
        "count": loose.len(),
        "calls": calls,
        "caution": "calls by this name whose target could not be found: read them before saying that nobody calls it",
    })
}

/// Calls of `word` inside the tags of templates of `lang`'s family, by
/// path and byte, read once per word.
fn template_sites(root: &std::path::Path, word: &str, lang: Lang, cache: &mut HashMap<(String, Lang), Vec<(String, u32)>>) -> Vec<(String, u32)> {
    cache
        .entry((word.to_owned(), lang.family()))
        .or_insert_with(|| {
            let mut out = Vec::new();
            for path in sci_engine::files::others(root, |p| sci_langs::page::template_lang(p).is_some_and(|l| l.family() == lang.family())) {
                let Ok(text) = sci_engine::files::text(&root.join(&path)) else { continue };
                for at in sci_langs::page::template_calls(&path, &text, word) {
                    out.push((path.clone(), at as u32));
                }
            }
            out.sort();
            out.dedup();
            out
        })
        .clone()
}

/// `TagTree` as a tag is written: `tag-tree`.
fn kebab_name(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() {
            if i > 0 && !out.ends_with('-') {
                out.push('-');
            }
            out.extend(c.to_lowercase());
        } else if c == '_' {
            out.push('-');
        } else {
            out.push(c);
        }
    }
    out
}

/// Module specifiers of a text, with the byte of the word that brings them.
fn specifiers(text: &str) -> Vec<(usize, String)> {
    let bytes = text.as_bytes();
    let whole = |at: usize, len: usize| (at == 0 || !(bytes[at - 1].is_ascii_alphanumeric() || matches!(bytes[at - 1], b'_' | b'$'))) && bytes.get(at + len).is_none_or(|b| !(b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'$')));
    let skip = |mut i: usize| {
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        i
    };
    let mut out = Vec::new();
    for kw in ["from", "import", "require"] {
        for (at, _) in text.match_indices(kw) {
            if !whole(at, kw.len()) {
                continue;
            }
            let mut i = skip(at + kw.len());
            if kw != "from" && bytes.get(i) == Some(&b'(') {
                i = skip(i + 1);
            }
            let Some(q) = bytes.get(i).filter(|b| matches!(**b, b'\'' | b'"')) else { continue };
            let start = i + 1;
            let Some(end) = bytes[start..].iter().position(|b| b == q).map(|n| start + n) else { continue };
            out.push((at, text[start..end].to_owned()));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Whether `spec`, written in `from`, resolves to `comp`.
fn resolves(from: &str, spec: &str, comp: &str) -> bool {
    let fits = |base: &str| base == comp || [".vue", ".svelte", ".astro"].iter().any(|e| format!("{base}{e}") == comp);
    let mut bases: Vec<String> = Vec::new();
    if spec.starts_with('.') {
        let mut parts: Vec<&str> = from.rsplit_once('/').map_or(Vec::new(), |(d, _)| d.split('/').filter(|s| !s.is_empty()).collect());
        for part in spec.split('/') {
            match part {
                "." | "" => {}
                ".." => drop(parts.pop()),
                part => parts.push(part),
            }
        }
        bases.push(parts.join("/"));
    } else if let Some(rest) = spec.strip_prefix("@/").or_else(|| spec.strip_prefix("~/")) {
        let mut dirs = vec![String::new(), "src/".to_owned()];
        let mut dir = from.rsplit_once('/').map_or("", |(d, _)| d);
        loop {
            if !dir.is_empty() {
                dirs.push(format!("{dir}/"));
                dirs.push(format!("{dir}/src/"));
            }
            let Some((up, _)) = dir.rsplit_once('/') else { break };
            dir = up;
        }
        bases.extend(dirs.into_iter().map(|d| format!("{d}{rest}")));
    } else {
        bases.push(spec.to_owned());
        bases.push(format!("src/{spec}"));
    }
    bases.iter().any(|b| fits(b))
}

/// The component file named `word`, and where the files that import it use
/// it: their import lines and their tags, twenty places at most.
fn component_uses(ready: &Ready, root: &std::path::Path, word: &str, lines: &mut Lines) -> Option<(String, Vec<Value>, usize)> {
    let is_component = |p: &str| p.rsplit('/').next().unwrap_or(p).rsplit_once('.').is_some_and(|(stem, e)| stem == word && matches!(e, "vue" | "svelte" | "astro"));
    let mut comps: Vec<String> = ready.state.files.iter().chain(&ready.state.calls_only).map(|f| f.path.clone()).filter(|p| is_component(p.as_str())).collect();
    comps.extend(sci_engine::files::others(root, is_component));
    comps.sort_unstable();
    comps.dedup();
    let comp = comps.into_iter().next()?;
    let mut paths: Vec<String> = ready.state.files.iter().chain(&ready.state.calls_only).map(|f| f.path.clone()).collect();
    paths.extend(sci_engine::files::others(root, |p| [".vue", ".svelte", ".astro", ".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs", ".html", ".htm"].iter().any(|e| p.ends_with(e))));
    paths.sort_unstable();
    paths.dedup();
    let kebab = kebab_name(word);
    let mut at_uses: Vec<(String, u32)> = Vec::new();
    for path in &paths {
        if path == &comp {
            continue;
        }
        let Ok(text) = sci_engine::files::text(&root.join(path)) else { continue };
        if !text.contains(word) {
            continue;
        }
        let mut ats: Vec<usize> = specifiers(&text).into_iter().filter(|(_, spec)| resolves(path, spec, &comp)).map(|(at, _)| at).collect();
        if ats.is_empty() {
            continue;
        }
        for tag in [format!("<{word}"), format!("<{kebab}")] {
            for (at, _) in text.match_indices(&tag) {
                let after = text[at + tag.len()..].chars().next();
                if after.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '$')) {
                    continue;
                }
                ats.push(at);
            }
        }
        ats.sort_unstable();
        ats.dedup();
        for at in ats {
            at_uses.push((path.clone(), lines.of(path, at as u32) as u32));
        }
    }
    at_uses.sort();
    let more = at_uses.len().saturating_sub(20);
    let uses: Vec<Value> = at_uses.into_iter().take(20).map(|(path, line)| json!({"path": path, "line": line, "in": ""})).collect();
    Some((comp, uses, more))
}

fn called(app: &App, found: &Called, loose: usize, root: &std::path::Path, listed: &HashSet<(String, u32)>, listed_key: &Vec<(String, u32)>, named: &mut HashMap<(String, String, Vec<(String, u32)>, bool), sci_dead::NamedList>, templates: &mut HashMap<(String, Lang), Vec<(String, u32)>>, lang: Option<Lang>) -> Value {
    let mut lines = Lines::new(app);
    let caller = |lines: &mut Lines, c: &Caller| {
        let mut out = json!({"path": c.path, "line": lines.of(&c.path, c.at), "in": c.name});
        if c.sure == Sure::Likely {
            out["sure"] = false.into();
        }
        out
    };
    let word = found.name.rsplit(['.', ':', '#', '\\', '/', '>']).next().unwrap_or(&found.name).trim_end_matches(['!', '?']).to_owned();
    // A call inside a template tag counts, unsure: its class is not read.
    let sites: Vec<(String, u32)> = match lang {
        Some(lang) => template_sites(root, &word, lang, templates)
            .into_iter()
            .filter(|(path, at)| !listed.contains(&(path.clone(), lines.of(path, *at) as u32)))
            .collect(),
        None => Vec::new(),
    };
    let mut callers: Vec<Value> = found.callers.iter().take(CALLERS).map(|c| caller(&mut lines, c)).collect();
    for (path, at) in &sites {
        callers.push(json!({"path": path, "line": lines.of(path, *at), "in": "", "sure": false}));
    }
    let total = found.callers.len() + sites.len();
    let through: Vec<Value> = found
        .through
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "count": t.callers.len(),
                "callers": t.callers.iter().take(CALLERS).map(|c| caller(&mut lines, c)).collect::<Vec<_>>(),
            })
        })
        .collect();
    let shown = match &found.made_by {
        Some(made_by) => format!("{} (made by {made_by}!)", found.name),
        None => found.name.clone(),
    };
    let mut out = json!({
        "path": found.path,
        "name": shown,
        "line": lines.of(&found.path, found.at),
        "count": total,
        "callers": callers,
        "calls": found.calls,
    });
    if !through.is_empty() {
        out["through"] = through.into();
    }
    if found.variants > 1 {
        out["variants"] = found.variants.into();
    }
    if loose > 0 {
        out["not_linked"] = loose.into();
    }
    let sure = found.callers.iter().filter(|c| c.sure == Sure::Exact).count();
    if sure < total || loose > 0 {
        out["sure"] = sure.into();
    }
    if let Some((path, at)) = &found.replaces {
        let line = lines.of(path, *at);
        out["replaces"] = json!({"path": path, "line": line});
    }
    // Where its name is given without a call, tell those places: with calls,
    // only code lines, the ones a registration hides in.
    let code_only = !found.callers.is_empty() || found.through.iter().any(|t| !t.callers.is_empty());
    let mut skip: HashSet<(String, u32)> = listed.clone();
    let mut key_lines: Vec<(String, u32)> = listed_key.clone();
    for (path, at) in &sites {
        let line = (path.clone(), lines.of(path, *at) as u32);
        skip.insert(line.clone());
        key_lines.push(line);
    }
    key_lines.sort();
    key_lines.dedup();
    let key = (word.clone(), found.name.clone(), key_lines, code_only);
    let list = named.entry(key).or_insert_with(|| sci_dead::named(root, &word, &found.name, &found.path, found.span, &skip, code_only, &[]).unwrap_or_default());
    if !list.places.is_empty() {
        out["named"] = list
            .places
            .iter()
            .map(|p| {
                let mut v = json!({"path": p.path, "line": p.line, "text": p.text});
                if !p.sure {
                    v["sure"] = false.into();
                }
                if p.made {
                    v["made"] = true.into();
                }
                v
            })
            .collect::<Vec<_>>()
            .into();
    }
    if list.more > 0 {
        out["named_more"] = list.more.into();
        if list.documents > 0 {
            out["named_documents"] = list.documents.into();
        }
    }
    out
}

/// Line of a byte, each file read once.
struct Lines<'a> {
    app: &'a App,
    texts: HashMap<String, String>,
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
            .or_insert_with(|| sci_engine::files::text(&root.join(path)).unwrap_or_default());
        let before = &text.as_bytes()[..text.len().min(at as usize)];
        before.iter().filter(|b| **b == b'\n').count() + 1
    }
}

/// Places named in one family; the count tells the rest.
const PLACES: usize = 12;

/// Two figures of 100: how many are true, and how many are worth following.
pub(crate) fn shares(out: &mut Value, share: Share) {
    out["true"] = percent(f32::from(share.holds) / 100.0);
    out["chance"] = percent(f32::from(share.worth) / 100.0);
}

/// For each family that is a part, the smallest other one whose places hold its own.
fn holders(found: &[Family]) -> Vec<Option<usize>> {
    let places: Vec<Vec<(&str, (u32, u32))>> = found
        .iter()
        .map(|f| {
            let mut places: Vec<_> = f.places.iter().map(|p| (p.path.as_str(), p.lines)).collect();
            places.sort_unstable();
            places
        })
        .collect();
    // Only those of the same first file, and of as many places, can hold it.
    let mut near = std::collections::HashMap::<(usize, Option<&str>), Vec<usize>>::new();
    for (i, p) in places.iter().enumerate() {
        near.entry((p.len(), p.first().map(|p| p.0))).or_default().push(i);
    }
    let size = |i: usize| places[i].iter().map(|(_, l)| l.1 - l.0 + 1).sum::<u32>();
    let holds = |j: usize, i: usize| places[j].iter().zip(&places[i]).all(|((gp, gl), (mp, ml))| gp == mp && gl.0 <= ml.0 && ml.1 <= gl.1);
    (0..found.len())
        .map(|i| {
            let like = &near[&(places[i].len(), places[i].first().map(|p| p.0))];
            found[i].part.then(|| like.iter().copied().filter(|j| *j != i && holds(*j, i)).min_by_key(|j| size(*j))).flatten()
        })
        .collect()
}

fn family(f: &Family, size: Size, part_of: Option<&(String, (u32, u32), String)>, marks: &mut explain::Marks) -> Value {
    let said = |list: &[Place]| -> Vec<Value> { list.iter().take(PLACES).map(|p| json!({"path": p.path, "name": p.name, "lines": [p.lines.0, p.lines.1]})).collect() };
    let mut out = json!({
        "kind": f.level,
        "rank": f.rank,
        "count": f.places.len(),
        "statements": f.statements,
        "saved": f.saved,
        "places": said(&f.places),
    });
    if let Some(share) = measured::family(f, size) {
        shares(&mut out, share);
    }
    if !f.also.is_empty() {
        out["also"] = said(&f.also).into();
    }
    if f.part {
        out["part"] = true.into();
        if let Some((path, lines, name)) = part_of {
            out["part_of"] = json!({"path": path, "name": name, "lines": [lines.0, lines.1]});
        }
    }
    if f.why.is_some() {
        let mut why = explain::family(f, true);
        if let Some(first) = f.places.first() {
            let own = marks.at(&first.path, first.lines.0, &first.name);
            if let Some(note) = f.places.iter().skip(1).find_map(|p| explain::runs_under(&own, &marks.at(&p.path, p.lines.0, &p.name))) {
                if why.is_empty() {
                    why = note;
                } else {
                    why = format!("{why}; {note}");
                }
            }
        }
        out["why"] = why.into();
        // The kind is what most of them are.
        if !explain::holds(f) {
            out["not_all"] = true.into();
        }
    }
    // The same job is said only of a pair that was run and agreed, or that the
    // learned chance already holds sure enough; otherwise they look alike.
    if matches!(f.level, Level::Job | Level::Class | Level::Module | Level::Block) {
        let agreed = match &f.verdict {
            Some(Verdict::Equal { .. } | Verdict::Same) => true,
            Some(Verdict::Mergeable { worlds, .. }) => *worlds > 0,
            _ => false,
        };
        if !agreed && f.chance < sci_engine::copies::LEAST {
            out["looks"] = true.into();
        }
    }
    out
}

pub(crate) struct Alert {
    /// Lines that would go, weighted by the chance.
    saved: f32,
    /// Of its first pair, as computed: it is not told.
    pub(crate) chance: f32,
    /// What was written is test code: it seldom calls the code it tests to do its own work.
    pub(crate) test: bool,
    pub(crate) json: Value,
}

/// One alert per family of copies, the most code to remove first.
pub(crate) fn alerts(app: &App, written: &[Written], least: f32) -> Vec<Alert> {
    type Place<'a> = (&'a str, &'a str, u32);
    let fresh = |p: &Place| written.iter().any(|w| (&*w.path, &*w.name, w.lines.0) == *p);
    let mut families: Vec<(Vec<Place>, usize, f32)> = Vec::new();
    for (i, w) in written.iter().enumerate() {
        let Some(best) = w.worth(least) else { continue };
        let chance = best.told.unwrap_or(0.0);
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
    let mut marks = explain::Marks::new(app.engine().root());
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
            let mut repeats = candidate(best);
            if let Some(why) = repeats["why"].as_str().map(str::to_owned) {
                let own = marks.at(&w.path, w.lines.0, &w.name);
                if let Some(note) = explain::runs_under(&own, &marks.at(&best.path, best.lines.0, &best.name)) {
                    repeats["why"] = format!("{why}; {note}").into();
                }
            }
            let mut json = json!({
                "path": w.path,
                "name": w.name,
                "lines": [w.lines.0, w.lines.1],
                "new": w.new,
                "repeats": repeats,
                "fix": fix(best, app.away(&w.path, &best.path, &best.name, best.lines, &app.lines_of(&w.path, w.lines, 30))),
            });
            if !also.is_empty() {
                json["also"] = also.into();
            }
            Alert {
                saved: lines * chance * (places.len() - 1) as f32,
                chance: best.told.unwrap_or(0.0),
                test: places.iter().filter(|p| fresh(p)).all(|p| sci_dup::is_test(p.0)),
                json,
            }
        })
        .collect();
    out.sort_by(|a, b| b.saved.total_cmp(&a.saved));
    out
}

/// Names used since `base` and nothing declares any more.
pub(crate) fn names_of(app: &App, base: &str) -> Vec<sci_dead::Lost> {
    let Ok(changed) = app.engine().changed_gone(base) else { return Vec::new() };
    sci_dead::lost(app.engine().root(), base, &changed)
}

/// The lost names in `out`, the first [`sci_dead::SHOWN`] and how many more.
pub(crate) fn put_names(out: &mut Value, list: &[sci_dead::Lost]) {
    if list.is_empty() {
        return;
    }
    let shown = &list[..list.len().min(sci_dead::SHOWN)];
    out["names"] = json!(shown);
    if list.len() > shown.len() {
        out["names_more"] = (list.len() - shown.len()).into();
    }
}

/// What `check` says of the functions written since `base`, from [`sci_engine::Engine::since`].
pub(crate) fn check(app: &App, ready: &Ready, base: &str, least: f32) -> std::io::Result<Value> {
    let checked = app.engine().check(&ready.state, &ready.functions, base, 3)?;
    let functions = checked.written.len();
    let mut alerts = alerts(app, &checked.written, least);
    let fresh: HashSet<(String, String, u32)> = checked.written.iter().map(|w| (w.path.clone(), w.name.clone(), w.lines.0)).collect();
    correct(app, ready, &mut alerts, &fresh);
    let (tests, code): (Vec<_>, Vec<_>) = alerts.into_iter().partition(|a| a.test);
    let shown = |list: Vec<Alert>| -> Vec<Value> { list.into_iter().map(|a| a.json).collect() };
    let unread: Vec<Value> = checked
        .unread
        .iter()
        .map(|(path, regions)| json!({"path": path, "regions": regions.len()}))
        .collect();
    let place = |path: &str, name: &str, line: u32| json!({"path": path, "name": name, "line": line});
    let small = checked.written.iter().filter_map(|w| Some((w, w.small(least)?))).filter(|(w, _)| !sci_dup::is_test(&w.path));
    let small: Vec<Value> = small
        .map(|(w, c)| {
            let mut one = place(&w.path, &w.name, w.lines.0);
            one["repeats"] = place(&c.path, &c.name, c.lines.0);
            one
        })
        .collect();
    let changed: HashSet<String> = app.engine().changed(base)?.into_iter().collect();
    let read: Vec<String> = ready.state.files.iter().map(|f| &f.path).filter(|p| changed.contains(*p)).cloned().collect();
    let mut out = json!({
        "alerts": shown(code),
        "tests": shown(tests),
        "small": small,
        "checked": {"files": checked.files, "functions": functions},
        "unread": unread,
    });
    let lost_names = names_of(app, base);
    put_names(&mut out, &lost_names);
    // A gone file was looked at, though it holds no function now.
    if !lost_names.is_empty() && out["checked"]["files"] == 0 {
        if let Ok(gone) = app.engine().changed_gone(base) {
            out["checked"]["files"] = gone.len().into();
        }
    }
    broken(app, base, &read, &mut out);
    if !checked.lost.is_empty() {
        out["not_compared"] = checked.lost.into();
    }
    // A server answers in time, with what it has read by then.
    if !ready.state.late.is_empty() {
        out["not_read_yet"] = ready.state.late.len().into();
    }
    Ok(out)
}

/// The files among `paths` that could be read whole at `base` and no longer can, with the line to look at.
/// Put in `out`, with how many their language had no time to answer for.
pub(crate) fn broken(app: &App, base: &str, paths: &[String], out: &mut Value) {
    let root = app.engine().root();
    // Nobody waits here as a write does; but this is for all the files together.
    let until = std::time::Instant::now() + 5 * crate::checker::MOST;
    let (mut told, mut unasked) = (Vec::new(), 0);
    for (path, b) in app.engine().broken_since(base, paths) {
        let Ok(text) = sci_engine::files::text(&root.join(&path)) else { continue };
        match crate::checker::told_by(root, &path, &text, until) {
            Some(true) => told.push(json!({"path": path, "line": b.line, "text": b.text, "removed": b.removed, "why": "this file could be read whole before the change and no longer can: a fault, or a form that sci does not know"})),
            Some(false) => {}
            None => unasked += 1,
        }
    }
    if !told.is_empty() {
        out["broken"] = told.into();
    }
    if unasked > 0 {
        out["unasked"] = unasked.into();
    }
}

/// Alerts given with their correction.
const CORRECTED: usize = 5;
/// Families of a project larger than this take longer than a check should.
const LARGE: usize = 100_000;

fn correct(app: &App, ready: &Ready, alerts: &mut [Alert], fresh: &HashSet<(String, String, u32)>) {
    if alerts.is_empty() || ready.functions.docs.len() > LARGE {
        return;
    }
    let families = app.engine().same_text(&ready.state, &ready.functions);
    let project = sci_fix::Project::new(app.engine(), &ready.state);
    for alert in alerts.iter_mut().take(CORRECTED) {
        let within = |of: &Value, p: &Place| of["path"] == *p.path && of["lines"][0].as_u64() <= Some(p.lines.0.into()) && of["lines"][1].as_u64() >= Some(p.lines.1.into());
        let holds = |f: &Family, of: &Value| f.places.iter().any(|p| within(of, p));
        let Some(family) = families.iter().find(|f| holds(f, &alert.json) && holds(f, &alert.json["repeats"])) else { continue };
        let written = (alert.json["path"].clone(), alert.json["name"].clone());
        let said = |into: &mut Value| crate::fix::said(&project, family, written.0.as_str().zip(written.1.as_str()), None, into);
        // Places that were there before the change: not the new one, not the one it repeats, not written by the change.
        let before: Vec<&Place> = family.places.iter().filter(|p| !within(&alert.json, p) && !within(&alert.json["repeats"], p) && !fresh.contains(&(p.path.clone(), p.name.clone(), p.lines.0))).collect();
        if before.is_empty() {
            let Some(fix) = said(&mut alert.json) else { continue };
            match crate::fix::advice(app, &fix, &alert.json) {
                Some(advice) => alert.json["fix"] = advice.into(),
                None => {
                    alert.json.as_object_mut().map(|a| a.remove("correction"));
                }
            }
            continue;
        }
        // The change is corrected, the places before it are not: the new one calls the one it repeats.
        let place = |p: &Place| Place { path: p.path.clone(), name: p.name.clone(), lines: p.lines, unit: p.unit, steps: p.steps };
        let (Some(old), Some(new)) = (family.places.iter().find(|p| within(&alert.json["repeats"], p)), family.places.iter().find(|p| within(&alert.json, p))) else { continue };
        let sub = Family { level: family.level, rank: family.rank, places: vec![place(old), place(new)], statements: family.statements, saved: family.statements, chance: family.chance, within: None, also: Vec::new(), part: false, told: true, verdict: None, why: None, others: Vec::new(), differ: None };
        // The one it repeats stays where it is, with its name: the new one calls it.
        let short = old.name.rsplit('.').next().unwrap_or("");
        let head = format!("{short} in {}", old.path);
        let kept = if old.unit == 0 || short.is_empty() || !old.path.rsplit('/').next().is_some_and(|f| f.contains('.')) { None } else { Some(head.as_str()) };
        let mut tried = json!({});
        let Some(fix) = crate::fix::said(&project, &sub, written.0.as_str().zip(written.1.as_str()), kept, &mut tried) else {
            for key in ["no_correction", "brief"] {
                if !tried[key].is_null() {
                    alert.json[key] = tried[key].take();
                }
            }
            continue;
        };
        // A correction that goes elsewhere, even to a new file, is not one of the change: no diff, the sentence stays.
        if !fix.edits.iter().all(|e| Some(e.path.as_str()) == alert.json["path"].as_str()) {
            continue;
        }
        alert.json["correction"] = tried["correction"].take();
        let names: Vec<String> = before.iter().map(|p| format!("{}:{} {}", p.path, p.lines.0, p.name)).collect();
        alert.json["correction"]["before"] = format!("also there before your change: {} (`sci fix` merges them)", names.join(", ")).into();
        match crate::fix::advice(app, &fix, &alert.json) {
            Some(advice) => alert.json["fix"] = advice.into(),
            None => {
                alert.json.as_object_mut().map(|a| a.remove("correction"));
            }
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
    let mut out = json!({"name": written(e), "signature": shown_signature(e), "about": crate::libraries::shown_about(&e.about), "chance": percent(f.chance)});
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
        "line": c.line,
        "lines": [c.lines.0, c.lines.1],
    });
    match (c.told, &c.compared) {
        (Some(chance), Some(compared)) => {
            // Said to be reused, it is as sure as the others of which that was said.
            if chance >= ALERT {
                shares(&mut out, measured::REUSE);
            } else {
                out["chance"] = percent(chance);
            }
            out["why"] = explain::evidence(&compared.diff, compared.verdict.as_ref()).into();
            let example = explain::example(compared.verdict.as_ref());
            if !example.is_empty() {
                out["example"] = example.into();
            }
        }
        _ => out["close"] = percent(c.close),
    }
    if c.tests_only {
        out["tests_only"] = true.into();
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

/// Whether an answer is told as one: below, it is only the closest.
fn sure(c: &Candidate) -> bool {
    c.told.map_or(c.close >= CLOSE, |chance| chance >= ALERT)
}

/// The classes of a tree, in the order they are written.
fn classes_of(tree: &Tree) -> Vec<NodeId> {
    (0..tree.nodes.len() as NodeId).filter(|id| tree.node(*id).kind == Kind::Class).collect()
}

/// The fields of a class: its written properties, and the parameters of its
/// primary constructor where that is how a record carries them, each with
/// the type as written, without spaces.
fn fields_of(tree: &Tree, source: &str, class: NodeId) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let written = |id: NodeId| -> String {
        let n = tree.node(id);
        source.get(n.start as usize..n.end as usize).unwrap_or("").chars().filter(|c| !c.is_whitespace()).collect()
    };
    let mut push = |name: &str, ty: &str| {
        if !name.is_empty() && !out.iter().any(|(n, _)| n == name) {
            out.push((name.to_owned(), ty.to_owned()));
        }
    };
    for p in tree.children(class).filter(|n| tree.node(*n).kind == Kind::Param) {
        let ty = tree.child(p, Role::Type).map_or_else(String::new, |t| written(t));
        push(tree.name(p), &ty);
    }
    let Some(body) = tree.child(class, Role::Body) else { return out };
    for child in tree.children(body) {
        match tree.node(child).kind {
            Kind::Let | Kind::Assign => {
                let ty = tree.child(child, Role::Type).map_or_else(String::new, |t| written(t));
                for target in tree.with_role(child, Role::Target).filter(|n| tree.node(*n).kind == Kind::Name) {
                    push(tree.name(target), &ty);
                }
            }
            Kind::Function if tree.node(child).is(flag::CONSTRUCTOR) => {
                for p in tree.with_role(child, Role::Param).filter(|n| tree.node(*n).kind == Kind::Param) {
                    let ty = tree.child(p, Role::Type).map_or_else(String::new, |t| written(t));
                    push(tree.name(p), &ty);
                }
            }
            Kind::Function if tree.node(class).op == sci_uast::Op::Interface => {
                let ty = tree.child(child, Role::Type).map_or_else(String::new, |t| written(t));
                push(tree.name(child), &ty);
            }
            _ => {}
        }
    }
    out
}

/// Fields in common: same name and type first, then same type and a word of
/// the name in common, or the same place.
fn common_fields(mine: &[(String, String)], theirs: &[(String, String)]) -> usize {
    let fits = |a: &str, b: &str| a.is_empty() || b.is_empty() || a == b;
    let mut used = vec![false; theirs.len()];
    let mut matched = vec![false; mine.len()];
    let mut common = 0;
    for (i, (name, ty)) in mine.iter().enumerate() {
        for (j, (other, oty)) in theirs.iter().enumerate() {
            if !used[j] && name == other && fits(ty, oty) {
                used[j] = true;
                matched[i] = true;
                common += 1;
                break;
            }
        }
    }
    let words = |name: &str| name.split(['_', '-']).map(str::to_lowercase).collect::<Vec<_>>();
    for (i, (name, ty)) in mine.iter().enumerate() {
        if matched[i] {
            continue;
        }
        for (j, (other, oty)) in theirs.iter().enumerate() {
            let shared = words(name).iter().any(|w| words(other).contains(w));
            if !used[j] && fits(ty, oty) && (shared || i == j) {
                used[j] = true;
                common += 1;
                break;
            }
        }
    }
    common
}

/// The line where a class is named, its decorator excluded.
fn name_line(text: &Text, class: NodeId) -> u32 {
    let node = text.tree.node(class);
    let (start, end) = (node.start as usize, (node.end as usize).min(text.source.len()));
    let name = text.tree.name(class);
    let before = text.source.get(..start.min(text.source.len())).unwrap_or("");
    let mut line = before.bytes().filter(|b| *b == b'\n').count() as u32 + 1;
    for text_line in text.source.get(start..end).unwrap_or("").lines() {
        if text_line.contains(name) {
            return line;
        }
        line += 1;
    }
    line
}

/// A draft that holds only a class of data: the closest class of the project
/// by the names and types of its fields, at least three fields and four in
/// five in common, told as it looks.
fn class_like(app: &App, ready: &Ready, draft: &Text) -> Option<String> {
    let tree = &draft.tree;
    if tree.functions().any(|f| !tree.node(f).is(flag::CONSTRUCTOR) && tree.child(f, Role::Body).is_some()) {
        return None;
    }
    let mut best: Option<((usize, usize), String)> = None;
    for class in classes_of(tree) {
        let mine = fields_of(tree, &draft.source, class);
        if mine.len() < 3 {
            continue;
        }
        let draft_name = tree.name(class).to_owned();
        for (path, outline) in &ready.functions.files {
            if outline.lang != tree.lang {
                continue;
            }
            let Some(text) = Text::open(app.engine().root(), path) else { continue };
            for other in classes_of(&text.tree) {
                let theirs = fields_of(&text.tree, &text.source, other);
                if theirs.len() < 3 {
                    continue;
                }
                let common = common_fields(&mine, &theirs);
                let most = mine.len().max(theirs.len());
                if common < 3 || common * 100 < 80 * most {
                    continue;
                }
                let score = (common * 100 / most, common);
                if best.as_ref().is_none_or(|(s, _)| score > *s) {
                    let sentence = format!("{draft_name} looks like {} in {path}:{}: the same {common} fields", text.tree.name(other), name_line(&text, other));
                    best = Some((score, sentence));
                }
            }
        }
    }
    best.map(|(_, sentence)| sentence)
}

fn advice(found: &[Candidate], known: &[Found], _namesake: bool, kept: Option<explain::Away>, for_tests: bool) -> String {
    let best = found.first();
    // The same, apart from an order the draft leaves to chance.
    if let Some(best) = best.filter(|b| b.ran.is_some() && (for_tests || !b.tests_only)) {
        let order = best.compared.as_ref().and_then(|c| c.verdict.as_ref()).is_some_and(|v| matches!(v, Verdict::Equal { assuming, .. } if assuming.iter().any(|s| s == "the order of the results does not matter")));
        if order && kept.is_none() && best.holder.is_none() {
            let all = best.ran.map_or(0, |(_, all)| all);
            return format!("`{}` in {}:{} gave the same results, apart from the order, which your draft leaves to chance, in all the {all} situations tried: call it, if that is the whole job.", best.name, best.path, best.line);
        }
    }
    // What was tried and found different is said even of a function of the tests.
    if let Some(best) = best.filter(|b| !for_tests && b.tests_only && b.rewritten() && differs(b)) {
        return fix(best, kept);
    }
    if let Some(best) = best.filter(|b| sure(b) && (for_tests || !b.tests_only)) {
        return match best.told {
            // A sentence says what is wanted, not how: nothing was compared.
            None => format!("The closest is {} in {}: read it before writing.", match &best.holder { Some(holder) => format!("the function inside `{holder}`"), None => format!("`{}`", best.name) }, best.path),
            Some(_) => fix(best, kept),
        };
    }
    if let Some((best, (_, all))) = best.filter(|b| for_tests || !b.tests_only).and_then(|b| Some((b, b.ran.filter(|_| b.proven)?))) {
        if kept.is_some() || best.holder.is_some() {
            return fix(best, kept);
        }
        return format!("`{}` in {}:{} gave the same results in all the {all} situations tried: call it, if that is the whole job.", best.name, best.path, best.line);
    }
    // No one is sure: no one function is put forward. Up to three are
    // named, in the order they were found.
    let closest = |found: &[Candidate]| {
        if found.is_empty() {
            return String::new();
        }
        let mut named = HashSet::new();
        let places: Vec<String> = found.iter().filter(|c| named.insert((&c.path, &c.name))).take(3).map(|c| match &c.holder {
            Some(holder) => format!("the function inside `{holder}` in {}:{}{}", c.path, c.line, if c.tests_only && !for_tests { " (tests only)" } else { "" }),
            None => format!("`{}` in {}:{}{}", c.name, c.path, c.line, if c.tests_only && !for_tests { " (tests only)" } else { "" }),
        }).collect();
        format!(" The closest, to open before you write it again: {}.", places.join(", "))
    };
    // A library with a higher figure than the project, or half or more, is
    // said before the closest of the project, in the same line.
    let figure = best.map_or(0.0, |b| b.told.unwrap_or(b.close));
    let top = known.iter().max_by(|a, b| a.chance.total_cmp(&b.chance));
    let first = top.filter(|f| f.chance >= 0.5 || best.is_some() && f.chance > figure);
    let library_first = first.map(|f| format!(" Of the libraries, `{}` may do this ({} %).", written(&f.entry), (f.chance * 100.0).round()));
    let library = if first.is_some() { None } else { known.iter().find(|f| f.chance >= LIBRARY.1).map(|f| format!(" Of the libraries, `{}` may.", written(&f.entry))) };
    let opening = if found.is_empty() { "Nothing here looks like this." } else { "sci is not sure of any of these." };
    opening.to_owned() + &library_first.unwrap_or_default() + &closest(found) + &library.unwrap_or_default()
}

/// Whether what was tried gave other results in most situations, or results of another kind.
fn differs(best: &Candidate) -> bool {
    let verdict = best.compared.as_ref().and_then(|c| c.verdict.as_ref());
    best.other_work() || matches!(verdict, Some(Verdict::Different { left, right, .. }) if other_kind(left, right) && !explain::letters(left, right))
}

/// The name to put in a sentence: its own, or the function inside what holds it.
fn shown(best: &Candidate) -> String {
    match &best.holder {
        Some(holder) => format!("the function inside `{holder}`"),
        None => best.name.clone(),
    }
}

/// `kept`: why it cannot be called from there as it stands.
fn fix(best: &Candidate, kept: Option<explain::Away>) -> String {
    let verdict = best.compared.as_ref().and_then(|c| c.verdict.as_ref());
    let name = shown(best);
    // What was tried and found different is said first, whatever keeps it
    // from being called as it stands.
    if best.rewritten() && differs(best) && !matches!(verdict, Some(Verdict::Equal { .. } | Verdict::Same | Verdict::Mergeable { .. })) {
        let seen = best.ran.map_or_else(String::new, |(same, all)| match same {
            0 => format!(" in all the {all} situations tried"),
            _ => format!(" in {} of the {all} situations tried", all - same),
        });
        let example = explain::example(verdict);
        let example = if example.is_empty() { String::new() } else { format!(" ({example})") };
        return format!("Read {name} in {}: it looks like this, and gave other results{seen}{example}. Do not call it as it is; extend it only if both have one job.", best.path);
    }
    let word = match kept {
        Some(explain::Away::Word(w)) => Some(w),
        _ => None,
    };
    if let Some(why) = word.filter(|w| matches!(*w, "inside its component" | "inside its page")) {
        let name = best.name.rsplit(['.', ':']).next().unwrap_or(&best.name);
        return format!("`{name}` stays {why}: move it to a module that both import.");
    }
    if let Some(explain::Away::KeepNew { named }) = kept {
        return format!("keep the new one and call it from {name} in {}{}", best.path, if named { "; make it `public`" } else { "" });
    }
    if let Some(explain::Away::Apart) = kept {
        return format!("`{name}` in {}: they are in modules that do not see each other: move it to one that both use.", best.path);
    }
    if let Some(why) = word {
        return format!("{name} is {why} in {}: move it where both can call it, then keep that one.", best.path);
    }
    match verdict {
        Some(Verdict::Equal { .. } | Verdict::Same) => {
            let apart = best.compared.as_ref().map_or(0, |c| explain::counted(&c.diff));
            match verdict {
                // The same results, but a statement differs: read it first.
                Some(Verdict::Equal { worlds, .. }) if apart > 0 => {
                    format!("Read {name} in {} first: it gave the same results in {worlds} situations; {apart} statement{} differ{}", best.path, if apart == 1 { "" } else { "s" }, if apart == 1 { "s" } else { "" })
                }
                _ if best.holder.is_some() => format!("Read {name} in {}: give it a name of its own before you call it.", best.path),
                _ => format!("Call {name} from {} instead.", best.path),
            }
        }
        Some(Verdict::Mergeable { .. }) if best.holder.is_some() => format!("Read {name} in {}: give it a name of its own, and the parameters that differ, before you call it.", best.path),
        Some(Verdict::Mergeable { .. }) => format!("Give {name} in {} the parameters that differ, and call it.", best.path),
        _ if best.rewritten() && best.holder.is_some() => format!("Read {name} in {}: written otherwise, it may do this job. Extend it only if both have one job.", best.path),
        Some(Verdict::Different { left, right, .. }) if best.rewritten() && !explain::example(verdict).is_empty() && !explain::letters(left, right) => {
            format!("Read {name} in {}: written otherwise, it may do this job, but not every result is the same. Extend it, or call it if that difference does not matter.", best.path)
        }
        _ if best.rewritten() => format!("Read {name} in {}: written otherwise, it may do this job. Call it, or extend it.", best.path),
        _ => format!("Reuse {name} from {}: extend it, or move the common part into one helper.", best.path),
    }
}

/// Whether two results are not of one kind, as `3` and `["a"]`: the two functions have different jobs.
fn other_kind(left: &str, right: &str) -> bool {
    let kind = |said: &str| {
        let value = said.strip_prefix("returns ").unwrap_or(said);
        match value.chars().next()? {
            '[' => Some('['),
            '{' => Some('{'),
            '"' | '\'' => Some('"'),
            '-' | '0'..='9' => Some('0'),
            _ if matches!(value, "true" | "false" | "True" | "False") => Some('b'),
            _ => None,
        }
    };
    kind(left).zip(kind(right)).is_some_and(|(a, b)| a != b)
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
    if let Some(other) = ready.state.unread() {
        out["not_read"] = other.into();
    }
    let pages = ready.state.pages();
    if pages > 0 {
        out["scripts_only"] = pages.into();
    }
    if !holes.is_empty() {
        out["unreadable"] = json!({"count": holes.len(), "first": holes.iter().take(5).collect::<Vec<_>>()});
    }
    // What was left out on purpose, in the words of `duplicates`.
    let mut aside: Vec<Value> = Vec::new();
    for (why, paths) in ready.state.skipped.iter().filter(|(w, p)| matches!(w, Skipped::Vendored | Skipped::Generated) && !p.is_empty()) {
        let mut item = json!({"count": paths.len(), "what": why.word()});
        if *why == Skipped::Vendored {
            let folders: std::collections::BTreeSet<String> = paths.iter().filter_map(|p| sci_engine::files::vendored_folder(p)).collect();
            if !folders.is_empty() {
                let folders: Vec<&str> = folders.iter().map(String::as_str).collect();
                item["folder"] = folders.join(", ").into();
            }
        }
        aside.push(item);
    }
    if !ready.state.other.is_empty() {
        let mut langs: Vec<(&str, usize)> = ready.state.other.iter().map(|(l, n)| (l.as_str(), *n)).collect();
        langs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let count: usize = langs.iter().map(|(_, n)| n).sum();
        aside.push(json!({"count": count, "langs": langs.into_iter().map(|(l, _)| l).collect::<Vec<_>>() }));
    }
    if !aside.is_empty() {
        out["not_searched"] = aside.into();
    }
    out
}
