//! What already exists: for a draft, and for a change.
use crate::either::Either;
use crate::around::{around, Around};
use crate::helpers::{Ask, Helper};
use crate::pair::{self, Compared, Side, Text};
use crate::record::Function;
use crate::store::Part;
use crate::twins::{self, Twin};
use crate::{files, Engine, Functions, Near, Question, State};
use sci_dup::diff::Swap;
use sci_dup::record::What;
use sci_find::terms::{self, Terms};
use sci_find::Doc;
use sci_meaning::Told;
use sci_uast::{Kind, Lang, NodeId, Role, Tree};
use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::{Arc, Mutex, OnceLock};

/// Candidates read and compared for each function asked about.
const READ: usize = 12;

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
/// Situations that say more than a likeness, and different outcomes among them: one more alert must be right.
const MANY: u32 = 40;
const VARIED: u32 = 4;
/// Functions of one change looked at so closely.
const SETTLED: usize = 12;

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

/// Two functions edited by one change are not told of each other when they were alike: whoever wrote it
/// saw both. From this share of the chance the pair has now, the resemblance was there before.
const ALREADY: f32 = 0.8;
/// Less likely than this, nobody is told: not worth looking at how close it was.
const FAINT: f32 = 0.2;

/// From here on the chance orders the candidates.
pub const SURE: f32 = 0.5;
/// Lines of the shortest function worth an interruption: of 20 announcements on one or two lines, none was
/// right for the two judges.
pub const WORTH: u32 = 3;
/// Tokens that one of two functions would lose if they were shared, for an interruption: of 154 alerts of
/// ten histories, 57 of the 76 from here on were right for two judges, 22 of the 78 others.
pub const SAVED: f32 = 40.0;

/// Statements from which the same code is told however little sharing it saves, but in tests, where each file keeps
/// its own `teardown`.
pub const EXACT: f32 = 5.0;

/// Bytes of the shortest function that could save `SAVED` tokens.
const LEAST: u32 = 120;

/// Statements from which the same code but for its values is told to who is about to write it.
pub const VALUES: f32 = 8.0;

/// An existing function, compared with the one asked about.
pub struct Candidate {
    pub path: String,
    pub name: String,
    pub lines: (u32, u32),
    /// Line of its name, where a function is named by one line.
    pub line: u32,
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
    /// It calls the function written, under another name than its own: the work was just shared.
    pub calls: bool,
    /// What holds it, when its name is that of what holds it and not of the
    /// function itself: it cannot be called by that name.
    pub holder: Option<String>,
    /// Another writing of the same job: run on many situations, both gave the same in all, and different things.
    pub proven: bool,
    /// A call in both may land on another definition, or `float` faces
    /// `double` where rounding can differ: that the two do the same is
    /// not known, however alike their texts are.
    pub uncertain: bool,
    /// Run beside the function written: situations where both did the same, and all of them.
    pub ran: Option<(u32, u32)>,
    /// Its body only raises, or gives back what it was given untouched.
    pub refuses: bool,
    /// The platform has each class write its own: see [`Side::imposed`].
    pub imposed: bool,
    /// It stands in a file that is the twin of the one written, and is this function there: said apart.
    pub twin: Option<Twin>,
    /// It exists only in the tests: production code cannot call it.
    pub tests_only: bool,
    doc: Doc,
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

    /// Long enough for its results to say that it is the same job.
    fn long(&self) -> bool {
        self.compared.as_ref().is_some_and(|c| c.statements() >= EXACT && c.may_be_alike())
    }

    /// What looks like the function written gave something else in most of the situations tried.
    pub fn other_work(&self) -> bool {
        self.ran.is_some_and(|(same, all)| all >= MANY && 2 * same < all)
    }

    /// Whether only its job is the same, not its text.
    pub fn rewritten(&self) -> bool {
        self.again > self.chance
    }

    /// Tokens that would go if the two were shared, a call and what differs taken off.
    pub fn saves(&self) -> f32 {
        self.compared.as_ref().map_or(0.0, Compared::saved)
    }

    /// The same code: at most, each has its own names for its locals.
    pub fn same_code(&self) -> bool {
        self.compared.as_ref().is_some_and(|c| c.diff.same())
    }

    /// The same code but for literals, constants and types: what one parameter or a few would cover. A name that is
    /// called or read on an object is no such value: the two then do different things.
    pub fn one_but_for_values(&self) -> bool {
        let value = |s: &Swap| match s.what {
            Some(What::Name) => ![&s.a, &s.b].iter().any(|n| n.starts_with(|c: char| c.is_lowercase() || c == '_' || c == '$')),
            _ => true,
        };
        self.compared.as_ref().is_some_and(|c| {
            let d = &c.diff;
            let whole = !d.rest && d.only_a.is_empty() && d.only_b.is_empty() && d.changed.is_empty();
            whole && c.statements() >= VALUES && d.swaps.iter().all(value)
        })
    }

    /// The same code, long enough that nobody would rather have it twice, and not of another system.
    pub fn exact(&self) -> bool {
        self.same_code() && !self.calls && self.twin != Some(Twin::System) && self.compared.as_ref().is_some_and(|c| c.statements() >= EXACT)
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
}

impl Written {
    /// What it repeats, when that is worth interrupting for: from the chance `least` on, or the same code.
    pub fn worth(&self, least: f32) -> Option<&Candidate> {
        self.repeats(least).filter(|c| self.enough(c))
    }

    /// The same, where sharing would save less: worth a line, no interruption.
    pub fn small(&self, least: f32) -> Option<&Candidate> {
        self.repeats(least).filter(|c| !self.enough(c))
    }

    /// The one rule of the hook, `check` and `guard`: sharing saves enough, or it is the same code to the last statement,
    /// were it with other values in a function long enough for that.
    fn enough(&self, c: &Candidate) -> bool {
        !c.uncertain && (c.saves() >= SAVED || (c.exact() || c.one_but_for_values() || c.proven && c.long()) && !sci_dup::is_test(&self.path))
    }

