//! Which way a conversion goes. `int_to_bytes` has every word of "convert bytes
//! to integer" and does the opposite.
use crate::terms;
use std::collections::BTreeSet;

/// Words read on each side of `to` in a sentence.
const NEAR: usize = 3;

type Way = (Vec<String>, Vec<String>);

/// From what, to what, for each `a to b` and `b from a`.
fn ways(text: &str) -> Vec<Way> {
    let mut words = Vec::new();
    terms::words(text, |w| words.push(w.to_owned()));
    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let sides = || (words[i.saturating_sub(NEAR)..i].to_vec(), words[i + 1..words.len().min(i + 1 + NEAR)].to_vec());
        match w.as_str() {
            "to" | "into" | "2" => out.push(sides()),
            "from" => {
                let (to, from) = sides();
                out.push((from, to));
            }
            _ => {}
        }
    }
    out
}

/// `int` and `integer`, `byte` and `bytes`.
fn same(a: &[String], b: &[String]) -> bool {
    a.iter().any(|a| b.iter().any(|b| a.len().min(b.len()) > 2 && (a.starts_with(b.as_str()) || b.starts_with(a.as_str()))))
}

/// Whether the function called `name` goes the other way than `asked`.
pub fn opposite(asked: &str, name: &str) -> bool {
    let named = ways(name.rsplit(['.', ':']).next().unwrap_or(name));
    if named.is_empty() {
        return false;
    }
    let asked = ways(asked);
    let any = |f: fn(&Way, &Way) -> bool| asked.iter().any(|a| named.iter().any(|n| f(a, n)));
    any(|a, n| same(&a.0, &n.1) && same(&a.1, &n.0)) && !any(|a, n| same(&a.0, &n.0) && same(&a.1, &n.1))
}

const OPPOSITES: [(&str, &str); 36] = [
    ("add", "remove"), ("add", "delete"), ("add", "sub"), ("insert", "remove"), ("insert", "delete"), ("create", "delete"), ("create", "destroy"), ("set", "get"),
    ("set", "clear"), ("set", "unset"), ("lock", "unlock"), ("open", "close"), ("start", "stop"), ("start", "end"), ("begin", "end"), ("push", "pop"), ("encode", "decode"),
    ("encrypt", "decrypt"), ("compress", "decompress"), ("serialize", "deserialize"), ("marshal", "unmarshal"), ("pack", "unpack"), ("read", "write"), ("load", "save"),
    ("show", "hide"), ("enable", "disable"), ("subscribe", "unsubscribe"), ("register", "unregister"), ("attach", "detach"), ("connect", "disconnect"),
    ("min", "max"), ("left", "right"), ("up", "down"), ("next", "previous"), ("next", "prev"), ("send", "receive"),
];

/// Whether two functions are named after opposite operations: `encode` and
/// `decode`. All the rest of their names is the same.
pub fn inverse(name: &str, other: &str) -> bool {
    let words = |name: &str| {
        let mut out = BTreeSet::new();
        terms::words(name.rsplit(['.', ':']).next().unwrap_or(name), |w| {
            out.insert(w.to_owned());
        });
        out
    };
    let (a, b) = (words(name), words(other));
    let (mut x, mut y) = (a.difference(&b), b.difference(&a));
    match (x.next(), x.next(), y.next(), y.next()) {
        (Some(x), None, Some(y), None) => OPPOSITES.iter().any(|(p, q)| x == p && y == q || x == q && y == p),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{inverse, opposite};

    #[test]
    fn a_conversion_the_other_way_is_seen() {
        for (asked, name) in [
            ("convert bytes to integer", "int_to_bytes"),
            ("convert an integer into bytes", "bytesToInt"),
            ("bytes from an integer", "Codec.int_from_bytes"),
            ("hex to rgb", "rgb2hex"),
            ("a helper to turn bytes into an integer", "int_to_bytes"),
        ] {
            assert!(opposite(asked, name), "{asked} / {name}");
        }
        for (asked, name) in [
            ("convert bytes to integer", "bytes_to_int"),
            ("convert bytes to integer", "int_from_bytes"),
            ("convert bytes to integer", "want_bytes"),
            ("convert path to path", "path_to_path"),
            ("write to a file", "file_to_text"),
            ("to bytes", "int_to_bytes"),
            ("", ""),
        ] {
            assert!(!opposite(asked, name), "{asked} / {name}");
        }
        assert!(inverse("Codec.encodeName", "decodeName") && !inverse("encode_name", "encode_text") && !inverse("add", "add"));
    }
}
