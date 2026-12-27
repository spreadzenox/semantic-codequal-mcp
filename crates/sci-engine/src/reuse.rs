//! What already exists: for a draft, and for a change.
use crate::helpers::{Ask, Helper};
use crate::pair::{self, Compared, Side, Text};
use crate::record::Function;
use crate::{files, Engine, Functions, Near, Question, State};
use sci_find::terms::{self, Terms};
use sci_find::Doc;
use sci_meaning::Told;
use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, OnceLock};

/// Candidates read and compared for each function asked about.
const READ: usize = 12;

/// Functions that may help, for each one written.
const HELPERS: usize = 5;

/// Functions of one change searched by their meaning too.
const DEEP: usize = 60;

/// The same code of `WHOLE` lines at least, announced within `COPIED`, was worth calling or
/// sharing 52 times in 100 (127 pairs of `dev`): the end of that range is announced. Below
/// `COPIED`, 26 in 100, but for small projects: every word is rare there and the models,
/// learnt on larger ones, say too little.
pub const WHOLE: u32 = 7;
/// Functions of a project that is small in this sense.
pub const SMALL: usize = 200;
pub const COPIED: (f32, f32) = (0.2, 0.5);
/// What is announced at most for `encode` against `decode`: of 46 such pairs of real commits, 5 in
/// 100 were worth sharing, where the models said 26.
const INVERSE: f32 = 0.05;
/// Pairs less likely than this are shown without being executed.
const EXECUTED: f32 = 0.4;
/// Two functions of other names that did the same in `share` of the situations tried, ended in two
/// ways at least: 51 in 100 were worth calling or sharing (40 pairs of `dev`, 37 to 67), 44 in 100
/// (32 pairs, 27 to 64) in the repositories that played no part in the choice of "other names". That
/// is announced when the models say less. It adds 5 useful alerts in 100, not the 25 asked beforehand:
/// kept for small helpers written again, which the models hardly know.
const ALIKE: (f32, f32) = (0.95, 0.45);
/// Situations tried, those that count at least, and those that may tell them apart.
const TRIED: (u32, u32, u32) = (60, 15, 3);
/// Of the interpreter, for one pair: no other world is begun once they are spent.
const STEPS: u64 = 100_000;
/// Candidates tried, the closest ones: `check` tells the first, and each costs.
const NEAREST: f32 = 4.0;

/// The trees say less than this: not worth reading. Of 370 pairs of `dev` announced above `SURE`
/// once both functions were read, 3 were under it.
const READABLE: f32 = 0.25;
/// Candidates of a draft whose two functions are read together, the first ones.
const BOTH: usize = 5;
/// Bytes of code read so for one change, the likeliest pairs first: about a second. Half of the
/// changes of 60 functions need a third of it, one in five more than all.
const BATCH: usize = 16_000;
/// Of one pair: the reader stops there.
const LONGEST: usize = 1_800;

/// From here on the chance orders the candidates.
pub const SURE: f32 = 0.5;

/// An existing function, compared with the one asked about.
pub struct Candidate {
    pub path: String,
    pub name: String,
    pub lines: (u32, u32),
    /// Share of what the draft says that this function says too.
    pub close: f32,
    /// Where else the same code is: `(path, line)`.
    pub copies: Vec<(String, u32)>,
    /// How often the new function should call this one, or share one body with
    /// it, instead of being written twice: what is told. `None`: the draft is
    /// only words.
    pub told: Option<f32>,
    /// How often such a pair is worth merging, among pairs drawn evenly: with
    /// `again`, it puts the candidates in order and is told to nobody.
    pub chance: Option<f32>,
    /// How often such a function does the job of the draft, however it is
    /// written. `None`: not asked, or the draft is only words.
    pub again: Option<f32>,
    pub compared: Option<Compared>,
    /// What reading both functions needs, when it may change `told`.
    unread: Option<Unread>,
}

/// A pair worth reading.
struct Unread {
    doc: Doc,
    /// Those of the pair, `again`, and its place among the candidates.
    numbers: Vec<f32>,
    /// What `KNOWN` says of them.
    known: f32,
    /// Seen to do the same when executed.
    same: bool,
    bytes: usize,
}

