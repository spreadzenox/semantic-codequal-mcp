//! What a literal says, whatever the language it is written in.
use sci_uast::Lang;

/// The text of a string as written, quotes, prefixes and escapes undone; one
/// cut in several pieces is one text. What an expression fills in is `{}`.
pub fn text(written: &str, lang: Lang) -> String {
    let mut out = String::new();
    let mut rest = written;
    let mut first = true;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '\\' || c == '.');
        let Some(at) = rest.find(['"', '\'', '`']).filter(|at| rest[..*at].len() < 4 && rest[..*at].chars().all(|c| c.is_ascii_alphabetic() || "@$#%".contains(c))) else {
            // A word that needs no quotes, a symbol, the body of a here-document.
            if first {
                out.push_str(rest.trim_start_matches(':').trim_end_matches(':'));
            }
            return out;
        };
        first = false;
        let prefix = &rest[..at];
        let hashes = prefix.matches('#').count();
        let quote = rest[at..].chars().next().expect("found above");
        let three = [quote; 3].iter().collect::<String>();
        let open = if rest[at..].starts_with(&three) && lang != Lang::Php { three } else { quote.to_string() };
        let close = format!("{open}{}", "#".repeat(hashes));
        let body = &rest[at + open.len()..];
        let raw = prefix.contains(['r', 'R', '@']) || quote == '`' && lang == Lang::Go || quote == '\'' && matches!(lang, Lang::Ruby | Lang::Php);
        let doubled = prefix.contains('@') && lang == Lang::CSharp;
        let end = end(body, &close, raw && !matches!(lang, Lang::Python | Lang::Ruby | Lang::Php), doubled);
        let holes = match lang {
            Lang::Python if prefix.contains(['f', 'F']) => Some("{"),
            Lang::CSharp if prefix.contains('$') => Some("{"),
            Lang::JavaScript | Lang::TypeScript if quote == '`' => Some("${"),
            Lang::Ruby if quote != '\'' => Some("#{"),
            Lang::Php if quote == '"' => Some("{$"),
            _ => match lang.word() {
                "kotlin" => Some("${"),
                "swift" => Some("\\("),
                _ => None,
            },
        };
        unescaped(&body[..end], raw, holes, &mut out);
        if doubled {
            out = out.replace("\"\"", "\"");
        }
        rest = body.get(end + close.len()..).unwrap_or("");
    }
}

fn end(body: &str, close: &str, raw: bool, doubled: bool) -> usize {
    let mut at = 0;
    while at < body.len() {
        let rest = &body[at..];
        if doubled && rest.starts_with("\"\"") {
            at += 2;
        } else if rest.starts_with(close) {
            return at;
        } else {
            let mut chars = rest.chars();
            let c = chars.next().expect("not at the end");
            at += c.len_utf8();
            if c == '\\' && !raw {
                at += chars.next().map_or(0, char::len_utf8);
            }
        }
    }
    body.len()
}

fn unescaped(body: &str, raw: bool, holes: Option<&str>, out: &mut String) {
    let mut at = 0;
    while at < body.len() {
        let rest = &body[at..];
        if let Some(hole) = holes.filter(|h| rest.starts_with(*h)) {
            if hole == "{" && rest.starts_with("{{") {
                out.push('{');
                at += 2;
                continue;
            }
            let (open, shut) = if hole.ends_with('(') { ('(', ')') } else { ('{', '}') };
            let mut depth = 0;
            let mut end = rest.len();
            for (i, c) in rest.char_indices() {
                depth += i32::from(c == open) - i32::from(c == shut);
                if c == shut && depth == 0 {
                    end = i + 1;
                    break;
                }
            }
            out.push_str("{}");
            at += end;
            continue;
        }
        let c = rest.chars().next().expect("not at the end");
        at += c.len_utf8();
        if c != '\\' || raw {
            out.push(c);
            continue;
        }
        let Some(next) = rest[1..].chars().next() else { return };
        at += next.len_utf8();
        let mut code = |digits: usize| {
            let hex = body.get(at..at + digits)?;
            let c = char::from_u32(u32::from_str_radix(hex, 16).ok()?)?;
            at += digits;
            Some(c)
        };
        match next {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            '\n' => {}
            '"' | '\'' | '`' | '\\' | '$' | '/' => out.push(next),
            'u' => match code(4) {
                Some(c) => out.push(c),
                None => out.push_str("\\u"),
            },
            'x' => match code(2) {
                Some(c) => out.push(c),
                None => out.push_str("\\x"),
            },
            // A regular expression in plain quotes keeps its own.
            c => out.extend(['\\', c]),
        }
    }
}