    fn repeats(&self, least: f32) -> Option<&Candidate> {
        let best = self.candidates.first()?;
        let lines = self.lines.1 - self.lines.0 + 1;
        let told = best.told? >= least || best.same_code();
        (lines >= WORTH && told && !best.calls && !best.imposed && best.twin.is_none()).then_some(best)
    }
}

#[derive(Default)]
pub struct Checked {
    pub written: Vec<Written>,
    /// Changed files that could not be read, or read in part: `(path, regions)`.
    pub unread: Vec<(String, Vec<(u32, u32)>)>,
    /// Those of which something could not be had this time, and may be the next: not what git holds, or not in time.
    pub lost: Vec<String>,
    pub files: usize,
}

/// Which functions of a text about to be written are looked at: all, all and by their meaning too however many they
/// are, those that may be the same code as another, or those and the new ones.
#[derive(Clone, Copy, PartialEq)]
enum Asked {
    All,
    Deep,
    Same,
    New,
}

/// See [`Engine::check_of`].
pub type Wanted<'a> = &'a (dyn Fn(&str, (u32, u32), bool) -> bool + Sync);

/// `None` inside: a file that could not be read.
type Shared = Arc<OnceLock<Option<Arc<Text>>>>;

/// A file as it was and as it is, or is about to be.
struct Change {
    path: String,
    text: Shared,
    now: Vec<(Function, Terms)>,
    before: Vec<(Function, Terms)>,
    /// What `before` was read from, `None` when there was no such file, and the same read to be compared.
    old: Option<Vec<u8>>,
    was: OnceLock<Option<Arc<Text>>>,
    /// Which functions of `now` are versions of one.
    either: OnceLock<Either>,
}

impl Change {
    fn new(engine: &Engine, path: String, text: Shared, now: Vec<(Function, Terms)>, old: Option<Vec<u8>>) -> Self {
        let before = old.as_ref().and_then(|b| engine.kept(&path, b).or_else(|| functions_of(&path, b))).unwrap_or_default();
        Self { path, text, now, before, old, was: OnceLock::new(), either: OnceLock::new() }
    }

    /// What `f` was when it was only edited: the functions of its name that the change does not leave as they
    /// were. Empty when it is new, were it one more function of a name that was there.
    fn earlier(&self, engine: &Engine, f: &Function) -> Vec<Side<'_>> {
        let gone = |b: &&(Function, Terms)| b.0.name == f.name && !self.now.iter().any(|n| n.0.name == b.0.name && n.1 == b.1);
        let mut gone = self.before.iter().filter(gone).peekable();
        if gone.peek().is_none() {
            return Vec::new();
        }
        let read = || engine.text_of(&self.path, self.old.as_ref()?);
        let Some(text) = self.was.get_or_init(read) else { return Vec::new() };
        gone.filter_map(|(b, _)| text.function(b.start, b.end)).collect()
    }

    /// The file as it is now, to know its twins.
    fn side(&self) -> Option<twins::Side<'_>> {
        let lang = self.text.get()?.as_ref()?.tree.lang;
        Some(twins::Side { path: &self.path, lang, functions: self.now.iter().map(|(f, terms)| (f, terms)).collect() })
    }

    /// Whether nothing of that name was there.
    fn named(&self, f: &Function) -> bool {
        !self.before.iter().any(|b| b.0.name == f.name)
    }

    /// Whether this one is one more than `before` held of the same name and code:
    /// the first as many as before are those left as they were.
    fn extra(&self, f: &Function, terms: &Terms) -> bool {
        let same = |x: &(Function, Terms)| x.0.name == f.name && x.1 == *terms;
        self.now.iter().filter(|x| same(x) && x.0.start <= f.start).count() > self.before.iter().filter(|x| same(x)).count()
    }

    /// Whether the change leaves `f` as it was.
    fn left(&self, f: &(Function, Terms)) -> bool {
        !self.extra(&f.0, &f.1)
    }
}

/// The functions of a text, with what each says.
fn functions_of(path: &str, text: &[u8]) -> Option<Vec<(Function, Terms)>> {
    let record = crate::safely(|| crate::record::compute(path, &String::from_utf8_lossy(text), ""))??;
    Some(record.functions.into_iter().zip(record.terms).collect())
}

/// The names of the functions of a text, for who has no index at hand.
pub fn names(path: &str, text: &str) -> Vec<String> {
    functions_of(path, text.as_bytes()).into_iter().flatten().map(|(f, _)| f.name).collect()
}

/// What [`Reader::settle`] saw.
struct Settled {
    proven: bool,
    ran: (u32, u32),
    verdict: Option<sci_run::Verdict>,
}

impl Settled {
    fn told(self, c: &mut Candidate) {
        (c.proven, c.ran) = (self.proven, Some(self.ran));
        if let (Some(compared), Some(verdict)) = (c.compared.as_mut(), self.verdict) {
            compared.verdict = Some(verdict);
        }
    }
}

/// Files read once however many candidates they hold.
struct Reader<'a> {
    engine: &'a Engine,
    texts: Mutex<HashMap<String, Shared>>,
    /// Whether likely pairs are executed: it explains a pair, and changes no chance.
    runs: bool,
}

/// Whether a value is only what it was given: its names, a tuple of them, or
/// their size. A name a local was given such a value keeps it; one given more
/// does not.
fn untouched(tree: &Tree, id: NodeId, params: &HashSet<&str>, locals: &HashMap<String, bool>) -> bool {
    fn sized(tree: &Tree, call: NodeId, params: &HashSet<&str>, locals: &HashMap<String, bool>) -> bool {
        let Some(callee) = tree.child(call, Role::Callee) else { return false };
        let last = tree.name(callee).rsplit(['.', ':']).next().unwrap_or("");
        matches!(last, "len" | "length" | "sizeof" | "count" | "size")
            && tree.with_role(call, Role::Arg).all(|a| untouched(tree, a, params, locals))
            && tree.child(callee, Role::Object).is_none_or(|o| untouched(tree, o, params, locals))
    }
    match tree.node(id).kind {
        Kind::Name => {
            let name = tree.name(id);
            params.contains(name) || locals.get(name).copied().unwrap_or(true)
        }
        Kind::Literal | Kind::This | Kind::Super | Kind::Type => true,
        Kind::Tuple | Kind::List | Kind::Set | Kind::Map | Kind::Entry | Kind::Composite => {
            tree.children(id).all(|c| untouched(tree, c, params, locals))
        }
        Kind::Member => tree.child(id, Role::Object).map_or(true, |o| untouched(tree, o, params, locals)),
        Kind::Call => sized(tree, id, params, locals),
        Kind::Unary if matches!(tree.node(id).op, sci_uast::Op::SizeOf | sci_uast::Op::TypeOf) => {
            tree.child(id, Role::Value).map_or(true, |v| untouched(tree, v, params, locals))
        }
        _ => false,
    }
}