impl Candidate {
    /// The better of the two reasons to reuse it.
    pub fn likely(&self) -> Option<f32> {
        self.chance.map(|c| c.max(self.again.unwrap_or(0.0)))
    }

    /// Whether only its job is the same, not its text.
    pub fn rewritten(&self) -> bool {
        self.again > self.chance
    }
}

/// A function a change adds or rewrites, and what it repeats.
pub struct Written {
    pub path: String,
    pub name: String,
    pub lines: (u32, u32),
    /// Nothing of that name was there before.
    pub new: bool,
    pub candidates: Vec<Candidate>,
    /// What may do a part of it; only for text not written yet.
    pub helpers: Vec<Helper>,
}

#[derive(Default)]
pub struct Checked {
    pub written: Vec<Written>,
    /// Changed files that could not be read, or read in part: `(path, regions)`.
    pub unread: Vec<(String, Vec<(u32, u32)>)>,
    pub files: usize,
}

/// `None` inside: a file that could not be read.
type Shared = Arc<OnceLock<Option<Text>>>;

/// A file as it was and as it is, or is about to be.
struct Change {
    path: String,
    text: Shared,
    now: Vec<(Function, Terms)>,
    before: Vec<(Function, Terms)>,
}

/// The functions of a text, with what each says.
fn functions_of(path: &str, text: &[u8]) -> Option<Vec<(Function, Terms)>> {
    let record = crate::safely(|| crate::record::compute(path, &String::from_utf8_lossy(text), ""))??;
    Some(record.functions.into_iter().zip(record.terms).collect())
}

/// Files read once however many candidates they hold.
struct Reader<'a> {
    engine: &'a Engine,
    texts: Mutex<HashMap<String, Shared>>,
    /// Whether likely pairs are executed: it explains a pair, and changes no chance.
    runs: bool,
}

/// Whether both did the same in nearly all of the situations tried, and not always the one thing.
fn alike(a: &Side, b: &Side) -> bool {
    let budget = sci_run::Budget { worlds: TRIED.0, total: STEPS, ..Default::default() };
    let x = sci_run::alike((&a.text.tree, a.node), (&b.text.tree, b.node), &budget, TRIED.2);
    let all = x.same + x.differ + x.lonely;
    all >= TRIED.1 && x.outcomes >= 2 && x.same as f32 >= ALIKE.0 * all as f32
}

/// The lines that hold a function, as the reader learnt them.
fn lines(source: &str, start: usize, end: usize) -> &str {
    let from = source[..start].rfind('\n').map_or(0, |i| i + 1);
    &source[from..source[end..].find('\n').map_or(source.len(), |i| end + i)]
}

fn places(functions: &Functions, docs: &[sci_find::Doc]) -> Vec<(String, u32)> {
    let place = |doc: &sci_find::Doc| {
        let (path, _, function) = functions.get(*doc);
        (path.to_owned(), function.start_line)
    };
    docs.iter().map(place).collect()
}

impl<'a> Reader<'a> {
    fn new(engine: &'a Engine) -> Self {
        Self {
            engine,
            texts: Mutex::default(),
            runs: true,
        }
    }

    /// Read by the first who asks; the others wait for it.
    fn load(&self, path: &str) -> Shared {
        let mut texts = self.texts.lock().unwrap_or_else(|e| e.into_inner());
        let text = texts.entry(path.to_owned()).or_default().clone();
        drop(texts);
        text.get_or_init(|| Text::open(self.engine.root(), path));
        text
    }

