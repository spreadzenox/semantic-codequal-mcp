//! Everything measured between two functions, on the universal tree: the same
//! numbers in every language, for one model.
use sci_dup::diff::{self, Diff};
use crate::words;
use sci_dup::join::jaccard;
use sci_dup::record::{trait_, What};
use sci_find::terms::{self, Field, Terms, FIELDS};
use sci_find::Index;
use sci_run::{Budget, Verdict};
use sci_uast::{Kind, Lang, NodeId, Role, Tree, NONE};

/// A file read for comparison.
pub struct Text {
    pub path: String,
    /// Of a page, the scripts alone, at their places.
    pub source: String,
    /// A page as it is written; empty for other files.
    pub whole: String,
    pub tree: Tree,
    pub record: sci_dup::Record,
    pub parents: Vec<NodeId>,
    /// What tells this file as it is from all others; `None` for what is not written.
    pub key: Option<crate::store::Key>,
}

impl Text {
    /// A file of the project; `None` when it cannot be read.
    pub fn open(root: &std::path::Path, path: &str) -> Option<Self> {
        Self::of(path, &crate::files::read(&root.join(path)).ok()?)
    }

    /// The same, once its bytes are read.
    pub fn of(path: &str, bytes: &[u8]) -> Option<Self> {
        crate::safely(|| Self::read(path, String::from_utf8_lossy(&crate::files::spaced(bytes)).into_owned()))?
    }

    pub fn read(path: &str, source: String) -> Option<Self> {
        let tree = sci_langs::read(path, &source)?;
        let page = sci_langs::is_page(path);
        let whole = page.then(|| source.clone()).unwrap_or_default();
        let source = match page {
            true => sci_langs::code(path, &source).into_owned(),
            false => source,
        };
        let record = sci_dup::Record::of(&tree, &source);
        Some(Self {
            path: path.to_owned(),
            source,
            whole,
            parents: tree.parents(),
            tree,
            record,
            key: None,
        })
    }

    /// A piece of code not in its file yet: PHP is often given without its mark, and
    /// what goes in a page without the page.
    pub fn draft(path: &str, code: &str) -> Option<Self> {
        let code = &*sci_langs::page::draft(path, code);
        let bare = sci_langs::lang_of(path, code) == Some(Lang::Php) && !code.contains("<?");
        Self::read(path, if bare { format!("<?php {code}") } else { code.to_owned() })
    }

