//! Write the correction of a duplicate.
//!
//! One writer for every language. It moves text of the project and writes three
//! things of its own: a call, an import, the first line of a function; how
//! these look is the table of [`lang`]. Two ways, the one that removes the
//! most lines wins:
//!
//! - [`call`]: one copy is kept, the others call it or go;
//! - [`extract`]: the statements they share become a function they all call.
//!
//! What cannot be shown to be the same is refused, with the reason.
mod align;
mod asked;
pub mod brief;
mod call;
mod carry;
mod decls;
mod dress;
mod exits;
mod extract;
mod gather;
mod heads;
mod hints;
mod holes;
mod import;
mod jvm;
mod known;
mod lang;
mod layout;
mod moved;
mod name;
mod odd;
mod outside;
mod own;
pub mod place;
mod project;
mod raise;
mod scopes;
mod steady;
mod sure;
mod swift;
mod told;
mod types;
mod view;

pub use brief::Brief;
pub use call::{marks, passive, Mark};
pub use import::{common_js, line as import_line};
pub use project::Project;

use extract::Run;
use sci_dup::{Level, Rank};
use sci_engine::copies::Family;
use sci_engine::pair::Text;
use sci_engine::{Engine, Functions, State};
use sci_uast::{cut, Kind, Lang, NodeId, Role, NONE};
use serde::Serialize;
use std::collections::BTreeMap;
use std::rc::Rc;
use view::Func;

/// `text` instead of the bytes `start..end`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Edit {
    pub path: String,
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// Where an import is said to be before it is known: at no byte. No edit of a
/// [`Fix`] has it.
pub(crate) const IMPORT: usize = usize::MAX;

impl Edit {
    fn node(of: &Text, node: NodeId, text: String) -> Self {
        let n = of.tree.node(node);
        Self { path: of.path.clone(), start: n.start as usize, end: n.end as usize, text }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Fix {
    pub edits: Vec<Edit>,
    /// The same, as `patch -p1` reads it.
    pub diff: String,
    /// Lines the project no longer has; under zero, it has more, and says it once.
    pub removed: i64,
    pub why: String,
    /// Copies that stay as they are, and the reason.
    pub left: Vec<String>,
    /// Comments the edits take out and nothing keeps: `a.py:15 "words"`.
    pub comments: Vec<String>,
    /// Where the code that changed starts, before.
    pub places: Vec<(String, usize)>,
    /// Its language is one of `UNSURE`.
    pub unsure: Option<&'static Unsure>,
    /// What a person should still decide, as a name: not to be written as it is.
    pub doubt: Option<String>,
    /// The function it adds has no name that the code says for sure.
    pub open: Option<Open>,
    /// The function it adds: another name may be given with `propose_as`.
    pub added: Option<String>,
    /// By rules, how likely it is merged as it is, of 100. Not told: of 166 that two readers judged,
    /// those put at 40 and those put at 90 were accepted as often.
    pub sure: u8,
}

impl Fix {
    /// The diff, unless a type in it is not known: nobody can use that one as it is.
    pub fn shown(&self) -> Option<&str> {
        self.open.as_ref().is_none_or(|o| o.types.is_empty()).then_some(self.diff.as_str())
    }
}

/// Comments of `text`, outside its strings: where each starts, and what it
/// says without its marks. A block comment is one comment, however many lines.
fn comments_in(text: &str, mark: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut quote: Option<char> = None;
    let mut i = 0;
    while i < text.len() {
        let c = text[i..].chars().next().unwrap();
        if let Some(q) = quote {
            if c == '\\' {
                i += c.len_utf8();
                if i < text.len() {
                    i += text[i..].chars().next().unwrap().len_utf8();
                }
            } else {
                quote = (c != q).then_some(q);
                i += c.len_utf8();
            }
            continue;
        }
        if matches!(c, '"' | '\'' | '`') {
            quote = Some(c);
            i += c.len_utf8();
        } else if !mark.is_empty() && text[i..].starts_with(mark) {
            let end = text[i..].find('\n').map_or(text.len(), |at| i + at);
            out.push((i, text[i + mark.len()..end].trim().to_owned()));
            i = end;
        } else if text[i..].starts_with("/*") {
            match text[i + 2..].find("*/") {
                Some(at) => {
                    let words = text[i + 2..i + 2 + at].split_whitespace().collect::<Vec<_>>().join(" ");
                    out.push((i, words));
                    i += at + 4;
                }
                None => break,
            }
        } else {
            i += c.len_utf8();
        }
    }
    out.into_iter().filter(|(_, t)| !t.is_empty()).collect()
}

/// The one question left before a correction can be written.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Open {
    /// The name it has in the diff.
    pub name: String,
    /// Names made of words of the code, the best first; all are free.
    pub names: Vec<String>,
    /// What the code does not say the type of, `->` for what the function
    /// gives: in the diff, each is `TYPE_` and its name.
    pub types: Vec<String>,
    /// Values whose name says one place only: another may be given.
    pub values: Vec<String>,
    /// The values that differ between the places, now parameters.
    pub differs: Vec<String>,
    /// The functions around say in a line what they do.
    pub said: bool,
    /// The last thing it does, that its name may have to say.
    pub ends: Option<String>,
    /// The values it gives, in their order.
    pub gives: Vec<String>,
    /// Its name is known: only where it goes is asked.
    pub named: bool,
    /// The files that could hold it, the one of the diff first, when where it goes is a choice:
    /// `src/<name>.ts` is a new one.
    pub homes: Vec<String>,
}

/// A language whose corrections failed too often to be written without a check.
#[derive(Debug, Serialize)]
pub struct Unsure {
    #[serde(skip)]
    lang: sci_uast::Lang,
    pub name: &'static str,
    /// Corrections found right, of those measured.
    pub right: u32,
    pub of: u32,
    /// By the tests of their project, or else by a model that read each of them.
    pub tests: bool,
}

impl Unsure {
    pub fn measured(&self) -> String {
        match (self.of, self.tests) {
            (0, _) => "no correction was measured yet".into(),
            (n, true) => format!("{} of {n} corrections passed the tests of their projects", self.right),
            (n, false) => format!("{} of {n} corrections were right, read one by one by another model in projects that sci had never seen", self.right),
        }
    }
}

/// Under 97 % right, or fewer than 15 corrections measured, on projects the writer
/// had never seen (Swift: bench/v4/repair; the others: 40 repositories read on
/// 52e2da50, where Java had 33 of 33). What was wrong there often compiles: a
/// compiler alone is not a check. Data only: a better measure takes the line away.
pub const UNSURE: &[Unsure] = &[
    Unsure { lang: sci_uast::Lang::Cpp, name: "C++", right: 30, of: 36, tests: false },
    Unsure { lang: sci_uast::Lang::CSharp, name: "C#", right: 37, of: 40, tests: false },
    Unsure { lang: sci_uast::Lang::Go, name: "Go", right: 35, of: 37, tests: false },
    Unsure { lang: sci_uast::Lang::Rust, name: "Rust", right: 33, of: 40, tests: false },
    Unsure { lang: sci_uast::Lang::Kotlin, name: "Kotlin", right: 0, of: 0, tests: false },
    // 30 packages, before their faults were repaired; whole packages that failed are counted.
    Unsure { lang: sci_uast::Lang::Swift, name: "Swift", right: 53, of: 59, tests: true },
];

/// Why nothing is proposed, in one line.
pub type Refusal = String;

/// Copies tried as the one to keep.
const KEPT: usize = 8;
/// Lines of code to remove, imports and documentation not counted, where every
/// copy stays as a function that only calls the new one, and where only a part
/// of what is reported is the same. Else none is asked: how long code must be to
/// be worth it is for who reports it to say, not for who writes.
const LEAST: i64 = 1;
/// A correction that makes the code no shorter.
pub const SAME_SIZE: &str = "it would not remove lines";
/// Lines that one line of documentation takes, with its marks.
const SAID: i64 = 4;
/// Lines that are not worth a tie between two files that have nothing to do with each other.
const SMALL: usize = 12;
/// Lines of code that are not worth a file.
const FILE: i64 = 8;

pub fn propose(engine: &Engine, state: &State, _: &Functions, family: &Family) -> Result<Fix, Refusal> {
    Project::new(engine, state).propose(family)
}

/// What a function gives, among the types that are asked.
pub(crate) const GIVES: &str = "->";

/// What somebody chose for the function that a correction adds.
#[derive(Clone, Debug, Default)]
pub struct Head {
    pub name: String,
    /// Each type under the name of its value.
    pub types: BTreeMap<String, String>,
    /// The new name of a value under the one it has in the diff.
    pub values: BTreeMap<String, String>,
    pub line: Option<String>,
    /// The file it goes to.
    pub home: Option<String>,
}

/// `last_line(text as input: &str, from: usize) -> usize // Where the last line starts.`
fn signature(head: &str) -> Option<Head> {
    let (head, line) = head.split_once("//").map_or((head, None), |(h, l)| (h, Some(l.trim().to_owned()).filter(|l| !l.is_empty())));
    if line.as_ref().is_some_and(|l| l.contains(['\n', '\r']) || ["*/", "\"\"\"", "<one line"].iter().any(|m| l.contains(m))) {
        return None;
    }
    // `last_line(text) in src/text.rs`: no type ends with the name of a file.
    let file = |p: &str| p.rsplit('/').next().is_some_and(|n| n.rsplit_once('.').is_some_and(|(n, end)| !n.is_empty() && !end.is_empty() && end.chars().all(char::is_alphanumeric))) && !p.contains(['<', '>', '{', '}', ':', '"', '`', ';', '\n']);
    let (head, home) = match head.rsplit_once(" in ") {
        Some((h, path)) if file(path.trim()) => (h, Some(path.trim().trim_start_matches("./").to_owned())),
        _ => (head, None),
    };
    let (mut types, mut values) = (BTreeMap::new(), BTreeMap::new());
    let Some((name, rest)) = head.split_once('(') else { return Some(Head { name: head.trim().to_owned(), line, home, ..Head::default() }) };
    let (mut depth, mut from, mut end) = (0i32, 0, None);
    let mut parts = Vec::new();
    let mut last = ' ';
    for (i, c) in rest.char_indices() {
        match c {
            ')' if depth == 0 => {
                parts.push(&rest[from..i]);
                end = Some(i + 1);
                break;
            }
            '(' | '[' | '{' | '<' => depth += 1,
            '>' if last == '-' || last == '=' => {}
            ')' | ']' | '}' | '>' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&rest[from..i]);
                from = i + 1;
            }
            _ => {}
        }
        last = c;
    }
    for part in parts.iter().filter(|p| !p.trim().is_empty()) {
        let (name, ty) = part.split_once(':').map_or((*part, None), |(n, t)| (n, Some(t)));
        let name = match name.split_once(" as ") {
            Some((old, new)) => {
                values.insert(old.trim().to_owned(), new.trim().to_owned());
                old.trim()
            }
            None => name.trim(),
        };
        // `name(url)`: a value that keeps its name says nothing more.
        if let Some(ty) = ty {
            types.insert(name.to_owned(), ty.trim().to_owned());
        } else if name.is_empty() || name.contains(char::is_whitespace) {
            return None;
        }
    }
    let after = rest[end?..].trim();
    if let Some(ty) = after.strip_prefix(GIVES).or_else(|| after.strip_prefix(':')) {
        types.insert(GIVES.into(), ty.trim().to_owned());
    } else if !after.is_empty() {
        return None;
    }
    Some(Head { name: name.trim().to_owned(), types, values, line, home }).filter(|h| h.types.values().all(|t| balanced(t)))
}

