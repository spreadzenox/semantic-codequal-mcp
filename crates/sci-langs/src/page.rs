//! Scripts written inside a page: HTML, Vue and Svelte. The scripts are read by
//! the adapters of JavaScript and TypeScript, where they are: all the rest of the
//! page is replaced by as many spaces, so that no line and no byte moves. The
//! page itself is not read.
use sci_uast::Lang;
use std::borrow::Cow;
use std::ops::Range;

/// What a page whose rest was blanked starts with, by the language of its
/// scripts: read again, it is known for what it is. White space for the grammars.
const MARKS: [(&str, &str); 3] = [("\u{c}\u{b}", "tsx"), ("\u{b}", "js"), ("\u{c}", "ts")];

/// Whether a file of this name is a page.
pub fn is_page(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, e)| matches!(e, "html" | "htm" | "vue" | "svelte"))
}

/// A page of components: it is code whatever it holds.
fn component(path: &str) -> bool {
    path.ends_with(".vue") || path.ends_with(".svelte")
}

/// Whether `content` gives `name` to others, by an `export` of it. An empty
/// name asks whether it gives anything.
fn gives(content: &str, name: &str) -> bool {
    let word = |s: &str| s.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$'))).any(|w| w == name);
    if content.split("export {").skip(1).any(|part| name.is_empty() || word(part.split('}').next().unwrap_or(""))) {
        return true;
    }
    content.lines().any(|l| {
        let rest = l.trim_start().strip_prefix("export").filter(|r| r.chars().next().is_some_and(|c| c.is_whitespace() || c == '{')).map(str::trim_start);
        let Some(rest) = rest else { return false };
        if rest.starts_with("default") {
            return false;
        }
        name.is_empty() || word(rest.split(['(', '=', ';', ':']).next().unwrap_or(rest)) || rest.starts_with('{') && word(rest.split('}').next().unwrap_or(""))
    })
}

/// Whether `name` stays inside this file, so that no other file can import
/// it from here. A page, an Astro file and a component give what their
/// script declares to nobody, except a Svelte module script and, in Vue, a
/// plain script beside a `setup` one, each exporting the name. Other files
/// are not asked here: what they export is the caller's question.
pub fn inside(path: &str, source: &str, name: &str) -> bool {
    let name = name.rsplit(['.', '/', '\\', ':', '#', '>']).next().unwrap_or(name);
    let end = path.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
    match end.as_str() {
        "astro" | "html" | "htm" => true,
        "svelte" => !scripts(source).iter().any(|s| (s.given("module").is_some() || s.given("context").is_some_and(|v| v.eq_ignore_ascii_case("module"))) && gives(&source[s.inside.clone()], name)),
        "vue" => {
            let all = scripts(source);
            let setup = all.iter().any(|s| s.given("setup").is_some());
            !(setup && all.iter().any(|s| s.given("setup").is_none() && gives(&source[s.inside.clone()], name)))
        }
        _ => false,
    }
}

struct Script<'a> {
    /// Where `<script` is, and what it holds.
    at: usize,
    inside: Range<usize>,
    /// Its attributes, their names in small letters.
    given: Vec<(String, &'a str)>,
}

impl Script<'_> {
    fn given(&self, name: &str) -> Option<&str> {
        self.given.iter().find(|(n, _)| n == name).map(|(_, value)| *value)
    }

    /// `js`, `ts` or `tsx`; `None` for data, a template or another language.
    fn kind(&self) -> Option<&'static str> {
        let given = |name| self.given(name).map(str::to_ascii_lowercase);
        let of_type = match given("type").as_deref() {
            None | Some("" | "module" | "text/javascript" | "application/javascript" | "text/ecmascript" | "application/ecmascript" | "text/babel" | "text/jsx") => "js",
            Some("text/typescript" | "application/typescript" | "ts") => "ts",
            Some(_) => return None,
        };
        match given("lang").as_deref() {
            None => Some(of_type),
            Some("ts" | "typescript") => Some("ts"),
            Some("tsx") => Some("tsx"),
            Some("" | "js" | "javascript" | "jsx") => Some("js"),
            Some(_) => None,
        }
    }
}