/// The pattern of a regular expression between slashes, and of one in a string.
pub fn pattern(written: &str) -> &str {
    let inner = |s: &'_ str| s.get(1..s.rfind('/')?).map(str::len);
    let written = written.strip_prefix("%r").unwrap_or(written);
    if written.starts_with('/') {
        if let Some(len) = inner(written) {
            return &written[1..1 + len];
        }
    }
    written
}

/// A number, the same for `1_500`, `1500`, `0x5dc` and `1500.0`.
pub fn number(written: &str) -> String {
    let clean: String = written.chars().filter(|c| *c != '_' && *c != '\'').collect::<String>().to_lowercase();
    if let Some(hex) = clean.strip_prefix("0x") {
        let digits: String = hex.chars().take_while(char::is_ascii_hexdigit).collect();
        return u128::from_str_radix(&digits, 16).map_or(clean.clone(), |n| n.to_string());
    }
    if clean.starts_with("0b") || clean.starts_with("0o") {
        return clean;
    }
    let end = clean.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | 'e'))).unwrap_or(clean.len());
    let (value, unit) = clean.split_at(end);
    // `1e-3` and the suffixes of C, C# and Rust.
    if unit.starts_with(['+', '-']) {
        return clean.parse::<f64>().map_or(clean.clone(), |n| n.to_string());
    }
    value.parse::<f64>().map_or(clean.clone(), |n| n.to_string())
}

