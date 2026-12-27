//! Small Rust projects, one trap each: the target of the last call of `src/main.rs`.
use sci_resolve::{read, rules, Project};
use std::collections::HashSet;

const CORE: &str = "
pub mod marker { pub trait Sized {} pub trait Copy: Clone {} pub trait Send {} }
pub mod clone { pub trait Clone { fn clone(&self) -> Self; } impl<T: ?Sized> Clone for &T { fn clone(&self) -> Self; } }
pub mod default { pub trait Default { fn default() -> Self; } }
pub mod convert {
    pub trait From<T> { fn from(value: T) -> Self; }
    pub trait Into<T> { fn into(self) -> T; }
    impl<T, U: From<T>> Into<U> for T { fn into(self) -> U; }
    impl<T> From<T> for T { fn from(value: T) -> T; }
    pub trait AsRef<T: ?Sized> { fn as_ref(&self) -> &T; }
}
pub mod fmt { pub trait Display { fn fmt(&self) {} } pub trait Debug { fn fmt(&self) {} } impl<T: ?Sized + Display> Display for &T {} }
pub mod cmp { pub trait PartialEq<R: ?Sized = Self> { fn eq(&self, other: &R) -> bool; } pub trait Ord { fn max(self, other: Self) -> Self; } }
pub mod ops {
    pub trait Deref { type Target: ?Sized; fn deref(&self) -> &Self::Target; }
    pub trait Add<Rhs = Self> { type Output; fn add(self, rhs: Rhs) -> Self::Output; }
    pub trait Index<I: ?Sized> { type Output: ?Sized; fn index(&self, index: I) -> &Self::Output; }
    pub trait FnOnce<A> { type Output; }
    pub trait FnMut<A>: FnOnce<A> {}
    pub trait Fn<A>: FnMut<A> {}
}
pub mod future {
    pub trait Future { type Output; }
    pub trait IntoFuture { type Output; }
    impl<F: Future> IntoFuture for F { type Output = <F as Future>::Output; }
}
pub mod option {
    pub enum Option<T> { None, Some(T) }
    impl<T> Option<T> {
        pub fn unwrap(self) -> T;
        pub fn map<U, F: FnOnce(T) -> U>(self, f: F) -> Option<U>;
        pub fn ok_or<E>(self, err: E) -> Result<T, E>;
        pub fn as_ref(&self) -> Option<&T>;
        pub fn unwrap_or_default(self) -> T where T: Default;
    }
}
pub mod result {
    pub enum Result<T, E> { Ok(T), Err(E) }
    impl<T, E> Result<T, E> {
        pub fn unwrap(self) -> T;
        pub fn map_err<F, O: FnOnce(E) -> F>(self, op: O) -> Result<T, F>;
        pub fn ok(self) -> Option<T>;
    }
}
pub mod iter {
    pub trait IntoIterator { type Item; type IntoIter: Iterator<Item = Self::Item>; fn into_iter(self) -> Self::IntoIter; }
    impl<I: Iterator> IntoIterator for I { type Item = <I as Iterator>::Item; type IntoIter = I; fn into_iter(self) -> I; }
    pub trait FromIterator<A> { fn from_iter<T: IntoIterator<Item = A>>(iter: T) -> Self; }
    pub trait Iterator {
        type Item;
        fn next(&mut self) -> Option<Self::Item>;
        fn map<B, F: FnMut(Self::Item) -> B>(self, f: F) -> Map<Self, F> where Self: Sized;
        fn filter<P: FnMut(&Self::Item) -> bool>(self, predicate: P) -> Filter<Self, P> where Self: Sized;
        fn collect<B: FromIterator<Self::Item>>(self) -> B where Self: Sized;
        fn zip<U: IntoIterator>(self, other: U) -> Zip<Self, <U as IntoIterator>::IntoIter> where Self: Sized;
        fn fold<B, F: FnMut(B, Self::Item) -> B>(self, init: B, f: F) -> B where Self: Sized;
    }
    impl<I: Iterator + ?Sized> Iterator for &mut I { type Item = <I as Iterator>::Item; fn next(&mut self) -> Option<I::Item>; }
    pub struct Map<I, F> {}
    impl<B, I: Iterator, F: FnMut(I::Item) -> B> Iterator for Map<I, F> { type Item = B; fn next(&mut self) -> Option<B>; }
    pub struct Filter<I, P> {}
    impl<I: Iterator, P: FnMut(&I::Item) -> bool> Iterator for Filter<I, P> { type Item = I::Item; fn next(&mut self) -> Option<I::Item>; }
    pub struct Zip<A, B> {}
    impl<A: Iterator, B: Iterator> Iterator for Zip<A, B> { type Item = (A::Item, B::Item); fn next(&mut self) -> Option<(A::Item, B::Item)>; }
}
pub mod slice {
    impl<T> [T] {
        pub fn iter(&self) -> Iter<'_, T>;
        pub fn len(&self) -> usize;
        pub fn first(&self) -> Option<&T>;
    }
    pub struct Iter<'a, T> {}
    impl<'a, T> Iterator for Iter<'a, T> { type Item = &'a T; fn next(&mut self) -> Option<&'a T>; }
}
pub mod str { impl str { pub fn len(&self) -> usize; pub fn trim(&self) -> &str; } }
";

