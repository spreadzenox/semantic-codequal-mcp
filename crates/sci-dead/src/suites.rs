//! Tests as their runners see them, and what else of the project each of them tests.
use crate::{gate::{self, RING}, link::{From as Holder, Graph, Id}, read::{self, Facts, How, NONE}, text, Finding, Kept};
use sci_uast::{Kind, Lang, NodeId, Role, Tree};
use std::collections::{HashMap, HashSet};

const GROUPS: [&str; 8] = ["describe", "suite", "context", "xdescribe", "fdescribe", "ddescribe", "xcontext", "module"];
const CASES: [&str; 9] = ["it", "test", "specify", "xit", "fit", "xtest", "ftest", "bench", "xspecify"];
/// Objects that hold them: `Deno.test`, `QUnit.module`.
const RUNNERS: [&str; 4] = ["Deno", "QUnit", "Bun", "vitest"];

/// Does a runner find it by this name?
pub fn named(lang: Lang, name: &str) -> bool {
    match lang {
        Lang::Python | Lang::Ruby | Lang::Swift | Lang::Php => name.starts_with("test"),
        Lang::Go => ["Test", "Benchmark", "Example", "Fuzz"].iter().any(|p| name.starts_with(p)) && name != "TestMain",
        _ => false,
    }
}

/// Marks of what runs around tests: they are for all of them.
pub fn prepares(mark: &str) -> bool {
    ["Before", "After", "SetUp", "Setup", "TearDown", "Cleanup", "Initialize", "DataProvider"].iter().any(|w| mark.contains(w))
}

/// The word of `it.only('…', …)`, `test.each(rows)('…', …)`, `Deno.test(…)`.
fn word(tree: &Tree, id: NodeId) -> Option<&str> {
    let mut at = tree.child(id, Role::Callee)?;
    let mut last = "";
    loop {
        match tree.node(at).kind {
            Kind::Name => {
                let name = tree.name(at);
                return Some(if RUNNERS.contains(&name) { last } else { name });
            }
            Kind::Member => {
                last = tree.name(at);
                at = tree.child(at, Role::Object)?;
            }
            Kind::Call => at = tree.child(at, Role::Callee)?,
            _ => return None,
        }
    }
}

fn written(tree: &Tree, id: NodeId) -> Option<(&str, bool)> {
    let node = tree.node(id);
    if node.kind != Kind::Call || node.role != Role::Child {
        return None;
    }
    let word = word(tree, id)?;
    let group = GROUPS.contains(&word);
    let told = tree.children(id).any(|c| tree.node(c).role == Role::Arg && matches!(tree.node(c).kind, Kind::Function | Kind::Call | Kind::Name));
    ((group || CASES.contains(&word)) && told).then_some((word, group))
}

/// A test of JavaScript or a group of them: what to call it.
pub fn call(tree: &Tree, id: NodeId) -> Option<String> {
    let (word, _) = written(tree, id)?;
    let first = tree.children(id).find(|c| tree.node(*c).role == Role::Arg)?;
    let said = sci_uast::cut(tree.name(first).trim_matches(['"', '\'', '`']), 61);
    Some(format!("{word} \"{said}\""))
}

/// Groups that lose all of their tests go with what prepares them.
pub fn emptied(tree: &Tree, spans: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let gone = |id: NodeId| spans.iter().any(|s| s.0 <= tree.node(id).start && tree.node(id).end <= s.1);
    let mut out = Vec::new();
    for id in tree.subtree(0).filter(|id| written(tree, *id).is_some_and(|w| w.1)) {
        let mut cases = tree.subtree(id).skip(1).filter(|c| written(tree, *c).is_some_and(|w| !w.1)).peekable();
        if cases.peek().is_some() && cases.all(gone) {
            out.push((tree.node(id).start, tree.node(id).end));
        }
    }
    out
}

/// A runner that finds no test in a file of tests says that it fails.
pub fn none_left(tree: &Tree, text: &str) -> bool {
    match tree.lang {
        Lang::JavaScript | Lang::TypeScript => !tree.subtree(0).any(|c| written(tree, c).is_some_and(|w| !w.1)) && !text.contains("export ") && !text.contains("exports") && !text.contains("assert"),
        Lang::Java | Lang::Kotlin => !["@Test", "@ParameterizedTest", "@RepeatedTest", "@TestFactory", "@TestTemplate", "abstract ", "extends "].iter().any(|w| text.contains(w)),
        _ => false,
    }
}

