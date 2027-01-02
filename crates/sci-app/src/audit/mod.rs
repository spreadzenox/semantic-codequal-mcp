//! `sci audit`: one short list of what is worth changing in a project, from
//! everything sci knows. Each thing sci looks for is a [`Source`]; they all
//! give the same [`Item`], and what follows does not know which one spoke.
//!
//! An item is stated, with a chance and a gain, or is a [`Card`] to read, which
//! claims nothing: people are shown the first, agents may get a few of the second.
mod cut;
mod group;
pub mod guard;
mod sources;
mod twins;

use crate::measured::{self, Share, Size};
use crate::{App, Ready};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// Items shown unless asked otherwise. Fewer when fewer are sure.
pub const SHOWN: usize = 10;
/// Places named for one item; the count tells the rest.
const PLACES: usize = 6;
/// Tokens that cards may add to an answer to an agent, at four bytes each.
const CARDS: usize = 1_500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The same code in several places.
    Copy,
    /// Files or folders that are the same.
    Twin,
    /// The same constant, query, setting or condition.
    Rule,
    Unused,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Twin => "twin",
            Self::Rule => "rule",
            Self::Unused => "unused",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub path: String,
    /// `(0, 0)` for a whole file or folder.
    pub lines: (u32, u32),
    pub name: String,
}

impl Place {
    fn whole(&self) -> bool {
        self.lines == (0, 0)
    }

    /// Whether half of the lines of `other` are here.
    fn holds(&self, other: &Self) -> bool {
        let common = (self.lines.1.min(other.lines.1) + 1).saturating_sub(self.lines.0.max(other.lines.0));
        self.path == other.path && !self.whole() && !other.whole() && 2 * common > other.lines.1 - other.lines.0
    }

    /// `path:10-30 name`: what a reader needs to go there, in few tokens.
    fn said(&self) -> String {
        let lines = match self.lines {
            (0, 0) => String::new(),
            (a, b) if a == b => format!(":{a}"),
            (a, b) => format!(":{a}-{b}"),
        };
        let name = if self.name.is_empty() { String::new() } else { format!(" {}", self.name) };
        format!("{}{lines}{name}", self.path)
    }
}

/// Something sci says is so, and worth changing.
#[derive(Clone, Debug)]
pub struct Item {
    pub kind: Kind,
    pub places: Vec<Place>,
    /// How often such a thing is worth changing.
    pub chance: f32,
    /// Lines that would go, or no longer have to be kept equal by hand.
    pub lines: u32,
    /// One plain sentence.
    pub why: String,
    /// What is won, when it is not lines.
    pub gain: Option<String>,
    /// The next command, or the change in a few words.
    pub next: String,
    /// Other things said of the same places, told with this one.
    pub also: Vec<String>,
    /// What its source calls it, and those told with it: [`Source::detail`].
    pub ids: Vec<usize>,
    /// In a word, why only `--all` tells it. Empty when it is stated.
    pub held: &'static str,
    /// Of a kind no reader was shown: it is stated without a figure.
    pub unread: bool,
}

impl Item {
    /// The most lines that would go: where the places are not of one size, no other gives more than the shortest says.
    pub fn most(&self) -> u32 {
        let shortest = self.places.iter().map(|p| p.lines.1.saturating_sub(p.lines.0) + 1).min().unwrap_or(0);
        self.lines.min(shortest * (self.places.len() as u32).saturating_sub(1))
    }

    /// The same for the same problem after lines moved: its kind, files and names.
    pub fn key(&self) -> String {
        let mut places: Vec<String> = self.places.iter().map(|p| format!("{} {}", p.path, p.name)).collect();
        places.sort_unstable();
        format!("{} {}", self.kind.word(), places.join(", "))
    }
}

/// Something a source found and does not judge: how often it runs, what it
/// reaches, the code. Whoever reads it decides.
#[derive(Clone, Debug)]
pub struct Card {
    /// Changes when the code does: what was decided holds until then.
    pub key: String,
    pub text: String,
}

/// The project, read once for all sources.
pub struct Ground<'a> {
    pub app: &'a App,
    pub ready: Arc<Ready>,
    /// The folder told of, from the top; all when empty.
    pub under: String,
    /// The same as it was asked for, from where one stands.
    pub asked: Option<&'a str>,
    /// Only copies with a place here: what else is found is not wanted, and costs.
    pub only: Option<sci_dup::Only<'a>>,
    /// Also what is not sure.
    pub all: bool,
    /// See [`Asked::wide`].
    pub wide: bool,
    /// How many copies the project has, once they were looked for.
    pub size: OnceLock<Size>,
}