/// Name and value of each attribute from `at` on, and the end of the tag: `>` may
/// be written in a value.
fn attributes(text: &str, mut at: usize) -> (Vec<(Range<usize>, Range<usize>)>, usize) {
    let bytes = text.as_bytes();
    let skip = |at: usize, stop: &dyn Fn(u8) -> bool| (at..bytes.len()).find(|i| stop(bytes[*i])).unwrap_or(bytes.len());
    let full = |b: u8| !b.is_ascii_whitespace();
    let mut out = Vec::new();
    loop {
        at = skip(at, &|b| full(b) && b != b'/');
        if at >= bytes.len() || bytes[at] == b'>' {
            return (out, at);
        }
        // `{...rest}` and `{name}` of Svelte.
        let end = if bytes[at] == b'{' { closing(text, at) } else { skip(at + 1, &|b| !full(b) || matches!(b, b'=' | b'/' | b'>')) };
        let name = at..end;
        let equal = skip(end, &full);
        if bytes.get(equal) != Some(&b'=') {
            out.push((name, end..end));
            at = end;
            continue;
        }
        let start = skip(equal + 1, &full);
        let value = match bytes.get(start) {
            Some(q @ (b'"' | b'\'')) => start + 1..skip(start + 1, &|b| b == *q),
            Some(b'{') => start..closing(text, start),
            _ => start..skip(start, &|b| !full(b) || b == b'>'),
        };
        at = if matches!(bytes.get(start), Some(b'"' | b'\'')) { (value.end + 1).min(bytes.len()) } else { value.end };
        out.push((name, value));
    }
}

/// After the brace that closes the one at `open`.
fn closing(text: &str, open: usize) -> usize {
    let mut depth = 0;
    let end = text.as_bytes()[open..].iter().position(|b| {
        depth += i32::from(*b == b'{') - i32::from(*b == b'}');
        depth == 0
    });
    end.map_or(text.len(), |i| open + i + 1)
}

fn starts(source: &str, at: usize, word: &str) -> bool {
    source.as_bytes().get(at..at + word.len()).is_some_and(|s| s.eq_ignore_ascii_case(word.as_bytes()))
}

/// What is written between tags, a tag at a time: `each` gets where one starts,
/// and says where to go on.
fn tags(source: &str, mut each: impl FnMut(usize) -> usize) {
    let mut at = 0;
    while let Some(found) = source[at..].find('<') {
        at += found;
        at = match starts(source, at, "<!--") {
            true => source[at + 4..].find("-->").map_or(source.len(), |i| at + 4 + i + 3),
            false => each(at).max(at + 1),
        };
    }
}

fn scripts(source: &str) -> Vec<Script<'_>> {
    let mut out = Vec::new();
    tags(source, |at| {
        let named = starts(source, at, "<script") && source.as_bytes().get(at + 7).is_some_and(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/'));
        if !named {
            return at + 1;
        }
        let (given, open) = attributes(source, at + 7);
        let start = (open + 1).min(source.len());
        let end = (start..source.len()).find(|i| starts(source, *i, "</script"));
        // Not closed: the page is cut, or this is no page.
        let Some(end) = end else { return source.len() };
        let given = given.into_iter().map(|(name, value)| (source[name].to_ascii_lowercase(), &source[value])).collect();
        out.push(Script { at, inside: start..end, given });
        end + 2
    });
    out.retain(|s| s.kind().is_some() && s.given("src").is_none() && !source[s.inside.clone()].trim().is_empty());
    out
}

/// The mark at the start of a page already blanked.
fn marked(source: &str) -> Option<&'static str> {
    let start = source.trim_start_matches(['\n', '\r', ' ']);
    MARKS.iter().find(|(mark, _)| start.starts_with(mark)).map(|(_, kind)| *kind)
}

/// `js`, `ts` or `tsx`: how the scripts of this page are read, all of them alike.
/// `None` for a page without any, unless its template calls some.
pub fn kind(path: &str, source: &str) -> Option<&'static str> {
    // Asked for the name alone.
    if source.is_empty() {
        return Some("js");
    }
    let kinds: Vec<_> = marked(source).map_or_else(|| scripts(source).iter().filter_map(Script::kind).collect(), |k| vec![k]);
    let most = ["tsx", "ts", "js"].into_iter().find(|k| kinds.contains(k));
    most.or_else(|| (component(path) || !expressions(path, source).trim().is_empty()).then_some("js"))
}

