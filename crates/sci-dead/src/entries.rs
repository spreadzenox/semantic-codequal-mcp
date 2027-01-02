//! Files that a framework of JavaScript opens by itself, known by the packages
//! a manifest asks for. The list is made by `bench/v5/entries.py`.
use crate::text;
use std::collections::HashSet;

const LIST: &str = include_str!("entries.tsv");

/// Paths, among `paths`, that the frameworks named by these manifests open.
pub fn opened<'a>(manifests: &[(&str, &str)], paths: &'a [String]) -> HashSet<&'a str> {
    let mut out = HashSet::new();
    let read: Vec<(&str, serde_json::Value)> = manifests.iter().map(|(path, written)| (text::folder(path), serde_json::from_str(written.trim_start_matches('\u{feff}')).unwrap_or_default())).collect();
    for (folder, _) in &read {
        // A package of a workspace may leave its framework to the manifest above.
        let above: Vec<_> = read.iter().filter(|(f, _)| f.is_empty() || std::path::Path::new(folder).starts_with(f)).map(|(_, v)| v).collect();
        let has = |package: &str| above.iter().any(|value| ["dependencies", "devDependencies", "peerDependencies"].iter().any(|t| !value[*t][package].is_null()));
        for (package, glob) in LIST.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('\t')) {
            if !has(package) {
                continue;
            }
            for path in paths {
                let below = if folder.is_empty() { Some(path.as_str()) } else { path.strip_prefix(folder).and_then(|p| p.strip_prefix('/')) };
                if below.is_some_and(|p| matches(glob, p)) {
                    out.insert(path.as_str());
                }
            }
        }
    }
    out
}

/// `**`, `*`, `?`, `[a-z]`, `{a,b}` and `@(a|b)`.
fn matches(glob: &str, path: &str) -> bool {
    if let Some((from, to, parts)) = choice(glob) {
        return parts.iter().any(|part| matches(&format!("{}{part}{}", &glob[..from], &glob[to..]), path));
    }
    plain(glob.as_bytes(), path.as_bytes())
}

/// The first group of choices, and what it offers.
fn choice(glob: &str) -> Option<(usize, usize, Vec<&str>)> {
    let bytes = glob.as_bytes();
    let from = (0..bytes.len()).find(|i| bytes[*i] == b'{' || matches!(bytes[*i], b'@' | b'?') && bytes.get(i + 1) == Some(&b'('))?;
    let (open, close, comma) = if bytes[from] == b'{' { (from + 1, b'}', b',') } else { (from + 2, b')', b'|') };
    let mut depth = 0;
    let mut start = open;
    let mut parts = if bytes[from] == b'?' { vec![""] } else { Vec::new() };
    for i in open..bytes.len() {
        match bytes[i] {
            b'{' | b'(' => depth += 1,
            c if c == close && depth == 0 => {
                parts.push(&glob[start..i]);
                return Some((from, i + 1, parts));
            }
            b'}' | b')' => depth -= 1,
            c if c == comma && depth == 0 => {
                parts.push(&glob[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    None
}

fn plain(glob: &[u8], path: &[u8]) -> bool {
    match glob {
        [] => path.is_empty(),
        [b'*', b'*', b'/', rest @ ..] => plain(rest, path) || (0..path.len()).any(|i| path[i] == b'/' && plain(rest, &path[i + 1..])),
        [b'*', rest @ ..] => (0..=path.len()).take_while(|i| *i == 0 || path[i - 1] != b'/').any(|i| plain(rest, &path[i..])),
        [b'?', rest @ ..] => path.first().is_some_and(|c| *c != b'/') && plain(rest, &path[1..]),
        [b'[', rest @ ..] => {
            let Some(end) = rest.iter().position(|c| *c == b']') else { return false };
            let Some(c) = path.first() else { return rest.get(end + 1) == Some(&b'*') && plain(&rest[end + 2..], path) };
            let set = &rest[..end];
            let within = (0..set.len()).any(|i| set[i] == *c || i + 2 < set.len() && set[i + 1] == b'-' && (set[i]..=set[i + 2]).contains(c));
            // `[a-z]*` stands for any number of them in these lists.
            if rest.get(end + 1) == Some(&b'*') {
                return plain(&rest[end + 2..], path) || within && plain(glob, &path[1..]);
            }
            within && plain(&rest[end + 1..], &path[1..])
        }
        [c, rest @ ..] => path.first() == Some(c) && plain(rest, &path[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        assert!(matches("{,src/}app/**/{page,layout}.{js,tsx}", "src/app/a/b/page.tsx") && matches("{,src/}app/**/page.tsx", "app/page.tsx"));
        assert!(!matches("app/**/page.tsx", "app/page.ts") && !matches("app/*.ts", "app/a/b.ts"));
        assert!(matches("convex/**/*.@(js|ts)", "convex/a/b.ts") && matches("a.?(c|m)js", "a.js") && matches("a.?(c|m)js", "a.mjs"));
        assert!(matches("supabase/functions/[a-zA-Z]*/index.ts", "supabase/functions/sendMail/index.ts"));
        assert!(LIST.lines().filter(|l| !l.starts_with('#')).all(|l| l.split_once('\t').is_some()));
    }

    #[test]
    fn below_the_manifest_that_asks() {
        let paths = ["web/app/page.tsx".to_owned(), "web/lib/page.tsx".to_owned(), "app/page.tsx".to_owned()];
        assert_eq!(opened(&[("web/package.json", r#"{"dependencies":{"next":"1"}}"#)], &paths), HashSet::from(["web/app/page.tsx"]));
    }
}
