//! Enough of SQL to see that two queries ask the same.
use crate::facts::{Item, Shape};
use crate::plain::flat;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sql {
    pub verb: String,
    /// The query in words, constants as written and holes as `?`.
    pub words: Vec<String>,
    pub tables: BTreeSet<String>,
    /// What each condition says.
    pub conditions: BTreeSet<String>,
    /// What is asked for or written.
    pub columns: Vec<String>,
    /// `(column, constant)` of the conditions.
    pub compared: Vec<(String, String)>,
}

/// Constants a statement writes together: a list of values, the columns of a table.
#[derive(Clone, Debug)]
pub struct List {
    pub name: String,
    /// Bytes from the start of the statement.
    pub at: usize,
    pub shape: Shape,
    pub items: Vec<Item>,
}

const STARTS: &[&str] = &["select ", "insert ", "update ", "delete from ", "with ", "create table ", "create type ", "alter table ", "replace into "];

/// Whether a text is a query, by its first words and by what must follow them.
pub fn is(text: &str) -> bool {
    let head = flat(&text.chars().take(4000).collect::<String>()).to_lowercase();
    let head = head.trim_start_matches(['(', ' ']);
    let Some(start) = STARTS.iter().find(|s| head.starts_with(**s)) else { return false };
    match *start {
        // `select an option from the list` has no capitals and no sign.
        "select " => head.contains(" from ") && (text.contains("SELECT") || head.contains([',', '*', '=', '('])),
        "insert " => head.contains(" into ") && head.contains('('),
        "update " => head.contains(" set ") && head.contains('='),
        "with " => head.contains(" as (") && head.contains("select "),
        "create table " | "create type " => head.contains('('),
        _ => head.len() > start.len(),
    }
}

/// The statements of a script, each with its place in it.
pub fn statements(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let (mut from, mut quoted, mut comment) = (0, false, false);
    let bytes = text.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        match b {
            b'\n' => comment = false,
            _ if comment => {}
            b'-' if !quoted && bytes.get(i + 1) == Some(&b'-') => comment = true,
            b'\'' => quoted = !quoted,
            b';' if !quoted => {
                out.push((from, &text[from..i]));
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push((from, &text[from..]));
    out.retain(|(_, s)| !s.trim().is_empty());
    for (at, s) in &mut out {
        // The comments before a statement are not its place.
        loop {
            let trimmed = s.trim_start();
            *at += s.len() - trimmed.len();
            *s = trimmed;
            let Some(end) = s.starts_with("--").then(|| s.find('\n')).flatten() else { break };
            *at += end;
            *s = &s[end..];
        }
    }
    out
}

struct Word {
    text: String,
    at: usize,
}

fn cut(text: &str) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let c = rest.chars().next().expect("not at the end");
        let take = |more: fn(char) -> bool| rest.find(|c| !more(c)).unwrap_or(rest.len());
        let mut push = |text: String| out.push(Word { text, at });
        if c.is_whitespace() {
            at += c.len_utf8();
        } else if rest.starts_with("--") {
            at += rest.find('\n').unwrap_or(rest.len());
        } else if c == '\'' {
            let end = rest[1..].find('\'').map_or(rest.len(), |e| e + 2);
            push(rest[..end].to_owned());
            at += end;
        } else if c == '?' {
            push("?".into());
            at += 1;
        } else if c == '{' {
            // `{}`, `{name:Type}` and `{{name}}` are filled in.
            push("?".into());
            let two = rest.starts_with("{{");
            let end = rest.find(if two { "}}" } else { "}" });
            at += end.map_or(rest.len(), |e| e + 1 + usize::from(two));
        } else if matches!(c, ':' | '$' | '@' | '%') && rest[1..].starts_with(|c: char| c.is_alphanumeric() || c == '(' || c == '_') {
            push("?".into());
            at += 1 + rest[1..].find(|c: char| !(c.is_alphanumeric() || "_().".contains(c))).unwrap_or(rest.len() - 1);
        } else if c.is_alphanumeric() || c == '_' {
            let end = take(|c| c.is_alphanumeric() || c == '_' || c == '.');
            push(rest[..end].to_lowercase());
            at += end;
        } else if matches!(c, '"' | '`' | '[') {
            at += 1;
        } else if c == ']' {
            at += 1;
        } else {
            let end = take(|c| "<>=!|&".contains(c)).max(c.len_utf8());
            let sign = &rest[..end];
            push(if sign == "!=" { "<>".into() } else { sign.to_owned() });
            at += end;
        }
    }
    out
}

