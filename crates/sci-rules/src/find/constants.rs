//! One pattern, address, path or limit, written in several files.
use crate::facts::Text;
use crate::plain::{self, folded};
use crate::project::{apart, chance, Found, Project, Spot, What};
use crate::read::NAMED;
use crate::weight;
use std::collections::BTreeMap;

struct One<'a> {
    text: &'a str,
    kind: Text,
    spot: Spot,
    named: bool,
    /// The value at this place is a list, not the text itself.
    list: bool,
    /// A case of an enumeration: never told with a plain constant.
    enum_case: bool,
    /// Compared with a name, or one word of a list: the text is not held
    /// by the name it stands with.
    compared: bool,
    listed: bool,
}

pub fn find(project: &Project) -> Vec<Found> {
    let mut all: Vec<One> = Vec::new();
    for (file, f) in project.own() {
        // One that takes the value of another repeats nothing: `Today = DateTime.Now`.
        for n in f.facts.named.iter().filter(|n| !n.value.starts_with(NAMED)) {
            let spot = Spot { file, lines: (n.line, n.line), name: n.name.clone(), shared: n.shared, local: n.local };
            all.push(One { text: &n.value, kind: n.kind, spot, named: true, list: n.list, enum_case: n.enum_case, compared: false, listed: false });
        }
        for s in &f.facts.said {
            // A key names an entry of a table: it is not a value held several times.
            if s.key {
                continue;
            }
            // The text of a constant is already there with its name.
            let same = |o: &&One| o.spot.file == file && o.named && o.text == s.text && o.spot.lines.0 <= s.lines.0 && s.lines.0 <= o.spot.lines.1 + 6;
            if !all.iter().rev().take_while(|o| o.spot.file == file).any(|o| same(&o)) {
                let spot = Spot { file, lines: s.lines, name: s.name.clone(), shared: false, local: s.local };
                all.push(One { text: &s.text, kind: s.kind, spot, named: false, list: false, enum_case: false, compared: s.compared, listed: s.listed });
            }
        }
    }
    let mut out = patterns(project, &all);
    out.extend(addresses(project, &all));
    out.extend(named(project, &all));
    out.extend(retyped(project, &all));
    out.extend(twins(project, &all));
    out
}

fn spots(group: &[&One]) -> Vec<Spot> {
    group.iter().map(|o| o.spot.clone()).collect()
}

/// Whether the places do not all hold the same kind of value: a list is not
/// the text it holds, so one cannot be imported in place of the other.
fn mixed(group: &[&One]) -> bool {
    group.first().is_some_and(|first| group.iter().any(|o| o.list != first.list))
}

/// How much a regular expression says: `\s+` is a word, an address is a rule.
pub fn rule_of(pattern: &str) -> f32 {
    let whole = usize::from(pattern.starts_with('^') && pattern.ends_with('$'));
    let signs = whole + pattern.chars().filter(|c| "[(+*?|{".contains(*c)).count() + ["\\d", "\\w", "\\s", "\\b", "\\S"].iter().map(|c| pattern.matches(c).count()).sum::<usize>();
    let length = pattern.chars().count();
    if signs < 3 {
        return 0.0;
    }
    ((length as f32 - 8.0) / 20.0).clamp(0.0, 1.0) + (signs as f32 / 12.0).min(0.9)
}

/// The pieces of three characters of a pattern, in order.
fn pieces(s: &str) -> Vec<[char; 3]> {
    let chars: Vec<char> = s.chars().collect();
    let mut out: Vec<[char; 3]> = chars.windows(3).map(|w| [w[0], w[1], w[2]]).collect();
    out.sort_unstable();
    out.dedup();
    out
}

fn common(a: &[[char; 3]], b: &[[char; 3]]) -> f32 {
    let both = a.iter().filter(|p| b.binary_search(p).is_ok()).count();
    both as f32 / (a.len() + b.len() - both).max(1) as f32
}

/// Share of the pieces of three characters that two patterns have in common.
pub fn alike(a: &str, b: &str) -> f32 {
    common(&pieces(a), &pieces(b))
}