/// Whether every path of the body raises, or returns what it was given
/// untouched: such a function does none of the job asked about, however
/// closely its words match them.
fn only_refuses(tree: &Tree, f: NodeId) -> bool {
    let params: HashSet<&str> = tree.with_role(f, Role::Param).map(|p| tree.name(p)).collect();
    let mut locals: HashMap<String, bool> = HashMap::new();
    let (mut throws, mut returns, mut bad) = (0, 0, false);
    let mut stack: Vec<NodeId> = tree.child(f, Role::Body).into_iter().collect();
    while let Some(id) = stack.pop() {
        if bad {
            break;
        }
        let push = |stack: &mut Vec<NodeId>, kids: Vec<NodeId>| stack.extend(kids.into_iter().rev());
        match tree.node(id).kind {
            Kind::Block => push(&mut stack, tree.children(id).collect()),
            Kind::If => {
                let mut kids = Vec::new();
                for role in [Role::Else, Role::Then] {
                    if let Some(c) = tree.child(id, role) {
                        kids.push(c);
                    }
                }
                push(&mut stack, kids);
            }
            Kind::Try | Kind::Catch | Kind::Case | Kind::Label => {
                let mut kids = Vec::new();
                for role in [Role::Body, Role::Catch, Role::Else, Role::Finally] {
                    kids.extend(tree.with_role(id, role));
                }
                push(&mut stack, kids);
            }
            Kind::Throw => throws += 1,
            Kind::Return => {
                returns += 1;
                if let Some(v) = tree.child(id, Role::Value) {
                    if !untouched(tree, v, &params, &locals) {
                        bad = true;
                    }
                }
            }
            Kind::Let | Kind::Assign => {
                let given = tree.with_role(id, Role::Value).all(|v| untouched(tree, v, &params, &locals));
                for t in tree.with_role(id, Role::Target) {
                    for n in tree.subtree(t).filter(|n| tree.node(*n).kind == Kind::Name) {
                        locals.insert(tree.name(n).to_owned(), given);
                    }
                }
            }
            Kind::Assert | Kind::ScopeDecl | Kind::Name | Kind::Literal | Kind::This | Kind::Super => {}
            // A nested function is its own body, not this one's path.
            Kind::Function | Kind::Class => {}
            _ => bad = true,
        }
    }
    !bad && throws > 0 && returns > 0
}

/// Whether both did the same in nearly all of the situations tried, and not always the one thing.
fn alike(a: &Side, b: &Side) -> bool {
    let budget = sci_run::Budget { worlds: TRIED.0, total: STEPS, ..Default::default() };
    let x = sci_run::alike((&a.text.tree, a.node), (&b.text.tree, b.node), &budget, TRIED.2);
    // A world where one alone refuses a value its type excludes is not counted.
    let all = x.same + x.differ;
    all >= TRIED.1 && x.outcomes >= 2 && x.same as f32 >= ALIKE.0 * all as f32
}

/// Methods of Go say their type before their name, where the others leave it to the class around them: `func (a *A)`
/// and `func (b *B)` are no more a difference than two classes are.
fn receivers(diff: &mut sci_dup::Diff, a: &Side, b: &Side) {
    let own = |s: &Side| {
        let tree = &s.text.tree;
        let first = tree.child(s.node, Role::Param).filter(|_| tree.lang == Lang::Go && tree.name(s.node).contains('.'))?;
        tree.child(first, Role::Type).map(|t| tree.name(t).to_owned())
    };
    let (Some(x), Some(y)) = (own(a), own(b)) else { return };
    if let Some(at) = diff.swaps.iter().position(|s| s.what.is_none() && s.a == x && s.b == y) {
        // It may be written in the body too.
        diff.swaps[at].times -= 1;
        if diff.swaps[at].times == 0 {
            diff.swaps.remove(at);
        }
    }
}

/// Two functions by the files that hold them and their places there.
type Two = [(crate::store::Key, u32); 2];

fn two(a: &Side, b: &Side) -> Option<Two> {
    Some([(a.text.key?, a.node), (b.text.key?, b.node)])
}

/// What was seen of two functions when they were run: it hangs on their files alone.
#[derive(Default)]
pub(crate) struct Tried {
    alike: HashMap<Two, bool>,
    verdicts: HashMap<Two, sci_run::Verdict>,
}

/// Pairs kept of each kind.
const TRIES: usize = 5000;

fn once<T: Clone>(engine: &Engine, two: Option<Two>, of: impl Fn(&mut Tried) -> &mut HashMap<Two, T>, run: impl FnOnce() -> T) -> T {
    let Some(two) = two else { return run() };
    let tried = || engine.tried.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(known) = of(&mut tried()).get(&two) {
        return known.clone();
    }
    let seen = run();
    let mut tried = tried();
    let kept = of(&mut tried);
    if kept.len() >= TRIES {
        kept.clear();
    }
    kept.insert(two, seen.clone());
    seen
}

/// The lines that hold a function, as the reader learnt them.
fn lines(source: &str, start: usize, end: usize) -> &str {
    let from = source[..start].rfind('\n').map_or(0, |i| i + 1);
    &source[from..source[end..].find('\n').map_or(source.len(), |i| end + i)]
}