const ENDS: &[&str] = &["group", "order", "limit", "having", "returning", "union", "window", "offset", "on", "except", "intersect", "for"];

/// A column without the name of its table.
fn column(word: &str) -> &str {
    word.rsplit('.').next().unwrap_or(word)
}

fn constant(word: &str) -> Option<String> {
    if let Some(inner) = word.strip_prefix('\'') {
        return Some(inner.trim_end_matches('\'').to_owned());
    }
    word.parse::<f64>().is_ok().then(|| word.to_owned())
}

pub fn read(text: &str) -> (Sql, Vec<List>) {
    let words = cut(text);
    let word = |i: usize| words.get(i).map_or("", |w| w.text.as_str());
    let mut sql = Sql { verb: word(0).to_owned(), ..Sql::default() };
    let mut lists = Vec::new();
    if sql.verb == "create" && word(1) == "table" {
        lists.extend(columns_of(text, &words));
    }
    let mut condition: Option<(Vec<&str>, i32)> = None;
    let mut depth = 0;
    let mut asked = false;
    for (i, w) in words.iter().enumerate() {
        let here = w.text.as_str();
        match here {
            "(" => depth += 1,
            ")" => depth -= 1,
            "from" | "join" | "into" | "update" | "table" if word(i + 1) != "(" && !word(i + 1).is_empty() => {
                let name = if word(i + 1) == "if" { word(i + 4) } else { word(i + 1) };
                if name != "set" {
                    sql.tables.insert(column(name).to_owned());
                }
            }
            _ => {}
        }
        // The columns asked for, at the level of the first `select`.
        if here == "select" && sql.columns.is_empty() && !asked {
            asked = true;
        } else if here == "from" {
            asked = false;
        } else if asked && here.starts_with(|c: char| c.is_alphabetic()) && !matches!(here, "distinct" | "as" | "case" | "when" | "then" | "else" | "end") {
            sql.columns.push(column(here).to_owned());
        }
        if sql.verb == "update" && word(i + 1) == "=" && condition.is_none() {
            sql.columns.push(column(here).to_owned());
        }
        if here == "in" && word(i + 1) == "(" {
            let items: Vec<Item> = words[i + 2..].iter().take_while(|w| w.text != ")").filter_map(|w| constant(&w.text)).map(|key| Item { key, value: None }).collect();
            let before = if word(i.wrapping_sub(1)) == "not" { i.wrapping_sub(2) } else { i.wrapping_sub(1) };
            if items.len() > 1 {
                lists.push(List { name: column(word(before)).to_owned(), at: w.at, shape: Shape::Set, items });
            }
        }
        if matches!(here, "=" | "<" | ">" | "<=" | ">=" | "<>") {
            let (left, right) = (word(i.wrapping_sub(1)), word(i + 1));
            if let (Some(value), true) = (constant(right), left.starts_with(|c: char| c.is_alphabetic())) {
                if condition.is_some() {
                    sql.compared.push((column(left).to_owned(), value));
                }
            }
        }
        let ends = condition.as_ref().is_some_and(|(_, from)| depth < *from || depth == *from && ENDS.contains(&here));
        let next = matches!(here, "and" | "or") && word(i.saturating_sub(2)) != "between";
        if ends || next || here == "where" {
            if let Some((said, _)) = &mut condition {
                keep(&mut sql.conditions, said);
            }
            if ends {
                condition = None;
            }
            if here == "where" {
                condition = Some((Vec::new(), depth));
            }
        } else if let Some((said, _)) = &mut condition {
            said.push(here);
        }
    }
    if let Some((mut said, _)) = condition {
        keep(&mut sql.conditions, &mut said);
    }
    sql.words = words.into_iter().map(|w| w.text).collect();
    (sql, lists)
}

