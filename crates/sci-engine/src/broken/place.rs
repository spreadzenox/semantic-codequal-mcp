//! Where a text stopped being one that reads. The grammar gives up at the fault, above it or at the top of the file;
//! the change says more: the part of it without which the text would read.
use sci_uast::Lang;
use similar::{capture_diff_slices, Algorithm, DiffOp};
use std::ops::Range;

/// Texts read at most to find one place, and bytes of them all: the writer waits.
const READ: usize = 40;
const BYTES: usize = 3 << 20;

/// A part of a change: lines taken away, lines put in their place.
#[derive(Clone, Debug)]
struct Part {
    old: Range<usize>,
    new: Range<usize>,
}

/// The first fault of `after`: its line from 0, and whether what was wrong is that a line went from there, which one.
/// `None` when it is not sure. `reads`: whether a text reads.
pub(super) fn place(lang: Lang, before: &str, after: &str, reads: &dyn Fn(&str) -> bool, errors: &[(u32, u32)]) -> Option<(usize, Option<String>)> {
    let (old, new): (Vec<&str>, Vec<&str>) = (before.split_inclusive('\n').collect(), after.split_inclusive('\n').collect());
    let parts = parts(&old, &new);
    let left = std::cell::Cell::new(READ.min(BYTES / (after.len() + 1)));
    let try_ = |chosen: &[Part]| -> Option<bool> {
        left.set(left.get().checked_sub(1)?);
        Some(reads(&with(&old, &new, chosen)))
    };
    let part = blamed(&parts, &try_)?;
    if part.new.is_empty() {
        // Of several lines that went, the one that was needed.
        let one = |i: usize| Part { old: i..i + 1, new: part.new.clone() };
        let mut needed = None;
        if part.old.len() > 1 {
            for i in part.old.clone() {
                let less: Vec<Part> = parts.iter().flat_map(|p| if p.old == part.old { (part.old.clone()).filter(|j| *j != i).map(one).collect() } else { vec![p.clone()] }).collect();
                if try_(&less)? {
                    needed = Some(i);
                    break;
                }
            }
        }
        let gone = needed.unwrap_or(part.old.start);
        return Some((part.new.start, (needed.is_some() || part.old.len() == 1).then(|| old[gone].trim().to_owned())));
    }
    if part.new.len() == 1 {
        return Some((part.new.start, None));
    }
    let inside = |line: usize| part.new.contains(&line);
    // A count of the marks that finds fault with what did read is not to be trusted here.
    if marks(lang, before).is_none() {
        if let Some(line) = marks(lang, after) {
            return Some((line, None)).filter(|_| inside(line));
        }
    }
    let line = |at: u32| after.as_bytes()[..(at as usize).min(after.len())].iter().filter(|b| **b == b'\n').count();
    let (from, to) = *errors.first()?;
    let first = line(from);
    (first == line(to.max(from + 1) - 1) && inside(first)).then_some((first, None))
}

/// The parts of a change; lines that were each written again are parts of their own.
fn parts(old: &[&str], new: &[&str]) -> Vec<Part> {
    let mut out = Vec::new();
    for op in capture_diff_slices(Algorithm::Myers, old, new) {
        let part = Part { old: op.old_range(), new: op.new_range() };
        match op {
            DiffOp::Equal { .. } => {}
            _ if part.old.len() == part.new.len() => out.extend(part.old.zip(part.new).map(|(o, n)| Part { old: o..o + 1, new: n..n + 1 })),
            _ => out.push(part),
        }
    }
    out
}

/// The old text with these parts of the change alone.
fn with(old: &[&str], new: &[&str], parts: &[Part]) -> String {
    let (mut out, mut at) = (String::new(), 0);
    for p in parts {
        out.extend(old[at..p.old.start].iter().copied());
        out.extend(new[p.new.clone()].iter().copied());
        at = p.old.end;
    }
    out.extend(old[at..].iter().copied());
    out
}

/// The first part that breaks the text. `None` when two of them do it together, or when it takes too long to say.
fn blamed(parts: &[Part], reads: &dyn Fn(&[Part]) -> Option<bool>) -> Option<Part> {
    let less = |from: &[Part], i: usize| -> Vec<Part> { from.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, p)| p.clone()).collect() };
    if parts.len() < 2 {
        return parts.first().cloned();
    }
    for i in 0..parts.len() {
        if reads(&less(parts, i))? {
            return Some(parts[i].clone());
        }
    }
    // Several faults: the first alone that breaks it, unless another part goes with it, as an end with its beginning.
    for i in 0..parts.len() {
        if reads(&parts[i..=i])? {
            continue;
        }
        let mut alone = true;
        for j in (0..parts.len()).filter(|j| *j != i) {
            let two = [parts[i.min(j)].clone(), parts[i.max(j)].clone()];
            alone &= !reads(&two)?;
        }
        if alone {
            return Some(parts[i].clone());
        }
    }
    None
}

