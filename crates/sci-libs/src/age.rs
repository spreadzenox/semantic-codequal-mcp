//! Modules that left the standard library of Python, and the newest Python a
//! project may run on: `cgi` helps nobody on 3.13.
use std::path::Path;

/// The first minor version of Python 3 without them.
const GONE: [(u32, &[&str]); 2] = [
    (12, &["asynchat", "asyncore", "distutils", "imp", "smtpd"]),
    (13, &["aifc", "audioop", "cgi", "cgitb", "chunk", "crypt", "imghdr", "lib2to3", "mailcap", "msilib", "nis", "nntplib", "ossaudiodev", "pipes", "sndhdr", "spwd", "sunau", "telnetlib", "uu", "xdrlib"]),
];

/// Whether Python 3.`newest` still has this module.
pub fn has(newest: u32, module: &str) -> bool {
    let top = module.split('.').next().unwrap_or(module);
    !GONE.iter().any(|(since, names)| newest >= *since && names.contains(&top))
}

/// `13` for `3.13`, `3.13.1` and `3.13.*`.
fn minor(version: &str) -> Option<u32> {
    version.trim().trim_start_matches("cpython-").strip_prefix("3.")?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// The newest minor version `>=3.9,<3.13` lets in; `u32::MAX` when it says
/// nothing of the kind.
fn allowed(range: &str) -> u32 {
    let one = |part: &str| {
        let part = part.trim();
        let at = part.find(|c: char| c.is_ascii_digit())?;
        let (sign, version) = (part[..at].trim(), &part[at..]);
        let patch = version.split('.').nth(2).is_some_and(|p| p.starts_with(|c: char| c.is_ascii_digit() && c != '0'));
        match sign {
            "<" if patch => minor(version),
            "<" => minor(version)?.checked_sub(1),
            "<=" | "==" | "===" | "" | "~" => minor(version),
            // `~=3.11` is any later one, `~=3.11.2` is not.
            "~=" if version.split('.').count() > 2 => minor(version),
            _ => None,
        }
    };
    range.split("||").map(|or| or.split(',').filter_map(one).min().unwrap_or(u32::MAX)).max().unwrap_or(u32::MAX)
}

/// What follows `python_requires` in a `setup.py` or a `setup.cfg`.
fn required(text: &str) -> Option<&str> {
    let line = text.split_once("python_requires")?.1.trim_start().strip_prefix('=')?.lines().next()?.trim();
    let quote = line.chars().next().filter(|c| matches!(c, '\'' | '"'));
    Some(quote.map_or(line, |q| line[1..].split(q).next().unwrap_or("")))
}

/// The newest minor version of Python 3 the project says it runs on, or is
/// installed with; `u32::MAX` when nothing says it.
pub fn newest(root: &Path) -> u32 {
    let read = |name: &str| std::fs::read_to_string(root.join(name)).ok();
    let table = read("pyproject.toml").and_then(|t| t.parse::<toml::Table>().ok()).map(toml::Value::Table);
    let at = |path: &[&str]| Some(allowed(path.iter().try_fold(table.as_ref()?, |v, k| v.get(k))?.as_str()?));
    let said = at(&["project", "requires-python"]).or_else(|| at(&["tool", "poetry", "dependencies", "python"]));
    let said = said.or_else(|| ["setup.cfg", "setup.py"].iter().find_map(|f| required(&read(f)?).map(allowed)));
    let pinned = read(".python-version").into_iter().flat_map(|t| t.lines().filter_map(minor).collect::<Vec<_>>());
    let installed = [".venv", "venv", "env"].iter().flat_map(|e| std::fs::read_dir(root.join(e).join("lib")).into_iter().flatten().flatten());
    let installed = installed.filter_map(|e| minor(e.file_name().to_str()?.strip_prefix("python")?));
    let runs = pinned.chain(installed).max();
    said.into_iter().chain(runs).max().unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_module_that_left_is_known_by_the_newest_python() {
        assert!(has(12, "cgi") && !has(13, "cgi") && !has(u32::MAX, "cgi") && !has(12, "imp") && has(11, "distutils.util") && has(u32::MAX, "html"));
        for (range, newest) in [(">=3.9,<3.13", 12), (">=3.9", u32::MAX), ("<=3.12", 12), ("==3.11.*", 11), ("~=3.11", u32::MAX), ("~=3.11.2", 11), ("^3.9", u32::MAX), ("<4", u32::MAX), ("<3.13.1", 13), ("<3.13.0", 12), ("", u32::MAX), ("^3.8 || <3.12", u32::MAX)] {
            assert_eq!(allowed(range), newest, "{range}");
        }
    }

    #[test]
    fn a_project_says_its_python_in_many_places() {
        let of = |files: &[(&str, &str)]| {
            let dir = tempfile::tempdir().unwrap();
            for (path, text) in files {
                let path = dir.path().join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
            newest(dir.path())
        };
        assert_eq!(of(&[]), u32::MAX);
        assert_eq!(of(&[("pyproject.toml", "[project]\nrequires-python = \">=3.8,<3.12\"\n")]), 11);
        assert_eq!(of(&[("setup.py", "setup(name='x', python_requires='>=3.6, <3.13', x=1)")]), 12);
        assert_eq!(of(&[("setup.cfg", "[options]\npython_requires = >=3.6\n")]), u32::MAX);
        assert_eq!(of(&[(".python-version", "3.12.4\n")]), 12);
        // It targets the later ones too, whatever runs here.
        assert_eq!(of(&[("pyproject.toml", "[project]\nrequires-python = \">=3.9\"\n"), (".venv/lib/python3.12/x", "")]), u32::MAX);
        assert_eq!(of(&[(".venv/lib/python3.13/x", "")]), 13);
    }
}