pub fn lang(path: &str, source: &str) -> Option<Lang> {
    kind(path, source).map(|k| if k == "js" { Lang::JavaScript } else { Lang::TypeScript })
}

/// `source` with spaces for all that is not in `kept`, but the ends of lines.
fn blank(source: &str, kept: &[Range<usize>]) -> Vec<u8> {
    let mut out: Vec<u8> = source.bytes().map(|b| if matches!(b, b'\n' | b'\r') { b } else { b' ' }).collect();
    for range in kept {
        out[range.clone()].copy_from_slice(&source.as_bytes()[range.clone()]);
    }
    out
}

/// What the readers of code are given of a file: itself, or the scripts of a
/// page at their places. Of what it answers, the same.
pub fn code<'a>(path: &str, source: &'a str) -> Cow<'a, str> {
    if crate::is_module(path) {
        return modules(source).into();
    }
    if !is_page(path) || marked(source).is_some() {
        return source.into();
    }
    let found = scripts(source);
    let inside: Vec<_> = found.iter().map(|s| s.inside.clone()).collect();
    let mut out = blank(source, &inside);
    // Each script ends where it ends: `f()` and `(g)()` in two of them are no call of a call.
    for script in &found[..found.len().saturating_sub(1)] {
        out[script.inside.end] = b';';
    }
    if !component(path) {
        inside.iter().for_each(|script| filled(&mut out[script.clone()]));
    }
    // A tag is there to hold it.
    let kind = kind(path, source);
    let mark = MARKS.iter().find(|m| Some(m.1) == kind).map_or("", |m| m.0);
    let at = found.first().map(|s| s.at).or_else(|| source.find('<'));
    if let Some(place) = at.and_then(|at| out.get_mut(at..at + mark.len())) {
        place.copy_from_slice(mark.as_bytes());
    }
    String::from_utf8(out).unwrap_or_default().into()
}

/// What a server writes in a script before it is sent: `{{ total }}` and `<%= total %>`
/// stand for a value and become a name, `{% if … %}` and `<% … %>` for nothing.
/// Inside a string they are text.
fn filled(code: &mut [u8]) {
    let find = |code: &[u8], from: usize, word: &[u8]| code[from..].windows(2).position(|w| w == word).map(|i| from + i);
    let mut at = 0;
    while at + 2 < code.len() {
        let close: &[u8] = match &code[at..at + 2] {
            b"{{" => b"}}",
            b"{%" => b"%}",
            b"<%" => b"%>",
            _ => {
                at += 1;
                continue;
            }
        };
        let value = close == b"}}" || code[at + 2] == b'=';
        let before = code[..at].iter().rev().find(|b| !matches!(b, b' ' | b'\t')).copied().unwrap_or(b'\n');
        let end = find(code, at + 2, close).map(|end| end + 2).filter(|end| !value || !code[at..*end].contains(&b'\n'));
        // Not `style={{ … }}`, nor a block that opens another.
        let stands = !value || matches!(before, b'=' | b'(' | b'[' | b',' | b':' | b'?' | b'+' | b'\n') && !code[..at].ends_with(b"=");
        let Some(end) = end.filter(|_| stands) else {
            at += 2;
            continue;
        };
        code[at..end].iter_mut().filter(|b| !matches!(b, b'\n' | b'\r')).for_each(|b| *b = if value { b'_' } else { b' ' });
        at = end;
    }
}

/// A draft meant for a page may be the code alone.
pub fn draft<'a>(path: &str, code: &'a str) -> Cow<'a, str> {
    match is_page(path) && marked(code).is_none() && scripts(code).is_empty() {
        true => format!("\u{c}{code}").into(),
        false => code.into(),
    }
}

