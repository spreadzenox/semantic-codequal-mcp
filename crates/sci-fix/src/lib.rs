//! Write the correction of a duplicate.
//!
//! One writer for ten languages. It moves text of the project and writes three
//! things of its own: a call, an import, the first line of a function; how
//! these look is the table of [`lang`]. Two ways, the one that removes the
//! most lines wins:
//!
//! - [`call`]: one copy is kept, the others call it or go;
//! - [`extract`]: the statements they share become a function they all call.
//!
//! What cannot be shown to be the same is refused, with the reason.
mod align;
mod call;
mod extract;
mod holes;
mod import;
mod lang;
mod project;
mod raise;
mod scopes;
mod types;
mod view;

pub use project::Project;

use extract::Run;
use sci_dup::{Level, Rank};
use sci_engine::copies::Family;
use sci_engine::pair::Text;
use sci_engine::{Engine, Functions, State};
use sci_uast::{Kind, NodeId, Role};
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
    /// Lines the project no longer has.
    pub removed: usize,
    pub why: String,
    /// Copies that stay as they are, and the reason.
    pub left: Vec<String>,
    /// Where the code that changed starts, before.
    pub places: Vec<(String, usize)>,
    /// Its language is one of `UNSURE`.
    pub unsure: Option<&'static Unsure>,
}

/// A language whose corrections failed too often to be written without a check.
#[derive(Debug, Serialize)]
pub struct Unsure {
    #[serde(skip)]
    lang: sci_uast::Lang,
    pub name: &'static str,
    /// Corrections that passed the tests of their project, of those the tests run.
    pub passed: u32,
    pub covered: u32,
}

/// Under 80 % in the last measure on projects the writer had never seen, or
/// fewer than 5 corrections run by their tests (bench/v4/repair, fourth wave,
/// e0ae5aa). Data only: a better measure takes the line away.
pub const UNSURE: &[Unsure] = &[Unsure { lang: sci_uast::Lang::Cpp, name: "C++", passed: 12, covered: 21 }];

/// Why nothing is proposed, in one line.
pub type Refusal = String;

/// Copies tried as the one to keep.
const KEPT: usize = 8;
/// Fewer lines than this are not worth a review; one more for a new function.
const LEAST: usize = 2;

pub fn propose(engine: &Engine, state: &State, _: &Functions, family: &Family) -> Result<Fix, Refusal> {
    Project::new(engine, state).propose(family)
}

/// What one way of writing gives, before it is checked.
struct Draft {
    edits: Vec<Edit>,
    why: String,
    left: Vec<String>,
    places: Vec<(String, usize)>,
    /// Lines it must remove.
    least: usize,
    /// One function gets a parameter to do what another one is named after:
    /// it must be worth it.
    forced: bool,
    /// The function it adds.
    name: Option<String>,
}

impl Draft {
    fn of(plan: call::Plan, functions: &[&Func]) -> Self {
        let place = |j: &usize| Some((functions[*j].text.path.clone(), functions[*j].code()?.0));
        Self {
            places: plan.merged.iter().filter_map(place).collect(),
            edits: plan.edits,
            why: plan.how,
            left: plan.refused,
            least: if plan.forced { 2 * LEAST } else { LEAST },
            forced: plan.forced,
            name: None,
        }
    }
}