impl Ground<'_> {
    fn inside(&self, path: &str) -> bool {
        sci_engine::files::below(path, &self.under)
    }
}

/// One thing sci looks for.
pub trait Source: Sync + Send {
    fn name(&self) -> &'static str;
    /// Everything found, sure or not, without what costs time to say.
    fn find(&mut self, ground: &Ground) -> io::Result<Vec<Item>>;
    /// Holds back some of those that would be stated, for what costs time to know.
    fn weigh(&self, _: &Ground, _: &twins::Twins, _: Vec<&mut Item>) {}
    /// The evidence and the correction of the items about to be shown.
    fn detail(&self, _: &Ground, _: Vec<&mut Item>) {}
    /// What it leaves to the reader to judge, the most worth a look first.
    fn cards(&self) -> Vec<Card> {
        Vec::new()
    }
}

/// Told with the list to an agent, that can open the places: of 120 lines two readers called 76 and
/// 77 in 100 useful; of the 92 that one of them kept, 91 in 100 were useful to the other.
pub const ASK: &str = "Open each place first. About one line in four is not worth a change: tell the user only those you would change yourself, each with one line of reason.";

pub struct Asked<'a> {
    pub under: Option<&'a str>,
    pub limit: usize,
    /// Also what is less sure, and the sources that are not in the list yet.
    pub all: bool,
    /// For an agent that sorts it: also what half of its readers or more called useful, after the rest, but no copy of under eight statements.
    /// Proposed, and used by nothing: its bars are not held yet (bench/v5/audit/FLOOR.md).
    pub wide: bool,
    /// Cards may follow the list, but those already decided.
    pub cards: Option<&'a [String]>,
}

/// All that is stated of a project, the most to win first.
pub struct Stated {
    /// With the number of their source.
    pub items: Vec<(usize, Item)>,
    /// Left out: less likely to be worth it.
    pub less_sure: usize,
    /// Of these, the one to look at first.
    pub held: Option<(usize, Item)>,
    /// Sources that failed on this project, and why.
    pub failed: Vec<String>,
    sources: Vec<(Box<dyn Source>, f32)>,
}

/// Without evidence nor corrections, which only what is shown needs. What a
/// change wins or loses is the difference of two of these: see [`Item::key`].
/// `keep`: what is asked about, before one thing is told with another.
pub fn stated(ground: &Ground, all: bool, keep: impl Fn(&Item) -> bool) -> Stated {
    let mut sources = sources::all(all, ground.only.is_some(), ground.wide);
    // Together: a project is read in the time of the slowest.
    let found: Vec<io::Result<Vec<Item>>> = std::thread::scope(|s| {
        let running: Vec<_> = sources.iter_mut().map(|(source, _)| s.spawn(|| source.find(ground))).collect();
        running.into_iter().map(|r| r.join().unwrap_or_else(|_| Err(io::Error::other("failed on this project")))).collect()
    });
    let (mut twins, mut copies) = twins::twins(ground);
    // A question about some lines is none about whole files.
    if let (None, Ok(found)) = (ground.only, &found[0]) {
        copies.extend(cut::cuts(ground, found, &mut twins));
    }
    // Said beside the copies of code, and believed as they are.
    let (mut items, mut failed) = (copies.into_iter().map(|i| (0, i)).collect::<Vec<_>>(), Vec::new());
    for (n, found) in found.into_iter().enumerate() {
        match found {
            Ok(list) => items.extend(list.into_iter().map(|i| (n, i))),
            Err(why) => failed.push(format!("{}: {why}", sources[n].0.name())),
        }
    }
    let least = |n: usize| sources[n].1;
    let mut known = HashMap::new();
    let root = ground.app.engine().root();
    // What nobody uses is to be removed, not to be shared.
    let dead: Vec<Place> = items.iter().filter(|(n, i)| i.kind == Kind::Unused && i.gain.is_none() && i.chance >= least(*n)).flat_map(|(_, i)| i.places.clone()).collect();
    for (n, item) in &mut items {
        if item.kind != Kind::Twin && !(ground.only.is_some() && !all && item.chance < least(*n)) {
            let before = item.places.len();
            item.places.retain(|p| !*known.entry(p.path.clone()).or_insert_with(|| built(root, &p.path)));
            if item.kind == Kind::Copy {
                item.places.retain(|p| !dead.iter().any(|d| d.holds(p)));
            }
            // One place left is no copy.
            let alone = item.places.len() < 2 && before > 1;
            item.lines = if alone || item.places.is_empty() { 0 } else { item.lines * item.places.len() as u32 / before as u32 };
        }
    }
    items.retain(|(_, i)| i.lines > 0 && keep(i));
    // What a commit brings was measured as it is.
    if ground.only.is_none() {
        for (n, (source, least)) in sources.iter().enumerate() {
            source.weigh(ground, &twins, items.iter_mut().filter(|(of, i)| *of == n && i.chance >= *least).map(|(_, i)| i).collect());
        }
    }
    let grouped = group::group(items, &twins, least, all);
    Stated { items: grouped.told, less_sure: grouped.less_sure, held: grouped.held, failed, sources }
}