fn places(functions: &Functions, docs: &[sci_find::Doc]) -> Vec<(String, u32)> {
    let place = |doc: &sci_find::Doc| {
        let (path, _, function) = functions.get(*doc);
        (path.to_owned(), function.anchor())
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
        text.get_or_init(|| self.engine.text(path));
        text
    }

    /// Whether both were seen to do the same.
    fn alike(&self, a: &Side, b: &Side) -> bool {
        once(self.engine, two(a, b), |t| &mut t.alike, || alike(a, b))
    }

    /// What running one beside the other says.
    fn execute(&self, a: &Side, b: &Side) -> sci_run::Verdict {
        let budget = sci_run::Budget { values: true, ..Default::default() };
        once(self.engine, two(a, b), |t| &mut t.verdicts, || pair::execute(a, b, &budget))
    }

    /// Looks closer at one candidate: whether another writing does the same whatever it was given, or what looks like it
    /// something else. Few pairs are run: those that nothing else settles.
    fn settle(&self, side: &Side, functions: &Functions, c: &Candidate) -> Option<Settled> {
        if c.compared.is_none() || c.same_code() || c.calls || c.imposed || c.twin.is_some() {
            return None;
        }
        let (path, _, function) = functions.get(c.doc);
        let text = self.load(path);
        let other = text.get()?.as_ref()?.function(function.start, function.end)?;
        let budget = sci_run::Budget { total: 4 * STEPS, ..Default::default() };
        let x = sci_run::alike((&side.text.tree, side.node), (&other.text.tree, other.node), &budget, MANY);
        // A world where one alone refuses a value its type excludes is not counted.
        let all = x.same + x.differ;
        let mut out = Settled { proven: false, ran: (x.same, all), verdict: None };
        if x.same == all && all >= MANY && x.outcomes >= VARIED {
            let verdict = self.around(side, &other).judge(self.execute(side, &other));
            let says = |s: &Side| {
                let tree = &s.text.tree;
                let constants = tree.subtree(s.node).filter(|n| tree.node(*n).kind == Kind::Literal).map(|n| tree.name(n).to_owned());
                let called = sci_run::called((tree, s.node)).into_iter().map(str::to_owned);
                constants.chain(called).collect::<std::collections::BTreeSet<_>>()
            };
            out.verdict = Some(match verdict {
                // A slip that changes nothing, `>=` for `>` before a clamp, was enough for this one. Another constant is not
                // one: no situation may have come near it.
                sci_run::Verdict::Hollow { worlds, coverage } if worlds >= MANY && says(side) == says(&other) => {
                    sci_run::Verdict::Equal { worlds, coverage, assuming: Vec::new() }
                }
                other => other,
            });
            out.proven = matches!(&out.verdict, Some(sci_run::Verdict::Equal { assuming, .. }) if assuming.is_empty());
        } else if let Some((input, left, right, proved)) = x.example {
            // One differing world, to show beside the count.
            if !matches!(c.compared.as_ref().and_then(|compared| compared.verdict.as_ref()), Some(sci_run::Verdict::Different { .. })) {
                out.verdict = Some(sci_run::Verdict::Different { input, left, right, proved });
            }
        }
        Some(out)
    }

    /// What each reads from its own file, that the other may not have.
    fn around(&self, a: &Side, b: &Side) -> Around {
        around(self.engine.root(), (a.text, &[a.node]), (b.text, &[b.node]))
    }

    /// The existing functions closest to `side`, best first.
    fn compare(
        &self,
        functions: &Functions,
        side: &Side,
        limit: usize,
        meaning: bool,
        keep: impl Fn(&str, &Function, Doc) -> bool + Sync,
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
            self.engine.near(functions, &asked, READ.max(limit), &keep)
        } else {
            let near = functions.index.search(&side.terms, READ.max(limit), &keep);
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
        let help: HashMap<Doc, _> = if meaning { self.engine.helpers(functions, &ask, &keep).into_iter().collect() } else { HashMap::new() };
        // What sets one apart from the other candidates.
        let place = |near_: &Near| {
            let others = || near.iter().filter(|n| n.doc != near_.doc ).map(|n| n.score);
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
        let tested = functions.tested();
        // Reading and running a dozen functions is most of what an answer takes.
        let mut out = crate::parallel(&near, |near| {
            let (path, _, function) = functions.get(near.doc);
            let text = self.load(path);
            let other = text.get().and_then(|t| t.as_ref()?.function(function.start, function.end));
            let refuses = other.as_ref().is_some_and(|o| only_refuses(&o.text.tree, o.node));
            let holder = other.as_ref().and_then(|o| o.text.inside(o.node));
            let (mut rewritten, mut imposed, mut uncertain) = (None, false, false);
            let mut compared = other.map(|other| {
                imposed = side.imposed(&other);
                uncertain = sci_run::uncertain((&side.text.tree, side.node), (&other.text.tree, other.node));
                let mut c = pair::compare(side, &other, &functions.index);
                receivers(&mut c.diff, side, &other);
                rewritten = meaning.then(|| again(near, &c.features));
                if self.runs && crate::model::PAIR.chance(&c.features).max(rewritten.unwrap_or(0.0)) >= EXECUTED {
                    c.verdict = Some(self.execute(side, &other));
                }
                if c.verdict.is_some() || c.diff.same() {
                    let around = self.around(side, &other);
                    around.tell(&mut c.diff);
                    c.verdict = c.verdict.take().map(|v| around.judge(v));
                }
                c
            });
            let named = |name: &'_ str| name.rsplit(['.', ':']).next().unwrap_or(name).to_owned();
            let written = named(side.name());
            let calls = named(&function.name) != written
                && text.get().and_then(|t| t.as_ref()?.function(function.start, function.end)).is_some_and(|o| sci_run::called((&o.text.tree, o.node)).contains(&*written));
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
                if self.alike(side, &other) {
                    chance_told = Some(ALIKE.1);
                    same_work = true;
                    // What was seen of it is said.
                    if c.verdict.is_none() {
                        let around = self.around(side, &other);
                        around.tell(&mut c.diff);
                        c.verdict = Some(around.judge(self.execute(side, &other)));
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
                line: function.anchor(),
                close: near.score,
                copies: places(functions, &near.copies),
                told: chance_told,
                chance: compared
                    .as_ref()
                    .map(|c| crate::model::PAIR.chance(&c.features)),
                again: rewritten,
                compared,
                calls,
                holder,
                imposed,
                proven: false,
                uncertain,
                ran: None,
                refuses,
                twin: None,
                tests_only: tested[near.doc as usize],
                doc: near.doc,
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
        if !sci_dup::is_test(&side.text.path) {
            tests_last(&mut out);
        }
        out.truncate(limit);
        out
    }

    /// Whether the change edited both this function, `earlier` before it, and the candidate, already as close.
    /// Of one edited alone the other may have been forgotten.
    fn already(&self, functions: &Functions, earlier: &[Side], c: &Candidate, changes: &[Change]) -> bool {
        let Some(now) = c.compared.as_ref() else { return false };
        let chance = crate::model::PAIR.chance(&now.features);
        if earlier.is_empty() || chance.max(c.told.unwrap_or(0.0)).max(c.again.unwrap_or(0.0)) < FAINT {
            return false;
        }
        let close = |other: &Side| {
            earlier.iter().any(|side| {
                let was = pair::compare(side, other, &functions.index);
                (was.diff.same() || !now.diff.same()) && crate::model::PAIR.chance(&was.features) >= ALREADY * chance
            })
        };
        let (path, _, function) = functions.get(c.doc);
        let edited = changes.iter().find(|x| x.path == path).and_then(|x| {
            let f = x.now.iter().find(|f| (f.0.start, f.0.end) == (function.start, function.end))?;
            (!x.left(f)).then(|| x.earlier(self.engine, &f.0))
        });
        match edited {
            // Empty when the change writes it too: it was not there.
            Some(others) => others.iter().any(close),
            None => false,
        }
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
        let same = pair.same || untried && text.function(function.start, function.end).is_some_and(|other| self.alike(side, &other));
        Some(if same { ALIKE.1 } else { told })
    }
}

/// Whether the words asked for speak of the tests: what is wanted is test code itself.
pub fn asks_for_tests(words: &str) -> bool {
    let path = |chunk: &str| sci_dup::is_test(chunk.trim_matches(|c: char| !(c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-'))));
    words.split_whitespace().any(|chunk| path(chunk))
        || words.split(|c: char| !c.is_alphanumeric()).any(|word| {
            let word = word.to_lowercase();
            matches!(word.as_str(), "test" | "tests" | "testing" | "spec" | "specs" | "unittest" | "unittests" | "mock" | "mocks" | "fixture" | "fixtures" | "e2e")
        })
}

/// One function once: a whole function and a piece of it are found apart,
/// but they anchor at the same line. The higher figure stands.
fn one_line_once(list: Vec<Candidate>) -> Vec<Candidate> {
    let figure = |c: &Candidate| c.told.unwrap_or(0.0).max(c.likely().unwrap_or(0.0)).max(c.close);
    let mut out: Vec<Candidate> = Vec::new();
    for cand in list {
        match out.iter().position(|o| o.path == cand.path && o.line == cand.line) {
            Some(i) if figure(&cand) > figure(&out[i]) => out[i] = cand,
            Some(_) => {}
            None => out.push(cand),
        }
    }
    out
}

/// Those that exist only in the tests, after the others, in the order found.
/// An exact copy stays where its chance puts it: it is not a suggestion by
/// words, and a short helper of the tests is still not the closest.
fn tests_last(list: &mut Vec<Candidate>) {
    let mut prod: Vec<Candidate> = Vec::with_capacity(list.len());
    let mut test: Vec<Candidate> = Vec::new();
    for c in list.drain(..) {
        if c.tests_only && !c.exact() {
            test.push(c);
        } else {
            prod.push(c);
        }
    }
    prod.extend(test);
    *list = prod;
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
        self.find_from(functions, path, draft, limit, None)
    }

    /// As `find`, with the file the draft was read from left out of the answers:
    /// it is no answer to itself, wherever it was meant to go.
    pub fn find_from(
        &self,
        functions: &Functions,
        path: &str,
        draft: &str,
        limit: usize,
        from: Option<&str>,
    ) -> Vec<Candidate> {
        let text = Text::draft(path, draft);
        if let Some(side) = text.as_ref().and_then(Text::longest) {
            let name = side.name();
            // The draft may already be written where it is meant to go.
            let own = functions.written(path, name, &side.terms);
            let functions = &functions.before(own);
            let itself = |doc: Doc| Some(functions.docs[doc as usize]) == own && *functions.terms(doc) == side.terms;
            let reader = Reader::new(self);
            let mut out = reader.compare(functions, &side, limit, true, |place, _, doc| !itself(doc) && from.is_none_or(|o| o != place));
            let file = self.drafted(functions, path, draft);
            // Given without its file, it is an answer too, and changes none of the others.
            if path.starts_with("draft.") && own.is_some() && file.is_none() && from.is_none() {
                out.splice(0..0, reader.compare(functions, &side, 1, true, |_, _, doc| itself(doc)));
                out.truncate(limit);
            }
            if let Some((path, line)) = &file {
                out.iter_mut().for_each(|c| c.copies.retain(|c| (&c.0, c.1) != (path, *line)));
            }
            if let Some(from) = from {
                out.iter_mut().for_each(|c| c.copies.retain(|(p, _)| p.as_str() != from));
            }
            let first = out.len().min(BOTH);
            let told = crate::parallel(&out[..first], |c| crate::safely(|| reader.both(functions, &side, c)).flatten());
            told.into_iter().zip(&mut out).for_each(|(told, c)| c.told = told.or(c.told));
            let seen = crate::parallel(&out[..out.len().min(NEAREST as usize)], |c| crate::safely(|| reader.settle(&side, functions, c)).flatten());
            seen.into_iter().zip(&mut out).filter_map(|(seen, c)| Some((seen?, c))).for_each(|(seen, c)| seen.told(c));
            // Seen to do what the draft does, it comes before what nothing says to. Its chance stays: of 40 such pairs that
            // readers judged, mostly of one line, none was worth sharing for both.
            let sure = |c: &Candidate| c.proven || c.same_code() || c.told >= Some(ALIKE.1) && !c.other_work();
            if let Some(at) = out.iter().position(|c| c.proven).filter(|_| !sure(&out[0])) {
                out[..=at].rotate_right(1);
            }
            if !sci_dup::is_test(&side.text.path) {
                tests_last(&mut out);
            }
            return one_line_once(out);
        }
        one_line_once(self.words(functions, draft, limit))
    }

    /// Where the draft stands, when it is a file of the project: its path, and the line of what is asked about. It is no
    /// answer to itself.
    pub fn drafted(&self, functions: &Functions, path: &str, draft: &str) -> Option<(String, u32)> {
        let text = Text::draft(path, draft)?;
        let side = text.longest()?;
        let (file, at) = functions.written(path, side.name(), &side.terms)?;
        let (place, outline) = &functions.files[file as usize];
        let whole = || files::text(&self.root().join(&**place)).is_ok_and(|text| text.trim() == draft.trim());
        whole().then(|| (place.to_string(), outline.functions[at as usize].start_line))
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
        let functions = &functions.before(side.as_ref().and_then(|s| functions.written(path, s.name(), &s.terms)));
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
            for_tests: asks_for_tests(words),
        };
        let near = self.near(functions, &asked, limit, |_| true);
        let tested = functions.tested();
        let reader = Reader::new(self);
        near.into_iter()
            .map(|near| {
                let (path, _, function) = functions.get(near.doc);
                let (refuses, holder) = {
                    let text = reader.load(path);
                    match text.get().and_then(|t| t.as_ref()?.function(function.start, function.end)) {
                        Some(o) => (only_refuses(&o.text.tree, o.node), o.text.inside(o.node)),
                        None => (false, None),
                    }
                };
                Candidate {
                    path: path.to_owned(),
                    name: function.name.clone(),
                    lines: (function.start_line, function.end_line),
                    line: function.anchor(),
                    close: near.score,
                    copies: places(functions, &near.copies),
                    told: None,
                    chance: None,
                    again: None,
                    compared: None,
                    calls: false,
                    holder,
                    imposed: false,
                    proven: false,
                    uncertain: false,
                    ran: None,
                    refuses,
                    twin: None,
                    tests_only: tested[near.doc as usize],
                    doc: near.doc,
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
        self.check_of(state, functions, base, limit, &|_, _, _| true)
    }

    /// The same, for the functions that `wanted` accepts: their file, their lines,
    /// and whether nothing of their name was there.
    pub fn check_of(
        &self,
        state: &State,
        functions: &Functions,
        base: &str,
        limit: usize,
        wanted: Wanted,
    ) -> io::Result<Checked> {
        let root = self.root();
        let changed = self.changed(base)?;
        let mut out = Checked::default();
        let known: HashMap<&str, usize> = functions
            .files
            .iter()
            .enumerate()
            .map(|(i, (path, _))| (path.as_str(), i))
            .collect();
        let reader = Reader::new(self);
        let mut todo = Vec::new();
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
            todo.push((path, i));
        }
        let changes = crate::parallel(&todo, |(path, i)| {
            let old = files::at(root, base, path).ok()?;
            let now = functions.files[*i].1.functions.iter().cloned().zip(functions.terms_in(*i).iter().cloned()).collect();
            Some(Change::new(self, path.clone(), reader.load(path), now, old))
        });
        // Taken for a new file, all of it would be told as written now.
        out.lost = todo.iter().zip(&changes).filter(|(_, c)| c.is_none()).map(|((path, _), _)| path.clone()).collect();
        let changes: Vec<Change> = changes.into_iter().flatten().collect();
        let (written, lost) = self.examine(functions, &reader, &changes, true, limit, Asked::All, wanted);
        out.written = written;
        out.lost.extend(lost);
        out.lost.sort_unstable();
        out.lost.dedup();
        Ok(out)
    }

    /// What the functions at these places repeat, whatever git says of them: `(path, first and last line)` of files that
    /// the index holds as they are. Nothing is executed: somebody waits.
    pub fn written_twice(&self, functions: &Functions, places: &HashSet<(String, (u32, u32))>, limit: usize) -> Vec<Written> {
        self.at(functions, places, limit, Asked::All)
    }

    /// The functions that are there and most like those at these places, by their words and meaning too: a helper that
    /// was not called seldom has the text of what was written instead.
    pub fn closest(&self, functions: &Functions, places: &HashSet<(String, (u32, u32))>, limit: usize) -> Vec<Written> {
        self.at(functions, places, limit, Asked::Deep)
    }

    fn at(&self, functions: &Functions, places: &HashSet<(String, (u32, u32))>, limit: usize, which: Asked) -> Vec<Written> {
        let reader = Reader { runs: false, ..Reader::new(self) };
        let files = functions.files.iter().enumerate().filter(|(_, (path, _))| places.iter().any(|p| p.0 == *path));
        let changes: Vec<Change> = files.map(|(i, (path, outline))| {
            let now = outline.functions.iter().cloned().zip(functions.terms_in(i).iter().cloned()).collect();
            Change::new(self, path.to_string(), reader.load(path), now, None)
        }).collect();
        self.examine(functions, &reader, &changes, true, limit, which, &|path, lines, _| places.contains(&(path.to_owned(), lines))).0
    }

    /// All that an answer of [`Engine::check`] hangs on beside the functions: the commit, and the files that are not
    /// as they were there, with what tells whether they change again.
    pub fn stamp(&self, base: &str) -> io::Result<String> {
        use std::os::unix::fs::MetadataExt;
        let commit = files::git(self.root(), &["rev-parse", "--verify", base]).ok_or_else(|| io::Error::other(format!("git does not know the commit `{base}` here")))?;
        let mut out = String::from_utf8_lossy(&commit).into_owned();
        for path in self.changed(base)? {
            let now = std::fs::symlink_metadata(self.root().join(&path)).map(|m| (m.mtime(), m.mtime_nsec(), m.ctime_nsec(), m.len()));
            out.push_str(&format!("{path}\0{now:?}\n"));
        }
        Ok(out)
    }

    /// The files that are not as they were at `base` (from [`Engine::since`]).
    pub fn changed(&self, base: &str) -> io::Result<Vec<String>> {
        let mut changed = self.names(&["diff", "--name-only", "--relative", "-z", "--diff-filter=d", base, "--"])?;
        changed.extend(self.untracked()?);
        changed.sort_unstable();
        changed.dedup();
        Ok(changed)
    }

    /// The same, with the gone files: a name they held may be lost.
    pub fn changed_gone(&self, base: &str) -> io::Result<Vec<String>> {
        let mut changed = self.changed(base)?;
        changed.extend(self.names(&["diff", "--name-only", "--relative", "-z", "--diff-filter=D", base, "--"])?);
        changed.extend(self.renamed_from(base)?);
        changed.sort_unstable();
        changed.dedup();
        Ok(changed)
    }

    /// Where renames moved from, still at `base`: their names may be lost to who was not updated.
    fn renamed_from(&self, base: &str) -> io::Result<Vec<String>> {
        let out = files::git(self.root(), &["diff", "--name-status", "-z", "--relative", "--diff-filter=R", "--find-renames", base, "--"])
            .ok_or_else(|| io::Error::other(format!("git diff failed for {base}")))?;
        let mut paths = Vec::new();
        let mut fields = out.split(|b| *b == 0).filter(|f| !f.is_empty());
        while let Some(status) = fields.next() {
            if status.first() == Some(&b'R') {
                if let Some(old) = fields.next() {
                    paths.push(String::from_utf8_lossy(old).into_owned());
                }
                fields.next();
            }
        }
        Ok(paths)
    }

    /// The files that git does not follow yet, and is not told to leave out.
    pub(crate) fn untracked(&self) -> io::Result<Vec<String>> {
        self.names(&["ls-files", "--others", "--exclude-standard", "-z"])
    }

    fn names(&self, args: &[&str]) -> io::Result<Vec<String>> {
        let out = files::git(self.root(), args).ok_or_else(|| io::Error::other(format!("git {} failed", args.join(" "))))?;
        Ok(out.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned()).collect())
    }

    /// The functions of a text that the index still holds from when a file said it.
    fn kept(&self, path: &str, text: &[u8]) -> Option<Vec<(Function, Terms)>> {
        let key = crate::store::key(path, text);
        let outline: crate::Outline = self.store.get(&key, Part::Functions)?;
        Some(outline.functions.into_iter().zip(self.store.get::<Vec<Terms>>(&key, Part::Terms)?).collect())
    }

    /// Whether a function that `keep` wants may be the same code as one that says `terms`: nearly all of the
    /// same statements, operators and constants. Read off the index, before anything is compared.
    fn may_be_there(&self, functions: &Functions, terms: &Terms, keep: impl Fn(Doc) -> bool) -> bool {
        let own: Vec<(u32, u16)> = terms::made(terms).collect();
        let all: u32 = own.iter().map(|t| u32::from(t.1)).sum();
        let least = all - all / 5;
        if own.len() < 3 {
            return true;
        }
        let mut shared = vec![0u32; functions.docs.len()];
        for (term, count) in &own {
            functions.index.each(*term, |doc, n| shared[doc as usize] += u32::from(n.min(*count)));
        }
        let size = |doc: Doc| terms::made(functions.terms(doc)).map(|t| u32::from(t.1)).sum::<u32>();
        (0..).zip(&shared).any(|(doc, n)| *n >= least && keep(doc) && *n >= size(doc) - size(doc) / 5)
    }

    /// The functions of a new text that hold the same code as one that exists, before it is written, and what each
    /// repeats: [`Engine::before_writing`] without the functions that only resemble another. The writer waits.
    pub fn same_before_writing(&self, functions: &Functions, path: &str, text: &str, limit: usize) -> Vec<Written> {
        self.before(functions, path, text, limit, Asked::Same)
    }

    /// The same, with every function that is new there: one that nearly repeats another is worth a word before it is
    /// written, where an edit of what stands seldom is.
    pub fn new_before_writing(&self, functions: &Functions, path: &str, text: &str, limit: usize) -> Vec<Written> {
        self.before(functions, path, text, limit, Asked::New)
    }

    /// What writing `text` to `path` would repeat, before it is written. Nothing is
    /// executed: the writer waits.
    pub fn before_writing(
        &self,
        functions: &Functions,
        path: &str,
        text: &str,
        limit: usize,
    ) -> Vec<Written> {
        self.before(functions, path, text, limit, Asked::All)
    }

    fn before(&self, functions: &Functions, path: &str, text: &str, limit: usize, which: Asked) -> Vec<Written> {
        if text.len() as u64 > files::MAX_BYTES || files::left_out(self.root(), path, text) {
            return Vec::new();
        }
        let Some(now) = functions_of(path, text.as_bytes()) else {
            return Vec::new();
        };
        let mut change = Change::new(self, path.to_owned(), Shared::default(), now, files::read(&self.root().join(path)).ok());
        let mut asked = HashSet::new();
        if which != Asked::All {
            // Nobody is stopped for less; those left as they were are not looked at.
            let tall = |f: &Function| f.end_line - f.start_line + 1 >= WORTH;
            // Of a shorter one, sharing would never save enough to stop for; a test repeats the others in its own words.
            let few = change.now.iter().filter(|f| change.named(&f.0)).count() <= DEEP;
            let new = |f: &Function| which == Asked::New && few && f.end - f.start >= LEAST && !sci_dup::is_test(path) && change.named(f);
            let there = |f: &(Function, Terms)| {
                let elsewhere = |doc| {
                    let (other, _, o) = functions.get(doc);
                    let there = other != path
                        || o.name != f.0.name && change.now.iter().any(|n| n.0.name == o.name)
                        || o.name == f.0.name && functions.terms(doc) == &f.1 && change.extra(&f.0, &f.1);
                    there && tall(o)
                };
                tall(&f.0) && !change.left(f) && (new(&f.0) || self.may_be_there(functions, &f.1, elsewhere))
            };
            let there = crate::parallel(&change.now, there);
            asked = change.now.iter().zip(there).filter(|(_, there)| *there).map(|((f, _), _)| (f.start_line, f.end_line)).collect();
            if asked.is_empty() {
                return Vec::new();
            }
        }
        let read = crate::safely(|| Text::read(path, text.to_owned())).flatten();
        change.text = Arc::new(read.map(Arc::new).into());
        self.examine(
            functions,
            &Reader { runs: false, ..Reader::new(self) },
            &[change],
            false,
            limit,
            which,
            &|_, lines, _| which == Asked::All || asked.contains(&lines),
        ).0
    }

    /// `indexed`: the index holds the new text of these files. With the files of which a function could not be read.
    fn examine(
        &self,
        functions: &Functions,
        reader: &Reader,
        changes: &[Change],
        indexed: bool,
        limit: usize,
        which: Asked,
        wanted: Wanted,
    ) -> (Vec<Written>, Vec<String>) {
        let todo: Vec<(&Change, &(Function, Terms))> = changes
            .iter()
            .flat_map(|c| c.now.iter().map(move |f| (c, f)))
            .filter(|(c, f)| !c.left(f) && wanted(&c.path, (f.0.start_line, f.0.end_line), c.named(&f.0)))
            .collect();
        // Looking for another writing of the same job takes longer.
        let written = |c: &Change| c.now.iter().filter(|f| !c.left(f)).count();
        let deep = which == Asked::Deep || changes.iter().map(written).sum::<usize>() <= DEEP;
        let known: HashMap<&str, usize> = functions.files.iter().enumerate().map(|(i, (path, _))| (path.as_str(), i)).collect();
        let twin = |change: &Change, f: &Function, c: &Candidate| {
            // What another system does cannot be called, whatever its name; else only the same function is the twin.
            let named = twins::named(&change.path, &c.path)?;
            let last = |name: &'_ str| name.rsplit(['.', ':']).next().unwrap_or(name).to_owned();
            if named != Twin::System && last(&c.name) != last(&f.name) {
                return None;
            }
            let (own, other) = (change.side()?, functions.side(*known.get(c.path.as_str())?));
            // One function in each: `lib/utils.py` is written by who does not know what `app/utils.py` has.
            let one = own.functions.len() == 1 && other.functions.len() == 1;
            twins::between(&own, &other).filter(|t| *t != Twin::Copy || !one)
        };
        let one = |(change, (f, terms)): &(&Change, &(Function, Terms))| {
            // The index holds it, or what it was: neither makes its words less rare.
            let own = if indexed { Some(terms) } else { change.before.iter().find(|b| b.0.name == f.name).map(|b| &b.1) };
            let functions = &own.map_or_else(|| functions.clone(), |own| functions.without(own));
            let text = change.text.get()?.as_ref()?;
            let side = text.function(f.start, f.end)?;
            let elsewhere = |path: &str, o: &Function, doc: Doc| {
                if path != change.path {
                    return true;
                }
                if indexed {
                    let apart = || change.either.get_or_init(|| Either::of(text)).apart((f.start_line, f.end_line), (o.start_line, o.end_line));
                    return (o.end <= f.start || o.start >= f.end) && !(o.name == f.name && apart());
                }
                // The index still holds the old text: its version of this
                // function, and what the new text drops or renames, are not
                // there to be reused.
                o.name != f.name && change.now.iter().any(|n| n.0.name == o.name)
                    || o.name == f.name && functions.terms(doc) == terms && change.extra(f, terms)
            };
            let earlier = change.earlier(self, f);
            let mut candidates = reader.compare(functions, &side, READ.max(limit), deep, |path, o, doc| elsewhere(path, o, doc));
            // Looked at one after the other: no more than are shown.
            let edited: &[Change] = if indexed { changes } else { &[] };
            let mut kept = 0;
            candidates.retain(|c| {
                let keep = kept < limit && !reader.already(functions, &earlier, c, edited);
                kept += usize::from(keep);
                keep
            });
            for c in &mut candidates {
                c.twin = twin(change, f, c);
            }
            Some(Written {
                path: change.path.clone(),
                name: f.name.clone(),
                lines: (f.start_line, f.end_line),
                new: change.named(f),
                candidates,
            })
        };
        let written = crate::parallel(&todo, |x| crate::safely(|| one(x)).flatten());
        // The first candidate is the one told. Which pairs are read hangs on nothing but the change.
        let mut worth: Vec<(usize, &Unread)> = written.iter().enumerate().filter_map(|(i, w)| Some((i, w.as_ref()?.candidates.first()?.unread.as_ref()?))).collect();
        // Who is about to write is stopped for nothing less, and the same code needs no reading.
        let stops = |c: &Candidate| c.saves() >= SAVED && !c.same_code() && !c.calls && c.twin.is_none();
        worth.retain(|(i, _)| matches!(which, Asked::All | Asked::Deep) || written[*i].as_ref().is_some_and(|w| w.candidates.first().is_some_and(stops)));
        worth.sort_by(|(i, a), (j, b)| b.known.total_cmp(&a.known).then(i.cmp(j)));
        let mut left = BATCH;
        worth.retain(|(_, pair)| {
            let fits = pair.bytes <= left;
            left = if fits { left - pair.bytes } else { 0 };
            fits
        });
        let read = crate::parallel(&worth, |(i, _)| {
            let ((change, (f, _)), w) = (todo[*i], written[*i].as_ref()?);
            let side = change.text.get()?.as_ref()?.function(f.start, f.end)?;
            crate::safely(|| reader.both(functions, &side, &w.candidates[0])).flatten().map(|told| (*i, told))
        });
        let mut written = written;
        for (i, told) in read.into_iter().flatten() {
            if let Some(best) = written[i].as_mut().and_then(|w| w.candidates.first_mut()) {
                best.told = Some(told);
            }
        }
        // Those that would be told, but for how little it saves; and another writing that is told.
        let closer = |w: &Written| {
            let small = w.small(ALIKE.1).is_some_and(Candidate::long);
            w.new && !sci_dup::is_test(&w.path) && (small || w.repeats(ALIKE.1).is_some_and(Candidate::rewritten))
        };
        let small: Vec<usize> = written.iter().enumerate().filter(|(_, w)| w.as_ref().is_some_and(closer)).map(|(i, _)| i).take(SETTLED).collect();
        let seen = crate::parallel(&small, |i| {
            let ((change, (f, _)), w) = (todo[*i], written[*i].as_ref()?);
            let side = change.text.get()?.as_ref()?.function(f.start, f.end)?;
            crate::safely(|| reader.settle(&side, functions, &w.candidates[0])).flatten()
        });
        for (i, seen) in small.into_iter().zip(seen) {
            if let (Some(seen), Some(best)) = (seen, written[i].as_mut().and_then(|w| w.candidates.first_mut())) {
                seen.told(best);
            }
        }
        let lost = todo.iter().zip(&written).filter(|(_, w)| w.is_none()).map(|((c, _), _)| c.path.clone()).collect();
        (written.into_iter().flatten().collect(), lost)
    }
}