    /// The function written at these bytes.
    pub fn function(&self, start: u32, end: u32) -> Option<Side<'_>> {
        let node = self.tree.functions().find(|f| {
            let n = self.tree.node(*f);
            n.start == start && n.end == end
        })?;
        Some(self.side(node))
    }

    /// The outermost function whose first line this is.
    pub fn at_line(&self, line: u32) -> Option<NodeId> {
        let mut at = 1;
        let mut from = 0;
        self.tree.functions().find(|f| {
            let start = self.tree.node(*f).start as usize;
            if start < from {
                (at, from) = (1, 0);
            }
            at += self.source.as_bytes()[from..start]
                .iter()
                .filter(|b| **b == b'\n')
                .count() as u32;
            from = start;
            at == line
        })
    }

    /// Does this function call another one that has its name, told apart by what it
    /// takes: `isSubset(of: Set(other))` in `isSubset(of: some Sequence)`? What it
    /// calls is then no more its own name than any other.
    pub fn overloaded(&self, f: NodeId) -> bool {
        let tree = &self.tree;
        if !matches!(tree.lang, Lang::Swift | Lang::Java | Lang::Kotlin | Lang::CSharp | Lang::Cpp) {
            return false;
        }
        let last = |n: NodeId| tree.name(n).rsplit(['.', ':']).next().unwrap_or("");
        let own = last(f);
        if own.is_empty() {
            return false;
        }
        let word = |n: NodeId| match tree.node(n).kind {
            Kind::NamedArg | Kind::Param if tree.lang == Lang::Swift => tree.child(n, Role::Key).map_or(tree.name(n), |k| tree.name(k)),
            _ => "_",
        };
        let mine: Vec<&str> = tree.with_role(f, Role::Param).map(word).collect();
        let another = tree.functions().any(|g| g != f && last(g) == own);
        tree.subtree(f).any(|n| {
            let called = tree.node(n).kind == Kind::Call && tree.child(n, Role::Callee).is_some_and(|c| last(c) == own);
            called && (another || !tree.with_role(n, Role::Arg).map(word).eq(mine.iter().copied()))
        })
    }

    /// Where these lines start and end in the file.
    pub(crate) fn bytes(&self, lines: (u32, u32)) -> Option<(usize, usize)> {
        let nth = |line: u32| (1..line).try_fold(0, |at, _| self.source[at..].find('\n').map(|i| at + i + 1));
        Some((nth(lines.0)?, nth(lines.1 + 1).unwrap_or(self.source.len())))
    }

    /// The words of the page these lines print as they are, outside `<?php ?>`:
    /// no part of the tree.
    pub fn page(&self, lines: (u32, u32)) -> Vec<&str> {
        let Some((from, to)) = self.bytes(lines).filter(|_| self.tree.lang == Lang::Php) else { return Vec::new() };
        let (mut at, mut out) = (0, Vec::new());
        while at < to {
            let end = self.source[at..].find("<?").map_or(self.source.len(), |i| at + i);
            if let Some(part) = self.source.get(at.max(from)..end.min(to)) {
                out.extend(part.split_whitespace());
            }
            at = self.source[end..].find("?>").map_or(self.source.len(), |i| end + i + 2);
        }
        out
    }

    /// The statements written on these lines, when they are all that is
    /// written there: no other statement starts or ends in the middle. Lines
    /// that stop before the brace that closes the last one leave nothing out.
    pub fn only(&self, lines: (u32, u32)) -> Option<Vec<NodeId>> {
        let (from, to) = self.bytes(lines)?;
        let tree = &self.tree;
        let closes = |rest: &str| {
            let mut words = rest.split(|c: char| c.is_whitespace() || "})];,".contains(c)).filter(|w| !w.is_empty());
            words.all(|w| w == "end" && tree.lang == Lang::Ruby)
        };
        let inside = |b: NodeId| {
            let whole = |c: &NodeId| {
                let (start, end) = (tree.node(*c).start as usize, tree.node(*c).end as usize);
                (from..to).contains(&start) && (end <= to || self.source.get(to..end).is_some_and(closes))
            };
            tree.children(b).filter(whole).collect::<Vec<_>>()
        };
        let leaves = |of: std::ops::Range<NodeId>| {
            of.map(|n| tree.node(n)).filter(|n| n.size == 1 && n.start < n.end && n.start as usize >= from && n.end as usize <= to).count()
        };
        let written = |run: &Vec<NodeId>| run.iter().map(|c| leaves(tree.subtree(*c))).sum::<usize>();
        let run = (0..tree.nodes.len() as NodeId)
            .filter(|b| matches!(tree.node(*b).kind, Kind::Block | Kind::Module))
            .map(inside)
            .max_by_key(written)
            .filter(|run| !run.is_empty())?;
        (written(&run) == leaves(tree.subtree(0))).then_some(run)
    }

    /// The statements written on these lines, side by side in one block.
    pub fn statements(&self, lines: (u32, u32)) -> Option<Vec<NodeId>> {
        let (from, to) = self.bytes(lines)?;
        let tree = &self.tree;
        let inside = |b: NodeId| {
            tree.children(b)
                .filter(|c| tree.node(*c).start as usize >= from && tree.node(*c).end as usize <= to)
                .collect::<Vec<_>>()
        };
        (0..tree.nodes.len() as NodeId)
            .filter(|b| matches!(tree.node(*b).kind, Kind::Block | Kind::Module))
            .map(inside)
            .max_by_key(|n| n.iter().map(|c| tree.node(*c).size).sum::<u32>())
            .filter(|n| !n.is_empty())
    }

    /// The function a draft is about: the longest one.
    pub fn longest(&self) -> Option<Side<'_>> {
        let node = self
            .tree
            .functions()
            .max_by_key(|f| (self.tree.node(*f).size, std::cmp::Reverse(*f)))?;
        Some(self.side(node))
    }

    /// How many functions it holds, those inside another one not counted.
    pub fn functions(&self) -> usize {
        // In the order of the text, the outer one first.
        let mut spans: Vec<_> = self.tree.functions().map(|f| (self.tree.node(f).start, std::cmp::Reverse(self.tree.node(f).end))).collect();
        spans.sort_unstable();
        let mut last = 0;
        spans.retain(|(_, end)| {
            let outer = end.0 > last;
            last = last.max(end.0);
            outer
        });
        spans.len()
    }

    /// The name of this function, its class before it.
    pub fn name(&self, node: NodeId) -> String {
        crate::record::name(&self.tree, &self.parents, node)
    }

    /// What holds this function, when its name is that of what holds it and
    /// not of the function itself: see [`crate::record::inside`].
    pub fn inside(&self, node: NodeId) -> Option<String> {
        crate::record::inside(&self.tree, &self.parents, node)
    }

    pub fn side(&self, node: NodeId) -> Side<'_> {
        let start = self.tree.node(node).start as usize;
        let line = self.source.as_bytes()[..start]
            .iter()
            .filter(|b| **b == b'\n')
            .count() as u32
            + 1;
        let name = self.name(node);
        let own = self.tree.name(node);
        // Unit 0 is the file. A decorated function may start above its line.
        let unit = (1..self.record.units.len()).min_by_key(|u| {
            let u = &self.record.units[*u];
            (
                self.record.text(u.name) != own,
                u.lines.0.abs_diff(line),
            )
        });
        Side {
            text: self,
            node,
            terms: terms::of(&self.tree, node, &name, &self.source),
            name,
            unit: unit.unwrap_or(0) as u32,
        }
    }
}