/// The first `limit` of the list, half of them from one source at most as long as
/// another has something to say: ten copies would hide what costs nothing to remove.
fn shared(list: Vec<(usize, Item)>, limit: usize) -> Vec<(usize, Item)> {
    let (mut from, half) = (HashMap::new(), limit.div_ceil(2));
    let (first, mut rest): (Vec<_>, Vec<_>) = list.into_iter().enumerate().partition(|(_, (of, _))| {
        let n = from.entry(*of).or_insert(0);
        *n += 1;
        *n <= half
    });
    let mut kept: Vec<_> = first.into_iter().take(limit).collect();
    rest.truncate(limit - kept.len());
    kept.extend(rest);
    kept.sort_unstable_by_key(|(n, _)| *n);
    kept.into_iter().map(|(_, i)| i).collect()
}

pub fn audit(app: &App, asked: &Asked) -> io::Result<Value> {
    let ready = app.ready(|_, _| {})?;
    let under = app.scope(&ready.state, asked.under).map_err(io::Error::other)?;
    let ground = Ground { app, ready, under, asked: asked.under, only: None, all: asked.all, wide: asked.wide, size: OnceLock::new() };
    let Stated { items: mut list, less_sure, held, failed, sources } = stated(&ground, asked.all, |_| true);
    let size = ground.size.get().copied().unwrap_or_default();
    let count = |list: &[(usize, Item)]| list.iter().filter(|(_, i)| i.gain.is_none()).map(|(_, i)| i.lines).sum::<u32>();
    let (total, all) = (list.len(), count(&list));
    list = shared(list, asked.limit.max(1));
    let before = count(&list);
    for (n, (source, _)) in sources.iter().enumerate() {
        source.detail(&ground, list.iter_mut().filter(|(of, _)| *of == n).map(|(_, i)| i).collect());
    }
    // What was looked at closely is worth less than it seemed.
    let lines = all - (before - count(&list));
    let mut out = json!({
        "problems": list.iter().map(|(_, i)| said(i, false, size)).collect::<Vec<_>>(),
        "total": total,
        "lines": lines,
        "less_sure": less_sure,
        "searched": {"files": ground.ready.state.files.len(), "functions": ground.ready.functions.docs.len()},
    });
    if let Some(other) = ground.ready.state.unread() {
        out["searched"]["not_read"] = other.into();
    }
    // An empty list, or a short one, must not hide something large.
    if let Some((_, item)) = held.filter(|(_, i)| i.most() >= twins::SHORT) {
        // Without evidence: that would cost more than the whole list, for a line.
        out["held_back"] = json!({
            "at": item.places.iter().take(PLACES).map(Place::said).collect::<Vec<_>>(),
            "lines": item.most(),
            "places": item.places.len(),
        });
    }
    if let Some(note) = app.narrowed(&ground.under, asked.under) {
        out["note"] = note.into();
    }
    if !failed.is_empty() {
        out["failed"] = json!(failed);
    }
    if let Some(decided) = asked.cards {
        let mut left = CARDS * 4;
        let cards = sources.iter().flat_map(|(s, _)| s.cards()).filter(|c| !decided.contains(&c.key));
        let kept: Vec<Value> = cards.take_while(|c| {
            let fits = c.text.len() <= left;
            left = left.saturating_sub(c.text.len());
            fits
        }).map(|c| json!({"key": c.key, "text": c.text})).collect();
        if !kept.is_empty() {
            out["to_read"] = kept.into();
        }
    }
    Ok(out)
}