    /// The existing functions closest to `side`, best first.
    fn compare(
        &self,
        functions: &Functions,
        side: &Side,
        limit: usize,
        meaning: bool,
        keep: impl Fn(&str, &Function, Doc) -> bool,
    ) -> Vec<Candidate> {
        let lang = side.text.tree.lang;
        let own = functions.index.most(&side.terms).max(f32::MIN_POSITIVE);
        let keep = |doc| {
            let (path, outline, function) = functions.get(doc);
            outline.lang.family() == lang.family() && keep(path, function, doc)
        };
        let near = if meaning {
            let node = side.text.tree.node(side.node);
            let code = &side.text.source[node.start as usize..node.end as usize];
            let asked = Question {
                terms: &side.terms,
                text: code,
                is_code: true,
                for_tests: sci_dup::is_test(&side.text.path),
            };
            self.engine.near(functions, &asked, READ.max(limit), keep)
        } else {
            let near = functions.index.search(&side.terms, READ.max(limit), keep);
            let one = |(doc, score): (sci_find::Doc, f32)| Near {
                doc,
                score: (score / own).min(1.0),
                copies: Vec::new(),
            };
            near.into_iter().map(one).collect()
        };
        // The draft as the model learnt it: meant for no file in particular.
        let nowhere = format!("draft.{}", side.text.path.rsplit('.').next().unwrap_or(""));
        let ask = Ask { side: Some(side), path: &nowhere, request: "" };
        let same = |doc: Doc| functions.get(doc).1.lang.family() == lang.family();
        let help: HashMap<Doc, _> = if meaning { self.engine.helpers(functions, &ask, same).into_iter().collect() } else { HashMap::new() };
        // What sets one apart from the other candidates.
        let place = |near_: &Near| {
            let others = || near.iter().filter(|n| n.doc != near_.doc).map(|n| n.score);
            [near_.score, near_.score - others().fold(0.0, f32::max), others().filter(|s| *s > near_.score).count() as f32]
        };
        let again = |near: &Near, pair: &[f32]| {
            let help = help.get(&near.doc).unwrap_or(&[-1.0; crate::helpers::NAMES.len()]);
            crate::model::REWRITE.chance(&[pair, help, &place(near)].concat())
        };
        let told = |near: &Near, pair: &[f32], again: Option<f32>| match again {
            Some(again) => crate::model::REUSE.chance(&[pair, &[again], &place(near)].concat()),
            None => crate::model::CHANCE.chance(pair),
        };
        // Reading and running a dozen functions is most of what an answer takes.
        let mut out = crate::parallel(&near, |near| {
            let (path, _, function) = functions.get(near.doc);
            let text = self.load(path);
            let other = text.get().and_then(|t| t.as_ref()?.function(function.start, function.end));
            let mut rewritten = None;
            let mut compared = other.map(|other| {
                let mut c = pair::compare(side, &other, &functions.index);
                rewritten = meaning.then(|| again(near, &c.features));
                if self.runs && crate::model::PAIR.chance(&c.features).max(rewritten.unwrap_or(0.0)) >= EXECUTED {
                    c.verdict = Some(pair::execute(side, &other, &sci_run::Budget { values: true, ..Default::default() }));
                }
                c
            });
            let mut same_work = false;
            let inverse = sci_find::way::inverse(side.name(), &function.name);
            let mut chance_told = compared.as_ref().map(|c| {
                let chance = told(near, &c.features, rewritten);
                let whole = c.diff.same() && function.end_line - function.start_line + 1 >= WHOLE;
                let least = if functions.docs.len() < SMALL { 0.0 } else { COPIED.0 };
                let chance = if whole && (least..COPIED.1).contains(&chance) { COPIED.1 } else { chance };
                if inverse { chance.min(INVERSE) } else { chance }
            });
            // Never for the hook: the writer waits. Nor for a large change: 60 functions, `NEAREST`
            // candidates each and `STEPS` a pair are about the most a `check` adds.
            let eligible = self.runs && meaning && place(near)[2] < NEAREST && !inverse && chance_told.is_some_and(|t| t < ALIKE.1) && compared.as_ref().is_some_and(|c| c.may_be_alike());
            if let (true, Some(c), Some(other)) = (eligible, compared.as_mut(), text.get().and_then(|t| t.as_ref()?.function(function.start, function.end))) {
                if alike(side, &other) {
                    chance_told = Some(ALIKE.1);
                    same_work = true;
                    // What was seen of it is said.
                    if c.verdict.is_none() {
                        c.verdict = Some(pair::execute(side, &other, &sci_run::Budget { values: true, ..Default::default() }));
                    }
                }
            }
            // A copy in a small project is told as `COPIED` says: nothing better is known there.
            let settled = !self.runs || inverse || functions.docs.len() < SMALL && chance_told == Some(COPIED.1);
            let numbers = compared.as_ref().zip(rewritten).filter(|_| !settled).map(|(c, again)| [&c.features[..], &[again], &place(near)].concat());
            let unread = numbers.and_then(|numbers| {
                let known = crate::model::KNOWN.chance(&numbers);
                let bytes = (node_len(side) + (function.end - function.start) as usize).min(LONGEST);
                (known >= READABLE && !crate::model::rewritten(&numbers, known)).then_some(Unread { doc: near.doc, numbers, known, same: same_work, bytes })
            });
            let candidate = Candidate {
                path: path.to_owned(),
                name: function.name.clone(),
                lines: (function.start_line, function.end_line),
                close: near.score,
                copies: places(functions, &near.copies),
                told: chance_told,
                chance: compared
                    .as_ref()
                    .map(|c| crate::model::PAIR.chance(&c.features)),
                again: rewritten,
                compared,
                unread,
            };
            (candidate, same_work)
        });
        // Sure pairs first: below that the search orders them as well.
        let sure = |c: &Candidate| c.likely().filter(|p| *p >= SURE).unwrap_or(0.0);
        out.sort_by(|(a, _), (b, _)| {
            let chance = sure(b).total_cmp(&sure(a));
            chance.then(b.close.total_cmp(&a.close))
        });
        // `check` tells the first one: what was seen to do the same comes before what is less likely.
        if let Some(i) = out.iter().position(|(_, same)| *same).filter(|_| out[0].0.told < Some(ALIKE.1)) {
            let one = out.remove(i);
            out.insert(0, one);
        }
        let mut out: Vec<Candidate> = out.into_iter().map(|(c, _)| c).collect();
        out.truncate(limit);
        out
    }