pub struct Side<'a> {
    pub text: &'a Text,
    pub name: String,
    pub node: NodeId,
    pub terms: Terms,
    unit: u32,
}

impl Side<'_> {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// What is written of the call that a function is given to, beside it.
    fn around(&self) -> String {
        let tree = &self.text.tree;
        let up = |n: &NodeId| Some(self.text.parents[*n as usize]).filter(|p| *p != NONE && !matches!(tree.node(*p).kind, Kind::Block | Kind::Module | Kind::Function | Kind::Class));
        let calls = std::iter::successors(up(&self.node), up).filter(|n| tree.node(*n).kind == Kind::Call);
        let own = tree.node(self.node);
        calls.last().map_or(String::new(), |call| {
            let part = |from: u32, to: u32| self.text.source.get(from as usize..to as usize).unwrap_or("").split_whitespace().collect::<String>();
            part(tree.node(call).start, own.start) + &part(own.end, tree.node(call).end)
        })
    }

    /// What sets the two apart, types left out.
    pub fn apart(&self, other: &Side) -> sci_dup::Diff {
        diff::diff(&diff::Side::new(&self.text.record, self.unit, None), &diff::Side::new(&other.text.record, other.unit, None))
    }

    fn unit(&self) -> &sci_dup::Unit {
        &self.text.record.units[self.unit as usize]
    }

    /// Whether the texts of both say the same, but for the names of the locals.
    fn says(&self, other: &Side) -> bool {
        words::same(&words::Stretch::function(self.text, self.node), &words::Stretch::function(other.text, other.node))
    }

    /// Whether it calls something of that name: the reuse is already there.
    fn calls(&self, name: &str) -> bool {
        let tree = &self.text.tree;
        let name = name.rsplit('.').next().unwrap_or(name);
        tree.subtree(self.node).any(|n| {
            tree.node(n).kind == Kind::Call
                && tree
                    .child(n, sci_uast::Role::Callee)
                    .is_some_and(|c| tree.name(c) == name)
        })
    }

    fn params(&self) -> usize {
        self.text
            .tree
            .with_role(self.node, sci_uast::Role::Param)
            .count()
    }

    fn holder(&self) -> Option<NodeId> {
        let tree = &self.text.tree;
        (0..self.node).rev().find(|i| tree.node(*i).kind == Kind::Class && i + tree.node(*i).size > self.node)
    }

    fn class(&self) -> Option<&str> {
        self.holder().map(|i| self.text.tree.name(i))
    }

    /// Whether the platform has each class write it: `QueryInterface` of COM, in two classes that no class of the
    /// project stands above. An interface, `IDropTarget`, has nowhere to put it.
    pub(crate) fn imposed(&self, other: &Side) -> bool {
        let com = |s: &Side| s.text.tree.lang == Lang::Cpp && s.text.tree.name(s.node).rsplit(':').next() == Some("QueryInterface");
        let interface = |name: &str| name.strip_prefix('I').is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()));
        let above = |s: &Side| {
            let tree = &s.text.tree;
            let bases = s.holder().into_iter().flat_map(|c| tree.with_role(c, Role::Base).map(|b| tree.name(b).rsplit(':').next().unwrap_or("").to_owned()));
            bases.filter(|name| !name.is_empty() && !interface(name)).collect::<Vec<_>>()
        };
        com(self) && com(other) && !above(self).iter().any(|name| above(other).contains(name))
    }
}

