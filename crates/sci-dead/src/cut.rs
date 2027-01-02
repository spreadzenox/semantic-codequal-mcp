//! A file without some of its declarations: the lines they stand on, what is
//! written above them for them, the holes they leave, the imports that only
//! they used. What cannot be cut cleanly is refused, with the reason.
use crate::read;
use sci_uast::{Kind, Lang, NodeId, Op, Role, Tree};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

type Range = (usize, usize);

const BOM: char = '\u{feff}';

/// What is left of a file, and the line that each of its lines had before.
#[derive(Default, Serialize, Deserialize)]
pub struct Cut {
    pub text: String,
    pub lines: Vec<u32>,
}

/// Bytes to replace, in order, never two at one place.
type Edits = Vec<(Range, String)>;

fn splice(old: &str, edits: &Edits) -> Cut {
    let mut text = String::with_capacity(old.len());
    // Where each piece kept starts, in the new text and in the old one.
    let mut pieces: Vec<Range> = Vec::new();
    let mut last = 0;
    for ((from, to), new) in edits {
        pieces.push((text.len(), last));
        text += &old[last..*from];
        text += new;
        last = *to;
    }
    pieces.push((text.len(), last));
    text += &old[last..];
    let starts: Vec<usize> = std::iter::once(0).chain(old.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let mut lines = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        // Its last byte tells: the first may be that of a line cut in two.
        let end = at + line.len() - 1;
        let (new, from) = pieces[pieces.partition_point(|p| p.0 <= end) - 1];
        lines.push(starts.partition_point(|s| *s <= from + (end - new).min(old.len())) as u32);
        at += line.len();
    }
    Cut { text, lines }
}

fn line_start(source: &str, at: usize) -> usize {
    source.as_bytes()[..at].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1)
}

/// After the end of the line.
fn line_end(source: &str, at: usize) -> usize {
    source.as_bytes()[at..].iter().position(|b| *b == b'\n').map_or(source.len(), |i| at + i + 1)
}

fn depth(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// Words that may stand before the name of what is declared.
const LEADS: [&str; 36] = [
    "export", "declare", "const", "let", "var", "static", "type", "async", "pub", "final", "private", "protected", "public", "internal", "readonly", "abstract", "inline", "local", "val", "lazy", "open", "fileprivate", "extern", "typedef", "unsafe", "override", "data", "virtual", "new", "required",
    "volatile", "transient", "constexpr", "pub(crate)", "pub(super)", "default",
];

/// Words of a comment that speaks to a tool or of the whole file.
const FOR_ALL: [&str; 24] = [
    "copyright", "license", "spdx", "eslint-disable ", "eslint-disable\n", "ts-nocheck", "frozen_string", "coding:", "coding=", "jshint", "@flow", "@jsx", "+build", "go:build", "@file", "@module", "@packagedocumentation", "clang-format off", "clang-format on", "@formatter", "rubocop:disable", "rubocop:enable", "pylint:", "fmt: o",
];

struct File<'a> {
    source: &'a str,
    /// Tests are what is taken out: their block goes when it is empty.
    test: bool,
    lang: Lang,
    comments: Vec<Range>,
    /// Several lines that a decorator, an attribute or type parameters
    /// take above the declaration they belong to, as the tree reads them.
    marks: Vec<Range>,
}

