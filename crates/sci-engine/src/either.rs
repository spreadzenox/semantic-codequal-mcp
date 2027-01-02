//! Several versions of one function in one file, of which a build takes one: under `#if`, `#[cfg]` or
//! the marks of a preprocessor that writes in comments. Where the language lets no scope declare the
//! same name with the same parameters twice, two that do are never there together: what they repeat of
//! each other cannot be called.
use crate::copies::Candidates;
use crate::pair::Text;
use crate::Engine;
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role, Tree, NONE};
use std::collections::HashMap;
use std::fmt::Write;

/// A function that has another version in its file.
struct Version {
    lines: (u32, u32),
    /// The last line of this one and of those before it.
    last: u32,
    /// The same number for those that declare the same.
    what: usize,
}

/// Those of a file, in order.
#[derive(Default)]
pub(crate) struct Either(Vec<Version>);

fn told(lang: Lang) -> bool {
    matches!(lang, Lang::Java | Lang::Kotlin | Lang::CSharp | Lang::C | Lang::Cpp | Lang::Go | Lang::Rust | Lang::Swift)
}

impl Either {
    pub fn of(text: &Text) -> Self {
        if !told(text.tree.lang) {
            return Self::default();
        }
        let tree = &text.tree;
        let named = |f: &NodeId| !matches!(tree.name(*f), "" | "_") && tree.child(*f, Role::Body).is_some();
        // A file of Go may have several `init`.
        let several = |f: &NodeId| tree.lang == Lang::Go && tree.name(*f) == "init";
        let import = |n: NodeId| tree.with_role(n, Role::Child).filter(|c| tree.node(*c).kind == Kind::ImportName).map(move |c| (tree.child(c, Role::Target).map_or(tree.name(c), |t| tree.name(t)), format!("{}.{}", tree.name(n), tree.name(c))));
        let imports: HashMap<&str, String> = match tree.lang {
            Lang::Java | Lang::Kotlin => (0..tree.nodes.len() as NodeId).filter(|n| tree.node(*n).kind == Kind::Import).flat_map(import).collect(),
            _ => HashMap::new(),
        };
        let mut by: HashMap<&str, Vec<NodeId>> = HashMap::new();
        for f in tree.functions().filter(|f| named(f) && !several(f)) {
            by.entry(tree.name(f)).or_default().push(f);
        }
        let starts: Vec<usize> = std::iter::once(0).chain(text.source.match_indices('\n').map(|(at, _)| at + 1)).collect();
        let line = |at: u32| starts.partition_point(|s| *s <= at as usize) as u32;
        let all = by.into_values().filter(|same| same.len() > 1).flatten().map(|f| ((line(tree.node(f).start), line(tree.node(f).end)), declared(text, &imports, f)));
        let mut same: HashMap<String, Vec<(u32, u32)>> = HashMap::new();
        all.for_each(|(lines, what)| same.entry(what).or_default().push(lines));
        Self::new(same.into_values().filter(|all| all.len() > 1).enumerate().flat_map(|(n, all)| all.into_iter().map(move |lines| (lines, n))).collect())
    }

    fn new(mut all: Vec<((u32, u32), usize)>) -> Self {
        all.sort_unstable();
        let mut last = 0;
        let version = |(lines, what): ((u32, u32), usize)| {
            last = last.max(lines.1);
            Version { lines, last, what }
        };
        Self(all.into_iter().map(version).collect())
    }

    /// Those that hold these lines.
    fn around(&self, (from, to): (u32, u32)) -> impl Iterator<Item = &Version> {
        let before = self.0.partition_point(|v| v.lines.0 <= from);
        self.0[..before].iter().rev().take_while(move |v| v.last >= to).filter(move |v| v.lines.1 >= to)
    }

    /// Whether these lines stand in two versions of one function.
    pub fn apart(&self, a: (u32, u32), b: (u32, u32)) -> bool {
        self.around(a).any(|x| self.around(b).any(|y| x.lines != y.lines && x.what == y.what))
    }
}