    /// What is told of a pair once both functions are read, one beside the other.
    fn both(&self, functions: &Functions, side: &Side, c: &Candidate) -> Option<f32> {
        let pair = c.unread.as_ref()?;
        let (path, _, function) = functions.get(pair.doc);
        let text = self.load(path);
        let text = text.get()?.as_ref()?;
        let own = side.text.tree.node(side.node);
        let new = Told { path: &side.text.path, name: side.name(), code: lines(&side.text.source, own.start as usize, own.end as usize) };
        let old = Told { path, name: &c.name, code: lines(&text.source, function.start as usize, function.end as usize) };
        let told = crate::model::announced(sci_meaning::both(new, old, &pair.numbers, pair.known), pair.known);
        if told >= ALIKE.1 {
            return Some(told);
        }
        // The trees said enough for it not to be tried; the reader does not.
        let near = pair.numbers.last().is_some_and(|before| *before < NEAREST);
        let untried = near && c.told >= Some(ALIKE.1) && c.compared.as_ref().is_some_and(|c| c.may_be_alike());
        let same = pair.same || untried && text.function(function.start, function.end).is_some_and(|other| alike(side, &other));
        Some(if same { ALIKE.1 } else { told })
    }
}

fn node_len(side: &Side) -> usize {
    let node = side.text.tree.node(side.node);
    (node.end - node.start) as usize
}

impl Engine {
    /// Existing functions that do what `draft` does. `path` gives its language
    /// and need not exist. A draft that holds no function is read as words.
    pub fn find(
        &self,
        functions: &Functions,
        path: &str,
        draft: &str,
        limit: usize,
    ) -> Vec<Candidate> {
        let text = Text::draft(path, draft);
        if let Some(side) = text.as_ref().and_then(Text::longest) {
            let name = side.name();
            // The draft may already be written where it is meant to go.
            let reader = Reader::new(self);
            let mut out = reader.compare(functions, &side, limit, true, |p, f, doc| {
                p != path || f.name != name || *functions.terms(doc) != side.terms
            });
            let first = out.len().min(BOTH);
            let told = crate::parallel(&out[..first], |c| crate::safely(|| reader.both(functions, &side, c)).flatten());
            told.into_iter().zip(&mut out).for_each(|(told, c)| c.told = told.or(c.told));
            return out;
        }
        self.words(functions, draft, limit)
    }

    /// Existing functions that may do a part of what `draft` does, a draft or a
    /// sentence as for [`Engine::find`].
    pub fn parts(
        &self,
        functions: &Functions,
        path: &str,
        draft: &str,
        limit: usize,
    ) -> Vec<Helper> {
        let text = Text::draft(path, draft);
        let side = text.as_ref().and_then(Text::longest);
        let ask = Ask {
            request: if side.is_some() { "" } else { draft },
            path,
            side: side.as_ref(),
        };
        let name = side.as_ref().map(Side::name);
        self.suggest(functions, &ask, limit, |doc| {
            let (other, outline, function) = functions.get(doc);
            side.as_ref().is_none_or(|s| {
                outline.lang.family() == s.text.tree.lang.family()
                    && (other != path || Some(&*function.name) != name.as_deref())
            })
        })
    }

