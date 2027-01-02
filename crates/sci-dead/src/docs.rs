//! Code shown to people: the examples of a README, those that a test runner
//! reads in comments. What they call has to be there.
use crate::text;
use std::collections::HashSet;

/// Texts that tell what was, or what may be: plans hold whole pages of code to write.
const NOT_NOW: [&str; 20] = ["plan", "plans", "spec", "specs", "design", "todo", "handoff", "changelog", "changes", "history", "adr", "adrs", "review", "audit", "archive", "superpowers", "proposal", "proposals", "rfc", "migration"];

const DECLARES: [&str; 17] = ["def", "class", "function", "fn", "func", "fun", "const", "let", "var", "val", "type", "interface", "struct", "enum", "trait", "module", "record"];

/// Is it there to say how to use the project?
pub fn guides(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = text::file_name(&lower);
    let place = name.starts_with("readme") || lower.split('/').any(|d| matches!(d, "docs" | "doc" | "documentation" | "guide" | "guides"));
    place && !text::words(&lower.replace('_', " ")).any(|(_, w)| NOT_NOW.contains(&w))
}

/// Names that the examples of a page use, with their place. A page that also
/// declares a name shows how to write it, not how to call it.
pub fn examples(source: &str) -> Vec<(&str, usize)> {
    let (mut at, mut fence, mut out, mut own) = (0, None::<bool>, Vec::new(), HashSet::new());
    for line in source.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let bare = line.trim_start();
        if bare.starts_with("```") || bare.starts_with("~~~") {
            let lang = bare.trim_start_matches(['`', '~']).trim();
            fence = if fence.is_some() { None } else { Some(!matches!(lang.split([' ', ',', '{']).next(), Some("sh" | "bash" | "shell" | "console" | "zsh" | "text" | "txt" | "diff" | "json" | "yaml" | "yml" | "toml" | "ini" | "mermaid" | "xml" | "env"))) };
            continue;
        }
        let shown = fence.unwrap_or_else(|| (line.starts_with("    ") || line.starts_with('\t')) && !bare.starts_with(['-', '*', '+', '|']) || bare.starts_with(">>> "));
        if shown {
            called(line, start, &mut out, &mut own);
        }
    }
    out.retain(|(w, _)| !own.contains(w));
    out
}

/// The same for what comments of Rust and Python give to their test runners.
pub fn tested<'a>(path: &str, source: &'a str) -> Vec<(&'a str, usize)> {
    let (rust, python) = (path.ends_with(".rs"), path.ends_with(".py"));
    let (mut at, mut fence, mut out, mut own) = (0, false, Vec::new(), HashSet::new());
    if !(rust && source.contains("```") || python && source.contains(">>> ")) {
        return out;
    }
    for line in source.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let bare = line.trim_start();
        if python {
            if bare.starts_with(">>> ") {
                called(line, start, &mut out, &mut own);
            }
            continue;
        }
        let Some(said) = bare.strip_prefix("///").or(bare.strip_prefix("//!")) else {
            fence = false;
            continue;
        };
        if said.trim_start().starts_with("```") {
            fence = !fence;
        } else if fence {
            called(line, start, &mut out, &mut own);
        }
    }
    out
}

/// Names that a line of code calls, or brings.
fn called<'a>(line: &'a str, start: usize, out: &mut Vec<(&'a str, usize)>, own: &mut HashSet<&'a str>) {
    let brings = ["import ", "from ", "use ", "using ", "require", "const {", "#include"].iter().any(|w| line.trim_start_matches(['/', '!', '>', ' ', '\t']).starts_with(w));
    let mut last = "";
    for (at, word) in text::words(line) {
        let after = &line[at + word.len()..];
        if DECLARES.contains(&last) && !brings {
            own.insert(word);
        } else if brings || after.starts_with(['(', '!', '<', '{']) || after.starts_with("::") || after.starts_with('.') || line[..at].ends_with(['.', '<']) || text::compound(word) {
            out.push((word, start + at));
        }
        last = word;
    }
    out.retain(|(w, _)| !w.starts_with(|c: char| c.is_ascii_digit()));
}

/// `fragment Rows on Cart`, `query Total`: names that a document of GraphQL gives,
/// when this is one.
pub fn graphql(value: &str) -> Vec<String> {
    if !["graphql(", "graphql`", "gql(", "gql`", "/* GraphQL */", "/* graphql */", "#graphql"].iter().any(|m| value.contains(m)) {
        return Vec::new();
    }
    let words: Vec<(usize, &str)> = text::words(value).collect();
    words.windows(2).filter(|w| matches!(w[0].1, "fragment" | "query" | "mutation" | "subscription") && value[w[0].0 + w[0].1.len()..w[1].0].trim().is_empty()).map(|w| w[1].1.to_owned()).collect()
}

