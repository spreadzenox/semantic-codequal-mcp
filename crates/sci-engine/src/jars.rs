//! Where Maven and Gradle keep the compiled libraries of a project. Neither is
//! run: of each library there, the version that the project writes, or else
//! the latest.
use crate::files;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Files in which a project says which libraries it uses, and their bytes.
const SAYS: [&str; 9] = [
    "pom.xml", "build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts", "gradle.properties", "libs.versions.toml",
    "gradle-wrapper.properties", "deps.versions.toml",
];
const BYTES: usize = 4 << 20;
/// Directories looked into.
const DIRS: usize = 60_000;

#[derive(Clone, Debug, Default)]
pub struct Homes {
    pub gradle: PathBuf,
    pub maven: PathBuf,
}

impl Homes {
    pub fn usual() -> Self {
        let var = |v: &str| std::env::var_os(v).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = var("HOME").or_else(|| var("USERPROFILE")).unwrap_or_default();
        Self { gradle: var("GRADLE_USER_HOME").unwrap_or_else(|| home.join(".gradle")), maven: home.join(".m2/repository") }
    }
}

struct Library {
    /// The group and the name.
    of: (String, String),
    version: String,
    path: PathBuf,
}

fn list(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    out.sort();
    out
}

fn name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

fn compiled(path: &Path, name: &str, version: &str) -> bool {
    let file = self::name(path);
    file.strip_suffix(".jar").or_else(|| file.strip_suffix(".aar")).and_then(|f| f.strip_prefix(name)?.strip_prefix('-')).is_some_and(|v| v == version)
}

/// `files-2.1/<group>/<name>/<version>/<hash>/<name>-<version>.jar`
fn gradle(home: &Path, out: &mut Vec<Library>) {
    for group in list(&home.join("caches/modules-2/files-2.1")) {
        for library in list(&group) {
            for version in list(&library) {
                let of = || (name(&group).to_owned(), name(&library).to_owned());
                let files = list(&version).into_iter().flat_map(|hash| list(&hash));
                let found = files.filter(|f| compiled(f, name(&library), name(&version)));
                out.extend(found.map(|path| Library { of: of(), version: name(&version).to_owned(), path }));
            }
        }
    }
}

/// `<gr/oup>/<name>/<version>/<name>-<version>.jar`
fn maven(home: &Path, out: &mut Vec<Library>) {
    let (mut dirs, mut seen) = (vec![home.to_owned()], 0);
    while let Some(dir) = dirs.pop() {
        seen += 1;
        if seen > DIRS {
            return;
        }
        let up = dir.parent().unwrap_or(home);
        for path in list(&dir) {
            if path.extension().is_some_and(|e| e == "jar" || e == "aar") {
                if compiled(&path, name(up), name(&dir)) {
                    let group = up.parent().and_then(|g| g.strip_prefix(home).ok()).map(|g| g.to_string_lossy().replace(['/', '\\'], "."));
                    out.push(Library { of: (group.unwrap_or_default(), name(up).to_owned()), version: name(&dir).to_owned(), path });
                }
            } else if path.extension().is_none_or(|e| e != "pom" && e != "sha1" && e != "repositories" && e != "module") && path.is_dir() {
                dirs.push(path);
            }
        }
    }
}

/// `1.10.2` after `1.9.0`, and after `1.10.2-rc1`.
fn order(version: &str) -> (Vec<u64>, bool, &str) {
    let numbers = version.split(|c: char| !c.is_ascii_digit()).map_while(|n| n.parse().ok()).collect();
    let early = ["alpha", "beta", "rc", "-m", "snapshot", "dev"].iter().any(|w| version.to_lowercase().contains(w));
    (numbers, !early, version)
}

/// The library is written whole: `8.1` is not in `18.12`.
fn says(text: &str, word: &str) -> bool {
    let part = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '.');
    !word.is_empty() && text.match_indices(word).any(|(i, _)| !part(text[..i].chars().next_back()) && !part(text[i + word.len()..].chars().next()))
}

/// The build tool itself: what a plugin of Gradle calls.
fn tool(home: &Path, text: &str) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = list(&home.join("wrapper/dists")).iter().flat_map(|d| list(d)).flat_map(|hash| list(&hash)).filter(|d| d.join("lib").is_dir()).collect();
    let version = |d: &Path| name(d).trim_start_matches("gradle-").to_owned();
    all.sort_by(|a, b| {
        let key = |v: &str| text.contains(&format!("gradle-{v}-"));
        let (a, b) = (version(a), version(b));
        (key(&a), order(&a)).cmp(&(key(&b), order(&b)))
    });
    let jars = |dir: PathBuf| list(&dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "jar"));
    all.pop().into_iter().flat_map(|d| jars(d.join("lib")).chain(jars(d.join("lib/plugins")))).collect()
}

/// The compiled libraries that the project in `root` may use, its own first.
pub fn of(root: &Path, homes: &Homes) -> Vec<PathBuf> {
    let mut text = String::new();
    for path in files::others(root, |p| SAYS.contains(&p.rsplit('/').next().unwrap_or(p))) {
        if text.len() < BYTES {
            text += &String::from_utf8_lossy(&files::read(&root.join(path)).unwrap_or_default());
            text.push('\n');
        }
    }
    if text.is_empty() {
        return Vec::new();
    }
    let own = files::others(root, |p| p.ends_with(".jar") && !p.ends_with("gradle-wrapper.jar"));
    let mut out: Vec<PathBuf> = own.into_iter().map(|p| root.join(p)).collect();
    let mut all = Vec::new();
    gradle(&homes.gradle, &mut all);
    maven(&homes.maven, &mut all);
    let mut best: BTreeMap<(bool, (String, String)), Library> = BTreeMap::new();
    for l in all {
        // Those it names come first: they answer for the classes that two libraries have.
        let key = (!(says(&text, &l.of.1) && text.contains(&l.of.0)), l.of.clone());
        let rank = |l: &Library| (says(&text, &l.version), order(&l.version).0, order(&l.version).1, l.version.clone());
        if best.get(&key).is_none_or(|b| rank(b) < rank(&l)) {
            best.insert(key, l);
        }
    }
    out.extend(best.into_values().map(|l| l.path));
    out.extend(tool(&homes.gradle, &text));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_that_the_project_writes_or_the_latest() {
        let dir = tempfile::tempdir().unwrap();
        let put = |path: &str, text: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        put("app/build.gradle.kts", "dependencies { implementation(\"org.a:one:1.9.0\") }");
        for version in ["1.9.0", "1.10.2"] {
            put(&format!("g/caches/modules-2/files-2.1/org.a/one/{version}/ab12/one-{version}.jar"), "");
        }
        for version in ["1.9.1", "1.10.2"] {
            put(&format!("m/org/b/two/{version}/two-{version}.jar"), "");
            put(&format!("m/org/b/two/{version}/two-{version}-sources.jar"), "");
        }
        put("m/org/b/two/1.10.2-rc1/two-1.10.2-rc1.jar", "");
        put("g/wrapper/dists/gradle-8.5-bin/x1/gradle-8.5/lib/gradle-core-api-8.5.jar", "");
        put("app/libs/own.jar", "");
        let found = of(&dir.path().join("app"), &Homes { gradle: dir.path().join("g"), maven: dir.path().join("m") });
        let names: Vec<&str> = found.iter().map(|p| name(p)).collect();
        assert_eq!(names, ["own.jar", "one-1.9.0.jar", "two-1.10.2.jar", "gradle-core-api-8.5.jar"]);
        assert!(order("1.10.2") > order("1.9.0") && order("2.0.0") > order("2.0.0-rc1"));
    }
}