    fn words(&self, functions: &Functions, words: &str, limit: usize) -> Vec<Candidate> {
        let asked = Question {
            terms: &terms::of_words(words),
            text: words,
            is_code: false,
            for_tests: false,
        };
        let near = self.near(functions, &asked, limit, |_| true);
        near.into_iter()
            .map(|near| {
                let (path, _, function) = functions.get(near.doc);
                Candidate {
                    path: path.to_owned(),
                    name: function.name.clone(),
                    lines: (function.start_line, function.end_line),
                    close: near.score,
                    copies: places(functions, &near.copies),
                    told: None,
                    chance: None,
                    again: None,
                    compared: None,
                    unread: None,
                }
            })
            .collect()
    }

    /// What `check` compares the files with: `base`, or the empty tree when
    /// there is no commit yet. Asked first: it reads no file.
    pub fn since(&self, base: &str) -> io::Result<String> {
        let root = self.root();
        let commit = format!("{base}^{{commit}}");
        if files::git(root, &["rev-parse", "--verify", "--quiet", &commit]).is_some() {
            return Ok(base.to_owned());
        }
        if files::git(root, &["rev-parse", "--git-dir"]).is_none() {
            return Err(io::Error::other("this folder is not in a git repository: `check` compares your files with a commit"));
        }
        if base != "HEAD" {
            return Err(io::Error::other(format!("git does not know the commit `{base}` here")));
        }
        // Before the first commit everything is new.
        files::git(root, &["hash-object", "-t", "tree", "--stdin"])
            .map(|id| String::from_utf8_lossy(&id).trim().to_owned())
            .ok_or_else(|| io::Error::other("git gave no empty tree"))
    }

    /// Every function written since `base` (from [`Engine::since`]), with what
    /// it repeats.
    pub fn check(
        &self,
        state: &State,
        functions: &Functions,
        base: &str,
        limit: usize,
    ) -> io::Result<Checked> {
        let root = self.root();
        let names = |args: &[&str]| -> io::Result<Vec<String>> {
            let out = files::git(root, args)
                .ok_or_else(|| io::Error::other(format!("git {} failed", args.join(" "))))?;
            Ok(out
                .split(|b| *b == 0)
                .filter(|p| !p.is_empty())
                .map(|p| String::from_utf8_lossy(p).into_owned())
                .collect())
        };
        let mut changed = names(&[
            "diff",
            "--name-only",
            "--relative",
            "-z",
            "--diff-filter=d",
            base,
            "--",
        ])?;
        changed.extend(names(&[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
        ])?);
        changed.sort_unstable();
        changed.dedup();
        let mut out = Checked::default();
        let known: HashMap<&str, usize> = functions
            .files
            .iter()
            .enumerate()
            .map(|(i, (path, _))| (path.as_str(), i))
            .collect();
        let reader = Reader::new(self);
        let mut changes = Vec::new();
        for path in changed {
            let Some(i) = known.get(path.as_str()).copied() else {
                // Left out on purpose, or no longer there; anything else is a hole.
                let skipped = state.skipped.iter().any(|(why, list)| {
                    use files::Skipped::{Generated, Gone, Vendored};
                    !matches!(why, Vendored | Generated | Gone) && list.contains(&path)
                }) || state.late.contains(&path);
                if skipped {
                    out.unread.push((path, Vec::new()));
                }
                continue;
            };
            let outline = &functions.files[i].1;
            out.files += 1;
            if !outline.unread.is_empty() {
                out.unread.push((path.clone(), outline.unread.clone()));
            }
            let before = files::git(root, &["show", &format!("{base}:./{path}")])
                .and_then(|b| functions_of(&path, &b))
                .unwrap_or_default();
            changes.push(Change {
                text: reader.load(&path),
                path,
                now: outline.functions.iter().cloned().zip(functions.terms_in(i).iter().cloned()).collect(),
                before,
            });
        }
        out.written = self.examine(functions, &reader, &changes, None, limit);
        Ok(out)
    }