/// Something of the project reads these documents by itself.
pub fn generates(path: &str, source: &str) -> bool {
    let name = text::file_name(path);
    name.starts_with("codegen.") || name.starts_with(".graphqlrc") || name.starts_with("graphql.config.") || name == "package.json" && ["@graphql-codegen", "gql.tada", "relay-compiler", "babel-plugin-relay"].iter().any(|m| source.contains(m))
}

/// Types of Go made where a type of another module is asked for, with the word
/// of that module: `func New() codec.Framer { return &framer{} }`,
/// `var _ codec.Framer = &framer{}`, `codec.Options{Framer: &framer{}}`.
pub fn answers(source: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let end = |from: usize| {
        let mut depth = 0;
        source[from..].char_indices().find(|(_, c)| { depth += match c { '{' => 1, '}' => -1, _ => 0 }; depth == 0 }).map_or(source.len(), |(i, _)| from + i)
    };
    let module = |text: &str| -> Option<(usize, usize)> {
        text::words(text).find(|(at, w)| text[at + w.len()..].starts_with('.') && text[at + w.len() + 1..].starts_with(char::is_uppercase)).map(|(at, w)| (at, at + w.len()))
    };
    let mut at = 0;
    for line in source.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let bare = line.trim_start();
        let (head, from, to) = if line.starts_with("func ") {
            // What it gives back stands after its last list of parameters.
            let Some(results) = results(line).filter(|r| line[*r..].contains('{')) else { continue };
            let open = start + results + line[results..].find('{').unwrap_or(0);
            (start + results..open, open, end(open))
        } else if bare.starts_with("var ") && line.contains('=') {
            let equals = start + line.find('=').unwrap_or(0);
            (start..equals, equals, start + line.len())
        } else if let Some((a, b)) = module(line).filter(|(a, _)| line[*a..].split(['{', '(', ' ']).next().is_some_and(|t| line[a + t.len()..].starts_with('{'))) {
            let open = start + a + source[start + a..].find('{').unwrap_or(0);
            (start + a..start + b + 2, open, end(open))
        } else {
            continue;
        };
        let Some((a, b)) = module(&source[head.clone()]) else { continue };
        let word = &source[head.start + a..head.start + b];
        for (i, name) in text::words(&source[from..to]) {
            let before = &source[from..from + i];
            if source[from + i + name.len()..].starts_with(['{', ')']) && !before.ends_with('.') && (before.ends_with('&') || before.ends_with("(*") || before.ends_with([' ', '\t'])) && !source[head.clone()].contains(name) {
                out.push((name, word));
            }
        }
    }
    out
}

/// Where the results begin in `func (c C) New(a int) codec.Framer`.
fn results(head: &str) -> Option<usize> {
    let mut lists = if head.starts_with("func (") { 2 } else { 1 };
    let mut depth = 0;
    for (i, c) in head.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => {
                depth -= 1;
                if depth == 0 && c == ')' {
                    lists -= 1;
                    if lists == 0 {
                        return Some(i + 1);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(found: Vec<(&str, usize)>) -> Vec<&str> {
        found.into_iter().map(|f| f.0).collect()
    }

    #[test]
    fn what_examples_call() {
        assert_eq!(names(examples("# Kit\n\nCalls `other()`.\n\n    from kit import slugify\n    slugify(\"a\")\n\n```bash\nkit(1)\n```\n```py\ndef mine(): pass\nmine()\ntotal(1)\n```\n")), ["from", "kit", "import", "slugify", "slugify", "total"]);
        assert!(guides("README.md") && guides("docs/use.md") && !guides("docs/plans/a.md") && !guides("PLAN.md"));
        assert_eq!(names(tested("a.rs", "//! ```\n//! kit::halve(4);\n//! ```\nfn f() { g(); }\n")), ["kit", "halve"]);
    }

    #[test]
    fn what_answers_another_module() {
        assert_eq!(answers("func (b B) New(r io.Reader) codec.Framer { return &framer{r: r} }\nfunc New(r io.Reader) codec.Framer {\n\treturn &framer{r: r}\n}\nvar _ codec.Framer = (*other)(nil)\nfunc one(r io.Reader) *third {\n\treturn &third{}\n}\n"), [("framer", "codec"), ("framer", "codec"), ("other", "codec")]);
        assert_eq!(graphql("graphql(`fragment Rows on Cart { id }`)"), ["Rows"]);
        assert!(graphql("sql`query Rows`").is_empty());
    }
}