/// A pattern without what changes nothing to the texts it accepts: the names of
/// its groups, the signs protected for a language.
fn bare(pattern: &str) -> String {
    let unwrapped = plain::wrapped(pattern);
    let pattern = unwrapped.as_deref().unwrap_or(pattern);
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(c) = rest.chars().next() {
        let named = ["(?P<", "(?<"].iter().find_map(|s| rest.strip_prefix(s)).filter(|r| !r.starts_with(['=', '!'])).and_then(|r| r.split_once('>'));
        let (piece, after) = if let Some((_, after)) = named {
            ("(", after)
        } else if let Some(after) = rest.strip_prefix("(?:") {
            ("(", after)
        } else if let Some(after) = rest.strip_prefix("\\A") {
            ("^", after)
        } else if let Some(after) = rest.strip_prefix("\\z").or_else(|| rest.strip_prefix("\\Z")) {
            ("$", after)
        } else if let Some(after) = rest.strip_prefix("[0-9]") {
            ("\\d", after)
        } else if let Some(next) = rest.strip_prefix('\\').and_then(|r| r.chars().next()) {
            let end = 1 + next.len_utf8();
            (if matches!(next, '/' | '"' | '\'' | '-' | ' ' | '_' | '<' | '>' | ':' | '@' | '#' | '=') { &rest[1..end] } else { &rest[..end] }, &rest[end..])
        } else {
            (&rest[..c.len_utf8()], &rest[c.len_utf8()..])
        };
        out.push_str(piece);
        rest = after;
    }
    out
}

/// The words a pattern looks for. Two patterns that look for other words are two
/// rules, however alike: `row_task` and `row_note`.
fn sought(pattern: &str) -> Vec<String> {
    let mut plain = String::new();
    let (mut class, mut escaped) = (false, false);
    for c in bare(pattern).chars() {
        match c {
            _ if escaped => {
                escaped = false;
                plain.push(' ');
            }
            '\\' => escaped = true,
            '[' => class = true,
            ']' => class = false,
            _ if !class => plain.push(if c.is_alphabetic() { c } else { ' ' }),
            _ => {}
        }
    }
    let mut words: Vec<String> = plain.split(' ').filter(|w| w.chars().count() > 2).map(str::to_lowercase).collect();
    words.sort();
    words
}