/// Of these places, in this order, those that are no other version of one before them.
pub(crate) fn one_of_each(order: impl IntoIterator<Item = usize>, apart: impl Fn(usize, usize) -> bool) -> Vec<usize> {
    let mut kept: Vec<usize> = Vec::new();
    for n in order {
        if !kept.iter().any(|k| apart(*k, n)) {
            kept.push(n);
        }
    }
    kept
}

/// Its scopes, its name and the types of its parameters. What stands around it and has no name of its
/// own, a block or the body of an object, is no other's.
fn declared(text: &Text, imports: &HashMap<&str, String>, f: NodeId) -> String {
    let tree = &text.tree;
    let mut out = String::new();
    let mut at = f;
    while at != NONE && at != 0 {
        let node = tree.node(at);
        let up = text.parents[at as usize];
        let holds = |n: NodeId| n == NONE || matches!(tree.node(n).kind, Kind::Module | Kind::Class) || preproc(tree, n);
        match node.kind {
            Kind::Function if !tree.name(at).is_empty() => function(text, imports, at, &mut out),
            Kind::Class if !tree.name(at).is_empty() => class(text, at, &mut out),
            Kind::If if preproc(tree, at) => {}
            Kind::Block if holds(up) || node.role == Role::Body => {}
            _ => drop(write!(out, "#{at}")),
        }
        out.push('\n');
        at = up;
    }
    // A branch of `#if` is no scope.
    out.split('\n').filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

fn preproc(tree: &Tree, id: NodeId) -> bool {
    tree.node(id).kind == Kind::If && tree.node(id).op == Op::Preproc
}

/// The types of a text with the path that Java or Kotlin imports them by: one version may write it there.
fn whole(imports: &HashMap<&str, String>, ty: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.');
    let mut out = String::new();
    let mut rest = ty;
    while let Some(at) = rest.find(word) {
        let end = rest[at..].find(|c| !word(c)).map_or(rest.len(), |n| at + n);
        out.push_str(&rest[..at]);
        out.push_str(imports.get(&rest[at..end]).map_or(&rest[at..end], String::as_str));
        rest = &rest[end..];
    }
    out + rest
}

fn function(text: &Text, imports: &HashMap<&str, String>, f: NodeId, out: &mut String) {
    let tree = &text.tree;
    // What else tells two of them apart: in C#, a class has a `static A()` beside its `A()`.
    let flags = match tree.lang {
        Lang::Swift => flag::ACCESSOR | flag::STATIC | flag::ASYNC,
        Lang::CSharp => flag::ACCESSOR | flag::STATIC,
        _ => flag::ACCESSOR,
    };
    let _ = write!(out, "{} {}", tree.name(f), tree.node(f).flags & (flags | flag::VARIADIC));
    generic(tree, f, out);
    for p in tree.with_role(f, Role::Param) {
        let node = tree.node(p);
        let _ = write!(out, ", {} {}", node.op.word(), node.flags & flag::VARIADIC);
        match tree.child(p, Role::Type) {
            Some(ty) => out.push_str(&whole(imports, &tree.dump(ty))),
            None => out.push_str(tree.name(p)),
        }
        if tree.lang == Lang::Swift {
            out.push_str(tree.name(tree.child(p, Role::Key).unwrap_or(p)));
        }
    }
    if matches!(tree.lang, Lang::Swift | Lang::CSharp | Lang::Cpp) {
        tree.child(f, Role::Type).iter().for_each(|ty| out.push_str(&tree.dump(*ty)));
    }
    written(text, f, out);
}

fn class(text: &Text, c: NodeId, out: &mut String) {
    let tree = &text.tree;
    let _ = write!(out, "{} {}", tree.node(c).op.word(), tree.name(c));
    generic(tree, c, out);
    // `impl Display for A` and `impl Debug for A`.
    if tree.node(c).op == Op::Impl {
        tree.children(c).filter(|n| matches!(tree.node(*n).role, Role::Type | Role::Base)).for_each(|n| out.push_str(&tree.dump(n)));
    }
    if tree.node(c).op != Op::Namespace {
        written(text, c, out);
    }
}

fn generic(tree: &Tree, id: NodeId, out: &mut String) {
    tree.with_role(id, Role::TypeParam).for_each(|t| out.push_str(&tree.dump(t)));
}

/// C++ tells functions and classes apart by more than the tree says: `name<int>()`, `const` or `&&`
/// after the parameters. There, all that is written but the names of the parameters.
fn written(text: &Text, id: NodeId, out: &mut String) {
    let tree = &text.tree;
    let Some(body) = tree.child(id, Role::Body).filter(|_| tree.lang == Lang::Cpp) else { return };
    let (start, end) = (tree.node(id).start as usize, tree.node(body).start as usize);
    let params: Vec<(usize, usize)> = tree.with_role(id, Role::Param).map(|p| (tree.node(p).start as usize, tree.node(p).end as usize)).collect();
    let (first, last) = params.first().zip(params.last()).map_or((end, end), |(a, b)| (a.0, b.1));
    for part in [text.source.get(start..first.min(end)), text.source.get(last..end)].into_iter().flatten() {
        let own = |w: &&str| !matches!(*w, "static" | "inline" | "constexpr" | "virtual" | "extern");
        out.extend(part.split_whitespace().filter(own).flat_map(|w| [" ", w]));
    }
}

/// What versions of one function, of which a build takes one, are to a family.
pub(crate) enum Versions {
    None,
    /// It has nothing else.
    All,
    /// Its places without them but one of each.
    Kept(Vec<usize>),
}

impl Engine {
    /// Of each of these families, what versions of one function are to it.
    pub(crate) fn either(&self, candidates: &Candidates, families: &[&sci_dup::Family]) -> Vec<Versions> {
        let file = |m: &sci_dup::Member| &candidates.index.files[m.file as usize];
        let name = |m: &sci_dup::Member| {
            let record = &file(m).record;
            let mut unit = m.unit;
            // That of what a lambda stands in.
            while record.text(record.units[unit as usize].name).is_empty() && record.units[unit as usize].parent != unit {
                unit = record.units[unit as usize].parent;
            }
            (unit, record.text(record.units[unit as usize].name))
        };
        // Nearly none may be: their files are read again.
        let may = |f: &sci_dup::Family| {
            let mut seen: HashMap<(u32, &str), u32> = HashMap::new();
            sci_langs::lang_of(&file(&f.members[0]).path, "").is_none_or(told) && f.members.iter().any(|m| {
                let (unit, own) = name(m);
                !own.is_empty() && *seen.entry((m.file, own)).or_insert(unit) != unit
            })
        };
        let asked: Vec<bool> = families.iter().map(|f| may(f)).collect();
        let mut files: Vec<u32> = families.iter().zip(&asked).filter(|(_, a)| **a).flat_map(|(f, _)| f.members.iter().map(|m| m.file)).collect();
        files.sort_unstable();
        files.dedup();
        let read = |n: &u32| Text::open(self.root(), &candidates.index.files[*n as usize].path).map_or_else(Either::default, |t| Either::of(&t));
        let read: HashMap<u32, Either> = files.iter().copied().zip(crate::parallel(&files, read)).collect();
        let versions = |f: &sci_dup::Family| {
            let says = |m: &sci_dup::Member| file(m).record.units[m.unit as usize].renamed;
            let elsewhere = |m: &sci_dup::Member| f.members.iter().any(|o| o.file != m.file && says(o) == says(m));
            // The one that is the same as a place elsewhere stands for the others.
            let mut order: Vec<usize> = (0..f.members.len()).collect();
            order.sort_by_key(|n| !elsewhere(&f.members[*n]));
            let kept = one_of_each(order, |a, b| {
                let (a, b) = (&f.members[a], &f.members[b]);
                a.file == b.file && read[&a.file].apart(a.lines, b.lines)
            });
            if kept.len() < 2 { Versions::All } else { Versions::Kept(kept) }
        };
        families.iter().zip(asked).map(|(f, asked)| if asked { versions(f) } else { Versions::None }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The versions found in a file, as the first line of each.
    fn found(path: &str, source: &str) -> Vec<u32> {
        let mut lines: Vec<u32> = Either::of(&Text::read(path, source.to_owned()).unwrap()).0.iter().map(|x| x.lines.0).collect();
        lines.sort_unstable();
        lines
    }

    #[test]
    fn versions_of_one_function() {
        assert_eq!(found("B.java", "package a;\nimport b.c.X;\nimport java.util.Date;\nclass A {\n int f(X a) { return x(a); }\n int f(b.c.X a) { return y(a); }\n int g(Date a) { return x(a); }\n int g(java.sql.Date a) { return x(a); }\n}\n"), [5, 6]);
        let java = "class A {\n// @1.20.2..\n@Override\npublic int f(Map<String, X> g, int x) { return g.a(x); }\n// @end\n// @..1.20.1\npublic int f(Map<String,X> h, int y) { return h.b(y); }\n// @end\n}\n";
        assert_eq!(found("A.java", java), [3, 7]);
        assert_eq!(found("a.kt", "class A {\n// #if A\nfun f(a: Int) { x(a) }\n// #else\nfun f(b: Int) { y(b) }\n}\n"), [3, 5]);
        assert_eq!(found("a.cs", "class A {\n#if NET8\n int F(ref int a) { return a; }\n#else\n int F(ref int b) { return b + 1; }\n#endif\n}\n"), [3, 5]);
        assert_eq!(found("a.c", "#ifdef _WIN32\nstatic int f(const char *a) { return *a; }\n#elif defined(B)\nint f(const char *b) { return b[1]; }\n#else\nint f(const char *c) { return c[2]; }\n#endif\n"), [2, 4, 6]);
        assert_eq!(found("a.cpp", "namespace n {\n#if A\nstatic void S::f(int a) const { x(a); }\n#else\nvoid S::f(int b) const { y(b); }\n#endif\n}\n"), [3, 5]);
        assert_eq!(found("a.go", "package a\n\nfunc (s *S) F(a, b int) int { return a }\n\nfunc (t *S) F(c int, d int) int { return d }\n"), [3, 5]);
        let rust = "#[cfg(unix)]\npub fn f(a: &[u8]) -> u8 { a[0] }\n#[cfg(not(unix))]\nfn f(b: &[u8]) -> u8 { b[1] }\n#[cfg(unix)]\nmod imp {\n    fn g(a: u8) { x(a) }\n}\n#[cfg(windows)]\nmod imp {\n    fn g(a: u8) { y(a) }\n}\n";
        assert_eq!(found("a.rs", rust).len(), 4);
        assert_eq!(found("a.swift", "#if os(iOS)\nfunc f(_ a: Int, with b: String) -> Int { return a }\n#else\nfunc f(_ c: Int, with b: String) -> Int { return c + 1 }\n#endif\n"), [2, 4]);
    }

    #[test]
    fn functions_that_stand_together() {
        for (path, source) in [
            ("A.java", "class A {\nvoid f(int a) { x(a); }\nvoid f(long a) { x(a); }\nvoid f(int... a) { x(a); }\nvoid g() { run(new R() { public void h() { x(); } }, new R() { public void h() { y(); } }); }\nstatic class B { static class C { void k() { x(); } } }\nstatic class D { static class C { void k() { x(); } } }\n}\nenum E { X { int f() { return 1; } }, Y { int f() { return 2; } } }\n"),
            ("a.kt", "fun List<Int>.f(a: Int) { x(a) }\nfun Set<Int>.f(a: Int) { x(a) }\nclass A {\n val p: Int get() { return 1 }\n fun p(): Int { return 1 }\n init { x() }\n init { y() }\n companion object { fun p(): Int { return 1 } }\n}\nenum class E { X { override fun f() { a() } }, Y { override fun f() { b() } } }\n"),
            ("a.cs", "class A {\n void F(int a) { x(); }\n void F(ref int a) { x(); }\n void F(params int[] a) { x(); }\n int IA.P { get { return 1; } }\n int IB.P { get { return 1; } }\n int Q { get { return 1; } set { x(); } }\n static A() { x(); }\n A() { x(); }\n public static implicit operator int(A a) { return 1; }\n public static implicit operator string(A a) { return x; }\n}\nclass A<T> { void F(int a) { x(); } }\n"),
            ("a.cpp", "struct A {\n int f(int a) const { return 1; }\n int f(int a) { return 1; }\n void g() & { x(); }\n void g() && { x(); }\n template<class T, enable_if_t<X<T>, int> = 0> void h(T a) { x(); }\n template<class T, enable_if_t<Y<T>, int> = 0> void h(T a) { y(); }\n};\ntemplate<> const char* name<int>() { return a; }\ntemplate<> const char* name<float>() { return b; }\ntemplate<> struct S<int> { void f() { x(); } };\ntemplate<> struct S<float> { void f() { x(); } };\nnamespace a { void q() { x(); } }\nnamespace b { void q() { x(); } }\nTEST(Foo, Bar) { x(); }\nTEST(Foo, Baz) { x(); }\n"),
            ("a.go", "package a\n\nfunc init() { x() }\n\nfunc init() { y() }\n\nfunc (r R) F(a int) { x() }\n\nfunc (s S) F(a int) { x() }\n"),
            ("a.rs", "impl Display for S { fn fmt(&self, f: &mut F) -> R { x() } }\nimpl Debug for S { fn fmt(&self, f: &mut F) -> R { x() } }\nimpl S<u8> { fn a(&self) { x() } }\nimpl S<u16> { fn a(&self) { x() } }\nmod a { fn g() { x() } }\nmod b { fn g() { x() } }\nfn k() {\n    { fn z() { x() } }\n    { fn z() { x() } }\n}\nfn l() { fn y() { x() } }\nfn m() { fn y() { x() } }\n"),
            ("a.swift", "extension S where T == Int { func g() { x() } }\nextension S where T == String { func g() { x() } }\nclass A {\n func f(a: Int) { x() }\n func f(b: Int) { x() }\n static func f(a: Int) { x() }\n func f(a: Int) -> Int { return 1 }\n func f(a: Int) async { x() }\n var c: Int { get { return 1 } set { x() } }\n}\n"),
            // Here the last one is the one that counts.
            ("a.py", "def f(a):\n    return a\n\ndef f(b):\n    return b\n"),
        ] {
            assert_eq!(found(path, source), [0u32; 0], "{path}");
        }
    }

    #[test]
    fn a_place_elsewhere_makes_a_copy_of_them() {
        let it = Either::new(vec![((1, 5), 0), ((7, 11), 0), ((13, 17), 1), ((19, 23), 1), ((20, 21), 2), ((14, 15), 2)]);
        let all = |places: &[(u32, u32)]| one_of_each(0..places.len(), |a, b| it.apart(places[a], places[b])).len() < 2;
        assert!(all(&[(1, 5), (7, 11)]) && all(&[(2, 4), (8, 10)]));
        assert!(!all(&[(1, 5), (13, 17)]) && !all(&[(1, 5), (7, 11), (13, 17), (19, 23)]) && !all(&[(1, 2), (4, 5)]) && !all(&[(1, 5), (30, 34)]));
        // Inside other functions.
        assert!(all(&[(13, 14), (22, 23)]) && all(&[(14, 15), (20, 21)]) && !all(&[(16, 17), (13, 13)]));
    }
}