/// One sentence, not a page of values: cut at a sentence or a clause, never
/// in the middle of a phrase.
fn short(text: &str) -> String {
    const MOST: usize = 220;
    if text.chars().count() <= MOST {
        return text.to_owned();
    }
    let cut: String = text.chars().take(MOST - 1).collect();
    let end = cut.rfind(". ").map(|at| at + 1).max(cut.rfind(';').map(|at| at + 1));
    match end {
        Some(at) if cut[..at].ends_with('.') => cut[..at].to_owned(),
        Some(at) => format!("{}…", cut[..at].trim_end()),
        None => sci_uast::cut(text, MOST),
    }
}

/// Packed for a browser from other files, which are the ones to change.
fn built(root: &Path, path: &str) -> bool {
    const PACKED: usize = 2_000;
    let web = path.rsplit_once('.').is_some_and(|(_, e)| matches!(e, "js" | "mjs" | "cjs" | "css"));
    web && std::fs::read(root.join(path)).is_ok_and(|text| text.split(|b| *b == b'\n').any(|line| line.len() > PACKED))
}

/// How often readers found such an item worth doing, in the list or in what a commit brings. The
/// chance of an item only chooses and orders: what is held back has no figure, but a reason.
fn share(i: &Item, commit: bool, size: Size) -> Option<Share> {
    match i.kind {
        _ if !i.held.is_empty() => None,
        Kind::Copy => Some(if commit { measured::GUARD } else { measured::copy(size) }),
        Kind::Unused if !commit && !i.unread => Some(measured::unused(size)),
        _ => None,
    }
}

fn said(i: &Item, commit: bool, size: Size) -> Value {
    let mut out = json!({
        "kind": i.kind.word(),
        "why": short(&i.why),
        "at": i.places.iter().take(PLACES).map(Place::said).collect::<Vec<_>>(),
        "next": i.next,
    });
    if let Some(share) = share(i, commit, size) {
        crate::tools::shares(&mut out, share);
        if !commit {
            out["sized"] = true.into();
        }
    } else if i.kind == Kind::Rule && i.chance > sources::UNKNOWN {
        out["chance"] = ((f64::from(i.chance) * 100.0).round() / 100.0).into();
    }
    if !i.held.is_empty() {
        out["held"] = i.held.into();
    }
    match &i.gain {
        Some(gain) => out["gain"] = gain.clone().into(),
        None => out["lines"] = i.lines.into(),
    }
    if i.places.len() > PLACES {
        out["places"] = i.places.len().into();
    }
    if !i.also.is_empty() {
        out["also"] = json!(i.also.iter().map(|a| short(a)).collect::<Vec<_>>());
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_agent_is_asked_to_look_before_it_tells() {
        assert!(crate::Tool::Audit.info().description.contains(super::ASK));
    }

    #[test]
    fn a_cut_sentence_ends_at_a_sentence_or_a_clause() {
        let sentences = "Short sentence. ".repeat(30);
        let cut = super::short(&sentences);
        assert!(cut.ends_with('.') && !cut.ends_with('…') && cut.chars().count() <= 220, "{cut}");
        let clauses = format!("{}; {}", "word ".repeat(10), "more words follow here ".repeat(20));
        let cut = super::short(&clauses);
        assert!(cut.ends_with(";…"), "{cut}");
        let plain = super::short(&"x".repeat(300));
        assert_eq!(plain.chars().count(), 220);
        assert!(plain.ends_with('…'), "{plain}");
    }

    #[test]
    fn half_of_the_list_is_left_to_the_others() {
        let item = |n: u32| super::Item { kind: super::Kind::Copy, places: Vec::new(), chance: 0.9, lines: n, why: String::new(), gain: None, next: String::new(), also: Vec::new(), ids: Vec::new(), held: "", unread: false };
        let list = |of: &[usize]| super::shared(of.iter().zip(0..).map(|(n, i)| (*n, item(i))).collect(), 4).iter().map(|(_, i)| i.lines).collect::<Vec<_>>();
        assert_eq!(list(&[0, 0, 0, 0, 0, 1, 1, 1]), [0, 1, 5, 6]);
        assert_eq!(list(&[0, 0, 0, 0, 0, 1]), [0, 1, 2, 5]);
        assert_eq!(list(&[0, 0, 0, 0, 0]), [0, 1, 2, 3]);
        assert_eq!(list(&[0, 1]), [0, 1]);
    }
}
