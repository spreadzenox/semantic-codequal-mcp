//! How the project writes: the width of its lines, and what the writer adds
//! folded as its formatter would.
use crate::project::{directory, Project};
use crate::view::{indent, line_start};
use sci_engine::pair::Text;
use sci_uast::{Kind, Lang, Op, Tree};
use std::collections::HashSet;

/// Lines are never folded shorter than this, nor left longer than that, when
/// only the file says how long they are.
const NARROW: usize = 80;
const WIDE: usize = 160;

impl Project<'_> {
    /// Characters of the longest line the file would keep.
    pub fn width(&self, text: &Text) -> usize {
        let names: &[&str] = match text.tree.lang {
            Lang::Python => &["pyproject.toml", "ruff.toml", ".flake8", "setup.cfg", "tox.ini", ".editorconfig"],
            Lang::JavaScript | Lang::TypeScript => &[".prettierrc", ".prettierrc.json", ".prettierrc.yaml", ".prettierrc.js", "prettier.config.js", "package.json", "biome.json", ".editorconfig"],
            Lang::Rust => &["rustfmt.toml", ".rustfmt.toml"],
            Lang::C | Lang::Cpp => &[".clang-format", "_clang-format", ".editorconfig"],
            _ => &[".editorconfig"],
        };
        let mut dir = directory(&text.path);
        loop {
            for name in names {
                let path = if dir.is_empty() { (*name).to_owned() } else { format!("{dir}/{name}") };
                if let Some(width) = self.beside(&path).as_deref().and_then(stated) {
                    return width;
                }
            }
            if dir.is_empty() {
                break;
            }
            dir = directory(dir);
        }
        if text.tree.lang == Lang::Rust {
            return 100;
        }
        let mut lines: Vec<usize> = text.source.lines().map(|l| l.chars().count()).collect();
        lines.sort_unstable();
        lines.get(lines.len() * 99 / 100).copied().unwrap_or(NARROW).clamp(NARROW, WIDE)
    }
}

/// `line-length = 79`, `"printWidth": 100`, `max_width = 100`.
fn stated(config: &str) -> Option<usize> {
    let keys = ["line-length", "line_length", "max-line-length", "max_line_length", "printWidth", "lineWidth", "max_width", "ColumnLimit"];
    config.lines().find_map(|l| {
        let l = l.trim().trim_start_matches(['"', '\'']);
        let rest = keys.iter().find_map(|k| l.strip_prefix(k))?;
        let rest = rest.trim_start_matches(['"', '\'']).trim_start().strip_prefix(['=', ':'])?;
        rest.trim().trim_end_matches(',').split_whitespace().next()?.parse().ok()
    })
}

/// `head`, the list and `tail` on one line, or folded when that is too long.
/// `at`: what the line is indented by; `unit`: one more step.
pub fn list(lang: Lang, width: usize, at: &str, unit: &str, head: &str, items: &[String], tail: &str) -> String {
    let one = format!("{head}{}{tail}", items.join(", "));
    let folds = matches!(lang, Lang::Python | Lang::JavaScript | Lang::TypeScript | Lang::Rust | Lang::Php | Lang::CSharp);
    let long = |s: &str| at.chars().count() + s.chars().count() > width;
    if !folds || items.is_empty() || one.contains('\n') || !long(&one) {
        return one;
    }
    let inner = format!("{at}{unit}");
    let line = format!("{unit}{}", items.join(", "));
    if lang == Lang::Python && !long(&line) {
        return format!("{head}\n{at}{line}\n{at}{tail}");
    }
    let last = if matches!(lang, Lang::CSharp | Lang::Php) || items.last().is_some_and(|i| i.starts_with(['*', '.'])) && lang != Lang::Python { "" } else { "," };
    format!("{head}\n{inner}{}{last}\n{at}{tail}", items.join(&format!(",\n{inner}")))
}

/// The parameters of a head that would be too long, as these languages fold them.
pub fn folded(lang: Lang, width: usize, at: &str, unit: &str, head: &str, items: &[String], tail: &str) -> Option<String> {
    let tail = tail.split('\n').next().unwrap_or("");
    let one = at.chars().count() + head.chars().count() + items.join(", ").chars().count() + tail.chars().count();
    if items.is_empty() || one <= width {
        return None;
    }
    let inner = format!("{at}{unit}");
    if matches!(lang, Lang::Rust | Lang::Kotlin | Lang::Swift | Lang::CSharp) {
        let last = if matches!(lang, Lang::Rust | Lang::Kotlin) { "," } else { "" };
        let end = if lang == Lang::CSharp { String::new() } else { format!("\n{at}") };
        return Some(format!("\n{inner}{}{last}{end}", items.join(&format!(",\n{inner}"))));
    }
    // As many as the line holds, the rest below.
    let next = format!("{at}{unit}{}", if lang == Lang::Java || unit.len() < 4 { unit } else { "" });
    let (mut out, mut long) = (String::new(), at.chars().count() + head.chars().count());
    for (i, item) in items.iter().enumerate() {
        let more = item.chars().count() + 2;
        if i > 0 && long + more > width {
            out = out.trim_end().to_owned() + "\n" + &next;
            long = next.chars().count();
        }
        out += item;
        if i + 1 < items.len() { out += ", "; }
        long += more;
    }
    Some(out)
}