impl<'a> File<'a> {
    fn line(&self, start: usize) -> &'a str {
        self.source[start..line_end(self.source, start)].trim_end_matches(['\n', '\r'])
    }

    fn blank(&self, start: usize) -> bool {
        self.line(start).trim().is_empty()
    }

    /// The comment that begins this line, or runs over it.
    fn comment(&self, start: usize) -> Option<Range> {
        let first = start + depth(self.line(start));
        self.comments.iter().copied().find(|c| c.0 <= first && first < c.1).filter(|c| self.source[line_start(self.source, c.0)..c.0].trim().is_empty())
    }

    /// The line without the comment that ends it.
    fn bare(&self, start: usize) -> &'a str {
        let end = start + self.line(start).len();
        let from = self.comments.iter().find(|c| (start..end).contains(&c.0) && c.1 + 1 >= end).map_or(end, |c| c.0);
        self.source[start..from].trim()
    }

    /// The last code before this place, and the first after it: comments and empty lines left out.
    fn before(&self, at: usize) -> Option<usize> {
        let mut at = at;
        while at > 0 {
            at = line_start(self.source, at - 1);
            if !self.blank(at) && self.comment(at).is_none() {
                return Some(at);
            }
        }
        None
    }

    fn after(&self, at: usize) -> Option<usize> {
        let mut at = at;
        while at < self.source.len() {
            if !self.blank(at) && self.comment(at).is_none() {
                return Some(at);
            }
            at = line_end(self.source, at);
        }
        None
    }

    /// The whole lines of a declaration.
    fn lines(&self, (from, to): Range) -> Result<Range, String> {
        let source = self.source;
        // `#define A 1` ends after its line.
        let to = from + source[from..to].trim_end().len();
        let start = line_start(source, from);
        let lead = source[start..from].trim();
        // `template <class T>`, `internal const char`, `SHOP_API static int`: its type, or a macro.
        let typed = matches!(self.lang, Lang::C | Lang::Cpp | Lang::CSharp | Lang::Java) && !lead.contains([';', '{', '}', '=', '"']) && !lead.starts_with('#')
            && (lead.starts_with("template") && lead.ends_with('>') || !lead.contains([',', '(', ')']));
        if !typed && !lead.split_whitespace().all(|w| LEADS.contains(&w)) {
            return Err("other code stands on its first line".into());
        }
        let end = line_end(source, to);
        let mut rest = source[to..end].trim();
        rest = rest.strip_prefix(';').unwrap_or(rest).trim_start();
        if self.lang == Lang::Rust {
            rest = rest.strip_prefix(',').unwrap_or(rest).trim_start();
        }
        let noted = self.comments.iter().any(|c| c.0 >= to && c.0 < end && source[to..c.0].trim().trim_start_matches([';', ',']).trim().is_empty() && source[c.1.min(end)..end].trim().is_empty());
        if !rest.is_empty() && !noted {
            return Err("other code stands on its last line".into());
        }
        // `const (`: a group of Go.
        let open = |l: &str| l.ends_with([',', '=', '|', '&', '+']) || l.ends_with('(') && self.lang != Lang::Go;
        if self.before(start).is_some_and(|l| open(self.bare(l))) && self.lang != Lang::Rust {
            return Err("it is a part of a longer statement".into());
        }
        if self.after(end).is_some_and(|l| self.line(l).trim_start().starts_with([',', '.', '?'])) {
            return Err("it is a part of a longer statement".into());
        }
        if matches!(self.lang, Lang::C | Lang::Cpp | Lang::CSharp) && !balanced(&source[start..end]) {
            return Err("a condition of the preprocessor crosses it".into());
        }
        Ok((start, end))
    }

    /// The marks and the comments just above, which speak of it alone.
    fn above(&self, (start, end): Range) -> Result<usize, String> {
        let one = !self.source[start..end].trim_end().contains('\n');
        let followed = end < self.source.len() && !self.blank(end) && self.after(end).is_some_and(|l| depth(self.line(l)) == depth(self.line(start)) && !self.line(l).trim_start().starts_with(['}', ')']));
        let mut top = start;
        while top > 0 {
            let above = line_start(self.source, top - 1);
            let line = self.line(above).trim();
            if line.is_empty() {
                break;
            }
            if let Some((from, to)) = self.comment(above) {
                let from = line_start(self.source, from);
                let text = &self.source[from..to.max(above + self.line(above).len())];
                let doc = ["///", "/**", "//!", "##"].iter().any(|m| text.trim_start().starts_with(m)) || text.contains("-next-line");
                if heads(text) || !doc && one && followed && top == start || self.speaks_for_all(from, top) {
                    break;
                }
                top = from;
                continue;
            }
            let mark = match self.lang {
                Lang::Cpp => line.starts_with("template") && line.ends_with('>') || line.starts_with("[[") && line.ends_with("]]"),
                Lang::C | Lang::Go => false,
                Lang::Rust => line.starts_with("#["),
                Lang::Php => line.starts_with("#[") && line.ends_with(']'),
                Lang::CSharp => line.starts_with('[') && line.ends_with(']'),
                Lang::Ruby => line.starts_with("sig {") || line.starts_with("sig("),
                _ => line.starts_with('@'),
            };
            // `SHOP_API` or `static int` alone on their line begin what follows.
            let begins = matches!(self.lang, Lang::C | Lang::Cpp) && !line.starts_with('#') && !line.ends_with([';', '{', '}', ':', ',', '\\']);
            if mark || begins && line.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | ' ' | '*' | ':' | '<' | '>')) {
                top = above;
                continue;
            }
            if begins {
                return Err("what stands above may be a part of it".into());
            }
            // A closing line is a mark of several lines only when the
            // tree gives it to a decorator, an attribute, an annotation
            // or type parameters of this declaration. The line that
            // ends the statement before it is none of those.
            if line.starts_with([')', ']', '>', '}']) && line.ends_with([')', ']', '>', '}'])
                && self.marks.iter().any(|m| m.0 < above + self.line(above).len() && above < m.1) {
                return Err("a mark of several lines stands above it".into());
            }
            break;
        }
        Ok(top)
    }

    /// The comments that begin the file, when they are not for what follows.
    fn speaks_for_all(&self, from: usize, top: usize) -> bool {
        let text = self.source[from..top].to_lowercase();
        FOR_ALL.iter().any(|w| text.contains(w)) || self.before(from).is_none() && text.starts_with("#!")
    }

    /// `const (` … `)`, `impl Cart {` … `}` with nothing left inside.
    fn hollow(&self, (start, end): Range) -> Option<Range> {
        let (open, close) = (self.before(start)?, self.after(end)?);
        // `mod tests { use super::*; … }`: what it brings is for nobody.
        let mut open = open;
        while self.test && self.lang == Lang::Rust && self.bare(open).starts_with("use ") && self.bare(open).ends_with(';') {
            open = self.before(open)?;
        }
        let first = if self.test { start } else { line_end(self.source, open) };
        // A comment left inside is said to somebody.
        if self.source[first..start].trim() != "" || self.source[end..close].trim() != "" {
            return None;
        }
        let (head, tail) = (self.bare(open), self.bare(close));
        // A `#if` … `#endif` with nothing left between them goes whole.
        let preproc = matches!(self.lang, Lang::C | Lang::Cpp | Lang::CSharp | Lang::Swift) && head.starts_with("#if") && tail.starts_with("#endif") && self.source[line_end(self.source, open)..start].trim().is_empty();
        let empty = match self.lang {
            Lang::Go => matches!(head, "const (" | "var (" | "type (") && tail == ")",
            Lang::Rust if self.test && head.starts_with("mod ") => head.ends_with('{') && tail == "}",
            Lang::Rust => head.starts_with("impl") && head.ends_with('{') && !head.contains(" for ") && !head.contains('}') && tail == "}",
            _ => preproc,
        };
        empty.then(|| (open, line_end(self.source, close)))
    }

    /// With the empty lines that would be one too many.
    fn closed(&self, (mut start, mut end): Range) -> (Range, String) {
        let source = self.source;
        let before = self.before(start).map(|l| (l, self.bare(l)));
        let next = self.after(end);
        // A block of Python is never empty.
        if self.lang == Lang::Python {
            if let Some((l, _)) = before.filter(|(_, b)| b.ends_with(':')) {
                let outer = depth(self.line(l));
                if next.is_none_or(|n| depth(self.line(n)) <= outer) {
                    let inside = self.after(start).map_or("    ", |l| &self.line(l)[..depth(self.line(l))]);
                    return ((start, end), format!("{inside}pass\n"));
                }
            }
        }
        let above = start > 0 && self.blank(line_start(source, start - 1));
        let opens = start == 0 || self.line(line_start(source, start - 1)).trim_end().ends_with(['{', '(', '[', ':']);
        let closes = end >= source.len() || ["}", ")", "]", "end", "#endif", "#else"].iter().any(|c| self.line(end).trim_start().starts_with(c));
        if above || opens {
            while end < source.len() && self.blank(end) {
                end = line_end(source, end);
            }
        }
        if closes || end >= source.len() {
            while start > 0 && self.blank(line_start(source, start - 1)) {
                start = line_start(source, start - 1);
            }
        }
        ((start, end), String::new())
    }
}