pub const NAMES: [&str; 45] = [
    "field_title", "field_word", "field_whole", "field_call", "field_operator", "field_shape",
    "field_constant", "shared", "apart_least", "apart_most", "covered_least", "covered_most",
    "grams", "grams_least", "exact", "renamed", "shape", "signature", "one_to_one", "swap_local",
    "swap_name", "swap_literal", "swap_type", "swapped_name_uses", "only_least", "only_most",
    "changed", "aligned", "statements_least", "statements_most", "tokens_ratio", "params_least",
    "params_apart", "same_name", "same_file", "same_class", "constructor", "trivial", "assigns",
    "table", "test_both", "test_one", "calls_other", "saved", "lines_least",
];
pub const FEATURES: usize = NAMES.len();

/// The numbers, and what a report needs to explain them.
pub struct Compared {
    pub features: [f32; FEATURES],
    pub diff: Diff,
    /// Set by whoever shows the pair, with [`execute`].
    pub verdict: Option<Verdict>,
}

impl Compared {
    fn number(&self, name: &str) -> f32 {
        NAMES.iter().position(|n| *n == name).map_or(0.0, |i| self.features[i])
    }

    /// Tokens one of the two would no longer need, less a call and its arguments.
    pub fn saved(&self) -> f32 {
        self.number("saved")
    }

    /// Of the shorter of the two, the nested ones included.
    pub fn statements(&self) -> f32 {
        self.number("statements_least")
    }

    /// One of the two is test code, by its path or by what stands around it.
    pub fn tests(&self) -> bool {
        self.number("test_both") + self.number("test_one") > 0.0
    }

    /// Whether doing the same would say something: no accessor, no test, and not the
    /// one method that several classes have each their own of.
    pub fn may_be_alike(&self) -> bool {
        let is = |name: &str| self.number(name);
        ["trivial", "same_name", "test_both", "test_one"].iter().all(|n| is(n) == 0.0) && is("lines_least") >= 3.0
    }
}