/// A bracket that holds one line, closed below it: on one line where it fits
/// now. Only what a formatter of Python or of scripts wrote is like that.
pub fn joined(code: &str, lang: Lang, width: usize) -> String {
    if !matches!(lang, Lang::Python | Lang::JavaScript | Lang::TypeScript) || code.contains("\"\"\"") || code.contains("'''") || code.contains('`') {
        return code.to_owned();
    }
    let mut lines: Vec<String> = code.split('\n').map(str::to_owned).collect();
    let mut i = 0;
    while i + 2 < lines.len() {
        let (open, held, close) = (&lines[i], lines[i + 1].trim(), lines[i + 2].trim_start());
        let fits = open.ends_with(['(', '['])
            && close.starts_with([')', ']'])
            && !held.is_empty() && !held.ends_with([',', '(', '[', '{', ';']) && !held.starts_with(['#', '/'])
            && !held.contains("  #") && !open.trim_start().starts_with(['#', '/']);
        let one = format!("{open}{held}{close}");
        if fits && one.chars().count() <= width {
            lines.splice(i..i + 3, [one]);
            i = i.saturating_sub(1);
        } else {
            i += 1;
        }
    }
    lines.join("\n")
}

/// The words of the code: without those of comments and of texts. A text that
/// is one name may be a type.
/// `source`: the one of the tree, where a part may be blank.
pub fn said_in<'s>(tree: &Tree, source: &'s str) -> HashSet<&'s str> {
    let mut texts: Vec<(usize, usize, bool)> = tree.nodes.iter()
        .filter(|n| n.kind == Kind::Template || n.kind == Kind::Literal && matches!(n.op, Op::Str | Op::Regex | Op::Bytes))
        .map(|n| (n.start as usize, n.end as usize, n.kind == Kind::Template)).collect();
    texts.sort_unstable();
    let marks: &[(&str, &str)] = if matches!(tree.lang, Lang::Python | Lang::Ruby) { &[("#", "\n")] } else { &[("//", "\n"), ("/*", "*/")] };
    let mut out = HashSet::new();
    let (mut at, mut next, mut inside) = (0, 0, 0);
    while at < source.len() {
        while next < texts.len() && texts[next].0 < at { next += 1; }
        if let Some((_, end, template)) = texts.get(next).filter(|t| t.0 == at && t.1 > at) {
            if !template {
                let held = source[at..*end].trim_matches(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'));
                if !held.contains(char::is_whitespace) {
                    out.extend(crate::project::words(held));
                }
                at = *end;
                continue;
            }
            inside = inside.max(*end);
        }
        let rest = &source[at..];
        if at >= inside {
            if let Some((_, close)) = marks.iter().find(|m| rest.starts_with(m.0)) {
                at += rest.find(close).map_or(rest.len(), |i| i + close.len());
                continue;
            }
        }
        let word = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).unwrap_or(rest.len());
        if word > 0 {
            out.insert(&rest[..word]);
            at += word;
        } else {
            at += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    out
}

/// The holes that code leaves when it goes: no more empty lines in a row than
/// there were, and none at the end.
pub fn tidy(old: &str, new: &str, lang: Lang) -> String {
    let most = |s: &str| {
        let (mut most, mut run) = (0, 0);
        for l in s.lines() {
            run = if l.trim().is_empty() { run + 1 } else { 0 };
            most = most.max(run);
        }
        most
    };
    let limit = most(old).max(if lang == Lang::Python { 2 } else { 1 });
    let mut out = String::with_capacity(new.len());
    let mut run = 0;
    for l in new.split_inclusive('\n') {
        run = if l.trim().is_empty() { run + 1 } else { 0 };
        if run <= limit && !(run > 0 && out.is_empty()) || old.starts_with('\n') && out.is_empty() {
            out += l;
        }
    }
    if !old.ends_with("\n\n") {
        while out.ends_with("\n\n") {
            out.pop();
        }
    }
    out
}

/// What a line of the file is indented by, and the text of it.
pub fn start_of(source: &str, at: usize) -> &str {
    indent(source, line_start(source, at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_call_is_folded_as_black_does() {
        let items: Vec<String> = ["system_root", "installed_toml", "'a text'"].map(str::to_owned).into();
        let say = |width| list(Lang::Python, width, "    ", "    ", "x = f(", &items, ")");
        assert_eq!(say(60), "x = f(system_root, installed_toml, 'a text')");
        assert_eq!(say(46), "x = f(\n        system_root, installed_toml, 'a text'\n    )");
        assert_eq!(say(30), "x = f(\n        system_root,\n        installed_toml,\n        'a text',\n    )");
    }

    #[test]
    fn a_bracket_that_fits_is_closed_on_its_line() {
        assert_eq!(joined("raise Bad(\n    message\n)", Lang::Python, 79), "raise Bad(message)");
        assert_eq!(joined("raise Bad(\n    message,\n)", Lang::Python, 79), "raise Bad(\n    message,\n)");
    }

    #[test]
    fn a_config_says_the_width() {
        assert_eq!(stated("[tool.ruff]\nline-length = 79\n"), Some(79));
        assert_eq!(stated("{\n  \"printWidth\": 100,\n}"), Some(100));
        assert_eq!(stated("[tool.black]\n"), None);
    }

    #[test]
    fn comments_do_not_use_a_name() {
        let text = Text::read("a.py", "import os\n\n# os is used\nx = 'os or not'\ny: 'Path' = f(z)\n".into()).unwrap();
        let said = said_in(&text.tree, &text.source);
        assert!(said.contains("Path") && said.contains("z") && !said.contains("used") && !said.contains("not"));
    }
}