/// A test, or a whole file of them, and what else of the project it names.
#[derive(Clone, Debug, PartialEq)]
pub struct Tester {
    pub path: String,
    /// Nothing for the whole file.
    pub span: Option<(u32, u32)>,
    pub name: String,
    pub line: u32,
    /// Alive declarations it names, by file, line and path: why it stays.
    live: Vec<(String, u32, String)>,
    /// No test by itself: a helper that nothing tells.
    not_a_test: bool,
    /// A file and the name of a declaration that stands in no other dead one.
    dead: Vec<(String, String)>,
}

/// What tests know of the project.
pub struct Suites<'a> {
    graph: &'a Graph<'a>,
    files: &'a [Facts],
    /// What runs without the tests.
    alive: &'a [bool],
    /// Who names each declaration of the tests that is not a test itself.
    helped: HashMap<Id, Vec<Holder>>,
}

impl<'a> Suites<'a> {
    pub fn new(graph: &'a Graph<'a>, files: &'a [Facts], alive: &'a [bool]) -> Suites<'a> {
        let helpers: HashSet<Id> = (0..alive.len()).filter(|id| (graph.decl(*id).test || graph.file(*id).test) && !graph.decl(*id).case).collect();
        let named = graph.named_from(&helpers);
        let helped = helpers.iter().map(|id| (*id, named.of(*id))).filter(|(_, from)| !from.is_empty()).map(|(id, from)| (id, from.into_iter().filter(|f| !matches!(f.2, How::Text | How::Folder)).map(|f| f.0).collect())).collect();
        Suites { graph, files, alive, helped }
    }

    fn within(&self, mut at: Option<Id>, whole: Id) -> bool {
        while let Some(a) = at {
            if a == whole {
                return true;
            }
            at = self.graph.above(a);
        }
        false
    }

    /// Declarations outside of the tests that it names: alive, and dead.
    fn names(&self, from: Holder) -> (Vec<Id>, Vec<Id>) {
        let (file, decl) = match from {
            Holder::Decl(d) => (self.graph.decls[d].0, Some(d)),
            Holder::File(f) => (f, None),
        };
        let own = |used: &&read::Use| decl.is_none_or(|d| self.within((used.from != NONE).then(|| self.graph.held(file).start + used.from as usize), d));
        let (mut live, mut dead) = (Vec::new(), Vec::new());
        for used in self.files[file].uses.iter().filter(own).filter(|u| !matches!(u.how, How::Module | How::All | How::Folder)) {
            let found = self.graph.targets(file, used).0;
            // `self._cart()`, written in the tests too: it is theirs.
            if found.iter().any(|id| self.graph.decls[*id].0 == file) && self.files[file].test {
                continue;
            }
            for id in found.into_iter().filter(|id| !self.graph.decl(*id).test && !self.graph.file(*id).test && Some(*id) != decl) {
                match self.alive[id] {
                    // A text tests nothing by itself.
                    true if used.how == How::Text => {}
                    true => live.push(id),
                    false => dead.push(id),
                }
            }
        }
        (live, dead)
    }

    fn tester(&self, from: Holder) -> Tester {
        let (live, dead) = self.names(from);
        let top = |id: Id, alive: bool| {
            let mut top = id;
            while let Some(above) = self.graph.above(top).filter(|a| self.alive[*a] == alive) {
                top = above;
            }
            top
        };
        let mut dead: Vec<(String, String)> = dead.into_iter().map(|id| {
            let top = top(id, false);
            (self.graph.file(top).path.clone(), self.graph.decl(top).path.clone())
        }).collect();
        dead.sort_unstable();
        dead.dedup();
        let mut live: Vec<(String, u32, String)> = live.into_iter().map(|id| {
            let top = top(id, true);
            (self.graph.file(top).path.clone(), self.graph.decl(top).line, self.graph.decl(top).path.clone())
        }).collect();
        live.sort_unstable();
        live.dedup();
        match from {
            Holder::File(f) => Tester { path: self.files[f].path.clone(), span: None, name: text::file_name(&self.files[f].path).to_owned(), line: 1, live, dead, not_a_test: false },
            Holder::Decl(d) => {
                let decl = self.graph.decl(d);
                Tester { path: self.graph.file(d).path.clone(), span: Some(decl.span), name: decl.path.clone(), line: decl.line, live, dead, not_a_test: false }
            }
        }
    }

    /// The tests that would not run without what stands in one of these places.
    pub fn of(&self, from: impl IntoIterator<Item = Holder>) -> Vec<Tester> {
        let mut queue: Vec<Holder> = from.into_iter().collect();
        let mut seen: HashSet<Holder> = HashSet::new();
        let mut out: Vec<Tester> = Vec::new();
        while let Some(from) = queue.pop() {
            if !seen.insert(from) {
                continue;
            }
            let Holder::Decl(d) = from else {
                out.push(self.tester(from));
                continue;
            };
            let decl = self.graph.decl(d);
            let users: Vec<Holder> = self.helped.get(&d).into_iter().flatten().copied().filter(|u| !matches!(u, Holder::Decl(u) if self.within(Some(*u), d))).collect();
            if decl.case || !users.is_empty() {
                out.push(self.tester(from));
                queue.extend(users);
            } else if let Some(above) = self.graph.above(d) {
                queue.push(Holder::Decl(above));
            } else {
                // `setUp` leads to its class; a fixture is asked for by a name that nothing tells.
                let holds = self.graph.held(self.graph.decls[d].0).any(|id| self.graph.decl(id).case && self.within(Some(id), d));
                let mut tester = self.tester(from);
                if !holds {
                    tester.not_a_test = true;
                }
                out.push(tester);
            }
        }
        out.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
        // A file that goes whole takes its tests along.
        let whole: HashSet<String> = out.iter().filter(|t| t.span.is_none()).map(|t| t.path.clone()).collect();
        out.retain(|t| t.span.is_none() || !whole.contains(&t.path));
        out
    }

    /// The same for all that a file holds.
    pub fn of_file(&self, file: usize, loaders: &[usize]) -> Vec<Tester> {
        let mut out: Vec<Tester> = Vec::new();
        for g in loaders.iter().copied().filter(|g| self.files[*g].test) {
            let mut from: Vec<Holder> = Vec::new();
            for used in &self.files[g].uses {
                let (decls, files) = self.graph.targets(g, used);
                let named = decls.iter().any(|d| self.graph.decls[*d].0 == file);
                // The line that imports it says nothing of who needs it.
                let loads = files.contains(&file) && (used.from != NONE || matches!(used.how, How::Text | How::Path));
                if named || loads {
                    from.push(if used.from == NONE { Holder::File(g) } else { Holder::Decl(self.graph.held(g).start + used.from as usize) });
                }
            }
            if from.is_empty() {
                from.push(Holder::File(g));
            }
            out.extend(self.of(from));
        }
        out.dedup();
        out
    }
}

