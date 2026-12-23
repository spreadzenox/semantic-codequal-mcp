// SPDX-License-Identifier: MIT OR Apache-2.0
//! Rust behavioral probe harness (independently authored microprograms, std only).
//! Input: TSV lines `id<TAB>op<TAB>arg...`; output: `id<TAB><outcome JSON>`.
//! Every scalar leaf is a string (floats as IEEE-754 bit hex, strings as byte hex).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::hint::black_box;
use std::num::IntErrorKind;
use std::panic::{self, AssertUnwindSafe};

thread_local! {
    static TRACE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn t(label: &str) {
    TRACE.with(|trace| trace.borrow_mut().push(label.to_owned()));
}

struct Guard(&'static str);

impl Drop for Guard {
    fn drop(&mut self) {
        t(self.0);
    }
}

enum V {
    I(i128),
    F(f64),
    B(bool),
    S(Vec<u8>),
    List(Vec<V>),
    OptionNone,
    Unit,
    Err(&'static str),
}

struct Unsupported;

fn ints(xs: &[i64]) -> V {
    V::List(xs.iter().map(|x| V::I(*x as i128)).collect())
}

fn s(x: &str) -> V {
    V::S(x.as_bytes().to_vec())
}

fn parse_err(kind: &IntErrorKind) -> V {
    match kind {
        IntErrorKind::PosOverflow | IntErrorKind::NegOverflow => V::Err("range"),
        _ => V::Err("syntax"),
    }
}

#[derive(Clone, Default)]
struct Arg {
    i: i64,
    f: f64,
    s: String,
    il: Vec<i64>,
    fl: Vec<f64>,
    sl: Vec<String>,
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn parse_arg(tok: &str) -> Arg {
    let (tag, body) = tok.split_once(':').unwrap();
    let mut a = Arg::default();
    let items = || body.split(',').filter(|p| !p.is_empty());
    match tag {
        "i" => a.i = body.parse().unwrap(),
        "f" => a.f = f64::from_bits(u64::from_str_radix(body, 16).unwrap()),
        "s" => a.s = String::from_utf8(unhex(body)).unwrap(),
        "b" => a.i = i64::from(body == "1"),
        "L" => a.il = items().map(|p| p.parse().unwrap()).collect(),
        "F" => {
            a.fl = items()
                .map(|p| f64::from_bits(u64::from_str_radix(p, 16).unwrap()))
                .collect()
        }
        "S" => {
            a.sl = items()
                .map(|p| String::from_utf8(unhex(p)).unwrap())
                .collect()
        }
        _ => panic!("bad token"),
    }
    a
}

fn finally_override() -> Result<V, Unsupported> {
    Err(Unsupported)
}

fn catch_resume() -> i64 {
    let result = panic::catch_unwind(|| {
        t("body");
        panic!("boom");
    });
    if result.is_err() {
        t("handler");
    }
    1
}

fn op(name: &str, a: &[Arg]) -> Result<V, Unsupported> {
    let v = match name {
        // division
        "quot" | "slash" => V::I((a[0].i / a[1].i) as i128),
        "rem" => V::I((a[0].i % a[1].i) as i128),
        "fdiv" => V::F(a[0].f / a[1].f),
        // entiers
        "add" => V::I((a[0].i + a[1].i) as i128),
        "mul" => V::I((a[0].i * a[1].i) as i128),
        "add32" => V::I(((a[0].i as i32) + (a[1].i as i32)) as i128),
        "neg" => V::I((-a[0].i) as i128),
        "parse" => match a[0].s.parse::<i64>() {
            Ok(v) => V::I(v as i128),
            Err(e) => parse_err(e.kind()),
        },
        "shl" => V::I((a[0].i << (a[1].i as u32)) as i128),
        "shr" => V::I((a[0].i >> (a[1].i as u32)) as i128),
        // flottants
        "fadd" => V::F(a[0].f + a[1].f),
        "fmul" => V::F(a[0].f * a[1].f),
        "round" => V::F(a[0].f.round()),
        "ftoi" => V::I((a[0].f as i64) as i128),
        "fstr" => s(&format!("{}", a[0].f)),
        // egalite
        "feq" => V::B(a[0].f == a[1].f),
        "self_eq" => {
            let x = a[0].f;
            #[allow(clippy::eq_op)]
            V::B(x == x)
        }
        "big_eq" => V::B(a[0].i == a[1].i),
        "identity_fresh" => {
            let x = black_box(vec![1]);
            let y = black_box(vec![1]);
            V::List(vec![V::B(x == y), V::B(std::ptr::eq(&x, &y))])
        }
        // chaines
        "len" => V::I(a[0].s.len() as i128),
        "cp_count" => V::I(a[0].s.chars().count() as i128),
        "first_unit" => V::I(a[0].s.as_bytes()[0] as i128),
        "upper" => s(&a[0].s.to_uppercase()),
        "str_eq" => V::B(a[0].s == a[1].s),
        "str_lt" => V::B(a[0].s < a[1].s),
        "slice_prefix" => s(&a[0].s[..a[1].i as usize]),
        // nul_et_indefini
        "missing_key" | "missing_key_soft" => {
            let m: BTreeMap<&str, i64> = BTreeMap::from([("a", 1)]);
            match m.get(black_box("k")) {
                Some(v) => V::I(*v as i128),
                None => V::OptionNone,
            }
        }
        "null_eq" => V::B(black_box(None::<i64>) == None),
        "wrapped_null_is_null" => {
            let p: Option<&i64> = black_box(None);
            let i: Option<Option<&i64>> = Some(p);
            V::B(i.is_none())
        }
        "null_plus_one" => {
            let p: Option<i64> = black_box(None);
            V::I((p.unwrap() + 1) as i128)
        }
        "absent_default" => V::I(black_box(None::<i64>).unwrap_or(5) as i128),
        // tri
        "sort_ints" => {
            let mut xs = a[0].il.clone();
            xs.sort();
            ints(&xs)
        }
        "sort_stable" => {
            let keys = &a[0].il;
            let mut idx: Vec<i64> = (0..keys.len() as i64).collect();
            idx.sort_by_key(|&i| keys[i as usize]);
            ints(&idx)
        }
        "sort_inplace" => {
            let mut xs = a[0].il.clone();
            let r: () = xs.sort();
            let _ = r;
            V::List(vec![V::Unit, ints(&xs)])
        }
        "sort_copy" => {
            let xs = a[0].il.clone();
            let mut ys = xs.clone();
            ys.sort();
            V::List(vec![ints(&ys), ints(&xs)])
        }
        "sort_floats" => {
            let mut xs = a[0].fl.clone();
            xs.sort_by(f64::total_cmp);
            V::List(xs.into_iter().map(V::F).collect())
        }
        "sort_strings" => {
            let mut xs = a[0].sl.clone();
            xs.sort();
            V::List(xs.iter().map(|x| s(x)).collect())
        }
        // exceptions
        "finally_on_error" => {
            let _cleanup = Guard("cleanup");
            t("body");
            panic!("boom");
        }
        "cleanup_lifo" => {
            {
                let _c1 = Guard("c1");
                let _c2 = Guard("c2");
                t("body");
            }
            V::I(0)
        }
        "finally_override" => return finally_override(),
        "index_oob" => {
            let xs = vec![1i64, 2, 3];
            V::I(xs[a[0].i as usize] as i128)
        }
        "parse_error" => match a[0].s.parse::<i64>() {
            Ok(v) => V::I(v as i128),
            Err(e) => parse_err(e.kind()),
        },
        "arg_order" => {
            let fa = || {
                t("a");
                1i64
            };
            let fb = || -> i64 {
                t("b");
                panic!("b")
            };
            let fc = || {
                t("c");
                3i64
            };
            let f = |x: i64, _y: i64, _z: i64| {
                t("f");
                x
            };
            V::I(f(fa(), fb(), fc()) as i128)
        }
        "catch_resume" => V::I(catch_resume() as i128),
        // alias
        "assign_mutate" => {
            let mut x = vec![1i64, 2, 3];
            {
                let y = &mut x;
                y[0] = 9;
            }
            let y = &x;
            V::List(vec![ints(&x), ints(y)])
        }
        "slice_mutate" => {
            let mut x = vec![1i64, 2, 3];
            {
                let y = &mut x[0..2];
                y[0] = 9;
            }
            let y = &x[0..2];
            V::List(vec![ints(&x), ints(y)])
        }
        "shallow_copy_nested" => {
            let x = vec![vec![1i64], vec![2]];
            let mut y = x.clone();
            y[0][0] = 9;
            V::List(x.iter().map(|row| ints(row)).collect())
        }
        "append_alias" => {
            let x = vec![0i64, 0, 0];
            let mut y = x[..1].to_vec();
            y.push(7);
            V::List(vec![ints(&x), ints(&y)])
        }
        "loop_closures" => {
            let fs: Vec<Box<dyn Fn() -> i64>> = (0..3i64)
                .map(|i| Box::new(move || i) as Box<dyn Fn() -> i64>)
                .collect();
            V::List(fs.iter().map(|f| V::I(f() as i128)).collect())
        }
        // Not expressible: static typing rejects the program, or the
        // construct aborts the process (panic while unwinding).
        _ => return Err(Unsupported),
    };
    Ok(v)
}

fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            _ => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{:04x}", unit));
                }
            }
        }
    }
    out.push('"');
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn encode(v: &V) -> String {
    let pair = |tag: &str, body: String| format!("[{},{}]", quote(tag), quote(&body));
    match v {
        V::I(x) => pair("int", x.to_string()),
        V::F(x) => {
            let bits = if x.is_nan() {
                0x7ff8_0000_0000_0000
            } else {
                x.to_bits()
            };
            pair("f64", format!("{bits:016x}"))
        }
        V::B(x) => pair("bool", x.to_string()),
        V::S(x) => pair("str", hex(x)),
        V::List(items) => {
            let mut parts = vec![quote("list")];
            parts.extend(items.iter().map(encode));
            format!("[{}]", parts.join(","))
        }
        V::OptionNone => "[\"option-none\"]".to_owned(),
        V::Unit => "[\"unit\"]".to_owned(),
        V::Err(kind) => pair("err", (*kind).to_owned()),
    }
}