/// Spaces for the words of a C++ module declaration, which the grammar does
/// not know: `export module x;`, `module;`, `import x;`, `export import x;`
/// up to their `;`, and `export` before a declaration or `{`. Same lengths
/// and lines, so every place keeps its line and column; what follows an
/// `export` is read as an ordinary declaration, which is not private.
fn modules(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = bytes.to_vec();
    let word = |from: usize| -> Option<(usize, usize)> {
        let mut to = from;
        while to < bytes.len() && (bytes[to].is_ascii_alphanumeric() || bytes[to] == b'_') {
            to += 1;
        }
        (to > from && (bytes[from].is_ascii_alphabetic() || bytes[from] == b'_')).then_some((from, to))
    };
    let skip = |mut i: usize| {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        i
    };
    let before = |at: usize| {
        let mut i = at;
        while i > 0 && bytes[i - 1].is_ascii_whitespace() {
            i -= 1;
        }
        (i > 0).then(|| bytes[i - 1])
    };
    // The `;` ending a directive from `from`, when only a name stands before it.
    let ending = |from: usize| {
        let mut i = from;
        while i < bytes.len() {
            match bytes[i] {
                b';' => return Some(i),
                b' ' | b'\t' | b'\r' | b'\n' => i += 1,
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.' | b':' => i += 1,
                _ => return None,
            }
        }
        None
    };
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                    } else if bytes[i] == quote {
                        i += 1;
                        break;
                    } else if bytes[i] == b'\n' {
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i = source[i..].find('\n').map_or(bytes.len(), |n| i + n);
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = source[i + 2..].find("*/").map_or(bytes.len(), |n| i + 2 + n + 2);
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let Some((start, end)) = word(i) else { i += 1; continue };
                let said = &source[start..end];
                let top = matches!(before(start), None | Some(b';' | b'{' | b'}'));
                let mut stop = start;
                if said == "export" {
                    stop = end;
                    if let Some((next, next_end)) = word(skip(end)) {
                        let after = &source[next..next_end];
                        if matches!(after, "module" | "import") {
                            stop = ending(next_end).unwrap_or(end);
                        }
                    }
                } else if top && said == "import" && word(skip(end)).is_some() {
                    stop = ending(end).unwrap_or(end);
                } else if top && said == "module" {
                    let at = skip(end);
                    if bytes.get(at) == Some(&b';') || word(at).is_some() {
                        stop = ending(end).unwrap_or(end);
                    }
                }
                for slot in &mut out[start..stop] {
                    if !matches!(*slot, b'\n' | b'\r') {
                        *slot = b' ';
                    }
                }
                i = stop.max(end);
            }
            _ => i += 1,
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

/// The expressions of a page outside its scripts, at their places, the rest
/// blank: what `onclick="save()"`, `@click="save"`, `:rows="sorted(all)"` and `{total(x)}`
/// use. Not read as code: whoever says that nobody uses a name looks here too.
pub fn expressions(path: &str, source: &str) -> String {
    if !is_page(path) || marked(source).is_some() {
        return String::new();
    }
    let braces = component(path);
    let inside = |from: usize, to: usize, kept: &mut Vec<Range<usize>>| {
        let mut at = from;
        while let Some(open) = source.get(at..to).filter(|_| braces).and_then(|t| t.find('{')).map(|i| at + i) {
            at = closing(source, open).min(to);
            kept.push(open..at);
        }
    };
    let runs = |name: &str| {
        let of_page = name.len() > 4 && starts(name, 0, "on") && name[2..].bytes().all(|b| b.is_ascii_alphabetic());
        of_page || braces && (name.starts_with(['@', '#']) || name.starts_with("v-") || name.contains(':'))
    };
    let (mut kept, mut last) = (Vec::new(), 0);
    tags(source, |at| {
        let Some(name) = source.as_bytes().get(at + 1).filter(|b| b.is_ascii_alphabetic() || **b == b'/') else { return at + 1 };
        inside(last, at, &mut kept);
        let first = source[at..].find(|c: char| c.is_ascii_whitespace() || c == '>').map_or(source.len(), |i| at + i);
        let (given, end) = attributes(source, first);
        for (name, value) in given.into_iter().filter(|_| *name != b'/') {
            match runs(&source[name.clone()]) {
                true => kept.push(value),
                false => [name, value].into_iter().for_each(|part| inside(part.start, part.end, &mut kept)),
            }
        }
        let held = ["<script", "<style"].iter().find(|t| starts(source, at, t));
        let after = held.and_then(|t| (end..source.len()).find(|i| starts(source, *i, "</") && starts(source, *i + 2, &t[1..])));
        last = after.unwrap_or(end + 1).min(source.len());
        last
    });
    inside(last, source.len(), &mut kept);
    String::from_utf8(blank(source, &kept)).unwrap_or_default()
}