/// `list[int`, `=> x;`: no type is written so.
fn balanced(ty: &str) -> bool {
    let (mut open, mut last) = (Vec::new(), ' ');
    // `<-chan int` of Go opens nothing.
    ty.replace("<-", "").chars().all(|c| {
        let arrow = c == '>' && matches!(last, '-' | '=');
        last = c;
        match c {
            '(' | '[' | '{' | '<' => { open.push(c); true }
            '>' if arrow => true,
            ')' => open.pop() == Some('('),
            ']' => open.pop() == Some('['),
            '}' => open.pop() == Some('{'),
            '>' => open.pop() == Some('<'),
            // `{ a: A; b: B }`, `[f32; 8]`.
            ';' | '\n' => (open.contains(&'{') || open.last() == Some(&'[')) && c == ';',
            _ => true,
        }
    }) && open.is_empty() && !ty.trim().is_empty()
}

/// What one way of writing gives, before it is checked.
struct Draft {
    edits: Vec<Edit>,
    why: String,
    left: Vec<String>,
    places: Vec<(String, usize)>,
    /// Lines it must remove, if any.
    least: Option<i64>,
    /// One function gets a parameter to do what another one is named after:
    /// it must be worth it.
    forced: bool,
    /// The function it adds, and its file.
    name: Option<(String, String)>,
    doubt: Option<String>,
    open: Option<Open>,
    /// The file that has the function in the end, when files share it.
    home: Option<String>,
    /// The files that could, when only they can, and whether it is a choice whatever they are.
    among: Vec<String>,
    choice: bool,
    /// The function that is kept, when none is added.
    kept: Option<String>,
    /// It ends in the file it belongs to, not only in one that had a copy.
    placed: bool,
    /// Each copy stays as a function that only calls the new one.
    wraps: bool,
    /// One of them does, and gives it nothing of its own.
    hollow: bool,
    /// Values received by the function it adds, if it writes one.
    takes: Option<usize>,
    asks: extract::Asks,
}

impl Draft {
    fn of(plan: call::Plan, functions: &[&Func]) -> Self {
        let place = |j: &usize| Some((functions[*j].text.path.clone(), functions[*j].code()?.0));
        Self {
            places: plan.merged.iter().filter_map(place).collect(),
            edits: plan.edits,
            why: plan.how,
            left: plan.refused,
            least: plan.forced.then_some(4),
            forced: plan.forced,
            name: None,
            home: None,
            among: Vec::new(),
            choice: false,
            kept: None,
            doubt: None,
            open: None,
            placed: true,
            wraps: false,
            hollow: false,
            takes: None,
            asks: Default::default(),
        }
    }
}

impl Draft {
    fn gathered(done: gather::Gathered) -> Self {
        Self {
            edits: done.edits,
            why: done.how,
            left: done.left,
            places: Vec::new(),
            least: None,
            forced: false,
            home: Some(done.path.clone()),
            among: Vec::new(),
            choice: false,
            kept: None,
            name: Some((done.name, done.path)),
            doubt: done.doubt,
            open: done.open,
            placed: true,
            wraps: false,
            hollow: false,
            takes: None,
            asks: Default::default(),
        }
    }
}

/// What is said of a family that made sci fail.
pub const FAILED: &str = "sci failed on this family, and left it out";

/// Whether a test among `paths` checks the code with its own copy: a place
/// in the tests, and fewer than two places outside them. Asked here, by
/// `fix` and by `clean` alike, so the two never say opposite things.
pub fn test_checks(paths: &[&str]) -> bool {
    let tests = paths.iter().filter(|p| sci_dup::is_test(p)).count();
    tests > 0 && tests < paths.len() && paths.len() - tests < 2
}