/// `// ---- Helpers ----`, `// MARK: Views`
fn heads(text: &str) -> bool {
    let ruled = text.lines().any(|l| ["----", "====", "####", "~~~~", "****", "////", "────", "━━━━", "════"].iter().any(|r| l.contains(r)) && !l.trim_start().starts_with("/**"));
    ruled || text.contains("MARK:") || text.contains("#region")
}

fn balanced(text: &str) -> bool {
    let mut open = 0i32;
    for line in text.lines().filter_map(|l| l.trim_start().strip_prefix('#')).map(str::trim_start) {
        if line.starts_with("if") {
            open += 1;
        } else if line.starts_with("endif") {
            open -= 1;
        } else if line.starts_with("el") && open == 0 {
            return false;
        }
        if open < 0 {
            return false;
        }
    }
    open == 0
}

/// The lines that decorators, attributes, annotations and type
/// parameters take, alone or before the declaration that holds them.
fn marks_of(tree: &Tree) -> Vec<Range> {
    let mut out: Vec<Range> = Vec::new();
    for id in 0..tree.nodes.len() as NodeId {
        let node = tree.node(id);
        if node.kind == Kind::Decorator {
            out.push((node.start as usize, node.end as usize));
        }
        // A `sig(…)` of Ruby stands before its method as a call.
        if tree.lang == Lang::Ruby && node.kind == Kind::Call && (tree.name(id) == "sig" || tree.child(id, Role::Callee).is_some_and(|c| tree.name(c) == "sig")) {
            out.push((node.start as usize, node.end as usize));
        }
        // `template <…>` of C++: its parameters stand before the
        // declaration they belong to, outside its span.
        let from = tree.children(id).map(|c| tree.node(c)).filter(|c| matches!(c.role, Role::Decorator | Role::TypeParam)).map(|c| c.start as usize).min();
        if let Some(from) = from.filter(|from| *from < node.start as usize) {
            out.push((from, node.start as usize));
        }
    }
    out
}

/// A Python string alone right after a module or class assignment
/// documents it, so it goes with the assignment: one blank line at
/// most between them, at the same indent. `lines` is the assignment.
fn after_string(file: &File<'_>, tree: &Tree, part: Range, lines: Range) -> Range {
    if tree.lang != Lang::Python {
        return lines;
    }
    let source = file.source;
    let Some(id) = tree.nodes.iter().position(|n| n.start as usize == part.0 && n.end as usize == part.1 && matches!(n.kind, Kind::Let | Kind::Assign)) else { return lines };
    let id = id as NodeId;
    let parents = tree.parents();
    let parent = parents[id as usize];
    let module_or_class = parent == 0 || (tree.node(parent).kind == Kind::Block && parents[parent as usize] != u32::MAX && tree.node(parents[parent as usize]).kind == Kind::Class);
    if !module_or_class {
        return lines;
    }
    let siblings: Vec<NodeId> = tree.children(parent).collect();
    let Some(next) = siblings.iter().position(|s| *s == id).and_then(|at| siblings.get(at + 1).copied()) else { return lines };
    let node = tree.node(next);
    if node.kind != Kind::Literal || node.op != Op::Str {
        return lines;
    }
    let (from, to) = (node.start as usize, node.end as usize);
    let (first, last) = (line_start(source, from), line_end(source, to));
    if first < lines.1 || !source[first..from].trim().is_empty() || !source[to..last].trim().is_empty() {
        return lines;
    }
    let between = &source[lines.1..first];
    if !between.trim().is_empty() || between.matches('\n').count() > 1 || depth(file.line(first)) != depth(file.line(lines.0)) {
        return lines;
    }
    (lines.0, last)
}

