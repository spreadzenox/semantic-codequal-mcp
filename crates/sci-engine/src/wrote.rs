//! The lines that a change wrote, as git counts them.
use crate::{files, Engine};
use std::collections::HashMap;
use std::io;

/// Of each file, the first and last line of each part that was added or changed.
#[derive(Debug, Default)]
pub struct Wrote(HashMap<String, Vec<(u32, u32)>>);

impl Wrote {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether the change wrote a line of this place.
    pub fn touches(&self, path: &str, (from, to): (u32, u32)) -> bool {
        self.0.get(path).is_some_and(|parts| parts.iter().any(|p| p.0 <= to && from <= p.1))
    }

    /// The first and last line that the change wrote inside this place.
    pub fn within(&self, path: &str, (from, to): (u32, u32)) -> Option<(u32, u32)> {
        let parts = self.0.get(path)?.iter().filter(|p| p.0 <= to && from <= p.1);
        parts.map(|p| (p.0.max(from), p.1.min(to))).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// Read off `git diff --unified=0`. A line that is added may itself look like the head of a file: the lines of a
    /// part are counted, not guessed.
    fn read(diff: &str) -> Self {
        let mut out = Self::default();
        let (mut path, mut left) = (None, 0u32);
        for line in diff.split('\n') {
            if left > 0 {
                left -= u32::from(!line.starts_with('\\'));
            } else if let Some(name) = line.strip_prefix("+++ ") {
                path = named(name);
            } else if let Some((old, new)) = line.strip_prefix("@@ -").and_then(|l| l.split_once(" @@")).and_then(|(l, _)| l.split_once(" +")) {
                let (Some((_, gone)), Some((first, count))) = (part(old), part(new)) else { continue };
                left = gone + count;
                if let (Some(path), true) = (&path, count > 0) {
                    out.0.entry(String::clone(path)).or_default().push((first, first + count - 1));
                }
            }
        }
        out
    }
}

/// `12,3`, or `12` for one line.
fn part(text: &str) -> Option<(u32, u32)> {
    match text.split_once(',') {
        Some((first, count)) => Some((first.parse().ok()?, count.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

/// The path after `+++ `: git quotes one that has a quote, and ends with a tab one that has a space.
fn named(text: &str) -> Option<String> {
    let text = text.trim_end_matches(['\t', '\r']);
    match text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        Some(quoted) => Some(quoted.strip_prefix("b/")?.replace("\\\"", "\"").replace("\\\\", "\\")),
        None => Some(text.strip_prefix("b/")?.to_owned()),
    }
}

impl Engine {
    /// The lines that are not as they were at `base` (from [`Engine::since`]); all those of a file that git does not
    /// follow yet. A file that only moved has none.
    pub fn wrote(&self, base: &str) -> io::Result<Wrote> {
        let args = ["-c", "core.quotePath=false", "diff", "--unified=0", "--relative", "--no-color", "--no-ext-diff", "--no-textconv", "--find-renames", "--src-prefix=a/", "--dst-prefix=b/", "--diff-filter=d", base, "--"];
        let diff = files::git(self.root(), &args).ok_or_else(|| io::Error::other("git diff failed"))?;
        let mut out = Wrote::read(&String::from_utf8_lossy(&diff));
        for path in self.untracked()? {
            out.0.insert(path, vec![(1, u32::MAX)]);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_of_a_change_are_read() {
        let diff = "diff --git a/a.py b/a.py\n--- a/a.py\n+++ b/a.py\n@@ -3 +3,2 @@ def f():\n-x\n+++ b/no.py\n+@@ -1 +1 @@\n@@ -9,2 +10,0 @@\n-y\n-z\n\
            diff --git a/old.py b/new name.py\nsimilarity index 90%\nrename from old.py\nrename to new name.py\n--- a/old.py\n+++ b/new name.py\t\n@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file\n\
            diff --git a/x.c b/x.c\n--- a/x.c\n+++ b/x.c\n@@ -0,0 +7,3 @@\n+1\n+2\n+3\n";
        let wrote = Wrote::read(diff);
        assert_eq!(wrote.0.len(), 3, "{wrote:?}");
        assert_eq!(wrote.0["a.py"], [(3, 4)]);
        assert_eq!(wrote.0["new name.py"], [(1, 1)]);
        assert!(wrote.touches("x.c", (1, 7)) && wrote.touches("x.c", (9, 20)));
        assert_eq!((wrote.within("x.c", (8, 20)), wrote.within("x.c", (10, 12))), (Some((8, 9)), None));
        assert!(!wrote.touches("x.c", (1, 6)) && !wrote.touches("x.c", (10, 12)) && !wrote.touches("a.py", (10, 11)));
    }

    #[test]
    fn a_quoted_path_is_read() {
        assert_eq!(named("\"b/a \\\"b\\\".py\"").as_deref(), Some("a \"b\".py"));
        assert_eq!(named("/dev/null"), None);
    }
}