impl Project<'_> {
    pub fn propose(&self, family: &Family) -> Result<Fix, Refusal> {
        self.propose_but(family, None)
    }

    /// What tells a family from the others, for as long as its code stays as it
    /// is: lines above it may move.
    pub fn id(&self, family: &Family) -> String {
        let mut hash = blake3::Hasher::new();
        for place in &family.places {
            hash.update(place.path.as_bytes());
            if let Some(text) = self.text(&place.path).as_ref() {
                for line in text.source.lines().take(place.lines.1 as usize).skip(place.lines.0.max(1) as usize - 1) {
                    hash.update(line.trim().as_bytes());
                    hash.update(b"\n");
                }
            }
        }
        hash.finalize().to_hex()[..8].to_owned()
    }

    /// The same, where the function it adds has the name that somebody chose:
    /// `last_line`, or `last_line(text: &str) -> usize` with the types it asked for;
    /// `text as line` gives a value another name, and `// …` ends with its documentation.
    pub fn propose_as(&self, family: &Family, head: &str) -> Result<Fix, Refusal> {
        let head = signature(head).ok_or_else(|| format!("`{head}` cannot be the name of a function: `name`, or `name(value as better: Type) -> Type // What it does.`"))?;
        let name = head.name.clone();
        self.chosen.replace(Some(head));
        let done = self.propose_but(family, None);
        self.chosen.replace(None);
        let done = done?;
        match done.open.as_ref().map(|o| &o.types[..]) {
            None | Some([]) => Ok(done),
            Some(types) => {
                let values = types.iter().filter(|t| *t != GIVES).map(|t| format!("{t}: <type>")).collect::<Vec<_>>().join(", ");
                let gives = if types.iter().any(|t| t == GIVES) { " -> <type>" } else { "" };
                Err(format!("the code does not say these types, give them with the name: `{name}({values}){gives}`"))
            }
        }
    }

    /// The same, where the function `fresh` (its file and name) was just written:
    /// it is not the one to keep.
    pub fn propose_but(&self, family: &Family, fresh: Option<(&str, &str)>) -> Result<Fix, Refusal> {
        // An error of ours on one family does not take the others away.
        let mut fix = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.correction(family, fresh))).unwrap_or_else(|_| Err(FAILED.into()))?;
        if fix.added.is_some() || fix.open.is_some() {
            let stay = self.untouched(family, &fix.edits);
            if !stay.is_empty() && fix.doubt.is_none() {
                fix.doubt = Some(format!("{} of the {} places would stay as they are", stay.len(), family.places.len()));
            }
            fix.left.extend(stay);
        }
        Ok(fix)
    }

    /// The places that were told and that these edits do not change.
    fn untouched(&self, family: &Family, edits: &[Edit]) -> Vec<String> {
        let line = |e: &Edit| self.beside(&e.path).and_then(|s| Some((s.get(..e.start)?.matches('\n').count() + 1, s.get(..e.end)?.matches('\n').count() + 1)));
        let changed: Vec<(&str, (usize, usize))> = edits.iter().filter(|e| e.end > e.start && e.start != IMPORT).filter_map(|e| Some((e.path.as_str(), line(e)?))).collect();
        let kept = |p: &&sci_engine::copies::Place| !changed.iter().any(|(path, (from, to))| *path == p.path && *from <= p.lines.1 as usize && *to >= p.lines.0 as usize);
        family.places.iter().filter(kept).map(|p| format!("{}:{} {} stays as it is", p.path, p.lines.0, p.name)).collect()
    }

    /// Comments taken out by `edits` that the new text, and the rest of the
    /// file, do not keep: they go with what is replaced, and are named.
    /// `edits` are in the places of [`Self::text`], whose lines end `\n`
    /// alone: an edit whose places are not in that text names nothing.
    fn lost_comments(&self, edits: &[Edit]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for edit in edits.iter().filter(|e| e.end > e.start && e.start != IMPORT) {
            let held = self.text(&edit.path);
            let Some(text) = held.as_ref().as_ref() else { continue };
            let source = &text.source;
            let (Some(before), Some(removed), Some(after)) =
                (source.get(..edit.start), source.get(edit.start..edit.end), source.get(edit.end..))
            else {
                continue;
            };
            let mark = lang::facts(text.tree.lang).comment;
            let written: Vec<String> = comments_in(&edit.text, mark).into_iter().map(|(_, t)| t).collect();
            let mut kept: Vec<String> = comments_in(before, mark).into_iter().map(|(_, t)| t).collect();
            kept.extend(comments_in(after, mark).into_iter().map(|(_, t)| t));
            for (at, comment) in comments_in(removed, mark) {
                if written.contains(&comment) || kept.contains(&comment) {
                    continue;
                }
                let line = before.matches('\n').count() + removed[..at].matches('\n').count() + 1;
                let said = format!("{}:{} \"{}\"", edit.path, line, cut(&comment, 81));
                if !out.contains(&said) {
                    out.push(said);
                }
            }
        }
        out
    }

    fn correction(&self, family: &Family, fresh: Option<(&str, &str)>) -> Result<Fix, Refusal> {
        if family.rank == Rank::Foreign {
            return Err("generated or third-party code".into());
        }
        if family.rank == Rank::Either {
            return Err("versions of one function: each build takes one of them".into());
        }
        // A test that has its own copy checks the code with it: calling the code
        // instead, it would find it right whatever it does.
        let paths: Vec<&str> = family.places.iter().map(|p| p.path.as_str()).collect();
        if fresh.is_none() && test_checks(&paths) {
            return Err("a test checks the code with its own copy".into());
        }
        let mixed = fresh.is_none() && paths.iter().any(|p| sci_dup::is_test(p)) && paths.iter().any(|p| !sci_dup::is_test(p));
        let places: Vec<&sci_engine::copies::Place> = family.places.iter().filter(|p| !mixed || !sci_dup::is_test(&p.path)).collect();
        // What a tool must read or write, kept as it is on purpose.
        let sample = |p: &str| p.split('/').any(|d| d.to_lowercase().trim_matches('_').ends_with("fixtures"));
        if family.places.iter().any(|p| sample(&p.path)) {
            return Err("a sample that the tests read".into());
        }
        if matches!(family.level, Level::Class | Level::Module) {
            return Err("whole classes or files, written differently: merging them is a choice of design".into());
        }
        let texts: Vec<Rc<Option<Text>>> = places.iter().map(|p| self.text(&p.path)).collect();
        let mut drafts = Vec::new();
        let mut reasons = Vec::new();
        if family.level == Level::File {
            // What they declare alike can still be written once.
            reasons.push("whole files: which one is the source is not written anywhere".into());
            let tops: Vec<(&Text, (u32, u32))> = texts.iter().filter_map(|t| t.as_ref().as_ref()).map(|t| (t, (1, t.source.lines().count() as u32))).collect();
            if tops.len() == places.len() && tops.len() > 1 {
                match decls::plan(self, &tops) {
                    Ok(done) => drafts.push(Draft { places: tops.iter().map(|(t, _)| (t.path.clone(), 0)).collect(), ..Draft::gathered(done) }),
                    Err(why) => reasons.push(why),
                }
            }
        } else if family.level.stretch() {
            let runs: Vec<Run> = family
                .places
                .iter()
                .zip(&texts)
                .filter_map(|(p, t)| Run::at_lines(t.as_ref().as_ref()?, p.lines))
                .collect();
            let names: Vec<&str> = places.iter().map(|p| p.name.as_str()).collect();
            if runs.len() < 2 {
                let tops: Vec<(&Text, (u32, u32))> = places.iter().zip(&texts).filter_map(|(p, t)| Some((t.as_ref().as_ref()?, p.lines))).collect();
                match decls::plan(self, &tops) {
                    Ok(done) => drafts.push(Draft {
                        places: places.iter().zip(&tops).map(|(p, (t, _))| (p.path.clone(), t.source.split_inclusive('\n').take(p.lines.0 as usize - 1).map(str::len).sum())).collect(),
                        ..Draft::gathered(done)
                    }),
                    Err(why) => reasons.push(why),
                }
            } else {
                each_file(self, &runs, &names, &mut drafts, &mut reasons);
            }
        } else {
            let mut functions = Vec::new();
            // The file of the copy that the others should call.
            let mut belongs = None;
            for (place, text) in places.iter().zip(&texts) {
                let found = text.as_ref().as_ref().and_then(|t| Some((t, at(t, place)?)));
                match found.ok_or("it cannot be read".to_owned()).and_then(|(t, n)| Func::of(t, n)) {
                    Ok(f) => functions.push(f),
                    Err(why) => reasons.push(format!("{}: {why}", place.name)),
                }
            }
            functions.dedup_by(|a, b| a.text.path == b.text.path && a.node == b.node);
            if functions.len() > 1 {
                // Already exported elsewhere under this name: call that one, or wait for a name.
                match gather::existing(self, &functions) {
                    Ok(Some(done)) => drafts.push(Draft {
                        places: functions.iter().filter_map(|f| Some((f.text.path.clone(), f.code()?.0))).collect(),
                        ..Draft::gathered(done)
                    }),
                    Ok(None) => match gather::plan(self, &functions) {
                        Ok(gather::Way::Stays(path)) => belongs = Some(path),
                        Ok(gather::Way::Moves(done)) => drafts.push(Draft {
                            places: functions.iter().filter_map(|f| Some((f.text.path.clone(), f.code()?.0))).collect(),
                            ..Draft::gathered(done)
                        }),
                        Err(why) => reasons.push(why),
                    },
                    Err(why) => return Err(why),
                }
                match raise::plan(self, &functions) {
                    Ok(plan) => drafts.push(Draft::of(plan, &functions.iter().collect::<Vec<_>>())),
                    Err(why) if why.contains("two classes") || why.contains("no class above") => {}
                    Err(why) => reasons.push(why),
                }
            }
            for i in 0..functions.len().min(KEPT) {
                let others: Vec<&Func> = functions.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, f)| f).collect();
                if others.is_empty() {
                    break;
                }
                let f = &functions[i];
                if fresh.is_some_and(|(path, name)| path == f.text.path && name == f.text.name(f.node)) {
                    continue;
                }
                if self.chosen.borrow().as_ref().and_then(|c| c.home.as_ref()).is_some_and(|h| *h != f.text.path) {
                    continue;
                }
                match call::plan(self, &functions[i], &others) {
                    Ok(plan) => {
                        // The files are told by their authors what is theirs.
                        let own = f.text.tree.lang == Lang::Python && f.name.starts_with('_') && !f.name.starts_with("__") && f.owner.is_empty();
                        let doubt = (own && others.iter().any(|o| o.text.path != f.text.path)).then(|| format!("{} is private to {}: a shared one needs another name or another file", f.name, f.text.path));
                        let far: Vec<&str> = others.iter().map(|o| o.text.path.as_str()).collect();
                        let doubt = doubt.or_else(|| place::heavy(self, &f.text.path, &far).then(|| format!("{} loads much that the others have no use for", f.text.path)));
                        let doubt = doubt.or_else(|| others.iter().find(|o| name::apart(&f.name, &o.name).is_some()).map(|o| format!("{} and {} are named after different things: a shared one needs a name for both", f.name, o.name)));
                        let users: Vec<&str> = std::iter::once(f.text.path.as_str()).chain(far.iter().copied()).collect();
                        let shared = place::shares(f.text.tree.lang) && far.iter().any(|p| *p != f.text.path) && belongs.as_ref() != Some(&f.text.path);
                        let mut among: Vec<String> = Vec::new();
                        for path in &users {
                            if !among.iter().any(|a| a == path) { among.push((*path).to_owned()); }
                        }
                        let better = shared.then(|| place::better(self, &f.text.path, &users, f.slice(f.node), &f.name)).flatten();
                        let choice = better.is_some();
                        among.extend(better.filter(|p| !users.contains(&p.as_str())));
                        // The others have it already, from the class above theirs.
                        let above = !f.owner.is_empty() && others.iter().all(|o| self.above(&o.owner).contains(&f.owner));
                        let doubt = doubt.filter(|_| !above);
                        let placed = above || others.iter().all(|o| o.text.path == f.text.path) || belongs.as_ref() == Some(&f.text.path);
                        let home = (!above).then(|| f.text.path.clone());
                        drafts.push(Draft { placed, doubt, home, among, choice: choice && !above, kept: Some(f.name.clone()), ..Draft::of(plan, &others) });
                    }
                    Err(why) => reasons.push(why),
                }
            }
            let runs: Vec<Run> = functions.iter().map(Run::of).filter(|r| r.nodes.len() > 1 || !r.nodes.is_empty() && r.lines() > 2).collect();
            let names: Vec<&str> = functions.iter().map(|f| f.name.as_str()).collect();
            each_file(self, &runs, &names, &mut drafts, &mut reasons);
            self.thin(&mut drafts, &mut reasons, None);
            if drafts.is_empty() {
                // What stops the shared part says more than that the rest differs.
                reasons.retain(|r| r != "the statements differ");
                // Not all of it is the same: a part may be.
                let parts: Vec<Run> = runs.into_iter().map(|r| Run { whole: false, ..r }).collect();
                each_file(self, &parts, &names, &mut drafts, &mut reasons);
                self.thin(&mut drafts, &mut reasons, Some(LEAST));
                if drafts.iter().all(|d| self.gain(d) < LEAST) && parts.first().is_some_and(|r| place::shares(r.text.tree.lang) || parts.iter().all(|p| p.text.path == r.text.path)) {
                    // Nor its statements: what a loop or a condition of it holds may be.
                    let inner = extract::inside(&parts);
                    let mut more = Vec::new();
                    each_file(self, &inner, &names, &mut drafts, &mut more);
                    more.retain(|r| r != "the statements differ");
                    if !more.is_empty() {
                        reasons.retain(|r| r != "the statements differ");
                        reasons.extend(more);
                    }
                }
                self.thin(&mut drafts, &mut reasons, Some(LEAST));
            }
        }
        if let Some(chosen) = self.chosen.borrow().as_ref() {
            // One that stays where it is keeps its name: said to who gives it another.
            let own = drafts.iter().find(|d| d.name.is_none() && d.home.is_some() && chosen.home.as_ref().is_none_or(|h| d.home.as_ref() == Some(h))).and_then(|d| d.kept.clone());
            // What only moves or calls a function has its name already.
            drafts.retain(|d| match &d.name {
                Some((name, _)) => *name == chosen.name,
                // What only calls a function it keeps may be asked for by that name alone.
                None => d.kept.as_ref() == Some(&chosen.name),
            });
            if let Some(home) = &chosen.home {
                // Asked for one name, given another: each copy would stay, to call the new one.
                drafts.retain(|d| !d.doubt.as_ref().is_some_and(|d| d.starts_with(extract::HOLLOW)));
                let wrong = drafts.iter().any(|d| d.home.as_ref() != Some(home));
                drafts.retain(|d| d.home.as_ref() == Some(home));
                if wrong && drafts.is_empty() {
                    reasons.insert(0, format!("it cannot go in {home}"));
                }
            }
            if drafts.is_empty() && !reasons.iter().any(|r| r.contains(&format!("`{}`", chosen.name)) || chosen.values.iter().any(|(a, b)| r.contains(&format!("`{a}`")) || r.contains(&format!("`{b}`")))) {
                reasons.insert(0, match (own, chosen.home.as_ref()) {
                    (Some(name), Some(home)) => format!("{home} has it already and it keeps its name there: say `{name} in {home}`"),
                    (Some(name), None) => format!("it keeps its name there: say `{name}`"),
                    (None, _) => "its correction adds no function to name".into(),
                });
            }
        }
        // A function just written, whole of an old one: the old stays where it
        // is and the new calls it, or the new goes. Never the reverse.
        if fresh.is_some() {
            drafts.retain(|d| !d.wraps);
        }
        // The one that removes most is tried first: reading and executing again takes time.
        let asks = |d: &Draft| d.open.as_ref().is_some_and(|o| !o.types.is_empty());
        // One that leaves a third function as it is waits for one that takes it along.
        let apart = |d: &Draft| d.doubt.as_ref().is_some_and(|d| d.contains(dress::NEARLY));
        // Then what leaves fewest of the places that were told.
        let stay = |d: &Draft| if d.name.is_some() { self.untouched(family, &d.edits).len() } else { 0 };
        drafts.sort_by_cached_key(|d| (apart(d), stay(d), d.forced, asks(d), d.doubt.is_some() || d.open.is_some() || d.choice, d.wraps, !d.placed, std::cmp::Reverse(self.gain(d))));
        for draft in drafts {
            let new = draft.name.clone();
            match self.finish(draft) {
                Ok(mut fix) => {
                    // A call to what holds the function was refused: the
                    // question says why, and `fix` without `--all` leaves it.
                    if fix.open.is_some() && fix.doubt.is_none() {
                        if let Some(held) = reasons.iter().find(|r| r.contains("is what holds it, not the function")) {
                            fix.doubt = Some(held.clone());
                        }
                    }
                    if let Some((name, path)) = new.filter(|_| fix.open.as_ref().is_none_or(|o| o.types.is_empty())) {
                        self.give(&path, &name);
                    }
                    return Ok(fix);
                }
                Err(why) => reasons.push(why),
            }
        }
        // Whoever gave a name asks why it does not do, not why nothing else does.
        if self.chosen.borrow().is_some() && reasons.iter().any(|r| !vague(r)) {
            reasons.retain(|r| !vague(r));
        }
        tell(&mut reasons);
        Err(if reasons.is_empty() { "fewer than two copies can be read".into() } else { reasons.join("; ") })
    }

    /// Whether `other` can become a call of `kept`: what differs fits in parameters, and all
    /// that `kept` names is known there.
    pub fn callable(&self, kept: &sci_engine::copies::Place, other: &sci_engine::copies::Place) -> bool {
        let texts = [kept, other].map(|p| self.text(&p.path));
        let functions: Vec<Func> = [kept, other].iter().zip(&texts).filter_map(|(place, text)| {
            let text = text.as_ref().as_ref()?;
            Func::of(text, at(text, place)?).ok()
        }).collect();
        matches!(&functions[..], [kept, other] if call::plan(self, kept, &[other]).is_ok())
    }

    /// Lines of code removed, before the imports that nobody uses any more.
    fn gain(&self, draft: &Draft) -> i64 {
        let lines = |s: &str| s.lines().filter(|l| !l.trim().is_empty()).count() as i64;
        let new = |e: &Edit| if e.start == IMPORT { 0 } else { lines(&e.text) };
        let old = |e: &Edit| self.text(&e.path).as_ref().as_ref().and_then(|t| t.source.get(e.start..e.end).map(lines)).unwrap_or(0);
        draft.edits.iter().map(|e| old(e) - new(e)).sum()
    }

    /// What removes nothing leaves the way to what would.
    fn thin(&self, drafts: &mut Vec<Draft>, reasons: &mut Vec<Refusal>, least: Option<i64>) {
        drafts.iter_mut().for_each(|d| d.least = d.least.or(least));
        let count = drafts.len();
        let asked = if self.chosen.borrow().as_ref().is_some_and(|h| h.line.is_some()) { SAID } else { 0 };
        drafts.retain(|d| d.least.is_none_or(|least| self.gain(d) + 1 + asked >= least));
        if drafts.len() < count {
            reasons.push(SAME_SIZE.into());
        }
    }

    /// Apply, read again, execute again.
    fn finish(&self, draft: Draft) -> Result<Fix, Refusal> {
        let passes = draft.hollow;
        let mut files: BTreeMap<&str, Vec<&Edit>> = BTreeMap::new();
        for edit in &draft.edits {
            files.entry(&edit.path).or_default().push(edit);
        }
        // Before anything is read again, which takes time; the documentation that was asked is not too many.
        let asked = if self.chosen.borrow().as_ref().is_some_and(|h| h.line.is_some()) { SAID } else { 0 };
        if draft.least.is_some_and(|least| self.gain(&draft) + 1 + asked < least) {
            return Err(SAME_SIZE.into());
        }
        let (mut diff, mut before, mut after) = (String::new(), 0, 0);
        let mut code = 0;
        let mut more = Vec::new();
        // The same, at their places in files whose lines end another way.
        let mut last: Vec<Edit> = Vec::new();
        let mut made: Vec<(Rc<Option<Text>>, Text)> = Vec::new();
        let returns = self.returns(files.keys().filter(|p| self.exists(p)));
        let count = files.len();
        let one = count == 1;
        // What a file now takes from one it did not know; the lines of a file made for it.
        let (mut bound, mut fresh) = (Vec::new(), None);
        for (path, edits) in files {
            let first = more.len();
            // Its text here is that of the scripts alone.
            if sci_langs::is_page(path) {
                return Err(format!("{path} is a page: sci reads its scripts and writes nothing in it"));
            }
            let text = self.text(path);
            let Some(old) = text.as_ref() else {
                // A new file: it is all in one edit.
                if self.exists(path) || edits.len() != 1 {
                    return Err("it cannot be read".into());
                }
                let new = Text::read(path, edits[0].text.clone()).ok_or("it cannot be read any more")?;
                if unreadable(&new) > 0 {
                    return Err(format!("the result cannot be read in {path}"));
                }
                after += new.source.lines().count();
                code -= weight(&new);
                fresh = Some(weight(&new));
                let written = if returns { new.source.replace('\n', "\r\n") } else { new.source.clone() };
                diff += &similar::TextDiff::from_lines("", &written).unified_diff().header("/dev/null", &format!("b/{path}")).to_string();
                last.extend(edits.iter().map(|e| Edit { text: written.clone(), ..(*e).clone() }));
                more.extend(edits.into_iter().cloned());
                made.push((text, new));
                continue;
            };
            if !self.whole(path) {
                return Err(format!("{path}: a part of it is not UTF-8, and would be lost"));
            }
            if path.strip_suffix(".py").is_some_and(|p| self.exists(&format!("{p}.ipynb"))) {
                return Err(format!("the notebook beside {path} is made from it"));
            }
            let read = |edits: Vec<&Edit>| Text::read(path, apply(&old.source, edits)?).ok_or("it cannot be read any more".to_owned());
            let (takes, edits): (Vec<&Edit>, Vec<&Edit>) = edits.into_iter().partition(|e| e.start == IMPORT);
            bound.extend(takes.iter().map(|e| (path.to_owned(), e.text.split('\n').next().unwrap_or("").to_owned())));
            let mut new = read(edits.clone())?;
            if matches!(old.tree.lang, Lang::Python | Lang::JavaScript | Lang::TypeScript) {
                let takes: Vec<heads::Take> = takes.iter().map(|e| {
                    let mut parts = e.text.split('\n').map(str::to_owned);
                    let mut next = || parts.next().unwrap_or_default();
                    heads::Take { module: next(), name: next(), alias: Some(next()).filter(|a| !a.is_empty()), typed: !next().is_empty() }
                }).collect();
                // Most of these change nothing, and reading a file again is what takes time.
                let again = |new: Text, source: String| if source == new.source { Ok(new) } else { Text::read(path, source).ok_or("it cannot be read any more".to_owned()) };
                let source = heads::take(self, &new, &takes).ok_or("it cannot be read any more")?;
                new = again(new, source)?;
                let source = carry::idle(self, old, &new).ok_or("it cannot be read any more")?;
                new = again(new, source)?;
                let source = heads::idle(old, &new, self.width(old));
                new = again(new, source)?;
                let source = layout::tidy(&old.source, &new.source, old.tree.lang);
                new = again(new, source)?;
                more.extend(between(path, &old.source, &new.source));
            } else {
                let idle = import::unused(old, &new);
                if !idle.is_empty() {
                    new = read(edits.iter().copied().chain(&idle).collect())?;
                }
                more.extend(edits.into_iter().cloned());
                more.extend(idle);
            }
            if unreadable(&new) > unreadable(old) {
                return Err(format!("the result cannot be read in {path}"));
            }
            if let Some(name) = twice(old, &new) {
                return Err(format!("`{name}` would be declared twice"));
            }
            if let Some(name) = (old.tree.lang == Lang::Rust).then(|| unsaid(self, old, &new)).flatten() {
                return Err(format!("what `{name}` gives is borrowed, and its head would not say from which value"));
            }
            if let Some(ty) = (old.tree.lang == Lang::Rust).then(|| unnamed(old, &new)).flatten() {
                return Err(format!("`{ty}` is not named in the module it would be written in"));
            }
            if old.tree.lang == Lang::Go {
                let known = extract::unread(old);
                if let Some((_, name)) = extract::unread(&new).into_iter().find(|v| !known.contains(v)) {
                    return Err(format!("nothing would read `{name}` any more"));
                }
            }
            if one {
                same_results(Some(self), old, &new)?;
            }
            before += old.source.lines().count();
            code += weight(old) - weight(&new);
            after += new.source.lines().count();
            let (whole, own) = self.back(path, more[first..].to_vec());
            let (was, is) = match &whole {
                Some(whole) => (whole.0.as_str(), apply(&whole.0, own.iter().collect())?),
                None => (old.source.as_str(), new.source.clone()),
            };
            last.extend(own);
            diff += &similar::TextDiff::from_lines(was, is.as_str())
                .unified_diff()
                .context_radius(3)
                .header(&format!("a/{path}"), &format!("b/{path}"))
                .to_string();
            made.push((text.clone(), new));
        }
        if let Some(name) = known::stranger(self, &made).or_else(|| known::adrift(&made, draft.name.as_ref())).or_else(|| known::unknown(self, &made, draft.name.as_ref())) {
            return Err(format!("`{name}` is not known where the code goes"));
        }
        if let Some(name) = known::orphaned(&made) {
            return Err(format!("`{name}` is left without a definition"));
        }
        if let Some(why) = broken(&made, draft.takes.is_some()) {
            return Err(why);
        }
        if let Some(why) = known::idle_parameter(&made, draft.name.as_ref()) {
            return Err(why);
        }
        if let Some(name) = made.iter().find_map(|(old, new)| import::left((**old).as_ref()?, new)) {
            return Err(format!("nothing would use the import of `{name}` any more"));
        }
        if let Some(why) = own::shared(self, &made).or_else(|| asked::gone(self, &made)).or_else(|| told::told(self, &made)) {
            return Err(why);
        }
        if draft.least.is_some_and(|least| code + asked < least) {
            return Err(SAME_SIZE.into());
        }
        let small = draft.edits.iter().filter_map(|e| self.text(&e.path).as_ref().as_ref()?.source.get(e.start..e.end).map(|s| s.lines().count())).max().is_some_and(|n| n < SMALL);
        let Draft { why, left, places, doubt, mut open, takes, placed, name, asks, home, among, choice, kept, .. } = draft;
        // A reader refuses most of what goes to a file that nothing shows to be the right one.
        let users: Vec<&str> = made.iter().map(|m| m.1.path.as_str()).filter(|p| Some(*p) != home.as_deref()).collect();
        // Refused by most when it was not asked: who reads the project knows, or leaves the copies.
        let free = home.as_deref().filter(|h| choice || !users.is_empty() && !place::settled(self, h, &users, name.as_ref().map(|n| n.0.as_str())));
        let edits = more;
        let lang = edits.iter().find_map(|e| self.unit(&e.path)).map(|u| u.lang);
        let doubt = doubt.or_else(|| Some(format!("nothing shows that {} is where these files would look for it", free.filter(|_| among.is_empty() && !lang.is_some_and(place::shares))?)));
        // Lines that tests share say more as the cases of one test, if they are to be shared at all.
        let fewer = |e: &Edit| self.text(&e.path).as_ref().as_ref().and_then(|t| t.source.get(e.start..e.end)).is_some_and(|old| old.lines().count() > e.text.lines().count());
        let tests = takes.is_some() && edits.iter().filter(|e| fewer(e)).all(|e| sci_dup::is_test(&e.path));
        let doubt = doubt.or_else(|| tests.then(|| "only tests share these lines: cases of one test may say it better".into()));
        let doubt = doubt.or_else(|| fresh.is_some_and(|n| n < FILE).then(|| "a new file for a few lines".into()));
        let doubt = doubt.or_else(|| {
            let (user, home) = bound.iter().filter(|_| small).find_map(|(user, module)| Some((user, self.file_of(user, module).filter(|f| place::couples(self, f, user))?)))?;
            Some(format!("{user} would depend on {home} for a few lines"))
        });
        // Whoever reads the code names what it does better than words taken from it.
        if let Some((name, _)) = name.as_ref().filter(|_| takes.is_some() && open.is_none() && self.chosen.borrow().is_none()) {
            open = Some(Open { name: name.clone(), names: vec![name.clone()], ..Open::default() });
        }
        if let Some(open) = open.as_mut() {
            (open.values, open.differs, open.said, open.ends, open.gives) = (asks.values, asks.differs, asks.said, asks.ends, asks.gives);
        }
        if free.is_some() && doubt.is_none() && self.chosen.borrow().is_none() {
            if let Some(held) = name.as_ref().map(|n| n.0.clone()).or(kept) {
                let open = open.get_or_insert_with(|| Open { name: held.clone(), names: vec![held], named: true, ..Open::default() });
                // A new file has the name of what it holds, that is not known yet.
                let named = open.named;
                let new = |p: String| match p.rsplit_once('.').filter(|_| !named && !self.exists(&p)) {
                    Some((start, end)) => format!("{}<name>.{end}", start.rsplit_once('/').map_or(String::new(), |d| format!("{}/", d.0))),
                    None => p,
                };
                let all = match free.filter(|_| among.is_empty()) {
                    Some(home) => {
                        let texts: Vec<&Text> = made.iter().filter_map(|m| (*m.0).as_ref()).filter(|t| t.path != home || places.iter().any(|p| p.0 == home)).collect();
                        let code = draft.edits.iter().filter(|e| e.path == home).map(|e| e.text.as_str()).max_by_key(|t| t.len()).unwrap_or("");
                        texts.first().map_or(vec![home.to_owned()], |from| place::homes(self, &texts, from, code, &open.name, home))
                    }
                    None => among,
                };
                open.homes = all.into_iter().map(new).collect();
            }
        }
        let unsure = UNSURE.iter().find(|u| Some(u.lang) == lang);
        let sure = sure::sure(&sure::Facts { lang, takes, unnamed: open.is_some(), doubt: doubt.is_some(), files: count, placed, fewer: code });
        let added = takes.and(name).map(|n| n.0);
        // A function that only calls another one, for no line less.
        if passes && before <= after {
            return Err(SAME_SIZE.into());
        }
        // `edits` are in the places of the texts above; `last` in those of
        // the files as they are written. Each `\r\n` taken out above held
        // one `\n`, so a line here is the line on disk.
        let comments = self.lost_comments(&edits);
        Ok(Fix { sure, added, unsure, doubt, open, edits: last, diff, removed: before as i64 - after as i64, why, left, comments, places })
    }
}