fn keep(into: &mut BTreeSet<String>, said: &mut Vec<&str>) {
    let open = said.iter().filter(|w| **w == "(").count();
    let shut = said.iter().filter(|w| **w == ")").count();
    // The parentheses around several conditions belong to none of them.
    let from = if open > shut { said.iter().take_while(|w| **w == "(").count().min(open - shut) } else { 0 };
    let to = said.len() - if shut > open { said.iter().rev().take_while(|w| **w == ")").count().min(shut - open) } else { 0 };
    let text = said[from..to.max(from)].iter().map(|w| column(w)).collect::<Vec<_>>().join(" ");
    if !text.is_empty() {
        into.insert(text);
    }
    said.clear();
}

/// The columns of `create table`, each with its declaration.
fn columns_of(text: &str, words: &[Word]) -> Option<List> {
    let open = words.iter().position(|w| w.text == "(")?;
    let name = column(&words[open.checked_sub(1)?].text).to_owned();
    let start = words[open].at + 1;
    let (mut depth, mut from, mut parts) = (0, start, Vec::new());
    let (mut quoted, mut comment) = (false, false);
    for (i, c) in text[start..].char_indices().map(|(i, c)| (start + i, c)) {
        match c {
            '\n' => comment = false,
            _ if comment => {}
            '\'' => quoted = !quoted,
            _ if quoted => {}
            '-' if text[i..].starts_with("--") => comment = true,
            '(' => depth += 1,
            ',' if depth == 0 => {
                parts.push(&text[from..i]);
                from = i + 1;
            }
            ')' if depth == 0 => {
                parts.push(&text[from..i]);
                break;
            }
            ')' => depth -= 1,
            _ => {}
        }
    }
    let item = |part: &&str| {
        let clean = part.lines().map(|l| l.split("--").next().unwrap_or("")).collect::<Vec<_>>().join(" ");
        let clean = flat(&clean);
        let (key, value) = clean.split_once(' ')?;
        let key = key.trim_matches(['"', '`', '[', ']']);
        let first = key.split('(').next().unwrap_or(key).to_lowercase();
        let rule = ["primary", "unique", "foreign", "check", "constraint", "key", "index", "exclude"].contains(&first.as_str());
        (!rule).then(|| Item { key: key.to_owned(), value: Some(value.to_owned()) })
    };
    Some(List { name, at: words[0].at, shape: Shape::Columns, items: parts.iter().filter_map(item).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_is_told_from_a_sentence() {
        assert!(is("SELECT a FROM t"));
        assert!(is("\n  select count(*) from t where a = 1"));
        assert!(is("CREATE TABLE IF NOT EXISTS t (id TEXT)"));
        assert!(!is("Select a file from the list"));
        assert!(!is("with love"));
        assert!(!is("Update the settings"));
    }

    #[test]
    fn what_a_query_asks() {
        let (sql, lists) = read("SELECT t.id, COUNT(*) FROM tickets t JOIN v ON v.id=t.v WHERE (t.type='GUICHET' AND expiry_at<?) OR t.state IN ('A','B') ORDER BY id LIMIT 20");
        assert_eq!(sql.tables.iter().collect::<Vec<_>>(), ["tickets", "v"]);
        assert_eq!(sql.conditions.iter().collect::<Vec<_>>(), ["expiry_at < ?", "state in ( 'A' , 'B' )", "type = 'GUICHET'"]);
        assert_eq!(sql.columns, ["id", "count"]);
        assert_eq!(sql.compared, [("type".to_owned(), "GUICHET".to_owned())]);
        assert_eq!((lists[0].name.as_str(), lists[0].items.len()), ("state", 2));
        let same = |q: &str| read(q).0.words;
        assert_eq!(same("select a from t where b = :b"), same("SELECT a\nFROM t WHERE b=%s"));
    }

    #[test]
    fn the_columns_of_a_table() {
        let text = "CREATE TABLE IF NOT EXISTS a (\n id TEXT PRIMARY KEY, n REAL NOT NULL DEFAULT 1.0, -- why, so\n c TEXT CHECK (c IN ('x','y')),\n UNIQUE(id, n))";
        let (sql, lists) = read(text);
        let keys: Vec<&str> = lists[0].items.iter().map(|i| i.key.as_str()).collect();
        assert_eq!((lists[0].name.as_str(), keys), ("a", vec!["id", "n", "c"]));
        assert_eq!(lists[0].items[1].value.as_deref(), Some("REAL NOT NULL DEFAULT 1.0"));
        assert!(sql.tables.contains("a"));
        assert_eq!(statements("-- one; two\nselect 1; select ';'").len(), 2);
    }
}