fn main() {
    panic::set_hook(Box::new(|_| {}));
    let path = std::env::args().nth(1).expect("case file");
    let text = std::fs::read_to_string(path).expect("readable case file");
    let mut lines = vec![format!(
        "#meta\t{{\"machine\":{},\"runtime\":{},\"word_bits\":{}}}",
        quote(std::env::consts::ARCH),
        quote(option_env!("SCI_RUSTC_VERSION").unwrap_or("rustc-unknown")),
        quote(&usize::BITS.to_string())
    )];
    for line in text.lines().filter(|line| !line.is_empty()) {
        let fields: Vec<&str> = line.split('\t').collect();
        let args: Vec<Arg> = fields[2..].iter().map(|tok| parse_arg(tok)).collect();
        TRACE.with(|trace| trace.borrow_mut().clear());
        let result = panic::catch_unwind(AssertUnwindSafe(|| op(fields[1], &args)));
        let trace: Vec<String> = TRACE.with(|trace| trace.borrow().clone());
        let trace = format!(
            "[{}]",
            trace.iter().map(|x| quote(x)).collect::<Vec<_>>().join(",")
        );
        let body = match result {
            Ok(Ok(v)) => format!(
                "{{\"kind\":\"value\",\"trace\":{trace},\"value\":{}}}",
                encode(&v)
            ),
            Ok(Err(Unsupported)) => format!("{{\"kind\":\"unsupported\",\"trace\":{trace}}}"),
            Err(payload) => {
                let message = if let Some(m) = payload.downcast_ref::<&str>() {
                    (*m).to_owned()
                } else if let Some(m) = payload.downcast_ref::<String>() {
                    m.clone()
                } else {
                    "non-string panic payload".to_owned()
                };
                format!(
                    "{{\"kind\":\"panic\",\"message\":{},\"trace\":{trace}}}",
                    quote(&message)
                )
            }
        };
        lines.push(format!("{}\t{body}", fields[0]));
    }
    println!("{}", lines.join("\n"));
}
