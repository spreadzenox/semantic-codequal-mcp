//! Changes to a source text, and the few ways a fix writes them.
use crate::facts::Cx;
use sci_uast::{Kind, Lang, NodeId};
use serde::Serialize;

/// Replace the bytes `start..end` by `text`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Edit {
    pub start: u32,
    pub end: u32,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct Edits(pub Vec<Edit>);

impl Edits {
    pub fn replace(&mut self, cx: &Cx, id: NodeId, text: impl Into<String>) {
        let n = cx.t.node(id);
        self.0.push(Edit { start: n.start, end: n.end, text: text.into() });
    }

    pub fn span(&mut self, start: usize, end: usize, text: impl Into<String>) {
        self.0.push(Edit { start: start as u32, end: end as u32, text: text.into() });
    }

    /// `lines` as statements of their own before `at`.
    pub fn before(&mut self, cx: &Cx, at: NodeId, lines: &str) {
        let start = cx.t.node(at).start;
        let pad = cx.indent(at);
        // Alone in its block, a value of Swift is what the block gives; no longer after this.
        let back = if cx.t.lang == Lang::Swift && cx.kind(at) == Kind::Return && !cx.text(at).starts_with("return") { "return " } else { "" };
        self.0.push(Edit { start, end: start, text: format!("{}\n{pad}{back}", lines.replace('\n', &format!("\n{pad}"))) });
    }

    /// After the line where `at` ends; `None` when something else follows on it.
    pub fn after(&mut self, cx: &Cx, at: NodeId, lines: &str) -> Option<()> {
        let end = cx.t.node(at).end as usize;
        let rest = &cx.src[end..];
        let stop = rest.find('\n').unwrap_or(rest.len());
        let tail = rest[..stop].trim();
        if !(tail.is_empty() || tail == ";" || tail.starts_with("//") || tail.starts_with('#') || tail.starts_with("; //")) {
            return None;
        }
        let pad = cx.indent(at);
        let at = (end + stop) as u32;
        self.0.push(Edit { start: at, end: at, text: format!("\n{pad}{}", lines.replace('\n', &format!("\n{pad}"))) });
        Some(())
    }

    /// Remove the statement `at` with its line.
    pub fn drop_line(&mut self, cx: &Cx, at: NodeId) {
        let n = cx.t.node(at);
        let start = cx.src[..n.start as usize].rfind('\n').map_or(0, |i| i + 1);
        let end = cx.src[n.end as usize..].find('\n').map_or(cx.src.len(), |i| n.end as usize + i + 1);
        self.span(start, end, "");
    }

    /// Remove the last statement of a block, with the line break before it.
    pub fn drop_last(&mut self, cx: &Cx, at: NodeId) {
        let n = cx.t.node(at);
        let start = cx.src[..n.start as usize].rfind('\n').unwrap_or(0);
        let end = cx.src[n.end as usize..].find('\n').map_or(cx.src.len(), |i| n.end as usize + i);
        self.span(start, end, "");
    }

    /// `None` when two edits touch the same bytes.
    pub fn apply(&self, src: &str) -> Option<String> {
        let mut all: Vec<&Edit> = self.0.iter().collect();
        all.sort_by_key(|e| (e.start, e.end));
        let mut out = String::with_capacity(src.len() + 256);
        let mut at = 0;
        for e in all {
            if (e.start as usize) < at {
                return None;
            }
            out.push_str(src.get(at..e.start as usize)?);
            out.push_str(&e.text);
            at = e.end as usize;
        }
        out.push_str(src.get(at..)?);
        Some(out)
    }

    /// Where the byte `at` of the old text is in the new one.
    pub fn moved(&self, at: u32, after: bool) -> u32 {
        let mut d = 0i64;
        for e in &self.0 {
            if e.end < at || e.end == at && (after || e.start < e.end) {
                d += e.text.len() as i64 - (e.end - e.start) as i64;
            }
        }
        (at as i64 + d) as u32
    }
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_lowercase().collect::<String>() + c.as_str())
}

/// `userIds` + `set` in the style of the language, not used in the file yet.
pub fn fresh(cx: &Cx, base: &str, suffix: &str) -> String {
    let base = base.rsplit(['.', '>', ':']).next().unwrap_or(base).trim_start_matches(['$', '@', '_', '&', '*']);
    let base: String = base.chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
    let snake = matches!(cx.t.lang, Lang::Python | Lang::Ruby | Lang::Rust | Lang::C | Lang::Cpp);
    let base = if base.is_empty() { "values".to_owned() } else { base };
    let base = if snake { base.to_lowercase() } else { lower_first(&base) };
    let name = if snake {
        format!("{base}_{suffix}")
    } else {
        format!("{base}{}", crate::capital(suffix))
    };
    let mut out = name.clone();
    let mut i = 2;
    while cx.src.contains(&out) {
        out = format!("{name}{i}");
        i += 1;
    }
    if cx.t.lang == Lang::Php { format!("${out}") } else { out }
}