/// How many parts of the file are not read. The grammar of Rust lets `pub #[inline] fn` through, its compiler does not.
fn unreadable(text: &Text) -> usize {
    let marks = || text.source.match_indices("#[").filter(|(at, _)| {
        let before = text.source[..*at].trim_end();
        let before = before.strip_suffix(')').and_then(|b| b.rsplit_once('(')).map_or(before, |b| b.0);
        before.ends_with("pub") && !before.ends_with("_pub")
    }).count();
    text.tree.unread.len() + if text.tree.lang == Lang::Rust { marks() } else { 0 }
}

/// A function of Rust that gives a borrowed value: of two it is given, its head must say which one.
fn unsaid(project: &Project, old: &Text, new: &Text) -> Option<String> {
    let tree = &new.tree;
    tree.functions().find_map(|f| {
        let (start, body) = (tree.node(f).start as usize, tree.node(tree.child(f, Role::Body)?).start as usize);
        let (name, head) = (tree.name(f), new.source.get(start..body)?);
        if name.is_empty() || old.source.contains(head.trim_end()) {
            return None;
        }
        let rest = &head[head.find(&format!("fn {name}"))? + 3 + name.len()..];
        let to_close = |s: &str, (open, close): (char, char)| {
            let mut depth = 0;
            s.char_indices().find(|(i, c)| {
                depth += i32::from(*c == open) - i32::from(*c == close && !s[..*i].ends_with('-'));
                depth == 0
            }).map(|(i, _)| i + 1)
        };
        let rest = if rest.starts_with('<') { &rest[to_close(rest, ('<', '>'))?..] } else { rest };
        let (params, after) = rest.split_at(to_close(rest, ('(', ')'))?);
        let given = after.split_once("->")?.1.split(" where").next()?;
        // What is borrowed there without a name.
        let bare = |s: &str| {
            // `struct Row<'a>`, given as `Row`, is borrowed too.
            let lent = |w: &&str| w.starts_with(char::is_uppercase) && !s.contains(&format!("{w}<'")) && types::lent(project, new, w).is_some();
            s.match_indices('&').filter(|(i, _)| !s[i + 1..].starts_with('\'')).count() + s.matches("'_").count() + project::words(s).filter(lent).count()
        };
        let named: std::collections::BTreeSet<&str> = params.split('\'').skip(1).filter_map(|p| project::words(p).next()).filter(|w| !matches!(*w, "_" | "static")).collect();
        let own = params.trim_start_matches('(').split(',').next().is_some_and(|p| p.contains("self") && p.contains('&'));
        (!given.contains("Fn") && !params.contains("Fn") && bare(given) > 0 && !own && bare(params) + named.len() != 1).then(|| name.to_owned())
    })
}