/// Letters and digits alone, in lower case: `MAX_BYTES` and `maxBytes` are one name.
pub fn folded(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// A number for a text, the same on every machine.
pub fn number_of(text: &str) -> u32 {
    number_from(text.bytes())
}

/// The same for a text that is not written down.
pub fn number_from(bytes: impl Iterator<Item = u8>) -> u32 {
    bytes.fold(0x811c_9dc5, |h: u32, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// The words of a name: `maxBytesPerFile` has four.
pub fn words(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut before = ' ';
    for c in name.chars() {
        if !c.is_alphanumeric() {
            before = ' ';
            continue;
        }
        if before == ' ' || c.is_uppercase() && before.is_lowercase() {
            out.push(String::new());
        }
        out.last_mut().expect("just pushed").extend(c.to_lowercase());
        before = c;
    }
    out
}

/// Whether an alternation stands at the top level of a pattern.
fn splits(pattern: &str) -> bool {
    let (mut depth, mut class, mut escaped) = (0i32, false, false);
    for c in pattern.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' if !class => class = true,
            ']' if class => class = false,
            '(' if !class => depth += 1,
            ')' if !class => depth -= 1,
            '|' if !class && depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// A pattern a call anchors at both ends, as `^(?:…)$` would say it.
pub fn whole(pattern: &str) -> String {
    let inner = pattern.strip_prefix('^').or(pattern.strip_prefix("\\A")).unwrap_or(pattern);
    let escaped = |s: &str| s.bytes().rev().skip(1).take_while(|b| *b == b'\\').count() % 2 == 1;
    let inner = if let Some(s) = inner.strip_suffix("\\z") {
        s
    } else if inner.ends_with('$') && !escaped(inner) {
        &inner[..inner.len() - 1]
    } else {
        inner
    };
    if splits(inner) {
        format!("^(?:{inner})$")
    } else {
        format!("^{inner}$")
    }
}

/// `^(?:…)$` over the whole pattern, with anchors back: its group says no more than anchors.
pub fn wrapped(pattern: &str) -> Option<String> {
    let inner = pattern.strip_prefix("^(?:")?.strip_suffix(")$")?;
    let (mut depth, mut class, mut escaped) = (0i32, false, false);
    for (at, c) in pattern[1..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '[' if !class => class = true,
            ']' if class => class = false,
            '(' if !class => depth += 1,
            ')' if !class => {
                depth -= 1;
                if depth == 0 {
                    return (at + 1 == pattern.len() - 2 && !splits(inner)).then(|| format!("^{inner}$"));
                }
            }
            _ => {}
        }
    }
    None
}

/// One line, white space made one space each.
pub fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// At most `most` characters of one line, ending at a word when it can.
pub fn short(text: &str, most: usize) -> String {
    sci_uast::cut(&flat(text.strip_prefix(crate::read::NAMED).unwrap_or(text)), most)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_text_in_every_language() {
        assert_eq!(text("'l\\'eau'", Lang::Python), "l'eau");
        assert_eq!(text("\"l'eau\"", Lang::JavaScript), "l'eau");
        assert_eq!(text("'a ' \"b\"\n   'c'", Lang::Python), "a bc");
        assert_eq!(text("f'x={x[\"a\"]} {{y}}'", Lang::Python), "x={} {y}}");
        assert_eq!(text("`a ${b({})} c`", Lang::TypeScript), "a {} c");
        assert_eq!(text("r'^a\\d'", Lang::Python), "^a\\d");
        assert_eq!(text("\"^a\\\\d\"", Lang::Go), "^a\\d");
        assert_eq!(text("`^a\\d`", Lang::Go), "^a\\d");
        assert_eq!(text("r#\"a\"b\"#", Lang::Rust), "a\"b");
        assert_eq!(text("@\"a\"\"b\"", Lang::CSharp), "a\"b");
        assert_eq!(text(":name", Lang::Ruby), "name");
        assert_eq!(text("'''é\n'''", Lang::Python), "é\n");
        assert_eq!(text("'\\u00e9'", Lang::Python), "é");
        assert_eq!(pattern("/^a\\/b$/gi"), "^a\\/b$");
    }

    #[test]
    fn a_pattern_a_call_anchors_is_written_anchored() {
        assert_eq!(whole("(\\d{3,4})-(\\d{3,4})"), "^(\\d{3,4})-(\\d{3,4})$");
        assert_eq!(whole("^a+$"), "^a+$");
        assert_eq!(whole("\\Aa\\z"), "^a$");
        assert_eq!(whole("a|b"), "^(?:a|b)$");
        assert_eq!(wrapped("^(?:a|b)$"), None);
        assert_eq!(wrapped("^(?:\\d+)$").as_deref(), Some("^\\d+$"));
        assert_eq!(wrapped("^(?:a)(b)$"), None);
    }

    #[test]
    fn the_same_number_however_written() {
        for n in ["1500", "1_500", "0x5dc", "1500.0", "1500u32", "1500L", "1.5e3"] {
            assert_eq!(number(n), "1500", "{n}");
        }
        assert_eq!(number("0.25"), "0.25");
    }

    #[test]
    fn a_cut_text_ends_at_a_word() {
        assert_eq!(short("one two three four five six", 12), "one two…");
        assert_eq!(short("abcdefghijklmnop", 8), "abcdefg…");
        assert_eq!(short("one two", 12), "one two");
    }

    #[test]
    fn names_have_words() {
        assert_eq!(words("maxBytesPer_file"), ["max", "bytes", "per", "file"]);
        assert_eq!(folded("MAX_BYTES"), folded("maxBytes"));
    }
}
