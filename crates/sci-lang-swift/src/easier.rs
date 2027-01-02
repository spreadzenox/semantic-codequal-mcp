//! What Swift takes and the grammar does not, written so that it does: the same
//! text, as long, with blanks over the words that change nothing here.

/// `source` without these words, or `None` when it has none.
pub fn easier(source: &str) -> Option<String> {
    let mut out = source.as_bytes().to_vec();
    let mut changed = false;
    let mut blank = |from: usize, to: usize| {
        for b in &mut out[from..to] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
        changed = true;
    };
    for word in ["nonisolated(nonsending)", "@_marker", "@isolated(any)", "~Copyable &", "& ~Copyable", "~Escapable &", "& ~Escapable", "__consuming ", "__owned ", "__shared "] {
        for (at, _) in source.match_indices(word) {
            // `~Copyable & ~Escapable`: one of the two stays.
            if word.ends_with('&') && source[at + word.len()..].trim_start().starts_with('~') {
                continue;
            }
            blank(at, at + word.len());
        }
    }
    // `@_runtime(_multithreaded)` inside a condition of compilation, `@_specialize(where T == Int)`…
    for (at, _) in source.match_indices("_runtime(").chain(source.match_indices("@_specialize(")).chain(source.match_indices("@_semantics(")).chain(source.match_indices("@abi(")).chain(source.match_indices("@export(")) {
        if let Some(end) = closing(source, at) {
            let before = source[..at].rfind('\n').map_or(0, |i| i + 1);
            if source[before..at].trim_start().starts_with("#if") || source[before..at].trim_start().starts_with("#elseif") {
                // The condition stays a condition.
                blank(at + 8, end);
            } else {
                blank(at, end);
            }
        }
    }
    // `Swift::print(1)`: the module of a name (Swift 6.3).
    for (at, _) in source.match_indices("::") {
        let module = source[..at].trim_end_matches(|c: char| c.is_alphanumeric() || c == '_').len();
        if module < at && source[at + 2..].starts_with(|c: char| c.is_alphabetic() || c == '_') {
            blank(module, at + 2);
        }
    }
    // `at: SourceLocation = #_sourceLocation`: a macro that is given nothing reads as a name.
    for (at, _) in source.match_indices("= #") {
        let rest = source[at + 3..].trim_start_matches(|c: char| c.is_alphanumeric() || c == '_' || c == ':');
        let name = source[at + 3..source.len() - rest.len()].rsplit(':').next().unwrap_or("");
        if !name.is_empty() && rest.starts_with([',', ')', '\n']) && !matches!(name, "file" | "fileID" | "filePath" | "line" | "column" | "function" | "dsohandle") {
            blank(at + 2, at + 3);
        }
    }
    // `{ ((a, b)) in`: one pair of parentheses is enough.
    for (at, _) in source.match_indices("((") {
        let Some(end) = closing(source, at) else { continue };
        let inside = &source[at + 2..end - 1];
        let before = source[..at].trim_end();
        let names = inside.ends_with(')') && inside[..inside.len() - 1].chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | ',' | ' ' | ':'));
        if names && before.ends_with(['{', ']']) && source[end..].trim_start().starts_with("in") {
            blank(at, at + 1);
            blank(end - 1, end);
        }
    }
    changed.then(|| String::from_utf8(out).ok()).flatten()
}

/// The end of the parentheses that open after `at`.
fn closing(source: &str, at: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, b) in source.as_bytes()[at..].iter().enumerate().take(2000) {
        match b {
            b'(' => depth += 1,
            b')' if depth == 1 => return Some(at + i + 1),
            b')' => depth -= 1,
            _ => {}
        }
    }
    None
}
