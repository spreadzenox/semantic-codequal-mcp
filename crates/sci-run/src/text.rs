//! Literals and number formatting, per language.
use crate::value::V;
use sci_uast::{Lang, Op};
use std::rc::Rc;

pub fn number(text: &str, float: bool) -> Option<V> {
    let clean: String = text.chars().filter(|c| *c != '_' && *c != '\'').collect::<String>().to_ascii_lowercase();
    let radix = |digits: &str, radix: u32| {
        let end = digits.find(|c: char| !c.is_digit(radix)).unwrap_or(digits.len());
        i128::from_str_radix(&digits[..end], radix).ok().map(V::Int)
    };
    if !float {
        if let Some(d) = clean.strip_prefix("0x") {
            return radix(d, 16);
        }
        if let Some(d) = clean.strip_prefix("0b") {
            return radix(d, 2);
        }
        if let Some(d) = clean.strip_prefix("0o") {
            return radix(d, 8);
        }
    }
    if clean.ends_with('j') || clean.ends_with('i') && !clean.contains("i1") {
        return None;
    }
    let end = clean
        .char_indices()
        .find(|(i, c)| {
            !(c.is_ascii_digit() || *c == '.' || *c == 'e'
                || matches!(c, '+' | '-') && clean[..*i].ends_with('e'))
        })
        .map_or(clean.len(), |(i, _)| i);
    let digits = &clean[..end];
    if !float && digits.bytes().all(|b| b.is_ascii_digit()) {
        return digits.parse().ok().map(V::Int);
    }
    digits.parse().ok().map(V::Float)
}

/// `body` with its escapes read. `raw` keeps them.
fn unescape(body: &str, raw: bool, out: &mut String) {
    if raw || !body.contains('\\') {
        return out.push_str(body);
    }
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let hex = |chars: &mut std::iter::Peekable<std::str::Chars<'_>>, n: usize| {
            let mut v = 0u32;
            for _ in 0..n {
                match chars.peek().and_then(|c| c.to_digit(16)) {
                    Some(d) => v = v * 16 + d,
                    None => break,
                }
                chars.next();
            }
            char::from_u32(v).unwrap_or('\u{fffd}')
        };
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('0') => out.push('\0'),
            Some('a') => out.push('\x07'),
            Some('b') => out.push('\x08'),
            Some('f') => out.push('\x0c'),
            Some('v') => out.push('\x0b'),
            Some('e') => out.push('\x1b'),
            Some('x') => out.push(hex(&mut chars, 2)),
            Some('u') if chars.peek() == Some(&'{') => {
                chars.next();
                out.push(hex(&mut chars, 6));
                chars.next();
            }
            Some('u') => out.push(hex(&mut chars, 4)),
            Some('U') => out.push(hex(&mut chars, 8)),
            Some('\n') => {}
            Some(c @ ('\\' | '\'' | '"' | '`' | '$' | '#' | '/')) => out.push(c),
            Some(c) => {
                out.push('\\');
                out.push(c);
            }
            None => out.push('\\'),
        }
    }
}

/// One quoted piece at the start of `s`: (prefix, body, bytes consumed, quote).
fn quoted(s: &str) -> Option<(&str, &str, usize, char)> {
    let open = s.find(['"', '\'', '`'])?;
    let prefix = &s[..open];
    if prefix.len() > 4 || !prefix.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '$' | '#')) {
        return None;
    }
    let quote = s[open..].chars().next()?;
    let rest = &s[open + 1..];
    let hashes = prefix.matches('#').count();
    let end = if hashes > 0 {
        format!("\"{}", "#".repeat(hashes))
    } else if rest.starts_with([quote]) && rest[1..].starts_with([quote]) {
        quote.to_string().repeat(3)
    } else {
        quote.to_string()
    };
    let skip = if end.len() == 3 && hashes == 0 { 2 } else { 0 };
    let body = &rest[skip..];
    let mut at = 0;
    let raw = prefix.contains(['r', 'R']) && hashes > 0;
    while at < body.len() {
        if body[at..].starts_with(&end) {
            return Some((prefix, &body[..at], open + 1 + skip + at + end.len(), quote));
        }
        let c = body[at..].chars().next()?;
        at += c.len_utf8();
        if c == '\\' && !raw {
            at += body[at..].chars().next().map_or(0, char::len_utf8);
        }
    }
    None
}

