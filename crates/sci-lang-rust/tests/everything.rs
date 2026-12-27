#!/usr/bin/env run-cargo-script
//! A file that uses the whole language. Read by `rust.rs`, never compiled.
#![cfg(any())]
#![allow(dead_code, unused)]

extern crate alloc;
extern crate core as base;

use std::collections::{self, hash_map::Entry, BTreeMap as Tree, HashMap};
use std::io::prelude::*;
pub(crate) use self::shapes::Shape;
use {crate::other, super::parent::{self as up}};
use ::absolute::path;

mod file;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "boom")]
    fn it_fails() {
        panic!("boom {}", 1);
    }
}

pub mod shapes {
    #[derive(Debug, Clone, PartialEq)]
    #[non_exhaustive]
    pub enum Shape {
        Unit,
        Number = 3,
        #[doc = "round"]
        Circle(f64, pub u8),
        Rect { width: f64, #[serde(default)] height: f64 },
    }
}

pub const LIMIT: usize = 1_000;
static mut COUNTER: u64 = 0;
type Table<'a, K = u8> = HashMap<K, &'a str>;
type Callback = Box<dyn Fn(&str, u8) -> Result<(), Error> + Send + 'static>;
type Never = fn(*const u8, *mut [u8; 4], ...) -> !;

#[derive(Default)]
#[cfg_attr(feature = "serde", derive(Serialize), serde(rename_all = "kebab-case"))]
pub struct Point<T: Copy = i32, const N: usize = 3>
where
    T: Into<f64>,
{
    pub x: T,
    #[cfg(unix)]
    y: [T; N],
}

struct Unit;
struct Wrapper(pub Vec<u8>, #[allow(unused)] String);

union Bits {
    float: f32,
    int: u32,
}

pub trait Area: Sized + std::fmt::Debug {
    type Output: Default;
    const SIDES: u32;
    const NAMED: bool = true;

    fn area(&self) -> Self::Output;
    fn twice(self: Box<Self>) -> f64 {
        2.0
    }
    fn make() -> impl Iterator<Item = u8> + '_;
}

unsafe impl<T> Send for Point<T> where T: Send {}
impl !Sync for Unit {}

impl<'a, T: Copy + ?Sized, const N: usize> Area for &'a Point<T, N>
where
    for<'b> T: Fn(&'b u8) -> u8,
{
    type Output = f64;
    const SIDES: u32 = 4;

    fn area(&self) -> Self::Output {
        self.x as f64 * -1.5e3
    }
}

extern "C" {
    static errno: i32;
    fn printf(format: *const c_char, ...) -> c_int;
}

unsafe extern "C" {
    safe fn abs(x: i32) -> i32;
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn exported(mut a: u8, (b, _): (u8, u8), #[cfg(x)] c: u8) {}

const fn constant() -> &'static [u8] {
    b"bytes"
}

async fn fetch<T>(url: &str) -> Result<T, Box<dyn Error>>
where
    T: DeserializeOwned,
{
    let body = get(url).await?.text().await?;
    Ok(serde_json::from_str::<T>(&body)?)
}

fn literals() {
    let all = (1, 0xff_u8, 0b1, 1.5, 2f32, 'c', b'c', '\n', "s", b"b", c"c", r#"raw "x""#, br"b", true, ());
    let grid = [[0u8; 4]; 2];
    let one = (1,);
    let list = [1, 2, 3,];
}

fn control(items: &mut Vec<Option<u32>>) -> Option<u32> {
    let mut total = 0;
    'outer: for (i, item) in items.iter().enumerate() {
        while let Some(value) = item {
            if *value == 0 { continue 'outer; } else if i > 3 && total <= 9 || !true { break; }
            total += value;
        }
    }
    let found = 'search: {
        if total > 1 { break 'search 1; }
        0
    };
    let looped = loop { break total << 1; };
    let Some(first) = items.first() else { return None };
    if let Some(a) = first && let 1..=5 = a && *a != 2 {}
    let ranges = (.., 1.., ..2, 1..2, ..=3, 1..=3);
    let slice = &mut items[1..];
    let label = match total {
        0 => "none",
        1 | 2 => { "few" }
        n @ 3..=9 if n % 2 == 1 => "odd",
        #[cfg(big)]
        10.. => "big",
        i32::MIN..0 | -1 => "negative",
        Shape::Circle(r, ..) | Shape::Other { r, .. } => "round",
        Point { x: 0, ref y, ref mut z, mut w } => "point",
        [first, .., last] => "ends",
        [rest @ .., &b] => "rest",
        (a, _) => "pair",
        CONST | path::CONST => "constant",
        _ => unreachable!(),
    };
    #[allow(clippy::all)]
    total ^= 1;
    #[cfg(debug_assertions)]
    println!("debug");
    #[cfg(unix)]
    { total -= 1; }
    unsafe { COUNTER += 1; }
    const { assert!(LIMIT > 0) };
    let raw = &raw const total;
    let borrowed = &raw;
    a = b;
    (a, b) = (b, a);
    [c, d.e] = [1, 2];
    _ = total;
    *slice = x | y & z ^ w >> 1;
    return if total > 0 { Some(total) } else { None };
}

fn closures() -> impl Fn(u8) -> u8 {
    let add = |a: u8, b| -> u8 { a + b };
    let moved = move || add(1, 2);
    let later = async move { moved().await };
    let also = async |x| x;
    let typed = Vec::<u8>::with_capacity(4);
    let method = <Vec<u8> as Default>::default;
    let function = parse::<u8>;
    let made = Point::<u8, 3> { x: 1, ..Default::default() };
    items.iter().filter(|&&x| x > 1).map(|(a, _)| a).collect::<Vec<_>>();
    move |x| x + 1
}

fn macros() {
    let v = vec![1, 2, f(3)];
    let zeros = vec![0; v.len()];
    let text = format!("{v:?} {0} {named:>width$} {{}}", zeros[0], named = 1);
    assert!(v.is_empty(), "not empty: {}", v.len());
    assert_eq!(v, zeros);
    assert_ne!(v[0], 1, "same");
    debug_assert!(matches!(v.first(), Some(1 | 2) if zeros.len() > 1));
    write!(out, "{}", |a, b| a + b)?;
    tracing::info!(target: "app", user.id = %id, ?error, "message {}", 1);
    let data = json!({ "name": name, "list": [1, null, { "deep": true }], "empty": {} });
    let map = hashmap! { "a" => 1, "b" => 2 };
    let sizes = [size_of!(Vec<u8, A>), token![=], pair!(add F64(1.0))];
    tokio::select! {
        biased;
        Some(x) = rx.recv(), if open => handle(x).await,
        _ = sleep(1) => { return; }
        else => break,
    }
    try!(old());
    let code = quote! {
        #(#attributes)*
        #visibility fn #name(&self) -> #ty { self.#field.call(#(#arguments),*) }
    };
    asm!("mov {0}, {1}", out(reg) x, in(reg) y, options(nostack));
}

thread_local! {
    static CACHE: RefCell<Vec<u8>> = RefCell::new(Vec::new());
}

cfg_if::cfg_if! {
    if #[cfg(unix)] {
        fn system() {}
    } else if #[cfg(all(windows, not(feature = "x")))] {
        fn system() {}
    } else {
        fn system() {}
    }
}

#[macro_export]
macro_rules! implement {
    () => {};
    ($name:ident, $($field:ident : $ty:ty),* $(,)?) => {
        impl $crate::Area for $name {
            $(fn $field(&self) -> $ty { self.$field })*
        }
    };
    ($($x:expr);+) => { vec![$($x),+] };
}

macro_rules! square {
    ($x:expr) => { $x * $x };
}