/// Compare two functions; the order of the two does not matter to the numbers.
pub fn compare(a: &Side, b: &Side, index: &Index) -> Compared {
    let mut f = [0f32; FEATURES];
    let mut at = 0;
    let mut put = |x: f32| {
        f[at] = x;
        at += 1;
    };
    let both = |x: f32, y: f32| (x.min(y), x.max(y));
    let share = |x: f32, whole: f32| if whole > 0.0 { x / whole } else { 0.0 };

    // Vocabulary: shared, only in `a`, only in `b`; per field.
    let mut mass = [[0f32; 3]; FIELDS];
    let (mut i, mut j) = (0, 0);
    while i < a.terms.len() || j < b.terms.len() {
        let (x, y) = (a.terms.get(i), b.terms.get(j));
        let order = match (x, y) {
            (Some(x), Some(y)) => (x.0, x.1).cmp(&(y.0, y.1)),
            (Some(_), None) => std::cmp::Ordering::Less,
            _ => std::cmp::Ordering::Greater,
        };
        let (term, field, side) = match order {
            std::cmp::Ordering::Less => (x.unwrap().0, x.unwrap().1, 1),
            std::cmp::Ordering::Greater => (y.unwrap().0, y.unwrap().1, 2),
            std::cmp::Ordering::Equal => (x.unwrap().0, x.unwrap().1, 0),
        };
        i += usize::from(order != std::cmp::Ordering::Greater);
        j += usize::from(order != std::cmp::Ordering::Less);
        mass[field as usize][side] += index.weight(term);
    }
    for m in &mass {
        let whole = m[0] + m[1] + m[2];
        // Nothing to share is not the same as sharing nothing.
        put(if whole == 0.0 { -1.0 } else { m[0] / whole });
    }
    let total = |side: usize| {
        mass.iter()
            .enumerate()
            .filter(|(field, _)| *field != Field::Title as usize)
            .map(|(_, m)| m[side])
            .sum::<f32>()
    };
    let (shared, left, right) = (total(0), total(1), total(2));
    let (least, most) = both(left, right);
    put(shared);
    put(least);
    put(most);
    let (least, most) = both(share(shared, shared + left), share(shared, shared + right));
    put(least);
    put(most);

    // Structure.
    let (u, v) = (a.unit(), b.unit());
    let (g, h) = (a.text.record.grams(u), b.text.record.grams(v));
    let common = common(&g, &h);
    put(jaccard(common, g.len(), h.len()));
    put(share(common as f32, g.len().min(h.len()) as f32));
    put(f32::from(u.exact == v.exact));
    put(f32::from(u.renamed == v.renamed));
    put(f32::from(u.shape == v.shape));
    let d = a.apart(b);
    let d = told(d, || a.says(b));
    put(f32::from(d.signature));
    put(f32::from(d.one_to_one()));
    for what in [Some(What::Local), Some(What::Name), Some(What::Literal), None] {
        put(d.swaps.iter().filter(|s| s.what == what).count() as f32);
    }
    put(d
        .swaps
        .iter()
        .filter(|s| s.what == Some(What::Name))
        .map(|s| s.times)
        .sum::<u32>() as f32);
    let (small, large) = both(u.statements as f32, v.statements as f32);
    let (least, most) = both(d.only_a.len() as f32, d.only_b.len() as f32);
    put(share(least, small));
    put(share(most, large));
    put(share(d.changed.len() as f32, small));
    let aligned = 1.0 - share(most + d.changed.len() as f32, large).min(1.0);
    put(aligned);
    put(small);
    put(large);
    let (least, most) = both(u.len() as f32, v.len() as f32);
    put(share(least, most));
    let (least, most) = both(a.params() as f32, b.params() as f32);
    put(least);
    put(most - least);

    // Where they live, and what they are for.
    put(f32::from(a.name() == b.name()));
    put(f32::from(a.text.path == b.text.path));
    let class = a.class();
    put(f32::from(
        class.is_some() && a.text.path == b.text.path && class == b.class(),
    ));
    for what in [
        trait_::CONSTRUCTOR,
        trait_::TRIVIAL,
        trait_::ASSIGNS,
        trait_::TABLE,
    ] {
        put(f32::from(u.is(what) || v.is(what)));
    }
    let tests = [a, b].map(|s| sci_dup::path_traits(&s.text.path) & trait_::TEST != 0 || s.unit().is(trait_::TEST));
    put(f32::from(tests[0] && tests[1]));
    put(f32::from(tests[0] != tests[1]));

    // The same method of two classes calls neither.
    put(f32::from(a.name() != b.name() && (a.calls(b.name()) || b.calls(a.name()))));
    // Tokens one of the two would no longer need, less a call and its arguments.
    // Two functions too short to be units stand for the one around them: it saves nothing from itself.
    let one = a.unit == b.unit && a.text.path == b.text.path && a.node != b.node;
    put(if one { 0.0 } else { aligned * u.len().min(v.len()) as f32 - 4.0 * (1 + d.swaps.len()) as f32 });
    put((u.lines.1 - u.lines.0).min(v.lines.1 - v.lines.0) as f32 + 1.0);
    debug_assert_eq!(at, FEATURES);
    Compared {
        features: f,
        diff: d,
        verdict: None,
    }
}

