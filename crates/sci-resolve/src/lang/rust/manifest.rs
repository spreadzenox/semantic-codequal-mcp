//! What a `Cargo.toml` says about names: the package, the files its crates
//! start from, the dependencies written under another name.
use super::hir::{Manifest, Rusty};
use crate::unit::{Name, Unit};

pub const MANIFEST: &str = "Cargo.toml";

pub fn manifest(path: &str, text: &str) -> Unit {
    let manifest = parse(text);
    Unit {
        manifest: true,
        uses: manifest.renamed.iter().map(|r| r.1.clone()).collect(),
        rust: Some(Box::new(Rusty {
            manifest: Some(manifest),
            ..Rusty::default()
        })),
        ..Unit::new(sci_uast::Lang::Rust, path, "", false)
    }
}

fn unquoted(s: &str) -> &str {
    s.trim().trim_matches(|c| c == '"' || c == '\'')
}

/// `text` without the comment that ends the line, quotes respected.
fn bare(line: &str) -> &str {
    let mut quote = None;
    for (at, c) in line.char_indices() {
        match (quote, c) {
            (None, '#') => return line[..at].trim(),
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if q == c => quote = None,
            _ => {}
        }
    }
    line.trim()
}

/// The text of `key` in an inline table.
fn inside<'a>(table: &'a str, key: &str) -> Option<&'a str> {
    let table = table.trim().strip_prefix('{')?;
    table.match_indices(key).find_map(|(at, _)| {
        let before = table[..at].trim_end();
        let after = table[at + key.len()..].trim_start().strip_prefix('=')?;
        (before.is_empty() || before.ends_with(','))
            .then(|| after.trim_start())
            .and_then(|v| v.strip_prefix('"')?.split('"').next())
    })
}

fn parse(text: &str) -> Manifest {
    let mut out = Manifest::default();
    let mut table = String::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let line = bare(line);
        if let Some(name) = line.strip_prefix('[') {
            table = name.trim_matches(['[', ']', ' ']).to_owned();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, mut value) = (key.trim(), value.trim().to_owned());
        // A table or a list over several lines.
        for (open, close) in [('{', '}'), ('[', ']')] {
            while value.starts_with(open)
                && value.matches(open).count() > value.matches(close).count()
            {
                let Some(more) = lines.next() else { break };
                value.push(' ');
                value.push_str(bare(more));
            }
        }
        match (table.as_str(), key) {
            ("package", "name") => out.package = unquoted(&value).into(),
            ("lib", "name") => out.lib_name = Some(unquoted(&value).into()),
            ("lib", "path") => out.lib_path = Some(unquoted(&value).into()),
            ("bin" | "test" | "example" | "bench", "path") | ("package", "build") => {
                out.roots.push(unquoted(&value).into());
            }
            _ => {
                let (parent, last) = table.rsplit_once('.').unwrap_or(("", &table));
                let of = |t: &str| t.ends_with("dependencies");
                if of(last) {
                    let (name, field) = key.split_once('.').unwrap_or((key, ""));
                    let real = match field {
                        "" => inside(&value, "package"),
                        "package" => Some(unquoted(&value)),
                        _ => None,
                    };
                    renamed(&mut out, name, real);
                } else if of(parent) && key == "package" {
                    let name = last.to_owned();
                    renamed(&mut out, &name, Some(unquoted(&value)));
                }
            }
        }
    }
    out
}

fn renamed(out: &mut Manifest, name: &str, real: Option<&str>) {
    if let Some(real) = real {
        let word = |s: &str| -> Name { unquoted(s).replace('-', "_").into() };
        out.renamed.push((word(name), word(real)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let m = parse(
            r#"
[package]
name = "my-app" # the name
build = "gen/build.rs"
[lib]
name = 'my_lib'
path = "lib/mod.rs"
[[bin]]
name = "tool"
path = "cli/tool.rs"
[dependencies]
serde = { version = "1", features = ["derive"] }
json = { version = "1", package = "serde_json" }
wide = { version = "1", features = [
  "a", # one
], package = "wide-table" }
short.package = "long-name"
[target.'cfg(unix)'.dependencies.sys]
package = "libc"
[features]
package = ["x"]
"#,
        );
        assert_eq!(&*m.package, "my-app");
        assert_eq!(m.lib_name.as_deref(), Some("my_lib"));
        assert_eq!(m.lib_path.as_deref(), Some("lib/mod.rs"));
        let roots: Vec<_> = m.roots.iter().map(|r| &**r).collect();
        assert_eq!(roots, ["gen/build.rs", "cli/tool.rs"]);
        let renamed: Vec<_> = m.renamed.iter().map(|(a, b)| (&**a, &**b)).collect();
        assert_eq!(
            renamed,
            [
                ("json", "serde_json"),
                ("wide", "wide_table"),
                ("short", "long_name"),
                ("sys", "libc")
            ]
        );
    }
}