/// A type in the head of a new function of Rust that nothing else names in its module: nor does it import it.
fn unnamed(old: &Text, new: &Text) -> Option<String> {
    const EVERYWHERE: [&str; 30] = [
        "Self", "String", "Vec", "Option", "Result", "Box", "Fn", "FnMut", "FnOnce", "Iterator", "IntoIterator", "DoubleEndedIterator", "ExactSizeIterator", "Extend", "Clone", "Copy",
        "Send", "Sync", "Sized", "Default", "ToString", "ToOwned", "AsRef", "AsMut", "Into", "From", "TryFrom", "TryInto", "Drop", "Unpin",
    ];
    let (tree, source) = (&new.tree, &new.source);
    let module = |id: NodeId| tree.node(id).kind == Kind::Class && tree.node(id).op == sci_uast::Op::Namespace;
    tree.functions().find_map(|f| {
        let (start, body) = (tree.node(f).start as usize, tree.node(tree.child(f, Role::Body)?).start as usize);
        let head = source.get(start..body)?;
        if tree.name(f).is_empty() || old.source.contains(head.trim_end()) {
            return None;
        }
        // Its module, and those around that it takes everything from.
        let mut seen = (0, source.len());
        for at in std::iter::successors(Some(f), |n| Some(new.parents[*n as usize]).filter(|p| *p != NONE)).filter(|n| module(*n)) {
            seen = (tree.node(at).start as usize, tree.node(at).end as usize);
            if !source[seen.0..seen.1].contains("super::*") {
                break;
            }
            seen = (0, source.len());
        }
        let said: String = [(seen.0, start), (body, seen.1)].iter().filter(|(a, b)| a < b).flat_map(|(a, b)| source[*a..*b].split_inclusive('\n')).filter(|l| !l.trim_start().starts_with("//")).collect();
        let imported = |w: &str| said.split(';').filter_map(|s| s.rfind("use ").map(|i| &s[i..])).any(|s| project::words(s).any(|k| k == w));
        let bare = |text: &str, w: &str| {
            let named = |c: char| c.is_alphanumeric() || c == '_';
            text.match_indices(w).any(|(i, _)| !text[..i].ends_with(|c: char| named(c) || c == ':') && !text[i + w.len()..].starts_with(named))
        };
        project::words(head).find(|w| w.len() > 1 && !w.starts_with(extract::UNKNOWN) && w.starts_with(char::is_uppercase) && !EVERYWHERE.contains(w) && bare(head, w) && !bare(&said, w) && !imported(w)).map(str::to_owned)
    })
}