const ALLOC: &str = "
pub mod vec {
    pub struct Vec<T> {}
    impl<T> Vec<T> { pub const fn new() -> Vec<T>; pub fn push(&mut self, value: T); pub fn pop(&mut self) -> Option<T>; }
    impl<T> ::core::ops::Deref for Vec<T> { type Target = [T]; fn deref(&self) -> &[T]; }
    impl<T, I: ::core::slice::SliceIndex<[T]>> ::core::ops::Index<I> for Vec<T> { type Output = <I as ::core::slice::SliceIndex<[T]>>::Output; }
    impl<T> ::core::iter::FromIterator<T> for Vec<T> { fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Vec<T>; }
    impl<T> ::core::iter::IntoIterator for Vec<T> { type Item = T; type IntoIter = IntoIter<T>; fn into_iter(self) -> IntoIter<T>; }
    impl<'a, T> ::core::iter::IntoIterator for &'a Vec<T> { type Item = &'a T; type IntoIter = ::core::slice::Iter<'a, T>; fn into_iter(self) -> ::core::slice::Iter<'a, T>; }
    pub struct IntoIter<T> {}
    impl<T> ::core::iter::Iterator for IntoIter<T> { type Item = T; fn next(&mut self) -> Option<T>; }
}
pub mod string {
    pub struct String {}
    impl String { pub fn new() -> String; pub fn push_str(&mut self, s: &str); pub fn as_str(&self) -> &str; }
    impl ::core::ops::Deref for String { type Target = str; fn deref(&self) -> &str; }
    impl<'a> ::core::convert::From<&'a str> for String { fn from(s: &'a str) -> String; }
    pub trait ToString { fn to_string(&self) -> String; }
    impl<T: ::core::fmt::Display + ?Sized> ToString for T { fn to_string(&self) -> String; }
}
pub mod boxed {
    pub struct Box<T: ?Sized> {}
    impl<T> Box<T> { pub fn new(x: T) -> Box<T>; }
    impl<T: ?Sized> ::core::ops::Deref for Box<T> { type Target = T; fn deref(&self) -> &T; }
}
pub mod sync {
    pub struct Arc<T: ?Sized> {}
    impl<T> Arc<T> { pub fn new(data: T) -> Arc<T>; }
    impl<T: ?Sized> Arc<T> { pub fn downgrade(this: &Arc<T>) -> usize; }
    impl<T: ?Sized> ::core::clone::Clone for Arc<T> { fn clone(&self) -> Arc<T>; }
    impl<T: ?Sized> ::core::ops::Deref for Arc<T> { type Target = T; fn deref(&self) -> &T; }
}
";

const STD: &str = "
pub use core::*;
pub use alloc::{vec, string, boxed, sync};
#[macro_export] macro_rules! println { () => {}; }
#[macro_export] macro_rules! format { () => {}; }
pub mod prelude { pub mod rust_2024 {
    pub use core::{marker::{Send, Sized, Copy}, clone::Clone, default::Default, convert::{From, Into, AsRef}, cmp::{PartialEq, Ord}};
    pub use core::ops::{Fn, FnMut, FnOnce};
    pub use core::option::Option::{self, None, Some};
    pub use core::result::Result::{self, Err, Ok};
    pub use core::iter::{IntoIterator, Iterator, FromIterator};
    pub use core::future::{Future, IntoFuture};
    pub use alloc::{vec::Vec, string::{String, ToString}, boxed::Box};
} }
";

fn last_call(files: &[(&str, &str)]) -> String {
    let lib = [
        ("core/lib.rs", CORE),
        ("alloc/lib.rs", ALLOC),
        ("std/lib.rs", STD),
        ("helper/lib.rs", "pub mod tool; pub struct Tool {} impl Tool { pub fn new() -> Tool; pub fn run(&self); } pub trait Runs { fn go(&self) {} } impl<T> Runs for T {} #[macro_export] macro_rules! say { () => {}; }"),
    ];
    let own = files.iter().map(|f| (*f, false));
    let all: Vec<_> = own.chain(lib.iter().map(|f| (*f, true))).collect();
    let paths: HashSet<&str> = files.iter().map(|f| f.0).collect();
    let mut units = vec![];
    for ((path, source), library) in &all {
        if path.ends_with("Cargo.toml") {
            units.push(sci_resolve::manifest(path, source));
            continue;
        }
        let tree = sci_langs::read(path, source).expect("an adapter");
        let module = (rules::of(tree.lang).module_of)(path, &paths);
        units.push(read(&tree, source, path, &module, *library));
    }
    let mut p = Project::new(units);
    let answers = p.resolve();
    let main = files.iter().position(|f| f.0.ends_with("main.rs"));
    let main = main.expect("main.rs");
    let calls = &p.units[main].calls;
    let last =
        (0..calls.len()).max_by_key(|i| (calls[*i].span.1, std::cmp::Reverse(calls[*i].span.0)));
    let answer = &answers[main][last.expect("a call")];
    let seen = if answer.observed { "seen " } else { "" };
    format!("{seen}{}", p.name(&answer.target))
}

/// `src/main.rs` holds `head` and a function made of `body`, next to the module `shapes`.
fn target(head: &str, body: &str) -> String {
    let shapes = (
        "src/shapes.rs",
        "
pub trait Shape { fn area(&self) -> u32; fn twice(&self) -> u32 { self.area() * 2 } }
#[derive(Clone, Default)]
pub struct Square { pub side: Side, pub name: Option<String>, pub on: fn() -> Side }
impl Square {
    pub fn new() -> Result<Self, Bad> { Err(Bad) }
    pub fn side(&self) -> &Side { &self.side }
    pub fn with(mut self, side: Side) -> Self { self.side = side; self }
}
impl Shape for Square { fn area(&self) -> u32 { 0 } }
#[derive(Clone, Copy, Default)]
pub struct Side(pub u32);
impl Side { pub fn half(self) -> Side { self } }
impl std::ops::Add for Side { type Output = Side; fn add(self, o: Side) -> Side { o } }
impl From<u32> for Side { fn from(v: u32) -> Side { Side(v) } }
pub struct Bad;
impl Bad { pub fn code(&self) -> u32 { 0 } }
pub enum Kind { Round(Side), Flat { square: Square }, None }
impl Kind { pub const BASE: Side = Side(1); pub fn all() -> Vec<Kind> { Vec::new() } }
",
    );
    let main = format!("mod shapes;\nuse shapes::*;\n{head}\nfn run() {{\n{body}\n}}\n");
    let name = last_call(&[shapes, ("src/main.rs", &main)]);
    name.replace("crate.shapes.", "").replace("crate.", "main.")
}

fn check(cases: &[(&str, &str, &str)]) {
    let mut wrong = vec![];
    for (head, body, expected) in cases {
        let got = target(head, body);
        if got != *expected {
            wrong.push(format!("{head}\n{body}\n   is {expected}\n  got {got}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong\n{}",
        wrong.len(),
        wrong.join("\n\n")
    );
}

#[test]
fn values_know_their_methods() {
    check(&[
        ("", "Square::new()", "Square.new"),
        ("", "let s = Square::new().unwrap(); s.side().half()", "Side.half"),
        ("", "let mut s = None; s = Some(Side(1)); s.unwrap().half()", "Side.half"),
        ("", "if let Err(e) = Square::new() { e.code(); }", "Bad.code"),
        ("", "let Ok(s) = Square::new() else { return }; s.area()", "Square.area"),
        ("", "match Kind::None { Kind::Round(s) => s.half(), _ => Side(0) }", "Side"),
        ("", "if let Kind::Flat { square } = &Kind::None { square.side() }", "Square.side"),
        ("", "if let Kind::Flat { square: Square { side, .. } } = Kind::None { side.half() }", "Side.half"),
        ("", "Kind::BASE.half()", "Side.half"),
        ("", "(Side(1) + Side(2)).half()", "Side.half"),
        ("", "let (a, b) = (1, Side(1)); b.half()", "Side.half"),
        ("", "let s = Side(1); { let s = 1u32; } s.half()", "Side.half"),
        ("", "let x: Side = 3.into(); x.half()", "Side.half"),
        ("", "Side::from(3).half()", "Side.half"),
        ("", "let s: Side = Default::default(); s.half()", "Side.half"),
        // Containers and iterators.
        ("", "for k in Kind::all() { match k { Kind::Round(s) => { s.half(); } _ => {} } }", "Side.half"),
        ("", "let v = vec![Side(1)]; for s in v.iter().map(|s| s.half()) { s.half(); }", "Side.half"),
        ("", "let mut v = Vec::new(); v.push(Side(1)); v.pop().unwrap().half()", "Side.half"),
        ("", "let v: Vec<_> = vec![Side(1)].into_iter().map(|s| Some(s)).collect(); v.first().unwrap().as_ref().unwrap().half()", "Side.half"),
        ("", "let v = vec![Side(1)]; let w = vec![Square::new()]; for (a, b) in v.iter().zip(&w) { a.half(); }", "Side.half"),
        ("", "let v = vec![Side(1)]; v.into_iter().fold(Kind::BASE, |a, b| a + b).half()", "Side.half"),
        ("", "Kind::all().len()", "core.slice.[T].len"),
        ("", "String::new().trim()", "core.str.str.trim"),
        // Smart pointers.
        ("", "Box::new(Side(1)).half()", "Side.half"),
        ("use std::sync::Arc;", "let a = Arc::new(Side(1)); a.clone().half()", "Side.half"),
        ("use std::sync::Arc;", "let a = Arc::new(Side(1)); Arc::clone(&a)", "alloc.sync.Arc.clone"),
        ("", "let b: Box<dyn Shape> = Box::new(Square::new().unwrap()); b.area()", "Shape.area"),
        // Functions held by something.
        ("", "let f = |x: Side| x; f(Side(1)).half()", "Side.half"),
        ("", "let f = || Side(1); f()", "main.run"),
        ("", "let s = Square::new().unwrap(); (s.on)()", "? Value"),
        ("", "let s = Square::new().unwrap(); (s.on)().half()", "Side.half"),
        ("", "Some(1).map(Side).unwrap().half()", "Side.half"),
        ("", "Some(Side(1)).map(Side::half).unwrap().half()", "Side.half"),
        // Control flow gives values.
        ("", "let s = if true { Side(1) } else { return }; s.half()", "Side.half"),
        ("", "let s = loop { break Side(1) }; s.half()", "Side.half"),
        ("", "let s = 'a: { if true { break 'a Side(1) } Side(2) }; s.half()", "Side.half"),
        ("", "let s = { let t = Side(1); t }; s.half()", "Side.half"),
        ("", "let s = unsafe { Side(1) }; s.half()", "Side.half"),
    ]);
}

#[test]
fn signatures_carry_types() {
    check(&[
        ("fn f() -> Result<Square, Bad> { let s = Square::new()?; s.with(Side(1)).area(); Ok(s) }", "if let Err(e) = f().map_err(|e| Some(e)) { e.unwrap().code(); }", "Bad.code"),
        ("fn f() -> impl Shape { Square::new().unwrap() }", "f().area()", "Shape.area"),
        ("fn f(s: impl Shape) { s.area() }", "", "Shape.area"),
        ("fn f<T: Shape>(s: &T) { s.twice() }", "", "Shape.twice"),
        ("fn f<T>(s: T) where T: Into<Side> { s.into().half() }", "", "Side.half"),
        ("fn f<T: Fn() -> Side>(s: T) { s().half() }", "", "Side.half"),
        ("fn f<T: Fn() -> Side>(s: T) { s() }", "", "? Value"),
        ("fn f<T>(x: T) -> T { x }", "f(Side(1)).half()", "Side.half"),
        ("fn f<T: Default>() -> T { T::default() }", "f::<Side>().half()", "Side.half"),
        ("fn f<I: Iterator<Item = Side>>(mut i: I) { i.next().unwrap().half() }", "", "Side.half"),
        ("fn f(i: &mut dyn Iterator<Item = Side>) { i.next().unwrap().half() }", "", "Side.half"),
        ("async fn f() -> Side { Side(1) }", "async { f().await.half() }", "Side.half"),
        ("type Many = Vec<Side>;", "let m: Many = Vec::new(); m.first().unwrap().half()", "Side.half"),
        ("struct W<T> { v: T } impl<T: Clone> W<T> { fn get(&self) -> T { self.v.clone() } }", "W { v: Side(1) }.get().half()", "Side.half"),
        ("struct W(Square); impl std::ops::Deref for W { type Target = Square; fn deref(&self) -> &Square { &self.0 } }", "W(Square::new().unwrap()).side().half()", "Side.half"),
        ("struct W(Square); impl std::ops::Deref for W { type Target = Square; fn deref(&self) -> &Square { &self.0 } } impl W { fn side(&self) {} }", "W(Square::new().unwrap()).side()", "main.W.side"),
        ("static ALL: &[Side] = &[Side(1)];", "ALL[0].half()", "Side.half"),
        ("trait Has { type Of; fn of(&self) -> Self::Of; } impl Has for Side { type Of = Square; fn of(&self) -> Square { loop {} } }", "Side(1).of().side()", "Square.side"),
        // An associated type through a bound.
        ("trait Has { type Of: Shape; fn of(&self) -> Self::Of; } fn f<H: Has>(h: H) { h.of().area() }", "", "Shape.area"),
        // The implementation, not the declaration.
        ("struct A; struct B; impl Shape for A { fn area(&self) -> u32 { 1 } } impl Shape for B { fn area(&self) -> u32 { 2 } }", "B.area()", "main.B.area"),
        ("struct A; impl Shape for A { fn area(&self) -> u32 { 1 } }", "A.twice()", "Shape.twice"),
        ("struct A; impl Shape for A { fn area(&self) -> u32 { 1 } }", "Shape::area(&A)", "main.A.area"),
        ("struct A; impl Shape for A { fn area(&self) -> u32 { 1 } }", "<A as Shape>::area(&A)", "main.A.area"),
        // `&self` before `self` by reference, the type before the trait.
        ("trait Half { fn half(&self) {} } impl Half for Side {}", "Side(1).half()", "Side.half"),
        ("trait Half { fn quarter(&self) {} } impl<T> Half for T {}", "Side(1).quarter()", "main.Half.quarter"),
        // `dyn` before a global path, methods of the object type itself.
        ("impl dyn ::helper::Runs { fn own(&self) {} } fn f(x: Box<dyn helper::Runs>) { x.own() }", "", "main.Runs.own"),
        // `Box<T>` needs a type of known size, `&T` does not.
        ("impl<T: Shape> Shape for Box<T> { fn area(&self) -> u32 { 1 } }", "let b: Box<dyn Shape> = loop {}; b.area()", "Shape.area"),
        ("trait Up: std::fmt::Debug + std::fmt::Display {} fn f(x: &dyn Up) { x.fmt() }", "", "? Expression"),
        // A closure in a box knows its arguments by what the box is to be.
        ("fn run<R>(j: Box<dyn Fn(Square) -> R>) -> R { loop {} }", "run(Box::new(|b| b.side().half())).half()", "Side.half"),
        // An impl sees the trait it is for.
        ("struct W<'a>(&'a dyn std::fmt::Display); impl std::fmt::Display for W<'_> { fn fmt(&self) { match self { W(d) => d.fmt() } } }", "", "core.fmt.Display.fmt"),
        // The trait of a derive, by the name it was imported under or the only one of the project.
        ("use std::clone::Clone as Copies; #[derive(Copies)] struct A { x: Side }", "A { x: Side(1) }.clone().x.half()", "Side.half"),
        ("mod rows { pub trait FromRow { fn from_row() -> crate::Side; } } use rows::FromRow; #[derive(unheard::Not, FromRow)] struct A;", "A::from_row().half()", "Side.half"),
        ("", "option_env!(\"X\").unwrap().len()", "core.str.str.len"),
    ]);
}

#[test]
fn macros_declare() {
    check(&[
        ("macro_rules! m { ($t:ident, $f:ident) => { impl $t { fn first(&self) -> &Side { &self.$f } } }; } struct A { x: Side } m!(A, x);", "A { x: Side(1) }.first().half()", "Side.half"),
        ("macro_rules! m { ($t:ident) => { impl $t { fn first(&self) {} } }; } struct A; m!(A);", "A.first()", "main.m.$t.first"),
        ("macro_rules! m { ($($t:ty => $v:expr),+ $(,)?) => { $(impl Shape for $t { fn area(&self) -> u32 { $v } })+ }; } struct A; struct B; m! { A => 1, B => 2, }", "B.area()", "main.m.$t.area"),
        ("macro_rules! m { () => {}; ($n:ident $($rest:tt)*) => { struct $n; impl $n { fn go(&self) -> Side { Side(1) } } m!($($rest)*); }; } m!(A B C);", "C.go().half()", "Side.half"),
        ("macro_rules! m { ($(#[$a:meta])* $v:vis struct $n:ident { $($f:ident : $t:ty),* }) => { $(#[$a])* $v struct $n { $($f: $t),* } }; } m! { #[derive(Clone)] pub struct A { x: Side } }", "A { x: Side(1) }.clone().x.half()", "Side.half"),
        ("macro_rules! m { ($($f:ident: $t:ty),*) => { $(fn $f(&self) -> $t { loop {} })* }; } struct A; impl A { m!(one: u8, two: Side); }", "A.two().half()", "Side.half"),
        ("macro_rules! m { ($f:ident) => { paste::paste! { fn [<get_ $f>]() -> Side { Side(1) } } }; } m!(x);", "get_x().half()", "Side.half"),
        ("macro_rules! m { ($f:ident) => { fn $f() {} }; } m!(x);", "x()", "main.m.$f"),
        ("macro_rules! m { ($f:expr) => { fn go() { $f(1) } }; }", "", "? Parameter"),
    ]);
}

#[test]
fn names_lead_somewhere() {
    let lib = "pub mod deep; mod hidden; pub use hidden::Secret; pub use deep::inner as short; pub fn top() {} #[macro_use] mod says { #[macro_export] macro_rules! told { () => {}; } }";
    let deep = "pub mod inner { pub fn f() {} pub fn g() { super::super::top() } } pub fn d() {}";
    let hidden = "pub struct Secret; impl Secret { pub fn tell(&self) {} }";
    let mut wrong = vec![];
    for (toml, main, expected) in [
        ("[package]\nname = \"my-app\"", "fn main() { my_app::top() }", "app.top"),
        ("[package]\nname = \"my-app\"\n[lib]\nname = \"other\"", "fn main() { other::deep::d() }", "deep.d"),
        ("[package]\nname = \"my-app\"", "use my_app::short; fn main() { short::f() }", "deep.inner.f"),
        ("[package]\nname = \"my-app\"", "use my_app::Secret as S; fn main() { S.tell() }", "hidden.Secret.tell"),
        ("[package]\nname = \"my-app\"", "use my_app::{deep::{self, inner::*}}; fn main() { deep::d(); f() }", "deep.inner.f"),
        ("[package]\nname = \"my-app\"", "fn f() {} mod a { fn f() {} mod b { fn x() { super::f() } } }", "main.a.f"),
        ("[package]\nname = \"my-app\"", "mod a { pub fn f() {} } fn main() { use a::f; f() }", "main.a.f"),
        ("[package]\nname = \"my-app\"", "fn main() { fn f() {} f() }", "main.f"),
        ("[package]\nname = \"my-app\"", "fn main() { helper::Tool::new().run() }", "helper.Tool.run"),
        ("[package]\nname = \"my-app\"\n[dependencies]\nh = { package = \"helper\" }", "fn main() { h::Tool::new().run() }", "helper.Tool.run"),
        ("[package]\nname = \"my-app\"", "fn main() { helper::Tool::new().go() }", "? Member"),
        ("[package]\nname = \"my-app\"", "use helper::Runs as _; fn main() { helper::Tool::new().go() }", "helper.Runs.go"),
        ("[package]\nname = \"my-app\"", "fn main() { unheard::of::f() }", "unheard.of.f"),
        ("[package]\nname = \"my-app\"", "macro_rules! m { () => {} } fn main() { m!() }", "main.m"),
        ("[package]\nname = \"my-app\"", "#[path = \"../else/where.rs\"] mod w; fn main() { w::f() }", "else.where.f"),
        ("[package]\nname = \"my-app\"", "#[cfg(windows)] mod os { pub fn f() {} } #[cfg(unix)] mod os { pub fn g() {} pub fn f() {} } fn main() { os::f() }", "main.os.f"),
        ("[package]\nname = \"my-app\"", "fn main() { my_app::told!() }", "told"),
        ("[package]\nname = \"my-app\"", "use my_app::told; fn main() { told!() }", "told"),
        ("[package]\nname = \"my-app\"", "#[macro_use] extern crate helper; mod a { fn f() { say!() } }", "helper.say"),
        ("[package]\nname = \"my-app\"", "use unheard::prelude::*; fn main() { Thing::new() }", "unheard.prelude.Thing.new"),
        ("[package]\nname = \"my-app\"", "use unheard::prelude::*; use silent::*; fn main() { Thing::new() }", "? Name"),
        ("[package]\nname = \"my-app\"", "mod a { pub use unheard::*; } use a::*; fn main() { go() }", "unheard.go"),
        ("[package]\nname = \"my-app\"", "mod a { fn g() {} include!(\"part.inc.rs\"); } fn main() { a::f() }", "part.inc.f"),
        ("[package]\nname = \"my-app\"", "struct S; impl S { fn f(&self) {} } fn main() { let N = S; N.f() }", "main.S.f"),
        // A module of `tests/all/main.rs`, not a build script.
        ("[package]\nname = \"my-app\"", "mod build; mod tools { pub struct T; impl T { pub fn f(&self) {} } } fn main() { build::t().f() }", "main.tools.T.f"),
        // What a module imports for itself is not handed on.
        ("[package]\nname = \"my-app\"", "mod a { use super::b::T; } mod b { pub struct T; } mod c { pub struct T; impl T { pub fn f() {} } } mod d { pub use super::a::*; pub use super::c::*; } fn main() { d::T::f() }", "main.c.T.f"),
        ("[package]\nname = \"my-app\"", "macro_rules! m { () => {} } fn f() -> u8 { 0 } fn main() { m! { f() => 1 } }", "main.m"),
    ] {
        let got = last_call(&[
            ("app/Cargo.toml", toml),
            ("app/src/lib.rs", lib),
            ("app/src/deep.rs", deep),
            ("app/src/hidden.rs", hidden),
            ("app/else/where.rs", "pub fn f() {}"),
            ("app/src/build.rs", "use crate::tools::T; pub fn t() -> T { T }"),
            ("app/src/part.inc.rs", "pub fn f() { g() }"),
            ("app/src/main.rs", main),
        ]);
        if !got.ends_with(expected.trim_start_matches("main.")) {
            wrong.push(format!("{toml}\n{main}\n   is {expected}\n  got {got}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong\n{}",
        wrong.len(),
        wrong.join("\n\n")
    );
}

#[test]
fn nothing_loops() {
    for source in [
        "struct A(B); type B = C; type C = B; fn main() { A(loop {}).0.f() }",
        "trait T: U {} trait U: T { fn f(&self); } fn main<X: T>(x: X) { x.f() }",
        "use a::*; mod a { pub use super::b::*; } mod b { pub use super::a::*; } fn main() { f() }",
        "use f as g; use g as f; fn main() { f() }",
        "struct A; impl std::ops::Deref for A { type Target = A; fn deref(&self) -> &A { self } } fn main() { A.f() }",
        "struct A; impl<T> std::ops::Deref for T { type Target = Vec<T>; } fn main() { A.f() }",
        "trait T { type O: T; fn o(self) -> Self::O; } fn f<X: T>(x: X) { x.o().o().o().f() }",
        "trait T { type O; } impl<X: T> T for Option<X> { type O = <Option<Option<X>> as T>::O; } fn f(x: <Option<u8> as T>::O) { x.f() }",
        "fn f() -> impl Iterator<Item = u8> { f() } fn main() { f().map(|x| x.g()) }",
        "fn main() { let f = |x| x(x); f(f) }",
        "fn main() { let mut x = None; x = Some(x); x.f() }",
        "const A: [u8; B] = A; const B: usize = A.len(); fn main() { A.f() }",
        "trait S { type W; } fn f<Z: S>(z: Z) where Z::W: S<W = Z::W> { z.g() }",
        "trait S { type W; } fn f<Z: S, Y: S>(z: Z, y: Y) where Z::W: S<W = Y::W>, Y::W: S<W = Z::W> { z.g() }",
        "trait S { type W; type V; fn w(self) -> Self::W; } fn f<Z: S>(z: Z) where Z::W: S<W = Z::V>, Z::V: S<V = Z::W, W = Z::V> { z.w().w().g() }",
        "trait S { type W; fn w(self) -> Self::W; } fn f<Z: S>(z: Z) where Z::W: S, <Z::W as S>::W: S<W = Option<Z::W>> { z.w().w().w().w().g() }",
    ] {
        last_call(&[("src/main.rs", source)]);
    }
    // Ten `*` that lead nowhere, then ten modules that take everything of each other.
    let nowhere: String = (0..10).map(|i| format!("pub use zz{i}::*;")).collect();
    last_call(&[("src/main.rs", &format!("{nowhere} fn main() {{ f() }}"))]);
    let all: String = (0..10).map(|i| format!("pub use super::m{i}::*;")).collect();
    let modules: String = (0..10).map(|i| format!("mod m{i} {{ {all} pub fn f{i}() {{}} }}")).collect();
    assert_eq!(last_call(&[("src/main.rs", &format!("{modules} use m1::*; fn main() {{ g(); f9() }}"))]), "crate.m9.f9");
}