fn is_raw(prefix: &str, quote: char, lang: Lang) -> bool {
    prefix.contains(['r', 'R', '@']) || lang == Lang::Go && quote == '`' || matches!(lang, Lang::Ruby) && quote == '\'' || lang == Lang::Swift && prefix.contains('#')
}

/// Text of a string literal, adjacent pieces joined.
pub fn string(text: &str, lang: Lang) -> String {
    let mut out = String::new();
    let mut rest = text.trim();
    let mut any = false;
    while let Some((prefix, body, used, quote)) = quoted(rest) {
        any = true;
        unescape(body, is_raw(prefix, quote, lang), &mut out);
        rest = rest[used..].trim_start_matches(|c: char| c.is_whitespace() || c == '\\');
    }
    if any { out } else { text.to_owned() }
}

pub fn literal(op: Op, text: &str, lang: Lang, char_is_int: bool) -> Option<V> {
    Some(match op {
        Op::Int => number(text, false)?,
        Op::Float => number(text, true)?,
        Op::Bool => V::Bool(text.eq_ignore_ascii_case("true")),
        Op::Null => V::Null,
        Op::Undefined => V::Undef,
        Op::Str => V::Str(string(text, lang).into()),
        Op::Char if char_is_int => V::Int(string(text, lang).chars().next()? as i128),
        Op::Char => V::Str(string(text, lang).into()),
        Op::Bytes => V::Bytes(string(text, lang).chars().map(|c| c as u32 as u8).collect::<Vec<_>>().into()),
        Op::Symbol if lang == Lang::Ruby => V::str(text.trim_start_matches(':').trim_matches('"')),
        _ => return None,
    })
}

/// A piece of an interpolated string.
#[derive(Debug, Clone)]
pub enum Piece {
    Text(Rc<str>),
    /// Hole number, `!r`-like conversion, format specification.
    Hole(usize, Option<char>, Rc<str>),
}