/// A name that the file imports or declares once more than it did, and not only once.
fn twice(old: &Text, new: &Text) -> Option<String> {
    let all = |t: &Text| {
        let mut out: BTreeMap<String, u32> = BTreeMap::new();
        let tree = &t.tree;
        for id in tree.tops() {
            let named = match tree.node(id).kind {
                // `export { a }` gives it to others, it declares nothing.
                Kind::Import if view::slice(t, id).starts_with("export") => Vec::new(),
                Kind::Import => tree.children(id).filter(|c| tree.node(*c).kind == Kind::ImportName).map(|c| tree.child(c, Role::Target).map_or(tree.name(c), |t| tree.name(t))).collect(),
                Kind::Function | Kind::Class => vec![tree.name(id)],
                Kind::Let => tree.with_role(id, Role::Target).filter(|t| tree.node(*t).kind == Kind::Name).map(|t| tree.name(t)).collect(),
                _ => Vec::new(),
            };
            named.into_iter().filter(|n| !n.is_empty()).for_each(|n| *out.entry(n.to_owned()).or_default() += 1);
        }
        out
    };
    let before = all(old);
    all(new).into_iter().find(|(name, n)| *n > 1 && *n > before.get(name).copied().unwrap_or(0)).map(|n| n.0)
}

/// A grammar reads `return` outside of any function, and a function that went with
/// the lines it was made of: a compiler does not.
fn broken(made: &[(Rc<Option<Text>>, Text)], adds: bool) -> Option<String> {
    let inside = |t: &Text, id: NodeId| std::iter::successors(Some(t.parents[id as usize]), |n| (*n != NONE).then(|| t.parents[*n as usize])).any(|n| n != NONE && t.tree.node(n).kind == Kind::Function);
    let astray = |t: &Text| t.tree.subtree(0).filter(|n| t.tree.node(*n).kind == Kind::Return && !inside(t, *n)).count();
    let mut kept: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    for (old, new) in made {
        let old = (**old).as_ref();
        if astray(new) > old.map_or(0, astray) {
            return Some("a place would return outside of its function".into());
        }
        for (t, was) in old.map(|t| (t, true)).into_iter().chain([(new, false)]).filter(|_| adds) {
            let tree = &t.tree;
            for id in tree.subtree(0).filter(|n| matches!(tree.node(*n).kind, Kind::Function | Kind::Class | Kind::Let) && !inside(t, *n)) {
                let names: Vec<&str> = if tree.node(id).kind == Kind::Let { tree.with_role(id, Role::Target).filter(|n| tree.node(*n).kind == Kind::Name).map(|n| tree.name(n)).collect() } else { vec![tree.name(id)] };
                for name in names.into_iter().filter(|n| !n.is_empty()) {
                    let n = kept.entry(name.to_owned()).or_default();
                    if was { n.0 += 1 } else { n.1 += 1 }
                }
            }
        }
    }
    // What only gets another function to call stays; what two files had may be in one.
    kept.into_iter().find(|(_, (was, is))| *was > 0 && *is == 0).map(|(name, _)| format!("`{name}` would be gone"))
}

/// Lines that say what the code does: not empty, not an import, not one line of
/// documentation.
fn weight(text: &Text) -> i64 {
    let imports: Vec<(usize, usize)> = text.tree.children(0).map(|c| text.tree.node(c)).filter(|n| n.kind == Kind::Import).map(|n| (n.start as usize, n.end as usize)).collect();
    let mut at = 0;
    text.source.split_inclusive('\n').filter(|l| {
        let start = at;
        at += l.len();
        let said = l.trim();
        let doc = said.starts_with("/**") && said.ends_with("*/") || said.len() > 6 && said.starts_with("\"\"\"") && said.ends_with("\"\"\"");
        !said.is_empty() && !doc && !imports.iter().any(|(a, b)| *a < start + l.len() && start < *b)
    }).count() as i64
}

/// The three reasons that say most: one is told once, whatever the copy, and
/// that the whole does not fit only when nothing says why a part does not.
fn tell(reasons: &mut Vec<Refusal>) {
    let mut seen = std::collections::HashSet::new();
    reasons.retain(|r| seen.insert(what(r).to_owned()));
    reasons.sort_by_key(|r| vague(r));
    reasons.truncate(3);
}

/// The reason, without the copy it is about.
fn what(reason: &str) -> &str {
    reason.split_once(": ").map_or(reason, |p| p.1)
}

fn vague(reason: &str) -> bool {
    matches!(what(reason), "they are not one in each file" | "the statements differ" | "they do not do the same" | "they are not declared the same")
}

/// Ways tried for one family in one file.
const WAYS: usize = 4;

/// What these places have in common, two by two, with each place that has it too.
fn ways<'a>(near: &[&Run<'a>], told: &mut Vec<(Vec<NodeId>, usize)>) -> Vec<Vec<Run<'a>>> {
    let mut ways: Vec<Vec<Run>> = Vec::new();
    for (i, a) in near.iter().enumerate().take(4) {
        for b in near.iter().skip(i + 1).take(8) {
            // Without what may leave the function around, then with it.
            for early in [false, true] {
                let Some((base, second)) = extract::common(a, b, early) else { continue };
                let mut chosen = vec![base, second];
                if chosen[0].meets(&chosen[1]) || ways.iter().any(|w| w[0].nodes == chosen[0].nodes) {
                    continue;
                }
                for more in near {
                    if let Some(more) = extract::again(&chosen[0], more, early).filter(|m| !chosen.iter().any(|c| c.meets(m))) {
                        chosen.push(more);
                    }
                }
                // The same lines elsewhere in these files, that nobody reported.
                let known = chosen.len();
                extract::others(&mut chosen, early);
                told.push((chosen[0].nodes.clone(), known));
                ways.push(chosen);
            }
        }
    }
    ways
}

