//! A file that parsed and no longer does: the next command would say it, if there is one.
mod ahead;
mod place;

use crate::store::Part;
use crate::{files, Engine, Outline};
use sci_uast::Lang;

/// What the grammar could no longer read.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Broken {
    /// The first fault, when it is not sure where it is.
    pub line: Option<u32>,
    /// What stands there, or stood there when that is what went.
    pub text: String,
    pub removed: bool,
}

/// Characters shown of the line.
const SHOWN: usize = 160;

/// Languages of which the grammar is behind: what people write and keep is told as broken. Of 1,000 changed files that
/// were kept, 9.7 in Kotlin and 1.5 in Swift, on ten projects each; the others are under 1. Of these, only a bracket, a quote
/// or a comment left open is told.
const COUNTED: [Lang; 1] = [Lang::Kotlin];

/// Languages of which what the grammar does not read is seldom wrong: it is behind them, or macros hide the rest.
const BEHIND: [Lang; 4] = [Lang::Kotlin, Lang::Swift, Lang::C, Lang::Cpp];

/// Whether a file is told as written wrong: a part of it is not read, or most of it where that happens to right ones.
/// `unread`: these parts, in bytes, of `all`.
pub fn unsound(lang: Lang, unread: &[(u32, u32)], all: usize) -> bool {
    let bytes = unread.iter().map(|(from, to)| (to - from) as usize).sum::<usize>();
    !unread.is_empty() && (!BEHIND.contains(&lang) || 2 * bytes >= all)
}

/// Whether the change from `before` to `after` made a file that parsed one that does not. What was not clean before
/// says nothing, and a new file has no before.
pub fn broken(path: &str, before: &str, after: &str) -> Option<Broken> {
    let lang = sci_langs::lang_of(path, after)?;
    if sci_langs::lang_of(path, before) != Some(lang) || before.trim().is_empty() {
        return None;
    }
    let counted = COUNTED.contains(&lang);
    let sound = |text: &str| if counted { place::marks(lang, text).is_none() } else { reads(path, text) || ahead::older(lang, text).is_some_and(|o| reads(path, &o)) };
    // Without an answer for want of time, nothing is said.
    let mut bad = unread(path, after)?;
    if let Some(older) = ahead::older(lang, after).filter(|_| !bad.is_empty()) {
        bad = unread(path, &older)?;
    }
    if bad.is_empty() || !sound(before) || counted && sound(after) {
        return None;
    }
    let placed = place::place(lang, before, after, &sound, &bad);
    let (line, gone) = placed.unzip();
    let removed = gone.flatten();
    // An empty line shows nothing: the next one that says something, or the last.
    let says = |n: &usize| after.lines().nth(*n).is_some_and(|l| !l.trim().is_empty());
    let count = after.lines().count();
    let line = if removed.is_some() { line } else { line.and_then(|n| (n..count).find(says).or_else(|| (0..n.min(count)).rev().find(says))) };
    let text = sci_uast::cut(removed.as_deref().or_else(|| after.lines().nth(line?)).unwrap_or("").trim(), SHOWN + 1);
    Some(Broken { line: line.map(|n| n as u32 + 1), text, removed: removed.is_some() })
}

impl Engine {
    /// The same for a file about to be written, against what it holds now.
    pub fn breaks(&self, path: &str, text: &str) -> Option<Broken> {
        if files::left_out(self.root(), path, text) {
            return None;
        }
        broken(path, &files::text(&self.root().join(path)).ok()?, text)
    }

    /// Those of these files that parsed at `base` (from [`Engine::since`]) and do not as they are now.
    pub fn broken_since(&self, base: &str, paths: &[String]) -> Vec<(String, Broken)> {
        let one = |path: &String| {
            let bytes = files::read(&self.root().join(path)).ok()?;
            let known: Option<Outline> = self.store.get(&crate::store::key(path, &bytes), Part::Functions);
            if known.is_some_and(|o| o.unread.is_empty()) {
                return None;
            }
            let text = String::from_utf8_lossy(&bytes);
            if files::left_out(self.root(), path, &text) {
                return None;
            }
            let old = files::at(self.root(), base, path).ok()??;
            Some((path.clone(), broken(path, &String::from_utf8_lossy(&old), &text)?))
        };
        crate::parallel(paths, one).into_iter().flatten().collect()
    }
}

/// The parts of a text that its grammar does not read; `None` when there was no time to read it all.
fn unread(path: &str, text: &str) -> Option<Vec<(u32, u32)>> {
    crate::safely(|| {
        let mut bad = sci_langs::read(path, text)?.unread;
        bad.sort_unstable();
        (sci_uast::fuel::left() > 0).then_some(bad)
    })?
}

fn reads(path: &str, text: &str) -> bool {
    unread(path, text).is_some_and(|bad| bad.is_empty())
}

impl std::fmt::Display for Broken {
    /// What follows the path.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.line {
            Some(line) if self.removed => write!(f, ":{line}, where `{}` went", self.text),
            Some(line) => write!(f, ":{line} `{}`", self.text),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "import Radar from '../parts/Radar';\n\nexport function Page() {\n  return <Radar size={3} />;\n}\n";

    #[test]
    fn a_file_that_no_longer_parses_is_told_with_the_line_written() {
        let told = |after: &str| broken("src/Page.jsx", PAGE, after);
        let glued = told(&PAGE.replace("Radar from", "Radarfrom")).unwrap();
        assert_eq!((glued.line, &*glued.text), (Some(1), "import Radarfrom '../parts/Radar';"));
        assert_eq!(told(&PAGE.replace("/>;", "/>")), None);
        assert_eq!(told(PAGE), None);
        assert_eq!(broken("src/Page.jsx", "", "import Radarfrom 'x';"), None, "a new file");
        assert_eq!(broken("a.txt", "x", "import Radarfrom 'x';"), None);
        // It was broken before: whoever wrote this line did not break it.
        let bad = PAGE.replace("Radar from", "Radarfrom");
        assert_eq!(broken("src/Page.jsx", &bad, &bad.replace("size", "width")), None);
        let open = broken("shop.py", "def a(x):\n    return x\n\n\ndef b(x):\n    return a(x)\n", "def a(x):\n    return x\n\n\ndef b(x):\n    return a(x\n").unwrap();
        assert_eq!(open.line, Some(6));
        let kotlin = "fun f(x: Int): Int {\n    return x + 1\n}\n\nfun g(m: Map<String, Int>): String {\n    return \"a ${m[\"b\"]} {\" + f(2)\n}\n";
        let told = |after: &str| broken("Shop.kt", kotlin, after).map(|b| b.line);
        assert_eq!([told(&kotlin.replace("f(2)", "f(2")), told(kotlin.trim_end().trim_end_matches('}'))], [Some(Some(6)), Some(Some(7))]);
        assert_eq!([told(&kotlin.replace("f(2)", "f(2) +* 3")), told(&kotlin.replace("return x + 1", "return x +"))], [None, None], "its grammar is behind: only the marks are sure");
        let bare = "def a(x):\n    return x\n\n\ndef b(x):\n    return a(x)\n";
        assert_eq!(broken("shop.py", bare, &bare.replace("    return a(x)\n", "")).map(|b| (b.line, b.text)), Some((Some(6), "return a(x)".into())), "a header without its block");
        assert_eq!(broken("shop.py", bare, &bare.replace("return a(x)", "# later")).is_some(), true);
    }
}