/// The file without what stands at `parts`; `words`: the exports of these lose the word.
/// `drops`: items that leave the lists that offer them again.
pub fn cut(path: &str, old: &str, parts: &[(u32, u32)], words: &[(u32, u32)], drops: &[(u32, u32)], test: bool) -> Result<Cut, String> {
    // The mark that some editors put before the first line is no code of it, and stays.
    if let Some(bare) = old.strip_prefix(BOM) {
        let size = BOM.len_utf8() as u32;
        let back = |spans: &[(u32, u32)]| -> Vec<(u32, u32)> { spans.iter().map(|s| (s.0.saturating_sub(size), s.1.saturating_sub(size))).collect() };
        let mut out = cut(path, bare, &back(parts), &back(words), &back(drops), test)?;
        out.text.insert(0, BOM);
        return Ok(out);
    }
    let tree = sci_langs::read(path, old).ok_or("it is not read as code")?;
    let source = sci_langs::code(path, old);
    if source.len() != old.len() {
        return Err("its code is not at its place".into());
    }
    let file = File { source: &source, test, lang: tree.lang, comments: read::comments(tree.lang, &source), marks: marks_of(&tree) };
    let mut spans: Vec<Range> = Vec::new();
    let groups = if test && matches!(tree.lang, Lang::JavaScript | Lang::TypeScript) { crate::suites::emptied(&tree, parts) } else { Vec::new() };
    for part in parts.iter().chain(&groups) {
        let lines = file.lines((part.0 as usize, part.1 as usize))?;
        let top = file.above(lines)?;
        let end = after_string(&file, &tree, (part.0 as usize, part.1 as usize), lines).1;
        spans.push((top, end));
    }
    let mut spans = merged(&file, spans);
    while let Some((i, whole)) = spans.iter().enumerate().find_map(|(i, s)| Some((i, file.hollow(*s)?))) {
        spans[i] = (file.above(whole)?, whole.1);
        spans = merged(&file, spans);
    }
    let mut edits: Edits = Vec::new();
    for (span, text) in spans.into_iter().map(|s| file.closed(s)) {
        match edits.last_mut().filter(|e| e.0 .1 > span.0) {
            Some(last) => (last.0 .1, last.1) = (last.0 .1.max(span.1), if text.is_empty() { std::mem::take(&mut last.1) } else { text }),
            None => edits.push((span, text)),
        }
    }
    for word in words {
        let edit = match unexported(&file, &tree, (word.0 as usize, word.1 as usize)) {
            Ok(edit) => edit,
            // `export { a }`: its name leaves the list.
            Err(_) if drops.iter().any(|d| crate::text::words(&source[word.0 as usize..word.1 as usize]).any(|w| w.1 == source[d.0 as usize..d.1 as usize].trim_start_matches("type "))) => continue,
            Err(why) => return Err(why),
        };
        if !edits.iter().any(|e| e.0 .0 < edit.1 && edit.0 < e.0 .1) {
            edits.push((edit, String::new()));
        }
    }
    for range in dropped(&source, drops)? {
        if !edits.iter().any(|e| e.0 .0 < range.1 && range.0 < e.0 .1) {
            edits.push((range, String::new()));
        }
    }
    edits.sort();
    let first = splice(old, &edits);
    let new = sci_langs::read(path, &first.text).ok_or("what is left is not read as code")?;
    if new.coverage().unread > tree.coverage().unread {
        return Err("what is left is not read whole".into());
    }
    let left = sci_langs::code(path, &first.text);
    let slim = imports(path, (old, &source, &tree), (&first.text, &left, &new));
    let out = if slim.is_empty() {
        first
    } else {
        let second = splice(&first.text, &slim);
        let lines = second.lines.iter().map(|l| first.lines.get(*l as usize - 1).copied().unwrap_or(0)).collect();
        Cut { text: second.text, lines }
    };
    if matches!(tree.lang, Lang::JavaScript | Lang::TypeScript) && !sci_langs::is_page(path) && modular(&source) && !modular(&out.text) && !(test && idle(path, &out.text)) {
        return Err("nothing would make a module of its file any more".into());
    }
    Ok(out)
}

/// The items without their commas; a list that loses all of them goes whole.
fn dropped(source: &str, drops: &[(u32, u32)]) -> Result<Vec<Range>, String> {
    let mut drops: Vec<Range> = drops.iter().map(|d| (d.0 as usize, d.1 as usize)).collect();
    drops.sort_unstable();
    drops.dedup();
    let mut out: Vec<Range> = Vec::new();
    let mut at = 0;
    while at < drops.len() {
        // Neighbours: nothing but commas and spaces between them.
        let mut last = at;
        while last + 1 < drops.len() && source[drops[last].1..drops[last + 1].0].trim_matches(|c: char| c.is_whitespace() || c == ',').is_empty() {
            last += 1;
        }
        let (from, to) = (drops[at].0, drops[last].1);
        at = last + 1;
        let (before, after) = (source[..from].trim_end(), source[to..].trim_start().trim_start_matches(',').trim_start());
        let start = line_start(source, from);
        let bare = source[start..from].trim_start().starts_with("from ") && source[start..from].ends_with(" import ");
        let alone = before.ends_with(['{', '[', '(']) && after.starts_with(['}', ']', ')']) || bare && source[to..line_end(source, to)].trim().is_empty();
        if alone {
            let first = line_start(source, before.len());
            let close = if bare { to } else { source.len() - after.len() };
            let end = line_end(source, close);
            // `__all__ = []` and `module.exports = {}` still say something.
            if source[first..].starts_with("from ") || source[first..].starts_with("export") {
                out.push((first, end));
            } else {
                out.push((before.len(), close));
            }
            continue;
        }
        out.push(item(source, (from, to)).ok_or("the list that offers it is not a plain one")?);
    }
    Ok(out)
}