/// What tests alone use, and that these tests may go with: all else that they name
/// goes too, or is tested by others.
pub fn covered<'f>(found: &'f [Finding], sure: impl Fn(&Finding) -> bool, leaves: impl Fn(&Finding) -> bool) -> Vec<&'f Finding> {
    let mut out: Vec<&Finding> = found.iter().filter(|f| f.group == "test_only" && f.kind != "dependency" && f.why != RING && !f.risky && !f.tests.is_empty() && (f.kind == "file" || !f.spans.is_empty()) && leaves(f)).collect();
    let sure: HashSet<(&str, &str)> = found.iter().filter(|f| sure(f) && leaves(f)).map(|f| (f.path.as_str(), f.name.as_str())).collect();
    loop {
        let goes: HashSet<(&str, &str)> = out.iter().map(|f| (f.path.as_str(), f.name.as_str())).collect();
        let gone = |(path, name): &(String, String)| [&goes, &sure].iter().any(|s| s.contains(&(path.as_str(), name.as_str())) || s.contains(&(path.as_str(), text::file_name(path))));
        // Dead code that stays, and names it, would call what is no more.
        let named = |f: &Finding| f.check.iter().filter_map(|c| c.strip_prefix(gate::DEAD_TOO)).any(|by| {
            let Some((path, name)) = by.split_once(':').and_then(|(path, rest)| Some((path, rest.split_once(' ')?.1))) else { return true };
            ![&goes, &sure].iter().any(|s| s.iter().any(|(p, n)| *p == path && name.strip_prefix(n).is_some_and(|r| r.is_empty() || r.starts_with(['.', ':']))))
        });
        let before = out.len();
        out.retain(|f| f.tests.iter().all(|t| !t.not_a_test && t.live.iter().all(|l| gone(&(l.0.clone(), l.2.clone()))) && t.dead.iter().all(gone)) && !named(f));
        if out.len() == before {
            return out;
        }
    }
}

/// Why what tests alone use stays: these tests are for more than it.
pub fn shared(f: &Finding) -> Kept {
    let other = f.tests.iter().find_map(|t| {
        let said = if t.not_a_test {
            Some("is no test by itself".to_owned())
        } else if let Some(l) = t.live.first() {
            Some(format!("also tests {}:{} {}", l.0, l.1, l.2))
        } else {
            t.dead.iter().find(|d| d.1 != f.name && !(f.kind == "file" && d.0 == f.path)).map(|d| format!("also tests {} {}", d.0, d.1))
        };
        said.map(|s| format!("only tests use it, and {}:{} {} {}", t.path, t.line, t.name, s))
    });
    Kept { path: f.path.clone(), line: f.line, name: f.name.clone(), why: other.unwrap_or_else(|| f.why.clone()) }
}