/// Cut a template into text and holes. `holes` are the byte ranges of its
/// parts inside `text`, in order.
pub fn template(text: &str, holes: &[(usize, usize)], lang: Lang) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut buffer = String::new();
    let (mut at, mut next) = (0, 0);
    let python = lang == Lang::Python;
    let (mut close, mut raw, mut format): (String, bool, bool) = (String::new(), false, true);
    let mut run = String::new();
    macro_rules! flush {
        () => {
            unescape(&std::mem::take(&mut run), raw, &mut buffer);
        };
    }
    while at < text.len() {
        let rest = &text[at..];
        if close.is_empty() {
            // Outside a string: find the next opening quote.
            let Some(open) = rest.find(['"', '\'', '`']) else { break };
            let quote = rest[open..].chars().next().unwrap_or('"');
            let prefix = rest[..open].trim();
            raw = is_raw(prefix, quote, lang);
            format = !python || prefix.contains(['f', 'F', 't', 'T']);
            let triple = quote.to_string().repeat(3);
            close = if rest[open..].starts_with(&triple) { triple } else { quote.to_string() };
            at += open + close.len();
            continue;
        }
        if rest.starts_with(&close) {
            flush!();
            at += close.len();
            close.clear();
            continue;
        }
        let c = rest.chars().next().unwrap_or(' ');
        // `\(name)`, `\(price, specifier: "%.2f")`
        if lang == Lang::Swift && !raw && rest.starts_with("\\(") && holes.get(next).is_some_and(|h| h.0 >= at) {
            flush!();
            if !buffer.is_empty() {
                out.push(Piece::Text(std::mem::take(&mut buffer).into()));
            }
            let mut depth = 0;
            at = holes[next].1.max(at + 1);
            let from = at;
            while let Some(c) = text[at..].chars().next() {
                at += c.len_utf8();
                match c {
                    '(' => depth += 1,
                    ')' if depth == 0 => break,
                    ')' => depth -= 1,
                    _ => {}
                }
            }
            let spec = text[from..at].trim_end_matches(')').trim();
            let hole = next;
            while holes.get(next).is_some_and(|h| h.0 < at) {
                next += 1;
            }
            out.push(Piece::Hole(hole, None, spec.into()));
            continue;
        }
        if c == '\\' {
            let two: usize = rest.chars().take(2).map(char::len_utf8).sum();
            run.push_str(&rest[..two]);
            at += two;
            continue;
        }
        let doubled = matches!(lang, Lang::Python | Lang::CSharp) && format && (rest.starts_with("{{") || rest.starts_with("}}"));
        if doubled {
            run.push(c);
            at += 2;
            continue;
        }
        let opens = format
            && next < holes.len()
            && match lang {
                Lang::Python | Lang::CSharp | Lang::Rust => c == '{',
                Lang::JavaScript | Lang::TypeScript => rest.starts_with("${"),
                Lang::Ruby => rest.starts_with("#{"),
                Lang::Kotlin => c == '$',
                _ => c == '{' || c == '$',
            }
            && holes[next].0 >= at
            && holes[next].0 - at <= 3 + rest[1..].len() - rest[1..].trim_start_matches(['{', '$', ' ', '\n', '(']).len();
        if !opens {
            run.push(c);
            at += c.len_utf8();
            continue;
        }
        // `$name` ends where the name does.
        let short = lang == Lang::Kotlin && !rest.starts_with("${");
        flush!();
        if !buffer.is_empty() {
            out.push(Piece::Text(std::mem::take(&mut buffer).into()));
        }
        let hole = next;
        at = holes[next].1.max(at + 1);
        next += 1;
        // The rest of the hole: `)`, `!r`, `:>10`, `=`.
        let (mut conv, mut spec) = (None, String::new());
        let mut depth = 0;
        let mut in_spec = false;
        if !short && (text[at..].trim_start_matches(')').starts_with(['}', '!', ':', ' ', '=', ',']) || lang != Lang::Php) {
            while let Some(c) = text[at..].chars().next() {
                at += c.len_utf8();
                match c {
                    '}' if depth == 0 => break,
                    '}' => depth -= 1,
                    '{' if in_spec => {
                        depth += 1;
                        // A nested hole gives the width: marked, filled by the caller.
                        if next < holes.len() && holes[next].0 >= at {
                            at = holes[next].1;
                            next += 1;
                            spec.push('\u{1}');
                        }
                    }
                    '!' if !in_spec => conv = text[at..].chars().next(),
                    ':' if !in_spec => in_spec = true,
                    c if in_spec => spec.push(c),
                    _ => {}
                }
            }
        }
        out.push(Piece::Hole(hole, conv, spec.into()));
        // Nested holes are evaluated right after their owner.
    }
    if !buffer.is_empty() {
        out.push(Piece::Text(buffer.into()));
    }
    out
}

pub fn float(f: f64, lang: Lang) -> String {
    if f.is_nan() {
        return if lang == Lang::Python { "nan" } else { "NaN" }.into();
    }
    if f.is_infinite() {
        let sign = if f < 0.0 { "-" } else { "" };
        let word = match lang {
            Lang::Python | Lang::Rust | Lang::C | Lang::Cpp => "inf",
            Lang::Php => "INF",
            _ => "Infinity",
        };
        return format!("{sign}{word}");
    }
    if f == f.trunc() && f.abs() < 1e16 {
        return if matches!(lang, Lang::Python | Lang::Ruby) { format!("{f:.1}") } else { format!("{f:.0}") };
    }
    if f.abs() < 1e-4 || f.abs() >= 1e16 {
        // `1.5e-7` as Python and JavaScript write it.
        let s = format!("{f:e}");
        if let Some((m, e)) = s.split_once('e') {
            let (sign, digits) = e.strip_prefix('-').map_or(("+", e), |d| ("-", d));
            return if lang == Lang::Python { format!("{m}e{sign}{digits:0>2}") } else { format!("{m}e{sign}{digits}") };
        }
    }
    format!("{f}")
}