/// The first line whose marks do not match, strings and comments left out; `None` when they all do. An open brace
/// that takes the end of another is known by where that end stands.
pub(super) fn marks(lang: Lang, text: &str) -> Option<usize> {
    let hash = matches!(lang, Lang::Python | Lang::Ruby | Lang::Php);
    let slashes = !matches!(lang, Lang::Python | Lang::Ruby);
    let (bytes, mut at, mut line) = (text.as_bytes(), 0, 0);
    let mut open: Vec<(u8, usize)> = Vec::new();
    let mut odd = None;
    let indent = |line: usize| text.lines().nth(line).map_or(0, |l| l.len() - l.trim_start().len());
    while at < bytes.len() {
        let rest = &text.as_bytes()[at..];
        let to_end = rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
        match bytes[at] {
            b'\n' => line += 1,
            b'#' if hash && rest.get(1) != Some(&b'[') => at += to_end - 1,
            b'/' if slashes && rest.get(1) == Some(&b'/') => at += to_end - 1,
            b'/' if slashes && rest.get(1) == Some(&b'*') => {
                let len = rest.windows(2).skip(2).position(|w| w == b"*/").map_or(rest.len(), |i| i + 4);
                line += rest[..len].iter().filter(|b| **b == b'\n').count();
                at += len - 1;
            }
            quote @ (b'"' | b'\'' | b'`') => {
                // A lifetime, or the mark of a digit.
                if quote == b'\'' && matches!(lang, Lang::Rust | Lang::Cpp | Lang::C) && rest.get(2) != Some(&b'\'') && rest.get(1) != Some(&b'\\') {
                    at += 1;
                    continue;
                }
                let three = rest.starts_with(&[quote; 3]);
                let (skip, many) = if three { (3, true) } else { (1, quote == b'`' || matches!(lang, Lang::Php | Lang::Ruby | Lang::Rust)) };
                let mut i = skip;
                loop {
                    match rest.get(i) {
                        None => return Some(line),
                        Some(b'\n') if !many => return Some(line),
                        Some(b'\\') => i += 2,
                        Some(b) if *b == quote && (!three || rest[i..].starts_with(&[quote; 3])) => break,
                        Some(_) => i += 1,
                    }
                }
                let len = i + skip;
                line += rest[..len.min(rest.len())].iter().filter(|b| **b == b'\n').count();
                at += len - 1;
            }
            b @ (b'(' | b'[' | b'{') => open.push((b, line)),
            b @ (b')' | b']' | b'}') => {
                let own = if b == b')' { b'(' } else { b - 2 };
                match open.pop() {
                    Some((o, from)) if o == own => {
                        let first = text.lines().nth(line).is_some_and(|l| l.trim_start().starts_with(b as char));
                        if odd.is_none() && b == b'}' && from != line && first && indent(from) != indent(line) {
                            odd = Some(from);
                        }
                    }
                    Some((b'{', from)) => return Some(odd.filter(|o| *o >= from).unwrap_or(line)),
                    Some((_, from)) => return Some(from),
                    None => return Some(odd.unwrap_or(line)),
                }
            }
            _ => {}
        }
        at += 1;
    }
    let (last, from) = *open.first()?;
    Some(if last == b'{' { odd.unwrap_or(from) } else { from })
}

#[cfg(test)]
mod tests {
    use super::super::broken;

    #[test]
    fn the_first_fault_is_the_one_told() {
        let told = |path: &str, before: &str, after: &str| broken(path, before, after).map(|b| (b.line, b.text, b.removed));
        let line = |n: u32, text: &str| Some((Some(n), text.to_owned(), false));
        let gone = |n: u32, text: &str| Some((Some(n), text.to_owned(), true));
        let python = "def p(text):\n    return text\n\n\ndef q(rows):\n    first = rows[0]\n    return first\n";
        // Two faults: the first one.
        let two = python.replace("p(text)", "p(text").replace("q(rows)", "q(rows");
        assert_eq!(told("n.py", python, &two), line(1, "def p(text:"));
        assert_eq!(told("n.py", python, &python.replace("rows[0]", "rows[0")), line(6, "first = rows[0"));
        // A sound edit above and below does not take the blame.
        let more = python.replace("return text", "return text.strip()").replace("rows[0]", "rows[0").replace("return first", "return first + 1");
        assert_eq!(told("n.py", python, &more), line(6, "first = rows[0"));
        let script = "function a(x) {\n  if (x) {\n    b();\n    c();\n  }\n  return x;\n}\n\nfunction d() {\n  return 1;\n}\n";
        assert_eq!(told("n.ts", script, &script.replace("    c();\n  }\n", "    c();\n")), gone(5, "}"));
        let ruby = "def a(x)\n  if x\n    b\n    c\n  end\n  x\nend\n\ndef d\n  1\nend\n";
        assert_eq!(told("n.rb", ruby, &ruby.replace("    c\n  end\n", "    c\n")), gone(5, "end"));
        // Several lines written at once.
        let wide = format!("{script}\nfunction e(rows) {{\n  for (const row of rows) {{\n    b(row;\n    c(row);\n  }}\n  return rows;\n}}\n");
        assert_eq!(told("n.ts", script, &wide), line(15, "b(row;"));
        let open = format!("{script}\nfunction e(rows) {{\n  for (const row of rows) {{\n    c(row);\n  return rows;\n}}\n");
        assert_eq!(told("n.ts", script, &open), line(14, "for (const row of rows) {"));
        let list = "SIZES = [\n    1,\n    2,\n]\n\nNAMES = (1, 2)\n";
        assert_eq!(told("o.py", list, &list.replace("    2,\n]\n", "    2,\n")), gone(4, "]"));
    }

    #[test]
    fn a_place_that_is_not_sure_is_not_told() {
        // `with` and its end came together, and neither reads alone: the fault may be in one or the other.
        let before = "a = 1\nb = 2\nc = 3\n";
        let after = "a = (1\nb = 2\nc = 3 +\n";
        let told = broken("a.py", before, after).unwrap();
        assert!(told.line == Some(1) || told.line.is_none(), "{told:?}");
    }
}