/// Copies in one file can share a function there, whatever the others do;
/// where one file can take it from another, all of them can.
fn each_file<'a>(project: &Project, runs: &[Run<'a>], names: &[&str], drafts: &mut Vec<Draft>, reasons: &mut Vec<String>) {
    let mut groups: Vec<Vec<&Run>> = Vec::new();
    for r in runs {
        match groups.iter_mut().find(|g| g[0].text.path == r.text.path) {
            Some(group) => group.push(r),
            None => groups.push(vec![r]),
        }
    }
    if groups.len() > 1 {
        // The code holds what its tests share with it, not the reverse.
        let mut all: Vec<&Run> = runs.iter().collect();
        all.sort_by_key(|r| sci_dup::is_test(&r.text.path));
        groups.push(all);
    }
    for near in groups.iter().filter(|g| g.len() > 1) {
        // How many of each were reported.
        let mut told: Vec<(Vec<NodeId>, usize)> = Vec::new();
        let mut ways = ways(near, &mut told);
        // A function beside them that has most of the same: what all of them have.
        let beside = ways.iter().find_map(|w| dress::nearly(w, &[])).and_then(|(text, f)| Some(Run { whole: false, ..Run::of(&Func::of(text, f).ok()?) })).filter(|r| !r.nodes.is_empty() && !near.iter().any(|n| n.meets(r)));
        if let Some(beside) = &beside {
            let with: Vec<&Run> = near.iter().copied().chain([beside]).collect();
            let taken = |w: &Vec<Run>| w.iter().any(|r| r.text.path == beside.text.path && r.nodes.iter().all(|n| beside.nodes.contains(n) || beside.all().any(|b| b == *n)));
            let more = self::ways(&with, &mut told);
            ways.extend(more.into_iter().filter(|w| w.len() > near.len() && taken(w)));
        }
        if ways.is_empty() {
            reasons.push("the statements differ".into());
        }
        ways.sort_by_key(|w| std::cmp::Reverse(w[0].lines() * (w.len() - 1)));
        ways.truncate(WAYS);
        for all in ways {
            let mut chosen = extract::peeled(&all);
            // Less than what was reported: worth it only if the code gets shorter.
            let part = !chosen.iter().any(|c| near.iter().any(|r| r.text.path == c.text.path && r.nodes == c.nodes));
            let known = told.iter().find(|t| t.0 == all[0].nodes).map_or(chosen.len(), |t| t.1);
            let grown = extract::grown(&chosen).filter(|_| known >= chosen.len())
                .and_then(|all| extract::extract(project, &all, &extract::title(names)).ok().filter(|d| d.doubt.is_none() && !d.choice).map(|d| (all, d)));
            let mut done = match grown {
                Some((all, done)) => {
                    chosen = all;
                    Ok(done)
                }
                None => extract::extract(project, &chosen, &extract::title(names)),
            };
            let mut missed = None;
            if done.is_err() && known < chosen.len() {
                let one = &chosen[known];
                missed = Some(format!("the same lines stay in {}:{}", one.text.path, one.text.source[..one.span().0].lines().count() + 1));
                chosen.truncate(known);
                done = extract::extract(project, &chosen, &extract::title(names));
            }
            // One file cannot take it from the other: perhaps the reverse.
            for _ in 1..chosen.len() {
                if !done.as_ref().is_err_and(|why| why.contains("import each other") || why.contains("would be lost")) {
                    break;
                }
                chosen.rotate_left(1);
                done = extract::extract(project, &chosen, &extract::title(names));
            }
            match done {
                Ok(done) => drafts.push(Draft {
                    choice: done.choice,
                    among: if place::shares(chosen[0].text.tree.lang) { Vec::new() } else {
                        // Only those that have it can hold it.
                        let mut among = vec![done.path.clone()];
                        for r in &chosen {
                            if !among.contains(&r.text.path) { among.push(r.text.path.clone()); }
                        }
                        among
                    },
                    kept: None,
                    places: chosen.iter().map(|r| (r.text.path.clone(), r.text.tree.node(r.nodes[0]).start as usize)).collect(),
                    edits: done.edits,
                    why: done.how,
                    left: Vec::new(),
                    least: (part || chosen.iter().all(|r| r.whole)).then_some(LEAST),
                    forced: false,
                    home: Some(done.path.clone()),
                    name: Some((done.name, done.path)),
                    doubt: done.doubt.or(missed),
                    open: done.open,
                    placed: true,
                    wraps: chosen.iter().all(|r| r.whole),
                    hollow: !done.differs && chosen.iter().any(|r| r.alone()),
                    takes: Some(done.takes),
                    asks: done.asks,
                }),
                Err(why) => reasons.push(why),
            }
        }
    }
}

/// The function of a place: its first line may be that of a decorator.
fn at(text: &Text, place: &sci_engine::copies::Place) -> Option<NodeId> {
    // A function held by a variable is reported without a name.
    let named = |n: &NodeId| place.name.is_empty() || text.name(*n) == place.name;
    let line = |at: u32| text.source.as_bytes()[..at as usize].iter().filter(|b| **b == b'\n').count() as u32 + 1;
    text.at_line(place.lines.0).filter(|n| named(n)).or_else(|| {
        text.tree.functions().filter(named).find(|n| {
            let n = text.tree.node(*n);
            line(n.start) <= place.lines.0 && line(n.end) >= place.lines.1 && (!place.name.is_empty() || line(n.start) == place.lines.0)
        })
    })
}

/// What changes from one text to the other, line by line.
fn between(path: &str, old: &str, new: &str) -> Vec<Edit> {
    let starts = |s: &str| std::iter::once(0).chain(s.split_inclusive('\n').scan(0, |at, l| { *at += l.len(); Some(*at) })).collect::<Vec<usize>>();
    let (a, b) = (starts(old), starts(new));
    // A `\r` alone ends no line.
    let (from, to): (Vec<&str>, Vec<&str>) = (old.split_inclusive('\n').collect(), new.split_inclusive('\n').collect());
    let edits: Vec<Edit> = similar::TextDiff::from_slices(&from, &to).ops().iter().filter(|op| op.tag() != similar::DiffTag::Equal).map(|op| {
        let (from, to) = (op.old_range(), op.new_range());
        let at = |all: &[usize], i: usize| all.get(i).copied().unwrap_or(0);
        Edit { path: path.to_owned(), start: at(&a, from.start), end: at(&a, from.end), text: new[at(&b, to.start)..at(&b, to.end)].to_owned() }
    }).collect();
    if apply(old, edits.iter().collect()).is_ok_and(|s| s == new) {
        return edits;
    }
    vec![Edit { path: path.to_owned(), start: 0, end: old.len(), text: new.to_owned() }]
}

pub fn apply(source: &str, mut edits: Vec<&Edit>) -> Result<String, String> {
    edits.sort_by_key(|e| (e.start, e.end));
    let mut out = String::with_capacity(source.len());
    let mut last = 0;
    for edit in edits {
        if edit.start < last || edit.end > source.len() {
            return Err("two changes meet at one place".into());
        }
        if !source.is_char_boundary(edit.start) || !source.is_char_boundary(edit.end) {
            return Err("a change would cut a letter".into());
        }
        out += &source[last..edit.start];
        out += &edit.text;
        last = edit.end;
    }
    out += &source[last..];
    Ok(out)
}

/// Every function that is still there must do what it did.
fn same_results(project: Option<&Project>, old: &Text, new: &Text) -> Result<(), String> {
    // `cls.part(…)` is followed as `self.part(…)` is: the class is what is given either way.
    const CLASS: &str = "@classmethod";
    if new.tree.lang == Lang::Python && new.source.contains(CLASS) {
        let plain = |t: &Text| Text::read(&t.path, t.source.replace(CLASS, ""));
        if let (Some(old), Some(new)) = (plain(old), plain(new)) {
            return same_results(project, &old, &new);
        }
    }
    // `t.Helper()` only says which line a failure names.
    let helps = |l: &str| l.trim().strip_suffix(".Helper()").is_some_and(|t| project::words(t).next() == Some(t));
    if new.tree.lang == Lang::Go && new.source.lines().any(helps) {
        let plain = |t: &Text| Text::read(&t.path, t.source.lines().map(|l| if helps(l) { "\n".to_owned() } else { format!("{l}\n") }).collect::<String>());
        if let (Some(old), Some(new)) = (plain(old), plain(new)) {
            return same_results(project, &old, &new);
        }
    }
    let list = |t: &Text| {
        let mut out: Vec<(String, u32, NodeId)> = Vec::new();
        for f in t.tree.functions().filter(|f| t.tree.child(*f, Role::Body).is_some()) {
            let above = t.parents[f as usize];
            let name = t.name(f);
            let nested = t.tree.node(above).kind == Kind::Call;
            if name.is_empty() || nested {
                continue;
            }
            let nth = out.iter().filter(|o| o.0 == name).count() as u32;
            out.push((name, nth, f));
        }
        out
    };
    let (before, after) = (list(old), list(new));
    let count = |l: &[(String, u32, NodeId)], n: &str| l.iter().filter(|o| o.0 == n).count();
    for (name, nth, f) in &before {
        // One of several of that name went: which one is not known here.
        if count(&before, name) != count(&after, name) {
            continue;
        }
        let Some((_, _, g)) = after.iter().find(|o| o.0 == *name && o.1 == *nth) else { continue };
        if view::slice(old, *f) == view::slice(new, *g) {
            continue;
        }
        let budget = sci_run::Budget { inline: true, ..Default::default() };
        let verdict = sci_run::compare((&old.tree, *f), (&new.tree, *g), &budget);
        if let sci_run::Verdict::Different { input, left, right, .. } = verdict {
            let added = after.iter().filter(|a| count(&before, &a.0) == 0 && project::words(view::slice(new, *g)).any(|w| w == a.0.rsplit('.').next().unwrap_or(&a.0)));
            // The new function was not read through its calls: nothing was compared.
            if added.into_iter().any(|a| unfollowed((old, *f), new, (name, *nth), a.2, [&input, &left, &right], &budget)) {
                continue;
            }
            // Nor through a plain import of another file: one file cannot be read through it.
            if unfollowed_import((old, *f), new, *g, (name, *nth), [&input, &left, &right], &budget) {
                continue;
            }
            // Nor through a call, not there before, of a function of another file of the project,
            // with no import to take out: one file cannot be read through it either.
            if project.is_some_and(|p| calls_elsewhere(p, (old, *f), (new, *g))) {
                continue;
            }
            let with = if input.trim().is_empty() { "called with nothing".to_owned() } else { format!("with {}", kindly(&input)) };
            return Err(format!("{name} would change: {with}, {} before and {} after", kindly(&left), kindly(&right)));
        }
    }
    Ok(())
}