/// Does a file import a module of this name?
pub fn brings(path: &str, text: &str, stem: &str) -> bool {
    sci_langs::read(path, text).is_some_and(|tree| tree.subtree(0).any(|n| tree.node(n).kind == Kind::Import && read::module_key(tree.name(n)) == stem))
}

/// Names that a file brings, each with the module it comes from.
pub fn brought(path: &str, text: &str) -> Vec<(String, String)> {
    // `#include` names no name, and C costs the most to read.
    if matches!(sci_langs::lang_of(path, text), Some(Lang::C | Lang::Cpp)) && !text.contains("using") {
        return Vec::new();
    }
    let Some(tree) = sci_langs::read(path, text) else { return Vec::new() };
    let imports = tree.subtree(0).filter(|n| tree.node(*n).kind == Kind::Import);
    imports.flat_map(|i| tree.children(i).filter(|c| tree.node(*c).kind == Kind::ImportName).map(move |c| (i, c)).collect::<Vec<_>>()).map(|(i, c)| (read::module_key(tree.name(i)).to_owned(), tree.name(c).to_owned())).collect()
}

/// Does a file of tests hold no test any more, or nothing but what it brings and texts?
pub fn idle(path: &str, text: &str) -> bool {
    sci_langs::read(path, text).is_some_and(|tree| tree.coverage().unread == 0 && (crate::suites::none_left(&tree, text) || tree.children(0).all(|c| tree.node(c).kind == Kind::Import || tree.node(c).kind == Kind::Literal)))
}

fn modular(source: &str) -> bool {
    source.lines().any(|l| ["import ", "import{", "import\"", "import'", "export ", "export{", "export*"].iter().any(|w| l.starts_with(w)) || l.contains("module.exports") || l.contains("require(") || l.starts_with("exports."))
}

/// Ranges in order; two with nothing between them are one.
fn merged(file: &File<'_>, mut spans: Vec<Range>) -> Vec<Range> {
    spans.sort_unstable();
    let mut out: Vec<Range> = Vec::new();
    for span in spans {
        match out.last_mut().filter(|l| l.1 >= span.0 || file.source[l.1..span.0].trim().is_empty()) {
            Some(last) => last.1 = last.1.max(span.1),
            None => out.push(span),
        }
    }
    out
}

/// The word `export` before a declaration, or its name in `export { … }`.
fn unexported(file: &File<'_>, tree: &Tree, (from, to): Range) -> Result<Range, String> {
    let source = file.source;
    let start = line_start(source, from);
    let at = start + depth(&source[start..]);
    // The marks of a class may come first.
    let word = std::iter::once(at).chain(source[from..to].match_indices("export ").map(|(i, _)| from + i).filter(|i| source[line_start(source, *i)..*i].trim().is_empty())).find(|i| source[*i..].starts_with("export "));
    let node = tree.nodes.iter().find(|n| n.start as usize == from && n.end as usize == to && matches!(n.kind, Kind::Let | Kind::Function | Kind::Class));
    if let Some(word) = word.filter(|w| *w <= from || node.is_some_and(|n| n.kind != Kind::Let)) {
        let rest = source[word + 7..].trim_start();
        if rest.starts_with("default") || rest.starts_with(['{', '*', '=']) {
            return Err("it is offered in another way than by one word".into());
        }
        // `export const { a, b } = made();`, `export let a, b;`
        let many = ["const {", "const [", "let {", "let [", "var {"].iter().any(|w| rest.starts_with(w)) || ["const ", "let ", "var "].iter().any(|w| rest.starts_with(w)) && source[to..line_end(source, to)].trim_start().starts_with(',');
        if many {
            return Err("other names are exported by the same word".into());
        }
        return Ok((word, word + 7 + (source[word + 7..].len() - rest.len())));
    }
    Err("the word that exports it stands elsewhere".into())
}

/// The words of the code of a file, its imports, comments and texts left out. A
/// text that is one word may be a type; in Go, only what stands before a point counts.
fn said<'a>(path: &str, whole: &'a str, source: &'a str, tree: &Tree) -> HashSet<&'a str> {
    // A page uses what its scripts bring.
    let source = if sci_langs::is_page(path) { whole } else { source };
    let mut out_of: Vec<Range> = read::comments(tree.lang, source);
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    for n in &tree.nodes {
        let (from, to) = (n.start as usize, n.end as usize);
        let text = n.kind == Kind::Literal && matches!(n.op, Op::Str | Op::Regex | Op::Bytes) && source.get(from..to).is_some_and(|t| tree.lang == Lang::Go || t.trim_matches(['"', '\'', '`']).contains(|c: char| !word(c) && !matches!(c, '.' | '[' | ']' | '|' | ' ' | ',')));
        if text || n.kind == Kind::Import {
            out_of.push((from, to));
        }
    }
    out_of.sort_unstable();
    let mut out = HashSet::new();
    let (mut next, mut until, mut at) = (0, 0, 0);
    while at < source.len() {
        while next < out_of.len() && out_of[next].0 <= at {
            until = until.max(out_of[next].1);
            next += 1;
        }
        if at < until {
            at = until;
            continue;
        }
        let rest = &source[at..];
        let len = rest.find(|c| !word(c)).unwrap_or(rest.len());
        if len == 0 {
            at += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        }
        if tree.lang != Lang::Go || rest[len..].starts_with('.') && !source[..at].ends_with('.') {
            out.insert(&rest[..len]);
        }
        at += len;
    }
    out
}