    /// What writing `text` to `path` would repeat, before it is written. Nothing is
    /// executed: the writer waits.
    pub fn before_writing(
        &self,
        functions: &Functions,
        path: &str,
        text: &str,
        request: &str,
        limit: usize,
    ) -> Vec<Written> {
        if text.len() as u64 > files::MAX_BYTES {
            return Vec::new();
        }
        let Some(now) = functions_of(path, text.as_bytes()) else {
            return Vec::new();
        };
        let before = files::read(&self.root().join(path)).ok();
        let before = before.and_then(|b| functions_of(path, &b)).unwrap_or_default();
        let change = Change {
            path: path.to_owned(),
            text: Arc::new(crate::safely(|| Text::read(path, text.to_owned())).flatten().into()),
            now,
            before,
        };
        self.examine(
            functions,
            &Reader { runs: false, ..Reader::new(self) },
            &[change],
            Some(request),
            limit,
        )
    }

    /// `request`: what was asked, for a text the index does not hold yet;
    /// `None` when it holds the new text of these files.
    fn examine(
        &self,
        functions: &Functions,
        reader: &Reader,
        changes: &[Change],
        request: Option<&str>,
        limit: usize,
    ) -> Vec<Written> {
        let indexed = request.is_none();
        let todo: Vec<(&Change, &Function)> = changes
            .iter()
            .flat_map(|c| c.now.iter().map(move |f| (c, f)))
            .filter(|(c, f)| !c.before.iter().any(|b| b.0.name == f.0.name && b.1 == f.1))
            .map(|(c, f)| (c, &f.0))
            .collect();
        // Looking for another writing of the same job takes longer.
        let deep = todo.len() <= DEEP;
        let one = |(change, f): &(&Change, &Function)| {
            let side = change.text.get()?.as_ref()?.function(f.start, f.end)?;
            let elsewhere = |path: &str, o: &Function| {
                if path != change.path {
                    return true;
                }
                if indexed {
                    return o.end <= f.start || o.start >= f.end;
                }
                // The index still holds the old text: its version of this
                // function, and what the new text drops or renames, are not
                // there to be reused.
                o.name != f.name && change.now.iter().any(|n| n.0.name == o.name)
            };
            let candidates = reader.compare(functions, &side, limit, deep, |path, o, _| elsewhere(path, o));
            let lang = side.text.tree.lang.family();
            let helpers = request.map_or_else(Vec::new, |request| {
                let ask = Ask { side: Some(&side), request, path: &change.path };
                self.suggest(functions, &ask, HELPERS, |doc| {
                    let (path, outline, o) = functions.get(doc);
                    outline.lang.family() == lang && elsewhere(path, o)
                })
            });
            Some(Written {
                path: change.path.clone(),
                name: f.name.clone(),
                lines: (f.start_line, f.end_line),
                new: !change.before.iter().any(|b| b.0.name == f.name),
                candidates,
                helpers,
            })
        };
        let written = crate::parallel(&todo, |x| crate::safely(|| one(x)).flatten());
        // The first candidate is the one told. Which pairs are read hangs on nothing but the change.
        let mut worth: Vec<(usize, &Unread)> = written.iter().enumerate().filter_map(|(i, w)| Some((i, w.as_ref()?.candidates.first()?.unread.as_ref()?))).collect();
        worth.sort_by(|(i, a), (j, b)| b.known.total_cmp(&a.known).then(i.cmp(j)));
        let mut left = BATCH;
        worth.retain(|(_, pair)| {
            let fits = pair.bytes <= left;
            left = if fits { left - pair.bytes } else { 0 };
            fits
        });
        let read = crate::parallel(&worth, |(i, _)| {
            let ((change, f), w) = (todo[*i], written[*i].as_ref()?);
            let side = change.text.get()?.as_ref()?.function(f.start, f.end)?;
            crate::safely(|| reader.both(functions, &side, &w.candidates[0])).flatten().map(|told| (*i, told))
        });
        let mut written = written;
        for (i, told) in read.into_iter().flatten() {
            if let Some(best) = written[i].as_mut().and_then(|w| w.candidates.first_mut()) {
                best.told = Some(told);
            }
        }
        written.into_iter().flatten().collect()
    }
}