/// `format(value, spec)` of Python, also used for `%` and the common `{:>5}`.
/// `text` is the value already written with no specification.
pub fn padded(v: &V, text: String, spec: &str) -> Option<String> {
    if spec.is_empty() {
        return Some(text);
    }
    let chars: Vec<char> = spec.chars().collect();
    let mut i = 0;
    let is_align = |c: char| matches!(c, '<' | '>' | '^' | '=');
    let (mut fill, mut align) = (' ', None);
    if chars.len() > 1 && is_align(chars[1]) {
        (fill, align) = (chars[0], Some(chars[1]));
        i = 2;
    } else if is_align(chars[0]) {
        align = Some(chars[0]);
        i = 1;
    }
    let mut plus = false;
    if chars.get(i).is_some_and(|c| matches!(c, '+' | '-' | ' ')) {
        plus = chars[i] == '+';
        i += 1;
    }
    let alternate = chars.get(i) == Some(&'#');
    i += alternate as usize;
    if chars.get(i) == Some(&'0') && align.is_none() {
        (fill, align) = ('0', Some('='));
        i += 1;
    }
    let digits = |i: &mut usize| {
        let mut n = None;
        while let Some(d) = chars.get(*i).and_then(|c| c.to_digit(10)) {
            n = Some(n.unwrap_or(0usize).saturating_mul(10).saturating_add(d as usize));
            *i += 1;
        }
        n
    };
    let width = digits(&mut i).unwrap_or(0);
    let comma = chars.get(i).copied().filter(|c| matches!(c, ',' | '_'));
    i += comma.is_some() as usize;
    let mut precision = None;
    if chars.get(i) == Some(&'.') {
        i += 1;
        precision = digits(&mut i);
    }
    let ty = chars.get(i).copied();
    if chars.len() > i + 1 || width > 10_000 || precision.is_some_and(|p| p > 1000) {
        return None;
    }
    let number = match v {
        V::Int(n) => Some(*n as f64),
        V::Bool(b) => Some(*b as u8 as f64),
        V::Float(f) => Some(*f),
        _ => None,
    };
    if comma.is_some() && (number.is_none() || ty == Some('s')) {
        return None;
    }
    let p = precision.unwrap_or(6);
    let mut body = match (ty, v) {
        (Some('d' | 'n') | None, V::Int(_)) => text,
        (Some('d'), V::Bool(b)) => (*b as u8).to_string(),
        (Some('x'), V::Int(n)) => format!("{}{}{n:x}", if *n < 0 { "-" } else { "" }, if alternate { "0x" } else { "" }, n = n.unsigned_abs()),
        (Some('X'), V::Int(n)) => format!("{n:X}"),
        (Some('b'), V::Int(n)) => format!("{n:b}"),
        (Some('o'), V::Int(n)) => format!("{n:o}"),
        (Some('c'), V::Int(n)) => char::from_u32(u32::try_from(*n).ok()?)?.to_string(),
        (Some('f' | 'F'), _) => format!("{:.p$}", number?),
        (Some('%'), _) => format!("{:.p$}%", number? * 100.0),
        (Some('e' | 'E' | 'g' | 'G'), _) => return None,
        (None, V::Float(_)) if precision.is_some() => return None,
        (Some('s') | None, _) => match precision {
            Some(p) => text.chars().take(p).collect(),
            None => text,
        },
        _ => return None,
    };
    if let Some(sep) = comma {
        let sign = body.starts_with('-') as usize;
        let end = body.find('.').unwrap_or(body.len());
        let mut at = end;
        while at > sign + 3 {
            at -= 3;
            body.insert(at, sep);
        }
    }
    if plus && number.is_some_and(|n| n >= 0.0) {
        body.insert(0, '+');
    }
    let gap = width.saturating_sub(body.chars().count());
    let numeric = number.is_some() && ty != Some('s');
    let pad = |n: usize| fill.to_string().repeat(n);
    Some(match align.unwrap_or(if numeric { '>' } else { '<' }) {
        '<' => body + &pad(gap),
        '^' => pad(gap / 2) + &body + &pad(gap - gap / 2),
        '=' if body.starts_with(['-', '+']) => format!("{}{}{}", &body[..1], pad(gap), &body[1..]),
        _ => pad(gap) + &body,
    })
}