/// A value a run made up, without the mark sci gives it: `another object`.
fn kindly(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '@' || c == '⟨' {
            let close = c == '⟨';
            let mut hex = String::new();
            while chars.peek().is_some_and(|n| n.is_ascii_hexdigit()) {
                hex.push(chars.next().unwrap());
            }
            if hex.len() >= 12 && (!close || chars.peek() == Some(&'⟩')) {
                if close {
                    chars.next();
                }
                out.push_str("another object");
                continue;
            }
            out.push(c);
            out.push_str(&hex);
        } else {
            out.push(c);
        }
    }
    out
}

/// Does it end the same when what the function calls does nothing? Then the
/// execution never went into it: `Total._part(x)` is not always followed.
fn unfollowed(old: (&Text, NodeId), new: &Text, (name, nth): (&str, u32), added: NodeId, seen: [&String; 3], budget: &sci_run::Budget) -> bool {
    let Some((from, to)) = Func::of(new, added).ok().and_then(|f| f.code()) else { return false };
    let nothing = if new.tree.lang == Lang::Python { "pass" } else { "" };
    let Some(empty) = Text::read(&new.path, format!("{}{nothing}{}", &new.source[..from], &new.source[to..])) else { return false };
    let mut same = empty.tree.functions().filter(|f| empty.name(*f) == name && empty.tree.node(empty.parents[*f as usize]).kind != Kind::Call);
    let Some(g) = same.nth(nth as usize) else { return false };
    matches!(sci_run::compare((&old.0.tree, old.1), (&empty.tree, g), budget), sci_run::Verdict::Different { input, left, right, .. } if [&input, &left, &right] == seen)
}

/// Does it end the same when a plain import it calls is taken out? Then the
/// execution never went into that file: one file cannot be read through an import.
fn unfollowed_import(old: (&Text, NodeId), new: &Text, g: NodeId, (name, nth): (&str, u32), seen: [&String; 3], budget: &sci_run::Budget) -> bool {
    let tree = &new.tree;
    let called = |w: &str| project::words(view::slice(new, g)).any(|x| x == w);
    for id in tree.tops() {
        if tree.node(id).kind != Kind::Import {
            continue;
        }
        let plain = tree.children(id).filter(|i| tree.node(*i).kind == Kind::ImportName).any(|i| {
            let member = tree.name(i);
            let local = tree.child(i, Role::Target).map_or(member, |a| tree.name(a));
            local == member && called(local)
        });
        if !plain {
            continue;
        }
        let (start, end) = (tree.node(id).start as usize, tree.node(id).end as usize);
        let Some(source) = new.source.get(..start).zip(new.source.get(end..)).map(|(a, b)| format!("{a}{b}")) else { continue };
        let Some(empty) = Text::read(&new.path, source) else { continue };
        let mut same = empty.tree.functions().filter(|f| empty.name(*f) == name && empty.tree.node(empty.parents[*f as usize]).kind != Kind::Call);
        let Some(to) = same.nth(nth as usize) else { continue };
        if matches!(sci_run::compare((&old.0.tree, old.1), (&empty.tree, to), budget), sci_run::Verdict::Different { input, left, right, .. } if [&input, &left, &right] == seen) {
            return true;
        }
    }
    false
}

/// Does the function call now, and not before, a name that is not written in its file, that
/// another file of the project writes as a function, and that its own file
/// may read without an import: a package mate, in Swift, Go or Java.
fn calls_elsewhere(project: &Project, (old, f): (&Text, NodeId), (new, g): (&Text, NodeId)) -> bool {
    let tree = &new.tree;
    let last = |t: &Text, n: NodeId| t.tree.child(n, Role::Callee).map(|c| t.tree.name(c).rsplit(['.', ':']).next().unwrap_or("").to_owned());
    let before: std::collections::HashSet<String> = old.tree.subtree(f).filter(|n| old.tree.node(*n).kind == Kind::Call).filter_map(|n| last(old, n)).collect();
    let here: std::collections::HashSet<&str> = tree.functions().map(|f| tree.name(f).rsplit(['.', ':']).next().unwrap_or("")).collect();
    let called: Vec<String> = tree
        .subtree(g)
        .filter(|n| tree.node(*n).kind == Kind::Call)
        .filter_map(|c| last(new, c))
        .filter(|n| !n.is_empty() && !here.contains(n.as_str()) && !before.contains(n))
        .collect();
    if !matches!(tree.lang, Lang::Swift | Lang::Go | Lang::Java | Lang::Kotlin | Lang::CSharp) {
        return false;
    }
    called.iter().any(|name| {
        // `import Foundation` opens a whole module: the name may be of it, or of a file of the project.
        !matches!(project.meaning(&new.path, name), project::Meaning::Of(..))
            && project.paths.iter().filter(|p| *p != &new.path).any(|p| {
                project.unit(p).is_some_and(|u| u.lang == tree.lang && u.functions.iter().any(|f| f.name.rsplit(['.', ':']).next() == Some(name.as_str())))
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_not_followed_says_nothing() {
        let body = "        total = 0\n        for item in items:\n            total += item.price\n        return total\n";
        let old = format!("class Cart:\n    @staticmethod\n    def cost(items):\n{body}");
        let new = |body: &str| format!("class Cart:\n    @staticmethod\n    def _sum(items):\n{body}\n    @staticmethod\n    def cost(items):\n        return Cart._sum(items)\n");
        let read = |s: String| Text::read("a.py", s).unwrap();
        assert_eq!(same_results(None, &read(old.clone()), &read(new(body))), Ok(()));
        // One that is followed is still compared.
        let of = |head: &str, sign: &str| format!("{head}    total = 0\n    for item in items:\n        total {sign} item.price\n    return total\n");
        let before = read(of("def cost(items):\n", "+="));
        let after = |sign: &str| read(format!("{}\n\ndef cost(items):\n    return _sum(items)\n", of("def _sum(items):\n", sign)));
        assert!(same_results(None, &before, &after("-=")).is_err());
        assert_eq!(same_results(None, &before, &after("+=")), Ok(()));
    }

    #[test]
    fn rust_marks_come_after_attributes() {
        let of = |source: &str| unreadable(&Text::read("a.rs", source.into()).unwrap());
        assert!(of("pub(crate) #[inline] fn a() {}\n") > 0 && of("pub\n#[inline]\nfn a() {}\n") > 0);
        assert_eq!(of("#[inline]\npub fn a() {}\n\n#[test]\nfn is_pub() {}\n"), 0);
    }

    #[test]
    fn a_name_is_not_declared_twice() {
        let said = |path: &str, old: &str, new: &str| twice(&Text::read(path, old.into()).unwrap(), &Text::read(path, new.into()).unwrap());
        let ours = "const day = 1;\nexport { day };\n";
        assert_eq!(said("a.js", ours, &format!("import {{ day }} from './b.js';\n{ours}")).as_deref(), Some("day"));
        assert_eq!(said("a.js", ours, "import { day } from './b.js';\nexport { day };\n"), None);
        // Several first lines of one function were there before.
        let ways = "function f(a: string): void;\nfunction f(a: number): void;\nfunction f(a: any) {}\n";
        assert_eq!(said("a.ts", ways, ways), None);
    }

    #[test]
    fn a_name_that_says_nothing_is_asked_for() {
        assert!(name::thin("int") && !name::thin("parse_header"));
    }

    #[test]
    fn a_made_up_value_is_another_object() {
        assert_eq!(kindly("returns @d0613439a5b136c5"), "returns another object");
        assert_eq!(kindly("returns ⟨d0613439a5b136c5⟩"), "returns another object");
        assert_eq!(kindly("returns false"), "returns false");
        assert_eq!(kindly("with n=5, returns 1"), "with n=5, returns 1");
    }

    #[test]
    fn a_name_may_come_with_its_file() {
        let home = |head: &str| signature(head).map(|h| (h.name, h.types.get(GIVES).cloned(), h.home));
        let said = |name: &str, ty: Option<&str>, path: Option<&str>| Some((name.to_owned(), ty.map(str::to_owned), path.map(str::to_owned)));
        assert_eq!(home("rows in src/(app)/[id]/rows.ts // Reads them in order."), said("rows", None, Some("src/(app)/[id]/rows.ts")));
        assert_eq!(home("rows(path: { [K in Row]: string }) -> Row in ./a.ts"), said("rows", Some("Row"), Some("a.ts")));
        assert_eq!(home("rows(path) -> { [K in a.Row]: string }"), said("rows", Some("{ [K in a.Row]: string }"), None));
        assert_eq!(home("rows"), said("rows", None, None));
    }
}
