//! Cargo dependency keys are normally the Rust crate name with dashes changed to underscores.

use std::collections::HashMap;

pub struct Dependency {
    pub name: String,
    /// Names the crate may be imported by: as written, and of its `package`.
    pub keys: Vec<String>,
    pub line: u32,
    /// Only for tests and examples.
    pub dev: bool,
    /// Folder of the crate, when it stands in the repository.
    pub path: Option<String>,
}

pub fn requirements(text: &str) -> Vec<Dependency> {
    let Ok(value) = text.parse::<toml::Value>() else {
        return Vec::new();
    };
    if value.get("package").is_none() {
        return Vec::new();
    }
    let features = value
        .get("features")
        .map(ToString::to_string)
        .unwrap_or_default();
    let mut keys: HashMap<String, (String, Option<String>)> = HashMap::new();
    let mut add = |table: &toml::Value| {
        let Some(table) = table.as_table() else {
            return;
        };
        for (name, spec) in table {
            if spec.get("optional").and_then(toml::Value::as_bool) == Some(true)
                || spec.get("workspace").and_then(toml::Value::as_bool) == Some(true)
                || name.ends_with("-sys")
                || name.ends_with("-macros")
                || features.contains(name.as_str())
            {
                continue;
            }
            let package = spec.get("package").and_then(toml::Value::as_str).unwrap_or(name).to_owned();
            let path = spec.get("path").and_then(toml::Value::as_str).map(str::to_owned);
            keys.entry(name.clone()).or_insert((package, path));
        }
    };
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(table) = value.get(key) {
            add(table);
        }
    }
    if let Some(targets) = value.get("target").and_then(toml::Value::as_table) {
        for table in targets.values() {
            for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
                if let Some(table) = table.get(key) {
                    add(table);
                }
            }
        }
    }
    let mut out: Vec<_> = keys
        .into_iter()
        .map(|(name, (package, path))| {
            let line = text
                .lines()
                .position(|line| {
                    // Spaced and quoted as a key may be: `"a-b" = …`, `[ a-b . c ]`.
                    let plain: String = line.chars().filter(|c| !c.is_whitespace() && *c != '"' && *c != '\'').collect();
                    plain.strip_prefix(&name).is_some_and(|s| s.starts_with('='))
                        || plain.contains(&format!(".dependencies.{name}]"))
                        || plain.contains(&format!("-dependencies.{name}]"))
                        || plain.contains(&format!("[dependencies.{name}]"))
                })
                .map_or(1, |n| n as u32 + 1);
            let targets = || value.get("target").and_then(toml::Value::as_table).into_iter().flatten().map(|(_, t)| t);
            let held = |table: &str| std::iter::once(&value).chain(targets()).any(|v| v.get(table).and_then(|t| t.get(&name)).is_some());
            let mut dep_keys = vec![package.replace('-', "_")];
            let own = name.replace('-', "_");
            if !dep_keys.contains(&own) {
                dep_keys.push(own);
            }
            Dependency {
                dev: held("dev-dependencies") && !held("dependencies"),
                keys: dep_keys,
                name,
                line,
                path,
            }
        })
        .collect();
    out.sort_by(|a, b| (&a.name, a.line).cmp(&(&b.name, b.line)));
    out
}

#[cfg(test)]
mod tests {
    use super::requirements;
    #[test]
    fn direct_requirements_and_features() {
        let deps = requirements("[package]\nname='app'\nversion='1'\n[dependencies]\nfoo-bar='1'\nopt={version='1', optional=true}\nvia='1'\n[features]\ndefault=['via/x']\n[target.'cfg(unix)'.build-dependencies]\ncc='1'\n");
        assert_eq!(
            deps.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
            ["cc", "foo-bar"]
        );
        assert_eq!(deps[1].keys, ["foo_bar"]);
    }

    #[test]
    fn a_table_dependency_stands_at_its_header() {
        let deps = requirements("[package]\nname='app'\nversion='1'\n[dev-dependencies.tiny-skia]\nversion='1'\n[target.'cfg(unix)'.dependencies.x]\nversion='1'\n[dependencies]\nfoo-bar='1'\n");
        assert_eq!(deps.iter().map(|d| (d.name.as_str(), d.line)).collect::<Vec<_>>(), [("foo-bar", 9), ("tiny-skia", 4), ("x", 6)]);
    }

    #[test]
    fn a_renamed_dependency_is_known_by_its_package() {
        let deps = requirements("[package]\nname='app'\n[dependencies]\nmybar={package='foo-bar', path='vendor/foo'}\n");
        assert_eq!(deps[0].keys, ["foo_bar", "mybar"]);
        assert_eq!(deps[0].path.as_deref(), Some("vendor/foo"));
    }
}