/// The names by which a file may know what it imports.
fn local(tree: &Tree, import: NodeId, name: NodeId) -> Vec<String> {
    let given = tree.child(name, Role::Target).map(|t| tree.name(t).to_owned());
    if let Some(given) = given {
        return if matches!(given.as_str(), "_" | "." | "") { Vec::new() } else { vec![given] };
    }
    match (tree.lang, tree.name(name)) {
        (_, "*" | "self" | "") => Vec::new(),
        (Lang::Python, n) => n.split('.').next().map(str::to_owned).into_iter().collect(),
        (_, n) if tree.name(import) != "self" => vec![n.trim_start_matches('\\').rsplit(['\\', '.', ':']).next().unwrap_or(n).to_owned()],
        _ => Vec::new(),
    }
}

/// The last part of the path of a package of Go, as it is usually called.
fn package(path: &str) -> Vec<String> {
    let mut parts = path.trim_matches(['"', '`']).rsplit('/');
    let last = parts.next().unwrap_or("");
    let version = last.starts_with('v') && last.len() > 1 && last[1..].chars().all(|c| c.is_ascii_digit());
    let last = if version { parts.next().unwrap_or("") } else { last };
    let last = last.split(".v").next().unwrap_or(last);
    let plain = last.trim_start_matches("go-").trim_end_matches("-go").trim_end_matches(".go");
    [last.to_owned(), plain.to_owned(), plain.replace('-', "_"), plain.replace(['-', '.'], ""), plain.rsplit('-').next().unwrap_or("").to_owned()].into_iter().filter(|n| !n.is_empty()).collect()
}

/// Imports that the file used and uses no more. Go does not build with them, the
/// others complain.
fn imports(path: &str, old: (&str, &str, &Tree), new: (&str, &str, &Tree)) -> Edits {
    let tree = new.2;
    let lang = tree.lang;
    if matches!(lang, Lang::C | Lang::Cpp | Lang::Swift | Lang::CSharp | Lang::Ruby) || path.ends_with("__init__.py") {
        return Vec::new();
    }
    let source = new.1;
    let (before, now) = (said(path, old.0, old.1, old.2), said(path, new.0, source, tree));
    let gone = |names: &[String]| !names.is_empty() && names.iter().any(|n| before.contains(n.as_str())) && !names.iter().any(|n| now.contains(n.as_str()));
    let mut out: Edits = Vec::new();
    for id in tree.tops().into_iter().filter(|c| tree.node(*c).kind == Kind::Import) {
        let n = *tree.node(id);
        let (from, to) = (n.start as usize, n.end as usize);
        let said = source[from..to].trim_start();
        let start = line_start(source, from);
        let lead = source[start..from].trim();
        if ["export", "pub", "mod ", "extern", "global "].iter().any(|w| said.starts_with(w) || lead.starts_with(w)) || said.contains("__future__") {
            continue;
        }
        let names: Vec<NodeId> = tree.children(id).filter(|c| tree.node(*c).kind == Kind::ImportName).collect();
        let (mut dead, mut kept) = (Vec::new(), 0);
        for name in &names {
            if gone(&local(tree, id, *name)) { dead.push(*name) } else { kept += 1 }
        }
        // `import "a/b"` of Go, `import a.b` of Python.
        let bare = match lang {
            Lang::Go => package(&source[from..to]),
            Lang::Python => tree.name(id).split('.').next().map(str::to_owned).into_iter().collect(),
            _ => Vec::new(),
        };
        if names.is_empty() && gone(&bare) {
            dead.push(id);
        }
        if dead.is_empty() {
            continue;
        }
        // Several imports in one statement: `use a::{b, c::d}` of Rust, `use A\{B, C}` of PHP.
        let alone = !tree.tops().into_iter().any(|o| o != id && tree.node(o).kind == Kind::Import && (tree.node(o).start as usize) < line_end(source, to) && (tree.node(o).end as usize) > start);
        let (mut first, mut last) = (start, line_end(source, to));
        // `from a import b  # noqa: E402`: what is said of it goes with it.
        let behind = source[to..last].trim().trim_start_matches(';').trim();
        let whole = lead.split_whitespace().all(|w| matches!(w, "import" | "use" | "from")) && (behind.is_empty() || behind.starts_with(if lang == Lang::Python { "#" } else { "//" }));
        if kept == 0 && alone && whole {
            // `import "strings"` left alone in its brackets goes with them.
            if lang == Lang::Go {
                let (above, below) = (source[..first].trim_end(), source[last..].trim_start());
                if above.ends_with("import (") && below.starts_with(')') {
                    first = line_start(source, above.len());
                    last = line_end(source, source.len() - below.len());
                }
            }
            out.push(((first, last), String::new()));
            continue;
        }
        for name in dead.into_iter().filter(|d| *d != id) {
            let at = tree.node(name);
            out.extend(item(source, (at.start as usize, at.end as usize)).map(|r| (r, String::new())));
        }
    }
    out.sort();
    // Neighbours of one list may share a comma.
    out.dedup_by(|b, a| b.0 .0 < a.0 .1);
    out
}

