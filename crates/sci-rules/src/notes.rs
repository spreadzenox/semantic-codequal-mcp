//! What comments say of other places: people often write that a value is held
//! somewhere else too, and there it is.
use crate::facts::Note;
use crate::plain;

/// "keep in sync with", in English and in French.
const SAME: &[&str] = &[
    "in sync", "must match", "must equal", "must stay", "must agree", "should match", "has to match", "have to match", "matches the", "mirror", "same as", "same value", "same list", "same names", "same keys", "same order", "copy of", "copied from", "duplicated from", "duplicate of", "duplicated in",
    "source of truth", "canonical", "see also", "also defined", "also in ", "identical to", "parity", "lockstep", "même", "recopi", "copie de", "synchron", "identique",
];

/// The part of a line that is a comment. A sign inside a text is taken for one
/// now and then: what it says seldom names anything.
fn comment(line: &str) -> Option<&str> {
    let line = line.trim_start();
    if ["#define", "#include", "#if", "#el", "#endif", "#undef", "#pragma"].iter().any(|d| line.starts_with(d)) {
        return None;
    }
    if line.starts_with(['*', '#']) || line.starts_with("--") && !line.starts_with("---") {
        return Some(line);
    }
    let at = ["//", "/*", " # ", "<!--"].iter().filter_map(|s| line.find(s)).min()?;
    // `https://`
    (at == 0 || line.as_bytes()[at - 1] != b':').then(|| &line[at..])
}

/// `MAX_PER_DAY`, `maxPerDay`, `limits.py`: words nobody writes by chance.
fn named(word: &str, next: Option<char>) -> bool {
    let inside = word.trim_matches('_');
    inside.len() > 4 && (inside.contains('_') || next == Some('.') || inside.chars().skip(1).any(char::is_uppercase) && inside.chars().any(char::is_lowercase))
}

pub fn notes(source: &str) -> Vec<Note> {
    let mut out = Vec::new();
    for (n, line) in source.lines().enumerate().filter(|(_, l)| l.len() < 1_000) {
        let Some(text) = comment(line) else { continue };
        let lower = text.to_lowercase();
        let same = SAME.iter().any(|s| lower.contains(s));
        let mut names = Vec::new();
        let mut from = None;
        for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
            match (from, c.is_alphanumeric() || c == '_') {
                (None, true) => from = Some(at),
                (Some(start), false) => {
                    let after = text[at..].chars().nth(1).filter(|a| a.is_ascii_alphabetic()).map(|_| c);
                    if named(&text[start..at], after) {
                        names.push(plain::number_of(&plain::folded(&text[start..at])));
                    }
                    from = None;
                }
                _ => {}
            }
        }
        if same || !names.is_empty() {
            names.sort_unstable();
            names.dedup();
            out.push(Note { line: n as u32 + 1, same, names });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_that_name_another_place() {
        let found = notes("x = 1  # keep in sync with limits.py\n// MAX_PER_DAY of the server\nconst u = 'https://a.example/b'; // plain words\n\"\"\"\n");
        assert_eq!(found.iter().map(|n| (n.line, n.same, n.names.len())).collect::<Vec<_>>(), [(1, true, 1), (2, false, 1)]);
        assert_eq!(found[0].names, [plain::number_of("limits")]);
        assert_eq!(found[1].names, [plain::number_of("maxperday")]);
    }
}