/// The language whose helpers a template of this path calls: Ruby for
/// `.erb`, `.haml` and `.slim`, JavaScript for `.ejs`, PHP for Blade.
/// Jinja templates are not read this way.
pub fn template_lang(path: &str) -> Option<Lang> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".blade.php") {
        Some(Lang::Php)
    } else if lower.ends_with(".ejs") {
        Some(Lang::JavaScript)
    } else if [".erb", ".haml", ".slim"].iter().any(|ext| lower.ends_with(ext)) {
        Some(Lang::Ruby)
    } else {
        None
    }
}

/// Calls of `name` inside the tags of a template, by their byte: `name(` in
/// any of them and, in the Ruby ones, `name` followed by an argument or
/// alone in its tag. The class around is not read, so these are unsure.
pub fn template_calls(path: &str, source: &str, name: &str) -> Vec<usize> {
    let Some(lang) = template_lang(path) else { return Vec::new() };
    let ruby = lang == Lang::Ruby;
    let mut out = Vec::new();
    let scan = |content: &str, base: usize, out: &mut Vec<usize>| {
        if ruby && content.trim().trim_end_matches(['!', '?']) == name {
            out.push(base + content.find(name).unwrap_or(0));
            return;
        }
        for (at, _) in content.match_indices(name) {
            if at > 0 && (content.as_bytes()[at - 1].is_ascii_alphanumeric() || matches!(content.as_bytes()[at - 1], b'_' | b'$')) {
                continue;
            }
            let rest = &content[at + name.len()..];
            let rest = rest.strip_prefix(['!', '?']).unwrap_or(rest);
            let given = rest.trim_start_matches([' ', '\t']);
            let is_call = given.starts_with('(')
                || ruby
                    && matches!(rest.as_bytes().first(), Some(b' ' | b'\t'))
                    && given.chars().next().is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '@' | ':' | '"' | '\'' | '`' | '(' | '[' | '{' | '-'));
            if is_call {
                out.push(base + at);
            }
        }
    };
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".blade.php") {
        let mut at = 0;
        while let Some(open) = source[at..].find("{{").map(|i| at + i) {
            if source[open..].starts_with("{{--") {
                at = source[open + 4..].find("--}}").map_or(source.len(), |i| open + 4 + i + 4);
                continue;
            }
            let Some(close) = source[open + 2..].find("}}") else { break };
            scan(&source[open + 2..open + 2 + close], open + 2, &mut out);
            at = open + 2 + close + 2;
        }
    } else if lower.ends_with(".haml") || lower.ends_with(".slim") {
        let mut at = 0;
        for line in source.split_inclusive('\n') {
            let text = line.trim_end_matches(['\n', '\r']);
            let lead = text.len() - text.trim_start().len();
            let rest = &text[lead..];
            let content = rest.strip_prefix("!=").or_else(|| rest.strip_prefix('=')).or_else(|| rest.strip_prefix('-'));
            // `%p= code`: the code after the element's `=`.
            let content = content.or_else(|| {
                let head = rest.find(char::is_whitespace).map_or(rest, |i| &rest[..i]);
                head.strip_prefix('%').and_then(|_| head.find('=').map(|i| &rest[i + 1..]))
            });
            if let Some(content) = content.filter(|c| !c.starts_with('=') && !c.starts_with('-')) {
                scan(content, at + lead + (text[lead..].len() - content.len()), &mut out);
            }
            at += line.len();
        }
    } else {
        let mut at = 0;
        while let Some(open) = source[at..].find("<%").map(|i| at + i) {
            let mut start = open + 2;
            if source[open..].starts_with("<%%") || source[open..].starts_with("<%#") {
                at = source[start..].find("%>").map_or(source.len(), |i| start + i + 2);
                continue;
            }
            if matches!(source.as_bytes().get(start), Some(b'=' | b'-' | b'_')) {
                start += 1;
            }
            let Some(close) = source[start..].find("%>") else { break };
            scan(&source[start..start + close], start, &mut out);
            at = start + close + 2;
        }
    }
    out
}