/// Execute both functions side by side. Kept out of the numbers: it changed no
/// ranking on 8,294 labelled pairs, and it costs more than all of them. It is
/// the evidence given for a pair already worth showing.
pub fn execute(a: &Side, b: &Side, budget: &Budget) -> Verdict {
    let lines = |s: &Side| s.unit().lines;
    if let Some(verdict) = pages((a.text, lines(a)), (b.text, lines(b))) {
        return verdict;
    }
    let mut verdict = sci_run::compare((&a.text.tree, a.node), (&b.text.tree, b.node), budget);
    if a.around() != b.around() {
        if let Verdict::Equal { assuming, .. } | Verdict::Mergeable { assuming, .. } = &mut verdict {
            assuming.push("the calls they are given to do the same".into());
        }
    }
    let own = |s: &Side| s.text.tree.subtree(s.node).any(|n| s.text.tree.name(n) == "Self");
    if (own(a) || own(b)) && (a.class() != b.class() || a.text.path != b.text.path && a.class().is_some()) {
        if let Verdict::Equal { assuming, .. } | Verdict::Mergeable { assuming, .. } = &mut verdict {
            assuming.push("`Self` does the same in both".into());
        }
    }
    written(verdict, || a.says(b))
}

/// The same code is a matter of text: `says` compares it.
pub fn written(verdict: Verdict, says: impl Fn() -> bool) -> Verdict {
    match verdict {
        Verdict::Same if !says() => Verdict::Hollow { worlds: 0, coverage: Default::default() },
        verdict => verdict,
    }
}

/// What two texts do not share. Nothing was seen to differ and `says` finds that they are not
/// the same: something is left untold.
pub fn told(mut diff: Diff, says: impl Fn() -> bool) -> Diff {
    let apart = diff.only_a.len() + diff.only_b.len() + diff.changed.len() + diff.swaps.iter().filter(|s| s.what != Some(What::Local)).count();
    diff.rest |= apart == 0 && !says();
    diff
}

/// Two parts of a page that do not print the same.
pub fn pages(a: (&Text, (u32, u32)), b: (&Text, (u32, u32))) -> Option<Verdict> {
    let (x, y) = (a.0.page(a.1), b.0.page(b.1));
    let at = (0..x.len().max(y.len())).find(|i| x.get(*i) != y.get(*i))?;
    let from = |words: &[&str]| format!("prints `{}`", words.iter().skip(at).take(8).copied().collect::<Vec<_>>().join(" "));
    Some(Verdict::Different { input: String::new(), left: from(&x), right: from(&y), proved: true })
}

/// Elements two sorted sets share.
fn common(a: &[u32], b: &[u32]) -> usize {
    let (mut i, mut j, mut n) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                n += 1;
                i += 1;
                j += 1;
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_platform_has_each_class_write_is_its_own() {
        let class = |name: &str, bases: &str, method: &str| {
            let source = format!("class {name} : {bases} {{\n public:\n  HRESULT {method}(REFIID riid, void** out) override {{\n    *out = this;\n    return S_OK;\n  }}\n}};\n");
            Text::read("a.cc", source).unwrap()
        };
        let imposed = |a: &Text, b: &Text| a.longest().unwrap().imposed(&b.longest().unwrap());
        let query = "QueryInterface";
        assert!(imposed(&class("A", "public IDropTarget", query), &class("B", "public IDropSource", query)));
        assert!(imposed(&class("A", "public IUnknown", query), &class("B", "public IUnknown", query)));
        // A base of the project has room for it.
        assert!(!imposed(&class("A", "public Counted, public IDropTarget", query), &class("B", "public Counted", query)));
        assert!(!imposed(&class("A", "public IDropTarget", "Describe"), &class("B", "public IDropSource", "Describe")));
    }
}