impl Project<'_> {
    pub fn propose(&self, family: &Family) -> Result<Fix, Refusal> {
        self.propose_but(family, None)
    }

    /// The same, where the function `fresh` (its file and name) was just written:
    /// it is not the one to keep.
    pub fn propose_but(&self, family: &Family, fresh: Option<(&str, &str)>) -> Result<Fix, Refusal> {
        if family.rank == Rank::Foreign {
            return Err("generated or third-party code".into());
        }
        if family.level == Level::File {
            return Err("whole files: which one is the source is not written anywhere".into());
        }
        let texts: Vec<Rc<Option<Text>>> = family.places.iter().map(|p| self.text(&p.path)).collect();
        let mut drafts = Vec::new();
        let mut reasons = Vec::new();
        if family.level == Level::Region {
            let runs: Vec<Run> = family
                .places
                .iter()
                .zip(&texts)
                .filter_map(|(p, t)| Run::at_lines(t.as_ref().as_ref()?, p.lines))
                .collect();
            let names: Vec<&str> = family.places.iter().map(|p| p.name.as_str()).collect();
            each_file(self, &runs, &names, &mut drafts, &mut reasons);
        } else {
            let mut functions = Vec::new();
            for (place, text) in family.places.iter().zip(&texts) {
                let found = text.as_ref().as_ref().and_then(|t| Some((t, at(t, place)?)));
                match found.ok_or("it cannot be read".to_owned()).and_then(|(t, n)| Func::of(t, n)) {
                    Ok(f) => functions.push(f),
                    Err(why) => reasons.push(format!("{}: {why}", place.name)),
                }
            }
            functions.dedup_by(|a, b| a.text.path == b.text.path && a.node == b.node);
            if functions.len() > 1 {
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
                if fresh.is_some_and(|(path, name)| path == f.text.path && name == f.text.side(f.node).name()) {
                    continue;
                }
                match call::plan(self, &functions[i], &others) {
                    Ok(plan) => drafts.push(Draft::of(plan, &others)),
                    Err(why) => reasons.push(why),
                }
            }
            let runs: Vec<Run> = functions.iter().map(Run::of).filter(|r| r.nodes.len() > 1 || !r.nodes.is_empty() && r.lines() > 2).collect();
            let names: Vec<&str> = functions.iter().map(|f| f.name.as_str()).collect();
            each_file(self, &runs, &names, &mut drafts, &mut reasons);
            if drafts.is_empty() {
                // What stops the shared part says more than that the rest differs.
                reasons.retain(|r| r != "the statements differ");
                // Not all of it is the same: a part may be.
                let parts: Vec<Run> = runs.into_iter().map(|r| Run { whole: false, ..r }).collect();
                each_file(self, &parts, &names, &mut drafts, &mut reasons);
            }
        }
        // The one that removes most is tried first: reading and executing again takes time.
        drafts.sort_by_key(|d| (d.forced, std::cmp::Reverse(self.gain(d))));
        for draft in drafts {
            let new = draft.name.clone().zip(draft.edits.first().map(|e| e.path.clone()));
            match self.finish(draft) {
                Ok(fix) => {
                    if let Some((name, path)) = new {
                        self.give(&path, &name);
                    }
                    return Ok(fix);
                }
                Err(why) => reasons.push(why),
            }
        }
        let mut seen = std::collections::HashSet::new();
        reasons.retain(|r| seen.insert(r.clone()));
        reasons.truncate(3);
        Err(if reasons.is_empty() { "fewer than two copies can be read".into() } else { reasons.join("; ") })
    }

    /// Lines removed, before the imports that nobody uses any more.
    fn gain(&self, draft: &Draft) -> i64 {
        let lines = |s: &str| s.matches('\n').count() as i64;
        let old = |e: &Edit| self.text(&e.path).as_ref().as_ref().and_then(|t| t.source.get(e.start..e.end).map(lines)).unwrap_or(0);
        draft.edits.iter().map(|e| old(e) - lines(&e.text)).sum()
    }

    /// Apply, read again, execute again.
    fn finish(&self, mut draft: Draft) -> Result<Fix, Refusal> {
        for edit in &mut draft.edits {
            // The lines end as those of the file.
            if self.text(&edit.path).as_ref().as_ref().is_some_and(|t| t.source.contains("\r\n")) {
                edit.text = edit.text.replace("\r\n", "\n").replace('\n', "\r\n");
            }
        }
        let mut files: BTreeMap<&str, Vec<&Edit>> = BTreeMap::new();
        for edit in &draft.edits {
            files.entry(&edit.path).or_default().push(edit);
        }
        // Before anything is read again, which takes time; the imports nobody uses any more are not counted yet.
        const IDLE: i64 = 3;
        if self.gain(&draft) + IDLE < draft.least as i64 {
            return Err("it would not remove lines".into());
        }
        let (mut diff, mut before, mut after) = (String::new(), 0, 0);
        let mut more = Vec::new();
        let one = files.len() == 1;
        for (path, edits) in files {
            let text = self.text(path);
            let old = text.as_ref().as_ref().ok_or("it cannot be read")?;
            let read = |edits: Vec<&Edit>| Text::read(path, apply(&old.source, edits)?).ok_or("it cannot be read any more".to_owned());
            let mut new = read(edits.clone())?;
            let idle = import::unused(old, &new);
            if !idle.is_empty() {
                new = read(edits.into_iter().chain(&idle).collect())?;
                more.extend(idle);
            }
            if new.tree.unread.len() > old.tree.unread.len() {
                return Err("the result cannot be read".into());
            }
            if old.tree.lang == sci_uast::Lang::Go {
                let known = extract::unread(old);
                if let Some((_, name)) = extract::unread(&new).into_iter().find(|v| !known.contains(v)) {
                    return Err(format!("nothing would read `{name}` any more"));
                }
            }
            if one {
                same_results(old, &new)?;
            }
            before += old.source.lines().count();
            after += new.source.lines().count();
            diff += &similar::TextDiff::from_lines(&old.source, &new.source)
                .unified_diff()
                .context_radius(3)
                .header(&format!("a/{path}"), &format!("b/{path}"))
                .to_string();
        }
        if before < after + draft.least {
            return Err("it would not remove lines".into());
        }
        let Draft { mut edits, why, left, places, .. } = draft;
        edits.extend(more);
        let lang = edits.first().and_then(|e| self.unit(&e.path)).map(|u| u.lang);
        let unsure = UNSURE.iter().find(|u| Some(u.lang) == lang);
        Ok(Fix { unsure, edits, diff, removed: before - after, why, left, places })
    }
}