/// One name of a list between brackets, with its comma, and its line when it has one.
fn item(source: &str, (from, to): Range) -> Option<Range> {
    let after = source[to..].trim_start();
    let comma = source.len() - after.len();
    if after.starts_with(',') {
        let mut end = comma + 1;
        let start = line_start(source, from);
        let rest = &source[end..line_end(source, end)];
        if source[start..from].trim().is_empty() && rest.trim().is_empty() {
            return Some((start, line_end(source, end)));
        }
        end += rest.len() - rest.trim_start_matches([' ', '\t']).len();
        return Some((from, end));
    }
    // The last one: the comma before it goes.
    let before = source[..from].trim_end();
    (after.starts_with(['}', ')', ']']) && before.ends_with(',')).then(|| (before.len() - 1, to))
        .or_else(|| {
            // Python: `from a import b, c`.
            (before.ends_with(',') && source[to..line_end(source, to)].trim().is_empty()).then(|| (before.len() - 1, to))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file without the lines that hold these words.
    fn without(path: &str, source: &str, names: &[&str]) -> Result<String, String> {
        let facts = read::read(path, source).unwrap();
        let parts: Vec<(u32, u32)> = names.iter().map(|n| facts.decls.iter().find(|d| d.name == *n).unwrap_or_else(|| panic!("{n}")).span).collect();
        cut(path, source, &parts, &[], &[], false).map(|c| c.text)
    }

    #[test]
    fn a_function_goes_with_what_is_said_of_it() {
        let source = "import os\nimport re\n\n\ndef kept():\n    return os.getcwd()\n\n\n# Old way.\n@cache\ndef old():\n    return re.compile('a')\n\n\ndef last():\n    return 1\n";
        assert_eq!(without("a.py", source, &["old"]).unwrap(), "import os\n\n\ndef kept():\n    return os.getcwd()\n\n\ndef last():\n    return 1\n");
        assert_eq!(without("a.py", source, &["last"]).unwrap(), source.strip_suffix("\n\n\ndef last():\n    return 1\n").unwrap().to_owned() + "\n");
    }

    #[test]
    fn a_block_of_python_is_never_empty() {
        assert_eq!(without("a.py", "class A:\n    def b(self):\n        return 1\n\n\nA()\n", &["b"]).unwrap(), "class A:\n    pass\n\n\nA()\n");
    }

    #[test]
    fn a_name_leaves_the_list_that_brings_it() {
        let source = "import { a, b, c } from './x';\nimport {\n  d,\n  e,\n} from './y';\n\nexport function kept() {\n  return a(c, e);\n}\n\nfunction old() {\n  return b(d);\n}\n";
        assert_eq!(without("a.ts", source, &["old"]).unwrap(), "import { a, c } from './x';\nimport {\n  e,\n} from './y';\n\nexport function kept() {\n  return a(c, e);\n}\n");
        let source = "package a\n\nimport (\n\t\"fmt\"\n\t\"strings\"\n)\n\n// Kept says fmt.\nfunc Kept() string { return strings.ToUpper(\"a\") }\n\nfunc old() { fmt.Println() }\n";
        assert_eq!(without("a.go", source, &["old"]).unwrap(), "package a\n\nimport (\n\t\"strings\"\n)\n\n// Kept says fmt.\nfunc Kept() string { return strings.ToUpper(\"a\") }\n");
        assert_eq!(without("a.py", "from x import a, b\n\n\ndef old():\n    b()\n\n\na()\n", &["old"]).unwrap(), "from x import a\n\n\na()\n");
        let source = "use std::collections::{HashMap, HashSet};\nmod part;\n\nfn old() -> HashSet<u8> {\n    HashSet::new()\n}\n\npub fn kept() -> HashMap<u8, u8> {\n    HashMap::new()\n}\n";
        assert_eq!(without("a.rs", source, &["old"]).unwrap(), "use std::collections::{HashMap};\nmod part;\n\npub fn kept() -> HashMap<u8, u8> {\n    HashMap::new()\n}\n");
    }

    #[test]
    fn the_lists_that_offer_it_lose_it() {
        let drop = |path: &str, source: &str, names: &[&str]| {
            let spots: Vec<(u32, u32)> = names.iter().map(|n| source.find(n).map(|i| (i as u32, (i + n.len()) as u32)).unwrap()).collect();
            cut(path, source, &[], &[], &spots, false).map(|c| c.text)
        };
        let source = "from .a import bb, cc, dd\nfrom .e import (\n    ff,\n    gg,\n)\n__all__ = [\"hh\", \"ii\"]\n";
        assert_eq!(drop("p/__init__.py", source, &["cc", "dd", "gg", "\"hh\""]).unwrap(), "from .a import bb\nfrom .e import (\n    ff,\n)\n__all__ = [\"ii\"]\n");
        assert_eq!(drop("p/__init__.py", source, &["bb", "cc", "dd", "ff", "gg", "\"hh\"", "\"ii\""]).unwrap(), "__all__ = []\n");
        assert_eq!(drop("a.ts", "export { aa } from './a';\nexport { bb, cc } from './b';\n", &["aa", "bb"]).unwrap(), "export { cc } from './b';\n");
    }

    #[test]
    fn the_mark_before_the_first_line_stays() {
        let source = "\u{feff}def one():\n    return 1\n\n\ndef two():\n    return 2\n";
        assert_eq!(without("m.py", source, &["one"]).unwrap(), "\u{feff}def two():\n    return 2\n");
    }

    #[test]
    fn a_closing_line_before_is_no_mark() {
        let source = "USED = (\n    \"a\",\n)\nDEAD_CONST = (\n    \"c\",\n    \"d\",\n)\n\ndef live():\n    return USED\n";
        assert_eq!(without("a.py", source, &["DEAD_CONST"]).unwrap(), "USED = (\n    \"a\",\n)\n\ndef live():\n    return USED\n");
        // A decorator of several lines that the declaration holds goes with it.
        let source = "@deco(\n    1,\n)\ndef old():\n    return 1\n\ndef live():\n    return 2\n";
        assert_eq!(without("a.py", source, &["old"]).unwrap(), "def live():\n    return 2\n");
        // A mark of several lines that stands before it, held by no
        // declaration, still keeps it: a `sig(…)` of Ruby.
        assert!(without("a.rb", "sig(\n  params(x: Integer)\n)\ndef old(x)\n  x\nend\n\ndef live\n  2\nend\n", &["old"]).is_err());
    }

    #[test]
    fn a_string_after_an_assignment_goes_with_it() {
        let source = "\"\"\"Module.\"\"\"\n\nOTHER = 1\n\nDEAD_LIST = (\n    \"a\",\n    \"b\",\n)\n\"\"\"Kinds.\"\"\"\n\ndef live():\n    return OTHER\n";
        assert_eq!(without("a.py", source, &["DEAD_LIST"]).unwrap(), "\"\"\"Module.\"\"\"\n\nOTHER = 1\n\ndef live():\n    return OTHER\n");
        let source = "class C:\n    DEAD = 1\n\n    \"\"\"Dead docs.\"\"\"\n\n    def live(self):\n        return 2\n";
        assert_eq!(without("a.py", source, &["DEAD"]).unwrap(), "class C:\n    def live(self):\n        return 2\n");
        // Two blank lines, or another statement first: the string stays.
        let source = "DEAD = 1\n\n\n\"\"\"Keep me.\"\"\"\n\ndef live():\n    return 2\n";
        assert_eq!(without("a.py", source, &["DEAD"]).unwrap(), "\"\"\"Keep me.\"\"\"\n\ndef live():\n    return 2\n");
    }

    #[test]
    fn what_shares_its_lines_stays() {
        assert!(without("a.js", "var a = 1,\n    b = 2;\nmodule.exports = a;\n", &["b"]).is_err());
        assert!(without("a.c", "#ifdef A\nstatic int f(int a) {\n#else\nstatic int f(void) {\n#endif\n  return 1;\n}\n", &["f"]).is_err());
    }

    #[test]
    fn what_begins_on_the_line_above_goes_too() {
        let source = "/* Kept. */\nint kept(void);\n\n/** Old. */\nSHOP_API\nint old(int a) {\n  return a;\n}\n\nint kept(void) {\n  return 1;\n}\n";
        assert_eq!(without("a.c", source, &["old"]).unwrap(), "/* Kept. */\nint kept(void);\n\nint kept(void) {\n  return 1;\n}\n");
        assert!(without("a.c", "LIST_HEAD(rows, row)\nint old(int a) {\n  return a;\n}\n", &["old"]).is_err());
        let source = "#include <a>\n\ntemplate <class T>\nvoid old(T a) {\n  a();\n}\n\nint main() {}\n";
        assert_eq!(without("a.cpp", source, &["old"]).unwrap(), "#include <a>\n\nint main() {}\n");
    }

    #[test]
    fn an_empty_preprocessor_pair_goes_too() {
        let source = "int kept(void) {\n  return 1;\n}\n#ifdef OLD\nint old(int a) {\n  return a;\n}\n#endif\nint main(void) { return kept(); }\n";
        assert_eq!(without("a.c", source, &["old"]).unwrap(), "int kept(void) {\n  return 1;\n}\nint main(void) { return kept(); }\n");
        let source = "#ifdef OLD\nint old(int a) {\n  return a;\n}\nint kept2(int a) {\n  return a;\n}\n#endif\n";
        assert_eq!(without("a.c", source, &["old"]).unwrap(), "#ifdef OLD\nint kept2(int a) {\n  return a;\n}\n#endif\n");
    }

    #[test]
    fn a_heading_stays() {
        let source = "package a\n\n// Sizes.\nconst a = 1\nconst b = 2\n\n// ---- parts ----\nfunc old() {}\n\nconst (\n\tc = 3\n)\n";
        assert_eq!(without("a.go", source, &["a", "old", "c"]).unwrap(), "package a\n\n// Sizes.\nconst b = 2\n\n// ---- parts ----\n");
    }

    #[test]
    fn the_word_export_goes_alone() {
        let source = "import x from 'x';\nexport const a = 1;\nexport function b() {\n  return a + x;\n}\n";
        let facts = read::read("a.ts", source).unwrap();
        let span = facts.decls.iter().find(|d| d.name == "a").unwrap().span;
        let new = cut("a.ts", source, &[], &[span], &[], false).unwrap();
        assert_eq!(new.text, source.replace("export const", "const"));
        assert_eq!(new.lines, [1, 2, 3, 4, 5]);
    }
}