/// The literal parts of a pattern, joined: what it looks for, letter for
/// letter, outside its classes and signs.
fn literals(pattern: &str) -> String {
    let mut runs: Vec<String> = Vec::new();
    let mut cur = String::new();
    let (mut class, mut escaped) = (false, false);
    for c in bare(pattern).chars() {
        if escaped {
            escaped = false;
            if matches!(c, 'd' | 'D' | 'w' | 'W' | 's' | 'S' | 'b' | 'B' | 'A' | 'z' | 'Z' | 'G') {
                if !cur.is_empty() {
                    runs.push(std::mem::take(&mut cur));
                }
            } else if !class {
                cur.push(c);
            }
            continue;
        }
        match c {
            '\\' => escaped = true,
            '[' if !class => {
                class = true;
                if !cur.is_empty() {
                    runs.push(std::mem::take(&mut cur));
                }
            }
            ']' if class => {
                class = false;
                if !cur.is_empty() {
                    runs.push(std::mem::take(&mut cur));
                }
            }
            _ if class => {}
            '^' | '$' | '(' | ')' | '{' | '}' | '+' | '*' | '?' | '|' | '.' => {
                if !cur.is_empty() {
                    runs.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        runs.push(cur);
    }
    runs.join(" ")
}

/// Whether two literal parts share most of their letters: the longest part
/// one has in the other, over the shorter of the two. No literal on either
/// side shares all; a literal on one side only shares none.
fn literals_share(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return a.is_empty() && b.is_empty();
    }
    let (x, y): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (mut prev, mut over) = (vec![0usize; y.len() + 1], vec![0usize; y.len() + 1]);
    for xi in &x {
        over[0] = 0;
        for (j, yj) in y.iter().enumerate() {
            over[j + 1] = if xi == yj { prev[j] + 1 } else { prev[j + 1].max(over[j]) };
        }
        std::mem::swap(&mut prev, &mut over);
    }
    prev[y.len()] as f32 >= 0.8 * x.len().min(y.len()) as f32
}

/// What is asked of a pattern each time it is compared, worked out once: some
/// projects write thousands of them.
struct Worked {
    bare: String,
    sought: Vec<String>,
    literals: String,
    pieces: Vec<[char; 3]>,
    /// Patterns of one name, or nearly the same, are meant to be one.
    names: Vec<String>,
    files: Vec<usize>,
    long: bool,
    enum_case: bool,
}

impl Worked {
    fn new(text: &str, places: &[&One]) -> Self {
        let mut files: Vec<usize> = places.iter().map(|o| o.spot.file).collect();
        files.sort_unstable();
        files.dedup();
        let names = places.iter().filter(|o| o.named && weight::name(&o.spot.name) >= 0.4).map(|o| folded(&o.spot.name)).collect();
        Self { bare: bare(text), sought: sought(text), literals: literals(text), pieces: pieces(text), names, files, long: text.len() >= 14, enum_case: places.first().is_some_and(|o| o.enum_case) }
    }

    fn near(&self, other: &Self) -> bool {
        if self.enum_case != other.enum_case {
            return false;
        }
        // Two patterns alike in one file are two cases.
        if self.files.len() == 1 && self.files == other.files {
            return false;
        }
        if self.bare == other.bare {
            return true;
        }
        // One looks for a word more than the other: a list that was not completed.
        let (one, two) = (&self.sought, &other.sought);
        let same_words = one == two || !one.is_empty() && !two.is_empty() && (one.iter().all(|w| two.contains(w)) || two.iter().all(|w| one.contains(w)));
        let sizes = (self.pieces.len().min(other.pieces.len()) as f32, self.pieces.len().max(other.pieces.len()) as f32);
        // Of the same shape, but looking for other letters: two rules.
        same_words && literals_share(&self.literals, &other.literals) && (self.names.iter().any(|n| other.names.contains(n)) || self.long && other.long && sizes.0 >= 0.6 * sizes.1 && common(&self.pieces, &other.pieces) >= 0.6)
    }
}

fn patterns(project: &Project, all: &[One]) -> Vec<Found> {
    let mut texts = BTreeMap::<(&str, bool), Vec<&One>>::new();
    for one in all.iter().filter(|o| o.kind == Text::Pattern && rule_of(o.text) > 0.35) {
        texts.entry((one.text, one.enum_case)).or_default().push(one);
    }
    let mut groups: Vec<(Worked, Vec<(&str, bool)>)> = Vec::new();
    for (text, places) in &texts {
        let it = Worked::new(text.0, places);
        match groups.iter_mut().find(|(head, _)| head.near(&it)) {
            Some((_, group)) => group.push(*text),
            None => groups.push((it, vec![*text])),
        }
    }
    let tell = |group: Vec<(&str, bool)>| {
        let members: Vec<&One> = group.iter().flat_map(|t| texts[t].iter().copied()).collect();
        let spots = spots(&members);
        if spots.len() < 2 {
            return None;
        }
        let files = apart(&spots);
        let named = members.iter().filter(|o| o.named).count();
        let mut evidence = group.iter().map(|t| rule_of(t.0)).fold(0.0, f32::max) * if named > 1 { 1.5 } else { 1.0 };
        let mut drift = Vec::new();
        let same = group.iter().all(|t| bare(t.0) == bare(group[0].0));
        if !same {
            // One name for two rules may be right.
            let near = group.iter().skip(1).map(|t| alike(group[0].0, t.0)).fold(0.0, f32::max);
            evidence *= 0.6 + 0.4 * (near / 0.6).min(1.0);
            drift.extend(group.iter().map(|t| {
                let at = &texts[t][0].spot;
                format!("`{}` in {}:{}", plain::short(t.0, 90), project.files[at.file].path, at.lines.0)
            }));
        }
        if files == 1 {
            evidence *= 0.6;
        }
        if !members.iter().any(|o| project.speaks(o.spot.file)) {
            evidence *= 0.7;
        }
        let shares = vec![group.iter().max_by_key(|t| texts[*t].len()).expect("not empty").0.to_string()];
        Some(Found { what: What::Pattern, spots, shares, drift, chance: chance(evidence, 0.9), done_by: None, apart: !same || mixed(&members), topic: String::new(), joined: 1, least: 1.0, way: 0, variants: false, proof: [evidence, group.len() as f32, named as f32, files as f32] })
    };
    groups.into_iter().filter_map(|(_, group)| tell(group)).collect()
}

/// Addresses written by everybody.
fn usual(url: &str) -> bool {
    ["w3.org", "localhost", "127.0.0.1", "0.0.0.0", "example.", "schema.org", "json-schema.org", "://{}", "github.com", "schemas.", "purl.org", "npmjs", "fonts.g"].iter().any(|u| url.contains(u))
}

/// Whether a dotted name is a host, not a file name: `api.acme.io`, not
/// `store.js` nor `.blade.php`.
fn host(text: &str) -> bool {
    if text == "localhost" {
        return true;
    }
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() < 2 || parts.iter().any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')) {
        return false;
    }
    let last = parts[parts.len() - 1].to_lowercase();
    if last.len() < 2 || !last.chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    const TLDS: &[&str] = &[
        "com", "org", "net", "io", "dev", "app", "co", "ai", "xyz", "info", "biz", "edu", "gov", "mil", "me", "tv", "cc", "tech", "online", "site", "store", "life", "live", "world", "today", "agency",
        "company", "systems", "digital", "cloud", "network", "design", "studio", "zone", "guru", "expert", "pro", "name", "asia", "eu", "uk", "us", "de", "fr", "it", "es", "nl", "se", "no", "fi",
        "dk", "au", "nz", "jp", "kr", "cn", "in", "br", "mx", "za", "pl", "be", "at", "ch", "ie", "pt", "gr", "tr", "ru", "internal", "local", "lan", "home", "corp", "example", "test", "invalid",
    ];
    const FILES: &[&str] = &["json", "yaml", "toml", "css", "html", "htm", "xml", "csv", "txt", "php", "java", "swift", "zip", "tar", "pdf", "png", "jpg", "jpeg", "gif", "svg", "sql", "bash", "zsh", "blade", "lock"];
    TLDS.contains(&last.as_str()) || parts.len() >= 3 && last.len() >= 3 && !FILES.contains(&last.as_str())
}

/// Whether the last part of a path carries a file extension.
fn extension(last: &str) -> bool {
    last.rsplit_once('.').is_some_and(|(stem, e)| !stem.is_empty() && (2..=8).contains(&e.len()) && e.chars().all(|c| c.is_ascii_lowercase()))
}

/// Whether a text reads as an address: a URL, a host, or a path with a
/// slash and something on both sides of it. An extension and a package
/// name are texts.
fn address_like(kind: Text, text: &str) -> bool {
    if kind == Text::Url || host(text) {
        return true;
    }
    let parts: Vec<&str> = text.split('/').filter(|p| !p.is_empty()).collect();
    parts.len() >= 2
        && (parts.len() >= 3 || extension(parts[parts.len() - 1]) || matches!(parts[0], "." | "..") || host(parts[0]) || text.starts_with('/'))
}

fn addresses(project: &Project, all: &[One]) -> Vec<Found> {
    let mut texts = BTreeMap::<(Text, &str, bool), Vec<&One>>::new();
    for one in all.iter().filter(|o| matches!(o.kind, Text::Url | Text::Path)) {
        let text = one.text.split(['?', '#']).next().unwrap_or(one.text).trim_end_matches('/');
        if one.kind == Text::Path && one.text.starts_with('/') && !["/etc/", "/var/", "/usr/", "/opt/", "/srv/", "/run/", "/home/", "/tmp/"].iter().any(|r| one.text.starts_with(r)) || usual(text) || one.spot.name == "$schema" || text.contains('*') || one.kind == Text::Url && !text.contains("://") {
            continue;
        }
        texts.entry((one.kind, text, one.enum_case)).or_default().push(one);
    }
    let tell = |((kind, text, _), members): ((Text, &str, bool), Vec<&One>)| {
        let spots = spots(&members);
        let files = apart(&spots);
        let code = members.iter().filter(|o| !project.data(o.spot.file)).count();
        if files < 2 || code < 2 {
            return None;
        }
        let words = plain::words(text).len() as f32;
        let named = members.iter().filter(|o| o.named).count() as f32;
        let evidence = match kind {
            Text::Url => 0.5 + words / 12.0 + 0.2 * named,
            _ => (words / 14.0).min(0.4) + 0.2 * named,
        } * (1.0 + 0.3 * (files.min(6) - 2) as f32);
        let what = if address_like(kind, text) { What::Address } else { What::Text };
        Some(Found { what, spots, shares: vec![text.to_owned()], drift: Vec::new(), chance: chance(evidence, 0.8), done_by: None, apart: mixed(&members), topic: String::new(), joined: 1, least: 1.0, way: 0, variants: false, proof: [evidence, named, words, members.len() as f32] })
    };
    texts.into_iter().filter_map(tell).collect()
}

/// `orders.user_id`: a column of a table, named wherever it is asked for.
fn column(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    parts.len() == 2 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
}

/// A text of this project bound to a name in several places, under names
/// that share a word: a stored key, an event, a message. The same text
/// given straight to a call is told apart, not counted with them.
fn retyped(project: &Project, all: &[One]) -> Vec<Found> {
    let mut texts = BTreeMap::<(&str, bool), Vec<&One>>::new();
    // A file of data is read, or written, by who names its keys.
    let counts = |o: &&One| o.kind == Text::Word && !project.data(o.spot.file) && !weight::usual_variable(o.text) && !weight::styled(o.text) && !column(o.text);
    for one in all.iter().filter(counts) {
        texts.entry((one.text, one.enum_case)).or_default().push(one);
    }
    let tell = |((text, _), members): ((&str, bool), Vec<&One>)| {
        // The name of the project is not a rule of it.
        if project.is_project_name(text) {
            return None;
        }
        // Places that bind the text to a name of their own: a constant, a
        // field, a default, a name that holds it. A text given straight to
        // a call binds to nothing: its holder is the function, `name()`.
        // A text compared with a name, or one word in a list of fields,
        // joins a constant of that same name only.
        let own_names: std::collections::BTreeSet<String> = members.iter().filter(|o| o.named).map(|o| folded(&o.spot.name)).collect();
        let words = plain::words(text).len();
        let held: Vec<&One> = members
            .iter()
            .copied()
            .filter(|o| {
                o.named
                    || (!o.spot.name.is_empty()
                        && !o.spot.name.ends_with("()")
                        && (!o.compared && (!o.listed || words > 1) || own_names.contains(&folded(&o.spot.name))))
            })
            .collect();
        let spots = spots(&held);
        let files = apart(&spots);
        // The entries of two tables are told by the tables: one is a constant at least.
        if held.len() < 2 || files < 2 || !held.iter().any(|o| o.named) {
            return None;
        }
        // Constants of one name are told by `named`.
        let one_name = held.len() == members.len() && held.iter().all(|o| o.named) && held.iter().all(|o| folded(&o.spot.name) == folded(&held[0].spot.name));
        if one_name {
            return None;
        }
        let holders = spots.iter().map(|s| s.file).collect::<std::collections::BTreeSet<_>>().len();
        let long = text.chars().count().min(60) as f32 / 60.0;
        // One plain word may name a folder here and an action there: bound
        // places count together only when their names share a word, or
        // the text is itself several words.
        let says = |o: &One| plain::words(&o.spot.name).into_iter().filter(|w| !weight::common(w)).collect::<Vec<_>>();
        // Or two names of one kind of setting: a URL, a port, a path, a key.
        const KINDS: &[&str] = &["url", "port", "path", "key"];
        let kind = |o: &One| plain::words(&o.spot.name).into_iter().any(|w| KINDS.contains(&w.as_str()));
        let meant = words > 1
            || held.iter().enumerate().any(|(i, a)| {
                held[i + 1..].iter().any(|b| {
                    a.spot.file != b.spot.file
                        && (says(a).iter().any(|w| says(b).contains(w) || text.to_lowercase() == *w) || kind(a) && kind(b))
                })
            });
        if !meant {
            return None;
        }
        let evidence = project.weight(text, files, 2) * (0.5 + long) * if holders > 1 { 1.3 } else { 0.9 } * (1.0 + 0.25 * (files.min(6) - 2) as f32);
        let name = held.iter().find(|o| o.named).map_or_else(|| held[0].spot.name.clone(), |o| o.spot.name.clone());
        let mut said = format!("{name} = {}", plain::short(text, 80));
        let other = members.len() - held.len();
        if other > 0 {
            said += &format!("; the same text stands in {other} other {}", if other == 1 { "place" } else { "places" });
        }
        let shares = vec![said];
        Some(Found { what: What::Constant, spots, shares, drift: Vec::new(), chance: chance(evidence, 0.7), done_by: None, apart: mixed(&held), topic: String::new(), joined: 1, least: 1.0, way: 1, variants: false, proof: [evidence, holders as f32, project.weight(text, files, 2), long] })
    };
    texts.into_iter().filter_map(tell).collect()
}

/// Constants of one name in several files.
fn named(project: &Project, all: &[One]) -> Vec<Found> {
    let mut names = BTreeMap::<(String, bool), Vec<&One>>::new();
    for one in all.iter().filter(|o| o.named && o.kind != Text::Pattern && !matches!(o.text, "0" | "1" | "-1")) {
        names.entry((folded(&one.spot.name), one.enum_case)).or_default().push(one);
    }
    let mut out = Vec::new();
    for members in names.into_values().filter(|m| m.len() > 1) {
        let mut values = BTreeMap::<&str, Vec<&One>>::new();
        members.iter().for_each(|m| values.entry(m.text).or_default().push(m));
        // The value most of them agree on, and the others beside it.
        let (value, same) = values.iter().max_by_key(|(v, m)| (m.len(), std::cmp::Reverse(**v))).expect("not empty");
        // The name of the project is not a rule of it.
        if project.is_project_name(value) {
            continue;
        }
        let agreed = spots(same);
        let files = apart(&agreed);
        if files < 2 {
            continue;
        }
        let name = weight::name(&members[0].spot.name);
        let said = project.weight(value, files, 2).max(if value.len() > 12 && weight::text(value) > 0.1 { 0.6 } else { 0.0 });
        let evidence = name * (0.5 + 0.9 * said) * (1.0 + 0.25 * (files.min(6) - 2) as f32);
        let mut sure = chance(evidence, 0.75);
        let mut drift = Vec::new();
        let mut spots = agreed;
        if values.len() > 1 && name >= 0.75 {
            for (v, m) in values.iter().filter(|(v, _)| *v != value) {
                for one in m {
                    drift.push(format!("`{}` is `{}` in {}:{} and `{}` elsewhere", one.spot.name, plain::short(v, 60), project.files[one.spot.file].path, one.spot.lines.0, plain::short(value, 60)));
                    spots.push(one.spot.clone());
                }
            }
            sure *= 0.9;
        }
        let shares = vec![format!("{} = {}", members[0].spot.name, plain::short(value, 80))];
        out.push(Found { what: What::Constant, spots, shares, drift, chance: sure, done_by: None, apart: mixed(&members), topic: String::new(), joined: 1, least: 1.0, way: 2, variants: false, proof: [evidence, name, said, values.len() as f32] });
    }
    out
}

/// A name held by more files than this is a habit, not a copy.
const HABIT: usize = 8;

/// Files that hold several constants of the same names: `MIN_INTERVAL_MS` in
/// Java and `minIntervalMs` in Swift are little alone, ten of them are one
/// thing written twice.
fn twins(project: &Project, all: &[One]) -> Vec<Found> {
    let mut held = BTreeMap::<usize, BTreeMap<String, &One>>::new();
    let mut names = BTreeMap::<String, Vec<usize>>::new();
    for one in all.iter().filter(|o| o.named && o.kind != Text::Pattern) {
        let name = folded(&one.spot.name);
        if name.len() > 3 && held.entry(one.spot.file).or_default().insert(name.clone(), one).is_none() {
            names.entry(name).or_default().push(one.spot.file);
        }
    }
    let mut both = BTreeMap::<(usize, usize), Vec<&str>>::new();
    for (name, files) in names.iter().filter(|(_, f)| f.len() <= HABIT) {
        for (i, a) in files.iter().enumerate() {
            files[i + 1..].iter().for_each(|b| both.entry((*a, *b)).or_default().push(name));
        }
    }
    let tell = |((a, b), names): ((usize, usize), Vec<&str>)| {
        let (same, other): (Vec<&str>, Vec<&str>) = names.into_iter().partition(|n| held[&a][*n].text == held[&b][*n].text && held[&a][*n].list == held[&b][*n].list && held[&a][*n].enum_case == held[&b][*n].enum_case && !project.is_project_name(held[&a][*n].text));
        if same.len() < 3 || other.len() > same.len() {
            return None;
        }
        let evidence: f32 = same
            .iter()
            .map(|n| {
                let one = held[&a][*n];
                weight::name(&one.spot.name) * (0.4 + 0.6 * project.weight(one.text, 2, same.len()))
            })
            .sum();
        let told = |n: &&str| format!("{} = {}", held[&a][*n].spot.name, plain::short(held[&a][*n].text, 80));
        let parted = |n: &&str| {
            let (one, two) = (held[&a][*n], held[&b][*n]);
            format!("`{}` is `{}` in {}:{} and `{}` in {}:{}", one.spot.name, plain::short(one.text, 60), project.files[a].path, one.spot.lines.0, plain::short(two.text, 60), project.files[b].path, two.spot.lines.0)
        };
        let spots = same.iter().chain(&other).flat_map(|n| [held[&a][*n].spot.clone(), held[&b][*n].spot.clone()]).collect();
        Some(Found { what: What::Constant, spots, shares: same.iter().map(told).collect(), drift: other.iter().map(parted).collect(), chance: chance(evidence, 0.75), done_by: None, apart: false, topic: String::new(), joined: same.len(), least: 1.0, way: 3, variants: false, proof: [evidence, same.len() as f32, other.len() as f32, project.alike(a, b)] })
    };
    both.into_iter().filter_map(tell).collect()
}
