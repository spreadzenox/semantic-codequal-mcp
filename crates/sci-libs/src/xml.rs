//! .NET packages are compiled: what they say of themselves is in the
//! documentation file next to each assembly.
use crate::api::{tidy, Entry};

/// `<member name="M:Ns.Type.Method(System.String)"><summary>…</summary></member>`
pub fn read(text: &str, package: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for member in text.split("<member name=\"M:").skip(1) {
        let Some((id, rest)) = member.split_once('"') else { continue };
        let rest = rest.split("</member>").next().unwrap_or("");
        let (path, params) = id.split_once('(').unwrap_or((id, ""));
        let (path, returns) = path.split_once('~').unwrap_or((path, ""));
        let mut parts: Vec<&str> = path.split('.').map(|p| p.split(['`', '{']).next().unwrap_or(p)).collect();
        let (Some(method), Some(class)) = (parts.pop(), parts.pop()) else { continue };
        if method.contains('#') || method.starts_with("op_") || class.is_empty() || rest.contains("<inheritdoc") && !rest.contains("<summary>") {
            continue;
        }
        let summary = rest.split("<summary>").nth(1).and_then(|s| s.split("</summary>").next()).unwrap_or("");
        let about = tidy(&plain(summary));
        let short = |t: &str| t.trim_end_matches(')').split(['.', '{']).next_back().unwrap_or("").trim_end_matches(['}', '@']).to_owned();
        let types: Vec<String> = params.trim_end_matches(')').split(',').filter(|p| !p.is_empty()).map(short).collect();
        let names = rest.split("<param name=\"").skip(1).filter_map(|p| p.split('"').next());
        let mut names: Vec<&str> = names.collect();
        names.resize(types.len(), "");
        let params: Vec<String> = types.iter().zip(names).map(|(t, n)| format!("{t} {n}").trim_end().to_owned()).collect();
        let name = format!("{class}.{method}");
        let from = parts.join(".");
        // Overloads follow each other: the first one speaks for all.
        if out.last().is_some_and(|l| l.name == name && l.from == from) {
            continue;
        }
        out.push(Entry {
            signature: format!("{name}({}){}", params.join(", "), if returns.is_empty() { String::new() } else { format!(": {}", short(returns)) }),
            name,
            from: if from.is_empty() { package.to_owned() } else { from },
            about,
            ..Entry::default()
        });
    }
    out
}

/// `<see cref="T:System.String"/>` is `String`; other tags are left out.
fn plain(xml: &str) -> String {
    let mut out = String::new();
    for (i, part) in xml.split('<').enumerate() {
        if i == 0 {
            out.push_str(part);
            continue;
        }
        let (tag, text) = part.split_once('>').unwrap_or((part, ""));
        if let Some(name) = tag.split('"').nth(1).filter(|_| tag.starts_with("see") || tag.starts_with("paramref") || tag.starts_with("typeparamref")) {
            out.push_str(name.split('(').next().unwrap_or("").rsplit(['.', ':']).next().unwrap_or(""));
        }
        out.push_str(text);
    }
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
}