/// Ways tried for one family in one file.
const WAYS: usize = 3;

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
        let mut ways: Vec<Vec<Run>> = Vec::new();
        for (i, a) in near.iter().enumerate().take(4) {
            for b in near.iter().skip(i + 1).take(8) {
                let Some((base, second)) = extract::common(a, b) else { continue };
                let mut chosen = vec![base, second];
                if chosen[0].meets(&chosen[1]) || ways.iter().any(|w| w[0].nodes == chosen[0].nodes) {
                    continue;
                }
                for more in near {
                    if let Some(more) = extract::again(&chosen[0], more).filter(|m| !chosen.iter().any(|c| c.meets(m))) {
                        chosen.push(more);
                    }
                }
                ways.push(chosen);
            }
        }
        if ways.is_empty() {
            reasons.push("the statements differ".into());
        }
        ways.sort_by_key(|w| std::cmp::Reverse(w[0].lines() * (w.len() - 1)));
        ways.truncate(WAYS);
        for mut chosen in ways {
            let mut done = extract::extract(project, &chosen, &extract::title(names));
            // One file cannot take it from the other: perhaps the reverse.
            for _ in 1..chosen.len() {
                if !done.as_ref().is_err_and(|why| why.contains("import each other")) {
                    break;
                }
                chosen.rotate_left(1);
                done = extract::extract(project, &chosen, &extract::title(names));
            }
            match done {
                Ok(done) => drafts.push(Draft {
                    places: chosen.iter().map(|r| (r.text.path.clone(), r.text.tree.node(r.nodes[0]).start as usize)).collect(),
                    edits: done.edits,
                    why: done.how,
                    left: Vec::new(),
                    least: LEAST + 1,
                    forced: false,
                    name: Some(done.name),
                }),
                Err(why) => reasons.push(why),
            }
        }
    }
}

/// The function of a place: its first line may be that of a decorator.
fn at(text: &Text, place: &sci_engine::copies::Place) -> Option<NodeId> {
    let named = |n: &NodeId| text.side(*n).name() == place.name;
    let line = |at: u32| text.source.as_bytes()[..at as usize].iter().filter(|b| **b == b'\n').count() as u32 + 1;
    text.at_line(place.lines.0).filter(|n| named(n)).or_else(|| {
        text.tree.functions().filter(named).find(|n| {
            let n = text.tree.node(*n);
            line(n.start) <= place.lines.0 && line(n.end) >= place.lines.1
        })
    })
}

pub fn apply(source: &str, mut edits: Vec<&Edit>) -> Result<String, String> {
    edits.sort_by_key(|e| (e.start, e.end));
    let mut out = String::with_capacity(source.len());
    let mut last = 0;
    for edit in edits {
        if edit.start < last || edit.end > source.len() {
            return Err("two changes meet at one place".into());
        }
        out += &source[last..edit.start];
        out += &edit.text;
        last = edit.end;
    }
    out += &source[last..];
    Ok(out)
}

/// Every function that is still there must do what it did.
fn same_results(old: &Text, new: &Text) -> Result<(), String> {
    let list = |t: &Text| {
        let mut out: Vec<(String, u32, NodeId)> = Vec::new();
        for f in t.tree.functions().filter(|f| t.tree.child(*f, Role::Body).is_some()) {
            let above = t.parents[f as usize];
            let side = t.side(f);
            let nested = t.tree.node(above).kind == Kind::Call;
            if side.name().is_empty() || nested {
                continue;
            }
            let nth = out.iter().filter(|o| o.0 == side.name()).count() as u32;
            out.push((side.name().to_owned(), nth, f));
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
        if let sci_run::Verdict::Different { input, left, right } = verdict {
            return Err(format!("{name} would change: with {input}, {left} before and {right} after"));
        }
    }
    Ok(())
}
